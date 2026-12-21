use fabric_engine::materialization::materialize;
use fabric_model::{
    connector_id, CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef,
    MaterializeDefaults, PartSpec, PatchPanelDef, PortDef, PortDirection, PositionDef, Provenance,
    RackDef, SwitchDef, TransceiverDef, Unverified,
};
use fabric_model::{
    connector_id::PanelSide,
    materialized::LengthMethod,
    schema::{NodeKind, WiringPattern, WiringPatternStructured},
    GraphHierarchyNodeDef,
};
use fabric_trust::{
    materialized_view_digest, validate_fabricdef_root, validate_materialized,
    validate_materialized_diagnostic_projection, validate_materialized_view,
    validate_materialized_view_with_policy, MaterializedUnmet, MaterializedValidationError,
};

fn tiny_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("trust-materialized-fixture");

    fabric.add_switch(SwitchDef {
        name: "leaf-0".to_string(),
        path: "leaf-0".to_string(),
        tier: "leaf".to_string(),
        num_ports: 1,
        populated_ports: None,
        ports: vec![PortDef {
            index: 0,
            path: "leaf-0.p0".to_string(),
            direction: PortDirection::Down,
        }],
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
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
        height_u: Some(1),
    });
    fabric.graph_hierarchy = vec![
        GraphHierarchyNodeDef {
            local_id: "leaf-0".into(),
            path: "leaf-0".into(),
            parent_path: None,
            kind: NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        },
        GraphHierarchyNodeDef {
            local_id: "compute-0".into(),
            path: "compute-0".into(),
            parent_path: None,
            kind: NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 1,
            traversal_order: 1,
        },
    ];

    fabric.add_connection(ConnectionDef {
        src_path: "compute-0.nic0".to_string(),
        dst_path: "leaf-0.p0".to_string(),
        positions: 1,
        length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });

    fabric
}

fn tiny_fabric_with_transceiver() -> FabricDef {
    let mut fabric = tiny_fabric();
    fabric.transceivers.push(TransceiverDef {
        id: "leaf-0.xcvr0".into(),
        catalog_ref: None,
        form_factor: Some("QSFP-DD".into()),
        capacity_bps: 400_000_000_000,
        bind_port: "leaf-0.p0".into(),
        connector_ids: vec!["leaf-0.p0".into()],
        connector_types: vec!["Mpo8".into()],
        connector_lane_ports: Vec::new(),
        device_path: Some("leaf-0".into()),
        port_index: Some(0),
        port_label: Some("1".into()),
        part: None,
    });
    fabric
}

fn zero_port_switch(path: &str) -> SwitchDef {
    SwitchDef {
        name: path.into(),
        path: path.into(),
        tier: "leaf".into(),
        num_ports: 0,
        populated_ports: None,
        ports: Vec::new(),
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    }
}

fn zero_port_compute(path: &str) -> ComputeDef {
    ComputeDef {
        name: path.into(),
        path: path.into(),
        num_nics: 0,
        ports: Vec::new(),
        num_nvlink_ports: 0,
        nvlink_ports: Vec::new(),
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    }
}

fn tiny_fabric_with_materialized_cable() -> FabricDef {
    let mut fabric = tiny_fabric();
    fabric.connections[0].positions = 2;
    fabric.connections[0].cable_name = Some("CAB-TRUST-1".into());
    for (id, bind_port) in [
        (
            fabric_model::connector_id::direct("compute-0.nic0", "leaf-0.p0"),
            "compute-0.nic0",
        ),
        (
            fabric_model::connector_id::direct("leaf-0.p0", "compute-0.nic0"),
            "leaf-0.p0",
        ),
    ] {
        fabric.add_connector(ConnectorDef {
            authored_cable_id: None,
            id,
            connector_type: "LcDuplex".into(),
            bind_port: Some(bind_port.into()),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some("CAB-TRUST-1".into()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(3.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        });
    }
    fabric
}

fn tiny_fabric_with_inferred_materialized_cable() -> FabricDef {
    let mut fabric = tiny_fabric_with_materialized_cable();
    fabric.connectors[0].length_m = None;
    fabric.connectors[0].position = Some(PositionDef {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    });
    fabric.connectors[1].length_m = None;
    fabric.connectors[1].position = Some(PositionDef {
        x: 3.0,
        y: 4.0,
        z: 0.0,
    });
    fabric
}

fn two_cable_fabric_with_opposed_mate_and_public_order() -> FabricDef {
    let mut fabric = FabricDef::new("trust-stream-order-fixture");
    for (order, device) in ["a0", "a1", "z0", "z1"].into_iter().enumerate() {
        fabric.add_switch(SwitchDef {
            name: device.into(),
            path: device.into(),
            tier: "leaf".into(),
            num_ports: 1,
            populated_ports: None,
            ports: vec![PortDef {
                index: 0,
                path: format!("{device}.p0"),
                direction: PortDirection::Fabric,
            }],
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: device.into(),
            path: device.into(),
            parent_path: None,
            kind: NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: order as u32,
            traversal_order: order as u32,
        });
    }
    // Public cable order is a0__a1 then z0__z1, deliberately opposite the
    // source mate-key order a-mate then z-mate.
    for (mate_key, left, right) in [("z-mate", "a0.p0", "a1.p0"), ("a-mate", "z0.p0", "z1.p0")] {
        for (src, dst) in [(left, right), (right, left)] {
            fabric.add_connector(ConnectorDef {
                authored_cable_id: None,
                id: connector_id::direct(src, dst),
                connector_type: "LcDuplex".into(),
                bind_port: Some(src.into()),
                parent: None,
                parent_index: None,
                position: None,
                mate_key: Some(mate_key.into()),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: Some(1.0),
                part: None,
                medium: Some(CableMedium::Fiber),
            });
        }
    }
    fabric
}

fn tiny_fabric_with_asymmetric_panel() -> FabricDef {
    let mut fabric = tiny_fabric();
    fabric.racks.push(RackDef {
        id: "rack/opaque".into(),
        // No typed Row ancestor exists, so the exact physical row is
        // unknown (RT-ARCH-099 root obligation).
        row: None,
        position: Some(7),
        position_3d: Some(PositionDef {
            x: 10.0,
            y: 2.0,
            z: 1.0,
        }),
        rack_type: "48U".into(),
        template: Some("panel-rack".into()),
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    fabric.panels.push(PatchPanelDef {
        front_ports: None,
        back_ports: None,
        geometry: None,
        row_layout: None,
        id: "panel/opaque".into(),
        rack_id: "rack/opaque".into(),
        positions: 1,
        connector_type: "Mpo8".into(),
        panel_type: "breakout".into(),
        label: Some("PANEL-A".into()),
        position_3d: Some(PositionDef {
            x: 10.0,
            y: 2.0,
            z: 2.0,
        }),
        height_u: Some(2),
        tray: None,
        part: None,
        modules: Vec::new(),
        accessories: Vec::new(),
        template: Some("breakout-1x2".into()),
        wiring: Some(WiringPattern::Structured(
            WiringPatternStructured::Breakout {
                ratio: "1:2".into(),
            },
        )),
        front_connector: Some("Mpo8".into()),
        back_connector: Some("LcDuplex".into()),
        back_positions: Some(2),
    });
    for (position, side, connector_type) in [
        (0, PanelSide::Front, "Mpo8"),
        (0, PanelSide::Back, "LcDuplex"),
        (1, PanelSide::Back, "LcDuplex"),
    ] {
        fabric.add_connector(ConnectorDef {
            authored_cable_id: None,
            id: connector_id::panel_face("panel/opaque", position, side),
            connector_type: connector_type.into(),
            bind_port: None,
            parent: Some("panel/opaque".into()),
            parent_index: Some(position),
            position: None,
            mate_key: None,
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: None,
            part: None,
            medium: None,
        });
    }
    fabric.graph_hierarchy.extend([
        GraphHierarchyNodeDef {
            local_id: "rack/opaque".into(),
            path: "rack/opaque".into(),
            parent_path: None,
            kind: NodeKind::Rack,
            logical_plane_ordinal: None,
            sibling_order: 2,
            traversal_order: 2,
        },
        GraphHierarchyNodeDef {
            local_id: "panel/opaque".into(),
            path: "panel/opaque".into(),
            parent_path: Some("rack/opaque".into()),
            kind: NodeKind::PatchPanel,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 3,
        },
    ]);
    fabric
}

fn tiny_fabric_with_nvlink_pair() -> FabricDef {
    let mut fabric = tiny_fabric();
    fabric.computes[0].num_nvlink_ports = 1;
    fabric.computes[0].nvlink_ports = vec![PortDef {
        index: 0,
        path: "opaque/nvlink-left".into(),
        direction: PortDirection::Fabric,
    }];
    fabric.add_compute(ComputeDef {
        name: "compute-1".into(),
        path: "compute-1".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "compute-1.nic0".into(),
            direction: PortDirection::Up,
        }],
        num_nvlink_ports: 1,
        nvlink_ports: vec![PortDef {
            index: 0,
            path: "opaque/nvlink-right".into(),
            direction: PortDirection::Fabric,
        }],
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
        local_id: "compute-1".into(),
        path: "compute-1".into(),
        parent_path: None,
        kind: NodeKind::Compute,
        logical_plane_ordinal: None,
        sibling_order: 2,
        traversal_order: 2,
    });
    fabric
}

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("materialized-validation-test", source),
    )
}

