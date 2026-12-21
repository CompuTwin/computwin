#![cfg(feature = "verilog")]
//! GB200 NVL72 reference pods, verified by analysis (RT-ARCH-809), not against a saved expansion.
//!
//! Each pod's expected structure is written as formulas of the design's own parameters (ROWS,
//! RACKS, LEAF_RACKS, LEAVES, UPLINKS, SPINES): `ROWS * RACKS * 18` compute trays with eight NIC
//! ports dealt over four planes, `ROWS * LEAF_RACKS * LEAVES / 4` leaves per plane, `UPLINKS`
//! links per leaf dealt over the plane's upper switches, a complete GPU x NVSwitch-ASIC graph in
//! every rack, one reachability domain per plane. The analyses are in
//! `support/nvl_pod_analysis.rs`; each is shown to reject deliberately wrong pods.
use serde_json::Value;
use std::{fs, path::PathBuf};

use crate::nvl72_configured_asics;
use crate::nvl_pod_analysis::{self as pods, Pod};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Case {
    project: &'static str,
    structure: bool,
    pod: Pod,
}

/// A GB200 pod from the `rt_gb200r_datacenter` parameters.
fn gb200(
    rows: usize,
    racks: usize,
    leaf_racks: usize,
    leaves: usize,
    uplinks: usize,
    uppers: usize,
    tier: &'static str,
    uplink_mm: u64,
) -> Pod {
    Pod {
        computes: rows * racks * 18,
        nic_group: 2,
        nics: 8,
        planes: 4,
        leaf_tier: "leaf",
        leaves_per_plane: rows * leaf_racks * leaves / 4,
        leaf_uplinks: uplinks,
        upper_tier: tier,
        uplink_mm: Some(uplink_mm),
        rotating: true,
        uplink_deal: None,
        uppers_per_plane: uppers,
        nvlink_racks: rows * racks,
        trays_per_rack: 18,
        nvlink_trays_per_rack: 9,
        asics_per_tray: 2,
        gpus_per_compute: 4,
        links_per_gpu: 18,
    }
}

fn cases() -> Vec<Case> {
    let pod960 = || gb200(2, 7, 2, 8, 63, 4, "spine", 24000);
    let dual = || gb200(2, 7, 2, 8, 63, 4, "core", 15000);
    let breakout = || gb200(2, 7, 2, 8, 63, 4, "spine", 6000);
    let merged = || gb200(1, 8, 4, 5, 58, 3, "core", 10000);
    // The Aria pod: 8 racks, six leaves per plane with 48 down and 48 up links, eight spines.
    // Each uplink is a leaf-rack patch (`PATCH_MM=1000`), the `TRUNK_MM=15000` trunk and a
    // spine-rack patch (`PATCH_MM=1000`): 17000 mm end to end.
    let aria = || Pod {
        leaf_tier: "leaf",
        leaves_per_plane: 6,
        ..gb200(1, 8, 1, 1, 48, 8, "spine", 2 * 1000 + 15000)
    };
    vec![
        Case {
            project: "gb200-ai-pod-960kw",
            structure: false,
            pod: pod960(),
        },
        Case {
            project: "gb200-ai-pod-960kw-structure",
            structure: true,
            pod: pod960(),
        },
        Case {
            project: "gb200-dual-row",
            structure: false,
            pod: dual(),
        },
        Case {
            project: "gb200-dual-row-structure",
            structure: true,
            pod: dual(),
        },
        Case {
            project: "gb200-4plane-breakout",
            structure: false,
            pod: breakout(),
        },
        Case {
            project: "gb200-16rack",
            structure: false,
            pod: gb200(2, 8, 3, 8, 48, 8, "spine", 15000),
        },
        Case {
            project: "gb200-merged-core",
            structure: false,
            pod: merged(),
        },
        Case {
            project: "gb200-merged-core-structure",
            structure: true,
            pod: merged(),
        },
        Case {
            project: "gb200-aria-800g",
            structure: false,
            pod: aria(),
        },
        Case {
            project: "gb200-aria-800g-structure",
            structure: true,
            pod: aria(),
        },
    ]
}

/// Physical cables: one per authored cable segment of every logical connection.
fn segments(f: &fabric_model::FabricDef) -> usize {
    f.connections
        .iter()
        .map(|c| c.segment_cable_ids.len().max(1))
        .sum()
}

