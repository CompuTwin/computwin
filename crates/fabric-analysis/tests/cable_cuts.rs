//! Cable-level cuts and bridges (RT-ARCH-772): a cable counts once however
//! many strands it has, and switch crossbar forwarding is never a cut unit.

use fabric_analysis::{
    cable_bridges, cable_connectivity, CableBridgeKind, CableCutError, CableGraph,
};
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs,
    VertexId,
};
use tempfile::TempDir;

struct Fixture {
    graph: FabricGraph,
    _dir: TempDir,
}

/// `devices`: (name, kind, ports). Every switch gets a crossbar joined to its
/// ports by forwarding edges. `cables`: (a, b, name, strands).
fn build(
    devices: &[(&str, HierarchyKind, &[&str])],
    cables: &[(&str, &str, &str, u16)],
) -> Fixture {
    let dir = TempDir::new().unwrap();
    let mut hierarchy = Vec::new();
    let mut vertices = Vec::new();
    let mut forwarding = Vec::new();
    for (order, (name, kind, ports)) in devices.iter().enumerate() {
        let owner = HierarchyNodeId::from_stable_name(name);
        hierarchy.push(HierarchyNodeSpec::new(
            owner,
            None,
            *kind,
            order as u32,
            order as u32,
            *name,
        ));
        for port in *ports {
            let node_type = match kind {
                HierarchyKind::Compute => NodeType::ComputeNic,
                _ => NodeType::GenericPort,
            };
            vertices.push((format!("{name}.{port}"), node_type, owner));
        }
        if *kind == HierarchyKind::Switch {
            vertices.push((format!("{name}#crossbar"), NodeType::CrossbarPort, owner));
            for port in *ports {
                forwarding.push((format!("{name}.{port}"), format!("{name}#crossbar"), owner));
            }
        }
    }
    let strands = cables.iter().map(|c| c.3 as usize).sum::<usize>();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "cable-cuts".into(),
            num_vertices: vertices.len() as u64,
            estimated_edges: (strands + forwarding.len()) as u64,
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
                VertexAttrs::new(*node_type, path.as_str()).with_parent_id(*owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (a, b, name, strands) in cables {
        let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
        for strand in 0..*strands {
            builder
                .add_edge(
                    EdgeId::from_vertices(a, b, strand),
                    a,
                    b,
                    EdgeAttrs::new(*name, strand, 200)
                        .with_segment_cable_names(vec![name.to_string()]),
                )
                .unwrap();
        }
    }
    for (a, b, owner) in &forwarding {
        let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
        builder
            .add_forwarding_edge(EdgeId::from_vertices(a, b, 0), a, b, *owner)
            .unwrap();
    }
    builder.finish().unwrap();
    Fixture {
        graph: FabricGraph::open(dir.path()).unwrap(),
        _dir: dir,
    }
}

/// A NIC on one 2-strand cable to a leaf; the leaf uplinks by 2-strand
/// cables to two spines, which a core joins.
fn leaf_spine_core() -> Fixture {
    build(
        &[
            ("host", HierarchyKind::Compute, &["nic0"]),
            ("leaf", HierarchyKind::Switch, &["p0", "p1", "p2"]),
            ("s0", HierarchyKind::Switch, &["p0", "p1"]),
            ("s1", HierarchyKind::Switch, &["p0", "p1"]),
            ("core", HierarchyKind::Switch, &["p0", "p1"]),
        ],
        &[
            ("host.nic0", "leaf.p0", "att", 2),
            ("leaf.p1", "s0.p0", "up0", 2),
            ("leaf.p2", "s1.p0", "up1", 2),
            ("s0.p1", "core.p0", "c0", 1),
            ("s1.p1", "core.p1", "c1", 1),
        ],
    )
}

fn index(fixture: &Fixture, path: &str) -> u32 {
    fixture.graph.vertex_by_path(path).unwrap().index()
}

fn connectivity(fixture: &Fixture, a: &str, b: &str) -> Result<(u32, Vec<String>), CableCutError> {
    let cables = CableGraph::new(&fixture.graph).unwrap();
    cable_connectivity(&cables, index(fixture, a), index(fixture, b))
        .map(|cut| (cut.count, cut.cut))
}

#[test]
fn nic_attachment_cable_counts_once_not_per_strand() {
    let fixture = leaf_spine_core();
    assert_eq!(
        connectivity(&fixture, "host.nic0", "leaf.p0").unwrap(),
        (1, vec!["att".to_string()])
    );
}

#[test]
fn switch_pair_counts_cable_disjoint_paths() {
    let fixture = leaf_spine_core();
    // The direct 2-strand uplink and the path through s1 and the core.
    assert_eq!(connectivity(&fixture, "leaf.p1", "s0.p0").unwrap().0, 2);
}

#[test]
fn same_device_query_is_rejected() {
    let fixture = leaf_spine_core();
    assert!(matches!(
        connectivity(&fixture, "leaf.p0", "leaf.p1"),
        Err(CableCutError::SameEndpoint)
    ));
    assert!(matches!(
        connectivity(&fixture, "host.nic0", "host.nic0"),
        Err(CableCutError::SameEndpoint)
    ));
}

#[test]
fn two_strand_attachment_cable_is_an_endpoint_cable_bridge() {
    let fixture = leaf_spine_core();
    let bridges = cable_bridges(&CableGraph::new(&fixture.graph).unwrap());
    assert_eq!(bridges.len(), 1, "{bridges:?}");
    assert_eq!(bridges[0].label, "att");
    assert_eq!(bridges[0].kind, CableBridgeKind::EndpointAttachment);
}

#[test]
fn single_uplink_cable_is_a_fabric_cable_bridge() {
    let fixture = build(
        &[
            ("a", HierarchyKind::Switch, &["p0", "p1"]),
            ("b", HierarchyKind::Switch, &["p0", "p1"]),
        ],
        &[("a.p0", "b.p0", "ab", 2)],
    );
    let bridges = cable_bridges(&CableGraph::new(&fixture.graph).unwrap());
    assert_eq!(bridges.len(), 1, "{bridges:?}");
    assert_eq!(bridges[0].label, "ab");
    assert_eq!(bridges[0].kind, CableBridgeKind::Fabric);
}

/// NVSwitch trays switch too: one cable between two of them splits the
/// switching fabric, so it is a fabric bridge, not an endpoint attachment.
#[test]
fn single_cable_between_nvswitches_is_a_fabric_cable_bridge() {
    let fixture = build(
        &[
            ("nvsw0", HierarchyKind::NvSwitch, &["p0"]),
            ("nvsw1", HierarchyKind::NvSwitch, &["p0"]),
        ],
        &[("nvsw0.p0", "nvsw1.p0", "trunk", 2)],
    );
    let bridges = cable_bridges(&CableGraph::new(&fixture.graph).unwrap());
    assert_eq!(bridges.len(), 1, "{bridges:?}");
    assert_eq!(bridges[0].label, "trunk");
    assert_eq!(bridges[0].kind, CableBridgeKind::Fabric);
}

#[test]
fn parallel_cables_are_disjoint_paths_not_bridges() {
    let fixture = build(
        &[
            ("a", HierarchyKind::Switch, &["p0", "p1"]),
            ("b", HierarchyKind::Switch, &["p0", "p1"]),
        ],
        &[("a.p0", "b.p0", "ab0", 1), ("a.p1", "b.p1", "ab1", 1)],
    );
    let cables = CableGraph::new(&fixture.graph).unwrap();
    assert!(cable_bridges(&cables).is_empty());
    let cut =
        cable_connectivity(&cables, index(&fixture, "a.p0"), index(&fixture, "b.p1")).unwrap();
    assert_eq!(cut.count, 2);
    assert_eq!(cut.cut, vec!["ab0".to_string(), "ab1".to_string()]);
}

/// XIAO retest (RT-ARCH-779): every bridge reports the required in-domain
/// compute pairs its loss disconnects. A chain s0-s1-s2 with one host on s0
/// and two on s2, plus a host-less switch s3 off s1: each chain cable splits
/// {h0} from {h1, h2} (2 pairs), the s3 cable costs nothing, and each host
/// attachment loses that host's pairs. Fabric bridges sort by pairs lost.
#[test]
fn cable_bridges_report_required_pairs_lost() {
    let fixture = build(
        &[
            ("s0", HierarchyKind::Switch, &["a", "h"]),
            ("s1", HierarchyKind::Switch, &["a", "b", "c"]),
            ("s2", HierarchyKind::Switch, &["b", "h1", "h2"]),
            ("s3", HierarchyKind::Switch, &["c"]),
            ("h0", HierarchyKind::Compute, &["nic"]),
            ("h1", HierarchyKind::Compute, &["nic"]),
            ("h2", HierarchyKind::Compute, &["nic"]),
        ],
        &[
            ("s0.a", "s1.a", "a-dangle-free", 1),
            ("s1.b", "s2.b", "b-chain", 1),
            ("s1.c", "s3.c", "a-dangle", 1),
            ("h0.nic", "s0.h", "att0", 1),
            ("h1.nic", "s2.h1", "att1", 1),
            ("h2.nic", "s2.h2", "att2", 1),
        ],
    );
    let bridges = cable_bridges(&CableGraph::new(&fixture.graph).unwrap());
    let summary = bridges
        .iter()
        .map(|b| (b.label.as_str(), b.kind, b.lost_required_pairs))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        [
            ("a-dangle-free", CableBridgeKind::Fabric, 2),
            ("b-chain", CableBridgeKind::Fabric, 2),
            ("a-dangle", CableBridgeKind::Fabric, 0),
            ("att0", CableBridgeKind::EndpointAttachment, 2),
            ("att1", CableBridgeKind::EndpointAttachment, 2),
            ("att2", CableBridgeKind::EndpointAttachment, 2),
        ]
    );
}

