//! Actual full-sized authoring and source-free saved-model workflow.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

fn flat_fabric(dir: &std::path::Path) -> Value {
    super::sealed_term_fabric(dir).1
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
fn single_trunk_full_project_builds_and_reopens_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("lib")).unwrap();
    let original = root.join("examples/designs/lane-diversity-single-trunk");
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for file in [
        "devices/lane_diversity.v",
        "topologies/lane_diversity.v",
        "topologies/rotating_tier.v",
        "topologies/edge_enterprise.v",
    ] {
        // Device and topology modules have the same basename but distinct contents.
        let name = file.replace('/', "_");
        fs::copy(
            root.join("libraries").join(file),
            source.join("lib").join(name),
        )
        .unwrap();
    }
    fs::copy(
        root.join("specifications/configured/lane-diversity-single-trunk.json"),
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
    let graph = directory.path().join("single-trunk.graph");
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
        ("switches", 6),
        ("racks", 10),
        ("panels", 8),
        ("connections", 128),
        ("transceivers", 256),
        ("connectors", 512),
    ] {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    for optic in f["transceivers"].as_array().unwrap() {
        assert_eq!(optic["catalog_ref"], "osfp_xd_1600g_mpo32");
        assert_eq!(optic["form_factor"], "OSFP-XD");
        assert_eq!(optic["capacity_bps"], 1_600_000_000_000u64);
        assert!(optic["part"].is_null());
    }
    for computer in f["computes"].as_array().unwrap() {
        assert_eq!(computer["num_nics"], 1);
        assert_eq!(computer["num_nvlink_ports"], 0);
        assert!(computer["part"].is_null() && computer["position_3d"].is_null());
    }
    let workspace = directory.path().join("workspace");
    ok(cli()
        .arg("design")
        .arg(source.join("design.v"))
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired = fs::read(workspace.join("desired/model.sqlite")).unwrap();
    assert_eq!(flat_fabric(&workspace.join("desired")), expected["fabric"]);
    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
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
    assert_eq!(
        fs::read(workspace.join("desired/model.sqlite")).unwrap(),
        desired
    );
    let authority: Value =
        serde_json::from_slice(&fs::read(artifacts.join("authority.json")).unwrap()).unwrap();
    assert_eq!(authority["evidence_level"], "diagnostic_only");
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    assert_eq!(schedule.lines().skip(1).count(), 256);
    let mut lengths = std::collections::BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(cells.len(), 18);
        assert!(ids.insert(cells[0]));
        assert_eq!(cells[5], "Mpo32");
        assert_eq!(cells[6], "Mpo32");
        assert_eq!(cells[7], "32");
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        *lengths.entry(length).or_insert(0) += 1;
    }
    assert_eq!(
        lengths,
        std::collections::BTreeMap::from([(1000, 128), (4000, 64), (12000, 64)])
    );
}

#[test]
fn switch_breakout_full_project_builds_and_reopens_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("lib")).unwrap();
    let original = root.join("examples/designs/lane-diversity-breakout-2xmpo8");
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for file in [
        "devices/lane_diversity_breakout.v",
        "topologies/lane_diversity_breakout.v",
        "topologies/edge_enterprise.v",
    ] {
        // Device and topology modules have the same basename but distinct contents.
        let name = file.replace('/', "_");
        fs::copy(
            root.join("libraries").join(file),
            source.join("lib").join(name),
        )
        .unwrap();
    }
    fs::copy(
        root.join("specifications/configured/lane-diversity-breakout-2xmpo8.json"),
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
    let graph = directory.path().join("breakout-2xmpo8.graph");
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
        ("switches", 4),
        ("racks", 8),
        ("panels", 6),
        ("connections", 256),
        ("transceivers", 384),
        ("connectors", 1024),
    ] {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    for optic in f["transceivers"].as_array().unwrap() {
        let endpoint = optic["device_path"].as_str().unwrap().contains("/nodes[");
        assert_eq!(
            optic["catalog_ref"],
            if endpoint {
                "osfp_400g_mpo8"
            } else {
                "osfp_xd_800g_2xmpo8"
            }
        );
        assert_eq!(
            optic["form_factor"],
            if endpoint { "OSFP" } else { "OSFP-XD" }
        );
        assert_eq!(
            optic["capacity_bps"],
            if endpoint {
                400_000_000_000u64
            } else {
                800_000_000_000
            }
        );
        assert_eq!(
            optic["connector_ids"].as_array().unwrap().len(),
            if endpoint { 1 } else { 2 }
        );
        assert!(optic["part"].is_null());
    }
    for computer in f["computes"].as_array().unwrap() {
        assert_eq!(computer["num_nics"], 2);
        assert_eq!(computer["num_nvlink_ports"], 0);
        assert!(computer["part"].is_null() && computer["position_3d"].is_null());
    }
    let workspace = directory.path().join("workspace");
    ok(cli()
        .arg("design")
        .arg(source.join("design.v"))
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired = fs::read(workspace.join("desired/model.sqlite")).unwrap();
    assert_eq!(flat_fabric(&workspace.join("desired")), expected["fabric"]);
    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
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
    assert_eq!(
        fs::read(workspace.join("desired/model.sqlite")).unwrap(),
        desired
    );
    let authority: Value =
        serde_json::from_slice(&fs::read(artifacts.join("authority.json")).unwrap()).unwrap();
    assert_eq!(authority["evidence_level"], "diagnostic_only");
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    assert_eq!(schedule.lines().skip(1).count(), 512);
    let mut lengths = std::collections::BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(cells.len(), 18);
        assert!(ids.insert(cells[0]));
        assert_eq!(cells[5], "Mpo8");
        assert_eq!(cells[6], "Mpo8");
        assert_eq!(cells[7], "8");
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        *lengths.entry(length).or_insert(0) += 1;
    }
    assert_eq!(
        lengths,
        std::collections::BTreeMap::from([(1000, 256), (4000, 128), (12000, 128)])
    );
}

