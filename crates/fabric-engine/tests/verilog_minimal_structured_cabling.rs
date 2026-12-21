#![cfg(feature = "verilog")]
//! Minimal structured cabling, verified by analysis (RT-ARCH-809): counts, wiring and cable plant
//! are formulas of COMPUTE_RACKS, checked with the shared tier analysis and the product's
//! validation; wrong designs are rejected. No saved expansion is read.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};
#[path = "support/tier_wiring.rs"]
mod tier_wiring;
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn copied(racks: usize) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = root().join("examples/designs/minimal-structured-cabling");
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(dir.join(file), tmp.path().join(file)).unwrap();
    }
    fs::copy(
        root().join("libraries/devices/minimal_structured_cabling.v"),
        tmp.path().join("lib/minimal_structured_cabling.v"),
    )
    .unwrap();
    fs::copy(
        root().join("specifications/configured/minimal-structured-cabling.json"),
        tmp.path().join("spec.json"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(dir.join("design.json")).unwrap()).unwrap();
    manifest["parameters"]["COMPUTE_RACKS"] = racks.into();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(["spec.json"]);
    fs::write(
        tmp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    tmp
}
#[test]
fn minimal_structured_cabling_satisfies_its_parameter_derived_structure() {
    compare(2);
}
#[test]
fn editable_one_compute_rack_satisfies_its_parameter_derived_structure() {
    compare(1);
}
fn compare(racks: usize) {
    let tmp = if racks == 1 {
        Some(copied(racks))
    } else {
        None
    };
    let path = tmp
        .as_ref()
        .map(|t| t.path().join("design.v"))
        .unwrap_or_else(|| root().join("examples/designs/minimal-structured-cabling/design.v"));
    let native = crate::phys::build(&path)
        .unwrap_or_else(|e| panic!("native minimal structured-cabling: {e:#}"));
    // Authored rack capacity is exact; absent silicon, power and panel ratings stay unknown.
    for rack in &native.fabric.racks {
        assert_eq!(
            native.components[&rack.id].facts["rack_units"].value,
            Some(42)
        );
    }
    for bound in native.components.values() {
        for key in [
            "capacity",
            "width",
            "height",
            "depth",
            "power",
            "gpu_count",
            "core_count",
        ] {
            assert!(
                !bound.facts.contains_key(key),
                "invented {key} in {}",
                bound.specification.id
            );
        }
        if serde_json::to_value(bound.specification.kind).unwrap() == "panel" {
            let panel = serde_json::to_value(&bound.specification.panel).unwrap();
            assert_eq!(panel["signal_model"], "transparent");
            assert!(bound
                .modes
                .values()
                .all(|m| m.rate_bps.is_none() && m.lanes.is_none() && m.generation.is_none()));
        }
    }
    assert!(native
        .link_configurations()
        .values()
        .all(|c| c.rate_bps == Some(25_000_000_000)));
    let f = &native.fabric;
    let mv = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let hosts = racks * 2;
    let leaf_spine = 2 * racks;
    // Cable plant: each host link is patch + trunk + patch through two panels, each leaf-spine
    // link is one direct cable; every cable has two connectors; every compute rack and both leaf
    // racks carry one panel.
    let cables = 3 * hosts + leaf_spine;
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.panels.len(),
            f.connections.len()
        ),
        (hosts, 3, racks + 3, racks + 2, hosts + leaf_spine)
    );
    assert_eq!((mv.cables.len(), f.connectors.len()), (cables, 2 * cables));
    // Wiring: host (rack r, node l) goes to leaf l; the two leaves each carry `racks` uplinks to
    // the one spine; 5 m trunk + 2 x 1 m patches per host link, 10 m leaf-spine.
    fn rule(host_port: &str, leaf: &str) -> bool {
        let node: usize = host_port
            .split("/nodes[")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        leaf.contains(&format!("/leaves[{node}]/"))
    }
    let expect = tier_wiring::Expect {
        hosts,
        switches: BTreeMap::from([("leaf", 2), ("spine", 1)]),
        links: BTreeMap::from([(("host", "leaf"), hosts), (("leaf", "spine"), leaf_spine)]),
        degree: BTreeMap::from([
            (("host", "leaf"), 1),
            (("leaf", "host"), racks),
            (("leaf", "spine"), racks),
            (("spine", "leaf"), 2 * racks),
        ]),
        full_bipartite: BTreeMap::from([(("leaf", "spine"), racks)]),
        radix: BTreeMap::from([("leaf", 32), ("spine", 32)]),
        positions: Some(2),
        length_mm: BTreeMap::from([(("host", "leaf"), 7000), (("leaf", "spine"), 10000)]),
        panels: Some(racks + 2),
        host_rule: Some(rule),
        host_direction: Some(fabric_model::PortDirection::Up),
        ..Default::default()
    };
    tier_wiring::assert_verified("minimal structured cabling", &native.stored, &expect);
    // Every physical cable is a two-connector mate group.
    let mut groups: BTreeMap<String, usize> = BTreeMap::new();
    for c in &f.connectors {
        *groups
            .entry(c.mate_key.clone().expect("every enumerated face is mated"))
            .or_default() += 1;
    }
    assert!(groups.values().all(|n| *n == 2));
    assert_eq!(groups.len(), mv.cables.len());
    for p in &f.panels {
        assert_eq!(
            p.front_ports.as_ref().unwrap(),
            &(0..p.positions)
                .map(|i| format!("{}/f{i}", p.id))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            p.back_ports.as_ref().unwrap(),
            &(0..p.positions)
                .map(|i| format!("{}/b{i}", p.id))
                .collect::<Vec<_>>()
        );
        assert!(p.geometry.is_none() && p.position_3d.is_none() && p.part.is_none());
    }
    assert!(f.computes.iter().all(|c| c.position_3d.is_none()));
    assert!(f.switches.iter().all(|c| c.position_3d.is_none()));
    assert!(f.device_geometry.is_empty());
    assert!(f.computes.iter().all(|d| d.part.is_none()));
    assert!(f.switches.iter().all(|d| d.part.is_none()));
    assert!(f.racks.iter().all(|r| r.part.is_none()));
    assert!(f
        .internal_topology
        .as_ref()
        .is_none_or(|i| i.instances.is_empty()));
    assert_eq!(f.required_reachability_domains.len(), 1);
    let failures = fabric_trust::validate_materialized(f, &mv);
    assert!(failures.is_empty(), "{failures:#?}");
    native.assert_round_trip();
}

#[test]
fn population_outside_source_capacity_rejects() {
    let tmp = copied(3);
    let error = match crate::phys::build(&tmp.path().join("design.v")) {
        Ok(_) => panic!("population outside source capacity must reject"),
        Err(error) => error,
    };
    assert!(
        format!("{error:#}").contains("rt_error_minimal_compute_racks_must_be_one_or_two"),
        "{error:#}"
    );
}
