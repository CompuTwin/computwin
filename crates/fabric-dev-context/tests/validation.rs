use crate::support;
use fabric_dev_context::{service::Cancellation, target_session::TargetSession};
use serde_json::json;
use std::fs;

#[test]
fn system_model_authority_is_diagnostic_and_source_identity_reaches_both_policy_pages() {
    let model = support::fixture("two-host");
    let expected_digest = support::file_digest(&model);
    let session = support::open_target(&model);
    for (policy, satisfied) in [("diagnostic_review", true), ("require_checked", false)] {
        let reply = support::session_query(
            &session,
            "validate",
            json!({"policy": policy, "page_size": 100}),
        )
        .unwrap();
        assert_eq!(reply["status"], "ok");
        assert_eq!(reply["authority"]["policy"], policy);
        assert_eq!(reply["authority"]["evidence_level"], "diagnostic_only");
        assert_eq!(reply["authority"]["policy_satisfied"], satisfied);
        assert_eq!(reply["source"]["sha256"], expected_digest);
        assert!(!reply["items"].as_array().unwrap().is_empty());
    }
}

#[test]
fn validation_pagination_and_cursor_policy_binding_are_enforced() {
    let session = support::open_target(&support::fixture("two-host"));
    let first = support::session_query(
        &session,
        "validate",
        json!({"policy": "diagnostic_review", "page_size": 1}),
    )
    .unwrap();
    let total = first["total_count"].as_u64().unwrap();
    assert!(total >= 2);
    let cursor = first["next_cursor"]
        .as_str()
        .expect("page_size 1 with multiple checks must return next_cursor")
        .to_owned();

    // Switching policy on a continuation cursor must fail.
    assert!(support::session_query(
        &session,
        "validate",
        json!({"policy": "require_checked", "page_size": 1, "cursor": cursor}),
    )
    .is_err());

    // Walking all pages visits every check once in sequence order.
    let mut collected = first["items"].as_array().unwrap().clone();
    let mut next = Some(cursor);
    while let Some(c) = next {
        let page = support::session_query(
            &session,
            "validate",
            json!({"policy": "diagnostic_review", "page_size": 1, "cursor": c}),
        )
        .unwrap();
        collected.extend(page["items"].as_array().unwrap().iter().cloned());
        next = page["next_cursor"].as_str().map(str::to_owned);
    }
    assert_eq!(collected.len() as u64, total);
}

#[test]
fn stale_sources_and_cancellation_prevent_validation_publication() {
    let dir = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("two-host", dir.path());
    let session = TargetSession::open(&source, &support::options(dir.path())).unwrap();
    let handle = serde_json::to_value(session.snapshot_handle().unwrap()).unwrap();
    let req = json!({
        "contract_version": 1,
        "snapshot": handle,
        "policy": "diagnostic_review",
        "page_size": 10,
    });
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(session
        .query("validate", &req.to_string(), cancelled)
        .is_err());
    assert!(session
        .query("validate", &req.to_string(), Cancellation::default())
        .is_ok());

    let mut bytes = fs::read(&source).unwrap();
    bytes[5] ^= 1;
    fs::write(&source, bytes).unwrap();
    assert!(session
        .query("validate", &req.to_string(), Cancellation::default())
        .is_err());
}
