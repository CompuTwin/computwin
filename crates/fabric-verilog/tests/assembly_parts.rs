use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};

fn document() -> Value {
    let mut value: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/verilog/panels/devices.json"
    ))
    .unwrap();
    for component in value["components"].as_array_mut().unwrap() {
        component["part_number"] = json!("OPAQUE-ID");
        if component["kind"] == "panel" {
            component["panel"]["modules"] = json!([
                {"part_number":"ADAPTER-ID", "quantity":3}
            ]);
        }
    }
    value
}

#[test]
fn explicit_parts_and_panel_modules_require_valid_identities_and_quantities() {
    let valid = document();
    SpecificationRegistry::from_json(&valid.to_string()).unwrap();
    for (pointer, invalid) in [
        ("/components/0/part_number", json!(" ")),
        ("/components/1/part_number", json!("")),
        ("/components/2/part_number", json!("")),
        ("/components/3/part_number", json!("")),
        ("/components/2/panel/modules/0/part_number", json!(" ")),
        ("/components/2/panel/modules/0/quantity", json!(0)),
        ("/components/2/panel/modules/0/quantity", json!(-1)),
        ("/components/2/panel/modules/0/quantity", json!(1.5)),
        (
            "/components/2/panel/modules/0/quantity",
            json!(4294967296_u64),
        ),
    ] {
        let mut changed = valid.clone();
        *changed.pointer_mut(pointer).unwrap() = invalid;
        assert!(
            SpecificationRegistry::from_json(&changed.to_string()).is_err(),
            "{pointer}"
        );
    }
    let mut facility = valid.clone();
    facility["components"][3]["kind"] = json!("row");
    facility["components"][3]
        .as_object_mut()
        .unwrap()
        .remove("facts");
    let error = SpecificationRegistry::from_json(&facility.to_string())
        .unwrap_err()
        .to_string();
    assert!(error.contains("facility scope"), "{error}");
    facility["components"][3]
        .as_object_mut()
        .unwrap()
        .remove("part_number");
    SpecificationRegistry::from_json(&facility.to_string()).unwrap();
}
