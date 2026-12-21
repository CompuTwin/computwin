#!/usr/bin/env python3
"""Negative controls for supplementary HDL requirement traceability."""
import contextlib
import io
import json
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch
import check_structural_hdl as checker


class StructuralHdlTraceabilityTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        catalog = json.loads(checker.CATALOG.read_text())
        paths = {
            "formal/tla/StructuralHDL.tla", "formal/tla/StructuralHDL.cfg",
            "formal/tla/StructuralHDL.requirements.json", "deploy/diag/run-tla-specs.sh",
        }
        paths.update(item["path"] for requirement in catalog["requirements"]
                     for item in requirement["rust_regressions"])
        for relative in paths:
            target = self.root / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(checker.ROOT / relative, target)
        self.here = self.root / "formal/tla"
        self.catalog = self.here / "StructuralHDL.requirements.json"
        active = patch.multiple(checker, ROOT=self.root, HERE=self.here, CATALOG=self.catalog)
        active.start()
        self.addCleanup(active.stop)

    def audit(self):
        with contextlib.redirect_stdout(io.StringIO()):
            checker.audit()

    def change_catalog(self, change):
        value = json.loads(self.catalog.read_text())
        change(value)
        self.catalog.write_text(json.dumps(value))

    def test_current_catalog_is_bound_to_real_config_and_rust_tests(self):
        self.audit()

    def test_missing_configured_obligation_is_rejected(self):
        path = self.here / "StructuralHDL.cfg"
        path.write_text(path.read_text().replace("    AcceptedSourcesExact\n", ""))
        with self.assertRaisesRegex(SystemExit, "not configured"):
            self.audit()

    def test_missing_rust_regression_is_rejected(self):
        self.change_catalog(lambda value: value["requirements"][0]["rust_regressions"][0].update(test="nonexistent_regression"))
        with self.assertRaisesRegex(SystemExit, "mapped Rust regression is absent"):
            self.audit()

    def test_duplicate_requirement_is_rejected(self):
        self.change_catalog(lambda value: value["requirements"].append(value["requirements"][0]))
        with self.assertRaisesRegex(SystemExit, "inventory"):
            self.audit()

    def test_checked_refinement_claim_is_rejected(self):
        self.change_catalog(lambda value: value.update(checked_refinement_authority=True))
        with self.assertRaisesRegex(SystemExit, "cannot grant checked"):
            self.audit()

    def test_complete_implementation_claim_is_rejected(self):
        self.change_catalog(lambda value: value.update(implementation_coverage="complete"))
        with self.assertRaisesRegex(SystemExit, "partial implementation"):
            self.audit()

    def test_removing_mutation_gate_is_rejected(self):
        path = self.root / "deploy/diag/run-tla-specs.sh"
        path.write_text(path.read_text().replace('python3 "$TLA_DIR/check_structural_hdl.py"\n', ""))
        with self.assertRaisesRegex(SystemExit, "not both registered"):
            self.audit()


if __name__ == "__main__":
    unittest.main()
