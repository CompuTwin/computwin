"""Offline end-to-end test of reviewed inventory, evidence, and agent placement."""

import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CLI = ROOT / "physical/computwin"
KIT = ROOT / "examples/import-kit"
RATE = 100_000_000_000


class InventoryPlacement(unittest.TestCase):
    def test_evidence_then_cable_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            design = path / "editable"
            graph = path / "design.graph"

            def call(*args):
                return json.loads(subprocess.check_output([CLI, *args]))

            def apply(source, *mapping):
                args = [
                    "import",
                    "--from-inventory",
                    source,
                    "--design",
                    design,
                    *mapping,
                ]
                review = call(*args)
                self.assertFalse(review["conflicts"])
                call(*args, "--apply", review["preview"], "--select", "all")
                self.assertFalse(call(*args)["new_objects"])
                self.assertEqual(
                    json.loads((design / "design.json").read_text())["format"],
                    "computwin.design.v1",
                )
                subprocess.run([CLI, "build", design / "design.json", "-o", graph], check=True)

            def decide(*scenario):
                return call("select-pair", graph, "--min-bps", str(RATE), *scenario)

            inventory = json.loads((KIT / "hosts.json").read_text())
            for row in inventory["interfaces"]:
                row.pop("supported_bps")
                row["negotiated_bps"] = RATE
                row["provenance"] = "Synthetic interface observation"
            inventory["interfaces"].append(
                {**inventory["interfaces"][0], "name": "spare", "id": "spare"}
            )
            hosts = path / "hosts.json"
            hosts.write_text(json.dumps(inventory))
            apply(hosts)
            decision = decide()
            self.assertEqual(decision["outcome"], "unknown")
            self.assertEqual(len(decision["missing"]), 3)
            self.assertFalse(decision["eligible"])
            cabling = json.loads((KIT / "cabling.json").read_text())
            wire = path / "cables.json"
            wire.write_text(json.dumps(cabling))
            mapping = ["--identity-map", KIT / "identity-map.json"]
            apply(wire, *mapping)
            decision = decide()
            self.assertFalse(decision["eligible"])
            self.assertTrue(
                any(
                    isinstance(m["facts"], dict)
                    and "supported_bps" in next(iter(m["facts"].values()))
                    for m in decision["missing"]
                )
            )
            for row in cabling["interfaces"]:
                row["supported_bps"] = [RATE]
            wire.write_text(json.dumps(cabling))
            apply(wire, *mapping)
            shutil.rmtree(design)
            decision = decide()
            self.assertEqual(decision["outcome"], "satisfied")
            (pair,) = decision["eligible"]
            self.assertEqual({h["name"] for h in pair["hosts"]}, {"host1", "host2"})
            self.assertEqual(pair["verified_bps"], RATE)
            self.assertEqual(len(decision["missing"]), 1)
            for terminal in pair["terminals"]:
                facts = pair["evidence"][terminal]
                self.assertIn(
                    "Synthetic interface observation",
                    facts["negotiated_bps"]["evidence"],
                )
                self.assertIn("wiring:", facts["supported_bps"]["evidence"])
            self.assertIn(
                "wiring:patch1",
                pair["evidence"][pair["connection"]]["endpoints"]["evidence"],
            )
            failed = decide("--disable", pair["connection"])
            self.assertFalse(failed["eligible"])
            self.assertEqual(failed["rejected"][0]["reason"], "connection disabled")
            self.assertEqual(decide(), decision)


if __name__ == "__main__":
    unittest.main()
