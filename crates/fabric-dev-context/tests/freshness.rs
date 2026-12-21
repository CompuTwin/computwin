use crate::support;
use fabric_dev_context::{service::Cancellation, target_session::TargetSession};
use serde_json::json;
use std::fs;

#[test]
fn foreign_session_handle_cannot_read_an_equivalent_native_snapshot() {
    let source = support::fixture("two-host");
    let opts = support::options(source.parent().unwrap());
    let first = TargetSession::open(&source, &opts).unwrap();
    let second = TargetSession::open(&source, &opts).unwrap();
    let own = first.snapshot_handle().unwrap();
    let other = second.snapshot_handle().unwrap();
    assert_eq!(own.fingerprint.as_str(), other.fingerprint.as_str());
    assert_ne!(own.session_id.as_str(), other.session_id.as_str());

    let req = json!({
        "contract_version": 1,
        "snapshot": own,
        "kinds": ["device"],
    });
    assert!(
        second
            .query("list", &req.to_string(), Cancellation::default())
            .is_err(),
        "an equivalent fingerprint must not authorize a foreign session handle"
    );
}

#[test]
fn stale_native_input_is_sticky_even_after_original_bytes_return() {
    let dir = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("two-host", dir.path());
    let original = fs::read(&source).unwrap();
    let session = TargetSession::open_frozen(&source, &support::options(dir.path())).unwrap();
    let mut mutated = original.clone();
    mutated[5] ^= 1;
    fs::write(&source, &mutated).unwrap();
    assert!(session.verify_current(Cancellation::default()).is_err());

    // Restoring original bytes must not revive a permanently invalidated session.
    fs::write(&source, &original).unwrap();
    assert!(session.describe(Cancellation::default()).is_err());
    assert!(session.verify_current(Cancellation::default()).is_err());
}

#[test]
fn entry_and_seal_changes_invalidate_active_sessions() {
    for changed in [
        fabric_engine::model_store::MODEL_FILE,
        fabric_engine::model_store::SEAL_FILE,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = support::copy_fixture("two-host", dir.path());
        let session = TargetSession::open(&source, &support::options(dir.path())).unwrap();
        assert!(session.describe(Cancellation::default()).is_ok());

        let target = dir.path().join(changed);
        let mut bytes = fs::read(&target).unwrap();
        bytes[0] ^= 1;
        fs::write(&target, &bytes).unwrap();

        assert!(
            session.describe(Cancellation::default()).is_err(),
            "modifying {changed} must fail describe"
        );
        let handle = session.snapshot_handle().unwrap();
        let req = json!({
            "contract_version": 1,
            "snapshot": handle,
            "kinds": ["device"],
        });
        assert!(
            session
                .query("list", &req.to_string(), Cancellation::default())
                .is_err(),
            "modifying {changed} must fail list"
        );
    }
}

#[test]
fn cancelled_reads_do_not_invalidate_session_and_close_is_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("two-host", dir.path());
    let mut session = TargetSession::open(&source, &support::options(dir.path())).unwrap();
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(session.describe(cancelled.clone()).is_err());
    assert!(session.resolve_metadata(cancelled).is_err());
    assert!(session.describe(Cancellation::default()).is_ok());

    session.close();
    assert!(session.describe(Cancellation::default()).is_err());
    assert!(session.resolve_metadata(Cancellation::default()).is_err());
    assert!(session.verify_current(Cancellation::default()).is_err());
}
