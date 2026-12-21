//! Exact service evidence must remain available after all authoring inputs are removed.
use fabric_engine::model_store::{self, Seal, MODEL_FILE, SEAL_FILE};
use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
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
fn complete_service_projects_reopen_without_authoring_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, resource_count, link_count, idle) in
        [("c-layout-machine", 2, 3, 2), ("hdd-stream", 12, 13, 0)]
    {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir_all(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{name}"));
        for file in ["design.v", "specifications.json", "constraints.tcl"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        fs::copy(
            root.join("libraries/devices/service_machines.v"),
            source.join("lib/services.v"),
        )
        .unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let validated: Value =
            serde_json::from_slice(&ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
                .arg("validate")
                .arg(source.join("design.v"))
                .args(["--format", "json"])
                .output()
                .unwrap()))
            .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
        let source_checks = validated["checks"].clone();
        let graph = dir.path().join("service.graph");
        ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("build")
            .arg(source.join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap());
        let (anchored_seal, saved_model) = crate::common::verified_model(&graph);
        crate::common::assert_source_anchor_rebuilds(&source.join("design.v"), &anchored_seal);
        let saved_fabric = saved_model.fabric().unwrap();
        let producer = saved_model.disclosures().unwrap();
        let (flat_graph, _flat_owner) = crate::common::flat_graph(&saved_fabric);
        let (oracle, _) = with_design_validation(
            DesignCheckInputs {
                fabric: &saved_fabric,
                producer: &producer,
            },
            flat_graph,
            Default::default(),
            |report| report.into_display_report(),
        )
        .unwrap();
        assert_eq!(source_checks, json!(oracle.checks()), "{name}");
        assert_eq!(oracle.checks().len(), 6);
        let (fabric, expected) = crate::common::inspect_sealed_fixture(&graph);
        let topology = &fabric["internal_topology"];
        assert_eq!(topology, &json!(saved_fabric.internal_topology));
        assert_eq!(topology["instances"].as_array().unwrap().len(), 2);
        for instance in topology["instances"].as_array().unwrap() {
            assert_eq!(
                instance["topology"]["resources"].as_array().unwrap().len(),
                resource_count
            );
            assert_eq!(
                instance["topology"]["links"].as_array().unwrap().len(),
                link_count
            );
        }
        assert_eq!(topology["fabric"]["resources"].as_array().unwrap().len(), 1);
        assert_eq!(topology["fabric"]["links"].as_array().unwrap().len(), 2);
        assert_eq!(topology["fabric"]["transits"].as_array().unwrap().len(), 1);
        fs::remove_dir_all(source).unwrap();
        let inspected: Value =
            serde_json::from_slice(&ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
                .env("COMPUTWIN_YOSYS", "/disabled/source-free-yosys")
                .arg("inspect")
                .arg(&graph)
                .output()
                .unwrap()))
            .unwrap();
        assert_eq!(inspected, expected);
        let validated: Value = serde_json::from_slice(&ok(validate_saved(&graph, None))).unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
        let unrelated = "verify.CableLengthFeasibility";
        reject_forged_network_checks(dir.path(), &graph, unrelated);
        assert_eq!(validated["checks"], source_checks);
        let checks = validated["checks"].as_array().unwrap();
        let partitions = checks
            .iter()
            .find(|row| row["check_name"] == "graph.no_partitions")
            .unwrap();
        assert_eq!(partitions["details"]["num_components"], 1);
        assert_eq!(
            partitions["details"]["components_without_endpoints_or_switches"],
            idle
        );

        let filtered: Value =
            serde_json::from_slice(&ok(validate_saved(&graph, Some(unrelated)))).unwrap();
        assert_eq!(filtered["checks"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["checks"][0]["check_name"], unrelated);
    }
}

fn validate_saved(graph: &Path, filter: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command
        .env("COMPUTWIN_YOSYS", "/disabled/source-free-yosys")
        .arg("validate")
        .arg(graph)
        .args(["--format", "json"]);
    if let Some(filter) = filter {
        command.args(["--checks", filter]);
    }
    command.output().unwrap()
}

