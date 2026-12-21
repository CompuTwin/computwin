#![cfg(feature = "verilog")]
//! RT-ARCH-124: explicitly permitted port-pool assignment is a resolved choice.
//!
//! Every case is compared with an independent exhaustive oracle written here,
//! not with the engine's matching code: it enumerates every injective pool
//! assignment, applies the authored hard obligations (pins, connector equality,
//! mode intersection, exact required mode), then ranks feasible assignments by
//! ordered objectives and canonical `(owner, interface, position)` terminal order.
use fabric_engine::verilog_resolution::ResolutionFailure;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const TERMINALS: [&str; 3] = ["p0", "p1", "p2"];
/// Slots in canonical owner/interface/position order: left[0], left[1], right[0], right[1].
const SLOTS: [&str; 4] = [
    "left/uplink[0]",
    "left/uplink[1]",
    "right/uplink[0]",
    "right/uplink[1]",
];
const CABLE_MODES: [&str; 2] = ["eth100", "eth200"];

/// Authored terminal facts: (connector, supported modes).
fn terminal_facts(terminal: &str) -> (&'static str, &'static [&'static str]) {
    match terminal {
        "p0" => ("LcDuplex", &["eth100"]),
        "p1" => ("LcDuplex", &["eth100", "eth200"]),
        "p2" => ("Mpo12", &["eth200"]),
        _ => unreachable!(),
    }
}

fn mode(id: &str, rate: u64) -> Value {
    json!({"id":id,"protocol":"ethernet","rate_bps":{"literal":rate},"lanes":{"literal":1}})
}

fn project(script: &str, objectives: &[&str]) -> tempfile::TempDir {
    project_with_kind(script, objectives, false)
}

fn computer_project(script: &str, objectives: &[&str]) -> tempfile::TempDir {
    project_with_kind(script, objectives, true)
}

fn project_with_kind(script: &str, objectives: &[&str], as_computer: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"(* blackbox, rt_spec = "example.pool-server.v1" *)
module server(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design;
    wire [1:0] left_end, right_end;
    server left(.uplink(left_end));
    server right(.uplink(right_end));
    fiber cable0(.a(left_end[0]), .b(right_end[0]));
    fiber cable1(.a(left_end[1]), .b(right_end[1]));
endmodule
"#,
    )
    .unwrap();
    let terminals: Vec<Value> = TERMINALS
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let (connector, modes) = terminal_facts(id);
            json!({"id":id,"logical_index":index,"modes":modes,"connector":connector})
        })
        .collect();
    let fiber_terminal = |id: &str| json!({"id":id,"modes":CABLE_MODES,"connector":"LcDuplex"});
    let fixed = |id: &str| json!({"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":[id]},"required":true});
    let source = json!({"title":"Illustrative pool fixture","reference":"fixture","revision":"1"});
    let mut endpoint = json!({
        "id":"example.pool-server.v1","revision":"1","kind": if as_computer { "computer" } else { "switch" },"source":source,
        "interfaces":{"uplink":{"direction":"inout","granularity":"link",
           "binding":{"kind":"pool","width":2,"allowed":TERMINALS},"required":true}},
        "terminals":terminals,
        "modes":[mode("eth100",100_000_000_000),mode("eth200",200_000_000_000)],
        "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}
    });
    if !as_computer {
        endpoint["switch_tier"] = json!("leaf");
    }
    let specifications = json!({
        "format":"computwin.specifications.v1",
        "components":[
            endpoint,
            {"id":"example.fiber.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":fixed("a"),"b":fixed("b")},
             "terminals":[fiber_terminal("a"),fiber_terminal("b")],
             "modes":[mode("eth100",100_000_000_000),mode("eth200",200_000_000_000)],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}}
        ]
    });
    fs::write(
        dir.path().join("devices.json"),
        serde_json::to_vec_pretty(&specifications).unwrap(),
    )
    .unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    let manifest = json!({
        "format":"computwin.design.v1","top":"design","sources":["design.v"],
        "include_dirs":[],"library_dirs":[],"defines":{},
        "specifications":["devices.json"],"constraints":["constraints.tcl"],
        "parameters":{},"parameter_domains":{},"objectives":objectives,
        // Authored budgets keep these exhaustive oracles about semantics, not
        // host load: under 48 concurrent test processes the default 2 s Tcl
        // wall time was exceeded once (2001 ms), which the engine correctly
        // reported as a resource limit. A budget admits work, never facts.
        "resource_budgets":{"constraint_seconds":120,"elaboration_seconds":300}
    });
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

struct ResolvedPortModel {
    entry: std::path::PathBuf,
    seal: fabric_engine::model_store::Seal,
    stored: fabric_engine::model_store::StoredModel,
    fabric: fabric_model::FabricDef,
    resolution: fabric_engine::verilog_resolution::ResolutionEvidence,
}

impl std::fmt::Debug for ResolvedPortModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedPortModel")
            .field("entry", &self.entry)
            .finish()
    }
}

fn resolve(dir: &Path) -> anyhow::Result<ResolvedPortModel> {
    let entry = dir.join("design.v");
    let archive = tempfile::tempdir()?;
    let built = fabric_engine::model_store::physical::build_archive(
        &entry,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path())?;
    let stored = fabric_engine::model_store::physical::load_primary(&db)?;
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence = serde_json::from_value(
        fabric_engine::term_graph::producer_fact(&stored, "resolution")?
            .expect("resolution evidence"),
    )?;
    let fabric = stored.fabric()?;
    Ok(ResolvedPortModel {
        entry,
        seal: built.seal,
        stored,
        fabric,
        resolution,
    })
}

fn cable_modes_from_stored(
    stored: &fabric_engine::model_store::StoredModel,
) -> BTreeMap<String, (String, u64)> {
    #[derive(serde::Deserialize, Default)]
    struct Choices {
        #[serde(default)]
        regions: Vec<Region>,
    }
    #[derive(serde::Deserialize)]
    struct Region {
        cable_type: u32,
        axes: Vec<u64>,
        path: Vec<(i64, Vec<i64>)>,
        mode: String,
    }
    let matches_coords = |axes: &[u64], path: &[(i64, Vec<i64>)], suffix: &[u32]| -> bool {
        if path.len() != suffix.len() {
            return false;
        }
        fn check(
            dim: usize,
            axes: &[u64],
            coords: &mut Vec<i64>,
            path: &[(i64, Vec<i64>)],
            suffix: &[u32],
        ) -> bool {
            if dim == axes.len() {
                return path.iter().zip(suffix).all(|((base, coef), &actual)| {
                    let expected: i64 = *base
                        + coef
                            .iter()
                            .zip(coords.iter())
                            .map(|(a, b)| a * b)
                            .sum::<i64>();
                    expected == i64::from(actual)
                });
            }
            for v in 0..axes[dim] {
                coords.push(v as i64);
                let hit = check(dim + 1, axes, coords, path, suffix);
                coords.pop();
                if hit {
                    return true;
                }
            }
            false
        }
        check(0, axes, &mut Vec::new(), path, suffix)
    };
    let mut out = BTreeMap::new();
    let model = &stored.model;
    for (path, binding_id) in stored.component_tables().unwrap().components {
        let binding = &stored.bindings.bindings[&binding_id];
        let spec = &stored.bindings.specifications[binding["specification_id"].as_str().unwrap()];
        if spec["kind"].as_str() != Some("cable") {
            continue;
        }
        let chain_indices = model.chain_of_path(&path).unwrap();
        let mut owners = Vec::with_capacity(chain_indices.len());
        let mut cur = model.root;
        for &idx in &chain_indices {
            owners.push(cur);
            cur = model.cells_of(cur)[idx as usize].child;
        }
        let ty = cur;
        let base_ty = model.terms[&ty].variant_of.unwrap_or(ty);
        let mut found: Option<String> = None;
        for (depth, &owner) in owners.iter().enumerate() {
            if let Some(text) = stored
                .graph
                .term_fact(i64::from(owner.0), "cable_mode_choices")
            {
                let choices: Choices = serde_json::from_str(text).unwrap();
                for r in choices
                    .regions
                    .iter()
                    .filter(|r| r.cable_type == ty.0 || r.cable_type == base_ty.0)
                {
                    if matches_coords(&r.axes, &r.path, &chain_indices[depth..]) {
                        found = Some(r.mode.clone());
                    }
                }
            }
        }
        let fixed = stored
            .graph
            .term_fact(
                i64::from(ty.0),
                fabric_engine::model_store::physical::OPERATING_MODE,
            )
            .or_else(|| {
                stored.graph.term_fact(
                    i64::from(base_ty.0),
                    fabric_engine::model_store::physical::OPERATING_MODE,
                )
            })
            .map(|t| serde_json::from_str::<String>(t).unwrap());
        let modes_obj = binding["modes"].as_object().unwrap();
        let single = (modes_obj.len() == 1).then(|| modes_obj.keys().next().unwrap().clone());
        let mode = found.or(fixed).or(single).expect("selected cable mode");
        let rate_bps = modes_obj[&mode]["rate_bps"].as_u64().unwrap();
        out.insert(path, (mode, rate_bps));
    }
    out
}

/// Independent statement of one authored case.
#[derive(Debug, Clone, Default)]
struct Case {
    required: [Option<&'static str>; 2],
    pinned_left0: Option<&'static str>,
    preferred_left1: Option<&'static [&'static str]>,
    preferred_mode_cable1: Option<&'static [&'static str]>,
    objectives: Vec<&'static str>,
}
impl Case {
    fn script(&self) -> String {
        let mut script = String::new();
        for (index, required) in self.required.iter().enumerate() {
            if let Some(mode) = required {
                script.push_str(&format!(
                    "set_property RT_REQUIRE_MODE {mode} [get_nets {{left_end[{index}]}}]\n"
                ));
            }
        }
        if let Some(terminal) = self.pinned_left0 {
            script.push_str(&format!(
                "set_property RT_PHYSICAL_PORT {terminal} [get_pins {{left/uplink[0]}}]\n"
            ));
        }
        if let Some(order) = self.preferred_left1 {
            script.push_str(&format!(
                "set_property RT_PREFERRED_PORT {{{}}} [get_pins {{left/uplink[1]}}]\n",
                order.join(" ")
            ));
        }
        if let Some(order) = self.preferred_mode_cable1 {
            script.push_str(&format!(
                "set_property RT_PREFERRED_MODE {{{}}} [get_nets {{left_end[1]}}]\n",
                order.join(" ")
            ));
        }
        script
    }
}

