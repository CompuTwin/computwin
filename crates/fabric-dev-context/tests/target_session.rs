use super::support;
use fabric_dev_context::{service::Cancellation, target_session::TargetSession};

#[test]
fn frozen_session_queries_keep_snapshot_until_explicit_verification_marks_stale() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open_frozen(&source, &support::options(input.path())).unwrap();
    let before = session.describe(Cancellation::default()).unwrap();
    let mut bytes = std::fs::read(&source).unwrap();
    bytes[5] ^= 1;
    std::fs::write(&source, bytes).unwrap();
    let frozen = session.describe(Cancellation::default()).unwrap();
    assert_eq!(before.value(), frozen.value());
    assert!(session.verify_current(Cancellation::default()).is_err());
    assert!(session.describe(Cancellation::default()).is_err());
}

#[test]
fn opening_a_fixture_through_the_helper_never_writes_into_the_source_tree() {
    let source = support::fixture("scoped-entities");
    let root = source.parent().unwrap();
    assert!(!source.starts_with(support::fixture_root()));
    TargetSession::open(&source, &support::options(root)).unwrap();
    assert!(!root.join("query-index").exists());
}

#[test]
fn frozen_parallel_readers_observe_verified_invalidation() {
    use std::sync::{Arc, Barrier};
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session =
        Arc::new(TargetSession::open_frozen(&source, &support::options(input.path())).unwrap());
    let expected = session
        .describe(Cancellation::default())
        .unwrap()
        .value()
        .clone();
    let before = Arc::new(Barrier::new(5));
    let after = Arc::new(Barrier::new(5));
    std::thread::scope(|scope| {
        let mut readers = Vec::new();
        for _ in 0..4 {
            let session = Arc::clone(&session);
            let before = Arc::clone(&before);
            let after = Arc::clone(&after);
            let expected = expected.clone();
            readers.push(scope.spawn(move || {
                let first = session
                    .describe(Cancellation::default())
                    .map(|reply| reply.value() == &expected)
                    .unwrap_or(false);
                before.wait();
                after.wait();
                (first, session.describe(Cancellation::default()).is_err())
            }));
        }
        before.wait();
        let mut bytes = std::fs::read(&source).unwrap();
        bytes[5] ^= 1;
        std::fs::write(&source, bytes).unwrap();
        let invalidated = session.verify_current(Cancellation::default()).is_err();
        after.wait();
        assert!(invalidated);
        for reader in readers {
            assert_eq!(reader.join().unwrap(), (true, true));
        }
    });
}

#[test]
fn frozen_structured_queries_use_the_captured_snapshot_until_verification() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open_frozen(&source, &support::options(input.path())).unwrap();
    let summary = session.describe(Cancellation::default()).unwrap();
    let request = serde_json::json!({
        "contract_version": 1, "snapshot": summary.value()["snapshot"], "page_size": 2
    });
    let before = session
        .query("list", &request.to_string(), Cancellation::default())
        .unwrap();
    let mut bytes = std::fs::read(&source).unwrap();
    bytes[5] ^= 1;
    std::fs::write(&source, bytes).unwrap();
    let captured = session
        .query("list", &request.to_string(), Cancellation::default())
        .unwrap();
    assert_eq!(before.value()["items"], captured.value()["items"]);
    assert_eq!(before.value()["snapshot"], captured.value()["snapshot"]);
    assert!(session.verify_current(Cancellation::default()).is_err());
    assert!(session
        .query("list", &request.to_string(), Cancellation::default())
        .is_err());
}

#[test]
fn frozen_verification_cancellation_does_not_invalidate_the_session() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open_frozen(&source, &support::options(input.path())).unwrap();
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(session.verify_current(cancelled).is_err());
    assert!(session.describe(Cancellation::default()).is_ok());
    assert!(session.verify_current(Cancellation::default()).is_ok());
}

#[test]
fn frozen_export_detecting_stale_input_invalidates_future_reads() {
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open_frozen(&source, &support::options(input.path())).unwrap();
    let mut bytes = std::fs::read(&source).unwrap();
    bytes[5] ^= 1;
    std::fs::write(&source, bytes).unwrap();
    let destination = output.path().join("export.jsonl");
    assert!(session
        .export(&["device"], &destination, Cancellation::default())
        .is_err());
    assert!(!destination.exists());
    assert!(session.describe(Cancellation::default()).is_err());
}

