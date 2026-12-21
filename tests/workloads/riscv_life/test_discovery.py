"""Consumer-only profile admission and opaque-identity mesh discovery."""
import copy
import hashlib
import importlib.util
import json
from pathlib import Path
import random
import shutil
import sys
import tempfile
import unittest

RUNTIME = Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life'
sys.path.insert(0, str(RUNTIME))
import discovery


def capture_fixture(boards=2):
    """Independent rectangular oracle; all instance identities are opaque tokens."""
    profile = json.loads((RUNTIME / 'execution_profile.json').read_text())
    serial = 0
    def uid():
        nonlocal serial
        serial += 1
        return hashlib.sha256(f'opaque-fixture-{serial}'.encode()).hexdigest()[:20]
    def known(v, evidence_index=0): return {'state': 'known', 'value': v, 'evidence_index': evidence_index}
    def definition(spec):
        entry = profile['specifications'][spec]
        return {'specification_id': known(spec),
                'specification': known(json.dumps(entry['definition'], sort_keys=True, separators=(',', ':'), ensure_ascii=False)),
                'specification_sha256': known(entry['sha256'])}
    capture = {'version': 1, 'strategy': 'rack', 'source': {'kind': 'system_model', 'uri': 'file:///sealed/model.json', 'sha256': 'sha256:' + 'a'*64, 'version': '1'},
               'snapshot': {'session_id': 'opaque-session', 'snapshot_id': 'opaque-snapshot', 'fingerprint': 'sha256:'+'b'*64},
               'coverage': {'internal_topology': 'modeled', 'runtime': 'not_observed'},
               'authority': {'policy': 'diagnostic_review', 'evidence_level': 'diagnostic_only', 'policy_satisfied': True},
               'details': [], 'components': [], 'connections': []}
    source_evidence = {'category': 'modeled', 'source_refs': [{'uri': capture['source']['uri'], 'sha256': capture['source']['sha256'], 'selector': {'collection': 'fabric.graph_hierarchy', 'index': 0}}]}
    projection_evidence = {'category': 'derived', 'method': 'computwin.native-materialization.v1', 'source_refs': [{'uri': 'file:///projection/materialized-source.json', 'sha256': 'sha256:'+'c'*64, 'selector': {'collection': 'materialized.internal_topology.instances', 'index': 0}}]}
    evidence = projection_evidence
    dc = uid(); switches=[]; truth=[]
    def port(owner, component, name):
        return {'kind': 'internal_port', 'owner_path': owner, 'component_id': component, 'port': name}
    def fabric(owner): return {'kind': 'fabric_port', 'device_path': owner, 'bank': 'ports', 'path': uid()}
    def component(owner, spec, parent=None):
        identity=uid(); spec_id=spec if spec.startswith('riscv.') else 'configured.riscv-demo.'+spec+'.v1'
        d=profile['specifications'][spec_id]['definition'];props={**definition(spec_id),'component_kind':known(d['kind'])}
        props['parent_component']=known(parent) if parent else {'state':'unknown','reason':'not_modeled'}
        for fact, prop in [('capacity','capacity_bytes'),('core_count','core_count')]:
            if d['facts'].get(fact):props[prop]=known(d['facts'][fact]['value']['literal'])
        capture['components'].append({'entity':{'kind':'internal_component','owner_path':owner,'component_id':identity},'evidence':[projection_evidence],'properties':props})
        return identity
    def relation(owner, a, b):
        capture['connections'].append({'kind':'internal_link','id':uid(),'owner_path':owner,'direction':'bidirectional','from':a,'to':b,'evidence':evidence})
    def edge(owner, spec, parent, a, b):
        link=component(owner,spec,parent)
        relation(owner,port(owner,link,'a'),a);relation(owner,port(owner,link,'b'),b)
    def cable(a,b):
        capture['connections'].append({'kind':'fabric_link','id':uid(),'direction':'bidirectional','from':a,'to':b,'medium':'fiber','evidence':evidence})
    for _ in range(boards):
        owner, tray, rack, switch=uid(),uid(),uid(),uid()
        def device(path,kind,spec,ancestry):
            capture['details'].append({'entity':{'kind':'device','path':path},'evidence':[projection_evidence, source_evidence],'properties':{**definition('configured.riscv-demo.'+spec+'.v1'),'node_kind':known(kind),'hierarchy_ancestry':known(ancestry, 1)}})
        ancestors=[{'path':owner,'kind':'compute','parent_path':tray},{'path':tray,'kind':'tray','parent_path':rack},{'path':rack,'kind':'rack','parent_path':dc},{'path':dc,'kind':'datacenter','parent_path':None}]
        device(owner,'compute','computer',ancestors)
        device(switch,'switch','switch',[{'path':switch,'kind':'switch','parent_path':rack},*ancestors[2:]])
        board=component(owner,'board');root=component(owner,'root',board);nic=component(owner,'nic',board)
        edge(owner,'pcie-link',board,port(owner,root,'nic'),port(owner,nic,'pcie'))
        adapter=component(owner,'bridge',board);chip=component(owner,'riscv.mesh128.chip.v1',board)
        edge(owner,'pcie-link',board,port(owner,root,'chip0'),port(owner,adapter,'pcie'))
        cores={};banks={}
        for y in range(8):
            for x in range(16):
                core=component(owner,'riscv.mesh128.core.v1',chip);bank=component(owner,'riscv.mesh128.bank.v1',chip)
                cores[x,y]=core;banks[x,y]=bank
                edge(owner,'riscv.mesh128.bank-link.v1',chip,port(owner,core,'memory'),port(owner,bank,'memory'))
        for (x,y),core in cores.items():
            if x<15:edge(owner,'riscv.mesh128.mesh-link.v1',chip,port(owner,core,'east'),port(owner,cores[x+1,y],'west'))
            if y<7:edge(owner,'riscv.mesh128.mesh-link.v1',chip,port(owner,core,'north'),port(owner,cores[x,y+1],'south'))
        edge(owner,'host-link',board,port(owner,adapter,'host'),port(owner,cores[0,0],'ingress'))
        # Native lowering publishes exact wrapper exports in addition to attachment edges.
        relation(owner,port(owner,chip,'ingress'),port(owner,cores[0,0],'ingress'))
        capture['connections'][-1]['medium']='interface_export'
        relation(owner,port(owner,board,'network0'),port(owner,nic,'network0'))
        capture['connections'][-1]['medium']='interface_export'
        fabric_nic=fabric(owner);switch_down=fabric(switch);switch_up=fabric(switch)
        capture['connections'].append({'kind':'fabric_binding','owner_path':owner,'direction':'association','internal':port(owner,nic,'network0'),'fabric_port':fabric_nic,'evidence':evidence})
        cable(fabric_nic,switch_down);switches.append(switch_up)
        truth.append({'owner':owner,'chip':chip,'board':board,'rack':rack,'tray':tray,'cores':cores,'banks':banks})
    for i in range(1,len(switches)):cable(switches[i-1],switches[i])
    random.Random(42).shuffle(capture['components']);random.Random(17).shuffle(capture['connections'])
    return capture, truth


