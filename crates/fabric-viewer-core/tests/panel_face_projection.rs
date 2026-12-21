//! RT-ARCH-112: exact front/back panel face profiles survive the native
//! layout, packed entity detail, and layout-correspondence boundaries.

use crate::common;
use fabric_engine::materialization::materialize;
use fabric_model::{MaterializeDefaults, MaterializedView};
use fabric_viewer_core::layout::compute_layout;
use fabric_viewer_core::packed::{build_entity_detail, validate_packed_layout_correspondence};

fn breakout_view() -> MaterializedView {
    let fabric = common::breakout();
    materialize(&fabric, MaterializeDefaults::default()).unwrap()
}

#[test]
fn layout_carries_exact_asymmetric_face_profiles() {
    let view = breakout_view();
    assert!(view.panels.len() >= 2);
    let layout = compute_layout(&view);
    for (source, rendered) in view.panels.iter().zip(&layout.panels) {
        assert_eq!(source.front_connector.as_deref(), Some("Mpo8"));
        assert_eq!(source.back_connector.as_deref(), Some("LcDuplex"));
        assert_eq!(rendered.front_connector_type, "Mpo8", "{}", source.id);
        assert_eq!(rendered.back_connector_type, "LcDuplex", "{}", source.id);
        assert_eq!(
            rendered.back_positions,
            source.back_positions.expect("breakout back count")
        );
        assert_ne!(rendered.back_positions, rendered.positions);
        let json = serde_json::to_value(rendered).unwrap();
        assert_eq!(json["front_connector_type"], "Mpo8");
        assert_eq!(json["back_connector_type"], "LcDuplex");
    }
    validate_packed_layout_correspondence(&view, &layout).expect("exact layout corresponds");
}

#[test]
fn same_front_profile_with_different_back_profile_stays_distinct() {
    let mut view = breakout_view();
    view.panels[1].back_connector = Some("Mpo8".into());
    let layout = compute_layout(&view);
    assert_eq!(
        layout.panels[0].front_connector_type,
        layout.panels[1].front_connector_type
    );
    assert_eq!(layout.panels[0].back_connector_type, "LcDuplex");
    assert_eq!(layout.panels[1].back_connector_type, "Mpo8");
}

#[test]
fn symmetric_fallback_uses_schema_connector_type_for_both_faces() {
    let mut view = breakout_view();
    let panel = &mut view.panels[0];
    panel.front_connector = None;
    panel.back_connector = None;
    panel.connector_type = "Mpo12".into();
    let layout = compute_layout(&view);
    assert_eq!(layout.panels[0].connector_type, "Mpo12");
    assert_eq!(layout.panels[0].front_connector_type, "Mpo12");
    assert_eq!(layout.panels[0].back_connector_type, "Mpo12");
}

#[test]
fn forged_face_profiles_fail_layout_correspondence() {
    let view = breakout_view();
    let layout = compute_layout(&view);
    for field in [
        "front_connector_type",
        "back_connector_type",
        "back_positions",
    ] {
        let mut forged = layout.clone();
        match field {
            "front_connector_type" => forged.panels[0].front_connector_type = "Mpo16".into(),
            "back_connector_type" => forged.panels[0].back_connector_type = "Mpo16".into(),
            _ => forged.panels[0].back_positions = forged.panels[0].positions,
        }
        let error = validate_packed_layout_correspondence(&view, &forged)
            .expect_err("forged panel face profile must not correspond");
        assert!(
            format!("{error:?}").contains(field),
            "{field} forgery must be named: {error:?}"
        );
    }
}

#[test]
fn packed_entity_detail_exposes_both_face_profiles() {
    let view = breakout_view();
    let detail =
        build_entity_detail("panel", &view.panels[0].id, &view).expect("panel entity detail");
    assert_eq!(detail.front_connector_type.as_deref(), Some("Mpo8"));
    assert_eq!(detail.back_connector_type.as_deref(), Some("LcDuplex"));
    assert_eq!(detail.back_positions, view.panels[0].back_positions);
    let json = serde_json::to_value(&detail).unwrap();
    assert_eq!(json["back_connector_type"], "LcDuplex");
}
