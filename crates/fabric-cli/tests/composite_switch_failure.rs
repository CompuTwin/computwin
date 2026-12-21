//! RT-ARCH-1003: a composite switch (a switch whose chips are network_asic children that export
//! their ports and are joined by an internal link) forwards through its chips: each chip is a
//! forwarding vertex joined to the other by the internal link, and the tray has no crossbar of
//! its own that would bypass the link. A failure of a part inside the tray gives the hardware's
//! answer, never zero lost pairs for a path the hardware needs, and the healthy tray is part of
//! its fabric, not an island of its own.
//!
//! Fixture `tests/fixtures/verilog/composite-switch`: hosts `a` and `b`, each led to one chip of
//! the tray `t` (`h0`, `h1`), the chips joined by `t/link`. In the hardware the link is the only
//! path between the two hosts, which are the one required pair.
use crate::common;
use std::process::Command;

fn computwin(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .env_remove("RUST_LOG")
        .output()
        .unwrap()
}

fn text(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The fixture's graph, built once per test.
fn graph(dir: &std::path::Path) -> String {
    let design =
        common::workspace_root().join("tests/fixtures/verilog/composite-switch/design.json");
    let graph = dir.join("composite.graph");
    let built = computwin(&[
        "build",
        design.to_str().unwrap(),
        "-o",
        graph.to_str().unwrap(),
    ]);
    assert!(built.status.success(), "{}", text(&built));
    graph.to_str().unwrap().to_owned()
}

fn lost_pairs(report: &str) -> u64 {
    let marker = "Lost required in-domain pairs (routing: any): ";
    let at = report
        .find(marker)
        .unwrap_or_else(|| panic!("no pair count in:\n{report}"))
        + marker.len();
    report[at..].lines().next().unwrap().trim().parse().unwrap()
}

fn components(report: &str, which: &str) -> u64 {
    let marker = format!("Global graph components {which}: ");
    let at = report
        .find(&marker)
        .unwrap_or_else(|| panic!("no {which} component count in:\n{report}"))
        + marker.len();
    report[at..].lines().next().unwrap().trim().parse().unwrap()
}

/// Every answer here is the hardware's, so each failure runs and loses the one required pair.
fn simulate_loses_the_pair(args: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let graph = graph(dir.path());
    let mut all = vec!["simulate", graph.as_str()];
    all.extend_from_slice(args);
    let run = computwin(&all);
    let report = text(&run);
    assert!(run.status.success(), "{report}");
    assert!(!report.contains("RT-ARCH-1003"), "{report}");
    assert_eq!(lost_pairs(&report), 1, "{report}");
}

#[test]
fn the_healthy_tray_is_part_of_its_fabric_not_an_island() {
    let dir = tempfile::tempdir().unwrap();
    let graph = graph(dir.path());
    let run = computwin(&["simulate", &graph, "--fail-cable", "lead_a", "-v"]);
    let report = text(&run);
    assert!(run.status.success(), "{report}");
    // Two hosts, two leads, the tray: one component, not the fabric plus the chips' island.
    assert_eq!(components(&report, "before"), 1, "{report}");
}

#[test]
fn failing_the_link_between_the_chips_loses_the_pair_it_alone_carries() {
    simulate_loses_the_pair(&["--fail-cable", "t/link"]);
}

#[test]
fn failing_the_link_splits_the_tray_in_two() {
    let dir = tempfile::tempdir().unwrap();
    let graph = graph(dir.path());
    let run = computwin(&["simulate", &graph, "--fail-cable", "t/link", "-v"]);
    let report = text(&run);
    assert!(run.status.success(), "{report}");
    assert_eq!(components(&report, "before"), 1, "{report}");
    assert_eq!(components(&report, "after"), 2, "{report}");
}

#[test]
fn failing_a_chip_by_scope_loses_the_pair() {
    simulate_loses_the_pair(&["--fail-scope", "t/h0"]);
}

#[test]
fn failing_the_other_chip_by_scope_loses_the_pair() {
    simulate_loses_the_pair(&["--fail-scope", "t/h1"]);
}

#[test]
fn failing_the_unexported_chip_port_loses_the_pair() {
    simulate_loses_the_pair(&["--fail-vertex", "t/h0/link"]);
}

#[test]
fn failing_the_link_by_vertex_loses_the_pair() {
    simulate_loses_the_pair(&["--fail-vertex", "t/link"]);
}

#[test]
fn tracing_with_the_link_failed_finds_no_path() {
    let dir = tempfile::tempdir().unwrap();
    let graph = graph(dir.path());
    let run = computwin(&[
        "trace",
        &graph,
        "--from",
        "a/nic",
        "--to",
        "b/nic",
        "--fail-cable",
        "t/link",
    ]);
    let report = text(&run);
    assert!(!run.status.success(), "{report}");
    assert!(!report.contains("Logical hops"), "{report}");
}

#[test]
fn tracing_the_healthy_tray_passes_both_chips_and_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let graph = graph(dir.path());
    let run = computwin(&[
        "trace",
        &graph,
        "--from",
        "a/nic",
        "--to",
        "b/nic",
        "--verbose",
    ]);
    let report = text(&run);
    assert!(run.status.success(), "{report}");
    for hop in ["t/h0", "t/link", "t/h1"] {
        assert!(report.contains(hop), "no {hop} in:\n{report}");
    }
}

