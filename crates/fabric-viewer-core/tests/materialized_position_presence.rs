use crate::common;
use fabric_engine::materialization::{materialize, materialize_base_only};
use fabric_model::{FabricDef, MaterializeDefaults, MaterializedView, PositionDef};
use fabric_viewer_core::{
    layout::{compute_layout_from_source, PositionKind},
    packed::validate_packed_layout_correspondence,
    packed::{build_packed_base_with_layout, build_packed_cables},
    packed_soa,
};
use std::collections::BTreeMap;

fn mixed_positions() -> FabricDef {
    let mut fabric = common::breakout();
    for device in &mut fabric.switches {
        device.position_3d = None;
    }
    for device in &mut fabric.computes {
        device.position_3d = None;
    }
    for group in &mut fabric.groups {
        for device in &mut group.switches {
            device.position_3d = None;
        }
        for device in &mut group.computes {
            device.position_3d = None;
        }
    }
    for panel in &mut fabric.panels {
        panel.position_3d = None;
    }
    assert!(fabric.panels.len() >= 2);
    fabric.panels[0].position_3d = Some(PositionDef {
        x: 12.0,
        y: 1.0,
        z: -4.0,
    });
    fabric
}

fn positions(view: &MaterializedView) -> BTreeMap<String, serde_json::Value> {
    view.devices
        .iter()
        .map(|device| (device.path.clone(), serde_json::json!(device.position)))
        .chain(
            view.panels
                .iter()
                .map(|panel| (panel.id.clone(), serde_json::json!(panel.position_3d))),
        )
        .collect()
}

fn expected(fabric: &FabricDef) -> BTreeMap<String, serde_json::Value> {
    fabric
        .switches
        .iter()
        .map(|device| (device.path.clone(), serde_json::json!(device.position_3d)))
        .chain(
            fabric
                .computes
                .iter()
                .map(|device| (device.path.clone(), serde_json::json!(device.position_3d))),
        )
        .chain(fabric.groups.iter().flat_map(|group| {
            group
                .switches
                .iter()
                .map(|device| (device.path.clone(), serde_json::json!(device.position_3d)))
                .chain(
                    group
                        .computes
                        .iter()
                        .map(|device| (device.path.clone(), serde_json::json!(device.position_3d))),
                )
        }))
        .chain(
            fabric
                .panels
                .iter()
                .map(|panel| (panel.id.clone(), serde_json::json!(panel.position_3d))),
        )
        .collect()
}

#[test]
fn full_materialization_preserves_device_and_panel_position_absence() {
    let fabric = mixed_positions();
    let view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    assert_eq!(positions(&view), expected(&fabric));
}

#[test]
fn base_materialization_preserves_device_and_panel_position_absence() {
    let fabric = mixed_positions();
    let view = materialize_base_only(&fabric).unwrap();
    assert_eq!(positions(&view), expected(&fabric));
}

