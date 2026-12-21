#!/usr/bin/env python3
"""The shared oracle launcher must stay within its assigned TLC worker slot."""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from check_allocation_contracts import run


class AllocationWorkerTests(unittest.TestCase):
    def launch(self, directory, workers):
        executable = directory / 'tlc'
        executable.write_text('#!' + sys.executable + '\n' + '''import json, os, pathlib, sys
pathlib.Path(os.environ['TLC_ARGUMENTS']).write_text(json.dumps(sys.argv[1:]))
print('Model checking completed. No error has been found.')
print('2 states generated, 1 distinct states found, 0 states left on queue.')
''')
        executable.chmod(0o755)
        environment = dict(os.environ, TLC=str(executable),
                           TLC_ARGUMENTS=str(directory / 'arguments.json'))
        environment.pop('TLC_WORKERS', None)
        if workers is not None:
            environment['TLC_WORKERS'] = workers
        with patch.dict(os.environ, environment, clear=True):
            run('Example', '---- MODULE Example ----\n====', 'INIT Init', 'example', directory)

    def test_passes_the_assigned_workers_to_real_subprocess(self):
        for workers, expected in [('1', '1'), ('6', '6'), (None, '2')]:
            with self.subTest(workers=workers), tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary)
                self.launch(directory, workers)
                arguments = json.loads((directory / 'arguments.json').read_text())
                self.assertEqual(arguments[arguments.index('-workers') + 1], expected)
                self.assertTrue((directory / 'example.log').exists())

    def test_invalid_worker_count_fails_before_launch(self):
        for workers in ['auto', '0', '-1', '1.5', '', ' 1', '+1', '01']:
            with self.subTest(workers=workers), tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary)
                with self.assertRaisesRegex(SystemExit, 'TLC_WORKERS must be a positive integer'):
                    self.launch(directory, workers)
                self.assertFalse((directory / 'arguments.json').exists())


if __name__ == '__main__':
    unittest.main()
