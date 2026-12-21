"""Actual native rack -> sealed output -> MCP -> Python inspect/export qualification."""
import hashlib
import json
import os
import shutil
import sys
import unittest
from collections import Counter
from tests.acceptance.native_consumers.support import (
    ROOT, captured_from_seal, evidence_directory, recorded, selected_client_bin, stage_sealed_model,
)
from tests.acceptance.native_consumers.native_gpu_support import KNOWN_GPU_PROJECT, prepare_native_gpu_project

sys.path.insert(0, str(ROOT / 'python/computwin_topology/src'))
import computwin_topology as api
from computwin_topology.target import TargetSession

GIB = 1024 ** 3
CLIENT_BIN = selected_client_bin()
NODE = r'''
import {captureDefinition} from '@memdev/core/capture';
import {writeFile} from 'node:fs/promises';
const options=JSON.parse(process.argv[1]);
const result=await captureDefinition(options);
await writeFile(options.output,JSON.stringify(result));
'''

class NativeGpuComponents(unittest.TestCase):
    def saved_inventory(self, model, sha256):
        with TargetSession(model, executable=CLIENT_BIN / 'computwin',
                           timeout=60, frozen=True) as target:
            def query(operation, **arguments):
                answer = target.query(operation, **arguments)
                self.assertEqual(answer['source']['uri'], model.resolve().as_uri())
                self.assertEqual(answer['source']['sha256'], 'sha256:' + sha256)
                return answer

            def items(kind, **arguments):
                cursor = None
                held = []
                seen = set()
                while True:
                    page = query('list', kinds=[kind], page_size=128,
                                 **({} if cursor is None else {'cursor': cursor}), **arguments)
                    self.assertEqual(page['returned_count'], len(page['items']))
                    held.extend(page['items'])
                    cursor = page['next_cursor']
                    if cursor is None:
                        self.assertEqual(len(held), page['total_count'])
                        return held
                    self.assertNotIn(cursor, seen)
                    seen.add(cursor)

            devices = items('device', include_properties=True, properties=['node_kind'])
            self.assertEqual(sum(api.known(row, 'node_kind') == 'compute' for row in devices), 8)
            components = items('internal_component', include_properties=True,
                               properties=['component_kind', 'parent_component', 'capacity_bytes'])
            cables = items('cable', include_properties=True)
            cable_facts = {row['entity']['id']: {
                name: api.known(row, name) for name in row['properties']
            } for row in cables}
            self.assertEqual(len(cables), len(cable_facts))
            links = {}
            incidence = Counter()
            for row in devices:
                page = query('connections', entity=row['entity'], direction='both', page_size=128)
                self.assertIsNone(page['next_cursor'])
                for link in page['items']:
                    if link['kind'] != 'fabric_link':
                        continue
                    identity = link['id']
                    self.assertEqual(link['segment_cable_ids'], [identity])
                    route = {key: value for key, value in link.items() if key != 'evidence'}
                    self.assertEqual(route, links.setdefault(identity, route))
                    incidence[identity] += 1
            self.assertEqual(incidence, {identity: 2 for identity in cable_facts})
            self.assertTrue(target.verify()['verified'])
        return components, links, cable_facts

    def test_authored_gpu_capacity_capture_export_and_required_fact_controls(self):
        evidence = evidence_directory('racktwin-native-gpu-components-')
        print(f'GPU evidence: {evidence}', flush=True)
        captures = {}
        routes = {}
        variants = {'baseline': (None, None),
                    'illustrative-capacity': ((40, 80), (0, 1)),
                    'changed-authored-facts': ((40, 96), (1, 0))}
        for variant, (capacities, ordinals) in variants.items():
            directory = evidence / variant
            source = prepare_native_gpu_project(
                'rack-to-chip' if variant == 'baseline' else KNOWN_GPU_PROJECT, directory)
            if variant == 'changed-authored-facts':
                # Change authoring input before compilation, never the capture.
                library = next(source.glob('library_dirs*/illustrative_gpu_components.v'))
                original = library.read_text()
                changed = original.replace("64'd85899345920", "64'd103079215104").replace(
                    '.ORDINAL(s)', '.ORDINAL(1-s)')
                self.assertNotEqual(changed, original)
                self.assertNotIn("64'd85899345920", changed)
                self.assertNotIn('.ORDINAL(s)', changed)
                library.write_text(changed)
                changed_digest = hashlib.sha256(library.read_bytes()).hexdigest()
                (directory / 'authored-change.sha256').write_text(
                    f'{changed_digest}  {library.relative_to(source)}\n')
            graph = directory / 'native.graph'
            built = recorded([CLIENT_BIN / 'computwin', 'build', source / 'design.json', '-o', graph], directory, 'build', cwd=ROOT, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            model, sealed = stage_sealed_model(graph)
            self.assertEqual(model.name, 'model.sqlite')
            shutil.rmtree(source)
            self.assertFalse(source.exists())
            if variant == 'changed-authored-facts':
                inspected = recorded([CLIENT_BIN / 'computwin', 'inspect', model],
                                     directory, 'model-inspect', cwd=directory, timeout=120)
                self.assertEqual(inspected.returncode, 0, inspected.stderr)
                self.assertIn(changed_digest,
                              {doc['sha256'] for doc in json.loads(inspected.stdout)['sources']})
            component_rows, links, cable_facts = self.saved_inventory(model, sealed[model.name])
            routes[variant] = links, cable_facts
            expected_cables = {}
            for server in range(8):
                for nic, tor in enumerate(('a', 'b')):
                    expected_cables[f'rack/servers[{server}]/nic{nic}_cable'] = (
                        f'rack/servers[{server}]/host/nic{nic}', f'rack/tor_{tor}_switch/p{server}', 2)
            for leaf, tor in enumerate(('a', 'b')):
                for spine, spine_name in enumerate(('a', 'b')):
                    for link in range(2):
                        expected_cables[f'fabric/valid/leaves[{leaf}]/spines[{spine}]/links[{link}]/cable'] = (
                            f'rack/tor_{tor}_switch/p{8 + spine*2 + link}', f'spine_{spine_name}/p{leaf*2 + link}', 8)
            self.assertEqual({name: (link['from']['path'], link['to']['path'], cable_facts[name]['length_m'])
                              for name, link in links.items()}, expected_cables)
            counts = Counter(api.known(row, 'component_kind') for row in component_rows)
            self.assertEqual(counts['gpu_package'], 8)
            self.assertEqual(counts['memory_chip'], 512)
            self.assertEqual(counts['memory_module'], 64)
            self.assertEqual(counts['core'], 128)
            gpu_oracle = {f'hardware/sockets[{socket}]/socket/with_gpu/gpu': socket for socket in range(2)}
            for component in component_rows:
                kind = api.known(component, 'component_kind')
                capacity = api.known(component, 'capacity_bytes')
                if kind == 'memory_chip':
                    self.assertIsNone(capacity)
                if kind == 'memory_module':
                    self.assertEqual(capacity, str(8*GIB))
                if kind == 'gpu_package':
                    socket = gpu_oracle[component['entity']['component_id']]
                    self.assertEqual(api.known(component, 'parent_component'), f'hardware/sockets[{socket}]/socket')
                    self.assertEqual(capacity, None if capacities is None else str(capacities[socket]*GIB))
            options = dict(executable=str(CLIENT_BIN / 'computwin'),
                           root=str(directory), machine=str(model),
                           scratch=str(directory / 'scratch'), owner='rack', strategy='rack', includeComponents=True,
                           connections=True, output=str(directory / 'capture.json'))
            (directory / 'scratch').mkdir(mode=0o700)
            # Linux fsGroup/setgid parents can add mode bits despite mkdir(0700).
            # Normalize only this owned test directory; keep admission strict.
            (directory / 'scratch').chmod(0o700)
            environment = dict(os.environ, COMPUTWIN_YOSYS='/nonexistent/disabled-yosys')
            captured = recorded(['node', '--input-type=module', '-e', NODE, json.dumps(options)], directory, 'capture', cwd=ROOT, env=environment, timeout=300)
            self.assertEqual(captured.returncode, 0, captured.stderr)
            capture = captured_from_seal(model, sealed, directory / 'capture.json')
            captures[variant] = capture
            self.assertEqual(len(capture['details']), 10, 'typed rack capture must retain eight computers and two ToRs')
            self.assertEqual(capture['calls'][-1]['tool'], 'computwin_release_machine')
            self.assertEqual(capture['coverage']['runtime'], 'not_observed')
            components = capture['components']
            selected_owners = {d['entity']['path'] for d in capture['details']}
            expected_components = {(row['entity']['owner_path'], row['entity']['component_id'])
                                   for row in component_rows if row['entity']['owner_path'] in selected_owners}
            actual_components = [(d['entity']['owner_path'], d['entity']['component_id']) for d in components]
            self.assertEqual(len(actual_components), len(expected_components))
            self.assertEqual(set(actual_components), expected_components)
            print(f'{variant}: {len(actual_components)} exact component details captured', flush=True)
            gpu_details = [d for d in components if api.known(d, 'component_kind') == 'gpu_package']
            self.assertEqual(len(gpu_details), 8)
            expected = {(f'rack/servers[{server}]/host', f'hardware/sockets[{socket}]/socket/with_gpu/gpu'): socket for server in range(4,8) for socket in range(2)}
            self.assertEqual({(d['entity']['owner_path'], d['entity']['component_id']) for d in gpu_details}, set(expected))
            for detail in gpu_details:
                socket = expected[(detail['entity']['owner_path'], detail['entity']['component_id'])]
                self.assertEqual(api.known(detail, 'configured_numa_socket_id'), f'socket{socket}')
                self.assertEqual(api.known(detail, 'configured_numa_domain_id'), f'domain{socket}')
                value = api.known(detail, 'capacity_bytes')
                self.assertEqual(value, None if capacities is None else str(capacities[socket] * GIB))
                self.assertTrue(detail['evidence'][0]['source_refs'])
                self.assertEqual(detail['producer_origin']['attribution'], 'producer')
                self.assertIsNone(api.known(detail, 'configured_hostname'))
                self.assertEqual(api.known(detail, 'configured_cuda_ordinal'), None if ordinals is None else ordinals[socket])
            for operation in ('inspect', 'export'):
                args = [sys.executable, '-m', 'computwin_topology', operation, directory / 'capture.json']
                if operation == 'export': args += ['-o', directory / 'export.json']
                result = recorded(args, directory, operation, cwd=ROOT, env=dict(environment, PYTHONPATH=str(ROOT / 'python/computwin_topology/src')), timeout=30)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(json.loads(result.stdout), capture)
            self.assertEqual(api.load_machine(directory / 'export.json'), capture)
        # Capacity changes must not perturb any physical cable identity or endpoint.
        for variant in variants:
            self.assertEqual(routes['baseline'], routes[variant])
        unknown = api.gpu_facts(captures['baseline'])
        self.assertEqual(len(unknown), 8)
        self.assertTrue(all(gpu['capacity_bytes'] is None for gpu in unknown))
        with self.assertRaisesRegex(api.UnsupportedDefinition, 'capacity_bytes.*rack/servers'):
            api.gpu_facts(captures['baseline'], require_capacity=True)
        known = api.gpu_facts(captures['illustrative-capacity'], require_capacity=True)
        self.assertEqual(Counter(gpu['capacity_bytes'] for gpu in known), {40*GIB: 4, 80*GIB: 4})
        self.assertEqual({(g['owner_path'],g['component_id']) for g in known}, set(expected))
        # The workload adapter consumes the same exact captured components. No
        # NVLink incidence is authored here, so every GPU remains independent.
        from examples.workloads import plan_llm
        workload = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
        for variant, capture in captures.items():
            capacities, ordinals = variants[variant]
            plan = plan_llm(capture, {}, workload, 'inference')
            self.assertEqual(plan['status'], 'planned')
            self.assertEqual(plan['nvlink_domains_gpu_counts'], [1]*8)
            ranks = plan['launch_mapping']['ranks']
            self.assertEqual({(r['owner_path'],r['component_id']) for r in ranks}, set(expected))
            self.assertEqual(Counter(r['capacity_bytes'] for r in ranks),
                             {None:8} if capacities is None else {capacity*GIB:4 for capacity in capacities})
            self.assertTrue(all(r['host'] is None for r in ranks))
            # Authored ordinals reach exact ranks; the unknown host stays unknown.
            self.assertEqual({(r['owner_path'], r['component_id']): r['cuda_ordinal'] for r in ranks},
                             {k: None if ordinals is None else ordinals[v] for k, v in expected.items()})
        for mutation in ('count','duplicate','capacity'):
            bad = json.loads(json.dumps(captures['illustrative-capacity']))
            if mutation == 'count':
                d = next(d for d in bad['details'] if d['entity']['path'] == 'rack/servers[4]/host')
                d['properties']['configured_gpu_count']['value'] = 1
            elif mutation == 'duplicate': bad['components'].append(next(d for d in bad['components'] if api.known(d,'component_kind') == 'gpu_package'))
            else:
                d = next(d for d in bad['components'] if api.known(d,'component_kind') == 'gpu_package')
                d['properties']['capacity_bytes']['value'] = '-1'
            with self.assertRaises(ValueError, msg=mutation): api.gpu_facts(bad, require_capacity=True)

if __name__ == '__main__': unittest.main()
