#!/usr/bin/env python3
"""Unified E2E V1 runner for CompuTwin (Tiers 1-4, Features F1-F17).

Usage:
  python3 tests/e2e_v1/run.py
  python3 tests/e2e_v1/run.py --mode preflight --json-out /tmp/e2e_v1_preflight.json
  python3 tests/e2e_v1/run.py --tier 1 --feature F5
"""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import importlib
import json
from pathlib import Path
import sys
import time
import traceback
from typing import Any

if __package__ is None or __package__ == "":
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from tests.e2e_v1.harness import (  # noqa: E402
    ClusterGatedError,
    EnvironmentPrerequisiteError,
    RequirementFailure,
    resolve_computwin_bin,
    resolve_hdl_bin,
)
from tests.e2e_v1.registry import REGISTRY  # noqa: E402


TEST_MODULES = (
    "tests.e2e_v1.test_tier1_r3_f01_f04",
    "tests.e2e_v1.test_tier1_r2_f05_f09",
    "tests.e2e_v1.test_tier1_r1_f10_f11",
    "tests.e2e_v1.test_tier1_r4_f12_f17",
    "tests.e2e_v1.test_tier2_r3_f01_f04",
    "tests.e2e_v1.test_tier2_r2_f05_f09",
    "tests.e2e_v1.test_tier2_r1_f10_f11",
    "tests.e2e_v1.test_tier2_r4_f12_f17",
    "tests.e2e_v1.test_tier3_pairwise",
    "tests.e2e_v1.test_tier4_scenarios",
)


def load_all_modules() -> None:
    for mod in TEST_MODULES:
        importlib.import_module(mod)


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="CompuTwin V1 opaque-box E2E test runner")
    parser.add_argument(
        "--mode",
        choices=("strict", "preflight"),
        default="strict",
        help="strict exits 0 iff all local tests pass; preflight classifies registered M1-M6 pending failures",
    )
    parser.add_argument(
        "--tier",
        default="all",
        help="Filter by tier: 1, 2, 3, 4, or all (comma-separated allowed)",
    )
    parser.add_argument(
        "--feature",
        action="append",
        default=[],
        help="Filter by feature ID (e.g., F1..F17; repeatable or comma-separated)",
    )
    parser.add_argument(
        "--case",
        action="append",
        default=[],
        help="Filter by exact case ID (repeatable or comma-separated)",
    )
    parser.add_argument("--json-out", type=Path, default=None, help="Write structured JSON report")
    parser.add_argument("--list", action="store_true", help="List matching test cases and exit")
    parser.add_argument("--fail-fast", action="store_true", help="Stop on first unexpected failure")
    parser.add_argument("-v", "--verbose", action="store_true", help="Print per-case status lines")
    return parser.parse_args(argv)


def _norm_feature_set(values: list[str]) -> set[str]:
    out: set[str] = set()
    for val in values:
        for part in val.split(","):
            tok = part.strip().upper()
            if tok:
                out.add(tok)
    return out


def _norm_tier_set(tier_arg: str) -> set[int]:
    if tier_arg.strip().lower() == "all":
        return {1, 2, 3, 4}
    out: set[int] = set()
    for part in tier_arg.split(","):
        p = part.strip()
        if p:
            out.add(int(p))
    return out