#[derive(Debug, Clone, PartialEq)]
struct OracleCandidate {
    terminals: [&'static str; 4],
    feasible: bool,
    ranks: Vec<Vec<u64>>,
}

fn rank(order: &[&str], value: &str) -> u64 {
    order
        .iter()
        .position(|item| *item == value)
        .unwrap_or(order.len()) as u64
}

/// Enumerate every assignment consistent with pins and per-owner injectivity.
fn oracle(case: &Case) -> Vec<OracleCandidate> {
    let mut result = Vec::new();
    for l0 in TERMINALS {
        for l1 in TERMINALS {
            for r0 in TERMINALS {
                for r1 in TERMINALS {
                    if l0 == l1 || r0 == r1 {
                        continue;
                    }
                    if case.pinned_left0.is_some_and(|pin| pin != l0) {
                        continue;
                    }
                    let terminals = [l0, l1, r0, r1];
                    let mut feasible = true;
                    let mut best_mode_rank = [u64::MAX; 2];
                    for cable in 0..2 {
                        let (lc, lm) = terminal_facts(terminals[cable]);
                        let (rc, rm) = terminal_facts(terminals[2 + cable]);
                        let modes: BTreeSet<&str> = CABLE_MODES
                            .iter()
                            .copied()
                            .filter(|m| lm.contains(m) && rm.contains(m))
                            .filter(|m| case.required[cable].is_none_or(|r| r == *m))
                            .collect();
                        if lc != "LcDuplex" || rc != "LcDuplex" || modes.is_empty() {
                            feasible = false;
                            continue;
                        }
                        if cable == 1 {
                            if let Some(order) = case.preferred_mode_cable1 {
                                best_mode_rank[1] =
                                    modes.iter().map(|m| rank(order, m)).min().unwrap();
                            }
                        }
                    }
                    let ranks = case
                        .objectives
                        .iter()
                        .map(|objective| match *objective {
                            "RT_PREFERRED_PORT" => case
                                .preferred_left1
                                .map(|order| vec![rank(order, l1)])
                                .unwrap_or_default(),
                            "RT_PREFERRED_MODE" => case
                                .preferred_mode_cable1
                                .map(|_| vec![best_mode_rank[1]])
                                .unwrap_or_default(),
                            other => panic!("oracle lacks objective {other}"),
                        })
                        .collect();
                    result.push(OracleCandidate {
                        terminals,
                        feasible,
                        ranks: if feasible { ranks } else { Vec::new() },
                    });
                }
            }
        }
    }
    // TERMINALS are already in ascending order, so this is canonical order.
    assert!(result.windows(2).all(|w| w[0].terminals < w[1].terminals));
    result
}

fn oracle_selection(case: &Case, candidates: &[OracleCandidate]) -> Option<[&'static str; 4]> {
    let feasible = candidates.iter().filter(|c| c.feasible);
    if case.objectives.is_empty() {
        return feasible.map(|c| c.terminals).next();
    }
    feasible
        .min_by(|a, b| (&a.ranks, a.terminals).cmp(&(&b.ranks, b.terminals)))
        .map(|c| c.terminals)
}

fn engine_terminals(choices: &[fabric_engine::verilog_constraints::PortChoice]) -> [String; 4] {
    let mut result: [String; 4] = Default::default();
    for choice in choices {
        let index = SLOTS
            .iter()
            .position(|slot| {
                *slot == format!("{}/{}[{}]", choice.owner, choice.interface, choice.position)
            })
            .expect("port choice outside the declared pools");
        result[index] = choice.terminal.clone();
    }
    assert!(result.iter().all(|t| !t.is_empty()), "{choices:?}");
    result
}

fn realized_terminals(design: &ResolvedPortModel) -> [String; 4] {
    let mut result: [String; 4] = Default::default();
    for connection in &design.fabric.connections {
        let cable = connection.cable_name.as_deref().unwrap();
        let index = match cable {
            c if c.ends_with("cable0") => 0,
            c if c.ends_with("cable1") => 1,
            other => panic!("unexpected cable {other}"),
        };
        for path in [&connection.src_path, &connection.dst_path] {
            let (owner, terminal) = path.rsplit_once('/').unwrap();
            let slot = if owner.ends_with("left") {
                index
            } else {
                2 + index
            };
            result[slot] = terminal.to_owned();
        }
    }
    result
}

fn check(case: &Case) {
    let expected = oracle(case);
    let selection = oracle_selection(case, &expected);
    let dir = project(&case.script(), &case.objectives);
    let outcome = resolve(dir.path());
    match (selection, outcome) {
        (Some(terminals), Ok(design)) => {
            let selected = engine_terminals(&design.resolution.selected_ports);
            assert_eq!(selected, terminals.map(String::from), "{case:?}");
            assert_eq!(realized_terminals(&design), selected, "{case:?}");
            // Every evaluated candidate agrees with the independent oracle.
            let evaluated = &design.resolution.candidates;
            if case.objectives.is_empty() {
                let first = expected.iter().position(|c| c.feasible).unwrap();
                assert_eq!(evaluated.len(), first + 1, "{case:?}");
            } else {
                assert_eq!(evaluated.len(), expected.len(), "{case:?}");
            }
            for (engine, oracle) in evaluated.iter().zip(&expected) {
                assert_eq!(
                    engine_terminals(&engine.ports),
                    oracle.terminals.map(String::from)
                );
                assert_eq!(engine.feasible, oracle.feasible, "{case:?} {oracle:?}");
                if oracle.feasible {
                    assert_eq!(
                        engine.objective_ranks.as_ref(),
                        Some(&oracle.ranks),
                        "{case:?}"
                    );
                } else {
                    assert!(engine.constraint_failure.is_some(), "{case:?}");
                }
            }
            // Source-free persistence retains and rechecks the decision.
            let rebuild = tempfile::tempdir().unwrap();
            let rebuilt = fabric_engine::model_store::physical::rebuild_matching(
                &design.entry,
                rebuild.path(),
                fabric_model::optical::ConstraintMode::Strict,
                &design.seal,
            )
            .unwrap();
            assert_eq!(rebuilt, design.seal);
        }
        (None, Err(error)) => match error.downcast_ref::<ResolutionFailure>() {
            Some(ResolutionFailure::Infeasible(candidates)) => {
                assert_eq!(candidates.len(), expected.len(), "{case:?}: {error:#}");
                for (engine, oracle) in candidates.iter().zip(&expected) {
                    assert_eq!(
                        engine_terminals(&engine.ports),
                        oracle.terminals.map(String::from)
                    );
                    assert!(!engine.feasible && engine.constraint_failure.is_some());
                }
            }
            _ => panic!("{case:?}: expected exhaustive infeasibility, got {error:#}"),
        },
        (Some(terminals), Err(error)) => {
            panic!("{case:?}: oracle feasible {terminals:?}, engine failed: {error:#}")
        }
        (None, Ok(design)) => panic!(
            "{case:?}: oracle infeasible, engine selected {:?}",
            design.resolution.selected_ports
        ),
    }
}

#[test]
fn exhaustive_port_pool_oracle_matches_selection_ranking_and_infeasibility_proofs() {
    const REQUIRED: [Option<&str>; 3] = [None, Some("eth100"), Some("eth200")];
    const PINS: [Option<&str>; 3] = [None, Some("p0"), Some("p2")];
    const REVERSED: &[&str] = &["p2", "p1", "p0"];
    const ONLY_P0: &[&str] = &["p0"];
    let preferences: [(Option<&'static [&'static str]>, Vec<&str>); 4] = [
        (None, vec![]),
        (None, vec!["RT_PREFERRED_PORT"]),
        (Some(REVERSED), vec!["RT_PREFERRED_PORT"]),
        (Some(ONLY_P0), vec!["RT_PREFERRED_PORT"]),
    ];
    let mut cases = 0;
    for required0 in REQUIRED {
        for required1 in REQUIRED {
            for pin in PINS {
                for (preferred, objectives) in &preferences {
                    check(&Case {
                        required: [required0, required1],
                        pinned_left0: pin,
                        preferred_left1: *preferred,
                        preferred_mode_cable1: None,
                        objectives: objectives.clone(),
                    });
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 108);
}

/// Determinism regression (coordinator request 2026-10-19): the same authored
/// project, resolved repeatedly in fresh directories, yields byte-identical
/// persisted evidence, including the candidate order, selection and ranks.
/// Each resolution builds fresh hash maps with fresh random seeds, so any
/// iteration-order dependence in selection or tie-breaking shows up here.
#[test]
fn repeated_resolution_of_one_project_is_byte_identical() {
    const MODE: &[&str] = &["eth200", "eth100"];
    const PORT: &[&str] = &["p2", "p1", "p0"];
    for case in [
        Case {
            required: [None, Some("eth100")],
            preferred_left1: Some(PORT),
            objectives: vec!["RT_PREFERRED_PORT"],
            ..Default::default()
        },
        Case {
            preferred_left1: Some(PORT),
            preferred_mode_cable1: Some(MODE),
            objectives: vec!["RT_PREFERRED_MODE", "RT_PREFERRED_PORT"],
            ..Default::default()
        },
    ] {
        let encode = || {
            let dir = project(&case.script(), &case.objectives);
            let design = resolve(dir.path()).unwrap();
            json!({
                "resolution": design.stored.producer["resolution"],
                "fabric": design.fabric,
            })
        };
        let first = encode();
        for run in 1..6 {
            assert_eq!(encode(), first, "{case:?}: run {run} differs");
        }
    }
}

#[test]
fn ordered_mode_and_port_objectives_are_lexicographic_not_summed() {
    const MODE: &[&str] = &["eth200", "eth100"];
    const PORT: &[&str] = &["p0", "p1", "p2"];
    for objectives in [
        vec!["RT_PREFERRED_MODE", "RT_PREFERRED_PORT"],
        vec!["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"],
    ] {
        check(&Case {
            preferred_left1: Some(PORT),
            preferred_mode_cable1: Some(MODE),
            objectives,
            ..Default::default()
        });
    }
}

#[test]
fn hard_and_ranked_ports_keep_the_selected_nic_coverage_error() {
    let cases = [
        (
            "set_property RT_PHYSICAL_PORT p1 [get_pins {left/uplink[1]}]
",
            &[][..],
        ),
        (
            "set_property RT_PREFERRED_PORT {p1 p0} [get_pins {left/uplink[1]}]
",
            &["RT_PREFERRED_PORT"][..],
        ),
    ];
    for (script, objectives) in cases {
        let dir = computer_project(script, objectives);
        let archive = tempfile::tempdir().unwrap();
        let error = match fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        ) {
            Err(error) => error,
            Ok(_) => panic!("expected E2:NicCoverage failure"),
        };
        let failed = error
            .downcast_ref::<fabric_engine::model_store::physical::FailedChecks>()
            .expect("FailedChecks on NIC coverage violation");
        assert!(failed.violations.iter().any(|v| {
            v.invariant == "E2:NicCoverage" && v.message.contains(r#"["left/p2", "right/p2"]"#)
        }));
    }
}

#[test]
fn preference_change_alters_port_choice_while_hard_requirements_hold() {
    let resolve_selected = |script: &str| {
        let dir = project(script, &["RT_PREFERRED_PORT"]);
        let design = resolve(dir.path()).unwrap();
        engine_terminals(&design.resolution.selected_ports)
    };
    let hard = "set_property RT_REQUIRE_MODE eth200 [get_nets {left_end[0]}]\n";
    let first = resolve_selected(&format!(
        "{hard}set_property RT_PREFERRED_PORT {{p0 p2}} [get_pins {{left/uplink[1]}}]\n"
    ));
    let second = resolve_selected(&format!(
        "{hard}set_property RT_PREFERRED_PORT {{p2 p0}} [get_pins {{left/uplink[1]}}]\n"
    ));
    // Hard eth200 on cable0 forces p1 at both cable0 ends in both cases.
    assert_eq!(first[0], "p1");
    assert_eq!(second[0], "p1");
    assert_eq!(first[2], "p1");
    assert_eq!(second[2], "p1");
    // p2 is preferred but its Mpo12 connector cannot mate the LC cable, so the
    // preference never weakens the connector requirement: p0 is chosen.
    assert_eq!(first[1], "p0");
    assert_eq!(second[1], "p0");
    // A preference whose top choice is feasible does change the decision.
    let third =
        resolve_selected("set_property RT_PREFERRED_PORT {p1 p0} [get_pins {left/uplink[1]}]\n");
    let fourth =
        resolve_selected("set_property RT_PREFERRED_PORT {p0 p1} [get_pins {left/uplink[1]}]\n");
    assert_eq!(third[1], "p1");
    assert_eq!(fourth[1], "p0");
}

#[test]
fn invalid_preferences_and_missing_objectives_are_input_errors_not_infeasibility() {
    for (script, objectives, needle) in [
        (
            "set_property RT_PREFERRED_PORT {p0 p9} [get_pins {left/uplink[1]}]\n",
            vec!["RT_PREFERRED_PORT"],
            "outside the declared port pool",
        ),
        (
            "set_property RT_PREFERRED_PORT {p0} [get_pins {left/uplink[1]}]\n",
            vec![],
            "requires its manifest objective",
        ),
        (
            "set_property RT_PREFERRED_PORT {a} [get_pins {cable0/a}]\n",
            vec!["RT_PREFERRED_PORT"],
            "selectable port pool",
        ),
        (
            "set_property RT_PREFERRED_PORT {p0} [get_pins {left/uplink}]\n",
            vec!["RT_PREFERRED_PORT"],
            "one indexed attachment",
        ),
    ] {
        let dir = project(script, &objectives);
        let error = resolve(dir.path()).unwrap_err();
        assert!(
            error.downcast_ref::<ResolutionFailure>().is_none(),
            "{script}: {error:#}"
        );
        assert!(format!("{error:#}").contains(needle), "{script}: {error:#}");
    }
}

#[test]
fn missing_connector_fact_on_a_pool_alternative_is_not_infeasibility() {
    let dir = project(
        "set_property RT_PREFERRED_PORT {p2} [get_pins {left/uplink[1]}]\n",
        &["RT_PREFERRED_PORT"],
    );
    let path = dir.path().join("devices.json");
    let mut specifications: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specifications["components"][0]["terminals"][2]
        .as_object_mut()
        .unwrap()
        .remove("connector");
    fs::write(&path, serde_json::to_vec(&specifications).unwrap()).unwrap();
    let error = resolve(dir.path()).unwrap_err();
    assert!(
        error.downcast_ref::<ResolutionFailure>().is_none(),
        "missing connector fact on a ranked pool alternative is never an infeasibility claim: {error:#}"
    );
    assert!(
        fabric_engine::build::uncomposed::is_uncomposed(&error),
        "{error:#}"
    );
}

#[test]
fn port_candidate_and_time_budgets_never_publish_or_claim_infeasibility() {
    let infeasible = "set_property RT_REQUIRE_MODE eth200 [get_nets {left_end[0]}]\nset_property RT_REQUIRE_MODE eth200 [get_nets {left_end[1]}]\n";
    let dir = project(infeasible, &[]);
    let error = resolve(dir.path()).unwrap_err();
    assert!(
        matches!(error.downcast_ref::<ResolutionFailure>(), Some(ResolutionFailure::Infeasible(c)) if c.len() == 36),
        "{error:#}"
    );
    // Exceeding the 4096-candidate search budget fails closed as a resource limit, not infeasibility.
    let over_budget = project(infeasible, &[]);
    let hdl_path = over_budget.path().join("design.v");
    let hdl = fs::read_to_string(&hdl_path).unwrap().replace(
        "module design;",
        "module design #(parameter integer EXTRA = 0);",
    );
    fs::write(&hdl_path, hdl).unwrap();
    let manifest_path = over_budget.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["parameter_domains"] = json!({"EXTRA": (0..120).collect::<Vec<i64>>()});
    fs::write(&manifest_path, manifest.to_string()).unwrap();
    let error = resolve(over_budget.path()).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::ResourceLimit(_))
        ),
        "{error:#}"
    );
    // Exhausting the authored resolution_seconds budget fails closed with Watchdog without claiming infeasibility.
    let timed = project(
        "set_property RT_PREFERRED_PORT {p2 p1} [get_pins {left/uplink[1]}]\n",
        &["RT_PREFERRED_PORT"],
    );
    let timed_hdl_path = timed.path().join("design.v");
    let timed_hdl = fs::read_to_string(&timed_hdl_path)
        .unwrap()
        .replace("module design;", "module design #(parameter EXTRA = 0);");
    fs::write(&timed_hdl_path, timed_hdl).unwrap();
    let timed_manifest_path = timed.path().join("design.json");
    let mut timed_manifest: Value =
        serde_json::from_slice(&fs::read(&timed_manifest_path).unwrap()).unwrap();
    timed_manifest["parameter_domains"] = json!({"EXTRA": (0..256).collect::<Vec<i64>>()});
    timed_manifest["resource_budgets"]["resolution_seconds"] = json!(1);
    fs::write(&timed_manifest_path, timed_manifest.to_string()).unwrap();
    let error = resolve(timed.path()).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::Watchdog(_))
        ),
        "{error:#}"
    );
}

