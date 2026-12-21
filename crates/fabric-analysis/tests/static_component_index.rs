use fabric_analysis::connectivity::connected_components;
use std::io::{Seek, SeekFrom, Write};

use fabric_analysis::StaticComponentIndex;
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, FailureSet, GraphBuilder, HierarchyKind,
    HierarchyNodeId, HierarchyNodeSpec, NodeType, ReachabilityScopeContract, SwitchTierAssignment,
    SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
};
use tempfile::TempDir;

const VERTICES: [(&str, NodeType); 8] = [
    ("compute-a", NodeType::ComputeNic),
    ("compute-isolated", NodeType::ComputeNic),
    ("compute-c", NodeType::ComputeNic),
    ("leaf-a", NodeType::LeafPort),
    ("leaf-c", NodeType::LeafPort),
    ("spine-a", NodeType::SpinePort),
    ("core-self", NodeType::CorePort),
    ("patch-a", NodeType::PatchPanelPort),
];

#[derive(Clone, Copy)]
struct TestEdge {
    left: &'static str,
    right: &'static str,
    serial: u16,
}

const EDGES: [TestEdge; 7] = [
    TestEdge {
        left: "compute-a",
        right: "leaf-a",
        serial: 0,
    },
    // An exact parallel edge must not create a second component membership.
    TestEdge {
        left: "compute-a",
        right: "leaf-a",
        serial: 1,
    },
    TestEdge {
        left: "leaf-a",
        right: "spine-a",
        serial: 2,
    },
    TestEdge {
        left: "spine-a",
        right: "patch-a",
        serial: 3,
    },
    // Self edges contribute two CSR visits but no new component member.
    TestEdge {
        left: "patch-a",
        right: "patch-a",
        serial: 4,
    },
    TestEdge {
        left: "compute-c",
        right: "leaf-c",
        serial: 5,
    },
    TestEdge {
        left: "core-self",
        right: "core-self",
        serial: 6,
    },
];

fn owner_for(node_type: NodeType) -> HierarchyNodeId {
    match node_type {
        NodeType::ComputeNic => HierarchyNodeId::from_stable_name("opaque-compute-owner"),
        NodeType::PatchPanelPort => HierarchyNodeId::from_stable_name("opaque-panel-owner"),
        NodeType::LeafPort => HierarchyNodeId::from_stable_name("opaque-switch-owner"),
        NodeType::SpinePort => HierarchyNodeId::from_stable_name("opaque-spine-switch-owner"),
        NodeType::CorePort => HierarchyNodeId::from_stable_name("opaque-core-switch-owner"),
        other => panic!("fixture has no owner for {other:?}"),
    }
}

/// Role-typed ports need a tiered owner of that role, so each switch role has
/// its own typed tier (RT-ARCH-763).
fn switch_tier(ordinal: u32, role: SwitchTierRole, name: &str) -> Option<SwitchTierAssignment> {
    Some(SwitchTierAssignment {
        ordinal,
        role,
        name: name.into(),
    })
}

/// Build GraphIR through the production typed-identity boundary. Display
/// paths are never used to infer ownership: every vertex carries an exact
/// stable parent identity declared in the hierarchy table.
fn build_graph(edges: &[TestEdge]) -> (FabricGraph, TempDir) {
    let directory = TempDir::new().expect("create component-index graph directory");
    let compute_owner = owner_for(NodeType::ComputeNic);
    let switch_owner = owner_for(NodeType::LeafPort);
    let panel_owner = owner_for(NodeType::PatchPanelPort);
    let mut builder = GraphBuilder::new(
        directory.path(),
        TopologyMetadata {
            name: "static-component-index-adversarial".into(),
            num_vertices: VERTICES.len() as u64,
            estimated_edges: edges.len() as u64,
        },
    )
    .expect("create graph builder");
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(
                    compute_owner,
                    None,
                    HierarchyKind::Compute,
                    0,
                    0,
                    "display-name-does-not-identify-compute-owner",
                ),
                HierarchyNodeSpec::new(
                    switch_owner,
                    None,
                    HierarchyKind::Switch,
                    1,
                    1,
                    "display-name-does-not-identify-switch-owner",
                )
                .with_switch_tier(switch_tier(0, SwitchTierRole::Leaf, "leaf")),
                HierarchyNodeSpec::new(
                    panel_owner,
                    None,
                    HierarchyKind::PatchPanel,
                    2,
                    2,
                    "display-name-does-not-identify-panel-owner",
                ),
                HierarchyNodeSpec::new(
                    owner_for(NodeType::SpinePort),
                    None,
                    HierarchyKind::Switch,
                    3,
                    3,
                    "display-name-does-not-identify-spine-owner",
                )
                .with_switch_tier(switch_tier(1, SwitchTierRole::Spine, "spine")),
                HierarchyNodeSpec::new(
                    owner_for(NodeType::CorePort),
                    None,
                    HierarchyKind::Switch,
                    4,
                    4,
                    "display-name-does-not-identify-core-owner",
                )
                .with_switch_tier(switch_tier(2, SwitchTierRole::Core, "core")),
            ],
            ReachabilityScopeContract::Global,
        )
        .expect("set exact typed identity");

    for (path, node_type) in VERTICES {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path).with_parent_id(owner_for(node_type)),
            )
            .expect("add exactly owned vertex");
    }
    builder.vertices_complete().expect("finish vertices");

    for edge in edges {
        let left = VertexId::from_path(edge.left);
        let right = VertexId::from_path(edge.right);
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, edge.serial),
                left,
                right,
                EdgeAttrs::new(
                    format!("component-index-cable-{}", edge.serial),
                    edge.serial,
                    100,
                ),
            )
            .expect("add exact edge");
    }
    builder.finish().expect("finish graph");

    let graph = FabricGraph::open(directory.path()).expect("open built GraphIR");
    (graph, directory)
}

