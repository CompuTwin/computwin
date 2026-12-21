//! RT-ARCH-375: committed fixtures never carry a capture host's absolute paths.
//!
//! Persisted native labels are project-relative (RT-ARCH-337, RT-ARCH-343). A
//! fixture captured with a pod or workstation path (`/scratch/slot-N/...`,
//! `/private/tmp/...`, `/tmp/.tmpXXXX`, `/Users/...`) either fails reload with
//! `NativeSourcePathError` or silently pins one checkout's location into a
//! golden. This guard scans every file under `tests/fixtures` and fails on any
//! such needle unless the file is listed in `DOCUMENTED_HOST_PATHS`.
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Host-path prefixes that only ever come from the machine that ran a capture.
const HOST_PATH_NEEDLES: [&str; 4] = ["/scratch/", "/private/tmp/", "/tmp/.tmp", "/Users/"];

/// Documented legitimate occurrences: `(path relative to tests/fixtures,
/// needle, rationale)`. Each entry needs a rationale explaining why the bytes
/// are not a host path baked in by a capture (for example, a fixture that
/// deliberately carries an absolute label to prove its typed rejection).
/// Empty as of RT-ARCH-375 (2026-10-20).
const DOCUMENTED_HOST_PATHS: &[(&str, &str, &str)] = &[];

