"""Capture actual local target session and application results for the wiki walkthrough."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]


def capture(args):
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    records = []

    def run(name, argv, *, parse_json=True):
        started = time.monotonic()
        result = subprocess.run(list(map(str, argv)), cwd=ROOT, capture_output=True, text=True)
        (out / (name + '.stdout.log')).write_text(result.stdout)
        (out / (name + '.stderr.log')).write_text(result.stderr)
        records.append({'name': name, 'argv': list(map(str, argv)), 'cwd': str(ROOT), 'exit_code': result.returncode, 'elapsed_seconds': time.monotonic() - started})
        result.check_returncode()
        return json.loads(result.stdout) if parse_json else result.stdout

    receipt = {'format': 'computwin.wiki-capture-checkpoint.v1', 'status': 'in_progress', 'commands': records, 'system_models': {}}
    try:
        binaries = {'computwin': args.cli.resolve(), 'capture_cli': args.bundle.resolve() / 'bin/computwin'}
        def digest(path):
            value = hashlib.sha256()
            with path.open('rb') as source:
                for chunk in iter(lambda: source.read(1024 * 1024), b''):
                    value.update(chunk)
            return value.hexdigest()
        receipt['binary_sha256'] = {name: digest(path) for name, path in binaries.items()}
        cases = []
        seal_digests = {}
        for name in ['numa', 'numa-interleaved']:
            graph = out / (name + '.graph')
            run(name + '-build', [args.cli.resolve(), 'build',
                ROOT / 'examples/designs' / name / 'design.v', '-o', graph], parse_json=False)
            pairs = [(graph / model, graph / 'trust' / seal) for model, seal in (
                ('model.sqlite', 'model.sqlite.json'), ('system-model.json', 'system-model.json'),
            ) if (graph / model).is_file()]
            if len(pairs) != 1 or not pairs[0][1].is_file():
                raise ValueError(f'Expected one sealed system model in {graph}')
            model, seal = pairs[0]
            seal_digests[seal] = digest(seal)
            receipt['system_models'][name] = {'path': str(model), 'sha256': digest(model)}
            facts = out / (name + '.json')
            run(name + '-capture', ['node', ROOT / 'scripts/capture_machine.mjs',
                '--bundle', args.bundle.resolve(), '--machine', model,
                '--root', graph, '--owner', 'host',
                '--scratch', out / (name + '-scratch'), '--out', facts, '--numa-facts'])
            result = run(name + '-execute', [args.python, ROOT / 'docs/wiki/assets/stencil-demo.py', facts, '--shape', '64', '8', '8'])
            if result['status'] != 'passed' or not result['all_outputs_equal']:
                raise ValueError('The demonstration did not pass its numerical comparison')
            machine = json.loads(facts.read_text())
            transcript = json.loads(Path(str(facts) + '.capture.json').read_text())
            cases.append({'machine': name, 'facts': machine['domains'], 'result': result,
                          'inspected_components': len(transcript['details']),
                          'native_calls': [call['tool'] for call in transcript['calls']]})
        if cases[0]['result']['numerical_cases'] != cases[1]['result']['numerical_cases']:
            raise ValueError('Model variation changed numerical results')
        if cases[0]['result']['partition_to_domain'] == cases[1]['result']['partition_to_domain']:
            raise ValueError('The selected model variation did not change the mapping')
        public = {'format': 'computwin-wiki-demonstration-v1', 'created_utc': datetime.now(timezone.utc).isoformat(),
                  'status': 'passed', 'scope': 'Recorded real local target session captures and Python process execution; physical affinity unbound',
                  'shape': [64, 8, 8], 'source': 'examples/designs/{numa,numa-interleaved}', 'cases': cases}
        if receipt['binary_sha256'] != {name: digest(path) for name, path in binaries.items()}:
            raise ValueError('Producer or client binary changed during recording')
        for model in receipt['system_models'].values():
            if digest(Path(model['path'])) != model['sha256']:
                raise ValueError('System model changed during recording')
        if any(digest(seal) != initial for seal, initial in seal_digests.items()):
            raise ValueError('System model seal changed during recording')
        (out / 'demonstration.json').write_text(json.dumps(public, indent=2) + '\n')
        receipt['status'] = 'passed'
        print(json.dumps({'status': 'passed', 'directory': str(out)}))
    except Exception as error:
        receipt['status'] = 'failed'
        receipt['error'] = repr(error)
        raise
    finally:
        (out / 'checkpoint.json').write_text(json.dumps(receipt, indent=2) + '\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', type=Path, required=True, help='Native CompuTwin producer executable')
    parser.add_argument('--bundle', type=Path, required=True)
    parser.add_argument('--python', default=sys.executable)
    parser.add_argument('--out', type=Path, required=True)
    capture(parser.parse_args())


if __name__ == '__main__':
    main()
