use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};

fn specs() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/verilog/binary-cable-shuffle/devices.json"
    ))
    .unwrap()
}

#[test]
fn fixed_complete_mpo8_position_map_is_admitted() {
    SpecificationRegistry::from_json(&specs().to_string()).unwrap();
}

#[test]
fn invalid_binary_maps_fail_at_specification_admission() {
    for case in [
        "version",
        "partial",
        "duplicate",
        "out_of_range",
        "wrong_face",
        "split_pair",
        "polarity",
        "profile",
        "assembly",
        "noncable",
        "unknown_field",
    ] {
        let mut value = specs();
        let part = &mut value["components"][1];
        match case {
            "version" => part["cable"]["position_map"]["schema_version"] = json!(2),
            "partial" => {
                part["cable"]["position_map"]["strands"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }
            "duplicate" => part["cable"]["position_map"]["strands"][1]["b"]["position"] = json!(1),
            "out_of_range" => {
                part["cable"]["position_map"]["strands"][0]["b"]["position"] = json!(8)
            }
            "wrong_face" => {
                part["cable"]["position_map"]["strands"][0]["a"]["terminal"] = json!("missing")
            }
            "split_pair" => {
                part["cable"]["position_map"]["strands"][4]["b"]["position"] = json!(6);
                part["cable"]["position_map"]["strands"][5]["b"]["position"] = json!(5);
            }
            "polarity" => {
                part["cable"]["position_map"]["strands"][0]["b"]["position"] = json!(5);
                part["cable"]["position_map"]["strands"][4]["b"]["position"] = json!(1);
            }
            "profile" => {
                for terminal in part["terminals"].as_array_mut().unwrap() {
                    terminal["connector"] = json!("Mpo12");
                }
            }
            "assembly" => part["cable"]["assembly"] = json!({"strands":[]}),
            "noncable" => part["kind"] = json!("assembly"),
            "unknown_field" => part["cable"]["position_map"]["polarity"] = json!("invented"),
            _ => unreachable!(),
        }
        assert!(
            SpecificationRegistry::from_json(&value.to_string()).is_err(),
            "{case}"
        );
    }
}
