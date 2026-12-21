#!/usr/bin/env python3
"""Generate one immutable configured MPO8 binary cable part offline (Python 3.10+).

The explicit mapping.json maps each of four ordered active pairs at zeta to the
pair at alpha. --code executes the adjacent editable mapping.py instead; it must
return a complete four-element permutation from mapping(). The eight positions
are (0,4), (1,5), (2,6), (3,7). This is connector permutation, not lane polarity.
--check reruns generation and checks input/code/output hashes and exact bytes.
Build and reopen hash-check this lock and its declared bytes; neither runs code.
Hashes record consistency, not proof of execution or manufacturer identity.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re

PROJECT = Path("examples/designs/binary-cable-shuffle")
SPEC = Path("specifications/configured/binary-shuffle-part.json")
STUB = Path("libraries/devices/binary_shuffle_part.v")
LOCK = PROJECT / "generation.lock.json"


def canonical(value):
    return (json.dumps(value, indent=2, sort_keys=True, ensure_ascii=True) + "\n").encode()


def sha(data):
    return hashlib.sha256(data).hexdigest()


def permutation(value):
    if not isinstance(value, list) or len(value) != 4 or any(type(v) is not int for v in value) or sorted(value) != [0, 1, 2, 3]:
        raise ValueError("mapping must be a complete four-pair permutation")
    return value


def generate(args):
    root = args.root.resolve()
    source = root / PROJECT / "mapping.json"
    raw = source.read_bytes()
    data = json.loads(raw)
    if data.get("format") != "computwin.configured-binary-shuffle-input.v1":
        raise ValueError("unsupported binary shuffle input format: found "
                         f"{data.get('format')}, accepted computwin.configured-binary-shuffle-input.v1")
    if set(data) != {"format", "id", "revision", "part_number", "mapping"}:
        raise ValueError("invalid binary shuffle input schema")
    for field in ["id", "revision", "part_number"]:
        if not isinstance(data[field], str) or not re.fullmatch(r"[A-Za-z0-9_.-]+", data[field]):
            raise ValueError(f"{field} must be a nonempty safe identifier")
    mapping = permutation(data["mapping"])
    inputs = {(PROJECT / "mapping.json").as_posix(): sha(raw)}
    if args.code:
        code_path = root / PROJECT / "mapping.py"
        code = code_path.read_bytes()
        namespace = {"__file__": str(code_path), "__name__": "designer_mapping"}
        exec(compile(code, str(code_path), "exec"), namespace)
        function = namespace.get("mapping")
        if not callable(function):
            raise ValueError("designer code must define mapping()")
        mapping = permutation(function())
        if canonical(mapping) != canonical(permutation(function())):
            raise ValueError("designer mapping changed across repeated invocation")
        inputs[(PROJECT / "mapping.py").as_posix()] = sha(code)
    part = {field: data[field] for field in ["id", "revision", "part_number"]}
    part.update({"kind": "cable", "source": {
        "title": "Configured manufactured demonstrator; vendor identity and electrical pinout unknown",
        "reference": (PROJECT / "mapping.json").as_posix(), "revision": data["revision"]},
        "modes": [{"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000}, "lanes": {"literal": 1}}],
        "interfaces": {}, "terminals": [], "lane_groups": [],
        "facts": {"length": {"value": {"literal": 3000}, "unit": "millimeters"}},
        "cable": {"medium": "fiber", "positions": {"literal": 8}, "fiber_strands": {"literal": 8}, "position_map": {
            "schema_version": 1, "strands": [{"a": {"terminal": "zeta", "position": p},
                "b": {"terminal": "alpha", "position": mapping[p % 4] + 4 * (p // 4)}} for p in range(8)]}}})
    for end in ["zeta", "alpha"]:
        names = [f"{end}{i}" for i in range(4)]
        part["interfaces"][end] = {"direction": "inout", "granularity": "lane", "required": True,
                                   "binding": {"kind": "fixed", "terminals": names}}
        part["lane_groups"].append({"id": end, "terminals": names})
        part["terminals"].extend({"id": name, "modes": ["eth100"], "connector": "Mpo8", "lane_group": end} for name in names)
    outputs = {SPEC: canonical({"format": "computwin.specifications.v1", "components": [part]}),
               STUB: ("// Generated offline; fixed part facts live in specifications/.\n"
                      f'(* blackbox, rt_spec="{data["id"]}" *)\n'
                      "module binary_shuffle_part(inout wire [3:0] zeta, alpha); endmodule\n").encode()}
    outputs[LOCK] = canonical({"format": "computwin.offline-generation-lock.v1",
        "runtime_contract": "Python >=3.10; standard library; canonical UTF-8 JSON; no OS-specific facts",
        "generator": {"path": "scripts/generate_binary_shuffle_part.py", "sha256": sha(Path(__file__).read_bytes())},
        "mapping_source": "code" if args.code else "explicit", "inputs": inputs,
        "outputs": {path.as_posix(): sha(content) for path, content in outputs.items()},
        "admission": "Normal build and source-free reopen hash-check declared bytes without executing the generator"})
    if args.check:
        for path, content in outputs.items():
            if not (root / path).is_file() or (root / path).read_bytes() != content:
                raise ValueError(f"stale or missing generated artifact: {path}")
        return
    if (root / SPEC).exists():
        for previous in json.loads((root / SPEC).read_bytes())["components"]:
            if (previous["id"], previous["revision"]) == (part["id"], part["revision"]) and previous != part:
                raise ValueError("changed fixed part requires a new revision or id")
    for path, content in outputs.items():
        target = root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(content)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--code", action="store_true")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    try:
        generate(args)
    except (ValueError, KeyError, OSError, TypeError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
