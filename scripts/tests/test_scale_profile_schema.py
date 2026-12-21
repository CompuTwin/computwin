"""RT-ARCH-051 box 2: versioned scale profiles and fail-closed result checking.

Every docs/performance/profiles/*.json must validate against
docs/performance/profile.schema.json, and ``scripts/scale_profile.py`` must
reject a result that is incomplete, incomparable, or over its threshold or
resource ceiling. The run cases drive ``--run`` with a stub test executable
(``--executable``) so the measurement path is exercised without cargo.
"""

from __future__ import annotations

import copy
import hashlib
import json
import os
import stat
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import scale_profile as sp  # noqa: E402

PROFILE_DIR = ROOT / "docs/performance/profiles"
SCRIPT = ROOT / "scripts/scale_profile.py"

STUB = textwrap.dedent(
    """\
    #!{python}
    import os, sys, time
    mode = os.environ.get("STUB_MODE", "ok")
    if mode == "crash":
        sys.exit(101)
    if mode == "hang":
        time.sleep(30)
    if mode == "zero_tests":
        print("test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out")
        sys.exit(0)
    blob = bytearray(int(os.environ.get("STUB_BYTES", "0")))
    for phase in os.environ.get("STUB_PHASES", "").split(","):
        if phase:
            print(f"COMPUTWIN_SCALE_PHASE phase={{phase}} elapsed_ms=1", file=sys.stderr)
    print("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out")
    """
)


def synthetic_profile(**overrides) -> dict:
    machine = sp.machine_identity()
    profile = {
        "schema": sp.PROFILE_SCHEMA,
        "profile_id": "synthetic-v1",
        "version": 1,
        "status": "active",
        "description": "unit-test profile",
        "generator": {
            "kind": "cargo-test",
            "package": "fabric-verify",
            "package_dir": "crates/fabric-verify",
            "test_target": "hyperscale_scale_ladder",
            "test_name": "nightly_full_hall_executes_declared_full_pipeline",
            "ignored": True,
            "cargo_profile": "release",
        },
        "inputs": [],
        "phases": {"marker": None, "names": []},
        "hardware_class": {
            "id": "this-host",
            "cpu_model": machine["cpu_model"],
            "logical_cpus": machine["logical_cpus"],
            "cpu_quota": machine["cpu_quota"],
            "memory_limit_bytes": machine["memory_limit_bytes"],
        },
        "resource_ceiling": {"memory_bytes": 4 * 1024**3, "timeout_seconds": 20,
                             "basis": "unit test"},
        "state": {"cache": "warm-binary", "warmup_repetitions": 1},
        "repetitions": 3,
        "statistics": {"wall_seconds": "median", "peak_rss_kib": "max"},
        "threshold_rule": {
            "wall_seconds_factor": 1.5,
            "peak_rss_kib_factor": 1.25,
            "basis": "unit test",
        },
        "threshold": {
            "wall_seconds": 10.0,
            "peak_rss_kib": 3 * 1024 * 1024,
            "calibration_result_sha256": "0" * 64,
        },
        "release_required": False,
    }
    profile.update(overrides)
    return profile


class ScaleProfileSchemaTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.stub = self.dir / "stub-test"
        self.stub.write_text(STUB.format(python=sys.executable))
        self.stub.chmod(self.stub.stat().st_mode | stat.S_IEXEC)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def write(self, name: str, value: dict) -> Path:
        path = self.dir / name
        path.write_text(json.dumps(value))
        return path

    def run_profile(self, profile: dict, **env: str) -> dict:
        path = self.write("profile.json", profile)
        result = self.dir / "result.json"
        proc = subprocess.run(
            [sys.executable, str(SCRIPT), "--run", str(path), "--executable", str(self.stub),
             "--out", str(result)],
            cwd=ROOT, env={**os.environ, **env}, capture_output=True, text=True, timeout=120,
        )
        self.assertTrue(result.is_file(), proc.stdout + proc.stderr)
        return json.loads(result.read_text())

    # --- the named closure test -------------------------------------------------
    def test_profiles_validate_and_threshold_failure_is_detected(self) -> None:
        profiles = sorted(PROFILE_DIR.glob("*.json"))
        ids = {p.stem for p in profiles}
        self.assertTrue({"small-regression-v1", "named-2gw-v1"} <= ids, ids)
        for path in profiles:
            with self.subTest(profile=path.name):
                profile = json.loads(path.read_text())
                self.assertEqual(sp.validate_profile(profile), [])
                self.assertEqual(profile["profile_id"], path.stem)
        self.assertEqual(profile["schema"], sp.PROFILE_SCHEMA)
        # A complete comparable result passes; 1% over the memory threshold fails.
        profile = synthetic_profile()
        result = self.run_profile(profile, STUB_BYTES=str(8 * 1024 * 1024))
        self.assertEqual(result["status"], "complete", result)
        self.assertEqual(sp.check(profile, result), [])
        peak = max(s["peak_rss_kib"] for s in result["samples"] if not s["warmup"])
        over = copy.deepcopy(profile)
        over["threshold"]["peak_rss_kib"] = int(peak / 1.01)
        self.assertTrue(any("peak_rss_kib" in e for e in sp.check(over, result)))
        ceiling = copy.deepcopy(profile)
        ceiling["resource_ceiling"]["memory_bytes"] = int(peak * 1024 / 1.01)
        self.assertTrue(any("resource ceiling" in e for e in sp.check(ceiling, result)))
        slow = copy.deepcopy(profile)
        slow["threshold"]["wall_seconds"] = 0.000001
        self.assertTrue(any("wall_seconds" in e for e in sp.check(slow, result)))

    def test_scale_profile_v1_is_read_and_another_version_is_rejected(self) -> None:
        path = PROFILE_DIR / "small-regression-v1.json"
        shipped = path.read_text()
        self.assertEqual(sp.PROFILE_SCHEMA, "computwin.scale-profile/v1")
        schema_doc = json.loads(sp.PROFILE_SCHEMA_PATH.read_text())
        self.assertEqual(schema_doc["$id"], sp.PROFILE_SCHEMA)
        self.assertEqual(schema_doc["properties"]["schema"]["const"], sp.PROFILE_SCHEMA)
        profile = json.loads(shipped)
        self.assertEqual(profile["schema"], sp.PROFILE_SCHEMA)
        self.assertEqual(sp.validate_profile(profile), [])
        self.assertEqual(path.read_text(), shipped)

        for probe in ("computwin.scale-profile/v2", ""):
            probed = dict(profile)
            probed["schema"] = probe
            with self.subTest(probe=probe):
                self.assertEqual(
                    sp.validate_profile(probed),
                    [f"unsupported scale profile format: found {probe}, "
                     "accepted computwin.scale-profile/v1"])
        self.assertEqual(path.read_text(), shipped)

    def test_scale_result_v1_is_read_and_another_version_is_rejected(self) -> None:
        schema_doc = json.loads(sp.RESULT_SCHEMA_PATH.read_text())
        self.assertEqual(sp.RESULT_SCHEMA, "computwin.scale-result/v1")
        self.assertEqual(schema_doc["$id"], sp.RESULT_SCHEMA)
        self.assertEqual(schema_doc["properties"]["schema"]["const"], sp.RESULT_SCHEMA)
        result = self.run_profile(synthetic_profile())
        self.assertEqual(result["schema"], sp.RESULT_SCHEMA)
        self.assertEqual(sp.validate_result(result), [])

        for probe in ("computwin.scale-result/v2", ""):
            probed = dict(result)
            probed["schema"] = probe
            with self.subTest(probe=probe):
                self.assertEqual(
                    sp.validate_result(probed),
                    [f"unsupported scale result format: found {probe}, "
                     "accepted computwin.scale-result/v1"])

    def test_retained_calibration_results_are_v1_and_bound_by_the_profile(self) -> None:
        calibration = (ROOT / "docs/performance/results"
                       / "small-regression-v1.calibration.galatheus-milan-pod.json")
        check = (ROOT / "docs/performance/results"
                 / "small-regression-v1.check.galatheus-milan-pod.json")
        for retained in (calibration, check):
            with self.subTest(retained=retained.name):
                self.assertEqual(sp.validate_result(json.loads(retained.read_text())), [])
        profile = json.loads((PROFILE_DIR / "small-regression-v1.json").read_text())
        self.assertEqual(
            profile["threshold"]["calibration_result_sha256"],
            hashlib.sha256(calibration.read_bytes()).hexdigest())

    def test_profile_missing_threshold_fails_schema_validation(self) -> None:
        profile = synthetic_profile()
        del profile["threshold"]
        self.assertTrue(sp.validate_profile(profile))
        calibrating = synthetic_profile(status="calibrating", threshold=None)
        self.assertEqual(sp.validate_profile(calibrating), [])
        active_null = synthetic_profile(threshold=None)
        self.assertTrue(sp.validate_profile(active_null))

    def test_calibrating_profile_never_passes_check(self) -> None:
        profile = synthetic_profile(status="calibrating", threshold=None)
        result = self.run_profile(profile)
        self.assertEqual(result["status"], "complete", result)
        self.assertTrue(any("calibrating" in e for e in sp.check(profile, result)))

    def test_failed_timeout_and_zero_test_runs_fail_closed(self) -> None:
        profile = synthetic_profile()
        for mode, status in (("crash", "failed"), ("zero_tests", "failed"),
                             ("hang", "timeout")):
            with self.subTest(mode=mode):
                p = copy.deepcopy(profile)
                p["resource_ceiling"]["timeout_seconds"] = 2
                p["repetitions"], p["state"]["warmup_repetitions"] = 1, 0
                result = self.run_profile(p, STUB_MODE=mode)
                self.assertEqual(result["status"], status)
                self.assertTrue(sp.check(p, result))

    def test_incomparable_hardware_or_profile_fails(self) -> None:
        profile = synthetic_profile()
        result = self.run_profile(profile)
        other = copy.deepcopy(profile)
        other["hardware_class"]["cpu_model"] = "Some Other CPU"
        self.assertTrue(any("incomparable" in e for e in sp.check(other, result)))
        changed = copy.deepcopy(profile)
        changed["repetitions"] = 4
        self.assertTrue(any("profile_sha256" in e for e in sp.check(changed, result)))

    def test_declared_phases_must_all_appear_in_order(self) -> None:
        profile = synthetic_profile(phases={
            "marker": "COMPUTWIN_SCALE_PHASE", "names": ["a", "b"]})
        good = self.run_profile(profile, STUB_PHASES="a,b")
        self.assertEqual(good["status"], "complete", good)
        bad = self.run_profile(profile, STUB_PHASES="b")
        self.assertEqual(bad["status"], "failed")

    def test_calibration_derives_threshold_by_the_declared_rule(self) -> None:
        profile = synthetic_profile(status="calibrating", threshold=None)
        result = self.run_profile(profile)
        path = self.write("calibration.json", result)
        threshold = sp.derive_threshold(profile, result, path.read_bytes())
        walls = [s["wall_seconds"] for s in result["samples"] if not s["warmup"]]
        peaks = [s["peak_rss_kib"] for s in result["samples"] if not s["warmup"]]
        self.assertGreaterEqual(threshold["wall_seconds"], max(walls) * 1.5)
        self.assertEqual(threshold["peak_rss_kib"], -(-max(peaks) * 125 // 100))
        self.assertEqual(len(threshold["calibration_result_sha256"]), 64)


if __name__ == "__main__":
    unittest.main()
