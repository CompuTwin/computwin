#![cfg(feature = "verilog")]
//! RT-ARCH-742 slice A: planes, plane contracts, the sharing check and the closure rule, over the
//! dual-rail Clos fixture (F1, `examples/designs/dual-rail-clos`) and the striped plane fixture
//! (F2, `examples/designs/striped-planes`). Every assertion names the facts (elements, planes,
//! counts) the design says must be found; nothing compares saved output.
use crate::phys::{self, PhysicalTestBuild};
use fabric_engine::verilog_isolation::{analyze_contracts, ClosureRule};
use fabric_model::isolation::{IsolationFinding, IsolationFindingKind, IsolationSeverity};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn example(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(name)
}

fn compile(name: &str, manifest: &str) -> anyhow::Result<PhysicalTestBuild> {
    phys::build(&example(name).join(manifest))
}

fn compile_ok(name: &str, manifest: &str) -> PhysicalTestBuild {
    compile(name, manifest).unwrap_or_else(|error| panic!("{name}/{manifest}: {error:#}"))
}

fn rejection(name: &str, manifest: &str) -> String {
    match compile(name, manifest) {
        Ok(_) => panic!("{name}/{manifest} must be rejected"),
        Err(error) => format!("{error:#}"),
    }
}

/// A scratch copy of an example directory, for variants that append a few Tcl lines.
fn copy_of(name: &str) -> tempfile::TempDir {
    copy_project(&example(name))
}

fn copy_project(source: &Path) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, dir.path().join(path.file_name().unwrap())).unwrap();
        }
    }
    dir
}

fn append(dir: &tempfile::TempDir, file: &str, lines: &str) {
    let path = dir.path().join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, format!("{text}\n{lines}\n")).unwrap();
}

fn of_kind(findings: &[IsolationFinding], kind: IsolationFindingKind) -> Vec<&IsolationFinding> {
    findings.iter().filter(|f| f.kind == kind).collect()
}

fn analysis(
    compiled: &PhysicalTestBuild,
    rule: ClosureRule,
) -> Vec<fabric_engine::verilog_isolation::ContractAnalysis> {
    let constraints = compiled
        .stored
        .constraint_declarations()
        .unwrap()
        .expect("retained contract declarations");
    analyze_contracts(&compiled.components, &constraints, &compiled.fabric, rule).unwrap()
}

const ROW1_SPINE0: &str = "hall/rows[1]/row/spine_rack/spines[0]/spine";
const ROW0_SPINE0: &str = "hall/rows[0]/row/spine_rack/spines[0]/spine";

#[test]
fn dual_rail_clos_passes_with_and_without_the_management_host() {
    for (manifest, management) in [("design-no-management.json", false), ("design.json", true)] {
        let compiled = compile_ok("dual-rail-clos", manifest);
        assert!(
            compiled.isolation_constraints().findings.is_empty(),
            "{manifest}"
        );
        assert_eq!(compiled.fabric.cable_assemblies.len(), 16, "16 trunks");
        let analyses = analysis(&compiled, ClosureRule::Claim);
        assert_eq!(analyses.len(), 1);
        let contract = &analyses[0];
        assert_eq!(contract.contract, "dual_rail");
        assert!(
            contract.findings.is_empty(),
            "{manifest}: {:?}",
            contract.findings
        );
        // Each rail owns its 8 leaves and the 8 spines of its row, its 8 trunks and their 64
        // lanes, its 64 tray leads and (with the host) the management lead.
        let count = |plane: &str, kind: &str| {
            contract.plane_elements[plane]
                .iter()
                .filter(|(k, _)| k == kind)
                .count()
        };
        for plane in ["rail_a", "rail_b"] {
            assert_eq!(count(plane, "switch"), 16, "{manifest} {plane}");
            assert_eq!(count(plane, "crossbar"), 16, "{manifest} {plane}");
            assert_eq!(count(plane, "assembly"), 8, "{manifest} {plane}");
            assert_eq!(count(plane, "lane"), 64, "{manifest} {plane}");
            assert_eq!(
                count(plane, "cable"),
                if management { 65 } else { 64 },
                "{manifest} {plane}"
            );
        }
        // The planes share nothing: the union is the sum.
        let union: BTreeSet<_> = contract.plane_elements.values().flatten().collect();
        let total: usize = contract.plane_elements.values().map(BTreeSet::len).sum();
        assert_eq!(union.len(), total);
        // The host lands on spine 0 of each row, and that spine is in its plane without the
        // contract naming it.
        let landing = |spine: &str| {
            compiled.fabric.connections.iter().any(|c| {
                [&c.src_path, &c.dst_path]
                    .iter()
                    .any(|p| p.starts_with("services/host/"))
                    && [&c.src_path, &c.dst_path]
                        .iter()
                        .any(|p| p.starts_with(spine))
            })
        };
        assert_eq!(landing(ROW0_SPINE0), management);
        assert_eq!(landing(ROW1_SPINE0), management);
        assert!(contract.plane_elements["rail_a"].contains(&("switch".into(), ROW0_SPINE0.into())));
        assert!(contract.plane_elements["rail_b"].contains(&("switch".into(), ROW1_SPINE0.into())));
    }
    // The contract file lists no leaf, spine or cable.
    let text = std::fs::read_to_string(example("dual-rail-clos").join("constraints-contract.tcl"))
        .unwrap();
    for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
        for word in ["spine", "leaf", "get_cells", "get_cables", "get_lanes"] {
            assert!(!line.contains(word), "{line}");
        }
    }
}

#[test]
fn crossed_trunk_fails_with_the_shared_spine_and_the_crossing_leg() {
    let error = rejection("dual-rail-clos", "design-crossed.json");
    assert!(error.contains("plane contract dual_rail"), "{error}");
    // The spine the crossed leg lands on is reached from both rails, and the leg is named.
    assert!(
        error.contains(&format!("switch {ROW1_SPINE0} is in planes rail_a, rail_b")),
        "{error}"
    );
    let leg = "hall/rows[0]/row/leaf_racks[0]/rack/leaf_a/p8 - hall/rows[1]/row/spine_rack/spines[0]/spine/p0";
    assert!(
        error.contains(&format!(
            "link {leg} over hall/planes[0]/trunks[0]/trunk joins planes rail_a and rail_b"
        )),
        "{error}"
    );
}

#[test]
fn crossed_trunk_passes_listing_the_same_facts_at_warning_severity() {
    let compiled = compile_ok("dual-rail-clos", "design-crossed-warning.json");
    let iso = compiled.isolation_constraints();
    let findings = &iso.findings;
    assert!(findings
        .iter()
        .all(|f| f.severity == IsolationSeverity::Warning && f.contract == "dual_rail"));
    let shared = of_kind(findings, IsolationFindingKind::SharedElement);
    let spines: BTreeSet<_> = shared.iter().map(|f| f.element.clone().unwrap()).collect();
    assert_eq!(
        spines,
        [ROW0_SPINE0, ROW1_SPINE0]
            .into_iter()
            .map(String::from)
            .collect(),
        "the two spines a swapped leg lands on"
    );
    for finding in &shared {
        assert_eq!(finding.element_kind.as_deref(), Some("switch"));
        assert_eq!(finding.planes, ["rail_a", "rail_b"]);
        assert_eq!(finding.via.len(), 1, "one crossed leg pulls each spine in");
    }
    let crossing = of_kind(findings, IsolationFindingKind::CrossingLink);
    assert_eq!(crossing.len(), 2, "the two swapped legs");
    let a_leg = crossing
        .iter()
        .find(|f| f.assembly == ["hall/planes[0]/trunks[0]/trunk"])
        .unwrap();
    assert_eq!(a_leg.planes, ["rail_a", "rail_b"]);
    assert_eq!(
        a_leg.ports,
        [
            "hall/rows[0]/row/leaf_racks[0]/rack/leaf_a/p8",
            "hall/rows[1]/row/spine_rack/spines[0]/spine/p0"
        ]
    );
    assert_eq!(findings.len(), 4, "{findings:#?}");
    // The error-severity run reports exactly these facts.
    let error = rejection("dual-rail-clos", "design-crossed.json");
    for finding in findings {
        assert!(
            error.contains(&finding.message),
            "{}: {error}",
            finding.message
        );
    }
    // The model persists them and recomputes them on reload.
    let (reloaded, _flat) = compiled.reopen().unwrap();
    let recomputed = fabric_engine::verilog_isolation::compose_saved_contracts(&reloaded)
        .unwrap()
        .unwrap();
    assert_eq!(&recomputed.findings, findings);
}

/// Mutation: a plane that no longer claims the switch at a link's far end cannot see the crossed
/// trunk. The production rule finds it; the mutant finds nothing, so a regression to the mutant
/// fails the crossed-trunk tests above and this one.
#[test]
fn without_the_closure_rule_the_crossed_trunk_passes_wrongly() {
    let compiled = compile_ok("dual-rail-clos", "design-crossed-warning.json");
    let production = analysis(&compiled, ClosureRule::Claim);
    assert_eq!(production[0].findings.len(), 4);
    let mutant = analysis(&compiled, ClosureRule::Skip);
    assert!(
        mutant[0].findings.is_empty(),
        "dropping the closure rule must make the crossed trunk pass: {:?}",
        mutant[0].findings
    );
    // The clean design passes under both: the closure rule adds no finding by itself.
    let clean = compile_ok("dual-rail-clos", "design.json");
    assert!(analysis(&clean, ClosureRule::Claim)[0].findings.is_empty());
    assert!(analysis(&clean, ClosureRule::Skip)[0].findings.is_empty());
}

#[test]
fn striped_planes_are_disjoint_at_lane_level() {
    let compiled = compile_ok("striped-planes", "design.json");
    let analyses = analysis(&compiled, ClosureRule::Claim);
    let contract = &analyses[0];
    assert!(contract.findings.is_empty(), "{:?}", contract.findings);
    assert_eq!(contract.plane_elements.len(), 8);
    for (index, (plane, elements)) in contract.plane_elements.iter().enumerate() {
        assert_eq!(plane, &format!("stripe{index}"));
        let lanes: BTreeSet<_> = elements
            .iter()
            .filter(|(k, _)| k == "lane")
            .map(|(_, id)| id.clone())
            .collect();
        // Lane i of each of the 8 endpoint breakouts: the lane is named by its endpoint port.
        let expected: BTreeSet<_> = (0..8)
            .map(|node| format!("nodes[{node}]/node/nic{index}"))
            .collect();
        assert_eq!(lanes, expected, "{plane}");
        assert!(elements.contains(&(
            "switch".into(),
            format!("separate/planes[{index}]/rack/switch")
        )));
    }
}

#[test]
fn two_stripes_on_the_same_lane_fail_naming_the_lane() {
    let error = rejection("striped-planes", "design-duplicate-lane.json");
    assert!(
        error.contains("lane nodes[0]/node/nic0 is in planes stripe0, stripe1 (lane of assembly nodes[0]/breakout)"),
        "{error}"
    );
    assert!(
        error.contains("switch separate/planes[0]/rack/switch is in planes stripe0, stripe1"),
        "{error}"
    );
}

#[test]
fn a_lane_wired_to_the_wrong_plane_shares_that_planes_switch() {
    let error = rejection("striped-planes", "design-swapped-lanes.json");
    // Lanes 1 and 2 of endpoint 0 trade switches: each switch is now in two stripes, and the
    // links that do it are named by their endpoint ports.
    for switch in [
        "separate/planes[1]/rack/switch",
        "separate/planes[2]/rack/switch",
    ] {
        assert!(
            error.contains(&format!("switch {switch} is in planes stripe1, stripe2")),
            "{error}"
        );
    }
    assert!(error.contains("link nodes[0]/node/nic1 - separate/planes[2]/rack/switch/p0 over nodes[0]/breakout joins planes stripe1 and stripe2"), "{error}");
    assert!(error.contains("link nodes[0]/node/nic2 - separate/planes[1]/rack/switch/p0 over nodes[0]/breakout joins planes stripe1 and stripe2"), "{error}");
    assert!(
        !error.contains("stripe3"),
        "only the swapped stripes are named: {error}"
    );
}

#[test]
fn a_shared_chassis_outside_the_allow_list_fails_and_the_listed_twin_passes() {
    let error = rejection("striped-planes", "design-shared-chassis.json");
    assert!(
        error.contains("rack shared/chassis is in planes stripe0, stripe1, stripe2, stripe3, stripe4, stripe5, stripe6, stripe7"),
        "{error}"
    );
    // Only the chassis is shared: each switch tray stays in its own stripe.
    assert!(!error.contains("switch shared/chassis"), "{error}");
    let allowed = compile_ok("striped-planes", "design-shared-chassis-allowed.json");
    let analyses = analysis(&allowed, ClosureRule::Claim);
    assert!(analyses[0].findings.is_empty());
    // The chassis is in all 8 planes, and the allow-list is the only reason that passes.
    assert!(analyses[0]
        .plane_elements
        .values()
        .all(|elements| elements.contains(&("rack".into(), "shared/chassis".into()))));
}

