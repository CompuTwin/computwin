#![cfg(feature = "verilog")]
//! Deterministic `model.sqlite` byte-identity, SHA-256 seal integrity, tamper rejection,
//! and strict `FabricDef` JSON codec preservation across native designs.
use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
use fabric_model::optical::ConstraintMode;
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn check_archive_determinism_and_seal(project: &str) {
    let entry = root().join(project).join("design.v");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let built1 = physical::build_archive(&entry, dir1.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|e| panic!("{project} first build failed: {e:#}"));
    let built2 = physical::build_archive(&entry, dir2.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|e| panic!("{project} second build failed: {e:#}"));

    let sqlite1 = fs::read(dir1.path().join(MODEL_FILE)).unwrap();
    let sqlite2 = fs::read(dir2.path().join(MODEL_FILE)).unwrap();
    assert!(
        sqlite1 == sqlite2,
        "{project}: repeated physical archive builds changed model.sqlite bytes"
    );
    let seal_bytes1 = fs::read(dir1.path().join(SEAL_FILE)).unwrap();
    let seal_bytes2 = fs::read(dir2.path().join(SEAL_FILE)).unwrap();
    assert_eq!(
        seal_bytes1, seal_bytes2,
        "{project}: repeated physical archive builds changed model.seal.json bytes"
    );
    assert_eq!(built1.seal, built2.seal);
    assert_eq!(
        built1.seal.sha256,
        format!("{:x}", Sha256::digest(&sqlite1)),
        "{project}: seal sha256 must bind exact model.sqlite bytes"
    );
    assert_eq!(
        built1.seal.model_id,
        format!("sha256:{}", built1.seal.sha256)
    );

    // Reopen and replay authored clauses against the sealed snapshot.
    let (reopened_seal, db) = physical::open_archive(dir1.path()).unwrap();
    assert_eq!(reopened_seal, built1.seal);
    let stored = physical::load_primary(&db).unwrap();
    assert!(stored.is_physical());
    physical::replay_authored_clauses(&db).unwrap();

    // rebuild_matching reproduces the exact sealed model_id.
    let dir3 = tempfile::tempdir().unwrap();
    let rebuilt_seal =
        physical::rebuild_matching(&entry, dir3.path(), ConstraintMode::Strict, &built1.seal)
            .unwrap();
    assert_eq!(rebuilt_seal, built1.seal);

    // Tampering fails closed: one flipped byte in model.sqlite breaks open_archive.
    let tampered_dir = tempfile::tempdir().unwrap();
    let mut flipped = sqlite1;
    let middle = flipped.len() / 2;
    flipped[middle] ^= 1;
    fs::write(tampered_dir.path().join(MODEL_FILE), &flipped).unwrap();
    fs::create_dir_all(tampered_dir.path().join("trust")).unwrap();
    fs::write(tampered_dir.path().join(SEAL_FILE), &seal_bytes1).unwrap();
    assert!(
        physical::open_archive(tampered_dir.path()).is_err(),
        "{project}: byte flip in model.sqlite must reject"
    );
}

#[test]
fn gb200_native_persistence_is_byte_identical() {
    check_archive_determinism_and_seal("examples/designs/gb200-ai-pod-960kw");
}

#[test]
fn cm5_native_persistence_is_byte_identical() {
    check_archive_determinism_and_seal("examples/designs/showcase-cm-5");
}

#[test]
#[ignore = "El Capitan physical snapshot byte identity: large build; run with --ignored"]
fn el_capitan_native_persistence_is_byte_identical() {
    check_archive_determinism_and_seal("examples/designs/showcase-el-capitan");
}

#[test]
fn resealed_sqlite_tamper_fails_closed_on_load_or_clause_replay() {
    let entry = root().join("examples/designs/showcase-cm-5/design.v");
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();
    let original = archive.path().join(MODEL_FILE);

    // 1. Corrupting snapshot format rejects even with a freshly recomputed seal.
    let bad_format = archive.path().join("bad_format.sqlite");
    fs::copy(&original, &bad_format).unwrap();
    {
        let conn = Connection::open(&bad_format).unwrap();
        conn.execute("UPDATE snapshot SET format='forged.v0'", [])
            .unwrap();
    }
    let bad_seal = physical::seal(&bad_format).unwrap();
    assert!(
        match physical::open_sealed(&bad_format, &bad_seal) {
            Err(_) => true,
            Ok(bad_db) => physical::load_primary(&bad_db).is_err(),
        },
        "corrupting snapshot format must fail closed"
    );

    // 2. Deleting an authored clause row rejects on clause replay even with a recomputed seal.
    let stripped_clause = archive.path().join("stripped_clause.sqlite");
    fs::copy(&original, &stripped_clause).unwrap();
    {
        let conn = Connection::open(&stripped_clause).unwrap();
        let deleted = conn
            .execute(
                "DELETE FROM authored_clause WHERE rowid = (SELECT MIN(rowid) FROM authored_clause)",
                [],
            )
            .unwrap();
        assert_eq!(deleted, 1);
    }
    let stripped_seal = physical::seal(&stripped_clause).unwrap();
    let stripped_db = physical::open_sealed(&stripped_clause, &stripped_seal).unwrap();
    assert!(
        physical::load_primary(&stripped_db).is_err()
            || physical::replay_authored_clauses(&stripped_db).is_err(),
        "deleting an authored clause row must fail closed"
    );
}

