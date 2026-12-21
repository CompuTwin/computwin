use crate::support;

use fabric_dev_context::{
    generated::{RtConnectionsRequest, RtListDependenciesRequest, RtValidateRequest},
    pagination::{
        EncodedPage, PageError, PageIndexLimits, PageKey, PageLimits, PageOperation, PagePlan,
        PageRequest, Pager,
    },
    service::Cancellation,
};
use serde_json::{json, Value};

fn index_limits() -> PageIndexLimits {
    PageIndexLimits {
        max_records: 1000,
        max_key_bytes: 1_000_000,
    }
}
fn limits() -> PageLimits {
    PageLimits {
        default_page_size: 100,
        max_page_size: 500,
        max_payload_bytes: 262_144,
    }
}

#[test]
fn native_entity_walk_obeys_requested_count_and_preserves_complete_order() {
    let session = support::open_target(&support::fixture("scoped-entities"));
    let all = support::session_list_all(&session, &["device"], json!({}));
    assert!(all.len() >= 2);
    let mut walked = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0usize;
    loop {
        let mut req = json!({"kinds": ["device"], "page_size": 1});
        if let Some(c) = &cursor {
            req["cursor"] = json!(c);
        }
        let reply = support::session_query(&session, "list", req).unwrap();
        let items = reply["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        walked.extend(items.iter().cloned());
        pages += 1;
        cursor = reply["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(pages, all.len());
    assert_eq!(walked, all);
}

#[test]
fn native_connection_continuations_bind_both_subject_and_direction() {
    let session = support::open_target(&support::fixture("explicit-relations"));
    let devices = support::session_list_all(&session, &["device"], json!({}));
    let subject = devices
        .iter()
        .map(|d| d["entity"].clone())
        .find(|e| {
            support::session_connections(&session, e.clone(), "both")
                .unwrap()
                .len()
                >= 2
        })
        .expect("explicit-relations must have a device with >= 2 relations");
    let first = support::session_query(
        &session,
        "connections",
        json!({"entity": subject, "direction": "both", "page_size": 1}),
    )
    .unwrap();
    let cursor = first["next_cursor"].as_str().unwrap().to_owned();
    // Changing direction with the same cursor must fail.
    assert!(support::session_query(
        &session,
        "connections",
        json!({"entity": subject, "direction": "incoming", "page_size": 1, "cursor": cursor}),
    )
    .is_err());
    // Changing subject with the same cursor must fail.
    let other = devices
        .iter()
        .map(|d| d["entity"].clone())
        .find(|e| e != &subject)
        .unwrap();
    assert!(support::session_query(
        &session,
        "connections",
        json!({"entity": other, "direction": "both", "page_size": 1, "cursor": cursor}),
    )
    .is_err());
}

use fabric_dev_context::projection::ProjectionError;
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

fn invoke(
    pager: &Pager,
    plan: &PagePlan,
    operation: PageOperation,
    request: &Value,
    metadata: Value,
    cancel: Cancellation,
    project: impl FnMut(&PageKey) -> Result<Value, PageError>,
) -> Result<EncodedPage, PageError> {
    match operation {
        PageOperation::Entities => pager.page(
            plan,
            PageRequest::Entities(&serde_json::from_value(request.clone()).unwrap()),
            metadata,
            cancel,
            project,
        ),
        PageOperation::Dependencies => pager.page(
            plan,
            PageRequest::Dependencies(
                &serde_json::from_value::<RtListDependenciesRequest>(request.clone()).unwrap(),
            ),
            metadata,
            cancel,
            project,
        ),
        PageOperation::Connections => pager.page(
            plan,
            PageRequest::Connections(
                &serde_json::from_value::<RtConnectionsRequest>(request.clone()).unwrap(),
            ),
            metadata,
            cancel,
            project,
        ),
        PageOperation::Validation => pager.page(
            plan,
            PageRequest::Validation(
                &serde_json::from_value::<RtValidateRequest>(request.clone()).unwrap(),
            ),
            metadata,
            cancel,
            project,
        ),
    }
}
fn fixture_metadata() -> Value {
    json!({
        "snapshot":{"session_id":"fixture-session","snapshot_id":"fixture-handle","fingerprint":format!("sha256:{}","a".repeat(64))},
        "source":{"uri":"file:///fixture.model.sqlite","sha256":format!("sha256:{}","b".repeat(64)),"kind":"system_model","version":"1"},
        "authority":{"policy":"diagnostic_review","evidence_level":"diagnostic_only","policy_satisfied":true},
        "coverage":{"internal_topology":"modeled","runtime":"not_observed"}
    })
}
fn entity_row(name: &str, padding: usize) -> Value {
    json!({"entity":{"kind":"device","path":name},"label":format!("{name}{}","ü\\\"".repeat(padding)),
        "source_refs":[{"uri":"file:///fixture.model.sqlite","sha256":format!("sha256:{}","b".repeat(64)),"selector":{"collection":"devices","index":0}}]})
}
fn rows_plan(
    operation: PageOperation,
    rows: impl IntoIterator<Item = Value>,
) -> (PagePlan, BTreeMap<PageKey, Value>) {
    let rows: BTreeMap<_, _> = rows
        .into_iter()
        .map(|row| (operation.key(&row).unwrap(), row))
        .collect();
    let plan = PagePlan::new(
        operation,
        rows.keys().cloned(),
        index_limits(),
        Cancellation::default(),
    )
    .unwrap();
    (plan, rows)
}
fn fixture_request(meta: &Value, size: usize) -> Value {
    json!({"contract_version":1,"snapshot":meta["snapshot"],"page_size":size})
}
fn walk(
    pager: &Pager,
    plan: &PagePlan,
    operation: PageOperation,
    mut request: Value,
    meta: &Value,
    rows: &BTreeMap<PageKey, Value>,
) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    let mut all = Vec::new();
    loop {
        let page = invoke(
            pager,
            plan,
            operation,
            &request,
            meta.clone(),
            Cancellation::default(),
            |key| Ok(rows[key].clone()),
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(page.json()).unwrap(),
            *page.value()
        );
        assert_eq!(page.value()["total_count"], rows.len());
        let items = page.value()["items"].as_array().unwrap();
        assert_eq!(page.value()["returned_count"], items.len());
        all.extend(items.iter().cloned());
        let Some(cursor) = page.value()["next_cursor"].as_str() else {
            break;
        };
        assert!(!items.is_empty());
        assert!(
            seen.insert(cursor.to_owned()),
            "continuation must make progress"
        );
        assert!(seen.len() <= rows.len());
        request["cursor"] = json!(cursor);
    }
    all
}

#[test]
fn continuations_bind_arguments_handles_catalog_metadata_and_pager_instance() {
    let meta = fixture_metadata();
    let (plan, rows) = rows_plan(
        PageOperation::Entities,
        [entity_row("a", 0), entity_row("b", 0), entity_row("c", 0)],
    );
    let pager = Pager::new(limits()).unwrap();
    let request = fixture_request(&meta, 1);
    let first = invoke(
        &pager,
        &plan,
        PageOperation::Entities,
        &request,
        meta.clone(),
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    )
    .unwrap();
    let mut continuation = request.clone();
    continuation["cursor"] = first.value()["next_cursor"].clone();
    let calls = Cell::new(0);
    let check = |req: Value, header: Value, which: &PagePlan, which_pager: &Pager| {
        let result = invoke(
            which_pager,
            which,
            PageOperation::Entities,
            &req,
            header,
            Cancellation::default(),
            |key| {
                calls.set(calls.get() + 1);
                Ok(rows[key].clone())
            },
        );
        assert!(
            matches!(result, Err(PageError::InvalidCursor)),
            "{result:?}"
        );
    };
    for field in ["session_id", "snapshot_id", "fingerprint"] {
        let mut req = continuation.clone();
        req["snapshot"][field] = json!(if field == "fingerprint" {
            format!("sha256:{}", "c".repeat(64))
        } else {
            format!("new-{field}")
        });
        let mut header = meta.clone();
        header["snapshot"] = req["snapshot"].clone();
        check(req, header, &plan, &pager);
    }
    for (field, value) in [
        ("owner_path", json!("alpha")),
        ("kinds", json!(["device"])),
        ("page_size", json!(2)),
    ] {
        let mut req = continuation.clone();
        req[field] = value;
        check(req, meta.clone(), &plan, &pager);
    }
    let mut header = meta.clone();
    header["source"]["uri"] = json!("file:///different.system-model.json");
    check(continuation.clone(), header, &plan, &pager);
    let (other_plan, _) = rows_plan(
        PageOperation::Entities,
        [entity_row("a", 0), entity_row("c", 0)],
    );
    check(continuation.clone(), meta.clone(), &other_plan, &pager);
    check(
        continuation.clone(),
        meta.clone(),
        &plan,
        &Pager::new(limits()).unwrap(),
    );
    for token in [
        "x".into(),
        "ct0.".repeat(37),
        "é".repeat(74),
        format!("{}x", first.value()["next_cursor"].as_str().unwrap()),
    ] {
        let mut req = continuation.clone();
        req["cursor"] = json!(token);
        check(req, meta.clone(), &plan, &pager);
    }
    assert_eq!(calls.get(), 0, "invalid continuation must not project rows");
    let replay = invoke(
        &pager,
        &plan,
        PageOperation::Entities,
        &request,
        meta.clone(),
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    )
    .unwrap();
    assert_eq!(
        replay.json(),
        first.json(),
        "replay is deterministic within the same pager"
    );
    let empty = PagePlan::new(
        PageOperation::Dependencies,
        [],
        index_limits(),
        Cancellation::default(),
    )
    .unwrap();
    assert!(matches!(
        invoke(
            &pager,
            &empty,
            PageOperation::Dependencies,
            &continuation,
            meta,
            Cancellation::default(),
            |_| panic!("foreign operation")
        ),
        Err(PageError::InvalidCursor)
    ));
}

#[test]
fn byte_budget_counts_full_metadata_cursor_unicode_and_escaped_strings() {
    let mut meta = fixture_metadata();
    meta["extra_context"] = json!("𐀀quoted\"".repeat(15));
    let (plan, rows) = rows_plan(
        PageOperation::Entities,
        [
            entity_row("a", 60),
            entity_row("b", 60),
            entity_row("c", 60),
        ],
    );
    let one = invoke(
        &Pager::new(limits()).unwrap(),
        &plan,
        PageOperation::Entities,
        &fixture_request(&meta, 1),
        meta.clone(),
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    )
    .unwrap();
    let mut bounded = limits();
    bounded.max_payload_bytes = one.json().len();
    let pager = Pager::new(bounded).unwrap();
    let request = fixture_request(&meta, 3);
    let first = invoke(
        &pager,
        &plan,
        PageOperation::Entities,
        &request,
        meta.clone(),
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    )
    .unwrap();
    assert_eq!(first.json().len(), bounded.max_payload_bytes);
    assert_eq!(first.value()["returned_count"], 1);
    let result = walk(
        &pager,
        &plan,
        PageOperation::Entities,
        request.clone(),
        &meta,
        &rows,
    );
    assert_eq!(result, rows.values().cloned().collect::<Vec<_>>());
    bounded.max_payload_bytes -= 1;
    let result = invoke(
        &Pager::new(bounded).unwrap(),
        &plan,
        PageOperation::Entities,
        &request,
        meta.clone(),
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    );
    assert!(
        matches!(result, Err(PageError::ResultTooLarge)),
        "{result:?}"
    );
    bounded.max_payload_bytes = 1;
    assert!(matches!(
        invoke(
            &Pager::new(bounded).unwrap(),
            &plan,
            PageOperation::Entities,
            &request,
            meta,
            Cancellation::default(),
            |_| panic!("metadata cannot fit")
        ),
        Err(PageError::ResultTooLarge)
    ));
}

/// V1-013: report-only page/payload allowances are advisory, but the adapter's
/// reply frame is not. A full 100-relation NVSwitch-tray page exceeded the
/// 256 KiB worker frame and killed the worker. Pages must shorten to the hard
/// transport ceiling under every policy while preserving every record.
#[test]
fn report_only_pages_shrink_to_the_hard_transport_ceiling_without_losing_records() {
    use fabric_dev_context::resource_policy::ResourcePolicy;
    let meta = fixture_metadata();
    let (plan, rows) = rows_plan(
        PageOperation::Entities,
        ["a", "b", "c", "d", "e"].map(|name| entity_row(name, 60)),
    );
    let request = fixture_request(&meta, 5);
    let run = |pager: &Pager, request: &Value| {
        invoke(
            pager,
            &plan,
            PageOperation::Entities,
            request,
            meta.clone(),
            Cancellation::default(),
            |key| Ok(rows[key].clone()),
        )
    };
    // The largest single-row page (with its continuation) is the ceiling.
    let one = run(&Pager::new(limits()).unwrap(), &fixture_request(&meta, 1)).unwrap();
    let ceiling = one.json().len();
    // A tiny advisory allowance stays advisory: it must not be what shrinks pages.
    let mut advisory = limits();
    advisory.max_payload_bytes = 1;
    let unbounded = Pager::new_with_resource_policy(advisory, ResourcePolicy::ReportOnly).unwrap();
    let whole = run(&unbounded, &request).unwrap();
    assert_eq!(whole.value()["returned_count"], 5);
    assert!(
        whole.json().len() > ceiling,
        "fixture must exceed the ceiling"
    );

    let framed = Pager::new_with_resource_policy(advisory, ResourcePolicy::ReportOnly)
        .unwrap()
        .with_transport_ceiling(ceiling)
        .unwrap();
    let mut walked = Vec::new();
    let mut continued = request.clone();
    for _ in 0..rows.len() {
        let page = run(&framed, &continued).unwrap();
        assert!(
            page.json().len() <= ceiling,
            "report-only page of {} bytes exceeds the {ceiling}-byte transport ceiling",
            page.json().len()
        );
        assert_eq!(page.value()["total_count"], rows.len());
        let items = page.value()["items"].as_array().unwrap();
        assert!(!items.is_empty());
        walked.extend(items.iter().cloned());
        match page.value()["next_cursor"].as_str() {
            Some(cursor) => continued["cursor"] = json!(cursor),
            None => break,
        }
    }
    assert_eq!(walked, rows.values().cloned().collect::<Vec<_>>());
    // The enforced policy composes with the ceiling as the smaller bound.
    let enforced = Pager::new(limits())
        .unwrap()
        .with_transport_ceiling(ceiling)
        .unwrap();
    assert_eq!(
        walk(
            &enforced,
            &plan,
            PageOperation::Entities,
            request.clone(),
            &meta,
            &rows
        ),
        rows.values().cloned().collect::<Vec<_>>()
    );
    // A record that cannot be framed at all is reported, never delivered.
    let tight = Pager::new_with_resource_policy(advisory, ResourcePolicy::ReportOnly)
        .unwrap()
        .with_transport_ceiling(ceiling - 1)
        .unwrap();
    assert!(matches!(
        run(&tight, &request),
        Err(PageError::ResultTooLarge)
    ));
    assert!(matches!(
        Pager::new(limits()).unwrap().with_transport_ceiling(0),
        Err(PageError::InvalidLimit)
    ));
}

fn finding(sequence: u64, failed: bool) -> Value {
    json!({"check_name":"a","message":"a","occurrences":1,"passed":!failed,"sequence":sequence,"severity":if failed{"error"}else{"info"},"source_refs":[],"stage":"graph"})
}
fn validation_metadata(total: usize, failed: usize) -> Value {
    let mut meta = fixture_metadata();
    meta["totals"] = json!({"total":total,"passed":total-failed,"failed_errors":failed,"failed_warnings":0,"failed_informational":0});
    meta["verdict"] = json!(if failed == 0 { "valid" } else { "invalid" });
    meta
}

#[test]
fn terminal_page_can_fit_only_after_dropping_the_continuation_reservation() {
    let meta = validation_metadata(2, 0);
    let (plan, rows) = rows_plan(
        PageOperation::Validation,
        [finding(1, false), finding(2, false)],
    );
    let mut request = fixture_request(&meta, 2);
    request["policy"] = json!("diagnostic_review");
    let full = invoke(
        &Pager::new(limits()).unwrap(),
        &plan,
        PageOperation::Validation,
        &request,
        meta.clone(),
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    )
    .unwrap();
    let mut one = request.clone();
    one["page_size"] = json!(1);
    let prefix = invoke(
        &Pager::new(limits()).unwrap(),
        &plan,
        PageOperation::Validation,
        &one,
        meta.clone(),
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    )
    .unwrap();
    assert!(
        prefix.json().len() > full.json().len(),
        "fixture exercises cursor-removal discontinuity"
    );
    let mut bounded = limits();
    bounded.max_payload_bytes = full.json().len();
    let actual = invoke(
        &Pager::new(bounded).unwrap(),
        &plan,
        PageOperation::Validation,
        &request,
        meta,
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    )
    .unwrap();
    assert_eq!(actual.json(), full.json());
}

#[test]
fn findings_sort_numerically_and_full_verdict_survives_a_failure_on_a_later_page() {
    let meta = validation_metadata(4, 1);
    let (plan, rows) = rows_plan(
        PageOperation::Validation,
        [
            finding(1, false),
            finding(2, false),
            finding(10, true),
            finding(9_007_199_254_740_991, false),
        ],
    );
    let pager = Pager::new(limits()).unwrap();
    let mut request = fixture_request(&meta, 1);
    request["policy"] = json!("diagnostic_review");
    let first = invoke(
        &pager,
        &plan,
        PageOperation::Validation,
        &request,
        meta.clone(),
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    )
    .unwrap();
    assert_eq!(first.value()["items"][0]["passed"], true);
    assert_eq!(first.value()["verdict"], "invalid");
    assert_eq!(first.value()["totals"], meta["totals"]);
    let all = walk(
        &pager,
        &plan,
        PageOperation::Validation,
        request.clone(),
        &meta,
        &rows,
    );
    assert_eq!(
        all.iter()
            .map(|r| r["sequence"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [1, 2, 10, 9_007_199_254_740_991]
    );
    request["cursor"] = first.value()["next_cursor"].clone();
    request["policy"] = json!("require_checked");
    let mut changed = meta.clone();
    changed["authority"]["policy"] = json!("require_checked");
    changed["authority"]["policy_satisfied"] = json!(false);
    changed["verdict"] = json!("unsupported");
    changed["reason"] = json!("raw materialized input has no checked chain");
    assert!(matches!(
        invoke(
            &pager,
            &plan,
            PageOperation::Validation,
            &request,
            changed,
            Cancellation::default(),
            |_| panic!("policy changed")
        ),
        Err(PageError::InvalidCursor)
    ));
}

#[test]
fn admission_enforces_order_kind_duplicates_counts_bytes_and_cancellation() {
    let a = PageKey::Identity("a".into());
    let b = PageKey::Identity("b".into());
    for keys in [
        vec![b.clone(), a.clone()],
        vec![a.clone(), a.clone()],
        vec![PageKey::Sequence(1)],
    ] {
        assert!(matches!(
            PagePlan::new(
                PageOperation::Entities,
                keys,
                index_limits(),
                Cancellation::default()
            ),
            Err(PageError::InvalidOrder)
        ));
    }
    let exact = PagePlan::new(
        PageOperation::Entities,
        [a.clone(), b.clone()],
        PageIndexLimits {
            max_records: 2,
            max_key_bytes: 2,
        },
        Cancellation::default(),
    )
    .unwrap();
    assert_eq!(
        (exact.len(), exact.key_bytes(), exact.is_empty()),
        (2, 2, false)
    );
    for bound in [
        PageIndexLimits {
            max_records: 1,
            max_key_bytes: 2,
        },
        PageIndexLimits {
            max_records: 2,
            max_key_bytes: 1,
        },
    ] {
        assert!(matches!(
            PagePlan::new(
                PageOperation::Entities,
                [a.clone(), b.clone()],
                bound,
                Cancellation::default()
            ),
            Err(PageError::ResourceLimit)
        ));
    }
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(matches!(
        PagePlan::new(PageOperation::Entities, [a.clone()], index_limits(), cancel),
        Err(PageError::Cancelled)
    ));
    let cancel = Cancellation::default();
    let iter = [a, b].into_iter().inspect(|_| cancel.cancel());
    assert!(matches!(
        PagePlan::new(
            PageOperation::Entities,
            iter,
            index_limits(),
            cancel.clone()
        ),
        Err(PageError::Cancelled)
    ));
    for bound in [
        PageLimits {
            default_page_size: 0,
            ..limits()
        },
        PageLimits {
            default_page_size: 501,
            ..limits()
        },
        PageLimits {
            max_payload_bytes: 0,
            ..limits()
        },
    ] {
        assert!(matches!(Pager::new(bound), Err(PageError::InvalidLimit)));
    }
    assert!(matches!(
        PagePlan::new(
            PageOperation::Entities,
            [],
            PageIndexLimits {
                max_records: 0,
                ..index_limits()
            },
            Cancellation::default()
        ),
        Err(PageError::InvalidLimit)
    ));
}

#[test]
fn empty_pages_defaults_oversized_records_and_cancellation_remain_explicit() {
    let meta = fixture_metadata();
    let empty = PagePlan::new(
        PageOperation::Entities,
        [],
        index_limits(),
        Cancellation::default(),
    )
    .unwrap();
    let pager = Pager::new(PageLimits {
        default_page_size: 1,
        ..limits()
    })
    .unwrap();
    let mut request = fixture_request(&meta, 1);
    request.as_object_mut().unwrap().remove("page_size");
    let result = invoke(
        &pager,
        &empty,
        PageOperation::Entities,
        &request,
        meta.clone(),
        Cancellation::default(),
        |_| panic!("empty catalog"),
    )
    .unwrap();
    assert_eq!(result.value()["total_count"], 0);
    assert_eq!(result.value()["returned_count"], 0);
    assert!(result.value()["next_cursor"].is_null());
    let (plan, rows) = rows_plan(
        PageOperation::Entities,
        [entity_row("a", 0), entity_row("b", 0)],
    );
    let first = invoke(
        &pager,
        &plan,
        PageOperation::Entities,
        &request,
        meta.clone(),
        Cancellation::default(),
        |key| Ok(rows[key].clone()),
    )
    .unwrap();
    assert_eq!(first.value()["returned_count"], 1);
    let mut too_many = request.clone();
    too_many["page_size"] = json!(501);
    assert!(matches!(
        invoke(
            &pager,
            &plan,
            PageOperation::Entities,
            &too_many,
            meta.clone(),
            Cancellation::default(),
            |_| panic!("oversized count")
        ),
        Err(PageError::InvalidPageSize)
    ));
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(matches!(
        invoke(
            &pager,
            &plan,
            PageOperation::Entities,
            &request,
            meta.clone(),
            cancel,
            |_| panic!("pre-cancelled")
        ),
        Err(PageError::Cancelled)
    ));
    let cancel = Cancellation::default();
    assert!(matches!(
        invoke(
            &pager,
            &plan,
            PageOperation::Entities,
            &request,
            meta.clone(),
            cancel.clone(),
            |_| {
                cancel.cancel();
                Err(PageError::ResultTooLarge)
            }
        ),
        Err(PageError::Cancelled)
    ));
    let (huge, large_rows) = rows_plan(PageOperation::Entities, [entity_row("a", 100000)]);
    let result = invoke(
        &pager,
        &huge,
        PageOperation::Entities,
        &request,
        meta.clone(),
        Cancellation::default(),
        |key| Ok(large_rows[key].clone()),
    );
    assert!(matches!(result, Err(PageError::ResultTooLarge)));
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("narrower projection"));
    let mut continued = request.clone();
    continued["cursor"] = first.value()["next_cursor"].clone();
    let result = invoke(
        &pager,
        &plan,
        PageOperation::Entities,
        &continued,
        meta,
        Cancellation::default(),
        |_| Err(ProjectionError::RecordLimit.into()),
    );
    assert!(
        matches!(result, Err(PageError::ResultTooLarge)),
        "oversized next row cannot become an empty terminal success"
    );
}

#[test]
fn callback_identity_and_contract_failures_cannot_publish_a_page() {
    let meta = fixture_metadata();
    let request = fixture_request(&meta, 1);
    let (plan, rows) = rows_plan(PageOperation::Entities, [entity_row("a", 0)]);
    let pager = Pager::new(limits()).unwrap();
    for row in [
        Value::Null,
        json!({"entity":{"kind":"invented"}}),
        entity_row("different", 0),
    ] {
        assert!(matches!(
            invoke(
                &pager,
                &plan,
                PageOperation::Entities,
                &request,
                meta.clone(),
                Cancellation::default(),
                |_| Ok(row.clone())
            ),
            Err(PageError::RecordIdentity)
        ));
    }
    let mut invalid = rows.values().next().unwrap().clone();
    invalid["source_refs"] = json!([]);
    assert!(matches!(
        invoke(
            &pager,
            &plan,
            PageOperation::Entities,
            &request,
            meta.clone(),
            Cancellation::default(),
            |_| Ok(invalid.clone())
        ),
        // Server output that violates the contract, not a bad request.
        Err(PageError::ResultContract(_))
    ));
    let mut additive = rows.values().next().unwrap().clone();
    additive["entity"]["extra"] = json!(true);
    additive["label"] = json!("renamed");
    let result = invoke(
        &pager,
        &plan,
        PageOperation::Entities,
        &request,
        meta.clone(),
        Cancellation::default(),
        |_| Ok(additive.clone()),
    )
    .unwrap();
    assert_eq!(result.value()["items"][0], additive);
    let mut wrong = meta;
    wrong["items"] = json!([]);
    assert!(matches!(
        invoke(
            &pager,
            &plan,
            PageOperation::Entities,
            &request,
            wrong,
            Cancellation::default(),
            |_| panic!("metadata contains owned fields")
        ),
        Err(PageError::InvalidMetadata)
    ));
    assert!(matches!(
        PageOperation::Connections.key(&json!({"kind":"fabric_binding"})),
        Err(PageError::RecordIdentity)
    ));
}
