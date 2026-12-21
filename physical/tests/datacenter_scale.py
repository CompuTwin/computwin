"""Measure the production CLI on the unchanged tiny and full 2 GW designs on one host."""

import argparse
import json
import math
import os
import platform
import sqlite3
from statistics import median
import subprocess
import sys
import tempfile
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
DESIGNS = {
    "tiny": ROOT / "examples/designs/minimal-leaf-spine/design.json",
    "2gw": ROOT / "tests/fixtures/verilog/hyperscale-2gw/design.json",
}


def measure(args, env, errors):
    with errors.open("w") as log:
        start = time.monotonic()
        with subprocess.Popen([env.get("COMPUTWIN_BIN", "computwin"), *args], env=env,
                              stdout=subprocess.DEVNULL, stderr=log) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
        seconds = time.monotonic() - start
    if child.returncode:
        raise RuntimeError(f"{args[0]} exited {child.returncode}\n{errors.read_text()[-4000:]}")
    # Darwin reports bytes and Linux reports KiB. This is the largest process
    # RSS reported by wait4, not the simultaneous RSS of the entire process tree.
    peak = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
    return {"seconds": seconds, "peak_process_rss_bytes": peak}


def sample(name, directory):
    source = DESIGNS[name]
    archive = directory / "saved.graph"
    saved = archive / "model.sqlite"
    errors = directory / "stderr"
    env = os.environ.copy()
    env.pop("COMPUTWIN_STAGE_TIMING", None)
    build = measure(["build", source, "-o", archive], env, errors)
    validate = measure(["validate", source], env, errors)
    reopen = measure(["validate", saved], env, errors)
    with sqlite3.connect(saved) as db:
        checks = db.execute("select count(*) from validation").fetchone()[0]
        if checks != 6:
            raise ValueError(f"{name}: expected six saved design checks, found {checks}")
        if name == "2gw":
            for part, expected in [("scope.hall", 192), ("scope.row", 1536), ("leaf", 49152)]:
                rows = db.execute(
                    "select placements from physical_term join component on owner=definition "
                    "where base is null and json_extract(bound,'$.specification.id')=?",
                    (f"hyperscale.{part}.v1",),
                ).fetchall()
                if sum(int(row[0]) for row in rows) != expected:
                    raise ValueError(f"{part}: expected {expected} placements, got {rows}")
    # Keep instrumentation out of the timed builds. These counters come from
    # the build's fact tables, independently of how many rows SQLite stores.
    measure(["build", source, "-o", directory / "instrumented.graph"], dict(env, COMPUTWIN_STAGE_TIMING="1"), errors)
    with errors.open() as log:
        work, = [json.loads(line.removeprefix("physical_build_work ")) for line in log
                 if line.startswith("physical_build_work ")]
    return {"design": name, "manifest": str(source.relative_to(ROOT)), "host": platform.node(),
            "build": build, "validate_source": validate, "validate_saved": reopen,
            "snapshot_bytes": saved.stat().st_size, "checks": checks, "work": work}


def scale_gaps(rows):
    trials = {name: {} for name in DESIGNS}
    for row in rows:
        samples = trials[row["design"]]
        trial = row["trial"]
        if trial in samples:
            raise ValueError(f"duplicate trial {trial} for {row['design']}")
        samples[trial] = row
    if trials["tiny"].keys() != trials["2gw"].keys() or len(trials["tiny"]) < 3:
        raise ValueError("scale qualification requires at least three paired trials")
    gaps = {}
    for operation in ("build", "validate_source", "validate_saved"):
        times = {}
        for design, samples in trials.items():
            seconds = [row[operation]["seconds"] for row in samples.values()]
            if any(not math.isfinite(t) or t <= 0 for t in seconds):
                raise ValueError(f"invalid {design} time for {operation}")
            times[design] = median(seconds)
        gaps[operation] = times["2gw"] - times["tiny"]
    return gaps


def compare_gaps(baseline, candidate):
    limits = scale_gaps(baseline)
    gaps = scale_gaps(candidate)
    for operation, gap in gaps.items():
        if gap > limits[operation]:
            raise ValueError(f"{operation} 2 GW minus tiny gap grew from "
                             f"{limits[operation]:.6f} to {gap:.6f} seconds")
    return gaps


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--design", choices=DESIGNS, action="append",
                        help="measure one design (default: both)")
    parser.add_argument("--repeats", type=int, default=1)
    parser.add_argument("--baseline", type=Path,
                        help="fail if any median 2 GW minus tiny gap exceeds this JSONL run")
    args = parser.parse_args()
    if args.baseline and (args.repeats < 3 or args.design):
        parser.error("--baseline requires both designs and at least three repeats")
    baseline = None
    if args.baseline:
        with args.baseline.open() as source:
            baseline = [json.loads(line) for line in source]
        scale_gaps(baseline)
    rows = []
    if args.repeats < 1:
        parser.error("--repeats must be positive")
    for trial in range(1, args.repeats + 1):
        for name in args.design or DESIGNS:
            with tempfile.TemporaryDirectory() as tmp:
                row = {"trial": trial, **sample(name, Path(tmp))}
                print(json.dumps(row), flush=True)
                rows.append(row)
    if baseline is not None:
        print("Qualified median gaps in seconds", compare_gaps(baseline, rows), file=sys.stderr)


if __name__ == "__main__":
    main()
