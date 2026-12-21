import hashlib
import importlib.util
import json
import shutil
from pathlib import Path
import tempfile
import struct
import sys
import unittest

ROOT = Path(__file__).resolve().parents[3]
MODULE = ROOT / 'examples/workloads/riscv-life/build_firmware.py'


class FirmwareBuildTests(unittest.TestCase):
    def test_compiles_rv32i_images_at_each_core_reset_address(self):
        self.assertTrue(MODULE.is_file(), 'RISC-V firmware builder is missing')
        spec = importlib.util.spec_from_file_location('life_firmware_build', MODULE)
        builder = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(builder)
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / 'images'
            manifest = builder.build_firmware(output, cores=2)
            self.assertEqual(manifest['format'], 'computwin.riscv-life-firmware.v1')
            self.assertEqual(manifest['workload_abi'], 'computwin.riscv-life-tile.v1')
            self.assertEqual(manifest['isa'], 'rv32i')
            for tool in ('compiler', 'linker', 'objcopy'):
                self.assertTrue(manifest['toolchain'][tool]['executable'])
                self.assertTrue(manifest['toolchain'][tool]['version'])
            self.assertIn('-march=rv32i', manifest['compile_flags'])
            layout = manifest['memory_layout']
            self.assertEqual(layout['stack_budget_bytes'], 2048)
            self.assertEqual(layout['stack_grows'], 'down')
            regions = sorted(layout['regions'], key=lambda region: region['offset'])
            self.assertEqual({region['name'] for region in regions},
                             {'firmware', 'current', 'halo', 'config', 'next', 'mailbox', 'stack'})
            for left, right in zip(regions, regions[1:]):
                self.assertLessEqual(left['offset'] + left['bytes'], right['offset'])
            self.assertEqual(regions[-1]['offset'] + regions[-1]['bytes'], 32768)
            self.assertEqual(len(manifest['images']), 2)
            for core, image in enumerate(manifest['images']):
                self.assertEqual(image['core'], core)
                self.assertEqual(image['reset_pc'], core * 32768)
                data = (output / image['path']).read_bytes()
                self.assertEqual(len(data), 32768)
                self.assertGreater(image['program_bytes'], 0)
                self.assertLessEqual(image['program_bytes'], 0x4000)
                self.assertEqual(hashlib.sha256(data).hexdigest(), image['sha256'])
                self.assertEqual(data[0x4000:], bytes(0x4000))
                self.assertNotEqual(data[:32], bytes(32))
            self.assertEqual(json.loads((output / 'manifest.json').read_text()), manifest)
            with self.assertRaises(FileExistsError):
                builder.build_firmware(output, cores=2)


    def test_oversized_compiler_stack_frame_is_rejected_atomically(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            shutil.copy(MODULE, root / 'build_firmware.py')
            shutil.copytree(MODULE.parent / 'firmware', root / 'firmware')
            (root / 'firmware/life.c').write_text(
                'int main(void) { volatile unsigned char scratch[4096]; '
                'for (unsigned int i=0; i<4096; ++i) scratch[i]=(unsigned char)i; '
                'return scratch[0]; }')
            spec = importlib.util.spec_from_file_location('oversized_build', root / 'build_firmware.py')
            builder = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(builder)
            output = root / 'images'
            with self.assertRaisesRegex(ValueError, 'stack frame'):
                builder.build_firmware(output, cores=1)
            self.assertFalse(output.exists())

    def test_all_128_cores_compute_torus_generations_and_reject_replay(self):
        sys.path.insert(0, str(MODULE.parent))
        from build_firmware import build_firmware
        from rv32 import Chip
        width, height, tile = 48, 24, 3
        grid = [[int((x * 17 + y * 31) % 13 < 4) for x in range(width)]
                for y in range(height)]
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / 'images'
            manifest = build_firmware(output, cores=128)
            chip = Chip(core_count=128)
            chip.load_images([(output / image['path']).read_bytes()
                              for image in manifest['images']])
            for generation in range(1, 4):
                # Independent scalar full-grid oracle: no tile/halo helper reuse.
                expected = []
                for y in range(height):
                    row = []
                    for x in range(width):
                        count = sum(grid[(y + dy) % height][(x + dx) % width]
                                    for dy in (-1, 0, 1) for dx in (-1, 0, 1)
                                    if dx or dy)
                        row.append(int(count == 3 or (count == 2 and grid[y][x])))
                    expected.append(row)
                chip.reset()
                for core in range(128):
                    x, y = (core % 16) * tile, (core // 16) * tile
                    halo = bytes(grid[(y + dy) % height][(x + dx) % width]
                                 for dy in range(-1, tile + 1)
                                 for dx in range(-1, tile + 1))
                    chip.write_bank(core, 0x5100, halo)
                    chip.write_bank(core, 0x5200, struct.pack('<4I', 0x52544c31, tile, tile, generation))
                result = chip.run(1000000)
                self.assertEqual(result['reason'], 'complete', result)
                self.assertEqual(result['statuses'], [0x80000000] * 128)
                self.assertTrue(all(count > 0 for count in result['per_core_instructions']))
                actual = [[0] * width for _ in range(height)]
                for core in range(128):
                    cells = chip.read_bank(core, 0x5000, tile * tile)
                    x, y = (core % 16) * tile, (core // 16) * tile
                    for offset, cell in enumerate(cells):
                        actual[y + offset // tile][x + offset % tile] = cell
                    magic, finished, population, count = struct.unpack('<4I', chip.read_bank(core, 0x7000, 16))
                    self.assertEqual((magic, finished, population, count),
                                     (0x52544c31, generation, sum(cells), tile * tile))
                self.assertEqual(actual, expected)
                grid = actual
            before = [chip.read_bank(core, 0x5000, 9) for core in range(128)]
            chip.reset()  # Reusing generation 3 must fail before publishing anything.
            result = chip.run(100000)
            self.assertEqual(result['statuses'], [0x80000002] * 128)
            self.assertEqual(before, [chip.read_bank(core, 0x5000, 9) for core in range(128)])


class FirmwareCorpusTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(MODULE.parent))
        from build_firmware import build_firmware
        cls.temporary = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.temporary.cleanup)
        root = Path(cls.temporary.name)
        cls.first = build_firmware(root / 'first', cores=128)
        cls.second = build_firmware(root / 'second', cores=128)
        cls.images = [(root / 'first' / record['path']).read_bytes()
                      for record in cls.first['images']]

    def test_all_128_images_reproduce_in_independent_build_directories(self):
        self.assertEqual(self.first, self.second)
        self.assertEqual(len(self.first['images']), 128)
        for usage in self.first['compiler_stack_usage']:
            self.assertEqual(usage['kind'], 'static')
            self.assertLessEqual(usage['bytes'], 2048)
        self.assertEqual({usage['function'] for usage in self.first['compiler_stack_usage']}, {'main'})

    @staticmethod
    def scalar(grid):
        height, width = len(grid), len(grid[0])
        return [[int((neighbors := sum(grid[(y + dy) % height][(x + dx) % width]
                     for dy in (-1, 0, 1) for dx in (-1, 0, 1) if dx or dy)) == 3
                     or (neighbors == 2 and grid[y][x]))
                 for x in range(width)] for y in range(height)]

    def run_torus(self, grid, generations, tile=1):
        from rv32 import Chip
        width, height = len(grid[0]), len(grid)
        self.assertEqual((width, height), (16 * tile, 8 * tile))
        chip = Chip()
        chip.load_images(self.images)
        for core in range(128):
            chip.write_bank(core, 0x77f0, bytes([0xa5]) * 16)
        for generation in range(1, generations + 1):
            expected = self.scalar(grid)
            chip.reset()
            for core in range(128):
                x, y = core % 16 * tile, core // 16 * tile
                halo = bytes(grid[(y + dy) % height][(x + dx) % width]
                             for dy in range(-1, tile + 1) for dx in range(-1, tile + 1))
                chip.write_bank(core, 0x5100, halo)
                chip.write_bank(core, 0x5200, struct.pack('<4I', 0x52544c31, tile, tile, generation))
            result = chip.run(1_000_000)
            self.assertEqual(result['reason'], 'complete', result)
            self.assertEqual(result['statuses'], [0x80000000] * 128)
            self.assertTrue(all(count > 0 for count in result['per_core_instructions']))
            actual = [[0] * width for _ in range(height)]
            for core in range(128):
                cells = chip.read_bank(core, 0x5000, tile * tile)
                self.assertEqual(cells, chip.read_bank(core, 0x5400, tile * tile))
                self.assertEqual(chip.read_bank(core, 0x7000, 16),
                                 struct.pack('<4I', 0x52544c31, generation, sum(cells), tile * tile))
                self.assertEqual(chip.read_bank(core, 0x77f0, 16), bytes([0xa5]) * 16)
                x, y = core % 16 * tile, core // 16 * tile
                for offset, value in enumerate(cells):
                    actual[y + offset // tile][x + offset % tile] = value
            self.assertEqual(actual, expected)
            grid = actual
        return grid

    def test_named_patterns_on_all_128_cores(self):
        patterns = {
            'empty': set(), 'full': {(x, y) for y in range(8) for x in range(16)},
            'block': {(3, 3), (4, 3), (3, 4), (4, 4)},
            'blinker': {(3, 3), (4, 3), (5, 3)},
            'glider': {(1, 0), (2, 1), (0, 2), (1, 2), (2, 2)},
            'corner_blinker': {(15, 7), (0, 7), (1, 7)},
        }
        for name, points in patterns.items():
            with self.subTest(pattern=name):
                initial = [[int((x, y) in points) for x in range(16)] for y in range(8)]
                result = self.run_torus(initial, 4)
                if name in ('empty', 'block', 'blinker', 'corner_blinker'):
                    self.assertEqual(result, initial)
                elif name == 'full':
                    self.assertEqual(sum(map(sum, result)), 0)
                else:
                    shifted = {((x + 1) % 16, (y + 1) % 8) for x, y in points}
                    self.assertEqual(result, [[int((x, y) in shifted) for x in range(16)]
                                              for y in range(8)])

    def test_maximum_tiles_preserve_reserved_stack_guard(self):
        grid = [[int((x * 11 + y * 7) % 9 < 3) for x in range(128)] for y in range(64)]
        self.run_torus(grid, 1, tile=8)

    def test_tiny_periodic_domains_on_all_128_cores(self):
        from rv32 import Chip
        chip = Chip()
        chip.load_images(self.images)
        grids = [[[int((core + x + y) % 3 != 0) for x in range(1 + core % 2)]
                  for y in range(1 + (core // 2) % 2)] for core in range(128)]
        for generation in (1, 2, 3):
            chip.reset()
            expected = [self.scalar(grid) for grid in grids]
            for core, grid in enumerate(grids):
                width, height = len(grid[0]), len(grid)
                # Wrapped offset multiplicity matters on 1x1/1x2/2x1/2x2 tori.
                halo = bytes(grid[y % height][x % width] for y in range(-1, height + 1)
                             for x in range(-1, width + 1))
                chip.write_bank(core, 0x5100, halo)
                chip.write_bank(core, 0x5200, struct.pack('<4I', 0x52544c31, width, height, generation))
            result = chip.run(1_000_000)
            self.assertEqual(result['statuses'], [0x80000000] * 128)
            for core, grid in enumerate(expected):
                flat = bytes(value for row in grid for value in row)
                self.assertEqual(chip.read_bank(core, 0x5000, len(flat)), flat)
                self.assertEqual(chip.read_bank(core, 0x7000, 16),
                                 struct.pack('<4I', 0x52544c31, generation, sum(flat), len(flat)))
            grids = expected

    def test_bad_dimensions_magic_and_sequences_publish_nothing_on_128_cores(self):
        from rv32 import Chip
        cases = [((0, 1, 1, 1), (0, 0, 0, 0), 1),
                 ((0x52544c31, 0, 1, 1), (0, 0, 0, 0), 1),
                 ((0x52544c31, 9, 1, 1), (0, 0, 0, 0), 1),
                 ((0x52544c31, 1, 0, 1), (0, 0, 0, 0), 1),
                 ((0x52544c31, 1, 9, 1), (0, 0, 0, 0), 1),
                 ((0x52544c31, 1, 1, 0), (0, 0, 0, 0), 2),
                 ((0x52544c31, 1, 1, 2), (0, 0, 0, 0), 2),
                 ((0x52544c31, 1, 1, 2), (0, 1, 0, 0), 2),
                 ((0x52544c31, 1, 1, 1), (0x52544c31, 1, 0, 0), 2),
                 ((0x52544c31, 1, 1, 0), (0x52544c31, 0xffffffff, 0, 0), 2)]
        chip = Chip()
        chip.load_images(self.images)
        for core in range(128):
            config, previous, _ = cases[core % len(cases)]
            chip.write_bank(core, 0x5200, struct.pack('<4I', *config))
            chip.write_bank(core, 0x7000, struct.pack('<4I', *previous))
            for offset in (0x5000, 0x5400):
                chip.write_bank(core, offset, bytes([0xa5]) * 64)
        result = chip.run(100_000)
        self.assertEqual(result['reason'], 'complete')
        for core in range(128):
            _, previous, error = cases[core % len(cases)]
            self.assertEqual(result['statuses'][core], 0x80000000 | error)
            for offset in (0x5000, 0x5400):
                self.assertEqual(chip.read_bank(core, offset, 64), bytes([0xa5]) * 64)
            self.assertEqual(chip.read_bank(core, 0x7000, 16), struct.pack('<4I', *previous))


if __name__ == '__main__':
    unittest.main()
