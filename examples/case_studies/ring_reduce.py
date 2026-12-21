"""Topology-aware ordering and chunking of the existing PyTorch tutorial ring."""
import json
import os
from pathlib import Path
import sys
from examples.machine_models import topology
from .io import command, read_json, source_record


def grouped_order(domain_by_rank):
    """Controller: a cycle with the minimum number of domain boundary edges."""
    return sorted(range(len(domain_by_rank)), key=lambda rank: (domain_by_rank[rank], rank))


def payload_trace(order, elements, element_bytes, chunked):
    """Controller: exact sends of the explicit ring, not an assumed NCCL algorithm."""
    n = len(order)
    chunks = [elements // n + (i < elements % n) for i in range(n)]
    messages = []
    for position, sender in enumerate(order):
        receiver = order[(position + 1) % n]
        for step in range(n - 1):
            indices = [(position - step) % n, (position - step + 1) % n] if chunked else [None]
            for chunk in indices:
                messages.append({'sender': sender, 'receiver': receiver,
                                 'bytes': (elements if chunk is None else chunks[chunk]) * element_bytes})
    return messages


def external_payload(messages, domains):
    return sum(m['bytes'] for m in messages if domains[m['sender']] != domains[m['receiver']])


def plan(capture):
    domains, _ = topology(capture)
    devices = [{'domain': i, **device} for i, domain in enumerate(domains) for device in domain]
    # Component-major launch assignment is explicit input; it is not an observed rank map.
    devices.sort(key=lambda device: (device['component_id'], device['owner_path']))
    domain_by_rank = [d['domain'] for d in devices]
    n = len(devices)
    if not n:
        raise ValueError('The ring case requires exact configured GPU components')
    ordered = grouped_order(domain_by_rank)
    elements = n * 2048  # authored equal-chunk gradient bucket; no admission policy
    cases = []
    for name, order, chunked in [('baseline', list(range(n)), False),
                                 ('topology_order', ordered, False), ('topology_and_chunks', ordered, True)]:
        sends = payload_trace(order, elements, 4, chunked)
        cases.append({'variant': name, 'order': order, 'chunked': chunked,
                      'total_payload_bytes': sum(m['bytes'] for m in sends),
                      'cross_domain_payload_bytes': external_payload(sends, domain_by_rank),
                      'domain_boundary_edges': sum(domain_by_rank[order[i]] != domain_by_rank[order[(i + 1) % n]] for i in range(n))})
    return {'rank_devices': devices, 'bucket_elements': elements, 'element_bytes': 4, 'variants': cases,
            'ordering_negative_control': {'baseline_already_grouped': ordered, 'optimized_order': ordered,
                                          'cross_domain_payload_reduction': 0},
            'optimality': 'A cycle visiting k>1 nonempty domains must cross at least k domain boundaries; contiguous grouping attains k',
            'assumption': 'Component-major authored rank allocation over exact GPU identities; explicit full-buffer or chunked ring'}


def execute(inputs, out):
    capture = read_json(inputs['nvl'])
    proposed = plan(capture)
    sources = {s['name']: s for s in read_json(inputs['sources'])}
    upstream = Path(sources['pytorch-tutorials']['path'])
    projection = list(proposed['rank_devices'])
    domain_map = ','.join(str(device['domain']) for device in projection)
    env = {**os.environ, 'PYTHONDONTWRITEBYTECODE': '1',
           'GLOO_SOCKET_IFNAME': os.environ.get('GLOO_SOCKET_IFNAME', 'lo0' if sys.platform == 'darwin' else 'lo')}
    stdout = command([sys.executable, '-m', 'torch.distributed.run', '--standalone', '--nnodes=1', '--nproc-per-node='+str(len(projection)),
                      '-m', 'examples.case_studies.ring_runtime', '--tutorial', upstream / 'intermediate_source/dist_tuto.rst',
                      '--domain-map', domain_map],
                     out, 'distributed', env)
    runtime = json.loads(stdout[stdout.index('{'):])
    if runtime['status'] != 'passed':
        raise AssertionError('Real ring reduction failed')
    return {'status': 'passed', 'case': 'ring-reduce', 'machine_snapshot': capture['snapshot'],
            'upstream': source_record(upstream), 'configured_plan': proposed, 'runtime': runtime,
            'runtime_planned_devices': projection,
            'not_established': ['Observed CUDA rank mapping', 'NCCL algorithm or performance', 'External routing',
                                'Bitwise equivalence for arbitrary floating-point reduction orders', 'NVL72 throughput']}
