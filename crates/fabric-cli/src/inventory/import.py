"""Inventory kit implementation embedded in the computwin executable."""
import argparse
import copy
import difflib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


KINDS = ("hosts", "interfaces", "cables")
FILES = ("design.v", "design.json", "specifications.json", "constraints.tcl")
RECORD = "import-record.json"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate JSON key {key}")
        result[key] = value
    return result


def load(raw):
    return json.loads(raw, object_pairs_hook=unique, parse_constant=lambda x: require(False, x))


def dump(value):
    return json.dumps(value, indent=2, sort_keys=True) + "\n"


def digest(value):
    return hashlib.sha256(dump(value).encode()).hexdigest()


def validate(value, rule, path):
    """Evaluate the keywords used by the published inventory schema."""
    if "const" in rule or "enum" in rule:
        require(value in rule.get("enum", [rule.get("const")]), f"{path}: unexpected {value!r}")
        return
    kind = rule["type"]
    types = dict(object=dict, array=list, string=str, integer=int)
    require(type(value) is types[kind], f"{path}: expected {kind}")
    if kind == "object":
        props = rule["properties"]
        require(set(rule["required"]) <= value.keys(), f"{path}: missing required field")
        for key, item in value.items():
            require(key in props, f"{path}: unknown field {key}")
            validate(item, props[key], f"{path}.{key}")
    elif kind == "array":
        require(rule.get("minItems", 0) <= len(value) <= rule.get("maxItems", len(value)),
                f"{path}: wrong array size")
        for index, item in enumerate(value):
            validate(item, rule["items"], f"{path}[{index}]")
        if rule.get("uniqueItems"):
            require(len(set(value)) == len(value), f"{path}: duplicate item")
    elif kind == "integer":
        require(rule["minimum"] <= value <= rule["maximum"], f"{path}: outside supported range")
    elif "pattern" in rule:
        require(re.fullmatch(rule["pattern"], value), f"{path}: invalid ID")
    else:
        require(len(value) >= rule["minLength"], f"{path}: empty string")


def inventory(args, schema):
    if args.plugin:
        result = subprocess.run([args.plugin, *args.provider_args], stdout=subprocess.PIPE, check=True)
        raw = result.stdout
    else:
        raw = Path(args.from_inventory).read_bytes()
    doc = load(raw.decode("utf-8"))
    validate(doc, schema, "inventory")
    seen = {}
    for kind in KINDS:
        for row in doc[kind]:
            key = row["id"]
            require(key not in seen, f"duplicate source object {key}")
            seen[key] = kind
            if kind == "interfaces":
                require(seen.get(row["host"]) == "hosts", f"{key}: unknown host")
            if kind == "cables":
                require(all(seen.get(p) == "interfaces" for p in row["endpoints"]),
                        f"{key}: unknown endpoint")
    return doc


def make_changes(doc, record, mappings):
    changes = []
    objects, aliases = record["objects"], record["aliases"]
    source = doc["source"]
    seen_targets = set()
    seen_ids = {source + ":" + row["id"] for kind in KINDS for row in doc[kind]}
    require(isinstance(mappings, dict) and mappings.keys() <= seen_ids,
            "map keys must identify observations in this inventory")

    def resolve(local):
        key = source + ":" + local
        return mappings.get(key, aliases.get(key, key))

    for kind in KINDS:
        for row in sorted(doc[kind], key=lambda item: item["id"]):
            local = row["id"]
            scoped = source + ":" + local
            key = resolve(local)
            if scoped in mappings:
                require(isinstance(key, str) and key in objects and objects[key]["kind"] == kind,
                        f"{scoped}: invalid {kind} map target")
                require(key == aliases.get(scoped, key) and (scoped not in objects or scoped == key),
                        f"{scoped}: cannot remap accepted identity")
            require(key not in seen_targets, f"{key}: duplicate mapping target")
            seen_targets.add(key)
            evidence = {"id": scoped, "provenance": row["provenance"]}
            fields = {k: v for k, v in row.items() if k not in ("id", "provenance")}
            if "host" in fields:
                fields["host"] = resolve(fields["host"])
            if "endpoints" in fields:
                fields["endpoints"] = sorted(resolve(x) for x in fields["endpoints"])
            if "supported_bps" in fields:
                fields["supported_bps"] = sorted(fields["supported_bps"])
            current = objects.get(key)
            if not current:
                match_field = "endpoints" if kind == "cables" else "name"
                candidates = [k for k, o in objects.items() if k.split(":")[0] != source
                              and o["kind"] == kind and fields[match_field] == o["fields"][match_field]]
                if kind == "interfaces" and fields["host"] in objects:
                    candidates = [k for k in candidates if objects[k]["fields"]["host"] == fields["host"]]
                change = dict(group="conflicts" if candidates else "new_objects", object=key,
                              kind=kind, fields=fields, evidence=evidence)
                if candidates:
                    change["possible_matches"] = sorted(candidates)
                changes.append(change)
                continue
            require(current["kind"] == kind, f"{scoped}: accepted kind differs")
            if scoped != key and scoped not in aliases:
                changes.append(dict(group="resolved_facts", object=key, alias=scoped,
                                    evidence=evidence))
            if kind == "interfaces" and scoped != key:
                require(fields["host"] == current["fields"]["host"],
                        f"{scoped}: mapped port belongs to a different host")
            for field, value in sorted(fields.items()):
                old = current["fields"].get(field)
                prior = current["evidence"].get(field, [])
                if old == value and evidence in prior:
                    continue
                change = dict(group="resolved_facts", object=key, field=field, value=value,
                              evidence=evidence)
                if old is not None and old != value:
                    change.update(group="conflicts", accepted=old, accepted_evidence=prior)
                changes.append(change)
    references = {}
    for row in doc["interfaces"]:
        references[resolve(row["id"])] = [row["host"]]
    for row in doc["cables"]:
        references[resolve(row["id"])] = row["endpoints"]
    for index, change in enumerate(changes, 1):
        refs = [source + ":" + ref for ref in references.get(change["object"], [])]
        required = [ref for ref in refs if ref in mappings and mappings[ref] != ref
                    and ref not in aliases]
        if required:
            change["requires_mappings"] = required
        change["id"] = index
    return changes


