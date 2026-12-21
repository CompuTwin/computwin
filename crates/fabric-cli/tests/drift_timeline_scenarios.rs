use std::process::Command;

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

#[test]
fn change_apply_then_log_lists_the_change() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let intent = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/designs/minimal-leaf-spine/design.v"
    );
    // Apply a change to a fresh workspace (no prior design), so base=None → genesis.
    // open_or_create in cmd_change creates the workspace dir automatically.
    assert!(computwin()
        .args(["change", "apply", "-w"])
        .arg(&ws)
        .args(["-m", "genesis", intent])
        .status()
        .unwrap()
        .success());

    let out = computwin()
        .args(["change", "log", "-w"])
        .arg(&ws)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(
        s.contains("\"message\""),
        "log json should list changes: {s}"
    );
}

#[test]
fn capture_observed_appends_a_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let intent = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/designs/minimal-leaf-spine/design.v"
    );
    let cutsheet = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/cutsheets/sample_cutsheet.csv"
    );
    let devices = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/cutsheets/sample_devices.json"
    );
    let st = computwin()
        .args(["design", intent, "-w"])
        .arg(&ws)
        .status()
        .unwrap();
    assert!(st.success());

    // `capture --observed` snapshots the latest GATHERED observed state, so a
    // real gather must happen first (Review-ID: DRF-1).
    let st = computwin()
        .args([
            "gather",
            cutsheet,
            "--devices",
            devices,
            "--medium",
            "fiber",
            "-w",
        ])
        .arg(&ws)
        .status()
        .unwrap();
    assert!(st.success());

    let st = computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .arg("--observed")
        .status()
        .unwrap();
    assert!(st.success());

    let idx = std::fs::read_to_string(ws.join("timeline/index.jsonl")).unwrap();
    assert!(
        idx.lines()
            .any(|l| l.contains("\"kind\"") && l.contains("\"observed\"")),
        "expected an observed-kind commit in timeline/index.jsonl, got:\n{}",
        idx
    );
}

#[test]
fn delta_between_two_observed_scans_reports_drift() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let intent = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/designs/minimal-leaf-spine/design.v"
    );
    let cutsheet = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/cutsheets/sample_cutsheet.csv"
    );
    let devices = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/cutsheets/sample_devices.json"
    );
    assert!(computwin()
        .args(["design", intent, "-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    // `capture --observed` snapshots the latest GATHERED observed state, so a
    // real gather must happen first (Review-ID: DRF-1). Both captures below
    // re-affirm the same gathered snapshot, so the two scans are identical.
    assert!(computwin()
        .args([
            "gather",
            cutsheet,
            "--devices",
            devices,
            "--medium",
            "fiber",
            "-w",
        ])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    assert!(computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .arg("--observed")
        .status()
        .unwrap()
        .success());
    assert!(computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .arg("--observed")
        .status()
        .unwrap()
        .success());

    let out = computwin()
        .args(["delta", "-w"])
        .arg(&ws)
        .args([
            "--from",
            "HEAD-observed~1",
            "--to",
            "HEAD-observed",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("structural"), "delta json: {s}");
    let v: serde_json::Value =
        serde_json::from_str(&s).expect("delta --format json should be valid JSON");
    let structural = v
        .get("structural")
        .expect("delta JSON must have 'structural' key");
    assert_eq!(
        structural
            .get("links_added")
            .and_then(|a| a.as_array())
            .map(|a| a.len()),
        Some(0),
        "identical observed scans: links_added should be empty"
    );
    assert_eq!(
        structural
            .get("links_removed")
            .and_then(|a| a.as_array())
            .map(|a| a.len()),
        Some(0),
        "identical observed scans: links_removed should be empty"
    );
    assert_eq!(
        structural
            .get("links_changed")
            .and_then(|a| a.as_array())
            .map(|a| a.len()),
        Some(0),
        "identical observed scans: links_changed should be empty"
    );
}

#[test]
fn design_auto_captures_a_genesis_change() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let intent = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/designs/minimal-leaf-spine/design.v"
    );
    assert!(computwin()
        .args(["design", intent, "-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    let idx = std::fs::read_to_string(ws.join("timeline/index.jsonl")).unwrap();
    let change_lines = idx
        .lines()
        .filter(|l| l.contains("\"kind\"") && l.contains("change"))
        .count();
    assert_eq!(
        change_lines, 1,
        "design should auto-capture exactly one genesis change; idx=\n{idx}"
    );
}

#[test]
fn scenario_rollback_revert_returns_prior_state() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let intent = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/designs/minimal-leaf-spine/design.v"
    );
    assert!(computwin()
        .args(["design", intent, "-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    let out = computwin()
        .args(["change", "log", "-w"])
        .arg(&ws)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "log stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let log: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let genesis_id = log[0]["id"].as_str().unwrap().to_string();

    assert!(computwin()
        .args(["change", "revert", "-w"])
        .arg(&ws)
        .arg(&genesis_id)
        .status()
        .unwrap()
        .success());

    let out = computwin()
        .args(["change", "log", "-w"])
        .arg(&ws)
        .args(["--format", "json"])
        .output()
        .unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(
        s.contains("Revert"),
        "log should contain a revert change: {s}"
    );
}

#[test]
fn scenario_baseline_pin_and_show() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let intent = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/designs/minimal-leaf-spine/design.v"
    );
    assert!(computwin()
        .args(["design", intent, "-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    let out = computwin()
        .args(["change", "log", "-w"])
        .arg(&ws)
        .args(["--format", "json"])
        .output()
        .unwrap();
    let log: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let id = log[0]["id"].as_str().unwrap().to_string();
    assert!(computwin()
        .args(["baseline", "-w"])
        .arg(&ws)
        .arg(&id[..12])
        .status()
        .unwrap()
        .success());
    let out = computwin()
        .args(["baseline", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), id);

    let rejected = computwin()
        .args(["baseline", "-w"])
        .arg(&ws)
        .arg("not-a-real-change")
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    let unchanged = computwin()
        .args(["baseline", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&unchanged.stdout).trim(), id);
}

#[test]
fn revert_to_genesis_clears_desired_authority_and_allows_redesign() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let intent = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/designs/minimal-leaf-spine/design.v"
    );
    assert!(computwin()
        .args(["design", intent, "-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    assert!(ws.join("desired/authority.json").exists());

    let out = computwin()
        .args(["change", "log", "-w"])
        .arg(&ws)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let log: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let genesis_id = log[0]["id"].as_str().unwrap().to_string();

    let revert = computwin()
        .args(["change", "revert", "-w"])
        .arg(&ws)
        .arg(&genesis_id)
        .output()
        .unwrap();
    assert!(
        revert.status.success(),
        "revert failed: {}",
        String::from_utf8_lossy(&revert.stderr)
    );
    assert!(
        !ws.join("desired/authority.json").exists(),
        "reverting genesis must not leave desired/authority.json behind"
    );

    let redesign = computwin()
        .args(["design", intent, "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(
        redesign.status.success(),
        "redesign after genesis revert failed: {}",
        String::from_utf8_lossy(&redesign.stderr)
    );
    let log_after = computwin()
        .args(["change", "log", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(
        log_after.status.success(),
        "change log after redesign failed: {}",
        String::from_utf8_lossy(&log_after.stderr)
    );
}
