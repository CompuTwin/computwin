#![cfg(feature = "verilog")]
//! RT343: moving a checkout must not change construction artifacts or model bytes.
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path};

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let output = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &output);
        } else {
            fs::copy(entry.path(), output).unwrap();
        }
    }
}

fn differences(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                match (a.get(key), b.get(key)) {
                    (Some(a), Some(b)) => differences(&format!("{path}/{key}"), a, b, out),
                    _ => out.push(format!("{path}/{key}: missing field")),
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                differences(&format!("{path}/{i}"), a, b, out);
            }
        }
        _ if a != b => out.push(format!("{path}: {a} != {b}")),
        _ => {}
    }
}

fn assert_checkout_independent(project: &str) {
    use fabric_engine::model_store::{self, physical};
    use fabric_model::optical::ConstraintMode;

    assert!(
        !project.is_empty()
            && project
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte)),
        "select a single native project directory name"
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let temp = tempfile::tempdir().unwrap();
    let mut outputs = Vec::new();
    for name in ["checkout-a", "different-parent/checkout-b"] {
        let checkout = temp.path().join(name);
        // Include generation-lock inputs and shared authoring closures too.
        // Designer code is captured as data; compilation must not execute it.
        for directory in [
            "examples",
            "libraries",
            "specifications",
            "scripts",
            "tools",
        ] {
            copy_tree(&root.join(directory), &checkout.join(directory));
        }
        let archive = tempfile::tempdir().unwrap();
        let entry = checkout.join(format!("examples/designs/{project}/design.json"));
        let built = physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .expect("relocated authored project must compile");
        fs::remove_dir_all(&checkout).unwrap();

        let (_, db) = physical::open_archive(archive.path()).unwrap();
        let stored = physical::load_primary(&db).unwrap();
        let fabric = stored.fabric().unwrap();
        let view = serde_json::to_value(
            fabric_engine::materialization::materialize(
                &fabric,
                fabric_model::MaterializeDefaults::default(),
            )
            .unwrap(),
        )
        .unwrap();
        let base = serde_json::to_value(
            fabric_engine::materialization::materialize_base_only(&fabric).unwrap(),
        )
        .unwrap();
        let fabric_json = serde_json::to_value(&fabric).unwrap();
        let sqlite_bytes = fs::read(archive.path().join(model_store::MODEL_FILE)).unwrap();
        outputs.push((view, base, fabric_json, built.seal, sqlite_bytes));
    }
    assert_eq!(outputs[0].3, outputs[1].3, "relocated seals must match");
    assert_eq!(
        outputs[0].4, outputs[1].4,
        "relocated model.sqlite bytes must match"
    );
    let mut mismatches = Vec::new();
    differences(
        "materialized",
        &outputs[0].0,
        &outputs[1].0,
        &mut mismatches,
    );
    differences("base", &outputs[0].1, &outputs[1].1, &mut mismatches);
    differences("fabric", &outputs[0].2, &outputs[1].2, &mut mismatches);
    assert!(
        mismatches.is_empty(),
        "checkout relocation changed {} facts; first differences:\n{}",
        mismatches.len(),
        mismatches
            .iter()
            .take(24)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn rack_to_chip_artifacts_and_persisted_model_are_checkout_independent() {
    assert_checkout_independent("rack-to-chip");
}

/// The corpus driver selects each checked-in native project explicitly and
/// records its environment and terminal result. The ordinary gate also covers
/// generated reusable parts without requiring an external selection.
#[test]
fn selected_native_project_artifacts_are_checkout_independent() {
    let project =
        std::env::var("COMPUTWIN_RELOCATION_PROJECT").unwrap_or_else(|_| "designer-shuffle".into());
    eprintln!("relocation project: {project}");
    assert_checkout_independent(&project);
}

#[test]
fn persisted_native_source_paths_reject_host_absolute_labels() {
    use fabric_engine::model_store::{self, physical};
    use fabric_model::optical::ConstraintMode;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let archive = tempfile::tempdir().unwrap();
    let entry = root.join("examples/designs/rack-to-chip/design.v");
    let built =
        physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    let origins = fabric.source_origins.as_ref().expect("source origins");
    assert!(!origins.documents.is_empty());
    let root_canonical = root.canonicalize().unwrap();
    let root_str = root_canonical.to_string_lossy();
    for doc in &origins.documents {
        let components: Vec<_> = Path::new(&doc.path).components().collect();
        let saw_normal = components
            .iter()
            .position(|c| matches!(c, std::path::Component::Normal(_)))
            .expect("normal path segment");
        let only_leading_parents = components[..saw_normal]
            .iter()
            .all(|c| matches!(c, std::path::Component::ParentDir))
            && components[saw_normal..]
                .iter()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
        assert!(
            !doc.path.starts_with('/')
                && !doc.path.contains('\\')
                && !doc.path.contains(':')
                && !doc.path.starts_with("./")
                && !doc.path.contains(root_str.as_ref())
                && only_leading_parents,
            "persisted source path leaked non-canonical host label: {}",
            doc.path
        );
        assert_eq!(doc.sha256.len(), 64);
    }

    let sqlite_path = archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    assert!(physical::open_sealed(&sqlite_path, &built.seal).is_err());
}

#[test]
fn persisted_constraint_documents_require_exact_captured_relative_identity() {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = tempfile::tempdir().unwrap();
    for directory in ["examples", "libraries", "specifications"] {
        copy_tree(&root.join(directory), &checkout.path().join(directory));
    }
    let project_dir = checkout.path().join("examples/designs/rack-to-chip");
    let entry = project_dir.join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();

    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let constraint_sources: Vec<_> = stored
        .sources
        .iter()
        .filter(|s| s.kind == "constraints" || s.path.ends_with(".tcl"))
        .collect();
    assert!(!constraint_sources.is_empty());
    for source in &constraint_sources {
        assert!(
            !source.path.starts_with('/') && !source.path.contains('\\'),
            "non-relative constraint source label: {}",
            source.path
        );
        assert_eq!(source.sha256.len(), 64);
    }

    // Matching sources reproduce the exact seal.
    let clean_replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(
            &entry,
            clean_replay.path(),
            ConstraintMode::Strict,
            &built.seal,
        )
        .unwrap(),
        built.seal
    );

    // Mutating constraints.tcl breaks rebuild_matching against the captured seal.
    let tcl_path = project_dir.join("constraints.tcl");
    let original_tcl = fs::read_to_string(&tcl_path).unwrap();
    fs::write(&tcl_path, format!("{original_tcl}\n# altered digest\n")).unwrap();
    let altered_replay = tempfile::tempdir().unwrap();
    assert!(
        physical::rebuild_matching(
            &entry,
            altered_replay.path(),
            ConstraintMode::Strict,
            &built.seal,
        )
        .is_err(),
        "altered constraint digest must reject rebuild_matching"
    );
}