def accept(record, changes):
    result = copy.deepcopy(record)
    objects = result["objects"]
    for c in changes:
        key = c["object"]
        if "fields" in c:
            objects[key] = dict(kind=c["kind"], fields=c["fields"],
                                evidence={k: [c["evidence"]] for k in c["fields"]})
        elif "alias" in c:
            result["aliases"][c["alias"]] = key
        else:
            field = c["field"]
            obj = objects[key]
            if obj["fields"].get(field) != c["value"]:
                obj["evidence"][field] = []
            obj["fields"][field] = c["value"]
            obj["evidence"].setdefault(field, []).append(c["evidence"])
    return result


def symbol(key):
    # Injective, stable Verilog identifier for a source-scoped object.
    return "i_" + "".join(c if c.isalnum() else f"_{ord(c):02x}" for c in key)


def interface(pin):
    return dict(direction="inout", granularity="link", binding=dict(kind="fixed", terminals=[pin]))


def modes(fields):
    if "protocol" not in fields:
        return []
    return [dict(id="rate" + str(rate), protocol=fields["protocol"], rate_bps=dict(literal=rate))
            for rate in fields.get("supported_bps", [])]


def cable_gaps(fields, objects):
    missing = sorted({"connector", "medium", "positions", "supported_bps", "protocol"} - fields.keys())
    for port in fields["endpoints"]:
        if port in objects:
            missing.extend(port + "." + field for field in ("connector", "protocol", "supported_bps")
                           if field not in objects[port]["fields"])
    return missing


