//! RT-ARCH-038/046 CLI contracts: artifact-set manifests, verification and
//! artifact-only audit semantics.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sha2::{Digest, Sha256};

const SET_MANIFEST: &str = "computwin-artifact-set.v1.json";

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn run(args: &[&str], paths: &[&Path]) -> Output {
    let mut command = computwin();
    command.args(args);
    for path in paths {
        command.arg(path);
    }
    command.output().unwrap()
}

fn ok(output: Output) -> Output {
    assert!(
        output.status.success(),
        "command failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn design(ws: &Path) {
    design_from(ws, "examples/designs/minimal-leaf-spine/design.v");
}

fn design_from(ws: &Path, design: &str) {
    ok(computwin()
        .arg("design")
        .arg(workspace_root().join(design))
        .arg("-w")
        .arg(ws)
        .output()
        .unwrap());
}

/// Gather a cut-sheet whose rows carry their own medium (the tool's own
/// cable schedule).
fn gather(ws: &Path, cutsheet: &Path) {
    ok(run(&["gather"], &[cutsheet, Path::new("-w"), ws]));
}

fn approve_plan(ws: &Path) {
    ok(run(&["plan", "--approve", "-w"], &[ws]));
}

/// A workspace whose approved plan matches every designed link: the design's
/// own exported schedule is gathered back.
fn matched_workspace(tmp: &Path) -> PathBuf {
    let ws = tmp.join("ws");
    let review = tmp.join("review");
    design(&ws);
    ok(run(&["artifacts", "-w"], &[&ws, Path::new("-o"), &review]));
    gather(&ws, &review.join("cable_schedule.csv"));
    approve_plan(&ws);
    ws
}

fn manifest_json(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join(SET_MANIFEST)).unwrap()).unwrap()
}

/// Audit family name of a manifest entry path, written independently of the
/// library registry. An unknown path fails the test.
fn audit_family(path: &str) -> &'static str {
    match path {
        "cable_schedule.csv" => "cable_schedule",
        "cable_assembly_schedule.csv" => "cable_assembly_schedule",
        "bom.csv" => "bom",
        "validated_materialized_bom.csv" => "validated_materialized_bom",
        "validated_materialized_bom.receipt.json" => "validated_materialized_bom_receipt",
        "cable_labels.csv" => "labels",
        "work_orders.csv" => "work_orders",
        "costed_bom.csv" => "costed_bom",
        "authority.json" => "authority_metadata",
        path if path.starts_with("panels/") => "face_sheets",
        other => panic!("unknown artifact path {other}"),
    }
}

fn last_generated(ws: &Path) -> (std::collections::BTreeSet<String>, serde_json::Value) {
    let last = audit_lines(ws).pop().expect("an audit row");
    let generated = last["action"]["ArtifactsGenerated"].clone();
    assert!(generated.is_object(), "{last}");
    let formats = generated["formats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|format| format.as_str().unwrap().to_owned())
        .collect();
    (formats, last)
}

fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn audit_lines(ws: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(ws.join("audit/log.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            // Audit rows are canonical current-kind v1 envelopes.
            let mut row: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(
                row["kind"],
                fabric_workspace::documents::AUDIT_ENTRY_KIND,
                "{line}"
            );
            assert_eq!(row["version"], 1, "{line}");
            row["payload"].take()
        })
        .collect()
}

fn tree_digest(root: &Path) -> Vec<(String, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push((
                    path.strip_prefix(root).unwrap().display().to_string(),
                    sha256(&std::fs::read(&path).unwrap()),
                ));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn rt_arch_046_apply_is_unavailable_and_records_no_applied_audit() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);
    let desired_before = tree_digest(&ws.join("desired"));
    let observed_before = tree_digest(&ws.join("observed"));

    let applied = run(&["apply", "-w"], &[&ws, Path::new("-o"), &output]);

    assert!(
        !applied.status.success(),
        "artifact rendering must not be reported as a physical apply"
    );
    let stderr = String::from_utf8_lossy(&applied.stderr);
    assert!(
        stderr.contains("physical apply is unavailable"),
        "apply must fail as unavailable:\n{stderr}"
    );
    assert!(
        stderr.contains("render-artifacts"),
        "apply must name the exact artifact-only command:\n{stderr}"
    );
    assert!(!output.exists(), "unavailable apply must emit no artifacts");
    assert_eq!(tree_digest(&ws.join("desired")), desired_before);
    assert_eq!(tree_digest(&ws.join("observed")), observed_before);
    assert!(
        audit_lines(&ws)
            .iter()
            .all(|entry| entry["action"].get("Applied").is_none()),
        "no Applied audit row may be recorded without a state transition"
    );
}

