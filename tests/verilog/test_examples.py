"""Executable parity and corruption controls for the Verilog composition experiment."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / 'examples/verilog'
YOSYS = os.environ.get('YOSYS', 'yosys')
RACKTWIN = os.environ.get('COMPUTWIN_BINARY', str(ROOT / 'target/debug/computwin'))


class VerilogExamples(unittest.TestCase):
    def run_check(self, examples=EXAMPLES):
        self.assertTrue((examples / 'cpu_node.v').is_file(), 'missing Verilog CPU translation')
        self.assertTrue((examples / 'gpu_node.v').is_file(), 'missing Verilog GPU translation')
        self.assertTrue((examples / 'minimal_leaf_spine.v').is_file(), 'missing Verilog fabric translation')
        with tempfile.TemporaryDirectory(prefix='racktwin-verilog-test-') as output:
            result = subprocess.run(
                [os.environ.get('PYTHON', 'python3'), str(EXAMPLES / 'check.py'),
                 '--examples', str(examples), '--output', output,
                 '--yosys', YOSYS, '--computwin', RACKTWIN],
                cwd=ROOT, capture_output=True, text=True, timeout=180)
            self.assertEqual(list(Path(output).rglob('*.yaml')), [], 'native checker wrote legacy YAML')
            if result.returncode == 0:
                inventories = list(Path(output).rglob('inventory.json'))
                self.assertEqual(len(inventories), 3)
                for inventory in inventories:
                    self.assertEqual(json.loads(inventory.read_text())['format'],
                                     'computwin-verilog-inventory-experiment-v1')
            report = Path(output) / 'report.json'
            return result, json.loads(report.read_text()) if report.exists() else None

    def test_toolchain_control_elaborates_real_verilog(self):
        with tempfile.TemporaryDirectory(prefix='racktwin-verilog-control-') as temp:
            p = Path(temp)
            (p / 'control.v').write_text('module top(inout wire p); leaf child(.p(p)); endmodule\n'
                                       '(* blackbox *) module leaf(inout wire p); endmodule\n')
            result = subprocess.run([YOSYS, '-Q', '-T', '-p',
                                     'read_verilog control.v; hierarchy -check -top top; write_json control.json'],
                                    cwd=p, capture_output=True, text=True, timeout=180)
            self.assertEqual(result.returncode, 0, result.stderr)
            design = json.loads((p / 'control.json').read_text())
            self.assertEqual(design['modules']['top']['cells']['child']['type'], 'leaf')

    def test_cpu_gpu_and_fabric_match_native_sources(self):
        result, report = self.run_check()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(report['status'], 'passed')
        self.assertEqual(report['cpu_node']['numa_domains'], 8)
        self.assertEqual(report['gpu_node']['compute_devices'], 2)
        self.assertFalse(report['gpu_node']['gpu_count_known'])
        self.assertEqual(report['minimal_leaf_spine']['compute_devices'], 8)
        self.assertEqual(report['minimal_leaf_spine']['switches'], 3)
        self.assertEqual(report['minimal_leaf_spine']['cables'], 16)

    def test_changed_cable_endpoint_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix='racktwin-verilog-mutation-') as temp:
            copied = Path(temp) / 'examples'
            shutil.copytree(EXAMPLES, copied)
            p = copied / 'minimal_leaf_spine.v'
            text = p.read_text()
            self.assertIn('.b(leaf_ports[i])', text)
            p.write_text(text.replace('.b(leaf_ports[i])', '.b(leaf_ports[i+1])'))
            result, report = self.run_check(copied)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('cable endpoint parity', result.stderr)
            self.assertIsNone(report)

    def test_changed_uplink_length_and_link_count_are_rejected(self):
        for old, new in (('.LENGTH_MM(8000)', '.LENGTH_MM(7000)'),
                         ('.LINKS_PER_PAIR(4)', '.LINKS_PER_PAIR(2)')):
            with tempfile.TemporaryDirectory(prefix='racktwin-verilog-mutation-') as temp:
                copied = Path(temp) / 'examples'
                shutil.copytree(EXAMPLES, copied)
                p = copied / 'minimal_leaf_spine.v'
                text = p.read_text()
                self.assertIn(old, text)
                p.write_text(text.replace(old, new))
                result, report = self.run_check(copied)
                self.assertNotEqual(result.returncode, 0, new)
                self.assertIsNone(report)

    def test_unknown_physical_target_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix='racktwin-verilog-mutation-') as temp:
            copied = Path(temp) / 'examples'
            shutil.copytree(EXAMPLES, copied)
            p = copied / 'cpu_node.constraints.json'
            data = json.loads(p.read_text())
            data['bindings'][0]['target'] += '.missing'
            p.write_text(json.dumps(data))
            result, report = self.run_check(copied)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('unknown physical target', result.stderr)
            self.assertIsNone(report)

    def test_invented_gpu_count_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix='racktwin-verilog-mutation-') as temp:
            copied = Path(temp) / 'examples'
            shutil.copytree(EXAMPLES, copied)
            p = copied / 'gpu_node.v'
            text = p.read_text()
            self.assertIn('rt_compute accelerator', text)
            p.write_text(text.replace('rt_compute accelerator',
                                     '(* rt_gpu_count = 1 *) rt_compute accelerator'))
            result, report = self.run_check(copied)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('unauthored machine fact', result.stderr)
            self.assertIsNone(report)

    def test_changed_numa_membership_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix='racktwin-verilog-mutation-') as temp:
            copied = Path(temp) / 'examples'
            shutil.copytree(EXAMPLES, copied)
            p = copied / 'cpu_node.v'
            text = p.read_text()
            self.assertIn('rt_domain = "domain_a"', text)
            p.write_text(text.replace('rt_domain = "domain_a"', 'rt_domain = "domain_b"', 1))
            result, report = self.run_check(copied)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('NUMA membership parity', result.stderr)
            self.assertIsNone(report)

    def test_changed_rack_position_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix='racktwin-verilog-mutation-') as temp:
            copied = Path(temp) / 'examples'
            shutil.copytree(EXAMPLES, copied)
            p = copied / 'minimal_leaf_spine.constraints.json'
            data = json.loads(p.read_text())
            data['bindings'][0]['facts']['position_m'][0] = 999
            p.write_text(json.dumps(data))
            result, report = self.run_check(copied)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('physical fact parity', result.stderr)
            self.assertIsNone(report)

    def test_disconnected_internal_nic_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix='racktwin-verilog-mutation-') as temp:
            copied = Path(temp) / 'examples'
            shutil.copytree(EXAMPLES, copied)
            p = copied / 'cpu_node.v'
            text = p.read_text()
            self.assertIn('nic_device(.fabric(nic))', text)
            p.write_text(text.replace('nic_device(.fabric(nic))', 'nic_device(.fabric(disconnected))'))
            result, report = self.run_check(copied)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('CPU NIC binding parity', result.stderr)
            self.assertIsNone(report)

    def _physical_probe(self, top, mutate):
        spec = importlib.util.spec_from_file_location(
            'verilog_experiment_check_probe', EXAMPLES / 'check.py')
        checker = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(checker)
        inventory = type('Inventory', (), {})()
        inventory.nodes = {'rack1': {'hdl': f'{top}.RACK', 'kind': 'rack', 'path': 'rack1'}}
        inventory.cables = [{'connector': 'LcDuplex'}]
        expected = {'rack_type': 'rack', 'rack_units': 4, 'racks': {'rack1': [0, 0, 0]}}
        data = {'format': checker.CURRENT_PHYSICAL_FORMAT, 'top': top, 'source': checker.SOURCES[top],
                'bindings': [{'target': f'{top}.RACK', 'facts': {
                    'rack_type': 'rack', 'rack_units': 4, 'position_m': [0, 0, 0],
                    'slot_pitch_m': 0.04445, 'width_m': 0.6}}]}
        mutate(data)
        return checker, inventory, expected, data

    def test_changed_slot_pitch_or_width_is_rejected(self):
        checker, inventory, expected, data = self._physical_probe('cpu_node', lambda d: None)
        self.assertIsNone(checker.check_physical(data, inventory, expected, 'cpu_node'))
        for key, value in (('slot_pitch_m', 0.05), ('width_m', 0.5)):
            def mutate(d, key=key, value=value):
                d['bindings'][0]['facts'][key] = value
            checker, inventory, expected, data = self._physical_probe('cpu_node', mutate)
            with self.assertRaises(Exception) as caught:
                checker.check_physical(data, inventory, expected, 'cpu_node')
            self.assertIn('physical fact parity', str(caught.exception))

    def test_changed_device_optic_is_rejected(self):
        shipped = json.loads((EXAMPLES / 'minimal_leaf_spine.constraints.json').read_text())['device_optic']
        for field, value in (('form_factor', 'QSFP28'), ('capacity_gbps', 400), ('connector', 'Mpo8')):
            def mutate(d, field=field, value=value):
                d['bindings'] = []
                d['device_optic'] = dict(shipped, **{field: value})
            checker, inventory, expected, data = self._physical_probe('minimal_leaf_spine', mutate)
            expected['racks'] = {}
            with self.assertRaises(Exception) as caught:
                checker.check_physical(data, inventory, expected, 'minimal_leaf_spine')
            self.assertIn('device optic parity', str(caught.exception))
        checker, inventory, expected, data = self._physical_probe(
            'minimal_leaf_spine', lambda d: d.update(bindings=[], device_optic=shipped))
        expected['racks'] = {}
        self.assertIsNone(checker.check_physical(data, inventory, expected, 'minimal_leaf_spine'))

    def test_verilog_physical_format_reads_v1_and_rejects_any_other_version(self):
        spec = importlib.util.spec_from_file_location(
            'verilog_experiment_check', EXAMPLES / 'check.py')
        checker = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(checker)
        inventory = type('Inventory', (), {})()
        inventory.nodes = {
            'rack1': {'hdl': 'cpu_node.RACK', 'kind': 'rack', 'path': 'rack1'},
        }
        expected = {'rack_type': 'rack', 'rack_units': 4, 'racks': {'rack1': [0, 0, 0]}}
        facts = {'rack_type': 'rack', 'rack_units': 4, 'position_m': [0, 0, 0],
                 'slot_pitch_m': 0.04445, 'width_m': 0.6}
        current = {
            'format': checker.CURRENT_PHYSICAL_FORMAT,
            'top': 'cpu_node',
            'source': checker.SOURCES['cpu_node'],
            'bindings': [{'target': 'cpu_node.RACK', 'facts': facts}],
        }
        self.assertEqual(checker.CURRENT_PHYSICAL_FORMAT, 'computwin-verilog-physical-v1')
        self.assertIsNone(checker.check_physical(current, inventory, expected, 'cpu_node'))
        for name in ('cpu_node.constraints.json', 'gpu_node.constraints.json',
                     'minimal_leaf_spine.constraints.json'):
            document = json.loads((EXAMPLES / name).read_text())
            self.assertEqual(document['format'], checker.CURRENT_PHYSICAL_FORMAT)
        for probe in ('computwin-verilog-physical-v2', 'racktwin-verilog-physical-v1', ''):
            probed = dict(current)
            probed['format'] = probe
            with self.subTest(probe=probe):
                with self.assertRaisesRegex(
                        ValueError,
                        'unsupported physical metadata format: found '
                        f'{probe}, accepted computwin-verilog-physical-v1'):
                    checker.check_physical(probed, inventory, expected, 'cpu_node')


if __name__ == '__main__':
    unittest.main()
