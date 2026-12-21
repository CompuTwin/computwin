use std::sync::Arc;

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs,
    VertexId,
};
use fabric_sim::engine::RoutingMode;
use fabric_sim::link::LinkTable;
use fabric_sim::machines::traffic_source::SourceConfig;
use fabric_sim::machines::{UnifiedConfig, UnifiedSm, UnifiedState, UnifiedStats};
use fabric_sim::packet::PacketSlot;
use fabric_sim::routing::RoutingTable;
use fabric_sim::stats::{
    aggregate_unattested_by_placement, aggregate_unattested_by_tier, StatFields,
};
use fabric_sim::traits::{PortStateMachine, TickContext};
use tempfile::TempDir;

fn two_port_graph() -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "statistics-role-oracle".into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
    )
    .unwrap();
    let rack = HierarchyNodeId::from_stable_name("rack");
    let owners = [
        HierarchyNodeId::from_stable_name("source"),
        HierarchyNodeId::from_stable_name("destination"),
    ];
    let vertices = [
        VertexId::from_path("source-port"),
        VertexId::from_path("sink-port"),
    ];
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(rack, None, HierarchyKind::Rack, 0, 0, "rack"),
                HierarchyNodeSpec::new(
                    owners[0],
                    Some(rack),
                    HierarchyKind::Compute,
                    0,
                    1,
                    "source",
                ),
                HierarchyNodeSpec::new(owners[1], Some(rack), HierarchyKind::Compute, 1, 2, "sink"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for i in 0..2 {
        builder
            .add_vertex(
                vertices[i],
                VertexAttrs::new(NodeType::ComputeNic, ["source-port", "sink-port"][i])
                    .with_parent_id(owners[i]),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(vertices[0], vertices[1], 0),
            vertices[0],
            vertices[1],
            EdgeAttrs::new("direct", 0, 100),
        )
        .unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

#[test]
fn source_counters_are_not_switch_counters() {
    let (_dir, graph) = two_port_graph();
    let links = LinkTable::build(&graph).unwrap();
    let routing = Arc::new(RoutingTable::build(&graph, &links, RoutingMode::ShortestPath).unwrap());
    assert_eq!(routing.next_hop(0, 1, 0), Some(0));
    let view = routing.view();
    let mut state = UnifiedState::default();
    let mut stats = UnifiedStats::default();
    let config = UnifiedConfig::source(SourceConfig {
        dst: 1,
        packet_size: 64,
        send_interval: 1,
    });
    let sm = UnifiedSm::new();
    let mut outbound = [PacketSlot::default()];
    for tick in 0..2 {
        sm.tick(
            &mut state,
            &config,
            &mut stats,
            &[],
            &mut outbound,
            &TickContext {
                vertex_idx: 0,
                tick,
                links: &[],
                routing: &view,
            },
        );
    }
    // The occupied real outbound slot blocks the second generation attempt.
    assert_eq!(stats.as_source_stats().packets_generated, 1);
    assert_eq!(stats.as_source_stats().packets_blocked, 1);
    assert!(!outbound[0].is_empty());
    assert_eq!(stats.packets_generated(), 1);
    assert_eq!(stats.packets_blocked(), 1);
    assert_eq!(stats.packets_forwarded(), 0, "generation is not forwarding");
    assert_eq!(
        stats.packets_dropped(),
        0,
        "blocked generation is not a drop"
    );
    let observations = [stats, UnifiedStats::default()];
    let tier =
        aggregate_unattested_by_tier(&graph, RoutingMode::ShortestPath, &observations).unwrap();
    assert_eq!(tier.len(), 1);
    assert_eq!(tier[0].total_packets_forwarded, 0);
    assert_eq!(tier[0].total_packets_dropped, 0);
    assert_eq!(tier[0].queue_depth_sum, 0);
    assert_eq!(tier[0].queue_observations, 0);
    assert_eq!(tier[0].avg_queue_depth, 0.0);
    let rack = aggregate_unattested_by_placement(&graph, RoutingMode::ShortestPath, &observations)
        .unwrap();
    assert_eq!(rack.len(), 1);
    assert_eq!(rack[0].total_packets_forwarded, 0);
    assert_eq!(rack[0].total_packets_dropped, 0);
}

#[test]
fn mixed_runtime_roles_preserve_distinct_totals_and_histories() {
    let (_dir, graph) = two_port_graph();
    let links = LinkTable::build(&graph).unwrap();
    let routing = Arc::new(RoutingTable::build(&graph, &links, RoutingMode::ShortestPath).unwrap());
    let view = routing.view();
    let sm = UnifiedSm::new();
    let source = UnifiedConfig::source(SourceConfig {
        dst: 1,
        packet_size: 64,
        send_interval: 1,
    });
    let sink = UnifiedConfig::switch(Default::default());
    let mut stats = [UnifiedStats::default(); 2];
    let mut outbound = [PacketSlot::default()];
    let mut state = UnifiedState::default();
    for tick in 0..2 {
        sm.tick(
            &mut state,
            &source,
            &mut stats[0],
            &[],
            &mut outbound,
            &TickContext {
                vertex_idx: 0,
                tick,
                links: &[],
                routing: &view,
            },
        );
    }
    sm.tick(
        &mut UnifiedState::default(),
        &sink,
        &mut stats[1],
        &outbound,
        &mut [],
        &TickContext {
            vertex_idx: 1,
            tick: 2,
            links: &[],
            routing: &view,
        },
    );
    assert_eq!(stats[0].packets_generated(), 1);
    assert_eq!(stats[0].packets_blocked(), 1);
    assert_eq!(
        stats[1].packets_delivered(),
        1,
        "a delivery is not forwarding"
    );
    assert_eq!(stats[1].packets_forwarded(), 0);
    let tier = aggregate_unattested_by_tier(&graph, RoutingMode::ShortestPath, &stats).unwrap();
    let rack =
        aggregate_unattested_by_placement(&graph, RoutingMode::ShortestPath, &stats).unwrap();
    assert_eq!(tier.len(), 1);
    assert_eq!(rack.len(), 1);
    assert_eq!(
        (
            tier[0].total_packets_generated,
            tier[0].total_packets_blocked,
            tier[0].total_packets_forwarded,
            tier[0].total_packets_delivered,
            tier[0].total_packets_dropped
        ),
        (1, 1, 0, 1, 0)
    );
    assert_eq!(
        (
            rack[0].total_packets_generated,
            rack[0].total_packets_blocked,
            rack[0].total_packets_forwarded,
            rack[0].total_packets_delivered,
            rack[0].total_packets_dropped
        ),
        (1, 1, 0, 1, 0)
    );
    assert_eq!(
        rack[0].placement_id,
        HierarchyNodeId::from_stable_name("rack")
    );
    assert!(
        aggregate_unattested_by_placement(&graph, RoutingMode::ShortestPath, &stats[..1]).is_err()
    );

    // Explicit state reinitialization is the caller's role-change policy.
    // Both cumulative stats histories survive without aliasing their layouts.
    let inbound = [PacketSlot::new(1, 0, 64, 9)];
    sm.tick(
        &mut UnifiedState::default(),
        &sink,
        &mut stats[0],
        &inbound,
        &mut [],
        &TickContext {
            vertex_idx: 0,
            tick: 3,
            links: &[],
            routing: &view,
        },
    );
    sm.tick(
        &mut UnifiedState::default(),
        &UnifiedConfig::default(),
        &mut stats[0],
        &inbound,
        &mut [],
        &TickContext {
            vertex_idx: 0,
            tick: 4,
            links: &[],
            routing: &view,
        },
    );
    assert_eq!(
        (
            stats[0].packets_generated(),
            stats[0].packets_blocked(),
            stats[0].packets_forwarded(),
            stats[0].packets_delivered(),
            stats[0].packets_dropped(),
            stats[0].packets_blackholed()
        ),
        (1, 1, 0, 1, 0, 1),
        "the inactive tick blackholes its inbound packet"
    );
    assert_eq!(stats[0].queue_depth_sum(), 0);
}

#[test]
fn queue_average_uses_runtime_observation_count() {
    let (_dir, graph) = two_port_graph();
    let links = LinkTable::build(&graph).unwrap();
    let routing = Arc::new(RoutingTable::build(&graph, &links, RoutingMode::ShortestPath).unwrap());
    let view = routing.view();
    let mut stats = [UnifiedStats::default(); 2];
    let sm = UnifiedSm::new();
    for (vertex, stat) in stats.iter_mut().enumerate() {
        let mut state = UnifiedState::default();
        for tick in 0..2 {
            let packets = [PacketSlot::new(1, vertex as u32, 64, tick as u32); 2];
            sm.tick(
                &mut state,
                &UnifiedConfig::switch(Default::default()),
                stat,
                if tick == 0 { &packets } else { &[] },
                &mut [],
                &TickContext {
                    vertex_idx: vertex as u32,
                    tick,
                    links: &[],
                    routing: &view,
                },
            );
            assert_eq!(stat.queue_depth_sum(), 1);
            assert_eq!(stat.packets_delivered(), tick + 1);
            assert_eq!(stat.packets_forwarded(), 0);
        }
        assert_eq!(stat.max_queue_depth(), 1);
    }
    let tier = aggregate_unattested_by_tier(&graph, RoutingMode::ShortestPath, &stats).unwrap();
    assert_eq!(tier.len(), 1);
    assert_eq!(tier[0].avg_queue_depth, 0.5);
    assert_eq!(tier[0].queue_depth_sum, 2);
    assert_eq!(tier[0].queue_observations, 4);
    // RT-ARCH-171: hand-driven transitions have no engine execution window.
    assert_eq!(tier[0].window, None);
}

#[test]
fn queue_average_weights_unequal_histories_by_actual_observations() {
    let (_dir, graph) = two_port_graph();
    let links = LinkTable::build(&graph).unwrap();
    let routing = Arc::new(RoutingTable::build(&graph, &links, RoutingMode::ShortestPath).unwrap());
    let view = routing.view();
    let sm = UnifiedSm::new();
    let mut stats = [UnifiedStats::default(); 2];
    for (vertex, stat) in stats.iter_mut().enumerate() {
        let mut state = UnifiedState::default();
        // First queue: [2]. Second queue: [2, 1, 0].
        for tick in 0..(1 + 2 * vertex) {
            let packets = [PacketSlot::new(1, vertex as u32, 64, 0); 3];
            sm.tick(
                &mut state,
                &UnifiedConfig::switch(Default::default()),
                stat,
                if tick == 0 { &packets } else { &[] },
                &mut [],
                &TickContext {
                    vertex_idx: vertex as u32,
                    tick: tick as u64,
                    links: &[],
                    routing: &view,
                },
            );
        }
    }
    assert_eq!(
        (stats[0].queue_depth_sum(), stats[0].queue_observations()),
        (2, 1)
    );
    assert_eq!(
        (stats[1].queue_depth_sum(), stats[1].queue_observations()),
        (3, 3)
    );
    // Neither a later inactive transition nor a source transition adds a queue sample.
    for config in [
        UnifiedConfig::default(),
        UnifiedConfig::source(SourceConfig {
            dst: 1,
            packet_size: 64,
            send_interval: 1,
        }),
    ] {
        sm.tick(
            &mut UnifiedState::default(),
            &config,
            &mut stats[0],
            &[],
            &mut [PacketSlot::default()],
            &TickContext {
                vertex_idx: 0,
                tick: 10,
                links: &[],
                routing: &view,
            },
        );
    }
    let tier = aggregate_unattested_by_tier(&graph, RoutingMode::ShortestPath, &stats).unwrap();
    assert_eq!(tier[0].queue_depth_sum, 5);
    assert_eq!(tier[0].queue_observations, 4);
    assert_eq!(tier[0].avg_queue_depth, 1.25);
    assert_eq!(tier[0].total_packets_generated, 1);
}

#[test]
fn execution_statistics_reset_excludes_an_earlier_peak_and_preserves_queued_work() {
    use fabric_sim::engine::{RoutingMode, SimEngine};
    use fabric_sim::machines::store_forward::StoreForwardSwitch;

    let (_dir, graph) = two_port_graph();
    let mut engine = SimEngine::new(
        Arc::new(graph),
        StoreForwardSwitch,
        RoutingMode::ShortestPath,
    )
    .unwrap();
    // Seed an actual queued workload; all observations below come from engine steps.
    let state = &mut engine.states_mut()[0];
    state.queue[..3].fill(PacketSlot::new(1, 0, 64, 0));
    state.tail = 3;
    state.occupancy = 3;
    engine.step();
    assert_eq!(engine.tick(), 1);
    assert_eq!(engine.statistics_start_tick(), 0);
    assert_eq!(engine.states()[0].occupancy, 2);
    assert_eq!(engine.stats()[0].max_queue_depth, 2);
    assert_eq!(engine.stats_collector().count(), 1);
    let state_before = bytemuck::bytes_of(&engine.states()[0]).to_vec();
    engine.reset_statistics();
    assert_eq!(engine.tick(), 1);
    assert_eq!(engine.statistics_start_tick(), 1);
    assert_eq!(bytemuck::bytes_of(&engine.states()[0]), state_before);
    assert_eq!(engine.stats_collector().count(), 0);
    assert!(engine.stats_collector().latest().is_none());
    assert_eq!(engine.stats()[0].max_queue_depth, 0);
    assert_eq!(engine.stats()[0].queue_observations, 0);
    for expected_depth in [1, 0] {
        engine.step();
        assert_eq!(engine.states()[0].occupancy, expected_depth);
    }
    assert_eq!((engine.statistics_start_tick(), engine.tick()), (1, 3));
    let stat = &engine.stats()[0];
    assert_eq!((stat.queue_depth_sum, stat.queue_observations), (1, 2));
    assert_eq!(stat.max_queue_depth, 1, "the earlier peak must be excluded");
    assert_eq!(stat.packets_delivered, 2);
    assert_eq!(stat.packets_forwarded, 0);
    // The collector remains usable and retains its sampling policy after clearing.
    while engine.tick() < 11 {
        engine.step();
    }
    assert_eq!(engine.stats_collector().count(), 1);
    assert_eq!(engine.stats_collector().latest().unwrap().0, 10);
}

#[test]
fn unobserved_queues_report_an_explicit_zero_average() {
    // RT-ARCH-171: a tier whose transitions never sample a switch queue has
    // no observations, and its average is the documented zero (never 0/0).
    let (_dir, graph) = two_port_graph();
    let links = LinkTable::build(&graph).unwrap();
    let routing = Arc::new(RoutingTable::build(&graph, &links, RoutingMode::ShortestPath).unwrap());
    let view = routing.view();
    let sm = UnifiedSm::new();
    let mut stats = [UnifiedStats::default(); 2];
    let configs = [
        UnifiedConfig::source(SourceConfig {
            dst: 1,
            packet_size: 64,
            send_interval: 1,
        }),
        UnifiedConfig::default(),
    ];
    for (vertex, (stat, config)) in stats.iter_mut().zip(&configs).enumerate() {
        let mut state = UnifiedState::default();
        for tick in 0..3 {
            sm.tick(
                &mut state,
                config,
                stat,
                &[],
                &mut [PacketSlot::default()],
                &TickContext {
                    vertex_idx: vertex as u32,
                    tick,
                    links: &[],
                    routing: &view,
                },
            );
        }
        assert_eq!((stat.queue_depth_sum(), stat.queue_observations()), (0, 0));
    }
    // The transitions really executed: the source generated traffic.
    assert!(stats[0].packets_generated() > 0);
    let tier = aggregate_unattested_by_tier(&graph, RoutingMode::ShortestPath, &stats).unwrap();
    assert_eq!(tier.len(), 1);
    assert_eq!(tier[0].vertex_count, 2);
    assert_eq!(tier[0].queue_depth_sum, 0);
    assert_eq!(tier[0].queue_observations, 0);
    assert_eq!(tier[0].avg_queue_depth.to_bits(), 0.0f64.to_bits());
}
