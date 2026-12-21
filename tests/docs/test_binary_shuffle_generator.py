"""Offline ordinary cable authoring: explicit/code bytes and immutable revision."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
GENERATOR = ROOT / "scripts/generate_binary_shuffle_part.py"
PROJECT = Path("examples/designs/binary-cable-shuffle")
SPEC = Path("specifications/configured/binary-shuffle-part.json")


class BinaryShuffleGeneratorTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        (self.root / PROJECT).mkdir(parents=True)
        for name in ["mapping.json", "mapping.py"]:
            (self.root / PROJECT / name).write_bytes((ROOT / PROJECT / name).read_bytes())

    def run_generator(self, *args, success=True):
        result = subprocess.run(["python3", str(GENERATOR), "--root", str(self.root), *args],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)
        return result

    def test_mapping_v1_is_read_and_another_version_is_rejected(self):
        self.run_generator()
        path = self.root / PROJECT / "mapping.json"
        data = json.loads(path.read_text())
        data["format"] = "computwin.configured-binary-shuffle-input.v2"
        path.write_text(json.dumps(data))
        result = self.run_generator(success=False)
        self.assertIn("unsupported binary shuffle input format: found "
                      "computwin.configured-binary-shuffle-input.v2, accepted "
                      "computwin.configured-binary-shuffle-input.v1", result.stderr)

    def test_explicit_and_code_have_exact_identical_strands_and_repeated_bytes(self):
        self.run_generator()
        explicit = (self.root / SPEC).read_bytes()
        self.run_generator("--code")
        self.assertEqual(explicit, (self.root / SPEC).read_bytes())
        before = {p.relative_to(self.root): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        self.run_generator("--code")
        self.run_generator("--code", "--check")
        self.assertEqual(before, {p.relative_to(self.root): p.read_bytes() for p in self.root.rglob("*") if p.is_file()})
        cable = json.loads(explicit)["components"][0]["cable"]
        self.assertNotIn("assembly", cable)
        self.assertEqual([(s["a"]["position"], s["b"]["position"]) for s in cable["position_map"]["strands"]],
                         [(0, 1), (1, 2), (2, 0), (3, 3), (4, 5), (5, 6), (6, 4), (7, 7)])

    def test_stale_code_input_and_output_fail_check(self):
        for path in [PROJECT / "mapping.py", PROJECT / "mapping.json", SPEC]:
            with self.subTest(path=path):
                self.run_generator("--code")
                original = (self.root / path).read_bytes()
                (self.root / path).write_bytes(original + b"\n")
                self.run_generator("--code", "--check", success=False)
                (self.root / path).write_bytes(original)

    def test_invalid_map_and_same_revision_change_reject(self):
        self.run_generator()
        path = self.root / PROJECT / "mapping.json"
        data = json.loads(path.read_text())
        data["mapping"] = [0, 0, 2, 3]
        path.write_text(json.dumps(data))
        self.run_generator(success=False)
        data["mapping"] = [2, 0, 1, 3]
        path.write_text(json.dumps(data))
        self.run_generator(success=False)
        data["revision"] = "2"
        path.write_text(json.dumps(data))
        self.run_generator()

    def test_committed_code_outputs_are_current(self):
        result = subprocess.run(["python3", str(GENERATOR), "--code", "--check"], cwd=ROOT,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
