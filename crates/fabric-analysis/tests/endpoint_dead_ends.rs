//! RT-ARCH-799: every analysis walks one adjacency, so a device's own terminals and the links
//! inside it hang off its ports in the graph. They lead nowhere: no reachability endpoint
//! (a member of a persisted domain) is behind them. The analyses are stated over endpoints and
//! connectivity, so those dead ends neither keep a cut-off port connected nor make a bridge,
//! and an island that holds no endpoint is not a partition of the contract.
//!
//! Fixture: hosts `h0` and `h1` on a leaf switch by cables `c0` and `c1`. A board terminal
//! hangs off `h0`'s port by an internal link (a stub), and a second board holds two terminals
//! joined by an internal link that nothing else reaches (an island).

use fabric_analysis::{
    cable_bridges, required_pair_losses, CableBridgeKind, CableGraph, FailureSimulator,
    StaticComponentIndex,
};
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyKindDef,
    HierarchyKindFlags, HierarchyNodeId, HierarchyNodeSpec, NodeType, ReachabilityScopeContract,
    TopologyMetadata, VertexAttrs, VertexId, VertexKindDef, VertexKindFlags,
};
use tempfile::TempDir;

fn id(name: &str) -> HierarchyNodeId {
    HierarchyNodeId::from_stable_name(name)
}

fn fixture() -> (TempDir, FabricGraph) {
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

fn index(graph: &FabricGraph, path: &str) -> u32 {
    graph.vertex_by_path(path).unwrap().index()
}

/// A port whose only cable fails is isolated although a stub hangs off it, and the stub, which
/// is still attached to the port, is not.
#[test]
fn a_cut_off_port_stays_isolated_although_a_stub_hangs_off_it() {
    let (_dir, graph) = fixture();
    let simulator = FailureSimulator::new(&graph).unwrap();
    let impact = simulator.simulate_cable_cut_by_name("c0").unwrap();
    let isolated: Vec<u32> = impact.isolated_vertex_set.iter().collect();
    assert_eq!(isolated, [index(&graph, "h0.nic0")]);
    assert_eq!(impact.isolated_vertices, 1);
    assert!(impact.is_significant());
    // The other host keeps its cable to the leaf, so it is not isolated; it merely lost a peer.
    assert!(!impact
        .isolated_vertex_set
        .contains(index(&graph, "h1.nic0")));
}

/// The one-pass count of every single-vertex failure agrees with the simulator: failing the
/// leaf's first port isolates the host behind it and nothing else, and failing the crossbar
/// isolates neither port, each of which still has its cable.
#[test]
fn the_one_pass_count_ignores_dead_ends_too() {
    let (_dir, graph) = fixture();
    let scope = graph.reachability_scope().unwrap();
    let losses = required_pair_losses(&graph, &scope);
    assert_eq!(
        losses[index(&graph, "leaf.p0") as usize].isolated_vertices,
        1
    );
    assert_eq!(
        losses[index(&graph, "leaf#crossbar") as usize].isolated_vertices,
        0
    );
    let simulator = FailureSimulator::new(&graph).unwrap();
    let failed = graph.fail_vertices([VertexId::from_path("leaf.p0")]);
    assert_eq!(simulator.analyze_failure(&failed).isolated_vertices, 1);
}

/// A part of the graph with no endpoint has nothing to measure a dead end against: there a
/// vertex whose only neighbor fails is isolated as before.
#[test]
fn an_island_without_endpoints_keeps_plain_adjacency() {
    let (_dir, graph) = fixture();
    let scope = graph.reachability_scope().unwrap();
    let losses = required_pair_losses(&graph, &scope);
    assert_eq!(
        losses[index(&graph, "island.a") as usize].isolated_vertices,
        1
    );
    assert_eq!(
        losses[index(&graph, "island.b") as usize].isolated_vertices,
        1
    );
}

/// Bridges separate parts that matter. The cable behind each host is an endpoint attachment; the
/// internal link to the stub and the link inside the island are dead ends, not bridges.
#[test]
fn dead_end_links_are_not_bridges() {
    let (_dir, graph) = fixture();
    let bridges = cable_bridges(&CableGraph::new(&graph).unwrap());
    let mut labels: Vec<_> = bridges
        .iter()
        .map(|bridge| (bridge.label.as_str(), bridge.kind))
        .collect();
    labels.sort_by_key(|&(label, _)| label);
    assert_eq!(
        labels,
        [
            ("c0", CableBridgeKind::EndpointAttachment),
            ("c1", CableBridgeKind::EndpointAttachment),
        ]
    );
}

/// The island is a component of the graph like any other; it is the check over the reachability
/// contract that leaves it out (see `fabric-validate`).
#[test]
fn the_island_is_a_component_of_the_one_adjacency() {
    let (_dir, graph) = fixture();
    let components = StaticComponentIndex::build(&graph).unwrap();
    assert_eq!(components.component_count(), 2);
    assert!(!components.same_component(index(&graph, "h0.nic0"), index(&graph, "island.a")));
    assert!(components.same_component(index(&graph, "h0/board.stub"), index(&graph, "h1.nic0")));
}
