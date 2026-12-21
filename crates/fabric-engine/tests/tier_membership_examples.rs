#![cfg(feature = "verilog")]
//! RT-ARCH-763: shipped examples derive tier membership per vertex. NVLink
//! GenericPorts, NVSwitch ports and crossbars of untiered owners belong to no
//! tier, however the lowering orders them, and Compute is exactly the
//! reachability-scope members.
use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, NodeType, Tier, TopologyMetadata};
use std::path::Path;

fn lower(project: &str) -> (tempfile::TempDir, FabricGraph) {
    let design = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(project)
        .join("design.v");
    let fabric = crate::phys::build(&design).unwrap().fabric;
    let dir = tempfile::TempDir::new().unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
    fabric_engine::lower_fabric_to_graph(&fabric, scope, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

/// Role tier of a switch-tier ordinal, from the persisted typed table.
fn role_tier(graph: &FabricGraph, ordinal: u32) -> Option<Tier> {
    let tiers = graph.switch_tiers().unwrap();
    match tiers[ordinal as usize].role {
        fabric_graph::SwitchTierRole::Leaf => Some(Tier::Leaf),
        fabric_graph::SwitchTierRole::Spine => Some(Tier::Spine),
        fabric_graph::SwitchTierRole::Core => Some(Tier::Core),
        fabric_graph::SwitchTierRole::Generic => None,
    }
}

fn assert_membership(project: &str, expected: [(Tier, usize); 4]) {
    let (_dir, graph) = lower(project);
    for (tier, count) in expected {
        assert_eq!(
            graph.vertices_in_tier(tier).count(),
            count,
            "{project} {tier:?}"
        );
    }

    let scope = graph.reachability_scope().unwrap();
    let mut scope_members: Vec<u32> = (0..graph.num_vertices() as u32)
        .filter(|&v| scope.domain_of(v).is_some())
        .collect();
    scope_members.sort_unstable();
    let compute: Vec<u32> = graph
        .vertices_in_tier(Tier::Compute)
        .map(|v| v.index())
        .collect();
    assert_eq!(compute, scope_members, "{project} compute = scope members");

    for vertex in graph.vertices() {
        match vertex.node_type() {
            NodeType::NvSwitchPort | NodeType::GenericPort => {
                assert_eq!(vertex.tier(), None, "{project} {}", vertex.path());
            }
            NodeType::CrossbarPort => {
                let owner_tier = vertex
                    .parent_device()
                    .unwrap()
                    .switch_tier_ordinal()
                    .and_then(|ordinal| role_tier(&graph, ordinal));
                assert_eq!(vertex.tier(), owner_tier, "{project} {}", vertex.path());
            }
            _ => {}
        }
    }
}

#[test]
fn shipped_examples_derive_tier_membership_per_vertex() {
    assert_membership(
        "minimal-leaf-spine",
        [
            (Tier::Leaf, 34),
            (Tier::Spine, 17),
            (Tier::Compute, 8),
            (Tier::Core, 0),
        ],
    );
    assert_membership(
        "nvl72-one-rack",
        [
            (Tier::Spine, 4128),
            (Tier::Leaf, 3096),
            (Tier::Compute, 144),
            (Tier::Core, 0),
        ],
    );
}
