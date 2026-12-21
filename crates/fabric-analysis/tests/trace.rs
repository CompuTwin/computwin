use std::path::Path;

use fabric_analysis::{trace_between_paths, TraceError};
use fabric_graph::{
    BundleId, BundleType, ConnectorType, EdgeAttrs, EdgeId, EdgeSink, FabricGraph, FailureSet,
    GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec, NodeType,
    PhysicalIndexBuilder, ReachabilityScopeContract, StrandId, SwitchTierAssignment,
    SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
};
use tempfile::TempDir;

/// Leaf tier for a Switch that owns LeafPort vertices: role-typed ports need
/// a tiered owner (RT-ARCH-763).
fn leaf_tier() -> Option<SwitchTierAssignment> {
    Some(SwitchTierAssignment {
        ordinal: 0,
        role: SwitchTierRole::Leaf,
        name: "leaf".into(),
    })
}

struct BuiltGraph {
    graph: FabricGraph,
    _dir: TempDir,
}

fn configure_test_identity(builder: &mut GraphBuilder) -> HierarchyNodeId {
    let owner = HierarchyNodeId::from_stable_name("trace-test-owner");
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(
                    owner,
                    None,
                    HierarchyKind::Compute,
                    0,
                    0,
                    "trace-test-owner",
                ),
                HierarchyNodeSpec::new(
                    trace_test_leaf(),
                    None,
                    HierarchyKind::Switch,
                    1,
                    1,
                    "trace-test-leaf",
                )
                .with_switch_tier(leaf_tier()),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    owner
}

/// Tiered leaf switch that owns the LeafPort vertices of these fixtures: a
/// role-typed port needs a tiered owner (RT-ARCH-763).
fn trace_test_leaf() -> HierarchyNodeId {
    HierarchyNodeId::from_stable_name("trace-test-leaf")
}

fn build_trace_graph() -> BuiltGraph {
    let dir = TempDir::new().unwrap();
    let metadata = TopologyMetadata {
        name: "trace-test".into(),
        num_vertices: 4,
        estimated_edges: 3,
    };
    let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
    let owner = configure_test_identity(&mut builder);

    let vertices = [
        ("server-a.nic0", NodeType::ComputeNic),
        ("panel-a.p0", NodeType::PatchPanelPort),
        ("panel-b.p0", NodeType::PatchPanelPort),
        ("server-b.nic0", NodeType::ComputeNic),
    ];
    for (path, node_type) in vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();

    add_edge(
        &mut builder,
        "server-a.nic0",
        "panel-a.p0",
        "srv-a-panel",
        0,
        100,
    );
    add_edge(
        &mut builder,
        "panel-a.p0",
        "panel-b.p0",
        "panel-jumper",
        0,
        25,
    );
    add_edge(
        &mut builder,
        "panel-b.p0",
        "server-b.nic0",
        "srv-b-panel",
        0,
        125,
    );

    builder.finish().unwrap();
    BuiltGraph {
        graph: FabricGraph::open(dir.path()).unwrap(),
        _dir: dir,
    }
}

fn build_reroute_graph() -> BuiltGraph {
    let dir = TempDir::new().unwrap();
    let metadata = TopologyMetadata {
        name: "trace-reroute-test".into(),
        num_vertices: 5,
        estimated_edges: 5,
    };
    let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
    let owner = configure_test_identity(&mut builder);

    let vertices = [
        ("a", NodeType::ComputeNic),
        ("x", NodeType::PatchPanelPort),
        ("b", NodeType::ComputeNic),
        ("y", NodeType::PatchPanelPort),
        ("z", NodeType::PatchPanelPort),
    ];
    for (path, node_type) in vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();

    add_edge(&mut builder, "a", "x", "a-x", 0, 10);
    add_edge(&mut builder, "x", "b", "x-b", 0, 10);
    add_edge(&mut builder, "a", "y", "a-y", 0, 20);
    add_edge(&mut builder, "y", "z", "y-z", 0, 20);
    add_edge(&mut builder, "z", "b", "z-b", 0, 20);

    builder.finish().unwrap();
    BuiltGraph {
        graph: FabricGraph::open(dir.path()).unwrap(),
        _dir: dir,
    }
}

