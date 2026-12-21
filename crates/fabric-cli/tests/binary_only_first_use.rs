//! RT-ARCH-808 second first-use trial (findings 21-27): a user with only the release binary and
//! `--help` goes from nothing to a validated, built design. Every test runs a binary copied out of
//! the build directory into an install layout (`bin/` beside `share/computwin`) and runs it from an
//! empty working directory, so nothing reads the repository by accident.
use crate::common;
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// `<dir>/bin/computwin` beside `<dir>/share/computwin`, whose `libraries` and `specifications`
/// are the repository's. Returns the binary.
fn installed_binary(dir: &Path) -> PathBuf {
    let share = dir.join("share/computwin");
    std::fs::create_dir_all(&share).unwrap();
    for part in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(common::workspace_root().join(part), share.join(part)).unwrap();
    }
    copied_binary(dir)
}

fn copied_binary(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let binary = dir.join("bin/computwin");
    std::fs::copy(env!("CARGO_BIN_EXE_computwin"), &binary).unwrap();
    binary
}

/// Run a freshly copied binary. Another test thread may fork while this binary's copy is still
/// open for writing, which makes the exec fail with "Text file busy"; the copy is complete, so
/// retry until the other thread's child has exec'd.
fn output_of(command: &mut Command) -> Output {
    for _ in 0..100 {
        match command.output() {
            Err(error) if error.raw_os_error() == Some(26) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => return result.unwrap(),
        }
    }
    command.output().unwrap()
}

/// Run `binary` in `cwd`; the gate exports RUST_LOG, and these tests pin the default filter.
fn run(binary: &Path, cwd: &Path, args: &[&str]) -> Output {
    output_of(
        Command::new(binary)
            .args(args)
            .current_dir(cwd)
            .env_remove("RUST_LOG")
            .env_remove("COMPUTWIN_SHARE"),
    )
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Finding 21: `init` writes a design that validates and builds as written.
#[test]
fn init_writes_a_design_that_validates_and_builds_from_a_copied_binary() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let init = run(&binary, cwd.path(), &["init", "mine"]);
    assert!(init.status.success(), "{}", text(&init));
    let manifest = std::fs::read_to_string(cwd.path().join("mine/design.json")).unwrap();
    assert!(manifest.contains("bundled:libraries/devices"), "{manifest}");
    assert!(!manifest.contains(".."), "{manifest}");
    for file in ["design.v", "constraints.tcl"] {
        assert!(cwd.path().join("mine").join(file).is_file(), "{file}");
    }
    let validated = run(&binary, cwd.path(), &["validate", "mine/design.v"]);
    assert!(validated.status.success(), "{}", text(&validated));
    let built = run(
        &binary,
        cwd.path(),
        &["build", "mine/design.v", "-o", "out.graph"],
    );
    assert!(built.status.success(), "{}", text(&built));
    let described = run(&binary, cwd.path(), &["target", "describe", "out.graph"]);
    assert!(
        text(&described).contains("hosts[0]/server"),
        "{}",
        text(&described)
    );
    // It never overwrites.
    let again = run(&binary, cwd.path(), &["init", "mine"]);
    assert!(!again.status.success());
    assert!(text(&again).contains("already exists"), "{}", text(&again));
}

/// Finding 21: the module list is read from the bundled tree, not from a table in the binary.
#[test]
fn library_list_and_show_are_derived_from_the_bundled_tree() {
    let install = tempfile::tempdir().unwrap();
    let binary = copied_binary(install.path());
    let share = install.path().join("share/computwin");
    for part in [
        "libraries/devices",
        "libraries/topologies",
        "specifications",
    ] {
        std::fs::create_dir_all(share.join(part)).unwrap();
    }
    std::fs::write(
        share.join("libraries/devices/widgets.v"),
        "// A made-up widget.\n(* blackbox, rt_spec = \"widget.v1\" *)\nmodule zz_widget #(parameter SPAN_MM = 0)(inout wire [3:0] pins, inout wire gnd); endmodule\n",
    )
    .unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let listed = text(&run(&binary, cwd.path(), &["library", "list"]));
    assert!(
        listed.contains("1 of 1 bundled library modules"),
        "{listed}"
    );
    assert!(
        listed.contains("zz_widget #(SPAN_MM=0) (inout [3:0] pins, inout gnd)"),
        "{listed}"
    );
    let shown = text(&run(&binary, cwd.path(), &["library", "show", "zz_widget"]));
    for needle in [
        "widget.v1",
        "SPAN_MM=0",
        "inout [3:0] pins",
        "A made-up widget",
    ] {
        assert!(shown.contains(needle), "{needle}: {shown}");
    }
    let missing = run(&binary, cwd.path(), &["library", "show", "zz"]);
    assert!(!missing.status.success());
    assert!(
        text(&missing).contains("similar: zz_widget"),
        "{}",
        text(&missing)
    );

    // The real tree: every module the generated index counts is listed.
    let real = tempfile::tempdir().unwrap();
    let binary = installed_binary(real.path());
    let all = text(&run(&binary, cwd.path(), &["library", "list"]));
    let index =
        std::fs::read_to_string(common::workspace_root().join("libraries/INDEX.md")).unwrap();
    let count = index
        .split("lists all ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .unwrap();
    assert!(
        all.contains(&format!("{count} of {count} bundled library modules")),
        "{count}"
    );
    assert!(all.contains("rt_leaf16 (inout [15:0] p)"), "rt_leaf16");
}

/// Finding 21: `--help` names `init` and the library command in its first lines.
#[test]
fn help_names_init_and_library_in_its_first_lines() {
    let cwd = tempfile::tempdir().unwrap();
    let binary = copied_binary(cwd.path());
    let help = text(&run(&binary, cwd.path(), &["--help"]));
    let top = help.lines().take(8).collect::<Vec<_>>().join("\n");
    assert!(top.contains("computwin init"), "{top}");
    assert!(top.contains("computwin library list"), "{top}");
}

/// A project directory holding `design.v` and the given `design.json` text.
fn project_with_manifest(dir: &Path, manifest: &str) {
    std::fs::write(dir.join("design.v"), "module top; endmodule\n").unwrap();
    std::fs::write(dir.join("design.json"), manifest).unwrap();
}

/// Finding 22: a missing or wrong `format` names the accepted value, and a wrong one is rejected
/// before any other field is read.
#[test]
fn a_missing_or_wrong_format_names_the_accepted_value_at_once() {
    let install = tempfile::tempdir().unwrap();
    let binary = copied_binary(install.path());
    let project = tempfile::tempdir().unwrap();
    for (manifest, needles) in [
        (
            "{}",
            &["missing field \"format\"", "computwin.design.v1"][..],
        ),
        (
            r#"{"format":"computwin.design/v1"}"#,
            &["found computwin.design/v1", "accepted computwin.design.v1"][..],
        ),
        (
            r#"{"format":7,"bogus":1}"#,
            &["found 7", "accepted computwin.design.v1"][..],
        ),
    ] {
        project_with_manifest(project.path(), manifest);
        let output = run(&binary, project.path(), &["validate", "design.v"]);
        let message = text(&output);
        assert!(!output.status.success(), "{manifest}");
        for needle in needles {
            assert!(message.contains(needle), "{manifest}: {needle}: {message}");
        }
        // Not the later field errors the trial walked through one by one.
        assert!(
            !message.contains("missing field `top`") && !message.contains("unknown field"),
            "{manifest}: {message}"
        );
    }
}

/// Finding 22: the manifest's fields are in `validate --help` and `build --help`.
#[test]
fn validate_and_build_help_document_the_manifest_fields() {
    let cwd = tempfile::tempdir().unwrap();
    let binary = copied_binary(cwd.path());
    for command in ["validate", "build"] {
        let help = text(&run(&binary, cwd.path(), &[command, "--help"]));
        for field in [
            "format",
            "top",
            "sources",
            "include_dirs",
            "library_dirs",
            "defines",
            "specifications",
            "constraints",
            "parameters",
            "parameter_domains",
            "objectives",
            "generation_locks",
            "vendor_pin_tables",
            "resource_budgets",
            "computwin.design.v1",
            "bundled:",
        ] {
            assert!(help.contains(field), "{command}: {field}: {help}");
        }
    }
}

/// Finding 23: `validate design.v` without `design.json` says what the manifest is and suggests
/// `computwin init`.
#[test]
fn a_missing_manifest_says_what_it_is_and_suggests_init() {
    let install = tempfile::tempdir().unwrap();
    let binary = copied_binary(install.path());
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("design.v"), "module top; endmodule\n").unwrap();
    for command in ["validate", "build"] {
        let output = run(&binary, project.path(), &[command, "design.v"]);
        let message = text(&output);
        assert!(!output.status.success());
        for needle in [
            "missing adjacent design.json",
            "design manifest",
            "names the top module",
            "computwin init DIR",
        ] {
            assert!(message.contains(needle), "{command}: {needle}: {message}");
        }
        assert!(
            message.lines().next().unwrap().contains("computwin init"),
            "the first line carries the advice: {message}"
        );
    }
}

