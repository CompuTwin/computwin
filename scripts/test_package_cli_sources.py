"""Real tar fixtures exercise both modern and Python-3.11.2 extraction APIs."""
import importlib.util
import io
from pathlib import Path
import stat
import tarfile
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location('package_cli_sources', Path(__file__).with_name('package_cli_sources.py'))
PACKAGE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PACKAGE)


class LegacyTar:
    """Old API rejects filter=; underlying modern tar uses explicit trusted mode."""
    def __init__(self, archive):
        self.archive = archive

    def getmembers(self):
        return self.archive.getmembers()

    def extractall(self, path, members=None):
        # Old root extraction expects integer uid/gid, not 3.12's None sentinel.
        assert all(isinstance(item.uid, int) and isinstance(item.gid, int) for item in members)
        if hasattr(tarfile, 'data_filter'):
            self.archive.extractall(path, members=members, filter='fully_trusted')
        else:
            self.archive.extractall(path, members=members)


class PackageExtractionTests(unittest.TestCase):
    def archive(self, entries):
        stream = io.BytesIO()
        with tarfile.open(fileobj=stream, mode='w') as archive:
            for name, kind in entries:
                entry = tarfile.TarInfo(name)
                entry.mode = 0o6777
                entry.type = kind
                entry.linkname = '../../outside'
                payload = b'owned package data'
                if kind == tarfile.REGTYPE:
                    entry.size = len(payload)
                    archive.addfile(entry, io.BytesIO(payload))
                else:
                    archive.addfile(entry)
        stream.seek(0)
        return tarfile.open(fileobj=stream)

    def test_old_runtime_regular_package_extracts_without_filter_keyword(self):
        with tempfile.TemporaryDirectory() as temporary, self.archive([('pkg-1/src/lib.rs', tarfile.REGTYPE)]) as archive:
            root = Path(temporary)
            PACKAGE.extract_package(LegacyTar(archive), root, 'pkg-1', use_filter=False)
            self.assertEqual((root / 'pkg-1/src/lib.rs').read_bytes(), b'owned package data')
            self.assertFalse((root / 'pkg-1/src/lib.rs').stat().st_mode & (stat.S_ISUID | stat.S_ISGID | stat.S_ISVTX))

    def test_all_guards_run_before_writing_any_member(self):
        bad = [('pkg-1/../../escape', tarfile.REGTYPE), ('/pkg-1/absolute', tarfile.REGTYPE),
               ('foreign/file', tarfile.REGTYPE), ('pkg-1/link', tarfile.SYMTYPE),
               ('pkg-1/hardlink', tarfile.LNKTYPE), ('pkg-1/device', tarfile.CHRTYPE)]
        for legacy in (False, True):
            for entry in bad:
                with self.subTest(legacy=legacy, entry=entry), tempfile.TemporaryDirectory() as temporary, self.archive([('pkg-1/good', tarfile.REGTYPE), entry]) as archive:
                    root = Path(temporary)
                    with self.assertRaises(ValueError):
                        PACKAGE.extract_package(LegacyTar(archive) if legacy else archive, root, 'pkg-1', use_filter=not legacy)
                    self.assertEqual(list(root.iterdir()), [])

    def test_existing_directory_symlink_cannot_redirect_legacy_extraction(self):
        with tempfile.TemporaryDirectory() as temporary, self.archive([('pkg-1/redirect/file', tarfile.REGTYPE)]) as archive:
            root = Path(temporary) / 'output'
            outside = Path(temporary) / 'outside'
            (root / 'pkg-1').mkdir(parents=True)
            outside.mkdir()
            (root / 'pkg-1/redirect').symlink_to(outside, target_is_directory=True)
            with self.assertRaises(ValueError):
                PACKAGE.extract_package(LegacyTar(archive), root, 'pkg-1', use_filter=False)
            self.assertEqual(list(outside.iterdir()), [])


if __name__ == '__main__':
    unittest.main()
