#![cfg(feature = "verilog")]
//! The NVIDIA GB300 AI-factory pods (2, 4 and 8 scalable units) and the DGX H100 SuperPOD,
//! verified by analysis (RT-ARCH-809). Expected structure is written as formulas of the
//! designs' own parameters:
//!
//! * GB300: `ROWS * RACKS_PER_ROW` NVL72 racks of 18 compute trays with eight NIC ports over two
//!   planes; `ROWS * RACKS_PER_ROW * 2` leaves per plane (four leaves per scalable unit, split over the planes; NIC faces alternate by pairs between the planes), each with 36 host and 36
//!   uplinks (half of its 72 downward faces), dealt over `SPINES` spines per plane at `TRUNK_MM`;
//!   a complete GPU x NVSwitch-ASIC graph per rack.
//! * DGX H100: `ROWS * RACKS_PER_ROW * 4` DGX nodes with eight rails, two leaves and one spine
//!   per rail, 16 links per leaf, uplinks at `UPLINK_MM`; every node's eight GPUs reach its four
//!   NVSwitches.
use crate::nvl72_configured_asics;
#[allow(dead_code)]
#[path = "support/nvl_pod_analysis.rs"]
mod nvl_pod_analysis;
use nvl_pod_analysis::{self as pods, Pod};
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Original {
    project: &'static str,
    pod: Pod,
    gb300: bool,
}

fn gb300(rows: usize, racks_per_row: usize, spines: usize, trunk_mm: u64) -> Pod {
    Pod {
        computes: rows * racks_per_row * 18,
        nic_group: 2,
        nics: 8,
        planes: 2,
        leaf_tier: "leaf",
        leaves_per_plane: rows * racks_per_row * 2,
        leaf_uplinks: 36,
        upper_tier: "spine",
        uplink_mm: Some(trunk_mm),
        rotating: true,
        uplink_deal: None,
        uppers_per_plane: spines,
        nvlink_racks: rows * racks_per_row,
        trays_per_rack: 18,
        nvlink_trays_per_rack: 9,
        asics_per_tray: 2,
        gpus_per_compute: 4,
        links_per_gpu: 18,
    }
}

fn dgx(rows: usize, racks_per_row: usize, uplink_mm: u64) -> Pod {
    Pod {
        computes: rows * racks_per_row * 4,
        nic_group: 1,
        nics: 8,
        planes: 8,
        leaf_tier: "leaf",
        leaves_per_plane: 2,
        leaf_uplinks: 16,
        upper_tier: "spine",
        uplink_mm: Some(uplink_mm),
        rotating: false,
        uplink_deal: None,
        uppers_per_plane: 1,
        nvlink_racks: rows * racks_per_row,
        trays_per_rack: 4,
        nvlink_trays_per_rack: 16,
        asics_per_tray: 1,
        gpus_per_compute: 8,
        links_per_gpu: 16,
    }
}

fn originals() -> Vec<Original> {
    vec![
        Original {
            project: "nvidia-gb300-ai-factory-2su",
            pod: gb300(1, 2, 2, 15000),
            gb300: true,
        },
        Original {
            project: "nvidia-gb300-ai-factory-4su",
            pod: gb300(2, 2, 4, 18000),
            gb300: true,
        },
        Original {
            project: "nvidia-gb300-ai-factory-8su",
            pod: gb300(2, 4, 6, 24000),
            gb300: true,
        },
        Original {
            project: "nvidia-dgx-h100-superpod",
            pod: dgx(2, 4, 30000),
            gb300: false,
        },
        Original {
            project: "nvidia-dgx-h100-superpod-structure",
            pod: dgx(2, 4, 30000),
            gb300: false,
        },
    ]
}

fn original(project: &str) -> Original {
    originals()
        .into_iter()
        .find(|o| o.project == project)
        .unwrap()
}

#[derive(Debug)]
struct Gb300Model {
    project_dir: tempfile::TempDir,
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    fabric: fabric_model::FabricDef,
    disclosures: fabric_model::disclosures::ProducerDisclosures,
}