#[cfg(unix)]
#[test]
fn frozen_verification_rejects_same_size_tampering_and_replaced_input() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open_frozen(&source, &support::options(input.path())).unwrap();
    let mut bytes = std::fs::read(&source).unwrap();
    bytes[5] ^= 1;
    std::fs::write(&source, bytes).unwrap();
    assert!(session.verify_current(Cancellation::default()).is_err());
    assert!(session.describe(Cancellation::default()).is_err());

    let other = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", other.path());
    let session = TargetSession::open_frozen(&source, &support::options(other.path())).unwrap();
    let replacement = other.path().join("replacement.sqlite");
    std::fs::copy(&source, &replacement).unwrap();
    std::fs::rename(&replacement, &source).unwrap();
    assert!(session.verify_current(Cancellation::default()).is_err());
    assert!(session.describe(Cancellation::default()).is_err());

    let third = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", third.path());
    let session = TargetSession::open_frozen(&source, &support::options(third.path())).unwrap();
    let seal = third.path().join(fabric_engine::model_store::SEAL_FILE);
    let replacement = third.path().join("replacement-seal.json");
    std::fs::copy(&seal, &replacement).unwrap();
    std::fs::rename(&replacement, &seal).unwrap();
    assert!(session.verify_current(Cancellation::default()).is_err());
    assert!(session.describe(Cancellation::default()).is_err());
}

#[test]
fn reuses_snapshot_and_closes_cleanly() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let mut session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let first = session.describe(Cancellation::default()).unwrap();
    let second = session.describe(Cancellation::default()).unwrap();
    assert_eq!(first.value(), second.value());
    session.close();
    assert!(session.describe(Cancellation::default()).is_err());
    session.close();
}

#[test]
fn refuses_changed_inputs_and_cancellation() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(session.describe(cancel).is_err());
    assert!(session.describe(Cancellation::default()).is_ok());
    std::fs::write(&source, b"{}").unwrap();
    assert!(session.describe(Cancellation::default()).is_err());
}

#[test]
fn rejects_corrupt_seal_before_publishing_session() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    std::fs::write(
        input.path().join(fabric_engine::model_store::SEAL_FILE),
        b"{}",
    )
    .unwrap();
    assert!(TargetSession::open(&source, &support::options(input.path())).is_err());
}

#[test]
fn structured_queries_reuse_session_and_reject_foreign_handles() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let summary = session.describe(Cancellation::default()).unwrap();
    let mut request = serde_json::json!({
        "contract_version": 1, "snapshot": summary.value()["snapshot"], "page_size": 2
    });
    let result = session
        .query("list", &request.to_string(), Cancellation::default())
        .unwrap();
    assert_eq!(result.value()["status"], "ok");
    assert_eq!(result.value()["snapshot"], summary.value()["snapshot"]);
    request["snapshot"]["session_id"] = serde_json::json!("foreign-session");
    assert!(session
        .query("list", &request.to_string(), Cancellation::default())
        .is_err());
    assert!(session
        .query("unknown", "{}", Cancellation::default())
        .is_err());
}

