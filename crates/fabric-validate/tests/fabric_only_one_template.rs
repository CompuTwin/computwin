//! RT-ARCH-988: one check, one message template, at every scale. A domain of NICs on one board
//! (inside a computer) and a domain of NICs in three racks are assessed by the same
//! `graph.fabric_only_reachability`, with the same words. In both, a host that is no member's
//! enclosure is never a path between the members; the computer that encloses a whole domain is
//! no obstacle to it.

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyKindDef,
    HierarchyKindFlags, HierarchyNodeId, HierarchyNodeSpec, NodeType, ReachabilityDomain,
    ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole, TopologyMetadata, VertexAttrs,
    VertexId,
};
use fabric_validate::graph::FabricOnlyReachability;
use fabric_validate::{CheckResult, GraphCheck, GraphContext};

#[derive(Clone, Copy)]
enum Scale {
    /// Three NICs on one board of one computer; two switch chips on the board.
    Board,
    /// Three NICs in three computers in three racks; two top-of-rack switches.
    Racks,
}

#[derive(Clone, Copy)]
enum Bridge {
    /// A cable joins the two switches.
    Cable,
    /// Only another computer's crossbar joins them.
    Host,
    /// Nothing joins them.
    None,
    /// Only a switch part inside the computer `host-main` joins them: the computer that encloses
    /// the board, and a computer outside the racks.
    EnclosingHost,
}

type Raw = (String, Option<String>, HierarchyKindDef);

fn node(name: &str, parent: Option<&str>, kind: impl Into<HierarchyKindDef>, _order: u32) -> Raw {
    (name.to_string(), parent.map(str::to_string), kind.into())
}

fn switch(name: &str, parent: &str, order: u32) -> Raw {
    node(name, Some(parent), HierarchyKind::Switch, order)
}

/// The rows in the order given (a parent precedes its children): ordinals among siblings and
/// the traversal order follow the position.
fn finish(rows: Vec<Raw>) -> Vec<HierarchyNodeSpec> {
    let mut siblings = std::collections::HashMap::<Option<String>, u32>::new();
    rows.into_iter()
        .enumerate()
        .map(|(position, (name, parent, kind))| {
            let ordinal = siblings.entry(parent.clone()).or_default();
            let order = *ordinal;
            *ordinal += 1;
            let is_switch = kind == HierarchyKind::Switch;
            let spec = HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(&name),
                parent.as_deref().map(HierarchyNodeId::from_stable_name),
                kind,
                order,
                position as u32,
                name.as_str(),
            );
            spec.with_switch_tier(is_switch.then(|| SwitchTierAssignment {
                ordinal: 0,
                role: SwitchTierRole::Leaf,
                name: "leaf".into(),
            }))
        })
        .collect()
}

