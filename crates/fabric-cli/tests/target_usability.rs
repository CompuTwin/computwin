//! RT-ARCH-808: a coding agent uses the built model from the CLI alone. Every test builds
//! `examples/designs/minimal-leaf-spine` and reads only what the commands print.
use crate::common;
use serde_json::Value;
use std::{path::Path, process::Command};

fn computwin(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        // These tests pin the default log filter; the gate exports RUST_LOG.
        .env_remove("RUST_LOG")
        .output()
        .unwrap()
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn built(dir: &Path) -> String {
    common::build(dir, "minimal-leaf-spine")
        .to_str()
        .unwrap()
        .to_owned()
}

/// Box 1: the path `target describe` prints for a device is the path `target inspect`, `target
/// query` and `trace` take, unchanged.
#[test]
fn a_printed_device_path_is_accepted_by_every_command() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let described = stdout(&computwin(&["target", "describe", &graph]));
    let printed = described
        .lines()
        .find_map(|line| {
            line.split_once("device, for example hosts[")
                .map(|(_, rest)| rest)
        })
        .unwrap_or_else(|| panic!("no example device in:\n{described}"));
    let path = format!("hosts[{}", printed.trim());
    assert_eq!(path, "hosts[0]/server", "{described}");

    let entity = format!(r#"{{"kind":"device","path":"{path}"}}"#);
    let inspected = computwin(&["target", "inspect", &graph, "--entity", &entity, "--json"]);
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    let arguments = format!(r#"{{"entity":{entity},"direction":"both"}}"#);
    let connections = computwin(&[
        "target",
        "query",
        &graph,
        "--operation",
        "connections",
        "--arguments",
        &arguments,
        "--json",
    ]);
    assert!(
        connections.status.success(),
        "{}",
        String::from_utf8_lossy(&connections.stderr)
    );
    let traced = computwin(&[
        "trace",
        &graph,
        "--from",
        &format!("{path}/nic0"),
        "--to",
        "hosts[7]/server/nic0",
    ]);
    assert!(
        traced.status.success(),
        "{}",
        String::from_utf8_lossy(&traced.stderr)
    );

    // Every device label of a full listing is the path the entity carries.
    let listed = computwin(&[
        "target",
        "query",
        &graph,
        "--operation",
        "list",
        "--arguments",
        r#"{"kinds":["device"],"page_size":100}"#,
        "--json",
    ]);
    let reply: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let items = reply["items"].as_array().unwrap();
    assert_eq!(items.len(), 11, "{reply}");
    for item in items {
        assert_eq!(item["label"], item["entity"]["path"], "{item}");
    }
}

/// Box 2 and finding 12: the ports of a part are listed with the source port each comes from,
/// the server's `nic0` from the Verilog port `uplink`.
#[test]
fn ports_of_a_device_name_the_source_port() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let listed = computwin(&["ports", &graph, "hosts[0]/server"]);
    assert!(listed.status.success(), "{listed:?}");
    let text = stdout(&listed);
    assert!(text.contains("Ports of hosts[0]/server: 1\n"), "{text}");
    assert!(
        text.contains("  hosts[0]/server/nic0  from port uplink  modes eth100\n"),
        "{text}"
    );
    // A switch's ports are one interface; each says which bit it is.
    let leaf = stdout(&computwin(&["ports", &graph, "leaf_a", "--limit", "2"]));
    assert!(leaf.contains("Ports of leaf_a: 16\n"), "{leaf}");
    assert!(leaf.contains("  leaf_a/p0  from port p[0]"), "{leaf}");
    assert!(leaf.contains("... and 14 more"), "{leaf}");
    // Every listed path is accepted by trace.
    let traced = computwin(&[
        "trace",
        &graph,
        "--from",
        "hosts[0]/server/nic0",
        "--to",
        "leaf_a/p0",
    ]);
    assert!(traced.status.success(), "{traced:?}");
}

/// A port that is not found lists the part's ports, bounded, with their sources, and names the
/// command that lists them all.
#[test]
fn a_port_not_found_lists_the_ports_of_its_part() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let args = [
        "trace",
        graph.as_str(),
        "--from",
        "hosts[0]/server/uplink",
        "--to",
        "hosts[7]/server/nic0",
    ];
    let output = computwin(&args);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    let first = stderr.lines().next().unwrap();
    assert_eq!(
        first,
        "Error: trace endpoint not found: 'hosts[0]/server/uplink' is not a port of \
         'hosts[0]/server'; its ports are:"
            .to_owned()
    );
    assert!(
        stderr.contains("  hosts[0]/server/nic0  from port uplink"),
        "{stderr}"
    );
    assert!(
        stderr.contains("computwin ports ") && stderr.contains(" hosts[0]/server"),
        "{stderr}"
    );
    // A switch has more ports than the error lists.
    let switch = computwin(&[
        "trace",
        &graph,
        "--from",
        "leaf_a/nope",
        "--to",
        "hosts[7]/server/nic0",
    ]);
    let stderr = String::from_utf8_lossy(&switch.stderr);
    assert_eq!(
        stderr
            .lines()
            .filter(|l| l.starts_with("  leaf_a/p"))
            .count(),
        8,
        "{stderr}"
    );
    assert!(stderr.contains("... and 8 more"), "{stderr}");

    let companion = Path::new(&graph).join("meta.json");
    assert!(
        !companion.exists(),
        "a new build contains only the normalized model"
    );
    std::fs::write(&companion, "invalid companion").unwrap();
    let corrupt = computwin(&args);
    assert!(!corrupt.status.success());
    assert!(String::from_utf8_lossy(&corrupt.stderr)
        .contains("a graph is beside a model whose seal records none"));
    std::fs::remove_file(companion).unwrap();
    let from_seal = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .env("COMPUTWIN_YOSYS", dir.path().join("disabled-yosys"))
        .output()
        .unwrap();
    assert!(!from_seal.status.success());
    assert_eq!(from_seal.stderr, output.stderr);
}

