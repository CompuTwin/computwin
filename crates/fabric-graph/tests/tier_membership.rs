//! RT-ARCH-763: tier membership is derived per vertex, never from contiguous
//! index ranges. ComputeNic vertices are Compute; Leaf/Spine/Core ports are
//! their role's tier; a crossbar belongs to the typed role tier of the switch
//! that owns it; every other vertex (NVSwitch ports, NVLink GenericPorts,
//! crossbars of NVSwitch, GPU or compute owners) belongs to no tier.
use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec,
    NodeType, ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole, Tier,
    TopologyMetadata, VertexAttrs, VertexId,
};

const TIERS: [Tier; 4] = [Tier::Compute, Tier::Leaf, Tier::Spine, Tier::Core];

/// Vertices in this order, so a contiguous-range reading absorbs the NVSwitch
/// vertices into Leaf and the host's NVLink port and crossbar into Compute.
const VERTICES: [(&str, NodeType, &str); 9] = [
    ("leaf.p0", NodeType::LeafPort, "leaf"),
    ("leaf.p1", NodeType::LeafPort, "leaf"),
    ("leaf#crossbar", NodeType::CrossbarPort, "leaf"),
    ("nvsw.p0", NodeType::NvSwitchPort, "nvsw"),
    ("nvsw.p1", NodeType::NvSwitchPort, "nvsw"),
    ("nvsw#crossbar", NodeType::CrossbarPort, "nvsw"),
    ("host.nic0", NodeType::ComputeNic, "host"),
    ("host.nvlink_p0", NodeType::GenericPort, "host"),
    ("host#crossbar", NodeType::CrossbarPort, "host"),
];

fn interleaved_metadata() -> TopologyMetadata {
    TopologyMetadata {
        name: "interleaved-tiers".into(),
        num_vertices: 3,
        estimated_edges: 0,
    }
}

fn build() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: "tier-membership".into(),
            num_vertices: VERTICES.len() as u64,
            estimated_edges: 0,
        },
        0,
    )
    .unwrap();
    let node = HierarchyNodeId::from_stable_name;
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(node("leaf"), None, HierarchyKind::Switch, 0, 0, "leaf")
                    .with_switch_tier(Some(SwitchTierAssignment {
                        ordinal: 0,
                        role: SwitchTierRole::Leaf,
                        name: "leaf".into(),
                    })),
                HierarchyNodeSpec::new(node("nvsw"), None, HierarchyKind::NvSwitch, 1, 1, "nvsw"),
                HierarchyNodeSpec::new(node("host"), None, HierarchyKind::Compute, 2, 2, "host"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, node_type, owner) in VERTICES {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path).with_parent_id(node(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    dir
}

fn members(graph: &FabricGraph, tier: Tier) -> Vec<String> {
    graph
        .vertices_in_tier(tier)
        .map(|vertex| vertex.path().to_owned())
        .collect()
}

#[test]
fn vertices_in_tier_holds_only_typed_members() {
    let dir = build();
    let graph = FabricGraph::open(dir.path()).unwrap();
    assert_eq!(
        members(&graph, Tier::Leaf),
        ["leaf.p0", "leaf.p1", "leaf#crossbar"]
    );
    assert_eq!(members(&graph, Tier::Compute), ["host.nic0"]);
    assert!(members(&graph, Tier::Spine).is_empty());
    assert!(members(&graph, Tier::Core).is_empty());
    for vertex in graph.vertices() {
        let expected = TIERS
            .into_iter()
            .find(|&tier| members(&graph, tier).iter().any(|p| p == vertex.path()));
        assert_eq!(vertex.tier(), expected, "{}", vertex.path());
    }
    for path in [
        "nvsw.p0",
        "nvsw#crossbar",
        "host.nvlink_p0",
        "host#crossbar",
    ] {
        let vertex = graph.vertex_by_path(path).unwrap();
        assert_eq!(vertex.tier(), None, "{path}");
    }
}

/// RT-ARCH-763: meta.json is strict. A leftover `tier_ranges` key or any
/// other unknown key is rejected, never silently ignored.
#[test]
fn meta_json_with_unknown_keys_is_rejected() {
    for (key, value) in [
        (
            "tier_ranges",
            serde_json::json!({"Compute": [0u64, 4_294_967_301u64]}),
        ),
        ("producer_note", serde_json::json!("hand edited")),
    ] {
        let dir = build();
        let meta_path = dir.path().join("meta.json");
        let mut meta: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
        meta[key] = value;
        std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
        let error = FabricGraph::open(dir.path())
            .err()
            .expect("unknown meta.json keys must be rejected")
            .to_string();
        assert!(error.contains(key), "{key}: {error}");
    }
}

const SWITCHES: [&str; 3] = ["sw-a", "sw-b", "sw-c"];
const INTERLEAVED: [NodeType; 3] = [NodeType::LeafPort, NodeType::SpinePort, NodeType::LeafPort];

/// Three switches, each carrying the typed tier of its port role.
fn interleaved_rows() -> Vec<HierarchyNodeSpec> {
    let mut rows = vec![HierarchyNodeSpec::new(
        HierarchyNodeId::from_stable_name("dc"),
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "dc",
    )];
    for (index, (name, port)) in SWITCHES.into_iter().zip(INTERLEAVED).enumerate() {
        let tier = match port {
            NodeType::LeafPort => SwitchTierAssignment {
                ordinal: 0,
                role: SwitchTierRole::Leaf,
                name: "leaf".into(),
            },
            _ => SwitchTierAssignment {
                ordinal: 1,
                role: SwitchTierRole::Spine,
                name: "spine".into(),
            },
        };
        rows.push(
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(name),
                Some(HierarchyNodeId::from_stable_name("dc")),
                HierarchyKind::Switch,
                index as u32,
                index as u32 + 1,
                name,
            )
            .with_switch_tier(Some(tier)),
        );
    }
    rows
}

fn lower_interleaved(sink: &mut dyn EdgeSink) -> fabric_graph::Result<()> {
    sink.set_typed_identity(interleaved_rows(), ReachabilityScopeContract::Global)?;
    for (switch, node_type) in SWITCHES.into_iter().zip(INTERLEAVED) {
        let path = format!("{switch}.p0");
        sink.add_vertex(
            VertexId::from_path(&path),
            VertexAttrs::new(node_type, &path).with_parent(switch),
        )?;
    }
    sink.vertices_complete()
}

/// Moved from tier_contiguity.rs (RT-ARCH-743): with no tier ranges, a tier
/// may reappear after another one; membership stays exact.
#[test]
fn interleaved_tiers_build_and_keep_exact_membership() {
    let mut plan = fabric_graph::builder::GraphScratchPlanner::new_with_optional_budget(
        interleaved_metadata(),
        0,
        None,
    )
    .unwrap();
    lower_interleaved(&mut plan).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(dir.path(), interleaved_metadata(), 0)
            .unwrap();
    lower_interleaved(&mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    let members = |tier| {
        graph
            .vertices_in_tier(tier)
            .map(|v| v.index())
            .collect::<Vec<_>>()
    };
    assert_eq!(members(Tier::Leaf), [0, 2]);
    assert_eq!(members(Tier::Spine), [1]);
}
