"""The documented CLI produces the committed examples consumed by other languages."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
EXAMPLES = ROOT / 'contracts/topology/examples'
MODEL = ROOT / 'examples/llm-topology/model-70b.json'


class PublicContractExamples(unittest.TestCase):
    def cli(self, *args):
        return subprocess.run([sys.executable, '-m', 'examples.workloads', *map(str, args)],
                              cwd=ROOT, capture_output=True, text=True)

    def fixture(self, name):
        return json.loads((EXAMPLES / name).read_text())

    def test_stencil_cli_output_is_the_documented_mapping(self):
        with tempfile.TemporaryDirectory() as directory:
            mapping = Path(directory) / 'stencil.json'
            result = self.cli('plan', 'examples/portable-stencil/machines/numa.json',
                              '--shape', 64, 8, 8, '--mapping', mapping)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads(mapping.read_text()), self.fixture('stencil-mapping-v1.json'))

    def test_infer_to_launch_cli_matches_documented_ready_example(self):
        with tempfile.TemporaryDirectory() as directory:
            mapping = Path(directory) / 'launch.json'
            plan = self.cli('infer', EXAMPLES / 'gpu-capture.json', '--mode', 'inference',
                            '--model', MODEL, '--launch-map', mapping)
            self.assertEqual(plan.returncode, 0, plan.stderr)
            self.assertEqual(json.loads(mapping.read_text()), self.fixture('launch-mapping-v1.json'))
            commands = self.cli('launch', mapping, '--model', 'example-model')
            self.assertEqual(commands.returncode, 0, commands.stderr)
            self.assertEqual(json.loads(commands.stdout), self.fixture('launch-commands-v1.json'))

    def test_multihost_capture_matches_documented_unsupported_example(self):
        with tempfile.TemporaryDirectory() as directory:
            mapping = Path(directory) / 'launch.json'
            plan = self.cli('infer', EXAMPLES / 'gpu-multihost-capture.json', '--mode', 'inference',
                            '--model', MODEL, '--launch-map', mapping)
            self.assertEqual(plan.returncode, 0, plan.stderr)
            commands = self.cli('launch', mapping, '--model', 'example-model')
            self.assertEqual(commands.returncode, 2, commands.stderr)
            self.assertEqual(json.loads(commands.stdout), self.fixture('launch-unsupported-v1.json'))


if __name__ == '__main__':
    unittest.main()
