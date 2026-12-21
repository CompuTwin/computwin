import copy
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'examples/llm-topology'))
from planner import plan, parameter_counts


def fixture(gpus=4):
    # Independent two-rack oracle: two four-GPU hosts per rack, explicit local
    # ASICs and rack uplinks. Neither owner names nor GPU counts imply links.
    details, components, connections = [], [], []
    known = lambda value: {'state':'known','value':value}
    def device(path, rack, kind, count):
        details.append({'entity':{'kind':'device','path':path},'properties':{
            'node_kind':known(kind),'rack_id':known(rack),'configured_gpu_count':known(count),
            'hierarchy_ancestry':known([
                {'path':path,'parent_path':rack,'kind':kind},
                {'path':rack,'parent_path':'opaque/[row].scope','kind':'rack'},
                {'path':'opaque/[row].scope','parent_path':None,'kind':'row'}])}})
    def component(owner, name, kind):
        components.append({'entity':{'kind':'internal_component','owner_path':owner,'component_id':name},
                           'properties':{'component_kind':known(kind),
                             'logical_forwarding':known('all_ports') if kind=='network_asic' else {'state':'unknown','reason':'not_modeled'}}})
    def link(identity, a, b):
        ports=[]
        for owner,name,port in (a,b):
            fabric={'kind':'fabric_port','device_path':owner,'bank':'nvlink_ports','path':f'{owner}:{name}:{port}'}
            ports.append(fabric)
            connections.append({'kind':'fabric_binding','owner_path':owner,'internal':{'kind':'internal_port','owner_path':owner,'component_id':name,'port':port},'fabric_port':fabric,'direction':'association','resources':[]})
        connections.append({'kind':'logical_internal_link','id':identity,'owner_path':'opaque/[row].scope','from':ports[0],'to':ports[1],'direction':'bidirectional','mode':{'protocol':'nvlink'},'physical_realization':'unknown','resources':[]})
    for rack in range(2):
        switch=f'rack{rack}.switch'; device(switch,f'rack{rack}','nv_switch',0); component(switch,'asic','network_asic')
        for tray in range(2):
            path=f'rack{rack}.tray{tray}'; device(path,f'rack{rack}','compute',gpus); component(path,'local-asic','network_asic')
            connections.insert(0, {'kind':'physical_cable','id':path,'medium':'fiber',
                'connector_a':{'port':{'kind':'fabric_port','device_path':path,'bank':'ports','path':path+':ethernet'}},'connector_b':{'port':{'kind':'fabric_port','device_path':switch,'bank':'ports','path':switch+f':ethernet{tray}'}}})
            for gpu in range(gpus):
                component(path,f'gpu-{gpu}','gpu_package')
                link(f'{path}-gpu{gpu}',(path,f'gpu-{gpu}','nv'),(path,'local-asic',f'g{gpu}'))
            link(f'rack-uplink-{path}',(path,'local-asic','up'),(switch,'asic',f'tray{tray}'))
    return {'strategy':'rack','scope':{'owner':'opaque/[row].scope','members':['rack0','rack1']},
            'details':details,'components':components,'connections':connections,'source':{'uri':'authored-two-rack-fixture'},
            'snapshot':{'fingerprint':'fixture-only'},'coverage':{'runtime':'not_observed'}}


def disconnect_racks(capture):
    capture['connections'] = [r for r in capture['connections']
                              if not (r['kind']=='logical_internal_link' and r['id'].startswith('rack-uplink-'))]


