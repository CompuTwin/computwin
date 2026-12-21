"""Regression checks for the contract gate, using disposable bundle copies."""

import contextlib
import io
import json
from pathlib import Path
import runpy
import shutil
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_memdev_contracts as contracts


class ContractGateTests(unittest.TestCase):
    source_bundle = contracts.BUNDLE

    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.bundle = Path(self.scratch.name) / self.source_bundle.name
        self.upstream = Path(self.scratch.name) / "upstream"
        shutil.copytree(self.source_bundle, self.bundle)
        shutil.copytree(contracts.UPSTREAM, self.upstream)
        self.original_manifest = (self.bundle / "bundle.manifest.json").read_bytes()

    def edit(self, name, change):
        path = self.bundle / name
        value = json.loads(path.read_text())
        change(value)
        path.write_text(json.dumps(value, indent=2) + "\n")

    def rejected(self, text, update=True):
        with self.assertRaisesRegex(Exception, text), contextlib.redirect_stdout(io.StringIO()):
            contracts.check(self.bundle, self.upstream, update_manifest=update)
        self.assertEqual((self.bundle / "bundle.manifest.json").read_bytes(), self.original_manifest)

    def test_semantic_failure_cannot_be_hidden_by_new_hashes(self):
        def change(cases):
            valid = next(case for case in cases if case["id"] == "intent-symbol-override")
            valid["value"]["effective"]["access"] = "sequential"

        self.edit("fixtures/cases.json", change)
        self.rejected("unexpected verdict: intent-symbol-override")

    def test_independent_negative_detects_permissive_schema(self):
        self.edit("manifest.schema.json", lambda schema: schema.update(additionalProperties=True))
        self.rejected("unexpected verdict: manifest-unknown-input")

    def test_unused_external_reference_is_not_fetched(self):
        self.edit("common.schema.json", lambda schema: schema["$defs"].update(
            External={"$ref": "https://not-a-contract.invalid/remote.schema.json"}))
        self.rejected("https://not-a-contract.invalid/remote.schema.json")

    def test_changed_upstream_is_not_re_pinned_implicitly(self):
        path = self.upstream / "common.schema.json"
        path.write_text(path.read_text() + "\n")
        self.rejected("CompuTwin file inventory/hash drift")

    def test_read_only_check_detects_non_schema_drift(self):
        path = self.bundle / "semantics.md"
        path.write_text(path.read_text() + "\nUnreviewed change.\n")
        self.rejected("application bundle drift", update=False)

    def test_fixture_cannot_claim_failure_at_wrong_layer(self):
        def change(cases):
            negative = next(case for case in cases if case["id"] == "intent-wrong-override")
            del negative["value"]["effective"]

        self.edit("fixtures/cases.json", change)
        self.rejected("wrong/missing failure layer: intent-wrong-override")

    def test_application_standalone_schemas_preserve_corpus_verdicts(self):
        from jsonschema import Draft202012Validator
        from referencing import Registry, Resource

        schema_bundle = runpy.run_path(str(self.upstream / "schema_bundle.py"))["SchemaBundle"]
        bundle = schema_bundle([("Rt", self.upstream), ("Memdev", self.bundle)])
        registry = Registry().with_resources((key, Resource.from_contents(value)) for key, value in bundle.schemas.items())
        original = Draft202012Validator({}, registry=registry)
        compiled, checked = {}, 0
        for case in contracts.read(self.bundle / "fixtures/cases.json"):
            try:
                value = contracts.decode(case["json"]) if "json" in case else case["value"]
            except ValueError:
                continue
            uri = contracts.application_identity(self.bundle)[0] + case["schema"]
            if uri not in compiled:
                schema = bundle.standalone(uri)
                Draft202012Validator.check_schema(schema)
                compiled[uri] = Draft202012Validator(schema)
            self.assertEqual(compiled[uri].is_valid(value), original.evolve(schema={"$ref": uri}).is_valid(value), case["id"])
            checked += 1
        self.assertGreaterEqual(checked, 130, "application schema-equivalence coverage shrank")


if __name__ == "__main__":
    unittest.main()
