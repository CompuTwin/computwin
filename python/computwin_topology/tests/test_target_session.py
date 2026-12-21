"""Real CLI consumer acceptance; no MCP fixture or model parser substitute."""
import atexit
import os
import json
import shutil
import subprocess
import tempfile
from pathlib import Path
import unittest

from computwin_topology.target import TargetError, TargetSession
import computwin_topology.target as sdk

ROOT = Path(__file__).resolve().parents[3]
_FIXTURE_CACHE_DIR = None
_BUILT_FIXTURES = {}


def _cached_fixture_graph(name):
    global _FIXTURE_CACHE_DIR
    if name not in _BUILT_FIXTURES:
        if _FIXTURE_CACHE_DIR is None:
            _FIXTURE_CACHE_DIR = tempfile.TemporaryDirectory(prefix='computwin-py-fixtures-')
            atexit.register(_FIXTURE_CACHE_DIR.cleanup)
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        design = ROOT / 'tests/fixtures/development-context/designs' / name / 'design.v'
        graph = Path(_FIXTURE_CACHE_DIR.name) / f'{name}.graph'
        subprocess.run([executable, 'build', str(design), '-o', str(graph)],
                       check=True, capture_output=True)
        _BUILT_FIXTURES[name] = graph
    return _BUILT_FIXTURES[name]


def fixture_model(test, name):
    """A private copy of a sealed model built from a fixture Verilog design."""
    directory = tempfile.TemporaryDirectory()
    test.addCleanup(directory.cleanup)
    source = _cached_fixture_graph(name)
    copy = Path(directory.name) / name
    (copy / 'trust').mkdir(parents=True)
    shutil.copyfile(source / 'model.sqlite', copy / 'model.sqlite')
    shutil.copyfile(source / 'trust/model.sqlite.json', copy / 'trust/model.sqlite.json')
    return copy / 'model.sqlite'


class TargetSessionTests(unittest.TestCase):
    def test_programming_guide_keeps_unverified_runtime_unknown(self):
        model = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with TargetSession(model, executable=executable) as target:
            guide = target.guide()
            self.assertEqual(guide['format'], 'computwin.target-programming-guide.v1')
            self.assertEqual(guide['runtime']['state'], 'unknown')
            self.assertEqual(guide['snapshot'], target.describe()['snapshot'])
            self.assertNotIn('build_command', guide['runtime'])
            self.assertNotIn('run_command', guide['runtime'])

    def test_caller_context_returns_apart_from_the_model_facts(self):
        model = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        context = {'format': 'computwin.caller-context.v1', 'isa': 'rv32i', 'os': 'bare metal',
                   'communication': 'message passing'}
        with TargetSession(model, executable=executable) as target:
            plain = target.guide()
            guide = target.guide(context=context)
            report = guide.pop('caller_context')
            self.assertNotIn('caller_context', plain)
            self.assertEqual(report['supplied_by'], 'caller')
            self.assertIs(report['verified'], False)
            self.assertEqual(report['document'], context)
            self.assertRegex(report['sha256'], '^sha256:[0-9a-f]{64}$')
            self.assertEqual(report['contradictions'], [])
            self.assertEqual(guide['runtime'], plain['runtime'])
            self.assertEqual(guide['hardware_groups'], plain['hardware_groups'])
            entity = target.query('list', kinds=['device'], page_size=1)['items'][0]['entity']
            answer = target.query('inspect', entity=entity, context=context)
            self.assertEqual(answer['caller_context']['sha256'], report['sha256'])
            self.assertNotIn('caller_context', target.query('inspect', entity=entity))
            with self.assertRaises(TargetError) as raised:
                target.guide(context={**context, 'cores': 4})
            self.assertEqual(raised.exception.code, 'INVALID_ARGUMENT')

    def test_programming_guide_rejects_contract_for_different_target(self):
        from computwin_topology.target import TargetError
        model = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with TargetSession(model, executable=executable) as target:
            with self.assertRaisesRegex(TargetError, 'runtime contract does not match target'):
                target.guide(runtime_contract='riscv-hall-life-v1')

    def test_frozen_session_requires_explicit_verification_of_source(self):
        from computwin_topology.target import TargetError
        model = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with TargetSession(model, executable=executable, frozen=True) as target:
            before = target.describe()
            data = bytearray(model.read_bytes()); data[-1] ^= 1; model.write_bytes(data)
            self.assertEqual(target.describe(), before)
            with self.assertRaises(TargetError) as changed:
                target.verify()
            self.assertIn(changed.exception.code, ('INPUT_CHANGED', 'STALE_SNAPSHOT'))
            with self.assertRaises(TargetError) as stale:
                target.describe()
            self.assertEqual(stale.exception.code, 'STALE_SNAPSHOT')

    def test_repeated_queries_and_context_cleanup(self):
        model = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with TargetSession(model, executable=executable) as target:
            first = target.describe()
            second = target.describe()
            self.assertEqual(first['snapshot'], second['snapshot'])
            self.assertEqual(first['format'], 'computwin.target-description.v1')
            self.assertEqual(first['version'], 1)
            self.assertEqual(first['query_contract_version'], 1)
            self.assertNotIn('contract_version', first)
            self.assertEqual(first['runtime']['state'], 'unknown')
            nic = next(g for g in first['hardware_groups']
                       if g['facts'].get('component_kind') == 'nic_controller')
            self.assertEqual(nic['count'], 4)
            self.assertEqual(nic['facts']['pcie'], {'generation': 4, 'lanes': 8})
            self.assertTrue(nic['example']['source_refs'])
            memory = next(g for g in first['hardware_groups']
                          if g['facts'].get('component_kind') == 'memory_module')
            self.assertEqual(memory['facts']['capacity_bytes'], 8589934592)
            self.assertEqual(memory['specification']['state'], 'known')
            page = target.query('list', page_size=2)
            self.assertEqual(page['snapshot'], first['snapshot'])
            self.assertEqual(page['status'], 'ok')
            with tempfile.TemporaryDirectory() as directory:
                output = Path(directory) / 'devices.jsonl'
                receipt = target.export(['device'], output)
                self.assertEqual(receipt['bytes'], output.stat().st_size)
                self.assertGreater(receipt['records'], 0)
            process = target.process
        self.assertIsNotNone(process.poll())
        with self.assertRaises(RuntimeError):
            target.describe()


