//! The complete inspired AWS model reopens without authoring inputs.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
/// The flat fabric of a term project: its sealed `model.sqlite` (a term build writes no
/// `system-model.json`) read through the engine's own store, as the product's flat view.
fn flat_fabric(dir: &std::path::Path) -> Value {
    let seal = fabric_engine::model_store::Seal::from_json(
        &fs::read(dir.join("trust/model.sqlite.json")).unwrap(),
    )
    .unwrap();
    let stored = fabric_engine::model_store::read_sealed(&dir.join("model.sqlite"), &seal).unwrap();
    serde_json::to_value(&stored.flat_view().unwrap().fabric).unwrap()
}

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
fn aws_efa_reopens_without_authoring_inputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, computers, switches, panels, optics, logical) in
        [("aws-efa-inspired", 128, 152, 18, 2048, 1024)]
    {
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
        for file in [
            "devices/aws_efa.v",
            "topologies/full_bipartite.v",
            "topologies/rotating_tier.v",
            "topologies/edge_enterprise.v",
            "topologies/exact_packing.vh",
        ] {
            fs::copy(root.join("libraries").join(file), lib.join(file)).unwrap();
        }
        manifest["library_dirs"] = json!(["lib/devices", "lib/topologies"]);
        manifest["include_dirs"] = json!(["lib/topologies"]);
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
        let graph = dir.path().join("aws-efa.graph");
        success(
            cli()
                .arg("build")
                .arg(source.join("design.v"))
                .arg("-o")
                .arg(&graph)
                .output()
                .unwrap(),
        );
        let expected = json!({"fabric": flat_fabric(&graph)});
        let inspected: Value =
            serde_json::from_slice(&success(cli().arg("inspect").arg(&graph).output().unwrap()))
                .unwrap();
        let fabric = &expected["fabric"];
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
        assert_eq!(fabric["racks"].as_array().unwrap().len(), 22);
        let links = fabric["internal_topology"]["logical_links"]
            .as_array()
            .unwrap();
        assert_eq!(links.len(), 8192);
        for link in links {
            assert_eq!(link["physical_realization"], "unknown");
            assert_eq!(link["physical_intent"]["cable_length_mm"], 300);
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
        assert_eq!(actual, inspected);
        assert_eq!(json!({"fabric": flat_fabric(&graph)}), expected);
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
