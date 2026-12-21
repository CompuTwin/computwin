"""Exact GPU membership uses authored forwarding; GPU endpoints cannot bridge."""
import copy
import json
from pathlib import Path
import unittest

from computwin_topology import UnsupportedDefinition, topology
from examples.workloads import plan_llm

ROOT = Path(__file__).resolve().parents[3]


def known(value):
    return {'state':'known','value':value,'evidence_index':0}


def capture():
    owners = ['opaque.host/a', 'different.host/b']
    switch = 'fabric/asic-tray'
    devices = [{'entity':{'kind':'device','path':owner},'properties':{
        'node_kind':known('compute' if owner in owners else 'nv_switch'),
        'rack_id':known('rack'),'configured_gpu_count':known(2 if owner in owners else 0)}}
        for owner in [*owners,switch]]
    components = []
    for owner in owners:
        for gpu in range(2):
            components.append({'entity':{'kind':'internal_component','owner_path':owner,
                                         'component_id':f'chip/[{gpu}]'},
                'properties':{'component_kind':known('gpu_package'),
                              'capacity_bytes':known(str((40 if gpu==0 else 80)*1024**3)),
                              'logical_forwarding':{'state':'unknown','reason':'not_modeled'}},
                'evidence':[{'category':'modeled','source_refs':[{'uri':'file:///exact-model.json'}]}]})
    for asic in range(2):
        components.append({'entity':{'kind':'internal_component','owner_path':switch,
                                     'component_id':f'asic.{asic}'},
                           'properties':{'component_kind':known('network_asic'),
                                         'logical_forwarding':known('all_ports')}})
    bindings, links = {}, []
    for gpu, component in enumerate(components[:4]):
        for asic in range(2):
            refs = []
            for entity, port in [(component['entity'],f'n{asic}'),
                                 (components[4+asic]['entity'],f'g{gpu}')]:
                # Deliberately opaque references: never split a display path.
                fabric = {'kind':'fabric_port','bank':'nvlink_ports','device_path':entity['owner_path'],
                          'path':f"terminal:{entity['component_id']}:{port}"}
                key = (entity['owner_path'],entity['component_id'],port)
                bindings[key] = {'kind':'fabric_binding','owner_path':entity['owner_path'],
                    'internal':{**entity,'kind':'internal_port','port':port},'fabric_port':fabric,
                    'direction':'association','resources':[]}
                refs.append(fabric)
            links.append({'kind':'logical_internal_link','id':f'link{gpu}:{asic}',
                          'owner_path':'rack','from':refs[0],'to':refs[1],
                          'direction':'bidirectional','mode':{'protocol':'nvlink'},
                          'physical_realization':'unknown','resources':[]})
    return {'version':1,'strategy':'rack','scope':{'owner':'rack'},
            'source':{'uri':'file:///exact-model.json'},'snapshot':{},'coverage':{'runtime':'not_observed'},
            'details':devices,'components':components,'connections':[*bindings.values(),*links]}


