//! RT-ARCH-105: an authored multi-ended cable harness survives validate, build,
//! source-free reopen and construction-artifact egress as one assembly.
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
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

fn project() -> tempfile::TempDir {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/cable-harness");
    let directory = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(file), directory.path().join(file)).unwrap();
    }
    directory
}

/// These fixture fields contain no quotes or commas, so a plain split is exact.
fn csv_rows(path: &Path) -> Vec<Vec<String>> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| {
            assert!(!line.contains('"'), "unexpected quoted CSV field: {line}");
            line.split(',').map(String::from).collect()
        })
        .collect()
}

#[test]
fn harness_builds_reopens_and_egresses_one_assembly() {
    let directory = project();
    let design = directory.path().join("design.v");
    let report: Value = serde_json::from_slice(&ok(cli()
        .arg("validate")
        .arg(&design)
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(report["passed"], true, "{report:#}");

    let graph = directory.path().join("harness.graph");
    ok(cli()
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let (fabric, built) = crate::common::inspect_sealed_fixture(&graph);
    let assemblies = fabric["cable_assemblies"].as_array().unwrap();
    assert_eq!(assemblies.len(), 1);
    assert_eq!(assemblies[0]["id"], "harness");
    assert_eq!(fabric["connections"].as_array().unwrap().len(), 4);
    assert!(fabric["connectors"]
        .as_array()
        .is_none_or(|connectors| connectors.is_empty()));

    // Source-free reopen of the persisted model keeps the same assembly.
    for file in ["design.v", "design.json", "devices.json"] {
        fs::remove_file(directory.path().join(file)).unwrap();
    }
    let inspected: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/disabled/elaborator")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(inspected, built);
    let (reopened, _) = crate::common::inspect_sealed_fixture(&graph);
    assert_eq!(reopened["cable_assemblies"], fabric["cable_assemblies"]);
}

#[test]
fn harness_connections_session_and_relation_export_include_the_assembly() {
    let directory = project();
    let graph = directory.path().join("harness.graph");
    ok(cli()
        .arg("build")
        .arg(directory.path().join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let (fabric, _) = crate::common::inspect_sealed_fixture(&graph);
    let bound = fabric["cable_assemblies"][0]["terminals"][0]["termination"]["bind_port"]
        .as_str()
        .unwrap()
        .to_owned();
    for file in ["design.v", "design.json", "devices.json"] {
        fs::remove_file(directory.path().join(file)).unwrap();
    }
    let assemblies = |reply: &Value| -> Vec<Value> {
        reply["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["kind"] == "cable_assembly")
            .map(|item| {
                // Evidence names each process's own scratch artifact.
                let mut item = item.clone();
                item.as_object_mut().unwrap().remove("evidence");
                item
            })
            .collect()
    };
    let query = |entity: Value| -> Value {
        let arguments =
            serde_json::json!({"entity":entity,"direction":"both","page_size":100}).to_string();
        serde_json::from_slice(&ok(cli()
            .args(["target", "query"])
            .arg(&graph)
            .args([
                "--operation",
                "connections",
                "--arguments",
                &arguments,
                "--json",
            ])
            .output()
            .unwrap()))
        .unwrap()
    };
    let on_assembly = query(serde_json::json!({"kind":"cable","id":"harness"}));
    let items = assemblies(&on_assembly);
    assert_eq!(items.len(), 1, "{on_assembly}");
    assert_eq!(items[0]["id"], "harness");
    // The bound port of the common terminal also sees the assembly.
    let port = items[0]["terminals"][0]["bind_port"].clone();
    assert_eq!(port["path"], bound.as_str());
    assert_eq!(assemblies(&query(port)), items);

    // A session connections query returns the same item.
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(&graph)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = std::io::BufReader::new(child.stdout.take().unwrap());
    use std::io::{BufRead, Write};
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let request = serde_json::json!({"protocol_version":1,"id":1,"operation":"connections",
        "arguments":{"contract_version":fabric_dev_context::contract::CONTRACT_VERSION,
            "snapshot":ready["target"]["snapshot"],"entity":{"kind":"cable","id":"harness"},"direction":"both"}});
    writeln!(input, "{request}").unwrap();
    writeln!(
        input,
        r#"{{"protocol_version":1,"id":2,"operation":"close"}}"#
    )
    .unwrap();
    drop(input);
    line.clear();
    output.read_line(&mut line).unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(assemblies(&reply["result"]), items, "{reply}");
    assert!(child.wait().unwrap().success());

    let destination = directory.path().join("relations.jsonl");
    ok(cli()
        .args(["target", "export"])
        .arg(&graph)
        .args(["--kind", "relation", "--output"])
        .arg(&destination)
        .output()
        .unwrap());
    let exported: Vec<Value> = fs::read_to_string(&destination)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &Value| row["kind"] == "cable_assembly")
        .collect();
    assert_eq!(exported.len(), 1);
    let mut exported_assembly = exported[0].clone();
    let evidence = exported_assembly
        .as_object_mut()
        .unwrap()
        .remove("evidence")
        .unwrap();
    assert_eq!(exported_assembly, items[0]);
    let bytes = fs::read(directory.path().join("relations.jsonl.evidence.sqlite")).unwrap();
    assert_eq!(bytes, fs::read(graph.join("model.sqlite")).unwrap());
    use sha2::Digest;
    let source = &evidence["source_refs"][0];
    assert_eq!(
        source["sha256"],
        format!("sha256:{:x}", sha2::Sha256::digest(&bytes))
    );
    assert_eq!(source["evidence"], "materialized");
}

#[test]
fn harness_artifacts_count_one_bom_unit_and_schedule_every_terminal() {
    let directory = project();
    let (_archive, _seal, stored) =
        crate::common::build_physical_archive(&directory.path().join("design.v"));
    let fabric = stored.fabric().unwrap();
    let view = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    let trusted = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::verilog_cable_assemblies::checked_connector_catalog(),
        fabric_model::Unverified::new(
            fabric,
            fabric_model::Provenance::with_source("rt-arch-105 test", "native harness"),
        ),
    )
    .expect("valid FabricDef root");
    let view = fabric_trust::validate_materialized_view(
        &trusted,
        fabric_model::Unverified::new(
            view,
            fabric_model::Provenance::with_source("rt-arch-105 test", "native harness view"),
        ),
    )
    .expect("validated materialized view");
    let output = tempfile::tempdir().unwrap();
    let paths = fabric_artifacts::generate_artifacts(
        &view,
        None,
        output.path(),
        &fabric_artifacts::ArtifactOptions {
            cable_schedule: true,
            bom: true,
            labels: false,
            face_sheets: false,
            work_orders: false,
        },
    )
    .unwrap();
    assert!(paths
        .iter()
        .any(|p| p.ends_with("cable_assembly_schedule.csv")));

    let schedule = csv_rows(&output.path().join("cable_assembly_schedule.csv"));
    assert_eq!(schedule.len(), 6, "header plus five terminals");
    assert_eq!(
        schedule[1],
        [
            "harness",
            "FIXTURE-HARNESS-1",
            "3",
            "a",
            "common",
            "Mpo8",
            "8",
            "mated",
            "leaf",
            "leaf/l0",
            "8"
        ]
    );
    for j in 0..4 {
        let row = &schedule[j + 2];
        assert_eq!(row[0], "harness");
        assert_eq!(row[3], format!("b{j}"));
        assert_eq!(row[4], "branch");
        assert_eq!(row[8], format!("hosts[{j}]/server"));
        assert_eq!(row[9], format!("hosts[{j}]/server/nic0"));
        assert_eq!(row[10], "2");
    }
    // The cable schedule lists each mated leg as a port-to-port row (so a
    // cut-sheet built from it observes the legs), named after its assembly;
    // the harness itself stays one assembly in the BOM below.
    let legs = csv_rows(&output.path().join("cable_schedule.csv"));
    assert_eq!(legs.len(), 5, "header plus four legs: {legs:?}");
    for j in 0..4 {
        let row = &legs[j + 1];
        assert_eq!(row[0], format!("harness#a.{j}-b{j}.0"));
        assert_eq!(
            row[1..5],
            [
                "leaf".to_owned(),
                format!("leaf/l{j}"),
                format!("hosts[{j}]/server"),
                format!("hosts[{j}]/server/nic0")
            ]
        );
        assert_eq!(row[5..10], ["LcDuplex", "LcDuplex", "2", "3", "fiber"]);
    }

    let bom = crate::common::csv_maps(&output.path().join("bom.csv"));
    let assembly_rows: Vec<_> = bom
        .iter()
        .filter(|r| r["category"] == "cable_assembly")
        .collect();
    assert_eq!(assembly_rows.len(), 1, "{bom:?}");
    assert_eq!(assembly_rows[0]["part_number"], "FIXTURE-HARNESS-1");
    assert_eq!(
        assembly_rows[0]["quantity"], "1",
        "one unit, not one per leg"
    );
    assert!(bom.iter().all(|r| r["category"] != "cable"), "{bom:?}");

    let materialized =
        crate::common::csv_maps(&output.path().join("validated_materialized_bom.csv"));
    let rows: Vec<_> = materialized
        .iter()
        .filter(|r| r["category"] == "cable_assembly")
        .collect();
    assert_eq!(rows.len(), 1, "{materialized:?}");
    assert_eq!(rows[0]["part_status"], "bound");
    assert_eq!(rows[0]["part_number"], "FIXTURE-HARNESS-1");
    assert_eq!(rows[0]["quantity"], "1");
    assert!(!rows[0]["component"].is_empty());
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}

/// RT-ARCH-1000: a plug that populates one lane of a two-lane header is one assembly in
/// everything the product writes: its schedule lists the plug and the branch, the cable schedule
/// has one row (the populated lane) and none for the empty lane, the BOM one unit.
#[test]
fn a_partial_plug_is_one_assembly_with_one_leg_and_no_row_for_an_empty_lane() {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/partial-plug");
    let directory = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(file), directory.path().join(file)).unwrap();
    }
    let (_archive, _seal, stored) =
        crate::common::build_physical_archive(&directory.path().join("design.v"));
    let fabric = stored.fabric().unwrap();
    let view = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    let catalog = fabric.checked_connector_catalog().unwrap();
    let trusted = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &catalog,
        fabric_model::Unverified::new(
            fabric,
            fabric_model::Provenance::with_source("rt-arch-1000 test", "partial plug"),
        ),
    )
    .expect("valid FabricDef root");
    let view = fabric_trust::validate_materialized_view(
        &trusted,
        fabric_model::Unverified::new(
            view,
            fabric_model::Provenance::with_source("rt-arch-1000 test", "partial plug view"),
        ),
    )
    .expect("validated materialized view");
    let output = tempfile::tempdir().unwrap();
    fabric_artifacts::generate_artifacts(
        &view,
        None,
        output.path(),
        &fabric_artifacts::ArtifactOptions {
            cable_schedule: true,
            bom: true,
            labels: false,
            face_sheets: false,
            work_orders: false,
        },
    )
    .unwrap();
    let schedule = csv_rows(&output.path().join("cable_assembly_schedule.csv"));
    assert_eq!(schedule.len(), 3, "header plus two terminals: {schedule:?}");
    assert_eq!(schedule[1][3..8], ["a", "common", "Hdr2", "6", "mated"]);
    assert_eq!(schedule[2][3..8], ["b", "branch", "Hdr1", "3", "mated"]);
    // One populated leg, from the header's lane 1; lane 0 has no row.
    let legs = csv_rows(&output.path().join("cable_schedule.csv"));
    assert_eq!(legs.len(), 2, "header plus one leg: {legs:?}");
    assert_eq!(legs[1][2], "spine/l1", "{legs:?}");
    assert_eq!(legs[1][4], "mgmt/l0", "{legs:?}");
    let bom = crate::common::csv_maps(&output.path().join("bom.csv"));
    let assemblies: Vec<_> = bom
        .iter()
        .filter(|r| r["category"] == "cable_assembly")
        .collect();
    assert_eq!(assemblies.len(), 1, "{bom:?}");
    assert_eq!(assemblies[0]["quantity"], "1");
    assert!(bom.iter().all(|r| r["category"] != "cable"), "{bom:?}");
}

/// RT-ARCH-741: a harness whose common face is a lane group on a carrier that wires its lanes
/// to two devices is one assembly in everything the product writes, and one failure unit.
#[test]
fn carrier_face_harness_is_one_assembly_in_the_artifacts_and_one_failure_unit() {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/carrier-face");
    let directory = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(file), directory.path().join(file)).unwrap();
    }
    let (_archive, _seal, stored) =
        crate::common::build_physical_archive(&directory.path().join("design.v"));
    let fabric = stored.fabric().unwrap();
    let view = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    let trusted = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::verilog_cable_assemblies::checked_connector_catalog(),
        fabric_model::Unverified::new(
            fabric,
            fabric_model::Provenance::with_source("rt-arch-741 test", "carrier face"),
        ),
    )
    .expect("valid FabricDef root");
    let view = fabric_trust::validate_materialized_view(
        &trusted,
        fabric_model::Unverified::new(
            view,
            fabric_model::Provenance::with_source("rt-arch-741 test", "carrier face view"),
        ),
    )
    .expect("validated materialized view");
    let output = tempfile::tempdir().unwrap();
    fabric_artifacts::generate_artifacts(
        &view,
        None,
        output.path(),
        &fabric_artifacts::ArtifactOptions {
            cable_schedule: true,
            bom: true,
            labels: false,
            face_sheets: false,
            work_orders: false,
        },
    )
    .unwrap();
    // One assembly: its common row, then the two branch rows. The common end is the carrier's own
    // face (port `c0/carrier/t0`); its device is the terminal's owner by the one rule (the
    // component's hierarchy node, else the instance owner: a carrier board is no node, so `c0`).
    let schedule = csv_rows(&output.path().join("cable_assembly_schedule.csv"));
    assert_eq!(
        schedule.len(),
        4,
        "header plus three terminals: {schedule:?}"
    );
    assert_eq!(
        schedule[1],
        [
            "c0/harness",
            "FIXTURE-MPO16-2XMPO8",
            "5",
            "a",
            "common",
            "Mpo16",
            "16",
            "mated",
            "c0",
            "c0/carrier/t0",
            "16"
        ]
    );
    // The eight legs are port-to-port rows of that one assembly, ending on the devices' ports.
    let legs = csv_rows(&output.path().join("cable_schedule.csv"));
    assert_eq!(legs.len(), 9, "header plus eight legs: {legs:?}");
    for j in 0..8 {
        assert_eq!(
            legs[j + 1][2],
            format!("c0/carrier/h{}/n{}", j / 4, j % 4),
            "{legs:?}"
        );
    }
    let bom = crate::common::csv_maps(&output.path().join("bom.csv"));
    let assemblies: Vec<_> = bom
        .iter()
        .filter(|r| r["category"] == "cable_assembly")
        .collect();
    assert_eq!(assemblies.len(), 1, "{bom:?}");
    assert_eq!(assemblies[0]["quantity"], "1");
    assert!(bom.iter().all(|r| r["category"] != "cable"), "{bom:?}");
    // Failing the one assembly takes every leg: the graph splits into three components.
    let graph = directory.path().join("carrier.graph");
    ok(cli()
        .arg("build")
        .arg(directory.path().join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let report = String::from_utf8(ok(cli()
        .arg("simulate")
        .arg(&graph)
        .args(["--fail-cable", "c0/harness", "-v"])
        .output()
        .unwrap()))
    .unwrap();
    assert!(
        report.contains("Global graph components before: 1"),
        "{report}"
    );
    assert!(
        report.contains("Global graph components after: 3"),
        "{report}"
    );
}

/// RT-ARCH-741: an assembly leg bound at a storage part's terminal is served by the target
/// queries. The terminal is an internal port, which carries no `path`; the query contract takes it
/// as the port at its authored path when its component's path and port name give that path.
#[test]
fn target_queries_serve_an_assembly_whose_legs_end_on_storage_terminals() {
    let directory = project();
    let devices = directory.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&devices).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        if component["id"] == "fixture.server100.v1" {
            component["kind"] = "storage_device".into();
            component["facts"] = serde_json::json!({});
            component["terminals"][0]
                .as_object_mut()
                .unwrap()
                .remove("logical_index");
        }
    }
    fs::write(&devices, specs.to_string()).unwrap();
    let graph = directory.path().join("storage.graph");
    ok(cli()
        .arg("build")
        .arg(directory.path().join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    assert!(graph.join("model.sqlite").is_file());
    assert!(graph.join("trust/model.sqlite.json").is_file());
    let (anchored_seal, saved_model) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(
        &directory.path().join("design.v"),
        &anchored_seal,
    );
    let flat = saved_model.fabric().unwrap();
    for name in ["design.v", "design.json", "devices.json"] {
        fs::remove_file(directory.path().join(name)).unwrap();
    }
    let arguments = serde_json::json!({"entity":{"kind":"cable","id":"harness"},
                                       "direction":"both","page_size":100})
    .to_string();
    let reply: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .args(["target", "query"])
        .arg(&graph)
        .args([
            "--operation",
            "connections",
            "--arguments",
            &arguments,
            "--json",
        ])
        .output()
        .unwrap()))
    .unwrap();
    let assembly = reply["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "cable_assembly")
        .unwrap_or_else(|| panic!("the assembly is served: {reply}"));
    let terminals = assembly["terminals"].as_array().unwrap();
    assert_eq!(terminals.len(), 5);
    let flat_assembly = &flat.cable_assemblies[0];
    assert_eq!(flat.cable_assemblies.len(), 1);
    assert_eq!(assembly["id"], flat_assembly.id.as_str());
    let mut internal = Vec::new();
    for (terminal, oracle) in terminals.iter().zip(&flat_assembly.terminals) {
        use fabric_model::cable_assembly::AssemblyTermination;
        let AssemblyTermination::Mated {
            bind_port,
            lane_ports,
        } = &oracle.termination
        else {
            panic!("the flat fixture has five mated terminals")
        };
        assert_eq!(terminal["id"], oracle.id.as_str());
        assert_eq!(terminal["bind_port_path"], bind_port.as_str());
        assert_eq!(terminal["lane_port_paths"], serde_json::json!(lane_ports));
        let port = &terminal["bind_port"];
        if port["kind"] == "internal_port" {
            internal.push(bind_port.clone());
            assert_eq!(
                terminal["bind_port_path"],
                format!(
                    "{}/{}",
                    fabric_model::internal_graph::component_path(
                        port["owner_path"].as_str().unwrap(),
                        port["component_id"].as_str().unwrap()
                    ),
                    port["port"].as_str().unwrap()
                )
                .as_str(),
                "{terminal}"
            );
        }
    }
    assert_eq!(
        internal,
        (0..4)
            .map(|index| format!("hosts[{index}]/server/nic0"))
            .collect::<Vec<_>>()
    );
}

