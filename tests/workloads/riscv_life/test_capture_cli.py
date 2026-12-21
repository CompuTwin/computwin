"""Capture owns only scratch directories it creates exclusively."""
from pathlib import Path
import subprocess
import tempfile
import unittest

CAPTURE = Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life/capture.mjs'


class CaptureCliTests(unittest.TestCase):
    def test_scratch_cleanup_on_startup_failure_and_existing_directory_protection(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            scratch = root / 'owned'
            command = ['node', str(CAPTURE), '--executable', str(root / 'missing-computwin'),
                       '--root', str(root),
                       '--machine', str(root / 'missing-model'), '--owner', 'DC',
                       '--output', str(root / 'capture.json'), '--scratch-root', str(scratch)]
            result = subprocess.run(command, capture_output=True, text=True, timeout=10)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('ENOENT', result.stderr)
            self.assertFalse(scratch.exists())
            scratch.mkdir()
            marker = scratch / 'preserve'
            marker.write_text('owned by caller')
            result = subprocess.run(command, capture_output=True, text=True, timeout=10)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('EEXIST', result.stderr)
            self.assertEqual(marker.read_text(), 'owned by caller')


if __name__ == '__main__': unittest.main()
