use fabric_model::{schema::NodeKind, FabricDef, GraphHierarchyNodeDef, RackPlacement};
use fabric_viewer::state::AppState;
use serde_json::json;

#[test]
fn passive_inventory_survives_materialized_reload_without_network_devices() {
    let mut fabric = FabricDef::default();
    fabric
        .racks
        .push(serde_json::from_value(json!({"id":"rack","rack_type":"configured"})).unwrap());
    fabric.rack_equipment.push(
        serde_json::from_value(json!({
            "path":"rack/cooler","rack_path":"rack","role":"cooling","height_u":2,"part":null
        }))
        .unwrap(),
    );
    for (path, parent, kind, traversal) in [
        ("rack", None, NodeKind::Rack, 0),
        ("rack/cooler", Some("rack"), NodeKind::RackEquipment, 1),
    ] {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            path: path.into(),
            local_id: path.into(),
            parent_path: parent.map(str::to_owned),
            kind,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: traversal,
        });
    }
    fabric.device_rack_placements.insert(
        "rack/cooler".into(),
        RackPlacement {
            rack_path: "rack".into(),
            start_u: 9,
            height_u: 2,
        },
    );
    let view = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    let state = AppState::from_materialized_view(view.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(&state.fabric().rack_equipment).unwrap(),
        serde_json::to_value(&fabric.rack_equipment).unwrap()
    );
    assert_eq!(
        state.fabric().device_rack_placements,
        fabric.device_rack_placements
    );
    assert!(state.fabric().computes.is_empty() && state.fabric().switches.is_empty());
    assert!(state.fabric().connections.is_empty() && state.materialized().devices.is_empty());
    assert_eq!(
        serde_json::to_value(state.materialized()).unwrap(),
        serde_json::to_value(&view).unwrap()
    );
    let mut duplicate = view.clone();
    duplicate
        .rack_equipment
        .push(duplicate.rack_equipment[0].clone());
    assert!(AppState::from_materialized_view(duplicate).is_err());
    let mut foreign = view;
    foreign.rack_equipment[0].rack_path = "unbound rack".into();
    assert!(AppState::from_materialized_view(foreign).is_err());
}

#[test]
fn a_module_tray_and_its_modules_survive_materialized_reload() {
    use fabric_model::{PatchPanelDef, TrayPosition};
    let mut fabric = FabricDef::default();
    fabric
        .racks
        .push(serde_json::from_value(json!({"id":"rack","rack_type":"configured"})).unwrap());
    fabric.rack_equipment.push(
        serde_json::from_value(json!({
            "path":"rack/tray","rack_path":"rack","role":"module_tray","height_u":1,
            "part":null,"module_positions":4
        }))
        .unwrap(),
    );
    for (path, parent, kind, traversal) in [
        ("rack", None, NodeKind::Rack, 0),
        ("rack/tray", Some("rack"), NodeKind::Tray, 1),
        ("rack/tray/part", Some("rack/tray"), NodeKind::PatchPanel, 2),
    ] {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            path: path.into(),
            local_id: path.into(),
            parent_path: parent.map(str::to_owned),
            kind,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: traversal,
        });
    }
    fabric.device_rack_placements.insert(
        "rack/tray".into(),
        RackPlacement {
            rack_path: "rack".into(),
            start_u: 3,
            height_u: 1,
        },
    );
    fabric.panels.push(PatchPanelDef {
        front_ports: Some(vec!["rack/tray/part/f0".into()]),
        back_ports: Some(vec!["rack/tray/part/b0".into()]),
        geometry: None,
        row_layout: None,
        id: "rack/tray/part".into(),
        rack_id: "rack".into(),
        positions: 1,
        connector_type: "Mpo12".into(),
        panel_type: "module".into(),
        label: None,
        position_3d: None,
        height_u: None,
        tray: Some(TrayPosition {
            tray: "rack/tray".into(),
            position: 2,
        }),
        part: None,
        modules: vec![],
        accessories: vec![],
        template: None,
        wiring: Some(fabric_model::schema::WiringPattern::Named(
            fabric_model::schema::WiringPatternName::StraightThrough,
        )),
        front_connector: None,
        back_connector: None,
        back_positions: None,
    });
    let view = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    let state = AppState::from_materialized_view(view.clone()).unwrap();
    assert_eq!(
        state.fabric().panels[0].tray,
        fabric.panels[0].tray,
        "the module keeps its tray and position"
    );
    assert_eq!(state.fabric().panels[0].height_u, None);
    assert_eq!(
        serde_json::to_value(state.materialized()).unwrap(),
        serde_json::to_value(&view).unwrap()
    );
    // A module that names a position beyond its tray's module count is refused.
    let mut beyond = view;
    beyond.panels[0].tray.as_mut().unwrap().position = 4;
    assert!(AppState::from_materialized_view(beyond).is_err());
}
