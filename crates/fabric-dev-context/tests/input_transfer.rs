#![cfg(unix)]

use crate::support;

use fabric_dev_context::{
    input::{CaptureLimits, InputCapture, InputError, InputErrorKind, InputRole, TransferLimits},
    resolve::capture_machine,
    resource_policy::ResourcePolicy,
    service::Cancellation,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::{Path, PathBuf},
};

const WIRE_LIMIT: usize = 1024 * 1024;

fn wire_limits(max_bytes: usize) -> TransferLimits {
    TransferLimits {
        max_bytes,
        max_metadata_bytes: WIRE_LIMIT,
    }
}

#[test]
fn transfer_retains_bytes_roles_aliases_and_directory_facts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let entry = root.join("machine.yaml");
    let alias = root.join("entry-alias.yaml");
    fs::write(&entry, [0, 255, 10, 128, 1]).unwrap();
    fs::write(root.join("ignored.txt"), b"directory-only member").unwrap();
    symlink("machine.yaml", &alias).unwrap();
    let mut original =
        InputCapture::new(std::slice::from_ref(&root), CaptureLimits::default()).unwrap();
    original.read_file(&alias, InputRole::Entry).unwrap();
    original.read_file(&entry, InputRole::Helper).unwrap();
    original.read_file(&entry, InputRole::Catalog).unwrap();
    original.read_directory(&root).unwrap();
    let payload = original.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    let mut received = InputCapture::decode_transfer(
        &payload,
        std::slice::from_ref(&root),
        CaptureLimits::default(),
        wire_limits(WIRE_LIMIT),
        Cancellation::default(),
    )
    .unwrap();
    assert_eq!(original.input_digest(), received.input_digest());
    assert_eq!(
        serde_json::to_value(original.dependencies()).unwrap(),
        serde_json::to_value(received.dependencies()).unwrap()
    );
    assert_eq!(
        payload,
        received.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap()
    );
    fs::remove_file(&entry).unwrap();
    assert_eq!(
        &*received.read_file(&alias, InputRole::Entry).unwrap(),
        &[0, 255, 10, 128, 1],
        "receipt retains the worker's exact bytes instead of reopening paths"
    );
}

fn receive(payload: &[u8], roots: &[PathBuf]) -> Result<InputCapture, InputError> {
    InputCapture::decode_transfer(
        payload,
        roots,
        CaptureLimits::default(),
        wire_limits(WIRE_LIMIT),
        Cancellation::default(),
    )
}

fn rejected(result: Result<InputCapture, InputError>) -> InputError {
    match result {
        Ok(_) => panic!("unexpected accepted transfer"),
        Err(error) => error,
    }
}

fn single_file(root: &Path, cancel: Cancellation) -> InputCapture {
    fs::write(root.join("one.yaml"), b"abc").unwrap();
    let mut capture =
        InputCapture::with_cancellation(&[root.to_path_buf()], CaptureLimits::default(), cancel)
            .unwrap();
    capture
        .read_file(&root.join("one.yaml"), InputRole::Entry)
        .unwrap();
    capture
}

// Independent byte fixture: it does not call the production encoder or decoder.
fn count(out: &mut Vec<u8>, value: u64) {
    out.extend(value.to_be_bytes());
}

fn blob(out: &mut Vec<u8>, value: &[u8]) {
    count(out, value.len() as u64);
    out.extend(value);
}

fn prefix(root: &Path) -> Vec<u8> {
    let mut out = b"RTIC0001\x01".to_vec();
    count(&mut out, 1);
    blob(&mut out, root.as_os_str().as_bytes());
    out
}

fn file_record(out: &mut Vec<u8>, path: &Path, bytes: &[u8], roles: u8) {
    blob(out, path.as_os_str().as_bytes());
    blob(out, bytes);
    out.push(roles);
}

fn binding(out: &mut Vec<u8>, requested: &Path, canonical: &Path, kind: u8) {
    blob(out, requested.as_os_str().as_bytes());
    blob(out, canonical.as_os_str().as_bytes());
    out.push(kind);
}

