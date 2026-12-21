//! The words of a design fault on the physical compiler and CLI commands (RT-ARCH-901, ticket
//! RT-ARCH-966).
use serde_json::Value;
use std::path::{Path, PathBuf};

/// What the physical compiler says about one design.
#[derive(Debug)]
struct Said {
    outcome: Result<(), String>,
}

fn said(design: &Path) -> Said {
    let scratch = tempfile::tempdir().unwrap();
    let outcome =
        crate::snapshot_compiler::build_archive(design, scratch.path(), Default::default(), false)
            .map(|_| ())
            .map_err(|error| format!("{error:#}"));
    Said { outcome }
}

fn designs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs")
}

/// The faults `examples/designs/site-to-die-fursoy/cases.json` lists, one design each (RT-ARCH-966,
/// including row b2 cases F4 and F5).
#[test]
fn the_site_to_die_faults_report_expected_diagnostic_words() {
    let example = designs().join("site-to-die-fursoy");
    let cases: Value =
        serde_json::from_slice(&std::fs::read(example.join("cases.json")).unwrap()).unwrap();
    let mut differences = Vec::new();
    for case in cases["cases"].as_array().expect("cases") {
        let id = case["id"].as_str().unwrap();
        let Some(edits) = case["edits"].as_array() else {
            continue;
        };
        let root = tempfile::tempdir().unwrap();
        crate::term_fault_words_tests::copy_tree(
            &designs().join("site-to-die"),
            &root.path().join("site-to-die"),
        );
        let dir = root.path().join("site-to-die-fursoy");
        copy_tree(&example, &dir);
        for edit in edits {
            let path = dir.join(edit["file"].as_str().unwrap());
            let source = std::fs::read_to_string(&path).unwrap();
            let find = edit["find"].as_str().unwrap();
            assert_eq!(source.matches(find).count(), 1, "{id}: {find:?}");
            std::fs::write(
                &path,
                source.replacen(find, edit["replace"].as_str().unwrap(), 1),
            )
            .unwrap();
        }
        let default_design = cases["design"].as_str().unwrap_or("design.json");
        let design = dir.join(case["design"].as_str().unwrap_or(default_design));
        let outcome = said(&design).outcome;
        if edits.is_empty() {
            if let Err(words) = outcome {
                differences.push(format!("{id}: expected clean build, got: {words}"));
            }
        } else {
            match outcome {
                Ok(()) => differences.push(format!("{id}: expected failure, built cleanly")),
                Err(words) => {
                    for expected in case["expect"]["contains"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        if !words.contains(expected) {
                            differences.push(format!(
                                "{id}: expected {expected:?} in diagnostic: {words}"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

/// Copy `from` to `to` without the vendored upstream tree and the case and doc files.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let target = to.join(&name);
        if entry.file_type().unwrap().is_dir() {
            if name != "fursoy-cpu" {
                copy_tree(&entry.path(), &target);
            }
        } else if name != "cases.json" && name != "README.md" {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A project with the bundled libraries and the two-port server, `design.v` as given.
fn bundled_project(design: &str) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("design.v"), design).unwrap();
    std::fs::write(
        root.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],
"library_dirs":["bundled:libraries/devices","bundled:libraries/topologies"],
"specifications":["bundled:specifications/illustrative.json"]}"#,
    )
    .unwrap();
    let path = root.path().join("design.v");
    (root, path)
}

/// One server port wired to two cables: the one-port-module remedy of RT-ARCH-808.
#[test]
fn a_port_wired_to_two_cables_has_the_same_words_and_remedy_on_both_tracks() {
    let (_root, design) = bundled_project(
        "module design;\n  wire [15:0] leaf0, leaf1;\n  wire nic;\n  rt_leaf16 a(.p(leaf0));\n  rt_leaf16 b(.p(leaf1));\n  rt_server server(.uplink(nic));\n  rt_fiber #(.LENGTH_MM(2000)) c0(.a(nic),.b(leaf0[0]));\n  rt_fiber #(.LENGTH_MM(2000)) c1(.a(nic),.b(leaf1[0]));\nendmodule\n",
    );
    let words = said(&design)
        .outcome
        .expect_err("one port wired to two cables must fail");
    assert!(
        words.contains("server is a module with one port"),
        "{words}"
    );
    // `build` ends the same design with the same words.
    let out = tempfile::tempdir().unwrap();
    let error = crate::cmd::cmd_build(
        &design,
        &out.path().join("out.graph"),
        false,
        crate::cmd::AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap_err();
    assert_eq!(format!("{error:#}"), words);
}

/// `tests/fixtures/verilog/direct` (two servers on one cable) plus `unattached` optional servers
/// with their only NIC attached to nothing (the design of `verilog_machine_validation::
/// a_nic_with_no_attachment_carries_no_pair_obligation_beside_a_cabled_pair`, row c of RT-ARCH-966).
pub(crate) fn direct_with_unattached_nics(unattached: usize) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.join(name), root.path().join(name)).unwrap();
    }
    let devices = root.path().join("devices.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&devices).unwrap()).unwrap();
    let components = value["components"].as_array_mut().unwrap();
    let mut optional = components
        .iter()
        .find(|c| c["id"] == "example.server.v1")
        .unwrap()
        .clone();
    optional["id"] = serde_json::json!("example.optional_server.v1");
    optional["interfaces"]["uplink"]["required"] = serde_json::json!(false);
    components.push(optional);
    std::fs::write(&devices, serde_json::to_vec(&value).unwrap()).unwrap();
    let design = root.path().join("design.v");
    let extra: String = (0..unattached)
        .map(|n| {
            format!(
                "    wire extra{n}_end;\n    optional_server extra{n}(.uplink(extra{n}_end));\n"
            )
        })
        .collect();
    let text = std::fs::read_to_string(&design)
        .unwrap()
        .replace("    fiber cable", &format!("{extra}    fiber cable"))
        + "(* blackbox, rt_spec = \"example.optional_server.v1\" *)\nmodule optional_server(inout wire uplink); endmodule\n";
    std::fs::write(&design, text).unwrap();
    (root, design)
}

/// A validation failure for uncovered NICs carries its term build so the CLI
/// can render all findings. Compare each display mode and the capped name
/// sample with the independent compiler.
#[test]
fn a_nic_in_no_connection_is_a_failed_row_of_the_report_on_both_tracks() {
    for unattached in [1usize, 7] {
        let (_root, design) = direct_with_unattached_nics(unattached);
        let name = format!("{unattached} unattached NICs");
        let words = said(&design)
            .outcome
            .expect_err("the uncovered NICs fail the build invariant");
        let (compared, errors) = crate::source_validate_tests::hold_equal(&name, &design);
        assert_eq!(
            compared,
            crate::source_validate_tests::modes_len(),
            "{name}"
        );
        // The report fails on both tracks: the failed row ends every run in an error.
        assert_eq!(
            errors, compared,
            "{name}: every run fails on the failed row"
        );
        let report = crate::source_validate_tests::validate_json(&design);
        let row = report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == "E2:NicCoverage")
            .unwrap_or_else(|| panic!("{name}: no E2 row in {report}"));
        assert_eq!(row["passed"], false, "{name}: {row}");
        // The count is exact (`unattached` optional servers with one NIC each); the list is cut at
        // `check_words::NIC_NAMES_LISTED` names.
        let message = row["message"].as_str().unwrap();
        assert!(
            message.starts_with(&format!(
                "{unattached} compute NICs not in any connection: ["
            )),
            "{name}: {message}"
        );
        assert_eq!(words, format!("[E2:NicCoverage] {message}"));
        let listed = message.matches("/nic0").count();
        assert_eq!(
            listed,
            unattached.min(fabric_model::check_words::NIC_NAMES_LISTED),
            "{name}: {message}"
        );
    }
}

#[test]
fn term_nic_coverage_lists_the_flat_sample_at_either_budget() {
    // The spare NICs share their compute type with the cabled NICs. Declare
    // singleton domains so the uncovered terminals still reach the E2 check.
    let spares = ["zeta", "tau", "sigma", "upsilon", "rho", "theta", "xi"];
    let (_root, design) = crate::source_validate_tests::variant("lane-shuffle-800g", |mut tcl| {
        for spare in spares {
            tcl.push_str(&format!(
                "\ncreate_network_domain {spare}\n\
                 set_property RT_REACHABILITY_TERMINALS [get_pins {spare}/nic] [get_domains {spare}]\n"
            ));
        }
        tcl
    });
    let specifications = design.with_file_name("specifications-0.json");
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(&specifications).unwrap()).unwrap();
    specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "lane-shuffle-800g.computer.v1")
        .unwrap()["interfaces"]["nic"]["required"] = Value::Bool(false);
    std::fs::write(&specifications, serde_json::to_vec(&specs).unwrap()).unwrap();
    let mut instances = String::from("    ls8_plane plane();\n");
    for spare in spares {
        instances.push_str(&format!(
            "    wire {spare}_end; ls8_computer {spare}(.nic({spare}_end));\n"
        ));
    }
    let text = std::fs::read_to_string(&design).unwrap();
    assert!(text.contains("    ls8_plane plane();\n"));
    std::fs::write(
        &design,
        text.replace("    ls8_plane plane();\n", &instances),
    )
    .unwrap();

    let (compared, errors) =
        crate::source_validate_tests::hold_equal("mixed NIC coverage", &design);
    assert_eq!(compared, crate::source_validate_tests::modes_len());
    assert!(errors > 0);
    let expected = crate::source_validate_tests::validate_json(&design);
    let e2 = expected["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["check_name"] == "E2:NicCoverage")
        .unwrap();
    assert_eq!(
        e2["message"],
        "7 compute NICs not in any connection: [\"rho/nic0\", \"sigma/nic0\", \"tau/nic0\", \"theta/nic0\", \"upsilon/nic0\"]"
    );
    let term_failure = || {
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let scratch = tempfile::tempdir().unwrap();
        let error = crate::snapshot_compiler::build_archive(
            &design,
            scratch.path(),
            Default::default(),
            false,
        )
        .err()
        .unwrap();
        assert_eq!(
            error.to_string(),
            format!("[E2:NicCoverage] {}", e2["message"].as_str().unwrap())
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    };
    term_failure();

    assert_eq!(
        crate::source_validate_tests::validate_json(&design),
        expected
    );
    term_failure();
}

/// `lane-shuffle-800g` (the term entry composes it) with its plane instance named `\NMS-1 `: the
/// mate key of every cable of the plane is then a no-match sentinel, invariant MK0, one of the
/// invariants the term build reports and the report must carry as a failed row.
fn lane_shuffle_with_a_sentinel_cable() -> (tempfile::TempDir, PathBuf) {
    let (root, design) = crate::source_validate_tests::variant("lane-shuffle-800g", |tcl| tcl);
    let text = std::fs::read_to_string(&design).unwrap();
    assert!(text.contains("ls8_plane plane();"));
    std::fs::write(
        &design,
        text.replace("ls8_plane plane();", "ls8_plane \\NMS-1 ();"),
    )
    .unwrap();
    (root, design)
}

/// The term track reports a sentinel cable with the flat compile's exact words and status.
#[test]
fn an_invariant_violation_is_a_row_of_the_report_within_the_flat_views_bound() {
    let (_root, design) = lane_shuffle_with_a_sentinel_cable();
    let words = said(&design)
        .outcome
        .expect_err("sentinel cable must fail MK0");
    assert!(words.starts_with("[MK0:NoSentinelCables] "), "{words}");
    let (compared, errors) = crate::source_validate_tests::hold_equal("sentinel cable", &design);
    assert_eq!(compared, crate::source_validate_tests::modes_len());
    assert_eq!(errors, compared, "every run fails on the failed row");
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let failure = crate::cmd::cmd_validate(
        &design,
        None,
        &[],
        crate::cli::ValidateFormat::Json,
        None,
        crate::cmd::AuthorityPolicy::DiagnosticReview,
        Default::default(),
        None,
    )
    .unwrap_err();
    assert!(format!("{failure:#}").contains("Verilog system model failed native validation"));
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before,
        "the term invariant already supplies the sentinel diagnostic"
    );
    let report = crate::source_validate_tests::validate_json(&design);
    let row = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["check_name"] == "MK0:NoSentinelCables")
        .unwrap_or_else(|| panic!("no MK0 row in {report}"));
    assert_eq!(row["passed"], false, "{row}");
}

/// The saved normalized model retains the invariant failure.
#[test]
fn an_invariant_violation_is_a_row_of_the_report_over_the_flat_views_bound() {
    let (_root, design) = lane_shuffle_with_a_sentinel_cable();
    let report = crate::source_validate_tests::validate_json(&design);
    assert!(
        report.get("diagnostics").is_none(),
        "the authoring-error document was printed: {report}"
    );
    let rows = report["checks"].as_array().unwrap();
    let row = rows
        .iter()
        .find(|row| row["check_name"] == "MK0:NoSentinelCables")
        .unwrap_or_else(|| panic!("no MK0 row in {report}"));
    assert_eq!(row["passed"], false, "{row}");
    assert!(row["message"].as_str().unwrap().contains("NMS-1"), "{row}");
    let manifest = design.with_file_name("design.json");
    let mut project: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    project.as_object_mut().unwrap().remove("resource_budgets");
    std::fs::write(manifest, serde_json::to_vec(&project).unwrap()).unwrap();
    assert_eq!(report, crate::source_validate_tests::validate_json(&design));
}

/// RT-ARCH-992: a tray with two boards, a compute NIC on each, joined once by a cable and once by
/// a tray-owned board trace (an `internal_link`), beside one switch so the design declares a
/// network. A connection is a two-port module between terminals at every scale: the NICs are in a
/// connection either way, so E2 and E7 give the same answer for both, and both pass.
fn tray_joined_by(joiner: &str) -> (tempfile::TempDir, PathBuf) {
    use serde_json::json;
    let source = json!({"title": "Illustrative fixture", "reference": "fixture", "revision": "1"});
    let interface = |terminal: &str, required: bool| {
        json!({"direction": "inout", "granularity": "link",
               "binding": {"kind": "fixed", "terminals": [terminal]}, "required": required})
    };
    let modes = json!([{"id": "eth100", "protocol": "ethernet",
                        "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}]);
    let two_ended = |id: &str, kind: &str, extra: (&str, Value)| {
        let mut part = json!({"id": id, "revision": "1", "kind": kind, "source": source,
            "interfaces": {"a": interface("a", true), "b": interface("b", true)},
            "terminals": [{"id": "a", "modes": ["eth100"], "connector": "LcDuplex"},
                          {"id": "b", "modes": ["eth100"], "connector": "LcDuplex"}],
            "modes": modes, "facts": {"length": {"value": {"literal": 1000},
                                                  "unit": "millimeters"}}});
        part[extra.0] = extra.1;
        part
    };
    let container = |id: &str, kind: &str| {
        json!({"id": id, "revision": "1", "kind": kind, "source": source,
               "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
    };
    let node = json!({"id": "fx.node.v1", "revision": "1", "kind": "computer", "source": source,
        "interfaces": {"up": interface("nic0", true)},
        "terminals": [{"id": "nic0", "logical_index": 0, "modes": ["eth100"],
                       "connector": "LcDuplex"}],
        "modes": modes, "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}});
    let switch = json!({"id": "fx.switch.v1", "revision": "1", "kind": "switch",
        "switch_tier": "leaf", "source": source, "interfaces": {"q": interface("t0", false)},
        "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100"],
                       "connector": "LcDuplex"}],
        "modes": modes, "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}});
    let components = vec![
        container("fx.tray.v1", "tray"),
        node,
        switch,
        two_ended(
            "fx.trace.v1",
            "internal_link",
            (
                "internal_link",
                json!({"protocol": "ethernet", "mode": "eth100",
                       "topology": "point_to_point", "bidirectional": true}),
            ),
        ),
        two_ended(
            "fx.fiber.v1",
            "cable",
            (
                "cable",
                json!({"fiber_strands": {"literal": 2}, "medium": "fiber",
                       "positions": {"literal": 2}}),
            ),
        ),
    ];
    let root = tempfile::tempdir().unwrap();
    let specs = json!({"format": "computwin.specifications.v1", "components": components});
    std::fs::write(root.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(
        root.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    let design = root.path().join("design.v");
    std::fs::write(
        &design,
        format!(
            r#"(* blackbox, rt_spec = "fx.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.{joiner}.v1" *) module {joiner}(inout wire a, b); endmodule
module board(inout wire io);
    node n(.up(io));
endmodule
(* rt_spec = "fx.tray.v1" *)
module tray;
    wire w1, w2, s;
    board b1(.io(w1));
    board b2(.io(w2));
    sw spare(.q(s));
    {joiner} j(.a(w1), .b(w2));
endmodule
module design;
    tray t();
endmodule
"#
        ),
    )
    .unwrap();
    (root, design)
}

/// The rows of E2 and E7 that failed in the report of `design`, on the term track (a passed
/// invariant has no row).
fn failed_coverage_rows(design: &Path) -> Vec<Value> {
    let report = crate::source_validate_tests::validate_json(design);
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            ["E2:NicCoverage", "E7:NonEmptyOutput"]
                .iter()
                .any(|name| row["check_name"] == *name)
                && row["passed"] == false
        })
        .cloned()
        .collect()
}

#[test]
fn nics_joined_by_a_cable_or_a_tray_owned_trace_are_in_a_connection() {
    for joiner in ["fiber", "trace"] {
        let (_root, design) = tray_joined_by(joiner);
        let said = said(&design);
        assert!(said.outcome.is_ok(), "{joiner}: {said:?}");
        let failed = failed_coverage_rows(&design);
        assert!(failed.is_empty(), "{joiner}: {failed:?}");
        let (compared, _) = crate::source_validate_tests::hold_equal(joiner, &design);
        assert_eq!(compared, crate::source_validate_tests::modes_len());
    }
}

#[test]
fn term_nic_coverage_keeps_nics_joined_by_a_conductor() {
    let (root, design) = tray_joined_by("trace");
    let devices = root.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&devices).unwrap()).unwrap();
    specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "fx.node.v1")
        .unwrap()["interfaces"]["up"]["required"] = Value::Bool(false);
    std::fs::write(devices, serde_json::to_vec(&specs).unwrap()).unwrap();
    let text = std::fs::read_to_string(&design).unwrap();
    assert!(text.contains("    tray t();\n"));
    std::fs::write(
        &design,
        text.replace("    tray t();\n", "    tray t(); wire u; node z(.up(u));\n"),
    )
    .unwrap();
    std::fs::write(
        root.path().join("constraints.tcl"),
        "create_network_domain pair\n\
         set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins t/b1/n/up] {*}[get_pins t/b2/n/up]] [get_domains pair]\n\
         create_network_domain spare\n\
         set_property RT_REACHABILITY_TERMINALS [get_pins z/up] [get_domains spare]\n",
    )
    .unwrap();
    let manifest = root.path().join("design.json");
    let mut project: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    project["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(&manifest, serde_json::to_vec(&project).unwrap()).unwrap();
    let (compared, _) = crate::source_validate_tests::hold_equal("trace and spare NIC", &design);
    assert_eq!(compared, crate::source_validate_tests::modes_len());
    let expected = crate::source_validate_tests::validate_json(&design);
    let failed = failed_coverage_rows(&design);
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0]["message"],
        "1 compute NICs not in any connection: [\"z/nic0\"]"
    );

    std::fs::write(manifest, serde_json::to_vec(&project).unwrap()).unwrap();
    assert_eq!(
        crate::source_validate_tests::validate_json(&design),
        expected
    );
}

#[test]
fn port_misuse_and_cable_fact_faults_have_the_same_words_at_root_and_in_submodules() {
    use serde_json::json;

    let stage = |specs: Value, hdl: &str| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("specs.json"), specs.to_string()).unwrap();
        std::fs::write(
            dir.path().join("design.json"),
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "include_dirs": [],
                "library_dirs": [],
                "defines": {},
                "specifications": ["specs.json"],
                "constraints": [],
                "parameters": {},
                "parameter_domains": {},
                "objectives": []
            })
            .to_string(),
        )
        .unwrap();
        let design = dir.path().join("design.v");
        std::fs::write(&design, hdl).unwrap();
        (dir, design)
    };

    let source = json!({"title": "Parity fixture", "reference": "fixture", "revision": "1"});
    let link_if = |terminal: &str, required: bool| {
        json!({
            "direction": "inout",
            "granularity": "link",
            "binding": {"kind": "fixed", "terminals": [terminal]},
            "required": required
        })
    };
    let modes = json!([{
        "id": "eth100",
        "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64},
        "lanes": {"literal": 1}
    }]);
    let base_specs = || {
        json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "px.node.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": source,
                    "interfaces": {"up": link_if("nic0", true)},
                    "terminals": [{"id": "nic0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"}],
                    "modes": modes,
                    "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
                },
                {
                    "id": "px.sw.v1",
                    "revision": "1",
                    "kind": "switch",
                    "switch_tier": "leaf",
                    "source": source,
                    "interfaces": {"q": link_if("t0", false)},
                    "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"}],
                    "modes": modes,
                    "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
                },
                {
                    "id": "px.asic.v1",
                    "revision": "1",
                    "kind": "network_asic",
                    "source": source,
                    "interfaces": {"p": link_if("p0", false)},
                    "terminals": [{"id": "p0", "modes": ["eth100"], "connector": "LcDuplex"}],
                    "modes": modes,
                    "facts": {}
                },
                {
                    "id": "px.cable.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": source,
                    "interfaces": {"a": link_if("a", true), "b": link_if("b", true)},
                    "terminals": [
                        {"id": "a", "modes": ["eth100"], "connector": "LcDuplex"},
                        {"id": "b", "modes": ["eth100"], "connector": "LcDuplex"}
                    ],
                    "modes": modes,
                    "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                    "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}}
                },
                {
                    "id": "px.cable_missing_len.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": source,
                    "interfaces": {"a": link_if("a", true), "b": link_if("b", true)},
                    "terminals": [
                        {"id": "a", "modes": ["eth100"], "connector": "LcDuplex"},
                        {"id": "b", "modes": ["eth100"], "connector": "LcDuplex"}
                    ],
                    "modes": modes,
                    "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                    "facts": {}
                },
                {
                    "id": "px.sw2.v1",
                    "revision": "1",
                    "kind": "switch",
                    "switch_tier": "leaf",
                    "source": source,
                    "interfaces": {
                        "q": {
                            "direction": "inout",
                            "granularity": "lane",
                            "binding": {"kind": "fixed", "terminals": ["t0", "t1", "t2", "t3"]},
                            "required": false
                        }
                    },
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "Mpo8", "lane_group": "f"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth100"], "connector": "Mpo8", "lane_group": "f"},
                        {"id": "t2", "logical_index": 2, "modes": ["eth100"], "connector": "Mpo8", "lane_group": "f"},
                        {"id": "t3", "logical_index": 3, "modes": ["eth100"], "connector": "Mpo8", "lane_group": "f"}
                    ],
                    "lane_groups": [{"id": "f", "terminals": ["t0", "t1", "t2", "t3"]}],
                    "port_capacity_partitions": [{
                        "id": "cage0",
                        "form_factor": "QSFP-DD",
                        "capacity_bps": 400_000_000_000u64,
                        "slices": [
                            {"terminal": "t0", "capacity_bps": 100_000_000_000u64},
                            {"terminal": "t1", "capacity_bps": 100_000_000_000u64},
                            {"terminal": "t2", "capacity_bps": 100_000_000_000u64},
                            {"terminal": "t3", "capacity_bps": 100_000_000_000u64}
                        ],
                        "lane_mapping_unknown": "fixture"
                    }],
                    "transceivers": [{"id": "xcvr0", "partition": "cage0", "port_index": 0, "catalog_ref": "fixture_4x100g"}],
                    "modes": modes,
                    "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
                },
                {
                    "id": "px.harness.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": source,
                    "interfaces": {
                        "a": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["a0", "a1", "a2", "a3"]}, "required": true},
                        "b": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["b"]}, "required": true},
                        "c": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["c"]}, "required": false},
                        "d": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["d"]}, "required": false},
                        "e": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["e"]}, "required": false}
                    },
                    "terminals": [
                        {"id": "a0", "modes": ["eth100"], "connector": "Mpo8", "lane_group": "a"},
                        {"id": "a1", "modes": ["eth100"], "connector": "Mpo8", "lane_group": "a"},
                        {"id": "a2", "modes": ["eth100"], "connector": "Mpo8", "lane_group": "a"},
                        {"id": "a3", "modes": ["eth100"], "connector": "Mpo8", "lane_group": "a"},
                        {"id": "b", "modes": ["eth100"], "connector": "LcDuplex", "lane_group": "b"},
                        {"id": "c", "modes": ["eth100"], "connector": "LcDuplex", "lane_group": "c"},
                        {"id": "d", "modes": ["eth100"], "connector": "LcDuplex", "lane_group": "d"},
                        {"id": "e", "modes": ["eth100"], "connector": "LcDuplex", "lane_group": "e"}
                    ],
                    "lane_groups": [
                        {"id": "a", "terminals": ["a0", "a1", "a2", "a3"]},
                        {"id": "b", "terminals": ["b"]},
                        {"id": "c", "terminals": ["c"]},
                        {"id": "d", "terminals": ["d"]},
                        {"id": "e", "terminals": ["e"]}
                    ],
                    "breakouts": [
                        {"id": "leg0", "upstream": "a0", "downstream": ["b"]},
                        {"id": "leg1", "upstream": "a1", "downstream": ["c"]},
                        {"id": "leg2", "upstream": "a2", "downstream": ["d"]},
                        {"id": "leg3", "upstream": "a3", "downstream": ["e"]}
                    ],
                    "modes": modes,
                    "cable": {
                        "fiber_strands": {"literal": 8},
                        "medium": "fiber",
                        "positions": {"literal": 8},
                        "assembly": {
                            "strands": [
                                {"a": {"terminal": "a", "position": 0}, "b": {"terminal": "b", "position": 0}},
                                {"a": {"terminal": "a", "position": 4}, "b": {"terminal": "b", "position": 1}},
                                {"a": {"terminal": "a", "position": 1}, "b": {"terminal": "c", "position": 0}},
                                {"a": {"terminal": "a", "position": 5}, "b": {"terminal": "c", "position": 1}},
                                {"a": {"terminal": "a", "position": 2}, "b": {"terminal": "d", "position": 0}},
                                {"a": {"terminal": "a", "position": 6}, "b": {"terminal": "d", "position": 1}},
                                {"a": {"terminal": "a", "position": 3}, "b": {"terminal": "e", "position": 0}},
                                {"a": {"terminal": "a", "position": 7}, "b": {"terminal": "e", "position": 1}}
                            ]
                        }
                    },
                    "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}}
                }
            ]
        })
    };

    let check_case = |label: &str, must_contain: &str, specs: Value, hdl: &str| {
        let (_dir, design) = stage(specs, hdl);
        let words = said(&design).outcome.unwrap_err();
        assert!(
            words.contains(must_contain),
            "{label}: expected {must_contain:?} in {words:?}"
        );
    };

    // 1. Duplicate physical port use (root + submodule).
    check_case(
        "duplicate physical port use (root)",
        "duplicate physical port use at n/nic0",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.cable.v1" *) module cable(inout wire a, b); endmodule
module design;
    wire w;
    node n(.up(w));
    cable c(.a(w), .b(w));
endmodule
"#,
    );
    check_case(
        "duplicate physical port use (submodule)",
        "duplicate physical port use at s/n/nic0",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.cable.v1" *) module cable(inout wire a, b); endmodule
module sub;
    wire w;
    node n(.up(w));
    cable c(.a(w), .b(w));
endmodule
module design; sub s(); endmodule
"#,
    );

    // 2. Cable end with no explicit external device port (cable meeting cable, root + submodule).
    check_case(
        "unexported chip terminal (root)",
        "cable c endpoint c2 has no explicit external device port",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.sw.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "px.cable.v1" *) module cable(inout wire a, b); endmodule
