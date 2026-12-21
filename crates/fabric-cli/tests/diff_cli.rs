//! Integration tests for the `racktwin diff` subcommand.
//!
//! `diff <desired> <observed>` expands/loads both inputs to comparable form,
//! runs the same `reconcile()` engine the workspace `plan` command uses, and
//! prints the resulting plan (human text by default, JSON with `--format json`).

use std::path::Path;
use std::process::Command;

fn computwin() -> Command {
    // Cargo sets CARGO_BIN_EXE_<name> for integration tests of this crate.
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn workspace_root() -> &'static Path {
    // crates/fabric-cli -> repo root
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn native_fixture() -> std::path::PathBuf {
    workspace_root().join("tests/fixtures/verilog/direct/design.v")
}

fn native_plan(output: std::process::Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("successful diff stdout must contain only JSON")
}

const RACK_CHOICE_REFUSAL: &str = "the choice among permitted rack-unit placements (RT_ALLOWED_RACK_U, RT_PREFERRED_RACK_U) is not yet composed (step 6)";

fn scoped_rack_source(dir: &Path, fixed: bool, multi: bool, length: u32) -> std::path::PathBuf {
    use std::fs;

    fs::create_dir(dir).unwrap();
    for (origin, target) in [
        ("libraries/devices/fabric.v", "devices.v"),
        ("specifications/illustrative.json", "devices.json"),
    ] {
        fs::copy(workspace_root().join(origin), dir.join(target)).unwrap();
    }
    let mut design = r#"
(* rt_spec="illustrative.rack42.v1" *)
module repeated_rack(inout wire up);
    wire [15:0] ports;
    wire a, b;
    assign ports[2] = up;
    rt_leaf16 leaf(.p(ports));
    rt_server left(.uplink(a));
    rt_server right(.uplink(b));
    rt_fiber #(.LENGTH_MM(2000)) cable_a(.a(a), .b(ports[0]));
    rt_fiber #(.LENGTH_MM(3000)) cable_b(.a(b), .b(ports[1]));
endmodule
"#
    .to_owned();
    if multi {
        design.push_str(&format!(
            r#"
module scope(inout wire a, b);
    repeated_rack rack(.up(a));
    repeated_rack other(.up(b));
endmodule
module design;
    wire a,b,c,d;
    wire [15:0] ports;
    scope first(.a(a), .b(b));
    scope second(.a(c), .b(d));
    rt_spine16 spine(.p(ports));
    rt_fiber #(.LENGTH_MM({length})) first_a(.a(a), .b(ports[0]));
    rt_fiber #(.LENGTH_MM(1000)) first_b(.a(b), .b(ports[1]));
    rt_fiber #(.LENGTH_MM(1000)) second_a(.a(c), .b(ports[2]));
    rt_fiber #(.LENGTH_MM(1000)) second_b(.a(d), .b(ports[3]));
endmodule
"#
        ));
    } else {
        design.push_str(&format!(
            r#"
module scope(inout wire up);
    repeated_rack rack(.up(up));
endmodule
module design;
    wire a,b;
    scope first(.up(a));
    scope second(.up(b));
    rt_fiber #(.LENGTH_MM({length})) across(.a(a), .b(b));
endmodule
"#
        ));
    }
    fs::write(dir.join("design.v"), design).unwrap();
    let choice = if fixed {
        "RT_RACK_U 1"
    } else {
        "RT_ALLOWED_RACK_U {1 4}"
    };
    fs::write(
        dir.join("constraints.tcl"),
        format!(
            "current_block repeated_rack {{\n    set_property {choice} [get_cells right]\n}}\n"
        ),
    )
    .unwrap();
    let input = dir.join("design.json");
    fs::write(&input, r#"{"format":"computwin.design.v1","top":"design","sources":["design.v","devices.v"],"specifications":["devices.json"],"constraints":["constraints.tcl"]}"#).unwrap();
    input
}

fn mix_rack_scope_parents(input: &Path) {
    let path = input.with_file_name("design.v");
    let source = std::fs::read_to_string(&path).unwrap();
    let module = "module scope(inout wire a, b);";
    let top = "    scope first(.a(a), .b(b));
    scope second(.a(c), .b(d));";
    assert!(source.contains(module) && source.contains(top));
    let source = source
        .replace(
            module,
            "module one_path(inout wire up);
    repeated_rack rack(.up(up));
endmodule

module scope(inout wire a, b);",
        )
        .replace(
            top,
            "    one_path first(.up(a));
    one_path second(.up(b));
    scope paired(.a(c), .b(d));",
        );
    std::fs::write(path, source).unwrap();
}

fn budget_one(_input: &Path) {}

#[test]
fn native_diff_composes_a_choice_one_path_below_each_repeated_parent() {
    use fabric_reconcile::{
        fabric_to_observed, reconcile_at, Diff, ReconcileLinkScope, ReconcileOptions, ReconcilePlan,
    };

    let root = tempfile::tempdir().unwrap();
    let desired = scoped_rack_source(&root.path().join("desired"), false, false, 1000);
    let observed = scoped_rack_source(&root.path().join("observed"), true, false, 2000);
    struct LoweredSample {
        fabric: fabric_model::FabricDef,
        resolution: fabric_engine::verilog_resolution::ResolutionEvidence,
    }
    let flat = |path: &Path| {
        let (_archive, _seal, stored) = crate::common::build_physical_archive(path);
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(
                fabric_engine::term_graph::producer_fact(&stored, "resolution")
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
        LoweredSample {
            fabric: stored.fabric().unwrap(),
            resolution,
        }
    };
    let (flat_desired, flat_observed) = (flat(&desired), flat(&observed));
    assert_eq!(
        flat_desired
            .resolution
            .selected_placements
            .iter()
            .map(|choice| (choice.target.as_str(), choice.start_u))
            .collect::<Vec<_>>(),
        [("first/rack/right", 1), ("second/rack/right", 1)]
    );
    budget_one(&desired);
    budget_one(&observed);
    let graph = root.path().join("sealed.graph");
    let compare = |a: &Path, b: &Path, fa, fb| {
        let output = computwin()
            .arg("diff")
            .args([a, b])
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&output.stderr).contains("it is read by the flat compile"));
        let actual: ReconcilePlan = serde_json::from_value(native_plan(output)).unwrap();
        assert_eq!(actual.summary.matched, 4);
        let [Diff::Conflict { evidence, .. }] = actual.diffs.as_slice() else {
            panic!("expected the exact across-cable conflict: {actual:?}");
        };
        let observation = fabric_to_observed(fb, evidence.clone()).unwrap();
        let expected = reconcile_at(
            fa,
            &observation,
            &ReconcileOptions {
                lens: actual.lens,
                stale_days: 90,
            },
            ReconcileLinkScope::ExternalOnly,
            actual.generated_at,
        );
        assert_eq!(actual, expected);
    };
    compare(
        &desired,
        &observed,
        &flat_desired.fabric,
        &flat_observed.fabric,
    );
    let build = computwin()
        .arg("build")
        .arg(&observed)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(graph.join("model.sqlite").is_file());
    std::fs::rename(observed.parent().unwrap(), root.path().join("retired")).unwrap();
    compare(
        &desired,
        &graph,
        &flat_desired.fabric,
        &flat_observed.fabric,
    );
    compare(
        &graph,
        &desired,
        &flat_observed.fabric,
        &flat_desired.fabric,
    );
}

#[test]
fn native_diff_composes_sibling_rack_choices_below_each_repeated_parent() {
    use fabric_reconcile::{
        fabric_to_observed, reconcile_at, Diff, ReconcileLinkScope, ReconcileOptions, ReconcilePlan,
    };

    let root = tempfile::tempdir().unwrap();
    let desired = scoped_rack_source(&root.path().join("desired"), false, true, 1000);
    let observed = scoped_rack_source(&root.path().join("observed"), false, true, 2000);
    for input in [&desired, &observed] {
        let path = input.with_file_name("constraints.tcl");
        let mut tcl = std::fs::read_to_string(&path).unwrap();
        tcl.push_str("set_property RT_RACK_U 4 [get_cells second/other/right]\n");
        std::fs::write(path, tcl).unwrap();
    }
    struct LoweredSample {
        fabric: fabric_model::FabricDef,
        resolution: fabric_engine::verilog_resolution::ResolutionEvidence,
    }
    let flat = |path: &Path| {
        let (_archive, _seal, stored) = crate::common::build_physical_archive(path);
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(
                fabric_engine::term_graph::producer_fact(&stored, "resolution")
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
        LoweredSample {
            fabric: stored.fabric().unwrap(),
            resolution,
        }
    };
    let (flat_desired, flat_observed) = (flat(&desired), flat(&observed));
    let selections = [
        ("first/other/right", 1, false),
        ("first/rack/right", 1, false),
        ("second/other/right", 4, true),
        ("second/rack/right", 1, false),
    ];
    for lowered in [&flat_desired, &flat_observed] {
        let actual: Vec<_> = lowered
            .resolution
            .selected_placements
            .iter()
            .map(|choice| (choice.target.as_str(), choice.start_u, choice.pinned))
            .collect();
        assert_eq!(actual, selections);
    }
    budget_one(&desired);
    budget_one(&observed);

    let compare = |a: &Path, b: &Path, fa, fb| {
        let output = computwin()
            .arg("diff")
            .args([a, b])
            .args(["--format", "json"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains("it is read by the flat compile"),
            "{stderr}"
        );
        let actual: ReconcilePlan = serde_json::from_value(native_plan(output)).unwrap();
        let [Diff::Conflict { evidence, .. }] = actual.diffs.as_slice() else {
            panic!("expected one changed cable length: {actual:?}");
        };
        let expected = reconcile_at(
            fa,
            &fabric_to_observed(fb, evidence.clone()).unwrap(),
            &ReconcileOptions {
                lens: actual.lens,
                stale_days: 90,
            },
            ReconcileLinkScope::ExternalOnly,
            actual.generated_at,
        );
        assert_eq!(expected.summary.matched, 11);
        assert_eq!(actual, expected);
    };
    compare(
        &desired,
        &observed,
        &flat_desired.fabric,
        &flat_observed.fabric,
    );

    let graph = root.path().join("sealed.graph");
    let build = computwin()
        .arg("build")
        .arg(&observed)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(!graph.join("meta.json").exists());
    std::fs::rename(observed.parent().unwrap(), root.path().join("retired")).unwrap();
    compare(
        &desired,
        &graph,
        &flat_desired.fabric,
        &flat_observed.fabric,
    );
    compare(
        &graph,
        &desired,
        &flat_observed.fabric,
        &flat_desired.fabric,
    );

    let seal = fabric_engine::model_store::Seal::from_json(
        &std::fs::read(graph.join("trust/model.sqlite.json")).unwrap(),
    )
    .unwrap();
    let stored =
        fabric_engine::model_store::read_sealed(&graph.join("model.sqlite"), &seal).unwrap();
    assert_eq!(
        fabric_engine::term_graph::producer_fact(&stored, "resolution")
            .unwrap()
            .unwrap(),
        serde_json::to_value(&flat_observed.resolution).unwrap(),
    );
    let reader = fabric_engine::scoped_records::ScopedRecords::new(stored.into()).unwrap();
    for (target, _, _) in selections {
        let scope = reader
            .placement(target.rsplit_once('/').unwrap().0)
            .unwrap();
        let fabric = reader.fabric(&scope).unwrap();
        assert_eq!(
            fabric.device_rack_placements[target],
            flat_observed.fabric.device_rack_placements[target],
        );
    }

    // Changing only the pin makes one of the four choice slots infeasible.
    let constraints = desired.with_file_name("constraints.tcl");
    let script = std::fs::read_to_string(&constraints).unwrap();
    let pin = "RT_RACK_U 4 [get_cells second/other/right]";
    assert!(script.contains(pin));
    std::fs::write(
        &constraints,
        script.replace(pin, "RT_RACK_U 2 [get_cells second/other/right]"),
    )
    .unwrap();
    let contract = "RT_RACK_U 2 on second/other/right is outside its permitted rack units";
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&desired).unwrap()).unwrap();
    manifest.as_object_mut().unwrap().remove("resource_budgets");
    std::fs::write(&desired, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let flat_error = fabric_engine::model_store::physical::build_archive(
        &desired,
        scratch.path(),
        Default::default(),
        false,
    )
    .err()
    .unwrap();
    assert!(
        format!("{flat_error:#}").contains(contract),
        "{flat_error:#}"
    );
    budget_one(&desired);
    let output = computwin()
        .arg("diff")
        .args([&desired, &graph])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && output.stdout.is_empty(),
        "{stderr}"
    );
    assert!(stderr.contains(contract), "{stderr}");
    assert!(
        !stderr.contains("it is read by the flat compile"),
        "{stderr}"
    );
    assert!(!stderr.contains(RACK_CHOICE_REFUSAL), "{stderr}");
}

#[test]
fn native_diff_resolves_mixed_parent_rack_choices_at_both_budgets() {
    let root = tempfile::tempdir().unwrap();
    let desired = scoped_rack_source(&root.path().join("desired"), false, true, 1000);
    let observed = scoped_rack_source(&root.path().join("observed"), true, true, 1000);
    mix_rack_scope_parents(&desired);
    mix_rack_scope_parents(&observed);
    let diff = || {
        computwin()
            .arg("diff")
            .args([&desired, &observed])
            .args(["--format", "json"])
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .output()
            .unwrap()
    };
    for limited in [false, true] {
        if limited {
            budget_one(&desired);
        }
        let output = diff();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains(RACK_CHOICE_REFUSAL)
                && !stderr.contains("lower_link_requests_realize"),
            "{stderr}"
        );
        let actual = native_plan(output);
        assert_eq!(actual["summary"]["matched"], 12, "{actual}");
        assert_eq!(actual["diffs"], serde_json::json!([]));
    }

    let source = desired.with_file_name("design.v");
    let design = std::fs::read_to_string(&source)
        .unwrap()
        .replace(".uplink(b)", ".uplink()");
    std::fs::write(source, design).unwrap();
    let output = diff();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && output.stdout.is_empty(),
        "{stderr}"
    );
    assert!(
        stderr.contains("cable first/rack/cable_b/a requires exactly one physical endpoint, got 0"),
        "{stderr}"
    );
    assert!(
        !stderr.contains(RACK_CHOICE_REFUSAL) && !stderr.contains("lower_link_requests_realize"),
        "{stderr}"
    );
}

