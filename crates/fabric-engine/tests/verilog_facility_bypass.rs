#![cfg(feature = "verilog")]
//! The column-bypass step is covered with the other facility-evolution steps in
//! `verilog_facility_evolution` (RT-ARCH-809); this module keeps the strict native-only checks.
use crate::facility_source_oracle::{check, compile_path, copied};
use fabric_engine::model_store::physical;

#[test]
fn bypass_hall_persists_its_authored_pathways_source_free() {
    let dir = copied("03_column_bypass");
    let native = compile_path(&dir.path().join("design.v")).unwrap();
    check(&native);
    drop(dir);
    let (_seal, db) = physical::open_archive(native.archive_dir.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap().fabric().unwrap();
    for field in ["facility", "pathways", "route_policies"] {
        assert_eq!(
            serde_json::to_value(&reopened).unwrap()[field],
            serde_json::to_value(&native.fabric).unwrap()[field]
        );
    }
}