class BoardListingTests(unittest.TestCase):
    """Declared no-connects and reachability domains through `target session` (RT-ARCH-812)."""

    def board(self):
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        project = Path(directory.name) / 'board-pads'
        shutil.copytree(ROOT / 'examples/designs/board-pads', project)
        graph = Path(directory.name) / 'board.graph'
        subprocess.run([executable, 'build', str(project / 'design.json'), '-o', str(graph)],
                       check=True, capture_output=True)
        return executable, graph

    def test_validation_pages_and_one_shot_share_the_normalized_report(self):
        retained = os.environ.get('COMPUTWIN_VALIDATION_MODEL')
        if retained:
            executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
            model = Path(retained)
        else:
            executable, graph = self.board()
            model = graph / 'model.sqlite'
        self.assertTrue(model.is_file())
        with TargetSession(model, executable=executable) as target:
            first = target.query('validate', policy='diagnostic_review', page_size=2)
            self.assertEqual(first['status'], 'ok')
            self.assertEqual(first['authority']['policy'], 'diagnostic_review')
            self.assertTrue(first['authority']['policy_satisfied'])
            self.assertIn(first['authority']['evidence_level'], ('diagnostic_only', 'checked'))
            self.assertIn(first['verdict'], ('valid', 'invalid'))
            self.assertEqual(first['snapshot'], target.describe()['snapshot'])
            self.assertEqual(first['returned_count'], 2)
            self.assertIsNotNone(first['next_cursor'])
            rows = first['items'][:]
            cursor = first['next_cursor']
            while cursor is not None:
                page = target.query('validate', policy='diagnostic_review', page_size=2,
                                    cursor=cursor)
                for key in ('snapshot', 'source', 'authority', 'coverage', 'totals',
                            'report_sha256', 'verdict', 'total_count'):
                    self.assertEqual(page[key], first[key], key)
                rows.extend(page['items'])
                cursor = page['next_cursor']
            self.assertEqual([row['sequence'] for row in rows], list(range(first['total_count'])))
            with self.assertRaises(TargetError) as wrong_policy:
                target.query('validate', policy='require_checked', page_size=2,
                             cursor=first['next_cursor'])
            self.assertEqual(wrong_policy.exception.code, 'INVALID_CURSOR')
        args = [executable, 'target', 'query', str(model), '--operation', 'validate']
        complete = subprocess.run(args + ['--arguments', '{"policy":"diagnostic_review","page_size":1000}', '--json'],
                                  check=True, capture_output=True, text=True)
        reply = json.loads(complete.stdout)
        self.assertEqual(reply['items'], rows)
        for key in ('source', 'authority', 'coverage', 'totals', 'report_sha256', 'verdict'):
            self.assertEqual(reply[key], first[key], key)
        self.assertEqual(reply['snapshot']['fingerprint'], first['snapshot']['fingerprint'])
        self.assertIsNone(reply['next_cursor'])
        compact = subprocess.run(args + ['--arguments', '{"policy":"diagnostic_review","page_size":1000}'],
                                 check=True, capture_output=True, text=True)
        self.assertIn('Validation ' + first['verdict'], compact.stdout)
        short = subprocess.run(args + ['--arguments', '{"policy":"diagnostic_review","page_size":1}', '--json'],
                               capture_output=True, text=True)
        self.assertNotEqual(short.returncode, 0)
        self.assertIn('no partial result published', short.stdout + short.stderr)

    def test_frozen_and_strict_normalized_queries_check_their_own_snapshots(self):
        retained = os.environ.get('COMPUTWIN_VALIDATION_MODEL')
        if retained:
            executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
            graph = Path(retained).parent
        else:
            executable, graph = self.board()
        with tempfile.TemporaryDirectory() as scratch:
            for frozen in (False, True):
                model = Path(scratch) / str(frozen) / 'model.sqlite'
                shutil.copytree(graph, model.parent)
                with TargetSession(model, executable=executable, frozen=frozen) as target:
                    prior = target.query('validate', policy='diagnostic_review', page_size=2)
                    bad_page = {'policy': 'diagnostic_review', 'page_size': 2, 'cursor': 'wrong-cursor'}
                    with self.assertRaises(TargetError) as bad_cursor:
                        target.query('validate', **bad_page)
                    self.assertEqual(bad_cursor.exception.code, 'INVALID_CURSOR')
                    # A same-length edit must be caught by the content check.
                    contents = bytearray(model.read_bytes())
                    contents[-1] ^= 1
                    model.write_bytes(contents)
                    if frozen:
                        self.assertEqual(target.query('validate', policy='diagnostic_review', page_size=2), prior)
                        with self.assertRaises(TargetError) as changed:
                            target.verify()
                        self.assertEqual(changed.exception.code, 'STALE_SNAPSHOT')
                    else:
                        # A projection error still needs the strict postcheck.
                        with self.assertRaises(TargetError) as stale_page:
                            target.query('validate', **bad_page)
                        self.assertEqual(stale_page.exception.code, 'STALE_SNAPSHOT')
                    with self.assertRaises(TargetError) as changed:
                        target.query('validate', policy='diagnostic_review', page_size=2)
                    self.assertEqual(changed.exception.code, 'STALE_SNAPSHOT')
                    with self.assertRaises(TargetError) as stale:
                        target.query('list', page_size=1)
                    self.assertEqual(stale.exception.code, 'STALE_SNAPSHOT')

    def test_one_list_names_the_declared_no_connects_the_nets_and_their_members(self):
        executable, graph = self.board()
        with TargetSession(graph, executable=executable) as target:
            pads = target.query('list', no_connect=True)
            self.assertEqual(
                [item['entity'] for item in pads['items']],
                [{'kind': 'internal_port', 'owner_path': 'board', 'component_id': 'U1', 'port': port}
                 for port in ('3', '4')])
            self.assertEqual(pads['total_count'], 2)
            first = target.query('list', no_connect=True, owner_path='board', page_size=1)
            second = target.query('list', no_connect=True, owner_path='board', page_size=1,
                                  cursor=first['next_cursor'])
            self.assertEqual([first['total_count'], second['total_count']], [2, 2])
            self.assertEqual(first['items'] + second['items'], pads['items'])
            self.assertIsNone(second.get('next_cursor'))
            empty = target.query('list', no_connect=True, owner_path='board/U1')
            self.assertEqual(empty['total_count'], 0)
            self.assertEqual(empty['items'], [])
            nets = target.query('list', kinds=['reachability_domain'])
            self.assertEqual(
                [(item['entity']['name'], item['member_count']) for item in nets['items']],
                [('domain:net_GND', 4), ('domain:net_SIG', 3), ('domain:net_VCC', 3)])
            detail = target.query('inspect', entity=nets['items'][1]['entity'])['detail']
            self.assertEqual(detail['members'], ['board/C2/1', 'board/R1/2', 'board/U1/2'])
            self.assertEqual(detail['properties']['member_count']['value'], 3)
            with self.assertRaises(TargetError) as refused:
                target.query('list', no_connect=True, kinds=['device'])
            self.assertEqual(refused.exception.code, 'INVALID_ARGUMENT')

    @staticmethod
    def resolved(properties, evidence):
        """Each property with its evidence_index replaced by the evidence record it names."""
        out = {}
        for name, prop in properties.items():
            prop = dict(prop)
            if 'evidence_index' in prop:
                prop['evidence_record'] = evidence[prop.pop('evidence_index')]
            out[name] = prop
        return out

    def test_include_properties_returns_each_parts_properties_in_the_page(self):
        executable, graph = self.board()
        with TargetSession(graph, executable=executable) as target:
            page = target.query('list', kinds=['internal_component'], include_properties=True)
            self.assertGreaterEqual(len(page['items']), 3)
            for item in page['items']:
                detail = target.query('inspect', entity=item['entity'])['detail']
                expected = {k: v for k, v in detail['properties'].items() if k != 'specification'}
                self.assertEqual(self.resolved(item['properties'], item['evidence']),
                                 self.resolved(expected, detail['evidence']))
                self.assertEqual(item['properties']['specification_id']['state'], 'known')
            placed = [item for item in page['items'] if 'placement_x_mm' in item['properties']]
            self.assertGreaterEqual(len(placed), 2)
            # The filter keeps only the named keys; the specification text only when named.
            named = target.query('list', kinds=['internal_component'], include_properties=True,
                                 properties=['specification_id', 'specification'])
            self.assertTrue(all(set(item['properties']) == {'specification_id', 'specification'}
                                for item in named['items']))
            # The list's evidence is trimmed to the entries its properties name.
            filtered = target.query('list', kinds=['internal_component'], include_properties=True,
                                    properties=['specification_id', 'footprint'])
            for item in filtered['items']:
                used = {p['evidence_index'] for p in item['properties'].values()
                        if 'evidence_index' in p}
                self.assertEqual(used, set(range(len(item.get('evidence', [])))))
            self.assertLess(len(json.dumps(filtered)), len(json.dumps(page)))
            # Paging carries the properties.
            first = target.query('list', kinds=['internal_component'], include_properties=True,
                                 page_size=1)
            second = target.query('list', kinds=['internal_component'], include_properties=True,
                                  page_size=1, cursor=first['next_cursor'])
            self.assertEqual([first['items'][0], second['items'][0]], page['items'][:2])
            with self.assertRaises(TargetError) as refused:
                target.query('list', kinds=['internal_component'], properties=['footprint'])
            self.assertEqual(refused.exception.code, 'INVALID_ARGUMENT')


