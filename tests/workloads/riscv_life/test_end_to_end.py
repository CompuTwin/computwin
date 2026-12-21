"""Bounded checker regressions. Real MCP qualification is an explicit command."""
import copy
import importlib.util
from pathlib import Path
import tempfile
import os
import signal
import subprocess
import sys
import time
import unittest

PATH = Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life/check.py'


class QualificationGuardTests(unittest.TestCase):
    def checker(self):
        self.assertTrue(PATH.is_file(), 'mandatory real-MCP qualification entrypoint missing')
        spec = importlib.util.spec_from_file_location('riscv_qualification', PATH)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    def test_exact_scalar_rejects_self_reported_success_and_wrong_shape(self):
        check = self.checker()
        before = [[0, 1, 0], [0, 1, 0], [0, 1, 0]]
        after = check.scalar(before)
        self.assertEqual(after, [[1, 1, 1]] * 3)
        check.require_grid(after, after)
        for wrong in ([[0] * 3] * 3, after[:-1], [[True] * 3] * 3):
            with self.assertRaises(ValueError):
                check.require_grid(wrong, after)

    def test_every_core_must_have_completed_real_instruction_work(self):
        check = self.checker()
        record = {'reason': 'complete', 'statuses': [0x80000000] * 128,
                  'per_core_instructions': [10] * 128, 'instructions': 1280,
                  'traps': [None] * 128}
        check.require_execution(record)
        for field, value in [('statuses', [0x80000000] * 127),
                             ('per_core_instructions', [0] + [10] * 127),
                             ('reason', 'budget'), ('instructions', 1),
                             ('traps', ['trap'] + [None] * 127)]:
            broken = copy.deepcopy(record)
            broken[field] = value
            with self.assertRaises(ValueError):
                check.require_execution(broken)

    def test_initial_grid_must_equal_requested_input(self):
        check = self.checker()
        requested = [[0, 1], [1, 0]]
        self.assertTrue(hasattr(check, 'require_initial_grid'))
        self.assertEqual(check.require_initial_grid({'initial_grid': requested}, requested), requested)
        with self.assertRaises(ValueError):
            check.require_initial_grid({'initial_grid': [[0, 0], [0, 0]]}, requested)

    def test_artifact_identity_is_pinned_before_execution(self):
        check = self.checker()
        self.assertTrue(hasattr(check, 'pin_artifacts'))
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'tool'
            path.write_bytes(b'original executable')
            pins = check.pin_artifacts({'server': path})
            check.verify_artifacts(pins)
            path.write_bytes(b'replaced executable')
            with self.assertRaisesRegex(ValueError, 'server changed during qualification'):
                check.verify_artifacts(pins)

    def test_capture_needs_successful_real_client_lifecycle(self):
        check = self.checker()
        with self.assertRaises(ValueError):
            check.require_calls({'calls': []})
        calls = [{'tool': tool, 'status': 'ok'} for tool in check.REQUIRED_CALLS]
        check.require_calls({'calls': calls})
        for change in ('missing', 'failed'):
            broken = copy.deepcopy(calls)
            if change == 'missing': broken.pop()
            else: broken[0]['status'] = 'error'
            with self.assertRaises(ValueError):
                check.require_calls({'calls': broken})

    def test_source_hidden_staging_requires_integrity_sidecar(self):
        check = self.checker()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / 'source' / 'model.sqlite'
            source.parent.mkdir()
            source.write_bytes(b'sealed term rows')
            with self.assertRaises(ValueError):
                check.stage_model(source, root / 'missing')
            (source.parent / 'trust').mkdir()
            (source.parent / 'trust/model.sqlite.json').write_text('{}')
            (source.parent / 'design.v').write_text('must not be copied')
            staged = check.stage_model(source, root / 'hidden')
            self.assertEqual(staged.read_bytes(), b'sealed term rows')
            self.assertEqual(sorted(str(p.relative_to(staged.parent)) for p in staged.parent.rglob('*') if p.is_file()),
                             ['model.sqlite', 'trust/model.sqlite.json'])

    def test_source_hidden_staging_preserves_native_model_and_seal(self):
        check = self.checker()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / 'source.graph'
            (source / 'trust').mkdir(parents=True)
            (source / 'model.sqlite').write_bytes(b'sealed term rows')
            with self.assertRaisesRegex(ValueError, 'sealed model and trust sidecar'):
                check.stage_model(source / 'model.sqlite', root / 'missing')
            term_seal = b'the authentic term companion'
            (source / 'trust/model.sqlite.json').write_bytes(term_seal)
            (source / 'design.v').write_text('must not be copied')
            staged = check.stage_model(source, root / 'hidden')
            self.assertEqual(staged.name, 'model.sqlite')
            self.assertEqual(staged.read_bytes(), b'sealed term rows')
            self.assertEqual((staged.parent / 'trust/model.sqlite.json').read_bytes(), term_seal)
            self.assertEqual(sorted(str(p.relative_to(staged.parent)) for p in staged.parent.rglob('*') if p.is_file()),
                             ['model.sqlite', 'trust/model.sqlite.json'])
            (source / 'model.sqlite').unlink()
            with self.assertRaisesRegex(ValueError, 'sealed model and trust sidecar'):
                check.stage_model(source, root / 'incomplete')

    def test_runtime_staging_retains_execution_profile(self):
        check = self.checker()
        self.assertTrue(hasattr(check, 'stage_runtime'))
        with tempfile.TemporaryDirectory() as directory:
            isolated = check.stage_runtime(Path(directory) / 'runtime')
            self.assertTrue((isolated / 'execution_profile.json').is_file())
            self.assertEqual((isolated / 'execution_profile.json').read_bytes(),
                             (PATH.parent / 'execution_profile.json').read_bytes())
            self.assertTrue((isolated / 'run.py').is_file())
            self.assertFalse((isolated / 'firmware').exists())

    def test_timeout_terminates_child_process_group(self):
        check = self.checker()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            pidfile = root / 'child.pid'
            child = "import time; time.sleep(60)"
            parent = ("import subprocess,sys,time; from pathlib import Path; "
                      f"p=subprocess.Popen([sys.executable, '-c', {child!r}]); "
                      f"Path({str(pidfile)!r}).write_text(str(p.pid)); time.sleep(60)")
            receipts = []
            try:
                with self.assertRaises(subprocess.TimeoutExpired):
                    check.invoke([sys.executable, '-c', parent], root / 'timeout.log',
                                 os.environ.copy(), receipts, timeout=.5)
                self.assertTrue(pidfile.is_file(), 'child must start before timeout')
                pid = int(pidfile.read_text())
                for _ in range(50):
                    status = subprocess.run(['ps', '-o', 'stat=', '-p', str(pid)],
                                            capture_output=True, text=True).stdout.strip()
                    if not status or status.startswith('Z'):
                        break
                    time.sleep(.02)
                self.assertTrue(not status or status.startswith('Z'), 'grandchild survived timeout')
                self.assertEqual(len(receipts), 1)
                self.assertTrue(receipts[0]['timed_out'])
            finally:
                if pidfile.exists():
                    try: os.kill(int(pidfile.read_text()), signal.SIGKILL)
                    except ProcessLookupError: pass

    def test_capture_scratch_is_owned_and_removed_after_failure(self):
        check = self.checker()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            owned = []
            def fail(command, *_args, **_kwargs):
                self.assertEqual(command[-2], '--scratch-root')
                path = Path(command[-1])
                self.assertFalse(path.exists())
                self.assertEqual(path.parent.parent, root)
                path.mkdir()
                (path / 'worker-residue').write_text('owned')
                owned.append(path.parent)
                raise subprocess.TimeoutExpired(command, .1)
            check.invoke = fail
            with self.assertRaises(subprocess.TimeoutExpired):
                check.invoke_capture(['node', 'capture.mjs'], root / 'capture.log', {}, [])
            self.assertEqual(len(owned), 1)
            self.assertFalse(owned[0].exists())


class TransportEvidenceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import json
        from dataclasses import asdict
        from build_firmware import build_firmware
        from discovery import discover_capture
        from execution import LifeRun
        from rv32 import BACKEND_VERSION
        from test_discovery import capture_fixture
        from test_hall_discovery import hall_fixture
        cls.temporary = tempfile.TemporaryDirectory()
        firmware = Path(cls.temporary.name) / 'firmware'
        build_firmware(firmware)
        cls.cases = {}
        for name, capture, width, height in [('old', capture_fixture(2)[0], 33, 17),
                                             ('hall', hall_fixture(spines=2)[0], 65, 33)]:
            inventory = discover_capture(capture)
            grid = [[int((x*13+y*7)%19<5) for x in range(width)] for y in range(height)]
            run = LifeRun(inventory, firmware, grid)
            result = {'format': 'computwin.riscv-life-run.v1', 'backend_version': BACKEND_VERSION,
                      **{k: capture[k] for k in ('source','snapshot','authority')},
                      'execution_profile_sha256': inventory.execution_profile_sha256,
                      'chip_contract_sha256': inventory.chip_contract_sha256,
                      'specification_hashes': dict(inventory.specification_hashes),
                      'firmware_sha256': run.firmware_sha256,
                      'chips': [asdict(c) for c in inventory.chips],
                      'switches': [asdict(s) for s in inventory.switches], 'declared_cuts': [],
                      'transport_edges': [asdict(e) for e in inventory.edges],
                      'tiles': [asdict(t) for t in run.tiles], 'initial_grid': grid,
                      'generations': [run.step(), run.step()]}
            cls.cases[name] = (json.loads(json.dumps(result)), inventory, capture, run)

    @classmethod
    def tearDownClass(cls): cls.temporary.cleanup()

    def validate(self, result, inventory, capture):
        import check
        return check.validate_result(result, inventory, capture, result['firmware_sha256'],
                                     len(inventory.chips), 2, result['initial_grid'])

    def test_complete_old_and_hall_transport_records_pass(self):
        for name, (result, inventory, capture, _) in self.cases.items():
            with self.subTest(profile=name): self.validate(result, inventory, capture)

    def test_omitted_and_duplicate_routes_reject(self):
        for name, (result, inventory, capture, _) in self.cases.items():
            for mutation in ('empty','deleted','duplicate'):
                with self.subTest(profile=name, mutation=mutation):
                    broken = copy.deepcopy(result)
                    routes = broken['generations'][0]['routes']
                    if mutation == 'empty': routes.clear()
                    elif mutation == 'deleted': routes.pop()
                    else: routes.append(copy.deepcopy(routes[0]))
                    with self.assertRaisesRegex(ValueError,'route coverage'):
                        self.validate(broken, inventory, capture)

    def test_extra_valid_but_unrequired_route_rejects(self):
        result, inventory, capture, run = self.cases['hall']
        pairs = {(tuple(r[0]),tuple(r[-1])) for r in result['generations'][0]['routes']}
        pair = next((a.ingress_port,b.ingress_port) for a in inventory.chips for b in inventory.chips
                    if (a.ingress_port,b.ingress_port) not in pairs)
        broken = copy.deepcopy(result)
        broken['generations'][0]['routes'].append(run.route_planner(*pair))
        with self.assertRaisesRegex(ValueError,'route coverage'):
            self.validate(broken, inventory, capture)

    def test_corrupt_digest_previous_grid_generation_and_semantics_reject(self):
        for name, (result, inventory, capture, _) in self.cases.items():
            for generation, field, value, message in [
                    (0,'delivery_sha256','bogus','delivery digest'),
                    (1,'delivery_sha256',result['generations'][0]['delivery_sha256'],'delivery digest'),
                    (0,'transport_semantics','bogus','transport semantics')]:
                with self.subTest(profile=name, generation=generation, field=field):
                    broken = copy.deepcopy(result)
                    broken['generations'][generation][field] = value
                    with self.assertRaisesRegex(ValueError,message):
                        self.validate(broken, inventory, capture)

    def test_independent_tier_guard_rejects_a_broken_production_planner(self):
        from unittest.mock import patch
        from halo_transport import RoutePlanner, shortest_path
        result, inventory, capture, _ = self.cases['hall']
        broken = copy.deepcopy(result)
        routes = broken['generations'][0]['routes']
        index = next(i for i,r in enumerate(routes) if r[0] == r[-1])
        source = tuple(routes[index][0])
        graph = {}
        for edge in inventory.edges:
            graph.setdefault(edge.a,set()).add(edge.b)
            graph.setdefault(edge.b,set()).add(edge.a)
        leaf_owners = {s.owner for s in inventory.switches if s.tier == 'leaf'}
        leaf_port = next(p for p in graph if p[0] == 'fabric' and p[1] in leaf_owners)
        outward = shortest_path(graph, source, leaf_port)
        detour = outward + tuple(reversed(outward[:-1]))
        routes[index] = detour
        original = RoutePlanner.__call__
        def wrong(planner, a, b):
            return detour if a == b == source else original(planner,a,b)
        with patch.object(RoutePlanner,'__call__',wrong):
            with self.assertRaisesRegex(ValueError,'same-board route'):
                self.validate(broken, inventory, capture)


if __name__ == '__main__':
    unittest.main()