class ExactGpuTopology(unittest.TestCase):
    def test_passive_panel_cables_retain_typed_endpoints_without_gpu_forwarding(self):
        source = capture()
        panel = {'kind':'panel_port','panel_path':'opaque/panel','bank':'front','path':'terminal.7'}
        device = {'kind':'fabric_port','device_path':'opaque.host/a','bank':'ports','path':'ethernet.0'}
        cable = {'kind':'physical_cable','id':'patch','medium':'fiber',
                 'connector_a':{'port':device},'connector_b':{'port':panel}}
        source['connections'].append(cable)
        domains, physical = topology(source)
        self.assertEqual([len(d) for d in domains],[4])
        self.assertEqual([r for r in physical if r["kind"]=="physical_cable"],[cable])
        self.assertEqual(len([r for r in physical if r["kind"]=="logical_internal_link"]),8)
        model = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
        for reverse in [False, True]:
            oriented = copy.deepcopy(source)
            record = oriented['connections'][-1]
            if reverse:
                record['connector_a'], record['connector_b'] = record['connector_b'], record['connector_a']
            plan = plan_llm(oriented, {}, model, 'inference')
            self.assertEqual(plan['status'], 'planned')
            self.assertEqual(plan['communication']['external_tray_attachments'],
                             [{'id':'patch','ports':[panel,device] if reverse else [device,panel],'medium':'fiber'}])
        wrong=copy.deepcopy(cable); wrong['connector_b']['port']['bank']='back'
        source['connections'].append(wrong)
        with self.assertRaisesRegex(ValueError,'Conflicting physical cable'):
            topology(source)

    def test_a_cord_ending_on_a_part_terminal_is_a_physical_cable_not_an_error(self):
        # RT-ARCH-803: a cord from a UPS output to a computer's power inlet ends on terminals of
        # parts that are no device port. The cable is retained with its exact ends.
        source = capture()
        terminal = lambda component, port: {'kind': 'internal_port', 'owner_path': 'site',
                                            'component_id': component, 'port': port}
        cord = {'kind': 'physical_cable', 'id': 'cord', 'medium': 'copper',
                'connector_a': {'port': terminal('ups', 'out')},
                'connector_b': {'port': terminal('node', 'ac')}}
        source['connections'].append(cord)
        domains, physical = topology(source)
        self.assertEqual([len(d) for d in domains], [4])
        self.assertEqual([r for r in physical if r['kind'] == 'physical_cable'], [cord])
        moved = copy.deepcopy(cord)
        moved['connector_b']['port']['port'] = 'inlet'
        source['connections'].append(moved)
        with self.assertRaisesRegex(ValueError, 'Conflicting physical cable'):
            topology(source)
        broken = copy.deepcopy(cord)
        broken['id'] = 'other'
        broken['connector_a']['port'] = {'kind': 'internal_port', 'owner_path': 'site'}
        source['connections'] = [broken]
        with self.assertRaises(ValueError):
            topology(source)

    def test_exact_components_and_unequal_capacities_replace_synthetic_slots(self):
        source = capture()
        domains, _ = topology(source)
        self.assertEqual(len(domains), 1)
        units = domains[0]
        expected = {(c['entity']['owner_path'],c['entity']['component_id']) for c in source['components'][:4]}
        self.assertEqual({(u['owner_path'],u['component_id']) for u in units},expected)
        self.assertEqual(sorted(u['capacity_bytes'] for u in units),[40*1024**3]*2+[80*1024**3]*2)
        self.assertTrue(all('gpu_slot' not in u and u['hostname'] is None and u['cuda_device'] is None for u in units))
        model = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
        plan = plan_llm(source,{},model,'inference')
        self.assertEqual(plan['status'],'planned')
        self.assertEqual(plan['launch_mapping']['format'],'computwin-launch-mapping-v1')
        self.assertEqual({(r['owner_path'],r['component_id']) for r in plan['launch_mapping']['ranks']},expected)
        self.assertTrue(all(r['host'] is None and r['cuda_ordinal'] is None for r in plan['launch_mapping']['ranks']))

    def test_unknown_capacity_stays_unknown_without_losing_component_identity(self):
        source = capture()
        source['components'][0]['properties']['capacity_bytes'] = {'state':'unknown','reason':'not_modeled'}
        domains, _ = topology(source)
        units = [unit for domain in domains for unit in domain]
        target = source['components'][0]['entity']
        unit = next(u for u in units if (u['owner_path'],u['component_id']) == (target['owner_path'],target['component_id']))
        self.assertIsNone(unit['capacity_bytes'])

    def test_missing_explicit_forwarding_is_actionable_unsupported(self):
        source = capture()
        del source['components'][4]['properties']['logical_forwarding']
        with self.assertRaisesRegex(UnsupportedDefinition, 'logical_forwarding.*asic.0'):
            topology(source)

    def test_gpu_is_not_a_bridge_between_overlapping_forwarding_islands(self):
        source = capture()
        allowed = {'link0:0','link1:0','link0:1','link2:1'}
        source['connections'] = [r for r in source['connections']
                                 if r['kind']!='logical_internal_link' or r['id'] in allowed]
        with self.assertRaisesRegex(UnsupportedDefinition, '[Oo]verlapping'):
            topology(source)

    def test_conflicting_bindings_and_forged_gpu_forwarding_reject(self):
        for mutation in ('binding','gpu_forwarding'):
            source = capture()
            if mutation == 'binding':
                duplicate = copy.deepcopy(source['connections'][0])
                duplicate['internal']['component_id'] = 'other-component'
                source['connections'].append(duplicate)
            else:
                source['components'][0]['properties']['logical_forwarding'] = known('all_ports')
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                topology(source)

