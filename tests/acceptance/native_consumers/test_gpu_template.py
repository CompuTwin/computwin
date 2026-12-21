"""Native missing GPU facts fail closed; authored GPU facts support clients."""
import json
import os
import shutil
import subprocess
import sys
import unittest

from tests.acceptance.native_consumers.test_cpu_template import ROOT, UNKNOWN_KEYS, capture_machine
from tests.acceptance.native_consumers.test_mpi_mapping import SOURCE
from tests.acceptance.native_consumers.support import (
    compile_mapping, evidence_directory, recorded, selected_client_bin,
)

sys.path.insert(0, str(ROOT / "python/computwin_topology/src"))
from computwin_topology import topology  # noqa: E402
from computwin_topology.target import TargetSession
from examples.workloads import plan_llm

MODEL = ROOT / "examples/llm-topology/model-70b.json"
CONNECTED = ROOT / "contracts/topology/examples/gpu-capture.json"
ONE_RACK_OWNER = "DC/HALL/ROW_0/RACK_0"
INFERENCE_MODEL = ROOT / "examples/llm-topology/model-405b.json"


class NativeGpuFillIn(unittest.TestCase):
    def native_capture(self, project, *, owner='rack', remove_gpu_count=False,
                       include_components=True, kind='nvl'):
        from tests.acceptance.native_consumers.native_gpu_support import (
            build_native_gpu_project, capture_native_gpu_project)
        directory = evidence_directory('racktwin-native-gpu-template-')
        built, graph, source = build_native_gpu_project(
            project, directory, remove_gpu_count=remove_gpu_count)
        self.assertEqual(built.returncode, 0, built.stderr)
        inputs = json.loads((directory / 'project-inputs.json').read_text())
        shutil.rmtree(source)
        captured, out = capture_native_gpu_project(
            graph, owner=owner, include_components=include_components, kind=kind)
        self.assertEqual(captured.returncode, 0, captured.stderr)
        capture = json.loads(out.read_text())
        self.assertEqual(capture['coverage']['runtime'], 'not_observed')
        self.assertEqual(capture['calls'][-1]['tool'], 'computwin_release_machine')
        model = directory / 'detached.graph/model.sqlite'
        self.assertEqual(capture['source']['uri'], model.resolve().as_uri())
        return capture, out, model, inputs

    def assert_native_refusal(self, capture, out, *reason_parts):
        from tests.acceptance.native_consumers.native_gpu_support import infer_native_gpu_capture
        output = out.parent / 'launch-mapping.json'
        inferred = infer_native_gpu_capture(out, output)
        self.assertEqual(inferred.returncode, 2, inferred.stderr)
        payload = json.loads(inferred.stdout)
        self.assertEqual(payload['status'], 'unsupported')
        for part in reason_parts:
            self.assertIn(part, payload['reason'])
        self.assertFalse(output.exists())

    def test_native_fill_in_gpu_node_reports_missing_count_without_writing_a_plan(self):
        from tests.acceptance.native_consumers.native_gpu_support import assert_native_provenance
        entity = 'Lab/FillIn/node0/accelerator'
        capture, out, model, inputs = self.native_capture(
            'fill-in-gpu-node', owner=entity, kind='device')
        self.assertEqual(capture['strategy'], 'device')
        self.assertEqual(capture['scope'], {'owner': entity})
        self.assertEqual(len(capture['details']), 1)
        self.assertEqual(capture['details'][0]['properties']['rack_id']['state'], 'unknown')
        self.assert_native_refusal(capture, out, 'configured_gpu_count', entity,
                                   capture['source']['uri'])
        detail = next(d for d in capture['details'] if d['entity']['path'] == entity)
        specs = json.loads((ROOT / 'specifications/configured/machine-templates.json').read_text())
        spec = next(s for s in specs['components']
                    if s['id'] == 'configured.fill-in.compute-boundary.v1')
        assert_native_provenance(self, detail, model, inputs, spec['id'], spec['source'])

    def test_native_known_facts_design_plans_without_inference(self):
        from collections import Counter
        from tests.acceptance.native_consumers.native_gpu_support import (
            KNOWN_GPU_PROJECT, infer_native_gpu_capture, assert_native_provenance)
        capture, out, model, inputs = self.native_capture(KNOWN_GPU_PROJECT)
        output = out.parent / 'launch-mapping.json'
        inferred = infer_native_gpu_capture(out, output)
        self.assertEqual(inferred.returncode, 0, inferred.stderr)
        payload = json.loads(inferred.stdout)
        self.assertEqual(payload['status'], 'planned')
        ranks = json.loads(output.read_text())['ranks']
        expected = {(f'rack/servers[{server}]/host',
                     f'hardware/sockets[{socket}]/socket/with_gpu/gpu'): socket
                    for server in range(4, 8) for socket in range(2)}
        self.assertEqual(len(ranks), 8)
        self.assertEqual({(r['owner_path'], r['component_id']):
                          (r['cuda_ordinal'], r['capacity_bytes']) for r in ranks},
                         {identity: (socket, (40 if socket == 0 else 80) * 1024**3)
                          for identity, socket in expected.items()})
        self.assertEqual(Counter(r['capacity_bytes'] for r in ranks),
                         {40 * 1024**3: 4, 80 * 1024**3: 4})
        self.assertTrue(all(r['host'] is None for r in ranks))
        specs = json.loads((ROOT / 'specifications/configured/illustrative-gpu-capacity.json').read_text())
        spec = next(s for s in specs['components'] if s['kind'] == 'gpu_package')
        detail = next(d for d in capture['components']
                      if (d['entity']['owner_path'], d['entity']['component_id']) in expected)
        assert_native_provenance(self, detail, model, inputs, spec['id'], spec['source'])

    def test_native_removed_gpu_count_refuses_without_writing_a_plan(self):
        from tests.acceptance.native_consumers.native_gpu_support import KNOWN_GPU_PROJECT
        capture, out, _, _ = self.native_capture(KNOWN_GPU_PROJECT, remove_gpu_count=True)
        self.assert_native_refusal(capture, out, 'configured_gpu_count',
                                   'rack/servers[0]/host', capture['source']['uri'])

    def test_native_missing_components_refuses_without_writing_a_plan(self):
        from tests.acceptance.native_consumers.native_gpu_support import KNOWN_GPU_PROJECT
        capture, out, _, _ = self.native_capture(KNOWN_GPU_PROJECT, include_components=False)
        self.assertNotIn('components', capture)
        self.assertFalse(any(c['tool'] == 'computwin_list_components' and
                             c['request'].get('kinds') == ['internal_component']
                             for c in capture['calls']))
        self.assert_native_refusal(capture, out, '--include-components')

    def test_native_fill_in_devices_preserve_unknown_inventory_without_writing_a_plan(self):
        # The native placeholders have no authored rack membership. Capture each
        # exact device instead of manufacturing a rack from its path spelling.
        owners = set()
        for node in range(2):
            owner = f'Lab/FillIn/node{node}/accelerator'
            capture, out, _, _ = self.native_capture(
                'fill-in-gpu-node', owner=owner, kind='device')
            self.assertEqual(capture['strategy'], 'device')
            self.assertEqual(capture['scope']['owner'], owner)
            self.assertTrue(capture['source']['uri'].endswith('/detached.graph/model.sqlite'))
            self.assertEqual(capture['components'], [])
            self.assertEqual(capture['connections'], [])
            tools = [call['tool'] for call in capture['calls']]
            self.assertIn('computwin_resolve_machine', tools)
            self.assertIn('computwin_query_connections', tools)
            self.assertEqual(tools[-1], 'computwin_release_machine')
            self.assertEqual(len(capture['details']), 1)
            detail = capture['details'][0]
            self.assertEqual(detail['entity']['path'], owner)
            self.assertEqual(detail['properties']['node_kind']['value'], 'compute')
            self.assertEqual(detail['properties']['rack_id']['state'], 'unknown')
            for key, prop in detail['properties'].items():
                if isinstance(prop, dict) and ('distance' in key or key in UNKNOWN_KEYS):
                    self.assertNotEqual(prop.get('state'), 'known', key)
                    self.assertNotIn('value', prop)
            owners.add(owner)
            self.assert_native_refusal(capture, out, 'configured_gpu_count', owner,
                                       capture['source']['uri'])
        self.assertEqual(len(owners), 2)

    def test_launch_mapping_lists_ranks_that_share_a_captured_nvlink_domain(self):
        capture = json.loads(CONNECTED.read_text())
        self.assertIn("connections", capture)
        model = json.loads((ROOT / "examples/llm-topology/model-405b.json").read_text())
        plan = plan_llm(capture, {}, model, "inference")
        self.assertEqual(plan["status"], "planned")
        domains, _links = topology(capture)
        component_domain = {}
        for index, domain in enumerate(domains):
            for unit in domain:
                component_domain[(unit["owner_path"], unit["component_id"])] = index
        ranks = plan["launch_mapping"]["ranks"]
        self.assertGreater(len(ranks), 1)
        shared = False
        for rank in ranks:
            domain = component_domain[(rank["owner_path"], rank["component_id"])]
            others = sorted(other["rank"] for other in ranks
                            if component_domain[(other["owner_path"], other["component_id"])] == domain and other["rank"] != rank["rank"])
            self.assertIn("nvlink_domain", rank)
            self.assertIn("shares_nvlink_domain_with", rank)
            self.assertEqual(rank["nvlink_domain"], domain)
            self.assertEqual(rank["shares_nvlink_domain_with"], others)
            shared = shared or bool(others)
        self.assertTrue(shared, "a connected capture must report ranks that share an NVLink domain")

    def test_c_program_reads_launch_mapping_and_does_not_assign_cuda_devices(self):
        self.assertTrue(SOURCE.is_file(), f"missing C/MPI program {SOURCE}")
        out = CONNECTED
        output = evidence_directory('racktwin-authored-gpu-')
        mapping_path = output / "launch-mapping.json"
        inferred = subprocess.run(
            [sys.executable, "-m", "examples.workloads", "infer", str(out),
             "--mode", "inference", "--model", str(MODEL), "--launch-map", str(mapping_path)],
            cwd=ROOT, capture_output=True, text=True,
            env={**os.environ, "PYTHONPATH": str(ROOT / "python/computwin_topology/src")},
        )
        self.assertEqual(inferred.returncode, 0, inferred.stderr)
        mapping = json.loads(mapping_path.read_text())
        launcher = shutil.which("mpirun")
        self.assertIsNotNone(launcher, "mpirun is required")
        binary = compile_mapping(output)
        ran = recorded(
            [launcher, "--oversubscribe", "--bind-to", "none", "-n", str(len(mapping["ranks"])),
             str(binary), str(mapping_path)],
            output, 'mpi-run', timeout=60)
        self.assertEqual(ran.returncode, 0, ran.stderr)
        report = json.loads(ran.stdout)
        self.assertEqual(report["status"], "ok")
        self.assertEqual(report["device_assignment"], "not_performed")
        self.assertEqual(report["target_performance"], "not_measured")
        self.assertEqual(report["ranks"], mapping["ranks"])
        self.assertEqual({rank["cuda_ordinal"] for rank in report["ranks"]}, {0, 1})
        self.assertEqual(len({rank["nvlink_domain"] for rank in report["ranks"]}), 1)
        # The public v1 identity is enforced by the independent C consumer.
        for fault in ('missing_component', 'duplicate_component', 'other_format_version'):
            forged = json.loads(json.dumps(mapping))
            if fault == 'missing_component':
                del forged['ranks'][0]['component_id']
            elif fault == 'duplicate_component':
                for key in ('owner_path', 'component_id'):
                    forged['ranks'][1][key] = forged['ranks'][0][key]
            else:
                forged['format'] = 'computwin-launch-mapping-v2'
            invalid = output / f'{fault}.json'
            invalid.write_text(json.dumps(forged))
            refused = recorded([str(binary), '--inspect', str(invalid)], output,
                               f'c-{fault}', timeout=60)
            self.assertNotEqual(refused.returncode, 0, fault)


    def test_native_nvl_reference_rack_plans_authored_counts_and_refuses_omissions(self):
        from collections import Counter
        from tests.acceptance.native_consumers.native_gpu_support import infer_native_gpu_capture
        capture, out, model, _ = self.native_capture(
            'nvl72-one-rack', owner=ONE_RACK_OWNER)
        self.assertTrue(capture['source']['uri'].endswith('/detached.graph/model.sqlite'))
        self.assertIn('computwin_query_connections', [call['tool'] for call in capture['calls']])
        logical = [relation for relation in capture['connections']
                   if relation['kind'] == 'logical_internal_link']
        expected_links = {f'{ONE_RACK_OWNER}/gpus[{gpu}]/trays[{tray}]/ordinals[{ordinal}]/link'
                          for gpu in range(72) for tray in range(9) for ordinal in range(2)}
        # Per-device queries report each bidirectional link at both endpoints.
        self.assertEqual(Counter(relation['id'] for relation in logical),
                         {identity: 2 for identity in expected_links})
        by_id = {}
        for relation in logical:
            if relation['id'] in by_id:
                self.assertEqual(relation, by_id[relation['id']])
            by_id[relation['id']] = relation
        self.assertTrue(all(relation['mode']['protocol'] == 'nvlink' for relation in logical))
        # Native NVLink incidence is declared, with unknown physical realization;
        # it must not be converted into the retired synthetic copper cables.
        self.assertTrue(all(relation['physical_realization'] == 'unknown' for relation in logical))
        self.assertFalse(any(
            (cable[end].get('port') or {}).get('bank') == 'nvlink_ports'
            for cable in capture['connections'] if cable['kind'] == 'physical_cable'
            for end in ('connector_a', 'connector_b')))
        # FabricDef paths through panels differ from materialized cable segments.
        # The authored loops declare 18*4*2 direct paths and 4*36 panel paths;
        # each panel path is 1m + 15m + 1m, each direct path is 6m.
        lengths = {}
        routes = {}
        with TargetSession(model, executable=selected_client_bin() / 'computwin',
                           timeout=60, frozen=True) as target:
            cables = target.query('list', kinds=['cable'], page_size=1000, include_properties=True)
            self.assertEqual(cables['source'], capture['source'])
            self.assertIsNone(cables['next_cursor'])
            self.assertEqual(cables['total_count'], 576)
            for row in cables['items']:
                name = row['entity']['id']
                self.assertNotIn(name, lengths)
                length = row['properties']['length_m']
                self.assertEqual(length['state'], 'known')
                lengths[name] = length['value']
            devices = target.query('list', kinds=['device'], page_size=1000)
            self.assertIsNone(devices['next_cursor'])
            for row in devices['items']:
                entity = row['entity']
                if '/gb200_tray_' not in entity['path'] and '/LEAF_RACK_0/leaf' not in entity['path']:
                    continue
                links = target.query('connections', entity=entity, direction='both', page_size=1000)
                self.assertIsNone(links['next_cursor'])
                for link in links['items']:
                    if link['kind'] != 'fabric_link':
                        continue
                    segments = frozenset(link['segment_cable_ids'])
                    self.assertEqual(segments, routes.setdefault(link['id'], segments))
            self.assertTrue(target.verify()['verified'])
        self.assertEqual(Counter(sum(lengths[name] for name in segments) for segments in routes.values()),
                         {6: 18*4*2, 17: 4*36})
        expected_segments = [frozenset({f'DC/HALL/ROW_0/trays[{tray}]/planes[{plane}]/faces[{face}]/cable'})
                             for tray in range(18) for plane in range(4) for face in range(2)]
        panel_order = sorted(range(36), key=str)
        for plane in range(4):
            for leaf in range(6):
                for uplink in range(6):
                    position = panel_order.index(leaf*6 + uplink)
                    expected_segments.append(frozenset({
                        f'DC/HALL/PLANE_{plane}/SPINE_ROW/SPINE_RACK_0/leaves[{leaf}]/uplinks[{uplink}]/patch',
                        f'DC/HALL/planes[{plane}]/positions[{position}]/trunk',
                        f'DC/HALL/ROW_0/LEAF_PLANE_{plane}/LEAF_RACK_0/leaves[{leaf}]/uplinks[{uplink}]/patch'}))
        self.assertEqual(Counter(routes.values()), Counter(expected_segments))
        self.assertEqual(sum(len(segments) for segments in routes.values()), 576)
        self.assertEqual(set(lengths), set().union(*expected_segments))
        output = out.parent / 'launch-mapping.json'
        inferred = infer_native_gpu_capture(out, output)
        self.assertEqual(inferred.returncode, 0, inferred.stderr)
        ranks = json.loads(output.read_text())['ranks']
        expected_gpus = {(f'{ONE_RACK_OWNER}/gb200_tray_s{side}_{tray}', f'gpus[{gpu}]/chip')
                         for side, count in ((0, 8), (2, 10))
                         for tray in range(count) for gpu in range(4)}
        self.assertEqual({(rank['owner_path'], rank['component_id']) for rank in ranks}, expected_gpus)
        self.assertEqual(len(ranks), 72)
        self.assertTrue(all(rank['host'] is None and rank['cuda_ordinal'] is None and
                            rank['capacity_bytes'] is None for rank in ranks))
        # Omit the authored count before a fresh build/capture. Existing exact
        # chip inventory must not supply a guessed device count to the planner.
        missing, missing_out, _, _ = self.native_capture(
            'nvl72-one-rack', owner=ONE_RACK_OWNER, remove_gpu_count=True)
        self.assert_native_refusal(missing, missing_out, 'configured_gpu_count',
                                   ONE_RACK_OWNER, missing['source']['uri'])


if __name__ == "__main__":
    unittest.main()
