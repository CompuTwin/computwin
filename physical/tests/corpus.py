"""Build the authored corpus and verify analytical physical invariants and expected failures."""
import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile
import time

TESTS_DIR = Path(__file__).resolve().parent
if str(TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(TESTS_DIR))

from invariants import verify_physical_invariants

ROOT = TESTS_DIR.parents[1]
DESIGNS = ROOT / "examples/designs"
FIXTURES = ROOT / "tests/fixtures/verilog"

# A pipe can contain Rust tracing records before the CLI's diagnostic.
TRACE_PREFIX = re.compile(
    r"^(?:\d{4}-\d{2}-\d{2}T[\d:.]+Z[ \t]+(?:INFO|DEBUG|TRACE)[ \t]+"
    r"[\w:]+: [^\n]*(?:\n|$))+"
)


def diagnostic_body(diagnostic):
    return TRACE_PREFIX.sub("", diagnostic.strip(), count=1)


def _native_failure_checks(stdout):
    return re.findall(r"^\s*✗\s+(\S+)\s+FAIL\s+\((.*)\)\s*$", stdout, re.M)


def rejection_diagnostic_matches(expected, actual, failure_checks, actual_checks=()):
    expected = diagnostic_body(expected).removeprefix("Error: ")
    actual = diagnostic_body(actual).removeprefix("Error: ")
    if not expected or not actual:
        return False
    if expected == "Verilog system model failed native validation":
        if actual_checks:
            return expected == actual and failure_checks == actual_checks
        reported = re.split(r"\n(?=\[[^\]\n]+\] )", actual)
        wanted = [f"[{key}] {message}" for key, message in failure_checks]
        # The native table prints the message. The physical CLI can also append a
        # one-line Debug representation of its structured check details.
        return bool(wanted) and len(reported) == len(wanted) and all(
            got == message or (
                got.startswith(message) and re.fullmatch(r" Object \{[^\n]*\}", got[len(message):])
            )
            for got, message in zip(reported, wanted)
        )
    if actual == expected:
        return True
    wrapper = "; first rejection: "
    return wrapper in expected and actual == expected.split(wrapper, 1)[1]


