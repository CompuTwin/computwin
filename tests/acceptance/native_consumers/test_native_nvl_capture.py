"""Complete canonical NVL rack capture through the public CLI, without HDL access."""
from collections import Counter, defaultdict
import csv
from decimal import Decimal
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import sys
import unittest
from unittest.mock import patch

from tests.acceptance.native_consumers.support import (
    ROOT, captured_from_seal, evidence_directory, recorded, selected_client_bin, stage_sealed_model,
)

sys.path.insert(0, str(ROOT / 'python/computwin_topology/src'))
from computwin_topology import gpu_facts, known, topology
from computwin_topology.target import TargetSession

BIN = selected_client_bin()
OWNER = 'DC/HALL/ROW_0/RACK_0'
TRAYS = [f'gb200_tray_s0_{i}' for i in range(8)] + [f'gb200_tray_s2_{i}' for i in range(10)]


def ethernet_oracle():
    """Independent incidence table: sorted mate ordinals and counted spine ports."""
    cables = {}
    for tray, name in enumerate(TRAYS):
        for plane in range(4):
            for face in range(2):
                cables[f'DC/HALL/ROW_0/trays[{tray}]/planes[{plane}]/faces[{face}]/cable'] = (
                    f'{OWNER}/{name}/nic{2*plane+face}',
                    f'DC/HALL/ROW_0/LEAF_PLANE_{plane}/LEAF_RACK_0/leaf{(2*tray+face)%6}/p{(2*tray+face)//6}', 600)
    ordinal_index = {int(value): index for index, value in enumerate(sorted(map(str, range(36))))}
    for plane in range(4):
        leaf_rack = f'DC/HALL/ROW_0/LEAF_PLANE_{plane}/LEAF_RACK_0'
        spine_rack = f'DC/HALL/PLANE_{plane}/SPINE_ROW/SPINE_RACK_0'
        next_port = Counter()
        for leaf in range(6):
            for uplink in range(6):
                position = ordinal_index[leaf*6+uplink]
                spine = (leaf+uplink) % 8
                cables[f'{leaf_rack}/leaves[{leaf}]/uplinks[{uplink}]/patch'] = (
                    f'{leaf_rack}/leaf{leaf}/p{64+uplink}', f'{leaf_rack}/pp1/f{position}', 100)
                cables[f'{spine_rack}/leaves[{leaf}]/uplinks[{uplink}]/patch'] = (
                    f'{spine_rack}/pp1/f{position}', f'{spine_rack}/spine{spine}/p{next_port[spine]}', 100)
                next_port[spine] += 1
        for position in range(36):
            cables[f'DC/HALL/planes[{plane}]/positions[{position}]/trunk'] = (
                f'{leaf_rack}/pp1/b{position}', f'{spine_rack}/pp1/b{position}', 1500)
    return cables


def nvlink_oracle():
    return {f'{OWNER}/gpus[{gpu}]/trays[{switch}]/ordinals[{ordinal}]/link': (
        f'{OWNER}/{TRAYS[gpu//4]}/nvlink{(gpu%4)*18+switch*2+ordinal}',
        f'{OWNER}/nvswitch_tray_s1_{switch}/p{gpu*2+ordinal}')
        for gpu in range(72) for switch in range(9) for ordinal in range(2)}