class Plans(unittest.TestCase):
    def setUp(self):
        self.model = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
        self.assumptions = {'gpu_memory_bytes': 180000000000}

    def test_training_keeps_tp_local_and_dp_crosses_racks(self):
        p = plan(fixture(), self.assumptions, self.model, 'training')
        self.assertEqual(p['mesh'], {'dp': 2, 'tp': 8, 'pp': 1})
        for group in p['tensor_parallel_groups']:
            self.assertEqual(len({d['rack_id'] for d in group['devices']}), 1)
        self.assertEqual(p['data_parallel_groups'], [[i, i + 8] for i in range(8)])
        self.assertTrue(p['communication']['cross_domain_dp'])
        self.assertTrue(all(r['cuda_device'] is None for r in p['rank_assignment']))

    def test_disconnected_switch_domains_change_the_plan(self):
        connected = fixture(); disconnected = copy.deepcopy(connected)
        disconnect_racks(disconnected)
        self.assertEqual(plan(connected, self.assumptions, self.model, 'training')['mesh']['tp'], 8)
        self.assertEqual(plan(disconnected, self.assumptions, self.model, 'training')['mesh'], {'dp': 4, 'tp': 4, 'pp': 1})

    def test_inference_has_independent_replicas_and_gqa_cache(self):
        p = plan(fixture(), self.assumptions, self.model, 'inference')
        self.assertEqual(p['data_parallel_groups'], [])
        # 2 K/V * 80 layers * 1 local KV head * 128 values * 2 bytes * 8192 tokens * 8 sequences.
        self.assertEqual(p['memory']['kv_cache_per_gpu_bytes'], 2684354560)
        self.assertEqual(p['memory']['optimizer_per_gpu_bytes'], 0)
        shorter = copy.deepcopy(self.model); shorter['context_tokens'] //= 2
        self.assertEqual(plan(fixture(), self.assumptions, shorter, 'inference')['memory']['kv_cache_per_gpu_bytes'], 1342177280)

    def test_negative_memory_balance_is_reported_without_rejection(self):
        capture = fixture()
        for detail in capture['components']:
            detail['properties']['capacity_bytes'] = {'state': 'known', 'value': 1}
        p = plan(capture, self.assumptions, self.model, 'training')
        self.assertEqual(p['status'], 'planned')
        self.assertEqual(p['memory']['estimate_capacity_bytes'], 180000000000)
        self.assertEqual(p['memory']['configured_capacity_bytes'], 1)
        self.assertLess(p['memory']['configured_remaining_bytes'], 0)
        p = plan(fixture(), self.assumptions, self.model, 'training')
        self.assertIsNone(p['memory']['configured_capacity_bytes'])
        self.assertIsNone(p['memory']['configured_remaining_bytes'])
        self.assertEqual(p['memory']['estimate_capacity_bytes'], 180000000000)

    def test_missing_connections_are_unsupported_and_empty_connections_stay_disconnected(self):
        missing = fixture()
        del missing['connections']
        refused = plan(missing, self.assumptions, self.model, 'inference')
        self.assertEqual(refused['status'], 'unsupported')
        self.assertIn('connections', refused['reason'])
        isolated = fixture(gpus=1)
        isolated['connections'] = []
        planned = plan(isolated, self.assumptions, self.model, 'inference')
        self.assertEqual(planned['status'], 'planned')
        self.assertEqual(planned['mesh'], {'replicas': 4, 'tp': 1, 'pp': 1})
        self.assertEqual(planned['placement_rule']['pipeline_parallelism'], 1)
        self.assertFalse(planned['placement_rule']['tensor_parallel_group_crosses_nvlink_domains'])
        self.assertEqual(planned['placement_rule']['selected_tensor_parallel_degree'], 1)
        self.assertIn('degree 1', planned['placement_rule']['when_a_replica_does_not_fit_one_domain'])

    def test_launch_mapping_keeps_host_and_cuda_ordinal_unknown_until_captured(self):
        planned = plan(fixture(), self.assumptions, self.model, 'inference')
        mapping = planned['launch_mapping']
        self.assertEqual(mapping['format'], 'computwin-launch-mapping-v1')
        self.assertEqual(len(mapping['ranks']), len(planned['rank_assignment']))
        for mapped, assigned in zip(mapping['ranks'], planned['rank_assignment']):
            self.assertEqual(mapped['rank'], assigned['rank'])
            self.assertEqual(mapped['replica'], assigned['replica'])
            self.assertEqual(mapped['tensor_rank'], assigned['tp_rank'])
            self.assertIsNone(mapped['host'])
            self.assertIsNone(mapped['cuda_ordinal'])
        capture = fixture(gpus=1)
        for detail in capture['details']:
            detail['properties']['configured_hostname'] = {'state': 'known', 'value': 'node-a'}
        for detail in capture['components']:
            detail['properties']['configured_cuda_ordinal'] = {'state': 'known', 'value': 0}
        capture['connections'] = []
        placed = plan(capture, self.assumptions, self.model, 'inference')
        self.assertTrue(all(rank['host'] == 'node-a' and rank['cuda_ordinal'] == 0 for rank in placed['launch_mapping']['ranks']))
        wide = fixture()
        for detail in wide['details']:
            detail['properties']['configured_cuda_ordinal'] = {'state': 'known', 'value': 3}
        wide_plan = plan(wide, self.assumptions, self.model, 'inference')
        self.assertTrue(all(rank['cuda_ordinal'] is None for rank in wide_plan['launch_mapping']['ranks']))

    def test_duplicate_incident_cables_do_not_duplicate_network_facts(self):
        c = fixture(); c['connections'] *= 2
        self.assertEqual(plan(c, self.assumptions, self.model, 'training')['communication']['unique_logical_nvlink_links'], 20)

    def test_conflicting_incident_cables_do_not_create_phantom_connectivity(self):
        for conflict in ('endpoint', 'medium'):
            capture = fixture()
            duplicate = copy.deepcopy(capture['connections'][0])
            if conflict == 'endpoint':
                duplicate['connector_a']['port']['device_path'] = 'rack1.tray0'
            else:
                duplicate['medium'] = 'copper'
            capture['connections'].append(duplicate)
            with self.subTest(conflict=conflict), self.assertRaisesRegex(ValueError, 'cable|connection'):
                plan(capture, self.assumptions, self.model, 'training')

    def test_nvlink_bank_copper_cables_are_not_external_attachments(self):
        # The contract serves the specification medium `copper` for every copper
        # cable; the nvlink_ports bank, not the medium, marks NVLink cabling.
        capture = fixture()
        port = lambda device, bank, name: {'kind': 'fabric_port', 'device_path': device, 'bank': bank, 'path': f'{device}:{name}'}
        capture['connections'] += [
            {'kind': 'physical_cable', 'id': 'nvlink-copper', 'medium': 'copper',
             'connector_a': {'port': port('rack0.tray0', 'nvlink_ports', 'gpu-0:nv')},
             'connector_b': {'port': port('rack0.switch', 'nvlink_ports', 'asic:tray0')}},
            {'kind': 'physical_cable', 'id': 'dac-copper', 'medium': 'copper',
             'connector_a': {'port': port('rack0.tray1', 'ports', 'dac')},
             'connector_b': {'port': port('rack0.switch', 'ports', 'dac1')}},
        ]
        communication = plan(capture, self.assumptions, self.model, 'training')['communication']
        external = {cable['id'] for cable in communication['external_tray_attachments']}
        self.assertNotIn('nvlink-copper', external)
        self.assertIn('dac-copper', external)
        self.assertEqual(communication['unique_external_cables'], 5)

    def test_same_cable_from_the_other_endpoint_preserves_its_one_physical_edge(self):
        capture = fixture()
        duplicate = copy.deepcopy(capture['connections'][0])
        duplicate['connector_a'], duplicate['connector_b'] = duplicate['connector_b'], duplicate['connector_a']
        duplicate['future_note'] = 'Additional query metadata does not alter connectivity'
        capture['connections'].append(duplicate)
        actual = plan(capture, self.assumptions, self.model, 'training')
        self.assertEqual(actual['nvlink_domains_gpu_counts'], [8, 8])
        self.assertEqual(actual['communication']['unique_logical_nvlink_links'], 20)

    def test_conflicting_device_records_do_not_reassign_a_tray_to_another_rack(self):
        capture = fixture()
        duplicate = copy.deepcopy(next(d for d in capture['details'] if d['properties']['node_kind']['value']=='compute'))
        duplicate['properties']['rack_id']['value'] = 'different-rack'
        capture['details'].append(duplicate)
        with self.assertRaisesRegex(ValueError, 'device|tray'):
            plan(capture, self.assumptions, self.model, 'training')

    def test_explicit_incompatible_heads_do_not_produce_a_false_executable_plan(self):
        with self.assertRaises(ValueError):
            plan(fixture(), self.assumptions, self.model, 'training', 3)

    def test_memory_formula_matches_actual_reference_architecture(self):
        from decoder import Decoder
        tiny = {**self.model, 'layers': 2, 'hidden': 32, 'ffn': 88, 'heads': 4, 'kv_heads': 2, 'vocab': 64}
        self.assertEqual(sum(parameter_counts(tiny)), sum(p.numel() for p in Decoder().parameters()))


if __name__ == '__main__':
    unittest.main()
