#!/usr/bin/env python3
"""Explicitly compile/run the C example and publish validated observation JSONL.

Requires a built local core (npm run build:core). Importing observations never
invokes this command. Choose --unbound to omit the declared project binding.
"""
import argparse
import base64
from pathlib import Path
import shutil
import sys
import tempfile

from c_demo_build import CaptureBuild, ROOT, digest, file_digest, read_json, require, write_json


def run(args, output):
    compiler, node = shutil.which(args.compiler), shutil.which(args.node)
    require(compiler is not None, "Clang unavailable; C demo did not run")
    require(node is not None, "Node unavailable; build the local core before running the C demo")
    build = CaptureBuild(compiler, output, project=args.project, variant=args.variant,
                         optimization=args.optimization, sanitizers=args.sanitizers)
    try:
        source = build.inputs["examples/workloads/c-layout/src/capture.c"]
        helper = [node, ROOT / "scripts/c_demo_context.mjs"]
        context = {"version": 1, "state": "unbound", "source": {"uri": source["uri"], "sha256": source["sha256"]},
                   "machine_fingerprint": None, "runtime_binding": None}
        if not args.unbound:
            command = [*helper, "prepare", "--project", build.project,
                       "--capture", build.captured / "examples/workloads/c-layout/src/capture.c",
                       "--source-uri", source["uri"], "--source-sha", source["sha256"]]
            if args.profile is not None:
                command += ["--profile", args.profile]
            raw, errors, _ = build.commands.run("prepare-context", command, timeout=10)
            require(not errors, "binding preparation emitted unexpected diagnostics")
            context = read_json(raw)
            for name, key, identity in (("memdev.json", "manifest_base64", "manifest"),
                                        ("machine.input", "machine_base64", "machine_source")):
                data = base64.b64decode(context.pop(key), validate=True)
                require(digest(data) == context[identity]["sha256"], "captured context hash differs")
                (output / name).write_bytes(data)
        write_json(output / "context.json", context)
        build.compile()
        records, wire, execution = build.capture(context.get("binding_id"))
        # The successful record file is published only after the production decoder
        # and store accept the entire run. Failed inputs remain explicitly pending.
        pending = output / "observations.pending.jsonl"
        pending.write_bytes(wire)
        command = [*helper, "validate", "--observations", pending, "--source-uri", source["uri"],
                   "--source-sha", source["sha256"], "--build", build.fingerprint]
        if context.get("binding_id") is not None:
            command += ["--binding", context["binding_id"]]
        raw, errors, _ = build.commands.run("validate-observations", command, timeout=10)
        require(not errors, "observation validation emitted unexpected diagnostics")
        validation = read_json(raw)
        require(validation["receipt"]["prefixSha256"] == digest(wire), "validated observation hash differs")
        require(validation["run_id"] == records[0]["run_id"], "validated run identity differs")
        build.verify()
        require(file_digest(pending) == digest(wire), "pending observations changed")
        if context["state"] == "declared":
            require(file_digest(output / "memdev.json") == context["manifest"]["sha256"], "captured manifest changed")
            require(file_digest(output / "machine.input") == context["machine_source"]["sha256"], "captured machine changed")
        pending.rename(output / "observations.jsonl")
        receipt = {
            "version": 1, "status": "completed", "run_id": records[0]["run_id"], "variant": args.variant,
            "sanitizers": args.sanitizers, "build_fingerprint": build.fingerprint, "source": context["source"],
            "context_sha256": file_digest(output / "context.json"), "binding_state": context["state"],
            "observations_sha256": digest(wire), "records": len(records),
            "producer_pid": execution["pid"], "producer_reaped": execution["reaped"],
            "validation": validation,
            "scope": "Explicit compiled C capture with production record validation; file intent is declared only. No verified native model snapshot, physical placement or editor milestone.",
        }
        write_json(output / "run.json", receipt)
        return receipt
    except Exception as error:
        write_json(output / "failure.json", {"error": str(error), "status": "failed"})
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", default="clang")
    parser.add_argument("--node", default="node")
    parser.add_argument("--project", type=Path, default=ROOT / "examples/workloads/c-layout")
    parser.add_argument("--variant", choices=("baseline", "reordered"), default="baseline")
    parser.add_argument("--optimization", choices=("0", "1", "2", "3", "s"))
    parser.add_argument("--sanitizers", action="store_true")
    binding = parser.add_mutually_exclusive_group()
    binding.add_argument("--profile")
    binding.add_argument("--unbound", action="store_true")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    output = None
    try:
        if args.output is None:
            parent = Path("/tmp/computwin-c-demo")
            parent.mkdir(parents=True, exist_ok=True)
            # Reserve a unique parent; CaptureBuild exclusively creates its run directory.
            output = Path(tempfile.mkdtemp(prefix="run-", dir=parent)) / "run"
        else:
            output = args.output.absolute()
        require(not output.exists(), "output directory must be new; previous runs are never overwritten")
        receipt = run(args, output)
        print(f"C demo completed: {receipt['records']} records; binding={receipt['binding_state']}; {receipt['build_fingerprint']}")
        print(f"Observations: {output / 'observations.jsonl'}")
    except Exception as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
