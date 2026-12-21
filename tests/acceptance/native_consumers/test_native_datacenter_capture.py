"""Full default datacenter CLI and client qualification with authoring inputs removed."""
from collections import Counter
import csv
from decimal import Decimal
import hashlib
import json
import os
import platform
import shutil
import sys
import unittest
from unittest.mock import patch

from scripts.check_reference_architectures import datacenter_rack_paths, target_pages
from tests.acceptance.native_consumers.support import (
    ROOT, captured_from_seal, evidence_directory, recorded, selected_client_bin, stage_sealed_model,
)

sys.path.insert(0, str(ROOT / 'python/computwin_topology/src'))
from computwin_topology import gpu_facts, known
from computwin_topology.target import TargetSession

BIN = selected_client_bin()
OWNER = 'DC/HALL/compute_budget/rows[0]/row/computes[0]/unit'


class NativeDatacenterCapture(unittest.TestCase):
    def assert_sealed_datacenter(self, model, sealed, inspected, evidence, without_hdl, racks,
                                 rack_placements):
        leaves = (racks + 7) // 8
        cable_lengths = {1000: 32 * racks, 3000: 16 * racks, 6000: 128 * leaves}
        physical_cables = sum(cable_lengths.values())
        self.assertEqual(inspected['evidence_level'], 'diagnostic_only')
        quantities = {
            'racks': racks + 4 * leaves,
            'computes': 8 * racks,
            'switches': racks + 4 * leaves,
            'panels': racks + 2 * leaves,
            'cables': physical_cables,
            'connectors': 2 * physical_cables,
            'transceivers': 16 * racks + 192 * leaves,
            'device_rack_placements': rack_placements,
            'internal_topology.logical_links': 64 * racks,
        }
        self.assertEqual({key: inspected['inventory'][key] for key in quantities}, quantities)
        configs = inspected['producer_facts']['link_configurations']
        self.assertEqual(len(configs), len(cable_lengths))
        self.assertEqual({
            (config['mode'], config['rate_bps'], config['length_nm']): int(config['count'])
            for config in configs
        }, {('eth400', 400_000_000_000, mm * 1_000_000): count
            for mm, count in cable_lengths.items()})

        # The authored optic connector/capacity splits and the configured
        # internal link length are also checked in native_datacenter_full.
        compute_paths = {f'{rack}/computers[{node}]/unit'
                         for rack in datacenter_rack_paths(racks) for node in range(8)}
        with patch.dict(os.environ, {'COMPUTWIN_YOSYS': without_hdl['COMPUTWIN_YOSYS']}):
            target = TargetSession(model, executable=str(BIN / 'computwin'), timeout=90, frozen=True)
        with target:
            def query(operation, arguments):
                reply = target.query(operation, **arguments)
                self.assertEqual(reply['source']['uri'], model.resolve().as_uri())
                self.assertEqual(reply['source']['sha256'], 'sha256:' + sealed[model.name])
                return reply

            devices = list(target_pages(query, 'list', {
                'kinds': ['device'], 'include_properties': True, 'properties': ['node_kind'],
            }, 256))
            self.assertEqual(len(devices), quantities['computes'] + quantities['switches'])
            self.assertEqual({row['entity']['path'] for row in devices
                              if known(row, 'node_kind') == 'compute'}, compute_paths)
            components = target_pages(query, 'list', {
                'kinds': ['internal_component'], 'include_properties': True,
                'properties': ['component_kind'],
            }, 256)
            gpus = Counter((row['entity']['owner_path'], row['entity']['component_id'])
                           for row in components if known(row, 'component_kind') == 'gpu_package')
            self.assertEqual(gpus, Counter((path, f'gpus[{index}]/chip')
                                           for path in compute_paths for index in range(8)))

            routes, internal = {}, set()
            for row in devices:
                entity = row['entity']
                is_compute = entity['path'] in compute_paths
                nic_ports, device_links = [], set()
                for relation in target_pages(query, 'connections', {
                    'entity': entity, 'direction': 'both', 'include_internal_ports': is_compute,
                }, 256):
                    if relation['kind'] == 'fabric_link':
                        segments = relation['segment_cable_ids']
                        self.assertEqual(routes.setdefault(relation['id'], segments), segments)
                        nic_ports.extend(endpoint['path'] for endpoint in (relation['from'], relation['to'])
                                         if endpoint['device_path'] == entity['path'])
                    elif relation['kind'] == 'logical_internal_link':
                        self.assertEqual(relation['physical_realization'], 'unknown')
                        self.assertNotIn(relation['id'], device_links)
                        device_links.add(relation['id'])
                        internal.add(relation['id'])
                if is_compute:
                    self.assertCountEqual(nic_ports, [f'{entity["path"]}/nic{index}' for index in range(2)])
                    self.assertEqual(len(device_links), 8)
            self.assertEqual(len(internal), 64 * racks)
            self.assertEqual(Counter(map(len, routes.values())), {3: 16 * racks, 1: 128 * leaves})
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
        self.assertEqual(len(rows), physical_cables)
        self.assertEqual(Counter(Decimal(row['length_m']) * 1000 for row in rows), cable_lengths)
        self.assertEqual({row['cable_id'] for row in rows},
                         {segment for route in routes.values() for segment in route})

    def test_default_181_racks_and_source_free_selected_rack_inventory(self):
        evidence = evidence_directory('racktwin-native-datacenter-capture-')
        print(f'Datacenter evidence: {evidence}', flush=True)
        # Retain a useful disk-pressure diagnostic before creating a full graph.
        free = shutil.disk_usage(evidence).free
        self.assertGreater(free, 2 * 1024**3, 'full graph qualification requires 2GiB free scratch')
        source = evidence / 'source'
        hashes = {}
        for relative in ('examples/designs/datacenter', 'libraries/topologies'):
            shutil.copytree(ROOT / relative, source / relative)
            for original in (ROOT / relative).rglob('*'):
                if original.is_file():
                    path = original.relative_to(ROOT)
                    expected = hashlib.sha256(original.read_bytes()).hexdigest()
                    self.assertEqual(hashlib.sha256((source / path).read_bytes()).hexdigest(), expected)
                    hashes[str(path)] = expected
        provenance = {
            'scope': 'default-181-datacenter-diagnostic-only',
            'source_sha256': hashes,
            'copied_source_root': str(source),
            'manifest_rewritten': False,
            'initial_free_bytes': free,
            'binary_sha256': {name: hashlib.sha256((BIN / name).read_bytes()).hexdigest()
                              for name in ('computwin',)},
            'runner': {'platform': platform.platform(), 'logical_cpus': os.cpu_count()},
        }
        (evidence / 'provenance.json').write_text(json.dumps(provenance, indent=2))
        validated = recorded([BIN / 'computwin', 'validate',
                              ROOT / 'examples/designs/datacenter/design.v', '--format', 'json'],
                             evidence, 'validate', cwd=ROOT, timeout=300)
        self.assertEqual(validated.returncode, 0, validated.stderr)
        graph = evidence / 'native.graph'
        built = recorded([BIN / 'computwin', 'build',
                          source / 'examples/designs/datacenter/design.v', '-o', graph],
                         evidence, 'build', cwd=ROOT, timeout=300)
        self.assertEqual(built.returncode, 0, built.stderr)
        model, sealed = stage_sealed_model(graph)
        self.assertEqual(model.name, 'model.sqlite')
        model_bytes = model.stat().st_size
        (evidence / 'model-size.json').write_text(json.dumps({
            'bytes': model_bytes, 'worker_input_limit_bytes': 64 * 1024**2,
            'over_limit_bytes': max(0, model_bytes - 64 * 1024**2),
            'note': 'Observed artifact size; worker admission remains authoritative.'
        }, indent=2))
        inspected = recorded([BIN / 'computwin', 'inspect', model], evidence, 'inspect-with-sources',
                             cwd=evidence, timeout=300)
        self.assertEqual(inspected.returncode, 0, inspected.stderr)
        persisted = json.loads(inspected.stdout)
        # Evidence paths are relative to the authored project's directory.
        project = source / 'examples/designs/datacenter'
        captured_inputs = [(project / item['path']).resolve()
                           for item in persisted['sources']]
        self.assertTrue(captured_inputs)
        self.assertTrue(all(path.is_relative_to(source.resolve()) for path in captured_inputs))
        for path, item in zip(captured_inputs, persisted['sources']):
            self.assertTrue(path.is_file(), str(path))
            self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), item['sha256'])
        shutil.rmtree(source)
        self.assertFalse(source.exists())
        self.assertTrue(all(not path.exists() for path in captured_inputs))
        without_hdl = dict(os.environ, COMPUTWIN_YOSYS='/nonexistent/disabled-yosys')
        inspected = recorded([BIN / 'computwin', 'inspect', model], evidence, 'inspect',
                             cwd=evidence, env=without_hdl, timeout=300)
        self.assertEqual(inspected.returncode, 0, inspected.stderr)
        self.assertEqual(json.loads(inspected.stdout), persisted)
        self.assert_sealed_datacenter(model, sealed, persisted, evidence, without_hdl,
                                      racks=181, rack_placements=1948)
        gpus = self.assert_selected_rack_capture(model, sealed, evidence, without_hdl)
        summary = {'status': 'passed', 'authority': persisted['evidence_level'], 'compute_racks': 181,
                   'computers': 1448, 'gpus': 11584, 'nics': 2896, 'physical_cables': 11632,
                   'selected_owner': OWNER, 'selected_devices': 9, 'selected_gpus': gpus,
                   'authoring_sources_removed': not source.exists()}
        (evidence / 'summary.json').write_text(json.dumps(summary, indent=2))
        print(json.dumps(summary), flush=True)

    def assert_selected_rack_capture(self, model, sealed, evidence, without_hdl):
        bundle = evidence / 'bundle'
        (bundle / 'bin').mkdir(parents=True)
        (bundle / 'share/computwin').mkdir(parents=True)
        for name in ('computwin',):
            (bundle / 'bin' / name).symlink_to(BIN / name)
        out = evidence / 'capture.json'
        captured = recorded(['node', ROOT / 'scripts/capture_machine.mjs', '--bundle', bundle,
                             '--machine', model, '--root', evidence,
                             '--owner', OWNER, '--scratch', evidence / 'scratch', '--out', out,
                             '--kind', 'rack', '--include-components'],
                            evidence, 'capture', cwd=ROOT, env=without_hdl, timeout=300)
        self.assertEqual(captured.returncode, 0, captured.stderr)
        capture = captured_from_seal(model, sealed, out)
        computers = {f'{OWNER}/computers[{i}]/unit' for i in range(8)}
        self.assertEqual({detail['entity']['path'] for detail in capture['details']},
                         computers | {f'{OWNER}/switching'})
        self.assertEqual(len(capture['details']), 9)
        self.assertEqual(Counter(known(detail, 'component_kind') for detail in capture['components']),
                         {'gpu_package': 64})
        self.assertEqual({(detail['entity']['owner_path'], detail['entity']['component_id'])
                          for detail in capture['components']},
                         {(computer, f'gpus[{gpu}]/chip') for computer in computers for gpu in range(8)})
        gpus = gpu_facts(capture)
        self.assertEqual(len(gpus), 64)
        self.assertTrue(all(gpu['capacity_bytes'] is None for gpu in gpus))
        for detail in capture['details'] + capture['components']:
            self.assertIsNone(known(detail, 'configured_hostname'))
            self.assertIsNone(known(detail, 'configured_cuda_ordinal'))
        self.assertEqual(capture['coverage']['runtime'], 'not_observed')
        self.assertEqual(capture['calls'][-1]['tool'], 'computwin_release_machine')
        self.assertEqual(list((evidence / 'scratch').iterdir()), [])
        return len(gpus)


if __name__ == '__main__':
    unittest.main()
