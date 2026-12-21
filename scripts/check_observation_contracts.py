#!/usr/bin/env python3
"""Check the C observation contract with a local Python schema/semantic oracle."""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import sys
from observation_tool_oracle import semantic_errors as tool_semantic_errors

from check_memdev_contracts import (
    DRAFT, MACHINE_BASE, ROOT, UPSTREAM, check_upstream, decode, file_hashes,
    fingerprint, read, references, require,
)

BUNDLE = ROOT / "contracts/memdev/observations-v1"


def observation_identity(directory: Path):
    if directory.name == "observations-v1":
        return "https://computwin.invalid/contracts/memdev/observations/v1/", 1
    raise ValueError(f"unsupported observation bundle format: found {directory.name}, accepted observations-v1")


SCHEMAS = ("common.schema.json", "c-layout.schema.json", "c-field-bytes.schema.json", "envelope.schema.json",
           "get-observations.request.schema.json", "get-observations.response.schema.json")
U64_MAX = 2**64 - 1


def python_patterns(value):
    r"""Translate the one cross-runtime whitespace escape used by these schemas.

    Python's \u0085 and record separators are whitespace; ECMAScript's are not.
    ECMAScript also treats U+FEFF as whitespace. Other pinned patterns here use
    ASCII classes or [\s\S] as an all-characters union and need no translation.
    This only prepares the oracle's in-memory schemas, never the bundle bytes.
    """
    if isinstance(value, list):
        return [python_patterns(child) for child in value]
    if not isinstance(value, dict):
        return value
    return {key: (r"[^\u0009-\u000d\u0020\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff]"
                  if key == "pattern" and child == r"\S" else python_patterns(child))
            for key, child in value.items()}


