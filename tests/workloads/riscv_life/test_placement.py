from pathlib import Path
import sys
from types import SimpleNamespace as NS
import unittest
sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life'))


def inventory(count):
    return NS(chips=tuple(NS(owner=f'owner{i}', component=f'opaque{i}',
                            cores=tuple(NS(hart=h, x=h % 16, y=h // 16,
                                           component=f'core{h}', capacity_bytes=32768)
                                        for h in range(128))) for i in range(count)))


class PlacementTests(unittest.TestCase):
    def test_uneven_partition_uses_every_core_and_cell_once(self):
        from placement import plan
        for chips, width, height in [(16, 193, 97), (1, 17, 9), (2, 67, 19)]:
            with self.subTest(chips=chips):
                tiles = plan(inventory(chips), width, height)
                self.assertEqual(len(tiles), chips * 128)
                cells = set()
                for tile in tiles:
                    self.assertTrue(1 <= tile.width <= 8)
                    self.assertTrue(1 <= tile.height <= 8)
                    for y in range(tile.y, tile.y + tile.height):
                        for x in range(tile.x, tile.x + tile.width):
                            self.assertNotIn((x, y), cells)
                            cells.add((x, y))
                self.assertEqual(cells, {(x, y) for y in range(height) for x in range(width)})
                self.assertEqual(tiles, plan(inventory(chips), width, height))

    def test_rejects_capacity_and_empty_tiles(self):
        from placement import plan
        for width, height in [(1, 1), (10000, 10000), (0, 8), (True, 8)]:
            with self.assertRaises(ValueError):
                plan(inventory(1), width, height)
        model = inventory(1)
        model.chips[0].cores[0].capacity_bytes = 16384
        with self.assertRaises(ValueError):
            plan(model, 32, 16)


if __name__ == '__main__':
    unittest.main()