fn golden(root: &Path) -> (Vec<u8>, String) {
    let path = root.join("one.yaml");
    let uri = url::Url::from_file_path(&path).unwrap().to_string();
    let facts = json!({
        "capture_version":1,
        "records":[{"kind":"file","uri":uri,"sha256":"sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","bytes":"3","roles":["entry"]}],
        "bindings":[{"requested_uri":uri,"canonical_uri":uri,"kind":"file"}]
    });
    let digest = format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(&facts).unwrap())
    );
    let mut out = prefix(root);
    count(&mut out, 1);
    file_record(&mut out, &path, b"abc", 2);
    count(&mut out, 0);
    count(&mut out, 1);
    binding(&mut out, &path, &path, 1);
    blob(&mut out, digest.as_bytes());
    (out, digest)
}

#[test]
fn private_wire_matches_independent_golden_bytes_and_digest() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let capture = single_file(&root, Cancellation::default());
    let (expected, digest) = golden(&root);
    assert_eq!(capture.input_digest(), digest);
    assert_eq!(
        capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap(),
        expected
    );
    drop(capture);
    assert_eq!(receive(&expected, &[root]).unwrap().input_digest(), digest);
}

#[test]
fn noncanonical_requested_path_spellings_survive() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join("source % # é.yaml");
    fs::write(&path, b"raw path bytes").unwrap();
    fs::create_dir(root.join("inner")).unwrap();
    let spelled = root.join("inner/../").join(path.file_name().unwrap());
    let mut capture =
        InputCapture::new(std::slice::from_ref(&root), CaptureLimits::default()).unwrap();
    capture.read_file(&spelled, InputRole::Entry).unwrap();
    let payload = capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    assert!(payload
        .windows(spelled.as_os_str().as_bytes().len())
        .any(|bytes| bytes == spelled.as_os_str().as_bytes()));
    let mut received = receive(&payload, &[root]).unwrap();
    assert_eq!(
        payload,
        received.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap()
    );
    fs::remove_file(&path).unwrap();
    assert_eq!(
        &*received.read_file(&spelled, InputRole::Entry).unwrap(),
        b"raw path bytes"
    );
}

#[test]
fn receiver_limits_cover_wire_bytes_file_bytes_records_and_aliases() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let mut capture = single_file(&root, Cancellation::default());
    for name in ["alias-a", "alias-b"] {
        symlink("one.yaml", root.join(name)).unwrap();
        capture
            .read_file(&root.join(name), InputRole::Entry)
            .unwrap();
    }
    let aliases = capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    assert_eq!(
        rejected(InputCapture::decode_transfer(
            &aliases,
            std::slice::from_ref(&root),
            CaptureLimits {
                max_bytes: 3,
                max_records: 2
            },
            wire_limits(WIRE_LIMIT),
            Cancellation::default()
        ))
        .kind,
        InputErrorKind::ResourceLimit
    );
    capture.read_directory(&root).unwrap();
    let payload = capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    for (limits, wire) in [
        (CaptureLimits::default(), payload.len() - 1),
        (
            CaptureLimits {
                max_bytes: 2,
                max_records: 10,
            },
            WIRE_LIMIT,
        ),
        (
            CaptureLimits {
                max_bytes: 3,
                max_records: 4,
            },
            WIRE_LIMIT,
        ),
    ] {
        assert_eq!(
            rejected(InputCapture::decode_transfer(
                &payload,
                std::slice::from_ref(&root),
                limits,
                wire_limits(wire),
                Cancellation::default()
            ))
            .kind,
            InputErrorKind::ResourceLimit
        );
    }
    let exact = CaptureLimits {
        max_bytes: 3,
        max_records: 5,
    };
    InputCapture::decode_transfer(
        &payload,
        std::slice::from_ref(&root),
        exact,
        wire_limits(payload.len()),
        Cancellation::default(),
    )
    .unwrap();
    assert_eq!(
        capture.encode_transfer(wire_limits(payload.len())).unwrap(),
        payload
    );
    assert_eq!(
        capture
            .encode_transfer(wire_limits(payload.len() - 1))
            .unwrap_err()
            .kind,
        InputErrorKind::ResourceLimit
    );
    for bad in [0, usize::MAX] {
        assert_eq!(
            capture.encode_transfer(wire_limits(bad)).unwrap_err().kind,
            InputErrorKind::InvalidArgument
        );
        assert_eq!(
            rejected(InputCapture::decode_transfer(
                &payload,
                std::slice::from_ref(&root),
                exact,
                wire_limits(bad),
                Cancellation::default()
            ))
            .kind,
            InputErrorKind::InvalidArgument
        );
    }
}