fn project(case: &Case) -> PathBuf {
    root().join("examples/designs").join(case.project)
}

fn verify(name: &str, with_graph: bool) {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    let case = cases().into_iter().find(|c| c.project == name).unwrap();
    let entry = project(&case).join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(&entry, archive.path(), Default::default(), false)
        .unwrap_or_else(|e| panic!("{name} must compile: {e:#}"));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let disclosures = stored.disclosures().unwrap();
    let fabric = stored.fabric().unwrap();
    let f = &fabric;
    let _ = case.structure;
    assert_eq!(
        pods::all_violations(f, &case.pod),
        Vec::<String>::new(),
        "{name}"
    );
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(view.cables.len(), segments(f));
    // RT-ARCH-119: each tray wraps two bound GB200 NVSwitch ASICs; every rack passes the
    // source-bound GB200 NVL72 incidence profile (a count-preserving swap is rejected there).
    nvl72_configured_asics::assert_asic_ownership(
        f,
        &fabric_engine::nvlink_asic_incidence::GB200_NVL72,
    );
    // Typed GPU-owned boundaries of every compute tray: four GPUs, 18 NVLink ports each.
    let topology = f.internal_topology.as_ref().unwrap();
    assert_eq!(
        topology.instances.len(),
        f.computes.len() + case.pod.nvlink_racks * 9
    );
    for compute in &f.computes {
        let owner = &compute.path;
        let instance = topology
            .instances
            .iter()
            .find(|i| &i.owner_path == owner)
            .unwrap();
        assert_eq!(f.device_hardware_facts[owner].configured_gpu_count, Some(4));
        assert_eq!(instance.topology.components.len(), 4);
        let expected = (0..72)
            .map(|v| {
                (
                    format!("gpus[{}]/chip", v / 18),
                    Some(format!("nvlink{}", v % 18)),
                    format!("{owner}/nvlink_p{v}"),
                )
            })
            .collect::<std::collections::BTreeSet<_>>();
        let actual = instance
            .bindings
            .iter()
            .map(|b| {
                (
                    b.endpoint.component.clone(),
                    b.endpoint.port.clone(),
                    b.fabric_port_path.clone(),
                )
            })
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(actual, expected, "exact GPU-owned boundaries at {owner}");
    }
    assert!(disclosures.power_budgets.is_empty());
    assert!(disclosures.isolation_findings.is_empty());

    let forged = archive.path().join("forged.sqlite");
    fs::copy(archive.path().join(MODEL_FILE), &forged).unwrap();
    {
        let conn = rusqlite::Connection::open(&forged).unwrap();
        conn.execute("UPDATE snapshot SET format='forged.v0'", [])
            .unwrap();
    }
    let forged_seal = physical::seal(&forged).unwrap();
    assert!(
        match physical::open_sealed(&forged, &forged_seal) {
            Err(_) => true,
            Ok(forged_db) => physical::load_primary(&forged_db).is_err(),
        },
        "source-free snapshot mutation must reject"
    );
    let replay = tempfile::tempdir().unwrap();
    let rebuilt =
        physical::rebuild_matching(&entry, replay.path(), Default::default(), &built.seal).unwrap();
    assert_eq!(rebuilt, built.seal);
    let (_, reopened_db) = physical::open_archive(replay.path()).unwrap();
    let reopened_fabric = physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_eq!(
        pods::all_violations(&reopened_fabric, &case.pod),
        Vec::<String>::new()
    );

    pods::assert_wrong_pods_rejected(f, &case.pod, with_graph);
    if with_graph {
        assert_eq!(pods::graph_violations(f, &case.pod), Vec::<String>::new());
    }
}

