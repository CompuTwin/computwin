import hashlib
import html
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from engine import Snapshot, compile_design

DIRECT = ROOT.parent / "tests/fixtures/verilog/direct"
DESIGNS = ROOT.parent / "examples/designs"
LEFT = "design/left:uplink"
RIGHT = "design/right:uplink"


class Reference(unittest.TestCase):
    def test_workspace_and_manufacturing_preserve_the_built_archive(self):
        binary = os.environ.get("COMPUTWIN_BIN", "computwin")
        source = DESIGNS / "binary-cable-shuffle/design.v"
        offline = dict(os.environ, COMPUTWIN_YOSYS="/no-source/yosys")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            graph, workspace, bundle = (root / name for name in ("design.graph", "workspace", "bundle"))
            def run(*args, env=None):
                subprocess.run([binary, *args], check=True, capture_output=True, env=env)
            run("build", source, "-o", graph)
            run("design", source, "-w", workspace)
            run("artifacts", "-w", workspace, "-o", bundle, "--manufacturing", "--anchor-source", source)
            run("import-manufacturing", bundle, "-w", root / "offline", env=offline)
            run("import-manufacturing", bundle, "-w", root / "anchored", "--anchor-source", source)
            for relative in ("model.sqlite", "trust/model.sqlite.json"):
                expected = (graph / relative).read_bytes()
                for name in ("workspace", "offline", "anchored"):
                    self.assertEqual((root / name / "desired" / relative).read_bytes(), expected, name)
            rejected = subprocess.run([binary, "import-manufacturing", bundle, "-w", root / "wrong",
                                       "--anchor-source", DIRECT / "design.v"], capture_output=True, text=True)
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn("differ", rejected.stderr)
            self.assertFalse((root / "wrong/desired/model.sqlite").exists())

    def test_relocated_design_binds_the_same_authored_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            outputs = []
            for name in ("first", "relocated"):
                design = root / name
                shutil.copytree(DIRECT, design)
                saved = root / (name + ".graph") / "model.sqlite"
                compile_design(design / "design.v", saved.parent)
                outputs.append(saved.read_bytes())
            self.assertEqual(hashlib.sha256(outputs[0]).digest(), hashlib.sha256(outputs[1]).digest())
            with sqlite3.connect(saved) as db:
                sources = dict(db.execute("select path,sha256 from source_artifact"))
            self.assertEqual(sources["design.v"], hashlib.sha256((design / "design.v").read_bytes()).hexdigest())
            self.assertIn("design.json", sources)
            with (design / "design.v").open("a") as source:
                source.write("\n// Same wiring, edited source.\n")
            compile_design(design / "design.v", saved.parent)
            self.assertNotEqual(outputs[0], saved.read_bytes())

    def test_physical_snapshot_format_is_fixed_at_v1(self):
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph/model.sqlite"
            compile_design(DIRECT / "design.v", saved.parent)
            with sqlite3.connect(saved) as db:
                self.assertEqual(db.execute("select format from snapshot").fetchone(),
                                 ("computwin.physical-snapshot.v1",))
                db.execute("update snapshot set format='computwin.physical-snapshot.v9'")
            with self.assertRaisesRegex(ValueError, "unsupported physical snapshot format: found "
                                        "computwin.physical-snapshot.v9, accepted computwin.physical-snapshot.v1"):
                Snapshot(saved)

    def test_source_removal_and_atomic_publication(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            source = directory / "source"
            shutil.copytree(DIRECT, source)
            saved = directory / "design.graph/model.sqlite"
            compile_design(source / "design.v", saved.parent)
            original = saved.read_bytes()
            detached = directory / "retained.graph"
            shutil.copytree(saved.parent, detached)
            with Snapshot(saved) as model:
                inspected = model.inspect(LEFT)
                self.assertEqual(inspected["peers"], [RIGHT])
                self.assertEqual(model.check_peer(LEFT, RIGHT)["outcome"], "satisfied")
                self.assertEqual(
                    model.check_peer(LEFT, RIGHT, "design/cable")["outcome"], "violated"
                )
                self.assertEqual(model.check_peer(LEFT, LEFT)["outcome"], "violated")
                self.assertEqual(model.inspect(LEFT), inspected)
                self.assertEqual(model.definition("design/left"), model.definition("design/right"))
                self.assertEqual(model.reachability(LEFT, RIGHT)["connections"], ["design/cable"])
                self.assertEqual(model.facts(LEFT)["physical_port"]["value"], "nic0")
            bad = source / "devices.json"
            bad.write_text(bad.read_text().replace('"logical_index": 0', '"logical_index": -1'))
            with self.assertRaisesRegex(ValueError, "devices.json"):
                compile_design(source / "design.json", saved.parent)
            self.assertFalse(saved.exists())
            saved = detached / "model.sqlite"
            self.assertEqual(saved.read_bytes(), original)
            shutil.rmtree(source)
            cli = [ROOT / "computwin"]
            self.assertEqual(
                json.loads(subprocess.check_output([*cli, "inspect", saved, LEFT])),
                inspected,
            )
            self.assertIn(
                html.escape(json.dumps(inspected, indent=2)),
                subprocess.check_output([*cli, "view", saved, LEFT], text=True),
            )

    def test_cable_end_requires_a_physical_endpoint(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            source = directory / "source"
            shutil.copytree(DIRECT, source)
            path = source / "design.v"
            path.write_text(path.read_text().replace(".b(right_end)", ".b()"))
            with self.assertRaisesRegex(
                ValueError, "cable/b requires exactly one physical endpoint, got 0"
            ):
                compile_design(source / "design.v", directory / "design.graph")

    def test_authored_port_constraint(self):
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph/model.sqlite"
            compile_design(DESIGNS / "minimal-leaf-spine/design.json", saved.parent)
            with Snapshot(saved) as model:
                (check,) = model.evaluate()
                self.assertEqual(check["rule"], "RT_PHYSICAL_PORT")
                self.assertEqual(check["source"], "design/hosts[0].server:uplink")
                self.assertEqual(check["actual"], "nic0")
                self.assertEqual(check["outcome"], "satisfied")
                self.assertIn("constraints.tcl:", check["location"])

    def test_die_ports_and_package_balls(self):
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph/model.sqlite"
            compile_design(DESIGNS / "site-to-die/die-rtl/design.json", saved.parent)
            with Snapshot(saved) as model:
                self.assertEqual(model.locate("design/pkg/die")["kind"], "die")
                ball = model.facts("design/pkg:clk")
                self.assertEqual(ball["physical_port"]["value"], "A1")
                self.assertEqual(
                    ball["export"]["value"], {"instance": ["die"], "interface": "clk", "bit": 0}
                )
                self.assertEqual(
                    model.reachability("design/pkg:clk", "design/pkg/die:clk")["outcome"],
                    "satisfied",
                )

    def test_wrong_physical_port_fails_at_authored_line(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "examples/designs/minimal-leaf-spine"
            shutil.copytree(DESIGNS / source.name, source)
            for directory in ("libraries", "specifications"):
                (root / directory).symlink_to(ROOT.parent / directory)
            constraints = source / "constraints.tcl"
            constraints.write_text(constraints.read_text().replace("nic0", "wrong_port"))
            with self.assertRaises(ValueError) as failure:
                compile_design(source / "design.json", root / "design.graph")
            self.assertIn(
                "immutable pin map hosts[0]/server/uplink binds to nic0, not wrong_port",
                str(failure.exception),
            )
            self.assertIn(
                "constraints.tcl:2: RT_PHYSICAL_PORT on hosts[0]/server/uplink",
                str(failure.exception),
            )

    def test_machine_inventory(self):
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "design.graph/model.sqlite"
            compile_design(DESIGNS / "fill-in-cpu-node/design.json", saved.parent)
            with Snapshot(saved) as model:
                path = "design/Lab/FillIn/machine/host"
                self.assertEqual(model.locate(path)["kind"], "computer")
                self.assertEqual(len(model.children(path)), 17)
                self.assertEqual(model.locate(path + "/nic")["kind"], "nic")
                self.assertIsNotNone(model.component(path)["numa"])


if __name__ == "__main__":
    unittest.main()
