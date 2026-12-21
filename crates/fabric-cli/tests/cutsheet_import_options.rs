//! RT-ARCH-787: `gather` and `diff` author the decommissioned-row policy,
//! load the typed panel contract and report the disposition of every row.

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

fn sheets() -> PathBuf {
    root().join("examples/cutsheets")
}

fn csv() -> PathBuf {
    sheets().join("sample_cutsheet_panels.csv")
}

fn devices() -> PathBuf {
    sheets().join("sample_cutsheet_panels.devices.json")
}

fn panels() -> PathBuf {
    sheets().join("sample_cutsheet_panels.panels.json")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn workspace(tmp: &Path) -> PathBuf {
    let ws = tmp.join("ws");
    let out = computwin()
        .arg("design")
        .arg(root().join("examples/designs/cutsheet-sample-infer/design.v"))
        .arg("-w")
        .arg(&ws)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    ws
}

fn gather(ws: &Path, sheet: &Path, devs: &Path, flags: &[&str]) -> Output {
    computwin()
        .arg("gather")
        .arg(sheet)
        .args(["--provider", "csv", "--medium", "fiber", "--devices"])
        .arg(devs)
        .arg("-w")
        .arg(ws)
        .args(flags)
        .output()
        .unwrap()
}

fn panel_sample(ws: &Path, flags: &[&str]) -> Output {
    gather(ws, &csv(), &devices(), flags)
}

#[test]
fn decommissioned_row_without_the_option_fails_naming_it() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    let out = panel_sample(&ws, &[]);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("row 18"), "{stderr}");
    assert!(stderr.contains("--decommissioned exclude"), "{stderr}");
}

#[test]
fn decommissioned_exclude_imports_the_sample_and_reports_the_excluded_row() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    let record = tmp.path().join("dispositions.json");
    let flags = [
        "--decommissioned",
        "exclude",
        "--dispositions-out",
        record.to_str().unwrap(),
    ];
    let out = panel_sample(&ws, &flags);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(stdout.contains("Gathered: 10 devices, 8 links"), "{stdout}");
    assert!(stdout.contains("rows gathered: 16"), "{stdout}");
    assert!(
        stdout.contains("decommissioned rows excluded: 1 (rows 18)"),
        "{stdout}"
    );
    assert!(stdout.contains("blank rows skipped: 0"), "{stdout}");

    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&record).unwrap()).unwrap();
    assert_eq!(json["format"], "computwin.cutsheet-dispositions/v1");
    assert_eq!(json["decommissioned_policy"], "exclude");
    assert_eq!(json["rows_gathered"], 16);
    assert_eq!(json["dispositions"][0]["kind"], "decommissioned_row");
    assert_eq!(json["dispositions"][0]["row"], 18);
    assert_eq!(json["dispositions"][0]["cable_id"], "OLD-001");

    // The record is never overwritten.
    assert!(!panel_sample(&ws, &flags).status.success());
}

#[test]
fn decommissioned_include_imports_the_row_as_a_cable() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    let out = panel_sample(&ws, &["--decommissioned", "include"]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(stdout.contains("rows gathered: 17"), "{stdout}");
    assert!(
        stdout.contains("decommissioned rows excluded: 0"),
        "{stdout}"
    );

    let bad = panel_sample(&ws, &["--decommissioned", "keep"]);
    assert!(!bad.status.success());
    let stderr = text(&bad.stderr);
    assert!(stderr.contains("exclude or include"), "{stderr}");
}

#[test]
fn panel_contract_reaches_the_parser_and_binds_every_panel_face() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    let panels_path = panels();
    let panels_arg = panels_path.to_str().unwrap();
    let out = panel_sample(
        &ws,
        &["--decommissioned", "exclude", "--panels", panels_arg],
    );
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(
        stdout.contains("panel contract: 2 panels, 16 face bindings"),
        "{stdout}"
    );

    // The contract judges the rows: the decommissioned row's panel port has no
    // authored binding, so including it fails closed under the contract.
    let included = panel_sample(
        &ws,
        &["--decommissioned", "include", "--panels", panels_arg],
    );
    assert!(!included.status.success());
    let stderr = text(&included.stderr);
    assert!(
        stderr.contains("panels/pp-rack1/p5") && stderr.contains("no authored position binding"),
        "{stderr}"
    );

    // A contract with another format is refused.
    let wrong = tmp.path().join("wrong.json");
    let body = std::fs::read_to_string(&panels_path)
        .unwrap()
        .replace("cutsheet-panels/v1", "cutsheet-panels/v9");
    std::fs::write(&wrong, body).unwrap();
    let bad = panel_sample(
        &ws,
        &[
            "--decommissioned",
            "exclude",
            "--panels",
            wrong.to_str().unwrap(),
        ],
    );
    assert!(!bad.status.success());
    let stderr = text(&bad.stderr);
    assert!(stderr.contains("--panels"), "{stderr}");
}

#[test]
fn blank_rows_and_ignored_columns_are_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    let sheet = tmp.path().join("sheet.csv");
    std::fs::write(
        &sheet,
        "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,note\n\
         c1,left,left/nic0,right,right/nic0,LcDuplex,LcDuplex,2,1,spare\n,,,,,,,,\n",
    )
    .unwrap();
    let devs = tmp.path().join("devices.json");
    std::fs::write(
        &devs,
        r#"{"format":"computwin.cutsheet-devices/v1","devices":[{"name":"left","type":"compute","height_u":2},{"name":"right","type":"compute","height_u":2}]}"#,
    )
    .unwrap();
    let out = gather(&ws, &sheet, &devs, &["--ignore-column", "note"]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(stdout.contains("rows gathered: 1"), "{stdout}");
    assert!(
        stdout.contains("blank rows skipped: 1 (rows 3)"),
        "{stdout}"
    );
    assert!(stdout.contains("ignored columns: 1 (note)"), "{stdout}");
}

#[test]
fn diff_takes_the_same_options() {
    let run = |flags: &[&str]| {
        computwin()
            .arg("diff")
            .arg(csv())
            .arg(csv())
            .args(["--medium", "fiber", "--devices"])
            .arg(devices())
            .args(flags)
            .args(["--format", "json"])
            .output()
            .unwrap()
    };
    let without = run(&[]);
    assert!(!without.status.success());
    let stderr = text(&without.stderr);
    assert!(stderr.contains("--decommissioned"), "{stderr}");

    let panels_path = panels();
    let with = run(&[
        "--decommissioned",
        "exclude",
        "--panels",
        panels_path.to_str().unwrap(),
    ]);
    assert!(with.status.success(), "{}", text(&with.stderr));
    let plan: serde_json::Value = serde_json::from_slice(&with.stdout).unwrap();
    assert_eq!(plan["summary"]["matched"], 8);
    assert_eq!(plan["summary"]["missing"], 0);
    let stderr = text(&with.stderr);
    assert!(
        stderr.contains("decommissioned rows excluded: 1 (rows 18)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("panel contract: 2 panels, 16 face bindings"),
        "{stderr}"
    );

    // The disposition record needs exactly one cut-sheet input.
    let tmp = tempfile::tempdir().unwrap();
    let record = tmp.path().join("d.json");
    let two = run(&[
        "--decommissioned",
        "exclude",
        "--dispositions-out",
        record.to_str().unwrap(),
    ]);
    assert!(!two.status.success());
    assert!(!record.exists());
}
