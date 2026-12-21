"""Use the actual minGPT model with incremental KV reuse, including window rebuilds."""
import contextlib
import io
import math
import sys
from pathlib import Path
from statistics import median
from time import perf_counter
from examples.machine_models import topology
from .io import read_json, source_record, write_text


def cached_forward(model, tokens, cache=None):
    """Controller: same upstream weights/operations, only new positions are projected."""
    import torch
    from torch.nn import functional as F
    if model.training:
        raise ValueError('Incremental inference requires eval mode; dropout caches are not interchangeable')
    prefix = 0 if cache is None else cache[0][0].shape[2]
    batch, length = tokens.shape
    if prefix + length > model.block_size:
        raise ValueError('Rebuild the cache from the cropped learned-position window')
    positions = torch.arange(prefix, prefix + length, device=tokens.device).unsqueeze(0)
    x = model.transformer.drop(model.transformer.wte(tokens) + model.transformer.wpe(positions))
    saved = []
    for index, block in enumerate(model.transformer.h):
        attention = block.attn
        normalized = block.ln_1(x)
        q, k, v = attention.c_attn(normalized).split(attention.n_embd, dim=2)
        head_width = attention.n_embd // attention.n_head
        q, k, v = [value.view(batch, length, attention.n_head, head_width).transpose(1, 2) for value in (q, k, v)]
        if cache is not None:
            k = torch.cat((cache[index][0], k), dim=2)
            v = torch.cat((cache[index][1], v), dim=2)
        scores = (q @ k.transpose(-2, -1)) * (1.0 / math.sqrt(head_width))
        mask = torch.arange(k.shape[2], device=tokens.device)[None, :] <= (prefix + torch.arange(length, device=tokens.device))[:, None]
        scores = F.softmax(scores.masked_fill(~mask, float('-inf')), dim=-1)
        scores = attention.attn_dropout(scores)
        attended = (scores @ v).transpose(1, 2).contiguous().view(batch, length, attention.n_embd)
        x = x + attention.resid_dropout(attention.c_proj(attended))
        x = x + block.mlpf(block.ln_2(x))
        saved.append((k, v))
    return model.lm_head(model.transformer.ln_f(x)), saved


def generate_cached(model, tokens, steps):
    """Process: prefill once, decode incrementally, rebuild on rolling-window shifts."""
    import torch
    from torch.nn import functional as F
    cache, rebuilds = None, 0
    with torch.no_grad():
        for _ in range(steps):
            if cache is None or cache[0][0].shape[2] >= model.block_size:
                if cache is not None:
                    rebuilds += 1
                logits, cache = cached_forward(model, tokens[:, -model.block_size:])
            else:
                logits, cache = cached_forward(model, tokens[:, -1:], cache)
            probabilities = F.softmax(logits[:, -1], dim=-1)
            _, next_token = torch.topk(probabilities, k=1, dim=-1)
            tokens = torch.cat((tokens, next_token), dim=1)
    return tokens, cache, rebuilds


def cache_layout(cache, domains, heads):
    """Controller: place head shards within modeled domains and check reconstruction.

    This is a storage-layout check, not execution of the decoder on GPU shards.
    """
    import torch
    degrees = [degree for degree in range(1, heads + 1)
               if heads % degree == 0 and any(len(domain) >= degree for domain in domains)]
    if not degrees:
        return {'status': 'unsupported', 'reason': 'No configured domain can host a head shard'}
    degree = max(degrees)
    groups, unused = [], []
    for domain_index, domain in enumerate(domains):
        complete = len(domain) // degree * degree
        for offset in range(0, complete, degree):
            groups.append({'domain': domain_index, 'devices': domain[offset:offset + degree]})
        unused.extend(domain[complete:])
    local_bytes = [0] * degree
    for pair in cache or []:
        for value in pair:
            shards = torch.chunk(value, degree, dim=1)
            torch.testing.assert_close(torch.cat(shards, dim=1), value, rtol=0, atol=0)
            for rank, shard in enumerate(shards):
                local_bytes[rank] += shard.numel() * shard.element_size()
    return {'status': 'planned', 'tp_degree': degree, 'replica_groups': groups,
            'logical_cache_bytes_per_rank_for_one_replica': local_bytes, 'unused_devices': unused,
            'verification': 'CPU head views reconstruct the exact cache; no target allocation or TP computation claimed'}