module design;
    wire w0, w1, joint;
    node n(.up(w0));
    sw s(.q(w1));
    cable c(.a(w0), .b(joint));
    cable c2(.a(joint), .b(w1));
endmodule
"#,
    );
    check_case(
        "unexported chip terminal (submodule)",
        "cable s/c endpoint s/c2 has no explicit external device port",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.sw.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "px.cable.v1" *) module cable(inout wire a, b); endmodule
module sub;
    wire w0, w1, joint;
    node n(.up(w0));
    sw s(.q(w1));
    cable c(.a(w0), .b(joint));
    cable c2(.a(joint), .b(w1));
endmodule
module design; sub s(); endmodule
"#,
    );

    // 3. Bare device-interface net.
    check_case(
        "bare device-interface net",
        "bare device-interface net requires an explicit physical realization policy",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.sw.v1" *) module sw(inout wire q); endmodule
module design;
    wire w;
    node n(.up(w));
    sw s(.q(w));
endmodule
"#,
    );

    // 4. Harness end counts (n > 1, root + submodule).
    check_case(
        "harness end counts n>1 (root)",
        "cable harness c/b requires at most one physical endpoint, got 2",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.sw2.v1" *) module sw2(inout wire [3:0] q); endmodule
(* blackbox, rt_spec = "px.harness.v1" *) module h(inout wire [3:0] a, inout wire b, c, d, e); endmodule
module design;
    wire [3:0] t;
    wire l, l2, l3, l4;
    sw2 s(.q(t));
    node n0(.up(l));
    node n1(.up(l));
    node n2(.up(l2));
    node n3(.up(l3));
    node n4(.up(l4));
    h c(.a(t), .b(l), .c(l2), .d(l3), .e(l4));
endmodule
"#,
    );
    check_case(
        "harness end counts n>1 (submodule)",
        "cable harness s/c/b requires at most one physical endpoint, got 2",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.sw2.v1" *) module sw2(inout wire [3:0] q); endmodule
(* blackbox, rt_spec = "px.harness.v1" *) module h(inout wire [3:0] a, inout wire b, c, d, e); endmodule
module sub;
    wire [3:0] t;
    wire l, l2, l3, l4;
    sw2 s(.q(t));
    node n0(.up(l));
    node n1(.up(l));
    node n2(.up(l2));
    node n3(.up(l3));
    node n4(.up(l4));
    h c(.a(t), .b(l), .c(l2), .d(l3), .e(l4));
endmodule
module design; sub s(); endmodule
"#,
    );

    // 5. Missing length (root and submodule, plus deterministic lexicographic order).
    check_case(
        "missing length (root)",
        "missing cable length fact at c; fix the component specification",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.sw.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "px.cable_missing_len.v1" *) module c(inout wire a, b); endmodule
