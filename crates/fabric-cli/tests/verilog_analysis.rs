//! RT-ARCH-128 box 6c: reachability and fabric-only N-1 analysis on graphs built
//! from native Verilog projects give the results of each project's authored
//! reference topology (README contract), not values read back from the build.
//!
//! References, derived by hand from the authored topology:
//! - minimal-leaf-spine: eight single-homed computers, two leaves, one spine
//!   with four parallel uplinks per leaf. Every computer reaches every other;
//!   each of the three switches is a single point of failure for some NIC.
//! - rack-to-chip: eight computers with two NICs each (16 NIC endpoints);
//!   socket-0 NICs reach ToR A only and socket-1 NICs ToR B only; each ToR has
//!   two links to each of two spines. Both ToRs are cuts, neither spine is.
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn computwin(args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .output()
        .unwrap();
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

fn build(design: &Path, out: &Path) {
    let (ok, text) = computwin(&[
        "build",
        design.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "build {}: {text}", design.display());
}

/// Exact reachability lines for `computes` NIC/compute endpoints, all reachable.
fn assert_full_reachability(graph: &Path, computes: usize) {
    let (ok, text) = computwin(&["analyze", graph.to_str().unwrap(), "--reachability"]);
    assert!(ok, "{text}");
    for line in [
        format!("Compute vertices analyzed: {computes}\n"),
        format!("Fully reachable within domain: {computes} (100.0%)\n"),
        "Partially reachable within domain: 0\n".to_string(),
        "Isolated within domain: 0\n".to_string(),
        "Avg required in-domain peer reachability: 100.0%\n".to_string(),
    ] {
        assert!(text.contains(&line), "missing {line:?} in:\n{text}");
    }
}

/// The fabric-only N-1 verdict: exactly `broken` of `switches` removals are cuts.
fn assert_switch_cuts(graph: &Path, broken: usize, switches: usize) {
    let (ok, text) = computwin(&[
        "validate",
        graph.to_str().unwrap(),
        "--checks",
        "graph.fabric_only_n_minus_1_resilience",
    ]);
    let expected = if broken == 0 {
        format!("all {switches} typed switch removals keep every device connected through at least one NIC")
    } else {
        format!(
            "{broken} of {switches} typed switch removals leave a device with no fabric path through any of its NICs"
        )
    };
    assert_eq!(ok, broken == 0, "{text}");
    assert!(text.contains(&expected), "missing {expected:?} in:\n{text}");
}

/// The strict per-NIC N-1 verdict: a removal counts when it cuts any NIC off, even on a device
/// that stays connected through another NIC (RT-ARCH-808 trial 4, finding 5).
fn assert_per_nic_switch_cuts(graph: &Path, broken: usize, switches: usize) {
    let (ok, text) = computwin(&[
        "validate",
        graph.to_str().unwrap(),
        "--checks",
        "graph.fabric_only_n_minus_1_per_nic_resilience",
    ]);
    let expected = format!(
        "{broken} of {switches} typed switch removals break required NIC fabric-path reachability"
    );
    assert_eq!(ok, broken == 0, "{text}");
    assert!(text.contains(&expected), "missing {expected:?} in:\n{text}");
}

fn cable_failure(graph: &Path, cable: &str) -> String {
    let (ok, text) = computwin(&[
        "-v",
        "simulate",
        graph.to_str().unwrap(),
        "--fail-cable",
        cable,
    ]);
    assert!(ok, "{text}");
    text
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn native_minimal_fabric_reachability_and_failure_match_reference() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("minimal.graph");
    let project = dir.path().join("source");
    copy_project(
        &root().join("examples/designs/minimal-leaf-spine"),
        &project,
    );
    let source = project.join("design.v");
    build(&source, &graph);
    let (anchored_seal, _) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(&source, &anchored_seal);
    fs::remove_dir_all(project).unwrap();

    assert_full_reachability(&graph, 8);
    // Single spine and single-homed computers: all three switches are cuts.
    assert_switch_cuts(&graph, 3, 3);
    // A computer's only cable splits that computer off; one of the four
    // parallel uplinks of a leaf does not split anything.
    let (_, stored) = crate::common::verified_model(&graph);
    let saved = stored.flat_view().unwrap().fabric;
    assert_eq!(saved.connections.len(), 16);
    let cables: Vec<_> = saved
        .connections
        .iter()
        .flat_map(|connection| &connection.segment_cable_ids)
        .cloned()
        .collect();
    assert_eq!(cables.len(), 16, "reference: 8 server cables and 8 uplinks");
    let access = "hosts[0]/first_leaf/cable";
    assert!(cables.iter().any(|c| c == access), "{cables:?}");
    let uplink = cables
        .iter()
        .find(|c| c.starts_with("fabric/"))
        .unwrap_or_else(|| panic!("reference uplinks are owned by `fabric`: {cables:?}"));
    let text = cable_failure(&graph, access);
    assert!(text.contains("Global graph components after: 2"), "{text}");
    assert!(
        text.contains("Splits a previously connected GraphIR component: true"),
        "{text}"
    );
    let text = cable_failure(&graph, uplink);
    assert!(text.contains("Global graph components after: 1"), "{text}");
    assert!(
        text.contains("Newly isolated surviving GraphIR vertices: 0"),
        "{text}"
    );
    assert!(
        text.contains("Splits a previously connected GraphIR component: false"),
        "{text}"
    );

    // RT-ARCH-771: --fail-cable is repeatable and fails the union of the
    // named cables, which loses at least what either cable loses alone.
    let second = "hosts[1]/first_leaf/cable";
    assert!(cables.iter().any(|c| c == second), "{cables:?}");
    let lost = |text: &str| -> u64 {
        text.lines()
            .find_map(|line| line.trim().strip_prefix("Lost graph-vertex pairs: "))
            .unwrap_or_else(|| panic!("no lost pairs line in:\n{text}"))
            .parse()
            .unwrap()
    };
    let (ok, both) = computwin(&[
        "-v",
        "simulate",
        graph.to_str().unwrap(),
        "--fail-cable",
        access,
        "--fail-cable",
        second,
    ]);
    assert!(ok, "{both}");
    assert!(both.contains(access) && both.contains(second), "{both}");
    assert!(both.contains("Global graph components after: 3"), "{both}");
    let first_alone = lost(&cable_failure(&graph, access));
    let second_alone = lost(&cable_failure(&graph, second));
    assert!(lost(&both) > first_alone.max(second_alone), "{both}");

    // Partition control, failure half: removing the spine's forwarding vertex
    // separates the two leaf islands and isolates exactly the eight spine
    // ports the reference leaves uncabled (16-port spine, ports 0-7 cabled).
    let (ok, text) = computwin(&[
        "-v",
        "simulate",
        graph.to_str().unwrap(),
        "--fail-vertex",
        "spine#crossbar",
    ]);
    assert!(ok, "{text}");
    for line in [
        "Newly isolated surviving GraphIR vertices: 8",
        "Splits a previously connected GraphIR component: true",
    ] {
        assert!(text.contains(line), "missing {line:?} in:\n{text}");
    }

    // Partition control, reachability half: the same project without its spine
    // and leaf-spine links is two leaves of four computers. A native build
    // always validates (it has no skip), so the reference result is the
    // refusal naming exactly the 4 x 4 unreachable cross-leaf computer pairs.
    let project = dir.path().join("partitioned");
    copy_project(
        &root().join("examples/designs/minimal-leaf-spine"),
        &project,
    );
    let path = project.join("design.v");
    let source = fs::read_to_string(&path).unwrap();
    let spine = "    rt_spine16 spine(.p(spine_ports));\n";
    let links = "    rt_leaf_spine_links #(.LEAVES(2),.SPINES(1),.LINKS_PER_PAIR(4),.LENGTH_MM(8000)) fabric(\n        .leaf_ports(leaf_uplinks),.spine_ports(spine_ports[7:0]));\n";
    assert!(source.contains(spine) && source.contains(links));
    fs::write(&path, source.replace(spine, "").replace(links, "")).unwrap();
    let partitioned = dir.path().join("partitioned.graph");
    let (ok, text) = computwin(&[
        "build",
        path.to_str().unwrap(),
        "-o",
        partitioned.to_str().unwrap(),
    ]);
    assert!(!ok, "{text}");
    assert!(
        text.contains("16 required pair(s) of NICs are unreachable under the global contract"),
        "{text}"
    );
    assert!(!partitioned.join("model.sqlite").exists());
    assert!(!partitioned.join("system-model.json").exists());
}

/// Copy a shipped project with its declared libraries and specifications so
/// the copy resolves the same authored inputs.
fn copy_project(from: &Path, to: &Path) {
    copy_tree(from, to);
    copy_tree(&root().join("libraries"), &to.join("libraries"));
    copy_tree(&root().join("specifications"), &to.join("specifications"));
    let path = to.join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["libraries/devices", "libraries/topologies"]);
    manifest["specifications"] = json!(["specifications/illustrative.json"]);
    fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
}

#[test]
fn native_rack_to_chip_reachability_and_failure_match_reference() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("rack.graph");
    build(
        &root().join("examples/designs/rack-to-chip/design.v"),
        &graph,
    );
    assert_full_reachability(&graph, 16);
    // Each computer has one NIC on each ToR: per device no switch removal is a cut, per NIC the
    // two ToRs are (each cuts off the NICs homed on it); the two redundant spines are neither.
    assert_switch_cuts(&graph, 0, 4);
    assert_per_nic_switch_cuts(&graph, 2, 4);

    // Control: a copied two-computer variant changes the reference exactly:
    // 2 computers x 2 NICs = 4 endpoints; the switch verdicts are unchanged.
    let project = dir.path().join("project");
    copy_project(&root().join("examples/designs/rack-to-chip"), &project);
    let path = project.join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["parameters"] = json!({"SERVER_COUNT": 2, "GPU_SERVER_COUNT": 1});
    fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let path = project.join("constraints.tcl");
    let constraints = fs::read_to_string(&path).unwrap();
    assert!(constraints.contains("$i < 8"));
    fs::write(&path, constraints.replace("$i < 8", "$i < 2")).unwrap();
    let small = dir.path().join("small.graph");
    build(&project.join("design.v"), &small);
    assert_full_reachability(&small, 4);
    assert_switch_cuts(&small, 0, 4);
    assert_per_nic_switch_cuts(&small, 2, 4);
}

