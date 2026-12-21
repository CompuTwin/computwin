//! RT-ARCH-344: the uniform-degree check must cover every switch tier, not
//! only tiers whose port kind is leaf, spine or core. A valid N-stage fabric
//! (for example the `T1`..`TN` defaults) lowers its switches to generic switch
//! ports; non-uniform adjacency in such a tier must be reported or the check
//! must be typed-unavailable, never a vacuous pass.

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole,
    TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_validate::graph::UniformDegree;
use fabric_validate::{run_graph_checks, GraphCheck, GraphContext};
use tempfile::TempDir;

/// One switch with three ports of `port_type`: `sw.p2` is spare (no cable);
/// `sw.p0` is cabled once and `sw.p1` twice, so the cabled ports have
/// adjacency degree 1 and 2.
fn non_uniform_switch(port_type: NodeType, typed: bool) -> (TempDir, FabricGraph) {
    switch_with_cabling(
        port_type,
        typed,
        &[("cn.nic0", 0), ("cn.nic0", 1), ("cn.nic1", 1)],
    )
}

/// A tier whose cabled ports all have degree 1 and one spare port.
fn uniform_switch_with_a_spare_port() -> (TempDir, FabricGraph) {
    switch_with_cabling(
        NodeType::GenericPort,
        true,
        &[("cn.nic0", 0), ("cn.nic1", 1)],
    )
}