/// Finding 24: an empty design says what counts as inventory and points to the library command.
#[test]
fn an_empty_design_says_what_counts_as_inventory() {
    let install = tempfile::tempdir().unwrap();
    let binary = copied_binary(install.path());
    let project = tempfile::tempdir().unwrap();
    project_with_manifest(
        project.path(),
        r#"{"format":"computwin.design.v1","top":"top","sources":["design.v"]}"#,
    );
    let output = run(&binary, project.path(), &["validate", "design.v"]);
    let message = text(&output);
    assert!(!output.status.success());
    for needle in [
        "design has no supported physical inventory",
        "instantiated below the top module",
        "computwin library list",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}

/// Finding 25: a missing module prints its one meaningful line, with file:line, and names the
/// library command; the full Yosys log is behind `-v`.
#[test]
fn a_missing_module_prints_one_line_and_the_yosys_log_needs_verbose() {
    let install = tempfile::tempdir().unwrap();
    let binary = copied_binary(install.path());
    let project = tempfile::tempdir().unwrap();
    project_with_manifest(
        project.path(),
        r#"{"format":"computwin.design.v1","top":"top","sources":["design.v"]}"#,
    );
    std::fs::write(
        project.path().join("design.v"),
        "module top;\n  server s0();\nendmodule\n",
    )
    .unwrap();
    let output = run(&binary, project.path(), &["validate", "design.v"]);
    let message = text(&output);
    assert!(!output.status.success());
    assert!(message.lines().count() <= 3, "{message}");
    for needle in [
        "module `server` is not defined",
        "`s0` in module `top`",
        "design.v:2",
        "computwin library list",
        "-v prints the full Yosys log",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
    assert!(!message.contains("Executing script file"), "{message}");

    let verbose = text(&run(
        &binary,
        project.path(),
        &["-v", "validate", "design.v"],
    ));
    assert!(
        verbose.contains("module `server` is not defined"),
        "{verbose}"
    );
    // The native front end (the default) has no Yosys script; it reports the same failure lines.
    assert!(verbose.contains("is not part of the design"), "{verbose}");
    // The full log is Yosys's own: force it.
    let forced = text(&output_of(
        Command::new(&binary)
            .args(["-v", "validate", "design.v"])
            .current_dir(project.path())
            .env_remove("RUST_LOG")
            .env_remove("COMPUTWIN_SHARE")
            .env("COMPUTWIN_FRONTEND", "yosys"),
    ));
    assert!(forced.contains("Executing script file"), "{forced}");
}

/// Finding 8: a binary copied out of the build directory finds the bundled tree through
/// COMPUTWIN_SHARE; a set variable that is not a bundled tree is an error that names it.
#[test]
fn a_copied_binary_finds_the_bundled_tree_through_compute_share() {
    let install = tempfile::tempdir().unwrap();
    // No share/computwin beside this binary.
    let binary = copied_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let with_share = |share: &Path, args: &[&str]| {
        output_of(
            Command::new(&binary)
                .args(args)
                .current_dir(cwd.path())
                .env_remove("RUST_LOG")
                .env("COMPUTWIN_SHARE", share),
        )
    };
    let listed = with_share(&common::workspace_root(), &["library", "list", "rt_fiber"]);
    assert!(listed.status.success(), "{}", text(&listed));
    assert!(
        text(&listed).contains("rt_fiber #(LENGTH_MM=0)"),
        "{}",
        text(&listed)
    );

    let empty = tempfile::tempdir().unwrap();
    let rejected = with_share(empty.path(), &["library", "list"]);
    let message = text(&rejected);
    assert!(!rejected.status.success());
    for needle in [
        "COMPUTWIN_SHARE=",
        "does not hold libraries/ and specifications/",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}

/// Finding 8: the help documents the rule.
#[test]
fn help_documents_where_the_bundled_tree_is_found() {
    let cwd = tempfile::tempdir().unwrap();
    let binary = copied_binary(cwd.path());
    let help = text(&run(&binary, cwd.path(), &["--help"]));
    for needle in [
        "COMPUTWIN_SHARE",
        "share/computwin",
        "bundled:",
        "libraries/",
        "specifications/",
    ] {
        assert!(help.contains(needle), "{needle}: {help}");
    }
}

/// Finding 26: `missing declared input bundled:...` says whether the bundled tree was found,
/// where, and lists what the subtree asked for holds; when it is not found it says where it
/// looked.
#[test]
fn a_missing_bundled_input_says_whether_the_tree_was_found_and_what_it_holds() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let project = tempfile::tempdir().unwrap();
    let manifest = |library: &str| {
        format!(
            r#"{{"format":"computwin.design.v1","top":"top","sources":["design.v"],"library_dirs":["{library}"]}}"#
        )
    };
    project_with_manifest(project.path(), &manifest("bundled:libraries/absent"));
    let output = run(&binary, project.path(), &["validate", "design.v"]);
    let message = text(&output);
    assert!(!output.status.success());
    let first = message.lines().next().unwrap();
    for needle in [
        "missing declared input bundled:libraries/absent",
        "the bundled tree was found at",
        "share/computwin",
        "has no libraries/absent",
        "bundled:libraries holds: INDEX.md, README.md, devices/, examples/, topologies/",
    ] {
        assert!(first.contains(needle), "{needle}: {message}");
    }

    // A first component that does not exist lists the tree's own entries, bounded.
    project_with_manifest(project.path(), &manifest("bundled:x"));
    let message = text(&run(&binary, project.path(), &["validate", "design.v"]));
    assert!(
        message.contains("the bundled tree holds: ") && message.contains("libraries/"),
        "{message}"
    );

    // A tree that is not found says where it looked and how to fix it.
    let cwd = tempfile::tempdir().unwrap();
    let copied = copied_binary(cwd.path());
    let empty = tempfile::tempdir().unwrap();
    let output = output_of(
        Command::new(&copied)
            .args(["validate", "design.v"])
            .current_dir(project.path())
            .env_remove("RUST_LOG")
            .env("COMPUTWIN_SHARE", empty.path()),
    );
    let message = text(&output);
    assert!(
        message.contains("COMPUTWIN_SHARE=") && message.contains("does not hold libraries/"),
        "{message}"
    );
}

/// Finding 28: the design `init` writes is dual-homed, and the remedies for the two failures the
/// trial hit name the module and the specification file.
#[test]
fn init_writes_a_dual_homed_leaf_spine() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    assert!(run(&binary, cwd.path(), &["init", "mine"]).status.success());
    let built = run(
        &binary,
        cwd.path(),
        &["build", "mine/design.v", "-o", "out.graph"],
    );
    assert!(built.status.success(), "{}", text(&built));
    let ports = text(&run(
        &binary,
        cwd.path(),
        &["ports", "out.graph", "hosts[0]/server"],
    ));
    assert!(
        ports.contains("hosts[0]/server/nic0") && ports.contains("hosts[0]/server/nic1"),
        "{ports}"
    );
    let described = text(&run(
        &binary,
        cwd.path(),
        &["target", "describe", "out.graph"],
    ));
    for group in [
        "4 device, for example hosts[0]/server",
        "2 device, for example leaf_a",
        "2 device, for example spine_a",
    ] {
        assert!(described.contains(group), "{group}: {described}");
    }
}

/// Finding 28: `unknown specification X` names the bundled file that defines X, read from the
/// bundled tree; a module with one port wired twice says it has one port.
#[test]
fn a_missing_specification_names_its_bundled_file_and_a_one_port_module_says_so() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let project = tempfile::tempdir().unwrap();
    // The two-port server, with its specification file left out of the manifest.
    let manifest = |specifications: &str| {
        format!(
            r#"{{"format":"computwin.design.v1","top":"design","sources":["design.v"],
"library_dirs":["bundled:libraries/devices","bundled:libraries/topologies"],"specifications":{specifications}}}"#
        )
    };
    std::fs::write(
        project.path().join("design.v"),
        "module design;\n  wire [1:0] nic;\n  rt_illustrative_gpu_computer #(.GPU_COUNT(0)) server(.uplink(nic));\nendmodule\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join("design.json"),
        manifest(r#"["bundled:specifications/illustrative.json"]"#),
    )
    .unwrap();
    let output = run(&binary, project.path(), &["validate", "design.v"]);
    let message = text(&output);
    assert!(!output.status.success());
    let first = message.lines().next().unwrap();
    for needle in [
        "unknown specification illustrative.gpu-capacity.computer.v1",
        "bundled:specifications/configured/illustrative-gpu-capacity.json",
        "add it to \"specifications\" in design.json",
    ] {
        assert!(first.contains(needle), "{needle}: {message}");
    }

    // One server port wired to two cables.
    std::fs::write(
        project.path().join("design.v"),
        "module design;\n  wire [15:0] leaf0, leaf1;\n  wire nic;\n  rt_leaf16 a(.p(leaf0));\n  rt_leaf16 b(.p(leaf1));\n  rt_server server(.uplink(nic));\n  rt_fiber #(.LENGTH_MM(2000)) c0(.a(nic),.b(leaf0[0]));\n  rt_fiber #(.LENGTH_MM(2000)) c1(.a(nic),.b(leaf1[0]));\nendmodule\n",
    )
    .unwrap();
    let output = run(&binary, project.path(), &["validate", "design.v"]);
    let message = text(&output);
    assert!(!output.status.success());
    for needle in [
        "requires exactly one physical endpoint",
        "server is a module with one port",
        "computwin library show MODULE",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}

/// The design `init` writes, with leaf_b's uplinks removed (the third trial's break).
fn broken_design(binary: &Path, cwd: &Path) {
    assert!(run(binary, cwd, &["init", "broken"]).status.success());
    let path = cwd.join("broken/design.v");
    let source = std::fs::read_to_string(&path).unwrap();
    let start = source.find("    rt_leaf_spine_links").unwrap();
    let end = source.find("endmodule").unwrap();
    let fixed = format!(
        "{}    rt_leaf_spine_links #(.LEAVES(1),.SPINES(2),.LINKS_PER_PAIR(2),.LENGTH_MM(8000)) fabric(\n        .leaf_ports(leaf0[11:8]),.spine_ports({{spine1[1:0], spine0[1:0]}}));\n{}",
        &source[..start],
        &source[end..]
    )
    .replace("    assign leaf_uplinks = {leaf1[11:8], leaf0[11:8]};\n", "")
    .replace("    assign spine_downlinks = {spine1[3:0], spine0[3:0]};\n", "")
    .replace("    wire [7:0] leaf_uplinks, spine_downlinks;\n", "");
    std::fs::write(path, fixed).unwrap();
}

/// Finding 29: a reachability failure names the NICs by path and the devices on each side of the
/// cut, in the text and in the JSON.
#[test]
fn a_reachability_failure_names_the_devices_on_each_side_of_the_cut() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    broken_design(&binary, cwd.path());
    let output = run(&binary, cwd.path(), &["validate", "broken/design.v"]);
    let message = text(&output);
    assert!(!output.status.success(), "{message}");
    for row in [
        "graph.full_mesh_reachability",
        "graph.fabric_only_reachability",
        "graph.no_partitions",
    ] {
        let line = message
            .lines()
            .find(|line| line.contains(row))
            .unwrap_or_else(|| panic!("{row}: {message}"));
        for needle in [
            "no path between 2 components",
            "component 1: switches leaf_a, spine_a, spine_b",
            "component 2: switches leaf_b",
            "hosts[0]/server/nic0",
            "hosts[0]/server/nic1",
        ] {
            assert!(line.contains(needle), "{row}: {needle}: {line}");
        }
    }
    assert!(!message.contains("listed in details"), "{message}");

    let json = run(
        &binary,
        cwd.path(),
        &["validate", "broken/design.v", "--format", "json"],
    );
    let report: serde_json::Value = serde_json::from_slice(&json.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", text(&json)));
    let check = |name: &str| {
        let mut found = None;
        let mut stack = vec![&report];
        while let Some(value) = stack.pop() {
            match value {
                serde_json::Value::Object(map) => {
                    if map.get("check_name").and_then(|n| n.as_str()) == Some(name) {
                        found = Some(value);
                    }
                    stack.extend(map.values());
                }
                serde_json::Value::Array(list) => stack.extend(list),
                _ => {}
            }
        }
        found.unwrap_or_else(|| panic!("{name} missing"))
    };
    let scratch = tempfile::tempdir().unwrap();
    let failed = fabric_engine::model_store::physical::build_archive(
        &cwd.path().join("broken/design.v"),
        scratch.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("broken design must fail validation")
    .downcast::<fabric_engine::model_store::physical::FailedChecks>()
    .unwrap();
    let reported = &fabric_engine::build::design_rows::ROW_IDS;
    let expected = failed
        .checks
        .report
        .checks()
        .iter()
        .filter(|row| reported.contains(&row.check_name()))
        .map(|row| serde_json::to_value(row).unwrap())
        .collect::<Vec<_>>();
    let actual = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row["check_name"]
                .as_str()
                .is_some_and(|name| reported.contains(&name))
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
    for name in [
        "graph.full_mesh_reachability",
        "graph.fabric_only_reachability",
    ] {
        let details = &check(name)["details"];
        let samples = details["sample_unreachable"].as_array().unwrap();
        assert!(!samples.is_empty(), "{name}");
        for sample in samples {
            for key in ["source_path", "unreachable_path"] {
                assert!(
                    sample[key]
                        .as_str()
                        .is_some_and(|path| path.starts_with("hosts[")),
                    "{name}: {key}: {sample}"
                );
            }
        }
        let listed = details["cut"]["listed"].as_array().unwrap();
        assert_eq!(listed.len(), 2, "{name}");
        let switches: Vec<&str> = listed
            .iter()
            .flat_map(|component| component["devices"].as_array().unwrap())
            .filter_map(|device| device.as_str())
            .collect();
        assert!(
            switches.contains(&"leaf_b") && switches.contains(&"spine_a"),
            "{name}: {switches:?}"
        );
    }
}

/// A built graph of the design `init` writes.
fn built_starter(binary: &Path, cwd: &Path) -> &'static str {
    assert!(run(binary, cwd, &["init", "mine"]).status.success());
    let built = run(
        binary,
        cwd,
        &["build", "mine/design.v", "-o", "design.graph"],
    );
    assert!(built.status.success(), "{}", text(&built));
    "design.graph"
}

/// Finding 30: a device's `connections` answers with its fabric ports' relations by default,
/// the internal ports behind an explicit argument.
#[test]
fn a_devices_connections_lead_with_its_fabric_ports() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let graph = built_starter(&binary, cwd.path());
    let query = |arguments: &str| {
        run(
            &binary,
            cwd.path(),
            &[
                "target",
                "query",
                graph,
                "--operation",
                "connections",
                "--arguments",
                arguments,
                "--json",
            ],
        )
    };
    let device = r#"{"kind":"device","path":"hosts[0]/server"}"#;
    // The help's own example, as written.
    let fabric = query(&format!(r#"{{"entity":{device},"direction":"both"}}"#));
    assert!(fabric.status.success(), "{}", text(&fabric));
    let fabric: serde_json::Value = serde_json::from_slice(&fabric.stdout).unwrap();
    let items = fabric["items"].as_array().unwrap();
    // Six relations, all at nic0 and nic1: each port's binding, link and cable.
    let mut kinds: Vec<&str> = items
        .iter()
        .map(|item| item["kind"].as_str().unwrap())
        .collect();
    kinds.sort_unstable();
    assert_eq!(
        kinds,
        [
            "fabric_binding",
            "fabric_binding",
            "fabric_link",
            "fabric_link",
            "physical_cable",
            "physical_cable"
        ],
        "{fabric}"
    );
    // With the argument, the internal ports come too (more than a default page holds).
    let internal = query(&format!(
        r#"{{"entity":{device},"direction":"both","include_internal_ports":true}}"#
    ));
    let message = text(&internal);
    assert!(!internal.status.success(), "{message}");
    for needle in [
        "more than one page",
        "Raise \\\"page_size\\\" in --arguments",
        "at most 1000",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
    let internal = query(&format!(
        r#"{{"entity":{device},"direction":"both","include_internal_ports":true,"page_size":1000}}"#
    ));
    assert!(internal.status.success(), "{}", text(&internal));
    let internal: serde_json::Value = serde_json::from_slice(&internal.stdout).unwrap();
    assert!(
        internal["items"].as_array().unwrap().len() > 100,
        "{}",
        internal["returned_count"]
    );
}

/// Finding 30: every `computwin ...` example in every `--help` runs as written on a built design
/// (placeholders aside), except the few that need an installed GUI or a workspace.
#[test]
fn every_help_example_runs_as_written() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let graph = built_starter(&binary, cwd.path());
    // Examples are gathered from the help of every command, recursively.
    let mut helps = Vec::new();
    let mut pending = vec![Vec::<String>::new()];
    while let Some(path) = pending.pop() {
        let mut args = path.clone();
        args.push("--help".into());
        let help = text(&run(
            &binary,
            cwd.path(),
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
        ));
        let mut in_commands = false;
        for line in help.lines() {
            if line == "Commands:" {
                in_commands = true;
            } else if in_commands && !line.starts_with("  ") {
                in_commands = false;
            } else if in_commands {
                if let Some(name) = line
                    .split_whitespace()
                    .next()
                    .filter(|name| *name != "help")
                {
                    let mut next = path.clone();
                    next.push(name.to_owned());
                    pending.push(next);
                }
            }
        }
        helps.push(help);
    }
    // Needs the desktop app, a workspace or a router the user installs.
    const NOT_RUN: [&str; 5] = [
        "computwin view ",
        "computwin design ",
        "computwin artifacts ",
        "computwin route ",
        "computwin gather ",
    ];
    let mut ran = 0;
    for help in helps {
        for line in help.lines() {
            let trimmed = line.trim();
            let Some(command) = trimmed.strip_prefix("computwin ").map(|_| trimmed) else {
                continue;
            };
            if command == "computwin artifacts"
                || command.contains(" < ")
                || NOT_RUN.iter().any(|prefix| command.starts_with(prefix))
                || command.contains("my-design")
            {
                continue;
            }
            // `computwin ... MODEL`/`GRAPH`/`/tmp/design.graph` and the design file stand for what exists here.
            let command = command
                .replace("/tmp/design.graph", graph)
                .replace("design.graph", graph)
                .replace("MODEL", graph)
                .replace("GRAPH", graph)
                .replace("design.json", "mine/design.json")
                .replace("design.v ", "mine/design.v ")
                .replace("-o mine.graph", "-o again.graph");
            let command = if command.ends_with("design.v") {
                format!(
                    "{}mine/design.v",
                    &command[..command.len() - "design.v".len()]
                )
            } else {
                command
            };
            let words = shell_words(&command["computwin ".len()..]);
            let output = run(
                &binary,
                cwd.path(),
                &words.iter().map(String::as_str).collect::<Vec<_>>(),
            );
            assert!(
                output.status.success(),
                "help example failed: {command}\n{}",
                text(&output)
            );
            ran += 1;
        }
    }
    assert!(ran >= 12, "only {ran} examples found");
}

/// Split an example line into arguments, honouring single and double quotes.
fn shell_words(line: &str) -> Vec<String> {
    let (mut words, mut word, mut quote, mut started) = (Vec::new(), String::new(), None, false);
    for ch in line.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => {
                quote = Some(ch);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, c) => word.push(c),
        }
    }
    if started || !word.is_empty() {
        words.push(word);
    }
    words
}