fn graph(scale: Scale, bridge: Bridge) -> (tempfile::TempDir, FabricGraph) {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("one-template.graph");
    let board_kind = HierarchyKindDef::custom(
        "board",
        HierarchyKindFlags {
            forwarding_owner: false,
            owns_ports: true,
        },
    );
    // (name, parent, kind)
    let mut hierarchy = vec![node("root", None, HierarchyKind::Datacenter, 0)];
    // The owner of each NIC and the parent of the two switches.
    let (nic_owner, switch_parent): ([&str; 3], &str) = match scale {
        Scale::Board => {
            hierarchy.push(node("host-main", Some("root"), HierarchyKind::Compute, 1));
            hierarchy.push(node("board", Some("host-main"), board_kind, 0));
            (["board"; 3], "board")
        }
        Scale::Racks => {
            for rack in 0..3u32 {
                let name = format!("rack{rack}");
                hierarchy.push(node(&name, Some("root"), HierarchyKind::Rack, rack + 1));
                hierarchy.push(node(
                    &format!("host{rack}"),
                    Some(&name),
                    HierarchyKind::Compute,
                    0,
                ));
            }
            (["host0", "host1", "host2"], "root")
        }
    };
    hierarchy.push(switch("sw-a", switch_parent, 10));
    hierarchy.push(switch("sw-b", switch_parent, 11));
    if matches!(bridge, Bridge::EnclosingHost) {
        if matches!(scale, Scale::Racks) {
            hierarchy.push(node("host-main", Some("root"), HierarchyKind::Compute, 15));
        }
        hierarchy.push(switch("sw-main", "host-main", 0));
    }
    // Another computer, never an enclosure of the domain.
    hierarchy.push(node("host-x", Some("root"), HierarchyKind::Compute, 20));

    let mut vertices: Vec<(String, NodeType, String)> = Vec::new();
    for (index, owner) in nic_owner.iter().enumerate() {
        vertices.push((
            format!("nic{index}"),
            NodeType::ComputeNic,
            (*owner).to_string(),
        ));
    }
    for port in ["p0", "p1", "p2"] {
        vertices.push((format!("sw-a.{port}"), NodeType::LeafPort, "sw-a".into()));
    }
    for port in ["p0", "p1"] {
        vertices.push((format!("sw-b.{port}"), NodeType::LeafPort, "sw-b".into()));
    }
    vertices.push((
        "sw-a#crossbar".into(),
        NodeType::CrossbarPort,
        "sw-a".into(),
    ));
    vertices.push((
        "sw-b#crossbar".into(),
        NodeType::CrossbarPort,
        "sw-b".into(),
    ));
    for port in ["p0", "p1"] {
        vertices.push((
            format!("sw-main.{port}"),
            NodeType::LeafPort,
            "sw-main".into(),
        ));
    }
    vertices.push((
        "sw-main#crossbar".into(),
        NodeType::CrossbarPort,
        "sw-main".into(),
    ));
    vertices.push(("host-x.p0".into(), NodeType::GenericPort, "host-x".into()));
    vertices.push(("host-x.p1".into(), NodeType::GenericPort, "host-x".into()));
    vertices.push((
        "host-x#crossbar".into(),
        NodeType::CrossbarPort,
        "host-x".into(),
    ));

    // (left, right, is a forwarding hub spoke)
    let mut edges: Vec<(&str, &str, bool)> = vec![
        ("nic0", "sw-a.p0", false),
        ("nic1", "sw-a.p1", false),
        ("nic2", "sw-b.p0", false),
        ("sw-a.p0", "sw-a#crossbar", true),
        ("sw-a.p1", "sw-a#crossbar", true),
        ("sw-a.p2", "sw-a#crossbar", true),
        ("sw-b.p0", "sw-b#crossbar", true),
        ("sw-b.p1", "sw-b#crossbar", true),
    ];
    match bridge {
        Bridge::Cable => edges.push(("sw-a.p2", "sw-b.p1", false)),
        Bridge::Host => edges.extend([
            ("sw-a.p2", "host-x.p0", false),
            ("sw-b.p1", "host-x.p1", false),
            ("host-x.p0", "host-x#crossbar", true),
            ("host-x.p1", "host-x#crossbar", true),
        ]),
        Bridge::EnclosingHost => edges.extend([
            ("sw-a.p2", "sw-main.p0", false),
            ("sw-b.p1", "sw-main.p1", false),
            ("sw-main.p0", "sw-main#crossbar", true),
            ("sw-main.p1", "sw-main#crossbar", true),
        ]),
        Bridge::None => {}
    }

    let mut builder = GraphBuilder::new(
        &output,
        TopologyMetadata {
            name: "one-template".into(),
            num_vertices: vertices.len() as u64,
            estimated_edges: edges.len() as u64,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            finish(hierarchy),
            ReachabilityScopeContract::Domains(vec![ReachabilityDomain::new(vec![
                VertexId::from_path("nic0"),
                VertexId::from_path("nic1"),
                VertexId::from_path("nic2"),
            ])]),
        )
        .unwrap();
    let mut vertices = vertices;
    // Only the vertices the case uses: a host-x without a host bridge has no ports in the graph.
    if !matches!(bridge, Bridge::Host) {
        vertices.retain(|(path, _, _)| !path.starts_with("host-x"));
    }
    if !matches!(bridge, Bridge::EnclosingHost) {
        vertices.retain(|(path, _, _)| !path.starts_with("sw-main"));
    }
    let owners: std::collections::HashMap<String, String> = vertices
        .iter()
        .map(|(path, _, owner)| (path.clone(), owner.clone()))
        .collect();
    for (path, kind, owner) in &vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(*kind, path.as_str())
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (index, (left, right, hub_spoke)) in edges.into_iter().enumerate() {
        let (a, b) = (VertexId::from_path(left), VertexId::from_path(right));
        if hub_spoke {
            let hub = if left.ends_with("#crossbar") {
                left
            } else {
                right
            };
            let owner = HierarchyNodeId::from_stable_name(&owners[hub]);
            builder
                .add_forwarding_edge(EdgeId::from_vertices(a, b, 0), a, b, owner)
                .unwrap();
        } else {
            builder
                .add_edge(
                    EdgeId::from_vertices(a, b, 0),
                    a,
                    b,
                    EdgeAttrs::new(format!("cable-{index}"), 0, 100),
                )
                .unwrap();
        }
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(&output).unwrap();
    (directory, graph)
}

fn run(scale: Scale, bridge: Bridge) -> CheckResult {
    let (_directory, graph) = graph(scale, bridge);
    FabricOnlyReachability.check(&GraphContext { graph: &graph })
}

#[test]
fn a_domain_on_one_board_and_a_rack_to_rack_domain_say_the_same_words() {
    for bridge in [Bridge::Cable, Bridge::Host, Bridge::None] {
        let board = run(Scale::Board, bridge);
        let racks = run(Scale::Racks, bridge);
        assert_eq!(
            board.passed, racks.passed,
            "{} / {}",
            board.message, racks.message
        );
        assert_eq!(board.severity, racks.severity);
        assert_eq!(board.message, racks.message);
        assert_eq!(board.check_name(), "graph.fabric_only_reachability");
        assert_eq!(racks.check_name(), "graph.fabric_only_reachability");
    }
}

#[test]
fn a_cable_between_the_switches_passes_at_both_scales() {
    for scale in [Scale::Board, Scale::Racks] {
        let result = run(scale, Bridge::Cable);
        assert!(result.passed, "{}", result.message);
    }
}

#[test]
fn another_host_is_never_the_only_bridge_at_either_scale() {
    for scale in [Scale::Board, Scale::Racks] {
        let result = run(scale, Bridge::Host);
        assert!(!result.passed, "{}", result.message);
        assert!(
            result
                .message
                .contains("unreachable through usable fabric paths"),
            "{}",
            result.message
        );
        let none = run(scale, Bridge::None);
        assert_eq!(result.message, none.message);
    }
}

/// The computer that encloses the whole domain is no obstacle to it: a switch inside it may be the
/// only path between the members. The same switch between members that are not all inside that
/// computer is an obstacle, as any other computer is. (A crossbar owned by the computer itself
/// stays a named error: a crossbar belongs to a part that forwards.)
#[test]
fn the_enclosing_computer_carries_its_own_domain_and_no_other() {
    let inside = run(Scale::Board, Bridge::EnclosingHost);
    assert!(inside.passed, "{}", inside.message);
    let outside = run(Scale::Racks, Bridge::EnclosingHost);
    assert!(!outside.passed, "{}", outside.message);
    let none = run(Scale::Racks, Bridge::None);
    assert_eq!(outside.message, none.message);
}
