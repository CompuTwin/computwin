#!/usr/bin/env python3
"""Exercise native bundle path discovery and argument forwarding."""

import importlib.util
from unittest.mock import patch
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]


class DesktopBundleContract(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)

    @unittest.skipUnless(sys.platform == "darwin", "macOS executable discovery")
    def test_relocated_launcher_finds_pack_backend_and_preserves_arguments(self):
        app = self.directory / "relocated apps with spaces" / "CompuTwin.app"
        macos = app / "Contents/MacOS"
        resources = app / "Contents/Resources"
        macos.mkdir(parents=True)
        (resources / "bin").mkdir(parents=True)
        (resources / "CompuTwin.pck").write_bytes(b"fixture")
        (resources / "bin/computwin").write_text("backend fixture")
        launcher = macos / "CompuTwin"
        subprocess.run([
            "/usr/bin/cc", "-Wall", "-Wextra", "-Werror",
            str(ROOT / "deploy/desktop/launcher.c"), "-o", str(launcher),
        ], check=True)
        runtime = macos / "CompuTwinRuntime"
        runtime.write_text('#!/bin/sh\nprintf "%s\\n" "$COMPUTWIN_BIN" "$@"\n')
        runtime.chmod(0o755)
        for arguments in (
            ["--headless", "--", "--api", "http://127.0.0.1:12345"],
            ["--", "--backend", "/a separate/backend file", "literal;$()` value"],
        ):
            with self.subTest(arguments=arguments):
                result = subprocess.run(
                    [str(launcher), *arguments], cwd=self.directory,
                    env={"PATH": "/usr/bin:/bin", "HOME": str(self.directory)},
                    text=True, capture_output=True, check=True,
                )
                # macOS resolves /var to /private/var through realpath.
                self.assertEqual(result.stdout.splitlines(), [
                    str((resources / "bin/computwin").resolve()), "--main-pack",
                    str((resources / "CompuTwin.pck").resolve()), *arguments,
                ])

    @unittest.skipUnless(sys.platform == "darwin", "macOS executable discovery")
    def test_missing_runtime_produces_an_actionable_error(self):
        macos = self.directory / "CompuTwin.app/Contents/MacOS"
        macos.mkdir(parents=True)
        launcher = macos / "CompuTwin"
        subprocess.run(["/usr/bin/cc", str(ROOT / "deploy/desktop/launcher.c"),
                        "-o", str(launcher)], check=True)
        result = subprocess.run([str(launcher)], capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("CompuTwinRuntime", result.stderr)

    def test_bundle_metadata_names_real_launcher_and_distinct_identity(self):
        spec = importlib.util.spec_from_file_location("desktop_assemble", ROOT / "scripts/desktop/assemble.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        path = self.directory / "Info.plist"
        module.write_info_plist(path, "0.1.0-dev.1")
        info = plistlib.loads(path.read_bytes())
        self.assertEqual(info["CFBundleExecutable"], "CompuTwin")
        self.assertEqual(info["CFBundleName"], "CompuTwin")
        self.assertEqual(info["CFBundleIdentifier"], "com.racktwin.desktop")
        self.assertEqual(info["CFBundlePackageType"], "APPL")
        self.assertEqual(info["CFBundleIconFile"], "CompuTwin")
        self.assertNotIn("CFBundleDocumentTypes", info, "file association needs implemented open-event handling")

    def test_external_checksum_manifest_detects_changed_and_extra_app_files(self):
        spec = importlib.util.spec_from_file_location("desktop_assemble", ROOT / "scripts/desktop/assemble.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        app = self.directory / "CompuTwin.app"
        app.mkdir()
        payload = app / "payload"
        payload.write_bytes(b"original")
        manifest = self.directory / "CompuTwin.app.SHA256SUMS"
        manifest.write_text(f"{module.release.sha256(payload)}  payload\n")
        module.verify_app_checksums(app, manifest)
        payload.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            module.verify_app_checksums(app, manifest)
        payload.write_bytes(b"original")
        (app / "unexpected").write_bytes(b"extra")
        with self.assertRaisesRegex(ValueError, "inventory"):
            module.verify_app_checksums(app, manifest)

    def test_assembly_installs_native_toolchain_before_signing(self):
        spec = importlib.util.spec_from_file_location("desktop_assemble", ROOT / "scripts/desktop/assemble.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        binary = self.directory / "racktwin"
        binary.write_bytes(b"fixture")
        notice = self.directory / "LICENSE"
        notice.write_text("fixture notice")
        godot = self.directory / "Godot.app/Contents/MacOS/Godot"
        godot.parent.mkdir(parents=True)
        godot.write_bytes(b"fixture")
        output = self.directory / "dist"
        resources = output / "CompuTwin.app/Contents/Resources"
        def copy_product(*args):
            resources.mkdir(parents=True)
            (resources / "licenses").mkdir()
        class StopBeforeSigning(Exception):
            pass
        with patch.object(sys, "argv", ["assemble", "--binary", str(binary),
                "--godot-app", str(godot.parents[2]), "--godot-license", str(notice),
                "--godot-copyright", str(notice), "--runtime-license", str(notice),
                "--version", "0.1.0", "--output", str(output)]), \
                patch.object(module.platform, "system", return_value="Darwin"), \
                patch.object(module.platform, "machine", return_value="arm64"), \
                patch.object(module.release, "require_source_files"), \
                patch.object(module, "audit_runtime"), \
                patch.object(module.release, "is_macho", return_value=True), \
                patch.object(module.os, "access", return_value=True), \
                patch.object(module.release, "copy_product_files", side_effect=copy_product), \
                patch.object(module.release, "package_libraries", return_value=[]), \
                patch.object(module.release, "audit_macho_dependencies", side_effect=StopBeforeSigning), \
                patch.object(module.release, "package_verilog_toolchain", create=True) as install:
            with self.assertRaises(StopBeforeSigning):
                module.main()
            install.assert_called_once_with(ROOT, resources.resolve(), None)

    def test_deployment_floor_covers_newer_bundled_dependency(self):
        spec = importlib.util.spec_from_file_location("desktop_assemble", ROOT / "scripts/desktop/assemble.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        self.assertEqual(module.deployment_floor(["13.0", "11.0", "26.0"]), "26.0")
        self.assertEqual(module.deployment_floor(["13.2", "13.10", "13.9.1"]), "13.10")
        plist_path = self.directory / "Info.plist"
        module.write_info_plist(plist_path, "0.1.0", "26.0")
        self.assertEqual(plistlib.loads(plist_path.read_bytes())["LSMinimumSystemVersion"], "26.0")


if __name__ == "__main__":
    unittest.main()