class TypedFacilityScope(unittest.TestCase):
    def scoped(self):
        source = capture()
        source['scope'] = {'owner':'renamed/[row].opaque','members':['rack']}
        for device in source['details']:
            device['properties']['hierarchy_ancestry'] = known([
                {'path':device['entity']['path'],'parent_path':'rack',
                 'kind':device['properties']['node_kind']['value']},
                {'path':'rack','parent_path':'renamed/[row].opaque','kind':'rack'},
                {'path':'renamed/[row].opaque','parent_path':None,'kind':'row'}])
        return source

    def test_opaque_parent_identity_controls_selection(self):
        source = self.scoped()
        domains, _ = topology(source)
        self.assertEqual([len(d) for d in domains], [4])
        self.assertEqual({d['rack_id'] for d in domains[0]}, {'rack'})

    def test_tray_and_topology_scope_owners_are_admitted(self):
        for owner_kind in ('tray', 'topology_scope'):
            source = self.scoped()
            owner_name = f'renamed/[{owner_kind}].opaque'
            source['scope'] = {'owner': owner_name, 'members': ['rack']}
            for device in source['details']:
                device['properties']['hierarchy_ancestry'] = known([
                    {'path': device['entity']['path'], 'parent_path': 'rack',
                     'kind': device['properties']['node_kind']['value']},
                    {'path': 'rack', 'parent_path': owner_name, 'kind': 'rack'},
                    {'path': owner_name, 'parent_path': None, 'kind': owner_kind}])
            with self.subTest(owner_kind=owner_kind):
                domains, _ = topology(source)
                self.assertEqual([len(d) for d in domains], [4])

    def test_device_strategy_guards_missing_and_malformed_rack_id(self):
        source = capture()
        device = copy.deepcopy(source['details'][0])
        device['properties'].pop('rack_id', None)
        device['properties']['configured_hostname'] = known('node0')
        device_capture = {
            'version': 1,
            'strategy': 'device',
            'scope': {'owner': device['entity']['path']},
            'source': source['source'],
            'snapshot': source['snapshot'],
            'coverage': source['coverage'],
            'details': [device],
            'components': [c for c in source['components'] if c['entity']['owner_path'] == device['entity']['path']],
            'connections': [],
        }
        domains, _ = topology(device_capture)
        self.assertEqual([len(d) for d in domains], [1, 1])
        device_capture['details'][0]['properties']['rack_id'] = None
        with self.assertRaisesRegex(ValueError, 'rack_id'):
            topology(device_capture)

    def test_membership_and_parent_tampering_fail_closed(self):
        for fault in ('duplicate','foreign','missing','cycle','changed_parent','unknown'):
            source = self.scoped()
            if fault == 'duplicate': source['scope']['members'].append('rack')
            elif fault == 'foreign': source['scope']['members'].append('foreign')
            elif fault == 'missing': source['scope']['members'] = []
            else:
                prop = source['details'][0]['properties']['hierarchy_ancestry']
                if fault == 'cycle': prop['value'][-1]['parent_path'] = 'rack'
                elif fault == 'changed_parent': prop['value'][1]['parent_path'] = 'foreign'
                else: source['details'][0]['properties'].pop('hierarchy_ancestry')
            with self.subTest(fault=fault), self.assertRaises((ValueError,UnsupportedDefinition)):
                topology(source)


if __name__ == '__main__':
    unittest.main()
