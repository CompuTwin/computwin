//! Plane identity is an authored specification fact, never HDL spelling or order.
use fabric_verilog::specification::{ParameterValue, SpecificationRegistry, Unit};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn document(value: Value) -> Value {
    json!({"format":"computwin.specifications.v1","components":[{
        "id":"scope.plane","revision":"1","kind":"plane",
        "source":{"title":"Configured plane identity","reference":"fixture","revision":"1"},
        "facts":{"logical_plane_ordinal":{"value":value,"unit":"ordinal"}}
    }]})
}

#[test]
fn explicit_plane_ordinals_bind_exact_values_and_keep_unknown_distinct_from_zero() {
    let registry =
        SpecificationRegistry::from_json(&document(json!({"parameter":"IDENTITY"})).to_string())
            .unwrap();
    for ordinal in [0, 1, 17, u32::MAX as i64] {
        let bound = registry
            .bind(
                "scope.plane",
                &BTreeMap::new(),
                &BTreeMap::from([("IDENTITY".into(), ParameterValue::Integer(ordinal))]),
            )
            .unwrap();
        assert_eq!(
            bound.facts["logical_plane_ordinal"].value,
            Some(ordinal as u64)
        );
        assert_eq!(bound.facts["logical_plane_ordinal"].unit, Unit::Ordinal);
    }
    let registry =
        SpecificationRegistry::from_json(&document(json!({"unknown":"not authored"})).to_string())
            .unwrap();
    assert_eq!(
        registry
            .bind("scope.plane", &BTreeMap::new(), &BTreeMap::new())
            .unwrap()
            .facts["logical_plane_ordinal"]
            .value,
        None
    );
    let mut omitted = document(json!({"literal":0}));
    omitted["components"][0]
        .as_object_mut()
        .unwrap()
        .remove("facts");
    let registry = SpecificationRegistry::from_json(&omitted.to_string()).unwrap();
    assert!(!registry
        .bind("scope.plane", &BTreeMap::new(), &BTreeMap::new())
        .unwrap()
        .facts
        .contains_key("logical_plane_ordinal"));
}

#[test]
fn plane_ordinal_rejects_wrong_kind_unit_negative_range_and_conflicting_declarations() {
    for (pointer, value, diagnostic) in [
        (
            "/components/0/kind",
            json!("row"),
            "logical_plane_ordinal requires a plane",
        ),
        (
            "/components/0/facts/logical_plane_ordinal/unit",
            json!("count"),
            "requires unit Ordinal",
        ),
    ] {
        let mut bad = document(json!({"literal":0}));
        *bad.pointer_mut(pointer).unwrap() = value;
        let error = SpecificationRegistry::from_json(&bad.to_string())
            .unwrap_err()
            .to_string();
        assert!(error.contains(diagnostic), "{error}");
    }
    let registry =
        SpecificationRegistry::from_json(&document(json!({"parameter":"IDENTITY"})).to_string())
            .unwrap();
    for value in [
        ParameterValue::Integer(-1),
        ParameterValue::Integer(u32::MAX as i64 + 1),
        ParameterValue::String("0".into()),
    ] {
        let error = registry
            .bind(
                "scope.plane",
                &BTreeMap::new(),
                &BTreeMap::from([("IDENTITY".into(), value)]),
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("logical_plane_ordinal"), "{error}");
    }
    assert!(registry
        .bind("scope.plane", &BTreeMap::new(), &BTreeMap::new())
        .unwrap_err()
        .to_string()
        .contains("missing declared HDL parameter IDENTITY"));
    let valid = document(json!({"literal":0}));
    let conflicting = valid.to_string().replace(
        "\"facts\":{",
        "\"facts\":{\"logical_plane_ordinal\":{\"value\":{\"literal\":1},\"unit\":\"ordinal\"},",
    );
    let error = SpecificationRegistry::from_json(&conflicting)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("duplicate field") && error.contains("logical_plane_ordinal"),
        "{error}"
    );
    let mut conflict = valid;
    let mut second = conflict["components"][0].clone();
    second["facts"]["logical_plane_ordinal"]["value"] = json!({"literal":1});
    conflict["components"].as_array_mut().unwrap().push(second);
    assert!(SpecificationRegistry::from_json(&conflict.to_string())
        .unwrap_err()
        .to_string()
        .contains("duplicate"));
}