/// RT-ARCH-956: the target queries serve a common end bound at a carrier's face. The face is a
/// terminal of the carrier (an internal port), the eight lane ports stay the fabric ports of the
/// devices they reach, and a query of the face finds the assembly. Expected paths come from the
/// fixture's structure: a carrier of two four-port boards, lane `j` on port `n{j % 4}` of `h{j / 4}`.
#[test]
fn carrier_face_harness_is_served_by_the_target_queries() {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/carrier-face");
    let directory = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(file), directory.path().join(file)).unwrap();
    }
    let graph = directory.path().join("carrier.graph");
    ok(cli()
        .arg("build")
        .arg(directory.path().join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let (anchored_seal, _) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(
        &directory.path().join("design.v"),
        &anchored_seal,
    );
    let sqlite_target = graph.join("model.sqlite");

    let query = |model: &Path, entity: &Value| -> Value {
        let arguments =
            serde_json::json!({"entity":entity,"direction":"both","page_size":100}).to_string();
        serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/does/not/exist")
            .args(["target", "query"])
            .arg(model)
            .args([
                "--operation",
                "connections",
                "--arguments",
                &arguments,
                "--json",
            ])
            .output()
            .unwrap()))
        .unwrap()
    };
    for file in ["design.v", "design.json", "devices.json"] {
        fs::remove_file(directory.path().join(file)).unwrap();
    }
    let assemblies = |reply: &Value| -> Vec<Value> {
        reply["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["kind"] == "cable_assembly")
            .map(|item| {
                let mut item = item.clone();
                item.as_object_mut().unwrap().remove("evidence");
                item
            })
            .collect()
    };
    let cable = serde_json::json!({"kind":"cable","id":"c0/harness"});
    let reply = query(&graph, &cable);
    let items = assemblies(&reply);
    assert_eq!(items.len(), 1, "{reply}");
    let common = &items[0]["terminals"][0];
    assert_eq!(common["role"], "common");
    assert_eq!(common["bind_port_path"], "c0/carrier/t0", "{common}");
    assert_eq!(
        common["bind_port"],
        serde_json::json!({"kind":"internal_port","owner_path":"c0",
                           "component_id":"carrier","port":"t0"}),
        "{common}"
    );
    let lanes: Vec<String> = (0..8)
        .map(|j| format!("c0/carrier/h{}/n{}", j / 4, j % 4))
        .collect();
    assert_eq!(common["lane_port_paths"], serde_json::json!(lanes));
    for (lane, path) in common["lane_ports"].as_array().unwrap().iter().zip(&lanes) {
        assert_eq!(lane["kind"], "fabric_port", "{lane}");
        assert_eq!(lane["path"], path.as_str(), "{lane}");
    }
    let component =
        serde_json::json!({"kind":"internal_component","owner_path":"c0","component_id":"carrier"});
    for entity in [&cable, &common["bind_port"], &component] {
        let expected = assemblies(&query(&sqlite_target, entity));
        assert_eq!(expected, items, "independent assembly at {entity}");
        assert_eq!(assemblies(&query(&graph, entity)), expected, "{entity}");
    }
    let other_port = serde_json::json!({
        "kind":"fabric_port","device_path":"c0/carrier/h0","bank":"ports","path":"c0/carrier/h0/x"
    });
    for model in [&sqlite_target, &graph] {
        assert!(assemblies(&query(model, &other_port)).is_empty());
    }
}

