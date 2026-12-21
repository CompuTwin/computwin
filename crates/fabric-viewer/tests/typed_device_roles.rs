//! RT-ARCH-059: native viewer reconstruction classifies devices from the exact
//! materialized `node_kind`, never from `device_type` or tier display text.

use fabric_model::schema::NodeKind;
use fabric_model::{
    ComputeDef, FabricDef, GraphHierarchyNodeDef, MaterializedView, PortDef, PortDirection,
    RackDef, SwitchDef,
};
use fabric_viewer::state::AppState;

fn hierarchy(
    local_id: &str,
    path: &str,
    parent: Option<&str>,
    kind: NodeKind,
    order: u32,
) -> GraphHierarchyNodeDef {
    GraphHierarchyNodeDef {
        local_id: local_id.into(),
        path: path.into(),
        parent_path: parent.map(str::to_string),
        kind,
        logical_plane_ordinal: None,
        sibling_order: order,
        traversal_order: order,
    }
}

fn two_device_view() -> MaterializedView {
    let mut fabric = FabricDef::new("typed-device-roles");
    fabric.add_rack(RackDef {
        id: "opaque-rack".into(),
        row: None,
        position: None,
        position_3d: Some(fabric_model::PositionDef::default()),
        rack_type: "test".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    fabric.add_switch(SwitchDef {
        name: "sw".into(),
        path: "DC.R.sw".into(),
        tier: "leaf".into(),
        num_ports: 1,
        ports: vec![PortDef {
            index: 0,
            path: "DC.R.sw.port-x".into(),
            direction: PortDirection::Down,
        }],
        height_u: Some(1),
        ..SwitchDef::default()
    });
    fabric.add_compute(ComputeDef {
        name: "host".into(),
        path: "DC.R.host".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "DC.R.host.nic-y".into(),
            direction: PortDirection::Up,
        }],
        height_u: Some(1),
        ..ComputeDef::default()
    });
    fabric.graph_hierarchy = vec![
        hierarchy("rack", "opaque-rack", None, NodeKind::Rack, 0),
        hierarchy("sw", "DC.R.sw", Some("opaque-rack"), NodeKind::Switch, 1),
        hierarchy(
            "host",
            "DC.R.host",
            Some("opaque-rack"),
            NodeKind::Compute,
            2,
        ),
    ];
    fabric_engine::materialization::materialize(&fabric, Default::default())
        .expect("materialize typed devices")
}

fn device_mut<'a>(view: &'a mut MaterializedView, path: &str) -> &'a mut fabric_model::MvDevice {
    view.devices
        .iter_mut()
        .find(|device| device.path == path)
        .expect("fixture device")
}

type Categories = (Vec<String>, Vec<String>);

/// Reload a materialized view and report the reconstructed (switch, compute)
/// paths, or the full fail-closed error chain.
fn reload(view: MaterializedView) -> Result<Categories, String> {
    let state = AppState::from_materialized_view(view).map_err(|error| format!("{error:#}"))?;
    let fabric = state.fabric();
    Ok((
        fabric.switches.iter().map(|sw| sw.path.clone()).collect(),
        fabric.computes.iter().map(|c| c.path.clone()).collect(),
    ))
}

/// A display-label disagreement may either reconstruct every device under its
/// typed role or fail closed naming the device under its typed role. It must
/// never move a device to another category or drop it.
fn assert_typed_or_closed(view: MaterializedView, typed_witness: &str) {
    match reload(view) {
        Ok(categories) => assert_eq!(
            categories,
            (vec!["DC.R.sw".to_string()], vec!["DC.R.host".to_string()]),
            "labels must not move or drop typed devices"
        ),
        Err(error) => assert!(
            error.contains(typed_witness),
            "fail-closed error must name the device under its typed role ({typed_witness}): {error}"
        ),
    }
}

#[test]
fn baseline_reload_partitions_by_typed_kind() {
    assert_eq!(
        reload(two_device_view()).expect("baseline"),
        (vec!["DC.R.sw".to_string()], vec!["DC.R.host".to_string()])
    );
}

#[test]
fn opaque_switch_device_type_is_never_dropped_or_reclassified() {
    let mut view = two_device_view();
    device_mut(&mut view, "DC.R.sw").device_type = "opaque-chassis".into();
    assert_typed_or_closed(view, "switch 'DC.R.sw'");
}

#[test]
fn compute_labelled_as_a_switch_is_never_reconstructed_as_a_switch() {
    let mut view = two_device_view();
    let host = device_mut(&mut view, "DC.R.host");
    host.device_type = "switch".into();
    host.tier = Some("leaf".into());
    assert_typed_or_closed(view, "compute 'DC.R.host'");
}

#[test]
fn opaque_label_changes_never_move_devices_between_categories() {
    let mut view = two_device_view();
    for device in &mut view.devices {
        device.device_type = format!("label-{}", device.name);
    }
    device_mut(&mut view, "DC.R.sw").tier = Some("nvswitch".into());
    assert_typed_or_closed(view, "switch 'DC.R.sw'");
}

#[test]
fn impossible_device_node_kind_is_rejected_instead_of_guessed() {
    for kind in [
        NodeKind::Rack,
        NodeKind::PatchPanel,
        NodeKind::Transceiver,
        NodeKind::RackEquipment,
    ] {
        let mut view = two_device_view();
        device_mut(&mut view, "DC.R.sw").node_kind = kind.clone();
        let error = match AppState::from_materialized_view(view) {
            Ok(_) => panic!("{kind:?} is not a viewer device role"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains("impossible viewer device node_kind"),
            "{kind:?}: {error}"
        );
    }
}

/// Source-boundary regression: production native role classification
/// never consults `device_type` or tier spelling. Display copies and the
/// rendered-correspondence equality checks remain allowed.
#[test]
fn production_role_classification_never_reads_display_strings() {
    fn production(source: &str) -> &str {
        &source[..source.find("#[cfg(test)]\nmod ").unwrap_or(source.len())]
    }
    let sources = [
        ("viewer state", include_str!("../src/state.rs")),
        ("viewer logical", include_str!("../src/logical.rs")),
        (
            "viewer-core role",
            include_str!("../../fabric-viewer-core/src/device_role.rs"),
        ),
    ];
    for (name, source) in sources {
        let text = production(source);
        for forbidden in [
            "device_type ==",
            "device_type.as_str()",
            "device_type.contains",
            "device_type.starts_with",
            "Some(\"gpu\")",
            "Some(\"nvswitch\")",
            "\"gpu\" =>",
            "\"nvswitch\" =>",
            "tier.is_some()",
        ] {
            assert!(
                !text.contains(forbidden),
                "{name} classifies roles with `{forbidden}`"
            );
        }
    }
    let routes = production(include_str!("../../fabric-engine/src/physical_routes.rs"));
    assert!(
        !routes.contains("match rendered.device_type"),
        "materialized reconstruction must dispatch on node_kind"
    );
}
