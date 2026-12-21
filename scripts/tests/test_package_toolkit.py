"""Release assembly regression tests with tiny local build artifacts."""
import contextlib
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch


SPEC = importlib.util.spec_from_file_location('package_toolkit', Path(__file__).parents[1] / 'package_toolkit.py')
PACKAGER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PACKAGER)
EXTENSION_PACKAGER = Path(__file__).parents[1] / 'package_extension.mjs'


class ExtensionViewerPackagingTests(unittest.TestCase):
    def test_missing_or_empty_web_export_is_rejected_before_delivery_creation(self):
        for missing in ('viewer.pck', 'viewer.wasm', 'viewer.js', 'empty-viewer.pck'):
            with self.subTest(missing=missing), tempfile.TemporaryDirectory(prefix='computwin-viewer-package-') as directory:
                root = Path(directory)
                script = root / 'scripts/package_extension.mjs'
                script.parent.mkdir()
                script.write_bytes(EXTENSION_PACKAGER.read_bytes())
                assets = root / 'packages/extension/build/viewer'
                assets.mkdir(parents=True)
                for name in ('viewer.pck', 'viewer.wasm', 'viewer.js'):
                    if name != missing:
                        (assets / name).write_bytes(b'' if missing == 'empty-' + name else b'Fixture asset bytes')
                delivery = root / 'delivery'
                result = subprocess.run(['node', script, delivery], capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('Complete Godot web export required before packaging', result.stderr)
                self.assertFalse(delivery.exists())


class ToolkitAssemblyTests(unittest.TestCase):
    def test_verifier_rejects_pre_versioned_toolkit(self):
        spec = importlib.util.spec_from_file_location('verify_toolkit', Path(__file__).parents[1] / 'verify_toolkit.py')
        verifier = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(verifier)
        verifier.validate_toolkit_manifest({'format': 'computwin.development-toolkit.v1'})
        with self.assertRaisesRegex(ValueError, 'unsupported toolkit format'):
            verifier.validate_toolkit_manifest({'status': 'prepared'})

    def test_verifier_selects_and_pins_only_the_emitted_sealed_model(self):
        spec = importlib.util.spec_from_file_location('verify_toolkit', Path(__file__).parents[1] / 'verify_toolkit.py')
        verifier = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(verifier)
        for model_name, seal_name, wrong_seal in (
            ('model.sqlite', 'model.sqlite.json', 'system-model.json'),
            ('system-model.json', 'system-model.json', 'model.sqlite.json'),
        ):
            with self.subTest(model=model_name), tempfile.TemporaryDirectory() as directory:
                graph = Path(directory)
                trust = graph / 'trust'
                trust.mkdir()
                model = graph / model_name
                model.write_bytes(b'model fixture')
                digest = hashlib.sha256(model.read_bytes()).hexdigest()
                seal_bytes = json.dumps({'sha256': digest}).encode()
                (trust / wrong_seal).write_bytes(seal_bytes)
                with self.assertRaisesRegex(ValueError, 'Expected one sealed system model'):
                    verifier.sealed_model_files(graph)
                seal = trust / seal_name
                seal.write_bytes(seal_bytes)
                original = verifier.sealed_model_files(graph)
                self.assertEqual(original, (model, {
                    model_name: digest, 'trust/' + seal_name: hashlib.sha256(seal_bytes).hexdigest(),
                }))
                seal.write_bytes(seal_bytes + b'\n')
                self.assertNotEqual(verifier.sealed_model_files(graph), original)
                model.write_bytes(b'changed model fixture')
                with self.assertRaisesRegex(ValueError, 'digest mismatch'):
                    verifier.sealed_model_files(graph)
                other_model = 'system-model.json' if model_name == 'model.sqlite' else 'model.sqlite'
                (graph / other_model).write_bytes(b'ambiguous fixture')
                with self.assertRaisesRegex(ValueError, 'Expected one sealed system model'):
                    verifier.sealed_model_files(graph)

    def test_an_output_directory_inside_checkout_is_not_archived_as_source(self):
        with tempfile.TemporaryDirectory(prefix='memdev-toolkit-test-') as directory:
            root = Path(directory) / 'editor'
            root.mkdir()
            files = {
                'Cargo.toml': '[workspace]\n',
                'crates/fabric-cli/src/main.rs': 'fn main() {}\n',
                'package.json': '{"version":"0.1.0"}\n',
                'docs/install.md': 'Fixture installation guide\n',
                'contracts/facts.json': '{}\n',
                'examples/portable-stencil/machines/numa.json': '{}\n',
                'examples/designs/fill-in-cpu-node/design.v': 'module design; endmodule\n',
                'examples/mpi-mapping/main.c': '/* Fixture C consumer */\n',
                'examples/mpi-mapping/vendor/yyjson/LICENSE': 'Fixture dependency notice\n',
                'examples/llm-topology/model-70b.json': '{}\n',
                'scripts/verify_portable_stencil.py': '# Fixture verifier\n',
                'scripts/verify_toolkit.py': '# Fixture relocation verifier\n',
                'libraries/devices/fixture.v': 'module fixture; endmodule\n',
                'specifications/configured/fixture.json': '{"components": []}\n',
                'examples/designs/fixture/design.json': '{"sources":["../../../libraries/devices/fixture.v"],"specifications":["../../../specifications/configured/fixture.json"]}\n',
                'scripts/generate_shuffle_parts.py': '# Fixture offline panel generator\n',
                'scripts/generate_binary_shuffle_part.py': '# Fixture offline cable generator\n',
                'scripts/capture_machine.mjs': "import '@memdev/core/capture';\n",
                'uncommitted.py': '# Include ordinary uncommitted source.\n',
            }
            files.update({name: 'Fixture license or guidance\n' for name in (
                'LICENSE', 'LICENSE-MIT', 'LICENSE-APACHE', 'THIRD_PARTY.md', 'CONTRIBUTING.md', 'ARCHITECTURE.md')})
            for name, content in files.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            subprocess.run(['git', 'init', '-q', root], check=True)
            subprocess.run(['git', 'add', 'LICENSE'], cwd=root, check=True)
            subprocess.run(['git', '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
                            'commit', '-qm', 'fixture'], cwd=root, check=True)
            producer = Path(directory) / 'cli-bundle'
            (producer / 'bin').mkdir(parents=True)
            (producer / 'bin/computwin').write_text('Fixture producer launcher')
            (producer / 'metadata.json').write_text('{"schema_version":1,"version":"0.1.0","source_commit":"producer-source"}')
            (producer / 'share/computwin').mkdir(parents=True)
            out = root / 'release-candidate'

            def build(argv, logs, name, cwd=None):
                destination = logs.parent
                if name.startswith('wheel-'):
                    (destination / 'wheels' / (name + '.whl')).write_text('Fixture wheel bytes')
                elif name == 'extension':
                    extension = destination / 'extension-delivery/extension'
                    extension.mkdir(parents=True)
                    (extension / 'bootstrap.cjs').write_text('// Fixture compiled output')
                else:
                    raise AssertionError(name)
                return ''

            with patch.object(PACKAGER, 'ROOT', root), patch.object(PACKAGER, 'command', build), contextlib.redirect_stdout(io.StringIO()):
                PACKAGER.assemble(SimpleNamespace(out=out, cli_bundle=producer))
            (producer / 'metadata.json').write_text('{"schema_version":2}')
            rejected_cli = root / 'other-version-cli-candidate'
            with patch.object(PACKAGER, 'ROOT', root), patch.object(PACKAGER, 'command', build):
                with self.assertRaisesRegex(ValueError, 'unsupported CLI bundle format: found 2, accepted 1'):
                    PACKAGER.assemble(SimpleNamespace(out=rejected_cli, cli_bundle=producer))
            self.assertFalse(rejected_cli.exists())
            (producer / 'metadata.json').write_text('{"schema_version":1,"version":"0.1.0","source_commit":"producer-source"}')
            with tarfile.open(out / 'sources/computwin.tar.gz') as archive:
                members = archive.getnames()
            self.assertIn('computwin/uncommitted.py', members)
            self.assertIn('computwin/Cargo.toml', members)
            self.assertIn('computwin/crates/fabric-cli/src/main.rs', members)
            self.assertEqual([p.name for p in (out / 'sources').iterdir()], ['computwin.tar.gz'])
            self.assertFalse(any(name.startswith('computwin/release-candidate/') for name in members), members)
            manifest = json.loads((out / 'manifest.json').read_text())
            self.assertEqual(manifest['format'], 'computwin.development-toolkit.v1')
            self.assertEqual(set(manifest['source_files']), set(files))
            for name, content in files.items():
                if name.startswith('examples/'):
                    self.assertEqual((out / name).read_text(), content)
            project = out / 'examples/designs/fixture/design.json'
            for references in json.loads(project.read_text()).values():
                for reference in references:
                    dependency = (project.parent / reference).resolve()
                    self.assertTrue(dependency.is_relative_to(out.resolve()))
                    self.assertTrue(dependency.is_file(), f'missing bundled authoring input: {reference}')
                    self.assertEqual(dependency.read_bytes(), (root / dependency.relative_to(out.resolve())).read_bytes())
            for generator in ('generate_shuffle_parts.py', 'generate_binary_shuffle_part.py'):
                self.assertEqual((out / 'scripts' / generator).read_bytes(),
                                 (root / 'scripts' / generator).read_bytes())
            self.assertEqual((out / 'producer/bin/computwin').read_bytes(), (producer / 'bin/computwin').read_bytes())
            self.assertEqual(json.loads((out / 'producer/metadata.json').read_text()),
                             json.loads((producer / 'metadata.json').read_text()))
            self.assertEqual(manifest['producer_source_commit'], 'producer-source')
            self.assertEqual(manifest['toolkit_version'], '0.1.0')
            self.assertIsNone(manifest['native_platform'])


if __name__ == '__main__':
    unittest.main()
