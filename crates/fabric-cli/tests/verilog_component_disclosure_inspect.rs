use crate::verilog_topology_scope_inspect::inspect;
use fabric_engine::model_store::{self, physical};
use std::fs;

#[test]
fn source_inspect_replays_bound_stand_ins_and_omissions() {
    let stage = tempfile::tempdir().unwrap();
    let original = crate::common::workspace_root().join("examples/designs/striped-planes");
    for input in [
        "design.v",
        "design.json",
        "specifications.json",
        "constraints-domains.tcl",
        "constraints-contract.tcl",
    ] {
        fs::copy(original.join(input), stage.path().join(input)).unwrap();
    }
    let design = stage.path().join("design.v");
    let manifest = stage.path().join("design.json");
    let (archive, seal, stored) = crate::common::build_physical_archive(&design);
    assert!(stored.instances > 1);

    let expected = crate::common::physical_archive_document(&stored);
    let facts = [("component_stand_ins", 32), ("component_omissions", 8)];
    for (field, count) in facts {
        assert_eq!(expected["fabric"][field].as_object().unwrap().len(), count);
    }
    inspect(&design, &expected);
    inspect(&manifest, &expected);
    crate::common::assert_source_anchor_rebuilds(&manifest, &seal);

    for (field, _) in facts {
        let forged_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(forged_dir.path().join("trust")).unwrap();
        let forged_db = forged_dir.path().join(model_store::MODEL_FILE);
        fs::copy(archive.path().join(model_store::MODEL_FILE), &forged_db).unwrap();
        let db = rusqlite::Connection::open(&forged_db).unwrap();
        let (term, key): (i64, String) = db
            .query_row(
                "select term, key from physical_fact where collection = ? limit 1",
                [field],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let changed = db
            .execute(
                "delete from physical_fact where term = ? and collection = ? and key = ?",
                rusqlite::params![term, field, key],
            )
            .unwrap();
        assert_eq!(changed, 1);
        drop(db);
        let forged_seal = physical::seal(&forged_db).unwrap();
        fs::write(
            forged_dir.path().join(model_store::SEAL_FILE),
            forged_seal.to_json().unwrap(),
        )
        .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let error =
            physical::rebuild_matching(&manifest, scratch.path(), Default::default(), &forged_seal)
                .unwrap_err();
        assert!(
            error.to_string().contains("not built from these sources"),
            "{error:#}"
        );
    }
}
