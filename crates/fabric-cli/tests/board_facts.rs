//! RT-ARCH-812 findings 2, 3 and 6 through the CLI: the package/footprint fact, authored
//! placement and declared no-connect of the board fixture `examples/designs/board-pads` (a
//! reduced copy of the esp32_cube pad-level shape: a QFN with an exposed pad, two capacitors, a
//! resistor and a mounting hole, three nets). Every assertion names a fact; nothing compares
//! saved output.

use crate::common;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

/// A scratch copy of the fixture; `edit` rewrites `(file, from, to)` before it is used. A
/// session writes `query-index/` beside the model, so nothing runs in the repository copy.
fn project(edits: &[(&str, &str, &str)]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let source = common::workspace_root().join("examples/designs/board-pads");
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, dir.path().join(path.file_name().unwrap())).unwrap();
        }
    }
    for (file, from, to) in edits {
        let path = dir.path().join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{file} has no {from:?}");
        std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
    }
    let manifest = dir.path().join("design.json");
    (dir, manifest)
}

fn validate(manifest: &Path) -> (bool, String) {
    let output = computwin().arg("validate").arg(manifest).output().unwrap();
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

fn rejection(edits: &[(&str, &str, &str)]) -> String {
    let (_dir, manifest) = project(edits);
    let (passed, text) = validate(&manifest);
    assert!(!passed, "must be rejected: {edits:?}\n{text}");
    text
}

const TCL: &str = "constraints.tcl";
const NC_LINE: &str = "[concat [get_pins {U1/p3}] [get_pins {U1/p4}]]";

/// Build the project and ask its session for each entity, returning the `properties` of each
/// answer.
fn inspect(manifest: &Path, entities: &[Value]) -> Vec<Value> {
    let graph = manifest.with_file_name("board.graph");
    let built = computwin()
        .arg("build")
        .arg(manifest)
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
    for (id, entity) in entities.iter().enumerate() {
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
        answers.push(response["result"]["detail"]["properties"].clone());
    }
    drop(input);
    assert!(child.wait().unwrap().success());
    answers
}

fn part(id: &str) -> Value {
    json!({"kind":"internal_component","owner_path":"board","component_id":id})
}

fn pad(id: &str, port: &str) -> Value {
    json!({"kind":"internal_port","owner_path":"board","component_id":id,"port":port})
}

fn known(property: &Value) -> &Value {
    assert_eq!(property["state"], "known", "{property}");
    &property["value"]
}

#[test]
fn the_fixture_validates_and_inspect_serves_the_footprint_of_each_part() {
    let (_dir, manifest) = project(&[]);
    let (passed, text) = validate(&manifest);
    assert!(passed, "{text}");
    let answers = inspect(&manifest, &[part("U1"), part("C1"), part("H1")]);
    assert_eq!(
        known(&answers[0]["footprint"]),
        "Package_DFN_QFN:QFN-8-1EP_3x3mm_P0.5mm"
    );
    assert_eq!(
        known(&answers[1]["footprint"]),
        "Capacitor_SMD:C_0402_1005Metric"
    );
    // The mounting hole has a footprint and no pad.
    assert_eq!(
        known(&answers[2]["footprint"]),
        "MountingHole:MountingHole_2.2mm_M2"
    );
    // The whole specification record carries the typed fact too, and `source.reference` no
    // longer stands in for it.
    let specification: Value =
        serde_json::from_str(known(&answers[0]["specification"]).as_str().unwrap()).unwrap();
    assert_eq!(
        specification["package"],
        json!({"footprint":"Package_DFN_QFN:QFN-8-1EP_3x3mm_P0.5mm"})
    );
    assert!(!specification["source"]["reference"]
        .as_str()
        .unwrap()
        .contains("QFN"));
}

#[test]
fn inspect_serves_the_authored_placement_of_each_part_exactly() {
    let (_dir, manifest) = project(&[]);
    let answers = inspect(&manifest, &[part("U1"), part("C2"), part("R1")]);
    let placement = |p: &Value| {
        (
            known(&p["placement_x_mm"]).clone(),
            known(&p["placement_y_mm"]).clone(),
            known(&p["placement_rotation_deg"]).clone(),
            known(&p["placement_side"]).clone(),
        )
    };
    assert_eq!(
        placement(&answers[0]),
        (json!("8.25"), json!("7.4"), json!("0"), json!("top"))
    );
    assert_eq!(
        placement(&answers[1]),
        (json!("9.15"), json!("2.7"), json!("0"), json!("bottom"))
    );
    // Negative, fractional rotation survives exactly.
    assert_eq!(
        placement(&answers[2]),
        (json!("11.65"), json!("1.25"), json!("-45.5"), json!("top"))
    );
    assert_eq!(answers[0]["placement_x_mm"]["unit"], "mm");
    assert_eq!(answers[0]["placement_rotation_deg"]["unit"], "deg");
}

#[test]
fn a_part_without_placement_or_package_answers_without_those_properties() {
    let (_dir, manifest) = project(&[(
        TCL,
        "set_property RT_PLACEMENT {1 1 0 top} [get_cells H1]",
        "",
    )]);
    let answers = inspect(&manifest, &[part("H1")]);
    assert!(answers[0].get("placement_x_mm").is_none(), "{}", answers[0]);
    assert!(answers[0].get("placement_side").is_none(), "{}", answers[0]);
}

#[test]
fn a_bad_placement_is_rejected_naming_the_problem() {
    let line = "set_property RT_PLACEMENT {8.25 7.4 0 top} [get_cells U1]";
    for (replacement, expected) in [
        (
            "set_property RT_PLACEMENT {8.25 7.4 0 front} [get_cells U1]",
            "side must be top or bottom, got front",
        ),
        (
            "set_property RT_PLACEMENT {eight 7.4 0 top} [get_cells U1]",
            "requires a signed decimal x, got eight",
        ),
        (
            "set_property RT_PLACEMENT {8.25 7.4 top} [get_cells U1]",
            "requires {x_mm y_mm rotation_deg side}",
        ),
        (
            "set_property RT_PLACEMENT {8.25 7.4 360.5 top} [get_cells U1]",
            "rotation 360.5 is outside the allowed range",
        ),
        (
            "set_property RT_PLACEMENT {8.2500001 7.4 0 top} [get_cells U1]",
            "finer than the exact unit",
        ),
        (
            "set_property RT_PLACEMENT {8.25 7.4 0 top} [get_cells U9]",
            "RT_PLACEMENT requires at least one target",
        ),
        (
            // A second, different placement of the same part conflicts.
            "set_property RT_PLACEMENT {8.25 7.4 0 top} [get_cells U1]\nset_property RT_PLACEMENT {1 1 0 top} [get_cells U1]",
            "U1",
        ),
    ] {
        let text = rejection(&[(TCL, line, replacement)]);
        assert!(text.contains(expected), "{replacement}\n{text}");
    }
}

#[test]
fn placement_on_a_pin_is_rejected() {
    let text = rejection(&[(
        TCL,
        "set_property RT_PLACEMENT {1 1 0 top} [get_cells H1]",
        "set_property RT_PLACEMENT {1 1 0 top} [get_pins {U1/p1}]",
    )]);
    assert!(text.contains("does not apply to pin"), "{text}");
}

#[test]
fn an_undeclared_unconnected_pad_is_reported() {
    let text = rejection(&[(TCL, NC_LINE, "[get_pins {U1/p3}]")]);
    assert!(
        text.contains(
            "terminal 4 of board/U1 (pin board/U1/p4) is unconnected and not declared no-connect"
        ),
        "{text}"
    );
    assert!(!text.contains("terminal 3 of"), "{text}");
}

#[test]
fn a_declared_no_connect_pad_is_accepted() {
    let (_dir, manifest) = project(&[]);
    let (passed, text) = validate(&manifest);
    assert!(passed, "{text}");
    let answers = inspect(&manifest, &[pad("U1", "3"), pad("U1", "4"), pad("U1", "2")]);
    assert_eq!(known(&answers[0]["no_connect"]), true);
    assert_eq!(known(&answers[1]["no_connect"]), true);
    assert!(answers[2].get("no_connect").is_none(), "{}", answers[2]);
}

#[test]
fn a_declared_no_connect_pad_that_is_connected_is_reported() {
    let text = rejection(&[(
        TCL,
        NC_LINE,
        "[concat [get_pins {U1/p3}] [get_pins {U1/p4}] [get_pins {U1/p2}]]",
    )]);
    assert!(
        text.contains("terminal 2 of board/U1 (pin board/U1/p2) is declared no-connect (RT_NO_CONNECT) but is connected"),
        "{text}"
    );
}

#[test]
fn both_findings_are_listed_together() {
    let text = rejection(&[(
        TCL,
        NC_LINE,
        "[concat [get_pins {U1/p3}] [get_pins {U1/p2}]]",
    )]);
    assert!(text.contains("2 finding(s)"), "{text}");
    assert!(text.contains("terminal 4 of board/U1"), "{text}");
    assert!(text.contains("terminal 2 of board/U1"), "{text}");
}

#[test]
fn no_connect_accepts_only_true() {
    let text = rejection(&[(
        TCL,
        &format!("set_property RT_NO_CONNECT true {NC_LINE}"),
        &format!("set_property RT_NO_CONNECT false {NC_LINE}"),
    )]);
    assert!(text.contains("RT_NO_CONNECT"), "{text}");
    assert!(text.contains("accepts only true"), "{text}");
}

#[test]
fn only_parts_with_a_package_are_checked_for_undeclared_pads() {
    // The same floating pads on parts that state no package are not a finding: the check is
    // an opt-in, so switch ports and spare NIC ports elsewhere are untouched.
    let spec = std::fs::read_to_string(
        common::workspace_root().join("examples/designs/board-pads/specifications.json"),
    )
    .unwrap();
    let mut value: Value = serde_json::from_str(&spec).unwrap();
    for component in value["components"].as_array_mut().unwrap() {
        component.as_object_mut().unwrap().remove("package");
    }
    let (dir, manifest) = project(&[(
        TCL,
        &format!("set_property RT_NO_CONNECT true {NC_LINE}"),
        "",
    )]);
    std::fs::write(dir.path().join("specifications.json"), value.to_string()).unwrap();
    let (passed, text) = validate(&manifest);
    assert!(passed, "{text}");
}

#[test]
fn a_malformed_package_is_rejected() {
    for footprint in ["", " QFN", "QFN\\n8"] {
        let (dir, manifest) = project(&[]);
        let path = dir.path().join("specifications.json");
        let text = std::fs::read_to_string(&path).unwrap().replacen(
            "Package_DFN_QFN:QFN-8-1EP_3x3mm_P0.5mm",
            footprint,
            2,
        );
        std::fs::write(&path, text).unwrap();
        let (passed, text) = validate(&manifest);
        assert!(!passed, "{footprint:?}\n{text}");
        assert!(text.contains("package.footprint"), "{footprint:?}\n{text}");
    }
    // An unknown member is not a fact the model has.
    let (dir, manifest) = project(&[]);
    let path = dir.path().join("specifications.json");
    let text = std::fs::read_to_string(&path).unwrap().replacen(
        "\"package\": {",
        "\"package\": {\n   \"courtyard\": \"1\",",
        1,
    );
    std::fs::write(&path, text).unwrap();
    let (passed, text) = validate(&manifest);
    assert!(!passed, "{text}");
    assert!(text.contains("courtyard"), "{text}");
}
