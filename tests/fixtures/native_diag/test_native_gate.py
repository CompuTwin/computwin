"""Tests for the native Verilog gate lanes (RT-ARCH-380). Run: python3 -m pytest tests/fixtures/native_diag
(or python3 -m unittest). Integration cases need COMPUTWIN_BIN and yosys; they run on the pod
and are skipped locally when prerequisites are absent. The canonical gate runs Oracle early,
then requires every Integration test after selecting the exact-source binary snapshot."""
import json, os, shutil, subprocess, sys, tempfile, unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import native_gate as g

HAVE_BIN = Path(g.computwin()).is_file() and shutil.which(os.environ.get("COMPUTWIN_YOSYS", "yosys"))


class Oracle(unittest.TestCase):
    def test_receipt_archive_accepts_current_format_and_rejects_old(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "receipt.json"
            receipt = {"format": "computwin.native-diag-receipt/v1", "lane": "bugs",
                       "cases": 4, "failures": 0}
            def verify():
                return subprocess.run([sys.executable, str(Path(g.__file__)), "verify-receipt",
                                       "--out", d, "--only", "bugs"], capture_output=True)
            path.write_text(json.dumps(receipt))
            self.assertEqual(verify().returncode, 0)
            receipt["format"] = "racktwin.native-diag-receipt/v1"
            path.write_text(json.dumps(receipt))
            self.assertNotEqual(verify().returncode, 0)

    def test_receipt_archive_rejects_wrong_lane_and_failed_or_empty_coverage(self):
        with tempfile.TemporaryDirectory() as d:
            g.write_receipt(Path(d), "bugs", {"cases": 4}, [])
            path = Path(d) / "receipt.json"
            original = json.loads(path.read_text())
            self.assertEqual(original["format"], "computwin.native-diag-receipt/v1")
            for changes in ({"lane": "fixed"}, {"failures": 1}, {"cases": 0}, {"cases": True}):
                with self.subTest(changes=changes):
                    path.write_text(json.dumps({**original, **changes}))
                    self.assertNotEqual(g.verify_receipt(Path(d), "bugs"), 0)

    def test_project_inputs_resolve_from_symlinked_directory(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            real = root / "nested" / "projects"
            real.mkdir(parents=True)
            alias = root / "alias"
            alias.symlink_to(real, target_is_directory=True)
            path = g.write_project(alias / "clos", "clos", g.CLOS_V,
                                   {"K": 2, "PODS": 1}, constraints="")
            manifest = json.loads(path.read_text())
            parent = path.resolve().parent
            for key, expected in (
                ("library_dirs", g.LIBS),
                ("specifications", [g.SPEC]),
                ("sources", [real / "clos" / "design.v"]),
                ("constraints", [real / "clos" / "constraints.tcl"]),
            ):
                with self.subTest(input=key):
                    self.assertEqual(
                        [(parent / value).resolve() for value in manifest[key]],
                        [value.resolve() for value in expected],
                    )
                    self.assertTrue(all((parent / value).exists() for value in manifest[key]))

    def test_clos_formula_matches_known_example(self):
        # examples/designs/clos (K=4, PODS=3) inspects to 16 switches and 24 cables.
        e = g.expected("clos", {"K": 4, "PODS": 3})
        self.assertEqual((e["switches"], e["cables"]), (16, 24))

    def test_link_oracle_size_matches_cable_count(self):
        for f, p in (("clos", {"K": 6, "PODS": 4}), ("leaf_spine", {"LEAVES": 4, "SPINES": 2, "LINKS_PER_PAIR": 2})):
            self.assertEqual(len(g.expected_links(f, p)), g.expected(f, p)["cables"])

    def test_direct_family_oracles(self):
        # Extent-two torus dimensions keep two distinct cables (grid.v header).
        self.assertEqual(g.expected("torus", {"X": 2, "Y": 2})["cables"], 8)
        self.assertEqual(g.expected("mesh", {"X": 3, "Y": 2})["cables"], 7)
        self.assertEqual(g.expected("hypercube", {"D": 3})["cables"], 12)
        # examples/designs/dragonfly minus endpoints: 4*6 local + 6 global.
        self.assertEqual(g.expected("dragonfly", {"GROUPS": 4, "ROUTERS": 4, "LINKS_PER_PAIR": 1,
                                                  "GLOBAL_PORTS_PER_ROUTER": 1})["cables"], 30)
        self.assertFalse(g.expected("torus", {"X": 1, "Y": 3})["valid"])
        self.assertFalse(g.expected("dragonfly", {"GROUPS": 4, "ROUTERS": 2, "LINKS_PER_PAIR": 2,
                                                  "GLOBAL_PORTS_PER_ROUTER": 1})["valid"])

    def test_fixed_projects_are_documented_and_exist(self):
        for spec in json.loads(g.DIMENSIONS.read_text())["fixed_projects"]:
            self.assertTrue((g.ROOT / spec["project"]).is_file(), spec["project"])
            self.assertTrue(spec["basis"])

    def test_domains_cover_valid_and_rejected(self):
        spec = json.loads(g.DIMENSIONS.read_text())
        flags = [g.expected(f, p)["valid"] for f, d in spec["families"].items() for p in g.points(f, d["dimensions"])]
        self.assertIn(True, flags)
        self.assertIn(False, flags)

    def test_retired_obligations_have_reasons(self):
        for r in json.loads(g.DIMENSIONS.read_text())["retired_obligations"]:
            self.assertTrue(r["obligation"] and len(r["reason"]) > 20)

    def test_degree_oracle_rejects_foreign_endpoint(self):
        j = {"switches": {"a": "leaf"}, "links": [["a/p0", "zz/p0"]]}
        with self.assertRaises(AssertionError):
            g.observed_degrees(j)


@unittest.skipUnless(HAVE_BIN, "needs computwin binary and yosys (pod)")
class Integration(unittest.TestCase):
    def test_small_matrix_slice_is_green(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(g.run_matrix(Path(d), limit=3), 0)

    def test_wrong_oracle_goes_red(self):
        params = {"K": 4, "PODS": 2}
        want = g.expected("clos", params)
        links = g.expected_links("clos", params)
        # Swap the destinations of two connected ports without changing any switch's degree.
        first, second = (sorted(pair) for pair in sorted(links, key=lambda pair: sorted(pair))[:2])
        self.assertNotEqual(first[0], second[0])
        self.assertNotEqual(first[1], second[1])
        swapped = (links - {frozenset(first), frozenset(second)}) | {
            frozenset((first[0], second[1])), frozenset((second[0], first[1]))}
        self.assertEqual(len(links), len(swapped))
        with tempfile.TemporaryDirectory() as d:
            with patch.object(g, "expected", return_value={**want, "cables": want["cables"] + 1}):
                errors = g.check_point(Path(d) / "count", "clos", params)
                self.assertTrue(any("cables " in error for error in errors), errors)
            with patch.object(g, "expected_links", return_value=swapped), patch.object(
                g, "expected", return_value={**want, "tiers": list(reversed(want["tiers"]))}
            ):
                errors = g.check_point(Path(d) / "wiring", "clos", params)
                self.assertTrue(any("port-level wiring differs" in error for error in errors), errors)
                self.assertTrue(any("tiers " in error for error in errors), errors)
                self.assertFalse(any("degree" in error for error in errors), errors)

    def test_bug_lane_is_green(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(g.run_bugs(Path(d)), 0)


if __name__ == "__main__":
    unittest.main()
