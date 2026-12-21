use std::path::{Path, PathBuf};
use std::process::Command;

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("failed to resolve workspace root")
}

fn minimal_intent() -> PathBuf {
    workspace_root().join("examples/designs/minimal-leaf-spine/design.v")
}

fn parts_reference() -> PathBuf {
    workspace_root().join("examples/references/parts/parts_reference.json")
}

fn run_design(ws: &Path) {
    let out = computwin()
        .args(["design"])
        .arg(minimal_intent())
        .args(["-w"])
        .arg(ws)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "design failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Tamper with the saved native model without resealing it: the workspace's
/// integrity seal no longer matches, so no artifact may be rendered from it.
fn corrupt_desired_fabric(ws: &Path) {
    use fabric_engine::model_store::MODEL_FILE;
    let model_path = ws.join("desired").join(MODEL_FILE);
    let db = rusqlite::Connection::open(&model_path).unwrap();
    let changed = db
        .execute(
            "DELETE FROM physical_fact WHERE collection = 'computes'",
            [],
        )
        .unwrap();
    assert!(changed > 0, "the tamper must change stored compute rows");
}

fn assert_validated_bom_receipt(ws: &Path, receipt_path: &Path) {
    use sha2::{Digest, Sha256};
    let (seal, _) = crate::common::verified_model(&ws.join("desired"));
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(receipt_path).unwrap()).unwrap();
    let links = receipt["links"].as_array().unwrap();
    let obligations = links
        .iter()
        .map(|link| link["obligation"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        obligations,
        [
            "model.sealed",
            "materialize.fabricdef_to_materialized_view",
            "artifacts.projection",
        ]
    );
    assert_eq!(links[0]["in_hash"], format!("sha256:{}", seal.sha256));
    assert_eq!(links[0]["out_hash"], seal.model_id);
    assert_eq!(links[1]["in_hash"], links[0]["out_hash"]);
    assert_eq!(links[2]["in_hash"], links[1]["out_hash"]);
    let artifact =
        std::fs::read(receipt_path.with_file_name("validated_materialized_bom.csv")).unwrap();
    assert_eq!(receipt["artifact"], "validated_materialized_bom.csv");
    assert_eq!(receipt["artifact_size_bytes"], artifact.len());
    assert_eq!(
        receipt["artifact_digest"],
        format!("sha256:{:x}", Sha256::digest(artifact))
    );
    assert_eq!(links[2]["out_hash"], receipt["artifact_digest"]);
}

fn assert_no_bom_egress(artifacts_dir: &Path) {
    assert!(
        !artifacts_dir.join("bom.csv").exists(),
        "legacy BOM must not be written before trust validation"
    );
    assert!(
        !artifacts_dir
            .join("validated_materialized_bom.csv")
            .exists(),
        "validated BOM must not be written after trust validation fails"
    );
    assert!(
        !artifacts_dir
            .join("validated_materialized_bom.receipt.json")
            .exists(),
        "receipt sidecar must not be written after trust validation fails"
    );
}

#[test]
fn artifacts_bom_emits_validated_materialized_bom() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("artifacts");

    run_design(&ws);

    let out = computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .arg("--bom")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "artifacts --bom failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    assert!(artifacts_dir.join("bom.csv").is_file());
    assert!(artifacts_dir
        .join("validated_materialized_bom.csv")
        .is_file());
    let receipt_path = artifacts_dir.join("validated_materialized_bom.receipt.json");
    assert_validated_bom_receipt(&ws, &receipt_path);
    let authority: serde_json::Value = serde_json::from_slice(
        &std::fs::read(artifacts_dir.join("authority.json"))
            .expect("read artifact authority metadata"),
    )
    .expect("decode artifact authority metadata");
    assert_eq!(authority["policy"], "diagnostic_review");
    assert_eq!(authority["evidence_level"], "diagnostic_only");
    assert_eq!(authority["policy_satisfied"], true);

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("validated_materialized_bom.csv"),
        "validated BOM path should be reported in stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("validated_materialized_bom.receipt.json"),
        "validated BOM receipt path should be reported in stdout:\n{stdout}"
    );
}

#[test]
fn artifacts_fail_before_writing_when_workspace_breaks_model_seal() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("artifacts");
    run_design(&ws);

    corrupt_desired_fabric(&ws);

    let out = computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .arg("--bom")
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "artifacts --bom unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("integrity mismatch"), "{error}");

    assert_no_bom_egress(&artifacts_dir);
}

#[test]
fn costed_bom_runs_after_trust_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("costed-artifacts");
    let prices = tmp.path().join("unpriced-parts.json");

    run_design(&ws);
    std::fs::write(&prices, "{\"parts\": []}\n").unwrap();

    let out = computwin()
        .args(["costed-bom", "-w"])
        .arg(&ws)
        .args(["--parts"])
        .arg(&prices)
        .args(["-o"])
        .arg(&artifacts_dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "costed-bom failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    assert!(artifacts_dir.join("costed_bom.csv").is_file());
}