/// Finding 31: a design that fails validation has no graph; the missing-graph error and
/// `simulate --help` say to fix the failing validate rows first.
#[test]
fn a_missing_graph_says_to_fix_the_failing_validate_rows_first() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    broken_design(&binary, cwd.path());
    let built = run(
        &binary,
        cwd.path(),
        &["build", "broken/design.v", "-o", "broken.graph"],
    );
    assert!(!built.status.success());
    assert!(
        !cwd.path().join("broken.graph").exists(),
        "no graph of an invalid design"
    );
    for args in [
        vec!["simulate", "broken.graph", "--fail-vertex", "leaf_a"],
        vec!["ports", "broken.graph", "leaf_a"],
        vec!["trace", "broken.graph", "--from", "a", "--to", "b"],
    ] {
        let output = run(&binary, cwd.path(), &args);
        let message = text(&output);
        assert!(!output.status.success(), "{args:?}");
        for needle in [
            "no graph at broken.graph",
            "writes a graph only for a design that passes validation",
            "run `computwin validate DESIGN` and fix its failing rows first",
        ] {
            assert!(message.contains(needle), "{args:?}: {needle}: {message}");
        }
    }
    let help = text(&run(&binary, cwd.path(), &["simulate", "--help"]));
    for needle in [
        "needs a built graph",
        "fix the failing `computwin validate` rows first",
    ] {
        assert!(help.contains(needle), "{needle}: {help}");
    }
}

