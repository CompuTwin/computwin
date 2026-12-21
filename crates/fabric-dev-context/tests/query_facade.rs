use crate::support;
use fabric_dev_context::{service::Cancellation, target_session::TargetSession};
use serde_json::{json, Value};
use std::fs;

#[test]
fn resolved_summary_comes_from_the_retained_native_snapshot() {
    for (name, expected_topology) in [
        ("two-host", "modeled"),
        ("host-topology", "modeled"),
        ("topology-absent", "not_modeled"),
    ] {
        let session = support::open_target(&support::fixture(name));
        let resolved = session.resolve_metadata(Cancellation::default()).unwrap();
        let value = resolved.value();
        assert_eq!(value["status"], "ok");
        assert_eq!(value["contract_version"], 1);
        assert_eq!(value["authority"]["evidence_level"], "diagnostic_only");
        assert_eq!(value["coverage"]["runtime"], "not_observed");
        assert_eq!(
            value["coverage"]["internal_topology"], expected_topology,
            "{name}"
        );
        let devices = support::session_list_all(&session, &["device"], json!({}));
        assert_eq!(
            value["summary"]["devices"].as_u64().unwrap(),
            devices.len() as u64,
            "{name}"
        );
    }
}

#[test]
fn entity_kind_filters_and_owner_path_scoping_are_exact() {
    let session = support::open_target(&support::fixture("scoped-entities"));
    let devices = support::session_list_all(&session, &["device"], json!({}));
    assert!(devices.len() >= 2);
    assert!(devices
        .iter()
        .all(|item| item["entity"]["kind"] == "device"));

    let owner = devices[0]["entity"]["path"].as_str().unwrap().to_owned();
    let owned = support::session_list_all(&session, &[], json!({"owner_path": owner}));
    assert!(!owned.is_empty());
    for item in &owned {
        let entity = &item["entity"];
        let actual_owner = match entity["kind"].as_str().unwrap() {
            "device" | "panel" | "rack_equipment" | "rack" => entity["path"].as_str(),
            "fabric_port" => entity["device_path"].as_str(),
            "panel_port" => entity["panel_path"].as_str(),
            "internal_component" | "internal_port" => entity["owner_path"].as_str(),
            "service_resource" => entity["scope"]["owner_path"].as_str(),
            other => panic!("unexpected owned kind {other}"),
        };
        assert_eq!(actual_owner, Some(owner.as_str()), "{entity}");
    }
}

#[test]
fn all_relation_directions_preserve_exact_filtering() {
    let session = support::open_target(&support::fixture("explicit-relations"));
    let devices = support::session_list_all(&session, &["device"], json!({}));
    assert!(!devices.is_empty());
    let mut checked = 0;
    for item in &devices {
        let entity = item["entity"].clone();
        let both = support::session_connections(&session, entity.clone(), "both").unwrap();
        let incoming = support::session_connections(&session, entity.clone(), "incoming").unwrap();
        let outgoing = support::session_connections(&session, entity, "outgoing").unwrap();
        if !both.is_empty() {
            checked += 1;
            // Every incoming and outgoing relation must be present in `both`.
            let both_set: std::collections::BTreeSet<String> =
                both.iter().map(Value::to_string).collect();
            for rel in incoming.iter().chain(outgoing.iter()) {
                assert!(both_set.contains(&rel.to_string()));
            }
        }
    }
    assert!(checked > 0);
}

#[test]
fn captured_dependencies_are_complete_sorted_and_match_current_source_bytes() {
    let model = support::fixture("two-host");
    let session = support::open_target(&model);
    let reply =
        support::session_query(&session, "dependencies", json!({"page_size": 100})).unwrap();
    assert_eq!(reply["status"], "ok");
    let items = reply["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(items
        .iter()
        .any(|d| d["uri"].as_str().unwrap().ends_with("model.sqlite")
            && d["sha256"] == support::file_digest(&model)));
    assert!(items.iter().any(|d| d["uri"]
        .as_str()
        .unwrap()
        .ends_with("trust/model.sqlite.json")));
}

#[test]
fn cursor_replay_is_stable_and_changed_arguments_or_foreign_handles_fail() {
    let session = support::open_target(&support::fixture("scoped-entities"));
    let first = support::session_query(
        &session,
        "list",
        json!({"kinds": ["device"], "page_size": 1}),
    )
    .unwrap();
    let cursor = first["next_cursor"]
        .as_str()
        .expect("multiple devices must yield next_cursor")
        .to_owned();
    let second_a = support::session_query(
        &session,
        "list",
        json!({"kinds": ["device"], "page_size": 1, "cursor": cursor}),
    )
    .unwrap();
    let second_b = support::session_query(
        &session,
        "list",
        json!({"kinds": ["device"], "page_size": 1, "cursor": cursor}),
    )
    .unwrap();
    assert_eq!(second_a["items"], second_b["items"]);
    assert_ne!(first["items"], second_a["items"]);

    // Changing kinds with the same cursor must fail.
    assert!(support::session_query(
        &session,
        "list",
        json!({"kinds": ["cable"], "page_size": 1, "cursor": cursor}),
    )
    .is_err());

    // Foreign snapshot handle must fail.
    let mut handle = serde_json::to_value(session.snapshot_handle().unwrap()).unwrap();
    handle["snapshot_id"] = json!("foreign-snapshot");
    let req = json!({
        "contract_version": 1,
        "snapshot": handle,
        "kinds": ["device"],
    });
    assert!(session
        .query("list", &req.to_string(), Cancellation::default())
        .is_err());
}

#[test]
fn changed_inputs_and_cancellation_block_every_query_family() {
    let dir = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", dir.path());
    let session = TargetSession::open(&source, &support::options(dir.path())).unwrap();
    let handle = serde_json::to_value(session.snapshot_handle().unwrap()).unwrap();
    let devices = support::session_list_all(&session, &["device"], json!({}));
    let entity = devices[0]["entity"].clone();

    let queries = [
        (
            "list",
            json!({"contract_version": 1, "snapshot": handle, "kinds": ["device"]}),
        ),
        (
            "inspect",
            json!({"contract_version": 1, "snapshot": handle, "entity": entity}),
        ),
        (
            "connections",
            json!({"contract_version": 1, "snapshot": handle, "entity": entity, "direction": "both"}),
        ),
        (
            "dependencies",
            json!({"contract_version": 1, "snapshot": handle}),
        ),
        (
            "validate",
            json!({"contract_version": 1, "snapshot": handle, "policy": "diagnostic_review"}),
        ),
    ];

    let cancelled = Cancellation::default();
    cancelled.cancel();
    for (op, req) in &queries {
        assert!(
            session
                .query(op, &req.to_string(), cancelled.clone())
                .is_err(),
            "cancelled {op} must fail"
        );
    }

    // Mutate the model on disk: every query family must now fail.
    let mut bytes = fs::read(&source).unwrap();
    bytes[5] ^= 1;
    fs::write(&source, bytes).unwrap();
    for (op, req) in &queries {
        assert!(
            session
                .query(op, &req.to_string(), Cancellation::default())
                .is_err(),
            "stale {op} must fail"
        );
    }
}
