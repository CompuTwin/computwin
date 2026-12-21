"""Native corpus coverage and report format (RT-ARCH-809). The model analyses and their controls
moved to crates/fabric-cli/tests/verilog_onboarding.rs (RT-ARCH-1055): a term build writes no system-model.json."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / 'examples/verilog'


class NativeCorpus(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location('native_corpus', EXAMPLES / 'corpus.py')
        cls.tool = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.tool)

    def test_native_coverage_rejects_missing_manifest_entry_and_source(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ('one', 'two'):
                folder = root / 'examples/designs' / name
                folder.mkdir(parents=True)
                (folder / 'design.v').write_text('module design; endmodule\n')
            entries = self.tool.discover(root)
            self.tool.check_coverage(root, entries)
            with self.assertRaisesRegex(ValueError, 'coverage mismatch'):
                self.tool.check_coverage(root, entries[:-1])
            (root / entries[0]).unlink()
            with self.assertRaisesRegex(ValueError, 'coverage mismatch'):
                self.tool.check_coverage(root, entries)

    def test_manifest_covers_every_topology_source(self):
        manifest = json.loads((EXAMPLES / 'corpus/manifest.json').read_text())
        native = json.loads((self.tool.ORACLES / 'corpus-native-manifest.json').read_text())
        self.tool.check_coverage(ROOT, native['examples'])
        self.assertEqual(len(manifest['examples']), 114)
        for row in manifest['examples']:
            if row['status'] == 'blocked_source':
                self.assertTrue(row['diagnostic'])
            else:
                self.assertEqual(row['status'], 'translated')
                folder = EXAMPLES / 'corpus' / row['directory']
                for filename in ('design.v', 'specifications.json'):
                    self.assertTrue((folder / filename).is_file(), (row['source'], filename))
        for source in native['examples']:
            folder = (ROOT / source).parent
            data = json.loads((folder / 'design.json').read_text())
            self.assertEqual(data['format'], 'computwin.design.v1')
            for path in data['sources'] + data['specifications'] + data.get('constraints', []):
                self.assertTrue((folder / path).is_file(), (source, path))

    def test_corpus_parity_format_reads_v1_and_rejects_any_other_version(self):
        self.assertEqual(self.tool.FORMAT, self.tool.CURRENT_CORPUS_PARITY_FORMAT)
        self.assertEqual(self.tool.CURRENT_CORPUS_PARITY_FORMAT, 'computwin-native-corpus-parity.v1')
        current = {
            'format': self.tool.CURRENT_CORPUS_PARITY_FORMAT,
            'scope': self.tool.SCOPE,
            'examples': [{
                'source': 'examples/designs/lane-diversity-800g-1xmpo16/design.v',
                'system_model_parity': True,
            }],
        }
        loaded = self.tool.load_report(current)
        self.assertIs(loaded, current)
        for probe in ('computwin-native-corpus-parity.v2', 'racktwin-native-corpus-parity.v1', ''):
            with self.subTest(probe=probe):
                probed = dict(current)
                probed['format'] = probe
                with self.assertRaisesRegex(
                        ValueError,
                        'unsupported native corpus parity format: found '
                        f'{probe}, accepted computwin-native-corpus-parity.v1'):
                    self.tool.load_report(probed)


if __name__ == '__main__':
    unittest.main()
