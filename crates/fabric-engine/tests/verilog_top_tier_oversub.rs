#![cfg(feature = "verilog")]
//! Top-tier ratio example, verified by analysis (RT-ARCH-809): counts, wiring, lengths and the
//! cable plant are formulas of the design's parameters, checked with the shared tier analysis and
//! the product's validation; wrong designs are rejected. No saved expansion is read.
use std::collections::BTreeMap;
use std::path::PathBuf;

#[path = "support/tier_wiring.rs"]
mod tier_wiring;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// Parameters of examples/designs/top-tier-oversub (libraries/devices/top_tier_oversub.v).
const RACKS: usize = 4;
const NODES_PER_RACK: usize = 4;
const LEAVES: usize = 4;
const SPINES: usize = 2;
const UPLINKS_PER_LEAF: usize = 4;
const LEAF_RADIX: usize = 32;
const TRUNK_MM: u64 = 3000;
const PATCH_MM: u64 = 1000;
const UPLINK_MM: u64 = 6000;

/// Node `c` of every rack attaches to leaf `c`.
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

#[test]
fn top_tier_example_satisfies_its_parameter_derived_structure() {
    let compiled = crate::phys::build(&root().join("examples/designs/top-tier-oversub/design.v"))
        .unwrap_or_else(|e| panic!("native top-tier example: {e:#}"));
    let f = &compiled.fabric;
    let hosts = RACKS * NODES_PER_RACK;
    let uplinks = LEAVES * UPLINKS_PER_LEAF;
    let expect = tier_wiring::Expect {
        hosts,
        switches: BTreeMap::from([("leaf", LEAVES), ("spine", SPINES)]),
        links: BTreeMap::from([(("host", "leaf"), hosts), (("leaf", "spine"), uplinks)]),
        degree: BTreeMap::from([
            (("host", "leaf"), 1),
            (("leaf", "host"), hosts / LEAVES),
            (("leaf", "spine"), UPLINKS_PER_LEAF),
            (("spine", "leaf"), uplinks / SPINES),
        ]),
        // Rotated uplinks spread each leaf's uplinks evenly over the spines.
        full_bipartite: BTreeMap::from([(("leaf", "spine"), UPLINKS_PER_LEAF / SPINES)]),
        radix: BTreeMap::from([("leaf", LEAF_RADIX), ("spine", LEAF_RADIX)]),
        // Trunk plus a patch at the compute rack and at the leaf rack.
        length_mm: BTreeMap::from([
            (("host", "leaf"), TRUNK_MM + 2 * PATCH_MM),
            (("leaf", "spine"), UPLINK_MM),
        ]),
        // One panel per compute rack, one per leaf rack.
        panels: Some(RACKS + LEAVES),
        host_rule: Some(rule),
        positions: Some(12),
        host_direction: Some(fabric_model::PortDirection::Up),
        ..Default::default()
    };
    tier_wiring::assert_verified("top-tier-oversub", &compiled.stored, &expect);
    // Cable plant: host links are patch + trunk + patch, uplinks are direct; two connectors each.
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let cables = 3 * hosts + uplinks;
    assert_eq!(view.cables.len(), cables);
    assert_eq!(f.connectors.len(), 2 * cables);
    // Racks: compute racks, leaf racks, one per spine.
    assert_eq!(f.racks.len(), RACKS + LEAVES + SPINES);
    // Authored rack positions (constraints.tcl): compute racks every 600 mm from x = 0, leaf racks
    // continue the row, spine racks sit 2.4 m behind.
    for r in &f.racks {
        let p = r.position_3d.expect("rack position");
        let (x, z) = (p.x * 1000.0, p.z * 1000.0);
        let index: f64 =
            r.id.rsplit('[')
                .next()
                .unwrap()
                .split(']')
                .next()
                .unwrap()
                .parse()
                .unwrap();
        let (ex, ez) = if r.id.contains("/racks[") {
            (index * 600.0, 0.0)
        } else if r.id.contains("/leaves[") {
            ((RACKS as f64 + index) * 600.0, 0.0)
        } else {
            (index * 600.0, 2400.0)
        };
        assert!(
            (x - ex).abs() < 1e-6 && (z - ez).abs() < 1e-6,
            "{} at {x},{z}",
            r.id
        );
    }
    assert!(f.device_geometry.is_empty());
    assert!(f
        .computes
        .iter()
        .all(|c| c.part.is_none() && c.position_3d.is_none()));
    compiled.assert_round_trip();
}