fn files(root: &Path, out: &mut Vec<PathBuf>) {
    let metadata =
        fs::symlink_metadata(root).unwrap_or_else(|e| panic!("inspect {}: {e}", root.display()));
    assert!(
        !metadata.file_type().is_symlink(),
        "fixture symlink is not permitted: {}",
        root.display()
    );
    let mut entries: Vec<_> = fs::read_dir(root)
        .unwrap_or_else(|e| panic!("read {}: {e}", root.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let metadata = fs::symlink_metadata(&path)
            .unwrap_or_else(|e| panic!("inspect {}: {e}", path.display()));
        assert!(
            !metadata.file_type().is_symlink(),
            "fixture symlink is not permitted: {}",
            path.display()
        );
        if metadata.is_dir() {
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

// Git is authoritative only when this is the repository's fixture directory.
// Without that provenance (for example in an archive), scan everything.
fn is_untracked_python_cache(root: &Path, path: &Path) -> bool {
    if path.extension().and_then(|s| s.to_str()) != Some("pyc")
        || !path.components().any(|c| c.as_os_str() == "__pycache__")
    {
        return false;
    }
    let output = match Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(root)
        .output()
    {
        Ok(output) if output.status.success() => output,
        _ => return false,
    };
    let top = match std::str::from_utf8(&output.stdout) {
        Ok(s) => PathBuf::from(s.trim_end()),
        Err(_) => return false,
    };
    if fs::canonicalize(&top.join("tests/fixtures")).ok() != fs::canonicalize(root).ok() {
        return false;
    }
    match Command::new("git")
        .args(["ls-files", "--error-unmatch", "--"])
        .arg(path)
        .current_dir(root)
        .output()
    {
        Ok(result) => result.status.code() == Some(1),
        Err(_) => false,
    }
}

/// Every `(relative path, needle)` occurrence under `root` that is not documented.
fn undocumented_host_paths(
    root: &Path,
    documented: &[(&str, &str, &str)],
) -> Vec<(String, &'static str)> {
    let mut all = Vec::new();
    files(root, &mut all);
    let mut found = Vec::new();
    for path in all {
        if is_untracked_python_cache(root, &path) {
            continue;
        }
        let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for needle in HOST_PATH_NEEDLES {
            if contains(&bytes, needle.as_bytes())
                && !documented
                    .iter()
                    .any(|(file, allowed, _)| *file == relative && *allowed == needle)
            {
                found.push((relative.clone(), needle));
            }
        }
    }
    found
}

#[test]
fn committed_fixtures_carry_no_capture_host_paths() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let mut count = Vec::new();
    files(&root, &mut count);
    assert!(
        count.len() > 100,
        "fixture walk found only {} files under {}",
        count.len(),
        root.display()
    );
    for (file, needle, rationale) in DOCUMENTED_HOST_PATHS {
        assert!(
            !rationale.trim().is_empty(),
            "{file}: undocumented exclusion"
        );
        assert!(
            contains(&fs::read(root.join(file)).unwrap(), needle.as_bytes()),
            "{file}: stale exclusion for {needle}"
        );
    }
    let found = undocumented_host_paths(&root, DOCUMENTED_HOST_PATHS);
    assert!(
        found.is_empty(),
        "committed fixtures contain capture-host absolute paths; recapture them with \
         project-relative labels (see RT-ARCH-375): {found:?}"
    );
}

#[test]
fn host_path_scanner_detects_each_needle_and_honors_only_exact_exclusions() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rt375-fixture-host-paths");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("nested")).unwrap();
    fs::write(root.join("clean.json"), br#"{"path":"design.v"}"#).unwrap();
    // Literal host paths, independent of `HOST_PATH_NEEDLES`, so dropping or
    // weakening a needle fails here.
    let planted = [
        ("/scratch/slot-25/src/design.json", "/scratch/"),
        ("/private/tmp/claude-501/design.json", "/private/tmp/"),
        ("/tmp/.tmpAbC123/design.json", "/tmp/.tmp"),
        ("/Users/someone/scm/design.json", "/Users/"),
    ];
    for (index, (label, _)) in planted.iter().enumerate() {
        fs::write(
            root.join("nested").join(format!("planted-{index}.json")),
            format!(r#"{{"path":"{label}"}}"#),
        )
        .unwrap();
    }
    let found = undocumented_host_paths(&root, &[]);
    assert_eq!(
        found,
        planted
            .iter()
            .enumerate()
            .map(|(index, (_, needle))| (format!("nested/planted-{index}.json"), *needle))
            .collect::<Vec<_>>()
    );
    // An exclusion covers exactly its file and needle, nothing else.
    let found = undocumented_host_paths(
        &root,
        &[("nested/planted-0.json", "/scratch/", "scanner self-test")],
    );
    assert_eq!(found.len(), planted.len() - 1);
    assert!(!found
        .iter()
        .any(|(file, _)| file == "nested/planted-0.json"));
    let found = undocumented_host_paths(
        &root,
        &[("nested/planted-0.json", "/Users/", "wrong needle")],
    );
    assert_eq!(found.len(), planted.len());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn untracked_python_cache_does_not_hide_tracked_fixture_content() {
    use std::process::Command;
    let repo = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rt687-tracked-fixtures");
    let _ = fs::remove_dir_all(&repo);
    fs::create_dir_all(repo.join("tests/fixtures/__pycache__")).unwrap();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    let fixtures = repo.join("tests/fixtures");
    fs::write(
        fixtures.join("__pycache__/tracked.pyc"),
        b"/Users/tracked/path",
    )
    .unwrap();
    assert!(Command::new("git")
        .args(["add", "-f", "tests/fixtures/__pycache__/tracked.pyc"])
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    fs::write(
        fixtures.join("__pycache__/generated.pyc"),
        b"/Users/generated/path",
    )
    .unwrap();
    assert_eq!(
        undocumented_host_paths(&fixtures, &[]),
        vec![("__pycache__/tracked.pyc".to_owned(), "/Users/")]
    );
    fs::remove_dir_all(&repo).unwrap();
}

#[test]
fn archive_without_git_provenance_scans_python_cache() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rt687-archive-fixtures");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("__pycache__")).unwrap();
    fs::write(root.join("__pycache__/fixture.pyc"), b"/Users/fixture/path").unwrap();
    assert_eq!(
        undocumented_host_paths(&root, &[]),
        vec![("__pycache__/fixture.pyc".to_owned(), "/Users/")]
    );
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
fn assert_symlink_rejected(fixtures: &Path) {
    let error = std::panic::catch_unwind(|| undocumented_host_paths(fixtures, &[]))
        .expect_err("fixture symlink must be rejected");
    let message = error
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| error.downcast_ref::<&str>().copied())
        .unwrap_or("");
    assert!(
        message.contains("fixture symlink is not permitted"),
        "unexpected panic: {message}"
    );
}

#[cfg(unix)]
#[test]
fn fixture_symlink_with_host_path_target_is_rejected() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let fixtures = temp.path().join("fixtures");
    let destination = temp.path().join("Users/clean");
    fs::create_dir_all(&fixtures).unwrap();
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::write(&destination, b"clean").unwrap();
    symlink(&destination, fixtures.join("link")).unwrap();
    assert_symlink_rejected(&fixtures);
}

#[cfg(unix)]
#[test]
fn fixture_directory_symlinks_are_rejected_without_traversal() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let fixtures = temp.path().join("fixtures");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&fixtures).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("host-path"), b"/Users/outside").unwrap();
    for target in [&outside, &fixtures] {
        let link = fixtures.join("directory-link");
        symlink(target, &link).unwrap();
        assert_symlink_rejected(&fixtures);
        fs::remove_file(link).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn fixture_root_symlink_is_rejected() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let outside = temp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("clean"), b"clean").unwrap();
    let fixtures = temp.path().join("fixtures");
    symlink(&outside, &fixtures).unwrap();
    assert_symlink_rejected(&fixtures);
}
