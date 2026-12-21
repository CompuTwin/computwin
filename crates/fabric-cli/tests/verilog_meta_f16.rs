//! The complete configured F16 model survives removal of all authoring inputs.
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
/// Logical Plane ordinals of every typed Plane, in hierarchy order.
fn plane_ordinals(model: &Value) -> Vec<Value> {
    model["fabric"]["graph_hierarchy"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["kind"] == "plane")
        .map(|node| node["logical_plane_ordinal"].clone())
        .collect()
}

/// Build one native F16 project, remove every authoring input and return the
/// source-free reopened model after asserting it equals the built model.
fn meta_f16_project_reopens_without_sources_or_tools(project: &str) -> Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("lib")).unwrap();
    let original = root.join("examples/designs").join(project);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for (from, to) in [
        ("libraries/devices/meta_f16.v", "lib/devices.v"),
        ("libraries/topologies/meta_f16.v", "lib/topologies.v"),
        ("libraries/topologies/rotating_tier.v", "lib/rotating.v"),
    ] {
        fs::copy(root.join(from), source.join(to)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    let mut specifications = Vec::new();
    for (index, specification) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{index}.json");
        fs::copy(
            original.join(specification.as_str().unwrap()),
            source.join(&name),
        )
        .unwrap();
        specifications.push(Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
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
        ("computes", 64),
        ("switches", 512),
        ("racks", 56),
        ("panels", 0),
        ("connections", 5120),
        ("connectors", 10240),
        ("transceivers", 66560),
    ] {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    for computer in f["computes"].as_array().unwrap() {
        assert_eq!(computer["num_nics"], 16);
        assert_eq!(computer["height_u"], 2);
        assert!(computer["position_3d"].is_null() && computer["part"].is_null());
        assert!(computer["ports"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["direction"] == "Up"));
    }
    for optic in f["transceivers"].as_array().unwrap() {
        assert_eq!(optic["catalog_ref"], "qsfp_dd_100g_mpo12");
        assert_eq!(optic["form_factor"], "QSFP-DD");
        assert_eq!(optic["capacity_bps"], 100_000_000_000u64);
        assert!(optic["part"].is_null());
    }
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        16
    );
    for plane in 0..16 {
        assert_eq!(
            f["required_reachability_domains"][format!("domain:plane{plane}")]
                .as_array()
                .unwrap()
                .len(),
            64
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
    expected
}

#[test]
fn full_meta_f16_model_reopens_without_sources_or_tools() {
    let reopened = meta_f16_project_reopens_without_sources_or_tools("meta-f16-inspired");
    // The original intent configures planes 0..15 in typed sibling order.
    assert_eq!(
        plane_ordinals(&reopened),
        (0..16).map(Value::from).collect::<Vec<_>>()
    );
}

/// RT-ARCH-178: the distinct structure counterpart keeps the complete model
/// and its own source facts: the pinned structure original authors no plane
/// ordinal, so all 16 typed Planes stay unknown after source-free reopen.
#[test]
fn full_meta_f16_structure_reopens_without_sources_or_tools() {
    let reopened = meta_f16_project_reopens_without_sources_or_tools("meta-f16-structure");
    assert_eq!(plane_ordinals(&reopened), vec![Value::Null; 16]);
}