#[test]
fn failing_the_cable_on_an_exported_port_is_still_assessed() {
    simulate_loses_the_pair(&["--fail-cable", "lead_a"]);
}

#[test]
fn a_failure_of_both_assesses_both() {
    simulate_loses_the_pair(&["--fail-cable", "lead_a", "--fail-cable", "t/link"]);
}

/// A switch with one chip (the library's `rt_leaf32`, `rt_spine32`) is one crossbar: its chip adds
/// no forwarding vertex, so the graph has the crossbars and no chip hub.
#[test]
fn a_switch_with_one_chip_stays_one_crossbar() {
    let dir = tempfile::tempdir().unwrap();
    let design = common::workspace_root().join("examples/designs/minimal-leaf-spine/design.json");
    let graph = dir.path().join("leaf-spine.graph");
    let built = computwin(&[
        "build",
        design.to_str().unwrap(),
        "-o",
        graph.to_str().unwrap(),
    ]);
    assert!(built.status.success(), "{}", text(&built));
    let info = text(&computwin(&["info", graph.to_str().unwrap()]));
    assert!(info.contains("CrossbarPort"), "{info}");
    assert!(!info.contains("  net:"), "{info}");
}

/// RT-ARCH-995 (box 3 of 1003): the chips of a composite switch carry the tier of their tray, read
/// at read time, so valley-free routing crosses the tray as it crossed its crossbar: a move between
/// the chips of one switch is a move inside it.
#[test]
fn valley_free_routing_crosses_the_chips_of_a_tiered_tray() {
    let dir = tempfile::tempdir().unwrap();
    let graph = graph(dir.path());
    let run = computwin(&[
        "trace",
        &graph,
        "--from",
        "a/nic",
        "--to",
        "b/nic",
        "--routing",
        "valley-free",
    ]);
    let report = text(&run);
    assert!(run.status.success(), "{report}");
    assert!(!report.contains("no persisted tier"), "{report}");
}

#[test]
fn valley_free_routing_with_the_link_failed_finds_no_path() {
    let dir = tempfile::tempdir().unwrap();
    let graph = graph(dir.path());
    let run = computwin(&[
        "trace",
        &graph,
        "--from",
        "a/nic",
        "--to",
        "b/nic",
        "--routing",
        "valley-free",
        "--fail-cable",
        "t/link",
    ]);
    let report = text(&run);
    assert!(!run.status.success(), "{report}");
    assert!(!report.contains("no persisted tier"), "{report}");
}

