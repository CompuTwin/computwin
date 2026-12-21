//! Shared native Verilog fixtures for CLI integration tests.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

/// Build the GraphIR comparison from the flat compiler, with no saved term model beside it.
pub fn flat_graph(
    fabric: &fabric_model::FabricDef,
) -> (fabric_graph::FabricGraph, tempfile::TempDir) {
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    fabric_verify::generators::build_graph_from_def_with_scope(fabric, scope).unwrap()
}

pub fn verified_model(
    graph: &Path,
) -> (
    fabric_engine::model_store::Seal,
    fabric_engine::model_store::StoredModel,
) {
    use fabric_engine::model_store;
    let seal = model_store::Seal::from_json(&fs::read(graph.join(model_store::SEAL_FILE)).unwrap())
        .unwrap();
    let stored = model_store::read_sealed(&graph.join(model_store::MODEL_FILE), &seal).unwrap();
    (seal, stored)
}

/// Alter one installed physical cable while preserving its independently bound specification.
pub fn lengthen_installed_cable(file: &Path) -> String {
    let db = rusqlite::Connection::open(file).unwrap();
    let (term, key, label): (i64, String, String) = db.query_row(
        "SELECT f.term,f.key,t.definition FROM physical_fact f JOIN physical_term t ON t.id=f.term
         WHERE f.collection='cable_types' AND json_type(f.value,'$.length_nm')='integer'
         ORDER BY t.definition,f.key LIMIT 1", [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))
    ).unwrap();
    assert_eq!(db.execute(
        "UPDATE physical_fact SET value=json_set(value,'$.length_nm',json_extract(value,'$.length_nm')+1)
         WHERE term=? AND collection='cable_types' AND key=?",
        rusqlite::params![term,key]).unwrap(),1);
    label
}

/// Build a temporary graph index from the verified database for graph algorithm assertions.
pub fn graph_of_saved_model(path: &Path) -> (fabric_graph::FabricGraph, tempfile::TempDir) {
    let (seal, stored) = verified_model(path);
    assert!(seal.graph.is_none());

    flat_graph(&stored.fabric().unwrap())
}

/// Check the persisted facts of a small fixture independently of the CLI's inspection document.
/// The caller compares the whole document again after removing the source project.
pub fn inspect_sealed_fixture(graph: &Path) -> (serde_json::Value, serde_json::Value) {
    let (seal, stored) = verified_model(graph);
    let fabric = stored.flat_view().unwrap().fabric;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("inspect")
        .arg(graph)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let inspect: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(inspect["format"], "computwin.model.v1");
    assert_eq!(inspect["model_id"], seal.model_id);
    assert_eq!(inspect["instances"], serde_json::json!(stored.instances));
    assert_eq!(inspect["checks"], serde_json::json!(stored.checks));
    (serde_json::to_value(fabric).unwrap(), inspect)
}

/// Copy the self-contained two-computer `direct` project into `dir`.
pub fn direct_project(dir: &Path) -> PathBuf {
    let source = workspace_root().join("tests/fixtures/verilog/direct");
    for file in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(file), dir.join(file)).expect("copy direct fixture");
    }
    dir.join("design.v")
}

/// A shipped project that elaborates but fails native validation with
/// `E2:NicCoverage` (64 compute NICs not in any connection), giving a design
/// that fails the validation gate with a real report. It is read in place.
pub fn failing_project() -> PathBuf {
    workspace_root().join("examples/designs/opg256-shared-nics/design.v")
}

/// Copy `examples/designs/<project>` (or a workspace path relative to it) into
/// `dir/source`, build it with the CLI into `dir/native.graph`, remove the source
/// and return the graph, so later commands cannot read authored inputs.
pub fn build(dir: &Path, project: &str) -> PathBuf {
    build_with_specifications(dir, project, |_| {})
}

/// Build and reload the sealed physical archive from `input` into `archive`,
/// verifying that building does not expand the model flat.
pub fn build_physical_archive_to(
    input: &Path,
    archive: &Path,
) -> (
    fabric_engine::model_store::Seal,
    fabric_engine::model_store::StoredModel,
) {
    use fabric_engine::model_store::{flat_expansions_on_this_thread, physical};

    let before = flat_expansions_on_this_thread();
    let built = physical::build_archive(input, archive, Default::default(), false)
        .unwrap_or_else(|error| panic!("{}: {error:#}", input.display()));
    assert!(built.checks.report.passed(), "{}", input.display());
    assert_eq!(
        flat_expansions_on_this_thread(),
        before,
        "building {} for inspection expanded the model",
        input.display()
    );
    let (seal, db) = physical::open_archive(archive).unwrap();
    let stored = physical::load_for_graph(&db).unwrap();
    (seal, stored)
}

