//! RT-ARCH-054 box 2: every packet-simulation aggregate states its exact
//! statistics window and reachability domain, and the stated window is the one
//! its counters actually cover.
use std::collections::BTreeMap;
use std::sync::Arc;

use fabric_graph::TopologyMetadata;
use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder};
use fabric_sim::engine::{RoutingMode, SimEngine};
use fabric_sim::machines::UnifiedSm;
use fabric_sim::scenarios::IncastScenario;
use fabric_sim::stats::{
    aggregate_by_placement, aggregate_by_tier, aggregate_unattested_by_placement,
    aggregate_unattested_by_tier, AggregateScope, LinkModel, PacketDomain, Routing, StatFields,
    TickWindow,
};
use tempfile::TempDir;

use crate::support;

const WINDOW: TickWindow = TickWindow {
    start: 10,
    stop: 30,
};

fn graph() -> (TempDir, Arc<FabricGraph>) {
    let fabric = support::native_fabric("onboarding-leaf-spine");
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("fixture.graph");
    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        &path,
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        &fabric,
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = Arc::new(FabricGraph::open(&path).unwrap());
    (dir, graph)
}

fn engine(graph: &Arc<FabricGraph>) -> SimEngine<UnifiedSm> {
    let mut engine =
        SimEngine::new(Arc::clone(graph), UnifiedSm::new(), RoutingMode::FatTree).unwrap();
    IncastScenario {
        num_senders: 6,
        send_interval: 1,
        duration_ticks: 40,
        ..Default::default()
    }
    .configure(&mut engine)
    .unwrap();
    engine
}

/// The engine after `WINDOW`: warmed up, reset at the window start.
fn windowed(graph: &Arc<FabricGraph>) -> SimEngine<UnifiedSm> {
    let mut engine = engine(graph);
    engine.run(WINDOW.start);
    engine.reset_statistics();
    engine.run(WINDOW.stop - WINDOW.start);
    engine
}

/// Per-vertex generated/forwarded/dropped counters of an un-reset run.
fn cumulative(graph: &Arc<FabricGraph>, ticks: u64) -> Vec<[u64; 3]> {
    let mut engine = engine(graph);
    engine.run(ticks);
    engine
        .stats()
        .iter()
        .map(|s| {
            [
                s.packets_generated(),
                s.packets_forwarded(),
                s.packets_dropped(),
            ]
        })
        .collect()
}

fn expected_domain(graph: &FabricGraph) -> PacketDomain {
    PacketDomain {
        kind: "whole-graph".to_string(),
        reachability_scope: "domains:1".to_string(),
        vertices: graph.num_vertices(),
        routing: Routing::FatTree,
        link_model: LinkModel::UnitCapacity,
    }
}

#[test]
fn tier_and_rack_aggregates_state_the_engine_window_and_domain() {
    // Rack aggregation is placement aggregation: the typed Rack, else the
    // owning device (RT-ARCH-756). The name is pinned by the PRD trace.
    let (_dir, graph) = graph();
    let engine = windowed(&graph);
    let scope = AggregateScope::of_engine(&engine).expect("engine scope");
    assert_eq!(scope.window(), Some(WINDOW));
    assert_eq!(scope.domain(), &expected_domain(&graph));

    let tiers = aggregate_by_tier(&engine).expect("tier aggregates");
    let racks = aggregate_by_placement(&engine).expect("placement aggregates");
    assert!(!tiers.is_empty() && !racks.is_empty());
    for tier in &tiers {
        assert_eq!(tier.window, Some(WINDOW), "tier {} window", tier.tier);
        assert_eq!(
            tier.domain,
            expected_domain(&graph),
            "tier {} domain",
            tier.tier
        );
    }
    for rack in &racks {
        assert_eq!(
            rack.window,
            Some(WINDOW),
            "placement {} window",
            rack.placement_label
        );
        assert_eq!(
            rack.domain,
            expected_domain(&graph),
            "placement {} domain",
            rack.placement_label
        );
    }

    // The stated window is the window the counters cover: totals equal the
    // difference of un-reset cumulative counters at the window edges.
    let before = cumulative(&graph, WINDOW.start);
    let after = cumulative(&graph, WINDOW.stop);
    let mut expected = [0u64; 3];
    for (b, a) in before.iter().zip(&after) {
        for field in 0..3 {
            expected[field] += a[field] - b[field];
        }
    }
    let tier_totals = tiers.iter().fold([0u64; 3], |acc, t| {
        [
            acc[0] + t.total_packets_generated,
            acc[1] + t.total_packets_forwarded,
            acc[2] + t.total_packets_dropped,
        ]
    });
    let rack_totals = racks.iter().fold([0u64; 3], |acc, r| {
        [
            acc[0] + r.total_packets_generated,
            acc[1] + r.total_packets_forwarded,
            acc[2] + r.total_packets_dropped,
        ]
    });
    assert!(
        expected[0] > 0,
        "fixture must generate traffic in the window"
    );
    assert_eq!(tier_totals, expected);
    assert_eq!(rack_totals, expected);
}