struct OneFaceProject {
    project: &'static str,
    computes: usize,
    racks: usize,
    panels: usize,
    planes: usize,
    nics: u64,
    catalog: &'static str,
    form_factor: &'static str,
    capacity_gbps: u64,
    connector: &'static str,
    strands: &'static str,
    uplink_mm: u64,
}

fn one_face_full_project_builds_and_reopens_without_sources(expected_project: OneFaceProject) {
    let p = expected_project;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("lib")).unwrap();
    let original = root.join("examples/designs").join(p.project);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for file in [
        "devices/lane_diversity_fanout.v",
        "topologies/lane_diversity_fanout.v",
        "topologies/edge_enterprise.v",
        "topologies/rotating_tier.v",
    ] {
        // Device and topology modules have the same basename but distinct contents.
        let name = file.replace('/', "_");
        fs::copy(
            root.join("libraries").join(file),
            source.join("lib").join(name),
        )
        .unwrap();
    }
    fs::copy(
        root.join(format!("specifications/configured/{}.json", p.project)),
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
    let graph = directory.path().join("one-face.graph");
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
        ("computes", p.computes),
        ("switches", 48),
        ("racks", p.racks),
        ("panels", p.panels),
        ("connections", 2048),
        ("transceivers", 4096),
        ("connectors", 8192),
    ] {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        p.planes
    );
    for optic in f["transceivers"].as_array().unwrap() {
        // Endpoint and switch cages carry the same configured one-face optic.
        assert_eq!(optic["catalog_ref"], p.catalog);
        assert_eq!(optic["form_factor"], p.form_factor);
        assert_eq!(optic["capacity_bps"], p.capacity_gbps * 1_000_000_000);
        assert_eq!(optic["connector_ids"].as_array().unwrap().len(), 1);
        assert!(optic["part"].is_null());
    }
    for computer in f["computes"].as_array().unwrap() {
        assert_eq!(computer["num_nics"], p.nics);
        assert_eq!(computer["num_nvlink_ports"], 0);
        assert!(computer["part"].is_null() && computer["position_3d"].is_null());
    }
    let workspace = directory.path().join("workspace");
    ok(cli()
        .arg("design")
        .arg(source.join("design.v"))
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired = fs::read(workspace.join("desired/model.sqlite")).unwrap();
    assert_eq!(flat_fabric(&workspace.join("desired")), expected["fabric"]);
    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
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
    assert_eq!(
        fs::read(workspace.join("desired/model.sqlite")).unwrap(),
        desired
    );
    let authority: Value =
        serde_json::from_slice(&fs::read(artifacts.join("authority.json")).unwrap()).unwrap();
    assert_eq!(authority["evidence_level"], "diagnostic_only");
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    assert_eq!(schedule.lines().skip(1).count(), 4096);
    let mut lengths = std::collections::BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(cells.len(), 18);
        assert!(ids.insert(cells[0]));
        assert_eq!(cells[5], p.connector);
        assert_eq!(cells[6], p.connector);
        assert_eq!(cells[7], p.strands);
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        *lengths.entry(length).or_insert(0) += 1;
    }
    assert_eq!(
        lengths,
        std::collections::BTreeMap::from([(1000, 2048), (4000, 1024), (p.uplink_mm, 1024)])
    );
}

#[test]
fn lane_per_connector_full_project_builds_and_reopens_without_sources() {
    one_face_full_project_builds_and_reopens_without_sources(OneFaceProject {
        project: "lane-diversity-lane-per-connector",
        computes: 64,
        racks: 52,
        panels: 36,
        planes: 16,
        nics: 16,
        catalog: "sfp_100g_lc",
        form_factor: "SFP",
        capacity_gbps: 100,
        connector: "LcDuplex",
        strands: "2",
        uplink_mm: 12000,
    });
}

