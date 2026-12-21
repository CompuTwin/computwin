//! Intentional invalid topology parameters must reject without publishing output.
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
#[test]
fn four_native_corpus_failures_reject_and_corrective_controls_validate() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/intent-negatives");
    let cases: Value =
        serde_json::from_slice(&fs::read(fixture.join("cases.json")).unwrap()).unwrap();
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let source = fixture.join(name).join("design.v");
        let dir = tempfile::tempdir().unwrap();
        let graph = dir.path().join("invalid.graph");
        for command in ["validate", "build"] {
            let mut invocation = cli();
            invocation.arg(command).arg(&source);
            if command == "build" {
                invocation.arg("-o").arg(&graph);
            } else {
                invocation.args(["--format", "json"]);
            }
            let output = invocation.output().unwrap();
            assert!(!output.status.success(), "{name} unexpectedly passed");
            let diagnostic = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                diagnostic.contains(&format!(
                    "ERROR: Module `\\{}' referenced",
                    case["diagnostic"].as_str().unwrap()
                )),
                "wrong failure for {name}: {diagnostic}"
            );
            if command == "validate" {
                let report: Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(report["class"], "authoring_error");
                assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
                assert!(report.get("model").is_none() && report.get("snapshot").is_none());
            }
            assert!(!graph.exists(), "invalid configuration published a graph");
        }
        for file in ["two_tier.v", "devices.v", "specifications.json"] {
            fs::copy(fixture.join(file), dir.path().join(file)).unwrap();
        }
        fs::copy(source, dir.path().join("design.v")).unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(fixture.join(name).join("design.json")).unwrap())
                .unwrap();
        manifest["sources"] = json!(["design.v", "two_tier.v", "devices.v"]);
        manifest["specifications"] = json!(["specifications.json"]);
        for (key, value) in case["correction"].as_object().unwrap() {
            manifest["parameters"][key] = value.clone();
        }
        fs::write(
            dir.path().join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let output = cli()
            .arg("validate")
            .arg(dir.path().join("design.v"))
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "corrected {name}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["passed"], true);
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    }
}
