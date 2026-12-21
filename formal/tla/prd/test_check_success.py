#!/usr/bin/env python3
"""Fail-closed controls for the PRD existential success gate."""
import contextlib
import io
import os
import sys
import tempfile
from pathlib import Path
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_success as checker

WITNESS = '''Error: Invariant NoSuccessfulReleaseYet is violated.
Error: The behavior up to this point is:
State 1: <Initial predicate>
/\\ checked = {"Bytes"}
State 2: <ValidateOne>
/\\ checked = { "Bytes",
  "ReleaseEvidence" }
10 states generated, 8 distinct states found, 2 states left on queue.
'''
COMPLETE = '''Model checking completed. No error has been found.
6 states generated, 6 distinct states found, 0 states left on queue.
'''


class SuccessOutputTests(unittest.TestCase):
    def test_explicit_config_drives_positive_and_reject_all_witness_runs(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = Path(tmp) / 'selected.cfg'
            contents = (checker.ROOT / 'CompuTwinPRD_success.cfg').read_text() + '\n\\* selected config\n'
            config.write_text(contents)
            outcomes = [(12, WITNESS), (0, COMPLETE), (0, COMPLETE)]
            with mock.patch.dict(os.environ, {'TLC_META_ROOT': tmp}), \
                    mock.patch.object(checker, 'execute', side_effect=outcomes) as execute, \
                    contextlib.redirect_stdout(io.StringIO()):
                checker.main(['--config', str(config)])
            self.assertEqual(execute.call_count, 3)
            self.assertEqual(execute.call_args_list[0].args[1], contents)
            self.assertEqual(execute.call_args_list[1].args[1],
                             (checker.ROOT / 'CompuTwinPRD.cfg').read_text())
            self.assertEqual(execute.call_args_list[2].args[1], contents)
            self.assertIn('corruptCandidate \\in {TRUE}', execute.call_args_list[2].args[0])

    def test_accepts_complete_release_witness(self):
        self.assertTrue(checker.success_witness(12, WITNESS))

    def test_rejects_incomplete_or_unrelated_counterexamples(self):
        for output in [
            WITNESS.split('10 states generated')[0],
            WITNESS.replace('"ReleaseEvidence"', '"Intent"') + '\nReleaseEvidence variable',
            WITNESS.replace('NoSuccessfulReleaseYet', 'TrustChainIsClosed'),
            WITNESS + 'Error: Error evaluating expression.\n',
        ]:
            with self.subTest(output=output):
                self.assertFalse(checker.success_witness(12, output))
        self.assertFalse(checker.success_witness(0, WITNESS))

    def test_completed_search_is_nonempty_and_error_free(self):
        self.assertTrue(checker.complete_without_witness(0, COMPLETE))
        for output in [
            COMPLETE.replace('6 distinct', '0 distinct'),
            COMPLETE.replace('0 states left', '1 states left'),
            COMPLETE + 'Error: Error evaluating expression.\n',
            '',
        ]:
            with self.subTest(output=output):
                self.assertFalse(checker.complete_without_witness(0, output))
        self.assertFalse(checker.complete_without_witness(1, COMPLETE))


if __name__ == '__main__':
    unittest.main()