#[test]
fn rack_relative_placements_survive_all_materializers_without_world_coordinates() {
    let mut fabric = mixed_positions();
    for rack in &mut fabric.racks {
        rack.position_3d = None;
    }
    for panel in &mut fabric.panels {
        panel.position_3d = None;
    }
    let initial = materialize_base_only(&fabric).unwrap();
    let device = &initial.devices[0];
    let panel = initial
        .panels
        .iter()
        .find(|p| Some(&p.rack_id) == device.rack_id.as_ref())
        .unwrap();
    fabric.device_rack_placements.insert(
        device.path.clone(),
        fabric_model::RackPlacement {
            rack_path: device.rack_id.clone().unwrap(),
            start_u: 5,
            height_u: device.height_u.unwrap(),
        },
    );
    fabric.device_rack_placements.insert(
        panel.id.clone(),
        fabric_model::RackPlacement {
            rack_path: panel.rack_id.clone(),
            start_u: 20,
            height_u: panel.height_u.unwrap(),
        },
    );
    let views = [
        materialize(&fabric, MaterializeDefaults::default()).unwrap(),
        materialize_base_only(&fabric).unwrap(),
    ];
    for view in views {
        let serialized = serde_json::to_value(&view).unwrap();
        assert_eq!(
            serialized["device_rack_placements"],
            serde_json::json!(fabric.device_rack_placements)
        );
        assert!(view.racks.iter().all(|r| r.position_3d.is_none()));
        assert!(view.devices.iter().all(|d| d.position.is_none()));
        assert!(view.panels.iter().all(|p| p.position_3d.is_none()));
        let layout = compute_layout_from_source(&view, &fabric);
        let display = layout
            .devices
            .iter()
            .find(|d| d.path == device.path)
            .unwrap();
        let panel_display = layout.panels.iter().find(|p| p.id == panel.id).unwrap();
        let rack_display = layout
            .racks
            .iter()
            .find(|r| Some(&r.id) == device.rack_id.as_ref())
            .unwrap();
        assert_eq!(display.position_kind, PositionKind::Diagram);
        assert_eq!(panel_display.position_kind, PositionKind::Diagram);
        assert!((display.y - rack_display.y - 4.0 * 0.044).abs() < 1e-9);
        assert!((panel_display.y - rack_display.y - 19.0 * 0.044).abs() < 1e-9);
        assert_eq!(serde_json::to_value(&view).unwrap(), serialized);
    }
}

#[test]
fn materialized_rack_placements_reject_inconsistent_source_before_writing() {
    let mut fabric = mixed_positions();
    fabric.device_rack_placements.insert(
        "unknown-device".into(),
        fabric_model::RackPlacement {
            rack_path: fabric.racks[0].id.clone(),
            start_u: 7,
            height_u: 1,
        },
    );
    assert!(materialize(&fabric, MaterializeDefaults::default()).is_err());
    assert!(materialize_base_only(&fabric).is_err());
}

#[test]
fn materialized_rack_placements_reject_invalid_ownership_units_and_overlap() {
    let view = materialize(&mixed_positions(), MaterializeDefaults::default()).unwrap();
    let device = &view.devices[0];
    let rack = device.rack_id.as_ref().unwrap();
    let panel = view.panels.iter().find(|p| &p.rack_id == rack).unwrap();
    let placement =
        serde_json::json!({"rack_path": rack, "start_u": 7, "height_u": device.height_u.unwrap()});
    let validate = |value: &serde_json::Value| -> Result<MaterializedView, String> {
        let view: MaterializedView = serde_json::from_value(value.clone()).unwrap();
        fabric_model::materialized::validate_materialized_rack_placements(&view)
            .map_err(|e| e.to_string())?;
        Ok(view)
    };
    let mut value = serde_json::to_value(&view).unwrap();
    value["device_rack_placements"] = serde_json::json!({device.path.clone(): placement});
    validate(&value).expect("valid placement fixture");
    for (property, invalid) in [
        ("rack_path", serde_json::json!("missing-rack")),
        (
            "rack_path",
            serde_json::json!(view.racks.iter().find(|r| &r.id != rack).unwrap().id),
        ),
        ("start_u", serde_json::json!(0)),
        ("height_u", serde_json::json!(0)),
        ("height_u", serde_json::json!(device.height_u.unwrap() + 1)),
    ] {
        let mut changed = value.clone();
        changed["device_rack_placements"][&device.path][property] = invalid;
        assert!(
            validate(&changed).is_err(),
            "accepted invalid rack placement property {property}"
        );
        let invalid_view: MaterializedView = serde_json::from_value(changed).unwrap();
        let layout = fabric_viewer_core::layout::compute_layout(&invalid_view);
        assert!(build_packed_base_with_layout(&invalid_view, &layout).is_err());
        assert!(packed_soa::build_packed_maps(&invalid_view, &layout).is_err());
    }
    let mut unknown = value.clone();
    unknown["device_rack_placements"]["unknown-device"] = placement.clone();
    assert!(validate(&unknown).is_err());
    value["device_rack_placements"][&panel.id] =
        serde_json::json!({"rack_path": rack, "start_u": 7, "height_u": panel.height_u});
    assert!(validate(&value).is_err());
}

