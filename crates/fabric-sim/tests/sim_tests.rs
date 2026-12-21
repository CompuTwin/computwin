#![allow(deprecated)]
//! Integration tests for fabric-sim.
//!
//! Builds graphs from native Verilog projects,
//! then runs simulations and verifies behavior.

use std::path::Path;
use std::sync::{Arc, Once};

use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, NodeType, ReachabilityScopeContract, Tier,
    TopologyMetadata,
};
use fabric_model::FabricDef;
use tempfile::TempDir;

mod support;

use fabric_sim::engine::{RoutingMode, SimEngine};
use fabric_sim::machines::store_forward::SwitchPortConfig;
use fabric_sim::machines::traffic_source::SourceConfig;
use fabric_sim::machines::{UnifiedConfig, UnifiedSm, UnifiedStats};
use fabric_sim::scenarios::IncastScenario;
use fabric_sim::stats::StatFields;

static SET_CWD: Once = Once::new();

fn ensure_workspace_root() {
    SET_CWD.call_once(|| {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let workspace_root = Path::new(manifest_dir).parent().unwrap().parent().unwrap();
        std::env::set_current_dir(workspace_root).unwrap();
    });
}

/// Native Verilog project standing in for the former mini-hall fixture: sixteen
/// computes under a k=4 fat tree.
fn mini_hall() -> FabricDef {
    ensure_workspace_root();
    support::native_fabric("fat-tree-k4")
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

// ============================================================================
// Unit-level integration tests (verify with real graphs)
// ============================================================================

#[test]
fn incast_shares_role_defaults_until_a_caller_requests_the_owned_slots() {
    use fabric_sim::topology::PacketTopology;

    let (_dir, graph) = build_graph(&mini_hall());
    let graph = Arc::new(graph);
    let mut engine = SimEngine::new(graph.clone(), UnifiedSm::new(), RoutingMode::FatTree).unwrap();
    let scenario = IncastScenario {
        num_senders: 2,
        ..Default::default()
    };
    let selected = scenario.configure(&mut engine).unwrap();
    let vertices = 0..graph.num_vertices() as u32;
    let forwarders: Vec<_> = vertices
        .clone()
        .filter(|&v| !graph.is_compute_nic(v))
        .take(2)
        .collect();
    let idle: Vec<_> = vertices
        .filter(|&v| {
            graph.is_compute_nic(v) && v != selected.target && !selected.senders.contains(&v)
        })
        .take(2)
        .collect();
    for pair in [forwarders, idle] {
        assert_eq!(pair.len(), 2);
        assert!(
            std::ptr::eq(
                engine.config_for(pair[0]).unwrap(),
                engine.config_for(pair[1]).unwrap()
            ),
            "ordinary vertices of the same role should share one config"
        );
    }
    assert!(engine.config_for(graph.num_vertices() as u32).is_none());
    let mut dense = SimEngine::new(graph.clone(), UnifiedSm::new(), RoutingMode::FatTree).unwrap();
    scenario.configure(&mut dense).unwrap();
    let dense_configs = dense.configs_mut();
    for (v, owned) in dense_configs.iter().enumerate() {
        assert_eq!(
            bytemuck::bytes_of(engine.config_for(v as u32).unwrap()),
            bytemuck::bytes_of(owned)
        );
    }
    for _ in 0..8 {
        engine.step_sequential();
        dense.step_sequential();
    }
    assert_eq!(
        bytemuck::cast_slice::<_, u8>(engine.states()),
        bytemuck::cast_slice::<_, u8>(dense.states())
    );
    assert_eq!(
        bytemuck::cast_slice::<_, u8>(engine.stats()),
        bytemuck::cast_slice::<_, u8>(dense.stats())
    );
    engine.configs_mut()[selected.target as usize] = UnifiedConfig::default();
    assert_eq!(
        bytemuck::bytes_of(engine.config_for(selected.target).unwrap()),
        bytemuck::bytes_of(&UnifiedConfig::default())
    );
}

#[test]
fn test_link_table_build() {
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);

    let links = fabric_sim::link::LinkTable::build(&graph).unwrap();
    assert!(links.total_links() > 0);
    assert_eq!(links.num_vertices(), graph.num_vertices() as u32);

    // Every vertex with neighbors should have at least one logical link
    for v in 0..graph.num_vertices() as u32 {
        let local = fabric_sim::topology::PacketTopology::local_links(&graph, v).unwrap();
        assert_eq!(local, links.links_of(v), "ordered links at {v}");
        for link in local {
            let strands: Vec<_> = graph
                .neighbors_with_edges(v)
                .filter_map(|(peer, edge)| {
                    (peer == link.neighbor_idx
                        && graph.edge(edge).unwrap().cable_id() == link.cable_id)
                        .then_some(edge)
                })
                .collect();
            assert_eq!(strands.first(), Some(&link.first_edge_idx));
            assert_eq!(
                link.strand_count,
                link.cable_id.map(|_| strands.len() as u16)
            );
            let reverse = &links.links_of(link.neighbor_idx)[usize::from(link.reverse_link_idx)];
            assert_eq!((reverse.neighbor_idx, reverse.cable_id), (v, link.cable_id));
        }
        let degree = graph.degree(v);
        let num_links = links.links_of(v).len();
        // num_links <= degree (coalesced by cable)
        assert!(
            num_links <= degree,
            "vertex {} has {} logical links but only {} edges",
            v,
            num_links,
            degree
        );
        // And if degree > 0, we should have at least one link
        if degree > 0 {
            assert!(
                num_links > 0,
                "vertex {} has degree {} but 0 logical links",
                v,
                degree
            );
        }
    }
}