/// A graph given as its contraction (the islands of a unit, RT-ARCH-814 step 7m): two switching
/// nodes joined by one unit are a bridge, by two units none; a chain is a bridge per link while
/// both sides hold a switch; a leaf with no switch is a dead end, no bridge; a unit that joins
/// one node twice is no unit.
#[test]
fn a_graph_from_parts_has_the_bridges_of_its_switching_nodes() {
    let labels = |graph: &CableGraph| {
        cable_bridges(graph)
            .into_iter()
            .map(|b| (b.label, b.kind, b.lost_required_pairs))
            .collect::<Vec<_>>()
    };
    let one = CableGraph::from_parts(2, vec![true, true], vec![("x".into(), vec![0, 1])]);
    assert_eq!(labels(&one), [("x".to_owned(), CableBridgeKind::Fabric, 0)]);
    assert_eq!(one.unit_count(), 1);
    let two = CableGraph::from_parts(
        2,
        vec![true, true],
        vec![("x".into(), vec![0, 1]), ("y".into(), vec![1, 0])],
    );
    assert!(labels(&two).is_empty());
    let chain = CableGraph::from_parts(
        3,
        vec![true, true, true],
        vec![("a".into(), vec![0, 1]), ("b".into(), vec![1, 2])],
    );
    assert_eq!(
        labels(&chain)
            .into_iter()
            .map(|(label, ..)| label)
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    // The end of the chain holds no switch: its link is a dead end.
    let dead = CableGraph::from_parts(
        3,
        vec![true, true, false],
        vec![("a".into(), vec![0, 1]), ("b".into(), vec![1, 2])],
    );
    assert_eq!(
        labels(&dead)
            .into_iter()
            .map(|(label, ..)| label)
            .collect::<Vec<_>>(),
        ["a"]
    );
    let degenerate = CableGraph::from_parts(1, vec![true], vec![("z".into(), vec![0, 0])]);
    assert_eq!(degenerate.unit_count(), 0);
    assert!(degenerate.member_parts_without(0).is_empty());
    assert_eq!(degenerate.shared_segment_count(), 0);
}
