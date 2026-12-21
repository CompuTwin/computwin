"""Reject impossible dimensions before allocating a generated host grid."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from test_discovery import capture_fixture


class RunCliTests(unittest.TestCase):
    def test_capacity_preflight_precedes_grid_allocation(self):
        runtime = Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life/run.py'
        spec = importlib.util.spec_from_file_location('life_run_cli', runtime)
        cli = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cli)
        original_range = range
        def bounded_range(*args):
            if max(args) >= 1000000:
                raise AssertionError('attempted impossible grid allocation before capacity admission')
            return original_range(*args)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            capture = root / 'capture.json'
            capture.write_text(json.dumps(capture_fixture(1)[0]))
            args = ['run.py', '--capture', str(capture), '--firmware', str(root / 'unused'),
                    '--output', str(root / 'result.json'), '--width', '1000000', '--height', '1']
            with patch('sys.argv', args), patch.object(cli, 'range', bounded_range, create=True):
                with self.assertRaisesRegex(ValueError, 'grid cannot'):
                    cli.main()
            self.assertFalse((root / 'result.json').exists())


if __name__ == '__main__': unittest.main()
