import unittest

from datacenter_scale import compare_gaps


def measurements(tiny, large):
    return [
        {"design": name, "trial": trial, **{
            mode: {"seconds": seconds} for mode in ("build", "validate_source", "validate_saved")
        }}
        for trial, (small, big) in enumerate(zip(tiny, large), 1)
        for name, seconds in (("tiny", small), ("2gw", big))
    ]


class ScaleQualification(unittest.TestCase):
    def test_compare_medians_and_reject_a_saved_validation_regression(self):
        before = measurements([1, 1, 1], [5, 5, 100])
        candidate = measurements([1, 1, 1], [4, 5, 10])
        self.assertEqual(compare_gaps(before, candidate)["build"], 4)
        candidate[3]["validate_saved"]["seconds"] = 6
        with self.assertRaisesRegex(ValueError, "validate_saved"):
            compare_gaps(before, candidate)

    def test_require_paired_repeated_measurements(self):
        baseline = measurements([1, 2, 3], [6, 7, 8])
        for invalid in (baseline[:-1], baseline[:-2], baseline + [baseline[-1]]):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                compare_gaps(baseline, invalid)