#[test]
fn scoped_export_is_durable_and_rejects_stale_sources() {
    use sha2::{Digest, Sha256};
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let mut session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let destination = output.path().join("devices.jsonl");
    let receipt = session
        .export(&["device"], &destination, Cancellation::default())
        .unwrap();
    let bytes = std::fs::read(&destination).unwrap();
    assert_eq!(receipt.format, "computwin.target-export-jsonl.v1");
    assert_eq!(receipt.version, 1);
    assert_eq!(
        serde_json::to_value(&receipt).unwrap()["query_contract_version"],
        1
    );
    assert!(receipt.complete);
    assert_eq!(receipt.bytes, bytes.len() as u64);
    assert_eq!(receipt.sha256, format!("{:x}", Sha256::digest(&bytes)));
    let records: Vec<serde_json::Value> = std::str::from_utf8(&bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(!records.is_empty());
    assert!(records
        .iter()
        .all(|record| record["entity"]["kind"] == "device"));
    assert_eq!(receipt.records, records.len() as u64);
    assert!(session
        .export(&["device"], &destination, Cancellation::default())
        .is_err());
    assert_eq!(std::fs::read(&destination).unwrap(), bytes);
    let cancelled = Cancellation::default();
    cancelled.cancel();
    let cancelled_path = output.path().join("cancelled.jsonl");
    assert!(session
        .export(&["device"], &cancelled_path, cancelled)
        .is_err());
    assert!(!cancelled_path.exists());
    session.close();
    assert_eq!(std::fs::read(&destination).unwrap(), bytes);
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    std::fs::write(&source, b"{}").unwrap();
    let stale = output.path().join("stale.jsonl");
    assert!(session
        .export(&["device"], &stale, Cancellation::default())
        .is_err());
    assert!(!stale.exists());
}

#[test]
fn leftover_export_evidence_is_named_and_never_clobbered() {
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let destination = output.path().join("devices.jsonl");
    let evidence = output.path().join("devices.jsonl.evidence.sqlite");
    std::fs::write(&evidence, b"leftover").unwrap();
    let error = session
        .export(&["device"], &destination, Cancellation::default())
        .unwrap_err();
    let message = format!("{error:#}");
    assert!(
        message.contains(evidence.to_str().unwrap()) && message.contains("already exists"),
        "{message}"
    );
    assert_eq!(std::fs::read(&evidence).unwrap(), b"leftover");
    assert!(!destination.exists());
    std::fs::remove_file(&evidence).unwrap();
    std::fs::write(&destination, b"leftover").unwrap();
    let message = format!(
        "{:#}",
        session
            .export(&["device"], &destination, Cancellation::default())
            .unwrap_err()
    );
    assert!(
        message.contains(destination.to_str().unwrap()) && message.contains("already exists"),
        "{message}"
    );
    assert!(!evidence.exists());
    assert_eq!(std::fs::read(&destination).unwrap(), b"leftover");
}

#[test]
fn export_is_byte_stable_and_cites_published_evidence() {
    use sha2::{Digest, Sha256};
    let input = tempfile::tempdir().unwrap();
    let source = support::compile_design("designer-shuffle", input.path());
    let output = tempfile::tempdir().unwrap();
    let destination = output.path().join("target.jsonl");
    let evidence = output.path().join("target.jsonl.evidence.sqlite");
    let kinds = ["device", "cable", "rack", "relation"];
    let model_uri = format!(
        "file://{}",
        source.canonicalize().unwrap().to_str().unwrap()
    );
    let mut exports = Vec::new();
    for _ in 0..2 {
        let mut session = TargetSession::open(&source, &support::options(input.path())).unwrap();
        let receipt = session
            .export(&kinds, &destination, Cancellation::default())
            .unwrap();
        let bytes = std::fs::read(&destination).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(
            !text.contains("evidence.sqlite"),
            "export names the published evidence copy"
        );
        let saved = std::fs::read(&evidence).unwrap();
        let receipt = serde_json::to_value(&receipt).unwrap();
        let uri = receipt["evidence"]["uri"].as_str().unwrap().to_owned();
        assert_eq!(receipt["evidence"]["path"], evidence.to_str().unwrap());
        assert_eq!(receipt["evidence"]["bytes"], saved.len());
        let sha256 = format!("sha256:{:x}", Sha256::digest(&saved));
        assert_eq!(receipt["evidence"]["sha256"], sha256);
        let mut references = 0;
        for line in text.lines() {
            let record: serde_json::Value = serde_json::from_str(line).unwrap();
            let mut stack = vec![&record];
            while let Some(value) = stack.pop() {
                match value {
                    serde_json::Value::Object(map) => {
                        if let Some(found) = map.get("uri") {
                            assert_ne!(found, &serde_json::json!(uri));
                            assert_eq!(found, &serde_json::json!(model_uri));
                        } else if map.contains_key("selector") {
                            references += 1;
                            assert_eq!(map["evidence"], "materialized");
                            assert_eq!(map["sha256"], sha256.as_str());
                        }
                        stack.extend(map.values());
                    }
                    serde_json::Value::Array(items) => stack.extend(items),
                    _ => {}
                }
            }
        }
        assert!(references > 0);
        session.close();
        std::fs::remove_file(&destination).unwrap();
        std::fs::remove_file(&evidence).unwrap();
        exports.push(bytes);
    }
    assert!(exports[0] == exports[1], "two exports differ");
}

#[test]
fn exports_every_native_relation_once_with_evidence() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("explicit-relations", input.path());
    let output = tempfile::tempdir().unwrap();
    let destination = output.path().join("relations.jsonl");
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let receipt = session
        .export(&["relation"], &destination, Cancellation::default())
        .unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let mut kinds = std::collections::BTreeSet::new();
    for line in std::fs::read_to_string(&destination).unwrap().lines() {
        let mut record: serde_json::Value = serde_json::from_str(line).unwrap();
        assert!(record.get("evidence").is_some());
        kinds.insert(record["kind"].as_str().unwrap().to_owned());
        record.as_object_mut().unwrap().remove("evidence");
        assert!(
            seen.insert(record.to_string()),
            "duplicate exported relation: {record}"
        );
    }
    assert!(receipt.records > 0);
    assert_eq!(receipt.records, seen.len() as u64);
    assert!(kinds.contains("physical_cable"));
    assert!(kinds.contains("fabric_link"));
}

