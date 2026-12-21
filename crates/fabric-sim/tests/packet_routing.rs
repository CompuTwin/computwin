//! RT-ARCH-756: per-destination packet routing. Tables are O(V) per
//! destination, endpoints are never transit, equal-cost paths are split per
//! flow, and FatTree routes are valley-free over persisted switch tiers.
use std::collections::BTreeSet;
use std::sync::Arc;

use std::collections::HashMap;

use fabric_graph::{FabricGraph, NodeType, SwitchTierRole};
use fabric_sim::engine::{RoutingMode, SimEngine};
use fabric_sim::machines::store_forward::SwitchPortConfig;
use fabric_sim::machines::traffic_source::SourceConfig;
use fabric_sim::machines::{UnifiedConfig, UnifiedSm};
use fabric_sim::scenarios::IncastScenario;
use fabric_sim::stats::StatFields;

use crate::support::{drain, dual_homed, native_graph, nic, two_tier, TwoTierScope};

fn switch() -> UnifiedConfig {
    UnifiedConfig::switch(SwitchPortConfig {
        max_queue_depth: 16,
        _pad: 0,
    })
}

/// Every non-NIC vertex forwards and `dst` receives; `senders` send to `dst`.
fn flows(engine: &mut SimEngine<UnifiedSm>, graph: &FabricGraph, senders: &[u32], dst: u32) {
    for (v, config) in engine.configs_mut().iter_mut().enumerate() {
        *config = if graph.vertex(v as u32).unwrap().node_type() == NodeType::ComputeNic {
            UnifiedConfig::default()
        } else {
            switch()
        };
    }
    engine.configs_mut()[dst as usize] = switch();
    for &src in senders {
        engine.configs_mut()[src as usize] = UnifiedConfig::source(SourceConfig {
            dst,
            packet_size: 64,
            send_interval: 4,
        });
    }
}

/// A typed, global leaf-spine of more than 70,000 vertices.
fn large_two_tier() -> (tempfile::TempDir, Arc<FabricGraph>) {
    let (dir, graph) = two_tier(600, 60, 2, 2, 1, TwoTierScope::Global);
    assert!(graph.num_vertices() > 70_000, "{}", graph.num_vertices());
    (dir, graph)
}

fn incast_delivers_everything(graph: &Arc<FabricGraph>, mode: RoutingMode, senders: usize) {
    let mut engine = SimEngine::new(Arc::clone(graph), UnifiedSm::new(), mode).unwrap();
    IncastScenario {
        num_senders: senders,
        send_interval: 16,
        ..Default::default()
    }
    .configure(&mut engine)
    .unwrap();
    engine.run(400);
    drain(&mut engine, 400);
    let balance = engine.packet_balance();
    assert!(balance.generated > 0, "{mode:?}: {balance:?}");
    assert_eq!(
        balance.delivered, balance.generated,
        "{mode:?}: {balance:?}"
    );
    assert_eq!(balance.dropped, 0, "{mode:?}");
    assert_eq!(balance.blackholed, 0, "{mode:?}");
}

fn assert_linear_routing(graph: &Arc<FabricGraph>, mode: RoutingMode) {
    let mut engine = SimEngine::new(Arc::clone(graph), UnifiedSm::new(), mode).unwrap();
    let v = graph.num_vertices() as usize;
    let l = engine.links().total_links();
    // Offsets, neighbor IDs, levels and endpoint markers are structural
    // routing data. An untouched destination must not hold a cache slot.
    let idle_bytes = engine.routing().allocated_bytes();
    assert!(
        idle_bytes <= 8 * v + 4 * (l + 1),
        "{mode:?}: {idle_bytes} idle routing bytes for V={v}, L={l}"
    );
    IncastScenario {
        num_senders: 4,
        send_interval: 16,
        ..Default::default()
    }
    .configure(&mut engine)
    .unwrap();
    engine.run(200);
    drain(&mut engine, 400);
    let balance = engine.packet_balance();
    assert!(balance.generated > 0);
    assert_eq!(balance.delivered, balance.generated, "{balance:?}");
    let bytes = engine.routing().allocated_bytes();
    assert!(
        bytes <= 64 * (v + l),
        "{mode:?}: {bytes} routing bytes for V={v}, L={l}"
    );
}

#[test]
fn shortest_path_routes_graphs_above_the_former_dense_cap() {
    let (_dir, graph) = large_two_tier();
    assert_linear_routing(&graph, RoutingMode::ShortestPath);
}

#[test]
fn shortest_path_never_transits_an_endpoint() {
    let (_dir, graph, (s, x, t)) = dual_homed();
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    flows(&mut engine, &graph, &[s], t);
    engine.run(100);
    drain(&mut engine, 100);
    let stats = engine.stats();
    assert!(stats[s as usize].packets_generated() > 0);
    assert_eq!(
        stats[t as usize].packets_delivered(),
        stats[s as usize].packets_generated()
    );
    assert_eq!(stats[x as usize].packets_blackholed(), 0);
}