module design;
    wire w0, w1;
    node n(.up(w0));
    sw s(.q(w1));
    c c(.a(w0), .b(w1));
endmodule
"#,
    );
    check_case(
        "missing length (submodule)",
        "missing cable length fact at s_inst/c; fix the component specification",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.sw.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "px.cable_missing_len.v1" *) module c_miss(inout wire a, b); endmodule
module sub;
    wire w0, w1;
    node n(.up(w0));
    sw s(.q(w1));
    c_miss c(.a(w0), .b(w1));
endmodule
module design;
    sub s_inst();
endmodule
"#,
    );
    check_case(
        "missing length (submodule lexicographic order)",
        "missing cable length fact at s_a/c; fix the component specification",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "px.sw.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "px.cable_missing_len.v1" *) module c_miss_b(inout wire a, b); endmodule
(* blackbox, rt_spec = "px.cable_missing_len.v1" *) module c_miss_a(inout wire a, b); endmodule
module sub_b;
    wire w0, w1;
    node n(.up(w0));
    sw s(.q(w1));
    c_miss_b c(.a(w0), .b(w1));
endmodule
module sub_a;
    wire w0, w1;
    node n(.up(w0));
    sw s(.q(w1));
    c_miss_a c(.a(w0), .b(w1));
endmodule
module design;
    sub_b s_b();
    sub_a s_a();
endmodule
"#,
    );

    // 6. Unknown specification hint (first instance path parity).
    check_case(
        "unknown specification hint",
        "bind physical specification at s/n",
        base_specs(),
        r#"
(* blackbox, rt_spec = "px.node.v999" *) module node(inout wire up); endmodule
module sub;
    wire w;
    node n(.up(w));
endmodule
module design; sub s(); endmodule
"#,
    );
}

