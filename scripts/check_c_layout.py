#!/usr/bin/env python3
"""Compile the ordinary C11 example and compare it with an independent ABI probe.

Only explicit local compilation/execution occurs here. Observation import does
not invoke this checker. Every run uses a fresh captured source directory.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import uuid

from c_toolchain import Commands, FLAGS, ROOT, digest, file_digest, read_json, require, write_json
PRODUCER_INPUTS = (
    "native/memdev_observe/include/memdev_observe.h",
    "native/memdev_observe/src/layout.c",
    "native/memdev_observe/src/writer.c",
    "native/memdev_observe/src/writer.h",
    "examples/workloads/c-layout/src/packet.h",
    "examples/workloads/c-layout/src/main.c",
)
CHECK_INPUTS = (
    "native/memdev_observe/tests/layout/probe.c",
    "native/memdev_observe/tests/layout/unit.c",
    "native/memdev_observe/tests/layout/reject-bitfield.c",
    "native/memdev_observe/tests/layout/reject-union.c",
)
def check_layout(payload, oracle, fingerprint):
    require(payload["kind"] == "c_layout" and payload["version"] == 1, "unexpected native payload identity")
    require(payload["build_fingerprint"] == fingerprint, "native payload lost its exact build identity")
    require(payload["struct_name"] == "Packet" and payload["field_coverage"] == "complete", "example layout identity/coverage changed")
    for name in ("byte_size", "alignment"):
        require(int(payload[name]) == oracle[name], f"compiler {name} mismatch")
    for name in ("char_bit", "endianness"):
        require(payload[name] == oracle[name], f"compiler {name} mismatch")
    expected = {field["name"]: field for field in oracle["fields"]}
    require(set(expected) == {"tag", "count", "delta"}, "independent field inventory changed")
    actual = payload["fields"]
    require(len(actual) == len(expected) and {field["name"] for field in actual} == set(expected), "reported member inventory differs from independent probe")
    require([int(field["offset"]) for field in actual] == sorted(field["offset"] for field in oracle["fields"]), "reported fields are not in actual offset order")
    for field in actual:
        reference = expected[field["name"]]
        require(int(field["offset"]) == reference["offset"] and int(field["byte_width"]) == reference["byte_width"], f"compiler member range mismatch: {field['name']}")
        require(field["scalar"] == {"kind": "integer", "signedness": reference["signedness"], "bit_width": reference["bit_width"]}, f"compiler member scalar mismatch: {field['name']}")


def run(args):
    compiler = shutil.which(args.compiler)
    require(compiler is not None, f"Clang executable unavailable: {args.compiler}; native gate is incomplete")
    compiler = Path(compiler).resolve()
    if args.output is None:
        parent = Path("/tmp/computwin-c-layout")
        parent.mkdir(parents=True, exist_ok=True)
        output = Path(tempfile.mkdtemp(prefix=args.variant + "-", dir=parent))
    else:
        output = args.output.absolute()
        require(not output.exists(), "output directory must be new so prior evidence is preserved")
        output.mkdir(parents=True)
    commands = Commands(output)
    try:
        version, _, _ = commands.run("compiler-version", [compiler, "--version"], timeout=10)
        require("clang" in version.lower(), "the required demonstrator uses Clang")
        target, _, _ = commands.run("compiler-target", [compiler, "-print-target-triple"], timeout=10)
        resources, _, _ = commands.run("compiler-resources", [compiler, "-print-resource-dir"], timeout=10)
        target = target.strip()
        require(target and "\n" not in target and len(target) <= 256, "compiler returned an invalid target triple")
        inputs = {}
        captured = output / "inputs"
        for name in (*PRODUCER_INPUTS, *CHECK_INPUTS):
            original = ROOT / name
            require(original.is_file() and original.stat().st_size <= 1048576, f"missing or oversized C input: {name}")
            data = original.read_bytes()
            destination = captured / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(data)
            inputs[name] = {"uri": original.as_uri(), "sha256": digest(data), "bytes": len(data)}
        write_json(output / "inputs.json", inputs)
        include = captured / "native/memdev_observe/include"
        example = captured / "examples/workloads/c-layout/src"
        checks = captured / "native/memdev_observe/tests/layout"
        library = [captured / ("native/memdev_observe/src/" + name) for name in ("layout.c", "writer.c")]
        flags = [*FLAGS, "-DMEMDEV_REORDERED=" + ("1" if args.variant == "reordered" else "0")]
        common = [compiler, *flags, "-I", include, "-I", example]
        producer = output / "layout-demo"
        probe = output / "layout-probe"
        unit = output / "layout-unit"
        commands.run("compile-producer", [*common, *library, example / "main.c", "-o", producer])
        commands.run("compile-probe", [*common, checks / "probe.c", "-o", probe])
        commands.run("compile-unit", [*common, *library, checks / "unit.c", "-o", unit])
        commands.run("unit", [unit], timeout=10)
        compiled_identity, _, _ = commands.run("compiled-compiler-identity", [producer, "--compiler-info"], timeout=5)
        compiled_identity = compiled_identity.strip()
        require(compiled_identity and compiled_identity in version, "compiled Clang identity differs from the invoked compiler")
        for name, pattern in (("bitfield", r"error: [^\n]*bit.field"), ("union", r"error: [^\n]*tag type[^\n]*does not match")):
            _, stderr, _ = commands.run("reject-" + name, [*common, "-c", checks / ("reject-" + name + ".c"), "-o", output / ("reject-" + name + ".o")], expected=None)
            require(re.search(pattern, stderr, re.IGNORECASE) is not None, f"{name} was rejected for an unexpected reason")
        compiler_info = {
            "path": str(compiler), "sha256": file_digest(compiler),
            "version": version.rstrip(), "compiled_identity": compiled_identity,
            "target_triple": target, "resource_directory": resources.strip(),
        }
        build = {
            "version": 1, "variant": args.variant, "compiler": compiler_info,
            "flags": flags, "inputs": {name: inputs[name] for name in PRODUCER_INPUTS},
            "environment": {name: os.environ[name] for name in ("SDKROOT", "MACOSX_DEPLOYMENT_TARGET", "CPATH", "C_INCLUDE_PATH", "LIBRARY_PATH", "DEVELOPER_DIR") if name in os.environ},
            "binary_sha256": file_digest(producer),
        }
        fingerprint = digest(json.dumps(build, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode())
        write_json(output / "build.json", {"fingerprint": fingerprint, "inputs": build})
        raw, stderr, execution = commands.run("layout", [producer, fingerprint], timeout=5)
        require(not stderr and raw.endswith("\n") and raw.count("\n") == 1, "layout process did not emit exactly one clean payload line")
        payload = read_json(raw)
        raw_probe, _, _ = commands.run("probe", [probe], timeout=5)
        oracle = read_json(raw_probe)
        check_layout(payload, oracle, fingerprint)
        source = inputs["examples/workloads/c-layout/src/main.c"]
        envelope = {
            "version": 1, "run_id": "c-layout-" + str(uuid.uuid4()), "sequence": "0",
            "timestamp": execution["started_at"], "adapter": {"name": "memdev-c-layout", "version": "0.1.0"},
            "subject": {"source_uri": source["uri"], "source_sha256": source["sha256"], "label": "Packet"},
            "build": {"fingerprint": fingerprint, "compiler": compiled_identity, "target_triple": target},
            "machine_fingerprint": None, "process": {"pid": execution["pid"]},
            "runtime_binding": None, "payload": payload,
        }
        wire = json.dumps(envelope, ensure_ascii=False, separators=(",", ":")).encode() + b"\n"
        require(len(wire) - 1 <= 262144, "observation envelope exceeds the record limit")
        (output / "observations.jsonl").write_bytes(wire)
        for name, identity in inputs.items():
            require(digest((captured / name).read_bytes()) == identity["sha256"], f"captured input changed during execution: {name}")
        require(file_digest(producer) == build["binary_sha256"], "producer binary changed during execution")
        gaps, end = [], 0
        for field in sorted(oracle["fields"], key=lambda field: field["offset"]):
            if end < field["offset"]:
                gaps.append({"offset": end, "byte_width": field["offset"] - end})
            end = field["offset"] + field["byte_width"]
        if end < oracle["byte_size"]:
            gaps.append({"offset": end, "byte_width": oracle["byte_size"] - end})
        report = {
            "version": 1, "status": "passed", "variant": args.variant, "output": str(output),
            "build_fingerprint": fingerprint, "target_triple": target, "oracle": oracle,
            "padding_gaps": gaps, "padding_captured": False,
            "observations_sha256": digest(wire), "producer_pid": execution["pid"],
            "producer_reaped": execution["reaped"],
            "scope": "Actual compiler layout, native descriptor/output checks and compile-negative cases; no field-byte capture or hardware placement.",
        }
        write_json(output / "report.json", report)
        print(f"PASS: {args.variant}: sizeof={oracle['byte_size']}, alignment={oracle['alignment']}, {oracle['endianness']} endian; independent probe agrees")
        print(f"Evidence: {output}")
        return report
    except Exception as error:
        write_json(output / "failure.json", {"error": str(error), "variant": args.variant, "output": str(output)})
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", default="clang")
    parser.add_argument("--variant", choices=("baseline", "reordered"), required=True)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    try:
        run(args)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
