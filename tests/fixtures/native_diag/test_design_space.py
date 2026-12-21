"""Independent checks of the explorer's coverage claims."""
from itertools import combinations, product
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import design_space as explorer
import design_space_suite as suite


class DesignSpace(unittest.TestCase):
    def test_every_reachable_interaction_has_a_witness_in_its_own_outcome(self):
        dims = {"GROUPS": [2, 3, 4], "ROUTERS": [1, 2, 3], "LINKS_PER_PAIR": [1, 2],
                "GLOBAL_PORTS_PER_ROUTER": [1, 2]}
        for strength in ("2", "3", "all"):
            cases, stats, _ = explorer.explore("dragonfly", dims, strength, None)
            width = len(dims) if strength == "all" else int(strength)
            def targets(rows):
                return {tuple(zip(keys, (row[k] for k in keys)))
                        for row in rows for keys in combinations(dims, width)}
            for expected, valid in [("valid", True), ("guard_rejected", False)]:
                rows = [dict(zip(dims, r)) for r in product(*dims.values())]
                rows = [r for r in rows if explorer.gate.dragonfly_valid(r) == valid]
                selected = [c["parameters"] for c in cases if c["expected"] == expected]
                self.assertTrue(all(row in rows for row in selected))
                self.assertEqual(targets(rows), targets(selected))
                self.assertEqual(stats[expected]["targets"], len(targets(rows)))
                self.assertEqual(stats[expected]["selected_targets"], len(targets(rows)))
                self.assertEqual(len(selected), len({tuple(r.values()) for r in selected}))

    def test_failed_witness_is_retained_and_never_credited_as_verified(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out"
            def broken(directory, family, params):
                directory.mkdir()
                return ["incorrect physical wiring"]
            with patch.object(explorer.gate, "check_point", side_effect=broken), patch.object(
                sys, "argv", ["explorer", "check", "--family", "clos", "--limit", "2",
                              "--out", str(out)]
            ):
                self.assertEqual(explorer.main(), 1)
            report = json.loads((out / "coverage.json").read_text())
            self.assertEqual(report["failed_cases"], 2)
            for counts in report["families"]["clos"]["coverage"].values():
                self.assertEqual(counts["selected_targets"], 1)
                self.assertEqual(counts["verified_targets"], 0)
            self.assertEqual(len(list(out.glob("clos-*"))), 2)

    def test_normal_suite_rejects_a_missing_duplicate_or_unchecked_design(self):
        domains = {"clos": {"K": [2], "PODS": [1, 2]}}
        cases = [{"parameters": {"K": 2, "PODS": n}, "status": "verified"} for n in (1, 2)]
        report = {"mode": "check", "strength": "all", "complete": True, "failed_cases": 0,
                  "families": {"clos": {"cases": cases}}}
        with patch.object(explorer, "DOMAINS", domains):
            self.assertEqual(suite.verify(report), 2)
            for bad in (cases[:1], [cases[0], cases[0]], [cases[0], dict(cases[1], status="failed")]):
                report["families"]["clos"]["cases"] = bad
                with self.assertRaises(ValueError):
                    suite.verify(report)

    def test_interruption_preserves_completed_checks(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out"
            def stop_after_first(directory, family, params):
                if params["PODS"] == 2:
                    raise KeyboardInterrupt
                directory.mkdir()
                return []
            with patch.object(explorer.gate, "check_point", side_effect=stop_after_first), patch.object(
                sys, "argv", ["explorer", "check", "--family", "clos", "--values", "K=2",
                              "--values", "PODS=1,2", "--out", str(out)]
            ), self.assertRaises(KeyboardInterrupt):
                explorer.main()
            report = json.loads((out / "coverage.json").read_text())
            self.assertFalse(report["complete"])
            self.assertEqual(report["families"]["clos"]["coverage"]["valid"]["verified_targets"], 1)

    def test_generate_emits_native_project_and_scoped_domain(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out"
            subprocess.run([sys.executable, explorer.__file__, "generate", "--family", "clos",
                            "--values", "K=4", "--values", "PODS=2,5", "--out", out], check=True)
            manifests = list(out.glob("*/design.json"))
            self.assertEqual(len(manifests), 2)
            for manifest in manifests:
                data = json.loads(manifest.read_text())
                self.assertTrue((manifest.parent / data["sources"][0]).is_file())
                self.assertEqual(data["parameters"]["K"], 4)
                self.assertEqual(data["format"], "computwin.design.v1")
            report = json.loads((out / "coverage.json").read_text())
            self.assertEqual(report["families"]["clos"]["dimensions"]["PODS"], [2, 5])


if __name__ == "__main__":
    unittest.main()
