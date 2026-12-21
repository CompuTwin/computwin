#![cfg(feature = "verilog")]
//! RT-ARCH-124: explicitly permitted rack-unit placements are a resolved choice.
//!
//! Each case is compared with an independent exhaustive oracle written here:
//! it enumerates every assignment of the permitted start units (a pin fixes
//! its target), applies one-based bottom-up inclusive capacity and overlap
//! arithmetic, and ranks feasible assignments by ordered objectives and the
//! canonical (target, ascending start) order. It does not call engine code.
use fabric_engine::verilog_resolution::{ResolutionEvidence, ResolutionFailure};
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};
use std::{fs, path::Path};

const RACK_UNITS: u64 = 6;
/// Canonical target order with device heights.
const TARGETS: [(&str, u64); 2] = [("rack/cooler", 2), ("rack/supply", 1)];

fn specifications(supply_height: Option<u64>) -> Value {
    let source =
        json!({"title":"Illustrative placement fixture", "reference":"fixture", "revision":"1"});
    let height = |h: Option<u64>| match h {
        Some(h) => json!({"rack_units":{"value":{"literal":h},"unit":"rack_units"}}),
        None => json!({}),
    };
    json!({"format":"computwin.specifications.v1","components":[
        {"id":"rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
         "facts":height(Some(RACK_UNITS))},
        {"id":"cooler.v1","revision":"1","kind":"rack_equipment","rack_equipment":{"role":"cooling"},
         "source":source,"modes":[],"facts":height(Some(2))},
        {"id":"power.v1","revision":"1","kind":"rack_equipment","rack_equipment":{"role":"power"},
         "source":source,"modes":[],"facts":height(supply_height)}
    ]})
}

const HDL: &str = "module design; rack_type rack(); endmodule\n\
(* rt_spec=\"rack.v1\" *) module rack_type; cooler_type cooler(); power_type supply(); endmodule\n\
(* blackbox, rt_spec=\"cooler.v1\" *) module cooler_type; endmodule\n\
(* blackbox, rt_spec=\"power.v1\" *) module power_type; endmodule\n";

fn project(script: &str, objectives: &[&str], specs: &Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"), HDL).unwrap();
    fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
               "specifications":["specifications.json"],"constraints":["constraints.tcl"],
               "parameters":{},"parameter_domains":{},"objectives":objectives})
        .to_string(),
    )
    .unwrap();
    dir
}

#[derive(Debug)]
struct PlacementModel {
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    stored: fabric_engine::model_store::StoredModel,
    resolution: ResolutionEvidence,
}

impl PlacementModel {
    fn fabric(&self) -> fabric_model::FabricDef {
        self.stored.fabric().unwrap()
    }
}

fn resolve_entry(entry: &Path) -> anyhow::Result<PlacementModel> {
    use fabric_engine::{model_store::physical, term_graph::producer_fact};
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let resolution = producer_fact(&stored, "resolution")?
        .or_else(|| stored.producer.get("resolution").cloned())
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    Ok(PlacementModel {
        archive,
        seal: built.seal,
        stored,
        resolution,
    })
}

fn resolve(dir: &Path) -> anyhow::Result<PlacementModel> {
    let entry = if dir.join("design.json").exists() {
        dir.join("design.json")
    } else {
        dir.join("design.v")
    };
    resolve_entry(&entry)
}

fn list(values: &[u64]) -> String {
    values
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone, Default)]
struct Case {
    allowed: [&'static [u64]; 2],
    pin: Option<(usize, u64)>,
    preferences: [Option<Vec<u64>>; 2],
    objectives: Vec<&'static str>,
}
impl Case {
    fn script(&self) -> String {
        let mut script = String::new();
        for (index, (target, _)) in TARGETS.iter().enumerate() {
            script.push_str(&format!(
                "set_property RT_ALLOWED_RACK_U {{{}}} [get_cells {target}]\n",
                list(self.allowed[index])
            ));
            if let Some(order) = &self.preferences[index] {
                script.push_str(&format!(
                    "set_property RT_PREFERRED_RACK_U {{{}}} [get_cells {target}]\n",
                    list(order)
                ));
            }
        }
        if let Some((index, start)) = self.pin {
            script.push_str(&format!(
                "set_property RT_RACK_U {start} [get_cells {}]\n",
                TARGETS[index].0
            ));
        }
        script
    }
}

#[derive(Debug, Clone)]
struct Oracle {
    starts: [u64; 2],
    feasible: bool,
    ranks: Vec<Vec<u64>>,
}

fn rank(order: &[u64], value: u64) -> u64 {
    order
        .iter()
        .position(|v| *v == value)
        .unwrap_or(order.len()) as u64
}

fn oracle(case: &Case) -> Vec<Oracle> {
    let domain = |index: usize| -> Vec<u64> {
        match case.pin {
            Some((pinned, start)) if pinned == index => vec![start],
            _ => {
                let mut values = case.allowed[index].to_vec();
                values.sort_unstable();
                values
            }
        }
    };
    let mut result = Vec::new();
    for a in domain(0) {
        for b in domain(1) {
            let starts = [a, b];
            let mut feasible = true;
            let mut spans = Vec::new();
            for (index, (_, height)) in TARGETS.iter().enumerate() {
                let start = starts[index];
                // A pin is a hard requirement that must also be permitted.
                feasible &= case.allowed[index].contains(&start);
                let end = start + height - 1;
                feasible &= start >= 1 && end <= RACK_UNITS;
                spans.push((start, end));
            }
            feasible &= spans[0].1 < spans[1].0 || spans[1].1 < spans[0].0;
            let ranks = if feasible {
                case.objectives
                    .iter()
                    .map(|objective| {
                        assert_eq!(*objective, "RT_PREFERRED_RACK_U");
                        (0..2)
                            .filter_map(|i| {
                                case.preferences[i].as_ref().map(|o| rank(o, starts[i]))
                            })
                            .collect()
                    })
                    .collect()
            } else {
                Vec::new()
            };
            result.push(Oracle {
                starts,
                feasible,
                ranks,
            });
        }
    }
    assert!(result.windows(2).all(|w| w[0].starts < w[1].starts));
    result
}

fn starts(choices: &[fabric_engine::verilog_placement_choice::PlacementChoice]) -> [u64; 2] {
    assert_eq!(choices.len(), 2, "{choices:?}");
    let mut result = [0; 2];
    for (index, (target, _)) in TARGETS.iter().enumerate() {
        assert_eq!(choices[index].target, *target);
        result[index] = choices[index].start_u;
    }
    result
}

fn check(case: &Case) {
    let expected = oracle(case);
    let feasible = expected.iter().filter(|c| c.feasible);
    let selection = if case.objectives.is_empty() {
        feasible.into_iter().next()
    } else {
        feasible.min_by(|a, b| (&a.ranks, a.starts).cmp(&(&b.ranks, b.starts)))
    };
    let dir = project(&case.script(), &case.objectives, &specifications(Some(1)));
    match (selection, resolve(dir.path())) {
        (Some(chosen), Ok(design)) => {
            assert_eq!(
                starts(&design.resolution.selected_placements),
                chosen.starts,
                "{case:?}"
            );
            let fabric = design.fabric();
            for (index, (target, height)) in TARGETS.iter().enumerate() {
                assert_eq!(
                    fabric.device_rack_placements[*target],
                    fabric_model::RackPlacement {
                        rack_path: "rack".into(),
                        start_u: chosen.starts[index].try_into().unwrap(),
                        height_u: (*height).try_into().unwrap(),
                    },
                    "{case:?}"
                );
                assert_eq!(
                    design.resolution.selected_placements[index].pinned,
                    case.pin.is_some_and(|(pinned, _)| pinned == index)
                );
            }
            let evaluated = &design.resolution.candidates;
            if case.objectives.is_empty() {
                let first = expected.iter().position(|c| c.feasible).unwrap();
                assert_eq!(evaluated.len(), first + 1, "{case:?}");
            } else {
                assert_eq!(evaluated.len(), expected.len(), "{case:?}");
            }
            for (engine, oracle) in evaluated.iter().zip(&expected) {
                assert_eq!(starts(&engine.placements), oracle.starts, "{case:?}");
                assert_eq!(engine.feasible, oracle.feasible, "{case:?} {oracle:?}");
                if oracle.feasible {
                    assert_eq!(engine.objective_ranks.as_ref(), Some(&oracle.ranks));
                } else {
                    assert!(engine.constraint_failure.is_some(), "{case:?}");
                }
            }
            let (_, db) =
                fabric_engine::model_store::physical::open_archive(design.archive.path()).unwrap();
            let restored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
            assert_eq!(
                restored.producer["resolution"],
                design.stored.producer["resolution"]
            );
        }
        (None, Err(error)) => match error.downcast_ref::<ResolutionFailure>() {
            Some(ResolutionFailure::Infeasible(candidates)) => {
                assert_eq!(candidates.len(), expected.len(), "{case:?}: {error:#}");
                for (engine, oracle) in candidates.iter().zip(&expected) {
                    assert_eq!(starts(&engine.placements), oracle.starts, "{case:?}");
                    assert!(!engine.feasible && engine.constraint_failure.is_some());
                }
            }
            _ => panic!("{case:?}: expected exhaustive infeasibility, got {error:#}"),
        },
        (Some(chosen), Err(error)) => {
            panic!("{case:?}: oracle feasible {chosen:?}, engine failed: {error:#}")
        }
        (None, Ok(design)) => panic!(
            "{case:?}: oracle infeasible, engine selected {:?}",
            design.resolution.selected_placements
        ),
    }
}

#[test]
fn exhaustive_placement_oracle_matches_selection_ranking_and_infeasibility_proofs() {
    // Cooler is 2U in a 6U rack: start 6 exceeds capacity.
    const COOLER: [&[u64]; 3] = [&[1, 3, 5], &[6, 2, 5], &[5, 6]];
    const SUPPLY: [&[u64]; 3] = [&[1, 2, 6], &[2, 6], &[6]];
    const PINS: [Option<(usize, u64)>; 3] = [None, Some((1, 6)), Some((0, 3))];
    let mut cases = 0;
    let mut infeasible = 0;
    for cooler in COOLER {
        for supply in SUPPLY {
            for pin in PINS {
                let reversed = |values: &[u64]| {
                    let mut v = values.to_vec();
                    v.sort_unstable();
                    v.reverse();
                    v
                };
                let preferences: [([Option<Vec<u64>>; 2], Vec<&str>); 4] = [
                    ([None, None], vec![]),
                    ([None, None], vec!["RT_PREFERRED_RACK_U"]),
                    ([Some(reversed(cooler)), None], vec!["RT_PREFERRED_RACK_U"]),
                    (
                        [None, Some(vec![*supply.iter().max().unwrap()])],
                        vec!["RT_PREFERRED_RACK_U"],
                    ),
                ];
                for (preferences, objectives) in preferences {
                    let case = Case {
                        allowed: [cooler, supply],
                        pin,
                        preferences,
                        objectives,
                    };
                    if !oracle(&case).iter().any(|c| c.feasible) {
                        infeasible += 1;
                    }
                    check(&case);
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 108);
    assert!(infeasible > 0 && infeasible < cases, "{infeasible}");
}

#[test]
fn ordered_rack_preferences_are_lexicographic_by_target_not_summed() {
    // Cooler preference dominates: its best start 5 forces supply to 1 or 2.
    check(&Case {
        allowed: [&[1, 3, 5], &[1, 2, 6]],
        preferences: [Some(vec![5, 3, 1]), Some(vec![6, 2, 1])],
        objectives: vec!["RT_PREFERRED_RACK_U"],
        ..Default::default()
    });
}

#[test]
fn preference_change_alters_placement_while_hard_constraints_hold() {
    let select = |order: &str| {
        let script = format!(
            "set_property RT_ALLOWED_RACK_U {{1 3 5}} [get_cells rack/cooler]\n\
             set_property RT_ALLOWED_RACK_U {{6}} [get_cells rack/supply]\n\
             set_property RT_PREFERRED_RACK_U {{{order}}} [get_cells rack/cooler]\n"
        );
        let dir = project(&script, &["RT_PREFERRED_RACK_U"], &specifications(Some(1)));
        let design = resolve(dir.path()).unwrap();
        starts(&design.resolution.selected_placements)
    };
    assert_eq!(select("1 3"), [1, 6]);
    assert_eq!(select("3 1"), [3, 6]);
    // Preferred 5 would overlap the supply at U6; the hard overlap check wins.
    assert_eq!(select("5 3"), [3, 6]);
}

#[test]
fn invalid_placement_inputs_are_errors_not_infeasibility() {
    let base = "set_property RT_ALLOWED_RACK_U {1 3} [get_cells rack/cooler]\n";
    for (script, objectives, needle) in [
        (
            format!("{base}set_property RT_PREFERRED_RACK_U {{3 5}} [get_cells rack/cooler]\n"),
            vec!["RT_PREFERRED_RACK_U"],
            "outside the permitted set",
        ),
        (
            format!("{base}set_property RT_PREFERRED_RACK_U {{3}} [get_cells rack/cooler]\n"),
            vec![],
            "requires its manifest objective",
        ),
        (
            "set_property RT_RACK_U 1 [get_cells rack/supply]\nset_property RT_PREFERRED_RACK_U {1} [get_cells rack/supply]\n".to_owned(),
            vec!["RT_PREFERRED_RACK_U"],
            "requires RT_ALLOWED_RACK_U",
        ),
        (
            "set_property RT_ALLOWED_RACK_U {01 3} [get_cells rack/cooler]\n".to_owned(),
            vec![],
            "positive canonical decimal",
        ),
        (
            "set_property RT_ALLOWED_RACK_U {1} [get_cells rack]\n".to_owned(),
            vec![],
            "cannot occupy rack units",
        ),
    ] {
        let dir = project(&script, &objectives, &specifications(Some(1)));
        let error = resolve(dir.path()).unwrap_err();
        assert!(
            error.downcast_ref::<ResolutionFailure>().is_none(),
            "{script}: {error:#}"
        );
        assert!(format!("{error:#}").contains(needle), "{script}: {error:#}");
    }
}

#[test]
fn missing_height_fact_on_a_permitted_target_is_an_error_not_infeasibility() {
    let dir = project(
        "set_property RT_ALLOWED_RACK_U {1 3} [get_cells rack/supply]\n",
        &[],
        &specifications(None),
    );
    let error = resolve(dir.path()).unwrap_err();
    assert!(
        error.downcast_ref::<ResolutionFailure>().is_none(),
        "{error:#}"
    );
    assert!(format!("{error:#}").contains("rack_units"), "{error:#}");
}

#[test]
fn placement_budgets_never_publish_or_claim_infeasibility() {
    let parameterize_top = |dir: &Path, domain_len: i64, resolution_seconds: Option<u64>| {
        let hdl_path = dir.join("design.v");
        let hdl = fs::read_to_string(&hdl_path)
            .unwrap()
            .replace("module design;", "module design #(parameter EXTRA = 0);");
        fs::write(&hdl_path, hdl).unwrap();
        let manifest_path = dir.join("design.json");
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest["parameter_domains"] = json!({"EXTRA": (0..domain_len).collect::<Vec<i64>>()});
        if let Some(secs) = resolution_seconds {
            manifest["resource_budgets"]["resolution_seconds"] = json!(secs);
        }
        fs::write(&manifest_path, manifest.to_string()).unwrap();
    };

    // 2 x 1 = 2 candidates, all infeasible (cooler U5..U6 or U6..U7 vs supply U6).
    let infeasible = "set_property RT_ALLOWED_RACK_U {5 6} [get_cells rack/cooler]\nset_property RT_ALLOWED_RACK_U {6} [get_cells rack/supply]\n";
    let limited_dir = project(infeasible, &[], &specifications(Some(1)));
    parameterize_top(limited_dir.path(), 4096, None);
    let error = resolve(limited_dir.path()).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::ResourceLimit(_))
        ),
        "{error:#}"
    );
    let dir = project(infeasible, &[], &specifications(Some(1)));
    let error = resolve(dir.path()).unwrap_err();
    assert!(
        matches!(error.downcast_ref::<ResolutionFailure>(), Some(ResolutionFailure::Infeasible(c)) if c.len() == 2),
        "{error:#}"
    );
    // A ranked optimum needs every candidate.
    let ranked = "set_property RT_ALLOWED_RACK_U {1 3 5} [get_cells rack/cooler]\nset_property RT_PREFERRED_RACK_U {5} [get_cells rack/cooler]\n";
    let ranked_limited = project(ranked, &["RT_PREFERRED_RACK_U"], &specifications(Some(1)));
    parameterize_top(ranked_limited.path(), 4095, None);
    let error = resolve(ranked_limited.path()).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::ResourceLimit(_))
        ),
        "{error:#}"
    );
    let ranked_timed = project(ranked, &["RT_PREFERRED_RACK_U"], &specifications(Some(1)));
    parameterize_top(ranked_timed.path(), 256, Some(1));
    let error = resolve(ranked_timed.path()).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::Watchdog(_))
        ),
        "{error:#}"
    );
}

