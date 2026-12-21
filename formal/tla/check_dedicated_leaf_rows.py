#!/usr/bin/env python3
"""RT-ARCH-108 dedicated leaf-row obligation: witnesses and checker mutations.

1. The shipped configuration must model-check cleanly.
2. Witness runs prove the bounded model is not vacuous: an accepted state, and
   rejected states for every authored-relation defect class (missing,
   duplicate, empty, out-of-range) and every placement defect class (wrong
   row, shared rack) are each reachable.
3. Mutation runs remove one checker clause at a time; each must make the
   incremental checker disagree with the declarative obligation.
"""
import os
from pathlib import Path
import re

from check_allocation_contracts import run

ROOT = Path(__file__).resolve().parent
MODULE = 'DedicatedLeafRows'

# Witness and mutation runs use the smaller two-plane domain, except the
# missing-plane witness, which needs a third plane to leave one uncovered by
# two nonempty, disjoint, in-range row groups.
CONSTANTS = """CONSTANTS
    NumPlanes = 2
    NumAuthoredRows = 2
    NumPhysicalRows = 2
    NumRouters = 3
    NumRacks = 3
"""

WITNESSES = {
    'NoAcceptedState': 'phase # "accepted"',
    'NoMissingRejection': '~(phase = "rejected" /\\ MissingPlane /\\ ~EmptyGroup /\\ ~OutOfRange /\\ ~DuplicatePlane)',
    'NoDuplicateRejection': '~(phase = "rejected" /\\ DuplicatePlane /\\ ~EmptyGroup /\\ ~OutOfRange /\\ ~MissingPlane)',
    'NoEmptyRejection': '~(phase = "rejected" /\\ EmptyGroup /\\ ~OutOfRange /\\ ~DuplicatePlane /\\ ~MissingPlane)',
    'NoOutOfRangeRejection': '~(phase = "rejected" /\\ OutOfRange /\\ ~EmptyGroup /\\ ~DuplicatePlane /\\ ~MissingPlane)',
    # Valid relation, every plane covered, racks isolated, yet a router lies in
    # a physical row other than the one its plane's authored row binds.
    'NoWrongRowRejection': '~(phase = "rejected" /\\ RelationValid /\\ Covered /\\ RackIsolation /\\ ~RowBijection)',
    'NoSharedRackRejection': '~(phase = "rejected" /\\ RelationValid /\\ Covered /\\ RowBijection /\\ ~RackIsolation)',
    'NoUncoveredRejection': '~(phase = "rejected" /\\ RelationValid /\\ ~Covered /\\ RackIsolation /\\ RowBijection)',
}

MUTATIONS = [
    ('accept_conflicting_binding', r'binding\[r\] \\in \{NoRow, row\}', 'TRUE'),
    ('accept_row_shared_by_authored_rows',
     r'\\A s \\in AuthoredRows : s # r => binding\[s\] # row', 'TRUE'),
    ('accept_shared_rack', r'rackPlane\[rack\] \\in \{NoPlane, p\}', 'TRUE'),
    ('accept_uncovered_plane',
     r'Finish == /\\ phase = "scan" /\\ next = NumRouters /\\ covered = Planes',
     'Finish == /\\ phase = "scan" /\\ next = NumRouters'),
    ('accept_duplicate_plane',
     r'    /\\ \\A r, s \\in AuthoredRows : r < s => groups\[r\] \\cap groups\[s\] = \{\}\n',
     ''),
]


def main():
    logs = Path(os.environ.get('TLC_META_ROOT', ROOT.parents[1] / 'target/tlc-states'))
    logs.mkdir(parents=True, exist_ok=True)
    source = (ROOT / f'{MODULE}.tla').read_text()
    config = (ROOT / f'{MODULE}.cfg').read_text()
    run(MODULE, source, config, 'dedicated-leaf-rows', logs)

    definitions = ''.join(f'{name} == {body}\n' for name, body in WITNESSES.items())
    witness_source, count = re.subn(
        r'^={4,}\s*$', lambda m: definitions + m[0], source, flags=re.M)
    if count != 1:
        raise SystemExit(f'Cannot locate {MODULE} module terminator')
    for name in WITNESSES:
        constants = CONSTANTS
        if name == 'NoMissingRejection':
            constants = CONSTANTS.replace('NumPlanes = 2', 'NumPlanes = 3')
        witness_config = f'SPECIFICATION Spec\n{constants}INVARIANTS\n    TypeOK\n    {name}\n'
        run(MODULE, witness_source, witness_config, 'dedicated-leaf-rows-witness-' + name,
            logs, name)

    mutation_config = (f'SPECIFICATION Spec\n{CONSTANTS}'
                       'INVARIANTS\n    TypeOK\n    DecisionCorrect\n')
    for name, pattern, replacement in MUTATIONS:
        changed, count = re.subn(pattern, lambda _: replacement, source)
        if count != 1:
            raise SystemExit(f'Mutation {name} must apply exactly once (got {count})')
        run(MODULE, changed, mutation_config, 'dedicated-leaf-rows-mutation-' + name,
            logs, 'DecisionCorrect')


if __name__ == '__main__':
    main()