#[test]
fn faithful_materialization_mints_validated_view() {
    let fabric = tiny_fabric();
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let trusted_view = validate_materialized_view(&trusted_fabric, unverified(view, "view"))
        .expect("faithful materialized view should validate");

    let links = trusted_view.receipt().links();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].obligation, "root.fabricdef");
    assert_eq!(
        links[1].obligation,
        "materialize.fabricdef_to_materialized_view"
    );
    assert_eq!(links[1].in_hash, links[0].out_hash);
    assert_eq!(trusted_view.get().devices.len(), 2);
}

#[test]
fn materialized_trust_preserves_unknown_height_and_rejects_fabricated_dimensions() {
    for source_height in [None, Some(3)] {
        let mut fabric = tiny_fabric();
        fabric.computes[0].height_u = source_height;
        let view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
        let trusted = validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(&fabric, "source height"),
        )
        .unwrap();
        validate_materialized_view(&trusted, unverified(view.clone(), "faithful height")).unwrap();
        for altered_height in [None, Some(0), Some(1), Some(3)] {
            if altered_height == source_height {
                continue;
            }
            let mut changed = view.clone();
            changed
                .devices
                .iter_mut()
                .find(|d| d.path == "compute-0")
                .unwrap()
                .height_u = altered_height;
            assert!(
                validate_materialized_view(&trusted, unverified(changed, "altered height"))
                    .is_err(),
                "source {source_height:?}, altered {altered_height:?} must not mint trust"
            );
        }
    }
}

#[test]
fn materialized_trust_rejects_added_removed_and_altered_device_positions() {
    let known = PositionDef {
        x: 1.0,
        y: 2.0,
        z: 3.0,
    };
    let altered = PositionDef {
        x: 1.0,
        y: 2.0,
        z: 4.0,
    };
    for source_position in [None, Some(known)] {
        let mut fabric = tiny_fabric();
        fabric.computes[0].position_3d = source_position;
        let view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
        let trusted = validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(&fabric, "source position"),
        )
        .unwrap();
        validate_materialized_view(&trusted, unverified(view.clone(), "faithful position"))
            .unwrap();
        for position in [None, Some(known), Some(altered)] {
            if serde_json::to_value(position).unwrap()
                == serde_json::to_value(source_position).unwrap()
            {
                continue;
            }
            let mut changed = view.clone();
            changed
                .devices
                .iter_mut()
                .find(|d| d.path == "compute-0")
                .unwrap()
                .position = position;
            assert!(
                validate_materialized_view(&trusted, unverified(changed, "altered position"))
                    .is_err(),
                "source {source_position:?}, altered {position:?} must not mint trust"
            );
        }
    }
}

#[test]
fn materialized_trust_rejects_added_removed_and_altered_rack_placements() {
    let placement = fabric_model::RackPlacement {
        rack_path: "rack/opaque".into(),
        start_u: 7,
        height_u: 2,
    };
    for known in [false, true] {
        let mut fabric = tiny_fabric_with_asymmetric_panel();
        if known {
            fabric
                .device_rack_placements
                .insert("panel/opaque".into(), placement.clone());
        }
        let view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
        let trusted = validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(&fabric, "rack placement source"),
        )
        .unwrap();
        validate_materialized_view(
            &trusted,
            unverified(view.clone(), "faithful rack placement"),
        )
        .unwrap();
        let mut candidates = vec![serde_json::json!({"panel/opaque": {
            "rack_path": "rack/opaque", "start_u": 8, "height_u": 2
        }})];
        if known {
            candidates.push(serde_json::json!({}));
        }
        for placement_map in candidates {
            let mut changed = serde_json::to_value(&view).unwrap();
            changed["device_rack_placements"] = placement_map;
            let changed = serde_json::from_value(changed).unwrap();
            assert!(validate_materialized_view(
                &trusted,
                unverified(changed, "altered rack placement")
            )
            .is_err());
        }
    }
}

#[test]
fn panel_projection_layout_does_not_count_unknown_device_envelopes() {
    let mut fabric = tiny_fabric_with_asymmetric_panel();
    fabric.computes[0].height_u = None;
    fabric.panels[0].position_3d = None;
    let view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    assert!(view
        .devices
        .iter()
        .find(|d| d.path == "compute-0")
        .unwrap()
        .position
        .is_none());
    let trusted = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(&fabric, "unknown envelope"),
    )
    .unwrap();
    validate_materialized_view(&trusted, unverified(view, "panel after unknown envelope")).unwrap();
}

#[test]
fn faithful_unique_source_device_and_transceiver_identities_mint() {
    let fabric = tiny_fabric_with_transceiver();
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "unique source identities"),
    )
    .expect("valid FabricDef root");
    validate_materialized_view(&trusted_fabric, unverified(view, "faithful unique view"))
        .expect("unique source device and transceiver identities should mint");
}

#[test]
fn duplicate_source_device_identity_cannot_be_normalized_into_one_mintable_row() {
    let mut fabric = FabricDef::new("duplicate-source-device");
    fabric.add_switch(zero_port_switch("device/duplicate"));
    fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
        local_id: "device/duplicate".into(),
        path: "device/duplicate".into(),
        parent_path: None,
        kind: NodeKind::Switch,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    });
    let view = materialize(&fabric, MaterializeDefaults::default())
        .expect("materialize the unique source row");
    fabric.add_switch(zero_port_switch("device/duplicate"));

    // RT-ARCH-033: the duplicate source identity is now rejected at the
    // root, before any materialized witness can be requested. The
    // materialized validator keeps its independent duplicate check.
    assert!(
        validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(fabric.clone(), "duplicate source device"),
        )
        .is_err(),
        "duplicate source identity must not receive root.fabricdef"
    );
    let unmet = validate_materialized(&fabric, &view);
    assert!(
        !unmet.is_empty(),
        "a duplicate source device identity must fail closed"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DuplicateSourceDevice { path }
                if path == "device/duplicate"
        )),
        "duplicate source device identity not reported: {unmet:?}"
    );
}