/// RT-ARCH-772: a switched NIC-to-NIC trace reports its cable length (sum of
/// the four cables, 2 + 8 + 8 + 2 m) and its logical hops separately; the
/// switches' internal forwarding hops do not make the length unknown.
#[test]
fn native_minimal_trace_reports_cable_length_across_switches() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("minimal.graph");
    build(
        &root().join("examples/designs/minimal-leaf-spine/design.v"),
        &graph,
    );
    let (ok, text) = computwin(&[
        "trace",
        graph.to_str().unwrap(),
        "--from",
        "hosts[0]/server/nic0",
        "--to",
        "hosts[7]/server/nic0",
    ]);
    assert!(ok, "{text}");
    for line in [
        "Logical hops: 10 (4 cable segments, 6 internal hops)\n",
        "Cable length: 20 m\n",
    ] {
        assert!(text.contains(line), "missing {line:?} in:\n{text}");
    }
    assert!(!text.contains("unknown"), "{text}");
}

/// RT-ARCH-771 (XIAO): a switch's internal forwarding hop prints as plain
/// words with its owning device's label, never as Rust Debug text.
#[test]
fn trace_prints_crossbar_relations_with_owner_labels() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("minimal.graph");
    build(
        &root().join("examples/designs/minimal-leaf-spine/design.v"),
        &graph,
    );
    let (ok, text) = computwin(&[
        "-v",
        "trace",
        graph.to_str().unwrap(),
        "--from",
        "hosts[0]/server/nic0",
        "--to",
        "hosts[7]/server/nic0",
    ]);
    assert!(ok, "{text}");
    for debug in ["HierarchyNodeId(", "InternalForwarding {", "InternalLink {"] {
        assert!(!text.contains(debug), "{debug} in:\n{text}");
    }
    let internal: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("relation="))
        .collect();
    assert_eq!(internal.len(), 6, "{text}");
    for line in internal {
        let owner = line
            .split_once("relation=internal-forwarding owner=")
            .unwrap_or_else(|| panic!("{line}"))
            .1;
        assert!(!owner.trim().is_empty(), "{line}");
    }
}

