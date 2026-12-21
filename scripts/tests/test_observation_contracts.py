"""Contract-gate regressions operate only on disposable bundle copies."""
import contextlib
import io
import json
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_observation_contracts as contracts


class ObservationContractGateTests(unittest.TestCase):
    source_bundle = contracts.BUNDLE

    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.bundle = Path(scratch.name) / self.source_bundle.name
        self.upstream = Path(scratch.name) / "upstream"
        shutil.copytree(self.source_bundle, self.bundle)
        shutil.copytree(contracts.UPSTREAM, self.upstream)
        self.original = (self.bundle / "bundle.manifest.json").read_bytes()

    def edit(self, name, change):
        path = self.bundle / name
        value = json.loads(path.read_text())
        change(value)
        path.write_text(json.dumps(value, indent=2) + "\n")

    def rejected(self, expected, update=True):
        with self.assertRaisesRegex(Exception, expected), contextlib.redirect_stdout(io.StringIO()):
            contracts.check_bundle(self.bundle, self.upstream, update_manifest=update)
        self.assertEqual((self.bundle / "bundle.manifest.json").read_bytes(), self.original)

    def test_bad_sample_cannot_be_accepted_by_updating_hashes(self):
        def change(cases):
            case = next(item for item in cases if item["id"] == "matched-capture")
            case["value"]["payload"]["ranges"][0]["offset"] = "1"
        self.edit("fixtures/cases.json", change)
        self.rejected("unexpected verdict: matched-capture")

    def test_negative_case_detects_widened_schema(self):
        self.edit("envelope.schema.json", lambda schema: schema.update(additionalProperties=True))
        self.rejected("unexpected verdict: unrecognized-property")

    def test_external_reference_is_not_retrieved(self):
        self.edit("common.schema.json", lambda schema: schema["$defs"].update(External={"$ref": "https://not-a-contract.invalid/schema.json"}))
        self.rejected("https://not-a-contract.invalid/schema.json")

    def test_upstream_drift_cannot_be_repinned(self):
        path = self.upstream / "common.schema.json"
        path.write_text(path.read_text() + "\n")
        self.rejected("CompuTwin file inventory/hash drift")

    def test_bundle_drift_is_detected(self):
        path = self.bundle / "semantics.md"
        path.write_text(path.read_text() + "\nUnreviewed change.\n")
        self.rejected("observation bundle drift", update=False)

    def test_failure_layer_is_part_of_the_contract(self):
        def change(cases):
            case = next(item for item in cases if item["id"] == "padding-capture")
            del case["value"]["payload"]["ranges"][0]["offset"]
        self.edit("fixtures/cases.json", change)
        self.rejected("wrong failure layer: padding-capture")


if __name__ == "__main__":
    unittest.main()