#[test]
fn persisted_port_decisions_reject_tampering() {
    let dir = project(
        "set_property RT_REQUIRE_MODE eth200 [get_nets {left_end[0]}]\nset_property RT_PREFERRED_PORT {p1 p0} [get_pins {left/uplink[1]}]\n",
        &["RT_PREFERRED_PORT"],
    );
    let design = resolve(dir.path()).unwrap();
    assert_eq!(design.resolution.selected_ports.len(), 4);
    let archive = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let sqlite = archive.path().join("model.sqlite");
    let conn = rusqlite::Connection::open(&sqlite).unwrap();
    conn.execute(
        "UPDATE assessment SET result='{}' WHERE name='resolution'",
        [],
    )
    .unwrap();
    drop(conn);
    assert!(
        fabric_engine::model_store::physical::open_sealed(&sqlite, &built.seal).is_err(),
        "tampered resolution assessment must fail seal check"
    );
}

#[test]
fn persisted_port_decisions_are_source_bound() {
    let dir = project(
        "set_property RT_REQUIRE_MODE eth200 [get_nets {left_end[0]}]\n\
         set_property RT_PHYSICAL_PORT p1 [get_pins {left/uplink[0]}]\n\
         set_property RT_PREFERRED_PORT {p0 p2} [get_pins {left/uplink[1]}]\n",
        &["RT_PREFERRED_PORT"],
    );
    let design = resolve(dir.path()).unwrap();
    let origin = |line: u32| fabric_verilog::constraints::ConstraintOrigin {
        file: "constraints.tcl".into(),
        line: Some(line),
    };
    let ports = &design.resolution.selected_ports;
    assert_eq!(ports.len(), 4);
    assert!(ports
        .iter()
        .all(|c| c.specification == "example.pool-server.v1"));
    assert_eq!((ports[0].owner.as_str(), ports[0].position), ("left", 0));
    assert!(ports[0].pinned);
    assert_eq!(ports[0].terminal, "p1");
    assert_eq!(ports[0].sources, vec![origin(2)]);
    for chosen in &ports[1..] {
        assert!(!chosen.pinned && chosen.sources.is_empty(), "{chosen:?}");
    }
    assert_eq!(design.resolution.port_preference_assessments.len(), 1);
    assert_eq!(
        design.resolution.port_preference_assessments[0].sources,
        vec![origin(3)]
    );
    let rebuild = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::rebuild_matching(
        &design.entry,
        rebuild.path(),
        fabric_model::optical::ConstraintMode::Strict,
        &design.seal,
    )
    .unwrap();
}

#[test]
fn ranked_named_pool_holds_rejected_connector_choices_and_selected_wiring() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    fn selected_slots(choices: &[fabric_engine::verilog_constraints::PortChoice]) -> [&str; 2] {
        assert_eq!(choices.len(), 2);
        let mut slots = [""; 2];
        for choice in choices {
            assert_eq!((&*choice.owner, &*choice.interface), ("sw", "p"));
            slots[choice.position] = &choice.terminal;
        }
        slots
    }

    let stock = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/connectivity-identities");
    for (rank, winner) in [("p2 p1 p0", ["p0", "p1"]), ("p2 p0 p1", ["p1", "p0"])] {
        let fixture = tempfile::tempdir().unwrap();
        let dir = fixture.path();
        let hdl = fs::read_to_string(stock.join("design.v"))
            .unwrap()
            .replace("[3:0]", "[1:0]")
            .replace("[3:2]", "[1:0]");
        fs::write(dir.join("design.v"), hdl).unwrap();
        let mut specs: Value =
            serde_json::from_slice(&fs::read(stock.join("devices.json")).unwrap()).unwrap();
        let switch = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|component| component["kind"] == "switch")
            .unwrap();
        switch["terminals"].as_array_mut().unwrap().truncate(3);
        switch["terminals"][2]["connector"] = json!("Mpo12");
        switch["interfaces"]["p"]["binding"] =
            json!({"kind":"pool", "width":2, "allowed":TERMINALS});
        fs::write(dir.join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.join("constraints.tcl"),
            format!("set_property RT_PREFERRED_PORT {{{rank}}} [get_pins {{sw/p[1]}}]\n"),
        )
        .unwrap();
        let entry = dir.join("design.json");
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(stock.join("design.json")).unwrap()).unwrap();
        manifest["constraints"] = json!(["constraints.tcl"]);
        manifest["objectives"] = json!(["RT_PREFERRED_PORT"]);
        fs::write(&entry, manifest.to_string()).unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let hold = tempfile::tempdir().unwrap();
        let built_archive = model_store::physical::build_archive(
            &entry,
            hold.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let repeated = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(
            (repeated.model_id, repeated.sha256),
            (
                built_archive.seal.model_id.clone(),
                built_archive.seal.sha256.clone(),
            )
        );
        fixture.close().unwrap();
        let (_, db) = model_store::physical::open_archive(hold.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        let decisions = &resolution.candidates;
        assert_eq!(decisions.len(), 6);
        assert_eq!(selected_slots(&resolution.selected_ports), winner);
        let ordered = TERMINALS.into_iter().flat_map(|left| {
            TERMINALS
                .into_iter()
                .filter(move |right| *right != left)
                .map(move |right| [left, right])
        });
        for (candidate, terminals) in decisions.iter().zip(ordered) {
            assert_eq!(selected_slots(&candidate.ports), terminals);
            assert_eq!(candidate.feasible, !terminals.contains(&"p2"));
            if candidate.feasible {
                assert!(candidate.rejection.is_none());
                assert_eq!(
                    candidate.objective_ranks.as_ref().unwrap()[0][0],
                    rank.split(' ')
                        .position(|name| name == terminals[1])
                        .unwrap() as u64
                );
            } else {
                assert!(candidate.constraint_failure.is_some());
                assert!(candidate
                    .rejection
                    .as_deref()
                    .unwrap()
                    .contains("connector does not mate cable"));
            }
        }
        let scoped =
            fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved)).unwrap();
        for (idx, cable) in ["c0", "c1"].into_iter().enumerate() {
            let actual = scoped.cable_connections(cable).unwrap();
            assert_eq!(actual.len(), 1);
            let sw_end = format!("sw/{}", winner[idx]);
            assert!(
                actual[0].src_path == sw_end || actual[0].dst_path == sw_end,
                "{actual:?}"
            );
        }
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn saved_rack_and_port_candidates_recheck_the_unselected_face_distance() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/ranked-rack-pool");
    let source = tempfile::tempdir().unwrap();
    for file in ["design.json", "design.v", "constraints.tcl", "devices.json"] {
        fs::copy(fixture.join(file), source.path().join(file)).unwrap();
    }
    let output = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(
        &source.path().join("design.json"),
        output.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let mut saved = model_store::physical::load_primary(&db).unwrap();
    let candidates = saved.producer.get_mut("resolution").unwrap()["candidates"]
        .as_array_mut()
        .unwrap();
    assert_eq!(candidates.len(), 4);
    assert!(candidates[0]["rejection"]
        .as_str()
        .unwrap()
        .contains("116.107709 mm"));
    assert!(candidates[3]["rejection"]
        .as_str()
        .unwrap()
        .contains("116.56762 mm"));

    // Both corners exceed the 105 mm stock. A real, well-formed rejection for the
    // opposite corner still gives the wrong distance and terminal for this wiring.
    for field in ["rejection", "constraint_failure"] {
        candidates[0][field] = candidates[3][field].clone();
    }
    let error = model_store::SavedReportModel::from_physical(std::sync::Arc::new(saved))
        .err()
        .expect("accepted the other port's geometry");
    assert!(
        format!("{error:#}").contains("port candidate differs from its physical feasibility"),
        "{error:#}"
    );
}

