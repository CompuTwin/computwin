//! RT-ARCH-808 fifth first-use trial (findings 1 to 7, 10 and 12): what a coding agent with only
//! the binary, `--help` and the tool's own output needs from `init` to `artifacts`. Every test
//! reads only what the commands print and runs in an empty working directory.
use serde_json::Value;
use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn run(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .current_dir(cwd)
        .env_remove("RUST_LOG")
        .env_remove("COMPUTWIN_SHARE")
        .output()
        .unwrap()
}

fn ok(cwd: &Path, args: &[&str]) -> String {
    let output = run(cwd, args);
    assert!(
        output.status.success(),
        "{args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `init --template dual-rack-power` into `cwd/cluster`, then `build` into `cwd/cluster.graph`.
fn template_graph(cwd: &Path) {
    ok(cwd, &["init", "cluster", "--template", "dual-rack-power"]);
    ok(cwd, &["build", "cluster/design.v", "-o", "cluster.graph"]);
}

fn session(cwd: &Path, args: &[&str], input: &str) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .args(args)
        .current_dir(cwd)
        .env_remove("RUST_LOG")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Run a printed command line (one that starts with a quoted executable) through the shell.
fn run_printed(cwd: &Path, line: &str) -> String {
    let output = Command::new("sh")
        .args(["-c", line.trim()])
        .current_dir(cwd)
        .env_remove("RUST_LOG")
        .env_remove("COMPUTWIN_SHARE")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{line}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Design finding 12: `design` and bare `artifacts` share the default workspace and output, the
/// hint says so, and `design` prints a summary line instead of the validation report.
#[test]
fn design_then_bare_artifacts_just_works_and_design_summarises_validation() {
    let cwd = tempfile::tempdir().unwrap();
    ok(
        cwd.path(),
        &["init", "cluster", "--template", "dual-rack-power"],
    );
    let design = ok(cwd.path(), &["design", "cluster/design.v"]);
    assert!(
        design.contains("Validation: PASS") && design.contains("warnings"),
        "{design}"
    );
    assert!(
        !design.contains("graph.no_bridges") && !design.contains("Result: PASS"),
        "design reprints the full report: {design}"
    );
    assert!(
        design.contains("artifacts\n") && !design.contains("--output"),
        "the hint is the bare command: {design}"
    );
    // The hint's command, as printed, with no flags.
    let hint = design
        .lines()
        .find(|line| line.trim_end().ends_with(" artifacts"))
        .unwrap_or_else(|| panic!("no artifacts command in:\n{design}"));
    let exported = run_printed(cwd.path(), hint);
    assert!(
        cwd.path()
            .join("fabric.workspace/artifacts/cable_schedule.csv")
            .is_file(),
        "{exported}"
    );
    assert!(
        exported.contains("fabric.workspace/artifacts"),
        "artifacts says where it wrote: {exported}"
    );
    assert!(!cwd.path().join("artifacts").exists());
    // The full report is behind --report and -v.
    for flag in ["--report", "-v"] {
        let full = ok(
            cwd.path(),
            &["design", "cluster/design.v", "-w", "w2", flag],
        );
        assert!(full.contains("graph.no_bridges"), "{flag}: {full}");
    }
    // A named workspace shows up in the hint.
    let named = ok(
        cwd.path(),
        &["design", "cluster/design.v", "-w", "named.ws"],
    );
    assert!(
        named.contains("artifacts --workspace 'named.ws'"),
        "{named}"
    );
}

#[test]
fn design_accepts_the_saved_file_and_prints_source_free_follow_up_commands() {
    use std::fs;

    let cwd = tempfile::tempdir().unwrap();
    template_graph(cwd.path());
    let detached = cwd.path().join("detached model");
    fs::create_dir_all(detached.join("trust")).unwrap();
    for file in ["model.sqlite", "trust/model.sqlite.json"] {
        fs::copy(
            cwd.path().join("cluster.graph").join(file),
            detached.join(file),
        )
        .unwrap();
    }
    fs::remove_dir_all(cwd.path().join("cluster")).unwrap();
    fs::remove_dir_all(cwd.path().join("cluster.graph")).unwrap();
    let saved = "detached model/model.sqlite";
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["design", saved, "--workspace", "saved workspace"])
        .current_dir(cwd.path())
        .env("COMPUTWIN_YOSYS", "/disabled/source-free-yosys")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("validate 'detached model/model.sqlite'"),
        "{text}"
    );
    let validate = text
        .lines()
        .find_map(|line| line.split_once("; `"))
        .and_then(|(_, hint)| hint.split_once("` or `design --report`"))
        .map(|(command, _)| command)
        .unwrap();
    let validation = Command::new("sh")
        .args(["-c", validate])
        .current_dir(cwd.path())
        .env("COMPUTWIN_YOSYS", "/disabled/source-free-yosys")
        .output()
        .unwrap();
    assert!(
        validation.status.success(),
        "{}",
        String::from_utf8_lossy(&validation.stderr)
    );
    let validated = String::from_utf8(validation.stdout).unwrap();
    assert!(validated.contains("Result: PASS"), "{validated}");
    let hint = text
        .lines()
        .find(|line| line.contains("artifacts --workspace"))
        .unwrap();
    run_printed(cwd.path(), hint);
    let verify = ok(
        cwd.path(),
        &[
            "verify-artifacts",
            "saved workspace/artifacts",
            "--workspace",
            "saved workspace",
        ],
    );
    assert!(verify.contains("Artifact set verified"), "{verify}");
    let schedule = fs::read_to_string(
        cwd.path()
            .join("saved workspace/artifacts/cable_schedule.csv"),
    )
    .unwrap();
    assert_eq!(schedule.lines().skip(1).count(), 52);
    assert_eq!(
        fs::read(detached.join("model.sqlite")).unwrap(),
        fs::read(cwd.path().join("saved workspace/desired/model.sqlite")).unwrap()
    );
}

/// Finding 1 and 4: the top-level help names the templates and says where cables are listed, the
/// `target` summary says what it lists, and `info` ends with a command that runs as printed.
#[test]
fn help_and_info_point_at_templates_and_the_cable_list() {
    let cwd = tempfile::tempdir().unwrap();
    let help = ok(cwd.path(), &["--help"]);
    assert!(
        help.contains("--template dual-rack-power") && help.contains("init --help"),
        "{help}"
    );
    assert!(
        help.contains("list the cables, devices and connections"),
        "{help}"
    );
    let target_line = help
        .lines()
        .find(|line| line.trim_start().starts_with("target "))
        .unwrap_or_else(|| panic!("{help}"));
    assert!(
        target_line.contains("cables") && target_line.contains("connections"),
        "{target_line}"
    );
    template_graph(cwd.path());
    let info = ok(cwd.path(), &["info", "cluster.graph"]);
    let command = info
        .lines()
        .find(|line| line.contains("target query") && line.contains("\"kinds\":[\"cable\"]"))
        .unwrap_or_else(|| panic!("no cable list command in:\n{info}"));
    let listed = run_printed(cwd.path(), command);
    assert!(listed.contains("cable  "), "{listed}");
    assert!(
        listed.contains("racks[0]/rack/servers[0]/nic0_cable"),
        "{listed}"
    );
}

/// Finding 2: a pre-written file of requests works with no snapshot or contract version, the
/// strict form still works and still rejects another session's snapshot, and the help leads with
/// the simplest form.
#[test]
fn a_session_file_needs_no_snapshot_or_contract_version() {
    let cwd = tempfile::tempdir().unwrap();
    template_graph(cwd.path());
    let help = ok(cwd.path(), &["target", "session", "--help"]);
    let (simple, strict) = (
        help.find("Simplest form").unwrap(),
        help.find("Strict form").unwrap(),
    );
    assert!(simple < strict, "{help}");
    let requests = concat!(
        "{\"protocol_version\":1,\"id\":1,\"operation\":\"list\",\"arguments\":{\"kinds\":[\"cable\"],\"page_size\":5}}\n",
        "{\"protocol_version\":1,\"id\":2,\"operation\":\"list\"}\n",
        "{\"protocol_version\":1,\"id\":3,\"operation\":\"connections\",\"arguments\":{\"entity\":{\"kind\":\"device\",\"path\":\"racks[0]/rack/servers[0]/server\"},\"direction\":\"both\"}}\n",
        "{\"protocol_version\":1,\"id\":4,\"operation\":\"list\",\"arguments\":{\"contract_version\":1,\"snapshot\":{\"fingerprint\":\"sha256:0\",\"session_id\":\"x\",\"snapshot_id\":\"y\"}}}\n",
    );
    let replies = session(cwd.path(), &["cluster.graph"], requests);
    assert_eq!(replies[1]["status"], "ok", "{replies:?}");
    assert_eq!(replies[1]["result"]["items"].as_array().unwrap().len(), 5);
    assert_eq!(replies[2]["status"], "ok", "{replies:?}");
    assert_eq!(replies[3]["status"], "ok", "{replies:?}");
    // A snapshot of another session is a strict-form error, not replaced.
    assert_eq!(replies[4]["status"], "error", "{replies:?}");
    // The strict form with the ready line's own values works.
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session", "cluster.graph"])
        .current_dir(cwd.path())
        .env_remove("RUST_LOG")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    std::io::BufRead::read_line(&mut output, &mut line).unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let strict = serde_json::json!({"protocol_version":1,"id":9,"operation":"list","arguments":{
        "contract_version":1,"snapshot":ready["target"]["snapshot"],"kinds":["rack"]}});
    writeln!(input, "{strict}").unwrap();
    line.clear();
    std::io::BufRead::read_line(&mut output, &mut line).unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(reply["status"], "ok", "{reply}");
    drop(input);
    child.wait().unwrap();
}

/// Finding 5: every path with a bracket in a help text sits inside quotes.
#[test]
fn bracketed_paths_in_help_examples_are_quoted() {
    let cwd = tempfile::tempdir().unwrap();
    let top = ok(cwd.path(), &["--help"]);
    let mut commands: Vec<String> = top
        .lines()
        .skip_while(|line| !line.starts_with("Commands:"))
        .skip(1)
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_whitespace().next().map(str::to_owned))
        .filter(|name| name != "help")
        .collect();
    commands.push(String::new());
    let mut unquoted = Vec::new();
    for command in commands {
        let args: Vec<&str> = if command.is_empty() {
            vec!["--help"]
        } else {
            vec![command.as_str(), "--help"]
        };
        let help = ok(cwd.path(), &args);
        for line in help.lines() {
            let bytes = line.as_bytes();
            for (index, _) in line.match_indices('[') {
                let digits = line[index + 1..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .count();
                if digits == 0 || bytes.get(index + 1 + digits) != Some(&b']') {
                    continue;
                }
                // Only a path (a word with a slash) is a shell argument; `ac[0]` is a terminal.
                let start = line[..index].rfind(' ').map_or(0, |at| at + 1);
                let end = line[index..].find(' ').map_or(line.len(), |at| index + at);
                if !line[start..end].contains('/') {
                    continue;
                }
                // Inside single quotes when an odd number of them comes before the bracket.
                if line[..index].matches('\'').count() % 2 == 0 {
                    unquoted.push(format!("{command}: {line}"));
                }
            }
        }
    }
    assert!(
        unquoted.is_empty(),
        "unquoted bracket paths:\n{}",
        unquoted.join("\n")
    );
}

/// Finding 6: a closed reader (`computwin ... | head`) is a quiet exit, not a panic.
#[test]
fn a_closed_pipe_ends_output_quietly() {
    let cwd = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["library", "list"])
        .current_dir(cwd.path())
        .env_remove("RUST_LOG")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Close the read end before the child has printed it all.
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked") && !stderr.contains("Broken pipe"),
        "{stderr}"
    );
    assert!(output.status.success(), "{:?} {stderr}", output.status);
}

