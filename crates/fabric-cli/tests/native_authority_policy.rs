//! Authority policy contracts for native Verilog projects: evidence is always
//! diagnostic-only unless a checked certificate is requested, a display filter
//! cannot change it, and a strict workspace design is refused before any
//! output is created.

use crate::common;

use common::workspace_root;
use std::process::{Command, Output};

fn computwin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command.current_dir(workspace_root());
    command
}

fn minimal() -> &'static str {
    "examples/designs/minimal-leaf-spine/design.v"
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "decode validation JSON: {error}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn diagnostic_json_names_policy_and_evidence_level() {
    let output = computwin()
        .args(["validate", minimal(), "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report = json(&output);
    assert_eq!(report["authority"]["policy"], "diagnostic_review");
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(report["authority"]["policy_satisfied"], true);
}

#[test]
fn display_filter_cannot_hide_or_upgrade_diagnostic_authority() {
    let output = computwin()
        .args([
            "validate",
            minimal(),
            "--checks",
            "graph.no_partitions",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report = json(&output);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(
        report["display_filter"],
        serde_json::json!(["graph.no_partitions"])
    );

    // The strict policy is decided by the independently minted native
    // certificate, never by what the display filter selects.
    let strict = computwin()
        .args([
            "validate",
            minimal(),
            "--checks",
            "graph.no_partitions",
            "--require-checked",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(strict.status.success());
    let report = json(&strict);
    assert_eq!(report["authority"]["evidence_level"], "checked");
    assert_eq!(report["authority"]["policy_satisfied"], true);
    assert_eq!(
        report["display_filter"],
        serde_json::json!(["graph.no_partitions"])
    );
}

#[test]
fn design_records_typed_authority_and_strict_policy_fails_before_creating_a_workspace() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("diagnostic.workspace");
    let designed = computwin()
        .args(["design", minimal(), "-w"])
        .arg(&workspace)
        .output()
        .unwrap();
    assert!(designed.status.success());
    let authority: serde_json::Value = serde_json::from_slice(
        &std::fs::read(workspace.join("desired/authority.json")).expect("workspace authority"),
    )
    .unwrap();
    assert_eq!(authority["policy"], "diagnostic_review");
    assert_eq!(authority["persisted_evidence_level"], "diagnostic_only");
    assert_eq!(authority["checked_lineage_persisted"], false);

    let rejected_workspace = directory.path().join("strict.workspace");
    let rejected = computwin()
        .args(["design", minimal(), "--require-checked", "-w"])
        .arg(&rejected_workspace)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(
        !rejected_workspace.exists(),
        "strict design failure must precede workspace creation"
    );
}
