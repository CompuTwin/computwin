"""Exercise the real C reader without needing one OS process per mapped rank."""
from copy import deepcopy
import json
import sys
import unittest

from tests.acceptance.native_consumers.support import ROOT, compile_mapping, evidence_directory, recorded

sys.path.insert(0, str(ROOT / 'python/computwin_topology/src'))
from computwin_topology import capture_from_facts
from examples.workloads import plan_stencil  # noqa: E402
from examples.workloads import plan_llm
from examples.workloads.stencil import stencil_mapping  # noqa: E402


def launch_mapping(count=1, host='nœud-1'):
    """Plan from exact captured GPU components, never device-count slots.

    One compute device holds `count` explicit GPU packages. Each GPU NVLink port
    is bound and linked to one port of an explicit all-ports forwarding ASIC, so
    every GPU shares one declared NVLink domain. CUDA ordinals stay unknown.
    """
    def known(value): return {'state': 'known', 'value': value}
    device, switch = 'rack.compute', 'rack.nvswitch'
    def fabric(owner, path): return {'kind': 'fabric_port', 'device_path': owner, 'path': path, 'bank': 'nvlink_ports'}
    def binding(owner, component, port, path):
        return {'kind': 'fabric_binding', 'owner_path': owner,
                'internal': {'kind': 'internal_port', 'owner_path': owner, 'component_id': component, 'port': port},
                'fabric_port': fabric(owner, path), 'direction': 'association', 'resources': []}
    connections, components = [], []
    for index in range(count):
        components.append({'entity': {'kind': 'internal_component', 'owner_path': device, 'component_id': f'gpu{index}'},
                           'properties': {'component_kind': known('gpu_package'),
                                          'logical_forwarding': {'state': 'unknown', 'reason': 'not_modeled'}}})
        connections += [binding(device, f'gpu{index}', 'nvlink', f'{device}/nvlink{index}'),
                        binding(switch, 'asic', f'p{index}', f'{switch}/p{index}'),
                        {'kind': 'logical_internal_link', 'id': f'nvlink-{index}', 'owner_path': 'rack',
                         'from': fabric(device, f'{device}/nvlink{index}'), 'to': fabric(switch, f'{switch}/p{index}'),
                         'direction': 'bidirectional', 'mode': {'protocol': 'nvlink'},
                         'physical_realization': 'unknown', 'resources': []}]
    components.append({'entity': {'kind': 'internal_component', 'owner_path': switch, 'component_id': 'asic'},
                       'properties': {'component_kind': known('network_asic'), 'logical_forwarding': known('all_ports')}})
    capture = {'strategy': 'rack', 'scope': {'owner': 'rack'}, 'details': [
        {'entity': {'path': device}, 'properties': {
            'node_kind': known('compute'), 'rack_id': known('rack'),
            'configured_gpu_count': known(count), 'configured_hostname': known(host)}},
        {'entity': {'path': switch}, 'properties': {'node_kind': known('switch'), 'rack_id': known('rack')}}],
        'components': components, 'connections': connections, 'source': {}, 'snapshot': {}, 'coverage': {}}
    model = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
    return plan_llm(capture, {}, model, 'inference', tp=1)['launch_mapping']


def numa_mapping(count=1):
    facts = {'format': 'computwin-numa-facts-v1', 'source_uri': 'configured-test',
             'runtime_observed': False, 'domains': [
                 {'id': f'domain-{index}', 'socket': 'socket', 'owner': 'machine',
                  'cpus': [f'cpu-{index}'], 'memory': [f'memory-{index}']}
                 for index in range(count)]}
    return stencil_mapping(plan_stencil(capture_from_facts(facts), [1, 1, 1]))