class ProtocolFailureTests(unittest.TestCase):
    def test_guide_v1_is_read_and_any_other_identity_is_rejected(self):
        from unittest.mock import Mock
        from computwin_topology.target import TargetError
        accepted = {'format': 'computwin.target-programming-guide.v1', 'version': 1}
        target = TargetSession.__new__(TargetSession)
        target._call = Mock(return_value=accepted)
        target._shutdown = Mock()
        self.assertIs(target.guide(), accepted)
        target._shutdown.assert_not_called()
        identity = 'computwin.target-programming-guide.v1'
        rejected = [({'format': 'computwin.target-programming-guide.v2', 'version': 1},
                     'computwin.target-programming-guide.v2', identity),
                    ({}, None, identity)]
        rejected += [({'format': identity, 'version': value}, value, 1)
                     for value in (None, 0, 2, True, '1')]
        for result, found, expected in rejected:
            target = TargetSession.__new__(TargetSession)
            target._call = Mock(return_value=result)
            target._shutdown = Mock()
            with self.subTest(result=result):
                with self.assertRaises(TargetError) as caught:
                    target.guide()
                self.assertEqual(str(caught.exception),
                                 f'unsupported target guide format: found {found}, accepted {expected}')
                target._shutdown.assert_called_once()

    def test_guide_uses_the_session_protocol(self):
        from unittest.mock import Mock
        target = TargetSession.__new__(TargetSession)
        expected = {'format': 'computwin.target-programming-guide.v1', 'version': 1, 'runtime': {'state': 'unknown'}}
        target._call = Mock(return_value=expected)
        self.assertEqual(target.guide(), expected)
        target._call.assert_called_once_with('guide', {})

    def test_guide_passes_the_requested_runtime_contract(self):
        from unittest.mock import Mock
        target = TargetSession.__new__(TargetSession)
        target._call = Mock(return_value={'format': 'computwin.target-programming-guide.v1', 'version': 1, 'runtime': {'state': 'unknown'}})
        target.guide(runtime_contract='riscv-hall-life-v1')
        target._call.assert_called_once_with('guide', {'runtime_contract': 'riscv-hall-life-v1'})

    def test_guide_passes_declared_cuts_as_a_local_file_reference(self):
        from unittest.mock import Mock
        target = TargetSession.__new__(TargetSession)
        target._call = Mock(return_value={'format': 'computwin.target-programming-guide.v1', 'version': 1, 'runtime': {'state': 'unknown'}})
        target.guide(runtime_contract='riscv-hall-life-v1', declared_cuts=Path('/tmp/cuts.json'))
        target._call.assert_called_once_with('guide', {'runtime_contract': 'riscv-hall-life-v1',
                                                       'declared_cuts': '/tmp/cuts.json'})

    def test_guide_passes_the_caller_context_in_the_session_arguments(self):
        from unittest.mock import Mock
        target = TargetSession.__new__(TargetSession)
        target._call = Mock(return_value={'format': 'computwin.target-programming-guide.v1', 'version': 1, 'runtime': {'state': 'unknown'}})
        context = {'format': 'computwin.caller-context.v1', 'isa': 'rv32i'}
        target.guide(context=context)
        target._call.assert_called_once_with('guide', {'context': context})

    def test_verify_rejects_missing_or_false_confirmation(self):
        from unittest.mock import Mock
        from computwin_topology.target import TargetError
        for value in (None, False, 1):
            with self.subTest(value=value):
                target = TargetSession.__new__(TargetSession)
                target._call = Mock(return_value={'verified': value})
                target._shutdown = Mock()
                with self.assertRaises(TargetError):
                    target.verify()
                target._shutdown.assert_called_once()

    def test_frozen_session_rejects_unconfirmed_mode(self):
        import io
        from unittest.mock import Mock, patch
        from computwin_topology.target import TargetError
        process = Mock()
        process.stdin = io.StringIO()
        process.stdout = io.StringIO(json.dumps({'protocol_version': 1, 'status': 'ready',
            'snapshot_mode': 'strict', 'target': {'snapshot': {'fingerprint': 'a'}}}) + '\n')
        process.poll.return_value = 0
        with patch('computwin_topology.target.subprocess.Popen', return_value=process):
            with self.assertRaisesRegex(TargetError, 'frozen'):
                TargetSession('unused', timeout=10, frozen=True)

    def test_rejects_boolean_protocol_version_and_response_id(self):
        import io
        from unittest.mock import Mock, patch
        from computwin_topology.target import TargetError

        # Protocol validation does not depend on launching a Python interpreter.
        # Exercise the real SDK reader with deterministic fake protocol bytes.
        for field in ('protocol_version', 'id'):
            with self.subTest(field=field):
                ready = {'protocol_version': True if field == 'protocol_version' else 1,
                         'status': 'ready', 'target': {'snapshot': {'fingerprint': 'a'}}}
                reply = {'protocol_version': 1, 'id': True, 'status': 'ok',
                         'result': {'snapshot': {'fingerprint': 'a'}}}
                process = Mock()
                process.stdin = io.StringIO()
                process.stdout = io.StringIO(''.join(json.dumps(v) + '\n' for v in (ready, reply)))
                process.poll.return_value = None
                process.terminate.side_effect = lambda: setattr(process.poll, 'return_value', 0)
                with patch('computwin_topology.target.subprocess.Popen', return_value=process):
                    if field == 'protocol_version':
                        with self.assertRaisesRegex(TargetError, 'unsupported target protocol format: found True, accepted 1'):
                            TargetSession('unused', timeout=10)
                    else:
                        target = TargetSession('unused', timeout=10)
                        with self.assertRaisesRegex(TargetError, 'response ID mismatch'):
                            target.describe()
                    process.terminate.assert_called_once()
                    process.wait.assert_called_once()

    def test_mismatched_response_id_terminates_process(self):
        import tempfile
        import textwrap
        from computwin_topology.target import TargetError

        with tempfile.TemporaryDirectory() as directory:
            executable = Path(directory) / 'fake-target'
            executable.write_text(textwrap.dedent('''\
                #!/usr/bin/env python3
                import json, sys, time
                print(json.dumps({'protocol_version': 1, 'status': 'ready',
                                  'target': {'snapshot': {'fingerprint': 'a'}}}), flush=True)
                sys.stdin.readline()
                print(json.dumps({'protocol_version': 1, 'id': 99, 'status': 'ok',
                                  'result': {'snapshot': {'fingerprint': 'a'}}}), flush=True)
                time.sleep(30)
            '''))
            executable.chmod(0o755)
            target = TargetSession('unused', executable=str(executable), timeout=60)
            with self.assertRaisesRegex(TargetError, 'response ID mismatch'):
                target.describe()
            self.assertIsNotNone(target.process.poll())

    def test_timeout_terminates_unresponsive_process(self):
        import tempfile
        import textwrap
        from computwin_topology.target import TargetError

        with tempfile.TemporaryDirectory() as directory:
            executable = Path(directory) / 'fake-target'
            executable.write_text(textwrap.dedent('''\
                #!/usr/bin/env python3
                import json, sys, time
                print(json.dumps({'protocol_version': 1, 'status': 'ready',
                                  'target': {'snapshot': {'fingerprint': 'a'}}}), flush=True)
                sys.stdin.readline()
                time.sleep(30)
            '''))
            executable.chmod(0o755)
            target = TargetSession('unused', executable=str(executable), timeout=60)
            target._timeout = 1  # Bound the unresponsive operation, not process startup.
            with self.assertRaisesRegex(TargetError, 'timed out'):
                target.describe()
            self.assertIsNotNone(target.process.poll())

    def test_export_receipt_must_match_session_snapshot(self):
        import io
        from unittest.mock import Mock, patch
        from computwin_topology.target import TargetError

        snapshot = {'fingerprint': 'expected'}
        ready = {'protocol_version': 1, 'status': 'ready', 'target': {'snapshot': snapshot}}
        reply = {'protocol_version': 1, 'id': 1, 'status': 'ok',
                 'result': {'snapshot': snapshot, 'receipt': {
                     'version': 1, 'format': 'computwin.target-export-jsonl.v1',
                     'query_contract_version': sdk.QUERY_CONTRACT_VERSION,
                     'complete': True, 'evidence': {'path': '/tmp/unused.evidence.json', 'uri': 'file:///tmp/unused.evidence.json', 'bytes': 1, 'sha256': 'sha256:' + '0' * 64}, 'snapshot_fingerprint': 'different'}}}
        process = Mock()
        process.stdin = io.StringIO()
        process.stdout = io.StringIO(''.join(json.dumps(v) + '\n' for v in (ready, reply)))
        process.poll.return_value = None
        process.terminate.side_effect = lambda: setattr(process.poll, 'return_value', 0)
        with patch('computwin_topology.target.subprocess.Popen', return_value=process):
            target = TargetSession('unused', timeout=60)
            with self.assertRaisesRegex(TargetError, 'snapshot'):
                target.export(['device'], '/tmp/unused')
            process.terminate.assert_called_once()
            process.wait.assert_called_once()

    def test_export_receipt_v1_is_read_and_any_other_identity_is_rejected(self):
        from unittest.mock import Mock
        from computwin_topology.target import TargetError
        identity = 'computwin.target-export-jsonl.v1'
        valid = {'version': 1, 'format': identity,
                 'query_contract_version': sdk.QUERY_CONTRACT_VERSION,
                 'complete': True, 'evidence': {'path': '/tmp/unused.evidence.json', 'uri': 'file:///tmp/unused.evidence.json', 'bytes': 1, 'sha256': 'sha256:' + '0' * 64}, 'snapshot_fingerprint': 'expected'}
        missing_contract = dict(valid)
        del missing_contract['query_contract_version']
        missing_evidence = dict(valid)
        del missing_evidence['evidence']
        format_message = 'unsupported target export receipt format: found {}, accepted {}'
        contract_message = 'unsupported target export receipt query contract format: found {}, accepted 1'
        invalid = [({**valid, 'format': 'computwin.target-export-jsonl.v2'},
                    format_message.format('computwin.target-export-jsonl.v2', identity)),
                   ({k: v for k, v in valid.items() if k != 'format'}, format_message.format(None, identity))]
        invalid += [({**valid, 'version': value}, format_message.format(value, 1))
                    for value in (None, 0, 2, True, '1')]
        invalid += [(missing_contract, contract_message.format(None))]
        invalid += [({**valid, 'query_contract_version': value}, contract_message.format(value))
                    for value in (True, str(sdk.QUERY_CONTRACT_VERSION), sdk.QUERY_CONTRACT_VERSION + 1,
                                  0, float(sdk.QUERY_CONTRACT_VERSION))]
        invalid += [(missing_evidence, 'invalid target export receipt'),
                    ({**valid, 'evidence': {**valid['evidence'], 'uri': '/tmp/unused.evidence.json'}},
                     'invalid target export receipt'),
                    ({**valid, 'evidence': {**valid['evidence'], 'bytes': True}},
                     'invalid target export receipt')]
        target = TargetSession.__new__(TargetSession)
        target._snapshot = {'fingerprint': 'expected'}
        target._call = Mock(return_value={'receipt': valid})
        target._shutdown = Mock()
        self.assertIs(target.export(['device'], '/tmp/unused'), valid)
        target._shutdown.assert_not_called()
        for receipt, message in invalid:
            with self.subTest(receipt=receipt):
                target = TargetSession.__new__(TargetSession)
                target._snapshot = {'fingerprint': 'expected'}
                target._call = Mock(return_value={'receipt': receipt})
                target._shutdown = Mock()
                with self.assertRaises(TargetError) as caught:
                    target.export(['device'], '/tmp/unused')
                self.assertEqual(str(caught.exception), message)
                target._shutdown.assert_called_once()

    def test_rejects_incomplete_export_receipt(self):
        from unittest.mock import Mock
        from computwin_topology.target import TargetError
        target = TargetSession.__new__(TargetSession)
        target._snapshot = {'fingerprint': 'expected'}
        target._call = Mock(return_value={'receipt': {
            'version': 1, 'format': 'computwin.target-export-jsonl.v1',
            'query_contract_version': sdk.QUERY_CONTRACT_VERSION,
            'complete': False, 'evidence': {'path': '/tmp/unused.evidence.json', 'uri': 'file:///tmp/unused.evidence.json', 'bytes': 1, 'sha256': 'sha256:' + '0' * 64}, 'snapshot_fingerprint': 'expected'}})
        target._shutdown = Mock()
        with self.assertRaisesRegex(TargetError, 'receipt'):
            target.export(['device'], '/tmp/unused')
        target._shutdown.assert_called_once()

    def test_rejects_boolean_export_receipt_version(self):
        from unittest.mock import Mock
        from computwin_topology.target import TargetError
        target = TargetSession.__new__(TargetSession)
        target._snapshot = {'fingerprint': 'expected'}
        target._call = Mock(return_value={'receipt': {
            'version': True, 'format': 'computwin.target-export-jsonl.v1',
            'query_contract_version': sdk.QUERY_CONTRACT_VERSION,
            'complete': True, 'evidence': {'path': '/tmp/unused.evidence.json', 'uri': 'file:///tmp/unused.evidence.json', 'bytes': 1, 'sha256': 'sha256:' + '0' * 64}, 'snapshot_fingerprint': 'expected'}})
        target._shutdown = Mock()
        with self.assertRaisesRegex(TargetError, 'receipt'):
            target.export(['device'], '/tmp/unused')
        target._shutdown.assert_called_once()

