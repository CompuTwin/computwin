#![cfg(feature = "verilog")]
//! `examples/designs/gb200-nvl72-aria-800g-pod`, verified by analysis (RT-ARCH-809). It is the
//! GB200 NVL72 pod wiring (`libraries/topologies/nvidia_gb200_nvl72_pod.v`, `VARIANT=1`) with
//! eight MPO-8 faces per tray, 64-port 1U 800G tier-0 switches and no NVLink domain. The wiring
//! formulas are those of the pod test (round-robin deal of each rack's faces over each plane's
//! five switches, panel, trunk and panel of the specification's lengths); the panel heights are
//! `ceil(positions / 128)` 1U rows.
#[allow(dead_code)]
#[path = "support/nvl_pod_analysis.rs"]
mod nvl_pod_analysis;
use nvl_pod_analysis::{self as pods, T0Pod};
use std::path::PathBuf;

const ROW: &str = "DC1/ROW_A";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn spec(suffix: &str, fact: &str) -> u64 {
    let text =
        std::fs::read(root().join("specifications/configured/gb200-nvl72-aria-pod.json")).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&text).unwrap();
    let component = value["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"].as_str().unwrap().ends_with(suffix))
        .unwrap_or_else(|| panic!("no component {suffix}"));
    component["facts"][fact]["value"]["literal"]
        .as_u64()
        .unwrap()
}

fn pod() -> T0Pod {
    T0Pod {
        row: ROW,
        gpu_racks: 8,
        trays: 18,
        nics: 8,
        planes: 4,
        planes_per_t0_rack: 2,
        switches_per_plane: 5,
        patch_mm: spec(".patch.v1", "length"),
        trunk_mm: spec(".trunk.v1", "length"),
    }
}

fn analyses(
    f: &fabric_model::FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    pod: &T0Pod,
) -> Vec<String> {
    let mut bad = pods::t0_violations(f, pod);
    bad.extend(pods::t0_chain_violations(f, view, pod));
    for panel in &f.panels {
        let rows = u32::try_from(panel.positions.div_ceil(128)).unwrap();
        if panel.height_u != Some(rows) {
            bad.push(format!(
                "{}: height {:?} != {rows} rows of 128",
                panel.id, panel.height_u
            ));
        }
    }
    bad
}

#[test]
fn gb200_nvl72_aria_800g_pod_satisfies_its_parameter_derived_structure() {
    let design = root().join("examples/designs/gb200-nvl72-aria-800g-pod/design.v");
    let compiled = crate::phys::build(&design).unwrap();
    let f = &compiled.fabric;
    let pod = pod();
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_eq!(analyses(f, &view, &pod), Vec::<String>::new());
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.panels.len()
        ),
        (144, 20, 10, 10)
    );
    assert_eq!(f.connections.len(), 144 * 8);
    // 1U 64-port switches of one part; the panels are one chassis part.
    let parts: std::collections::BTreeSet<_> = f
        .switches
        .iter()
        .map(|w| w.part.as_ref().map(|p| p.part_number.clone()))
        .collect();
    assert_eq!(parts.len(), 1);
    for w in &f.switches {
        assert_eq!(
            (w.height_u, w.num_ports),
            (Some(spec(".t0_switch.v1", "rack_units") as u32), 64)
        );
    }
    let chassis: std::collections::BTreeSet<_> = f
        .panels
        .iter()
        .map(|p| p.part.as_ref().map(|p| p.part_number.clone()))
        .collect();
    assert_eq!(chassis.len(), 1);
    // The specification's panel heights are the computed rows of 128: 144 -> 2U, 576 -> 5U.
    for p in &f.panels {
        let suffix = if p.positions == 144 {
            ".compute_panel.v1"
        } else {
            ".switch_panel.v1"
        };
        assert_eq!(p.height_u, Some(spec(suffix, "rack_units") as u32));
    }
    // No NVLink domain: the pod states none.
    assert!(f.switches.iter().all(|w| w.tier != "nvlink"));
    assert!(f
        .internal_topology
        .as_ref()
        .is_none_or(|t| t.logical_links.is_empty()));
    // One reachability domain per tier-0 switch: there is no upper tier.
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
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{failures:?}");

    // Deliberately wrong pods.
    pods::assert_wrong_t0_rejected(f, &pod);
    let mut flat = f.clone();
    flat.panels
        .iter_mut()
        .find(|p| p.positions == 576)
        .unwrap()
        .height_u = Some(1);
    assert!(
        !analyses(&flat, &view, &pod).is_empty(),
        "panel height mutation must reject"
    );
    let mut fewer = f.clone();
    fewer.computes.pop();
    assert!(
        !analyses(&fewer, &view, &pod).is_empty(),
        "compute count mutation must reject"
    );

    let (_stored, reopened) = compiled.reopen().unwrap();
    let reopened_view =
        fabric_engine::materialization::materialize(&reopened.fabric, Default::default()).unwrap();
    assert_eq!(
        analyses(&reopened.fabric, &reopened_view, &pod),
        Vec::<String>::new()
    );
    compiled.assert_round_trip();
}
