"""Source lock integrity checks; full build reproducibility lives in test_install_reproducible."""
import io
import json
from unittest import mock
from pathlib import Path
import tempfile
import unittest

HERE = Path(__file__).resolve().parent

class NativeSource(unittest.TestCase):
    def test_source_lock_v1_is_read_and_another_version_is_rejected_before_download(self):
        import sys
        sys.path.insert(0, str(HERE))
        import native_yosys
        document = json.loads((HERE / "yosys-source.json").read_text())
        self.assertEqual(document["format"], "computwin.yosys-source.v1")
        document["format"] = "computwin.yosys-source.v2"
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "yosys-source.json").write_text(json.dumps(document))
            with mock.patch.object(native_yosys, "HERE", root), mock.patch.object(native_yosys, "fetch_archive") as fetch:
                with self.assertRaisesRegex(
                        ValueError,
                        "unsupported Yosys source lock format: found computwin.yosys-source.v2, "
                        "accepted computwin.yosys-source.v1"):
                    native_yosys.build_yosys(root / "installed", root / "work")
            fetch.assert_not_called()

    def test_corrupt_cached_archive_is_rejected_before_unpack(self):
        import sys
        sys.path.insert(0, str(HERE))
        from native_yosys import fetch_archive
        with tempfile.TemporaryDirectory() as temporary:
            archive = Path(temporary) / ('0' * 64 + '.tar.gz')
            archive.write_bytes(b'corrupt source')
            with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                fetch_archive({'sha256': '0' * 64, 'path': 'yosys',
                               'url': 'https://invalid.example/never-requested'}, temporary)

    def test_download_hash_mismatch_does_not_enter_cache(self):
        import sys
        sys.path.insert(0, str(HERE))
        from native_yosys import fetch_archive
        with tempfile.TemporaryDirectory() as temporary:
            with mock.patch('native_yosys.urllib.request.urlopen', return_value=io.BytesIO(b'wrong source')):
                with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                    fetch_archive({'sha256': '0' * 64, 'path': 'yosys',
                                   'url': 'https://invalid.example/mocked'}, temporary)
            self.assertEqual(list(Path(temporary).iterdir()), [])

class NativeNotices(unittest.TestCase):
    def test_locked_dependency_notices_are_copied_byte_for_byte_and_required(self):
        import sys
        sys.path.insert(0, str(HERE))
        import native_yosys
        expected = (
            "boost_regex/include/boost/regex.hpp", "cxxopts/LICENSE",
            "fmt/LICENSE", "fmt/doc/LICENSE-exception", "symfpu/LICENSE",
            "symfpu/LICENSE-BSD", "symfpu/LICENSE-GPL3", "tomlplusplus/LICENSE",
        )
        with tempfile.TemporaryDirectory() as temporary:
            source, installed = Path(temporary) / "source", Path(temporary) / "installed"
            originals = {}
            for relative in expected:
                path = source / "libs" / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                originals[relative] = ("upstream notice: " + relative + "\r\n").encode()
                path.write_bytes(originals[relative])
            native_yosys.copy_dependency_notices(source, installed)
            actual = {p.relative_to(installed / "licenses/yosys-dependencies").as_posix(): p.read_bytes()
                      for p in (installed / "licenses/yosys-dependencies").rglob("*") if p.is_file()}
            self.assertEqual(actual, originals)
            (source / "libs/fmt/LICENSE").unlink()
            with self.assertRaises(FileNotFoundError):
                native_yosys.copy_dependency_notices(source, Path(temporary) / "missing")

if __name__ == '__main__':
    unittest.main()
