"""Timeout evidence and cleanup cover children that own another process group."""
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import unittest

from tests.acceptance.native_consumers.support import recorded


class CaptureHarness(unittest.TestCase):
    def test_success_preserves_nonzero_status_and_both_output_streams(self):
        with tempfile.TemporaryDirectory(prefix='racktwin-capture-status-') as tmp:
            directory = Path(tmp)
            result = recorded([sys.executable, '-c',
                               'import sys; print("out"); print("err", file=sys.stderr); sys.exit(7)'],
                              directory, 'check', timeout=5)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (7, 'out\n', 'err\n'))
            receipt = json.loads((directory / 'check.command.json').read_text())
            self.assertFalse(receipt['timed_out'])
            self.assertEqual(receipt['exit_code'], 7)

    def test_timeout_records_partial_output_and_reaps_detached_child(self):
        with tempfile.TemporaryDirectory(prefix='racktwin-capture-timeout-') as tmp:
            directory = Path(tmp)
            child_file = directory / 'child.pid'
            script = (
                'import subprocess,sys,time\n'
                'from pathlib import Path\n'
                'child=subprocess.Popen([sys.executable,"-c","import time; time.sleep(30)"],start_new_session=True)\n'
                'Path(sys.argv[1]).write_text(str(child.pid))\n'
                'print("capture started",flush=True)\n'
                'print("partial diagnostic",file=sys.stderr,flush=True)\n'
                'time.sleep(30)\n'
            )
            try:
                with self.assertRaises(subprocess.TimeoutExpired):
                    recorded([sys.executable, '-c', script, child_file], directory,
                             'capture', timeout=0.5)
                receipt = json.loads((directory / 'capture.command.json').read_text())
                self.assertTrue(receipt['timed_out'])
                self.assertGreaterEqual(receipt['elapsed_seconds'], 0.5)
                self.assertGreater(receipt['peak_process_tree_rss_bytes'], 0)
                self.assertIn('capture started', (directory / 'capture.stdout.log').read_text())
                self.assertIn('partial diagnostic', (directory / 'capture.stderr.log').read_text())
                child = int(child_file.read_text())
                with self.assertRaises(ProcessLookupError):
                    os.kill(child, 0)
            finally:
                if child_file.exists():
                    try:
                        os.kill(int(child_file.read_text()), signal.SIGKILL)
                    except ProcessLookupError:
                        pass


if __name__ == '__main__':
    unittest.main()
