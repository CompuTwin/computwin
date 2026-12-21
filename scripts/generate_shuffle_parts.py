#!/usr/bin/env python3
"""Offline configured-part authoring, using Python 3.10+ standard library only.

Explicit map: python3 scripts/generate_shuffle_parts.py [--check]
Designer code: python3 scripts/generate_shuffle_parts.py --code \
    examples/designs/designer-shuffle/mapping.py [--check]

--root selects a repository-shaped output tree. --input selects JSON relative to
that tree (default examples/designs/designer-shuffle/mapping.json). Explicit
maps are complete permutations: panel front[i] -> back[mapping[i]], harness
common active pair i -> LC branch mapping[i]. The harness profile is restricted
to the existing MPO8 pairs (0,4),(1,5),(2,6),(3,7); LC positions are (0,1).
Code must expose mappings() returning {'panel': [...], 'harness': [...]}.
It replaces only the two mappings; identities/revisions remain in JSON.

This tool executes designer Python ONLY when explicitly invoked with --code,
including --check. Use trusted local code. Normal CompuTwin build/reopen
hash-checks the lock and declared bytes without invoking this program. The lock
records byte consistency, NOT proof that arbitrary code was executed faithfully.
No vendor pinout, Tx/Rx polarity, or electrical lane mapping is inferred.
"""

import argparse
import hashlib
import json
from pathlib import Path
import re


PROJECT = Path("examples/designs/designer-shuffle")
SPEC = Path("specifications/configured/designer-shuffle-parts.json")
STUB = Path("libraries/devices/designer_shuffle_parts.v")
LOCK = PROJECT / "generation.lock.json"


def canonical(value):
    return (json.dumps(value, indent=2, sort_keys=True, ensure_ascii=True) + "\n").encode()


def sha(data):
    return hashlib.sha256(data).hexdigest()


def permutation(value, size, name):
    if (not isinstance(value, list) or len(value) != size
            or any(type(v) is not int for v in value) or sorted(value) != list(range(size))):
        raise ValueError(f"{name}: expected a complete {size}-position permutation")
    return value


def interface(names, granularity="link"):
    return {"direction": "inout", "granularity": granularity,
            "binding": {"kind": "fixed", "terminals": names}, "required": True}


def terminal(name, connector="LcDuplex", group=None):
    value = {"id": name, "modes": ["eth100"], "connector": connector}
    if group is not None:
        value["lane_group"] = group
    return value


