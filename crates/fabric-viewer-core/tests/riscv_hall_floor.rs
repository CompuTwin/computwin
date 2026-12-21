//! RT538: the authored hall must use the native/Godot Y-up world frame.
use crate::common;
use fabric_viewer_core::layout::{compute_layout_from_source, PositionKind};

fn developer_hall() -> fabric_model::FabricDef {
    let source = common::repo_root().join("examples/designs/riscv-hall");
    let directory = tempfile::tempdir().unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    for field in ["sources", "specifications", "constraints"] {
        for (index, value) in manifest[field]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            let path = source.join(value.as_str().unwrap());
            let name = format!(
                "{field}-{index}.{}",
                path.extension().unwrap().to_str().unwrap()
            );
            std::fs::copy(path, directory.path().join(&name)).unwrap();
            *value = name.into();
        }
    }
    manifest["parameters"] =
        serde_json::json!({"ROWS":2,"LEAVES":1,"SPINES":1,"TRAYS":1,"BOARDS":1,"CHIPS":1});
    std::fs::write(
        directory.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    common::compile_entry(&directory.path().join("sources-0.v"))
}

fn assert_floor(fabric: &fabric_model::FabricDef) {
    let mv = common::materialize(fabric);
    let layout = compute_layout_from_source(&mv, fabric);
    assert_eq!(layout.racks.len(), 19);
    assert_eq!(layout.devices.len(), 19);
    for rack in &layout.racks {
        assert_eq!(rack.y, 0.0, "rack {} floats above the floor", rack.id);
        assert!(matches!(rack.position_kind, PositionKind::Model));
        let expected_z = if rack.id.contains("/network_row/") {
            6.0
        } else if rack.id.contains("/rows[1]/") {
            3.0
        } else {
            0.0
        };
        assert_eq!(rack.z, expected_z, "exact row depth");
        let authored = fabric
            .racks
            .iter()
            .find(|r| r.id == rack.id)
            .unwrap()
            .position_3d
            .unwrap();
        assert_eq!(
            (rack.x, rack.y, rack.z),
            (authored.x, authored.y, authored.z)
        );
    }
    for device in &layout.devices {
        let rack = layout
            .racks
            .iter()
            .find(|r| Some(&r.id) == device.rack_id.as_ref())
            .unwrap();
        let placement = &fabric.device_rack_placements[&device.path];
        assert_eq!(device.x, rack.x);
        assert_eq!(device.z, rack.z);
        assert_eq!(device.bounds.center.x, rack.x);
        assert!((device.bounds.center.y - device.bounds.size.y / 2.0 - device.y).abs() < 1e-9);
        assert!(device.bounds.center.y + device.bounds.size.y / 2.0 <= rack.height);
        assert!((device.bounds.center.z - rack.z).abs() <= rack.depth / 2.0);
        assert!((device.y - f64::from(placement.start_u - 1) * 0.044).abs() < 1e-9);
    }
    // No physical terminal coordinates were authored: do not turn display
    // positions into cable routing evidence during this axis repair.
    assert!(mv.connectors.iter().all(|c| c.position.is_none()));
}

#[test]
fn hall_rows_and_spines_share_floor_and_preserve_native_coordinates() {
    assert_floor(&developer_hall());
}

#[test]
fn hall_floor_guard_rejects_old_vertical_row_coordinates() {
    let mut fabric = developer_hall();
    for rack in &mut fabric.racks {
        let position = rack.position_3d.as_mut().unwrap();
        std::mem::swap(&mut position.y, &mut position.z);
    }
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| assert_floor(&fabric))).is_err()
    );
}
