#![cfg(feature = "verilog")]
//! RT-ARCH-346: persisted physical snapshots and parameter bindings are anchored to
//! their authored source. A coherently re-hashed forgery of a bound value is not
//! admitted against sources; the snapshot without source verification opens only as
//! `diagnostic_only`.
use crate::component_bindings;
use crate::phys::{self, PhysicalTestBuild};
use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
use fabric_model::format_id::SystemModelFormat;
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};
use std::{fs, path::Path};

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    for (id, kind, fact) in [
        ("scope.row", "row", None),
        (
            "scope.plane",
            "plane",
            Some(json!({"parameter":"IDENTITY"})),
        ),
        (
            "scope.unknown",
            "plane",
            Some(json!({"unknown":"not authored"})),
        ),
        ("scope.absent", "plane", None),
    ] {
        let mut spec = json!({"id":id,"kind":kind,"revision":"1","source":{"title":"Configured plane identity","reference":"fixture","revision":"1"}});
        if let Some(value) = fact {
            spec["facts"] = json!({"logical_plane_ordinal":{"value":value,"unit":"ordinal"}});
        }
        specs["components"].as_array_mut().unwrap().push(spec);
    }
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"]})
            .to_string(),
    )
    .unwrap();
    let source = fs::read_to_string(fixture.join("design.v"))
        .unwrap()
        .replace("module design;", "module payload;");
    fs::write(
        dir.path().join("design.v"),
        format!(
            r#"{source}
(* rt_spec="scope.plane" *) module plane #(parameter IDENTITY=0); payload endpoints(); endmodule
(* rt_spec="scope.unknown" *) module unknown; endmodule
(* rt_spec="scope.absent" *) module absent; endmodule
(* rt_spec="scope.row" *) module group;
  plane #(.IDENTITY(1)) alpha(); plane #(.IDENTITY(0)) omega();
endmodule
module design; group leaf_scope(); group upper_scope(); unknown plane_77(); absent plane_88(); endmodule
"#
        ),
    )
    .unwrap();
    dir
}

fn pristine(dir: &Path) -> PhysicalTestBuild {
    phys::build(&dir.join("design.v")).unwrap()
}

/// Coherently forge omega's bound ordinal from authored IDENTITY(0) to 2 in a
/// cloned SQLite physical archive, updating its SHA-256 complete-binding ID and
/// resealing the archive.
fn forge_omega_ordinal(
    good: &PhysicalTestBuild,
) -> (tempfile::TempDir, fabric_engine::model_store::Seal) {
    let copy = good.clone_archive();
    let old_id = good.component_ids["leaf_scope/omega"].clone();
    let spec = &good.component_specifications["scope.plane"];
    let mut forged_binding = good.component_bindings[&old_id].clone();
    forged_binding["facts"]["logical_plane_ordinal"]["value"] = json!(2);
    let new_id = component_bindings::binding_id(spec, &forged_binding);
    assert_ne!(old_id, new_id);

    {
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "UPDATE component_binding SET id = ?1, value = ?2 WHERE id = ?3",
            rusqlite::params![new_id, forged_binding.to_string(), old_id],
        )
        .unwrap();
        db.execute(
            "UPDATE installed_component SET binding = ?1 WHERE binding = ?2",
            rusqlite::params![new_id, old_id],
        )
        .unwrap();
        let mut stmt = db
            .prepare(
                "SELECT term, key, value FROM physical_fact WHERE collection = 'graph_hierarchy'",
            )
            .unwrap();
        let rows: Vec<(u32, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        drop(stmt);
        for (term, key, val_str) in rows {
            let mut val: Value = serde_json::from_str(&val_str).unwrap();
            if val.get("logical_plane_ordinal") == Some(&json!(0)) {
                val["logical_plane_ordinal"] = json!(2);
                db.execute(
                    "UPDATE physical_fact SET value = ?1 WHERE term = ?2 AND collection = 'graph_hierarchy' AND key = ?3",
                    rusqlite::params![val.to_string(), term, key],
                )
                .unwrap();
            }
        }
    }
    let seal = phys::reseal(copy.path());
    (copy, seal)
}

