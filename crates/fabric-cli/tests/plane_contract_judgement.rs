//! RT-ARCH-742 slice B: single points of failure, `--find-critical` and `simulate` judged against
//! a plane contract, over the dual-rail Clos fixture (`examples/designs/dual-rail-clos`).
//!
//! Counts come from the fixture's own parameters, not saved output. The hall has 2 rows of 4 leaf
//! racks, so 8 leaves per rail and 16 in all; each leaf has one trunk assembly to its rail's
//! spine rack (16 trunks). Each leaf rack holds 8 nodes, so a rail serves 64 nodes plus the
//! management host (MANAGEMENT=1): 65 endpoints per rail. A trunk cut leaves the leaf's 8 nodes
//! apart from the other 57 endpoints in that rail: 8 * 57 = 456 pairs. A leaf switch cut also
//! isolates its 8 nodes from each other: 456 + C(8,2) = 484 pairs. Spine 0 of each row also carries
//! the host's management lead, so only the 2 spine-0 crossbars and the 2 host ports (p15) have a
//! required pair to lose (the other 14 spines lose none): 4 spine-tier vertices, not 16. Each
//! leaf has 1 crossbar and 8 node-facing ports whose loss cuts a pair (the uplink ports are
//! covered by the other 7 legs): 16 leaves * 9 = 144 leaf-tier vertices.
//!
//! The Pico variant (`design-pico.json`) models each switch as two halves h0 and h1 joined by an
//! internal link cable (`.../spine/link`). The management host lands on spine 0's h1 half, so in
//! each row only that spine's link carries a required pair: the host's 64 pairs with the rail's
//! nodes. 16 spines make 16 fabric cable bridges; the other 14 cut no required pair.

use crate::common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn dual_rail() -> PathBuf {
    common::workspace_root().join("examples/designs/dual-rail-clos")
}

