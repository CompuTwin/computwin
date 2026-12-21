//! Real authoring and source-free admission for named rack-elevation onboarding with explicit GPU ownership.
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
fn rack_elevation_cli_preserves_gpu_ownership_and_exact_saved_model_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, counts) in [("onboarding-rack-elevation", (32, 20, 20, 256, 896))] {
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
        fs::copy(
            root.join("libraries/devices/onboarding_elevation.v"),
            source.join("lib/onboarding_elevation.v"),
        )
        .unwrap();
        fs::copy(
            root.join("specifications/configured/onboarding-elevation.json"),
            source.join("elevation.json"),
        )
        .unwrap();
        manifest["specifications"] = json!(["specs.json", "panels.json", "elevation.json"]);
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
        assert_eq!(panels.len(), 16);
        assert_eq!(f["connectors"].as_array().unwrap().len(), 1024);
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
                if panel["rack_id"].as_str().unwrap().contains("/racks[") {
                    37
                } else {
                    42
                }
            );
        }
        // Independent source-derived bottom-up U, checked again in the saved JSON.
        let placements = f["device_rack_placements"].as_object().unwrap();
        assert_eq!(
            placements.len(),
            f["computes"].as_array().unwrap().len()
                + f["switches"].as_array().unwrap().len()
                + panels.len()
        );
        for computer in f["computes"].as_array().unwrap() {
            let path = computer["path"].as_str().unwrap();
            let (rack, suffix) = path.rsplit_once("/nodes[").unwrap();
            let index: u32 = suffix.split(']').next().unwrap().parse().unwrap();
            assert_eq!(
                placements[path],
                json!({"rack_path":rack,"start_u":42-index,"height_u":1})
            );
            assert!(computer["position_3d"].is_null());
        }
        for switch in f["switches"].as_array().unwrap() {
            let path = switch["path"].as_str().unwrap();
            let rack = path.rsplit_once('/').unwrap().0;
            let start = match switch["tier"].as_str().unwrap() {
                "nvlink" => 38,
                "leaf" => 41,
                "spine" | "core" => 42,
                other => panic!("unexpected authored tier {other}"),
            };
            assert_eq!(
                placements[path],
                json!({"rack_path":rack,"start_u":start,"height_u":1})
            );
            assert!(switch["position_3d"].is_null());
        }
        for panel in panels {
            let path = panel["id"].as_str().unwrap();
            let compute = panel["rack_id"].as_str().unwrap().contains("/row/racks[");
            assert_eq!(
                placements[path],
                json!({"rack_path":panel["rack_id"],
                "start_u":if compute { 37 } else {42},
                "height_u":if compute { 1 } else {1}})
            );
        }
        let internal = &f["internal_topology"];
        assert_eq!(internal["logical_links"].as_array().unwrap().len(), 256);
        assert_eq!(internal["device_forwarding"].as_array().unwrap().len(), 8);
        for link in internal["logical_links"].as_array().unwrap() {
            assert_eq!(link["physical_realization"], "unknown");
            assert_eq!(link["physical_intent"]["cable_length_mm"], 1000);
            assert!(link["mode"]["rate_bps"].is_null() && link["mode"]["lanes"].is_null());
        }
        let instances = internal["instances"].as_array().unwrap();
        assert_eq!(instances.len(), 32);
        for instance in instances {
            assert_eq!(
                instance["topology"]["components"].as_array().unwrap().len(),
                8
            );
            assert!(instance["topology"]["components"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["kind"] == "gpu_package" && c["capacity_bytes"].is_null()));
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
