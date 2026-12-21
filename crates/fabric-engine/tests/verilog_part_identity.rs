#![cfg(feature = "verilog")]
use serde_json::json;
#[test]
fn authored_device_part_survives_native_materialization_and_trust() {
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.join(file), dir.path().join(file)).unwrap();
    }
    let path = dir.path().join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        if component["kind"] == "computer" {
            component["part_number"] = json!("CONFIGURED-PART-EXACT");
        }
    }
    std::fs::write(&path, specs.to_string()).unwrap();
    let compiled = crate::phys::build(&dir.path().join("design.v"))
        .expect("exact authored BOM identity must survive native compilation");
    for compute in &compiled.fabric.computes {
        let part = compute.part.as_ref().unwrap();
        assert_eq!(part.part_number, "CONFIGURED-PART-EXACT");
        assert!(part.manufacturer.is_empty() && part.model.is_none() && part.unit_price.is_none());
        assert_eq!(part.qty, 1);
    }
    let copy = compiled.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let changed = db
            .execute(
                "UPDATE component_specification SET value = replace(value, 'CONFIGURED-PART-EXACT', 'OTHER-PART') WHERE value LIKE '%CONFIGURED-PART-EXACT%'",
                [],
            )
            .unwrap();
        assert!(changed > 0);
    }
    assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());

    let (_stored, restored) = compiled.reopen().unwrap();
    assert_eq!(
        restored.fabric.computes[0]
            .part
            .as_ref()
            .unwrap()
            .part_number,
        "CONFIGURED-PART-EXACT"
    );
    compiled.assert_round_trip();
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &view).is_empty());
    for mutation in [None, Some("OTHER-PART")] {
        let mut wrong = view.clone();
        match mutation {
            None => wrong.devices[0].part = None,
            Some(name) => wrong.devices[0].part.as_mut().unwrap().part_number = name.into(),
        }
        assert!(!fabric_trust::validate_materialized(&compiled.fabric, &wrong).is_empty());
    }
    for component in specs["components"].as_array_mut().unwrap() {
        if component["kind"] == "computer" {
            component["part_number"] = json!(" ");
        }
    }
    std::fs::write(&path, specs.to_string()).unwrap();
    assert!(crate::phys::build(&dir.path().join("design.v")).is_err());
}
