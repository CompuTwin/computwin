use fabric_dev_context::{
    contract::{decode_typed, DecodeOptions},
    generated::RtDependency,
    input::{CaptureLimits, InputCapture, InputErrorKind, InputRole},
    service::Cancellation,
};
use serde_json::Value;
use std::fs;

#[test]
fn opaque_files_are_captured_by_exact_bytes_and_a_replacing_directory_changes_the_closure() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("reference.bin");
    fs::write(&path, [0xff, 0x00, 0x01]).unwrap();
    let mut capture =
        InputCapture::new(&[temp.path().to_path_buf()], CaptureLimits::default()).unwrap();
    assert_eq!(
        &*capture.read_file(&path, InputRole::Catalog).unwrap(),
        &[0xff, 0x00, 0x01]
    );
    let deps = records(&capture);
    assert_eq!(deps.len(), 1);
    assert_eq!(deps[0]["bytes"], "3");
    capture.verify_unchanged().unwrap();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
}

#[test]
#[cfg(unix)]
fn dangling_links_report_unsupported_capture_explicitly() {
    let temp = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("missing.bin", temp.path().join("dangling.bin")).unwrap();
    let mut capture =
        InputCapture::new(&[temp.path().to_path_buf()], CaptureLimits::default()).unwrap();
    assert_eq!(
        capture.read_directory(temp.path()).unwrap_err().kind,
        InputErrorKind::DependencyUntracked
    );
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::DependencyUntracked
    );
}

#[test]
fn repeated_reads_use_the_exact_first_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("machine.bin");
    fs::write(&source, b"first revision").unwrap();
    let mut capture =
        InputCapture::new(&[directory.path().to_path_buf()], CaptureLimits::default()).unwrap();
    let first = capture.read_file(&source, InputRole::Entry).unwrap();
    fs::write(&source, b"second revision").unwrap();
    let second = capture.read_file(&source, InputRole::Catalog).unwrap();
    assert_eq!(&*first, b"first revision");
    assert_eq!(
        &*second, b"first revision",
        "a native loader must not reopen a newer revision"
    );
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
    fs::remove_file(&source).unwrap();
    assert_eq!(
        &*capture.read_file(&source, InputRole::Entry).unwrap(),
        b"first revision"
    );
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
}

fn records(capture: &InputCapture) -> Vec<Value> {
    capture
        .dependencies()
        .into_iter()
        .map(|record| {
            let raw = serde_json::to_string(&record).unwrap();
            decode_typed::<RtDependency>(&raw, DecodeOptions::default()).unwrap();
            serde_json::from_str(&raw).unwrap()
        })
        .collect()
}

#[test]
#[cfg(unix)]
fn uri_edge_characters_preserve_file_and_directory_dependency_records() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let directory = root.join("dependencies []^|");
    fs::create_dir(&directory).unwrap();
    let file = directory.join("entry % # ? é.bin");
    fs::write(&file, b"exact bytes").unwrap();
    let mut capture = InputCapture::new(&[root.clone()], CaptureLimits::default()).unwrap();
    capture.read_file(&file, InputRole::Entry).unwrap();
    capture.read_directory(&directory).unwrap();
    let values = records(&capture);
    assert_eq!(values.len(), 3);
    let expected_directory = format!("file://{}/dependencies%20%5B%5D%5E%7C", root.display());
    for value in values {
        let uri = if value["kind"] == "directory_entry" {
            value["directory_uri"].as_str().unwrap()
        } else {
            value["uri"].as_str().unwrap()
        };
        if value["kind"] == "file" {
            assert_eq!(
                uri,
                format!("{expected_directory}/entry%20%25%20%23%20%3F%20%C3%A9.bin")
            );
            assert_eq!(url::Url::parse(uri).unwrap().to_file_path().unwrap(), file);
            assert_eq!(value["bytes"], "11");
        } else {
            assert_eq!(uri, expected_directory);
        }
    }
    capture.verify_unchanged().unwrap();
}