/// A temporary copy of a project and its libraries with one parameter overridden.
fn overridden(case: &Case, parameter: &str, value: u64) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "constraints.tcl"] {
        fs::copy(project(case).join(file), dir.path().join(file)).unwrap();
    }
    fs::create_dir(dir.path().join("lib")).unwrap();
    for file in [
        "devices/nvidia_gb200_reference.v",
        "devices/nvidia_nvl72.v",
        "topologies/nvidia_gb200_clos.v",
        "topologies/rotating_tier.v",
        "topologies/gb200_panel_order.vh",
        "topologies/gb200_leaf_order.vh",
        "topologies/gb200_decimal_order.vh",
    ] {
        let name = if file.ends_with(".vh") {
            file.rsplit('/').next().unwrap().to_owned()
        } else {
            file.replace('/', "_")
        };
        fs::copy(
            root().join("libraries").join(file),
            dir.path().join("lib").join(name),
        )
        .unwrap();
    }
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["include_dirs"] = serde_json::json!(["lib"]);
    let mut specifications = Vec::new();
    for (index, specification) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{index}.json");
        fs::copy(
            project(case).join(specification.as_str().unwrap()),
            dir.path().join(&name),
        )
        .unwrap();
        specifications.push(Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    manifest["parameters"] = serde_json::json!({ parameter: value });
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    dir
}

#[test]
fn gb200_ai_pod_960kw_satisfies_its_parameter_derived_structure() {
    verify("gb200-ai-pod-960kw", true);
    verify("gb200-ai-pod-960kw-structure", false);
}

#[test]
fn gb200_dual_row_satisfies_its_parameter_derived_structure() {
    verify("gb200-dual-row", false);
    verify("gb200-dual-row-structure", false);
}

#[test]
fn gb200_4plane_breakout_satisfies_its_parameter_derived_structure() {
    verify("gb200-4plane-breakout", false);
}

#[test]
fn gb200_16rack_satisfies_its_parameter_derived_structure() {
    verify("gb200-16rack", false);
}

#[test]
fn gb200_merged_core_satisfies_its_parameter_derived_structure() {
    verify("gb200-merged-core", false);
    verify("gb200-merged-core-structure", false);
}

#[test]
fn gb200_aria_800g_satisfies_its_parameter_derived_structure() {
    verify("gb200-aria-800g", false);
    verify("gb200-aria-800g-structure", false);
}

#[test]
fn gb200_dimensions_beyond_authored_capacity_reject() {
    for (name, parameter, value, error) in [
        (
            "gb200-merged-core",
            "LEAF_RACKS",
            17,
            "rt_error_gb200_dimensions_exceed_authored_leaf_capacity",
        ),
        (
            "gb200-aria-800g",
            "RACKS",
            9,
            "rt_error_gb200_aria_dimensions_outside_original_evidence",
        ),
    ] {
        let case = cases().into_iter().find(|c| c.project == name).unwrap();
        let dir = overridden(&case, parameter, value);
        let out = tempfile::tempdir().unwrap();
        let error_text = match fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            out.path(),
            Default::default(),
            false,
        ) {
            Ok(_) => panic!("{name} {parameter}={value} must reject"),
            Err(e) => format!("{e:#}"),
        };
        assert!(error_text.contains(error), "{error_text}");
    }
}

/// The liquid-cooled 16-rack pod: no NVLink domain, one reachability domain, four NICs per
/// computer dealt over eight leaves and four spines.
#[test]
fn gb200_ai_pod_liquid_satisfies_its_parameter_derived_structure() {
    use fabric_engine::model_store::physical;
    let design = root().join("examples/designs/gb200-ai-pod-liquid/design.v");
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&design, archive.path(), Default::default(), false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
    let f = &fabric;
    let racks = 16;
    let pod = Pod {
        computes: racks,
        nic_group: 1,
        nics: 4,
        planes: 1,
        leaf_tier: "leaf",
        leaves_per_plane: 8,
        leaf_uplinks: 32,
        uplink_mm: None,
        upper_tier: "spine",
        rotating: false,
        uplink_deal: None,
        uppers_per_plane: 4,
        nvlink_racks: 0,
        trays_per_rack: 0,
        nvlink_trays_per_rack: 0,
        asics_per_tray: 0,
        gpus_per_compute: 4,
        links_per_gpu: 18,
    };
    assert_eq!(pods::all_violations(f, &pod), Vec::<String>::new());
    assert!(f.transceivers.is_empty());
    assert!(f.computes.iter().all(|c| c.num_nvlink_ports == 0));
    assert!(f
        .internal_topology
        .as_ref()
        .map_or(true, |t| t.logical_links.is_empty()));
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(view.cables.len(), segments(f));
    pods::assert_wrong_pods_rejected(f, &pod, true);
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
