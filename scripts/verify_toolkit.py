"""Exercise a copied toolkit outside its checkout, keeping commands and failed runs."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time


def validate_toolkit_manifest(manifest):
    if not isinstance(manifest, dict) or manifest.get('format') != 'computwin.development-toolkit.v1':
        raise ValueError('unsupported toolkit format')


def sha256_file(path):
    digest = hashlib.sha256()
    with path.open('rb') as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b''):
            digest.update(chunk)
    return digest.hexdigest()


def sealed_model_files(graph):
    """Select the published artifact and verify the digest in its own seal."""
    pairs = [(graph / model, graph / 'trust' / seal) for model, seal in (
        ('model.sqlite', 'model.sqlite.json'), ('system-model.json', 'system-model.json'),
    ) if (graph / model).is_file()]
    if len(pairs) != 1 or not pairs[0][1].is_file():
        raise ValueError(f'Expected one sealed system model in {graph}')
    model, seal = pairs[0]
    model_digest = sha256_file(model)
    seal_bytes = seal.read_bytes()
    seal_value = json.loads(seal_bytes)
    if not isinstance(seal_value, dict) or seal_value.get('sha256') != model_digest:
        raise ValueError(f'Sealed system model digest mismatch in {graph}')
    return model, {model.relative_to(graph).as_posix(): model_digest,
                   seal.relative_to(graph).as_posix(): hashlib.sha256(seal_bytes).hexdigest()}


def verify(args):
    evidence = args.out.resolve()
    evidence.mkdir(parents=True, exist_ok=False)
    report = {'status': 'in_progress', 'checks': [],
              'scope': 'Relocated wheel, live CLI target sessions, C/MPI and recipe workflows'}
    env = dict(os.environ)
    env.pop('PYTHONPATH', None)
    env['PYTHONNOUSERSITE'] = '1'

    def record():
        (evidence / 'checkpoint.json').write_text(json.dumps(report, indent=2) + '\n')

    def run(name, argv, expected=0, timeout=300):
        command = {'name': name, 'argv': list(map(str, argv)), 'cwd': str(bundle), 'exit_code': None}
        report['checks'].append(command)
        started = time.monotonic()
        record()
        try:
            result = subprocess.run(command['argv'], cwd=bundle, env=env, capture_output=True, text=True, timeout=timeout)
        except (OSError, subprocess.TimeoutExpired) as error:
            command['error'] = str(error)
            raise
        finally:
            command['elapsed_seconds'] = time.monotonic() - started
            record()
        command['exit_code'] = result.returncode
        (evidence / (name + '.stdout.log')).write_text(result.stdout)
        (evidence / (name + '.stderr.log')).write_text(result.stderr)
        record()
        print(name, result.returncode, flush=True)
        if result.returncode != expected:
            raise RuntimeError(f'{name}: expected exit {expected}, got {result.returncode}; see {evidence}')
        return result.stdout

    try:
        manifest = json.loads((args.bundle.resolve() / 'manifest.json').read_text())
        validate_toolkit_manifest(manifest)
        missing = [tool for tool in ('node', 'mpicc', 'mpirun') if shutil.which(tool) is None]
        if missing:
            report['status'] = 'unavailable'
            raise RuntimeError('Install the selected local prerequisites on PATH: ' + ', '.join(missing))
        # Keep the copied candidate and failed runs for inspection. No checkout
        # path is added to imports or used as the command working directory.
        relocation = Path(tempfile.mkdtemp(prefix='computwin-toolkit-relocation-')).resolve()
        bundle = relocation / 'toolkit'
        report['relocation'] = str(relocation)
        shutil.copytree(args.bundle.resolve(), bundle)
        # First launch of a copied/ad-hoc signed macOS executable can trigger
        # host verification. Record preparation separately; protocol deadlines
        # and subsequent native capture checks retain their ordinary limits.
        run('startup-producer', [bundle / 'producer/bin/computwin', '--version'], timeout=120)
        python = relocation / 'venv/bin/python'
        cli = [python, '-m', 'examples.workloads']
        run('venv', [sys.executable, '-m', 'venv', python.parents[1]])
        wheels = sorted((bundle / 'wheels').glob('*.whl'))
        if len(wheels) != 2:
            raise ValueError('Expected the topology and annotation wheels in wheels/')
        run('install', [python, '-m', 'pip', 'install', '--no-index', *wheels])
        imported = json.loads(run('imports', [python, '-c',
            'import json,computwin_topology,memdev_hints; '
            'print(json.dumps([computwin_topology.__file__,memdev_hints.__file__]))']))
        assert all(Path(path).is_relative_to(python.parents[1]) for path in imported)
        run('facts-only-wheel', [python, '-I', '-c',
            "import importlib.util; "
            "assert all(importlib.util.find_spec('computwin_topology.' + name) is None "
            "for name in ('llm', 'stencil', 'execution', 'launch'))"])

        results = []
        for model in ('numa', 'numa-interleaved'):
            result = json.loads(run(model, [*cli, 'run', f'examples/portable-stencil/machines/{model}.json',
                                           '--shape', 64, 8, 8]))
            assert result['result']['status'] == 'passed' and result['result']['all_outputs_equal']
            results.append(result)
        assert results[0]['result']['numerical_cases'] == results[1]['result']['numerical_cases']
        assert results[0]['plan']['optimized']['placement'] != results[1]['plan']['optimized']['placement']
        assert results[0]['plan']['reduction_bytes'] == 32256
        assert results[1]['plan']['reduction_bytes'] == 0

        work = bundle / 'build'
        work.mkdir()
        for kind, design, owner in [('numa', 'fill-in-cpu-node', 'Lab/FillIn/machine/host'),
                                    ('nvl', 'fill-in-gpu-node', 'Lab/FillIn/node0/accelerator')]:
            scratch = work / (kind + '-scratch')
            capture = work / (kind + '-capture.json')
            graph = work / (kind + '.graph')
            run(kind + '-build', [bundle / 'producer/bin/computwin', 'build',
                bundle / 'examples/designs' / design / 'design.v', '-o', graph])
            model_path, sealed = sealed_model_files(graph)
            # The consumer runs with authoring inputs hidden and HDL disabled.
            authored = bundle / 'examples/designs' / design
            hidden = work / (design + '-authored')
            authored.rename(hidden)
            saved_yosys = env.get('COMPUTWIN_YOSYS')
            env['COMPUTWIN_YOSYS'] = str(work / 'disabled-yosys')
            try:
                run(kind + '-capture', ['node', 'capture_machine.mjs', '--bundle', bundle / 'producer',
                    '--machine', model_path, '--root', graph, '--owner', owner,
                    '--scratch', scratch, '--out', capture, '--kind', 'device' if kind == 'nvl' else kind])
            finally:
                hidden.rename(authored)
                if saved_yosys is None:
                    env.pop('COMPUTWIN_YOSYS', None)
                else:
                    env['COMPUTWIN_YOSYS'] = saved_yosys
            if sealed_model_files(graph) != (model_path, sealed):
                raise RuntimeError('Sealed model changed during capture')
            source = json.loads(capture.read_text())['source']
            model_name = model_path.relative_to(graph).as_posix()
            if (source['uri'] != model_path.resolve().as_uri()
                    or source['sha256'] != 'sha256:' + sealed[model_name]):
                raise RuntimeError('Capture did not identify the verified sealed model')
            report.setdefault('sealed_models', {})[kind] = sealed
            assert not list(scratch.iterdir()), 'Owned capture scratch was not released'

        mapping = work / 'stencil-mapping.json'
        run('mapping', [*cli, 'plan', work / 'numa-capture.json', '--shape', 64, 8, 8, '--mapping', mapping])
        binary = work / 'mapping-program'
        run('compile', ['mpicc', '-O2', '-std=c11', '-Wall', '-Werror', '-o', binary,
            'examples/mpi-mapping/main.c', 'examples/mpi-mapping/vendor/yyjson/yyjson.c'])
        mpi = json.loads(run('mpi', ['mpirun', '--oversubscribe', '--bind-to', 'none', '-n', 8, binary, mapping]))
        assert mpi['status'] == 'ok'
        assert mpi['numerical_cases'] == results[0]['result']['numerical_cases']
        assert mpi['physical_numa_binding'] == 'not_performed'

        launch = work / 'launch-mapping.json'
        run('configured-local-plan', [*cli, 'infer', bundle / 'contracts/topology/examples/gpu-capture.json',
            '--mode', 'inference', '--model', 'examples/llm-topology/model-70b.json', '--launch-map', launch])
        commands = json.loads(run('configured-local-recipe', [*cli, 'launch', launch, '--model', 'example-model']))
        assert commands['executed'] is False and commands['status'] == 'ready'
        previous = launch.read_bytes()
        missing = json.loads(run('unknown-gpu-count', [*cli, 'infer', work / 'nvl-capture.json',
            '--mode', 'inference', '--model', 'examples/llm-topology/model-70b.json', '--launch-map', launch], 2))
        assert missing['status'] == 'unsupported' and 'GPU components were not captured' in missing['reason']
        assert launch.read_bytes() == previous

        with tarfile.open(bundle / 'sources/computwin.tar.gz') as archive:
            members = set(archive.getnames())
            for required in ('Cargo.toml', 'package.json',
                             'crates/fabric-cli/src/main.rs',
                             'examples/mpi-mapping/vendor/yyjson/LICENSE'):
                assert 'computwin/' + required in members, required
        for required in ('LICENSE-MIT', 'LICENSE-APACHE', 'THIRD_PARTY.md',
                         'examples/portable-stencil/chapel/main.chpl', 'examples/portable-stencil/julia/main.jl'):
            assert (bundle / required).is_file(), required
        report['status'] = 'passed'
    except Exception as error:
        if report['status'] != 'unavailable':
            report['status'] = 'failed'
        report['error'] = str(error)
        raise
    finally:
        record()
    print(json.dumps({'status': report['status'], 'evidence': str(evidence), 'relocation': str(relocation)}))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bundle', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True, help='New evidence directory; retained on failure')
    verify(parser.parse_args())


if __name__ == '__main__':
    main()
