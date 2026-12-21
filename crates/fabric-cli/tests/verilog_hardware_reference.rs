//! Product fixtures retain their hardware identities through source-free CLI admission.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
#[test]
fn product_fixtures_validate_build_and_reopen_without_authoring_inputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, part, cages) in [
        ("nvidia-sn5600", "920-9N42F-00RI-7C0", 64),
        ("nvidia-qm9700", "920-9B210-00FN-0M0", 32),
        ("arista-7060x6-64pe", "DCS-7060X6-64PE-F", 64),
        ("cisco-n9364e-sg2-o", "N9364E-SG2-O", 64),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        let original = root.join(format!("examples/designs/hardware-{name}"));
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        for key in ["sources", "specifications", "constraints"] {
            for input in manifest[key].as_array_mut().unwrap() {
                let file = original
                    .join(input.as_str().unwrap())
                    .canonicalize()
                    .unwrap();
                let basename = file.file_name().unwrap();
                assert!(!source.join(basename).exists());
                fs::copy(&file, source.join(basename)).unwrap();
                *input = json!(basename.to_str().unwrap());
            }
        }
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let report: Value = serde_json::from_slice(&success(
            cli()
                .arg("validate")
                .arg(source.join("design.v"))
                .args(["--format", "json"])
                .output()
                .unwrap(),
        ))
        .unwrap();
        assert_eq!(report["passed"], true, "{name}: {report}");
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
        let graph = dir.path().join("hardware.graph");
        success(
            cli()
                .arg("build")
                .arg(source.join("design.v"))
                .arg("-o")
                .arg(&graph)
                .output()
                .unwrap(),
        );
        let (anchored_seal, _) = crate::common::verified_model(&graph);
        crate::common::assert_source_anchor_rebuilds(&source.join("design.v"), &anchored_seal);
        let source_inspect: Value = serde_json::from_slice(&success(
            cli()
                .arg("inspect")
                .arg(source.join("design.v"))
                .output()
                .unwrap(),
        ))
        .unwrap();
        let expected: Value =
            serde_json::from_slice(&success(cli().arg("inspect").arg(&graph).output().unwrap()))
                .unwrap();
        assert_eq!(
            expected, source_inspect,
            "{name}: source and built inspect differ"
        );
        fs::remove_dir_all(source).unwrap();
        let (model_id, fabric) = super::sealed_term_fabric(&graph);
        assert_eq!(fabric["switches"].as_array().unwrap().len(), 2);
        assert_eq!(fabric["transceivers"].as_array().unwrap().len(), 4);
        for switch in fabric["switches"].as_array().unwrap() {
            assert_eq!(switch["part"]["part_number"], part);
            assert_eq!(switch["num_ports"], 2 * cages);
        }
        let actual: Value = serde_json::from_slice(&success(
            cli()
                .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                .arg("inspect")
                .arg(&graph)
                .output()
                .unwrap(),
        ))
        .unwrap();
        assert_eq!(actual["model_id"], model_id);
        assert_eq!(actual, expected);
        let report: Value = serde_json::from_slice(&success(
            cli()
                .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                .arg("validate")
                .arg(&graph)
                .args(["--format", "json"])
                .output()
                .unwrap(),
        ))
        .unwrap();
        assert_eq!(report["passed"], true, "{name}: {report}");
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    }
}
