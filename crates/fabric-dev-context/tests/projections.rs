use crate::support;
use fabric_dev_context::{service::Cancellation, target_session::TargetSession};
use serde_json::{json, Value};
use std::fs;

#[test]
fn detail_states_each_evidence_once_and_properties_name_it_by_index() {
    let model = support::fixture("scoped-entities");
    let expected_digest = support::file_digest(&model);
    let session = support::open_target(&model);
    let devices = support::session_list_all(&session, &["device"], json!({}));
    assert!(!devices.is_empty());
    for item in &devices {
        let detail = support::session_inspect(&session, item["entity"].clone());
        let evidence = detail["evidence"]
            .as_array()
            .expect("detail must carry evidence array");
        assert!(!evidence.is_empty());
        // Check evidence entries are unique and cite the sealed model digest.
        let mut seen = std::collections::BTreeSet::new();
        for entry in evidence {
            assert!(
                seen.insert(entry.to_string()),
                "duplicate evidence entry: {entry}"
            );
            for sr in entry["source_refs"].as_array().unwrap() {
                assert_eq!(sr["sha256"], expected_digest);
            }
        }
        // Every known property must carry a valid in-bounds evidence_index.
        for (name, prop) in detail["properties"].as_object().unwrap() {
            if prop["state"] == "known" {
                let idx = prop["evidence_index"]
                    .as_u64()
                    .unwrap_or_else(|| panic!("known property {name} missing evidence_index"))
                    as usize;
                assert!(
                    idx < evidence.len(),
                    "property {name} evidence_index {idx} out of bounds ({})",
                    evidence.len()
                );
            }
        }
    }
}

#[test]
fn include_properties_and_properties_filter_remap_evidence_indices() {
    let session = support::open_target(&support::fixture("scoped-entities"));
    // `properties` without `include_properties: true` must be rejected.
    assert!(support::session_query(
        &session,
        "list",
        json!({"kinds": ["device"], "properties": ["node_kind"]}),
    )
    .is_err());

    let reply = support::session_query(
        &session,
        "list",
        json!({
            "kinds": ["device"],
            "include_properties": true,
            "properties": ["node_kind", "specification_id"],
        }),
    )
    .unwrap();
    let items = reply["items"].as_array().unwrap();
    assert!(!items.is_empty());
    for item in items {
        let props = item["properties"].as_object().unwrap();
        assert!(props
            .keys()
            .all(|k| k == "node_kind" || k == "specification_id"));
        if let Some(evidence) = item.get("evidence").and_then(Value::as_array) {
            for prop in props.values() {
                if let Some(idx) = prop.get("evidence_index").and_then(Value::as_u64) {
                    assert!((idx as usize) < evidence.len());
                }
            }
        }
    }
}

#[test]
fn unknown_entity_and_stale_source_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", dir.path());
    let session = TargetSession::open(&source, &support::options(dir.path())).unwrap();
    assert!(support::session_query(
        &session,
        "inspect",
        json!({"entity": {"kind": "device", "path": "no/such/device"}}),
    )
    .is_err());

    let devices = support::session_list_all(&session, &["device"], json!({}));
    let first = devices[0]["entity"].clone();
    assert!(support::session_query(&session, "inspect", json!({"entity": first})).is_ok());

    let mut bytes = fs::read(&source).unwrap();
    bytes[5] ^= 1;
    fs::write(&source, bytes).unwrap();
    assert!(support::session_query(&session, "inspect", json!({"entity": first})).is_err());
    assert!(session.describe(Cancellation::default()).is_err());
}
