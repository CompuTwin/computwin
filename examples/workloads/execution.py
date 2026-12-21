"""Local process execution of a configured stencil plan; no physical affinity."""
import multiprocessing as mp
import os


def _coordinates(index, shape):
    nx, ny, _ = shape
    return index % nx, (index // nx) % ny, index // (nx * ny)


def _value(index, total, case):
    if case == 0:
        return 1.0
    if case == 1:
        return ((index * 17 + 3) % 251 - 125) / 8.0
    return 1.0 if index == total // 2 else 0.0


def _rank(x, y, z, shape, grid):
    px, py, _ = grid
    return x // shape[0] + px * (y // shape[1]) + px * py * (z // shape[2])


def _rows(shape, grid):
    """Construct actual dependencies independently of the planner's halo formula."""
    px, py, pz = grid
    partitions = px * py * pz
    global_shape = [px * shape[0], py * shape[1], pz * shape[2]]
    gx, gy, gz = global_shape
    rows = [[] for _ in range(partitions)]
    halos = [[set() for _ in range(partitions)] for _ in range(partitions)]
    owned = [[] for _ in range(partitions)]
    for index in range(gx * gy * gz):
        x, y, z = _coordinates(index, global_shape)
        rank = _rank(x, y, z, shape, grid)
        owned[rank].append(index)
        columns = []
        for dz in (-1, 0, 1):
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    xx, yy, zz = x + dx, y + dy, z + dz
                    if 0 <= xx < gx and 0 <= yy < gy and 0 <= zz < gz:
                        col = xx + gx * (yy + gy * zz)
                        sender = _rank(xx, yy, zz, shape, grid)
                        columns.append((col, 26.0 if col == index else -1.0))
                        if sender != rank:
                            halos[sender][rank].add(col)
        rows[rank].append((index, columns))
    return rows, halos, owned


def _worker(connection, domain):
    """One local actor represents one configured domain during this execution."""
    try:
        rank, rows, inputs = connection.recv()
        outputs = []
        for values in inputs:
            outputs.append([(index, sum(coefficient * values[col] for col, coefficient in columns))
                            for index, columns in rows])
        connection.send({'status': 'ok', 'rank': rank, 'configured_domain': domain,
                         'pid': os.getpid(), 'outputs': outputs})
    except Exception as error:
        connection.send({'status': 'failed', 'error': repr(error)})
    finally:
        connection.close()


def _execute_assignment(shape, placements, rows, halos, owned):
    context = mp.get_context('spawn')
    partitions = len(rows)
    total = partitions * shape[0] * shape[1] * shape[2]
    actors, outputs, mapping = [], [[0.0] * total for _ in range(3)], []
    completed = False
    try:
        # The chosen domain order controls the actual actor/partition assignment.
        for place in sorted(placements, key=lambda p: p['configured_domain']):
            rank = place['partition']
            parent, child = context.Pipe()
            actor = context.Process(target=_worker, args=(child, place['configured_domain']))
            actor.start(); child.close(); actors.append((actor, parent))
            needed = set(owned[rank])
            for sender in range(partitions):
                needed.update(halos[sender][rank])
            # Parent routes each required owned/halo value once per recipient.
            inputs = [{index: _value(index, total, case) for index in needed} for case in range(3)]
            parent.send((rank, rows[rank], inputs))
        for actor, connection in actors:
            reply = connection.recv()
            if reply['status'] != 'ok':
                raise RuntimeError(reply['error'])
            for target, actual in zip(outputs, reply.pop('outputs')):
                for index, value in actual:
                    target[index] = value
            mapping.append(reply)
        completed = True
        return outputs, mapping
    finally:
        for actor, connection in actors:
            connection.close()
            if not completed and actor.is_alive():
                actor.terminate()
            actor.join()


def execute_stencil(plan):
    """Apply baseline and candidate assignments, verify every output and payload."""
    from .stencil import halo_edges, cross_socket_bytes
    grid = plan.get('process_grid')
    optimized = plan['optimized']['placement']
    partitions = len(optimized)
    if (not isinstance(grid, list) or len(grid) != 3 or any(not isinstance(n, int) or n < 1 for n in grid)
            or grid[0] * grid[1] * grid[2] != partitions):
        raise ValueError('The process grid must cover every configured domain exactly once')
    if sorted(p['partition'] for p in optimized) != list(range(partitions)):
        raise ValueError('The plan must assign every partition exactly once')
    if len({p['configured_domain'] for p in optimized}) != partitions:
        raise ValueError('The plan must assign each configured domain exactly once')
    by_domain = sorted(optimized, key=lambda p: p['configured_domain'])
    sockets = sorted({p['configured_socket'] for p in optimized})
    baseline_assignment = [sockets.index(p['configured_socket']) for p in by_domain]
    selected_assignment = [sockets.index(p['configured_socket']) for p in sorted(optimized, key=lambda p: p['partition'])]
    if baseline_assignment != plan['baseline']['socket_assignment'] or selected_assignment != plan['optimized']['socket_assignment']:
        raise ValueError('Reported socket assignment differs from the placement to execute')
    shape = plan['local_shape']
    expected_edges = halo_edges(shape, grid)
    if expected_edges != plan.get('halo_edges'):
        raise ValueError('The process grid does not match the planned halo')
    rows, halos, owned = _rows(shape, grid)
    for edge in expected_edges:
        if len(halos[edge['sender']][edge['receiver']]) * 8 != edge['bytes']:
            raise AssertionError('Constructed halo disagrees with planned traffic')
    baseline = [{**place, 'partition': rank} for rank, place in enumerate(by_domain)]
    before, before_workers = _execute_assignment(shape, baseline, rows, halos, owned)
    after, after_workers = _execute_assignment(shape, optimized, rows, halos, owned)
    total = len(before[0])
    summaries = []
    for case in range(3):
        if before[case] != after[case]:
            raise AssertionError('Placement changed numerical output')
        # Independent global reference has no partition/halo lookup.
        for partition_rows in rows:
            for index, columns in partition_rows:
                expected = sum(coefficient * _value(col, total, case) for col, coefficient in columns)
                if after[case][index] != expected:
                    raise AssertionError('Distributed result differs from global reference')
        summaries.append({'case': case, 'sum_eighths': int(sum(after[case]) * 8),
                          'weighted_sum_eighths': sum((i + 1) * int(v * 8) for i, v in enumerate(after[case]))})
    actual_edges = [{'sender': s, 'receiver': d, 'bytes': len(halos[s][d]) * 8}
                    for s in range(partitions) for d in range(partitions)]
    costs = {name: cross_socket_bytes(actual_edges, plan[name]['socket_assignment']) for name in ('baseline', 'optimized')}
    for name, value in costs.items():
        if value != plan[name]['cross_socket_bytes']:
            raise AssertionError('Executed logical traffic disagrees with plan')
    return {'status': 'passed', 'execution': 'local_processes_with_explicit_domain_assignment',
            'rows': total, 'numerical_cases': summaries, 'all_outputs_equal': True,
            'baseline_cross_socket_bytes': costs['baseline'], 'optimized_cross_socket_bytes': costs['optimized'],
            'total_halo_bytes': sum(e['bytes'] for e in actual_edges),
            'worker_mapping': {'baseline': before_workers, 'optimized': after_workers},
            'traffic_scope': 'Unique FP64 halo payload per receiver per SpMV; excludes local transport framing',
            'physical_numa_binding': 'not_performed', 'target_performance': 'not_measured'}