def render(record):
    objects = record["objects"]
    specs, modules, instances, wires = [], [], [], []
    ports, connected, occupied = {}, {}, set()
    for key, obj in sorted(objects.items()):
        f = obj["fields"]
        if obj["kind"] == "interfaces":
            require(f["host"] in objects, f"{key}: select its host too")
            ports.setdefault(f["host"], []).append(key)
        elif obj["kind"] == "cables":
            for port in f["endpoints"]:
                require(port in objects and objects[port]["kind"] == "interfaces",
                        f"{key}: select endpoint {port} too")
                require(port not in occupied, f"{port}: two accepted cable endpoints")
                occupied.add(port)
                if not cable_gaps(f, objects):
                    connected[port] = key

    def component(key, kind, pins, definitions, terminals, **extra):
        ident = symbol(key)
        spec_id = "inventory." + ident
        specs.append(dict(id=spec_id, revision="1", kind=kind,
                          source=dict(title="Accepted inventory observation", reference=RECORD + "#" + key,
                                      revision="1"), interfaces={p: interface(p) for p in pins},
                          terminals=terminals, modes=list(definitions.values()), **extra))
        args = ", ".join("inout wire " + p for p in pins)
        modules.append(f'(* blackbox, rt_spec="{spec_id}" *) module m_{ident}({args}); endmodule')

    for key, obj in sorted(objects.items()):
        f = obj["fields"]
        ident = symbol(key)
        if obj["kind"] == "hosts":
            defs, terminals, pins, bindings = {}, [], [], []
            for port in ports.get(key, []):
                pf = objects[port]["fields"]
                pin = symbol(port)
                pins.append(pin)
                pm = modes(pf)
                for m in pm:
                    m["id"] = pin + "_" + m["id"]
                    defs[m["id"]] = m
                terminal = dict(id=pin, logical_index=len(terminals), modes=[m["id"] for m in pm])
                if "connector" in pf:
                    terminal["connector"] = pf["connector"]
                terminals.append(terminal)
                net = "w_" + pin if port in connected else ""
                bindings.append(f".{pin}({net})")
            component(key, "computer", pins, defs, terminals)
            instances.append(f"  m_{ident} {ident}({', '.join(bindings)});")
        elif obj["kind"] == "cables":
            if cable_gaps(f, objects):
                continue
            pm = modes(f)
            names = [m["id"] for m in pm]
            cable = dict(medium=f["medium"], positions=dict(literal=f["positions"]))
            length = (dict(literal=f["length_mm"]) if "length_mm" in f else
                      dict(unknown="Accepted inventory gives no measured length"))
            component(key, "cable", ["a", "b"], dict(zip(names, pm)),
                      [dict(id=p, modes=names, connector=f["connector"]) for p in ("a", "b")],
                      cable=cable, facts=dict(length=dict(value=length, unit="millimeters")))
            a, b = ["w_" + symbol(x) for x in f["endpoints"]]
            wires.extend([f"  wire {a};", f"  wire {b};"])
            instances.append(f"  m_{ident} {ident}(.a({a}), .b({b}));")
    manifest = dict(format="computwin.design.v1", top="design", sources=["design.v"],
                    specifications=["specifications.json"], constraints=["constraints.tcl"])
    return {"design.v": "\n".join(modules + ["module design;"] + wires + instances + ["endmodule", ""]),
            "specifications.json": dump(dict(format="computwin.specifications.v1", components=specs)),
            "design.json": dump(manifest), "constraints.tcl": "# Editable project constraints\n"}


def gaps(record):
    objects = record["objects"]
    peers = {}
    for key, obj in objects.items():
        if obj["kind"] == "cables":
            a, b = obj["fields"]["endpoints"]
            peers[a], peers[b] = (key, b), (key, a)
    result = {}
    for key, obj in objects.items():
        f = obj["fields"]
        if obj["kind"] == "interfaces":
            missing = [k for k in ("supported_bps", "negotiated_bps", "transceiver") if k not in f]
            if key not in peers:
                missing.extend(["cable", "far_end_port"])
        elif obj["kind"] == "cables":
            missing = cable_gaps(f, objects)
            if "length_mm" not in f:
                missing.append("length_mm")
        else:
            continue
        if missing:
            result[key] = {"unknown": missing, "observations": sorted({
                e["id"] + " " + e["provenance"] for items in obj["evidence"].values() for e in items
            })}
    return result


def snapshot(directory):
    files = {}
    for name in (*FILES, RECORD):
        path = directory / name
        require(not path.is_symlink(), f"cannot import through symlink {path}")
        if path.exists():
            require(path.is_file(), f"expected regular file {path}")
            files[name] = path.read_bytes().decode("utf-8")
    return files


def merge_edits(base, current, incoming):
    """Merge generated deltas into hand-edited files, refusing overlapping edits."""
    output, conflicts = {}, {}
    for name, new in incoming.items():
        old, local = base.get(name), current.get(name)
        if local == old or local == new:
            output[name] = new
        elif new == old:
            if local is not None:
                output[name] = local
        elif old is None or local is None:
            conflicts[name] = dict(accepted=old, design=local, incoming=new)
        else:
            with tempfile.TemporaryDirectory() as tmp:
                paths = [Path(tmp) / n for n in ("design", "accepted", "inventory")]
                for path, content in zip(paths, (local, old, new)):
                    path.write_text(content, encoding="utf-8")
                proc = subprocess.run(["git", "merge-file", "-p", "--diff3", *paths],
                                      stdout=subprocess.PIPE, check=False)
                if proc.returncode == 0:
                    output[name] = proc.stdout.decode()
                else:
                    conflicts[name] = dict(accepted=old, design=local, incoming=new)
    return output, conflicts


def check_design(directory, output, executable):
    # Preserve relative references from editable manifests while checking a proposed design.
    with tempfile.TemporaryDirectory(dir=directory.parent) as tmp:
        stage = Path(tmp)
        if directory.exists():
            for child in directory.iterdir():
                if child.name not in (*FILES, RECORD):
                    (stage / child.name).symlink_to(child, target_is_directory=child.is_dir())
        for name, content in output.items():
            (stage / name).write_bytes(content.encode())
        with tempfile.TemporaryDirectory() as graph:
            result = subprocess.run([executable, "build", str(stage / "design.v"), "-o", graph + "/model"],
                                    capture_output=True, text=True)
            if result.returncode:
                raise ValueError("candidate design failed its native build:\n" + result.stdout + result.stderr)