fn compile(o: &Original, parameters: Option<Value>) -> anyhow::Result<Gb300Model> {
    let project = root().join("examples/designs").join(o.project);
    assert!(
        project.join("design.v").is_file(),
        "{} needs a native project",
        o.project
    );
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(project.join(file), dir.path().join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    let mut sources = vec![Value::from("design.v")];
    for source in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = project.join(source.as_str().unwrap());
        let name = format!(
            "{}_{}",
            path.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            path.file_name().unwrap().to_str().unwrap()
        );
        fs::copy(&path, dir.path().join("lib").join(&name)).unwrap();
        sources.push(format!("lib/{name}").into());
    }
    manifest["sources"] = sources.into();
    let mut specifications = Vec::new();
    for (i, spec) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{i}.json");
        fs::copy(project.join(spec.as_str().unwrap()), dir.path().join(&name)).unwrap();
        specifications.push(Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    if let Some(parameters) = parameters {
        manifest["parameters"] = parameters;
    }
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let disclosures = stored.disclosures()?;
    Ok(Gb300Model {
        project_dir: dir,
        archive,
        seal: built.seal,
        fabric: stored.fabric()?,
        disclosures,
    })
}

/// DGX NVLink forwarding: every NVSwitch tray is the NVLink node and forwards across all of its
/// ports (one forwarding row each). The GPU x switch graph is the pod analysis's per-rack
/// complete bipartite check: 32 GPUs and 16 switches a rack, one link per pair.
fn dgx_nvlink_violations(f: &fabric_model::FabricDef, nodes: usize) -> Vec<String> {
    let mut bad = Vec::new();
    let topology = f.internal_topology.as_ref().unwrap();
    let trays = f.switches.iter().filter(|s| s.tier == "nvlink").count();
    if trays != nodes * 4 || topology.device_forwarding.len() != trays {
        bad.push(format!(
            "NVSwitch count {trays} / forwarding {}",
            topology.device_forwarding.len()
        ));
    }
    for forwarding in &topology.device_forwarding {
        let Some(s) = f.switches.iter().find(|s| s.path == forwarding.owner_path) else {
            bad.push("forwarding on a non-switch".into());
            continue;
        };
        let ports: BTreeSet<_> = s.ports.iter().map(|p| p.path.clone()).collect();
        if s.tier != "nvlink"
            || forwarding
                .port_modes
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>()
                != ports
        {
            bad.push(format!("{}: forwarding does not cover its ports", s.path));
        }
    }
    bad
}

fn verify(project: &str, with_graph: bool) {
    let o = original(project);
    let native = compile(&o, None).unwrap();
    let f = &native.fabric;
    let check = |f: &fabric_model::FabricDef| {
        let mut bad = pods::all_violations(f, &o.pod);
        if !o.gb300 {
            bad.extend(dgx_nvlink_violations(f, o.pod.computes));
        }
        bad
    };
    assert_eq!(check(f), Vec::<String>::new(), "{project}");
    if with_graph {
        assert_eq!(pods::graph_violations(f, &o.pod), Vec::<String>::new());
    }
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let segments: usize = f
        .connections
        .iter()
        .map(|c| c.segment_cable_ids.len().max(1))
        .sum();
    assert_eq!(view.cables.len(), segments);
    assert!(native.disclosures.power_budgets.is_empty());
    assert!(native.disclosures.isolation_contracts.is_empty());
    assert!(
        view.constraint_results
            .iter()
            .all(|c| c.severity != "error"),
        "{:?}",
        view.constraint_results
    );
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{failures:?}");
    if o.gb300 {
        // RT-ARCH-119: each GB300 tray wraps two bound GB300 NVSwitch ASICs and every rack
        // passes the source-bound GB300 NVL72 incidence profile.
        nvl72_configured_asics::assert_asic_ownership(
            f,
            &fabric_engine::nvlink_asic_incidence::GB300_NVL72,
        );
    }
    // Typed GPU-owned boundaries of every compute: each GPU package owns an equal share of the
    // node's NVLink ports.
    let topology = f.internal_topology.as_ref().unwrap();
    let gpus_per_compute = if o.gb300 { 4 } else { 8 };
    for compute in &f.computes {
        let owner = &compute.path;
        let instance = topology
            .instances
            .iter()
            .find(|i| &i.owner_path == owner)
            .unwrap();
        let links = compute.num_nvlink_ports as usize / gpus_per_compute;
        assert_eq!(compute.num_nvlink_ports as usize, gpus_per_compute * links);
        assert_eq!(instance.topology.components.len(), gpus_per_compute);
        let bound: BTreeSet<_> = instance
            .bindings
            .iter()
            .map(|b| b.fabric_port_path.clone())
            .collect();
        let expected: BTreeSet<_> = (0..compute.num_nvlink_ports)
            .map(|v| format!("{owner}/nvlink_p{v}"))
            .collect();
        assert_eq!(bound, expected, "every NVLink port is GPU-owned at {owner}");
    }

    // Deliberately wrong pods.
    pods::assert_wrong_pods_rejected(f, &o.pod, with_graph);
    assert!(
        !pods::nvlink_violations(f, &o.pod, Some(0)).is_empty(),
        "a missing NVLink must reject"
    );
    if !o.gb300 {
        let first = f
            .switches
            .iter()
            .find(|s| s.tier == "nvlink")
            .unwrap()
            .path
            .clone();
        let mut short = f.clone();
        short.switches.retain(|s| s.path != first);
        assert!(
            !dgx_nvlink_violations(&short, o.pod.computes).is_empty(),
            "a missing NVSwitch must reject"
        );
    }
    // Persistence rejects tampered bytes and reopens clean.
    use fabric_engine::model_store::{self, physical};
    use fabric_model::optical::ConstraintMode;
    let (_, db) = physical::open_archive(native.archive.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap();
    assert_eq!(check(&reopened.fabric().unwrap()), Vec::<String>::new());
    let replay_dir = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(
            &native.project_dir.path().join("design.v"),
            replay_dir.path(),
            ConstraintMode::Strict,
            &native.seal,
        )
        .unwrap(),
        native.seal
    );
    let sqlite_path = native.archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    assert!(
        physical::open_sealed(&sqlite_path, &native.seal).is_err(),
        "tampered NVLink model snapshot must reject"
    );
}

#[test]
fn gb300_2su_satisfies_its_parameter_derived_structure() {
    verify("nvidia-gb300-ai-factory-2su", true);
    // The library rejects populations whose tiers do not divide the authored ratios.
    let o = original("nvidia-gb300-ai-factory-2su");
    let error = compile(&o, Some(serde_json::json!({"SPINES": 5}))).unwrap_err();
    assert!(
        format!("{error:#}").contains("rt_error_gb300_factory"),
        "{error:#}"
    );
}

#[test]
fn gb300_4su_satisfies_its_parameter_derived_structure() {
    verify("nvidia-gb300-ai-factory-4su", false);
}

#[test]
fn gb300_8su_satisfies_its_parameter_derived_structure() {
    verify("nvidia-gb300-ai-factory-8su", false);
    // The shared library at another scalable unit's parameters is that unit, not this one.
    let o = original("nvidia-gb300-ai-factory-8su");
    let other = compile(&o, Some(serde_json::json!({"ROWS": 2, "RACKS_PER_ROW": 2, "LEAVES_PER_RACK": 8, "SPINES": 4, "TRUNK_MM": 18000}))).unwrap();
    assert!(
        !pods::pod_violations(&other.fabric, &o.pod).is_empty(),
        "the 4-SU population must fail the 8-SU structure"
    );
}

#[test]
fn dgx_h100_intent_satisfies_its_parameter_derived_structure() {
    verify("nvidia-dgx-h100-superpod", true);
    let o = original("nvidia-dgx-h100-superpod");
    let native = compile(&o, None).unwrap();
    let sqlite_path = native
        .archive
        .path()
        .join(fabric_engine::model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    assert!(
        fabric_engine::model_store::physical::open_sealed(&sqlite_path, &native.seal).is_err(),
        "tampered panel inventory snapshot must reject"
    );
    let error = compile(&o, Some(serde_json::json!({"ROWS": 1}))).unwrap_err();
    assert!(
        format!("{error:#}").contains("rt_error_dgx_superpod"),
        "{error:#}"
    );
}

#[test]
fn dgx_h100_structure_satisfies_its_parameter_derived_structure() {
    verify("nvidia-dgx-h100-superpod-structure", false);
}
