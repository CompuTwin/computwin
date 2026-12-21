#!/usr/bin/env python3
"""Native successor acceptance witnesses and decision-clause negative controls."""
import os
from pathlib import Path
from check_allocation_contracts import run

ROOT = Path(__file__).resolve().parent


def main():
    source = (ROOT / 'NativePipeline.tla').read_text()
    logs = Path(os.environ.get('TLC_META_ROOT', '/tmp/computwin-native-pipeline'))
    logs.mkdir(parents=True, exist_ok=True)
    # Each production boundary has a reachable accepted candidate. This kills
    # reject-all/vacuous safety implementations without asserting native code
    # refines this bounded abstraction merely because TLC succeeds.
    for kind in ('VerilogProject', 'StructuralJson', 'SavedModelJson'):
        witness = source.replace('input \\in Inputs', f'input \\in {{i \\in Inputs : i.kind = "{kind}"}}', 1)
        witness = witness.replace('=============================================================================',
                                  'NoAcceptedCandidate == decision # "Accepted"\n' + '=' * 77)
        run('NativePipeline', witness,
            'SPECIFICATION Spec\nCHECK_DEADLOCK FALSE\nINVARIANT NoAcceptedCandidate\n',
            'native-accept-' + kind, logs, 'NoAcceptedCandidate')
    mutations = [
        ('kind', 'input.kind \\in NativeKinds', 'TRUE', 'NativeAdmission'),
        ('schema', 'input.schema /\\ input.exact', 'input.exact', 'NativeAdmission'),
        ('source', 'input.schema /\\ input.exact', 'input.schema', 'NativeAdmission'),
        ('capture', 'candidate.captured = Facts', 'TRUE', 'NativeCapturedSource'),
        ('pair', 'candidate.pairs = Pairs /\\ candidate.unique', 'candidate.unique', 'NativeAttachmentBijection'),
        ('occupancy', 'candidate.pairs = Pairs /\\ candidate.unique', 'candidate.pairs = Pairs', 'NativeAttachmentBijection'),
        ('complete', '/\\ candidate.complete', '/\\ TRUE', 'NativeRankLeastComplete'),
        ('rank', '\\A i \\in 0..1: candidate.rank[candidate.selected] <= candidate.rank[i]', 'TRUE', 'NativeRankLeastComplete'),
        ('tie', '(candidate.rank[0] = candidate.rank[1] => candidate.selected = 0)', 'TRUE', 'NativeRankLeastComplete'),
        ('preview', 'input.kind \\in NativeKinds', 'input.kind \\in NativeKinds \\cup {"Preview"}', 'NativePreviewCannotPublish'),
    ]
    # Mutate only the decision predicate; independent invariants stay intact.
    before, rest = source.split('Admissible ==', 1)
    predicate, after = rest.split('Decide ==', 1)
    for name, old, new, invariant in mutations:
        if predicate.count(old) != 1:
            raise SystemExit(f'native mutation {name} must apply exactly once')
        mutant = before + 'Admissible ==' + predicate.replace(old, new, 1) + 'Decide ==' + after
        config = f'SPECIFICATION Spec\nCHECK_DEADLOCK FALSE\nINVARIANT {invariant}\n'
        run('NativePipeline', mutant, config, 'native-mutant-' + name, logs, invariant)


if __name__ == '__main__':
    main()
