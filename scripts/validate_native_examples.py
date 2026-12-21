#!/usr/bin/env python3
"""Run every native example and check its explicit validation outcome."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys

OUTCOMES_FORMAT = 'computwin.native-example-outcomes.v1'
VALIDATE_JSON_FORMAT = 'computwin.validate-json/v1'


def unsupported_format(what, found, accepted):
    """The one message every reader gives for a format it does not accept (RT-ARCH-810)."""
    return f'unsupported {what} format: found {found}, accepted {accepted}'


def load_outcomes(root, projects):
    path = root / 'examples/designs/validation-outcomes.json'
    policy = json.loads(path.read_text())
    if policy.get('format') != OUTCOMES_FORMAT:
        raise ValueError(
            unsupported_format('native example outcome policy', policy.get('format'), OUTCOMES_FORMAT))
    if set(policy) != {'format', 'expected_failures'}:
        raise ValueError('malformed native example outcome policy')
    expected = policy['expected_failures']
    if not isinstance(expected, dict) or set(expected) - set(projects):
        raise ValueError('expected outcome references a missing native project')
    for name, outcome in expected.items():
        if (not isinstance(outcome, dict)
                or set(outcome) != {'check_name', 'uncovered_compute_ports'}
                or outcome['check_name'] != 'E2:NicCoverage'
                or type(outcome['uncovered_compute_ports']) is not int
                or outcome['uncovered_compute_ports'] < 1):
            raise ValueError(f'unsupported expected failure for {name}')
    return expected


def check_outcome(result, expected):
    try:
        report = json.loads(result.stdout)
    except (ValueError, TypeError) as error:
        raise ValueError('CLI did not produce a validation JSON report') from error
    if not isinstance(report, dict):
        raise ValueError('CLI output is not a validation report')
    if report.get('format') != VALIDATE_JSON_FORMAT:
        raise ValueError(unsupported_format('validation report', report.get('format'), VALIDATE_JSON_FORMAT))
    if type(report.get('passed')) is not bool or not isinstance(report.get('checks'), list):
        raise ValueError('CLI output is not a validation report')
    errors = []
    for check in report['checks']:
        if (not isinstance(check, dict) or type(check.get('passed')) is not bool
                or check.get('severity') not in {'info', 'warning', 'error'}
                or not isinstance(check.get('check_name'), str)):
            raise ValueError('malformed validation check')
        if check['severity'] == 'error' and not check['passed']:
            errors.append(check)
    if report.get('omitted_findings', 0) != 0 or report.get('display_filter') is not None:
        raise ValueError('validation report omits findings')
    if report.get('summary', {}).get('failed_errors', len(errors)) != len(errors):
        raise ValueError('validation summary disagrees with error inventory')
    if expected is None:
        if result.returncode != 0 or report['passed'] is not True or errors:
            raise ValueError('expected successful native validation')
        return 'passed'
    prefix = rf"{expected['uncovered_compute_ports']} compute NICs not in any connection: \["
    if (result.returncode != 1 or report['passed'] is not False or len(errors) != 1
            or errors[0]['check_name'] != expected['check_name']
            or not isinstance(errors[0].get('message'), str)
            or not re.match(prefix, errors[0]['message'])):
        raise ValueError(f'expected exactly {expected["check_name"]} with {expected["uncovered_compute_ports"]} uncovered compute ports')
    return 'expected failure matched'


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument('--project', action='append', help='Select a bounded subset; default runs every project')
    parser.add_argument('cli', nargs=argparse.REMAINDER, help='CLI argument vector after --')
    args = parser.parse_args(argv)
    cli = args.cli[1:] if args.cli[:1] == ['--'] else args.cli
    if not cli:
        parser.error('supply the CLI argument vector after --')
    root = args.root.resolve()
    projects = {p.parent.name: p.relative_to(root).as_posix()
                for p in sorted((root / 'examples/designs').glob('*/design.json'), key=lambda p: p.as_posix())}
    try:
        if not projects:
            raise ValueError('no native example manifests found')
        expected = load_outcomes(root, projects)
        selected = list(projects) if args.project is None else sorted(set(args.project))
        if set(selected) - set(projects):
            raise ValueError('selected native project does not exist')
        for name in selected:
            print(f'validate native {projects[name]}', flush=True)
            result = subprocess.run([*cli, 'validate', projects[name], '--format', 'json'],
                                    cwd=root, capture_output=True, text=True)
            # Retain diagnostics, including warnings, for successful and expected-negative cases.
            print(result.stdout, end='')
            print(result.stderr, end='', file=sys.stderr)
            outcome = check_outcome(result, expected.get(name))
            print(f'{name}: {outcome}', flush=True)
    except (OSError, ValueError) as error:
        print(f'native example validation failed: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