class ProgrammingBriefTests(unittest.TestCase):
    def test_session_returns_compact_brief_with_unknown_runtime(self):
        model = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with TargetSession(model, executable=executable) as target:
            brief = target.brief()
            self.assertEqual((brief['format'], brief['version']), ('computwin.target-programming-brief.v1', 1))
            self.assertEqual(brief['runtime']['state'], 'unknown')
            self.assertTrue(brief['hardware_groups'])
            self.assertEqual(brief['snapshot'], target.describe()['snapshot'])

try:
    import jsonschema
    import referencing
except ImportError:  # contracts/development/v1/requirements.txt
    jsonschema = None


@unittest.skipIf(jsonschema is None, 'install contracts/development/v1/requirements.txt')
class TargetDocumentSchemaTests(unittest.TestCase):
    def test_session_documents_match_contract_schemas(self):
        bundle = ROOT / 'contracts/development/v1'
        base = 'https://computwin.invalid/contracts/development/v1/'
        registry = referencing.Registry().with_resources(
            (base + path.name, referencing.Resource.from_contents(json.loads(path.read_text())))
            for path in bundle.glob('*.schema.json'))

        def check(schema, value):
            validator = jsonschema.Draft202012Validator({'$ref': base + schema}, registry=registry)
            errors = [error.message for error in validator.iter_errors(value)]
            self.assertEqual(errors, [], schema)

        model = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with tempfile.TemporaryDirectory() as directory, \
                TargetSession(model, executable=executable) as target:
            check('target-description.schema.json', target.describe())
            check('target-brief.schema.json', target.brief())
            check('target-export-receipt.schema.json',
                  target.export(['device', 'relation'], Path(directory) / 'export.jsonl'))
            check('target-evidence-receipt.schema.json',
                  target.export_evidence(Path(directory) / 'evidence.json'))


