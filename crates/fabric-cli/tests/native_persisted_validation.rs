//! Native saved graphs must admit their model and exact lowering before validation.

use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
fn build(root: &Path, fixture: &str) -> (PathBuf, PathBuf) {
    let original = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(fixture);
    let source = root.join("source");
    fs::create_dir(&source).unwrap();
    for entry in fs::read_dir(original).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_file() {
            fs::copy(entry.path(), source.join(entry.file_name())).unwrap();
        }
    }
    let graph = root.join("native.graph");
    success(
        &cli()
            .arg("build")
            .arg(source.join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap(),
    );
    (graph, source)
}
fn validate(graph: &Path, extra: &[&str]) -> Output {
    cli()
        .env("COMPUTWIN_YOSYS", "/disabled/native/elaborator")
        .arg("validate")
        .arg(graph)
        .args(["--format", "json"])
        .args(extra)
        .output()
        .unwrap()
}
fn save_json(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

#[test]
fn saved_native_graph_rejects_missing_corrupt_and_disagreeing_model_inputs() {
    use fabric_engine::model_store::{self, Seal, MODEL_FILE, SEAL_FILE};

    let root = tempfile::tempdir().unwrap();
    let (graph, source) = build(root.path(), "tests/fixtures/verilog/direct");
    fs::remove_dir_all(source).unwrap();
    let model_path = graph.join(MODEL_FILE);
    let seal_path = graph.join(SEAL_FILE);
    let authority_path = graph.join("trust/authority.json");
    let model = fs::read(&model_path).unwrap();
    let seal_bytes = fs::read(&seal_path).unwrap();
    let authority = fs::read(&authority_path).unwrap();
    let seal = Seal::from_json(&seal_bytes).unwrap();
    model_store::physical::open_sealed(&model_path, &seal).unwrap();
    let report = validate(&graph, &[]);
    success(&report);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");

    for (fault, expected) in [
        ("corrupt model", "system model integrity mismatch"),
        ("missing model", "no sealed term model (model.sqlite)"),
        (
            "missing seal",
            "no model integrity seal (trust/model.sqlite.json)",
        ),
        ("corrupt seal", "read the model seal"),
        ("missing pair", "no sealed term model (model.sqlite)"),
        (
            "checked seal",
            "the seal evidence level differs from the model",
        ),
        ("checked metadata", "native certificate did not re-derive"),
        ("unsupported marker", "unknown variant `unsupported.v9`"),
        (
            "wrong supported marker",
            "unknown variant `computwin.system-model.v1`",
        ),
        (
            "malformed marker",
            "malformed native graph authority metadata",
        ),
        (
            "missing format marker",
            "authority metadata does not describe a sealed term model",
        ),
    ] {
        match fault {
            "corrupt model" => fs::write(&model_path, b"{}").unwrap(),
            "missing model" => fs::remove_file(&model_path).unwrap(),
            "missing seal" => fs::remove_file(&seal_path).unwrap(),
            "corrupt seal" => fs::write(&seal_path, b"{}").unwrap(),
            "missing pair" => {
                fs::remove_file(&model_path).unwrap();
                fs::remove_file(&seal_path).unwrap();
            }
            "checked seal" => {
                let mut forged = seal.clone();
                forged.evidence_level = "checked".to_owned();
                fs::write(&seal_path, forged.to_json().unwrap()).unwrap();
            }
            _ => {
                let mut value: Value = serde_json::from_slice(&authority).unwrap();
                match fault {
                    "checked metadata" => value["evidence_level"] = json!("checked"),
                    "unsupported marker" => value["system_model_format"] = json!("unsupported.v9"),
                    "wrong supported marker" => {
                        value["system_model_format"] = json!("computwin.system-model.v1")
                    }
                    "missing format marker" => {
                        value.as_object_mut().unwrap().remove("system_model_format");
                    }
                    _ => value["system_model_format"] = json!({"malformed": true}),
                }
                save_json(&authority_path, &value);
            }
        }
        let output = validate(&graph, &[]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "accepted {fault}");
        assert!(
            stderr.contains(expected),
            "{fault}: expected {expected:?} in {stderr}"
        );
        fs::write(&model_path, &model).unwrap();
        fs::write(&seal_path, &seal_bytes).unwrap();
        fs::write(&authority_path, &authority).unwrap();
    }
    success(&validate(&graph, &[]));
}

#[test]
fn source_free_native_scope_warning_denial_and_authority_are_retained() {
    let root = tempfile::tempdir().unwrap();
    // A design whose racks are placed and whose cables are not still warns about cable reach; an
    // unplaced design reports it as information (RT-ARCH-808 finding 36). Built in place, as its
    // library paths are relative to its own directory.
    let graph = root.path().join("native.graph");
    success(
        &cli()
            .arg("build")
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../examples/designs/fat-tree-k4/design.v"),
            )
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap(),
    );
    let output = validate(&graph, &[]);
    success(&output);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    assert!(report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["check_name"] == "verify.CableLengthFeasibility"));
    let denied = validate(
        &graph,
        &[
            "--checks",
            "graph.no_partitions",
            "--deny-warning",
            "verify.CableLengthFeasibility",
        ],
    );
    assert!(
        !denied.status.success(),
        "native model warning disappeared behind graph-only filtering"
    );
    let report: Value = serde_json::from_slice(&denied.stdout).unwrap();
    assert_eq!(report["warning_denial"]["policy_satisfied"], false);
    assert_eq!(report["checks"].as_array().unwrap().len(), 1);
    let strict = validate(&graph, &["--require-checked"]);
    assert!(!strict.status.success());
    let report: Value = serde_json::from_slice(&strict.stdout).unwrap();
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(report["authority"]["policy_satisfied"], false);

    let machine_root = tempfile::tempdir().unwrap();
    let (machine, source) = build(machine_root.path(), "examples/designs/numa");
    fs::remove_dir_all(source).unwrap();
    let output = validate(&machine, &[]);
    success(&output);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["passed"], true,
        "standalone machine must retain native applicability scope"
    );
}
