#!/usr/bin/env python3
"""Require a real counterexample when reconciliation silently skips every link."""
import os
from pathlib import Path
import re

from check_allocation_contracts import run

ROOT = Path(__file__).resolve().parent


def main():
    source = (ROOT / 'Reconciliation.tla').read_text()
    changed, count = re.subn(
        r'CASE inDesired /\\ inObserved ->.*?\n          \]',
        lambda _: '"skipped"\n          ]', source, flags=re.S,
    )
    if count != 1:
        raise SystemExit(f'All-skipped mutation must apply exactly once (got {count})')
    logs = Path(os.environ.get('TLC_META_ROOT', ROOT.parents[1] / 'target/tlc-states'))
    logs.mkdir(parents=True, exist_ok=True)
    run('Reconciliation', changed, (ROOT / 'Reconciliation.cfg').read_text(),
        'reconciliation-all-skipped', logs, 'ExactClassification')


if __name__ == '__main__':
    main()