#[test]
fn source_provenance_requires_identical_coordinates() {
    let fabric = mixed_positions();
    let mut view = materialize_base_only(&fabric).unwrap();
    view.panels[0].position_3d.as_mut().unwrap().x += 1.0;
    let layout = compute_layout_from_source(&view, &fabric);
    assert_eq!(
        layout.panels[0].position_kind,
        PositionKind::Materialized,
        "a coordinate differing from the source cannot be labeled model-authored"
    );
}

#[test]
fn missing_positions_are_visible_only_as_verified_diagram_coordinates() {
    let fabric = mixed_positions();
    let mut view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    // Exercise presentation independently of the materializer defect above.
    for device in &mut view.devices {
        device.position = None;
    }
    for panel in &mut view.panels {
        panel.position_3d = None;
    }
    for connector in &mut view.connectors {
        connector.position = None;
    }
    let before = serde_json::to_vec(&view).unwrap();
    let layout = compute_layout_from_source(&view, &fabric);
    assert_eq!(
        layout.devices.len(),
        view.devices.len(),
        "unknown device coordinates cannot erase inventory"
    );
    assert_eq!(
        layout.panels.len(),
        view.panels.len(),
        "unknown panel coordinates cannot erase inventory"
    );
    assert!(layout
        .devices
        .iter()
        .all(|device| device.position_kind == PositionKind::Diagram));
    // The intentionally mismatched source is not a proof of authored geometry:
    // absence in the actual view must remain diagram-only even for that panel.
    assert!(layout
        .panels
        .iter()
        .all(|panel| panel.position_kind == PositionKind::Diagram));
    assert_eq!(serde_json::to_vec(&view).unwrap(), before);
    validate_packed_layout_correspondence(&view, &layout).unwrap();
    let (base, maps) = build_packed_base_with_layout(&view, &layout).unwrap();
    let soa_maps = packed_soa::build_packed_maps(&view, &layout).unwrap();
    assert_eq!(base.devices.len(), view.devices.len());
    assert_eq!(base.panels.len(), view.panels.len());
    assert!(
        !view.cables.is_empty(),
        "positive control requires physical cable inventory"
    );
    assert_eq!(
        base.unplaced_cables
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        view.cables
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        "diagram placement must retain every unroutable cable identity"
    );
    // Connector positions are independently authored physical facts. Diagram
    // equipment placement cannot create connector coordinates or routed cables.
    let mut connectors = fabric.connectors.clone();
    for connector in &mut connectors {
        connector.position = None;
    }
    let cables = build_packed_cables(&connectors, &view, &maps).unwrap();
    let columns = packed_soa::build_connector_columns(&connectors, &view, &soa_maps).unwrap();
    let soa_bytes = packed_soa::encode_packed_cables_from_columns(&columns).unwrap();
    assert!(cables.connectors.is_empty());
    assert!(cables.cables.is_empty());
    assert_eq!(
        soa_bytes,
        fabric_viewer_core::packed::encode_packed_cables_binary(&cables).unwrap(),
        "the column encoding must match the row reference byte for byte"
    );
    let header = fabric_viewer_core::packed::decode_packed_cable_wire_header(&soa_bytes).unwrap();
    assert_eq!((header.num_connectors(), header.num_cables()), (0, 0));
    let mut forged = layout.clone();
    forged.devices[0].x += 1.0;
    assert!(validate_packed_layout_correspondence(&view, &forged).is_err());
    assert!(build_packed_base_with_layout(&view, &forged).is_err());
    assert!(packed_soa::build_packed_maps(&view, &forged).is_err());
    let mut forged = layout;
    forged.panels[0].position_kind = PositionKind::Model;
    assert!(validate_packed_layout_correspondence(&view, &forged).is_err());
    assert!(build_packed_base_with_layout(&view, &forged).is_err());
    assert!(packed_soa::build_packed_maps(&view, &forged).is_err());
}
