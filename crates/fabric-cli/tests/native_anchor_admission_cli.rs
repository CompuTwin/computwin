//! RT-ARCH-346 / RT-ARCH-1041: the sealed term model is the anchor, and the
//! construction-egress paths admit their bindings against the authored source when
//! given one (`--anchor-source`): the authored project must build the same term model.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}
fn failure(output: Output) -> String {
    assert!(
        !output.status.success(),
        "unexpected success:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}
fn copy_tree(source: &Path, target: &Path) {
    fs::create_dir_all(target).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target.join(entry.file_name()));
        } else {
            fs::copy(entry.path(), target.join(entry.file_name())).unwrap();
        }
    }
}
fn project() -> (tempfile::TempDir, PathBuf) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = tempfile::tempdir().unwrap();
    for directory in [
        "examples/designs/binary-cable-shuffle",
        "libraries",
        "specifications/configured",
        "scripts",
    ] {
        copy_tree(&root.join(directory), &out.path().join(directory));
    }
    let entry = out
        .path()
        .join("examples/designs/binary-cable-shuffle/design.v");
    (out, entry)
}
fn export(workspace: &Path, output: &Path, source: Option<&Path>) -> Output {
    let mut command = cli();
    command
        .arg("artifacts")
        .arg("--workspace")
        .arg(workspace)
        .arg("--output")
        .arg(output)
        .arg("--cable-schedule")
        .arg("--bom")
        .arg("--manufacturing");
    if let Some(source) = source {
        command.arg("--anchor-source").arg(source);
    }
    command.output().unwrap()
}
fn designed(entry: &Path, workspace: &Path) {
    ok(cli()
        .arg("design")
        .arg(entry)
        .arg("--workspace")
        .arg(workspace)
        .output()
        .unwrap());
}
/// Repair both byte identities so the conflict must be diagnosed from the model facts.
fn rewrite_model(workspace: &Path) -> String {
    use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
    let desired = workspace.join("desired");
    let model = desired.join(MODEL_FILE);
    let label = crate::common::lengthen_installed_cable(&model);
    fs::write(
        desired.join(SEAL_FILE),
        physical::seal(&model).unwrap().to_json().unwrap(),
    )
    .unwrap();
    format!("saved cable type '{label}' differs from its bound")
}

#[test]
fn native_writers_persist_the_anchored_model() {
    let (source, entry) = project();
    let graph = source.path().join("out.graph");
    ok(cli()
        .arg("build")
        .arg(&entry)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    // RT-ARCH-1041: the term model is the anchor (its model id and rows); no flat snapshot and no
    // separate binding anchor are written.
    assert!(graph.join("model.sqlite").is_file());
    assert!(!graph.join("system-model.json").exists());
    let workspace = source.path().join("w.workspace");
    designed(&entry, &workspace);
    assert!(workspace.join("desired/model.sqlite").is_file());
    assert!(!workspace.join("desired/system-model.json").exists());
}

#[test]
fn egress_with_an_anchor_source_admits_the_matching_project_only() {
    let (source, entry) = project();
    let workspace = source.path().join("w.workspace");
    designed(&entry, &workspace);
    ok(export(
        &workspace,
        &source.path().join("admitted"),
        Some(&entry),
    ));
    // Changed authored bytes: the frozen source digest no longer matches.
    let original = fs::read_to_string(&entry).unwrap();
    fs::write(&entry, format!("{original}\n// edited after design\n")).unwrap();
    // Source-free export still describes the saved design after the authored bytes have changed.
    ok(export(&workspace, &source.path().join("diagnostic"), None));
    let error = failure(export(
        &workspace,
        &source.path().join("edited"),
        Some(&entry),
    ));
    assert!(error.contains("authored source inputs differ"), "{error}");
}

#[test]
fn an_edited_row_with_a_repaired_seal_is_refused_by_name_with_and_without_a_source() {
    let (source, entry) = project();
    let workspace = source.path().join("w.workspace");
    designed(&entry, &workspace);
    let conflict = rewrite_model(&workspace);
    let error = failure(export(&workspace, &source.path().join("diagnostic"), None));
    assert!(error.contains(&conflict), "{error}");
    let error = failure(export(
        &workspace,
        &source.path().join("admitted"),
        Some(&entry),
    ));
    assert!(error.contains(&conflict), "{error}");
}

#[test]
fn import_manufacturing_with_an_anchor_source_admits_the_matching_project_only() {
    let (source, entry) = project();
    let workspace = source.path().join("w.workspace");
    designed(&entry, &workspace);
    let bundle = source.path().join("bundle");
    ok(export(&workspace, &bundle, Some(&entry)));
    let import = |name: &str, anchor: Option<&Path>| {
        let mut command = cli();
        command
            .arg("import-manufacturing")
            .arg(&bundle)
            .arg("--workspace")
            .arg(source.path().join(name));
        if let Some(anchor) = anchor {
            command.arg("--anchor-source").arg(anchor);
        }
        command.output().unwrap()
    };
    ok(import("diagnostic.workspace", None));
    ok(import("admitted.workspace", Some(&entry)));
    let original = fs::read_to_string(&entry).unwrap();
    fs::write(&entry, format!("{original}\n// edited after export\n")).unwrap();
    let error = failure(import("edited.workspace", Some(&entry)));
    assert!(error.contains("authored source inputs differ"), "{error}");
}
