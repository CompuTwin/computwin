//! The configured shuffle example is one connected fabric whose only
//! side-to-side paths are the three fixed panel routes.
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copied_project() -> tempfile::TempDir {
    let copy = tempfile::tempdir().unwrap();
    for name in [
        "examples/designs/designer-shuffle/design.v",
        "examples/designs/designer-shuffle/design.json",
        "examples/designs/designer-shuffle/generation.lock.json",
        "examples/designs/designer-shuffle/mapping.json",
        "examples/designs/designer-shuffle/mapping.py",
        "scripts/generate_shuffle_parts.py",
        "libraries/devices/designer_shuffle_parts.v",
        "libraries/devices/designer_shuffle_support.v",
        "specifications/configured/designer-shuffle-parts.json",
        "specifications/configured/designer-shuffle-support.json",
    ] {
        let target = copy.path().join(name);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(root().join(name), target).unwrap();
    }
    copy
}

fn design(project: &Path) -> PathBuf {
    project.join("examples/designs/designer-shuffle/design.v")
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn json_report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "invalid JSON report ({error})\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn check<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["check_name"] == name)
        .unwrap_or_else(|| panic!("missing {name}: {report:#}"))
}

#[test]
fn connected_shuffle_validates_builds_and_reopens_without_sources() {
    let project = copied_project();
    let validation = cli()
        .arg("validate")
        .arg(design(project.path()))
        .args(["--format", "json"])
        .output()
        .unwrap();
    success(&validation);
    let report = json_report(&validation);
    assert_eq!(report["passed"], true, "{report:#}");
    assert_eq!(
        check(&report, "graph.full_mesh_reachability")["passed"],
        true
    );
    assert_eq!(
        check(&report, "graph.fabric_only_reachability")["passed"],
        true
    );
    assert_eq!(check(&report, "graph.no_partitions")["passed"], true);
    // RT-ARCH-772: each leaf reaches the spine through one uplink cable, so
    // losing either cable splits the switch fabric.
    let bridges = check(&report, "graph.no_bridges");
    assert_eq!(bridges["passed"], false);
    assert_eq!(bridges["severity"], "warning");
    assert_eq!(
        bridges["details"]["sample_fabric_bridges"],
        serde_json::json!(["rack/left_leaf_uplink", "rack/right_leaf_uplink"])
    );
    assert_eq!(
        check(&report, "verify.CableLengthFeasibility")["severity"],
        "warning"
    );

    let graph = project.path().join("designer-shuffle.graph");
    let build = cli()
        .arg("build")
        .arg(design(project.path()))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    success(&build);
    let (fabric, built) = crate::common::inspect_sealed_fixture(&graph);
    assert_eq!(fabric["computes"].as_array().unwrap().len(), 8);
    assert_eq!(fabric["switches"].as_array().unwrap().len(), 10);
    assert_eq!(fabric["connections"].as_array().unwrap().len(), 19);

    fs::remove_dir_all(project.path().join("examples")).unwrap();
    fs::remove_dir_all(project.path().join("libraries")).unwrap();
    fs::remove_dir_all(project.path().join("specifications")).unwrap();
    let inspect = cli()
        .env("COMPUTWIN_YOSYS", "/disabled/source-free-inspect")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap();
    success(&inspect);
    let reopened = json_report(&inspect);
    assert_eq!(reopened, built);
}

#[test]
fn second_complete_shuffle_rack_fails_only_global_connectivity() {
    let project = copied_project();
    let path = design(project.path());
    let source = fs::read_to_string(&path).unwrap();
    let disconnected = source.replacen(
        "module design;\n  shuffle_rack rack();\nendmodule",
        "module design;\n  shuffle_rack rack();\n  shuffle_rack island();\nendmodule",
        1,
    );
    assert_ne!(source, disconnected, "top-module mutation did not apply");
    fs::write(&path, disconnected).unwrap();

    let validation = cli()
        .arg("validate")
        .arg(&path)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(!validation.status.success());
    let report = json_report(&validation);
    assert_eq!(report["passed"], false, "{report:#}");
    let errors: BTreeSet<_> = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["passed"] == false && entry["severity"] == "error")
        .map(|entry| entry["check_name"].as_str().unwrap())
        .collect();
    assert_eq!(
        errors,
        BTreeSet::from([
            "graph.fabric_only_reachability",
            "graph.full_mesh_reachability",
        ]),
        "{report:#}"
    );
    let partition = check(&report, "graph.no_partitions");
    assert_eq!(partition["passed"], false, "{partition:#}");
    assert_eq!(partition["severity"], "warning", "{partition:#}");
    assert!(partition["message"]
        .as_str()
        .unwrap()
        .contains("2 connected components"));
}

/// RT-ARCH-757: a costed BOM with unpriced lines reports a priced subtotal and
/// an explicit unpriced marker, never a grand total.
#[test]
fn costed_bom_reports_priced_subtotal_when_rows_are_unpriced() {
    let project = copied_project();
    let workspace = project.path().join("ws");
    let designed = cli()
        .arg("design")
        .arg(design(project.path()))
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap();
    success(&designed);
    let prices = project.path().join("prices.csv");
    fs::write(
        &prices,
        "key,part_number,unit_price,currency\nCYCLE3-PANEL,CONFIGURED-CYCLE3-PANEL,100.00,USD\n",
    )
    .unwrap();
    let out = project.path().join("costed");
    let costed = cli()
        .arg("costed-bom")
        .arg("-w")
        .arg(&workspace)
        .arg("--price-list")
        .arg(&prices)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    success(&costed);
    let stdout = String::from_utf8_lossy(&costed.stdout);
    let stderr = String::from_utf8_lossy(&costed.stderr);
    assert!(stdout.contains("Priced subtotal: 200.00 USD"), "{stdout}");
    assert!(!stdout.contains("Grand total"), "{stdout}");
    assert!(stderr.contains("WARNING"), "{stderr}");
    assert!(stderr.contains("unpriced"), "{stderr}");

    let text = fs::read_to_string(out.join("costed_bom.csv")).unwrap();
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let status = header
        .iter()
        .position(|column| *column == "price_status")
        .unwrap_or_else(|| panic!("no price_status column: {text}"));
    let line_total = header.iter().position(|c| *c == "line_total").unwrap();
    let currency = header.iter().position(|c| *c == "currency").unwrap();
    let rows: Vec<Vec<&str>> = lines.map(|line| line.split(',').collect()).collect();
    let with_status = |wanted: &str| {
        rows.iter()
            .filter(|row| row[status] == wanted)
            .collect::<Vec<_>>()
    };
    assert!(with_status("grand_total").is_empty(), "{text}");
    let subtotal = with_status("priced_subtotal");
    assert_eq!(subtotal.len(), 1, "{text}");
    assert_eq!(subtotal[0][line_total], "200.00");
    assert_eq!(subtotal[0][currency], "USD");
    assert_eq!(with_status("unpriced_lines").len(), 1, "{text}");
}
