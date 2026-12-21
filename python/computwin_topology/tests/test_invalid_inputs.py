"""Regressions for false plans from conflicting or malformed machine facts."""
from copy import deepcopy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from computwin_topology import capture_from_facts, load_machine, numa_facts, placements
from examples.workloads import execute_stencil, plan_llm, plan_stencil

ROOT = Path(__file__).resolve().parents[3]
CAPTURE = ROOT / 'examples/case_studies/fixtures/numa.json'
FACTS = ROOT / 'examples/portable-stencil/machines/numa.json'


class MachineInputRegression(unittest.TestCase):
    def test_one_component_cannot_occupy_two_configured_domains(self):
        machine = load_machine(CAPTURE)
        machine['details'][1]['entity']['component_id'] = machine['details'][0]['entity']['component_id']
        for operation in (placements, numa_facts, lambda value: plan_stencil(value, [1, 1, 1])):
            with self.subTest(operation=operation), self.assertRaises(ValueError):
                operation(machine)

    def test_native_plan_cannot_merge_members_from_another_owner(self):
        machine = load_machine(CAPTURE)
        machine['details'][1]['entity']['owner_path'] = 'Other.machine.host'
        with self.assertRaisesRegex(ValueError, 'owner'):
            plan_stencil(machine, [1, 1, 1])

    def test_legacy_scoped_membership_can_plan_without_per_component_owners(self):
        machine = load_machine(CAPTURE)
        for detail in machine['details']:
            detail['entity'].pop('owner_path')
        self.assertEqual(plan_stencil(machine, [1, 1, 1])['status'], 'planned')
        # Exporting the portable view needs an explicit owner for every member.
        with self.assertRaises(ValueError):
            numa_facts(machine)

    def test_cpu_strings_are_not_split_into_invented_components(self):
        facts = json.loads(FACTS.read_text())
        facts['domains'][0]['cpus'] = 'CPU'
        with self.assertRaisesRegex(ValueError, 'cpus'):
            capture_from_facts(facts)

    def test_native_projection_does_not_discard_unknown_component_kind(self):
        machine = load_machine(CAPTURE)
        unknown = deepcopy(machine['details'][0])
        unknown['entity']['component_id'] = 'unknown_extra_component'
        unknown['properties']['component_kind'] = {'state': 'unknown'}
        machine['details'].append(unknown)
        with self.assertRaises(ValueError):
            numa_facts(machine)

    def test_fact_shapes_and_identifiers_are_explicit_errors(self):
        original = json.loads(FACTS.read_text())
        for field, invalid in [('id', []), ('socket', 0), ('owner', ''), ('cpus', None), ('memory', [False])]:
            facts = deepcopy(original)
            facts['domains'][0][field] = invalid
            with self.subTest(field=field), self.assertRaises(ValueError):
                capture_from_facts(facts)

    def test_configured_facts_do_not_silently_relabel_runtime_observations(self):
        facts = json.loads(FACTS.read_text())
        facts['runtime_observed'] = True
        with self.assertRaises(ValueError):
            capture_from_facts(facts)

    def test_cli_reports_unavailable_for_malformed_membership(self):
        machine = json.loads(FACTS.read_text())
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'machine.json'
            for domains in (None, 1, ['not a domain'], [{'id': []}]):
                machine['domains'] = domains
                path.write_text(json.dumps(machine))
                result = subprocess.run([sys.executable, '-m', 'computwin_topology', 'inspect', str(path)],
                                        capture_output=True, text=True)
                with self.subTest(domains=domains):
                    self.assertEqual(result.returncode, 1)
                    self.assertEqual(json.loads(result.stderr)['status'], 'unavailable')
                    self.assertEqual(result.stdout, '')

    def test_execute_does_not_report_a_different_process_grid_as_passed(self):
        plan = plan_stencil(load_machine(FACTS), [1, 1, 1])
        plan['process_grid'] = [8, 1, 1]
        with self.assertRaisesRegex(ValueError, 'process grid'):
            execute_stencil(plan)