#[test]
fn rt_arch_046_render_artifacts_records_artifact_only_audit_with_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);

    let rendered = ok(run(
        &["render-artifacts", "-w"],
        &[&ws, Path::new("-o"), &output],
    ));
    let stdout = String::from_utf8_lossy(&rendered.stdout);
    assert!(!stdout.contains("Apply complete"), "{stdout}");
    assert!(stdout.contains("Artifact rendering complete"), "{stdout}");
    assert!(
        stdout.contains("No physical or topology state was changed"),
        "{stdout}"
    );

    let manifest_bytes = std::fs::read(output.join(SET_MANIFEST)).unwrap();
    let last = audit_lines(&ws).pop().unwrap();
    let generated = &last["action"]["ArtifactsGenerated"];
    assert_eq!(generated["manifest_digest"], sha256(&manifest_bytes));
    assert!(generated["formats"]
        .as_array()
        .unwrap()
        .iter()
        .any(|format| format == "cable_schedule"));
}

#[test]
fn rt_arch_038_verify_artifacts_accepts_exact_set_and_rejects_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);
    ok(run(
        &["artifacts", "--all", "-w"],
        &[&ws, Path::new("-o"), &output],
    ));
    let verified = ok(run(&["verify-artifacts"], &[&output]));
    assert!(String::from_utf8_lossy(&verified.stdout).contains("verified"));

    let schedule = output.join("cable_schedule.csv");
    let mut bytes = std::fs::read(&schedule).unwrap();
    let last = bytes.len() - 2;
    bytes[last] ^= 0x01;
    std::fs::write(&schedule, bytes).unwrap();
    let rejected = run(&["verify-artifacts"], &[&output]);
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("cable_schedule.csv"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
}

#[test]
fn rt_arch_038_costed_bom_set_binds_exact_price_list_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);
    let parts = workspace_root().join("examples/references/parts/parts_reference.json");
    ok(run(
        &["costed-bom", "-w"],
        &[
            &ws,
            Path::new("--price-list"),
            &parts,
            Path::new("-o"),
            &output,
        ],
    ));
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(output.join(SET_MANIFEST)).unwrap()).unwrap();
    assert_eq!(
        manifest["inputs"]["pricing_catalog"]["digest"],
        sha256(&std::fs::read(&parts).unwrap())
    );
    ok(run(
        &["verify-artifacts", "--price-list"],
        &[&parts, &output],
    ));

    let drifted = tmp.path().join("drifted.json");
    let mut catalog = std::fs::read(&parts).unwrap();
    catalog.extend_from_slice(b"\n\n");
    std::fs::write(&drifted, catalog).unwrap();
    let stale = run(&["verify-artifacts", "--price-list"], &[&drifted, &output]);
    assert!(
        !stale.status.success(),
        "stale pricing input must be rejected"
    );
}

/// RT-ARCH-771: `--parts` prices the BOM; without one it is refused instead
/// of silently ignored, and nothing is written.
#[test]
fn parts_without_bom_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);
    let parts = workspace_root().join("examples/references/parts/parts_reference.json");
    let refused = run(
        &["artifacts", "--cable-schedule", "-w"],
        &[&ws, Path::new("--parts"), &parts, Path::new("-o"), &output],
    );
    assert!(!refused.status.success(), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("--parts prices the BOM"), "{stderr}");
    assert!(
        !output.exists(),
        "a refused export wrote {}",
        output.display()
    );
}

