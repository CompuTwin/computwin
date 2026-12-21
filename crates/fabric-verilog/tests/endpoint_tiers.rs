use fabric_verilog::specification::{HdlPort, PortDirection, SpecificationRegistry};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn document(tier: &str) -> Value {
    json!({"format":"computwin.specifications.v1","components":[{
        "id":"configured.router.v1","revision":"1","kind":"switch",
        "source":{"title":"Configured grouped-fabric router","reference":"fixture:router","revision":"1"},
        "switch_tier":tier,
        "interfaces":{"p":{"direction":"inout","granularity":"link",
            "binding":{"kind":"fixed","terminals":["p0"]}}},
        "terminals":[{"id":"p0","modes":["eth100"],"connector":"LcDuplex","logical_index":0}],
        "modes":[{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000_u64}}]
    }]})
}

#[test]
fn explicit_endpoint_switch_role_binds_without_relabeling_or_pin_inference() {
    let ports = BTreeMap::from([(
        "p".into(),
        HdlPort {
            direction: PortDirection::Inout,
            width: 1,
        },
    )]);
    let control = SpecificationRegistry::from_json(&document("leaf").to_string()).unwrap();
    control
        .bind("configured.router.v1", &ports, &BTreeMap::new())
        .unwrap();
    let registry = SpecificationRegistry::from_json(&document("endpoint").to_string()).unwrap();
    let bound = registry
        .bind("configured.router.v1", &ports, &BTreeMap::new())
        .unwrap();
    let encoded = serde_json::to_value(&bound.specification).unwrap();
    assert_eq!(encoded["switch_tier"], "endpoint");
    assert_eq!(encoded["terminals"][0]["id"], "p0");
    assert_eq!(encoded["interfaces"]["p"]["direction"], "inout");
    assert!(encoded["terminals"][0]["topology_direction"].is_null());
    let mut invalid = document("endpoint");
    invalid["components"][0]["kind"] = json!("computer");
    let error = SpecificationRegistry::from_json(&invalid.to_string())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("switch_tier requires switch kind"),
        "{error}"
    );
}
