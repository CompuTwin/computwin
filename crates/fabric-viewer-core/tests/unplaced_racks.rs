use crate::common;
use fabric_viewer_core::{
    layout::{compute_layout, compute_layout_from_source, PositionKind},
    packed::{build_packed_base_with_layout, build_packed_cables},
    packed_soa,
};
fn fixture() -> (fabric_model::FabricDef, fabric_model::MaterializedView) {
    let fabric = common::breakout();
    let mut mv = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    for (index, rack) in mv.racks.iter_mut().enumerate() {
        rack.row = Some(format!("authored-row-{index}"));
    }
    (fabric, mv)
}
#[test]
fn absent_rack_positions_are_deterministic_diagrams_without_model_mutation() {
    let (mut fabric, mut mv) = fixture();
    fabric.racks[0].position_3d = None;
    mv.racks[0].position_3d = None;
    let before = serde_json::to_value(&mv).unwrap();
    let layout = compute_layout(&mv);
    assert_eq!(
        layout.racks.len(),
        mv.racks.len(),
        "unknown position must not erase a rack"
    );
    assert_eq!(layout.racks[0].position_kind, PositionKind::Diagram);
    assert_eq!(layout.racks[1].position_kind, PositionKind::Materialized);
    assert_eq!(
        serde_json::to_value(&layout).unwrap(),
        serde_json::to_value(compute_layout(&mv)).unwrap()
    );
    assert_eq!(serde_json::to_value(&mv).unwrap(), before);
    let source_layout = compute_layout_from_source(&mv, &fabric);
    assert_eq!(source_layout.racks[0].position_kind, PositionKind::Diagram);
    assert_eq!(source_layout.racks[1].position_kind, PositionKind::Model);
    let (base, _) = build_packed_base_with_layout(&mv, &layout).unwrap();
    assert_eq!(base.rack_position_kinds[0], PositionKind::Diagram);
    packed_soa::build_packed_maps(&mv, &layout).unwrap();
    for mutation in 0..4 {
        let mut forged = layout.clone();
        match mutation {
            0 => forged.racks[0].x += 1.0,
            1 => forged.racks[0].position_kind = PositionKind::Materialized,
            2 => forged.racks[0].row = Some("forged-row".into()),
            _ => forged.racks[1].x += 1.0,
        }
        assert!(
            build_packed_base_with_layout(&mv, &forged).is_err(),
            "mutation {mutation}"
        );
        assert!(
            packed_soa::build_packed_maps(&mv, &forged).is_err(),
            "SoA mutation {mutation}"
        );
    }
}
#[test]
fn an_unknown_rack_in_the_row_prevents_invented_crossings_without_erasing_cables() {
    let (fabric, mut mv) = fixture();
    let layout = compute_layout(&mv);
    let (_, maps) = build_packed_base_with_layout(&mv, &layout).unwrap();
    let original = build_packed_cables(&fabric.connectors, &mv, &maps).unwrap();
    assert!(
        original.cable_cross_x.iter().any(Option::is_some),
        "positive control needs known cross-row route"
    );
    // This rack is not a cable endpoint, but still makes that row's full extent unknown.
    let mut extra = mv.racks[0].clone();
    extra.id = "additional-unplaced-rack".into();
    extra.position_3d = None;
    mv.racks.push(extra);
    let layout = compute_layout(&mv);
    let (_, maps) = build_packed_base_with_layout(&mv, &layout).unwrap();
    let packed = build_packed_cables(&fabric.connectors, &mv, &maps).unwrap();
    assert_eq!(packed.cable_ids, original.cable_ids);
    assert!(
        packed.cable_cross_x.iter().all(Option::is_none),
        "partial row extent is not exact physical geometry"
    );
    let soa_maps = packed_soa::build_packed_maps(&mv, &layout).unwrap();
    let columns = packed_soa::build_connector_columns(&fabric.connectors, &mv, &soa_maps).unwrap();
    assert_eq!(
        packed_soa::encode_packed_cables_from_columns(&columns).unwrap(),
        fabric_viewer_core::packed::encode_packed_cables_binary(&packed).unwrap(),
        "the column encoding must match the row reference byte for byte"
    );
}
