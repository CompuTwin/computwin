//! Integration tests for `racktwin capture` (Review-ID: DRF-1).
//!
//! Before this fix, `cmd_capture` in `crates/fabric-cli/src/main.rs` had two
//! bugs:
//!
//! (A) `capture --observed` loaded the DESIRED state and converted it via
//!     `fabric_to_observed(...)`, recording the design itself as "observed" —
//!     so real drift gathered via `racktwin gather` was silently discarded
//!     and replaced with an echo of the design. It also never checked
//!     whether any observed state had ever been gathered at all.
//!
//! (B) desired-mode `capture` diffed `ws.load_desired()` against
//!     `ws.load_desired()` — the same file read twice — which is
//!     structurally a no-op and always printed "no change", even when the
//!     desired state had genuinely changed since the last capture.
//!
//! These tests pin down the repaired semantics:
//!   1. `capture --observed` with nothing gathered yet must error and tell
//!      the user to run `gather` first.
//!   2. `capture --observed` after a real `gather` must record the GATHERED
//!      content, not a fresh conversion of the design.
//!   3. desired-mode `capture` must diff against the last CAPTURED timeline
//!      entry, not against itself — so a genuine change is recorded, and a
//!      genuinely unchanged desired state still reports "no change".

use std::path::{Path, PathBuf};
use std::process::Command;

use fabric_engine::model_store::{MODEL_FILE, SEAL_FILE};
use sha2::{Digest, Sha256};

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

fn minimal_intent() -> PathBuf {
    workspace_root().join("examples/designs/minimal-leaf-spine/design.v")
}

fn sample_cutsheet() -> PathBuf {
    workspace_root().join("examples/cutsheets/sample_cutsheet.csv")
}

fn sample_devices() -> PathBuf {
    workspace_root().join("examples/cutsheets/sample_devices.json")
}

/// Resolve the blob-hash ("state") and `source` label of the commit that a
/// timeline ref currently points to, by reading the timeline's on-disk
/// index/refs directly (`<workspace>/timeline/{refs.json,index.jsonl}`).
fn resolve_ref_state(ws: &Path, ref_name: &str) -> (String, String) {
    let refs: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(ws.join("timeline/refs.json"))
            .expect("timeline/refs.json should exist"),
    )
    .expect("refs.json should parse as JSON");
    let commit_id = refs
        .get(ref_name)
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| panic!("ref {ref_name} not found in refs.json"))
        .to_string();

    let idx = std::fs::read_to_string(ws.join("timeline/index.jsonl"))
        .expect("timeline/index.jsonl should exist");
    idx.lines()
        .rev()
        .find_map(|line| {
            let v: serde_json::Value = serde_json::from_str(line).ok()?;
            if v.get("id")?.as_str()? == commit_id {
                let state = v.get("state")?.as_str()?.to_string();
                let source = v
                    .get("source")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                Some((state, source))
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            panic!("commit {commit_id} (ref {ref_name}) not found in timeline index:\n{idx}")
        })
}

fn resolve_desired_head_state(ws: &Path) -> String {
    let refs: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(ws.join("timeline/refs.json"))
            .expect("timeline/refs.json should exist"),
    )
    .expect("refs.json should parse as JSON");
    let commit_id = refs
        .get("HEAD-desired")
        .and_then(|value| value.as_str())
        .expect("HEAD-desired should exist");
    let index = std::fs::read_to_string(ws.join("timeline/index.jsonl"))
        .expect("timeline/index.jsonl should exist");
    index
        .lines()
        .rev()
        .find_map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).ok()?;
            (value.get("id")?.as_str()? == commit_id)
                .then(|| value.get("result_state")?.as_str().map(str::to_string))?
        })
        .unwrap_or_else(|| panic!("desired commit {commit_id} not found in timeline index"))
}

