//! Source-free native admission preserves descriptive physical context without inventing routes.
use fabric_engine::model_store;
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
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
fn all_full_original_facility_models_reopen_without_sources_or_geometry_repair() {
    // Steps 04/05 add authored cable mechanics; trunk-group counts are (groups, overridden).
    for (name, obstacle_count, trunks) in [
        ("01_ideal", 0, None),
        ("02_column_introduced", 1, None),
        ("03_column_bypass", 1, None),
        ("04_weighted_trunks", 1, Some((36, 1))),
        ("05_segment_limited_split", 1, Some((48, 4))),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source");
        fs::create_dir_all(source.join("lib")).unwrap();
        let original = root().join(format!("examples/designs/facility-evolution-{name}"));
        for file in ["design.v", "constraints.tcl"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        fs::copy(
            root().join("libraries/devices/facility_evolution.v"),
            source.join("lib/facility_evolution.v"),
        )
        .unwrap();
        fs::copy(
            root().join("libraries/topologies/edge_enterprise.v"),
            source.join("lib/edge_enterprise.v"),
        )
        .unwrap();
        let spec_bytes = fs::read(root().join(format!(
            "specifications/configured/facility-evolution-{name}.json"
        )))
        .unwrap();
        fs::write(source.join("spec.json"), &spec_bytes).unwrap();
        let spec: Value = serde_json::from_slice(&spec_bytes).unwrap();
        let physical = &spec["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["kind"] == "datacenter")
            .unwrap()["physical_context"];
        // Compare typed declarations, including their explicit serde defaults.
        let physical = serde_json::to_value(
            serde_json::from_value::<fabric_model::PhysicalContext>(physical.clone()).unwrap(),
        )
        .unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        manifest["specifications"] = json!(["spec.json"]);
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        success(
            cli()
                .arg("validate")
                .arg(source.join("design.v"))
                .output()
                .unwrap(),
        );
        let graph = tmp.path().join("fabric.graph");
        success(
            cli()
                .arg("build")
                .arg(source.join("design.v"))
                .arg("-o")
                .arg(&graph)
                .output()
                .unwrap(),
        );
        let seal =
            model_store::Seal::from_json(&fs::read(graph.join(model_store::SEAL_FILE)).unwrap())
                .unwrap();
        let database = graph.join(model_store::MODEL_FILE);
        let stored = model_store::read_sealed(&database, &seal).unwrap();
        let fabric = stored.flat_view().unwrap().fabric;
        let facts = serde_json::to_value(&fabric).unwrap();
        for (field, n) in [
            ("computes", 32),
            ("switches", 5),
            ("racks", 13),
            ("panels", 12),
            ("connections", 64),
            ("connectors", 256),
            ("transceivers", 128),
        ] {
            assert_eq!(facts[field].as_array().unwrap().len(), n, "{name}: {field}");
        }
        for field in ["facility", "pathways", "route_policies"] {
            assert_eq!(facts[field], physical[field]);
        }
        assert_eq!(
            facts["facility"]["obstacles"]
                .as_array()
                .map_or(0, Vec::len),
            obstacle_count
        );
        assert!(facts["cable_route_assignments"]
            .as_array()
            .is_none_or(|a| a.is_empty()));
        assert!(facts["connectors"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["position"].is_null()));
        let workspace = tmp.path().join("workspace");
        success(
            cli()
                .arg("design")
                .arg(source.join("design.v"))
                .arg("-w")
                .arg(&workspace)
                .output()
                .unwrap(),
        );
        let desired = fs::read(workspace.join("desired").join(model_store::MODEL_FILE)).unwrap();
        assert_eq!(desired, fs::read(&database).unwrap());
        fs::remove_dir_all(&source).unwrap();
        let inspected: Value = serde_json::from_slice(&success(
            cli()
                .env("COMPUTWIN_YOSYS", "/disabled/yosys")
                .arg("inspect")
                .arg(&graph)
                .output()
                .unwrap(),
        ))
        .unwrap();
        assert_eq!(inspected["format"], "computwin.model.v1");
        assert_eq!(inspected["model_id"], seal.model_id);
        assert_eq!(inspected["instances"], json!(stored.instances));
        assert_eq!(inspected["inventory"]["racks"], 13);
        assert_eq!(inspected["inventory"]["switches"], 5);
        let validation: Value = serde_json::from_slice(&success(
            cli()
                .env("COMPUTWIN_YOSYS", "/disabled/yosys")
                .arg("validate")
                .arg(&graph)
                .args(["--format", "json"])
                .output()
                .unwrap(),
        ))
        .unwrap();
        assert_eq!(validation["authority"]["evidence_level"], "diagnostic_only");
        let applied = tmp.path().join("applied");
        success(
            cli()
                .env("COMPUTWIN_YOSYS", "/disabled/yosys")
                .arg("render-artifacts")
                .arg("-w")
                .arg(&workspace)
                .arg("-o")
                .arg(applied)
                .output()
                .unwrap(),
        );
        assert_eq!(
            fs::read(workspace.join("desired").join(model_store::MODEL_FILE)).unwrap(),
            desired
        );
        let view =
            fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
        assert!(view.cable_routes.is_empty());
        assert_eq!(
            serde_json::to_value(&fabric.cable_classes).unwrap(),
            if physical["cable_classes"].is_null() {
                json!({})
            } else {
                physical["cable_classes"].clone()
            }
        );
        match trunks {
            None => assert!(view.trunk_groups.is_empty() && fabric.trunk_overrides.is_empty()),
            Some((groups, overridden)) => {
                assert!(view.cables.iter().all(|c| c.weight_kg_per_m == Some(0.38)));
                assert_eq!(view.trunk_groups.len(), groups, "{name}");
                let measured: Vec<_> = view
                    .trunk_groups
                    .iter()
                    .filter(|g| g.weight_source == fabric_model::MvWeightSource::TrunkOverride)
                    .collect();
                assert_eq!(measured.len(), overridden, "{name}");
                assert!(measured.iter().all(|g| {
                    g.source_rack_id.as_deref() == Some("DC/HALL/LEAF_ROW/racks[2]/rack")
                        && g.dest_rack_id.as_deref() == Some("DC/HALL/SPINE_ROW/rack")
                }));
            }
        }
        assert!(view
            .constraint_results
            .iter()
            .any(|c| c.constraint == "pathway_room_bounds"));
    }
}