fn json_of(output: &Output) -> Value {
    let start = output
        .stdout
        .iter()
        .position(|byte| *byte == b'{')
        .unwrap_or(output.stdout.len());
    serde_json::Deserializer::from_slice(&output.stdout[start..])
        .into_iter::<Value>()
        .next()
        .expect("a JSON report")
        .unwrap_or_else(|error| {
            panic!(
                "{error}\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
        })
}

fn validate_check(manifest: &Path, check: &str) -> Value {
    let output = computwin()
        .arg("validate")
        .arg(manifest)
        .args(["--format", "json"])
        .output()
        .unwrap();
    json_of(&output)["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["check_name"] == check)
        .unwrap_or_else(|| panic!("{check} not reported"))
        .clone()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// A scratch copy of the fixture whose manifest lists these constraints files.
fn copy_with(constraints: &[&str], parameters: Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(dual_rail()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, dir.path().join(path.file_name().unwrap())).unwrap();
        }
    }
    let manifest = dir.path().join("design.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    value["constraints"] = serde_json::json!(constraints);
    value["parameters"] = parameters;
    std::fs::write(&manifest, value.to_string()).unwrap();
    dir
}

/// A scratch copy of the fixture whose Pico manifest (`design-pico.json`) lists these
/// constraints files.
fn copy_pico_with(constraints: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(dual_rail()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, dir.path().join(path.file_name().unwrap())).unwrap();
        }
    }
    let manifest = dir.path().join("design-pico.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    value["constraints"] = serde_json::json!(constraints);
    std::fs::write(&manifest, value.to_string()).unwrap();
    dir
}

fn build(manifest: &Path, graph: &Path) {
    let output = computwin()
        .arg("build")
        .arg(manifest)
        .arg("-o")
        .arg(graph)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
}

fn find_critical(graph: &Path, tier: &str) -> String {
    let output = computwin()
        .arg("simulate")
        .arg(graph)
        .args(["--find-critical", tier, "--max-critical", "400"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    text(&output)
}

#[test]
fn dual_rail_validate_reports_no_single_point_of_failure() {
    let check = validate_check(&dual_rail().join("design.json"), "graph.no_bridges");
    let details = &check["details"];
    assert_eq!(details["contract_degraded_bridges"], 16, "16 trunks");
    assert_eq!(
        details["contract_critical_bridges"], 0,
        "0 below min_planes"
    );
    assert_eq!(details["fabric_cable_bridges_losing_required_pairs"], 0);
    let pairs = details["sample_contract_degraded_pairs"]
        .as_array()
        .unwrap();
    assert!(
        !pairs.is_empty() && pairs.iter().all(|p| *p == 456),
        "8 * 57 pairs each"
    );
    let message = check["message"].as_str().unwrap();
    assert!(message.contains("no single point of failure under plane contract(s) dual_rail"));
    assert_ne!(check["severity"], "warning", "{message}");
}

/// Red before: the same graph judged per domain, with no contract, reports the 16 trunks.
#[test]
fn without_the_contract_the_same_graph_reports_16_single_points_of_failure() {
    let dir = copy_with(&["constraints.tcl"], serde_json::json!({"MANAGEMENT": 1}));
    let check = validate_check(&dir.path().join("design.json"), "graph.no_bridges");
    assert_eq!(check["severity"], "warning");
    assert_eq!(
        check["details"]["fabric_cable_bridges_losing_required_pairs"],
        16
    );
    let message = check["message"].as_str().unwrap();
    assert!(
        message.contains("16 single point(s) of failure cut required pairs"),
        "{message}"
    );
    assert!(check["details"]
        .get("sample_contract_degraded_pairs")
        .is_some());
    assert_eq!(check["details"]["contract_degraded_bridges"], 0);
}

/// Red before: the spine-0 internal links carry only the management host's pairs, so the
/// resilience pass called them endpoint-local, dropped them from the contract's record, and
/// `no_bridges` judged all 16 spine links by the per-domain rule (2 single points of failure).
#[test]
fn pico_halves_internal_link_is_judged_by_the_contract() {
    let check = validate_check(&dual_rail().join("design-pico.json"), "graph.no_bridges");
    let details = &check["details"];
    let message = check["message"].as_str().unwrap();
    assert_eq!(details["fabric_cable_bridges"], 16, "16 spine links");
    assert_eq!(details["contract_degraded_bridges"], 2, "{message}");
    assert_eq!(details["contract_critical_bridges"], 0, "{message}");
    assert_eq!(details["contract_unjudged_bridges"], 0, "{message}");
    assert_eq!(details["fabric_cable_bridges_losing_required_pairs"], 0);
    let mut labels: Vec<&str> = details["sample_contract_degraded_bridges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect();
    labels.sort();
    assert_eq!(
        labels,
        [
            "hall/rows[0]/row/spine_rack/spines[0]/spine/link",
            "hall/rows[1]/row/spine_rack/spines[0]/spine/link"
        ]
    );
    let pairs = details["sample_contract_degraded_pairs"]
        .as_array()
        .unwrap();
    assert!(
        pairs.iter().all(|p| *p == 64),
        "host with 64 nodes: {pairs:?}"
    );
    assert!(
        message.contains("no single point of failure under plane contract(s) dual_rail"),
        "{message}"
    );
    assert_ne!(check["severity"], "warning", "{message}");
}

/// Without the contract the same Pico graph keeps the per-domain rule and lists the two links.
#[test]
fn pico_without_the_contract_still_reports_the_spine_zero_links() {
    let dir = copy_pico_with(&["constraints.tcl"]);
    let check = validate_check(&dir.path().join("design-pico.json"), "graph.no_bridges");
    assert_eq!(check["severity"], "warning");
    assert_eq!(
        check["details"]["fabric_cable_bridges_losing_required_pairs"],
        2
    );
    let message = check["message"].as_str().unwrap();
    for row in 0..2 {
        let link = format!("hall/rows[{row}]/row/spine_rack/spines[0]/spine/link cuts 64 pair(s)");
        assert!(message.contains(&link), "{message}");
    }
    assert_eq!(check["details"]["contract_degraded_bridges"], 0);
}

/// A bridge a contract cannot judge is named as such, not silently judged per domain: with the
/// contract limited to plane A, row 1's spine-0 link (plane B) is reported as unjudged.
#[test]
fn a_bridge_outside_every_contract_plane_is_named_unjudged() {
    let solo = "set p [create_plane rail]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane_a] $p
set c [create_contract solo]
set_property RT_CONTRACT_PLANES $p $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
";
    let dir = copy_pico_with(&["constraints.tcl", "solo.tcl"]);
    std::fs::write(dir.path().join("solo.tcl"), solo).unwrap();
    let check = validate_check(&dir.path().join("design-pico.json"), "graph.no_bridges");
    let message = check["message"].as_str().unwrap();
    assert_eq!(
        check["details"]["contract_unjudged_bridges"], 1,
        "{message}"
    );
    assert!(
        message.contains("not judged by plane contract(s) solo"),
        "{message}"
    );
    // Row 0's link is plane A's only host landing: one plane at k=1 makes it critical.
    assert_eq!(
        check["details"]["contract_critical_bridges"], 1,
        "{message}"
    );
}

/// `MIN_PLANES 2` over 2 planes reads as "both planes intact" but makes every element of a plane a
/// `single_failure`; validate says so, and says what to write instead. The shipped contract
/// (MIN_PLANES 1, MAX_PLANES_LOST 1) gets no hint.
#[test]
fn min_planes_equal_to_the_plane_count_gets_a_hint() {
    let strict = std::fs::read_to_string(dual_rail().join("constraints-contract.tcl"))
        .unwrap()
        .replace(
            "RT_CONTRACT_MIN_PLANES      1",
            "RT_CONTRACT_MIN_PLANES      2",
        )
        + "set_property RT_CONTRACT_SEVERITY warning $c\n";
    let dir = copy_with(
        &["constraints.tcl", "constraints-contract.tcl"],
        serde_json::json!({"MANAGEMENT": 1}),
    );
    std::fs::write(dir.path().join("constraints-contract.tcl"), strict).unwrap();
    let check = validate_check(&dir.path().join("design.json"), "graph.no_bridges");
    let message = check["message"].as_str().unwrap();
    assert!(
        message.contains(
            "contract dual_rail: MIN_PLANES 2 with 2 planes means any single failure in a plane violates it; for 'survive one plane loss' use MIN_PLANES <= 1 (N - MAX_PLANES_LOST)"
        ),
        "{message}"
    );
    assert_eq!(
        check["details"]["contract_authoring_hints"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let shipped = validate_check(&dual_rail().join("design.json"), "graph.no_bridges");
    assert!(shipped["details"]["contract_authoring_hints"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(!shipped["message"].as_str().unwrap().contains("hint:"));
}

#[test]
fn dual_rail_find_critical_lists_both_planes_as_degraded_and_none_critical() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("rail.graph");
    build(&dual_rail().join("design.json"), &graph);
    // Leaf tier: 16 leaves, each a crossbar plus 8 node-facing ports.
    let leaf = find_critical(&graph, "leaf");
    assert!(leaf.contains("144 vertices, 0 critical"), "{leaf}");
    assert!(leaf.contains("144 degraded"), "{leaf}");
    assert!(
        leaf.contains("contract dual_rail plane rail_a: 72 degraded, 0 critical"),
        "{leaf}"
    );
    assert!(
        leaf.contains("contract dual_rail plane rail_b: 72 degraded, 0 critical"),
        "{leaf}"
    );
    let crossbars = leaf
        .lines()
        .filter(|l| l.contains("(switch crossbar: the whole switch) - degraded under dual_rail"))
        .count();
    assert_eq!(crossbars, 16, "16 leaf crossbars");
    assert!(leaf.contains("484 pair(s) lose a plane"), "8*57 + C(8,2)");
    // Spine tier: the host's two spine-0 crossbars and ports, one pair per rail.
    let spine = find_critical(&graph, "spine");
    assert!(spine.contains("4 vertices, 0 critical"), "{spine}");
    assert!(
        spine.contains("contract dual_rail plane rail_a: 2 degraded, 0 critical"),
        "{spine}"
    );
    assert!(
        spine.contains("contract dual_rail plane rail_b: 2 degraded, 0 critical"),
        "{spine}"
    );
}

#[test]
fn simulate_gains_contract_context_for_a_trunk_a_leaf_and_an_endpoint_local_spine() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("rail.graph");
    build(&dual_rail().join("design.json"), &graph);
    let simulate = |args: &[&str]| {
        let output = computwin()
            .arg("simulate")
            .arg(&graph)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output));
        text(&output)
    };
    let trunk = simulate(&["--fail-cable", "hall/planes[0]/trunks[0]/trunk"]);
    assert!(trunk.contains("degraded, not a single point of failure: pairs that lose a plane: 456, pairs left below min_planes 1: 0"), "{trunk}");
    let leaf = simulate(&[
        "--fail-vertex",
        "hall/rows[0]/row/leaf_racks[0]/rack/leaf_a",
    ]);
    assert!(leaf.contains("pairs that lose a plane: 484"), "{leaf}");
    let spine = simulate(&[
        "--fail-vertex",
        "hall/rows[0]/row/spine_rack/spines[0]/spine",
    ]);
    assert!(
        spine.contains("not recorded as a single-element cut"),
        "{spine}"
    );
    // Without a contract the output is unchanged: no contract line.
    let plain = copy_with(&["constraints.tcl"], serde_json::json!({"MANAGEMENT": 1}));
    let plain_graph = plain.path().join("plain.graph");
    build(&plain.path().join("design.json"), &plain_graph);
    let output = computwin()
        .arg("simulate")
        .arg(&plain_graph)
        .args(["--fail-cable", "hall/planes[0]/trunks[0]/trunk"])
        .output()
        .unwrap();
    assert!(!text(&output).contains("Plane contract"));
}

#[test]
fn a_term_only_cable_cut_reports_the_same_contract_without_sources() {
    let source = copy_with(
        &["constraints.tcl", "constraints-contract.tcl"],
        serde_json::json!({"MANAGEMENT": 1}),
    );
    let manifest = source.path().join("design.json");

    let out = tempfile::tempdir().unwrap();
    let graph = out.path().join("rail.graph");
    build(&manifest, &graph);
    assert!(graph.join("trust/model.sqlite.json").is_file());
    assert!(!graph.join("meta.json").exists());
    source.close().unwrap();

    let output = computwin()
        .env("COMPUTWIN_YOSYS", "/bin/false")
        .arg("simulate")
        .arg(&graph)
        .args(["--fail-cable", "hall/planes[0]/trunks[0]/trunk"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    let report = text(&output);
    assert!(
        report.contains("Lost required in-domain pairs (routing: any): 456"),
        "{report}"
    );
    assert!(report.contains("Plane contract dual_rail: hall/planes[0]/trunks[0]/trunk is degraded, not a single point of failure: pairs that lose a plane: 456, pairs left below min_planes 1: 0, most planes lost by one pair: 1."), "{report}");
}

/// A contract over one plane with `RT_CONTRACT_MIN_PLANES 1` is the per-domain judgement: the
/// single points of failure are exactly the bridges the old check lists, with the same pair
/// counts.
#[test]
fn a_single_plane_contract_reproduces_the_per_domain_no_bridges_result() {
    // Warning severity lets the design compile so that validate can show both judgements.
    let single = "set p [create_plane rail]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane_a] $p
set c [create_contract solo]
set_property RT_CONTRACT_PLANES $p $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
";
    let with = copy_with(
        &["constraints.tcl", "solo.tcl"],
        serde_json::json!({"MANAGEMENT": 1}),
    );
    std::fs::write(with.path().join("solo.tcl"), single).unwrap();
    let without = copy_with(&["constraints.tcl"], serde_json::json!({"MANAGEMENT": 1}));
    let judged = validate_check(&with.path().join("design.json"), "graph.no_bridges");
    let domain = validate_check(&without.path().join("design.json"), "graph.no_bridges");
    assert_eq!(judged["severity"], domain["severity"]);
    assert_eq!(
        judged["details"]["fabric_cable_bridges_losing_required_pairs"],
        domain["details"]["fabric_cable_bridges_losing_required_pairs"]
    );
    assert_eq!(
        judged["details"]["sample_fabric_bridges"],
        domain["details"]["sample_fabric_bridges"]
    );
    assert_eq!(
        judged["details"]["sample_fabric_bridge_lost_required_pairs"],
        domain["details"]["sample_fabric_bridge_lost_required_pairs"]
    );
    assert_eq!(
        judged["details"]["contract_degraded_bridges"], 0,
        "k=1 over one plane: none degrade"
    );
    // The contract's own single_failure findings name the same 8 trunks of rail A.
    let output = computwin()
        .arg("validate")
        .arg(with.path().join("design.json"))
        .args(["--format", "json"])
        .output()
        .unwrap();
    let report = json_of(&output);
    let rows: Vec<&str> = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["check_name"] == "verify.IsolationIndependence")
        .filter_map(|c| c["message"].as_str())
        .collect();
    for trunk in 0..8 {
        let named =
            format!("single_failure: failing assembly hall/planes[0]/trunks[{trunk}]/trunk");
        assert!(rows.iter().any(|row| row.contains(&named)), "{named}");
    }
    // Rail A's 8 trunks are judged by the contract and, with one plane at k=1, are all critical;
    // rail B's 8 are in no plane and keep the per-domain judgement.
    assert_eq!(judged["details"]["contract_critical_bridges"], 8);
}

fn copy_example(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = common::workspace_root().join("examples/designs").join(name);
    for entry in std::fs::read_dir(source).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, dir.path().join(path.file_name().unwrap())).unwrap();
        }
    }
    dir
}

/// The human-readable validate lines name the finding kind first, so a gate matches the kind and
/// not the wording.
#[test]
fn validate_lines_start_each_finding_with_its_kind() {
    let validate_text = |manifest: &Path| {
        let output = computwin().arg("validate").arg(manifest).output().unwrap();
        text(&output)
    };
    let crossed = validate_text(&dual_rail().join("design-crossed-warning.json"));
    for kind in ["shared_element", "crossing_link"] {
        assert!(
            crossed
                .lines()
                .any(|l| l.contains(&format!("plane contract dual_rail: {kind}: "))),
            "{kind}: {crossed}"
        );
    }
    let warn = "set_property RT_CONTRACT_SEVERITY warning [get_contracts striped]\n";
    for (manifest, tcl_file, kind) in [
        (
            "design-dead-stripes.json",
            "constraints-k-of-n.tcl",
            "pair_below_min",
        ),
        (
            "design-judged-breakout.json",
            "constraints-judge-breakout.tcl",
            "single_failure",
        ),
    ] {
        let dir = copy_example("striped-planes");
        let path = dir.path().join(tcl_file);
        let existing = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{existing}\n{warn}")).unwrap();
        let out = validate_text(&dir.path().join(manifest));
        assert!(
            out.lines()
                .any(|l| l.contains(&format!("plane contract striped: {kind}: "))),
            "{kind}: {out}"
        );
    }
}

#[test]
fn dead_stripe_source_validation_matches_graph_ir_with_exact_inferred_witnesses() {
    let dir = copy_example("striped-planes");
    let manifest = dir.path().join("design-dead-stripes.json");
    let strict = computwin().arg("validate").arg(&manifest).output().unwrap();
    assert!(!strict.status.success());
    assert!(text(&strict).contains("pair_below_min:"));

    let tcl = dir.path().join("constraints-k-of-n.tcl");
    let constraints = std::fs::read_to_string(&tcl).unwrap();
    std::fs::write(
        &tcl,
        format!(
            "{constraints}\nset_property RT_CONTRACT_SEVERITY warning [get_contracts striped]\n"
        ),
    )
    .unwrap();
    let mut project: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    for (dead, components, unreachable_pairs) in [(0, 8, 1792), (3, 11, 1813)] {
        project["parameters"]["DEAD_STRIPES"] = serde_json::json!(dead);
        std::fs::write(&manifest, serde_json::to_vec(&project).unwrap()).unwrap();

        let scratch = tempfile::tempdir().unwrap();
        let failed = fabric_engine::model_store::physical::build_archive(
            &manifest,
            scratch.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("dead stripes must fail validation")
        .downcast::<fabric_engine::model_store::physical::FailedChecks>()
        .unwrap();
        let expected = failed.checks.report;
        let output = computwin()
            .arg("validate")
            .arg(&manifest)
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert!(!output.status.success()); // Each stripe carries a separate physical NIC.
        let report = json_of(&output);
        assert_eq!(
            report["checks"],
            serde_json::json!(expected.checks()),
            "{dead} dead stripes"
        );
        let rows = report["checks"].as_array().unwrap();
        let named = |name| rows.iter().find(|row| row["check_name"] == name).unwrap();
        assert_eq!(
            named("graph.no_partitions")["details"]["num_components"],
            components
        );
        assert!(named("graph.full_mesh_reachability")["message"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{unreachable_pairs} required pair(s)")));
        let plane_warning = rows.iter().find(|row| {
            row["check_name"] == "verify.IsolationIndependence"
                && row["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("pair_below_min:"))
        });
        assert_eq!(plane_warning.is_some(), dead != 0);
        if let Some(warning) = plane_warning {
            assert_eq!(warning["severity"], "warning");
            let message = warning["message"].as_str().unwrap();
            assert!(message.contains("is connected in 5 of 8 planes"));
            assert!(message.contains("7 pair(s) are connected in 5"));
        }
    }
}

#[test]
fn explicit_plane_endpoints_publish_and_reopen_at_budget_one() {
    use fabric_engine::model_store;
    use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};
    use std::fs;

    let project = copy_example("striped-planes");
    let manifest = project.path().join("design.json");
    let mut authored: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    authored["constraints"]
        .as_array_mut()
        .unwrap()
        .push("constraints-k-of-n.tcl".into());
    let clauses = project.path().join("constraints-k-of-n.tcl");
    let script = fs::read_to_string(&clauses).unwrap();
    fs::write(clauses, format!("{script}\nset_property RT_CONTRACT_ENDPOINTS [get_cells -regexp {{^nodes\\[[1-7]\\]/node$}}] [get_contracts striped]\n")).unwrap();
    fs::write(&manifest, authored.to_string()).unwrap();
    let (_tmp_archive, _seal, stored) = common::build_physical_archive(&manifest);
    let fabric = stored.fabric().unwrap();
    let expected = stored.disclosures().unwrap();
    let [contract] = expected.plane_contracts.as_slice() else {
        panic!("the authored stripes use one contract");
    };
    assert_eq!(
        (contract.endpoints, contract.pairs, contract.min_connected),
        (7, 21, 8)
    );
    assert!(expected.isolation_findings.is_empty());
    let (graph, _temporary) = fabric_verify::generators::build_graph_from_def_with_scope(
        &fabric,
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
    )
    .unwrap();
    let (report, _) = with_design_validation(
        DesignCheckInputs {
            fabric: &fabric,
            producer: &expected,
        },
        graph,
        Default::default(),
        |report| report.into_display_report(),
    )
    .unwrap();
    let checks = serde_json::json!(report.checks());
    assert!(report.passed());

    fs::write(&manifest, authored.to_string()).unwrap();
    let output = tempfile::tempdir().unwrap();
    let archive = output.path().join("striped.graph");
    let build = computwin()
        .arg("build")
        .arg(&manifest)
        .args(["--require-checked", "-o"])
        .arg(&archive)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", text(&build));
    let source = computwin()
        .arg("validate")
        .arg(&manifest)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(source.status.success(), "{}", text(&source));
    assert_eq!(json_of(&source)["checks"], checks);
    let seal =
        model_store::Seal::from_json(&fs::read(archive.join(model_store::SEAL_FILE)).unwrap())
            .unwrap();
    assert!(seal.graph.is_none());
    let path = archive.join(model_store::MODEL_FILE);
    let saved = model_store::read_sealed(&path, &seal).unwrap();

    assert_eq!(saved.disclosures().unwrap(), expected);

    project.close().unwrap();
    assert!(!manifest.exists());
    let detached = computwin()
        .arg("validate")
        .arg(&archive)
        .args(["--require-checked", "--format", "json"])
        .env("COMPUTWIN_YOSYS", "/nonexistent/retired-yosys")
        .output()
        .unwrap();
    assert!(detached.status.success(), "{}", text(&detached));
    assert_eq!(json_of(&detached)["checks"], checks);
}

#[test]
fn repeated_scoped_plane_members_are_checked_after_source_retirement() {
    use fabric_engine::model_store;
    use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};
    use std::fs;

    let project = copy_example("striped-planes");
    let manifest = project.path().join("design.json");
    let script = project.path().join("constraints-contract.tcl");
    let prefix = r#"
set p [create_plane projected]
set q [create_plane witness]
set_property RT_PLANE_ELEMENTS [get_cells {separate/planes[0]/rack/switch}] $q
set c [create_contract exact]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
set_property RT_CONTRACT_SEVERITY warning $c
"#;
    let literal = r#"
for {set i 0} {$i < 8} {incr i} {
    set_property RT_PLANE_ELEMENTS [get_cells [format {separate/planes[%d]/rack/switch} $i]] $p
}
"#;
    fs::write(&script, format!("{prefix}{literal}")).unwrap();
    let (_tmp_archive, _seal, stored) = common::build_physical_archive(&manifest);
    let fabric = stored.fabric().unwrap();
    let expected = stored.disclosures().unwrap();
    assert_eq!(expected.plane_contracts[0].plane_switches.len(), 8);
    assert_eq!(expected.isolation_findings.len(), 1);
    assert_eq!(
        expected.isolation_findings[0].element.as_deref(),
        Some("separate/planes[0]/rack/switch")
    );
    let (graph, _temporary) = fabric_verify::generators::build_graph_from_def_with_scope(
        &fabric,
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
    )
    .unwrap();
    let (report, _) = with_design_validation(
        DesignCheckInputs {
            fabric: &fabric,
            producer: &expected,
        },
        graph,
        Default::default(),
        |report| report.into_display_report(),
    )
    .unwrap();
    let expected_checks = serde_json::json!(report.checks());
    assert!(report.passed());

    fs::write(&script, format!("{prefix}\ncurrent_block sf_plane_rack {{\n  set_property RT_PLANE_ELEMENTS [get_cells switch] [get_planes projected]\n}}\n")).unwrap();

    let output = tempfile::tempdir().unwrap();
    let archive = output.path().join("striped.graph");
    let build = computwin()
        .arg("build")
        .arg(&manifest)
        .args(["--require-checked", "-o"])
        .arg(&archive)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", text(&build));
    let source = computwin()
        .arg("validate")
        .arg(&manifest)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(source.status.success(), "{}", text(&source));
    assert_eq!(json_of(&source)["checks"], expected_checks);
    let seal =
        model_store::Seal::from_json(&fs::read(archive.join(model_store::SEAL_FILE)).unwrap())
            .unwrap();
    assert!(seal.graph.is_none());
    let db = archive.join(model_store::MODEL_FILE);
    assert_eq!(
        model_store::read_sealed(&db, &seal)
            .unwrap()
            .disclosures()
            .unwrap(),
        expected
    );

    project.close().unwrap();
    assert!(!manifest.exists());
    let validate = |deny| {
        let mut command = computwin();
        command
            .arg("validate")
            .arg(&archive)
            .args(["--require-checked", "--format", "json"])
            .env("COMPUTWIN_YOSYS", "/nonexistent/retired-yosys");
        if deny {
            command.args(["--deny-warning", "verify.IsolationIndependence"]);
        }
        command.output().unwrap()
    };
    let saved = validate(false);
    assert!(saved.status.success(), "{}", text(&saved));
    assert_eq!(json_of(&saved)["checks"], expected_checks);
    let refused = validate(true);
    assert!(!refused.status.success());
    assert!(text(&refused).contains("is in planes projected, witness"));
}

#[test]
fn parent_routed_plane_bridges_reopen_with_the_exact_attachment_units() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            check_isolation_placed_ranges, compose_saved_contracts, isolation_lane_walk_counts,
            isolation_outer_route_count,
        },
    };
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_bridges, word_no_bridges},
    };
    use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};
    use serde_json::json;
    use std::fs;

    let example = common::workspace_root().join("tests/fixtures/verilog/single-panel-route");
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum RackGeometry {
        SharedUnit,
        InheritedUnit,
        InheritedUnitWithEnvelope,
    }
    use RackGeometry::*;
    for (override_tier, crossed, scoped, geometry) in [
        (true, true, false, InheritedUnit),
        (true, true, false, InheritedUnitWithEnvelope),
        (true, true, true, SharedUnit),
        (true, true, false, SharedUnit),
        (false, true, false, SharedUnit),
        (true, false, false, SharedUnit),
    ] {
        let inherited_unit = geometry != SharedUnit;
        let enveloped = geometry == InheritedUnitWithEnvelope;
        let [(a_peer_net, a_peer), (b_peer_net, b_peer)] = if crossed {
            [("db", "far_b"), ("da", "far_a")]
        } else {
            [("da", "far_a"), ("db", "far_b")]
        };
        let source = tempfile::tempdir().unwrap();
        for name in ["design.json", "devices.json"] {
            fs::copy(example.join(name), source.path().join(name)).unwrap();
        }
        let original = fs::read_to_string(example.join("design.v")).unwrap();
        let (parts, _) = original.split_once("module design;").unwrap();
        fs::write(
            source.path().join("design.v"),
            format!(
                "{parts}
module design;
    wire sa, sb, da, db;
    spr_src_rack near_a(.p(sa));
    spr_src_rack near_b(.p(sb));
    spr_dst_rack far_a(.p(da));
    spr_dst_rack far_b(.p(db));
    spr_trunk a_to_b(.a(sa), .b({a_peer_net}));
    spr_trunk b_to_a(.a(sb), .b({b_peer_net}));
endmodule"
            ),
        )
        .unwrap();
        let mut tcl = r#"
foreach {r x y} {near_a 0 0 near_b 0 1000 far_a 1000 0 far_b 1000 1000} {
    set_property RT_POSITION_MM [list $x $y 0] [get_cells $r]
    set_property RT_RACK_U 3 [get_cells $r/pp]
}
foreach rack {near_a near_b} {
    set_property RT_RACK_U 1 [get_cells $rack/node]
}
foreach rack {far_a far_b} {set_property RT_RACK_U 1 [get_cells $rack/leaf]}
set c [create_contract exact]
set_property RT_CONTRACT_PLANES [get_planes -glob {near_*}] $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
"#
        .to_string();
        let domains = if scoped {
            r#"
current_block spr_src_rack {
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [get_pins node/p] [get_domains fabric]
}
create_plane near_a
create_plane near_b
current_block design {
    foreach rack {near_a near_b} {
        set_property RT_PLANE_FROM_DOMAIN [get_domains $rack:fabric] [get_planes $rack]
    }
}
"#
        } else {
            r#"
foreach rack {near_a near_b} {
    create_network_domain $rack
    set_property RT_REACHABILITY_TERMINALS [get_pins $rack/node/p] [get_domains $rack]
    set_property RT_PLANE_FROM_DOMAIN [get_domains $rack] [create_plane $rack]
}
"#
        };
        let contract = tcl.find("set c [create_contract exact]").unwrap();
        tcl.insert_str(contract, domains);
        if override_tier {
            tcl.push_str("set_property RT_SWITCH_TIER spine [get_cells {far_b/leaf}]\n");
        }
        if inherited_unit {
            tcl = tcl.replace(
                "RT_RACK_U 1 [get_cells $rack/node]",
                r#"RT_RACK_U [expr {$rack eq "near_a" ? 1 : 2}] [get_cells $rack/node]"#,
            );
        }
        if enveloped {
            let specs = source.path().join("devices.json");
            let mut devices: Value = serde_json::from_slice(&fs::read(&specs).unwrap()).unwrap();
            for rack in devices["components"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .filter(|row| row["kind"] == "rack")
            {
                // The synthetic envelope used by the independent rack-reach fixture.
                for (field, mm) in [("width", 600), ("depth", 1000), ("height", 2000)] {
                    rack["facts"][field] = json!({"value": {"literal": mm}, "unit": "millimeters"});
                }
            }
            fs::write(specs, devices.to_string()).unwrap();
            tcl = tcl.replace(
                "far_a 1000 0 far_b 1000 1000",
                "far_a 3000 0 far_b 3000 1000",
            );
        }
        fs::write(source.path().join("constraints.tcl"), tcl).unwrap();
        let manifest = source.path().join("design.json");
        let walks = isolation_lane_walk_counts()[0];
        let outer = isolation_outer_route_count();
        let stage_archive = tempfile::tempdir().unwrap();
        check_isolation_placed_ranges(|| {
            model_store::physical::build_archive(
                &manifest,
                stage_archive.path(),
                Default::default(),
                false,
            )
        })
        .unwrap();
        assert_eq!(
            isolation_lane_walk_counts()[0] - walks,
            0,
            "{override_tier}"
        );
        assert_eq!(isolation_outer_route_count() - outer, 2, "{override_tier}");
        let (_, stage_db) = model_store::physical::open_archive(stage_archive.path()).unwrap();
        let stage_stored = model_store::physical::load_for_graph(&stage_db).unwrap();
        let fabric = stage_stored.fabric().unwrap();
        let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
        let (graph, _workspace) =
            fabric_verify::generators::build_graph_from_def_with_scope(&fabric, scope).unwrap();
        let producer = stage_stored.disclosures().unwrap();
        let isolated = compose_saved_contracts(&stage_stored).unwrap().unwrap();
        if inherited_unit {
            assert_eq!(fabric.device_rack_placements["near_a/node"].start_u, 1);
            assert_eq!(fabric.device_rack_placements["near_b/node"].start_u, 2);
        }
        assert_eq!(
            isolated.contracts[0].plane_switches[&format!("{a_peer}/leaf")],
            [0]
        );
        assert_eq!(
            isolated.contracts[0].plane_switches[&format!("{b_peer}/leaf")],
            [1]
        );
        let domains = DomainDescriptors::from_fabric(&fabric)
            .with_plane_contracts(isolated.contracts.iter().cloned());
        let expected =
            serde_json::to_value(word_no_bridges(&summarize_no_bridges(&graph, &domains))).unwrap();
        assert_eq!(expected["details"]["fabric_cable_bridges"], 0);
        assert_eq!(expected["details"]["shared_risk_segments"], 0);
        assert_eq!(expected["details"]["endpoint_attachment_cable_bridges"], 2);
        assert_eq!(
            expected["details"]["sample_attachment_bridges"],
            json!([
                format!("a_to_b -> {a_peer}/patch -> near_a/patch"),
                format!("b_to_a -> {b_peer}/patch -> near_b/patch")
            ])
        );

        let (expected_report, _) = with_design_validation(
            DesignCheckInputs {
                fabric: &fabric,
                producer: &producer,
            },
            graph,
            Default::default(),
            |report| report.into_display_report(),
        )
        .unwrap();
        let expected_report = json!(expected_report.checks());
        if inherited_unit {
            let reach = expected_report
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["check_name"] == "verify.CableLengthFeasibility")
                .unwrap();
            assert_eq!(
                reach["details"]["rack_envelope_bounded_cable_count"],
                if enveloped { 6 } else { 0 }
            );
            assert_eq!(
                reach["details"]["unknown_geometry_cable_count"],
                if enveloped { 0 } else { 6 }
            );
        }
        if scoped {
            reject_crossed_scoped_domain_routes(source.path());
        }
        assert_eq!(producer.plane_contracts, isolated.contracts);
        assert_eq!(producer.isolation_findings, isolated.findings);
        let output = tempfile::tempdir().unwrap();
        let archive = output.path().join("routed.graph");
        if inherited_unit {
            let result = computwin()
                .arg("build")
                .arg(&manifest)
                .args(["--require-checked", "-o"])
                .arg(&archive)
                .output()
                .unwrap();
            assert!(result.status.success(), "{}", text(&result));
        } else {
            build(&manifest, &archive);
        }
        source.close().unwrap();
        assert!(!manifest.exists());
        let validate = || {
            computwin()
                .args(["validate", "--format", "json"])
                .arg(&archive)
                .env("COMPUTWIN_YOSYS", "/source-retired/yosys")
                .output()
                .unwrap()
        };
        let replay = validate();
        assert!(
            replay.status.success(),
            "{override_tier}: {}",
            text(&replay)
        );
        let report = json_of(&replay);
        if inherited_unit {
            let checked = computwin()
                .args(["validate", "--require-checked", "--format", "json"])
                .arg(&archive)
                .env("COMPUTWIN_YOSYS", "/source-retired/yosys")
                .output()
                .unwrap();
            assert!(checked.status.success(), "{}", text(&checked));
            let report = json_of(&checked);
            assert_eq!(report["authority"]["evidence_level"], "checked");
            assert_eq!(report["checks"], expected_report);
        }
        if scoped {
            assert_eq!(report["checks"], expected_report);
        }
        let (seal, saved) = common::verified_model(&archive);
        if inherited_unit {
            check_inherited_rack_unit_report(&saved, &archive);
        }
        if scoped {
            let [class] =
                fabric_engine::build::domains::domain_summaries(&saved.model, &saved.model)
                    .unwrap()
                    .try_into()
                    .expect("one compact domain class");
            assert_eq!((class.count, class.members), (2, 1));
            assert_ne!(class.term, saved.model.root);
            assert!(fabric_dev_context::term_certificate::verify_saved_report(&saved).unwrap());
        }
        let bridge = |row: &&Value| row["check_name"] == "graph.no_bridges";
        assert_eq!(saved.checks.iter().find(bridge), Some(&expected));
        assert_eq!(
            report["checks"].as_array().unwrap().iter().find(bridge),
            Some(&expected)
        );
        let walks = isolation_lane_walk_counts()[0];
        let outer = isolation_outer_route_count();
        assert_eq!(
            check_isolation_placed_ranges(|| compose_saved_contracts(&saved)).unwrap(),
            Some(isolated.clone())
        );
        assert_eq!(
            isolation_lane_walk_counts()[0] - walks,
            0,
            "{override_tier}"
        );
        assert_eq!(isolation_outer_route_count() - outer, 2, "{override_tier}");
        let tiers: std::collections::BTreeSet<_> = saved
            .model
            .rows
            .iter()
            .filter(|(key, _)| key.table == fabric_model::normalized::Table::Switches)
            .filter_map(|(_, row)| row["tier"].as_str())
            .collect();
        assert_eq!(tiers.contains("spine"), override_tier, "{tiers:?}");

        if inherited_unit {
            continue;
        }
        let sqlite = archive.join(model_store::MODEL_FILE);
        let db = rusqlite::Connection::open(&sqlite).unwrap();
        assert_eq!(
            db.execute(
                "UPDATE validation SET result=json_set(result,
                 '$.details.sample_attachment_bridges[0]','a_to_b')
                 WHERE json_extract(result,'$.check_name')='graph.no_bridges'",
                [],
            )
            .unwrap(),
            1
        );
        drop(db);
        let forged = model_store::physical::seal(&sqlite).unwrap();
        assert_ne!(forged.model_id, seal.model_id);
        fs::write(
            archive.join("trust/model.sqlite.json"),
            forged.to_json().unwrap(),
        )
        .unwrap();
        model_store::physical::open_sealed(&sqlite, &forged).unwrap();
        let rejected = validate();
        assert!(!rejected.status.success(), "{}", text(&rejected));
        assert!(
            text(&rejected).contains(
                "the stored report row graph.no_bridges differs from the independently recomputed finding"
            ),
            "{}",
            text(&rejected)
        );
    }
}

