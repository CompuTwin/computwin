"""Existing HPCG residual update/norm: fuse one domain-local streaming pass."""
import json
from pathlib import Path
from statistics import median
from examples.machine_models import placements
from .io import command, read_json, source_record


def execute(inputs, out):
    """Process: resolve configured partitions, compile baseline/variant, verify and measure."""
    capture = read_json(inputs['numa'])
    domains = placements(capture)
    upstream = inputs['hpcg']
    src = Path(__file__).parent / 'kernels/fused_norm.cpp'
    binary = out / 'fused-norm'
    command([inputs['compiler'], '-O3', '-std=c++17', '-ffp-contract=off', '-Wall', '-Wextra',
             '-DHPCG_NO_MPI', '-DHPCG_NO_OPENMP', '-I', upstream / 'src', src,
             upstream / 'src/ComputeWAXPBY_ref.cpp', upstream / 'src/ComputeDotProduct_ref.cpp',
             '-o', binary], out, 'compile')
    cases = []
    for size, need_norm in [(4_000_003, True), (101, True), (4_000_003, False)]:
        name = f'n{size}-norm{int(need_norm)}'
        result = json.loads(command([binary, size, len(domains), int(need_norm), 11], out, name))
        if result['status'] != 'passed' or not result['bitwise_equal']:
            raise AssertionError('Fused result differs from the unchanged reference operations')
        baseline = 32 * size if need_norm else 24 * size
        optimized = 24 * size
        if result['baseline_logical_bytes'] != baseline or result['optimized_logical_bytes'] != optimized:
            raise AssertionError('Vector-pass counts disagree with operation contract')
        cases.append({**result, 'baseline_median_seconds': median(result['baseline_seconds']),
                      'optimized_median_seconds': median(result['optimized_seconds'])})
    return {'status': 'passed', 'case': 'fused-norm', 'machine_snapshot': capture['snapshot'],
            'placement': [{'domain': d, 'socket': s, 'components': list(f)} for d, s, f in domains],
            'upstream': source_record(upstream), 'cases': cases,
            'improvement': {'metric': 'Logical vector-pass bytes', 'baseline_per_element': 32,
                            'optimized_per_element': 24, 'reduction_fraction': 0.25,
                            'basis': 'Read r and Ap, write r; eliminate subsequent norm read of r'},
            'not_established': ['Physical NUMA binding', 'Measured memory-bus bytes', 'EPYC speedup',
                                'Full CG solver performance', 'Floating-point equality with other reduction orders']}
