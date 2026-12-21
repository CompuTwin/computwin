"""One local CPU process per planned placement unit executes the reviewed upstream ring and new variants."""
import argparse
import ast
import json
import math
import os
from pathlib import Path
import textwrap
from time import perf_counter
import torch
import torch.distributed as dist
from .ring_reduce import grouped_order, payload_trace, external_payload
from .io import read_text


class RingTransport:
    """Protocol adapter: translate logical neighbors, retain actual send payloads."""
    def __init__(self, order):
        self.order = order
        self.rank = order.index(dist.get_rank())
        self.messages = []

    def get_rank(self):
        return self.rank

    def get_world_size(self):
        return len(self.order)

    def isend(self, tensor, dst):
        self.messages.append({'sender': dist.get_rank(), 'receiver': self.order[dst],
                              'bytes': tensor.numel() * tensor.element_size()})
        return dist.isend(tensor, self.order[dst])

    def recv(self, tensor, src):
        return dist.recv(tensor, self.order[src])


def upstream_ring(text, transport):
    """Controller: extract exactly one reviewed function, retain it unmodified."""
    start = text.index('    def allreduce(send, recv):')
    lines = []
    for line in text[start:].splitlines():
        if line and not line.startswith(' '):
            break
        lines.append(line)
    source = textwrap.dedent('\n'.join(lines))
    tree = ast.parse(source)
    if len(tree.body) != 1 or not isinstance(tree.body[0], ast.FunctionDef) or tree.body[0].name != 'allreduce':
        raise ValueError('Expected the reviewed single tutorial ring function')
    namespace = {'dist': transport}
    exec(compile(tree, '<reviewed upstream ring>', 'exec'), namespace)
    return namespace['allreduce']


def chunked_ring(tensor, transport):
    """Controller: reduce-scatter followed by all-gather, including uneven chunks."""
    n, rank = transport.get_world_size(), transport.get_rank()
    left, right = (rank - 1) % n, (rank + 1) % n
    chunks = [chunk.clone() for chunk in torch.tensor_split(tensor, n)]
    for step in range(n - 1):
        sending, receiving = (rank - step) % n, (rank - step - 1) % n
        buffer = torch.empty_like(chunks[receiving])
        work = transport.isend(chunks[sending], right)
        transport.recv(buffer, left)
        chunks[receiving].add_(buffer)
        work.wait()
    for step in range(n - 1):
        sending, receiving = (rank - step + 1) % n, (rank - step) % n
        work = transport.isend(chunks[sending], right)
        transport.recv(chunks[receiving], left)
        work.wait()
    return torch.cat(chunks)


def execute(tutorial, domains):
    dist.init_process_group('gloo')
    try:
        rank, n = dist.get_rank(), dist.get_world_size()
        if len(domains) != n:
            raise ValueError('The modeled domain map must identify every local process')
        text = read_text(tutorial)
        cases = []
        for elements in (256, 257):
            tensor = torch.arange(elements, dtype=torch.float64) / 8 + rank
            expected = torch.arange(elements, dtype=torch.float64) * n / 8 + n * (n - 1) / 2
            for name, order, chunked in [('baseline', list(range(n)), False),
                                         ('topology_order', grouped_order(domains), False),
                                         ('topology_and_chunks', grouped_order(domains), True)]:
                transport = RingTransport(order)
                result = torch.empty_like(tensor)
                dist.barrier()
                start = perf_counter()
                if chunked:
                    result = chunked_ring(tensor, transport)
                else:
                    upstream_ring(text, transport)(tensor, result)
                elapsed = perf_counter() - start
                torch.testing.assert_close(result, expected, rtol=0, atol=0)
                gathered = [None] * n
                dist.all_gather_object(gathered, {'messages': transport.messages, 'seconds': elapsed})
                sends = [m for entry in gathered for m in entry['messages']]
                expected_sends = payload_trace(order, elements, tensor.element_size(), chunked)
                key = lambda m: (m['sender'], m['receiver'], m['bytes'])
                if sorted(sends, key=key) != sorted(expected_sends, key=key):
                    raise AssertionError('Actual sends differ from explicit algorithm traffic model')
                cases.append({'variant': name, 'elements': elements, 'numerical_result': 'exact',
                              'total_payload_bytes': sum(m['bytes'] for m in sends),
                              'cross_domain_payload_bytes': external_payload(sends, domains),
                              'actual_send_count': len(sends), 'rank_seconds': [entry['seconds'] for entry in gathered]})
        # This real counterexample prevents an unsupported claim that changing
        # ring order preserves arbitrary floating-point results bit for bit.
        values = ([1e16, 1.0, -1e16, 3.0] + [0.0] * (n - 4))[:n]
        floating_results = []
        for order in (list(range(n)), grouped_order(domains)):
            transport = RingTransport(order)
            result = torch.empty(1, dtype=torch.float64)
            upstream_ring(text, transport)(torch.tensor([values[rank]], dtype=torch.float64), result)
            gathered = [None] * n
            dist.all_gather_object(gathered, result.item())
            floating_results.append(gathered)
        association_changed = floating_results[0] != floating_results[1]
        return {'status': 'passed', 'world_size': n, 'backend': 'gloo', 'cases': cases,
                'floating_point_counterexample': {'status': 'non_equivalence_observed' if association_changed else 'not_observed_in_this_projection',
                                                  'exact_mathematical_sum': math.fsum(values),
                                                  'baseline_rank_results': floating_results[0],
                                                  'reordered_rank_results': floating_results[1]},
                'projection': {'domain_by_cpu_rank': domains, 'domain_count': len(set(domains)),
                               'scope': 'One local process per planned placement unit; CPU ranks are not physical GPU observations'},
                'timing_scope': 'Single local functional runs including Python setup; not a throughput benchmark'}
    finally:
        dist.destroy_process_group()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--tutorial', required=True, type=Path)
    parser.add_argument('--domain-map', required=True, help='Configured domain identifier per CPU projection rank')
    args = parser.parse_args()
    result = execute(args.tutorial, [int(value) for value in args.domain_map.split(',')])
    if int(os.environ['RANK']) == 0:
        print(json.dumps(result, indent=2))


if __name__ == '__main__':
    main()
