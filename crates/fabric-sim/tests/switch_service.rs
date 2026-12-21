//! RT-ARCH-756: the unit-capacity switch model serves one packet per output
//! link per tick from its shared 16-slot buffer, so disjoint flows through
//! one crossbar do not compete for a single dequeue.
use std::sync::Arc;

use fabric_graph::{HierarchyKind, HierarchyNodeId, HierarchyNodeSpec, NodeType};
use fabric_sim::engine::{RoutingMode, SimEngine};
use fabric_sim::link::LinkTable;
use fabric_sim::machines::store_forward::{
    StoreForwardSwitch, SwitchPortConfig, SwitchPortState, SwitchPortStats,
};
use fabric_sim::machines::traffic_source::SourceConfig;
use fabric_sim::machines::{UnifiedConfig, UnifiedSm};
use fabric_sim::packet::PacketSlot;
use fabric_sim::routing::RoutingTable;
use fabric_sim::traits::{PortStateMachine, TickContext};

use crate::support::{assemble, drain, native_graph, nic};

/// A hub port of an untiered device, cabled to three NICs.
fn star() -> (tempfile::TempDir, Arc<fabric_graph::FabricGraph>) {
    let root = HierarchyNodeId::from_stable_name("star-root");
    let mut nodes = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "root",
    )];
    let mut vertices = Vec::new();
    for (i, host) in ["a", "b", "c"].into_iter().enumerate() {
        let id = HierarchyNodeId::from_stable_name(host);
        nodes.push(HierarchyNodeSpec::new(
            id,
            Some(root),
            HierarchyKind::Compute,
            i as u32,
            i as u32 + 1,
            host,
        ));
        vertices.push((format!("{host}/nic"), NodeType::ComputeNic, id));
    }
    let hub = HierarchyNodeId::from_stable_name("hub");
    nodes.push(HierarchyNodeSpec::new(
        hub,
        Some(root),
        HierarchyKind::Switch,
        3,
        4,
        "hub",
    ));
    vertices.push(("hub/p".to_string(), NodeType::GenericPort, hub));
    let cables: Vec<_> = ["a", "b", "c"]
        .into_iter()
        .map(|host| {
            (
                format!("{host}/nic"),
                "hub/p".to_string(),
                format!("{host}-hub"),
            )
        })
        .collect();
    assemble(
        "star",
        nodes,
        &vertices,
        &cables,
        &[],
        fabric_graph::ReachabilityScopeContract::Global,
    )
}

#[test]
fn switch_forwards_one_packet_per_output_link_per_tick() {
    let (_dir, graph) = star();
    let index = |path: &str| graph.vertex_by_path(path).unwrap().index();
    let (a, b, c, hub) = (
        index("a/nic"),
        index("b/nic"),
        index("c/nic"),
        index("hub/p"),
    );
    let links = LinkTable::build(&graph).unwrap();
    let routing = Arc::new(RoutingTable::build(&graph, &links, RoutingMode::ShortestPath).unwrap());
    let view = routing.view();
    let hub_links = links.links_of(hub);
    assert_eq!(hub_links.len(), 3);

    let mut state = SwitchPortState::default();
    let queued = [(a, 1), (a, 2), (b, 3), (c, 4), (b, 5)];
    for (slot, &(dst, payload)) in queued.iter().enumerate() {
        state.queue[slot] = PacketSlot::new(a, dst, 64, payload);
    }
    state.tail = queued.len() as u32;
    state.occupancy = queued.len() as u32;
    let mut stats = SwitchPortStats::default();
    let mut outbound = [PacketSlot::default(); 3];
    StoreForwardSwitch.tick(
        &mut state,
        &SwitchPortConfig::default(),
        &mut stats,
        &[],
        &mut outbound,
        &TickContext {
            vertex_idx: hub,
            tick: 0,
            links: hub_links,
            routing: &view,
        },
    );
    let mut sent: Vec<(u32, u32)> = outbound
        .iter()
        .enumerate()
        .filter(|(_, pkt)| !pkt.is_empty())
        .map(|(li, pkt)| {
            assert_eq!(
                hub_links[li].neighbor_idx, pkt.dst,
                "routed on its own link"
            );
            (pkt.dst, pkt.payload)
        })
        .collect();
    sent.sort_unstable();
    let mut expected = vec![(a, 1), (b, 3), (c, 4)];
    expected.sort_unstable();
    assert_eq!(sent, expected, "one packet per output link");
    assert_eq!(stats.packets_forwarded, 3);
    assert_eq!(stats.packets_dropped, 0);
    assert_eq!(state.occupancy, 2);
    let remaining: Vec<u32> = (0..state.occupancy)
        .map(|i| state.queue[((state.head + i) % 16) as usize].payload)
        .collect();
    assert_eq!(remaining, [2, 5], "unsent packets keep FIFO order");
}

#[test]
fn disjoint_flows_share_a_crossbar_without_loss() {
    let (_dir, graph) = native_graph("minimal-leaf-spine");
    let switch = UnifiedConfig::switch(SwitchPortConfig {
        max_queue_depth: 16,
        _pad: 0,
    });
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    for (v, config) in engine.configs_mut().iter_mut().enumerate() {
        if graph.vertex(v as u32).unwrap().node_type() != NodeType::ComputeNic {
            *config = switch;
        }
    }
    for (src, dst) in [("hosts[0]", "hosts[2]"), ("hosts[1]", "hosts[3]")] {
        let (src, dst) = (nic(&graph, src), nic(&graph, dst));
        engine.configs_mut()[dst as usize] = switch;
        engine.configs_mut()[src as usize] = UnifiedConfig::source(SourceConfig {
            dst,
            packet_size: 64,
            send_interval: 1,
        });
    }
    engine.run(400);
    drain(&mut engine, 100);
    let balance = engine.packet_balance();
    assert!(balance.generated >= 790, "{balance:?}");
    assert_eq!(balance.dropped, 0, "{balance:?}");
    assert_eq!(balance.delivered, balance.generated, "{balance:?}");
}

/// At most one packet addressed to the vertex itself is delivered per tick:
/// the RT-ARCH-170 endpoint receive model.
#[test]
fn self_addressed_packets_are_delivered_one_per_tick() {
    let (_dir, graph) = star();
    let hub = graph.vertex_by_path("hub/p").unwrap().index();
    let links = LinkTable::build(&graph).unwrap();
    let routing = Arc::new(RoutingTable::build(&graph, &links, RoutingMode::ShortestPath).unwrap());
    let view = routing.view();
    let mut state = SwitchPortState::default();
    for payload in 0..3 {
        state.queue[payload as usize] = PacketSlot::new(0, hub, 64, payload);
    }
    state.tail = 3;
    state.occupancy = 3;
    let mut stats = SwitchPortStats::default();
    for tick in 0..3u32 {
        let mut outbound = [PacketSlot::default(); 3];
        StoreForwardSwitch.tick(
            &mut state,
            &SwitchPortConfig::default(),
            &mut stats,
            &[],
            &mut outbound,
            &TickContext {
                vertex_idx: hub,
                tick: u64::from(tick),
                links: links.links_of(hub),
                routing: &view,
            },
        );
        assert_eq!(stats.packets_delivered, tick + 1);
        assert_eq!(state.occupancy, 2 - tick);
        assert!(outbound.iter().all(|pkt| pkt.is_empty()));
    }
}
