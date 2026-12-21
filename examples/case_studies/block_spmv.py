"""Batch independent RHSs within a modeled NUMA domain to reuse sparse coefficients."""
import json
from pathlib import Path
from statistics import median
from examples.machine_models import placements
from .io import command, read_json, source_record


def execute(inputs, out):
    capture = read_json(inputs['numa'])
    domains = placements(capture)
    upstream = inputs['hpcg']
    binary = out / 'block-spmv'
    command([inputs['compiler'], '-O3', '-std=c++17', '-ffp-contract=off', '-Wall', '-Wextra',
             '-DHPCG_NO_MPI', '-DHPCG_NO_OPENMP', '-I', upstream / 'src',
             Path(__file__).parent / 'kernels/block_spmv.cpp',
             upstream / 'src/ComputeSPMV_ref.cpp', upstream / 'src/GenerateProblem_ref.cpp',
             upstream / 'src/SetupHalo_ref.cpp', '-o', binary], out, 'compile')
    cases = []
    for shape, rhs in [((32, 16, 16), 8), ((64, 32, 32), 8), ((32, 16, 16), 1),
                       ((7, 5, 3), 2), ((7, 5, 3), 4), ((7, 5, 3), 3)]:
        result = json.loads(command([binary, *shape, rhs, 9], out, '-'.join(map(str, (*shape, rhs)))))
        expected_nnz = (3 * shape[0] - 2) * (3 * shape[1] - 2) * (3 * shape[2] - 2)
        if result['nnz'] != expected_nnz or result['baseline_matrix_logical_bytes'] != 12 * expected_nnz * rhs:
            raise AssertionError('Actual upstream matrix disagrees with the stencil/load model')
        cases.append({**result, 'shape': shape, 'baseline_median_seconds': median(result['baseline_seconds']),
                      'optimized_median_seconds': median(result['optimized_seconds']),
                      'pack_and_kernel_median_seconds': median(result['pack_and_kernel_seconds'])})
    return {'status': 'passed', 'case': 'block-spmv', 'machine_snapshot': capture['snapshot'],
            'upstream': source_record(upstream), 'cases': cases,
            'placement': [{'domain': d, 'socket': s, 'components': list(f)} for d, s, f in domains],
            'policy': 'Batch only RHS tasks sharing the same domain-local matrix; matrices do not cross domain boundaries',
            'execution_scope': 'One representative domain-local matrix; physical NUMA placement is not applied',
            'cost_scope': 'Logical coefficient/index requests; input vector requests remain; cache residency can hide physical savings',
            'not_established': ['Physical NUMA binding', 'Measured memory-bus byte reduction', 'EPYC speedup',
                                'Full block Krylov solver', 'Output-layout conversion cost for callers requiring separate vectors']}
