#![cfg(feature = "verilog")]
//! RT-ARCH-369 (native Verilog path): every native connection is bound to the
//! physical segment(s) that carry it, so cutting any carrying segment in
//! GraphIR fails exactly those links, each edge once.
//!
//! Oracles are literal port pairs and segment instance paths read from the
//! authored HDL in `tests/fixtures/verilog/{direct,cable-harness,panels}`, never
//! from the graph's own cable registry.
use fabric_graph::{EdgeSink, FabricGraph};
use std::collections::BTreeSet;

fn compile_fixture(name: &str) -> crate::phys::PhysicalTestBuild {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog")
        .join(name)
        .join("design.v");
    crate::phys::build(&path).unwrap()
}

fn graph(fabric: &fabric_model::FabricDef) -> (tempfile::TempDir, FabricGraph) {
    let dir = tempfile::tempdir().unwrap();
    let c = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut b = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        fabric_graph::TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: c.num_vertices,
            estimated_edges: c.num_edges,
        },
        c.num_cables,
    )
    .unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut b).unwrap();
    b.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

/// Physical edge indexes joining exactly this unordered port pair.
fn edges_between(graph: &FabricGraph, a: &str, b: &str) -> BTreeSet<u32> {
    let want: BTreeSet<&str> = [a, b].into_iter().collect();
    graph
        .edges()
        .filter(|edge| edge.cable_id().is_some())
        .filter(|edge| {
            let (x, y) = edge.endpoints().expect("validated endpoints");
            [x.path(), y.path()].into_iter().collect::<BTreeSet<_>>() == want
        })
        .map(|edge| edge.index())
        .collect()
}

fn cut(graph: &FabricGraph, cable: &str) -> BTreeSet<u32> {
    graph
        .fail_cable_by_name(cable)
        .unwrap_or_else(|e| panic!("segment {cable} is not a failure domain: {e}"))
        .edges
        .iter()
        .collect()
}

#[test]
fn direct_cable_cut_fails_exactly_its_link_once() {
    let model = compile_fixture("direct");
    let (_dir, graph) = graph(&model.fabric);
    let link = edges_between(&graph, "left/nic0", "right/nic0");
    assert_eq!(link.len(), 2, "the authored link has two strands");
    assert_eq!(cut(&graph, "cable"), link);
}

#[test]
fn harness_cut_fails_every_leg_it_carries_and_nothing_else() {
    let model = compile_fixture("cable-harness");
    let (_dir, graph) = graph(&model.fabric);
    let mut legs = BTreeSet::new();
    for i in 0..4 {
        let leg = edges_between(
            &graph,
            &format!("leaf/l{i}"),
            &format!("hosts[{i}]/server/nic0"),
        );
        assert_eq!(leg.len(), 2, "leg {i}");
        legs.extend(leg);
    }
    assert_eq!(legs.len(), 8);
    assert_eq!(cut(&graph, "harness"), legs);
}

#[test]
fn every_segment_of_a_multi_segment_route_fails_exactly_that_route() {
    let model = compile_fixture("panels");
    let (_dir, graph) = graph(&model.fabric);
    let links: Vec<BTreeSet<u32>> = (0..3)
        .map(|i| {
            edges_between(
                &graph,
                &format!("rack/pairs[{i}]/left/nic0"),
                &format!("rack/pairs[{i}]/right/nic0"),
            )
        })
        .collect();
    for (i, link) in links.iter().enumerate() {
        assert_eq!(link.len(), 2, "pair {i} has one edge per strand");
        for other in &links[i + 1..] {
            assert!(link.is_disjoint(other));
        }
        for segment in ["patch_a", "trunk", "patch_b"] {
            assert_eq!(
                cut(&graph, &format!("rack/pairs[{i}]/{segment}")),
                *link,
                "pairs[{i}]/{segment}"
            );
        }
    }
}
