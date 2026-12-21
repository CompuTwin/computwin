"""Original generated-fabric regressions through the physical CLI's public commands."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from corpus import ROOT
from test_reference import Snapshot

sys.path.insert(0, str(ROOT / "tests/fixtures/native_diag"))
import native_gate as gate


class GeneratedControls(unittest.TestCase):
    def test_original_failure_controls(self):
        cli = ROOT / "physical/computwin"
        with tempfile.TemporaryDirectory() as tmp:
            for name, mutate, expected, messages in gate.BUGS:
                with self.subTest(name=name):
                    source, constraints, parameters = mutate(gate.CLOS_V)
                    manifest = gate.write_project(Path(tmp) / name, "clos", source, parameters,
                                                  constraints=constraints)
                    saved = manifest.with_name("design.graph")
                    for command in ([cli, "validate", manifest], [cli, "build", manifest, "-o", saved]):
                        result = subprocess.run(command, text=True, capture_output=True)
                        self.assertEqual(result.returncode == 0, expected == "pass",
                                         result.stderr or result.stdout)
                        for message in messages:
                            self.assertIn(message, result.stderr + result.stdout)
                    self.assertEqual(saved.exists(), expected == "pass")

    def test_original_parameter_domain_search(self):
        with tempfile.TemporaryDirectory() as tmp:
            project = Path(tmp)
            self.assertEqual(gate.check_domain_search(project), [])
            reference = project / "out.graph/model.sqlite"
            code, inspected = gate.inspect(reference)
            self.assertEqual(code, 0)
            expected = inspected["producer_facts"]["resolution"]
            saved = project / "candidate.graph"
            subprocess.run([ROOT / "physical/computwin", "build", project / "design.json", "-o", saved],
                           check=True)
            with Snapshot(saved) as model:
                result = model.selection()
                self.assertEqual(result["candidates"], expected["candidates"])
                self.assertEqual(result["selected"], expected["selected"])