#[test]
fn persisted_placement_decisions_reject_tampering() {
    use fabric_engine::model_store::{self, physical};

    let dir = project(
        "set_property RT_ALLOWED_RACK_U {1 3 5} [get_cells rack/cooler]\n\
         set_property RT_ALLOWED_RACK_U {1 2 6} [get_cells rack/supply]\n\
         set_property RT_PREFERRED_RACK_U {3 1} [get_cells rack/cooler]\n",
        &["RT_PREFERRED_RACK_U"],
        &specifications(Some(1)),
    );
    let design = resolve(dir.path()).unwrap();
    assert_eq!(starts(&design.resolution.selected_placements), [3, 1]);
    // Source-bound explanations: line 1 permits the cooler, line 2 the supply
    // and line 3 ranks the cooler. Decisions are in canonical target order.
    let origin = |line: u32| {
        vec![fabric_verilog::constraints::ConstraintOrigin {
            file: "constraints.tcl".into(),
            line: Some(line),
        }]
    };
    assert_eq!(
        design.resolution.selected_placements[0].target,
        "rack/cooler"
    );
    assert_eq!(design.resolution.selected_placements[0].sources, origin(1));
    assert_eq!(design.resolution.selected_placements[1].sources, origin(2));
    assert_eq!(design.resolution.placement_preference_assessments.len(), 1);
    assert_eq!(
        design.resolution.placement_preference_assessments[0].sources,
        origin(3)
    );

    let (_, db) = physical::open_archive(design.archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let saved =
        model_store::SavedReportModel::from_physical(std::sync::Arc::new(stored.clone())).unwrap();
    assert_eq!(
        saved.stored().producer["resolution"],
        stored.producer["resolution"]
    );

    // Tampering with persisted objective ranks in StoredModel fails SavedReportModel verification.
    let mut altered = stored;
    let winning = altered.producer.get_mut("resolution").unwrap()["candidates"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["feasible"] == true)
        .expect("feasible placement candidate");
    winning["objective_ranks"][0][0] = json!(9);
    assert!(
        model_store::SavedReportModel::from_physical(std::sync::Arc::new(altered)).is_err(),
        "forged placement rank was accepted"
    );

    // Byte tampering of model.sqlite fails sealed verification.
    let sqlite_path = design.archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    assert!(physical::open_sealed(&sqlite_path, &design.seal).is_err());
}

#[test]
fn parameter_candidates_keep_a_typed_rack_capacity_rejection_from_lowering() {
    use fabric_engine::model_store;

    let mut specs = specifications(Some(1));
    specs["components"][0]["facts"]["rack_units"]["value"] = json!({"parameter":"CAPACITY"});
    let source = project(
        "set_property RT_RACK_U 3 [get_cells rack/cooler]\n\
         set_property RT_RACK_U 1 [get_cells rack/supply]\n",
        &[],
        &specs,
    );
    let hdl = HDL
        .replace(
            "module design; rack_type rack();",
            "module design #(parameter CAPACITY=4); rack_type #(.CAPACITY(CAPACITY)) rack();",
        )
        .replace(
            "module rack_type;",
            "module rack_type #(parameter CAPACITY=4);",
        );
    fs::write(source.path().join("design.v"), hdl).unwrap();
    let entry = source.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
    manifest["parameter_domains"] = json!({"CAPACITY":[6,3,4]});
    fs::write(&entry, manifest.to_string()).unwrap();

    let before = model_store::flat_expansions_on_this_thread();
    let built = resolve_entry(&entry).unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    let expected = &built.resolution;
    assert_eq!(expected.candidates.len(), 3);
    for (candidate, capacity) in expected.candidates.iter().zip([3, 4, 6]) {
        assert_eq!(
            candidate.parameters["CAPACITY"],
            fabric_verilog::project::ParameterValue::Integer(capacity)
        );
        assert_eq!(candidate.feasible, 3 + 2 - 1 <= capacity);
    }
    assert_eq!(
        expected.selected["CAPACITY"],
        fabric_verilog::project::ParameterValue::Integer(4)
    );
    assert!(expected.candidates[0].constraint_failure.is_some());
    assert!(expected.candidates[0]
        .rejection
        .as_deref()
        .unwrap()
        .contains("capacity"));

    manifest["parameter_domains"]["CAPACITY"] = json!([3, 2]);
    fs::write(&entry, manifest.to_string()).unwrap();
    let before = model_store::flat_expansions_on_this_thread();
    let term_error = resolve_entry(&entry)
        .err()
        .expect("every authored rack is too short");
    let report = match term_error.downcast_ref::<ResolutionFailure>() {
        Some(ResolutionFailure::Infeasible(candidates)) => {
            serde_json::to_value(candidates).unwrap()
        }
        _ => panic!("expected a proved infeasible parameter domain: {term_error:#}"),
    };
    assert_eq!(report[0]["parameters"]["CAPACITY"], 2);
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(built.archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        saved.producer["resolution"],
        serde_json::to_value(expected).unwrap()
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn coupled_rack_mode_parameterized_and_non_leaf_rack_route_fallback_match_flat_oracle() {
    use fabric_engine::model_store;

    // 1. Multi-value parameter_domains + RT_ALLOWED_RACK_U / RT_PREFERRED_RACK_U.
    {
        let dir = project(
            "set_property RT_ALLOWED_RACK_U {1 3} [get_cells rack/cooler]\n\
             set_property RT_PREFERRED_RACK_U {3 1} [get_cells rack/cooler]\n\
             set_property RT_RACK_U 5 [get_cells rack/supply]\n",
            &["RT_PREFERRED_RACK_U"],
            &specifications(Some(1)),
        );
        let hdl = HDL.replace(
            "module design; rack_type rack();",
            "module design #(parameter EXTRA=1); rack_type rack();",
        );
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        let entry = dir.path().join("design.json");
        let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
        manifest["parameter_domains"] = json!({"EXTRA": [1, 2]});
        fs::write(&entry, manifest.to_string()).unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve_entry(&entry).unwrap();
        assert_eq!(built.resolution.candidates.len(), 4);
        assert_eq!(
            built.resolution.candidates[0]
                .objective_ranks
                .as_ref()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(built.resolution.selected_placements[0].start_u, 3);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 2. Rack + Mode coupled product (both objective orders).
    for objectives in [
        ["RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"],
        ["RT_PREFERRED_MODE", "RT_PREFERRED_RACK_U"],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = json!({"title":"Rack+Mode fixture","reference":"fixture","revision":"1"});
        let mode = |id: &str, rate: u64| json!({"id":id,"protocol":"ethernet","rate_bps":{"literal":rate},"lanes":{"literal":1}});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
                 "facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}}},
                {"id":"server.v1","revision":"1","kind":"computer","source":source,
                 "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
                 "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
                 "modes":[mode("eth100",100_000_000_000), mode("eth200",200_000_000_000)],
                 "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
                {"id":"fiber.v1","revision":"1","kind":"cable","source":source,
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                              {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
                 "modes":[mode("eth100",100_000_000_000), mode("eth200",200_000_000_000)],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}}
            ]
        });
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec="fiber.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec="rack.v1" *) module rack_type;
  wire l, r;
  server left(.uplink(l));
  server right(.uplink(r));
  fiber cable(.a(l), .b(r));
endmodule
module design; rack_type rack(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ALLOWED_RACK_U {1 3} [get_cells rack/left]\n\
             set_property RT_PREFERRED_RACK_U {3 1} [get_cells rack/left]\n\
             set_property RT_RACK_U 5 [get_cells rack/right]\n\
             set_property RT_PREFERRED_MODE {eth200 eth100} [get_nets rack/l]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["specifications.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve_entry(&entry).unwrap();
        assert_eq!(built.resolution.candidates.len(), 2);
        assert_eq!(
            built.resolution.candidates[0]
                .objective_ranks
                .as_ref()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(built.resolution.selected_placements[0].start_u, 3);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 3. Non-leaf Rack + Route fallback (nested inside a wrapper module without rack face geometry).
    {
        let dir = tempfile::tempdir().unwrap();
        let source =
            json!({"title":"Rack+Route fallback fixture","reference":"fixture","revision":"1"});
        let mode = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"site.v1","revision":"1","kind":"datacenter","source":source,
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
                 }},
                {"id":"rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
                 "facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}}},
                {"id":"server.v1","revision":"1","kind":"computer","source":source,
                 "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
                 "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}],
                 "modes":[mode.clone()],
                 "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
                {"id":"pkg.v1","revision":"1","kind":"cpu_package","source":source,"modes":[],"facts":{}},
                {"id":"fiber.v1","revision":"1","kind":"cable","source":source,
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                              {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
                 "modes":[mode],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":9000},"unit":"millimeters"}}}
            ]
        });
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="pkg.v1" *) module pkg; endmodule
(* rt_spec="server.v1" *) module server(inout wire uplink); pkg cpu(); endmodule
(* blackbox, rt_spec="fiber.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec="rack.v1" *) module rack_type(inout wire l, r);
  server left(.uplink(l));
  server right(.uplink(r));
endmodule
(* rt_spec="site.v1" *) module site_type;
  wire l, r;
  rack_type rack(.l(l), .r(r));
  fiber cable(.a(l), .b(r));
endmodule
module design; site_type site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/rack/left/uplink]\n\
             set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/rack/right/uplink]\n\
             set_property RT_ALLOWED_RACK_U {1 3} [get_cells site/rack/left]\n\
             set_property RT_PREFERRED_RACK_U {3 1} [get_cells site/rack/left]\n\
             set_property RT_RACK_U 5 [get_cells site/rack/right]\n\
             set_property RT_ROUTE_POLICY fixed [get_cells site/cable]\n\
             set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/cable]\n\
             set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/cable]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["specifications.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"]
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            stored.producer["resolution"]["selected_placements"][0]["start_u"],
            json!(3)
        );
        let replay_dir = tempfile::tempdir().unwrap();
        assert_eq!(
            model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn iter9_finding2_rack_route_without_port_faces_and_non_leaf_capacity_parity_verify_and_tamper() {
    use fabric_engine::model_store;

    // 1. 2-obj [Rack, Route] where moving server lacks `port_faces_nm` (fixed RT_CONNECTOR_POSITION_MM).
    // 2. Non-leaf 2-obj [Rack, Route] with capacity/overlap rejection (`Terms == Flat`, `routes` populated, verify + tamper).
    for non_leaf_cap in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let source = json!({"title":"Finding 2 fixture","reference":"fixture","revision":"1"});
        let mode = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"site.v1","revision":"1","kind":"datacenter","source":source,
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
                 }},
                {"id":"rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
                 "facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}}},
                {"id":"server.v1","revision":"1","kind":"computer","source":source,
                 "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
                 "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}],
                 "modes":[mode.clone()],
                 "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
                {"id":"pkg.v1","revision":"1","kind":"cpu_package","source":source,"modes":[],"facts":{}},
                {"id":"fiber.v1","revision":"1","kind":"cable","source":source,
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                              {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
                 "modes":[mode],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":9000},"unit":"millimeters"}}}
            ]
        });
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        let server_body = if non_leaf_cap { "pkg cpu();" } else { "" };
        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec="pkg.v1" *) module pkg; endmodule
(* rt_spec="server.v1" *) module server(inout wire uplink); {server_body} endmodule
(* blackbox, rt_spec="fiber.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec="rack.v1" *) module rack_type(inout wire l, r);
  server left(.uplink(l));
  server right(.uplink(r));
endmodule
(* rt_spec="site.v1" *) module site_type;
  wire l, r;
  rack_type rack(.l(l), .r(r));
  fiber cable(.a(l), .b(r));
endmodule
module design; site_type site(); endmodule
"#
            ),
        )
        .unwrap();
        let (allowed_u, pref_u) = if non_leaf_cap {
            ("{1 6}", "{6 1}")
        } else {
            ("{1 3}", "{3 1}")
        };
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/rack/left/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/rack/right/uplink]\n\
                 set_property RT_ALLOWED_RACK_U {allowed_u} [get_cells site/rack/left]\n\
                 set_property RT_PREFERRED_RACK_U {pref_u} [get_cells site/rack/left]\n\
                 set_property RT_RACK_U 5 [get_cells site/rack/right]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/cable]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/cable]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/cable]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["specifications.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"]
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        assert_eq!(
            model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        if non_leaf_cap {
            let cands = stored.producer["resolution"]["candidates"]
                .as_array()
                .unwrap();
            assert_eq!(cands.len(), 4);
            assert_eq!(cands[2]["feasible"], false);
            assert!(!cands[2]["routes"].as_array().unwrap().is_empty());
            assert!(cands[2]["rejection"]
                .as_str()
                .unwrap()
                .contains("exceeding"));
        }
    }
}

