//! RT-ARCH-813: `init --from-cutsheet` writes the first design of an existing datacenter from its
//! cut sheet, and `diff --local-port-names` proves it against that sheet.
//!
//! The sample sheets under `examples/cutsheets/datacenter/` are cut from a reference model, so
//! the expected import is known and each test asserts counts and names, never a saved output.

use serde_json::Value;
use std::fs;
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

fn samples() -> PathBuf {
    root().join("examples/cutsheets/datacenter")
}

fn sample(name: &str) -> PathBuf {
    samples().join(format!("leaf-spine-hall{name}"))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn ok(output: Output) -> Output {
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&output.stdout),
        text(&output.stderr)
    );
    output
}

/// The error text of a failed command.
fn failure(output: Output) -> String {
    assert!(
        !output.status.success(),
        "unexpectedly succeeded:\n{}",
        text(&output.stdout)
    );
    text(&output.stderr)
}

fn init(out: &Path, sheet: &Path, flags: &[&str]) -> Output {
    computwin()
        .arg("init")
        .arg(out)
        .arg("--from-cutsheet")
        .arg(sheet)
        .args(flags)
        .output()
        .unwrap()
}

/// The flags every hall import takes: exact classes and the specification bindings.
fn hall_flags() -> Vec<String> {
    vec![
        "--devices".into(),
        sample(".devices.json").display().to_string(),
        "--bind".into(),
        sample(".bindings.json").display().to_string(),
    ]
}

const MESSY_FLAGS: [&str; 6] = [
    "--decommissioned",
    "exclude",
    "--planned",
    "exclude",
    "--ignore-column",
    "Owner,Notes,Install Date",
];

fn init_hall(out: &Path, sheet: &Path, extra: &[&str]) -> Output {
    let flags = hall_flags();
    let mut all: Vec<&str> = flags.iter().map(String::as_str).collect();
    all.extend_from_slice(extra);
    init(out, sheet, &all)
}

fn diff_plan(design: &Path, sheet: &Path, flags: &[&str]) -> Output {
    computwin()
        .arg("diff")
        .arg(design)
        .arg(sheet)
        .args([
            "--local-port-names",
            "--wiring-only",
            "--format",
            "json",
            "--devices",
        ])
        .arg(sample(".devices.json"))
        .args(flags)
        .output()
        .unwrap()
}

fn plan(output: Output) -> Value {
    serde_json::from_slice(&ok(output).stdout).expect("diff stdout is only JSON")
}

fn summary_counts(plan: &Value) -> [u64; 4] {
    let summary = &plan["summary"];
    ["matched", "missing", "unexpected", "conflicts"].map(|key| summary[key].as_u64().unwrap())
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn component<'a>(specifications: &'a Value, id: &str) -> &'a Value {
    specifications["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|component| component["id"] == id)
        .unwrap_or_else(|| panic!("no component {id}"))
}

fn validate(design: &Path) -> String {
    let output = ok(computwin().arg("validate").arg(design).output().unwrap());
    text(&output.stdout)
}

