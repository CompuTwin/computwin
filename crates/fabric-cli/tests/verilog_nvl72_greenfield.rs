//! Full configured greenfield inventory survives removal of authoring inputs.
use fabric_engine::model_store::{self, Seal};
use serde_json::{json, Value};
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
fn check_saved_switch_attachment(graph: &Path, sqlite: &Path, flat: &fabric_model::FabricDef) {
    let switch = "DC/HALL/leaf_row/planes[0]/plane/racks[0]/rack/leaf/p57";
    let nic = "DC/HALL/rows[1]/row/racks[3]/rack/computers[16]/unit/nic1";
    let mut links = flat.connections.iter().filter(|c| {
        (c.src_path == switch && c.dst_path == nic) || (c.dst_path == switch && c.src_path == nic)
    });
    let link = links.next().expect("the independently compiled attachment");
    assert!(links.next().is_none());
    assert_eq!(
        link.length_nm.map(|length| length.nm()),
        Some(12_000_000_000)
    );
    assert_eq!(link.segment_cable_ids.len(), 3);
    for (model, from, to) in [(graph, switch, nic), (sqlite, nic, switch)] {
        let mut segments = link.segment_cable_ids.clone();
        if link.src_path != from {
            segments.reverse();
        }
        let output = cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .arg("trace")
            .arg(model)
            .args(["--from", from, "--to", to, "--verbose"])
            .output()
            .unwrap();
        let stages = String::from_utf8_lossy(&output.stderr);
        assert!(
            stages.contains("stage_timing trace_nearby_switch_port "),
            "{stages}"
        );
        let trace = String::from_utf8(ok(output)).unwrap();
        assert!(
            trace.contains("Logical hops: 1 (1 cable segments, 0 internal hops)"),
            "{trace}"
        );
        assert!(trace.contains("Cable length: 12 m"), "{trace}");
        assert!(
            trace.contains(&format!("cable={} ", segments.join(" -> "))),
            "{trace}"
        );
    }
}