fn read_blob(ws: &Path, state_hash: &str) -> String {
    std::fs::read_to_string(ws.join(format!("timeline/objects/sha256/{state_hash}.blob")))
        .unwrap_or_else(|e| panic!("failed to read blob {state_hash}: {e}"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Install a separately built desired model without capturing it in this
/// workspace. The before and after models differ by one physical cable length.
fn install_uncaptured_cable_length_edit(root: &Path, workspace: &Path) {
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let design = crate::common::direct_project(&project);
    let specifications = project.join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&specifications).unwrap()).unwrap();
    let cable = specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .position(|component| component.pointer("/facts/length/value/literal").is_some())
        .expect("fixture cable specification");
    let replacement = root.join("replacement");
    assert_eq!(
        specs["components"][cable]["facts"]["length"]["value"]["literal"],
        1000
    );
    for (out, length_mm) in [(workspace, 1000), (replacement.as_path(), 2500)] {
        specs["components"][cable]["facts"]["length"]["value"]["literal"] =
            serde_json::json!(length_mm);
        std::fs::write(&specifications, serde_json::to_vec(&specs).unwrap()).unwrap();
        let built = computwin()
            .arg("design")
            .arg(&design)
            .arg("-w")
            .arg(out)
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        let (_, model) = crate::common::verified_model(&out.join("desired"));
        let fabric = model.flat_view().unwrap().fabric;
        assert_eq!(fabric.connections.len(), 1);
        assert_eq!(
            fabric.connections[0].length_nm,
            fabric_model::Length::from_mm(length_mm),
        );
    }
    for relative in [MODEL_FILE, SEAL_FILE, "authority.json"] {
        std::fs::copy(
            replacement.join("desired").join(relative),
            workspace.join("desired").join(relative),
        )
        .unwrap();
    }
}

fn timeline_control_bytes(workspace: &Path) -> (Vec<u8>, Vec<u8>) {
    (
        std::fs::read(workspace.join("timeline/refs.json")).unwrap(),
        std::fs::read(workspace.join("timeline/index.jsonl")).unwrap(),
    )
}

#[test]
fn design_rejects_corrupt_existing_desired_without_advancing_timeline() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    assert!(computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    let database = ws.join("desired").join(MODEL_FILE);
    std::fs::write(&database, b"invalid SQLite file").unwrap();
    let timeline_before = timeline_control_bytes(&ws);
    let output = computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(&ws)
        .output()
        .unwrap();

    assert!(
        !output.status.success(),
        "corrupt existing desired state must not be treated as a fresh workspace"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("desired") && stderr.contains("integrity"),
        "{stderr}"
    );
    assert_eq!(timeline_control_bytes(&ws), timeline_before);
}

#[test]
fn gather_rejects_corrupt_timeline_before_saving_observed_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    assert!(computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    let index_path = ws.join("timeline/index.jsonl");
    let mut index = std::fs::read_to_string(&index_path).unwrap();
    index.push_str("{malformed existing timeline index\n");
    std::fs::write(&index_path, index).unwrap();
    let timeline_before = timeline_control_bytes(&ws);
    let observed_before = std::fs::read_dir(ws.join("observed")).unwrap().count();

    let output = computwin()
        .args(["gather"])
        .arg(sample_cutsheet())
        .arg("--devices")
        .arg(sample_devices())
        .args(["--medium", "fiber"])
        .args(["-w"])
        .arg(&ws)
        .output()
        .unwrap();

    assert!(
        !output.status.success(),
        "corrupt timeline must fail gather"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("timeline index line"), "{stderr}");
    assert_eq!(timeline_control_bytes(&ws), timeline_before);
    assert_eq!(
        std::fs::read_dir(ws.join("observed")).unwrap().count(),
        observed_before,
        "timeline validation must happen before the observed snapshot is saved"
    );
}

#[test]
fn plan_rejects_corrupt_timeline_before_saving_reconciliation_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    assert!(computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    assert!(computwin()
        .args(["gather"])
        .arg(sample_cutsheet())
        .arg("--devices")
        .arg(sample_devices())
        .args(["--medium", "fiber"])
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    let index_path = ws.join("timeline/index.jsonl");
    let mut index = std::fs::read_to_string(&index_path).unwrap();
    index.push_str("{malformed existing timeline index\n");
    std::fs::write(&index_path, index).unwrap();
    let plans_before = std::fs::read_dir(ws.join("plans")).unwrap().count();

    let output = computwin().args(["plan", "-w"]).arg(&ws).output().unwrap();

    assert!(!output.status.success(), "corrupt timeline must fail plan");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("timeline index line"), "{stderr}");
    assert_eq!(
        std::fs::read_dir(ws.join("plans")).unwrap().count(),
        plans_before,
        "timeline validation must happen before saving a reconciliation plan"
    );
}

#[test]
fn plan_rejects_a_corrupt_head_expected_delta_before_saving_a_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    assert!(computwin()
        .arg("design")
        .arg(minimal_intent())
        .arg("-w")
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    assert!(computwin()
        .arg("gather")
        .arg(sample_cutsheet())
        .arg("--devices")
        .arg(sample_devices())
        .args(["--medium", "fiber", "-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    let blob = head_expected_delta_blob(&ws);
    std::fs::write(
        ws.join(format!("timeline/objects/sha256/{blob}.blob")),
        b"structural-delta-v1\n{}\n",
    )
    .unwrap();
    let plans_before = std::fs::read_dir(ws.join("plans")).unwrap().count();
    let out = computwin().args(["plan", "-w"]).arg(&ws).output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("timeline integrity failure"), "{stderr}");
    assert_eq!(
        std::fs::read_dir(ws.join("plans")).unwrap().count(),
        plans_before
    );
}

/// The `expected_delta.blob` of the HEAD-desired row in `timeline/index.jsonl`.
fn head_expected_delta_blob(ws: &Path) -> String {
    let refs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(ws.join("timeline/refs.json")).unwrap()).unwrap();
    let head = refs["HEAD-desired"].as_str().unwrap();
    std::fs::read_to_string(ws.join("timeline/index.jsonl"))
        .unwrap()
        .lines()
        .find_map(|line| {
            let row: serde_json::Value = serde_json::from_str(line).ok()?;
            (row["id"] == head).then(|| row["expected_delta"]["blob"].as_str().unwrap().to_string())
        })
        .expect("HEAD-desired row")
}

/// Operations read only the history they use (RT-ARCH-762): with an old
/// state blob deleted, capture, gather, plan and change log still work,
/// while revert and delta, which read that blob, fail closed naming it.
#[test]
fn timeline_operations_read_only_the_history_they_use() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let run = |args: &[&str]| computwin().args(args).arg("-w").arg(&ws).output().unwrap();
    install_uncaptured_cable_length_edit(tmp.path(), &ws);
    assert!(run(&["capture"]).status.success());
    let log = run(&["change", "log", "--format", "json"]);
    assert!(log.status.success(), "{log:?}");
    let log: serde_json::Value = serde_json::from_slice(&log.stdout).unwrap();
    let log = log.as_array().unwrap();
    assert_eq!(log.len(), 2);
    let old = log[0]["result_state"].as_str().unwrap().to_string();
    assert_eq!(log[1]["base_state"].as_str().unwrap(), old);
    let second = log[1]["id"].as_str().unwrap().to_string();
    std::fs::remove_file(ws.join(format!("timeline/objects/sha256/{old}.blob"))).unwrap();

    let capture = run(&["capture"]);
    assert!(capture.status.success(), "{capture:?}");
    assert!(String::from_utf8_lossy(&capture.stderr).contains("no change"));
    let gather = computwin()
        .arg("gather")
        .arg(sample_cutsheet())
        .arg("--devices")
        .arg(sample_devices())
        .args(["--medium", "fiber", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(gather.status.success(), "{gather:?}");
    let plan = run(&["plan"]);
    assert!(plan.status.success(), "{plan:?}");
    let log = run(&["change", "log"]);
    assert!(log.status.success(), "{log:?}");

    let timeline = timeline_control_bytes(&ws);
    let pair = (
        std::fs::read(ws.join("desired").join(MODEL_FILE)).unwrap(),
        std::fs::read(ws.join("desired").join(SEAL_FILE)).unwrap(),
    );
    let revert = run(&["change", "revert", &second]);
    assert!(!revert.status.success(), "{revert:?}");
    assert!(
        String::from_utf8_lossy(&revert.stderr).contains(&old),
        "{revert:?}"
    );
    assert_eq!(timeline_control_bytes(&ws), timeline);
    assert!(
        pair == (
            std::fs::read(ws.join("desired").join(MODEL_FILE)).unwrap(),
            std::fs::read(ws.join("desired").join(SEAL_FILE)).unwrap(),
        ),
        "a failed revert must not touch the desired pair"
    );
    let delta = run(&["delta", "--from", "HEAD-desired~1", "--to", "HEAD-desired"]);
    assert!(!delta.status.success(), "{delta:?}");
    assert!(
        String::from_utf8_lossy(&delta.stderr).contains(&old),
        "{delta:?}"
    );
}

// ---------------------------------------------------------------------
// (1) capture --observed with no gathered state must error, mentioning
//     `gather`.
// ---------------------------------------------------------------------
#[test]
fn capture_observed_without_gather_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");

    assert!(computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    let out = computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .arg("--observed")
        .output()
        .unwrap();

    assert!(
        !out.status.success(),
        "capture --observed with no gathered state must error"
    );
    let stderr = String::from_utf8_lossy(&out.stderr).to_lowercase();
    assert!(
        stderr.contains("gather"),
        "error message should tell the user to run gather: {stderr}"
    );
}

// ---------------------------------------------------------------------
// (2) capture --observed after a real gather must record the GATHERED
//     content, not the design echoed back through fabric_to_observed.
//
//     Route taken: the brief allows falling back to asserting on the
//     recorded snapshot's CONTENT if delta's cross-kind key mismatch
//     (Task 16 / DRF-2, not fixed here) makes drift-count assertions
//     unreliable. Verified empirically against this workspace: desired
//     canonical keys are raw dotted paths ("...leaf.p0") while observed
//     canonical keys are "device:port" ("...leaf:p0"), so no key ever
//     matches across kinds. `delta --from HEAD-desired --to HEAD-observed`
//     reports every link as both added and removed regardless of whether
//     HEAD-observed holds the real gathered state or the design echoed
//     back as "observed" — i.e. it can't distinguish fixed from buggy here.
//     So this test reads the timeline's content-addressed blob store
//     directly instead, which is what capture_observed
//     actually writes.
// ---------------------------------------------------------------------
#[test]
fn capture_observed_records_gathered_state_not_desired() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");

    assert!(computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    // `gather` auto-captures the real gathered state into HEAD-observed as a
    // side effect (see cmd_gather) -- record its blob hash as the ground
    // truth for "what was actually gathered".
    assert!(computwin()
        .args(["gather"])
        .arg(sample_cutsheet())
        .arg("--devices")
        .arg(sample_devices())
        .args(["--medium", "fiber"])
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());
    let (gathered_state, gathered_source) = resolve_ref_state(&ws, "HEAD-observed");
    assert_eq!(gathered_source, "gather");

    // Now exercise `capture --observed` under test.
    let st = computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .arg("--observed")
        .status()
        .unwrap();
    assert!(st.success());

    let (captured_state, captured_source) = resolve_ref_state(&ws, "HEAD-observed");
    assert_eq!(captured_source, "capture");

    // The fix: `capture --observed` must record the SAME content `gather`
    // already put into the workspace's latest observed snapshot -- not a
    // fresh conversion of the design. Content-addressing means identical
    // content hashes identically, so this is a strong equality check, not
    // just a substring probe.
    assert_eq!(
        captured_state, gathered_state,
        "capture --observed must re-affirm the gathered snapshot's content, not synthesize a new one from the design"
    );

    // Belt-and-suspenders: the recorded blob must contain the gathered
    // CSV's device names (e.g. "leaf-01") and must NOT contain the design's
    // own generated device paths, which use a completely different naming
    // scheme (e.g. "DC.HALL...").
    let blob = read_blob(&ws, &captured_state);
    assert!(
        blob.contains("leaf-01"),
        "captured observed blob should contain gathered CSV device names:\n{blob}"
    );
    assert!(
        !blob.contains("DC.HALL"),
        "captured observed blob must not be the design echoed back:\n{blob}"
    );
}

// ---------------------------------------------------------------------
// (3) desired-mode `capture` diffs against the last CAPTURED timeline
//     entry, not against itself.
//
//     Variant implemented: a direct replacement of the sealed desired model
//     after `design`'s own baseline auto-capture, simulating a desired
//     state that changed outside of `design`/`change apply` (whose
//     auto-capture keeps HEAD-desired in lockstep with every CLI-driven
//     redesign, which would otherwise make a plain `capture` run right
//     after `design` always look like a no-op regardless of how
//     `cmd_capture` computes its diff -- there'd be nothing left to
//     detect). This is the actual scenario DRF-1 describes ("auto-capture
//     failed", or any external edit of the workspace files), and pre-fix it
//     fails for exactly the reported reason: the old code compared
//     `ws.load_desired()` to itself, so it always printed "no change" even
//     right after the file was edited.
//
//     `capture_desired_reports_no_change_when_unchanged` asserts the flip
//     side required by the brief: a genuinely unchanged desired state must
//     still report "no change" after the fix.
//
//     `capture_desired_with_fresh_timeline_records_initial_entry` covers
//     the base=None path (no prior desired capture exists in the timeline
//     at all), which the brief also calls out as an acceptable simplified
//     variant.
// ---------------------------------------------------------------------
#[test]
fn capture_desired_reports_change_after_direct_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");

    install_uncaptured_cable_length_edit(tmp.path(), &ws);

    let out = computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "capture should succeed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("no change"),
        "capture must record the direct edit as a change, not report 'no change': {stderr}"
    );
    assert!(
        stderr.contains("captured desired"),
        "expected a 'captured desired ...' confirmation: {stderr}"
    );

    let change_commits = std::fs::read_to_string(ws.join("timeline/index.jsonl"))
        .unwrap()
        .lines()
        .filter(|l| l.contains("\"kind\":\"change-v1\""))
        .count();
    assert_eq!(
        change_commits, 2,
        "expected the design's genesis change plus the manual capture's change"
    );
}

#[test]
fn capture_desired_reports_no_change_when_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");

    assert!(computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    // Nothing changed since design's own auto-capture -- a plain capture
    // must be a genuine no-op.
    let out = computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("no change"),
        "unchanged desired state must still report 'no change': {stderr}"
    );
}