#[test]
fn cross_row_diversity_full_project_builds_and_reopens_without_sources() {
    one_face_full_project_builds_and_reopens_without_sources(OneFaceProject {
        project: "lane-diversity-cross-row-diversity",
        computes: 128,
        racks: 56,
        panels: 40,
        planes: 8,
        nics: 8,
        catalog: "qsfp_dd_200g_mpo8",
        form_factor: "QSFP-DD",
        capacity_gbps: 200,
        connector: "Mpo8",
        strands: "8",
        uplink_mm: 24000,
    });
}

/// One 800G optic whose eight lanes reach eight planes through optic faces,
/// an optional breakout cassette, and per-lane LC trunks.
#[test]
fn lane_800g_projects_build_and_reopen_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (project, catalog, face, faces, connectors) in [
        (
            "lane-diversity-800g-8xlc",
            "osfp_800g_8xlc",
            "LcDuplex",
            8,
            64,
        ),
        (
            "lane-diversity-800g-2xmpo8",
            "osfp_800g_2xmpo8",
            "Mpo8",
            2,
            52,
        ),
        (
            "lane-diversity-800g-2xmpo8-two-leaf-rows",
            "osfp_800g_2xmpo8",
            "Mpo8",
            2,
            52,
        ),
        (
            "lane-diversity-800g-1xmpo16",
            "osfp_800g_1xmpo16",
            "Mpo16",
            1,
            50,
        ),
    ] {
        let lanes = 8 / faces;
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir_all(source.join("lib")).unwrap();
        let original = root.join("examples/designs").join(project);
        for file in ["design.v", "constraints.tcl"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        for file in [
            "devices/lane_diversity_800g.v",
            "topologies/lane_diversity_800g.v",
        ] {
            fs::copy(
                root.join("libraries").join(file),
                source.join("lib").join(file.replace('/', "_")),
            )
            .unwrap();
        }
        fs::copy(
            root.join(format!("specifications/configured/{project}.json")),
            source.join("specifications.json"),
        )
        .unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        manifest["specifications"] = json!(["specifications.json"]);
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let graph = directory.path().join("lane800.graph");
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
        let expected: Value =
            serde_json::from_slice(&ok(cli().arg("inspect").arg(&graph).output().unwrap()))
                .unwrap();
        assert_eq!(
            expected, source_inspect,
            "{project}: source and built inspect differ"
        );
        let workspace = directory.path().join("workspace");
        ok(cli()
            .arg("design")
            .arg(source.join("design.v"))
            .arg("-w")
            .arg(&workspace)
            .output()
            .unwrap());
        fs::remove_dir_all(&source).unwrap();
        let (model_id, f) = super::sealed_term_fabric(&graph);
        for (field, count) in [
            ("computes", 1),
            ("switches", 16),
            ("racks", 17),
            ("panels", 9),
            ("connections", 16),
            ("transceivers", 33),
            ("connectors", connectors),
        ] {
            assert_eq!(
                f[field].as_array().unwrap().len(),
                count,
                "{project} {field}"
            );
        }
        let optic = f["transceivers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["catalog_ref"] == catalog)
            .unwrap();
        assert_eq!(optic["capacity_bps"], 800_000_000_000u64);
        assert_eq!(optic["connector_types"], json!(vec![face; faces]));
        let faces_lanes = optic["connector_lane_ports"].as_array().unwrap();
        assert_eq!(faces_lanes.len(), faces);
        assert!(faces_lanes
            .iter()
            .all(|lanes_of_face| lanes_of_face.as_array().unwrap().len() == lanes));
        let reopened: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("inspect")
            .arg(&graph)
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(reopened["model_id"], model_id);
        assert_eq!(reopened, expected);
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
        // One schedule row per physical cable: one patch per optic face.
        let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
        let mut rows = std::collections::BTreeMap::new();
        for row in schedule.lines().skip(1) {
            let cells: Vec<_> = row.split(',').collect();
            let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
            *rows
                .entry((cells[5].to_owned(), cells[7].to_owned(), length))
                .or_insert(0) += 1;
        }
        let patch_strands = (2 * lanes).to_string();
        let mut wanted = std::collections::BTreeMap::from([
            (("LcDuplex".to_owned(), "2".to_owned(), 1000), 8),
            (("LcDuplex".to_owned(), "2".to_owned(), 3000), 8),
            (("LcDuplex".to_owned(), "2".to_owned(), 6000), 8),
        ]);
        *wanted
            .entry((face.to_owned(), patch_strands, 1000))
            .or_insert(0) += faces;
        assert_eq!(rows, wanted, "{project}");
    }
}
