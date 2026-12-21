//! RT-ARCH-756: incast endpoints are typed ComputeNic vertices inside the
//! target's declared reachability domain, a target alone in its domain is
//! rejected by name, and every forwarding vertex is configured.
use std::collections::BTreeSet;
use std::sync::Arc;

use fabric_graph::NodeType;
use fabric_sim::engine::{RoutingMode, SimEngine};
use fabric_sim::error::SimError;
use fabric_sim::machines::{UnifiedSm, TAG_INACTIVE, TAG_SOURCE, TAG_SWITCH};
use fabric_sim::scenarios::IncastScenario;
use fabric_sim::stats::StatFields;

use crate::support::{drain, native_graph, two_tier, TwoTierScope};

fn sources(engine: &SimEngine<UnifiedSm>) -> Vec<u32> {
    engine
        .configs()
        .iter()
        .enumerate()
        .filter(|(_, c)| c.tag == TAG_SOURCE)
        .map(|(v, _)| v as u32)
        .collect()
}

fn all_inactive(engine: &SimEngine<UnifiedSm>) -> bool {
    engine.configs().iter().all(|c| c.tag == TAG_INACTIVE)
}

#[test]
fn nvl72_default_incast_targets_a_nic_in_its_domain() {
    let (_dir, graph) = native_graph("nvl72-one-rack");
    let scope = graph.reachability_scope().unwrap();
    assert_eq!(scope.domain_count(), 4);
    let mut engine =
        SimEngine::new(Arc::clone(&graph), UnifiedSm::new(), RoutingMode::FatTree).unwrap();
    let incast = IncastScenario::default().configure(&mut engine).unwrap();
    let target = incast.target;
    assert_eq!(
        graph.vertex(target).unwrap().node_type(),
        NodeType::ComputeNic,
        "{}",
        graph.vertex(target).unwrap().path()
    );
    let domain = scope.domain_of(target).expect("target has a domain");
    let senders = sources(&engine);
    assert_eq!(senders.len(), 8);
    assert_eq!(senders, incast.senders);
    for sender in senders {
        assert_eq!(
            graph.vertex(sender).unwrap().node_type(),
            NodeType::ComputeNic
        );
        assert_eq!(scope.domain_of(sender), Some(domain));
    }
}

#[test]
fn two_plane_incast_keeps_senders_in_the_target_plane() {
    let (_dir, graph) = two_tier(4, 4, 2, 2, 2, TwoTierScope::PerPlane);
    let scope = graph.reachability_scope().unwrap();
    assert_eq!(scope.domain_count(), 2);
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    let incast = IncastScenario {
        send_interval: 16,
        ..Default::default()
    }
    .configure(&mut engine)
    .unwrap();
    let nics: Vec<u32> = (0..graph.num_vertices() as u32)
        .filter(|&v| graph.vertex(v).unwrap().node_type() == NodeType::ComputeNic)
        .collect();
    assert_eq!(incast.target, *nics.last().unwrap());
    let plane = scope.domain_of(incast.target).unwrap();
    assert_eq!(incast.senders.len(), 8);
    let expected: Vec<_> = nics
        .into_iter()
        .filter(|&index| index != incast.target && scope.domain_of(index) == Some(plane))
        .take(8)
        .collect();
    assert_eq!(incast.senders, expected);
    for &sender in &incast.senders {
        assert_eq!(scope.domain_of(sender), Some(plane), "sender {sender}");
    }
    engine.run(200);
    drain(&mut engine, 400);
    let stats = engine.stats();
    let blocked: u64 = stats.iter().map(StatFields::packets_blocked).sum();
    let generated: u64 = stats.iter().map(StatFields::packets_generated).sum();
    let delivered: u64 = stats.iter().map(StatFields::packets_delivered).sum();
    assert_eq!(blocked, 0);
    assert!(generated > 0);
    assert_eq!(delivered, generated);
}

#[test]
fn incast_without_senders_in_the_target_domain_is_rejected() {
    let (_dir, graph) = two_tier(2, 2, 1, 1, 1, TwoTierScope::Singletons);
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    let error = IncastScenario::default()
        .configure(&mut engine)
        .unwrap_err();
    match &error {
        SimError::NoSendersInDomain {
            domain, members, ..
        } => {
            assert_eq!(*members, 1);
            let domain = domain.expect("a declared domain");
            assert!(
                error.to_string().contains(&format!("domain {domain}")),
                "{error}"
            );
        }
        other => panic!("expected NoSendersInDomain, got {other:?}"),
    }
    assert!(all_inactive(&engine));

    let (_dir, graph) = two_tier(1, 1, 1, 1, 1, TwoTierScope::Global);
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    let error = IncastScenario::default()
        .configure(&mut engine)
        .unwrap_err();
    match &error {
        SimError::NoSendersInDomain {
            domain: None,
            members: 1,
            ..
        } => assert!(error.to_string().contains("global"), "{error}"),
        other => panic!("expected NoSendersInDomain over the global scope, got {other:?}"),
    }
    assert!(all_inactive(&engine));
}

#[test]
fn incast_rejects_targets_that_are_not_endpoints() {
    let (_dir, graph) = native_graph("minimal-leaf-spine");
    let leaf_port = (0..graph.num_vertices() as u32)
        .find(|&v| graph.vertex(v).unwrap().node_type() == NodeType::LeafPort)
        .unwrap();
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    let result = IncastScenario {
        target_vertex: Some(leaf_port),
        ..Default::default()
    }
    .configure(&mut engine);
    assert!(
        matches!(result, Err(SimError::NotAnEndpoint { vertex, .. }) if vertex == leaf_port),
        "{result:?}"
    );
    assert!(all_inactive(&engine));
}

#[test]
fn incast_configures_every_forwarding_vertex() {
    let (_dir, graph) = native_graph("fat-tree-k4");
    let mut engine =
        SimEngine::new(Arc::clone(&graph), UnifiedSm::new(), RoutingMode::FatTree).unwrap();
    let incast = IncastScenario::default().configure(&mut engine).unwrap();
    let senders: BTreeSet<u32> = incast.senders.iter().copied().collect();
    let mut core_ports = 0;
    for (v, config) in engine.configs().iter().enumerate() {
        let v = v as u32;
        let node_type = graph.vertex(v).unwrap().node_type();
        if node_type == NodeType::CorePort {
            core_ports += 1;
        }
        let expected = if node_type != NodeType::ComputeNic || v == incast.target {
            TAG_SWITCH
        } else if senders.contains(&v) {
            TAG_SOURCE
        } else {
            TAG_INACTIVE
        };
        assert_eq!(config.tag, expected, "vertex {v} {node_type:?}");
    }
    assert_eq!(core_ports, 16);
}

#[test]
fn fat_tree_k4_shortest_path_incast_delivers_every_packet() {
    let (_dir, graph) = native_graph("fat-tree-k4");
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    IncastScenario {
        send_interval: 16,
        ..Default::default()
    }
    .configure(&mut engine)
    .unwrap();
    engine.run(400);
    drain(&mut engine, 400);
    let balance = engine.packet_balance();
    assert!(balance.generated > 0);
    assert_eq!(balance.delivered, balance.generated, "{balance:?}");
    assert_eq!(balance.dropped, 0);
    assert_eq!(balance.blackholed, 0);
}