def check(source, negative=None, *, expect_guard=False, expected_rejection=None, snapshot_check=None):
    with tempfile.TemporaryDirectory() as directory:
        tmp = Path(directory)
        saved_graph = tmp / "candidate.graph"
        cli = ROOT / "physical/computwin"
        start = time.monotonic()
        completed = subprocess.run(
            [cli, "build", source, "-o", saved_graph], capture_output=True, text=True
        )
        candidate = {
            "built": completed.returncode == 0,
            "seconds": round(time.monotonic() - start, 3),
        }
        failed_rows = []
        if completed.returncode:
            candidate["diagnostic"] = completed.stderr.strip()
            failed_rows = _native_failure_checks(completed.stdout)

        validated = subprocess.run([cli, "validate", source], capture_output=True, text=True)
        candidate["source_validation"] = validated.returncode
        source_diagnostic = validated.stderr.strip()

        if negative or expect_guard or expected_rejection:
            diagnostic = candidate.get("diagnostic", "")
            rejection_checks = {
                "no_model_published": not saved_graph.exists(),
                "source_validation_matches_build": validated.returncode != 0
                and bool(diagnostic)
                and diagnostic_body(source_diagnostic) == diagnostic_body(diagnostic)
                and _native_failure_checks(validated.stdout) == failed_rows,
            }
            if negative:
                tokens = (
                    negative["check_name"],
                    f'{negative["uncovered_compute_ports"]} compute NICs',
                )
                rejection_checks["expected_failure"] = all(
                    token in message
                    for message in (diagnostic, source_diagnostic)
                    for token in tokens
                )
            if expected_rejection:
                expected_diag = expected_rejection["diagnostic"]
                build_text = f"{completed.stdout}\n{diagnostic}"
                val_text = f"{validated.stdout}\n{source_diagnostic}"
                rejection_checks["expected_diagnostic"] = (
                    expected_diag in build_text and expected_diag in val_text
                )
                wanted_checks = expected_rejection.get("failed_checks", []) * expected_rejection.get(
                    "failed_check_count", 1
                )
                rejection_checks["expected_failed_checks"] = (
                    [name for name, _ in failed_rows] == wanted_checks
                )
            if expect_guard:
                rejection_checks["expected_guard_diagnostics"] = all(
                    "rt_error" in message or "guard" in message
                    for message in (source_diagnostic, diagnostic)
                )
            return {
                "expected": "guard rejection" if expect_guard else "rejection",
                "passed": not candidate["built"] and all(rejection_checks.values()),
                "rejection_checks": rejection_checks,
                "candidate": candidate,
            }

        passed = candidate["built"]
        if candidate["built"]:
            model_db = saved_graph / "model.sqlite"
            offline_env = dict(os.environ, COMPUTWIN_YOSYS="/no-source/yosys")
            saved = subprocess.run(
                [cli, "validate", saved_graph], env=offline_env, capture_output=True, text=True
            )
            candidate["saved_validation"] = saved.returncode
            same_checks = (
                validated.returncode == saved.returncode == 0 and validated.stdout == saved.stdout
            )
            candidate["same_validation_checks"] = same_checks
            if not same_checks:
                candidate["validation_diagnostic"] = (
                    validated.stderr or saved.stderr or validated.stdout or saved.stdout
                )[:1600]

            report = subprocess.run(
                [cli, "report", saved_graph], env=offline_env, capture_output=True, text=True
            )
            with closing(sqlite3.connect(model_db)) as db:
                expected_report = [
                    json.loads(row)
                    for (row,) in db.execute("select result from validation order by position")
                ]
            try:
                reported = json.loads(report.stdout)
            except ValueError:
                reported = None
            report_ok = report.returncode == 0 and reported == expected_report
            candidate["public_report_matches_validation"] = report_ok
            if not report_ok:
                candidate["report_diagnostic"] = (
                    report.stderr or "public report differs from saved validation rows"
                )[:800]

            invariants_ok = False
            try:
                verify_physical_invariants(model_db)
                invariants_ok = True
            except Exception as error:
                candidate["invariant_error"] = str(error)
            candidate["invariants_verified"] = invariants_ok

            passed = passed and same_checks and report_ok and invariants_ok
            if snapshot_check is not None and passed:
                snapshot_check(model_db)
        return {"expected": "build", "passed": passed, "candidate": candidate}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--fixtures",
        action="store_true",
        help="verify manifests under tests/fixtures/verilog against static expected outcomes",
    )
    args = parser.parse_args()
    if args.fixtures:
        manifest = json.loads((FIXTURES / "validation-outcomes.json").read_text())
        if manifest.get("format") != "computwin.native-fixture-outcomes.v1":
            raise ValueError(f"unexpected fixture outcomes format: {manifest.get('format')!r}")
        outcomes = manifest["outcomes"]
        discovered = {
            str(source.parent.relative_to(FIXTURES)): source
            for source in sorted(FIXTURES.rglob("design.json"))
        }
        if set(discovered) != set(outcomes):
            missing = sorted(set(discovered) - set(outcomes))
            extra = sorted(set(outcomes) - set(discovered))
            raise ValueError(
                f"fixture outcomes manifest out of sync: missing={missing}, extra={extra}"
            )
        passed = True
        for name, source in discovered.items():
            spec = outcomes[name]
            expected_kind = spec["expected"]
            if expected_kind not in ("build", "rejection"):
                raise ValueError(f"invalid expected outcome {expected_kind!r} for {name}")
            result = check(
                source,
                expected_rejection=spec if expected_kind == "rejection" else None,
            )
            print(json.dumps({"fixture": name, **result}), flush=True)
            passed = passed and result["passed"]
        return int(not passed)

    registry = ROOT / "tests/verilog/oracles/corpus-native-manifest.json"
    top = {ROOT / path for path in json.loads(registry.read_text())["examples"]}
    nested = {p.with_name("design.v") for p in DESIGNS.rglob("design.json")}
    negative = json.loads((DESIGNS / "validation-outcomes.json").read_text())["expected_failures"]
    passed = True
    for source in sorted(top | nested):
        folder = str(source.parent.relative_to(DESIGNS))
        result = check(source.with_name("design.json"), negative.get(folder))
        print(json.dumps({"design": folder, **result}), flush=True)
        passed = passed and result["passed"]
    return int(not passed)


if __name__ == "__main__":
    raise SystemExit(main())