#[test]
fn directory_changes_are_detected_without_hashing_unconsumed_file_contents() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("note.txt"), "a").unwrap();
    let mut capture = InputCapture::new(&[path.to_path_buf()], CaptureLimits::default()).unwrap();
    assert_eq!(capture.read_directory(path).unwrap().entries.len(), 1);
    fs::write(path.join("note.txt"), "b").unwrap();
    capture.verify_unchanged().unwrap();
    fs::write(path.join("new.bin"), b"new").unwrap();
    assert_eq!(capture.read_directory(path).unwrap().entries.len(), 1);
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
    let mut fresh = InputCapture::new(&[path.to_path_buf()], CaptureLimits::default()).unwrap();
    fresh.read_directory(path).unwrap();
    fs::remove_file(path.join("note.txt")).unwrap();
    assert_eq!(
        fresh.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
}

#[test]
fn digests_are_order_independent_and_records_preserve_exact_bytes_and_roles() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let a = root.join("space % # é.bin");
    let b = root.join("empty.bin");
    fs::write(&a, b"abc").unwrap();
    fs::write(&b, b"").unwrap();
    let limits = CaptureLimits {
        max_bytes: 3,
        max_records: 5,
    };
    let mut first = InputCapture::new(&[root.to_path_buf()], limits).unwrap();
    first.read_file(&a, InputRole::Entry).unwrap();
    first.read_file(&b, InputRole::Catalog).unwrap();
    first.read_file(&a, InputRole::Helper).unwrap();
    first.read_directory(root).unwrap();
    let mut second = InputCapture::new(&[root.to_path_buf()], limits).unwrap();
    second.read_directory(root).unwrap();
    second.read_file(&a, InputRole::Helper).unwrap();
    second.read_file(&b, InputRole::Catalog).unwrap();
    second.read_file(&a, InputRole::Entry).unwrap();
    assert_eq!(first.input_digest(), second.input_digest());
    let records = records(&first);
    assert_eq!(records.len(), 5);
    let abc = records.iter().find(|value| value["bytes"] == "3").unwrap();
    assert_eq!(
        abc["sha256"],
        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(abc["roles"], serde_json::json!(["entry", "helper"]));
    assert!(abc["uri"]
        .as_str()
        .unwrap()
        .contains("space%20%25%20%23%20%C3%A9.bin"));
    first.verify_unchanged().unwrap();
}

#[test]
fn byte_record_and_alias_limits_reject_without_partial_native_success() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("one.bin");
    fs::write(&file, b"abc").unwrap();
    let mut bytes = InputCapture::new(
        &[root.to_path_buf()],
        CaptureLimits {
            max_bytes: 2,
            max_records: 10,
        },
    )
    .unwrap();
    assert_eq!(
        bytes.read_file(&file, InputRole::Entry).unwrap_err().kind,
        InputErrorKind::ResourceLimit
    );
    assert!(bytes.dependencies().is_empty());
    assert_eq!(
        bytes.verify_unchanged().unwrap_err().kind,
        InputErrorKind::ResourceLimit,
        "ignoring a failed read must not make a partial capture publishable"
    );
    let mut entries = InputCapture::new(
        &[root.to_path_buf()],
        CaptureLimits {
            max_bytes: 100,
            max_records: 1,
        },
    )
    .unwrap();
    assert_eq!(
        entries.read_directory(root).unwrap_err().kind,
        InputErrorKind::ResourceLimit
    );
    let mut files = InputCapture::new(
        &[root.to_path_buf()],
        CaptureLimits {
            max_bytes: 100,
            max_records: 1,
        },
    )
    .unwrap();
    files.read_file(&file, InputRole::Entry).unwrap();
    files.read_file(&file, InputRole::Helper).unwrap();
    fs::write(root.join("two.bin"), b"a").unwrap();
    assert_eq!(
        files
            .read_file(&root.join("two.bin"), InputRole::Catalog)
            .unwrap_err()
            .kind,
        InputErrorKind::ResourceLimit
    );
    assert_eq!(files.dependencies().len(), 1);
}

#[test]
fn cancellation_is_checked_on_reads_and_freshness_checks() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("input.yaml");
    fs::write(&path, b"abc").unwrap();
    let cancel = Cancellation::default();
    let mut capture = InputCapture::with_cancellation(
        &[temp.path().to_path_buf()],
        CaptureLimits::default(),
        cancel.clone(),
    )
    .unwrap();
    capture.read_file(&path, InputRole::Entry).unwrap();
    std::thread::spawn(move || cancel.cancel()).join().unwrap();
    assert_eq!(
        capture.read_file(&path, InputRole::Entry).unwrap_err().kind,
        InputErrorKind::Cancelled
    );
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::Cancelled
    );
}

