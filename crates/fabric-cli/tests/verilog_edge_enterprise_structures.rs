//! Original edge/enterprise structures retain complete native models without authoring inputs.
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
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
#[test]
fn structural_edge_and_enterprise_reopen_without_authoring_inputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, computers, switches, panels, optics, logical) in [
        ("edge-modular-structure", 48, 6, 16, 0, 96),
        ("enterprise-structure", 80, 6, 24, 0, 208),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        let original = root.join(format!("examples/designs/{name}"));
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
        let lib = source.join("lib");
        fs::create_dir_all(lib.join("devices")).unwrap();
        fs::create_dir_all(lib.join("topologies")).unwrap();
        fs::copy(
            root.join("libraries/devices/edge_enterprise.v"),
            lib.join("devices/edge_enterprise.v"),
        )
        .unwrap();
        fs::copy(
            root.join("libraries/topologies/edge_enterprise.v"),
            lib.join("topologies/edge_enterprise.v"),
        )
        .unwrap();
        fs::copy(
            root.join("libraries/devices/edge_enterprise_structures.v"),
            lib.join("devices/edge_enterprise_structures.v"),
        )
        .unwrap();
        manifest["library_dirs"] = json!(["lib/devices", "lib/topologies"]);
        manifest["include_dirs"] = json!([]);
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
        eprintln!("{name} validation: {report}");
        assert_eq!(report["passed"], true, "{name}: {report}");
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
        let graph = dir.path().join("small-dc.graph");
        success(
            cli()
                .arg("build")
                .arg(source.join("design.v"))
                .arg("-o")
                .arg(&graph)
                .output()
                .unwrap(),
        );
        let (fabric, expected) = crate::common::inspect_sealed_fixture(&graph);
        for (field, count) in [
            ("computes", computers),
            ("switches", switches),
            ("panels", panels),
            ("transceivers", optics),
            ("connections", logical),
        ] {
            assert_eq!(
                fabric[field].as_array().unwrap().len(),
                count,
                "{name}: {field}"
            );
        }
        for device in fabric["computes"]
            .as_array()
            .unwrap()
            .iter()
            .chain(fabric["switches"].as_array().unwrap())
        {
            assert!(device["part"].is_null());
            assert!(device["position_3d"].is_null());
        }
        fs::remove_dir_all(source).unwrap();
        let actual: Value = serde_json::from_slice(&success(
            cli()
                .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                .arg("inspect")
                .arg(&graph)
                .output()
                .unwrap(),
        ))
        .unwrap();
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
        eprintln!("{name} validation: {report}");
        assert_eq!(report["passed"], true, "{name}: {report}");
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    }
}
