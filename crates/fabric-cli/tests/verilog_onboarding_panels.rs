//! Real authoring and source-free admission for structured-cabling onboarding with passive panels.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn ok(o: Output) -> Vec<u8> {
    assert!(
        o.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    o.stdout
}
#[test]
fn structured_cabling_cli_preserves_panel_facts_and_exact_saved_model_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, counts) in [("onboarding-structured-cabling", (16, 12, 16, 128, 448))] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{name}"));
        for file in ["design.v", "constraints.tcl"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        fs::copy(
            root.join("libraries/devices/onboarding.v"),
            source.join("lib/onboarding.v"),
        )
        .unwrap();
        fs::copy(
            root.join("specifications/configured/onboarding.json"),
            source.join("specs.json"),
        )
        .unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        fs::copy(
            root.join("libraries/devices/onboarding_panels.v"),
            source.join("lib/onboarding_panels.v"),
        )
        .unwrap();
        fs::copy(
            root.join("specifications/configured/onboarding-panels.json"),
            source.join("panels.json"),
        )
        .unwrap();
        manifest["specifications"] = json!(["specs.json", "panels.json"]);
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let validated: Value = serde_json::from_slice(&ok(cli()
            .arg("validate")
            .arg(source.join("design.v"))
            .args(["--format", "json"])
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
        let graph = dir.path().join("onboarding.graph");
        ok(cli()
            .arg("build")
            .arg(source.join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap());
        let (fabric, expected) = crate::common::inspect_sealed_fixture(&graph);
        let (anchored_seal, _) = crate::common::verified_model(&graph);
        crate::common::assert_source_anchor_rebuilds(&source.join("design.v"), &anchored_seal);
        let f = &fabric;
        assert!(!f["panels"].as_array().unwrap().is_empty());
        assert!(!f["connectors"].as_array().unwrap().is_empty());
        assert!(!f["device_rack_placements"].as_object().unwrap().is_empty());
        assert_eq!(
            (
                f["computes"].as_array().unwrap().len(),
                f["switches"].as_array().unwrap().len(),
                f["racks"].as_array().unwrap().len(),
                f["connections"].as_array().unwrap().len(),
                f["transceivers"].as_array().unwrap().len()
            ),
            counts
        );
        assert!(f["transceivers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["part"].is_null() && t["catalog_ref"].is_string()));
        let panels = f["panels"].as_array().unwrap();
        assert_eq!(panels.len(), 12);
        assert_eq!(f["connectors"].as_array().unwrap().len(), 512);
        for panel in panels {
            assert_eq!(
                panel["row_layout"],
                json!({"positions_per_row":24,"row_height_u":1})
            );
            assert!(
                panel["geometry"].is_null()
                    && panel["position_3d"].is_null()
                    && panel["part"].is_null()
            );
            assert_eq!(
                f["device_rack_placements"][panel["id"].as_str().unwrap()]["start_u"],
                42
            );
        }
        assert!(!f["source_origins"].is_null());
        fs::remove_dir_all(source).unwrap();
        let inspected: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("inspect")
            .arg(&graph)
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(inspected, expected);
        let validated: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("validate")
            .arg(&graph)
            .args(["--format", "json"])
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
    }
}
