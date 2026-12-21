"""Native reusable tier-map pin assignment, checked by real Verilog elaboration."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
YOSYS = os.environ.get('YOSYS', 'yosys')


class RotatingTier(unittest.TestCase):
    def elaborate(self, sources, destinations, links, ports):
        source_width = max(1, sources * links)
        destination_width = max(1, destinations * ports)
        source = f'''module top(
            inout wire [{source_width-1}:0] up0, up1,
            inout wire [{destination_width-1}:0] down0, down1);
            rt_rotating_tier_ports #(.SOURCES({sources}), .DESTINATIONS({destinations}),
                .LINKS_PER_SOURCE({links}), .PORTS_PER_DESTINATION({ports}))
                first(.source_side(up0), .destination_side(down0)),
                second(.source_side(up1), .destination_side(down1));
            endmodule'''
        with tempfile.TemporaryDirectory(prefix='racktwin-rotating-tier-') as temp:
            directory = Path(temp)
            shutil.copyfile(ROOT / 'libraries/topologies/rotating_tier.v', directory / 'library.v')
            (directory / 'design.v').write_text(source)
            result = subprocess.run([YOSYS, '-Q', '-T', '-p',
                'read_verilog -defer library.v design.v; hierarchy -check -top top; '
                'flatten; write_json output.json'], cwd=directory,
                capture_output=True, text=True, timeout=120)
            output = directory / 'output.json'
            return result, json.loads(output.read_text()) if output.exists() else None

    def test_exact_pin_maps_spares_and_independent_instances(self):
        # Hand-enumerated destination indices; not regenerated from production logic.
        for dimensions, expected in [((3, 2, 2, 3), [0, 3, 4, 1, 2, 5]),
                                     ((4, 2, 1, 2), [0, 2, 1, 3]),
                                     ((2, 3, 2, 2), [0, 2, 3, 4])]:
            with self.subTest(dimensions=dimensions):
                result, design = self.elaborate(*dimensions)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                ports = design['modules']['top']['ports']
                instance_bits = []
                for instance in range(2):
                    upstream = ports[f'up{instance}']['bits']
                    downstream = ports[f'down{instance}']['bits']
                    self.assertEqual(upstream, [downstream[i] for i in expected])
                    self.assertEqual(len(set(upstream)), len(expected))
                    self.assertEqual(len(set(downstream)), len(downstream))
                    instance_bits.append(set(downstream))
                self.assertTrue(instance_bits[0].isdisjoint(instance_bits[1]))

    def test_invalid_dimensions_and_port_overflow_reject(self):
        for dimensions, diagnostic in [
            ((0, 2, 1, 1), 'rt_error_invalid_rotating_tier_dimensions'),
            ((2, 0, 1, 1), 'rt_error_invalid_rotating_tier_dimensions'),
            ((2, 2, 0, 1), 'rt_error_invalid_rotating_tier_dimensions'),
            ((2, 2, 1, 0), 'rt_error_invalid_rotating_tier_dimensions'),
            ((3, 2, 2, 2), 'rt_error_rotating_tier_port_capacity')]:
            with self.subTest(dimensions=dimensions):
                result, _ = self.elaborate(*dimensions)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(diagnostic, result.stdout + result.stderr)

    def test_source_and_link_cycles_match_independent_arrival_enumeration(self):
        # A stateful arrival ledger is independent of the library's cycle counts.
        # Cover complete/partial cycles of both sources and links, and the full
        # Azure-inspired plane that exposed the elaboration-budget regression.
        for sources, destinations, links in [(1, 1, 7), (7, 3, 6), (17, 3, 7),
                                             (2, 7, 3), (9, 5, 64)]:
            with self.subTest(dimensions=(sources, destinations, links)):
                arrivals = [[] for _ in range(destinations)]
                assignments = []
                for source in range(sources):
                    for link in range(links):
                        destination = (source + link) % destinations
                        assignments.append((destination, len(arrivals[destination])))
                        arrivals[destination].append((source, link))
                capacity = max(map(len, arrivals)) + 1  # also retain spare pins
                result, design = self.elaborate(sources, destinations, links, capacity)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                ports = design['modules']['top']['ports']
                for instance in range(2):
                    downstream = ports[f'down{instance}']['bits']
                    self.assertEqual(ports[f'up{instance}']['bits'],
                                     [downstream[d * capacity + p] for d, p in assignments])


if __name__ == '__main__':
    unittest.main()
