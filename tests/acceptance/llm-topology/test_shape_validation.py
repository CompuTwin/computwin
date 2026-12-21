"""Executable decoder checks remain operational under optimized Python."""
import json
import os
import subprocess
import sys
import unittest

from test_planner import ROOT, fixture
from planner import plan


class DecoderShapeVerification(unittest.TestCase):
    def test_wrong_parameter_accounting_cannot_pass_under_python_optimization(self):
        model = json.loads((ROOT / 'examples/llm-topology/model-70b.json').read_text())
        model.update(hidden=32, ffn=88, heads=4, kv_heads=2, layers=2, vocab=64,
                     context_tokens=6, concurrent_sequences=2)
        program = (
            "import json, sys; from validate import validate_decoder_shapes; "
            "print(json.dumps(validate_decoder_shapes(json.loads(sys.argv[1]))))"
        )
        env = {**os.environ, 'PYTHONPATH': os.pathsep.join([
            str(ROOT / 'examples/llm-topology'), str(ROOT / 'python/computwin_topology/src')])}
        for mode in ('training', 'inference'):
            proposed = plan(fixture(), {'gpu_memory_bytes': 180000000000}, model, mode, tp=2)
            proposed['memory']['parameters_total'] += 1
            result = subprocess.run([sys.executable, '-O', '-c', program, json.dumps(proposed)],
                                    env=env, capture_output=True, text=True)
            with self.subTest(mode=mode):
                self.assertNotEqual(result.returncode, 0,
                                    'Incorrect parameter accounting was reported as verified under -O')
                self.assertIn('parameter', result.stderr.lower())


if __name__ == '__main__':
    unittest.main()
