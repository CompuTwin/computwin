//! RT-ARCH-113: rack position absence survives the full and base-only
//! materializers as exact `None`, next to unchanged authored racks.

use crate::common;
use fabric_engine::materialization::{materialize, materialize_base_only};
use fabric_model::{FabricDef, MaterializeDefaults, MaterializedView};
use std::collections::BTreeMap;

fn mixed_racks() -> FabricDef {
    let mut fabric = common::breakout();
    assert!(
        fabric.racks.len() >= 2,
        "fixture needs authored and absent racks"
    );
    assert!(
        fabric.racks[1].position_3d.is_some(),
        "positive control needs an authored rack coordinate"
    );
    fabric.racks[0].position_3d = None;
    fabric
}

fn rack_positions(view: &MaterializedView) -> BTreeMap<String, serde_json::Value> {
    view.racks
        .iter()
        .map(|rack| (rack.id.clone(), serde_json::json!(rack.position_3d)))
        .collect()
}

fn expected(fabric: &FabricDef) -> BTreeMap<String, serde_json::Value> {
    fabric
        .racks
        .iter()
        .map(|rack| (rack.id.clone(), serde_json::json!(rack.position_3d)))
        .collect()
}

#[test]
fn every_materializer_preserves_rack_position_absence_exactly() {
    let fabric = mixed_racks();
    let full = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    let base = materialize_base_only(&fabric).unwrap();
    let expected = expected(&fabric);
    assert!(expected.values().any(serde_json::Value::is_null));
    assert!(expected.values().any(|value| !value.is_null()));
    for (label, view) in [("full", &full), ("base", &base)] {
        assert_eq!(rack_positions(view), expected, "{label} materializer");
    }
}
