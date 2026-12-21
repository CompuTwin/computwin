#![cfg(feature = "verilog")]

//! Engine-owned multi-plane GraphIR integration tests.
//!
//! Exercises public multi-plane examples through the full graph build → analysis pipeline. The
//! native designs are built from their example projects and verified by analysis (RT-ARCH-809): the
//! population, wiring and graph cardinality are formulas of each design's parameters
//! (`support/fam5_topologies.rs`), the graph keeps the planes isolated, and each check rejects
//! deliberately wrong designs.

#[path = "support/fam5_graph.rs"]
mod fam5_graph;
#[path = "support/fam5_topologies.rs"]
mod fam5_topologies;

use std::collections::HashSet;

use fabric_model::FabricDef;
use fam5_graph as g;
use fam5_topologies::*;

const TRAINING: &str = "examples/designs/onboarding-ai-training";
const PLANES: &str = "examples/designs/onboarding-four-planes";

fn four_plane_rows() -> usize {
    design_parameters(PLANES)["ROWS"] as usize
}

fn connector_ids_are_unique(f: &FabricDef) -> bool {
    let mut seen = HashSet::new();
    f.connectors.iter().all(|c| seen.insert(c.id.clone()))
}

// ═══════════════════════════════════════════════════════════════════
// Complex Training Fixture
// ═══════════════════════════════════════════════════════════════════

#[test]
fn test_complex_training_expands() {
    let fabric = g::compile(TRAINING);
    let spec = complex_training_spec();
    // Populations and cables from GPU_BUDGET: budget / 64 racks of eight computers.
    let budget = design_parameters(TRAINING)["GPU_BUDGET"] as usize;
    assert_eq!(fabric.computes.len(), budget / 64 * 8);
    assert_eq!(fabric.computes.len(), spec.computes);
    let switches: usize = spec.tiers.iter().map(|t| t.1).sum();
    assert_eq!(fabric.switches.len(), switches);
    let cables: usize = spec.classes.iter().map(|c| c.2).sum();
    assert_eq!(fabric.connections.len(), cables);
    assert_eq!(spec.violations(&fabric), Vec::<String>::new());
}

#[test]
fn test_complex_training_graph_builds() {
    let fabric = g::compile(TRAINING);
    let spec = complex_training_spec();
    let lowered = g::lower(&fabric).unwrap();
    // One vertex per port, per crossbar and per NVLink incidence; one edge per cable lane, crossbar
    // port and incidence.
    let switch_ports: usize = spec.tiers.iter().map(|t| t.1 * t.2).sum();
    let switches: usize = spec.tiers.iter().map(|t| t.1).sum();
    let incidences: usize = spec
        .tiers
        .iter()
        .filter(|t| t.0 == "nvlink")
        .map(|t| t.1 * t.2)
        .sum();
    let lanes: usize = spec.classes.iter().map(|c| c.2 * usize::from(c.3)).sum();
    assert_eq!(
        lowered.graph.num_vertices() as usize,
        spec.computes * spec.compute_ports + switch_ports + switches + incidences
    );
    assert_eq!(
        lowered.graph.num_edges() as usize,
        lanes + switch_ports + incidences
    );
    // Four isolated planes, each reaching one port of every computer.
    assert_eq!(
        g::plane_violations(&fabric, &lowered.graph, spec.planes, spec.computes),
        Vec::<String>::new()
    );
    assert_eq!(g::graph_violations(&fabric), Vec::<String>::new());
}

#[test]
fn test_complex_training_zero_drift() {
    let fabric = g::compile(TRAINING);
    let (diffs, matched) = g::drift(&fabric).unwrap();
    assert_eq!(
        diffs, 0,
        "greenfield should have zero drift, got {diffs} diffs"
    );
    assert_eq!(matched, fabric.connections.len());
}

#[test]
fn test_complex_training_connector_ids_unique() {
    let fabric = g::compile(TRAINING);
    assert!(
        connector_ids_are_unique(&fabric),
        "complex training topology has duplicate connector IDs"
    );
    // Every mate key joins exactly two connectors, and so no connector is orphaned.
    assert_eq!(g::model_violations(&fabric), Vec::<String>::new());
    // A duplicated connector is caught.
    let mut copy = fabric.clone();
    let first = copy.connectors[0].clone();
    copy.connectors.push(first);
    assert!(!connector_ids_are_unique(&copy));
    assert!(!g::model_violations(&copy).is_empty());
}