/// Leaf ports of the switch serving `host` that are cabled to a spine.
fn uplinks_of(graph: &FabricGraph, engine: &SimEngine<UnifiedSm>, host: u32) -> Vec<u32> {
    let leaf_port = engine.links().links_of(host)[0].neighbor_idx;
    let leaf = graph
        .vertex(leaf_port)
        .unwrap()
        .parent_device()
        .unwrap()
        .id();
    (0..graph.num_vertices() as u32)
        .filter(|&v| {
            let vertex = graph.vertex(v).unwrap();
            vertex.node_type() == NodeType::LeafPort
                && vertex.parent_device().unwrap().id() == leaf
                && engine.links().links_of(v).iter().any(|link| {
                    graph.vertex(link.neighbor_idx).unwrap().node_type() == NodeType::SpinePort
                })
        })
        .collect()
}

#[test]
fn shortest_path_spreads_flows_over_equal_cost_uplinks() {
    let (_dir, graph) = native_graph("minimal-leaf-spine");
    let senders: Vec<u32> = (0..4)
        .map(|h| nic(&graph, &format!("hosts[{h}]")))
        .collect();
    let target = nic(&graph, "hosts[7]");
    let mut used = BTreeSet::new();
    for &sender in &senders {
        let mut engine = SimEngine::new(
            Arc::clone(&graph),
            UnifiedSm::new(),
            RoutingMode::ShortestPath,
        )
        .unwrap();
        let uplinks = uplinks_of(&graph, &engine, sender);
        assert_eq!(uplinks.len(), 4);
        flows(&mut engine, &graph, &[sender], target);
        engine.run(40);
        let carrying: Vec<u32> = uplinks
            .iter()
            .copied()
            .filter(|&u| engine.stats()[u as usize].packets_forwarded() > 0)
            .collect();
        assert_eq!(carrying.len(), 1, "flow {sender} stays on one path");
        used.extend(carrying);
    }
    assert!(used.len() >= 2, "four flows used uplinks {used:?}");
}

#[test]
fn fat_tree_delivers_inter_leaf_and_cross_pod_traffic() {
    for design in ["minimal-leaf-spine", "fat-tree-k4"] {
        let (_dir, graph) = native_graph(design);
        incast_delivers_everything(&graph, RoutingMode::FatTree, 8);
    }
    // Cross-pod traffic crosses the core tier.
    let (_dir, graph) = native_graph("fat-tree-k4");
    let mut engine =
        SimEngine::new(Arc::clone(&graph), UnifiedSm::new(), RoutingMode::FatTree).unwrap();
    IncastScenario {
        send_interval: 16,
        ..Default::default()
    }
    .configure(&mut engine)
    .unwrap();
    engine.run(400);
    drain(&mut engine, 400);
    let core_forwarded: u64 = (0..graph.num_vertices() as u32)
        .filter(|&v| graph.vertex(v).unwrap().node_type() == NodeType::CorePort)
        .map(|v| engine.stats()[v as usize].packets_forwarded())
        .sum();
    assert!(core_forwarded > 0);
}

/// Level of each vertex, derived here from persisted tier roles: NICs 0,
/// Leaf/Spine/Core-owned vertices 1/2/3, anything else unknown (`None`).
fn levels(graph: &FabricGraph) -> Vec<Option<u8>> {
    let roles: Vec<SwitchTierRole> = graph
        .switch_tiers()
        .unwrap()
        .into_iter()
        .map(|tier| tier.role)
        .collect();
    (0..graph.num_vertices() as u32)
        .map(|v| {
            let vertex = graph.vertex(v).unwrap();
            if vertex.node_type() == NodeType::ComputeNic {
                return Some(0);
            }
            let mut node = vertex.parent_device().ok();
            while let Some(current) = node {
                if let Some(ordinal) = current.switch_tier_ordinal() {
                    return match roles[ordinal as usize] {
                        SwitchTierRole::Leaf => Some(1),
                        SwitchTierRole::Spine => Some(2),
                        SwitchTierRole::Core => Some(3),
                        SwitchTierRole::Generic => None,
                    };
                }
                node = current.parent();
            }
            None
        })
        .collect()
}

