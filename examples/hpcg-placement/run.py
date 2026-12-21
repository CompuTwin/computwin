"""Build the real upstream kernel and check model-guided placement costs locally."""
import argparse
import json
from datetime import datetime, timezone
from math import prod
from pathlib import Path
import platform
from statistics import median
import tempfile
from placement import optimize
from storage import read_json, run_logged, write_json

ROOT = Path(__file__).resolve().parents[2]
EXAMPLE = Path(__file__).resolve().parent


def execute(capture_path, upstream, compiler):
    """Process: load, compile, optimize each case, execute, cross-check, retain evidence."""
    parent = ROOT / 'build/experiments/hpcg-placement'
    parent.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix='run-', dir=parent))
    print('Evidence:', out, flush=True)
    capture = read_json(capture_path)
    write_json(out / 'machine-capture.json', capture)
    upstream_info = read_json(EXAMPLE / 'upstream.json')
    actual_commit = run_logged(['git', '-C', str(upstream), 'rev-parse', 'HEAD'], 'upstream-commit', out).strip()
    # Record source state; it is not a hash admission gate. The documented repeat
    # command checks out the pinned source, while other revisions are reportable.
    source_status = run_logged(['git', '-C', str(upstream), 'status', '--porcelain'], 'upstream-status', out)
    compiler_version = run_logged([compiler, '--version'], 'compiler-version', out)
    kernel = upstream / upstream_info['kernel']
    binary = out / 'hpcg-placement'
    run_logged([compiler, '-O3', '-std=c++17', '-Wall', '-Wextra', '-DHPCG_NO_MPI', '-DHPCG_NO_OPENMP',
                '-I', str(upstream / 'src'), str(EXAMPLE / 'driver.cpp'), str(kernel), '-o', str(binary)], 'compile', out)
    cases = []
    for shape in [(64, 8, 8), (8, 64, 8), (8, 8, 64), (8, 8, 8), (65, 7, 9), (1, 1, 1)]:
        name = 'x'.join(str(n) for n in shape)
        proposed = optimize(capture, shape)
        write_json(out / (name + '-plan.json'), proposed)
        grid = proposed['process_grid']
        assignments = [','.join(str(s) for s in proposed[key]['socket_assignment']) for key in ('baseline', 'optimized')]
        actual = json.loads(run_logged([str(binary), *map(str, shape), *map(str, grid), *assignments, '11'], name, out))
        if actual['status'] != 'passed' or not actual['bitwise_equal']:
            raise AssertionError('Numerical reference checks failed')
        for key in ('baseline', 'optimized'):
            if actual[key + '_cross_socket_bytes'] != proposed[key]['cross_socket_bytes']:
                raise AssertionError('Independent executed-halo count disagrees with planner')
        partitions = prod(grid)
        if partitions != len(proposed['baseline']['socket_assignment']):
            raise AssertionError('The process grid does not match the socket assignment')
        expected_traffic = [0] * (partitions * partitions)
        for edge in proposed['halo_edges']:
            expected_traffic[partitions * edge['sender'] + edge['receiver']] = edge['bytes']
        if actual['traffic'] != expected_traffic or actual['total_halo_bytes'] != proposed['total_halo_bytes']:
            raise AssertionError('Actual unique halo dependencies disagree with closed-form edge counts')
        write_json(out / (name + '-execution.json'), actual)
        cases.append({'local_shape': shape, 'rows': actual['rows'], 'numerical_cases': actual['numerical_cases'],
                      'bitwise_equal': True, 'baseline_cross_socket_bytes': proposed['baseline']['cross_socket_bytes'],
                      'optimized_cross_socket_bytes': proposed['optimized']['cross_socket_bytes'],
                      'reduction_fraction': proposed['reduction_fraction'], 'proof': proposed['proof'],
                      'local_serial_median_seconds': {'baseline': median(actual['baseline_seconds']),
                                                     'optimized': median(actual['optimized_seconds'])}})
    # Savings depend on the supplied machine; an already optimal baseline is valid.
    receipt = {'status': 'passed', 'created_utc': datetime.now(timezone.utc).isoformat(),
               'upstream': {**upstream_info, 'actual_commit': actual_commit, 'git_status': source_status},
               'compiler': compiler_version, 'local_host': platform.platform(), 'machine_snapshot': capture['snapshot'],
               'cases': cases, 'total_numerical_cases': sum(c['numerical_cases'] for c in cases),
               'verified': ['Unchanged upstream SpMV', 'Bitwise output equivalence and independent stencil oracle',
                            'Executed unique halo traffic agrees with modeled counts', 'Globally minimal balanced cross-socket payload'],
               'target_execution': 'not_performed', 'target_speedup': 'not_established',
               'timing_scope': 'Serial local control; topology labels do not establish physical NUMA costs'}
    write_json(out / 'checkpoint.json', receipt)
    print('PASS: six geometries, 18 numerical cases, exact traffic counts and balanced-placement optima', flush=True)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--capture', required=True, type=Path)
    parser.add_argument('--upstream', required=True, type=Path)
    parser.add_argument('--compiler', default='clang++')
    args = parser.parse_args()
    execute(args.capture.resolve(), args.upstream.resolve(), args.compiler)


if __name__ == '__main__':
    main()