#[test]
fn iter10_rack_reach_fixed_port_pool_3obj_and_1obj_parity_verify_and_tamper() {
    use fabric_engine::model_store;

    let source =
        json!({"title":"Iter10 RackReach fixed pool fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
    let mode200 = json!({"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200_000_000_000_u64},"lanes":{"literal":1}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[],
             "physical_context":{"facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},"pathways":[],"route_policies":[]}},
            {"id":"fx.row.v1","revision":"1","kind":"row","source":source,"modes":[],"rack_facing":"+z"},
            {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
             "facts":{
                 "rack_units":{"value":{"literal":12},"unit":"rack_units"},
                 "width":{"value":{"literal":600},"unit":"millimeters"},
                 "depth":{"value":{"literal":1000},"unit":"millimeters"},
                 "height":{"value":{"literal":600},"unit":"millimeters"}
             },
             "rack_geometry":{"u_pitch_mm":"44.45","u_origin_mm":"0"}},
            {"id":"fx.server.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_nic.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"],
                           "export":{"instance":["nic"],"interface":"p","bit":0}}],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_no_face.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.pkg.v1","revision":"1","kind":"cpu_package","source":source,"modes":[],"facts":{}},
            {"id":"fx.sw.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                 "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
                 "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p_out"]}},
                 "p_mid":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p_mid"]}}
             },
             "terminals":[
                 {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"p_out","logical_index":2,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"p_mid","logical_index":3,"connector":"LcDuplex","modes":["eth100","eth200"]}
             ],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.cable_sa.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":9000},"unit":"millimeters"}}},
            {"id":"fx.cable_ra.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100, mode200],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":115},"unit":"millimeters"}}}
        ]
    });

    let cases: [(&str, Value, &str, bool, bool); 4] = [
        (
            "3obj_port_rack_mode",
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_MODE"
            ]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/sao]\n",
            false,
            false,
        ),
        (
            "1obj_rack_with_physical_port",
            json!(["RT_PREFERRED_RACK_U"]),
            "set_property RT_PHYSICAL_PORT pa1 [get_pins site/row/r0/sw_a/p_a]\n",
            false,
            false,
        ),
        (
            "multi_occupant_non_leaf_3obj",
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_MODE"
            ]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/sao]\n\
             set_property RT_ALLOWED_RACK_U {5 6} [get_cells site/row/r0/mid_a]\n\
             set_property RT_PREFERRED_RACK_U {5 6} [get_cells site/row/r0/mid_a]\n",
            true,
            true,
        ),
        (
            "2obj_rack_port_fixed_pool",
            json!(["RT_PREFERRED_RACK_U", "RT_PREFERRED_PORT"]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n",
            false,
            false,
        ),
    ];

    for (tag, objectives, extra_tcl, non_leaf_right, with_mid_a) in cases {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        let right_body = if non_leaf_right { "pkg cpu();" } else { "" };
        let mid_decl = if with_mid_a {
            "  server_no_face mid_a(.uplink(ma));\n"
        } else {
            ""
        };
        let mid_wire = if with_mid_a { ", ma, sm" } else { "" };
        let mid_port = if with_mid_a { ", .ma(ma), .sm(sm)" } else { "" };
        let sw_mid_port = if with_mid_a { ", .p_mid(sm)" } else { "" };
        let mid_cable = if with_mid_a {
            "  cable_sa c_ma(.a(ma), .b(sm));\n"
        } else {
            ""
        };
        let left_u = if with_mid_a { 9 } else { 6 };
        let sw_u = if with_mid_a { 11 } else { 8 };
        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec = "fx.pkg.v1" *) module pkg; endmodule
