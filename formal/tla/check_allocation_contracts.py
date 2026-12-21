#!/usr/bin/env python3
"""Independent plane oracle and behavior mutations for bounded allocators."""
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT.parents[1] / 'deploy/diag'))
from check_tlc_output import state_counts


def initial_counterexample(output, returncode, invariant, variables):
    """TLC omits state counts when a static model fails during initialization."""
    errors = re.findall(r'^Error: (.*)$', output, re.M)
    if returncode == 0 or errors != [
        f'Invariant {invariant} is violated by the initial state:',
    ]:
        return False
    # Require the complete, concrete initial assignment, not just an error label.
    # Callers declare every concrete assignment. The original graph controls
    # pass a tuple of names for empty failure sets; arithmetic controls supply
    # a mapping to exact TLC literals. Unknown or partial traces fail closed.
    state = output.split('by the initial state:\n', 1)[-1]
    assignments, separator, footer = state.partition('\n\n')
    values = variables if isinstance(variables, dict) else dict.fromkeys(variables, '{}')
    expected = {f'/\\ {variable} = {value}' for variable, value in values.items()}
    return (bool(expected) and bool(separator)
            and len(assignments.splitlines()) == len(expected)
            and set(assignments.splitlines()) == expected
            and re.fullmatch(r'Finished in [^\n]+\n?', footer) is not None)


def run(module, source, config, name, logs, invariant=None, initial_variables=()):
    workers = os.environ.get('TLC_WORKERS', '2')
    if re.fullmatch(r'[1-9][0-9]*', workers) is None:
        raise SystemExit('TLC_WORKERS must be a positive integer')
    with tempfile.TemporaryDirectory(prefix='allocation-contract-') as tmp:
        directory = Path(tmp)
        spec = directory / (module + '.tla')
        spec.write_text(source)
        cfg = directory / 'model.cfg'
        cfg.write_text(config)
        result = subprocess.run([
            os.environ.get('TLC', 'tlc'), str(spec), '-config', str(cfg),
            '-metadir', str(directory / 'states'), '-workers', workers, '-deadlock',
        ], cwd=directory, capture_output=True, text=True,
            timeout=int(os.environ.get('TLC_TIMEOUT', '300')))
    output = result.stdout + result.stderr
    logfile = logs / (name + '.log')
    logfile.write_text(output)
    errors = re.findall(r'^Error: (.*)$', output, re.M)
    # Java writes this startup notice to stderr before TLC runs. Appending it
    # to stdout for the raw log puts it after TLC's completion line. Require
    # the complete counterexample on stdout and reject all other stderr.
    initial_stderr_ok = not result.stderr or re.fullmatch(
        r'Picked up JAVA_TOOL_OPTIONS:[^\n]*\n', result.stderr) is not None
    if (invariant and initial_variables and initial_stderr_ok
            and initial_counterexample(result.stdout, result.returncode,
                                       invariant, initial_variables)):
        print(f'PASS {name}: concrete initial-state counterexample', flush=True)
        return
    if invariant is None and (result.returncode != 0 or errors):
        raise SystemExit(f'FAIL {name}: {errors}; inspect {logfile}')
    try:
        generated, distinct, queued = state_counts(output)
    except ValueError as error:
        raise SystemExit(f'FAIL {name}: {error}; inspect {logfile}') from error
    if invariant is None:
        valid = (result.returncode == 0 and not errors and queued == 0
                 and 'Model checking completed. No error has been found.' in output)
    else:
        valid = (result.returncode != 0 and errors == [
            f'Invariant {invariant} is violated.',
            'The behavior up to this point is:',
        ] and 'State 1:' in output)
    if not valid or generated <= 0:
        raise SystemExit(f'FAIL {name}: inspect {logfile}')
    print(f'PASS {name}: {distinct} distinct states', flush=True)


def main():
    logs = Path(os.environ.get('TLC_META_ROOT', ROOT.parents[1] / 'target/tlc-states'))
    logs.mkdir(parents=True, exist_ok=True)
    source = (ROOT / 'ExpansionPipeline.tla').read_text()
    # Define the obligation from endpoint indices, independently of Eligible or
    # the model's PlaneIsolation helper. Two planes must actually be exercised.
    oracle = r'''
ContractPlaneIsolation == \A c \in connections :
    ((c[1][2] - 1) % Planes) = ((c[2][1] - 1) % Planes)
'''
    source, count = re.subn(r'^={4,}\s*$', lambda m: oracle + '\n' + m[0], source, flags=re.M)
    if count != 1:
        raise SystemExit('Cannot locate module terminator for independent oracle')
    config = (ROOT / 'ExpansionPipeline.cfg').read_text()
    config = re.sub(r'Planes\s*=\s*\d+', 'Planes = 2', config)
    config = re.sub(r'NicsPerSource\s*=\s*\d+', 'NicsPerSource = 2', config)
    config += '\nINVARIANT ContractPlaneIsolation\n'
    run('ExpansionPipeline', source, config, 'allocation-independent-planes', logs)

    mutations = [
        ('ExpansionPipeline', 'cross_planes',
         r'Eligible\(sp\) == .*?\nFeasible',
         'Eligible(sp) == AllDstPorts \\ UsedTargets\nFeasible', 'PlaneIsolation'),
        ('PanelDomainAllocation', 'reuse_physical_face',
         r'p \\in Positions \\ UsedPositions',
         'p \\in Positions', 'NoPanelFaceReuse'),
        ('PanelAllocation', 'reject_every_candidate',
         r'/\\ \\A p \\in Panels : UsedFront\(p\) = Positions \\/ UsedBack\(p\) = Positions',
         '/\\ TRUE', 'DecisionCorrect'),
    ]
    for module, name, pattern, replacement, invariant in mutations:
        source = (ROOT / (module + '.tla')).read_text()
        changed, count = re.subn(pattern, lambda _: replacement, source, flags=re.S)
        if count != 1:
            raise SystemExit(f'Mutation {name} must apply exactly once (got {count})')
        config = (ROOT / (module + '.cfg')).read_text()
        run(module, changed, config, 'allocation-mutation-' + name, logs, invariant)


if __name__ == '__main__':
    main()