/// Finding 32: `library --help` and the first line of `library list` say how to filter.
#[test]
fn library_help_and_the_list_header_say_how_to_filter() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let help = text(&run(&binary, cwd.path(), &["library", "--help"]));
    assert!(help.contains("computwin library list FILTER"), "{help}");
    assert!(help.contains("name or file"), "{help}");
    let listed = text(&run(&binary, cwd.path(), &["library", "list"]));
    let first = listed.lines().next().unwrap();
    assert!(first.contains("computwin library list FILTER"), "{first}");
    assert!(
        first.contains("e.g. `computwin library list fiber`"),
        "{first}"
    );
}

/// Finding 33: the caller context has an `os` field; unknown fields are still rejected.
#[test]
fn a_caller_context_carries_an_os_field() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let graph = built_starter(&binary, cwd.path());
    std::fs::write(
        cwd.path().join("ctx.json"),
        r#"{"format":"computwin.caller-context.v1","isa":"x86_64","os":"Linux","toolchain":"gcc 13","communication":"RoCE"}"#,
    )
    .unwrap();
    let guide = run(
        &binary,
        cwd.path(),
        &["target", "guide", graph, "--context", "ctx.json"],
    );
    let message = text(&guide);
    assert!(guide.status.success(), "{message}");
    assert!(message.contains("os: Linux"), "{message}");
    let json = run(
        &binary,
        cwd.path(),
        &["target", "guide", graph, "--context", "ctx.json", "--json"],
    );
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(
        value["caller_context"]["document"]["os"], "Linux",
        "{value}"
    );

    std::fs::write(
        cwd.path().join("bad.json"),
        r#"{"format":"computwin.caller-context.v1","kernel":"6.1"}"#,
    )
    .unwrap();
    let bad = run(
        &binary,
        cwd.path(),
        &["target", "guide", graph, "--context", "bad.json"],
    );
    let message = text(&bad);
    assert!(!bad.status.success());
    assert!(message.contains("fields isa, os, toolchain"), "{message}");
}

