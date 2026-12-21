//! RT-ARCH-035: operational reconciliation plans are bound to their inputs.
//!
//! Every scenario reconciles, changes exactly one bound input, and then asks
//! `render-artifacts` to emit work orders. A plan whose desired state, observed snapshot,
//! lens, link scope, evidence policy or approval no longer matches must be
//! rejected before any artifact output or audit row is written. The same
//! scenarios also check workspace-bound verification (`verify-artifacts
//! --workspace`, RT-ARCH-767).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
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

fn design(ws: &Path, intent: &str) {
    ok(computwin()
        .arg("design")
        .arg(root().join(intent))
        .arg("-w")
        .arg(ws)
        .output()
        .unwrap());
}

fn gather(ws: &Path, cutsheet: &Path) {
    ok(computwin()
        .arg("gather")
        .arg(cutsheet)
        .arg("--devices")
        .arg(root().join("examples/cutsheets/sample_devices.json"))
        .args(["--medium", "fiber", "-w"])
        .arg(ws)
        .output()
        .unwrap());
}

fn sample_cutsheet() -> PathBuf {
    root().join("examples/cutsheets/sample_cutsheet.csv")
}

fn plan(ws: &Path, extra: &[&str]) {
    ok(computwin()
        .args(["plan", "-w"])
        .arg(ws)
        .args(extra)
        .output()
        .unwrap());
}

/// A reconciled workspace whose latest plan was explicitly approved.
fn approved_workspace(tmp: &Path) -> PathBuf {
    let ws = tmp.join("ws");
    design(&ws, "examples/designs/minimal-leaf-spine/design.v");
    gather(&ws, &sample_cutsheet());
    plan(&ws, &["--approve"]);
    ws
}

fn latest_plan_file(ws: &Path) -> PathBuf {
    let mut plans: Vec<_> = std::fs::read_dir(ws.join("plans"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("plan_"))
        })
        .collect();
    plans.sort();
    plans.pop().expect("a saved plan")
}

fn audit_bytes(ws: &Path) -> Vec<u8> {
    std::fs::read(ws.join("audit/log.jsonl")).unwrap_or_default()
}

fn apply(ws: &Path, output: &Path) -> Output {
    computwin()
        .args(["render-artifacts", "-w"])
        .arg(ws)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

/// Artifact rendering must fail, create no output directory and leave the audit log alone.
fn assert_rejected(ws: &Path, tmp: &Path, needle: &str) {
    let output = tmp.join("apply-out");
    let audit = audit_bytes(ws);
    let result = apply(ws, &output);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success(),
        "render-artifacts must reject the plan\nstdout:\n{}\nstderr:\n{stderr}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(
        stderr.contains(needle),
        "rejection must name `{needle}`:\n{stderr}"
    );
    assert!(
        !output.exists(),
        "rejection must happen before artifact output is created"
    );
    assert_eq!(
        audit_bytes(ws),
        audit,
        "rejection must not append audit rows"
    );
}

#[test]
fn approved_current_plan_emits_work_orders() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace(tmp.path());
    let output = tmp.path().join("apply-out");
    ok(apply(&ws, &output));
    assert!(output.join("work_orders.csv").is_file());
}

#[test]
fn unapproved_plan_is_not_operational() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    design(&ws, "examples/designs/minimal-leaf-spine/design.v");
    gather(&ws, &sample_cutsheet());
    plan(&ws, &[]);
    assert_rejected(&ws, tmp.path(), "not approved");
}

#[test]
fn desired_change_invalidates_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace(tmp.path());
    design(&ws, "examples/designs/onboarding-leaf-spine/design.v");
    assert_rejected(&ws, tmp.path(), "desired");
}

#[test]
fn observed_change_invalidates_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace(tmp.path());
    // Same cables, one observed length changed.
    let csv = std::fs::read_to_string(sample_cutsheet()).unwrap();
    let edited = csv.replace(
        "CAB-016,leaf-04,ports/leaf-04/p1,node-08,ports/node-08/nic0,Mpo12,Mpo12,12,2.0",
        "CAB-016,leaf-04,ports/leaf-04/p1,node-08,ports/node-08/nic0,Mpo12,Mpo12,12,3.0",
    );
    assert_ne!(edited, csv);
    let changed = tmp.path().join("changed.csv");
    std::fs::write(&changed, edited).unwrap();
    gather(&ws, &changed);
    assert_rejected(&ws, tmp.path(), "observed");
}

