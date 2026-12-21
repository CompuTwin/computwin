import copy
from pathlib import Path
import sys
import tempfile
import unittest

RUNTIME = Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life'
sys.path.insert(0, str(RUNTIME))


class ExecutionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from build_firmware import build_firmware
        cls.temporary = tempfile.TemporaryDirectory()
        cls.images = Path(cls.temporary.name) / 'firmware'
        build_firmware(cls.images)

    @classmethod
    def tearDownClass(cls):
        cls.temporary.cleanup()

    def test_two_complete_chips_uneven_tiles_and_boundaries(self):
        from discovery import discover_capture
        from execution import LifeRun
        from test_discovery import capture_fixture
        model = discover_capture(capture_fixture(2)[0])
        grid = [[int((x * 7 + y * 11) % 17 < 5) for x in range(67)] for y in range(19)]
        run = LifeRun(model, self.images, grid)
        for generation in (1, 2):
            result = run.step()
            self.assertEqual(result['generation'], generation)
            self.assertEqual(result['correctness'], 'exact')
            self.assertEqual(len(result['chips']), 2)
            self.assertTrue(all(len(c['per_core_instructions']) == 128 and min(c['per_core_instructions']) > 0
                                for c in result['chips']))
            self.assertGreater(result['cross_boundary_cells']['rack'], 0)
            self.assertGreater(result['cross_boundary_cells']['chip'], 0)
        self.assertEqual(run.generation, 2)

    def test_cli_provenance_validator_and_staged_profiles(self):
        import json
        import importlib.util
        from unittest.mock import patch
        from discovery import discover_capture
        from test_discovery import capture_fixture
        from check import validate_result, stage_runtime
        spec = importlib.util.spec_from_file_location('life_cli', RUNTIME / 'run.py')
        cli = importlib.util.module_from_spec(spec); spec.loader.exec_module(cli)
        capture = capture_fixture(1)[0]
        inventory = discover_capture(capture)
        grid = [[0] * 16 for _ in range(8)]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root/'capture.json').write_text(json.dumps(capture))
            (root/'grid.json').write_text(json.dumps(grid))
            args = ['run.py','--capture',str(root/'capture.json'),'--grid',str(root/'grid.json'),
                    '--firmware',str(self.images),'--output',str(root/'result.json'),'--generations','1']
            with patch('sys.argv',args): cli.main()
            result = json.loads((root/'result.json').read_text())
            self.assertEqual(result['format'], 'computwin.riscv-life-run.v1')
            self.assertEqual(result['switches'], [])
            self.assertEqual(result['declared_cuts'], [])
            def validate(value):
                return validate_result(value, inventory, capture, result['firmware_sha256'],1,1,grid)
            validate(result)
            for found in ('computwin.riscv-life-run.v2', 'racktwin.riscv-life-run.v1', '', None):
                broken = copy.deepcopy(result); broken['format'] = found
                with self.assertRaisesRegex(
                        ValueError, f'^unsupported run format: found {found}, accepted computwin.riscv-life-run.v1$'):
                    validate(broken)
            broken = copy.deepcopy(result); broken['generations'][0]['cross_boundary_cells']['row'] = 1
            with self.assertRaisesRegex(ValueError,'boundary delivery counts'): validate(broken)
            broken = copy.deepcopy(result); broken['declared_cuts'] = [['fabric']]
            with self.assertRaisesRegex(ValueError,'fault declarations'): validate(broken)
            isolated = stage_runtime(root/'runtime')
            for name in ('execution_profile.json','hall_execution_profile.json','hall_discovery.py'):
                self.assertEqual((isolated/name).read_bytes(), (RUNTIME/name).read_bytes())
            self.assertFalse(list((root/'runtime').rglob('*.v')))
            spec = Path('specifications/riscv/mesh128-contract.json')
            self.assertEqual((root/'runtime'/spec).read_bytes(),
                             (RUNTIME.parents[2]/spec).read_bytes())
            self.assertEqual(list((root/'runtime'/spec.parent).iterdir()), [root/'runtime'/spec])

    def test_one_rv32_backend_version_is_accepted(self):
        import json
        import importlib.util
        from unittest.mock import patch
        from discovery import discover_capture
        from test_discovery import capture_fixture
        from check import validate_result
        spec = importlib.util.spec_from_file_location('life_cli_backend', RUNTIME / 'run.py')
        cli = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cli)
        capture = capture_fixture(1)[0]
        inventory = discover_capture(capture)
        grid = [[0] * 16 for _ in range(8)]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / 'capture.json').write_text(json.dumps(capture))
            (root / 'grid.json').write_text(json.dumps(grid))
            output = root / 'result.json'
            args = ['run.py', '--capture', str(root / 'capture.json'), '--grid', str(root / 'grid.json'),
                    '--firmware', str(self.images), '--output', str(output), '--generations', '1']
            with patch('sys.argv', args):
                cli.main()
            result = json.loads(output.read_text())
        self.assertEqual(result['format'], 'computwin.riscv-life-run.v1')
        self.assertEqual(result['backend_version'], 'computwin-rv32-functional-v1')

        def accept(value):
            return validate_result(value, inventory, capture, result['firmware_sha256'], 1, 1, grid)

        accepted = accept(result)
        self.assertEqual(accepted['independent_oracle'], 'exact')
        for found in ('computwin-rv32-functional-v2', 'racktwin-rv32-functional-v1', '', None):
            rejected = copy.deepcopy(result)
            rejected['backend_version'] = found
            frozen = json.dumps(rejected, separators=(',', ':'))
            with self.assertRaisesRegex(
                    ValueError, f'^unsupported RV32 backend format: found {found}, '
                                'accepted computwin-rv32-functional-v1$'):
                accept(rejected)
            self.assertEqual(json.dumps(rejected, separators=(',', ':')), frozen)

    def test_hall_rows_execute_and_mesh_evidence_is_preserved(self):
        from discovery import discover_capture
        from execution import LifeRun
        from halo_transport import shortest_path
        from test_hall_discovery import hall_fixture
        from check import scalar
        capture = hall_fixture(spines=2)[0]
        inventory = discover_capture(capture)
        grid = [[int((x * 7 + y * 11) % 17 < 5) for x in range(65)] for y in range(33)]
        run = LifeRun(inventory, self.images, grid)
        original_edges = inventory.edges
        expected = grid
        for number in range(1, 4):
            result = run.step()
            expected = scalar(expected)
            self.assertEqual(result['grid'], expected)
            self.assertEqual(result['generation'], number)
            self.assertGreater(result['cross_boundary_cells']['row'], 0)
            self.assertEqual(result['cross_boundary_cells']['hall'], 0)
            self.assertEqual(inventory.edges, original_edges)
            self.assertTrue(all(min(c['per_core_instructions']) > 0 for c in result['chips']))
        # Independent generic BFS over the complete captured graph agrees on
        # every used route; pruning CPU branches changes no selected route.
        full = {}
        for edge in inventory.edges:
            full.setdefault(edge.a,set()).add(edge.b)
            full.setdefault(edge.b,set()).add(edge.a)
        for route in result['routes']:
            self.assertEqual(route, shortest_path(full, route[0], route[-1]))
            owners = list(dict.fromkeys(p[1] for p in route if p[1] in run.route_planner.tiers))
            if len(owners) > 1:
                self.assertEqual([run.route_planner.tiers[o] for o in owners], ['leaf','spine','leaf'])
        cross = next(route for route in result['routes']
                     if len({p[1] for p in route if p[1] in run.route_planner.tiers}) == 3)
        cut = next((a, b) for a, b in zip(cross, cross[1:])
                   if run.route_planner.tiers.get(a[1]) == 'leaf'
                   and run.route_planner.tiers.get(b[1]) == 'spine')
        def endpoint(ref): return ('fabric',ref['device_path'],'ports',ref['path'])
        broken = copy.deepcopy(capture)
        cable = next(r for r in broken['connections'] if r['kind'] == 'fabric_link'
                     and {endpoint(r['from']),endpoint(r['to'])} == set(cut))
        broken['connections'] = [r for r in broken['connections']
                                 if not (r.get('id') == cable['id']
                                         and r['kind'] in ('fabric_link','physical_cable'))]
        recaptured = discover_capture(broken, declared_cuts=[cut])
        fresh = LifeRun(recaptured, self.images, grid)
        cut_result = fresh.step()
        self.assertEqual(cut_result['grid'], scalar(grid))
        rerouted = fresh.route_planner(cross[0], cross[-1])
        baseline_spine = next(p[1] for p in cross if run.route_planner.tiers.get(p[1]) == 'spine')
        alternate_spine = next(p[1] for p in rerouted if fresh.route_planner.tiers.get(p[1]) == 'spine')
        self.assertNotEqual(baseline_spine, alternate_spine)
        self.assertTrue(all(frozenset((a,b)) != frozenset(cut) for a,b in zip(rerouted,rerouted[1:])))

    def test_deterministic_replay_and_budget_failure_preserve_last_commit(self):
        from discovery import discover_capture
        from execution import LifeRun
        from test_discovery import capture_fixture
        model = discover_capture(capture_fixture(1)[0])
        grid = [[int((x + y) % 3 == 0) for x in range(16)] for y in range(8)]
        first = LifeRun(model, self.images, grid)
        second = LifeRun(model, self.images, grid)
        self.assertEqual(first.step(), second.step())
        committed = copy.deepcopy(first.grid)
        with self.assertRaisesRegex(ValueError, 'did not complete'):
            first.step(instruction_budget=1)
        self.assertEqual(first.generation, 1)
        self.assertEqual(first.grid, committed)
        with self.assertRaisesRegex(ValueError, 'run failed'):
            first.step()

    def test_delivery_faults_prevent_execution_and_poison_run(self):
        from discovery import discover_capture
        from execution import LifeRun
        from test_discovery import capture_fixture
        model = discover_capture(capture_fixture(1)[0])
        for fault in ('drop', 'duplicate', 'stale'):
            with self.subTest(fault=fault):
                run = LifeRun(model, self.images, [[0] * 16 for _ in range(8)])
                before = copy.deepcopy(run.grid)
                def corrupt(messages):
                    messages = list(messages)
                    if fault == 'drop': return messages[1:]
                    if fault == 'duplicate': return messages + messages[:1]
                    message = list(messages[0]); message[0] -= 1
                    return [tuple(message)] + messages[1:]
                with self.assertRaises(ValueError):
                    run.step(delivery_transform=corrupt)
                self.assertEqual(run.grid, before)
                self.assertEqual(run.generation, 0)
                self.assertTrue(all(core.instructions == 0 for chip in run.chips for core in chip.cores))
                with self.assertRaises(ValueError): run.step()


if __name__ == '__main__': unittest.main()