/// Findings 34 and 35: spare switch ports are not a uniformity warning; the cable-reach row
/// on the unplaced starter says what clears it.
#[test]
fn the_warnings_of_the_starter_design_say_what_clears_them() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    assert!(run(&binary, cwd.path(), &["init", "mine"]).status.success());
    let validated = run(&binary, cwd.path(), &["validate", "mine/design.v"]);
    let message = text(&validated);
    assert!(validated.status.success(), "{message}");
    let row = |name: &str| {
        message
            .lines()
            .find(|line| line.contains(name))
            .unwrap_or_else(|| panic!("{name}: {message}"))
            .to_owned()
    };
    let degree = row("graph.uniform_degree");
    assert!(degree.contains("PASS"), "{degree}");
    assert!(!message.contains("cable every port"), "{message}");
    let reach = row("verify.CableLengthFeasibility");
    for needle in [
        "RT_CONNECTOR_POSITION_MM",
        "physical_context",
        "RT_POSITION_MM on the racks",
    ] {
        assert!(reach.contains(needle), "{needle}: {reach}");
    }
    assert!(!message.contains("listed in details"), "{message}");
}

/// Findings 34, 35 and 36: the design `init` writes validates with no WARN row. It has no
/// placement, so cable reach is information that says so.
#[test]
fn the_starter_design_validates_with_no_warnings() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    assert!(run(&binary, cwd.path(), &["init", "mine"]).status.success());
    let validated = run(&binary, cwd.path(), &["validate", "mine/design.v"]);
    let message = text(&validated);
    assert!(validated.status.success(), "{message}");
    let warn_rows: Vec<&str> = message
        .lines()
        .filter(|line| line.contains(" WARN "))
        .collect();
    assert!(warn_rows.is_empty(), "{warn_rows:#?}\n{message}");
    assert!(message.contains(", 0 warnings, 0 errors)"), "{message}");
    let reach = message
        .lines()
        .find(|line| line.contains("verify.CableLengthFeasibility"))
        .unwrap_or_else(|| panic!("{message}"));
    assert!(reach.contains("INFO"), "{reach}");
    assert!(reach.contains("no placement"), "{reach}");
}

