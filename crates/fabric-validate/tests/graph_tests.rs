#![allow(deprecated)]
//! Integration tests for graph-stage validation checks.
//!
//! Tests build a real graph from the native Verilog CLOS design and run each
//! graph check against it to verify expected results.

use std::path::Path;
use std::sync::Once;

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract, TopologyMetadata,
    VertexAttrs, VertexId,
};
use fabric_model::schema::NodeKind;
use fabric_model::FabricDef;
use fabric_validate::graph::*;
use fabric_validate::{CheckSeverity, GraphCheck, GraphContext};
use tempfile::TempDir;

static SET_CWD: Once = Once::new();

fn ensure_workspace_root() {
    SET_CWD.call_once(|| {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let workspace_root = Path::new(manifest_dir).parent().unwrap().parent().unwrap();
        std::env::set_current_dir(workspace_root).unwrap();
    });
}

/// Compile a native Verilog design project into its fabric.
fn native_fabric(design: &str) -> FabricDef {
    ensure_workspace_root();
    let archive = TempDir::new().unwrap();
    fabric_engine::model_store::physical::build_archive(
        Path::new(design),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|error| panic!("failed to compile {design}: {error:#}"));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

/// Build a graph from a FabricDef in a temp directory.
fn build_graph_with_scope(
    fabric: &FabricDef,
    reachability_scope: ReachabilityScopeContract,
) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let output_path = dir.path().join("test.graph");

    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };

    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        &output_path,
        metadata,
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, reachability_scope, &mut builder).unwrap();
    builder.finish().unwrap();

    let graph = FabricGraph::open(&output_path).unwrap();
    (dir, graph)
}

fn build_graph(fabric: &FabricDef) -> (TempDir, FabricGraph) {
    build_graph_with_scope(fabric, ReachabilityScopeContract::Global)
}

fn flat_hierarchy(devices: &[(&str, HierarchyKind)]) -> Vec<HierarchyNodeSpec> {
    let root = HierarchyNodeId::from_stable_name("test-root-id");
    let mut hierarchy = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "opaque-test-root",
    )];
    hierarchy.extend(devices.iter().enumerate().map(|(index, (device, kind))| {
        HierarchyNodeSpec::new(
            HierarchyNodeId::from_stable_name(device),
            Some(root),
            *kind,
            index as u32,
            index as u32 + 1,
            *device,
        )
    }));
    hierarchy
}

/// Typed tier for a fixture switch: role-typed ports need a tiered owner of
/// that role (RT-ARCH-763).
fn switch_tier(
    ordinal: u32,
    role: fabric_graph::SwitchTierRole,
    name: &str,
) -> Option<fabric_graph::SwitchTierAssignment> {
    Some(fabric_graph::SwitchTierAssignment {
        ordinal,
        role,
        name: name.into(),
    })
}

/// Build a standalone GraphIR with one leaf and arbitrary down/up adjacency
/// multiplicity. GraphIR does not bind those edges to connector active pairs.
fn standalone_lane_evidence_graph(
    down_edges: usize,
    up_edges: usize,
) -> (TempDir, FabricDef, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let graph_path = dir.path().join("oversubscription.graph");
    let edge_count = down_edges + up_edges;
    let metadata = TopologyMetadata {
        name: "manual_oversubscription".into(),
        num_vertices: 3,
        estimated_edges: edge_count as u64,
    };
    let mut builder = GraphBuilder::new(&graph_path, metadata).unwrap();
    let compute = "RACK_0.compute0.nic0";
    let leaf = "RACK_0.leaf0.port-west";
    let spine = "RACK_0.spine0.port-south";
    let compute_owner = "compute-owner";
    let leaf_owner = "leaf-owner";
    let spine_owner = "spine-owner";
    builder
        .set_typed_identity(
            {
                let mut hierarchy = flat_hierarchy(&[
                    (compute_owner, HierarchyKind::Compute),
                    (leaf_owner, HierarchyKind::Switch),
                    (spine_owner, HierarchyKind::Switch),
                ]);
                hierarchy[2].switch_tier =
                    switch_tier(0, fabric_graph::SwitchTierRole::Leaf, "leaf");
                hierarchy[3].switch_tier =
                    switch_tier(1, fabric_graph::SwitchTierRole::Spine, "spine");
                hierarchy
            },
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, node_type, owner) in [
        (compute, NodeType::ComputeNic, compute_owner),
        (leaf, NodeType::LeafPort, leaf_owner),
        (spine, NodeType::SpinePort, spine_owner),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path)
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();

    let mut edge_index = 0u64;
    for (neighbor, edges) in [(compute, down_edges), (spine, up_edges)] {
        for edge in 0..edges {
            edge_index += 1;
            builder
                .add_edge(
                    EdgeId::from_raw(edge_index),
                    VertexId::from_path(leaf),
                    VertexId::from_path(neighbor),
                    EdgeAttrs::new(format!("test-cable-{edge_index}"), edge as u16, 100),
                )
                .unwrap();
        }
    }
    builder.finish().unwrap();

    let graph = FabricGraph::open(&graph_path).unwrap();
    (dir, FabricDef::default(), graph)
}

/// Build the CLOS design graph (shared helper).
fn clos_graph() -> (TempDir, FabricDef, FabricGraph) {
    let fabric = native_fabric("examples/designs/fat-tree-k4/design.v");
    let (dir, graph) = build_graph(&fabric);
    (dir, fabric, graph)
}

fn manual_isolated_floor_hall_scope_graph(
    reachability_scope: ReachabilityScopeContract,
) -> (TempDir, FabricDef, FabricGraph) {
    manual_floor_hall_scope_graph(reachability_scope, false)
}

