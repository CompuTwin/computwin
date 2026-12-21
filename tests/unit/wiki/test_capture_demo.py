"""Wiki recording must build native output and stop on a failed producer."""
import argparse
import importlib.util
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[3]
spec = importlib.util.spec_from_file_location('capture_wiki_demo', ROOT / 'scripts/capture_wiki_demo.py')
demo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(demo)


class CaptureDemo(unittest.TestCase):
    def exercise(self, fail_build=False, model_name='model.sqlite', mutate_seal=False):
        temp = tempfile.TemporaryDirectory(prefix='wiki recording ')
        self.addCleanup(temp.cleanup)
        base = Path(temp.name)
        cli = base / 'racktwin'
        cli.write_bytes(b'fixture CLI identity')
        bundle = base / 'bundle'
        (bundle / 'bin').mkdir(parents=True)
        for binary in ('computwin',):
            (bundle / 'bin' / binary).write_bytes(binary.encode())
        args = argparse.Namespace(out=base / 'recording', bundle=bundle, python='python', cli=cli)
        calls = []

        def run(argv, **kwargs):
            argv = list(map(str, argv))
            calls.append(argv)
            if len(argv) > 1 and argv[1] == 'build':
                if fail_build:
                    return subprocess.CompletedProcess(argv, 2, '', 'invalid design')
                graph = Path(argv[argv.index('-o')+1])
                graph.mkdir()
                (graph / model_name).write_bytes(b'fixture model')
                (graph / 'trust').mkdir()
                seal_name = 'model.sqlite.json' if model_name == 'model.sqlite' else model_name
                (graph / 'trust' / seal_name).write_bytes(b'fixture integrity seal')
                return subprocess.CompletedProcess(argv, 0, 'Built system model\n', '')
            if argv[0] == 'node':
                model = Path(argv[argv.index('--machine')+1])
                self.assertEqual(model.name, model_name, 'capture must consume engine output')
                self.assertTrue(model.exists(), 'build must precede capture')
                if mutate_seal:
                    (model.parent / 'trust/model.sqlite.json').write_bytes(b'changed integrity seal')
                self.assertEqual(argv[argv.index('--owner')+1], 'host')
                facts = Path(argv[argv.index('--out')+1])
                facts.write_text(json.dumps({'domains':[]}))
                Path(str(facts)+'.capture.json').write_text(json.dumps({'details':[], 'calls':[]}))
                result = {'status':'ok'}
            else:
                interleaved = 'interleaved' in argv[2]
                result = {'status':'passed', 'all_outputs_equal':True, 'numerical_cases':[1,2,3],
                          'partition_to_domain': [1,0] if interleaved else [0,1]}
            return subprocess.CompletedProcess(argv, 0, json.dumps(result), '')
        with patch.object(demo.subprocess, 'run', side_effect=run):
            if fail_build:
                with self.assertRaises(subprocess.CalledProcessError):
                    demo.capture(args)
            elif mutate_seal:
                with self.assertRaisesRegex(ValueError, 'System model seal changed'):
                    demo.capture(args)
            else:
                demo.capture(args)
        return args, calls

    def test_build_capture_execute_use_native_output_for_both_models(self):
        args, calls = self.exercise()
        self.assertEqual(len(calls), 6)
        for i, name in enumerate(('numa', 'numa-interleaved')):
            build, capture, execute = calls[i*3:i*3+3]
            self.assertEqual(build[1:3], ['build', str(ROOT / 'examples/designs' / name / 'design.v')])
            self.assertEqual(capture[capture.index('--root')+1], str((args.out / (name+'.graph')).resolve()))
            self.assertEqual(Path(execute[2]), (args.out / (name+'.json')).resolve())
        receipt = json.loads((args.out / 'checkpoint.json').read_text())
        self.assertEqual(receipt['status'], 'passed')
        self.assertEqual(receipt['format'], 'computwin.wiki-capture-checkpoint.v1')
        self.assertEqual(len(receipt['system_models']), 2)
        self.assertEqual(receipt['binary_sha256'], {
            'computwin': hashlib.sha256(b'fixture CLI identity').hexdigest(),
            'capture_cli': hashlib.sha256(b'computwin').hexdigest(),
        })
        for model in receipt['system_models'].values():
            self.assertEqual(len(model['sha256']), 64)
        public = json.loads((args.out / 'demonstration.json').read_text())
        self.assertEqual(public['source'], 'examples/designs/{numa,numa-interleaved}')

    def test_changed_seal_prevents_publication(self):
        args, calls = self.exercise(mutate_seal=True)
        self.assertEqual(len(calls), 6)
        self.assertFalse((args.out / 'demonstration.json').exists())

    def test_failed_build_retains_receipt_and_does_not_capture(self):
        args, calls = self.exercise(fail_build=True)
        self.assertEqual(len(calls), 1)
        receipt = json.loads((args.out / 'checkpoint.json').read_text())
        self.assertEqual(receipt['status'], 'failed')
        self.assertEqual(receipt['format'], 'computwin.wiki-capture-checkpoint.v1')
        self.assertEqual(receipt['commands'][0]['exit_code'], 2)
        self.assertFalse((args.out / 'demonstration.json').exists())


if __name__ == '__main__':
    unittest.main()