#[test]
fn all_truncations_unknown_formats_trailing_bytes_and_overflow_counts_fail() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    single_file(&root, Cancellation::default());
    let (payload, _) = golden(&root);
    for end in 0..payload.len() {
        assert!(
            receive(&payload[..end], std::slice::from_ref(&root)).is_err(),
            "accepted prefix length {end}"
        );
    }
    for index in [0, 7, 8, payload.len() - 1] {
        let mut bad = payload.clone();
        bad[index] ^= 0xff;
        assert!(receive(&bad, std::slice::from_ref(&root)).is_err());
    }
    let mut extra = payload;
    extra.push(0);
    assert!(rejected(receive(&extra, std::slice::from_ref(&root)))
        .message
        .contains("trailing"));
    let mut huge = prefix(&root);
    count(&mut huge, u64::MAX);
    assert_eq!(
        rejected(receive(&huge, std::slice::from_ref(&root))).kind,
        InputErrorKind::ResourceLimit
    );
    let mut huge_file = prefix(&root);
    count(&mut huge_file, 1);
    blob(&mut huge_file, root.join("one.yaml").as_os_str().as_bytes());
    count(&mut huge_file, u64::MAX);
    assert_eq!(
        rejected(receive(&huge_file, &[root])).kind,
        InputErrorKind::ResourceLimit
    );
}

#[test]
fn roles_paths_bindings_and_digest_are_checked_before_publication() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    single_file(&root, Cancellation::default());
    let path = root.join("one.yaml");
    for roles in [0, 8, 255] {
        let mut bad = prefix(&root);
        count(&mut bad, 1);
        file_record(&mut bad, &path, b"abc", roles);
        assert!(rejected(receive(&bad, std::slice::from_ref(&root)))
            .message
            .contains("roles"));
    }
    for wrong in [
        PathBuf::from("relative.yaml"),
        root.join("../one.yaml"),
        root.join("a\0b"),
    ] {
        let mut bad = prefix(&root);
        count(&mut bad, 1);
        file_record(&mut bad, &wrong, b"abc", 2);
        assert_eq!(
            rejected(receive(&bad, std::slice::from_ref(&root))).kind,
            InputErrorKind::DependencyUntracked
        );
    }
    for mode in ["missing", "unknown_target", "wrong_kind", "duplicate"] {
        let mut bad = prefix(&root);
        count(&mut bad, 1);
        file_record(&mut bad, &path, b"abc", 2);
        count(&mut bad, 0);
        count(
            &mut bad,
            match mode {
                "missing" => 0,
                "duplicate" => 2,
                _ => 1,
            },
        );
        if mode != "missing" {
            let target = if mode == "unknown_target" {
                root.join("missing.yaml")
            } else {
                path.clone()
            };
            binding(
                &mut bad,
                &path,
                &target,
                if mode == "wrong_kind" { 2 } else { 1 },
            );
            if mode == "duplicate" {
                binding(&mut bad, &path, &path, 1);
            }
        }
        assert_eq!(
            rejected(receive(&bad, std::slice::from_ref(&root))).kind,
            InputErrorKind::DependencyUntracked,
            "{mode}"
        );
    }
    let (mut bad, _) = golden(&root);
    let offset = bad.len() - 1;
    bad[offset] = if bad[offset] == b'0' { b'1' } else { b'0' };
    assert!(rejected(receive(&bad, &[root])).message.contains("digest"));
}