/// RT-ARCH-771: a dry run reads the drift timeline without creating it.
#[test]
fn render_artifacts_dry_run_creates_no_timeline() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);
    // Observe the design's own cable schedule, then approve a plan.
    let schedule_dir = tmp.path().join("schedule");
    ok(run(
        &["artifacts", "--cable-schedule", "-w"],
        &[&ws, Path::new("-o"), &schedule_dir],
    ));
    ok(run(
        &["gather"],
        &[
            &schedule_dir.join("cable_schedule.csv"),
            Path::new("-w"),
            &ws,
        ],
    ));
    ok(run(&["plan", "--approve", "-w"], &[&ws]));
    std::fs::remove_dir_all(ws.join("timeline")).unwrap();
    ok(run(
        &["render-artifacts", "--dry-run", "-w"],
        &[&ws, Path::new("-o"), &output],
    ));
    assert!(
        !ws.join("timeline").exists(),
        "render-artifacts --dry-run created the timeline"
    );
}

// ---------------------------------------------------------------------------
// RT-ARCH-767: the audit names the families a set wrote and why requested
// work orders were not written.
// ---------------------------------------------------------------------------

#[test]
fn artifacts_audit_names_only_written_families() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);
    let generated = ok(run(
        &["artifacts", "--all", "-w"],
        &[&ws, Path::new("-o"), &output],
    ));
    let (formats, row) = last_generated(&ws);
    let mut written: std::collections::BTreeSet<String> = manifest_json(&output)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| audit_family(entry["relative_path"].as_str().unwrap()).to_owned())
        .collect();
    written.insert("artifact_set_manifest".to_owned());
    assert_eq!(formats, written, "{row}");
    assert!(!formats.contains("work_orders"), "{row}");
    assert!(
        row["details"]
            .as_str()
            .unwrap()
            .contains("work orders not written: no approved reconciliation plan was supplied"),
        "{row}"
    );
    let stdout = String::from_utf8_lossy(&generated.stdout);
    assert!(stdout.contains("Work orders not written"), "{stdout}");
}

#[test]
fn render_artifacts_audit_explains_a_plan_without_diffs() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = matched_workspace(tmp.path());
    let output = tmp.path().join("out");
    ok(run(
        &["render-artifacts", "-w"],
        &[&ws, Path::new("-o"), &output],
    ));
    assert!(!output.join("work_orders.csv").exists());
    let (formats, row) = last_generated(&ws);
    assert!(!formats.contains("work_orders"), "{row}");
    let generated = &row["action"]["ArtifactsGenerated"];
    assert_eq!(
        generated["plan_digest"],
        manifest_json(&output)["inputs"]["reconcile_plan"]["digest"],
        "{row}"
    );
    assert!(generated["plan_digest"].is_string(), "{row}");
    assert!(
        row["details"]
            .as_str()
            .unwrap()
            .contains("work orders not written: the reconciliation plan has no diffs"),
        "{row}"
    );
}

#[test]
fn render_artifacts_without_a_plan_records_that_work_orders_were_due() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);
    ok(run(
        &["render-artifacts", "-w"],
        &[&ws, Path::new("-o"), &output],
    ));
    assert_eq!(
        manifest_json(&output)["inputs"]["artifact_options"]["value"]["work_orders"],
        true
    );
    let (_, row) = last_generated(&ws);
    assert!(
        row["details"]
            .as_str()
            .unwrap()
            .contains("no approved reconciliation plan was supplied"),
        "{row}"
    );
}

#[test]
fn costed_bom_records_an_artifact_only_audit_row() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);
    let parts = workspace_root().join("examples/references/parts/parts_reference.json");
    ok(run(
        &["costed-bom", "-w"],
        &[
            &ws,
            Path::new("--price-list"),
            &parts,
            Path::new("-o"),
            &output,
        ],
    ));
    let (formats, row) = last_generated(&ws);
    let expected: std::collections::BTreeSet<String> =
        ["costed_bom", "authority_metadata", "artifact_set_manifest"]
            .into_iter()
            .map(str::to_owned)
            .collect();
    assert_eq!(formats, expected, "{row}");
    assert_eq!(
        row["action"]["ArtifactsGenerated"]["manifest_digest"],
        sha256(&std::fs::read(output.join(SET_MANIFEST)).unwrap())
    );
}

// ---------------------------------------------------------------------------
// RT-ARCH-767: verify-artifacts --workspace binds a set to the workspace.
// ---------------------------------------------------------------------------

