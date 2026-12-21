//! Separate negative original and explicit private DSF structural configuration.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
/// The flat fabric of a term project: its sealed `model.sqlite` (a term build writes no
/// `system-model.json`) read through the engine's own store, as the product's flat view.
fn flat_fabric(dir: &std::path::Path) -> Value {
    let seal = fabric_engine::model_store::Seal::from_json(
        &fs::read(dir.join("trust/model.sqlite.json")).unwrap(),
    )
    .unwrap();
    let stored = fabric_engine::model_store::read_sealed(&dir.join("model.sqlite"), &seal).unwrap();
    serde_json::to_value(&stored.flat_view().unwrap().fabric).unwrap()
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn ok(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
#[test]
fn dsf_structure_rejects_original_and_persists_explicit_private_control() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("lib")).unwrap();
    let original = root.join("tests/fixtures/verilog/meta-dsf-source-incomplete");
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for (from, to) in [
        ("libraries/devices/meta_dsf.v", "lib/devices.v"),
        ("libraries/topologies/meta_dsf.v", "lib/topologies.v"),
        ("libraries/topologies/rotating_tier.v", "lib/rotating.v"),
        (
            "specifications/configured/meta-dsf-structure.json",
            "specifications.json",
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
    let input = source.join("design.v");
    let invalid = directory.path().join("invalid.graph");
    let output = cli()
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&invalid)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!invalid.join("system-model.json").exists());
    for (diagnostic, edit) in [
        (
            "rt_error_meta_dsf_panel_slot_height_mismatch",
            Some(("PANEL_COMPONENT_HEIGHT_U=1", "PANEL_COMPONENT_HEIGHT_U=3")),
        ),
        (
            "rt_error_meta_dsf_missing_nic_to_plane",
            Some(("NIC_TO_PLANE_DEFINED=0", "NIC_TO_PLANE_DEFINED=1")),
        ),
        ("no compatible physical protocol mode", None),
    ] {
        let output = cli()
            .arg("validate")
            .arg(&input)
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["class"], "authoring_error");
        assert_eq!(report["outcome"], "failed");
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
        assert!(report.to_string().contains(diagnostic), "{report}");
        if let Some((from, to)) = edit {
            let text = fs::read_to_string(&input).unwrap();
            assert_eq!(text.matches(from).count(), 1);
            fs::write(&input, text.replace(from, to)).unwrap();
        }
    }
    let specs = source.join("specifications.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&specs).unwrap()).unwrap();
    let explicit: Value = serde_json::from_slice(
        &fs::read(root.join("specifications/configured/meta-dsf-inspired.json")).unwrap(),
    )
    .unwrap();
    for component in config["components"].as_array_mut().unwrap() {
        if component["kind"] == "panel" {
            continue;
        }
        if let Some(modes) = component.get_mut("modes").and_then(Value::as_array_mut) {
            for mode in modes {
                mode["rate_bps"] = json!({"literal":400_000_000_000_u64});
            }
        }
        if component["kind"] == "switch" {
            assert!(
                component["transceivers"].is_null()
                    && component["port_capacity_partitions"].is_null()
            );
            let known = explicit["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == component["id"])
                .unwrap();
            for key in ["transceivers", "port_capacity_partitions"] {
                component[key] = known[key].clone();
            }
        }
        component["source"] = json!({"title":"Private test configuration, not original hardware","reference":"fixture:meta-dsf-structure-explicit-400g","revision":"1"});
    }
    fs::write(&specs, serde_json::to_vec(&config).unwrap()).unwrap();
    let report: Value = serde_json::from_slice(&ok(cli()
        .arg("validate")
        .arg(source.join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(report["passed"], true);
    let graph = directory.path().join("meta.graph");
    ok(cli()
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let expected = json!({"fabric": flat_fabric(&graph)});
    let inspected: Value =
        serde_json::from_slice(&ok(cli().arg("inspect").arg(&graph).output().unwrap())).unwrap();
    let f = &expected["fabric"];
    for (field, count) in [
        ("computes", 256),
        ("switches", 48),
        ("racks", 44),
        ("panels", 32),
        ("connections", 4096),
        ("transceivers", 8192),
    ] {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    for panel in f["panels"].as_array().unwrap() {
        assert_eq!(panel["positions"], 64);
        assert_eq!(panel["height_u"], 3);
        assert!(panel["part"].is_null() && panel["geometry"].is_null());
        let path = panel["id"].as_str().unwrap();
        assert_eq!(f["device_rack_placements"][path]["start_u"], 40);
        assert!(f["connections"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| !c["src_path"].as_str().unwrap().starts_with(path)
                && !c["dst_path"].as_str().unwrap().starts_with(path)));
    }
    for computer in f["computes"].as_array().unwrap() {
        assert_eq!(computer["num_nics"], 8);
        assert_eq!(computer["height_u"], 2);
        assert!(computer["position_3d"].is_null() && computer["part"].is_null());
        assert!(computer["ports"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["direction"] == "Up"));
    }
    for optic in f["transceivers"].as_array().unwrap() {
        assert_eq!(optic["catalog_ref"], "osfp_400g_mpo12");
        assert_eq!(optic["form_factor"], "OSFP");
        assert_eq!(optic["capacity_bps"], 400_000_000_000u64);
        assert!(optic["part"].is_null());
    }
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        8
    );
    for plane in 0..8 {
        assert_eq!(
            f["required_reachability_domains"][format!("domain:plane{plane}")]
                .as_array()
                .unwrap()
                .len(),
            256
        );
    }
    assert!(!f["source_origins"].is_null());
    fs::remove_dir_all(source).unwrap();
    let reopened: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(reopened, inspected);
    assert_eq!(json!({"fabric": flat_fabric(&graph)}), expected);
    let report: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("validate")
        .arg(&graph)
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(report["passed"], true);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
}