/// A striped-planes copy whose only constraints file is `constraints-contract.tcl`, holding `tcl`.
fn striped_with(tcl: &str) -> tempfile::TempDir {
    let dir = copy_of("striped-planes");
    let manifest = dir.path().join("design.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    value["constraints"] = serde_json::json!(["constraints-contract.tcl"]);
    std::fs::write(&manifest, value.to_string()).unwrap();
    std::fs::write(dir.path().join("constraints-contract.tcl"), tcl).unwrap();
    dir
}

fn compile_dir(dir: &tempfile::TempDir) -> anyhow::Result<PhysicalTestBuild> {
    phys::build(&dir.path().join("design.json"))
}

fn striped_with_domains(tcl: &str) -> tempfile::TempDir {
    let dir = striped_with(tcl);
    let manifest = dir.path().join("design.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    value["constraints"] =
        serde_json::json!(["constraints-domains.tcl", "constraints-contract.tcl"]);
    std::fs::write(manifest, value.to_string()).unwrap();
    dir
}

const TWO_PLANES_ON_ONE_BREAKOUT: &str = "
set a [create_plane left]
set b [create_plane right]
set_property RT_PLANE_ELEMENTS [get_cables -assembly {nodes[0]/breakout}] $a
set_property RT_PLANE_ELEMENTS [get_cables -assembly {nodes[0]/breakout}] $b
set c [create_contract local]
set_property RT_CONTRACT_PLANES [get_planes -glob {*}] $c
set_property RT_CONTRACT_DISJOINT {assembly} $c
";

#[test]
fn an_endpoint_local_assembly_is_listed_and_not_judged_unless_the_contract_asks() {
    // Both planes own endpoint 0's breakout assembly. Every link of it ends on endpoint 0, so
    // losing it separates only pairs that contain endpoint 0: exempt by default, listed.
    let dir = striped_with_domains(TWO_PLANES_ON_ONE_BREAKOUT);
    let compiled = compile_dir(&dir).unwrap_or_else(|error| panic!("{error:#}"));
    let analyses = analysis(&compiled, ClosureRule::Claim);
    assert!(
        analyses[0].findings.is_empty(),
        "{:?}",
        analyses[0].findings
    );
    assert_eq!(
        analyses[0].endpoint_single_points,
        ["assembly nodes[0]/breakout"]
    );
    // The contract that claims endpoint-level redundancy judges it like any element.
    let judged = striped_with_domains(&format!(
        "{TWO_PLANES_ON_ONE_BREAKOUT}\nset_property RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true $c\n"
    ));
    let error = format!("{:#}", compile_dir(&judged).err().unwrap());
    assert!(
        error.contains("assembly nodes[0]/breakout is in planes left, right"),
        "{error}"
    );
}

#[test]
fn authoring_errors_name_the_plane_or_element() {
    let reject = |tcl: &str, expected: &str| {
        let dir = striped_with(tcl);
        let error = format!(
            "{:#}",
            compile_dir(&dir)
                .err()
                .unwrap_or_else(|| panic!("{expected}"))
        );
        assert!(error.contains(expected), "{expected}: {error}");
    };
    let lanes = |plane: &str, node: usize| {
        format!("set_property RT_PLANE_ELEMENTS [get_lanes {{nodes[{node}]/breakout}} -index 0] ${plane}\n")
    };
    let two = "set a [create_plane left]\nset b [create_plane right]\n";
    let contract = "set c [create_contract c]\nset_property RT_CONTRACT_PLANES [get_planes -glob {*}] $c\nset_property RT_CONTRACT_DISJOINT {switch} $c\n";
    let members = format!("{two}{}{}", lanes("a", 0), lanes("b", 1));
    // A plane with no members.
    reject(
        &format!("{two}{}{contract}", lanes("a", 0)),
        "plane right has no members",
    );
    // A plane that no contract judges.
    reject(
        &format!("{members}set c [create_contract c]\nset p [create_plane spare]\nset_property RT_PLANE_ELEMENTS [get_lanes {{nodes[2]/breakout}} -index 0] $p\nset_property RT_CONTRACT_PLANES [concat [get_planes left] [get_planes right]] $c\n"),
        "plane spare is in no contract",
    );
    // A contract over no plane (a contract over one plane is valid: N=1, k=1 is the per-domain
    // judgement).
    reject(
        &format!("{members}set c [create_contract c]\nset_property RT_CONTRACT_PLANES [get_planes -glob {{nomatch*}}] $c\n"),
        "requires a nonempty plane collection",
    );
    // A minimum above the plane count.
    reject(
        &format!("{members}{contract}set_property RT_CONTRACT_MIN_PLANES 3 $c\n"),
        "RT_CONTRACT_MIN_PLANES 3 exceeds its 2 plane(s)",
    );
    // Conflicting minimums.
    reject(
        &format!("{members}{contract}set_property RT_CONTRACT_MIN_PLANES 1 $c\nset_property RT_CONTRACT_MIN_PLANES 2 $c\n"),
        "conflicting RT_CONTRACT_MIN_PLANES",
    );
    // Rack failures are not enumerated yet.
    reject(
        &format!("{members}{contract}set_property RT_CONTRACT_FAILURE_KINDS {{switch rack}} $c\n"),
        "rack and feed failures are not enumerated yet",
    );
    // Endpoints must name an endpoint.
    reject(
        &format!("{members}{contract}set_property RT_CONTRACT_ENDPOINTS [get_cells {{separate/planes[0]/rack}}] $c\n"),
        "names no endpoint",
    );
    // An element kind the contract cannot judge yet.
    reject(
        &format!("{members}{}", contract.replace("{switch}", "{feed}")),
        "RT_CONTRACT_DISJOINT element kind \"feed\"",
    );
    // An endpoint is never a plane element.
    reject(
        &format!(
            "{two}{}set_property RT_PLANE_ELEMENTS [get_cells {{nodes[3]/node}}] $b\n{contract}",
            lanes("a", 0)
        ),
        "endpoints are never plane elements",
    );
    // A lane the assembly does not have.
    reject(
        &format!("{two}{}set_property RT_PLANE_ELEMENTS [get_lanes {{nodes[1]/breakout}} -index 9] $b\n{contract}", lanes("a", 0)),
        "has 8 lanes",
    );
    // A severity other than error or warning.
    reject(
        &format!("{members}{contract}set_property RT_CONTRACT_SEVERITY info $c\n"),
        "must be \"error\" or \"warning\"",
    );
    // Severity is one value per contract.
    reject(
        &format!("{members}{contract}set_property RT_CONTRACT_SEVERITY warning $c\nset_property RT_CONTRACT_SEVERITY error $c\n"),
        "conflicting RT_CONTRACT_SEVERITY",
    );
    // The removed isolation properties are gone, not aliased.
    reject(
        &format!("{members}{contract}set_property RT_ISOLATION_GROUP g [get_planes left]\n"),
        "unsupported property RT_ISOLATION_GROUP",
    );
}

// ---------------------------------------------------------------------------------------------
// Slice B: k-of-n, at-most-m, and the per-pair and single-failure findings.
// ---------------------------------------------------------------------------------------------

/// A scratch copy of an example with its manifest replaced by `manifest`, edited by `mutate`.
fn variant(
    name: &str,
    manifest: &str,
    mutate: impl FnOnce(&mut serde_json::Value),
) -> tempfile::TempDir {
    let dir = copy_of(name);
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(example(name).join(manifest)).unwrap()).unwrap();
    mutate(&mut value);
    std::fs::write(dir.path().join("design.json"), value.to_string()).unwrap();
    dir
}

const WARN: &str = "set_property RT_CONTRACT_SEVERITY warning [get_contracts striped]";

fn names(findings: &[IsolationFinding], kind: IsolationFindingKind) -> Vec<String> {
    of_kind(findings, kind)
        .iter()
        .map(|f| f.element.clone().unwrap_or_default())
        .collect()
}

/// F3 `k-of-n-violated`: 3 of endpoint 0's 8 stripes land on a stub switch, so endpoint 0 is
/// connected to every other endpoint in 5 of 8 planes, below `MIN_PLANES 6`. The 7 other
/// endpoints are pairwise connected in all 8, so exactly the 7 pairs with endpoint 0 are short.
#[test]
fn k_of_n_violated_names_the_leaf_and_a_sample_pair_and_its_twins_pass() {
    let error = rejection("striped-planes", "design-dead-stripes.json");
    assert!(
        error.contains(
            "pair_below_min: nodes[0]/node <-> nodes[1]/node is connected in 5 of 8 planes, below \
             min_planes 6 (7 pair(s) are connected in 5)"
        ),
        "{error}"
    );
    // The structured fact, at warning severity: one finding, no single-failure noise (the pairs
    // that are short already are not charged to every element again).
    let dir = variant("striped-planes", "design-dead-stripes.json", |_| {});
    append(&dir, "constraints-k-of-n.tcl", WARN);
    append(&dir, "constraints-k-of-n.tcl", &dead_stripes_domains_tcl());
    let compiled = compile_dir(&dir).unwrap_or_else(|e| panic!("{e:#}"));
    let iso = compiled.isolation_constraints();
    let findings = &iso.findings;
    assert_eq!(findings.len(), 1, "{findings:#?}");
    let found = &findings[0];
    assert_eq!(found.kind, IsolationFindingKind::PairBelowMin);
    assert_eq!(found.connected_planes, Some(5));
    assert_eq!(found.plane_count, Some(8));
    assert_eq!(found.min_planes, Some(6));
    assert_eq!(found.count_of_pairs, Some(7));
    assert_eq!(found.sample_pair, ["nodes[0]/node", "nodes[1]/node"]);
    let record = &iso.contracts[0];
    assert_eq!(
        (record.endpoints, record.pairs, record.min_connected),
        (8, 28, 5)
    );
    assert_eq!(record.classes, 2, "endpoint 0 and the other seven");
    // Twin: the same graph passes a minimum of 4 (endpoint 0 keeps 5 planes and may lose one more:
    // a minimum of 5 would be broken by any single loss of one of its 5 stripes); the clean graph
    // passes the minimum of 6.
    let relaxed = variant("striped-planes", "design-dead-stripes.json", |v| {
        v["constraints"] = serde_json::json!(["constraints-contract.tcl"]);
    });
    append(
        &relaxed,
        "constraints-contract.tcl",
        &format!(
            "{}\nset_property RT_CONTRACT_MIN_PLANES 4 $c",
            dead_stripes_domains_tcl()
        ),
    );
    let compiled = compile_dir(&relaxed).unwrap_or_else(|e| panic!("{e:#}"));
    assert!(compiled.isolation_constraints().findings.is_empty());
    let clean = variant("striped-planes", "design-dead-stripes.json", |v| {
        v["parameters"] = serde_json::json!({"PLANES": 8, "DEAD_STRIPES": 0});
    });
    append(
        &clean,
        "constraints-k-of-n.tcl",
        &std::fs::read_to_string(clean.path().join("constraints-domains.tcl")).unwrap(),
    );
    let compiled = compile_dir(&clean).unwrap_or_else(|e| panic!("{e:#}"));
    let clean_iso = compiled.isolation_constraints();
    assert!(clean_iso.findings.is_empty());
    assert_eq!(clean_iso.contracts[0].min_connected, 8);
}

fn dead_stripes_domains_tcl() -> String {
    "for {set i 0} {$i < 8} {incr i} {\n\
       set start [expr {$i < 3 ? 1 : 0}]\n\
       set members {}\n\
       for {set k $start} {$k < 8} {incr k} {\n\
         lappend members {*}[get_pins [format {nodes[%d]/node/nic[%d]} $k $i]]\n\
       }\n\
       create_network_domain stripe$i\n\
       set_property RT_REACHABILITY_TERMINALS $members [get_domains stripe$i]\n\
       if {$i < 3} {\n\
         create_network_domain dead$i\n\
         set_property RT_REACHABILITY_TERMINALS [get_pins [format {nodes[0]/node/nic[%d]} $i]] [get_domains dead$i]\n\
       }\n\
     }"
    .to_owned()
}

/// F3 `at-most-m-violated`: an endpoint's breakout assembly carries a lane of every plane. A
/// contract that claims endpoint-level redundancy (`RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true`) and
/// allows one lost plane fails on each breakout: losing it loses all 8 planes for the 7 pairs that
/// contain its endpoint.
#[test]
fn at_most_m_violated_names_the_assembly_and_the_eight_planes_lost_and_its_twins_pass() {
    let error = rejection("striped-planes", "design-judged-breakout.json");
    assert!(
        error.contains(
            "single_failure: failing assembly nodes[0]/breakout loses planes stripe0, stripe1, \
             stripe2, stripe3, stripe4, stripe5, stripe6, stripe7 for nodes[0]/node <-> \
             nodes[1]/node (connected in 0 of 8 planes after the failure; violates \
             max_planes_lost 1); 7 pair(s) affected"
        ),
        "{error}"
    );
    let dir = variant("striped-planes", "design-judged-breakout.json", |v| {
        let arr = v["constraints"].as_array_mut().unwrap();
        if !arr
            .iter()
            .any(|c| c.as_str() == Some("constraints-domains.tcl"))
        {
            arr.insert(0, serde_json::json!("constraints-domains.tcl"));
        }
    });
    append(&dir, "constraints-judge-breakout.tcl", WARN);
    let compiled = compile_dir(&dir).unwrap_or_else(|e| panic!("{e:#}"));
    let iso = compiled.isolation_constraints();
    let findings = &iso.findings;
    assert_eq!(
        findings.len(),
        8,
        "one per endpoint breakout: {findings:#?}"
    );
    let elements: BTreeSet<_> = names(findings, IsolationFindingKind::SingleFailure)
        .into_iter()
        .collect();
    let expected: BTreeSet<_> = (0..8).map(|k| format!("nodes[{k}]/breakout")).collect();
    assert_eq!(elements, expected);
    for found in findings {
        assert_eq!(found.element_kind.as_deref(), Some("assembly"));
        assert_eq!(found.planes.len(), 8);
        assert_eq!(found.planes_lost, found.planes, "all 8 planes lost");
        assert!(found.remaining_planes.is_empty());
        assert_eq!(found.max_planes_lost, Some(1));
        assert_eq!(found.pairs_affected, Some(7));
    }
    // Twin 1: allow-listing the breakouts (a declared shared failure domain) passes.
    let allowed = variant("striped-planes", "design-judged-breakout.json", |v| {
        let list = v["constraints"].as_array_mut().unwrap();
        if !list
            .iter()
            .any(|x| x.as_str() == Some("constraints-domains.tcl"))
        {
            list.insert(0, serde_json::json!("constraints-domains.tcl"));
        }
    });
    append(
        &allowed,
        "constraints-judge-breakout.tcl",
        "set_property RT_CONTRACT_ALLOW_SHARED [get_cables -assembly -regexp {^nodes\\[[0-9]+\\]/breakout$}] [get_contracts striped]",
    );
    let compiled = compile_dir(&allowed).unwrap_or_else(|e| panic!("{e:#}"));
    assert!(compiled.isolation_constraints().findings.is_empty());
    // Twin 2: by default the breakout is the endpoint's own fate, exempt and counted. Each of
    // the 8 endpoints has its breakout assembly and its 8 lanes (all links end on the endpoint):
    // 8 * 9 endpoint-local elements; the 8 plane switches each cut 28 pairs and are not local.
    let default = variant("striped-planes", "design.json", |_| {});
    append(
        &default,
        "constraints-contract.tcl",
        "set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c",
    );
    let compiled = compile_dir(&default).unwrap_or_else(|e| panic!("{e:#}"));
    let default_iso = compiled.isolation_constraints();
    assert!(default_iso.findings.is_empty());
    let record = &default_iso.contracts[0];
    assert_eq!(record.endpoint_local_cuts, 8 * 9);
    assert_eq!(record.cuts.len(), 8, "{:?}", record.cuts);
    assert!(record.cuts.iter().all(|c| c.element_kind == "switch"
        && c.pairs_affected == 28
        && c.pairs_below_min == 0
        && c.max_lost == 1));
}

/// The crossed trunk (leg 0 of leaf 0's two trunks swapped) puts the two spine-0 switches in both
/// rails, but under the dual-rail contract no pair loses both rails to any one element, so there is
/// no single failure to report: the exact judgement is that this miswire costs redundancy
/// (reported as `shared_element` and `crossing_link`), not a pair.
#[test]
fn crossed_trunk_costs_no_pair_both_rails_so_the_contract_reports_no_single_failure() {
    let compiled = compile_ok("dual-rail-clos", "design-crossed-warning.json");
    let iso = compiled.isolation_constraints();
    let findings = &iso.findings;
    assert_eq!(findings.len(), 4, "{findings:#?}");
    assert!(of_kind(findings, IsolationFindingKind::SingleFailure).is_empty());
    assert!(of_kind(findings, IsolationFindingKind::PairBelowMin).is_empty());
    // The shared spines name a sample pair: two endpoints the shared element can carry.
    for found in of_kind(findings, IsolationFindingKind::SharedElement) {
        assert_eq!(found.sample_pair.len(), 2, "{found:?}");
        assert_ne!(found.sample_pair[0], found.sample_pair[1]);
        assert!(
            found.message.contains(&format!(
                "sample pair {} <-> {}",
                found.sample_pair[0], found.sample_pair[1]
            )),
            "{}",
            found.message
        );
    }
}

/// The same crossed design under a strict minimum: every pair must keep both rails after any
/// single failure (`MIN_PLANES 2`, endpoint-local elements judged). The shared spine is then
/// reported by `single_failure`, naming both planes it is in and the plane its loss costs the
/// host.
#[test]
fn crossed_trunk_under_a_strict_limit_reports_single_failure_naming_the_shared_spine() {
    let dir = variant("dual-rail-clos", "design-crossed-warning.json", |_| {});
    let path = dir.path().join("constraints-contract.tcl");
    let text = std::fs::read_to_string(&path).unwrap();
    let strict = text.replace(
        "RT_CONTRACT_MIN_PLANES      1 $c",
        "RT_CONTRACT_MIN_PLANES 2 $c\nset_property RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true $c",
    );
    assert_ne!(text, strict);
    std::fs::write(&path, strict).unwrap();
    let compiled = compile_dir(&dir).unwrap_or_else(|e| panic!("{e:#}"));
    let iso = compiled.isolation_constraints();
    let findings = &iso.findings;
    let shared_spine = of_kind(findings, IsolationFindingKind::SingleFailure)
        .into_iter()
        .find(|f| f.element.as_deref() == Some(ROW1_SPINE0))
        .unwrap_or_else(|| panic!("the shared spine must be reported: {findings:#?}"));
    assert_eq!(shared_spine.element_kind.as_deref(), Some("switch"));
    assert_eq!(
        shared_spine.planes,
        ["rail_a", "rail_b"],
        "the planes it is in"
    );
    assert_eq!(
        shared_spine.planes_lost,
        ["rail_b"],
        "the host loses its rail B lead"
    );
    assert_eq!(shared_spine.remaining_planes, ["rail_a"]);
    // Exclusive elements are reported too (every pair needs both rails), each in its one plane.
    assert!(of_kind(findings, IsolationFindingKind::SingleFailure)
        .iter()
        .any(|f| f.planes.len() == 1));
}

/// Every finding line starts with its kind, so a consumer can match the kind and not the wording.
#[test]
fn every_finding_line_starts_with_its_kind() {
    let warn = |name: &str, manifest: &str, file: &str, extra_tcl: Option<&str>| {
        let dir = variant(name, manifest, |v| {
            if extra_tcl.is_none() {
                let arr = v["constraints"].as_array_mut().unwrap();
                if !arr
                    .iter()
                    .any(|c| c.as_str() == Some("constraints-domains.tcl"))
                {
                    arr.insert(0, serde_json::json!("constraints-domains.tcl"));
                }
            }
        });
        append(&dir, file, WARN);
        if let Some(extra) = extra_tcl {
            append(&dir, file, extra);
        }
        compile_dir(&dir).unwrap_or_else(|e| panic!("{e:#}"))
    };
    let mut seen = BTreeSet::new();
    for compiled in [
        compile_ok("dual-rail-clos", "design-crossed-warning.json"),
        warn(
            "striped-planes",
            "design-dead-stripes.json",
            "constraints-k-of-n.tcl",
            Some(&dead_stripes_domains_tcl()),
        ),
        warn(
            "striped-planes",
            "design-judged-breakout.json",
            "constraints-judge-breakout.tcl",
            None,
        ),
    ] {
        let iso = compiled.isolation_constraints();
        let findings = &iso.findings;
        let lines = fabric_model::isolation::lines(findings);
        for (finding, line) in findings.iter().zip(lines.iter().skip(1)) {
            let kind = finding.kind.as_str();
            assert!(
                finding.message.starts_with(&format!("{kind}: ")),
                "{}",
                finding.message
            );
            assert!(
                line.contains(&format!("plane contract {}: {kind}: ", finding.contract)),
                "{line}"
            );
            seen.insert(kind);
        }
    }
    assert_eq!(
        seen,
        [
            "crossing_link",
            "pair_below_min",
            "shared_element",
            "single_failure"
        ]
        .into_iter()
        .collect()
    );
}

/// `RT_CONTRACT_ENDPOINTS` narrows the judged pairs: with only endpoints 1 to 7 judged, the dead
/// stripes of endpoint 0 are not charged and the same design passes `MIN_PLANES 6`.
#[test]
fn contract_endpoints_narrow_the_judged_pairs() {
    let dir = variant("striped-planes", "design-dead-stripes.json", |_| {});
    append(
        &dir,
        "constraints-k-of-n.tcl",
        "for {set i 0} {$i < 8} {incr i} {\n\
           set start [expr {$i < 3 ? 1 : 0}]\n\
           set members {}\n\
           for {set k $start} {$k < 8} {incr k} {\n\
             lappend members {*}[get_pins [format {nodes[%d]/node/nic[%d]} $k $i]]\n\
           }\n\
           create_network_domain stripe$i\n\
           set_property RT_REACHABILITY_TERMINALS $members [get_domains stripe$i]\n\
           if {$i < 3} {\n\
             create_network_domain dead$i\n\
             set_property RT_REACHABILITY_TERMINALS [get_pins [format {nodes[0]/node/nic[%d]} $i]] [get_domains dead$i]\n\
           }\n\
         }\n\
         set_property RT_CONTRACT_ENDPOINTS [get_cells -regexp {^nodes\\[[1-7]\\]/node$}] [get_contracts striped]",
    );
    let compiled = compile_dir(&dir).unwrap_or_else(|e| panic!("{e:#}"));
    let iso = compiled.isolation_constraints();
    assert!(iso.findings.is_empty());
    let record = &iso.contracts[0];
    assert_eq!(
        (record.endpoints, record.pairs, record.min_connected),
        (7, 21, 8)
    );
    prove_selected_endpoints(dir, &compiled);
}

fn prove_selected_endpoints(
    dir: tempfile::TempDir,
    compiled: &PhysicalTestBuild,
) -> fabric_engine::model_store::StoredModel {
    use fabric_engine::{model_store, verilog_isolation::compose_saved_contracts};

    let manifest = dir.path().join("design.json");
    let expected = compiled.isolation_constraints();

    let flat_before = model_store::flat_expansions_on_this_thread();
    let dst = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&manifest, dst.path(), Default::default(), false)
            .unwrap();
    assert!(sealed.seal.graph.is_none());
    assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
    assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);
    dir.close().unwrap();
    assert!(!manifest.exists());
    let (_, db) = model_store::physical::open_archive(dst.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    assert_eq!(
        compose_saved_contracts(&saved).unwrap().as_ref(),
        Some(&expected)
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);
    saved
}

#[test]
fn contract_endpoint_container_counts_its_unserved_host_and_rejects_empty_selection() {
    use fabric_engine::verilog_isolation::compose_saved_contracts;
    use fabric_verilog::constraints::{ConstraintProperty, ConstraintValue};

    let stage = |endpoints: &str| {
        let dir = variant("striped-planes", "design-dead-stripes.json", |_| {});
        let design = dir.path().join("design.v");
        let source = std::fs::read_to_string(&design).unwrap();
        let node = "sf_node node(.nic(nic));";
        assert_eq!(source.matches(node).count(), 1);
        let source = source.replace(node, "sf_compute_scope tray(.nic(nic));");
        std::fs::write(
            design,
            format!(
                "{source}
module sf_compute_scope(inout wire [7:0] nic); sf_node node(.nic(nic)); endmodule
"
            ),
        )
        .unwrap();
        let planes = dir.path().join("constraints-contract.tcl");
        let clauses = std::fs::read_to_string(&planes).unwrap();
        let all_lanes = r"^nodes\[[0-9]+\]/breakout$";
        assert_eq!(clauses.matches(all_lanes).count(), 1);
        std::fs::write(
            planes,
            clauses.replace(all_lanes, r"^nodes\[[1-7]\]/breakout$"),
        )
        .unwrap();
        append(
            &dir,
            "constraints-k-of-n.tcl",
            &format!(
                "{WARN}
for {{set i 0}} {{$i < 8}} {{incr i}} {{
  set start [expr {{$i < 3 ? 1 : 0}}]
  set members {{}}
  for {{set k $start}} {{$k < 8}} {{incr k}} {{
    lappend members {{*}}[get_pins [format {{nodes[%d]/tray/node/nic[%d]}} $k $i]]
  }}
  create_network_domain stripe$i
  set_property RT_REACHABILITY_TERMINALS $members [get_domains stripe$i]
  if {{$i < 3}} {{
    create_network_domain dead$i
    set_property RT_REACHABILITY_TERMINALS [get_pins [format {{nodes[0]/tray/node/nic[%d]}} $i]] [get_domains dead$i]
  }}
}}
set_property RT_CONTRACT_ENDPOINTS {endpoints} [get_contracts striped]"
            ),
        );
        dir
    };
    let dir = stage("[concat [get_cells {nodes[0]/tray}] [get_cells {nodes[1]/tray/node}]]");
    let flat = compile_dir(&dir).unwrap();
    let flat_iso = flat.isolation_constraints();
    let summary = &flat_iso.contracts[0];
    assert_eq!(
        (summary.endpoints, summary.pairs, summary.min_connected),
        (2, 1, 0)
    );
    let below = of_kind(&flat_iso.findings, IsolationFindingKind::PairBelowMin);
    assert_eq!(below.len(), 1);
    assert_eq!(
        below[0].sample_pair,
        ["nodes[0]/tray/node", "nodes[1]/tray/node"]
    );
    let forged_base = flat
        .stored
        .constraint_declarations()
        .unwrap()
        .expect("retained constraints");
    let mut detached = prove_selected_endpoints(dir, &flat);

    let empty = "separate/planes[0]/rack";
    let invalid = stage(&format!("[get_cells {{{empty}}}]"));
    let expected_suffix = format!("RT_CONTRACT_ENDPOINTS {empty} names no endpoint");
    let expected = format!("{:#}", compile_dir(&invalid).err().unwrap());
    assert!(expected.ends_with(&expected_suffix), "{expected}");

    let mut forged = forged_base;
    let mut selectors = forged
        .obligations
        .iter_mut()
        .filter(|clause| clause.property == ConstraintProperty::ContractEndpoints);
    selectors.next().unwrap().value = ConstraintValue::Alternatives(vec![format!("cell:{empty}")]);
    assert!(selectors.next().is_none());
    detached.producer.insert(
        "constraints".to_owned(),
        serde_json::to_value(forged).unwrap(),
    );
    let saved = compose_saved_contracts(&detached).unwrap_err();
    assert!(
        format!("{saved:#}").ends_with(&expected_suffix),
        "{saved:#}"
    );
}