#[test]
fn cross_kind_duplicate_source_device_identity_cannot_be_normalized() {
    let mut fabric = FabricDef::new("cross-kind-duplicate-source-device");
    fabric.add_switch(zero_port_switch("device/cross-kind"));
    fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
        local_id: "device/cross-kind".into(),
        path: "device/cross-kind".into(),
        parent_path: None,
        kind: NodeKind::Switch,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    });
    let view = materialize(&fabric, MaterializeDefaults::default())
        .expect("materialize the unique source row");
    fabric.add_compute(zero_port_compute("device/cross-kind"));

    // RT-ARCH-033: the duplicate source identity is now rejected at the
    // root, before any materialized witness can be requested. The
    // materialized validator keeps its independent duplicate check.
    assert!(
        validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(fabric.clone(), "cross-kind source device"),
        )
        .is_err(),
        "duplicate source identity must not receive root.fabricdef"
    );
    let unmet = validate_materialized(&fabric, &view);
    assert!(
        !unmet.is_empty(),
        "a cross-kind duplicate source device identity must fail closed"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DuplicateSourceDevice { path }
                if path == "device/cross-kind"
        )),
        "cross-kind duplicate source device identity not reported: {unmet:?}"
    );
}

#[test]
fn duplicate_source_transceiver_identity_cannot_be_normalized_into_one_mintable_row() {
    let mut fabric = tiny_fabric_with_transceiver();
    let view = materialize(&fabric, MaterializeDefaults::default())
        .expect("materialize the unique source row");
    fabric.transceivers.push(fabric.transceivers[0].clone());

    // RT-ARCH-033: the duplicate source identity is now rejected at the
    // root, before any materialized witness can be requested. The
    // materialized validator keeps its independent duplicate check.
    assert!(
        validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(fabric.clone(), "duplicate source transceiver"),
        )
        .is_err(),
        "duplicate source identity must not receive root.fabricdef"
    );
    let unmet = validate_materialized(&fabric, &view);
    assert!(
        !unmet.is_empty(),
        "a duplicate source transceiver identity must fail closed"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DuplicateSourceTransceiver { id }
                if id == "leaf-0.xcvr0"
        )),
        "duplicate source transceiver identity not reported: {unmet:?}"
    );
}

#[test]
fn faithful_materialization_accepts_a_borrowed_fabric_witness() {
    let fabric = tiny_fabric();
    let original_fabric = std::ptr::from_ref(&fabric);
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(&fabric, "borrowed fabric"),
    )
    .expect("valid borrowed FabricDef root");

    let trusted_view = validate_materialized_view(&trusted_fabric, unverified(view, "view"))
        .expect("faithful materialized view should validate from a borrowed root");

    assert_eq!(std::ptr::from_ref(*trusted_fabric.get()), original_fabric);
    assert_eq!(trusted_view.receipt().links().len(), 2);
}

#[test]
fn missing_materialized_device_rejects_mint() {
    let fabric = tiny_fabric();
    let mut view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");
    view.devices.retain(|device| device.path != "compute-0");

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_materialized_view(&trusted_fabric, unverified(view, "bad-view")) {
        Ok(_) => panic!("missing materialized device must not mint a witness"),
        Err(err) => err,
    };

    let MaterializedValidationError::Unmet(unmet) = err else {
        panic!("expected unmet materialized obligation, got {err:?}");
    };
    assert!(
        unmet.iter().any(
            |item| matches!(item, MaterializedUnmet::MissingDevice { path } if path == "compute-0")
        ),
        "missing device obligation not reported: {unmet:?}"
    );
}

#[test]
fn deleted_cables_and_strands_cannot_mint_witness() {
    let fabric = tiny_fabric_with_materialized_cable();
    let mut view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize cabled fabric");
    assert_eq!(
        view.cables.len(),
        1,
        "fixture must contain one physical cable"
    );
    assert_eq!(
        view.strands.len(),
        2,
        "fixture must contain both physical strands"
    );
    view.cables.clear();
    view.strands.clear();

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(
        &trusted_fabric,
        unverified(view, "view with deleted physical traces"),
    )
    .expect_err("deleted cable and strand inventory must not mint a witness");

    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::MissingCable { mate_key } if mate_key == "CAB-TRUST-1"
        )),
        "missing source cable obligation not reported: {unmet:?}"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::MissingStrands {
                mate_key,
                expected: 2,
                actual: 0,
            } if mate_key == "CAB-TRUST-1"
        )),
        "missing source strand inventory obligation not reported: {unmet:?}"
    );
}

#[test]
fn faithful_cabled_materialization_mints_validated_view() {
    let fabric = tiny_fabric_with_materialized_cable();
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize cable");
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");

    validate_materialized_view(&trusted_fabric, unverified(view, "faithful cabled view"))
        .expect("complete exact cable and strand projection should mint");
}

#[test]
fn faithful_non_default_inferred_length_requires_the_exact_bound_policy() {
    let fabric = tiny_fabric_with_inferred_materialized_cable();
    let policy = MaterializeDefaults {
        length_method: LengthMethod::Manhattan,
        slack_pct: 0.1,
        ..MaterializeDefaults::default()
    };
    let view = materialize(&fabric, policy).expect("materialize with authored policy");
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "inferred-length fabric"),
    )
    .expect("valid FabricDef root");

    validate_materialized_view_with_policy(
        &trusted_fabric,
        unverified(view.clone(), "faithful non-default view"),
        policy,
    )
    .expect("the exact producing policy should validate and mint");

    let error = validate_materialized_view(
        &trusted_fabric,
        unverified(view, "non-default view under default policy"),
    )
    .expect_err("the default convenience path must not claim a non-default projection");
    assert!(
        matches!(error, MaterializedValidationError::Unmet(ref unmet) if unmet.iter().any(
            |item| matches!(
                item,
                MaterializedUnmet::CablePhysicalMismatch { .. }
                    | MaterializedUnmet::CableProjectionInvalid { .. }
                    | MaterializedUnmet::StrandPhysicalMismatch { .. }
            )
        )),
        "wrong producing policy was not rejected: {error:?}"
    );
}

#[test]
fn authoritative_materialized_witness_rejects_skip_strands_policy() {
    let fabric = tiny_fabric_with_materialized_cable();
    let policy = MaterializeDefaults {
        skip_strands: true,
        ..MaterializeDefaults::default()
    };
    let view = materialize(&fabric, policy).expect("materialize strand-elided projection");
    assert!(
        view.strands.is_empty(),
        "fixture must elide the strand projection"
    );
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "skip-strands fabric"),
    )
    .expect("valid FabricDef root");

    let error = validate_materialized_view_with_policy(
        &trusted_fabric,
        unverified(view, "strand-elided projection"),
        policy,
    )
    .expect_err("authoritative validation must reject a strand-elided projection policy");
    assert_eq!(
        error,
        MaterializedValidationError::UnsupportedAuthoritativeProjection {
            fields: vec!["skip_strands"]
        }
    );
}

#[test]
fn authoritative_materialized_witness_rejects_skip_bom_policy() {
    let fabric = tiny_fabric_with_materialized_cable();
    let policy = MaterializeDefaults {
        skip_bom: true,
        ..MaterializeDefaults::default()
    };
    let view = materialize(&fabric, policy).expect("materialize BOM-elided projection");
    assert!(view.bom.is_empty(), "fixture must elide the BOM projection");
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "skip-BOM fabric"),
    )
    .expect("valid FabricDef root");

    let error = validate_materialized_view_with_policy(
        &trusted_fabric,
        unverified(view, "BOM-elided projection"),
        policy,
    )
    .expect_err("authoritative validation must reject a BOM-elided projection policy");
    assert_eq!(
        error,
        MaterializedValidationError::UnsupportedAuthoritativeProjection {
            fields: vec!["skip_bom"]
        }
    );
}

