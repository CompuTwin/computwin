"""Check installed desktop inventory without inventing physical placement."""
import copy
import json
import unittest
import smoke


class NativeFixtureLayout(unittest.TestCase):
    def fixture(self):
        devices = [{"path": f"host-{i}", "height_u": 2, "position_3d": None} for i in range(11)]
        model = {"fabric": {"racks": [], "computes": devices[:8], "switches": devices[8:], "connections": [{}] * 16}}
        layout = {"racks": [], "devices": [], "panels": [], "unplaced_devices": copy.deepcopy(devices)}
        return layout, model

    def test_native_inventory_keeps_unknown_placement(self):
        layout, model = self.fixture()
        self.assertEqual(smoke.check_fixture_layout(layout, model)["unplaced_devices"], 11)

    def test_missing_duplicate_or_invented_placement_is_rejected(self):
        for mutation in ("missing", "duplicate", "placed", "rack", "cables"):
            layout, model = self.fixture()
            if mutation == "missing": layout["unplaced_devices"].pop()
            if mutation == "duplicate": layout["unplaced_devices"][-1] = layout["unplaced_devices"][0]
            if mutation == "placed": layout["devices"].append(layout["unplaced_devices"].pop())
            if mutation == "rack": layout["racks"].append({"id": "invented"})
            if mutation == "cables": model["fabric"]["connections"].pop()
            with self.subTest(mutation=mutation), self.assertRaises(RuntimeError):
                smoke.check_fixture_layout(layout, model)

    def test_native_app_must_render_exact_rack_to_chip_membership(self):
        receipt = {"entities": 13, "racks": 1, "cables": 24,
                   "cable_geometry": "unavailable; exact membership retained"}
        log = "COMPUTWIN_DESKTOP_SMOKE_PASS " + json.dumps(receipt)
        self.assertEqual(smoke.check_native_inventory(log, "rack-to-chip"), receipt)
        for key, value in (("entities", 12), ("racks", 2), ("cables", 23), ("cable_geometry", "invented")):
            bad = dict(receipt, **{key: value})
            with self.subTest(key=key), self.assertRaises(RuntimeError):
                smoke.check_native_inventory("COMPUTWIN_DESKTOP_SMOKE_PASS " + json.dumps(bad), "rack-to-chip")


if __name__ == "__main__":
    unittest.main()
