"""Independent behavioral tests for the explicitly invoked offline part generator."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


REPO = Path(__file__).resolve().parents[1]
GENERATOR = Path("scripts/generate_shuffle_parts.py")
PROJECT = Path("examples/designs/designer-shuffle")
SPEC = Path("specifications/configured/designer-shuffle-parts.json")
STUB = Path("libraries/devices/designer_shuffle_parts.v")
LOCK = PROJECT / "generation.lock.json"


class GeneratorTests(unittest.TestCase):
    def setUp(self):
        self.assertTrue((REPO / GENERATOR).is_file(), "offline generator is not implemented")
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for path in (GENERATOR, PROJECT / "mapping.json", PROJECT / "mapping.py"):
            target = self.root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(REPO / path, target)

    def run_generator(self, *args, ok=True):
        result = subprocess.run(
            [sys.executable, str(self.root / GENERATOR), "--root", str(self.root), *args],
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode == 0, ok, result.stdout + result.stderr)
        return result

    def output_bytes(self):
        return {str(path): (self.root / path).read_bytes() for path in (SPEC, STUB, LOCK)}

    def test_mapping_v1_is_read_and_another_version_is_rejected(self):
        self.run_generator()
        path = self.root / PROJECT / "mapping.json"
        data = json.loads(path.read_text())
        data["format"] = "computwin.configured-shuffle-input.v2"
        path.write_text(json.dumps(data))
        result = self.run_generator(ok=False)
        self.assertIn("unsupported shuffle input format: found computwin.configured-shuffle-input.v2, "
                      "accepted computwin.configured-shuffle-input.v1", result.stderr)

    def test_explicit_and_code_mapping_have_exact_physical_oracle_and_repeat_bytes(self):
        self.run_generator()
        first = self.output_bytes()
        self.run_generator()
        self.assertEqual(first, self.output_bytes())
        self.run_generator("--check")
        specs = json.loads(first[str(SPEC)])["components"]
        panel, harness = specs
        self.assertEqual(panel["panel"]["wiring"], {"type": "shuffle", "mapping": [1, 2, 0]})
        actual = [(s["a"]["position"], s["b"]["terminal"], s["b"]["position"])
                  for s in harness["cable"]["assembly"]["strands"]]
        self.assertEqual(actual, [(0,"b1",0),(1,"b2",0),(2,"b0",0),(3,"b3",0),
                                  (4,"b1",1),(5,"b2",1),(6,"b0",1),(7,"b3",1)])
        self.assertEqual([b["downstream"] for b in harness["breakouts"]],
                         [["b1"], ["b2"], ["b0"], ["b3"]])
        self.run_generator("--code", str(PROJECT / "mapping.py"))
        self.assertEqual(first[str(SPEC)], (self.root / SPEC).read_bytes())
        self.assertEqual(first[str(STUB)], (self.root / STUB).read_bytes())
        coded = self.output_bytes()
        self.run_generator("--code", str(PROJECT / "mapping.py"))
        self.assertEqual(coded, self.output_bytes())
        self.run_generator("--code", str(PROJECT / "mapping.py"), "--check")

    def test_check_rejects_each_stale_dependency_and_missing_output(self):
        self.run_generator("--code", str(PROJECT / "mapping.py"))
        for path in (GENERATOR, PROJECT / "mapping.json", PROJECT / "mapping.py", SPEC, STUB, LOCK):
            with self.subTest(path=path):
                target = self.root / path
                original = target.read_bytes()
                target.write_bytes(original + b"\n")
                self.run_generator("--code", str(PROJECT / "mapping.py"), "--check", ok=False)
                target.write_bytes(original)
        (self.root / STUB).unlink()
        self.run_generator("--code", str(PROJECT / "mapping.py"), "--check", ok=False)

    def test_invalid_permutations_fail_without_writing_outputs(self):
        path = self.root / PROJECT / "mapping.json"
        original = json.loads(path.read_text())
        for kind, invalid in [("panel", []), ("panel", [0,0,2]), ("panel", [0,1]),
                              ("panel", [0,1,3]), ("panel", [0,1,True]),
                              ("harness", [0,1,1,3]), ("harness", [0,1,2,4])]:
            with self.subTest(kind=kind, invalid=invalid):
                value = json.loads(json.dumps(original))
                value[kind]["mapping"] = invalid
                path.write_text(json.dumps(value))
                result = self.run_generator(ok=False)
                size = 3 if kind == "panel" else 4
                self.assertIn(f"{kind} input: expected a complete {size}-position permutation",
                              result.stderr)
                self.assertFalse((self.root / SPEC).exists())

    def test_changed_fixed_map_requires_new_revision(self):
        self.run_generator()
        path = self.root / PROJECT / "mapping.json"
        value = json.loads(path.read_text())
        value["panel"]["mapping"] = [2,0,1]
        path.write_text(json.dumps(value))
        before = self.output_bytes()
        self.run_generator(ok=False)
        self.assertEqual(before, self.output_bytes())
        value["panel"]["revision"] = "2"
        path.write_text(json.dumps(value))
        self.run_generator()
        self.run_generator("--check")

    def test_code_cannot_emit_invalid_or_nondeterministic_maps(self):
        path = self.root / PROJECT / "mapping.py"
        for source in ("def mappings(): return {'panel':[0,0,2], 'harness':[0,1,2,3]}\n",
                       "count=0\ndef mappings():\n global count\n count+=1\n return {'panel':[1,2,0] if count==1 else [2,0,1], 'harness':[0,1,2,3]}\n"):
            path.write_text(source)
            self.run_generator("--code", str(PROJECT / "mapping.py"), ok=False)
            self.assertFalse((self.root / SPEC).exists())


if __name__ == "__main__":
    unittest.main()