#[test]
fn tampered_lens_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace(tmp.path());
    let path = latest_plan_file(&ws);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("Mixed"), "{text}");
    std::fs::write(&path, text.replace("Mixed", "DesiredOnly")).unwrap();
    assert_rejected(&ws, tmp.path(), "plan");
}

#[test]
fn bare_legacy_plan_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace(tmp.path());
    std::fs::write(
        ws.join("plans/plan_99999999T999999_999999999Z.json"),
        "generated_at: 2026-01-01T00:00:00Z\nlens: Mixed\ndiffs: []\nsummary:\n  missing: 0\n  unexpected: 0\n  conflicts: 0\n  stale: 0\n  matched: 0\n  total_desired: 0\n  total_observed: 0\n",
    )
    .unwrap();
    assert_rejected(&ws, tmp.path(), "plan");
}

// ---------------------------------------------------------------------------
// RT-ARCH-767: work orders issue the HEAD-desired change's rollout.
// ---------------------------------------------------------------------------

const WORK_ORDER_HEADER: &str = "order_id,action,priority,reason,change_id,description,source,destination,cable_id,assembly,source_label,destination_label,length_m";

/// Exact id of the change `HEAD-desired` names, read without creating
/// timeline files.
fn head_desired_change_id(ws: &Path) -> String {
    fabric_workspace::timeline::TimelineStore::read_only(ws)
        .refs()
        .unwrap()
        .get("HEAD-desired")
        .expect("HEAD-desired ref")
        .clone()
}

fn latest_plan_summary(ws: &Path) -> fabric_reconcile::DiffSummary {
    fabric_workspace::Workspace::open(ws)
        .unwrap()
        .load_latest_plan()
        .unwrap()
        .expect("a latest plan")
        .plan()
        .summary
        .clone()
}

/// `work_orders.csv` as header-keyed rows. The file must hold no quoted
/// field and every row exactly one cell per header column, so splitting on
/// commas is exact.
fn work_order_rows(dir: &Path) -> Vec<std::collections::BTreeMap<String, String>> {
    let text = std::fs::read_to_string(dir.join("work_orders.csv")).unwrap();
    assert!(!text.contains('"'), "unexpected quoted field:\n{text}");
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().expect("header").split(',').collect();
    assert_eq!(header.join(","), WORK_ORDER_HEADER);
    lines
        .map(|line| {
            let cells: Vec<&str> = line.split(',').collect();
            assert_eq!(cells.len(), header.len(), "{line}");
            header
                .iter()
                .zip(cells)
                .map(|(key, value)| ((*key).to_owned(), value.to_owned()))
                .collect()
        })
        .collect()
}

fn count(rows: &[std::collections::BTreeMap<String, String>], action: &str) -> usize {
    rows.iter().filter(|row| row["action"] == action).count()
}

fn gather_without_devices(ws: &Path, cutsheet: &Path) {
    ok(computwin()
        .arg("gather")
        .arg(cutsheet)
        .arg("-w")
        .arg(ws)
        .output()
        .unwrap());
}

#[test]
fn approved_plan_issues_head_change_installs_as_work_orders() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace(tmp.path());
    let summary = latest_plan_summary(&ws);
    assert_eq!((summary.missing, summary.unexpected), (16, 16));
    let output = tmp.path().join("out");
    ok(apply(&ws, &output));
    let change = head_desired_change_id(&ws);
    let rows = work_order_rows(&output);
    let installs: Vec<_> = rows.iter().filter(|r| r["action"] == "INSTALL").collect();
    assert_eq!(installs.len(), summary.missing, "{rows:?}");
    for row in installs {
        assert_eq!(row["reason"], "planned_change", "{row:?}");
        assert_eq!(row["change_id"], change, "{row:?}");
    }
    let investigations: Vec<_> = rows
        .iter()
        .filter(|r| r["action"] == "INVESTIGATE")
        .collect();
    assert_eq!(investigations.len(), summary.unexpected, "{rows:?}");
    for row in investigations {
        assert_eq!(row["reason"], "unexpected_drift", "{row:?}");
        assert_eq!(row["change_id"], "", "{row:?}");
    }
}

