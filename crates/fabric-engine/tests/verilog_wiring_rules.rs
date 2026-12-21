#![cfg(feature = "verilog")]
//! RT-ARCH-812 finding 9: wiring rules check the built port pairing of two tiers against a stated
//! pattern. Fixture: the dual-rail Clos (`examples/designs/dual-rail-clos`), whose leaf L port
//! `up[p]` must reach spine p `down[L]` of the plane's row, with CROSSED=1 swapping one trunk leg
//! of each plane and OPEN=1 leaving one leg unconnected. Every assertion names facts (ports,
//! counts, kinds); nothing compares saved output.
use crate::phys::{self, PhysicalTestBuild};
use fabric_engine::model_store::{physical, MODEL_FILE};
use fabric_engine::verilog_hops::HopConstraints;
use fabric_engine::verilog_wiring::{judge_rules, Evaluator, WiringHopCapture};
use fabric_model::isolation::{IsolationFinding, IsolationFindingKind, IsolationSeverity};
use fabric_model::optical::ConstraintMode;
use fabric_verilog::constraints::ConstraintSet;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn example(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(name)
}

fn compile_path(path: &Path) -> anyhow::Result<PhysicalTestBuild> {
    phys::build(path)
}

fn compile(manifest: &str) -> anyhow::Result<PhysicalTestBuild> {
    compile_path(&example("dual-rail-clos").join(manifest))
}

fn compile_ok(manifest: &str) -> PhysicalTestBuild {
    compile(manifest).unwrap_or_else(|error| panic!("{manifest}: {error:#}"))
}

fn rejection(manifest: &str) -> String {
    match compile(manifest) {
        Ok(_) => panic!("{manifest} must be rejected"),
        Err(error) => format!("{error:#}"),
    }
}

/// A scratch copy of the fixture with its own constraints: `constraints.tcl` (planes as domains)
/// then `extra.tcl`, which holds `tcl`.
fn variant(tcl: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(example("dual-rail-clos")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, dir.path().join(path.file_name().unwrap())).unwrap();
        }
    }
    std::fs::write(dir.path().join("extra.tcl"), tcl).unwrap();
    let manifest = dir.path().join("variant.json");
    let mut value: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("design.json")).unwrap()).unwrap();
    value["constraints"] = serde_json::json!(["constraints.tcl", "extra.tcl"]);
    std::fs::write(&manifest, value.to_string()).unwrap();
    (dir, manifest)
}

fn variant_error(tcl: &str) -> String {
    let (_dir, manifest) = variant(tcl);
    match compile_path(&manifest) {
        Ok(_) => panic!("must be rejected:\n{tcl}"),
        Err(error) => format!("{error:#}"),
    }
}

fn wiring(findings: &[IsolationFinding]) -> Vec<&IsolationFinding> {
    findings.iter().filter(|f| f.kind.is_wiring()).collect()
}

fn wiring_inputs(compiled: &PhysicalTestBuild) -> (ConstraintSet, HopConstraints) {
    let report = compiled
        .producer_fact("hop_constraints")
        .expect("wiring hop capture");
    let capture: WiringHopCapture =
        serde_json::from_value(report["wiring_rules"][0]["fact"].clone()).unwrap();
    let mut constraints = compiled.constraints();
    constraints.wiring_rules = capture.rules;
    constraints.obligations = capture.clauses;
    let hop = HopConstraints {
        pins: capture.pins,
        ..Default::default()
    };
    (constraints, hop)
}

const LEAF0_A_UP0: &str = "hall/rows[0]/row/leaf_racks[0]/rack/leaf_a/p8";
const LEAF0_B_UP0: &str = "hall/rows[0]/row/leaf_racks[0]/rack/leaf_b/p8";
const ROW0_SPINE0_PORT0: &str = "hall/rows[0]/row/spine_rack/spines[0]/spine/p0";
const ROW1_SPINE0_PORT0: &str = "hall/rows[1]/row/spine_rack/spines[0]/spine/p0";

