#!/usr/bin/env python3
"""Independent rack ownership oracle for bounded full-isolation placement."""
import os
from pathlib import Path
import re

from check_allocation_contracts import run

ROOT = Path(__file__).resolve().parent


def main():
    logs = Path(os.environ.get('TLC_META_ROOT', ROOT.parents[1] / 'target/tlc-states'))
    logs.mkdir(parents=True, exist_ok=True)
    source = (ROOT / 'PhysicalIsolation.tla').read_text()
    oracle = r"""
ContractPlaneRackOwnership ==
    (\A t \in Trays, p \in Planes : assignment[t][p] \in 0..(NumLeafRacks-1)) =>
        \A a,b \in Trays, p,q \in Planes : assignment[a][p] = assignment[b][q] => p = q
"""
    source, count = re.subn(r'^={4,}\s*$', lambda m: oracle + '\n' + m[0], source, flags=re.M)
    if count != 1:
        raise SystemExit('Cannot locate PhysicalIsolation module terminator')
    config = (ROOT / 'PhysicalIsolation.cfg').read_text()
    config += '\nINVARIANT ContractPlaneRackOwnership\n'
    run('PhysicalIsolation', source, config, 'physical-independent-ownership', logs)
    mutations = [
        ('lost_rack_offset', r"cursor' = cursor \+ rackCounts\[nextPlane\]",
         "cursor' = cursor", 'NoRackReuse'),
        ('cross_plane_attachment', r"assignment'\[t\]\[p\] \\in OwnedSlots\(p\)",
         "assignment'[t][p] \\in Slots", 'AttachmentUsesOwnedRack'),
        ('reject_every_candidate',
         r'\(IF nextPlane < NumPlanes THEN cursor \+ rackCounts\[nextPlane\] > NumLeafRacks ELSE cursor # NumLeafRacks\)',
         'TRUE', 'DecisionCorrect'),
    ]
    original = (ROOT / 'PhysicalIsolation.tla').read_text()
    config = (ROOT / 'PhysicalIsolation.cfg').read_text()
    for name, pattern, replacement, invariant in mutations:
        changed, count = re.subn(pattern, lambda _: replacement, original)
        if count != 1:
            raise SystemExit(f'Mutation {name} must apply exactly once (got {count})')
        run('PhysicalIsolation', changed, config, 'physical-mutation-' + name, logs, invariant)


if __name__ == '__main__':
    main()
