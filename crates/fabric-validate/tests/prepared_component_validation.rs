use std::io::{Seek, SeekFrom, Write};

use fabric_analysis::StaticComponentIndex;
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs,
    VertexId,
};
use fabric_validate::graph::{
    FullMeshReachability, NoBridges, NoPartitions, NonBlocking, OversubscriptionMatch,
    PreparedGraphBindingError, PreparedGraphTierFacts, UniformDegree,
};
use fabric_validate::{
    run_graph_checks, run_graph_checks_prepared, run_graph_checks_with_prepared_tiers,
    validate_all, validate_all_prepared, GraphCheck, GraphContext,
};
use tempfile::TempDir;

fn build_graph(
    name: &str,
    vertex_count: usize,
    edges: &[(usize, usize)],
) -> (FabricGraph, TempDir) {
    let directory = TempDir::new().expect("create prepared-validation directory");
    let mut builder = GraphBuilder::new(
        directory.path(),
        TopologyMetadata {
            name: name.into(),
            num_vertices: vertex_count as u64,
            estimated_edges: edges.len() as u64,
        },
    )
    .expect("create graph builder");

    // Even fixture vertices are compute NICs and odd ones are leaf ports.
    let compute_count = vertex_count.div_ceil(2);
    let index_of = |vertex: usize| {
        if vertex % 2 == 0 {
            vertex / 2
        } else {
            compute_count + vertex / 2
        }
    };
    let mut in_index_order = (0..vertex_count).collect::<Vec<_>>();
    in_index_order.sort_by_key(|&vertex| index_of(vertex));

    let hierarchy = in_index_order
        .iter()
        .map(|&vertex| {
            let node_type = if vertex % 2 == 0 {
                NodeType::ComputeNic
            } else {
                NodeType::LeafPort
            };
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(&format!("{name}-owner-{vertex}")),
                None,
                if node_type == NodeType::ComputeNic {
                    HierarchyKind::Compute
                } else {
                    HierarchyKind::Switch
                },
                index_of(vertex) as u32,
                index_of(vertex) as u32,
                format!("owner-{vertex}"),
            )
            .with_switch_tier((node_type == NodeType::LeafPort).then(|| {
                fabric_graph::SwitchTierAssignment {
                    ordinal: 0,
                    role: fabric_graph::SwitchTierRole::Leaf,
                    name: "fixture-leaf".into(),
                }
            }))
        })
        .collect::<Vec<_>>();
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .expect("set exact reachability scope");

    for &vertex in &in_index_order {
        let path = format!("{name}-vertex-{vertex}");
        let node_type = if vertex % 2 == 0 {
            NodeType::ComputeNic
        } else {
            NodeType::LeafPort
        };
        builder
            .add_vertex(
                VertexId::from_path(&path),
                VertexAttrs::new(node_type, &path).with_parent_id(
                    HierarchyNodeId::from_stable_name(&format!("{name}-owner-{vertex}")),
                ),
            )
            .expect("add vertex");
    }
    builder.vertices_complete().expect("finish vertices");

    for (serial, &(left, right)) in edges.iter().enumerate() {
        let left_id = VertexId::from_path(&format!("{name}-vertex-{left}"));
        let right_id = VertexId::from_path(&format!("{name}-vertex-{right}"));
        builder
            .add_edge(
                EdgeId::from_vertices(left_id, right_id, serial as u16),
                left_id,
                right_id,
                EdgeAttrs::new(format!("cable-{serial}"), serial as u16, 100),
            )
            .expect("add edge");
    }
    builder.finish().expect("finish graph");

    let graph = FabricGraph::open(directory.path()).expect("open graph");
    (graph, directory)
}

fn component_checks() -> Vec<Box<dyn GraphCheck>> {
    vec![Box::new(FullMeshReachability), Box::new(NoPartitions)]
}

