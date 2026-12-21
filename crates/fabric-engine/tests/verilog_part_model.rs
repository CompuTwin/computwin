#![cfg(feature = "verilog")]
use crate::phys;
use fabric_engine::model_store::{physical, MODEL_FILE};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::Path};

#[test]
fn explicit_model_labels_survive_source_removal_and_reject_forgery() {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/panels");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }

    let spec = dir.path().join("devices.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&spec).unwrap()).unwrap();
    for c in v["components"].as_array_mut().unwrap() {
        c["part_number"] = json!("PART-IDENTITY");
        c["part_model"] = json!("Different model label");
    }
    fs::write(&spec, serde_json::to_vec(&v).unwrap()).unwrap();
    let compiled = phys::build(&dir.path().join("design.v")).unwrap();
    let encoded_fabric = serde_json::to_value(&compiled.fabric).unwrap();
    for field in ["computes", "racks", "panels", "connectors"] {
        assert!(!encoded_fabric[field].as_array().unwrap().is_empty());
        for d in encoded_fabric[field].as_array().unwrap() {
            assert_eq!(d["part"]["model"], "Different model label");
            assert_eq!(d["part"]["part_number"], "PART-IDENTITY");
            assert_eq!(d["part"]["manufacturer"], "");
        }
    }
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    for c in serde_json::to_value(view).unwrap()["cables"]
        .as_array()
        .unwrap()
    {
        assert_eq!(c["part"]["model"], "Different model label");
    }
    drop(dir);
    let (_reopened, restored_flat) = compiled.reopen().unwrap();
    assert_eq!(
        serde_json::to_value(&restored_flat.fabric).unwrap(),
        encoded_fabric
    );
    for (id, binding) in &compiled.component_bindings {
        for label in [Value::Null, json!("OTHER")] {
            let copy = compiled.clone_archive();
            let db_path = copy.path().join(MODEL_FILE);
            {
                let db = Connection::open(&db_path).unwrap();
                let mut wrong = binding.clone();
                wrong["part_model"] = label.clone();
                db.execute(
                    "UPDATE component_binding SET value = ?1 WHERE id = ?2",
                    rusqlite::params![wrong.to_string(), id],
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
                "resealed forged part_model {id}"
            );
        }
    }
}