fn manual_floor_hall_scope_graph(
    reachability_scope: ReachabilityScopeContract,
    connect_halls: bool,
) -> (TempDir, FabricDef, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let graph_path = dir.path().join("isolated.graph");
    let metadata = TopologyMetadata {
        name: "manual_isolated_floor_hall_scopes".into(),
        num_vertices: 6,
        estimated_edges: 4 + u64::from(connect_halls),
    };
    let mut builder = GraphBuilder::new(&graph_path, metadata).unwrap();
    let root = HierarchyNodeId::from_stable_name("manual-root");
    let hall0 = HierarchyNodeId::from_stable_name("manual-hall-0");
    let hall1 = HierarchyNodeId::from_stable_name("manual-hall-1");
    let device_paths = [
        "DC.FLOOR_0.HALL_0.ROW_0.RACK_0.node0",
        "DC.FLOOR_0.HALL_0.ROW_0.RACK_1.node1",
        "DC.FLOOR_0.HALL_0.ROW_0.LEAF_RACK_0.leaf",
        "DC.FLOOR_1.HALL_1.ROW_0.RACK_0.node0",
        "DC.FLOOR_1.HALL_1.ROW_0.RACK_1.node1",
        "DC.FLOOR_1.HALL_1.ROW_0.LEAF_RACK_0.leaf",
    ];
    let mut hierarchy = vec![
        HierarchyNodeSpec::new(
            root,
            None,
            HierarchyKind::Datacenter,
            0,
            0,
            "misleading.PLANE_0",
        ),
        HierarchyNodeSpec::new(hall0, Some(root), HierarchyKind::Hall, 0, 1, "blue"),
    ];
    for (offset, path) in device_paths[..3].iter().enumerate() {
        hierarchy.push(
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(path),
                Some(hall0),
                if offset < 2 {
                    HierarchyKind::Compute
                } else {
                    HierarchyKind::Switch
                },
                offset as u32,
                offset as u32 + 2,
                *path,
            )
            .with_switch_tier(if offset < 2 {
                None
            } else {
                switch_tier(0, fabric_graph::SwitchTierRole::Leaf, "leaf")
            }),
        );
    }
    hierarchy.push(HierarchyNodeSpec::new(
        hall1,
        Some(root),
        HierarchyKind::Hall,
        1,
        5,
        "HALL_7",
    ));
    for (offset, path) in device_paths[3..].iter().enumerate() {
        hierarchy.push(
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(path),
                Some(hall1),
                if offset < 2 {
                    HierarchyKind::Compute
                } else {
                    HierarchyKind::Switch
                },
                offset as u32,
                offset as u32 + 6,
                *path,
            )
            .with_switch_tier(if offset < 2 {
                None
            } else {
                switch_tier(0, fabric_graph::SwitchTierRole::Leaf, "leaf")
            }),
        );
    }
    builder
        .set_typed_identity(hierarchy, reachability_scope)
        .unwrap();

    let vertices = [
        (
            "DC.FLOOR_0.HALL_0.ROW_0.RACK_0.node0.nic0",
            NodeType::ComputeNic,
        ),
        (
            "DC.FLOOR_0.HALL_0.ROW_0.RACK_1.node1.nic0",
            NodeType::ComputeNic,
        ),
        (
            "DC.FLOOR_0.HALL_0.ROW_0.LEAF_RACK_0.leaf.p0",
            NodeType::LeafPort,
        ),
        (
            "DC.FLOOR_1.HALL_1.ROW_0.RACK_0.node0.nic0",
            NodeType::ComputeNic,
        ),
        (
            "DC.FLOOR_1.HALL_1.ROW_0.RACK_1.node1.nic0",
            NodeType::ComputeNic,
        ),
        (
            "DC.FLOOR_1.HALL_1.ROW_0.LEAF_RACK_0.leaf.p0",
            NodeType::LeafPort,
        ),
    ];
    let mut owned_vertices = vertices.into_iter().zip(device_paths).collect::<Vec<_>>();
    // GraphIR stores each tier as one contiguous index range.
    owned_vertices.sort_by_key(|((_, node_type), _)| *node_type != NodeType::ComputeNic);
    for ((path, node_type), owner) in owned_vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path)
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();

    let edges = [
        (
            "DC.FLOOR_0.HALL_0.ROW_0.RACK_0.node0.nic0",
            "DC.FLOOR_0.HALL_0.ROW_0.LEAF_RACK_0.leaf.p0",
        ),
        (
            "DC.FLOOR_0.HALL_0.ROW_0.RACK_1.node1.nic0",
            "DC.FLOOR_0.HALL_0.ROW_0.LEAF_RACK_0.leaf.p0",
        ),
        (
            "DC.FLOOR_1.HALL_1.ROW_0.RACK_0.node0.nic0",
            "DC.FLOOR_1.HALL_1.ROW_0.LEAF_RACK_0.leaf.p0",
        ),
        (
            "DC.FLOOR_1.HALL_1.ROW_0.RACK_1.node1.nic0",
            "DC.FLOOR_1.HALL_1.ROW_0.LEAF_RACK_0.leaf.p0",
        ),
    ];
    for (idx, (a, b)) in edges.iter().enumerate() {
        builder
            .add_edge(
                EdgeId::from_path(a, b, idx as u16),
                VertexId::from_path(a),
                VertexId::from_path(b),
                EdgeAttrs::new(format!("test-cable-{idx}"), 0, 100),
            )
            .unwrap();
    }
    if connect_halls {
        let left = "DC.FLOOR_0.HALL_0.ROW_0.LEAF_RACK_0.leaf.p0";
        let right = "DC.FLOOR_1.HALL_1.ROW_0.LEAF_RACK_0.leaf.p0";
        builder
            .add_edge(
                EdgeId::from_path(left, right, 4),
                VertexId::from_path(left),
                VertexId::from_path(right),
                EdgeAttrs::new("test-interhall-cable", 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();

    let graph = FabricGraph::open(&graph_path).unwrap();
    let mut fabric = FabricDef::default();
    fabric
        .hierarchy_node_kinds
        .insert("DC".into(), NodeKind::Datacenter);
    for index in 0..=1 {
        let floor = format!("DC.FLOOR_{index}");
        let hall = format!("{floor}.HALL_{index}");
        fabric.hierarchy_node_kinds.insert(floor, NodeKind::Floor);
        fabric.hierarchy_node_kinds.insert(hall, NodeKind::Hall);
    }
    (dir, fabric, graph)
}

fn manual_isolated_domains() -> ReachabilityScopeContract {
    ReachabilityScopeContract::Domains(vec![
        ReachabilityDomain::new(vec![
            VertexId::from_path("DC.FLOOR_0.HALL_0.ROW_0.RACK_0.node0.nic0"),
            VertexId::from_path("DC.FLOOR_0.HALL_0.ROW_0.RACK_1.node1.nic0"),
        ]),
        ReachabilityDomain::new(vec![
            VertexId::from_path("DC.FLOOR_1.HALL_1.ROW_0.RACK_0.node0.nic0"),
            VertexId::from_path("DC.FLOOR_1.HALL_1.ROW_0.RACK_1.node1.nic0"),
        ]),
    ])
}

fn manual_crossed_domains() -> ReachabilityScopeContract {
    ReachabilityScopeContract::Domains(vec![
        ReachabilityDomain::new(vec![
            VertexId::from_path("DC.FLOOR_0.HALL_0.ROW_0.RACK_0.node0.nic0"),
            VertexId::from_path("DC.FLOOR_1.HALL_1.ROW_0.RACK_0.node0.nic0"),
        ]),
        ReachabilityDomain::new(vec![
            VertexId::from_path("DC.FLOOR_0.HALL_0.ROW_0.RACK_1.node1.nic0"),
            VertexId::from_path("DC.FLOOR_1.HALL_1.ROW_0.RACK_1.node1.nic0"),
        ]),
    ])
}

fn crossbar_bridge_graph(with_compute: bool, close_cycle: bool) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let graph_path = dir.path().join("crossbar-bridges.graph");
    let mut builder = GraphBuilder::new(
        &graph_path,
        TopologyMetadata {
            name: "crossbar_bridges".into(),
            num_vertices: if with_compute { 4 } else { 3 },
            estimated_edges: 2 + u64::from(with_compute) + u64::from(close_cycle),
        },
    )
    .unwrap();
    let switch = "switch-owner";
    let compute = "compute-owner";
    let mut hierarchy = flat_hierarchy(&[(switch, HierarchyKind::Switch)]);
    hierarchy[1].switch_tier = Some(fabric_graph::SwitchTierAssignment {
        ordinal: 0,
        role: fabric_graph::SwitchTierRole::Leaf,
        name: "fixture-leaf".into(),
    });
    if with_compute {
        hierarchy.push(HierarchyNodeSpec::new(
            HierarchyNodeId::from_stable_name(compute),
            Some(HierarchyNodeId::from_stable_name("test-root-id")),
            HierarchyKind::Compute,
            1,
            2,
            compute,
        ));
    }
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .unwrap();
    for (path, node_type, owner) in [
        ("switch.p0", NodeType::LeafPort, switch),
        ("switch.p1", NodeType::LeafPort, switch),
        ("switch#crossbar", NodeType::CrossbarPort, switch),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(node_type, path)
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    if with_compute {
        builder
            .add_vertex(
                VertexId::from_path("compute.nic0"),
                VertexAttrs::new(NodeType::ComputeNic, "compute.nic0")
                    .with_parent_id(HierarchyNodeId::from_stable_name(compute)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (serial, (left, right)) in [
        ("switch.p0", "switch#crossbar"),
        ("switch.p1", "switch#crossbar"),
    ]
    .into_iter()
    .chain(with_compute.then_some(("compute.nic0", "switch.p1")))
    .chain(close_cycle.then_some(("switch.p0", "switch.p1")))
    .enumerate()
    {
        // Switch-internal hub incidence is logical forwarding, never a
        // physical cable (GraphIR relation contract).
        if right.ends_with("#crossbar") {
            builder
                .add_forwarding_edge(
                    EdgeId::from_raw(serial as u64 + 1),
                    VertexId::from_path(left),
                    VertexId::from_path(right),
                    HierarchyNodeId::from_stable_name(switch),
                )
                .unwrap();
            continue;
        }
        builder
            .add_edge(
                EdgeId::from_raw(serial as u64 + 1),
                VertexId::from_path(left),
                VertexId::from_path(right),
                EdgeAttrs::new(format!("test-edge-{serial}"), 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(&graph_path).unwrap();
    (dir, graph)
}

// ============================================================================
// FullMeshReachability
// ============================================================================

#[test]
fn test_full_mesh_reachability_pass() {
    let (_dir, _fabric, graph) = clos_graph();
    let ctx = GraphContext { graph: &graph };
    let result = FullMeshReachability.check(&ctx);
    assert!(
        result.passed,
        "full mesh reachability should pass on CLOS design: {}",
        result.message
    );
    assert!(
        result.message.contains("reach each other"),
        "message should mention reachability: {}",
        result.message
    );
}

// NOTE: test_full_mesh_reachability_allows_isolated_plane_components removed
// during mate-key rearch cutover. Pre-cutover the dual-spine-hall fixture
// produced two isolated plane components (the validator's "isolated plane
// components" detail path). Post-cutover the IB planar planner pairs leaf↔
// spine raws across both halls so all compute vertices are mutually reachable
// — the validator correctly reports the stronger "all compute vertices
// reachable" message and the pre-cutover assertion is obsolete. Happy-path
// coverage for FullMeshReachability is retained by test_full_mesh_reachability_pass.

#[test]
fn global_reachability_rejects_disconnected_floor_hall_components() {
    let (_dir, _fabric, graph) =
        manual_isolated_floor_hall_scope_graph(ReachabilityScopeContract::Global);
    let ctx = GraphContext { graph: &graph };
    let result = FullMeshReachability.check(&ctx);
    assert!(
        !result.passed,
        "global reachability must reject the partition"
    );
    assert_eq!(result.severity, CheckSeverity::Error);
}

#[test]
fn global_reachability_counts_every_disconnected_compute_pair() {
    // Two reachable pairs in separate components leave all four cross-component
    // pairs unreachable. The source-representative check used to report only two.
    let (_dir, _fabric, graph) =
        manual_isolated_floor_hall_scope_graph(ReachabilityScopeContract::Global);
    let result = FullMeshReachability.check(&GraphContext { graph: &graph });
    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Error);
    assert_eq!(result.details.as_ref().unwrap()["unreachable_count"], 4);
    assert_eq!(
        result.details.as_ref().unwrap()["affected_compute_vertices"],
        4
    );
    assert!(result.message.contains("4 required pair(s) of NICs"));
    assert!(result
        .recommendation
        .as_ref()
        .unwrap()
        .explanation
        .contains("4 NICs cannot reach at least one required peer"));
}

#[test]
fn recommendation_serializes_only_its_explanation() {
    // The YAML-era section/before/after fields are gone: native designs are
    // edited in Verilog, so a recommendation is only its explanation.
    let (_dir, _fabric, graph) =
        manual_isolated_floor_hall_scope_graph(ReachabilityScopeContract::Global);
    let result = FullMeshReachability.check(&GraphContext { graph: &graph });
    let value = serde_json::to_value(&result).unwrap();
    let recommendation = value["recommendation"]
        .as_object()
        .expect("a failed reachability check carries a recommendation");
    assert_eq!(
        recommendation.keys().collect::<Vec<_>>(),
        ["explanation"],
        "recommendation must serialize only its explanation: {recommendation:?}"
    );
    assert!(recommendation["explanation"]
        .as_str()
        .unwrap()
        .contains("4 NICs cannot reach at least one required peer"));
}

#[test]
fn explicit_domains_allow_disconnected_floor_hall_components() {
    let (_dir, _fabric, graph) = manual_isolated_floor_hall_scope_graph(manual_isolated_domains());
    let ctx = GraphContext { graph: &graph };

    let result = FullMeshReachability.check(&ctx);

    assert!(
        result.passed,
        "explicit domains should pass: {}",
        result.message
    );
    assert!(result.message.contains("2 declared domain"));
}

// ============================================================================
// NoPartitions
// ============================================================================

#[test]
fn test_no_partitions_on_clos() {
    let (_dir, _fabric, graph) = clos_graph();
    let ctx = GraphContext { graph: &graph };
    let result = NoPartitions.check(&ctx);
    // The CLOS intent design may produce multiple connected components at the
    // strand level (e.g., isolated NVLink domains, separate backplane groups).
    // This test verifies the check runs correctly and reports the right severity.
    if result.passed {
        assert!(
            result.message.contains("connected component"),
            "should mention components: {}",
            result.message
        );
    } else {
        assert_eq!(
            result.severity,
            CheckSeverity::Warning,
            "NoPartitions failure should be Warning severity (strand-level partitions are expected)"
        );
        assert!(
            result.message.contains("partitioned"),
            "should mention partitioning: {}",
            result.message
        );
        // Verify details include component counts
        let details = result.details.as_ref().expect("should have details");
        assert!(details.get("num_components").is_some());
        assert!(details.get("component_sizes").is_some());
    }
}

#[test]
fn declared_isolated_domains_are_not_reported_as_faulty_partitions() {
    let (_dir, _fabric, graph) = manual_isolated_floor_hall_scope_graph(manual_isolated_domains());
    let result = NoPartitions.check(&GraphContext { graph: &graph });
    assert!(
        result.passed,
        "declared isolation should pass: {}",
        result.message
    );
    assert_eq!(result.severity, CheckSeverity::Info);
    assert!(result.message.contains("declared"));
    assert_eq!(result.details.as_ref().unwrap()["num_components"], 2);
}

#[test]
fn mixed_declared_domains_are_a_short_error() {
    let (_dir, _fabric, graph) = manual_isolated_floor_hall_scope_graph(manual_crossed_domains());
    let result = NoPartitions.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "crossed domains must not be excused");
    assert_eq!(result.severity, CheckSeverity::Error);
    assert!(
        result
            .message
            .starts_with("short between declared reachability domains: "),
        "{}",
        result.message
    );
    assert!(result.message.contains("joined in one connected component"));
    let shorts = &result.details.as_ref().unwrap()["shorts"];
    assert!(
        shorts[0]["domains"].as_array().unwrap().len() >= 2,
        "{shorts}"
    );
    assert!(shorts[0]["domains"][0]["member"].is_string(), "{shorts}");
}

#[test]
fn connected_graph_joining_declared_domains_is_a_short_error() {
    let (_dir, _fabric, graph) = manual_floor_hall_scope_graph(manual_isolated_domains(), true);
    let result = NoPartitions.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "{}", result.message);
    assert_eq!(result.severity, CheckSeverity::Error);
    assert!(
        result
            .message
            .starts_with("short between declared reachability domains: "),
        "{}",
        result.message
    );
    assert!(result.message.contains("vertices"), "{}", result.message);
}

// ============================================================================
// NoBridges
// ============================================================================

#[test]
fn test_no_bridges_on_clos() {
    let (_dir, _fabric, graph) = clos_graph();
    let ctx = GraphContext { graph: &graph };
    let result = NoBridges.check(&ctx);
    // The CLOS fabric itself has no single-cable cut; its 16 single-homed
    // compute NICs each hang off one attachment cable, which is Info.
    assert!(!result.passed, "{}", result.message);
    assert_eq!(result.severity, CheckSeverity::Info, "{}", result.message);
    let details = result.details.as_ref().expect("cable bridge details");
    assert_eq!(details["fabric_cable_bridges"], 0, "{details}");
    assert_eq!(
        details["endpoint_attachment_cable_bridges"], 16,
        "{details}"
    );
    assert!(
        result
            .message
            .contains("no cable bridge between forwarding parts"),
        "{}",
        result.message
    );
}

/// RT-ARCH-772: crossbar forwarding is contracted into its switch and is
/// never a cut unit; a cable from a switch port back to the same switch is a
/// self-loop and is never a bridge.
#[test]
fn crossbar_forwarding_is_never_a_cable_bridge() {
    for close_cycle in [false, true] {
        let (_dir, graph) = crossbar_bridge_graph(false, close_cycle);
        let result = NoBridges.check(&GraphContext { graph: &graph });
        assert!(result.passed, "{close_cycle}: {}", result.message);
        assert!(
            result.message.contains("no cable bridges"),
            "{}",
            result.message
        );
        let details = result.details.as_ref().unwrap();
        assert_eq!(details["fabric_cable_bridges"], 0);
        assert_eq!(details["endpoint_attachment_cable_bridges"], 0);
        assert_eq!(details["shared_risk_assessed"], false);
        let report = serde_json::to_string(&result).unwrap().to_lowercase();
        assert!(!report.contains("crossbar-adjacent"));
    }
}

/// RT-ARCH-772: one cable between two switches splits the fabric. With no
/// compute endpoints its loss costs no required pair, so it is Info, not a
/// Warning (XIAO retest, RT-ARCH-779); it is still named in the details.
#[test]
fn single_cable_between_switches_without_required_pairs_is_informational() {
    let (_dir, graph) = two_switch_graph(1);
    let result = NoBridges.check(&GraphContext { graph: &graph });
    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Info, "{}", result.message);
    assert!(
        result
            .message
            .contains("1 cable bridge(s) between forwarding parts cut no required pair"),
        "{}",
        result.message
    );
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["fabric_cable_bridges"], 1);
    assert_eq!(details["fabric_cable_bridges_losing_required_pairs"], 0);
    assert_eq!(details["sample_fabric_bridges"][0], "a-b-0");

    // Two parallel cables: no bridge.
    let (_dir, graph) = two_switch_graph(2);
    let result = NoBridges.check(&GraphContext { graph: &graph });
    assert!(result.passed, "{}", result.message);
}

/// RT-ARCH-772: a single-homed NIC hangs off one cable. That is reported as
/// Info (not passed), not as a fabric split.
#[test]
fn single_homed_endpoints_are_informational_cable_bridges() {
    let (_dir, graph) = crossbar_bridge_graph(true, false);
    let result = NoBridges.check(&GraphContext { graph: &graph });
    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Info);
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["endpoint_attachment_cable_bridges"], 1);
    assert_eq!(details["fabric_cable_bridges"], 0);
    assert!(
        !result.message.contains("endpoint attachment cable bridge"),
        "{}",
        result.message
    );
}

/// XIAO retest (RT-ARCH-779): a chain of 12 switches with one host each, and
/// a host-less switch `zz-dangle` off s00. Chain cable i splits (i+1) hosts
/// from (11-i), so the warning ranks `chain-05` (36 pairs) first, lists ten of
/// the eleven chain bridges with "and 1 more", and leaves the dangling cable,
/// which costs no required pair, out of the warning count.
#[test]
fn fabric_bridges_warn_by_required_pairs_lost_and_count_the_rest() {
    let (_dir, graph) = switch_chain_graph(12);
    let result = NoBridges.check(&GraphContext { graph: &graph });
    assert!(!result.passed);
    assert_eq!(
        result.severity,
        CheckSeverity::Warning,
        "{}",
        result.message
    );
    let message = &result.message;
    assert!(
        message.starts_with("11 single point(s) of failure cut required pairs"),
        "{message}"
    );
    assert!(
        message.contains("fabric cable chain-05 cuts 36 pair(s) of NICs"),
        "{message}"
    );
    assert!(message.contains("and 1 more"), "{message}");
    assert!(!message.contains("zz-dangle"), "{message}");
    // The twelve hosts' own attachments are in the details, not in the row.
    assert!(!message.contains("endpoint attachment"), "{message}");
    assert!(
        message.contains("1 cable bridge(s) between forwarding parts cut no required pair"),
        "{message}"
    );
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["fabric_cable_bridges"], 12);
    assert_eq!(details["fabric_cable_bridges_losing_required_pairs"], 11);
    assert_eq!(details["sample_fabric_bridges"][0], "chain-05");
    assert_eq!(details["sample_fabric_bridge_lost_required_pairs"][0], 36);
    assert_eq!(details["endpoint_attachment_cable_bridges"], 12);
}

