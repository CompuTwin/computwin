#!/usr/bin/env python3
"""Deterministic ownership/driver boundary regression for portable design data."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]

class DesignBoundary(unittest.TestCase):
    def test_one_tool_free_authoritative_design_crate(self):
        manifest = ROOT / "crates/fabric-design/Cargo.toml"
        self.assertTrue(manifest.is_file(), "portable design data currently lives in the subprocess/filesystem frontend")
        self.assertIn('"crates/fabric-design"', (ROOT / "Cargo.toml").read_text())
        sources = list((ROOT / "crates/fabric-design/src").rglob("*.rs"))
        self.assertTrue(sources)
        text = "\n".join(p.read_text() for p in sources)
        for driver in [r"std::fs", r"std::process", r"Command::new", r"canonicalize\(", r"read_to_string\("]:
            self.assertIsNone(re.search(driver, text), driver)
        for name in ["HierarchyPath", "ParameterValue", "InputDigest", "ElaboratedDesign", "Instance", "Module", "ComponentSpecification", "SpecificationRegistry", "BoundSpecification", "ConstraintObligation", "ConstraintSet", "ConstraintProperty", "NetworkDomain", "ConstraintFailure"]:
            self.assertEqual(len(re.findall(r"pub (?:struct|enum) " + name + r"\b", text)), 1, name)
        for module in ["identity", "project", "elaborate", "specification", "constraints", "constraint_domains", "constraint_diagnostics"]:
            producer = (ROOT / f"crates/fabric-verilog/src/{module}.rs").read_text()
            self.assertIn("pub use fabric_design::", producer, module)
            for name in ["HierarchyPath", "ParameterValue", "InputDigest", "ElaboratedDesign", "Instance", "Module", "ComponentSpecification", "SpecificationRegistry", "BoundSpecification", "ConstraintObligation", "ConstraintSet", "ConstraintProperty", "NetworkDomain", "ConstraintFailure"]:
                self.assertIsNone(re.search(r"pub (?:struct|enum) " + name + r"\b", producer), (module, name))
        producer_manifest=(ROOT / "crates/fabric-verilog/Cargo.toml").read_text()
        self.assertIn('path = "../fabric-design"', producer_manifest)

    def test_selected_cable_claim_has_one_portable_definition(self):
        portable = (ROOT / "crates/fabric-design/src/constraints.rs").read_text()
        engine = (ROOT / "crates/fabric-engine/src/verilog_constraints.rs").read_text()
        self.assertEqual(portable.count("pub struct ConfiguredCable {"), 1)
        self.assertNotIn("pub struct ConfiguredCable {", engine)
        self.assertIn("pub use fabric_verilog::constraints::ConfiguredCable;", engine)
        for field in ["pub mode: String", "pub rate_bps: Option<u64>", "pub length_nm: Option<u64>"]:
            self.assertIn(field, portable)

if __name__ == "__main__":
    unittest.main()