/// The record a model persists is recomputed on reload; a tampered record is rejected.
#[test]
fn the_contract_record_round_trips_and_a_tampered_record_is_rejected() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use fabric_model::optical::ConstraintMode;

    let entry = example("dual-rail-clos").join("design.json");
    let compiled = compile_ok("dual-rail-clos", "design.json");
    let iso = compiled.isolation_constraints();
    let record = &iso.contracts[0];
    assert_eq!(record.contract, "dual_rail");
    assert_eq!(record.min_planes, Some(1));
    assert_eq!(record.max_planes_lost, Some(1));
    let assemblies = record
        .cuts
        .iter()
        .filter(|cut| cut.element_kind == "assembly")
        .count();
    assert_eq!(assemblies, 16, "the 16 trunks");
    let (reloaded, _flat) = compiled.reopen().unwrap();
    let rederived = fabric_engine::verilog_isolation::compose_saved_contracts(&reloaded)
        .unwrap()
        .unwrap();
    assert_eq!(rederived, iso);

    let copy = compiled.clone_archive();
    {
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let mut tampered = serde_json::to_value(&iso).unwrap();
        tampered["contracts"][0]["cuts"] = serde_json::json!([]);
        db.execute(
            "UPDATE assessment SET result = ?1 WHERE name = 'isolation_constraints'",
            [tampered.to_string()],
        )
        .unwrap();
    }
    assert!(physical::open_archive(copy.path()).is_err());
    let forged_seal = phys::reseal(copy.path());
    let rebuild_dir = tempfile::tempdir().unwrap();
    assert!(physical::rebuild_matching(
        &entry,
        rebuild_dir.path(),
        ConstraintMode::Strict,
        &forged_seal
    )
    .is_err());
}

#[test]
fn the_single_failure_pass_recomputes_only_elements_in_several_planes() {
    let recomputed = |name: &str, manifest: &str| {
        let compiled = compile_ok(name, manifest);
        let record = compiled.isolation_constraints().contracts[0].clone();
        assert!(!record.cuts.is_empty(), "{name} has cuts to judge");
        record.recomputed_elements
    };
    assert_eq!(recomputed("dual-rail-clos", "design.json"), 0);
    assert_eq!(
        recomputed("dual-rail-clos", "design-crossed-warning.json"),
        2,
        "exactly the two shared spines"
    );
    assert_eq!(
        recomputed("striped-planes", "design.json"),
        8,
        "exactly the 8 breakout assemblies"
    );
}

#[test]
fn striped_attachment_failures_keep_flat_witnesses_without_revisiting_dense_routes() {
    use fabric_engine::{
        model_store,
        verilog_isolation::compose_saved_contracts,
        verilog_plane_resilience::{attachment_failure_folds, dense_failure_link_visits},
    };

    for endpoints in [4, 8] {
        let dir = copy_of("striped-planes");
        let hdl = dir.path().join("design.v");
        let source = std::fs::read_to_string(&hdl).unwrap();
        assert!(source.contains("localparam NODES = 8;"));
        std::fs::write(
            &hdl,
            source
                .replace("[PLANES*NODES-1:0] landing", "[PLANES*8-1:0] landing")
                .replace("landing[NODES*", "landing[8*")
                .replace(" +: NODES]", " +: 8]")
                .replace(
                    "localparam NODES = 8;",
                    &format!("localparam NODES = {endpoints};"),
                ),
        )
        .unwrap();
        let domains_path = dir.path().join("constraints-domains.tcl");
        let domains_tcl = std::fs::read_to_string(&domains_path).unwrap();
        std::fs::write(
            &domains_path,
            domains_tcl.replace("[0-7]", &format!("[0-{}]", endpoints - 1)),
        )
        .unwrap();
        append(
            &dir,
            "constraints-contract.tcl",
            "set_property RT_CONTRACT_SEVERITY warning $c\n\
             set_property RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true $c\n\
             set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c\n\
             set_property RT_CONTRACT_MIN_PLANES 1 $c",
        );
        let source = dir.path().join("design.json");
        let before = dense_failure_link_visits();
        let folds = attachment_failure_folds();
        let expansions = model_store::flat_expansions_on_this_thread();
        let output = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&source, output.path(), Default::default(), false)
                .unwrap();
        assert!(sealed.seal.graph.is_none());
        assert_eq!(
            dense_failure_link_visits() - before,
            0,
            "physical archive cut evaluation revisited dense routes for {endpoints} repeated attachments"
        );
        assert_eq!(attachment_failure_folds() - folds, 1);

        let contracts = &sealed.checks.producer.plane_contracts;
        let findings = &sealed.checks.producer.isolation_findings;
        assert_eq!(contracts[0].recomputed_elements, endpoints as u64);
        let failures = of_kind(findings, IsolationFindingKind::SingleFailure);
        assert_eq!(failures.len(), endpoints);
        for (index, finding) in failures.iter().enumerate() {
            assert_eq!(finding.element, Some(format!("nodes[{index}]/breakout")));
            assert_eq!(finding.pairs_affected, Some(endpoints as u64 - 1));
            assert_eq!(finding.planes_lost.len(), 8);
            assert!(finding.remaining_planes.is_empty());
            assert_eq!(
                finding.sample_pair,
                [
                    "nodes[0]/node".to_owned(),
                    format!("nodes[{}]/node", index.max(1))
                ]
            );
        }

        drop(dir);
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let saved = model_store::physical::load_for_graph(&db).unwrap();
        let before = dense_failure_link_visits();
        let folds = attachment_failure_folds();
        let composed = compose_saved_contracts(&saved).unwrap().unwrap();
        assert_eq!(&composed.contracts, contracts);
        assert_eq!(&composed.findings, findings);
        assert_eq!(dense_failure_link_visits() - before, 0);
        assert_eq!(attachment_failure_folds() - folds, 1);
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
}

#[test]
fn root_plane_replays_the_exact_scoped_hyperscale_domain_from_a_seal() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, isolation_domain_seed_boxes, isolation_domain_seed_preflights,
        },
    };
    use serde_json::{json, Value};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut work = Vec::new();
    for (source, child_module, domain, parameters) in [
        (
            "examples/designs/hyperscale-200mw",
            "rt_hs200_hall",
            "DC/HALL:plane0",
            json!({"ROWS":2,"RACKS":3,"LEAF_RACKS":2,"UPLINKS":2,"SPINES":2}),
        ),
        (
            "tests/fixtures/verilog/hyperscale-2gw",
            "hs_datacenter",
            "DC:plane0",
            json!({"HALLS":2,"FLOORS":2,"SPINE_HALLS":2,"ROWS_PER_HALL":2,"RACKS_PER_ROW":2,"FLOOR_SCOPE":0,"SPINE_FACES":8}),
        ),
    ] {
        let original = root.join(source);
        let project = tempfile::tempdir().unwrap();
        let dest = project.path();
        let manifest = dest.join("design.json");
        let script = dest.join("constraints-isolation.tcl");
        let mut input: Value =
            serde_json::from_slice(&std::fs::read(original.join("design.json")).unwrap()).unwrap();
        for key in ["sources", "specifications", "constraints"] {
            for (index, path) in input[key].as_array_mut().unwrap().iter_mut().enumerate() {
                let from = original.join(path.as_str().unwrap());
                let file = format!(
                    "{key}{index}_{}",
                    from.file_name().unwrap().to_str().unwrap()
                );
                std::fs::copy(from, dest.join(&file)).unwrap();
                *path = json!(file);
            }
        }
        input["parameters"] = parameters;
        input["constraints"]
            .as_array_mut()
            .unwrap()
            .push(json!("constraints-isolation.tcl"));
        std::fs::write(&manifest, input.to_string()).unwrap();
        let author = |scope: &str, selection: &str| {
            std::fs::write(
                &script,
                format!(
                    "create_plane scoped_rail\n\
                     current_block {scope} {{\n\
                         set_property RT_PLANE_FROM_DOMAIN [get_domains {{{selection}}}] [get_planes scoped_rail]\n\
                     }}\n\
                     set c [create_contract scoped_contract]\n\
                     set_property RT_CONTRACT_PLANES [get_planes scoped_rail] $c\n\
                     set_property RT_CONTRACT_MIN_PLANES 1 $c\n\
                     set_property RT_CONTRACT_SEVERITY warning $c\n"
                ),
            )
            .unwrap();
        };
        author("design", domain);
        let before = model_store::flat_expansions_on_this_thread();
        let starts_before = isolation_domain_seed_preflights();
        let boxes_before = isolation_domain_seed_boxes();
        let output = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            output.path(),
            Default::default(),
            false,
        )
        .unwrap_or_else(|e| panic!("normalized scoped contract of {source}: {e:#}"));
        let source_work = isolation_domain_seed_preflights() - starts_before;
        assert!(
            isolation_domain_seed_boxes() > boxes_before,
            "source uses stored member boxes"
        );
        assert!(sealed.seal.graph.is_none());
        let [contract] = sealed.checks.producer.plane_contracts.as_slice() else {
            panic!("{source} has one selected contract");
        };
        assert_eq!(contract.planes, ["scoped_rail"]);
        assert!(contract.pairs > 0 && !contract.cuts.is_empty());

        author(child_module, "plane0");
        let err_dir = tempfile::tempdir().unwrap();
        let err = model_store::physical::build_archive(
            &manifest,
            err_dir.path(),
            Default::default(),
            false,
        )
        .err()
        .unwrap();
        assert!(format!("{err:#}").contains("must be an object of the current_block body"));
        author("design", &domain.replace("plane0", "absent_plane"));
        let err_dir = tempfile::tempdir().unwrap();
        let err = model_store::physical::build_archive(
            &manifest,
            err_dir.path(),
            Default::default(),
            false,
        )
        .err()
        .unwrap();
        assert!(format!("{err:#}").contains("network domain absent_plane is not declared"));

        drop(project);
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let saved = model_store::physical::load_for_graph(&db).unwrap();
        let starts_before = isolation_domain_seed_preflights();
        let boxes_before = isolation_domain_seed_boxes();
        let composed = compose_saved_contracts(&saved).unwrap().unwrap();
        assert_eq!(
            composed.contracts, sealed.checks.producer.plane_contracts,
            "{source}"
        );
        assert_eq!(
            composed.findings, sealed.checks.producer.isolation_findings,
            "{source}"
        );
        assert!(
            isolation_domain_seed_boxes() > boxes_before,
            "detached judge uses stored member boxes"
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        work.push([
            source_work,
            isolation_domain_seed_preflights() - starts_before,
        ]);
    }
    assert_eq!(
        work,
        [[0, 0], [0, 0]],
        "derived domain seeds enter the route closure once"
    );
}

fn two_hall_rails() -> (tempfile::TempDir, std::path::PathBuf, serde_json::Value) {
    use serde_json::{json, Value};

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/hyperscale-2gw");
    let source = copy_project(&fixture);
    let manifest = source.path().join("design.json");
    let mut authored: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    authored["parameters"] = json!({
        "HALLS": 2, "FLOORS": 2, "SPINE_HALLS": 2, "ROWS_PER_HALL": 2,
        "RACKS_PER_ROW": 2, "FLOOR_SCOPE": 0, "SPINE_FACES": 8,
    });
    authored["constraints"]
        .as_array_mut()
        .unwrap()
        .push(json!("constraints-isolation.tcl"));
    std::fs::write(
        source.path().join("constraints-isolation.tcl"),
        "create_plane rail_a\n\
         create_plane rail_b\n\
         current_block design {\n\
             set_property RT_PLANE_FROM_DOMAIN [get_domains {DC:plane0}] [get_planes rail_a]\n\
             set_property RT_PLANE_FROM_DOMAIN [get_domains {DC:plane1}] [get_planes rail_b]\n\
         }\n\
         set c [create_contract hyperscale]\n\
         set_property RT_CONTRACT_PLANES [get_planes -glob {rail_*}] $c\n\
         set_property RT_CONTRACT_MIN_PLANES 1 $c\n\
         set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c\n\
         set_property RT_CONTRACT_SEVERITY warning $c\n",
    )
    .unwrap();
    std::fs::write(&manifest, authored.to_string()).unwrap();
    (source, manifest, authored)
}

#[test]
fn scoped_two_gw_rails_keep_flat_cuts_without_dense_failure_replay() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
            isolation_domain_seed_boxes, isolation_domain_seed_preflights,
            isolation_joined_lane_counts, isolation_lane_walk_counts, isolation_net_section_counts,
            isolation_outer_route_count, isolation_placed_range_counts,
            isolation_proved_panel_starts, isolation_reciprocal_lanes, isolation_route_retraces,
            isolation_witnessed_compositions, IsolationConstraints, IsolationFindingKind,
        },
        verilog_plane_resilience::dense_failure_link_visits,
    };
    use serde_json::json;

    let (source, manifest, authored) = two_hall_rails();
    std::fs::write(&manifest, authored.to_string()).unwrap();

    let flat_before = model_store::flat_expansions_on_this_thread();
    let dense_before = dense_failure_link_visits();
    let retraces_before = isolation_route_retraces();
    let walk_before = isolation_lane_walk_counts();
    let compositions_before = isolation_witnessed_compositions();
    let outer_before = isolation_outer_route_count();
    let range_before = isolation_placed_range_counts();
    let joins_before = isolation_joined_lane_counts();
    let paired_before = isolation_reciprocal_lanes();
    let panels_before = isolation_proved_panel_starts();
    let sections_before = isolation_net_section_counts();
    let starts_before = isolation_domain_seed_preflights();
    let boxes_before = isolation_domain_seed_boxes();

    let output = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&manifest, output.path(), Default::default(), false)
            .unwrap();
    assert!(sealed.seal.graph.is_none());

    let source_work = isolation_domain_seed_preflights() - starts_before;
    assert_eq!(isolation_witnessed_compositions() - compositions_before, 1);
    let source_ranges = isolation_placed_range_counts();
    let source_ranges = std::array::from_fn::<_, 2, _>(|i| source_ranges[i] - range_before[i]);
    assert_eq!(source_ranges, [288, 936]);
    assert_eq!(isolation_outer_route_count() - outer_before, 144);
    let source_joined = isolation_joined_lane_counts();
    let source_joined = std::array::from_fn::<_, 3, _>(|i| source_joined[i] - joins_before[i]);
    let source_panels = isolation_proved_panel_starts() - panels_before;
    let [source_requests, source_sections] = isolation_net_section_counts();
    let source_net_work = (
        source_requests - sections_before[0],
        source_sections - sections_before[1],
    );
    assert!(isolation_domain_seed_boxes() > boxes_before);
    assert!(isolation_reciprocal_lanes() > paired_before);
    assert_eq!(isolation_route_retraces() - retraces_before, 0);
    assert_eq!(dense_failure_link_visits() - dense_before, 0);

    let [roots, shared, templates] = isolation_lane_walk_counts();
    assert_eq!(
        roots, walk_before[0],
        "source composes the genuinely open lanes"
    );
    assert!(
        shared > walk_before[1],
        "source must share verified closed lanes"
    );
    assert!(shared - walk_before[1] > templates - walk_before[2]);

    let expected = IsolationConstraints {
        contracts: sealed.checks.producer.plane_contracts.clone(),
        findings: sealed.checks.producer.isolation_findings.clone(),
    };
    let [contract] = expected.contracts.as_slice() else {
        panic!("the two selected rails share one isolation contract");
    };
    assert_eq!(contract.planes, ["rail_a", "rail_b"]);
    assert_eq!(contract.endpoints, 144);
    assert_eq!(contract.pairs, 10_296);
    assert_eq!(contract.cuts.len(), 80);
    assert_eq!(expected.findings.len(), 288);
    let first = expected
        .findings
        .iter()
        .find(|f| f.kind == IsolationFindingKind::CrossingLink)
        .unwrap()
        .clone();
    const ROW: &str = "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[0]/row";
    let leaf = format!("{ROW}/leaf_racks[0]/rack/groups[0]/group");
    let node = format!("{ROW}/node_racks[0]/rack");
    let patch = format!("{leaf}/panels[0]/tray/slots[0]/legs[0]/patch");
    assert_eq!(
        first.ports,
        [
            format!("{leaf}/leaves[0]/leaf/d0_0"),
            format!("{node}/computers[0]/unit/n0_0")
        ]
    );
    assert_eq!(
        first.assembly,
        [
            patch.clone(),
            format!("{node}/trunks[0]/trunk/cables[0]/cable")
        ]
    );
    let cut = contract.cuts[0].clone();
    assert_eq!(cut.element, patch);
    assert_eq!(cut.planes, ["rail_a", "rail_b"]);
    assert_eq!(
        (
            cut.pairs_affected,
            cut.pairs_below_min,
            cut.max_lost,
            cut.local
        ),
        (432, 0, 1, false)
    );

    drop(source);
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    let walk_before = isolation_lane_walk_counts();
    let compositions_before = isolation_witnessed_compositions();
    let outer_before = isolation_outer_route_count();
    let range_before = isolation_placed_range_counts();
    let joins_before = isolation_joined_lane_counts();
    let paired_before = isolation_reciprocal_lanes();
    let panels_before = isolation_proved_panel_starts();
    let sections_before = isolation_net_section_counts();
    let starts_before = isolation_domain_seed_preflights();
    let boxes_before = isolation_domain_seed_boxes();
    assert_eq!(
        compose_saved_contracts(&saved).unwrap(),
        Some(expected.clone())
    );
    let saved_work = isolation_domain_seed_preflights() - starts_before;
    assert_eq!(isolation_witnessed_compositions() - compositions_before, 1);
    let saved_ranges = isolation_placed_range_counts();
    let saved_ranges = std::array::from_fn::<_, 2, _>(|i| saved_ranges[i] - range_before[i]);
    assert_eq!(saved_ranges, source_ranges);
    let saved_outer = isolation_outer_route_count() - outer_before;
    assert_eq!(saved_outer, 144);
    let saved_joined = isolation_joined_lane_counts();
    let saved_joined = std::array::from_fn::<_, 3, _>(|i| saved_joined[i] - joins_before[i]);
    assert_eq!(saved_joined, source_joined);
    let paired = isolation_reciprocal_lanes() - paired_before;
    let saved_panels = isolation_proved_panel_starts() - panels_before;
    assert!(paired > 0);
    let boxed = isolation_domain_seed_boxes() - boxes_before;
    assert!(
        boxed > 0 && boxed < 288,
        "replay checked {boxed} relative boxes"
    );
    let [saved_requests, saved_sections] = isolation_net_section_counts();
    let saved_net_work = (
        saved_requests - sections_before[0],
        saved_sections - sections_before[1],
    );
    assert_eq!(source_net_work, saved_net_work);
    assert_eq!(saved_net_work, (1872, 706));
    assert_eq!(saved_joined, [0, 0, 0]);
    let starts_before = isolation_domain_seed_preflights();
    let [roots, shared, templates] = isolation_lane_walk_counts();
    assert_eq!(
        compose_saved_contracts_without_lane_sharing(&saved).unwrap(),
        Some(expected)
    );
    assert_eq!(
        isolation_placed_range_counts(),
        std::array::from_fn(|i| saved_ranges[i] + range_before[i])
    );
    let [unshared_roots, unshared_hits, unshared_templates] = isolation_lane_walk_counts();
    assert_eq!(isolation_witnessed_compositions() - compositions_before, 1);
    let rooted = roots - walk_before[0];
    let reused = shared - walk_before[1];
    let distinct = templates - walk_before[2];
    assert_eq!(
        rooted, 0,
        "no complete root walk is required in the proved closure"
    );
    assert!(
        distinct > 0 && reused > distinct,
        "detached lane sharing {reused}/{distinct}"
    );
    assert_eq!(unshared_hits, shared);
    assert_eq!(unshared_templates, templates);
    let original_preflights = isolation_domain_seed_preflights() - starts_before;
    assert_eq!(original_preflights, 288);
    assert_eq!(
        unshared_roots - roots,
        rooted
            + reused
            + original_preflights
            + paired
            + saved_panels
            + saved_joined[1]
            + saved_joined[2]
            + saved_ranges[1]
            + saved_outer
    );
    assert_eq!(isolation_route_retraces() - retraces_before, 0);
    assert_eq!(dense_failure_link_visits() - dense_before, 0);
    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);
    assert_eq!(
        [source_work, saved_work],
        [0, 0],
        "open derived seed paths enter the closure once"
    );
    let mut stale = saved;
    let member = stale
        .model
        .rows
        .iter_mut()
        .find_map(|(row, value)| {
            (row.table == fabric_model::normalized::Table::DomainDecls && row.key == "plane0")
                .then(|| value["own"].as_array_mut()?.first_mut())
                .flatten()
        })
        .expect("the stock plane has a saved owning member row");
    *member = json!("missing_endpoint_for_plane");
    let original = compose_saved_contracts_without_lane_sharing(&stale).unwrap_err();
    assert!(format!("{original:#}").contains("member missing_endpoint_for_plane has no face pin"));
    let changed = compose_saved_contracts(&stale).unwrap_err();
    assert_eq!(format!("{changed:#}"), format!("{original:#}"));
    assert_eq!([source_panels, saved_panels], [1296, 1296]);
    assert_eq!(
        rooted + saved_joined[1] + saved_joined[2] + saved_ranges[1] + saved_outer,
        1080,
        "same exact rooted, joined, and ranged requests"
    );
    assert_eq!(reused, 2808, "remaining completed relative walks");
}