#[test]
fn planned_change_issues_installs_and_removals() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let review = tmp.path().join("review");
    design(&ws, "examples/designs/minimal-leaf-spine/design.v");
    ok(computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .arg("-o")
        .arg(&review)
        .output()
        .unwrap());
    gather_without_devices(&ws, &review.join("cable_schedule.csv"));
    ok(computwin()
        .args(["change", "apply"])
        .arg(root().join("examples/designs/onboarding-leaf-spine/design.v"))
        .args(["-m", "move", "-w"])
        .arg(&ws)
        .output()
        .unwrap());
    plan(&ws, &["--approve"]);
    let summary = latest_plan_summary(&ws);
    assert!(summary.missing > 0 && summary.unexpected > 0, "{summary:?}");
    let change = head_desired_change_id(&ws);

    let dry = ok(computwin()
        .args(["render-artifacts", "--dry-run", "-w"])
        .arg(&ws)
        .arg("-o")
        .arg(tmp.path().join("dry"))
        .output()
        .unwrap());
    let stdout = String::from_utf8_lossy(&dry.stdout);
    for needle in [
        format!("{} INSTALL orders (planned_change)", summary.missing),
        format!("{} REMOVE orders (planned_change)", summary.unexpected),
        change.clone(),
        "work_orders.csv".to_owned(),
    ] {
        assert!(stdout.contains(&needle), "missing {needle:?} in:\n{stdout}");
    }

    let output = tmp.path().join("out");
    ok(apply(&ws, &output));
    let rows = work_order_rows(&output);
    assert_eq!(count(&rows, "INSTALL"), summary.missing, "{rows:?}");
    assert_eq!(count(&rows, "REMOVE"), summary.unexpected, "{rows:?}");
    assert_eq!(count(&rows, "INVESTIGATE"), 0, "{rows:?}");
    for row in &rows {
        assert_eq!(row["reason"], "planned_change", "{row:?}");
        assert_eq!(row["change_id"], change, "{row:?}");
    }

    let csv = std::fs::read_to_string(review.join("cable_schedule.csv")).unwrap();
    assert!(csv.contains(",leaf_a,leaf_a/p8,spine,spine/p0,"));
    let amended = tmp.path().join("amended.csv");
    std::fs::write(
        &amended,
        csv.replacen(
            ",leaf_a,leaf_a/p8,spine,spine/p0,",
            ",leaf_a,leaf_a/p8,spine,spine/p15,",
            1,
        ),
    )
    .unwrap();
    let mut devices: Vec<_> = (0..8)
        .map(|i| serde_json::json!({"name": format!("hosts[{i}]/server"), "type": "compute"}))
        .collect();
    devices.extend([
        serde_json::json!({"name": "leaf_a", "type": "switch", "tier": "leaf"}),
        serde_json::json!({"name": "leaf_b", "type": "switch", "tier": "leaf"}),
        serde_json::json!({"name": "spine", "type": "switch", "tier": "spine"}),
    ]);
    let device_metadata = tmp.path().join("devices.json");
    std::fs::write(
        &device_metadata,
        serde_json::json!({
            "format": "computwin.cutsheet-devices/v1",
            "switch_tiers": ["leaf", "spine"],
            "devices": devices,
        })
        .to_string(),
    )
    .unwrap();
    ok(computwin()
        .arg("gather")
        .arg(&amended)
        .arg("--devices")
        .arg(&device_metadata)
        .arg("-w")
        .arg(&ws)
        .output()
        .unwrap());
    plan(&ws, &["--approve"]);
    let output = tmp.path().join("out-with-extra-cable");
    ok(apply(&ws, &output));
    let rows = work_order_rows(&output);
    assert_eq!(count(&rows, "REMOVE"), summary.unexpected - 1, "{rows:?}");
    assert_eq!(count(&rows, "INVESTIGATE"), 1, "{rows:?}");
    let extra = rows
        .iter()
        .find(|row| row["destination"] == "spine/p15")
        .expect("work order for the unexpected cable");
    assert_eq!(extra["action"], "INVESTIGATE");
    assert_eq!(extra["reason"], "unexpected_drift");
    assert!(extra["change_id"].is_empty());
}

