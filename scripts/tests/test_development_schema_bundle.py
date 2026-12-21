"""Verify schema bundling preserves wire validation and data-valued keywords."""

from contextlib import redirect_stdout
from copy import deepcopy
import io
import json
from pathlib import Path
import runpy
import shutil
import sys
import tempfile
import unittest

from jsonschema import Draft202012Validator
from referencing import Registry, Resource

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import check_development_contracts
from check_development_contracts import decode, read

BUNDLE = ROOT / "contracts/development/v1"
SchemaBundle = runpy.run_path(str(BUNDLE / "schema_bundle.py"))["SchemaBundle"]


class SchemaBundleTests(unittest.TestCase):
    def test_contract_version_one_is_accepted_and_any_other_is_rejected(self):
        bundle = SchemaBundle([("Rt", BUNDLE)])
        uri = "https://computwin.invalid/contracts/development/v1/capabilities.request.schema.json"
        other = "https://computwin.invalid/contracts/development/v2/capabilities.request.schema.json"
        self.assertIn(uri, bundle.schemas)
        self.assertNotIn(other, bundle.schemas)
        schema = bundle.standalone(uri)
        validator = Draft202012Validator(schema)
        self.assertTrue(validator.is_valid({"contract_version": 1}))
        for found in (0, 2, 7):
            self.assertFalse(validator.is_valid({"contract_version": found}), found)
        with self.assertRaisesRegex(ValueError, "outside the local registry"):
            bundle.standalone(other)
        self.assertEqual(bundle.resolve("common.schema.json#/$defs/Identifier", uri)[0],
                         "https://computwin.invalid/contracts/development/v1/common.schema.json#/$defs/Identifier")

    def test_every_decodable_corpus_value_has_identical_schema_verdict(self):
        bundle = SchemaBundle([("Rt", BUNDLE)])
        registry = Registry().with_resources((key, Resource.from_contents(value)) for key, value in bundle.schemas.items())
        original = Draft202012Validator({}, registry=registry)
        compiled = {}
        checked = 0
        for filename in ("cases.json", "machine-tools.json"):
            for case in read(BUNDLE / "fixtures" / filename):
                try:
                    value = decode(case["json"]) if "json" in case else case["value"]
                except ValueError:
                    continue
                uri = "https://computwin.invalid/contracts/development/v1/" + case["schema"]
                if uri not in compiled:
                    schema = bundle.standalone(uri)
                    Draft202012Validator.check_schema(schema)
                    compiled[uri] = Draft202012Validator(schema)
                self.assertEqual(compiled[uri].is_valid(value), original.evolve(schema={"$ref": uri}).is_valid(value), case["id"])
                checked += 1
        self.assertGreater(checked, 200, "corpus coverage unexpectedly shrank")

    def test_literal_keyword_names_and_values_survive_bundling(self):
        with tempfile.TemporaryDirectory() as directory:
            uri = "https://example.invalid/data.schema.json"
            literal = {"$ref": "https://not-a-schema.invalid/", "$id": "data"}
            schema = {"$schema": "https://json-schema.org/draft/2020-12/schema", "$id": uri,
                      "type": "object", "properties": {"$schema": {"const": "literal"}, "$ref": {"const": literal}},
                      "required": ["$schema", "$ref"], "additionalProperties": False}
            Path(directory, "data.schema.json").write_text(json.dumps(schema))
            bundle = SchemaBundle([("Fixture", directory)])
            output = bundle.standalone(uri)
            self.assertEqual(output["properties"], schema["properties"])
            self.assertTrue(Draft202012Validator(output).is_valid({"$schema": "literal", "$ref": literal}))
            shape, _ = bundle.types()
            self.assertEqual(shape["definitions"]["FixtureData"]["properties"], schema["properties"])

    def test_external_schema_is_rejected_without_fetching(self):
        bundle = SchemaBundle([("Rt", BUNDLE)])
        uri = "https://computwin.invalid/contracts/development/v1/capabilities.request.schema.json"
        bundle.schemas[uri] = deepcopy(bundle.schemas[uri])
        bundle.schemas[uri]["properties"]["external"] = {"$ref": "https://outside.invalid/schema.json"}
        with self.assertRaisesRegex(ValueError, "outside the local registry"):
            bundle.standalone(uri)


GUARDED_SOURCES = (
    "crates/fabric-model/src/schema.rs",
    "crates/fabric-model/src/types.rs",
    "crates/fabric-model/src/internal_topology.rs",
    "crates/fabric-model/src/rack_equipment.rs",
)


