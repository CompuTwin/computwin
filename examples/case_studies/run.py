"""CLI service and sequential case-study workflow. No downloads or cluster access."""
import argparse
from datetime import datetime, timezone
import importlib
from pathlib import Path
import platform
import sys
from .io import read_json, write_json, create_run_directory, ensure_directory

ROOT = Path(__file__).resolve().parents[2]
IMPLEMENTED = ['hpcg-placement', 'fused-norm', 'block-spmv', 'cached-inference', 'ring-reduce', 'transpose', 'rack-aggregation']


def execute(cases, inputs):
    parent = ROOT / 'build/experiments/case-studies'
    out = create_run_directory(parent)
    print('Evidence:', out, flush=True)
    results = []
    try:
        for case in dict.fromkeys(cases):
            directory = out / case
            ensure_directory(directory)
            module = importlib.import_module('examples.case_studies.' + case.replace('-', '_'))
            result = module.execute(inputs, directory)
            write_json(directory / 'result.json', result)
            results.append({'case': case, 'status': result['status'], 'result': str(directory / 'result.json')})
            print(case, result['status'], flush=True)
            if result['status'] != 'passed':
                raise RuntimeError(f"{case} reported {result['status']}: {result.get('reason', 'Case did not complete successfully')}")
    except Exception as error:
        write_json(out / 'checkpoint.json', {'status': 'failed', 'completed': results,
                                           'error_type': type(error).__name__, 'error': str(error)})
        raise
    write_json(out / 'checkpoint.json', {'status': 'passed', 'created_utc': datetime.now(timezone.utc).isoformat(),
                                       'host': platform.platform(), 'python': sys.version,
                                       'development_provenance': {'handoff_correction': 'The coordinator confirmed gpt-6.1-sol at medium via the explicit CLI override for this development session. config.toml only supplied defaults.',
                                                                  'scope': 'Development-session provenance; the benchmark does not invoke an assistant model'},
                                       'cases': results, 'target_execution': 'not_performed'})
    return out


def prepare_inputs(cases, inputs):
    """Process: interpret optional inputs and resolve shared source-manifest entries."""
    fixtures = Path(__file__).with_name('fixtures')
    for name in ('numa', 'nvl', 'datacenter'):
        if inputs[name] is None:
            inputs[name] = fixtures / (name + '.json')
    requirements = {'hpcg-placement': ['hpcg'], 'fused-norm': ['hpcg'], 'block-spmv': ['hpcg'],
                    'cached-inference': ['sources'], 'ring-reduce': ['sources'], 'transpose': ['sources'],
                    'rack-aggregation': []}
    if inputs['hpcg'] is None and inputs['sources'] is not None:
        sources = {s['name']: s for s in read_json(inputs['sources'])}
        if 'hpcg' in sources:
            inputs['hpcg'] = Path(sources['hpcg']['path'])
    missing = sorted({name for case in cases for name in requirements[case] if inputs[name] is None})
    if missing:
        raise ValueError('Selected cases require ' + ', '.join('--' + name for name in missing))
    return inputs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cases', nargs='+', choices=IMPLEMENTED, default=IMPLEMENTED)
    for name in ('numa', 'nvl', 'datacenter', 'sources', 'hpcg'):
        parser.add_argument('--' + name, type=Path)
    parser.add_argument('--compiler', default='clang++')
    args = parser.parse_args()
    inputs = {name: value.resolve() if isinstance(value, Path) else value
              for name, value in vars(args).items() if name != 'cases'}
    try:
        inputs = prepare_inputs(args.cases, inputs)
    except ValueError as error:
        parser.error(str(error))
    execute(args.cases, inputs)


if __name__ == '__main__':
    main()
