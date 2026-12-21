//! Source-free native admission of the complete ignored top-tier-ratio example.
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
fn top_tier_model_retains_source_facts_without_authoring_inputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in ["top-tier-oversub"] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{name}"));
        for file in ["design.v", "constraints.tcl", "specifications.json"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        for (from, to) in [
            ("libraries/devices/procurement_failure.v", "lib/devices.v"),
            (
                "libraries/devices/edge_enterprise.v",
                "lib/shared_devices.v",
            ),
            ("libraries/devices/top_tier_oversub.v", "lib/top_tier.v"),
            ("libraries/topologies/edge_enterprise.v", "lib/topologies.v"),
        ] {
            fs::copy(root.join(from), source.join(to)).unwrap();
        }
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        manifest["specifications"] = json!(["specifications.json"]);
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
        let (f, expected) = crate::common::inspect_sealed_fixture(&graph);
        assert_eq!(
            (
                f["computes"].as_array().unwrap().len(),
                f["switches"].as_array().unwrap().len(),
                f["racks"].as_array().unwrap().len(),
                f["connections"].as_array().unwrap().len(),
                f["transceivers"].as_array().unwrap().len()
            ),
            (16, 6, 10, 32, 208)
        );
        assert!(f["transceivers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["part"].is_null() && t["catalog_ref"].is_string()));
        let panels = f["panels"].as_array().unwrap();
        assert_eq!(panels.len(), 8);
        assert_eq!(f["connectors"].as_array().unwrap().len(), 128);
        for panel in panels {
            assert_eq!(panel["positions"], 4);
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
                if panel["id"].as_str().unwrap().contains("/racks[") {
                    1
                } else {
                    42
                }
            );
        }
        for computer in f["computes"].as_array().unwrap() {
            assert_eq!(computer["num_nics"], 1);
            assert_eq!(computer["height_u"], 1);
            assert_eq!(computer["ports"][0]["direction"], "Up");
        }
        for optic in f["transceivers"].as_array().unwrap() {
            assert_eq!(optic["catalog_ref"], "qsfp_dd_100g_mpo12");
            assert_eq!(optic["form_factor"], "QSFP-DD");
            assert_eq!(optic["capacity_bps"], 100_000_000_000u64);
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
