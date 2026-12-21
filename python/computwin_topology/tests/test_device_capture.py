"""Standalone device identity is explicit; rack membership stays unknown."""
import copy
import unittest
from computwin_topology import gpu_facts, topology, placements, UnsupportedDefinition
from test_gpu_components import capture


def device_capture():
    value = capture()
    value['strategy'] = 'device'
    value['scope'] = {'owner': 'opaque/host.7'}
    props = value['details'][0]['properties']
    props['rack_id'] = {'state': 'unknown', 'reason': 'not_modeled'}
    props['configured_hostname'] = {'state': 'unknown', 'reason': 'not_modeled'}
    value['connections'] = []
    return value


class DeviceCapture(unittest.TestCase):
    def test_exact_gpu_facts_and_topology_preserve_unknown_rack_and_host(self):
        value = device_capture()
        facts = gpu_facts(value, require_capacity=True)
        self.assertEqual(len(facts), 1)
        self.assertEqual(facts[0]['capacity_bytes'], 80 * 1024**3)
        self.assertIsNone(facts[0]['rack_id'])
        domains, _ = topology(value)
        self.assertEqual(len(domains), 1)
        self.assertEqual(domains[0][0]['owner_path'], value['scope']['owner'])
        self.assertIsNone(domains[0][0]['hostname'])
        self.assertIsNone(domains[0][0]['cuda_device'])

    def test_missing_count_names_property_exact_owner_and_source(self):
        value = device_capture()
        value['components'] = []
        value['details'][0]['properties']['configured_gpu_count'] = {'state':'unknown','reason':'not_modeled'}
        with self.assertRaisesRegex(UnsupportedDefinition, 'configured_gpu_count.*opaque/host.7.*sealed-model.json'):
            topology(value)

    def test_known_zero_and_uncaptured_components_are_distinct(self):
        value = device_capture()
        value['components'] = []
        value['details'][0]['properties']['configured_gpu_count']['value'] = 0
        self.assertEqual(gpu_facts(value), [])
        del value['components']
        with self.assertRaisesRegex(UnsupportedDefinition, '--include-components'):
            gpu_facts(value)

    def test_exact_device_scope_rejects_wrong_kind_owner_cardinality_and_rack_members(self):
        for fault in ('kind', 'owner', 'missing', 'duplicate', 'members', 'component_owner'):
            value = device_capture()
            if fault == 'kind': value['details'][0]['entity']['kind'] = 'rack'
            elif fault == 'owner': value['scope']['owner'] += '/prefix-lookalike'
            elif fault == 'missing': value['details'] = []
            elif fault == 'duplicate': value['details'].append(copy.deepcopy(value['details'][0]))
            elif fault == 'members': value['scope']['members'] = ['invented-rack']
            else: value['components'][0]['entity']['owner_path'] = 'foreign-host'
            with self.assertRaises(ValueError, msg=fault):
                gpu_facts(value)

    def test_optional_known_rack_identity_is_validated_without_requiring_a_rack(self):
        for malformed in (None, False, 3, '', '   ', []):
            value = device_capture()
            value['details'][0]['properties']['rack_id'] = {'state':'known','value':malformed}
            with self.assertRaisesRegex(ValueError, 'rack_id', msg=repr(malformed)):
                gpu_facts(value)
        value = device_capture()
        value['details'][0]['properties']['rack_id'] = {'state':'known','value':'opaque/rack[1]'}
        self.assertEqual(gpu_facts(value)[0]['rack_id'], 'opaque/rack[1]')

    def test_device_strategy_cannot_supply_rack_or_numa_placements(self):
        with self.assertRaisesRegex(UnsupportedDefinition, 'Unsupported strategy'):
            placements(device_capture())


if __name__ == '__main__': unittest.main()
