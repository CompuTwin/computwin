"""Exercise the real kernel workflow with a different supported machine model."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'python/computwin_topology/src'))
from computwin_topology import load_machine



@unittest.skipUnless(os.environ.get('MEMDEV_CASE_STUDY_SOURCES'),
                     'Provide reviewed upstream source manifest for real HPCG checks')
class ModelDrivenWorkflow(unittest.TestCase):
    def test_interleaved_machine_accepts_zero_saving_and_different_improving_shape(self):
        sources = json.loads(Path(os.environ['MEMDEV_CASE_STUDY_SOURCES']).read_text())
        upstream = next(source['path'] for source in sources if source['name'] == 'hpcg')
        machine = load_machine(ROOT / 'examples/portable-stencil/machines/numa-interleaved.json')
        with tempfile.TemporaryDirectory() as temporary:
            capture = Path(temporary) / 'capture.json'
            capture.write_text(json.dumps(machine))
            result = subprocess.run([
                sys.executable, str(ROOT / 'examples/hpcg-placement/run.py'),
                '--capture', str(capture), '--upstream', upstream,
            ], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        evidence = Path(next(line.removeprefix('Evidence: ') for line in result.stdout.splitlines()
                             if line.startswith('Evidence: ')))
        receipt = json.loads((evidence / 'checkpoint.json').read_text())
        print(f'Real interleaved-model HPCG evidence: {evidence}', flush=True)
        self.assertEqual(receipt['status'], 'passed')
        self.assertEqual(receipt['total_numerical_cases'], 18)
        self.assertTrue(all(case['bitwise_equal'] for case in receipt['cases']))
        cases = {tuple(case['local_shape']): case for case in receipt['cases']}
        self.assertEqual(cases[(64, 8, 8)]['reduction_fraction'], 0)
        self.assertGreater(cases[(8, 8, 64)]['reduction_fraction'], 0)
        self.assertEqual(receipt['target_execution'], 'not_performed')
        self.assertEqual(receipt['target_speedup'], 'not_established')


if __name__ == '__main__':
    unittest.main()