class MappingConsumer(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.evidence = evidence_directory('mapping-consumer-')
        cls.binary = compile_mapping(cls.evidence)
        cls.serial = 0

    def run_mapping(self, mapping=None, *, text=None, inspect=False, ensure_ascii=True):
        type(self).serial += 1
        name = f'{self._testMethodName}-{self.serial}'
        path = self.evidence / (name + '.json')
        path.write_text(json.dumps(mapping, ensure_ascii=ensure_ascii) if text is None else text)
        argv = [self.binary, *(['--inspect'] if inspect else []), path]
        return recorded(argv, self.evidence, name, timeout=30)

    def test_launch_mapping_v1_is_read_and_another_version_is_rejected(self):
        current = launch_mapping()
        self.assertEqual(current["format"], "computwin-launch-mapping-v1")
        self.assertEqual(self.run_mapping(current).returncode, 0)
        current["format"] = "computwin-launch-mapping-v2"
        self.assertNotEqual(self.run_mapping(current).returncode, 0)

    def test_unicode_and_escaped_identities_round_trip_in_actual_launch_report(self):
        identities = ['nœud-1', 'node-"quoted"\\path\n\t\r\b\f', 'rack-🧠', 'node-' + '長' * 300, 'node\x00tail']
        for host in identities:
            for escaped in (True, False):
                with self.subTest(host=host, escaped=escaped):
                    result = self.run_mapping(launch_mapping(host=host), ensure_ascii=escaped)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    report = json.loads(result.stdout)
                    self.assertEqual(report['ranks'][0]['host'], host)
                    self.assertEqual(report['device_assignment'], 'not_performed')

    def test_more_than_256_launch_ranks_and_64_peers_are_inspected(self):
        mapping = launch_mapping(257)
        result = self.run_mapping(mapping, inspect=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(result.stdout)
        self.assertEqual(report['status'], 'inspected')
        self.assertEqual(report['rank_count'], 257)
        self.assertEqual(report['execution'], 'not_performed')
        self.assertEqual(report['ranks'], mapping['ranks'])
        self.assertEqual(len(report['ranks'][0]['shares_nvlink_domain_with']), 256)

    def test_stencil_mapping_v1_is_read_and_another_version_is_rejected(self):
        current = numa_mapping()
        self.assertEqual(current['format'], 'computwin-stencil-mapping-v1')
        self.assertEqual(self.run_mapping(current, inspect=True).returncode, 0)
        other = deepcopy(current)
        other['format'] = 'computwin-stencil-mapping-v2'
        rejected = self.run_mapping(other, inspect=True)
        self.assertNotEqual(rejected.returncode, 0)
        self.assertEqual(rejected.stdout, '')

    def test_public_contract_examples_are_consumable_without_python_field_repairs(self):
        for name in ('launch-mapping-v1.json', 'stencil-mapping-v1.json'):
            with self.subTest(example=name):
                mapping = json.loads((ROOT / 'contracts/topology/examples' / name).read_text())
                result = self.run_mapping(mapping, inspect=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                report = json.loads(result.stdout)
                self.assertEqual(report['ranks'], mapping['ranks'])
                self.assertEqual(report['execution'], 'not_performed')

    def test_more_than_256_stencil_ranks_preserve_long_domain_and_socket_identities(self):
        mapping = numa_mapping(257)
        for rank in mapping['ranks']:
            rank['configured_domain'] += '-"域"\\\n' + 'x' * 300
            rank['configured_socket'] = 'sœcket\x00suffix' + 'y' * 300
        result = self.run_mapping(mapping, inspect=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(result.stdout)
        self.assertEqual(report['status'], 'inspected')
        self.assertEqual(report['rank_count'], 257)
        self.assertEqual(report['ranks'], mapping['ranks'])
        self.assertEqual(len(report['ranks'][0]['shares_socket_with']), 256)

    def test_large_mapping_without_inspection_reaches_the_real_world_size_check(self):
        for mapping in (launch_mapping(257), numa_mapping(257)):
            with self.subTest(format=mapping['format']):
                result = self.run_mapping(mapping)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('MPI process count must equal', result.stderr)
                self.assertNotIn('mapping program limit', result.stderr)
                self.assertEqual(result.stdout, '')

    def test_malformed_json_and_non_integral_rank_fields_do_not_report_success(self):
        valid = launch_mapping()
        encoded = json.dumps(valid)
        texts = [encoded + ' trailing', '{"format":',
                 encoded.replace(json.dumps('nœud-1'), r'"node\q"'),
                 encoded.replace(json.dumps('nœud-1'), r'"node\ud800"')]
        for field, value in (('rank', 0.5), ('rank', True), ('rank', 2**63),
                             ('host', 17), ('cuda_ordinal', -1), ('nvlink_domain', -1)):
            invalid = deepcopy(valid)
            invalid['ranks'][0][field] = value
            texts.append(json.dumps(invalid))
        for text in texts:
            with self.subTest(text=text):
                result = self.run_mapping(text=text)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, '')

    def test_invalid_peer_references_and_impossible_dimensions_are_explicit(self):
        bad_peer = launch_mapping(2)
        bad_peer['ranks'][0]['shares_nvlink_domain_with'] = [2]
        bad_grid = numa_mapping()
        bad_grid['process_grid'] = [2**30, 2**30, 2**30]
        bad_local = numa_mapping()
        bad_local['local_shape'] = [0, 1, 1]
        for mapping in (bad_peer, bad_grid, bad_local):
            with self.subTest(mapping=mapping['format']):
                result = self.run_mapping(mapping, inspect=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, '')