/// Leaf 0 of the first row against its eight spines: a small pattern to vary.
const LEAF0_PINS: &str = r#"
set from [get_pins -regexp {^hall/rows\[0\]/row/leaf_racks\[0\]/rack/leaf_a/up\[[0-7]\]$}]
set to [get_pins -regexp {^hall/rows\[0\]/row/spine_rack/spines\[[0-7]\]/spine/down\[0\]$}]
set rule [create_wiring_rule leaf0]
set_property RT_WIRING_FROM $from $rule
set_property RT_WIRING_TO $to $rule
"#;

fn leaf0_rule(more: &str) -> String {
    format!("{LEAF0_PINS}{more}\n")
}

#[test]
fn a_straight_dual_rail_clos_passes_its_wiring_rules_with_and_without_a_contract() {
    for manifest in ["design-wired.json", "design-wired-contract.json"] {
        let compiled = compile_ok(manifest);
        assert!(
            compiled.isolation_constraints().findings.is_empty(),
            "{manifest}"
        );
        let (constraints, hop) = wiring_inputs(&compiled);
        assert_eq!(constraints.wiring_rules.len(), 2, "{manifest}");
        let outcomes = judge_rules(
            &compiled.components,
            &constraints,
            &compiled.fabric,
            &hop,
            Evaluator::Exact,
        )
        .unwrap();
        // One rule per rail, each visiting the 64 leaf up ports of its plane.
        assert_eq!(outcomes.len(), 2, "{manifest}");
        for outcome in &outcomes {
            assert_eq!(outcome.ports_checked, 64, "{manifest} {}", outcome.rule);
            assert!(outcome.findings.is_empty(), "{manifest} {}", outcome.rule);
            assert_eq!(outcome.severity, IsolationSeverity::Error);
        }
    }
}

/// Before the wiring rules, a crossed leg built without any contract, so the miswire went
/// unreported; this is the state the rules fix.
#[test]
fn a_crossed_leg_builds_when_nothing_judges_its_wiring() {
    let (_dir, manifest) = variant("");
    let compiled = compile_path(&manifest).unwrap();
    assert!(compiled.isolation_constraints().findings.is_empty());
    let (crossed_dir, crossed) = variant_crossed("");
    // With plane_a and plane_b merged into one reachability domain and no contract or wiring rule,
    // reachability alone accepts the crossed leg into a sealed archive with zero findings.
    let tcl_path = crossed_dir.path().join("constraints.tcl");
    let single_domain = std::fs::read_to_string(&tcl_path)
        .unwrap()
        .replace(
            "create_network_domain plane_$plane\n    set_property RT_REACHABILITY_TERMINALS $members [get_domains plane_$plane]",
            "if {$plane eq \"a\"} { set all_members $members } else { lappend all_members {*}$members; create_network_domain all_nodes; set_property RT_REACHABILITY_TERMINALS $all_members [get_domains all_nodes] }",
        );
    std::fs::write(&tcl_path, single_domain).unwrap();
    let crossed_built = compile_path(&crossed).expect("reachability alone accepts the crossed leg");
    assert!(crossed_built.isolation_constraints().findings.is_empty());
}

fn variant_crossed(tcl: &str) -> (tempfile::TempDir, PathBuf) {
    let (dir, manifest) = variant(tcl);
    let mut value: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    value["parameters"]["CROSSED"] = serde_json::json!(1);
    std::fs::write(&manifest, value.to_string()).unwrap();
    (dir, manifest)
}

#[test]
fn a_crossed_trunk_leg_is_a_wiring_mismatch_even_with_no_plane_contract_loaded() {
    let message = rejection("design-wired-crossed.json");
    assert!(message.contains("wiring rule trunks_a"), "{message}");
    assert!(message.contains("wiring_mismatch"), "{message}");
    // The crossed leg's leaf port, the spine port the pattern wants and the one it has.
    assert!(
        message.contains(&format!(
            "from port {LEAF0_A_UP0} (device 0, port 0) should reach {ROW0_SPINE0_PORT0} \
             but is wired to {ROW1_SPINE0_PORT0}"
        )),
        "{message}"
    );
    // Only the crossed leg: the other 63 ports of the rail are straight.
    assert_eq!(message.matches("wiring_mismatch").count(), 1, "{message}");
    assert!(!message.contains("plane contract"), "{message}");
}

