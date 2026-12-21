#![cfg(feature = "verilog")]
//! The GB200 single-hall 32 lane-plane leaf fabric, verified by analysis (RT-ARCH-809). Its
//! parameters are `ROWS=1`, `RACKS=10`, `TRUNK_MM`, `UPLINK_MM`; the library states the wiring:
//! 180 compute trays (`RACKS * 18`), each with four NICs of eight lanes, so 32 lane planes; lane
//! `n` of every tray reaches the one leaf of plane `n`; each leaf serves 180 lanes down and sends
//! 180 lanes up over four spines per plane; every rack carries a complete GPU x NVSwitch graph.
//! The MPO8 optics each carry two connector faces.
use serde_json::Value;
use std::{fs, path::PathBuf};

#[allow(dead_code)]
#[path = "support/nvl72_configured_asics.rs"]
mod nvl72_configured_asics;
#[allow(dead_code)]
#[path = "support/nvl_pod_analysis.rs"]
mod nvl_pod_analysis;
use nvl_pod_analysis::{self as pods, Pod};

const PROJECT: &str = "examples/designs/gb200-single-hall-leaf";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn pod_with_racks(racks: usize) -> Pod {
    pod(racks)
}

fn pod(racks: usize) -> Pod {
    Pod {
        computes: racks * 18,
        nics: 32,
        nic_group: 1,
        planes: 32,
        leaf_tier: "leaf",
        leaves_per_plane: 1,
        leaf_uplinks: racks * 18,
        upper_tier: "spine",
        uplink_mm: Some(15000),
        rotating: false,
        uplink_deal: Some(vec![48, 44, 44, 44]),
        uppers_per_plane: 4,
        nvlink_racks: racks,
        trays_per_rack: 18,
        nvlink_trays_per_rack: 9,
        asics_per_tray: 2,
        gpus_per_compute: 4,
        links_per_gpu: 18,
    }
}

#[test]
fn gb200_single_hall_leaf_satisfies_its_parameter_derived_structure() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    let design = root().join(PROJECT).join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&design, archive.path(), Default::default(), false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    let disclosures = stored.disclosures().unwrap();
    let f = &fabric;
    let pod = pod(10);
    assert_eq!(pods::all_violations(f, &pod), Vec::<String>::new());
    assert_eq!(pods::graph_violations(f, &pod), Vec::<String>::new());
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_eq!(f.connections.len(), 180 * 32 + 32 * 180);
    // One optic per cage, each with two MPO8 connector faces and no vendor part claim.
    assert!(f
        .transceivers
        .iter()
        .all(|t| t.connector_lane_ports.len() == 2 && t.part.is_none()));
    nvl72_configured_asics::assert_asic_ownership(
        f,
        &fabric_engine::nvlink_asic_incidence::GB200_NVL72,
    );
    assert!(disclosures.power_budgets.is_empty());
    assert!(disclosures.isolation_findings.is_empty());
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{failures:?}");

    // Deliberately wrong halls (cheap structural mutations; the graph analysis is run on the
    // unmutated hall above).
    pods::assert_wrong_pods_rejected(f, &pod, false);
    assert!(
        !pods::pod_violations(f, &pod_with_racks(9)).is_empty(),
        "nine racks must reject"
    );
    let mut optic = f.clone();
    optic.transceivers[0].connector_lane_ports[0].swap(0, 1);
    assert_ne!(
        optic.transceivers[0].connector_lane_ports,
        f.transceivers[0].connector_lane_ports
    );

    // Physical snapshot tampering fails closed; clean reopen preserves structure.
    let sqlite = archive.path().join(MODEL_FILE);
    let forged_sqlite = archive.path().join("forged.sqlite");
    fs::copy(&sqlite, &forged_sqlite).unwrap();
    {
        let conn = rusqlite::Connection::open(&forged_sqlite).unwrap();
        conn.execute(
            "DELETE FROM authored_clause WHERE rowid = (SELECT MIN(rowid) FROM authored_clause)",
            [],
        )
        .unwrap();
    }
    let forged_seal = physical::seal(&forged_sqlite).unwrap();
    let forged_db = physical::open_sealed(&forged_sqlite, &forged_seal).unwrap();
    assert!(
        physical::load_primary(&forged_db).is_err()
            || physical::replay_authored_clauses(&forged_db).is_err(),
        "source-free persisted mutation must reject"
    );

    let replay = tempfile::tempdir().unwrap();
    let rebuilt =
        physical::rebuild_matching(&design, replay.path(), Default::default(), &built.seal)
            .unwrap();
    assert_eq!(rebuilt, built.seal);
    let (_, reopened_db) = physical::open_archive(replay.path()).unwrap();
    let reopened_fabric = physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_eq!(
        pods::all_violations(&reopened_fabric, &pod),
        Vec::<String>::new()
    );
}