/// RT-ARCH-741: the four servers of the harness fixture are storage devices, which no computer or
/// switch exports; the assembly keeps its schedule rows for them.
#[test]
fn harness_on_storage_devices_keeps_its_schedule_rows() {
    let directory = project();
    let devices = directory.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&devices).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        if component["id"] == "fixture.server100.v1" {
            component["kind"] = "storage_device".into();
            component["facts"] = serde_json::json!({});
            component["terminals"][0]
                .as_object_mut()
                .unwrap()
                .remove("logical_index");
        }
    }
    fs::write(&devices, specs.to_string()).unwrap();
    let (_archive, _seal, stored) =
        crate::common::build_physical_archive(&directory.path().join("design.v"));
    let fabric = stored.fabric().unwrap();
    let view = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    let trusted = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::verilog_cable_assemblies::checked_connector_catalog(),
        fabric_model::Unverified::new(
            fabric,
            fabric_model::Provenance::with_source("rt-arch-741 test", "storage legs"),
        ),
    )
    .expect("valid FabricDef root");
    let view = fabric_trust::validate_materialized_view(
        &trusted,
        fabric_model::Unverified::new(
            view,
            fabric_model::Provenance::with_source("rt-arch-741 test", "storage legs view"),
        ),
    )
    .expect("validated materialized view");
    let output = tempfile::tempdir().unwrap();
    fabric_artifacts::generate_artifacts(
        &view,
        None,
        output.path(),
        &fabric_artifacts::ArtifactOptions {
            cable_schedule: true,
            bom: true,
            labels: false,
            face_sheets: false,
            work_orders: false,
        },
    )
    .unwrap();
    let schedule = csv_rows(&output.path().join("cable_assembly_schedule.csv"));
    assert_eq!(
        schedule.len(),
        6,
        "header plus five terminals: {schedule:?}"
    );
    for j in 0..4 {
        assert_eq!(schedule[j + 2][9], format!("hosts[{j}]/server/nic0"));
    }
}
