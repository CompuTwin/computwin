use std::collections::BTreeSet;

use fabric_analysis::failure::{BatchFailureAnalysis, FailureSimulator};
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs,
    VertexId,
};
use tempfile::TempDir;

#[test]
fn large_public_cable_registry_keeps_stable_ids_separate_from_dense_ordinals() {
    const PUBLIC_CABLES: usize = 4_096;

    let dir = TempDir::new().unwrap();
    let left = VertexId::from_path("left");
    let right = VertexId::from_path("right");
    let owner = HierarchyNodeId::from_stable_name("failure-test-owner");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "large-cable-registry".into(),
            num_vertices: 2,
            estimated_edges: 1,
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
                "failure-test-owner",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    builder
        .add_vertex(
            left,
            VertexAttrs::new(NodeType::GenericPort, "left").with_parent_id(owner),
        )
        .unwrap();
    builder
        .add_vertex(
            right,
            VertexAttrs::new(NodeType::GenericPort, "right").with_parent_id(owner),
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    let public_names = (0..PUBLIC_CABLES)
        .map(|index| format!("opaque-public-segment-{index:05}"))
        .collect::<Vec<_>>();
    builder
        .add_edge(
            EdgeId::from_vertices(left, right, 0),
            left,
            right,
            EdgeAttrs::new("internal-logical-failure-domain", 0, 100)
                .with_segment_cable_names(public_names.clone()),
        )
        .unwrap();
    builder.finish().unwrap();

    let graph = FabricGraph::open(dir.path()).unwrap();
    let simulator = FailureSimulator::new(&graph).unwrap();
    assert!(
        simulator
            .simulate_cable_cut_by_name("unknown-public-cable")
            .is_err(),
        "an unknown cable name must not become a successful no-op cut"
    );
    let public_ids = graph.cable_ids();
    assert_eq!(public_ids.len(), PUBLIC_CABLES);
    assert_eq!(
        public_ids.iter().copied().collect::<BTreeSet<_>>().len(),
        PUBLIC_CABLES
    );
    assert!(public_ids.iter().any(|id| id.raw() > u64::from(u32::MAX)));
    assert!(!public_ids.contains(&fabric_graph::CableId::from_name(
        "internal-logical-failure-domain"
    )));

    let failures = BatchFailureAnalysis::new(&graph)
        .unwrap()
        .analyze_all_cable_failures()
        .unwrap();
    assert_eq!(failures.len(), PUBLIC_CABLES);
    assert!(failures
        .iter()
        .all(|(_, impact)| impact.failure.edges.iter().eq([0])));
}

fn graph_with_real_and_opaque_crossbar_cables(
    forwarding_public_name: &str,
    share_failure_domain: bool,
) -> TempDir {
    let dir = TempDir::new().unwrap();
    let owner = HierarchyNodeId::from_stable_name("failure-crossbar-owner");
    let left = VertexId::from_path("failure-crossbar-left");
    let right = VertexId::from_path("failure-crossbar-right");
    let forwarding = VertexId::from_path("failure-crossbar-forwarding");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "mixed-cable-failure-domains".into(),
            num_vertices: 3,
            estimated_edges: 2,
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
                "failure-crossbar-owner",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (id, node_type, path) in [
        (left, NodeType::GenericPort, "failure-crossbar-left"),
        (right, NodeType::GenericPort, "failure-crossbar-right"),
        (
            forwarding,
            NodeType::CrossbarPort,
            "failure-crossbar-forwarding",
        ),
    ] {
        builder
            .add_vertex(id, VertexAttrs::new(node_type, path).with_parent_id(owner))
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(left, right, 0),
            left,
            right,
            EdgeAttrs::new("real-group", 0, 100)
                .with_segment_cable_names(vec!["opaque-real-public-cable".into()]),
        )
        .unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(right, forwarding, 0),
            right,
            forwarding,
            EdgeAttrs::new(
                if share_failure_domain {
                    "real-group"
                } else {
                    "opaque-forwarding-group"
                },
                0,
                if share_failure_domain { 100 } else { 0 },
            )
            .with_segment_cable_names(vec![forwarding_public_name.into()]),
        )
        .unwrap();
    builder.finish().unwrap();
    dir
}