fn insert_at(value: &mut Value, pointer: &str, key: &str, inserted: Value) {
    value
        .pointer_mut(pointer)
        .and_then(Value::as_object_mut)
        .unwrap_or_else(|| panic!("no object at {pointer}"))
        .insert(key.into(), inserted);
}

fn load_fabric_json(project: &str) -> Value {
    let entry = root().join(project).join("design.v");
    let dir = tempfile::tempdir().unwrap();
    physical::build_archive(&entry, dir.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = physical::open_archive(dir.path()).unwrap();
    let fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
    serde_json::to_value(&fabric).unwrap()
}

/// RT-ARCH-764: keys inside persisted tagged enum variants (panel wiring,
/// obstacle shapes) must fail strict FabricDef decode like any other unknown key.
#[test]
fn strict_fabric_codec_rejects_unknown_keys_inside_enum_variants() {
    let context = fabric_model::codec::DocumentContext::new("physical_fabric", "1");
    for (project, array_pointer, key, inserted, extra) in [
        (
            "examples/designs/designer-shuffle",
            "/panels",
            "wiring",
            "back_connector",
            serde_json::json!("x"),
        ),
        (
            "examples/designs/facility-constraints",
            "/facility/obstacles",
            "shape",
            "radius_cm",
            serde_json::json!(5),
        ),
    ] {
        let mut fabric = load_fabric_json(project);
        fabric_model::codec::decode_json_value::<fabric_model::FabricDef>(fabric.clone(), context)
            .unwrap();
        let index = fabric
            .pointer(array_pointer)
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("no array at {array_pointer}"))
            .iter()
            .position(|row| {
                row[key]["type"]
                    .as_str()
                    .is_some_and(|kind| key != "shape" || kind == "circle")
            })
            .unwrap();
        let pointer = format!("{array_pointer}/{index}/{key}");
        insert_at(&mut fabric, &pointer, inserted, extra);
        assert!(
            fabric_model::codec::decode_json_value::<fabric_model::FabricDef>(fabric, context)
                .is_err(),
            "{project}: '{inserted}' inside {pointer} decoded without error"
        );
    }
}

/// RT-ARCH-764: for every distinct object shape in real expanded fabrics, an
/// inserted key is rejected or kept (map entries, opaque values); it never
/// silently disappears.
#[test]
fn persisted_fabrics_report_or_keep_every_inserted_key() {
    const KEY: &str = "zz_unknown_764";
    fn shapes(
        value: &Value,
        pointer: String,
        shape: String,
        seen: &mut std::collections::BTreeSet<String>,
        out: &mut Vec<String>,
    ) {
        match value {
            Value::Object(map) => {
                let keys: Vec<_> = map.keys().cloned().collect();
                if seen.insert(format!("{shape}{keys:?}")) {
                    out.push(pointer.clone());
                }
                for (key, child) in map {
                    let escaped = key.replace('~', "~0").replace('/', "~1");
                    shapes(
                        child,
                        format!("{pointer}/{escaped}"),
                        format!("{shape}/{escaped}"),
                        seen,
                        out,
                    );
                }
            }
            Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    shapes(
                        child,
                        format!("{pointer}/{index}"),
                        format!("{shape}/*"),
                        seen,
                        out,
                    );
                }
            }
            _ => {}
        }
    }
    let context = fabric_model::codec::DocumentContext::new("physical_fabric", "1");
    let mut dropped = Vec::new();
    for project in [
        "examples/designs/rack-to-chip",
        "examples/designs/designer-shuffle",
        "examples/designs/facility-constraints",
    ] {
        let fabric = load_fabric_json(project);
        fabric_model::codec::decode_json_value::<fabric_model::FabricDef>(fabric.clone(), context)
            .unwrap_or_else(|error| panic!("{project}: {error}"));
        let mut pointers = Vec::new();
        shapes(
            &fabric,
            String::new(),
            String::new(),
            &mut Default::default(),
            &mut pointers,
        );
        for pointer in pointers {
            let mut changed = fabric.clone();
            insert_at(&mut changed, &pointer, KEY, serde_json::json!(0));
            if let Ok(decoded) =
                fabric_model::codec::decode_json_value::<fabric_model::FabricDef>(changed, context)
            {
                let encoded = serde_json::to_value(decoded).unwrap();
                if encoded.pointer(&format!("{pointer}/{KEY}")).is_none() {
                    dropped.push(format!("{project}: {pointer}"));
                }
            }
        }
    }
    assert!(
        dropped.is_empty(),
        "inserted key silently dropped at {dropped:#?}"
    );
}
