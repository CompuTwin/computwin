from copy import deepcopy
from pathlib import Path
import unittest
from computwin_topology import load_machine, numa_facts, capture_from_facts, placements
from examples.workloads import plan_stencil, execute_stencil

ROOT = Path(__file__).resolve().parents[3]
FIXTURES = ROOT / 'examples/portable-stencil/machines'


class PublicWorkflow(unittest.TestCase):
    def test_numa_facts_v1_is_read_and_another_version_is_rejected(self):
        import json
        import tempfile
        from pathlib import Path
        current = numa_facts(load_machine(FIXTURES / 'numa.json'))
        self.assertEqual(current['format'], 'computwin-numa-facts-v1')
        self.assertEqual(placements(capture_from_facts(current)), placements(load_machine(FIXTURES / 'numa.json')))
        other = dict(current, format='computwin-numa-facts-v2')
        message = ('unsupported NUMA facts format: found computwin-numa-facts-v2, '
                   'accepted computwin-numa-facts-v1')
        with self.assertRaisesRegex(ValueError, message):
            capture_from_facts(other)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'other.json'
            path.write_text(json.dumps(other))
            with self.assertRaisesRegex(ValueError, message):
                load_machine(path)
        with self.assertRaisesRegex(ValueError, message):
            numa_facts(other)

    def test_portable_facts_preserve_configured_membership(self):
        original = load_machine(ROOT / 'examples/case_studies/fixtures/numa.json')
        facts = numa_facts(original)
        self.assertEqual(placements(original), placements(capture_from_facts(facts)))
        self.assertFalse(facts['runtime_observed'])

    def test_partition_count_follows_the_resolved_domains(self):
        facts = numa_facts(load_machine(FIXTURES / 'numa.json'))
        facts['domains'] = facts['domains'][:4]
        plan = plan_stencil(capture_from_facts(facts), [2, 2, 2])
        self.assertEqual(len(plan['optimized']['placement']), 4)
        self.assertEqual(plan['process_grid'], [1, 2, 2])

    def test_changing_machine_changes_executable_mapping(self):
        a = plan_stencil(load_machine(FIXTURES / 'numa.json'), [64,8,8])
        b = plan_stencil(load_machine(FIXTURES / 'numa-interleaved.json'), [64,8,8])
        self.assertNotEqual(a['optimized']['placement'], b['optimized']['placement'])
        self.assertEqual(a['optimized']['cross_socket_bytes'], 5184)
        self.assertEqual(b['reduction_bytes'], 0)

    def test_local_processes_execute_the_supplied_plan(self):
        plan = plan_stencil(load_machine(FIXTURES / 'numa.json'), [1,1,1])
        result = execute_stencil(plan)
        self.assertEqual(result['status'], 'passed')
        self.assertEqual(len({worker['pid'] for worker in result['worker_mapping']['optimized']}), 8)
        self.assertEqual(result['baseline_cross_socket_bytes'], 256)
        self.assertEqual(result['optimized_cross_socket_bytes'], 256)

    def test_inconsistent_edited_plan_cannot_execute_as_reported(self):
        plan = plan_stencil(load_machine(FIXTURES / 'numa.json'), [1,1,1])
        duplicate = deepcopy(plan)
        duplicate['optimized']['placement'][0]['partition'] = 1
        with self.assertRaisesRegex(ValueError, 'exactly once'):
            execute_stencil(duplicate)
        plan['optimized']['socket_assignment'][0] = 1
        with self.assertRaisesRegex(ValueError, 'differs'):
            execute_stencil(plan)

    def test_unknown_membership_remains_unavailable(self):
        machine = load_machine(ROOT / 'examples/case_studies/fixtures/numa.json')
        machine['details'][0]['properties']['configured_numa_socket_id'] = {'state':'unknown','reason':'not_modeled'}
        with self.assertRaises(ValueError):
            numa_facts(machine)

    def test_empty_and_duplicate_memberships_are_not_filled_in(self):
        facts = numa_facts(load_machine(FIXTURES / 'numa.json'))
        facts['domains'][0]['cpus'] = []
        with self.assertRaises(ValueError):
            capture_from_facts(facts)
        facts = numa_facts(load_machine(FIXTURES / 'numa.json'))
        facts['domains'][0]['id'] = facts['domains'][1]['id']
        with self.assertRaises(ValueError):
            capture_from_facts(facts)

    def test_repeated_rack_device_records_do_not_duplicate_compute_placement(self):
        machine = load_machine(ROOT / 'examples/case_studies/fixtures/datacenter.json')
        expected = placements(machine)
        compute = next(detail for detail in machine['details']
                       if detail['properties']['node_kind'].get('value') == 'compute')
        machine['details'].append(deepcopy(compute))
        self.assertEqual(placements(machine), expected)


if __name__ == '__main__':
    unittest.main()