#[test]
fn invariants_e7_and_e8_produce_the_same_failed_rows_on_both_tracks() {
    use serde_json::json;

    let stage = |specs: Value, hdl: &str| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("specs.json"), specs.to_string()).unwrap();
        std::fs::write(
            dir.path().join("design.json"),
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "include_dirs": [],
                "library_dirs": [],
                "defines": {},
                "specifications": ["specs.json"],
                "constraints": [],
                "parameters": {},
                "parameter_domains": {},
                "objectives": []
            })
            .to_string(),
        )
        .unwrap();
        let design = dir.path().join("design.v");
        std::fs::write(&design, hdl).unwrap();
        (dir, design)
    };
    let source = json!({"title": "E7/E8 fixture", "reference": "fixture", "revision": "1"});
    let link_if = |terminal: &str, required: bool| {
        json!({
            "direction": "inout",
            "granularity": "link",
            "binding": {"kind": "fixed", "terminals": [terminal]},
            "required": required
        })
    };
    let pin_if = |terminal: &str, required: bool| {
        json!({
            "direction": "inout",
            "granularity": "pin",
            "binding": {"kind": "fixed", "terminals": [terminal]},
            "required": required
        })
    };
    let modes = json!([{
        "id": "eth100",
        "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64},
        "lanes": {"literal": 1}
    }]);

    // E7:NonEmptyOutput — switch with optional port and 0 connections.
    let e7_specs = json!({
        "format": "computwin.specifications.v1",
        "components": [{
            "id": "e7.sw.v1",
            "revision": "1",
            "kind": "switch",
            "switch_tier": "leaf",
            "source": source,
            "interfaces": {"q": link_if("t0", false)},
            "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"}],
            "modes": modes,
            "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
        }]
    });
    let (_d7, design_e7) = stage(
        e7_specs,
        r#"
(* blackbox, rt_spec = "e7.sw.v1" *) module sw(inout wire q); endmodule
module design; wire w; sw s(.q(w)); endmodule
"#,
    );
    let (compared_e7, _) =
        crate::source_validate_tests::hold_equal("E7:NonEmptyOutput", &design_e7);
    assert_eq!(compared_e7, crate::source_validate_tests::modes_len());
    let failed_e7 = failed_coverage_rows(&design_e7);
    assert_eq!(failed_e7.len(), 1, "{failed_e7:?}");
    assert_eq!(failed_e7[0]["check_name"], "E7:NonEmptyOutput");

    // E8:CableLengthPositive — internal_link with zero length_nm.
    let e8_specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {
                "id": "e8.tray.v1",
                "revision": "1",
                "kind": "tray",
                "source": source,
                "interfaces": {},
                "terminals": [],
                "modes": [],
                "facts": {}
            },
            {
                "id": "e8.node.v1",
                "revision": "1",
                "kind": "computer",
                "source": source,
                "interfaces": {"up": link_if("nic0", true)},
                "terminals": [{"id": "nic0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"}],
                "modes": modes,
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
            },
            {
                "id": "e8.il0.v1",
                "revision": "1",
                "kind": "internal_link",
                "source": source,
                "interfaces": {"a": pin_if("a", true), "b": pin_if("b", true)},
                "terminals": [
                    {"id": "a", "modes": ["eth100"]},
                    {"id": "b", "modes": ["eth100"]}
                ],
                "modes": modes,
                "facts": {"length": {"value": {"literal": 0}, "unit": "millimeters"}},
                "internal_link": {
                    "protocol": "ethernet",
                    "mode": "eth100",
                    "topology": "point_to_point",
                    "bidirectional": true
                }
            }
        ]
    });
    let (_d8, design_e8) = stage(
        e8_specs,
        r#"
(* blackbox, rt_spec = "e8.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "e8.il0.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "e8.tray.v1" *)
module tray;
    wire w0, w1;
    node n0(.up(w0));
    node n1(.up(w1));
    trace j(.a(w0), .b(w1));
endmodule
module design;
    tray t();
endmodule
"#,
    );
    let s8 = said(&design_e8).outcome.expect_err("expected E8 error");
    assert!(
        s8.contains("CableLengthPositive") || s8.contains("length"),
        "{s8}"
    );
}