#[test]
fn coherently_rehashed_binding_forgery_is_not_admitted() {
    let dir = project();
    let good = pristine(dir.path());
    let entry = dir.path().join("design.v");
    let (forged_dir, forged_seal) = forge_omega_ordinal(&good);

    // Source-free diagnostic reopen still reads the resealed snapshot as diagnostic_only.
    let (opened_seal, db) = physical::open_archive(forged_dir.path()).unwrap();
    assert_eq!(opened_seal.evidence_level, "diagnostic_only");
    let stored = physical::load_for_graph(&db).unwrap();
    let flat = stored.flat_view().unwrap();
    assert_eq!(
        flat.fabric
            .graph_hierarchy
            .iter()
            .find(|n| n.path == "leaf_scope/omega")
            .unwrap()
            .logical_plane_ordinal,
        Some(2)
    );

    // Source-anchored admission rejects the coherently rehashed forgery.
    let rebuild_dir = tempfile::tempdir().unwrap();
    let err = physical::rebuild_matching_with(
        &entry,
        rebuild_dir.path(),
        ConstraintMode::Strict,
        &forged_seal,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("the model was not built from these sources"),
        "{err:#}"
    );
}

#[test]
fn pristine_anchored_model_is_admitted_and_still_reopens_source_free() {
    let dir = project();
    let good = pristine(dir.path());
    let entry = dir.path().join("design.v");
    assert_eq!(good.seal.model_format, SystemModelFormat::Physical);
    let rebuild_dir = tempfile::tempdir().unwrap();
    let matched = physical::rebuild_matching_with(
        &entry,
        rebuild_dir.path(),
        ConstraintMode::Strict,
        &good.seal,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(matched, good.seal);

    fs::remove_dir_all(dir.path()).unwrap();
    let (_stored, flat) = good.reopen().unwrap();
    assert_eq!(flat.components.len(), good.components.len());
}

#[test]
fn unanchored_model_is_a_diagnostic_and_is_never_admitted() {
    let dir = project();
    let good = pristine(dir.path());
    assert_eq!(good.seal.evidence_level, "diagnostic_only");

    // A snapshot whose seal is missing cannot be opened.
    let stripped = good.clone_archive();
    fs::remove_file(stripped.path().join(SEAL_FILE)).unwrap();
    assert!(physical::open_archive(stripped.path()).is_err());

    // Claiming non-diagnostic evidence_level in the seal is rejected on open.
    let elevated = good.clone_archive();
    let mut seal_json: Value =
        serde_json::from_slice(&fs::read(elevated.path().join(SEAL_FILE)).unwrap()).unwrap();
    seal_json["evidence_level"] = json!("admitted");
    fs::write(elevated.path().join(SEAL_FILE), seal_json.to_string()).unwrap();
    let err = match physical::open_archive(elevated.path()) {
        Ok(_) => panic!("elevated evidence_level must be rejected"),
        Err(e) => format!("{e:#}"),
    };
    assert!(
        err.contains("the seal evidence level differs from the model"),
        "{err}"
    );
}

/// One format: `computwin.physical-snapshot.v1` is read; any other snapshot format token is
/// rejected with `unsupported physical snapshot format`.
#[test]
fn binding_anchor_v1_is_read_and_any_other_encoding_is_rejected_with_the_common_message() {
    let dir = project();
    let good = pristine(dir.path());
    assert_eq!(physical::FORMAT, "computwin.physical-snapshot.v1");
    for encoding in [
        "computwin.physical-snapshot.v2",
        "computwin.physical-snapshot.v0",
        "racktwin.physical-snapshot.v1",
        "",
    ] {
        let copy = good.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            db.execute("UPDATE snapshot SET format = ?1", [encoding])
                .unwrap();
        }
        phys::reseal(copy.path());
        let error = match physical::open_archive(copy.path()) {
            Ok(_) => panic!("{encoding:?} must not open"),
            Err(e) => format!("{e:#}"),
        };
        assert!(
            error.contains(&format!("unsupported physical snapshot format: {encoding}")),
            "{encoding:?}: {error}"
        );
    }
}