#[test]
fn repeated_routed_ranges_follow_the_authored_whole_face_swap_after_reopen() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            check_isolation_placed_ranges, compose_saved_contracts, isolation_outer_route_count,
            isolation_placed_range_counts, IsolationConstraints,
        },
    };

    let (source, manifest, authored) = two_hall_rails();
    let before = phys::build(&manifest).unwrap();
    let top = source.path().join("design.v");
    let text = std::fs::read_to_string(&top).unwrap();
    let original = "trunk(.a(back[o*4+:4]),.b(far[s*8+o*4+:4]));";
    let moved = "trunk(.a(back[o*4+:4]),.b(far[s*8+((s==0)?(1-o):o)*4+:4]));";
    assert_eq!(text.matches(original).count(), 1);
    std::fs::write(&top, text.replace(original, moved)).unwrap();
    std::fs::write(&manifest, authored.to_string()).unwrap();

    let out = tempfile::tempdir().unwrap();
    let outer_before = isolation_outer_route_count();
    let ranges_before = isolation_placed_range_counts();
    let sealed = check_isolation_placed_ranges(|| {
        model_store::physical::build_archive(&manifest, out.path(), Default::default(), false)
    })
    .unwrap();
    let source_outer = isolation_outer_route_count();
    assert_eq!(source_outer - outer_before, 144);
    let source_ranges = isolation_placed_range_counts();
    assert_eq!(
        std::array::from_fn::<_, 2, _>(|i| source_ranges[i] - ranges_before[i]),
        [288, 936]
    );
    let expected = IsolationConstraints {
        contracts: sealed.checks.producer.plane_contracts.clone(),
        findings: sealed.checks.producer.isolation_findings.clone(),
    };

    drop(source);
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    let saved_outer_before = isolation_outer_route_count();
    let saved_ranges_before = isolation_placed_range_counts();
    assert_eq!(
        check_isolation_placed_ranges(|| compose_saved_contracts(&saved)).unwrap(),
        Some(expected)
    );
    assert_eq!(isolation_outer_route_count() - saved_outer_before, 144);
    let saved_ranges = isolation_placed_range_counts();
    assert_eq!(
        std::array::from_fn::<_, 2, _>(|i| saved_ranges[i] - saved_ranges_before[i]),
        [288, 936]
    );

    let after_fabric = saved.fabric().unwrap();
    let endpoints = |f: &fabric_model::FabricDef| {
        f.connections
            .iter()
            .map(|link| {
                (
                    link.src_path.clone(),
                    link.dst_path.clone(),
                    link.segment_cable_ids.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_ne!(endpoints(&before.fabric), endpoints(&after_fabric));
}

#[test]
fn term_producer_reports_invalid_plane_declarations_with_flat_words() {
    use fabric_engine::model_store;

    for (script, expected) in [
        ("create_plane left", "plane left has no members"),
        ("create_contract local", "plane contract local requires RT_CONTRACT_PLANES"),
        (
            "set p [create_plane left]\nset_property RT_PLANE_ELEMENTS [get_lanes {nodes[0]/breakout} -index 0] $p",
            "plane left is in no contract",
        ),
    ] {
        let dir = striped_with(script);
        let path = dir.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let terms =
            model_store::physical::build_archive(&path, out.path(), Default::default(), false)
                .err()
                .unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        assert!(format!("{terms:#}").contains(expected), "{terms:#}");
    }

    let valid = striped_with(TWO_PLANES_ON_ONE_BREAKOUT);
    let before = model_store::flat_expansions_on_this_thread();
    let directory = tempfile::tempdir().unwrap();
    let failed = model_store::physical::build_archive(
        &valid.path().join("design.json"),
        directory.path(),
        Default::default(),
        false,
    )
    .err()
    .unwrap()
    .downcast::<model_store::physical::FailedChecks>()
    .unwrap();
    drop(valid);
    assert!(failed.checks.producer.isolation_findings.is_empty());
    assert_eq!(failed.checks.producer.plane_contracts.len(), 1);
    assert!(!failed.checks.report.passed());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);

    let admitted = striped_with_domains(TWO_PLANES_ON_ONE_BREAKOUT);
    let before = model_store::flat_expansions_on_this_thread();
    let admitted_dir = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &admitted.path().join("design.json"),
        admitted_dir.path(),
        Default::default(),
        false,
    )
    .unwrap();
    drop(admitted);
    let (_, db) = model_store::physical::open_archive(admitted_dir.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.disclosures().unwrap(), built.checks.producer);
    assert!(!saved.checks.is_empty());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn term_producer_checks_plane_cell_types_at_the_authored_addresses() {
    use fabric_engine::model_store;

    let dir = striped_with(
        "set p [create_plane left]\n\
         set_property RT_PLANE_ELEMENTS [get_cells {separate/planes[0]/rack}] $p\n\
         set_property RT_PLANE_ELEMENTS [get_cells {nodes[0]/node}] $p\n\
         set c [create_contract local]\n\
         set_property RT_CONTRACT_PLANES [get_planes left] $c",
    );
    let path = dir.path().join("design.json");
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let terms = model_store::physical::build_archive(&path, out.path(), Default::default(), false)
        .err()
        .unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    assert!(
        format!("{terms:#}").contains("element nodes[0]/node is an endpoint"),
        "{terms:#}"
    );
}

#[test]
fn term_producer_checks_literal_allowed_shared_cell_kinds() {
    use fabric_engine::model_store;

    let script = |allowed| {
        format!(
            "set p [create_plane left]\n\
             set_property RT_PLANE_ELEMENTS [get_cells {{separate/planes[0]/rack}}] $p\n\
             set c [create_contract local]\n\
             set_property RT_CONTRACT_PLANES [get_planes left] $c\n\
             set_property RT_CONTRACT_ALLOW_SHARED [get_cells {{{allowed}}}] $c"
        )
    };
    let invalid = striped_with(&script("nodes[0]/node"));
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let term = model_store::physical::build_archive(
        &invalid.path().join("design.json"),
        out.path(),
        Default::default(),
        false,
    )
    .err()
    .unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    let msg = format!("{term:#}");
    assert!(
        msg.contains("RT_CONTRACT_ALLOW_SHARED of contract local"),
        "{msg}"
    );
    assert!(
        msg.contains("element nodes[0]/node is an endpoint"),
        "{msg}"
    );

    let valid = striped_with_domains(&script("separate/planes[0]/rack"));
    let before = model_store::flat_expansions_on_this_thread();
    let valid_out = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &valid.path().join("design.json"),
        valid_out.path(),
        Default::default(),
        false,
    )
    .unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    assert_eq!(built.checks.producer.plane_contracts.len(), 1);
}

#[test]
fn literal_switch_and_rack_planes_build_and_reopen_with_flat_contract_records() {
    use fabric_engine::model_store;

    let dir = striped_with_domains(
        "for {set i 0} {$i < 2} {incr i} {\n\
             set p [create_plane stripe$i]\n\
             set rack [format {separate/planes[%d]/rack} $i]\n\
             set_property RT_PLANE_ELEMENTS [concat [get_cells $rack] [get_cells $rack/switch]] $p\n\
         }\n\
         set c [create_contract local]\n\
         set_property RT_CONTRACT_PLANES [get_planes -glob {stripe*}] $c\n\
         set_property RT_CONTRACT_DISJOINT {switch crossbar rack} $c\n\
         set_property RT_CONTRACT_MIN_PLANES 2 $c",
    );
    let before = model_store::flat_expansions_on_this_thread();
    let saved = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &dir.path().join("design.json"),
        saved.path(),
        Default::default(),
        false,
    )
    .unwrap();
    drop(dir);
    let expected = &built.checks.producer;
    assert!(expected.isolation_findings.is_empty());
    assert_eq!(expected.plane_contracts.len(), 1);
    assert_eq!(expected.plane_contracts[0].plane_switches.len(), 2);
    let hint = expected.plane_contracts[0].authoring_hint().unwrap();
    let bridge_check = built
        .checks
        .report
        .checks()
        .iter()
        .find(|c| c.check_name() == "graph.no_bridges")
        .unwrap();
    assert!(
        serde_json::to_string(bridge_check).unwrap().contains(&hint),
        "{bridge_check:?}"
    );

    let (_, db) = model_store::physical::open_archive(saved.path()).unwrap();
    let reopened = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(&reopened.disclosures().unwrap(), expected);
    assert!(!reopened.checks.is_empty());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn literal_switch_sharing_uses_the_flat_contract_verdict() {
    use fabric_engine::model_store;

    let script = |severity, allow| {
        format!(
            "for {{set i 0}} {{$i < 2}} {{incr i}} {{\n\
                 set p [create_plane stripe$i]\n\
                 set_property RT_PLANE_ELEMENTS [get_cells {{separate/planes[0]/rack/switch}}] $p\n\
             }}\n\
             set c [create_contract shared]\n\
             set_property RT_CONTRACT_PLANES [get_planes -glob {{stripe*}}] $c\n\
             set_property RT_CONTRACT_DISJOINT {{switch crossbar}} $c\n\
             set_property RT_CONTRACT_SEVERITY {severity} $c\n\
             {allow}"
        )
    };
    let rejected = striped_with_domains(&script("error", ""));
    let before = model_store::flat_expansions_on_this_thread();
    let rej_out = tempfile::tempdir().unwrap();
    let term = model_store::physical::build_archive(
        &rejected.path().join("design.json"),
        rej_out.path(),
        Default::default(),
        false,
    )
    .err()
    .unwrap();
    assert!(format!("{term:#}").contains("shared_element"), "{term:#}");
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    for (severity, allow, expected_findings) in [
        ("warning", "", 1),
        (
            "error",
            "set_property RT_CONTRACT_ALLOW_SHARED [get_cells {separate/planes[0]/rack}] $c",
            0,
        ),
    ] {
        let dir = striped_with_domains(&script(severity, allow));
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let built = model_store::physical::build_archive(
            &dir.path().join("design.json"),
            out.path(),
            Default::default(),
            false,
        )
        .unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        assert_eq!(
            built.checks.producer.isolation_findings.len(),
            expected_findings
        );
    }
}

#[test]
fn a_derived_plane_rejects_a_board_terminal_seed_with_flat_words() {
    use fabric_engine::model_store;

    let dir = copy_of("board-pads");
    append(
        &dir,
        "constraints.tcl",
        "set p [create_plane rail_bad]\n\
         set_property RT_PLANE_FROM_DOMAIN [get_domains net_SIG] $p\n\
         set c [create_contract derived]\n\
         set_property RT_CONTRACT_PLANES [get_planes rail_bad] $c",
    );
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let term = model_store::physical::build_archive(
        &dir.path().join("design.json"),
        out.path(),
        Default::default(),
        false,
    )
    .err()
    .unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    let msg = format!("{term:#}");
    assert!(msg.contains("plane rail_bad: domain member"), "{msg}");
    assert!(msg.contains("is not an endpoint terminal"), "{msg}");
}

#[test]
fn dual_rail_derived_plane_seeds_equal_the_cabled_flat_landings() {
    use fabric_engine::{build, model_store, verilog, verilog_isolation};
    use fabric_verilog::{elaborate::Elaborator, project::Project};

    let source = example("dual-rail-clos").join("design.json");
    let flat = phys::build(&source).unwrap().fabric;
    let switch_by_port: std::collections::BTreeMap<_, _> = flat
        .switches
        .iter()
        .chain(flat.groups.iter().flat_map(|group| &group.switches))
        .flat_map(|switch| switch.ports.iter().map(|port| (&port.path, &switch.path)))
        .collect();
    let project = Project::load(&source).unwrap();
    let (registry, _) = verilog::read_specifications(&project).unwrap();
    let mut blocks = Elaborator::default()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    blocks.order_term_cells().unwrap();
    let scoped = build::scoped::evaluate(&project, &blocks).unwrap();
    let cx = build::BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);

    let before = model_store::flat_expansions_on_this_thread();
    for (plane, domain) in [("rail_a", "plane_a"), ("rail_b", "plane_b")] {
        let pins = &flat.required_reachability_domains[&format!("domain:{domain}")];
        let expected: std::collections::BTreeSet<_> = flat
            .connections
            .iter()
            .flat_map(|link| {
                [
                    (&link.src_path, &link.dst_path),
                    (&link.dst_path, &link.src_path),
                ]
            })
            .filter(|(port, _)| pins.contains(port))
            .filter_map(|(_, peer)| switch_by_port.get(peer).map(|name| (*name).clone()))
            .collect();
        assert!(!expected.is_empty());
        let found = verilog_isolation::term_plane_seeds(&cx, plane, domain).unwrap();
        assert_eq!(found.as_ref(), Some(&expected), "{plane}");
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

fn assert_dual_rail_power_scopes(
    stored: &fabric_engine::model_store::StoredModel,
    actual: &fabric_model::disclosures::ProducerDisclosures,
) {
    use fabric_engine::build::power_membership::{checked_explicit_budgets, exact_budget};
    use fabric_model::power::PowerBudgetDisclosure;

    assert_eq!(
        actual
            .power_budgets
            .iter()
            .map(|b| b.placements)
            .sum::<u64>(),
        10,
        "every physical power budget of dual-rail-clos is counted"
    );
    assert_eq!(
        checked_explicit_budgets(stored).unwrap().as_deref(),
        Some(actual.power_budgets.as_slice()),
        "the counted families replay independently from the saved hierarchy and authored clauses"
    );
    for row in 0..2 {
        let mut scopes = vec![format!("hall/rows[{row}]/row/spine_rack")];
        for r in 0..4 {
            scopes.push(format!("hall/rows[{row}]/row/leaf_racks[{r}]/rack"));
        }
        for scope in scopes {
            let budget = exact_budget(stored, &scope, 32).unwrap();
            assert!(!budget.members.is_empty(), "empty members at {scope}");
            let mut sorted = budget.members.clone();
            sorted.sort_by(|left, right| {
                fabric_model::path_order::compare_paths(&left.cell, &right.cell)
            });
            assert_eq!(budget.members, sorted, "member order at {scope}");
            let disclosure = PowerBudgetDisclosure::assess(&budget).unwrap();
            assert_eq!(disclosure.placements, 1);
            assert!(
                actual.power_budgets.iter().any(|family| {
                    family.used_milliwatts == disclosure.used_milliwatts
                        && family.effective_cap_milliwatts == disclosure.effective_cap_milliwatts
                }),
                "missing matching budget family for {scope}: {disclosure:?}"
            );
        }
    }
}

#[test]
fn scoped_dual_rail_power_budgets_keep_counts_exact_addresses_and_proof_after_source_retirement() {
    use fabric_engine::{
        build::power_membership::{checked_explicit_budgets, exact_budget, FACT, POLICY_FACT},
        model_store,
    };
    use serde_json::json;

    for manifest in ["design.json", "design-pico.json"] {
        let dir = copy_of("dual-rail-clos");
        let artifact = tempfile::tempdir().unwrap();
        let built = model_store::physical::build_archive(
            &dir.path().join(manifest),
            artifact.path(),
            Default::default(),
            false,
        )
        .unwrap();
        dir.close().unwrap();
        let reopen = || {
            let (_, db) = model_store::physical::open_archive(artifact.path()).unwrap();
            model_store::physical::load_primary(&db).unwrap()
        };
        let saved = reopen();
        let disclosures = saved.disclosures().unwrap();
        assert_eq!(disclosures, built.checks.producer);
        assert_dual_rail_power_scopes(&saved, &disclosures);
        let first = disclosures.power_budgets[0].clone();
        let has_shared_scope = first.placements > 1;
        if has_shared_scope {
            assert_eq!(disclosures.power_budgets.len(), 5, "{manifest}");
            assert!(disclosures
                .power_budgets
                .iter()
                .all(|budget| budget.placements == 2));
        }
        let second = "hall/rows[1]/row/leaf_racks[0]/rack";
        assert_eq!(exact_budget(&saved, second, 32).unwrap().scope, second);
        assert!(exact_budget(&saved, second, 1)
            .unwrap_err()
            .to_string()
            .contains("limit 1"));
        assert!(exact_budget(&saved, "hall/rows[2]/row/leaf_racks[0]/rack", 32).is_err());
        if !has_shared_scope {
            continue;
        }
        let before = &first.scope;
        let wrong_address = saved.model.chain_of_path(second).unwrap();
        let corruptions = [
            (
                "placement count",
                "power_budgets",
                Some("placements"),
                json!(1),
            ),
            (
                "declaring term",
                POLICY_FACT,
                None,
                json!(saved.model.root.0),
            ),
            ("representative placement", FACT, None, json!(wrong_address)),
        ];
        for (error, fact, field, value) in corruptions {
            let mut altered = reopen();
            let rows = altered.producer.get_mut(fact).unwrap();
            if let Some(field) = field {
                rows["assessments"][0][field] = value;
            } else if fact == POLICY_FACT {
                rows[before]["declaring_term"] = value;
            } else {
                rows["scopes"][before]["chain"] = value;
            }
            let actual = checked_explicit_budgets(&altered).unwrap_err().to_string();
            assert!(actual.contains(error), "{manifest} {actual}");
            let exact = exact_budget(&altered, second, 32).unwrap_err().to_string();
            assert!(exact.contains(error), "{manifest} {exact}");
        }
    }
}

#[test]
fn authored_dual_rail_contract_reopens_with_the_flat_cuts_and_bridge_standing() {
    use fabric_engine::model_store;
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_bridges, word_no_bridges},
    };

    let dir = copy_of("dual-rail-clos");
    let source = dir.path().join("design.json");
    let ref_build = compile_dir(&dir).unwrap();
    let expected = ref_build.checks.producer.clone();
    assert_eq!(expected.plane_contracts[0].cuts.len(), 32);
    let (graph, _output) = fabric_verify::generators::build_graph_from_def_with_scope(
        &ref_build.fabric,
        fabric_engine::native_reachability_scope_contract(&ref_build.fabric).unwrap(),
    )
    .unwrap();
    let descriptors = DomainDescriptors::from_fabric(&ref_build.fabric)
        .with_plane_contracts(expected.plane_contracts.iter().cloned());
    let bridges = summarize_no_bridges(&graph, &descriptors);
    let fabric_analysis::check_summary::BridgeSummary::Assessed(bridge_facts) = &bridges else {
        panic!("the graph has exact bridge facts");
    };
    assert_eq!(bridge_facts.degraded_total, 16);
    assert_eq!(bridge_facts.degraded_max_pairs, 456);

    let before = model_store::flat_expansions_on_this_thread();
    let artifact = tempfile::tempdir().unwrap();
    let built =
        model_store::physical::build_archive(&source, artifact.path(), Default::default(), false)
            .unwrap();
    drop(dir);
    let bridge_row = built
        .checks
        .report
        .checks()
        .iter()
        .find(|c| c.check_name() == "graph.no_bridges")
        .unwrap();
    assert_eq!(
        serde_json::to_value(bridge_row).unwrap(),
        serde_json::to_value(word_no_bridges(&bridges)).unwrap()
    );
    let (_, db) = model_store::physical::open_archive(artifact.path()).unwrap();
    let reopened = model_store::physical::load_primary(&db).unwrap();
    let disclosures = reopened.disclosures().unwrap();
    assert_eq!(disclosures, expected);
    assert_dual_rail_power_scopes(&reopened, &disclosures);
    assert!(!reopened.checks.is_empty());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn authored_crossed_trunk_is_rejected_by_the_same_native_isolation_check() {
    let dir = copy_of("dual-rail-clos");
    let source = dir.path().join("design-crossed.json");
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let found = fabric_engine::model_store::physical::build_archive(
        &source,
        out.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("native isolation rejects the crossed trunk");
    assert!(
        format!("{found:#}").contains("plane contract dual_rail"),
        "{found:#}"
    );
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn authored_crossed_trunk_warns_and_attributes_only_the_accepted_short() {
    use fabric_analysis::check_summary::PartitionSummary;
    use fabric_engine::model_store;
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_partitions, word_no_partitions},
    };

    let dir = copy_of("dual-rail-clos");
    let source = dir.path().join("design-crossed-warning.json");
    let ref_build = phys::build(&source).unwrap();
    let disclosures = ref_build.checks.producer.clone();
    assert_eq!(disclosures.isolation_findings.len(), 4);
    assert!(disclosures
        .isolation_findings
        .iter()
        .all(|finding| finding.severity == IsolationSeverity::Warning));
    let (graph, _) = fabric_verify::generators::build_graph_from_def_with_scope(
        &ref_build.fabric,
        fabric_engine::native_reachability_scope_contract(&ref_build.fabric).unwrap(),
    )
    .unwrap();
    let descriptors = DomainDescriptors::from_fabric(&ref_build.fabric);
    let expected = summarize_no_partitions(
        &graph,
        &descriptors.with_accepted_isolation(
            disclosures
                .contract_domains
                .iter()
                .map(|entry| (entry.contract.clone(), entry.domains.clone())),
        ),
    );
    let PartitionSummary::Shorts { shorts, .. } = &expected else {
        panic!("the crossed trunk joins the two declared domains");
    };
    assert_eq!(shorts.len(), 1);
    assert_eq!(shorts[0].vertices, 674);
    assert_eq!(
        shorts[0].accepted_by_plane_contract.as_deref(),
        Some("dual_rail")
    );

    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let term = model_store::physical::build_archive(&source, out.path(), Default::default(), false)
        .unwrap();
    let part_row = term
        .checks
        .report
        .checks()
        .iter()
        .find(|c| c.check_name() == "graph.no_partitions")
        .unwrap();
    assert_eq!(
        serde_json::to_value(part_row).unwrap(),
        serde_json::to_value(word_no_partitions(&expected)).unwrap()
    );
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_dual_rail_power_scopes(&saved, &saved.disclosures().unwrap());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);

    // Leave the warning contract and physical topology in place, but move one
    // management pin to a third domain. The contract covers only the first two.
    let script = dir.path().join("constraints.tcl");
    let tcl = std::fs::read_to_string(&script).unwrap();
    assert!(tcl.contains("if {$management} {"));
    let mut tcl = tcl.replace(
        "if {$management} {",
        "if {$management && $plane eq \"b\"} {",
    );
    tcl.push_str(
        "\ncreate_network_domain outside\n\
        set_property RT_REACHABILITY_TERMINALS [get_pins services/host/uart_a] [get_domains outside]\n",
    );
    std::fs::write(script, tcl).unwrap();
    let ref_outside = phys::build(&source).unwrap();
    let disclosures = &ref_outside.checks.producer;
    assert_eq!(disclosures.contract_domains.len(), 1);
    assert_eq!(
        disclosures.contract_domains[0].domains,
        ["plane_a", "plane_b"]
    );
    let (graph, _) = fabric_verify::generators::build_graph_from_def_with_scope(
        &ref_outside.fabric,
        fabric_engine::native_reachability_scope_contract(&ref_outside.fabric).unwrap(),
    )
    .unwrap();
    let descriptors = DomainDescriptors::from_fabric(&ref_outside.fabric).with_accepted_isolation(
        disclosures
            .contract_domains
            .iter()
            .map(|entry| (entry.contract.clone(), entry.domains.clone())),
    );
    let expected = summarize_no_partitions(&graph, &descriptors);
    let PartitionSummary::Shorts { shorts, .. } = &expected else {
        panic!("the crossed trunk joins all three declared domains");
    };
    assert_eq!(shorts.len(), 1);
    assert_eq!(shorts[0].domains.len(), 3);
    assert_eq!(shorts[0].accepted_by_plane_contract, None);
    let before = model_store::flat_expansions_on_this_thread();
    let out2 = tempfile::tempdir().unwrap();
    let unaccepted = model_store::physical::build_archive_with(
        &source,
        out2.path(),
        Default::default(),
        false,
        model_store::physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .unwrap();
    let part_row = unaccepted
        .checks
        .report
        .checks()
        .iter()
        .find(|c| c.check_name() == "graph.no_partitions")
        .unwrap();
    assert_eq!(
        serde_json::to_value(part_row).unwrap(),
        serde_json::to_value(word_no_partitions(&expected)).unwrap()
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn authored_striped_lanes_reopen_with_the_flat_contract_and_bridge_report() {
    use fabric_engine::model_store;
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_bridges, word_no_bridges},
    };

    for manifest in ["design.json", "design-shared-chassis-allowed.json"] {
        let dir = copy_of("striped-planes");
        let source = dir.path().join(manifest);
        let ref_build = phys::build(&source).unwrap();
        let expected = ref_build.checks.producer.clone();
        assert!(expected.isolation_findings.is_empty());
        assert_eq!(expected.plane_contracts[0].planes.len(), 8);
        assert!(!expected.plane_contracts[0].cuts.is_empty());
        let (graph, _) = fabric_verify::generators::build_graph_from_def_with_scope(
            &ref_build.fabric,
            fabric_engine::native_reachability_scope_contract(&ref_build.fabric).unwrap(),
        )
        .unwrap();
        let descriptors = DomainDescriptors::from_fabric(&ref_build.fabric)
            .with_plane_contracts(expected.plane_contracts.iter().cloned());
        let bridges = summarize_no_bridges(&graph, &descriptors);

        let before = model_store::flat_expansions_on_this_thread();
        let output = tempfile::tempdir().unwrap();
        let built =
            model_store::physical::build_archive(&source, output.path(), Default::default(), false)
                .unwrap();
        drop(dir);
        assert_eq!(built.checks.producer, expected, "{manifest}");
        let bridge_row = built
            .checks
            .report
            .checks()
            .iter()
            .find(|c| c.check_name() == "graph.no_bridges")
            .unwrap();
        assert_eq!(
            serde_json::to_value(bridge_row).unwrap(),
            serde_json::to_value(word_no_bridges(&bridges)).unwrap(),
            "{manifest}"
        );
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let reopened = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(reopened.disclosures().unwrap(), expected, "{manifest}");
        assert!(!reopened.checks.is_empty(), "{manifest}");
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    let dir = copy_of("striped-planes");
    for manifest in ["design-shared-chassis.json", "design-swapped-lanes.json"] {
        let source = dir.path().join(manifest);
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let found =
            model_store::physical::build_archive(&source, out.path(), Default::default(), false)
                .err()
                .unwrap();
        assert!(
            format!("{found:#}").contains("plane contract"),
            "{manifest}: {found:#}"
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn authored_panel_routes_preserve_derived_plane_contract_and_bridge_facts() {
    use fabric_engine::model_store;
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_bridges, word_no_bridges},
    };

    let source = example("onboarding-structured-cabling").join("design.json");
    let ref_build = phys::build(&source).unwrap();
    let expected = ref_build.checks.producer.clone();
    assert_eq!(expected.plane_contracts[0].planes.len(), 4);
    assert!(ref_build
        .fabric
        .connections
        .iter()
        .any(|route| route.segment_cable_ids.len() > 1));
    let (graph, _) = fabric_verify::generators::build_graph_from_def_with_scope(
        &ref_build.fabric,
        fabric_engine::native_reachability_scope_contract(&ref_build.fabric).unwrap(),
    )
    .unwrap();
    let descriptors = DomainDescriptors::from_fabric(&ref_build.fabric)
        .with_plane_contracts(expected.plane_contracts.iter().cloned());
    let bridges = summarize_no_bridges(&graph, &descriptors);

    let before = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let built =
        model_store::physical::build_archive(&source, output.path(), Default::default(), false)
            .unwrap();
    assert_eq!(built.checks.producer, expected);
    let bridge_row = built
        .checks
        .report
        .checks()
        .iter()
        .find(|c| c.check_name() == "graph.no_bridges")
        .unwrap();
    assert_eq!(
        serde_json::to_value(bridge_row).unwrap(),
        serde_json::to_value(word_no_bridges(&bridges)).unwrap()
    );
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let reopened = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(reopened.disclosures().unwrap(), expected);
    assert!(!reopened.checks.is_empty());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn a_mixed_domain_and_listed_trunk_contract_reopens_with_flat_findings_and_cuts() {
    use fabric_engine::{model_store, verilog_isolation::compose_saved_contracts};
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_bridges, word_no_bridges},
    };

    let dir = copy_of("dual-rail-clos");
    let contract = dir.path().join("constraints-contract.tcl");
    let script = std::fs::read_to_string(&contract).unwrap();
    let first = script.find("foreach plane").unwrap();
    let last = script.find("set c [create_contract").unwrap();
    let mixed = format!(
        "{}set_property RT_PLANE_FROM_DOMAIN [get_domains plane_a] [create_plane rail_a]\n\
         set_property RT_PLANE_ELEMENTS [get_cells {{hall/planes[1]/trunks[0]/trunk}}] [create_plane rail_b]\n{}",
        &script[..first],
        &script[last..]
    );
    std::fs::write(
        &contract,
        format!("{mixed}\nset_property RT_CONTRACT_SEVERITY warning $c\n"),
    )
    .unwrap();
    let ref_build = compile_dir(&dir).unwrap();
    let expected = ref_build.checks.producer.clone();
    assert!(!expected.isolation_findings.is_empty());
    assert!(!expected.plane_contracts[0].cuts.is_empty());
    let (graph, _) = fabric_verify::generators::build_graph_from_def_with_scope(
        &ref_build.fabric,
        fabric_engine::native_reachability_scope_contract(&ref_build.fabric).unwrap(),
    )
    .unwrap();
    let domain = DomainDescriptors::from_fabric(&ref_build.fabric)
        .with_plane_contracts(expected.plane_contracts.iter().cloned());
    let bridges = summarize_no_bridges(&graph, &domain);

    let before = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &dir.path().join("design.json"),
        output.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let bridge_row = built
        .checks
        .report
        .checks()
        .iter()
        .find(|c| c.check_name() == "graph.no_bridges")
        .unwrap();
    assert_eq!(
        serde_json::to_value(bridge_row).unwrap(),
        serde_json::to_value(word_no_bridges(&bridges)).unwrap()
    );

    std::fs::write(&contract, mixed).unwrap();
    let fail_out = tempfile::tempdir().unwrap();
    let error = model_store::physical::build_archive(
        &dir.path().join("design.json"),
        fail_out.path(),
        Default::default(),
        false,
    )
    .err()
    .unwrap();
    assert!(format!("{error:#}").contains("plane contract"), "{error:#}");

    drop(dir);
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let reopened = model_store::physical::load_for_graph(&db).unwrap();
    let disclosures = reopened.disclosures().unwrap();
    assert_eq!(disclosures, expected);
    assert_dual_rail_power_scopes(&reopened, &disclosures);
    assert!(!reopened.checks.is_empty());
    let rederived = compose_saved_contracts(&reopened).unwrap().unwrap();
    assert_eq!(rederived.contracts, expected.plane_contracts);
    assert_eq!(rederived.findings, expected.isolation_findings);
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn derived_planes_replay_scoped_elements_but_can_only_name_one_domain() {
    use fabric_engine::{model_store, verilog_isolation::compose_saved_contracts};
    use fabric_model::isolation::IsolationFindingKind;

    let dir = copy_of("dual-rail-clos");
    let selector = dir.path().join("constraints-contract.tcl");
    let original = std::fs::read_to_string(&selector).unwrap();
    let controls = format!("{original}\nset_property RT_CONTRACT_SEVERITY warning $c\n");
    let literal = r#"
set_property RT_PLANE_ELEMENTS [get_cells {hall/planes[1]/trunks[0]/trunk}] [get_planes rail_a]
"#;
    let scoped = r#"
current_block px_hall {
    set_property RT_PLANE_ELEMENTS [get_cells {planes[1]/trunks[0]/trunk}] [get_planes rail_a]
}
"#;
    std::fs::write(&selector, format!("{controls}{literal}")).unwrap();
    let expected = compile_dir(&dir).unwrap().isolation_constraints();
    assert!(expected.findings.iter().any(|finding| {
        finding.kind == IsolationFindingKind::SharedElement
            && finding.message.contains("hall/planes[1]/trunks[0]/trunk")
    }));
    std::fs::write(&selector, format!("{controls}{scoped}")).unwrap();
    let manifest = dir.path().join("design.json");
    let before = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&manifest, output.path(), Default::default(), false)
            .unwrap();
    assert!(sealed.seal.graph.is_none());
    assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
    assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);
    for (adverse, diagnostic) in [
        (
            "current_block px_hall { create_plane not_root }",
            "create_plane is not supported inside current_block yet",
        ),
        (
            "current_block px_hall {\n \
             create_network_domain local\n \
             set_property RT_PLANE_FROM_DOMAIN [get_domains local] [get_planes rail_a]\n\
             }",
            "a target of RT_PLANE_FROM_DOMAIN must be an object of the current_block body",
        ),
    ] {
        std::fs::write(&selector, format!("{controls}\n{adverse}\n")).unwrap();
        let fail_out = tempfile::tempdir().unwrap();
        let ordinary = model_store::physical::build_archive(
            &manifest,
            fail_out.path(),
            Default::default(),
            false,
        )
        .err()
        .unwrap();
        assert!(format!("{ordinary:#}").contains(diagnostic), "{ordinary:#}");
    }

    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let archive = model_store::physical::load_for_graph(&db).unwrap();
    assert_eq!(compose_saved_contracts(&archive).unwrap(), Some(expected));
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn a_top_block_selector_reopens_with_the_complete_flat_report_over_budget() {
    use fabric_engine::model_store;
    use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};
    use serde_json::{json, Value};
    use std::fs;

    let stage = |selector: &str| {
        let project = copy_of("minimal-leaf-spine");
        let workspace = example("minimal-leaf-spine").join("../../..");
        let lib = project.path().join("lib");
        fs::create_dir(&lib).unwrap();
        for (source, name) in [
            ("libraries/devices/fabric.v", "fabric.v"),
            ("libraries/topologies/leaf_spine.v", "leaf_spine.v"),
            ("specifications/illustrative.json", "specifications.json"),
        ] {
            fs::copy(workspace.join(source), lib.join(name)).unwrap();
        }
        let manifest = project.path().join("design.json");
        let mut value: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        value["library_dirs"] = json!(["lib"]);
        value["specifications"] = json!(["lib/specifications.json"]);

        fs::write(&manifest, value.to_string()).unwrap();
        append(
            &project,
            "constraints.tcl",
            &format!(
                "set p [create_plane leaves]\n{selector}\n\
                set c [create_contract isolation]\n\
                set_property RT_CONTRACT_PLANES [get_planes leaves] $c\n\
                set_property RT_CONTRACT_DISJOINT {{switch}} $c"
            ),
        );
        append(
            &project,
            "constraints.tcl",
            r"create_network_domain fabric
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^hosts\[[0-7]\]/server/uplink$}] [get_domains fabric]",
        );
        project
    };
    let reference =
        stage("set_property RT_PLANE_ELEMENTS [concat [get_cells leaf_a] [get_cells leaf_b]] $p");
    let flat = compile_dir(&reference).unwrap();
    let disclosures = flat.checks.producer.clone();
    assert_eq!(
        disclosures.plane_contracts[0]
            .plane_switches
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["leaf_a", "leaf_b"]
    );
    let (graph, _graph_dir) = fabric_verify::generators::build_graph_from_def_with_scope(
        &flat.fabric,
        fabric_engine::native_reachability_scope_contract(&flat.fabric).unwrap(),
    )
    .unwrap();
    let (expected, _) = with_design_validation(
        DesignCheckInputs {
            fabric: &flat.fabric,
            producer: &disclosures,
        },
        graph,
        Default::default(),
        |report| Ok(json!(report.into_display_report()?.checks())),
    )
    .unwrap();

    let project = stage(
        "current_block design {\n    set_property RT_PLANE_ELEMENTS [get_cells -glob {leaf_*}] [get_planes leaves]\n}",
    );
    let before = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &project.path().join("design.json"),
        output.path(),
        Default::default(),
        false,
    )
    .unwrap();
    project.close().unwrap();
    assert_eq!(built.checks.producer, disclosures);
    assert_eq!(json!(built.checks.report.checks()), expected);

    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let reopened = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(reopened.disclosures().unwrap(), disclosures);
    assert!(!reopened.checks.is_empty());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn derived_planes_use_the_exports_of_repeated_composite_switches() {
    use fabric_engine::model_store;
    use fabric_model::normalized::Table;
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_bridges, word_no_bridges},
    };

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/composite-switch");
    let project = tempfile::tempdir().unwrap();
    for name in ["design.json", "devices.json"] {
        std::fs::copy(fixture.join(name), project.path().join(name)).unwrap();
    }
    let authored = std::fs::read_to_string(fixture.join("design.v")).unwrap();
    assert!(authored.contains("module design;"));
    let authored = authored.replace("module design;", "module branch;");
    std::fs::write(
        project.path().join("design.v"),
        format!("{authored}\nmodule design; branch first(); branch second(); endmodule\n"),
    )
    .unwrap();
    std::fs::write(
        project.path().join("planes.tcl"),
        r#"foreach branch {first second} {
    create_network_domain $branch
    set_property RT_REACHABILITY_TERMINALS [get_pins -regexp [format {^%s/[ab]/nic$} $branch]] [get_domains $branch]
    set_property RT_PLANE_FROM_DOMAIN [get_domains $branch] [create_plane $branch]
}
set c [create_contract separated]
set_property RT_CONTRACT_PLANES [get_planes -glob {*}] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
"#,
    )
    .unwrap();
    let manifest = project.path().join("design.json");
    let mut input: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    input["constraints"] = serde_json::json!(["planes.tcl"]);
    std::fs::write(&manifest, input.to_string()).unwrap();
    let flat = phys::build(&manifest).unwrap();
    let expected = flat.checks.producer.clone();
    let expected_iso = flat.isolation_constraints();
    assert!(expected.isolation_findings.is_empty());
    assert_eq!(expected.plane_contracts[0].endpoints, 4);
    assert_eq!(
        expected.plane_contracts[0]
            .plane_switches
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["first/t", "second/t"]
    );
    let (graph, _output) = fabric_verify::generators::build_graph_from_def_with_scope(
        &flat.fabric,
        fabric_engine::native_reachability_scope_contract(&flat.fabric).unwrap(),
    )
    .unwrap();
    let domains = DomainDescriptors::from_fabric(&flat.fabric)
        .with_plane_contracts(expected.plane_contracts.iter().cloned());
    let bridges = summarize_no_bridges(&graph, &domains);
    let fabric_analysis::check_summary::BridgeSummary::Assessed(facts) = &bridges else {
        panic!("the graph must assess the internal conductors");
    };
    for branch in ["first", "second"] {
        for end in ["a", "b"] {
            let label = format!("{branch}/t/link/attachment/{end}");
            let index = facts
                .fabric_sample
                .iter()
                .position(|edge| edge == &label)
                .unwrap_or_else(|| panic!("missing physical bridge {label}: {facts:?}"));
            assert_eq!(facts.fabric_sample_lost_pairs[index], 1, "{label}");
        }
    }

    let before = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let built =
        model_store::physical::build_archive(&manifest, output.path(), Default::default(), false)
            .unwrap();
    project.close().unwrap();
    assert_eq!(built.checks.producer, expected);
    let bridge_row = built
        .checks
        .report
        .checks()
        .iter()
        .find(|c| c.check_name() == "graph.no_bridges")
        .unwrap();
    assert_eq!(
        serde_json::to_value(bridge_row).unwrap(),
        serde_json::to_value(word_no_bridges(&bridges)).unwrap()
    );

    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let reopened = model_store::physical::load_for_graph(&db).unwrap();
    assert_eq!(
        fabric_engine::verilog_isolation::compose_saved_contracts(&reopened).unwrap(),
        Some(expected_iso)
    );

    let mut cut = reopened;
    let (_, tray) = cut
        .model
        .rows
        .iter_mut()
        .find(|(key, _)| key.table == Table::TopoInstances)
        .unwrap();
    let links = tray["topology"]["links"].as_array_mut().unwrap();
    assert_eq!(links.len(), 2);
    links.remove(0);
    let error = fabric_engine::verilog_isolation::compose_saved_contracts(&cut).unwrap_err();
    assert!(
        error.to_string().contains("differs from the derivation"),
        "{error:#}"
    );

    // A genuinely different derived graph also cannot treat the split tray as crossbar.
    let sidecar = cut.graph.clone();
    let mut derived = fabric_engine::term_graph::derive(&cut).unwrap();
    for table in ["tg_cable_mode", "tg_cable_free"] {
        for row in sidecar.rows(table) {
            derived.push(table, row.clone());
        }
    }
    cut.graph = derived;
    assert_eq!(
        fabric_engine::verilog_isolation::compose_saved_contracts(&cut).unwrap(),
        None
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn repeated_routed_planes_follow_composite_device_exports() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            check_isolation_placed_ranges, compose_saved_contracts,
            compose_saved_contracts_without_lane_sharing, isolation_lane_walk_counts,
            isolation_outer_route_count,
        },
    };
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_bridges, word_no_bridges},
    };
    use std::fs;

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/composite-switch");
    let original = fs::read_to_string(fixture.join("design.v")).unwrap();
    let (parts, _) = original.split_once("module design;").unwrap();
    for swapped in [false, true] {
        let source = tempfile::tempdir().unwrap();
        for name in ["design.json", "devices.json"] {
            fs::copy(fixture.join(name), source.path().join(name)).unwrap();
        }
        let [left, right] = if swapped {
            ["{b[0], b[1]}", "a"]
        } else {
            ["a", "b"]
        };
        fs::write(
            source.path().join("design.v"),
            format!(
                "{parts}
module near(inout wire p);
    wire inside;
    host node(.nic(inside));
    lead uplink(.a(inside), .b(p));
endmodule
module design;
    wire [1:0] a, b;
    near near_a0(.p(a[0]));
    near near_a1(.p(a[1]));
    near near_b0(.p(b[0]));
    near near_b1(.p(b[1]));
    tray far_a(.port({left}));
    tray far_b(.port({right}));
endmodule"
            ),
        )
        .unwrap();
        fs::write(
            source.path().join("planes.tcl"),
            r#"foreach side {a b} {
    create_network_domain $side
    set_property RT_REACHABILITY_TERMINALS [get_pins -regexp [format {^near_%s[01]/node/nic$} $side]] [get_domains $side]
    set_property RT_PLANE_FROM_DOMAIN [get_domains $side] [create_plane $side]
}
set c [create_contract separated]
set_property RT_CONTRACT_PLANES [get_planes -glob {*} ] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
"#,
        )
        .unwrap();
        let manifest = source.path().join("design.json");
        let mut input: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        input["constraints"] = serde_json::json!(["planes.tcl"]);
        fs::write(&manifest, input.to_string()).unwrap();

        let ref_build = phys::build(&manifest).unwrap();
        let expected = ref_build.checks.producer.clone();
        let expected_iso = ref_build.isolation_constraints();
        let peers = if swapped {
            ["far_b/p0", "far_b/p1", "far_a/p1", "far_a/p0"]
        } else {
            ["far_a/p0", "far_a/p1", "far_b/p0", "far_b/p1"]
        };
        let expected_routes: Vec<_> = ["near_a0", "near_a1", "near_b0", "near_b1"]
            .into_iter()
            .zip(peers)
            .map(|(near, far)| {
                (
                    format!("{near}/node/nic"),
                    far.to_owned(),
                    vec![format!("{near}/uplink")],
                )
            })
            .collect();
        assert_eq!(
            ref_build
                .fabric
                .connections
                .iter()
                .map(|route| (
                    route.src_path.clone(),
                    route.dst_path.clone(),
                    route.segment_cable_ids.clone()
                ))
                .collect::<Vec<_>>(),
            expected_routes
        );
        assert_eq!(
            expected.plane_contracts[0].plane_switches["far_a"],
            [u32::from(swapped)]
        );
        assert_eq!(
            expected.plane_contracts[0].plane_switches["far_b"],
            [u32::from(!swapped)]
        );
        let (graph, _output) = fabric_verify::generators::build_graph_from_def_with_scope(
            &ref_build.fabric,
            fabric_engine::native_reachability_scope_contract(&ref_build.fabric).unwrap(),
        )
        .unwrap();
        let domains = DomainDescriptors::from_fabric(&ref_build.fabric)
            .with_plane_contracts(expected.plane_contracts.iter().cloned());
        let bridges = summarize_no_bridges(&graph, &domains);

        let output = tempfile::tempdir().unwrap();
        let walks = isolation_lane_walk_counts()[0];
        let outer = isolation_outer_route_count();
        let built = check_isolation_placed_ranges(|| {
            model_store::physical::build_archive(
                &manifest,
                output.path(),
                Default::default(),
                false,
            )
        })
        .unwrap();
        assert_eq!(isolation_outer_route_count() - outer, 4);
        assert_eq!(isolation_lane_walk_counts()[0] - walks, 0);
        assert_eq!(built.checks.producer, expected);
        let bridge_row = built
            .checks
            .report
            .checks()
            .iter()
            .find(|c| c.check_name() == "graph.no_bridges")
            .unwrap();
        assert_eq!(
            serde_json::to_value(bridge_row).unwrap(),
            serde_json::to_value(word_no_bridges(&bridges)).unwrap()
        );

        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let reopened = model_store::physical::load_for_graph(&db).unwrap();
        let model = &reopened.model;
        let near: Vec<_> = model
            .cells_of(model.root)
            .iter()
            .filter(|cell| cell.name.starts_with("near_"))
            .map(|cell| cell.child)
            .collect();
        assert_eq!(near.len(), 4);
        assert!(near.iter().all(|term| *term == near[0]));
        assert_eq!(model.placement_counts[&near[0]], 4);

        let walks = isolation_lane_walk_counts()[0];
        let outer = isolation_outer_route_count();
        assert_eq!(
            check_isolation_placed_ranges(|| compose_saved_contracts(&reopened)).unwrap(),
            Some(expected_iso.clone())
        );
        assert_eq!(isolation_outer_route_count() - outer, 4);
        assert_eq!(isolation_lane_walk_counts()[0] - walks, 0);
        assert_eq!(
            compose_saved_contracts_without_lane_sharing(&reopened).unwrap(),
            Some(expected_iso)
        );
    }
}