/// RT-ARCH-772: two disconnected router-only tori have no compute NIC, so
/// the global contract requires every switch device in one connected fabric.
/// The split fails validation and the build refuses.
#[test]
fn native_disjoint_switch_only_fabrics_fail_validation() {
    let design = root().join("tests/fixtures/verilog/two-tori/design.json");
    let (ok, text) = computwin(&["validate", design.to_str().unwrap()]);
    assert!(!ok, "{text}");
    assert!(
        text.contains("12 switch devices form 2 disconnected groups"),
        "{text}"
    );
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("two-tori.graph");
    let (ok, text) = computwin(&[
        "build",
        design.to_str().unwrap(),
        "-o",
        graph.to_str().unwrap(),
    ]);
    assert!(!ok, "{text}");
    assert!(!graph.join("model.sqlite").exists());
    assert!(!graph.join("system-model.json").exists());
}

/// RT-ARCH-772: --edge-connectivity counts cable-disjoint paths on a graph
/// whose switch crossbars are contracted and whose cables count once however
/// many strands they have.
#[test]
fn native_fat_tree_edge_connectivity_counts_cables() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("ft4.graph");
    build(
        &root().join("examples/designs/fat-tree-k4/design.v"),
        &graph,
    );
    let graph = graph.to_str().unwrap();
    let query = |pair: &str| computwin(&["analyze", graph, "--edge-connectivity", pair]);

    let (ok, text) = query(
        "DC/HALL/spine_row/racks[0]/rack/spine/p0,DC/HALL/rows[0]/row/leaf_racks[0]/rack/leaf/p2",
    );
    assert!(ok, "{text}");
    assert!(text.contains("Cable-disjoint paths between"), "{text}");
    assert!(text.contains(": 2\n"), "{text}");

    let nic = "DC/HALL/rows[0]/row/racks[0]/rack/nodes[0]/node/nic0";
    let (ok, text) = query(&format!(
        "{nic},DC/HALL/rows[0]/row/leaf_racks[0]/rack/leaf/p0"
    ));
    assert!(ok, "{text}");
    assert!(text.contains(": 1\n"), "{text}");
    assert!(
        text.contains("Minimum cut: DC/HALL/rows[0]/row/attachments[0]/cable"),
        "{text}"
    );

    let (ok, text) = query(&format!("{nic},{nic}"));
    assert!(!ok, "{text}");
    assert!(text.contains("one contracted device"), "{text}");
}

