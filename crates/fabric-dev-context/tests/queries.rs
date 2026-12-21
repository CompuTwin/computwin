use crate::support;
use fabric_dev_context::identity_order::compare_identities;
use serde_json::{json, Value};

#[test]
fn exact_lookup_retains_same_named_components_under_distinct_owners() {
    let session = support::open_target(&support::fixture("two-host"));
    let components = support::session_list_all(&session, &["internal_component"], json!({}));
    assert!(components.len() >= 2);
    // Group by component_id and find one present under two distinct owners.
    let mut by_id: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for item in &components {
        let entity = &item["entity"];
        by_id
            .entry(entity["component_id"].as_str().unwrap().to_owned())
            .or_default()
            .push(entity["owner_path"].as_str().unwrap().to_owned());
    }
    let (shared_id, owners) = by_id
        .into_iter()
        .find(|(_, owners)| owners.len() >= 2)
        .expect("two-host must have a shared component_id across distinct owners");
    for owner in &owners[..2] {
        let detail = support::session_inspect(
            &session,
            json!({"kind":"internal_component","owner_path":owner,"component_id":shared_id}),
        );
        assert_eq!(detail["entity"]["owner_path"], *owner);
        assert_eq!(detail["entity"]["component_id"], shared_id);
    }
}

#[test]
fn entity_list_preserves_complete_canonical_order_without_duplicates() {
    let session = support::open_target(&support::fixture("scoped-entities"));
    let items = support::session_list_all(&session, &[], json!({}));
    assert!(!items.is_empty());
    let keys: Vec<String> = items
        .iter()
        .map(|item| serde_json::to_string(&item["entity"]).unwrap())
        .collect();
    let mut sorted = keys.clone();
    sorted.sort_by(|a, b| compare_identities(a, b));
    assert_eq!(keys, sorted, "list order must be canonical");
    let mut deduped = keys.clone();
    deduped.dedup();
    assert_eq!(keys.len(), deduped.len(), "list must contain no duplicates");
}

#[test]
fn bank_and_owner_membership_comes_from_records_not_spelling() {
    let session = support::open_target(&support::fixture("scoped-entities"));
    let ports = support::session_list_all(&session, &["fabric_port"], json!({}));
    assert!(!ports.is_empty());
    for port in ports.iter().take(5) {
        let entity = &port["entity"];
        let detail = support::session_inspect(&session, entity.clone());
        assert_eq!(detail["entity"], *entity);
        assert!(matches!(
            entity["bank"].as_str(),
            Some("ports") | Some("nvlink_ports")
        ));
    }
    // Swapping the bank of an existing port must fail inspection.
    let first = &ports[0]["entity"];
    let wrong_bank = if first["bank"] == "ports" {
        "nvlink_ports"
    } else {
        "ports"
    };
    let bogus = json!({
        "kind": "fabric_port",
        "device_path": first["device_path"],
        "bank": wrong_bank,
        "path": first["path"],
    });
    assert!(support::session_query(&session, "inspect", json!({"entity": bogus})).is_err());
}

#[test]
fn identity_order_uses_utf8_and_preserves_whitespace_quotes_and_backslashes() {
    let a = serde_json::to_string(&json!({"kind":"device","path":"a \"quoted\" \\ path"})).unwrap();
    let b =
        serde_json::to_string(&json!({"kind":"device","path":"a \"quoted\" \\ path2"})).unwrap();
    assert_eq!(compare_identities(&a, &b), std::cmp::Ordering::Less);
    assert_eq!(compare_identities(&b, &a), std::cmp::Ordering::Greater);
    assert_eq!(compare_identities(&a, &a), std::cmp::Ordering::Equal);
    let parsed: Value = serde_json::from_str(&a).unwrap();
    assert_eq!(parsed["path"], "a \"quoted\" \\ path");
}