/// Finding 12: the same command lists the ports of a board, a package and a die, with the
/// export or the port each comes from.
#[test]
fn ports_of_a_board_package_and_die_come_from_exports_and_ports() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("reference.graph");
    let design = common::workspace_root().join("examples/designs/site-to-die/design.json");
    let built = computwin(&[
        "build",
        design.to_str().unwrap(),
        "-o",
        graph.to_str().unwrap(),
    ]);
    assert!(built.status.success(), "{built:?}");
    let graph = graph.to_str().unwrap();
    let board = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board";
    let text = stdout(&computwin(&["ports", graph, board]));
    assert!(
        text.contains(&format!("  {board}/p12v  from port p12v, export buck/vin")),
        "{text}"
    );
    let text = stdout(&computwin(&["ports", graph, &format!("{board}/pkg")]));
    assert!(
        text.contains(&format!("  {board}/pkg/B2  from port tx, export die/tx")),
        "{text}"
    );
    let text = stdout(&computwin(&["ports", graph, &format!("{board}/pkg/die")]));
    assert!(
        text.contains(&format!("  {board}/pkg/die/tx  from port tx")),
        "{text}"
    );
}

/// Box 3: every `target query` operation runs from its `--help` text alone. The test takes each
/// example from the help, replaces `MODEL` by the graph, runs it as printed and requires success;
/// the help names every operation, and every argument of each operation's request schema.
#[test]
fn every_query_operation_runs_from_its_help() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let help = stdout(&computwin(&["target", "query", "--help"]));
    let examples: Vec<&str> = help
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("computwin target query MODEL"))
        .collect();
    let mut operations = Vec::new();
    for example in examples {
        let command = example
            .strip_prefix("computwin target query MODEL --operation ")
            .unwrap();
        let (operation, arguments) = command.split_once(" --arguments '").unwrap();
        let arguments = arguments.strip_suffix('\'').unwrap();
        let command = [
            "target",
            "query",
            &graph,
            "--operation",
            operation,
            "--arguments",
            arguments,
        ];
        let output = computwin(&command);
        assert!(
            output.status.success(),
            "{operation}: {example}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let compact = stdout(&output);
        assert!(!compact.trim().is_empty(), "{example}");
        let reply = computwin(&[command.as_slice(), &["--json"]].concat());
        assert!(reply.status.success(), "{operation}: {reply:?}");
        let reply: Value = serde_json::from_slice(&reply.stdout).unwrap();
        assert_eq!(reply["status"], "ok", "{operation}: {reply}");
        if operation == "validate" {
            assert_eq!(reply["authority"]["policy"], "diagnostic_review");
            let verdict = reply["verdict"].as_str().unwrap();
            assert!(
                compact.contains(&format!("Validation {verdict}")),
                "{compact}"
            );
            assert!(reply["next_cursor"].is_null(), "{reply}");
        }
        operations.push(operation);
    }
    operations.sort_unstable();
    assert_eq!(
        operations,
        ["connections", "dependencies", "inspect", "list", "validate"],
        "{help}"
    );
    // Every argument of every request schema, and the allowed direction values, are in the help.
    for argument in [
        "kinds",
        "owner_path",
        "hierarchy_scope",
        "page_size",
        "entity",
        "direction",
        "incoming",
        "outgoing",
        "both",
        "policy",
        "diagnostic_review",
        "require_checked",
    ] {
        assert!(help.contains(argument), "help lacks {argument}:\n{help}");
    }
}

/// A request that lacks several required arguments names all of them at once.
#[test]
fn a_request_missing_several_required_arguments_names_them_all() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let output = computwin(&[
        "target",
        "query",
        &graph,
        "--operation",
        "connections",
        "--arguments",
        "{}",
        "--json",
    ]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    let error: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    assert_eq!(error["error"]["code"], "INVALID_ARGUMENT", "{error}");
    let message = error["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("\"direction\", \"entity\" are required properties"),
        "{message}"
    );
}