/// RT-ARCH-772: the k=4 fat-tree has two parallel cables between switch
/// tiers, so its only cable bridges are the 16 single-homed node attachments.
#[test]
fn native_fat_tree_bridges_are_attachment_cables() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("ft4.graph");
    build(
        &root().join("examples/designs/fat-tree-k4/design.v"),
        &graph,
    );
    let (ok, text) = computwin(&["analyze", graph.to_str().unwrap(), "--bridges"]);
    assert!(ok, "{text}");
    assert!(
        text.contains("Cable bridges: 16 (fabric: 0, endpoint attachment: 16)"),
        "{text}"
    );
    assert!(
        text.contains(
            "DC/HALL/rows[0]/row/attachments[0]/cable (endpoint attachment, 15 required pairs lost)"
        ),
        "{text}"
    );
}

/// One validate run's verdict, as seen in every format.
#[derive(Debug, PartialEq)]
struct Verdict {
    exit: Option<i32>,
    result_line: String,
    json_passed: Value,
    summary: Value,
    checks: Value,
    v3_passed: Value,
}

fn verdict_of(input: &Path, extra: &[&str]) -> Verdict {
    let run = |format: &str| {
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("validate")
            .arg(input)
            .args(extra)
            .args(["--format", format])
            .output()
            .unwrap()
    };
    let text = run("text");
    let stdout = String::from_utf8_lossy(&text.stdout);
    let result_line = stdout
        .lines()
        .find(|line| line.starts_with("Result: "))
        .unwrap_or_else(|| panic!("{}: no result line\n{stdout}", input.display()))
        // The wall-clock duration differs between runs.
        .split(" in ")
        .next()
        .unwrap()
        .to_owned();
    let json = run("json");
    assert_eq!(json.status.code(), text.status.code());
    let start = json.stdout.iter().position(|b| *b == b'{').unwrap();
    let report: Value = serde_json::Deserializer::from_slice(&json.stdout[start..])
        .into_iter::<Value>()
        .next()
        .unwrap()
        .unwrap();
    let wire = run("validation-report-v1");
    assert_eq!(wire.status.code(), text.status.code());
    let wire: Value = String::from_utf8_lossy(&wire.stdout)
        .lines()
        .find(|line| line.starts_with("{\"schema\":"))
        .map(|line| serde_json::from_str(line).unwrap())
        .unwrap();
    Verdict {
        exit: text.status.code(),
        result_line,
        json_passed: report["passed"].clone(),
        summary: report["summary"].clone(),
        checks: report["checks"].clone(),
        v3_passed: wire["passed"].clone(),
    }
}

