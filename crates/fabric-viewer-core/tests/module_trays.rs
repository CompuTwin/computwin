//! A module of a tray has no rack height of its own: the layout takes the tray's extent and the
//! tray's place for it, and never a zero or a default (RT-ARCH-814 step 4b.3g).
use fabric_model::{
    schema::NodeKind, FabricDef, GraphHierarchyNodeDef, PatchPanelDef, RackEquipmentRole,
    RackPlacement, TrayPosition,
};
use fabric_viewer_core::{layout, packed};
use serde_json::json;

fn node(path: &str, parent: Option<&str>, kind: NodeKind, order: u32) -> GraphHierarchyNodeDef {
    GraphHierarchyNodeDef {
        path: path.into(),
        local_id: path.into(),
        parent_path: parent.map(str::to_owned),
        kind,
        logical_plane_ordinal: None,
        sibling_order: order,
        traversal_order: order,
    }
}

fn panel(id: &str, height_u: Option<u32>, tray: Option<(&str, u32)>) -> PatchPanelDef {
    PatchPanelDef {
        front_ports: Some(vec![format!("{id}/f0")]),
        back_ports: Some(vec![format!("{id}/b0")]),
        geometry: None,
        row_layout: None,
        id: id.into(),
        rack_id: "rack".into(),
        positions: 1,
        connector_type: "Mpo12".into(),
        panel_type: "module".into(),
        label: None,
        position_3d: None,
        height_u,
        tray: tray.map(|(tray, position)| TrayPosition {
            tray: tray.into(),
            position,
        }),
        part: None,
        modules: vec![],
        accessories: vec![],
        template: None,
        wiring: None,
        front_connector: None,
        back_connector: None,
        back_positions: None,
    }
}

fn view() -> fabric_model::MaterializedView {
    let mut fabric = FabricDef::default();
    fabric.racks.push(
        serde_json::from_value(json!({
            "id":"rack", "rack_type":"configured", "position_3d":{"x":3,"y":2,"z":5}
        }))
        .unwrap(),
    );
    fabric.graph_hierarchy = vec![
        node("rack", None, NodeKind::Rack, 0),
        node("rack/tray", Some("rack"), NodeKind::Tray, 1),
        node("rack/tray/a", Some("rack/tray"), NodeKind::PatchPanel, 2),
        node("rack/tray/b", Some("rack/tray"), NodeKind::PatchPanel, 3),
        node("rack/wide", Some("rack"), NodeKind::PatchPanel, 4),
    ];
    fabric.rack_equipment.push(
        serde_json::from_value(json!({
            "path":"rack/tray", "rack_path":"rack", "role":"module_tray", "height_u":1,
            "module_positions":4
        }))
        .unwrap(),
    );
    fabric.device_rack_placements.insert(
        "rack/tray".into(),
        RackPlacement {
            rack_path: "rack".into(),
            start_u: 5,
            height_u: 1,
        },
    );
    fabric.panels = vec![
        panel("rack/tray/a", None, Some(("rack/tray", 0))),
        panel("rack/tray/b", None, Some(("rack/tray", 1))),
        panel("rack/wide", Some(3), None),
    ];
    fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap()
}

#[test]
fn a_module_stands_where_its_tray_stands_with_its_trays_height() {
    let view = view();
    assert!(view.panels[0].height_u.is_none() && view.panels[0].tray.is_some());
    assert_eq!(view.panels[2].height_u, Some(3));
    let projected = layout::compute_layout(&view);
    let tray = &projected.rack_equipment[0];
    assert_eq!(tray.role, RackEquipmentRole::ModuleTray);
    assert_eq!(tray.node_kind, NodeKind::Tray);
    assert_eq!((tray.height_u, tray.start_u), (1, Some(5)));
    let modules = &projected.panels[..2];
    for module in modules {
        assert_eq!(
            module.height_u, 1,
            "the tray's extent, not zero or a default"
        );
        assert_eq!((module.x, module.y, module.z), (tray.x, tray.y, tray.z));
    }
    // A panel mounted directly in the rack keeps its own height.
    assert_eq!(projected.panels[2].height_u, 3);
    // The packed projection accepts the layout and refuses a forged module height.
    packed::build_packed_base_with_layout(&view, &projected).unwrap();
    let mut forged = projected.clone();
    forged.panels[0].height_u = 2;
    assert!(packed::build_packed_base_with_layout(&view, &forged).is_err());
}