#[test]
fn duplicate_unordered_and_conflicting_content_records_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for names in [["a", "a"], ["b", "a"]] {
        let mut bad = prefix(&root);
        count(&mut bad, 2);
        for name in names {
            file_record(&mut bad, &root.join(name), b"", 2);
        }
        assert!(rejected(receive(&bad, std::slice::from_ref(&root)))
            .message
            .contains("unique and sorted"));
    }
    let path = root.join("same");
    let mut bad = prefix(&root);
    count(&mut bad, 1);
    file_record(&mut bad, &path, b"", 2);
    count(&mut bad, 1);
    blob(&mut bad, path.as_os_str().as_bytes());
    assert!(rejected(receive(&bad, &[root]))
        .message
        .contains("both file and directory"));
}

#[test]
fn directory_names_kinds_and_member_counts_are_checked() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for (names, kind) in [
        (vec![".."], 1),
        (vec!["nested/file"], 1),
        (vec![""], 1),
        (vec!["a", "a"], 1),
        (vec!["z", "a"], 1),
        (vec!["a"], 9),
    ] {
        let mut bad = prefix(&root);
        count(&mut bad, 0);
        count(&mut bad, 1);
        blob(&mut bad, root.as_os_str().as_bytes());
        count(&mut bad, names.len() as u64);
        for name in names {
            blob(&mut bad, name.as_bytes());
            bad.push(kind);
        }
        assert_eq!(
            rejected(receive(&bad, std::slice::from_ref(&root))).kind,
            InputErrorKind::DependencyUntracked
        );
    }
    let mut huge = prefix(&root);
    count(&mut huge, 0);
    count(&mut huge, 1);
    blob(&mut huge, root.as_os_str().as_bytes());
    count(&mut huge, u64::MAX);
    assert_eq!(
        rejected(receive(&huge, &[root])).kind,
        InputErrorKind::ResourceLimit
    );
}

#[test]
fn receiver_root_set_is_authoritative_including_symlink_retargets() {
    let temp = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let foreign = other.path().canonicalize().unwrap();
    let capture = single_file(&root, Cancellation::default());
    let payload = capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    assert_eq!(
        rejected(receive(&payload, std::slice::from_ref(&foreign))).kind,
        InputErrorKind::RootDenied
    );
    assert_eq!(
        rejected(receive(&payload, &[root.clone(), foreign.clone()])).kind,
        InputErrorKind::RootDenied
    );
    let mut bad = prefix(&root);
    count(&mut bad, 1);
    file_record(&mut bad, &foreign.join("one.yaml"), b"abc", 2);
    assert_eq!(
        rejected(receive(&bad, std::slice::from_ref(&root))).kind,
        InputErrorKind::RootDenied
    );
    let link = foreign.join("allowed-link");
    symlink(&root, &link).unwrap();
    receive(&payload, std::slice::from_ref(&link)).unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&foreign, &link).unwrap();
    assert_eq!(
        rejected(receive(&payload, &[link])).kind,
        InputErrorKind::RootDenied
    );
}

#[test]
fn entry_catalog_and_helper_changes_during_transfer_are_stale() {
    for role in [InputRole::Entry, InputRole::Catalog, InputRole::Helper] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("input.yaml");
        fs::write(&path, b"first").unwrap();
        let mut capture =
            InputCapture::new(std::slice::from_ref(&root), CaptureLimits::default()).unwrap();
        capture.read_file(&path, role).unwrap();
        let payload = capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
        fs::write(&path, b"later").unwrap();
        assert_eq!(
            rejected(receive(&payload, std::slice::from_ref(&root))).kind,
            InputErrorKind::InputChanged
        );
        fs::remove_file(&path).unwrap();
        assert_eq!(
            rejected(receive(&payload, std::slice::from_ref(&root))).kind,
            InputErrorKind::InputChanged
        );
        fs::create_dir(&path).unwrap();
        assert_eq!(
            rejected(receive(&payload, &[root])).kind,
            InputErrorKind::InputChanged
        );
    }
}

