"""Release qualification must not mix native GPU and bundle candidates."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class NativeBinarySelection(unittest.TestCase):
    def selection(self, bundle=None, override=None, consumer="test_native_gpu_components", attribute="CLIENT_BIN"):
        env = {k: v for k, v in os.environ.items()
               if k not in ('COMPUTWIN_NATIVE_BUNDLE', 'COMPUTWIN_GPU_CLIENT_BIN_DIR')}
        if bundle is not None:
            env['COMPUTWIN_NATIVE_BUNDLE'] = str(bundle)
        if override is not None:
            env['COMPUTWIN_GPU_CLIENT_BIN_DIR'] = str(override)
        return subprocess.run(
            [sys.executable, '-c',
             f'from tests.acceptance.native_consumers.{consumer} import {attribute}; print({attribute})'],
            cwd=ROOT, env=env, capture_output=True, text=True, timeout=30)

    CONSUMERS = (
        ('test_native_gpu_components', 'CLIENT_BIN'),
        ('test_native_datacenter_capture', 'BIN'),
        ('test_native_nvl_capture', 'BIN'),
    )

    def test_bundle_selects_its_own_binaries_without_a_second_setting(self):
        with tempfile.TemporaryDirectory() as temporary:
            bundle = Path(temporary) / 'candidate'
            for consumer, attribute in self.CONSUMERS:
                with self.subTest(consumer=consumer):
                    result = self.selection(bundle=bundle, consumer=consumer, attribute=attribute)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout.strip(), str((bundle / 'bin').resolve()))

    def test_conflicting_candidate_override_rejects_before_native_execution(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for consumer, attribute in self.CONSUMERS:
                with self.subTest(consumer=consumer):
                    result = self.selection(bundle=root / 'candidate', override=root / 'other-bin',
                                            consumer=consumer, attribute=attribute)
                    self.assertNotEqual(result.returncode, 0, result.stdout)
                    self.assertIn('same candidate', result.stderr)

    def test_linux_bundle_assembles_all_three_locked_release_candidate_binaries(self):
        script = (ROOT / 'scripts/ci/native_mpi.sh').read_text()
        start = script.index('run cli-build cargo build')
        end = script.index('\nrun python-venv', start)
        assembly = script[start:end]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / 'source'
            (source / 'lib/mate_keys').mkdir(parents=True)
            (source / 'lib/mate_keys/fixture').write_text('fixture')
            build = root / 'build.py'
            build.write_text(
                'import os,sys\n'
                'from pathlib import Path\n'
                'args=sys.argv[1:]\n'
                'assert args[1:3] == ["cargo", "build"], args\n'
                'assert "--locked" in args, args\n'
                'assert "--release" in args, args\n'
                'assert args[args.index("--manifest-path")+1] == os.environ["native_source"]+"/Cargo.toml", args\n'
                'out=Path(os.environ["CARGO_TARGET_DIR"])/"release"\n'
                'out.mkdir(parents=True,exist_ok=True)\n'
                'for i,arg in enumerate(args[:-1]):\n'
                ' if arg == "--bin": (out/args[i+1]).write_text("candidate "+args[i+1])\n'
                ' if arg == "--example":\n'
                '  (out/"examples").mkdir(exist_ok=True)\n'
                '  (out/"examples"/args[i+1]).write_text("protocol fixture")\n')
            env = {**os.environ, 'native_source': str(source),
                   'run_root': str(root / 'run'), 'CARGO_TARGET_DIR': str(root / 'target'),
                   'TEST_PYTHON': sys.executable, 'TEST_BUILD': str(build)}
            result = subprocess.run(
                ['bash', '-c', 'set -euo pipefail\nrun() { "$TEST_PYTHON" "$TEST_BUILD" "$@"; }\n' + assembly + '\ntest -f "$COMPUTWIN_NATIVE_BUNDLE/bin/computwin"'],
                env=env, capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            for name in ('computwin',):
                binary = root / 'run/native-runtime/bin' / name
                self.assertTrue(binary.is_file(), f'missing selected-candidate binary: {name}')
                self.assertEqual(binary.read_text(), 'candidate ' + name)

    def test_equivalent_symlink_and_standalone_override_remain_supported(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            bundle = root / 'candidate'
            (bundle / 'bin').mkdir(parents=True)
            alias = root / 'alias'
            alias.symlink_to(bundle / 'bin', target_is_directory=True)
            for chosen_bundle in (bundle, None):
                for consumer, attribute in self.CONSUMERS:
                    with self.subTest(consumer=consumer, bundle=chosen_bundle):
                        result = self.selection(bundle=chosen_bundle, override=alias,
                                                consumer=consumer, attribute=attribute)
                        self.assertEqual(result.returncode, 0, result.stderr)
                        self.assertEqual(result.stdout.strip(), str((bundle / 'bin').resolve()))


if __name__ == '__main__':
    unittest.main()