fn reject_crossed_scoped_domain_routes(source: &Path) {
    use serde_json::json;
    use std::fs;

    let control = tempfile::tempdir().unwrap();
    let path = control.path();
    let manifest = path.join("design.json");
    fs::copy(source.join("design.json"), &manifest).unwrap();
    let original = fs::read_to_string(source.join("design.v")).unwrap();
    let (parts, top) = original.split_once("module design;").unwrap();
    let top = top.replace(
        "    spr_dst_rack far_a(.p(da));\n    spr_dst_rack far_b(.p(db));",
        "    joined_rack far_a(.a(da), .b(db));",
    );
    fs::write(
        path.join("design.v"),
        format!(
            r#"{parts}
(* blackbox, rt_spec="pr.switch.v1" *) module joined_switch(inout wire [3:0] p); endmodule
(* rt_spec="spr.dst_rack.v1" *) module joined_rack(inout wire a, b);
    wire [3:0] network;
    wire left, right;
    joined_switch leaf(.p(network));
    spr_panel pp(.front(a), .back(left));
    spr_panel pp2(.front(b), .back(right));
    spr_patch patch(.a(left), .b(network[0]));
    spr_patch patch2(.a(right), .b(network[1]));
endmodule
module design;{top}"#,
        ),
    )
    .unwrap();
    let stock = common::workspace_root().join("tests/fixtures/verilog/panel-racks/devices.json");
    let stock: Value = serde_json::from_slice(&fs::read(stock).unwrap()).unwrap();
    let switch = stock["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "pr.switch.v1")
        .unwrap();
    let mut devices: Value =
        serde_json::from_slice(&fs::read(source.join("devices.json")).unwrap()).unwrap();
    devices["components"]
        .as_array_mut()
        .unwrap()
        .push(switch.clone());
    fs::write(path.join("devices.json"), devices.to_string()).unwrap();
    let tcl = fs::read_to_string(source.join("constraints.tcl"))
        .unwrap()
        .replace(" far_b 1000 1000", "")
        .replace("{far_a far_b}", "{far_a}")
        .replace("{far_b/leaf}", "{far_a/leaf}")
        .replace(
            "    foreach rack {near_a near_b} {\n        set_property RT_PLANE_FROM_DOMAIN [get_domains $rack:fabric] [get_planes $rack]\n    }",
            "    set_property RT_PLANE_FROM_DOMAIN [get_domains near_a:fabric] [get_planes near_a]\n    set_property RT_PLANE_ELEMENTS [get_cells {far_a/leaf}] [get_planes near_b]",
        );
    fs::write(
        path.join("constraints.tcl"),
        format!("{tcl}\nset_property RT_RACK_U 4 [get_cells {{far_a/pp2}}]\n"),
    )
    .unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let failed = fabric_engine::model_store::physical::build_archive(
        &manifest,
        scratch.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("shorted domains must fail build")
    .downcast::<fabric_engine::model_store::physical::FailedChecks>()
    .unwrap();
    let checks = json!(failed.checks.report.checks());
    let partition = checks
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["check_name"] == "graph.no_partitions")
        .unwrap();
    assert_eq!(
        partition["details"]["scope_alignment"], "short",
        "{partition}"
    );
    assert_eq!(
        partition["details"]["shorts"][0]["domains"],
        json!([
            {"domain": "near_a%3Afabric", "member": "near_a/node/nic0"},
            {"domain": "near_b%3Afabric", "member": "near_b/node/nic0"}
        ])
    );

    let archive = path.join("rejected.graph");
    let rejected = computwin()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&archive)
        .output()
        .unwrap();
    assert!(!rejected.status.success(), "{}", text(&rejected));
    assert!(
        text(&rejected).contains("graph.no_partitions"),
        "{}",
        text(&rejected)
    );
    assert!(!archive
        .join(fabric_engine::model_store::MODEL_FILE)
        .exists());
}

