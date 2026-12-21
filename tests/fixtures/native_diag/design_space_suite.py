"""Mandatory exhaustive native design-space check used by Make and CI."""
import argparse
from itertools import product
import json
import os
from pathlib import Path
import sys
import tempfile

import authored_choice_suite
import design_space


def verify(report):
    if (report["mode"] != "check" or report["strength"] != "all" or not report["complete"]
            or report["failed_cases"] or set(report["families"]) != set(design_space.DOMAINS)):
        raise ValueError("incomplete exhaustive design-space check")
    total = 0
    for family, dimensions in design_space.DOMAINS.items():
        cases = report["families"][family]["cases"]
        remaining = set(product(*dimensions.values()))
        for case in cases:
            params = case["parameters"]
            row = tuple(params[name] for name in dimensions)
            if set(params) != set(dimensions) or row not in remaining or case.get("status") != "verified":
                raise ValueError(f"{family}: unexpected, duplicate, or unverified case {params}")
            remaining.remove(row)
        if remaining:
            raise ValueError(f"{family}: missing {len(remaining)} parameter assignments")
        total += len(cases)
    return total


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scratch", type=Path, required=True)
    args = parser.parse_args()
    args.scratch.mkdir(parents=True, exist_ok=True)
    authored_choice_suite.run(args.scratch)
    out = Path(tempfile.mkdtemp(prefix="design-space-", dir=args.scratch)) / "check"
    print(f"Exhaustive design-space report: {out / 'coverage.json'}", flush=True)
    os.environ.setdefault("RAYON_NUM_THREADS", "2")
    settings = argparse.Namespace(mode="check", strength="all", limit=None, out=out)
    if design_space.run(settings, design_space.DOMAINS, jobs=4):
        return 1
    count = verify(json.loads((out / "coverage.json").read_text()))
    print(f"Exhaustive design space: {count} verified designs across {len(design_space.DOMAINS)} families",
          flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