#[test]
fn capture_desired_rejects_corrupt_base_without_mutating_timeline() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");

    assert!(computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    let state = resolve_desired_head_state(&ws);
    let malformed = b"desired-v1\nnot the model\n";
    let malformed_state = sha256_hex(malformed);
    let blob_path = ws.join(format!("timeline/objects/sha256/{malformed_state}.blob"));
    std::fs::write(&blob_path, malformed).unwrap();

    // Point the existing desired commit at a hash-valid but semantically
    // malformed payload. This reaches the codec rather than being rejected
    // earlier by the blob store's integrity check.
    let index_path = ws.join("timeline/index.jsonl");
    let index = std::fs::read_to_string(&index_path).unwrap();
    let malformed_index = index.replace(&state, &malformed_state);
    assert_ne!(malformed_index, index, "expected desired state in index");
    std::fs::write(&index_path, malformed_index).unwrap();

    let refs_before = std::fs::read(ws.join("timeline/refs.json")).unwrap();
    let index_before = std::fs::read(ws.join("timeline/index.jsonl")).unwrap();
    let object_count_before = std::fs::read_dir(ws.join("timeline/objects/sha256"))
        .unwrap()
        .count();

    let output = computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .output()
        .unwrap();

    assert!(
        !output.status.success(),
        "capture must fail closed for a corrupt desired base: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("invalid complete desired snapshot"),
        "decode error should name the rejected snapshot: {stderr}"
    );
    assert_eq!(
        std::fs::read(ws.join("timeline/refs.json")).unwrap(),
        refs_before,
        "failed decode must not advance refs"
    );
    assert_eq!(
        std::fs::read(ws.join("timeline/index.jsonl")).unwrap(),
        index_before,
        "failed decode must not append a change"
    );
    assert_eq!(
        std::fs::read_dir(ws.join("timeline/objects/sha256"))
            .unwrap()
            .count(),
        object_count_before,
        "failed decode must not write new blobs"
    );
}