/// XIAO retest of RT-ARCH-767: an approved plan whose missing links are all
/// legs of a trunk harness (the cable-harness fixture is one 4-way fanout)
/// must issue an INSTALL for each missing leg from `artifacts --work-orders`
/// and from `render-artifacts`, instead of writing no work orders silently.
#[test]
fn missing_assembly_legs_are_issued_as_work_orders() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let review = tmp.path().join("review");
    design(&ws, "tests/fixtures/verilog/cable-harness/design.v");
    ok(computwin()
        .args(["artifacts", "-w"])
        .arg(&ws)
        .arg("-o")
        .arg(&review)
        .output()
        .unwrap());
    // Observe every leg but the last two.
    let schedule = std::fs::read_to_string(review.join("cable_schedule.csv")).unwrap();
    let lines: Vec<&str> = schedule.lines().collect();
    assert_eq!(lines.len(), 5, "{schedule}");
    let partial = tmp.path().join("partial.csv");
    std::fs::write(&partial, lines[..3].join("\n") + "\n").unwrap();
    gather_without_devices(&ws, &partial);
    plan(&ws, &["--approve"]);
    let summary = latest_plan_summary(&ws);
    assert_eq!((summary.missing, summary.matched), (2, 2), "{summary:?}");
    let change = head_desired_change_id(&ws);

    let work_orders = tmp.path().join("wo");
    let offline = || {
        let mut command = computwin();
        command.env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys");
        command
    };
    ok(offline()
        .args(["artifacts", "--work-orders", "-w"])
        .arg(&ws)
        .arg("-o")
        .arg(&work_orders)
        .output()
        .unwrap());
    let rendered = tmp.path().join("rendered");
    ok(offline()
        .args(["render-artifacts", "-w"])
        .arg(&ws)
        .arg("-o")
        .arg(&rendered)
        .output()
        .unwrap());
    let schedule = schedule_by_ports(&review);
    for dir in [&work_orders, &rendered] {
        let rows = work_order_rows(dir);
        assert_eq!(rows.len(), 2, "{rows:?}");
        for (row, host) in rows.iter().zip(["hosts[2]", "hosts[3]"]) {
            assert_eq!(row["action"], "INSTALL", "{row:?}");
            assert_eq!(row["reason"], "planned_change", "{row:?}");
            assert_eq!(row["change_id"], change, "{row:?}");
            assert!(row["destination"].starts_with(host), "{row:?}");
            // XIAO w3: the row names the parent assembly and its leg, so the
            // crew installs the assembly, with the leg's printed labels.
            let [id, source_label, destination_label, length] =
                &schedule[&(row["source"].clone(), row["destination"].clone())];
            assert!(id.starts_with("harness#"), "{id}");
            assert_eq!(&row["cable_id"], id, "{row:?}");
            assert_eq!(row["assembly"], "harness", "{row:?}");
            assert_eq!(&row["source_label"], source_label, "{row:?}");
            assert_eq!(&row["destination_label"], destination_label, "{row:?}");
            assert_eq!(&row["length_m"], length, "{row:?}");
            assert!(row["description"].contains("assembly harness"), "{row:?}");
        }
    }
}

/// `cable_schedule.csv` rows keyed by their (a_port, b_port) pair, in both
/// orientations, as (cable_id, label at the key's first port, label at its
/// second port, length_m). Cable ids and labels hold no comma.
fn schedule_by_ports(dir: &Path) -> std::collections::BTreeMap<(String, String), [String; 4]> {
    let text = std::fs::read_to_string(dir.join("cable_schedule.csv")).unwrap();
    assert!(!text.contains('"'), "unexpected quoted field:\n{text}");
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().expect("header").split(',').collect();
    let column = |name: &str| header.iter().position(|c| *c == name).unwrap();
    let (id, a_port, b_port, length, a_label, b_label) = (
        column("cable_id"),
        column("a_port"),
        column("b_port"),
        column("length_m"),
        column("a_label"),
        column("b_label"),
    );
    let mut rows = std::collections::BTreeMap::new();
    for line in lines {
        let cells: Vec<&str> = line.split(',').collect();
        let cell = |i: usize| cells[i].to_owned();
        rows.insert(
            (cell(a_port), cell(b_port)),
            [cell(id), cell(a_label), cell(b_label), cell(length)],
        );
        rows.insert(
            (cell(b_port), cell(a_port)),
            [cell(id), cell(b_label), cell(a_label), cell(length)],
        );
    }
    rows
}

