//! RT-ARCH-074 / RT-ARCH-650 / RT-ARCH-771: `computwin validate --format
//! validation-report-v1` emits the lossless `computwin.validation-report/v1`
//! wire, whose `passed` is the run's one verdict. `--format json` keeps its
//! existing schema. Any other `validation-report-*` selector is rejected.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use fabric_validate::report_wire::{
    ValidationReportWire, WireAuthorityPolicy, WireEvidenceLevel, WireU64,
};
use serde_json::Value;

const FORMAT: &str = "validation-report-v1";

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/validation-report-minimal-leaf-spine.json")
}

fn run(format: &str) -> Output {
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/minimal-leaf-spine/design.v");
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["validate", project.to_str().unwrap(), "--format", format])
        .output()
        .expect("run computwin validate")
}

/// The wire is exactly one stdout line; tracing may surround it.
fn wire_line(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<_> = stdout
        .lines()
        .filter(|line| line.starts_with("{\"schema\":"))
        .collect();
    assert_eq!(
        lines.len(),
        1,
        "expected one wire line\nstdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    lines[0].to_owned()
}

fn json_report(output: &Output) -> Value {
    let start = output.stdout.iter().position(|b| *b == b'{').unwrap();
    serde_json::Deserializer::from_slice(&output.stdout[start..])
        .into_iter::<Value>()
        .next()
        .unwrap()
        .unwrap()
}

fn u64_of(value: &Value) -> u64 {
    value.as_u64().expect("legacy JSON count is a u64 number")
}

#[test]
fn wire_carries_the_same_exact_ledger_as_legacy_json_and_reconciles() {
    let wire_output = run(FORMAT);
    let line = wire_line(&wire_output);
    let wire = ValidationReportWire::decode_json(&line)
        .unwrap_or_else(|error| panic!("CLI emitted an invalid wire: {error}\n{line}"));
    let legacy = json_report(&run("json"));

    // Every exact count agrees with the legacy JSON numbers.
    let s = &legacy["summary"];
    for (field, value) in [
        ("total", wire.summary.total),
        ("passed", wire.summary.passed),
        ("failed_errors", wire.summary.failed_errors),
        ("failed_warnings", wire.summary.failed_warnings),
        ("failed_informational", wire.summary.failed_informational),
        ("grouped_findings", wire.summary.grouped_findings),
        ("owned_findings", wire.summary.owned_findings),
    ] {
        assert_eq!(WireU64(u64_of(&s[field])), value, "summary.{field}");
    }
    assert_eq!(
        WireU64(u64_of(&legacy["omitted_findings"])),
        wire.omitted_findings
    );
    let categories = legacy["finding_categories"].as_array().unwrap();
    assert_eq!(categories.len(), wire.finding_categories.len());
    for (json, wire) in categories.iter().zip(&wire.finding_categories) {
        assert_eq!(json["check_name"], wire.check_name.as_str());
        assert_eq!(WireU64(u64_of(&json["count"])), wire.count);
        assert_eq!(
            WireU64(u64_of(&json["first_sequence"])),
            wire.first_sequence
        );
    }
    let groups = legacy["finding_groups"].as_array().unwrap();
    assert_eq!(groups.len(), wire.finding_groups.len());
    for (json, wire) in groups.iter().zip(&wire.finding_groups) {
        assert_eq!(WireU64(u64_of(&json["group_id"])), wire.group_id);
        assert_eq!(WireU64(u64_of(&json["count"])), wire.count);
        assert_eq!(
            json["evidence"],
            serde_json::to_value(wire.evidence).unwrap()
        );
    }

    // Consumer arithmetic over the real emitted wire equals the exact totals.
    let categorized: u128 = wire
        .finding_categories
        .iter()
        .map(|c| u128::from(c.count.0))
        .sum();
    let grouped: u128 = wire
        .finding_groups
        .iter()
        .map(|g| u128::from(g.count.0))
        .sum();
    // Categories classify every exact compact finding; ordinary failed base
    // checks are counted only in the summary. Native projects produce no
    // compact exact findings, so the ledger is empty and still reconciles.
    let legacy_categorized: u128 = categories
        .iter()
        .map(|c| u128::from(u64_of(&c["count"])))
        .sum();
    assert_eq!(categorized, legacy_categorized);
    assert_eq!(categorized, 0);
    assert!(
        categorized
            <= u128::from(
                wire.summary.failed_errors.0
                    + wire.summary.failed_warnings.0
                    + wire.summary.failed_informational.0
            )
    );
    assert_eq!(grouped, u128::from(wire.summary.grouped_findings.0));
    assert_eq!(wire.summary.grouped_findings, WireU64(0));
    assert_eq!(wire.checks_passed, wire.summary.failed_errors.0 == 0);
    assert_eq!(legacy["passed"], wire.passed);
    assert_eq!(
        legacy["authority"],
        serde_json::to_value(wire.authority).unwrap()
    );
    assert_eq!(wire.warning_denial, None);
}

#[test]
fn wire_output_is_the_checked_consumer_fixture() {
    let line = wire_line(&run(FORMAT));
    let mut emitted: Value = serde_json::from_str(&line).unwrap();
    // Wall-clock duration is the only nondeterministic field.
    assert!(emitted["duration_ms"].is_string());
    emitted["duration_ms"] = Value::String("0".into());
    let normalized = ValidationReportWire::decode_json(&emitted.to_string())
        .unwrap()
        .encode_json()
        .unwrap();
    if std::env::var_os("COMPUTWIN_BLESS_VALIDATION_REPORT_V3").is_some() {
        fs::write(golden_path(), format!("{normalized}\n")).unwrap();
    }
    let golden = fs::read_to_string(golden_path()).expect("read checked CLI wire fixture");
    assert_eq!(
        normalized,
        golden.trim_end(),
        "CLI wire output drifted from tests/fixtures/validation-report-minimal-leaf-spine.json"
    );
}

#[test]
fn graph_directory_validation_accepts_the_single_report_wire_format() {
    let directory = tempfile::tempdir().unwrap();
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/minimal-leaf-spine/design.v");
    let graph = directory.path().join("minimal.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["build", project.to_str().unwrap(), "-o"])
        .arg(&graph)
        .output()
        .unwrap();
    assert!(build.status.success());
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(&graph)
        .args(["--format", FORMAT])
        .output()
        .unwrap();
    assert!(output.status.success());
    let line = wire_line(&output);
    ValidationReportWire::decode_json(&line).expect("graph validation emits a valid wire");
}

#[test]
fn only_validation_report_v1_is_a_validation_report_format() {
    for other in [
        "validation-report-v2",
        "validation-report-v3",
        "validation-report",
    ] {
        let output = run(other);
        assert!(
            !output.status.success(),
            "format {other} must fail\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&format!("invalid value '{other}'")) && stderr.contains(FORMAT),
            "{stderr}"
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            !stdout.contains("\"schema\""),
            "another format must not emit a wire report\n{stdout}"
        );
    }
}

fn validate(input: &std::path::Path, extra: &[&str], format: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(input)
        .args(extra)
        .args(["--format", format])
        .output()
        .expect("run computwin validate")
}

/// RT-ARCH-771: a denied warning and an unmet authority policy fail the run
/// in every format, and the v3 wire carries the verdict and its reasons.
#[test]
fn every_format_reports_one_verdict_under_policy() {
    let directory = tempfile::tempdir().unwrap();
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/fat-tree-k4/design.v");
    let graph = directory.path().join("minimal.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["build", project.to_str().unwrap(), "-o"])
        .arg(&graph)
        .output()
        .unwrap();
    assert!(build.status.success());

    let denied = ["--deny-warning", "verify.CableLengthFeasibility"];
    let runs: [(&std::path::Path, &[&str]); 2] =
        [(&project, &denied), (&graph, &["--require-checked"])];
    for (input, extra) in runs {
        let context = format!("{} {extra:?}", input.display());
        let wire_output = validate(input, extra, FORMAT);
        assert_eq!(wire_output.status.code(), Some(1), "{context}: v3 exit");
        let wire = ValidationReportWire::decode_json(&wire_line(&wire_output))
            .unwrap_or_else(|error| panic!("{context}: {error}"));
        assert!(!wire.passed, "{context}: v3 passed");
        assert!(wire.checks_passed, "{context}: the checks themselves pass");

        let json_output = validate(input, extra, "json");
        assert_eq!(json_output.status.code(), Some(1), "{context}: json exit");
        let json = json_report(&json_output);
        assert_eq!(json["passed"], false, "{context}: json passed");
        assert_eq!(
            json["authority"],
            serde_json::to_value(wire.authority).unwrap(),
            "{context}"
        );

        if extra == denied {
            let denial = wire
                .warning_denial
                .as_ref()
                .expect("the report carries the denial");
            assert_eq!(denial.denied_check_names, ["verify.CableLengthFeasibility"]);
            assert!(!denial.policy_satisfied);
            assert_eq!(denial.violations.len(), 1);
            assert_eq!(
                denial.violations[0].check_name,
                "verify.CableLengthFeasibility"
            );
            assert!(wire.authority.policy_satisfied);
            assert_eq!(
                json["warning_denial"]["violations"][0]["count"].as_u64(),
                Some(denial.violations[0].count.0)
            );
        } else {
            assert_eq!(wire.warning_denial, None);
            assert_eq!(wire.authority.policy, WireAuthorityPolicy::RequireChecked);
            assert_eq!(
                wire.authority.evidence_level,
                WireEvidenceLevel::DiagnosticOnly
            );
            assert!(!wire.authority.policy_satisfied);
        }
        let text_output = validate(input, extra, "text");
        assert_eq!(text_output.status.code(), Some(1), "{context}: text exit");
        let text = String::from_utf8_lossy(&text_output.stdout);
        assert!(
            text.contains("Result: FAIL") && !text.contains("Result: PASS"),
            "{context}: {text}"
        );
    }
}

/// RT-ARCH-771: `--format` is parsed by clap for every validate input. A
/// typo is a usage error (exit 2) instead of silent text, and the value is
/// case-insensitive.
#[test]
fn format_values_are_checked_for_every_input() {
    let directory = tempfile::tempdir().unwrap();
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/minimal-leaf-spine/design.v");
    let graph = directory.path().join("minimal.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["build", project.to_str().unwrap(), "-o"])
        .arg(&graph)
        .output()
        .unwrap();
    assert!(build.status.success());
    for input in [project.as_path(), graph.as_path()] {
        for typo in ["jsno", "yaml"] {
            let output = validate(input, &[], typo);
            assert_eq!(output.status.code(), Some(2), "{typo}: {output:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains(&format!("invalid value '{typo}' for '--format")),
                "{stderr}"
            );
            assert!(output.stdout.is_empty(), "{typo} printed a report");
        }
        let output = validate(input, &[], "JSON");
        assert!(output.status.success(), "{output:?}");
        let report = json_report(&output);
        assert_eq!(report["passed"], true, "{report}");
        assert!(report["summary"].is_object(), "{report}");
    }
}

/// A copy of the direct fixture whose cable terminals use connector `Osfp`
/// while the server ports accept `LcDuplex`: the design does not compile.
fn osfp_direct_copy() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let specs_path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
    let cable = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "example.fiber.v1")
        .unwrap();
    for terminal in cable["terminals"].as_array_mut().unwrap() {
        terminal["connector"] = Value::String("Osfp".into());
    }
    fs::write(&specs_path, serde_json::to_vec(&specs).unwrap()).unwrap();
    dir
}

/// RT-ARCH-771: when the design does not compile, every machine format
/// prints the authoring-error document, not only an exact `json`.
#[test]
fn compile_failure_emits_the_authoring_document_for_every_machine_format() {
    let dir = osfp_direct_copy();
    let design = dir.path().join("design.v");
    for format in ["json", "JSON", FORMAT] {
        let output = validate(&design, &[], format);
        assert_eq!(output.status.code(), Some(1), "{format}: {output:?}");
        let document: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!(
                "{format}: stdout is not one JSON document: {error}\n{}",
                String::from_utf8_lossy(&output.stdout)
            )
        });
        assert_eq!(
            document["format"], "computwin.authoring-error.v1",
            "{format}: {document}"
        );
        assert!(
            !document["diagnostics"].as_array().unwrap().is_empty(),
            "{format}: {document}"
        );
    }
}

