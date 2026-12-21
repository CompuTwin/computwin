#![cfg(feature = "verilog")]
use crate::phys;
use fabric_engine::model_store::{physical, MODEL_FILE};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::Path};

fn project() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/panels");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), directory.path().join(name)).unwrap();
    }

    directory
}

fn part(value: &Value, number: &str, quantity: u32) {
    assert_eq!(value["part_number"], number);
    assert_eq!(value["qty"], quantity);
    assert_eq!(value["manufacturer"], "");
    assert!(value["model"].is_null());
    assert!(value["vendor"].is_null());
    assert!(value["unit_price"].is_null());
}

#[test]
fn physical_assembly_identities_survive_source_removal_and_reject_forgery() {
    let directory = project();
    let input = directory.path().join("design.v");
    let control = phys::build(&input).unwrap();
    assert_eq!(control.fabric.panels.len(), 2);
    assert_eq!(control.fabric.connectors.len(), 18);

    let path = directory.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        let number = match component["kind"].as_str().unwrap() {
            "computer" => "COMPUTER-ID",
            "rack" => "RACK-ID",
            "cable" => "CABLE-ID",
            "panel" => {
                component["panel"]["modules"] = json!([{"part_number":"ADAPTER-ID", "quantity":3}]);
                "PANEL-ID"
            }
            _ => continue,
        };
        component["part_number"] = json!(number);
    }
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let compiled = phys::build(&input)
        .expect("explicit physical assembly identities must lower without inventing hardware");
    assert_eq!(compiled.fabric.connectors.len(), 18);
    assert_eq!(compiled.fabric.connections.len(), 3);
    let native = serde_json::to_value(&compiled.fabric).unwrap();
    part(&native["racks"][0]["part"], "RACK-ID", 1);
    for device in native["computes"].as_array().unwrap() {
        part(&device["part"], "COMPUTER-ID", 1);
    }
    for panel in native["panels"].as_array().unwrap() {
        part(&panel["part"], "PANEL-ID", 1);
        assert_eq!(panel["modules"].as_array().unwrap().len(), 1);
        part(&panel["modules"][0], "ADAPTER-ID", 3);
    }
    for connector in native["connectors"].as_array().unwrap() {
        part(&connector["part"], "CABLE-ID", 1);
    }
    let materialized =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    let view = serde_json::to_value(&materialized).unwrap();
    assert_eq!(view["cables"].as_array().unwrap().len(), 9);
    for cable in view["cables"].as_array().unwrap() {
        part(&cable["part"], "CABLE-ID", 1);
    }
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &materialized).is_empty());
    drop(directory);
    let (_reopened, restored) = compiled.reopen().unwrap();
    assert_eq!(serde_json::to_value(&restored.fabric).unwrap(), native);

    for (id, binding) in &compiled.component_bindings {
        let copy = compiled.clone_archive();
        {
            let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            let mut forged = binding.clone();
            forged["part_number"] = json!("OTHER");
            db.execute(
                "UPDATE component_binding SET value = ?1 WHERE id = ?2",
                rusqlite::params![forged.to_string(), id],
            )
            .unwrap();
        }
        assert!(
            physical::open_archive(copy.path()).is_err(),
            "unresealed {id}"
        );
        phys::reseal(copy.path());
        let (_seal, db) = physical::open_archive(copy.path()).unwrap();
        assert!(
            physical::load_primary(&db).is_err(),
            "resealed forged part_number {id}"
        );
    }
    for (spec_id, spec) in &compiled.component_specifications {
        if spec["kind"] != "panel" {
            continue;
        }
        for (pointer, changed) in [
            ("/panel/modules/0/quantity", json!(4)),
            ("/panel/modules/0/part_number", json!("OTHER")),
            ("/part_number", Value::Null),
        ] {
            let copy = compiled.clone_archive();
            {
                let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
                let mut forged = spec.clone();
                *forged.pointer_mut(pointer).unwrap() = changed;
                db.execute(
                    "UPDATE component_specification SET value = ?1 WHERE id = ?2",
                    rusqlite::params![forged.to_string(), spec_id],
                )
                .unwrap();
            }
            phys::reseal(copy.path());
            let (_seal, db) = physical::open_archive(copy.path()).unwrap();
            assert!(
                physical::load_primary(&db).is_err(),
                "resealed forged {spec_id} {pointer}"
            );
        }
    }
}
