//! Two-board-leaf fixture shared by the fabric-analysis and fabric-cli
//! valley-free routing tests (RT-ARCH-772).
//!
//! It mirrors the XIAO Pico two-board leaf: two spines S0 and S1, two leaves
//! L0 and L1, each leaf two leaf-tier boards h0 and h1 joined by a 3 cm cable
//! (`L*.link`). h0 uplinks to S0 and h1 to S1. Every board carries two
//! single-NIC nodes, and an optional management host hangs off an S0 port
//! (`S0/p2`).

#![allow(dead_code)]

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole,
    TopologyMetadata, VertexAttrs, VertexId,
};
use tempfile::TempDir;

pub struct Fixture {
    pub graph: FabricGraph,
    pub dir: TempDir,
}

#[derive(Clone, Copy)]
pub struct Options {
    pub host: bool,
    pub leaf_role: SwitchTierRole,
    /// Cable leaf L0's two boards together (`L0.link`).
    pub l0_link: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            host: true,
            leaf_role: SwitchTierRole::Leaf,
            l0_link: true,
        }
    }
}

pub const LEAVES: [&str; 2] = ["L0", "L1"];
pub const BOARDS: [&str; 2] = ["h0", "h1"];

/// Node `k` (0 or 1) on board `board` of leaf `leaf`.
pub fn node(leaf: &str, board: &str, k: usize) -> String {
    format!("{leaf}.{board}.n{k}.nic0")
}

/// Build the fixture into a temporary graph directory.
pub fn build(options: Options) -> Fixture {
    let dir = TempDir::new().unwrap();
    let mut hierarchy = Vec::new();
    let mut ordinal = 0u32;
    let mut push = |hierarchy: &mut Vec<HierarchyNodeSpec>,
                    name: &str,
                    kind: HierarchyKind,
                    tier: Option<SwitchTierAssignment>| {
        hierarchy.push(
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(name),
                None,
                kind,
                ordinal,
                ordinal,
                name,
            )
            .with_switch_tier(tier),
        );
        ordinal += 1;
    };
    let leaf_tier = SwitchTierAssignment {
        ordinal: 0,
        role: options.leaf_role,
        name: if options.leaf_role == SwitchTierRole::Leaf {
            "leaf".into()
        } else {
            "processor".into()
        },
    };
    let spine_tier = SwitchTierAssignment {
        ordinal: 1,
        role: SwitchTierRole::Spine,
        name: "spine".into(),
    };
    // (vertex path, node type, owner name)
    let mut vertices: Vec<(String, NodeType, String)> = Vec::new();
    for leaf in LEAVES {
        for board in BOARDS {
            for k in 0..2 {
                let compute = format!("{leaf}.{board}.n{k}");
                push(&mut hierarchy, &compute, HierarchyKind::Compute, None);
                vertices.push((node(leaf, board, k), NodeType::ComputeNic, compute));
            }
        }
    }
    if options.host {
        push(&mut hierarchy, "host", HierarchyKind::Compute, None);
        vertices.push(("host.nic0".into(), NodeType::ComputeNic, "host".into()));
    }
    let leaf_port = options.leaf_role.port_node_type();
    for leaf in LEAVES {
        for board in BOARDS {
            let switch = format!("{leaf}.{board}");
            push(
                &mut hierarchy,
                &switch,
                HierarchyKind::Switch,
                Some(leaf_tier.clone()),
            );
            for port in ["p0", "p1", "up", "link"] {
                vertices.push((format!("{switch}/{port}"), leaf_port, switch.clone()));
            }
            vertices.push((
                format!("{switch}#crossbar"),
                NodeType::CrossbarPort,
                switch.clone(),
            ));
        }
    }
    for spine in ["S0", "S1"] {
        push(
            &mut hierarchy,
            spine,
            HierarchyKind::Switch,
            Some(spine_tier.clone()),
        );
        let mut ports = vec!["p0", "p1"];
        if spine == "S0" && options.host {
            ports.push("p2");
        }
        for port in ports {
            vertices.push((
                format!("{spine}/{port}"),
                NodeType::SpinePort,
                spine.to_string(),
            ));
        }
        vertices.push((
            format!("{spine}#crossbar"),
            NodeType::CrossbarPort,
            spine.to_string(),
        ));
    }

    let mut cables: Vec<(String, String, String, u32)> = Vec::new();
    let mut forwarding: Vec<(String, String, String)> = Vec::new();
    for leaf in LEAVES {
        for board in BOARDS {
            let switch = format!("{leaf}.{board}");
            for k in 0..2 {
                cables.push((
                    node(leaf, board, k),
                    format!("{switch}/p{k}"),
                    format!("{switch}.n{k}/cable"),
                    100,
                ));
            }
            for port in ["p0", "p1", "up", "link"] {
                forwarding.push((
                    format!("{switch}/{port}"),
                    format!("{switch}#crossbar"),
                    switch.clone(),
                ));
            }
        }
        if leaf == "L0" && !options.l0_link {
            continue;
        }
        cables.push((
            format!("{leaf}.h0/link"),
            format!("{leaf}.h1/link"),
            format!("{leaf}.link"),
            3,
        ));
    }
    for (index, leaf) in LEAVES.iter().enumerate() {
        cables.push((
            format!("{leaf}.h0/up"),
            format!("S0/p{index}"),
            format!("{leaf}.h0/uplink"),
            200,
        ));
        cables.push((
            format!("{leaf}.h1/up"),
            format!("S1/p{index}"),
            format!("{leaf}.h1/uplink"),
            200,
        ));
    }
    if options.host {
        cables.push(("host.nic0".into(), "S0/p2".into(), "host/cable".into(), 200));
    }
    for spine in ["S0", "S1"] {
        for (path, _, owner) in &vertices {
            if owner == spine && !path.ends_with("#crossbar") {
                forwarding.push((path.clone(), format!("{spine}#crossbar"), spine.into()));
            }
        }
    }

    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "two-board-leaf".into(),
            num_vertices: vertices.len() as u64,
            estimated_edges: (cables.len() + forwarding.len()) as u64,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .unwrap();
    for (path, node_type, owner) in &vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(*node_type, path.as_str())
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (a, b, name, length_cm) in &cables {
        let a = VertexId::from_path(a);
        let b = VertexId::from_path(b);
        builder
            .add_edge(
                EdgeId::from_vertices(a, b, 0),
                a,
                b,
                EdgeAttrs::new(name.as_str(), 0, u64::from(*length_cm) * 10_000_000)
                    .with_segment_cable_names(vec![name.clone()]),
            )
            .unwrap();
    }
    for (a, b, owner) in &forwarding {
        let a = VertexId::from_path(a);
        let b = VertexId::from_path(b);
        builder
            .add_forwarding_edge(
                EdgeId::from_vertices(a, b, 0),
                a,
                b,
                HierarchyNodeId::from_stable_name(owner),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    Fixture {
        graph: FabricGraph::open(dir.path()).unwrap(),
        dir,
    }
}
