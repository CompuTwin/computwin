use fabric_engine::materialization::materialize;
use fabric_model::{FabricDef, MaterializeDefaults};
use serde_json::json;

#[test]
fn materialized_physical_context_is_bound_to_authored_geometry_and_route_assessment() {
    let mut fabric = FabricDef::new("physical-projection");
    fabric.facility = Some(
        serde_json::from_value(
            json!({"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]}),
        )
        .unwrap(),
    );
    fabric.pathways=serde_json::from_value(json!([{"id":"tray","name":"Tray","room":"room","segments":[{"id":"s","from":"a","to":"b","polyline":[[1,2,1],[3,2,1]]}]}])).unwrap();
    fabric.route_policies =
        serde_json::from_value(json!([{"id":"fixed","objective":"manual"}])).unwrap();
    let original = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    assert!(fabric_trust::validate_materialized(&fabric, &original).is_empty());
    let mut forged = original.clone();
    forged.facility.as_mut().unwrap().rooms[0]
        .bounds
        .as_mut()
        .unwrap()
        .max[0] = 99.0;
    assert!(
        !fabric_trust::validate_materialized(&fabric, &forged).is_empty(),
        "coherently shaped output geometry must not replace authored bounds"
    );
    let mut forged = original.clone();
    forged.pathways[0].segments[0].polyline[0][0] = 2.0;
    assert!(!fabric_trust::validate_materialized(&fabric, &forged).is_empty());
    let mut forged = original.clone();
    forged.route_policies.clear();
    assert!(!fabric_trust::validate_materialized(&fabric, &forged).is_empty());
    let mut forged = original;
    forged.cable_routes.push(
        serde_json::from_value(json!({"cable_id":"invented","status":"valid","length_m":1}))
            .unwrap(),
    );
    assert!(!fabric_trust::validate_materialized(&fabric, &forged).is_empty());
}
