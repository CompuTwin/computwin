//! Integration tests for `racktwin validate --checks`.
//!
//! `apply_check_filter` in `fabric-cli/src/main.rs` filters the validation
//! report down to the requested `--checks` names for display. These tests
//! guard two failure modes that existed before the fix:
//!
//!  1. An unknown/typo'd check name silently produced an empty, vacuously
//!     passing report (exit 0) instead of erroring.
//!  2. Filtering to a subset of checks recomputed `passed` from just that
//!     subset, so filtering out the failing check(s) could flip an
//!     otherwise-failing validation to exit 0.
//!
//! Both must resolve against the FULL, unfiltered report: unknown names are
//! rejected before anything runs, and pass/fail (and thus exit code) is
//! always computed from the complete set of checks regardless of `--checks`.

use crate::common;

use common::{direct_project, failing_project};
use std::path::PathBuf;
use std::process::Command;

fn computwin() -> Command {
    // Cargo sets CARGO_BIN_EXE_<name> for integration tests of this crate.
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn example_project_path() -> PathBuf {
    common::workspace_root().join("examples/designs/minimal-leaf-spine/design.v")
}

#[test]
fn unknown_check_name_errors() {
    let project = example_project_path();

    let out = computwin()
        .args([
            "validate",
            project.to_str().unwrap(),
            "--checks",
            "definitely_not_a_check",
        ])
        .output()
        .expect("failed to run computwin validate");

    assert!(!out.status.success(), "unknown check name must fail");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unknown check"), "got: {stderr}");
}

/// A valid, known check name on the happy-path example must still exit 0
/// and produce the filtered, single-check display.
#[test]
fn valid_check_name_on_passing_project_still_exits_zero() {
    let project = example_project_path();

    let out = computwin()
        .args([
            "validate",
            project.to_str().unwrap(),
            "--checks",
            "graph.no_partitions",
        ])
        .output()
        .expect("failed to run computwin validate");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "valid --checks name on a passing project must exit 0.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("graph.no_partitions"),
        "expected the filtered check in output, got:\n{stdout}"
    );
}

/// `--checks` must not be able to flip a failing validation to exit 0 by
/// filtering display down to only the checks that happen to pass.
///
/// The fixture is the shipped OPG256 shared-NIC inventory: it fails `E2:NicCoverage` while
/// `graph.no_partitions` still passes.
#[test]
fn checks_filter_cannot_flip_a_failing_validate_to_passing() {
    let project = failing_project();

    // First, confirm the fixture actually fails plain `validate` (no filter).
    let plain = computwin()
        .args(["validate", project.to_str().unwrap()])
        .output()
        .expect("failed to run computwin validate (plain)");
    assert!(
        !plain.status.success(),
        "fixture must fail plain validate for this test to be meaningful.\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&plain.stdout),
        String::from_utf8_lossy(&plain.stderr),
    );

    // Filter down to a check that passes on the failing project. The overall
    // run still failed, so this must still exit non-zero: the filter is
    // display-only.
    let filtered = computwin()
        .args([
            "validate",
            project.to_str().unwrap(),
            "--checks",
            "graph.no_partitions",
        ])
        .output()
        .expect("failed to run computwin validate (filtered)");
    assert!(
        !filtered.status.success(),
        "--checks must not flip a failing validate to exit 0.\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&filtered.stdout),
        String::from_utf8_lossy(&filtered.stderr),
    );
}

/// Every invariant ID the checker can emit must be accepted by the `--checks`
/// name filter. The test consumes the formal checker's owning descriptors
/// directly, so adding or renaming a production invariant cannot require a
/// second copied list in the CLI test.
///
/// This doesn't require each invariant to actually fire on the fixture used —
/// `validate_check_filter_names` rejects unknown names up front, before any
/// filtering happens, so running each ID against a passing design is enough
/// to prove the name itself is recognized.
#[test]
fn every_invariant_id_the_checker_can_emit_passes_the_name_filter() {
    let project = example_project_path();
    for descriptor in fabric_verify::invariants::fabricdef_invariant_check_descriptors() {
        let id = descriptor.name();
        let out = computwin()
            .args(["validate", project.to_str().unwrap(), "--checks", id])
            .output()
            .unwrap_or_else(|e| panic!("failed to run computwin validate for {id}: {e}"));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !stderr.contains("unknown check"),
            "owner-registered invariant id '{id}' was rejected by the --checks name filter as \
             unknown.\nstderr:\n{stderr}"
        );
    }
}

/// `validate --checks "E2:NicCoverage"` on a project that actually fails E2
/// must run the check and show the finding (exit 1), not reject the name as
/// unknown.
#[test]
fn checks_filter_by_nic_coverage_runs_on_failing_project() {
    let project = failing_project();

    let out = computwin()
        .args([
            "validate",
            project.to_str().unwrap(),
            "--checks",
            "E2:NicCoverage",
        ])
        .output()
        .expect("failed to run computwin validate");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);

    assert!(
        !stderr.contains("unknown check"),
        "E2:NicCoverage must be recognized as a known check name.\nstderr:\n{stderr}"
    );
    assert!(
        !out.status.success(),
        "failing project must still fail validate when filtered to the failing check.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("E2:NicCoverage"),
        "expected the E2 finding in the filtered output, got:\n{stdout}"
    );
    // A passing project accepts the same filter.
    let passing_dir = tempfile::tempdir().expect("failed to create tempdir");
    let passing = direct_project(passing_dir.path());
    let ok = computwin()
        .args([
            "validate",
            passing.to_str().unwrap(),
            "--checks",
            "E2:NicCoverage",
        ])
        .output()
        .expect("failed to run computwin validate");
    assert!(ok.status.success());
}

/// RT-ARCH-772: graph.path_length_bound was a registered name that no
/// production suite ran, so filtering or denying warnings on it gave a
/// vacuous pass. The hop bound is RT_MAX_HOP_COUNT, enforced at compile and
/// admission; the phantom name is rejected like any unknown name.
#[test]
fn path_length_bound_is_not_an_accepted_check_name() {
    let project = example_project_path();
    let out = computwin()
        .args([
            "validate",
            project.to_str().unwrap(),
            "--checks",
            "graph.path_length_bound",
        ])
        .output()
        .expect("failed to run computwin validate");
    assert!(!out.status.success(), "the phantom check name must fail");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unknown check name 'graph.path_length_bound'"),
        "got: {stderr}"
    );

    let out = computwin()
        .args([
            "validate",
            project.to_str().unwrap(),
            "--deny-warning",
            "graph.path_length_bound",
            "--format",
            "json",
        ])
        .output()
        .expect("failed to run computwin validate");
    assert!(!out.status.success(), "the phantom denial name must fail");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unknown warning-denial check name 'graph.path_length_bound'"),
        "got: {stderr}"
    );
}

#[test]
fn validate_accepts_rederivation_and_opt_in_warning_denial_names() {
    let project = example_project_path();
    for flag in ["--checks", "--deny-warning"] {
        let out = computwin()
            .args([
                "validate",
                project.to_str().unwrap(),
                flag,
                "validate.rederivation",
            ])
            .output()
            .expect("failed to run computwin validate");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "{flag} validate.rederivation failed: {stderr}"
        );
    }
    for opt_in in [
        "graph.fabric_only_n_minus_1_resilience",
        "graph.fabric_only_n_minus_1_per_nic_resilience",
    ] {
        let out = computwin()
            .args([
                "validate",
                project.to_str().unwrap(),
                "--deny-warning",
                opt_in,
            ])
            .output()
            .expect("failed to run computwin validate");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "--deny-warning {opt_in} failed: {stderr}"
        );
    }
}
