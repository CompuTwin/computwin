"""Actual local TP/DP training and autoregressive inference, compared with a reference."""
import argparse
import copy
import json
import os
from pathlib import Path
import torch
import torch.distributed as dist
from torch.nn import functional as F
from torch.distributed.device_mesh import init_device_mesh
from torch.distributed.tensor import DTensor
from decoder import Decoder, apply_tensor_parallel
from storage import read_json


def execute(mode, plan, tp):
    if plan['status'] != 'planned' or plan['mesh']['pp'] != 1:
        raise ValueError('This reference decoder supports an operational TP/DP plan with PP=1')
    if tp not in (1, 2):
        raise ValueError('The tiny validation model has two KV heads; choose TP=1 or 2')
    world = int(os.environ['WORLD_SIZE'])
    if world % tp:
        raise ValueError('World size must divide into complete tensor-parallel groups')
    if world > len(plan['rank_assignment']):
        raise ValueError('Local projection requires enough planned logical ranks')
    # Local test projection uses the same domain-local grouping rule at reduced dimensions.
    chosen = []
    # Every local TP group must be a subset of one configured group. Joining
    # smaller groups can cross their NVLink domains and misreport locality.
    groups = [group for group in plan['tensor_parallel_groups'] if len(group['devices']) >= tp]
    if mode == 'training':
        first_by_domain = {}
        for group in groups:
            first_by_domain.setdefault(group['domain'], group)
        initial = list(first_by_domain.values())
        groups = initial + [group for group in groups if not any(group is first for first in initial)]
    for group in groups:
        chosen.extend(group['devices'][:tp])
        if len(chosen) >= world:
            break
    if len(chosen) != world:
        raise ValueError('Not enough complete configured TP groups for this local projection')
    dist.init_process_group('gloo')
    try:
        rank = dist.get_rank(); replicas = world // tp
        mesh = init_device_mesh('cpu', (replicas, tp), mesh_dim_names=('dp', 'tp'))
        dp_rank = mesh.get_coordinate()[0]
        torch.manual_seed(17)
        reference = Decoder().double()
        model = apply_tensor_parallel(copy.deepcopy(reference), mesh['tp'])
        generator = torch.Generator().manual_seed(71)
        tokens = torch.randint(0, 64, (2 * replicas, 6), generator=generator)
        local = tokens[2 * dp_rank:2 * (dp_rank + 1)]
        training_loss = None
        if mode == 'training':
            optimizer = torch.optim.AdamW(model.parameters(), lr=0.001)
            baseline_optimizer = torch.optim.AdamW(reference.parameters(), lr=0.001)
            logits, _ = model(local[:, :-1]); baseline, _ = reference(tokens[:, :-1])
            loss = F.cross_entropy(logits.reshape(-1, 64), local[:, 1:].reshape(-1))
            baseline_loss = F.cross_entropy(baseline.reshape(-1, 64), tokens[:, 1:].reshape(-1))
            loss.backward(); baseline_loss.backward()
            for parameter in model.parameters():
                gradient = parameter.grad.to_local() if isinstance(parameter.grad, DTensor) else parameter.grad
                dist.all_reduce(gradient, group=mesh['dp'].get_group()); gradient.div_(replicas)
            mean_loss = loss.detach().clone(); dist.all_reduce(mean_loss, group=mesh['dp'].get_group()); mean_loss.div_(replicas)
            torch.testing.assert_close(mean_loss, baseline_loss.detach(), rtol=1e-8, atol=1e-10)
            optimizer.step(); baseline_optimizer.step()
            for (name, value), (expected_name, expected) in zip(model.named_parameters(), reference.named_parameters()):
                assert name == expected_name
                actual = value.full_tensor() if isinstance(value, DTensor) else value
                torch.testing.assert_close(actual, expected, rtol=1e-7, atol=1e-9)
            training_loss = mean_loss.item()
        with torch.no_grad():
            prompt = local[:, :3]
            logits, cache = model(prompt); baseline_logits, _ = reference(prompt)
            torch.testing.assert_close(logits, baseline_logits, rtol=1e-8, atol=1e-10)
            cache_shapes = [list(values[0].shape) for values in cache]
            generated = []
            for _ in range(3):
                token = logits[:, -1].argmax(dim=-1, keepdim=True)
                generated.append(token[:, 0].tolist()); prompt = torch.cat([prompt, token], dim=1)
                logits, cache = model(token, cache)
                full, _ = reference(prompt)
                torch.testing.assert_close(logits[:, -1], full[:, -1], rtol=1e-8, atol=1e-10)
        result = {'status': 'passed', 'mode': mode, 'torch_version': torch.__version__,
                  'backend': 'gloo', 'execution': 'local_cpu_processes_projecting_configured_gpu_groups',
                  'world_size': world, 'tp': tp, 'dp_or_replicas': replicas, 'model': 'tiny GQA causal decoder',
                  'dtype': 'torch.float64', 'parameters': sum(p.numel() for p in reference.parameters()),
                  'configured_model': plan['model']['name'], 'configured_mesh': plan['mesh'],
                  'training_loss': training_loss, 'generated_tokens': generated,
                  'local_kv_cache_shapes_after_prefill': cache_shapes, 'projected_assignment': chosen,
                  'source_snapshot': plan['snapshot'], 'target_execution': 'not_performed',
                  'verified': ['prefill logits', 'three cached decode steps'] + (['averaged training loss', 'all parameters after AdamW step'] if mode == 'training' else [])}
        return result
    finally:
        dist.destroy_process_group()


def execute_from_file(mode, path, tp):
    plan = read_json(path)
    if mode != plan['mode']:
        raise ValueError('Plan mode must match the requested execution')
    return execute(mode, plan, tp)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=['training', 'inference'])
    parser.add_argument('--plan', required=True, type=Path)
    parser.add_argument('--tp', type=int, default=2)
    args = parser.parse_args()
    result = execute_from_file(args.mode, args.plan, args.tp)
    if int(os.environ['RANK']) == 0:
        print(json.dumps(result, indent=2))


if __name__ == '__main__':
    main()