#[test]
fn native_projects_compare_exact_physical_cables_from_source_or_manifest() {
    let source = native_fixture();
    let plan = native_plan(
        computwin()
            .arg("diff")
            .arg(&source)
            .arg(source.with_file_name("design.json"))
            .args(["--format", "json"])
            .output()
            .unwrap(),
    );
    assert_eq!(plan["summary"]["matched"], 1);
    assert_eq!(plan["summary"]["missing"], 0);
    assert_eq!(plan["summary"]["unexpected"], 0);
    assert_eq!(plan["summary"]["conflicts"], 0);
    assert_eq!(plan["diffs"], serde_json::json!([]));

    let changed = tempfile::tempdir().unwrap();
    for name in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.with_file_name(name), changed.path().join(name)).unwrap();
    }
    let specs = changed.path().join("devices.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&specs).unwrap()).unwrap();
    value["components"][1]["facts"]["length"]["value"]["literal"] = 2000.into();
    std::fs::write(&specs, serde_json::to_vec(&value).unwrap()).unwrap();
    let plan = native_plan(
        computwin()
            .arg("diff")
            .arg(&source)
            .arg(changed.path().join("design.v"))
            .args(["--format", "json"])
            .output()
            .unwrap(),
    );
    assert_eq!(plan["summary"]["conflicts"], 1);
    assert_eq!(plan["summary"]["missing"], 0);
    assert_eq!(plan["summary"]["unexpected"], 0);
    assert_eq!(plan["diffs"][0]["Conflict"]["field"], "length_m");
}