#[test]
fn at_warning_a_crossed_leg_passes_and_lists_the_same_facts() {
    let entry = example("dual-rail-clos").join("design-wired-crossed-warning.json");
    let compiled = compile_path(&entry).unwrap();
    let isolation = compiled.isolation_constraints();
    let findings = &isolation.findings;
    let wired = wiring(findings);
    assert_eq!(wired.len(), 2, "one crossed leg per rail: {wired:?}");
    let a = wired.iter().find(|f| f.contract == "trunks_a").unwrap();
    assert_eq!(a.kind, IsolationFindingKind::WiringMismatch);
    assert_eq!(a.severity, IsolationSeverity::Warning);
    assert!(a.planes.is_empty());
    assert_eq!(a.from_port.as_deref(), Some(LEAF0_A_UP0));
    assert_eq!(a.expected_port.as_deref(), Some(ROW0_SPINE0_PORT0));
    assert_eq!(a.actual_port.as_deref(), Some(ROW1_SPINE0_PORT0));
    assert!(a.message.starts_with("wiring_mismatch: "), "{}", a.message);
    let b = wired.iter().find(|f| f.contract == "trunks_b").unwrap();
    assert_eq!(b.from_port.as_deref(), Some(LEAF0_B_UP0));
    assert_eq!(b.expected_port.as_deref(), Some(ROW1_SPINE0_PORT0));
    assert_eq!(b.actual_port.as_deref(), Some(ROW0_SPINE0_PORT0));
    // The contract's shared spine is still listed beside them.
    assert!(findings
        .iter()
        .any(|f| f.kind == IsolationFindingKind::SharedElement));
    let lines = fabric_model::isolation::lines(findings);
    assert!(lines.iter().any(|line| line.starts_with(&format!(
        "  ⚠ wiring rule trunks_a: wiring_mismatch: from port {LEAF0_A_UP0}"
    ))));
    // The findings persist and are recomputed on reload; a tampered list is rejected.
    let (reloaded, _) = compiled.reopen().unwrap();
    let recomputed = fabric_engine::verilog_isolation::compose_saved_contracts(&reloaded)
        .unwrap()
        .expect("saved contracts and wiring rules replay");
    assert_eq!(&recomputed.findings, findings);

    let copy = compiled.clone_archive();
    {
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let raw: String = db
            .query_row(
                "SELECT result FROM assessment WHERE name = 'isolation_constraints'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let mut tampered: Value = serde_json::from_str(&raw).unwrap();
        let list = tampered["findings"].as_array_mut().unwrap();
        let at = list
            .iter()
            .position(|f| f["kind"] == "wiring_mismatch")
            .unwrap();
        list.remove(at);
        db.execute(
            "UPDATE assessment SET result = ?1 WHERE name = 'isolation_constraints'",
            [tampered.to_string()],
        )
        .unwrap();
    }
    assert!(physical::open_archive(copy.path()).is_err());
    let forged_seal = phys::reseal(copy.path());
    let (_, tampered_db) = physical::open_archive(copy.path()).unwrap();
    let tampered_stored = physical::load_for_graph(&tampered_db);
    assert!(
        tampered_stored.is_err()
            || fabric_engine::verilog_isolation::compose_saved_contracts(&tampered_stored.unwrap())
                .is_err()
            || {
                let replay = tempfile::tempdir().unwrap();
                physical::rebuild_matching(
                    &entry,
                    replay.path(),
                    ConstraintMode::Strict,
                    &forged_seal,
                )
                .is_err()
            }
    );
}

#[test]
fn the_check_compares_switch_ports_end_to_end_never_the_trunks_own_lane_ports() {
    let compiled = compile_ok("design-wired-crossed-warning.json");
    // The leaf port reaches its spine over a passive 8-leg trunk assembly: the connection is
    // already end to end between two switch ports, the trunk's own ports are not its ends.
    let link = compiled
        .fabric
        .connections
        .iter()
        .find(|c| c.src_path == LEAF0_A_UP0 || c.dst_path == LEAF0_A_UP0)
        .unwrap();
    assert_eq!(link.segment_cable_ids, ["hall/planes[0]/trunks[0]/trunk"]);
    assert!(compiled
        .fabric
        .cable_assemblies
        .iter()
        .any(|a| a.id == "hall/planes[0]/trunks[0]/trunk"));
    let switches: BTreeSet<&str> = compiled
        .fabric
        .switches
        .iter()
        .chain(compiled.fabric.groups.iter().flat_map(|g| &g.switches))
        .flat_map(|s| s.ports.iter().map(|p| p.path.as_str()))
        .collect();
    let isolation = compiled.isolation_constraints();
    let wired: Vec<_> = wiring(&isolation.findings);
    assert!(!wired.is_empty());
    for finding in wired {
        for port in [
            finding.from_port.as_deref(),
            finding.expected_port.as_deref(),
            finding.actual_port.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            assert!(switches.contains(port), "{port} is not a switch port");
            assert!(
                !port.starts_with("hall/planes["),
                "{port} is a port of the passive trunk"
            );
        }
    }
    // A rule that names the passive part's own ports is refused, with the reason.
    let message = variant_error(
        r#"
set rule [create_wiring_rule on_the_trunk]
set_property RT_WIRING_FROM [get_pins -regexp {^hall/planes\[0\]/trunks\[0\]/trunk/a\[[0-7]\]$}] $rule
set_property RT_WIRING_TO [get_pins -regexp {^hall/planes\[0\]/trunks\[0\]/trunk/b\[[0-7]\]$}] $rule
set_property RT_WIRING_PATTERN one_to_one $rule
"#,
    );
    assert!(message.contains("on_the_trunk"), "{message}");
    assert!(
        message.contains("not a port of a switch or computer"),
        "{message}"
    );
}

#[test]
fn a_missing_link_is_wiring_missing() {
    let message = rejection("design-wired-open.json");
    assert!(message.contains("wiring_missing"), "{message}");
    assert!(
        message.contains(&format!(
            "from port {LEAF0_A_UP0} (device 0, port 0) should reach {ROW0_SPINE0_PORT0} but \
             has no link"
        )),
        "{message}"
    );
    assert_eq!(message.matches("wiring_missing").count(), 1, "{message}");
    assert!(!message.contains("wiring_mismatch"), "{message}");
    // At warning the finding is listed with its structured facts.
    let (_dir, manifest) = variant_open_warning();
    let compiled = compile_path(&manifest).unwrap();
    let isolation = compiled.isolation_constraints();
    let missing = wiring(&isolation.findings);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].kind, IsolationFindingKind::WiringMissing);
    assert_eq!(missing[0].from_port.as_deref(), Some(LEAF0_A_UP0));
    assert_eq!(missing[0].expected_port.as_deref(), Some(ROW0_SPINE0_PORT0));
    assert_eq!(missing[0].actual_port, None);
}