fn indexed_members(index: &StaticComponentIndex<'_>, vertex_count: u32) -> Vec<Vec<u32>> {
    index
        .components()
        .map(|(ordinal, _)| {
            (0..vertex_count)
                .filter(|&vertex| index.component_of(vertex) == Some(ordinal))
                .collect()
        })
        .collect()
}

fn compute_members(index: &StaticComponentIndex<'_>, first_vertex: u32) -> Vec<u32> {
    let ordinal = index
        .component_of(first_vertex)
        .expect("first vertex has a component");
    let mut members = index.compute_vertices(ordinal).collect::<Vec<_>>();
    members.sort_unstable();
    members
}

#[test]
fn static_index_matches_connected_components_on_disconnected_multigraph() {
    let (graph, _directory) = build_graph(&EDGES);
    let index = StaticComponentIndex::build(&graph).expect("build static component index");
    let vertex_count = u32::try_from(graph.num_vertices()).expect("fixture fits u32");

    let expected = connected_components(&graph, &FailureSet::new())
        .into_iter()
        .map(|component| component.iter().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(indexed_members(&index, vertex_count), expected);
    assert_eq!(
        expected,
        vec![vec![0, 3, 5, 7], vec![1], vec![2, 4], vec![6]]
    );

    // Parallel and self edges are all visited exactly as stored in the
    // bidirectional CSR, without affecting component cardinality.
    assert_eq!(index.adjacency_visits(), graph.num_edges() * 2);
    assert_eq!(index.component_count(), 4);
    assert!(index.same_component(0, 7));
    assert!(!index.same_component(0, 1));
    assert!(!index.same_component(vertex_count, vertex_count));
    assert_eq!(index.component_of(vertex_count), None);
}

#[test]
fn summaries_bind_exact_tier_masks_and_compute_membership() {
    let (graph, _directory) = build_graph(&EDGES);
    let index = StaticComponentIndex::build(&graph).expect("build static component index");
    let components = index.components().collect::<Vec<_>>();

    let first_vertices = components
        .iter()
        .map(|(_, summary)| summary.first_vertex)
        .collect::<Vec<_>>();
    let vertex_counts = components
        .iter()
        .map(|(_, summary)| summary.vertex_count)
        .collect::<Vec<_>>();
    assert_eq!(first_vertices, vec![0, 1, 2, 6]);
    assert_eq!(vertex_counts, vec![4, 1, 2, 1]);

    let mixed = components[0].1;
    assert!(mixed.contains_node_type(NodeType::ComputeNic));
    assert!(mixed.contains_node_type(NodeType::LeafPort));
    assert!(mixed.contains_node_type(NodeType::SpinePort));
    assert!(mixed.contains_node_type(NodeType::PatchPanelPort));
    assert!(!mixed.contains_node_type(NodeType::CorePort));

    let isolated_compute = components[1].1;
    assert!(isolated_compute.contains_node_type(NodeType::ComputeNic));
    assert!(!isolated_compute.contains_node_type(NodeType::LeafPort));

    let compute_leaf = components[2].1;
    assert!(compute_leaf.contains_node_type(NodeType::ComputeNic));
    assert!(compute_leaf.contains_node_type(NodeType::LeafPort));
    assert!(!compute_leaf.contains_node_type(NodeType::SpinePort));

    let self_loop_core = components[3].1;
    assert!(self_loop_core.contains_node_type(NodeType::CorePort));
    assert!(!self_loop_core.contains_node_type(NodeType::ComputeNic));

    assert_eq!(compute_members(&index, 0), vec![0]);
    assert_eq!(compute_members(&index, 1), vec![1]);
    assert_eq!(compute_members(&index, 2), vec![2]);
    assert!(compute_members(&index, 6).is_empty());
}

#[test]
fn component_ordinals_are_invariant_to_edge_insertion_order() {
    let (forward_graph, _forward_directory) = build_graph(&EDGES);
    let reversed_edges = EDGES.iter().rev().copied().collect::<Vec<_>>();
    let (reverse_graph, _reverse_directory) = build_graph(&reversed_edges);
    let forward =
        StaticComponentIndex::build(&forward_graph).expect("build forward component index");
    let reverse =
        StaticComponentIndex::build(&reverse_graph).expect("build reverse component index");

    assert_eq!(forward.component_count(), reverse.component_count());
    for vertex in 0..u32::try_from(VERTICES.len()).expect("fixture fits u32") {
        assert_eq!(
            forward.component_of(vertex),
            reverse.component_of(vertex),
            "component ordinal changed for vertex {vertex}"
        );
    }

    let forward_summaries = forward
        .components()
        .map(|(_, summary)| {
            (
                summary.first_vertex,
                summary.vertex_count,
                summary.compute_range.clone(),
            )
        })
        .collect::<Vec<_>>();
    let reverse_summaries = reverse
        .components()
        .map(|(_, summary)| {
            (
                summary.first_vertex,
                summary.vertex_count,
                summary.compute_range.clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(forward_summaries, reverse_summaries);
}

#[test]
fn compute_members_are_ascending_vertex_ordinals_for_branched_insertion_orders() {
    let branched_edges = [
        TestEdge {
            left: "compute-a",
            right: "spine-a",
            serial: 0,
        },
        TestEdge {
            left: "spine-a",
            right: "compute-c",
            serial: 1,
        },
        TestEdge {
            left: "spine-a",
            right: "compute-isolated",
            serial: 2,
        },
    ];
    let (forward_graph, _forward_directory) = build_graph(&branched_edges);
    let reversed_edges = branched_edges.iter().rev().copied().collect::<Vec<_>>();
    let (reverse_graph, _reverse_directory) = build_graph(&reversed_edges);
    let forward =
        StaticComponentIndex::build(&forward_graph).expect("build forward component index");
    let reverse =
        StaticComponentIndex::build(&reverse_graph).expect("build reverse component index");

    let forward_component = forward
        .component_of(0)
        .expect("branched compute component exists");
    let reverse_component = reverse
        .component_of(0)
        .expect("reversed branched compute component exists");
    assert_eq!(
        forward
            .compute_vertices(forward_component)
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(
        reverse
            .compute_vertices(reverse_component)
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
}

#[test]
fn static_index_is_bound_to_its_source_graph_at_construction() {
    let (graph, _directory) = build_graph(&EDGES);
    let index = StaticComponentIndex::build(&graph).expect("build bound component index");

    assert!(std::ptr::eq(index.graph(), &graph));
    assert_eq!(index.component_count(), 4);
    assert!(index.same_component(0, 7));
    let component = index
        .component_of(2)
        .expect("compute vertex has a component");
    assert_eq!(
        index.compute_vertices(component).collect::<Vec<_>>(),
        vec![2]
    );
}

#[test]
fn malformed_neighbor_is_rejected_when_opening_graphir() {
    let (graph, directory) = build_graph(&EDGES);
    drop(graph);

    let mut neighbors = std::fs::OpenOptions::new()
        .write(true)
        .open(directory.path().join("topology/forward.neighbors"))
        .expect("open persisted neighbor table");
    neighbors
        .seek(SeekFrom::Start(0))
        .expect("seek to first neighbor");
    neighbors
        .write_all(&(VERTICES.len() as u32).to_le_bytes())
        .expect("write an out-of-range neighbor");
    neighbors.flush().expect("flush malformed neighbor");
    drop(neighbors);

    let error = FabricGraph::open(directory.path())
        .err()
        .expect("malformed CSR must fail before component indexing");
    assert!(error.to_string().contains("neighbor"), "{error}");
}
