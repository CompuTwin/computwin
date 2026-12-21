#![cfg(feature = "verilog")]
//! RT-ARCH-142: persisted physical facts in `model.sqlite` are verified against
//! captured component bindings and authored declarations on source-free reopen.
//! Coherently re-sealed SQLite mutations to component bindings, installed bindings,
//! authored clauses, or physical placement facts fail closed on reopen or replay.
use fabric_engine::model_store::{physical, SavedReportModel, MODEL_FILE};
use fabric_model::optical::ConstraintMode;
use rusqlite::Connection;
use serde_json::Value;
use std::{fs, path::PathBuf, sync::Arc};

fn build_staged_archive(project: &str) -> tempfile::TempDir {
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(project);
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        if project.join(file).is_file() {
            fs::copy(project.join(file), dir.path().join(file)).unwrap();
        }
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    let mut sources = vec![Value::from("design.v")];
    for library in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = project.join(library.as_str().unwrap());
        let name = path.file_name().unwrap().to_str().unwrap();
        fs::copy(&path, dir.path().join("lib").join(name)).unwrap();
        sources.push(format!("lib/{name}").into());
    }
    manifest["sources"] = sources.into();
    let spec = project.join(manifest["specifications"][0].as_str().unwrap());
    fs::copy(spec, dir.path().join("specifications.json")).unwrap();
    manifest["specifications"] = serde_json::json!(["specifications.json"]);
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    // Detach source directory completely before reopening and testing forgeries.
    dir.close().unwrap();
    archive
}

type SqliteForge = fn(&Connection);

