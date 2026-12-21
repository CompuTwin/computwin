//! RT-ARCH-814 step 4b.3c-units: `simulate --fail-scope PATH` fails a hierarchy scope as a unit
//! (the devices' vertices, the cables below the path and the cables on the faces of a passive
//! part below it), proven on the two-stage lane shuffle design, whose shuffle parts and
//! breakout cassettes have no vertex.
use crate::common;
use std::process::Command;

fn computwin(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .env_remove("RUST_LOG")
        .output()
        .unwrap()
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The graph of the proof design, built once per test.
fn proof_graph(dir: &std::path::Path) -> String {
    common::build(dir, "lane-shuffle-two-stage")
        .to_str()
        .unwrap()
        .to_owned()
}

fn simulate_scope(graph: &str, paths: &[&str]) -> std::process::Output {
    let mut args = vec!["simulate", graph];
    for path in paths {
        args.push("--fail-scope");
        args.push(path);
    }
    computwin(&args)
}

fn lost_pairs(text: &str) -> u64 {
    let marker = "Lost required in-domain pairs (routing: any): ";
    let at = text
        .find(marker)
        .unwrap_or_else(|| panic!("no pair count in:\n{text}"))
        + marker.len();
    text[at..]
        .lines()
        .next()
        .unwrap()
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("pair count in:\n{text}"))
}

#[test]
fn a_shuffle_part_is_failed_by_its_path_with_its_counts() {
    let dir = tempfile::tempdir().unwrap();
    let graph = proof_graph(dir.path());
    let output = simulate_scope(&graph, &["plane/eor/slots[0]/part"]);
    let text = stdout(&output);
    assert!(output.status.success(), "{text}{}", stderr(&output));
    assert!(
        text.contains(
            "Failing scope plane/eor/slots[0]/part: 0 device(s), 1 passive part(s), 8 cable(s)"
        ),
        "{text}"
    );
    assert!(
        text.contains("0 device(s) (0 graph vertices), 1 passive part(s), 8 cable(s)"),
        "{text}"
    );
    // One of two parts leaves every leaf half its lanes: no pair is lost.
    assert_eq!(lost_pairs(&text), 0, "{text}");
}

#[test]
fn a_breakout_cassette_and_a_cable_are_units() {
    let dir = tempfile::tempdir().unwrap();
    let graph = proof_graph(dir.path());
    let text = stdout(&simulate_scope(
        &graph,
        &["plane/cassettes[1]/tray/slots[2]/cassette"],
    ));
    assert!(
        text.contains(
            "Failing scope plane/cassettes[1]/tray/slots[2]/cassette: 0 device(s), 1 passive part(s), 5 cable(s)"
        ),
        "{text}"
    );
    let text = stdout(&simulate_scope(
        &graph,
        &["plane/eor/slots[1]/trunks[2]/trunk"],
    ));
    assert!(
        text.contains(
            "Failing scope plane/eor/slots[1]/trunks[2]/trunk: 0 device(s), 0 passive part(s), 1 cable(s)"
        ),
        "{text}"
    );
}

#[test]
fn a_spine_hall_is_failed_by_its_path_and_loses_no_pair() {
    let dir = tempfile::tempdir().unwrap();
    let graph = proof_graph(dir.path());
    let output = simulate_scope(&graph, &["plane/halls[1]"]);
    let text = stdout(&output);
    assert!(output.status.success(), "{text}{}", stderr(&output));
    assert!(
        text.contains("Failing scope plane/halls[1]: 4 device(s), 0 passive part(s), 0 cable(s)"),
        "{text}"
    );
    assert_eq!(lost_pairs(&text), 0, "{text}");
    // A spine by its path fails the same unit as `--fail-vertex` of it.
    let by_scope = stdout(&simulate_scope(&graph, &["plane/halls[1]/spines[2]/spine"]));
    assert!(
        by_scope.contains("1 device(s) (") && by_scope.contains("0 passive part(s), 0 cable(s)"),
        "{by_scope}"
    );
}

#[test]
fn both_shuffle_parts_lose_the_plane() {
    let dir = tempfile::tempdir().unwrap();
    let graph = proof_graph(dir.path());
    let text = stdout(&simulate_scope(
        &graph,
        &["plane/eor/slots[0]/part", "plane/eor/slots[1]/part"],
    ));
    assert!(
        text.contains("0 device(s) (0 graph vertices), 2 passive part(s), 16 cable(s)"),
        "{text}"
    );
    assert!(lost_pairs(&text) > 0, "{text}");
}

#[test]
fn a_path_that_names_nothing_is_an_error_and_fail_vertex_points_to_the_scope() {
    let dir = tempfile::tempdir().unwrap();
    let graph = proof_graph(dir.path());
    let output = simulate_scope(&graph, &["plane/eor/slots[7]/part"]);
    assert!(!output.status.success());
    let error = stderr(&output);
    assert!(error.contains("Nearest names"), "{error}");
    assert!(error.contains("'plane/eor/slots[0]'"), "{error}");

    let output = computwin(&[
        "simulate",
        &graph,
        "--fail-vertex",
        "plane/eor/slots[0]/part",
    ]);
    assert!(!output.status.success());
    let error = stderr(&output);
    assert!(
        error.contains("--fail-scope plane/eor/slots[0]/part"),
        "the error points to --fail-scope:\n{error}"
    );
}