(* rt_spec = "fx.server.v1" *) module server(inout wire uplink); {right_body} endmodule
(* blackbox, rt_spec = "fx.server_no_face.v1" *) module server_no_face(inout wire uplink); endmodule
(* blackbox, rt_spec = "fx.sw.v1" *) module sw(inout wire p_a, p_a_out, p_mid); endmodule
(* blackbox, rt_spec = "fx.cable_sa.v1" *) module cable_sa(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.cable_ra.v1" *) module cable_ra(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, ra, sa, sao{mid_wire});
  server_no_face left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw sw_a(.p_a(sa), .p_a_out(sao){sw_mid_port});
{mid_decl}endmodule
(* rt_spec = "fx.row.v1" *) module row_mod(inout wire la, ra, sa, sao{mid_wire});
  rack_mod r0(.la(la), .ra(ra), .sa(sa), .sao(sao){mid_port});
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire la, ra, sa, sao{mid_wire};
  row_mod row(.la(la), .ra(ra), .sa(sa), .sao(sao){mid_port});
  cable_sa c_sa(.a(la), .b(sa));
  cable_ra c_ra(.a(sao), .b(ra));
{mid_cable}endmodule
module design; site_mod site(); endmodule
"#
            ),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ROW [get_cells site/row] [get_cells site/row/r0]\n\
                 set_property RT_POSITION_MM {{1000 2000 1000}} [get_cells site/row/r0]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2010 1600}} [get_pins site/row/r0/sw_a/p_a_out]\n\
                 set_property RT_RACK_U {left_u} [get_cells site/row/r0/left_a]\n\
                 set_property RT_RACK_U {sw_u} [get_cells site/row/r0/sw_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 2 3}} [get_cells site/row/r0/right_a]\n\
                 set_property RT_PREFERRED_RACK_U {{3 2 1}} [get_cells site/row/r0/right_a]\n\
                 {extra_tcl}"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap_or_else(|e| {
            panic!("{tag}: verify failed on valid unmodified build: {e:#}");
        });
        assert!(stored.producer["resolution"]["candidates"]
            .as_array()
            .is_some_and(|c| !c.is_empty()));
        let replay_dir = tempfile::tempdir().unwrap();
        assert_eq!(
            model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal,
            "{tag}: rebuild_matching seal mismatch"
        );
        assert_eq!(
            model_store::flat_expansions_on_this_thread(),
            before,
            "{tag}: unexpected flat expansion"
        );
    }
}

#[test]
fn iter11_unused_port_geometry_and_direct_pool_reach_parity_verify_and_tamper() {
    use fabric_engine::model_store;

    let source = json!({"title":"Iter11 RackReach & unused port_geometry fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
    let mode200 = json!({"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200_000_000_000_u64},"lanes":{"literal":1}});
    let cable_115 = json!({
        "id":"fx.cable_ra.v1","revision":"1","kind":"cable","source":source,
        "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                      "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
        "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                     {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
        "modes":[mode100.clone(), mode200.clone()],
        "cable":{"medium":"fiber","positions":{"literal":2}},
        "facts":{"length":{"value":{"literal":115},"unit":"millimeters"}}
    });
    let cable_50 = json!({
        "id":"fx.cable_short.v1","revision":"1","kind":"cable",
        "source":{"title":"Short cable stock","reference":"fixture","revision":"1"},
        "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                      "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
        "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                     {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
        "modes":[mode100.clone(), mode200.clone()],
        "cable":{"medium":"fiber","positions":{"literal":2}},
        "facts":{"length":{"value":{"literal":50},"unit":"millimeters"}}
    });
    let cable_500 = json!({
        "id":"fx.cable_long.v1","revision":"1","kind":"cable","source":source,
        "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                      "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
        "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                     {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
        "modes":[mode100.clone(), mode200.clone()],
        "cable":{"medium":"fiber","positions":{"literal":2}},
        "facts":{"length":{"value":{"literal":500},"unit":"millimeters"}}
    });
    let link_req = json!({
        "id":"fx.link.v1","revision":"1","kind":"link_request","source":source,
        "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},
                      "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}},
        "terminals":[{"id":"a","modes":[]},{"id":"b","modes":[]}],
        "modes":[]
    });
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[],
             "physical_context":{
                 "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},
                 "pathways":[{"id":"tray","name":"Tray","room":"room","segments":[
                     {"id":"a0x","from":"l0","to":"m0","polyline":[[1,2,1],[1.05,2,1]]},
                     {"id":"a0y","from":"m0","to":"r0","polyline":[[1.05,2,1],[1.1,2,1]]},
                     {"id":"b0x","from":"l0","to":"m1","polyline":[[1,2,1],[1,2,1.2]]},
                     {"id":"b0y","from":"m1","to":"n1","polyline":[[1,2,1.2],[1.1,2,1.2]]},
                     {"id":"b0z","from":"n1","to":"r0","polyline":[[1.1,2,1.2],[1.1,2,1]]}
                 ]}],
                 "route_policies":[{"id":"fixed","objective":"manual"}]
             }},
            {"id":"fx.row.v1","revision":"1","kind":"row","source":source,"modes":[],"rack_facing":"+z"},
            {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
             "facts":{
                 "rack_units":{"value":{"literal":12},"unit":"rack_units"},
                 "width":{"value":{"literal":600},"unit":"millimeters"},
                 "depth":{"value":{"literal":1000},"unit":"millimeters"},
                 "height":{"value":{"literal":600},"unit":"millimeters"}
             },
             "rack_geometry":{"u_pitch_mm":"44.45","u_origin_mm":"0"}},
            {"id":"fx.server.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_nic.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"],
                           "export":{"instance":["nic"],"interface":"p","bit":0}}],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_unused.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                 "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}},
                 "aux":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic1"]}}
             },
             "terminals":[
                 {"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"nic1","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}
             ],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0","nic1"],"x_mm":"0","y_mm":"10","x_pitch_mm":"20"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_no_face.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.pkg.v1","revision":"1","kind":"cpu_package","source":source,"modes":[],"facts":{}},
            {"id":"fx.nic_ctrl.v1","revision":"1","kind":"nic_controller","source":source,
             "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p"]}}},
             "terminals":[{"id":"p","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{}},
            {"id":"fx.sw_faced.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                 "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
                 "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p_out"]}}
             },
             "terminals":[
                 {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"p_out","logical_index":2,"connector":"LcDuplex","modes":["eth100","eth200"]}
             ],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["pa0","pa1","p_out"],"x_mm":"0","y_mm":"10","x_pitch_mm":"20"}],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.sw_faced_modes.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                 "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
                 "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p_out"]}}
             },
             "terminals":[
                 {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                 {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"p_out","logical_index":2,"connector":"LcDuplex","modes":["eth100","eth200"]}
             ],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["pa0","pa1","p_out"],"x_mm":"0","y_mm":"10","x_pitch_mm":"20"}],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.sw_fixed.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                 "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa0"]}},
                 "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p_out"]}}
             },
             "terminals":[
                 {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"p_out","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}
             ],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.sw_no_face.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                 "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
                 "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p_out"]}}
             },
             "terminals":[
                 {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"p_out","logical_index":2,"connector":"LcDuplex","modes":["eth100","eth200"]}
             ],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.cable_sa.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100, mode200],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":9000},"unit":"millimeters"}}},
            cable_115,
            cable_50,
            cable_500,
            link_req
        ]
    });

    #[derive(Clone, Copy)]
    enum RightKind {
        Leaf,
        NonLeafPkg,
        NonLeafNicCtrl,
        UnusedAux,
    }
    #[derive(Clone, Copy)]
    enum PeerKind {
        ExactPOut,
        DirectPool,
        DirectPOut,
        UnlocatedNoFace,
    }

    struct Case<'a> {
        tag: &'a str,
        objectives: Value,
        extra_tcl: &'a str,
        right: RightKind,
        peer: PeerKind,
        has_reach_reject: bool,
        has_pool_distance_swap: bool,
        face_tamper_port: Option<&'a str>,
        peer_face_tamper_port: Option<&'a str>,
    }

    let cases = [
        // Bug 1: unused port_geometry terminal (nic1) + RT_CONNECTOR_POSITION_MM peer
        Case {
            tag: "unused_port_geometry_terminal",
            objectives: json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"]),
            extra_tcl: "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
                        set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/sao]\n",
            right: RightKind::UnusedAux,
            peer: PeerKind::ExactPOut,
            has_reach_reject: true,
            has_pool_distance_swap: false,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: None,
        },
        // Bug 2 #1: 3-obj leaf direct port_geometry-to-port_geometry pool reach
        Case {
            tag: "3obj_leaf_direct_pool_reach",
            objectives: json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"]),
            extra_tcl: "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
                        set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/ra]\n",
            right: RightKind::Leaf,
            peer: PeerKind::DirectPool,
            has_reach_reject: true,
            has_pool_distance_swap: true,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: Some("pa0"),
        },
        // Bug 2 #2a: 3-obj non-leaf (server wrapping pkg) direct pool reach
        Case {
            tag: "3obj_non_leaf_pkg_direct_pool_reach",
            objectives: json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"]),
            extra_tcl: "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
                        set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/ra]\n",
            right: RightKind::NonLeafPkg,
            peer: PeerKind::DirectPool,
            has_reach_reject: true,
            has_pool_distance_swap: true,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: Some("pa0"),
        },
        // Bug 2 #2b: 3-obj non-leaf (Computer wrapping NicController) direct pool reach
        Case {
            tag: "3obj_non_leaf_nic_controller_direct_pool_reach",
            objectives: json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"]),
            extra_tcl: "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
                        set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/la]\n",
            right: RightKind::NonLeafNicCtrl,
            peer: PeerKind::DirectPool,
            has_reach_reject: true,
            has_pool_distance_swap: true,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: Some("pa0"),
        },
        // Bug 1 + Bug 2 #3: 3-obj unused aux + direct pool reach
        Case {
            tag: "3obj_unused_aux_direct_pool_reach",
            objectives: json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"]),
            extra_tcl: "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
                        set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/ra]\n",
            right: RightKind::UnusedAux,
            peer: PeerKind::DirectPool,
            has_reach_reject: true,
            has_pool_distance_swap: true,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: Some("pa0"),
        },
        // Bug 2 #4a: 1-obj [Rack] with RT_PHYSICAL_PORT pa1 direct face reach
        Case {
            tag: "1obj_rack_only_face_reach_with_pool",
            objectives: json!(["RT_PREFERRED_RACK_U"]),
            extra_tcl: "set_property RT_PHYSICAL_PORT pa1 [get_pins site/row/r0/sw_a/p_a]\n",
            right: RightKind::Leaf,
            peer: PeerKind::DirectPool,
            has_reach_reject: true,
            has_pool_distance_swap: false,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: Some("pa1"),
        },
        // Bug 2 #4b: 1-obj [Rack] with Fixed p_out direct face reach (no pools)
        Case {
            tag: "1obj_rack_only_face_reach_fixed",
            objectives: json!(["RT_PREFERRED_RACK_U"]),
            extra_tcl: "",
            right: RightKind::Leaf,
            peer: PeerKind::DirectPOut,
            has_reach_reject: true,
            has_pool_distance_swap: false,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: Some("p_out"),
        },
        // Bug 2 #5: 2-obj [Rack, Port] non-leaf direct pool reach
        Case {
            tag: "2obj_rack_port_non_leaf_direct_pool_reach",
            objectives: json!(["RT_PREFERRED_RACK_U", "RT_PREFERRED_PORT"]),
            extra_tcl: "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n",
            right: RightKind::NonLeafPkg,
            peer: PeerKind::DirectPool,
            has_reach_reject: true,
            has_pool_distance_swap: true,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: Some("pa0"),
        },
        // 4-obj + RT_REQUIRE_MODE + direct pool reach (Priority: port > mode > rack > route > reach)
        Case {
            tag: "4obj_require_mode_direct_pool_reach",
            objectives: json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_CABLE_STOCK",
                "RT_PREFERRED_ROUTE"
            ]),
            extra_tcl: "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
                        set_property RT_REQUIRE_MODE eth200 [get_nets site/ra]\n\
                        set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/row/r0/left_a/uplink]\n\
                        set_property RT_CONNECTOR_POSITION_MM {1100 2000 1000} [get_pins site/row/r0/sw_a/p_a_out]\n\
                        set_property RT_ROUTE_POLICY fixed [get_cells site/c_sa]\n\
                        set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/c_sa]\n\
                        set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/c_sa]\n\
                        set_property RT_ALLOWED_CABLE_STOCK {fx.cable_sa.v1 fx.cable_short.v1} [get_cells site/c_sa]\n\
                        set_property RT_PREFERRED_CABLE_STOCK {fx.cable_sa.v1 fx.cable_short.v1} [get_cells site/c_sa]\n",
            right: RightKind::NonLeafPkg,
            peer: PeerKind::DirectPool,
            has_reach_reject: true,
            has_pool_distance_swap: false,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: Some("pa1"),
        },
        // 5-obj + RT_REQUIRE_MODE + direct pool reach
        Case {
            tag: "5obj_require_mode_direct_pool_reach",
            objectives: json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_MODE",
                "RT_PREFERRED_CABLE_STOCK",
                "RT_PREFERRED_ROUTE"
            ]),
            extra_tcl: "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
                        set_property RT_PREFERRED_MODE {eth200 eth100} [get_nets site/la]\n\
                        set_property RT_REQUIRE_MODE eth200 [get_nets site/ra]\n\
                        set_property RT_ALLOWED_CABLE_STOCK {fx.cable_sa.v1 fx.cable_short.v1} [get_cells site/c_sa]\n\
                        set_property RT_PREFERRED_CABLE_STOCK {fx.cable_sa.v1 fx.cable_short.v1} [get_cells site/c_sa]\n\
                        set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/row/r0/left_a/uplink]\n\
                        set_property RT_CONNECTOR_POSITION_MM {1100 2000 1000} [get_pins site/row/r0/sw_a/p_a_out]\n\
                        set_property RT_ROUTE_POLICY fixed [get_cells site/c_sa]\n\
                        set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/c_sa]\n\
                        set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/c_sa]\n",
            right: RightKind::Leaf,
            peer: PeerKind::DirectPool,
            has_reach_reject: true,
            has_pool_distance_swap: false,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: Some("pa1"),
        },
        // 2-obj [Rack, Route] with unused port_geometry terminal (nic1)
        Case {
            tag: "2obj_rack_route_unused_port_geometry",
            objectives: json!(["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"]),
            extra_tcl: "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/row/r0/left_a/uplink]\n\
                        set_property RT_CONNECTOR_POSITION_MM {1100 2000 1000} [get_pins site/row/r0/sw_a/p_a]\n\
                        set_property RT_ROUTE_POLICY fixed [get_cells site/c_sa]\n\
                        set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/c_sa]\n\
                        set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/c_sa]\n",
            right: RightKind::UnusedAux,
            peer: PeerKind::ExactPOut,
            has_reach_reject: true,
            has_pool_distance_swap: false,
            face_tamper_port: Some("nic0"),
            peer_face_tamper_port: None,
        },
        // Unlocated peer in 1-obj / 3-obj: must match Flat (Ok, all feasible)
        Case {
            tag: "1obj_unlocated_peer_parity",
            objectives: json!(["RT_PREFERRED_RACK_U"]),
            extra_tcl: "",
            right: RightKind::Leaf,
            peer: PeerKind::UnlocatedNoFace,
            has_reach_reject: false,
            has_pool_distance_swap: false,
            face_tamper_port: None,
            peer_face_tamper_port: None,
        },
        Case {
            tag: "3obj_unlocated_peer_parity",
            objectives: json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"]),
            extra_tcl: "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
                        set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/ra]\n",
            right: RightKind::Leaf,
            peer: PeerKind::UnlocatedNoFace,
            has_reach_reject: false,
            has_pool_distance_swap: false,
            face_tamper_port: None,
            peer_face_tamper_port: None,
        },
    ];

    for case in cases {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();

        let (right_spec, right_body, right_ports, right_conn) = match case.right {
            RightKind::Leaf => (
                "fx.server.v1",
                String::new(),
                "inout wire uplink",
                ".uplink(ra)",
            ),
            RightKind::NonLeafPkg => (
                "fx.server.v1",
                "pkg cpu();".to_owned(),
                "inout wire uplink",
                ".uplink(ra)",
            ),
            RightKind::NonLeafNicCtrl => (
                "fx.server_nic.v1",
                "nic_ctrl nic(.p(uplink));".to_owned(),
                "inout wire uplink",
                ".uplink(ra)",
            ),
            RightKind::UnusedAux => (
                "fx.server_unused.v1",
                String::new(),
                "inout wire uplink, aux",
                ".uplink(ra), .aux()",
            ),
        };
        let sw_spec = if case.tag.starts_with("4obj_") || case.tag.starts_with("5obj_") {
            "fx.sw_faced_modes.v1"
        } else if case.tag == "2obj_rack_route_unused_port_geometry" {
            "fx.sw_fixed.v1"
        } else {
            match case.peer {
                PeerKind::UnlocatedNoFace => "fx.sw_no_face.v1",
                _ => "fx.sw_faced.v1",
            }
        };
        let (sa_port, ra_port, exact_tcl) = match case.peer {
            PeerKind::ExactPOut => (
                "sa",
                "sao",
                "set_property RT_CONNECTOR_POSITION_MM {1000 2010 1600} [get_pins site/row/r0/sw_a/p_a_out]\n",
            ),
            PeerKind::DirectPool => ("sao", "sa", ""),
            PeerKind::DirectPOut => ("sa", "sao", ""),
            PeerKind::UnlocatedNoFace => ("sao", "sa", ""),
        };
        let (c_sa_spec, c_ra_spec) =
            if case.tag.starts_with("4obj_") || case.tag.starts_with("5obj_") {
                ("fx.link.v1", "fx.cable_ra.v1")
            } else {
                ("fx.cable_sa.v1", "fx.cable_ra.v1")
            };

        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec = "fx.pkg.v1" *) module pkg; endmodule