class EvidenceReceiptIdentityTests(unittest.TestCase):
    def test_live_receipt_v1_is_read_and_any_other_identity_is_rejected(self):
        from unittest.mock import Mock
        from computwin_topology.target import TargetError
        identity = 'computwin.target-evidence.v1'
        valid = {'version': 1, 'format': identity,
                 'complete': True, 'snapshot_fingerprint': 'expected'}
        format_message = 'unsupported target evidence receipt format: found {}, accepted {}'
        invalid = [({**valid, 'format': 'computwin.target-evidence.v2'},
                    format_message.format('computwin.target-evidence.v2', identity))]
        invalid += [({**valid, 'version': value}, format_message.format(value, 1))
                    for value in (None, 0, 2, True, '1')]
        invalid += [({**valid, 'snapshot_fingerprint': 'different'},
                     'invalid target evidence receipt or snapshot')]
        target = TargetSession.__new__(TargetSession)
        target._snapshot = {'fingerprint': 'expected'}
        target._call = Mock(return_value={'receipt': valid})
        target._shutdown = Mock()
        self.assertIs(target.export_evidence('/tmp/unused'), valid)
        target._shutdown.assert_not_called()
        for receipt, message in invalid:
            with self.subTest(receipt=receipt):
                target = TargetSession.__new__(TargetSession)
                target._snapshot = {'fingerprint': 'expected'}
                target._call = Mock(return_value={'receipt': receipt})
                target._shutdown = Mock()
                with self.assertRaises(TargetError) as caught:
                    target.export_evidence('/tmp/unused')
                self.assertEqual(str(caught.exception), message)
                target._shutdown.assert_called_once()