#[test]
fn two_placements_select_their_actual_parent_joined_internal_peer() {
    check_parent_joined_internal_peer(false);
    check_parent_joined_internal_peer(true);
}

fn parent_joined_internal_peer_project(
    connect_spare: bool,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    String,
    serde_json::Value,
) {
    use serde_json::{json, Value};
    use std::fs;

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/composite-switch");
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("design.json");
    let mut input: Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    input["constraints"] = json!(["planes.tcl"]);
    fs::write(&manifest, input.to_string()).unwrap();
    let rules = r#"foreach side {a b} {
    create_network_domain $side
    set_property RT_REACHABILITY_TERMINALS [get_pins -regexp [format {^near_%s[01]/node/nic$} $side]] [get_domains $side]
    set_property RT_PLANE_FROM_DOMAIN [get_domains $side] [create_plane $side]
}
set c [create_contract separated]
set_property RT_CONTRACT_PLANES [get_planes -glob {*}] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
"#;
    fs::write(dir.path().join("planes.tcl"), rules).unwrap();

    let mut catalog: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    let specifications = catalog["components"].as_array_mut().unwrap();
    let chip_mode = specifications
        .iter()
        .find(|part| part["id"] == "composite.chip.v1")
        .unwrap()["modes"][1]
        .clone();
    let tray = specifications
        .iter_mut()
        .find(|part| part["id"] == "composite.tray.v1")
        .unwrap();
    tray["modes"].as_array_mut().unwrap().push(chip_mode);
    let mut p2 = tray["terminals"][1].clone();
    p2["id"] = json!("p2");
    p2["logical_index"] = json!(2);
    p2["export"]["instance"] = json!(["h2"]);
    tray["terminals"].as_array_mut().unwrap().push(p2);
    tray["interfaces"]["port"]["binding"]["terminals"]
        .as_array_mut()
        .unwrap()
        .push(json!("p2"));
    for (ordinal, (id, component, terminal)) in [
        ("peer1", "h1", "peer"),
        ("peer2", "h2", "peer"),
        ("link_peer", "link", "b"),
    ]
    .into_iter()
    .enumerate()
    {
        tray["interfaces"][id] = json!({
            "direction":"inout", "granularity":"link",
            "binding":{"kind":"fixed","terminals":[id]}
        });
        tray["terminals"].as_array_mut().unwrap().push(json!({
            "id":id, "logical_index":ordinal + 3, "modes":["link"],
            "export":{"instance":[component],"interface":terminal,"bit":0}
        }));
    }
    if connect_spare {
        let chip = catalog["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|part| part["id"] == "composite.chip.v1")
            .unwrap();
        // A second port of the same illustrative ASIC type and mode carries
        // the fixed link. The typed parent still chooses the other link's peer.
        chip["interfaces"]["backup"] = chip["interfaces"]["peer"].clone();
        chip["interfaces"]["backup"]["binding"]["terminals"] = json!(["backup"]);
        let mut terminal = chip["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|terminal| terminal["id"] == "link")
            .unwrap()
            .clone();
        terminal["id"] = json!("backup");
        terminal["logical_index"] = json!(2);
        chip["terminals"].as_array_mut().unwrap().push(terminal);
    }
    fs::write(dir.path().join("devices.json"), catalog.to_string()).unwrap();
    let design = dir.path().join("design.v");
    let source = fs::read_to_string(fixture.join("design.v")).unwrap();
    let (definitions, _) = source.split_once("module design;").unwrap();
    let mut definitions = definitions
        .replace(
            "module tray(inout wire [1:0] port);",
            "module tray(inout wire [2:0] port, inout wire peer1, peer2, link_peer);",
        )
        .replace("wire peer0, peer1;", "wire peer0;")
        .replace(
            "chip_link link(.a(peer0), .b(peer1));",
            "chip h2(.port(port[2]), .peer(peer2));\n    chip_link link(.a(peer0), .b(link_peer));",
        );
    if connect_spare {
        definitions = definitions
            .replace("module chip(inout wire port, inout wire peer);",
                     "module chip(inout wire port, inout wire peer, inout wire backup);")
            .replace("wire peer0;", "wire peer0, fixed_a, fixed_b;")
            .replace(".peer(peer1));", ".peer(peer1), .backup(fixed_a));")
            .replace(".peer(peer2));", ".peer(peer2), .backup(fixed_b));")
            .replace("chip_link link(.a(peer0), .b(link_peer));",
                     "chip_link link(.a(peer0), .b(link_peer));\n    chip_link fixed_link(.a(fixed_a), .b(fixed_b));");
    }
    let source = format!(
        r#"{definitions}
module near(inout wire p);
    wire inside;
    host node(.nic(inside));
    lead uplink(.a(inside), .b(p));
endmodule
module design;
    wire [1:0] a, b;
    wire a1, a2, b1, b2, spare_a, spare_b, no_peer;
    near near_a0(.p(a[0]));
    near near_a1(.p(a[1]));
    near near_b0(.p(b[0]));
    near near_b1(.p(b[1]));
    tray far_a(.port({{spare_a, a[1], a[0]}}), .peer1(a1), .peer2(a2), .link_peer(a1));
    tray far_b(.port({{b[1], spare_b, b[0]}}), .peer1(b1), .peer2(b2), .link_peer(b2));
endmodule
"#
    );
    fs::write(&design, &source).unwrap();
    (dir, manifest, source, input)
}

fn check_parent_joined_internal_peer(connect_spare: bool) {
    use fabric_analysis::check_summary::PartitionSummary;
    use fabric_engine::{model_store, term_graph, verilog_isolation::compose_saved_contracts};
    use fabric_model::normalized::Table;
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{
            summarize_no_bridges, summarize_no_partitions, word_no_bridges, word_no_partitions,
        },
    };
    use serde_json::json;
    use std::fs;

    let (dir, manifest, source, input) = parent_joined_internal_peer_project(connect_spare);
    let design = dir.path().join("design.v");
    let independent = phys::build(&manifest).unwrap();
    let topology = independent.fabric.internal_topology.as_ref().unwrap();
    let peers: Vec<_> = topology
        .instances
        .iter()
        .map(|scope| {
            let contact = scope
                .topology
                .links
                .iter()
                .find(|link| link.id == "link/attachment/b")
                .unwrap();
            (
                scope.owner_path.as_str(),
                contact.to.component.as_str(),
                contact.to.port.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        peers,
        [("far_a", "h1", Some("link")), ("far_b", "h2", Some("link"))]
    );
    let expected_routes = [
        ("near_a0/node/nic", "far_a/p0"),
        ("near_a1/node/nic", "far_a/p1"),
        ("near_b0/node/nic", "far_b/p0"),
        ("near_b1/node/nic", "far_b/p2"),
    ];
    assert_eq!(
        independent
            .fabric
            .connections
            .iter()
            .map(|row| (row.src_path.as_str(), row.dst_path.as_str()))
            .collect::<Vec<_>>(),
        expected_routes
    );
    let (graph, _output) = fabric_verify::generators::build_graph_from_def_with_scope(
        &independent.fabric,
        fabric_engine::native_reachability_scope_contract(&independent.fabric).unwrap(),
    )
    .unwrap();
    let expected = independent.isolation_constraints();
    let domains = DomainDescriptors::from_fabric(&independent.fabric)
        .with_plane_contracts(expected.contracts.iter().cloned());
    let bridges = summarize_no_bridges(&graph, &domains);
    let partitions = summarize_no_partitions(&graph, &domains);
    if connect_spare {
        assert!(
            matches!(
                partitions,
                PartitionSummary::Aligned {
                    num_components: 2,
                    ..
                }
            ),
            "{partitions:?}"
        );
    } else {
        assert!(
            matches!(
                partitions,
                PartitionSummary::Mismatch {
                    num_components: 4,
                    ..
                }
            ),
            "{partitions:?}"
        );
    }
    assert_eq!(expected.contracts[0].endpoints, 4);
    assert_eq!(expected.contracts[0].pairs, 6);
    assert!(expected.findings.is_empty());

    let missing = source.replace(".link_peer(b2)", ".link_peer(no_peer)");
    fs::write(&design, &missing).unwrap();
    let bad = phys::build(&manifest).err().unwrap();
    let missing_peer = "internal link far_b/link/b needs exactly one endpoint, got 0";
    assert!(format!("{bad:#}")
        .lines()
        .last()
        .as_deref()
        .is_some_and(|s| s.starts_with(missing_peer)));

    fs::write(&design, &source).unwrap();
    fs::write(&manifest, input.to_string()).unwrap();

    let archive = tempfile::tempdir().unwrap();
    let built =
        model_store::physical::build_archive(&manifest, archive.path(), Default::default(), false)
            .unwrap();
    assert_eq!(built.checks.producer.plane_contracts, expected.contracts);
    assert_eq!(built.checks.producer.isolation_findings, expected.findings);
    let check_row = |name: &str| {
        serde_json::to_value(
            built
                .checks
                .report
                .checks()
                .iter()
                .find(|c| c.check_name() == name)
                .unwrap(),
        )
        .unwrap()
    };
    assert_eq!(
        check_row("graph.no_partitions"),
        serde_json::to_value(word_no_partitions(&partitions)).unwrap()
    );
    assert_eq!(
        check_row("graph.no_bridges"),
        serde_json::to_value(word_no_bridges(&bridges)).unwrap()
    );

    fs::write(&design, missing).unwrap();
    let bad_dir = tempfile::tempdir().unwrap();
    let bad =
        model_store::physical::build_archive(&manifest, bad_dir.path(), Default::default(), false)
            .err()
            .unwrap();
    assert!(format!("{bad:#}").contains(missing_peer), "{bad:#}");

    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let mut reopened = model_store::physical::load_for_graph(&db).unwrap();
    let model = &reopened.model;
    assert!(model.placements.is_empty());
    let variant = model.variant_term_at("far_b").unwrap();
    let alternate = model
        .rows
        .iter()
        .find(|(key, _)| key.term == variant && key.table == Table::TopoInstances)
        .unwrap()
        .1;
    let alternate = alternate["topology"]["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|link| link["id"] == "link/attachment/b")
        .unwrap();
    assert_eq!(alternate["to"]["component"], "h2");
    assert_eq!(model.placement_counts[&variant], 1);
    assert_eq!(compose_saved_contracts(&reopened).unwrap(), Some(expected));

    let expansions = model_store::flat_expansions_on_this_thread();
    let saved =
        term_graph::local_graph::LocalGraphs::from_physical_model(&reopened.model, &reopened.graph)
            .unwrap();
    let mut observed = Vec::new();
    let mut expected_ranks = Vec::new();
    for name in [
        "far_a/link/a",
        "far_b/link/a",
        "far_a/link#net",
        "far_b/link#net",
    ] {
        let (path, _, vertex) = saved
            .resolve_terminal(name)
            .unwrap_or_else(|| panic!("{name}"));
        let terminal = term_graph::physical_hops::Terminal { path, vertex };
        observed.push(term_graph::vertex_order::vertex_index(
            &reopened.model,
            &saved,
            &terminal,
            name,
        ));
        expected_ranks.push(Some(graph.vertex_by_path(name).unwrap().index()));
    }
    assert_eq!(observed, expected_ranks, "failed-conductor vertex ranks");
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);

    if connect_spare {
        // The same terminal set can have different dense ranks. Move its
        // first occurrence ahead of the fixed backup link in just far_b.
        let far_b = "far_b/link/a";
        let mut reordered = independent.fabric.clone();
        let topology = reordered.internal_topology.as_mut().unwrap();
        let far = topology
            .instances
            .iter_mut()
            .find(|scope| scope.owner_path == "far_b")
            .unwrap();
        far.topology.links.swap(0, 2);
        let (ordered, _) = fabric_verify::generators::build_graph_from_def_with_scope(
            &reordered,
            fabric_engine::native_reachability_scope_contract(&reordered).unwrap(),
        )
        .unwrap();
        let names = |graph: &fabric_graph::FabricGraph| {
            graph
                .vertices()
                .map(|vertex| vertex.path().to_owned())
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(names(&graph), names(&ordered));
        assert_ne!(
            graph.vertex_by_path(far_b).unwrap().index(),
            ordered.vertex_by_path(far_b).unwrap().index(),
        );

        let (_, alternate) = reopened
            .model
            .rows
            .iter_mut()
            .find(|(key, _)| key.term == variant && key.table == Table::TopoInstances)
            .unwrap();
        alternate["topology"]["links"]
            .as_array_mut()
            .unwrap()
            .swap(0, 2);
        let sidecar = reopened.graph.clone();
        let mut derived = term_graph::derive(&reopened).unwrap();
        for table in ["tg_cable_mode", "tg_cable_free"] {
            for row in sidecar.rows(table) {
                derived.push(table, row.clone());
            }
        }
        reopened.graph = derived;
        let graphs = term_graph::local_graph::LocalGraphs::from_physical_model(
            &reopened.model,
            &reopened.graph,
        )
        .unwrap();
        let (path, _, vertex) = graphs.resolve_terminal(far_b).unwrap();
        let terminal = term_graph::physical_hops::Terminal { path, vertex };
        assert_eq!(
            term_graph::vertex_order::vertex_index(&reopened.model, &graphs, &terminal, far_b),
            None,
            "a reordered variant cannot reuse the base term’s dense index",
        );
        return;
    }

    // Keep the physical graph derived from the changed, otherwise valid
    // topology. The bound p0/p2 pair is split if h1 replaces h2.
    let (_, row) = reopened
        .model
        .rows
        .iter_mut()
        .find(|(key, _)| key.term == variant && key.table == Table::TopoInstances)
        .unwrap();
    let b = row["topology"]["links"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|link| link["id"] == "link/attachment/b")
        .unwrap();
    b["to"]["component"] = json!("h1");
    let sidecar = reopened.graph.clone();
    let mut derived = term_graph::derive(&reopened).unwrap();
    for table in ["tg_cable_mode", "tg_cable_free"] {
        for row in sidecar.rows(table) {
            derived.push(table, row.clone());
        }
    }
    reopened.graph = derived;
    term_graph::hold_to_derivation(&reopened).unwrap();
    assert_eq!(compose_saved_contracts(&reopened).unwrap(), None);
}

#[test]
fn closed_plane_frames_share_routes_across_effective_switch_topologies() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
            isolation_closed_owner_attempts, isolation_placed_route_rows,
        },
    };
    use std::fmt::Write as _;
    use std::fs;

    let mut measured = Vec::new();
    for copies in [2, 6] {
        let (project, manifest, source, input) = parent_joined_internal_peer_project(true);
        let source = source.replace("module design;", "module frame;");
        let source = format!(
            "{source}\nmodule design;\n    genvar index;\n    generate for (index=0; index<{copies}; index=index+1) begin: copies\n        frame rack();\n    end endgenerate\nendmodule\n"
        );
        fs::write(project.path().join("design.v"), &source).unwrap();

        let mut rules = String::from(
            r#"set p [create_plane routed]
set q [create_plane observer]
set c [create_contract complete]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
set_property RT_CONTRACT_SEVERITY warning $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
"#,
        );
        for copy in 0..copies {
            for side in ["a", "b"] {
                writeln!(
                    rules,
                    "set d [create_network_domain scope_{copy}_{side}]\n\
                     set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {{^copies\\[{copy}\\]/rack/near_{side}[01]/node/nic$}}] $d"
                ).unwrap();
            }
        }
        rules.push_str(
            r#"
current_block frame {
    set_property RT_PLANE_ELEMENTS [concat [get_cells near_a0/uplink] [get_cells near_a1/uplink] [get_cells near_b0/uplink] [get_cells near_b1/uplink]] [get_planes routed]
    set_property RT_PLANE_ELEMENTS [concat [get_cells far_a] [get_cells far_b]] [get_planes observer]
}
"#,
        );
        fs::write(project.path().join("planes.tcl"), &rules).unwrap();
        let expected = phys::build(&manifest).unwrap().isolation_constraints();
        assert_eq!(expected.contracts[0].endpoints, 4 * copies);
        assert_eq!(expected.contracts[0].classes, 2 * copies);
        assert_eq!(
            expected.contracts[0].plane_switches.len() as u64,
            2 * copies
        );

        fs::write(&manifest, input.to_string()).unwrap();
        let flat = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        let start = isolation_placed_route_rows();
        let attempts = isolation_closed_owner_attempts();
        let built = model_store::physical::build_archive(
            &project.path().join("design.json"),
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let source_rows = isolation_placed_route_rows() - start;
        let source_attempts = isolation_closed_owner_attempts() - attempts;
        assert_eq!(built.checks.producer.plane_contracts, expected.contracts);
        assert_eq!(built.checks.producer.isolation_findings, expected.findings);
        project.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_for_graph(&db).unwrap();
        assert!(!saved.model.variant_contexts.is_empty());
        let start = isolation_placed_route_rows();
        let attempts = isolation_closed_owner_attempts();
        assert_eq!(
            compose_saved_contracts(&saved).unwrap().as_ref(),
            Some(&expected)
        );
        let saved_rows = isolation_placed_route_rows() - start;
        let saved_attempts = isolation_closed_owner_attempts() - attempts;
        let start = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts_without_lane_sharing(&saved)
                .unwrap()
                .as_ref(),
            Some(&expected)
        );
        let walked_rows = isolation_placed_route_rows() - start;
        assert_eq!(model_store::flat_expansions_on_this_thread(), flat);
        eprintln!("closed inherited frame copies={copies} source={source_rows} saved={saved_rows} independent-walk={walked_rows} attempts={source_attempts}/{saved_attempts}");
        assert_eq!(walked_rows as u64, 4 * copies);
        measured.push([source_rows, saved_rows, source_attempts, saved_attempts]);

        if copies == 2 {
            use fabric_engine::term_graph;
            let cut = disconnect_switch_variant(saved, "copies[0]/rack/far_b");
            term_graph::hold_to_derivation(&cut).unwrap();
            let attempts = isolation_closed_owner_attempts();
            assert_eq!(compose_saved_contracts(&cut).unwrap(), None);
            assert_eq!(isolation_closed_owner_attempts(), attempts);
        }
    }
    assert_eq!(measured, [[4, 4, 1, 1]; 2]);
}

