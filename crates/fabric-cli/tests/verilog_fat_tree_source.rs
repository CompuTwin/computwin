//! The source fat-tree fabric preserve the complete native model without source/elaborator access.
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
fn fat_tree_validates_builds_and_reopens_without_authoring_inputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, library, computers, switches, panels, optics, logical) in [
        ("fat-tree-k4", "fat_tree.v", 16, 20, 0, 96, 48),
        (
            "fat-tree-source-incomplete",
            "fat_tree_structure.v",
            16,
            20,
            16,
            0,
            48,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        let incomplete = name == "fat-tree-source-incomplete";
        let original = if incomplete {
            root.join(format!("tests/fixtures/verilog/{name}"))
        } else {
            root.join(format!("examples/designs/{name}"))
        };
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
        fs::create_dir(&lib).unwrap();
        fs::copy(
            root.join("libraries/devices").join(library),
            lib.join("devices.v"),
        )
        .unwrap();
        fs::copy(
            root.join("libraries/topologies/rotating_tier.v"),
            lib.join("links.v"),
        )
        .unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        if incomplete {
            let output = cli()
                .arg("validate")
                .arg(source.join("design.v"))
                .args(["--format", "json"])
                .output()
                .unwrap();
            assert!(!output.status.success());
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(report["class"], "authoring_error");
            assert_eq!(report["outcome"], "failed");
            assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
            assert!(report
                .to_string()
                .contains("no compatible physical protocol mode"));
            let invalid_graph = dir.path().join("incomplete.graph");
            let output = cli()
                .arg("build")
                .arg(source.join("design.v"))
                .arg("-o")
                .arg(&invalid_graph)
                .output()
                .unwrap();
            assert!(!output.status.success());
            assert!(
                !invalid_graph.exists(),
                "incomplete hardware published a model"
            );
            // Explicit test-only rate configuration, not inferred source hardware.
            let path = source.join("fat-tree-structure.json");
            let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            for component in specs["components"].as_array_mut().unwrap() {
                if component["kind"] == "panel" {
                    continue;
                }
                if let Some(modes) = component.get_mut("modes").and_then(Value::as_array_mut) {
                    let mut changed = false;
                    for mode in modes {
                        if mode["rate_bps"].is_null() {
                            mode["rate_bps"] = json!({"literal":100_000_000_000_u64});
                            changed = true;
                        }
                    }
                    if changed {
                        component["source"] = json!({"title":"Test-only explicit 100G configuration", "reference":"fixture:rate-control-not-original-hardware", "revision":"1"});
                    }
                }
            }
            fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
        }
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
        let graph = dir.path().join("fat-tree.graph");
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
        assert_eq!(report["passed"], true, "{name}: {report}");
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    }
}
