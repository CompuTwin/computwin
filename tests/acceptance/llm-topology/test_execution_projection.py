"""Execution must preserve each configured tensor-parallel group's boundary."""
import importlib.util
import json
import os
import unittest
from unittest.mock import patch

from test_planner import ROOT, fixture
from planner import plan

spec = importlib.util.spec_from_file_location('llm_execution', ROOT / 'examples/llm-topology/run.py')
execution = importlib.util.module_from_spec(spec)
spec.loader.exec_module(execution)


class ExecutionProjection(unittest.TestCase):
    def test_local_tp_cannot_concatenate_single_device_configured_groups(self):
        model = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
        for mode in ('training', 'inference'):
            proposed = plan(fixture(), {'gpu_memory_bytes': 180000000000}, model, mode, 1)
            with self.subTest(mode=mode), patch.dict(os.environ, {'WORLD_SIZE': '4'}):
                with patch.object(execution.dist, 'init_process_group',
                                  side_effect=AssertionError('Distributed execution started for an invalid projection')) as start:
                    with self.assertRaisesRegex(ValueError, 'complete configured'):
                        execution.execute(mode, proposed, 2)
                    start.assert_not_called()


if __name__ == '__main__':
    unittest.main()