class DurableEvidenceIntegrationTests(unittest.TestCase):
    def test_normalized_model_brief_evidence_survives_session_close(self):
        from computwin_topology.target import verify_evidence
        import contextlib
        import sqlite3
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with tempfile.TemporaryDirectory() as directory:
            graph = Path(directory) / 'site.graph'
            subprocess.run([executable, 'build', str(ROOT / 'examples/designs/site-to-die/design.v'),
                            '-o', str(graph)], cwd=ROOT, check=True, capture_output=True)
            with TargetSession(graph / 'model.sqlite', executable=executable) as target:
                brief = target.brief()
                device = next(g for g in brief['hardware_groups'] if g['entity_kind'] == 'device')
                reference = device['example']['source_refs'][0]
                receipt = target.export_evidence(Path(directory) / 'evidence.sqlite')
            self.assertTrue(reference['selector']['collection'].startswith('term.'))
            saved = verify_evidence(receipt, reference, brief['snapshot']['fingerprint'])
            with contextlib.closing(sqlite3.connect(saved.as_uri() + '?mode=ro', uri=True)) as database:
                self.assertEqual(database.execute('PRAGMA quick_check').fetchone(), ('ok',))

    def test_preserves_brief_evidence_after_session_close(self):
        from computwin_topology.target import verify_evidence
        import contextlib
        import sqlite3
        model = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with tempfile.TemporaryDirectory() as directory:
            with TargetSession(model, executable=executable) as target:
                brief = target.brief()
                group = next(group for group in brief['hardware_groups'] if group['entity_kind'] == 'device')
                reference = group['example']['source_refs'][0]
                receipt = target.export_evidence(Path(directory) / 'evidence.sqlite')
            self.assertTrue(reference['selector']['collection'].startswith('term.'))
            saved = verify_evidence(receipt, reference, brief['snapshot']['fingerprint'])
            with contextlib.closing(sqlite3.connect(saved.as_uri() + '?mode=ro', uri=True)) as database:
                self.assertEqual(database.execute('PRAGMA quick_check').fetchone(), ('ok',))