#[test]
fn directory_changes_and_same_content_symlink_retargets_are_stale() {
    for mutation in [
        "add",
        "remove",
        "rename",
        "symlink_file",
        "symlink_directory",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let directory = root.join("catalog");
        fs::create_dir(&directory).unwrap();
        for name in ["target-a", "target-b"] {
            fs::write(root.join(name), b"same bytes").unwrap();
        }
        fs::create_dir(root.join("dir-a")).unwrap();
        fs::create_dir(root.join("dir-b")).unwrap();
        fs::write(directory.join("note.txt"), b"uncaptured contents").unwrap();
        symlink("../target-a", directory.join("link.txt")).unwrap();
        symlink("../dir-a", directory.join("subdir")).unwrap();
        let mut capture =
            InputCapture::new(std::slice::from_ref(&root), CaptureLimits::default()).unwrap();
        capture.read_directory(&directory).unwrap();
        let payload = capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
        fs::write(
            directory.join("note.txt"),
            b"editing unconsumed bytes is allowed",
        )
        .unwrap();
        receive(&payload, std::slice::from_ref(&root)).unwrap();
        match mutation {
            "add" => fs::write(directory.join("new.yaml"), b"new member").unwrap(),
            "remove" => fs::remove_file(directory.join("note.txt")).unwrap(),
            "rename" => {
                fs::rename(directory.join("note.txt"), directory.join("renamed.txt")).unwrap()
            }
            "symlink_file" => {
                fs::remove_file(directory.join("link.txt")).unwrap();
                symlink("../target-b", directory.join("link.txt")).unwrap();
            }
            "symlink_directory" => {
                fs::remove_file(directory.join("subdir")).unwrap();
                symlink("../dir-b", directory.join("subdir")).unwrap();
            }
            _ => unreachable!(),
        }
        assert_eq!(
            rejected(receive(&payload, &[root])).kind,
            InputErrorKind::InputChanged,
            "{mutation}"
        );
    }
}

#[test]
fn external_requested_alias_does_not_widen_authorized_content_roots() {
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let alias = outside.path().join("alias.yaml");
    fs::write(root.join("one.yaml"), b"abc").unwrap();
    symlink(root.join("one.yaml"), &alias).unwrap();
    let mut capture =
        InputCapture::new(std::slice::from_ref(&root), CaptureLimits::default()).unwrap();
    capture.read_file(&alias, InputRole::Entry).unwrap();
    let payload = capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    receive(&payload, std::slice::from_ref(&root)).unwrap();
    fs::remove_file(&alias).unwrap();
    fs::write(&alias, b"abc").unwrap();
    assert_eq!(
        rejected(receive(&payload, &[root])).kind,
        InputErrorKind::InputChanged
    );
}

#[test]
fn failed_or_cancelled_attempts_do_not_export_and_receipt_owns_its_cancellation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let producer = Cancellation::default();
    let capture = single_file(&root, producer.clone());
    let payload = capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    producer.cancel();
    assert_eq!(
        capture
            .encode_transfer(wire_limits(WIRE_LIMIT))
            .unwrap_err()
            .kind,
        InputErrorKind::Cancelled
    );
    let consumer = Cancellation::default();
    let received = InputCapture::decode_transfer(
        &payload,
        std::slice::from_ref(&root),
        CaptureLimits::default(),
        wire_limits(WIRE_LIMIT),
        consumer.clone(),
    )
    .unwrap();
    received.verify_unchanged().unwrap();
    consumer.cancel();
    assert_eq!(
        received.verify_unchanged().unwrap_err().kind,
        InputErrorKind::Cancelled
    );
    received
        .verify_unchanged_with_cancellation(Cancellation::default())
        .unwrap();
    assert_eq!(
        rejected(InputCapture::decode_transfer(
            &payload,
            std::slice::from_ref(&root),
            CaptureLimits::default(),
            wire_limits(WIRE_LIMIT),
            consumer
        ))
        .kind,
        InputErrorKind::Cancelled
    );
    let mut failed =
        InputCapture::new(std::slice::from_ref(&root), CaptureLimits::default()).unwrap();
    assert!(failed
        .read_file(&root.join("missing"), InputRole::Entry)
        .is_err());
    assert_eq!(
        failed
            .encode_transfer(wire_limits(WIRE_LIMIT))
            .unwrap_err()
            .kind,
        InputErrorKind::SourceNotFound
    );
}

