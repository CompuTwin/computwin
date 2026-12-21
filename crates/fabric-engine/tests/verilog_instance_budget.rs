#![cfg(feature = "verilog")]

use std::{fs, path::Path};

#[test]
fn normalized_build_reopens_without_an_instance_budget_or_flat_expansion() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct/design.v");
    let original = fabric_engine::model_store::flat_expansions_on_this_thread();
    let dir = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &fixture,
        dir.path(),
        Default::default(),
        false,
    )
    .unwrap();
    assert_eq!(built.checks.instances, 3);
    let db_path = dir.path().join("model.sqlite");
    let (_, db) = fabric_engine::model_store::physical::open_archive(dir.path()).unwrap();
    assert_eq!(
        fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .instances,
        3
    );
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        original
    );
    let count: i64 = db
        .query_row(
            "SELECT count(*) FROM assessment WHERE name='expansion_budget'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    drop(db);
    let connection = rusqlite::Connection::open(&db_path).unwrap();
    connection
        .execute("INSERT INTO assessment VALUES ('expansion_budget','1')", [])
        .unwrap();
    drop(connection);
    assert!(fabric_engine::model_store::physical::open_sealed(&db_path, &built.seal).is_err());

    let manifest = fixture.with_file_name("design.json");
    let mut source: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    source["resource_budgets"] = serde_json::json!({"elaboration_instances": 1});
    let temp = tempfile::tempdir().unwrap();
    for name in ["design.v", "devices.json"] {
        fs::copy(fixture.with_file_name(name), temp.path().join(name)).unwrap();
    }
    fs::write(temp.path().join("design.json"), source.to_string()).unwrap();
    let archive = tempfile::tempdir().unwrap();
    let error = match fabric_engine::model_store::physical::build_archive(
        &temp.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    ) {
        Ok(_) => panic!("unknown resource_budgets field must be rejected"),
        Err(error) => error,
    };
    assert!(
        format!("{error:#}").contains("unknown field `elaboration_instances`"),
        "{error:#}"
    );
    let manifest = temp.path().join("design.json");
    let digest = fabric_verilog::project::digest(&manifest).unwrap().sha256;
    let captured = fabric_verilog::project::Project::load_for_replay(&manifest, &digest).unwrap();
    captured.verify_configuration().unwrap();
    fs::write(&manifest, serde_json::to_vec_pretty(&source).unwrap()).unwrap();
    assert!(captured.verify_configuration().is_err());
    assert!(fabric_verilog::project::Project::load_for_replay(&manifest, &digest).is_err());
}