/// RT-ARCH-771: a source project and the graph built from it give the same
/// verdict in every format, with and without a denied warning. Isolation
/// disclosures are compared once RT-ARCH-765 lands.
#[test]
fn validate_agrees_on_source_and_built_graph() {
    let dir = tempfile::tempdir().unwrap();
    for example in ["minimal-leaf-spine", "binary-cable-shuffle", "fat-tree-k4"] {
        let design = root().join(format!("examples/designs/{example}/design.v"));
        let graph = dir.path().join(format!("{example}.graph"));
        build(&design, &graph);
        for extra in [
            &[][..],
            &["--deny-warning", "verify.CableLengthFeasibility"][..],
        ] {
            let source = verdict_of(&design, extra);
            let built = verdict_of(&graph, extra);
            assert_eq!(source, built, "{example} {extra:?}");
            assert_eq!(source.json_passed, source.v3_passed, "{example} {extra:?}");
            assert_eq!(
                source.exit == Some(0),
                source.json_passed == true,
                "{example} {extra:?}"
            );
        }
    }
}

/// RT-ARCH-771: a trace endpoint that names a device, not a port, fails with
/// a hint listing port paths under it.
#[test]
fn trace_device_endpoint_hints_port_paths() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("minimal.graph");
    build(
        &root().join("examples/designs/minimal-leaf-spine/design.v"),
        &graph,
    );
    let (ok, text) = computwin(&[
        "trace",
        graph.to_str().unwrap(),
        "--from",
        "hosts[0]/server",
        "--to",
        "hosts[7]/server/nic0",
    ]);
    assert!(!ok, "{text}");
    assert!(text.contains("'hosts[0]/server' names a device"), "{text}");
    assert!(text.contains("hosts[0]/server/nic0"), "{text}");
    let (ok, text) = computwin(&[
        "trace",
        graph.to_str().unwrap(),
        "--from",
        "no-such-thing",
        "--to",
        "hosts[7]/server/nic0",
    ]);
    assert!(!ok);
    assert!(
        text.contains("trace endpoint not found: no-such-thing"),
        "{text}"
    );
    assert!(!text.contains("names a device"), "{text}");
}