class InferenceCliRegression(unittest.TestCase):
    def test_infer_reports_a_capture_without_connections(self):
        model = ROOT / 'examples/llm-topology/model-405b.json'
        capture = ROOT / 'examples/case_studies/fixtures/datacenter.json'
        result = subprocess.run(
            [sys.executable, '-m', 'examples.workloads', 'infer', str(capture),
             '--mode', 'inference', '--model', str(model)],
            capture_output=True, text=True)
        self.assertEqual(result.returncode, 2, result.stderr)
        payload = json.loads(result.stdout)
        self.assertEqual(payload['status'], 'unsupported')
        self.assertIn('connections', payload['reason'])
        self.assertEqual(result.stderr, '')

    def test_infer_writes_the_launch_mapping_a_program_reads(self):
        model = ROOT / 'examples/llm-topology/model-70b.json'
        capture = {
            'details': [{'entity': {'path': 'rack.tray'}, 'properties': {
                'node_kind': {'state': 'known', 'value': 'compute'},
                'rack_id': {'state': 'known', 'value': 'rack'},
                'configured_gpu_count': {'state': 'known', 'value': 1},
                'configured_hostname': {'state': 'known', 'value': 'gpu-host'}}}],
            'strategy':'rack', 'scope':{'owner':'rack'},
            'components':[{'entity':{'kind':'internal_component','owner_path':'rack.tray','component_id':'gpu'},
                           'properties':{'component_kind':{'state':'known','value':'gpu_package'}}}],
            'connections': [], 'source': {}, 'snapshot': {}, 'coverage': {}}
        with tempfile.TemporaryDirectory() as directory:
            machine = Path(directory) / 'capture.json'
            mapping = Path(directory) / 'launch-mapping.json'
            machine.write_text(json.dumps(capture))
            result = subprocess.run(
                [sys.executable, '-m', 'examples.workloads', 'infer', str(machine),
                 '--mode', 'inference', '--model', str(model), '--launch-map', str(mapping)],
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            plan = json.loads(result.stdout)
            written = json.loads(mapping.read_text())
            self.assertEqual(plan['status'], 'planned')
            self.assertEqual(plan['mesh'], {'replicas': 1, 'tp': 1, 'pp': 1})
            self.assertEqual(written, plan['launch_mapping'])
            self.assertEqual(written['ranks'][0]['host'], 'gpu-host')
            self.assertIsNone(written['ranks'][0]['cuda_ordinal'])
            self.assertEqual(written['ranks'][0]['tensor_rank'], 0)


class LlmInputRegression(unittest.TestCase):
    def test_impossible_decoder_shapes_never_produce_a_successful_plan(self):
        capture = {'details': [{'entity': {'path': 'rack.tray'}, 'properties': {
            'node_kind': {'state': 'known', 'value': 'compute'},
            'rack_id': {'state': 'known', 'value': 'rack'}}}], 'connections': [],
            'source': {}, 'snapshot': {}, 'coverage': {}}
        original = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
        invalid_models = [{'layers': 0}, {'heads': 0}, {'kv_heads': 0}, {'layers': True},
                          {'hidden': 6, 'heads': 2, 'kv_heads': 2}]
        for changes in invalid_models:
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                plan_llm(capture, {'gpu_memory_bytes': None}, {**original, **changes}, 'inference')


class WorkloadInputRegression(unittest.TestCase):
    def test_invalid_memory_inputs_are_rejected_by_the_example_client(self):
        capture = json.loads((ROOT / 'contracts/topology/examples/gpu-capture.json').read_text())
        model = json.loads((ROOT / 'examples/llm-topology/model-8b-inference.json').read_text())
        for field, value in [('context_tokens', -4096), ('concurrent_sequences', 0),
                             ('weight_bytes', -2), ('cache_bytes', False),
                             ('workspace_bytes', -1), ('inference_activation_bytes', float('nan'))]:
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, field):
                plan_llm(capture, {}, {**model, field: value}, 'inference')

if __name__ == '__main__':
    unittest.main()