/// Box 4: the default `describe`, `brief` and `guide` of `minimal-leaf-spine` each fit one screen
/// and print no null fact, no evidence reference and nothing on stderr; the full detail is the
/// `--json` document, with the null facts and the specifications. The repeating notice and the
/// `target model_bytes=` line need `-v`.
#[test]
fn the_default_describe_brief_and_guide_fit_one_screen() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    for command in ["describe", "brief", "guide"] {
        let output = computwin(&["target", command, &graph]);
        assert!(output.status.success(), "{command}: {output:?}");
        let text = stdout(&output);
        let lines = text.lines().count();
        assert!(lines <= 24, "{command} prints {lines} lines:\n{text}");
        assert!(!text.contains("null"), "{command}:\n{text}");
        assert!(!text.contains("source_refs"), "{command}:\n{text}");
        assert!(!text.contains("evidence"), "{command}:\n{text}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "",
            "{command} prints on stderr"
        );
        // The model's groups are all there.
        assert!(text.contains("8 device"), "{command}:\n{text}");
        assert!(text.contains("hosts[0]/server"), "{command}:\n{text}");
        assert!(text.contains("Runtime: unknown"), "{command}:\n{text}");
    }
    for command in ["describe", "brief", "guide"] {
        let full: Value =
            serde_json::from_slice(&computwin(&["target", command, &graph, "--json"]).stdout)
                .unwrap();
        let group = &full["hardware_groups"][0];
        assert!(
            group["specification"]["definition"].is_object(),
            "{command}"
        );
        assert!(
            group["facts"].get("capacity_bytes").is_some(),
            "{command}: nulls stay in --json"
        );
    }
    let verbose = computwin(&["-v", "target", "guide", &graph]);
    let stderr = String::from_utf8_lossy(&verbose.stderr);
    assert!(stderr.contains("target model_bytes="), "{stderr}");
    assert!(
        stderr.contains("materialized evidence is not published"),
        "{stderr}"
    );
}

fn reference_graph(dir: &Path) -> String {
    let graph = dir.join("reference.graph");
    let design = common::workspace_root().join("examples/designs/site-to-die/design.json");
    let built = computwin(&[
        "build",
        design.to_str().unwrap(),
        "-o",
        graph.to_str().unwrap(),
    ]);
    assert!(built.status.success(), "{built:?}");
    graph.to_str().unwrap().to_owned()
}

/// Findings 9 and 13: `trace` prints one line per cable or conductor, with paths relative to the
/// common prefix; the attachment and internal hops are behind `--verbose`; the total still covers
/// every conductor of known length.
#[test]
fn trace_prints_one_line_per_conductor_or_cable_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let graph = reference_graph(dir.path());
    let near = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx";
    let far = "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx";
    let default = stdout(&computwin(&["trace", &graph, "--from", near, "--to", far]));
    let lines: Vec<&str> = default
        .lines()
        .skip_while(|line| !line.starts_with("Segments"))
        .skip(1)
        .collect();
    assert_eq!(
        lines[0], "  Paths are relative to SITE/hall/row/",
        "{default}"
    );
    let hops = &lines[1..];
    // Three cables and four board traces: seven conductors, no attachment or internal hop.
    assert_eq!(hops.len(), 7, "{default}");
    assert_eq!(
        hops.iter().filter(|l| l.contains(" cable=")).count(),
        3,
        "{default}"
    );
    assert_eq!(
        hops.iter().filter(|l| l.contains(" conductor=")).count(),
        4,
        "{default}"
    );
    assert!(!default.contains("relation="), "{default}");
    for hop in hops {
        let endpoints = hop.trim().split_once(". ").unwrap().1;
        assert!(!endpoints.starts_with("SITE/"), "{hop}");
    }
    // The total covers all seven conductors, hidden hops or not.
    assert!(
        default.contains("Conductor length: 9.1 m (7 conductors, 0 of unknown length)"),
        "{default}"
    );
    assert!(
        default.contains("Logical hops: 31 (3 cable segments, 28 internal hops)"),
        "{default}"
    );

    let verbose = stdout(&computwin(&[
        "-v", "trace", &graph, "--from", near, "--to", far,
    ]));
    assert!(verbose.contains("relation=internal-link"), "{verbose}");
    assert!(
        verbose.lines().count() > default.lines().count() + 10,
        "{verbose}"
    );
    assert!(
        verbose.contains("Conductor length: 9.1 m (7 conductors, 0 of unknown length)"),
        "{verbose}"
    );
}

/// Finding 5: `simulate` leads with the required pairs and the devices lost; the graph counts
/// are behind `--verbose`.
#[test]
fn simulate_leads_with_devices_and_required_pairs_lost() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let text = stdout(&computwin(&["simulate", &graph, "--fail-vertex", "leaf_a"]));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "Failing vertex leaf_a:", "{text}");
    assert!(
        lines[1].starts_with("  Result: 4 device(s) cut off, 0 device(s) lost some redundancy"),
        "{text}"
    );
    assert!(
        text.contains("  Lost required in-domain pairs (routing: any): 22\n"),
        "{text}"
    );
    assert!(
        text.contains("  Devices that lost every member they depended on: 4 device(s)\n"),
        "{text}"
    );
    for server in 0..4 {
        assert!(
            text.contains(&format!("    hosts[{server}]/server: nic0\n")),
            "{text}"
        );
    }
    for internal in ["GraphIR", "graph-vertex", "components"] {
        assert!(!text.contains(internal), "{internal} in:\n{text}");
    }
    let verbose = stdout(&computwin(&[
        "-v",
        "simulate",
        &graph,
        "--fail-vertex",
        "leaf_a",
    ]));
    assert!(verbose.contains("Lost graph-vertex pairs:"), "{verbose}");
    assert!(verbose.contains("Failed GraphIR vertices:"), "{verbose}");
    let cable = stdout(&computwin(&[
        "simulate",
        &graph,
        "--fail-cable",
        "hosts[0]/first_leaf/cable",
    ]));
    assert!(
        cable.starts_with("Failing cable(s) hosts[0]/first_leaf/cable:\n"),
        "{cable}"
    );
    assert!(cable.contains("    hosts[0]/server: nic0\n"), "{cable}");
}

