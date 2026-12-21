use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};

fn document() -> Value {
    json!({"format":"computwin.specifications.v1","components":[{
        "id":"cooling.v1","revision":"1","kind":"rack_equipment",
        "rack_equipment":{"role":"cooling"},
        "source":{"title":"configured","reference":"fixture","revision":"1"},
        "part_number":"OPAQUE","part_model":"Authored model",
        "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}
    }]})
}

#[test]
fn passive_equipment_requires_typed_role_and_cannot_claim_network_capability() {
    let valid = document();
    SpecificationRegistry::from_json(&valid.to_string()).unwrap();
    for (field, value) in [
        ("rack_equipment", Value::Null),
        ("rack_equipment", json!({"role":"computer"})),
        ("kind", json!("rack")),
        (
            "facts",
            json!({"rack_units":{"value":{"literal":0},"unit":"rack_units"}}),
        ),
        ("facts", json!({})),
        (
            "facts",
            json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"},"gpu_count":{"value":{"literal":4},"unit":"count"}}),
        ),
        (
            "interfaces",
            json!({"port":{"direction":"inout","width":{"literal":1}}}),
        ),
        (
            "port_capacity_partitions",
            json!([{"id":"network","capacity_bps":800000000000u64,"slices":[]}]),
        ),
        ("switch_tier", json!("leaf")),
        ("part_model", json!(" ")),
    ] {
        let mut wrong = valid.clone();
        wrong["components"][0][field] = value;
        assert!(
            SpecificationRegistry::from_json(&wrong.to_string()).is_err(),
            "{field}"
        );
    }
    let mut power = valid;
    power["components"][0]["rack_equipment"]["role"] = json!("power");
    let registry = SpecificationRegistry::from_json(&power.to_string()).unwrap();
    let component = &registry.components["cooling.v1"];
    assert!(
        component.facts.power.is_none(),
        "role and model never imply watts"
    );
}

#[test]
fn otherwise_valid_electronic_interface_is_rejected_on_passive_equipment() {
    let mut configured = document();
    configured["components"][0]["interfaces"] = json!({"port":{
        "direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p0"]}
    }});
    configured["components"][0]["terminals"] =
        json!([{"id":"p0","logical_index":0,"modes":["eth"]}]);
    configured["components"][0]["modes"] =
        json!([{"id":"eth","protocol":"ethernet","rate_bps":{"literal":1000000000}}]);
    let mut computer = configured.clone();
    computer["components"][0]["kind"] = json!("computer");
    computer["components"][0]
        .as_object_mut()
        .unwrap()
        .remove("rack_equipment");
    SpecificationRegistry::from_json(&computer.to_string())
        .expect("valid electronic interface control");
    let error = SpecificationRegistry::from_json(&configured.to_string()).unwrap_err();
    assert!(error
        .to_string()
        .contains("passive rack equipment cannot own network"));
}
