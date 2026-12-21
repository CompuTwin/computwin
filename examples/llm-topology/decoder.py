"""Small GQA causal decoder used by actual distributed training/inference demos."""
import torch
from torch import nn
from torch.nn import functional as F
from torch.distributed.tensor import Replicate
from torch.distributed.tensor.parallel import ColwiseParallel, RowwiseParallel, parallelize_module


class Attention(nn.Module):
    def __init__(self, hidden, heads, kv_heads):
        super().__init__()
        self.heads, self.kv_heads, self.head_dim = heads, kv_heads, hidden // heads
        self.q = nn.Linear(hidden, hidden, bias=False)
        self.k = nn.Linear(hidden, kv_heads * self.head_dim, bias=False)
        self.v = nn.Linear(hidden, kv_heads * self.head_dim, bias=False)
        self.out = nn.Linear(hidden, hidden, bias=False)

    def forward(self, x, cache=None):
        batch, length, _ = x.shape
        q = self.q(x).view(batch, length, self.heads, self.head_dim).transpose(1, 2)
        k = self.k(x).view(batch, length, self.kv_heads, self.head_dim).transpose(1, 2)
        v = self.v(x).view(batch, length, self.kv_heads, self.head_dim).transpose(1, 2)
        prefix = 0 if cache is None else cache[0].shape[2]
        # Rotary positions are applied only to newly projected Q/K; cached keys
        # already carry their original positions.
        frequencies = 10000.0 ** (-torch.arange(0, self.head_dim, 2, dtype=x.dtype, device=x.device) / self.head_dim)
        angles = (prefix + torch.arange(length, dtype=x.dtype, device=x.device))[:, None] * frequencies[None, :]
        cosine, sine = angles.cos()[None, None], angles.sin()[None, None]
        def rotate(value):
            even, odd = value[..., 0::2], value[..., 1::2]
            return torch.stack([even * cosine - odd * sine, even * sine + odd * cosine], dim=-1).flatten(-2)
        q, k = rotate(q), rotate(k)
        if cache is not None:
            k, v = torch.cat([cache[0], k], dim=2), torch.cat([cache[1], v], dim=2)
        saved = (k, v)
        repeats = self.heads // self.kv_heads
        expanded_k, expanded_v = k.repeat_interleave(repeats, dim=1), v.repeat_interleave(repeats, dim=1)
        mask = torch.arange(k.shape[2], device=x.device)[None, :] <= (prefix + torch.arange(length, device=x.device))[:, None]
        attended = F.scaled_dot_product_attention(q, expanded_k, expanded_v, attn_mask=mask)
        return self.out(attended.transpose(1, 2).contiguous().view(batch, length, -1)), saved


class Block(nn.Module):
    def __init__(self, hidden, ffn, heads, kv_heads):
        super().__init__()
        self.norm1, self.norm2 = nn.RMSNorm(hidden, eps=1e-5), nn.RMSNorm(hidden, eps=1e-5)
        self.attention = Attention(hidden, heads, kv_heads)
        self.gate, self.up = nn.Linear(hidden, ffn, bias=False), nn.Linear(hidden, ffn, bias=False)
        self.down = nn.Linear(ffn, hidden, bias=False)

    def forward(self, x, cache=None):
        attended, saved = self.attention(self.norm1(x), cache)
        x = x + attended
        normalized = self.norm2(x)
        return x + self.down(F.silu(self.gate(normalized)) * self.up(normalized)), saved


class Decoder(nn.Module):
    def __init__(self, vocab=64, hidden=32, ffn=88, heads=4, kv_heads=2, layers=2):
        super().__init__()
        self.embedding = nn.Embedding(vocab, hidden)
        self.blocks = nn.ModuleList([Block(hidden, ffn, heads, kv_heads) for _ in range(layers)])
        self.norm = nn.RMSNorm(hidden, eps=1e-5)
        self.output = nn.Linear(hidden, vocab, bias=False)

    def forward(self, tokens, cache=None):
        x, saved = self.embedding(tokens), []
        for index, block in enumerate(self.blocks):
            x, values = block(x, None if cache is None else cache[index])
            saved.append(values)
        return self.output(self.norm(x)), saved


def apply_tensor_parallel(model, mesh):
    """Controller: shard Q/K/V, SwiGLU and output; reduce attention/MLP outputs."""
    degree = mesh.size()
    for block in model.blocks:
        block.attention.heads //= degree
        block.attention.kv_heads //= degree
        parallelize_module(block, mesh, {
            'attention.q': ColwiseParallel(), 'attention.k': ColwiseParallel(),
            'attention.v': ColwiseParallel(), 'attention.out': RowwiseParallel(),
            'gate': ColwiseParallel(), 'up': ColwiseParallel(), 'down': RowwiseParallel(),
        })
    parallelize_module(model, mesh, {'output': ColwiseParallel(output_layouts=Replicate())})
    return model
