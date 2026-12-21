//! RT-ARCH-813 prerequisite through the CLI: `target session` `inspect` of a switch port serves
//! the vendor faceplate label the port's specification authors, and `unknown` where it does not.
//!
//! Oracle: the NVIDIA SN5000 manual (section 6.7.2.1) names the 2x400G lanes of port N `swpNs0`
//! and `swpNs1` (example `swp64s1`); the QM9700 manual names a cage's ports `1/<cage>/1` and
//! `1/<cage>/2`; the Arista 7060X6 and Cisco N9364E data sheets state no port naming.

use crate::common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const LEAF: &str = "DC/HALL/ROW_0/LEAF_RACK_0/leaf";

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn port(terminal: &str) -> Value {
    json!({"kind":"fabric_port","device_path":LEAF,"bank":"ports",
           "path":format!("{LEAF}/{terminal}")})
}

/// Build `examples/designs/hardware-<product>` and ask its session to inspect each port,
/// returning the `faceplate_label` property of each answer.
fn faceplate_labels(product: &str, ports: &[Value]) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let design =
        common::workspace_root().join(format!("examples/designs/hardware-{product}/design.v"));
    let graph = dir.path().join("hardware.graph");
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
    let mut child = computwin()
        .args(["target", "session"])
        .arg(&graph)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let snapshot = ready["target"]["snapshot"].clone();
    let mut answers = Vec::new();
    for (id, entity) in ports.iter().enumerate() {
        writeln!(
            input,
            "{}",
            json!({"protocol_version":1,"id":id + 1,"operation":"inspect",
                   "arguments":{"entity":entity,"snapshot":snapshot}})
        )
        .unwrap();
        input.flush().unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["status"], "ok", "{response}");
        answers.push(response["result"]["detail"]["properties"]["faceplate_label"].clone());
    }
    drop(input);
    assert!(child.wait().unwrap().success());
    answers
}

fn known(property: &Value) -> &Value {
    assert_eq!(property["state"], "known", "{property}");
    &property["value"]
}

#[test]
fn inspect_serves_the_faceplate_label_of_a_sn5600_port() {
    let answers = faceplate_labels(
        "nvidia-sn5600",
        &[port("p0"), port("p1"), port("p2"), port("p127")],
    );
    let labels: Vec<&Value> = answers.iter().map(known).collect();
    assert_eq!(labels, ["swp1s0", "swp1s1", "swp2s0", "swp64s1"]);
}

#[test]
fn inspect_serves_the_faceplate_label_of_a_qm9700_port() {
    let answers = faceplate_labels("nvidia-qm9700", &[port("p0"), port("p1"), port("p63")]);
    let labels: Vec<&Value> = answers.iter().map(known).collect();
    assert_eq!(labels, ["1/1/1", "1/1/2", "1/32/2"]);
}

#[test]
fn inspect_reports_unknown_where_the_specification_has_no_numbering() {
    let answers = faceplate_labels("arista-7060x6-64pe", &[port("p0")]);
    assert_eq!(answers[0]["state"], "unknown", "{}", answers[0]);
}
