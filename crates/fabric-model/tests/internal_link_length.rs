//! RT-ARCH-799: an internal link, such as a board trace, carries a length exactly as a cable
//! does (RT-ARCH-794, RT-ARCH-797). It is an ordinary field of the one FabricDef format.
use fabric_model::{FabricDef, FabricDefFormat};
use serde_json::{json, Value};

fn fabric(link: Value) -> Value {
    let mut component = json!({
        "id": "trace", "kind": "internal_link", "ports": ["a", "b"],
    });
    component
        .as_object_mut()
        .unwrap()
        .extend(link.as_object().unwrap().clone());
    let mut value = serde_json::to_value(FabricDef::default()).unwrap();
    value["format"] = FabricDefFormat::CURRENT.into();
    value["internal_topology"] = json!({
        "fabric_links": [],
        "fabric": {"links": [], "resources": [], "transits": []},
        "hierarchy": [],
        "instances": [{
            "owner_path": "board",
            "template": "t",
            "topology": {"components": [component], "links": [], "resources": []},
        }]
    });
    value
}

fn read(value: Value) -> Result<FabricDef, String> {
    serde_json::from_value::<FabricDef>(value).map_err(|e| e.to_string())
}

#[test]
fn a_known_link_length_round_trips() {
    let value = fabric(json!({"length_nm": 25_000_000u64}));
    let fabric = read(value.clone()).unwrap();
    assert_eq!(fabric.format, FabricDefFormat::Current);
    fabric.validate_cable_lengths().unwrap();
    let lengths: Vec<_> = fabric.internal_link_lengths().collect();
    assert_eq!(lengths.len(), 1);
    assert_eq!(lengths[0].0, "board/trace");
    assert_eq!(lengths[0].1.length_nm.unwrap().nm(), 25_000_000);
    let written = serde_json::to_value(&fabric).unwrap();
    assert_eq!(
        written["internal_topology"]["instances"][0]["topology"]["components"],
        value["internal_topology"]["instances"][0]["topology"]["components"]
    );
}

#[test]
fn an_unknown_link_length_keeps_its_reason() {
    let value = fabric(json!({"length_unknown": "routed length not measured"}));
    let fabric = read(value).unwrap();
    let link = fabric.internal_link_lengths().next().unwrap().1;
    assert_eq!(link.length_nm, None);
    assert_eq!(
        link.length_unknown.as_deref(),
        Some("routed length not measured")
    );
}

#[test]
fn a_design_with_no_link_length_is_the_same_format() {
    let with = fabric(json!({"length_nm": 25_000_000u64}));
    let without = fabric(json!({}));
    assert_eq!(with["format"], without["format"]);
    assert_eq!(with["format"], "computwin.fabric-def.v1");
    let fabric = read(without).unwrap();
    assert_eq!(fabric.internal_link_lengths().count(), 0);
}

#[test]
fn a_link_length_is_positive_with_a_reason_and_on_a_link() {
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
    let both = read(fabric(json!({"length_nm": 5, "length_unknown": "x"}))).unwrap_err();
    assert!(both.contains("both a length and"), "{both}");
    let mut off_link = fabric(json!({"length_nm": 5}));
    off_link["internal_topology"]["instances"][0]["topology"]["components"][0]["kind"] =
        "component".into();
    let error = read(off_link).unwrap_err();
    assert!(error.contains("no internal link"), "{error}");
}