#[test]
fn sample_sheets_equal_the_generator_output() {
    let work = tempfile::tempdir().unwrap();
    let status = Command::new("python3")
        .arg("-B")
        .arg(samples().join("generate.py"))
        .arg("--computwin")
        .arg(env!("CARGO_BIN_EXE_computwin"))
        .arg("--out")
        .arg(work.path())
        .status()
        .unwrap();
    assert!(status.success());
    let mut generated: Vec<String> = fs::read_dir(work.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    generated.sort();
    assert_eq!(
        generated,
        [
            "leaf-spine-hall.bindings.json",
            "leaf-spine-hall.csv",
            "leaf-spine-hall.devices.json",
            "leaf-spine-hall.duplicate-port.csv",
            "leaf-spine-hall.messy.csv",
            "leaf-spine-hall.mistakes.csv",
        ]
    );
    for name in &generated {
        assert_eq!(
            fs::read(work.path().join(name)).unwrap(),
            fs::read(samples().join(name)).unwrap(),
            "{name} differs from `generate.py` output; rerun it and commit the sheets"
        );
    }
}

#[test]
fn clean_and_messy_hall_sheets_bootstrap_validate_and_diff_to_zero() {
    let dir = tempfile::tempdir().unwrap();
    for (name, sheet, extra) in [
        ("clean", sample(".csv"), Vec::new()),
        ("messy", sample(".messy.csv"), MESSY_FLAGS.to_vec()),
    ] {
        let out = dir.path().join(name);
        let output = ok(init_hall(&out, &sheet, &extra));
        let stdout = text(&output.stdout);
        for file in [
            "design.v",
            "design.json",
            "specifications.json",
            "constraints.tcl",
            "TODO.md",
        ] {
            assert!(out.join(file).is_file(), "{name}: no {file}");
        }
        assert!(stdout.contains("rows gathered: 32"), "{name}: {stdout}");
        assert!(
            stdout.contains("14 devices (6 bound to vendor specifications, 8 stand-in stubs, 0 with no class), 32 cables"),
            "{name}: {stdout}"
        );
        assert!(
            validate(&out.join("design.v")).contains("Result: PASS"),
            "{name}"
        );

        // The design against its own sheet, and against the clean sheet for the messy one.
        let own = plan(diff_plan(&out.join("design.v"), &sheet, &extra));
        assert_eq!(summary_counts(&own), [32, 0, 0, 0], "{name}: {own}");
        let truth = plan(diff_plan(&out.join("design.v"), &sample(".csv"), &[]));
        assert_eq!(
            summary_counts(&truth),
            [32, 0, 0, 0],
            "{name} against the clean sheet"
        );
    }
}

#[test]
fn messy_sheet_dispositions_account_for_every_row_and_column() {
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join("dispositions.json");
    let out = dir.path().join("messy");
    let record_text = record.display().to_string();
    let mut extra = MESSY_FLAGS.to_vec();
    extra.extend(["--dispositions-out", &record_text]);
    let stdout = text(&ok(init_hall(&out, &sample(".messy.csv"), &extra)).stdout);
    assert!(
        stdout.contains("planned rows excluded: 1 (rows 14)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("decommissioned rows excluded: 1 (rows 5)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("blank rows skipped: 2 (rows 10, 23)"),
        "{stdout}"
    );
    let report = json(&record);
    assert_eq!(report["planned_policy"], "exclude");
    assert_eq!(report["rows_gathered"], 32);
    let kinds: Vec<&str> = report["dispositions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds.iter().filter(|k| **k == "ignored_column").count(), 9);
    assert_eq!(kinds.iter().filter(|k| **k == "planned_row").count(), 1);
    assert_eq!(
        kinds.iter().filter(|k| **k == "decommissioned_row").count(),
        1
    );
    assert_eq!(kinds.iter().filter(|k| **k == "blank_row").count(), 2);
    // The excluded cables never became devices or links.
    let design = fs::read_to_string(out.join("design.v")).unwrap();
    assert!(!design.contains("OLD-017") && !design.contains("NEW-001"));
}

#[test]
fn swp_labels_resolve_to_the_terminals_the_faceplate_numbering_gives() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("hall");
    ok(init_hall(&out, &sample(".csv"), &[]));
    let design = fs::read_to_string(out.join("design.v")).unwrap();
    // The wire of each device, from its declaration comment.
    let wire = |device: &str| -> String {
        let line = design
            .lines()
            .find(|line| line.trim_end().ends_with(&format!("// {device}")))
            .unwrap_or_else(|| panic!("no wire for {device}"));
        line.split_whitespace()
            .nth(2)
            .unwrap()
            .trim_end_matches(';')
            .to_string()
    };
    let instance = |cable: &str| -> String {
        design
            .lines()
            .find(|line| line.contains(&format!("\\{cable} (")))
            .unwrap_or_else(|| panic!("no instance for {cable}"))
            .to_string()
    };
    // C-001: host-01 eth0 to leaf-1 swp1s0, which is lane 0 of cage 1: terminal 0 (SN5600 manual
    // 6.7.2.1, the numbering of hardware-reference.json).
    assert!(instance("C-001").contains(&format!(".b({}[0])", wire("leaf-1"))));
    // C-004: host-02 eth1 to leaf-3 swp2s1: cage 2, lane 1, terminal 3.
    assert!(instance("C-004").contains(&format!(".b({}[3])", wire("leaf-3"))));
    // C-032: leaf-4 swp34s1 to spine-2 swp4s1: cage 34 lane 1 is terminal 67, cage 4 lane 1 is 7.
    let last = instance("C-032");
    assert!(
        last.contains(&format!(".a({}[67])", wire("leaf-4"))),
        "{last}"
    );
    assert!(
        last.contains(&format!(".b({}[7])", wire("spine-2"))),
        "{last}"
    );
    // Hosts are stubs: their own port names stay terminal names and are listed to resolve.
    let specifications = json(&out.join("specifications.json"));
    let host = component(&specifications, "bootstrap.stub.host_01.v1");
    let terminals: Vec<&str> = host["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(terminals, ["eth0", "eth1"]);
    let todo = fs::read_to_string(out.join("TODO.md")).unwrap();
    assert!(todo.contains("`host-01` (ports: 2): eth0, eth1"), "{todo}");
}

#[test]
fn an_unknown_label_on_a_bound_device_is_rejected_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let sheet = dir.path().join("sheet.csv");
    let original = fs::read_to_string(sample(".csv")).unwrap();
    fs::write(&sheet, original.replacen("swp1s0", "swp999s0", 1)).unwrap();
    let out = dir.path().join("hall");
    let error = failure(init_hall(&out, &sheet, &[]));
    assert!(error.contains("leaf-1"), "{error}");
    assert!(error.contains("\"swp999s0\""), "{error}");
    assert!(
        error.contains("faceplate numbering has no label"),
        "{error}"
    );
    assert!(!out.exists(), "a rejected import writes nothing");
    // diff reports the same label against the design.
    let design = dir.path().join("design");
    ok(init_hall(&design, &sample(".csv"), &[]));
    let error = failure(diff_plan(&design.join("design.v"), &sheet, &[]));
    assert!(error.contains("swp999s0"), "{error}");
}

#[test]
fn a_binding_to_a_specification_without_numbering_rejects_vendor_labels() {
    let dir = tempfile::tempdir().unwrap();
    let bindings = dir.path().join("bindings.json");
    fs::write(
        &bindings,
        r#"{"format":"computwin.cutsheet-bindings/v1",
            "specifications":["bundled:specifications/configured/hardware-reference.json"],
            "devices":[{"names":["leaf-1"],"specification":"configured.hardware.arista-7060x6-64pe.leaf.v1"}]}"#,
    )
    .unwrap();
    let sheet = dir.path().join("sheet.csv");
    fs::write(
        &sheet,
        "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,medium\n\
         C-1,host-1,eth0,leaf-1,Ethernet1/49,Mpo12,Mpo12,12,3,fiber\n",
    )
    .unwrap();
    let error = failure(init(
        &dir.path().join("out"),
        &sheet,
        &["--bind", bindings.to_str().unwrap()],
    ));
    assert!(error.contains("no faceplate numbering"), "{error}");
    assert!(error.contains("Ethernet1/49"), "{error}");
}

#[test]
fn device_class_is_never_inferred_from_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let sheet = dir.path().join("sheet.csv");
    // A server named like a spine and a switch named like a server.
    fs::write(
        &sheet,
        "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,medium\n\
         C-1,spine-07,Ethernet1/1,server-12,eth0,Mpo12,Mpo12,12,3,fiber\n\
         C-2,spine-07,Ethernet1/2,leaf-99,Ethernet1/9,Mpo12,Mpo12,12,3,fiber\n",
    )
    .unwrap();
    // No class given: every device is unresolved, whatever its name says.
    let out = dir.path().join("none");
    ok(init(&out, &sheet, &[]));
    let specifications = json(&out.join("specifications.json"));
    for device in ["spine_07", "server_12", "leaf_99"] {
        let stub = component(&specifications, &format!("bootstrap.stub.{device}.v1"));
        assert_eq!(stub["kind"], "computer", "{device} is only a placeholder");
        assert!(
            stub.get("switch_tier").is_none(),
            "{device} got a tier from its name"
        );
        assert_eq!(
            stub["stand_ins"][0]["fact"], "",
            "{device} is a whole-component stand-in"
        );
    }
    let todo = fs::read_to_string(out.join("TODO.md")).unwrap();
    let unresolved = todo
        .split("## 2.")
        .nth(1)
        .unwrap()
        .split("## 3.")
        .next()
        .unwrap();
    for device in ["spine-07", "server-12", "leaf-99"] {
        assert!(
            unresolved.contains(&format!("- [ ] `{device}`")),
            "{unresolved}"
        );
    }
    let mut specifications = specifications;
    let server = specifications["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "bootstrap.stub.server_12.v1")
        .unwrap();
    server["omissions"] = serde_json::json!([
        {"part":"fixture fan tray","quantity":2,"reason":"excluded from the imported cutsheet"}
    ]);
    fs::write(out.join("specifications.json"), specifications.to_string()).unwrap();
    // The two NICs on spine-07 terminate different cables. A computer doesn't forward
    // between those NICs, so the two pairs are disconnected.
    let output = computwin()
        .arg("validate")
        .arg(out.join("design.v"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report = text(&output.stdout);
    assert!(
        report.contains("4 required pair(s) of NICs are unreachable"),
        "{report}"
    );
    for device in ["spine_07", "server_12", "leaf_99"] {
        assert!(
            report.contains(&format!("bootstrap.stub.{device}.v1")),
            "{report}"
        );
    }
    assert!(
        report.contains("2 × fixture fan tray per instance, 2 total"),
        "{report}"
    );
    let failed = computwin()
        .args(["validate", "--format", "json"])
        .arg(out.join("design.v"))
        .output()
        .unwrap();
    assert!(!failed.status.success());
    let report: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(
        report["omissions"],
        serde_json::json!({
            "server-12": [{"part":"fixture fan tray","quantity":2,
                "reason":"excluded from the imported cutsheet","specification_id":"bootstrap.stub.server_12.v1"}]
        })
    );
    let instances = report["stand_ins"].as_object().unwrap();
    assert_eq!(instances.len(), 5);
    for cable in ["C-1", "C-2"] {
        assert_eq!(instances[cable][0]["fact"], "/modes/0/protocol");
        assert_eq!(
            instances[cable][0]["specification_id"],
            "bootstrap.cable.fiber.mpo12.12.unresolved.v1"
        );
    }
    for device in ["spine-07", "server-12", "leaf-99"] {
        let entry = &instances[device][0];
        assert_eq!(entry["fact"], "", "{instances:?}");
        assert_eq!(
            entry["specification_id"],
            format!("bootstrap.stub.{}.v1", device.replace('-', "_"))
        );
    }

    // A class given by the author is honoured; the others stay unresolved.
    let devices = dir.path().join("devices.json");
    fs::write(
        &devices,
        r#"{"format":"computwin.cutsheet-devices/v1","devices":[
            {"name":"spine-07","type":"compute"},
            {"name":"leaf-99","type":"switch","tier":"leaf"}]}"#,
    )
    .unwrap();
    let out = dir.path().join("given");
    ok(init(
        &out,
        &sheet,
        &["--devices", devices.to_str().unwrap()],
    ));
    let specifications = json(&out.join("specifications.json"));
    assert_eq!(
        component(&specifications, "bootstrap.stub.spine_07.v1")["kind"],
        "computer"
    );
    let leaf = component(&specifications, "bootstrap.stub.leaf_99.v1");
    assert_eq!(leaf["kind"], "switch");
    assert_eq!(leaf["switch_tier"], "leaf");
    let todo = fs::read_to_string(out.join("TODO.md")).unwrap();
    assert!(
        todo.contains("`server-12`") && todo.contains("class unresolved"),
        "{todo}"
    );
    assert!(!todo.contains("- [ ] `spine-07`\n"), "{todo}");
}

#[test]
fn planted_mistakes_are_found_by_the_import_or_by_diff() {
    let dir = tempfile::tempdir().unwrap();
    // A duplicated port stops the import, naming both rows and the sheet's own label.
    let error = failure(init_hall(
        &dir.path().join("duplicate"),
        &sample(".duplicate-port.csv"),
        &[],
    ));
    assert!(
        error.contains("duplicate endpoint observation 'leaf-3:swp2s0' on rows 3 and 5"),
        "{error}"
    );

    // The other three mistakes import (the device list lacks spine-3), and diff against the
    // design bootstrapped from the clean sheet finds each.
    let truth = dir.path().join("truth");
    ok(init_hall(&truth, &sample(".csv"), &[]));
    let broken = dir.path().join("broken");
    let stdout = text(&ok(init_hall(&broken, &sample(".mistakes.csv"), &[])).stdout);
    assert!(
        stdout.contains("15 devices (6 bound to vendor specifications, 9 stand-in stubs, 1 with no class), 32 cables"),
        "{stdout}"
    );
    // The cable to the unlisted device: spine-3 is unresolved in the to-do.
    let todo = fs::read_to_string(broken.join("TODO.md")).unwrap();
    assert!(
        todo.contains("`spine-3` -> stub `bootstrap.stub.spine_3.v1` (class unresolved: the device is not in the --devices file;"),
        "{todo}"
    );
    let found = plan(diff_plan(
        &truth.join("design.v"),
        &sample(".mistakes.csv"),
        &[],
    ));
    // Wrong length: one conflict on host-03 eth0. Crossed trunk leg: two missing and two
    // unexpected. Cable to the unlisted device: one missing and one unexpected.
    assert_eq!(summary_counts(&found), [28, 3, 3, 1], "{found}");
    let diffs = found["diffs"].as_array().unwrap();
    let conflict = diffs.iter().find_map(|d| d.get("Conflict")).unwrap();
    assert_eq!(conflict["field"], "length_m");
    let text_plan = text(
        &computwin()
            .arg("diff")
            .arg(truth.join("design.v"))
            .arg(sample(".mistakes.csv"))
            .args(["--local-port-names", "--wiring-only", "--devices"])
            .arg(sample(".devices.json"))
            .output()
            .unwrap()
            .stdout,
    );
    assert!(text_plan.contains("host-03/eth0"), "{text_plan}");
    assert!(text_plan.contains("spine-3/swp4s1"), "{text_plan}");
}

#[test]
fn decommissioned_and_planned_rows_without_a_policy_fail_naming_the_option() {
    let dir = tempfile::tempdir().unwrap();
    let ignore = ["--ignore-column", "Owner,Notes,Install Date"];
    let error = failure(init_hall(
        &dir.path().join("none"),
        &sample(".messy.csv"),
        &ignore,
    ));
    assert!(error.contains("--decommissioned exclude"), "{error}");
    assert!(error.contains("row 5"), "{error}");
    let mut with_decommissioned = ignore.to_vec();
    with_decommissioned.extend(["--decommissioned", "exclude"]);
    let error = failure(init_hall(
        &dir.path().join("planned"),
        &sample(".messy.csv"),
        &with_decommissioned,
    ));
    assert!(error.contains("row 14"), "{error}");
    assert!(
        error.contains("--planned exclude or --planned include"),
        "{error}"
    );
    assert!(!dir.path().join("none").exists() && !dir.path().join("planned").exists());

    // diff and gather read the same policy.
    let design = dir.path().join("design");
    ok(init_hall(&design, &sample(".csv"), &[]));
    let mut flags = ignore.to_vec();
    flags.extend(["--decommissioned", "exclude"]);
    let error = failure(diff_plan(
        &design.join("design.v"),
        &sample(".messy.csv"),
        &flags,
    ));
    assert!(
        error.contains("--planned exclude or --planned include"),
        "{error}"
    );
}

#[test]
fn planned_rows_are_excluded_or_included_as_authored_by_gather_and_diff() {
    let dir = tempfile::tempdir().unwrap();
    let sheet = dir.path().join("sheet.csv");
    fs::write(
        &sheet,
        "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,medium,status\n\
         C-1,left,left/nic0,right,right/nic0,LcDuplex,LcDuplex,2,1,fiber,active\n\
         C-2,left,left/nic1,right,right/nic1,LcDuplex,LcDuplex,2,1,fiber,planned\n",
    )
    .unwrap();
    let devices = dir.path().join("devices.json");
    fs::write(
        &devices,
        r#"{"format":"computwin.cutsheet-devices/v1","devices":[
            {"name":"left","type":"compute","height_u":2},{"name":"right","type":"compute","height_u":2}]}"#,
    )
    .unwrap();
    let run_diff = |policy: Option<&str>| {
        let mut command = computwin();
        command
            .arg("diff")
            .arg(&sheet)
            .arg(&sheet)
            .arg("--devices")
            .arg(&devices);
        if let Some(policy) = policy {
            command.args(["--planned", policy]);
        }
        command.output().unwrap()
    };
    let error = failure(run_diff(None));
    assert!(
        error.contains("--planned exclude or --planned include"),
        "{error}"
    );
    let stdout = text(&ok(run_diff(Some("exclude"))).stderr);
    assert!(stdout.contains("rows gathered: 1"), "{stdout}");
    assert!(
        stdout.contains("planned rows excluded: 1 (rows 3)"),
        "{stdout}"
    );
    let stdout = text(&ok(run_diff(Some("include"))).stderr);
    assert!(stdout.contains("rows gathered: 2"), "{stdout}");
    assert!(
        stdout.contains("planned rows imported as cables: 1 (rows 3)"),
        "{stdout}"
    );
}

