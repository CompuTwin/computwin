//! Package counts survive the engine boundary without manufacturing core identities.
use crate::support;
use fabric_dev_context::{service::Cancellation, target_session::TargetSession};
use fabric_engine::model_store::{physical, SEAL_FILE};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;

fn write_fixture(dir: &std::path::Path, vendor_override: Option<&str>) {
    let root = support::workspace();
    fs::write(
        dir.join("design.v"),
        r#"
(* blackbox, rt_spec="nvidia.gb200.grace_cpu.v1" *) module grace; endmodule
(* blackbox, rt_spec="unknown.cpu.v1" *) module unknown_cpu; endmodule
(* rt_spec="fixture.host.v1" *) module host;
  grace known();
  unknown_cpu unknown();
endmodule
module design; host machine(); endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.join("specifications.json"),
        json!({
            "format":"computwin.specifications.v1", "components":[
                {"id":"fixture.host.v1","revision":"1","kind":"computer",
                 "source":{"title":"Count projection fixture","reference":"test","revision":"1"}},
                {"id":"unknown.cpu.v1","revision":"1","kind":"cpu",
                 "source":{"title":"Unknown CPU fixture","reference":"test","revision":"1"}}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let mut vendor: Value =
        serde_json::from_slice(&fs::read(root.join("specifications/nvidia/nvl72.json")).unwrap())
            .unwrap();
    if let Some(reference) = vendor_override {
        for component in vendor["components"].as_array_mut().unwrap() {
            if component["id"] == "nvidia.gb200.grace_cpu.v1" {
                component["source"]["reference"] = json!(reference);
            }
        }
    }
    fs::write(
        dir.join("vendor.json"),
        serde_json::to_vec_pretty(&vendor).unwrap(),
    )
    .unwrap();
    fs::write(
        dir.join("design.json"),
        json!({
            "format":"computwin.design.v1","top":"design",
            "sources":["design.v"],"specifications":["specifications.json","vendor.json"]
        })
        .to_string(),
    )
    .unwrap();
}

#[test]
fn cpu_package_counts_survive_source_free_client_inspection_without_core_invention() {
    let authored = tempfile::tempdir().unwrap();
    write_fixture(authored.path(), None);

    let output = tempfile::tempdir().unwrap();
    let source = support::compile_project(&authored.path().join("design.v"), output.path());
    authored.close().unwrap();

    let (_, db) = physical::open_archive(output.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    let specifications = &tables.component_specifications;
    let fabric = stored.fabric().unwrap();
    let topology = &fabric.internal_topology.as_ref().unwrap().instances[0].topology;
    assert_eq!(
        topology.components.len(),
        2,
        "a package count creates no individual cores"
    );
    assert!(topology.configured_numa.is_none());
    let known = topology
        .components
        .iter()
        .find(|c| c.id == "known")
        .unwrap();
    assert_eq!(serde_json::to_value(known).unwrap()["core_count"], 72);
    drop(db);

    let options = support::options(output.path());
    let target = TargetSession::open(&source, &options).unwrap();
    let snapshot_fingerprint = target.snapshot_handle().unwrap().fingerprint.to_string();
    let deps = support::session_query(&target, "dependencies", json!({})).unwrap();
    assert_eq!(
        deps["items"].as_array().unwrap().len(),
        2,
        "clients need only model and integrity companion"
    );

    let brief = target.programming_brief(Cancellation::default()).unwrap();
    let groups = brief["hardware_groups"].as_array().unwrap();
    let known_group = groups
        .iter()
        .find(|g| g["specification"]["id"] == "nvidia.gb200.grace_cpu.v1")
        .unwrap();
    assert_eq!(known_group["specification"]["state"], "known");
    assert_eq!(known_group["facts"]["core_count"], 72);
    assert_eq!(known_group["count"], 1);
    assert!(known_group["example"]["source_refs"]
        .as_array()
        .is_some_and(|v| !v.is_empty()));
    let unknown_group = groups
        .iter()
        .find(|g| g["specification"]["id"] == "unknown.cpu.v1")
        .unwrap();
    assert!(unknown_group["facts"]["core_count"].is_null());
    assert_eq!(brief["runtime"]["state"], "unknown");

    let model_digest = support::file_digest(&source);
    for (component, count) in [("known", Some(72)), ("unknown", None)] {
        let entity =
            json!({"kind":"internal_component","owner_path":"machine","component_id":component});
        let detail = support::session_inspect(&target, entity);
        assert_eq!(
            detail["evidence"][0]["source_refs"][0]["sha256"],
            model_digest
        );
        let spec_id = if component == "known" {
            "nvidia.gb200.grace_cpu.v1"
        } else {
            "unknown.cpu.v1"
        };
        assert_eq!(detail["properties"]["specification_id"]["value"], spec_id);
        let specification_text = detail["properties"]["specification"]["value"]
            .as_str()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(specification_text).unwrap(),
            specifications[spec_id]
        );
        assert_eq!(detail["properties"]["parent_component"]["state"], "unknown");
        let mut canonical = specifications[spec_id].clone();
        canonical.sort_all_objects();
        let expected_digest = format!(
            "sha256:{:x}",
            Sha256::digest(serde_json::to_vec(&canonical).unwrap())
        );
        assert_eq!(
            serde_json::to_string(&canonical).unwrap(),
            specification_text
        );
        assert_eq!(
            detail["properties"]["specification_sha256"]["value"],
            expected_digest
        );
        let property = &detail["properties"]["core_count"];
        if let Some(count) = count {
            assert_eq!(property["state"], "known");
            assert_eq!(property["value"], count);
            assert_eq!(property["unit"], "count");
        } else {
            assert_eq!(property["state"], "unknown");
            assert!(property.get("value").is_none());
        }
        assert_eq!(detail["properties"]["capacity_bytes"]["state"], "unknown");
    }

    let host = support::session_inspect(&target, json!({"kind": "device", "path": "machine"}));
    assert_eq!(
        host["properties"]["specification_id"]["value"],
        "fixture.host.v1"
    );
    let host_spec: Value = serde_json::from_str(
        host["properties"]["specification"]["value"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(host_spec, specifications["fixture.host.v1"]);
    assert_eq!(host["properties"]["specification_sha256"]["state"], "known");

    // 1. Mutating component_specification directly in model.sqlite without matching content-addressed
    // binding ids fails closed even after re-sealing.
    let mut revised_grace = specifications["nvidia.gb200.grace_cpu.v1"].clone();
    revised_grace["source"]["reference"] = json!("different-source");
    {
        let rw = rusqlite::Connection::open(&source).unwrap();
        rw.execute(
            "update component_specification set value = ?1 where id = ?2",
            rusqlite::params![
                serde_json::to_string(&revised_grace).unwrap(),
                "nvidia.gb200.grace_cpu.v1"
            ],
        )
        .unwrap();
    }
    let seal = physical::seal(&source).unwrap();
    fs::write(output.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();

    let known_entity =
        json!({"kind": "internal_component", "owner_path": "machine", "component_id": "known"});
    assert!(
        support::session_query(&target, "inspect", json!({"entity": known_entity.clone()}))
            .is_err(),
        "held session must detect changed input"
    );
    let binding_err = TargetSession::open(&source, &options)
        .err()
        .expect("mismatched component binding must fail closed")
        .to_string();
    assert!(
        binding_err.contains("component binding identity mismatch"),
        "{binding_err}"
    );

    // 2. Rebuilding the archive at the same path with the revised specification updates the
    // content-addressed binding and serves the revised specification source-free.
    let revised_authored = tempfile::tempdir().unwrap();
    write_fixture(revised_authored.path(), Some("different-source"));
    support::compile_project(&revised_authored.path().join("design.v"), output.path());
    revised_authored.close().unwrap();

    let reopened = TargetSession::open(&source, &options).unwrap();
    assert_ne!(
        reopened.snapshot_handle().unwrap().fingerprint.to_string(),
        snapshot_fingerprint
    );
    let detail = support::session_inspect(&reopened, known_entity);
    let mut expected_revised = revised_grace.clone();
    expected_revised.sort_all_objects();
    let revised_spec: Value = serde_json::from_str(
        detail["properties"]["specification"]["value"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(revised_spec, expected_revised);
    assert_ne!(revised_spec, specifications["nvidia.gb200.grace_cpu.v1"]);
    let mut canonical_orig = specifications["nvidia.gb200.grace_cpu.v1"].clone();
    canonical_orig.sort_all_objects();
    let original_digest = format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(&canonical_orig).unwrap())
    );
    assert_ne!(
        detail["properties"]["specification_sha256"]["value"],
        original_digest
    );

    // A byte change without a replacement integrity companion fails closed.
    let mut bytes = fs::read(&source).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 1;
    fs::write(&source, bytes).unwrap();
    assert!(TargetSession::open(&source, &options).is_err());
}