fn tier_checks() -> Vec<Box<dyn GraphCheck>> {
    vec![
        Box::new(OversubscriptionMatch {
            expected_leaf_to_spine: 1.0,
        }),
        Box::new(NonBlocking),
        Box::new(UniformDegree),
    ]
}

#[test]
fn prepared_tier_checks_share_one_exact_vertex_scan_and_match_independent_oracles() {
    // Standalone GraphIR lacks authoritative active-pair and rate evidence, so
    // both lane checks must fail identically with or without prepared facts.
    let (graph, _directory) = build_graph("tier-parity", 4, &[(0, 1), (2, 1), (0, 3)]);
    let components = StaticComponentIndex::build(&graph).expect("build component projection");
    let facts = PreparedGraphTierFacts::build(&graph).expect("prepare exact tier facts");
    assert_eq!(facts.preparation_passes(), 1);
    assert_eq!(facts.vertex_visits(), graph.num_vertices());

    let oracle = tier_checks()
        .iter()
        .map(|check| check.check(&GraphContext { graph: &graph }))
        .collect::<Vec<_>>();
    let prepared = run_graph_checks_with_prepared_tiers(&tier_checks(), &components, &facts)
        .expect("facts are exactly bound to this graph");
    assert_eq!(
        serde_json::to_value(&prepared).unwrap(),
        serde_json::to_value(&oracle).unwrap()
    );
    assert_eq!(prepared[0].check_name(), "graph.oversubscription_match");
    assert_eq!(prepared[1].check_name(), "graph.non_blocking");
    assert_eq!(prepared[2].check_name(), "graph.uniform_degree");
    assert_eq!(
        prepared[0].details.as_ref().unwrap()["reason_code"],
        "graphir_lane_evidence_unavailable"
    );
    assert_eq!(
        prepared[1].details.as_ref().unwrap()["reason_code"],
        "graphir_lane_evidence_unavailable"
    );
}

#[test]
fn prepared_tier_facts_reject_a_different_exact_graph() {
    let (left, _left_directory) = build_graph("left", 2, &[(0, 1)]);
    let (right, _right_directory) = build_graph("right", 2, &[(0, 1)]);
    let components = StaticComponentIndex::build(&right).expect("build right projection");
    let facts = PreparedGraphTierFacts::build(&left).expect("prepare left tier facts");

    let error = run_graph_checks_with_prepared_tiers(&tier_checks(), &components, &facts)
        .expect_err("facts from another graph must fail closed");
    assert!(error.to_string().contains("different graph"), "{error}");
}

