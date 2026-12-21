//! RT-ARCH-142: a source-free saved native model whose physical cable facts were
//! edited and byte-resealed must not reopen into construction artifacts.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
/// Reopen without any HDL elaborator: the saved model is the only input.
fn source_free() -> Command {
    let mut command = cli();
    command.env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys");
    command
}
fn ok(output: Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Copy a native example into a self-contained source directory.
fn source(root: &Path, project: &str) -> PathBuf {
    let original = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(project);
    let source = root.join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    let mut sources = vec![json!("design.v")];
    for library in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = original.join(library.as_str().unwrap());
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        fs::copy(&path, source.join("lib").join(&name)).unwrap();
        sources.push(json!(format!("lib/{name}")));
    }
    manifest["sources"] = json!(sources);
    fs::copy(
        original.join(manifest["specifications"][0].as_str().unwrap()),
        source.join("specifications.json"),
    )
    .unwrap();
    manifest["specifications"] = json!(["specifications.json"]);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    source
}

/// Recompute only the byte seal, leaving the model's own asserted identities intact.
fn reseal_bytes(directory: &Path) {
    use fabric_engine::model_store::{MODEL_FILE, SEAL_FILE};
    let bytes = fs::read(directory.join(MODEL_FILE)).unwrap();
    let seal_path = directory.join(SEAL_FILE);
    let mut seal: Value = serde_json::from_slice(&fs::read(&seal_path).unwrap()).unwrap();
    seal["sha256"] = json!(format!("{:x}", Sha256::digest(&bytes)));
    fs::write(seal_path, serde_json::to_vec(&seal).unwrap()).unwrap();
}

fn lengthen_three_metre_cables(directory: &Path) {
    let db =
        rusqlite::Connection::open(directory.join(fabric_engine::model_store::MODEL_FILE)).unwrap();
    let changed = db
        .execute(
            "UPDATE physical_fact SET value = json_set(value, '$.length_nm', 4000000000)
         WHERE collection = 'cable_types' AND json_extract(value, '$.length_nm') = 3000000000",
            [],
        )
        .unwrap();
    assert_eq!(changed, 1, "one configured 3 m cable type");
    drop(db);
    let file = directory.join(fabric_engine::model_store::MODEL_FILE);
    let renewed = fabric_engine::model_store::physical::seal(&file).unwrap();
    fs::write(
        directory.join(fabric_engine::model_store::SEAL_FILE),
        renewed.to_json().unwrap(),
    )
    .unwrap();
}

fn rejected_changed_length(output: Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "accepted the changed length");
    assert!(
        stderr.contains("differs from its bound cable map and connector specification")
            && stderr.contains("cutsheet_co_fiber"),
        "{stderr}"
    );
}

#[test]
fn resealed_length_edit_does_not_reopen_into_workspace_artifacts() {
    let directory = tempfile::tempdir().unwrap();
    let source = source(directory.path(), "cutsheet-co-constraints");
    let workspace = directory.path().join("workspace");
    ok(cli()
        .arg("design")
        .arg(source.join("design.v"))
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let graph = directory.path().join("model.graph");
    ok(cli()
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    fs::remove_dir_all(&source).unwrap();
    let desired = workspace.join("desired");

    // Positive control: an unmodified byte-resealed model still reopens.
    reseal_bytes(&desired);
    ok(source_free()
        .arg("artifacts")
        .arg("-w")
        .arg(&workspace)
        .arg("-o")
        .arg(directory.path().join("control-artifacts"))
        .output()
        .unwrap());

    let schedule = fs::read_to_string(
        directory
            .path()
            .join("control-artifacts/cable_schedule.csv"),
    )
    .unwrap();
    let lengths: Vec<_> = schedule
        .lines()
        .skip(1)
        .map(|row| row.split(',').nth(8).unwrap())
        .collect();
    assert_eq!(lengths.iter().filter(|&&length| length == "3").count(), 4);
    assert_eq!(lengths.iter().filter(|&&length| length == "18").count(), 4);
    assert_eq!(lengths.len(), 8);

    lengthen_three_metre_cables(&desired);
    let artifacts = directory.path().join("forged-artifacts");
    let output = source_free()
        .arg("artifacts")
        .arg("-w")
        .arg(&workspace)
        .arg("-o")
        .arg(&artifacts)
        .output()
        .unwrap();
    rejected_changed_length(output);
    assert!(!artifacts.join("cable_schedule.csv").exists());

    // The same forged saved model cannot seed a new workspace either.
    lengthen_three_metre_cables(&graph);
    let output = source_free()
        .arg("design")
        .arg(&graph)
        .arg("-w")
        .arg(directory.path().join("reseeded"))
        .output()
        .unwrap();
    rejected_changed_length(output);
    assert!(!directory
        .path()
        .join("reseeded/desired/model.sqlite")
        .exists());
}