class NativeNvlCapture(unittest.TestCase):
    def assert_sealed_rack_wiring(self, model, sealed, cables, evidence, without_hdl):
        with patch.dict(os.environ, {'COMPUTWIN_YOSYS': without_hdl['COMPUTWIN_YOSYS']}):
            target = TargetSession(model, executable=str(BIN / 'computwin'), timeout=90, frozen=True)
        with target:
            def items(operation, **arguments):
                reply = target.query(operation, page_size=1000, **arguments)
                self.assertEqual(reply['status'], 'ok')
                self.assertEqual(reply['source']['uri'], model.resolve().as_uri())
                self.assertEqual(reply['source']['sha256'], 'sha256:' + sealed[model.name])
                self.assertIsNone(reply['next_cursor'])
                self.assertEqual(reply['returned_count'], len(reply['items']))
                return reply['items']

            entities = [row['entity'] for row in items('list', kinds=['rack', 'device', 'panel'])]
            self.assertEqual(Counter(entity['kind'] for entity in entities),
                             {'rack': 9, 'device': 83, 'panel': 8})
            for tray in TRAYS:
                path = f'{OWNER}/{tray}'
                actual = items('list', kinds=['fabric_port'], owner_path=path,
                               include_properties=True, properties=['direction_hint'])
                expected = {
                    **{('ports', f'{path}/nic{i}'): 'Up' for i in range(8)},
                    **{('nvlink_ports', f'{path}/nvlink{i}'): 'Fabric' for i in range(72)},
                }
                self.assertEqual(len(actual), len(expected))
                self.assertEqual({(row['entity']['bank'], row['entity']['path']):
                                  known(row, 'direction_hint') for row in actual}, expected)

            routes = {}
            for entity in entities:
                if entity['kind'] != 'device':
                    continue
                for relation in items('connections', entity=entity, direction='both'):
                    if relation['kind'] != 'fabric_link':
                        continue
                    segments = relation['segment_cable_ids']
                    self.assertEqual(routes.setdefault(relation['id'], segments), segments)
            self.assertEqual(len(routes), 288)
            self.assertEqual(Counter(map(len, routes.values())), {1: 144, 3: 144})
            self.assertEqual({segment for route in routes.values() for segment in route}, set(cables))
            self.assertTrue(target.verify()['verified'])

        workspace, exports = evidence / 'workspace', evidence / 'artifacts'
        desired = recorded([BIN / 'computwin', 'design', model, '--workspace', workspace],
                           evidence, 'design-sealed', cwd=evidence, env=without_hdl, timeout=120)
        self.assertEqual(desired.returncode, 0, desired.stderr)
        schedule = recorded([BIN / 'computwin', 'artifacts', '--workspace', workspace,
                             '--output', exports, '--cable-schedule'],
                            evidence, 'schedule-sealed', cwd=evidence, env=without_hdl, timeout=120)
        self.assertEqual(schedule.returncode, 0, schedule.stderr)
        with (exports / 'cable_schedule.csv').open(newline='') as stream:
            rows = list(csv.DictReader(stream))
        self.assertEqual(len(rows), len(cables))
        self.assertEqual({row['cable_id']: ({row['a_port'], row['b_port']},
                                           Decimal(row['length_m']) * 100) for row in rows},
                         {identity: ({a, b}, length_cm) for identity, (a, b, length_cm) in cables.items()})

    def test_complete_canonical_rack_capture_within_existing_budget(self):
        evidence = evidence_directory('racktwin-native-nvl-capture-')
        print(f'NVL evidence: {evidence}', flush=True)
        source = evidence / 'source'
        graph = evidence / 'native.graph'
        frozen = os.environ.get('COMPUTWIN_FROZEN_EVIDENCE')
        if frozen:
            frozen = Path(frozen).resolve()
            self.assertFalse((frozen / 'source').exists(), 'frozen input must already be source-free')
            provenance = json.loads((frozen / 'provenance.json').read_text())
            # The sealed producer checkpoint remains immutable; a repaired consumer
            # can read it, with both original and current executable identities retained.
            provenance['consumer_binary_sha256'] = {
                name: hashlib.sha256((BIN / name).read_bytes()).hexdigest()
                for name in ('computwin',)}
            shutil.copytree(frozen / 'native.graph', graph)
            provenance['frozen_from'] = str(frozen)
            provenance['sealed_artifact_sha256'] = {
                str(path.relative_to(graph)): hashlib.sha256(path.read_bytes()).hexdigest()
                for path in graph.rglob('*') if path.is_file()}
            (evidence / 'provenance.json').write_text(json.dumps(provenance, indent=2))
        else:
            shutil.copytree(ROOT / 'examples/designs/nvl72-one-rack', source)
            shutil.copy(ROOT / 'libraries/devices/nvidia_nvl72.v', source / 'nvidia_nvl72.v')
            shutil.copy(ROOT / 'specifications/nvidia/nvl72.json', source / 'nvidia.json')
            manifest = json.loads((source / 'design.json').read_text())
            manifest['sources'] = ['design.v', 'components.v', 'nvidia_nvl72.v']
            manifest['specifications'] = ['specifications.json', 'nvidia.json']
            (source / 'design.json').write_text(json.dumps(manifest))
            provenance = {
                'source_sha256': {str(path.relative_to(source)): hashlib.sha256(path.read_bytes()).hexdigest()
                                  for path in source.rglob('*') if path.is_file()},
                'binary_sha256': {name: hashlib.sha256((BIN / name).read_bytes()).hexdigest()
                                  for name in ('computwin',)},
                'runner': {'platform': platform.platform(), 'logical_cpus': os.cpu_count()},
            }
            (evidence / 'provenance.json').write_text(json.dumps(provenance, indent=2))
            graph = evidence / 'native.graph'
            built = recorded([BIN / 'computwin', 'build', source / 'design.v', '-o', graph],
                             evidence, 'build', cwd=ROOT, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
        cables = ethernet_oracle()
        self.assertEqual(len(cables), 576)
        logical = nvlink_oracle()
        self.assertEqual(len(logical), 1296)
        model, sealed = stage_sealed_model(graph)
        if source.exists():
            shutil.rmtree(source)
        without_hdl = dict(os.environ, COMPUTWIN_YOSYS='/nonexistent/disabled-yosys')
        self.assert_sealed_rack_wiring(model, sealed, cables, evidence, without_hdl)
        bundle = evidence / 'bundle'
        (bundle / 'bin').mkdir(parents=True)
        for name in ('computwin',):
            (bundle / 'bin' / name).symlink_to(BIN / name)
        timing = evidence / 'operation-timing.jsonl'
        preload = evidence / 'timing.mjs'
        preload.write_text(f"""import {{TargetSessionClient}} from {json.dumps((ROOT / 'packages/core/build/targetClient.js').as_uri())};
import {{appendFileSync}} from 'node:fs';
const path={json.dumps(str(timing))};
function wrap(original, operation) {{ return async function(...args) {{
 const start=performance.now(); let status='error';
 try {{ const result=await original.apply(this,args); status=result?.status??'ok'; return result; }}
 finally {{ appendFileSync(path,JSON.stringify({{operation:operation??args[0],elapsed_ms:performance.now()-start,status}})+'\\n'); }}
}}; }}
TargetSessionClient.connect=wrap(TargetSessionClient.connect,'initialize');
TargetSessionClient.prototype.call=wrap(TargetSessionClient.prototype.call);
""")
        out = evidence / 'capture.json'
        captured = recorded(['node', '--import', preload, ROOT / 'scripts/capture_machine.mjs',
                             '--bundle', bundle, '--machine', model,
                             '--root', evidence, '--owner', OWNER, '--scratch', evidence / 'scratch',
                             '--out', out, '--kind', 'nvl', '--include-components'],
                            evidence, 'capture', cwd=ROOT,
                            env=without_hdl, timeout=300)
        self.assertEqual(captured.returncode, 0, captured.stderr)
        capture = captured_from_seal(model, sealed, out)
        expected_devices = {f'{OWNER}/{tray}' for tray in TRAYS} | {
            f'{OWNER}/nvswitch_tray_s1_{switch}' for switch in range(9)}
        self.assertEqual({d['entity']['path'] for d in capture['details']}, expected_devices)
        self.assertEqual(len(capture['details']), 27)
        components = capture['components']
        self.assertEqual(Counter(known(d, 'component_kind') for d in components),
                         {'gpu_package': 72, 'cpu_package': 36, 'network_asic': 18, 'nic': 72})
        expected_components = {(owner, f'{kind}[{i}]/{leaf}')
            for owner in expected_devices for kind, count, leaf in
            ([('gpus',4,'chip'),('cpus',2,'chip'),('nics',4,'nic')] if owner in {f'{OWNER}/{t}' for t in TRAYS}
             else [('asics',2,'chip')]) for i in range(count)}
        self.assertEqual({(d['entity']['owner_path'],d['entity']['component_id']) for d in components}, expected_components)
        self.assertEqual(len(components), len(expected_components))
        self.assertEqual(len(gpu_facts(capture)), 72)
        self.assertTrue(all(g['capacity_bytes'] is None for g in gpu_facts(capture)))
        for detail in components:
            forwarding = known(detail, 'logical_forwarding')
            self.assertEqual(forwarding, 'all_ports' if known(detail, 'component_kind') == 'network_asic' else None)
        domains, _ = topology(capture)
        self.assertEqual([len(domain) for domain in domains], [72])
        self.assertEqual({(gpu['owner_path'],gpu['component_id']) for gpu in domains[0]},
                         {(owner,f'gpus[{gpu}]/chip') for owner in {f'{OWNER}/{t}' for t in TRAYS} for gpu in range(4)})
        self.assertTrue(all(gpu['capacity_bytes'] is None and gpu['hostname'] is None
                            and gpu['cuda_device'] is None for gpu in domains[0]))

        links = [r for r in capture['connections'] if r['kind']=='logical_internal_link']
        self.assertEqual(len(links), 2592)  # each exact link is incident on two selected owners
        self.assertEqual({r['id']: (r['from']['path'],r['to']['path']) for r in links}, logical)
        for link in links:
            self.assertEqual(link['owner_path'], OWNER)
            self.assertEqual(link['physical_realization'], 'unknown')
            self.assertTrue(link['evidence']['source_refs'])
            for field in ('cable_id','length_cm','segment_cable_ids'):
                self.assertNotIn(field, link)
        physical = [r for r in capture['connections'] if r['kind']=='physical_cable']
        incident = {name: ends for name, ends in cables.items() if name.startswith('DC/HALL/ROW_0/trays[')}
        self.assertEqual(len(physical), 144)
        self.assertEqual({r['id']: (r['connector_a']['port']['path'],r['connector_b']['port']['path'])
                          for r in physical}, {name: ends[:2] for name, ends in incident.items()})
        self.assertTrue(all(r['medium']=='fiber' for r in physical))
        self.assertEqual(capture['calls'][-1]['tool'], 'computwin_release_machine')
        self.assertEqual(capture['coverage']['runtime'], 'not_observed')
        self.assertFalse(source.exists())
        stages = defaultdict(lambda: {'calls':0,'elapsed_ms':0.0})
        for row in map(json.loads,timing.read_text().splitlines()):
            stages[row['operation']]['calls'] += 1
            stages[row['operation']]['elapsed_ms'] += row['elapsed_ms']
        (evidence / 'phase-summary.json').write_text(json.dumps(stages,indent=2))
        print(json.dumps({'devices':27,'components':len(components),'logical_links':len(logical),
                          'incident_ethernet':len(physical),'phases':stages}),flush=True)


if __name__ == '__main__':
    unittest.main()
