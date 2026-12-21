//! A module tray is an ordinary designer-authored `tray` specification that states a height and
//! how many modules it holds side by side (RT-ARCH-814 step 4b.3g, decision 28).
use fabric_verilog::specification::{ComponentKind, SpecificationRegistry};
use serde_json::{json, Value};

fn document() -> Value {
    json!({"format":"computwin.specifications.v1","components":[{
        "id":"tray_1u4.v1","revision":"1","kind":"tray",
        "source":{"title":"Configured shuffle tray","reference":"fixture","revision":"1"},
        "facts":{
            "rack_units":{"value":{"literal":1},"unit":"rack_units"},
            "module_positions":{"value":{"literal":4},"unit":"count"}
        }
    }]})
}

fn refused(edit: impl Fn(&mut Value)) -> String {
    let mut wrong = document();
    edit(&mut wrong["components"][0]);
    SpecificationRegistry::from_json(&wrong.to_string())
        .unwrap_err()
        .to_string()
}

#[test]
fn a_tray_states_its_height_and_its_module_positions() {
    let registry = SpecificationRegistry::from_json(&document().to_string()).unwrap();
    let tray = &registry.components["tray_1u4.v1"];
    assert_eq!(tray.kind, ComponentKind::Tray);
    assert_eq!(
        tray.facts.module_positions.as_ref().map(|q| &q.value),
        Some(&serde_json::from_value(json!({"literal": 4})).unwrap())
    );
    // The facts are plain facts, so a designer parameterises them like any other.
    let mut by_parameter = document();
    by_parameter["components"][0]["facts"]["module_positions"] =
        json!({"value":{"parameter":"POSITIONS"},"unit":"count"});
    SpecificationRegistry::from_json(&by_parameter.to_string()).unwrap();
    // A plain tray (containment only) states neither, as before.
    let mut plain = document();
    plain["components"][0]["facts"] = json!({});
    SpecificationRegistry::from_json(&plain.to_string()).unwrap();
}

#[test]
fn a_tray_still_declares_no_terminals_and_no_other_fact() {
    let error = refused(|c| {
        c["facts"]["power"] = json!({"value":{"literal":5},"unit":"milliwatts"});
    });
    assert!(
        error.contains("facility scope cannot own physical facts"),
        "{error}"
    );
    let error = refused(|c| {
        c["terminals"] = json!([{"id":"p0","logical_index":0,"modes":["eth"]}]);
    });
    assert!(error.contains("facility scope cannot own"), "{error}");
}

#[test]
fn module_positions_belong_to_a_tray_with_a_positive_height() {
    // Only a tray may state it.
    let error = refused(|c| c["kind"] = json!("rack"));
    assert!(
        error.contains("module_positions requires a tray"),
        "{error}"
    );
    // A module tray is rack inventory, so it states its height.
    let error = refused(|c| {
        c["facts"].as_object_mut().unwrap().remove("rack_units");
    });
    assert!(
        error.contains("module tray requires positive rack_units"),
        "{error}"
    );
    for fact in ["rack_units", "module_positions"] {
        let unit = if fact == "rack_units" {
            "rack_units"
        } else {
            "count"
        };
        let error = refused(|c| c["facts"][fact] = json!({"value":{"literal":0},"unit":unit}));
        assert!(
            error.contains(&format!("tray fact {fact} must be positive")),
            "{error}"
        );
    }
}

#[test]
fn a_module_tray_is_not_passive_rack_equipment() {
    // The role exists in the model for the tray's inventory row, never as an authored role.
    let mut equipment = document();
    equipment["components"][0]["kind"] = json!("rack_equipment");
    equipment["components"][0]["rack_equipment"] = json!({"role":"module_tray"});
    equipment["components"][0]["facts"] =
        json!({"rack_units":{"value":{"literal":1},"unit":"rack_units"}});
    let error = SpecificationRegistry::from_json(&equipment.to_string())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("module tray is a tray specification"),
        "{error}"
    );
}
