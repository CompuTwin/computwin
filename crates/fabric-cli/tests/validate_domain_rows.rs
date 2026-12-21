//! RT-ARCH-808 findings 3, 8 and 15: the `validate` rows about reachability domains, through the
//! CLI. The site-to-die reference has a data domain, a power domain and a recovery domain
//! (USB and JTAG terminals); its rows name each for what its members are. A design with no
//! authored domain and one uncabled server gets inferred domains, which the rows must not call
//! declared and must not count the uncabled NIC in. Expected words and counts are computed from
//! the designs' parameters below.
use serde_json::Value;
use std::{fs, path::Path, path::PathBuf, process::Command};

// The reference's parameters (examples/designs/site-to-die/design.v and constraints.tcl).
const RACKS: u64 = 2;
const NODES_PER_RACK: u64 = 2;
const MGMT_USB_PORTS: u64 = 4;
/// Each node's USB port, and the four JTAG pins of its die.
const RECOVERY_TERMINALS_PER_NODE: u64 = 1 + 4;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn validate(design: &Path) -> (i32, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["validate".as_ref(), design.as_os_str()])
        .args(["--format", "json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("{e}: {stdout}"));
    (output.status.code().expect("exited by signal"), report)
}

fn row<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["check_name"] == name)
        .unwrap_or_else(|| panic!("no check {name} in {report}"))
}

fn message<'a>(report: &'a Value, name: &str) -> &'a str {
    row(report, name)["message"].as_str().unwrap()
}

fn pairs(members: u64) -> u64 {
    members * (members - 1) / 2
}

