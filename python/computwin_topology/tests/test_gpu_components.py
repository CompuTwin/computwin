"""Exact GPU facts require component identities; counts cannot manufacture them."""
import copy
import unittest
from computwin_topology import gpu_facts, UnsupportedDefinition

def capture(capacity='85899345920'):
    def known(value): return {'state': 'known', 'value': value}
    return {'strategy':'rack', 'scope':{'owner':'opaque.rack/0'}, 'source':{'uri':'sealed-model.json'},
            'details':[{'entity':{'kind':'device','path':'opaque/host.7'}, 'properties':{
                'node_kind':known('compute'), 'rack_id':known('opaque.rack/0'), 'configured_gpu_count':known(1)}}],
            'components':[{'entity':{'kind':'internal_component','owner_path':'opaque/host.7','component_id':'generated[9]/gpu.dot'},
                           'evidence':[{'category':'modeled','source_refs':[{'uri':'captured-record'}]}], 'properties':{
                               'component_kind':known('gpu_package'), 'configured_numa_socket_id':known('socket[2].opaque'),
                               'configured_numa_domain_id':known('domain/7'), 'capacity_bytes':known(capacity)}}]}

class GpuComponents(unittest.TestCase):
    def test_exact_identity_capacity_and_source_survive_without_runtime_inference(self):
        facts = gpu_facts(capture(), require_capacity=True)
        self.assertEqual(len(facts), 1)
        self.assertEqual(facts[0]['component_id'], 'generated[9]/gpu.dot')
        self.assertEqual(facts[0]['owner_path'], 'opaque/host.7')
        self.assertEqual(facts[0]['configured_numa_socket_id'], 'socket[2].opaque')
        self.assertEqual(facts[0]['capacity_bytes'], 80*1024**3)
        self.assertEqual(facts[0]['source_refs'], [{'uri':'captured-record'}])
        self.assertNotIn('gpu_slot', facts[0])
        self.assertNotIn('cuda_ordinal', facts[0])
        self.assertNotIn('hostname', facts[0])

    def test_unknown_capacity_is_preserved_until_explicitly_required(self):
        value = capture()
        value['components'][0]['properties']['capacity_bytes'] = {'state':'unknown','reason':'not_modeled'}
        self.assertIsNone(gpu_facts(value)[0]['capacity_bytes'])
        with self.assertRaisesRegex(UnsupportedDefinition, 'capacity_bytes.*opaque/host.7.*sealed-model'):
            gpu_facts(value, require_capacity=True)

    def test_zero_count_is_empty_but_missing_count_and_missing_components_are_unsupported(self):
        value = capture()
        value['details'][0]['properties']['configured_gpu_count']['value'] = 0
        value['components'] = []
        self.assertEqual(gpu_facts(value, require_capacity=True), [])
        del value['details'][0]['properties']['configured_gpu_count']
        with self.assertRaisesRegex(UnsupportedDefinition, 'configured_gpu_count'): gpu_facts(value)
        del value['components']
        with self.assertRaisesRegex(UnsupportedDefinition, 'not captured'): gpu_facts(value)

    def test_owner_count_and_identity_conflicts_fail_closed(self):
        for fault in ('count','duplicate','owner','rack'):
            value = capture()
            if fault == 'count': value['details'][0]['properties']['configured_gpu_count']['value'] = 2
            elif fault == 'duplicate': value['components'].append(copy.deepcopy(value['components'][0]))
            elif fault == 'owner': value['components'][0]['entity']['owner_path'] = 'uncaptured-host'
            else: value['details'][0]['properties']['rack_id']['value'] = 'different-rack'
            with self.assertRaises(ValueError, msg=fault): gpu_facts(value)

    def test_malformed_capacity_is_not_silently_coerced(self):
        for value in (True, 0, -1, 1.5, '-1', '01', '0', '1.0', str(2**64)):
            with self.assertRaises(ValueError, msg=repr(value)): gpu_facts(capture(value))

if __name__ == '__main__': unittest.main()
