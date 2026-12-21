use fabric_model::{schema::NodeKind, FabricDef, GraphHierarchyNodeDef, RackPlacement};
use fabric_viewer_core::{layout, packed};
use serde_json::{json, Value};

fn fixture() -> fabric_model::MaterializedView {
    let mut fabric = FabricDef::default();
    fabric.racks.push(
        serde_json::from_value(json!({
            "id":"rack/opaque", "rack_type":"configured", "position_3d":{"x":3,"y":2,"z":5}
        }))
        .unwrap(),
    );
    fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
        path: "rack/opaque".into(),
        local_id: "rack".into(),
        parent_path: None,
        kind: NodeKind::Rack,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    });
    for (index, (path, role, height, start)) in [
        ("opaque cooler", "cooling", 2, 9),
        ("opaque power", "power", 1, 8),
    ]
    .into_iter()
    .enumerate()
    {
        fabric.rack_equipment.push(
            serde_json::from_value(json!({
                "path":path,"rack_path":"rack/opaque","role":role,"height_u":height
            }))
            .unwrap(),
        );
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            path: path.into(),
            local_id: path.into(),
            parent_path: Some("rack/opaque".into()),
            kind: NodeKind::RackEquipment,
            logical_plane_ordinal: None,
            sibling_order: index as u32,
            traversal_order: index as u32 + 1,
        });
        fabric.device_rack_placements.insert(
            path.into(),
            RackPlacement {
                rack_path: "rack/opaque".into(),
                start_u: start,
                height_u: height,
            },
        );
    }
    fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap()
}

fn assert_equipment(value: &Value) {
    let equipment = value["rack_equipment"]
        .as_array()
        .expect("passive layout inventory");
    assert_eq!(equipment.len(), 2);
    for (entry, (path, role, height, start)) in equipment.iter().zip([
        ("opaque cooler", "cooling", 2, 9),
        ("opaque power", "power", 1, 8),
    ]) {
        assert_eq!(entry["path"], path);
        assert_eq!(entry["role"], role);
        assert_eq!(entry["rack_id"], "rack/opaque");
        assert_eq!(entry["height_u"], height);
        assert_eq!(entry["start_u"], start);
        assert_eq!(entry["node_kind"], "rack_equipment");
        assert_eq!(entry["position_kind"], "diagram");
        assert_eq!(entry["x"], 3.0);
        assert_eq!(entry["z"], 5.0);
        assert!((entry["y"].as_f64().unwrap() - (2.0 + (start - 1) as f64 * 0.044)).abs() < 1e-12);
        assert_eq!(entry["surfaces"], json!([]));
        assert!(entry.get("num_ports").is_none());
        assert!(entry.get("watts").is_none());
        assert!(entry["bounds"]["size"]["y"].as_f64().unwrap() > 0.0);
    }
}

#[test]
fn passive_layout_and_packed_inventory_preserve_roles_without_network_geometry() {
    let view = fixture();
    let projected = layout::compute_layout(&view);
    assert!(projected.devices.is_empty() && projected.panels.is_empty());
    assert_equipment(&serde_json::to_value(&projected).unwrap());
    let (base, _) = packed::build_packed_base_with_layout(&view, &projected).unwrap();
    let base = serde_json::to_value(base).unwrap();
    assert_equipment(&base);
    assert_eq!(base["counts"]["devices"], 0);
    assert_eq!(base["counts"]["connectors"], 0);
    assert_eq!(base["counts"]["cables"], 0);
    assert_eq!(base["counts"]["rack_equipment"], 2);
}

#[test]
fn packed_passive_projection_rejects_omission_and_forged_facts() {
    let view = fixture();
    let original = layout::compute_layout(&view);
    for mutation in 0..9 {
        let mut changed = original.clone();
        match mutation {
            0 => {
                changed.rack_equipment.pop();
            }
            1 => changed.rack_equipment[0].role = fabric_model::RackEquipmentRole::Power,
            2 => changed.rack_equipment[0].rack_id = "foreign rack".into(),
            3 => changed.rack_equipment[0].height_u += 1,
            4 => changed.rack_equipment[0].start_u = Some(1),
            5 => changed.rack_equipment[0].node_kind = NodeKind::Compute,
            6 => changed.rack_equipment[0].y += 0.044,
            7 => changed.rack_equipment[0].position_kind = layout::PositionKind::Model,
            8 => changed
                .rack_equipment
                .push(changed.rack_equipment[0].clone()),
            _ => unreachable!(),
        }
        assert!(
            packed::build_packed_base_with_layout(&view, &changed).is_err(),
            "mutation {mutation}"
        );
    }
    let mut unplaced = view;
    unplaced.device_rack_placements.clear();
    let projected = layout::compute_layout(&unplaced);
    assert!(projected
        .rack_equipment
        .iter()
        .all(|item| item.start_u.is_none()));
    assert!(projected.devices.is_empty());
    packed::build_packed_base_with_layout(&unplaced, &projected).unwrap();
}