/// XIAO w3: a work order names the designed cable it installs, its printed
/// labels (oriented to the row's source and destination) and its length, as
/// the set's cable schedule and labels print them. An unexpected link names
/// the observed cable id from the cut sheet.
#[test]
fn work_orders_name_the_cable_labels_and_length() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace(tmp.path());
    let output = tmp.path().join("out");
    ok(apply(&ws, &output));
    let schedule = schedule_by_ports(&output);
    let labels = std::fs::read_to_string(output.join("cable_labels.csv")).unwrap();
    let observed = std::fs::read_to_string(sample_cutsheet()).unwrap();
    let rows = work_order_rows(&output);
    assert_eq!(count(&rows, "INSTALL"), 16, "{rows:?}");
    for row in &rows {
        if row["action"] == "INSTALL" {
            let key = (row["source"].clone(), row["destination"].clone());
            let [id, source_label, destination_label, length] =
                schedule.get(&key).unwrap_or_else(|| panic!("{row:?}"));
            assert_eq!(&row["cable_id"], id, "{row:?}");
            assert_eq!(&row["source_label"], source_label, "{row:?}");
            assert_eq!(&row["destination_label"], destination_label, "{row:?}");
            assert_eq!(&row["length_m"], length, "{row:?}");
            assert!(!length.is_empty() && !source_label.is_empty(), "{row:?}");
            assert!(
                labels.contains(&format!("{source_label},cable,{id},")),
                "{row:?}"
            );
            assert_eq!(row["assembly"], "", "{row:?}");
        } else {
            assert_eq!(row["action"], "INVESTIGATE", "{row:?}");
            assert!(row["cable_id"].starts_with("CAB-"), "{row:?}");
            let line = observed
                .lines()
                .find(|line| line.starts_with(&format!("{},", row["cable_id"])))
                .unwrap_or_else(|| panic!("{row:?}"));
            assert!(line.contains(&row["source"]), "{row:?} {line}");
        }
    }
}

fn verify_with(ws: &Path, dir: &Path) -> Output {
    computwin()
        .args(["verify-artifacts", "--workspace"])
        .arg(ws)
        .arg(dir)
        .output()
        .unwrap()
}

#[test]
fn verify_artifacts_with_workspace_rejects_work_orders_from_a_superseded_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace(tmp.path());
    let out = tmp.path().join("out");
    ok(apply(&ws, &out));
    ok(verify_with(&ws, &out));

    // The CAB-016 length edit of observed_change_invalidates_plan, not planned.
    let csv = std::fs::read_to_string(sample_cutsheet()).unwrap();
    let edited = csv.replace(
        "CAB-016,leaf-04,ports/leaf-04/p1,node-08,ports/node-08/nic0,Mpo12,Mpo12,12,2.0",
        "CAB-016,leaf-04,ports/leaf-04/p1,node-08,ports/node-08/nic0,Mpo12,Mpo12,12,3.0",
    );
    assert_ne!(edited, csv);
    let changed = tmp.path().join("changed.csv");
    std::fs::write(&changed, edited).unwrap();
    gather(&ws, &changed);
    let stale = verify_with(&ws, &out);
    assert!(!stale.status.success());
    let text = String::from_utf8_lossy(&stale.stderr);
    for needle in ["is stale", "reconcile_plan", "no current approved plan"] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }

    plan(&ws, &["--approve"]);
    let superseded = verify_with(&ws, &out);
    assert!(!superseded.status.success());
    let text = String::from_utf8_lossy(&superseded.stderr);
    assert!(text.contains("reconcile_plan"), "{text}");

    let out2 = tmp.path().join("out2");
    ok(apply(&ws, &out2));
    ok(verify_with(&ws, &out2));
}

