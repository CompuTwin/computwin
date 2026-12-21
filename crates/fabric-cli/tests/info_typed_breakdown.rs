//! RT-ARCH-763: `info` describes a graph by vertex kind, by the switch tiers
//! written in the design (with their typed roles) and by its reachability
//! endpoints, not by a fixed Clos tier list.
use std::process::Command;

use crate::common;

fn info(project: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let graph = common::build(dir.path(), project);
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("info")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn info_reports_vertex_kinds_and_authored_switch_tiers() {
    let clos = info("minimal-leaf-spine");
    for line in [
        "Vertex kinds:",
        "  ComputeNic: 8",
        "  LeafPort: 32",
        "  SpinePort: 16",
        "  CrossbarPort: 3",
        "Switch tiers:",
        "  0 leaf (Leaf role): switches 2, vertices 34",
        "  1 spine (Spine role): switches 1, vertices 17",
        "Reachability: domains 1, compute endpoints 8",
    ] {
        assert!(clos.contains(line), "missing {line:?} in:\n{clos}");
    }
    assert!(!clos.contains("Tier breakdown:"), "{clos}");

    let generic = info("riscv-datacenter");
    for line in [
        "  GenericPort: 12",
        "  0 access (Generic role): switches 2, vertices 14",
        "compute endpoints 8",
    ] {
        assert!(generic.contains(line), "missing {line:?} in:\n{generic}");
    }
    assert!(
        !generic.contains("Leaf") && !generic.contains("Spine"),
        "{generic}"
    );
}

/// A tiered switch whose ports sit on a nested device (here a GPU child) still
/// counts those vertices in its tier: `info` walks each vertex's ancestors to
/// the owning tiered Switch, as `graph.n_minus_1_resilience` groups them.
#[test]
fn info_counts_vertices_nested_under_a_tiered_switch() {
    use fabric_graph::{
        EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec, NodeType,
        ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole, TopologyMetadata,
        VertexAttrs, VertexId,
    };
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("nested.graph");
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        &graph,
        TopologyMetadata {
            name: "nested-tier".into(),
            num_vertices: 3,
            estimated_edges: 0,
        },
        0,
    )
    .unwrap();
    let id = HierarchyNodeId::from_stable_name;
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(id("dc"), None, HierarchyKind::Datacenter, 0, 0, "dc"),
                HierarchyNodeSpec::new(id("sw"), Some(id("dc")), HierarchyKind::Switch, 0, 1, "sw")
                    .with_switch_tier(Some(SwitchTierAssignment {
                        ordinal: 0,
                        role: SwitchTierRole::Leaf,
                        name: "leaf".into(),
                    })),
                HierarchyNodeSpec::new(
                    id("sw/module"),
                    Some(id("sw")),
                    HierarchyKind::Gpu,
                    0,
                    2,
                    "sw/module",
                ),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, node_type, parent) in [
        ("sw.p0", NodeType::LeafPort, "sw"),
        ("sw/module.p0", NodeType::GenericPort, "sw/module"),
        ("sw/module.p1", NodeType::GenericPort, "sw/module"),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path).with_parent(parent),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("info")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("  0 leaf (Leaf role): switches 1, vertices 3"),
        "{stdout}"
    );
}