#[test]
fn real_native_snapshots_export_the_entry_and_seal_closure() {
    for (entry, changed) in [
        ("model.sqlite", "model.sqlite"),
        ("model.sqlite", "trust/model.sqlite.json"),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let model = support::copy_fixture("two-host", &root);
        assert_eq!(model, root.join(entry));
        let options = support::options(&root);
        let captured = capture_machine(
            &root.join(entry),
            None,
            &options,
            ResourcePolicy::Enforced,
            Cancellation::default(),
        )
        .unwrap();
        let snapshot = captured.snapshot();
        let payload = snapshot
            .encode_input_transfer(wire_limits(WIRE_LIMIT))
            .unwrap();
        let received = receive(&payload, &options.roots).unwrap();
        assert_eq!(
            serde_json::to_value(snapshot.dependencies()).unwrap(),
            serde_json::to_value(received.dependencies()).unwrap()
        );
        let facts = serde_json::to_value(received.dependencies()).unwrap();
        assert_eq!(facts.as_array().unwrap().len(), 2);
        assert!(facts.as_array().unwrap().iter().any(|record| record["uri"]
            .as_str()
            .is_some_and(|uri| uri.ends_with(changed))));
        let mut bytes = fs::read(root.join(changed)).unwrap();
        bytes.push(b'\n');
        fs::write(root.join(changed), bytes).unwrap();
        assert_eq!(
            rejected(receive(&payload, &options.roots)).kind,
            InputErrorKind::InputChanged
        );
    }
}

#[test]
fn repeated_directory_identities_have_an_independent_metadata_ceiling() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for n in 0..40 {
        fs::write(root.join(format!("member-{n:02}")), b"unconsumed").unwrap();
    }
    let mut capture =
        InputCapture::new(std::slice::from_ref(&root), CaptureLimits::default()).unwrap();
    capture.read_directory(&root).unwrap();
    let payload = capture.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    let tiny = TransferLimits {
        max_bytes: payload.len(),
        max_metadata_bytes: 128,
    };
    assert_eq!(
        capture.encode_transfer(tiny).unwrap_err().kind,
        InputErrorKind::ResourceLimit
    );
    assert_eq!(
        rejected(InputCapture::decode_transfer(
            &payload,
            &[root],
            CaptureLimits::default(),
            tiny,
            Cancellation::default()
        ))
        .kind,
        InputErrorKind::ResourceLimit
    );
}

#[test]
fn report_only_transfer_encoding_preserves_complete_wire_and_metadata_hashes() {
    use fabric_dev_context::resource_policy::ResourcePolicy;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let enforced = single_file(&root, Cancellation::default());
    let expected = enforced.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    let mut reported = InputCapture::with_resource_policy(
        std::slice::from_ref(&root),
        CaptureLimits::default(),
        ResourcePolicy::ReportOnly,
        Cancellation::default(),
    )
    .unwrap();
    reported
        .read_file(&root.join("one.yaml"), InputRole::Entry)
        .unwrap();
    for limits in [
        TransferLimits {
            max_bytes: 1,
            max_metadata_bytes: WIRE_LIMIT,
        },
        TransferLimits {
            max_bytes: WIRE_LIMIT,
            max_metadata_bytes: 1,
        },
        TransferLimits {
            max_bytes: 1,
            max_metadata_bytes: 1,
        },
    ] {
        assert_eq!(
            enforced.encode_transfer(limits).unwrap_err().kind,
            InputErrorKind::ResourceLimit
        );
        assert_eq!(reported.encode_transfer(limits).unwrap(), expected);
    }
}

