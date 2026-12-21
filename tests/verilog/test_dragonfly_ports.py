"""Cable-independent Dragonfly pin mapping through the real Verilog elaborator."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
YOSYS = os.environ.get('YOSYS', 'yosys')

class DragonflyPorts(unittest.TestCase):
    def elaborate(self, groups, routers, links, global_ports, ports):
        size = max(1, groups * routers * ports)
        count = max(1, groups * routers * (routers - 1) // 2 + groups * (groups - 1) // 2 * links)
        source = f"""module top(inout wire [{size-1}:0] bank0, bank1,
            inout wire [{count-1}:0] a0, b0, a1, b1);
            rt_dragonfly_ports #(.GROUPS({groups}), .ROUTERS({routers}),
                .LINKS_PER_PAIR({links}), .GLOBAL_PORTS_PER_ROUTER({global_ports}),
                .PORTS_PER_ROUTER({ports}))
                first(.ports(bank0), .a(a0), .b(b0)),
                second(.ports(bank1), .a(a1), .b(b1));
            endmodule"""
        with tempfile.TemporaryDirectory(prefix='racktwin-dragonfly-ports-') as temp:
            directory = Path(temp)
            # An absent implementation is a real unknown-module failure, not a copy error.
            library = ROOT / 'libraries/topologies/dragonfly_ports.v'
            (directory / 'library.v').write_text(library.read_text() if library.exists() else '')
            (directory / 'design.v').write_text(source)
            result = subprocess.run([YOSYS, '-Q', '-T', '-p',
                'read_verilog -defer library.v design.v; hierarchy -check -top top; '
                'flatten; write_json output.json'], cwd=directory,
                capture_output=True, text=True, timeout=120)
            output = directory / 'output.json'
            return result, json.loads(output.read_text()) if output.exists() else None

    def test_exact_pairs_spares_and_independent_instances(self):
        for dimensions, expected in [
            ((3, 2, 1, 2, 4), [(0,4),(8,12),(16,20),(5,13),(1,17),(14,21)]),
            ((2, 1, 1, 1, 2), [(0,2)]),
            ((2, 3, 2, 1, 4), [(0,4),(1,8),(5,9),(12,16),(13,20),(17,21),(10,22),(2,14)])]:
            with self.subTest(dimensions=dimensions):
                result, design = self.elaborate(*dimensions)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                ports = design['modules']['top']['ports']
                banks = []
                for i in range(2):
                    bank = ports[f'bank{i}']['bits']
                    actual = list(zip(ports[f'a{i}']['bits'], ports[f'b{i}']['bits']))
                    self.assertEqual(actual, [(bank[a], bank[b]) for a,b in expected])
                    self.assertEqual(len(set(bank)), len(bank))
                    self.assertEqual(len({v for pair in actual for v in pair}), 2*len(expected))
                    banks.append(set(bank))
                self.assertTrue(banks[0].isdisjoint(banks[1]))

    def test_invalid_dimensions_and_per_router_capacity_reject(self):
        for dimensions, diagnostic in [
            ((1,2,1,1,2), 'rt_error_invalid_dragonfly_port_dimensions'),
            ((2,0,1,1,2), 'rt_error_invalid_dragonfly_port_dimensions'),
            ((2,2,0,1,2), 'rt_error_invalid_dragonfly_port_dimensions'),
            ((2,2,3,1,2), 'rt_error_invalid_dragonfly_port_dimensions'),
            ((2,2,1,0,2), 'rt_error_invalid_dragonfly_port_dimensions'),
            ((2,2,1,1,1), 'rt_error_invalid_dragonfly_port_dimensions'),
            ((3,2,1,1,3), 'rt_error_dragonfly_router_global_capacity')]:
            with self.subTest(dimensions=dimensions):
                result, _ = self.elaborate(*dimensions)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(diagnostic, result.stdout + result.stderr)

if __name__ == '__main__':
    unittest.main()
