"""Explore finite native Verilog parameter domains with Z3 and the native wiring oracle."""
import argparse
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from itertools import combinations, product
import json
from math import prod
from pathlib import Path
import shutil
import subprocess
import sys

import native_gate as gate
import z3


# The profiles only vary parameters of the existing illustrative fixture hardware.
# Stay within the 16-port leaf/spine wrapper; it has no oversubscription guard.
DOMAINS = {
    "clos": {"K": range(2, 17, 2), "PODS": range(1, 17)},
    "leaf_spine": {"LEAVES": range(1, 9), "SPINES": range(1, 9), "LINKS_PER_PAIR": (1, 2)},
    "mesh": {"X": range(2, 9), "Y": range(1, 9)},
    "torus": {"X": range(1, 9), "Y": range(1, 9)},
    "hypercube": {"D": range(1, 7)},
    "dragonfly": {"GROUPS": range(2, 10), "ROUTERS": range(1, 9),
                  "LINKS_PER_PAIR": range(1, 7), "GLOBAL_PORTS_PER_ROUTER": range(1, 9)},
}


def outcome(family, params):
    # Avoid computing a complete physical wiring diagram for every dragonfly
    # just to classify its guard. The checker still computes that independently.
    if family == "dragonfly":
        valid = gate.dragonfly_valid(params)
    else:
        valid = gate.expected(family, params)["valid"]
    return "valid" if valid else "guard_rejected"


def relation(variables, domains, rows):
    """Encode the oracle's finite relation, sharing identical suffixes."""
    if len(rows) == prod(map(len, domains)):
        return z3.BoolVal(True)
    suffixes = defaultdict(list)
    for head, *tail in rows:
        suffixes[head].append(tuple(tail))
    heads = defaultdict(list)
    for head, tails in suffixes.items():
        heads[tuple(tails)].append(head)
    return z3.Or([z3.And(z3.Or([variables[0] == h for h in values]),
                         relation(variables[1:], domains[1:], tails))
                  for tails, values in heads.items()])


def projections(row, groups):
    return [(group, tuple(row[i] for i in group)) for group in groups]


def explore(family, dimensions, strength, limit):
    names = tuple(dimensions)
    domains = tuple(dimensions.values())
    width = len(names) if strength == "all" else min(int(strength), len(names))
    groups = list(combinations(range(len(names)), width))
    classes = defaultdict(list)
    for row in product(*domains):
        classes[outcome(family, dict(zip(names, row)))].append(row)

    cases = []
    stats = {}
    planners = {}
    for expected, rows in classes.items():
        targets = {target for row in rows for target in projections(row, groups)}
        stats[expected] = {"points": len(rows), "targets": len(targets), "selected_targets": 0,
                           "verified_targets": 0}
        planners[expected] = witnesses(names, domains, rows, groups, targets)

    # Round robin so a bounded run can exercise both sides of a hardware guard.
    while planners and (limit is None or len(cases) < limit):
        for expected, planner in list(planners.items()):
            witness = next(planner, None)
            if witness is None:
                del planners[expected]
                continue
            row, new_targets = witness
            cases.append({"parameters": dict(zip(names, row)), "expected": expected})
            stats[expected]["selected_targets"] += new_targets
            if len(cases) == limit:
                break
    return cases, stats, groups


def witnesses(names, domains, rows, groups, targets):
    variables = [z3.Int(name) for name in names]
    solver = z3.Solver()
    solver.add(*(z3.Or([var == value for value in domain])
                 for var, domain in zip(variables, domains)))
    solver.add(relation(variables, domains, rows))
    covered = set()
    for group, values in sorted(targets):
        if (group, values) in covered:
            continue
        result = solver.check(*(variables[i] == v for i, v in zip(group, values)))
        if result != z3.sat:
            raise RuntimeError(f"no solver witness for oracle target {group}={values}: {result}")
        model = solver.model()
        row = tuple(model[var].as_long() for var in variables)
        added = set(projections(row, groups)) - covered
        covered.update(added)
        yield row, len(added)


