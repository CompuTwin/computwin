"""Check contributor script routing; real HDL journeys remain separate gates."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
ENTRY = ROOT / 'examples/designs/minimal-leaf-spine/design.v'


class VerilogDemoTests(unittest.TestCase):
    def invoke(self, script, root):
        fake = root / 'bin'
        fake.mkdir()
        calls = root / 'calls.jsonl'
        cargo = fake / 'cargo'
        cargo.write_text(f'#!{sys.executable}\n' + '''import json, os, sys
from pathlib import Path
with open(os.environ['DEMO_CALLS'], 'a') as f:
    f.write(json.dumps(sys.argv[1:]) + '\\n')
''')
        cargo.chmod(0o755)
        env = {k: v for k, v in os.environ.items()
               if k not in ('INPUT', 'OUTDIR', 'GRAPH_PATH', 'PORT', 'OUTPUT_DIR')}
        env.update(PATH=str(fake) + os.pathsep + env['PATH'],
                   DEMO_CALLS=str(calls), OUTDIR=str(root / 'output'))
        result = subprocess.run(['bash', str(ROOT / script)], env=env,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result, [json.loads(line) for line in calls.read_text().splitlines()]

    def test_build_demo_uses_native_input_reports_real_artifacts_and_preserves_existing_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            graph = root / 'output/example.graph'
            graph.mkdir(parents=True)
            marker = graph / 'previous-result'
            marker.write_text('publication belongs to the CLI, not the shell script')
            result, calls = self.invoke('scripts/demo/build-example.sh', root)
            self.assertIn(str(ENTRY), calls[0])
            self.assertIn('build', calls[0])
            self.assertIn('--emit-intermediates', calls[0])
            self.assertTrue(any('inspect' in row and str(graph) in row for row in calls))
            self.assertTrue(marker.exists(), 'demo deleted existing output before validation')
            for relative in ('model.sqlite', 'trust/model.sqlite.json', 'elaboration-evidence.json'):
                self.assertIn(str(graph / relative), result.stdout)
            self.assertNotIn('.structure.yaml', result.stdout)
            self.assertNotIn('.materialized.yaml', result.stdout)

    def test_viewer_demo_uses_native_project_and_desktop_launch(self):
        with tempfile.TemporaryDirectory() as tmp:
            result, calls = self.invoke('scripts/demo/viewer-readonly.sh', Path(tmp))
            self.assertEqual(len(calls), 1)
            self.assertIn(str(ENTRY), calls[0])
            self.assertIn('view', calls[0])
            self.assertIn('Godot', result.stdout)
            self.assertNotIn('Open http://', result.stdout)


if __name__ == '__main__':
    unittest.main()
