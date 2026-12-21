#![cfg(feature = "verilog")]
//! `examples/designs/gb200-nvl72-pod`, verified by analysis (RT-ARCH-809). Eight GB200 NVL72
//! racks (18 trays, eight NIC ports each, four planes) reach two tier-0 switch racks of ten
//! switches (five per plane) through panel, trunk and panel. The expected wiring is written as
//! formulas of those parameters: each rack's faces of a plane are dealt round-robin over the
//! plane's five switches, each switch's ports are filled rack by rack, every connection is a
//! patch, a trunk and a patch of the specification's lengths, and every rack's GPUs and NVSwitch
//! ASICs form a complete bipartite graph at the specification's NVLink cable length.
use crate::nvl72_configured_asics;
#[allow(dead_code)]
#[path = "support/nvl_pod_analysis.rs"]
mod nvl_pod_analysis;
use nvl_pod_analysis::{self as pods, Pod, T0Pod};
use std::path::PathBuf;

const ROW: &str = "DC1/ROW_A";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A length in millimeters from a specification component whose id ends with `suffix`.
fn spec_length_mm(spec: &str, suffix: &str) -> u64 {
    let text = std::fs::read(root().join("specifications/configured").join(spec)).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&text).unwrap();
    let component = value["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"].as_str().unwrap().ends_with(suffix))
        .unwrap_or_else(|| panic!("no component {suffix}"));
    component["facts"]["length"]["value"]["literal"]
        .as_u64()
        .unwrap()
}

fn t0_pod() -> T0Pod {
    T0Pod {
        row: ROW,
        gpu_racks: 8,
        trays: 18,
        nics: 8,
        planes: 4,
        planes_per_t0_rack: 2,
        switches_per_plane: 5,
        patch_mm: spec_length_mm("gb200-nvl72-pod.json", ".patch.v1"),
        trunk_mm: spec_length_mm("gb200-nvl72-pod.json", ".trunk.v1"),
    }
}

fn nvlink_pod() -> Pod {
    Pod {
        computes: 144,
        nic_group: 2,
        nics: 8,
        planes: 4,
        leaves_per_plane: 5,
        leaf_uplinks: 0,
        leaf_tier: "t0",
        uplink_mm: None,
        upper_tier: "",
        rotating: false,
        uplink_deal: None,
        uppers_per_plane: 0,
        nvlink_racks: 8,
        trays_per_rack: 18,
        nvlink_trays_per_rack: 9,
        asics_per_tray: 2,
        gpus_per_compute: 4,
        links_per_gpu: 18,
    }
}

struct Gb200PodModel {
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    fabric: fabric_model::FabricDef,
}

fn native() -> Gb200PodModel {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let design = root().join("examples/designs/gb200-nvl72-pod/design.v");
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&design, archive.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    Gb200PodModel {
        archive,
        seal: built.seal,
        fabric: stored.fabric().unwrap(),
    }
}

fn analyses(
    f: &fabric_model::FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    pod: &T0Pod,
) -> Vec<String> {
    let mut bad = pods::t0_violations(f, pod);
    bad.extend(pods::t0_chain_violations(f, view, pod));
    bad.extend(pods::nvlink_violations(f, &nvlink_pod(), None));
    bad
}

#[test]
fn gb200_nvl72_pod_satisfies_its_parameter_derived_structure() {
    let compiled = native();
    let f = &compiled.fabric;
    let pod = t0_pod();
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_eq!(analyses(f, &view, &pod), Vec::<String>::new());
    // Racks stand 600 mm apart along the row: eight GPU racks, then the two tier-0 racks.
    assert_eq!(f.racks.len(), 10);
    for rack in &f.racks {
        let (name, index) = if let Some(i) = rack.id.split("gpu_racks[").nth(1) {
            (
                "gpu",
                i.split(']').next().unwrap().parse::<usize>().unwrap(),
            )
        } else {
            let k = rack.id.split("t0_racks[").nth(1).unwrap();
            (
                "t0",
                8 + k.split(']').next().unwrap().parse::<usize>().unwrap(),
            )
        };
        let position = rack.position_3d.unwrap();
        assert!(
            (position.x - 0.6 * index as f64).abs() < 1e-9,
            "{name} {}",
            rack.id
        );
        assert!(position.y.abs() < 1e-12 && position.z.abs() < 1e-12);
        assert_eq!(rack.row.as_deref(), Some(ROW));
    }
    // Every NVLink is rack-owned at the specification's cable length.
    let nvlink_mm = spec_length_mm("gb200-nvl72-pod.json", ".nvlink_incidence.v1");
    for link in f.internal_topology.as_ref().unwrap().logical_links.iter() {
        assert_eq!(link.physical_intent.unwrap().cable_length_mm, nvlink_mm);
        assert_eq!(link.mode.protocol, "nvlink");
    }
    for c in &f.computes {
        assert_eq!(
            f.device_hardware_facts[&c.path].configured_gpu_count,
            Some(4)
        );
        assert_eq!(
            (c.num_nics, c.num_nvlink_ports, c.height_u),
            (8, 72, Some(1))
        );
    }
    // RT-ARCH-119 typed ASIC ownership under the GB200 NVL72 profile.
    nvl72_configured_asics::assert_asic_ownership(
        f,
        &fabric_engine::nvlink_asic_incidence::GB200_NVL72,
    );
    // One reachability domain per tier-0 switch: the pod has no upper tier.
    assert_eq!(f.required_reachability_domains.len(), 20);
    for (domain, terminals) in &f.required_reachability_domains {
        let switches: std::collections::BTreeSet<_> = f
            .connections
            .iter()
            .filter(|c| terminals.contains(&c.src_path))
            .map(|c| c.dst_path.rsplit_once('/').unwrap().0.to_owned())
            .collect();
        assert_eq!(switches.len(), 1, "{domain}");
    }
    assert_eq!(view.cables.len(), 3 * f.connections.len());
    assert!(f.transceivers.is_empty());
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{failures:?}");

    // Deliberately wrong pods.
    pods::assert_wrong_t0_rejected(f, &pod);
    assert!(!analyses(
        f,
        &view,
        &T0Pod {
            patch_mm: pod.patch_mm + 1,
            ..pod.clone()
        }
    )
    .is_empty());
    assert!(
        !pods::nvlink_violations(f, &nvlink_pod(), Some(0)).is_empty(),
        "a missing NVLink must reject"
    );
    assert!(
        !pods::nvlink_violations(
            f,
            &Pod {
                nvlink_racks: 7,
                ..nvlink_pod()
            },
            None
        )
        .is_empty(),
        "a wrong rack count must reject"
    );
    let mut cut = f.clone();
    let victim = cut.connectors[0].id.clone();
    cut.connectors.retain(|c| c.id != victim);
    assert!(
        !pods::t0_chain_violations(&cut, &view, &pod).is_empty(),
        "a lost connector must reject"
    );

    // Persistence: tampered snapshot rejects; the reopened model passes.
    use fabric_engine::model_store::{self, physical};
    let (_, db) = physical::open_archive(compiled.archive.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap();
    let reopened_fabric = reopened.fabric().unwrap();
    let reopened_view =
        fabric_engine::materialization::materialize(&reopened_fabric, Default::default()).unwrap();
    assert_eq!(
        analyses(&reopened_fabric, &reopened_view, &pod),
        Vec::<String>::new()
    );
    let sqlite_path = compiled.archive.path().join(model_store::MODEL_FILE);
    let mut bytes = std::fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&sqlite_path, &bytes).unwrap();
    assert!(physical::open_sealed(&sqlite_path, &compiled.seal).is_err());
}
