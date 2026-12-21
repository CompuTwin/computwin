"""Functional host-mediated transport over admitted model paths, without timing claims."""
from collections import deque


def shortest_path(graph, source, destination):
    """Find a bounded, deterministic path through explicitly admitted forwarding."""
    if source not in graph or destination not in graph:
        raise ValueError('halo endpoint absent from admitted graph')
    parents = {source: None}
    pending = deque([source])
    while pending:
        node = pending.popleft()
        if node == destination:
            route = []
            while node is not None:
                route.append(node)
                node = parents[node]
            return tuple(reversed(route))
        for neighbor in sorted(graph[node]):
            if neighbor not in graph:
                raise ValueError('dangling admitted transport edge')
            if neighbor not in parents:
                parents[neighbor] = node
                pending.append(neighbor)
    raise ValueError('disconnected halo destination')


class RoutePlanner:
    """Cache deterministic shortest paths, restricting hall traffic to two tiers.

    Ownership and tiers come from admitted inventory; terminal spelling is used
    only for the specified lexicographic tie break.
    """
    def __init__(self, graph, switches=()):
        self.graph = graph
        self.tiers = {switch.owner: switch.tier for switch in switches}
        self.cache = {}
        self.leaves = {}

    def _leaf(self, endpoint):
        if endpoint not in self.leaves:
            pending, seen, leaves = deque([endpoint]), {endpoint}, set()
            while pending:
                node = pending.popleft()
                if node[1] in self.tiers:
                    if self.tiers[node[1]] == 'leaf': leaves.add(node[1])
                    continue
                for peer in self.graph.get(node, ()):
                    if peer not in seen:
                        seen.add(peer); pending.append(peer)
            if len(leaves) != 1:
                raise ValueError('disconnected or ambiguous endpoint leaf')
            self.leaves[endpoint] = leaves.pop()
        return self.leaves[endpoint]

    def __call__(self, source, destination):
        pair = source, destination
        if pair in self.cache:
            return self.cache[pair]
        if not self.tiers or source[1] == destination[1]:
            route = shortest_path(self.graph, source, destination)
        else:
            first, last = self._leaf(source), self._leaf(destination)
            # A state records distinct consecutive switch owners. No transit
            # adapter or third leaf can connect two otherwise disjoint spines.
            initial = source, ()
            parents, pending = {initial: None}, deque([initial])
            finish = None
            while pending:
                state = pending.popleft()
                node, owners = state
                if node == destination:
                    finish = state; break
                for peer in sorted(self.graph[node]):
                    owner = peer[1]
                    if owner not in self.tiers and owner not in (source[1], destination[1]):
                        continue
                    sequence = owners
                    if owner in self.tiers and (not owners or owners[-1] != owner):
                        sequence += (owner,)
                        if sequence[0] != first: continue
                        if first == last:
                            if sequence != (first,): continue
                        elif (len(sequence) > 3
                              or len(sequence) == 2 and self.tiers[owner] != 'spine'
                              or len(sequence) == 3 and owner != last):
                            continue
                    following = peer, sequence
                    if following not in parents:
                        parents[following] = state; pending.append(following)
            if finish is None:
                raise ValueError('disconnected halo destination through valid leaf/spine path')
            nodes = []
            while finish is not None:
                nodes.append(finish[0]); finish = parents[finish]
            route = tuple(reversed(nodes))
        self.cache[pair] = route
        return route


class HaloExchange:
    """Collect one generation, publishing cells only after complete exact delivery.

    Expected keys are (destination tile, halo offset), values are
    (source tile, source endpoint, destination endpoint). Routes are preflighted
    before any delivery. A protocol violation permanently poisons this exchange;
    missing deliveries can arrive before commit is retried. The runner must not
    start firmware until commit returns a complete collection.
    """
    def __init__(self, generation, expected, graph, *, planner=None):
        if type(generation) is not int or not 1 <= generation <= 0xffffffff:
            raise ValueError('invalid halo generation')
        self.generation = generation
        self.expected = dict(expected)
        self.routes = {}
        for sender, source, destination in self.expected.values():
            pair = (source, destination)
            if pair not in self.routes:
                self.routes[pair] = (planner or (lambda a, b: shortest_path(graph, a, b)))(source, destination)
        self.received = {}
        self.failed = False
        self.committed = False

    def deliver(self, generation, sender, destination, offset, value):
        if type(destination) is not str or type(sender) is not str or type(offset) is not int:
            self.failed = True
            raise ValueError('malformed halo address')
        key = (destination, offset)
        expected = self.expected.get(key)
        valid = (not self.failed and not self.committed
                 and type(generation) is int and generation == self.generation
                 and type(offset) is int and expected is not None
                 and expected[0] == sender and key not in self.received
                 and type(value) is int and value in (0, 1))
        if not valid:
            self.failed = True
            raise ValueError('invalid, duplicate, or stale halo delivery')
        self.received[key] = value

    def commit(self):
        if self.failed or self.committed:
            raise ValueError('halo exchange failed or already committed')
        missing = self.expected.keys() - self.received.keys()
        if missing:
            raise ValueError(f'incomplete halo generation: {len(missing)} cells missing')
        receipts = []
        for key, (sender, source, destination) in sorted(self.expected.items()):
            receipts.append({'generation': self.generation, 'source': sender,
                             'destination': key[0], 'offset': key[1],
                             'route': self.routes[(source, destination)]})
        self.committed = True
        return dict(self.received), receipts