fn verify_with(ws: &Path, dir: &Path) -> Output {
    run(&["verify-artifacts", "--workspace"], &[ws, dir])
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn verify_artifacts_with_workspace_rejects_a_set_from_an_older_design() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let out = tmp.path().join("out");
    design(&ws);
    ok(run(
        &["render-artifacts", "-w"],
        &[&ws, Path::new("-o"), &out],
    ));
    let verified = ok(verify_with(&ws, &out));
    assert!(
        String::from_utf8_lossy(&verified.stdout).contains("match the current state of workspace"),
        "{verified:?}"
    );

    design_from(&ws, "examples/designs/onboarding-leaf-spine/design.v");
    let plain = ok(run(&["verify-artifacts"], &[&out]));
    assert!(
        String::from_utf8_lossy(&plain.stdout).contains("--workspace"),
        "{plain:?}"
    );
    let stale = verify_with(&ws, &out);
    assert!(!stale.status.success());
    let text = stderr(&stale);
    assert!(text.contains("is stale"), "{text}");
    assert!(text.contains("materialized_view"), "{text}");
    assert!(!text.contains("failed integrity verification"), "{text}");

    let schedule = out.join("cable_schedule.csv");
    let mut bytes = std::fs::read(&schedule).unwrap();
    let last = bytes.len() - 2;
    bytes[last] ^= 0x01;
    std::fs::write(&schedule, bytes).unwrap();
    let tampered = verify_with(&ws, &out);
    assert!(!tampered.status.success());
    let text = stderr(&tampered);
    assert!(text.contains("failed integrity verification"), "{text}");
    assert!(text.contains("cable_schedule.csv"), "{text}");
    assert!(!text.contains("is stale"), "{text}");
}

#[test]
fn verify_artifacts_with_workspace_flags_work_orders_due_after_a_plan_is_approved() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let out = tmp.path().join("out");
    let review = tmp.path().join("review");
    design(&ws);
    ok(run(
        &["render-artifacts", "-w"],
        &[&ws, Path::new("-o"), &out],
    ));
    ok(run(&["artifacts", "-w"], &[&ws, Path::new("-o"), &review]));
    ok(verify_with(&ws, &out));
    ok(verify_with(&ws, &review));

    let root = workspace_root();
    ok(run(
        &["gather"],
        &[
            &root.join("examples/cutsheets/sample_cutsheet.csv"),
            Path::new("--devices"),
            &root.join("examples/cutsheets/sample_devices.json"),
            Path::new("--medium"),
            Path::new("fiber"),
            Path::new("-w"),
            &ws,
        ],
    ));
    approve_plan(&ws);
    let due = verify_with(&ws, &out);
    assert!(!due.status.success());
    let text = stderr(&due);
    assert!(text.contains("is stale"), "{text}");
    assert!(text.contains("reconcile_plan"), "{text}");
    // The design is unchanged and review requested no work orders.
    ok(verify_with(&ws, &review));

    // Corrupt observed state is an error, never "no current approved plan".
    let latest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(ws.join("observed/LATEST.json")).unwrap()).unwrap();
    let snapshot = ws
        .join("observed")
        .join(latest["payload"]["file"].as_str().unwrap());
    let mut bytes = std::fs::read(&snapshot).unwrap();
    bytes.push(b' ');
    std::fs::write(&snapshot, bytes).unwrap();
    let corrupt = verify_with(&ws, &out);
    assert!(!corrupt.status.success());
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&corrupt.stdout),
        stderr(&corrupt)
    );
    assert!(text.contains("digest mismatch"), "{text}");
    assert!(!text.contains("match the current state"), "{text}");
    assert!(!text.contains("no current approved plan"), "{text}");
}