(* blackbox, rt_spec = "fx.nic_ctrl.v1" *) module nic_ctrl(inout wire p); endmodule
(* rt_spec = "{right_spec}" *) module server({right_ports}); {right_body} endmodule
(* blackbox, rt_spec = "fx.server_no_face.v1" *) module server_no_face(inout wire uplink); endmodule
(* blackbox, rt_spec = "{sw_spec}" *) module sw(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "{c_sa_spec}" *) module cable_sa(inout wire a, b); endmodule
(* blackbox, rt_spec = "{c_ra_spec}" *) module cable_ra(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, ra, sa, sao);
  server_no_face left_a(.uplink(la));
  server right_a({right_conn});
  sw sw_a(.p_a(sa), .p_a_out(sao));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod(inout wire la, ra, sa, sao);
  rack_mod r0(.la(la), .ra(ra), .sa(sa), .sao(sao));
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire la, ra, sa, sao;
  row_mod row(.la(la), .ra(ra), .sa(sa), .sao(sao));
  cable_sa c_sa(.a(la), .b({sa_port}));
  cable_ra c_ra(.a({ra_port}), .b(ra));
endmodule
module design; site_mod site(); endmodule
"#
            ),
        )
        .unwrap();

        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ROW [get_cells site/row] [get_cells site/row/r0]\n\
                 set_property RT_POSITION_MM {{1000 2000 1000}} [get_cells site/row/r0]\n\
                 {exact_tcl}\
                 set_property RT_RACK_U 9 [get_cells site/row/r0/left_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/row/r0/sw_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3 6}} [get_cells site/row/r0/right_a]\n\
                 set_property RT_PREFERRED_RACK_U {{6 3 1}} [get_cells site/row/r0/right_a]\n\
                 {}",
                case.extra_tcl
            ),
        )
        .unwrap();

        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": case.objectives
            })
            .to_string(),
        )
        .unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap_or_else(|e| panic!("{}: physical build failed: {e:#}", case.tag));
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap_or_else(|e| {
            panic!(
                "{}: verify failed on valid unmodified build: {e:#}",
                case.tag
            );
        });
        let replay_dir = tempfile::tempdir().unwrap();
        assert_eq!(
            model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal,
            "{}: rebuild_matching seal mismatch",
            case.tag
        );
        assert_eq!(
            model_store::flat_expansions_on_this_thread(),
            before,
            "{}: unexpected flat expansion",
            case.tag
        );

        if case.has_reach_reject {
            let cands = stored.producer["resolution"]["candidates"]
                .as_array()
                .unwrap();
            assert!(
                cands.iter().any(|c| {
                    c["feasible"] == false
                        && c["rejection"]
                            .as_str()
                            .is_some_and(|r| r.starts_with("physical reach "))
                }),
                "{}: expected at least one reach rejection",
                case.tag
            );
        }
    }
}

