//! RT-ARCH-756: packet conservation. Every packet a source generates is, at
//! every tick, delivered, dropped, blackholed, queued or in flight, and a
//! delivery is never counted as forwarding.
use std::sync::Arc;

use fabric_graph::{FabricGraph, NodeType};
use fabric_sim::engine::{RoutingMode, SimEngine};
use fabric_sim::error::SimError;
use fabric_sim::machines::store_forward::{SwitchPortConfig, SwitchPortState};
use fabric_sim::machines::traffic_source::SourceConfig;
use fabric_sim::machines::{UnifiedConfig, UnifiedSm, TAG_INACTIVE};
use fabric_sim::packet::PacketSlot;
use fabric_sim::scenarios::IncastScenario;
use fabric_sim::stats::{
    aggregate_by_placement, aggregate_by_tier, LinkModel, PacketDomain, StatFields,
};

use crate::support::{native_graph, nic};

fn switch() -> UnifiedConfig {
    UnifiedConfig::switch(SwitchPortConfig {
        max_queue_depth: 16,
        _pad: 0,
    })
}

fn assert_balanced(engine: &SimEngine<UnifiedSm>, context: &str) {
    let balance = engine.packet_balance();
    assert!(
        balance.is_balanced(),
        "{context} tick {}: {balance:?}",
        engine.tick()
    );
}

/// Every non-NIC vertex forwards; NICs stay as configured by the caller.
fn forward_everywhere(engine: &mut SimEngine<UnifiedSm>, graph: &FabricGraph) {
    for (v, config) in engine.configs_mut().iter_mut().enumerate() {
        if graph.vertex(v as u32).unwrap().node_type() != NodeType::ComputeNic {
            *config = switch();
        }
    }
}

#[test]
fn inactive_and_source_vertices_count_blackholed_packets() {
    let (_dir, graph) = native_graph("minimal-leaf-spine");
    let src = nic(&graph, "hosts[0]");
    let dst = nic(&graph, "hosts[1]");
    for destination_role in ["inactive", "source"] {
        let mut engine = SimEngine::new(
            Arc::clone(&graph),
            UnifiedSm::new(),
            RoutingMode::ShortestPath,
        )
        .unwrap();
        forward_everywhere(&mut engine, &graph);
        engine.configs_mut()[src as usize] = UnifiedConfig::source(SourceConfig {
            dst,
            packet_size: 64,
            send_interval: 2,
        });
        if destination_role == "source" {
            engine.configs_mut()[dst as usize] = UnifiedConfig::source(SourceConfig {
                dst: src,
                packet_size: 64,
                send_interval: 0,
            });
        }
        for _ in 0..60 {
            engine.step();
            assert_balanced(&engine, destination_role);
        }
        let balance = engine.packet_balance();
        let stats = engine.stats();
        let generated = stats[src as usize].packets_generated();
        let reached = generated - balance.queued - balance.in_flight - balance.dropped;
        assert!(
            generated > 0 && reached > 0,
            "{destination_role}: {balance:?}"
        );
        assert_eq!(
            stats[dst as usize].packets_blackholed(),
            reached,
            "{destination_role}: every packet that reached the destination is blackholed"
        );
        assert_eq!(balance.blackholed, reached, "{destination_role}");
        assert_eq!(balance.delivered, 0, "{destination_role}");
    }
}

#[test]
fn packet_balance_holds_every_tick() {
    for design in ["minimal-leaf-spine", "fat-tree-k4"] {
        let (_dir, graph) = native_graph(design);
        for mode in [RoutingMode::FatTree, RoutingMode::ShortestPath] {
            let context = format!("{design} {mode:?}");
            let mut engine = SimEngine::new(Arc::clone(&graph), UnifiedSm::new(), mode).unwrap();
            IncastScenario::default().configure(&mut engine).unwrap();
            for tick in 0..200 {
                if tick == 50 {
                    engine.reset_statistics();
                    let balance = engine.packet_balance();
                    assert_eq!(
                        balance.backlog_at_reset,
                        balance.queued + balance.in_flight,
                        "{context}"
                    );
                    assert_balanced(&engine, &context);
                }
                engine.step();
                assert_balanced(&engine, &context);
            }
            assert!(engine.packet_balance().generated > 0, "{context}");
        }
    }
}

#[test]
fn deliveries_are_not_forwarding() {
    // Two NICs on one direct cable: five packets, all delivered.
    let (_dir, graph) = crate::support::direct_pair();
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    let target = IncastScenario {
        num_senders: 1,
        packet_size: 64,
        send_interval: 10,
        ..Default::default()
    }
    .configure(&mut engine)
    .unwrap()
    .target;
    engine.run(50);
    let destination = engine.stats()[target as usize];
    assert_eq!(destination.packets_delivered(), 5);
    assert_eq!(destination.packets_forwarded(), 0);
    assert_balanced(&engine, "direct pair");

    // Leaf-spine: three of the eight senders share the target's leaf, so
    // packets are delivered whatever happens upstream.
    let (_dir, graph) = native_graph("minimal-leaf-spine");
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    let target = IncastScenario::default()
        .configure(&mut engine)
        .unwrap()
        .target;
    engine.run(100);
    let stats = engine.stats();
    let destination = stats[target as usize];
    assert!(destination.packets_delivered() > 0);
    assert_eq!(destination.packets_forwarded(), 0);
    let delivered: u64 = stats.iter().map(StatFields::packets_delivered).sum();
    assert_eq!(delivered, destination.packets_delivered());
    assert_balanced(&engine, "minimal-leaf-spine");
}

