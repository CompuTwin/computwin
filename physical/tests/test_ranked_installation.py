"""Qualify installed choices against the independent Z3 solver proofs and source-free reopen laws."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from corpus import ROOT, verify_physical_invariants
from test_reference import Snapshot

sys.path.insert(0, str(ROOT / "tests/fixtures/native_diag"))
import authored_choice_suite as choices


class RankedInstallation(unittest.TestCase):
    def test_generated_choices_survive_source_removal(self):
        cli = ROOT / "physical/computwin"
        configured = os.environ.get("COMPUTWIN_BIN", "computwin")
        resolved = shutil.which(configured) or configured
        native = str(Path(resolved).resolve(strict=True))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with patch.dict(os.environ, {"COMPUTWIN_BIN": native}):
                self.assertEqual(choices.run(root), 6)
            work, = root.glob("authored-choice-*")
            sources = sorted(work.glob("retired-*/design.json"))
            self.assertEqual(len(sources), 6)
            for entry in sources:
                name = entry.parent.name.removeprefix("retired-")
                with self.subTest(name=name):
                    suite_model = work / (name + ".graph") / "model.sqlite"
                    verify_physical_invariants(suite_model)
                    facts = choices.inspect(native, suite_model, retired=True)["producer_facts"]
                    saved = work / (name + "-candidate.graph") / "model.sqlite"
                    source_checks = subprocess.check_output([cli, "validate", entry])
                    subprocess.run([cli, "build", entry, "-o", saved.parent], check=True)
                    entry.parent.rename(work / ("offline-" + name))
                    reopened = choices.inspect(native, saved, retired=True)["producer_facts"]
                    self.assertEqual(reopened["resolution"], facts["resolution"])
                    copy = root / (name + ".sqlite")
                    shutil.copyfile(saved, copy)
                    for snapshot in (saved, copy):
                        verify_physical_invariants(snapshot)
                        retired = dict(
                            os.environ,
                            COMPUTWIN_YOSYS="/no-source/yosys",
                            COMPUTWIN_BIN="/no-source/computwin",
                        )
                        self.assertEqual(
                            subprocess.check_output([cli, "validate", snapshot], env=retired),
                            source_checks,
                        )
                        with Snapshot(snapshot) as model:
                            selected = facts["resolution"]
                            actual = model.selection()
                            self.assertEqual({k: actual[k] for k in selected}, selected)
                            if selected.get("selected_ports"):
                                port, = selected["selected_ports"]
                                placement, = selected["selected_placements"]
                                device = f"{model.top}/{port['owner']}"
                                address = f"{device}:{port['interface']}"
                                self.assertEqual(
                                    model.facts(address)["physical_port"]["value"],
                                    port["terminal"],
                                )
                                rack = device.rsplit("/", 1)[0]
                                physical = model.physical(rack, "device_rack_placements")
                                row, = physical["device_rack_placements"].values()
                                self.assertEqual(row["start_u"], placement["start_u"])
                            else:
                                route, stock = choices.chosen_pair(facts)
                                decision, = actual["selected_routes"]
                                self.assertEqual(tuple(decision["segments"]), route)
                                target = f"{model.top}/{decision['target']}"
                                self.assertEqual(
                                    model.component(target)["specification"]["id"], stock
                                )
                                self.assertEqual(
                                    model.assessments("preference_assessments"),
                                    facts["preference_assessments"],
                                )
                                owner = model.definition(target.rsplit("/", 1)[0])
                                realized = model.definition_assessments(owner)["link_requests"]
                                self.assertEqual(realized, facts["link_requests"][0]["fact"])
            rejected = root / "bad.graph"
            bad = subprocess.run(
                [cli, "build", work / "bad-stock/design.json", "-o", rejected],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(bad.returncode, 0)
            self.assertIn("physical route site/link0", bad.stderr)
            self.assertIn("5 m < 8 m", bad.stderr)
            self.assertFalse(rejected.exists())
