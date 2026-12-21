use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};
fn document() -> Value {
    json!({"format":"computwin.specifications.v1","components":[{
      "id":"service.owner","revision":"1","kind":"computer",
      "source":{"title":"Configured service test","reference":"fixture","revision":"1"},
      "service_resources":[
        {"id":"known","capacity":{"value":{"literal":800000000},"unit":"bytes_per_second"}},
        {"id":"unknown","capacity":{"value":{"unknown":"not specified"},"unit":"bytes_per_second"}}
      ]
    },{
      "id":"service.stage","revision":"1","kind":"service_link",
      "source":{"title":"Configured service test","reference":"fixture","revision":"1"},
      "interfaces":{
        "a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":false},
        "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":false}
      },"terminals":[{"id":"a","modes":[]},{"id":"b","modes":[]}],
      "service_link":{"scope":"device","from_terminal":"a","to_terminal":"b","medium":"memory","bidirectional":true,"resources":["known"]}
    }]})
}
#[test]
fn service_schema_keeps_unknown_quantities_and_rejects_physical_relation_claims() {
    let valid = document();
    SpecificationRegistry::from_json(&valid.to_string()).unwrap();
    for (pointer, value, diagnostic) in [
        (
            "/components/0/service_resources/0/capacity/unit",
            json!("bits_per_second"),
            "bytes_per_second",
        ),
        (
            "/components/0/service_resources/0/capacity/value/literal",
            json!(0),
            "positive",
        ),
        (
            "/components/0/service_resources/1/id",
            json!("known"),
            "duplicate",
        ),
        ("/components/0/kind", json!("cpu"), "explicit computer"),
        (
            "/components/1/service_link/to_terminal",
            json!("a"),
            "distinct exact terminals",
        ),
        (
            "/components/1/service_link/resources",
            json!(["known", "known"]),
            "duplicate",
        ),
        (
            "/components/1/interfaces/a/required",
            json!(true),
            "required occupancy",
        ),
        (
            "/components/1/service_link/scope",
            json!("fabric_transit"),
            "no authored medium",
        ),
        ("/components/1/kind", json!("internal_link"), "nonhardware"),
    ] {
        let mut changed = valid.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        let error = SpecificationRegistry::from_json(&changed.to_string())
            .unwrap_err()
            .to_string();
        assert!(error.contains(diagnostic), "{pointer}: {error}");
    }
    let mut transit = valid.clone();
    transit["components"][1]["service_link"]["scope"] = json!("fabric_transit");
    transit["components"][1]["service_link"]
        .as_object_mut()
        .unwrap()
        .remove("medium");
    SpecificationRegistry::from_json(&transit.to_string()).unwrap();
    for kind in ["computer", "switch", "datacenter"] {
        let mut owner = valid.clone();
        owner["components"][0]["kind"] = json!(kind);
        SpecificationRegistry::from_json(&owner.to_string()).unwrap();
    }
}

#[test]
fn configured_service_capacity_parameters_are_exact_positive_integers() {
    use fabric_verilog::specification::{ParameterValue, Unit};
    use std::collections::BTreeMap;
    let mut doc = document();
    doc["components"][0]["service_resources"][0]["capacity"]["value"] =
        json!({"parameter":"CAPACITY"});
    let registry = SpecificationRegistry::from_json(&doc.to_string()).unwrap();
    let bind = |value| {
        registry.bind(
            "service.owner",
            &BTreeMap::new(),
            &BTreeMap::from([("CAPACITY".into(), value)]),
        )
    };
    let known = bind(ParameterValue::Integer(800_000_000)).unwrap();
    assert_eq!(known.service_resources["known"].value, Some(800_000_000));
    assert_eq!(known.service_resources["known"].unit, Unit::BytesPerSecond);
    assert_eq!(known.service_resources["unknown"].value, None);
    for value in [
        ParameterValue::Integer(0),
        ParameterValue::Integer(-1),
        ParameterValue::String("800000000".into()),
    ] {
        assert!(bind(value).is_err());
    }
    assert!(registry
        .bind("service.owner", &BTreeMap::new(), &BTreeMap::new())
        .is_err());
}