#[test]
fn default_pool_transceivers_moving_reach_parity_and_tamper() {
    use fabric_engine::model_store;

    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({
        "id": "eth100", "generation": 1, "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}
    });
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[],
             "physical_context":{"facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]}}},
            {"id":"fx.row.v1","revision":"1","kind":"row","source":source,"modes":[],
             "rack_facing":"+z"},
            {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
             "rack_geometry":{"u_pitch_mm":"44.45","u_origin_mm":"0"},
             "facts":{
                 "rack_units":{"value":{"literal":10},"unit":"rack_units"},
                 "width":{"value":{"literal":600},"unit":"millimeters"},
                 "depth":{"value":{"literal":1000},"unit":"millimeters"},
                 "height":{"value":{"literal":600},"unit":"millimeters"}
             }},
            {"id":"fx.sw_pool1.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
             "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0"]}}},
             "terminals":[
                 {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}
             ],
             "port_capacity_partitions":[{
                 "id":"cage0","form_factor":"QSFP28","capacity_bps":100_000_000_000u64,
                 "slices":[{"terminal":"pa0","capacity_bps":100_000_000_000u64}],
                 "lane_mapping_unknown":"fixture"
             }],
             "transceivers":[{"id":"xcvr0","partition":"cage0","port_index":0,"catalog_ref":"fx-100g"}],
             "port_geometry":[{"face":"front","terminals":["pa0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.sw_pool2.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
             "interfaces":{
                 "p0":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pb0"]}},
                 "p1":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pb1"]}}
             },
             "terminals":[
                 {"id":"pb0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                 {"id":"pb1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
             ],
             "port_capacity_partitions":[{
                 "id":"cage0","form_factor":"QSFP28","capacity_bps":100_000_000_000u64,
                 "slices":[{"terminal":"pb0","capacity_bps":100_000_000_000u64}],
                 "lane_mapping_unknown":"fixture"
             }],
             "transceivers":[{"id":"xcvr0","partition":"cage0","port_index":0,"catalog_ref":"fx-100g"}],
             "port_geometry":[{"face":"front","terminals":["pb0","pb1"],"x_mm":"0","y_mm":"10","x_pitch_mm":"10"}],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.fixed.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
             "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.cable.v1","revision":"1","kind":"cable","source":source,"modes":[mode100],
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":200},"unit":"millimeters"}}}
        ]
    });

    for (tag, sw_spec, port_decl, conn, expected_term) in [
        (
            "width_1",
            "fx.sw_pool1.v1",
            "inout wire p",
            ".p(ra0)",
            "pa0",
        ),
        (
            "width_2",
            "fx.sw_pool2.v1",
            "inout wire p0, p1",
            ".p0(ra0), .p1(ra1)",
            "pb0",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        let extra_wire = if tag == "width_2" {
            "wire ra1, pa1; cable c_ra1(.a(ra1), .b(pa1));\n"
        } else {
            ""
        };
        let extra_peer = if tag == "width_2" {
            "peer_dev peer1(.p(pa1));\n"
        } else {
            ""
        };
        let extra_port = if tag == "width_2" {
            ", inout wire ra1"
        } else {
            ""
        };
        let extra_pass = if tag == "width_2" { ", .ra1(ra1)" } else { "" };
        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec = "{sw_spec}" *) module pool_sw({port_decl}); endmodule
(* blackbox, rt_spec = "fx.fixed.v1" *) module peer_dev(inout wire p); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire ra0, pa0{extra_port});
  pool_sw right_a({conn});
  peer_dev peer0(.p(pa0));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod(inout wire ra0, pa0{extra_port});
  rack_mod r0(.ra0(ra0), .pa0(pa0){extra_pass});
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire ra0, pa0;
  {extra_wire}{extra_peer}row_mod row(.ra0(ra0), .pa0(pa0){extra_pass});
  cable c_ra(.a(ra0), .b(pa0));
endmodule
module design; site_mod site(); endmodule
"#
            ),
        )
        .unwrap();
        let extra_peer_tcl = if tag == "width_2" {
            "set_property RT_CONNECTOR_POSITION_MM {1010 2054 1480} [get_pins site/peer1/p]\n"
        } else {
            ""
        };
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ROW [get_cells site/row] [get_cells site/row/r0]\n\
                 set_property RT_POSITION_MM {{1000 2000 1000}} [get_cells site/row/r0]\n\
                 set_property RT_RACK_U 1 [get_cells site/row/r0/peer0]\n\
                 set_property RT_ALLOWED_RACK_U {{2 8}} [get_cells site/row/r0/right_a]\n\
                 set_property RT_PREFERRED_RACK_U {{8 2}} [get_cells site/row/r0/right_a]\n\
                 {extra_peer_tcl}"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap_or_else(|e| panic!("{tag}: physical build failed: {e:#}"));
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let b_res = &stored.producer["resolution"];
        assert_eq!(b_res["selected_ports"][0]["terminal"], json!(expected_term));
        let b_cands = b_res["candidates"].as_array().unwrap();
        let rej_idx = b_cands.iter().position(|c| c["feasible"] == false).unwrap();
        assert!(b_cands[rej_idx]["rejection"]
            .as_str()
            .unwrap()
            .starts_with("physical reach "));
        assert!(b_cands.iter().any(|c| c["feasible"] == true));

        let replay_dir = tempfile::tempdir().unwrap();
        assert_eq!(
            model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal
        );
    }
}

#[test]
fn folded_intra_class_moving_reach_and_cross_class_refusal() {
    use fabric_engine::model_store;

    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({
        "id": "eth100", "generation": 1, "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}
    });
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[],
             "physical_context":{"facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]}}},
            {"id":"fx.row.v1","revision":"1","kind":"row","source":source,"modes":[],
             "rack_facing":"+z"},
            {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
             "rack_geometry":{"u_pitch_mm":"44.45","u_origin_mm":"0"},
             "facts":{
                 "rack_units":{"value":{"literal":10},"unit":"rack_units"},
                 "width":{"value":{"literal":600},"unit":"millimeters"},
                 "depth":{"value":{"literal":1000},"unit":"millimeters"},
                 "height":{"value":{"literal":600},"unit":"millimeters"}
             }},
            {"id":"fx.dev.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
             "interfaces":{
                 "p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}},
                 "aux":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic1"]}}
             },
             "terminals":[
                 {"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                 {"id":"nic1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
             ],
             "port_geometry":[
                 {"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"},
                 {"face":"front","terminals":["nic1"],"x_mm":"10","y_mm":"10","x_pitch_mm":"0"}
             ],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.cable.v1","revision":"1","kind":"cable","source":source,"modes":[mode100],
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":200},"unit":"millimeters"}}}
        ]
    });

    // Part A: Intra-class N=128 Folded moving reach succeeds with 0 flat expansions & verifies
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "fx.dev.v1" *) module dev(inout wire p, aux); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  wire wa, wb;
  dev right_a(.p(wa), .aux());
  dev sw_a(.p(wb), .aux());
  cab c_ra(.a(wa), .b(wb));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod;
  rack_mod rack();
endmodule
module row_cell;
  row_mod row();
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  genvar i;
  generate for (i = 0; i < 128; i = i + 1) begin : r
    row_cell cell_inst();
  end endgenerate
endmodule
module design; site_mod site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block row_cell {\n\
               set_property RT_ROW [get_cells row] [get_cells row/rack]\n\
               set_property RT_POSITION_MM {1000 2000 1000} [get_cells row/rack]\n\
             }\n\
             current_block rack_mod {\n\
               create_network_domain pod\n\
               set_property RT_REACHABILITY_TERMINALS [concat [get_pins right_a/p] [get_pins sw_a/p]] [get_domains pod]\n\
               set_property RT_RACK_U 1 [get_cells sw_a]\n\
               set_property RT_ALLOWED_RACK_U {2 8} [get_cells right_a]\n\
               set_property RT_PREFERRED_RACK_U {8 2} [get_cells right_a]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        let win_idx = cands.iter().position(|c| c["feasible"] == true).unwrap();
        let rej_idx = cands.iter().position(|c| c["feasible"] == false).unwrap();
        assert!(cands[rej_idx]["rejection"]
            .as_str()
            .unwrap()
            .starts_with("physical reach "));
        assert_eq!(
            cands[win_idx]["objective_ranks"][0],
            json!({"tile_runs": [{"ranks": [1], "count": "128"}]})
        );
        let replay_dir = tempfile::tempdir().unwrap();
        assert_eq!(
            model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal
        );
    }

    // Part B: Cross-class N=128 Folded moving reach refuses cleanly (LADDER_RACK_U)
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "fx.dev.v1" *) module dev(inout wire p, aux); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire a, b);
  dev right_a(.p(a), .aux());
  dev sw_a(.p(b), .aux());
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod(inout wire a, b);
  rack_mod rack(.a(a), .b(b));
endmodule
module row_cell(inout wire a, b);
  row_mod row(.a(a), .b(b));
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire [127:0] ra, sw;
  genvar i;
  generate for (i = 0; i < 128; i = i + 1) begin : r
    row_cell cell_inst(.a(ra[i]), .b(sw[i]));
  end endgenerate
  cab c_cross(.a(ra[0]), .b(sw[1]));
endmodule
module design; site_mod site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block row_cell {\n\
               set_property RT_ROW [get_cells row] [get_cells row/rack]\n\
               set_property RT_POSITION_MM {1000 2000 1000} [get_cells row/rack]\n\
             }\n\
             current_block rack_mod {\n\
               set_property RT_RACK_U 1 [get_cells sw_a]\n\
               set_property RT_ALLOWED_RACK_U {2 8} [get_cells right_a]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let fail_out = tempfile::tempdir().unwrap();
        let err = model_store::physical::build_archive(
            &entry,
            fail_out.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("cross-class folded moving reach must refuse cleanly");
        assert!(
            format!("{err:#}").contains("rack-unit") || format!("{err:#}").contains("flat"),
            "unexpected refusal: {err:#}"
        );
    }

    // Part C: r[0] exported pin unconnected at site_mod while non-representative r[1] attaches
    // 100mm cable c_cross -> MUST refuse via LADDER_RACK_U, never silently drop Step::RackReach
    // and mark start_u = 8 feasible: true!
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "fx.dev.v1" *) module dev(inout wire p, aux); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire a, b);
  dev right_a(.p(a), .aux());
  dev sw_a(.p(b), .aux());
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod(inout wire a, b);
  rack_mod rack(.a(a), .b(b));
endmodule
module row_cell(inout wire a, b);
  row_mod row(.a(a), .b(b));
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire [127:0] ra, sw;
  genvar i;
  generate for (i = 0; i < 128; i = i + 1) begin : r
    row_cell cell_inst(.a(ra[i]), .b(sw[i]));
  end endgenerate
  cab c_cross(.a(ra[1]), .b(sw[1]));
endmodule
module design; site_mod site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block row_cell {\n\
               set_property RT_ROW [get_cells row] [get_cells row/rack]\n\
               set_property RT_POSITION_MM {1000 2000 1000} [get_cells row/rack]\n\
             }\n\
             current_block rack_mod {\n\
               set_property RT_RACK_U 1 [get_cells sw_a]\n\
               set_property RT_ALLOWED_RACK_U {2 8} [get_cells right_a]\n\
               set_property RT_PREFERRED_RACK_U {8 2} [get_cells right_a]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();
        let fail_out = tempfile::tempdir().unwrap();
        let err = model_store::physical::build_archive(
            &entry,
            fail_out.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("r[0]-unconnected / r[1]-cabled exported moving pin must refuse cleanly");
        assert!(
            fabric_engine::build::uncomposed::is_uncomposed(&err)
                && format!("{err:#}").contains(fabric_engine::build::model_checks::LADDER_RACK_U),
            "expected LADDER_RACK_U refusal, got: {err:#}"
        );
    }
}

