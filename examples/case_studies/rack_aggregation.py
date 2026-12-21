"""Rack-local combining extends an existing efficient map-side Counter baseline."""
from collections import Counter
import hashlib
from statistics import median
from time import perf_counter
from examples.machine_models import placements
from .io import read_json


def encode_counts(counts):
    """Storage serialization: explicit UTF-8 key length plus unsigned 64-bit count."""
    import struct
    result = bytearray()
    for key, count in sorted(counts.items()):
        encoded = key.encode('utf-8')
        result += struct.pack('!I', len(encoded)) + encoded + struct.pack('!Q', count)
    return bytes(result)


def decode_counts(data):
    import struct
    result = Counter()
    offset = 0
    while offset < len(data):
        length = struct.unpack_from('!I', data, offset)[0]; offset += 4
        key = data[offset:offset + length].decode('utf-8'); offset += length
        count = struct.unpack_from('!Q', data, offset)[0]; offset += 8
        result[key] += count
    return result


def reducer_rack(key, rack_count):
    """Controller: stable partition function independent of process hash randomization."""
    return int.from_bytes(hashlib.sha256(key.encode('utf-8')).digest()[:8], 'big') % rack_count


def shuffle(worker_counts, worker_racks, racks, combine):
    """Process: optional rack combine, serialize to reducers, execute exact reduction."""
    inputs = list(zip(worker_racks, worker_counts))
    messages, output, within_rack_bytes = [], Counter(), 0
    if combine:
        local = {rack: Counter() for rack in racks}
        leaders = {rack: next(i for i, r in enumerate(worker_racks) if r == rack) for rack in racks}
        for i, (rack, counts) in enumerate(inputs):
            if i == leaders[rack]:
                local[rack].update(counts)
            else:
                payload = encode_counts(counts)
                within_rack_bytes += len(payload)
                local[rack].update(decode_counts(payload))
        inputs = list(local.items())
    for origin, counts in inputs:
        destinations = {rack: Counter() for rack in racks}
        for key, count in counts.items():
            destinations[racks[reducer_rack(key, len(racks))]][key] = count
        for destination, records in destinations.items():
            if not records:
                continue
            payload = encode_counts(records)
            output.update(decode_counts(payload))
            messages.append({'source_rack': origin, 'destination_rack': destination,
                             'bytes': len(payload), 'records': len(records)})
    return output, {'cross_rack_bytes': sum(m['bytes'] for m in messages if m['source_rack'] != m['destination_rack']),
                    'reducer_payload_bytes': sum(m['bytes'] for m in messages),
                    'rack_stage_bytes': within_rack_bytes, 'messages': messages}


def execute(inputs, out):
    """Process: use actual configured compute/rack membership and compare reductions."""
    capture = read_json(inputs['datacenter'])
    workers = placements(capture)
    rack_by_worker = [rack for _, rack, _ in workers]
    racks = sorted(set(rack_by_worker))
    cases = []
    for repeated in (True, False):
        documents = []
        for i in range(len(workers)):
            keys = [f'key-{j:03d}' if repeated else f'worker-{i:03d}-key-{j:03d}' for j in range(48)]
            documents.append([key for key in keys for _ in range(3)])
        # Counter is the real installed CPython implementation, used on both
        # sides. Baseline already combines each worker, rather than shuffling raw words.
        counts = [Counter(document) for document in documents]
        oracle = Counter(key for document in documents for key in document)
        before, bt = shuffle(counts, rack_by_worker, racks, False)
        after, ot = shuffle(counts, rack_by_worker, racks, True)
        if before != oracle or after != before:
            raise AssertionError('Hierarchical combining changed exact integer counts')
        if not repeated and ot['cross_rack_bytes'] != bt['cross_rack_bytes']:
            raise AssertionError('Unique keys must not claim cross-rack payload savings')
        baseline_times, optimized_times = [], []
        for trial in range(7):
            for combined in ([False, True] if trial % 2 == 0 else [True, False]):
                start = perf_counter(); result, _ = shuffle(counts, rack_by_worker, racks, combined)
                elapsed = perf_counter() - start
                if result != oracle:
                    raise AssertionError('Timed execution changed counts')
                (optimized_times if combined else baseline_times).append(elapsed)
        cases.append({'repeated_keys': repeated, 'input_items': sum(map(len, documents)), 'unique_output_keys': len(oracle),
                      'integer_results_equal': True, 'baseline': bt, 'optimized': ot,
                      'reduction_fraction': 1 - ot['cross_rack_bytes'] / bt['cross_rack_bytes'] if bt['cross_rack_bytes'] else 0,
                      'baseline_seconds': baseline_times, 'optimized_seconds': optimized_times,
                      'baseline_median_seconds': median(baseline_times), 'optimized_median_seconds': median(optimized_times)})
    return {'status': 'passed', 'case': 'rack-aggregation', 'machine_snapshot': capture['snapshot'],
            'workers': [{'device': device, 'rack': rack} for device, rack, _ in workers],
            'rack_count': len(racks), 'worker_count': len(workers), 'cases': cases,
            'baseline': 'Existing Counter map-side partial aggregation followed by key-partitioned reduction',
            'source': 'https://docs.python.org/3/library/collections.html#collections.Counter',
            'assumptions': ['One logical map worker per configured compute device', 'Rack-local leader is first configured worker',
                            'Explicit record encoding; stable key hash; integer nonnegative counts'],
            'not_established': ['Running Spark/Hadoop adapter', 'Actual network paths/headers', 'Rack-stage wall time on target',
                                'Failure recovery or distributed delivery semantics', 'Datacenter throughput']}
