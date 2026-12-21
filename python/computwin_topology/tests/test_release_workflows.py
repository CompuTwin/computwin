"""Regressions that cross the actual plan, mapping, CLI and storage boundaries."""
from copy import deepcopy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from examples.workloads import launch_commands, plan_llm
from computwin_topology.storage import write_json
from test_launch import _two_device_capture, _device, _component, _link

ROOT = Path(__file__).resolve().parents[3]
MODEL_PATH = ROOT / 'examples/llm-topology/model-70b.json'
MODEL = json.loads(MODEL_PATH.read_text())


def capacity(capture, index, value):
    capture['components'][index]['properties']['capacity_bytes'] = (
        {'state': 'unknown'} if value is None else {'state': 'known', 'value': value})


def planned(capture, mode='inference', tp=None):
    return plan_llm(capture, {'gpu_memory_bytes': 180000000000}, MODEL, mode, tp)


def argument(argv, flag):
    return argv[argv.index(flag) + 1]


class ProducerConsumerRegression(unittest.TestCase):
    def test_host_scoped_ordinals_do_not_become_one_local_device_list(self):
        for second_ordinal in (0, 1):
            capture = _two_device_capture([0, second_ordinal], True)
            capture['details'][1]['properties']['configured_hostname']['value'] = 'gpu-b'
            with self.subTest(second_ordinal=second_ordinal):
                mapping = planned(capture)['launch_mapping']
                result = launch_commands(mapping, 'model')
                self.assertEqual(result['status'], 'unsupported')
                self.assertEqual(result['mapping'], mapping)
                replica = result['replicas'][0]
                self.assertEqual(replica['hosts'], ['gpu-a', 'gpu-b'])
                self.assertIn('multi-host', replica['reason'])
                self.assertIsNone(replica['llama_cpp'])
                self.assertIsNone(replica['vllm'])
                self.assertFalse(result['executed'])

    def test_unknown_host_or_ordinal_is_an_explicit_incomplete_recipe(self):
        for capture in (_two_device_capture([0, 1], True, host=None),
                        _two_device_capture([0, None], True)):
            with self.subTest(capture=capture):
                result = launch_commands(planned(capture)['launch_mapping'], 'model')
                self.assertEqual(result['status'], 'unsupported')
                self.assertTrue(result['replicas'][0]['missing_inputs'])
                self.assertIsNone(result['replicas'][0]['vllm'])

    def test_heterogeneous_capacity_survives_training_and_inference(self):
        capture = _two_device_capture([4, 7], True)
        capacities = [80000000000, 40000000000]
        for index, value in enumerate(capacities):
            capacity(capture, index, value)
        for mode in ('training', 'inference'):
            with self.subTest(mode=mode):
                plan = planned(capture, mode)
                self.assertEqual(plan['status'], 'planned')
                self.assertEqual([rank['capacity_bytes'] for rank in plan['rank_assignment']], capacities)
                mapping = plan['launch_mapping']
                self.assertEqual([rank['capacity_bytes'] for rank in mapping['ranks']], capacities)
                self.assertIsNone(plan['memory']['configured_capacity_bytes'])
                self.assertEqual(plan['memory']['estimate_capacity_bytes'], 180000000000)
                devices = plan['memory']['devices']
                self.assertEqual([row['configured_capacity_bytes'] for row in devices], capacities)
                self.assertEqual([row['configured_remaining_bytes'] for row in devices],
                                 [value - plan['memory']['estimated_total_per_gpu_bytes'] for value in capacities])
                result = launch_commands(mapping, 'model')
                self.assertEqual(result['status'], 'ready')
                self.assertEqual(argument(result['replicas'][0]['llama_cpp'], '-ts'), '80000000000,40000000000')

    def test_unknown_selected_capacity_is_not_replaced_by_an_assumption(self):
        capture = _two_device_capture([0, 1], True)
        capacity(capture, 0, 1)
        plan = planned(capture)
        self.assertEqual(plan['status'], 'planned')
        self.assertIsNone(plan['memory']['configured_capacity_bytes'])
        self.assertLess(plan['memory']['devices'][0]['configured_remaining_bytes'], 0)
        self.assertIsNone(plan['memory']['devices'][1]['configured_capacity_bytes'])
        self.assertIsNone(plan['launch_mapping']['ranks'][1]['capacity_bytes'])
        self.assertNotIn('-ts', launch_commands(plan['launch_mapping'], 'model')['replicas'][0]['llama_cpp'])

    def test_unused_devices_do_not_erase_known_selected_capacities(self):
        capture = _two_device_capture([0, 1], True)
        for index in range(2):
            capacity(capture, index, 80000000000)
        capture['details'].append(_device('rack.unused', None, 'other-host'))
        capture['components'].append(_component('rack.unused', 0))
        for unused_capacity in (None, 40000000000):
            capacity(capture, 2, unused_capacity)
            with self.subTest(unused_capacity=unused_capacity):
                plan = planned(capture, tp=2)
                self.assertEqual(len(plan['unused_devices']), 1)
                self.assertEqual(plan['memory']['configured_capacity_bytes'], 80000000000)
                self.assertEqual(len(plan['memory']['devices']), 2)

    def test_conflicting_duplicate_or_invalid_capacity_remains_an_input_error(self):
        for value in (True, 0, -1, '8e10', [], 2**64):
            capture = _two_device_capture([0, 1], True)
            capacity(capture, 0, value)
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, 'capacity_bytes'):
                planned(capture)
        capture = _two_device_capture([0, 1], True)
        capacity(capture, 0, 80000000000)
        capture['components'].append(deepcopy(capture['components'][0]))
        capacity(capture, 2, 40000000000)
        with self.assertRaisesRegex(ValueError, 'Duplicate component'):
            planned(capture)

    def test_same_host_replicas_have_distinct_ports_and_overrides(self):
        mapping = planned(_two_device_capture([0, 1], False))['launch_mapping']
        for options, expected in (({}, [8000, 8001]),
                                  ({'base_port': 9000, 'ports': {1: 9000}}, [9001, 9000])):
            with self.subTest(options=options):
                result = launch_commands(mapping, 'model', **options)
                self.assertEqual(result['status'], 'ready')
                for replica, port in zip(result['replicas'], expected):
                    self.assertEqual(replica['endpoint']['port'], port)
                    self.assertEqual(replica['endpoint']['host'], 'gpu-a')
                    self.assertEqual(replica['endpoint']['availability'], 'not_checked')
                    self.assertEqual(argument(replica['llama_cpp'], '--port'), str(port))
                    self.assertEqual(argument(replica['vllm'], '--port'), str(port))

    def test_different_hosts_can_reuse_ports_but_same_host_overrides_cannot(self):
        capture = _two_device_capture([0, 1], False)
        capture['details'][1]['properties']['configured_hostname']['value'] = 'gpu-b'
        result = launch_commands(planned(capture)['launch_mapping'], 'model', ports={0: 9000, 1: 9000})
        self.assertEqual([row['endpoint']['port'] for row in result['replicas']], [9000, 9000])
        capture['details'][1]['properties']['configured_hostname']['value'] = 'gpu-a'
        with self.assertRaisesRegex(ValueError, 'endpoint'):
            launch_commands(planned(capture)['launch_mapping'], 'model', ports={0: 9000, 1: 9000})

    def test_exact_gpu_components_retain_individual_capacity_without_inventing_ordinals(self):
        capture = _two_device_capture([0, 1], True)
        capture['details'] = capture['details'][:1]
        capture['connections'] = []
        capture['details'][0]['properties']['configured_gpu_count']['value'] = 2
        capture['components'] = [_component('rack.gpu0', component='chip-a'),
                                 _component('rack.gpu0', component='chip-b')]
        capacity(capture, 0, 80000000000)
        capacity(capture, 1, 40000000000)
        plan = planned(capture)
        self.assertEqual([rank['capacity_bytes'] for rank in plan['launch_mapping']['ranks']],
                         [80000000000, 40000000000])
        self.assertTrue(all(rank['cuda_ordinal'] is None for rank in plan['launch_mapping']['ranks']))

    def test_duplicate_selected_identity_is_rejected_with_an_unused_unknown_device(self):
        capture = _two_device_capture([0, 0], True)
        capture['details'].append(_device('rack.gpu2', None, 'gpu-a'))
        capture['components'].append(_component('rack.gpu2'))
        # The two selected ranks still denote the same device on one host.
        with self.assertRaisesRegex(ValueError, 'ordinal'):
            launch_commands(planned(capture, tp=2)['launch_mapping'], 'model')