fn reject_forged_network_checks(root: &Path, graph: &Path, unrelated: &str) {
    let seal = Seal::from_json(&fs::read(graph.join(SEAL_FILE)).unwrap()).unwrap();
    for name in [
        "graph.full_mesh_reachability",
        "graph.fabric_only_reachability",
        "graph.no_partitions",
        "graph.no_bridges",
    ] {
        let forged = root.join(name);
        fs::create_dir_all(forged.join("trust")).unwrap();
        let database = forged.join(MODEL_FILE);
        fs::copy(graph.join(MODEL_FILE), &database).unwrap();
        let db = rusqlite::Connection::open(&database).unwrap();
        let (position, result): (i64, String) = db
            .query_row(
                "select position,result from validation where json_extract(result,'$.check_name')=?",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let mut row: Value = serde_json::from_str(&result).unwrap();
        match name {
            "graph.no_partitions" => {
                let idle = &mut row["details"]["components_without_endpoints_or_switches"];
                *idle = json!(idle.as_u64().unwrap() + 1);
            }
            "graph.no_bridges" => {
                let attachments = &mut row["details"]["endpoint_attachment_cable_bridges"];
                *attachments = json!(attachments.as_u64().unwrap() + 1);
            }
            _ => row["message"] = json!("claimed reachability differs from the actual NIC paths"),
        }
        assert_eq!(
            db.execute(
                "update validation set result=? where position=?",
                rusqlite::params![row.to_string(), position],
            )
            .unwrap(),
            1
        );
        drop(db);
        let resealed = model_store::physical::seal(&database).unwrap();
        assert_ne!(resealed.model_id, seal.model_id);
        fs::write(forged.join(SEAL_FILE), resealed.to_json().unwrap()).unwrap();
        fs::copy(
            graph.join("trust/authority.json"),
            forged.join("trust/authority.json"),
        )
        .unwrap();
        for filter in [None, Some(unrelated)] {
            let output = validate_saved(&forged, filter);
            assert_eq!(output.status.code(), Some(1), "{name} {filter:?}");
            assert!(output.stdout.is_empty(), "{name} {filter:?}");
            let error = String::from_utf8(output.stderr).unwrap();
            assert!(
                error.contains(&format!("the stored report row {name}")),
                "{name} {filter:?}: {error}"
            );
        }
    }
}

#[test]
fn a_resealed_duplicate_cpu_component_is_rejected_as_a_semantic_error() {
    use fabric_model::connector_geometry::CheckedConnectorCatalog;
    use fabric_trust::{validate_fabricdef_root, FabricDefRootSource};

    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/c-layout-machine/design.v");
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("c_layout.graph");
    ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(&source)
        .arg("--require-checked")
        .arg("-o")
        .arg(&archive)
        .output()
        .unwrap());

    let catalog = CheckedConnectorCatalog::select_builtin().unwrap();
    let (_, clean_stored) = crate::common::verified_model(&archive);
    let clean_fabric = clean_stored.fabric().unwrap();
    validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &catalog,
        fabric_model::Unverified::new(&clean_fabric, fabric_trust::trust_provenance("test")),
    )
    .unwrap();

    let database = archive.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&database).unwrap();
    let (term, key, raw): (i64, String, String) = db
        .query_row(
            "select term,key,value from physical_fact where collection='internal_topology.instances' limit 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    let mut owner: Value = serde_json::from_str(&raw).unwrap();
    let components = owner["topology"]["components"].as_array_mut().unwrap();
    assert_eq!(
        components
            .iter()
            .filter(|component| component["id"] == "cpu")
            .count(),
        1
    );
    let duplicate = components
        .iter()
        .find(|component| component["id"] == "cpu")
        .unwrap()
        .clone();
    components.push(duplicate);
    assert_eq!(
        db.execute(
            "update physical_fact set value=? where term=? and collection='internal_topology.instances' and key=?",
            rusqlite::params![owner.to_string(), term, key],
        )
        .unwrap(),
        1
    );
    drop(db);
    let resealed = model_store::physical::seal(&database).unwrap();
    fs::write(archive.join(SEAL_FILE), resealed.to_json().unwrap()).unwrap();

    let stored = model_store::read_sealed(&database, &resealed).unwrap();
    let forged_fabric = stored.fabric().unwrap();
    let error = validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &catalog,
        fabric_model::Unverified::new(&forged_fabric, fabric_trust::trust_provenance("test")),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("internal topology components: empty or duplicate identity 'cpu'"),
        "{error}"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(&archive)
        .arg("--require-checked")
        .env("COMPUTWIN_YOSYS", "/nonexistent/retired-yosys")
        .output()
        .unwrap();
    assert!(!output.status.success());
}
