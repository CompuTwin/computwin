"""Select an existing NVIDIA transpose variant using explicit memory assumptions."""
from collections import defaultdict
from pathlib import Path
import re
from examples.machine_models import topology
from .io import read_json, source_record, read_text


def shared_rounds(addresses, bank_width, banks):
    """Controller: distinct words per bank; identical-address broadcasts count once."""
    words = defaultdict(set)
    for address in addresses:
        word = address // bank_width
        words[word % banks].add(word)
    return max((len(group) for group in words.values()), default=0)


def access_analysis(model, tile=32):
    lanes, size = model['warp_lanes'], model['element_bytes']
    sector = model['global_sector_bytes']
    width = 1024  # explicit representative row stride; not a hardware parameter
    variants = []
    for stride in (tile, tile + 1):
        addresses = [lane * stride * size for lane in range(lanes)]
        variants.append({'shared_stride': stride, 'shared_bytes_per_tile': tile * stride * size,
                         'column_read_rounds': shared_rounds(addresses, model['bank_width_bytes'], model['shared_memory_banks'])})
    selected = min(variants, key=lambda item: (item['column_read_rounds'], item['shared_bytes_per_tile']))
    return {'tile': tile, 'memory_model': model, 'variants': variants, 'selected': selected,
            'global_store_sectors': {'naive': len({lane * width * size // sector for lane in range(lanes)}),
                                     'coalesced': len({lane * size // sector for lane in range(lanes)})},
            'scope': 'Address/sector/bank model for one explicitly aligned warp access; not measured GPU transactions'}


def emulate(input_array, padded):
    """Controller: CPU execution of the upstream tiled address mapping, not CUDA."""
    import numpy as np
    height, width = input_array.shape
    tile_size, block_rows = 32, 16
    if width % tile_size or height % tile_size:
        raise ValueError('These upstream variants require dimensions divisible by their 32-element tile')
    flat = input_array.ravel()
    result = np.empty(height * width, dtype=input_array.dtype)
    for block_y in range(height // tile_size):
        for block_x in range(width // tile_size):
            tile = np.empty((tile_size, tile_size + int(padded)), dtype=input_array.dtype)
            for thread_y in range(block_rows):
                for thread_x in range(tile_size):
                    index = block_x * tile_size + thread_x + (block_y * tile_size + thread_y) * width
                    for offset in range(0, tile_size, block_rows):
                        tile[thread_y + offset, thread_x] = flat[index + offset * width]
            for thread_y in range(block_rows):
                for thread_x in range(tile_size):
                    index = block_y * tile_size + thread_x + (block_x * tile_size + thread_y) * height
                    for offset in range(0, tile_size, block_rows):
                        result[index + offset * height] = tile[thread_x, thread_y + offset]
    return result.reshape(width, height)


def execute(inputs, out):
    """Process: inspect source constants, analyze configured access, check CPU semantics."""
    import numpy as np
    sources = {s['name']: s for s in read_json(inputs['sources'])}
    upstream = Path(sources['cuda-samples']['path'])
    kernel = upstream / 'cpp/6_Performance/transpose/transpose.cu'
    text = read_text(kernel)
    tile = int(re.search(r'#define\s+TILE_DIM\s+(\d+)', text).group(1))
    rows = int(re.search(r'#define\s+BLOCK_ROWS\s+(\d+)', text).group(1))
    if (tile, rows) != (32, 16):
        raise ValueError('CPU address adapter needs updating for these upstream launch constants')
    model = read_json(Path(__file__).with_name('gpu_memory_model.json'))
    capture = read_json(inputs['nvl'])
    domains, _ = topology(capture)
    cases = []
    generator = np.random.default_rng(501)
    for shape in [(32, 32), (64, 96), (96, 64)]:
        array = generator.standard_normal(shape).astype(np.float32)
        before, after = emulate(array, False), emulate(array, True)
        if before.tobytes() != array.T.tobytes() or after.tobytes() != before.tobytes():
            raise AssertionError('CPU address mapping disagrees with transpose semantics')
        cases.append({'shape': shape, 'bitwise_equal': True, 'execution': 'CPU semantic adapter'})
    special = np.resize(np.array([0, 0x80000000, 0x7FC01234, 0x7F800000, 0xFF800000], dtype=np.uint32), 32 * 32).view(np.float32).reshape(32, 32)
    for padding in (False, True):
        if emulate(special, padding).tobytes() != special.T.tobytes():
            raise AssertionError('Transpose adapter changed signed-zero, NaN payload or infinity bits')
    cases.append({'shape': [32, 32], 'bitwise_equal': True, 'input': 'Signed zeros, NaN payload and infinities', 'execution': 'CPU semantic adapter'})
    main = access_analysis(model)
    # Hypothetical bank count is an explicitly labeled sensitivity analysis.
    # It demonstrates that padding is not universally a better architecture rule.
    sensitivity = access_analysis({**model, 'shared_memory_banks': 33,
                                   'status': 'hypothetical_sensitivity_not_a_real_GPU_claim'})
    if main['selected']['column_read_rounds'] != 1 or sensitivity['selected']['shared_stride'] != 32:
        raise AssertionError('Variant selection did not respond to the modeled bank mapping')
    return {'status': 'passed', 'case': 'transpose', 'upstream': source_record(upstream),
            'machine_snapshot': capture['snapshot'], 'configured_nvlink_gpu_domains': [len(d) for d in domains],
            'analysis': main, 'sensitivity': sensitivity, 'semantic_cases': cases,
            'negative_control': {'same_word_broadcast_rounds': shared_rounds([0] * 32, 4, 32)},
            'cuda_compilation': 'not_performed', 'cuda_execution': 'not_performed',
            'not_established': ['CUDA kernel correctness on target', 'Observed bank/sector traffic',
                                'GPU occupancy or speedup', 'Observed GB200 properties beyond the configured supplement']}