#[test]
fn saved_rack_and_port_report_refuses_an_extra_face_row() {
    use fabric_engine::model_store;
    use fabric_model::{normalized::Table, optical::ConstraintMode};

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/ranked-rack-pool");
    let source = tempfile::tempdir().unwrap();
    for file in ["design.json", "design.v", "constraints.tcl", "devices.json"] {
        fs::copy(fixture.join(file), source.path().join(file)).unwrap();
    }
    let output = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(
        &source.path().join("design.json"),
        output.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let stored = model_store::physical::load_primary(&db).unwrap();
    let report = model_store::SavedReportModel::from_physical(std::sync::Arc::new(stored)).unwrap();
    assert!(report.proves_rack_port_faces());

    let mut altered = report.stored().as_ref().clone();
    let (mut key, face) = altered
        .model
        .rows
        .iter()
        .find(|(key, _)| key.table == Table::PortFaces)
        .map(|(key, value)| (key.clone(), value.clone()))
        .unwrap();
    let (owner, _) = key.key.rsplit_once('/').unwrap();
    key.key = format!("{owner}/unbound-face");
    assert!(altered.model.rows.insert(key, face).is_none());

    let report =
        model_store::SavedReportModel::from_physical(std::sync::Arc::new(altered)).unwrap();
    assert!(report.proves_fixed_route_fact("fixed_routes"));
    assert!(!report.proves_rack_port_faces());
}

#[test]
fn disjoint_ranked_pool_matchings_keep_the_exact_connectivity_obligation() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    for (order, _winner, first_right) in [
        ("p2 p1 p0", ["p0", "p1", "p0", "p1"], "right/p0"),
        ("p2 p0 p1", ["p1", "p0", "p0", "p1"], "right/p1"),
    ] {
        let clauses = format!(
            "set_property RT_PHYSICAL_PORT p0 [get_pins {{right/uplink[0]}}]\n\
                   set_property RT_PREFERRED_PORT {{{order}}} [get_pins {{left/uplink[1]}}]\n"
        );
        let fixture = computer_project(&clauses, &["RT_PREFERRED_PORT"]);
        let dir = fixture.path();
        let specs = dir.join("devices.json");
        let mut value: Value = serde_json::from_slice(&fs::read(&specs).unwrap()).unwrap();
        for component in value["components"].as_array_mut().unwrap() {
            component["modes"].as_array_mut().unwrap().truncate(1);
            for terminal in component["terminals"].as_array_mut().unwrap() {
                terminal["modes"] = json!(["eth100"]);
            }
        }
        fs::write(&specs, value.to_string()).unwrap();

        let entry = dir.join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        let error = match model_store::physical::build_archive(
            &entry,
            archive.path(),
            ConstraintMode::Strict,
            false,
        ) {
            Err(error) => error,
            Ok(_) => panic!("the unconnected ports still violate NIC coverage"),
        };
        let failed = error
            .downcast_ref::<model_store::physical::FailedChecks>()
            .expect("FailedChecks on NIC coverage and connectivity violations");
        assert!(
            failed.violations.iter().any(|v| {
                v.invariant == "E2:NicCoverage"
                    && v.message
                        == r#"2 compute NICs not in any connection: ["left/p2", "right/p2"]"#
            }),
            "{:?}",
            failed.violations
        );
        let checks = failed.checks.report.checks();
        let expected = |id: &str| checks.iter().find(|row| row.check_name() == id).unwrap();
        let full = expected("graph.full_mesh_reachability");
        let fabric = expected("graph.fabric_only_reachability");
        let cuts = expected("graph.no_partitions");
        assert!(!full.passed && !fabric.passed && !cuts.passed);
        let facts = full.details.as_ref().unwrap();
        assert_eq!(facts["unreachable_count"], 4);
        assert_eq!(facts["affected_compute_vertices"], 4);
        assert_eq!(facts["total_compute"], 6);
        assert_eq!(facts["cut"]["components"], 2);
        assert_eq!(
            facts["cut"]["listed"][0]["members"],
            json!(["left/p0", first_right])
        );
        assert_eq!(
            fabric.details.as_ref().unwrap()["sample_unreachable"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        let facts = cuts.details.as_ref().unwrap();
        assert_eq!(facts["component_sizes"], json!([2, 2, 1, 1]));
        assert_eq!(facts["declared_domains"], 3);
        assert_eq!(facts["cut"]["listed"][2]["members"], json!(["left/p2"]));
        assert_eq!(facts["cut"]["listed"][3]["members"], json!(["right/p2"]));
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}
fn exported_pool_project(dir: &Path) -> Value {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    let mut nic = specs["components"][0].clone();
    nic["id"] = json!("example.pooled-nic.v1");
    nic["kind"] = json!("nic_controller");
    nic["interfaces"]["uplink"]["binding"] =
        json!({"kind":"pool", "width":1, "allowed":["phy0","phy1"]});
    let first = nic["terminals"][0].clone();
    let mut second = first.clone();
    nic["terminals"][0]["id"] = json!("phy0");
    second["id"] = json!("phy1");
    second["logical_index"] = json!(1);
    nic["terminals"].as_array_mut().unwrap().push(second);
    specs["components"].as_array_mut().unwrap().push(nic);
    specs["components"][0]["terminals"][0]["export"] =
        json!({"instance":["nic"], "interface":"uplink", "bit":0});
    fs::write(dir.join("devices.json"), specs.to_string()).unwrap();
    let hdl = fs::read_to_string(fixture.join("design.v")).unwrap().replace(
        "(* blackbox, rt_spec = \"example.server.v1\" *)\nmodule server(inout wire uplink); endmodule",
        "(* blackbox, rt_spec = \"example.pooled-nic.v1\" *)\nmodule nic(inout wire uplink); endmodule\n(* rt_spec = \"example.server.v1\" *)\nmodule server(inout wire uplink); nic nic(.uplink(uplink)); endmodule",
    );
    fs::write(dir.join("design.v"), hdl).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    manifest["objectives"] = json!(["RT_PREFERRED_PORT"]);
    manifest
}

#[test]
fn declared_pool_pairs_keep_their_physical_cables_below_the_root() {
    check_declared_pool_pairs(false);
}

#[test]
fn declared_pool_pairs_rank_named_pins_from_their_own_block() {
    check_declared_pool_pairs(true);
}

fn assert_ranked_constraints_disclosed(
    saved: &fabric_engine::model_store::StoredModel,
    expected_obligations: usize,
) {
    use fabric_engine::term_graph::{producer_fact, producer_fact_keys};
    assert!(saved.constraint_declarations().unwrap().is_none());
    let disclosed = producer_fact(saved, "constraints")
        .unwrap()
        .expect("detached inspection must disclose the complete effective ranked clauses");
    assert_eq!(
        disclosed["obligations"].as_array().unwrap().len(),
        expected_obligations
    );
    assert!(producer_fact_keys(saved)
        .iter()
        .any(|key| key == "constraints"));
}

fn check_declared_pool_pairs(block_scoped: bool) {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    for winner in ["phy1", "phy0"] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("authored");
        fs::create_dir(&dir).unwrap();
        let mut manifest = exported_pool_project(&dir);
        let source = dir.join("design.v");
        let hdl = fs::read_to_string(&source)
            .unwrap()
            .replace("module design;", "module pair;");
        fs::write(&source, format!("{hdl}\nmodule room; pair bay(); endmodule\nmodule design; room east(); endmodule\n")).unwrap();
        let entry = dir.join("design.json");
        let other = if winner == "phy1" { "phy0" } else { "phy1" };
        let clauses = format!(
            "set_property RT_PHYSICAL_PORT phy0 [get_pins {{east/bay/left/nic/uplink}}]\n\
             set_property RT_PREFERRED_PORT {{{winner} {other}}} [get_pins {{east/bay/right/nic/uplink}}]\n");
        let clauses = if block_scoped {
            format!(
                "current_block pair {{\n{}}}\n",
                clauses.replace("east/bay/", "")
            )
        } else {
            clauses
        };
        fs::write(dir.join("constraints.tcl"), clauses).unwrap();
        manifest["resource_budgets"] = json!({});
        fs::write(&entry, manifest.to_string()).unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let archive_dir = tmp.path().join("archive");
        let built_archive = model_store::physical::build_archive(
            &entry,
            &archive_dir,
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tmp.path().join("replay");
        let replay = model_store::physical::rebuild_matching(
            &entry,
            &replay_dir,
            ConstraintMode::Strict,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay.model_id, &replay.sha256),
            (&built_archive.seal.model_id, &built_archive.seal.sha256)
        );

        fs::rename(&dir, tmp.path().join("retired")).unwrap();
        let (_, db) = model_store::physical::open_archive(&archive_dir).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert_eq!(resolution.candidates.len(), 2);
        let selected = vec![
            ("east/bay/left/nic", "phy0"),
            ("east/bay/right/nic", winner),
        ];
        assert_eq!(
            resolution
                .selected_ports
                .iter()
                .map(|s| (s.owner.as_str(), s.terminal.as_str()))
                .collect::<Vec<_>>(),
            selected
        );
        assert_ranked_constraints_disclosed(&saved, 2);
        let scoped =
            fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved)).unwrap();
        let connections = scoped.cable_connections("east/bay/cable").unwrap();
        assert_eq!(connections.len(), 1);
        assert_eq!(connections[0].src_path, "east/bay/left/nic0");
        assert_eq!(connections[0].dst_path, "east/bay/right/nic0");
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn pools_beneath_repeated_exporting_servers_keep_independent_ranked_slots() {
    use fabric_engine::{build::routes, model_store};
    use fabric_model::normalized::{RowKey, Table};
    use fabric_model::optical::ConstraintMode;

    let project = tempfile::tempdir().unwrap();
    let dir = project.path().join("inputs");
    fs::create_dir(&dir).unwrap();
    let mut manifest = exported_pool_project(&dir);
    let entry = dir.join("design.json");
    let clauses = dir.join("constraints.tcl");
    let ordered = |preferred: &str| {
        format!("set_property RT_PHYSICAL_PORT phy0 [get_pins {{left/nic/uplink}}]\nset_property RT_PREFERRED_PORT {{{preferred}}} [get_pins {{right/nic/uplink}}]\n")
    };
    for (preferred, winner) in [("phy1 phy0", "phy1"), ("phy0 phy1", "phy0")] {
        manifest["resource_budgets"] = json!({});
        fs::write(&entry, manifest.to_string()).unwrap();
        fs::write(&clauses, ordered(preferred)).unwrap();
        let expansions = model_store::flat_expansions_on_this_thread();
        let artifact = tempfile::tempdir().unwrap();
        let built_archive = model_store::physical::build_archive(
            &entry,
            artifact.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay.model_id, &replay.sha256),
            (&built_archive.seal.model_id, &built_archive.seal.sha256)
        );

        let hidden = project.path().join("retired");
        fs::rename(&dir, &hidden).unwrap();
        assert!(!entry.exists());
        let (_, db) = model_store::physical::open_archive(artifact.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        let choices: Vec<_> = resolution
            .selected_ports
            .iter()
            .map(|choice| {
                (
                    &*choice.owner,
                    &*choice.interface,
                    choice.position,
                    &*choice.terminal,
                    choice.pinned,
                )
            })
            .collect();
        assert_eq!(
            choices,
            [
                ("left/nic", "uplink", 0, "phy0", true),
                ("right/nic", "uplink", 0, winner, false),
            ]
        );
        assert_eq!(resolution.candidates.len(), 2);
        for (candidate, expected) in resolution.candidates.iter().zip(["phy0", "phy1"]) {
            assert!(candidate.feasible);
            assert_eq!(&candidate.ports[0].terminal, "phy0");
            assert_eq!(&candidate.ports[1].terminal, expected);
            let rank = u64::from(expected != winner);
            assert_eq!(
                candidate.objective_ranks.as_deref(),
                Some([vec![rank]].as_slice())
            );
        }
        let scoped =
            fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved)).unwrap();
        let left = scoped.placement("left").unwrap().term;
        let right = scoped.placement("right").unwrap().term;
        let left_nic = scoped.placement("left/nic").unwrap();
        let right_nic = scoped.placement("right/nic").unwrap();
        assert_eq!(left == right, winner == "phy0");
        assert_eq!(left_nic.term == right_nic.term, winner == "phy0");

        let nets = |term| RowKey {
            term,
            table: Table::Nets,
            key: String::new(),
        };
        let (_, _, exports) = routes::decode_nets(&scoped.model().rows[&nets(right)]).unwrap();
        let (chain, pin) = &exports[&0];
        assert_eq!(
            chain.as_slice(),
            &[fabric_engine::build::ids::LocalCell(
                right_nic.chain.last().unwrap().index
            )]
        );
        assert_eq!(pin.0, u32::from(winner == "phy1"));
        let actual = scoped.cable_connections("cable").unwrap();
        assert_eq!(actual.len(), 1);
        assert_eq!(actual[0].src_path, "left/nic0");
        assert_eq!(actual[0].dst_path, "right/nic0");
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
        fs::rename(&hidden, &dir).unwrap();
    }
    for (hard, diagnostic) in [
        (
            "set_property RT_PHYSICAL_PORT phy9 [get_pins {right/nic/uplink}]\n",
            "outside the declared port pool",
        ),
        (
            "set_property RT_PHYSICAL_PORT phy0 [get_pins {left/uplink}]\n",
            "immutable pin map left/uplink binds to nic0",
        ),
    ] {
        fs::write(&clauses, ordered("phy1 phy0") + hard).unwrap();
        manifest["resource_budgets"] = json!({});
        fs::write(&entry, manifest.to_string()).unwrap();
        let out = tempfile::tempdir().unwrap();
        let err = match model_store::physical::build_archive(
            &entry,
            out.path(),
            ConstraintMode::Strict,
            false,
        ) {
            Err(err) => err,
            Ok(_) => panic!("the invalid physical pin was accepted"),
        };
        assert!(format!("{err:#}").contains(diagnostic), "{err:#}");
        assert!(
            matches!(
                err.downcast_ref::<ResolutionFailure>(),
                Some(ResolutionFailure::Infeasible(_))
            ),
            "missing typed rejection: {err:#}"
        );
    }

    // An omitted owner still has its two physical choices in the independent
    // product. Searching only the named side would report a false complete log.
    fs::write(
        &clauses,
        "set_property RT_PREFERRED_PORT {phy1 phy0} [get_pins {right/nic/uplink}]\n",
    )
    .unwrap();
    manifest["resource_budgets"] = json!({});
    fs::write(&entry, manifest.to_string()).unwrap();
    let expansions = model_store::flat_expansions_on_this_thread();
    let artifact = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&entry, artifact.path(), ConstraintMode::Strict, false)
        .unwrap();
    let hidden = project.path().join("retired");
    fs::rename(&dir, &hidden).unwrap();
    let (_, db) = model_store::physical::open_archive(artifact.path()).unwrap();
    let reopened = model_store::physical::load_primary(&db).unwrap();
    let reopened_res: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(reopened.producer["resolution"].clone()).unwrap();
    assert_eq!(reopened_res.candidates.len(), 4);
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
}

#[test]
fn ranked_pool_ports_with_different_modes_preserve_each_candidate() {
    for order in ["p1 p0", "p0 p1"] {
        ranked_mode_case(true, order, false);
    }
}

