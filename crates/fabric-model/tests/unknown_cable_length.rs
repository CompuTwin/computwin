//! RT-ARCH-794: an explicitly unknown cable length is an ordinary field of the one FabricDef
//! format: a connection has exactly one of a positive length and an unknown-length reason, and
//! the format token does not depend on which a design uses.
use fabric_model::{FabricDef, FabricDefFormat};
use serde_json::{json, Value};

fn fabric(length: Value) -> Value {
    let mut connection = json!({
        "src_path": "left/nic0",
        "dst_path": "right/nic0",
        "positions": 2,
        "cable_name": "cable",
        "bundle_name": null,
        "medium": "fiber",
        "mate_key": null,
    });
    connection
        .as_object_mut()
        .unwrap()
        .extend(length.as_object().unwrap().clone());
    let mut value = serde_json::to_value(FabricDef::default()).unwrap();
    value["format"] = FabricDefFormat::CURRENT.into();
    value["connections"] = json!([connection]);
    value
}

fn read(value: Value) -> Result<FabricDef, String> {
    serde_json::from_value::<FabricDef>(value).map_err(|error| error.to_string())
}

#[test]
fn unknown_length_round_trips_with_its_reason() {
    let value = fabric(json!({"length_unknown": "PCB routed length not measured"}));
    let fabric = read(value.clone()).unwrap();
    assert_eq!(fabric.format, FabricDefFormat::Current);
    assert_eq!(fabric.connections[0].length_nm, None);
    assert_eq!(
        fabric.connections[0].length_unknown.as_deref(),
        Some("PCB routed length not measured")
    );
    fabric.validate_cable_lengths().unwrap();
    let written = serde_json::to_value(&fabric).unwrap();
    assert!(written["connections"][0].get("length_nm").is_none());
    assert_eq!(written, value);
}

#[test]
fn known_length_is_the_same_format_as_an_unknown_one() {
    let known = fabric(json!({"length_nm": 1_000_000_000u64}));
    let unknown = fabric(json!({"length_unknown": "not measured"}));
    assert_eq!(known["format"], unknown["format"]);
    assert_eq!(known["format"], "computwin.fabric-def.v1");
    let fabric = read(known.clone()).unwrap();
    assert_eq!(fabric.format, FabricDefFormat::Current);
    fabric.validate_cable_lengths().unwrap();
    let written = serde_json::to_value(&fabric).unwrap();
    assert!(written["connections"][0].get("length_unknown").is_none());
    assert_eq!(written, known);
}

#[test]
fn a_connection_needs_exactly_one_length_or_reason() {
    let error = read(fabric(json!({}))).unwrap_err();
    assert!(error.contains("neither a length nor"), "{error}");
    let error = read(fabric(
        json!({"length_nm": 1_000_000_000u64, "length_unknown": "not measured"}),
    ))
    .unwrap_err();
    assert!(error.contains("both a length and"), "{error}");
}

#[test]
fn zero_length_and_empty_reason_fail_validation() {
    let zero = read(fabric(json!({"length_nm": 0}))).unwrap();
    assert!(zero
        .validate_cable_lengths()
        .unwrap_err()
        .contains("zero length"));
    let empty = read(fabric(json!({"length_unknown": "  "}))).unwrap();
    assert!(empty
        .validate_cable_lengths()
        .unwrap_err()
        .contains("without a reason"));
}