/// RT-ARCH-767 review: a set that is stale only because the price list
/// changed names the price list, not the workspace.
#[test]
fn verify_artifacts_names_the_price_list_when_only_pricing_is_stale() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let out = tmp.path().join("out");
    design(&ws);
    let parts = tmp.path().join("parts.json");
    std::fs::copy(
        workspace_root().join("examples/references/parts/parts_reference.json"),
        &parts,
    )
    .unwrap();
    ok(run(
        &["costed-bom", "-w"],
        &[
            &ws,
            Path::new("--price-list"),
            &parts,
            Path::new("-o"),
            &out,
        ],
    ));
    let verify = || {
        run(
            &["verify-artifacts", "--workspace"],
            &[&ws, Path::new("--price-list"), &parts, &out],
        )
    };
    ok(verify());
    let mut bytes = std::fs::read(&parts).unwrap();
    bytes.push(b'\n');
    std::fs::write(&parts, bytes).unwrap();
    let stale = verify();
    assert!(!stale.status.success());
    let text = stderr(&stale);
    assert!(text.contains("pricing_catalog"), "{text}");
    assert!(
        text.contains(&format!("price list {}", parts.display())),
        "{text}"
    );
    assert!(!text.contains("is stale for workspace"), "{text}");
}

// ---------------------------------------------------------------------------
// RT-ARCH-771: render-artifacts --dry-run is the real run without writing.
// ---------------------------------------------------------------------------

/// The paths a dry-run lists under "Would write".
fn dry_run_paths(output: &Output) -> std::collections::BTreeSet<String> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines = stdout.lines();
    assert!(
        lines.any(|line| line.starts_with("[DRY RUN] Would write ")),
        "{stdout}"
    );
    lines
        .map_while(|line| line.strip_prefix("  "))
        .map(str::to_owned)
        .collect()
}

fn written_paths(root: &Path) -> std::collections::BTreeSet<String> {
    tree_digest(root)
        .into_iter()
        .map(|(path, _)| path)
        .collect()
}

/// A workspace with an approved plan that has diffs: the sample cut sheet.
fn approved_workspace_with_diffs(tmp: &Path) -> PathBuf {
    let ws = tmp.join("ws");
    design(&ws);
    let root = workspace_root();
    ok(run(
        &["gather"],
        &[
            &root.join("examples/cutsheets/sample_cutsheet.csv"),
            Path::new("--devices"),
            &root.join("examples/cutsheets/sample_devices.json"),
            Path::new("--medium"),
            Path::new("fiber"),
            Path::new("-w"),
            &ws,
        ],
    ));
    approve_plan(&ws);
    ws
}

#[test]
fn render_artifacts_dry_run_lists_exactly_the_files_written() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace_with_diffs(tmp.path());
    let out = tmp.path().join("out");
    let dry = ok(run(
        &["render-artifacts", "--dry-run", "-w"],
        &[&ws, Path::new("-o"), &out],
    ));
    assert!(!out.exists(), "a dry-run creates nothing");
    let listed = dry_run_paths(&dry);
    assert!(listed.contains("work_orders.csv"), "{listed:?}");
    assert!(listed.contains("panels/manifest.v1.json"), "{listed:?}");
    assert!(
        String::from_utf8_lossy(&dry.stdout).contains("work orders"),
        "{dry:?}"
    );
    ok(run(
        &["render-artifacts", "-w"],
        &[&ws, Path::new("-o"), &out],
    ));
    assert_eq!(listed, written_paths(&out));

    // RT-ARCH-767 review: a design with a cable assembly lists its schedule.
    let ws = tmp.path().join("harness");
    design_from(&ws, "tests/fixtures/verilog/cable-harness/design.v");
    let out = tmp.path().join("harness-out");
    let dry = ok(run(
        &["render-artifacts", "--dry-run", "-w"],
        &[&ws, Path::new("-o"), &out],
    ));
    let listed = dry_run_paths(&dry);
    assert!(listed.contains("cable_assembly_schedule.csv"), "{listed:?}");
    assert!(!listed.contains("work_orders.csv"), "{listed:?}");
    ok(run(
        &["render-artifacts", "-w"],
        &[&ws, Path::new("-o"), &out],
    ));
    assert_eq!(listed, written_paths(&out));
}

