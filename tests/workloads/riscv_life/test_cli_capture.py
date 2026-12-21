"""CLI/SDK capture uses real sealed-model exports, without an MCP server."""
import atexit
import json
import os
from pathlib import Path
import sys
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'examples/workloads/riscv-life'))
sys.path.insert(0, str(ROOT / 'python/computwin_topology/src'))
from cli_capture import capture_model
from computwin_topology.target import TargetError, TargetSession

_FIXTURE_CACHE_DIR = None
_BUILT_FIXTURES = {}


def fixture_model(test, name):
    """A private copy of a sealed model built from a fixture Verilog design."""
    global _FIXTURE_CACHE_DIR
    if name not in _BUILT_FIXTURES:
        if _FIXTURE_CACHE_DIR is None:
            _FIXTURE_CACHE_DIR = tempfile.TemporaryDirectory(prefix='computwin-riscv-fixtures-')
            atexit.register(_FIXTURE_CACHE_DIR.cleanup)
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        design = ROOT / 'tests/fixtures/development-context/designs' / name / 'design.v'
        graph = Path(_FIXTURE_CACHE_DIR.name) / f'{name}.graph'
        subprocess.run([executable, 'build', str(design), '-o', str(graph)],
                       check=True, capture_output=True)
        _BUILT_FIXTURES[name] = graph
    directory = tempfile.TemporaryDirectory()
    test.addCleanup(directory.cleanup)
    source = _BUILT_FIXTURES[name]
    copy = Path(directory.name) / name
    (copy / 'trust').mkdir(parents=True)
    shutil.copyfile(source / 'model.sqlite', copy / 'model.sqlite')
    shutil.copyfile(source / 'trust/model.sqlite.json', copy / 'trust/model.sqlite.json')
    return copy / 'model.sqlite'


