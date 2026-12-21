"""Topology-library tests against real Verilog elaboration and physical endpoints."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / 'examples/verilog'
YOSYS = os.environ.get('YOSYS', 'yosys')
spec = importlib.util.spec_from_file_location('inventory_check', EXAMPLES / 'check.py')
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)


def design(leaves, spines, links, length=8000, planes=1):
    return f'''
module plane;
    localparam L = {leaves}, S = {spines}, K = {links};
    wire [L*S*K-1:0] leaf_ports, spine_ports;
    genvar i;
    for (i=0; i<L; i=i+1) begin : leaves
        (* rt_name_prefix="leaf", rt_index=i *)
        rt_switch #(.PORTS(S*K)) device(.p(leaf_ports[i*S*K +: S*K]));
    end
    for (i=0; i<S; i=i+1) begin : spines
        (* rt_name_prefix="spine", rt_index=i *)
        rt_switch #(.PORTS(L*K)) device(.p(spine_ports[i*L*K +: L*K]));
    end
    rt_leaf_spine_links #(.LEAVES(L), .SPINES(S), .LINKS_PER_PAIR(K),
                         .LENGTH_MM({length})) fabric(
        .leaf_ports(leaf_ports), .spine_ports(spine_ports));
endmodule
module top;
    genvar p;
    for (p=0; p<{planes}; p=p+1) begin : planes
        (* rt_name_prefix="plane", rt_index=p *) plane fabric();
    end
endmodule
'''


class TopologyLibraries(unittest.TestCase):
    def elaborate(self, source):
        library = EXAMPLES / 'lib/leaf_spine.v'
        self.assertTrue(library.is_file(), 'missing reusable leaf/spine wiring library')
        with tempfile.TemporaryDirectory(prefix='computwin-topology-library-') as temp:
            directory = Path(temp)
            shutil.copy2(library, directory / 'leaf_spine.v')
            shutil.copy2(EXAMPLES / 'primitives.v', directory)
            (directory / 'design.v').write_text(source)
            result = subprocess.run([YOSYS, '-Q', '-T', '-p',
                'read_verilog -defer primitives.v leaf_spine.v design.v; '
                'hierarchy -check -top top; write_json design.json'],
                cwd=directory, capture_output=True, text=True, timeout=120)
            output = directory / 'design.json'
            return result, json.loads(output.read_text()) if output.exists() else None

    def test_leaf_spine_sizes_and_parallel_links_have_exact_endpoints(self):
        for leaves, spines, links in [(1, 1, 1), (2, 1, 4), (3, 2, 2), (4, 3, 1)]:
            with self.subTest(leaves=leaves, spines=spines, links=links):
                result, elaborated = self.elaborate(design(leaves, spines, links))
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                inventory = checker.Inventory(elaborated, 'top')
                self.assertEqual(len(inventory.devices()), leaves + spines)
                expected = {tuple(sorted((f'plane0.leaf{l}.p{s*links+k}',
                                          f'plane0.spine{s}.p{l*links+k}')))
                            for l in range(leaves) for s in range(spines) for k in range(links)}
                self.assertEqual({tuple(c['endpoints']) for c in inventory.cables}, expected)
                self.assertEqual(len(inventory.cables), leaves * spines * links)
                self.assertTrue(all(c['length_m'] == 8 and c['strands'] == 2
                                    for c in inventory.cables))

    def test_reused_planes_do_not_share_devices_or_cables(self):
        result, elaborated = self.elaborate(design(3, 2, 2, planes=2))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        inventory = checker.Inventory(elaborated, 'top')
        self.assertEqual(len(inventory.devices()), 10)
        self.assertEqual(len(inventory.cables), 24)
        for cable in inventory.cables:
            self.assertEqual(cable['endpoints'][0].split('.')[0],
                             cable['endpoints'][1].split('.')[0])

    def test_invalid_dimensions_and_unspecified_length_fail_elaboration(self):
        for leaves, spines, links, length in [(0, 2, 1, 8000), (2, 0, 1, 8000),
                                             (2, 2, 0, 8000), (2, 2, 1, 0),
                                             (-1, 2, 1, 8000)]:
            with self.subTest(values=(leaves, spines, links, length)):
                result, _ = self.elaborate(design(leaves, spines, links, length))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('rt_error_positive_leaf_spine_parameters_required',
                              result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
