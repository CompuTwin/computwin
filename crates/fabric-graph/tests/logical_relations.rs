use fabric_graph::{
    EdgeId, EdgeRelation, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole,
    TopologyMetadata, VertexAttrs, VertexId,
};

/// Leaf tier for a Switch that owns LeafPort vertices: role-typed ports need
/// a tiered owner (RT-ARCH-763).
fn leaf_tier() -> Option<SwitchTierAssignment> {
    Some(SwitchTierAssignment {
        ordinal: 0,
        role: SwitchTierRole::Leaf,
        name: "leaf".into(),
    })
}

fn forwarding_graph() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let owner = HierarchyNodeId::from_stable_name("switch");
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: "logical".into(),
            num_vertices: 3,
            estimated_edges: 2,
        },
        0,
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(owner, None, HierarchyKind::Switch, 0, 0, "switch")
                    .with_switch_tier(leaf_tier()),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, kind) in [
        ("a", NodeType::LeafPort),
        ("b", NodeType::LeafPort),
        ("hub", NodeType::CrossbarPort),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(kind, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (index, path) in ["a", "b"].iter().enumerate() {
        let a = VertexId::from_path(path);
        let b = VertexId::from_path("hub");
        builder
            .add_forwarding_edge(EdgeId::from_vertices(a, b, index as u16), a, b, owner)
            .unwrap();
    }
    builder.finish().unwrap();
    dir
}

#[test]
fn logical_forwarding_round_trips_without_physical_attributes_or_cuts() {
    let dir = forwarding_graph();
    let graph = FabricGraph::open(dir.path()).unwrap();
    assert_eq!(
        graph.metadata().version,
        fabric_graph::CURRENT_GRAPH_FORMAT_VERSION
    );
    assert!(graph.cable_ids().is_empty());
    for edge in graph.edges() {
        assert_eq!(
            edge.relation(),
            EdgeRelation::InternalForwarding {
                owner: HierarchyNodeId::from_stable_name("switch")
            }
        );
        assert!(edge.attrs().is_none());
        assert!(edge.attrs_ref().is_none());
        assert!(edge.cable_id().is_none());
        assert!(edge.length_nm().is_none());
    }
    let hub = graph.vertex_by_path("hub").unwrap();
    assert_eq!(graph.neighbors(hub.index()).len(), 2);
    assert!(graph.fail_cable_by_name("CROSSBAR:switch").is_err());
}

#[test]
fn logical_relation_rejects_physical_fields_unknown_tags_and_unknown_owners() {
    for mutation in 0..4 {
        let dir = forwarding_graph();
        let path = dir.path().join(if mutation == 0 {
            "edges/cable_attrs.bin"
        } else {
            "edges/relations.bin"
        });
        let mut bytes = std::fs::read(&path).unwrap();
        match mutation {
            // A logical-only graph has no cable attribute rows (RT-ARCH-779).
            0 => bytes.extend_from_slice(&[1; 24]),
            1 => bytes[12] = 99,
            2 => bytes[..8].copy_from_slice(&123u64.to_le_bytes()),
            _ => bytes[13] = 1,
        }
        std::fs::write(path, bytes).unwrap();
        assert!(
            FabricGraph::open(dir.path()).is_err(),
            "malformed logical relation {mutation} loaded"
        );
    }
}

fn rack_incidence_graph() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let rack = HierarchyNodeId::from_stable_name("rack");
    let gpu = HierarchyNodeId::from_stable_name("gpu");
    let asic = HierarchyNodeId::from_stable_name("asic");
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: "incidence".into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
        0,
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(rack, None, HierarchyKind::Rack, 0, 0, "rack"),
                HierarchyNodeSpec::new(gpu, Some(rack), HierarchyKind::Gpu, 0, 1, "gpu"),
                HierarchyNodeSpec::new(asic, Some(rack), HierarchyKind::NvSwitch, 1, 2, "asic"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, kind, owner) in [
        ("gpu/port", NodeType::GenericPort, gpu),
        ("asic/port", NodeType::NvSwitchPort, asic),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(kind, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_internal_link(
            VertexId::from_path("gpu/port"),
            VertexId::from_path("asic/port"),
            rack,
            "rack/incidence",
        )
        .unwrap();
    builder.finish().unwrap();
    dir
}

#[test]
fn logical_incidence_round_trips_exact_identity_and_rejects_tampered_name_or_ordinal() {
    let dir = rack_incidence_graph();
    let graph = FabricGraph::open(dir.path()).unwrap();
    let edge = graph.edges().next().unwrap();
    assert_eq!(
        edge.relation(),
        EdgeRelation::InternalLink {
            owner: HierarchyNodeId::from_stable_name("rack"),
            identity: "rack/incidence".into()
        }
    );
    assert!(edge.attrs().is_none());
    assert!(graph.cable_ids().is_empty());
    assert!(graph.fail_cable_by_name("rack/incidence").is_err());
    drop(graph);
    std::fs::write(
        dir.path().join("edges/logical_names.txt"),
        "rack/replacement\n",
    )
    .unwrap();
    assert!(FabricGraph::open(dir.path()).is_err());
    let dir = rack_incidence_graph();
    let path = dir.path().join("edges/relations.bin");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[8..12].copy_from_slice(&99u32.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
    assert!(FabricGraph::open(dir.path()).is_err());
}

/// RT-ARCH-140: hub incidence is logical forwarding only. A graph that
/// spells a port-to-hub edge as a physical cable (same owner or a foreign
/// NIC), or that gives a GPU a forwarding hub, must fail closed at open.
#[test]
fn physical_cable_or_gpu_owned_hub_cannot_form_forwarding_incidence() {
    enum Case {
        SameOwnerCableToHub,
        ForeignNicCableToHub,
        GpuOwnedForwardingHub,
    }
    for case in [
        Case::SameOwnerCableToHub,
        Case::ForeignNicCableToHub,
        Case::GpuOwnedForwardingHub,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let owner = HierarchyNodeId::from_stable_name("owner");
        let host = HierarchyNodeId::from_stable_name("host");
        // A GPU carries no switch tier, so its ports are GenericPort; a
        // switch owner is a tiered leaf (RT-ARCH-763).
        let (owner_kind, owner_tier, owner_port) = match case {
            Case::GpuOwnedForwardingHub => (HierarchyKind::Gpu, None, NodeType::GenericPort),
            _ => (HierarchyKind::Switch, leaf_tier(), NodeType::LeafPort),
        };
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "hub-relation".into(),
                num_vertices: 4,
                estimated_edges: 2,
            },
        )
        .unwrap();
        builder
            .set_typed_identity(
                vec![
                    HierarchyNodeSpec::new(owner, None, owner_kind, 0, 0, "owner")
                        .with_switch_tier(owner_tier.clone()),
                    HierarchyNodeSpec::new(host, None, HierarchyKind::Compute, 1, 1, "host"),
                ],
                ReachabilityScopeContract::Global,
            )
            .unwrap();
        for (path, kind, parent) in [
            ("owner.p0", owner_port, owner),
            ("owner.p1", owner_port, owner),
            ("owner#crossbar", NodeType::CrossbarPort, owner),
            ("host.nic0", NodeType::ComputeNic, host),
        ] {
            builder
                .add_vertex(
                    VertexId::from_path(path),
                    VertexAttrs::new(kind, path).with_parent_id(parent),
                )
                .unwrap();
        }
        builder.vertices_complete().unwrap();
        let hub = VertexId::from_path("owner#crossbar");
        let p0 = VertexId::from_path("owner.p0");
        let p1 = VertexId::from_path("owner.p1");
        match case {
            Case::SameOwnerCableToHub => {
                builder
                    .add_forwarding_edge(EdgeId::from_vertices(p0, hub, 0), p0, hub, owner)
                    .unwrap();
                builder
                    .add_edge(
                        EdgeId::from_vertices(p1, hub, 1),
                        p1,
                        hub,
                        fabric_graph::EdgeAttrs::new("CROSSBAR:owner", 0, 0),
                    )
                    .unwrap();
            }
            Case::ForeignNicCableToHub => {
                let nic = VertexId::from_path("host.nic0");
                builder
                    .add_forwarding_edge(EdgeId::from_vertices(p0, hub, 0), p0, hub, owner)
                    .unwrap();
                builder
                    .add_edge(
                        EdgeId::from_vertices(nic, hub, 0),
                        nic,
                        hub,
                        fabric_graph::EdgeAttrs::new("nic-to-hub", 0, 100),
                    )
                    .unwrap();
            }
            Case::GpuOwnedForwardingHub => {
                for (index, port) in [p0, p1].into_iter().enumerate() {
                    builder
                        .add_forwarding_edge(
                            EdgeId::from_vertices(port, hub, index as u16),
                            port,
                            hub,
                            owner,
                        )
                        .unwrap();
                }
            }
        }
        builder.finish().unwrap();
        let error = FabricGraph::open(dir.path())
            .err()
            .expect("hub relation violation must fail closed at open")
            .to_string();
        let expected = match case {
            Case::GpuOwnedForwardingHub => "logical forwarding must connect one hub",
            _ => "physical cable edge cannot attach to an internal forwarding hub",
        };
        assert!(error.contains(expected), "{error}");
    }
}

/// RT-ARCH-036: a current-format `PhysicalCable` row must carry its exact
/// cable facts. Zeroing the attribute row leaves the persisted relation kind
/// physical while removing the cable identity, which must not open.
#[test]
fn physical_relation_without_cable_facts_is_rejected_at_open() {
    let dir = tempfile::tempdir().unwrap();
    let owner = HierarchyNodeId::from_stable_name("switch");
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: "physical".into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
        1,
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(owner, None, HierarchyKind::Switch, 0, 0, "switch")
                    .with_switch_tier(leaf_tier()),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for path in ["a", "b"] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(NodeType::LeafPort, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    let (a, b) = (VertexId::from_path("a"), VertexId::from_path("b"));
    builder
        .add_edge(
            EdgeId::from_vertices(a, b, 0),
            a,
            b,
            fabric_graph::EdgeAttrs::new("exact-physical-cable", 0, 100),
        )
        .unwrap();
    builder.finish().unwrap();

    let graph = FabricGraph::open(dir.path()).expect("faithful physical edge opens");
    let edge = graph.edges().next().unwrap();
    assert_eq!(edge.relation(), EdgeRelation::PhysicalCable);
    assert!(edge.cable_id().is_some());
    drop(graph);

    let path = dir.path().join("edges/cable_attrs.bin");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.iter_mut().for_each(|byte| *byte = 0);
    std::fs::write(&path, bytes).unwrap();
    let error = FabricGraph::open(dir.path())
        .err()
        .expect("physical relation without cable facts must fail closed")
        .to_string();
    assert!(error.contains("cable"), "{error}");
}

/// A Switch owning ports a and b and a hub, forwarding edges a-hub and
/// b-hub, and one physical cable a-b (rows 0, 1 and 2).
fn forwarding_and_cable_graph() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let owner = HierarchyNodeId::from_stable_name("switch");
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: "sparse".into(),
            num_vertices: 3,
            estimated_edges: 3,
        },
        1,
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(owner, None, HierarchyKind::Switch, 0, 0, "switch")
                    .with_switch_tier(leaf_tier()),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, kind) in [
        ("a", NodeType::LeafPort),
        ("b", NodeType::LeafPort),
        ("hub", NodeType::CrossbarPort),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(kind, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    let hub = VertexId::from_path("hub");
    for (index, path) in ["a", "b"].iter().enumerate() {
        let port = VertexId::from_path(path);
        builder
            .add_forwarding_edge(
                EdgeId::from_vertices(port, hub, index as u16),
                port,
                hub,
                owner,
            )
            .unwrap();
    }
    let (a, b) = (VertexId::from_path("a"), VertexId::from_path("b"));
    builder
        .add_edge(
            EdgeId::from_vertices(a, b, 0),
            a,
            b,
            fabric_graph::EdgeAttrs::new("sparse-cable", 0, 100),
        )
        .unwrap();
    builder.finish().unwrap();
    dir
}

/// RT-ARCH-779: cable attribute rows exist only for PhysicalCable edges, in
/// relation order, and each PhysicalCable relation's ordinal names its row.
#[test]
fn cable_attribute_rows_must_match_physical_relations() {
    // relations.bin rows are 16 bytes: owner u64, ordinal u32, kind u8, 3 reserved.
    let set_ordinal = |dir: &std::path::Path, row: usize, ordinal: u32| {
        let path = dir.join("edges/relations.bin");
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[row * 16 + 8..row * 16 + 12].copy_from_slice(&ordinal.to_le_bytes());
        std::fs::write(path, bytes).unwrap();
    };
    type Mutation = (&'static str, Box<dyn Fn(&std::path::Path)>);
    let mutations: Vec<Mutation> = vec![
        (
            "extra cable attribute row",
            Box::new(|dir| {
                let path = dir.join("edges/cable_attrs.bin");
                let mut bytes = std::fs::read(&path).unwrap();
                let row = bytes[..24].to_vec();
                bytes.extend_from_slice(&row);
                std::fs::write(path, bytes).unwrap();
            }),
        ),
        (
            "no cable attribute rows",
            Box::new(|dir| std::fs::write(dir.join("edges/cable_attrs.bin"), []).unwrap()),
        ),
        (
            "PhysicalCable ordinal 1",
            Box::new(move |dir| set_ordinal(dir, 2, 1)),
        ),
        (
            "InternalForwarding ordinal 1",
            Box::new(move |dir| set_ordinal(dir, 0, 1)),
        ),
    ];
    for (label, mutate) in mutations {
        let dir = forwarding_and_cable_graph();
        FabricGraph::open(dir.path()).expect("faithful sparse graph opens");
        mutate(dir.path());
        assert!(
            FabricGraph::open(dir.path()).is_err(),
            "{label}: mutated graph opened"
        );
    }
}

/// RT-ARCH-799: an internal link joins two distinct terminals inside its owner's subtree, whatever
/// the owner and the terminals are. Here a rack owns a link between two boards' terminals, and a
/// board owns a link between its own two terminals; a link whose end lies outside its owner's
/// subtree is rejected when the graph is opened.
fn board_link_graph(owner: &str, from: &str, to: &str) -> tempfile::TempDir {
    use fabric_graph::{HierarchyKindDef, HierarchyKindFlags, VertexKindDef, VertexKindFlags};
    let dir = tempfile::tempdir().unwrap();
    let id = HierarchyNodeId::from_stable_name;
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
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: "board-link".into(),
            num_vertices: 3,
            estimated_edges: 1,
        },
        0,
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(id("rack"), None, HierarchyKind::Rack, 0, 0, "rack"),
                HierarchyNodeSpec::new(
                    id("rack/a"),
                    Some(id("rack")),
                    board.clone(),
                    0,
                    1,
                    "rack/a",
                ),
                HierarchyNodeSpec::new(id("rack/b"), Some(id("rack")), board, 1, 2, "rack/b"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, parent) in [
        ("rack/a/t0", "rack/a"),
        ("rack/a/t1", "rack/a"),
        ("rack/b/t0", "rack/b"),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(terminal.clone(), path).with_parent_id(id(parent)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_internal_link(
            VertexId::from_path(from),
            VertexId::from_path(to),
            id(owner),
            &format!("{owner}/link"),
        )
        .unwrap();
    builder.finish().unwrap();
    dir
}

#[test]
fn an_internal_link_may_join_any_two_terminals_inside_its_owner() {
    for (owner, from, to) in [
        ("rack", "rack/a/t0", "rack/b/t0"),
        ("rack/a", "rack/a/t0", "rack/a/t1"),
    ] {
        let dir = board_link_graph(owner, from, to);
        let graph = FabricGraph::open(dir.path())
            .unwrap_or_else(|error| panic!("{owner} link {from}-{to}: {error}"));
        let edge = graph.edges().next().unwrap();
        assert_eq!(
            edge.relation(),
            EdgeRelation::InternalLink {
                owner: HierarchyNodeId::from_stable_name(owner),
                identity: format!("{owner}/link"),
            }
        );
    }
}

#[test]
fn an_internal_link_with_an_end_outside_its_owner_is_rejected() {
    for (owner, from, to) in [
        ("rack/a", "rack/a/t0", "rack/b/t0"),
        ("rack/b", "rack/a/t0", "rack/a/t1"),
    ] {
        let dir = board_link_graph(owner, from, to);
        let error = FabricGraph::open(dir.path())
            .err()
            .unwrap_or_else(|| panic!("{owner} link {from}-{to} must not open"))
            .to_string();
        assert!(
            error.contains("join two distinct terminals inside its owner"),
            "{error}"
        );
    }
}

/// There is one adjacency. An internal link between two terminals of an internal topology is an
/// edge of it like a cable, so every walk of the graph (degree, neighbors, edges of a vertex) sees
/// it, and the metadata counts exactly those entries.
#[test]
fn an_internal_link_between_terminals_is_in_the_one_adjacency() {
    let dir = board_link_graph("rack", "rack/a/t0", "rack/b/t0");
    let graph = FabricGraph::open(dir.path()).unwrap();
    let a = graph.vertex_by_path("rack/a/t0").unwrap();
    let b = graph.vertex_by_path("rack/b/t0").unwrap();
    assert_eq!(graph.neighbors(a.index()), [b.index()]);
    assert_eq!(graph.neighbors(b.index()), [a.index()]);
    assert_eq!(graph.neighbors_with_edges(a.index()).count(), 1);
    assert_eq!(graph.degree(a.index()), 1);
    assert_eq!(graph.edges_of(a.id()).count(), 1);
    // The unlinked terminal has no neighbor, and the table counts both directions of the link.
    let lone = graph.vertex_by_path("rack/a/t1").unwrap();
    assert!(graph.neighbors(lone.index()).is_empty());
    assert_eq!(graph.metadata().num_directed_edges, 2);
}