/// RT-ARCH-775: the physical seal and complete-binding IDs are SHA-256 digests over
/// exact snapshot bytes and canonical JSON binding sections.
#[test]
fn anchor_digests_are_sha256_of_strict_canonical_sections() {
    use sha2::{Digest, Sha256};
    let dir = project();
    let good = pristine(dir.path());

    let sqlite_bytes = fs::read(good.archive_dir.path().join(MODEL_FILE)).unwrap();
    let expected_sha = format!("{:x}", Sha256::digest(&sqlite_bytes));
    assert_eq!(good.seal.sha256, expected_sha);
    assert_eq!(good.seal.model_id, format!("sha256:{expected_sha}"));

    for (id, binding) in &good.component_bindings {
        let spec_id = binding["specification_id"].as_str().unwrap();
        let spec = &good.component_specifications[spec_id];
        assert_eq!(id, &component_bindings::binding_id(spec, binding));
    }

    assert!(!good.stored.sources.is_empty());
    for src in &good.stored.sources {
        let disk_bytes = fs::read(dir.path().join(&src.path)).unwrap();
        assert_eq!(src.sha256, format!("{:x}", Sha256::digest(&disk_bytes)));
    }
}

#[test]
fn anchor_digests_cover_the_inputs_and_the_persisted_bindings() {
    let dir = project();
    let good = pristine(dir.path());

    for field in ["sha256", "model_id"] {
        let copy = good.clone_archive();
        let mut seal_json: Value =
            serde_json::from_slice(&fs::read(copy.path().join(SEAL_FILE)).unwrap()).unwrap();
        seal_json[field] = json!("sha256:00");
        fs::write(copy.path().join(SEAL_FILE), seal_json.to_string()).unwrap();
        assert!(physical::open_archive(copy.path()).is_err(), "{field}");
    }

    // Editing a persisted binding in model.sqlite without refreshing its complete-binding ID
    // is caught by load_primary without needing any source files.
    let copy = good.clone_archive();
    let omega_id = good.component_ids["leaf_scope/omega"].clone();
    {
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let mut forged_binding = good.component_bindings[&omega_id].clone();
        forged_binding["facts"]["logical_plane_ordinal"]["value"] = json!(99);
        db.execute(
            "UPDATE component_binding SET value = ?1 WHERE id = ?2",
            rusqlite::params![forged_binding.to_string(), omega_id],
        )
        .unwrap();
    }
    phys::reseal(copy.path());
    let (_seal, db) = physical::open_archive(copy.path()).unwrap();
    let err = format!("{:#}", physical::load_primary(&db).unwrap_err());
    assert!(err.contains("component binding identity"), "{err}");
}

#[test]
fn changed_source_bytes_fail_even_when_bindings_are_unchanged() {
    let dir = project();
    let good = pristine(dir.path());
    let path = dir.path().join("design.v");
    let mut source = fs::read_to_string(&path).unwrap();
    source.push_str("\n// comment-only edit: same bindings, different bytes\n");
    fs::write(&path, source).unwrap();
    let rebuild_dir = tempfile::tempdir().unwrap();
    let err = physical::rebuild_matching_with(
        &path,
        rebuild_dir.path(),
        ConstraintMode::Strict,
        &good.seal,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("the model was not built from these sources"),
        "{err:#}"
    );
}

#[test]
fn changed_authored_parameter_fails_closed() {
    let dir = project();
    let good = pristine(dir.path());
    let path = dir.path().join("design.v");
    let source = fs::read_to_string(&path).unwrap().replace(
        "plane #(.IDENTITY(0)) omega()",
        "plane #(.IDENTITY(3)) omega()",
    );
    fs::write(&path, source).unwrap();
    let rebuild_dir = tempfile::tempdir().unwrap();
    assert!(physical::rebuild_matching(
        &path,
        rebuild_dir.path(),
        ConstraintMode::Strict,
        &good.seal
    )
    .is_err());
}

/// RT-ARCH-771: a declared input that is gone at admission time (an HDL
/// source or a specification file) makes rebuild_matching fail naming the missing file.
#[test]
fn missing_declared_inputs_make_reelaboration_unavailable() {
    for removed in ["devices.json", "design.v"] {
        let dir = project();
        let good = pristine(dir.path());
        fs::remove_file(dir.path().join(removed)).unwrap();
        let rebuild_dir = tempfile::tempdir().unwrap();
        let err = physical::rebuild_matching(
            &dir.path().join("design.json"),
            rebuild_dir.path(),
            ConstraintMode::Strict,
            &good.seal,
        )
        .unwrap_err();
        let reason = format!("{err:#}");
        assert!(reason.contains(removed), "{removed}: {reason}");
    }
}