#[test]
fn costed_bom_rejects_malformed_price_without_writing_output() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("costed-artifacts");
    let parts = tmp.path().join("malformed-parts.csv");
    run_design(&ws);
    std::fs::write(
        &parts,
        "key,part_number,unit_price,currency\nBAD,BAD,not-a-price,USD\n",
    )
    .unwrap();

    let out = computwin()
        .args(["costed-bom", "-w"])
        .arg(&ws)
        .args(["--parts"])
        .arg(&parts)
        .args(["-o"])
        .arg(&artifacts_dir)
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "malformed price unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("row 2"), "{stderr}");
    assert!(stderr.contains("unit_price"), "{stderr}");
    assert!(
        !artifacts_dir.join("costed_bom.csv").exists(),
        "rejected input must not leave a partial costed BOM"
    );
}

#[test]
fn costed_bom_fails_before_writing_when_workspace_breaks_model_seal() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("costed-artifacts");
    run_design(&ws);

    corrupt_desired_fabric(&ws);

    let out = computwin()
        .args(["costed-bom", "-w"])
        .arg(&ws)
        .args(["--parts"])
        .arg(parts_reference())
        .args(["-o"])
        .arg(&artifacts_dir)
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "costed-bom unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("integrity mismatch"), "{error}");

    assert!(
        !artifacts_dir.join("costed_bom.csv").exists(),
        "costed BOM must not be written before trust validation"
    );
}

#[test]
fn render_artifacts_emits_validated_materialized_bom() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("apply-artifacts");

    run_design(&ws);

    let out = computwin()
        .args(["render-artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "render-artifacts failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    assert!(artifacts_dir.join("bom.csv").is_file());
    assert!(artifacts_dir
        .join("validated_materialized_bom.csv")
        .is_file());
    assert_validated_bom_receipt(
        &ws,
        &artifacts_dir.join("validated_materialized_bom.receipt.json"),
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("validated_materialized_bom.csv"),
        "validated BOM path should be reported in stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("validated_materialized_bom.receipt.json"),
        "validated BOM receipt path should be reported in stdout:\n{stdout}"
    );
}

#[test]
fn render_artifacts_fails_before_writing_when_workspace_breaks_model_seal() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("apply-artifacts");
    run_design(&ws);

    corrupt_desired_fabric(&ws);

    let out = computwin()
        .args(["render-artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "render-artifacts unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("integrity mismatch"), "{error}");

    assert!(
        !artifacts_dir.join("cable_schedule.csv").exists(),
        "cable schedule must not be written before trust validation"
    );
    assert_no_bom_egress(&artifacts_dir);
}

#[test]
fn render_artifacts_rejects_corrupt_latest_plan_before_writing_artifacts() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("apply-artifacts");
    run_design(&ws);
    std::fs::write(
        ws.join("plans/plan_99999999T999999_999999999Z.json"),
        "not: [json",
    )
    .unwrap();

    let out = computwin()
        .args(["render-artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .output()
        .unwrap();

    assert!(
        !out.status.success(),
        "render-artifacts must not reinterpret a corrupt latest plan as no plan\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !artifacts_dir.exists(),
        "render-artifacts must reject the corrupt plan before creating artifact output"
    );
}

#[test]
fn artifacts_rejects_corrupt_timeline_when_classifying_work_orders() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("artifacts");
    run_design(&ws);

    let cutsheet = workspace_root().join("examples/cutsheets/sample_cutsheet.csv");
    let devices = workspace_root().join("examples/cutsheets/sample_devices.json");
    let gather = computwin()
        .args(["gather"])
        .arg(cutsheet)
        .args(["-w"])
        .arg(&ws)
        .arg("--devices")
        .arg(devices)
        .args(["--medium", "fiber"])
        .output()
        .unwrap();
    assert!(
        gather.status.success(),
        "gather failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&gather.stdout),
        String::from_utf8_lossy(&gather.stderr)
    );
    // Approve the plan, so artifacts reaches drift classification instead of
    // stopping at "reconciliation plan is not approved".
    let plan = computwin()
        .args(["plan", "-w"])
        .arg(&ws)
        .arg("--approve")
        .output()
        .unwrap();
    assert!(
        plan.status.success(),
        "plan failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&plan.stdout),
        String::from_utf8_lossy(&plan.stderr)
    );

    let index_path = ws.join("timeline/index.jsonl");
    let mut index = std::fs::read_to_string(&index_path).unwrap();
    index.push_str("{malformed existing timeline index\n");
    std::fs::write(index_path, index).unwrap();

    let out = computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .arg("--work-orders")
        .output()
        .unwrap();

    assert!(
        !out.status.success(),
        "artifacts must not suppress corrupt timeline classification\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("timeline index line"),
        "artifacts must fail on the corrupt timeline, not earlier:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !artifacts_dir.exists(),
        "timeline validation must happen before artifact output is created"
    );
}

#[test]
fn artifacts_rejects_a_corrupt_head_expected_delta_when_classifying_work_orders() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("artifacts");
    run_design(&ws);

    let cutsheet = workspace_root().join("examples/cutsheets/sample_cutsheet.csv");
    let devices = workspace_root().join("examples/cutsheets/sample_devices.json");
    let gather = computwin()
        .args(["gather"])
        .arg(cutsheet)
        .args(["-w"])
        .arg(&ws)
        .arg("--devices")
        .arg(devices)
        .args(["--medium", "fiber"])
        .output()
        .unwrap();
    assert!(
        gather.status.success(),
        "gather failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&gather.stdout),
        String::from_utf8_lossy(&gather.stderr)
    );
    // Approve the plan, so artifacts reaches drift classification instead of
    // stopping at "reconciliation plan is not approved".
    let plan = computwin()
        .args(["plan", "-w"])
        .arg(&ws)
        .arg("--approve")
        .output()
        .unwrap();
    assert!(
        plan.status.success(),
        "plan failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&plan.stdout),
        String::from_utf8_lossy(&plan.stderr)
    );

    // Overwrite the HEAD row's delta blob: only the hash check catches it.
    let refs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(ws.join("timeline/refs.json")).unwrap()).unwrap();
    let head = refs["HEAD-desired"].as_str().unwrap().to_string();
    let blob = std::fs::read_to_string(ws.join("timeline/index.jsonl"))
        .unwrap()
        .lines()
        .find_map(|line| {
            let row: serde_json::Value = serde_json::from_str(line).ok()?;
            (row["id"] == head.as_str())
                .then(|| row["expected_delta"]["blob"].as_str().unwrap().to_string())
        })
        .expect("HEAD-desired row");
    std::fs::write(
        ws.join(format!("timeline/objects/sha256/{blob}.blob")),
        b"structural-delta-v1\n{}\n",
    )
    .unwrap();

    let out = computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .arg("--work-orders")
        .output()
        .unwrap();

    assert!(
        !out.status.success(),
        "artifacts must not suppress corrupt timeline classification\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("timeline integrity failure"),
        "artifacts must fail on the corrupt timeline, not earlier:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !artifacts_dir.exists(),
        "timeline validation must happen before artifact output is created"
    );
}