class CliCaptureTests(unittest.TestCase):
    def test_capture_sealed_fixture_and_preserve_provenance(self):
        source = fixture_model(self, 'explicit-relations')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / 'capture.json'
            capture_model(source, output, executable=executable)
            capture = json.loads(output.read_text())
            self.assertEqual(capture['version'], 1)
            self.assertEqual(capture['source']['kind'], 'system_model')
            self.assertEqual(capture['coverage']['internal_topology'], 'modeled')
            self.assertTrue(capture['snapshot']['fingerprint'].startswith('sha256:'))
            self.assertTrue(capture['details'])
            self.assertTrue(capture['components'])
            self.assertTrue(capture['connections'])
            self.assertTrue(all(row['entity']['kind'] == 'device' for row in capture['details']))
            self.assertTrue(all(row['entity']['kind'] == 'internal_component' for row in capture['components']))
            self.assertTrue(all('evidence' in row for row in capture['connections']))
            with self.assertRaises(FileExistsError):
                capture_model(source, output, executable=executable)

    def assert_replacing_valid_capture_invalidates_held_snapshot(self, original, alternate,
                                                                directory, executable, code):
        from check import sealed_model_paths, sha, stage_model

        model = stage_model(original, directory / 'held')
        _, held_seal = sealed_model_paths(model)
        _, replacement_seal = sealed_model_paths(alternate)
        with TargetSession(model, executable=executable) as held:
            initial = held.describe()
            self.assertEqual(initial['source']['sha256'], 'sha256:' + sha(original))
            self.assertEqual(held.query('list', page_size=1)['snapshot'], initial['snapshot'])
            shutil.copyfile(alternate, model)
            shutil.copyfile(replacement_seal, held_seal)
            with TargetSession(model, executable=executable) as replacement:
                current = replacement.describe()
                self.assertEqual(current['source']['sha256'], 'sha256:' + sha(alternate))
                self.assertNotEqual(current['snapshot']['fingerprint'], initial['snapshot']['fingerprint'])
            with self.assertRaises(TargetError) as caught:
                held.query('list', page_size=1)
            self.assertEqual(caught.exception.code, code)

    def test_live_capture_rejects_replacing_a_sealed_model_with_another_valid_model(self):
        original = fixture_model(self, 'scoped-entities')
        alternate = fixture_model(self, 'explicit-relations')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with tempfile.TemporaryDirectory() as directory:
            self.assert_replacing_valid_capture_invalidates_held_snapshot(
                original, alternate, Path(directory), executable, 'STALE_SNAPSHOT')

    def test_normalized_capture_preserves_relations_and_rejects_model_changes(self):
        from check import require_calls, sealed_model_paths, sha, stage_stale_model
        from discovery import discover_capture

        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        workload = ROOT / 'examples/workloads/riscv-life'
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            authoring = root / 'authoring'
            project_rel = Path('examples/designs/riscv-datacenter')
            project = authoring / project_rel
            shutil.copytree(ROOT / project_rel, project)
            manifest_file = project / 'design.json'
            manifest = json.loads(manifest_file.read_text())
            for name in manifest['sources']:
                relative = (ROOT / project_rel / name).resolve().relative_to(ROOT)
                target = authoring / relative
                if target.parent != project:
                    target.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(ROOT / relative, target)
            built = []
            for chips in (1, 2):
                manifest['parameters'] = {'RACKS': 1, 'TRAYS': 1, 'BOARDS': 1, 'CHIPS': chips}
                manifest_file.write_text(json.dumps(manifest))
                graph = root / f'chip-{chips}.graph'
                subprocess.run([executable, 'build', str(project / 'design.v'), '-o', str(graph)],
                               capture_output=True, text=True, check=True)
                model, seal = sealed_model_paths(graph)
                self.assertEqual(model.name, 'model.sqlite')
                self.assertEqual(json.loads(seal.read_text())['sha256'], sha(model))
                built.append((model, seal))
            shutil.rmtree(authoring)
            original, original_seal = built[0]
            alternate, _ = built[1]
            env = dict(os.environ, COMPUTWIN_YOSYS='/nonexistent/hidden-yosys',
                       COMPUTWIN_TCLSH='/nonexistent/hidden-tclsh')
            sdk_path = root / 'sdk.json'
            capture_model(original, sdk_path, executable=executable)
            node_path = root / 'node.json'
            subprocess.run(['node', str(workload / 'capture.mjs'), '--executable', executable,
                            '--root', str(original.parent), '--machine', str(original),
                            '--owner', 'DC', '--output', str(node_path)],
                           env=env, capture_output=True, text=True, check=True, timeout=120)
            sdk, node = (json.loads(path.read_text()) for path in (sdk_path, node_path))
            for data in (sdk, node):
                self.assertEqual(data['source']['sha256'], 'sha256:' + sha(original))
            require_calls(node)

            def relations(data):
                return {json.dumps({key: value for key, value in row.items() if key != 'evidence'},
                                   sort_keys=True) for row in data['connections']}

            expected, actual = relations(sdk), relations(node)
            self.assertEqual(len(actual), len(expected), 'complete native relation census')
            self.assertTrue(actual == expected, 'Node pages and SDK exports differ by relation identity')
            exports = {row['id']: row for row in node['connections']
                       if row.get('medium') == 'interface_export'}
            for identity, near, far, port in (
                    ('board/export/network0', 'board', 'board/nic', 'network0'),
                    ('board/chips[0]/chip/export/ingress', 'board/chips[0]/chip',
                     'board/chips[0]/chip/mesh/rows[0]/columns[0]/entry/core', 'ingress')):
                row = exports[identity]
                self.assertEqual(row['kind'], 'internal_link')
                self.assertEqual((row['from']['component_id'], row['from']['port']), (near, port))
                self.assertEqual((row['to']['component_id'], row['to']['port']), (far, port))
            self.assertEqual(len(discover_capture(node).chips), 1)
            self.assert_replacing_valid_capture_invalidates_held_snapshot(
                original, alternate, root, executable, 'STALE_SNAPSHOT')

            mixed = root / 'mixed'
            shutil.copytree(original.parent, mixed)
            historical = fixture_model(self, 'scoped-entities')
            shutil.copyfile(historical, mixed / historical.name)
            historical_seal = sealed_model_paths(historical)[1]
            shutil.copyfile(historical_seal, mixed / 'trust' / historical_seal.name)
            selected, _ = sealed_model_paths(mixed)
            self.assertEqual(selected.name, 'model.sqlite')
            with TargetSession(mixed, executable=executable) as live:
                self.assertEqual(live.describe()['source']['uri'], selected.as_uri())
            selected.unlink()
            with self.assertRaisesRegex(ValueError, 'sealed model and trust sidecar'):
                sealed_model_paths(mixed)

            bad = stage_stale_model(original, alternate, root / 'stale')
            self.assertEqual(sha(bad), sha(alternate))
            self.assertEqual(sha(sealed_model_paths(bad)[1]), sha(original_seal))
            output, scratch = root / 'capture.json', root / 'scratch'
            result = subprocess.run(['node', str(workload / 'capture.mjs'), '--executable', executable,
                                     '--root', str(bad.parent), '--machine', str(bad), '--owner', 'DC',
                                     '--output', str(output), '--scratch-root', str(scratch)],
                                    env=env, capture_output=True, text=True, timeout=30)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('system model integrity mismatch', result.stderr)
            self.assertFalse(output.exists())
            self.assertFalse(scratch.exists())

    def test_rejects_tampered_export_before_capture_publication(self):
        import hashlib
        import io
        from cli_capture import _write_records

        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'records.jsonl'
            original = b'{"a":1}\n'
            path.write_bytes(b'{"a":2}\n')  # Same length and row count.
            receipt = {'bytes': len(original), 'records': 1,
                       'sha256': hashlib.sha256(original).hexdigest()}
            with self.assertRaisesRegex(ValueError, 'receipt'):
                _write_records(io.StringIO(), path, receipt)

    def test_hall_qualifier_accepts_cli_without_mcp_arguments(self):
        import subprocess
        result = subprocess.run([sys.executable, str(ROOT / 'examples/workloads/riscv-life/check_hall.py'), '--help'],
                                capture_output=True, text=True, check=True)
        self.assertIn('--computwin', result.stdout)
        self.assertNotIn('--racktwin', result.stdout)
        self.assertNotIn('--server', result.stdout)
        self.assertNotIn('--worker', result.stdout)
        for tool in ('cli_capture.py', 'run_generic.py'):
            help_text = subprocess.run([sys.executable, str(ROOT / 'examples/workloads/riscv-life' / tool), '--help'], capture_output=True, text=True, check=True, env={**os.environ, 'PYTHONPATH': str(ROOT / 'python/computwin_topology/src')}).stdout
            self.assertIn('--computwin', help_text, tool)
            self.assertNotIn('--racktwin', help_text, tool)

    def test_failed_session_close_does_not_publish_capture(self):
        import hashlib
        from unittest.mock import patch
        class FailingClose:
            def __init__(self, *_args, **_kwargs): pass
            def __enter__(self): return self
            def __exit__(self, *_args): raise RuntimeError('close failed')
            def describe(self):
                return {'source': {}, 'snapshot': {'fingerprint': 'x'}, 'coverage': {}, 'authority': {}}
            def export(self, kinds, output):
                data = b'{"kind":"test"}\n'
                output.write_bytes(data)
                return {'version': 1, 'format': 'computwin.target-export-jsonl.v1', 'query_contract_version': 1, 'complete': True, 'kinds': kinds, 'snapshot_fingerprint': 'x',
                        'bytes': len(data), 'records': 1, 'sha256': hashlib.sha256(data).hexdigest()}
        with tempfile.TemporaryDirectory() as directory, patch('cli_capture.TargetSession', FailingClose):
            output = Path(directory) / 'capture.json'
            with self.assertRaisesRegex(RuntimeError, 'close failed'):
                capture_model(Path('model'), output)
            self.assertFalse(output.exists())

    def test_qualification_scratch_is_on_its_output_volume(self):
        from check_hall import capture_environment
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            inherited = {'TMPDIR': '/old/system/temp', 'KEEP': 'yes'}
            env = capture_environment(root, inherited)
            scratch = Path(env['TMPDIR'])
            self.assertTrue(scratch.is_dir())
            self.assertEqual(scratch.parent, root.resolve())
            self.assertEqual(env['KEEP'], 'yes')
            self.assertEqual(inherited['TMPDIR'], '/old/system/temp')
            import subprocess
            child_env = dict(os.environ, **env)
            child = subprocess.run([sys.executable, '-c',
                                    'import tempfile; print(tempfile.mkdtemp())'],
                                   env=child_env, text=True, capture_output=True, check=True)
            self.assertEqual(Path(child.stdout.strip()).parent, scratch)

    def test_native_projection_uses_selected_scratch_and_cleans_it(self):
        import subprocess
        source = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            scratch = root / 'scratch'; scratch.mkdir()
            output = root / 'devices.jsonl'
            env = dict(os.environ, TMPDIR=str(scratch))
            result = subprocess.run([executable, 'target', 'export', str(source), '--kind', 'device',
                                     '--output', str(output)], env=env, text=True, capture_output=True, check=True)
            receipt = json.loads(result.stdout)
            self.assertTrue(receipt['complete'])
            first = json.loads(output.read_text().splitlines()[0])
            # Exported references cite the evidence published beside the
            # export by digest, never the session scratch that is removed on
            # exit; only the receipt names the published file.
            evidence = root / 'devices.jsonl.evidence.sqlite'
            self.assertEqual(receipt['evidence']['path'], str(evidence))
            reference = first['evidence'][0]['source_refs'][0]
            self.assertEqual(reference['evidence'], 'materialized')
            self.assertNotIn('uri', reference)
            self.assertEqual(reference['sha256'], receipt['evidence']['sha256'])
            self.assertNotIn('devices.jsonl', output.read_text())
            self.assertTrue(evidence.is_file())
            self.assertNotIn(str(scratch), output.read_text())
            self.assertEqual(list(scratch.iterdir()), [])