def _norm_case_set(values: list[str]) -> set[str]:
    out: set[str] = set()
    for val in values:
        for part in val.split(","):
            tok = part.strip()
            if tok:
                out.add(tok)
    return out


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    load_all_modules()

    tiers = _norm_tier_set(args.tier)
    features = _norm_feature_set(args.feature)
    case_ids = _norm_case_set(args.case)

    selected = []
    for spec, fn in REGISTRY.all_cases():
        if spec.tier not in tiers:
            continue
        if features and not (features & set(spec.features)):
            continue
        if case_ids and spec.case_id not in case_ids:
            continue
        selected.append((spec, fn))

    if not selected:
        print("Error: 0 selected cases matched filters", file=sys.stderr)
        return 2

    if args.list:
        for spec, _ in selected:
            pending = f" [pending:{spec.pending_milestone}]" if spec.pending_milestone else ""
            cluster = " [cluster]" if spec.cluster_gated else ""
            print(f"{spec.case_id:12s} T{spec.tier} {','.join(spec.features):16s} {spec.title}{pending}{cluster}")
        print(f"Total selected: {len(selected)} (catalog total: {REGISTRY.summary_counts()})")
        return 0

    try:
        comp_bin = resolve_computwin_bin()
        hdl_bin = resolve_hdl_bin()
    except EnvironmentPrerequisiteError as exc:
        print(f"ENVIRONMENT ERROR: {exc}", file=sys.stderr)
        return 2

    print(
        f"CompuTwin E2E V1 Runner | mode={args.mode} | cases={len(selected)} | "
        f"bin={comp_bin} | hdl={hdl_bin}"
    )

    t_start = time.monotonic()
    results: list[dict[str, Any]] = []
    counts: Counter[str] = Counter()
    milestone_counts: Counter[str] = Counter()
    by_tier: dict[int, Counter[str]] = defaultdict(Counter)

    for spec, fn in selected:
        c_t0 = time.monotonic()
        status = "PASS"
        classification = "PASS"
        error_msg = ""
        tb_str = ""
        try:
            fn()
        except ClusterGatedError as exc:
            status = "CLUSTER_GATED"
            classification = "CLUSTER_GATED"
            error_msg = str(exc)
        except RequirementFailure as exc:
            status = "FAIL"
            error_msg = str(exc)
            tb_str = traceback.format_exc()
            if args.mode == "preflight" and spec.pending_milestone:
                classification = f"EXPECTED_PENDING_{spec.pending_milestone}"
                milestone_counts[spec.pending_milestone] += 1
            else:
                classification = "UNEXPECTED_FAILURE"
        except Exception as exc:
            # Non-RequirementFailure exceptions (TypeError, KeyError, FileNotFoundError,
            # EnvironmentPrerequisiteError, etc.) are NEVER masked in preflight.
            status = "ERROR"
            error_msg = f"{type(exc).__name__}: {exc}"
            tb_str = traceback.format_exc()
            classification = "UNEXPECTED_FAILURE"

        elapsed = time.monotonic() - c_t0
        counts[classification] += 1
        by_tier[spec.tier][classification] += 1
        rec = {
            "case_id": spec.case_id,
            "tier": spec.tier,
            "features": list(spec.features),
            "title": spec.title,
            "requirement": spec.requirement,
            "pending_milestone": spec.pending_milestone,
            "cluster_gated": spec.cluster_gated,
            "status": status,
            "classification": classification,
            "elapsed_s": round(elapsed, 3),
            "error": error_msg,
        }
        results.append(rec)

        if args.verbose or classification == "UNEXPECTED_FAILURE":
            tag = classification
            print(f"  [{tag:20s}] {spec.case_id} ({elapsed:.2f}s) - {spec.title}")
            if error_msg and (classification == "UNEXPECTED_FAILURE" or args.verbose):
                first_lines = "\n    ".join(error_msg.splitlines()[:8])
                print(f"    -> {first_lines}")
                if status == "ERROR" and tb_str:
                    for ln in tb_str.splitlines()[-6:]:
                        print(f"       {ln}")

        if args.fail_fast and classification == "UNEXPECTED_FAILURE":
            break

    total_elapsed = time.monotonic() - t_start
    pass_count = counts["PASS"]
    cluster_count = counts["CLUSTER_GATED"]
    unexpected = counts["UNEXPECTED_FAILURE"]
    expected_pending = sum(v for k, v in counts.items() if k.startswith("EXPECTED_PENDING_"))

    print("-" * 78)
    print(
        f"Summary ({total_elapsed:.2f}s): total={len(results)} PASS={pass_count} "
        f"CLUSTER_GATED={cluster_count} EXPECTED_PENDING={expected_pending} "
        f"UNEXPECTED_FAILURE={unexpected}"
    )
    if milestone_counts:
        ms_str = ", ".join(f"{k}={v}" for k, v in sorted(milestone_counts.items()))
        print(f"Pending by milestone: {ms_str}")
    for tier_num in sorted(by_tier):
        t_str = ", ".join(f"{k}={v}" for k, v in sorted(by_tier[tier_num].items()))
        print(f"  Tier {tier_num}: {t_str}")

    report = {
        "schema": "computwin.e2e-v1-report/v1",
        "mode": args.mode,
        "computwin_bin": str(comp_bin),
        "hdl_bin": str(hdl_bin),
        "elapsed_s": round(total_elapsed, 3),
        "catalog_counts": REGISTRY.summary_counts(),
        "summary": {
            "total": len(results),
            "PASS": pass_count,
            "CLUSTER_GATED": cluster_count,
            "EXPECTED_PENDING": expected_pending,
            "UNEXPECTED_FAILURE": unexpected,
            "by_classification": dict(counts),
            "pending_by_milestone": dict(milestone_counts),
        },
        "results": results,
    }
    if args.json_out is not None:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(report, indent=2) + "\n")
        print(f"Wrote JSON report: {args.json_out}")

    if args.mode == "strict":
        return 0 if (unexpected == 0 and expected_pending == 0) else 1
    return 0 if unexpected == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