// RT-ARCH-808 fourth first-use trial (findings 1, 2, 3 and 10): a binary-only user finds, authors
// and queries power, picks a template, reads which uplink bits belong to which ToR and learns
// which module joins racks.

/// Finding 1: bundled parts with power terminals are listed and shown with their limits.
#[test]
fn library_lists_power_parts_and_shows_their_power_terminals() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let listed = text(&run(&binary, cwd.path(), &["library", "list", "power"]));
    for part in [
        "rt_power_feed (output [3:0] out)",
        "rt_pdu (input feed, output [5:0] out)",
        "rt_server_psu (input ac, output dc)",
        "rt_powered_server (inout [1:0] uplink, input [1:0] ac)",
        "rt_powered_leaf16 (inout [15:0] p, input [1:0] ac)",
        "rt_power_cord",
    ] {
        assert!(listed.contains(part), "{part}: {listed}");
    }
    let shown = |module: &str| text(&run(&binary, cwd.path(), &["library", "show", module]));
    let pdu = shown("rt_pdu");
    assert!(
        pdu.contains("power in 207-253 V, current limit 32 A"),
        "{pdu}"
    );
    assert!(
        pdu.contains("out[5:0]  out0..out5  power out 207-253 V, current limit 10 A"),
        "{pdu}"
    );
    assert!(pdu.contains("illustrative-power.json"), "{pdu}");
    let psu = shown("rt_server_psu");
    assert!(
        psu.contains("power in") && psu.contains("power out 11.4-12.6 V"),
        "{psu}"
    );
    assert!(shown("rt_power_feed").contains("power out 207-253 V"));
    assert!(shown("rt_powered_server").contains("ac[1:0]  ac0..ac1  power in"));
    assert!(shown("rt_powered_leaf16").contains("ac[1:0]  ac0..ac1  power in"));
}

/// Finding 1: the help says how power is authored and how to ask what loses power.
#[test]
fn validate_and_simulate_help_explain_how_power_is_authored_and_queried() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    for command in ["validate", "simulate"] {
        let help = text(&run(&binary, cwd.path(), &[command, "--help"]));
        for needle in [
            "Power is authored as connections",
            "illustrative-power.json",
            "rt_power_cord",
            "P1:DownstreamPowerBudget",
            "RT_REACHABILITY_TERMINALS",
            "--fail-vertex feed_a",
            "lost some members but stay connected through others",
            "init DIR --template dual-rack-power",
        ] {
            assert!(
                help.contains(needle),
                "{command} help lacks {needle}: {help}"
            );
        }
    }
}

/// Finding 2: `init --help` lists the templates; an unknown one names the choices.
#[test]
fn init_lists_its_templates_and_writes_the_one_chosen() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let help = text(&run(&binary, cwd.path(), &["init", "--help"]));
    assert!(help.contains("--template"), "{help}");
    assert!(
        help.contains("leaf-spine") && help.contains("dual-rack-power"),
        "{help}"
    );
    assert!(help.contains("two independent power feeds"), "{help}");
    let unknown = run(&binary, cwd.path(), &["init", "x", "--template", "nope"]);
    assert!(!unknown.status.success());
    assert!(
        text(&unknown).contains("dual-rack-power"),
        "{}",
        text(&unknown)
    );
    let written = run(
        &binary,
        cwd.path(),
        &["init", "mine", "--template", "dual-rack-power"],
    );
    assert!(written.status.success(), "{}", text(&written));
    let manifest = std::fs::read_to_string(cwd.path().join("mine/design.json")).unwrap();
    assert!(manifest.contains("illustrative-power.json"), "{manifest}");
    let design = std::fs::read_to_string(cwd.path().join("mine/design.v")).unwrap();
    assert!(
        design.contains("rt_powered_rack") && design.contains("rt_leaf_spine_links"),
        "{design}"
    );
    // The default is still the leaf-spine.
    assert!(run(&binary, cwd.path(), &["init", "plain"])
        .status
        .success());
    let plain = std::fs::read_to_string(cwd.path().join("plain/design.v")).unwrap();
    assert!(plain.contains("rt_leaf16 leaf_a"), "{plain}");
}

/// Finding 3: a rack's `library show` lists its ports only; a rack derives its boundary, so it has
/// no per-bit groups.
#[test]
fn library_show_groups_the_uplink_bits_by_the_switch_they_reach() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    // A rack is a transparent container: its specification declares no terminals or exports, so
    // `library show` lists its ports and has no per-bit "port bits and terminals" section.
    for rack in ["rt_computer_rack", "rt_powered_rack"] {
        let shown = text(&run(&binary, cwd.path(), &["library", "show", rack]));
        assert!(
            shown.contains("ports:") && shown.contains("uplinks"),
            "{shown}"
        );
        assert!(!shown.contains("port bits and terminals"), "{shown}");
        assert!(!shown.contains("-> "), "{shown}");
    }
    // A device whose specification exports terminals still prints its per-bit groups.
    let computer = text(&run(
        &binary,
        cwd.path(),
        &["library", "show", "rt_azure_computer"],
    ));
    assert!(
        computer.contains("port bits and terminals")
            && computer
                .contains("nvlink[7:0]  nvlink_p0..nvlink_p7  nvlink  -> gpus[0]/chip.nvlink[7:0]"),
        "{computer}"
    );
}