fn disconnect_switch_variant(
    mut cut: fabric_engine::model_store::StoredModel,
    variant_path: &str,
) -> fabric_engine::model_store::StoredModel {
    // Recompute the packed graph from a variant whose actual cabled
    // ports no longer forward to one another. A valid seal cannot
    // carry the original claim into the relative fold.
    use fabric_engine::term_graph;
    use fabric_model::normalized::Table;

    let variant = cut.model.variant_term_at(variant_path).unwrap();
    let row = cut
        .model
        .rows
        .iter_mut()
        .find_map(|(key, row)| {
            (key.term == variant && key.table == Table::TopoInstances).then_some(row)
        })
        .unwrap();
    let links = row["topology"]["links"].as_array_mut().unwrap();
    links.retain(|link| {
        !link["id"]
            .as_str()
            .unwrap()
            .starts_with("fixed_link/attachment/")
    });
    let selected = links
        .iter_mut()
        .find(|link| link["id"] == "link/attachment/b")
        .unwrap();
    assert_eq!(selected["to"]["component"], "h2");
    selected["to"]["component"] = "h1".into();
    // Keep independent stored disclosures (including cable mode rows). The
    // injected defect changes only tables derived from the physical topology.
    for (table, rows) in term_graph::derive(&cut).unwrap().snapshot() {
        *cut.graph.tamper_rows_mut(&table) = rows;
    }
    cut
}

