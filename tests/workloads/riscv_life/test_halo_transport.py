"""Generation barriers reject corrupt delivery without exposing partial halos."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life'))


class HaloTransportTests(unittest.TestCase):
    def test_routes_and_atomic_generation_barrier(self):
        from halo_transport import HaloExchange, shortest_path
        graph = {'a': ('b',), 'b': ('a', 'c'), 'c': ('b',), 'isolated': ()}
        self.assertEqual(shortest_path(graph, 'a', 'c'), ('a', 'b', 'c'))
        with self.assertRaises(ValueError):
            shortest_path(graph, 'a', 'isolated')
        expected = {('tile0', 0): ('tile1', 'a', 'c'), ('tile1', 0): ('tile0', 'c', 'a')}
        exchange = HaloExchange(1, expected, graph)
        exchange.deliver(1, 'tile1', 'tile0', 0, 1)
        with self.assertRaises(ValueError):
            exchange.commit()
        exchange.deliver(1, 'tile0', 'tile1', 0, 0)
        cells, receipts = exchange.commit()
        self.assertEqual(cells, {('tile0', 0): 1, ('tile1', 0): 0})
        self.assertEqual(receipts[0]['route'], ('a', 'b', 'c'))
        with self.assertRaises(ValueError):
            exchange.commit()

    def test_duplicate_stale_wrong_sender_and_invalid_payload_poison_barrier(self):
        from halo_transport import HaloExchange
        graph = {'a': ('b',), 'b': ('a',)}
        for failure in ['duplicate', 'stale', 'sender', 'destination', 'payload', 'unhashable_offset', 'unhashable_destination']:
            with self.subTest(failure=failure):
                exchange = HaloExchange(7, {('dst', 0): ('src', 'a', 'b')}, graph)
                args = [7, 'src', 'dst', 0, 1]
                if failure == 'duplicate':
                    exchange.deliver(*args)
                if failure == 'stale':
                    args[0] = 6
                if failure == 'sender':
                    args[1] = 'other'
                if failure == 'destination':
                    args[3] = 2
                if failure == 'payload':
                    args[4] = 2
                if failure == 'unhashable_offset':
                    args[3] = []
                if failure == 'unhashable_destination':
                    args[2] = []
                with self.assertRaises(ValueError):
                    exchange.deliver(*args)
                with self.assertRaises(ValueError):
                    exchange.commit()

class HallRoutingTests(unittest.TestCase):
    def test_two_tiers_direct_leaf_and_no_third_leaf_detour(self):
        from halo_transport import RoutePlanner, shortest_path
        from types import SimpleNamespace
        def p(owner, terminal): return ('fabric', owner, 'ports', terminal)
        graph = {}
        def edge(a, b):
            graph.setdefault(a, set()).add(b); graph.setdefault(b, set()).add(a)
        # Three leaves, two spines. Removing A-X and B-Y leaves a generic
        # A-Y-C-X-B detour, which is forbidden by the two-tier contract.
        for leaf, spines in [('A', 'XY'), ('B', 'XY'), ('C', 'XY')]:
            ports = [p(leaf, s) for s in spines] + [p(leaf, 'down')]
            for a in ports:
                for b in ports:
                    if a != b: edge(a,b)
            for s in spines: edge(p(leaf,s),p(s,leaf))
        for s in 'XY':
            for a in 'ABC':
                for b in 'ABC':
                    if a != b: edge(p(s,a),p(s,b))
        for host,leaf in [('host1','A'),('host2','B'),('host3','A')]: edge(p(host,'nic'),p(leaf,'down'))
        switches = [SimpleNamespace(owner=o,tier='leaf' if o in 'ABC' else 'spine') for o in 'ABCXY']
        planner = RoutePlanner(graph, switches)
        source,destination = p('host1','nic'),p('host2','nic')
        route = planner(source,destination)
        tiers = lambda r: tuple(dict.fromkeys(n[1] for n in r if n[1] in 'ABCXY'))
        self.assertEqual(tiers(route), ('A','X','B'))
        self.assertEqual(route,shortest_path(graph,source,destination))
        self.assertEqual(tiers(planner(source,p('host3','nic'))),('A',))
        for a,b in [(p('A','X'),p('X','A'))]: graph[a].remove(b);graph[b].remove(a)
        route = RoutePlanner(graph,switches)(source,destination)
        self.assertEqual(tiers(route),('A','Y','B'))
        self.assertTrue(all(b in graph[a] for a,b in zip(route,route[1:])))
        a,b=p('B','Y'),p('Y','B');graph[a].remove(b);graph[b].remove(a)
        self.assertTrue(shortest_path(graph,source,destination))
        with self.assertRaisesRegex(ValueError,'disconnected'):
            RoutePlanner(graph,switches)(source,destination)


if __name__ == '__main__':
    unittest.main()