def save_report(directory, report):
    pending = directory / "coverage.json.tmp"
    pending.write_text(json.dumps(report, indent=2) + "\n")
    pending.replace(directory / "coverage.json")


def check_cases(out, family, cases, jobs):
    def check(case):
        params = case["parameters"]
        directory = out / gate.point_id(family, params)
        try:
            errors = gate.check_point(directory, family, params)
        except (OSError, ValueError, RuntimeError, AssertionError,
                KeyError, subprocess.SubprocessError) as exc:
            errors = [str(exc) or type(exc).__name__]
        if errors:
            print(f"{directory}: {errors}", file=sys.stderr, flush=True)
        else:
            shutil.rmtree(directory)
        return case, errors

    if jobs == 1:
        yield from map(check, cases)
    else:
        # Build the shared reader before concurrent calls enter its cache.
        gate.wiring_reader()
        with ThreadPoolExecutor(max_workers=jobs) as pool:
            yield from pool.map(check, cases)


def run(args, families, jobs=1):
    args.out.mkdir(parents=True, exist_ok=False)
    report = {"z3_version": z3.get_version_string(), "mode": args.mode,
              "strength": args.strength, "families": {}, "complete": False, "failed_cases": 0}
    try:
        for family, dimensions in families.items():
            cases, stats, groups = explore(family, dimensions, args.strength, args.limit)
            report["families"][family] = {"dimensions": {k: list(v) for k, v in dimensions.items()},
                                          "coverage": stats, "cases": cases}
            verified = defaultdict(set)
            if args.mode == "generate":
                for case in cases:
                    params = case["parameters"]
                    directory = args.out / gate.point_id(family, params)
                    gate.write_project(directory, family, gate.TEMPLATES[family], params)
            elif args.mode == "check":
                results = check_cases(args.out, family, cases, jobs)
                for index, (case, errors) in enumerate(results, 1):
                    if errors:
                        case["errors"] = errors
                        case["status"] = "failed"
                        report["failed_cases"] += 1
                    else:
                        case["status"] = "verified"
                        expected = case["expected"]
                        verified[expected].update(projections(tuple(case["parameters"].values()), groups))
                        stats[expected]["verified_targets"] = len(verified[expected])
                    if errors or index % 25 == 0:
                        save_report(args.out, report)
            print(f"{family}: {len(cases)} selected from {prod(map(len, dimensions.values()))} designs",
                  flush=True)
        report["complete"] = True
    finally:
        save_report(args.out, report)
    return int(bool(report["failed_cases"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["plan", "generate", "check"])
    parser.add_argument("--out", required=True, type=Path, help="new output directory")
    parser.add_argument("--strength", choices=["2", "3", "all"], default="2")
    parser.add_argument("--family", action="append", choices=DOMAINS)
    parser.add_argument("--values", action="append", default=[], metavar="AXIS=V1,V2",
                        help="restrict one axis to listed profile values (requires one --family)")
    parser.add_argument("--limit", type=int, help="maximum selected designs per family")
    args = parser.parse_args()
    if args.limit is not None and args.limit < 1:
        parser.error("--limit must be positive")
    if args.family and len(set(args.family)) != len(args.family):
        parser.error("duplicate --family")
    if args.out.exists():
        parser.error("--out must name a new directory")
    families = {f: DOMAINS[f].copy() for f in (args.family or DOMAINS)}
    if args.values and len(families) != 1:
        parser.error("--values requires exactly one --family")
    seen = set()
    for selection in args.values:
        dims = next(iter(families.values()))
        axis, _, raw = selection.partition("=")
        if axis not in dims or axis in seen:
            parser.error(f"unknown or repeated axis: {axis}")
        try:
            values = sorted({int(v) for v in raw.split(",")})
        except ValueError:
            parser.error(f"expected comma-separated integers for {axis}")
        if not set(values).issubset(dims[axis]):
            parser.error(f"{axis} values must come from {list(dims[axis])}")
        dims[axis] = values
        seen.add(axis)
    return run(args, families)


if __name__ == "__main__":
    sys.exit(main())
