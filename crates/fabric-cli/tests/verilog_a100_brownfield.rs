//! Source-free native admission of the complete configured ten-rack A100 source.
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
fn a100_model_retains_full_source_facts_without_authoring_inputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in ["a100-brownfield-fixed-racks"] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{name}"));
        for file in ["design.v", "constraints.tcl", "specifications.json"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        for (from, to) in [
            ("libraries/devices/a100_brownfield.v", "lib/a100.v"),
            (
                "libraries/devices/edge_enterprise.v",
                "lib/shared_devices.v",
            ),
            (
                "libraries/topologies/edge_enterprise.v",
                "lib/permutation.v",
            ),
            (
                "libraries/topologies/full_bipartite.v",
                "lib/full_bipartite.v",
            ),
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
        for (field, count) in [
            ("computes", 40),
            ("switches", 96),
            ("racks", 26),
            ("panels", 18),
            ("connections", 488),
            ("transceivers", 1344),
            ("connectors", 2256),
        ] {
            assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
        }
        for computer in f["computes"].as_array().unwrap() {
            assert_eq!(computer["height_u"], 6);
            assert_eq!(computer["num_nics"], 8);
            assert_eq!(computer["num_nvlink_ports"], 64);
            assert!(computer["ports"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["direction"] == "Up"));
            assert!(computer["nvlink_ports"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["direction"] == "Fabric"));
        }
        for optic in f["transceivers"].as_array().unwrap() {
            assert_eq!(optic["capacity_bps"], 200_000_000_000u64);
            assert_eq!(optic["form_factor"], "QSFP56");
        }
        let topology = &f["internal_topology"];
        assert_eq!(topology["instances"].as_array().unwrap().len(), 40);
        assert_eq!(topology["logical_links"].as_array().unwrap().len(), 2560);
        for link in topology["logical_links"].as_array().unwrap() {
            assert_eq!(link["physical_intent"]["cable_length_mm"], 1500);
            assert!(link["mode"]["rate_bps"].is_null() && link["mode"]["lanes"].is_null());
        }
        assert_eq!(f["device_rack_placements"].as_object().unwrap().len(), 154);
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