/// `count` switches s00.. in a chain (cables `chain-NN`), one compute host on
/// each (attachment cables `att-NN`), and a host-less switch `zz` hanging
/// off s00 by cable `zz-dangle`.
fn switch_chain_graph(count: usize) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let graph_path = dir.path().join("switch-chain.graph");
    let switches = (0..count).map(|i| format!("s{i:02}")).collect::<Vec<_>>();
    let hosts = (0..count).map(|i| format!("h{i:02}")).collect::<Vec<_>>();
    let mut devices = switches
        .iter()
        .map(|name| (name.as_str(), HierarchyKind::Switch))
        .collect::<Vec<_>>();
    devices.push(("zz", HierarchyKind::Switch));
    devices.extend(
        hosts
            .iter()
            .map(|name| (name.as_str(), HierarchyKind::Compute)),
    );
    // Switch ports: up, down, host, dangle; plus a crossbar.
    let ports = ["up", "down", "host", "dangle"];
    let mut vertices = Vec::new();
    for switch in switches.iter().map(String::as_str).chain(["zz"]) {
        for port in ports {
            vertices.push((
                format!("{switch}.{port}"),
                NodeType::GenericPort,
                switch.to_string(),
            ));
        }
        vertices.push((
            format!("{switch}#crossbar"),
            NodeType::CrossbarPort,
            switch.to_string(),
        ));
    }
    for host in &hosts {
        vertices.push((format!("{host}.nic"), NodeType::ComputeNic, host.clone()));
    }
    let mut cables = Vec::new();
    for i in 0..count - 1 {
        cables.push((
            format!("s{i:02}.up"),
            format!("s{:02}.down", i + 1),
            format!("chain-{i:02}"),
        ));
    }
    for i in 0..count {
        cables.push((
            format!("h{i:02}.nic"),
            format!("s{i:02}.host"),
            format!("att-{i:02}"),
        ));
    }
    cables.push(("s00.dangle".into(), "zz.down".into(), "zz-dangle".into()));
    let mut builder = GraphBuilder::new(
        &graph_path,
        TopologyMetadata {
            name: "switch_chain".into(),
            num_vertices: vertices.len() as u64,
            estimated_edges: (4 * (count + 1) + cables.len()) as u64,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(flat_hierarchy(&devices), ReachabilityScopeContract::Global)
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
    for switch in switches.iter().map(String::as_str).chain(["zz"]) {
        for port in ports {
            let left = VertexId::from_path(&format!("{switch}.{port}"));
            let right = VertexId::from_path(&format!("{switch}#crossbar"));
            builder
                .add_forwarding_edge(
                    EdgeId::from_vertices(left, right, 0),
                    left,
                    right,
                    HierarchyNodeId::from_stable_name(switch),
                )
                .unwrap();
        }
    }
    for (left, right, name) in &cables {
        let (left, right) = (VertexId::from_path(left), VertexId::from_path(right));
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, 0),
                left,
                right,
                EdgeAttrs::new(name.as_str(), 0, 100).with_segment_cable_names(vec![name.clone()]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(&graph_path).unwrap();
    (dir, graph)
}

/// Two switches (two ports and a crossbar each) joined by `cables`
/// single-strand cables `a-b-<i>`.
fn two_switch_graph(cables: usize) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let graph_path = dir.path().join("two-switch.graph");
    let mut builder = GraphBuilder::new(
        &graph_path,
        TopologyMetadata {
            name: "two_switch".into(),
            num_vertices: 6,
            estimated_edges: 4 + cables as u64,
        },
    )
    .unwrap();
    let hierarchy = flat_hierarchy(&[("a", HierarchyKind::Switch), ("b", HierarchyKind::Switch)]);
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .unwrap();
    for switch in ["a", "b"] {
        for vertex in ["p0", "p1", "#crossbar"] {
            let path = if vertex == "#crossbar" {
                format!("{switch}#crossbar")
            } else {
                format!("{switch}.{vertex}")
            };
            let node_type = if vertex == "#crossbar" {
                NodeType::CrossbarPort
            } else {
                NodeType::GenericPort
            };
            builder
                .add_vertex(
                    VertexId::from_path(&path),
                    VertexAttrs::new(node_type, path.as_str())
                        .with_parent_id(HierarchyNodeId::from_stable_name(switch)),
                )
                .unwrap();
        }
    }
    builder.vertices_complete().unwrap();
    for switch in ["a", "b"] {
        for port in ["p0", "p1"] {
            let left = VertexId::from_path(&format!("{switch}.{port}"));
            let right = VertexId::from_path(&format!("{switch}#crossbar"));
            builder
                .add_forwarding_edge(
                    EdgeId::from_vertices(left, right, 0),
                    left,
                    right,
                    HierarchyNodeId::from_stable_name(switch),
                )
                .unwrap();
        }
    }
    for index in 0..cables {
        let left = VertexId::from_path(&format!("a.p{index}"));
        let right = VertexId::from_path(&format!("b.p{index}"));
        let name = format!("a-b-{index}");
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, 0),
                left,
                right,
                EdgeAttrs::new(name.as_str(), 0, 100).with_segment_cable_names(vec![name.clone()]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(&graph_path).unwrap();
    (dir, graph)
}

// ============================================================================
// UniformDegree
// ============================================================================

#[test]
fn test_uniform_degree() {
    let (_dir, _fabric, graph) = clos_graph();
    let ctx = GraphContext { graph: &graph };
    let result = UniformDegree.check(&ctx);
    // In a well-structured CLOS, switches in the same tier typically have
    // uniform degree. If not, it should be a Warning.
    if !result.passed {
        assert_eq!(
            result.severity,
            CheckSeverity::Warning,
            "UniformDegree should produce Warning severity, not Error"
        );
    }
}

#[test]
fn a_spare_port_beside_a_cabled_port_is_uniform() {
    // p0 is spare (degree 1, the crossbar only) and p1 is cabled (degree 2): only cabled ports
    // are compared, so this passes (RT-ARCH-808 finding 35).
    let (_dir, graph) = crossbar_bridge_graph(true, false);
    let result = UniformDegree.check(&GraphContext { graph: &graph });
    assert!(result.passed, "{}", result.message);
}

// ============================================================================
// OversubscriptionMatch
// ============================================================================

#[test]
fn standalone_graph_oversubscription_requires_active_pair_and_rate_evidence() {
    let (_dir, _fabric, graph) = standalone_lane_evidence_graph(8, 8);
    let result = OversubscriptionMatch {
        expected_leaf_to_spine: 1.0,
    }
    .check(&GraphContext { graph: &graph });

    assert!(!result.passed);
    assert_eq!(result.check_name(), "graph.oversubscription_match");
    assert_eq!(result.severity, CheckSeverity::Error);
    assert_eq!(result.stage(), fabric_validate::PipelineStage::Graph);
    let details = result.details.expect("typed missing-evidence details");
    assert_eq!(details["reason_code"], "graphir_lane_evidence_unavailable");
    assert_eq!(details["evidence_status"], "missing");
    assert_eq!(
        details["required_evidence"],
        serde_json::json!([
            "connector_profile_identity",
            "active_pair_geometry",
            "transceiver_capacity_or_exact_lane_rate",
            "edge_to_active_pair_binding",
        ])
    );
    assert_eq!(
        details["required_predecessor"],
        "validated_versioned_profile_predecessor"
    );
    assert!(details.get("down_lanes").is_none());
    assert!(details.get("up_lanes").is_none());
    assert!(details.get("observed_ratio").is_none());
    assert!(details.get("verdict").is_none());
}

// ============================================================================
// NonBlocking
// ============================================================================

#[test]
fn standalone_graph_nonblocking_requires_active_pair_and_rate_evidence() {
    let (_dir, _fabric, graph) = standalone_lane_evidence_graph(8, 8);
    let result = NonBlocking.check(&GraphContext { graph: &graph });

    assert!(!result.passed);
    assert_eq!(result.check_name(), "graph.non_blocking");
    assert_eq!(result.severity, CheckSeverity::Error);
    assert_eq!(result.stage(), fabric_validate::PipelineStage::Graph);
    let details = result.details.expect("typed missing-evidence details");
    assert_eq!(details["reason_code"], "graphir_lane_evidence_unavailable");
    assert_eq!(details["evidence_status"], "missing");
    assert_eq!(
        details["required_evidence"],
        serde_json::json!([
            "connector_profile_identity",
            "active_pair_geometry",
            "transceiver_capacity_or_exact_lane_rate",
            "edge_to_active_pair_binding",
        ])
    );
    assert_eq!(
        details["required_predecessor"],
        "validated_versioned_profile_predecessor"
    );
    assert!(details.get("down_lanes").is_none());
    assert!(details.get("up_lanes").is_none());
    assert!(details.get("blocking_count").is_none());
}

// ============================================================================
// NMinus1Resilience
// ============================================================================

#[test]
fn test_n_minus_1_resilience_clos() {
    // In a standard CLOS, leaf switches are single-homed to compute nodes,
    // so removing a leaf WILL isolate its computes. However, spine and core
    // switches should be resilient (redundant paths exist at higher tiers).
    //
    // This test verifies the check runs correctly and reports the right
    // severity and details.
    let fabric = native_fabric("examples/designs/fat-tree-k4/design.v");
    let (_dir, graph) = build_graph(&fabric);
    let ctx = GraphContext { graph: &graph };
    let result = NMinus1Resilience.check(&ctx);

    assert_eq!(
        result.check_name(),
        "graph.n_minus_1_resilience",
        "check name should match"
    );
    assert_eq!(
        result.stage(),
        fabric_validate::PipelineStage::Graph,
        "should be Graph stage"
    );

    // A standard CLOS with single-homed compute nodes will fail N-1 at the
    // leaf layer (removing a leaf isolates its computes). The check should
    // report this as a Warning.
    if !result.passed {
        assert_eq!(
            result.severity,
            CheckSeverity::Warning,
            "NMinus1Resilience should produce Warning severity"
        );
        let details = result.details.as_ref().expect("should have details");
        assert!(details.get("failed_count").is_some());
        assert!(details.get("total_switches").is_some());
        assert!(details.get("sample_failures").is_some());

        // The failures should be from leaf switches (single-homed computes).
        // Verify the detail structure is well-formed.
        let sample = details["sample_failures"]
            .as_array()
            .expect("sample should be array");
        assert!(
            !sample.is_empty(),
            "should have at least one sample failure"
        );
        for entry in sample {
            assert!(
                entry.get("switch").is_some(),
                "entry should have switch path"
            );
            assert!(
                entry.get("unreachable_compute").is_some(),
                "entry should have unreachable count"
            );
        }
    }
    // If it passed, that's fine too — the check ran without error.
}

// ============================================================================
// Combined run
// ============================================================================

#[test]
fn test_all_graph_checks_run() {
    let (_dir, _fabric, graph) = clos_graph();
    let ctx = GraphContext { graph: &graph };

    let checks: Vec<Box<dyn GraphCheck>> = vec![
        Box::new(FullMeshReachability),
        Box::new(NoPartitions),
        Box::new(NoBridges),
        Box::new(UniformDegree),
        Box::new(OversubscriptionMatch {
            expected_leaf_to_spine: 1.0,
        }),
        Box::new(NonBlocking),
        Box::new(NMinus1Resilience),
    ];

    let results = fabric_validate::run_graph_checks(&checks, &ctx);
    assert_eq!(results.len(), 7, "should produce 7 check results");

    // FullMeshReachability must pass
    assert!(
        results[0].passed,
        "FullMeshReachability: {}",
        results[0].message
    );
    // NoPartitions may fail on this topology (strand-level isolated groups)
    // but it must have correct check_name
    assert_eq!(results[1].check_name(), "graph.no_partitions");
    // NoBridges may report warnings
    assert_eq!(results[2].check_name(), "graph.no_bridges");
    // UniformDegree may report warnings
    assert_eq!(results[3].check_name(), "graph.uniform_degree");
    // OversubscriptionMatch
    assert_eq!(results[4].check_name(), "graph.oversubscription_match");
    // NonBlocking
    assert_eq!(results[5].check_name(), "graph.non_blocking");
    // NMinus1Resilience
    assert_eq!(results[6].check_name(), "graph.n_minus_1_resilience");

    // All checks should be Graph stage
    for r in &results {
        assert_eq!(
            r.stage(),
            fabric_validate::PipelineStage::Graph,
            "all checks should be Graph stage"
        );
    }
}

#[test]
fn graph_check_reports_are_identical_after_reopen_without_fabricdef() {
    fn checks() -> Vec<Box<dyn GraphCheck>> {
        vec![
            Box::new(FullMeshReachability),
            Box::new(NoPartitions),
            Box::new(NoBridges),
            Box::new(UniformDegree),
            Box::new(OversubscriptionMatch {
                expected_leaf_to_spine: 1.0,
            }),
            Box::new(NonBlocking),
            Box::new(NMinus1Resilience),
        ]
    }

    let (dir, fabric, graph) = clos_graph();
    let before = fabric_validate::run_graph_checks(&checks(), &GraphContext { graph: &graph });
    let before = serde_json::to_value(before).unwrap();
    drop(graph);
    drop(fabric);

    let reopened = FabricGraph::open(dir.path().join("test.graph")).unwrap();
    let after = fabric_validate::run_graph_checks(&checks(), &GraphContext { graph: &reopened });
    let after = serde_json::to_value(after).unwrap();

    assert_eq!(after, before);
}

// ============================================================================
// RT-ARCH-089: persisted GraphIR connector profile evidence
// ============================================================================

const PROFILE_CATALOG: &str = concat!(
    r#"{"Mpo12":{"active_pairs":[{"rx_position":11,"tx_position":0},"#,
    r#"{"rx_position":10,"tx_position":1},{"rx_position":9,"tx_position":2},"#,
    r#"{"rx_position":8,"tx_position":3}],"position_count":12,"#,
    r#""unused_positions":[4,5,6,7]},"#,
    r#""Mpo8":{"active_pairs":[{"rx_position":7,"tx_position":0},"#,
    r#"{"rx_position":6,"tx_position":1},{"rx_position":5,"tx_position":2},"#,
    r#"{"rx_position":4,"tx_position":3}],"position_count":8,"unused_positions":[]}}"#,
);

/// Ports in cage order: (path, node type, owner, profile, capacity Gbps).
type ProfiledPort = (&'static str, NodeType, &'static str, &'static str, u32);

/// Two compute NICs on one leaf (MPO8 and 12-strand MPO12 downlinks) and one
/// MPO12 uplink to a spine; each port is one single-face cage. With `None`
/// for a port's profile, that port has no persisted face.
fn profiled_leaf_graph(ports: &[ProfiledPort], omit: Option<&str>) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let cables = [
        ("down-mpo8", "compute0.nic0", "leaf0.p0", 8u16),
        ("down-mpo12", "compute1.nic0", "leaf0.p1", 12),
        ("up-mpo12", "leaf0.p2", "spine0.p0", 12),
    ];
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: "profiled-leaf".into(),
            num_vertices: ports.len() as u64,
            estimated_edges: 32,
        },
        cables.len() as u64,
    )
    .unwrap();
    builder
        .set_typed_identity(
            {
                let mut hierarchy = flat_hierarchy(&[
                    ("compute0", HierarchyKind::Compute),
                    ("compute1", HierarchyKind::Compute),
                    ("leaf0", HierarchyKind::Switch),
                    ("spine0", HierarchyKind::Switch),
                ]);
                hierarchy[3].switch_tier =
                    switch_tier(0, fabric_graph::SwitchTierRole::Leaf, "leaf");
                hierarchy[4].switch_tier =
                    switch_tier(1, fabric_graph::SwitchTierRole::Spine, "spine");
                hierarchy
            },
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, node_type, owner, _, _) in ports {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(*node_type, *path)
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (cable, a, b, strands) in cables {
        let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
        for strand in 0..strands {
            builder
                .add_edge(
                    EdgeId::from_vertices(a, b, strand),
                    a,
                    b,
                    EdgeAttrs::new(cable, strand, 100),
                )
                .unwrap();
        }
    }
    builder.finish().unwrap();

    let profiles = vec!["Mpo12".to_string(), "Mpo8".to_string()];
    let mut faces = Vec::new();
    let mut face_ports = Vec::new();
    for (path, _, _, profile, capacity) in ports {
        if omit == Some(*path) {
            continue;
        }
        faces.push(fabric_graph::PackedConnectorFaceProfile {
            cage: faces.len() as u32,
            face_ordinal: 0,
            profile: profiles.iter().position(|name| name == profile).unwrap() as u32,
            active_pairs: 4,
            cage_capacity_gbps: *capacity,
            port_start: face_ports.len() as u32,
            port_count: 1,
            reserved: 0,
        });
        face_ports.push(VertexId::from_path(path));
    }
    fabric_graph::write_connector_profile_evidence(
        dir.path(),
        &fabric_graph::ConnectorProfileEvidenceRows {
            connector_catalog_canonical_json: PROFILE_CATALOG.as_bytes().to_vec(),
            connector_catalog_digest:
                fabric_graph::connector_profiles::connector_catalog_bytes_digest(
                    PROFILE_CATALOG.as_bytes(),
                ),
            profiles,
            cage_count: faces.len() as u32,
            faces,
            face_ports,
        },
    )
    .unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

fn profiled_ports(uplink_gbps: u32) -> Vec<ProfiledPort> {
    vec![
        (
            "compute0.nic0",
            NodeType::ComputeNic,
            "compute0",
            "Mpo8",
            400,
        ),
        (
            "compute1.nic0",
            NodeType::ComputeNic,
            "compute1",
            "Mpo12",
            400,
        ),
        ("leaf0.p0", NodeType::LeafPort, "leaf0", "Mpo8", 400),
        ("leaf0.p1", NodeType::LeafPort, "leaf0", "Mpo12", 400),
        (
            "leaf0.p2",
            NodeType::LeafPort,
            "leaf0",
            "Mpo12",
            uplink_gbps,
        ),
        (
            "spine0.p0",
            NodeType::SpinePort,
            "spine0",
            "Mpo12",
            uplink_gbps,
        ),
    ]
}

fn reason(result: &fabric_validate::CheckResult) -> String {
    result
        .details
        .as_ref()
        .and_then(|details| details["reason_code"].as_str())
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn graph_oversubscription_and_non_blocking_consume_persisted_profile_evidence() {
    // 400G down over MPO8 + 400G down over a 12-strand MPO12 versus a 400G
    // MPO12 uplink: exactly 2:1. Strand counts (8, 12, 12) never enter: a
    // strand-halving oracle would have counted 4 + 6 down pairs against 6 up.
    let (_dir, graph) = profiled_leaf_graph(&profiled_ports(400), None);
    let ctx = GraphContext { graph: &graph };
    let oversub = |expected: f64| {
        OversubscriptionMatch {
            expected_leaf_to_spine: expected,
        }
        .check(&ctx)
    };
    let exact = oversub(2.0);
    assert!(exact.passed, "{}", exact.message);
    let details = exact.details.as_ref().unwrap();
    assert_eq!(details["evidence"], "graphir_connector_profile_table");
    assert_eq!(details["leaves"], 1);
    assert!(oversub(3.0).passed);
    let over = oversub(1.5);
    assert!(!over.passed);
    assert_eq!(over.severity, CheckSeverity::Error);
    assert!(
        over.message.contains("down=800/1 up=400/1"),
        "{}",
        over.message
    );
    let blocking = NonBlocking.check(&ctx);
    assert!(!blocking.passed);
    assert!(
        blocking.message.contains("down=800/1 > up=400/1"),
        "{}",
        blocking.message
    );

    // Doubling uplink capacity on the same 12-strand MPO12 cable makes the
    // leaf exactly non-blocking.
    let (_dir, graph) = profiled_leaf_graph(&profiled_ports(800), None);
    let ctx = GraphContext { graph: &graph };
    assert!(NonBlocking.check(&ctx).passed);
    assert!(
        OversubscriptionMatch {
            expected_leaf_to_spine: 1.0
        }
        .check(&ctx)
        .passed
    );

    // Fail closed: conflicting endpoint evidence and a missing face binding.
    let mut conflicting = profiled_ports(400);
    conflicting[1].4 = 200;
    let (_dir, graph) = profiled_leaf_graph(&conflicting, None);
    let ctx = GraphContext { graph: &graph };
    for result in [
        OversubscriptionMatch {
            expected_leaf_to_spine: 4.0,
        }
        .check(&ctx),
        NonBlocking.check(&ctx),
    ] {
        assert!(!result.passed);
        assert_eq!(reason(&result), "graphir_profile_endpoint_conflict");
    }
    let (_dir, graph) = profiled_leaf_graph(&profiled_ports(400), Some("spine0.p0"));
    let result = NonBlocking.check(&GraphContext { graph: &graph });
    assert!(!result.passed);
    assert_eq!(reason(&result), "graphir_profile_face_binding_missing");

    // Without the table, the graph stays typed-unavailable.
    let (_dir, _fabric, legacy) = standalone_lane_evidence_graph(8, 8);
    assert!(legacy.connector_profile_evidence().is_none());
    let ctx = GraphContext { graph: &legacy };
    for result in [
        OversubscriptionMatch {
            expected_leaf_to_spine: 1.0,
        }
        .check(&ctx),
        NonBlocking.check(&ctx),
    ] {
        assert!(!result.passed);
        assert_eq!(reason(&result), "graphir_lane_evidence_unavailable");
    }
}

/// `graph.no_partitions` on the connected two-domain graph, with these accepted isolation findings
/// (group, domains) named to the descriptors.
fn joined_declared_domains_with_accepted(
    findings: &[(&str, &[&str])],
) -> fabric_validate::CheckResult {
    let (_dir, _fabric, graph) = manual_floor_hall_scope_graph(manual_isolated_domains(), true);
    let descriptors = fabric_validate::domains::DomainDescriptors::declared([
        (
            "a".to_string(),
            Default::default(),
            vec![
                "DC.FLOOR_0.HALL_0.ROW_0.RACK_0.node0.nic0".to_string(),
                "DC.FLOOR_0.HALL_0.ROW_0.RACK_1.node1.nic0".to_string(),
            ],
        ),
        (
            "b".to_string(),
            Default::default(),
            vec![
                "DC.FLOOR_1.HALL_1.ROW_0.RACK_0.node0.nic0".to_string(),
                "DC.FLOOR_1.HALL_1.ROW_0.RACK_1.node1.nic0".to_string(),
            ],
        ),
    ])
    .with_accepted_isolation(findings.iter().map(|(group, domains)| {
        (
            group.to_string(),
            domains.iter().map(|domain| domain.to_string()).collect(),
        )
    }));
    production_graph_checks_for(descriptors)
        .iter()
        .find(|check| check.descriptor().name() == "graph.no_partitions")
        .expect("no_partitions is a production check")
        .check(&GraphContext { graph: &graph })
}

#[test]
fn a_short_covered_by_one_accepted_isolation_group_is_noted_not_failed() {
    let result = joined_declared_domains_with_accepted(&[("planes", &["a", "b"])]);
    assert!(result.passed, "{}", result.message);
    assert!(
        result
            .message
            .contains("short between declared reachability domains accepted")
            && result.message.contains("a, b are joined")
            && result.message.contains("accepted by plane contract planes"),
        "{}",
        result.message
    );
}

#[test]
fn a_short_without_one_group_covering_its_domains_is_still_an_error() {
    // No accepted finding, a finding about other domains, or findings of different groups for
    // different pairs: none covers the joined domains.
    for findings in [
        &[][..],
        &[("planes", &["a", "c"][..])][..],
        &[("planes", &["a"][..])][..],
    ] {
        let result = joined_declared_domains_with_accepted(findings);
        assert!(!result.passed, "{findings:?}: {}", result.message);
        assert_eq!(result.severity, CheckSeverity::Error);
        assert!(
            result
                .message
                .starts_with("short between declared reachability domains: a, b are joined"),
            "{}",
            result.message
        );
    }
}

#[test]
fn unavailable_bridge_evidence_is_a_failed_diagnostic_with_an_explicit_status() {
    let reason = "no contracted cut units are available";
    let finding = fabric_validate::graph::word_no_bridges(
        &fabric_analysis::check_summary::BridgeSummary::NotComputed {
            reason: reason.to_owned(),
        },
    );
    assert_eq!(finding.check_name(), "graph.no_bridges");
    assert_eq!(finding.severity, fabric_validate::CheckSeverity::Warning);
    assert!(!finding.passed);
    assert_eq!(finding.message, format!("not computed: {reason}"));
    let stored = serde_json::to_value(finding).unwrap();
    let reopened = fabric_validate::CheckResult::from_stored_row(&stored).unwrap();
    assert_eq!(
        reopened.details.unwrap(),
        serde_json::json!({ "status": "not_computed", "reason": reason })
    );
}