/// RT-ARCH-171: a window is never a caller label. Engine aggregates state
/// exactly `[statistics_start_tick, tick)` and follow further execution; the
/// same counters supplied by a caller state no window at all, and an
/// `AggregateScope` cannot be built with a chosen window (see its
/// `compile_fail` doctest).
#[test]
fn explicit_window_label_cannot_restate_engine_statistics() {
    let (_dir, graph) = graph();
    let mut engine = windowed(&graph);
    let stats = engine.stats().to_vec();
    let attested = aggregate_by_tier(&engine).unwrap();
    let unattested = aggregate_unattested_by_tier(&graph, RoutingMode::FatTree, &stats).unwrap();
    assert_eq!(attested.len(), unattested.len());
    for (engine_tier, caller_tier) in attested.iter().zip(&unattested) {
        assert_eq!(engine_tier.window, Some(WINDOW));
        assert_eq!(
            caller_tier.window, None,
            "caller statistics attest no window"
        );
        assert_eq!(caller_tier.domain, expected_domain(&graph));
        assert_eq!(
            (
                &caller_tier.tier,
                caller_tier.total_packets_generated,
                caller_tier.total_packets_forwarded,
                caller_tier.total_packets_dropped
            ),
            (
                &engine_tier.tier,
                engine_tier.total_packets_generated,
                engine_tier.total_packets_forwarded,
                engine_tier.total_packets_dropped
            )
        );
    }
    for rack in aggregate_unattested_by_placement(&graph, RoutingMode::FatTree, &stats).unwrap() {
        assert_eq!(rack.window, None);
    }
    // Further execution without a reset extends the stated window exactly.
    engine.run(5);
    let extended = TickWindow {
        start: WINDOW.start,
        stop: WINDOW.stop + 5,
    };
    assert!(aggregate_by_tier(&engine)
        .unwrap()
        .iter()
        .all(|tier| tier.window == Some(extended)));
    assert!(aggregate_by_placement(&engine)
        .unwrap()
        .iter()
        .all(|rack| rack.window == Some(extended)));
    // A reset restarts it at the current tick.
    engine.reset_statistics();
    let empty = TickWindow {
        start: extended.stop,
        stop: extended.stop,
    };
    assert!(aggregate_by_tier(&engine)
        .unwrap()
        .iter()
        .all(|tier| tier.window == Some(empty)));
}

#[test]
fn unattested_aggregates_check_statistics_cardinality() {
    let (_dir, graph) = graph();
    let engine = windowed(&graph);
    let stats = engine.stats();
    assert!(
        aggregate_unattested_by_tier(&graph, RoutingMode::FatTree, &stats[..stats.len() - 1])
            .is_err()
    );
    assert!(aggregate_unattested_by_placement(
        &graph,
        RoutingMode::FatTree,
        &stats[..stats.len() - 1]
    )
    .is_err());
}

/// The viewer's `/api/sim/v1/aggregate` entries state the same window and domain.
#[cfg(feature = "viewer")]
#[test]
fn viewer_aggregate_entries_state_window_and_domain() {
    let (_dir, graph) = graph();
    let engine = windowed(&graph);
    let domain = serde_json::to_value(expected_domain(&graph)).unwrap();
    let window = serde_json::to_value(WINDOW).unwrap();
    let mut groups = BTreeMap::new();
    for by in ["tier", "placement"] {
        let grouping: fabric_sim::viewer::AggregateBy =
            serde_json::from_value(serde_json::json!(by)).expect("grouping");
        let entries = fabric_sim::viewer::aggregate_entries(&engine, grouping).expect("entries");
        assert!(!entries.is_empty());
        for entry in entries {
            let value = serde_json::to_value(&entry).unwrap();
            assert_eq!(value["window"], window, "{by} entry {value}");
            assert_eq!(value["domain"], domain, "{by} entry {value}");
            groups.insert((by, value["group"].to_string()), value);
        }
    }
    // An unknown grouping is rejected before aggregation: it does not parse.
    assert!(
        serde_json::from_value::<fabric_sim::viewer::AggregateBy>(serde_json::json!("row"))
            .is_err()
    );
    assert!(groups.keys().any(|(by, _)| *by == "placement"));
    assert!(
        serde_json::from_value::<fabric_sim::viewer::AggregateBy>(serde_json::json!("rack"))
            .is_err(),
        "the grouping is `placement`, not `rack`"
    );
}

/// RT-ARCH-756: a design without typed racks still aggregates by placement
/// (the owning device) and its runs are judged reproducible.
#[test]
fn rackless_designs_produce_a_reproducible_run_record() {
    use fabric_sim::run::{decide, execute, PacketRunPolicy, Verdict};
    let (_dir, graph) = support::native_graph("minimal-leaf-spine");
    assert!(
        graph
            .hierarchy_nodes()
            .unwrap()
            .all(|node| node.kind() != fabric_graph::HierarchyKind::Rack),
        "the fixture must have no typed rack"
    );
    let policy = PacketRunPolicy {
        scenario_name: "incast".to_string(),
        scenario: IncastScenario::default(),
        routing: RoutingMode::FatTree,
        horizon: 40,
        window: WINDOW,
        claim_reproducible: true,
    };
    let first = execute(Arc::clone(&graph), &policy).expect("first execution");
    let replay = execute(Arc::clone(&graph), &policy).expect("replay");
    assert!(!first.events.is_empty());
    assert_eq!(decide(&graph, &first, &replay).unwrap(), Verdict::Accepted);
}
