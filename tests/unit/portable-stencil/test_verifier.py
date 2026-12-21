import argparse
import importlib.util
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[3]
SPEC = importlib.util.spec_from_file_location('portable_verifier', ROOT / 'scripts/verify_portable_stencil.py')
verifier = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(verifier)


class VerificationFailures(unittest.TestCase):
    def test_chapel_source_does_not_bind_reserved_index_or_domain_names(self):
        source = (ROOT / 'examples/portable-stencil/chapel/main.chpl').read_text()
        self.assertIsNone(re.search(r'\bvar\s+index\b|\bfor\s+domain\s+in\b', source))

    def test_success_flags_require_all_three_numerical_observations(self):
        for ids in ([], [0], [0, 1, 1], [0, 1, 3]):
            result = {'status': 'passed', 'all_outputs_equal': True,
                      'baseline_cross_socket_bytes': 1, 'optimized_cross_socket_bytes': 1,
                      'total_halo_bytes': 1, 'socket_assignment': [], 'partition_to_domain': [],
                      'assignments_examined': 70,
                      'numerical_cases': [{'case': case, 'sum_eighths': 1, 'weighted_sum_eighths': 1} for case in ids]}
            with self.subTest(cases=ids), self.assertRaisesRegex(ValueError, 'numerical cases'):
                verifier.summarize('julia', result)

    def test_optimized_python_cannot_accept_failed_numerical_results(self):
        result = {'status': 'failed', 'all_outputs_equal': False,
                  'baseline_cross_socket_bytes': 1, 'optimized_cross_socket_bytes': 1,
                  'total_halo_bytes': 1, 'socket_assignment': [], 'partition_to_domain': [],
                  'assignments_examined': 0, 'numerical_cases': []}
        program = (
            "import importlib.util, json, sys; "
            "s=importlib.util.spec_from_file_location('verifier', sys.argv[1]); "
            "m=importlib.util.module_from_spec(s); s.loader.exec_module(m); "
            "m.summarize('julia', json.loads(sys.argv[2]))"
        )
        outcome = subprocess.run([sys.executable, '-O', '-c', program, str(SPEC.origin), json.dumps(result)],
                                 text=True, capture_output=True)
        self.assertNotEqual(outcome.returncode, 0, 'Failed numerical checks were silently accepted under -O')

    def test_missing_runners_leave_a_terminal_failed_receipt(self):
        with tempfile.TemporaryDirectory() as directory:
            args = argparse.Namespace(output=Path(directory), python='missing-python',
                                      julia=Path('missing-julia'), chapel=Path('missing-chapel'))
            with patch.object(verifier, 'run', side_effect=FileNotFoundError('missing runtime')):
                self.assertEqual(verifier.execute(args), 1)
            receipts = list(Path(directory).glob('run-*/checkpoint.json'))
            self.assertEqual(len(receipts), 1)
            receipt = json.loads(receipts[0].read_text())
            self.assertEqual(receipt['status'], 'failed')
            self.assertEqual({e['language'] for e in receipt['failures'] if e['case'] == 'missing-membership'},
                             {'python', 'julia', 'chapel'})

    def test_spawn_failure_preserves_the_attempted_command(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            missing = out / 'missing-runtime'
            with self.assertRaises(FileNotFoundError):
                verifier.run([missing], out, 'unavailable', {})
            command = json.loads((out / 'unavailable.command.json').read_text())
            self.assertEqual(command['argv'], [str(missing)])
            self.assertIsNone(command['exit_code'])
            self.assertIn('FileNotFoundError', command['error'])


if __name__ == '__main__':
    unittest.main()
