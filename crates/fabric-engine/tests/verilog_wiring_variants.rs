#![cfg(feature = "verilog")]
//! Wiring variants (dual-row leaf, fixed permutation, dedicated spine hall), verified by analysis
//! (RT-ARCH-809). Each design's counts, host attachment, rotated uplink ports, cable lengths and
//! cable plant are formulas of its HDL parameters, checked with the shared tier analysis and the
//! product's validation; wrong designs are rejected. No saved expansion is read.
use std::collections::BTreeMap;
use std::path::PathBuf;

#[path = "support/tier_wiring.rs"]
mod tier_wiring;
use tier_wiring::{Expect, Rotated};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The numbers one variant's HDL fixes.
struct Variant {
    project: &'static str,
    hosts: usize,
    leaves: usize,
    spines: usize,
    /// Uplinks per leaf, leaf radix and spine radix.
    uplinks: usize,
    leaf_radix: usize,
    spine_radix: usize,
    /// Trunk length plus two 1 m patches / the uplink length.
    host_mm: u64,
    uplink_mm: u64,
    /// Compute racks (each with one panel) and the number of racks in all.
    compute_racks: usize,
    host_rule: fn(&str, &str) -> bool,
    leaf_paths: fn(usize) -> String,
    spine_path: fn(usize) -> String,
}

fn node_of(host_port: &str) -> usize {
    host_port
        .split("/nodes[")
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}
fn rack_of(host_port: &str) -> usize {
    host_port
        .split("/racks[")
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}
fn row_of(path: &str) -> &str {
    tier_wiring::scope(path, "rows[").unwrap()
}

/// `rt_small_dc_hall`: a host of row `r` attaches to the row's leaf `(rack * 4 + node) % 2`.
fn dual_row_rule(host: &str, leaf: &str) -> bool {
    row_of(host) == row_of(leaf)
        && leaf.contains(&format!(
            "/leaves[{}]/",
            (rack_of(host) * 4 + node_of(host)) % 2
        ))
}
/// `rt_variant_dedicated_compute_row`: host `c = rack * 4 + node` attaches to leaf `c % 4`.
fn dedicated_rule(host: &str, leaf: &str) -> bool {
    leaf.contains(&format!(
        "/leaves[{}]/",
        (rack_of(host) * 4 + node_of(host)) % 4
    ))
}
/// `rt_variant_permuted_row`: host `c` attaches to leaf `nibble(PERMUTATION, c) % 2`.
fn permuted_rule(host: &str, leaf: &str) -> bool {
    const PERMUTATION: u64 = 0x69c1_a5e3_8f4b_0d27;
    let c = rack_of(host) * 4 + node_of(host);
    leaf.contains(&format!(
        "/leaves[{}]/",
        ((PERMUTATION >> (4 * c)) & 15) % 2
    ))
}

fn check(v: &Variant) {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let entry = root().join(format!("examples/designs/{}/design.v", v.project));
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|e| panic!("native {} must compile: {e:#}", v.project));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    let f = &fabric;
    let uplinks = v.leaves * v.uplinks;
    let expect = Expect {
        hosts: v.hosts,
        switches: BTreeMap::from([("leaf", v.leaves), ("spine", v.spines)]),
        links: BTreeMap::from([(("host", "leaf"), v.hosts), (("leaf", "spine"), uplinks)]),
        degree: BTreeMap::from([
            (("host", "leaf"), 1),
            (("leaf", "host"), v.hosts / v.leaves),
            (("leaf", "spine"), v.uplinks),
            (("spine", "leaf"), uplinks / v.spines),
        ]),
        // Rotated uplinks spread every leaf evenly over the spines.
        full_bipartite: BTreeMap::from([(("leaf", "spine"), v.uplinks / v.spines)]),
        radix: BTreeMap::from([("leaf", v.leaf_radix), ("spine", v.spine_radix)]),
        positions: Some(2),
        length_mm: BTreeMap::from([
            (("host", "leaf"), v.host_mm),
            (("leaf", "spine"), v.uplink_mm),
        ]),
        // One panel per compute rack and per leaf rack.
        panels: Some(v.compute_racks + v.leaves),
        host_rule: Some(v.host_rule),
        host_direction: Some(fabric_model::PortDirection::Up),
        ..Default::default()
    };
    let rotated = Rotated {
        leaves: (0..v.leaves).map(v.leaf_paths).collect(),
        spines: (0..v.spines).map(v.spine_path).collect(),
        uplinks: v.uplinks,
        leaf_base: v.leaf_radix / 2,
    };
    // Structure, exact rotated uplink ports and every generic wrong design (removed link,
    // swapped endpoints, wrong role, missing port) rejected.
    tier_wiring::assert_verified_with(v.project, &stored, &expect, &|f| {
        tier_wiring::rotated_violations(f, &rotated)
    });
    // Racks: compute racks, one leaf rack per leaf, one per spine.
    assert_eq!(f.racks.len(), v.compute_racks + v.leaves + v.spines);
    // Cable plant: host links are patch + trunk + patch, uplinks are direct; two connectors each.
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let cables = 3 * v.hosts + uplinks;
    assert_eq!(view.cables.len(), cables);
    assert_eq!(f.connectors.len(), 2 * cables);
    assert!(f.device_geometry.is_empty());
    assert!(fabric_trust::validate_materialized(f, &view).is_empty());
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &entry,
        replay_dir.path(),
        ConstraintMode::Strict,
        &built.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, built.seal.model_id);
    assert_eq!(replayed.sha256, built.seal.sha256);
}

#[test]
fn dual_row_leaf_satisfies_its_parameter_derived_structure() {
    check(&Variant {
        project: "dual-row-leaf",
        hosts: 32,
        leaves: 4,
        spines: 2,
        uplinks: 8,
        leaf_radix: 32,
        spine_radix: 32,
        host_mm: 4000,
        uplink_mm: 30000,
        compute_racks: 8,
        host_rule: dual_row_rule,
        leaf_paths: |l| format!("DC/HALL/rows[{}]/row/leaves[{}]/rack/leaf", l / 2, l % 2),
        spine_path: |s| format!("DC/HALL/spine_row/spines[{s}]/rack/spine"),
    });
}

#[test]
fn fixed_permutation_satisfies_its_parameter_derived_structure() {
    check(&Variant {
        project: "permuted-breakout",
        hosts: 16,
        leaves: 2,
        spines: 1,
        uplinks: 8,
        leaf_radix: 24,
        spine_radix: 32,
        host_mm: 3500,
        uplink_mm: 10000,
        compute_racks: 4,
        host_rule: permuted_rule,
        leaf_paths: |l| format!("DC/HALL/rows[0]/row/leaves[{l}]/rack/leaf"),
        spine_path: |s| format!("DC/HALL/spine_row/spines[{s}]/rack/spine"),
    });
}

#[test]
fn dedicated_spine_hall_satisfies_its_parameter_derived_structure() {
    check(&Variant {
        project: "dedicated-spine-hall",
        hosts: 32,
        leaves: 4,
        spines: 2,
        uplinks: 8,
        leaf_radix: 32,
        spine_radix: 32,
        host_mm: 4000,
        uplink_mm: 30000,
        compute_racks: 8,
        host_rule: dedicated_rule,
        leaf_paths: |l| format!("DC/halls[0]/compute/hall/rows[0]/row/leaves[{l}]/rack/leaf"),
        spine_path: |s| format!("DC/halls[1]/spine/hall/spine_row/spines[{s}]/rack/spine"),
    });
}
