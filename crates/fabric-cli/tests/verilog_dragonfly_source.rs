//! The source Dragonfly fabric preserves the complete native model without source/elaborator access.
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
fn dragonfly_validates_builds_and_reopens_without_authoring_inputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, computers, switches, panels, optics, logical) in [
        ("dragonfly-source", 128, 16, 0, 640, 158),
        ("dragonfly-source-structure", 128, 16, 0, 640, 158),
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
        fs::create_dir(&lib).unwrap();
        for (path, name) in [
            ("libraries/devices/dragonfly_source.v", "devices.v"),
            (
                "libraries/topologies/dragonfly_source.v",
                "source_topology.v",
            ),
            (
                "libraries/topologies/dragonfly_ports.v",
                "dragonfly_ports.v",
            ),
            ("libraries/topologies/rotating_tier.v", "rotating_tier.v"),
        ] {
            fs::copy(root.join(path), lib.join(name)).unwrap();
        }
        manifest["library_dirs"] = json!(["lib"]);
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
        let graph = dir.path().join("dragonfly.graph");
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
        assert!(fabric["switches"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["tier"] == "endpoint"));
        let physical = name == "dragonfly-source-structure";
        assert_eq!(
            fabric["topology_scopes"]
                .as_object()
                .map_or(0, |roles| roles.len()),
            if physical { 0 } else { 4 }
        );
        let groups: Vec<_> = fabric["graph_hierarchy"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["kind"] == if physical { "row" } else { "topology_scope" })
            .collect();
        assert_eq!(groups.len(), 4);
        for group in &groups {
            let path = group["path"].as_str().unwrap();
            if !physical {
                assert_eq!(fabric["topology_scopes"][path], "dragonfly_group");
            }
            let racks: Vec<_> = fabric["graph_hierarchy"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|node| node["kind"] == "rack" && node["parent_path"] == path)
                .collect();
            assert_eq!(racks.len(), 8);
            for rack in racks {
                let stored = fabric["racks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["id"] == rack["path"])
                    .unwrap();
                assert_eq!(
                    stored["row"],
                    if physical { json!(path) } else { Value::Null }
                );
            }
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