#[test]
fn authoritative_materialized_witness_rejects_skip_connectors_policy() {
    let fabric = tiny_fabric_with_materialized_cable();
    let policy = MaterializeDefaults {
        skip_connectors: true,
        ..MaterializeDefaults::default()
    };
    let view = materialize(&fabric, policy).expect("materialize connector-elided projection");
    assert!(
        view.connectors.is_empty() && view.cables.is_empty() && view.strands.is_empty(),
        "fixture must elide the connector-backed projection"
    );
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "skip-connectors fabric"),
    )
    .expect("valid FabricDef root");

    let error = validate_materialized_view_with_policy(
        &trusted_fabric,
        unverified(view, "connector-elided projection"),
        policy,
    )
    .expect_err("authoritative validation must reject a connector-elided projection policy");
    assert_eq!(
        error,
        MaterializedValidationError::UnsupportedAuthoritativeProjection {
            fields: vec!["skip_connectors"]
        }
    );
}

#[test]
fn materialized_receipt_hash_binds_policy_even_when_view_bytes_match() {
    use sha2::{Digest, Sha256};
    let fabric = tiny_fabric_with_materialized_cable();
    let default_policy = MaterializeDefaults::default();
    let slack_policy = MaterializeDefaults {
        slack_pct: 0.25,
        ..MaterializeDefaults::default()
    };
    let manhattan_policy = MaterializeDefaults {
        length_method: LengthMethod::Manhattan,
        ..MaterializeDefaults::default()
    };
    let default_view = materialize(&fabric, default_policy).expect("default materialization");
    let independent_hash = |domain: &[u8]| {
        let mut bytes = Vec::new();
        let append = |bytes: &mut Vec<u8>, value: &[u8]| {
            bytes.extend_from_slice(&(value.len() as u64).to_be_bytes());
            bytes.extend_from_slice(value);
        };
        append(&mut bytes, domain);
        append(
            &mut bytes,
            materialized_view_digest(&default_view).unwrap().as_bytes(),
        );
        bytes.push(match default_policy.length_method {
            LengthMethod::Euclidean => 0,
            LengthMethod::Manhattan => 1,
        });
        bytes.extend_from_slice(&default_policy.slack_pct.to_bits().to_be_bytes());
        append(&mut bytes, default_policy.units.as_bytes());
        bytes.extend_from_slice(&[
            u8::from(default_policy.skip_strands),
            u8::from(default_policy.skip_bom),
            u8::from(default_policy.skip_connectors),
        ]);
        format!("sha256:{:x}", Sha256::digest(bytes))
    };
    // RT-ARCH-766 (766-17): the binding commits views whose transceivers carry exact
    // `capacity_bps`; a commitment under any other domain never matches.
    let expected = independent_hash(b"computwin.materialized-view-policy-binding.v1");
    let other_domains = [
        b"racktwin.materialized-view-policy-binding.v1".as_slice(),
        b"computwin.materialized-view-policy-binding.v2".as_slice(),
        b"computwin.materialized-view-policy-binding.v0".as_slice(),
    ]
    .map(independent_hash);
    let slack_view = materialize(&fabric, slack_policy).expect("slack materialization");
    let manhattan_view = materialize(&fabric, manhattan_policy).expect("Manhattan materialization");
    assert_eq!(
        materialized_view_digest(&default_view).expect("default view digest"),
        materialized_view_digest(&slack_view).expect("slack view digest"),
        "an explicit cable length should make slack extensionally irrelevant"
    );
    assert_eq!(
        materialized_view_digest(&default_view).expect("default view digest"),
        materialized_view_digest(&manhattan_view).expect("Manhattan view digest"),
        "an explicit cable length should make these policies extensionally identical"
    );
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "explicit-length fabric"),
    )
    .expect("valid FabricDef root");

    let default_witness = validate_materialized_view_with_policy(
        &trusted_fabric,
        unverified(default_view, "default-policy view"),
        default_policy,
    )
    .expect("default policy witness");
    assert_eq!(default_witness.receipt().last_out_hash().as_str(), expected);
    for other in &other_domains {
        assert_ne!(default_witness.receipt().last_out_hash().as_str(), other);
    }
    let slack_witness = validate_materialized_view_with_policy(
        &trusted_fabric,
        unverified(slack_view, "slack-policy view"),
        slack_policy,
    )
    .expect("slack policy witness");
    let manhattan_witness = validate_materialized_view_with_policy(
        &trusted_fabric,
        unverified(manhattan_view, "Manhattan-policy view"),
        manhattan_policy,
    )
    .expect("Manhattan policy witness");

    assert_ne!(
        default_witness.receipt().last_out_hash(),
        slack_witness.receipt().last_out_hash(),
        "receipt output identity must commit to slack_pct"
    );
    assert_ne!(
        default_witness.receipt().last_out_hash(),
        manhattan_witness.receipt().last_out_hash(),
        "receipt output identity must commit to length_method"
    );
    assert_ne!(
        slack_witness.receipt().last_out_hash(),
        manhattan_witness.receipt().last_out_hash(),
        "distinct producing policies must retain distinct receipt identities"
    );
}

#[test]
fn equal_counts_with_interleaved_cable_blocks_cannot_mint() {
    let fabric = two_cable_fabric_with_opposed_mate_and_public_order();
    let mut view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize cables");
    assert_eq!(view.cables.len(), 2, "fixture must contain two cables");
    let first_id = view.cables[0].id.clone();
    let second_id = view.cables[1].id.clone();
    let first = view
        .strands
        .iter()
        .filter(|strand| strand.cable_id == first_id)
        .cloned()
        .collect::<Vec<_>>();
    let second = view
        .strands
        .iter()
        .filter(|strand| strand.cable_id == second_id)
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!((first.len(), second.len()), (2, 2));
    view.strands = vec![
        first[0].clone(),
        second[0].clone(),
        first[1].clone(),
        second[1].clone(),
    ];

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(
        &trusted_fabric,
        unverified(view, "equal-count interleaved strands"),
    )
    .expect_err("equal cable-local counts must not hide non-contiguous strand blocks");
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet
            .iter()
            .any(|item| matches!(item, MaterializedUnmet::StrandOrderMismatch { .. })),
        "interleaved exact rows did not fail the block contract: {unmet:?}"
    );
}

#[test]
fn equal_count_duplicate_strand_cannot_replace_a_missing_ordinal() {
    let fabric = tiny_fabric_with_materialized_cable();
    let mut view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize cable");
    assert_eq!(view.strands.len(), 2, "fixture must contain two strands");
    view.strands[1] = view.strands[0].clone();

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(
        &trusted_fabric,
        unverified(view, "same-count duplicate strand"),
    )
    .expect_err("a duplicate ordinal must not satisfy the missing exact strand row");
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet
            .iter()
            .any(|item| matches!(item, MaterializedUnmet::StrandPhysicalMismatch { .. })),
        "same-count duplicate did not fail exact strand comparison: {unmet:?}"
    );
}

#[test]
fn signed_strand_ordinals_cannot_mint_a_witness() {
    let fabric = tiny_fabric_with_materialized_cable();
    let mut view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize cable");
    for strand in &mut view.strands {
        strand.id = format!("{}:+{}", strand.cable_id, strand.index);
    }

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error =
        validate_materialized_view(&trusted_fabric, unverified(view, "signed strand ordinals"))
            .expect_err("a non-canonical strand identity must not mint a witness");
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet
            .iter()
            .any(|item| matches!(item, MaterializedUnmet::StrandPhysicalMismatch { .. })),
        "signed strand ordinals did not fail exact identity comparison: {unmet:?}"
    );
}

