//! Logical scopes require an explicit closed role and cannot own hardware facts.
use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};

fn document(role: &str) -> Value {
    json!({"format":"computwin.specifications.v1","components":[{
        "id":"scope.logical","revision":"1","kind":"topology_scope",
        "topology_scope":role,
        "source":{"title":"Configured logical scope","reference":"fixture","revision":"1"}
    }]})
}

#[test]
fn closed_authored_scope_roles_bind_without_hardware_capabilities() {
    for role in [
        "hypercube_node",
        "dragonfly_group",
        "torus_node",
        "torus_group",
    ] {
        let registry = SpecificationRegistry::from_json(&document(role).to_string()).unwrap();
        let bound = registry
            .bind("scope.logical", &Default::default(), &Default::default())
            .unwrap();
        assert_eq!(
            serde_json::to_value(&bound.specification).unwrap()["topology_scope"],
            role
        );
        assert!(bound.facts.is_empty());
        assert!(bound.modes.is_empty());
    }
}

#[test]
fn scopes_reject_missing_unknown_wrong_kind_roles_and_hardware_capabilities() {
    let good = document("hypercube_node");
    SpecificationRegistry::from_json(&good.to_string()).unwrap();
    let mut missing = good.clone();
    missing["components"][0]
        .as_object_mut()
        .unwrap()
        .remove("topology_scope");
    let error = SpecificationRegistry::from_json(&missing.to_string())
        .unwrap_err()
        .to_string();
    assert!(error.contains("topology_scope"), "{error}");
    for (key, value) in [
        ("kind", json!("row")),
        ("topology_scope", json!("unspecified")),
        (
            "facts",
            json!({"rack_units":{"value":{"literal":1},"unit":"rack_units"}}),
        ),
        (
            "interfaces",
            json!({"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p"]}}}),
        ),
        ("terminals", json!([{"id":"fake","modes":[]}])),
        ("pcie", json!({})),
        ("inventory_complete", json!(true)),
    ] {
        let mut bad = good.clone();
        bad["components"][0][key] = value;
        assert!(
            SpecificationRegistry::from_json(&bad.to_string()).is_err(),
            "accepted scope with {key}"
        );
    }
}