#[test]
fn render_artifacts_dry_run_refuses_what_the_real_run_refuses() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace_with_diffs(tmp.path());
    let out = tmp.path().join("out");
    ok(run(
        &["render-artifacts", "-w"],
        &[&ws, Path::new("-o"), &out],
    ));
    // An operator edits the written panel inventory, which the next set
    // would replace: the panel writer refuses to replace what it cannot
    // prove it owns.
    let sheet = "panels/manifest.v1.json";
    let mut bytes = std::fs::read(out.join(sheet)).unwrap();
    bytes.extend_from_slice(b"edited by operator\n");
    std::fs::write(out.join(sheet), bytes).unwrap();
    let before = tree_digest(&out);
    let error_line = |output: &Output| {
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find(|line| line.starts_with("Error: "))
            .unwrap_or_default()
            .to_owned()
    };
    let dry = run(
        &["render-artifacts", "--dry-run", "-w"],
        &[&ws, Path::new("-o"), &out],
    );
    assert!(!dry.status.success(), "{dry:?}");
    assert_eq!(tree_digest(&out), before, "a dry-run changes nothing");
    let real = run(&["render-artifacts", "-w"], &[&ws, Path::new("-o"), &out]);
    assert!(!real.status.success(), "{real:?}");
    assert_eq!(error_line(&dry), error_line(&real));
    assert!(
        String::from_utf8_lossy(&dry.stderr).contains("prior panel face-sheet manifest"),
        "{dry:?}"
    );
    assert_eq!(tree_digest(&out), before, "the refused run changes nothing");
}

/// XIAO w3 (RT-ARCH-771): the artifact-set manifest names the producer
/// version `--version` prints (the release version in release builds), not
/// the crate version.
///
/// A plain build cannot tell the two apart; `make test-release-version` runs
/// this test with `COMPUTWIN_RELEASE_VERSION` set.
#[test]
fn artifact_set_producer_version_is_the_cli_version() {
    let version = ok(run(&["--version"], &[]));
    let printed = String::from_utf8(version.stdout).unwrap();
    let printed = printed
        .trim()
        .strip_prefix("computwin ")
        .unwrap_or_else(|| panic!("{printed}"))
        .to_owned();
    let expected = option_env!("COMPUTWIN_RELEASE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    assert_eq!(printed, expected, "--version");

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design(&ws);
    ok(run(&["artifacts", "-w"], &[&ws, Path::new("-o"), &output]));
    let manifest = manifest_json(&output);
    assert_eq!(
        manifest["producer"]["version"], printed,
        "{}",
        manifest["producer"]
    );
    let verified = ok(run(&["verify-artifacts"], &[&output]));
    let stdout = String::from_utf8_lossy(&verified.stdout);
    assert!(
        stdout.contains(&format!("producer fabric-artifacts {printed}")),
        "{stdout}"
    );
}

/// RT-ARCH-1031: a design that states a cable polarity (lane-shuffle-800g authors `type_a` on every
/// cable) exports: the validation's expected cable contract reads the polarity the materialization
/// records, from one rule (`fabric_model::materialized::cable_polarities`).
#[test]
fn rt_arch_1031_a_design_that_states_cable_polarity_exports_its_artifacts() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let output = tmp.path().join("out");
    design_from(&ws, "examples/designs/lane-shuffle-800g/design.v");
    ok(run(
        &["artifacts", "--all", "-w"],
        &[&ws, Path::new("-o"), &output],
    ));
    let schedule = std::fs::read_to_string(output.join("cable_schedule.csv")).unwrap();
    let rows = schedule.lines().count() - 1;
    assert!(rows > 0, "the schedule lists cables");
    assert!(
        schedule.contains("/hosts[0]/fiber"),
        "the host fibers are scheduled"
    );
    // The bill of materials counts every scheduled cable once.
    let bom = std::fs::read_to_string(output.join("bom.csv")).unwrap();
    let mut reader = csv::Reader::from_reader(bom.as_bytes());
    let headers = reader.headers().unwrap().clone();
    let (category, quantity) = (
        headers.iter().position(|h| h == "category").unwrap(),
        headers.iter().position(|h| h == "quantity").unwrap(),
    );
    let cables: usize = reader
        .records()
        .map(|record| record.unwrap())
        .filter(|record| &record[category] == "cable")
        .map(|record| record[quantity].parse::<usize>().unwrap())
        .sum();
    assert_eq!(cables, rows, "bom cable quantity equals the schedule rows");
}