fn switch_with_cabling(
    port_type: NodeType,
    typed: bool,
    cables: &[(&str, usize)],
) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("non-uniform.graph");
    let mut builder = GraphBuilder::new(
        &path,
        TopologyMetadata {
            name: "non-uniform-switch".into(),
            num_vertices: 5,
            estimated_edges: cables.len() as u64,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("root");
    let switch = HierarchyNodeId::from_stable_name("switch-owner");
    let compute = HierarchyNodeId::from_stable_name("compute-owner");
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "root"),
                HierarchyNodeSpec::new(switch, Some(root), HierarchyKind::Switch, 0, 1, "sw")
                    .with_switch_tier(typed.then(|| SwitchTierAssignment {
                        ordinal: 0,
                        name: "opaque-tier".into(),
                        role: if port_type == NodeType::LeafPort {
                            SwitchTierRole::Leaf
                        } else {
                            SwitchTierRole::Generic
                        },
                    })),
                HierarchyNodeSpec::new(compute, Some(root), HierarchyKind::Compute, 1, 2, "cn"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (vertex, node_type, owner) in [
        ("sw.p0", port_type, switch),
        ("sw.p1", port_type, switch),
        ("sw.p2", port_type, switch),
        ("cn.nic0", NodeType::ComputeNic, compute),
        ("cn.nic1", NodeType::ComputeNic, compute),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(vertex),
                VertexAttrs::new(node_type, vertex).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (index, (nic, port)) in cables.iter().enumerate() {
        builder
            .add_edge(
                EdgeId::from_raw(index as u64 + 1),
                VertexId::from_path(nic),
                VertexId::from_path(&format!("sw.p{port}")),
                EdgeAttrs::new(format!("cable-{index}"), 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(&path).unwrap();
    (dir, graph)
}

fn standalone_and_prepared(graph: &FabricGraph) -> [bool; 2] {
    let ctx = GraphContext { graph };
    let standalone = UniformDegree.check(&ctx).passed;
    let checks: Vec<Box<dyn GraphCheck>> = vec![Box::new(UniformDegree)];
    let prepared = run_graph_checks(&checks, &ctx)[0].passed;
    [standalone, prepared]
}

#[test]
fn non_uniform_leaf_tier_is_reported() {
    // Control: the fixed leaf/spine/core vocabulary is covered today.
    let (_dir, graph) = non_uniform_switch(NodeType::LeafPort, true);
    assert_eq!(standalone_and_prepared(&graph), [false, false]);
}

#[test]
fn non_uniform_generic_tier_is_not_a_vacuous_pass() {
    let (_dir, graph) = non_uniform_switch(NodeType::GenericPort, true);
    assert_eq!(
        standalone_and_prepared(&graph),
        [false, false],
        "a non-uniform generic-tier switch passed the uniform-degree check vacuously",
    );
}

#[test]
fn spare_ports_do_not_make_a_tier_non_uniform() {
    let (_dir, graph) = uniform_switch_with_a_spare_port();
    assert_eq!(standalone_and_prepared(&graph), [true, true]);
}

#[test]
fn cabled_ports_of_different_degree_are_named_with_their_degrees_and_no_remedy() {
    let (_dir, graph) = non_uniform_switch(NodeType::GenericPort, true);
    let result = UniformDegree.check(&GraphContext { graph: &graph });
    assert!(!result.passed);
    let text = result.message.clone();
    assert!(text.contains("cabled port(s)"), "{text}");
    assert!(
        text.contains("1 with degree 1") && text.contains("1 with degree 2"),
        "{text}"
    );
    assert!(text.contains("sw.p0") && text.contains("sw.p1"), "{text}");
    assert!(!text.contains("sw.p2"), "{text}");
    assert!(
        !text.contains("cable every port") && !text.contains("accept the spare"),
        "{text}"
    );
    let report = serde_json::to_string(&result).unwrap().to_lowercase();
    for claim in [
        "different port counts",
        "mixed switch models",
        "same number of ports",
    ] {
        assert!(!report.contains(claim), "{claim}: {report}");
    }
    let tier = &result.details.as_ref().unwrap()["non_uniform_tiers"][0];
    assert_eq!(tier["vertex_count"], 2, "spare port is not counted: {tier}");
}

fn assert_unavailable(graph: &FabricGraph) {
    let ctx = GraphContext { graph };
    let checks: Vec<Box<dyn GraphCheck>> = vec![Box::new(UniformDegree)];
    let results = [
        UniformDegree.check(&ctx),
        run_graph_checks(&checks, &ctx).remove(0),
    ];
    for result in results {
        assert!(!result.passed, "missing tier evidence must not pass");
        assert_eq!(result.severity, fabric_validate::CheckSeverity::Error);
        assert_eq!(
            result
                .details
                .as_ref()
                .and_then(|v| v.get("reason_code"))
                .and_then(|v| v.as_str()),
            Some("graphir_tier_identity_unavailable")
        );
    }
}
#[test]
fn absent_tier_table_is_unavailable() {
    let (_dir, graph) = non_uniform_switch(NodeType::GenericPort, false);
    assert_unavailable(&graph);
}
#[test]
fn supported_native_tiers_are_checked_by_ordinal() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let archive = TempDir::new().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &root.join("examples/designs/clos/design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let mut fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    assert!(fabric.switch_tiers.len() >= 2);
    let first_tier = fabric.switch_tiers[0].name.clone();

    let switch = fabric
        .switches
        .iter_mut()
        .chain(
            fabric
                .groups
                .iter_mut()
                .flat_map(|group| group.switches.iter_mut()),
        )
        .find(|s| s.tier == first_tier)
        .unwrap();
    switch.ports.push(fabric_model::PortDef {
        index: switch.num_ports,
        path: format!("{}.deliberately-spare", switch.path),
        direction: fabric_model::PortDirection::Down,
    });
    switch.num_ports += 1;
    let dir = TempDir::new().unwrap();
    let counts = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: counts.num_vertices,
            estimated_edges: counts.num_edges,
        },
        counts.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    let ctx = GraphContext { graph: &graph };
    let checks: Vec<Box<dyn GraphCheck>> = vec![Box::new(UniformDegree)];
    let standalone = UniformDegree.check(&ctx);
    let prepared = run_graph_checks(&checks, &ctx).remove(0);
    // A spare port says nothing about uniformity (RT-ARCH-808 finding 35).
    assert!(
        standalone.passed,
        "a spare port in a supported authored tier must not warn: {}",
        standalone.message
    );
    assert_eq!(standalone.details, prepared.details);
    assert_eq!(standalone.message, prepared.message);
    let _ = first_tier;
}

/// Four exact generic ordinals at the GraphIR boundary. This does not claim
/// four-stage production intent support; that separate gap is RT356.
#[test]
fn four_generic_graph_ordinals_are_all_assessed() {
    let dir = TempDir::new().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "four-explicit-ordinals".into(),
            num_vertices: 9,
            estimated_edges: 12,
        },
    )
    .unwrap();
    let compute = HierarchyNodeId::from_stable_name("compute");
    let mut hierarchy = vec![HierarchyNodeSpec::new(
        compute,
        None,
        HierarchyKind::Compute,
        0,
        0,
        "compute",
    )];
    for ordinal in 0..4 {
        hierarchy.push(
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(&format!("switch-{ordinal}")),
                None,
                HierarchyKind::Switch,
                ordinal + 1,
                ordinal + 1,
                "opaque-owner",
            )
            .with_switch_tier(Some(SwitchTierAssignment {
                ordinal,
                role: SwitchTierRole::Generic,
                name: format!("T{}", ordinal + 1),
            })),
        );
    }
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .unwrap();
    builder
        .add_vertex(
            VertexId::from_path("compute.nic"),
            VertexAttrs::new(NodeType::ComputeNic, "compute.nic").with_parent_id(compute),
        )
        .unwrap();
    for ordinal in 0..4 {
        for port in 0..2 {
            let path = format!("switch-{ordinal}.p{port}");
            builder
                .add_vertex(
                    VertexId::from_path(&path),
                    VertexAttrs::new(NodeType::GenericPort, &path).with_parent_id(
                        HierarchyNodeId::from_stable_name(&format!("switch-{ordinal}")),
                    ),
                )
                .unwrap();
        }
    }
    builder.vertices_complete().unwrap();
    // Both ports of every tier are cabled, p0 once and p1 twice.
    for ordinal in 0..4 {
        for (offset, port) in [(0, 0), (1, 1), (2, 1)] {
            builder
                .add_edge(
                    EdgeId::from_raw(ordinal * 3 + offset + 1),
                    VertexId::from_path("compute.nic"),
                    VertexId::from_path(&format!("switch-{ordinal}.p{port}")),
                    EdgeAttrs::new(&format!("cable-{ordinal}-{offset}"), 0, 100),
                )
                .unwrap();
        }
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    let ctx = GraphContext { graph: &graph };
    let standalone = UniformDegree.check(&ctx);
    let checks: Vec<Box<dyn GraphCheck>> = vec![Box::new(UniformDegree)];
    let prepared = run_graph_checks(&checks, &ctx).remove(0);
    assert!(!standalone.passed);
    assert_eq!(standalone.details, prepared.details);
    let rows = standalone.details.as_ref().unwrap()["non_uniform_tiers"]
        .as_array()
        .unwrap();
    assert_eq!(rows.len(), 4);
    for (ordinal, row) in rows.iter().enumerate() {
        assert_eq!(row["tier_ordinal"], ordinal);
        assert_eq!(row["tier"], format!("T{}", ordinal + 1));
    }
}

#[test]
fn unavailable_uniform_degree_does_not_suppress_other_checks() {
    let (_dir, graph) = non_uniform_switch(NodeType::GenericPort, false);
    let ctx = GraphContext { graph: &graph };
    let checks: Vec<Box<dyn GraphCheck>> = vec![
        Box::new(UniformDegree),
        Box::new(fabric_validate::graph::NoPartitions),
    ];
    let results = run_graph_checks(&checks, &ctx);
    assert_eq!(results.len(), 2);
    assert_eq!(results[1].check_name(), "graph.no_partitions");
    assert_eq!(
        serde_json::to_value(&results[1]).unwrap(),
        serde_json::to_value(fabric_validate::graph::NoPartitions.check(&ctx)).unwrap()
    );
}