/// Seal the composite design without writing its flat graph beside the model.
fn term_graph(dir: &std::path::Path) -> String {
    let source = common::workspace_root().join("tests/fixtures/verilog/composite-switch");
    for name in ["design.v", "devices.json"] {
        std::fs::copy(source.join(name), dir.join(name)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();
    std::fs::write(
        dir.join("constraints.tcl"),
        "current_block design {\ncreate_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS \
         [list {*}[get_pins a/nic] {*}[get_pins b/nic]] [get_domains fabric]\n}\n",
    )
    .unwrap();
    let graph = dir.join("term.graph");
    fabric_engine::model_store::physical::build_archive(
        &dir.join("design.json"),
        &graph,
        Default::default(),
        false,
    )
    .unwrap();
    graph.to_str().unwrap().to_owned()
}

#[test]
fn sealed_composite_trace_uses_and_can_lose_the_internal_conductor() {
    let dir = tempfile::tempdir().unwrap();
    let graph = term_graph(dir.path());
    let mut args = vec!["trace", &graph, "--from", "a/nic", "--to", "b/nic"];
    let healthy = computwin(&args);
    assert!(healthy.status.success(), "{}", text(&healthy));
    let report = text(&healthy);
    assert!(report.contains("Cable length: 400 mm"), "{report}");
    assert_eq!(
        report
            .matches("medium=copper strand=0 length=200 mm status=Active")
            .count(),
        2,
        "{report}"
    );
    assert!(
        text(&healthy).contains("conductor=t/link"),
        "{}",
        text(&healthy)
    );
    args.extend(["--fail-cable", "t/link"]);
    let cut = computwin(&args);
    assert!(!cut.status.success(), "{}", text(&cut));
    assert!(text(&cut).contains("uses a failed cable"), "{}", text(&cut));
}

#[test]
fn sealed_composite_simulates_cable_and_chip_loss() {
    let dir = tempfile::tempdir().unwrap();
    let graph = term_graph(dir.path());
    let (oracle, oracle_dir) = common::graph_of_saved_model(std::path::Path::new(&graph));
    assert_eq!(
        oracle
            .fail_connection_by_name("t/link")
            .unwrap()
            .vertices
            .len(),
        3
    );
    for file in ["design.json", "design.v", "devices.json", "constraints.tcl"] {
        std::fs::remove_file(dir.path().join(file)).unwrap();
    }
    let simulate = |path: &str, option: &str, target: &str| {
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["simulate", path, option, target, "-v"])
            .env("COMPUTWIN_YOSYS", "/unavailable/authoring-runtime")
            .env_remove("RUST_LOG")
            .output()
            .unwrap()
    };
    for (option, target, removed) in [("--fail-cable", "t/link", 3), ("--fail-scope", "t/h0", 2)] {
        let result = simulate(&graph, option, target);
        let report = text(&result);
        assert!(result.status.success(), "{report}");
        assert_eq!(lost_pairs(&report), 1, "{report}");
        assert!(
            report.contains(&format!("Failed physical vertices: {removed}")),
            "{report}"
        );
        assert_eq!(components(&report, "before"), 1, "{report}");
        assert_eq!(components(&report, "after"), 2, "{report}");
        if option == "--fail-cable" {
            let flat = simulate(oracle_dir.path().to_str().unwrap(), option, target);
            assert!(flat.status.success(), "{}", text(&flat));
            let words = |output: &std::process::Output| {
                let stdout = String::from_utf8_lossy(&output.stdout);
                stdout
                    .lines()
                    .filter(|line| !line.starts_with("  Time:"))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            assert_eq!(words(&result), words(&flat));
        }
    }
}

#[test]
fn sealed_composite_info_equals_flat_physical_counts_and_degrees() {
    let term_dir = tempfile::tempdir().unwrap();
    let term = term_graph(term_dir.path());
    let (_graph, oracle) = common::graph_of_saved_model(std::path::Path::new(&term));
    let flat = computwin(&["info", oracle.path().to_str().unwrap()]);
    let term = computwin(&["info", &term]);
    assert!(flat.status.success(), "{}", text(&flat));
    assert!(term.status.success(), "{}", text(&term));
    let blocks = |output: &std::process::Output| {
        let stdout = String::from_utf8_lossy(&output.stdout);
        stdout.split("\nNext:").next().unwrap().trim().to_owned()
    };
    assert_eq!(blocks(&term), blocks(&flat));
}