#[test]
fn native_diff_consumes_exact_csv_device_metadata_without_guessing_classification() {
    let temp = tempfile::tempdir().unwrap();
    let csv = temp.path().join("observed.csv");
    let devices = temp.path().join("devices.json");
    std::fs::write(&csv, "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m\nobserved,left,left/nic0,right,right/nic0,LcDuplex,LcDuplex,2,1\n").unwrap();
    std::fs::write(&devices, r#"{"format":"computwin.cutsheet-devices/v1","devices":[{"name":"left","type":"compute","height_u":2},{"name":"right","type":"compute","height_u":2}]}"#).unwrap();
    let plan = native_plan(
        computwin()
            .arg("diff")
            .arg(native_fixture())
            .arg(&csv)
            .args(["--medium", "fiber", "--devices"])
            .arg(&devices)
            .args(["--format", "json"])
            .output()
            .unwrap(),
    );
    assert_eq!(plan["summary"]["matched"], 1);
    assert_eq!(plan["diffs"], serde_json::json!([]));

    let local_csv = temp.path().join("local.csv");
    std::fs::write(&local_csv, "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m\nobserved,left,nic0,right,nic0,LcDuplex,LcDuplex,2,1\n").unwrap();
    let local = computwin()
        .arg("diff")
        .arg(native_fixture())
        .arg(&local_csv)
        .args(["--medium", "fiber", "--devices"])
        .arg(&devices)
        .args(["--local-port-names", "--format", "json"])
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&local.stderr);
    // Local port resolution and reconciliation must share one compiled design.
    assert_eq!(
        stderr.matches("stage_timing lower_root ").count(),
        1,
        "{stderr}"
    );
    let local = native_plan(local);
    assert_eq!(local["summary"], plan["summary"]);
    assert_eq!(local["diffs"], plan["diffs"]);

    let output = computwin()
        .arg("diff")
        .arg(native_fixture())
        .arg(&csv)
        .args(["--medium", "fiber", "--format", "json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no exact classification"), "{stderr}");
    // XIAO w2 (RT-ARCH-771): the first error line names the missing flag.
    let first = stderr
        .lines()
        .find_map(|line| line.strip_prefix("Error: "))
        .unwrap_or_default();
    assert!(
        first.contains("no exact classification") && first.contains("--devices"),
        "{stderr}"
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn native_diff_ignores_listed_columns_in_csv_input() {
    let temp = tempfile::tempdir().unwrap();
    let csv = temp.path().join("observed.csv");
    let devices = temp.path().join("devices.json");
    // RT-ARCH-771: `medium` is a cut-sheet field that sets each row's
    // medium, so this sheet needs neither --medium nor an ignore for it; the
    // unknown `note` column still has to be ignored explicitly.
    std::fs::write(&csv, "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,medium,note\nobserved,left,left/nic0,right,right/nic0,LcDuplex,LcDuplex,2,1,fiber,spare\n").unwrap();
    std::fs::write(&devices, r#"{"format":"computwin.cutsheet-devices/v1","devices":[{"name":"left","type":"compute","height_u":2},{"name":"right","type":"compute","height_u":2}]}"#).unwrap();
    let plan = native_plan(
        computwin()
            .arg("diff")
            .arg(native_fixture())
            .arg(&csv)
            .args(["--devices"])
            .arg(&devices)
            .args(["--ignore-column", "note", "--format", "json"])
            .output()
            .unwrap(),
    );
    assert_eq!(plan["summary"]["matched"], 1);
    assert_eq!(plan["diffs"], serde_json::json!([]));

    let output = computwin()
        .arg("diff")
        .arg(native_fixture())
        .arg(&csv)
        .args(["--devices"])
        .arg(&devices)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("header 'note'") && stderr.contains("--ignore-column"),
        "{stderr}"
    );

    // A canonical field cannot be ignored.
    let output = computwin()
        .arg("diff")
        .arg(native_fixture())
        .arg(&csv)
        .args(["--devices"])
        .arg(&devices)
        .args(["--ignore-column", "note,medium", "--format", "json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("maps to canonical field 'medium' and cannot be ignored"),
        "{stderr}"
    );
}

#[test]
fn native_diff_rejects_invalid_source_and_inapplicable_options_without_a_plan() {
    let temp = tempfile::tempdir().unwrap();
    for name in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(
            native_fixture().with_file_name(name),
            temp.path().join(name),
        )
        .unwrap();
    }
    let source = temp.path().join("design.v");
    let text = std::fs::read_to_string(&source)
        .unwrap()
        .replace(".uplink(right_end)", ".uplink()");
    std::fs::write(&source, text).unwrap();
    let output = computwin()
        .arg("diff")
        .arg(native_fixture())
        .arg(&source)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr)
        .contains("requires exactly one physical endpoint, got 0"));

    for options in [vec!["--devices", "/does/not/exist"]] {
        let output = computwin()
            .arg("diff")
            .arg(native_fixture())
            .arg(native_fixture())
            .args(options)
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn native_diff_requires_graph_validation_before_emitting_a_plan() {
    let temp = tempfile::tempdir().unwrap();
    for name in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(
            native_fixture().with_file_name(name),
            temp.path().join(name),
        )
        .unwrap();
    }
    let source = temp.path().join("design.v");
    // Two individually well-formed cable connections violate the default
    // network reachability scope. Elaboration alone cannot admit this design.
    let original = std::fs::read_to_string(&source).unwrap();
    let design = original.rfind("endmodule").unwrap();
    let mut disconnected = original[..design].to_string();
    disconnected.push_str("wire x, y; server other_left(.uplink(x)); server other_right(.uplink(y)); fiber other_cable(.a(x), .b(y)); endmodule\n");
    std::fs::write(&source, disconnected).unwrap();
    let valid = native_fixture();
    for (desired, observed) in [(&source, &source), (&source, &valid), (&valid, &source)] {
        let output = computwin()
            .arg("diff")
            .arg(desired)
            .arg(observed)
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("system model failed native validation")
                && stderr.contains("graph.full_mesh_reachability: 4 required pair(s)")
                && stderr
                    .contains("graph.fabric_only_reachability: at least 4 compute NIC pair(s)"),
            "{stderr}"
        );
        for nic in [
            "left/nic0",
            "right/nic0",
            "other_left/nic0",
            "other_right/nic0",
        ] {
            assert!(stderr.contains(nic), "{stderr}");
        }
    }
}

