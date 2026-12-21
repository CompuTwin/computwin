"""Use the authored site-to-die case variants and diagnostic expectations verbatim."""
import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_reference import DESIGNS, compile_design


def stage(root, directory, suite, case):
    target = directory / root.name
    shutil.copytree(root, target, ignore=shutil.ignore_patterns("fursoy-cpu"))
    if root.name == "site-to-die-fursoy":
        shutil.copytree(DESIGNS / "site-to-die", directory / "site-to-die")
    manifest = target / case.get("design", suite["design"])
    variant = case.get("variant", case)
    for edit in variant.get("edits", []):
        path = target / edit["file"]
        text = path.read_text()
        if text.count(edit["find"]) != 1:
            raise AssertionError(f"{case['id']}: ambiguous edit in {path}")
        path.write_text(text.replace(edit["find"], edit["replace"], 1))
    if variant.get("drop_manifest_fields") or variant.get("first_spec"):
        data = json.loads(manifest.read_text())
        for field in variant.get("drop_manifest_fields", []):
            del data[field]
        if first := variant.get("first_spec"):
            data["specifications"].remove(first)
            data["specifications"].insert(0, first)
        manifest.write_text(json.dumps(data))
    return manifest


class AuthoredCases(unittest.TestCase):
    def test_authored_case_commands(self):
        cli = Path(__file__).resolve().parents[1] / "computwin"
        for name in ("site-to-die", "site-to-die-fursoy"):
            root = DESIGNS / name
            suite = json.loads((root / "cases.json").read_text())
            for case in suite["cases"]:
                expected = case.get("target", case)["expect"]
                with self.subTest(case=case["id"]), tempfile.TemporaryDirectory() as tmp:
                    manifest = stage(root, Path(tmp), suite, case)
                    paths = {"dir": manifest.parent, "graph": Path(tmp) / "design.graph",
                             "design": manifest}
                    for index, command in enumerate(case["commands"]):
                        result = subprocess.run([cli, *(arg.format(**paths) for arg in command)],
                                                text=True, capture_output=True)
                        diagnostic = result.stdout + result.stderr
                        checks = [item for item in (expected, case.get("today", {}))
                                  if item.get("step") == index]
                        if not checks:
                            self.assertEqual(result.returncode, 0, diagnostic)
                        for check in checks:
                            self.assertEqual(result.returncode, check["exit"], diagnostic)
                            for token in check["contains"]:
                                self.assertIn(token, diagnostic)

    def test_routed_board_and_original_missing_copper_case(self):
        root = DESIGNS / "site-to-die"
        suite = json.loads((root / "cases.json").read_text())
        case = next(c for c in suite["cases"] if c["commands"][-1][:2] == ["route", "check"])
        cli = Path(__file__).resolve().parents[1] / "computwin"
        for intact in (True, False):
            with self.subTest(intact=intact), tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                source = root / suite["design"] if intact else stage(root, directory, suite, case)
                graph = directory / "design.graph"
                compile_design(source, graph)
                job = directory / "route-job.json"
                board = source.parent / "board/st-board.dsn"
                subprocess.run([cli, "route", "job", board, "-o", job], check=True, capture_output=True)
                result = subprocess.run([cli, "route", "check", job, board, "--design", graph],
                                        text=True, capture_output=True)
                self.assertEqual(result.returncode, 0 if intact else case["target"]["expect"]["exit"],
                                 result.stderr)
                if not intact:
                    for token in case["target"]["expect"]["contains"]:
                        self.assertIn(token, result.stdout + result.stderr)