#[test]
fn programming_brief_groups_repeated_specs_and_keeps_runtime_unknown() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let summary = session.describe(Cancellation::default()).unwrap();
    let brief = session.programming_brief(Cancellation::default()).unwrap();
    assert_eq!(brief["format"], "computwin.target-programming-brief.v1");
    assert_eq!(brief["version"], 1);
    assert_eq!(brief["snapshot"], summary.value()["snapshot"]);
    assert_eq!(brief["runtime"]["state"], "unknown");
    let groups = brief["hardware_groups"].as_array().unwrap();
    assert!(!groups.is_empty());
    let grouped: u64 = groups
        .iter()
        .map(|group| group["count"].as_u64().unwrap())
        .sum();
    assert_eq!(
        grouped,
        summary.value()["summary"]["devices"].as_u64().unwrap()
            + summary.value()["summary"]["internal_components"]
                .as_u64()
                .unwrap()
    );
    std::fs::write(&source, b"{}").unwrap();
    assert!(session.programming_brief(Cancellation::default()).is_err());
}

#[test]
fn same_size_model_mutation_blocks_brief_and_export() {
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let mut bytes = std::fs::read(&source).unwrap();
    let original_length = bytes.len();
    bytes[5] ^= 1;
    std::fs::write(&source, &bytes).unwrap();
    assert_eq!(
        std::fs::metadata(&source).unwrap().len(),
        original_length as u64
    );
    assert!(session.programming_brief(Cancellation::default()).is_err());
    let destination = output.path().join("stale.jsonl");
    assert!(session
        .export(&["device"], &destination, Cancellation::default())
        .is_err());
    assert!(!destination.exists());
}

#[cfg(unix)]
#[test]
fn durable_evidence_reopens_exact_source_reference_after_session_closes() {
    use sha2::{Digest, Sha256};
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let mut session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let brief = session.programming_brief(Cancellation::default()).unwrap();
    let group = brief["hardware_groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["entity_kind"] == "device")
        .unwrap();
    let reference = &group["example"]["source_refs"][0];
    let destination = output.path().join("evidence.sqlite");
    let receipt = session
        .export_evidence(&destination, Cancellation::default())
        .unwrap();
    assert_eq!(receipt.format, "computwin.target-evidence.v1");
    assert_eq!(receipt.version, 1);
    assert_eq!(receipt.original_uri, reference["uri"].as_str().unwrap());
    assert_eq!(
        receipt.snapshot_fingerprint,
        brief["snapshot"]["fingerprint"].as_str().unwrap()
    );
    let bytes = std::fs::read(&destination).unwrap();
    assert_eq!(receipt.bytes, bytes.len() as u64);
    assert_eq!(
        receipt.sha256,
        format!("sha256:{:x}", Sha256::digest(&bytes))
    );
    assert_eq!(receipt.sha256, reference["sha256"].as_str().unwrap());
    session.close();
    assert_eq!(std::fs::read(&destination).unwrap(), bytes);
}

#[cfg(unix)]
#[test]
fn durable_evidence_rejects_staleness_cancellation_and_existing_paths() {
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let existing = output.path().join("existing.sqlite");
    std::fs::write(&existing, b"caller data").unwrap();
    assert!(session
        .export_evidence(&existing, Cancellation::default())
        .is_err());
    assert_eq!(std::fs::read(&existing).unwrap(), b"caller data");
    let cancelled = Cancellation::default();
    cancelled.cancel();
    let absent = output.path().join("cancelled.sqlite");
    assert!(session.export_evidence(&absent, cancelled).is_err());
    assert!(!absent.exists());
    let mut changed = std::fs::read(&source).unwrap();
    changed[5] ^= 1;
    std::fs::write(&source, changed).unwrap();
    let stale = output.path().join("stale.sqlite");
    assert!(session
        .export_evidence(&stale, Cancellation::default())
        .is_err());
    assert!(!stale.exists());
}

#[test]
fn description_is_versioned_and_shared_resolve_is_v1() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let description = session.describe(Cancellation::default()).unwrap();
    assert_eq!(
        description.value()["format"],
        "computwin.target-description.v1"
    );
    assert_eq!(description.value()["version"], 1);
    assert_eq!(description.value()["query_contract_version"], 1);
    assert!(description.value().get("contract_version").is_none());
    assert_eq!(description.value()["runtime"]["state"], "unknown");
    let groups = description.value()["hardware_groups"]
        .as_array()
        .expect("describe must expose grouped programming facts");
    assert!(groups.len() >= 2);
    for group in groups {
        assert!(!group["example"]["source_refs"]
            .as_array()
            .unwrap()
            .is_empty());
    }
    let resolve = session.resolve_metadata(Cancellation::default()).unwrap();
    assert_eq!(resolve.value()["contract_version"], 1);
    assert!(resolve.value().get("format").is_none());
    assert!(resolve.value().get("hardware_groups").is_none());
    assert_eq!(description.value()["snapshot"], resolve.value()["snapshot"]);
    assert_eq!(
        description.value()["authority"],
        resolve.value()["authority"]
    );
}