fn graph_with_components(vertices: &[&str], edges: &[(&str, &str)]) -> (FabricGraph, TempDir) {
    let dir = TempDir::new().unwrap();
    let owner = HierarchyNodeId::from_stable_name("failure-component-owner");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "failure-component-test".into(),
            num_vertices: vertices.len() as u64,
            estimated_edges: edges.len() as u64,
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
                "failure-component-owner",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for &path in vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(NodeType::GenericPort, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (ordinal, &(left, right)) in edges.iter().enumerate() {
        let left = VertexId::from_path(left);
        let right = VertexId::from_path(right);
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, 0),
                left,
                right,
                EdgeAttrs::new(format!("edge-{ordinal}"), 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    (FabricGraph::open(dir.path()).unwrap(), dir)
}

#[test]
fn removed_baseline_component_cannot_mask_partition_of_survivors() {
    let (graph, _dir) = graph_with_components(&["a", "b", "c", "d"], &[("a", "b"), ("b", "c")]);
    let simulator = FailureSimulator::new(&graph).unwrap();
    let impact = simulator
        .simulate_multi_vertex_failure([VertexId::from_path("b"), VertexId::from_path("d")]);

    assert_eq!(impact.original_components, 2);
    assert_eq!(impact.resulting_components, 2);
    assert!(
        impact.causes_partition,
        "a and c were connected before the failure"
    );
    assert_eq!(impact.isolated_vertices, 2);
}

#[test]
fn preexisting_singleton_does_not_make_noop_or_endpoint_failure_significant() {
    let (graph, _dir) = graph_with_components(&["a", "b", "c", "d"], &[("a", "b"), ("b", "c")]);
    let simulator = FailureSimulator::new(&graph).unwrap();

    let no_failure = simulator.analyze_failure(&fabric_graph::FailureSet::new());
    assert_eq!(no_failure.isolated_vertices, 0);
    assert!(!no_failure.is_significant());

    let endpoint = simulator.simulate_vertex_failure(VertexId::from_path("a"));
    assert_eq!(endpoint.resulting_components, 2);
    assert!(!endpoint.causes_partition);
    assert_eq!(endpoint.isolated_vertices, 0);
    assert!(!endpoint.is_significant());

    let removed_singleton = simulator.simulate_vertex_failure(VertexId::from_path("d"));
    assert_eq!(removed_singleton.resulting_components, 1);
    assert_eq!(removed_singleton.isolated_vertices, 0);
    assert!(!removed_singleton.is_significant());

    let critical = simulator.find_critical_vertices(None);
    assert_eq!(critical.len(), 1);
    assert_eq!(critical[0].0, graph.vertex_by_path("b").unwrap().index());
}

#[test]
fn survivor_newly_isolated_by_peer_removal_counts_but_removed_peer_does_not() {
    let (graph, _dir) = graph_with_components(&["a", "b", "d"], &[("a", "b")]);
    let simulator = FailureSimulator::new(&graph).unwrap();
    let impact = simulator.simulate_vertex_failure(VertexId::from_path("a"));

    assert!(!impact.causes_partition);
    assert_eq!(impact.isolated_vertices, 1);
    assert!(impact
        .isolated_vertex_set
        .contains(graph.vertex_by_path("b").unwrap().index()));
    assert!(!impact
        .isolated_vertex_set
        .contains(graph.vertex_by_path("a").unwrap().index()));
    assert!(!impact
        .isolated_vertex_set
        .contains(graph.vertex_by_path("d").unwrap().index()));
    assert!(impact.is_significant());
}

#[test]
fn current_graph_rejects_forwarding_disguised_as_physical_cable() {
    let dir = graph_with_real_and_opaque_crossbar_cables("opaque-forwarding-public-cable", false);
    let error = FabricGraph::open(dir.path())
        .err()
        .expect("physical forwarding must reject");
    assert!(
        error
            .to_string()
            .contains("physical cable edge cannot attach"),
        "{error}"
    );
}

/// A chain a-b-c whose two edges are the public cables `cable-ab` and
/// `cable-bc`.
fn chain_with_public_cables() -> (FabricGraph, TempDir) {
    let dir = TempDir::new().unwrap();
    let owner = HierarchyNodeId::from_stable_name("failure-group-owner");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "failure-group-test".into(),
            num_vertices: 3,
            estimated_edges: 2,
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
                "failure-group-owner",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for path in ["a", "b", "c"] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(NodeType::GenericPort, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (left, right) in [("a", "b"), ("b", "c")] {
        let name = format!("cable-{left}{right}");
        let (left, right) = (VertexId::from_path(left), VertexId::from_path(right));
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, 0),
                left,
                right,
                EdgeAttrs::new(format!("group-{name}"), 0, 100)
                    .with_segment_cable_names(vec![name]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    (FabricGraph::open(dir.path()).unwrap(), dir)
}

/// RT-ARCH-771: a group of named cables fails as the union of their failure
/// sets, and every member must resolve.
#[test]
fn cable_group_cut_is_the_union_of_its_cables() {
    let (graph, _dir) = chain_with_public_cables();
    let simulator = FailureSimulator::new(&graph).unwrap();
    let group = simulator
        .simulate_cable_cuts_by_name(&["cable-ab", "cable-bc"])
        .unwrap();
    let mut merged = fabric_graph::FailureSet::new();
    for name in ["cable-ab", "cable-bc"] {
        merged.merge(
            &graph
                .fail_cable(graph.cable_id_by_name(name).unwrap())
                .unwrap(),
        );
    }
    let expected = simulator.analyze_failure(&merged);
    assert_eq!(group.failure.edges, expected.failure.edges);
    assert_eq!(group.failure.edges.len(), 2);
    assert_eq!(group.isolated_vertices, expected.isolated_vertices);
    assert_eq!(group.lost_pairs, expected.lost_pairs);
    assert_eq!(group.resulting_components, 3);
    for single in ["cable-ab", "cable-bc"] {
        let alone = simulator.simulate_cable_cut_by_name(single).unwrap();
        assert!(group.lost_pairs >= alone.lost_pairs);
    }

    // An unknown member rejects the whole group rather than cutting only the
    // known cables. (A crossbar-attached physical cable is refused when the
    // graph opens, so it cannot reach this API.)
    assert!(
        simulator
            .simulate_cable_cuts_by_name(&["cable-ab", "no-such-cable"])
            .is_err(),
        "an unknown member must reject the whole group"
    );
}