/// Build and reload the sealed physical archive from `input` in a temporary directory.
pub fn build_physical_archive(
    input: &Path,
) -> (
    tempfile::TempDir,
    fabric_engine::model_store::Seal,
    fabric_engine::model_store::StoredModel,
) {
    let archive = tempfile::tempdir().unwrap();
    let (seal, stored) = build_physical_archive_to(input, archive.path());
    (archive, seal, stored)
}

/// Verify that `source` rebuilds the exact sealed physical archive identified by `seal`.
pub fn assert_source_anchor_rebuilds(source: &Path, seal: &fabric_engine::model_store::Seal) {
    let scratch = tempfile::tempdir().unwrap();
    let rebuilt = fabric_engine::model_store::physical::rebuild_matching(
        source,
        scratch.path(),
        Default::default(),
        seal,
    )
    .unwrap_or_else(|error| panic!("{}: {error:#}", source.display()));
    assert_eq!(rebuilt.model_id, seal.model_id);
}

/// Project a verified [`fabric_engine::model_store::StoredModel`] into a deterministic JSON view
/// for structural assertions across entrypoints (`design.v` and `design.json`).
pub fn physical_archive_document(
    stored: &fabric_engine::model_store::StoredModel,
) -> serde_json::Value {
    use fabric_engine::term_graph::producer_fact;
    use serde_json::json;

    let view = stored.flat_view().unwrap();
    let fact = |key| producer_fact(stored, key).ok().flatten();
    let latency = match stored.latency_bounds().unwrap() {
        Some(bounds) => serde_json::to_value(bounds).unwrap(),
        None => json!({"domains": []}),
    };
    let mut doc = json!({
        "fabric": view.fabric,
        "components": view.components,
        "component_bindings": view.component_bindings,
        "component_specifications": view.component_specifications,
        "evidence": fact("evidence").unwrap_or_else(|| json!({})),
        "optical_budgets": stored.optical_budgets().unwrap(),
        "resolution": fact("resolution").unwrap_or_else(|| json!({})),
        "preference_assessments": fact("preference_assessments").unwrap_or_else(|| json!([])),
        "device_preference_assessments": fact("device_preference_assessments").unwrap_or_else(|| json!([])),
        "hierarchy_context": fact("hierarchy_context").unwrap_or_else(|| json!({"modeled_scopes": []})),
        "constrained_net_cables": fact("constrained_net_cables").unwrap_or_else(|| json!({})),
        "power_budgets": fact("power_budgets").unwrap_or_else(|| json!({"assessments": [], "hierarchy": {}})),
        "isolation_constraints": fact("isolation_constraints").unwrap_or_else(|| json!({"contracts": [], "findings": []})),
        "latency_bounds": latency,
        "bandwidth_constraints": fact("bandwidth_constraints").unwrap_or_else(|| json!([])),
        "checks": stored.checks,
        "sources": stored
            .sources
            .iter()
            .map(|s| json!({
                "path": s.path,
                "sha256": s.sha256,
                "kind": s.kind,
            }))
            .collect::<Vec<_>>(),
    });
    if let Some(link_requests) = fact("link_requests") {
        doc["link_requests"] = link_requests;
    }
    doc
}

/// Build, reload, verify source-anchor rebuild parity, and assert the physical archive
/// matches `expected`.
pub fn assert_physical_archive_matches_document(
    input: &Path,
    expected: &serde_json::Value,
) -> fabric_engine::model_store::StoredModel {
    let (_archive, seal, stored) = build_physical_archive(input);
    assert_source_anchor_rebuilds(input, &seal);
    let actual = physical_archive_document(&stored);
    assert_eq!(actual, *expected, "{}", input.display());
    stored
}