class MappingLifecycleRegression(unittest.TestCase):
    def cli(self, *args):
        return subprocess.run([sys.executable, '-m', 'examples.workloads', *map(str, args)],
                              capture_output=True, text=True)

    def test_cli_port_overrides_reach_both_recipes_and_invalid_overrides_fail(self):
        mapping = planned(_two_device_capture([0, 1], False))['launch_mapping']
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / 'mapping.json'
            source.write_text(json.dumps(mapping))
            result = self.cli('launch', source, '--model', 'model', '--base-port', '9000', '--port', '1=9000')
            self.assertEqual(result.returncode, 0, result.stderr)
            replicas = json.loads(result.stdout)['replicas']
            self.assertEqual([row['endpoint']['port'] for row in replicas], [9001, 9000])
            for options in (['--port', 'bad'], ['--port', '3=9000'],
                            ['--port', '0=9000', '--port', '0=9001'], ['--port', '0=0'],
                            ['--port', '0=9000', '--port', '1=9000']):
                result = self.cli('launch', source, '--model', 'model', *options)
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertEqual(json.loads(result.stderr)['status'], 'unavailable')

    def test_cli_incomplete_launch_retains_the_mapping_and_returns_unsupported(self):
        mapping = planned(_two_device_capture([None, None], True))['launch_mapping']
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / 'mapping.json'
            source.write_text(json.dumps(mapping))
            result = self.cli('launch', source, '--model', 'model')
            self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
            payload = json.loads(result.stdout)
            self.assertEqual(payload['mapping'], mapping)
            self.assertIsNone(payload['replicas'][0]['vllm'])

    def test_failed_refresh_retains_last_success_but_stops_the_shell_chain(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            capture, mapping, consumed = (root / name for name in ('capture.json', 'mapping.json', 'consumed'))
            original = _two_device_capture([0, 1], True)
            capture.write_text(json.dumps(original))
            args = ['infer', str(capture), '--mode', 'inference', '--model', str(MODEL_PATH), '--launch-map', str(mapping)]
            first = self.cli(*args)
            self.assertEqual(first.returncode, 0, first.stderr)
            successful_bytes = mapping.read_bytes()
            unsupported = deepcopy(original)
            unsupported.pop('connections')
            for content, code in ((json.dumps(unsupported), 2), ('{invalid', 1)):
                capture.write_text(content)
                result = self.cli(*args)
                self.assertEqual(result.returncode, code, result.stdout + result.stderr)
                self.assertEqual(mapping.read_bytes(), successful_bytes)
                # Positional shell arguments avoid quoting/interpolation of paths.
                chained = subprocess.run(
                    ['sh', '-c', '"$@" && touch "$NEXT_CONSUMER"', 'chain', sys.executable,
                     '-m', 'examples.workloads', *args],
                    env={**os.environ, 'NEXT_CONSUMER': str(consumed)}, capture_output=True, text=True)
                self.assertNotEqual(chained.returncode, 0)
                self.assertFalse(consumed.exists())
            original['components'][0]['properties']['configured_cuda_ordinal']['value'] = 3
            capture.write_text(json.dumps(original))
            recovered = self.cli(*args)
            self.assertEqual(recovered.returncode, 0, recovered.stderr)
            launched = self.cli('launch', mapping, '--model', 'model', '--base-port', '9000')
            self.assertEqual(launched.returncode, 0, launched.stderr)
            replica = json.loads(launched.stdout)['replicas'][0]
            self.assertEqual(argument(replica['vllm'], '--device-ids'), '3,1')
            self.assertEqual(argument(replica['vllm'], '--port'), '9000')

    def test_stencil_unsupported_outcome_uses_type_not_error_wording(self):
        facts = json.loads((ROOT / 'examples/portable-stencil/machines/numa.json').read_text())
        with tempfile.TemporaryDirectory() as directory:
            source, mapping = (Path(directory) / name for name in ('facts.json', 'mapping.json'))
            source.write_text(json.dumps(facts))
            first = self.cli('plan', source, '--shape', 1, 1, 1, '--mapping', mapping)
            self.assertEqual(first.returncode, 0, first.stderr)
            original = mapping.read_bytes()
            facts['domains'] = []
            source.write_text(json.dumps(facts))
            result = self.cli('plan', source, '--mapping', mapping)
            self.assertEqual(result.returncode, 2)
            self.assertEqual(json.loads(result.stdout)['status'], 'unsupported')
            self.assertEqual(mapping.read_bytes(), original)

    def test_unsuccessful_mapping_outcome_is_not_accepted_by_a_consumer(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'outcome.json'
            path.write_text(json.dumps({'status': 'unsupported', 'reason': 'connections were not captured'}))
            result = self.cli('launch', path, '--model', 'model')
            self.assertEqual(result.returncode, 2)
            self.assertEqual(json.loads(result.stdout)['status'], 'unsupported')
            self.assertIn('connections', result.stdout)

    def test_failed_atomic_replace_preserves_previous_file_and_cleans_temporary_file(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'mapping.json'
            path.write_text('{"previous": true}\n')
            original = path.read_bytes()
            with patch('computwin_topology.storage.os.replace', side_effect=OSError('write failed')):
                with self.assertRaisesRegex(OSError, 'write failed'):
                    write_json(path, {'new': True})
            self.assertEqual(path.read_bytes(), original)
            self.assertEqual(sorted(p.name for p in path.parent.iterdir()), ['mapping.json'])

    def test_cli_output_write_failure_is_unavailable(self):
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / 'capture.json'
            source.write_text(json.dumps(_two_device_capture([0, 1], True)))
            result = self.cli('infer', source, '--mode', 'inference', '--model', MODEL_PATH,
                              '--launch-map', Path(directory) / 'absent' / 'mapping.json')
            self.assertEqual(result.returncode, 1)
            self.assertEqual(json.loads(result.stderr)['status'], 'unavailable')
            self.assertEqual(result.stdout, '')