def semantic_errors(value, reference, layout_context=None):
    errors = []

    def check(ok, why):
        if not ok:
            errors.append(why)

    def timestamp(text):
        try:
            parsed = datetime.fromisoformat(text)
            check(parsed.tzinfo == timezone.utc and parsed.isoformat(timespec="milliseconds").replace("+00:00", "Z") == text,
                  "timestamp must be a real UTC millisecond instant")
        except ValueError:
            errors.append("timestamp must be a real UTC millisecond instant")

    def source_ref(item):
        check(item["span"]["start"] < item["span"]["end"], "empty or reversed span")

    def field(item):
        check(int(item["byte_width"]) * 8 == item["scalar"]["bit_width"], "integer storage width")
        check(int(item["offset"]) + int(item["byte_width"]) <= U64_MAX, "field end overflow")
        if "source_ref" in item:
            source_ref(item["source_ref"])

    def byte_range(item):
        check(int(item["byte_width"]) == len(item["hex"]) // 2, "hex byte count")
        check(int(item["offset"]) + int(item["byte_width"]) <= U64_MAX, "capture end overflow")

    def ordered(items, name):
        check(len({item[name] for item in items}) == len(items), "duplicate field")
        for left, right in zip(items, items[1:]):
            check(int(left["offset"]) + int(left["byte_width"]) <= int(right["offset"]), "range order/overlap")

    def layout(item, subject=None):
        size, alignment = int(item["byte_size"]), int(item["alignment"])
        check(size > 0, "empty struct")
        check(alignment > 0 and alignment.bit_count() == 1, "power-of-two alignment")
        check(alignment > 0 and size % alignment == 0, "struct alignment multiple")
        ordered(item["fields"], "name")
        revisions = {subject["source_uri"]: subject["source_sha256"]} if subject else {}
        for member in item["fields"]:
            field(member)
            check(int(member["offset"]) + int(member["byte_width"]) <= size, "field out of bounds")
            ref = member.get("source_ref")
            if ref:
                check(ref["uri"] not in revisions or revisions[ref["uri"]] == ref["sha256"], "conflicting source revision")
                revisions[ref["uri"]] = ref["sha256"]
        if item["field_coverage"] == "complete":
            check(item["fields"][0]["offset"] == "0", "complete struct first member offset")

    def capture(item):
        ordered(item["ranges"], "field")
        for part in item["ranges"]:
            byte_range(part)
        check(sum(int(part["byte_width"]) for part in item["ranges"]) <= 65536, "sample limit")

    file, _, definition = reference.partition("#/$defs/")
    if file == "common.schema.json":
        if definition == "Timestamp":
            timestamp(value)
        elif definition == "SourceReference":
            source_ref(value)
    elif file == "c-layout.schema.json":
        if not definition:
            layout(value)
        elif definition == "Field":
            field(value)
    elif file == "c-field-bytes.schema.json":
        if not definition:
            capture(value)
        elif definition == "Range":
            byte_range(value)
    elif file == "envelope.schema.json":
        timestamp(value["timestamp"])
        build = value["build"]
        check(build is not None and "compiler" in build and "target_triple" in build, "missing C build provenance")
        check(value["runtime_binding"] is None or value["machine_fingerprint"] is not None, "binding without machine")
        payload = value["payload"]
        if payload["kind"] == "c_layout":
            layout(payload, value["subject"])
            check(build is not None and build["fingerprint"] == payload["build_fingerprint"], "layout build mismatch")
        else:
            capture(payload)
            if layout_context is not None:
                for key in ("run_id", "adapter", "process", "build", "machine_fingerprint"):
                    check(value[key] == layout_context[key], f"layout {key} mismatch")
                check(int(value["sequence"]) > int(layout_context["sequence"]), "capture must follow layout")
                for key in ("source_uri", "source_sha256"):
                    check(value["subject"][key] == layout_context["subject"][key], f"layout {key} mismatch")
                declared = layout_context["payload"]
                check(payload["layout_id"] == declared["layout_id"], "layout ID mismatch")
                fields = {member["name"]: member for member in declared["fields"]}
                for part in payload["ranges"]:
                    member = fields.get(part["field"])
                    check(member is not None, "unknown field")
                    if member is not None:
                        check(int(member["offset"]) <= int(part["offset"]) and
                              int(part["offset"]) + int(part["byte_width"]) <= int(member["offset"]) + int(member["byte_width"]), "range outside registered field")
    return errors


def check_bundle(directory, upstream, update_manifest=False):
    base, contract_version = observation_identity(directory)
    from jsonschema import Draft202012Validator
    from referencing import Registry, Resource

    for name in (*SCHEMAS, "README.md", "semantics.md", "tool-semantics.md", "fixtures/cases.json", "fixtures/tool-cases.json"):
        require((directory / name).is_file(), f"missing observation artifact: {name}")
    upstream_hash = check_upstream(upstream)
    require({p.name for p in directory.glob("*.schema.json")} == set(SCHEMAS), "unregistered observation schema")
    schemas = {}
    for location, location_base in ((directory, base), (upstream, MACHINE_BASE)):
        for path in sorted(location.glob("*.schema.json")):
            schema = read(path)
            require(schema.get("$id") == location_base + path.name and schema.get("$schema") == DRAFT, f"wrong schema identity/dialect: {path}")
            Draft202012Validator.check_schema(schema)
            schemas[schema["$id"]] = python_patterns(schema)
    registry = Registry().with_resources((key, Resource.from_contents(value)) for key, value in schemas.items())
    for key, schema in schemas.items():
        for reference in references(schema):
            registry.resolver(key).lookup(reference)
    validator = Draft202012Validator({}, registry=registry)

    def verdict(value, reference, context=None, wire_bytes=None):
        failures = list(validator.evolve(schema={"$ref": base + reference}).iter_errors(value))
        if failures:
            return "schema", [error.message for error in failures]
        context = context or {}
        if reference.startswith("get-observations."):
            if set(context) - {"request", "limits"}:
                return "context", ["unsupported observation tool context"]
            complete_response = reference in {"get-observations.response.schema.json", "get-observations.response.schema.json#/$defs/Success", "get-observations.response.schema.json#/$defs/Error"}
            if "limits" in context and not complete_response and reference != "get-observations.request.schema.json":
                return "context", ["limits require a complete request or response"]
            for key, ref in [("limits", "get-observations.response.schema.json#/$defs/Limits"), ("request", "get-observations.request.schema.json")]:
                if key not in context:
                    continue
                if key == "request" and not complete_response:
                    return "context", ["request context requires a response"]
                _, problems = verdict(context[key], ref)
                if problems:
                    return "context", problems
            return "semantic", tool_semantic_errors(value, reference, semantic_errors, context, wire_bytes)
        if set(context) - {"observationLayout"}:
            return "context", ["unsupported observation context"]
        layout = context.get("observationLayout")
        if "observationLayout" in context:
            if reference != "envelope.schema.json" or value["payload"]["kind"] != "c_field_bytes":
                return "context", ["layout context requires full capture envelope"]
            _, failures = verdict(layout, "envelope.schema.json")
            if failures:
                return "context", failures
            if layout["payload"]["kind"] != "c_layout":
                return "context", ["context must be a layout envelope"]
        return "semantic", semantic_errors(value, reference, layout)

    cases = read(directory / "fixtures/cases.json") + read(directory / "fixtures/tool-cases.json")
    require(isinstance(cases, list) and cases, "empty observation corpus")
    ids, outcomes = set(), set()
    for case in cases:
        name, reference = case["id"], case["schema"]
        require(name not in ids, f"duplicate fixture ID: {name}")
        ids.add(name)
        require(reference.split("#")[0] in SCHEMAS, f"unknown fixture schema: {name}")
        require(type(case["valid"]) is bool and bool(case.get("reason")), f"missing verdict/rationale: {name}")
        require(("value" in case) != ("json" in case), f"case needs value or raw JSON: {name}")
        try:
            value = decode(case["json"]) if "json" in case else case["value"]
        except ValueError as exc:
            stage, failures = "decode", [str(exc)]
        else:
            wire = case.get("json") or json.dumps(value, ensure_ascii=False, separators=(",", ":"), default=float)
            stage, failures = verdict(value, reference, case.get("context"), len(wire.encode("utf-8")))
        require((not failures) == case["valid"], f"unexpected verdict: {name}: {failures[:3]}")
        if failures:
            require(case.get("failure_stage") == stage, f"wrong failure layer: {name}: {stage}")
        outcomes.add((reference.split("#")[0], not failures))
    for name in SCHEMAS:
        require((name, True) in outcomes and (name, False) in outcomes, f"missing positive/negative schema coverage: {name}")
    files = file_hashes(directory, ("bundle.manifest.json",))
    expected = {"bundle_version": 1, "contract_version": contract_version, "stage": "c_records_and_observation_tool",
                "upstream_bundle_sha256": upstream_hash, "files": files, "bundle_sha256": fingerprint(files)}
    manifest = directory / "bundle.manifest.json"
    if update_manifest:
        manifest.write_text(json.dumps(expected, indent=2) + "\n", encoding="utf-8")
    else:
        require(manifest.is_file() and read(manifest) == expected, "observation bundle drift; review then run --update-manifest")
    print(f"PASS: {len(SCHEMAS)} observation schemas, {len(cases)} cases, local references and bundle hashes")
    print("Scope: C records and observation tool contracts. Cursor ownership, editor freshness, evidence verification and collectors remain separate gates.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, default=BUNDLE)
    parser.add_argument("--upstream", type=Path, default=UPSTREAM)
    parser.add_argument("--update-manifest", action="store_true")
    args = parser.parse_args()
    try:
        check_bundle(args.bundle, args.upstream, args.update_manifest)
    except Exception as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