#[test]
fn replacing_a_root_does_not_make_old_open_handles_look_current() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    fs::create_dir(&root).unwrap();
    let path = root.join("machine.yaml");
    fs::write(&path, b"old").unwrap();
    let mut capture = InputCapture::new(&[root.clone()], CaptureLimits::default()).unwrap();
    capture.read_file(&path, InputRole::Entry).unwrap();
    fs::rename(&root, temp.path().join("previous-root")).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(&path, b"new").unwrap();
    assert_eq!(
        &*capture.read_file(&path, InputRole::Entry).unwrap(),
        b"old"
    );
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
}

/// RT-ARCH-769: a root replaced by a same-content directory is not the
/// root the capture was taken under.
#[test]
fn verify_unchanged_rejects_a_replaced_root_directory() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    fs::create_dir(&root).unwrap();
    let path = root.join("machine.yaml");
    fs::write(&path, b"same").unwrap();
    let mut capture = InputCapture::new(&[root.clone()], CaptureLimits::default()).unwrap();
    capture.read_file(&path, InputRole::Entry).unwrap();
    fs::rename(&root, temp.path().join("previous-root")).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(&path, b"same").unwrap();
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
}

/// RT-ARCH-769 review: a root replaced by a symlink to another root
/// collapses into that root when the roots are reopened; the capture's
/// root set changed even though every surviving root kept its identity.
#[cfg(unix)]
#[test]
fn verify_unchanged_rejects_a_root_replaced_by_a_symlink_to_another_root() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let path = a.join("machine.yaml");
    fs::write(&path, b"same").unwrap();
    let mut capture = InputCapture::new(&[a.clone(), b.clone()], CaptureLimits::default()).unwrap();
    capture.read_file(&path, InputRole::Entry).unwrap();
    fs::rename(&b, temp.path().join("previous-b")).unwrap();
    symlink(&a, &b).unwrap();
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
}

// APFS on the development Mac rejects these filenames before the reader can
// see them. The representation check is also tested without filesystem I/O in
// input.rs; this test exercises actual Linux directory enumeration.
#[cfg(target_os = "linux")]
#[test]
fn non_utf8_filesystem_entries_fail_explicitly() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join(OsString::from_vec(vec![0xff])),
        b"not representable",
    )
    .unwrap();
    let mut capture =
        InputCapture::new(&[temp.path().to_path_buf()], CaptureLimits::default()).unwrap();
    assert_eq!(
        capture.read_directory(temp.path()).unwrap_err().kind,
        InputErrorKind::DependencyUntracked
    );
}

#[cfg(unix)]
#[test]
fn root_containment_and_symlink_retargeting_are_tracked() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("allowed");
    let sibling = temp.path().join("allowed_extra");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("outside.bin"), b"outside").unwrap();
    fs::write(root.join("a.yaml"), b"same").unwrap();
    fs::write(root.join("b.yaml"), b"same").unwrap();
    let mut capture = InputCapture::new(&[root.clone()], CaptureLimits::default()).unwrap();
    assert_eq!(
        capture
            .read_file(&sibling.join("outside.bin"), InputRole::Entry)
            .unwrap_err()
            .kind,
        InputErrorKind::RootDenied
    );
    symlink(sibling.join("outside.bin"), root.join("escape.yaml")).unwrap();
    let mut capture = InputCapture::new(&[root.clone()], CaptureLimits::default()).unwrap();
    assert_eq!(
        capture
            .read_file(&root.join("escape.yaml"), InputRole::Entry)
            .unwrap_err()
            .kind,
        InputErrorKind::RootDenied
    );
    let mut capture = InputCapture::new(&[root.clone()], CaptureLimits::default()).unwrap();
    assert_eq!(
        capture.read_directory(&root).unwrap_err().kind,
        InputErrorKind::RootDenied
    );
    fs::remove_file(root.join("escape.yaml")).unwrap();
    symlink("a.yaml", root.join("alias.yaml")).unwrap();
    let mut capture = InputCapture::new(&[root.clone()], CaptureLimits::default()).unwrap();
    capture
        .read_file(&root.join("alias.yaml"), InputRole::Entry)
        .unwrap();
    capture.verify_unchanged().unwrap();
    fs::remove_file(root.join("alias.yaml")).unwrap();
    symlink("b.yaml", root.join("alias.yaml")).unwrap();
    assert_eq!(
        capture.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
    let mut listing = InputCapture::new(&[root.clone()], CaptureLimits::default()).unwrap();
    listing.read_directory(&root).unwrap();
    fs::remove_file(root.join("alias.yaml")).unwrap();
    symlink("a.yaml", root.join("alias.yaml")).unwrap();
    assert_eq!(
        listing.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
    let mut limited = InputCapture::new(
        &[root.clone()],
        CaptureLimits {
            max_bytes: 4,
            max_records: 1,
        },
    )
    .unwrap();
    limited
        .read_file(&root.join("a.yaml"), InputRole::Entry)
        .unwrap();
    assert_eq!(
        limited
            .read_file(&root.join("alias.yaml"), InputRole::Entry)
            .unwrap_err()
            .kind,
        InputErrorKind::ResourceLimit
    );
}

#[cfg(unix)]
#[test]
fn unrepresentable_names_fail_explicitly() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join(" "), b"not representable").unwrap();
    let mut capture = InputCapture::new(&[root.to_path_buf()], CaptureLimits::default()).unwrap();
    assert_eq!(
        capture.read_directory(root).unwrap_err().kind,
        InputErrorKind::DependencyUntracked
    );
}