#[test]
fn open_plane_groups_preserve_inherited_switch_peers() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
            isolation_placed_route_rows,
        },
    };
    use std::{fmt::Write as _, fs};

    for copies in [2, 6] {
        let (project, manifest, source, _) = parent_joined_internal_peer_project(true);
        let (definitions, body) = source.split_once("module design;").unwrap();
        let body = body.trim_end().strip_suffix("endmodule").unwrap();
        let hdl = format!("{definitions}module design; genvar i; generate for(i=0;i<{copies};i=i+1) begin: racks\n{body}\nend endgenerate endmodule\n");
        fs::write(project.path().join("design.v"), hdl).unwrap();
        let mut rules = String::from(
            r#"
create_plane routed
create_plane observer
set_property RT_PLANE_ELEMENTS [get_cells -regexp {^racks\[[0-9]+\]/far_[ab]$}] [get_planes observer]
current_block near {
    set_property RT_PLANE_ELEMENTS [get_cells uplink] [get_planes routed]
}
set c [create_contract complete]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
set_property RT_CONTRACT_SEVERITY warning $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
"#,
        );
        for copy in 0..copies {
            for side in ["a", "b"] {
                writeln!(rules, "set d [create_network_domain scope_{copy}_{side}]\nset_property RT_REACHABILITY_TERMINALS [get_pins -regexp {{^racks\\[{copy}\\]/near_{side}[01]/node/nic$}}] $d").unwrap();
            }
        }
        fs::write(project.path().join("planes.tcl"), rules).unwrap();
        let expected = phys::build(&manifest).unwrap().isolation_constraints();
        let flat = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        let start = isolation_placed_route_rows();
        let built = model_store::physical::build_archive(
            &project.path().join("design.json"),
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let source_rows = isolation_placed_route_rows() - start;
        assert_eq!(built.checks.producer.plane_contracts, expected.contracts);
        assert_eq!(built.checks.producer.isolation_findings, expected.findings);
        project.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_for_graph(&db).unwrap();
        assert!(!saved.model.variant_contexts.is_empty());
        let start = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts(&saved).unwrap(),
            Some(expected.clone())
        );
        let saved_rows = isolation_placed_route_rows() - start;
        let start = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts_without_lane_sharing(&saved).unwrap(),
            Some(expected)
        );
        assert_eq!(isolation_placed_route_rows() - start, 4 * copies);
        assert_eq!(model_store::flat_expansions_on_this_thread(), flat);
        assert_eq!([source_rows, saved_rows], [4, 4]);
        if copies == 2 {
            let cut = disconnect_switch_variant(saved, "racks[0]/far_b");
            assert_eq!(compose_saved_contracts(&cut).unwrap(), None);
        }
    }
}

#[test]
fn latency_uses_the_actual_parent_joined_switch_routes() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;
    use fabric_validate::graph::{word_no_bridges, word_no_partitions};
    use serde_json::{json, Value};
    use std::fs;

    let (input, manifest, source, options) = parent_joined_internal_peer_project(true);
    let source = source.replace(
        ".port({spare_a, a[1], a[0]})",
        ".port({a[1], spare_a, a[0]})",
    );
    let reversed = source
        .replace(".link_peer(a1)", ".link_peer(a2)")
        .replace(".link_peer(b2)", ".link_peer(b1)");
    assert_ne!(reversed, source);
    let design = input.path().join("design.v");
    let catalog = input.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    for part in specs["components"].as_array_mut().unwrap() {
        let delay = match part["id"].as_str() {
            Some("composite.chip.v1") => 1800,
            Some("composite.link.v1") => 2300,
            _ => continue,
        };
        part["source"]["title"] = json!("Configured fixture forwarding delays");
        for mode in part["modes"].as_array_mut().unwrap() {
            mode["forwarding_latency"] = json!({"value":{"literal":delay},"unit":"picoseconds"});
        }
    }
    fs::write(catalog, specs.to_string()).unwrap();
    let rules = input.path().join("planes.tcl");
    let uncapped = fs::read_to_string(&rules).unwrap();
    let capped =
        format!("{uncapped}\nforeach side {{a b}} {{set_property RT_MAX_LATENCY_PS 30000000 [get_domains $side]}}\n",);
    let strict = capped.replace("30000000", "5000");
    let original_options = options.clone();

    let output = tempfile::tempdir().unwrap();
    let mut archives = Vec::new();
    for (case, source, expected_ps, first_failure) in [
        ("forward", source, [6150, 2050], "domain:a"),
        ("reversed", reversed, [2050, 6150], "domain:b"),
    ] {
        // Both reports use the same exported p0/p2 selection. Only the exact
        // inherited link peer changes relative to the fixed internal link.
        fs::write(&design, source).unwrap();
        fs::write(&manifest, original_options.to_string()).unwrap();
        fs::write(&rules, &capped).unwrap();
        let independent = phys::build_with(&manifest, ConstraintMode::Warn).unwrap();
        let independent_latency = independent
            .checks
            .latency
            .clone()
            .expect("capped latency bounds");
        let [a, b] = independent_latency.domains.as_slice() else {
            panic!("two independently measured placed domains are required");
        };
        assert_eq!(
            [a.domain.as_str(), b.domain.as_str()],
            ["domain:a", "domain:b"]
        );
        assert_eq!([a.worst_ps, b.worst_ps], expected_ps);
        assert!(independent_latency
            .domains
            .iter()
            .all(|d| !d.exact && !d.unstated.is_empty()));
        let independent_iso = independent.isolation_constraints();
        let (graph, _) = fabric_verify::generators::build_graph_from_def_with_scope(
            &independent.fabric,
            fabric_engine::native_reachability_scope_contract(&independent.fabric).unwrap(),
        )
        .unwrap();
        let scoped = fabric_validate::domains::DomainDescriptors::from_fabric(&independent.fabric)
            .with_plane_contracts(independent_iso.contracts.iter().cloned());
        let partitions = fabric_validate::graph::summarize_no_partitions(&graph, &scoped);
        let bridges = fabric_validate::graph::summarize_no_bridges(&graph, &scoped);

        fs::write(&rules, &strict).unwrap();
        let expected_error = phys::build_with(&manifest, ConstraintMode::Strict)
            .err()
            .expect("the longer placed route exceeds the 5,000 ps cap");
        let expected_error = format!("{expected_error:#}");
        assert!(expected_error.contains(first_failure), "{expected_error}");

        fs::write(&manifest, options.to_string()).unwrap();
        let expansions = model_store::flat_expansions_on_this_thread();
        fs::write(&rules, &uncapped).unwrap();
        let uncapped_dir = tempfile::tempdir().unwrap();
        let uncapped_build = model_store::physical::build_archive(
            &manifest,
            uncapped_dir.path(),
            ConstraintMode::Warn,
            false,
        )
        .unwrap_or_else(|error| panic!("{case} uncapped: {error:#}"));
        assert!(uncapped_build.checks.latency.is_none());
        let check_row = |report: &fabric_validate::ValidationReport, name: &str| {
            serde_json::to_value(
                report
                    .checks()
                    .iter()
                    .find(|c| c.check_name() == name)
                    .unwrap(),
            )
            .unwrap()
        };
        assert_eq!(
            check_row(&uncapped_build.checks.report, "graph.no_partitions"),
            serde_json::to_value(word_no_partitions(&partitions)).unwrap()
        );
        assert_eq!(
            check_row(&uncapped_build.checks.report, "graph.no_bridges"),
            serde_json::to_value(word_no_bridges(&bridges)).unwrap()
        );
        assert_eq!(
            uncapped_build.checks.producer.plane_contracts,
            independent_iso.contracts
        );

        fs::write(&rules, &strict).unwrap();
        let strict_dir = tempfile::tempdir().unwrap();
        let actual_error = model_store::physical::build_archive(
            &manifest,
            strict_dir.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("the effective longer layout must fail its strict cap");
        assert_eq!(format!("{actual_error:#}"), expected_error);

        fs::write(&rules, &capped).unwrap();
        let archive_dir = output.path().join(case);
        let sealed = model_store::physical::build_archive(
            &manifest,
            &archive_dir,
            ConstraintMode::Warn,
            false,
        )
        .unwrap_or_else(|error| panic!("{case} capped: {error:#}"));
        assert_eq!(sealed.checks.latency.as_ref(), Some(&independent_latency));
        assert_eq!(
            check_row(&sealed.checks.report, "graph.no_partitions"),
            serde_json::to_value(word_no_partitions(&partitions)).unwrap()
        );
        assert_eq!(
            check_row(&sealed.checks.report, "graph.no_bridges"),
            serde_json::to_value(word_no_bridges(&bridges)).unwrap()
        );
        let (_, db) = model_store::physical::open_archive(&archive_dir).unwrap();
        let loaded = model_store::physical::load_primary(&db).unwrap();
        let model = &loaded.model;
        let far_b = model.variant_term_at("far_b").unwrap();
        assert!(model.terms[&far_b].variant_of.is_some());
        let replay_dir = output.path().join(format!("{case}-replay"));
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            &replay_dir,
            ConstraintMode::Warn,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            sealed.seal.to_json().unwrap(),
            replay_seal.to_json().unwrap()
        );
        assert_eq!(
            fs::read(archive_dir.join("model.sqlite")).unwrap(),
            fs::read(replay_dir.join("model.sqlite")).unwrap()
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
        archives.push((archive_dir, model.root, independent_latency));
    }
    input.close().unwrap();
    for (archive_dir, owner, expected) in archives {
        let (_, db) = model_store::physical::open_archive(&archive_dir).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(&expected));
        let owner_bounds: Option<fabric_model::latency::LatencyBounds> = saved
            .graph
            .term_fact(i64::from(owner.0), "latency_bounds")
            .map(|t| serde_json::from_str(t).unwrap());
        assert_eq!(owner_bounds, Some(expected));
    }
}

