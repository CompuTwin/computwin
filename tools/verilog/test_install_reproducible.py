#!/usr/bin/env python3
"""Byte-reproducibility regression for tools/verilog/install.py (RT-ARCH-144).

The installation pin is the SHA-256 of the installed SHA256SUMS manifest, so it
must depend only on the installer inputs, never on the installation directory,
the staging directory name, the interpreter's hash seed or the clock.

Fast tests always run. The end-to-end install tests download the pinned Python
and Yosys source archives, so they run only with COMPUTWIN_TEST_VERILOG_INSTALL=1.
COMPUTWIN_TEST_VERILOG_INSTALL_CACHE optionally names an archive cache directory
(passed to install.py --cache).
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import install  # noqa: E402
import smoke  # noqa: E402

INPUTS = ("install.py", "requirements.txt", "python-runtime.json", "run_tcl.py", "native_yosys.py", "yosys-source.json", "licenses")


def manifest_digest(root):
    return hashlib.sha256((Path(root) / "SHA256SUMS").read_bytes()).hexdigest()


def manifest_lines(root):
    return (Path(root) / "SHA256SUMS").read_text().splitlines()


def differing(first, second):
    a, b = set(manifest_lines(first)), set(manifest_lines(second))
    return sorted(a - b), sorted(b - a)


class ManifestRules(unittest.TestCase):
    """Network-free checks of the documented determinism rules."""

    def test_runtime_and_license_formats_v1_are_read_and_another_version_is_rejected_before_installation(self):
        for filename, current, other, message in (
            ("python-runtime.json", "computwin.verilog-runtime.v1", "computwin.verilog-runtime.v2",
             "unsupported Verilog runtime lock format: found computwin.verilog-runtime.v2, accepted computwin.verilog-runtime.v1"),
            ("licenses/provenance.json", "computwin.toolchain-licenses.v1", "computwin.toolchain-licenses.v2",
             "unsupported toolchain license provenance format: found computwin.toolchain-licenses.v2, accepted computwin.toolchain-licenses.v1"),
        ):
            with self.subTest(filename=filename), tempfile.TemporaryDirectory() as temporary:
                source = Path(temporary)
                for name in ("python-runtime.json", "licenses/provenance.json"):
                    target = source / name
                    target.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(HERE / name, target)
                path = source / filename
                document = json.loads(path.read_text())
                self.assertEqual(document["format"], current)
                document["format"] = other
                path.write_text(json.dumps(document))
                with mock.patch.object(install, "HERE", source), mock.patch.object(install.urllib.request, "urlopen") as download:
                    with self.assertRaisesRegex(ValueError, message):
                        install.install(source / "output")
                download.assert_not_called()
                self.assertFalse((source / "output").exists())

    def test_install_test_driver_does_not_write_source_bytecode(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary)
            (source / "install.py").write_text(
                "import sys\nfrom pathlib import Path\n"
                "sys.path.insert(0, str(Path(__file__).parent))\n"
                "import installer_dependency\n")
            (source / "installer_dependency.py").write_text("VALUE = 1\n")
            with mock.patch.object(InstallReproducibility, "cache", source / "cache", create=True):
                InstallReproducibility.install(source, source / "toolchain")
            self.assertFalse((source / "__pycache__").exists(),
                             "installer subprocess must preserve the attested source tree")

    def test_bundled_python_runs_never_write_bytecode(self):
        with mock.patch.object(install.subprocess, "check_output", return_value="") as call:
            install.run("python3", "-c", "pass")
        env = call.call_args.kwargs["env"]
        self.assertEqual(env["PYTHONDONTWRITEBYTECODE"], "1")
        # -I makes the interpreter ignore PYTHON* variables, so -B must be explicit.
        self.assertEqual(install.PYTHON_FLAGS, ("-I", "-B"))
        # The caller's environment must not re-enable bytecode or inject paths.
        with mock.patch.dict(os.environ, {"PYTHONDONTWRITEBYTECODE": "", "PYTHONPYCACHEPREFIX": "/elsewhere"}):
            with mock.patch.object(install.subprocess, "check_output", return_value="") as call:
                install.run("python3", "-c", "pass")
        env = call.call_args.kwargs["env"]
        self.assertEqual(env["PYTHONDONTWRITEBYTECODE"], "1")
        self.assertNotIn("PYTHONPYCACHEPREFIX", env)

    def test_manifest_covers_every_file_sorted_and_refuses_bytecode(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "b").mkdir()
            (root / "b/z.py").write_text("print('z')\n")
            (root / "a.so").write_bytes(b"\x7fELF")
            (root / "b/data").write_bytes(b"")
            lines = install.manifest(root).splitlines()
            self.assertEqual([line.split("  ", 1)[1] for line in lines], ["a.so", "b/data", "b/z.py"])
            self.assertEqual(lines[0].split("  ")[0], hashlib.sha256(b"\x7fELF").hexdigest())
            # Bytecode is never excluded silently: its presence fails closed.
            (root / "b/__pycache__").mkdir()
            (root / "b/__pycache__/z.cpython-313.pyc").write_bytes(b"x")
            with self.assertRaisesRegex(ValueError, "bytecode"):
                install.manifest(root)
            shutil.rmtree(root / "b/__pycache__")
            (root / "stray.pyc").write_bytes(b"x")
            with self.assertRaisesRegex(ValueError, "bytecode"):
                install.manifest(root)
            # Bytecode shipped byte-for-byte in the pinned archive is input and is hashed.
            shipped = {"stray.pyc": hashlib.sha256(b"x").hexdigest()}
            self.assertIn(f"{shipped['stray.pyc']}  stray.pyc", install.manifest(root, shipped).splitlines())
            (root / "stray.pyc").write_bytes(b"rewritten")
            with self.assertRaisesRegex(ValueError, "bytecode"):
                install.manifest(root, shipped)
            os.remove(root / "stray.pyc")
            (root / "linked").symlink_to(root / "b", target_is_directory=True)
            with self.assertRaisesRegex(ValueError, "directory symlink"):
                install.manifest(root)
            os.remove(root / "linked")
            (root / "escape").symlink_to("/etc/hosts")
            with self.assertRaisesRegex(ValueError, "escaping"):
                install.manifest(root)

    def test_installer_generated_console_scripts_are_removed_with_their_record_rows(self):
        with tempfile.TemporaryDirectory() as temporary:
            site = Path(temporary) / "site-packages"
            (site / "bin").mkdir(parents=True)
            (site / "bin/yosys").write_text("#!/tmp/.verilog-install-abc/toolchain/python/bin/python3\n")
            info = site / "example_package-0.70.dist-info"
            info.mkdir()
            (info / "RECORD").write_text(
                "../../bin/yosys,sha256=abc,228\n"
                "example_package/__init__.py,sha256=def,10\n"
                "example_package-0.70.dist-info/RECORD,,\n")
            install.drop_console_scripts(site)
            self.assertFalse((site / "bin").exists())
            self.assertEqual((info / "RECORD").read_text(),
                             "example_package/__init__.py,sha256=def,10\nexample_package-0.70.dist-info/RECORD,,\n")
            # Anything else outside the target is refused rather than dropped.
            (info / "RECORD").write_text("../../share/thing,sha256=abc,1\n")
            with self.assertRaisesRegex(ValueError, "outside"):
                install.drop_console_scripts(site)


@unittest.skipUnless(os.environ.get("COMPUTWIN_TEST_VERILOG_INSTALL") == "1",
                     "set COMPUTWIN_TEST_VERILOG_INSTALL=1 to run network-backed installs")
class InstallReproducibility(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temporary = tempfile.TemporaryDirectory(prefix="rt144-")
        cls.base = Path(cls.temporary.name)
        cache = os.environ.get("COMPUTWIN_TEST_VERILOG_INSTALL_CACHE")
        cls.cache = Path(cache) if cache else cls.base / "cache"
        cls.first = cls.install(HERE, cls.base / "one/toolchain")
        cls.second = cls.install(HERE, cls.base / "two/deeper path/other-name")

    @classmethod
    def tearDownClass(cls):
        cls.temporary.cleanup()

    @classmethod
    def install(cls, source, output):
        env = {key: value for key, value in os.environ.items() if not key.startswith("PYTHON")}
        subprocess.run([sys.executable, "-I", "-B", str(source / "install.py"), "--output", str(output), "--cache", str(cls.cache)],
                       check=True, env=env, stdout=subprocess.DEVNULL)
        return output

    def test_identical_inputs_give_identical_manifest_digest(self):
        removed, added = differing(self.first, self.second)
        self.assertEqual(manifest_digest(self.first), manifest_digest(self.second),
                         f"{len(removed)} manifest lines differ; first: {removed[:5]} second: {added[:5]}")
        print(f"\nRT-ARCH-144 manifest {install.platform.system()}-{install.platform.machine()} "
              f"{manifest_digest(self.first)} files={len(manifest_lines(self.first))}", file=sys.stderr)

    def test_installation_holds_no_bytecode_or_install_path(self):
        lock = json.loads((HERE / "python-runtime.json").read_text())
        release = lock["platforms"][f"{install.platform.system()}-{install.platform.machine()}"]
        shipped = {}
        with tarfile.open(self.cache / f"python-{release['sha256']}.tar.gz", "r:gz") as tar:
            for member in tar.getmembers():
                if member.isfile() and install.is_bytecode(member.name):
                    shipped[member.name.removeprefix("./")] = hashlib.sha256(tar.extractfile(member).read()).hexdigest()
        for root in (self.first, self.second):
            # Only bytecode shipped byte-for-byte in the pinned archive may exist.
            found = {p.relative_to(root).as_posix(): install.sha256(p) for p in root.rglob("*.py[co]")}
            self.assertEqual(found, shipped)
            self.assertEqual({p.relative_to(root).parent.as_posix() for p in root.rglob("__pycache__")},
                             {str(Path(name).parent.parent) for name in shipped})
            needles = [str(root).encode(), b".verilog-install-"]
            for path in root.rglob("*"):
                if path.is_file() and not path.is_symlink():
                    data = path.read_bytes()
                    for needle in needles:
                        self.assertNotIn(needle, data, path)

    def test_use_does_not_change_the_installed_closure(self):
        smoke.verify(self.first)
        subprocess.run([self.first / "bin/yosys", "-V"], check=True, stdout=subprocess.DEVNULL)
        # Topology conformance uses flatten; reporting the pinned -V alone
        # cannot establish that this reduced build includes its required passes.
        design = self.base / "flatten.v"
        design.write_text("module child(input a, output y); assign y = a; endmodule\n"
                          "module top(input a, output y); child instance0(a, y); endmodule\n")
        subprocess.run([self.first / "bin/yosys", "-Q", "-T", "-p",
                        "read_verilog flatten.v; hierarchy -check -top top; flatten; write_json flattened.json"],
                       cwd=self.base, check=True, stdout=subprocess.DEVNULL)
        top = json.loads((self.base / "flattened.json").read_text())["modules"]["top"]
        self.assertEqual({name: cell["type"] for name, cell in top["cells"].items()},
                         {"instance0": "$scopeinfo"})
        self.assertEqual(top["cells"]["instance0"]["connections"], {})
        self.assertEqual(top["ports"]["a"]["bits"], top["ports"]["y"]["bits"])
        script = self.base / "version.tcl"
        script.write_text("puts [info patchlevel]\n")
        subprocess.run([self.first / "bin/tclsh", script], check=True, stdout=subprocess.DEVNULL)
        smoke.verify(self.first)
        self.assertEqual(manifest_digest(self.first), manifest_digest(self.second))

    def test_one_input_byte_changes_only_its_manifest_line(self):
        source = self.base / "mutated-source"
        source.mkdir()
        for name in INPUTS:
            (shutil.copytree if (HERE / name).is_dir() else shutil.copy2)(HERE / name, source / name)
        with (source / "run_tcl.py").open("ab") as stream:
            stream.write(b"#")
        mutated = self.install(source, self.base / "mutated/toolchain")
        self.assertNotEqual(manifest_digest(mutated), manifest_digest(self.first))
        removed, added = differing(self.first, mutated)
        self.assertEqual([line.split("  ", 1)[1] for line in removed], ["run_tcl.py"])
        self.assertEqual([line.split("  ", 1)[1] for line in added], ["run_tcl.py"])


if __name__ == "__main__":
    unittest.main()
