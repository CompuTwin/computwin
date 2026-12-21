//! Real authoring and source-free admission for the configured Jupiter-inspired sketch.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
/// The term project's model through the engine's store (a term build writes no
/// `system-model.json`): the flat view's fabric and component bindings, and the power budgets
/// the model discloses, in the shape the flat document had.
fn term_doc(dir: &std::path::Path) -> Value {
    let seal = fabric_engine::model_store::Seal::from_json(
        &fs::read(dir.join("trust/model.sqlite.json")).unwrap(),
    )
    .unwrap();
    let stored = fabric_engine::model_store::read_sealed(&dir.join("model.sqlite"), &seal).unwrap();
    let view = stored.flat_view().unwrap();
    serde_json::json!({
        "fabric": view.fabric,
        "component_bindings": view.component_bindings,
        "power_budgets": {"assessments": stored.disclosures().unwrap().power_budgets},
    })
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn ok(o: Output) -> Vec<u8> {
    assert!(
        o.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    o.stdout
}
#[test]
fn jupiter_source_cli_preserves_complete_model_without_authoring_files() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (_rows, counts, panel_count, connector_count) in [(2, (256, 40, 22, 1536, 3072), 18, 5120)]
    {
        let name = "jupiter-source";
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{name}"));
        for file in ["design.v", "constraints.tcl"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        for file in [
            "libraries/devices/jupiter_source.v",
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
            root.join("specifications/configured/jupiter-source.json"),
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
        let graph = dir.path().join("onboarding.graph");
        ok(cli()
            .arg("build")
            .arg(source.join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap());
        let expected = term_doc(&graph);
        let model_bytes = fs::read(graph.join("model.sqlite")).unwrap();
        let before: Value =
            serde_json::from_slice(&ok(cli().arg("inspect").arg(&graph).output().unwrap()))
                .unwrap();
        let f = &expected["fabric"];
        assert_eq!(
            (
                f["computes"].as_array().unwrap().len(),
                f["switches"].as_array().unwrap().len(),
                f["racks"].as_array().unwrap().len(),
                f["connections"].as_array().unwrap().len(),
                f["transceivers"].as_array().unwrap().len()
            ),
            counts
        );
        assert!(f["transceivers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["part"].is_null() && t["catalog_ref"].is_string()));
        let panels = f["panels"].as_array().unwrap();
        assert_eq!(panels.len(), panel_count);
        assert_eq!(f["connectors"].as_array().unwrap().len(), connector_count);
        for panel in panels {
            assert_eq!(
                panel["row_layout"],
                json!({"positions_per_row":24,"row_height_u":1})
            );
            assert!(
                panel["geometry"].is_null()
                    && panel["position_3d"].is_null()
                    && panel["part"].is_null()
            );
            assert_eq!(
                f["device_rack_placements"][panel["id"].as_str().unwrap()]["start_u"],
                if panel["positions"] == 32 { 25 } else { 32 }
            );
        }
        let placements = f["device_rack_placements"].as_object().unwrap();
        assert_eq!(
            placements.len(),
            f["computes"].as_array().unwrap().len()
                + f["switches"].as_array().unwrap().len()
                + panels.len()
        );
        for computer in f["computes"].as_array().unwrap() {
            let path = computer["path"].as_str().unwrap();
            let (rack, tail) = path.split_once("/nodes[").unwrap();
            let index: u32 = tail.split(']').next().unwrap().parse().unwrap();
            assert_eq!(
                placements[path],
                json!({"rack_path":rack,"start_u":42-index,"height_u":1})
            );
        }
        for switch in f["switches"].as_array().unwrap() {
            let path = switch["path"].as_str().unwrap();
            let tier = switch["tier"].as_str().unwrap();
            let split = format!(
                "/{}[",
                if tier == "leaf" {
                    "leaves"
                } else if tier == "spine" {
                    "spines"
                } else {
                    "cores"
                }
            );
            let (rack, tail) = path.split_once(&split).unwrap();
            let index: u32 = tail.split(']').next().unwrap().parse().unwrap();
            let start = if tier == "leaf" {
                31 - index
            } else {
                42 - index
            };
            assert_eq!(
                placements[path],
                json!({"rack_path":rack,"start_u":start,"height_u":1})
            );
        }
        let internal = &f["internal_topology"];
        for field in ["logical_links", "instances", "device_forwarding"] {
            assert!(
                internal[field].is_null() || internal[field].as_array().is_some_and(Vec::is_empty),
                "no fabricated chip/NVLink inventory: {field}"
            );
        }
        for binding in expected["component_bindings"].as_object().unwrap().values() {
            assert!(binding["facts"]["power"].is_null());
        }
        assert!(expected["power_budgets"]["assessments"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(!f["source_origins"].is_null());
        fs::remove_dir_all(source).unwrap();
        let inspected: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("inspect")
            .arg(&graph)
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(inspected, before);
        assert_eq!(term_doc(&graph), expected);
        assert_eq!(fs::read(graph.join("model.sqlite")).unwrap(), model_bytes);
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