#[test]
fn export_records_are_byte_identical_across_destinations() {
    let input = tempfile::tempdir().unwrap();
    let source = support::compile_design("designer-shuffle", input.path());
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let destinations = [
        first.path().join("target.jsonl"),
        second.path().join("renamed-export.jsonl"),
    ];
    let session = TargetSession::open(&source, &support::options(input.path())).unwrap();
    let mut exports = Vec::new();
    for destination in &destinations {
        let receipt = session
            .export(
                &["device", "cable", "relation"],
                destination,
                Cancellation::default(),
            )
            .unwrap();
        let receipt = serde_json::to_value(&receipt).unwrap();
        let bytes = std::fs::read(destination).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        for name in [
            "target.jsonl",
            "renamed-export.jsonl",
            "evidence.json",
            "evidence.sqlite",
        ] {
            assert!(!text.contains(name), "an exported record names {name}");
        }
        let mut materialized = 0;
        for line in text.lines() {
            let record: serde_json::Value = serde_json::from_str(line).unwrap();
            let mut stack = vec![&record];
            while let Some(value) = stack.pop() {
                match value {
                    serde_json::Value::Object(map) => {
                        if map.contains_key("selector") && !map.contains_key("uri") {
                            materialized += 1;
                            assert_eq!(map["evidence"], "materialized");
                            assert_eq!(map["sha256"], receipt["evidence"]["sha256"]);
                        }
                        stack.extend(map.values());
                    }
                    serde_json::Value::Array(items) => stack.extend(items),
                    _ => {}
                }
            }
        }
        assert!(materialized > 0);
        exports.push(bytes);
    }
    assert!(
        exports[0] == exports[1],
        "exports to two destinations differ"
    );
}

