#![allow(deprecated)]
//! End-to-end testing scenarios exercising the full pipeline:
//! Native Verilog project → FabricDef → graph / reconcile / chaos.

use std::path::Path;
use std::sync::Once;

use fabric_analysis::{cable_bridges, CableGraph, FailureSimulator};
use fabric_chaos::config::{ChaosConfig, TechnicianConfig};
use fabric_chaos::engine::ChaosEngine;
use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata, VertexId};
use fabric_model::FabricDef;
use fabric_reconcile::{fabric_to_observed, reconcile, Diff, Evidence, Lens, ReconcileOptions};
use tempfile::TempDir;

mod support;

static SET_CWD: Once = Once::new();

fn ensure_workspace_root() {
    SET_CWD.call_once(|| {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let workspace_root = Path::new(manifest_dir).parent().unwrap().parent().unwrap();
        std::env::set_current_dir(workspace_root).unwrap();
    });
}

fn fabric_from_native(name: &str) -> FabricDef {
    ensure_workspace_root();
    support::native_fabric(name)
}

/// Expected vertex count: port vertices + crossbar vertices.
/// Each switch with 2+ ports adds one crossbar super node vertex.
/// Compute nodes with NVLink ports also get a crossbar vertex.
fn expected_vertices(fabric: &FabricDef) -> u64 {
    let port_vertices = fabric.count_vertices();

    let mut crossbar_vertices: u64 = 0;
    for sw in &fabric.switches {
        if sw.num_ports >= 2 {
            crossbar_vertices += 1;
        }
    }
    for group in &fabric.groups {
        for sw in &group.switches {
            if sw.num_ports >= 2 {
                crossbar_vertices += 1;
            }
        }
        for comp in &group.computes {
            if comp.num_nvlink_ports > 0 {
                let total_ports = comp.ports.len() + comp.nvlink_ports.len();
                if total_ports >= 2 {
                    crossbar_vertices += 1;
                }
            }
        }
    }
    for comp in &fabric.computes {
        if comp.num_nvlink_ports > 0 {
            let total_ports = comp.ports.len() + comp.nvlink_ports.len();
            if total_ports >= 2 {
                crossbar_vertices += 1;
            }
        }
    }
    port_vertices + crossbar_vertices
}

fn build_graph(fabric: &FabricDef) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let output_path = dir.path().join("test.graph");

    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };

    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        &output_path,
        metadata,
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        fabric,
        fabric_engine::native_reachability_scope_contract(fabric).unwrap(),
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();

    let graph = FabricGraph::open(&output_path).unwrap();
    (dir, graph)
}

/// NVLink is the role of a link whose two ends are declared NVLink terminals
/// of the desired fabric; medium and connector labels never decide it.
fn is_internal_nvlink(
    nvlink: &std::collections::HashSet<&str>,
    link: &fabric_reconcile::ObservedLink,
) -> bool {
    nvlink.contains(link.src_port.as_str()) && nvlink.contains(link.dst_port.as_str())
}

fn first_external_link_index(
    fabric: &FabricDef,
    observed: &fabric_reconcile::ObservedTopology,
) -> Option<usize> {
    let nvlink = fabric.nvlink_port_paths();
    observed
        .links
        .iter()
        .position(|link| !is_internal_nvlink(&nvlink, link))
}

// ============================================================================
// Scenario 1: Greenfield Deployment — Zero Drift
// ============================================================================

#[test]
fn test_greenfield_zero_drift_clos() {
    let fabric = fabric_from_native("clos");
    let evidence = Evidence::synthetic_now("e2e-test");
    let observed = fabric_to_observed(&fabric, evidence).expect("exact expanded ownership");

    let plan = reconcile(
        &fabric,
        &observed,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );

    assert_eq!(
        plan.diffs.len(),
        0,
        "Greenfield CLOS should have zero drift, got {} diffs: {:?}",
        plan.diffs.len(),
        plan.diffs.iter().take(3).collect::<Vec<_>>()
    );
    assert_eq!(plan.summary.missing, 0);
    assert_eq!(plan.summary.unexpected, 0);
    assert_eq!(plan.summary.conflicts, 0);
    assert!(plan.summary.matched > 0, "Should have matched links");
}

#[test]
fn test_greenfield_zero_drift_enterprise() {
    let fabric = fabric_from_native("enterprise-240kw");
    let evidence = Evidence::synthetic_now("e2e-test");
    let observed = fabric_to_observed(&fabric, evidence).expect("exact expanded ownership");

    let plan = reconcile(
        &fabric,
        &observed,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );

    assert_eq!(
        plan.diffs.len(),
        0,
        "Enterprise greenfield should have zero drift"
    );
    assert!(plan.summary.matched > 0);
}

