//! RT-ARCH-996: valley-free routing crosses a conductor (a two-port connection module inside a
//! device, such as a board trace) as it crosses a cable, unless an enclosing device blocks
//! transit. A leaf-spine-leaf chain `a - L - S - M - b` is built with the L-S link a cable and
//! a conductor; a conductor inside a computer between two of its NICs gives no transit.

use fabric_analysis::{RoutingPolicy, RoutingView};
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, FailureSet, GraphBuilder, HierarchyKind,
    HierarchyKindDef, HierarchyKindFlags, HierarchyNodeId, HierarchyNodeSpec, NodeType,
    ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole, TopologyMetadata, VertexAttrs,
    VertexId, VertexKindDef, VertexKindFlags,
};
use tempfile::TempDir;

/// Where a conductor sits, if there is one.
#[derive(Clone, Copy, PartialEq)]
enum Link {
    Cable,
    ConductorInTray,
}

struct Parts {
    hierarchy: Vec<HierarchyNodeSpec>,
    vertices: Vec<(String, VertexKindDef, String)>,
    cables: Vec<(String, String)>,
    forwarding: Vec<(String, String, String)>,
}

fn id(name: &str) -> HierarchyNodeId {
    HierarchyNodeId::from_stable_name(name)
}

fn conductor_kind() -> HierarchyKindDef {
    HierarchyKindDef::custom(
        "internal_link",
        HierarchyKindFlags {
            forwarding_owner: true,
            owns_ports: true,
        },
    )
}

fn terminal() -> VertexKindDef {
    VertexKindDef::custom("terminal", VertexKindFlags::default())
}

fn net() -> VertexKindDef {
    VertexKindDef::custom(
        "net",
        VertexKindFlags {
            endpoint: false,
            forwarding_hub: true,
        },
    )
}

impl Parts {
    fn new() -> Self {
        Self {
            hierarchy: Vec::new(),
            vertices: Vec::new(),
            cables: Vec::new(),
            forwarding: Vec::new(),
        }
    }

    fn node(
        &mut self,
        name: &str,
        parent: Option<&str>,
        kind: HierarchyKindDef,
        tier: Option<SwitchTierAssignment>,
    ) {
        let ordinal = self.hierarchy.len() as u32;
        let sibling = self
            .hierarchy
            .iter()
            .filter(|node| node.parent == parent.map(id))
            .count() as u32;
        self.hierarchy.push(
            HierarchyNodeSpec::new(id(name), parent.map(id), kind, sibling, ordinal, name)
                .with_switch_tier(tier),
        );
    }

    fn vertex(&mut self, path: &str, kind: impl Into<VertexKindDef>, owner: &str) {
        self.vertices.push((path.into(), kind.into(), owner.into()));
    }

    /// A switch with tier `tier`, its ports and its crossbar.
    fn switch(&mut self, name: &str, tier: &SwitchTierAssignment, ports: &[&str]) {
        self.node(name, None, HierarchyKind::Switch.into(), Some(tier.clone()));
        let port_type = if tier.role == SwitchTierRole::Leaf {
            NodeType::LeafPort
        } else {
            NodeType::SpinePort
        };
        for port in ports {
            self.vertex(&format!("{name}/{port}"), port_type, name);
            self.forwarding
                .push((format!("{name}/{port}"), format!("{name}#x"), name.into()));
        }
        self.vertex(&format!("{name}#x"), NodeType::CrossbarPort, name);
    }

    /// A conductor `name` under `parent` joining two terminals `name/a` and `name/b`.
    fn conductor(&mut self, name: &str, parent: &str) {
        self.node(name, Some(parent), conductor_kind(), None);
        self.vertex(&format!("{name}/a"), terminal(), name);
        self.vertex(&format!("{name}/b"), terminal(), name);
        self.vertex(&format!("{name}#net"), net(), name);
        for end in ["a", "b"] {
            self.forwarding
                .push((format!("{name}/{end}"), format!("{name}#net"), name.into()));
        }
    }

    fn build(self) -> (TempDir, FabricGraph) {
        let dir = TempDir::new().unwrap();
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "conductor".into(),
                num_vertices: self.vertices.len() as u64,
                estimated_edges: (self.cables.len() + self.forwarding.len()) as u64,
            },
        )
        .unwrap();
        builder
            .set_typed_identity(self.hierarchy, ReachabilityScopeContract::Global)
            .unwrap();
        for (path, kind, owner) in &self.vertices {
            builder
                .add_vertex(
                    VertexId::from_path(path),
                    VertexAttrs::new(kind.clone(), path.as_str()).with_parent_id(id(owner)),
                )
                .unwrap();
        }
        builder.vertices_complete().unwrap();
        for (a, b) in &self.cables {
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
        for (a, b, owner) in &self.forwarding {
            let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
            builder
                .add_forwarding_edge(EdgeId::from_vertices(a, b, 0), a, b, id(owner))
                .unwrap();
        }
        builder.finish().unwrap();
        let graph = FabricGraph::open(dir.path()).unwrap();
        (dir, graph)
    }
}