class EvidenceVerificationTests(unittest.TestCase):
    def test_verifies_reference_snapshot_and_file_bytes(self):
        import hashlib
        import tempfile
        from computwin_topology.target import TargetError, verify_evidence
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'evidence.json'
            data = b'{"example":1}\n'; path.write_bytes(data)
            digest = 'sha256:' + hashlib.sha256(data).hexdigest()
            receipt = {'version': 1, 'format': 'computwin.target-evidence.v1', 'complete': True,
                       'path': str(path), 'original_uri': 'file:///transient/evidence.json',
                       'snapshot_fingerprint': 'sha256:' + 'a' * 64, 'bytes': len(data), 'sha256': digest}
            reference = {'uri': receipt['original_uri'], 'sha256': digest,
                         'selector': {'collection': 'materialized.devices', 'index': 0}}
            self.assertEqual(verify_evidence(receipt, reference, 'sha256:' + 'a' * 64), path)
            with self.assertRaises(TargetError) as caught:
                verify_evidence({**receipt, 'format': 'computwin.target-evidence.v2'}, reference, 'sha256:' + 'a' * 64)
            self.assertEqual(str(caught.exception),
                             'unsupported target evidence receipt format: found computwin.target-evidence.v2, '
                             'accepted computwin.target-evidence.v1')
            for value in (0, 2, True):
                with self.subTest(version=value), self.assertRaises(TargetError) as caught:
                    verify_evidence({**receipt, 'version': value}, reference, 'sha256:' + 'a' * 64)
                self.assertEqual(str(caught.exception),
                                 f'unsupported target evidence receipt format: found {value}, accepted 1')
            for changes in ({'complete': False}, {'sha256': 'sha256:not-a-digest'}, {'bytes': True}):
                with self.subTest(changes=changes), self.assertRaises(TargetError):
                    verify_evidence({**receipt, **changes}, reference, 'sha256:' + 'a' * 64)
            with self.assertRaises(TargetError):
                verify_evidence(receipt, reference, 'sha256:' + 'b' * 64)
            with self.assertRaises(TargetError):
                verify_evidence(receipt, {**reference, 'uri': 'file:///other'}, 'sha256:' + 'a' * 64)
            with self.assertRaises(TargetError):
                verify_evidence(receipt, {**reference, 'selector': {'collection': 'materialized.devices', 'index': -1}}, 'sha256:' + 'a' * 64)
            with self.assertRaises(TargetError):
                verify_evidence({**receipt, 'original_uri': None}, {**reference, 'uri': None}, 'sha256:' + 'a' * 64)
            with self.assertRaises(TargetError):
                verify_evidence(receipt, {**reference, 'selector': {'collection': 'materialized.', 'index': 0}}, 'sha256:' + 'a' * 64)
            term = {"collection": "term.devices", "index": "node", "path": "site/rack"}
            self.assertEqual(verify_evidence(receipt, {**reference, "selector": term},
                                             receipt["snapshot_fingerprint"]), path)
            for invalid in [{**term, "index": 0}, {**term, "path": None}, {**term, "collection": "term."}]:
                with self.subTest(selector=invalid), self.assertRaises(TargetError):
                    verify_evidence(receipt, {**reference, "selector": invalid}, receipt["snapshot_fingerprint"])
            path.write_bytes(b'{"example":2}\n')  # Same byte count.
            with self.assertRaises(TargetError):
                verify_evidence(receipt, reference, 'sha256:' + 'a' * 64)


class TypedTargetErrorsTests(unittest.TestCase):
    def test_server_code_and_message_are_preserved(self):
        from computwin_topology.target import TargetError
        model = fixture_model(self, 'scoped-entities')
        executable = os.environ.get('COMPUTWIN_BIN', str(ROOT / 'target/debug/computwin'))
        with TargetSession(model, executable=executable) as target:
            with self.assertRaises(TargetError) as caught:
                target.query('inspect', entity={'kind': 'device', 'path': 'absent'})
            self.assertEqual(caught.exception.code, 'ENTITY_NOT_FOUND')
            self.assertIn('unknown projection entity', str(caught.exception))

    def test_local_exception_constructor_remains_compatible(self):
        from computwin_topology.target import TargetError
        for args in ((), ('local failure',), ('one', 'two')):
            error = TargetError(*args)
            self.assertEqual(str(error), str(RuntimeError(*args)))
            self.assertEqual(error.args, args)
            self.assertIsNone(error.code)

    def test_other_protocol_version_server_is_rejected(self):
        from computwin_topology.target import TargetError
        for version in (0, 2):
            with self.subTest(version=version), tempfile.TemporaryDirectory() as temporary:
                executable = Path(temporary) / 'other-server'
                executable.write_text('#!/usr/bin/env python3\nimport json,time\n'
                    f'print(json.dumps({{"protocol_version":{version},"status":"ready","target":{{"snapshot":{{}}}}}}),flush=True)\n'
                    'time.sleep(30)\n')
                executable.chmod(0o755)
                with self.assertRaises(TargetError) as caught:
                    TargetSession('unused', executable=str(executable), timeout=10)
                self.assertEqual(str(caught.exception),
                                 f'unsupported target protocol format: found {version}, accepted 1')

    def test_error_requires_typed_code_and_message(self):
        import textwrap
        from computwin_topology.target import TargetError
        for failure in ({'message': 'failure'}, {'code': True, 'message': 'failure'},
                        {'code': '', 'message': 'failure'}, {'code': 'ENTITY_NOT_FOUND', 'message': 7}):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as temporary:
                executable = Path(temporary) / 'malformed-server'
                executable.write_text(textwrap.dedent(f'''\
                    #!/usr/bin/env python3
                    import json,sys,time
                    snapshot = {{'fingerprint':'snapshot'}}
                    print(json.dumps({{'protocol_version':1,'status':'ready','target':{{'snapshot':snapshot}}}}),flush=True)
                    request=json.loads(sys.stdin.readline())
                    print(json.dumps({{'protocol_version':1,'id':request['id'],'status':'error','error':{failure!r}}}),flush=True)
                    time.sleep(30)
                '''))
                executable.chmod(0o755)
                target = TargetSession('unused', executable=str(executable), timeout=60)
                try:
                    with self.assertRaisesRegex(TargetError, 'invalid typed target error'):
                        target.describe()
                    self.assertIsNotNone(target.process.poll())
                finally:
                    target._shutdown()


