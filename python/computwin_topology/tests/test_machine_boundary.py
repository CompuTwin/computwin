"""V1 machine facts are useful without adopting a workload policy."""
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import unittest

import computwin_topology as api

ROOT = Path(__file__).resolve().parents[3]


class MachineBoundary(unittest.TestCase):
    def test_public_package_contains_no_workload_implementations(self):
        for module in ('llm', 'stencil', 'execution', 'launch'):
            with self.subTest(module=module):
                self.assertIsNone(importlib.util.find_spec('computwin_topology.' + module))
        for name in ('plan_llm', 'plan_stencil', 'execute_stencil', 'launch_commands'):
            self.assertFalse(hasattr(api, name), name)

    def test_inspect_preserves_unknown_gpu_count_without_fabricating_a_gpu(self):
        # Native compute inventory need not contain GPU facts (e.g. CPU hosts).
        capture = json.loads((ROOT / 'contracts/topology/examples/gpu-capture.json').read_text())
        del capture['details'][0]['properties']['configured_gpu_count']
        from tempfile import TemporaryDirectory
        with TemporaryDirectory() as tmp:
            source = Path(tmp) / 'machine.json'
            source.write_text(json.dumps(capture))
            result = subprocess.run([sys.executable, '-m', 'computwin_topology', 'inspect', str(source)],
                                    text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        facts = json.loads(result.stdout)
        self.assertNotIn('configured_gpu_count', facts['details'][0]['properties'])
        self.assertNotIn('memory', facts)
        self.assertNotIn('rank_assignment', facts)
        self.assertEqual(facts['source'], capture['source'])

    def test_gpu_consumer_reports_missing_machine_fact_and_source(self):
        capture = json.loads((ROOT / 'contracts/topology/examples/gpu-capture.json').read_text())
        del capture['details'][0]['properties']['configured_gpu_count']
        with self.assertRaisesRegex(api.UnsupportedDefinition, 'configured_gpu_count.*rack.gpu0.*authored-demo'):
            api.topology(capture)

    def test_known_zero_gpu_inventory_creates_no_gpu_placement_units(self):
        capture = json.loads((ROOT / 'contracts/topology/examples/gpu-capture.json').read_text())
        for detail in capture['details']:
            if detail['properties'].get('node_kind', {}).get('value') == 'compute':
                detail['properties']['configured_gpu_count'] = {'state': 'known', 'value': 0}
        capture['components'] = []
        capture['connections'] = []
        domains, _ = api.topology(capture)
        self.assertEqual(domains, [])

    def test_chip_granularity_numa_facts_preserve_explicit_membership(self):
        capture = json.loads((ROOT / 'examples/case_studies/fixtures/numa.json').read_text())
        expected = api.numa_facts(capture)
        for detail in capture['details']:
            prop = detail['properties'].get('component_kind')
            if prop and prop.get('state') == 'known':
                prop['value'] = {'cpu': 'core', 'memory': 'memory_module'}.get(prop['value'], prop['value'])
        self.assertEqual(api.numa_facts(capture), expected)

    def test_invalid_export_keeps_the_previous_successful_facts(self):
        from tempfile import TemporaryDirectory
        with TemporaryDirectory() as tmp:
            source, output = Path(tmp)/'invalid.json', Path(tmp)/'facts.json'
            source.write_text('{"details": [], "capacity": NaN}')
            output.write_text('{"previous": "facts"}')
            result = subprocess.run([sys.executable, '-m', 'computwin_topology', 'export',
                                     str(source), '--output', str(output)], text=True, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(json.loads(output.read_text()), {"previous": "facts"})

    def test_core_cli_does_not_advertise_workload_policy(self):
        result = subprocess.run([sys.executable, '-m', 'computwin_topology', '--help'], text=True, capture_output=True)
        self.assertEqual(result.returncode, 0)
        for option in ('--model', '--tp', '--shape', '--assumptions', '--launch-map'):
            self.assertNotIn(option, result.stdout)
        self.assertIn('export', result.stdout)

if __name__ == '__main__':
    unittest.main()
