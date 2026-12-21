//! Real authoring and source-free admission for generic AI-cluster onboarding with explicit GPU ownership.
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
fn clos_source_cli_preserves_full_model_and_rejects_structural_missing_rates() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let invalid = cli()
        .arg("validate")
        .arg(root.join("tests/fixtures/verilog/clos-source-incomplete/design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    let rejection: Value = serde_json::from_slice(&invalid.stdout).unwrap();
    assert_eq!(rejection["authority"]["evidence_level"], "diagnostic_only");
    assert!(rejection.get("model").is_none());
    let output = String::from_utf8_lossy(&invalid.stdout).to_string()
        + &String::from_utf8_lossy(&invalid.stderr);
    assert!(
        output.contains("no compatible physical protocol mode"),
        "{output}"
    );
    for (_rows, counts, panel_count, connector_count) in [(2, (128, 208, 96, 1536, 3072), 48, 5120)]
    {
        let name = "clos-source";
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{name}"));
        for file in ["design.v", "constraints.tcl"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        for file in [
            "libraries/devices/clos_source.v",
            "libraries/topologies/edge_enterprise.v",
            "libraries/topologies/full_bipartite.v",
        ] {
            fs::copy(
                root.join(file),
                source
                    .join("lib")
                    .join(std::path::Path::new(file).file_name().unwrap()),
            )
            .unwrap();
        }
        fs::copy(
            root.join("specifications/configured/clos-source.json"),
            source.join("specs.json"),
        )
        .unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        manifest["specifications"] = json!(["specs.json"]);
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
        let (anchored_seal, _) = crate::common::verified_model(&graph);
        crate::common::assert_source_anchor_rebuilds(&source.join("design.v"), &anchored_seal);
        let source_inspect: Value = serde_json::from_slice(&ok(cli()
            .arg("inspect")
            .arg(source.join("design.v"))
            .output()
            .unwrap()))
        .unwrap();
        let expected_inspect: Value =
            serde_json::from_slice(&ok(cli().arg("inspect").arg(&graph).output().unwrap()))
                .unwrap();
        assert_eq!(
            expected_inspect, source_inspect,
            "{name}: source and built inspect differ"
        );
        fs::remove_dir_all(source).unwrap();
        let (seal, stored) = crate::common::verified_model(&graph);
        let saved = stored.flat_view().unwrap();
        let f = serde_json::to_value(saved.fabric).unwrap();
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
        assert_eq!(panels.len(), panel_count);
        assert_eq!(f["connectors"].as_array().unwrap().len(), connector_count);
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
                if panel["positions"] == 32 { 1 } else { 42 }
            );
        }
        let placements = f["device_rack_placements"].as_object().unwrap();
        assert_eq!(
            placements.len(),
            f["computes"].as_array().unwrap().len()
                + f["switches"].as_array().unwrap().len()
                + panels.len()
        );
        for computer in f["computes"].as_array().unwrap() {
            let path = computer["path"].as_str().unwrap();
            let (rack, tail) = path.split_once("/nodes[").unwrap();
            let index: u32 = tail.split(']').next().unwrap().parse().unwrap();
            assert_eq!(
                placements[path],
                json!({"rack_path":rack,"start_u":42-index,"height_u":1})
            );
        }
        for switch in f["switches"].as_array().unwrap() {
            let path = switch["path"].as_str().unwrap();
            let (rack, start) = if switch["tier"] == "nvlink" {
                let (rack, tail) = path.split_once("/switches[").unwrap();
                let index: u32 = tail.split(']').next().unwrap().parse().unwrap();
                (rack, 34 - index)
            } else {
                (
                    path.rsplit_once('/').unwrap().0,
                    if switch["tier"] == "leaf" { 41 } else { 42 },
                )
            };
            assert_eq!(
                placements[path],
                json!({"rack_path":rack,"start_u":start,"height_u":1})
            );
        }
        let internal = &f["internal_topology"];
        assert_eq!(
            internal["logical_links"].as_array().unwrap().len(),
            counts.0 * 64
        );
        assert_eq!(
            internal["device_forwarding"].as_array().unwrap().len(),
            counts.0
        );
        for link in internal["logical_links"].as_array().unwrap() {
            assert_eq!(link["physical_realization"], "unknown");
            assert_eq!(link["physical_intent"]["cable_length_mm"], 300);
            assert!(link["mode"]["rate_bps"].is_null() && link["mode"]["lanes"].is_null());
        }
        let instances = internal["instances"].as_array().unwrap();
        assert_eq!(instances.len(), counts.0);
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
        for binding in saved.component_bindings.values() {
            assert!(binding["facts"]["power"].is_null());
        }
        assert!(stored.disclosures().unwrap().power_budgets.is_empty());
        assert!(!f["source_origins"].is_null());
        let inspected: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("inspect")
            .arg(&graph)
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(inspected, expected_inspect);
        assert_eq!(inspected["model_id"], seal.model_id);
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