#[test]
fn inspect_one_repeated_declaring_domain_with_two_inherited_switch_layouts() {
    use fabric_engine::{
        build::domains::domain_summaries,
        model_store,
        term_graph::{
            local_graph::{rows_from_model, LocalGraphs},
            physical_cuts::{
                bridge_domain_scopes, closed_repeated_domain_placements, scoped_bridge_facts,
            },
        },
        verilog,
    };
    use fabric_model::optical::ConstraintMode;
    use fabric_validate::graph::{word_no_bridges, word_no_partitions, word_reachability};
    use serde_json::{json, Value};
    use std::fs;

    let (input, manifest, source, options) = parent_joined_internal_peer_project(true);
    let (definitions, _) = source.split_once("module design;").unwrap();
    let variation = format!(
        r#"{definitions}
module lane(inout wire peer1, peer2, chosen);
    wire [1:0] contacts;
    wire spare;
    near n0(.p(contacts[0]));
    near n1(.p(contacts[1]));
    tray far(.port({{contacts[1], spare, contacts[0]}}),
             .peer1(peer1), .peer2(peer2), .link_peer(chosen));
endmodule
module design;
    wire a1, a2, b1, b2;
    lane alpha(.peer1(a1), .peer2(a2), .chosen(a1));
    lane beta(.peer1(b1), .peer2(b2), .chosen(b2));
endmodule
"#
    );
    let design = input.path().join("design.v");
    fs::write(&design, &variation).unwrap();
    let catalog = input.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    for part in specs["components"].as_array_mut().unwrap() {
        let delay = match part["id"].as_str() {
            Some("composite.chip.v1") => 1800,
            Some("composite.link.v1") => 2300,
            _ => continue,
        };
        part["source"]["title"] = json!("Configured fixture forwarding delays");
        for mode in part["modes"].as_array_mut().unwrap() {
            mode["forwarding_latency"] = json!({"value":{"literal":delay},"unit":"picoseconds"});
        }
    }
    fs::write(catalog, specs.to_string()).unwrap();
    let rules = input.path().join("planes.tcl");
    let uncapped = r#"current_block lane {
        create_network_domain circuit
        set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins n0/node/nic] {*}[get_pins n1/node/nic]] [get_domains circuit]
    }
"#;
    let capped = uncapped.replace(
        "create_network_domain circuit",
        "create_network_domain circuit
set_property RT_MAX_LATENCY_PS 30000000 [get_domains circuit]",
    );
    let strict = capped.replace("30000000", "5000");
    let original = options.clone();

    let output = tempfile::tempdir().unwrap();
    let mut archives = Vec::new();
    let reversed = variation
        .replace(".chosen(a1)", ".chosen(a2)")
        .replace(".chosen(b2)", ".chosen(b1)");
    assert_ne!(variation, reversed);
    let banks = |source: &str| {
        format!(
            "{}\nmodule design; pair west(); pair east(); endmodule\n",
            source.replace("module design;", "module pair;")
        )
    };
    let repeated = banks(&variation);
    let repeated_reversed = banks(&reversed);

    for (name, source, latency, first, peers, placements) in [
        (
            "forward",
            &variation,
            [6150, 2050],
            "alpha",
            ["peer1", "peer2"],
            &[""][..],
        ),
        (
            "reversed",
            &reversed,
            [2050, 6150],
            "beta",
            ["peer2", "peer1"],
            &[""][..],
        ),
        (
            "weighted",
            &repeated,
            [6150, 2050],
            "alpha",
            ["peer1", "peer2"],
            &["east/", "west/"][..],
        ),
        (
            "weighted reversed",
            &repeated_reversed,
            [2050, 6150],
            "beta",
            ["peer2", "peer1"],
            &["east/", "west/"][..],
        ),
    ] {
        fs::write(&design, source).unwrap();
        fs::write(&manifest, original.to_string()).unwrap();
        fs::write(&rules, &capped).unwrap();
        let independent = phys::build_with(&manifest, ConstraintMode::Warn)
            .unwrap_or_else(|error| panic!("{name} independent: {error:#}"));
        let copies = placements.len() as u64;
        let domain_key = |placement: &str, name: &str| {
            format!(
                "domain:{}",
                fabric_verilog::identity::escape(&format!("{placement}{name}:circuit"))
            )
        };
        let expected_bounds = independent
            .checks
            .latency
            .clone()
            .expect("capped latency bounds");
        let measured = &expected_bounds.domains;
        assert_eq!(measured.len(), 2);
        assert_eq!(measured[0].domain, domain_key(placements[0], "alpha"));
        assert_eq!(measured[1].domain, domain_key(placements[0], "beta"));
        assert_eq!([measured[0].worst_ps, measured[1].worst_ps], latency);
        assert_eq!(
            [measured[0].instances, measured[1].instances],
            [copies, copies]
        );
        let (graph, _) = fabric_verify::generators::build_graph_from_def_with_scope(
            &independent.fabric,
            fabric_engine::native_reachability_scope_contract(&independent.fabric).unwrap(),
        )
        .unwrap();
        assert_eq!(graph.vertices().count() as u64, 38 * copies);
        for (owner, peer) in placements.iter().flat_map(|prefix| {
            ["alpha", "beta"]
                .into_iter()
                .map(move |owner| format!("{prefix}{owner}"))
                .zip(peers)
        }) {
            let outlet = graph
                .vertex_by_path(&format!("{owner}/far/link_peer"))
                .unwrap();
            let mut neighbors = outlet
                .neighbors()
                .map(|v| v.path().to_string())
                .collect::<Vec<_>>();
            neighbors.sort();
            assert_eq!(
                neighbors,
                [
                    format!("{owner}/far/link#net"),
                    format!("{owner}/far/{peer}")
                ]
            );
        }
        let domains = fabric_validate::domains::DomainDescriptors::from_fabric(&independent.fabric);
        let partitions = fabric_validate::graph::summarize_no_partitions(&graph, &domains);
        let bridges = fabric_validate::graph::summarize_no_bridges(&graph, &domains);
        let full_mesh = fabric_validate::graph::summarize_full_mesh_reachability(&graph, &domains);
        let fabric_only =
            fabric_validate::graph::summarize_fabric_only_reachability(&graph, &domains);
        let fabric_analysis::check_summary::PartitionSummary::Aligned {
            ref component_sizes,
            ..
        } = partitions
        else {
            panic!("{partitions:?}");
        };
        assert_eq!(component_sizes, &vec![19; 2 * placements.len()]);
        let fabric_analysis::check_summary::BridgeSummary::Assessed(ref facts) = bridges else {
            panic!("{bridges:?}");
        };
        assert_eq!(
            (
                facts.fabric_total,
                facts.losing_total,
                facts.attachment_total,
                facts.shared_risk_segments
            ),
            (
                20 * copies as usize,
                14 * copies as usize,
                4 * copies as usize,
                0
            )
        );

        fs::write(&rules, &strict).unwrap();
        fs::write(&manifest, options.to_string()).unwrap();
        let expansions = model_store::flat_expansions_on_this_thread();
        let strict_dir = tempfile::tempdir().unwrap();
        let actual = model_store::physical::build_archive(
            &manifest,
            strict_dir.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .unwrap();
        let actual = format!("{actual:#}");
        assert!(
            actual.contains(&domain_key(placements[0], first)),
            "{actual}"
        );

        let short = capped.replace(
            "set_property RT_MAX_LATENCY_PS",
            "set_property RT_MAX_HOP_COUNT 1 [get_domains circuit]\nset_property RT_MAX_LATENCY_PS",
        );
        fs::write(&rules, short).unwrap();
        let short_dir = tempfile::tempdir().unwrap();
        let actual = model_store::physical::build_archive(
            &manifest,
            short_dir.path(),
            ConstraintMode::Warn,
            false,
        )
        .err()
        .unwrap();
        let actual = format!("{actual:#}");
        assert!(
            actual.contains(&domain_key(placements[0], "alpha")),
            "{actual}"
        );

        for (state, clauses) in [("uncapped", uncapped), ("capped", capped.as_str())] {
            fs::write(&rules, clauses).unwrap();
            let archive_dir = output.path().join(format!("{name}-{state}"));
            let sealed = model_store::physical::build_archive(
                &manifest,
                &archive_dir,
                ConstraintMode::Warn,
                false,
            )
            .unwrap_or_else(|error| panic!("{name} {state}: {error:#}"));
            let check_row = |check_name: &str| {
                serde_json::to_value(
                    sealed
                        .checks
                        .report
                        .checks()
                        .iter()
                        .find(|c| c.check_name() == check_name)
                        .unwrap(),
                )
                .unwrap()
            };
            assert_eq!(
                check_row("graph.no_partitions"),
                serde_json::to_value(word_no_partitions(&partitions)).unwrap()
            );
            assert_eq!(
                check_row("graph.no_bridges"),
                serde_json::to_value(word_no_bridges(&bridges)).unwrap()
            );
            assert_eq!(
                check_row("graph.full_mesh_reachability"),
                serde_json::to_value(word_reachability(&full_mesh)).unwrap()
            );
            assert_eq!(
                check_row("graph.fabric_only_reachability"),
                serde_json::to_value(word_reachability(&fabric_only)).unwrap()
            );
            assert_eq!(
                sealed.checks.latency.as_ref(),
                (state == "capped").then_some(&expected_bounds)
            );
            if copies == 2 && state == "capped" {
                use fabric_engine::build::{self, BuildCx};
                use fabric_verilog::{elaborate::Elaborator, project::Project};

                let project = Project::load(&manifest).unwrap();
                let (registry, _) = verilog::read_specifications(&project).unwrap();
                let mut blocks = Elaborator::default()
                    .elaborate_blocks(&project, &Default::default())
                    .unwrap();
                blocks.order_term_cells().unwrap();
                let scoped = build::scoped::evaluate(&project, &blocks).unwrap();
                let cx = BuildCx::new(&blocks, &registry)
                    .unwrap()
                    .with_scoped(&scoped);
                let model = build::term_lower(&cx).unwrap();
                assert_eq!(cx.claim_placement_listings(), 0);
                let rows = build::design_rows::design_rows(&cx, &model)
                    .unwrap()
                    .summaries()
                    .unwrap();
                assert_eq!(rows.partitions, partitions);
                assert_eq!(rows.bridges, bridges);
                assert_eq!(rows.full_mesh, full_mesh);
                assert_eq!(rows.fabric_only, fabric_only);
                assert_eq!(cx.claim_placement_listings(), 0);
            }
            let (_, db) = model_store::physical::open_archive(&archive_dir).unwrap();
            let loaded = model_store::physical::load_primary(&db).unwrap();
            let model = &loaded.model;
            let cases = domain_summaries(model, model).unwrap();
            let [class] = cases.as_slice() else {
                panic!("{cases:?}")
            };
            assert_eq!((class.count, class.members), (2 * u128::from(copies), 2));
            let beta = model
                .variant_term_at(&format!("{}beta", placements[0]))
                .unwrap();
            assert_eq!(model.terms[&beta].variant_of, Some(class.term));
            assert_eq!(
                (model.variant_count(class.term), model.variant_count(beta)),
                (u128::from(copies), u128::from(copies))
            );

            let replay_dir = output.path().join(format!("{name}-{state}-replay"));
            let replay_seal = model_store::physical::rebuild_matching(
                &manifest,
                &replay_dir,
                ConstraintMode::Warn,
                &sealed.seal,
            )
            .unwrap();
            assert_eq!(
                sealed.seal.to_json().unwrap(),
                replay_seal.to_json().unwrap()
            );
            assert_eq!(
                fs::read(archive_dir.join("model.sqlite")).unwrap(),
                fs::read(replay_dir.join("model.sqlite")).unwrap()
            );
            archives.push((
                archive_dir,
                class.term,
                sealed.checks.latency.clone(),
                u128::from(copies),
            ));
        }
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }

    // The first lane now selects the wrong ASIC for its second member.
    // Both scopes keep exactly the same membership and the same weight.
    let wrong = variation.replace("    chip_link fixed_link(.a(fixed_a), .b(fixed_b));\n", "");
    assert_ne!(wrong, variation);
    for (source, placement) in [(banks(&wrong), "east/"), (wrong, "")] {
        fs::write(&design, source).unwrap();
        fs::write(&manifest, options.to_string()).unwrap();
        fs::write(&rules, uncapped).unwrap();
        let bad_dir = tempfile::tempdir().unwrap();
        let actual = model_store::physical::build_archive(
            &manifest,
            bad_dir.path(),
            ConstraintMode::Warn,
            false,
        )
        .err()
        .unwrap();
        let actual = format!("{actual:#}");
        assert!(
            actual.contains(&format!("{placement}alpha/n0/node/nic"))
                && actual.contains("unreachable"),
            "{actual}"
        );
    }

    input.close().unwrap();
    for (archive_dir, owner, expected, copies) in archives {
        let (_, db) = model_store::physical::open_archive(&archive_dir).unwrap();
        let saved = model_store::physical::load_for_graph(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap(), expected);
        let owner_bounds: Option<fabric_model::latency::LatencyBounds> = saved
            .graph
            .term_fact(i64::from(owner.0), "latency_bounds")
            .map(|t| serde_json::from_str(t).unwrap());
        assert_eq!(owner_bounds, expected);
        if expected.is_some() {
            let hop: Vec<fabric_engine::build::hop_bound::HopFact> = serde_json::from_str(
                saved
                    .graph
                    .term_fact(i64::from(owner.0), "hop_bounds")
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(hop.len(), 2);
            assert_eq!([hop[0].instances, hop[1].instances], [copies; 2]);
            assert_eq!([hop[0].order, hop[1].order], [0, 1]);
            assert_eq!([hop[0].terminals, hop[1].terminals], [2, 2]);
        }
        let stored = &saved;
        let model = &stored.model;
        let rows = rows_from_model(model, &stored.graph).unwrap();
        let actual = LocalGraphs::from_rows(&rows, i64::from(model.root.0)).unwrap();
        assert!(closed_repeated_domain_placements(model, &actual, &rows).unwrap());
        let scopes = bridge_domain_scopes(model, &actual, &rows)
            .unwrap()
            .unwrap();
        let cuts = scoped_bridge_facts(&actual, 10, true, &scopes).unwrap();
        assert_eq!(
            (
                cuts.fabric,
                cuts.losing,
                cuts.attachment,
                cuts.shared_segments
            ),
            (20 * copies, 14 * copies, 4 * copies, 0)
        );
    }
}

#[test]
fn sparse_inherited_routes_keep_exact_layouts_and_placed_witnesses() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;
    use serde_json::{json, Value};
    use std::fs;

    let (input, manifest, source, options) = parent_joined_internal_peer_project(true);
    let (definitions, _) = source.split_once("module design;").unwrap();
    let direct = format!(
        r#"{definitions}
module lane(inout wire peer1, peer2, chosen);
    wire [1:0] contacts;
    wire spare;
    near n0(.p(contacts[0]));
    near n1(.p(contacts[1]));
    tray far(.port({{contacts[1], spare, contacts[0]}}),
             .peer1(peer1), .peer2(peer2), .link_peer(chosen));
endmodule
module design;
    wire a1,a2,b1,b2,c1,c2,d1,d2;
    lane alpha(.peer1(a1), .peer2(a2), .chosen(a1));
    lane beta(.peer1(b1), .peer2(b2), .chosen(b2));
    lane gamma(.peer1(c1), .peer2(c2), .chosen(c1));
    lane delta(.peer1(d1), .peer2(d2), .chosen(d2));
endmodule
"#
    );
    let design = input.path().join("design.v");
    let catalog = input.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    for part in specs["components"].as_array_mut().unwrap() {
        let delay = match part["id"].as_str() {
            Some("composite.chip.v1") => 1800,
            Some("composite.link.v1") => 2300,
            _ => continue,
        };
        part["source"]["title"] = json!("Configured fixture forwarding delays");
        for mode in part["modes"].as_array_mut().unwrap() {
            mode["forwarding_latency"] = json!({"value":{"literal":delay},"unit":"picoseconds"});
        }
    }
    fs::write(&catalog, specs.to_string()).unwrap();
    let rules = input.path().join("planes.tcl");
    let capped = r#"
current_block lane {
    create_network_domain circuit
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins n0/node/nic] {*}[get_pins n1/node/nic]] [get_domains circuit]
    set_property RT_MAX_LATENCY_PS 30000000 [get_domains circuit]
}
"#;
    let six = direct.replace(
        "lane delta(.peer1(d1), .peer2(d2), .chosen(d2));",
        "lane delta(.peer1(d1), .peer2(d2), .chosen(d2));
    wire e1,e2,z1,z2;
    lane epsilon(.peer1(e1), .peer2(e2), .chosen(e1));
    lane zeta(.peer1(z1), .peer2(z2), .chosen(z2));",
    );
    let cases = [
        (direct.clone(), vec![6150, 2050, 2050, 6150], "alpha"),
        (
            direct
                .replace(".chosen(a1)", ".chosen(a2)")
                .replace(".chosen(b2)", ".chosen(b1)")
                .replace(".chosen(c1)", ".chosen(c2)")
                .replace(".chosen(d2)", ".chosen(d1)"),
            vec![2050, 6150, 6150, 2050],
            "beta",
        ),
        (six, vec![6150, 2050, 2050, 6150, 6150, 2050], "alpha"),
    ];
    let bounded = options.clone();

    let archive = tempfile::tempdir().unwrap();
    let mut saved = Vec::new();
    for (i, (source, wanted, first)) in cases.into_iter().enumerate() {
        fs::write(&design, source).unwrap();
        fs::write(&manifest, bounded.to_string()).unwrap();
        fs::write(&rules, capped).unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let archive_dir = archive.path().join(format!("{i}"));
        let sealed = model_store::physical::build_archive(
            &manifest,
            &archive_dir,
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        let count = (wanted.len() / 2) as u64;
        let compact = sealed
            .checks
            .latency
            .clone()
            .expect("capped latency bounds");
        assert_eq!(
            compact
                .domains
                .iter()
                .map(|row| row.instances)
                .collect::<Vec<_>>(),
            [count, count],
            "each effective layout retains its exact occupied root ranks"
        );
        assert_eq!(
            compact
                .domains
                .iter()
                .map(|row| row.worst_ps)
                .collect::<Vec<_>>(),
            [wanted[0], wanted[1]]
        );
        for (row, name) in compact.domains.iter().zip(["alpha", "beta"]) {
            assert!(row.domain.contains(name), "{}", row.domain);
            assert!(row
                .classes
                .iter()
                .flat_map(|class| &class.contributions)
                .any(|part| part.instance.starts_with(&format!("{name}/far/"))));
        }
        let (_, db) = model_store::physical::open_archive(&archive_dir).unwrap();
        let loaded = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(loaded.latency_bounds().unwrap().as_ref(), Some(&compact));
        assert_eq!(
            compact.domains.iter().map(|d| d.instances).sum::<u64>(),
            wanted.len() as u64
        );
        let replay_dir = archive.path().join(format!("{i}-again"));
        assert_eq!(
            model_store::physical::rebuild_matching(
                &manifest,
                &replay_dir,
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal
        );
        saved.push((archive_dir, compact));

        fs::write(&rules, capped.replace("30000000", "5000")).unwrap();
        let bad_dir = tempfile::tempdir().unwrap();
        let actual_error = model_store::physical::build_archive(
            &manifest,
            bad_dir.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .unwrap();
        let actual_error = format!("{actual_error:#}");
        assert!(
            actual_error.contains(&format!("{first}/")),
            "{actual_error}"
        );
    }
    input.close().unwrap();
    for (archive_dir, bounds) in saved {
        let (_, db) = model_store::physical::open_archive(&archive_dir).unwrap();
        assert_eq!(
            model_store::physical::load_primary(&db)
                .unwrap()
                .latency_bounds()
                .unwrap(),
            Some(bounds)
        );
    }
}