/// Whether every path of the engine's candidate DAG from `src` reaches
/// `dst` without rising after it fell. `None` when some path dead-ends.
fn all_paths_valley_free(
    engine: &SimEngine<UnifiedSm>,
    levels: &[Option<u8>],
    src: u32,
    dst: u32,
) -> Option<bool> {
    fn walk(
        engine: &SimEngine<UnifiedSm>,
        levels: &[Option<u8>],
        memo: &mut HashMap<(u32, bool), Option<bool>>,
        v: u32,
        dst: u32,
        descended: bool,
    ) -> Option<bool> {
        if v == dst {
            return Some(true);
        }
        if let Some(&known) = memo.get(&(v, descended)) {
            return known;
        }
        let candidates = engine.routing().candidates(v, dst);
        let mut result = Some(!candidates.is_empty());
        if candidates.is_empty() {
            result = None;
        }
        for li in candidates {
            let n = engine.links().links_of(v)[li as usize].neighbor_idx;
            let (up, down) = match (levels[v as usize], levels[n as usize]) {
                (Some(a), Some(b)) => (b > a, b < a),
                _ => (false, false),
            };
            let next = if up && descended {
                Some(false)
            } else {
                walk(engine, levels, memo, n, dst, descended || down)
            };
            result = match (result, next) {
                (None, _) | (_, None) => None,
                (Some(a), Some(b)) => Some(a && b),
            };
        }
        memo.insert((v, descended), result);
        result
    }
    walk(engine, levels, &mut HashMap::new(), src, dst, false)
}

#[test]
fn fat_tree_paths_are_valley_free() {
    let (_dir, graph) = native_graph("fat-tree-k4");
    let levels = levels(&graph);
    let nics: Vec<u32> = (0..graph.num_vertices() as u32)
        .filter(|&v| graph.vertex(v).unwrap().node_type() == NodeType::ComputeNic)
        .collect();
    assert_eq!(nics.len(), 16);
    let fat_tree =
        SimEngine::new(Arc::clone(&graph), UnifiedSm::new(), RoutingMode::FatTree).unwrap();
    let shortest = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    let mut shortest_valleys = 0;
    for &src in &nics {
        for &dst in nics.iter().filter(|&&dst| dst != src) {
            assert_eq!(
                all_paths_valley_free(&fat_tree, &levels, src, dst),
                Some(true),
                "FatTree {src} -> {dst}"
            );
            if all_paths_valley_free(&shortest, &levels, src, dst) == Some(false) {
                shortest_valleys += 1;
            }
        }
    }
    assert!(
        shortest_valleys > 0,
        "the walk must be able to find a valley: ShortestPath has none"
    );
}

#[test]
fn dragonfly_delivers_under_both_routing_modes() {
    let (_dir, graph) = native_graph("dragonfly");
    for mode in [RoutingMode::FatTree, RoutingMode::ShortestPath] {
        incast_delivers_everything(&graph, mode, 8);
    }
}

#[test]
fn fat_tree_routes_graphs_above_the_former_dense_cap() {
    let (_dir, graph) = large_two_tier();
    assert_linear_routing(&graph, RoutingMode::FatTree);
}

#[test]
fn engine_stats_ring_respects_the_default_budget() {
    use fabric_sim::machines::UnifiedStats;
    use fabric_sim::stats::DEFAULT_STATS_BUDGET_BYTES;
    let (_dir, graph) = large_two_tier();
    let mut engine = SimEngine::new(
        Arc::clone(&graph),
        UnifiedSm::new(),
        RoutingMode::ShortestPath,
    )
    .unwrap();
    IncastScenario {
        num_senders: 4,
        send_interval: 16,
        ..Default::default()
    }
    .configure(&mut engine)
    .unwrap();
    let v = graph.num_vertices() as usize;
    let capacity = DEFAULT_STATS_BUDGET_BYTES / (v * std::mem::size_of::<UnifiedStats>());
    assert!((1..100).contains(&capacity), "{capacity} snapshots");
    engine.run(1_000);
    let ring = engine.stats_collector();
    assert_eq!(ring.capacity(), capacity);
    assert_eq!(ring.count(), capacity);
    assert_eq!(ring.latest().map(|(tick, _)| tick), Some(990));
    assert_eq!(
        ring.get(0).map(|(tick, _)| tick),
        Some(990 - 10 * (capacity as u64 - 1))
    );
}

#[test]
fn fat_tree_never_transits_an_endpoint() {
    // RT-ARCH-756: the valley-free table never expands another endpoint, so
    // the idle dual-homed NIC `x` is not a shortcut between switches A and B.
    let (_dir, graph, (s, x, t)) = dual_homed();
    let mut engine =
        SimEngine::new(Arc::clone(&graph), UnifiedSm::new(), RoutingMode::FatTree).unwrap();
    flows(&mut engine, &graph, &[s], t);
    engine.run(100);
    drain(&mut engine, 100);
    let stats = engine.stats();
    assert!(stats[s as usize].packets_generated() > 0);
    assert_eq!(
        stats[t as usize].packets_delivered(),
        stats[s as usize].packets_generated()
    );
    assert_eq!(stats[x as usize].packets_blackholed(), 0);
    assert_eq!(stats[x as usize].packets_forwarded(), 0);
    assert_eq!(engine.packet_balance().dropped, 0);
    // The table itself: no route toward t enters x.
    for v in 0..graph.num_vertices() as u32 {
        if v != t && v != x {
            for link in engine.routing().candidates(v, t) {
                let n = engine.links().links_of(v)[link as usize].neighbor_idx;
                assert_ne!(n, x, "vertex {v} routes toward t through endpoint x");
            }
        }
    }
}