#[test]
fn report_only_capture_preserves_exact_bytes_memberships_and_freshness() {
    use fabric_dev_context::resource_policy::ResourcePolicy;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let entry = root.join("entry.bin");
    let helper = root.join("helper.bin");
    let original = [0, 255, 10, 128, 1];
    fs::write(&entry, original).unwrap();
    fs::write(&helper, b"captured helper").unwrap();
    let tiny = CaptureLimits {
        max_bytes: 1,
        max_records: 1,
    };
    let mut reported = InputCapture::with_resource_policy(
        std::slice::from_ref(&root),
        tiny,
        ResourcePolicy::ReportOnly,
        Cancellation::default(),
    )
    .unwrap();
    let mut ordinary =
        InputCapture::new(std::slice::from_ref(&root), CaptureLimits::default()).unwrap();
    for capture in [&mut reported, &mut ordinary] {
        assert_eq!(
            &*capture.read_file(&entry, InputRole::Entry).unwrap(),
            &original
        );
        capture.read_file(&entry, InputRole::Catalog).unwrap();
        capture.read_file(&helper, InputRole::Helper).unwrap();
        assert_eq!(capture.read_directory(&root).unwrap().entries.len(), 2);
        capture.verify_unchanged().unwrap();
    }
    assert_eq!(reported.input_digest(), ordinary.input_digest());
    assert_eq!(
        serde_json::to_value(reported.dependencies()).unwrap(),
        serde_json::to_value(ordinary.dependencies()).unwrap()
    );
    let mut enforced = InputCapture::new(std::slice::from_ref(&root), tiny).unwrap();
    assert_eq!(
        enforced
            .read_file(&entry, InputRole::Entry)
            .unwrap_err()
            .kind,
        InputErrorKind::ResourceLimit
    );
    fs::write(&entry, b"longer changed bytes").unwrap();
    assert_eq!(
        reported.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
    fs::write(&entry, original).unwrap();
    reported.verify_unchanged().unwrap();
    fs::write(root.join("new-member"), b"new").unwrap();
    assert_eq!(
        reported.verify_unchanged().unwrap_err().kind,
        InputErrorKind::InputChanged
    );
    fs::remove_file(root.join("new-member")).unwrap();
    reported.verify_unchanged().unwrap();

    let outside = tempfile::tempdir().unwrap();
    let denied = outside.path().join("outside.bin");
    fs::write(&denied, b"outside").unwrap();
    let mut confined = InputCapture::with_resource_policy(
        std::slice::from_ref(&root),
        tiny,
        ResourcePolicy::ReportOnly,
        Cancellation::default(),
    )
    .unwrap();
    assert_eq!(
        confined
            .read_file(&denied, InputRole::Entry)
            .unwrap_err()
            .kind,
        InputErrorKind::RootDenied
    );
    let cancel = Cancellation::default();
    let mut cancelled = InputCapture::with_resource_policy(
        std::slice::from_ref(&root),
        tiny,
        ResourcePolicy::ReportOnly,
        cancel.clone(),
    )
    .unwrap();
    cancel.cancel();
    assert_eq!(
        cancelled
            .read_file(&entry, InputRole::Entry)
            .unwrap_err()
            .kind,
        InputErrorKind::Cancelled
    );
}