#[test]
fn domains_state_the_unit_capacity_link_model() {
    let (_dir, graph) = native_graph("onboarding-leaf-spine");
    let domain = PacketDomain::of(&graph, RoutingMode::FatTree).unwrap();
    assert_eq!(domain.link_model, LinkModel::UnitCapacity);
    assert_eq!(
        serde_json::to_value(&domain).unwrap()["link_model"],
        "unit-capacity"
    );
    let mut engine =
        SimEngine::new(Arc::clone(&graph), UnifiedSm::new(), RoutingMode::FatTree).unwrap();
    IncastScenario::default().configure(&mut engine).unwrap();
    engine.run(20);
    for tier in aggregate_by_tier(&engine).unwrap() {
        assert_eq!(tier.domain.link_model, LinkModel::UnitCapacity);
    }
    for placement in aggregate_by_placement(&engine).unwrap() {
        assert_eq!(placement.domain.link_model, LinkModel::UnitCapacity);
    }
}

#[test]
fn zero_size_sources_cannot_lose_packets() {
    let (_dir, graph) = crate::support::direct_pair();
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    engine.configs_mut()[1] = switch();
    engine.configs_mut()[0] = UnifiedConfig::source(SourceConfig {
        dst: 1,
        packet_size: 0,
        send_interval: 1,
    });
    for _ in 0..10 {
        engine.step();
        assert_balanced(&engine, "zero-size source");
    }
    assert_eq!(engine.stats()[0].packets_generated(), 0);
    assert_eq!(engine.stats()[0].packets_blocked(), 10);

    for (field, scenario) in [
        (
            "packet_size",
            IncastScenario {
                packet_size: 0,
                ..Default::default()
            },
        ),
        (
            "send_interval",
            IncastScenario {
                send_interval: 0,
                ..Default::default()
            },
        ),
        (
            "num_senders",
            IncastScenario {
                num_senders: 0,
                ..Default::default()
            },
        ),
    ] {
        let mut engine = SimEngine::new(
            Arc::clone(&graph),
            UnifiedSm::new(),
            RoutingMode::ShortestPath,
        )
        .unwrap();
        match scenario.configure(&mut engine) {
            Err(SimError::InvalidScenario { field: named, .. }) => assert_eq!(named, field),
            other => panic!("{field}: expected InvalidScenario, got {other:?}"),
        }
        assert!(
            engine.configs().iter().all(|c| c.tag == TAG_INACTIVE),
            "{field}: a rejected scenario writes no config"
        );
    }
}

#[test]
fn unroutable_destinations_are_counted_as_dropped() {
    // RT-ARCH-756: a packet with no route is dropped and counted, never lost.
    // A source refuses an unroutable destination (the attempt is blocked), so
    // the unroutable packets are a backlog already queued at the receiving
    // vertex when statistics start; routable traffic flows beside them.
    const UNROUTABLE: u64 = 3;
    let (_dir, graph) = crate::support::direct_pair();
    let nowhere = graph.num_vertices() as u32 + 7;
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    engine.configs_mut()[1] = switch();
    engine.configs_mut()[0] = UnifiedConfig::source(SourceConfig {
        dst: 1,
        packet_size: 64,
        send_interval: 4,
    });
    {
        let bytes = &mut engine.states_mut()[1].bytes[..std::mem::size_of::<SwitchPortState>()];
        let state: &mut SwitchPortState = bytemuck::from_bytes_mut(bytes);
        for slot in 0..UNROUTABLE as usize {
            state.queue[slot] = PacketSlot::new(0, nowhere, 64, slot as u32);
        }
        state.tail = UNROUTABLE as u32;
        state.occupancy = UNROUTABLE as u32;
    }
    engine.reset_statistics();
    assert_eq!(engine.packet_balance().backlog_at_reset, UNROUTABLE);
    for _ in 0..40 {
        engine.step();
        assert_balanced(&engine, "unroutable backlog");
    }
    let balance = engine.packet_balance();
    assert!(balance.generated > 0, "{balance:?}");
    assert!(balance.delivered > 0, "{balance:?}");
    assert_eq!(balance.dropped, UNROUTABLE, "{balance:?}");
    assert_eq!(engine.stats()[1].packets_dropped(), UNROUTABLE);
    assert_eq!(
        balance.generated + balance.backlog_at_reset,
        balance.delivered
            + balance.dropped
            + balance.blackholed
            + balance.queued
            + balance.in_flight,
        "{balance:?}"
    );
}
