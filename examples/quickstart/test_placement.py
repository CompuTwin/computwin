"""Exercise the scheduling policy without running a scheduler or building a graph."""

import unittest
from itertools import product

from gpu import place


class RackPlacement(unittest.TestCase):
    def setUp(self):
        self.inventory = {"03": 72, "04": 72, "05": 72}

    def test_all_availability_pairs(self):
        for left, right in product(range(73), repeat=2):
            free = {"03": left, "05": right}
            with self.subTest(free=free):
                if left // 8 + right // 8 < 8:
                    with self.assertRaisesRegex(ValueError, "No plan issued"):
                        place(free, "04", self.inventory)
                    continue
                plan = place(free, "04", self.inventory)
                self.assertEqual(len(plan), 8)
                ranks = []
                used = {"03": 0, "05": 0}
                for group in plan:
                    self.assertIn(group["rack"], free)
                    self.assertEqual(len(group["ranks"]), 8)
                    self.assertEqual(
                        {rank // 8 for rank in group["ranks"]}, {group["group"] - 1}
                    )
                    ranks.extend(group["ranks"])
                    used[group["rack"]] += 8
                self.assertEqual(sorted(ranks), list(range(64)))
                for rack, count in used.items():
                    self.assertLessEqual(count, free[rack])

    def test_rejects_invalid_inputs_even_if_another_rack_is_enough(self):
        for extra in (
            {"04": 1},
            {"99": 72},
            {"05": -1},
            {"05": 73},
            {"05": True},
            {"05": 1.5},
        ):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                place({"03": 72, **extra}, "04", self.inventory)


if __name__ == "__main__":
    unittest.main()
