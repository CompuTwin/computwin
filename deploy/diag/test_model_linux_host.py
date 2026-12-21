"""Exercise modeled placements with partial or inconsistent Linux allocation observations."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


class HostPlacementTests(unittest.TestCase):
    def profiles(self, cpu_mask, memory_mask, cgroup):
        # Two synthetic single-CPU NUMA nodes keep both placement choices observable.
        capture = {
            "format": "computwin.linux-host-capture.v1",
            "time": "2026-01-01T00:00:00Z",
            "cpus": [{"cpu": n, "socket": 0, "caches": []} for n in range(2)],
            "nodes": [{"id": n, "cpus": str(n), "memory_bytes": 1024} for n in range(2)],
            "memory_bytes": 2048,
            "allocation": {
                "cpus_allowed": cpu_mask, "mems_allowed": memory_mask, "cgroup_v2": cgroup,
            },
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            saved = root / "capture.json"
            saved.write_text(json.dumps(capture))
            workspace = root / "workspace"
            subprocess.run(
                [sys.executable, str(Path(__file__).with_name("model-linux-host.py")),
                 "--capture", str(saved), "--output", str(workspace)],
                check=True, capture_output=True, text=True,
            )
            return json.loads((workspace / "memdev.json").read_text())["profiles"]

    def test_bind_engine_and_shared_solver_sources_on_replay(self):
        producer = Path(__file__).with_name("model-linux-host.py").resolve()
        repository = producer.parents[2]
        sources = ["crates/fabric-engine/src/term_graph/chains/panel_match.rs",
                   "crates/fabric-model/src/affine.rs"]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            capture = root / "host.json"
            capture.write_text(json.dumps({
                "format": "computwin.linux-host-capture.v1", "time": "2026-01-01T00:00:00Z",
                "cpus": [{"cpu": 0, "socket": 0, "caches": []}], "nodes": [], "memory_bytes": 2048,
                "allocation": {"cgroup_v2": {}},
            }))
            out = root / "worker"
            command = [sys.executable, str(producer), "--capture", str(capture), "--output", str(out)]
            result = subprocess.run(command + ["--source", sources[0], "--source", sources[1]],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            bindings = json.loads((out / "memdev.json").read_text())["bindings"]
            self.assertEqual([binding["source"]["file"] for binding in bindings], sources)
            for source in sources:
                self.assertEqual((out / source).read_bytes(), (repository / source).read_bytes())
            for invalid in ["crates/fabric-engine/tests/constraint_blocks.rs", str(repository / sources[0])]:
                rejected = subprocess.run(command + ["--source", invalid], capture_output=True, text=True)
                self.assertNotEqual(rejected.returncode, 0)
                self.assertIn("--source must name", rejected.stderr)

    def emit_caches(self, mutate=lambda cpus: None):
        from runpy import run_path
        module = run_path(str(Path(__file__).with_name("model-linux-host.py")))
        cpus = [
            {"cpu": n, "socket": 0, "caches": [
                {"id": "7", "level": "3", "type": "Unified", "shared_cpu_list": "0-1",
                 "size": "8192K", "coherency_line_size": "64"},
                {"id": str(n), "level": "1", "type": "Data", "shared_cpu_list": str(n),
                 "size": "32K", "coherency_line_size": "64", "number_of_sets": "64",
                 "ways_of_associativity": "8"},
            ]} for n in range(2)
        ]
        mutate(cpus)
        capture = {"format": module["CAPTURE_FORMAT"], "time": "fixture", "cpus": cpus,
                   "nodes": [{"id": 0, "cpus": "0-1", "memory_bytes": 2048}], "allocation": {}}
        with tempfile.TemporaryDirectory() as tmp:
            module["emit"](capture, Path(tmp), {})
            spec = json.loads((Path(tmp) / "design/specifications.json").read_text())
            owner = next(c for c in spec["components"] if c["kind"] == "computer")
            return owner.get("numa", {}).get("caches", [])

    def test_shared_and_private_caches_follow_the_emitted_paths(self):
        caches = self.emit_caches()
        self.assertEqual(len(caches), 3)
        self.assertEqual(len({c["id"] for c in caches}), 3)
        shared, = [c for c in caches if c["level"] == 3]
        self.assertEqual(shared["cpu"], [["l3_7", "cpu_0"], ["l3_7", "cpu_1"]])
        self.assertEqual(shared["kind"], "unified")
        self.assertEqual(shared["capacity_bytes"], 8388608)
        self.assertEqual(shared["line_bytes"], 64)
        self.assertNotIn("ways", shared)
        private = [c for c in caches if c["level"] == 1]
        self.assertEqual([c["cpu"] for c in private], [[["l3_7", "cpu_0"]], [["l3_7", "cpu_1"]]])
        for c in private:
            self.assertEqual((c["kind"], c["sets"], c["ways"]), ("data", 64, 8))

    def test_incomplete_or_disagreeing_cache_members_are_not_invented(self):
        for change in [
            lambda cpus: cpus[1]["caches"].pop(0),
            lambda cpus: cpus[1]["caches"][0].update(id="9"),
            lambda cpus: cpus[1]["caches"][0].update(shared_cpu_list="1"),
            lambda cpus: [cpu["caches"][0].update(shared_cpu_list="0-2") for cpu in cpus],
            lambda cpus: cpus[0]["caches"].append(cpus[0]["caches"][0].copy()),
        ]:
            caches = self.emit_caches(change)
            self.assertEqual([c["level"] for c in caches], [1, 1])
        self.assertEqual(self.emit_caches(lambda cpus: cpus[1].update(socket=1)), [])

    def test_missing_or_contradictory_fields_do_not_supply_geometry(self):
        caches = self.emit_caches(lambda cpus: cpus[1]["caches"][0].update(
            size="0K", coherency_line_size="128", number_of_sets=None, ways_of_associativity="0"))
        shared, = [c for c in caches if c["level"] == 3]
        self.assertTrue({"capacity_bytes", "line_bytes", "sets", "ways"}.isdisjoint(shared))

    def test_unknown_process_masks_do_not_authorize_placements(self):
        saved = self.profiles(None, None, {
            "cpuset.cpus.effective": "0-1", "cpuset.mems.effective": "0-1",
        })
        self.assertEqual(set(saved), {"host", "node_0", "node_1"})
        self.assertEqual(set(saved["host"]["roles"]), {"worker"})
        saved = self.profiles("0-1", None, {})
        self.assertEqual(set(saved["cpu_0"]["roles"]), {"worker"})
        self.assertEqual(set(saved["cpu_1"]["roles"]), {"worker"})

    def test_placement_respects_process_and_cgroup_limits(self):
        saved = self.profiles("0-1", "0-1", {
            "cpuset.cpus.effective": "1", "cpuset.mems.effective": "0",
        })
        self.assertNotIn("cpu_0", saved)
        self.assertEqual(set(saved["cpu_1"]["roles"]), {"worker"})
        self.assertEqual(saved["host"]["roles"]["memory"]["component_id"], "memory_0")
        saved = self.profiles("1", "1", {})
        self.assertEqual(saved["cpu_1"]["roles"]["memory"]["component_id"], "memory_1")


if __name__ == "__main__":
    unittest.main()
