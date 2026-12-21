use std::sync::Arc;

use fabric_engine::physical_routes::diagnose_materialized_rendering_context;
use fabric_model::connector_id::ConnectorId;
use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef,
    MaterializeDefaults, PortDef, PortDirection, PositionDef,
};

fn connector(
    id: ConnectorId,
    bind_port: &str,
    mate_key: &str,
    position: PositionDef,
) -> ConnectorDef {
    ConnectorDef {
        authored_cable_id: None,
        id,
        connector_type: "Mpo8".into(),
        bind_port: Some(bind_port.into()),
        parent: None,
        parent_index: None,
        position: Some(position),
        mate_key: Some(mate_key.into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: None,
        part: None,
        medium: Some(CableMedium::Fiber),
    }
}

#[test]
fn materialized_rendering_does_not_relabel_projected_length_as_authored() {
    let source_port = "rack.source.p0";
    let target_port = "rack.target.p0";
    let mate_key = "geometry-inferred-cable";
    let mut source = FabricDef::new("materialized-length-authority");
    source.computes = vec![
        ComputeDef {
            name: "source".into(),
            path: "rack.source".into(),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: source_port.into(),
                direction: PortDirection::Up,
            }],
            height_u: Some(1),
            ..ComputeDef::default()
        },
        ComputeDef {
            name: "target".into(),
            path: "rack.target".into(),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: target_port.into(),
                direction: PortDirection::Down,
            }],
            height_u: Some(1),
            ..ComputeDef::default()
        },
    ];
    source.graph_hierarchy = vec![
        GraphHierarchyNodeDef {
            local_id: "rack".into(),
            path: "rack".into(),
            parent_path: None,
            kind: NodeKind::Datacenter,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        },
        GraphHierarchyNodeDef {
            local_id: "source".into(),
            path: "rack.source".into(),
            parent_path: Some("rack".into()),
            kind: NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 1,
        },
        GraphHierarchyNodeDef {
            local_id: "target".into(),
            path: "rack.target".into(),
            parent_path: Some("rack".into()),
            kind: NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 1,
            traversal_order: 2,
        },
    ];
    source.connectors = vec![
        connector(
            ConnectorId::direct_for_pair(source_port, target_port),
            source_port,
            mate_key,
            PositionDef {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
        ),
        connector(
            ConnectorId::direct_for_pair(target_port, source_port),
            target_port,
            mate_key,
            PositionDef {
                x: 1.0,
                y: 1.0,
                z: 0.0,
            },
        ),
    ];
    source.connections.push(ConnectionDef {
        src_path: source_port.into(),
        dst_path: target_port.into(),
        positions: 8,
        length_nm: Some(fabric_model::Length::from_nm(1_414_213_563)),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: Some(mate_key.into()),
        polarity: None,
    });

    let materialized = fabric_engine::materialization::materialize(
        &source,
        MaterializeDefaults {
            skip_strands: true,
            skip_bom: true,
            ..Default::default()
        },
    )
    .expect("materialize exact geometry-derived cable length");
    assert_eq!(materialized.cables.len(), 1);
    assert_eq!(
        materialized.cables[0].length_m.unwrap().to_bits(),
        1.414_213_563_f64.to_bits()
    );

    let mut reconstructed = source;
    reconstructed.connections.clear();
    let context = diagnose_materialized_rendering_context(reconstructed, Arc::new(materialized))
        .expect("bind materialized-only rendering context");

    assert!(
        context
            .fabric_for_diagnostic_rendering()
            .connectors
            .iter()
            .all(|connector| connector.length_m.is_none()),
        "a geometry-projected materialized cable length is not authored ConnectorDef evidence"
    );
    assert_eq!(
        context.materialized_for_diagnostic_rendering().cables[0]
            .length_m
            .unwrap()
            .to_bits(),
        1.414_213_563_f64.to_bits(),
        "the materialized DTO retains its exact projected display length"
    );
}
