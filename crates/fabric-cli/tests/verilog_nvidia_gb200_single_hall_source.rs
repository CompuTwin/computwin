//! Full-sized GB200 single-hall 32 lane-plane project: authoring and source-free
//! saved-model inspection, validation and artifact workflow.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    process::{Command, Output},
};

#[path = "support/fresh_model.rs"]
mod fresh_model;

fn flat_fabric(dir: &std::path::Path) -> Value {
    let (_, stored) = fresh_model::load(dir);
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

const PROJECT: &str = "gb200-single-hall-leaf";
const LIBRARIES: &[&str] = &[
    "devices/nvidia_gb200_single_hall_devices.v",
    "devices/nvidia_nvl72.v",
    "topologies/nvidia_gb200_single_hall_fabric.v",
    "topologies/gb200_single_hall_order.vh",
];

#[test]
#[ignore = "large: ~750s on an idle pod; runs in make test-k8s --include-ignored"]
fn gb200_single_hall_leaf_builds_and_reopens_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    let original = root.join("examples/designs").join(PROJECT);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for file in LIBRARIES {
        let name = file.rsplit('/').next().unwrap();
        fs::copy(
            root.join("libraries").join(file),
            source.join("lib").join(name),
        )
        .unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["include_dirs"] = json!(["lib"]);
    let mut specifications = Vec::new();
    for (i, spec) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{i}.json");
        fs::copy(original.join(spec.as_str().unwrap()), source.join(&name)).unwrap();
        specifications.push(json!(name));
    }
    manifest["specifications"] = json!(specifications);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    // Build is the only source-consuming step in this journey (RT-ARCH-403).
    // Validation below reads this saved model; source command coverage lives
    // in the small verilog_authoring and native_workflow tests.
    let graph = directory.path().join("gb200-single-hall.graph");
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
        ("computes", 180),
        ("switches", 250),
        ("racks", 58),
        ("panels", 26),
        ("connections", 11_520),
        ("transceivers", 10_960),
        ("connectors", 20_160),
    ] {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    assert_eq!(
        f["internal_topology"]["logical_links"]
            .as_array()
            .unwrap()
            .len(),
        12_960
    );
    let domains = f["required_reachability_domains"].as_object().unwrap();
    assert_eq!(domains.len(), 32);
    assert!(domains
        .values()
        .all(|terminals| terminals.as_array().unwrap().len() == 180));
    // Every optic keeps its two four-lane MPO8 faces in the saved model.
    for optic in f["transceivers"].as_array().unwrap() {
        assert_eq!(optic["catalog_ref"], "osfp_2xmpo8");
        assert_eq!(optic["connector_types"], json!(["Mpo8", "Mpo8"]));
        let faces = optic["connector_lane_ports"].as_array().unwrap();
        assert!(faces.len() == 2 && faces.iter().all(|f| f.as_array().unwrap().len() == 4));
        assert!(optic["part"].is_null());
    }
    for panel in f["panels"].as_array().unwrap() {
        assert_eq!(panel["wiring"], json!({"type": "breakout", "ratio": "1:4"}));
        assert_eq!(
            panel["back_positions"].as_u64().unwrap(),
            4 * panel["positions"].as_u64().unwrap()
        );
    }

    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
    // Workspace creation consumes the same sealed graph as inspect/validate.
    let workspace = directory.path().join("workspace");
    ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("design")
        .arg(&graph)
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired_file =
        |workspace: &std::path::Path| fs::read(workspace.join("desired/model.sqlite")).unwrap();
    let desired = desired_file(&workspace);
    assert_eq!(flat_fabric(&workspace.join("desired")), expected["fabric"]);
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

    // Saved physical cables: (connector, length mm) -> count.
    let expected_cables: BTreeMap<(String, u64), usize> = [
        (("LcDuplex".to_owned(), 6000), 5760),
        (("Mpo8".to_owned(), 1000), 2880),
        (("Mpo8".to_owned(), 15000), 1440),
    ]
    .into_iter()
    .collect();
    let mut segments = BTreeMap::<String, Vec<(String, u64)>>::new();
    for connector in f["connectors"].as_array().unwrap() {
        segments
            .entry(connector["mate_key"].as_str().unwrap().to_owned())
            .or_default()
            .push((
                connector["connector_type"].as_str().unwrap().to_owned(),
                (connector["length_m"].as_f64().unwrap() * 1000.).round() as u64,
            ));
    }
    let mut saved_cables = BTreeMap::new();
    for ends in segments.values() {
        assert_eq!(ends.len(), 2);
        assert_eq!(ends[0], ends[1]);
        *saved_cables.entry(ends[0].clone()).or_insert(0) += 1;
    }
    assert_eq!(saved_cables, expected_cables);

    let artifacts = directory.path().join("artifacts");
    ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("artifacts")
        .arg("-w")
        .arg(&workspace)
        .arg("-o")
        .arg(&artifacts)
        .output()
        .unwrap());
    assert_eq!(desired_file(&workspace), desired);
    // The schedule is exactly the saved configured cable inventory.
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    let mut scheduled = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(cells.len(), 18, "{row}");
        assert!(ids.insert(cells[0].to_owned()), "duplicate cable {row}");
        let strands = if cells[5] == "LcDuplex" { "2" } else { "8" };
        assert_eq!(cells[7], strands, "{row}");
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        *scheduled
            .entry((cells[5].to_owned(), length))
            .or_insert(0usize) += 1;
    }
    assert_eq!(scheduled, expected_cables);
}
