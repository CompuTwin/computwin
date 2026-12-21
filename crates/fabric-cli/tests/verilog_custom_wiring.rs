//! Actual source-free CLI admission, complementing the independent source oracle.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn ok(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
#[test]
fn wiring_pattern_models_validate_build_and_reopen_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (project, computers, switches, racks, optics, density) in [
        ("custom-pairing", 8, 6, 8, 112, 48),
        ("mpo8-direct", 16, 3, 7, 96, 24),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{project}"));
        for file in ["design.v", "constraints.tcl"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        for file in [
            "libraries/devices/wiring_patterns.v",
            "libraries/topologies/edge_enterprise.v",
        ] {
            fs::copy(
                root.join(file),
                source
                    .join("lib")
                    .join(std::path::Path::new(file).file_name().unwrap()),
            )
            .unwrap();
        }
        fs::copy(
            root.join(format!("specifications/configured/{project}.json")),
            source.join("specs.json"),
        )
        .unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        manifest["specifications"] = json!(["specs.json"]);
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let validated: Value = serde_json::from_slice(&ok(cli()
            .arg("validate")
            .arg(source.join("design.v"))
            .args(["--format", "json"])
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
        let graph = directory.path().join("wiring.graph");
        ok(cli()
            .arg("build")
            .arg(source.join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap());
        let (f, expected) = crate::common::inspect_sealed_fixture(&graph);
        let (anchored_seal, _) = crate::common::verified_model(&graph);
        crate::common::assert_source_anchor_rebuilds(&source.join("design.v"), &anchored_seal);
        assert_eq!(
            f["device_rack_placements"].as_object().unwrap().len(),
            computers + switches + 6
        );
        for (key, count) in [
            ("computes", computers),
            ("switches", switches),
            ("racks", racks),
            ("transceivers", optics),
            ("panels", 6),
            ("connections", 32),
            ("connectors", 128),
        ] {
            assert_eq!(f[key].as_array().unwrap().len(), count, "{project} {key}");
        }
        for panel in f["panels"].as_array().unwrap() {
            assert_eq!(
                panel["row_layout"],
                json!({"positions_per_row":density,"row_height_u":1})
            );
            assert!(
                panel["geometry"].is_null()
                    && panel["position_3d"].is_null()
                    && panel["part"].is_null()
            );
            let id = panel["id"].as_str().unwrap();
            assert_eq!(
                f["device_rack_placements"][id]["start_u"],
                if id.contains("/racks[") { 1 } else { 42 }
            );
        }
        for computer in f["computes"].as_array().unwrap() {
            assert_eq!(
                computer["num_nics"],
                if project == "custom-pairing" { 2 } else { 1 }
            );
            assert_eq!(computer["height_u"], 1);
            assert!(computer["position_3d"].is_null() && computer["part"].is_null());
        }
        fs::remove_dir_all(source).unwrap();
        let inspected: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("inspect")
            .arg(&graph)
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(inspected, expected);
        let validated: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("validate")
            .arg(&graph)
            .args(["--format", "json"])
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
    }
}
