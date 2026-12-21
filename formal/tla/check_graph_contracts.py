#!/usr/bin/env python3
"""Behavioral controls for the reachability and graph-composition contracts."""
import os
from pathlib import Path
import re

from check_allocation_contracts import run

ROOT = Path(__file__).resolve().parent


def main():
    logs = Path(os.environ.get('TLC_META_ROOT', ROOT.parents[1] / 'target/tlc-states'))
    logs.mkdir(parents=True, exist_ok=True)
    mutations = [
        ('GraphReachability', 'remove_spine_cables',
         r'Cables == LocalCables \\cup SpineCables', 'Cables == LocalCables', 'ComputeReachability'),
        ('PipelineComposition', 'fabricate_vertex_count',
         r"totalVertices' = Cardinality\(vertices'\)", "totalVertices' = 1", 'ExactCounts'),
        ('PipelineComposition', 'reject_every_candidate',
         r'stage\' = IF vertices = ExpectedVertices /\\ edges = ExpectedEdges THEN "accepted" ELSE "rejected"',
         "stage' = \"rejected\"", 'DecisionCorrect'),
        ('ExteriorPlaneReachability', 'ignore_named_transit_cut',
         r'Cable\(h\) # failed', 'TRUE', 'SingleCutPairs'),
        ('ExteriorPlaneReachability', 'ignore_miswired_landing',
         r'THEN Pin\(1,1,14\)', 'THEN Pin(0,1,13)', 'MiswiredPairs'),
    ]
    exterior_counterexamples = {
        'ignore_named_transit_cut': ('Cut', 'FALSE', 'bridges[0]/transit'),
        'ignore_miswired_landing': ('Miswire', 'TRUE', ''),
    }
    failures = []
    for module, name, pattern, replacement, invariant in mutations:
        source = (ROOT / (module + '.tla')).read_text()
        changed, count = re.subn(pattern, lambda _: replacement, source)
        if count != 1:
            raise SystemExit(f'Mutation {name} must apply exactly once (got {count})')
        try:
            receipt = 'graph-mutation-' + name
            run(module, changed, (ROOT / (module + '.cfg')).read_text(),
                receipt, logs, invariant,
                initial_variables=('failedCable', 'failedNodes')
                if module == 'GraphReachability' else ())
            if name in exterior_counterexamples:
                action, miswired, cable = exterior_counterexamples[name]
                output = (logs / (receipt + '.log')).read_text()
                state = re.search(r'^State 2: <(\w+) line [^\n]*>\n((?:/\\ [^\n]+\n)+)',
                                  output, re.M)
                expected = {f'/\\ miswired = {miswired}', f'/\\ failed = "{cable}"'}
                if not state or state[1] != action or set(state[2].splitlines()) != expected:
                    raise SystemExit(f'FAIL {receipt}: missing concrete {action} counterexample')
        except SystemExit as error:
            failures.append(str(error))
    if failures:
        raise SystemExit('\n'.join(failures))


if __name__ == '__main__':
    main()