/// The site-to-die reference, built into `dir`.
fn built_reference(dir: &Path) -> String {
    let graph = dir.join("reference.graph");
    let design = common::workspace_root().join("examples/designs/site-to-die/design.json");
    let built = computwin(&[
        "build",
        design.to_str().unwrap(),
        "-o",
        graph.to_str().unwrap(),
    ]);
    assert!(built.status.success(), "{built:?}");
    graph.to_str().unwrap().to_owned()
}

/// Finding 19: every internal component `describe` names is named by the path `ports` takes,
/// and `describe` and `target inspect` agree on it.
#[test]
fn describe_prints_internal_components_by_full_path() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built_reference(dir.path());
    let described = stdout(&computwin(&["target", "describe", &graph]));
    let examples: Vec<&str> = described
        .lines()
        .filter_map(|line| line.split_once("internal_component, for example "))
        .map(|(_, path)| path.trim())
        .collect();
    assert!(examples.len() > 10, "{described}");
    let mut with_ports = 0;
    for path in &examples {
        assert!(
            path.starts_with("SITE/"),
            "short path {path} in:\n{described}"
        );
        let listed = computwin(&["ports", &graph, path]);
        assert!(
            listed.status.success(),
            "ports does not accept {path}: {}",
            String::from_utf8_lossy(&listed.stderr)
        );
        with_ports += 1;
    }
    assert_eq!(with_ports, examples.len());
    // The label of a component in the full listing is the path ports takes.
    let listed = computwin(&[
        "target",
        "query",
        &graph,
        "--operation",
        "list",
        "--arguments",
        r#"{"kinds":["internal_component"],"page_size":100}"#,
        "--json",
    ]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let reply: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let items = reply["items"].as_array().unwrap();
    assert!(!items.is_empty(), "{reply}");
    for item in items {
        let entity = &item["entity"];
        assert_eq!(
            item["label"],
            format!(
                "{}/{}",
                entity["owner_path"].as_str().unwrap(),
                entity["component_id"].as_str().unwrap()
            ),
            "{item}"
        );
    }
}

/// Finding 20: a part that is not found lists a bounded set of parts whose path ends with or
/// contains what was typed, in `ports`, `trace` and `target inspect` alike.
#[test]
fn an_unknown_part_lists_the_parts_that_look_like_it() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let listed_hosts = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| line.starts_with("  hosts["))
            .map(|line| line.trim().to_owned())
            .collect()
    };

    let ports = computwin(&["ports", &graph, "server"]);
    assert!(!ports.status.success());
    let stderr = String::from_utf8_lossy(&ports.stderr);
    assert!(
        stderr.contains("parts whose path ends with or contains 'server':\n  hosts[0]/server\n"),
        "{stderr}"
    );
    assert_eq!(listed_hosts(&stderr).len(), 8, "{stderr}");
    // The candidates are accepted unchanged.
    let candidate = listed_hosts(&stderr)[3].clone();
    assert!(computwin(&["ports", &graph, &candidate]).status.success());

    let traced = computwin(&[
        "trace",
        &graph,
        "--from",
        "server/nic0",
        "--to",
        &format!("{candidate}/nic0"),
    ]);
    let stderr = String::from_utf8_lossy(&traced.stderr);
    assert!(
        stderr.contains("has no part 'server'\nparts whose path ends with or contains 'server':\n  hosts[0]/server\n"),
        "{stderr}"
    );

    let entity = r#"{"kind":"device","path":"server"}"#;
    let inspected = computwin(&["target", "inspect", &graph, "--entity", entity]);
    let stderr = String::from_utf8_lossy(&inspected.stderr);
    assert!(stderr.starts_with("Error [ENTITY_NOT_FOUND]:"), "{stderr}");
    assert!(
        stderr.contains("parts whose path ends with or contains 'server':\n  hosts[0]/server\n"),
        "{stderr}"
    );

    // The list is bounded: 8 devices, their cables and more match `hosts[`.
    let many =
        String::from_utf8_lossy(&computwin(&["ports", &graph, "hosts["]).stderr).into_owned();
    assert_eq!(listed_hosts(&many).len(), 8, "{many}");
    assert!(many.contains("  ... and "), "{many}");

    // Nothing resembles it: no list is invented.
    let none = String::from_utf8_lossy(&computwin(&["ports", &graph, "zzz"]).stderr).into_owned();
    assert!(!none.contains("parts whose path"), "{none}");
}

/// Finding 2: a port wired to several cables is named, with every cable on it.
#[test]
fn a_port_wired_to_several_cables_is_named_with_every_cable() {
    let dir = tempfile::tempdir().unwrap();
    let design = common::edited_project(dir.path(), "minimal-leaf-spine", |text| {
        // The four servers of the first leaf all cable to its port 0.
        text.replace(".b(leaf0[i])", ".b(leaf0[0])")
    });
    let built = computwin(&[
        "build",
        design.to_str().unwrap(),
        "-o",
        dir.path().join("out.graph").to_str().unwrap(),
    ]);
    assert!(!built.status.success());
    let stderr = String::from_utf8_lossy(&built.stderr);
    assert!(
        stderr.contains("requires exactly one physical endpoint, got "),
        "{stderr}"
    );
    assert!(stderr.contains("leaf_a/p0"), "the shared port: {stderr}");
    for host in 0..4 {
        assert!(
            stderr.contains(&format!("hosts[{host}]/first_leaf/cable")),
            "cable of host {host}: {stderr}"
        );
    }
}