fn check_inherited_rack_unit_report(
    stored: &fabric_engine::model_store::StoredModel,
    archive: &Path,
) {
    use fabric_engine::model_store;
    use fabric_model::normalized::{ChangeKind, Table};
    use serde_json::json;

    let [assignment] = stored.model.context_overrides.as_slice() else {
        panic!("the source must retain its actual placement-context override");
    };
    assert_eq!(assignment.table, Table::DeviceRackPlacements);
    assert_eq!(assignment.kind, ChangeKind::RackU);
    assert_eq!(assignment.pointer, "/start_u");
    assert_eq!(assignment.value, json!(2));
    assert!(fabric_dev_context::term_certificate::verify_saved_report(stored).unwrap());

    let output = tempfile::tempdir().unwrap();
    let sqlite = output.path().join(model_store::MODEL_FILE);
    std::fs::copy(archive.join(model_store::MODEL_FILE), &sqlite).unwrap();
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE fact_override SET value='3' WHERE pointer='/start_u' AND value='2'",
            []
        )
        .unwrap(),
        1
    );
    drop(db);
    let seal = model_store::physical::seal(&sqlite).unwrap();
    let reopened = model_store::read_sealed(&sqlite, &seal).unwrap();
    let error = fabric_dev_context::term_certificate::verify_saved_report(&reopened).unwrap_err();
    assert!(
        format!("{error:#}").contains(
            "saved rack-unit placement for near_b/node differs from its authored assignment"
        ),
        "{error:#}"
    );

    let mut forged_report = stored.clone();
    let bridge = forged_report
        .checks
        .iter_mut()
        .find(|row| row["check_name"] == "graph.no_bridges")
        .unwrap();
    *bridge = serde_json::to_value(fabric_validate::graph::word_no_bridges(
        &fabric_analysis::check_summary::BridgeSummary::NotComputed {
            reason: "the stored physical topology does not yet compose cable and internal-link cut units with endpoint and power-feed evidence".to_owned(),
        },
    )).unwrap();
    assert!(!fabric_dev_context::term_certificate::verify_saved_report(&forged_report).unwrap());
    // Claiming checked evidence forces independent replay of the bridge finding.
    forged_report.evidence_level = "checked".to_owned();
    let error =
        fabric_dev_context::term_certificate::verify_saved_report(&forged_report).unwrap_err();
    assert!(format!("{error:#}").contains(
        "the stored report row graph.no_bridges differs from the independently recomputed finding"
    ), "{error:#}");

    let mut changed_wiring = stored.clone();
    let endpoint_map = changed_wiring
        .model
        .rows
        .iter()
        .find(|(key, row)| {
            key.term == assignment.term && key.table == Table::Nets && row["nets"].get(0).is_some()
        })
        .unwrap()
        .0;
    let override_row = &mut changed_wiring.model.context_overrides[0];
    override_row.table = Table::Nets;
    override_row.key = endpoint_map.key.clone();
    override_row.pointer = "/nets/0".into();
    override_row.kind = ChangeKind::Other;
    override_row.value = json!([]);
    assert!(
        fabric_engine::verilog_isolation::compose_saved_contracts(&changed_wiring)
            .unwrap()
            .is_none()
    );
}