#[test]
fn full_greenfield_machine_survives_authoring_removal() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let original = root.join("examples/designs/nvl72-greenfield-fill");
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl", "specifications.json"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for (from, to) in [
        ("libraries/devices/nvl72_greenfield.v", "greenfield.v"),
        ("libraries/topologies/full_bipartite.v", "full_bipartite.v"),
        ("libraries/topologies/rotating_tier.v", "rotating_tier.v"),
    ] {
        fs::copy(root.join(from), source.join("lib").join(to)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let design = source.join("design.v");
    let manifest_path = source.join("design.json");
    let (archive, _archive_seal, archive_stored) = crate::common::build_physical_archive(&design);
    let expected_doc = crate::common::physical_archive_document(&archive_stored);
    crate::common::assert_physical_archive_matches_document(&manifest_path, &expected_doc);
    {
        let forged_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(forged_dir.path().join("trust")).unwrap();
        let forged_db_path = forged_dir.path().join(model_store::MODEL_FILE);
        fs::copy(
            archive.path().join(model_store::MODEL_FILE),
            &forged_db_path,
        )
        .unwrap();
        let db = rusqlite::Connection::open(&forged_db_path).unwrap();
        let changed = db
            .execute(
                "update physical_fact set value = json_set(value, '$.role', 'power')
                 where collection = 'rack_equipment' and json_extract(value, '$.role') = 'cooling'",
                [],
            )
            .unwrap();
        assert!(changed > 0);
        drop(db);
        let forged_seal = model_store::physical::seal(&forged_db_path).unwrap();
        fs::write(
            forged_dir.path().join(model_store::SEAL_FILE),
            forged_seal.to_json().unwrap(),
        )
        .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let error = model_store::physical::rebuild_matching(
            &manifest_path,
            scratch.path(),
            Default::default(),
            &forged_seal,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("not built from these sources"),
            "{error:#}"
        );
    }
    let flat = archive_stored.fabric().unwrap();
    let validated: Value = serde_json::from_slice(&ok(cli()
        .arg("validate")
        .arg(source.join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(validated["passed"], true);
    assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
    let graph = dir.path().join("greenfield.graph");
    ok(cli()
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let expected_inspect = ok(cli().arg("inspect").arg(&design).output().unwrap());
    let inspected = ok(cli().arg("inspect").arg(&graph).output().unwrap());
    assert!(
        inspected == expected_inspect,
        "source and built inspection differ"
    );
    let model: Value = serde_json::from_slice(&expected_inspect).unwrap();
    assert!(model["graph"].is_null());
    fs::remove_dir_all(source).unwrap();

    let sqlite = graph.join("model.sqlite");
    check_saved_switch_attachment(&graph, &sqlite, &flat);
    let seal = Seal::from_json(&fs::read(graph.join("trust/model.sqlite.json")).unwrap()).unwrap();
    assert!(seal.graph.is_none());
    let saved = model_store::read_sealed(&sqlite, &seal).unwrap();

    let f = serde_json::to_value(saved.fabric().unwrap()).unwrap();
    let expected = serde_json::to_value(flat).unwrap();
    assert_eq!(
        f.as_object().unwrap().len(),
        expected.as_object().unwrap().len()
    );
    for (key, value) in expected.as_object().unwrap() {
        assert!(f.get(key) == Some(value), "flat inventory differs at {key}");
    }
    for (field, count) in [
        ("computes", 144),
        ("switches", 104),
        ("racks", 40),
        ("panels", 28),
        ("connections", 2312),
        ("transceivers", 2624),
        ("connectors", 9232),
        ("rack_equipment", 72),
    ] {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    for c in f["computes"].as_array().unwrap() {
        assert_eq!(c["num_nics"], 8);
        assert_eq!(c["num_nvlink_ports"], 72);
        assert_eq!(c["height_u"], 1);
        assert!(c["ports"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["direction"] == "Up"));
        assert!(c["nvlink_ports"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["direction"] == "Fabric"));
    }
    let equipment = f["rack_equipment"].as_array().unwrap();
    assert_eq!(
        equipment.iter().filter(|e| e["role"] == "cooling").count(),
        8
    );
    assert_eq!(
        equipment.iter().filter(|e| e["role"] == "power").count(),
        64
    );
    for item in equipment {
        let path = item["path"].as_str().unwrap();
        let placement = &f["device_rack_placements"][path];
        assert_eq!(placement["rack_path"], item["rack_path"]);
        assert_eq!(placement["height_u"], item["height_u"]);
        assert!(item["part"].is_null());
        if item["role"] == "cooling" {
            assert_eq!(placement["start_u"], 18);
            assert_eq!(item["height_u"], 2);
        } else {
            assert!((9..=16).contains(&placement["start_u"].as_u64().unwrap()));
            assert_eq!(item["height_u"], 1);
        }
    }
    assert_eq!(f["device_rack_placements"].as_object().unwrap().len(), 348);
    for optic in f["transceivers"].as_array().unwrap() {
        assert_eq!(optic["capacity_bps"], 800_000_000_000u64);
        assert_eq!(optic["form_factor"], "OSFP-XD");
    }
    let topology = &f["internal_topology"];
    assert_eq!(topology["instances"].as_array().unwrap().len(), 144);
    assert_eq!(topology["logical_links"].as_array().unwrap().len(), 10368);
    for instance in topology["instances"].as_array().unwrap() {
        assert_eq!(
            instance["topology"]["components"].as_array().unwrap().len(),
            4
        );
    }
    for link in topology["logical_links"].as_array().unwrap() {
        assert_eq!(link["physical_intent"]["cable_length_mm"], 1000);
        assert!(link["mode"]["rate_bps"].is_null() && link["mode"]["lanes"].is_null());
    }
    let inspected = ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap());
    assert!(inspected == expected_inspect, "detached inspection differs");
    let reopened: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("validate")
        .arg(&graph)
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(reopened["checks"], validated["checks"]);
    assert_eq!(reopened["passed"], true);
    assert_eq!(reopened["authority"]["evidence_level"], "diagnostic_only");
}