/// Finding 10: the list and a rack's show say which modules join racks.
#[test]
fn the_library_names_the_modules_that_join_racks() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let listed = text(&run(&binary, cwd.path(), &["library", "list", "rack"]));
    let header = listed.lines().nth(1).unwrap_or_default();
    assert!(
        header.contains("rt_leaf_spine_links") && header.contains("joins racks"),
        "{header}"
    );
    let shown = text(&run(
        &binary,
        cwd.path(),
        &["library", "show", "rt_computer_rack"],
    ));
    assert!(
        shown.contains("joining racks:") && shown.contains("rt_leaf_spine_links"),
        "{shown}"
    );
}

/// The `Devices that ...` blocks of a simulate report as `(heading, indented lines)` pairs.
fn report_blocks(report: &str) -> Vec<(String, Vec<String>)> {
    let mut blocks: Vec<(String, Vec<String>)> = Vec::new();
    for line in report.lines() {
        if line.starts_with("  Devices that") {
            blocks.push((line.trim().to_string(), Vec::new()));
        } else if line.starts_with("    ") {
            if let Some(block) = blocks.last_mut() {
                block.1.push(line.trim().to_string());
            }
        }
    }
    blocks
}

/// Findings 1 and 2: the `dual-rack-power` template builds and validates with no single-point
/// cord warning (every server and ToR is dual-fed), and a feed failure cuts nothing off: all 12
/// devices (8 servers, 4 ToRs) lose one power input and stay connected through the other.
#[test]
fn the_dual_rack_power_template_answers_what_loses_power() {
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let cwd = tempfile::tempdir().unwrap();
    let init = run(
        &binary,
        cwd.path(),
        &["init", "mine", "--template", "dual-rack-power"],
    );
    assert!(init.status.success(), "{}", text(&init));
    let validated = text(&run(&binary, cwd.path(), &["validate", "mine/design.v"]));
    assert!(validated.contains("Result: PASS"), "{validated}");
    // Every device has a cord from each feed, so no cord is a single point of failure.
    let no_bridges = validated
        .lines()
        .find(|line| line.contains("graph.no_bridges"))
        .unwrap_or_else(|| panic!("{validated}"));
    assert!(
        no_bridges.contains("INFO") && !no_bridges.contains("single point(s) of failure"),
        "{no_bridges}"
    );
    assert!(!validated.contains("power cord racks["), "{validated}");
    for row in [
        "P1:DownstreamPowerBudget",
        "P2:PowerLinkCompatibility",
        "P3:PowerLoadSourced",
    ] {
        assert!(
            validated
                .lines()
                .any(|line| line.contains(row) && line.contains("PASS")),
            "{row}: {validated}"
        );
    }
    let built = run(
        &binary,
        cwd.path(),
        &["build", "mine/design.v", "-o", "p.graph"],
    );
    assert!(built.status.success(), "{}", text(&built));
    let simulate = |vertex: &str| {
        let output = run(
            &binary,
            cwd.path(),
            &["simulate", "p.graph", "--fail-vertex", vertex],
        );
        assert!(output.status.success(), "{vertex}: {}", text(&output));
        text(&output)
    };
    let lost_every = |blocks: &[(String, Vec<String>)]| {
        blocks
            .iter()
            .find(|(heading, _)| heading.contains("lost every member"))
            .map(|(_, lines)| lines.clone())
            .unwrap_or_default()
    };
    // Feed A: nothing is lost; all eight servers and four ToRs keep power on feed B.
    let report = simulate("feed_a");
    let blocks = report_blocks(&report);
    assert!(lost_every(&blocks).is_empty(), "{report}");
    assert!(
        report.contains("No device is cut off: 12 device(s) lost redundancy and stay connected."),
        "{report}"
    );
    let kept = blocks
        .iter()
        .find(|(heading, _)| {
            heading.contains("lost some members but stay connected through others")
        })
        .unwrap_or_else(|| panic!("{report}"));
    assert!(kept.0.contains("12 device(s)"), "{report}");
    assert_eq!(kept.1.len(), 12, "{report}");
    for line in &kept.1 {
        assert!(
            line.ends_with(": lost ac0; still has ac1"),
            "{line}\n{report}"
        );
    }
    assert_eq!(
        kept.1.iter().filter(|line| line.contains("/tor_")).count(),
        4,
        "{report}"
    );
    // Feed B is the mirror image.
    let report = simulate("feed_b");
    assert!(lost_every(&report_blocks(&report)).is_empty(), "{report}");
    assert!(
        report.contains("No device is cut off: 12 device(s) lost redundancy and stay connected."),
        "{report}"
    );
    assert!(report.contains("lost ac1; still has ac0"), "{report}");
    // One PDU: the four servers and the two ToRs of that rack lose one input and stay connected.
    let report = simulate("racks[0]/rack/pdu_a");
    let blocks = report_blocks(&report);
    let kept = blocks
        .iter()
        .find(|(heading, _)| {
            heading.contains("lost some members but stay connected through others")
        })
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(kept.1.len(), 6, "{report}");
    assert!(
        kept.1.iter().all(|line| line.starts_with("racks[0]/rack/")
            && line.ends_with(": lost ac0; still has ac1")),
        "{report}"
    );
    assert!(lost_every(&blocks).is_empty(), "{report}");

    // Without the feed's authored forwarding, its two outputs are physically separate.
    let project = cwd.path().join("mine");
    let spec = "specifications/configured/illustrative-power.json";
    let mut facts: serde_json::Value =
        serde_json::from_slice(&std::fs::read(common::workspace_root().join(spec)).unwrap())
            .unwrap();
    let feed = facts["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "illustrative.power.feed.v1")
        .unwrap();
    assert_eq!(
        feed.as_object_mut().unwrap().remove("forwarding").unwrap(),
        "all_ports"
    );
    std::fs::write(
        project.join("power.json"),
        serde_json::to_vec(&facts).unwrap(),
    )
    .unwrap();
    let manifest = project.join("design.json");
    let original = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        original.replace(&format!("bundled:{spec}"), "power.json"),
    )
    .unwrap();
    let broken = run(
        &binary,
        cwd.path(),
        &["build", "mine/design.v", "-o", "broken.graph"],
    );
    assert!(!broken.status.success(), "{}", text(&broken));
    assert!(
        text(&broken).contains("feed_a/out0 -> feed_a/out1 are unreachable"),
        "{}",
        text(&broken)
    );
    assert!(!cwd.path().join("broken.graph").exists());
}

