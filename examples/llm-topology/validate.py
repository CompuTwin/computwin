"""Offline model-contract validation, separate from runtime admission and performance."""
import argparse
import json
from pathlib import Path
from planner import topology
from storage import read_json


def device_key(device):
    return device['owner_path'], device['component_id']


def validate_plan(capture, proposed):
    """Controller: check proposed assignments against configured topology and decoder rules.

    Checks inspect the supplied plan, rather than regenerate a plan and compare it.
    A passing result describes these contracts only; it is not proof of arbitrary code.
    """
    if proposed['status'] != 'planned':
        return {'status': 'unsupported', 'reason': 'There is no operational plan to validate'}
    failures, checks = [], []

    def check(name, valid, explanation):
        checks.append({'name': name, 'status': 'passed' if valid else 'failed'})
        if not valid:
            failures.append({'check': name, 'reason': explanation})

    domains, _ = topology(capture)
    check('supported_mode', proposed['mode'] in ('training', 'inference'), 'Choose training or inference')
    membership = {device_key(device): index for index, domain in enumerate(domains) for device in domain}
    ranks = proposed['rank_assignment']
    groups = proposed['tensor_parallel_groups']
    mesh, model = proposed['mesh'], proposed['model']
    tp = mesh['tp']
    check('supported_parallel_shape', isinstance(tp, int) and not isinstance(tp, bool) and tp > 0 and mesh['pp'] == 1,
          'This decoder contract requires positive integral TP and PP=1')
    if failures:
        return {'status': 'failed', 'checks': checks, 'failures': failures}
    dimensions = ('hidden', 'ffn', 'heads', 'kv_heads', 'vocab', 'layers')
    positive = all(isinstance(model[f], int) and not isinstance(model[f], bool) and model[f] > 0 for f in dimensions)
    check('decoder_dimensions', positive and model['hidden'] % model['heads'] == 0
          and model['heads'] % model['kv_heads'] == 0
          and (model['hidden'] // model['heads']) % 2 == 0,
          'GQA needs integral head widths and head replication; rotary pairs need an even head width')
    check('tensor_shard_shapes', positive and all(model[f] % tp == 0 for f in dimensions if f != 'layers'),
          'Attention, MLP and vocabulary dimensions must divide across TP ranks')
    rank_ids = [r['rank'] for r in ranks]
    check('rank_identity', rank_ids == list(range(len(ranks))), 'Ranks must have unique contiguous identities')
    by_rank = {r['rank']: r for r in ranks}
    used = [device_key(r) for r in ranks]
    unused = [device_key(d) for d in proposed['unused_devices']]
    check('device_accounting', len(set(used + unused)) == len(used + unused)
          and set(used + unused) == set(membership),
          'Each configured GPU component must be assigned exactly once or explicitly unused')
    replica_key = 'dp' if proposed['mode'] == 'training' else 'replicas'
    check('mesh_cardinality', bool(groups) and len(groups) == mesh[replica_key] and len(ranks) == tp * len(groups),
          'Mesh size must agree with group and rank counts')
    assigned = [rank for group in groups for rank in group['ranks']]
    check('tp_partition', len(set(assigned)) == len(assigned) and set(assigned) == set(rank_ids)
          and all(len(g['ranks']) == tp and len(g['devices']) == tp for g in groups),
          'TP groups must partition ranks into complete groups without duplication')
    local, consistent = True, True
    for replica, group in enumerate(groups):
        group_domains = {membership.get(device_key(d)) for d in group['devices']}
        local &= None not in group_domains and len(group_domains) == 1 and group['domain'] in group_domains
        for column, (rank_id, device) in enumerate(zip(group['ranks'], group['devices'])):
            rank = by_rank.get(rank_id)
            consistent &= rank is not None and device_key(rank) == device_key(device) \
                and rank['replica'] == replica and rank['tp_rank'] == column
    check('tp_domain_locality', local, 'Every TP group must remain inside its declared configured NVLink domain')
    check('group_rank_mapping', consistent, 'Group devices and TP/replica coordinates must match rank assignments')
    dp_groups = proposed['data_parallel_groups']
    if proposed['mode'] == 'training':
        expected = [frozenset(g['ranks'][column] for g in groups) for column in range(tp)] \
            if all(len(g['ranks']) == tp for g in groups) else []
        actual = [frozenset(g) for g in dp_groups]
        valid_dp = len(actual) == tp and set(actual) == set(expected) \
            and all(len(g) == len(groups) and len(set(g)) == len(g) for g in dp_groups)
    else:
        valid_dp = not dp_groups
    check('replica_collectives', valid_dp,
          'Training DP groups must join corresponding TP shards once per replica; inference has no DP gradient groups')
    cross_domain = proposed['mode'] == 'training' and len({g['domain'] for g in groups}) > 1
    check('communication_description', proposed['communication']['cross_domain_dp'] == cross_domain,
          'Reported cross-domain placement must agree with the group assignments')
    return {'status': 'passed' if not failures else 'failed', 'checks': checks, 'failures': failures,
            'basis': 'configured machine topology and supported decoder parallel contracts',
            'source': capture['source'], 'snapshot': capture['snapshot'],
            'coverage': capture['coverage'],
            'memory_report': proposed['memory'],
            'not_established': ['Arbitrary source-code correctness', 'Full-scale numerical equivalence',
                                'Observed GPU or NUMA placement', 'External fabric forwarding/reachability',
                                'Effective bandwidth and latency', 'Peak allocation and target performance']}


def validate_from_files(capture_path, plan_path, code_shapes=False):
    """Process entry point; storage owns reads, validation owns domain checks."""
    capture, proposed = read_json(capture_path), read_json(plan_path)
    result = validate_plan(capture, proposed)
    if code_shapes and result['status'] == 'passed':
        result['code_shapes'] = validate_decoder_shapes(proposed)
    return result


def validate_decoder_shapes(proposed):
    """Controller: execute actual full-size decoder operations on metadata-only tensors.

    This checks the unpartitioned implementation's shapes. TP operation semantics
    are tested separately by real small CPU runs, not claimed from this trace.
    """
    import torch
    from torch.nn import functional as F
    from decoder import Decoder

    def check(valid, message):
        # These checks are the result of this use case, so python -O must not
        # remove them as it does debugging assertions.
        if not valid:
            raise AssertionError(message)

    model = proposed['model']
    batch, length = model['concurrent_sequences'], model['context_tokens']
    with torch.device('meta'):
        decoder = Decoder(**{key: model[key] for key in ('vocab', 'hidden', 'ffn', 'heads', 'kv_heads', 'layers')})
        tokens = torch.zeros((batch, length), dtype=torch.long)
        logits, cache = decoder(tokens)
        check(tuple(logits.shape) == (batch, length, model['vocab']), 'Prefill logits shape differs from the configured decoder')
        head_width = model['hidden'] // model['heads']
        check(len(cache) == model['layers'], 'KV cache layer count differs from the configured decoder')
        for pair in cache:
            check(all(tuple(value.shape) == (batch, model['kv_heads'], length, head_width) for value in pair),
                  'Prefill KV cache shape differs from the configured decoder')
        if proposed['mode'] == 'training':
            # Shape/autograd execution only: meta tensors contain no numerical data.
            F.cross_entropy(logits.reshape(-1, model['vocab']), tokens.reshape(-1)).backward()
            check(all(p.grad is not None and p.grad.shape == p.shape for p in decoder.parameters()),
                  'Training gradients are missing or differ from their parameter shapes')
        else:
            with torch.no_grad():
                for step in range(1, 4):
                    decoded, cache = decoder(tokens[:, :1], cache)
                    check(tuple(decoded.shape) == (batch, 1, model['vocab']), 'Cached decode logits shape differs from the configured decoder')
                    for pair in cache:
                        check(all(value.shape[2] == length + step for value in pair),
                              'KV cache did not grow by one position during cached decode')
        check(all(p.device.type == 'meta' for p in decoder.parameters()), 'Shape validation allocated parameters outside the meta device')
    parameters = sum(p.numel() for p in decoder.parameters())
    check(parameters == proposed['memory']['parameters_total'],
          'Actual decoder parameter count differs from the plan parameter accounting')
    return {'status': 'passed', 'device': 'meta', 'torch_version': torch.__version__,
            'parameters': parameters, 'prefill_logits_shape': list(logits.shape),
            'kv_cache_shape': [batch, model['kv_heads'], length, head_width],
            'verified': ['full configured decoder dimensions', 'parameter accounting', 'prefill and KV shapes']
                        + (['backward gradient shapes'] if proposed['mode'] == 'training' else ['three cached decode shapes']),
            'numerical_data_allocated': False, 'tensor_parallel_execution': 'checked separately on small CPU problems'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('capture', type=Path)
    parser.add_argument('--plan', required=True, type=Path)
    parser.add_argument('--code-shapes', action='store_true', help='Also execute the full configured decoder on PyTorch meta tensors')
    args = parser.parse_args()
    try:
        result = validate_from_files(args.capture, args.plan, args.code_shapes)
    except (KeyError, TypeError, ValueError, ZeroDivisionError) as error:
        result = {'status': 'invalid_input', 'reason': str(error)}
    except (AssertionError, RuntimeError, NotImplementedError) as error:
        result = {'status': 'failed', 'reason': str(error), 'stage': 'code_shapes'}
    print(json.dumps(result, indent=2))
    return 0 if result['status'] == 'passed' else 1


if __name__ == '__main__':
    raise SystemExit(main())