fn tiers() -> (SwitchTierAssignment, SwitchTierAssignment) {
    (
        SwitchTierAssignment {
            ordinal: 0,
            role: SwitchTierRole::Leaf,
            name: "leaf".into(),
        },
        SwitchTierAssignment {
            ordinal: 1,
            role: SwitchTierRole::Spine,
            name: "spine".into(),
        },
    )
}

/// `a.nic0 - L - S - M - b.nic0`, the L-S link a cable or a conductor in a tray.
fn leaf_spine(link: Link) -> (TempDir, FabricGraph) {
    let (leaf, spine) = tiers();
    let mut parts = Parts::new();
    for name in ["a", "b"] {
        parts.node(name, None, HierarchyKind::Compute.into(), None);
        parts.vertex(&format!("{name}.nic0"), NodeType::ComputeNic, name);
    }
    parts.switch("L", &leaf, &["p0", "up"]);
    parts.switch("M", &leaf, &["p0", "up"]);
    parts.switch("S", &spine, &["p0", "p1"]);
    parts.cables.push(("a.nic0".into(), "L/p0".into()));
    parts.cables.push(("M/p0".into(), "b.nic0".into()));
    parts.cables.push(("S/p1".into(), "M/up".into()));
    match link {
        Link::Cable => parts.cables.push(("L/up".into(), "S/p0".into())),
        Link::ConductorInTray => {
            parts.node("tray", None, HierarchyKind::Tray.into(), None);
            parts.conductor("trace", "tray");
            parts.cables.push(("L/up".into(), "trace/a".into()));
            parts.cables.push(("trace/b".into(), "S/p0".into()));
        }
    }
    parts.build()
}

fn route(graph: &FabricGraph, policy: RoutingPolicy, from: &str, to: &str) -> Option<Vec<String>> {
    let view = RoutingView::new(graph, policy).unwrap();
    let index = |path: &str| graph.vertex_by_path(path).unwrap().index();
    let hops = view.shortest_path(index(from), index(to), &FailureSet::new())?;
    Some(
        hops.iter()
            .map(|&(_, to, _)| graph.vertex(to).unwrap().path().to_string())
            .collect(),
    )
}

/// The route without the conductor's own vertices.
fn without_conductor(route: Vec<String>) -> Vec<String> {
    route
        .into_iter()
        .filter(|path| !path.starts_with("trace"))
        .collect()
}

#[test]
fn a_conductor_is_crossed_as_a_cable_is() {
    let (_cable_dir, cable) = leaf_spine(Link::Cable);
    let (_trace_dir, trace) = leaf_spine(Link::ConductorInTray);
    for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
        let by_cable = route(&cable, policy, "a.nic0", "b.nic0")
            .unwrap_or_else(|| panic!("the cabled tree routes"));
        let by_trace = route(&trace, policy, "a.nic0", "b.nic0")
            .unwrap_or_else(|| panic!("the conductor tree routes"));
        assert!(by_trace.iter().any(|path| path == "trace/a"));
        assert_eq!(by_cable, without_conductor(by_trace));
    }
}

#[test]
fn a_conductor_inside_a_computer_is_no_transit() {
    // A computer X owns two NICs and a conductor between them. The plain route crosses the
    // conductor; valley-free does not use the wiring of a device that blocks transit.
    let build = |parent_kind: HierarchyKindDef| {
        let (leaf, _) = tiers();
        let mut parts = Parts::new();
        parts.node("X", None, parent_kind, None);
        parts.vertex("X.nic0", NodeType::ComputeNic, "X");
        parts.vertex("X.nic1", NodeType::ComputeNic, "X");
        parts.conductor("trace", "X");
        parts.cables.push(("X.nic0".into(), "trace/a".into()));
        parts.cables.push(("trace/b".into(), "X.nic1".into()));
        // A tiered switch gives the graph its tier table.
        parts.switch("L", &leaf, &["p0", "p1"]);
        parts.build()
    };
    let (_dir, computer) = build(HierarchyKind::Compute.into());
    assert!(route(&computer, RoutingPolicy::Any, "X.nic0", "X.nic1").is_some());
    assert!(route(&computer, RoutingPolicy::ValleyFree, "X.nic0", "X.nic1").is_none());
    // The same wiring inside a part that does not block transit is crossed.
    let (_dir, tray) = build(HierarchyKindDef::custom(
        "board",
        HierarchyKindFlags {
            forwarding_owner: false,
            owns_ports: true,
        },
    ));
    assert!(route(&tray, RoutingPolicy::ValleyFree, "X.nic0", "X.nic1").is_some());
}