fn variant_open_warning() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(example("dual-rail-clos")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, dir.path().join(path.file_name().unwrap())).unwrap();
        }
    }
    let manifest = dir.path().join("design-wired-open.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    value["constraints"] = serde_json::json!([
        "constraints.tcl",
        "constraints-wiring.tcl",
        "constraints-wiring-warning.tcl"
    ]);
    std::fs::write(&manifest, value.to_string()).unwrap();
    (dir, manifest)
}

#[test]
fn small_patterns_one_to_one_explicit_and_a_permutation_map() {
    // Leaf 0's up[i] reaches spine i port 0: identity passes.
    let (_dir, manifest) = variant(&leaf0_rule(
        "set_property RT_WIRING_PATTERN one_to_one $rule",
    ));
    compile_path(&manifest).unwrap();
    // A rotated permutation is wrong for all 8 ports and says so for each.
    let (_dir, manifest) = variant(&leaf0_rule(
        "set_property RT_WIRING_PATTERN one_to_one $rule\nset_property RT_WIRING_MAP {(i + 1) % n} $rule\nset_property RT_WIRING_SEVERITY warning $rule",
    ));
    let compiled = compile_path(&manifest).unwrap();
    let isolation = compiled.isolation_constraints();
    let findings = wiring(&isolation.findings);
    assert_eq!(findings.len(), 8);
    let first = findings
        .iter()
        .find(|f| f.from_port.as_deref() == Some(LEAF0_A_UP0))
        .unwrap();
    assert_eq!(
        first.expected_port.as_deref(),
        Some("hall/rows[0]/row/spine_rack/spines[1]/spine/p0")
    );
    assert_eq!(first.actual_port.as_deref(), Some(ROW0_SPINE0_PORT0));
    // Explicit pairs: two ports, right and swapped.
    let right = "[list $up $s0] [list $up1 $s1]";
    let swapped = "[list $up $s1] [list $up1 $s0]";
    let script = |pairs: &str| {
        format!(
            r#"
set up [get_pins {{hall/rows[0]/row/leaf_racks[0]/rack/leaf_a/up[0]}}]
set up1 [get_pins {{hall/rows[0]/row/leaf_racks[0]/rack/leaf_a/up[1]}}]
set s0 [get_pins {{hall/rows[0]/row/spine_rack/spines[0]/spine/down[0]}}]
set s1 [get_pins {{hall/rows[0]/row/spine_rack/spines[1]/spine/down[0]}}]
set rule [create_wiring_rule pairs]
set_property RT_WIRING_FROM [list {{*}}$up {{*}}$up1] $rule
set_property RT_WIRING_TO [list {{*}}$s0 {{*}}$s1] $rule
set_property RT_WIRING_PATTERN explicit $rule
set_property RT_WIRING_PAIRS [concat {pairs}] $rule
"#
        )
    };
    let (_dir, manifest) = variant(&script(right));
    compile_path(&manifest).unwrap();
    let (_dir, manifest) = variant(&script(swapped));
    let message = format!("{:#}", compile_path(&manifest).err().unwrap());
    assert_eq!(message.matches("wiring_mismatch").count(), 2, "{message}");
    assert!(
        message.contains(&format!(
            "from port {LEAF0_A_UP0} (device 0, port 0) should reach \
             hall/rows[0]/row/spine_rack/spines[1]/spine/p0 but is wired to {ROW0_SPINE0_PORT0}"
        )),
        "{message}"
    );
}