#[test]
fn unbound_ports_keep_the_sheet_name_as_a_terminal_and_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    let sheet = dir.path().join("sheet.csv");
    fs::write(
        &sheet,
        "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,medium\n\
         C-1,tor-1,Ethernet1/49,agg-1,Ethernet1/1,Mpo12,Mpo12,12,5,fiber\n\
         C-2,tor-2,Ethernet1/49,agg-1,Ethernet1/2,Mpo12,Mpo12,12,5.5,fiber\n",
    )
    .unwrap();
    let devices = dir.path().join("devices.json");
    fs::write(
        &devices,
        r#"{"format":"computwin.cutsheet-devices/v1","switch_tiers":["leaf","spine"],"devices":[
            {"name":"tor-1","type":"switch","tier":"leaf"},{"name":"tor-2","type":"switch","tier":"leaf"},
            {"name":"agg-1","type":"switch","tier":"spine"}]}"#,
    )
    .unwrap();
    let out = dir.path().join("out");
    ok(init(
        &out,
        &sheet,
        &["--devices", devices.to_str().unwrap()],
    ));
    let specifications = json(&out.join("specifications.json"));
    let tor1 = component(&specifications, "bootstrap.stub.tor_1.v1");
    assert_eq!(tor1["terminals"][0]["id"], "Ethernet1/49");
    // The same label on two devices is fine: ports are local to their device.
    let tor2 = component(&specifications, "bootstrap.stub.tor_2.v1");
    assert_eq!(tor2["terminals"][0]["id"], "Ethernet1/49");
    let todo = fs::read_to_string(out.join("TODO.md")).unwrap();
    assert!(todo.contains("`tor-1` (ports: 1): Ethernet1/49"), "{todo}");
    assert!(
        todo.contains("`agg-1` (ports: 2): Ethernet1/1, Ethernet1/2"),
        "{todo}"
    );
    // Every always-missing fact is listed.
    for gap in [
        "Power:",
        "Management:",
        "Planes and contracts:",
        "Containment:",
    ] {
        assert!(todo.contains(gap), "{gap}");
    }
    assert!(validate(&out.join("design.v")).contains("Result: PASS"));
    // The stubs are whole-component stand-ins in validate's own listing.
    assert!(validate(&out.join("design.v")).contains("whole component stands in"));
    let plan = plan_for(&out.join("design.v"), &sheet, &devices);
    assert_eq!(summary_counts(&plan), [2, 0, 0, 0], "{plan}");
}