#[test]
fn test_greenfield_zero_drift_edge() {
    let fabric = fabric_from_native("edge-modular-90kw");
    let evidence = Evidence::synthetic_now("e2e-test");
    let observed = fabric_to_observed(&fabric, evidence).expect("exact expanded ownership");

    let plan = reconcile(
        &fabric,
        &observed,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );

    assert_eq!(
        plan.diffs.len(),
        0,
        "Edge greenfield should have zero drift"
    );
    assert!(plan.summary.matched > 0);
}

// ============================================================================
// Scenario 2: Brownfield Drift Detection
// ============================================================================

#[test]
fn test_brownfield_drift_missing_links() {
    let fabric = fabric_from_native("clos");
    let evidence = Evidence::synthetic_now("e2e-test");
    let mut observed = fabric_to_observed(&fabric, evidence).expect("exact expanded ownership");

    // Remove 3 external links from observed; the default reconcile scope
    // ignores links between declared NVLink terminals.
    let nvlink = fabric.nvlink_port_paths();
    let remove_indices = observed
        .links
        .iter()
        .enumerate()
        .filter(|(_, link)| !is_internal_nvlink(&nvlink, link))
        .take(3)
        .map(|(idx, _)| idx)
        .collect::<Vec<_>>();
    let links_to_remove = remove_indices.len();
    assert!(links_to_remove > 0, "Need external links to test");
    for idx in remove_indices.into_iter().rev() {
        observed.links.remove(idx);
    }

    let plan = reconcile(
        &fabric,
        &observed,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );

    // Should detect exactly the removed links as Missing
    assert_eq!(
        plan.summary.missing, links_to_remove,
        "Expected {} missing diffs, got {}",
        links_to_remove, plan.summary.missing
    );
    assert_eq!(
        plan.summary.unexpected, 0,
        "Should have no unexpected diffs"
    );

    // Verify all diffs are Missing variant
    let missing_count = plan
        .diffs
        .iter()
        .filter(|d| matches!(d, Diff::Missing { .. }))
        .count();
    assert_eq!(missing_count, links_to_remove);
}

#[test]
fn test_brownfield_all_links_missing() {
    let fabric = fabric_from_native("clos");
    let evidence = Evidence::synthetic_now("e2e-test");
    let mut observed = fabric_to_observed(&fabric, evidence).expect("exact expanded ownership");

    let baseline_plan = reconcile(
        &fabric,
        &observed,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );
    let desired_external_link_count = baseline_plan.summary.total_desired;
    assert!(
        desired_external_link_count > 0,
        "Need desired external links to test"
    );

    // Remove all links
    observed.links.clear();

    let plan = reconcile(
        &fabric,
        &observed,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );

    assert_eq!(
        plan.summary.missing, desired_external_link_count,
        "All {} desired external links should be missing",
        desired_external_link_count
    );
    assert_eq!(plan.summary.matched, 0, "No links should match");
}

// ============================================================================
// Scenario 3: Wrong Cable Detection
// ============================================================================

#[test]
fn test_wrong_cable_produces_unexpected_and_missing() {
    let fabric = fabric_from_native("clos");
    let evidence = Evidence::synthetic_now("e2e-test");
    let mut observed =
        fabric_to_observed(&fabric, evidence.clone()).expect("exact expanded ownership");

    let link_idx =
        first_external_link_index(&fabric, &observed).expect("Need an external link to test swap");

    // Swap endpoints of an external fabric link to simulate a wrong cable.
    let original_dst_device = observed.links[link_idx].dst_device.clone();
    let original_dst_port = observed.links[link_idx].dst_port.clone();
    observed.links[link_idx].dst_device = "bogus-device".to_string();
    observed.links[link_idx].dst_port = "p99".to_string();

    let plan = reconcile(
        &fabric,
        &observed,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );

    // The swapped link should show up as Missing (desired not found in observed)
    // and the bogus link as Unexpected (observed not in desired)
    assert!(
        plan.summary.missing >= 1,
        "Swapped cable should create at least 1 missing diff, got {}",
        plan.summary.missing
    );
    assert!(
        plan.summary.unexpected >= 1,
        "Bogus endpoint should create at least 1 unexpected diff, got {}",
        plan.summary.unexpected
    );

    // Restore for sanity
    let _ = (original_dst_device, original_dst_port);
}

// ============================================================================
// Scenario 4: Graph Construction Roundtrip
// ============================================================================

#[test]
fn test_graph_roundtrip_clos() {
    let fabric = fabric_from_native("clos");

    let exp_v = expected_vertices(&fabric);
    assert!(exp_v > 0, "Fabric should have vertices");

    let (_dir, graph) = build_graph(&fabric);

    assert_eq!(
        graph.num_vertices() as u64,
        exp_v,
        "Graph vertex count should match expected_vertices"
    );

    let graph_edges = graph.num_edges();
    assert!(graph_edges > 0, "Graph should have edges");
}

