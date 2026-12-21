"""Independent opaque-identity hall captures and policy mutations."""
import copy
import hashlib
import json
import importlib.util
import shutil
import sys
import tempfile
from pathlib import Path
import unittest
from test_discovery import capture_fixture, RUNTIME
import discovery


def hall_fixture(rows=2, leaves=1, spines=1, trays=1, boards=1):
    capture, truth = capture_fixture(rows*8*trays*boards)
    profile = json.loads((RUNTIME/'hall_execution_profile.json').read_text())
    old_switches = {d['entity']['path'] for d in capture['details'] if d['properties']['node_kind']['value']=='switch'}
    capture['details'] = [d for d in capture['details'] if d['entity']['path'] not in old_switches]
    capture['connections'] = [r for r in capture['connections'] if r['kind']!='fabric_link']
    detail_evidence = capture['details'][0]['evidence']
    evidence = detail_evidence[capture['details'][0]['properties']['hierarchy_ancestry']['evidence_index']]
    def uid(s): return hashlib.sha256(('hall-opaque-'+str(s)).encode()).hexdigest()[:20]
    hall, dc = uid('hall'), uid('dc')
    rowids = [uid(('row',r)) for r in range(rows+1)]
    def ancestry(owner,kind,rack,row,tray=None):
        pairs=[(owner,kind)] + ([(tray,'tray')] if tray else []) + [(rack,'rack'),(row,'row'),(hall,'hall'),(dc,'datacenter')]
        return [{'path':p,'kind':k,'parent_path':pairs[i+1][0] if i+1<len(pairs) else None} for i,(p,k) in enumerate(pairs)]
    for i,d in enumerate(capture['details']):
        t=truth[i];r=i//(8*trays*boards);q=i%(8*trays*boards)
        t['rack']=uid(('compute-rack',r,q//(trays*boards)))
        t['tray']=uid(('compute-tray',r,q//boards))
        d['properties']['hierarchy_ancestry']['value']=ancestry(t['owner'],'compute',t['rack'],rowids[r],t['tray'])
        t.update(row=rowids[r],hall=hall)
    def switch(tier,r,l):
        owner=uid((tier,r,l));rack=uid(('rack',tier,r,l));sid='configured.riscv-hall.'+tier+'.v1';entry=profile['specifications'][sid]
        known=lambda v:{'state':'known','value':v,'evidence_index':1}
        capture['details'].append({'entity':{'kind':'device','path':owner},'evidence':copy.deepcopy(detail_evidence),'properties':{'node_kind':known('switch'),'hierarchy_ancestry':known(ancestry(owner,'switch',rack,rowids[r])), 'specification_id':known(sid),'specification':known(json.dumps(entry['definition'],sort_keys=True,separators=(',',':'))),'specification_sha256':known(entry['sha256'])}})
        return owner
    leafids=[[switch('leaf',r,l) for l in range(leaves)] for r in range(rows)]
    spineids=[switch('spine',rows,s) for s in range(spines)]
    def port(o,n):return {'kind':'fabric_port','device_path':o,'bank':'ports','path':n}
    def cable(a,b):
        identity=uid(('cable',len(capture['connections'])))
        capture['connections'].append({'kind':'fabric_link','id':identity,'direction':'bidirectional','from':a,'to':b,'medium':'fiber','evidence':evidence})
        capture['connections'].append({'kind':'physical_cable','id':identity,'connector_a':{'port':a},'connector_b':{'port':b},'evidence':evidence})
    for i,t in enumerate(truth):
        binding=next(r for r in capture['connections'] if r['kind']=='fabric_binding' and r['owner_path']==t['owner'])
        q=i%(8*trays*boards)
        cable(binding['fabric_port'],port(leafids[i//(8*trays*boards)][q%leaves],f'network{q//leaves}'))
    for r in range(rows):
        for l in range(leaves):
            for s in range(spines):cable(port(leafids[r][l],f'network{32+s}'),port(spineids[s],f'network{r*leaves+l}'))
    return capture,truth


class HallDiscoveryTests(unittest.TestCase):
    def test_cli_profile_asset_matches_workload_profile(self):
        root = RUNTIME.parents[2]
        packaged = root / 'crates/fabric-cli/runtime/hall_execution_profile.json'
        self.assertTrue((RUNTIME / 'hall_execution_profile.json').is_symlink())
        self.assertEqual((RUNTIME / 'hall_execution_profile.json').resolve(), packaged.resolve())
        self.assertEqual(packaged.read_bytes(), (RUNTIME / 'hall_execution_profile.json').read_bytes())

    def test_global_tray_board_factors_reject_equal_population_mixed_rows(self):
        capture,truth=hall_fixture(trays=1,boards=2)
        self.assertEqual(len(discovery.discover_capture(capture).chips),32)
        second_row=truth[-1]['row']
        # Keep every device, rack, cable and complete chip inventory unchanged.
        # Row0 remains T=1,B=2; split only row1's pairs into T=2,B=1.
        for detail in capture['details']:
            ancestry=detail['properties']['hierarchy_ancestry']['value']
            if ancestry[0]['kind']=='compute' and ancestry[3]['path']==second_row:
                tray='opaque-tray-'+detail['entity']['path']
                ancestry[0]['parent_path']=tray;ancestry[1]['path']=tray
        with self.assertRaisesRegex(discovery.DiscoveryError,'inconsistent hall tray/board factors'):
            discovery.discover_capture(capture)
        other,_=hall_fixture(trays=2,boards=1)
        self.assertEqual(len(discovery.discover_capture(other).chips),32)

    def test_opaque_developer_and_changed_rows(self):
        for rows in [2,3]:
            capture,truth=hall_fixture(rows)
            inv=discovery.discover_capture(capture)
            self.assertEqual(len(inv.chips),rows*8)
            self.assertEqual(len(inv.switches),rows+1)
            for chip in inv.chips:
                t=next(t for t in truth if t['owner']==chip.owner)
                self.assertEqual((chip.row,chip.hall),(t['row'],t['hall']))
                self.assertEqual(len(chip.cores),128)

    def test_missing_uplink_wrong_row_bypass_and_duplicate_port_reject(self):
        capture,_=hall_fixture(leaves=2,spines=2)
        links=[r for r in capture['connections'] if r['kind']=='fabric_link']
        uplinks=[r for r in links if r['from']['path'].startswith('network3')]
        for mutation in ['missing','wrong_row','bypass','duplicate','reserved']:
            broken=copy.deepcopy(capture)
            uplink=next(r for r in broken['connections'] if r.get('id')==uplinks[0]['id'])
            boardlink=next(r for r in broken['connections'] if r.get('id')==links[0]['id'])
            if mutation=='missing':broken['connections']=[r for r in broken['connections'] if r.get('id')!=uplink['id']]
            elif mutation=='wrong_row':boardlink['to']['device_path']=uplinks[-1]['from']['device_path']
            elif mutation=='bypass':boardlink['to']=copy.deepcopy(uplink['to'])
            elif mutation=='reserved':boardlink['to']['path']='network35'
            else:uplink['from']=copy.deepcopy(boardlink['to'])
            with self.subTest(mutation=mutation), self.assertRaises(discovery.DiscoveryError):discovery.discover_capture(broken)

    def test_foreign_extra_and_unknown_switch_terminal_paths_reject(self):
        capture,_=hall_fixture()
        for mode in ['foreign_owner','extra_segment','unknown_terminal','numeric_alias']:
            broken=copy.deepcopy(capture)
            link=next(r for r in broken['connections'] if r['kind']=='fabric_link')
            ref=link['to'];owner=ref['device_path'];terminal=ref['path']
            if mode=='foreign_owner':ref['path']='foreign/'+terminal
            elif mode=='extra_segment':ref['path']=owner+'/extra/'+terminal
            elif mode=='unknown_terminal':ref['path']=owner+'/network999'
            else:ref['path']=owner+'/network00'
            with self.subTest(mode=mode), self.assertRaisesRegex(discovery.DiscoveryError,'unsupported hall switch terminal'):
                discovery.discover_capture(broken)

    def test_native_canonical_switches_and_owner_qualified_terminal_paths(self):
        # Captured native definitions are an independent serialization oracle.
        native=json.loads((Path(__file__).with_name('fixtures')/'hall-native-switches.json').read_text())
        capture,_=hall_fixture()
        for detail in capture['details']:
            props=detail['properties'];sid=props['specification_id']['value']
            if sid in native['specifications']:
                expected=native['specifications'][sid]
                props['specification']['value']=json.dumps(expected['definition'],sort_keys=True,separators=(',',':'))
                props['specification_sha256']['value']=expected['sha256']
        for relation in capture['connections']:
            refs=[relation.get(k) for k in ['from','to','fabric_port']]
            refs += [relation.get(k,{}).get('port') for k in ['connector_a','connector_b']]
            for ref in refs:
                if ref and ref.get('kind')=='fabric_port' and not ref['path'].startswith(ref['device_path']+'/'):
                    ref['path']=ref['device_path']+'/'+ref['path']
        inventory=discovery.discover_capture(capture)
        self.assertEqual((len(inventory.chips),sum(len(c.cores) for c in inventory.chips)),(16,2048))
        self.assertEqual(len({c.row for c in inventory.chips}),2)
        self.assertEqual(len({c.hall for c in inventory.chips}),1)
        self.assertEqual(sorted(s.tier for s in inventory.switches),['leaf','leaf','spine'])

    def test_hall_runtime_without_authoring_sources_and_profile_tampering(self):
        capture,_=hall_fixture()
        with tempfile.TemporaryDirectory() as directory:
            target=Path(directory)
            for name in ['discovery.py','hall_discovery.py','hall_execution_profile.json']:
                shutil.copyfile(RUNTIME/name,target/name)
            spec=importlib.util.spec_from_file_location('isolated_hall_discovery',target/'discovery.py')
            module=importlib.util.module_from_spec(spec);sys.modules[spec.name]=module
            try:
                spec.loader.exec_module(module)
                self.assertEqual(len(module.discover_capture(capture).chips),16)
                path=target/'hall_execution_profile.json'
                original=json.loads(path.read_text())
                path.write_text(json.dumps({**original,'bank_bytes':original['bank_bytes']*2}))
                with self.assertRaisesRegex(module.DiscoveryError,'profile bytes'):module.discover_capture(capture)
                for found in ('computwin.riscv-hall-execution-profile.v2','racktwin.riscv-hall-execution-profile.v1','computwin.riscv-execution-profile.v1',''):
                    path.write_text(json.dumps({**original,'format':found}))
                    with self.subTest(found=found),self.assertRaisesRegex(module.DiscoveryError,'^unsupported execution profile format: found '+found+', accepted computwin.riscv-hall-execution-profile.v1$'):module.discover_capture(capture)
                path.write_text('{}')
                with self.assertRaisesRegex(module.DiscoveryError,'^unsupported execution profile format: found None, accepted computwin.riscv-hall-execution-profile.v1$'):module.discover_capture(capture)
            finally:sys.modules.pop(spec.name,None)

    def test_explicit_cut_requires_exact_absent_pair_and_remainder(self):
        capture,_=hall_fixture(spines=2)
        link=next(r for r in capture['connections'] if r['kind']=='fabric_link' and r['from']['path']=='network32')
        def endpoint(ref):return ('fabric',ref['device_path'],'ports',ref['path'])
        cut=(endpoint(link['from']),endpoint(link['to']))
        with self.assertRaises(discovery.DiscoveryError):discovery.discover_capture(capture,declared_cuts=(cut,))
        capture['connections']=[r for r in capture['connections'] if r.get('id')!=link['id']]
        with self.assertRaises(discovery.DiscoveryError):discovery.discover_capture(capture)
        self.assertEqual(len(discovery.discover_capture(capture,declared_cuts=(cut,)).chips),16)
        with self.assertRaises(discovery.DiscoveryError):discovery.discover_capture(capture,declared_cuts=(cut,cut))
        broken=copy.deepcopy(capture)
        remaining=next(r for r in broken['connections'] if r['kind']=='fabric_link' and r['from']['device_path']==cut[0][1] and r['from']['path']=='network33')
        broken['connections']=[r for r in broken['connections'] if r.get('id')!=remaining['id']]
        second=(endpoint(remaining['from']),endpoint(remaining['to']))
        with self.assertRaises(discovery.DiscoveryError):discovery.discover_capture(broken,declared_cuts=(cut,second))

if __name__=='__main__':unittest.main()
