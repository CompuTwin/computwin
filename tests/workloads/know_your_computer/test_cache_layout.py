"""Exercise the example's observation and layout policy without assuming the test host."""
import json
from pathlib import Path
from runpy import run_path
import tempfile
import unittest

EXAMPLE = Path(__file__).resolve().parents[3] / "examples/workloads/know-your-computer"
emit = run_path(str(EXAMPLE / "model.py"))["emit"]
layout = run_path(str(EXAMPLE / "run.py"))["layout"]


def known(value):
    return {"state": "known", "value": value}


def member(name, size, kind="core"):
    return {"entity": {"component_id": name, "owner_path": "host"}, "properties": {
        "component_kind": known(kind), "configured_cache_count": known(2.0),
        "configured_cache_0_level": known(1), "configured_cache_0_kind": known("instruction"),
        "configured_cache_0_line_bytes": dict(known("32"), unit="bytes"),
        "configured_cache_1_level": known(1), "configured_cache_1_kind": known("data"),
        "configured_cache_1_line_bytes": dict(known(size), unit="bytes"),
    }}


class CounterLayout(unittest.TestCase):
    def test_l1_data_width_is_a_target_property(self):
        for kind, size in [("core", 128), ("cpu", 64)]:
            records = [member(name, str(size), kind) for name in ("a", "b")]
            self.assertEqual(layout(records), {"cpu_components": 2, "line_bytes": size})

    def test_mixed_or_incomplete_evidence_does_not_select_a_width(self):
        for records in [[], [member("a", "128"), member("b", "64")],
                        [member("a", "64"), member("a", "64")], [member("a", "96")]]:
            with self.assertRaises(ValueError):
                layout(records)
        for change in [{"state": "unknown"}, {"state": "stand_in"}, {"unit": "count"}]:
            record = member("a", "128")
            record["properties"]["configured_cache_1_line_bytes"].update(change)
            with self.assertRaises(ValueError):
                layout([record])

    def test_capture_replays_distinct_l1_and_shared_l2_observations(self):
        host = json.loads((EXAMPLE / "m2-ultra.json").read_text())
        with tempfile.TemporaryDirectory() as tmp:
            design = Path(tmp) / "model"
            emit(host, design)
            spec = json.loads((design / "specifications.json").read_text())
            parts = {p["kind"]: p for p in spec["components"]}
            self.assertEqual(parts["memory"]["facts"]["capacity"]["value"]["literal"], 192 * 2**30)
            caches = parts["computer"]["numa"]["caches"]
            data = [c for c in caches if c["kind"] == "data"]
            self.assertEqual(len(data), 24)
            self.assertEqual({c["line_bytes"] for c in data}, {128})
            self.assertEqual({c["capacity_bytes"] for c in data}, {65536, 131072})
            self.assertTrue(all("line_bytes" not in c for c in caches if c["kind"] != "data"))
            l2 = [c for c in caches if c["level"] == 2]
            self.assertEqual(sorted(c["capacity_bytes"] // 2**20 for c in l2), [4, 4, 16, 16, 16, 16])
            self.assertTrue(all(len(c["cpu"]) == 4 for c in l2))
            self.assertCountEqual([p for c in l2 for p in c["cpu"]], [c["cpu"][0] for c in data])
            host["perflevels"][0]["cpusperl2"] = 3
            with self.assertRaisesRegex(ValueError, "complete L2 groups"):
                emit(host, Path(tmp) / "invalid")


if __name__ == "__main__":
    unittest.main()