#[test]
fn report_only_transfer_import_preserves_receiver_authority_and_freshness() {
    use fabric_dev_context::resource_policy::ResourcePolicy;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let mut original = single_file(&root, Cancellation::default());
    let helper = root.join("helper.bin");
    fs::write(&helper, b"helper bytes").unwrap();
    symlink("one.yaml", root.join("alias.yaml")).unwrap();
    original.read_file(&helper, InputRole::Helper).unwrap();
    original
        .read_file(&root.join("alias.yaml"), InputRole::Catalog)
        .unwrap();
    original.read_directory(&root).unwrap();
    let payload = original.encode_transfer(wire_limits(WIRE_LIMIT)).unwrap();
    let tiny = CaptureLimits {
        max_bytes: 1,
        max_records: 1,
    };
    let tiny_wire = TransferLimits {
        max_bytes: 1,
        max_metadata_bytes: 1,
    };
    for (capture_limits, transfer_limits) in [
        (tiny, wire_limits(WIRE_LIMIT)),
        (
            CaptureLimits::default(),
            TransferLimits {
                max_bytes: 1,
                max_metadata_bytes: WIRE_LIMIT,
            },
        ),
        (
            CaptureLimits::default(),
            TransferLimits {
                max_bytes: WIRE_LIMIT,
                max_metadata_bytes: 1,
            },
        ),
        (tiny, tiny_wire),
    ] {
        assert_eq!(
            rejected(InputCapture::decode_transfer(
                &payload,
                std::slice::from_ref(&root),
                capture_limits,
                transfer_limits,
                Cancellation::default(),
            ))
            .kind,
            InputErrorKind::ResourceLimit
        );
        let received = InputCapture::decode_transfer_with_resource_policy(
            &payload,
            std::slice::from_ref(&root),
            capture_limits,
            transfer_limits,
            ResourcePolicy::ReportOnly,
            Cancellation::default(),
        )
        .unwrap();
        assert_eq!(received.input_digest(), original.input_digest());
        assert_eq!(
            serde_json::to_value(received.dependencies()).unwrap(),
            serde_json::to_value(original.dependencies()).unwrap()
        );
        assert_eq!(received.encode_transfer(tiny_wire).unwrap(), payload);
    }
    let decode = |bytes: &[u8], roots: &[PathBuf], cancel| {
        InputCapture::decode_transfer_with_resource_policy(
            bytes,
            roots,
            tiny,
            tiny_wire,
            ResourcePolicy::ReportOnly,
            cancel,
        )
    };
    let mut trailing = payload.clone();
    trailing.push(0);
    assert_eq!(
        rejected(decode(
            &trailing,
            std::slice::from_ref(&root),
            Cancellation::default()
        ))
        .kind,
        InputErrorKind::DependencyUntracked
    );
    let mut bad_digest = payload.clone();
    let last = bad_digest.last_mut().unwrap();
    *last = if *last == b'0' { b'1' } else { b'0' };
    assert_eq!(
        rejected(decode(
            &bad_digest,
            std::slice::from_ref(&root),
            Cancellation::default()
        ))
        .kind,
        InputErrorKind::DependencyUntracked
    );
    let other = tempfile::tempdir().unwrap();
    assert_eq!(
        rejected(decode(
            &payload,
            &[other.path().canonicalize().unwrap()],
            Cancellation::default()
        ))
        .kind,
        InputErrorKind::RootDenied
    );
    let cancel = Cancellation::default();
    cancel.cancel();
    assert_eq!(
        rejected(decode(&payload, std::slice::from_ref(&root), cancel)).kind,
        InputErrorKind::Cancelled
    );
    fs::write(&helper, b"changed helper bytes").unwrap();
    assert_eq!(
        rejected(decode(
            &payload,
            std::slice::from_ref(&root),
            Cancellation::default()
        ))
        .kind,
        InputErrorKind::InputChanged
    );
}