#[test]
fn only_diagnostic_validation_may_accept_complete_strand_elision() {
    let fabric = tiny_fabric_with_materialized_cable();
    let complete = materialize(&fabric, MaterializeDefaults::default()).expect("materialize cable");

    let mut partial = complete.clone();
    partial.strands.pop();
    let partial_unmet = validate_materialized_diagnostic_projection(&fabric, &partial);
    assert!(
        partial_unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::MissingStrands {
                mate_key,
                expected: 2,
                actual: 1,
            } if mate_key == "CAB-TRUST-1"
        )),
        "a partially elided diagnostic projection must remain strict: {partial_unmet:?}"
    );

    let mut elided = complete;
    elided.strands.clear();
    let diagnostic_unmet = validate_materialized_diagnostic_projection(&fabric, &elided);
    assert!(
        diagnostic_unmet.is_empty(),
        "the explicit non-authoritative diagnostic path may elide all strands: {diagnostic_unmet:?}"
    );

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(
        &trusted_fabric,
        unverified(elided, "authoritative strand-elided view"),
    )
    .expect_err("the authoritative witness path must reject complete strand elision");
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::MissingStrands {
                mate_key,
                expected: 2,
                actual: 0,
            } if mate_key == "CAB-TRUST-1"
        )),
        "authoritative strand-elision rejection was not reported: {unmet:?}"
    );
}

#[test]
fn strand_validation_retains_no_per_strand_index_or_contract_recomputation() {
    let source = include_str!("../src/materialized.rs");
    assert!(
        !source.contains("MaterializedStrandKey"),
        "materialized validation must not retain a String-backed key per strand"
    );
    assert!(
        !source.contains("strand_positions"),
        "materialized validation must not retain a second per-strand position index"
    );

    let contract_builder_start = source
        .find("fn fabric_materialized_contract_with_strands")
        .expect("materialized contract builder implementation");
    let contract_builder_end = source[contract_builder_start..]
        .find("pub fn materialized_view_contract")
        .map(|offset| contract_builder_start + offset)
        .expect("end of materialized contract builder implementation");
    let contract_builder = &source[contract_builder_start..contract_builder_end];
    // RT-ARCH-034: the builder assigns public cable names exactly once and
    // hands them to the validator, which must not assign them again.
    assert_eq!(
        contract_builder.matches("source_public_cable_ids(").count(),
        1,
        "the source contract must assign public cable names exactly once"
    );
    assert!(
        !contract_builder.contains("expected_cable_contract("),
        "strand cardinality must not build and discard full cable contracts"
    );

    let strand_block_start = source
        .find("fn validate_exact_strand_block")
        .expect("exact strand block validator implementation");
    let strand_block_end = source[strand_block_start..]
        .find("fn source_panel_ports")
        .map(|offset| strand_block_start + offset)
        .expect("end of exact strand block validator implementation");
    let strand_block = &source[strand_block_start..strand_block_end];
    assert!(
        !strand_block.contains("format!("),
        "faithful strand identity comparison must not allocate a formatted String"
    );
    assert!(
        !strand_block.contains("connector_id.to_string()"),
        "faithful strand endpoint comparison must use typed connector identities"
    );

    let validator_start = source
        .find("fn validate_materialized_with_strand_policy")
        .expect("materialized validator implementation");
    let validator_end = source[validator_start..]
        .find("pub(crate) fn materialized_view_hash")
        .map(|offset| validator_start + offset)
        .expect("end of materialized validator implementation");
    let validator = &source[validator_start..validator_end];
    assert!(
        !validator.contains("source_public_cable_ids("),
        "the validator must reuse the source contract's public cable names"
    );
    assert!(
        validator.contains("let mut strand_cursor = view.strands.iter().peekable();"),
        "exact strand rows must be checked through one deterministic streaming cursor"
    );
    assert_eq!(
        validator.matches("expected_cable_contract(").count(),
        1,
        "the expected cable contract must be computed once per cable, not once per strand"
    );
    assert!(
        validator.contains("collect::<FxHashSet<&ConnectorId>>()"),
        "per-strand connector membership must use one borrowed typed hash index"
    );
    assert!(
        validator.contains(
            "for connector_id in [&strand.end_a.connector_id, &strand.end_b.connector_id]"
        ),
        "per-strand endpoint membership must not stringify connector identities"
    );
}

#[test]
fn source_identity_duplicate_indexes_are_built_only_after_cardinality_collapse() {
    let source = include_str!("../src/materialized.rs");
    let validator_start = source
        .find("fn validate_materialized_with_strand_policy")
        .expect("materialized validator implementation");
    let validator_end = source[validator_start..]
        .find("pub(crate) fn materialized_view_hash")
        .map(|offset| validator_start + offset)
        .expect("end of materialized validator implementation");
    let validator = &source[validator_start..validator_end];

    let device_guard = validator
        .find("if source_device_count(fabric) != expected.devices().len()")
        .expect("source device cardinality guard");
    let device_contract_loop = validator[device_guard..]
        .find("for path in expected.devices().intersection(observed.devices())")
        .map(|offset| device_guard + offset)
        .expect("device contract comparison after duplicate guard");
    let device_slow_path = &validator[device_guard..device_contract_loop];
    assert!(
        device_slow_path.contains("for path in source_device_paths(fabric)")
            && device_slow_path.contains("FxHashSet::<&str>::default()"),
        "source device duplicate indexing must remain inside the cardinality-mismatch slow path"
    );

    let transceiver_guard = validator
        .find("if fabric.transceivers.len() != expected.transceivers().len()")
        .expect("source transceiver cardinality guard");
    let cable_comparison = validator[transceiver_guard..]
        .find("expected.cables()")
        .map(|offset| transceiver_guard + offset)
        .expect("cable comparison after transceiver duplicate guard");
    let transceiver_slow_path = &validator[transceiver_guard..cable_comparison];
    assert!(
        transceiver_slow_path.contains("for transceiver in &fabric.transceivers")
            && transceiver_slow_path.contains("FxHashSet::<&str>::default()"),
        "source transceiver duplicate indexing must remain inside the cardinality-mismatch slow path"
    );
}

#[test]
fn stable_connector_identity_cannot_hide_changed_physical_facts() {
    let fabric = tiny_fabric_with_materialized_cable();
    let mut view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize cable");
    let changed_id = view.connectors[0].id.to_string();
    view.connectors[0].connector_type = "Simplex".into();

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted_fabric, unverified(view, "mutated connector"))
        .expect_err("stable connector identity must not hide changed physical fields");
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::ConnectorPhysicalMismatch { id, .. } if id == &changed_id
        )),
        "connector physical mismatch not reported: {unmet:?}"
    );
}