#[test]
fn ranked_port_replay_checks_both_ends_of_distinct_cable_types() {
    for order in ["p1 p0", "p0 p1"] {
        ranked_mode_case(false, order, false);
    }
}

#[test]
fn an_unmentioned_different_computer_contributes_its_full_ranked_port_domain() {
    ranked_mode_case(true, "p0 p1", true);
}

fn connected_pool_design(
    shared: bool,
    distinct_owner: bool,
    script: &str,
    objectives: &[&str],
) -> tempfile::TempDir {
    let project = project(script, objectives);
    let design = project.path().join("design.v");
    // All three NICs on each computer are wired. The third fiber mates with
    // p2, and the two LC fibers have physically compatible but mode-disjoint choices.
    let source = fs::read_to_string(&design).unwrap()
        .replace("[1:0]", "[2:0]")
        .replace("module design;", "(* blackbox, rt_spec = \"example.mpo.v1\" *) module mpo(inout wire a, b); endmodule\nmodule design;")
        .replace("    fiber cable1", "    mpo cable2(.a(left_end[2]), .b(right_end[2]));\n    fiber cable1");
    let source = if shared {
        source
    } else {
        source.replace("module design;", "(* blackbox, rt_spec = \"example.second.v1\" *) module other(inout wire a, b); endmodule\nmodule design;").replace("fiber cable1", "other cable1")
    };
    let source = if distinct_owner {
        source.replace("module design;", "(* blackbox, rt_spec = \"example.peer.v1\" *) module other_server(inout wire [2:0] uplink); endmodule\nmodule design;").replace("server right(", "other_server right(")
    } else {
        source
    };
    fs::write(&design, source).unwrap();
    let facts = project.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&facts).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    components[0]["interfaces"]["uplink"]["binding"]["width"] = json!(3);
    components[0]["terminals"][1]["modes"] = json!(["eth200"]);
    let mut mpo = components[1].clone();
    mpo["id"] = json!("example.mpo.v1");
    mpo["cable"]["positions"]["literal"] = json!(12);
    for face in mpo["terminals"].as_array_mut().unwrap() {
        face["connector"] = json!("Mpo12");
    }
    components.push(mpo);
    if !shared {
        let mut other = components[1].clone();
        other["id"] = json!("example.second.v1");
        components.push(other);
    }
    if distinct_owner {
        let mut peer = components[0].clone();
        peer["id"] = json!("example.peer.v1");
        peer["terminals"][1]["modes"] = json!(["eth100", "eth200"]);
        components.push(peer);
    }
    fs::write(facts, serde_json::to_vec(&specs).unwrap()).unwrap();
    project
}

#[test]
fn a_hard_pin_search_records_rejections_until_the_first_clean_matching() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;
    let project = connected_pool_design(
        true,
        true,
        "set_property RT_PHYSICAL_PORT p0 [get_pins {left/uplink[1]}]\n",
        &[],
    );
    let source = project.path().join("design.v");
    let before = model_store::flat_expansions_on_this_thread();
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&source, archive.path(), ConstraintMode::Strict, false)
        .expect("search non-unique hard pins until the first feasible physical assignment");
    project.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
    let candidates = &resolution.candidates;
    assert!(
        candidates.len() > 1 && candidates.len() < 12,
        "{candidates:#?}"
    );
    assert!(candidates.last().unwrap().feasible);
    assert!(candidates[..candidates.len() - 1]
        .iter()
        .all(|c| !c.feasible));
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

fn ranked_mode_case(shared: bool, order: &str, distinct_owner: bool) {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;
    let project = connected_pool_design(
        shared,
        distinct_owner,
        &format!("set_property RT_PREFERRED_PORT {{{order}}} [get_pins {{left/uplink[1]}}]\n"),
        &["RT_PREFERRED_PORT"],
    );
    let design = project.path().join("design.v");
    let before = model_store::flat_expansions_on_this_thread();
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, archive.path(), ConstraintMode::Strict, false)
        .expect(
            "the ranked mode and connector outcomes should be resolved from the normalized wiring",
        );
    project.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
    assert_eq!(resolution.candidates.len(), 36);
    assert_eq!(
        resolution.candidates.iter().filter(|c| c.feasible).count(),
        2
    );
    let candidates = &resolution.candidates;
    assert!(candidates.iter().any(|c| {
        c.rejection
            .as_deref()
            .is_some_and(|e| e.contains("no compatible physical protocol mode"))
    }));
    assert!(candidates.iter().any(|c| {
        c.rejection
            .as_deref()
            .is_some_and(|e| e.contains("connector does not mate"))
    }));
    let actual = cable_modes_from_stored(&saved);
    assert_eq!(
        actual["cable1"].1,
        if order.starts_with("p1") {
            200_000_000_000
        } else {
            100_000_000_000
        }
    );
    assert_eq!(actual["cable2"].1, 200_000_000_000);
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn ordered_port_and_mode_choices_use_the_realized_physical_cable() {
    check_ordered_port_modes("", false);
}

#[test]
fn nested_port_and_mode_choices_use_the_placed_cable() {
    check_ordered_port_modes("region/bay/", false);
}

#[test]
fn block_scoped_port_and_mode_choices_use_the_placed_cable() {
    check_ordered_port_modes("region/bay/", true);
}

