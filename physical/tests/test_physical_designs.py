"""Physical answers from the original authored designs."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_reference import DESIGNS, Snapshot, compile_design


class PhysicalDesigns(unittest.TestCase):
    def test_latency_finding_survives_warning_mode(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project = root / "examples/designs/lane-shuffle-800g"
            shutil.copytree(DESIGNS / project.name, project)
            (root / "specifications").symlink_to(DESIGNS.parents[1] / "specifications")
            constraints = project / "constraints.tcl"
            constraints.write_text(constraints.read_text().replace(
                "RT_MAX_LATENCY_PS 30000000", "RT_MAX_LATENCY_PS 1"))
            source = project / "design.json"
            saved = root / "design.graph"
            with self.assertRaisesRegex(ValueError, "over the bound of 1 ps"):
                compile_design(source, saved)
            self.assertFalse(saved.exists())
            output = subprocess.check_output(
                [os.environ.get("COMPUTWIN_BIN", "computwin"), "build", source,
                 "-o", saved, "--constraints", "warn"], text=True)
            self.assertIn("warning: latency domain", output)
            self.assertIn("over the bound of 1 ps", output)
            with Snapshot(saved) as model:
                assessment = model.assessments("latency_bounds")
                self.assertEqual(assessment["constraints"], "warn")
                self.assertIn("over_bound", [d["state"] for d in assessment["domains"]])

    def test_shared_switch_module_preserves_the_tier_of_each_placement(self):
        source = DESIGNS.parents[1] / "tests/fixtures/verilog/switch-tier-instances/design.json"
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph"
            compile_design(source, saved)
            with Snapshot(saved) as model:
                rows = model.db.execute(
                    "select json_extract(value,'$.path'),json_extract(value,'$.tier') "
                    "from physical_fact where collection='switches'"
                )
                expected = {"leaf0": "leaf", "leaf1": "leaf", "spine0": "spine", "spine1": "spine"}
                self.assertEqual(dict(rows), expected)
                cells = dict(model.db.execute("select physical_name,child from cell"))
                self.assertEqual(cells["leaf0"], cells["leaf1"])
                self.assertEqual(cells["spine0"], cells["spine1"])
                self.assertNotEqual(cells["leaf0"], cells["spine0"])
                for name, role in expected.items():
                    bound = model.component(f"{model.top}/{name}")
                    self.assertEqual(bound["specification"]["switch_tier"], role)
                applied = [row for row in model.evaluate() if row["rule"] == "RT_SWITCH_TIER"]
                self.assertEqual([(row["source"], row["expected"]) for row in applied],
                                 [("spine0", "spine"), ("spine1", "spine")])
                tiers, = model.db.execute("select value from design_fact where name='switch_tiers'").fetchone()
                self.assertEqual([entry["name"] for entry in json.loads(tiers)], ["leaf", "spine"])

    def test_binary_shuffle_follows_the_manufactured_mapping_in_both_directions(self):
        design = DESIGNS / "binary-cable-shuffle"
        mapping = json.loads((design / "mapping.json").read_text())["mapping"]
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph"
            compile_design(design / "design.json", saved)
            with Snapshot(saved) as model:
                for i, j in enumerate(mapping):
                    for left, right in [
                        (f"left:f0[{i}]", f"right:f0[{j}]"),
                        (f"right:f1[{i}]", f"left:f1[{j}]"),
                    ]:
                        self.assertEqual(model.inspect("design/" + left)["peers"], ["design/" + right])
                        self.assertEqual(model.inspect("design/" + right)["peers"], ["design/" + left])

    def test_site_to_die_persists_authored_physical_constraints(self):
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph"
            compile_design(DESIGNS / "site-to-die/design.json", saved)
            with Snapshot(saved) as model:
                rules = {r["rule"] for r in model.evaluate()}
                self.assertTrue({"RT_REFERENCE_DESIGNATOR", "RT_RACK_U", "RT_REACHABILITY_TERMINALS"} <= rules)
                row = "design/SITE/hall/row"
                rack = row + "/racks[0]/rack"
                node = rack + "/nodes[0]/node"
                designators = model.physical(node, "reference_designators")
                self.assertEqual(designators["reference_designators"]["board/pkg"]["designator"], "U1")
                other = row + "/racks[1]/rack/nodes[0]/node"
                self.assertEqual(model.physical(other, "reference_designators"), {})
                places = model.physical(rack, "device_rack_placements")["device_rack_placements"]
                self.assertEqual(places["\x01/nodes[0]/node"]["start_u"], 1)
                self.assertEqual(places["\x01/nodes[1]/node"]["start_u"], 3)

    def test_authored_device_preference_selects_the_roomier_switch(self):
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph"
            compile_design(DESIGNS / "rack-to-chip-ranked/design.json", saved)
            with Snapshot(saved) as model:
                self.assertEqual(model.selection()["parameters"]["TOR_PROFILE"], 1)
                self.assertEqual(model.selection()["device_ranks"], [0, 0])
                for name in ("tor_a_switch", "tor_b_switch"):
                    choice = model.device_choice(f"design/rack/{name}")
                    self.assertEqual(choice["device"], f"rack/{name}")
                    self.assertEqual(choice["specification"], "illustrative.tor32.roomy.v1")
                    self.assertEqual(choice["rank"], 0)
                    self.assertTrue(choice["sources"])
                self.assertIsNone(model.device_choice("design/rack"))
                candidates = model.selection()["candidates"]
                self.assertEqual([(c["parameters"]["TOR_PROFILE"], c["feasible"], c["objective_ranks"])
                                  for c in candidates], [(0, True, [[1, 1]]), (1, True, [[0, 0]])])
                self.assertEqual(model.component("design/rack/tor_a_switch")["specification"]["id"],
                                 "illustrative.tor32.roomy.v1")

    def test_die_to_die_conductors_and_switch_forwarding(self):
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph"
            compile_design(DESIGNS / "site-to-die/design.json", saved)
            with Snapshot(saved) as model:
                row = "design/SITE/hall/row"
                die = "/nodes[0]/node/board/pkg/die"
                source = row + "/racks[0]/rack" + die + ":tx"
                target = row + "/racks[1]/rack" + die + ":rx"
                route = model.reachability(source, target)
                self.assertEqual(route["outcome"], "satisfied")
                self.assertEqual(len(route["conductors"]), 7)
                self.assertEqual(sum(c["length"]["value"] for c in route["conductors"]), 9100)
                self.assertEqual([c["medium"] for c in route["conductors"]].count("fiber"), 3)
                self.assertEqual(model.reachability(source, row + "/racks[1]/rack/tor:ac")["outcome"],
                                 "unknown")

                node = row + "/racks[0]/rack/nodes[0]/node"
                supply, load = node + "/psu:dc", node + "/board/buck:vin"
                for inlet, outlet, cable in ((supply, load, "psu_to_board"),
                                             (node + "/psu:ac", supply, None),
                                             (load, node + "/board/buck:vout", None)):
                    for start, end, allowed in ((inlet, outlet, True), (outlet, inlet, False)):
                        with self.subTest(start=start, end=end):
                            self.assertEqual(model.reachability(start, end)["outcome"],
                                             "satisfied" if allowed else "unknown")
                            trace = subprocess.run(
                                [os.environ.get("COMPUTWIN_BIN", "computwin"), "trace", saved,
                                 "--from", model.topology.start(start),
                                 "--to", model.topology.start(end)], capture_output=True, text=True)
                            self.assertEqual(trace.returncode, 0 if allowed else 1,
                                             trace.stdout + trace.stderr)
                            if allowed and cable:
                                self.assertIn(cable, trace.stdout)
                            if not allowed:
                                self.assertIn("no path", trace.stderr)

    def test_ranked_selection_obeys_preference_order_and_rack_space(self):
        original = DESIGNS / "rack-to-chip-ranked"
        for label, find, replace, ranks in [
            ("reversed preference", "roomy.v1 illustrative.tor32.v1",
             "v1 illustrative.tor32.roomy.v1", [0, 0]),
            ("overlapping rack units", "RT_RACK_U 41", "RT_RACK_U 40", [1, 1]),
        ]:
            with self.subTest(label), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                source = root / "examples/designs" / original.name
                shutil.copytree(original, source)
                for directory in ("libraries", "specifications"):
                    (root / directory).symlink_to(DESIGNS.parents[1] / directory)
                constraints = source / "constraints.tcl"
                text = constraints.read_text()
                self.assertEqual(text.count(find), 1)
                constraints.write_text(text.replace(find, replace))
                saved = root / "design.graph"
                compile_design(source / "design.json", saved)
                with Snapshot(saved) as model:
                    self.assertEqual(model.selection()["parameters"]["TOR_PROFILE"], 0)
                    self.assertEqual(model.selection()["device_ranks"], ranks)
                    if label == "overlapping rack units":
                        choices = {c["parameters"]["TOR_PROFILE"]: c for c in model.selection()["candidates"]}
                        self.assertTrue(choices[0]["feasible"])
                        self.assertFalse(choices[1]["feasible"])
                        self.assertTrue(choices[1]["rejection"])
                        self.assertIsNone(choices[1]["objective_ranks"])

    def test_saved_optical_and_isolation_assessments(self):
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph"
            compile_design(DESIGNS / "a100-brownfield-power-bound/design.json", saved)
            with Snapshot(saved) as model:
                classes = model.assessments("optical_budgets")["classes"]
                self.assertTrue(any(c["links"] == 384 and c["length_nm"] == 20_000_000_000
                                    for c in classes))
                (contract,) = model.assessments("isolation_constraints")["contracts"]
                self.assertEqual(contract["contract"], "independent_rails")
                hops = model.definition_assessments("design")["hop_bounds"]
                self.assertEqual({r["scope"]: r["terminals"] for r in hops},
                                 {f"domain:rail{i}": "48" for i in range(8)})
                self.assertTrue(contract["cuts"])
                self.assertTrue(all("pairs_below_min" in cut for cut in contract["cuts"]))
