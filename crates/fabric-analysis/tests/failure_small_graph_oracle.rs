//! Exhaustive small-graph oracle for whole-GraphIR failure-impact metrics.
//!
//! The expected result is computed from an independent adjacency list and
//! pairwise reachability, without calling the production component routines.

use fabric_analysis::{FailureImpact, FailureSimulator};
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs,
    VertexId,
};
use tempfile::TempDir;

const VERTICES: usize = 4;
const POSSIBLE_EDGES: [(usize, usize); 6] = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];

fn build_graph(edge_mask: u8) -> (FabricGraph, TempDir, [VertexId; VERTICES]) {
    let directory = TempDir::new().unwrap();
    let owner = HierarchyNodeId::from_stable_name("small-graph-oracle-owner");
    let ids = std::array::from_fn(|index| VertexId::from_path(&format!("v{index}")));
    let mut builder = GraphBuilder::new(
        directory.path(),
        TopologyMetadata {
            name: format!("small-graph-oracle-{edge_mask:06b}"),
            num_vertices: VERTICES as u64,
            estimated_edges: edge_mask.count_ones() as u64,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                owner,
                None,
                HierarchyKind::Switch,
                0,
                0,
                "small-graph-oracle-owner",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (index, id) in ids.iter().copied().enumerate() {
        builder
            .add_vertex(
                id,
                VertexAttrs::new(NodeType::GenericPort, format!("v{index}")).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (slot, &(left, right)) in POSSIBLE_EDGES.iter().enumerate() {
        if edge_mask & (1 << slot) == 0 {
            continue;
        }
        let name = format!("physical-cable-{slot}");
        builder
            .add_edge(
                EdgeId::from_vertices(ids[left], ids[right], 0),
                ids[left],
                ids[right],
                EdgeAttrs::new(&name, 0, 100).with_segment_cable_names(vec![name]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    (FabricGraph::open(directory.path()).unwrap(), directory, ids)
}

#[derive(Debug, PartialEq, Eq)]
struct ExpectedImpact {
    original_components: usize,
    resulting_components: usize,
    causes_partition: bool,
    isolated_vertices: Vec<usize>,
    lost_pairs: u64,
}

/// Label each surviving vertex by component using only the authored edge list.
fn component_labels(edge_mask: u8, removed_vertices: u8) -> [Option<usize>; VERTICES] {
    let mut labels = [None; VERTICES];
    let mut next_label = 0;
    for source in 0..VERTICES {
        if removed_vertices & (1 << source) != 0 || labels[source].is_some() {
            continue;
        }
        let mut frontier = vec![source];
        labels[source] = Some(next_label);
        while let Some(vertex) = frontier.pop() {
            for (slot, &(left, right)) in POSSIBLE_EDGES.iter().enumerate() {
                if edge_mask & (1 << slot) == 0 {
                    continue;
                }
                let neighbor = if left == vertex {
                    Some(right)
                } else if right == vertex {
                    Some(left)
                } else {
                    None
                };
                if let Some(neighbor) = neighbor {
                    if removed_vertices & (1 << neighbor) == 0 && labels[neighbor].is_none() {
                        labels[neighbor] = Some(next_label);
                        frontier.push(neighbor);
                    }
                }
            }
        }
        next_label += 1;
    }
    labels
}

fn oracle(edge_mask: u8, removed_vertices: u8, removed_edges: u8) -> ExpectedImpact {
    let baseline = component_labels(edge_mask, 0);
    let after = component_labels(edge_mask & !removed_edges, removed_vertices);
    let mut lost_pairs = 0;
    let mut causes_partition = false;
    for left in 0..VERTICES {
        for right in left + 1..VERTICES {
            if baseline[left] != baseline[right] {
                continue;
            }
            if after[left].is_none() || after[left] != after[right] {
                lost_pairs += 1;
                if after[left].is_some() && after[right].is_some() {
                    causes_partition = true;
                }
            }
        }
    }
    let isolated_vertices = (0..VERTICES)
        .filter(|&vertex| {
            after[vertex].is_some()
                && (0..VERTICES)
                    .filter(|&other| baseline[other] == baseline[vertex])
                    .count()
                    > 1
                && (0..VERTICES)
                    .filter(|&other| after[other] == after[vertex])
                    .count()
                    == 1
        })
        .collect();
    ExpectedImpact {
        original_components: baseline
            .iter()
            .flatten()
            .copied()
            .max()
            .map_or(0, |n| n + 1),
        resulting_components: after.iter().flatten().copied().max().map_or(0, |n| n + 1),
        causes_partition,
        isolated_vertices,
        lost_pairs,
    }
}

fn assert_impact(
    graph: &FabricGraph,
    ids: &[VertexId; VERTICES],
    actual: &FailureImpact,
    expected: ExpectedImpact,
    case: &str,
) {
    let actual_isolated = (0..VERTICES)
        .filter(|&label| {
            let index = graph.vertex_by_id(ids[label]).unwrap().index();
            actual.isolated_vertex_set.contains(index)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        actual.original_components, expected.original_components,
        "{case}"
    );
    assert_eq!(
        actual.resulting_components, expected.resulting_components,
        "{case}"
    );
    assert_eq!(actual.causes_partition, expected.causes_partition, "{case}");
    assert_eq!(
        actual.isolated_vertices,
        expected.isolated_vertices.len() as u64,
        "{case}"
    );
    assert_eq!(actual_isolated, expected.isolated_vertices, "{case}");
    assert_eq!(actual.lost_pairs, expected.lost_pairs, "{case}");
    assert_eq!(
        actual.is_significant(),
        expected.causes_partition || !actual_isolated.is_empty(),
        "{case}"
    );
}

#[test]
fn all_four_vertex_simple_graphs_and_failure_subsets_match_independent_oracle() {
    let mut scenarios = 0;
    for edge_mask in 0..1u8 << POSSIBLE_EDGES.len() {
        let (graph, _directory, ids) = build_graph(edge_mask);
        let simulator = FailureSimulator::new(&graph).unwrap();
        for vertex_mask in 0..1u8 << VERTICES {
            for removed_edges in 0..1u8 << POSSIBLE_EDGES.len() {
                if removed_edges & !edge_mask != 0 {
                    continue;
                }
                let mut failure = graph.fail_vertices(
                    (0..VERTICES)
                        .filter(|&vertex| vertex_mask & (1 << vertex) != 0)
                        .map(|vertex| ids[vertex]),
                );
                failure.merge(
                    &graph.fail_edges(
                        POSSIBLE_EDGES
                            .iter()
                            .enumerate()
                            .filter(|(slot, _)| removed_edges & (1 << slot) != 0)
                            .map(|(_, &(left, right))| {
                                EdgeId::from_vertices(ids[left], ids[right], 0)
                            }),
                    ),
                );
                let case = format!(
                    "edges={edge_mask:06b} removed_vertices={vertex_mask:04b} removed_edges={removed_edges:06b}"
                );
                assert_impact(
                    &graph,
                    &ids,
                    &simulator.analyze_failure(&failure),
                    oracle(edge_mask, vertex_mask, removed_edges),
                    &case,
                );
                scenarios += 1;
            }
        }
        for slot in 0..POSSIBLE_EDGES.len() {
            if edge_mask & (1 << slot) == 0 {
                continue;
            }
            let case = format!("named cable cut edges={edge_mask:06b} slot={slot}");
            let impact = simulator
                .simulate_cable_cut_by_name(&format!("physical-cable-{slot}"))
                .unwrap();
            assert_eq!(impact.failure.edges.len(), 1, "{case}");
            assert_impact(
                &graph,
                &ids,
                &impact,
                oracle(edge_mask, 0, 1 << slot),
                &case,
            );
            scenarios += 1;
        }
    }
    assert_eq!(scenarios, 11_856);
}

#[test]
fn parallel_physical_cables_only_partition_after_both_routes_are_removed() {
    let directory = TempDir::new().unwrap();
    let owner = HierarchyNodeId::from_stable_name("parallel-oracle-owner");
    let ids =
        std::array::from_fn::<_, 3, _>(|index| VertexId::from_path(&format!("parallel-v{index}")));
    let mut builder = GraphBuilder::new(
        directory.path(),
        TopologyMetadata {
            name: "parallel-cable-oracle".into(),
            num_vertices: 3,
            estimated_edges: 3,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                owner,
                None,
                HierarchyKind::Switch,
                0,
                0,
                "parallel-oracle-owner",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (index, id) in ids.iter().copied().enumerate() {
        builder
            .add_vertex(
                id,
                VertexAttrs::new(NodeType::GenericPort, format!("parallel-v{index}"))
                    .with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (left, right, strand, name) in [
        (0, 1, 0, "cable-a"),
        (0, 1, 1, "cable-b"),
        (1, 2, 0, "cable-c"),
    ] {
        builder
            .add_edge(
                EdgeId::from_vertices(ids[left], ids[right], strand),
                ids[left],
                ids[right],
                EdgeAttrs::new(name, strand, 100).with_segment_cable_names(vec![name.to_string()]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();
    let simulator = FailureSimulator::new(&graph).unwrap();
    for name in ["cable-a", "cable-b"] {
        let impact = simulator.simulate_cable_cut_by_name(name).unwrap();
        assert_eq!(impact.original_components, 1, "{name}");
        assert_eq!(impact.resulting_components, 1, "{name}");
        assert_eq!(impact.lost_pairs, 0, "{name}");
        assert!(!impact.causes_partition, "{name}");
        assert_eq!(impact.isolated_vertices, 0, "{name}");
    }
    let terminal_cut = simulator.simulate_cable_cut_by_name("cable-c").unwrap();
    assert_eq!(terminal_cut.resulting_components, 2);
    assert_eq!(terminal_cut.lost_pairs, 2);
    assert!(terminal_cut.causes_partition);
    assert_eq!(terminal_cut.isolated_vertices, 1);

    let mut both_parallel = graph.fail_cable_by_name("cable-a").unwrap();
    both_parallel.merge(&graph.fail_cable_by_name("cable-b").unwrap());
    let impact = simulator.analyze_failure(&both_parallel);
    assert_eq!(impact.resulting_components, 2);
    assert_eq!(impact.lost_pairs, 2);
    assert!(impact.causes_partition);
    assert_eq!(impact.isolated_vertices, 1);
}

/// Two computes in domain 0, one compute in domain 1 and one switch port.
fn build_domain_graph(edge_mask: u8) -> (FabricGraph, TempDir, [VertexId; VERTICES]) {
    let directory = TempDir::new().unwrap();
    let hosts = HierarchyNodeId::from_stable_name("required-oracle-hosts");
    let switch = HierarchyNodeId::from_stable_name("required-oracle-switch");
    let ids = std::array::from_fn(|index| VertexId::from_path(&format!("r{index}")));
    let mut builder = GraphBuilder::new(
        directory.path(),
        TopologyMetadata {
            name: format!("required-pair-oracle-{edge_mask:06b}"),
            num_vertices: VERTICES as u64,
            estimated_edges: edge_mask.count_ones() as u64,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(hosts, None, HierarchyKind::Compute, 0, 0, "hosts"),
                HierarchyNodeSpec::new(switch, None, HierarchyKind::Switch, 1, 1, "switch"),
            ],
            ReachabilityScopeContract::Domains(vec![
                fabric_graph::ReachabilityDomain::new(vec![ids[0], ids[1]]),
                fabric_graph::ReachabilityDomain::new(vec![ids[2]]),
            ]),
        )
        .unwrap();
    for (index, id) in ids.iter().copied().enumerate() {
        let (node_type, owner) = if index < 3 {
            (NodeType::ComputeNic, hosts)
        } else {
            (NodeType::GenericPort, switch)
        };
        builder
            .add_vertex(
                id,
                VertexAttrs::new(node_type, format!("r{index}")).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (slot, &(left, right)) in POSSIBLE_EDGES.iter().enumerate() {
        if edge_mask & (1 << slot) == 0 {
            continue;
        }
        let name = format!("required-cable-{slot}");
        builder
            .add_edge(
                EdgeId::from_vertices(ids[left], ids[right], 0),
                ids[left],
                ids[right],
                EdgeAttrs::new(&name, 0, 100).with_segment_cable_names(vec![name]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    (FabricGraph::open(directory.path()).unwrap(), directory, ids)
}

/// (required pairs lost between survivors, required pairs lost with a failed
/// endpoint) by brute force over the authored edge list.
fn required_oracle(
    edge_mask: u8,
    failed_vertex: Option<usize>,
    cut_slot: Option<usize>,
) -> (u64, u64) {
    const DOMAIN: [Option<u8>; VERTICES] = [Some(0), Some(0), Some(1), None];
    let labels = |with_failure: bool| {
        let mut label: [usize; VERTICES] = std::array::from_fn(|v| v);
        for _ in 0..VERTICES {
            for (slot, &(a, b)) in POSSIBLE_EDGES.iter().enumerate() {
                if edge_mask & (1 << slot) == 0
                    || (with_failure
                        && (Some(slot) == cut_slot
                            || Some(a) == failed_vertex
                            || Some(b) == failed_vertex))
                {
                    continue;
                }
                let low = label[a].min(label[b]);
                label[a] = low;
                label[b] = low;
            }
        }
        label
    };
    let (before, after) = (labels(false), labels(true));
    let (mut lost, mut endpoint) = (0, 0);
    for a in 0..VERTICES {
        for b in a + 1..VERTICES {
            if DOMAIN[a].is_none() || DOMAIN[a] != DOMAIN[b] || before[a] != before[b] {
                continue;
            }
            if Some(a) == failed_vertex || Some(b) == failed_vertex {
                endpoint += 1;
            } else if after[a] != after[b] {
                lost += 1;
            }
        }
    }
    (lost, endpoint)
}

/// RT-ARCH-763: every single-vertex and single-cable failure reports the
/// required in-domain pairs lost between survivors and, separately, those
/// lost with a failed endpoint.
#[test]
fn required_pair_impact_matches_exhaustive_oracle() {
    for edge_mask in 0..1u8 << POSSIBLE_EDGES.len() {
        let (graph, _directory, ids) = build_domain_graph(edge_mask);
        let simulator = FailureSimulator::new(&graph).unwrap();
        for (vertex, &id) in ids.iter().enumerate() {
            let impact = simulator.simulate_vertex_failure(id);
            assert_eq!(
                (
                    impact.lost_required_pairs,
                    impact.failed_endpoint_required_pairs
                ),
                required_oracle(edge_mask, Some(vertex), None),
                "edges={edge_mask:06b} vertex={vertex}"
            );
        }
        for slot in 0..POSSIBLE_EDGES.len() {
            if edge_mask & (1 << slot) == 0 {
                continue;
            }
            let impact = simulator
                .simulate_cable_cut_by_name(&format!("required-cable-{slot}"))
                .unwrap();
            assert_eq!(
                (
                    impact.lost_required_pairs,
                    impact.failed_endpoint_required_pairs
                ),
                required_oracle(edge_mask, None, Some(slot)),
                "edges={edge_mask:06b} slot={slot}"
            );
        }
    }
}
