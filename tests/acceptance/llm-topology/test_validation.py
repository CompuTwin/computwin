import copy
import json
from test_planner import ROOT, fixture, disconnect_racks
from planner import plan
from validate import validate_plan
import unittest


class ModelContracts(unittest.TestCase):
    def setUp(self):
        self.model = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
        self.assumptions = {'gpu_memory_bytes': 180000000000}
        self.capture = fixture()
        self.proposed = plan(self.capture, self.assumptions, self.model, 'training')

    def failed(self, proposed, name, capture=None):
        result = validate_plan(capture or self.capture, proposed)
        self.assertEqual(result['status'], 'failed')
        self.assertIn(name, [failure['check'] for failure in result['failures']])

    def test_topology_variants_and_parallel_degrees(self):
        for connected in (True, False):
            capture = copy.deepcopy(self.capture)
            if not connected:
                disconnect_racks(capture)
            for mode in ('training', 'inference'):
                for tp in (1, 2, 4, 8):
                    with self.subTest(connected=connected, mode=mode, tp=tp):
                        proposed = plan(capture, self.assumptions, self.model, mode, tp)
                        expected = 'passed' if connected or tp <= 4 else 'unsupported'
                        self.assertEqual(validate_plan(capture, proposed)['status'], expected)

    def test_duplicate_and_missing_gpu_assignment(self):
        proposed = copy.deepcopy(self.proposed)
        proposed['rank_assignment'][1].update({k: proposed['rank_assignment'][0][k] for k in ('owner_path', 'component_id')})
        self.failed(proposed, 'device_accounting')

    def test_cross_domain_tp_is_detected(self):
        proposed = copy.deepcopy(self.proposed)
        a, b = proposed['tensor_parallel_groups']
        a['devices'][0], b['devices'][0] = b['devices'][0], a['devices'][0]
        self.failed(proposed, 'tp_domain_locality')

    def test_stale_connectivity_is_detected_without_hash_gate(self):
        changed = copy.deepcopy(self.capture); disconnect_racks(changed)
        self.failed(self.proposed, 'tp_domain_locality', changed)

    def test_wrong_gradient_shards_are_detected(self):
        proposed = copy.deepcopy(self.proposed)
        proposed['data_parallel_groups'][0][1] += 1
        self.failed(proposed, 'replica_collectives')

    def test_inference_does_not_synchronize_gradients(self):
        proposed = plan(self.capture, self.assumptions, self.model, 'inference')
        self.assertFalse(proposed['communication']['cross_domain_dp'])
        proposed['data_parallel_groups'] = [[0, 8]]
        self.failed(proposed, 'replica_collectives')

    def test_wrong_rank_coordinates_are_detected(self):
        proposed = copy.deepcopy(self.proposed)
        proposed['rank_assignment'][0]['tp_rank'] = 1
        self.failed(proposed, 'group_rank_mapping')

    def test_impossible_tensor_shapes_are_detected(self):
        proposed = copy.deepcopy(self.proposed)
        proposed['model']['kv_heads'] = 3
        self.failed(proposed, 'tensor_shard_shapes')

    def test_memory_remains_a_report(self):
        capture = copy.deepcopy(self.capture)
        for detail in capture['components']:
            detail['properties']['capacity_bytes'] = {'state': 'known', 'value': 1}
        proposed = plan(capture, self.assumptions, self.model, 'training')
        result = validate_plan(capture, proposed)
        self.assertEqual(result['status'], 'passed')
        self.assertLess(result['memory_report']['configured_remaining_bytes'], 0)
        self.assertEqual(result['memory_report']['estimate_capacity_bytes'], 180000000000)
        self.assertIn('Peak allocation and target performance', result['not_established'])


if __name__ == '__main__':
    unittest.main()
