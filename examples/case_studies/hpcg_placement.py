"""Expose the verified existing HPCG placement workflow in the case-study suite."""
from pathlib import Path
import sys
from .io import command, read_json


def execute(inputs, out):
    root = Path(__file__).resolve().parents[2]
    stdout = command([sys.executable, '-B', root / 'examples/hpcg-placement/run.py',
                      '--capture', inputs['numa'], '--upstream', inputs['hpcg'], '--compiler', inputs['compiler']],
                     out, 'placement-workflow')
    line = next(line for line in stdout.splitlines() if line.startswith('Evidence: '))
    evidence = Path(line.removeprefix('Evidence: '))
    result = read_json(evidence / 'checkpoint.json')
    return {'status': result['status'], 'case': 'hpcg-placement', 'detailed_evidence': str(evidence),
            'machine_snapshot': result['machine_snapshot'], 'upstream': result['upstream'],
            'cases': result['cases'], 'not_established': ['Physical NUMA binding', 'EPYC speedup', 'Full CG solver performance']}
