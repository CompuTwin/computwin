"""Negative oracle controls proving verify_physical_invariants rejects corrupted snapshots."""
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile
import unittest

from corpus import ROOT, verify_physical_invariants

CLI = ROOT / "physical/computwin"


class PhysicalInvariantOracleControls(unittest.TestCase):
    def build_snapshot(self, relative="examples/designs/site-to-die"):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        archive = Path(tmp.name) / "design.graph"
        subprocess.run([CLI, "build", ROOT / relative / "design.json", "-o", archive], check=True,
                       capture_output=True)
        model = archive / "model.sqlite"
        verify_physical_invariants(model)
        return model

    def assert_mutation_rejected(self, model: Path, sql: str, pattern: str):
        broken = model.parent.parent / "broken.sqlite"
        shutil.copyfile(model, broken)
        with sqlite3.connect(broken) as db:
            db.execute(sql)
        with self.assertRaisesRegex(AssertionError, pattern):
            verify_physical_invariants(broken)

    def test_rejects_broken_schema_seal_and_root_laws(self):
        model = self.build_snapshot()
        with sqlite3.connect(model) as db:
            db.execute("update compiler set version=version")
        # Tampering with bytes without updating trust/model.sqlite.json breaks the seal check.
        # Force a real page mutation without resealing:
        tampered = model.parent.parent / "tampered.graph"
        shutil.copytree(model.parent, tampered)
        with sqlite3.connect(tampered / "model.sqlite") as db:
            db.execute("update compiler set version='0.0.0-tampered'")
        with self.assertRaisesRegex(AssertionError, "seal sha256"):
            verify_physical_invariants(tampered / "model.sqlite")

        self.assert_mutation_rejected(model, "delete from compiler", "compiler")
        self.assert_mutation_rejected(
            model, "update physical_term set placements='2' where definition='design'", "root"
        )
        self.assert_mutation_rejected(
            model, "update physical_term set base=999999 where base is not null", "missing base"
        )

    def test_rejects_broken_multiplicity_and_context_weight_conservation(self):
        model = self.build_snapshot()
        self.assert_mutation_rejected(
            model,
            "update physical_term set placements='5' where definition='st_board'",
            "placement conservation violated",
        )
        self.assert_mutation_rejected(
            model,
            "update placement_context set weight='9' where term=17 and ordinal=1",
            "placement_context weights sum",
        )
        self.assert_mutation_rejected(
            model,
            "update placement_context set weight='0' where term=17 and ordinal=0",
            "positive integer",
        )

    def test_rejects_broken_wire_and_context_edge_bounds(self):
        model = self.build_snapshot()
        self.assert_mutation_rejected(
            model,
            "update wire_binding set past=least",
            "wire_binding bounds",
        )
        self.assert_mutation_rejected(
            model,
            "update wire_shape set width=0",
            "wire_shape",
        )
        self.assert_mutation_rejected(
            model,
            "update context_edge set until=first",
            "context_edge bounds",
        )

    def test_rejects_empty_validation_and_gapped_authored_clauses(self):
        model = self.build_snapshot()
        self.assert_mutation_rejected(
            model,
            "delete from validation",
            "validation table must be non-empty",
        )
        self.assert_mutation_rejected(
            model,
            "delete from authored_clause where rowid=1",
            "non-contiguous authored_clause ordinal",
        )
