"""RT-ARCH-051 box 4: a missing/skipped/incomparable contractual profile blocks release.

``scripts/scale_profile.py --gate`` is the release-lane verifier. It requires
a complete, comparable, passing result for every profile that a contractual
claim names (and every profile marked ``release_required``).
"""

from __future__ import annotations

import copy
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT / "scripts/tests"))
import scale_profile as sp  # noqa: E402
from test_scale_profile_schema import STUB, synthetic_profile  # noqa: E402


class ScaleProfileGateTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.profiles = base / "profiles"
        self.results = base / "results"
        self.profiles.mkdir()
        self.results.mkdir()
        self.claims = base / "claims.json"
        stub = base / "stub-test"
        stub.write_text(STUB.format(python=sys.executable))
        stub.chmod(0o755)
        self.profile = synthetic_profile(profile_id="contract-v1")
        (self.profiles / "contract-v1.json").write_text(json.dumps(self.profile))
        self.passing = sp.run_profile(self.profile, stub)
        self.assertEqual(sp.check(self.profile, self.passing), [])
        self.write_claims([{"classification": "contractual", "profile_id": "contract-v1"}])

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def write_claims(self, rows: list[dict]) -> None:
        self.claims.write_text(json.dumps({"schema": sp.CLAIMS_SCHEMA,
                                           "claims": rows}))

    def gate(self, result: dict | None) -> list[str]:
        path = self.results / "contract-v1.result.json"
        if result is None:
            path.unlink(missing_ok=True)
        else:
            path.write_text(json.dumps(result))
        return sp.gate(self.claims, self.results, run=False, profiles_dir=self.profiles)

    def test_missing_or_incomparable_scale_profile_result_fails_release(self) -> None:
        self.assertEqual(self.gate(self.passing), [])  # control: complete comparable result
        self.assertTrue(any("missing" in e for e in self.gate(None)))
        skipped = dict(self.passing, status="skipped")
        self.assertTrue(self.gate(skipped))
        for status in ("killed", "timeout", "failed"):
            with self.subTest(status=status):
                self.assertTrue(self.gate(dict(self.passing, status=status, failure=status)))
        other = copy.deepcopy(self.passing)
        other["machine"]["cpu_model"] = "Different CPU"
        self.assertTrue(any("incomparable" in e for e in self.gate(other)))
        partial = copy.deepcopy(self.passing)
        partial["samples"] = partial["samples"][:1]
        self.assertTrue(self.gate(partial))
        over = copy.deepcopy(self.profile)
        over["threshold"]["wall_seconds"] = 1e-9
        (self.profiles / "contract-v1.json").write_text(json.dumps(over))
        self.assertTrue(any("wall_seconds" in e for e in self.gate(self.passing)))

    def test_exact_warmup_and_measured_counts_are_required(self) -> None:
        self.assertEqual(self.gate(self.passing), [])
        for warmups in (0, 2, 4):
            with self.subTest(warmups=warmups):
                result = copy.deepcopy(self.passing)
                for index, sample in enumerate(result["samples"]):
                    sample["warmup"] = index < warmups
                errors = self.gate(result)
                self.assertTrue(any("warmup samples" in e for e in errors), errors)
                self.assertTrue(any("measured samples" in e for e in errors), errors)

    def test_all_failed_warmups_cannot_pass_without_measured_samples(self) -> None:
        result = copy.deepcopy(self.passing)
        for sample in result["samples"]:
            sample.update(warmup=True, exit_code=101)
        errors = self.gate(result)
        self.assertTrue(errors)
        for sample in result["samples"]:
            self.assertTrue(any(f"sample {sample['label']} did not exit cleanly" in e
                                for e in errors), errors)

    def test_warmup_failure_signal_and_resource_checks_survive_empty_measured_set(self) -> None:
        for mutation, message in (
                ({"exit_code": 101}, "did not exit cleanly"),
                ({"signal": 9}, "did not exit cleanly"),
                ({"wall_seconds": 21}, "timeout ceiling"),
                ({"peak_rss_kib": 5 * 1024**2}, "resource ceiling")):
            for all_warmup in (False, True):
                with self.subTest(mutation=mutation, all_warmup=all_warmup):
                    result = copy.deepcopy(self.passing)
                    if all_warmup:
                        for sample in result["samples"]:
                            sample["warmup"] = True
                    result["samples"][0].update(mutation)
                    self.assertTrue(any(message in e for e in self.gate(result)))

    def test_calibrating_profile_is_refused_even_without_measured_samples(self) -> None:
        profile = dict(self.profile, status="calibrating", threshold=None)
        (self.profiles / "contract-v1.json").write_text(json.dumps(profile))
        for all_warmup in (False, True):
            with self.subTest(all_warmup=all_warmup):
                result = copy.deepcopy(self.passing)
                if all_warmup:
                    for sample in result["samples"]:
                        sample["warmup"] = True
                self.assertTrue(any("profile is calibrating" in e for e in self.gate(result)))

    def test_contractual_claim_without_profile_file_fails(self) -> None:
        self.write_claims([{"classification": "contractual", "profile_id": "absent-v1"}])
        self.assertTrue(any("profile file is missing" in e for e in self.gate(self.passing)))
        self.write_claims([{"classification": "contractual"}])
        self.assertTrue(self.gate(self.passing))

    def test_release_required_profile_is_required_without_a_claim(self) -> None:
        self.write_claims([])
        self.assertEqual(self.gate(None), [])  # nothing contractual, nothing required
        required = dict(self.profile, release_required=True)
        (self.profiles / "contract-v1.json").write_text(json.dumps(required))
        self.assertTrue(any("missing" in e for e in self.gate(None)))

    def test_checked_in_catalog_requires_exactly_its_contractual_profiles(self) -> None:
        claims = json.loads(sp.CLAIMS_PATH.read_text())
        contractual = sorted({r["profile_id"] for r in claims["claims"]
                              if r["classification"] == "contractual"})
        flagged = sorted(p.stem for p in sp.PROFILES_DIR.glob("*.json")
                         if json.loads(p.read_text())["release_required"])
        self.assertEqual(sp.required_profiles(claims), sorted(set(contractual + flagged)))

    def test_scale_claims_v1_is_read_and_another_version_is_rejected(self) -> None:
        shipped_path = sp.CLAIMS_PATH
        shipped = shipped_path.read_text(encoding="utf-8")
        self.assertEqual(sp.CLAIMS_SCHEMA, "computwin.scale-claims/v1")
        self.assertEqual(json.loads(shipped)["schema"], sp.CLAIMS_SCHEMA)
        self.assertEqual(self.gate(self.passing), [])
        self.assertEqual(shipped_path.read_text(encoding="utf-8"), shipped)

        for probe in ("computwin.scale-claims/v2", ""):
            probe_path = Path(self.tmp.name) / "probe-claims.json"
            probe_path.write_text(json.dumps({"schema": probe, "claims": []}))
            with self.subTest(probe=probe):
                probe_errors = sp.gate(
                    probe_path, self.results, run=False, profiles_dir=self.profiles)
                self.assertEqual(
                    probe_errors,
                    [f"{probe_path}: unsupported scale claims format: found {probe}, "
                     "accepted computwin.scale-claims/v1"])


if __name__ == "__main__":
    unittest.main()