class DescriptionFormatTests(unittest.TestCase):
    def test_description_v1_is_read_and_any_other_identity_is_rejected(self):
        from unittest.mock import Mock
        from computwin_topology.target import TargetError
        identity = 'computwin.target-description.v1'
        valid = {'format': identity, 'version': 1,
                 'query_contract_version': 1, 'snapshot': {'fingerprint': 'expected'},
                 'runtime': {'state': 'unknown'}}
        target = TargetSession.__new__(TargetSession)
        target._call = Mock(return_value=valid)
        target._shutdown = Mock()
        self.assertIs(target.describe(), valid)
        target._call.assert_called_once_with('describe', {})
        target._shutdown.assert_not_called()
        format_message = 'unsupported target description format: found {}, accepted {}'
        contract_message = 'unsupported target description query contract format: found {}, accepted 1'
        invalid = [({}, format_message.format(None, identity)),
                   ({**valid, 'format': 'computwin.target-description.v2'},
                    format_message.format('computwin.target-description.v2', identity))]
        invalid += [({**valid, 'version': value}, format_message.format(value, 1))
                    for value in (None, 0, 2, True, '1')]
        invalid += [({**valid, 'query_contract_version': value}, contract_message.format(value))
                    for value in (None, 0, 2, True, '1')]
        for result, message in invalid:
            with self.subTest(result=result):
                target = TargetSession.__new__(TargetSession)
                target._call = Mock(return_value=result)
                target._shutdown = Mock()
                with self.assertRaises(TargetError) as caught:
                    target.describe()
                self.assertEqual(str(caught.exception), message)
                target._shutdown.assert_called_once()


class BriefFormatTests(unittest.TestCase):
    def test_brief_v1_is_read_and_any_other_identity_is_rejected(self):
        from unittest.mock import Mock
        from computwin_topology.target import TargetError
        identity = 'computwin.target-programming-brief.v1'
        valid = {'format': identity, 'version': 1}
        target = TargetSession.__new__(TargetSession)
        target._call = Mock(return_value=valid)
        self.assertIs(target.brief(), valid)
        invalid = [({'format': 'computwin.target-programming-brief.v2', 'version': 1},
                    'computwin.target-programming-brief.v2', identity)]
        invalid += [({'format': identity, 'version': value}, value, 1) for value in (None, 0, 2, True)]
        for result, found, accepted in invalid:
            target = TargetSession.__new__(TargetSession)
            target._call = Mock(return_value=result)
            target._shutdown = Mock()
            with self.subTest(result=result), self.assertRaises(TargetError) as caught:
                target.brief()
            self.assertEqual(str(caught.exception),
                             f'unsupported target brief format: found {found}, accepted {accepted}')
            target._shutdown.assert_called_once()


class HardeningTests(unittest.TestCase):
    def test_nan_and_infinity_rejected_without_closing_session(self):
        import textwrap
        executable_dir = tempfile.TemporaryDirectory()
        self.addCleanup(executable_dir.cleanup)
        executable = Path(executable_dir.name) / 'fake_cli.py'
        executable.write_text(textwrap.dedent("""\
            #!/usr/bin/env python3
            import json, sys
            print(json.dumps({
                'protocol_version': 1,
                'status': 'ready',
                'snapshot_mode': 'strict',
                'target': {
                    'snapshot': {'session_id': 's1', 'snapshot_id': 'snap1', 'fingerprint': 'sha256:' + 'a' * 64},
                },
            }), flush=True)
            for line in sys.stdin:
                req = json.loads(line)
                op = req['operation']
                if op == 'close':
                    print(json.dumps({'protocol_version': 1, 'id': req['id'], 'status': 'ok', 'result': {}}), flush=True)
                    break
                if op == 'describe':
                    print(json.dumps({
                        'protocol_version': 1,
                        'id': req['id'],
                        'status': 'ok',
                        'result': {
                            'format': 'computwin.target-description.v1',
                            'version': 1,
                            'query_contract_version': 1,
                            'snapshot': {'session_id': 's1', 'snapshot_id': 'snap1', 'fingerprint': 'sha256:' + 'a' * 64},
                            'runtime': {'state': 'unknown'},
                        },
                    }), flush=True)
        """))
        executable.chmod(0o755)
        with TargetSession('unused', executable=str(executable), timeout=10) as target:
            for bad in (float('nan'), float('inf'), float('-inf')):
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    target.query('list', bad=bad)
                self.assertFalse(target._closed)
            desc = target.describe()
            self.assertEqual(desc['format'], 'computwin.target-description.v1')

    def test_missing_or_non_dict_ready_snapshot_raises_target_error(self):
        import textwrap
        executable_dir = tempfile.TemporaryDirectory()
        self.addCleanup(executable_dir.cleanup)
        for bad_target in ({}, {'snapshot': None}, {'snapshot': []}):
            executable = Path(executable_dir.name) / 'bad_ready.py'
            executable.write_text(textwrap.dedent(f"""\
                #!/usr/bin/env python3
                import json
                print(json.dumps({{
                    'protocol_version': 1,
                    'status': 'ready',
                    'snapshot_mode': 'strict',
                    'target': {bad_target!r},
                }}), flush=True)
            """))
            executable.chmod(0o755)
            with self.subTest(bad_target=bad_target), self.assertRaises(TargetError):
                TargetSession('unused', executable=str(executable), timeout=5)

    def test_shutdown_does_not_close_stdout_while_reader_alive(self):
        from unittest.mock import Mock
        target = TargetSession.__new__(TargetSession)
        target._closed = False
        target.process = Mock()
        target.process.poll.return_value = 0
        target.process.stdin = Mock()
        target.process.stdout = Mock()
        target._reader = Mock()
        target._reader.is_alive.return_value = True
        target._shutdown()
        target.process.stdout.close.assert_not_called()
        target._reader.is_alive.return_value = False
        target._shutdown()
        target.process.stdout.close.assert_called_once()

    def test_sqlite_connections_emit_zero_resource_warnings_on_gc(self):
        import gc
        import warnings
        with warnings.catch_warnings(record=True) as caught:
            warnings.simplefilter('always', ResourceWarning)
            suite = unittest.defaultTestLoader.loadTestsFromTestCase(DurableEvidenceIntegrationTests)
            result = unittest.TestResult()
            suite.run(result)
            gc.collect()
        self.assertTrue(result.wasSuccessful(), result.errors + result.failures)
        self.assertEqual([str(w.message) for w in caught], [])


def tearDownModule():
    # Guard: a test run must leave nothing (no `query-index/`) in the source tree fixtures.
    leaked = sorted(ROOT.glob('tests/fixtures/**/query-index'))
    assert not leaked, f'tests wrote into the source tree; open a copy: {leaked}'
