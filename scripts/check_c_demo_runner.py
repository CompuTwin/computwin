#!/usr/bin/env python3
"""Exercise the real C demo runner, provenance changes and publication failures."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from c_toolchain import Commands, ROOT, digest, file_digest, require, write_json


def inspect_run(path, expected_tag=165, delta_width=2, binding="declared"):
    receipt = json.loads((path / "run.json").read_text())
    build = json.loads((path / "build.json").read_text())
    context = json.loads((path / "context.json").read_text())
    wire = (path / "observations.jsonl").read_bytes()
    records = [json.loads(line) for line in wire.splitlines()]
    require(receipt["status"] == "completed" and len(records) == 3, "runner did not publish three records")
    require(receipt["observations_sha256"] == digest(wire), "published observations changed")
    require(receipt["context_sha256"] == file_digest(path / "context.json"), "binding receipt changed")
    fingerprint = digest(json.dumps(build["inputs"], sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode())
    require(build["fingerprint"] == receipt["build_fingerprint"] == fingerprint, "build identity is not the hash of actual provenance")
    require(file_digest(path / "capture-demo") == build["inputs"]["binary_sha256"], "built binary changed")
    require(receipt["binding_state"] == context["state"] == binding, "binding state differs")
    require(receipt["producer_reaped"], "producer was not reaped")
    for name, identity in build["inputs"]["inputs"].items():
        require(file_digest(path / "inputs" / name) == identity["sha256"], "captured source/header differs")
    for record in records:
        require(record["run_id"] == receipt["run_id"] and record["build"]["fingerprint"] == fingerprint, "record identity differs")
        require(record["subject"]["source_sha256"] == receipt["source"]["sha256"], "record source differs")
        require(record["process"]["pid"] == receipt["producer_pid"], "producer PID differs")
        require(record["machine_fingerprint"] is None and record["runtime_binding"] is None, "unexpected physical placement assertion")
        require(record["subject"].get("binding_id") == ("packet-capture" if binding == "declared" else None), "binding ID differs")
    layout = records[0]["payload"]
    fields = {field["name"]: field for field in layout["fields"]}
    require(int(fields["delta"]["byte_width"]) == delta_width, "header mutation was not compiled")
    require({part["field"] for part in records[1]["payload"]["ranges"]} == {"tag", "delta"}, "uncaptured member became available")
    expected = {"tag": expected_tag, "count": 305419896, "delta": -1234}
    for part in records[2]["payload"]["ranges"]:
        field = fields[part["field"]]
        value = int.from_bytes(bytes.fromhex(part["hex"]), layout["endianness"],
                               signed=field["scalar"]["signedness"] == "signed")
        require(value == expected[part["field"]], "compiled source values differ")
    require(not (path / "observations.pending.jsonl").exists(), "successful publication retained pending bytes")
    require(not (path / "failure.json").exists(), "successful run has a failure marker")
    if binding == "declared":
        require(file_digest(path / "memdev.json") == context["manifest"]["sha256"], "manifest capture differs")
        require(file_digest(path / "machine.input") == context["machine_source"]["sha256"], "machine capture differs")
        require(context["entity_membership"] == "not_checked", "runner claimed native membership without a native query")
    return {"path": str(path), "receipt": receipt, "build": build, "expected_tag": expected_tag, "delta_width": delta_width}


def check(compiler, node, output, computwin, machine_report=None):
    output.mkdir(parents=True, exist_ok=False)
    commands = Commands(output)
    project = output / "project with spaces"
    shutil.copytree(ROOT / "examples/workloads/c-layout", project)
    machine = project / "machine.graph"
    if machine_report is None:
        commands.run("build-machine", [computwin, "build", ROOT / "examples/designs/c-layout-machine/design.v", "-o", machine])
    else:
        report = json.loads(machine_report.read_text())
        require(report["status"] == "passed", "native machine check did not pass")
        checked = Path(report["scratch"]) / "machine.graph"
        (machine / "trust").mkdir(parents=True)
        for relative, key in (("model.sqlite", "materialized_sha256"),
                              ("trust/model.sqlite.json", "seal_sha256")):
            shutil.copyfile(checked / relative, machine / relative)
            require(file_digest(machine / relative) == report[key], f"checked machine {relative} changed")
    source = project / "src/capture.c"
    header = project / "src/packet.h"
    manifest = project / "memdev.json"
    original_source, original_header, original_manifest = source.read_bytes(), header.read_bytes(), manifest.read_bytes()
    source_key, header_key = "examples/workloads/c-layout/src/capture.c", "examples/workloads/c-layout/src/packet.h"
    cases = {}

    def invoke(label, extra=(), success=True, **expected):
        destination = output / label
        command = [sys.executable, ROOT / "scripts/run_c_demo.py", "--compiler", compiler, "--node", node,
                   "--project", project, "--output", destination, *extra]
        commands.run(label, command, expected=0 if success else None, timeout=30)
        if success:
            cases[label] = inspect_run(destination, **expected)
            return cases[label]
        require(not (destination / "run.json").exists() and not (destination / "observations.jsonl").exists(),
                "failed run published successful artifacts")
        return destination

    try:
        baseline = invoke("baseline")
        source.write_bytes(original_source.replace(b"packet.tag = UINT8_C(165);", b"packet.tag = UINT8_C(166);"))
        require(source.read_bytes() != original_source, "source-mutation anchor absent")
        changed_source = invoke("source-edit", expected_tag=166)
        source.write_bytes(original_source)
        require(original_header.count(b"int16_t delta;") == 2, "header-mutation anchors changed")
        header.write_bytes(original_header.replace(b"int16_t delta;", b"int32_t delta;"))
        changed_header = invoke("header-edit", delta_width=4)
        header.write_bytes(original_header)
        changed_flags = invoke("flags-edit", ("--optimization", "0"))
        invoke("reordered", ("--variant", "reordered"))
        invoke("unbound", ("--unbound",), binding="unbound")
        for other in (changed_source, changed_header, changed_flags):
            require(other["receipt"]["build_fingerprint"] != baseline["receipt"]["build_fingerprint"], "build change retained old identity")
        for changed, changed_key in ((changed_source, source_key), (changed_header, header_key)):
            before, after = baseline["build"]["inputs"]["inputs"], changed["build"]["inputs"]["inputs"]
            require({key for key in before if before[key] != after[key]} == {changed_key}, "mutation changed unexpected producer inputs")
        require(changed_header["receipt"]["source"] == baseline["receipt"]["source"], "header edit unexpectedly changed source revision")
        require(changed_flags["build"]["inputs"]["inputs"] == baseline["build"]["inputs"]["inputs"], "flag case changed source bytes")
        require("-O0" in changed_flags["build"]["inputs"]["flags"] and "-O2" in baseline["build"]["inputs"]["flags"],
                "optimization flag change was not recorded")

        missing = invoke("missing-compiler", ("--compiler", str(output / "no-such-clang")), success=False)
        require(not missing.exists(), "missing compiler created a run")
        absent_node = invoke("missing-node", ("--node", str(output / "no-such-node")), success=False)
        require(not absent_node.exists(), "missing Node created a run")
        bad_profile = invoke("bad-profile", ("--profile", "absent"), success=False)
        require(not (bad_profile / "compiler-version.stdout").exists(), "invalid binding reached compiler")
        manifest.write_text('{"version":1,"version":1}\n')
        bad_manifest = invoke("bad-manifest", success=False)
        require(not (bad_manifest / "compiler-version.stdout").exists(), "invalid manifest reached compiler")
        manifest.write_bytes(original_manifest)
        source.write_bytes(original_source + b"\n#error deliberate compile failure\n")
        bad_compile = invoke("compile-failure", success=False)
        require(not (bad_compile / "capture.stdout").exists(), "failed compilation reached execution")
        source.write_bytes(original_source)
        require(original_source.endswith(b"    return 0;\n}\n"), "producer-exit mutation anchor changed")
        source.write_bytes(original_source[:-len(b"    return 0;\n}\n")] + b"    return 23;\n}\n")
        bad_exit = invoke("producer-failure", success=False)
        require((bad_exit / "capture.stdout").read_bytes().count(b"\n") == 3, "exit control did not emit its three records")
        trace = json.loads((bad_exit / "commands.json").read_text())
        require(trace[-1]["label"] == "capture" and trace[-1]["exit_code"] == 23 and trace[-1]["reaped"],
                "producer failure was not directly observed")
        require(not (bad_exit / "observations.pending.jsonl").exists(), "failed producer output entered import")

        modified = original_source.replace(b"    const size_t all[] = {0, 1, 2};",
            b'    const size_t all[] = {0, 1, 2};\n    memdev_layout sample_layout = layout;\n    sample_layout.layout_id = "Other";')
        require(modified.count(b"stdout, &layout,\n        &packet") == 2, "invalid-capture mutation anchors changed")
        source.write_bytes(modified.replace(b"stdout, &layout,\n        &packet", b"stdout, &sample_layout,\n        &packet"))
        bad_record = invoke("invalid-records", success=False)
        require((bad_record / "observations.pending.jsonl").is_file(), "invalid producer records were not retained as pending evidence")
        require("earlier" in (bad_record / "validate-observations.stderr").read_text(), "core rejected for an unexpected reason")
        source.write_bytes(original_source)
        existing = output / "existing-output"; existing.mkdir()
        (existing / "failure.json").write_text('{"original":"keep"}\n')
        before = file_digest(existing / "failure.json")
        command = [sys.executable, ROOT / "scripts/run_c_demo.py", "--output", existing]
        commands.run("reject-existing", command, expected=None)
        require(list(existing.iterdir()) == [existing / "failure.json"] and file_digest(existing / "failure.json") == before,
                "runner modified an existing output directory")
        outside = output / "outside.c"; outside.write_bytes(original_source)
        source.unlink(); source.symlink_to(outside)
        escaped = invoke("source-outside-project", ("--unbound",), success=False)
        require(not (escaped / "commands.json").exists(), "out-of-root source reached execution")
        source.unlink(); source.write_bytes(original_source)

        report = {"version": 1, "status": "passed", "cases": cases, "project": str(project),
                  "scope": "Actual explicit runner builds, source/header/flag changes and publication failures; independent native model validation is separate."}
        write_json(output / "report.json", report)
        return report
    except Exception as error:
        write_json(output / "failure.json", {"error": str(error)})
        raise
    finally:
        # The project is checker-owned scratch; original repository inputs were never changed.
        if source.is_symlink():
            source.unlink()
        source.write_bytes(original_source); header.write_bytes(original_header); manifest.write_bytes(original_manifest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--computwin", required=True, help="Explicit native CompuTwin builder for the checker fixture")
    parser.add_argument("--compiler", default="clang")
    parser.add_argument("--node", default="node")
    parser.add_argument("--machine-report", type=Path, help="Reuse the exact sealed pair checked by check_c_demo_machine.py")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    try:
        if args.output is None:
            parent = Path("/tmp/computwin-c-demo-runner"); parent.mkdir(parents=True, exist_ok=True)
            output = Path(tempfile.mkdtemp(prefix="check-", dir=parent)) / "run"
        else:
            output = args.output.absolute()
        report = check(args.compiler, args.node, output, args.computwin, args.machine_report)
        print(f"PASS: {len(report['cases'])} actual builds, exact source/header/flag provenance and failed-run publication guards")
        print(f"Evidence: {output}")
    except Exception as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