#[test]
fn analysis_rejects_wrong_complex_training_designs() {
    let fabric = g::compile(TRAINING);
    let spec = complex_training_spec();
    let mutations = tiered_mutations();
    g::assert_rejects(&fabric, &|m| spec.violations(m), &g::refs(&mutations));
}

// ═══════════════════════════════════════════════════════════════════
// Auto-Planes Fixture
// ═══════════════════════════════════════════════════════════════════

#[test]
fn test_auto_planes_expands() {
    let fabric = g::compile(PLANES);
    let rows = four_plane_rows();
    // ROWS rows of eight computers with one NIC per plane; four planes of one leaf per row and one
    // spine; every computer reaches its plane's leaf and every leaf its plane's spine.
    assert_eq!(fabric.computes.len(), rows * 8);
    assert_eq!(fabric.switches.len(), 4 * rows + 4);
    assert_eq!(fabric.connections.len(), rows * 8 * 4 + rows * 4 * 8);
    let expected = four_planes(rows);
    assert_eq!(
        g::link_violations(&fabric, &expected.links),
        Vec::<String>::new()
    );
    assert_eq!(expected.violations(&fabric), Vec::<String>::new());
}

#[test]
fn test_auto_planes_graph_builds() {
    let fabric = g::compile(PLANES);
    let rows = four_plane_rows();
    let lowered = g::lower(&fabric).unwrap();
    // 4 NIC ports per computer, 32 ports and a crossbar per switch; 8 lanes per cable.
    let switches = 4 * rows + 4;
    assert_eq!(
        lowered.graph.num_vertices() as usize,
        rows * 8 * 4 + switches * (32 + 1)
    );
    assert_eq!(
        lowered.graph.num_edges() as usize,
        (rows * 8 * 4 + rows * 4 * 8) * 8 + switches * 32
    );
    // Shortest paths: 4 edges between NICs of one plane in a row, 10 across rows, and the planes
    // are isolated from one another.
    let expected = four_planes(rows);
    assert_eq!(
        g::distance_violations(&lowered.graph, &expected.distances),
        Vec::<String>::new()
    );
    assert_eq!(
        g::plane_violations(&fabric, &lowered.graph, 4, rows * 8),
        Vec::<String>::new()
    );
}

#[test]
fn test_auto_planes_zero_drift() {
    let fabric = g::compile(PLANES);
    let (diffs, matched) = g::drift(&fabric).unwrap();
    assert_eq!(
        diffs, 0,
        "greenfield should have zero drift, got {diffs} diffs"
    );
    assert_eq!(matched, fabric.connections.len());
}

#[test]
fn test_auto_planes_connector_ids_unique() {
    let fabric = g::compile(PLANES);
    assert!(
        connector_ids_are_unique(&fabric),
        "auto-planes topology has duplicate connector IDs"
    );
    assert_eq!(g::model_violations(&fabric), Vec::<String>::new());
    // Two connectors per cable, each mate key shared by exactly one pair.
    assert_eq!(fabric.connectors.len(), 2 * fabric.connections.len());
}

#[test]
fn analysis_rejects_wrong_auto_plane_designs() {
    let fabric = g::compile(PLANES);
    let expected = four_planes(four_plane_rows());
    let mutations = g::standard_mutations();
    g::assert_rejects(&fabric, &|m| expected.violations(m), &g::refs(&mutations));
    g::assert_rejects(
        &fabric,
        &|m| expected.violations(m),
        &[
            ("a cable moved to another port", &g::moved_port),
            // A NIC wired to the leaf of another plane merges two planes.
            ("a NIC on another plane's leaf", &|m: &mut FabricDef| {
                let nic0 = m
                    .connections
                    .iter()
                    .position(|c| {
                        c.src_path.ends_with("/nic0")
                            && c.src_path.contains("racks[0]/rack/nodes[0]")
                    })
                    .unwrap();
                m.connections[nic0].dst_path = m.connections[nic0]
                    .dst_path
                    .replace("planes[0]", "planes[1]");
            }),
        ],
    );
}
