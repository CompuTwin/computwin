//! Real source-free CLI admission of the exact two configured mixed-height models.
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
fn mixed_height_models_retain_exact_population_and_units_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, counts, panel_count, connector_count) in [
        ("mixed-height-ai", (32, 2, 6, 43, 144), 5, 214),
        ("mixed-height-enterprise", (40, 3, 7, 80, 232), 6, 320),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{name}"));
        for file in ["design.v", "constraints.tcl"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        for (from, to) in [
            ("libraries/devices/mixed_height.v", "lib/mixed_height.v"),
            (
                "libraries/topologies/edge_enterprise.v",
                "lib/edge_enterprise.v",
            ),
            ("specifications/configured/mixed-height.json", "specs.json"),
        ] {
            fs::copy(root.join(from), source.join(to)).unwrap();
        }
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
                if panel["id"].as_str().unwrap().contains("/racks[") {
                    40
                } else if panel["positions"] == 32 {
                    41
                } else {
                    42
                }
            );
        }
        let internal = &f["internal_topology"];
        for field in ["instances", "logical_links", "device_forwarding"] {
            assert!(internal[field].is_null() || internal[field].as_array().unwrap().is_empty());
        }
        let computers = f["computes"].as_array().unwrap();
        let large = computers.iter().filter(|c| c["height_u"] == 4).count();
        assert_eq!(large, if name == "mixed-height-ai" { 16 } else { 8 });
        for c in computers {
            assert_eq!(c["num_nics"], 1);
            assert_eq!(c["num_nvlink_ports"], 0);
            assert!(c["position_3d"].is_null() && c["part"].is_null());
            let path = c["path"].as_str().unwrap();
            let slot: u32 = path
                .rsplit('[')
                .next()
                .unwrap()
                .split(']')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            let start = if name == "mixed-height-ai" {
                if c["height_u"] == 4 {
                    1 + 4 * slot
                } else {
                    17 + slot
                }
            } else if c["height_u"] == 4 {
                9 + 4 * slot
            } else {
                1 + slot
            };
            assert_eq!(f["device_rack_placements"][path]["start_u"], start);
            assert_eq!(f["device_rack_placements"][path]["height_u"], c["height_u"]);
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
