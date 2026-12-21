//! RT-ARCH-387, RT-ARCH-742, RT-ARCH-799: what a failure loses, stated over a reachability domain.
//!
//! A domain of power terminals is a source (an output terminal) and the loads it supplies. A
//! failure loses the loads that reached a source before it and reach none after it; a domain with
//! no source is symmetric and loses the members left with no other member to reach. One rule serves
//! both, so a datacenter's NICs and a board's loads are reported the same way.
//!
//! Fixture, one domain `power` of a feed `s` (the source) and loads `l0`, `l1`, `l2`:
//!
//! ```text
//! s - pdu - b0 - l0          pdu is a device with two branches
//!        \- b1 - l1          l2 hangs off its own regulator reg, fed from the pdu too
//!        \- reg - l2
//! ```
//!
//! and one domain `data` of two members `n0`, `n1` joined through a middle vertex `m`, with no
//! source.

use fabric_analysis::FailureSimulator;
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, FailureSet, GraphBuilder, HierarchyKind,
    HierarchyNodeId, HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract,
    TopologyMetadata, VertexAttrs, VertexId,
};
use tempfile::TempDir;

const MEMBERS: [&str; 6] = ["s", "l0", "l1", "l2", "n0", "n1"];
const OTHERS: [&str; 5] = ["pdu", "b0", "b1", "reg", "m"];
const EDGES: [(&str, &str); 8] = [
    ("s", "pdu"),
    ("pdu", "b0"),
    ("b0", "l0"),
    ("pdu", "b1"),
    ("b1", "l1"),
    ("pdu", "reg"),
    ("reg", "l2"),
    ("n0", "m"),
];

