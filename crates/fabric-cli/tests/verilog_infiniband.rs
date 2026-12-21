//! InfiniBand fabrics preserve the complete native model without source/elaborator access.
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
fn infiniband_fabrics_validate_build_and_reopen_without_authoring_inputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    const IB400_RATE: u64 = 400_000_000_000;
    for (name, computers, switches, panels, optics, logical, cable_runs) in [
        ("ib-cluster-64", 64, 24, 24, 1024, 512, &[512, 256, 256][..]),
        (
            "ib-nonblocking-64",
            64,
            6,
            12,
            512,
            256,
            &[256, 128, 128][..],
        ),
        (
            "ib-fat-tree-128",
            128,
            12,
            24,
            1024,
            512,
            &[512, 256, 256][..],
        ),
        (
            "ib-cluster-256",
            256,
            40,
            48,
            3072,
            1536,
            &[1024, 512, 512, 512][..],
        ),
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
        fs::copy(
            root.join("libraries/devices/infiniband.v"),
            lib.join("devices.v"),
        )
        .unwrap();
        fs::copy(
            root.join("libraries/topologies/infiniband.v"),
            lib.join("links.v"),
        )
        .unwrap();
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
        let graph = dir.path().join("infiniband.graph");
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
        let expected_inspect: Value =
            serde_json::from_slice(&success(cli().arg("inspect").arg(&graph).output().unwrap()))
                .unwrap();
        assert_eq!(
            expected_inspect, source_inspect,
            "{name}: source and built inspect differ"
        );
        fs::remove_dir_all(source).unwrap();

        let (model_id, fabric) = super::sealed_term_fabric(&graph);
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
        for optic in fabric["transceivers"].as_array().unwrap() {
            assert_eq!(optic["capacity_bps"], IB400_RATE, "{name}: {optic}");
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
        assert_eq!(actual, expected_inspect);
        assert_eq!(actual["model_id"], model_id);
        for (field, count) in [
            ("computes", computers),
            ("switches", switches),
            ("panels", panels),
            ("transceivers", optics),
            ("cables", cable_runs.iter().sum()),
        ] {
            assert_eq!(actual["inventory"][field], count, "{name}: {field}");
        }
        let configs = actual["producer_facts"]["link_configurations"]
            .as_array()
            .unwrap();
        assert_eq!(configs.len(), cable_runs.len(), "{name}: {configs:?}");
        for ((row, count), length_m) in configs.iter().zip(cable_runs).zip([1u64, 3, 6, 10]) {
            assert_eq!(
                *row,
                json!({
                    "count": count.to_string(),
                    "length_nm": length_m * 1_000_000_000,
                    "mode": "ib400",
                    "rate_bps": IB400_RATE,
                }),
                "{name}: {row}",
            );
        }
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