// The explicit pins and failure unit match formal/tla/ExteriorPlaneReachability.tla.
// Left sides carry four terminals and right sides carry two, in each of two domains.
fn exterior_landings(miswired: bool) -> tempfile::TempDir {
    use std::fs;

    let source = tempfile::tempdir().unwrap();
    let library = source.path().join("lib");
    fs::create_dir(&library).unwrap();
    let repo = common::workspace_root();
    fs::copy(
        repo.join("libraries/devices/fabric.v"),
        library.join("fabric.v"),
    )
    .unwrap();
    fs::copy(
        repo.join("specifications/illustrative.json"),
        source.path().join("illustrative.json"),
    )
    .unwrap();
    let hdl = r#"
module pod(inout uplink, inout spare);
    wire [15:0] p;
    wire n, m;
    rt_leaf16 leaf(.p(p));
    assign spare = p[9];
    rt_server s(.uplink(n));
    rt_server t(.uplink(m));
    rt_fiber #(.LENGTH_MM(1000)) first(.a(n),.b(p[0]));
    rt_fiber #(.LENGTH_MM(1000)) second(.a(m),.b(p[1]));
    rt_fiber #(.LENGTH_MM(1000)) shared(.a(p[8]),.b(uplink));
endmodule
module design;
    wire [63:0] all_pins;
    rt_spine16 outside_0(.p(all_pins[0  +: 16]));
    rt_spine16 outside_1(.p(all_pins[16 +: 16]));
    rt_spine16 outside_2(.p(all_pins[32 +: 16]));
    rt_spine16 outside_3(.p(all_pins[48 +: 16]));
    wire [3:0] spares;
    genvar group;
    generate for (group=0; group<4; group=group+1) begin: groups
        pod a(.uplink(all_pins[16*group + 1]), .spare(spares[group]));
        if (group % 2 == 0) begin: extra
            pod b(.uplink(all_pins[16*group + 3]));
        end
    end endgenerate
    rt_fiber #(.LENGTH_MM(1000)) spare(.a(spares[1]), .b(all_pins[29]));
    genvar link;
    generate for (link=0; link<2; link=link+1) begin: bridges
        rt_fiber #(.LENGTH_MM(3000)) transit(.a(all_pins[32*link+15]), .b(all_pins[32*link+31]));
    end endgenerate
endmodule
"#;
    // Move the redundant lead only. All within-domain paths survive the miswire.
    let hdl = if miswired {
        hdl.replace("all_pins[29]", "all_pins[62]")
    } else {
        hdl.to_owned()
    };
    fs::write(source.path().join("design.v"), hdl).unwrap();
    fs::write(
        source.path().join("constraints.tcl"),
        r#"set d [create_network_domain pair_0]
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^groups\[(0|1)\]/(a|extra/b)/[st]/uplink$}] $d
set d [create_network_domain pair_1]
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^groups\[(2|3)\]/(a|extra/b)/[st]/uplink$}] $d
create_plane routed
create_plane observer
set_property RT_PLANE_ELEMENTS [concat [get_cells -regexp {^bridges\[[0-9]+\]/transit$}] [get_cells spare]] [get_planes routed]
current_block pod {
    set_property RT_PLANE_ELEMENTS [concat [get_cells first] [get_cells second] [get_cells shared]] [get_planes routed]
    set_property RT_PLANE_ELEMENTS [get_cells leaf] [get_planes observer]
}
set c [create_contract complete]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
"#,
    )
    .unwrap();
    fs::write(
        source.path().join("design.json"),
        serde_json::json!({
            "format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
            "library_dirs": ["lib"], "specifications": ["illustrative.json"],
            "constraints": ["constraints.tcl"], "parameters": {}, "parameter_domains": {},
            "objectives": []
        })
        .to_string(),
    )
    .unwrap();
    source
}