def build_parts(data, maps, input_reference):
    if data.get("format") != "computwin.configured-shuffle-input.v1":
        raise ValueError("unsupported shuffle input format: found "
                         f"{data.get('format')}, accepted computwin.configured-shuffle-input.v1")
    p = permutation(maps.get("panel"), 3, "panel")
    h = permutation(maps.get("harness"), 4, "harness")
    modes = [{"id": "eth100", "protocol": "ethernet",
              "rate_bps": {"literal": 100_000_000_000}, "lanes": {"literal": 1}}]
    parts = []
    for kind in ("panel", "harness"):
        config = data[kind]
        for key in ("id", "revision", "part_number"):
            if not isinstance(config.get(key), str) or not re.fullmatch(r"[A-Za-z0-9_.-]+", config[key]):
                raise ValueError(f"{kind}.{key}: expected a nonempty safe identifier")
        parts.append({"id": config["id"], "revision": config["revision"],
                      "part_number": config["part_number"],
                      "kind": "panel" if kind == "panel" else "cable",
                      "source": {"title": "Configured demonstrator; no vendor identity or pinout claimed",
                                 "reference": input_reference,
                                 "revision": config["revision"]}, "modes": modes})
    if parts[0]["id"] == parts[1]["id"]:
        raise ValueError("panel and harness must have distinct specification ids")
    front, back = [f"f{i}" for i in range(3)], [f"b{i}" for i in range(3)]
    parts[0].update({
        "interfaces": {"front": interface(front), "back": interface(back)},
        "terminals": [terminal(n) for n in front + back],
        "panel": {"front": front, "back": back, "wiring": {"type": "shuffle", "mapping": p},
                  "strand_continuity": "identity"},
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
    })
    common, branches = [f"a{i}" for i in range(4)], [f"b{i}" for i in range(4)]
    strands = [{"a": {"terminal": "a", "position": pos},
                "b": {"terminal": f"b{h[pos % 4]}", "position": pos // 4}}
               for pos in range(8)]
    parts[1].update({
        "interfaces": {"a": interface(common, "lane"), "b": interface(branches)},
        "terminals": [terminal(n, "Mpo8", "a") for n in common]
                     + [terminal(n) for n in branches],
        "lane_groups": [{"id": "a", "terminals": common}],
        "breakouts": [{"id": f"leg{i}", "upstream": f"a{i}", "downstream": [f"b{h[i]}"]}
                      for i in range(4)],
        "cable": {"medium": "fiber", "positions": {"literal": 8}, "fiber_strands": {"literal": 8},
                  "assembly": {"strands": strands}},
        "facts": {"length": {"value": {"literal": 3000}, "unit": "millimeters"}},
    })
    stub = ("// Generated offline by scripts/generate_shuffle_parts.py. Do not edit.\n"
            f'(* blackbox, rt_spec="{parts[0]["id"]}" *)\n'
            "module designer_shuffle_panel(inout wire [2:0] front, back); endmodule\n"
            f'(* blackbox, rt_spec="{parts[1]["id"]}" *)\n'
            "module designer_shuffle_harness(inout wire [3:0] a, b); endmodule\n")
    return {SPEC: canonical({"format": "computwin.specifications.v1", "components": parts}),
            STUB: stub.encode("utf-8")}


def inside(root, argument):
    path = (root / argument).resolve()
    path.relative_to(root)
    return path


def generate(args):
    root = args.root.resolve()
    input_path = inside(root, args.input)
    raw_input = input_path.read_bytes()
    data = json.loads(raw_input)
    maps = {kind: data[kind]["mapping"] for kind in ("panel", "harness")}
    permutation(maps["panel"], 3, "panel input")
    permutation(maps["harness"], 4, "harness input")
    dependencies = {input_path.relative_to(root).as_posix(): sha(raw_input)}
    if args.code:
        code_path = inside(root, args.code)
        code_bytes = code_path.read_bytes()
        # Compile the exact hashed bytes; no imports from a stale .pyc cache.
        namespace = {"__file__": str(code_path), "__name__": "designer_mapping"}
        exec(compile(code_bytes, str(code_path), "exec"), namespace)
        mapping_function = namespace.get("mappings")
        if not callable(mapping_function):
            raise ValueError("designer code must define mappings()")
        maps = mapping_function()
        first = canonical(maps)
        if first != canonical(mapping_function()):
            raise ValueError("designer code returned inconsistent maps on repeated invocation")
        maps = json.loads(first)
        if not isinstance(maps, dict) or set(maps) != {"panel", "harness"}:
            raise ValueError("designer code must return exactly panel and harness maps")
        dependencies[code_path.relative_to(root).as_posix()] = sha(code_bytes)
    outputs = build_parts(data, maps, input_path.relative_to(root).as_posix())
    lock = {"format": "computwin.offline-generation-lock.v1",
            "runtime_contract": "Python >=3.10; standard library; canonical UTF-8 JSON; no OS-specific facts",
            "generator": {"path": "scripts/generate_shuffle_parts.py", "sha256": sha(Path(__file__).read_bytes())},
            "mapping_source": "code" if args.code else "explicit",
            "inputs": dependencies,
            "outputs": {p.as_posix(): sha(b) for p, b in outputs.items()},
            "admission": "Normal build and source-free reopen hash-check declared bytes without executing the generator"}
    outputs[LOCK] = canonical(lock)
    if args.check:
        for path, expected in outputs.items():
            if not (root / path).is_file() or (root / path).read_bytes() != expected:
                raise ValueError(f"stale or missing generated artifact: {path}")
        return
    # An existing fixed part cannot silently acquire different manufacturing facts.
    if (root / SPEC).exists():
        old = json.loads((root / SPEC).read_bytes())["components"]
        new = json.loads(outputs[SPEC])["components"]
        for previous in old:
            for current in new:
                if (previous["id"], previous["revision"]) == (current["id"], current["revision"]) and previous != current:
                    raise ValueError(f"changed fixed part {current['id']} requires a new revision or id")
    for path, content in outputs.items():
        target = root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(content)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--input", type=Path, default=PROJECT / "mapping.json")
    parser.add_argument("--code", type=Path, help="explicitly execute trusted designer code; paths relative to root")
    parser.add_argument("--check", action="store_true", help="recompute and compare bytes; never write generated artifacts")
    args = parser.parse_args()
    try:
        generate(args)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"shuffle generation rejected: {error}\n")


if __name__ == "__main__":
    main()