#[test]
fn split_repeated_rack_override_origin_parity_and_folded_verify() {
    use fabric_engine::model_store;

    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({
        "id": "eth100", "generation": 1, "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}
    });
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],"facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}},
            {"id":"fx.eq.v1","revision":"1","kind":"rack_equipment","rack_equipment":{"role":"cooling"},"source":source,"modes":[],"facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.srv.v1","revision":"1","kind":"computer","source":source,"modes":[mode100.clone()],
             "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}]},
            {"id":"fx.cab.v1","revision":"1","kind":"cable","source":source,"modes":[mode100],
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}}
        ]
    });
    let make_project = |n: usize| {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec = "fx.eq.v1" *) module eq; endmodule
(* blackbox, rt_spec = "fx.srv.v1" *) module srv(inout wire p); endmodule
(* blackbox, rt_spec = "fx.cab.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  eq right_a();
  eq right_b();
endmodule
module design;
  genvar i;
  generate for (i = 0; i < {n}; i = i + 1) begin : r
    rack_mod rack();
  end endgenerate
  wire wa, wb;
  srv srv_a(.p(wa));
  srv srv_b(.p(wb));
  cab link(.a(wa), .b(wb));
endmodule
"#
            ),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block rack_mod {\n\
               set_property RT_ALLOWED_RACK_U {2 4} [get_cells right_a]\n\
               set_property RT_PREFERRED_RACK_U {2 4} [get_cells right_a]\n\
               set_property RT_ALLOWED_RACK_U {2 4} [get_cells right_b]\n\
               set_property RT_PREFERRED_RACK_U {4 2} [get_cells right_b]\n\
             }\n\
             set_property RT_RACK_U 4 [get_cells {r[3]/rack/right_a}]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();
        (dir, entry)
    };

    // N = 5 Flat mode: exact Terms == Flat parity across all 512 candidates, including candidate 171
    // citing (persisted placement) for r[4]/rack/right_a (not r[3]'s constraints.tcl:7).
    {
        let (_dir, entry) = make_project(5);
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let b_res = &stored.producer["resolution"];
        assert_eq!(b_res["candidates"].as_array().unwrap().len(), 512);
        let cand_171_rej = b_res["candidates"][171]["rejection"].as_str().unwrap();
        assert!(
            cand_171_rej.contains("r[4]/rack/right_a at U4..U4 (persisted placement)"),
            "expected persisted placement origin on r[4], got: {cand_171_rej}"
        );

        let replay_dir = tempfile::tempdir().unwrap();
        assert_eq!(
            model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal
        );
    }

    // N = 5000 Folded mode: 0 flat expansions and physical snapshot load_primary succeeds cleanly.
    {
        let (_dir, entry) = make_project(5000);
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        let win = cands.iter().find(|c| c["feasible"] == true).unwrap();
        assert!(
            win["objective_ranks"][0]["tile_runs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|run| run["count"] == "9992"),
            "expected folded rack weight 9992 (4996 racks x 2 devices) in tile_runs: {}",
            win["objective_ranks"][0]
        );
        assert!(
            cands.iter().any(|c| {
                c["rejection"].as_str().is_some_and(|r| {
                    r.contains("r[4]/rack/right_a at U4..U4 (persisted placement)")
                })
            }),
            "expected r[4] persisted placement overlap rejection in Folded candidates"
        );
    }
}

