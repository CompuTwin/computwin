//! The native validate command runs the bounded fabric N-1 check only when
//! its exact identity is requested, against a Verilog project or a built
//! native graph directory.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const CHECK: &str = "graph.fabric_only_n_minus_1_resilience";

/// Single-homed leaf/spine example: removing any of its three switches
/// disconnects computers, so the opted-in check fails with three tested.
fn single_homed_project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("examples/designs/minimal-leaf-spine/design.v")
}

fn validate(path: &Path, checks: Option<&str>) -> (Output, Value) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command.args(["validate", path.to_str().unwrap(), "--format", "json"]);
    if let Some(checks) = checks {
        command.args(["--checks", checks]);
    }
    let output = command.output().unwrap();
    let report = parse_json(&output);
    (output, report)
}

fn parse_json(output: &Output) -> Value {
    let start = output.stdout.iter().position(|byte| *byte == b'{').unwrap();
    serde_json::Deserializer::from_slice(&output.stdout[start..])
        .into_iter::<Value>()
        .next()
        .unwrap()
        .unwrap()
}

fn optional_result(report: &Value) -> Option<&Value> {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["check_name"] == CHECK)
}

#[test]
fn cli_requires_exact_opt_in_for_the_n_minus_1_check() {
    let source = single_homed_project();

    let (default_output, default_report) = validate(&source, None);
    assert!(
        default_output.status.success(),
        "default diagnostic: {default_report}"
    );
    assert!(optional_result(&default_report).is_none());

    let (broad_output, broad_report) = validate(&source, Some("graph."));
    assert!(
        broad_output.status.success(),
        "broad presentation: {broad_report}"
    );
    assert!(optional_result(&broad_report).is_none());

    let partial = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args([
            "validate",
            source.to_str().unwrap(),
            "--checks",
            "graph.fabric_only_n_minus_1",
        ])
        .output()
        .unwrap();
    assert!(!partial.status.success());
    assert!(String::from_utf8_lossy(&partial.stderr).contains("unknown check name"));
}

#[test]
fn native_source_validation_can_opt_into_fabric_switch_removal() {
    let (output, report) = validate(&single_homed_project(), Some(CHECK));
    assert!(!output.status.success(), "single-homed example: {report}");
    let check = optional_result(&report).unwrap();
    assert_eq!(check["passed"], false);
    assert_eq!(check["details"]["switches_tested"], 3);
    assert_eq!(check["details"]["sampled"], false);
    assert_eq!(check["details"]["physical_panel_occupancy_assessed"], false);
}

#[test]
fn built_native_graph_can_opt_into_fabric_switch_removal() {
    let directory = tempfile::tempdir().unwrap();
    let saved = directory.path().join("native.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["build", single_homed_project().to_str().unwrap(), "-o"])
        .arg(&saved)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let (default_output, default_report) = validate(&saved, None);
    assert!(default_output.status.success(), "{default_report}");
    assert!(optional_result(&default_report).is_none());

    let (output, report) = validate(&saved, Some(CHECK));
    assert!(
        !output.status.success(),
        "saved single-homed graph: {report}"
    );
    let check = optional_result(&report).unwrap();
    assert_eq!(check["passed"], false);
    assert_eq!(check["details"]["switches_tested"], 3);
    assert_eq!(check["details"]["failed_switches"], 3);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
}