fn check_ordered_port_modes(prefix: &str, block_scoped: bool) {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;
    let target_prefix = if block_scoped { "" } else { prefix };
    let script = format!(
        "set_property RT_PREFERRED_PORT {{p1 p0}} [get_pins {{{target_prefix}left/uplink[1]}}]\n\
         set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets {{{target_prefix}left_end[1]}}]\n"
    );
    let script = if block_scoped {
        format!("current_block pair {{\n{script}}}\n")
    } else {
        script
    };
    for (objectives, winning_mode) in [
        (["RT_PREFERRED_MODE", "RT_PREFERRED_PORT"], "eth100"),
        (["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"], "eth200"),
    ] {
        let project = connected_pool_design(true, false, &script, &objectives);
        let source = project.path().join("design.v");
        if !prefix.is_empty() {
            let inner = fs::read_to_string(&source)
                .unwrap()
                .replace("module design;", "module pair;");
            fs::write(&source, format!("{inner}\nmodule room; pair bay(); endmodule\nmodule design; room region(); endmodule\n")).unwrap();
        }
        let before = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        let built_archive = model_store::physical::build_archive(
            &source,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .expect("rank actual port choices and operating modes in manifest order");
        project.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let cable_modes = cable_modes_from_stored(&saved);
        assert_eq!(cable_modes[&format!("{prefix}cable1")].0, winning_mode);
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert_eq!(resolution.candidates.len(), 36);
        let feasible: Vec<_> = resolution
            .candidates
            .iter()
            .filter(|c| c.feasible)
            .collect();
        assert_eq!(feasible.len(), 2);
        for c in feasible {
            let ranks = c.objective_ranks.as_ref().unwrap();
            assert_eq!(ranks.len(), 2);
            assert!(
                ranks == &[vec![0], vec![1]] || ranks == &[vec![1], vec![0]],
                "{ranks:?}"
            );
        }
        assert!(saved.producer["preference_assessments"]
            .as_array()
            .is_some_and(|a| !a.is_empty()));
        for name in [
            "graph.full_mesh_reachability",
            "graph.fabric_only_reachability",
            "graph.no_partitions",
        ] {
            let actual = built_archive
                .checks
                .report
                .checks()
                .iter()
                .find(|c| c.check_name() == name)
                .unwrap();
            assert!(
                actual.passed || actual.severity != fabric_validate::CheckSeverity::Error,
                "{name}: {actual:?}"
            );
        }
        assert_ranked_constraints_disclosed(&saved, 2);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn ordered_port_and_mode_choices_can_change_mode_on_the_same_physical_pins() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;
    let mut same_pins = None;
    for (first, second) in [("eth100", "eth200"), ("eth200", "eth100")] {
        let script=format!("set_property RT_PREFERRED_PORT {{p1 p0}} [get_pins {{left/uplink[1]}}]\nset_property RT_PREFERRED_MODE {{{first} {second}}} [get_nets {{left_end[1]}}]\n");
        let project = connected_pool_design(
            true,
            false,
            &script,
            &["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"],
        );
        let facts = project.path().join("devices.json");
        let mut devices: Value = serde_json::from_slice(&fs::read(&facts).unwrap()).unwrap();
        for i in [0, 1] {
            devices["components"][0]["terminals"][i]["modes"] = json!(CABLE_MODES);
        }
        fs::write(facts, serde_json::to_vec(&devices).unwrap()).unwrap();
        let source = project.path().join("design.v");
        let before = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(
            &source,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        project.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert_eq!(
            same_pins.get_or_insert_with(|| resolution.selected_ports.clone()),
            &resolution.selected_ports
        );
        let cable_modes = cable_modes_from_stored(&saved);
        assert_eq!(cable_modes["cable1"].0, first);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn right_only_ranked_pools_preserve_each_nested_placed_cable() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("authored");
    fs::create_dir(&dir).unwrap();
    let mut manifest = exported_pool_project(&dir);

    let specs = dir.join("devices.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&specs).unwrap()).unwrap();
    let mut leaf = catalog["components"][0].clone();
    leaf["id"] = json!("test.forwarding-leaf.v1");
    leaf["kind"] = json!("switch");
    leaf["switch_tier"] = json!("leaf");
    let mut terminal = leaf["terminals"][0].clone();
    terminal.as_object_mut().unwrap().remove("export");
    leaf["terminals"] = json!((0..4)
        .map(|index| {
            let mut pin = terminal.clone();
            pin["id"] = json!(format!("port{index}"));
            pin["logical_index"] = json!(index);
            pin
        })
        .collect::<Vec<_>>());
    leaf["interfaces"]["uplink"]["binding"]["terminals"] =
        json!((0..4).map(|i| format!("port{i}")).collect::<Vec<_>>());
    catalog["components"].as_array_mut().unwrap().push(leaf);
    fs::write(specs, catalog.to_string()).unwrap();
    let source = dir.join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let (parts, _) = hdl.split_once("module design;").unwrap();
    fs::write(
        &source,
        parts.to_owned()
            + r#"
(* blackbox, rt_spec = "test.forwarding-leaf.v1" *)
module leaf(inout wire [3:0] uplink); endmodule
module pair(inout wire [1:0] exit_port);
    wire left_end, right_end;
    server left(.uplink(left_end));
    server right(.uplink(right_end));
    fiber left_cable(.a(left_end), .b(exit_port[0]));
    fiber right_cable(.a(right_end), .b(exit_port[1]));
endmodule
module room(inout wire [1:0] p); pair bay(.exit_port(p)); endmodule
module design;
    wire [3:0] p;
    room west(.p(p[3:2]));
    room east(.p(p[1:0]));
    leaf spine(.uplink(p));
endmodule
"#,
    )
    .unwrap();

    let entry = dir.join("design.json");
    for (west, pinned, winner, count, ranks) in [
        ("", "", "phy0", 16, vec![0]),
        (
            "set_property RT_PREFERRED_PORT {phy0 phy1} [get_pins {west/bay/right/nic/uplink}]\n",
            "",
            "phy0",
            16,
            vec![0, 0],
        ),
        (
            "set_property RT_PREFERRED_PORT {phy0 phy1} [get_pins {west/bay/right/nic/uplink}]\n",
            "set_property RT_PHYSICAL_PORT phy1 [get_pins {west/bay/right/nic/uplink}]\n",
            "phy1",
            8,
            vec![0, 1],
        ),
    ] {
        fs::write(dir.join("constraints.tcl"), format!(
            "set_property RT_PREFERRED_PORT {{phy1 phy0}} [get_pins {{east/bay/right/nic/uplink}}]\n{west}{pinned}"
        )).unwrap();
        manifest["resource_budgets"] = json!({});
        fs::write(&entry, manifest.to_string()).unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let artifact = tempfile::tempdir().unwrap();
        let built_archive = model_store::physical::build_archive(
            &entry,
            artifact.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay.model_id, &replay.sha256),
            (&built_archive.seal.model_id, &built_archive.seal.sha256)
        );
        let retired = dir.with_file_name("retired-port-input");
        fs::rename(&dir, &retired).unwrap();
        let (_, db) = model_store::physical::open_archive(artifact.path()).unwrap();
        let loaded = model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(loaded.producer["resolution"].clone()).unwrap();
        assert_eq!(resolution.candidates.len(), count);
        assert!(resolution
            .candidates
            .iter()
            .all(|candidate| candidate.feasible && candidate.ports.len() == 4));
        assert_eq!(
            resolution.canonical_optimum().unwrap().objective_ranks,
            Some(vec![ranks])
        );
        assert_eq!(
            resolution
                .selected_ports
                .iter()
                .map(|port| (port.owner.as_str(), port.terminal.as_str(), port.pinned))
                .collect::<Vec<_>>(),
            [
                ("east/bay/left/nic", "phy0", false),
                ("east/bay/right/nic", "phy1", false),
                ("west/bay/left/nic", "phy0", false),
                ("west/bay/right/nic", winner, !pinned.is_empty()),
            ]
        );
        let scoped =
            fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(loaded)).unwrap();
        for (owner, cable) in [
            ("east", "left_cable"),
            ("east", "right_cable"),
            ("west", "left_cable"),
            ("west", "right_cable"),
        ] {
            let connections = scoped
                .cable_connections(&format!("{owner}/bay/{cable}"))
                .unwrap();
            assert_eq!(connections.len(), 1);
            assert_eq!(
                connections[0].segment_cable_ids,
                [format!("{owner}/bay/{cable}")]
            );
        }
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        fs::rename(&retired, &dir).unwrap();
    }
}

#[test]
fn scoped_hard_pin_replays_the_first_clean_physical_matching() {
    let project = connected_pool_design(
        true,
        true,
        "current_block pair {\n  set_property RT_PHYSICAL_PORT p0 [get_pins {left/uplink[1]}]\n}\n",
        &[],
    );
    let design = project.path().join("design.v");
    let hdl = fs::read_to_string(&design)
        .unwrap()
        .replace("module design;", "module pair;");
    fs::write(
        &design,
        format!("{hdl}module room; pair bay(); endmodule\nmodule design; room east(); endmodule\n"),
    )
    .unwrap();
    let resolution = check_scoped_hard_port_replay(project);
    assert_eq!(
        resolution
            .candidates
            .iter()
            .map(|entry| entry.feasible)
            .collect::<Vec<_>>(),
        [false, false, true]
    );
    let picked: Vec<_> = resolution
        .selected_ports
        .iter()
        .map(|port| (port.owner.as_str(), port.terminal.as_str()))
        .collect();
    assert_eq!(
        picked,
        [
            ("east/bay/left", "p1"),
            ("east/bay/left", "p0"),
            ("east/bay/left", "p2"),
            ("east/bay/right", "p1"),
            ("east/bay/right", "p0"),
            ("east/bay/right", "p2"),
        ]
    );
}

fn scoped_switch_pool(repeated: bool) -> tempfile::TempDir {
    let stock = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/connectivity-identities");
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    for file in ["design.json", "devices.json"] {
        fs::copy(stock.join(file), dir.join(file)).unwrap();
    }
    let design = dir.join("design.v");
    let stock_hdl = fs::read_to_string(stock.join("design.v")).unwrap();
    let (primitives, _) = stock_hdl.split_once("// A specified rack").unwrap();
    let primitives = primitives.replace("[3:0]", "[1:0]");
    let (export, binding, trunk, outside) = if repeated {
        (
            "(inout wire u)",
            ", .u(u)",
            ", inout wire u",
            "wire x, y; room west(.u(y)); room east(.u(x)); fiber trunk(.a(x), .b(y));",
        )
    } else {
        ("", "", "", "room east();")
    };
    let primitives = primitives.replace("wire [1:0] p)", &format!("wire [1:0] p{trunk})"));
    fs::write(
        &design,
        format!(
            r#"{primitives}module pair{export};
    wire [1:0] host_end, switch_end;
    server left(.uplink(host_end[0]));
    server right(.uplink(host_end[1]));
    leaf4 sw(.p(switch_end){binding});
    fiber c0(.a(host_end[0]), .b(switch_end[0]));
    fiber c1(.a(host_end[1]), .b(switch_end[1]));
endmodule
module room{export}; pair bay({uplink}); endmodule
module design; {outside} endmodule
"#,
            uplink = binding.trim_start_matches(", "),
        ),
    )
    .unwrap();
    let specs = dir.join("devices.json");
    let mut devices: Value = serde_json::from_slice(&fs::read(&specs).unwrap()).unwrap();
    let switch = devices["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["kind"] == "switch")
        .unwrap();
    switch["terminals"].as_array_mut().unwrap().truncate(3);
    switch["terminals"][1]["connector"] = json!("Mpo12");
    switch["interfaces"]["p"]["binding"] = json!({"kind":"pool", "width":2, "allowed":TERMINALS});
    if repeated {
        switch["interfaces"]["u"] = json!({
            "direction": "inout", "granularity": "link",
            "binding": {"kind":"fixed", "terminals":["p3"]}
        });
        switch["terminals"].as_array_mut().unwrap().push(json!({
            "id":"p3","logical_index":3,"connector":"LcDuplex","modes":["eth100"]
        }));
    }
    fs::write(&specs, devices.to_string()).unwrap();
    let manifest = dir.join("design.json");
    let mut input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    input["constraints"] = json!(["constraints.tcl"]);
    fs::write(&manifest, input.to_string()).unwrap();
    fs::write(
        dir.join("constraints.tcl"),
        "current_block pair {\n  set_property RT_PHYSICAL_PORT p0 [get_pins {sw/p[1]}]\n}\n",
    )
    .unwrap();

    project
}

#[test]
fn a_connected_switch_replays_its_scoped_hard_port_pin() {
    let project = scoped_switch_pool(false);
    let resolution = check_scoped_hard_port_replay(project);
    let [rejected, chosen] = resolution.candidates.as_slice() else {
        panic!("{:?}", resolution.candidates);
    };
    assert!(!rejected.feasible);
    assert!(rejected
        .rejection
        .as_ref()
        .is_some_and(|text| text.contains("connector does not mate cable")));
    assert!(chosen.feasible);
    assert_eq!(chosen.ports[0].owner, "east/bay/sw");
    assert_eq!(chosen.ports[0].terminal, "p2");
    assert_eq!(chosen.ports[1].terminal, "p0");
    assert!(chosen.ports[1].pinned);
}

#[test]
fn repeated_declaring_blocks_replay_every_scoped_hard_port_pin() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    let project = scoped_switch_pool(true);
    let evidence = check_scoped_hard_port_replay(project);
    assert_eq!(
        evidence
            .candidates
            .iter()
            .map(|entry| entry.rejection.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("selected pool terminal east/bay/sw/p1 connector does not mate cable east/bay/c0"),
            Some("selected pool terminal east/bay/sw/p1 connector does not mate cable east/bay/c0"),
            Some("selected pool terminal west/bay/sw/p1 connector does not mate cable west/bay/c0"),
            None,
        ]
    );
    assert_eq!(
        evidence
            .selected_ports
            .iter()
            .map(|port| { (port.owner.as_str(), port.terminal.as_str(), port.pinned) })
            .collect::<Vec<_>>(),
        [
            ("east/bay/sw", "p2", false),
            ("east/bay/sw", "p0", true),
            ("west/bay/sw", "p2", false),
            ("west/bay/sw", "p0", true),
        ]
    );
    assert!(evidence
        .selected_ports
        .iter()
        .filter(|port| port.pinned)
        .all(|port| {
            port.sources.len() == 1
                && port.sources[0].file == "constraints.tcl"
                && port.sources[0].line == Some(2)
        }));
    let bad = scoped_switch_pool(true);
    let bad_specs = bad.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&bad_specs).unwrap()).unwrap();
    let switch = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["kind"] == "switch")
        .unwrap();
    switch["terminals"][2]["connector"] = json!("Mpo12");
    fs::write(&bad_specs, specs.to_string()).unwrap();
    let bad_design = bad.path().join("design.v");
    let bad_out = tempfile::tempdir().unwrap();
    let refused = model_store::physical::build_archive(
        &bad_design,
        bad_out.path(),
        ConstraintMode::Strict,
        false,
    )
    .err()
    .expect("the physical build must refuse every matching");
    assert!(format!("{refused:#}").contains(
        "selected pool terminal east/bay/sw/p1 connector does not mate cable east/bay/c0"
    ));
}

#[test]
fn repeated_declaring_blocks_preserve_ranked_port_choices_and_authorship() {
    use fabric_engine::{model_store, term_graph};
    use fabric_model::optical::ConstraintMode;

    let project = scoped_switch_pool(true);
    let dir = project.path();
    let design = dir.join("design.v");
    let specs_path = dir.join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
    let switch = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["kind"] == "switch")
        .unwrap();
    switch["interfaces"]["p"]["binding"]["allowed"]
        .as_array_mut()
        .unwrap()
        .push(json!("p4"));
    switch["terminals"].as_array_mut().unwrap().push(json!({
        "id":"p4","logical_index":4,"connector":"LcDuplex","modes":["eth100"]
    }));
    fs::write(&specs_path, specs.to_string()).unwrap();
    fs::write(
        dir.join("constraints.tcl"),
        "current_block pair {\n  set_property RT_PHYSICAL_PORT p0 [get_pins {sw/p[1]}]\n  set_property RT_PREFERRED_PORT {p4 p1 p2} [get_pins {sw/p[0]}]\n}\nset_property RT_PHYSICAL_PORT p2 [get_pins {east/bay/sw/p[0]}]\n",
    ).unwrap();
    let manifest = dir.join("design.json");
    let mut input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    input["objectives"] = json!(["RT_PREFERRED_PORT"]);
    fs::write(&manifest, input.to_string()).unwrap();

    let before = model_store::flat_expansions_on_this_thread();
    let archive = tempfile::tempdir().unwrap();
    let built_archive = model_store::physical::build_archive(
        &design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay = model_store::physical::rebuild_matching(
        &design,
        replay_dir.path(),
        ConstraintMode::Strict,
        &built_archive.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay.model_id, &replay.sha256),
        (&built_archive.seal.model_id, &built_archive.seal.sha256)
    );

    project.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
    let [rejected, lower, winner] = resolution.candidates.as_slice() else {
        panic!("unexpected candidates: {:?}", resolution.candidates);
    };
    assert_eq!(
        rejected.rejection.as_deref(),
        Some("selected pool terminal west/bay/sw/p1 connector does not mate cable west/bay/c0")
    );
    assert!(lower.feasible && winner.feasible);
    assert_eq!(lower.objective_ranks, Some(vec![vec![2, 2]]));
    assert_eq!(winner.objective_ranks, Some(vec![vec![2, 0]]));
    assert_eq!(
        resolution
            .selected_ports
            .iter()
            .map(|port| { (port.owner.as_str(), port.terminal.as_str(), port.pinned) })
            .collect::<Vec<_>>(),
        [
            ("east/bay/sw", "p2", true),
            ("east/bay/sw", "p0", true),
            ("west/bay/sw", "p4", false),
            ("west/bay/sw", "p0", true),
        ]
    );
    let disclosed = term_graph::producer_fact(&saved, "constraints")
        .unwrap()
        .unwrap();
    assert_eq!(disclosed["obligations"].as_array().unwrap().len(), 5);
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn repeated_block_port_and_mode_choices_keep_one_physical_replay() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    for (objectives, winner, port, ranks) in [
        (
            ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"],
            "eth200",
            "p4",
            [[[1, 1], [0, 0]], [[1, 0], [0, 1]]],
        ),
        (
            ["RT_PREFERRED_MODE", "RT_PREFERRED_PORT"],
            "eth100",
            "p2",
            [[[0, 0], [1, 1]], [[0, 1], [1, 0]]],
        ),
    ] {
        let project = scoped_switch_pool(true);
        let dir = project.path();
        let design = dir.join("design.v");
        let facts = dir.join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&facts).unwrap()).unwrap();
        for component in specs["components"].as_array_mut().unwrap() {
            let kind = component["kind"].as_str().unwrap();
            match kind {
                "switch" => {
                    component["interfaces"]["p"]["binding"]["allowed"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("p4"));
                    component["terminals"].as_array_mut().unwrap().push(json!({
                        "id":"p4","logical_index":4,"connector":"LcDuplex","modes":["eth200"]
                    }));
                }
                "computer" | "cable" => {
                    for terminal in component["terminals"].as_array_mut().unwrap() {
                        terminal["modes"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!("eth200"));
                    }
                }
                _ => continue,
            }
            component["modes"].as_array_mut().unwrap().push(json!({
                "id":"eth200","protocol":"ethernet",
                "rate_bps":{"literal":200_000_000_000_u64},"lanes":{"literal":1}
            }));
        }
        fs::write(&facts, specs.to_string()).unwrap();
        fs::write(
            dir.join("constraints.tcl"),
            concat!(
                "current_block pair {\n",
                "  set_property RT_PHYSICAL_PORT p0 [get_pins {sw/p[1]}]\n",
                "  set_property RT_PREFERRED_PORT {p4 p2 p1} [get_pins {sw/p[0]}]\n",
                "  set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets {switch_end[0]}]\n",
                "}\n",
                "set_property RT_PHYSICAL_PORT p2 [get_pins {east/bay/sw/p[0]}]\n",
            ),
        )
        .unwrap();
        let manifest = dir.join("design.json");
        let mut input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        input["objectives"] = json!(objectives);
        fs::write(&manifest, input.to_string()).unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        let built_archive = model_store::physical::build_archive(
            &design,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &design,
            replay_dir.path(),
            ConstraintMode::Strict,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(
            (&built_archive.seal.model_id, &built_archive.seal.sha256),
            (&replay_seal.model_id, &replay_seal.sha256)
        );
        project.close().unwrap();

        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        let [rejected, first, second] = resolution.candidates.as_slice() else {
            panic!("unexpected candidates: {:?}", resolution.candidates);
        };
        assert_eq!(
            rejected.rejection.as_deref(),
            Some("selected pool terminal west/bay/sw/p1 connector does not mate cable west/bay/c0")
        );
        assert!(first.feasible && second.feasible);
        for (candidate, expected) in [first, second].into_iter().zip(ranks) {
            assert_eq!(json!(candidate.objective_ranks), json!(expected));
        }
        assert_eq!(
            resolution
                .selected_ports
                .iter()
                .map(|choice| choice.terminal.as_str())
                .collect::<Vec<_>>(),
            ["p2", "p0", port, "p0"]
        );
        assert_ranked_constraints_disclosed(&saved, 7);
        let cable_modes = cable_modes_from_stored(&saved);
        assert_eq!(cable_modes["east/bay/c0"].0, "eth100");
        assert_eq!(cable_modes["west/bay/c0"].0, winner);

        let cables = fabric_engine::term_graph::producer_fact(&saved, "constrained_net_cables")
            .unwrap()
            .unwrap();
        let mut placed = std::collections::BTreeMap::new();
        assert_eq!(cables["root"], json!({}));
        for (term, by_local_net) in cables["blocks"].as_object().unwrap() {
            let term = fabric_model::normalized::TermKey(term.parse().unwrap());
            for ordinal in 0..saved.model.placement_counts[&term] {
                let prefix = saved.model.family_path_at(term, ordinal).unwrap().unwrap();
                for (name, paths) in by_local_net.as_object().unwrap() {
                    let paths: std::collections::BTreeSet<_> = paths
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|path| format!("{prefix}/{}", path.as_str().unwrap()))
                        .collect();
                    assert!(placed.insert(format!("{prefix}/{name}"), paths).is_none());
                }
            }
        }
        assert_eq!(placed.len(), 2);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

