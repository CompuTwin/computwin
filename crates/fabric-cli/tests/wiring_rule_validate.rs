//! RT-ARCH-812 finding 9 through the CLI: `validate` over the dual-rail Clos with wiring rules
//! (`examples/designs/dual-rail-clos/constraints-wiring.tcl`). A crossed trunk leg fails the
//! build at `error` and is listed, with the same facts, at `warning`.

use crate::common;

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn manifest(name: &str) -> PathBuf {
    common::workspace_root()
        .join("examples/designs/dual-rail-clos")
        .join(name)
}

fn validate(name: &str, extra: &[&str]) -> Output {
    computwin()
        .arg("validate")
        .arg(manifest(name))
        .args(extra)
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

const LEAF0_A_UP0: &str = "hall/rows[0]/row/leaf_racks[0]/rack/leaf_a/p8";
const ROW0_SPINE0_PORT0: &str = "hall/rows[0]/row/spine_rack/spines[0]/spine/p0";
const ROW1_SPINE0_PORT0: &str = "hall/rows[1]/row/spine_rack/spines[0]/spine/p0";

#[test]
fn a_straight_design_validates_with_its_wiring_rules_and_lists_nothing() {
    let output = validate("design-wired.json", &[]);
    assert!(output.status.success(), "{}", text(&output));
    assert!(!text(&output).contains("wiring"), "{}", text(&output));
}

#[test]
fn a_crossed_leg_fails_validate_at_error_naming_the_ports() {
    let output = validate("design-wired-crossed.json", &[]);
    assert!(!output.status.success(), "{}", text(&output));
    let text = text(&output);
    assert!(text.contains("wiring rule trunks_a"), "{text}");
    assert!(
        text.contains(&format!(
            "wiring_mismatch: from port {LEAF0_A_UP0} (device 0, port 0) should reach \
             {ROW0_SPINE0_PORT0} but is wired to {ROW1_SPINE0_PORT0}"
        )),
        "{text}"
    );
}

#[test]
fn at_warning_validate_passes_and_lists_the_wiring_findings_in_text_and_json() {
    let output = validate("design-wired-crossed-warning.json", &[]);
    assert!(output.status.success(), "{}", text(&output));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(
            "Isolation findings (accepted with RT_CONTRACT_SEVERITY or RT_WIRING_SEVERITY warning)"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "  ⚠ wiring rule trunks_a: wiring_mismatch: from port {LEAF0_A_UP0} (device 0, port 0) \
             should reach {ROW0_SPINE0_PORT0} but is wired to {ROW1_SPINE0_PORT0}"
        )),
        "{stdout}"
    );
    let output = validate("design-wired-crossed-warning.json", &["--format", "json"]);
    let start = output.stdout.iter().position(|b| *b == b'{').unwrap();
    let value: Value = serde_json::Deserializer::from_slice(&output.stdout[start..])
        .into_iter::<Value>()
        .next()
        .unwrap()
        .unwrap();
    let wired: Vec<&Value> = value["isolation_findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["kind"] == "wiring_mismatch")
        .collect();
    assert_eq!(wired.len(), 2);
    let a = wired.iter().find(|f| f["contract"] == "trunks_a").unwrap();
    assert_eq!(a["severity"], "warning");
    assert_eq!(a["planes"], serde_json::json!([]));
    assert_eq!(a["from_port"], LEAF0_A_UP0);
    assert_eq!(a["expected_port"], ROW0_SPINE0_PORT0);
    assert_eq!(a["actual_port"], ROW1_SPINE0_PORT0);
}
