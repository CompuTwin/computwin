#!/usr/bin/env python3
"""Build a current native reference and retain exact source/output hash evidence."""
import argparse
import datetime
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from check_reference_architectures import (
    DATACENTER_BUDGET_SCOPE, SCENARIOS, audit_datacenter_target, audit_model, audit_numa_target, audit_nvl72_target,
    audit_saved_datacenter_power, datacenter_rack_paths, digest, require, source_inputs,
)
from verify_toolkit import sealed_model_files



def audit_detached_datacenter(cli, model, sha256, receipt, *, racks=None, page_size=256):
    # Reuse the v1 client so snapshot admission, typed errors and timeouts
    # are handled the same way as in other source-free Python workflows.
    client_path = Path(__file__).resolve().parents[1] / 'python/computwin_topology/src'
    sys.path.insert(0, str(client_path))
    try:
        from computwin_topology.target import TargetSession
    finally:
        sys.path.remove(str(client_path))

    expected = {'uri': model.as_uri(), 'sha256': 'sha256:' + sha256}
    reader = {'argv': [str(cli), 'target', 'session', str(model), '--frozen'],
              'queries': 0, 'verified': False}
    receipt['population_reader'] = reader
    require(digest(model) == sha256, 'target model bytes differ from the captured seal')
    old_yosys = os.environ.get('COMPUTWIN_YOSYS')
    os.environ['COMPUTWIN_YOSYS'] = '/disabled/source-free-yosys'
    try:
        session = TargetSession(model, executable=str(cli), timeout=90, frozen=True)
    finally:
        if old_yosys is None:
            del os.environ['COMPUTWIN_YOSYS']
        else:
            os.environ['COMPUTWIN_YOSYS'] = old_yosys
    with session:
        def source_matches(result):
            source = result['source']
            require(source['kind'] == 'system_model'
                    and {key: source[key] for key in expected} == expected,
                    'target did not read the detached artifact')

        description = session.describe()
        source_matches(description)
        reader['snapshot'] = description['snapshot']
        reader['source'] = description['source']
        reader['environment_overrides'] = {'COMPUTWIN_YOSYS': '/disabled/source-free-yosys'}

        def query(operation, arguments):
            reader['queries'] += 1
            reply = session.query(operation, **arguments)
            source_matches(reply)
            return reply

        population = audit_datacenter_target(query, racks, page_size)
        reader['verified'] = session.verify()['verified']
        return population

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('scenario', choices=SCENARIOS)
    parser.add_argument('--native-root', type=Path, required=True)
    parser.add_argument('--cli', type=Path, required=True, help='Explicit native producer executable')
    parser.add_argument('--output-dir', type=Path)
    parser.add_argument('--power-only', action='store_true', help='Audit the 200 MW endpoint budget without the full population audit')
    args = parser.parse_args()
    if args.power_only and args.scenario != 'datacenter-200mw':
        parser.error('--power-only applies to datacenter-200mw')
    native = args.native_root.resolve()
    output = args.output_dir.resolve() if args.output_dir else Path(tempfile.mkdtemp(prefix='computwin-reference-')).resolve()
    if args.output_dir:
        require(any(output.is_relative_to(root) and output != root for root in
                    (Path('/tmp').resolve(), Path(tempfile.gettempdir()).resolve())), 'output must be temporary')
        output.mkdir(parents=True, exist_ok=False)
    receipt = {'scenario': args.scenario, 'status': 'running', 'commands': [], 'production_mcp': 'not_run', 'vscode': 'not_run',
               'started_utc': datetime.datetime.now(datetime.timezone.utc).isoformat()}
    code = 1
    try:
        sources = source_inputs(native, args.scenario)
        receipt['source_sha256'] = sources
        receipt['producer'] = {'path': str(args.cli.resolve()), 'sha256': digest(args.cli)}
        receipt['cargo_lock_sha256'] = digest(native / 'Cargo.lock')
        graph = output / 'native.graph'
        design = native / 'examples/designs' / SCENARIOS[args.scenario]['design'] / 'design.v'
        cli = str(args.cli.resolve())

        def run(name, *arguments, cwd=output, env=None):
            command = [cli, *map(str, arguments)]
            result = subprocess.run(command, cwd=cwd, capture_output=True, text=True, timeout=900,
                                    env=None if env is None else {**os.environ, **env})
            record = {'argv': command, 'exit_code': result.returncode, 'cwd': str(cwd)}
            if env:
                record['environment_overrides'] = env
            receipt['commands'].append(record)
            (output / f'{name}.stdout.log').write_text(result.stdout)
            (output / f'{name}.stderr.log').write_text(result.stderr)
            require(result.returncode == 0, f'{name} failed; see {name}.stderr.log')
            return result.stdout

        run('build', 'build', design, '-o', graph, cwd=native)
        model, sealed = sealed_model_files(graph)
        receipt['sealed_artifact_sha256'] = sealed
        if args.scenario != 'datacenter-200mw' or model.name == 'model.sqlite':
            detached = output / 'detached.graph'
            (detached / 'trust').mkdir(parents=True)
            for path in sealed:
                shutil.copyfile(graph / path, detached / path)
            detached_model = detached / model.name
            require(sealed_model_files(detached) == (detached_model, sealed), 'detached seal differs')

            def query(operation, arguments):
                name = f'target-{operation}-{len(receipt["commands"])}'
                response = json.loads(run(name, 'target', 'query', detached_model,
                                          '--operation', operation, '--arguments', json.dumps(arguments), '--json'))
                require(response['source']['uri'] == detached_model.as_uri()
                        and response['source']['sha256'] == 'sha256:' + sealed[model.name],
                        'target query did not read the detached artifact')
                return response

            if args.scenario == 'datacenter-200mw':
                expected_count = len(datacenter_rack_paths())
                budget = json.loads(run('inspect-power-budget', 'inspect', detached_model,
                                        '--power-budget', DATACENTER_BUDGET_SCOPE,
                                        '--member-limit', expected_count,
                                        env={'COMPUTWIN_YOSYS': '/disabled/source-free-yosys'}))
                receipt['endpoint_power'] = audit_saved_datacenter_power(budget)
                if not args.power_only:
                    receipt['population'] = audit_detached_datacenter(cli, detached_model, sealed[model.name], receipt)
            elif args.scenario == 'dual-epyc-9654-nps4':
                population = query('list', {'kinds': ['device', 'internal_component', 'internal_port', 'fabric_port',
                                                     'service_resource'], 'page_size': 128, 'include_properties': True})
                connections = query('connections', {'entity': {'kind': 'device', 'path': 'host'}, 'direction': 'both',
                                                    'include_internal_ports': True, 'page_size': 128})
                receipt['population'] = audit_numa_target(population, connections)
            else:
                receipt['population'] = audit_nvl72_target(query)
            require(sealed_model_files(detached) == (detached_model, sealed), 'detached seal changed while querying')
        else:
            require(not args.power_only, '--power-only requires a sealed term model')
            require(model.name == 'system-model.json', 'this population audit still requires flat model facts')
            receipt['population'] = audit_model(args.scenario, json.loads(model.read_text()))
        require(sealed_model_files(graph) == (model, sealed), 'producer seal changed while auditing')
        require(source_inputs(native, args.scenario) == sources, 'authoring dependencies changed during build')
        require(digest(args.cli) == receipt['producer']['sha256'], 'producer changed during build')
        require(digest(native / 'Cargo.lock') == receipt['cargo_lock_sha256'], 'Cargo.lock changed during build')
        receipt['status'] = 'passed_endpoint_power' if args.power_only else 'passed_native_preflight'
        code = 0
    except (Exception, KeyboardInterrupt) as error:
        receipt.update(status='failed', error=f'{type(error).__name__}: {error}')
        code = 130 if isinstance(error, KeyboardInterrupt) else 1
    finally:
        receipt['finished_utc'] = datetime.datetime.now(datetime.timezone.utc).isoformat()
        (output / 'receipt.json').write_text(json.dumps(receipt, indent=2)+'\n')
        print(json.dumps({'status': receipt['status'], 'evidence': str(output)}))
    return code


if __name__ == '__main__':
    sys.exit(main())
