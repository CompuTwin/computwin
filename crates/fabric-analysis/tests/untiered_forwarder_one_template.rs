//! RT-ARCH-993: a part that forwards and has no persisted tier gets one refusal template under
//! valley-free routing, whether it is a switch or a hub (a component part with forwarding
//! ports). The same chain `a - M - b` is built with M a tiered switch, an untiered switch and
//! an untiered hub; a second, tiered leaf switch beside it gives the graph its tier table.

use fabric_analysis::{
    trace_between_explained, RoutingError, RoutingPolicy, RoutingView, TraceDiagnosis,
};
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, FailureSet, GraphBuilder, HierarchyKind,
    HierarchyKindDef, HierarchyKindFlags, HierarchyNodeId, HierarchyNodeSpec, NodeType,
    ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole, TopologyMetadata, VertexAttrs,
    VertexId, VertexKindDef, VertexKindFlags,
};
use tempfile::TempDir;

#[derive(Clone, Copy, PartialEq)]
enum Middle {
    TieredSwitch,
    UntieredSwitch,
    UntieredHub,
    /// The hub, reached from `a` through a conductor (a board trace), which is no part to name.
    UntieredHubBehindConductor,
}

fn build(middle: Middle) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let id = HierarchyNodeId::from_stable_name;
    let tier = Some(SwitchTierAssignment {
        ordinal: 0,
        role: SwitchTierRole::Leaf,
        name: "leaf".into(),
    });
    let hub_kind = HierarchyKindDef::custom(
        "hub",
        HierarchyKindFlags {
            forwarding_owner: true,
            owns_ports: true,
        },
    );
    let mut hierarchy = Vec::new();
    let mut push = |name: &str, kind: HierarchyKindDef, tier: Option<SwitchTierAssignment>| {
        let ordinal = hierarchy.len() as u32;
        hierarchy.push(
            HierarchyNodeSpec::new(id(name), None, kind, ordinal, ordinal, name)
                .with_switch_tier(tier),
        );
    };
    for name in ["a", "b", "c", "d"] {
        push(name, HierarchyKind::Compute.into(), None);
    }
    push("T", HierarchyKind::Switch.into(), tier.clone());
    match middle {
        Middle::TieredSwitch => push("M", HierarchyKind::Switch.into(), tier),
        Middle::UntieredSwitch => push("M", HierarchyKind::Switch.into(), None),
        Middle::UntieredHub | Middle::UntieredHubBehindConductor => push("M", hub_kind, None),
    }
    let conductor = middle == Middle::UntieredHubBehindConductor;
    if conductor {
        push(
            "C",
            HierarchyKindDef::custom(
                "internal_link",
                HierarchyKindFlags {
                    forwarding_owner: true,
                    owns_ports: true,
                },
            ),
            None,
        );
    }

    let port_kind = |switch_tier: bool| -> VertexKindDef {
        if switch_tier {
            NodeType::LeafPort.into()
        } else {
            VertexKindDef::custom("port", VertexKindFlags::default())
        }
    };
    let hub_vertex = |hub: bool| -> VertexKindDef {
        if hub {
            VertexKindDef::custom(
                "net",
                VertexKindFlags {
                    endpoint: false,
                    forwarding_hub: true,
                },
            )
        } else {
            NodeType::CrossbarPort.into()
        }
    };
    let hub = middle != Middle::TieredSwitch && middle != Middle::UntieredSwitch;
    let tiered_middle = middle == Middle::TieredSwitch;
    let mut vertices: Vec<(String, VertexKindDef, &str)> = Vec::new();
    for name in ["a", "b", "c", "d"] {
        vertices.push((format!("{name}.nic0"), NodeType::ComputeNic.into(), name));
    }
    for port in ["p0", "p1"] {
        vertices.push((format!("T/{port}"), port_kind(true), "T"));
        vertices.push((format!("M/{port}"), port_kind(tiered_middle), "M"));
    }
    vertices.push(("T#x".into(), hub_vertex(false), "T"));
    vertices.push(("M#x".into(), hub_vertex(hub), "M"));
    let mut cables = vec![
        ("a.nic0", "M/p0"),
        ("M/p1", "b.nic0"),
        ("c.nic0", "T/p0"),
        ("T/p1", "d.nic0"),
    ];
    let mut forwarding = vec![
        ("T/p0", "T#x", "T"),
        ("T/p1", "T#x", "T"),
        ("M/p0", "M#x", "M"),
        ("M/p1", "M#x", "M"),
    ];
    if conductor {
        let terminal = || VertexKindDef::custom("terminal", VertexKindFlags::default());
        vertices.push(("C/a".into(), terminal(), "C"));
        vertices.push(("C/b".into(), terminal(), "C"));
        vertices.push(("C#net".into(), hub_vertex(true), "C"));
        cables[0] = ("a.nic0", "C/a");
        cables.push(("C/b", "M/p0"));
        forwarding.push(("C/a", "C#net", "C"));
        forwarding.push(("C/b", "C#net", "C"));
    }

    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "one-template".into(),
            num_vertices: vertices.len() as u64,
            estimated_edges: (cables.len() + forwarding.len()) as u64,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .unwrap();
    for (path, kind, owner) in &vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(kind.clone(), path.as_str()).with_parent_id(id(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (a, b) in cables {
        let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
        builder
            .add_edge(
                EdgeId::from_vertices(a, b, 0),
                a,
                b,
                EdgeAttrs::new(format!("{a:?}-{b:?}"), 0, 10),
            )
            .unwrap();
    }
    for (a, b, owner) in forwarding {
        let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
        builder
            .add_forwarding_edge(EdgeId::from_vertices(a, b, 0), a, b, id(owner))
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

const TEMPLATE_TAIL: &str =
    "forwards but has no persisted tier, so valley-free routing cannot rank it";

fn explained(graph: &FabricGraph, policy: RoutingPolicy) -> Result<(), String> {
    let view = RoutingView::new(graph, policy).map_err(|error| error.to_string())?;
    trace_between_explained(&view, "a.nic0", "b.nic0", &FailureSet::new(), &[], "cable")
        .map(|_| ())
        .map_err(|diagnosis| diagnosis.to_string())
}

#[test]
fn a_tiered_switch_passes_valley_free() {
    let (_dir, graph) = build(Middle::TieredSwitch);
    explained(&graph, RoutingPolicy::ValleyFree).unwrap();
}

#[test]
fn an_untiered_switch_and_an_untiered_hub_give_one_template() {
    let (_switch_dir, switch_graph) = build(Middle::UntieredSwitch);
    let switch = explained(&switch_graph, RoutingPolicy::ValleyFree).unwrap_err();
    assert_eq!(switch, format!("'M' {TEMPLATE_TAIL}"));
    assert!(matches!(
        RoutingView::new(&switch_graph, RoutingPolicy::ValleyFree),
        Err(RoutingError::UntieredSwitch { .. })
    ));

    let (_hub_dir, hub_graph) = build(Middle::UntieredHub);
    // The plain route crosses the hub; valley-free cannot rank it and says so.
    explained(&hub_graph, RoutingPolicy::Any).unwrap();
    let hub = explained(&hub_graph, RoutingPolicy::ValleyFree).unwrap_err();
    assert_eq!(
        hub,
        format!("no valley-free path between 'a.nic0' and 'b.nic0': 'M' {TEMPLATE_TAIL}")
    );
    // One template: the hub's words end with the switch's, the part's name aside.
    assert!(hub.ends_with(&switch));
}

#[test]
fn a_valley_free_no_path_that_no_unranked_part_causes_keeps_its_words() {
    // a and d are in different components: no route, so no part is named.
    let (_dir, graph) = build(Middle::UntieredHub);
    let view = RoutingView::new(&graph, RoutingPolicy::ValleyFree).unwrap();
    let diagnosis =
        trace_between_explained(&view, "a.nic0", "d.nic0", &FailureSet::new(), &[], "cable");
    match diagnosis {
        Err(TraceDiagnosis::NoValleyFreePath(text)) => {
            assert_eq!(text, "no valley-free path between 'a.nic0' and 'd.nic0'")
        }
        other => panic!("a and d share no route: {other:?}"),
    }
}

#[test]
fn a_conductor_on_the_route_is_no_part_to_name() {
    // The conductor forwards its terminals and has no tier, but valley-free routing crosses it
    // (RT-ARCH-996); the part it cannot rank is the hub behind it.
    let (_dir, graph) = build(Middle::UntieredHubBehindConductor);
    let text = explained(&graph, RoutingPolicy::ValleyFree).unwrap_err();
    assert_eq!(
        text,
        format!("no valley-free path between 'a.nic0' and 'b.nic0': 'M' {TEMPLATE_TAIL}")
    );
}
