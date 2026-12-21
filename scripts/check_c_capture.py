#!/usr/bin/env python3
"""Compile and verify explicit selected-field captures, optionally with ASan/UBSan.

The explicit checker owns the child executions. Observation import never calls it.
The user-facing runner shares the build/capture path and adds a declared binding.
"""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from c_demo_build import CaptureBuild
from c_toolchain import ROOT, digest, read_json, require, write_json
from check_c_layout import check_layout

CHECK_INPUTS = (
    "native/memdev_observe/tests/layout/probe.c",
    "native/memdev_observe/tests/capture/probe.c",
    "native/memdev_observe/tests/capture/unit.c",
    "native/memdev_observe/tests/capture/sanitizer-control.c",
)
VALUES = {"tag": 165, "count": 305419896, "delta": -1234}


def variant_run(compiler, output, variant, sanitizers):
    build = None
    try:
        build = CaptureBuild(compiler, output, variant=variant, sanitizers=sanitizers, check_inputs=CHECK_INPUTS)
        build.compile()
        commands, captured, common, library, env = build.commands, build.captured, build.common, build.library, build.env
        fingerprint, target = build.fingerprint, build.compiler_info["target_triple"]
        for label, source in (("unit", "capture/unit.c"), ("probe", "capture/probe.c"), ("layout-probe", "layout/probe.c")):
            linked = library if label == "unit" else []
            commands.run("compile-" + label, [*common, *linked, captured / ("native/memdev_observe/tests/" + source), "-o", output / label])
        _, unit_errors, _ = commands.run("unit", [output / "unit"], timeout=10, env=env)
        require(not unit_errors, "unit checks emitted unexpected diagnostics")
        if sanitizers:
            control = output / "sanitizer-control"
            commands.run("compile-sanitizer-control", [*common, captured / CHECK_INPUTS[-1], "-o", control])
            for name, expected in (("address", "AddressSanitizer: heap-buffer-overflow"), ("undefined", "runtime error: signed integer overflow")):
                _, errors, _ = commands.run("sanitizer-control-" + name, [control, name], expected=None, timeout=10, env=env)
                require(expected in errors, f"{name} sanitizer did not detect its deliberate defect")
        records, wire, execution = build.capture()
        layout, selected, complete = [record["payload"] for record in records]
        layout_raw, errors, _ = commands.run("layout-probe", [output / "layout-probe"], timeout=10, env=env)
        require(not errors, "layout probe emitted unexpected diagnostics")
        oracle = read_json(layout_raw)
        check_layout(layout, oracle, fingerprint)
        probe_raw, errors, _ = commands.run("probe", [output / "probe"], timeout=10, env=env)
        require(not errors, "byte probe emitted unexpected diagnostics")
        probe = read_json(probe_raw)
        require(probe["byte_size"] == oracle["byte_size"] and probe["alignment"] == oracle["alignment"], "byte probe layout differs")
        references = {field["name"]: field for field in probe["fields"]}
        require(set(references) == set(VALUES), "byte probe field inventory differs")
        require({name: int(field["value"]) for name, field in references.items()} == VALUES, "independent scalar values differ")
        for field in oracle["fields"]:
            reference = references[field["name"]]
            require(reference["offset"] == field["offset"] and reference["byte_width"] == field["byte_width"], "byte probe range differs")
        for payload, expected_names, label in ((selected, {"tag", "delta"}, "packet.selected"), (complete, set(VALUES), "packet.all")):
            require(payload["kind"] == "c_field_bytes" and payload["version"] == 1 and payload["layout_id"] == layout["layout_id"], "capture identity differs")
            require(payload["object_label"] == label, "capture point label differs")
            expected_fields = [field for field in layout["fields"] if field["name"] in expected_names]
            expected_ranges = [{"field": field["name"], "offset": field["offset"], "byte_width": field["byte_width"],
                                "hex": references[field["name"]]["hex"]} for field in expected_fields]
            require(payload["ranges"] == expected_ranges, "selected bytes differ from independent probe or include unavailable bytes")
            for field, part in zip(expected_fields, payload["ranges"]):
                value = int.from_bytes(bytes.fromhex(part["hex"]), byteorder=layout["endianness"],
                                       signed=field["scalar"]["signedness"] == "signed")
                require(value == VALUES[field["name"]], f"decoded scalar differs: {field['name']}")
        (output / "observations.jsonl").write_bytes(wire)
        build.verify()
        report = {
            "version": 1, "status": "passed", "variant": variant, "sanitizers": sanitizers,
            "build_fingerprint": fingerprint, "target_triple": target, "layout_oracle": oracle, "byte_oracle": probe,
            "values": VALUES, "selected_bytes": 3, "all_member_bytes": 7, "padding_captured": False,
            "observations_sha256": digest(wire), "producer_pid": execution["pid"], "producer_reaped": execution["reaped"],
            "sanitizer_controls": ["address", "undefined"] if sanitizers else [],
            "scope": "Actual initialized selected-field bytes, independent values/layout, protected-page rejection and optional ASan/UBSan. No hardware placement, leak detection or initialization inference.",
        }
        write_json(output / "report.json", report)
        return report
    except Exception as error:
        if build is not None:
            write_json(output / "failure.json", {"error": str(error), "variant": variant, "sanitizers": sanitizers})
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", default="clang")
    parser.add_argument("--sanitizers", action="store_true")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    try:
        compiler = shutil.which(args.compiler)
        require(compiler is not None, "Clang unavailable; native capture gate is incomplete")
        if args.output is None:
            parent = Path("/tmp/computwin-c-capture")
            parent.mkdir(parents=True, exist_ok=True)
            output = Path(tempfile.mkdtemp(prefix="sanitized-" if args.sanitizers else "native-", dir=parent))
        else:
            output = args.output.absolute()
            require(not output.exists(), "output directory must be new")
            output.mkdir(parents=True)
        reports = [variant_run(Path(compiler).resolve(), output / variant, variant, args.sanitizers)
                   for variant in ("baseline", "reordered")]
        write_json(output / "report.json", {"status": "passed", "sanitizers": args.sanitizers, "variants": reports})
        print(f"PASS: both field orders, selected/full initialized bytes, independent scalar values, protected omitted fields/padding; sanitizers={args.sanitizers}")
        print(f"Evidence: {output}")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