// ---------------------------------------------------------------------
// (4) Regression (Review-ID: DRF-2, "Fix round 2"): desired-mode `capture`
//     must record a genuine single-attribute edit (one connection's
//     length_cm) as `changed:1`, not phantom `added`/`removed` pairs for
//     every link in the topology.
//
//     Commit 07a639b (the DRF-2 fix for cross-kind delta keys) folded its
//     new endpoint-normalization into the WRITTEN canonical desired blob
//     content, not just into diff-time key comparisons. `capture`
//     reconstructs the diff "base" FabricDef from that stored blob via the
//     workspace timeline codec, so the base's endpoint strings came out
//     NORMALIZED, while the live desired
//     desired model still has its
//     original dotted/mixed-case paths. `fabric_reconcile::delta::
//     structural_delta` (which computes `expected_delta`) compares those
//     strings verbatim with no normalization of its own, so every one of
//     the topology's 16 links looked like a different key on each side --
//     reported as 16 added + 16 removed -- even though only one
//     connection's length_cm actually changed. This test pins the fixed
//     behavior: normalization must live at diff/key-building time only, so
//     the stored blob's endpoint text matches the live desired's verbatim,
//     and only the truly-changed link shows up, as `changed`.
// ---------------------------------------------------------------------
/// The expanded expected delta of HEAD-desired, as `change show` prints it
/// (index rows hold only its blob reference and counts since RT-ARCH-762).
fn latest_change_expected_delta(ws: &Path) -> serde_json::Value {
    let out = computwin()
        .args(["change", "show", "-w"])
        .arg(ws)
        .arg("HEAD-desired")
        .output()
        .unwrap();
    assert!(out.status.success(), "change show failed: {out:?}");
    let shown: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    shown["expected_delta"].clone()
}

#[test]
fn capture_desired_records_changed_not_phantom_add_remove() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");

    install_uncaptured_cable_length_edit(tmp.path(), &ws);

    let out = computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "capture should succeed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    assert_eq!(
        latest_change_expected_delta(&ws),
        serde_json::json!({
            "links_added": [],
            "links_removed": [],
            "links_changed": [],
            "runs_changed": [{"term": "design@", "row": "cable", "context": [], "count": 1}]
        }),
    );
}

#[test]
fn capture_desired_with_fresh_timeline_records_initial_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");

    assert!(computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(&ws)
        .status()
        .unwrap()
        .success());

    // Simulate "auto-capture never ran for this desired content" (design's
    // auto-capture is explicitly best-effort) by wiping the timeline
    // entirely. A fresh timeline has no HEAD-desired ref at all.
    std::fs::remove_dir_all(ws.join("timeline")).unwrap();

    let out = computwin()
        .args(["capture", "-w"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "capture should succeed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("captured desired"),
        "capture against a fresh (empty) timeline must record an initial entry, not 'no change': {stderr}"
    );
}