/// [`build`], with each copied specification file rewritten by `mutate` first.
pub fn build_with_specifications(
    dir: &Path,
    project: &str,
    mutate: impl Fn(&mut serde_json::Value),
) -> PathBuf {
    use serde_json::{json, Value};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = dir.join("source");
    fs::create_dir(&source).unwrap();
    let original = root.join(format!("examples/designs/{project}"));
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    if let Some(directories) = manifest
        .get_mut("library_dirs")
        .and_then(Value::as_array_mut)
    {
        // Manifest paths must be relative, so libraries are copied into one directory.
        fs::create_dir(source.join("lib")).unwrap();
        for directory in directories.iter() {
            for entry in fs::read_dir(original.join(directory.as_str().unwrap())).unwrap() {
                let entry = entry.unwrap().path();
                if entry.is_file() {
                    fs::copy(&entry, source.join("lib").join(entry.file_name().unwrap())).unwrap();
                }
            }
        }
        *directories = vec![json!("lib")];
    }
    for field in ["sources", "specifications", "constraints"] {
        let Some(files) = manifest.get_mut(field).and_then(Value::as_array_mut) else {
            continue;
        };
        for file in files {
            let path = original
                .join(file.as_str().unwrap())
                .canonicalize()
                .unwrap();
            let name = path.file_name().unwrap();
            if field == "specifications" {
                let mut specification: Value =
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                mutate(&mut specification);
                fs::write(
                    source.join(name),
                    serde_json::to_vec(&specification).unwrap(),
                )
                .unwrap();
            } else {
                fs::copy(&path, source.join(name)).unwrap();
            }
            *file = json!(name.to_str().unwrap());
        }
    }
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let graph = dir.join("native.graph");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    fs::remove_dir_all(source).unwrap();
    graph
}

/// Copy `examples/designs/<project>` into `dir/source` with its `design.v` rewritten by `edit`
/// and the libraries copied beside it, as [`build`] does, and return the `design.v` path.
pub fn edited_project(dir: &Path, project: &str, edit: impl Fn(&str) -> String) -> PathBuf {
    let original = workspace_root().join(format!("examples/designs/{project}"));
    let source = dir.join("source");
    fs::create_dir(&source).unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    fs::create_dir(source.join("lib")).unwrap();
    for directory in manifest["library_dirs"].as_array().unwrap() {
        for entry in fs::read_dir(original.join(directory.as_str().unwrap())).unwrap() {
            let entry = entry.unwrap().path();
            if entry.is_file() {
                fs::copy(&entry, source.join("lib").join(entry.file_name().unwrap())).unwrap();
            }
        }
    }
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    for field in ["specifications", "constraints"] {
        for file in manifest[field].as_array_mut().unwrap() {
            let path = original
                .join(file.as_str().unwrap())
                .canonicalize()
                .unwrap();
            let name = path.file_name().unwrap().to_owned();
            fs::copy(&path, source.join(&name)).unwrap();
            *file = serde_json::json!(name.to_str().unwrap());
        }
    }
    manifest["sources"] = serde_json::json!(["design.v"]);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let text = fs::read_to_string(original.join("design.v")).unwrap();
    fs::write(source.join("design.v"), edit(&text)).unwrap();
    source.join("design.v")
}

/// The cells of one single-line CSV record. A quoted cell may contain commas
/// and doubled quotes (authored descriptions, RT-ARCH-771); a quote anywhere
/// else, or an unterminated quote, fails the test.
fn csv_cells(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut chars = line.chars().peekable();
    loop {
        let mut cell = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            loop {
                match chars.next() {
                    Some('"') if chars.peek() == Some(&'"') => {
                        chars.next();
                        cell.push('"');
                    }
                    Some('"') => break,
                    Some(c) => cell.push(c),
                    None => panic!("unterminated quoted CSV field: {line}"),
                }
            }
            assert!(
                matches!(chars.peek(), None | Some(',')),
                "text after a quoted CSV field: {line}"
            );
        } else {
            while let Some(&c) = chars.peek() {
                if c == ',' {
                    break;
                }
                assert!(c != '"', "stray quote in CSV field: {line}");
                cell.push(c);
                chars.next();
            }
        }
        cells.push(cell);
        if chars.next().is_none() {
            return cells;
        }
    }
}

/// Header-keyed rows of an artifact CSV whose records are single lines.
pub fn csv_maps(path: &Path) -> Vec<std::collections::BTreeMap<String, String>> {
    let text = fs::read_to_string(path).expect("read CSV");
    let mut lines = text.lines();
    let header = csv_cells(lines.next().expect("CSV header"));
    lines
        .map(|line| {
            let cells = csv_cells(line);
            assert_eq!(cells.len(), header.len(), "{line}");
            header.iter().cloned().zip(cells).collect()
        })
        .collect()
}

/// Sum of `quantity` over the rows of one category.
pub fn category_quantity(
    rows: &[std::collections::BTreeMap<String, String>],
    category: &str,
) -> u64 {
    rows.iter()
        .filter(|row| row["category"] == category)
        .map(|row| row["quantity"].parse::<u64>().expect("integer quantity"))
        .sum()
}
