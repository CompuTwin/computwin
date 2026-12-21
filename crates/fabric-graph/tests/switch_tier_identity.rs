//! RT-ARCH-056: switch-tier identity. Every tiered Switch hierarchy
//! node persists its exact resolved tier ordinal, the ordered tier table
//! persists typed roles and display-only names, and corrupt evidence fails closed.
use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, GraphError, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole,
    TopologyMetadata, VertexAttrs, VertexId,
};

fn metadata(vertices: u64) -> TopologyMetadata {
    TopologyMetadata {
        name: "switch-tier-test".into(),
        num_vertices: vertices,
        estimated_edges: 0,
    }
}

fn tier(ordinal: u32, role: SwitchTierRole, name: &str) -> Option<SwitchTierAssignment> {
    Some(SwitchTierAssignment {
        ordinal,
        role,
        name: name.into(),
    })
}

/// Root, two leaves (tier 0, opaque name "omega") and one spine (tier 1,
/// opaque name "alpha"): names deliberately disagree with roles and with any
/// recognized tier vocabulary.
fn rows(tiers: [Option<SwitchTierAssignment>; 3]) -> Vec<HierarchyNodeSpec> {
    let mut rows = vec![HierarchyNodeSpec::new(
        HierarchyNodeId::from_stable_name("dc"),
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "dc",
    )];
    for (index, (name, tier)) in ["sw-a", "sw-b", "sw-c"].into_iter().zip(tiers).enumerate() {
        rows.push(
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(name),
                Some(HierarchyNodeId::from_stable_name("dc")),
                HierarchyKind::Switch,
                index as u32,
                index as u32 + 1,
                name,
            )
            .with_switch_tier(tier),
        );
    }
    rows
}

fn canonical_tiers() -> [Option<SwitchTierAssignment>; 3] {
    [
        tier(0, SwitchTierRole::Leaf, "omega"),
        tier(0, SwitchTierRole::Leaf, "omega"),
        tier(1, SwitchTierRole::Spine, "alpha"),
    ]
}

fn build_with(
    tiers: [Option<SwitchTierAssignment>; 3],
    port_types: [NodeType; 3],
) -> Result<tempfile::TempDir, GraphError> {
    let dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(dir.path(), metadata(3), 0)?;
    builder.set_typed_identity(rows(tiers), ReachabilityScopeContract::Global)?;
    for (switch, node_type) in ["sw-a", "sw-b", "sw-c"].into_iter().zip(port_types) {
        let path = format!("{switch}.p0");
        builder.add_vertex(
            VertexId::from_path(&path),
            VertexAttrs::new(node_type, &path).with_parent(switch),
        )?;
    }
    builder.vertices_complete()?;
    builder.finish()?;
    Ok(dir)
}

fn build() -> tempfile::TempDir {
    build_with(
        canonical_tiers(),
        [NodeType::LeafPort, NodeType::LeafPort, NodeType::SpinePort],
    )
    .expect("canonical tiered graph")
}

#[test]
fn graph_persists_exact_tier_ordinals_and_typed_table() {
    assert_eq!(fabric_graph::CURRENT_GRAPH_FORMAT_VERSION, 1);
    let dir = build();
    let graph = FabricGraph::open(dir.path()).unwrap();
    assert_eq!(
        graph.metadata().version,
        fabric_graph::CURRENT_GRAPH_FORMAT_VERSION
    );
    let table = graph
        .switch_tiers()
        .unwrap()
        .into_iter()
        .map(|tier| (tier.ordinal, tier.role, tier.name.to_owned()))
        .collect::<Vec<_>>();
    assert_eq!(
        table,
        [
            (0, SwitchTierRole::Leaf, "omega".to_owned()),
            (1, SwitchTierRole::Spine, "alpha".to_owned()),
        ]
    );
    for (switch, ordinal) in [("sw-a", 0), ("sw-b", 0), ("sw-c", 1)] {
        let node = graph
            .hierarchy_node(HierarchyNodeId::from_stable_name(switch))
            .unwrap()
            .unwrap();
        assert_eq!(node.switch_tier_ordinal(), Some(ordinal), "{switch}");
    }
    let root = graph
        .hierarchy_node(HierarchyNodeId::from_stable_name("dc"))
        .unwrap()
        .unwrap();
    assert_eq!(root.switch_tier_ordinal(), None);
    assert_eq!(
        std::fs::read(dir.path().join("identity/switch_tier_roles.bin")).unwrap(),
        [SwitchTierRole::Leaf as u8, SwitchTierRole::Spine as u8]
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("identity/switch_tier_names.txt")).unwrap(),
        "omega\nalpha\n"
    );
}