#[test]
fn exterior_plane_landing_witnesses_survive_source_retirement() {
    use fabric_analysis::{FailureSimulator, RoutingPolicy, RoutingView};
    use fabric_engine::model_store;
    use fabric_graph::FailureSet;
    use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};
    use serde_json::json;
    use std::fs;

    const CUT: &str = "bridges[0]/transit";
    for miswired in [false, true] {
        let source = exterior_landings(miswired);
        let manifest = source.path().join("design.json");
        let project = fabric_verilog::project::Project::load(&manifest).unwrap();
        let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
        let mut frontend = fabric_verilog::elaborate::Elaborator::default();
        frontend.omit_index_copies = true;
        let mut blocks = frontend
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        blocks.order_term_cells().unwrap();
        let authored = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
        let cx = fabric_engine::build::BuildCx::for_compilation(&blocks, &registry)
            .unwrap()
            .with_scoped(&authored);
        let mut lowered = fabric_engine::build::term_lower(&cx).unwrap();
        lowered.root_facts = fabric_engine::build::expand::root_facts(&cx).unwrap();
        let fabric = fabric_engine::build::expand::expand_rows(&lowered).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let disclosures = match model_store::physical::build_archive(
            &manifest,
            scratch.path(),
            Default::default(),
            false,
        ) {
            Ok(built) => {
                assert!(!miswired);
                built.checks.producer
            }
            Err(error) => {
                assert!(miswired);
                error
                    .downcast::<model_store::physical::FailedChecks>()
                    .unwrap()
                    .checks
                    .producer
            }
        };
        let [contract] = disclosures.plane_contracts.as_slice() else {
            panic!("one contract covers both pairs of switches");
        };
        assert_eq!((contract.endpoints, contract.pairs), (12, 66));
        let (graph, _temporary) = common::flat_graph(&fabric);
        let landing = fabric
            .connections
            .iter()
            .find(|route| route.segment_cable_ids.iter().any(|name| name == "spare"))
            .unwrap();
        let expected_landing = if miswired {
            "outside_3/p14"
        } else {
            "outside_1/p13"
        };
        let mut landing_pins = [landing.src_path.as_str(), landing.dst_path.as_str()];
        landing_pins.sort_unstable();
        assert_eq!(landing_pins, ["groups[1]/a/leaf/p9", expected_landing]);
        let transit = fabric
            .connections
            .iter()
            .find(|route| route.segment_cable_ids.iter().any(|name| name == CUT))
            .unwrap();
        let mut transit_pins = [transit.src_path.as_str(), transit.dst_path.as_str()];
        transit_pins.sort_unstable();
        assert_eq!(transit_pins, ["outside_0/p15", "outside_1/p15"]);

        let intact = FailureSet::new();
        let failed = graph.fail_cable_by_name(CUT).unwrap();
        let simulator = FailureSimulator::with_routing(&graph, RoutingPolicy::Any).unwrap();
        assert_eq!(simulator.required_pair_counts(&intact).unwrap(), (30, 30));
        assert_eq!(simulator.required_pair_counts(&failed).unwrap(), (22, 30));
        let route = RoutingView::new(&graph, RoutingPolicy::Any).unwrap();
        let members: Vec<_> = (0..4)
            .flat_map(|side| {
                let pods = if side % 2 == 0 {
                    &["a", "extra/b"][..]
                } else {
                    &["a"][..]
                };
                pods.iter().flat_map(move |pod| {
                    ["s", "t"].map(|node| (side, format!("groups[{side}]/{pod}/{node}/nic0")))
                })
            })
            .map(|(side, path)| (side, graph.vertex_by_path(&path).unwrap().index()))
            .collect();
        assert_eq!(members.len(), 12);
        for (i, &(side, from)) in members.iter().enumerate() {
            let live = route.reachable_from(from, &intact);
            let cut = route.reachable_from(from, &failed);
            for &(other_side, to) in &members[i + 1..] {
                let within = side / 2 == other_side / 2;
                assert_eq!(
                    live.contains(to),
                    within || miswired,
                    "{side}, {other_side}"
                );
                if !miswired {
                    assert_eq!(
                        cut.contains(to),
                        within && (side >= 2 || side == other_side)
                    );
                }
            }
        }

        let (expected, _) = with_design_validation(
            DesignCheckInputs {
                fabric: &fabric,
                producer: &disclosures,
            },
            graph,
            Default::default(),
            |report| report.into_display_report(),
        )
        .unwrap();
        assert_eq!(expected.passed(), !miswired);
        let checks = json!(expected.checks());

        let source_report = computwin()
            .arg("validate")
            .arg(&manifest)
            .args(["--require-checked", "--format", "json"])
            .output()
            .unwrap();
        assert_eq!(
            source_report.status.success(),
            !miswired,
            "{}",
            text(&source_report)
        );
        let report = json_of(&source_report);
        assert_eq!(report["checks"], checks);
        let findings = json!(disclosures.isolation_findings);
        assert_eq!(report["isolation_findings"], findings);

        let output = tempfile::tempdir().unwrap();
        let archive = output.path().join("plane.graph");
        let build = computwin()
            .arg("build")
            .args(["--require-checked", "-o"])
            .arg(&archive)
            .arg(&manifest)
            .output()
            .unwrap();
        assert_eq!(build.status.success(), !miswired, "{}", text(&build));
        let database = archive.join(model_store::MODEL_FILE);
        if miswired {
            let partition = checks
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["check_name"] == "graph.no_partitions")
                .unwrap();
            assert_eq!(partition["details"]["scope_alignment"], "short");
            assert!(
                text(&build).contains("graph.no_partitions"),
                "{}",
                text(&build)
            );
            assert_eq!(
                partition["details"]["shorts"][0]["domains"],
                json!([
                    {"domain": "pair_0", "member": "groups[0]/a/s/nic0"},
                    {"domain": "pair_1", "member": "groups[2]/a/s/nic0"}
                ])
            );
            assert!(!database.exists() && !archive.join(model_store::SEAL_FILE).exists());
            continue;
        }

        let (seal, saved) = common::verified_model(&archive);
        assert!(seal.graph.is_none());
        assert_eq!(report["authority"]["evidence_level"], "checked");
        assert_eq!(saved.disclosures().unwrap(), disclosures);
        let cut = findings
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["element"] == CUT)
            .unwrap();
        assert_eq!(
            cut["sample_pair"],
            json!(["groups[0]/a/s", "groups[1]/a/s"])
        );
        assert_eq!(cut["pairs_affected"], 8);
        assert_eq!(cut["planes_lost"], json!(["routed"]));
        let sealed_bytes = fs::read(&database).unwrap();
        source.close().unwrap();
        assert!(!manifest.exists());
        for input in [&archive, &database] {
            let command = |verb| {
                let mut cmd = computwin();
                cmd.env("COMPUTWIN_YOSYS", "/nonexistent/retired-yosys")
                    .arg(verb)
                    .arg(input);
                cmd
            };
            let saved = command("validate")
                .args(["--require-checked", "--format", "json"])
                .output()
                .unwrap();
            assert!(saved.status.success(), "{}", text(&saved));
            let saved = json_of(&saved);
            assert_eq!(saved["authority"]["evidence_level"], "checked");
            assert_eq!(saved["checks"], checks);
            assert_eq!(saved["isolation_findings"], findings);
            let intact = command("analyze").arg("--reachability").output().unwrap();
            assert!(intact.status.success(), "{}", text(&intact));
            assert!(
                text(&intact).contains("Required in-domain pairs reachable: 30 of 30"),
                "{}",
                text(&intact)
            );
            assert!(text(&intact).contains("between groups[0]/a/s/nic0 and groups[1]/a/s/nic0"));
            let transit = command("trace")
                .args(["--from", "outside_0/p15", "--to", "outside_1/p15"])
                .output()
                .unwrap();
            assert!(transit.status.success(), "{}", text(&transit));
            assert!(
                text(&transit).contains(&format!("outside_0/p15 -> outside_1/p15  cable={CUT} ")),
                "{}",
                text(&transit)
            );
            let impact = command("simulate")
                .args(["--fail-cable", CUT])
                .output()
                .unwrap();
            assert!(impact.status.success(), "{}", text(&impact));
            let impact = text(&impact);
            assert!(
                impact.contains("Lost required in-domain pairs (routing: any): 8\n"),
                "{impact}"
            );
            assert!(
                impact.lines().any(|line| line.trim() == format!(
                    "Plane contract complete: {CUT} is a single point of failure: pairs that lose a plane: 8, pairs left below min_planes 1: 8, most planes lost by one pair: 1."
                )),
                "{impact}"
            );
        }
        assert_eq!(fs::read(&database).unwrap(), sealed_bytes);
    }
}