#[test]
fn transceiver_unpinned_multi_choice_pool_moving_reach_parity_and_tamper() {
    use fabric_engine::model_store;

    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({
        "id": "eth100", "generation": 1, "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}
    });
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[],
             "physical_context":{"facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]}}},
            {"id":"fx.row.v1","revision":"1","kind":"row","source":source,"modes":[],
             "rack_facing":"+z"},
            {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
             "rack_geometry":{"u_pitch_mm":"44.45","u_origin_mm":"0"},
             "facts":{
                 "rack_units":{"value":{"literal":10},"unit":"rack_units"},
                 "width":{"value":{"literal":600},"unit":"millimeters"},
                 "depth":{"value":{"literal":1000},"unit":"millimeters"},
                 "height":{"value":{"literal":600},"unit":"millimeters"}
             }},
            {"id":"fx.sw_xcvr.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
             "interfaces":{"p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}}},
             "terminals":[
                 {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                 {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
             ],
             "port_geometry":[
                 {"face":"front","terminals":["pa0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"},
                 {"face":"front","terminals":["pa1"],"x_mm":"20","y_mm":"10","x_pitch_mm":"0"}
             ],
             "port_capacity_partitions":[{
                 "id":"cage0","form_factor":"QSFP28","capacity_bps":100_000_000_000u64,
                 "slices":[{"terminal":"pa0","capacity_bps":100_000_000_000u64}],
                 "lane_mapping_unknown":"fixture"
             }],
             "transceivers":[{"id":"xcvr0","partition":"cage0","port_index":0,"catalog_ref":"fx-100g"}],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.fixed.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
             "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.cable.v1","revision":"1","kind":"cable","source":source,"modes":[mode100],
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":120},"unit":"millimeters"}}}
        ]
    });

    // Part A: Single-placed transceivers + allowed: ["pa0", "pa1"] + no pin clauses + moving reach:
    // full Terms == Flat parity across all 4 candidates, 0 flat expansions, verify Ok, tampers rejected.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "fx.sw_xcvr.v1" *) module pool_sw(inout wire p_a); endmodule
(* blackbox, rt_spec = "fx.fixed.v1" *) module peer_dev(inout wire p); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire ra0, pa0);
  pool_sw right_a(.p_a(ra0));
  peer_dev peer0(.p(pa0));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod(inout wire ra0, pa0);
  rack_mod r0(.ra0(ra0), .pa0(pa0));
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire ra0, pa0;
  row_mod row(.ra0(ra0), .pa0(pa0));
  cable c_ra(.a(ra0), .b(pa0));
endmodule
module design; site_mod site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ROW [get_cells site/row] [get_cells site/row/r0]\n\
             set_property RT_POSITION_MM {1000 2000 1000} [get_cells site/row/r0]\n\
             set_property RT_RACK_U 1 [get_cells site/row/r0/peer0]\n\
             set_property RT_ALLOWED_RACK_U {2 8} [get_cells site/row/r0/right_a]\n\
             set_property RT_PREFERRED_RACK_U {8 2} [get_cells site/row/r0/right_a]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let b_res = &stored.producer["resolution"];
        assert_eq!(b_res["candidates"].as_array().unwrap().len(), 4);
        assert_eq!(b_res["selected_placements"][0]["start_u"], json!(2));
        let rej_idx = b_res["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .position(|c| c["feasible"] == false)
            .unwrap();
        assert!(b_res["candidates"][rej_idx]["rejection"]
            .as_str()
            .unwrap()
            .starts_with("physical reach "));
        assert!(b_res["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["feasible"] == true));

        let replay_dir = tempfile::tempdir().unwrap();
        assert_eq!(
            model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal
        );
    }

    // Part B: Repeated N=128 Folded transceivers + differing x_mm (pa0=0, pa1=20) + no pin clauses +
    // RT_ALLOWED_RACK_U {2 8}: must NOT silently drop pa1; matches Flat's ResourceLimit in <5s with 0 flat expansions.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "fx.sw_xcvr.v1" *) module pool_sw(inout wire p_a); endmodule
(* blackbox, rt_spec = "fx.fixed.v1" *) module peer_dev(inout wire p); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  wire wa, wb;
  pool_sw right_a(.p_a(wa));
  peer_dev peer0(.p(wb));
  cable c_ra(.a(wa), .b(wb));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod;
  rack_mod rack();
endmodule
module row_cell;
  row_mod row();
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  genvar i;
  generate for (i = 0; i < 128; i = i + 1) begin : r
    row_cell cell_inst();
  end endgenerate
endmodule
module design; site_mod site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block row_cell {\n\
               set_property RT_ROW [get_cells row] [get_cells row/rack]\n\
               set_property RT_POSITION_MM {1000 2000 1000} [get_cells row/rack]\n\
             }\n\
             current_block rack_mod {\n\
               set_property RT_RACK_U 1 [get_cells peer0]\n\
               set_property RT_ALLOWED_RACK_U {2 8} [get_cells right_a]\n\
               set_property RT_PREFERRED_RACK_U {8 2} [get_cells right_a]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();
        let started = std::time::Instant::now();
        let before = model_store::flat_expansions_on_this_thread();
        let fail_out = tempfile::tempdir().unwrap();
        let err = model_store::physical::build_archive(
            &entry,
            fail_out.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("N=128 asymmetric pool must hit ResourceLimit");
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "N=128 asymmetric pool took too long: {:?}",
            started.elapsed()
        );
        assert!(
            err.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
                .is_some_and(|f| matches!(
                    f,
                    fabric_engine::verilog_resolution::ResolutionFailure::ResourceLimit(_)
                )),
            "expected ResourceLimit, got: {err:#}"
        );
    }
}

#[test]
fn repeated_unpinned_multi_choice_pool_parity_and_scale_guards() {
    use fabric_engine::model_store;

    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({
        "id": "eth100", "generation": 1, "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}
    });
    let make_specs = |cab_len: u64, sym_faces: bool| {
        let pa0_x = if sym_faces { "0" } else { "250" };
        json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[],
                 "physical_context":{"facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]}}},
                {"id":"fx.row.v1","revision":"1","kind":"row","source":source,"modes":[],
                 "rack_facing":"+z"},
                {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
                 "rack_geometry":{"u_pitch_mm":"44.45","u_origin_mm":"0"},
                 "facts":{
                     "rack_units":{"value":{"literal":10},"unit":"rack_units"},
                     "width":{"value":{"literal":600},"unit":"millimeters"},
                     "depth":{"value":{"literal":1000},"unit":"millimeters"},
                     "height":{"value":{"literal":600},"unit":"millimeters"}
                 }},
                {"id":"fx.sw_xcvr.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
                 "interfaces":{"p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}}},
                 "terminals":[
                     {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                 ],
                 "port_geometry":[
                     {"face":"front","terminals":["pa0"],"x_mm":pa0_x,"y_mm":"10","x_pitch_mm":"0"},
                     {"face":"front","terminals":["pa1"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}
                 ],
                 "port_capacity_partitions":[{
                     "id":"cage0","form_factor":"QSFP28","capacity_bps":100_000_000_000u64,
                     "slices":[{"terminal":"pa0","capacity_bps":100_000_000_000u64}],
                     "lane_mapping_unknown":"fixture"
                 }],
                 "transceivers":[{"id":"xcvr0","partition":"cage0","port_index":0,"catalog_ref":"fx-100g"}],
                 "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
                {"id":"fx.fixed.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
                 "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pb0"]}}},
                 "terminals":[{"id":"pb0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}],
                 "port_geometry":[{"face":"front","terminals":["pb0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
                 "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
                {"id":"fx.pin_pool.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
                 "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["p0","p1"]}}},
                 "terminals":[
                     {"id":"p0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"p1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                 ],
                 "port_geometry":[
                     {"face":"front","terminals":["p0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"},
                     {"face":"front","terminals":["p1"],"x_mm":"10","y_mm":"10","x_pitch_mm":"0"}
                 ],
                 "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
                {"id":"fx.fixed2.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
                 "interfaces":{
                     "p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pb0"]}},
                     "aux":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pb1"]}}
                 },
                 "terminals":[
                     {"id":"pb0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"pb1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                 ],
                 "port_geometry":[
                     {"face":"front","terminals":["pb0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"},
                     {"face":"front","terminals":["pb1"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}
                 ],
                 "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
                {"id":"fx.uplink.v1","revision":"1","kind":"cable","source":source,"modes":[mode100.clone()],
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                              {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":100_000},"unit":"millimeters"}}},
                {"id":"fx.cable.v1","revision":"1","kind":"cable","source":source,"modes":[mode100.clone()],
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                              {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":cab_len},"unit":"millimeters"}}}
            ]
        })
    };

    // 1 & 2. n2_pa0_200 (120mm -> [2, 2] via pa1) and n2_connected (320mm -> [8, 8] via pa1):
    // full Terms == Flat parity, 0 flat expansions, physical snapshot load_primary Ok.
    for (tag, cab_len, expected_u) in [("n2_pa0_200", 120u64, 2u64), ("n2_connected", 320u64, 8u64)]
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(cab_len, false).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "fx.sw_xcvr.v1" *) module pool_sw(inout wire p_a); endmodule
(* blackbox, rt_spec = "fx.fixed2.v1" *) module peer_dev(inout wire p, aux); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.uplink.v1" *) module up_cable(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire up);
  wire wa, wb;
  pool_sw right_a(.p_a(wa));
  peer_dev sw_a(.p(wb), .aux(up));
  cable c_ra(.a(wa), .b(wb));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod(inout wire up);
  rack_mod r0(.up(up));
endmodule
module row_cell(inout wire up);
  row_mod row(.up(up));
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire [1:0] up;
  genvar i;
  generate for (i = 0; i < 2; i = i + 1) begin : r
    row_cell c(.up(up[i]));
  end endgenerate
  up_cable inter(.a(up[0]), .b(up[1]));
endmodule
module design; site_mod site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block row_cell {\n\
               set_property RT_ROW [get_cells row] [get_cells row/r0]\n\
               set_property RT_POSITION_MM {1000 2000 1000} [get_cells row/r0]\n\
             }\n\
             current_block rack_mod {\n\
               set_property RT_RACK_U 1 [get_cells sw_a]\n\
               set_property RT_ALLOWED_RACK_U {2 8} [get_cells right_a]\n\
               set_property RT_PREFERRED_RACK_U {8 2} [get_cells right_a]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap_or_else(|e| panic!("{tag}: physical build failed: {e:#}"));
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let b_res = &stored.producer["resolution"];
        assert_eq!(
            b_res["selected_placements"][0]["start_u"],
            json!(expected_u)
        );
        assert_eq!(
            b_res["selected_placements"][1]["start_u"],
            json!(expected_u)
        );
        assert_eq!(b_res["selected_ports"][0]["terminal"], json!("pa1"));
        assert_eq!(b_res["selected_ports"][1]["terminal"], json!("pa1"));

        let replay_dir = tempfile::tempdir().unwrap();
        assert_eq!(
            model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap(),
            sealed.seal
        );
    }

    // 3. n128_pa0_200: 0 flat expansions, exact ResourceLimit / Flat parity in <5s.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(120, false).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "fx.sw_xcvr.v1" *) module pool_sw(inout wire p_a); endmodule
(* blackbox, rt_spec = "fx.fixed.v1" *) module peer_dev(inout wire p); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  wire wa, wb;
  pool_sw right_a(.p_a(wa));
  peer_dev sw_a(.p(wb));
  cable c_ra(.a(wa), .b(wb));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod;
  rack_mod r0();
endmodule
module row_cell;
  row_mod row();
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  genvar i;
  generate for (i = 0; i < 128; i = i + 1) begin : r
    row_cell c();
  end endgenerate
endmodule
module design; site_mod site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block row_cell {\n\
               set_property RT_ROW [get_cells row] [get_cells row/r0]\n\
               set_property RT_POSITION_MM {1000 2000 1000} [get_cells row/r0]\n\
             }\n\
             current_block rack_mod {\n\
               set_property RT_RACK_U 1 [get_cells sw_a]\n\
               set_property RT_ALLOWED_RACK_U {2 8} [get_cells right_a]\n\
               set_property RT_PREFERRED_RACK_U {8 2} [get_cells right_a]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();
        let started = std::time::Instant::now();
        let before = model_store::flat_expansions_on_this_thread();
        let fail_out = tempfile::tempdir().unwrap();
        let err = model_store::physical::build_archive(
            &entry,
            fail_out.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert!(
            matches!(
                err.downcast_ref::<ResolutionFailure>(),
                Some(ResolutionFailure::ResourceLimit(_))
            ),
            "expected ResourceLimit on n128_pa0_200, got: {err:#}"
        );
    }

    // 4. Mixed RT_PHYSICAL_PORT on s_pin (Fixed and Pool) + N=8 and N=128 repeated unpinned fx.sw_xcvr.v1:
    // <5s, zero watchdog hang, 0 flat expansions.
    for (s_mod, s_spec, pin_val) in [
        ("fx.fixed.v1", "fixed", "pb0"),
        ("fx.pin_pool.v1", "pool", "p0"),
    ] {
        for n in [8usize, 128usize] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(
                dir.path().join("devices.json"),
                make_specs(320, false).to_string(),
            )
            .unwrap();
            fs::write(
                dir.path().join("design.v"),
                format!(
                    r#"(* blackbox, rt_spec = "fx.sw_xcvr.v1" *) module pool_sw(inout wire p_a); endmodule
(* blackbox, rt_spec = "fx.fixed.v1" *) module peer_dev(inout wire p); endmodule
(* blackbox, rt_spec = "{s_mod}" *) module s_pin_dev(inout wire p); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  wire wa, wb;
  pool_sw right_a(.p_a(wa));
  peer_dev sw_a(.p(wb));
  cable c_ra(.a(wa), .b(wb));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod;
  rack_mod r0();
endmodule
module row_cell;
  row_mod row();
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire sp0, sp1;
  s_pin_dev s_pin(.p(sp0));
  peer_dev s_peer(.p(sp1));
  cable c_pin(.a(sp0), .b(sp1));
  genvar i;
  generate for (i = 0; i < {n}; i = i + 1) begin : r
    row_cell c();
  end endgenerate
endmodule
module design; site_mod site(); endmodule
"#
                ),
            )
            .unwrap();
            fs::write(
                dir.path().join("constraints.tcl"),
                format!(
                    "set_property RT_PHYSICAL_PORT {pin_val} [get_pins site/s_pin/p]\n\
                     current_block row_cell {{\n\
                       set_property RT_ROW [get_cells row] [get_cells row/r0]\n\
                       set_property RT_POSITION_MM {{1000 2000 1000}} [get_cells row/r0]\n\
                     }}\n\
                     current_block rack_mod {{\n\
                       set_property RT_RACK_U 1 [get_cells sw_a]\n\
                       set_property RT_ALLOWED_RACK_U {{2 8}} [get_cells right_a]\n\
                       set_property RT_PREFERRED_RACK_U {{8 2}} [get_cells right_a]\n\
                     }}\n"
                ),
            )
            .unwrap();
            let entry = dir.path().join("design.json");
            fs::write(
                &entry,
                json!({
                    "format":"computwin.design.v1","top":"design","sources":["design.v"],
                    "specifications":["devices.json"],"constraints":["constraints.tcl"],
                    "objectives":["RT_PREFERRED_RACK_U"]
                })
                .to_string(),
            )
            .unwrap();
            let started = std::time::Instant::now();
            let before = model_store::flat_expansions_on_this_thread();
            let fail_out = tempfile::tempdir().unwrap();
            let err = model_store::physical::build_archive(
                &entry,
                fail_out.path(),
                ConstraintMode::Strict,
                false,
            )
            .err()
            .unwrap();
            assert_eq!(model_store::flat_expansions_on_this_thread(), before);
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "mixed {s_spec} N={n} took too long: {:?}",
                started.elapsed()
            );
            let is_clean_stop = matches!(
                err.downcast_ref::<ResolutionFailure>(),
                Some(ResolutionFailure::ResourceLimit(_))
            ) || (fabric_engine::build::uncomposed::is_uncomposed(&err)
                && format!("{err:#}").contains(fabric_engine::build::model_checks::LADDER_PORTS));
            assert!(
                is_clean_stop,
                "mixed {s_spec} N={n} unexpected error: {err:#}"
            );
        }
    }

    // 5. Symmetric unpinned multi-choice transceiver pool failing "physical reach ..." when
    // objectives.is_empty(): must emit ConstraintRejection ("physical reach ..."), NOT LADDER_PORTS.
    for n in [1usize, 128usize] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(120, true).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec = "fx.sw_xcvr.v1" *) module pool_sw(inout wire p_a); endmodule
(* blackbox, rt_spec = "fx.fixed.v1" *) module peer_dev(inout wire p); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_pool_mod(inout wire wa);
  pool_sw right_a(.p_a(wa));
endmodule
(* rt_spec = "fx.rack.v1" *) module rack_peer_mod(inout wire wb);
  peer_dev sw_a(.p(wb));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod;
  wire wa, wb;
  rack_pool_mod r0(.wa(wa));
  rack_peer_mod r1(.wb(wb));
  cable c_ra(.a(wa), .b(wb));
endmodule
module row_cell;
  row_mod row();
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  genvar i;
  generate for (i = 0; i < {n}; i = i + 1) begin : r
    row_cell c();
  end endgenerate
endmodule
module design; site_mod site(); endmodule
"#
            ),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block row_cell {\n\
               set_property RT_ROW [get_cells row] [get_cells row/r0]\n\
               set_property RT_POSITION_MM {1000 2000 1000} [get_cells row/r0]\n\
               set_property RT_ROW [get_cells row] [get_cells row/r1]\n\
               set_property RT_POSITION_MM {4000 2000 1000} [get_cells row/r1]\n\
             }\n\
             current_block rack_pool_mod {\n\
               set_property RT_RACK_U 1 [get_cells right_a]\n\
             }\n\
             current_block rack_peer_mod {\n\
               set_property RT_RACK_U 1 [get_cells sw_a]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":[]
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let fail_out = tempfile::tempdir().unwrap();
        let err = model_store::physical::build_archive(
            &entry,
            fail_out.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        let msg = format!("{err:#}");
        assert!(
            !fabric_engine::build::uncomposed::is_uncomposed(&err)
                && msg.contains("physical reach "),
            "N={n} symmetric reach must fail with ConstraintRejection (not LADDER_PORTS), got: {msg}"
        );
    }
}