#[test]
fn test_routing_table_fat_tree() {
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);

    let links = fabric_sim::link::LinkTable::build(&graph).unwrap();
    let routing =
        fabric_sim::routing::RoutingTable::build(&graph, &links, RoutingMode::FatTree).unwrap();

    // The first and last compute NICs sit on different leaves: following the
    // next hops from one reaches the other (RT-ARCH-756).
    let computes: Vec<u32> = graph
        .vertices_in_tier(Tier::Compute)
        .map(|v| v.index())
        .collect();
    let src = computes[0];
    let dst = *computes.last().unwrap();
    let mut at = src;
    for _ in 0..64 {
        if at == dst {
            break;
        }
        let li = routing
            .next_hop(at, dst, src)
            .unwrap_or_else(|| panic!("no route from {at} toward {dst}"));
        at = links.links_of(at)[li as usize].neighbor_idx;
    }
    assert_eq!(at, dst, "leaf-to-leaf route from {src} reaches {dst}");
}

#[test]
fn test_sim_engine_creation() {
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);
    let graph = Arc::new(graph);

    let sm = UnifiedSm::new();
    let engine = SimEngine::new(graph, sm, RoutingMode::FatTree).unwrap();

    assert_eq!(engine.tick(), 0);
    assert!(engine.num_vertices() > 0);
}

// ============================================================================
// Simulation behavior tests
// ============================================================================

#[test]
fn test_mini_hall_uniform_traffic_no_drops() {
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);
    let graph = Arc::new(graph);

    let sm = UnifiedSm::new();
    let mut engine = SimEngine::new(Arc::clone(&graph), sm, RoutingMode::FatTree).unwrap();

    let computes: Vec<u32> = graph
        .vertices_in_tier(Tier::Compute)
        .map(|v| v.index())
        .collect();
    let src = computes[0];
    let dst = *computes.last().unwrap();

    // Every non-NIC vertex forwards and the destination receives (an
    // unconfigured destination would blackhole every packet).
    let switch_config = UnifiedConfig::switch(SwitchPortConfig {
        max_queue_depth: 16,
        _pad: 0,
    });
    let configs = engine.configs_mut();
    for v in 0..graph.num_vertices() as u32 {
        if graph.vertex(v).unwrap().node_type() != NodeType::ComputeNic {
            configs[v as usize] = switch_config;
        }
    }
    configs[dst as usize] = switch_config;
    // One sender at a low rate: no congestion.
    configs[src as usize] = UnifiedConfig::source(SourceConfig {
        dst,
        packet_size: 64,
        send_interval: 16,
    });

    engine.run(50);
    support::drain(&mut engine, 100);

    let stats = engine.stats();
    let generated = stats[src as usize].packets_generated();
    assert!(generated > 0, "should have generated packets");
    assert_eq!(stats[dst as usize].packets_delivered(), generated);
    let total_dropped: u64 = stats.iter().map(|s| s.packets_dropped()).sum();
    assert_eq!(total_dropped, 0);
}

