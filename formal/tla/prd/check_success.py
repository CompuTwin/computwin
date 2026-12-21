#!/usr/bin/env python3
"""Require a concrete checked release path, and detect a reject-all mutation.

The positive run deliberately violates NoSuccessfulReleaseYet. Its counterexample
is an existential success witness, NOT an exhaustive safety or liveness proof.
The normal CompuTwinPRD.cfg run remains required for universal bounded properties.
"""
import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent


def execute(source, config, name, logs):
    with tempfile.TemporaryDirectory(prefix='prd-success-') as tmp:
        directory = Path(tmp)
        spec = directory / 'CompuTwinPRD.tla'
        spec.write_text(source)
        cfg = directory / 'model.cfg'
        cfg.write_text(config)
        result = subprocess.run([
            os.environ.get('TLC', 'tlc'), str(spec), '-config', str(cfg),
            '-metadir', str(directory / 'states'),
            '-workers', os.environ.get('TLC_WORKERS', 'auto'), '-deadlock',
        ], cwd=directory, capture_output=True, text=True,
            # The typed-hierarchy/scope/constraint model (RT-ARCH-002/039/071)
            # has about 1.1M distinct states; complete reject-all runs need
            # more than the former 300 s two-worker budget.
            timeout=int(os.environ.get('TLC_TIMEOUT', '1800')))
        output = result.stdout + result.stderr
        (logs / (name + '.log')).write_text(output)
        return result.returncode, output


def state_counts(output):
    counts = re.findall(
        r'([\d,]+) states? generated, ([\d,]+) distinct states? found, ([\d,]+) states? left on queue',
        output,
    )
    if not counts:
        return None
    return tuple(int(n.replace(',', '')) for n in counts[-1])


def success_witness(code, output):
    errors = re.findall(r'^Error: (.*)$', output, re.M)
    checked_states = re.findall(r'^/\\ checked = \{([^}]*)\}', output, re.M)
    counts = state_counts(output)
    return (code != 0 and errors == [
                'Invariant NoSuccessfulReleaseYet is violated.',
                'The behavior up to this point is:',
            ]
            and 'State 1:' in output and bool(checked_states)
            and '"ReleaseEvidence"' in checked_states[-1]
            and counts is not None and counts[0] > 0 and counts[1] > 0)


def complete_without_witness(code, output):
    counts = state_counts(output)
    return (code == 0 and 'Model checking completed. No error has been found.' in output
            and re.search(r'^Error:', output, re.M) is None
            and counts is not None and counts[0] > 0 and counts[1] > 0 and counts[2] == 0)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--config', type=Path, default=ROOT / 'CompuTwinPRD_success.cfg',
                        help='success-witness configuration; checked separately from safety models')
    args = parser.parse_args(argv)
    logs = Path(os.environ.get('TLC_META_ROOT', ROOT.parents[2] / 'target/tlc-states'))
    logs.mkdir(parents=True, exist_ok=True)
    source = (ROOT / 'CompuTwinPRD.tla').read_text()
    success_cfg = args.config.read_text()
    result = execute(source, success_cfg, 'prd-success-witness', logs)
    if not success_witness(*result):
        raise SystemExit('No checked release witness; inspect ' + str(logs / 'prd-success-witness.log'))
    print('PASS PRD checked ReleaseEvidence is reachable', flush=True)

    # Change only DecodeCandidate. The baseline safety/completion model accepts
    # this reject-all pipeline; the success witness obligation must not.
    anchor = 'corruptCandidate \\in BOOLEAN'
    if anchor not in source:
        raise SystemExit('DecodeCandidate mutation anchor missing')
    mutant = source.replace(anchor, 'corruptCandidate \\in {TRUE}', 1)
    baseline = execute(mutant, (ROOT / 'CompuTwinPRD.cfg').read_text(), 'prd-reject-all-baseline', logs)
    if not complete_without_witness(*baseline):
        raise SystemExit('Reject-all baseline control failed: inspect logs')
    result = execute(mutant, success_cfg, 'prd-reject-all-success-gate', logs)
    if success_witness(*result) or not complete_without_witness(*result):
        raise SystemExit('Reject-all mutation did not produce complete, witness-free exploration')
    print('PASS PRD reject-all mutation fails success-witness obligation', flush=True)


if __name__ == '__main__':
    main()
