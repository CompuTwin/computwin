"""Commands derived from a launch mapping. Nothing here starts a server."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from examples.workloads.launch import launch_commands


def _rank(rank, tensor_rank, ordinal, peers):
    return {
        'rank': rank, 'replica': 0, 'tensor_rank': tensor_rank, 'host': 'gpu-a',
        'cuda_ordinal': ordinal, 'rack_id': 'rack', 'owner_path': f'owner-{rank}', 'component_id': 'gpu',
        'nvlink_domain': 0, 'shares_nvlink_domain_with': peers,
    }


class LaunchCommands(unittest.TestCase):
    def test_rejects_another_launch_mapping_version(self):
        mapping = {"format": "computwin-launch-mapping-v2", "ranks": [_rank(0, 0, 0, [])]}
        with self.assertRaisesRegex(ValueError, "computwin-launch-mapping-v1"):
            launch_commands(mapping, "model")

    def test_connected_replica_with_ordinals_emits_tensor_parallel_commands(self):
        mapping = {
            'format': 'computwin-launch-mapping-v1',
            'ranks': [_rank(0, 0, 0, [1]), _rank(1, 1, 1, [0])],
        }
        commands = launch_commands(mapping, 'models/weights.gguf')
        self.assertEqual(commands.get('format'), 'computwin-launch-commands-v1')
        self.assertIs(commands.get('executed'), False)
        self.assertEqual(len(commands.get('replicas') or []), 1)
        replica = (commands.get('replicas') or [{}])[0]
        self.assertEqual(replica['vllm'], [
            'vllm', 'serve', 'models/weights.gguf',
            '--tensor-parallel-size', '2',
            '--pipeline-parallel-size', '1',
            '--device-ids', '0,1',
            '--distributed-executor-backend', 'mp', '--port', '8000',
        ])
        self.assertEqual(replica['llama_cpp'], [
            'llama-server', '-m', 'models/weights.gguf',
            '-sm', 'tensor', '-fa', 'on', '-ctk', 'f16', '-ctv', 'f16',
            '-dev', 'CUDA0,CUDA1',
            '--port', '8000',
        ])
        rendered = ' '.join(replica['vllm'] + replica['llama_cpp'])
        for forbidden in ('-ts', '--tensor-split', '--rpc', '--numa', 'numactl',
                          '--gpu-memory-utilization', 'CUDA_VISIBLE_DEVICES',
                          '--master-addr', '--enable-expert-parallel', '-sm layer'):
            self.assertNotIn(forbidden, rendered)

    def test_same_host_gpu_cannot_be_assigned_across_replicas(self):
        first = _rank(0, 0, 0, [])
        second = _rank(1, 0, 0, [])
        second.update(replica=1, nvlink_domain=1)
        with self.assertRaisesRegex(ValueError, 'identity|ordinal'):
            launch_commands({'format': 'computwin-launch-mapping-v1', 'ranks': [first, second]}, 'model')

    def test_missing_ordinals_report_unsupported_instead_of_a_ready_command(self):
        mapping = {
            'format': 'computwin-launch-mapping-v1',
            'ranks': [_rank(0, 0, None, [1]), _rank(1, 1, None, [0])],
        }
        replica = launch_commands(mapping, 'models/weights.gguf')['replicas'][0]
        self.assertEqual(replica['status'], 'unsupported')
        self.assertIsNone(replica['vllm'])
        self.assertIsNone(replica['llama_cpp'])
        self.assertEqual(replica['missing_inputs'], [
            {'rank': 0, 'field': 'cuda_ordinal'}, {'rank': 1, 'field': 'cuda_ordinal'}])

    def test_single_device_replica_uses_split_mode_none(self):
        mapping = {
            'format': 'computwin-launch-mapping-v1',
            'ranks': [_rank(0, 0, 0, [])],
        }
        replica = launch_commands(mapping, 'models/weights.gguf')['replicas'][0]
        self.assertEqual(replica['vllm'], [
            'vllm', 'serve', 'models/weights.gguf',
            '--tensor-parallel-size', '1',
            '--pipeline-parallel-size', '1',
            '--device-ids', '0', '--distributed-executor-backend', 'mp', '--port', '8000',
        ])
        self.assertEqual(replica['llama_cpp'], [
            'llama-server', '-m', 'models/weights.gguf', '-sm', 'none', '-dev', 'CUDA0', '--port', '8000',
        ])

    def test_single_known_ordinal_adds_one_device(self):
        mapping = {
            'format': 'computwin-launch-mapping-v1',
            'ranks': [_rank(0, 0, 3, [])],
        }
        replica = launch_commands(mapping, 'models/weights.gguf')['replicas'][0]
        self.assertEqual(replica['vllm'][replica['vllm'].index('--device-ids') + 1], '3')
        self.assertEqual(replica['llama_cpp'][replica['llama_cpp'].index('-dev') + 1], 'CUDA3')
        self.assertEqual(replica['llama_cpp'][3:5], ['-sm', 'none'])

    def test_each_replica_keeps_its_own_server(self):
        first = _rank(0, 0, 0, [1])
        second = _rank(1, 1, 1, [0])
        third = _rank(2, 0, 2, [])
        third['replica'] = 1
        third['nvlink_domain'] = 1
        mapping = {'format': 'computwin-launch-mapping-v1', 'ranks': [first, second, third]}
        commands = launch_commands(mapping, 'model')
        self.assertEqual([item['replica'] for item in commands['replicas']], [0, 1])
        self.assertEqual(commands['replicas'][0]['vllm'], [
            'vllm', 'serve', 'model',
            '--tensor-parallel-size', '2',
            '--pipeline-parallel-size', '1',
            '--device-ids', '0,1',
            '--distributed-executor-backend', 'mp', '--port', '8000',
        ])
        self.assertEqual(commands['replicas'][1]['llama_cpp'], [
            'llama-server', '-m', 'model', '-sm', 'none', '-dev', 'CUDA2', '--port', '8001',
        ])
        replica = commands['replicas'][1]
        self.assertEqual(replica['vllm'][replica['vllm'].index('--device-ids') + 1], '2')

    def test_unequal_configured_memory_weights_llama_cpp_tensor_split(self):
        larger = _rank(0, 0, 0, [1])
        smaller = _rank(1, 1, 1, [0])
        larger['capacity_bytes'] = 80000000000
        smaller['capacity_bytes'] = 40000000000
        mapping = {'format': 'computwin-launch-mapping-v1', 'ranks': [smaller, larger]}
        replica = launch_commands(mapping, 'model')['replicas'][0]
        self.assertEqual(replica['llama_cpp'][replica['llama_cpp'].index('-ts') + 1], '80000000000,40000000000')
        self.assertEqual(replica['vllm'][replica['vllm'].index('--device-ids') + 1], '0,1')
        self.assertNotIn('-ts', replica['vllm'])

    def test_distinct_hosts_are_reported_without_an_invented_address(self):
        first = _rank(0, 0, 0, [1])
        second = _rank(1, 1, 1, [0])
        first['host'] = 'gpu-a'
        second['host'] = 'gpu-b'
        replica = launch_commands(
            {'format': 'computwin-launch-mapping-v1', 'ranks': [second, first]}, 'model')['replicas'][0]
        self.assertEqual(replica.get('hosts'), ['gpu-a', 'gpu-b'])
        self.assertEqual(replica['status'], 'unsupported')
        self.assertIn('multi-host', replica['reason'])
        self.assertIsNone(replica['vllm'])
        self.assertIsNone(replica['llama_cpp'])

    def test_one_shared_host_selects_the_multiprocessing_backend(self):
        first = _rank(0, 0, 0, [1])
        second = _rank(1, 1, 1, [0])
        first['host'] = second['host'] = 'gpu-a'
        replica = launch_commands(
            {'format': 'computwin-launch-mapping-v1', 'ranks': [first, second]}, 'model')['replicas'][0]
        self.assertEqual(replica['hosts'], ['gpu-a', 'gpu-a'])
        self.assertEqual(replica['vllm'][replica['vllm'].index('--distributed-executor-backend') + 1], 'mp')

    def test_a_replica_that_crosses_nvlink_domains_is_rejected(self):
        first = _rank(0, 0, 0, [])
        second = _rank(1, 1, 1, [])
        second['nvlink_domain'] = 1
        mapping = {'format': 'computwin-launch-mapping-v1', 'ranks': [first, second]}
        with self.assertRaisesRegex(ValueError, 'nvlink'):
            launch_commands(mapping, 'model')

    def test_repeated_ordinals_in_one_replica_are_rejected(self):
        first = _rank(0, 0, 0, [1])
        second = _rank(1, 1, 0, [0])
        mapping = {'format': 'computwin-launch-mapping-v1', 'ranks': [first, second]}
        with self.assertRaisesRegex(ValueError, 'ordinal'):
            launch_commands(mapping, 'model')

    def test_a_negative_ordinal_is_rejected(self):
        mapping = {'format': 'computwin-launch-mapping-v1', 'ranks': [_rank(0, 0, -1, [])]}
        with self.assertRaisesRegex(ValueError, 'ordinal'):
            launch_commands(mapping, 'model')

    def test_tensor_ranks_cover_every_position_in_the_replica(self):
        first = _rank(0, 0, 0, [1])
        second = _rank(1, 2, 1, [0])
        mapping = {'format': 'computwin-launch-mapping-v1', 'ranks': [first, second]}
        with self.assertRaisesRegex(ValueError, 'tensor_rank'):
            launch_commands(mapping, 'model')
        second['tensor_rank'] = '1'
        with self.assertRaisesRegex(ValueError, 'tensor_rank'):
            launch_commands(mapping, 'model')

    def test_one_missing_ordinal_does_not_present_an_incomplete_command_as_ready(self):
        first = _rank(0, 0, 0, [1])
        second = _rank(1, 1, None, [0])
        first['capacity_bytes'] = 80000000000
        second['capacity_bytes'] = 40000000000
        replica = launch_commands(
            {'format': 'computwin-launch-mapping-v1', 'ranks': [first, second]}, 'model')['replicas'][0]
        self.assertEqual(replica['status'], 'unsupported')
        self.assertEqual(replica['missing_inputs'], [{'rank': 1, 'field': 'cuda_ordinal'}])
        self.assertIsNone(replica['vllm'])
        self.assertIsNone(replica['llama_cpp'])

    def test_equal_or_unknown_memory_omits_tensor_split(self):
        for memories in ((80000000000, 80000000000), (80000000000, None), (None, None)):
            ranks = [_rank(0, 0, 0, [1]), _rank(1, 1, 1, [0])]
            for rank, memory in zip(ranks, memories):
                if memory is not None:
                    rank['capacity_bytes'] = memory
            replica = launch_commands(
                {'format': 'computwin-launch-mapping-v1', 'ranks': ranks}, 'model')['replicas'][0]
            with self.subTest(memories=memories):
                self.assertNotIn('-ts', replica['llama_cpp'])
                self.assertNotIn('--tensor-split', replica['vllm'])
                self.assertEqual(replica['llama_cpp'][replica['llama_cpp'].index('-dev') + 1], 'CUDA0,CUDA1')


class LaunchCli(unittest.TestCase):
    def test_launch_prints_one_command_pair_from_a_mapping_file(self):
        mapping = {'format': 'computwin-launch-mapping-v1', 'ranks': [_rank(0, 0, 0, [])]}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'launch-mapping.json'
            path.write_text(json.dumps(mapping))
            result = subprocess.run(
                [sys.executable, '-m', 'examples.workloads', 'launch', str(path),
                 '--model', 'models/weights.gguf'],
                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, '')
        payload = json.loads(result.stdout)
        self.assertFalse(payload['executed'])
        self.assertEqual(payload['replicas'][0]['llama_cpp'], [
            'llama-server', '-m', 'models/weights.gguf', '-sm', 'none', '-dev', 'CUDA0', '--port', '8000',
        ])
        self.assertEqual(payload['replicas'][0]['vllm'][0:3], ['vllm', 'serve', 'models/weights.gguf'])

    def test_launch_requires_a_model_path(self):
        mapping = {'format': 'computwin-launch-mapping-v1', 'ranks': [_rank(0, 0, None, [])]}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'launch-mapping.json'
            path.write_text(json.dumps(mapping))
            result = subprocess.run(
                [sys.executable, '-m', 'examples.workloads', 'launch', str(path)],
                capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, '')
        payload = json.loads(result.stderr)
        self.assertEqual(payload['status'], 'unavailable')
        self.assertIn('model', payload['error'])

    def test_launch_rejects_a_file_that_is_not_a_launch_mapping(self):
        stencil = {'format': 'computwin-stencil-mapping-v1', 'ranks': [_rank(0, 0, None, [])]}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'mapping.json'
            path.write_text(json.dumps(stencil))
            result = subprocess.run(
                [sys.executable, '-m', 'examples.workloads', 'launch', str(path), '--model', 'model'],
                capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, '')
        payload = json.loads(result.stderr)
        self.assertEqual(payload['status'], 'unavailable')
        self.assertIn('computwin-launch-mapping-v1', payload['error'])


ROOT = Path(__file__).resolve().parents[3]


def _device(path, ordinal=None, host=None):
    properties = {
        'node_kind': {'state': 'known', 'value': 'compute'},
        'rack_id': {'state': 'known', 'value': 'rack'},
        'configured_gpu_count': {'state': 'known', 'value': 1},
    }
    if ordinal is not None:
        properties['configured_cuda_ordinal'] = {'state': 'known', 'value': ordinal}
    if host is not None:
        properties['configured_hostname'] = {'state': 'known', 'value': host}
    return {'entity': {'path': path}, 'properties': properties}


def _component(owner, ordinal=None, component='gpu'):
    properties = {'component_kind': {'state':'known','value':'gpu_package'},
                  'logical_forwarding': {'state':'unknown','reason':'not_modeled'}}
    if ordinal is not None:
        properties['configured_cuda_ordinal'] = {'state':'known','value':ordinal}
    return {'entity':{'kind':'internal_component','owner_path':owner,'component_id':component},
            'properties':properties}


def _link(a, b, identity='nvlink-0'):
    ports = [{'kind':'fabric_port','bank':'nvlink_ports','device_path':owner,'path':owner+'/nvlink-'+identity} for owner in (a,b)]
    return [{'kind':'fabric_binding','owner_path':owner,
             'internal':{'kind':'internal_port','owner_path':owner,'component_id':'gpu','port':identity},
             'fabric_port':port,'direction':'association','resources':[]}
            for owner,port in zip((a,b),ports)] + [
                {'kind':'logical_internal_link','id':identity,'owner_path':'rack',
                 'from':ports[0],'to':ports[1],'direction':'bidirectional',
                 'mode':{'protocol':'nvlink'},'physical_realization':'unknown','resources':[]}]


def _two_device_capture(ordinals, connected, host='gpu-a'):
    return {
        'strategy':'rack','scope':{'owner':'rack'},
        'details': [_device(f'rack.gpu{index}', None, host) for index in range(len(ordinals))],
        'components': [_component(f'rack.gpu{index}', ordinal) for index,ordinal in enumerate(ordinals)],
        'connections': _link('rack.gpu0','rack.gpu1') if connected else [],
        'source': {'uri': 'fixture'}, 'snapshot': {}, 'coverage': {},
    }


class PlannedMappingCommands(unittest.TestCase):
    def test_commands_follow_the_launch_mapping_a_plan_writes(self):
        from examples.workloads import plan_llm
        model = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
        connected = plan_llm(_two_device_capture([4, 7], True), {'gpu_memory_bytes': 180000000000}, model, 'inference')
        self.assertEqual(connected['status'], 'planned')
        self.assertEqual(connected['mesh'], {'replicas': 1, 'tp': 2, 'pp': 1})
        self.assertEqual(connected['memory']['estimate_capacity_bytes'], 180000000000)
        self.assertIsNone(connected['memory']['configured_capacity_bytes'])
        commands = launch_commands(connected['launch_mapping'], 'models/weights.gguf')
        self.assertFalse(commands['executed'])
        self.assertEqual(len(commands['replicas']), 1)
        replica = commands['replicas'][0]
        self.assertEqual(replica['hosts'], ['gpu-a', 'gpu-a'])
        self.assertEqual(replica['vllm'], [
            'vllm', 'serve', 'models/weights.gguf',
            '--tensor-parallel-size', '2',
            '--pipeline-parallel-size', '1',
            '--device-ids', '4,7',
            '--distributed-executor-backend', 'mp',
            '--port', '8000',
        ])
        self.assertEqual(replica['llama_cpp'], [
            'llama-server', '-m', 'models/weights.gguf',
            '-sm', 'tensor', '-fa', 'on', '-ctk', 'f16', '-ctv', 'f16',
            '-dev', 'CUDA4,CUDA7',
            '--port', '8000',
        ])

        disconnected = plan_llm(_two_device_capture([2, 5], False), {}, model, 'inference')
        self.assertEqual(disconnected['mesh'], {'replicas': 2, 'tp': 1, 'pp': 1})
        commands = launch_commands(disconnected['launch_mapping'], 'models/weights.gguf')
        self.assertEqual(len(commands['replicas']), 2)
        for item, ordinal in zip(commands['replicas'], ('2', '5')):
            self.assertEqual(item['llama_cpp'][item['llama_cpp'].index('-dev') + 1], f'CUDA{ordinal}')
            self.assertEqual(item['llama_cpp'][3:5], ['-sm', 'none'])
            self.assertEqual(item['vllm'][item['vllm'].index('--tensor-parallel-size') + 1], '1')
            self.assertEqual(item['vllm'][item['vllm'].index('--pipeline-parallel-size') + 1], '1')
            self.assertEqual(item['vllm'][item['vllm'].index('--device-ids') + 1], ordinal)

        unknown = plan_llm(_two_device_capture([None, None], True, host=None), {}, model, 'inference')
        replica = launch_commands(unknown['launch_mapping'], 'models/weights.gguf')['replicas'][0]
        self.assertEqual(replica['hosts'], [None, None])
        self.assertEqual(replica['status'], 'unsupported')
        self.assertIsNone(replica['llama_cpp'])
        self.assertIsNone(replica['vllm'])
        self.assertEqual({item['field'] for item in replica['missing_inputs']}, {'host', 'cuda_ordinal'})