#[test]
fn authoring_errors_are_rejected_with_clear_messages() {
    let message = variant_error(&leaf0_rule("set_property RT_WIRING_PATTERN bogus $rule"));
    assert!(
        message.contains("\"bogus\" is not one of full_bipartite, one_to_one, explicit"),
        "{message}"
    );
    // one_to_one over sets of 8 and 7 ports.
    let message = variant_error(
        r#"
set rule [create_wiring_rule uneven]
set_property RT_WIRING_FROM [get_pins -regexp {^hall/rows\[0\]/row/leaf_racks\[0\]/rack/leaf_a/up\[[0-7]\]$}] $rule
set_property RT_WIRING_TO [get_pins -regexp {^hall/rows\[0\]/row/spine_rack/spines\[[0-6]\]/spine/down\[0\]$}] $rule
set_property RT_WIRING_PATTERN one_to_one $rule
"#,
    );
    assert!(
        message.contains("RT_WIRING_FROM has 8 ports but RT_WIRING_TO has 7"),
        "{message}"
    );
    let message = variant_error(&leaf0_rule(
        "set_property RT_WIRING_PATTERN one_to_one $rule\nset_property RT_WIRING_MAP {i + q} $rule",
    ));
    assert!(message.contains("unknown index \"q\""), "{message}");
    assert!(message.contains("the indices here are i, n"), "{message}");
    let message = variant_error(&leaf0_rule(
        "set_property RT_WIRING_PATTERN one_to_one $rule\nset_property RT_WIRING_MAP {i / 0} $rule",
    ));
    assert!(message.contains("division by zero"), "{message}");
    let message = variant_error(&leaf0_rule(
        "set_property RT_WIRING_PATTERN one_to_one $rule\nset_property RT_WIRING_MAP {i + 1} $rule",
    ));
    assert!(
        message.contains("outside the 8 RT_WIRING_TO ports"),
        "{message}"
    );
    let message = variant_error(&leaf0_rule(
        "set_property RT_WIRING_PATTERN one_to_one $rule\nset_property RT_WIRING_MAP {i % 4} $rule",
    ));
    assert!(message.contains("not a permutation"), "{message}");
    // full_bipartite names its own indices, so `i` is unknown there.
    let message = variant_error(&leaf0_rule(
        "set_property RT_WIRING_PATTERN full_bipartite $rule\nset_property RT_WIRING_MAP {i; d} $rule",
    ));
    assert!(message.contains("unknown index \"i\""), "{message}");
    assert!(message.contains("d, p, nd, np"), "{message}");
    let message = variant_error(&leaf0_rule(
        "set_property RT_WIRING_PATTERN full_bipartite $rule\nset_property RT_WIRING_MAP {p} $rule",
    ));
    assert!(
        message.contains("takes two RT_WIRING_MAP expressions"),
        "{message}"
    );
    let message = variant_error(&leaf0_rule("set_property RT_WIRING_PATTERN explicit $rule"));
    assert!(message.contains("requires RT_WIRING_PAIRS"), "{message}");
    let message = variant_error(
        r#"
set rule [create_wiring_rule incomplete]
set_property RT_WIRING_PATTERN one_to_one $rule
"#,
    );
    assert!(message.contains("requires RT_WIRING_FROM"), "{message}");
    let message = variant_error(&leaf0_rule(
        "set_property RT_WIRING_PATTERN one_to_one $rule\nset_property RT_WIRING_SEVERITY fatal $rule",
    ));
    assert!(
        message.contains("must be \"error\" or \"warning\""),
        "{message}"
    );
}