/// Finding 8, power and recovery: the rows name the three domains' members by the protocol of
/// their terminals, and a UPS-to-PDU power cord that is a single point of failure reads as a
/// power cord that cuts off power terminals, not as a fabric bridge.
#[test]
fn the_reference_rows_name_power_recovery_and_data_for_what_they_are() {
    let design = root().join("examples/designs/site-to-die/design.json");
    let (code, report) = validate(&design);
    assert_eq!(code, 0, "{report}");

    let nodes = RACKS * NODES_PER_RACK;
    let data = nodes;
    let power = 1 + nodes; // the feed and every die's supply pin
    let recovery = MGMT_USB_PORTS + nodes * RECOVERY_TERMINALS_PER_NODE;

    assert_eq!(
        message(&report, "graph.full_mesh_reachability"),
        format!(
            "all members reach each other within 3 declared domain(s): data: {data} NICs, \
             power: {power} power terminals, recovery: {recovery} JTAG/USB endpoints"
        )
    );
    assert_eq!(
        message(&report, "graph.fabric_only_reachability"),
        format!(
            "all NIC pairs are reachable through usable fabric paths within 1 declared \
             domain(s): data: {data} NICs; 2 domain(s) with no NIC (power, recovery) are \
             assessed by graph.full_mesh_reachability"
        )
    );
    assert_eq!(
        message(&report, "graph.no_partitions"),
        "3 connected components align with 3 declared reachability domains: data, power, recovery"
    );

    // One cord from the UPS to each rack's PDU feeds that rack's nodes: losing it cuts those
    // dies off from the feed and from the other rack's. The fiber between the racks' switches
    // splits the data domain's NICs into the two racks.
    let feed_cut = pairs(power) - pairs(NODES_PER_RACK) - pairs(power - NODES_PER_RACK);
    let rack_cut = NODES_PER_RACK * NODES_PER_RACK;
    let bridges = row(&report, "graph.no_bridges");
    assert_eq!(bridges["severity"], "warning", "{bridges}");
    let text = bridges["message"].as_str().unwrap();
    for cord in ["feeds[0]", "feeds[1]"] {
        let cut = format!(
            "power cord SITE/hall/{cord}/ups_to_pdu cuts {feed_cut} pair(s) of power terminals"
        );
        assert!(text.contains(&cut), "{text}");
    }
    let cut = format!("fabric cable SITE/hall/row/rack_to_rack cuts {rack_cut} pair(s) of NICs");
    assert!(text.contains(&cut), "{text}");
    assert!(
        text.starts_with("3 single point(s) of failure cut required pairs: "),
        "{text}"
    );
    for retired in [
        "splits the switch fabric",
        "fabric cable bridge",
        "endpoint attachment",
    ] {
        assert!(!text.contains(retired), "{text}");
    }
    // Finding 15: the terminals' own attachments (the USB cables among them) are in the
    // details and not in the row.
    let attachments = bridges["details"]["endpoint_attachment_cable_bridges"]
        .as_u64()
        .unwrap();
    assert!(attachments > 0, "{bridges}");
    assert!(!text.contains(&attachments.to_string()), "{text}");
    assert!(bridges["details"]["sample_attachment_bridges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|bridge| bridge.as_str().unwrap().contains("usb")));
}

/// Finding 3: with no domain authored and one server uncabled, the rows say "inferred", not
/// "declared" or "explicit", and count the cabled servers only; the run still fails on
/// `E2:NicCoverage` as before.
#[test]
fn inferred_domains_are_not_declared_and_an_uncabled_nic_is_not_counted() {
    let dir = tempfile::tempdir().unwrap();
    let design = uncabled_design(dir.path());
    let servers = 8u64;

    let (code, report) = validate(&design);
    assert_eq!(code, 1, "the uncabled NIC still fails the run: {report}");
    assert_eq!(row(&report, "E2:NicCoverage")["passed"], false);

    let uncabled = "hosts[7]/server/nic0";
    assert_eq!(
        message(&report, "graph.full_mesh_reachability"),
        format!(
            "all members reach each other within 1 inferred domain(s): {} NICs; \
             1 NIC not cabled, not assessed ({uncabled})",
            servers - 1
        )
    );
    assert_eq!(
        message(&report, "graph.fabric_only_reachability"),
        format!(
            "all NIC pairs are reachable through usable fabric paths within 1 inferred \
             domain(s): {} NICs; 1 NIC not cabled, not assessed ({uncabled})",
            servers - 1
        )
    );
    assert_eq!(
        message(&report, "graph.no_partitions"),
        "2 connected components align with 2 inferred reachability domains; \
         1 domain(s) hold one member with no peer to reach"
    );
    for name in [
        "graph.full_mesh_reachability",
        "graph.fabric_only_reachability",
        "graph.no_partitions",
    ] {
        let text = message(&report, name);
        for word in ["declared", "explicit"] {
            assert!(!text.contains(word), "{name}: {text}");
        }
        assert_eq!(row(&report, name)["passed"], true, "{name}");
    }
    // Finding 15, with attachments alone: the row has no count, the details keep it.
    let bridges = row(&report, "graph.no_bridges");
    assert_eq!(bridges["severity"], "info");
    assert_eq!(
        bridges["message"],
        "no cable bridge between forwarding parts; single-homed endpoint attachments are in the JSON details (`--format json`)"
    );
    assert_eq!(
        bridges["details"]["endpoint_attachment_cable_bridges"],
        servers - 1
    );
}

fn validate_text(design: &Path, extra: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(extra)
        .args(["validate".as_ref(), design.as_os_str()])
        // These tests pin the default log filter; the gate exports RUST_LOG.
        .env_remove("RUST_LOG")
        .output()
        .unwrap()
}

/// Findings 4 and 18: the closing `Error:` line of a failed `validate` names the failing rules
/// and how many rows of each failed, not every row; the WARN and INFO rows are not in it; and
/// the authority line does not say `policy_satisfied=true` on a failed run.
#[test]
fn the_closing_error_names_failing_rules_and_counts_only() {
    let dir = tempfile::tempdir().unwrap();
    let output = validate_text(&uncabled_design(dir.path()), &[]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let error = stderr
        .lines()
        .find(|line| line.starts_with("Error: "))
        .unwrap_or_else(|| panic!("no Error line: {stderr}"));
    assert_eq!(
        error,
        "Error: Verilog system model failed native validation: E2:NicCoverage (1 failed); \
         the rows above give the detail"
    );
    // The information rows of this design (it has no warnings, RT-ARCH-808 findings 35 and 36)
    // are rows above, not part of the error.
    assert!(stdout.contains("INFO"), "{stdout}");
    assert!(
        !error.contains("WARN") && !error.contains("INFO"),
        "{error}"
    );
    assert!(!error.contains("graph.uniform_degree"), "{error}");
    let authority = stdout
        .lines()
        .find(|line| line.starts_with("Authority:"))
        .unwrap();
    assert!(!authority.contains("policy_satisfied=true"), "{authority}");
}

/// Finding 14: the result line is the last line of `validate` text output, and the
/// `INFO computwin::cmd: Validating ...` log line is printed only with `-v`.
#[test]
fn the_result_line_is_last_and_the_log_line_needs_verbose() {
    let dir = tempfile::tempdir().unwrap();
    let failing = uncabled_design(dir.path());
    let passing = root().join("examples/designs/minimal-leaf-spine/design.v");
    for (design, result) in [(failing, "Result: FAIL"), (passing, "Result: PASS")] {
        let output = validate_text(&design, &[]);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last = stdout.lines().rev().find(|line| !line.trim().is_empty());
        assert!(
            last.is_some_and(|line| line.starts_with(result)),
            "the result line is not last:\n{stdout}"
        );
        assert!(!stderr.contains("INFO"), "{stderr}");
        assert!(!stderr.contains("Validating"), "{stderr}");
        let verbose = validate_text(&design, &["-v"]);
        let stderr = String::from_utf8_lossy(&verbose.stderr);
        assert!(stderr.contains("Validating topology"), "{stderr}");
    }
}

/// `minimal-leaf-spine` copied into `dir` with its libraries and the last of its eight servers
/// left uncabled, so it fails `E2:NicCoverage`. Returns the manifest.
pub fn uncabled_design(dir: &Path) -> PathBuf {
    // Manifest paths are relative, so the design carries its own libraries.
    let example = root().join("examples/designs/minimal-leaf-spine");
    for name in ["design.v", "constraints.tcl"] {
        fs::copy(example.join(name), dir.join(name)).unwrap();
    }
    copy_tree(&root().join("libraries"), &dir.join("libraries"));
    fs::create_dir(dir.join("specifications")).unwrap();
    fs::copy(
        root().join("specifications/illustrative.json"),
        dir.join("specifications/illustrative.json"),
    )
    .unwrap();
    fs::write(
        dir.join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],
           "library_dirs":["libraries/devices","libraries/topologies"],
           "specifications":["specifications/illustrative.json"],
           "constraints":["constraints.tcl"],"parameters":{},"parameter_domains":{},"objectives":[]}"#,
    )
    .unwrap();
    let source = fs::read_to_string(dir.join("design.v")).unwrap();
    let cabled = source.replace(
        "        if (i<4) begin : first_leaf",
        "        if (i==7) begin : uncabled\n        end else if (i<4) begin : first_leaf",
    );
    assert_ne!(cabled, source);
    fs::write(dir.join("design.v"), cabled).unwrap();
    dir.join("design.json")
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn nvlink_partitions_count_authored_incidence_without_adding_cables() {
    use fabric_engine::model_store::{self, Seal, MODEL_FILE, SEAL_FILE};

    let root = root();
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    for path in [
        "examples/designs/nvl72-gb200/design.json",
        "examples/designs/nvl72-gb200/design.v",
        "libraries/devices/nvidia_nvl72.v",
        "libraries/topologies/nvidia_nvl72_logical.v",
        "specifications/nvidia/nvl72.json",
        "specifications/illustrative/nvl72-logical.json",
    ] {
        let staged = source.join(path);
        fs::create_dir_all(staged.parent().unwrap()).unwrap();
        fs::copy(root.join(path), staged).unwrap();
    }
    let design = source.join("examples/designs/nvl72-gb200/design.json");
    let (code, report) = validate(&design);
    assert_eq!(code, 0, "{report}");
    let partitions = row(&report, "graph.no_partitions");
    let details = &partitions["details"];
    // Each of the 18 ASICs has 72 switched ports, a crossbar, and
    // 72 GPU ports attached by the authored logical incidence.
    assert_eq!(details["num_components"], 18);
    assert_eq!(details["component_sizes"], serde_json::json!(vec![145; 18]));
    assert_eq!(details["components_without_endpoints_or_switches"], 0);
    assert_eq!(details["scope_alignment"], "mismatch");
    assert_eq!(partitions["severity"], "warning");

    let graph = temp.path().join("nvl72.graph");
    let built = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .arg("--require-checked")
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    fs::rename(source, temp.path().join("retired-source")).unwrap();
    let (code, replay) = validate(&graph);
    assert_eq!(code, 0, "{replay}");
    assert_eq!(row(&replay, "graph.no_partitions"), partitions);
    let bridges = row(&replay, "graph.no_bridges");
    assert_eq!(bridges["passed"], true, "{bridges}");
    assert_eq!(bridges["details"]["fabric_cable_bridges"], 0, "{bridges}");
    assert_eq!(
        bridges["details"]["endpoint_attachment_cable_bridges"], 0,
        "{bridges}"
    );
    assert_eq!(replay["authority"]["evidence_level"], "checked");
    assert_eq!(replay["checks"], report["checks"]);

    let seal = Seal::from_json(&fs::read(graph.join(SEAL_FILE)).unwrap()).unwrap();
    let altered = temp.path().join("altered.graph");
    copy_tree(&graph.join("trust"), &altered.join("trust"));
    let sqlite = altered.join(MODEL_FILE);
    fs::copy(graph.join(MODEL_FILE), &sqlite).unwrap();
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE validation SET result=json_set(result,
         '$.details.component_sizes[0]',146,'$.details.component_sizes[17]',144)
         WHERE json_extract(result,'$.check_name')='graph.no_partitions'",
            [],
        )
        .unwrap(),
        1
    );
    drop(db);
    let updated = model_store::physical::seal(&sqlite).unwrap();
    assert_ne!(updated.model_id, seal.model_id);
    assert_ne!(updated.sha256, seal.sha256);
    fs::write(altered.join(SEAL_FILE), updated.to_json().unwrap()).unwrap();
    let filtered = || {
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("validate")
            .arg(&altered)
            .args(["--format", "json", "--checks", "graph.uniform_degree"])
            .output()
            .unwrap()
    };
    let checked = filtered();
    assert_eq!(checked.status.code(), Some(1));
    let stale = String::from_utf8_lossy(&checked.stderr);
    assert!(
        stale.contains(&seal.model_id) && stale.contains(&updated.model_id),
        "{stale}"
    );
    fs::remove_file(altered.join("trust/authority.json")).unwrap();
    let rejected = filtered();
    assert_eq!(rejected.status.code(), Some(1));
    assert!(rejected.stdout.is_empty());
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        error.contains("graph.no_partitions differs from the independently recomputed finding"),
        "{error}"
    );

    let trace = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("trace")
        .arg(&graph)
        .args([
            "--from",
            "rack0/computes[0]/gb200/tray/nvlink0",
            "--to",
            "rack0/switches[0]/gb200/tray/nvlink0",
            "--verbose",
        ])
        .output()
        .unwrap();
    assert!(
        trace.status.success(),
        "{}",
        String::from_utf8_lossy(&trace.stderr)
    );
    let trace = String::from_utf8(trace.stdout).unwrap();
    assert!(
        trace.contains("1 (0 cable segments, 1 internal hops)"),
        "{trace}"
    );
    assert!(
        trace.contains("link=rack0/gpus[0]/asics[0]/incidence"),
        "{trace}"
    );
}
