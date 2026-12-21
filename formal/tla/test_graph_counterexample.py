#!/usr/bin/env python3
"""Reject incomplete or unrelated output in static graph mutation controls."""
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from check_allocation_contracts import initial_counterexample, run


class InitialCounterexampleTests(unittest.TestCase):
    output = (
        'Computing initial states...\n'
        'Error: Invariant ComputeReachability is violated by the initial state:\n'
        '/\\ failedNodes = {}\n/\\ failedCable = {}\n\n'
        'Finished in 00s at (2026-09-26 22:38:31)\n'
    )

    def check(self, output, returncode=12):
        return initial_counterexample(output, returncode, 'ComputeReachability',
                                      ('failedCable', 'failedNodes'))

    def test_complete_initial_counterexample(self):
        self.assertTrue(self.check(self.output))

    def test_success_exit_is_not_a_counterexample(self):
        self.assertFalse(self.check(self.output, 0))

    def test_unrelated_invariant(self):
        self.assertFalse(self.check(self.output.replace('ComputeReachability', 'TypeOK')))

    def test_missing_state_assignment(self):
        self.assertFalse(self.check(self.output.replace('/\\ failedCable = {}\n', '')))

    def test_missing_completion(self):
        self.assertFalse(self.check(self.output.split('Finished')[0]))

    def test_unrelated_error(self):
        self.assertFalse(self.check(self.output + 'Error: Parsing failed\n'))


class ConcreteValueCounterexampleTests(unittest.TestCase):
    output = (
        'Error: Invariant RejectionJustified is violated by the initial state:\n'
        '/\\ ports = <<4, 4>>\n/\\ rejected = TRUE\n\n'
        'Finished in 00s at (2026-09-26 23:42:03)\n'
    )

    def check(self, output):
        return initial_counterexample(output, 12, 'RejectionJustified',
                                      {'ports': '<<4, 4>>', 'rejected': 'TRUE'})

    def test_complete_concrete_values(self):
        self.assertTrue(self.check(self.output))

    def test_wrong_concrete_value(self):
        self.assertFalse(self.check(self.output.replace('<<4, 4>>', '<<0, 0>>')))

    def test_missing_assignment(self):
        self.assertFalse(self.check(self.output.replace('/\\ rejected = TRUE\n', '')))

    def test_duplicate_assignment(self):
        self.assertFalse(self.check(self.output.replace('/\\ rejected = TRUE',
                                                       '/\\ ports = <<4, 4>>')))


class CounterexampleSubprocessTests(unittest.TestCase):
    notice = 'Picked up JAVA_TOOL_OPTIONS:  -XX:ActiveProcessorCount=7\n'

    def launch(self, directory, stderr, stdout=InitialCounterexampleTests.output,
               returncode=12):
        tool = directory / 'tlc'
        tool.write_text(
            f'#!{sys.executable}\nimport sys\n'
            f'sys.stderr.write({stderr!r})\nsys.stderr.flush()\n'
            f'sys.stdout.write({stdout!r})\nsys.stdout.flush()\n'
            f'sys.exit({returncode})\n'
        )
        tool.chmod(0o755)
        with patch.dict(os.environ, TLC=str(tool), TLC_WORKERS='7'):
            run('GraphReachability', 'source', 'config', 'counterexample', directory,
                'ComputeReachability', initial_variables=('failedCable', 'failedNodes'))
        return (directory / 'counterexample.log').read_text()

    def test_complete_counterexample_with_jvm_startup_notice(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = self.launch(Path(tmp), self.notice)
        self.assertIn(InitialCounterexampleTests.output, log)
        self.assertIn(self.notice, log)

    def test_unrelated_stderr_is_not_hidden_by_startup_notice(self):
        for extra in ['Error: JVM failed\n', 'Exception in thread main\n',
                      'unrecognized diagnostic\n', self.notice]:
            with self.subTest(extra=extra), tempfile.TemporaryDirectory() as tmp:
                with self.assertRaises(SystemExit):
                    self.launch(Path(tmp), self.notice + extra)

    def test_startup_notice_does_not_replace_counterexample_evidence(self):
        for stdout, returncode in [
            (InitialCounterexampleTests.output, 0),
            (InitialCounterexampleTests.output.replace('/\\ failedCable = {}\n', ''), 12),
            (InitialCounterexampleTests.output.replace('ComputeReachability', 'TypeOK'), 12),
        ]:
            with self.subTest(stdout=stdout, returncode=returncode), tempfile.TemporaryDirectory() as tmp:
                with self.assertRaises(SystemExit):
                    self.launch(Path(tmp), self.notice, stdout, returncode)


if __name__ == '__main__':
    unittest.main()
