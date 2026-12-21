"""Configured stencil placement derived from resolved NUMA membership."""
from itertools import combinations
from math import prod
from computwin_topology.topology import placements


def process_grid(domain_count):
    """Factor resolved domain count into a 3-D process grid.

    Prefer a balanced grid. Equal spreads keep the lexicographically smaller
    factor tuple, which is 2x2x2 when the definition has eight domains.
    """
    if not isinstance(domain_count, int) or isinstance(domain_count, bool) or domain_count < 1:
        raise ValueError('A stencil needs at least one configured domain')
    best = None
    for px in range(1, domain_count + 1):
        if domain_count % px:
            continue
        rest = domain_count // px
        for py in range(1, rest + 1):
            if rest % py:
                continue
            grid = (px, py, rest // py)
            score = (max(grid) - min(grid), grid)
            if best is None or score < best[0]:
                best = (score, grid)
    return best[1]


def rank_coordinates(rank, grid):
    px, py, _ = grid
    return rank % px, (rank // px) % py, rank // (px * py)


def halo_edges(local_shape, grid):
    """Directed packed payload for a 27-point stencil on the resolved process grid.

    Each sender contributes each required owned double once per receiving partition.
    A shared axis contributes that local dimension; a differing axis contributes one.
    """
    if len(local_shape) != 3 or any(not isinstance(n, int) or isinstance(n, bool) or n < 1 for n in local_shape):
        raise ValueError('Three positive local grid dimensions are required')
    if len(grid) != 3 or any(not isinstance(n, int) or isinstance(n, bool) or n < 1 for n in grid):
        raise ValueError('The process grid needs three positive dimensions')
    edges = []
    for sender in range(prod(grid)):
        origin = rank_coordinates(sender, grid)
        for receiver in range(prod(grid)):
            if sender == receiver:
                continue
            destination = rank_coordinates(receiver, grid)
            values = 1
            adjacent = True
            for axis in range(3):
                delta = abs(origin[axis] - destination[axis])
                if delta > 1:
                    adjacent = False
                    break
                if delta == 0:
                    values *= local_shape[axis]
            if adjacent:
                edges.append({'sender': sender, 'receiver': receiver, 'values': values, 'bytes': values * 8})
    return edges


def cross_socket_bytes(edges, assignment):
    return sum(edge['bytes'] for edge in edges if assignment[edge['sender']] != assignment[edge['receiver']])


def _socket_assignments(capacities):
    """Assignments whose socket populations equal the resolved domain counts."""
    count = sum(capacities)

    def walk(socket, used):
        if socket == len(capacities) - 1:
            assignment = [len(capacities) - 1] * count
            for index, ranks in enumerate(used):
                for rank in ranks:
                    assignment[rank] = index
            yield tuple(assignment)
            return
        remaining = [rank for rank in range(count) if all(rank not in chosen for chosen in used)]
        for chosen in combinations(remaining, capacities[socket]):
            yield from walk(socket + 1, (*used, chosen))

    yield from walk(0, ())


def plan_stencil(capture, local_shape):
    """Place one partition on each resolved domain and minimize cross-socket halo."""
    if capture.get('strategy') != 'numa':
        raise ValueError('A stencil plan requires a configured NUMA capture')
    domains = placements(capture)
    if not domains:
        raise ValueError('A stencil plan requires configured NUMA domains')
    sockets = sorted({socket for _, socket, _ in domains})
    capacities = [sum(domain[1] == socket for domain in domains) for socket in sockets]
    grid = process_grid(len(domains))
    baseline = [sockets.index(domain[1]) for domain in domains]
    edges = halo_edges(local_shape, grid)
    best = None
    widest = 0
    examined = 0
    for assignment in _socket_assignments(capacities):
        examined += 1
        payload = cross_socket_bytes(edges, assignment)
        widest = max(widest, payload)
        candidate = (payload, assignment)
        if best is None or candidate < best:
            best = candidate
    minimum, selected = best
    available = [[domain for domain in domains if domain[1] == socket] for socket in sockets]
    mapping = []
    for rank, socket in enumerate(selected):
        domain, socket_id, components = available[socket].pop(0)
        mapping.append({'partition': rank, 'configured_domain': domain, 'configured_socket': socket_id,
                        'components': list(components)})
    before = cross_socket_bytes(edges, baseline)
    return {'status': 'planned', 'source': capture['source'], 'snapshot': capture['snapshot'],
            'coverage': capture['coverage'], 'local_shape': list(local_shape), 'process_grid': list(grid),
            'rows_per_partition': prod(local_shape),
            'baseline': {'policy': 'Partition rank order paired with configured domains sorted by identity',
                         'socket_assignment': baseline, 'cross_socket_bytes': before},
            'optimized': {'socket_assignment': list(selected), 'placement': mapping, 'cross_socket_bytes': minimum},
            'proof': {'method': 'Exhaustive enumeration of rank-to-socket assignments that preserve each socket domain count',
                      'assignments_examined': examined, 'minimum_cross_socket_bytes': minimum,
                      'max_cross_socket_bytes': widest,
                      'globally_optimal_for_defined_cost': True},
            'reduction_bytes': before - minimum, 'reduction_fraction': (before - minimum) / before if before else 0,
            'total_halo_bytes': sum(edge['bytes'] for edge in edges), 'halo_edges': edges,
            'cost_definition': 'Directed packed halo payload: unique owned FP64 value once per receiver per SpMV',
            'unchanged': ['Partition geometry', 'Rows per partition', 'Matrix entries', 'SpMV arithmetic', 'Total halo payload'],
            'not_established': ['OS rank/domain binding', 'Physical memory placement or cache traffic',
                                'Target latency/bandwidth', 'Target SpMV or solver speedup', 'Optimality for other objectives']}


def stencil_mapping(plan):
    """Rank file a program reads: domain, halo partners, and socket peers."""
    placement = plan['optimized']['placement']
    partners = {place['partition']: set() for place in placement}
    for edge in plan['halo_edges']:
        partners[edge['sender']].add(edge['receiver'])
        partners[edge['receiver']].add(edge['sender'])
    ranks = []
    for place in sorted(placement, key=lambda item: item['partition']):
        rank = place['partition']
        ranks.append({
            'rank': rank,
            'configured_domain': place['configured_domain'],
            'configured_socket': place['configured_socket'],
            'halo_partners': sorted(partners[rank]),
            'shares_socket_with': sorted(
                other['partition'] for other in placement
                if other['configured_socket'] == place['configured_socket'] and other['partition'] != rank),
        })
    return {
        'format': 'computwin-stencil-mapping-v1',
        'source': plan['source'],
        'snapshot': plan['snapshot'],
        'local_shape': list(plan['local_shape']),
        'process_grid': list(plan['process_grid']),
        'baseline': {'socket_assignment': list(plan['baseline']['socket_assignment']),
                     'cross_socket_bytes': plan['baseline']['cross_socket_bytes']},
        'optimized': {'socket_assignment': list(plan['optimized']['socket_assignment']),
                      'cross_socket_bytes': plan['optimized']['cross_socket_bytes']},
        'ranks': ranks,
    }
