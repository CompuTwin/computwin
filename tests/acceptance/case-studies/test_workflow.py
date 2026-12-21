"""Case-study receipts must preserve an implementation's unavailable outcome."""
import contextlib
import io
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from examples.case_studies import run


class CaseStudyWorkflow(unittest.TestCase):
    def test_failed_or_unsupported_case_cannot_produce_a_passing_suite(self):
        for status in ('failed', 'unsupported'):
            with self.subTest(status=status), tempfile.TemporaryDirectory() as temporary:
                out = Path(temporary)
                result = {'status': status, 'reason': 'Fixture operation is unavailable'}
                operation = SimpleNamespace(execute=lambda inputs, directory: result)
                with patch.object(run, 'create_run_directory', return_value=out), \
                     patch.object(run.importlib, 'import_module', return_value=operation) as imported, \
                     contextlib.redirect_stdout(io.StringIO()):
                    with self.assertRaisesRegex(RuntimeError, status):
                        run.execute(['ring-reduce', 'rack-aggregation'], {})
                receipt = json.loads((out / 'checkpoint.json').read_text())
                self.assertEqual(receipt['status'], 'failed')
                self.assertEqual(receipt['completed'][0]['status'], status)
                self.assertEqual(json.loads((out / 'ring-reduce/result.json').read_text()), result)
                self.assertEqual(imported.call_count, 1, 'The failed sequential workflow must stop at its failing case')


if __name__ == '__main__':
    unittest.main()