def publish(directory, previous, output):
    # Stage every byte before replacing a file. Keep rollback copies on the same filesystem.
    with tempfile.TemporaryDirectory(dir=directory.parent) as tmp:
        stage = Path(tmp)
        for name, content in output.items():
            (stage / name).write_bytes(content.encode())
        if not directory.exists():
            require(not previous, "design disappeared")
            stage.rename(directory)
            return
        require(snapshot(directory) == previous, "stale preview: design changed during apply")
        writes = [k for k in output if previous.get(k) != output[k]]
        for name in writes:
            if name in previous:
                os.link(directory / name, stage / (name + ".before"))
                os.chmod(stage / name, (directory / name).stat().st_mode & 0o777)
        completed = []
        try:
            for name in writes:
                os.replace(stage / name, directory / name)
                completed.append(name)
        except BaseException:
            for name in reversed(completed):
                if name in previous:
                    os.replace(stage / (name + ".before"), directory / name)
                else:
                    (directory / name).unlink()
            raise


def run(args, doc, directory):
    files = snapshot(directory)
    record = load(files[RECORD]) if RECORD in files else {"format": "computwin.import-record.v1",
                                                          "objects": {}, "aliases": {}}
    require(record["format"] == "computwin.import-record.v1", "unsupported import record")
    mappings = load(Path(args.identity_map).read_bytes()) if args.identity_map else {}
    changes = make_changes(doc, record, mappings)
    token = digest([str(directory), doc, files, mappings, changes])
    base = record.get("generated", {})
    if args.apply:
        require(args.apply == token, "stale preview: inventory, mapping or design changed")
        if args.select == "all":
            selected = [c for c in changes if c["group"] != "conflicts"]
        else:
            ids = {int(x) for x in args.select.split(",")}
            selected = [c for c in changes if c["id"] in ids]
            require(len(selected) == len(ids), "unknown review ID")
        if not selected:
            print(dump(dict(applied=[])), end="")
            return
        # An observation from another source must retain its accepted identity binding.
        selected_aliases = {c["alias"] for c in selected if "alias" in c}
        for c in selected:
            for ref in c.get("requires_mappings", []):
                require(ref in selected_aliases, f"select the identity mapping for {ref} too")
            origin = c["evidence"]["id"]
            require(origin == c["object"] or origin in record["aliases"] or origin in selected_aliases,
                    f"select the identity mapping for {origin} too")
        result = accept(record, selected)
        result["generated"] = render(result)
        output, conflicts = merge_edits(base, files, result["generated"])
        require(not conflicts, "manual design conflict: " + ", ".join(conflicts))
        result["gaps"] = gaps(result)
        output[RECORD] = dump(result)
        check_design(directory, output, args.computwin)
        publish(directory, files, output)
        print(dump(dict(applied=[c["id"] for c in selected])), end="")
    else:
        result = accept(record, changes)
        review = {group: [c for c in changes if c["group"] == group]
                  for group in ("new_objects", "resolved_facts", "conflicts")}
        review.update(preview=token, unknowns=gaps(result))
        try:
            _, conflicts = merge_edits(base, files, render(result))
            review["design_conflicts"] = conflicts
        except ValueError as error:
            review["design_conflicts"] = {"selection": str(error)}
        review["manual_edits"] = {name: "".join(difflib.unified_diff(
            base[name].splitlines(True), files.get(name, "").splitlines(True),
            fromfile="accepted/" + name, tofile="editable/" + name))
            for name in base if files.get(name) != base[name]}
        print(dump(review), end="")


def main():
    schema = load(sys.argv[1])
    parser = argparse.ArgumentParser()
    for arg in ("computwin", "plugin", "from-inventory", "design", "identity-map", "apply", "select"):
        parser.add_argument("--" + arg)
    parser.add_argument("provider_args", nargs="*")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args(sys.argv[2:])
    doc = inventory(args, schema)
    if args.check:
        print("valid computwin.inventory.v1")
        return
    review(args, doc)


def review(args, doc):
    directory = Path(args.design).absolute()
    require(not directory.is_symlink(), "design directory is a symlink")
    # Serialize importers even for the first publication, without creating a lockfile.
    fd = os.open(directory.parent, os.O_RDONLY)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX if args.apply else fcntl.LOCK_SH)
        run(args, doc, directory)
    finally:
        os.close(fd)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