#[test]
fn frozen_term_helpers_do_not_check_disk_or_poison_session() {
    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let session = TargetSession::open_frozen(&source, &support::options(input.path())).unwrap();
    let handle = session.snapshot_handle().unwrap();
    let list = |kind: &str| {
        let req = serde_json::json!({
            "contract_version": 1,
            "snapshot": handle,
            "kinds": [kind],
            "page_size": 100,
        });
        session
            .query("list", &req.to_string(), Cancellation::default())
            .unwrap()
            .value()
            .clone()
    };
    let components = list("internal_component");
    let ic = &components["items"][0]["entity"];
    let ic_path = format!(
        "{}/{}",
        ic["owner_path"].as_str().unwrap(),
        ic["component_id"].as_str().unwrap()
    );
    let ports = list("fabric_port");
    let port = &ports["items"][0]["entity"];
    let device_path = port["device_path"].as_str().unwrap().to_owned();
    let port_path = port["path"].as_str().unwrap().to_owned();

    // Mutate both model.sqlite and its seal on disk while the frozen session is open.
    let mut bytes = std::fs::read(&source).unwrap();
    bytes[5] ^= 1;
    std::fs::write(&source, bytes).unwrap();
    let seal = input.path().join(fabric_engine::model_store::SEAL_FILE);
    std::fs::write(&seal, b"{}").unwrap();

    assert!(session.captured_term_model().unwrap().is_some());
    assert!(session.internal_component_at(&ic_path).unwrap().is_some());
    assert!(
        session
            .read_term_model(Cancellation::default(), |model| Ok(model.terms.len()))
            .unwrap()
            .unwrap()
            > 0
    );
    assert!(session
        .visit_owned_term_views(Cancellation::default(), |_, _| Ok(()))
        .unwrap());
    assert!(session
        .visit_owned_term_cables(Cancellation::default(), |_, _, _, _| Ok(()))
        .unwrap());
    assert_eq!(
        session
            .read_term_port_owner(&port_path, Cancellation::default(), |device, _, _| Ok(
                device.path.clone()
            ))
            .unwrap()
            .as_deref(),
        Some(device_path.as_str())
    );
    assert!(session
        .term_fabric_port_links(&device_path, &port_path, Cancellation::default())
        .unwrap()
        .is_some());

    // Subsequent describe and query must still succeed without being poisoned.
    assert!(session.describe(Cancellation::default()).is_ok());
    let req = serde_json::json!({
        "contract_version": 1,
        "snapshot": handle,
        "kinds": ["device"],
        "page_size": 2,
    });
    assert!(session
        .query("list", &req.to_string(), Cancellation::default())
        .is_ok());

    // Explicit verify_current detects the disk change and marks the session stale.
    assert!(session.verify_current(Cancellation::default()).is_err());
    assert!(session.describe(Cancellation::default()).is_err());
    assert!(session.captured_term_model().is_err());
    assert!(session.internal_component_at(&ic_path).is_err());
    assert!(session
        .read_term_model(Cancellation::default(), |model| Ok(model.terms.len()))
        .is_err());
    assert!(session
        .visit_owned_term_views(Cancellation::default(), |_, _| Ok(()))
        .is_err());
    assert!(session
        .visit_owned_term_cables(Cancellation::default(), |_, _, _, _| Ok(()))
        .is_err());
    assert!(session
        .read_term_port_owner(&port_path, Cancellation::default(), |device, _, _| Ok(
            device.path.clone()
        ))
        .is_err());
    assert!(session
        .term_fabric_port_links(&device_path, &port_path, Cancellation::default())
        .is_err());

    // Strict (non-frozen) sessions must still detect on-disk mutations in these helpers.
    let strict_dir = tempfile::tempdir().unwrap();
    let strict_source = support::copy_fixture("scoped-entities", strict_dir.path());
    let strict = TargetSession::open(&strict_source, &support::options(strict_dir.path())).unwrap();
    std::fs::write(&strict_source, b"{}").unwrap();
    assert!(strict.captured_term_model().is_err());
}

#[test]
fn target_session_query_and_term_session_enforce_page_size_and_payload_limits() {
    use fabric_dev_context::{
        pagination::PageError,
        target_session::{TargetSessionError, MAX_PAGE_SIZE},
        term_session::{TermSession, TermSessionError},
    };

    let input = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", input.path());
    let opts = support::options(input.path());
    let session = TargetSession::open(&source, &opts).unwrap();
    let handle = session.snapshot_handle().unwrap();

    let too_large = serde_json::json!({
        "contract_version": 1,
        "snapshot": handle,
        "kinds": ["device"],
        "page_size": MAX_PAGE_SIZE + 1,
    });
    let err = session
        .query("list", &too_large.to_string(), Cancellation::default())
        .unwrap_err();
    assert!(
        matches!(
            err.downcast_ref::<TargetSessionError>(),
            Some(TargetSessionError::InvalidQueryRequest(_))
        ),
        "expected InvalidQueryRequest for page_size > MAX_PAGE_SIZE, got {err:#}"
    );

    let padding = "x".repeat(262_145);
    let oversized_request = serde_json::json!({
        "contract_version": 1,
        "snapshot": handle,
        "kinds": ["device"],
        "owner_path": padding,
    });
    let err = session
        .query(
            "list",
            &oversized_request.to_string(),
            Cancellation::default(),
        )
        .unwrap_err();
    assert!(
        matches!(
            err.downcast_ref::<TargetSessionError>(),
            Some(TargetSessionError::InvalidQueryRequest(_))
        ),
        "expected InvalidQueryRequest for >256KiB request, got {err:#}"
    );

    // Direct TermSession::list_entities also enforces MAX_PAGE_SIZE.
    let term = TermSession::open(&source, &opts, false).unwrap();
    let req: fabric_dev_context::generated::RtListComponentsRequest =
        serde_json::from_value(serde_json::json!({
            "contract_version": 1,
            "snapshot": term.snapshot_handle(),
            "kinds": ["device"],
            "page_size": MAX_PAGE_SIZE + 1,
        }))
        .unwrap();
    let err = term
        .list_entities(&req, Cancellation::default())
        .unwrap_err();
    assert!(
        matches!(err, TermSessionError::Page(PageError::InvalidPageSize)),
        "expected PageError::InvalidPageSize, got {err:?}"
    );
}