#[test]
fn duplicate_source_connector_cannot_be_normalized_into_one_mintable_row() {
    let mut fabric = FabricDef::new("duplicate-source-connector");
    let connector = ConnectorDef {
        authored_cable_id: None,
        id: connector_id::ConnectorId::parse("opaque-source-duplicate"),
        connector_type: "LcDuplex".into(),
        bind_port: None,
        parent: None,
        parent_index: None,
        position: None,
        mate_key: None,
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: None,
        part: None,
        medium: None,
    };
    fabric.add_connector(connector.clone());
    fabric.add_connector(connector);
    let mut view = materialize(&fabric, MaterializeDefaults::default())
        .expect("materialize duplicate source rows");
    assert_eq!(view.connectors.len(), 2, "fixture must preserve both rows");
    view.connectors.pop();

    // RT-ARCH-033: the duplicate source identity is now rejected at the
    // root, before any materialized witness can be requested. The
    // materialized validator keeps its independent duplicate check.
    assert!(
        validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(fabric.clone(), "duplicate source fabric"),
        )
        .is_err(),
        "duplicate source identity must not receive root.fabricdef"
    );
    let unmet = validate_materialized(&fabric, &view);
    assert!(
        !unmet.is_empty(),
        "a duplicate source identity must fail closed instead of collapsing multiplicity"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DuplicateSourceConnector { id }
                if id == "opaque-source-duplicate"
        )),
        "duplicate source connector identity not reported: {unmet:?}"
    );
}

#[test]
fn cross_variant_source_connectors_with_one_display_identity_fail_closed() {
    let mut fabric = FabricDef::new("cross-variant-source-connector");
    let direct_value = 0x0123_4567_89ab_cdef_fedc_ba98_7654_3210u128;
    let display_identity = format!("c-{direct_value:032x}");
    let connector = |id| ConnectorDef {
        authored_cable_id: None,
        id,
        connector_type: "LcDuplex".into(),
        bind_port: None,
        parent: None,
        parent_index: None,
        position: None,
        mate_key: None,
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: None,
        part: None,
        medium: None,
    };
    fabric.add_connector(connector(connector_id::ConnectorId::Direct(direct_value)));
    fabric.add_connector(connector(connector_id::ConnectorId::Opaque(
        display_identity.clone().into(),
    )));
    assert_ne!(
        fabric.connectors[0].id, fabric.connectors[1].id,
        "fixture variants must be typed-distinct"
    );
    assert_eq!(
        fabric.connectors[0].id.to_string(),
        fabric.connectors[1].id.to_string(),
        "fixture variants must collide at the materialized identity boundary"
    );

    let mut view = materialize(&fabric, MaterializeDefaults::default())
        .expect("materialize cross-variant source rows");
    view.connectors.remove(0);
    // RT-ARCH-033: the duplicate source identity is now rejected at the
    // root, before any materialized witness can be requested. The
    // materialized validator keeps its independent duplicate check.
    assert!(
        validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(fabric.clone(), "cross-variant source fabric"),
        )
        .is_err(),
        "duplicate source identity must not receive root.fabricdef"
    );
    let unmet = validate_materialized(&fabric, &view);
    assert!(
        !unmet.is_empty(),
        "typed variants must not hide a duplicate materialized connector identity"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DuplicateSourceConnector { id } if id == &display_identity
        )),
        "cross-variant displayed duplicate was not reported: {unmet:?}"
    );
}

#[test]
fn duplicate_source_panel_cannot_be_normalized_into_one_mintable_row() {
    let mut fabric = tiny_fabric_with_asymmetric_panel();
    fabric.panels.push(fabric.panels[0].clone());
    let mut view = materialize(&fabric, MaterializeDefaults::default())
        .expect("materialize duplicate source panel rows");
    assert_eq!(
        view.panels.len(),
        2,
        "fixture must preserve both panel rows"
    );
    view.panels.pop();

    // RT-ARCH-033: the duplicate source identity is now rejected at the
    // root, before any materialized witness can be requested. The
    // materialized validator keeps its independent duplicate check.
    assert!(
        validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(fabric.clone(), "duplicate source fabric"),
        )
        .is_err(),
        "duplicate source identity must not receive root.fabricdef"
    );
    let unmet = validate_materialized(&fabric, &view);
    assert!(
        !unmet.is_empty(),
        "a duplicate source panel identity must fail closed instead of collapsing multiplicity"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DuplicateSourcePanel { id } if id == "panel/opaque"
        )),
        "duplicate source panel identity not reported: {unmet:?}"
    );
}

#[test]
fn stable_cable_identity_cannot_hide_changed_physical_facts() {
    let fabric = tiny_fabric_with_materialized_cable();
    let mut view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize cable");
    view.cables[0].bundle = Some("forged-bundle".into());

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted_fabric, unverified(view, "mutated cable"))
        .expect_err("stable cable identity must not hide changed physical fields");
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::CablePhysicalMismatch { mate_key, .. }
                if mate_key == "CAB-TRUST-1"
        )),
        "cable physical mismatch not reported: {unmet:?}"
    );
}

#[test]
fn coherently_renamed_cable_and_strands_cannot_mint_witness() {
    let fabric = tiny_fabric_with_materialized_cable();
    let mut view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize cable");
    let forged_id = "CAB.forged-locale.9999";
    view.cables[0].id = forged_id.into();
    for strand in &mut view.strands {
        strand.cable_id = forged_id.into();
        strand.id = format!("{forged_id}:{}", strand.index);
    }

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(
        &trusted_fabric,
        unverified(view, "coherently renamed physical inventory"),
    )
    .expect_err("coherently renamed physical inventory must not mint");

    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::CablePhysicalMismatch {
                mate_key,
                expected,
                actual,
            } if mate_key == "CAB-TRUST-1"
                && expected.public_id != actual.public_id
                && actual.public_id == forged_id
        )),
        "source-derived public cable identity mismatch not reported: {unmet:?}"
    );
}

#[test]
fn stable_strand_identity_cannot_hide_changed_physical_facts() {
    let fabric = tiny_fabric_with_materialized_cable();
    let mut view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize cable");
    let changed_id = view.strands[0].id.clone();
    view.strands[0].end_b.position += 1;

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted_fabric, unverified(view, "mutated strand"))
        .expect_err("stable strand identity must not hide changed physical fields");
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::StrandPhysicalMismatch { strand_id, .. }
                if strand_id == &changed_id
        )),
        "strand physical mismatch not reported: {unmet:?}"
    );
}

#[test]
fn deleted_materialized_panel_cannot_mint_witness() {
    let fabric = tiny_fabric_with_asymmetric_panel();
    let mut view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize panel fabric");
    assert_eq!(view.panels.len(), 1, "fixture must contain one panel");
    view.panels.clear();

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(
        &trusted_fabric,
        unverified(view, "view with deleted panel projection"),
    )
    .expect_err("deleted panel projection must not mint a witness");

    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::MissingPanel { id } if id == "panel/opaque"
        )),
        "missing panel obligation not reported: {unmet:?}"
    );
}

#[test]
fn panel_bijection_rejects_phantom_and_duplicate_identities() {
    let fabric = tiny_fabric_with_asymmetric_panel();
    let view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize panel fabric");
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(&fabric, "fabric"),
    )
    .expect("valid borrowed FabricDef root");

    let mut phantom = view.clone();
    let mut extra = phantom.panels[0].clone();
    extra.id = "panel/phantom".into();
    phantom.panels.push(extra);
    let error = validate_materialized_view(&trusted_fabric, unverified(phantom, "phantom panel"))
        .expect_err("phantom panel must not mint");
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::PhantomPanel { id } if id == "panel/phantom"
        )),
        "phantom panel obligation not reported: {unmet:?}"
    );

    let mut duplicate = view;
    duplicate.panels.push(duplicate.panels[0].clone());
    let error =
        validate_materialized_view(&trusted_fabric, unverified(duplicate, "duplicate panel"))
            .expect_err("duplicate panel must not mint");
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DuplicatePanel { id } if id == "panel/opaque"
        )),
        "duplicate panel obligation not reported: {unmet:?}"
    );
}