#[test]
fn test_mini_hall_incast_produces_drops() {
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);
    let graph = Arc::new(graph);

    let sm = UnifiedSm::new();
    let mut engine = SimEngine::new(Arc::clone(&graph), sm, RoutingMode::FatTree).unwrap();

    // Configure incast: many senders → 1 target
    let scenario = IncastScenario {
        num_senders: 40, // 40 senders all targeting 1 NIC (queue depth = 16)
        target_vertex: None,
        packet_size: 1500,
        send_interval: 1, // every tick
        duration_ticks: 100,
        ..Default::default()
    };

    let target = scenario.configure(&mut engine).unwrap().target;

    // Run enough ticks for congestion to occur
    engine.run(100);

    // With 40 senders at interval=1, packets flow through the leaf-spine fabric.
    let stats = engine.stats();
    let total_dropped: u64 = stats.iter().map(|s| s.packets_dropped()).sum();
    let total_forwarded: u64 = stats.iter().map(|s| s.packets_forwarded()).sum();
    let total_generated: u64 = stats
        .iter()
        .map(|s| s.as_source_stats().packets_generated as u64)
        .sum();

    // Senders should have generated packets
    assert!(
        total_generated > 0,
        "40 senders should have generated packets, got 0. Target vertex={}",
        target
    );

    // Packets should have been forwarded through the fabric
    assert!(
        total_forwarded > 0,
        "packets should have been forwarded through switches, got 0"
    );

    // Check leaf switch queue usage — with many senders, at least some queuing expected
    let max_qd: u32 = graph
        .vertices_in_tier(Tier::Leaf)
        .map(|v| stats[v.index() as usize].max_queue_depth())
        .max()
        .unwrap_or(0);

    // Log the stats for diagnostic purposes
    eprintln!(
        "Incast results: generated={}, forwarded={}, dropped={}, max_leaf_qd={}",
        total_generated, total_forwarded, total_dropped, max_qd
    );

    // Either drops or queue buildup should be observable under incast
    assert!(
        total_dropped > 0 || max_qd > 1,
        "incast should produce either drops or queue buildup, \
         but drops={} and max_qd={}",
        total_dropped,
        max_qd
    );
}

#[test]
fn test_incast_scenario_configuration() {
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);
    let graph = Arc::new(graph);

    let sm = UnifiedSm::new();
    let mut engine = SimEngine::new(Arc::clone(&graph), sm, RoutingMode::FatTree).unwrap();

    let scenario = IncastScenario {
        num_senders: 10,
        target_vertex: None,
        packet_size: 1500,
        send_interval: 1,
        duration_ticks: 100,
        ..Default::default()
    };

    let target = scenario.configure(&mut engine).unwrap().target;

    // Target should be a valid vertex
    assert!(
        target < graph.num_vertices() as u32,
        "target {} out of range",
        target
    );

    // Configs should be set: count source configs
    let configs = engine.configs();
    let source_count = configs
        .iter()
        .filter(|c| c.tag == fabric_sim::machines::TAG_SOURCE)
        .count();
    assert_eq!(
        source_count, 10,
        "expected 10 sources configured, got {}",
        source_count
    );

    // Leaf and spine ports should be switches
    for v in graph.vertices_in_tier(Tier::Leaf).map(|v| v.index()) {
        assert_eq!(
            configs[v as usize].tag,
            fabric_sim::machines::TAG_SWITCH,
            "leaf port {} should be configured as switch",
            v
        );
    }
}

#[test]
fn test_heatmap_builder() {
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);
    let graph = Arc::new(graph);

    let sm = UnifiedSm::new();
    let mut engine = SimEngine::new(Arc::clone(&graph), sm, RoutingMode::FatTree).unwrap();

    let scenario = IncastScenario {
        num_senders: 20,
        ..Default::default()
    };
    scenario.configure(&mut engine).unwrap();
    engine.run(50);

    let stats = engine.stats();
    let heatmap = fabric_sim::stats::HeatmapBuilder::build(stats, |s: &UnifiedStats| {
        s.max_queue_depth() as f64
    });

    assert_eq!(heatmap.len(), engine.num_vertices());
    // All values should be in [0.0, 1.0]
    for &v in &heatmap {
        assert!(v >= 0.0 && v <= 1.0, "heatmap value {} out of range", v);
    }
}