/// Wrong evaluators are noticed: with every mapped index one too large, the straight design no
/// longer passes its rules (the test above asserts it does with the exact evaluator).
#[test]
fn an_off_by_one_evaluator_fails_the_straight_designs_checks() {
    let compiled = compile_ok("design-wired.json");
    let (constraints, hop) = wiring_inputs(&compiled);
    let run = |evaluator| {
        judge_rules(
            &compiled.components,
            &constraints,
            &compiled.fabric,
            &hop,
            evaluator,
        )
    };
    let exact = run(Evaluator::Exact).unwrap();
    assert!(exact.iter().all(|o| o.findings.is_empty()));
    // The mutant maps the last port past the end of the spine set: an authoring error, not a
    // pass.
    let mutant = run(Evaluator::OffByOne);
    assert!(
        mutant.is_err()
            || mutant
                .as_ref()
                .unwrap()
                .iter()
                .any(|o| !o.findings.is_empty()),
        "the mutant evaluator must not pass"
    );
    // Same for a one-to-one permutation on leaf 0.
    let (_dir, manifest) = variant(&leaf0_rule(
        "set_property RT_WIRING_PATTERN one_to_one $rule",
    ));
    let small = compile_path(&manifest).unwrap();
    let (small_constraints, small_hop) = wiring_inputs(&small);
    let judged = |evaluator| {
        judge_rules(
            &small.components,
            &small_constraints,
            &small.fabric,
            &small_hop,
            evaluator,
        )
    };
    assert!(judged(Evaluator::Exact)
        .unwrap()
        .iter()
        .all(|o| o.findings.is_empty()));
    let mutant = judged(Evaluator::OffByOne);
    assert!(
        mutant.is_err()
            || mutant
                .as_ref()
                .unwrap()
                .iter()
                .any(|o| !o.findings.is_empty())
    );
}