/// diff of a design with a sheet whose devices are classified by `devices`.
fn plan_for(design: &Path, sheet: &Path, devices: &Path) -> Value {
    plan(
        computwin()
            .arg("diff")
            .arg(design)
            .arg(sheet)
            .args([
                "--local-port-names",
                "--wiring-only",
                "--format",
                "json",
                "--devices",
            ])
            .arg(devices)
            .output()
            .unwrap(),
    )
}

#[test]
fn init_never_overwrites_and_cutsheet_options_need_the_cutsheet() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("hall");
    ok(init_hall(&out, &sample(".csv"), &[]));
    let error = failure(init_hall(&out, &sample(".csv"), &[]));
    assert!(error.contains("already exists"), "{error}");
    let error = failure(
        computwin()
            .arg("init")
            .arg(dir.path().join("template"))
            .args(["--planned", "exclude"])
            .output()
            .unwrap(),
    );
    assert!(error.contains("--from-cutsheet"), "{error}");
    let error = failure(init(
        &dir.path().join("panels"),
        &sample(".csv"),
        &["--panels", "panels.json"],
    ));
    assert!(error.contains("--panels is not supported"), "{error}");
}

#[test]
fn bring_hardware_imports_mixed_lengths_and_rj45_without_inventing_lanes() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = computwin()
            .current_dir(tmp.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    fs::write(tmp.path().join("links.csv"), "cable_id,a_device,a_port,b_device,b_port,medium,connector_a,connector_b,strands,length_m,status\nA,node1,p,sw,p1,copper,RJ45,RJ45,8,,installed\nB,node2,p,sw,p2,copper,RJ45,RJ45,8,3,active\n").unwrap();
    fs::write(tmp.path().join("devices.json"), r#"{"format":"computwin.cutsheet-devices/v1","devices":[{"name":"node1","type":"compute"},{"name":"node2","type":"compute"},{"name":"sw","type":"switch","tier":"leaf"}]}"#).unwrap();
    let intro = run(&[
        "init",
        "lab",
        "--from-cutsheet",
        "links.csv",
        "--devices",
        "devices.json",
    ]);
    assert!(intro.contains("simulate") && intro.contains("unknown length"));
    let specs = fs::read_to_string(tmp.path().join("lab/specifications.json")).unwrap();
    assert!(!specs.contains("copper_lanes"));
    run(&[
        "build",
        "lab/design.v",
        "--require-checked",
        "-o",
        "lab.graph",
    ]);
    let trace = run(&["trace", "lab.graph", "--from", "node1/p", "--to", "node2/p"]);
    assert!(
        trace.contains("unknown") && trace.contains("3 m"),
        "{trace}"
    );
    let diff = run(&[
        "diff",
        "lab/design.v",
        "links.csv",
        "--local-port-names",
        "--wiring-only",
        "--devices",
        "devices.json",
    ]);
    assert!(diff.contains("Matched: 2"), "{diff}");
}

#[test]
fn bring_hardware_lists_missing_fields_together() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("links.csv"),
        "cable_id,a_device,a_port,b_device,b_port\nA,a,x,b,y\n",
    )
    .unwrap();
    let out = computwin()
        .current_dir(tmp.path())
        .args(["init", "lab", "--from-cutsheet", "links.csv"])
        .output()
        .unwrap();
    let diagnostic = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success()
            && ["connector_a", "connector_b", "strands", "medium"]
                .iter()
                .all(|s| diagnostic.contains(s)),
        "{diagnostic}"
    );
}

#[test]
fn sheet_import_rejects_invalid_measurements_and_conflicting_media() {
    let tmp = tempfile::tempdir().unwrap();
    let header = "cable_id,from_device,from_port,to_device,to_port,medium,connector_a,connector_b,strands,length_m";
    for (medium, length, reason) in [
        ("copper", "0", "positive and finite"),
        ("copper", "3m", "cannot parse length"),
        ("fiber", "1", "RJ45 requires copper"),
    ] {
        let row = format!("A,node,p,sw,p1,{medium},RJ45,RJ45,8,{length}");
        fs::write(tmp.path().join("links.csv"), format!("{header}\n{row}\n")).unwrap();
        let out = computwin()
            .current_dir(tmp.path())
            .args(["import", "sheet", "links.csv"])
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && diagnostic.contains(reason),
            "{diagnostic}"
        );
        assert!(!tmp.path().join("network/design.v").exists());
    }
}
