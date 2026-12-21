//! Actual full-sized authoring and source-free saved-model workflow.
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
fn azure_ai_full_project_builds_and_reopens_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("lib")).unwrap();
    let original = root.join("examples/designs/azure-ai-inspired");
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for file in [
        "devices/azure_ai.v",
        "topologies/azure_ai.v",
        "topologies/full_bipartite.v",
        "topologies/rotating_tier.v",
        "topologies/edge_enterprise.v",
        "topologies/exact_packing.vh",
    ] {
        // Device and topology modules have the same basename but distinct contents.
        let name = file.replace('/', "_");
        let name = if file.ends_with("exact_packing.vh") {
            "exact_packing.vh".into()
        } else {
            name
        };
        fs::copy(
            root.join("libraries").join(file),
            source.join("lib").join(name),
        )
        .unwrap();
    }
    fs::copy(
        root.join("specifications/configured/azure-ai-inspired.json"),
        source.join("specifications.json"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["include_dirs"] = json!(["lib"]);
    manifest["specifications"] = json!(["specifications.json"]);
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
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    let graph = directory.path().join("azure.graph");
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
        ("computes", 576),
        ("switches", 632),
        ("racks", 85),
        ("panels", 81),
        ("connections", 4608),
        ("transceivers", 9472),
    ] {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    // Facility rows match the engine oracle; each of the 576 computers adds 8 GPU rows.
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    for node in f["graph_hierarchy"].as_array().unwrap() {
        *kinds
            .entry(node["kind"].as_str().unwrap().to_owned())
            .or_default() += 1;
    }
    let gpus = kinds.get("gpu").copied().unwrap_or_default();
    assert_eq!(
        (kinds.values().sum::<usize>() - gpus, gpus),
        (1393, 4608),
        "{kinds:?}"
    );
    assert_eq!(
        f["internal_topology"]["logical_links"]
            .as_array()
            .unwrap()
            .len(),
        36864
    );
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        4
    );
    for optic in f["transceivers"].as_array().unwrap() {
        assert_eq!(optic["catalog_ref"], "osfp_xd_800g_mpo12");
        assert_eq!(optic["form_factor"], "OSFP-XD");
        assert_eq!(optic["capacity_bps"], 800_000_000_000u64);
        assert!(optic["part"].is_null());
    }
    for computer in f["computes"].as_array().unwrap() {
        assert_eq!(computer["num_nics"], 4);
        assert_eq!(computer["num_nvlink_ports"], 64);
        assert!(computer["part"].is_null() && computer["position_3d"].is_null());
    }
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
