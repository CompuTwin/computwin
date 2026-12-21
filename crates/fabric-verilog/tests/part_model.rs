use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};
fn document() -> Value {
    let mut v: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/verilog/panels/devices.json"
    ))
    .unwrap();
    for c in v["components"].as_array_mut().unwrap() {
        c["part_number"] = json!("OPAQUE-PART");
        c["part_model"] = json!("Separately configured model");
    }
    v
}
#[test]
fn explicit_part_models_require_identity_nonempty_label_and_physical_inventory() {
    let valid = document();
    SpecificationRegistry::from_json(&valid.to_string())
        .expect("explicit model label must be supported");
    for model in [json!(""), json!("  "), json!(3)] {
        let mut wrong = valid.clone();
        wrong["components"][0]["part_model"] = model;
        assert!(SpecificationRegistry::from_json(&wrong.to_string()).is_err());
    }
    let mut missing = valid.clone();
    missing["components"][0]
        .as_object_mut()
        .unwrap()
        .remove("part_number");
    assert!(SpecificationRegistry::from_json(&missing.to_string()).is_err());
    for kind in ["row", "gpu_package", "internal_link"] {
        let mut wrong = valid.clone();
        wrong["components"][3] = json!({"id":"unsupported.model","revision":"1","kind":kind,"source":{"title":"configured","reference":"fixture","revision":"1"},"part_number":"ID","part_model":"LABEL"});
        assert!(
            SpecificationRegistry::from_json(&wrong.to_string()).is_err(),
            "{kind}"
        );
    }
    let mut absent = valid;
    for c in absent["components"].as_array_mut().unwrap() {
        c.as_object_mut().unwrap().remove("part_model");
    }
    let parsed = SpecificationRegistry::from_json(&absent.to_string()).unwrap();
    assert!(!serde_json::to_string(&parsed.components)
        .unwrap()
        .contains("part_model"));
}
