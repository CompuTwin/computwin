//! RT353: a raw compatible graph must not turn absent tier authority into trust.
use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata};
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, FabricDef, PortDef, PortDirection, Provenance,
    SwitchDef, Unverified,
};
use fabric_trust::{validate_fabricdef_root, validate_lower_graph, LowerValidationError, Unmet};
use tempfile::TempDir;
fn tiny_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("trust-lower-fixture");

    fabric.add_switch(SwitchDef {
        name: "leaf-0".to_string(),
        path: "leaf-0".to_string(),
        tier: "leaf".to_string(),
        num_ports: 2,
        populated_ports: None,
        ports: vec![
            PortDef {
                index: 0,
                path: "leaf-0.p0".to_string(),
                direction: PortDirection::Down,
            },
            PortDef {
                index: 1,
                path: "leaf-0.p1".to_string(),
                direction: PortDirection::Up,
            },
        ],
        location: None,
        position_3d: None,
        part: None,
        height_u: None,
    });

    fabric.add_compute(ComputeDef {
        name: "compute-0".to_string(),
        path: "compute-0".to_string(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "compute-0.nic0".to_string(),
            direction: PortDirection::Up,
        }],
        num_nvlink_ports: 0,
        nvlink_ports: Vec::new(),
        location: None,
        position_3d: None,
        part: None,
        height_u: None,
    });

    fabric.add_connection(ConnectionDef {
        src_path: "compute-0.nic0".to_string(),
        dst_path: "leaf-0.p0".to_string(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });

    let root = "trust-lower-fixture-root".to_string();
    fabric.graph_hierarchy = vec![
        fabric_model::GraphHierarchyNodeDef {
            local_id: root.clone(),
            path: root.clone(),
            parent_path: None,
            kind: fabric_model::schema::NodeKind::Datacenter,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        },
        fabric_model::GraphHierarchyNodeDef {
            local_id: "leaf-0".into(),
            path: "leaf-0".into(),
            parent_path: Some(root.clone()),
            kind: fabric_model::schema::NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 1,
        },
        fabric_model::GraphHierarchyNodeDef {
            local_id: "compute-0".into(),
            path: "compute-0".into(),
            parent_path: Some(root),
            kind: fabric_model::schema::NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 1,
            traversal_order: 2,
        },
    ];

    fabric
}
fn build_graph(fabric: &FabricDef) -> (TempDir, FabricGraph) {
    let dir = tempfile::tempdir().expect("temp graph dir");
    let cardinality =
        fabric_engine::graph_lowering_cardinality(fabric).expect("exact GraphIR cardinality");
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        metadata,
        cardinality.num_cables,
    )
    .expect("graph builder");
    fabric_engine::lower_fabric_to_graph(
        fabric,
        fabric_graph::ReachabilityScopeContract::Global,
        &mut builder,
    )
    .expect("lower fabric to GraphIR");
    builder.finish().expect("finish graph");
    let graph = FabricGraph::open(dir.path()).expect("open graph");
    (dir, graph)
}

fn check(fabric: FabricDef) -> Result<(), LowerValidationError> {
    let (_dir, graph) = build_graph(&fabric);
    let root = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::missing_switch_tier_authority::checked_connector_catalog(),
        Unverified::new(fabric, Provenance::with_source("rt353", "fabric")),
    )
    .expect("fixture is an admitted FabricDef root");
    validate_lower_graph(
        &root,
        Unverified::new(graph, Provenance::with_source("rt353", "graph")),
    )
    .map(|_| ())
}
fn typed() -> FabricDef {
    let mut fabric = tiny_fabric();
    fabric.switch_tiers = vec![fabric_model::SwitchTierDef {
        name: "leaf".into(),
        role: fabric_model::SwitchTierRole::Leaf,
    }];
    fabric
}
fn assert_missing_rejected(fabric: FabricDef) {
    match check(fabric) {
        Err(LowerValidationError::Unmet(unmet)) => assert!(
            unmet
                .iter()
                .any(|item| matches!(item, Unmet::HierarchyMismatch { reason }
                if reason.contains("tier"))),
            "missing structured tier mismatch: {unmet:?}"
        ),
        other => panic!("missing tier authority must not mint a lower witness: {other:?}"),
    }
}
#[test]
fn typed_switch_authority_mints_lower_witness() {
    check(typed()).unwrap();
}
#[test]
fn stripped_top_level_switch_tiers_cannot_mint_lower_witness() {
    let mut fabric = typed();
    fabric.switch_tiers.clear();
    assert_missing_rejected(fabric);
}
#[test]
fn stripped_grouped_switch_tiers_cannot_mint_lower_witness() {
    let mut fabric = typed();
    fabric.groups.push(fabric_model::GroupDef {
        name: "group".into(),
        switches: std::mem::take(&mut fabric.switches),
        computes: Vec::new(),
    });
    check(fabric.clone()).expect("typed grouped control");
    fabric.switch_tiers.clear();
    assert_missing_rejected(fabric);
}
#[test]
fn auxiliary_only_switches_need_no_fabric_tier() {
    let mut fabric = tiny_fabric();
    fabric
        .auxiliary_switch_kinds
        .insert("leaf-0".into(), fabric_model::schema::NodeKind::NvSwitch);
    fabric.graph_hierarchy[1].kind = fabric_model::schema::NodeKind::NvSwitch;
    check(fabric).expect("explicit auxiliary identity is not a fabric tier");
}
#[test]
fn fabric_without_switches_needs_no_tier() {
    let mut fabric = tiny_fabric();
    fabric.switches.clear();
    fabric.connections.clear();
    fabric.graph_hierarchy.retain(|node| node.path != "leaf-0");
    fabric.graph_hierarchy[1].sibling_order = 0;
    fabric.graph_hierarchy[1].traversal_order = 1;
    check(fabric).expect("compute-only graph has no fabric tier obligation");
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
