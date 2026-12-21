//! Integration coverage for workspace timelines and reconciliation against
//! cable schedules exported from the saved desired model.

use std::path::{Path, PathBuf};
use std::process::Command;

fn computwin() -> Command {
    // Cargo sets CARGO_BIN_EXE_<name> for integration tests of this crate.
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

/// Repo root, resolved from CARGO_MANIFEST_DIR (crates/fabric-cli) rather
/// than relying on the test process's current directory.
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("failed to resolve workspace root")
}

fn minimal_project() -> PathBuf {
    workspace_root().join("examples/designs/minimal-leaf-spine/design.v")
}

fn assert_schedule_plan(workspace: &Path, matched: usize, missing: usize) {
    let out = computwin()
        .args(["plan", "-w"])
        .arg(workspace)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for line in [
        format!("Matched: {matched}"),
        format!("Missing: {missing}"),
        "Unexpected: 0".to_string(),
        "Conflicts: 0".to_string(),
    ] {
        assert!(
            stdout.lines().any(|actual| actual.trim() == line),
            "missing {line:?} in:\n{stdout}"
        );
    }
}

/// An identical cut sheet reconciles every cable. Removing one cable from
/// that same observation must report one missing link.
#[test]
fn identical_topology_reports_zero_drift_in_saved_workspace_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("artifacts");

    assert!(computwin()
        .args(["design"])
        .arg(minimal_project())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    let out = computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .arg("--cable-schedule")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "artifacts --cable-schedule failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let schedule = artifacts_dir.join("cable_schedule.csv");
    let csv = std::fs::read_to_string(&schedule).expect("read exported cable schedule");
    let rows: Vec<_> = csv.lines().collect();
    assert_eq!(rows.len(), 17, "one header and 16 cables are expected");

    let partial = tmp.path().join("partial.csv");
    std::fs::write(&partial, format!("{}\n", rows[..16].join("\n"))).unwrap();
    for (sheet, matched, missing) in [(&partial, 15, 1), (&schedule, 16, 0)] {
        let out = computwin()
            .arg("gather")
            .arg(sheet)
            .arg("-w")
            .arg(&ws)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "gather failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_schedule_plan(&ws, matched, missing);
    }

    let out = computwin()
        .args(["delta", "-w"])
        .arg(&ws)
        .args(["--from", "HEAD-desired", "--to", "HEAD-observed"])
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(
            "a term model's links are compared with an observation by `plan`, not by `delta`"
        ),
        "{stderr}"
    );
}

/// RT-ARCH-771 (XIAO retest of RT-ARCH-757): `gather` reads the tool's own
/// exported cable schedule as it is: each row's medium comes from its
/// `medium` cell, the projection's label and rack columns are recognized and
/// recorded as ignored, and a contradicting `--medium` is refused by row.
#[test]
fn gather_round_trips_its_own_schedule() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("artifacts");
    assert!(computwin()
        .args(["design"])
        .arg(minimal_project())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    let out = computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .arg("--cable-schedule")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let cable_schedule = artifacts_dir.join("cable_schedule.csv");

    // A --medium that contradicts the rows' own medium is refused by row.
    let out = computwin()
        .args(["gather"])
        .arg(&cable_schedule)
        .args(["--medium", "copper", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("row 2: medium 'fiber' contradicts --medium copper"),
        "{stderr}"
    );

    let out = computwin()
        .args(["gather"])
        .arg(&cable_schedule)
        .args(["-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("ignored columns: 8 (a_label, b_label, a_rack, a_u, b_rack, b_u, a_faceplate, b_faceplate)"),
        "{stdout}"
    );
    assert_schedule_plan(&ws, 16, 0);
}

/// XIAO retest of RT-ARCH-767: the leaf-to-spine links of a trunk harness
/// are assembly legs, listed only in `cable_assembly_schedule.csv` until the
/// cable schedule carried them, so a cut-sheet built from the tool's own
/// schedule reported every leg missing. The cable-harness fixture has only
/// legs (one 4-way fanout), so the schedule must list each leg and the
/// gathered observation must match the design with nothing missing.
#[test]
fn gather_round_trips_assembly_legs_through_the_schedule() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("artifacts");
    assert!(computwin()
        .args(["design"])
        .arg(workspace_root().join("tests/fixtures/verilog/cable-harness/design.v"))
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    let out = computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let schedule = std::fs::read_to_string(artifacts_dir.join("cable_schedule.csv")).unwrap();
    let legs: Vec<&str> = schedule.lines().skip(1).collect();
    assert_eq!(legs.len(), 4, "{schedule}");
    for (index, leg) in legs.iter().enumerate() {
        assert!(
            leg.starts_with(&format!("harness#a.{index}-b{index}.0,leaf,leaf/l{index},hosts[{index}]/server,hosts[{index}]/server/nic0,")),
            "{schedule}"
        );
    }
    let out = computwin()
        .args(["gather"])
        .arg(artifacts_dir.join("cable_schedule.csv"))
        .args(["-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_schedule_plan(&ws, 4, 0);
}

/// RT-ARCH-771: `delta` and `change log` reject an unknown `--format` as a
/// usage error instead of printing human output.
#[test]
fn delta_and_change_log_reject_unknown_formats() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    assert!(computwin()
        .args(["design"])
        .arg(minimal_project())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    let delta = computwin()
        .args(["delta", "-w"])
        .arg(&ws)
        .args(["--from", "HEAD-desired", "--to", "HEAD-desired"])
        .args(["--format", "yaml"])
        .output()
        .unwrap();
    let log = computwin()
        .args(["change", "log", "-w"])
        .arg(&ws)
        .args(["--format", "yaml"])
        .output()
        .unwrap();
    for (name, output) in [("delta", delta), ("change log", log)] {
        assert_eq!(output.status.code(), Some(2), "{name}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("invalid value 'yaml' for '--format"),
            "{name}: {stderr}"
        );
        assert!(output.stdout.is_empty(), "{name} printed output");
    }
}

/// RT-ARCH-771: reading the timeline never creates it.
#[test]
fn delta_and_baseline_show_create_no_timeline_files() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    assert!(computwin()
        .args(["design"])
        .arg(minimal_project())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    std::fs::remove_dir_all(ws.join("timeline")).unwrap();
    let delta = computwin().args(["delta", "-w"]).arg(&ws).output().unwrap();
    assert!(!delta.status.success());
    let stderr = String::from_utf8_lossy(&delta.stderr);
    assert!(stderr.contains("unknown ref: baseline"), "{stderr}");
    let baseline = computwin()
        .args(["baseline", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(baseline.status.success(), "{baseline:?}");
    assert!(String::from_utf8_lossy(&baseline.stderr).contains("no baseline pinned"));
    assert!(!ws.join("timeline").exists(), "a read created timeline/");
}
