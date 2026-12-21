//! RT-ARCH-799: the checks over the reachability contract are stated over reachability
//! endpoints (the members of a persisted domain), so the terminals and links inside a device
//! neither make nor hide a partition or a bridge. A connected component that holds no endpoint
//! is not a partition of the contract; its number stays visible in the details.

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyKindDef,
    HierarchyKindFlags, HierarchyNodeId, HierarchyNodeSpec, NodeType, ReachabilityScopeContract,
    TopologyMetadata, VertexAttrs, VertexId, VertexKindDef, VertexKindFlags,
};
use fabric_validate::graph::{NoBridges, NoPartitions};
use fabric_validate::{CheckSeverity, GraphCheck, GraphContext};
use tempfile::TempDir;

/// Hosts `h0` and `h1` on a leaf switch. A board terminal hangs off `h0`'s port by an internal
/// link, and a second board holds two terminals joined by an internal link that nothing reaches.
/// With `second_host_cabled` false, `h1` has no cable and is a component of its own.
fn id(name: &str) -> HierarchyNodeId {
    HierarchyNodeId::from_stable_name(name)
}

fn fixture(second_host_cabled: bool) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let board = HierarchyKindDef::custom(
        "board",
        HierarchyKindFlags {
            forwarding_owner: false,
            owns_ports: true,
        },
    );
    let terminal = VertexKindDef::custom(
        "terminal",
        VertexKindFlags {
            endpoint: false,
            forwarding_hub: false,
        },
    );
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "dead-ends".into(),
            num_vertices: 10,
            estimated_edges: 8,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(id("h0"), None, HierarchyKind::Compute, 0, 0, "h0"),
                HierarchyNodeSpec::new(
                    id("h0/board"),
                    Some(id("h0")),
                    board.clone(),
                    0,
                    1,
                    "h0/board",
                ),
                HierarchyNodeSpec::new(id("h1"), None, HierarchyKind::Compute, 1, 2, "h1"),
                HierarchyNodeSpec::new(id("leaf"), None, HierarchyKind::Switch, 2, 3, "leaf"),
                HierarchyNodeSpec::new(id("island"), None, board, 3, 4, "island"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, node_type, owner) in [
        ("h0.nic0", NodeType::ComputeNic.into(), "h0"),
        ("h0/board.stub", terminal.clone(), "h0/board"),
        ("h1.nic0", NodeType::ComputeNic.into(), "h1"),
        ("leaf.p0", NodeType::GenericPort.into(), "leaf"),
        ("leaf.p1", NodeType::GenericPort.into(), "leaf"),
        ("leaf#crossbar", NodeType::CrossbarPort.into(), "leaf"),
        ("island.a", terminal.clone(), "island"),
        ("island.b", terminal, "island"),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path).with_parent_id(id(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (serial, (a, b, name)) in [("h0.nic0", "leaf.p0", "c0"), ("h1.nic0", "leaf.p1", "c1")]
        .into_iter()
        .take(if second_host_cabled { 2 } else { 1 })
        .enumerate()
    {
        let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
        builder
            .add_edge(
                EdgeId::from_vertices(a, b, serial as u16),
                a,
                b,
                EdgeAttrs::new(name, 0, 100).with_segment_cable_names(vec![name.to_string()]),
            )
            .unwrap();
    }
    for port in ["leaf.p0", "leaf.p1"] {
        let (a, b) = (
            VertexId::from_path(port),
            VertexId::from_path("leaf#crossbar"),
        );
        builder
            .add_forwarding_edge(EdgeId::from_vertices(a, b, 0), a, b, id("leaf"))
            .unwrap();
    }
    for (a, b, owner, link) in [
        ("h0.nic0", "h0/board.stub", "h0", "h0/stub"),
        ("island.a", "island.b", "island", "island/link"),
    ] {
        builder
            .add_internal_link(
                VertexId::from_path(a),
                VertexId::from_path(b),
                id(owner),
                link,
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

fn check_graph(second_host_cabled: bool) -> (TempDir, FabricGraph) {
    fixture(second_host_cabled)
}

#[test]
fn an_island_without_endpoints_is_not_a_partition() {
    let (_dir, graph) = check_graph(true);
    let result = NoPartitions.check(&GraphContext { graph: &graph });
    assert!(result.passed, "{}", result.message);
    assert!(result.message.contains("1 connected component"));
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["num_components"], 1);
    assert_eq!(details["components_without_endpoints_or_switches"], 1);
}

#[test]
fn a_component_holding_an_endpoint_is_a_partition() {
    let (_dir, graph) = check_graph(false);
    let result = NoPartitions.check(&GraphContext { graph: &graph });
    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Warning);
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["num_components"], 2);
    assert_eq!(details["components_without_endpoints_or_switches"], 1);
}

#[test]
fn dead_end_links_are_not_counted_as_bridges() {
    let (_dir, graph) = check_graph(true);
    let result = NoBridges.check(&GraphContext { graph: &graph });
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["endpoint_attachment_cable_bridges"], 2);
    assert_eq!(details["fabric_cable_bridges"], 0);
}