#[test]
fn writer_rejects_contradictory_or_misplaced_tier_evidence() {
    let leaf = [NodeType::LeafPort, NodeType::LeafPort, NodeType::SpinePort];
    // Same ordinal, different role or name.
    for tiers in [
        [
            tier(0, SwitchTierRole::Leaf, "omega"),
            tier(0, SwitchTierRole::Spine, "omega"),
            tier(1, SwitchTierRole::Spine, "alpha"),
        ],
        [
            tier(0, SwitchTierRole::Leaf, "omega"),
            tier(0, SwitchTierRole::Leaf, "renamed"),
            tier(1, SwitchTierRole::Spine, "alpha"),
        ],
        // Duplicate tier name under two ordinals.
        [
            tier(0, SwitchTierRole::Leaf, "omega"),
            tier(0, SwitchTierRole::Leaf, "omega"),
            tier(1, SwitchTierRole::Spine, "omega"),
        ],
        // Ordinal 1 has no switch (sparse table).
        [
            tier(0, SwitchTierRole::Leaf, "omega"),
            tier(0, SwitchTierRole::Leaf, "omega"),
            tier(2, SwitchTierRole::Spine, "alpha"),
        ],
    ] {
        assert!(build_with(tiers, leaf).is_err());
    }
    // A tier on a non-Switch hierarchy node.
    let dir = tempfile::tempdir().unwrap();
    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(dir.path(), metadata(0), 0).unwrap();
    let mut misplaced = rows(canonical_tiers());
    misplaced[0] = misplaced[0]
        .clone()
        .with_switch_tier(tier(0, SwitchTierRole::Leaf, "omega"));
    assert!(builder
        .set_typed_identity(misplaced, ReachabilityScopeContract::Global)
        .is_err());
}

#[test]
fn port_types_must_match_typed_tier_roles() {
    // A spine-role switch with leaf ports, and a role-typed port without a
    // tiered owner, both fail on open.
    let mismatched = build_with(
        canonical_tiers(),
        [NodeType::LeafPort, NodeType::LeafPort, NodeType::LeafPort],
    )
    .unwrap();
    assert!(FabricGraph::open(mismatched.path()).is_err());
    let untiered_owner = build_with(
        [
            tier(0, SwitchTierRole::Leaf, "omega"),
            tier(0, SwitchTierRole::Leaf, "omega"),
            None,
        ],
        [NodeType::LeafPort, NodeType::LeafPort, NodeType::SpinePort],
    )
    .unwrap();
    assert!(FabricGraph::open(untiered_owner.path()).is_err());
    // Generic role is a generic switch port.
    let generic = build_with(
        [
            tier(0, SwitchTierRole::Generic, "omega"),
            tier(0, SwitchTierRole::Generic, "omega"),
            tier(1, SwitchTierRole::Generic, "alpha"),
        ],
        [NodeType::GenericPort; 3],
    )
    .unwrap();
    assert!(FabricGraph::open(generic.path()).is_ok());
}

/// RT-ARCH-763: an empty switch-tier table admits no role-typed port. Every
/// LeafPort/SpinePort/CorePort vertex needs a tiered owner switch of that
/// role, whatever the table holds.
#[test]
fn empty_tier_table_rejects_role_typed_ports() {
    let role_typed = build_with(
        [None, None, None],
        [NodeType::LeafPort, NodeType::LeafPort, NodeType::SpinePort],
    )
    .expect("the writer stores the rows as given");
    let error = FabricGraph::open(role_typed.path())
        .err()
        .expect("role-typed ports without a tiered owner must not open")
        .to_string();
    assert!(error.contains("no tiered owner switch"), "{error}");

    let generic = build_with([None, None, None], [NodeType::GenericPort; 3]).unwrap();
    let graph = FabricGraph::open(generic.path()).expect("untiered generic ports open");
    assert!(graph.switch_tiers().unwrap().is_empty());
}

#[test]
fn corrupt_tier_artifacts_fail_closed() {
    // case: (file, mutation)
    let cases: [(&str, fn(&mut Vec<u8>)); 10] = [
        // out-of-range ordinal on sw-c (row 3, value bytes 4..8)
        ("identity/switch_tier_ordinals.bin", |b| b[3 * 8 + 4] = 7),
        // out-of-range ordinal on sw-b while every tier stays populated, so
        // only the range check (not density) can reject it
        ("identity/switch_tier_ordinals.bin", |b| b[2 * 8 + 4] = 7),
        // noncanonical presence flag
        ("identity/switch_tier_ordinals.bin", |b| b[3 * 8] = 2),
        // ordinal on the Datacenter root row
        ("identity/switch_tier_ordinals.bin", |b| b[0] = 1),
        // missing row
        ("identity/switch_tier_ordinals.bin", |b| {
            b.truncate(b.len() - 8);
        }),
        // unknown role byte
        ("identity/switch_tier_roles.bin", |b| b[1] = 9),
        // role contradicts the persisted port types
        ("identity/switch_tier_roles.bin", |b| {
            b[1] = SwitchTierRole::Core as u8
        }),
        // extra tier with no switch
        ("identity/switch_tier_roles.bin", |b| b.push(3)),
        // duplicate tier names
        ("identity/switch_tier_names.txt", |b| {
            *b = b"omega\nomega\n".to_vec();
        }),
        // name/role cardinality mismatch
        ("identity/switch_tier_names.txt", |b| {
            *b = b"omega\n".to_vec();
        }),
    ];
    for (index, (file, mutate)) in cases.into_iter().enumerate() {
        let dir = build();
        let path = dir.path().join(file);
        let mut bytes = std::fs::read(&path).unwrap();
        mutate(&mut bytes);
        std::fs::write(&path, bytes).unwrap();
        assert!(
            FabricGraph::open(dir.path()).is_err(),
            "corrupt case {index} ({file}) opened"
        );
    }
    for file in fabric_graph::SWITCH_TIER_EVIDENCE_FILES {
        let dir = build();
        std::fs::remove_file(dir.path().join(file)).unwrap();
        assert!(FabricGraph::open(dir.path()).is_err(), "missing {file}");
    }
}