class DiscoveryTests(unittest.TestCase):
    def test_opaque_identities_produce_exact_harts_and_banks(self):
        capture, truth = capture_fixture()
        inventory = discovery.discover_capture(capture)
        self.assertEqual(len(inventory.chips), 2)
        for expected in truth:
            chip = next(c for c in inventory.chips if c.component == expected['chip'])
            self.assertEqual((chip.owner,chip.board,chip.tray,chip.rack),(expected['owner'],expected['board'],expected['tray'],expected['rack']))
            self.assertEqual(len(chip.cores), 128)
            for core in chip.cores:
                self.assertEqual(core.hart, core.y*16+core.x)
                self.assertEqual(core.component, expected['cores'][core.x,core.y])
                self.assertEqual(core.bank, expected['banks'][core.x,core.y])
                self.assertEqual(core.capacity_bytes,32768)
        self.assertTrue(inventory.edges)
        # Core-port transit would turn local memory endpoints into switches.
        self.assertFalse(any(e.a[:3]==e.b[:3] and e.a[0]=='internal' and e.a[2] in {c.component for chip in inventory.chips for c in chip.cores} for e in inventory.edges))
        with self.assertRaises((AttributeError,TypeError)):inventory.chips=()

    def test_missing_wrong_and_self_consistently_rehashed_specifications_fail(self):
        capture,_=capture_fixture(1)
        for mode in ['missing','wrong_digest','changed_definition','unknown_profile']:
            broken=copy.deepcopy(capture);p=broken['components'][0]['properties']
            if mode=='missing':del p['specification']
            elif mode=='wrong_digest':p['specification_sha256']['value']='sha256:'+'0'*64
            elif mode=='unknown_profile':p['specification_id']['value']='unsupported.chip.v99'
            else:
                value=json.loads(p['specification']['value']);value['revision']='tampered'
                text=json.dumps(value,sort_keys=True,separators=(',',':'),ensure_ascii=False)
                p['specification']['value']=text;p['specification_sha256']['value']='sha256:'+hashlib.sha256(text.encode()).hexdigest()
            with self.subTest(mode=mode),self.assertRaises(discovery.DiscoveryError):discovery.discover_capture(broken)

    def test_missing_core_bank_and_directional_attachment_fail(self):
        capture,_=capture_fixture(1)
        for kind in ['core','memory_chip','direction','parent','ingress']:
            broken=copy.deepcopy(capture)
            if kind in ['core','memory_chip']:
                broken['components']=[c for i,c in enumerate(broken['components']) if i!=next(j for j,c in enumerate(broken['components']) if c['properties']['component_kind']['value']==kind)]
            elif kind=='parent':
                core=next(c for c in broken['components'] if c['properties']['component_kind']['value']=='core');core['properties']['parent_component']['value']='missing-parent'
            else:
                r=next(r for r in broken['connections'] if r['kind']=='internal_link' and r['to']['port']==('east' if kind=='direction' else 'ingress'))
                r['to']['port']='north'
            with self.subTest(kind=kind),self.assertRaises(discovery.DiscoveryError):discovery.discover_capture(broken)

    def test_repeated_identical_capture_records_are_deduplicated_but_conflicts_fail(self):
        capture,_=capture_fixture(1);expected=discovery.discover_capture(capture)
        row=next(r for r in capture['connections'] if r['kind']=='fabric_link')
        capture['connections'].append(copy.deepcopy(row))
        self.assertEqual(discovery.discover_capture(capture),expected)
        capture['connections'][-1]['to']['path']='wrong-endpoint'
        with self.assertRaises(discovery.DiscoveryError):discovery.discover_capture(capture)

    def test_omitted_chip_to_pcie_root_attachment_fails_before_execution(self):
        capture, _ = capture_fixture(1)
        edge = next(r for r in capture['connections'] if r['kind']=='internal_link' and r['to']['port']=='chip0')
        missing = edge['from']['component_id']
        capture['components'] = [c for c in capture['components'] if c['entity']['component_id'] != missing]
        capture['connections'] = [r for r in capture['connections'] if not any(r.get(end, {}).get('component_id') == missing for end in ['from', 'to'])]
        with self.assertRaisesRegex(discovery.DiscoveryError, 'transport'):
            discovery.discover_capture(capture)

    def test_disconnected_racks_and_omitted_computer_inventory_fail(self):
        capture, truth = capture_fixture(2)
        switch_ids = {d['entity']['path'] for d in capture['details'] if d['properties']['node_kind']['value'] == 'switch'}
        disconnected = copy.deepcopy(capture)
        disconnected['connections'] = [r for r in disconnected['connections'] if not (r['kind']=='fabric_link' and r['from']['device_path'] in switch_ids and r['to']['device_path'] in switch_ids)]
        with self.assertRaisesRegex(discovery.DiscoveryError, 'transport'):
            discovery.discover_capture(disconnected)
        omitted = copy.deepcopy(capture)
        omitted['components'] = [c for c in omitted['components'] if c['entity']['owner_path'] != truth[0]['owner']]
        with self.assertRaises(discovery.DiscoveryError):
            discovery.discover_capture(omitted)

    def test_inconsistent_source_and_projection_provenance_is_rejected(self):
        capture, _ = capture_fixture(1)
        for mode in ['source_digest', 'source_uri', 'snapshot_digest', 'artifact_conflict', 'ancestry_unbound']:
            broken = copy.deepcopy(capture)
            if mode == 'source_digest': broken['source']['sha256'] = 'sha256:'+'d'*64
            elif mode == 'source_uri': broken['source']['uri'] = 'file:///different/model.json'
            elif mode == 'snapshot_digest': broken['snapshot']['fingerprint'] = 'not-a-valid-fingerprint'
            elif mode == 'artifact_conflict':
                broken['connections'][0]['evidence'] = copy.deepcopy(broken['connections'][0]['evidence'])
                broken['connections'][0]['evidence']['source_refs'][0]['sha256'] = 'sha256:'+'e'*64
            else:
                broken['details'][0]['evidence'][1] = copy.deepcopy(broken['connections'][0]['evidence'])
            with self.subTest(mode=mode), self.assertRaises(discovery.DiscoveryError):
                discovery.discover_capture(broken)

    def test_term_export_evidence_uses_the_snapshot_and_the_owned_row_key(self):
        capture, _ = capture_fixture(1)
        expected = discovery.discover_capture(capture)
        capture = json.loads(json.dumps(capture))
        capture['source']['uri'] = 'file:///sealed/model.sqlite'
        digest = capture['source']['sha256']
        capture['capture_receipts'] = []
        for field, kind in (('details', 'device'), ('components', 'internal_component'),
                            ('connections', 'relation')):
            capture['capture_receipts'].append({
                'format': 'computwin.target-export-jsonl.v1', 'version': 1,
                'query_contract_version': 1, 'kinds': [kind], 'complete': True,
                'records': len(capture[field]), 'snapshot_fingerprint': capture['snapshot']['fingerprint'],
                'evidence': {'sha256': digest},
            })
            for record in capture[field]:
                evidence = record['evidence']
                for item in evidence if isinstance(evidence, list) else [evidence]:
                    for ref in item['source_refs']:
                        ref.pop('uri')
                        ref.update(evidence='materialized', sha256=digest)
                        selector = ref['selector']
                        selector.update(collection=selector['collection'].replace('fabric.', 'term.')
                                        .replace('materialized.', 'term.'), index='row-key', path='')
        actual = discovery.discover_capture(capture)
        self.assertEqual(actual.chips, expected.chips)
        self.assertEqual(len(actual.edges), len(expected.edges))

        for mode in ('digest', 'snapshot', 'foreign_hierarchy', 'missing_address', 'dual_location'):
            with self.subTest(mode=mode):
                broken = copy.deepcopy(capture)
                ref = broken['details'][0]['evidence'][1]['source_refs'][0]
                if mode == 'digest':
                    broken['capture_receipts'][0]['evidence']['sha256'] = 'sha256:' + 'd' * 64
                elif mode == 'snapshot':
                    broken['capture_receipts'][0]['snapshot_fingerprint'] = 'sha256:' + 'e' * 64
                elif mode == 'foreign_hierarchy':
                    ref['selector']['collection'] = 'term.cell'
                elif mode == 'missing_address':
                    ref['selector'].pop('path')
                else:
                    ref['uri'] = broken['source']['uri']
                with self.assertRaises(discovery.DiscoveryError):
                    discovery.discover_capture(broken)

    def test_interface_exports_do_not_grant_arbitrary_core_forwarding(self):
        capture, truth = capture_fixture(1)
        for mode in ['wrong_anchor', 'missing_alias', 'wrong_role']:
            broken = copy.deepcopy(capture)
            export = next(r for r in broken['connections'] if r.get('medium')=='interface_export' and r['from']['port']=='ingress')
            if mode=='wrong_anchor': export['to']['component_id'] = truth[0]['cores'][1,0]
            elif mode=='missing_alias': broken['connections'].remove(export)
            else: export['to']['port'] = 'east'
            with self.subTest(mode=mode), self.assertRaises(discovery.DiscoveryError):
                discovery.discover_capture(broken)

    def test_discovery_runtime_runs_without_authoring_sources_or_hdl_tools(self):
        capture,_=capture_fixture(1)
        with tempfile.TemporaryDirectory() as directory:
            target=Path(directory)
            for name in ['discovery.py','execution_profile.json']:shutil.copyfile(RUNTIME/name,target/name)
            spec=importlib.util.spec_from_file_location('isolated_riscv_discovery',target/'discovery.py')
            module=importlib.util.module_from_spec(spec);sys.modules[spec.name]=module
            try:
                spec.loader.exec_module(module)
                self.assertEqual(len(module.discover_capture(capture).chips[0].cores),128)
            finally:sys.modules.pop(spec.name,None)


if __name__ == '__main__':unittest.main()