#[test]
fn stable_panel_identity_cannot_hide_changed_physical_facts() {
    let fabric = tiny_fabric_with_asymmetric_panel();
    let view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize panel fabric");
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(&fabric, "fabric"),
    )
    .expect("valid borrowed FabricDef root");

    let mut cases = Vec::new();
    let mut changed = view.clone();
    changed.panels[0].rack_id = "rack/forged".into();
    cases.push(("rack owner", changed));
    let mut changed = view.clone();
    changed.panels[0].front_connector = Some("Mpo12".into());
    cases.push(("front connector", changed));
    let mut changed = view.clone();
    changed.panels[0].back_connector = Some("Mpo8".into());
    cases.push(("back connector", changed));
    let mut changed = view.clone();
    changed.panels[0].back_positions = Some(3);
    cases.push(("back position count", changed));
    let mut changed = view.clone();
    changed.panels[0].wiring = Some(WiringPattern::Named(
        fabric_model::schema::WiringPatternName::StraightThrough,
    ));
    cases.push(("wiring", changed));
    let mut changed = view.clone();
    changed.panels[0].height_u = changed.panels[0].height_u.map(|height| height + 1);
    cases.push(("height", changed));
    let mut changed = view.clone();
    changed.panels[0]
        .position_3d
        .as_mut()
        .expect("explicit panel position")
        .x += 1.0;
    cases.push(("position", changed));
    let mut changed = view;
    changed.panels[0].ports_back.pop();
    cases.push(("populated back faces", changed));

    for (field, changed) in cases {
        let error = match validate_materialized_view(&trusted_fabric, unverified(changed, field)) {
            Ok(_) => panic!("changed panel {field} must not mint"),
            Err(error) => error,
        };
        let MaterializedValidationError::Unmet(unmet) = error else {
            panic!("expected unmet materialized obligation for {field}, got {error:?}");
        };
        assert!(
            unmet.iter().any(|item| matches!(
                item,
                MaterializedUnmet::PanelPhysicalMismatch { id, .. } if id == "panel/opaque"
            )),
            "panel {field} mismatch not reported: {unmet:?}"
        );
    }
}

#[test]
fn authored_panel_terminal_paths_and_indexing_are_source_bound() {
    use fabric_model::materialized::PanelPortIndexing;
    let mut fabric = tiny_fabric_with_asymmetric_panel();
    fabric
        .connectors
        .retain(|c| !matches!(c.id, connector_id::ConnectorId::PanelFace(_)));
    let panel = &mut fabric.panels[0];
    panel.positions = 2;
    panel.back_positions = None;
    panel.front_connector = None;
    panel.back_connector = None;
    panel.wiring = Some(WiringPattern::Named(
        fabric_model::schema::WiringPatternName::Reverse,
    ));
    panel.position_3d = None;
    panel.front_ports = Some(vec!["authored/front-a".into(), "authored/front-b".into()]);
    panel.back_ports = Some(vec!["authored/back-a".into(), "authored/back-b".into()]);
    let view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    assert_eq!(view.panels[0].port_indexing, PanelPortIndexing::Ordered);
    assert!(view.panels[0].position_3d.is_none());
    let trusted = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(&fabric, "panel source"),
    )
    .unwrap();
    validate_materialized_view(&trusted, unverified(view.clone(), "exact ordered panel")).unwrap();
    for mutation in 0..3 {
        let mut changed = view.clone();
        match mutation {
            0 => changed.panels[0].port_indexing = PanelPortIndexing::PanelFaceIds,
            1 => changed.panels[0].ports_front.swap(0, 1),
            _ => changed.panels[0].ports_back[0] = "forged/back".into(),
        }
        assert!(
            validate_materialized_view(&trusted, unverified(changed, "mutated panel")).is_err()
        );
    }
}

#[test]
fn reassigned_materialized_interface_port_rejects_mint() {
    let fabric = tiny_fabric();
    let mut view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");
    let leaf = view
        .devices
        .iter()
        .position(|device| device.path == "leaf-0")
        .expect("leaf device");
    let compute = view
        .devices
        .iter()
        .position(|device| device.path == "compute-0")
        .expect("compute device");
    let leaf_ports = std::mem::take(&mut view.devices[leaf].ports);
    let compute_ports = std::mem::replace(&mut view.devices[compute].ports, leaf_ports);
    view.devices[leaf].ports = compute_ports;

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted_fabric, unverified(view, "bad-view"))
        .expect_err("reassigned exact interface ownership must not mint a witness");

    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DevicePortsMismatch { path, .. } if path == "leaf-0"
        )),
        "interface ownership mismatch not reported: {unmet:?}"
    );
}

#[test]
fn reassigned_materialized_nvlink_port_rejects_mint() {
    let fabric = tiny_fabric_with_nvlink_pair();
    let mut view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");
    let left = view
        .devices
        .iter()
        .position(|device| device.path == "compute-0")
        .expect("left compute");
    let right = view
        .devices
        .iter()
        .position(|device| device.path == "compute-1")
        .expect("right compute");
    let left_ports = std::mem::take(&mut view.devices[left].nvlink_ports);
    let right_ports = std::mem::replace(&mut view.devices[right].nvlink_ports, left_ports);
    view.devices[left].nvlink_ports = right_ports;

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted_fabric, unverified(view, "bad-view"))
        .expect_err("reassigned exact NVLink ownership must not mint a witness");

    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DevicePortsMismatch { path, .. } if path == "compute-0"
        )),
        "NVLink ownership mismatch not reported: {unmet:?}"
    );
}

#[test]
fn materialized_receipt_hash_binds_exact_port_ownership() {
    let first_fabric = tiny_fabric();
    let mut second_fabric = tiny_fabric();
    second_fabric.computes[0].ports[0].path = "opaque/renamed-interface".into();
    second_fabric.connections[0].src_path = "opaque/renamed-interface".into();

    let first_view =
        materialize(&first_fabric, MaterializeDefaults::default()).expect("first materialize");
    let second_view =
        materialize(&second_fabric, MaterializeDefaults::default()).expect("second materialize");
    let first_root = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(first_fabric, "first fabric"),
    )
    .expect("valid first FabricDef root");
    let second_root = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(second_fabric, "second fabric"),
    )
    .expect("valid second FabricDef root");
    let first = validate_materialized_view(&first_root, unverified(first_view, "first view"))
        .expect("first witness");
    let second = validate_materialized_view(&second_root, unverified(second_view, "second view"))
        .expect("second witness");

    assert_ne!(
        first.receipt().last_out_hash(),
        second.receipt().last_out_hash(),
        "materialized receipt must bind exact PortDef identities and ownership"
    );
}

#[test]
fn materialized_digest_binds_exact_bom_rows() {
    let mut fabric = tiny_fabric();
    fabric.computes[0].part = Some(PartSpec {
        manufacturer: "RackTwin".into(),
        part_number: "DIGESTED-BOM-ROW".into(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".into(),
        qty: 1,
        tags: Vec::new(),
        unit_price: Some(100.0),
        currency: Some("USD".into()),
    });
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");
    let mut changed = view.clone();
    let bom_row = changed
        .bom
        .iter_mut()
        .find(|item| item.part.part_number == "DIGESTED-BOM-ROW")
        .expect("fixture BOM row");
    bom_row.part.qty += 1;

    assert_ne!(
        materialized_view_digest(&view).expect("original materialized digest"),
        materialized_view_digest(&changed).expect("changed materialized digest"),
        "the receipt digest must bind exact BOM content, not only inventory counts"
    );
}

#[test]
fn changed_materialized_transceiver_capacity_rejects_mint() {
    let fabric = tiny_fabric_with_transceiver();
    let mut view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");
    // RT-ARCH-766: capacity is exact bit/s, so a half-gigabit drift that a
    // whole-Gbps field could not even represent is still caught.
    view.transceivers[0].capacity_bps = 400_500_000_000;

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = validate_materialized_view(&trusted_fabric, unverified(view, "bad-view"))
        .expect_err("capacity provenance mismatch must not mint a witness");

    let MaterializedValidationError::Unmet(unmet) = err else {
        panic!("expected unmet materialized obligation, got {err:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::TransceiverCapacityMismatch {
                id,
                expected_bps: 400_000_000_000,
                actual_bps: 400_500_000_000,
            } if id == "leaf-0.xcvr0"
        )),
        "capacity traceability obligation not reported: {unmet:?}"
    );
}