/// Finding 1: a design in any directory names the bundled libraries and specifications with the
/// `bundled:` prefix, with no `../../..` path to the repository or the installed package.
#[test]
fn a_design_outside_the_repository_names_the_bundled_libraries_and_specifications() {
    let dir = tempfile::tempdir().unwrap();
    let original = common::workspace_root().join("examples/designs/minimal-leaf-spine");
    for name in ["design.v", "constraints.tcl"] {
        std::fs::copy(original.join(name), dir.path().join(name)).unwrap();
    }
    let manifest = |entries: &str| {
        format!(
            r#"{{"format":"computwin.design.v1","top":"design","sources":["design.v"],
"library_dirs":{entries},"specifications":["bundled:specifications/illustrative.json"],
"constraints":["constraints.tcl"],"parameters":{{}},"parameter_domains":{{}},"objectives":[]}}"#
        )
    };
    std::fs::write(
        dir.path().join("design.json"),
        manifest(r#"["bundled:libraries/devices","bundled:libraries/topologies"]"#),
    )
    .unwrap();
    let graph = dir.path().join("out.graph");
    let built = computwin(&[
        "build",
        dir.path().join("design.v").to_str().unwrap(),
        "-o",
        graph.to_str().unwrap(),
    ]);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let validated = computwin(&["validate", dir.path().join("design.v").to_str().unwrap()]);
    assert!(validated.status.success(), "{validated:?}");
    assert!(stdout(&computwin(&[
        "ports",
        graph.to_str().unwrap(),
        "hosts[0]/server"
    ]))
    .contains("hosts[0]/server/nic0"));

    // The prefix names a place below the bundled tree, never above it or an absolute path.
    for (entries, reason) in [
        (r#"["bundled:../examples"]"#, "has no '..'"),
        (r#"["bundled:"]"#, "has no '..'"),
        (r#"["bundled:libraries/absent"]"#, "missing declared input"),
    ] {
        std::fs::write(dir.path().join("design.json"), manifest(entries)).unwrap();
        let rejected = computwin(&[
            "build",
            dir.path().join("design.v").to_str().unwrap(),
            "-o",
            dir.path().join("again.graph").to_str().unwrap(),
        ]);
        let stderr = String::from_utf8_lossy(&rejected.stderr);
        assert!(
            !rejected.status.success() && stderr.contains(reason),
            "{entries}: {stderr}"
        );
    }
}

/// The installed package keeps the bundled tree at `share/computwin` beside `bin`; the prefix
/// resolves there first.
#[test]
fn the_bundled_prefix_resolves_to_the_share_directory_beside_the_binary() {
    let dir = tempfile::tempdir().unwrap();
    let install = dir.path().join("install");
    std::fs::create_dir_all(install.join("bin")).unwrap();
    for part in ["libraries", "specifications"] {
        std::fs::create_dir_all(install.join("share/computwin").join(part)).unwrap();
    }
    let binary = install.join("bin/computwin-core");
    let source = env!("CARGO_BIN_EXE_computwin");
    std::fs::hard_link(source, &binary)
        .or_else(|_| std::fs::copy(source, &binary).map(|_| ()))
        .unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("design.v"), "module design; endmodule\n").unwrap();
    std::fs::write(
        project.join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],
"specifications":["bundled:specifications/illustrative.json"]}"#,
    )
    .unwrap();
    let output = Command::new(&binary)
        .args(["validate", project.join("design.v").to_str().unwrap()])
        .env_remove("RUST_LOG")
        .output()
        .unwrap();
    // The empty installed tree answered, not the checkout the binary was built from.
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("missing declared input bundled:specifications/illustrative.json"),
        "{output:?}"
    );
}

const CONTEXT: &str = r#"{"format":"computwin.caller-context.v1","isa":"rv32i","toolchain":"clang 17","memory_interface":"memory-mapped, 32-bit","communication":"message passing"}"#;

/// Box 5: `target guide --context` returns the caller's document under its own heading, marked
/// caller-supplied and unverified with its digest, and changes no model fact.
#[test]
fn a_guide_returns_the_caller_context_apart_from_the_model_facts() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let context = dir.path().join("context.json");
    std::fs::write(&context, CONTEXT).unwrap();
    let context = context.to_str().unwrap();

    let text = stdout(&computwin(&[
        "target",
        "guide",
        &graph,
        "--context",
        context,
    ]));
    assert!(
        text.contains("Caller context (supplied by the caller, unverified; sha256:"),
        "{text}"
    );
    assert!(text.contains("  isa: rv32i\n"), "{text}");
    assert!(
        text.contains("  communication: message passing\n"),
        "{text}"
    );
    // The model still says its runtime is unknown.
    assert!(text.contains("Runtime: unknown ("), "{text}");

    let without: Value =
        serde_json::from_slice(&computwin(&["target", "guide", &graph, "--json"]).stdout).unwrap();
    let mut with: Value = serde_json::from_slice(
        &computwin(&["target", "guide", &graph, "--context", context, "--json"]).stdout,
    )
    .unwrap();
    let report = with
        .as_object_mut()
        .unwrap()
        .remove("caller_context")
        .unwrap();
    assert_eq!(report["supplied_by"], "caller");
    assert_eq!(report["verified"], false);
    assert_eq!(report["format"], "computwin.caller-context.v1");
    assert_eq!(
        report["document"],
        serde_json::from_str::<Value>(CONTEXT).unwrap()
    );
    assert_eq!(report["contradictions"], serde_json::json!([]));
    // The digest is that of the document with sorted keys and no whitespace.
    use sha2::{Digest, Sha256};
    let canonical = serde_json::to_vec(&report["document"]).unwrap();
    assert_eq!(
        report["sha256"],
        format!("sha256:{:x}", Sha256::digest(&canonical))
    );
    // Never merged: every other field of the guide is exactly what it was without it.
    let strip = |mut value: Value| {
        value["snapshot"]
            .as_object_mut()
            .unwrap()
            .remove("session_id");
        value["snapshot"]
            .as_object_mut()
            .unwrap()
            .remove("snapshot_id");
        value
    };
    assert_eq!(strip(with), strip(without.clone()));
    assert!(without.get("caller_context").is_none());
}