fn check_scoped_hard_port_replay(
    project: tempfile::TempDir,
) -> fabric_engine::verilog_resolution::ResolutionEvidence {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    let design = project.path().join("design.v");
    let before = model_store::flat_expansions_on_this_thread();
    let archive = tempfile::tempdir().unwrap();
    let built_archive = model_store::physical::build_archive(
        &design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay = model_store::physical::rebuild_matching(
        &design,
        replay_dir.path(),
        ConstraintMode::Strict,
        &built_archive.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay.model_id, &replay.sha256),
        (&built_archive.seal.model_id, &built_archive.seal.sha256)
    );

    project.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    resolution
}

#[test]
fn a_root_pin_selector_ranks_every_selected_pool_and_replays_its_membership() {
    use fabric_engine::{model_store, term_graph};
    use fabric_model::optical::ConstraintMode;

    let project = scoped_switch_pool(true);
    let dir = project.path();
    let design = dir.join("design.v");
    let specs_path = dir.join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
    let switch = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["kind"] == "switch")
        .unwrap();
    switch["interfaces"]["p"]["binding"]["allowed"]
        .as_array_mut()
        .unwrap()
        .push(json!("p4"));
    switch["terminals"].as_array_mut().unwrap().push(json!({
        "id":"p4","logical_index":4,"connector":"LcDuplex","modes":["eth100"]
    }));
    fs::write(&specs_path, specs.to_string()).unwrap();
    let constraints = dir.join("constraints.tcl");
    // East's hard pin is itself a pattern with exactly one match.
    fs::write(
        &constraints,
        r"set_property RT_PHYSICAL_PORT p0 [get_pins -regexp {^east/bay/sw/p\[1\]$}]
set_property RT_PHYSICAL_PORT p0 [get_pins {west/bay/sw/p[1]}]
set_property RT_PREFERRED_PORT {p4 p2 p1} [get_pins -regexp {^(east|west)/bay/sw/p\[0\]$}]
set_property RT_PREFERRED_PORT {p4 p2 p1} [get_pins {west/bay/sw/p[0]}]
",
    )
    .unwrap();
    let manifest = dir.join("design.json");
    let mut input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    input["objectives"] = json!(["RT_PREFERRED_PORT"]);
    fs::write(&manifest, input.to_string()).unwrap();

    let before = model_store::flat_expansions_on_this_thread();
    let archive = tempfile::tempdir().unwrap();
    let built_archive = model_store::physical::build_archive(
        &design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let rebuilt = model_store::physical::rebuild_matching(
        &design,
        replay_dir.path(),
        ConstraintMode::Strict,
        &built_archive.seal,
    )
    .unwrap();
    assert_eq!(
        (&rebuilt.model_id, &rebuilt.sha256),
        (&built_archive.seal.model_id, &built_archive.seal.sha256)
    );
    project.close().unwrap();

    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
    assert_eq!(
        resolution
            .candidates
            .iter()
            .map(|c| c.feasible)
            .collect::<Vec<_>>(),
        [false, false, false, false, true, true, false, true, true]
    );
    assert_eq!(
        resolution
            .selected_ports
            .iter()
            .map(|p| (p.owner.as_str(), p.terminal.as_str(), p.pinned))
            .collect::<Vec<_>>(),
        [
            ("east/bay/sw", "p4", false),
            ("east/bay/sw", "p0", true),
            ("west/bay/sw", "p4", false),
            ("west/bay/sw", "p0", true),
        ]
    );
    assert!(term_graph::producer_fact(&saved, "constraints")
        .unwrap()
        .is_some());
    let authored = saved.producer["constraint_evaluation"]["blocks"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(authored["obligations"].as_array().unwrap().len(), 1);
    assert_eq!(authored["obligations"][0]["target_set"]["kind"], "pin");
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn a_multi_target_hard_port_selector_is_still_refused() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    let project = scoped_switch_pool(true);
    let design = project.path().join("design.v");

    fs::write(
        project.path().join("constraints.tcl"),
        r"# A later hard clause cannot make this invalid selector a successful search.
set_property RT_PHYSICAL_PORT p0 [get_pins -regexp {^(east|west)/bay/sw/p\[1\]$}]
set_property RT_PHYSICAL_PORT p2 [get_pins {west/bay/sw/p[0]}]
",
    )
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    let normalized = model_store::physical::build_archive(
        &design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .err()
    .expect("the normalized compiler accepted two hard pin targets");
    assert!(
        format!("{normalized:#}")
            .contains("constraints.tcl:2: property RT_PHYSICAL_PORT requires exactly one target"),
        "{normalized:#}"
    );
}

#[test]
fn unranked_wrapper_fixed_pool_coupled_and_parameterized_port_searches_match_flat_oracle() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    // 1. Unranked multi-matching with sibling RT_RACK_U + RT_REQUIRE_MODE,
    //    AND fixed RT_PHYSICAL_PORT + remaining pool ports in the same design.
    {
        let dir = project(
            "set_property RT_RACK_U 1 [get_cells rack/left]\n\
             set_property RT_RACK_U 3 [get_cells rack/mid]\n\
             set_property RT_RACK_U 5 [get_cells rack/right]\n\
             set_property RT_REQUIRE_MODE eth100 [get_nets {rack/left_end[0]}]\n\
             set_property RT_REQUIRE_MODE eth200 [get_nets {rack/left_end[1]}]\n\
             set_property RT_PHYSICAL_PORT p0 [get_pins {rack/left/uplink[0]}]\n",
            &[],
        );
        let specs_path = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
        {
            let mut srv1 = specs["components"][0].clone();
            srv1["id"] = json!("example.pool-server-1.v1");
            srv1["interfaces"]["uplink"]["binding"] = json!({"kind":"fixed","terminals":["p0"]});
            srv1["terminals"] = json!([
                {"id":"p0","logical_index":0,"modes":["eth100","eth200"],"connector":"LcDuplex"}
            ]);
            srv1["facts"]["rack_units"]["value"]["literal"] = json!(1);
            let sw = &mut specs["components"].as_array_mut().unwrap()[0];
            sw["kind"] = json!("switch");
            sw["switch_tier"] = json!("leaf");
            sw["interfaces"]["uplink"]["binding"]["allowed"] = json!(["p0", "p1", "p2", "p3"]);
            sw["terminals"][1]["modes"] = json!(["eth100"]);
            sw["terminals"].as_array_mut().unwrap().push(json!({
                "id":"p3","logical_index":3,"modes":["eth100","eth200"],"connector":"LcDuplex"
            }));
            specs["components"].as_array_mut().unwrap().push(srv1);
        }
        specs["components"].as_array_mut().unwrap().push(json!({
            "id":"example.rack.v1","revision":"1","kind":"rack",
            "source":{"title":"Rack","reference":"fixture","revision":"1"},
            "modes":[],"facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}}
        }));
        fs::write(&specs_path, specs.to_string()).unwrap();
        let hdl_path = dir.path().join("design.v");
        let hdl = fs::read_to_string(&hdl_path)
            .unwrap()
            .replace(
                "module design;\n    wire [1:0] left_end, right_end;\n    server left(.uplink(left_end));\n    server right(.uplink(right_end));\n    fiber cable0(.a(left_end[0]), .b(right_end[0]));\n    fiber cable1(.a(left_end[1]), .b(right_end[1]));\nendmodule",
                "(* blackbox, rt_spec = \"example.pool-server-1.v1\" *) module server1(inout wire uplink); endmodule\n(* rt_spec = \"example.rack.v1\" *) module rack_mod;\n    wire [1:0] left_end;\n    wire mid_end, right_end;\n    server left(.uplink(left_end));\n    server1 mid(.uplink(mid_end));\n    server1 right(.uplink(right_end));\n    fiber cable0(.a(left_end[0]), .b(mid_end));\n    fiber cable1(.a(left_end[1]), .b(right_end));\nendmodule\nmodule design; rack_mod rack(); endmodule",
            );
        fs::write(&hdl_path, hdl).unwrap();
        let entry = dir.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let res: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert!(res.candidates.len() >= 2);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 2. Deeper NicController through an intermediate non-device wrapper module (`server -> cage -> nic`).
    {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("wrapped");
        fs::create_dir(&dir).unwrap();
        let mut manifest = exported_pool_project(&dir);
        let specs_path = dir.join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
        specs["components"][0]["terminals"][0]["export"] =
            json!({"instance":["cage", "nic"], "interface":"uplink", "bit":0});
        fs::write(&specs_path, specs.to_string()).unwrap();
        let hdl_path = dir.join("design.v");
        let hdl = fs::read_to_string(&hdl_path).unwrap().replace(
            "(* rt_spec = \"example.server.v1\" *)\nmodule server(inout wire uplink); nic nic(.uplink(uplink)); endmodule",
            "module cage(inout wire uplink); nic nic(.uplink(uplink)); endmodule\n(* rt_spec = \"example.server.v1\" *)\nmodule server(inout wire uplink); cage cage(.uplink(uplink)); endmodule",
        );
        fs::write(&hdl_path, hdl).unwrap();
        fs::write(
            dir.join("constraints.tcl"),
            "set_property RT_PREFERRED_PORT {phy1 phy0} [get_pins {left/cage/nic/uplink}]\n\
             set_property RT_PHYSICAL_PORT phy0 [get_pins {right/cage/nic/uplink}]\n",
        )
        .unwrap();
        manifest["resource_budgets"] = json!({});
        let entry = dir.join("design.json");
        fs::write(&entry, manifest.to_string()).unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let res: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert_eq!(
            res.selected_ports
                .iter()
                .map(|p| (p.owner.as_str(), p.terminal.as_str()))
                .collect::<Vec<_>>(),
            [("left/cage/nic", "phy1"), ("right/cage/nic", "phy0")]
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 3. Multi-value parameter_domains + ports, and Device + Port coupled product.
    for with_device in [false, true] {
        let dir = project(
            if with_device {
                "set_property RT_ALLOWED_DEVICES {example.pool-server.v1 example.pool-server-b.v1} [get_cells sw/left]\n\
                 set_property RT_PREFERRED_DEVICE {example.pool-server-b.v1 example.pool-server.v1} [get_cells sw/left]\n\
                 set_property RT_PREFERRED_PORT {p1 p0} [get_pins {sw/left/uplink[0]}]\n"
            } else {
                "set_property RT_PREFERRED_PORT {p1 p0} [get_pins {left/uplink[0]}]\n"
            },
            if with_device {
                &["RT_PREFERRED_DEVICE", "RT_PREFERRED_PORT"][..]
            } else {
                &["RT_PREFERRED_PORT"][..]
            },
        );
        let specs_path = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
        {
            let sw = &mut specs["components"].as_array_mut().unwrap()[0];
            sw["kind"] = json!("switch");
            sw["switch_tier"] = json!("leaf");
        }
        let mut srv_b = specs["components"][0].clone();
        srv_b["id"] = json!("example.pool-server-b.v1");
        let mut right_srv = specs["components"][0].clone();
        right_srv["id"] = json!("example.pool-server-right.v1");
        right_srv["kind"] = json!("computer");
        right_srv.as_object_mut().unwrap().remove("switch_tier");
        right_srv["interfaces"]["uplink"]["binding"]["allowed"] = json!(["p0", "p1"]);
        right_srv["terminals"] = json!([
            specs["components"][0]["terminals"][0].clone(),
            specs["components"][0]["terminals"][1].clone()
        ]);
        specs["components"]
            .as_array_mut()
            .unwrap()
            .extend([srv_b, right_srv]);
        fs::write(&specs_path, specs.to_string()).unwrap();
        let hdl_path = dir.path().join("design.v");
        let base_hdl = fs::read_to_string(&hdl_path).unwrap();
        let hdl = if with_device {
            base_hdl
                .replace(
                    "module design;",
                    "(* blackbox, rt_spec = \"example.pool-server-b.v1\" *)\nmodule server_b(inout wire [1:0] uplink); endmodule\n(* blackbox, rt_spec = \"example.pool-server-right.v1\" *)\nmodule server_r(inout wire [1:0] uplink); endmodule\nmodule design #(parameter DEV=0);",
                )
                .replace(
                    "server left(.uplink(left_end));",
                    "if (DEV==0) begin : sw server left(.uplink(left_end)); end else begin : sw server_b left(.uplink(left_end)); end",
                )
                .replace("server right(.uplink(right_end));", "server_r right(.uplink(right_end));")
        } else {
            base_hdl
                .replace(
                    "module design;",
                    "(* blackbox, rt_spec = \"example.pool-server-right.v1\" *)\nmodule server_r(inout wire [1:0] uplink); endmodule\nmodule design #(parameter EXTRA=1);",
                )
                .replace("server right(.uplink(right_end));", "server_r right(.uplink(right_end));")
        };
        fs::write(&hdl_path, hdl).unwrap();
        let entry = dir.path().join("design.json");
        let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
        manifest["parameter_domains"] = if with_device {
            json!({"DEV": [0, 1]})
        } else {
            json!({"EXTRA": [1, 2]})
        };
        fs::write(&entry, manifest.to_string()).unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let res: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert!(res.selected_ports.iter().any(|p| p.terminal == "p1"));
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 4. Port + Route coupled product.
    {
        let dir = project(
            "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins left/uplink]\n\
             set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins right/uplink]\n\
             set_property RT_ROUTE_POLICY fixed [get_cells cable0]\n\
             set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells cable0]\n\
             set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells cable0]\n\
             set_property RT_PREFERRED_PORT {p2 p1} [get_pins left/mgmt]\n",
            &["RT_PREFERRED_PORT", "RT_PREFERRED_ROUTE"],
        );
        let source = json!({"title":"Site","reference":"fixture","revision":"1"});
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.pool-sw.v1" *) module pool_sw(inout wire uplink, mgmt); endmodule
(* blackbox, rt_spec = "example.fixed-srv.v1" *) module fixed_srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site_box; endmodule
module design;
    site_box site();
    wire lu, ru, lm, rm;
    pool_sw left(.uplink(lu), .mgmt(lm));
    fixed_srv right(.uplink(ru));
    fixed_srv right_m(.uplink(rm));
    fiber cable0(.a(lu), .b(ru));
    fiber cable1(.a(lm), .b(rm));
endmodule
"#,
        )
        .unwrap();
        let specs_path = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
        specs["components"][1]["facts"]["length"]["value"]["literal"] = json!(9000);
        let mut sw = specs["components"][0].clone();
        sw["id"] = json!("example.pool-sw.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p0"]}},
            "mgmt":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["p1","p2"]}}
        });
        sw["terminals"] = json!([
            {"id":"p0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"p1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"p2","logical_index":2,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        let mut fsrv = specs["components"][0].clone();
        fsrv.as_object_mut().unwrap().remove("switch_tier");
        fsrv["id"] = json!("example.fixed-srv.v1");
        fsrv["kind"] = json!("computer");
        fsrv["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p0"]}}
        });
        fsrv["terminals"] = json!([
            {"id":"p0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        specs["components"].as_array_mut().unwrap().extend([
            sw,
            fsrv,
            json!({
                "id":"example.site.v1","revision":"1","kind":"datacenter","source":source,
                "physical_context":{
                    "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},
                    "pathways":[{"id":"tray","name":"Tray","room":"room","segments":[
                        {"id":"a0x","from":"l0","to":"m0","polyline":[[1,2,1],[3,2,1]]},
                        {"id":"a0y","from":"m0","to":"r0","polyline":[[3,2,1],[5,2,1]]},
                        {"id":"b0x","from":"l0","to":"m1","polyline":[[1,2,1],[1,2,3]]},
                        {"id":"b0y","from":"m1","to":"n1","polyline":[[1,2,3],[5,2,3]]},
                        {"id":"b0z","from":"n1","to":"r0","polyline":[[5,2,3],[5,2,1]]}
                    ]}],
                    "route_policies":[{"id":"fixed","objective":"manual"}]
                }
            }),
        ]);
        fs::write(&specs_path, specs.to_string()).unwrap();
        let entry = dir.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let res: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert_eq!(res.selected_ports[0].terminal, "p2");
        assert_eq!(res.selected_routes[0].segments, vec!["b0x", "b0y", "b0z"]);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn bug_c_nic_differing_modes_and_hard_safety_invariant() {
    use fabric_engine::{build::model_checks, build::uncomposed, model_store};
    use fabric_model::optical::ConstraintMode;

    // 1. Multi-bit (width=2) NicController pool with differing modes and objectives=["RT_PREFERRED_PORT"] (no Tcl clause)
    {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("nic_w2");
        fs::create_dir(&dir).unwrap();
        let mut manifest = exported_pool_project(&dir);
        let specs_path = dir.join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
        for c in specs["components"].as_array_mut().unwrap() {
            if c["id"] == "example.pooled-nic.v1" {
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
                c["interfaces"]["uplink"]["binding"] = json!({
                    "kind": "pool", "width": 2, "allowed": ["phy0", "phy1"]
                });
                c["terminals"] = json!([
                    {"id":"phy0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
                    {"id":"phy1","logical_index":1,"modes":["eth100","eth200"],"connector":"LcDuplex"}
                ]);
            }
            if c["id"] == "example.server.v1" {
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}}
                ]);
                c["interfaces"]["uplink"]["binding"] = json!({
                    "kind": "fixed", "terminals": ["u0", "u1"]
                });
                c["terminals"] = json!([
                    {"id":"u0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex","export":{"instance":["nic"],"interface":"uplink","bit":0}},
                    {"id":"u1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex","export":{"instance":["nic"],"interface":"uplink","bit":1}}
                ]);
            }
            if c["id"] == "example.fiber.v1" {
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
                c["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
                c["terminals"][1]["modes"] = json!(["eth100", "eth200"]);
            }
        }
        let mut sw = specs["components"][0].clone();
        sw["id"] = json!("example.sw.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["modes"] = json!([
            {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}}
        ]);
        sw["interfaces"] = json!({
            "p0":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]}},
            "p1":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]}}
        });
        sw["terminals"] = json!([
            {"id":"t0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"t1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        specs["components"].as_array_mut().unwrap().push(sw);
        fs::write(&specs_path, specs.to_string()).unwrap();
        let hdl = r#"
(* blackbox, rt_spec = "example.pooled-nic.v1" *)
module nic(inout wire [1:0] uplink); endmodule
(* rt_spec = "example.server.v1" *)
module server(inout wire [1:0] uplink); nic nic(.uplink(uplink)); endmodule
(* blackbox, rt_spec = "example.sw.v1" *)
module sw(inout wire p0, p1); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design;
    wire [1:0] left_end;
    wire s0, s1;
    server left(.uplink(left_end));
    sw leaf(.p0(s0), .p1(s1));
    fiber cable0(.a(left_end[0]), .b(s0));
    fiber cable1(.a(left_end[1]), .b(s1));
endmodule
"#;
        fs::write(dir.join("design.v"), hdl).unwrap();
        fs::write(dir.join("constraints.tcl"), "").unwrap();
        manifest["objectives"] = json!(["RT_PREFERRED_PORT"]);
        manifest["resource_budgets"] = json!({});
        let entry = dir.join("design.json");
        fs::write(&entry, manifest.to_string()).unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 2. Hard safety invariant: unsupported pool (connector omitted on ranked pool terminal)
    //    NEVER silently drops RT_PREFERRED_PORT — must return Uncomposed(LADDER_PORTS),
    //    both with and without an RT_PREFERRED_PORT Tcl clause.
    for with_tcl in [false, true] {
        let dir = project(
            if with_tcl {
                "set_property RT_PREFERRED_PORT {p1 p0} [get_pins {left/uplink[0]}]\n"
            } else {
                ""
            },
            &["RT_PREFERRED_PORT"],
        );
        let specs_path = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
        specs["components"][0]["terminals"][0]
            .as_object_mut()
            .unwrap()
            .remove("connector");
        fs::write(&specs_path, specs.to_string()).unwrap();
        let entry = dir.path().join("design.json");
        let out = tempfile::tempdir().unwrap();
        let err = match model_store::physical::build_archive(
            &entry,
            out.path(),
            ConstraintMode::Strict,
            false,
        ) {
            Err(err) => err,
            Ok(_) => panic!("expected Uncomposed refusal"),
        };
        assert!(
            uncomposed::is_uncomposed(&err),
            "expected Uncomposed refusal, got: {err:#}"
        );
        assert!(
            format!("{err:#}").contains(model_checks::LADDER_PORTS),
            "expected LADDER_PORTS refusal, got: {err:#}"
        );
    }

    // 3. Non-regression controls:
    //    (a) Pool-free (Fixed-only) design with objectives=["RT_PREFERRED_PORT"] passes & verifies.
    //    (b) Fixed interface RT_PHYSICAL_PORT matching passes, mismatching rejects with ConstraintRejection (not LADDER_PORTS).
    for (tcl, expect_ok) in [
        ("", true),
        (
            "set_property RT_PHYSICAL_PORT p0 [get_pins site/left/uplink]\n",
            true,
        ),
        (
            "set_property RT_PHYSICAL_PORT p1 [get_pins site/left/uplink]\n",
            false,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id":"example.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[]
                },
                {
                    "id":"example.fixed-srv.v1","revision":"1","kind":"computer","source":source,
                    "modes":[{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}}],
                    "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p0"]}}},
                    "terminals":[{"id":"p0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"}]
                },
                {
                    "id":"example.fiber.v1","revision":"1","kind":"cable","source":source,
                    "modes":[{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}}],
                    "interfaces":{
                        "a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                        "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}
                    },
                    "terminals":[
                        {"id":"a","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
                        {"id":"b","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
                    ],
                    "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}},
                    "cable":{"medium":"fiber","fiber_strands":{"literal":2},"positions":{"literal":2}}
                }
            ]
        });
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.fixed-srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire w0, w1;
  srv left(.uplink(w0));
  srv right(.uplink(w1));
  fiber c(.a(w0), .b(w1));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        if expect_ok {
            let out = tempfile::tempdir().unwrap();
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
            let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
            model_store::physical::load_primary(&db).unwrap();
        } else {
            let out = tempfile::tempdir().unwrap();
            let err = match model_store::physical::build_archive(
                &entry,
                out.path(),
                ConstraintMode::Strict,
                false,
            ) {
                Err(err) => err,
                Ok(_) => panic!("expected fixed-port rejection"),
            };
            assert!(
                !uncomposed::is_uncomposed(&err),
                "unexpected uncomposed: {err:#}"
            );
            assert!(
                format!("{err:#}").contains("immutable pin map"),
                "expected fixed-port rejection, got: {err:#}"
            );
        }
    }
}
