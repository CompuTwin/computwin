"""Independent qualifier guards; synthetic inputs here never qualify execution."""
import copy
import json
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
RUNTIME = ROOT / 'examples/workloads/riscv-life'
sys.path.insert(0, str(RUNTIME))
sys.path.insert(0, str(ROOT / 'python/computwin_topology/src'))


class HallQualificationTests(unittest.TestCase):
    def test_capture_receipts_require_one_format_and_the_snapshot(self):
        from check_hall import validate_capture_receipts
        from computwin_topology.target import QUERY_CONTRACT_VERSION
        fingerprint = 'sha256:' + 'a' * 64
        capture = {'snapshot': {'fingerprint': fingerprint}, 'capture_receipts': [
            {'kinds': [kind], 'format': 'computwin.target-export-jsonl.v1',
             'version': 1, 'query_contract_version': QUERY_CONTRACT_VERSION,
             'snapshot_fingerprint': fingerprint}
            for kind in ('device', 'internal_component', 'relation')]}
        validate_capture_receipts(capture)
        for found in ('computwin.target-export-jsonl.v2', 'racktwin.target-export-jsonl.v1', '', None):
            invalid = copy.deepcopy(capture)
            invalid['capture_receipts'][0]['format'] = found
            with self.subTest(format=found), self.assertRaisesRegex(
                    ValueError, f'^unsupported target export format: found {found} version 1, '
                                'accepted computwin.target-export-jsonl.v1 version 1$'):
                validate_capture_receipts(invalid)
        for found in (None, 0, 2, 3, True, '1'):
            invalid = copy.deepcopy(capture)
            invalid['capture_receipts'][0]['version'] = found
            with self.subTest(version=found), self.assertRaisesRegex(
                    ValueError, f'^unsupported target export format: found computwin.target-export-jsonl.v1 '
                                f'version {found}, accepted computwin.target-export-jsonl.v1 version 1$'):
                validate_capture_receipts(invalid)
        for changes in (
                {'query_contract_version': QUERY_CONTRACT_VERSION - 1},
                {'query_contract_version': True},
                {'query_contract_version': str(QUERY_CONTRACT_VERSION)},
                {'query_contract_version': None},
                {'snapshot_fingerprint': 'different'}):
            with self.subTest(changes=changes):
                invalid = copy.deepcopy(capture)
                invalid['capture_receipts'][0].update(changes)
                with self.assertRaises(ValueError):
                    validate_capture_receipts(invalid)

    def test_tmp_alias_build_preserves_exclusive_ownership(self):
        from build_hall_models import build
        from types import SimpleNamespace
        from unittest.mock import patch
        with tempfile.TemporaryDirectory(dir='/tmp') as alias_root, tempfile.TemporaryDirectory() as backing:
            alias = Path(alias_root) / 'scratch'; alias.symlink_to(backing, target_is_directory=True)
            sentinel = Path(backing) / 'caller-owned'; sentinel.write_text('preserve')
            output = alias / 'new-models'
            args = SimpleNamespace(output=output, cli=Path(sys.executable), rss_gib=32, artifact_gib=20, timeout=10)
            def fake_invoke(argv, *unused):
                if argv[1] == 'build':
                    target = Path(argv[-1]); (target / 'trust').mkdir(parents=True)
                    name = 'model.sqlite'
                    seal = 'model.sqlite.json'
                    (target / name).write_text(target.name)
                    (target / 'trust' / seal).write_text('trust ' + target.name)
            with patch('build_hall_models.invoke', side_effect=fake_invoke):
                build(args)
                with self.assertRaises(FileExistsError): build(args)
            proof = json.loads((output / 'source-hidden-proof.json').read_text())
            self.assertEqual(proof['format'], 'computwin.riscv-hall-source-hidden.v1')
            self.assertTrue(proof['root_absent'])
            self.assertTrue(all(proof['input_paths_absent'].values()))
            self.assertEqual([Path(entry['path']).name for entry in proof['models']],
                             ['model.sqlite', 'model.sqlite', 'model.sqlite'])
            from check import sha
            for entry in proof['models']:
                model = Path(entry['path'])
                seal = 'model.sqlite.json' if model.name == 'model.sqlite' else model.name
                self.assertEqual(entry['sha256'], 'sha256:' + sha(model))
                self.assertEqual(entry['trust_sha256'], sha(model.parent / 'trust' / seal))
            self.assertEqual(sentinel.read_text(), 'preserve')
            self.assertFalse((output / 'owned-authoring').exists())

    def test_qualification_pins_cli_sdk_capture_and_detects_mutation(self):
        import check_hall
        from check import pin_artifacts, verify_artifacts
        from types import SimpleNamespace
        from unittest.mock import patch
        class PinsCollected(Exception): pass
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary); runtime = root / 'runtime'; runtime.mkdir()
            for name in ('cli_capture.py', 'check.py', 'profile.json', 'life.c'):
                (runtime / name).write_text('original')
            sdk = root/'python/computwin_topology/src/computwin_topology'; sdk.mkdir(parents=True)
            (sdk/'target.py').write_text('sdk original')
            cli = root/'computwin'; cli.write_text('binary original')
            proof = root/'proof.json'
            proof.write_text(json.dumps({'format': 'computwin.riscv-hall-source-hidden.v1'}))
            for name in ('full', 'changed', 'cut'):
                model_dir = root / name
                (model_dir / 'trust').mkdir(parents=True)
                (model_dir / 'model.sqlite').write_text(name)
                (model_dir / 'trust/model.sqlite.json').write_text('trust ' + name)
            args = SimpleNamespace(output=root/'output', source_hidden_proof=proof,
                full_model=root/'full', changed_model=root/'changed', cut_model=root/'cut',
                computwin=cli, firmware=root/'firmware')
            pins = {}
            def collect(sources):
                for name in ('cli_capture.py', 'python_sdk/computwin_topology/target.py', 'computwin',
                             'python_executable', 'control_source/life.c'):
                    self.assertIn(name, sources)
                for name in ('full', 'changed', 'cut'):
                    self.assertEqual(sources[name + '_model'], (root / name / 'model.sqlite').resolve())
                    self.assertEqual(sources[name + '_trust'], (root / name / 'trust/model.sqlite.json').resolve())
                selected = {name: sources[name] for name in
                            ('cli_capture.py', 'python_sdk/computwin_topology/target.py', 'computwin')}
                pins.update(pin_artifacts(selected))
                raise PinsCollected()
            with patch.object(check_hall, 'HERE', runtime), patch.object(check_hall, 'ROOT', root), patch.object(check_hall, 'verify_hidden'), patch.object(check_hall, 'control_execution_inputs', return_value=({'python_executable':Path(sys.executable), 'control_source/life.c':runtime/'life.c'}, {})), patch.object(check_hall.check, 'pin_artifacts', side_effect=collect):
                with self.assertRaises(PinsCollected): check_hall.qualify(args)
            verify_artifacts(pins)
            for path in (runtime/'cli_capture.py', sdk/'target.py', cli):
                original = path.read_bytes(); path.write_bytes(original+b'mutated')
                with self.assertRaisesRegex(ValueError, 'changed during qualification'):
                    verify_artifacts(pins)
                path.write_bytes(original)
            verify_artifacts(pins)

    def test_python_and_negative_control_inputs_are_pinned_and_forced(self):
        import check_hall
        from check import pin_artifacts, verify_artifacts
        from unittest.mock import patch
        import os
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary); (root/'firmware').mkdir()
            for name in ('life.c', 'start.S', 'link.ld'):
                (root/'firmware'/name).write_text('source')
            python = root/'python'; python.write_text('python')
            tool_env = {}
            for suffix in ('CLANG', 'LD', 'OBJCOPY'):
                tool = root/suffix; tool.write_text('tool'); tool.chmod(0o755)
                tool_env['COMPUTWIN_RISCV_'+suffix] = str(tool)
            linker = root/'ld.lld'; linker.symlink_to(root/'LD')
            tool_env['COMPUTWIN_RISCV_LD'] = str(linker)
            with patch.object(check_hall, 'HERE', root), patch.object(sys, 'executable', str(python)), patch.dict(os.environ, tool_env):
                sources, forced = check_hall.control_execution_inputs()
            self.assertEqual(sources['python_executable'], python.resolve())
            self.assertEqual(forced, {key:str(Path(path).parent.resolve()/Path(path).name) for key,path in tool_env.items()})
            expected = {'python_executable', 'control_source/life.c', 'control_source/start.S',
                        'control_source/link.ld', *('toolchain/'+key for key in tool_env)}
            self.assertEqual(set(sources), expected)
            pins = pin_artifacts(sources)
            for name, path in sources.items():
                original = path.read_bytes(); path.write_bytes(original+b'mutated')
                with self.assertRaisesRegex(ValueError, 'changed during qualification'):
                    verify_artifacts(pins)
                path.write_bytes(original)
            verify_artifacts(pins)

    def test_source_hidden_requires_exact_models_and_absent_inputs(self):
        from check_hall import verify_hidden
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            models = []
            for i in range(3):
                path = root / f'model{i}.json'; path.write_text(str(i)); models.append(path)
            from check import sha
            absent = root / 'gone'
            proof = {'format': 'computwin.riscv-hall-source-hidden.v1',
                     'root_absent': True, 'owned_authoring_root': str(absent),
                     'input_paths_absent': {str(absent / str(i)): True for i in range(9)},
                     'models': [{'sha256':'sha256:'+sha(p)} for p in models]}
            verify_hidden(proof, models)
            for found in ('computwin.riscv-hall-source-hidden.v2', 'racktwin.riscv-hall-source-hidden.v1', '', None):
                invalid = dict(proof, format=found)
                with self.subTest(format=found), self.assertRaisesRegex(
                        ValueError, f'^unsupported source-hidden proof format: found {found}, '
                                    'accepted computwin.riscv-hall-source-hidden.v1$'):
                    verify_hidden(invalid, models)
            models[0].write_text('changed')
            with self.assertRaisesRegex(ValueError, 'model bytes'): verify_hidden(proof, models)
            models[0].write_text('0'); absent.mkdir()
            with self.assertRaisesRegex(ValueError, 'still present'): verify_hidden(proof, models)

    def test_small_qualification_rejects_another_source_hidden_format_before_capture(self):
        from check import qualify
        from types import SimpleNamespace
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            proof = root / 'proof.json'
            proof.write_text(json.dumps({'format': 'computwin.riscv-hall-source-hidden.v2'}))
            args = SimpleNamespace(computwin=Path(sys.executable),
                                   output=root / 'result', source_hidden_proof=proof)
            with self.assertRaisesRegex(ValueError, 'source-hidden proof format'):
                qualify(args)

    def test_cut_requires_exact_one_physical_logical_pair(self):
        from check_hall import derive_cut
        def ref(owner, port): return {'device_path': owner, 'path': port}
        a, b = ref('opaque-leaf','network32'), ref('opaque-spine','network0')
        logical = {'kind':'fabric_link','id':'c','from':a,'to':b}
        physical = {'kind':'physical_cable','id':'c','connector_a':{'port':a},'connector_b':{'port':b}}
        before = {'connections':[logical,physical], 'source':{'sha256':'before'}}
        after = {'connections':[], 'source':{'sha256':'after'}}
        self.assertEqual(derive_cut(before,after), [[('fabric','opaque-leaf','ports','network32'),('fabric','opaque-spine','ports','network0')]])
        bad = copy.deepcopy(after); bad['connections']=[physical]
        with self.assertRaisesRegex(ValueError,'one physical and logical'): derive_cut(before,bad)
        renamed=copy.deepcopy(before); renamed['source']['sha256']='different'
        for row in renamed['connections']: row['id']='renamed'
        # A rename alone is valid wiring but cannot stand in for a cut.
        with self.assertRaisesRegex(ValueError,'one physical and logical'): derive_cut(before,renamed)
        bad = copy.deepcopy(after); bad['connections']=[dict(logical,id='new',medium='changed')]
        with self.assertRaisesRegex(ValueError,'added or changed'): derive_cut(before,bad)

    def test_identical_cable_enumerations_are_accepted_but_conflicts_rejected(self):
        from check_hall import derive_cut, _cable_rows, summarize_baseline
        a = {'device_path': 'leaf', 'path': 'leaf/network32'}
        b = {'device_path': 'spine', 'path': 'spine/network0'}
        logical = {'kind': 'fabric_link', 'id': 'c', 'from': a, 'to': b}
        physical = {'kind': 'physical_cable', 'id': 'c',
                    'connector_a': {'port': a}, 'connector_b': {'port': b}}
        # Device-local connection queries enumerate the same full row twice.
        before = {'source': {'sha256': 'before'},
                  'connections': [logical, physical, copy.deepcopy(logical), copy.deepcopy(physical)]}
        original = copy.deepcopy(before)
        after = {'source': {'sha256': 'after'}, 'connections': []}
        expected = [[('fabric', 'leaf', 'ports', 'leaf/network32'),
                     ('fabric', 'spine', 'ports', 'spine/network0')]]
        self.assertEqual(derive_cut(before, after), expected)
        self.assertEqual(derive_cut(summarize_baseline(before), after), expected)
        self.assertEqual(len(_cable_rows(before)), 2)
        self.assertEqual(before, original)
        for index in (2, 3):
            contradictory = copy.deepcopy(before)
            contradictory['connections'][index]['medium'] = 'contradictory'
            with self.assertRaisesRegex(ValueError, 'contradictory.*cable'):
                _cable_rows(contradictory)

    def test_cut_accounts_for_only_the_removed_endpoint_relation_counts(self):
        from check_hall import derive_cut, summarize_baseline
        a = {'device_path': 'leaf', 'path': 'leaf/network32'}
        b = {'device_path': 'spine', 'path': 'spine/network0'}
        logical = {'kind': 'fabric_link', 'id': 'c', 'from': a, 'to': b}
        physical = {'kind': 'physical_cable', 'id': 'c',
                    'connector_a': {'port': a}, 'connector_b': {'port': b}}
        details = [{'entity': {'kind': 'device', 'path': owner},
                    'related_counts': {'relations': count},
                    'properties': {'specification_id': {'state': 'known', 'value': spec}}}
                   for owner, count, spec in [('leaf', 36, 'leaf-v1'), ('spine', 16, 'spine-v1'),
                                               ('other', 4, 'other-v1')]]
        before = {'source': {'sha256': 'before'}, 'connections': [logical, physical], 'details': details}
        after = copy.deepcopy(before); after['source']['sha256'] = 'after'; after['connections'] = []
        after['details'][0]['related_counts']['relations'] -= 2
        after['details'][1]['related_counts']['relations'] -= 2
        expected = [[('fabric', 'leaf', 'ports', 'leaf/network32'),
                     ('fabric', 'spine', 'ports', 'spine/network0')]]
        self.assertEqual(derive_cut(summarize_baseline(before), after), expected)
        for index, field in ((0, 'specification'), (0, 'count'), (2, 'count')):
            broken = copy.deepcopy(after)
            if field == 'specification':
                broken['details'][index]['properties']['specification_id']['value'] = 'wrong'
            else:
                broken['details'][index]['related_counts']['relations'] -= 1
            with self.subTest(index=index, field=field), self.assertRaises(ValueError):
                derive_cut(summarize_baseline(before), broken)

    def test_cut_accepts_consistent_cable_identity_renames_only(self):
        from check_hall import derive_cut
        def pair(cable, leaf_port, spine_port):
            a = {'device_path': 'leaf', 'path': leaf_port}
            b = {'device_path': 'spine', 'path': spine_port}
            return [{'kind': 'fabric_link', 'id': cable, 'from': a, 'to': b,
                     'segment_cable_ids': [cable]},
                    {'kind': 'physical_cable', 'id': cable,
                     'connector_a': {'id': cable + '/a', 'port': a},
                     'connector_b': {'id': cable + '/b', 'port': b}}]
        before = {'source': {'sha256': 'before'},
                  'connections': pair('removed', 'p0', 'q0') + pair('survivor', 'p1', 'q1')}
        after = {'source': {'sha256': 'after'}, 'connections': pair('renamed', 'p1', 'q1')}
        self.assertEqual(derive_cut(before, after), [[('fabric','leaf','ports','p0'),
                                                    ('fabric','spine','ports','q0')]])
        for corrupt in ('segment', 'connector', 'port'):
            broken = copy.deepcopy(after)
            if corrupt == 'segment': broken['connections'][0]['segment_cable_ids'] = ['foreign']
            if corrupt == 'connector': broken['connections'][1]['connector_a']['id'] = 'foreign/a'
            if corrupt == 'port': broken['connections'][1]['connector_a']['port']['path'] = 'foreign'
            with self.subTest(corrupt=corrupt), self.assertRaises(ValueError):
                derive_cut(before, broken)

    def test_independent_route_oracle_rejects_bad_edges_tiers_and_missing_pairs(self):
        from check_hall import validate_hall_routes
        from discovery import discover_capture
        from test_hall_discovery import hall_fixture
        from placement import plan
        from halo_transport import RoutePlanner
        capture = hall_fixture(spines=2)[0]; inventory = discover_capture(capture)
        tiles = plan(inventory,65,33)
        graph = {}
        for e in inventory.edges:
            graph.setdefault(e.a,set()).add(e.b); graph.setdefault(e.b,set()).add(e.a)
        planner = RoutePlanner(graph,inventory.switches)
        # Derive required pairs independently from rectangular tile ownership.
        from check_hall import halo_requirements
        pairs, count = halo_requirements(inventory,tiles,65,33)
        routes = [planner(a,b) for a,b in pairs]
        record = {'routes':routes,'cross_boundary_cells':{'row':count}}
        used = validate_hall_routes(record,inventory,tiles,65,33)
        self.assertTrue(used)
        from dataclasses import replace
        wrong=replace(inventory,switches=tuple(replace(s,tier='leaf') if s.tier=='spine' else s for s in inventory.switches))
        with self.assertRaisesRegex(ValueError,'tier sequence'): validate_hall_routes(record,wrong,tiles,65,33)
        bad = copy.deepcopy(record); bad['routes']=routes[1:]
        with self.assertRaisesRegex(ValueError,'required halo endpoint pairs'): validate_hall_routes(bad,inventory,tiles,65,33)
        bad = copy.deepcopy(record); bad['cross_boundary_cells']['row']+=1
        with self.assertRaisesRegex(ValueError,'row-crossing halo'): validate_hall_routes(bad,inventory,tiles,65,33)
        bad = copy.deepcopy(record); bad['routes'][0]=(routes[0][0],('fabric','foreign','ports','network0'),routes[0][-1])
        with self.assertRaisesRegex(ValueError,'absent edge'): validate_hall_routes(bad,inventory,tiles,65,33)

    def test_cut_authoring_anchor_is_unique(self):
        from build_hall_models import cut_source
        source = (RUNTIME.parents[2]/'libraries/topologies/riscv_hall.v').read_text()
        cut = cut_source(source)
        self.assertIn('if(!(r==0&&l==0&&s==0)) begin:qualified_cut',cut)
        with self.assertRaisesRegex(ValueError,'unique'): cut_source(source+source)

    def test_owned_copy_has_nine_exact_inputs_and_explicit_cut(self):
        from build_hall_models import copy_inputs
        from check import sha
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary)
            normal, inputs=copy_inputs(root/'full',(4,2,2,2,2,2))
            changed,_=copy_inputs(root/'changed',(3,2,2,2,2,2))
            cut,_=copy_inputs(root/'cut',(4,2,2,2,2,2),True)
            self.assertEqual(len(inputs),9)
            self.assertEqual(json.loads(changed.with_suffix('.json').read_text())['parameters']['ROWS'],3)
            self.assertEqual(json.loads(normal.with_suffix('.json').read_text())['parameters']['ROWS'],4)
            self.assertNotEqual(sha(root/'full/libraries/topologies/riscv_hall.v'),sha(root/'cut/libraries/topologies/riscv_hall.v'))

    def test_budget_records_samples_and_rejects_excess_and_symlinks(self):
        from check_hall import Budget, artifact_bytes
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary); (root/'data').write_bytes(b'12345')
            budget=Budget(root,rss_bytes=100,bytes_limit=10)
            with patch('check_hall.process_tree_rss',return_value=90): budget.sample()
            self.assertEqual(budget.receipt()['max_sampled_artifact_bytes'],5)
            with patch('check_hall.process_tree_rss',return_value=101):
                with self.assertRaisesRegex(ValueError,'resource bound exceeded'): budget.sample()
            artifact_budget=Budget(root,rss_bytes=100,bytes_limit=4)
            with patch('check_hall.process_tree_rss',return_value=90):
                with self.assertRaisesRegex(ValueError,'resource bound exceeded'): artifact_budget.sample()
            (root/'link').symlink_to(root/'data')
            with self.assertRaisesRegex(ValueError,'symlink'): artifact_bytes(root)

    def test_default_budget_reports_without_limiting_artifact_or_memory_size(self):
        from check_hall import Budget
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as temporary:
            budget=Budget(Path(temporary))
            with patch('check_hall.process_tree_rss',return_value=100*1024**3), \
                 patch('check_hall.artifact_bytes',return_value=200*1024**3):
                budget.sample()
            receipt=budget.receipt()
            self.assertEqual(receipt['max_sampled_rss_bytes'],100*1024**3)
            self.assertEqual(receipt['max_sampled_artifact_bytes'],200*1024**3)
            self.assertIsNone(receipt['rss_bound_bytes'])
            self.assertIsNone(receipt['artifact_bound_bytes'])

    def test_hall_commands_have_no_implicit_resource_bounds(self):
        import build_hall_models, check_hall
        from unittest.mock import patch
        builder=['build_hall_models.py','--cli','cli','--output','out']
        qualifier=['check_hall.py']
        for option in ('full-model','changed-model','cut-model','source-hidden-proof','firmware','computwin','output'):
            qualifier += ['--'+option,option]
        for module,argv,entry in [(build_hall_models,builder,'build'),(check_hall,qualifier,'qualify')]:
            with self.subTest(module=module.__name__), patch.object(sys,'argv',argv), patch.object(module,entry) as run:
                module.main()
                args=run.call_args.args[0]
                self.assertIsNone(args.timeout)
                self.assertIsNone(args.rss_gib)
                self.assertIsNone(args.artifact_gib)
            with self.subTest(module=module.__name__,bounds='explicit'), patch.object(sys,'argv',argv+['--timeout','3','--rss-gib','4','--artifact-gib','5']), patch.object(module,entry) as run:
                module.main()
                args=run.call_args.args[0]
                self.assertEqual((args.timeout,args.rss_gib,args.artifact_gib),(3,4,5))
            with self.subTest(module=module.__name__,bounds='invalid'), patch.object(sys,'argv',argv+['--rss-gib','nan']), patch.object(module,entry) as run:
                with self.assertRaisesRegex(ValueError,'positive and finite'): module.main()
                run.assert_not_called()

    def test_firmware_tool_invocation_has_no_implicit_timeout(self):
        import build_firmware
        from unittest.mock import patch
        with patch('build_firmware.subprocess.run') as run:
            build_firmware._run(['compiler','--version'])
            self.assertIsNone(run.call_args.kwargs.get('timeout'))
            self.assertTrue(run.call_args.kwargs['check'])

    def test_invocation_timeout_reaps_owned_process_group_and_records_incomplete(self):
        from check_hall import Budget, invoke
        import os
        import time
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary); receipts=[]; budget=Budget(root)
            script="import subprocess,sys,time; p=subprocess.Popen([sys.executable,'-c','import time; time.sleep(30)']); print(p.pid,flush=True); time.sleep(30)"
            with self.assertRaisesRegex(ValueError,'timeout'):
                invoke([sys.executable,'-c',script],root/'log',dict(os.environ),receipts,budget,{},.2)
            self.assertTrue(receipts[0]['timed_out'])
            child=int((root/'log').read_text().strip())
            # A killed descendant may briefly remain a zombie until init reaps it;
            # it cannot still execute after group cleanup.
            import subprocess
            state=subprocess.run(['ps','-o','stat=','-p',str(child)],capture_output=True,text=True).stdout.strip()
            self.assertTrue(not state or state.startswith('Z'),state)

if __name__ == '__main__': unittest.main()
