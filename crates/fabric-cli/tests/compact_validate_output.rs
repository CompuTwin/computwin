//! End-to-end JSON and text contract coverage for validation output and
//! warning denial on native Verilog projects.
//!
//! The fixture is the minimal leaf/spine example. Native validation reports
//! its warning (`verify.CableLengthFeasibility`)
//! as an owned finding: no grouped exact-finding page is produced for native
//! projects, so every count below is an exact owned-finding count.

use crate::common;

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

const DENIED: &str = "verify.CableLengthFeasibility";

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn project() -> PathBuf {
    common::workspace_root().join("examples/designs/minimal-leaf-spine/design.v")
}

#[test]
fn build_preserves_each_normalized_rack_choice_at_both_expansion_budgets() {
    let root = tempfile::tempdir().unwrap();
    let checkout = common::workspace_root();
    let source = checkout.join("examples/designs/lane-shuffle-800g");
    let staged = root.path().join("source");
    std::fs::create_dir(&staged).unwrap();
    for file in ["design.v", "components.v"] {
        std::fs::copy(source.join(file), staged.join(file)).unwrap();
    }
    std::fs::copy(
        checkout.join("specifications/configured/lane-shuffle-800g.json"),
        staged.join("specifications.json"),
    )
    .unwrap();
    let constraints = std::fs::read_to_string(source.join("constraints.tcl")).unwrap();
    let fixed = "set_property RT_RACK_U 1 [get_cells eor]";
    assert!(constraints.contains(fixed));
    std::fs::write(
        staged.join("constraints.tcl"),
        constraints.replace(
            fixed,
            "set_property RT_ALLOWED_RACK_U {1 4} [get_cells eor]",
        ),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["specifications"] = serde_json::json!(["specifications.json"]);
    let entry = staged.join("design.json");
    std::fs::write(&entry, manifest.to_string()).unwrap();

    let build = |entry: &std::path::Path, graph: &std::path::Path| {
        computwin()
            .arg("build")
            .arg(entry)
            .arg("-o")
            .arg(graph)
            .output()
            .unwrap()
    };
    let design_path = staged.join("design.v");
    let design = std::fs::read_to_string(&design_path).unwrap();
    let top = "module design;\n    ls8_plane plane();\nendmodule";
    assert!(design.contains(top));
    std::fs::write(
        &design_path,
        design.replace(
            top,
            "module ls8_scope;\n    ls8_plane plane();\nendmodule\n\n\
             module ls8_paired;\n    ls8_plane plane(); ls8_plane other();\nendmodule\n\n\
             module design;\n    ls8_scope plane(); ls8_scope extra(); ls8_paired paired();\nendmodule",
        ),
    )
    .unwrap();
    let mut previous = None;
    for name in ["default", "bounded"] {
        if name == "bounded" {
            std::fs::write(&entry, manifest.to_string()).unwrap();
        }
        let model = root.path().join(name);
        let run = build(&entry, &model);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let (seal, stored) = common::verified_model(&model);
        assert!(seal.graph.is_none());
        let placements = stored.producer["resolution"]["selected_placements"]
            .as_array()
            .unwrap();
        assert_eq!(placements.len(), 4);
        for (placement, target) in placements.iter().zip([
            "extra/plane/eor",
            "paired/other/eor",
            "paired/plane/eor",
            "plane/plane/eor",
        ]) {
            assert_eq!(placement["target"], target);
            assert_eq!(placement["start_u"], 1);
        }
        if let Some(expected) = previous {
            assert_eq!(placements, &expected);
        }
        previous = Some(placements.clone());
    }

    for (name, source) in [
        ("nvl72", "examples/designs/nvl72-one-rack/design.v"),
        ("direct", "tests/fixtures/verilog/direct/design.v"),
    ] {
        let graph = root.path().join(name);
        let run = build(&checkout.join(source), &graph);
        let stderr = String::from_utf8(run.stderr).unwrap();
        assert!(run.status.success(), "{stderr}");
        assert!(!stderr.contains("Building a flat model"), "{stderr}");
        assert!(!graph.join("system-model.json").is_file());
        common::verified_model(&graph);
    }
}

fn parse_json_output(output: &Output) -> Value {
    // The CLI emits tracing lines around command output. Parse the first
    // complete JSON value so this test stays about the report contract.
    let json_start = output
        .stdout
        .iter()
        .position(|byte| *byte == b'{')
        .unwrap_or(output.stdout.len());
    serde_json::Deserializer::from_slice(&output.stdout[json_start..])
        .into_iter::<Value>()
        .next()
        .transpose()
        .and_then(|value| {
            value.ok_or_else(|| serde_json::Error::io(std::io::ErrorKind::UnexpectedEof.into()))
        })
        .unwrap_or_else(|error| {
            panic!(
                "parse computwin JSON report: {error}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            )
        })
}

/// A design whose racks are placed but whose cables are not, so `verify.CableLengthFeasibility`
/// still warns (an unplaced design reports it as information, RT-ARCH-808 finding 36).
fn warning_project() -> PathBuf {
    common::workspace_root().join("examples/designs/fat-tree-k4/design.v")
}

fn validate_json(checks: Option<&str>, denied_warning: Option<&str>) -> (Output, Value) {
    validate_json_of(project(), checks, denied_warning)
}

fn validate_json_of(
    design: PathBuf,
    checks: Option<&str>,
    denied_warning: Option<&str>,
) -> (Output, Value) {
    let mut command = computwin();
    command
        .arg("validate")
        .arg(design)
        .args(["--format", "json"]);
    if let Some(checks) = checks {
        command.args(["--checks", checks]);
    }
    if let Some(denied_warning) = denied_warning {
        command.args(["--deny-warning", denied_warning]);
    }
    let output = command.output().expect("run computwin validate");
    let report = parse_json_output(&output);
    assert_eq!(
        report["format"], VALIDATE_JSON_FORMAT,
        "validate --format json must name its format: {report}"
    );
    (output, report)
}

const VALIDATE_JSON_FORMAT: &str = "computwin.validate-json/v1";

#[test]
fn json_validation_output_names_its_format() {
    let (output, report) = validate_json(None, None);
    assert!(output.status.success());
    assert_eq!(report["format"], VALIDATE_JSON_FORMAT);
    // serde_json::Value sorts keys, so read the order from the raw bytes.
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 report");
    let json: String = stdout[stdout.find('{').expect("a JSON report")..]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    assert!(
        json.starts_with(r#"{"format":"computwin.validate-json/v1","#),
        "format is the first field: {stdout}"
    );
}

fn u64_field(value: &Value, field: &str) -> u64 {
    value
        .get(field)
        .unwrap_or_else(|| panic!("JSON value contains {field}"))
        .as_u64()
        .unwrap_or_else(|| panic!("JSON field {field} is an exact u64"))
}

fn failed_warning_names(report: &Value) -> Vec<&str> {
    report["checks"]
        .as_array()
        .expect("JSON checks is an array")
        .iter()
        .filter(|check| check["severity"] == "warning" && check["passed"] == false)
        .map(|check| check["check_name"].as_str().expect("check name"))
        .collect()
}

#[test]
fn validate_json_preserves_exact_totals() {
    let (output, report) = validate_json(None, None);
    assert!(output.status.success());
    assert_eq!(report["passed"], true);
    assert!(report["display_filter"].is_null());

    let summary = &report["summary"];
    assert_eq!(u64_field(summary, "failed_errors"), 0);
    // RT-ARCH-772: the eight single-homed node attachments are cable
    // bridges, reported as information rather than a pass; the unplaced design's cable reach
    // is the second information row (RT-ARCH-808 finding 36).
    assert_eq!(u64_field(summary, "failed_informational"), 2);
    let bridges = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["check_name"] == "graph.no_bridges")
        .expect("no_bridges check");
    assert_eq!(bridges["severity"], "info");
    // The row does not count the attachments (RT-ARCH-808 finding 15); they stay in the details.
    assert_eq!(
        bridges["message"],
        "no cable bridge between forwarding parts; single-homed endpoint attachments are in the JSON details (`--format json`)"
    );
    assert_eq!(
        bridges["details"]["endpoint_attachment_cable_bridges"], 8,
        "{bridges:#}"
    );
    // Nothing is placed, so cable reach is information, not a warning (RT-ARCH-808 finding 36).
    let warnings = failed_warning_names(&report);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(u64_field(summary, "failed_warnings"), 0);
    assert_eq!(u64_field(summary, "grouped_findings"), 0);
    assert_eq!(
        u64_field(summary, "total"),
        u64_field(summary, "grouped_findings") + u64_field(summary, "owned_findings"),
        "owned and grouped representation counts must cover the exact summary",
    );
    assert_eq!(
        u64_field(summary, "total"),
        report["checks"].as_array().unwrap().len() as u64
    );
    assert_eq!(u64_field(&report, "omitted_findings"), 0);
    assert!(report["finding_groups"].as_array().unwrap().is_empty());
    assert!(report["finding_categories"].as_array().unwrap().is_empty());
}

#[test]
fn warning_denial_uses_exact_category_count() {
    let (output, report) = validate_json_of(warning_project(), None, Some(DENIED));

    assert!(
        !output.status.success(),
        "the selected warning must fail validation\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert_eq!(report["passed"], false);
    assert!(
        report.get("exact_failed_counts").is_none(),
        "the private exact-count ledger must not leak into the JSON report schema",
    );
    assert_eq!(
        report["warning_denial"],
        serde_json::json!({
            "denied_check_names": [DENIED],
            "violations": [{"check_name": DENIED, "count": 1}],
            "policy_satisfied": false,
        }),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(DENIED) && stderr.contains("1 failed warning"),
        "the failure must identify the exact selected category count, got:\n{stderr}",
    );
}

#[test]
fn warning_denial_uses_unfiltered_ledger_without_widening_display_filter() {
    let (output, report) =
        validate_json_of(warning_project(), Some("graph.no_partitions"), Some(DENIED));

    assert!(
        !output.status.success(),
        "a display filter must not hide a denied warning"
    );
    assert_eq!(
        report["display_filter"],
        serde_json::json!(["graph.no_partitions"]),
        "warning policy must not widen the user's presentation filter",
    );
    assert!(report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|check| check["check_name"] == "graph.no_partitions"));
    assert_eq!(
        report["warning_denial"],
        serde_json::json!({
            "denied_check_names": [DENIED],
            "violations": [{"check_name": DENIED, "count": 1}],
            "policy_satisfied": false,
        }),
    );
}

fn assert_one_composed_failed_result(stdout: &str) {
    assert_eq!(
        stdout.matches("Result:").count(),
        1,
        "text validation must render one final validation result:\n{stdout}"
    );
    assert!(
        stdout.contains("Result: FAIL") && !stdout.contains("Result: PASS"),
        "the rendered result must compose the warning policy:\n{stdout}"
    );
    assert!(
        stdout.contains("Warning denial:")
            && stdout.contains(DENIED)
            && stdout.contains("1 failed warning finding(s)"),
        "the composed text verdict must retain exact denial evidence:\n{stdout}"
    );
}

#[test]
fn text_warning_denial_prints_one_composed_failed_result() {
    let output = computwin()
        .arg("validate")
        .arg(warning_project())
        .args(["--format", "text", "--deny-warning", DENIED])
        .output()
        .expect("run text warning-denial validation");
    assert!(
        !output.status.success(),
        "denied warning must fail text validation"
    );
    assert_one_composed_failed_result(&String::from_utf8_lossy(&output.stdout));
}

#[test]
fn persisted_graph_text_warning_denial_prints_one_composed_failed_result() {
    let directory = tempfile::tempdir().expect("create persisted graph fixture");
    let graph = directory.path().join("minimal.graph");
    let build = computwin()
        .arg("build")
        .arg(warning_project())
        .arg("-o")
        .arg(&graph)
        .output()
        .expect("build persisted graph fixture");
    assert!(
        build.status.success(),
        "build persisted graph fixture\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr),
    );

    let output = computwin()
        .arg("validate")
        .arg(&graph)
        .args(["--format", "text", "--deny-warning", DENIED])
        .output()
        .expect("run persisted graph warning-denial validation");
    assert!(
        !output.status.success(),
        "denied persisted-graph warning must fail validation"
    );
    assert_one_composed_failed_result(&String::from_utf8_lossy(&output.stdout));
}

#[test]
fn checks_filter_changes_only_displayed_checks() {
    let (full_output, full) = validate_json(None, None);
    assert!(full_output.status.success());

    let (filtered_output, filtered) = validate_json(Some("graph.no_partitions"), None);
    assert!(
        filtered_output.status.success(),
        "display filtering must retain the full passing state\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&filtered_output.stdout),
        String::from_utf8_lossy(&filtered_output.stderr),
    );
    assert_eq!(filtered["passed"], full["passed"]);
    assert_eq!(filtered["summary"], full["summary"]);
    assert_eq!(
        filtered["display_filter"],
        serde_json::json!(["graph.no_partitions"])
    );
    let shown = filtered["checks"].as_array().expect("filtered checks");
    assert!(!shown.is_empty());
    assert!(shown
        .iter()
        .all(|check| check["check_name"] == "graph.no_partitions"));
}

#[test]
fn filtered_text_labels_the_selection_and_keeps_the_full_verdict() {
    let output = computwin()
        .arg("validate")
        .arg(project())
        .args(["--format", "text", "--checks", DENIED])
        .output()
        .expect("run filtered text validation");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("text report is UTF-8");
    assert!(
        stdout.contains(DENIED) && !stdout.contains("graph.no_partitions"),
        "{stdout}"
    );
    assert!(stdout.contains("Result: PASS"), "{stdout}");
}

#[test]
fn text_validation_reports_each_authored_power_budget() {
    let datacenter = common::workspace_root().join("examples/designs/datacenter/design.json");
    let output = computwin()
        .args(["validate", datacenter.to_str().unwrap()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("Power budgets:"), "{stdout}");
    // Search only the power section: other report lines (for example the
    // cable reach warning's first example) may name the same scope.
    let line = stdout
        .lines()
        .skip_while(|line| !line.contains("Power budgets:"))
        .find(|line| line.contains("DC/HALL/compute_budget"))
        .unwrap_or_else(|| panic!("no power budget line\n{stdout}"));
    assert!(line.contains(" MW of 200.00 MW"), "{line}");
    assert!(line.contains("0.90 MW headroom"), "{line}");

    // A design without budgets prints no power section.
    let output = computwin()
        .args(["validate", project().to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&output.stdout).contains("Power budgets:"));
}

fn copy_tree(source: &std::path::Path, destination: &std::path::Path) {
    std::fs::create_dir_all(destination).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The minimal example with its spine specification marked as a stand-in,
/// once as a whole component and once for its first terminal's connector.
fn minimal_with_stand_in_spine(directory: &std::path::Path) -> PathBuf {
    let root = common::workspace_root();
    let example = root.join("examples/designs/minimal-leaf-spine");
    for name in ["design.v", "constraints.tcl"] {
        std::fs::copy(example.join(name), directory.join(name)).unwrap();
    }
    let mut specifications: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("specifications/illustrative.json")).unwrap(),
    )
    .unwrap();
    let spine = specifications["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "illustrative.spine16.v1")
        .expect("spine specification");
    spine["stand_ins"] = serde_json::json!([
        {"fact": "", "actual": "fixture spine chassis", "reason": "fixture stands in for an unmodeled chassis"},
        {"fact": "/terminals/0/connector", "actual": "fixture header", "reason": "no header connector in the catalog"}
    ]);
    // Both leaves share this specification, so the fact prints once.
    let leaf = specifications["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "illustrative.leaf16.v1")
        .expect("leaf specification");
    leaf["stand_ins"] = serde_json::json!([
        {"fact": "/terminals[id=p0,p1]/connector", "actual": "fixture leaf header", "reason": "fixture"}
    ]);
    leaf["omissions"] = serde_json::json!([
        {"part": "fixture fan tray", "quantity": 2, "reason": "fans are not modeled"}
    ]);
    // A cable stand-in proves cables are covered as well as devices.
    let fiber = specifications["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "illustrative.fiber.v1")
        .expect("fiber specification");
    fiber["stand_ins"] = serde_json::json!([
        {"fact": "", "actual": "fixture carrier traces", "reason": "fixture"}
    ]);
    std::fs::write(
        directory.join("specifications.json"),
        serde_json::to_string(&specifications).unwrap(),
    )
    .unwrap();
    // Manifest paths are relative, so the fixture carries its own libraries.
    for library in ["devices", "topologies"] {
        copy_tree(
            &root.join("libraries").join(library),
            &directory.join(library),
        );
    }
    let manifest = serde_json::json!({
        "format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
        "library_dirs": ["devices", "topologies"],
        "specifications": ["specifications.json"], "constraints": ["constraints.tcl"],
        "parameters": {}, "parameter_domains": {}, "objectives": []
    });
    std::fs::write(directory.join("design.json"), manifest.to_string()).unwrap();
    directory.join("design.json")
}

#[test]
fn text_validation_lists_every_stand_in_fact() {
    let directory = tempfile::tempdir().unwrap();
    let design = minimal_with_stand_in_spine(directory.path());
    let output = computwin()
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .args(["validate", design.to_str().unwrap()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(
        !stderr.lines().any(|line| {
            line.starts_with("stage_timing flat_view ")
                || line.starts_with("stage_timing graph_lowering ")
                || line.starts_with("stage_timing validate_flat_view ")
        }),
        "{stderr}"
    );
    assert!(
        stdout.contains(
            "Stand-ins (not known hardware facts): 4 entries, 22 instance facts on 19 components from 3 specifications"
        ),
        "{stdout}"
    );
    let whole = stdout
        .lines()
        .find(|line| line.contains("spine16") && line.contains("whole component"))
        .unwrap_or_else(|| panic!("no whole-component stand-in\n{stdout}"));
    assert!(whole.contains("spine"), "{whole}");
    assert!(whole.contains("illustrative.spine16.v1"), "{whole}");
    assert!(
        whole.contains("stands in for fixture spine chassis"),
        "{whole}"
    );
    assert!(
        whole.contains("fixture stands in for an unmodeled chassis"),
        "{whole}"
    );
    let connector = stdout
        .lines()
        .find(|line| line.contains("spine16") && line.contains(".connector = \""))
        .unwrap_or_else(|| panic!("no connector stand-in\n{stdout}"));
    // The authored substitute and the terminal id are named, not an index.
    assert!(
        connector.contains("illustrative.spine16.v1 (1 instance: spine): terminals[p0].connector = \"LcDuplex\" stands in for fixture header"),
        "{connector}"
    );

    let leaf_lines: Vec<&str> = stdout
        .lines()
        .filter(|line| line.contains("illustrative.leaf16.v1") && line.contains("stands in"))
        .collect();
    assert_eq!(
        leaf_lines,
        ["  ⚠ illustrative.leaf16.v1 (2 instances): terminals[id=p0,p1].connector = \"LcDuplex\" (2 facts) stands in for fixture leaf header; fixture"],
        "{stdout}"
    );

    let omissions: Vec<&str> = stdout
        .lines()
        .skip_while(|line| !line.starts_with("Omitted parts"))
        .take(2)
        .collect();
    assert_eq!(
        omissions,
        [
            "Omitted parts (real hardware the model leaves out): 4 parts on 2 components from 1 specifications",
            "  ⚠ illustrative.leaf16.v1 (2 instances): 2 × fixture fan tray per instance, 4 total; fans are not modeled",
        ],
        "{stdout}"
    );

    // A design without stand-ins prints no stand-in or omission section.
    let output = computwin()
        .args(["validate", project().to_str().unwrap()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("Stand-ins"));
    assert!(!stdout.contains("Omitted parts"));
}

fn assert_spine_stand_ins_json(stdout: &str) {
    let value: Value = serde_json::from_str(stdout).unwrap_or_else(|e| panic!("{e}\n{stdout}"));
    let spine = value["stand_ins"]["spine"]
        .as_array()
        .unwrap_or_else(|| panic!("no spine stand-ins\n{stdout}"));
    let facts: Vec<&str> = spine.iter().map(|f| f["fact"].as_str().unwrap()).collect();
    assert_eq!(facts, ["", "/terminals/0/connector"], "{stdout}");
    assert_eq!(spine[1]["actual"], "fixture header");
    assert_eq!(spine[1]["specification_id"], "illustrative.spine16.v1");
    let omissions = value["omissions"]
        .as_object()
        .unwrap_or_else(|| panic!("no omissions\n{stdout}"));
    assert_eq!(omissions.len(), 2, "{stdout}");
    for parts in omissions.values() {
        assert_eq!(
            parts,
            &serde_json::json!([{"specification_id": "illustrative.leaf16.v1",
                "part": "fixture fan tray", "quantity": 2, "reason": "fans are not modeled"}])
        );
    }
}

#[test]
fn json_and_persisted_validation_report_stand_ins() {
    let directory = tempfile::tempdir().unwrap();
    let design = minimal_with_stand_in_spine(directory.path());
    let (_tmp_archive, _seal, stored) = common::build_physical_archive(&design);
    let flat = stored.fabric().unwrap();
    let expected_stand_ins = serde_json::to_value(&flat.component_stand_ins).unwrap();
    let expected_omissions = serde_json::to_value(&flat.component_omissions).unwrap();
    let source_json = || {
        let output = computwin()
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .args(["validate", design.to_str().unwrap(), "--format", "json"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.lines().any(|line| {
                line.starts_with("stage_timing flat_view ")
                    || line.starts_with("stage_timing graph_lowering ")
                    || line.starts_with("stage_timing validate_flat_view ")
            }),
            "{stderr}"
        );
        assert_spine_stand_ins_json(&String::from_utf8_lossy(&output.stdout));
        let value = parse_json_output(&output);
        assert_eq!(value["stand_ins"], expected_stand_ins);
        assert_eq!(value["omissions"], expected_omissions);
    };
    source_json();

    let graph = directory.path().join("fabric.graph");
    let built = computwin()
        .args([
            "build",
            design.to_str().unwrap(),
            "-o",
            graph.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let output = computwin()
        .env("COMPUTWIN_YOSYS", "/unavailable")
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .args(["validate", graph.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    assert_spine_stand_ins_json(&String::from_utf8_lossy(&output.stdout));
    let detached = parse_json_output(&output);
    assert_eq!(detached["stand_ins"], expected_stand_ins);
    assert_eq!(detached["omissions"], expected_omissions);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("stage_timing validate_flat_view "),
        "{stderr}"
    );
    let output = computwin()
        .args(["validate", graph.to_str().unwrap()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Stand-ins (not known hardware facts):"),
        "{stdout}"
    );
    assert!(
        stdout.contains("terminals[p0].connector = \"LcDuplex\" stands in for fixture header"),
        "{stdout}"
    );

    source_json();

    // Unmarked designs carry no stand-in key.
    let output = computwin()
        .args(["validate", project().to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    let value = parse_json_output(&output);
    assert!(value.get("stand_ins").is_none());
}

#[test]
fn target_describe_reports_stand_ins_per_specification() {
    let directory = tempfile::tempdir().unwrap();
    let design = minimal_with_stand_in_spine(directory.path());
    let graph = directory.path().join("fabric.graph");
    let built = computwin()
        .args([
            "build",
            design.to_str().unwrap(),
            "-o",
            graph.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );

    let output = computwin()
        .args(["target", "describe", graph.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    let description = parse_json_output(&output);
    assert_eq!(description["format"], "computwin.target-description.v1");
    // One top-level summary covers every component, not only device groups.
    for group in description["hardware_groups"].as_array().unwrap() {
        assert!(group.get("stand_ins").is_none(), "{group}");
    }
    // A group whose specification carries stand-ins is never reported known;
    // describe and brief agree. Hosts carry no stand-ins and stay known.
    let output = computwin()
        .args(["target", "brief", graph.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    let brief = parse_json_output(&output);
    assert_eq!(brief["format"], "computwin.target-programming-brief.v1");
    assert_eq!(brief["version"], 1);
    // Evidence URIs differ per process, so compare everything else.
    let without_examples = |groups: &Value| {
        let mut groups = groups.clone();
        for group in groups.as_array_mut().unwrap() {
            group.as_object_mut().unwrap().remove("example");
        }
        groups
    };
    assert_eq!(
        without_examples(&brief["hardware_groups"]),
        without_examples(&description["hardware_groups"])
    );
    let state = |id: &str| {
        let groups: Vec<&Value> = description["hardware_groups"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|group| group["specification"]["id"] == id)
            .collect();
        assert!(!groups.is_empty(), "no group for {id}");
        let states: std::collections::BTreeSet<String> = groups
            .iter()
            .map(|group| group["specification"]["state"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(states.len(), 1, "{id}: {states:?}");
        for group in &groups {
            assert!(group["specification"]["sha256"].is_string(), "{group}");
            assert!(group["specification"]["definition"].is_object(), "{group}");
        }
        states.into_iter().next().unwrap()
    };
    assert_eq!(state("illustrative.spine16.v1"), "stand_in");
    assert_eq!(state("illustrative.leaf16.v1"), "stand_in");
    let known: Vec<&Value> = description["hardware_groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|group| group["specification"]["state"] == "known")
        .collect();
    assert!(!known.is_empty(), "the host groups stay known");
    let summary = &description["stand_ins"];
    // Spine and leaves plus all 16 fiber cables.
    assert_eq!(summary["entries"], 4);
    assert_eq!(summary["instance_facts"], 22);
    assert_eq!(summary["components"], 19);
    let leaf = summary["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|specification| specification["specification_id"] == "illustrative.leaf16.v1")
        .expect("leaf stand-ins");
    assert_eq!(leaf["instances"], 2);
    let entries = leaf["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["selector"], "/terminals[id=p0,p1]/connector");
    assert_eq!(entries[0]["actual"], "fixture leaf header");
    let facts: Vec<&str> = entries[0]["facts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|fact| fact["display"].as_str().unwrap())
        .collect();
    assert_eq!(
        facts,
        ["terminals[p0].connector", "terminals[p1].connector"]
    );
    assert_eq!(entries[0]["facts"][0]["authored"], "LcDuplex");
    let fiber = summary["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|specification| specification["specification_id"] == "illustrative.fiber.v1")
        .expect("cables are covered");
    let fiber_cable = fiber["example_instance"].as_str().unwrap().to_owned();
    let omissions = &description["omissions"];
    assert_eq!(omissions["parts"], 4);
    assert_eq!(
        omissions["totals"],
        serde_json::json!([{"part": "fixture fan tray", "quantity": 4}])
    );

    let output = computwin()
        .args(["target", "describe", graph.to_str().unwrap()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Stand-ins (not known hardware facts): 4 entries, 22 instance facts on 19 components from 3 specifications"),
        "{stdout}"
    );
    // The same lines as `validate`.
    assert!(
        stdout.contains(r#"  ⚠ illustrative.leaf16.v1 (2 instances): terminals[id=p0,p1].connector = "LcDuplex" (2 facts) stands in for fixture leaf header; fixture"#),
        "{stdout}"
    );

    // Inspect (and MCP inspect_component) carries the component's stand-ins.
    let output = computwin()
        .args(["target", "inspect", graph.to_str().unwrap()])
        .args(["--entity", r#"{"kind":"device","path":"spine"}"#, "--json"])
        .output()
        .unwrap();
    let reply = parse_json_output(&output);
    let entries = reply["detail"]["stand_ins"]
        .as_array()
        .expect("spine stand-ins");
    let selectors: Vec<&str> = entries
        .iter()
        .map(|entry| entry["selector"].as_str().unwrap())
        .collect();
    assert_eq!(selectors, ["", "/terminals/0/connector"]);
    assert_eq!(entries[1]["facts"][0]["display"], "terminals[p0].connector");
    // The spine's whole-component stand-in covers every spec-derived
    // property; the model's own record identity and placement stay known.
    let spine = &reply["detail"]["properties"];
    for name in ["node_kind", "height_u"] {
        assert_eq!(spine[name]["state"], "stand_in", "{name}: {spine}");
        assert_eq!(spine[name]["stand_in"]["actual"], "fixture spine chassis");
        assert_eq!(spine[name]["stand_in"]["fact"], "");
    }
    for name in ["configured_gpu_count", "capacity_bytes"] {
        assert_ne!(spine[name]["state"], "known", "{name}: {spine}");
    }
    for name in ["rack_id", "hierarchy_ancestry", "specification_id"] {
        if spine[name]["state"] != "unknown" {
            assert_eq!(spine[name]["state"], "known", "{name}: {spine}");
        }
    }
    let output = computwin()
        .args(["target", "query", graph.to_str().unwrap()])
        .args(["--operation", "list", "--arguments"])
        .arg(r#"{"kinds":["fabric_port"],"owner_path":"spine","page_size":100}"#)
        .arg("--json")
        .output()
        .unwrap();
    let port = parse_json_output(&output)["items"][0]["entity"].clone();
    assert_eq!(port["kind"], "fabric_port", "{port}");
    let output = computwin()
        .args(["target", "inspect", graph.to_str().unwrap(), "--entity"])
        .arg(port.to_string())
        .arg("--json")
        .output()
        .unwrap();
    let port = parse_json_output(&output)["detail"]["properties"].clone();
    for name in ["port_index", "direction_hint"] {
        assert_eq!(port[name]["state"], "stand_in", "{name}: {port}");
    }
    // Exact path; this inspection must succeed. The server has no stand-ins.
    let output = computwin()
        .args(["target", "inspect", graph.to_str().unwrap()])
        .args([
            "--entity",
            r#"{"kind":"device","path":"hosts[0]/server"}"#,
            "--json",
        ])
        .output()
        .unwrap();
    let reply = parse_json_output(&output);
    assert!(reply["detail"].get("stand_ins").is_none(), "{reply}");
    for (name, property) in reply["detail"]["properties"].as_object().unwrap() {
        assert_ne!(property["state"], "stand_in", "{name}");
    }
    // The leaves' stand-ins cover only terminal connectors, which no device
    // property reports, so the leaf's properties stay known.
    let output = computwin()
        .args(["target", "inspect", graph.to_str().unwrap()])
        .args(["--entity", r#"{"kind":"device","path":"leaf_a"}"#, "--json"])
        .output()
        .unwrap();
    let reply = parse_json_output(&output);
    assert_eq!(reply["detail"]["properties"]["node_kind"]["state"], "known");
    assert_eq!(reply["detail"]["properties"]["height_u"]["state"], "known");

    // A cable carries its own stand-ins; a leaf its omissions.
    let output = computwin()
        .args(["target", "inspect", graph.to_str().unwrap(), "--entity"])
        .arg(serde_json::json!({"kind": "cable", "id": fiber_cable}).to_string())
        .arg("--json")
        .output()
        .unwrap();
    let reply = parse_json_output(&output);
    assert_eq!(
        reply["detail"]["stand_ins"][0]["actual"],
        "fixture carrier traces"
    );
    for name in ["length_m", "medium", "strand_count"] {
        assert_eq!(
            reply["detail"]["properties"][name]["state"], "stand_in",
            "{name}"
        );
    }
    let output = computwin()
        .args(["target", "inspect", graph.to_str().unwrap()])
        .args(["--entity", r#"{"kind":"device","path":"leaf_a"}"#, "--json"])
        .output()
        .unwrap();
    let reply = parse_json_output(&output);
    assert_eq!(reply["detail"]["omissions"][0]["quantity"], 2);
}

/// Copy examples/designs/designer-shuffle into `directory`, applying `mutate` to
/// each specification component, and build it into a graph.
fn designer_shuffle_with(directory: &std::path::Path, mutate: impl Fn(&mut Value)) -> PathBuf {
    let root = common::workspace_root();
    let example = root.join("examples/designs/designer-shuffle");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(example.join("design.json")).unwrap()).unwrap();
    let source = directory.join("source");
    std::fs::create_dir(&source).unwrap();
    for field in ["sources", "specifications"] {
        for file in manifest[field].as_array_mut().unwrap() {
            let path = example.join(file.as_str().unwrap());
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if field == "specifications" {
                let mut specification: Value =
                    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                for component in specification["components"].as_array_mut().unwrap() {
                    mutate(component);
                }
                std::fs::write(source.join(&name), specification.to_string()).unwrap();
            } else {
                std::fs::copy(&path, source.join(&name)).unwrap();
            }
            *file = Value::String(name);
        }
    }
    // The generation lock pins the example's generator output, not this copy.
    manifest.as_object_mut().unwrap().remove("generation_locks");
    std::fs::write(source.join("design.json"), manifest.to_string()).unwrap();
    let graph = directory.join("shuffle.graph");
    let output = computwin()
        .arg("build")
        .arg(source.join("design.json"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    graph
}

#[test]
fn target_inspects_rack_stand_ins_and_omissions() {
    let directory = tempfile::tempdir().unwrap();
    let graph = designer_shuffle_with(directory.path(), |component| {
        if component["id"] == "configured.designer-shuffle-rack.v1" {
            component["stand_ins"] = serde_json::json!([
                {"fact": "", "actual": "fixture open frame", "reason": "fixture stands in for an unmodeled frame"}
            ]);
            component["omissions"] = serde_json::json!([
                {"part": "fixture shuffle board", "quantity": 1, "reason": "not modeled"}
            ]);
        }
    });
    let output = computwin()
        .args(["target", "query"])
        .arg(&graph)
        .args([
            "--operation",
            "list",
            "--arguments",
            r#"{"kinds":["rack"]}"#,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let listed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["entity"].clone())
            .collect::<Vec<_>>(),
        vec![serde_json::json!({"kind":"rack","path":"rack"})]
    );
    let output = computwin()
        .args(["target", "inspect"])
        .arg(&graph)
        .args(["--entity", r#"{"kind":"rack","path":"rack"}"#, "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let inspected: Value = serde_json::from_slice(&output.stdout).unwrap();
    let detail = &inspected["detail"];
    assert_eq!(detail["properties"]["node_kind"]["value"], "rack");
    assert_eq!(
        detail["properties"]["specification_id"]["value"],
        "configured.designer-shuffle-rack.v1"
    );
    assert_eq!(detail["stand_ins"][0]["selector"], "", "{detail}");
    assert_eq!(detail["stand_ins"][0]["actual"], "fixture open frame");
    assert_eq!(
        detail["omissions"][0]["part"], "fixture shuffle board",
        "{detail}"
    );
    let destination = directory.path().join("racks.jsonl");
    let output = computwin()
        .args(["target", "export"])
        .arg(&graph)
        .args(["--kind", "rack", "--output"])
        .arg(&destination)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rows: Vec<Value> = std::fs::read_to_string(&destination)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["entity"]["kind"], "rack", "{}", rows[0]);
}

#[test]
fn cable_assemblies_are_inspectable_as_cables() {
    let directory = tempfile::tempdir().unwrap();
    let graph = directory.path().join("fabric.graph");
    let design = common::workspace_root().join("examples/designs/designer-shuffle/design.json");
    let built = computwin()
        .args([
            "build",
            design.to_str().unwrap(),
            "-o",
            graph.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let (model, _) = common::inspect_sealed_fixture(&graph);
    let assembly = &model["cable_assemblies"][0];
    let id = assembly["id"].as_str().expect("an assembly");
    let output = computwin()
        .args(["target", "inspect", graph.to_str().unwrap(), "--entity"])
        .arg(serde_json::json!({"kind": "cable", "id": id}).to_string())
        .arg("--json")
        .output()
        .unwrap();
    let reply = parse_json_output(&output);
    let properties = &reply["detail"]["properties"];
    assert_eq!(properties["medium"]["value"], assembly["medium"]);
    if let Some(nm) = assembly["length_nm"].as_u64() {
        assert_eq!(
            properties["length_m"]["value"].as_f64(),
            Some(nm as f64 / 1e9)
        );
    }
    assert_eq!(
        properties["assembly_terminals"]["value"].as_f64(),
        Some(assembly["terminals"].as_array().unwrap().len() as f64)
    );
}

/// Two racks, each with a host and one leaf per plane, joined inside each
/// rack by a crosslink: a plane-isolation violation accepted as a warning.
/// The checked-in fixture: two planes crossed inside both racks, accepted
/// with `RT_CONTRACT_SEVERITY warning`, under a net power cap at 91.7%.
fn warning_disclosures_design() -> PathBuf {
    common::workspace_root().join("tests/fixtures/verilog/warning-disclosures/design.json")
}

#[test]
fn validation_reports_isolation_findings_accepted_as_warnings() {
    let design = warning_disclosures_design();
    let output = computwin()
        .args(["validate", design.to_str().unwrap()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("Isolation findings (accepted with RT_CONTRACT_SEVERITY warning): 8"),
        "{stdout}"
    );
    // The crossing links name where the planes join, and each shared element is listed.
    assert!(
        stdout.contains("  ⚠ plane contract independent_planes: crossing_link: link net/rack_a/leaf_a/p2 - net/rack_a/leaf_b/p2 over net/rack_a/cross joins planes plane0 and plane1"),
        "{stdout}"
    );
    assert!(
        stdout.contains("  ⚠ plane contract independent_planes: shared_element: switch net/rack_a/leaf_a is in planes plane0, plane1"),
        "{stdout}"
    );
    assert!(
        stdout.contains("  ⚠ plane contract independent_planes: shared_element: cable net/rack_b/cross is in planes plane0, plane1"),
        "{stdout}"
    );
    let output = computwin()
        .args(["validate", design.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    let value = parse_json_output(&output);
    let findings = value["isolation_findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 8);
    let of_kind = |kind: &str| {
        findings
            .iter()
            .filter(|f| f["kind"] == kind)
            .collect::<Vec<_>>()
    };
    let shared = of_kind("shared_element");
    assert_eq!(shared.len(), 6);
    assert!(shared.iter().all(|f| f["contract"] == "independent_planes"
        && f["severity"] == "warning"
        && f["planes"] == serde_json::json!(["plane0", "plane1"])));
    assert_eq!(
        shared
            .iter()
            .filter(|f| f["element_kind"] == "switch")
            .count(),
        4
    );
    assert_eq!(
        shared
            .iter()
            .filter(|f| f["element_kind"] == "cable")
            .count(),
        2
    );
    let crossing = of_kind("crossing_link");
    assert_eq!(crossing.len(), 2);
    assert_eq!(
        crossing[0]["ports"],
        serde_json::json!(["net/rack_a/leaf_a/p2", "net/rack_a/leaf_b/p2"])
    );
    assert_eq!(
        crossing[0]["assembly"],
        serde_json::json!(["net/rack_a/cross"])
    );
}

#[test]
fn inspect_and_built_model_carry_accepted_isolation_findings() {
    let directory = tempfile::tempdir().unwrap();
    let design = warning_disclosures_design();
    let graph = directory.path().join("crossed.graph");
    let output = computwin()
        .args([
            "build",
            design.to_str().unwrap(),
            "-o",
            graph.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    use fabric_engine::model_store::{self, Seal};
    let model_file = graph.join("model.sqlite");
    let seal =
        Seal::from_json(&std::fs::read(graph.join("trust/model.sqlite.json")).unwrap()).unwrap();
    let mut persisted = model_store::read_sealed(&model_file, &seal).unwrap();
    assert!(!graph.join("system-model.json").exists());
    assert_eq!(
        persisted.producer["isolation_encoding"],
        "computwin.isolation-findings.v1"
    );
    let findings = persisted.producer["isolation_constraints"]["findings"]
        .as_array()
        .unwrap();
    assert_eq!(findings.len(), 8);
    assert_eq!(findings[0]["kind"], "shared_element");

    let inspect = |path: &std::path::Path| {
        let output = computwin().arg("inspect").arg(path).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        parse_json_output(&output)
    };
    let source = inspect(&design);
    assert_eq!(
        source["producer_facts"]["isolation_encoding"],
        "computwin.isolation-findings.v1"
    );
    assert_eq!(
        &source["producer_facts"]["isolation_constraints"]["findings"],
        &persisted.producer["isolation_constraints"]["findings"]
    );
    for subject in [&graph, &model_file] {
        let summary = inspect(subject);
        assert_eq!(
            &summary["producer_facts"]["isolation_constraints"]["findings"],
            &source["producer_facts"]["isolation_constraints"]["findings"],
            "{}",
            subject.display()
        );
    }
    persisted.producer.get_mut("isolation_constraints").unwrap()["findings"]
        .as_array_mut()
        .unwrap()
        .pop()
        .unwrap();
    rusqlite::Connection::open(&model_file)
        .unwrap()
        .execute(
            "update assessment set result=?1 where name='isolation_constraints'",
            [persisted.producer["isolation_constraints"].to_string()],
        )
        .unwrap();
    let output = computwin().arg("inspect").arg(&graph).output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("system model integrity mismatch"));
}

#[test]
fn sealed_disclosure_totals_match_flat_above_the_expansion_bound() {
    let directory = tempfile::tempdir().unwrap();
    let design = minimal_with_stand_in_spine(directory.path());
    let (_tmp_archive, _seal, stored) = common::build_physical_archive(&design);
    let flat = stored.fabric().unwrap();
    let expected_stand_ins = serde_json::to_value(
        fabric_model::stand_ins::summarize(&flat.component_stand_ins)
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let expected_omissions = serde_json::to_value(
        fabric_model::omissions::summarize(&flat.component_omissions)
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(expected_stand_ins["instance_facts"], 22);
    assert_eq!(expected_omissions["parts"], 4);

    let graph = directory.path().join("fabric.graph");
    let built = computwin()
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    std::fs::rename(&design, directory.path().join("hidden.json")).unwrap();
    let inspected = parse_json_output(&computwin().arg("inspect").arg(&graph).output().unwrap());
    assert!(inspected.get("expansion_budget").is_none());
    assert!(inspected["instances"].as_u64().unwrap() > 1);
    assert!(inspected["graph"].is_null());

    for command in ["describe", "brief"] {
        let output = computwin()
            .args(["target", command])
            .arg(&graph)
            .arg("--json")
            .output()
            .unwrap();
        let document = parse_json_output(&output);
        assert_eq!(document["stand_ins"], expected_stand_ins, "{command}");
        assert_eq!(document["omissions"], expected_omissions, "{command}");
    }
}

/// Describe, brief (with preserved evidence) and export receipts, for a model
/// with stand-in groups and omissions, match their contract v7 schemas.
#[test]
fn target_documents_validate_against_contract_schemas() {
    use fabric_dev_context::contract::{validate_contract, DecodeOptions, CONTRACT_BASE};
    let check = |schema: &str, value: &Value| {
        validate_contract(
            &format!("{CONTRACT_BASE}{schema}"),
            value,
            DecodeOptions {
                max_bytes: usize::MAX,
                ..DecodeOptions::default()
            },
        )
        .unwrap_or_else(|error| panic!("{schema}: {error}\n{value}"));
    };
    let directory = tempfile::tempdir().unwrap();
    let design = minimal_with_stand_in_spine(directory.path());
    let graph = directory.path().join("fabric.graph");
    let built = computwin()
        .args(["build", design.to_str().unwrap(), "-o"])
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let run = |args: &[&str]| {
        let output = computwin().args(args).output().unwrap();
        parse_json_output(&output)
    };
    let graph_arg = graph.to_str().unwrap();
    let description = run(&["target", "describe", graph_arg, "--json"]);
    assert!(description["stand_ins"].is_object() && description["omissions"].is_object());
    check("target-description.schema.json", &description);
    let evidence = directory.path().join("evidence.json");
    let brief = run(&[
        "target",
        "brief",
        graph_arg,
        "--json",
        "--evidence-output",
        evidence.to_str().unwrap(),
    ]);
    assert!(brief["evidence"].is_object(), "{brief}");
    check("target-brief.schema.json", &brief);
    check("target-evidence-receipt.schema.json", &brief["evidence"]);
    let sealed_bytes = std::fs::read(graph.join("model.sqlite")).unwrap();
    assert_eq!(std::fs::read(&evidence).unwrap(), sealed_bytes);
    let seal: Value =
        serde_json::from_slice(&std::fs::read(graph.join("trust/model.sqlite.json")).unwrap())
            .unwrap();
    assert_eq!(
        brief["evidence"]["sha256"],
        format!("sha256:{}", seal["sha256"].as_str().unwrap())
    );
    let existing = computwin()
        .args(["target", "brief", graph_arg, "--json", "--evidence-output"])
        .arg(&evidence)
        .output()
        .unwrap();
    assert!(!existing.status.success());
    assert!(existing.stdout.is_empty());
    assert_eq!(std::fs::read(&evidence).unwrap(), sealed_bytes);
    let export = directory.path().join("export.jsonl");
    let receipt = run(&[
        "target",
        "export",
        graph_arg,
        "--kind",
        "device",
        "--kind",
        "relation",
        "--output",
        export.to_str().unwrap(),
    ]);
    check("target-export-receipt.schema.json", &receipt);
    // The schemas are closed: another brief version or an unlisted field is rejected.
    let mut previous = brief.clone();
    previous["format"] = serde_json::json!("computwin.target-programming-brief.v2");
    previous["version"] = serde_json::json!(2);
    let mut extended = description.clone();
    extended["contract_version"] = serde_json::json!(1);
    for (schema, value) in [
        ("target-brief.schema.json", previous),
        ("target-description.schema.json", extended),
    ] {
        assert!(validate_contract(
            &format!("{CONTRACT_BASE}{schema}"),
            &value,
            DecodeOptions {
                max_bytes: usize::MAX,
                ..DecodeOptions::default()
            },
        )
        .is_err());
    }
}

/// Copy tests/fixtures/verilog/warning-disclosures into `root`, mirroring the
/// repository layout its manifest's relative paths need, with the net power
/// cap set to `cap` milliwatts. Returns the copied design.json.
fn warning_disclosures(root: &std::path::Path, cap: Option<u64>) -> PathBuf {
    let repo = common::workspace_root();
    let copy_dir = |from: &std::path::Path, to: &std::path::Path| {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
            }
        }
    };
    copy_dir(
        &repo.join("libraries/devices"),
        &root.join("libraries/devices"),
    );
    std::fs::create_dir_all(root.join("specifications")).unwrap();
    std::fs::copy(
        repo.join("specifications/illustrative.json"),
        root.join("specifications/illustrative.json"),
    )
    .unwrap();
    let fixture = root.join("tests/fixtures/verilog/warning-disclosures");
    copy_dir(
        &repo.join("tests/fixtures/verilog/warning-disclosures"),
        &fixture,
    );
    if let Some(cap) = cap {
        let path = fixture.join("constraints.tcl");
        let script = std::fs::read_to_string(&path).unwrap();
        assert!(script.contains("RT_MAX_POWER_MILLIWATTS 2400000000 "));
        std::fs::write(
            &path,
            script.replace(
                "RT_MAX_POWER_MILLIWATTS 2400000000 ",
                &format!("RT_MAX_POWER_MILLIWATTS {cap} "),
            ),
        )
        .unwrap();
    }
    fixture.join("design.json")
}

/// The `net` power budget line of `computwin validate` on the fixture.
fn net_budget_line(cap: u64) -> String {
    let root = tempfile::tempdir().unwrap();
    let design = warning_disclosures(root.path(), Some(cap));
    let output = computwin()
        .args(["validate", design.to_str().unwrap()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
        .lines()
        .find(|line| line.contains(" net  "))
        .unwrap_or_else(|| panic!("no net budget line: {stdout}"))
        .to_owned()
}

#[test]
fn power_budget_percentage_never_contradicts_the_near_cap_flag() {
    // 80.28%: rounded up to one decimal, never "80%" beside the flag.
    let line = net_budget_line(2_740_400_000);
    assert!(
        line.contains("(80.3%, 540.40 kW headroom, configured)  above 80% of cap"),
        "{line}"
    );
    // 80.04% rounds up to 80.1%, still above the threshold.
    let line = net_budget_line(2_748_600_000);
    assert!(
        line.contains("(80.1%, ") && line.contains("above 80% of cap"),
        "{line}"
    );
    // Exactly 80% is not flagged.
    let line = net_budget_line(2_750_000_000);
    assert!(
        line.contains("(80.0%, 550.00 kW headroom, configured)")
            && !line.contains("above 80% of cap"),
        "{line}"
    );
    // The fixture as checked in.
    let line = net_budget_line(2_400_000_000);
    assert!(
        line.contains(
            "2200.00 kW of 2400.00 kW (91.7%, 200.00 kW headroom, configured)  above 80% of cap"
        ),
        "{line}"
    );
}

#[test]
fn power_budget_verdict_does_not_overflow_on_large_caps() {
    // cap * 80 wraps to 16 in u64.
    let line = net_budget_line(922_337_203_685_477_581);
    assert!(
        line.contains("2.20 MW of 922337203.69 MW (0.1%, ") && !line.contains("above 80% of cap"),
        "{line}"
    );
}

#[test]
fn validating_a_source_and_its_built_graph_reports_identical_disclosures() {
    let directory = tempfile::tempdir().unwrap();
    let design = warning_disclosures_design();
    let graph = directory.path().join("fixture.graph");
    let output = computwin()
        .args([
            "build",
            design.to_str().unwrap(),
            "-o",
            graph.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = |subject: &std::path::Path| {
        let output = computwin()
            .args(["validate", subject.to_str().unwrap(), "--format", "json"])
            .output()
            .unwrap();
        parse_json_output(&output)
    };
    let (source, built) = (json(&design), json(&graph));
    for key in [
        "stand_ins",
        "omissions",
        "isolation_findings",
        "power_budgets",
    ] {
        assert_eq!(source.get(key), built.get(key), "{key}");
    }
    assert_eq!(built["isolation_findings"].as_array().unwrap().len(), 8);
    assert_eq!(
        built["power_budgets"],
        serde_json::json!([{
            "scope": "net",
            "basis": "configured",
            "used_milliwatts": 2_200_000_000u64,
            "effective_cap_milliwatts": 2_400_000_000u64,
            "headroom_milliwatts": 200_000_000u64,
            "percent_of_cap_tenths": 917,
            "near_cap_threshold_percent": 80,
            "near_cap": true
        }])
    );
    for subject in [&design, &graph] {
        let output = computwin()
            .args(["validate", subject.to_str().unwrap()])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("Power budgets:"), "{stdout}");
        assert!(
            stdout.contains(
                "2200.00 kW of 2400.00 kW (91.7%, 200.00 kW headroom, configured)  above 80% of cap"
            ),
            "{stdout}"
        );
        assert!(
            stdout.contains("Isolation findings (accepted with RT_CONTRACT_SEVERITY warning): 8"),
            "{stdout}"
        );
    }
}

/// RT-ARCH-765: an accepted isolation finding and a near-cap power budget are
/// failed warning rows in build and in source and graph validate, counted in
/// the summary and selectable by `--deny-warning`.
#[test]
fn producer_warnings_are_counted_and_deniable_in_build_and_validate() {
    let directory = tempfile::tempdir().unwrap();
    let design = warning_disclosures_design();
    let graph = directory.path().join("fixture.graph");
    let output = computwin()
        .args([
            "build",
            design.to_str().unwrap(),
            "-o",
            graph.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in ["verify.IsolationIndependence", "verify.PowerBudgetNearCap"] {
        assert!(stdout.contains(name), "{stdout}");
    }
    assert!(stdout.contains("10 warnings, 0 errors)"), "{stdout}");
    for subject in [&design, &graph] {
        let output = computwin()
            .args(["validate", subject.to_str().unwrap(), "--format", "json"])
            .output()
            .unwrap();
        let report = parse_json_output(&output);
        let warnings = failed_warning_names(&report);
        // One row per accepted finding (8), one near-cap row, and the cable-length row.
        for (name, count) in [
            ("verify.IsolationIndependence", 8),
            ("verify.PowerBudgetNearCap", 1),
        ] {
            assert_eq!(
                warnings.iter().filter(|n| **n == name).count(),
                count,
                "{name}: {warnings:?}"
            );
        }
        assert_eq!(u64_field(&report["summary"], "failed_warnings"), 10);
        let row = report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["check_name"] == "verify.PowerBudgetNearCap")
            .unwrap();
        assert_eq!(row["details"], report["power_budgets"][0]);
    }
    for name in ["verify.IsolationIndependence", "verify.PowerBudgetNearCap"] {
        let output = computwin()
            .args(["validate", graph.to_str().unwrap(), "--deny-warning", name])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{name}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("denied selected warning(s)"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn validation_reports_term_latency_findings() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let example = root.join("examples/designs/lane-shuffle-two-stage");
    let directory = tempfile::tempdir().unwrap();
    let staged = directory.path();
    for file in ["design.v", "components.v"] {
        std::fs::copy(example.join(file), staged.join(file)).unwrap();
    }
    let specifications = "lane-shuffle-two-stage.json";
    std::fs::copy(
        root.join("specifications/configured").join(specifications),
        staged.join(specifications),
    )
    .unwrap();
    let constraints = std::fs::read_to_string(example.join("constraints.tcl")).unwrap();
    std::fs::write(
        staged.join("constraints.tcl"),
        constraints.replace("RT_MAX_LATENCY_PS 30000000", "RT_MAX_LATENCY_PS 1"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(example.join("design.json")).unwrap()).unwrap();
    manifest["specifications"] = serde_json::json!([specifications]);
    let design = staged.join("design.json");
    std::fs::write(&design, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let warn_archive = tempfile::tempdir().unwrap();
    let built_warn = fabric_engine::model_store::physical::build_archive(
        &design,
        warn_archive.path(),
        fabric_model::optical::ConstraintMode::Warn,
        false,
    )
    .unwrap();
    let latency_bounds = built_warn.checks.latency.unwrap();
    let findings: Vec<_> = latency_bounds.findings().collect();
    assert_eq!(findings.len(), 1);
    assert_eq!(
        findings[0].state,
        fabric_model::latency::LatencyState::OverBound
    );
    let expected = serde_json::to_value(findings).unwrap();
    let messages = latency_bounds.messages();
    let graph = staged.join("fabric.graph");
    let built = computwin()
        .arg("build")
        .arg(&design)
        .args(["--constraints", "warn", "-o"])
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let stdout = String::from_utf8_lossy(&built.stdout);
    for message in &messages {
        assert!(stdout.contains(&format!("warning: {message}")), "{stdout}");
    }
    for input in [&design, &graph, &graph.join("model.sqlite")] {
        let output = computwin()
            .arg("validate")
            .arg(input)
            .args(["--constraints", "warn", "--format", "json"])
            .output()
            .unwrap();
        let report = parse_json_output(&output);
        assert_eq!(report["latency_findings"], expected, "{input:?}");
        let output = computwin()
            .arg("validate")
            .arg(input)
            .args(["--constraints", "warn"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        for message in &messages {
            assert!(stdout.contains(&format!("warning: {message}")), "{stdout}");
        }
    }
}

/// RT-ARCH-764: omitted-part totals are checked sums. Two leaves omitting
/// 2^63 parts each overflow u64; validate fails in text and JSON alike with
/// a precise message instead of panicking or wrapping to an undercount.
#[test]
fn validate_rejects_omitted_part_totals_that_overflow() {
    let directory = tempfile::tempdir().unwrap();
    let design = minimal_with_stand_in_spine(directory.path());
    let path = directory.path().join("specifications.json");
    let mut specifications: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    specifications["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "illustrative.leaf16.v1")
        .unwrap()["omissions"][0]["quantity"] = serde_json::json!(9223372036854775808_u64);
    std::fs::write(&path, specifications.to_string()).unwrap();

    for format in [None, Some("json")] {
        let mut command = computwin();
        command.args(["validate", design.to_str().unwrap()]);
        if let Some(format) = format {
            command.args(["--format", format]);
        }
        let output = command.output().unwrap();
        let all = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.status.success(), "{format:?} passed\n{all}");
        assert!(
            all.contains("omitted part totals overflow u64"),
            "{format:?}\n{all}"
        );
        assert!(!all.contains("panicked"), "{format:?}\n{all}");
    }
}

/// RT-ARCH-812: a short between declared domains is an error, unless one plane contract with
/// RT_CONTRACT_SEVERITY warning covers the domains it joins: the author accepted that shared
/// risk, no_partitions says so, and verify.IsolationIndependence still discloses it as a warning.
#[test]
fn a_short_between_declared_domains_is_accepted_only_under_a_warning_contract() {
    let root = tempfile::tempdir().unwrap();
    let design = warning_disclosures(root.path(), None);
    let run = |design: &std::path::Path| {
        let output = computwin()
            .args(["validate", design.to_str().unwrap()])
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    };
    let row = |stdout: &str, name: &str| {
        stdout
            .lines()
            .find(|line| line.contains(name))
            .unwrap_or_else(|| panic!("no {name} row: {stdout}"))
            .to_owned()
    };

    // The fixture as checked in: the planes are joined and the contract accepts it.
    let (passed, stdout) = run(&design);
    assert!(passed, "{stdout}");
    let partitions = row(&stdout, "graph.no_partitions");
    assert!(partitions.contains("PASS"), "{partitions}");
    assert!(
        partitions.contains("short between declared reachability domains accepted")
            && partitions.contains("plane0, plane1")
            && partitions.contains("accepted by plane contract independent_planes"),
        "{partitions}"
    );
    assert!(
        stdout
            .lines()
            .any(|line| line.contains("⚠ verify.IsolationIndependence")),
        "{stdout}"
    );

    // The same fixture with the contract's severity set to error: the short is an error.
    let constraints = design.with_file_name("constraints.tcl");
    let script = std::fs::read_to_string(&constraints).unwrap();
    assert!(script.contains("RT_CONTRACT_SEVERITY warning"));
    std::fs::write(
        &constraints,
        script.replace("RT_CONTRACT_SEVERITY warning", "RT_CONTRACT_SEVERITY error"),
    )
    .unwrap();
    // The design is then refused outright, before any graph exists to hold a short: the error
    // contract is a hard constraint. The unit tests of graph.no_partitions cover the short Error
    // with no accepted group (crates/fabric-validate/tests/graph_tests.rs).
    let output = computwin()
        .args(["validate", design.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("plane contract independent_planes"),
        "{stderr}"
    );
}

#[test]
fn exact_power_budget_membership_survives_a_graph_free_seal() {
    use fabric_engine::{build::power_membership, model_store};
    use std::fs;

    let projects = tempfile::tempdir().unwrap();
    let inspect = |path: &std::path::Path, limit| {
        computwin()
            .env("COMPUTWIN_YOSYS", "/disabled/source-free-yosys")
            .arg("inspect")
            .arg(path)
            .args(["--power-budget", "net", "--member-limit", limit])
            .output()
            .unwrap()
    };
    let compare = |pair: &str, wanted: [&str; 2]| {
        let author = tempfile::tempdir().unwrap();
        let design = warning_disclosures(author.path(), None);
        let hdl = design.with_file_name("design.v");
        let source = fs::read_to_string(&hdl).unwrap();
        fs::write(
            &hdl,
            source.replace(
                "module network;",
                "(* rt_spec=\"fixture.rack.v1\" *) module reserve_rack; endmodule\n\
                 module network; reserve_rack rack_c();",
            ),
        )
        .unwrap();
        if pair != "explicit" {
            let tcl = design.with_file_name("constraints.tcl");
            let source = fs::read_to_string(&tcl).unwrap();
            fs::write(
                &tcl,
                source.replace(
                    "[concat [get_cells net/rack_a] [get_cells net/rack_b]]",
                    &format!("[get_cells -regexp {{^net/rack_[{pair}]$}}]"),
                ),
            )
            .unwrap();
        }
        let graph = projects.path().join(pair);
        let built = computwin()
            .arg("build")
            .arg(&design)
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let path = graph.join(model_store::MODEL_FILE);
        let integrity =
            model_store::Seal::from_json(&fs::read(graph.join("trust/model.sqlite.json")).unwrap())
                .unwrap();
        assert!(integrity.graph.is_none());
        common::assert_source_anchor_rebuilds(&design, &integrity);
        author.close().unwrap();
        let reopened = model_store::read_sealed(&path, &integrity).unwrap();
        let read = inspect(&path, "2");
        assert!(
            read.status.success(),
            "{}",
            String::from_utf8_lossy(&read.stderr)
        );
        let mut read: fabric_model::power::PowerBudgetAssessment =
            serde_json::from_slice(&read.stdout).unwrap();
        assert_eq!(
            read.members
                .iter()
                .map(|row| row.cell.as_str())
                .collect::<Vec<_>>(),
            wanted
        );
        assert!(read.members.iter().all(|row| row.count == 1
            && row.power_milliwatts == 1_100_000_000
            && row.specification == "fixture.rack.v1"));
        let mut expected: fabric_model::power::PowerBudgetAssessment =
            serde_json::from_value(reopened.producer["power_budgets"]["assessments"][0].clone())
                .unwrap();
        expected.members.clear();
        read.members.clear();
        assert_eq!(read, expected);

        let too_small = inspect(&path, "1");
        assert!(!too_small.status.success());
        assert!(String::from_utf8_lossy(&too_small.stderr)
            .contains("power budget net has 2 members, limit 1"));

        (reopened, path)
    };
    let (mut stored, ab_sqlite) = compare("ab", ["net/rack_a", "net/rack_b"]);
    let (other, _) = compare("ac", ["net/rack_a", "net/rack_c"]);
    let (explicit, _) = compare("explicit", ["net/rack_a", "net/rack_b"]);
    assert_eq!(
        explicit.producer[power_membership::FACT]["scopes"]["net"]["explicit"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    assert_eq!(
        stored.producer["power_budgets"],
        other.producer["power_budgets"]
    );
    assert_ne!(
        stored.producer[power_membership::FACT],
        other.producer[power_membership::FACT]
    );
    assert!(stored.producer[power_membership::FACT]["nodes"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|node| node["runs"].as_array().unwrap())
        .any(|run| run[0][1].as_u64().unwrap() - run[0][0].as_u64().unwrap() == 2));

    let write = |name: &str, mutate: &dyn Fn(&rusqlite::Connection)| {
        let dir = projects.path().join(name);
        fs::create_dir_all(dir.join("trust")).unwrap();
        let path = dir.join(model_store::MODEL_FILE);
        fs::copy(&ab_sqlite, &path).unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        mutate(&db);
        drop(db);
        let seal = model_store::physical::seal(&path).unwrap();
        fs::write(dir.join("trust/model.sqlite.json"), seal.to_json().unwrap()).unwrap();
        path
    };
    let mut wrong_budgets = stored.producer["power_budgets"].clone();
    wrong_budgets["assessments"][0]["members"][0]["power_milliwatts"] = serde_json::json!(1);
    let invalid = inspect(
        &write("wrong-rate", &|db| {
            db.execute(
                "update assessment set result=?1 where name='power_budgets'",
                [wrong_budgets.to_string()],
            )
            .unwrap();
        }),
        "2",
    );
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
    let invalid_stderr = String::from_utf8_lossy(&invalid.stderr);
    assert!(
        invalid_stderr.contains("stored power-budget members disagree with the grouped assessment"),
        "{invalid_stderr}"
    );

    let first_scope = stored.producer[power_membership::FACT]["scopes"]["net"]["sets"][0]
        .as_str()
        .unwrap()
        .to_owned();
    stored.producer.get_mut(power_membership::FACT).unwrap()["nodes"][first_scope]["runs"][0][0]
        [1] = serde_json::json!(4294967295u32);
    let invalid_membership = stored.producer[power_membership::FACT].to_string();
    let invalid = inspect(
        &write("invalid", &|db| {
            db.execute(
                "update assessment set result=?1 where name=?2",
                [&invalid_membership, power_membership::FACT],
            )
            .unwrap();
        }),
        "2",
    );
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
    let invalid_stderr = String::from_utf8_lossy(&invalid.stderr);
    assert!(
        invalid_stderr.contains("invalid stored power-budget cell run"),
        "{invalid_stderr}"
    );

    let old_path = write("old", &|db| {
        db.execute(
            "delete from assessment where name=?1",
            [power_membership::FACT],
        )
        .unwrap();
    });
    let validated = computwin().arg("validate").arg(&old_path).output().unwrap();
    assert!(!validated.status.success());
    assert!(String::from_utf8_lossy(&validated.stderr)
        .contains("exact power-budget membership was not stored in this model"));
    let old = inspect(&old_path, "2");
    assert!(!old.status.success());
    assert!(old.stdout.is_empty());
    assert!(String::from_utf8_lossy(&old.stderr)
        .contains("exact power-budget membership was not stored in this model"));
}
