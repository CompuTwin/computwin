use crate::support;
use fabric_dev_context::{
    input::InputErrorKind,
    native::NativeLoadError,
    resolve::{capture_machine, resolve_machine, ResolveError},
    resource_policy::ResourcePolicy,
    service::Cancellation,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use support::{copy_fixture, file_digest, fixture, options, write_raw_sealed};

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[test]
fn capture_and_resolve_machine_preserve_provenance_and_topology_presence() {
    for (name, expect_internal_topology) in [
        ("two-host", true),
        ("host-topology", true),
        ("topology-absent", false),
    ] {
        let path = fixture(name);
        let captured = support::capture(&path).unwrap();
        let snapshot = captured.snapshot();
        assert_eq!(snapshot.dependencies().len(), 2);
        let source = serde_json::to_value(snapshot.source()).unwrap();
        assert_eq!(source["kind"], "system_model");
        assert_eq!(source["version"], "1");
        assert_eq!(source["sha256"], file_digest(&path));

        let session = support::open_target(&path);
        let meta = session.resolve_metadata(Cancellation::default()).unwrap();
        let expected_coverage = if expect_internal_topology {
            "modeled"
        } else {
            "not_modeled"
        };
        assert_eq!(
            meta.value()["coverage"]["internal_topology"],
            expected_coverage,
            "{name}"
        );
    }
}

#[test]
fn fingerprints_bind_inputs_build_builtin_catalog_and_effective_options() {
    let temp = tempfile::tempdir().unwrap();
    let path = copy_fixture("topology-absent", temp.path());
    let mut config = options(temp.path());
    let first = capture_machine(
        &path,
        None,
        &config,
        ResourcePolicy::Enforced,
        Cancellation::default(),
    )
    .unwrap();
    config.roots.push(temp.path().join("trust"));
    config.roots.reverse();
    config.capture_limits.max_bytes *= 2;
    let equivalent = capture_machine(
        &path,
        None,
        &config,
        ResourcePolicy::Enforced,
        Cancellation::default(),
    )
    .unwrap();
    assert_eq!(first.fingerprint(), equivalent.fingerprint());

    let mut catalog =
        serde_json::to_value(fabric_model::breakout::default_connector_catalog()).unwrap();
    catalog.sort_all_objects();
    assert_eq!(
        first.snapshot().builtin_catalog_sha256(),
        digest(&serde_json::to_vec(&catalog).unwrap())
    );

    let mut different_engine = options(temp.path());
    different_engine.engine =
        serde_json::from_value(json!({"version":"native-test","build_id":"other-build"})).unwrap();
    let rebuilt = capture_machine(
        &path,
        None,
        &different_engine,
        ResourcePolicy::Enforced,
        Cancellation::default(),
    )
    .unwrap();
    assert_ne!(first.fingerprint(), rebuilt.fingerprint());
}

#[test]
fn query_freshness_uses_its_own_cancellation_after_resolution() {
    let temp = tempfile::tempdir().unwrap();
    let path = copy_fixture("topology-absent", temp.path());
    let cancel = Cancellation::default();
    let captured = capture_machine(
        &path,
        None,
        &options(temp.path()),
        ResourcePolicy::Enforced,
        cancel.clone(),
    )
    .unwrap();
    cancel.cancel();
    assert!(captured
        .snapshot()
        .verify_unchanged(Cancellation::default())
        .is_ok());
    let query_cancel = Cancellation::default();
    query_cancel.cancel();
    let err = captured
        .snapshot()
        .verify_unchanged(query_cancel)
        .unwrap_err();
    assert_eq!(err.kind, InputErrorKind::Cancelled);
}

#[test]
fn rejects_unsupported_formats_corrupt_seals_wrong_expected_hash_and_outside_roots() {
    let temp = tempfile::tempdir().unwrap();
    let json_path = temp.path().join("system-model.json");
    fs::write(&json_path, b"{}").unwrap();
    let err = capture_machine(
        &json_path,
        None,
        &options(temp.path()),
        ResourcePolicy::Enforced,
        Cancellation::default(),
    )
    .err()
    .expect("json must be rejected");
    assert!(matches!(
        err,
        ResolveError::Native(NativeLoadError::Unsupported(_))
    ));

    // Wrong expected_source_sha256 fails as InputChanged.
    let valid_dir = tempfile::tempdir().unwrap();
    let valid = copy_fixture("topology-absent", valid_dir.path());
    let wrong_hash = format!("sha256:{}", "0".repeat(64)).parse().unwrap();
    let err = capture_machine(
        &valid,
        Some(&wrong_hash),
        &options(valid_dir.path()),
        ResourcePolicy::Enforced,
        Cancellation::default(),
    )
    .err()
    .expect("wrong hash must fail");
    assert!(matches!(
        err,
        ResolveError::Native(NativeLoadError::Input(e)) if e.kind == InputErrorKind::InputChanged
    ));

    // Outside allowed roots is rejected.
    let other_root = tempfile::tempdir().unwrap();
    let err = capture_machine(
        &valid,
        None,
        &options(other_root.path()),
        ResourcePolicy::Enforced,
        Cancellation::default(),
    )
    .err()
    .expect("outside root must fail");
    assert!(matches!(
        err,
        ResolveError::Native(NativeLoadError::Input(e)) if e.kind == InputErrorKind::RootDenied
    ));

    // Corrupt SQLite bytes with a valid seal are rejected on decode.
    let raw_dir = tempfile::tempdir().unwrap();
    let raw = write_raw_sealed(raw_dir.path(), b"not a sqlite database");
    assert!(resolve_machine(
        &raw,
        None,
        &options(raw_dir.path()),
        Cancellation::default()
    )
    .is_err());

    // Tampered seal is rejected at capture time.
    fs::write(
        valid_dir.path().join(fabric_engine::model_store::SEAL_FILE),
        b"{}",
    )
    .unwrap();
    let err = capture_machine(
        &valid,
        None,
        &options(valid_dir.path()),
        ResourcePolicy::Enforced,
        Cancellation::default(),
    )
    .err()
    .expect("corrupt seal must fail");
    assert!(matches!(
        err,
        ResolveError::Native(NativeLoadError::InvalidSource { .. })
    ));
}