/// Diffing a Verilog project against itself: every connection should match,
/// nothing missing/unexpected/conflicting.
#[test]
fn diff_native_project_against_itself_is_all_matched() {
    let root = workspace_root();
    let project = root.join("examples/designs/minimal-leaf-spine/design.v");

    let output = computwin()
        .current_dir(root)
        .args(["diff", project.to_str().unwrap(), project.to_str().unwrap()])
        .output()
        .expect("failed to run computwin diff");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "diff exited non-zero.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    // Plan rendering (the Display impl reused from `plan`) prints a summary.
    assert!(
        stdout.contains("matched") || stdout.contains("Matched"),
        "expected plan summary in output, got:\n{stdout}"
    );
    // Identical desired/observed: there must be no missing or unexpected links.
    assert!(
        stdout.contains("0 missing") || stdout.to_lowercase().contains("missing: 0"),
        "expected zero missing links for self-diff, got:\n{stdout}"
    );
}

/// `--format json` emits a machine-readable ReconcilePlan with a summary block.
#[test]
fn diff_json_format_emits_summary() {
    let root = workspace_root();
    let project = root.join("examples/designs/minimal-leaf-spine/design.v");

    let output = computwin()
        .current_dir(root)
        .args([
            "diff",
            project.to_str().unwrap(),
            project.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .expect("failed to run computwin diff --format json");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "diff --format json exited non-zero.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    // The first non-empty stdout content should parse as JSON with a summary.
    let json: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("diff --format json did not emit valid JSON");
    assert!(
        json.get("summary").is_some(),
        "expected `summary` in JSON plan, got:\n{stdout}"
    );
    assert_eq!(
        json["summary"]["missing"], 0,
        "self-diff should report zero missing links"
    );
}

/// An unclassified observed CSV must not borrow device meaning from display
/// names merely because the other diff input is a Verilog project.
#[test]
fn diff_rejects_csv_without_exact_device_co_constraints() {
    let root = workspace_root();
    let project = root.join("examples/designs/minimal-leaf-spine/design.v");
    let csv = root.join("examples/cutsheets/sample_cutsheet.csv");

    let output = computwin()
        .current_dir(root)
        .args([
            "diff",
            project.to_str().unwrap(),
            csv.to_str().unwrap(),
            "--medium",
            "fiber",
        ])
        .output()
        .expect("failed to run computwin diff with CSV observed");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "unclassified CSV unexpectedly passed"
    );
    assert!(
        stderr.contains("no exact classification"),
        "expected an exact classification diagnostic.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
}

/// Copper is a medium, not a protocol role: a missing or misplugged copper
/// cable in a cut sheet is drift under the default external scope.
#[test]
fn csv_copper_cable_drift_is_reported_under_the_default_scope() {
    let temp = tempfile::tempdir().unwrap();
    let header =
        "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m\n";
    let desired = temp.path().join("desired.csv");
    let observed = temp.path().join("observed.csv");
    let devices = temp.path().join("devices.json");
    std::fs::write(
        &desired,
        format!("{header}D1,left,left/nic0,right,right/nic0,LcDuplex,LcDuplex,2,1\n"),
    )
    .unwrap();
    std::fs::write(
        &observed,
        format!("{header}O1,left,left/nic0,right,right/nic1,LcDuplex,LcDuplex,2,1\n"),
    )
    .unwrap();
    std::fs::write(&devices, r#"{"format":"computwin.cutsheet-devices/v1","devices":[{"name":"left","type":"compute","height_u":2},{"name":"right","type":"compute","height_u":2}]}"#).unwrap();
    let plan = native_plan(
        computwin()
            .arg("diff")
            .arg(&desired)
            .arg(&observed)
            .args(["--medium", "copper", "--devices"])
            .arg(&devices)
            .args(["--format", "json"])
            .output()
            .unwrap(),
    );
    assert_eq!(plan["summary"]["missing"], 1, "{plan}");
    assert_eq!(plan["summary"]["unexpected"], 1, "{plan}");
    assert_eq!(plan["summary"]["total_desired"], 1);
    assert_eq!(plan["summary"]["total_observed"], 1);
}

/// A copper direct cable whose length changed is a conflict, while copper
/// NVLink cables between declared NVLink terminals stay out of the default
/// external scope.
#[test]
fn native_copper_cable_conflict_is_reported_and_nvlink_cables_stay_out_of_scope() {
    let source = native_fixture();
    let copper_copy = |length_mm: u64| {
        let dir = tempfile::tempdir().unwrap();
        for name in ["design.v", "design.json", "devices.json"] {
            std::fs::copy(source.with_file_name(name), dir.path().join(name)).unwrap();
        }
        let specs = dir.path().join("devices.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&specs).unwrap()).unwrap();
        let cable = &mut value["components"][1]["cable"];
        cable["medium"] = "copper".into();
        cable.as_object_mut().unwrap().remove("fiber_strands");
        value["components"][1]["facts"]["length"]["value"]["literal"] = length_mm.into();
        std::fs::write(&specs, serde_json::to_vec(&value).unwrap()).unwrap();
        dir
    };
    let short = copper_copy(1000);
    let long = copper_copy(2000);
    let plan = native_plan(
        computwin()
            .arg("diff")
            .arg(short.path().join("design.v"))
            .arg(long.path().join("design.v"))
            .args(["--format", "json"])
            .output()
            .unwrap(),
    );
    assert_eq!(plan["summary"]["conflicts"], 1, "{plan}");
    assert_eq!(plan["summary"]["total_desired"], 1, "{plan}");
    assert_eq!(plan["summary"]["missing"], 0);
    assert_eq!(plan["summary"]["unexpected"], 0);

    let c04 = workspace_root().join("tests/fixtures/verilog/progression/C04/design.v");
    let plan = native_plan(
        computwin()
            .arg("diff")
            .arg(&c04)
            .arg(&c04)
            .args(["--format", "json"])
            .output()
            .unwrap(),
    );
    assert_eq!(plan["summary"]["total_desired"], 64, "{plan}");
    assert_eq!(plan["summary"]["matched"], 64, "{plan}");
}

/// RT-ARCH-771: an unknown `--format` is a usage error (exit 2) from the
/// argument parser, like every other command's `--format`.
#[test]
fn diff_rejects_unknown_formats_as_usage_errors() {
    let project = workspace_root().join("examples/designs/minimal-leaf-spine/design.v");
    let output = computwin()
        .args(["diff", project.to_str().unwrap(), project.to_str().unwrap()])
        .args(["--format", "yaml"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("invalid value 'yaml' for '--format"),
        "{stderr}"
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn detached_models_use_saved_routes_for_diff() {
    use serde_json::json;
    use std::fs;

    let authoring = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let source = native_fixture();
    let make = |name: &str, length_mm: u64| {
        let dir = authoring.path().join(name);
        fs::create_dir(&dir).unwrap();
        fs::copy(&source, dir.join("design.v")).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(source.with_file_name("design.json")).unwrap())
                .unwrap();

        fs::write(
            dir.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let mut specifications: serde_json::Value =
            serde_json::from_slice(&fs::read(source.with_file_name("devices.json")).unwrap())
                .unwrap();
        specifications["components"][1]["facts"]["length"]["value"]["literal"] = json!(length_mm);
        fs::write(
            dir.join("devices.json"),
            serde_json::to_vec(&specifications).unwrap(),
        )
        .unwrap();
        let graph = output.path().join(name);
        let built = computwin()
            .arg("build")
            .arg(dir.join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        assert!(graph.join("model.sqlite").is_file());
        assert!(!graph.join("meta.json").exists());
        assert!(!graph.join("system-model.json").exists());
        graph
    };
    let desired = make("desired", 1000);
    let changed = make("changed", 2000);
    let retired = authoring.path().to_owned();
    authoring.close().unwrap();
    assert!(!retired.exists());

    let diff = |left: &Path, right: &Path| {
        computwin()
            .env("COMPUTWIN_YOSYS", output.path().join("unavailable-yosys"))
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .arg("diff")
            .arg(left)
            .arg(right)
            .args(["--format", "json"])
            .output()
            .unwrap()
    };
    let saved_plan = |output: std::process::Output| {
        let stages = String::from_utf8_lossy(&output.stderr);
        for stage in stages
            .lines()
            .filter_map(|line| line.strip_prefix("stage_timing "))
            .filter_map(|line| line.split_whitespace().next())
        {
            assert!(
                !matches!(
                    stage,
                    "flat_hdl_expand"
                        | "flat_fabric_construct"
                        | "flat_fabric_expand_full"
                        | "flat_fabric_expand_stored"
                        | "flat_fabric_view"
                        | "flat_model_list_placements"
                ),
                "saved diff crossed {stage}: {stages}"
            );
        }
        native_plan(output)
    };
    let desired_file = desired.join("model.sqlite");
    let matched = saved_plan(diff(&desired_file, &desired));
    assert_eq!(matched["summary"]["matched"], 1);
    assert_eq!(matched["diffs"], json!([]));
    let plan = saved_plan(diff(&desired_file, &changed));
    assert_eq!(plan["summary"]["conflicts"], 1);
    assert_eq!(plan["summary"]["missing"], 0);
    assert_eq!(plan["summary"]["unexpected"], 0);
    assert_eq!(plan["diffs"][0]["Conflict"]["field"], "length_m");

    let sheet = |name: &str, length, local: bool| {
        let path = output.path().join(format!("{name}.csv"));
        let (left, right) = if local {
            ("nic0", "nic0")
        } else {
            ("left/nic0", "right/nic0")
        };
        fs::write(&path, format!(
            "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,medium\n            cable,left,{left},right,{right},LcDuplex,LcDuplex,2,{length},fiber\n"
        )).unwrap();
        path
    };
    let sheet_diff = |left: &Path, right: &Path, flags: &[&str]| {
        let mut command = computwin();
        command
            .env("COMPUTWIN_YOSYS", output.path().join("unavailable-yosys"))
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .arg("diff")
            .arg(left)
            .arg(right)
            .args(["--format", "json"])
            .args(flags)
            .output()
            .unwrap()
    };
    let old = sheet("old", 1, false);
    let new = sheet("new", 2, false);
    let flat = native_plan(sheet_diff(&old, &new, &["--wiring-only"]));
    // Only transport identity and capture time vary across the independent
    // saved and CSV acquisitions of the same as-built cable.
    let semantic_plan = |mut plan: serde_json::Value| {
        plan.as_object_mut().unwrap().remove("generated_at");
        let evidence = plan["diffs"][0]["Conflict"]["evidence"]
            .as_object_mut()
            .unwrap();
        evidence.remove("source");
        evidence.remove("last_seen");
        plan
    };
    assert_eq!(semantic_plan(plan), semantic_plan(flat.clone()));
    let local_old = sheet("local-old", 1, true);
    let local_new = sheet("local-new", 2, true);
    for (left, right) in [(&desired_file, &local_new), (&local_old, &changed)] {
        assert_eq!(
            semantic_plan(saved_plan(sheet_diff(
                left,
                right,
                &["--wiring-only", "--local-port-names"],
            ))),
            semantic_plan(flat.clone())
        );
    }
    let devices = output.path().join("devices.json");
    fs::write(
        &devices,
        serde_json::to_vec(&json!({
            "format": fabric_model::cutsheet::CUTSHEET_DEVICES_FORMAT,
            "devices": [
                {"name":"left","type":"compute","height_u":2},
                {"name":"right","type":"compute","height_u":2},
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    for (left, right) in [(&desired_file, &new), (&old, &changed)] {
        assert_eq!(
            semantic_plan(saved_plan(sheet_diff(
                left,
                right,
                &["--devices", devices.to_str().unwrap()],
            ))),
            semantic_plan(flat.clone())
        );
    }

    let seal = changed.join("trust/model.sqlite.json");
    let mut forged: serde_json::Value = serde_json::from_slice(&fs::read(&seal).unwrap()).unwrap();
    forged["sha256"] = json!("0".repeat(64));
    fs::write(&seal, serde_json::to_vec(&forged).unwrap()).unwrap();
    let rejected = diff(&desired_file, &changed.join("model.sqlite"));
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("system model integrity mismatch"));
}

#[test]
fn saved_reconciliation_counts_contexts_with_different_cable_owners() {
    use fabric_reconcile::{Evidence, Lens, ObservedTopology, ReconcileOptions};
    use serde_json::json;
    use std::fs;

    let sources = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let panel = workspace_root().join("tests/fixtures/verilog/panel-racks");
    fs::copy(
        panel.join("devices.json"),
        sources.path().join("devices.json"),
    )
    .unwrap();
    let manifest = sources.path().join("design.json");
    let project: serde_json::Value =
        serde_json::from_slice(&fs::read(panel.join("design.json")).unwrap()).unwrap();
    fs::write(&manifest, serde_json::to_vec(&project).unwrap()).unwrap();

    let original = fs::read_to_string(panel.join("design.v")).unwrap();
    let (racks, _) = original.split_once("(* rt_spec=\"pr.row.v1\" *)").unwrap();
    let mut design = format!(
        "{racks}module design;\n\
         wire [3:0] t0, u0, t1, u1;\n\
         pr_src_rack r0(.p(t0));\n\
         pr_src_rack r1(.p(t1));\n\
         pr_dst_rack y0(.p(u0));\n\
         pr_dst_rack y1(.p(u1));\n"
    );
    // The first trunk sorts before its source rack patch. The second sorts after it.
    for (group, name) in [(0, "a"), (1, "z")] {
        for lane in 0..4 {
            use std::fmt::Write as _;
            writeln!(
                design,
                "pr_trunk {name}{lane}(.a(t{group}[{lane}]), .b(u{group}[{lane}]));"
            )
            .unwrap();
        }
    }
    design.push_str("endmodule\n");
    fs::write(sources.path().join("design.v"), design).unwrap();
    fs::write(
        sources.path().join("constraints.tcl"),
        r#"foreach group {0 1} {
    create_network_domain d$group
    set pins {}
    foreach node {0 1} {
        foreach lane {0 1} {
            lappend pins {*}[get_pins [format {y%d/node%d/p[%d]} $group $node $lane]]
        }
    }
    set_property RT_REACHABILITY_TERMINALS $pins [get_domains d$group]
}
"#,
    )
    .unwrap();

    let (_tmp_archive, _seal, stored) = crate::common::build_physical_archive(&manifest);
    let flat = stored.fabric().unwrap();
    assert_eq!(flat.connections.len(), 8);
    let evidence = Evidence::import_now("identical authored design");
    let observed = fabric_reconcile::fabric_to_observed(&flat, evidence).unwrap();
    let options = ReconcileOptions {
        lens: Lens::Mixed,
        stale_days: 90,
    };
    let flat_diff = fabric_reconcile::reconcile(&flat, &observed, &options);
    assert_eq!(flat_diff.summary.matched, 8);
    assert!(flat_diff.diffs.is_empty());

    fs::write(&manifest, serde_json::to_vec(&project).unwrap()).unwrap();
    let graph = output.path().join("saved.graph");
    let built = computwin()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert!(graph.join("model.sqlite").is_file());
    assert!(!graph.join("system-model.json").exists());
    assert!(!graph.join("meta.json").exists());
    sources.close().unwrap();

    let saved = || {
        let mut command = computwin();
        command.env("COMPUTWIN_YOSYS", output.path().join("unavailable-yosys"));
        command
    };
    let model = graph.join("model.sqlite");
    let diff = native_plan(
        saved()
            .arg("diff")
            .arg(&model)
            .arg(&graph)
            .args(["--format", "json"])
            .output()
            .unwrap(),
    );

    let workspace = output.path().join("workspace");
    let designed = saved()
        .arg("design")
        .arg(&model)
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap();
    assert!(
        designed.status.success(),
        "{}",
        String::from_utf8_lossy(&designed.stderr)
    );
    let empty = ObservedTopology::empty_now("empty site");
    fabric_workspace::Workspace::open(&workspace)
        .unwrap()
        .save_observed(&empty)
        .unwrap();
    let planned = saved()
        .arg("plan")
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap();
    assert!(
        planned.status.success(),
        "{}",
        String::from_utf8_lossy(&planned.stderr)
    );
    let plan = fabric_workspace::Workspace::open(&workspace)
        .unwrap()
        .load_latest_plan()
        .unwrap()
        .unwrap();
    let flat_plan = fabric_reconcile::reconcile(&flat, &empty, &options);
    assert_eq!(flat_plan.summary.missing, 8);

    assert_eq!(
        (
            diff["summary"].clone(),
            serde_json::to_value(&plan.plan().summary).unwrap(),
        ),
        (
            serde_json::to_value(flat_diff.summary).unwrap(),
            serde_json::to_value(flat_plan.summary).unwrap(),
        )
    );
    assert_eq!(diff["diffs"], json!([]));
}