fn build_physical_trace_graph() -> BuiltGraph {
    let dir = TempDir::new().unwrap();
    let metadata = TopologyMetadata {
        name: "trace-physical-test".into(),
        num_vertices: 2,
        estimated_edges: 1,
    };
    let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
    let owner = configure_test_identity(&mut builder);

    builder
        .add_vertex(
            VertexId::from_path("server.nic0"),
            VertexAttrs::new(NodeType::ComputeNic, "server.nic0").with_parent_id(owner),
        )
        .unwrap();
    builder
        .add_vertex(
            VertexId::from_path("leaf.p0"),
            VertexAttrs::new(NodeType::LeafPort, "leaf.p0").with_parent_id(trace_test_leaf()),
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    add_edge(
        &mut builder,
        "server.nic0",
        "leaf.p0",
        "cable-physical",
        0,
        300,
    );
    builder.finish().unwrap();

    write_physical_index(dir.path());

    BuiltGraph {
        graph: FabricGraph::open(dir.path()).unwrap(),
        _dir: dir,
    }
}

fn build_multisegment_trace_graph() -> BuiltGraph {
    let dir = TempDir::new().unwrap();
    let metadata = TopologyMetadata {
        name: "trace-multisegment-test".into(),
        num_vertices: 2,
        estimated_edges: 1,
    };
    let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
    let owner = configure_test_identity(&mut builder);
    for path in ["source.nic0", "target.p0"] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(NodeType::GenericPort, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    let source = VertexId::from_path("source.nic0");
    let target = VertexId::from_path("target.p0");
    builder
        .add_edge(
            EdgeId::from_vertices(source, target, 0),
            source,
            target,
            EdgeAttrs::new("internal-failure-domain", 0, 300).with_segment_cable_names([
                "patch.source.public".to_string(),
                "trunk.public".to_string(),
                "patch.target.public".to_string(),
            ]),
        )
        .unwrap();
    builder.finish().unwrap();
    BuiltGraph {
        graph: FabricGraph::open(dir.path()).unwrap(),
        _dir: dir,
    }
}

fn add_edge(
    builder: &mut GraphBuilder,
    a: &str,
    b: &str,
    cable_name: &str,
    strand_index: u16,
    length_cm: u32,
) {
    let a_id = VertexId::from_path(a);
    let b_id = VertexId::from_path(b);
    builder
        .add_edge(
            EdgeId::from_vertices(a_id, b_id, strand_index),
            a_id,
            b_id,
            EdgeAttrs::new(cable_name, strand_index, u64::from(length_cm) * 10_000_000),
        )
        .unwrap();
}

fn write_physical_index(graph_dir: &Path) {
    let mut physical = PhysicalIndexBuilder::new();
    let bundle_id = physical
        .add_bundle("bundle-a", BundleType::Conduit)
        .unwrap();
    let server_conn = physical
        .add_connector("server-conn", ConnectorType::LcDuplex)
        .unwrap();
    let leaf_conn = physical
        .add_connector("leaf-conn", ConnectorType::LcDuplex)
        .unwrap();
    let cable_id = physical
        .add_cable("cable-physical", server_conn, leaf_conn, Some(bundle_id))
        .unwrap();
    physical
        .add_strand(cable_id, 0, server_conn, 0, leaf_conn, 1, 300)
        .unwrap();
    physical.write(&graph_dir.join("physical")).unwrap();
}

#[test]
fn traces_shortest_path_between_endpoint_paths() {
    let built = build_trace_graph();

    let trace = trace_between_paths(
        &built.graph,
        "server-a.nic0",
        "server-b.nic0",
        &FailureSet::new(),
    )
    .unwrap();

    assert_eq!(trace.hop_count(), 3);
    assert_eq!(trace.cable_length_nm, Some(2_500_000_000));
    assert_eq!(
        trace
            .segments
            .iter()
            .map(|segment| segment.from.path.as_str())
            .collect::<Vec<_>>(),
        vec!["server-a.nic0", "panel-a.p0", "panel-b.p0"]
    );
    assert_eq!(
        trace
            .segments
            .iter()
            .map(|segment| segment.to.path.as_str())
            .collect::<Vec<_>>(),
        vec!["panel-a.p0", "panel-b.p0", "server-b.nic0"]
    );
    assert_eq!(
        trace
            .segments
            .iter()
            .map(|segment| segment.length_nm.unwrap())
            .collect::<Vec<_>>(),
        vec![1_000_000_000, 250_000_000, 1_250_000_000]
    );
    assert!(trace
        .segments
        .iter()
        .all(|segment| segment.physical.is_none()));
}

#[test]
fn trace_exposes_public_segment_ids_not_internal_failure_domain_identity() {
    let built = build_multisegment_trace_graph();
    let trace = trace_between_paths(&built.graph, "source.nic0", "target.p0", &FailureSet::new())
        .expect("trace exact multisegment route");

    assert_eq!(trace.segments.len(), 1);
    assert_eq!(
        trace.segments[0].public_cable_ids,
        ["patch.source.public", "trunk.public", "patch.target.public"]
    );
    assert!(!trace.segments[0]
        .public_cable_ids
        .iter()
        .any(|id| id == "internal-failure-domain"));
}

#[test]
fn trace_uses_failure_set_to_choose_next_shortest_path() {
    let built = build_reroute_graph();
    let mut failure = built.graph.fail_cable_by_name("a-x").unwrap();

    let trace = trace_between_paths(&built.graph, "a", "b", &failure).unwrap();

    assert_eq!(trace.hop_count(), 3);
    assert_eq!(
        trace
            .segments
            .iter()
            .map(|segment| segment.to.path.as_str())
            .collect::<Vec<_>>(),
        vec!["y", "z", "b"]
    );

    failure.merge(&built.graph.fail_cable_by_name("a-y").unwrap());
    let err = trace_between_paths(&built.graph, "a", "b", &failure).unwrap_err();
    assert!(matches!(err, TraceError::NoPath { .. }));
}

#[test]
#[ignore = "RT-ARCH-362: unbound physical indexes are rejected at open (RT-ARCH-368); red until a bound production physical index replaces this hand-planted one; run with --ignored"]
fn trace_enriches_segments_from_physical_index_when_available() {
    let built = build_physical_trace_graph();

    let trace =
        trace_between_paths(&built.graph, "server.nic0", "leaf.p0", &FailureSet::new()).unwrap();

    assert_eq!(trace.hop_count(), 1);
    assert_eq!(trace.cable_length_nm, Some(3_000_000_000));

    let segment = &trace.segments[0];
    assert_eq!(segment.cable_name.as_deref(), Some("cable-physical"));
    let physical = segment.physical.as_ref().expect("physical metadata");
    assert_eq!(
        physical.strand_id,
        StrandId::from_cable_position("cable-physical", 0)
    );
    assert_eq!(physical.bundle_id, Some(BundleId::from_name("bundle-a")));
    assert_eq!(physical.connector_a.name.as_deref(), Some("server-conn"));
    assert_eq!(physical.connector_a.position, 0);
    assert_eq!(physical.connector_b.name.as_deref(), Some("leaf-conn"));
    assert_eq!(physical.connector_b.position, 1);
}

/// NIC -(200 cm)- leaf.p0 -crossbar- leaf.p1 -(200 cm)- NIC: the switch's
/// internal forwarding hops carry no mechanical length, so they must not hide
/// the cable length of the whole path.
fn build_switched_trace_graph() -> BuiltGraph {
    let dir = TempDir::new().unwrap();
    let metadata = TopologyMetadata {
        name: "trace-switched-test".into(),
        num_vertices: 5,
        estimated_edges: 4,
    };
    let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
    let host_a = HierarchyNodeId::from_stable_name("host-a");
    let host_b = HierarchyNodeId::from_stable_name("host-b");
    let leaf = HierarchyNodeId::from_stable_name("leaf");
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(host_a, None, HierarchyKind::Compute, 0, 0, "host-a"),
                HierarchyNodeSpec::new(host_b, None, HierarchyKind::Compute, 1, 1, "host-b"),
                HierarchyNodeSpec::new(leaf, None, HierarchyKind::Switch, 2, 2, "leaf")
                    .with_switch_tier(leaf_tier()),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, node_type, owner) in [
        ("host-a.nic0", NodeType::ComputeNic, host_a),
        ("host-b.nic0", NodeType::ComputeNic, host_b),
        ("leaf.p0", NodeType::LeafPort, leaf),
        ("leaf.p1", NodeType::LeafPort, leaf),
        ("leaf#crossbar", NodeType::CrossbarPort, leaf),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    add_edge(&mut builder, "host-a.nic0", "leaf.p0", "a-leaf", 0, 200);
    for port in ["leaf.p0", "leaf.p1"] {
        let a = VertexId::from_path(port);
        let b = VertexId::from_path("leaf#crossbar");
        builder
            .add_forwarding_edge(EdgeId::from_vertices(a, b, 0), a, b, leaf)
            .unwrap();
    }
    add_edge(&mut builder, "leaf.p1", "host-b.nic0", "b-leaf", 0, 200);
    builder.finish().unwrap();
    BuiltGraph {
        graph: FabricGraph::open(dir.path()).unwrap(),
        _dir: dir,
    }
}

#[test]
fn switched_trace_reports_cable_length_and_logical_hops() {
    let built = build_switched_trace_graph();
    let trace = trace_between_paths(
        &built.graph,
        "host-a.nic0",
        "host-b.nic0",
        &FailureSet::new(),
    )
    .unwrap();

    assert_eq!(trace.hop_count(), 4);
    assert_eq!(trace.cable_segment_count(), 2);
    assert_eq!(trace.cable_length_nm, Some(4_000_000_000));
}

/// Two equal-length routes `a - mid - b`, the edge to `rack[10]/p` added before the edge to
/// `rack[2]/p`: the tie is the route whose vertex paths are least in natural path order from the
/// source end (RT-ARCH-1029), not the lowest edge index, so the flat trace and the term model's
/// agree on a tie.
fn build_tie_graph(names: &[&str], cable: &dyn Fn(&str, bool) -> String) -> BuiltGraph {
    let dir = TempDir::new().unwrap();
    let metadata = TopologyMetadata {
        name: "trace-tie-test".into(),
        num_vertices: names.len() as u64 + 2,
        estimated_edges: names.len() as u64 * 2,
    };
    let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
    let owner = configure_test_identity(&mut builder);
    let mut vertices = vec![("a".to_owned(), NodeType::ComputeNic)];
    vertices.extend(
        names
            .iter()
            .map(|n| ((*n).to_owned(), NodeType::PatchPanelPort)),
    );
    vertices.push(("b".to_owned(), NodeType::ComputeNic));
    for (path, node_type) in &vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(*node_type, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for name in names {
        add_edge(&mut builder, "a", name, &cable(name, true), 0, 10);
    }
    for name in names {
        add_edge(&mut builder, name, "b", &cable(name, false), 0, 10);
    }
    builder.finish().unwrap();
    BuiltGraph {
        graph: FabricGraph::open(dir.path()).unwrap(),
        _dir: dir,
    }
}

#[test]
fn a_tie_between_equal_routes_is_the_least_in_natural_path_order() {
    for names in [
        ["rack[10]/p", "rack[2]/p", "rack[9]/p"],
        ["rack[9]/p", "rack[10]/p", "rack[2]/p"],
        ["rack[2]/p", "rack[9]/p", "rack[10]/p"],
    ] {
        let built = build_tie_graph(&names, &|name, near| {
            if near {
                format!("cable/{name}/near")
            } else {
                format!("cable/{name}/far")
            }
        });
        let trace = trace_between_paths(&built.graph, "a", "b", &FailureSet::new()).unwrap();
        let via: Vec<&str> = trace.segments.iter().map(|s| s.to.path.as_str()).collect();
        assert_eq!(via, ["rack[2]/p", "b"], "edge order {names:?}");
    }
}

/// The tie is decided by each edge's own instance path, the cable's for a cable, not by the path
/// of the far port: two equal routes whose cables sort one way and whose middle ports sort the
/// other take the route of the least cable (RT-ARCH-1029).
#[test]
fn a_tie_goes_by_the_cable_path_not_the_far_port_path() {
    for names in [["m1/p", "m2/p"], ["m2/p", "m1/p"]] {
        let built = build_tie_graph(&names, &|name, near| {
            // m2's cables sort before m1's; m1's port sorts before m2's.
            let side = if name.starts_with("m1") { "zz" } else { "aa" };
            format!("{side}/{}", if near { "near" } else { "far" })
        });
        let trace = trace_between_paths(&built.graph, "a", "b", &FailureSet::new()).unwrap();
        let via: Vec<&str> = trace.segments.iter().map(|s| s.to.path.as_str()).collect();
        assert_eq!(via, ["m2/p", "b"], "edge order {names:?}");
    }
}