def native_vocabularies():
    from check_native_vocabularies import check_native_vocabularies
    return check_native_vocabularies


class ContractV1Tests(unittest.TestCase):
    def test_bundle_passes_the_independent_checker(self):
        output = io.StringIO()
        with redirect_stdout(output):
            check_development_contracts.check(BUNDLE)
        self.assertIn("PASS", output.getvalue())
        cases = {case["id"]: case for name in ("cases.json", "machine-tools.json")
                 for case in read(BUNDLE / "fixtures" / name)}
        expected = {
            "relation-physical-copper": True,
            "relation-fabric-copper": True,
            "relation-physical-retired-copper-dac": False,
            "relation-fabric-retired-copper-nvlink": False,
            "domain-error-internal": True,
            "development-other-version-rejected": False,
        }
        for case_id, valid in expected.items():
            self.assertEqual(cases[case_id]["valid"], valid, case_id)
            if not valid:
                self.assertEqual(cases[case_id]["failure_stage"], "schema", case_id)
        self.assertEqual(cases["development-other-version-rejected"]["value"], {"contract_version": 2})
        self.assertEqual(read(BUNDLE / "tools.json")["contract_version"], 1)

    def test_native_vocabularies_match_the_bundle(self):
        counts = native_vocabularies()(BUNDLE)
        self.assertEqual(set(counts), {"NodeKind", "CableMedium", "ComponentKind",
                                       "RackEquipmentRole", "InternalPhysicalRealization"})
        self.assertEqual(counts["CableMedium"], 2)

    def test_native_vocabulary_guard_rejects_native_growth(self):
        check = native_vocabularies()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for relative in GUARDED_SOURCES:
                (root / relative).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / relative, root / relative)
            check(BUNDLE, source_root=root)
            types = root / "crates/fabric-model/src/types.rs"
            original = types.read_text()
            enum = "pub enum CableMedium {\n    Fiber,\n    Copper,\n"
            self.assertIn(enum, original)
            types.write_text(original.replace(enum, enum + "    Backplane,\n", 1))
            with self.assertRaisesRegex(ValueError, r"CableMedium.*missing=\[.backplane.\]"):
                check(BUNDLE, source_root=root)
            types.write_text(original.replace(enum, "pub enum CableMedium {\n    Fiber,\n    #[serde(rename = \"cu\")]\n    Copper,\n", 1))
            with self.assertRaisesRegex(ValueError, "CableMedium changed serialization"):
                check(BUNDLE, source_root=root)

    def test_a_module_tray_is_the_one_unserved_equipment_role(self):
        check = native_vocabularies()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for relative in GUARDED_SOURCES:
                (root / relative).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / relative, root / relative)
            equipment = root / "crates/fabric-model/src/rack_equipment.rs"
            original = equipment.read_text()
            self.assertIn("    ModuleTray,\n", original)
            self.assertEqual(check(BUNDLE, source_root=root)["RackEquipmentRole"], 2)
            equipment.write_text(original.replace("    ModuleTray,\n", "    ModuleTray,\n    Chiller,\n", 1))
            with self.assertRaisesRegex(ValueError, r"RackEquipmentRole.*missing=\[.chiller.\]"):
                check(BUNDLE, source_root=root)

    def test_internal_error_code_is_accepted(self):
        error = next(case for case in read(BUNDLE / "fixtures/cases.json") if case["id"] == "domain-error-internal")["value"]
        bundle = SchemaBundle([("Rt", BUNDLE)])
        uri = "https://computwin.invalid/contracts/development/v1/resolve.response.schema.json"
        validator = Draft202012Validator(bundle.standalone(uri))
        self.assertTrue(validator.is_valid(error))
        self.assertFalse(validator.is_valid(dict(error, contract_version=2)))

    def test_bundle_matches_its_manifest(self):
        recorded = read(BUNDLE / "bundle.manifest.json")
        self.assertEqual(recorded, check_development_contracts.manifest(BUNDLE))
        self.assertEqual(recorded["contract_version"], 1)
        with tempfile.TemporaryDirectory() as directory:
            copy = Path(directory) / "v1"
            shutil.copytree(BUNDLE, copy)
            readme = copy / "README.md"
            readme.write_bytes(readme.read_bytes() + b" ")
            self.assertNotEqual(recorded, check_development_contracts.manifest(copy))


if __name__ == "__main__":
    unittest.main()