#[test]
fn prepared_tier_facts_reject_a_restored_same_inode_mutation() {
    let (graph, directory) = build_graph("snapshot", 4, &[(0, 1), (2, 1), (0, 3)]);
    let components = StaticComponentIndex::build(&graph).expect("build component projection");
    let facts = PreparedGraphTierFacts::build(&graph).expect("prepare exact tier facts");
    let neighbors_path = directory.path().join("topology/forward.neighbors");
    let original = std::fs::read(&neighbors_path).expect("read retained neighbor rows");
    let mut changed = original.clone();
    changed[0] ^= 1;
    let mut neighbors = std::fs::OpenOptions::new()
        .write(true)
        .open(&neighbors_path)
        .expect("open retained neighbor rows");
    // The snapshot identifies a retained file by size, inode, mtime and ctime; a rewrite stamped
    // with the stamps the file already had is invisible to it (RT-ARCH-917); so the rewrite is
    // repeated until the filesystem stamps it.
    let stamps = |file: &std::fs::File| {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata().expect("stat retained neighbor rows");
        (
            metadata.modified().expect("mtime of neighbor rows"),
            metadata.ctime(),
            metadata.ctime_nsec(),
        )
    };
    let stamped_at_open = stamps(&neighbors);
    let started = std::time::Instant::now();
    loop {
        neighbors
            .seek(SeekFrom::Start(0))
            .expect("seek neighbor rows");
        neighbors
            .write_all(&changed)
            .expect("mutate retained neighbor rows");
        neighbors.flush().expect("flush mutation");
        neighbors
            .seek(SeekFrom::Start(0))
            .expect("rewind neighbor rows");
        neighbors
            .write_all(&original)
            .expect("restore retained neighbor rows");
        neighbors.flush().expect("flush restoration");
        neighbors.sync_all().expect("sync restored neighbor rows");
        if stamps(&neighbors) != stamped_at_open {
            break;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the filesystem did not change the file's mtime or ctime in 10 s of rewrites"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    let error = run_graph_checks_with_prepared_tiers(&tier_checks(), &components, &facts)
        .expect_err("same-inode mutation must invalidate prepared facts after byte restoration");
    assert!(
        matches!(error, PreparedGraphBindingError::Snapshot(_)),
        "{error}"
    );
    let rebuild_error = PreparedGraphTierFacts::build(&graph)
        .err()
        .expect("the changed retained snapshot must also reject a new aggregation");
    assert!(
        matches!(rebuild_error, PreparedGraphBindingError::Snapshot(_)),
        "{rebuild_error}"
    );
}

#[test]
fn prepared_component_checks_match_legacy_results_with_one_exact_scan() {
    let (graph, _directory) = build_graph("parity", 4, &[(0, 1), (2, 3)]);
    let components =
        StaticComponentIndex::build(&graph).expect("build shared component projection");
    assert_eq!(components.adjacency_visits(), graph.num_edges() * 2);
    assert!(std::ptr::eq(components.graph(), &graph));

    let legacy = run_graph_checks(&component_checks(), &GraphContext { graph: &graph });
    let shared = run_graph_checks_prepared(&component_checks(), &components);
    assert_eq!(
        serde_json::to_value(shared).expect("serialize prepared results"),
        serde_json::to_value(legacy).expect("serialize legacy results")
    );
    assert_eq!(components.adjacency_visits(), graph.num_edges() * 2);

    let legacy_report = validate_all(&component_checks(), Some(&GraphContext { graph: &graph }));
    let prepared_report = validate_all_prepared(&component_checks(), Some(&components));
    assert_eq!(
        serde_json::to_value(prepared_report.checks()).unwrap(),
        serde_json::to_value(legacy_report.checks()).unwrap()
    );
}

#[test]
fn prepared_path_leaves_bridge_detection_on_its_independent_tarjan_check() {
    let (graph, _directory) = build_graph("bridge", 4, &[(0, 1), (1, 2), (2, 3)]);
    let components =
        StaticComponentIndex::build(&graph).expect("build shared component projection");
    let checks: Vec<Box<dyn GraphCheck>> = vec![Box::new(NoBridges)];

    let legacy = run_graph_checks(&checks, &GraphContext { graph: &graph });
    let shared = run_graph_checks_prepared(&checks, &components);
    assert_eq!(
        serde_json::to_value(&shared).unwrap(),
        serde_json::to_value(&legacy).unwrap()
    );
    assert!(
        !legacy[0].passed,
        "the chain must contain Tarjan bridge findings"
    );
}

#[test]
fn malformed_graph_fails_closed_before_prepared_validation() {
    let (graph, directory) = build_graph("malformed", 4, &[(0, 1), (2, 3)]);
    drop(graph);

    let mut neighbors = std::fs::OpenOptions::new()
        .write(true)
        .open(directory.path().join("topology/forward.neighbors"))
        .expect("open neighbor table");
    neighbors
        .seek(SeekFrom::Start(0))
        .expect("seek neighbor table");
    neighbors
        .write_all(&4u32.to_le_bytes())
        .expect("persist out-of-range neighbor");
    neighbors.flush().expect("flush malformed graph");
    drop(neighbors);

    let error = FabricGraph::open(directory.path())
        .err()
        .expect("malformed CSR must fail before prepared validation");
    assert!(error.to_string().contains("neighbor"), "{error}");
}