/// A temporary copy of the project with its libraries, specification edits and
/// parameter overrides.
fn copied(parameters: Value, spec: impl Fn(&mut Value)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let project = root().join(PROJECT);
    for file in ["design.v", "design.json", "constraints.tcl"] {
        fs::copy(project.join(file), dir.path().join(file)).unwrap();
    }
    fs::create_dir(dir.path().join("lib")).unwrap();
    for file in [
        "devices/nvidia_gb200_single_hall_devices.v",
        "devices/nvidia_nvl72.v",
        "topologies/nvidia_gb200_single_hall_fabric.v",
        "topologies/gb200_single_hall_order.vh",
    ] {
        let name = file.rsplit('/').next().unwrap();
        fs::copy(
            root().join("libraries").join(file),
            dir.path().join("lib").join(name),
        )
        .unwrap();
    }
    let mut specs: Value = serde_json::from_slice(
        &fs::read(root().join("specifications/configured/gb200-single-hall-leaf.json")).unwrap(),
    )
    .unwrap();
    spec(&mut specs);
    fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
    fs::copy(
        root().join("specifications/nvidia/nvl72.json"),
        dir.path().join("nvl72.json"),
    )
    .unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["include_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(["specifications.json", "nvl72.json"]);
    manifest["parameters"] = parameters;
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    dir
}

fn component<'a>(specs: &'a mut Value, id: &str) -> &'a mut Value {
    specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap()
}

fn compile_error(dir: &tempfile::TempDir) -> String {
    let out = tempfile::tempdir().unwrap();
    match fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        out.path(),
        Default::default(),
        false,
    ) {
        Ok(_) => panic!("mutated project compiled"),
        Err(e) => format!("{e:#}"),
    }
}

#[test]
fn gb200_single_hall_dimensions_beyond_original_reject() {
    for (parameter, value) in [("RACKS", 9), ("RACKS", 11), ("ROWS", 2)] {
        let dir = copied(serde_json::json!({ parameter: value }), |_| {});
        let error = compile_error(&dir);
        assert!(
            error.contains("rt_error_gb200_single_hall_dimensions_outside_original_evidence"),
            "{parameter}={value}: {error}"
        );
    }
}

#[test]
fn gb200_single_hall_lane_faces_reject_ungrouped_optic_terminals() {
    // Control: the unmutated copy compiles.
    let control = copied(serde_json::json!({}), |_| {});
    let control_out = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &control.path().join("design.v"),
        control_out.path(),
        Default::default(),
        false,
    )
    .unwrap();
    // A connectorized terminal outside every optic face is not a native lane
    // mapping, even though connectorless NVLink terminals share the computer.
    let dir = copied(serde_json::json!({}), |specs| {
        let computer = component(specs, "gb200.single_hall.computer.v1");
        computer["terminals"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id": "mgmt0", "modes": ["eth"], "logical_index": 104, "connector": "LcDuplex"
            }));
    });
    let error = compile_error(&dir);
    assert!(error.contains("connectorized terminal"), "{error}");
    // A breakout cassette cannot claim a non-sequential fan-out.
    let dir = copied(serde_json::json!({}), |specs| {
        let panel = component(specs, "gb200.single_hall.compute_panel.v1");
        panel["panel"]["wiring"] = "reverse".into();
    });
    let error = compile_error(&dir);
    assert!(
        error.contains("breakout requires straight-through lanes"),
        "{error}"
    );
}