/// Finding 7: the two pair counts are explained, and `--find-critical` names switches, not
/// internal `#crossbar` vertices.
#[test]
fn simulate_explains_its_pair_counts_and_names_switches_not_crossbars() {
    let cwd = tempfile::tempdir().unwrap();
    template_graph(cwd.path());
    let feed = ok(
        cwd.path(),
        &["simulate", "cluster.graph", "--fail-vertex", "feed_a"],
    );
    let counts = feed
        .lines()
        .find(|line| line.contains("Required pairs lost with the failed vertex"))
        .unwrap_or_else(|| panic!("{feed}"));
    assert!(
        counts.contains("terminal on the failed vertex") && counts.contains("do not overlap"),
        "{counts}"
    );
    let critical = ok(
        cwd.path(),
        &["simulate", "cluster.graph", "--find-critical", "leaf"],
    );
    assert!(!critical.contains("#crossbar"), "{critical}");
    assert!(
        critical.contains("racks[0]/rack/tor_a (switch crossbar: the whole switch)"),
        "{critical}"
    );
}

/// Finding 10: `connections` on a server prints one line per physical cable, the fabric link
/// folded in, and counts connections; `--json` keeps every row.
#[test]
fn connections_prints_one_line_per_physical_cable() {
    let cwd = tempfile::tempdir().unwrap();
    template_graph(cwd.path());
    let arguments = r#"{"entity":{"kind":"device","path":"racks[0]/rack/servers[0]/server"},"direction":"both"}"#;
    let text = ok(
        cwd.path(),
        &[
            "target",
            "query",
            "cluster.graph",
            "--operation",
            "connections",
            "--arguments",
            arguments,
        ],
    );
    let rows: Vec<&str> = text.lines().filter(|l| l.starts_with("  ")).collect();
    assert_eq!(rows.len(), 2, "{text}");
    assert!(rows.iter().all(|row| row.trim_start().starts_with("cable")));
    assert!(!text.contains("  link "), "{text}");
    assert!(text.contains(": 2 connection(s)"), "{text}");
    assert!(!text.contains("4 relation(s)"), "{text}");
    let json = ok(
        cwd.path(),
        &[
            "target",
            "query",
            "cluster.graph",
            "--operation",
            "connections",
            "--arguments",
            arguments,
            "--json",
        ],
    );
    let reply: Value = serde_json::from_str(&json).unwrap();
    let kinds: Vec<&str> = reply["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds.iter().filter(|k| **k == "fabric_link").count(), 2);
    assert_eq!(kinds.iter().filter(|k| **k == "physical_cable").count(), 2);
}

fn no_bridges_row(validated: &str) -> &str {
    validated
        .lines()
        .find(|line| line.contains("graph.no_bridges"))
        .unwrap_or_else(|| panic!("{validated}"))
}

/// Finding 3: the row tells a cord that powers off a single-fed device from one whose devices all
/// keep another feed, and says how to clear it. The shipped template is fully dual-fed, so it shows
/// no single point of failure; leaving one ToR's second power input out of its domain makes that
/// ToR single-fed as far as the model knows, and the cords that power it warn.
#[test]
fn no_bridges_tells_single_fed_loads_from_dual_fed_ones() {
    let cwd = tempfile::tempdir().unwrap();
    ok(
        cwd.path(),
        &["init", "cluster", "--template", "dual-rack-power"],
    );
    // Every server and ToR has a cord from each feed: no cord is a single point of failure of a
    // load, so the row is information and the template validates with no cord warning.
    let validated = ok(cwd.path(), &["validate", "cluster/design.v"]);
    let row = no_bridges_row(&validated);
    assert!(row.contains("INFO"), "{row}");
    assert!(
        row.contains("12 power cord(s) cut required pairs of power terminals")
            && row.contains("every device behind them keeps another feed")
            && row.contains("no single point of failure of a load"),
        "{row}"
    );
    assert!(!row.contains("single point(s) of failure"), "{row}");
    assert!(!validated.contains("power cord racks["), "{validated}");
    // Leave racks[0]/rack/tor_a's second input out of the power_b domain: the model then sees it
    // fed by feed A only, so each cord that powers it warns.
    let constraints = cwd.path().join("cluster/constraints.tcl");
    let tcl = std::fs::read_to_string(&constraints).unwrap();
    let marker = "        foreach tor {a b} {
";
    assert!(tcl.contains(marker), "{tcl}");
    let single_fed = tcl.replace(
        marker,
        "        foreach tor {a b} {
            if {$r == 0 && $tor eq {a} && $bit == 1} continue
",
    );
    std::fs::write(&constraints, single_fed).unwrap();
    let validated = ok(cwd.path(), &["validate", "cluster/design.v"]);
    let row = no_bridges_row(&validated);
    assert!(row.contains("WARN"), "{row}");
    assert!(
        row.contains("power cord racks[0]/feed_a_cord cuts")
            && row.contains("no other feed for racks[0]/rack/tor_a"),
        "{row}"
    );
    let report = ok(
        cwd.path(),
        &["validate", "cluster/design.v", "--format", "json"],
    );
    assert!(
        report.contains("second feed")
            && report.contains("expected for a device built with one power input"),
        "the recommendation says why it is expected and how to clear it: {report}"
    );
}

/// The trial's whole session, from the dual-rack-power template, with no failed command: init,
/// validate, build, simulate a switch and a feed, list cables, connections, a session fed from a
/// here-doc of requests with no snapshot field, design, bare artifacts.
#[test]
fn the_trial_five_session_runs_with_no_failed_command() {
    let cwd = tempfile::tempdir().unwrap();
    let dir = cwd.path();
    ok(dir, &["init", "cluster", "--template", "dual-rack-power"]);
    let validated = ok(dir, &["validate", "cluster/design.v"]);
    assert!(validated.contains("Result: PASS"), "{validated}");
    ok(dir, &["build", "cluster/design.v", "-o", "cluster.graph"]);
    let switch = ok(
        dir,
        &[
            "simulate",
            "cluster.graph",
            "--fail-vertex",
            "racks[0]/rack/tor_a",
        ],
    );
    assert!(switch.contains("No device is cut off"), "{switch}");
    let feed = ok(
        dir,
        &["simulate", "cluster.graph", "--fail-vertex", "feed_a"],
    );
    // Both feeds supply every device, so losing feed A cuts nothing off.
    assert!(
        feed.contains("No device is cut off: 12 device(s) lost redundancy and stay connected."),
        "{feed}"
    );
    let cables = ok(
        dir,
        &[
            "target",
            "query",
            "cluster.graph",
            "--operation",
            "list",
            "--arguments",
            r#"{"kinds":["cable"],"page_size":100}"#,
        ],
    );
    assert!(cables.contains("cable  "), "{cables}");
    let connections = ok(
        dir,
        &[
            "target",
            "query",
            "cluster.graph",
            "--operation",
            "connections",
            "--arguments",
            r#"{"entity":{"kind":"device","path":"racks[0]/rack/servers[0]/server"},"direction":"both"}"#,
        ],
    );
    assert!(connections.contains("2 connection(s)"), "{connections}");
    // The here-doc of a first-timer: requests written before the session exists.
    let heredoc = r#"{"protocol_version":1,"id":1,"operation":"describe"}
{"protocol_version":1,"id":2,"operation":"list","arguments":{"kinds":["cable"],"page_size":100}}
{"protocol_version":1,"id":3,"operation":"connections","arguments":{"entity":{"kind":"device","path":"racks[0]/rack/servers[0]/server"},"direction":"both"}}
{"protocol_version":1,"id":4,"operation":"close"}
"#;
    let replies = session(dir, &["cluster.graph"], heredoc);
    assert_eq!(replies.len(), 5, "{replies:?}");
    assert!(
        replies[1..].iter().all(|reply| reply["status"] == "ok"),
        "{replies:?}"
    );
    let design = ok(dir, &["design", "cluster/design.v"]);
    assert!(design.contains("Validation: PASS"), "{design}");
    ok(dir, &["artifacts"]);
    for file in ["cable_schedule.csv", "bom.csv"] {
        assert!(
            dir.join("fabric.workspace/artifacts").join(file).is_file(),
            "{file}"
        );
    }
}