def execute(inputs, out):
    """Process: load reviewed upstream code, validate logits/tokens, count work, time."""
    import torch
    sources = {s['name']: s for s in read_json(inputs['sources'])}
    upstream = Path(sources['mingpt']['path'])
    sys.path.insert(0, str(upstream))
    from mingpt.model import GPT
    capture = read_json(inputs['nvl'])
    domains, _ = topology(capture)
    previous_threads = torch.get_num_threads()
    torch.set_num_threads(1)
    try:
        torch.manual_seed(207)
        config = GPT.get_default_config()
        config.model_type = None
        config.n_layer, config.n_head, config.n_embd = 3, 4, 96
        config.vocab_size, config.block_size = 128, 256
        constructor_log = io.StringIO()
        with contextlib.redirect_stdout(constructor_log):
            model = GPT(config).eval().double()
        write_text(out / 'upstream-construction.log', constructor_log.getvalue())
        # Forced next tokens compare every incremental logit against full-prefix
        # execution without conflating numerical errors with greedy feedback.
        forced = torch.randint(0, config.vocab_size, (2, 35))
        with torch.no_grad():
            logits, cache = cached_forward(model, forced[:, :24])
            expected, _ = model(forced[:, :24])
            torch.testing.assert_close(logits, expected, rtol=1e-10, atol=1e-12)
            for length in range(25, 36):
                logits, cache = cached_forward(model, forced[:, length - 1:length], cache)
                expected, _ = model(forced[:, :length])
                torch.testing.assert_close(logits[:, -1], expected[:, -1], rtol=1e-10, atol=1e-12)
        model.float()
        cases = []
        for prompt_length, steps, block_size in [(64, 32, 256), (64, 1, 256), (8, 5, 8), (64, 0, 256)]:
            model.block_size = block_size
            prompt = torch.randint(0, config.vocab_size, (2, prompt_length))
            actual_positions = []
            hook = model.transformer.wte.register_forward_pre_hook(lambda module, args: actual_positions.append(args[0].numel()))
            try:
                before = model.generate(prompt.clone(), steps)
                baseline_positions = sum(actual_positions); actual_positions.clear()
                after, cache, rebuilds = generate_cached(model, prompt.clone(), steps)
                optimized_positions = sum(actual_positions)
            finally:
                hook.remove()
            torch.testing.assert_close(before, after, rtol=0, atol=0)
            expected_before = 2 * sum(min(prompt_length + step, block_size) for step in range(steps))
            if baseline_positions != expected_before or optimized_positions > baseline_positions:
                raise AssertionError('Actual token-position trace disagrees with work contract')
            cache_bytes = sum(v.numel() * v.element_size() for pair in cache or [] for v in pair)
            layout = cache_layout(cache, domains, config.n_head)
            baseline_times, optimized_times = [], []
            model.generate(prompt, steps); generate_cached(model, prompt, steps)
            for trial in range(7):
                for variant in ([0, 1] if trial % 2 == 0 else [1, 0]):
                    start = perf_counter()
                    result = model.generate(prompt, steps) if variant == 0 else generate_cached(model, prompt, steps)[0]
                    elapsed = perf_counter() - start
                    torch.testing.assert_close(result, before, rtol=0, atol=0)
                    (baseline_times if variant == 0 else optimized_times).append(elapsed)
            cases.append({'prompt_tokens': prompt_length, 'new_tokens': steps, 'learned_position_window': block_size,
                          'baseline_projected_token_positions': baseline_positions,
                          'optimized_projected_token_positions': optimized_positions,
                          'reduction_fraction': 1 - optimized_positions / baseline_positions if baseline_positions else 0,
                          'cache_bytes': cache_bytes, 'window_rebuilds': rebuilds, 'generated_tokens_equal': True,
                          'configured_cache_layout': layout,
                          'baseline_seconds': baseline_times, 'optimized_seconds': optimized_times,
                          'baseline_median_seconds': median(baseline_times), 'optimized_median_seconds': median(optimized_times)})
        return {'status': 'passed', 'case': 'cached-inference', 'upstream': source_record(upstream),
                'machine_snapshot': capture['snapshot'], 'configured_nvlink_gpu_domains': [len(d) for d in domains],
                'runtime': {'torch': torch.__version__, 'device': 'cpu', 'threads': 1, 'timing_dtype': 'float32'},
                'actual_model': {'layers': 3, 'heads': 4, 'hidden': 96, 'vocab': 128, 'parameters': sum(p.numel() for p in model.parameters())},
                'logit_checks': {'dtype': 'float64', 'prefill': 'passed', 'incremental_steps': 11, 'rtol': 1e-10, 'atol': 1e-12},
                'cases': cases, 'placement_guidance': 'Keep each replica and its cache inside its modeled domain; host/device IDs remain unknown',
                'not_established': ['CUDA/NVL72 execution', 'Large-checkpoint equivalence', 'GQA behavior in this MHA model',
                                    'Production serving scheduling', 'Target latency or memory capacity']}
    finally:
        torch.set_num_threads(previous_threads)
