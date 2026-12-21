//! Shared native fixtures. Every test machine is a persisted, sealed physical model (`model.sqlite`)
//! built on the fly from minimal Verilog fixture designs into per-process temp directories.
#![allow(dead_code)]

use fabric_dev_context::{
    input::CaptureLimits,
    resolve::{capture_machine, MachineCapture, ResolveError, ResolveOptions},
    resource_policy::ResourcePolicy,
    service::Cancellation,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Directory holding the minimal Verilog fixture designs.
pub fn fixture_root() -> PathBuf {
    workspace().join("tests/fixtures/development-context/designs")
}

fn canonical_fixture_name(name: &str) -> &str {
    match name {
        "imported-host" | "topology-empty" => "topology-absent",
        other => other,
    }
}

/// Path of one fixture's `model.sqlite`, built once per process into `CARGO_TARGET_TMPDIR`
/// (with its `trust/model.sqlite.json` seal).
pub fn fixture(name: &str) -> PathBuf {
    let canonical = canonical_fixture_name(name);
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let root = BUILT.get_or_init(|| {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("fixture-models-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    });
    static BUILDING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = BUILDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = root.join(canonical);
    let model = dir.join(fabric_engine::model_store::MODEL_FILE);
    if !model.exists() {
        fs::create_dir_all(&dir).unwrap();
        let design = fixture_root().join(canonical).join("design.v");
        compile_term_project(&design, &dir);
    }
    model
}

/// Copy a built fixture (`model.sqlite` and `trust/model.sqlite.json`) into `dir`.
pub fn copy_fixture(name: &str, dir: &Path) -> PathBuf {
    let built = fixture(name);
    let source = built.parent().unwrap();
    fs::create_dir_all(dir.join("trust")).unwrap();
    for file in [
        fabric_engine::model_store::MODEL_FILE,
        fabric_engine::model_store::SEAL_FILE,
    ] {
        fs::copy(source.join(file), dir.join(file)).unwrap();
    }
    dir.join(fabric_engine::model_store::MODEL_FILE)
}

/// Mutate a `model.sqlite` database in place and re-seal `trust/model.sqlite.json`.
pub fn mutate_sqlite_and_reseal(model: &Path, mutate: impl FnOnce(&rusqlite::Connection)) {
    {
        let conn = rusqlite::Connection::open(model).unwrap();
        mutate(&conn);
    }
    let dir = model.parent().unwrap();
    let seal = fabric_engine::model_store::physical::seal(model).unwrap();
    let seal_path = dir.join(fabric_engine::model_store::SEAL_FILE);
    fs::create_dir_all(seal_path.parent().unwrap()).unwrap();
    fs::write(&seal_path, seal.to_json().unwrap()).unwrap();
}

pub fn options(root: &Path) -> ResolveOptions {
    ResolveOptions {
        roots: vec![root.into()],
        capture_limits: CaptureLimits::default(),
        engine: serde_json::from_value(json!({"version":"native-test","build_id":"native-tests"}))
            .unwrap(),
    }
}

pub fn capture(path: &Path) -> Result<MachineCapture, ResolveError> {
    capture_machine(
        path,
        None,
        &options(path.parent().unwrap()),
        ResourcePolicy::Enforced,
        Cancellation::default(),
    )
}

/// Compile `examples/designs/<name>/design.v`, persist it as a sealed physical model
/// under `dir`, and return the model path.
pub fn compile_design(name: &str, dir: &Path) -> PathBuf {
    compile_design_at(&workspace().join(format!("examples/designs/{name}")), dir)
}

/// Compile the project whose `design.v` is in `project` (absolute, or relative to the
/// workspace), persist it as a sealed physical model under `dir`, and return the model path.
pub fn compile_design_at(project: &Path, dir: &Path) -> PathBuf {
    compile_project(&workspace().join(project).join("design.v"), dir)
}

/// Compile the design whose entry (`design.v` or a `design.json` manifest) is
/// `entry`, persist it as a sealed physical model archive (`model.sqlite`)
/// under `dir`, and return the model path.
pub fn compile_project(entry: &Path, dir: &Path) -> PathBuf {
    compile_term_project(entry, dir)
}

/// Copy `examples/designs/<name>` into `into` as a self-contained project: sources,
/// constraints and libraries side by side, with `mutate` applied to each specification
/// JSON file. Returns `into`, ready for [`compile_design_at`].
pub fn copy_design_with_specifications(
    name: &str,
    into: &Path,
    mutate: impl Fn(&mut Value),
) -> PathBuf {
    let original = workspace().join(format!("examples/designs/{name}"));
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    fs::create_dir_all(into).unwrap();
    if let Some(dirs) = manifest.get("library_dirs").and_then(Value::as_array) {
        fs::create_dir_all(into.join("lib")).unwrap();
        for directory in dirs {
            let directory = original.join(directory.as_str().unwrap());
            for entry in fs::read_dir(&directory).unwrap() {
                let entry = entry.unwrap().path();
                if entry.is_file() {
                    fs::copy(&entry, into.join("lib").join(entry.file_name().unwrap())).unwrap();
                }
            }
        }
        manifest["library_dirs"] = Value::Array(vec![json!("lib")]);
    }
    manifest.as_object_mut().unwrap().remove("generation_locks");
    for field in ["sources", "constraints", "specifications"] {
        let Some(files) = manifest.get_mut(field).and_then(Value::as_array_mut) else {
            continue;
        };
        for file in files {
            let source = original.join(file.as_str().unwrap());
            let name = source.file_name().unwrap().to_str().unwrap().to_owned();
            if field == "specifications" {
                let mut specification: Value =
                    serde_json::from_slice(&fs::read(&source).unwrap()).unwrap();
                mutate(&mut specification);
                fs::write(
                    into.join(&name),
                    serde_json::to_vec_pretty(&specification).unwrap(),
                )
                .unwrap();
            } else {
                fs::copy(&source, into.join(&name)).unwrap();
            }
            *file = json!(name);
        }
    }
    fs::write(
        into.join("design.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    into.to_owned()
}

pub fn open_target(model: &Path) -> fabric_dev_context::target_session::TargetSession {
    fabric_dev_context::target_session::TargetSession::open(
        model,
        &options(model.parent().unwrap()),
    )
    .unwrap()
}

pub fn session_query(
    session: &fabric_dev_context::target_session::TargetSession,
    operation: &str,
    mut body: Value,
) -> Result<Value, String> {
    body["contract_version"] = json!(1);
    body["snapshot"] = serde_json::to_value(session.snapshot_handle().unwrap()).unwrap();
    session
        .query(operation, &body.to_string(), Cancellation::default())
        .map(|reply| reply.value().clone())
        .map_err(|error| format!("{error:#}"))
}

pub fn session_list_all(
    session: &fabric_dev_context::target_session::TargetSession,
    kinds: &[&str],
    mut extra: Value,
) -> Vec<Value> {
    let mut items = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let mut body = extra.clone();
        if !kinds.is_empty() {
            body["kinds"] = json!(kinds);
        }
        if body.get("page_size").is_none() {
            body["page_size"] = json!(500);
        }
        if !cursor.is_null() {
            body["cursor"] = cursor;
        }
        let reply = session_query(session, "list", body).unwrap();
        items.extend(reply["items"].as_array().unwrap().iter().cloned());
        cursor = reply["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
        extra.as_object_mut().map(|m| m.remove("cursor"));
    }
    items
}

pub fn session_inspect_reply(
    session: &fabric_dev_context::target_session::TargetSession,
    entity: Value,
) -> Value {
    session_query(session, "inspect", json!({"entity": entity})).unwrap()
}

pub fn session_inspect(
    session: &fabric_dev_context::target_session::TargetSession,
    entity: Value,
) -> Value {
    session_inspect_reply(session, entity)["detail"].clone()
}

pub fn session_connections(
    session: &fabric_dev_context::target_session::TargetSession,
    entity: Value,
    direction: &str,
) -> Result<Vec<Value>, String> {
    let mut items = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let mut body = json!({"entity": entity, "direction": direction, "page_size": 500});
        if !cursor.is_null() {
            body["cursor"] = cursor;
        }
        let reply = session_query(session, "connections", body)?;
        items.extend(reply["items"].as_array().unwrap().iter().cloned());
        cursor = reply["next_cursor"].clone();
        if cursor.is_null() {
            return Ok(items);
        }
    }
}

pub fn session_export_records(
    session: &fabric_dev_context::target_session::TargetSession,
    kinds: &[&str],
) -> Vec<Value> {
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("records.jsonl");
    session
        .export(kinds, &dest, Cancellation::default())
        .unwrap();
    fs::read_to_string(dest)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect()
}

/// Write arbitrary bytes as `<dir>/model.sqlite` with a matching integrity seal, so a
/// test can persist content the native decoder must still reject on its own merits.
pub fn write_raw_sealed(dir: &Path, bytes: &[u8]) -> PathBuf {
    use sha2::{Digest, Sha256};
    fs::create_dir_all(dir.join("trust")).unwrap();
    let path = dir.join(fabric_engine::model_store::MODEL_FILE);
    fs::write(&path, bytes).unwrap();
    let seal = json!({
        "format": "computwin.model-integrity.v1",
        "model_format": "computwin.model.v1",
        "model_id": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "sha256": format!("{:x}", Sha256::digest(bytes)),
        "evidence_level": "diagnostic_only",
    });
    fs::write(
        dir.join(fabric_engine::model_store::SEAL_FILE),
        serde_json::to_vec_pretty(&seal).unwrap(),
    )
    .unwrap();
    path
}

/// `sha256:<hex>` digest of a file's bytes.
pub fn file_digest(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(fs::read(path).unwrap()))
}

/// Build the design whose entry is `entry` into a sealed physical model archive
/// (`model.sqlite` and `trust/model.sqlite.json`) under `dir` and return the model path.
pub fn compile_term_project(entry: &Path, dir: &Path) -> PathBuf {
    let path = dir.join(fabric_engine::model_store::MODEL_FILE);
    let _ = fs::remove_file(&path);
    let _ = fs::remove_file(dir.join(fabric_engine::model_store::SEAL_FILE));
    fabric_engine::model_store::physical::build_archive(
        entry,
        dir,
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|error| panic!("{}: {error:#}", entry.display()));
    path
}
