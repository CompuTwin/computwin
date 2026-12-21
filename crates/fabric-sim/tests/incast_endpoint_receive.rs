//! RT-ARCH-170: multi-sender incast semantics for the explicit endpoint
//! receive model.
//!
//! The destination NIC runs the store-and-forward delivery machine under
//! `EndpointReceiveModel`, a named simulation assumption (buffer in packets,
//! one packet consumed per tick), not a NIC hardware fact. These regressions
//! pin where drops occur and which tier's statistics include the destination.

use std::sync::Arc;

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole,
    TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_sim::engine::{PacketBalance, RoutingMode, SimEngine};
use fabric_sim::machines::store_forward::SwitchPortState;
use fabric_sim::machines::{UnifiedSm, UnifiedStats, TAG_INACTIVE, TAG_SWITCH};
use fabric_sim::scenarios::{EndpointReceiveModel, IncastScenario};
use fabric_sim::stats::{aggregate_by_tier, StatFields, TierAggregate};
use tempfile::TempDir;

const SENDERS: usize = 8;
const TICKS: u64 = 64;

/// `SENDERS` compute NICs plus one destination NIC (the last compute vertex).
/// With `via_leaf`, every NIC attaches to one leaf port; otherwise every
/// sender attaches directly to the destination.
fn incast_graph(via_leaf: bool) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let computes = SENDERS + 1;
    let total = computes + usize::from(via_leaf);
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "rt170-incast-endpoint".into(),
            num_vertices: total as u64,
            estimated_edges: computes as u64,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("rt170-root");
    let switch = HierarchyNodeId::from_stable_name("rt170-leaf");
    let owners: Vec<_> = (0..computes)
        .map(|i| HierarchyNodeId::from_stable_name(&format!("rt170-compute-{i}")))
        .collect();
    let mut nodes = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "root",
    )];
    for (i, owner) in owners.iter().enumerate() {
        nodes.push(HierarchyNodeSpec::new(
            *owner,
            Some(root),
            HierarchyKind::Compute,
            i as u32,
            i as u32 + 1,
            format!("compute-{i}"),
        ));
    }
    if via_leaf {
        nodes.push(
            HierarchyNodeSpec::new(
                switch,
                Some(root),
                HierarchyKind::Switch,
                computes as u32,
                computes as u32 + 1,
                "leaf",
            )
            .with_switch_tier(Some(SwitchTierAssignment {
                ordinal: 0,
                role: SwitchTierRole::Leaf,
                name: "leaf".into(),
            })),
        );
    }
    builder
        .set_typed_identity(nodes, ReachabilityScopeContract::Global)
        .unwrap();
    let nics: Vec<_> = (0..computes)
        .map(|i| VertexId::from_path(&format!("nic-{i}")))
        .collect();
    for (i, nic) in nics.iter().enumerate() {
        builder
            .add_vertex(
                *nic,
                VertexAttrs::new(NodeType::ComputeNic, format!("nic-{i}"))
                    .with_parent_id(owners[i]),
            )
            .unwrap();
    }
    let leaf = VertexId::from_path("leaf-port");
    if via_leaf {
        builder
            .add_vertex(
                leaf,
                VertexAttrs::new(NodeType::LeafPort, "leaf-port").with_parent_id(switch),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    let destination = nics[SENDERS];
    let hub = if via_leaf { leaf } else { destination };
    let attached = if via_leaf {
        &nics[..]
    } else {
        &nics[..SENDERS]
    };
    for (i, nic) in attached.iter().enumerate() {
        builder
            .add_edge(
                EdgeId::from_vertices(*nic, hub, 0),
                *nic,
                hub,
                EdgeAttrs::new(format!("rt170-cable-{i}"), 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

struct Run {
    target: u32,
    leaf: Option<u32>,
    stats: Vec<UnifiedStats>,
    occupancy: Vec<u32>,
    tiers: Vec<TierAggregate>,
    balance: PacketBalance,
}

fn run(via_leaf: bool, destination_receive: EndpointReceiveModel) -> Run {
    let (_dir, graph) = incast_graph(via_leaf);
    let graph = Arc::new(graph);
    let leaf = (0..graph.num_vertices() as u32)
        .find(|&v| graph.vertex(v).unwrap().node_type() == NodeType::LeafPort);
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    let scenario = IncastScenario {
        num_senders: SENDERS,
        target_vertex: None,
        packet_size: 64,
        send_interval: 1,
        duration_ticks: TICKS,
        destination_receive,
    };
    let target = scenario.configure(&mut engine).unwrap().target;
    assert_eq!(
        graph.vertex(target).unwrap().path(),
        format!("nic-{SENDERS}"),
        "default target is the last compute NIC"
    );
    assert_eq!(engine.configs()[target as usize].tag, TAG_SWITCH);
    engine.run(TICKS);
    let stats = engine.stats().to_vec();
    let occupancy = engine
        .states()
        .iter()
        .map(|state| {
            let port: &SwitchPortState =
                bytemuck::from_bytes(&state.bytes[..std::mem::size_of::<SwitchPortState>()]);
            port.occupancy
        })
        .collect();
    let tiers = aggregate_by_tier(&engine).unwrap();
    let balance = engine.packet_balance();
    Run {
        target,
        leaf,
        stats,
        occupancy,
        tiers,
        balance,
    }
}

fn tier<'a>(run: &'a Run, name: &str) -> &'a TierAggregate {
    run.tiers
        .iter()
        .find(|aggregate| aggregate.tier == name)
        .unwrap_or_else(|| panic!("missing {name} tier"))
}

fn generated(run: &Run) -> u64 {
    run.stats.iter().map(StatFields::packets_generated).sum()
}

fn dropped(run: &Run) -> u64 {
    run.stats.iter().map(StatFields::packets_dropped).sum()
}

/// Every packet is delivered, dropped, queued, or on one of the links (at
/// most one packet per link direction per tick), exactly (RT-ARCH-756).
fn assert_conserved(run: &Run, delivered: u64, links: u64) {
    let balance = run.balance;
    assert!(balance.is_balanced(), "{balance:?}");
    assert_eq!(balance.generated, generated(run));
    assert_eq!(balance.delivered, delivered, "{balance:?}");
    assert_eq!(balance.dropped, dropped(run));
    assert_eq!(balance.blackholed, 0, "{balance:?}");
    assert_eq!(
        balance.queued,
        run.occupancy.iter().map(|&o| u64::from(o)).sum::<u64>()
    );
    assert!(balance.in_flight <= links, "{balance:?}");
}

#[test]
fn switched_incast_drops_at_leaf_port_serving_destination() {
    let run = run(true, EndpointReceiveModel::default());
    let leaf = run.leaf.expect("fixture has a leaf port") as usize;
    let target = run.target as usize;
    let destination = run.stats[target].as_switch_stats();
    let leaf_stats = run.stats[leaf].as_switch_stats();

    assert_eq!(
        generated(&run),
        SENDERS as u64 * TICKS,
        "every sender sends every tick"
    );
    // Congestion appears at the single leaf egress toward the destination.
    assert!(
        leaf_stats.packets_dropped > 0,
        "leaf port must tail-drop under incast"
    );
    assert_eq!(
        u64::from(leaf_stats.packets_dropped),
        dropped(&run),
        "all drops are at the leaf"
    );
    // Samples are post-service: a full 16-packet queue reads 15 after the dequeue.
    assert_eq!(leaf_stats.max_queue_depth, 15);
    // One inbound link delivers at most one packet per tick, which the
    // endpoint consumes in the same tick: no endpoint drops or backlog.
    assert_eq!(destination.packets_dropped, 0);
    assert_eq!(destination.max_queue_depth, 0);
    assert!(
        destination.packets_delivered > 0,
        "destination records deliveries"
    );
    assert_eq!(
        destination.packets_forwarded, 0,
        "a delivery is not forwarding"
    );
    assert_conserved(
        &run,
        u64::from(destination.packets_delivered),
        SENDERS as u64 + 1,
    );

    // The destination's queue samples, and only those, form the endpoint
    // group's queue statistics; source transitions contribute no observations.
    let compute = tier(&run, "endpoint");
    assert_eq!(compute.vertex_count, SENDERS + 1);
    assert_eq!(compute.queue_observations, TICKS);
    assert_eq!(compute.queue_observations, destination.queue_observations);
    assert_eq!(compute.queue_depth_sum, 0);
    assert_eq!(compute.avg_queue_depth, 0.0);
    assert_eq!(compute.total_packets_dropped, 0);
    let leaf_tier = tier(&run, "tier:leaf");
    assert_eq!(leaf_tier.queue_observations, TICKS);
    assert_eq!(leaf_tier.total_packets_dropped, dropped(&run));
    assert!(leaf_tier.avg_queue_depth > 0.0);
}

#[test]
fn direct_attached_incast_overflows_the_explicit_endpoint_buffer() {
    let deep = EndpointReceiveModel::default();
    assert_eq!(
        deep,
        EndpointReceiveModel {
            buffer_packets: 16,
            packets_per_tick: 1
        },
        "default assumption is unchanged"
    );
    let shallow = EndpointReceiveModel {
        buffer_packets: 4,
        ..deep
    };
    let mut delivered = Vec::new();
    let mut drops = Vec::new();
    for model in [deep, shallow] {
        let run = run(false, model);
        assert!(run.leaf.is_none());
        let destination = run.stats[run.target as usize].as_switch_stats();
        assert_eq!(generated(&run), SENDERS as u64 * TICKS);
        // Every sender feeds the destination directly, so its assumed buffer
        // is the only queue and every drop is an endpoint receive drop.
        assert!(destination.packets_dropped > 0);
        assert_eq!(u64::from(destination.packets_dropped), dropped(&run));
        // Post-service samples: a full buffer reads one less after the dequeue.
        assert_eq!(destination.max_queue_depth, model.buffer_packets - 1);
        assert_eq!(run.occupancy[run.target as usize], model.buffer_packets - 1);
        assert_conserved(
            &run,
            u64::from(destination.packets_delivered),
            SENDERS as u64,
        );

        let compute = tier(&run, "endpoint");
        assert_eq!(compute.queue_observations, TICKS);
        assert_eq!(compute.queue_depth_sum, destination.queue_depth_sum);
        assert!(compute.avg_queue_depth > 0.0);
        assert_eq!(
            compute.avg_queue_depth,
            destination.queue_depth_sum as f64 / destination.queue_observations as f64
        );
        assert_eq!(compute.total_packets_dropped, dropped(&run));
        delivered.push(destination.packets_delivered);
        drops.push(destination.packets_dropped);
    }
    // Same arrivals and a saturated one-per-tick service: the smaller assumed
    // buffer converts exactly the missing 12 slots of backlog into drops.
    assert_eq!(delivered[0], delivered[1]);
    assert_eq!(drops[1] - drops[0], 16 - 4);
}

#[test]
fn endpoint_receive_model_rejects_unsupported_assumptions() {
    for model in [
        EndpointReceiveModel {
            buffer_packets: 16,
            packets_per_tick: 0,
        },
        EndpointReceiveModel {
            buffer_packets: 16,
            packets_per_tick: 2,
        },
        EndpointReceiveModel {
            buffer_packets: 0,
            packets_per_tick: 1,
        },
        EndpointReceiveModel {
            buffer_packets: 17,
            packets_per_tick: 1,
        },
    ] {
        let (_dir, graph) = incast_graph(true);
        let mut engine =
            SimEngine::new(Arc::new(graph), UnifiedSm::new(), RoutingMode::ShortestPath).unwrap();
        let scenario = IncastScenario {
            num_senders: SENDERS,
            destination_receive: model,
            ..Default::default()
        };
        let error = scenario.configure(&mut engine).unwrap_err();
        assert!(
            error.to_string().contains("endpoint receive"),
            "{model:?}: {error}"
        );
        assert!(
            engine
                .configs()
                .iter()
                .all(|config| config.tag == TAG_INACTIVE),
            "{model:?}: rejection must not partially configure the engine"
        );
    }
}