/// RT-ARCH-771: an unmet `--require-checked` fails the text result line, not
/// only the exit status, and the line names the unmet authority.
#[test]
fn require_checked_graph_text_prints_fail_with_the_authority_reason() {
    let directory = tempfile::tempdir().unwrap();
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/minimal-leaf-spine/design.v");
    let graph = directory.path().join("minimal.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["build", project.to_str().unwrap(), "-o"])
        .arg(&graph)
        .output()
        .unwrap();
    assert!(build.status.success());
    let output = validate(&graph, &["--require-checked"], "text");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("Result: PASS"), "{stdout}");
    let result = stdout
        .lines()
        .find(|line| line.starts_with("Result: FAIL"))
        .unwrap_or_else(|| panic!("no FAIL result line:\n{stdout}"));
    assert!(
        result.contains("require_checked") && result.contains("diagnostic_only"),
        "{result}"
    );
}

/// RT-ARCH-765: the v3 wire counts an accepted isolation finding and a
/// near-cap power budget as failed warnings, and denying either names it.
#[test]
fn validation_report_counts_producer_warnings() {
    let design = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/warning-disclosures/design.json");
    let output = validate(&design, &[], FORMAT);
    let wire: Value = serde_json::from_str(&wire_line(&output)).unwrap();
    assert_eq!(wire["summary"]["failed_warnings"], "10", "{wire}");
    for (name, count) in [
        ("verify.IsolationIndependence", "8"),
        ("verify.PowerBudgetNearCap", "1"),
    ] {
        let output = validate(&design, &["--deny-warning", name], FORMAT);
        assert!(!output.status.success(), "{name}");
        let wire: Value = serde_json::from_str(&wire_line(&output)).unwrap();
        assert_eq!(wire["passed"], false);
        assert_eq!(
            wire["warning_denial"]["violations"],
            serde_json::json!([{"check_name": name, "count": count}]),
            "{wire}"
        );
    }
}