#[test]
fn test_stats_collector_samples() {
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);
    let graph = Arc::new(graph);

    let sm = UnifiedSm::new();
    let mut engine = SimEngine::new(Arc::clone(&graph), sm, RoutingMode::FatTree).unwrap();

    let scenario = IncastScenario::default();
    scenario.configure(&mut engine).unwrap();
    engine.run(100);

    let collector = engine.stats_collector();
    // With default interval=10 and 100 ticks, should have ~10 samples
    assert!(
        collector.count() > 0,
        "stats collector should have samples after 100 ticks"
    );

    let (tick, snap) = collector.latest().unwrap();
    assert!(tick > 0, "latest tick should be > 0");
    assert_eq!(snap.len(), engine.num_vertices());
}

#[test]
fn test_packet_delivery_single_hop() {
    // A packet generated by a source NIC crosses the fabric and is delivered
    // at the destination NIC (RT-ARCH-756: delivered == generated).
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);
    let graph = Arc::new(graph);

    let sm = UnifiedSm::new();
    let mut engine = SimEngine::new(Arc::clone(&graph), sm, RoutingMode::FatTree).unwrap();

    let computes: Vec<u32> = (0..graph.num_vertices() as u32)
        .filter(|&v| graph.vertex(v).unwrap().node_type() == NodeType::ComputeNic)
        .collect();
    let src = computes[0];
    let dst = *computes.last().unwrap();

    let switch_config = UnifiedConfig::switch(SwitchPortConfig {
        max_queue_depth: 16,
        _pad: 0,
    });
    let configs = engine.configs_mut();
    for v in 0..graph.num_vertices() as u32 {
        if graph.vertex(v).unwrap().node_type() != NodeType::ComputeNic {
            configs[v as usize] = switch_config;
        }
    }
    configs[dst as usize] = switch_config;
    configs[src as usize] = UnifiedConfig::source(SourceConfig {
        dst,
        packet_size: 64,
        send_interval: 1,
    });

    engine.run(20);
    support::drain(&mut engine, 100);

    let stats = engine.stats();
    let generated = stats[src as usize].packets_generated();
    assert!(generated > 0, "source should have generated packets");
    assert_eq!(stats[dst as usize].packets_delivered(), generated);
    let crossbar_fwd: u64 = (0..graph.num_vertices() as u32)
        .filter(|&v| graph.vertex(v).unwrap().node_type() == NodeType::CrossbarPort)
        .map(|v| stats[v as usize].packets_forwarded())
        .sum();
    assert!(crossbar_fwd > 0, "traffic crosses switch crossbars");
}

// ============================================================================
// 2GW smoke tests
// ============================================================================

#[test]
fn test_2gw_mini_hall_sim_smoke() {
    let fabric = mini_hall();
    let (_dir, graph) = build_graph(&fabric);
    let graph = Arc::new(graph);

    // Just verify the full pipeline works: engine creation + 10 ticks
    let sm = UnifiedSm::new();
    let mut engine = SimEngine::new(Arc::clone(&graph), sm, RoutingMode::FatTree).unwrap();

    let scenario = IncastScenario {
        num_senders: 5,
        ..Default::default()
    };
    scenario.configure(&mut engine).unwrap();
    engine.run(10);

    assert_eq!(engine.tick(), 10);
    assert!(engine.num_vertices() > 0);

    // Verify stats are collectible
    let stats = engine.stats();
    assert_eq!(stats.len(), engine.num_vertices());
}

/// The full 200MW hall, compiled flat, simulated for 10 ticks. A plain test (RT-ARCH-814: the 200MW
/// tests run in the normal suite). The whole binary took 190 to 273 s and peaked at 14.4 GB in the
/// merge gates of 2026-11-20 (release); nearly all of it is the flat compile.
#[test]
fn test_200mw_full_hall_sim() {
    let fabric = support::native_fabric("hyperscale-200mw");
    let (_dir, graph) = build_graph(&fabric);
    let nv = graph.num_vertices();
    let ne = graph.num_edges();
    eprintln!("Full-hall graph: {} vertices, {} edges", nv, ne);

    let graph = Arc::new(graph);
    let sm = UnifiedSm::new();
    let mut engine = SimEngine::new(Arc::clone(&graph), sm, RoutingMode::FatTree).unwrap();

    let scenario = IncastScenario {
        num_senders: 16,
        ..Default::default()
    };
    scenario.configure(&mut engine).unwrap();

    let start = std::time::Instant::now();
    engine.run(10);
    let elapsed = start.elapsed();

    eprintln!(
        "10 ticks: {:.2?} ({:.1} ms/tick, {} vertices)",
        elapsed,
        elapsed.as_millis() as f64 / 10.0,
        nv
    );

    assert_eq!(engine.tick(), 10);
    assert!(engine.num_vertices() > 1000);
}