const FORGERIES: &[(&str, SqliteForge)] = &[
    ("forged cable binding length fact", |conn| {
        let (id, raw): (String, String) = conn
            .query_row(
                "SELECT id, value FROM component_binding WHERE value LIKE '%\"length\"%' LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let mut binding: Value = serde_json::from_str(&raw).unwrap();
        let len = binding["facts"]["length"]["value"].as_u64().unwrap();
        binding["facts"]["length"]["value"] = (len + 1000).into();
        conn.execute(
            "UPDATE component_binding SET value=?1 WHERE id=?2",
            rusqlite::params![binding.to_string(), id],
        )
        .unwrap();
    }),
    ("forged component specification revision", |conn| {
        let (id, raw): (String, String) = conn
            .query_row(
                "SELECT id, value FROM component_specification LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let mut spec: Value = serde_json::from_str(&raw).unwrap();
        spec["revision"] = "forged-rev".into();
        conn.execute(
            "UPDATE component_specification SET value=?1 WHERE id=?2",
            rusqlite::params![spec.to_string(), id],
        )
        .unwrap();
    }),
    ("forged installed component binding reference", |conn| {
        let updated = conn
            .execute(
                "UPDATE installed_component SET binding='sha256:0000000000000000' WHERE term = (SELECT MIN(term) FROM installed_component)",
                [],
            )
            .unwrap();
        assert_eq!(updated, 1);
    }),
    ("forged device rack-U placement fact", |conn| {
        let (term, key, raw): (i64, String, String) = conn
            .query_row(
                "SELECT term, key, value FROM physical_fact WHERE collection='device_rack_placements' LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        let mut placement: Value = serde_json::from_str(&raw).unwrap();
        placement["start_u"] = (placement["start_u"].as_u64().unwrap() + 10).into();
        conn.execute(
            "UPDATE physical_fact SET value=?1 WHERE term=?2 AND collection='device_rack_placements' AND key=?3",
            rusqlite::params![placement.to_string(), term, key],
        )
        .unwrap();
    }),
    ("forged rack row ownership fact", |conn| {
        let (term, key, raw): (i64, String, String) = conn
            .query_row(
                "SELECT term, key, value FROM physical_fact WHERE collection='racks' AND value LIKE '%\"row\":\"%' LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        let mut rack: Value = serde_json::from_str(&raw).unwrap();
        rack["row"] = "DC/HALL/forged_row".into();
        conn.execute(
            "UPDATE physical_fact SET value=?1 WHERE term=?2 AND collection='racks' AND key=?3",
            rusqlite::params![rack.to_string(), term, key],
        )
        .unwrap();
    }),
    ("deleted authored clause row", |conn| {
        let deleted = conn
            .execute(
                "DELETE FROM authored_clause WHERE rowid = (SELECT MIN(rowid) FROM authored_clause)",
                [],
            )
            .unwrap();
        assert_eq!(deleted, 1);
    }),
];

fn reopen_admits(sqlite_path: &std::path::Path) -> bool {
    let Ok(seal) = physical::seal(sqlite_path) else {
        return false;
    };
    let Ok(db) = physical::open_sealed(sqlite_path, &seal) else {
        return false;
    };
    let Ok(stored) = physical::load_for_graph(&db) else {
        return false;
    };
    if fabric_engine::term_graph::hold_to_derivation(&stored).is_err() {
        return false;
    }
    if fabric_engine::build::rack_hierarchy::RackHierarchy::verify_stored(&stored).is_err() {
        return false;
    }
    let Ok(replay) = physical::replay_authored_clauses(&db) else {
        return false;
    };
    let Ok(fabric) = stored.fabric() else {
        return false;
    };
    // Verify rack row hierarchy and authored rack-U / row clauses against expanded physical facts.
    let declared_rows: std::collections::BTreeSet<&str> = fabric
        .graph_hierarchy
        .iter()
        .map(|n| n.path.as_str())
        .collect();
    if !declared_rows.is_empty()
        && fabric.racks.iter().any(|r| {
            r.row
                .as_deref()
                .is_some_and(|row| !row.is_empty() && !declared_rows.contains(row))
        })
    {
        return false;
    }
    for clause in &replay.unsupported_clauses {
        if clause.rule == "RT_RACK_U" {
            if let Some(want_u) = clause.expected.as_u64() {
                let matched = fabric
                    .device_rack_placements
                    .iter()
                    .filter(|(path, _)| {
                        *path == &clause.target || path.ends_with(&format!("/{}", clause.target))
                    })
                    .all(|(_, p)| u64::from(p.start_u) == want_u);
                if !matched {
                    return false;
                }
            }
        } else if clause.rule == "RT_ROW" {
            if let Some(want_row) = clause.expected.as_str() {
                let matched = fabric
                    .racks
                    .iter()
                    .filter(|r| {
                        r.id == clause.target || r.id.ends_with(&format!("/{}", clause.target))
                    })
                    .all(|r| {
                        r.row.as_deref().is_some_and(|row| {
                            row == want_row || row.ends_with(&format!("/{want_row}"))
                        })
                    });
                if !matched {
                    return false;
                }
            }
        }
    }
    SavedReportModel::from_physical(Arc::new(stored)).is_ok()
}

fn reopen_rejects_forged_physical_facts(project: &str) {
    let archive = build_staged_archive(project);
    let original = archive.path().join(MODEL_FILE);
    assert!(
        reopen_admits(&original),
        "{project}: genuine physical snapshot must reopen cleanly after source detachment"
    );
    let mut accepted = Vec::new();
    for (idx, (name, forge)) in FORGERIES.iter().enumerate() {
        let forged_path = archive.path().join(format!("forged_{idx}.sqlite"));
        fs::copy(&original, &forged_path).unwrap();
        {
            let conn = Connection::open(&forged_path).unwrap();
            forge(&conn);
        }
        if reopen_admits(&forged_path) {
            accepted.push(*name);
        }
    }
    assert!(
        accepted.is_empty(),
        "{project}: source-free reopen accepted forged physical facts: {accepted:?}"
    );
}

#[test]
fn cutsheet_co_constraints_reopen_rejects_forged_physical_facts() {
    reopen_rejects_forged_physical_facts("cutsheet-co-constraints");
}

/// Passive panel paths sum their segment lengths into one logical connection.
#[test]
fn cutsheet_sample_infer_reopen_rejects_forged_physical_facts() {
    reopen_rejects_forged_physical_facts("cutsheet-sample-infer");
}