fn fixture() -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let hosts = HierarchyNodeId::from_stable_name("hosts");
    let parts = HierarchyNodeId::from_stable_name("parts");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "lost-members".into(),
            num_vertices: 11,
            estimated_edges: 9,
        },
    )
    .unwrap();
    let id = |path: &str| VertexId::from_path(path);
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(hosts, None, HierarchyKind::Compute, 0, 0, "hosts"),
                HierarchyNodeSpec::new(parts, None, HierarchyKind::Switch, 1, 1, "parts"),
            ],
            ReachabilityScopeContract::Domains(vec![
                ReachabilityDomain::new(["s", "l0", "l1", "l2"].map(id).to_vec()),
                ReachabilityDomain::new(["n0", "n1"].map(id).to_vec()),
            ]),
        )
        .unwrap();
    for path in MEMBERS {
        builder
            .add_vertex(
                id(path),
                VertexAttrs::new(NodeType::ComputeNic, path).with_parent_id(hosts),
            )
            .unwrap();
    }
    for path in OTHERS {
        builder
            .add_vertex(
                id(path),
                VertexAttrs::new(NodeType::GenericPort, path).with_parent_id(parts),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    let mut edges = EDGES.to_vec();
    edges.push(("m", "n1"));
    for (serial, (a, b)) in edges.into_iter().enumerate() {
        let (left, right) = (id(a), id(b));
        let name = format!("c{serial}");
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, serial as u16),
                left,
                right,
                EdgeAttrs::new(&name, 0, 100).with_segment_cable_names(vec![name]),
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

/// The paths a failure of `failed` loses, with `s` the source of the power domain.
fn lost(graph: &FabricGraph, failed: &[&str], sources: &[&str]) -> Vec<String> {
    let simulator = FailureSimulator::new(graph).unwrap();
    let failure: FailureSet = graph.fail_vertices(failed.iter().map(|p| VertexId::from_path(p)));
    let sources: Vec<u32> = sources.iter().map(|p| index(graph, p)).collect();
    let mut paths: Vec<String> = simulator
        .lost_members(&failure, |vertex| sources.contains(&vertex))
        .into_iter()
        .map(|vertex| graph.vertex(vertex).unwrap().path().to_string())
        .collect();
    paths.sort();
    paths
}

/// Failing the device loses every load behind it and not the source, though the loads that stay
/// on the same side of the failure would still reach one another.
#[test]
fn failing_the_device_loses_every_load_and_not_the_source() {
    let (_dir, graph) = fixture();
    assert_eq!(lost(&graph, &["pdu"], &["s"]), ["l0", "l1", "l2"]);
}

/// Failing one branch loses only the load on it. The other loads reach the source.
#[test]
fn failing_one_branch_loses_only_the_load_on_it() {
    let (_dir, graph) = fixture();
    assert_eq!(lost(&graph, &["b0"], &["s"]), ["l0"]);
    assert_eq!(lost(&graph, &["reg"], &["s"]), ["l2"]);
}

/// A load that lost its source is lost even though other loads still reach each other: the
/// regulator's load and the branch loads stay connected to one another through the pdu when only
/// the feed's own link fails.
#[test]
fn loads_that_still_reach_one_another_are_lost_without_their_source() {
    let (_dir, graph) = fixture();
    // The source is failed: no load reaches a source.
    assert_eq!(lost(&graph, &["s"], &["s"]), ["l0", "l1", "l2"]);
    // The link from the feed to the pdu is the pdu's first neighbor: failing the feed's only
    // neighbor strands the source, not the loads' mutual connection.
    let simulator = FailureSimulator::new(&graph).unwrap();
    let failure = graph.fail_cable_by_name("c0").unwrap();
    let paths: Vec<String> = simulator
        .lost_members(&failure, |vertex| vertex == index(&graph, "s"))
        .into_iter()
        .map(|vertex| graph.vertex(vertex).unwrap().path().to_string())
        .collect();
    assert_eq!(paths, ["l0", "l1", "l2"]);
}

/// A failed member is not listed, and a member that never reached a source is not lost.
#[test]
fn a_failed_member_is_not_listed() {
    let (_dir, graph) = fixture();
    assert_eq!(lost(&graph, &["l1", "b0"], &["s"]), ["l0"]);
}

/// The loads a failure removes itself are listed apart from the ones it cuts off: a load that goes
/// down with the device that holds it lost its source as surely as one left behind, and a failed
/// source is never one of them (RT-ARCH-799).
#[test]
fn a_failed_load_is_listed_apart_and_a_failed_source_is_not() {
    let (_dir, graph) = fixture();
    let simulator = FailureSimulator::new(&graph).unwrap();
    let with_failed = |failed: &[&str], sources: &[&str]| -> Vec<String> {
        let failure: FailureSet =
            graph.fail_vertices(failed.iter().map(|p| VertexId::from_path(p)));
        let sources: Vec<u32> = sources.iter().map(|p| index(&graph, p)).collect();
        simulator
            .lost_with_failed_members(&failure, |vertex| sources.contains(&vertex))
            .into_iter()
            .map(|vertex| graph.vertex(vertex).unwrap().path().to_string())
            .collect()
    };
    // A failed load is lost with its device; the load behind a failed branch is lost the other way.
    assert_eq!(with_failed(&["l1", "b0"], &["s"]), ["l1"]);
    assert_eq!(lost(&graph, &["l1", "b0"], &["s"]), ["l0"]);
    // A failed source is not a lost load, and a device with no member of the domain loses none.
    assert_eq!(with_failed(&["s"], &["s"]), Vec::<String>::new());
    assert_eq!(with_failed(&["pdu"], &["s"]), Vec::<String>::new());
}

/// A domain with no source is symmetric: each member is lost when it is left with no other
/// member of the domain to reach.
#[test]
fn a_domain_with_no_source_loses_the_members_left_alone() {
    let (_dir, graph) = fixture();
    assert_eq!(lost(&graph, &["m"], &[]), ["n0", "n1"]);
    // With no source named, the power domain is symmetric too: failing the pdu leaves each load
    // with no other member to reach except through the feed, which is also cut off.
    let all = lost(&graph, &["pdu"], &[]);
    assert_eq!(all, ["l0", "l1", "l2", "s"]);
    // Failing a member that has one peer left leaves that peer alone.
    assert_eq!(lost(&graph, &["n0"], &[]), ["n1"]);
}