/// RT-ARCH-767: a set whose work orders were labelled under a different
/// HEAD-desired classification is stale on that input alone. The plan, the
/// materialized view and the files are all current, so only the
/// `drift_classification` binding can report it.
#[test]
fn verify_artifacts_with_workspace_flags_a_stale_drift_classification_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = approved_workspace(tmp.path());
    let out = tmp.path().join("out");
    ok(apply(&ws, &out));
    ok(verify_with(&ws, &out));

    let manifest_path = out.join("computwin-artifact-set.v1.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    let current = manifest["inputs"]["drift_classification"]["digest"]
        .as_str()
        .expect("a drift_classification binding")
        .to_owned();
    let other = format!("sha256:{}", "0".repeat(64));
    assert_ne!(current, other);
    manifest["inputs"]["drift_classification"]["digest"] = other.clone().into();
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    let stale = verify_with(&ws, &out);
    assert!(!stale.status.success());
    let text = String::from_utf8_lossy(&stale.stderr);
    assert!(text.contains("is stale"), "{text}");
    assert!(
        text.contains(&format!(
            "artifact set input 'drift_classification' is stale: bound {other} but the current \
             input is {current}"
        )),
        "{text}"
    );
    for input in ["reconcile_plan", "materialized_view", "artifact_options"] {
        assert!(!text.contains(&format!("input '{input}'")), "{text}");
    }
    assert!(!text.contains("failed integrity verification"), "{text}");
}

#[test]
fn detached_plan_drift_counts_every_link_in_a_run() {
    use fabric_reconcile::{Evidence, ObservedLink, ObservedTopology};
    use std::fs;

    let scratch = tempfile::tempdir().unwrap();
    let source = scratch.path().join("source");
    let project = source.join("examples/designs/striped-row-800g");
    fs::create_dir_all(&project).unwrap();
    let spec = "specifications/configured/striped-row-800g.json";
    fs::create_dir_all(source.join(spec).parent().unwrap()).unwrap();
    fs::copy(root().join(spec), source.join(spec)).unwrap();
    for file in ["design.v", "components.v", "constraints.tcl", "design.json"] {
        fs::copy(
            root().join("examples/designs/striped-row-800g").join(file),
            project.join(file),
        )
        .unwrap();
    }
    let manifest = project.join("design.json");
    let graph = scratch.path().join("sealed.graph");
    ok(computwin()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    assert!(!graph.join("meta.json").exists());
    let (anchored_seal, stored) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(&manifest, &anchored_seal);
    assert_eq!(stored.fabric().unwrap().connections.len(), 384);
    fs::remove_dir_all(&source).unwrap();

    let mut observed = ObservedTopology::empty_now("observed");
    observed.links.push(ObservedLink {
        src_device: "retired-a".into(),
        src_port: "retired-a/p0".into(),
        dst_device: "retired-b".into(),
        dst_port: "retired-b/p0".into(),
        cable_id: None,
        connector_type: None,
        medium: None,
        length_m: None,
        evidence: Evidence::import_now("test"),
    });
    let offline = || {
        let mut cmd = computwin();
        cmd.env("COMPUTWIN_YOSYS", "/disabled/source-free-yosys");
        cmd
    };
    let mut summaries = Vec::new();
    for (name, input) in [
        ("dir.ws", graph.clone()),
        ("sqlite.ws", graph.join("model.sqlite")),
    ] {
        let workspace = scratch.path().join(name);
        ok(offline()
            .arg("design")
            .arg(&input)
            .arg("-w")
            .arg(&workspace)
            .output()
            .unwrap());
        let mut saved = fabric_workspace::Workspace::open(&workspace).unwrap();
        saved.save_observed(&observed).unwrap();
        let output = ok(offline()
            .args(["plan", "--lens", "desired-only", "--approve", "-w"])
            .arg(&workspace)
            .output()
            .unwrap());
        let doc = saved.load_latest_plan().unwrap().unwrap();
        assert_eq!(doc.plan().summary.missing, 384);
        assert_eq!(doc.plan().summary.unexpected, 1);
        assert!(doc.plan().diffs.iter().any(|diff| matches!(
            diff,
            fabric_reconcile::Diff::Missing { run: Some(run), .. } if run.count > 1
        )));
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            stdout.contains("Change-aware drift: 384 confirmed"),
            "{stdout}"
        );
        assert!(stdout.contains(", 1 unexpected"), "{stdout}");
        assert!(
            stdout.contains("  Confirmed: 384 appeared, 0 resolved, 0 persisting"),
            "{stdout}"
        );
        assert!(
            stdout.contains("  Unexpected: 1 appeared, 0 resolved, 0 persisting"),
            "{stdout}"
        );
        summaries.push(doc.plan().summary.clone());
    }
    assert_eq!(summaries[0], summaries[1]);
}
