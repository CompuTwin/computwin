"""Run with an installed wheel's Python in isolated mode: python -I this_file.py."""
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import computwin_topology as api


class InstalledMachinePackage(unittest.TestCase):
    def test_wheel_has_only_machine_fact_apis(self):
        self.assertTrue(sys.flags.isolated, 'Run this check with python -I')
        self.assertTrue(Path(api.__file__).is_relative_to(Path(sys.prefix)))
        for name in ('llm', 'stencil', 'execution', 'launch'):
            self.assertIsNone(importlib.util.find_spec('computwin_topology.' + name))
        for name in ('plan_llm', 'plan_stencil', 'execute_stencil', 'launch_commands'):
            self.assertFalse(hasattr(api, name))

    def test_export_round_trip_preserves_unknowns_and_source_without_planning(self):
        capture = {'strategy': 'rack', 'source': {'uri': 'authored:test'},
                   'coverage': {'runtime': 'not_observed'}, 'details': [
                       {'entity': {'path': 'rack.device'}, 'properties': {
                           'node_kind': {'state': 'known', 'value': 'compute'},
                           'capacity_bytes': {'state': 'unknown', 'reason': 'not configured'}}}]}
        with tempfile.TemporaryDirectory() as tmp:
            source, output = Path(tmp)/'input.json', Path(tmp)/'output.json'
            source.write_text(json.dumps(capture))
            result = subprocess.run([sys.executable, '-I', '-m', 'computwin_topology',
                                     'export', str(source), '-o', str(output)],
                                    cwd=tmp, text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(api.inspect_machine(output), capture)
            source.write_text('{"capacity": NaN}')
            result = subprocess.run([sys.executable, '-I', '-m', 'computwin_topology',
                                     'export', str(source), '-o', str(output)],
                                    cwd=tmp, text=True, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(api.inspect_machine(output), capture)


if __name__ == '__main__':
    unittest.main()
