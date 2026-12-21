#[test]
fn copper_positions_do_not_invent_electrical_lane_counts() {
    let value = serde_json::json!({"medium":"copper", "positions":{"literal":1}});
    let cable: fabric_design::specification::CableSpecification =
        serde_json::from_value(value).unwrap();
    let encoded = serde_json::to_value(cable).unwrap();
    assert_eq!(encoded["positions"]["literal"], 1);
    assert!(encoded.get("fiber_strands").is_none());
    assert!(encoded.get("copper_lanes").is_none());
    assert!(encoded.get("strands").is_none());
}