#[test]
fn strict_construction_egress_fails_closed_before_any_output() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    run_design(&ws);

    let artifact_output = tmp.path().join("strict-artifacts");
    let artifacts = computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifact_output)
        .args(["--bom", "--require-checked"])
        .output()
        .unwrap();
    assert!(!artifacts.status.success());
    assert!(!artifact_output.exists());

    let costed_output = tmp.path().join("strict-costed");
    let costed = computwin()
        .args(["costed-bom", "-w"])
        .arg(&ws)
        .arg("--parts")
        .arg(parts_reference())
        .args(["-o"])
        .arg(&costed_output)
        .arg("--require-checked")
        .output()
        .unwrap();
    assert!(!costed.status.success());
    assert!(!costed_output.exists());

    let apply_output = tmp.path().join("strict-apply");
    let apply = computwin()
        .args(["render-artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&apply_output)
        .args(["--dry-run", "--require-checked"])
        .output()
        .unwrap();
    assert!(!apply.status.success());
    assert!(!apply_output.exists());

    for output in [&artifacts, &costed, &apply] {
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("requires checked authority"),
            "strict egress must report the missing construction authority:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// RT-ARCH-757: the validated BOM lists every purchasable component, and the
/// command warns when any of them has no bound part.
#[test]
fn artifacts_warn_when_purchasable_components_have_no_bound_part() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let artifacts_dir = tmp.path().join("artifacts");
    run_design(&ws);

    let out = computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .args(["-o"])
        .arg(&artifacts_dir)
        .arg("--all")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "artifacts failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    // The warning counts exactly what the file lists: component lines (one
    // per component and printed identity), not distinct components.
    let lines = crate::common::csv_maps(&artifacts_dir.join("validated_materialized_bom.csv"));
    let unbound = lines
        .iter()
        .filter(|row| row["part_status"] == "unbound")
        .count();
    assert!(unbound > 0);
    let expected = format!(
        "{unbound} of {} component lines in validated_materialized_bom.csv have no bound part",
        lines.len()
    );
    assert!(
        stderr.contains(&expected),
        "expected {expected:?} in:\n{stderr}"
    );
    // Trial 4, finding 13: the warning says what binds a part and how.
    assert!(
        stderr.contains("declares a \"part_number\" field") && stderr.contains("--parts FILE"),
        "{stderr}"
    );

    let (_, model) = crate::common::verified_model(&ws.join("desired"));
    let fabric = model.flat_view().unwrap().fabric;
    let switches: Vec<_> = fabric.switches.iter().map(|switch| &switch.path).collect();
    assert!(!switches.is_empty());
    let rows = crate::common::csv_maps(&artifacts_dir.join("validated_materialized_bom.csv"));
    for switch in &switches {
        assert!(
            rows.iter().any(|row| &row["component"] == *switch
                && row["category"] == "switch"
                && row["part_status"] == "unbound"),
            "{switch} in {rows:?}"
        );
    }
}