#[test]
fn test_graph_roundtrip_enterprise() {
    let fabric = fabric_from_native("enterprise-240kw");

    let exp_v = expected_vertices(&fabric);
    assert!(exp_v > 0);

    let (_dir, graph) = build_graph(&fabric);

    assert_eq!(graph.num_vertices() as u64, exp_v);
    assert!(graph.num_edges() > 0);
}

// ============================================================================
// Scenario 5: Failure Simulation — Bridge Detection
// ============================================================================

#[test]
fn test_bridge_detection_and_failure_sim() {
    let fabric = fabric_from_native("clos");
    let (_dir, graph) = build_graph(&fabric);

    // Cable bridges: cables or internal links whose loss disconnects the
    // graph, counted once per cable however many strands it has.
    let cables = CableGraph::new(&graph).expect("typed cable evidence");
    let bridge_list = cable_bridges(&cables);
    println!(
        "CLOS topology: {} vertices, {} edges, {} cable bridges",
        graph.num_vertices(),
        graph.num_edges(),
        bridge_list.len()
    );
    for bridge in &bridge_list {
        assert!(!bridge.label.is_empty(), "cable bridge without a label");
    }

    // Verify the failure simulator API works end-to-end
    let sim = FailureSimulator::new(&graph).unwrap();

    // Simulate a vertex failure to verify the API works
    let result = sim.simulate_vertex_failure(VertexId(0));
    println!(
        "Vertex 0 failure: {} isolated, {} lost pairs, {} → {} components, partition={}",
        result.isolated_vertices,
        result.lost_pairs,
        result.original_components,
        result.resulting_components,
        result.causes_partition,
    );
}

// ============================================================================
// Scenario 6: Chaos Engine Determinism
// ============================================================================

#[test]
fn test_chaos_determinism_50_ticks() {
    let fabric = fabric_from_native("clos");

    let seed = 12345u64;
    let config = ChaosConfig {
        event_probability: 0.2,
        intensity: 1.5,
        ..Default::default()
    };
    let tech = TechnicianConfig::default();

    let mut engine1 = ChaosEngine::new(fabric.clone(), config.clone(), tech.clone(), seed)
        .expect("exact chaos seed projection");
    let mut engine2 =
        ChaosEngine::new(fabric, config, tech, seed).expect("exact chaos seed projection");

    for tick in 0..50 {
        let r1 = engine1.tick();
        let r2 = engine2.tick();

        assert_eq!(r1.tick, r2.tick, "Tick number mismatch at tick {}", tick);
        assert_eq!(
            r1.chaos_events.len(),
            r2.chaos_events.len(),
            "Chaos event count mismatch at tick {}",
            tick
        );
        assert_eq!(
            r1.new_tickets.len(),
            r2.new_tickets.len(),
            "Ticket count mismatch at tick {}",
            tick
        );
    }
}

// ============================================================================
// Scenario 7: Reconcile After Chaos
// ============================================================================

#[test]
fn test_reconcile_after_chaos() {
    let fabric = fabric_from_native("clos");

    // First verify zero drift before chaos
    let pre_evidence = Evidence::synthetic_now("pre-chaos");
    let pre_observed = fabric_to_observed(&fabric, pre_evidence).expect("exact expanded ownership");
    let pre_plan = reconcile(
        &fabric,
        &pre_observed,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );
    assert_eq!(pre_plan.diffs.len(), 0, "Should start with zero drift");

    // Run chaos for 30 ticks with high event probability
    let mut engine = ChaosEngine::new(
        fabric.clone(),
        ChaosConfig {
            event_probability: 0.3,
            intensity: 2.0,
            ..Default::default()
        },
        TechnicianConfig {
            error_rate: 0.0, // No botched repairs for deterministic test
            ..Default::default()
        },
        42,
    )
    .expect("exact chaos seed projection");

    let mut total_chaos_events = 0;
    for _ in 0..30 {
        let result = engine.tick();
        total_chaos_events += result.chaos_events.len();
    }

    // After chaos, reconcile the mutated observed state
    let post_plan = reconcile(
        &fabric,
        engine.observed(),
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );

    // With high chaos rate over 30 ticks, expect some drift
    if total_chaos_events > 0 {
        let total_diffs =
            post_plan.summary.missing + post_plan.summary.unexpected + post_plan.summary.conflicts;

        println!(
            "After 30 chaos ticks: {} events, {} total diffs (missing={}, unexpected={}, conflicts={})",
            total_chaos_events,
            total_diffs,
            post_plan.summary.missing,
            post_plan.summary.unexpected,
            post_plan.summary.conflicts,
        );

        // Chaos should have introduced some drift
        assert!(
            total_diffs > 0,
            "Chaos events occurred ({}) but no drift detected",
            total_chaos_events
        );
    }
}