#[test]
fn invalid_materialized_transceiver_shape_rejects_mint() {
    let fabric = tiny_fabric_with_transceiver();
    let mut view =
        materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");
    view.transceivers[0].connector_types.clear();

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = validate_materialized_view(&trusted_fabric, unverified(view, "bad-view"))
        .expect_err("incomplete connector pair metadata must not mint a witness");

    let MaterializedValidationError::Unmet(unmet) = err else {
        panic!("expected unmet materialized obligation, got {err:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::TransceiverPhysicalModelInvalid { id, .. }
                if id == "leaf-0.xcvr0"
        )),
        "invalid physical model obligation not reported: {unmet:?}"
    );
}

#[test]
fn zero_quantity_bom_entry_rejects_mint_instead_of_becoming_one() {
    let mut fabric = tiny_fabric();
    fabric.computes[0].part = Some(PartSpec {
        manufacturer: "RackTwin".into(),
        part_number: "ZERO-QTY".into(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".into(),
        qty: 0,
        tags: Vec::new(),
        unit_price: None,
        currency: None,
    });
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted_fabric, unverified(view, "bad-view"))
        .expect_err("zero BOM quantity must not mint a validated egress witness");

    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("expected unmet materialized obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::BomHasZeroQuantity { part_number }
                if part_number == "ZERO-QTY"
        )),
        "zero quantity obligation not reported: {unmet:?}"
    );
}

#[test]
fn non_finite_optional_materialized_value_cannot_mint_a_witness() {
    let mut fabric = tiny_fabric();
    fabric.computes[0].part = Some(PartSpec {
        manufacturer: "RackTwin".into(),
        part_number: "FINITE-DIGEST".into(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".into(),
        qty: 1,
        tags: Vec::new(),
        unit_price: None,
        currency: None,
    });
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize fabric");
    let bom_index = view
        .bom
        .iter()
        .position(|item| item.part.part_number == "FINITE-DIGEST" && item.part.unit_price.is_none())
        .expect("fixture must retain an absent optional unit price");
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    validate_materialized_view(
        &trusted_fabric,
        unverified(view.clone(), "finite materialized view"),
    )
    .expect("finite materialized view remains digestible");

    for non_finite in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut changed = view.clone();
        changed.bom[bom_index].part.unit_price = Some(non_finite);

        let error = validate_materialized_view(
            &trusted_fabric,
            unverified(changed, "non-finite materialized view"),
        )
        .expect_err("non-finite materialized values must not mint a successor witness");
        assert!(
            matches!(
                error,
                MaterializedValidationError::Canonicalize(ref reason)
                    if reason.contains("non-finite f64")
            ),
            "unexpected non-finite materialized error: {error}"
        );
    }
}

#[test]
fn authored_cable_identity_is_source_bound_and_cannot_be_coherently_renamed() {
    let mut fabric = tiny_fabric_with_materialized_cable();
    for connector in &mut fabric.connectors {
        connector.authored_cable_id = Some("rack/opaque/cable".into());
    }
    let mut view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    assert_eq!(view.cables[0].id, "rack/opaque/cable");
    let source = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(&fabric, "authored cable source"),
    )
    .unwrap();
    validate_materialized_view(&source, unverified(view.clone(), "exact authored identity"))
        .expect("matching typed source identity must be admitted");
    view.cables[0].id = "forged/identity".into();
    for strand in &mut view.strands {
        strand.cable_id = "forged/identity".into();
        strand.id = format!("forged/identity:{}", strand.index);
    }
    assert!(
        validate_materialized_view(&source, unverified(view, "renamed authored identity")).is_err()
    );
}

#[test]
fn authored_cable_identity_requires_exact_agreement_between_source_ends() {
    let mut fabric = tiny_fabric_with_materialized_cable();
    for connector in &mut fabric.connectors {
        connector.authored_cable_id = Some("rack/opaque/cable".into());
    }
    let view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    for mismatch in [None, Some("other/identity".into()), Some(String::new())] {
        fabric.connectors[1].authored_cable_id = mismatch;
        match validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_validation::checked_connector_catalog(),
            unverified(&fabric, "asymmetric source identity"),
        ) {
            Err(_) => {}
            Ok(source) => assert!(validate_materialized_view(
                &source,
                unverified(view.clone(), "asymmetric source identity")
            )
            .is_err()),
        }
    }
}

#[test]
fn authored_cable_identity_keeps_generated_sequence_order_and_rejects_mixed_collision() {
    let mut fabric = tiny_fabric_with_materialized_cable();
    fabric.switches[0].num_ports = 2;
    fabric.switches[0].ports.push(PortDef {
        index: 1,
        path: "leaf-0.p1".into(),
        direction: PortDirection::Down,
    });
    fabric.computes[0].num_nics = 2;
    fabric.computes[0].ports.push(PortDef {
        index: 1,
        path: "compute-0.nic1".into(),
        direction: PortDirection::Up,
    });
    let mut connection = fabric.connections[0].clone();
    connection.src_path = "compute-0.nic1".into();
    connection.dst_path = "leaf-0.p1".into();
    connection.cable_name = Some("CAB-TRUST-2".into());
    fabric.connections.push(connection);
    for (port, peer) in [
        ("compute-0.nic1", "leaf-0.p1"),
        ("leaf-0.p1", "compute-0.nic1"),
    ] {
        let mut connector = fabric.connectors[0].clone();
        connector.id = connector_id::direct(port, peer);
        connector.bind_port = Some(port.into());
        connector.mate_key = Some("CAB-TRUST-2".into());
        fabric.connectors.push(connector);
    }
    let generated = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    let second_id = generated
        .cables
        .iter()
        .find(|c| c.mate_key == "CAB-TRUST-2")
        .unwrap()
        .id
        .clone();
    for connector in &mut fabric.connectors[..2] {
        connector.authored_cable_id = Some("operator/first-cable".into());
    }
    // Authored IDs reserve their original sorted slot: fallback names are not
    // renumbered by a different connector iteration order or identity policy.
    fabric.connectors.reverse();
    let mixed = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    assert_eq!(
        mixed
            .cables
            .iter()
            .find(|c| c.mate_key == "CAB-TRUST-2")
            .unwrap()
            .id,
        second_id
    );
    let source = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(&fabric, "mixed cable identities"),
    )
    .unwrap();
    validate_materialized_view(&source, unverified(mixed.clone(), "mixed identities")).unwrap();
    for connector in &mut fabric.connectors {
        if connector.mate_key.as_deref() == Some("CAB-TRUST-1") {
            connector.authored_cable_id = Some(second_id.clone());
        }
    }
    let source = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_validation::checked_connector_catalog(),
        unverified(&fabric, "colliding authored identity"),
    )
    .unwrap();
    let error =
        validate_materialized_view(&source, unverified(mixed, "collision source")).unwrap_err();
    let MaterializedValidationError::Unmet(unmet) = error else {
        panic!("unexpected trust error")
    };
    assert!(unmet.iter().any(|item| matches!(item, MaterializedUnmet::CableNamingProjectionInvalid { reason } if reason.contains("duplicate"))), "{unmet:?}");
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
