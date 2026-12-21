//! RT-ARCH-808 fourth first-use trial (findings 7, 8 and 11 to 16): what a coding agent with only
//! the binary, `--help` and the tool's own output needs for the `target` session, the compact
//! query output, the bundled tree and the help texts. Every test reads only what the commands
//! print.
use crate::common;
use serde_json::Value;
use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn computwin(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .env_remove("RUST_LOG")
        .env_remove("COMPUTWIN_SHARE")
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn built(dir: &Path) -> String {
    common::build(dir, "minimal-leaf-spine")
        .to_str()
        .unwrap()
        .to_owned()
}

/// Run `target session` on `graph`, feed it `input`, and return every reply line.
fn session(graph: &str, input: &str) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session", graph])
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

/// Finding 7: `target session --help` shows requests that run as printed and complete query
/// lines, a malformed request's error names the shape and the valid fields, and the ready line
/// says how to use its snapshot.
#[test]
fn target_session_help_and_errors_teach_the_request_format() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let help = stdout(&computwin(&["target", "session", "--help"]));
    for needle in [
        "protocol_version",
        "operation         required, one of: list, inspect, connections, dependencies, validate, describe, brief, guide, verify, evidence, export, close",
        "contract_version (1) and snapshot",
        "target.snapshot",
    ] {
        assert!(help.contains(needle), "{needle}: {help}");
    }
    // The example line of the help, run as printed.
    let echoed = help
        .lines()
        .find_map(|line| line.trim().strip_prefix("echo '"))
        .and_then(|rest| rest.split_once("' | computwin target session"))
        .map(|(request, _)| request.to_owned())
        .unwrap_or_else(|| panic!("no runnable echo example in:\n{help}"));
    let replies = session(&graph, &format!("{echoed}\n"));
    assert_eq!(replies[1]["status"], "ok", "{replies:?}");
    assert_eq!(replies[1]["id"], 1, "{replies:?}");
    // The ready line says how to use its snapshot.
    let usage = replies[0]["usage"].as_str().unwrap();
    assert!(
        usage.contains("target.snapshot") && usage.contains("inside arguments"),
        "{usage}"
    );
    let (_, request_file) = help.split_once("cat > requests.jsonl <<'EOF'\n").unwrap();
    let (request_file, _) = request_file.split_once("\nEOF\n").unwrap();
    let replies = session(&graph, &format!("{request_file}\n"));
    assert_eq!(replies.len(), 4, "{replies:?}");
    for (index, reply) in replies[1..].iter().enumerate() {
        assert_eq!(reply["id"], index + 1, "{reply}");
        assert_eq!(reply["status"], "ok", "{reply}");
    }
    assert!(replies[1]["result"]["items"].is_array());
    assert!(replies[2]["result"]["summary"].is_object());
    assert_eq!(
        replies[3]["result"]["authority"]["policy"],
        "diagnostic_review"
    );

    // Execute every strict query with the snapshot of the same session.
    let (_, strict) = help.split_once("Strict form,").unwrap();
    let mut queries: Vec<Value> = strict
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with(r#"{"protocol_version""#))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(queries.len(), 2, "{help}");
    assert_eq!(queries[0]["operation"], "list");
    assert_eq!(queries[1]["operation"], "validate");
    // The snapshot belongs to its own session, so the ready line and the query share one.
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session", &graph])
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
    let mut exchange = |query: &Value| -> Value {
        writeln!(input, "{query}").unwrap();
        line.clear();
        std::io::BufRead::read_line(&mut output, &mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let snapshot = &ready["target"]["snapshot"];
    let mut cursor = Value::Null;
    for query in &mut queries {
        query["arguments"]["snapshot"] = snapshot.clone();
        let reply = exchange(query);
        assert_eq!(reply["status"], "ok", "{reply}");
        assert_eq!(reply["id"], query["id"], "{reply}");
        assert_eq!(&reply["result"]["snapshot"], snapshot, "{reply}");
        if query["operation"] == "validate" {
            assert_eq!(reply["result"]["returned_count"], 1, "{reply}");
            assert_eq!(reply["result"]["items"][0]["sequence"], 0, "{reply}");
            cursor = reply["result"]["next_cursor"].clone();
            assert!(cursor.is_string(), "{reply}");
        }
    }
    let mut next = queries.pop().unwrap();
    next["id"] = 4.into();
    next["arguments"]["cursor"] = cursor;
    let reply = exchange(&next);
    assert_eq!(reply["status"], "ok", "{reply}");
    assert_eq!(reply["result"]["items"][0]["sequence"], 1, "{reply}");
    next["arguments"]["snapshot"]["session_id"] = "another-session".into();
    let reply = exchange(&next);
    assert_eq!(reply["error"]["code"], "SNAPSHOT_EXPIRED", "{reply}");
    drop(input);
    assert!(child.wait().unwrap().success());
    // Malformed requests name the shape and the valid fields.
    let replies = session(
        &graph,
        concat!(
            "{\"op\":\"list\"}\n",
            "{\"protocol_version\":1,\"id\":4,\"operation\":\"list\",\"contract_version\":1}\n",
            "{\"protocol_version\":1,\"id\":5,\"operation\":\"validate-model\"}\n",
        ),
    );
    assert_eq!(replies.len(), 4, "{replies:?}");
    assert_eq!(replies[3]["error"]["code"], "INVALID_ARGUMENT");
    assert!(replies[3]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("validate-model"));
    let message = |index: usize| {
        replies[index]["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    for (index, needles) in [
        (
            1,
            vec![
                "unknown request field `op`",
                "protocol_version",
                "operation",
                "arguments",
                "snapshot",
            ],
        ),
        (
            2,
            vec![
                "unknown request field `contract_version`",
                "arguments also holds",
            ],
        ),
    ] {
        for needle in needles {
            assert!(
                message(index).contains(needle),
                "{needle}: {}",
                message(index)
            );
        }
    }
}

/// Finding 8: `library list` and `-v` say which bundled tree is in use and which rule found it.
#[test]
fn a_copied_binary_reports_which_bundled_tree_it_uses() {
    let install = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(install.path().join("bin")).unwrap();
    let binary = install.path().join("bin/computwin");
    std::fs::copy(env!("CARGO_BIN_EXE_computwin"), &binary).unwrap();
    let run = |args: &[&str], share: Option<&Path>| {
        let mut command = Command::new(&binary);
        command
            .args(args)
            .env_remove("RUST_LOG")
            .env_remove("COMPUTWIN_SHARE");
        if let Some(share) = share {
            command.env("COMPUTWIN_SHARE", share);
        }
        for _ in 0..100 {
            match command.output() {
                Err(error) if error.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(50))
                }
                result => return result.unwrap(),
            }
        }
        command.output().unwrap()
    };
    // No share/computwin beside the binary and no variable: the build checkout, said so.
    let listed = stdout(&run(&["library", "list", "rt_fiber"], None));
    let first = listed.lines().next().unwrap();
    assert!(first.starts_with("Bundled tree: "), "{first}");
    assert!(
        first.contains("from the checkout this binary was built in, not an installed package")
            && first.contains("set COMPUTWIN_SHARE"),
        "{first}"
    );
    // --verbose reports it too.
    let verbose = run(&["-v", "library", "list", "rt_fiber"], None);
    let log = String::from_utf8_lossy(&verbose.stderr).into_owned();
    assert!(log.contains("bundled tree: "), "{log}");
    // The variable wins and the line says so.
    let root = common::workspace_root();
    let listed = stdout(&run(&["library", "list", "rt_fiber"], Some(&root)));
    assert!(
        listed
            .lines()
            .next()
            .unwrap()
            .contains("from COMPUTWIN_SHARE"),
        "{listed}"
    );
}

/// Finding 11: a query prints a compact human form (cables with endpoints, medium and length);
/// `--json` keeps the complete reply.
#[test]
fn a_cable_list_is_compact_and_json_stays_complete() {
    let dir = tempfile::tempdir().unwrap();
    let graph = built(dir.path());
    let arguments = r#"{"kinds":["cable"],"page_size":100}"#;
    let compact = computwin(&[
        "target",
        "query",
        &graph,
        "--operation",
        "list",
        "--arguments",
        arguments,
    ]);
    assert!(compact.status.success());
    let text = stdout(&compact);
    let cable = text
        .lines()
        .find(|line| line.starts_with("cable  ") && line.contains("leaf_a/p8"))
        .unwrap_or_else(|| panic!("{text}"));
    for needle in ["leaf_a/p8 <-> spine", "fiber", "8.0 m"] {
        assert!(cable.contains(needle), "{needle}: {cable}");
    }
    assert!(
        !text.contains("source_refs") && !text.contains("sha256"),
        "{text}"
    );
    assert!(text.lines().count() < 25, "{text}");
    assert!(text.contains("--json"), "{text}");
    let json = computwin(&[
        "target",
        "query",
        &graph,
        "--operation",
        "list",
        "--arguments",
        arguments,
        "--json",
    ]);
    let reply: Value = serde_json::from_str(&stdout(&json)).unwrap();
    assert!(reply["items"][0]["source_refs"].is_array(), "{reply}");
    // A device's connections read as one line per relation.
    let connections = stdout(&computwin(&[
        "target",
        "query",
        &graph,
        "--operation",
        "connections",
        "--arguments",
        r#"{"entity":{"kind":"device","path":"hosts[0]/server"},"direction":"both"}"#,
    ]));
    assert!(
        connections.contains("hosts[0]/server/nic0 <-> leaf_a/p0  fiber"),
        "{connections}"
    );
}

/// Findings 12, 14 and 16: help text that names the missing steps.
#[test]
fn help_names_the_workspace_command_the_model_argument_and_the_valid_checks() {
    let artifacts = stdout(&computwin(&["artifacts", "--help"]));
    assert!(
        artifacts.contains("computwin design design.v\n  computwin artifacts\n"),
        "{artifacts}"
    );
    let query = stdout(&computwin(&["target", "query", "--help"]));
    assert!(query.contains("<MODEL>  Built graph directory"), "{query}");
    let validate = stdout(&computwin(&["validate", "--help"]));
    assert!(
        validate.contains("error lists") && validate.contains("--checks list"),
        "{validate}"
    );
}

/// Finding 15: the cable-length row shows the Tcl syntax for positions on one line.
#[test]
fn the_cable_length_row_shows_the_tcl_syntax_for_positions() {
    let dir = tempfile::tempdir().unwrap();
    let init = computwin(&["init", dir.path().join("mine").to_str().unwrap()]);
    assert!(init.status.success());
    let validated = computwin(&[
        "validate",
        dir.path().join("mine/design.v").to_str().unwrap(),
        "--checks",
        "verify.CableLengthFeasibility",
    ]);
    let text = format!(
        "{}{}",
        stdout(&validated),
        String::from_utf8_lossy(&validated.stderr)
    );
    assert!(
        text.contains("set_property RT_POSITION_MM {0 0 0} [get_cells rack0]"),
        "{text}"
    );
    assert!(
        text.contains("set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins "),
        "{text}"
    );
}
