"""Run one complete corpus comparison per committed tree in a one-off cluster pod."""
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import subprocess
import sys
import time


# These are the thirteen independent checks on all three historical revisions.
CHECKS = {
    "block_tree", "net_classes", "native_frontend", "aspect_keys", "term_full", "physical_snapshot",
}
HOP_SCALE = {
    "examples/designs/meta-f16-inspired/design.v": (64, 126976),
    "examples/designs/showcase-summit/design.v": (4608, 386208),
}


def read_evidence(lines, design):
    # A filtered native run still marks its skipped checks 0.0s(ok). The corpus
    # emits this final receipt only after running the complete set of checks.
    prefix = "COMPUTWIN_CORPUS_SWEPT "
    receipts = [json.loads(line[len(prefix):]) for line in lines if line.startswith(prefix)]
    if len(receipts) != 1:
        raise ValueError(f"expected one complete corpus receipt for {design}, found {len(receipts)}")
    receipt = receipts[0]
    if (receipt["designs"] != [design] or receipt["shard"] is not None
            or len(receipt["checks"]) != len(CHECKS) or set(receipt["checks"]) != CHECKS):
        raise ValueError(f"unexpected corpus inputs or comparisons: {receipt}")
    summary, = [line for line in lines if line.startswith(f"corpus_sweep {design} ") and " | checks: " in line]
    rows = summary.split(" | checks: ")[1].split(" | ")[0].split()
    checks = {}
    for row in rows:
        match = re.fullmatch(r"(\w+)=([\d.]+)s\(ok\)", row)
        if not match or match[1] in checks:
            raise ValueError(f"incomplete differential comparison: {summary}")
        checks[match[1]] = float(match[2])
    if checks.keys() != CHECKS:
        raise ValueError(f"unexpected differential comparisons: {summary}")
    scale, = [line for line in lines if line.startswith(f"hop_scale {design}:")]
    terminals, edges = HOP_SCALE[design]
    if scale != f"hop_scale {design}: {terminals} terminals x {edges} edges = {terminals * edges}":
        raise ValueError(f"unexpected historical hop graph: {scale}")
    return {"summary": summary, "checks": checks, "hop_scale": scale, "receipt": receipt}


def sha256(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as binary:
        for block in iter(lambda: binary.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def compare(tree, design, output, ref):
    command = [
        "cargo", "test", "--release", "--locked", "-p", "fabric-engine",
        "--test", "corpus_sweep",
    ]
    artifacts = subprocess.check_output(
        [*command, "--no-run", "--message-format=json"], cwd=tree, text=True,
    )
    binary, = [
        row["executable"] for line in artifacts.splitlines()
        if (row := json.loads(line)).get("executable") and row["target"]["name"] == "corpus_sweep"
    ]
    env = dict(os.environ, CORPUS_SWEEP_ONLY=design, CORPUS_SWEEP_COUNTS="1", COMPUTWIN_STAGE_TIMING="1")
    env.pop("CORPUS_SWEEP_CHECKS", None)
    env.pop("CORPUS_SWEEP_SHARD", None)
    binary_hash = sha256(binary)
    cpu_before = resource.getrusage(resource.RUSAGE_CHILDREN)
    start = time.monotonic()
    with output.open("w") as log:
        subprocess.run(
            [binary, "every_differential_comparison_holds_across_the_native_corpus",
             "--exact", "--ignored", "--nocapture"], cwd=tree, env=env,
            stdout=log, stderr=subprocess.STDOUT, check=True,
        )
    elapsed = time.monotonic() - start
    cpu_after = resource.getrusage(resource.RUSAGE_CHILDREN)
    lines = output.read_text().splitlines()
    return {
        "source_commit": ref, "rebuilt_binary_sha256": binary_hash,
        "wall_s": elapsed, "cpu_user_s": cpu_after.ru_utime - cpu_before.ru_utime,
        "cpu_system_s": cpu_after.ru_stime - cpu_before.ru_stime,
        **read_evidence(lines, design),
    }


if __name__ == "__main__":
    design, *refs = sys.argv[1:]
    out = Path(os.environ["OUT"])
    report = {}
    for index, ref in enumerate(refs, start=1):
        report[ref] = compare(Path(os.environ[f"SRC_{index}"]), design, out / f"{ref}.log", ref)
    (out / "comparison.json").write_text(json.dumps(report, indent=2))