#[test]
fn validation_lists_the_ordered_failing_pairs_of_a_crossed_composite_fabric() {
    let cwd = tempfile::tempdir().unwrap();
    let install = tempfile::tempdir().unwrap();
    let binary = installed_binary(install.path());
    let original = common::workspace_root().join("tests/fixtures/verilog/composite-switch");
    let source = std::fs::read_to_string(original.join("design.v")).unwrap();
    let (parts, pod) = source.split_once("module design;").unwrap();
    let pod = pod
        .replace("wire a_end, b_end;", "wire b_end;")
        .replace(
            "tray t(.port(tray_port));",
            "tray t(.port({tray_port[1], tray_end}));",
        )
        .replace("lead lead_a(.a(a_end), .b(tray_port[0]));", "");
    let design = cwd.path().join("design.v");
    std::fs::write(
        &design,
        format!(
            "{parts}\nmodule pod(inout wire a_end, tray_end);\n{pod}\n\
         module feeder(inout wire a, b);\nlead lead_a(.a(a), .b(b));\nendmodule\n\
         module design;\nwire [3:0] a, b;\n\
         genvar i;\nfor (i = 0; i < 4; i = i + 1) begin : pairs\n\
         pod p(.a_end(a[i]), .tray_end(b[i]));\n\
         feeder f(.a(a[i]), .b(b[i < 2 ? 1-i : i]));\nend\nendmodule\n"
        ),
    )
    .unwrap();
    for file in ["design.json", "devices.json"] {
        std::fs::copy(original.join(file), cwd.path().join(file)).unwrap();
    }
    let scratch = tempfile::tempdir().unwrap();
    let failed = fabric_engine::model_store::physical::build_archive(
        &design,
        scratch.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("crossed feeder must fail fabric-only reachability")
    .downcast::<fabric_engine::model_store::physical::FailedChecks>()
    .unwrap();
    let names = &fabric_engine::build::design_rows::ROW_IDS;
    let expected = failed
        .checks
        .report
        .checks()
        .iter()
        .filter(|row| names.contains(&row.check_name()))
        .map(|row| serde_json::to_value(row).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        expected.len(),
        6,
        "the rackless fixture has no rack coverage row"
    );
    let fabric_failure = expected
        .iter()
        .find(|row| row["check_name"] == "graph.fabric_only_reachability")
        .unwrap();
    assert_eq!(fabric_failure["passed"], false);
    assert!(fabric_failure["details"]["sample_unreachable"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty()));

    let validate = || {
        let result = run(
            &binary,
            cwd.path(),
            &["validate", "design.v", "--format", "json"],
        );
        assert!(!result.status.success(), "{}", text(&result));
        let report: serde_json::Value = serde_json::from_slice(&result.stdout)
            .unwrap_or_else(|error| panic!("{error}\n{}", text(&result)));
        assert_eq!(report["passed"], false, "{report:#}");
        let actual = report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| {
                row["check_name"]
                    .as_str()
                    .is_some_and(|name| names.contains(&name))
            })
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    };
    validate();

    validate();
    let built = run(
        &binary,
        cwd.path(),
        &["build", "design.v", "-o", "crossed.graph"],
    );
    assert!(!built.status.success(), "{}", text(&built));
    assert!(!cwd.path().join("crossed.graph").exists());
    assert!(
        text(&built).contains("at least 10 compute NIC pair(s) are unreachable"),
        "{}",
        text(&built)
    );
}

#[test]
fn shared_model_identity_ignores_install_and_design_depth_but_tracks_inputs() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let bin = installed_binary(dir);
    let deeper = dir.join("nested/project");
    std::fs::create_dir_all(&deeper).unwrap();
    let build = |cwd: &Path, name: &str| {
        let out = run(
            &bin,
            cwd,
            &["build", "mine/design.v", "--require-checked", "-o", name],
        );
        assert!(out.status.success(), "{}", text(&out));
        let out = run(&bin, cwd, &["target", "describe", name, "--json"]);
        assert!(out.status.success(), "{}", text(&out));
        let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        data["source"]["sha256"].as_str().unwrap().to_owned()
    };
    for cwd in [dir, deeper.as_path()] {
        assert!(run(&bin, cwd, &["init", "mine"]).status.success());
    }
    let first = build(dir, "original.graph");
    assert_eq!(first, build(&deeper, "nested.graph"));
    let design = deeper.join("mine/design.v");
    let body = std::fs::read_to_string(&design).unwrap();
    let changed = body.replace("LENGTH_MM(2000)", "LENGTH_MM(2100)");
    assert_ne!(body, changed);
    std::fs::write(design, changed).unwrap();
    assert_ne!(first, build(&deeper, "changed.graph"));
}

#[test]
fn validation_names_its_checks_and_failure_reports_are_machine_readable() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let bin = installed_binary(dir);
    let graph = built_starter(&bin, dir);
    let checks = run(
        &bin,
        dir,
        &[
            "target",
            "query",
            graph,
            "--operation",
            "validate",
            "--arguments",
            r#"{"policy":"require_checked"}"#,
        ],
    );
    assert!(checks.status.success(), "{}", text(&checks));
    assert!(
        text(&checks).contains("graph.full_mesh_reachability"),
        "{}",
        text(&checks)
    );
    assert!(!text(&checks).contains("  null  "));
    let model = run(&bin, dir, &["target", "describe", graph, "--json"]);
    let model: serde_json::Value = serde_json::from_slice(&model.stdout).unwrap();
    let path = "hosts[0]/server";
    let result = run(
        &bin,
        dir,
        &[
            "simulate",
            graph,
            "--json",
            "--fail-scope",
            path,
            "--fail-scope",
            path,
            "--fail-cable",
            "hosts[0]/cable_a",
            "--fail-vertex",
            "leaf_a",
        ],
    );
    assert!(result.status.success(), "{}", text(&result));
    let data: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(data["format"], "computwin.simulation.v1");
    assert_eq!(data["model_id"], model["source"]["sha256"]);
    let cases = data["scenarios"].as_array().unwrap();
    assert_eq!(cases.len(), 3);
    assert_eq!(cases[0]["action"], "cable");
    assert_eq!(cases[0]["paths"][0], "hosts[0]/cable_a");
    assert_eq!(cases[1]["action"], "scope");
    assert_eq!(cases[1]["paths"], serde_json::json!([path]));
    assert_eq!(cases[1]["failed_parts"][0]["path"], path);
    assert!(cases[1]["failed_parts"][0]["kind"].is_string());
    assert_eq!(cases[1]["survivors"]["complete"], true);
    assert!(cases[1]["survivors"]["cut_off"].get(path).is_none());
    assert_eq!(cases[2]["action"], "vertex");
    assert_eq!(cases[2]["paths"][0], "leaf_a");
    let invalid = run(
        &bin,
        dir,
        &[
            "simulate",
            graph,
            "--json",
            "--fail-scope",
            path,
            "--fail-vertex",
            "missing-device",
        ],
    );
    assert!(!invalid.status.success());
    assert!(
        invalid.stdout.is_empty(),
        "a failed request returned a partial plan"
    );
}