fn two_compute_graph(name: &str) -> (TempDir, FabricGraph) {
    use fabric_graph::{
        EdgeAttrs, EdgeId, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec, VertexAttrs, VertexId,
    };
    let dir = TempDir::new().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: name.into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("test-root");
    let owners = [
        HierarchyNodeId::from_stable_name("compute-a"),
        HierarchyNodeId::from_stable_name("compute-b"),
    ];
    let vertices = [VertexId::from_path("port-a"), VertexId::from_path("port-b")];
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "root"),
                HierarchyNodeSpec::new(owners[0], Some(root), HierarchyKind::Compute, 0, 1, "a"),
                HierarchyNodeSpec::new(owners[1], Some(root), HierarchyKind::Compute, 1, 2, "b"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for index in 0..2 {
        builder
            .add_vertex(
                vertices[index],
                VertexAttrs::new(NodeType::ComputeNic, ["port-a", "port-b"][index])
                    .with_parent_id(owners[index]),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(vertices[0], vertices[1], 0),
            vertices[0],
            vertices[1],
            EdgeAttrs::new("direct-test-cable", 0, 100),
        )
        .unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

fn incast_delivery(target_vertex: Option<u32>, send_interval: u16) -> (u32, u32, u32) {
    let (_dir, graph) = two_compute_graph("incast-destination-delivery");
    let computes: Vec<u32> = graph
        .vertices_in_tier(Tier::Compute)
        .map(|v| v.index())
        .collect();
    let (&first, &last) = (computes.first().unwrap(), computes.last().unwrap());
    assert_eq!(first, 0, "fixture must exercise actual vertex zero");
    assert_eq!(graph.vertex(0).unwrap().node_type(), NodeType::ComputeNic);
    let dst = target_vertex.unwrap_or(last);
    let src = if dst == first { last } else { first };
    let links = fabric_sim::link::LinkTable::build(&graph).unwrap();
    let routing =
        fabric_sim::routing::RoutingTable::build(&graph, &links, RoutingMode::ShortestPath)
            .unwrap();
    assert!(
        routing.next_hop(src, dst, src).is_some(),
        "fixture requires a valid route"
    );

    let mut engine =
        SimEngine::new(Arc::new(graph), UnifiedSm::new(), RoutingMode::ShortestPath).unwrap();
    let scenario = IncastScenario {
        num_senders: 1,
        target_vertex,
        packet_size: 64,
        send_interval,
        duration_ticks: 50,
        ..Default::default()
    };
    let target = scenario.configure(&mut engine).unwrap().target;
    assert_eq!(target, dst);
    engine.run(scenario.duration_ticks);

    let stats = engine.stats();
    (
        target,
        stats[src as usize].as_source_stats().packets_generated,
        stats[target as usize].as_switch_stats().packets_delivered,
    )
}

#[test]
fn test_incast_destination_records_delivery() {
    let (target, generated, delivered) = incast_delivery(None, 10);
    assert_eq!(target, 1, "default target must be the last compute NIC");
    assert_eq!(generated, 5, "one sender must generate five packets");
    assert_eq!(
        delivered, 5,
        "all generated packets must be consumed at the incast destination"
    );
}

#[test]
fn test_incast_explicit_zero_destination_records_delivery() {
    assert_eq!(incast_delivery(Some(0), 10), (0, 5, 5));
}

/// RT-ARCH-756: a zero send interval generates nothing, so incast rejects it
/// rather than starting an empty run.
#[test]
fn test_incast_zero_interval_is_rejected() {
    let (_dir, graph) = two_compute_graph("incast-zero-interval");
    let mut engine =
        SimEngine::new(Arc::new(graph), UnifiedSm::new(), RoutingMode::ShortestPath).unwrap();
    let scenario = IncastScenario {
        num_senders: 1,
        send_interval: 0,
        ..Default::default()
    };
    assert!(matches!(
        scenario.configure(&mut engine),
        Err(fabric_sim::error::SimError::InvalidScenario {
            field: "send_interval",
            ..
        })
    ));
}

#[test]
fn test_incast_sender_limit_excludes_target() {
    let (_dir, graph) = two_compute_graph("incast-sender-limit");
    let mut engine =
        SimEngine::new(Arc::new(graph), UnifiedSm::new(), RoutingMode::ShortestPath).unwrap();
    let scenario = IncastScenario {
        num_senders: usize::MAX,
        target_vertex: Some(0),
        ..Default::default()
    };
    let target = scenario.configure(&mut engine).unwrap().target;
    let configs = engine.configs();

    assert_eq!(target, 0);
    assert_eq!(
        configs[target as usize].tag,
        fabric_sim::machines::TAG_SWITCH
    );
    assert_eq!(
        configs
            .iter()
            .filter(|config| config.tag == fabric_sim::machines::TAG_SOURCE)
            .count(),
        1,
        "sender count must clamp to the one non-target compute NIC"
    );
}

#[test]
fn test_incast_rejects_out_of_range_target() {
    let (_dir, graph) = two_compute_graph("incast-target-bounds");
    let mut engine =
        SimEngine::new(Arc::new(graph), UnifiedSm::new(), RoutingMode::ShortestPath).unwrap();
    let scenario = IncastScenario {
        target_vertex: Some(2),
        ..Default::default()
    };

    assert!(matches!(
        scenario.configure(&mut engine),
        Err(fabric_sim::error::SimError::VertexOutOfRange(2, 2))
    ));
}

// RT-ARCH-168: vertex zero is a valid destination, not an inactive-source sentinel.
fn traffic_source_delivery(dst_is_zero: bool, send_interval: u16) -> (u32, u32) {
    let (_dir, graph) = two_compute_graph("source-zero-regression");
    let computes: Vec<u32> = graph
        .vertices_in_tier(Tier::Compute)
        .map(|v| v.index())
        .collect();
    let (&first, &last) = (computes.first().unwrap(), computes.last().unwrap());
    assert_eq!(first, 0, "fixture must exercise actual vertex zero");
    assert_eq!(graph.vertex(0).unwrap().node_type(), NodeType::ComputeNic);
    let (src, dst) = if dst_is_zero { (last, 0) } else { (0, last) };
    assert_ne!(src, dst);
    let graph = Arc::new(graph);
    let links = fabric_sim::link::LinkTable::build(&graph).unwrap();
    let routing =
        fabric_sim::routing::RoutingTable::build(&graph, &links, RoutingMode::ShortestPath)
            .unwrap();
    assert!(
        routing.next_hop(src, dst, src).is_some(),
        "fixture requires a valid route"
    );
    let mut engine = SimEngine::new(graph, UnifiedSm::new(), RoutingMode::ShortestPath).unwrap();
    // StoreForwardSwitch consumes packets addressed to itself; configure the
    // destination as a sink and every intermediate vertex as a forwarder.
    for config in engine.configs_mut() {
        *config = UnifiedConfig::switch(SwitchPortConfig {
            max_queue_depth: 16,
            _pad: 0,
        });
    }
    engine.configs_mut()[src as usize] = UnifiedConfig::source(SourceConfig {
        dst,
        packet_size: 64,
        send_interval,
    });
    engine.run(50);
    let stats = engine.stats();
    (
        stats[src as usize].as_source_stats().packets_generated,
        stats[dst as usize].as_switch_stats().packets_delivered,
    )
}

#[test]
fn test_traffic_source_destination_zero_is_routable() {
    let (generated, delivered) = traffic_source_delivery(true, 10);
    assert_eq!(generated, 5, "active source must send to vertex zero");
    assert_eq!(delivered, 5, "all five packets must reach vertex zero");
}

#[test]
fn test_traffic_source_nonzero_destination_keeps_send_interval() {
    assert_eq!(traffic_source_delivery(false, 10), (5, 5));
}

#[test]
fn test_traffic_source_zero_interval_is_inactive_for_every_destination() {
    assert_eq!(traffic_source_delivery(true, 0), (0, 0));
    assert_eq!(traffic_source_delivery(false, 0), (0, 0));
}
