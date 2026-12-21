from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'examples/hpcg-placement'))
import placement


def configured_machine():
    details = []
    for index in range(8):
        for kind in ('cpu', 'memory'):
            details.append({'entity': {'component_id': f'{kind}_{index}'}, 'properties': {
                'component_kind': {'state': 'known', 'value': kind},
                'configured_numa_domain_id': {'state': 'known', 'value': f'domain_{index}'},
                'configured_numa_socket_id': {'state': 'known', 'value': f'socket_{index // 4}'}}})
    return {'strategy': 'numa', 'details': details, 'source': {'uri': 'test-only'}, 'snapshot': {}, 'coverage': {}}


class Placement(unittest.TestCase):
    def test_exact_improvement_and_balanced_optimum(self):
        result = placement.optimize(configured_machine(), [64, 8, 8])
        self.assertEqual(result['baseline']['cross_socket_bytes'], 37440)
        self.assertEqual(result['optimized']['cross_socket_bytes'], 5184)
        self.assertEqual(result['proof']['assignments_examined'], 70)
        self.assertEqual(result['optimized']['socket_assignment'].count(0), 4)
        self.assertEqual(len({p['configured_domain'] for p in result['optimized']['placement']}), 8)

    def test_already_optimal_shapes_make_no_improvement_claim(self):
        for shape in ([8, 8, 64], [8, 8, 8], [1, 1, 1]):
            self.assertEqual(placement.optimize(configured_machine(), shape)['reduction_bytes'], 0)

    def test_rotating_problem_changes_selected_socket_cut(self):
        machine = configured_machine()
        self.assertNotEqual(placement.optimize(machine, [64, 8, 8])['optimized']['socket_assignment'],
                            placement.optimize(machine, [8, 64, 8])['optimized']['socket_assignment'])

    def test_unknown_domain_membership_is_explicitly_unsupported(self):
        machine = configured_machine()
        machine['details'][0]['properties']['configured_numa_socket_id'] = {'state': 'unknown'}
        with self.assertRaises(ValueError):
            placement.optimize(machine, [64, 8, 8])


if __name__ == '__main__':
    unittest.main()
