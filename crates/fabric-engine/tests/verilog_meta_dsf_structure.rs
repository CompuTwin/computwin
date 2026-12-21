#![cfg(feature = "verilog")]
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

include!("support/topology_analysis.rs");
include!("support/meta_dsf_analysis.rs");

/// The structural counterpart keeps one unused patch panel per compute rack (32 in all) and
/// declares no logical plane ordinals; it has the intent design's dimensions and wiring.
fn structure_spec() -> dsf::Spec {
    dsf::Spec {
        panels_per_rack: 1,
        ..dsf::SOURCE
    }
}

#[test]
fn dsf_structure_keeps_unused_panels_and_requires_missing_rates() {
    use fabric_engine::model_store::{self, physical};
    use fabric_model::optical::ConstraintMode;

    let build_err = |entry: &std::path::Path| -> anyhow::Error {
        let archive = tempfile::tempdir().unwrap();
        physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)
            .err()
            .expect("incomplete DSF fixture must reject")
    };

    let project = root().join("tests/fixtures/verilog/meta-dsf-source-incomplete/design.v");
    assert!(
        project.is_file(),
        "distinct Meta DSF structural source needs a native fixture"
    );
    let error = build_err(&project);
    assert!(
        format!("{error:#}").contains("rt_error_meta_dsf_panel_slot_height_mismatch"),
        "{error:#}"
    );
    let project = copied_project();
    let input = project.path().join("design.v");
    replace_literal(
        &input,
        "PANEL_COMPONENT_HEIGHT_U=1",
        "PANEL_COMPONENT_HEIGHT_U=3",
    );
    let error = build_err(&input);
    assert!(
        format!("{error:#}").contains("rt_error_meta_dsf_missing_nic_to_plane"),
        "{error:#}"
    );
    replace_literal(&input, "NIC_TO_PLANE_DEFINED=0", "NIC_TO_PLANE_DEFINED=1");
    let error = build_err(&input);
    assert!(
        format!("{error:#}").contains("no compatible physical protocol mode"),
        "{error:#}"
    );
    let specs = project.path().join("specifications.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&specs).unwrap()).unwrap();
    // This explicitly authored private configuration adds the same switch optics
    // as the corrected legacy control. It never repairs the checked-in source.
    let explicit: Value = serde_json::from_slice(
        &fs::read(root().join("specifications/configured/meta-dsf-inspired.json")).unwrap(),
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
        component["source"] = json!({"title":"Private test configuration, not original hardware", "reference":"fixture:meta-dsf-structure-explicit-400g", "revision":"1"});
    }
    fs::write(&specs, serde_json::to_vec(&config).unwrap()).unwrap();
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(&input, archive.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|e| panic!("fully authored private configuration: {e:#}"));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let compiled_fabric = stored.fabric().unwrap();
    let spec = structure_spec();
    assert_eq!(
        dsf::structure_violations(&compiled_fabric, &spec, false),
        Vec::<String>::new()
    );
    assert_eq!(
        dsf::distance_violations(&compiled_fabric, &spec),
        Vec::<String>::new()
    );
    dsf::mutations_are_rejected(&compiled_fabric, &spec, false);
    drop(project);
    let (_, db2) = physical::open_archive(archive.path()).unwrap();
    let reopened = physical::load_primary(&db2).unwrap().fabric().unwrap();
    assert_eq!(
        dsf::structure_violations(&reopened, &spec, false),
        Vec::<String>::new()
    );
    let sqlite_path = archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    assert!(
        physical::open_sealed(&sqlite_path, &built.seal).is_err(),
        "unused panel inventory tamper must reject"
    );
}

fn copied_project() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let original = root().join("tests/fixtures/verilog/meta-dsf-source-incomplete");
    for file in ["design.v", "design.json", "constraints.tcl"] {
        fs::copy(original.join(file), directory.path().join(file)).unwrap();
    }
    fs::create_dir(directory.path().join("lib")).unwrap();
    for (source, target) in [
        ("devices/meta_dsf.v", "devices.v"),
        ("topologies/meta_dsf.v", "topology.v"),
        ("topologies/rotating_tier.v", "rotating_tier.v"),
    ] {
        fs::copy(
            root().join("libraries").join(source),
            directory.path().join("lib").join(target),
        )
        .unwrap();
    }
    fs::copy(
        root().join("specifications/configured/meta-dsf-structure.json"),
        directory.path().join("specifications.json"),
    )
    .unwrap();
    let path = directory.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["specifications"] = json!(["specifications.json"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    directory
}

fn replace_literal(path: &std::path::Path, from: &str, to: &str) {
    let source = fs::read_to_string(path).unwrap();
    assert_eq!(source.matches(from).count(), 1);
    fs::write(path, source.replace(from, to)).unwrap();
}