/// Box 5: every `target query` operation carries the context in its answer and nothing else
/// of the answer changes.
#[test]
fn every_query_operation_returns_the_caller_context() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let context = dir.path().join("context.json");
    std::fs::write(&context, CONTEXT).unwrap();
    let device = r#"{"kind":"device","path":"hosts[0]/server"}"#;
    for (operation, arguments) in [
        ("list", r#"{"kinds":["device"],"page_size":100}"#.to_owned()),
        ("inspect", format!(r#"{{"entity":{device}}}"#)),
        (
            "connections",
            format!(r#"{{"entity":{device},"direction":"both"}}"#),
        ),
        ("dependencies", "{}".to_owned()),
    ] {
        let run = |extra: &[&str]| -> Value {
            let mut args = vec![
                "target",
                "query",
                &graph,
                "--operation",
                operation,
                "--arguments",
                &arguments,
                "--json",
            ];
            args.extend_from_slice(extra);
            let output = computwin(&args);
            assert!(output.status.success(), "{operation}: {output:?}");
            serde_json::from_slice(&output.stdout).unwrap()
        };
        // Each command opens its own session; its ids are not part of the answer's facts.
        let strip = |mut value: Value| {
            value["snapshot"]
                .as_object_mut()
                .unwrap()
                .remove("session_id");
            value["snapshot"]
                .as_object_mut()
                .unwrap()
                .remove("snapshot_id");
            value
        };
        let plain = strip(run(&[]));
        let mut with = strip(run(&["--context", context.to_str().unwrap()]));
        assert!(plain.get("caller_context").is_none(), "{operation}");
        let report = with
            .as_object_mut()
            .unwrap()
            .remove("caller_context")
            .unwrap();
        assert_eq!(report["supplied_by"], "caller", "{operation}");
        assert_eq!(report["verified"], false, "{operation}");
        assert!(report["sha256"].as_str().unwrap().starts_with("sha256:"));
        assert_eq!(with, plain, "{operation}: the context changed the answer");
    }
}

/// Box 5: the context format is explicit and strict.
#[test]
fn a_caller_context_with_an_unknown_field_or_format_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    for (name, text, reason) in [
        (
            "unknown.json",
            r#"{"format":"computwin.caller-context.v1","cores":4}"#,
            "unknown field `cores`",
        ),
        (
            "format.json",
            r#"{"format":"computwin.caller-context.v2"}"#,
            "invalid caller context",
        ),
        (
            "missing.json",
            r#"{"isa":"rv32i"}"#,
            "missing field `format`",
        ),
        (
            "empty.json",
            r#"{"format":"computwin.caller-context.v1","isa":""}"#,
            "invalid caller context",
        ),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        for command in [
            vec![
                "target",
                "guide",
                &graph,
                "--context",
                path.to_str().unwrap(),
            ],
            vec![
                "target",
                "query",
                &graph,
                "--operation",
                "dependencies",
                "--context",
                path.to_str().unwrap(),
            ],
        ] {
            let output = computwin(&command);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "{name}");
            assert!(
                stderr.starts_with("Error [INVALID_ARGUMENT]:") && stderr.contains(reason),
                "{name}: {stderr}"
            );
        }
    }
    // One place for it: the flag or the arguments, not both.
    let path = dir.path().join("ok.json");
    std::fs::write(&path, CONTEXT).unwrap();
    let both = computwin(&[
        "target",
        "query",
        &graph,
        "--operation",
        "dependencies",
        "--arguments",
        &format!(r#"{{"context":{CONTEXT}}}"#),
        "--context",
        path.to_str().unwrap(),
    ]);
    assert!(String::from_utf8_lossy(&both.stderr).contains("not both"));
    // As an argument it is read by the same strict decoder.
    let inline = computwin(&[
        "target",
        "query",
        &graph,
        "--operation",
        "dependencies",
        "--arguments",
        r#"{"context":{"format":"computwin.caller-context.v1","cores":4}}"#,
    ]);
    assert!(!inline.status.success());
}

/// Box 6: the first-use session of `docs/quickstart.md` runs as written. Each command of its
/// fenced `sh` block runs from the repository root with `computwin` on the path; only the
/// scratch directory differs.
#[test]
fn the_quickstart_first_use_session_runs_as_written() {
    let root = common::workspace_root();
    let quickstart = std::fs::read_to_string(root.join("docs/quickstart.md")).unwrap();
    let section = quickstart
        .split("## First use by a coding agent")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .expect("the quickstart has a first-use section");
    let script = section
        .split("```sh\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("the first-use section has a sh block");
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().to_str().unwrap();
    let script = script.replace("/tmp/computwin-", &format!("{scratch}/computwin-"));
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_computwin"), bin.join("computwin")).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // `set -e` stops at the first command that fails, as a reader's session would.
    let output = Command::new("sh")
        .args(["-ec", &script])
        .current_dir(&root)
        .env("PATH", path)
        .env_remove("RUST_LOG")
        .output()
        .unwrap();
    let text = stdout(&output);
    assert!(
        output.status.success(),
        "{}\n{text}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.contains("hosts[0]/server/nic0  from port uplink"),
        "{text}"
    );
    assert!(
        text.contains("Path trace: hosts[0]/server/nic0 -> hosts[7]/server/nic0"),
        "{text}"
    );
    assert!(
        text.contains("Caller context (supplied by the caller, unverified; sha256:"),
        "{text}"
    );
    assert!(text.contains("Runtime: unknown"), "{text}");
}

/// RT-ARCH-808 trial 4, finding 1: the power section of `docs/quickstart.md` runs as written, and
/// its simulate commands list what loses power and what keeps it through the other feed.
#[test]
fn the_quickstart_power_session_runs_as_written() {
    let root = common::workspace_root();
    let quickstart = std::fs::read_to_string(root.join("docs/quickstart.md")).unwrap();
    let section = quickstart
        .split("## Power as connections, and what loses power")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .expect("the quickstart has a power section");
    let script = section
        .split("```sh\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("the power section has a sh block");
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().to_str().unwrap();
    let script = script.replace("/tmp/computwin-", &format!("{scratch}/computwin-"));
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_computwin"), bin.join("computwin")).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new("sh")
        .args(["-ec", &script])
        .current_dir(&root)
        .env("PATH", path)
        .env_remove("RUST_LOG")
        .env_remove("COMPUTWIN_SHARE")
        .output()
        .unwrap();
    let text = stdout(&output);
    assert!(
        output.status.success(),
        "{}\n{text}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(text.contains("power in 207-253 V"), "{text}");
    assert!(text.contains("Failing vertex feed_a:"), "{text}");
    assert!(
        text.contains("No device is cut off: 12 device(s) lost redundancy and stay connected."),
        "{text}"
    );
    assert!(
        text.contains("racks[0]/rack/tor_a: lost ac0; still has ac1"),
        "{text}"
    );
    assert!(
        text.contains("racks[0]/rack/servers[0]/server: lost ac0; still has ac1"),
        "the servers and ToRs keep power through feed B: {text}"
    );
    assert!(
        text.contains("Failing vertex racks[0]/rack/pdu_a:"),
        "{text}"
    );
}

/// Sealed SQLite target queries are deterministic across repeated runs and never write
/// a sidecar `query-index/` directory beside the model.
#[test]
fn target_commands_are_deterministic_without_sidecar_index() {
    fn run(graph: &str, args: &[&str]) -> (String, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
        command
            .arg("target")
            .arg(args[0])
            .arg(graph)
            .args(&args[1..])
            .env_remove("RUST_LOG");
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "target {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        // Every session names itself in its handle and its cursors.
        fn strip(value: &mut Value) {
            match value {
                Value::Object(map) => {
                    map.remove("snapshot");
                    map.remove("next_cursor");
                    map.values_mut().for_each(strip);
                }
                Value::Array(items) => items.iter_mut().for_each(strip),
                _ => {}
            }
        }
        let mut printed: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("target {args:?} printed no JSON: {error}"));
        strip(&mut printed);
        (
            printed.to_string(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }
    let dir = tempfile::tempdir().unwrap();
    let rack = built(dir.path());
    let site = reference_graph(dir.path());
    let minimal = common::build(dir.path(), "minimal-leaf-spine");
    let minimal_sqlite = minimal.join("model.sqlite").to_str().unwrap().to_owned();

    for (name, graph, is_dir) in [
        ("rack", rack, true),
        ("site", site, true),
        ("minimal", minimal_sqlite, false),
    ] {
        let path = Path::new(&graph);
        let directory = if is_dir { path } else { path.parent().unwrap() };
        assert!(directory.join("model.sqlite").is_file());
        assert!(!directory.join("query-index").exists());
        // An example entity of the model itself, as `target describe` names it.
        let described: Value =
            serde_json::from_str(&run(&graph, &["describe", "--json"]).0).unwrap();
        assert!(!directory.join("query-index").exists());
        let example = &described["hardware_groups"][0]["example"]["entity"];
        let entity = example.to_string();
        let inspect = format!(r#"{{"entity":{entity}}}"#);
        let connections = format!(r#"{{"entity":{entity},"direction":"both"}}"#);
        // A one-shot reply is one page: select the example's own scope.
        let owner = example["path"]
            .as_str()
            .or_else(|| example["owner_path"].as_str())
            .unwrap_or_else(|| panic!("{name}: no owner in {example}"));
        let kind = example["kind"].as_str().unwrap();
        let listing = format!(r#"{{"kinds":["{kind}"],"owner_path":"{owner}"}}"#);
        let commands: Vec<Vec<&str>> = vec![
            vec!["describe", "--json"],
            vec!["brief", "--json"],
            vec![
                "query",
                "--operation",
                "list",
                "--arguments",
                &listing,
                "--json",
            ],
            vec![
                "query",
                "--operation",
                "inspect",
                "--arguments",
                &inspect,
                "--json",
            ],
            vec![
                "query",
                "--operation",
                "connections",
                "--arguments",
                &connections,
                "--json",
            ],
            vec![
                "query",
                "--operation",
                "dependencies",
                "--arguments",
                "{}",
                "--json",
            ],
        ];
        for command in commands {
            let (first, _) = run(&graph, &command);
            let (second, _) = run(&graph, &command);
            assert_eq!(first, second, "{name}: {command:?} differs across runs");
        }
        assert!(
            !directory.join("query-index").exists(),
            "{name}: SQLite serves sealed queries directly without writing a query index"
        );
    }
}

#[test]
fn trace_reads_the_site_board_path_from_the_seal_alone() {
    let dir = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let design = common::workspace_root().join("examples/designs/site-to-die/design.json");
    let original = design.parent().unwrap();
    let manifest: Value = serde_json::from_slice(&std::fs::read(&design).unwrap()).unwrap();
    let files = ["sources", "specifications", "constraints"]
        .iter()
        .flat_map(|key| manifest[key].as_array().unwrap())
        .chain(
            manifest["vendor_pin_tables"]
                .as_array()
                .unwrap()
                .iter()
                .map(|table| &table["path"]),
        );
    for file in files {
        let relative = file.as_str().unwrap();
        let target = source.path().join(relative);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(original.join(relative), target).unwrap();
    }
    // Exercise a real term-only seal whose producer has declared no GraphIR companion.
    let entry = source.path().join("design.json");
    std::fs::write(&entry, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let sealed = dir.path().join("sealed.graph");
    let built = computwin(&[
        "build",
        entry.to_str().unwrap(),
        "-o",
        sealed.to_str().unwrap(),
    ]);
    assert!(built.status.success(), "{built:?}");
    source.close().unwrap();
    let (seal, _) = common::verified_model(&sealed);
    assert!(seal.graph.is_none());
    assert!(!sealed.join("meta.json").exists());
    let reopen = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(args)
            .env_remove("RUST_LOG")
            .env("COMPUTWIN_YOSYS", dir.path().join("disabled-yosys"))
            .output()
            .unwrap()
    };
    let near = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx";
    let far = "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx";
    let trace = reopen(&[
        "trace",
        sealed.to_str().unwrap(),
        "--from",
        near,
        "--to",
        far,
    ]);
    assert!(
        trace.status.success(),
        "{}",
        String::from_utf8_lossy(&trace.stderr)
    );
    let report = stdout(&trace);
    assert!(
        report.contains("Logical hops: 31 (3 cable segments, 28 internal hops)"),
        "{report}"
    );
    assert!(
        report.contains("Conductor length: 9.1 m (7 conductors, 0 of unknown length)"),
        "{report}"
    );
    let sqlite = sealed.join("model.sqlite");
    let explicit = reopen(&[
        "trace",
        sqlite.to_str().unwrap(),
        "--from",
        near,
        "--to",
        far,
    ]);
    assert!(explicit.status.success(), "{:?}", explicit);
    assert_eq!(explicit.stdout, trace.stdout);

    // Neither analysis nor the named physical cut needs a companion graph.
    let exact_lines = |output: &std::process::Output| {
        assert!(output.status.success(), "{output:?}");
        stdout(output)
            .lines()
            .filter(|line| !line.starts_with("  Time: "))
            .collect::<Vec<_>>()
            .join("\n")
    };
    for (command, options, expected) in [
        (
            "analyze",
            vec!["--articulation-points"],
            "GraphIR articulation vertices: 295",
        ),
        (
            "simulate",
            vec![
                "--fail-cable",
                "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/rx_to_cap",
            ],
            "Lost required in-domain pairs (routing: any): 0",
        ),
    ] {
        let run = |input: &Path| {
            let mut args = vec![command, input.to_str().unwrap()];
            args.extend_from_slice(&options);
            exact_lines(&reopen(&args))
        };
        let directory = run(&sealed);
        if command == "analyze" {
            let (_graph, oracle) = common::graph_of_saved_model(&sealed);
            assert_eq!(
                directory,
                run(oracle.path()),
                "saved and independently compiled articulation reports differ"
            );
        }
        assert!(directory.contains(expected), "{directory}");
        assert_eq!(run(&sqlite), directory);
    }
}

#[test]
fn site_info_reads_effective_term_vertices_and_physical_strands() {
    let dir = tempfile::tempdir().unwrap();
    let path = reference_graph(dir.path());
    let graph = std::path::Path::new(&path);
    let term = computwin(&["info", &path]);
    let sqlite = graph.join("model.sqlite");
    let explicit = computwin(&["info", sqlite.to_str().unwrap()]);
    assert!(explicit.status.success(), "{:?}", explicit);
    assert_eq!(explicit.stdout, term.stdout);
    let (_graph, oracle) = common::graph_of_saved_model(graph);
    let oracle_path = oracle.path().to_str().unwrap();
    let flat = computwin(&["info", oracle_path]);
    assert!(
        flat.status.success(),
        "{}",
        String::from_utf8_lossy(&flat.stderr)
    );
    assert!(
        term.status.success(),
        "{}\n{}",
        stdout(&term),
        String::from_utf8_lossy(&term.stderr)
    );
    let expected = stdout(&flat);
    assert!(expected.contains("  endpoint_terminal: 29"), "{expected}");
    assert!(expected.contains("target query") && expected.contains("cable"));
    assert!(expected.contains(oracle_path), "{expected}");
    assert_eq!(
        stdout(&term).trim(),
        expected.replace(oracle_path, &path).trim()
    );
}
