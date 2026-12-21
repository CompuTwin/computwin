"""Prove that the desktop gate detects a living backend with a closed listener."""

import importlib.util
import json
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location("desktop_check", Path(__file__).with_name("check.py"))
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)


class BackendExitEvidence(unittest.TestCase):
    def test_closed_listener_does_not_hide_a_live_backend(self):
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        process = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
        try:
            log = "COMPUTWIN_DESKTOP_SMOKE_RECEIPT " + json.dumps({
                "owned_backend_pid": process.pid,
                "api_url": f"http://127.0.0.1:{port}",
            })
            # Avoid spending five seconds proving a timeout while checking a
            # real living process and a real closed loopback port.
            with patch.object(check.time, "monotonic", side_effect=[0, 6]):
                with self.assertRaisesRegex(RuntimeError, "process running"):
                    check.assert_backend_closed(log)
        finally:
            process.terminate()
            process.wait(timeout=10)


class ScriptUidEvidence(unittest.TestCase):
    def test_main_rejects_missing_uid_before_starting_godot(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            project = root / "apps/desktop"
            project.mkdir(parents=True)
            (project / "example.gd").write_text("extends Node\n")
            with patch.object(check, "ROOT", root), \
                    patch.object(check, "run_checked") as run, \
                    patch.object(sys, "argv", ["check.py", "--godot", "unused", "--binary", sys.executable]):
                with self.assertRaisesRegex(RuntimeError, "example.gd.uid"):
                    check.main()
                run.assert_not_called()

    def test_missing_sidecar_rejected_before_godot(self):
        with tempfile.TemporaryDirectory() as temporary:
            project = Path(temporary)
            script = project / "example.gd"
            script.write_text("extends Node\n")
            with self.assertRaisesRegex(RuntimeError, "example.gd.uid"):
                check.require_script_uids(project)
            script.with_suffix(".gd.uid").write_text("uid://example\n")
            check.require_script_uids(project)
            cache = project / ".godot"
            cache.mkdir()
            (cache / "generated.gd").write_text("extends Node\n")
            check.require_script_uids(project)


class OutputPathEvidence(unittest.TestCase):
    def test_default_output_resolves_alias_before_editor_relative_paths(self):
        class CapturedOutput(Exception):
            pass

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            real = root / "real"
            real.mkdir()
            alias = root / "alias"
            alias.symlink_to(real, target_is_directory=True)
            output = alias / "desktop-check"
            output.mkdir()
            seen = []

            def capture_output(_arguments, actual, *_args, **_kwargs):
                seen.append(actual)
                raise CapturedOutput()

            with patch.object(check.tempfile, "mkdtemp", return_value=str(output)), \
                    patch.object(check, "run_checked", side_effect=capture_output), \
                    patch.object(sys, "argv", ["check.py", "--godot", "unused", "--binary", sys.executable]):
                with self.assertRaises(CapturedOutput):
                    check.main()
            self.assertEqual(seen, [output.resolve()])
            self.assertNotEqual(output, output.resolve())


if __name__ == "__main__":
    unittest.main()
