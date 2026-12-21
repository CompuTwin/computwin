#![cfg(feature = "verilog")]
//! RT-ARCH-124: explicitly permitted physical cable routes are a resolved choice.
//!
//! `RT_REQUIRED_ROUTE` names the hard set of permitted ordered pathway-segment
//! routes for one exact specified Cable cell; `RT_ROUTE_SEGMENTS` pins one;
//! `RT_PREFERRED_ROUTE` only ranks permitted routes. Each case is compared with
//! an independent exhaustive oracle written here. It enumerates every complete
//! route assignment (a pin fixes its cable), applies the authored blocked flags
//! and exact integer route length against integer cable stock, and ranks
//! feasible assignments by ordered objectives and the canonical (cable,
//! lexicographic segment list) order. It does not call engine code.
use fabric_engine::verilog_resolution::{ResolutionEvidence, ResolutionFailure};
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};
use std::{fs, path::Path};

/// Canonical cable order.
const CABLES: [&str; 2] = ["site/cable0", "site/cable1"];
/// Exact route lengths in meters of menu routes A, B and C (all axis-aligned).
const LENGTH_M: [u64; 3] = [4, 8, 6];
/// Fixed stock of cable1 in millimeters.
const STOCK1_MM: u64 = 6000;

/// Menu route `route` (0=A, 1=B, 2=C) of cable `cable`. Segment names are chosen
/// so that canonical lexicographic order equals A < B < C.
fn route(cable: usize, route: usize) -> Vec<String> {
    let names: &[&str] = match route {
        0 => &["x", "y"],
        _ => &["x", "y", "z"],
    };
    let letter = ["a", "b", "c"][route];
    names
        .iter()
        .map(|n| format!("{letter}{cable}{n}"))
        .collect()
}

fn segment(id: String, from: String, to: String, points: [[u64; 3]; 2]) -> Value {
    json!({"id": id, "from": from, "to": to, "polyline": points})
}

fn pathway_segments(blocked: Option<&str>) -> Vec<Value> {
    let mut result = Vec::new();
    for cable in 0..2u64 {
        let z = 1 + 4 * cable;
        let d = z + 2;
        let (l, r) = (format!("l{cable}"), format!("r{cable}"));
        let n = |s: &str| format!("{s}{cable}");
        result.extend([
            segment(n("a") + "x", l.clone(), n("ma"), [[1, 2, z], [3, 2, z]]),
            segment(n("a") + "y", n("ma"), r.clone(), [[3, 2, z], [5, 2, z]]),
            segment(n("b") + "x", l.clone(), n("mb"), [[1, 2, z], [1, 2, d]]),
            segment(n("b") + "y", n("mb"), n("nb"), [[1, 2, d], [5, 2, d]]),
            segment(n("b") + "z", n("nb"), r.clone(), [[5, 2, d], [5, 2, z]]),
            segment(n("c") + "x", l, n("mc"), [[1, 2, z], [1, 3, z]]),
            segment(n("c") + "y", n("mc"), n("nc"), [[1, 3, z], [5, 3, z]]),
            segment(n("c") + "z", n("nc"), r, [[5, 3, z], [5, 2, z]]),
        ]);
    }
    for value in &mut result {
        if Some(value["id"].as_str().unwrap()) == blocked {
            value["blocked"] = json!(true);
        }
    }
    result
}

fn specifications(stock0_mm: u64, blocked: Option<&str>) -> Value {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct/devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(source).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let fiber = components.pop().unwrap();
    assert_eq!(fiber["id"], "example.fiber.v1");
    for (index, length) in [stock0_mm, STOCK1_MM].into_iter().enumerate() {
        let mut cable = fiber.clone();
        cable["id"] = json!(format!("example.fiber{index}.v1"));
        cable["facts"]["length"]["value"]["literal"] = json!(length);
        components.push(cable);
    }
    components.push(json!({
        "id":"example.site.v1","revision":"1","kind":"datacenter",
        "source":{"title":"Explicit configured geometry","reference":"fixture","revision":"1"},
        "physical_context":{
            "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},
            "pathways":[{"id":"tray","name":"Tray","room":"room","segments":pathway_segments(blocked)}],
            "route_policies":[{"id":"fixed","objective":"manual"}]
        }
    }));
    specs
}

const HDL: &str = r#"
(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber0.v1" *)
module fiber0(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.fiber1.v1" *)
module fiber1(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
    wire l0, r0, l1, r1;
    server left0(.uplink(l0)); server right0(.uplink(r0));
    server left1(.uplink(l1)); server right1(.uplink(r1));
    fiber0 cable0(.a(l0), .b(r0));
    fiber1 cable1(.a(l1), .b(r1));
endmodule
module design; site site(); endmodule
"#;

const POSITIONS: &str = "\
set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/left0/uplink]
set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/right0/uplink]
set_property RT_CONNECTOR_POSITION_MM {1000 2000 5000} [get_pins site/left1/uplink]
set_property RT_CONNECTOR_POSITION_MM {5000 2000 5000} [get_pins site/right1/uplink]
set_property RT_ROUTE_POLICY fixed [get_cells site/cable0]
set_property RT_ROUTE_POLICY fixed [get_cells site/cable1]
";

fn project(script: &str, objectives: &[&str], specs: &Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"), HDL).unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
               "specifications":["devices.json"],"constraints":["constraints.tcl"],
               "parameters":{},"parameter_domains":{},"objectives":objectives})
        .to_string(),
    )
    .unwrap();
    dir
}

#[derive(Debug)]
struct RouteModel {
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    stored: fabric_engine::model_store::StoredModel,
    resolution: ResolutionEvidence,
    preference_assessments: Vec<fabric_engine::verilog_constraints::PreferenceAssessment>,
}

impl RouteModel {
    fn fabric(&self) -> fabric_model::FabricDef {
        self.stored.fabric().unwrap()
    }
}

fn reachability_witness_tcl(hdl: &str) -> String {
    if hdl.contains("module bay;") {
        "current_block bay {\n  create_network_domain _w0\n  set_property RT_REACHABILITY_TERMINALS [concat [get_pins left0/uplink] [get_pins right0/uplink]] [get_domains _w0]\n}\n".into()
    } else if hdl.contains("module lane;") {
        "current_block lane {\n  create_network_domain _w0\n  set_property RT_REACHABILITY_TERMINALS [concat [get_pins left0/uplink] [get_pins right0/uplink]] [get_domains _w0]\n}\n".into()
    } else if hdl.contains("module pair;") {
        "current_block pair {\n  create_network_domain _w0\n  set_property RT_REACHABILITY_TERMINALS [concat [get_pins left0/uplink] [get_pins right0/uplink]] [get_domains _w0]\n}\n".into()
    } else if hdl.contains("module left_path;") {
        "current_block left_path {\n  create_network_domain _w0\n  set_property RT_REACHABILITY_TERMINALS [concat [get_pins left0/uplink] [get_pins right0/uplink]] [get_domains _w0]\n}\n\
         current_block right_path {\n  create_network_domain _w1\n  set_property RT_REACHABILITY_TERMINALS [concat [get_pins left1/uplink] [get_pins right1/uplink]] [get_domains _w1]\n}\n".into()
    } else {
        let left0 = if hdl.contains("begin : sw") {
            "site/sw/left0/uplink"
        } else if hdl.contains("row_type") && hdl.contains("server left0(.uplink(external_l0))") {
            "site/row/rack/left0/uplink"
        } else if hdl.contains("module rack_type(inout wire external_l0); server left0") {
            "site/rack/left0/uplink"
        } else {
            "site/left0/uplink"
        };
        let mut tcl = format!(
            "create_network_domain _w0\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins {left0}] [get_pins site/right0/uplink]] [get_domains _w0]\n\
             create_network_domain _w1\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left1/uplink] [get_pins site/right1/uplink]] [get_domains _w1]\n"
        );
        if hdl.contains("left2") {
            let right2 = if hdl.contains("external_r2") {
                "site/row/other/left2/uplink"
            } else {
                "site/right2/uplink"
            };
            tcl.push_str(&format!(
                "create_network_domain _w2\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/row/rack/left2/uplink] [get_pins {right2}]] [get_domains _w2]\n"
            ));
        }
        tcl
    }
}

fn is_only_missing_reachability_domain(err: &anyhow::Error) -> bool {
    let Some(failed) = err.downcast_ref::<fabric_engine::model_store::physical::FailedChecks>()
    else {
        return false;
    };
    if !failed.violations.is_empty() {
        return false;
    }
    let mut saw_error = false;
    for row in failed.checks.report.checks() {
        if !row.passed && row.severity == fabric_validate::CheckSeverity::Error {
            saw_error = true;
            if !matches!(
                row.check_name(),
                "graph.full_mesh_reachability"
                    | "graph.fabric_only_reachability"
                    | "graph.no_partitions"
            ) {
                return false;
            }
        }
    }
    saw_error
}

fn unpack_resolution_value(mut val: Value) -> Value {
    if let Some(cands) = val.get_mut("candidates").and_then(Value::as_array_mut) {
        for cand in cands {
            if let Some(axes) = cand
                .get_mut("objective_ranks")
                .and_then(Value::as_array_mut)
            {
                for axis in axes {
                    if let Some(runs) = axis.get("tile_runs").and_then(Value::as_array).cloned() {
                        let mut expanded = Vec::new();
                        for run in runs {
                            let count: usize = run["count"]
                                .as_str()
                                .and_then(|s| s.parse().ok())
                                .unwrap_or(1)
                                .min(4096);
                            if let Some(ranks) = run["ranks"].as_array() {
                                for _ in 0..count {
                                    expanded.extend(ranks.iter().cloned());
                                }
                            }
                        }
                        *axis = Value::Array(expanded);
                    }
                }
            }
        }
    }
    val
}

fn load_route_model(
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
) -> anyhow::Result<RouteModel> {
    use fabric_engine::{model_store::physical, term_graph::producer_fact};
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let resolution = producer_fact(&stored, "resolution")?
        .or_else(|| stored.producer.get("resolution").cloned())
        .map(|v| serde_json::from_value(unpack_resolution_value(v)))
        .transpose()?
        .unwrap_or_default();
    let preference_assessments = producer_fact(&stored, "preference_assessments")?
        .or_else(|| stored.producer.get("preference_assessments").cloned())
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    Ok(RouteModel {
        archive,
        seal,
        stored,
        resolution,
        preference_assessments,
    })
}

fn resolve_dir(dir: &Path, mode: ConstraintMode) -> anyhow::Result<RouteModel> {
    use fabric_engine::model_store::physical;
    let entry = if dir.join("design.json").exists() {
        dir.join("design.json")
    } else {
        dir.join("design.v")
    };
    let archive = tempfile::tempdir()?;
    match physical::build_archive(&entry, archive.path(), mode, false) {
        Ok(built) => load_route_model(archive, built.seal),
        Err(err) if is_only_missing_reachability_domain(&err) => {
            let staged = tempfile::tempdir()?;
            for item in fs::read_dir(dir)? {
                let item = item?;
                if item.file_type()?.is_file() {
                    fs::copy(item.path(), staged.path().join(item.file_name()))?;
                }
            }
            let hdl = fs::read_to_string(staged.path().join("design.v"))?;
            fs::write(
                staged.path().join("_reachability_witness.tcl"),
                reachability_witness_tcl(&hdl),
            )?;
            let manifest_path = staged.path().join("design.json");
            let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path)?)?;
            manifest["constraints"]
                .as_array_mut()
                .expect("constraints array")
                .push(json!("_reachability_witness.tcl"));
            fs::write(&manifest_path, manifest.to_string())?;
            let retry_archive = tempfile::tempdir()?;
            let built = physical::build_archive(&manifest_path, retry_archive.path(), mode, false)?;
            load_route_model(retry_archive, built.seal)
        }
        Err(err) => Err(err),
    }
}

fn resolve(dir: &Path) -> anyhow::Result<RouteModel> {
    resolve_dir(dir, ConstraintMode::Strict)
}

/// Tcl list of routes: `{{a0x a0y} {b0x b0y b0z}}`.
fn routes(cable: usize, menu: &[usize]) -> String {
    let items = menu
        .iter()
        .map(|r| format!("{{{}}}", route(cable, *r).join(" ")))
        .collect::<Vec<_>>();
    format!("{{{}}}", items.join(" "))
}

#[derive(Debug, Clone)]
struct Case {
    allowed: [Vec<usize>; 2],
    pin: Option<(usize, usize)>,
    preferences: [Option<Vec<usize>>; 2],
    objectives: Vec<&'static str>,
    stock0_mm: u64,
    blocked: Option<&'static str>,
}
impl Case {
    fn new(allowed0: &[usize], allowed1: &[usize]) -> Self {
        Self {
            allowed: [allowed0.to_vec(), allowed1.to_vec()],
            pin: None,
            preferences: [None, None],
            objectives: vec![],
            stock0_mm: 8000,
            blocked: None,
        }
    }
    fn script(&self) -> String {
        let mut script = POSITIONS.to_owned();
        for (index, cable) in CABLES.iter().enumerate() {
            script.push_str(&format!(
                "set_property RT_REQUIRED_ROUTE {} [get_cells {cable}]\n",
                routes(index, &self.allowed[index])
            ));
            if let Some(order) = &self.preferences[index] {
                script.push_str(&format!(
                    "set_property RT_PREFERRED_ROUTE {} [get_cells {cable}]\n",
                    routes(index, order)
                ));
            }
        }
        if let Some((index, pinned)) = self.pin {
            script.push_str(&format!(
                "set_property RT_ROUTE_SEGMENTS {{{}}} [get_cells {}]\n",
                route(index, pinned).join(" "),
                CABLES[index]
            ));
        }
        script
    }
    fn specifications(&self) -> Value {
        specifications(self.stock0_mm, self.blocked)
    }
}

#[derive(Debug, Clone)]
struct Oracle {
    routes: [usize; 2],
    feasible: bool,
    ranks: Vec<Vec<u64>>,
}

fn rank(order: &[usize], value: usize) -> u64 {
    order
        .iter()
        .position(|v| *v == value)
        .unwrap_or(order.len()) as u64
}

fn oracle(case: &Case) -> Vec<Oracle> {
    let domain = |index: usize| -> Vec<usize> {
        match case.pin {
            Some((pinned, value)) if pinned == index => vec![value],
            _ => {
                let mut values = case.allowed[index].clone();
                values.sort_unstable();
                values
            }
        }
    };
    let stock_m = [case.stock0_mm / 1000, STOCK1_MM / 1000];
    let mut result = Vec::new();
    for a in domain(0) {
        for b in domain(1) {
            let chosen = [a, b];
            let mut feasible = true;
            for (index, menu) in chosen.iter().enumerate() {
                // A pin is a hard requirement that must also be permitted.
                feasible &= case.allowed[index].contains(menu);
                feasible &= !route(index, *menu)
                    .iter()
                    .any(|s| Some(s.as_str()) == case.blocked);
                // Exact integer meters; stock values are whole meters here.
                feasible &= LENGTH_M[*menu] <= stock_m[index];
            }
            let ranks = if feasible {
                case.objectives
                    .iter()
                    .map(|objective| {
                        assert_eq!(*objective, "RT_PREFERRED_ROUTE");
                        (0..2)
                            .filter_map(|i| {
                                case.preferences[i].as_ref().map(|o| rank(o, chosen[i]))
                            })
                            .collect()
                    })
                    .collect()
            } else {
                Vec::new()
            };
            result.push(Oracle {
                routes: chosen,
                feasible,
                ranks,
            });
        }
    }
    assert!(result.windows(2).all(|w| w[0].routes < w[1].routes));
    result
}

fn menu_of(cable: usize, segments: &[String]) -> usize {
    (0..3)
        .find(|r| route(cable, *r) == segments)
        .unwrap_or_else(|| panic!("unexpected route {segments:?}"))
}

fn chosen(choices: &[fabric_engine::verilog_route_choice::RouteChoice]) -> [usize; 2] {
    assert_eq!(choices.len(), 2, "{choices:?}");
    let mut result = [0; 2];
    for (index, cable) in CABLES.iter().enumerate() {
        assert_eq!(choices[index].target, *cable);
        result[index] = menu_of(index, &choices[index].segments);
    }
    result
}

fn check(case: &Case) {
    let expected = oracle(case);
    let feasible = expected.iter().filter(|c| c.feasible);
    let selection = if case.objectives.is_empty() {
        feasible.into_iter().next()
    } else {
        feasible.min_by(|a, b| (&a.ranks, a.routes).cmp(&(&b.ranks, b.routes)))
    };
    let dir = project(&case.script(), &case.objectives, &case.specifications());
    match (selection, resolve(dir.path())) {
        (Some(best), Ok(design)) => {
            assert_eq!(
                chosen(&design.resolution.selected_routes),
                best.routes,
                "{case:?}"
            );
            let fabric = design.fabric();
            let assignments = &fabric.cable_route_assignments;
            assert_eq!(assignments.len(), 2, "{case:?}");
            for (index, cable) in CABLES.iter().enumerate() {
                let realized = assignments.iter().find(|a| a.cable_id == *cable).unwrap();
                assert_eq!(realized.policy, "fixed");
                assert_eq!(realized.pathway_segments, route(index, best.routes[index]));
                assert_eq!(
                    design.resolution.selected_routes[index].pinned,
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
                assert_eq!(chosen(&engine.routes), oracle.routes, "{case:?}");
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
                    assert_eq!(chosen(&engine.routes), oracle.routes, "{case:?}");
                    assert!(!engine.feasible && engine.constraint_failure.is_some());
                }
            }
            _ => panic!("{case:?}: expected exhaustive infeasibility, got {error:#}"),
        },
        (Some(best), Err(error)) => {
            panic!("{case:?}: oracle feasible {best:?}, engine failed: {error:#}")
        }
        (None, Ok(design)) => panic!(
            "{case:?}: oracle infeasible, engine selected {:?}",
            design.resolution.selected_routes
        ),
    }
}

fn reversed(values: &[usize]) -> Vec<usize> {
    let mut v = values.to_vec();
    v.sort_unstable();
    v.reverse();
    v
}

#[test]
fn unranked_fixed_routes_retain_the_rejected_prefix_and_first_clean_assignment() {
    compare_unranked_fixed_routes(fabric_model::optical::ConstraintMode::Strict);
}

#[test]
fn unranked_fixed_routes_retain_the_same_hard_stock_rejection_in_warning_mode() {
    compare_unranked_fixed_routes(fabric_model::optical::ConstraintMode::Warn);
}

fn compare_unranked_fixed_routes(mode: fabric_model::optical::ConstraintMode) {
    use fabric_engine::{build::fixed_routes_terms, model_store};

    let case = Case::new(&[0, 1], &[1, 2]);
    let source = project(&case.script(), &case.objectives, &case.specifications());
    let before = model_store::flat_expansions_on_this_thread();
    let built = resolve_dir(source.path(), mode).unwrap();
    source.close().unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);

    assert_eq!(built.resolution.candidates.len(), 2);
    let rejected = &built.resolution.candidates[0];
    assert_eq!(chosen(&rejected.routes), [0, 1]);
    assert!(!rejected.feasible && rejected.constraint_failure.is_some());
    assert_eq!(chosen(&built.resolution.selected_routes), [0, 2]);
    assert!(built.resolution.candidates[1].feasible);

    let restored = &built.stored;
    let routes: fixed_routes_terms::StoredRoutes =
        serde_json::from_value(restored.model.root_facts[fixed_routes_terms::STORED_FACT].clone())
            .unwrap();
    assert_eq!(routes.assignments, built.fabric().cable_route_assignments);
}

#[test]
fn ranked_routes_on_fixed_cables_keep_all_physical_verdicts_after_reopen() {
    use fabric_engine::{build::fixed_routes_terms, model_store};

    let mut case = Case::new(&[0, 1], &[0, 1]);
    case.objectives = vec!["RT_PREFERRED_ROUTE"];
    case.preferences = [Some(vec![1, 0]), Some(vec![1, 0])];
    let source = project(&case.script(), &case.objectives, &case.specifications());
    let before = model_store::flat_expansions_on_this_thread();
    let built = resolve_dir(source.path(), ConstraintMode::Strict).unwrap();
    source.close().unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);

    assert_eq!(chosen(&built.resolution.selected_routes), [1, 0]);
    let expected = oracle(&case);
    assert_eq!(built.resolution.candidates.len(), expected.len());
    for (candidate, expected) in built.resolution.candidates.iter().zip(expected) {
        assert_eq!(chosen(&candidate.routes), expected.routes);
        assert_eq!(candidate.feasible, expected.feasible);
        if !expected.feasible {
            assert!(candidate.constraint_failure.is_some());
        }
    }

    let fabric = built.fabric();
    let restored = built.stored;
    let routes: fixed_routes_terms::StoredRoutes =
        serde_json::from_value(restored.model.root_facts[fixed_routes_terms::STORED_FACT].clone())
            .unwrap();
    assert_eq!(routes.assignments, fabric.cable_route_assignments);
    model_store::SavedReportModel::from_physical(std::sync::Arc::new(restored)).unwrap();
}

#[test]
fn exhaustive_route_oracle_matches_selection_ranking_and_infeasibility_proofs() {
    const ALLOWED0: [&[usize]; 3] = [&[0, 1], &[1, 2], &[0, 1, 2]];
    const ALLOWED1: [&[usize]; 2] = [&[0], &[1, 2]];
    // 4 m admits only A; 6 m admits A and C; 8 m admits every menu route.
    const STOCK0: [u64; 3] = [4000, 6000, 8000];
    // Blocks route A of cable0 or route C of cable1.
    const BLOCKED: [Option<&str>; 3] = [None, Some("a0y"), Some("c1y")];
    let mut cases = 0;
    let mut infeasible = 0;
    for allowed0 in ALLOWED0 {
        for allowed1 in ALLOWED1 {
            for stock0_mm in STOCK0 {
                for blocked in BLOCKED {
                    for ranked in [false, true] {
                        let mut case = Case::new(allowed0, allowed1);
                        case.stock0_mm = stock0_mm;
                        case.blocked = blocked;
                        if ranked {
                            case.preferences = [Some(reversed(allowed0)), Some(reversed(allowed1))];
                            case.objectives = vec!["RT_PREFERRED_ROUTE"];
                        }
                        if !oracle(&case).iter().any(|c| c.feasible) {
                            infeasible += 1;
                        }
                        check(&case);
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 108);
    assert!(infeasible > 0 && infeasible < cases, "{infeasible}");
}

#[test]
fn pinned_routes_match_the_oracle_and_pins_outside_the_set_are_hard_conflicts() {
    let mut cases = 0;
    let mut infeasible = 0;
    // B0 inside {B,C}; A0 outside {B,C}; C1 inside {B,C}.
    for pin in [(0, 1), (0, 0), (1, 2)] {
        for stock0_mm in [6000, 8000] {
            for ranked in [false, true] {
                let mut case = Case::new(&[1, 2], &[1, 2]);
                case.pin = Some(pin);
                case.stock0_mm = stock0_mm;
                if ranked {
                    case.preferences = [Some(vec![2, 1]), Some(vec![2])];
                    case.objectives = vec!["RT_PREFERRED_ROUTE"];
                }
                if !oracle(&case).iter().any(|c| c.feasible) {
                    infeasible += 1;
                }
                check(&case);
                cases += 1;
                // A pinned decision cites both the permitted set and the pin.
                if pin == (1, 2) {
                    let dir = project(&case.script(), &case.objectives, &case.specifications());
                    if let Ok(design) = resolve(dir.path()) {
                        let pinned = &design.resolution.selected_routes[1];
                        assert!(pinned.pinned);
                        let lines: Vec<Option<u32>> =
                            pinned.sources.iter().map(|o| o.line).collect();
                        // POSITIONS is lines 1-6; cable0 set 7 (+pref 8), cable1 set
                        // 8 or 9 (+pref), then RT_ROUTE_SEGMENTS last.
                        let script_lines = case.script().lines().count() as u32;
                        let set_line = if ranked { 9 } else { 8 };
                        assert_eq!(lines, vec![Some(set_line), Some(script_lines)]);
                    }
                }
            }
        }
    }
    assert_eq!(cases, 12);
    assert!(infeasible > 0 && infeasible < cases, "{infeasible}");
}

#[test]
fn preference_change_alters_route_while_hard_constraints_hold() {
    let select = |order: &[usize]| {
        let mut case = Case::new(&[0, 1, 2], &[0]);
        case.stock0_mm = 6000;
        case.preferences = [Some(order.to_vec()), None];
        case.objectives = vec!["RT_PREFERRED_ROUTE"];
        check(&case);
        let dir = project(&case.script(), &case.objectives, &case.specifications());
        let design = resolve(dir.path()).unwrap();
        chosen(&design.resolution.selected_routes)
    };
    assert_eq!(select(&[0, 2]), [0, 0]);
    assert_eq!(select(&[2, 0]), [2, 0]);
    // Preferred B is 8 m on 6 m stock; the hard stock-length check wins.
    assert_eq!(select(&[1, 2, 0]), [2, 0]);
}

fn repeated_set_route_project(allowed: &[usize], preferred: Option<&[usize]>) -> tempfile::TempDir {
    let script = format!(
        "current_block pair {{\n\
        set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins left0/uplink]\n\
        set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins right0/uplink]\n\
        set_property RT_ROUTE_POLICY fixed [get_cells -regexp {{^cable0$}}]\n\
        set_property RT_REQUIRED_ROUTE {} [get_cells -regexp {{^cable0$}}]\n{}\n}}\n",
        routes(0, allowed),
        preferred.map_or_else(String::new, |order| format!(
            "set_property RT_PREFERRED_ROUTE {} [get_cells -regexp {{^cable0$}}]",
            routes(0, order)
        ))
    );
    let objectives: &[&str] = if preferred.is_some() {
        &["RT_PREFERRED_ROUTE"]
    } else {
        &[]
    };
    let dir = project(&script, objectives, &specifications(6000, None));
    let source = HDL
        .split("(* rt_spec = \"example.site.v1\"")
        .next()
        .unwrap();
    let entry = dir.path().join("design.v");
    fs::write(
        &entry,
        format!(
            "{source}{}",
            r#"module pair;
    wire a, b;
    server left0(.uplink(a));
    server right0(.uplink(b));
    fiber0 cable0(.a(a), .b(b));
endmodule
(* rt_spec = "example.site.v1" *) module site;
    pair p0();
    pair p1();
endmodule
module design; site site(); endmodule
"#,
        ),
    )
    .unwrap();
    dir
}

#[test]
fn ranked_set_routes_preserve_independent_choices_of_repeated_pairs() {
    use fabric_engine::{build::fixed_routes_terms::stored_findings, model_store};

    let dir = repeated_set_route_project(&[0, 1, 2], Some(&[1, 2, 0]));
    let targets = ["site/p0/cable0", "site/p1/cable0"];
    let before = model_store::flat_expansions_on_this_thread();
    let independent = resolve(dir.path()).unwrap();
    dir.close().unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);

    let candidates = &independent.resolution.candidates;
    assert_eq!(candidates.len(), 9);
    for (ordinal, candidate) in candidates.iter().enumerate() {
        let slots = [ordinal / 3, ordinal % 3];
        assert_eq!(candidate.feasible, !slots.contains(&1));
        assert_eq!(candidate.routes.len(), targets.len());
        for ((pick, target), choice) in candidate.routes.iter().zip(targets).zip(slots) {
            assert_eq!(pick.target, target);
            assert_eq!(pick.segments, route(0, choice));
        }
        if candidate.feasible {
            let ranks = slots.map(|pick| [2, 0, 1][pick]);
            assert_eq!(
                candidate.objective_ranks.as_deref(),
                Some(&[ranks.to_vec()][..])
            );
        } else {
            let first = targets[slots.iter().position(|pick| *pick == 1).unwrap()];
            assert!(candidate.rejection.as_deref().unwrap().contains(first));
        }
    }
    assert!(independent
        .resolution
        .selected_routes
        .iter()
        .all(|choice| choice.segments == route(0, 2)));

    assert_eq!(
        stored_findings(&independent.stored.model)
            .unwrap()
            .unwrap()
            .assignments,
        independent.fabric().cable_route_assignments
    );
}

#[test]
fn unranked_set_routes_keep_the_rejected_prefix_of_repeated_pairs() {
    for (allowed, winner, feasibility) in [
        ([1, 2], 2, &[false, false, false, true][..]),
        ([0, 2], 0, &[true][..]),
    ] {
        let dir = repeated_set_route_project(&allowed, None);
        let independent = resolve(dir.path()).unwrap();
        dir.close().unwrap();
        let expected = &independent.resolution.candidates;
        assert_eq!(
            expected
                .iter()
                .map(|entry| entry.feasible)
                .collect::<Vec<_>>(),
            feasibility
        );
        let selected = route(0, winner);
        assert_eq!(
            independent
                .resolution
                .selected_routes
                .iter()
                .map(|choice| &choice.segments)
                .collect::<Vec<_>>(),
            [&selected, &selected]
        );
    }
}

#[test]
fn invalid_route_inputs_are_errors_not_infeasibility() {
    let allowed =
        "set_property RT_REQUIRED_ROUTE {{a0x a0y} {c0x c0y c0z}} [get_cells site/cable0]\n";
    let cases: Vec<(String, Vec<&str>, &str)> = vec![
        (
            format!("{POSITIONS}{allowed}set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}}}} [get_cells site/cable0]\n"),
            vec!["RT_PREFERRED_ROUTE"],
            "outside the permitted set",
        ),
        (
            format!("{POSITIONS}{allowed}set_property RT_PREFERRED_ROUTE {{{{c0x c0y c0z}}}} [get_cells site/cable0]\n"),
            vec![],
            "requires its manifest objective",
        ),
        (
            format!("{POSITIONS}set_property RT_ROUTE_SEGMENTS {{a1x a1y}} [get_cells site/cable1]\nset_property RT_PREFERRED_ROUTE {{{{a1x a1y}}}} [get_cells site/cable1]\n"),
            vec!["RT_PREFERRED_ROUTE"],
            "requires RT_REQUIRED_ROUTE",
        ),
        (
            format!("{POSITIONS}set_property RT_REQUIRED_ROUTE {{{{a0x a0x}}}} [get_cells site/cable0]\n"),
            vec![],
            "distinct",
        ),
        (
            format!("{POSITIONS}set_property RT_REQUIRED_ROUTE {{{{a0x  a0y}} {{c0x c0y c0z}}}} [get_cells site/cable0]\n"),
            vec![],
            "canonical",
        ),
        (
            format!("{POSITIONS}set_property RT_REQUIRED_ROUTE {{{{a0x a0y}}}} [get_cells site/left0]\n"),
            vec![],
            "Cable cell",
        ),
        (
            // Policy companion is required.
            POSITIONS.replace("set_property RT_ROUTE_POLICY fixed [get_cells site/cable0]\n", "")
                + allowed,
            vec![],
            "companions",
        ),
        (
            format!("{POSITIONS}set_property RT_REQUIRED_ROUTE {{{{a0x nowhere}}}} [get_cells site/cable0]\nset_property RT_ROUTE_SEGMENTS {{a1x a1y}} [get_cells site/cable1]\n"),
            vec![],
            "unknown segment",
        ),
    ];
    for (script, objectives, needle) in cases {
        let dir = project(&script, &objectives, &specifications(8000, None));
        let error = resolve(dir.path()).unwrap_err();
        assert!(
            error.downcast_ref::<ResolutionFailure>().is_none(),
            "{script}: {error:#}"
        );
        assert!(format!("{error:#}").contains(needle), "{script}: {error:#}");
    }
}

#[test]
fn missing_route_facts_are_incomplete_not_infeasible() {
    // Without connector positions every permitted route is unassessed.
    let script = POSITIONS
        .lines()
        .filter(|l| !l.contains("RT_CONNECTOR_POSITION_MM"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\nset_property RT_REQUIRED_ROUTE {{a0x a0y} {c0x c0y c0z}} [get_cells site/cable0]\nset_property RT_ROUTE_SEGMENTS {a1x a1y} [get_cells site/cable1]\n";
    let dir = project(&script, &[], &specifications(8000, None));
    let error = resolve(dir.path()).unwrap_err();
    assert!(
        error.downcast_ref::<ResolutionFailure>().is_none(),
        "{error:#}"
    );
    let failure = error
        .chain()
        .find_map(|e| e.downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>())
        .unwrap_or_else(|| panic!("expected typed incomplete facts: {error:#}"));
    assert_eq!(
        failure.class,
        fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts
    );
}

#[test]
fn route_budgets_never_publish_or_claim_infeasibility() {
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

    // Both permitted cable0 routes are blocked or too long: 2 candidates, infeasible.
    let mut case = Case::new(&[0, 1], &[0]);
    case.stock0_mm = 6000;
    case.blocked = Some("a0y");
    let limited_dir = project(&case.script(), &[], &case.specifications());
    parameterize_top(limited_dir.path(), 4096, None);
    let error = resolve(limited_dir.path()).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::ResourceLimit(_))
        ),
        "{error:#}"
    );
    let dir = project(&case.script(), &[], &case.specifications());
    let error = resolve(dir.path()).unwrap_err();
    assert!(
        matches!(error.downcast_ref::<ResolutionFailure>(), Some(ResolutionFailure::Infeasible(c)) if c.len() == 2),
        "{error:#}"
    );

    // A ranked optimum needs every candidate.
    let mut ranked = Case::new(&[0, 1, 2], &[0]);
    ranked.preferences = [Some(vec![2]), None];
    ranked.objectives = vec!["RT_PREFERRED_ROUTE"];
    for (domain_len, secs, watchdog) in [(4095, None, false), (256, Some(1), true)] {
        let dir = project(
            &ranked.script(),
            &ranked.objectives,
            &ranked.specifications(),
        );
        parameterize_top(dir.path(), domain_len, secs);
        let error = resolve(dir.path()).unwrap_err();
        let failure = error
            .downcast_ref::<ResolutionFailure>()
            .unwrap_or_else(|| panic!("expected ResolutionFailure: {error:#}"));
        assert!(
            matches!(
                (failure, watchdog),
                (ResolutionFailure::ResourceLimit(_), false)
                    | (ResolutionFailure::Watchdog(_), true)
            ),
            "{error:#}"
        );
    }
}

#[test]
fn persisted_route_decisions_reject_tampering() {
    use fabric_engine::model_store::{self, physical};

    let mut case = Case::new(&[0, 1, 2], &[0, 2]);
    case.preferences = [Some(vec![1, 0]), None];
    case.objectives = vec!["RT_PREFERRED_ROUTE"];
    let dir = project(&case.script(), &case.objectives, &case.specifications());
    let design = resolve(dir.path()).unwrap();
    assert_eq!(chosen(&design.resolution.selected_routes), [1, 0]);
    // Source-bound explanations: each decision cites exactly the authored
    // clauses that bounded it. POSITIONS occupies lines 1-6 of constraints.tcl;
    // cable0's RT_REQUIRED_ROUTE is line 7, its RT_PREFERRED_ROUTE line 8 and
    // cable1's RT_REQUIRED_ROUTE line 9.
    let origin = |line: u32| {
        vec![fabric_verilog::constraints::ConstraintOrigin {
            file: "constraints.tcl".into(),
            line: Some(line),
        }]
    };
    assert_eq!(design.resolution.selected_routes[0].sources, origin(7));
    assert_eq!(design.resolution.selected_routes[1].sources, origin(9));
    assert_eq!(design.resolution.route_preference_assessments.len(), 1);
    assert_eq!(
        design.resolution.route_preference_assessments[0].sources,
        origin(8)
    );

    let (_, db) = physical::open_archive(design.archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let saved =
        model_store::SavedReportModel::from_physical(std::sync::Arc::new(stored.clone())).unwrap();
    assert_eq!(
        saved.stored().producer["resolution"],
        stored.producer["resolution"]
    );

    // Tampering with persisted preference ranks in SQLite fails load_primary verification.
    let forged_sqlite = design.archive.path().join("forged.sqlite");
    fs::copy(
        design.archive.path().join(model_store::MODEL_FILE),
        &forged_sqlite,
    )
    .unwrap();
    {
        let conn = rusqlite::Connection::open(&forged_sqlite).unwrap();
        let mut res_val = stored.producer["resolution"].clone();
        res_val["candidates"][0]["objective_ranks"][0][0] = json!(9);
        conn.execute(
            "UPDATE assessment SET result = ?1 WHERE name = 'resolution'",
            [res_val.to_string()],
        )
        .unwrap();
        assert!(
            physical::load_primary(&conn)
                .and_then(|s| model_store::SavedReportModel::from_physical(std::sync::Arc::new(s)))
                .is_err(),
            "forged objective rank was accepted"
        );
    }

    // Byte tampering of model.sqlite fails sealed verification.
    let sqlite_path = design.archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    assert!(physical::open_sealed(&sqlite_path, &design.seal).is_err());
}

fn ranked_rack_route_fixture(
    objectives: &[&str],
    alternate: u8,
    supply: u8,
) -> (tempfile::TempDir, Case, String) {
    let mut case = Case::new(&[0, 1], &[0, 1]);
    case.objectives = vec!["RT_PREFERRED_ROUTE"];
    case.preferences = [Some(vec![1, 0]), Some(vec![1, 0])];
    let mut specs = case.specifications();
    let source = json!({"title":"fixture","reference":"fixture","revision":"1"});
    let height = |h: u64| json!({"rack_units":{"value":{"literal":h},"unit":"rack_units"}});
    specs["components"].as_array_mut().unwrap().extend([
        json!({"id":"rack.v1","revision":"1","kind":"rack","source":source,
               "modes":[],"facts":height(6)}),
        json!({"id":"cooler.v1","revision":"1","kind":"rack_equipment",
               "rack_equipment":{"role":"cooling"},"source":source,"modes":[],"facts":height(2)}),
        json!({"id":"supply.v1","revision":"1","kind":"rack_equipment",
               "rack_equipment":{"role":"power"},"source":source,"modes":[],"facts":height(1)}),
    ]);
    let script = case.script()
        + &format!("set_property RT_ALLOWED_RACK_U {{1 {alternate}}} [get_cells site/rack/cooler]\n\
                   set_property RT_PREFERRED_RACK_U {{{alternate} 1}} [get_cells site/rack/cooler]\n\
                   set_property RT_RACK_U {supply} [get_cells site/rack/supply]\n");
    let source = project(&script, objectives, &specs);
    let hdl = HDL.replace("wire l0, r0, l1, r1;", "wire l0, r0, l1, r1; rack_type rack();")
        + "\n(* rt_spec=\"rack.v1\" *) module rack_type; cooler_type cooler(); supply_type supply(); endmodule\n\
           (* blackbox, rt_spec=\"cooler.v1\" *) module cooler_type; endmodule\n\
           (* blackbox, rt_spec=\"supply.v1\" *) module supply_type; endmodule\n";
    fs::write(source.path().join("design.v"), hdl).unwrap();
    (source, case, script)
}

#[test]
fn ranked_route_and_rack_choices_match_every_candidate_after_reopen() {
    use fabric_engine::model_store;

    for objectives in [
        ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"],
        ["RT_PREFERRED_ROUTE", "RT_PREFERRED_RACK_U"],
    ] {
        let (source, case, script) = ranked_rack_route_fixture(&objectives, 3, 5);
        let entry = source.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve(source.path()).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let routes = oracle(&case);
        assert_eq!(built.resolution.candidates.len(), 2 * routes.len());
        for (ordinal, candidate) in built.resolution.candidates.iter().enumerate() {
            let expected = &routes[ordinal % routes.len()];
            assert_eq!(
                candidate.placements[0].start_u,
                [1, 3][ordinal / routes.len()]
            );
            assert_eq!(chosen(&candidate.routes), expected.routes);
            assert_eq!(candidate.feasible, expected.feasible);
        }
        assert_eq!(built.resolution.selected_placements[0].start_u, 3);
        assert_eq!(chosen(&built.resolution.selected_routes), [1, 0]);
        let manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();

        let conflicting = script.replace("RT_RACK_U 5", "RT_RACK_U 4");
        assert_ne!(conflicting, script);
        fs::write(source.path().join("constraints.tcl"), conflicting).unwrap();
        fs::write(&entry, manifest.to_string()).unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let conflicted_build = resolve(source.path()).unwrap();
        source.close().unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        assert_eq!(
            conflicted_build.resolution.selected_placements[0].start_u,
            1
        );
        let conflicted = &conflicted_build.resolution.candidates;
        assert_eq!(conflicted.len(), 8);
        for (ordinal, candidate) in conflicted.iter().enumerate() {
            let expected = &routes[ordinal % routes.len()];
            assert_eq!(chosen(&candidate.routes), expected.routes);
            assert_eq!(
                candidate.placements[0].start_u,
                if ordinal < 4 { 1 } else { 3 }
            );
            assert_eq!(candidate.feasible, ordinal < 4 && expected.feasible);
            if ordinal >= 4 {
                assert_eq!(
                    candidate.constraint_failure,
                    conflicted[4].constraint_failure
                );
                assert!(candidate
                    .rejection
                    .as_deref()
                    .unwrap()
                    .contains("rack site/rack overlap"));
            }
        }
    }
}

#[test]
fn coupled_rack_and_route_choices_preserve_capacity_rejections() {
    use fabric_engine::model_store;

    for objectives in [
        ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"],
        ["RT_PREFERRED_ROUTE", "RT_PREFERRED_RACK_U"],
    ] {
        let (source, case, _) = ranked_rack_route_fixture(&objectives, 6, 6);
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve(source.path()).unwrap();
        source.close().unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let routes = oracle(&case);
        assert_eq!(built.resolution.candidates.len(), 2 * routes.len());
        for (ordinal, candidate) in built.resolution.candidates.iter().enumerate() {
            let expected = &routes[ordinal % routes.len()];
            assert_eq!(
                candidate.placements[0].start_u,
                [1, 6][ordinal / routes.len()]
            );
            assert_eq!(chosen(&candidate.routes), expected.routes);
            assert_eq!(candidate.feasible, ordinal < 4 && expected.feasible);
            if ordinal >= 4 {
                assert_eq!(
                    candidate.constraint_failure,
                    built.resolution.candidates[4].constraint_failure
                );
                let reason = candidate.rejection.as_deref().unwrap();
                assert_eq!(reason, "permitted rack placement on site/rack/cooler: site/rack/cooler occupies U6..U7, exceeding site/rack capacity 6");
            }
        }
        assert_eq!(built.resolution.selected_placements[0].start_u, 1);
        assert_eq!(chosen(&built.resolution.selected_routes), [1, 0]);
    }
}

fn routed_rack_fixture(objectives: &[&str]) -> (tempfile::TempDir, Case, String) {
    let (source, case, script) = ranked_rack_route_fixture(objectives, 3, 6);
    let original_hdl = fs::read_to_string(source.path().join("design.v")).unwrap();
    let moved_hdl = original_hdl
        .replace("rack_type rack();", "rack_type rack(.external_l0(l0));")
        .replace("server left0(.uplink(l0)); ", "")
        .replace(
            "module rack_type; cooler_type cooler();",
            "module rack_type(inout wire external_l0); server left0(.uplink(external_l0));",
        );
    assert_ne!(original_hdl, moved_hdl);
    fs::write(source.path().join("design.v"), moved_hdl).unwrap();
    let source_script = source.path().join("constraints.tcl");
    let script = script
        .replace("site/left0/uplink", "site/rack/left0/uplink")
        .replace("site/rack/cooler", "site/rack/left0");
    fs::write(&source_script, &script).unwrap();
    (source, case, script)
}

#[test]
fn ranked_rack_routes_keep_authored_positions_on_routed_equipment() {
    use fabric_engine::{build::fixed_routes_terms, model_store};

    for objectives in [
        ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"],
        ["RT_PREFERRED_ROUTE", "RT_PREFERRED_RACK_U"],
    ] {
        let (source, case, script) = routed_rack_fixture(&objectives);
        let source_script = source.path().join("constraints.tcl");
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve(source.path()).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let routes = oracle(&case);
        assert_eq!(built.resolution.candidates.len(), 2 * routes.len());
        for (ordinal, candidate) in built.resolution.candidates.iter().enumerate() {
            let expected = &routes[ordinal % routes.len()];
            assert_eq!(candidate.placements[0].target, "site/rack/left0");
            assert_eq!(
                candidate.placements[0].start_u,
                if ordinal < 4 { 1 } else { 3 }
            );
            assert_eq!(chosen(&candidate.routes), expected.routes);
            assert_eq!(candidate.feasible, expected.feasible);
            assert_eq!(
                candidate.constraint_failure,
                built.resolution.candidates[ordinal % 4].constraint_failure
            );
        }
        assert_eq!(built.resolution.selected_placements[0].start_u, 3);
        assert_eq!(chosen(&built.resolution.selected_routes), [1, 0]);

        let unpositioned = script
            .lines()
            .filter(|line| {
                !line.starts_with("set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000}")
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(script, unpositioned);
        fs::write(&source_script, &unpositioned).unwrap();
        let error = resolve(source.path())
            .err()
            .expect("no proof without a position");
        assert!(
            format!("{error:#}")
                .contains("physical route site/cable0: unknown authored connector positions"),
            "{error:#}"
        );
        source.close().unwrap();

        let fabric = built.fabric();
        let restored = built.stored;
        let routes: fixed_routes_terms::StoredRoutes = serde_json::from_value(
            restored.model.root_facts[fixed_routes_terms::STORED_FACT].clone(),
        )
        .unwrap();
        assert_eq!(routes.assignments, fabric.cable_route_assignments);
    }
}

fn give_rack_face_geometry(source: &tempfile::TempDir, script: &str, height: u64) {
    let design = source.path().join("design.v");
    let hdl = fs::read_to_string(&design).unwrap()
        .replace("rack_type rack(.external_l0(l0));", "row_type row(.external_l0(l0));")
        + "\n(* rt_spec=\"face.row.v1\" *) module row_type(inout wire external_l0); rack_type rack(.external_l0(external_l0)); endmodule\n";
    fs::write(&design, hdl).unwrap();
    fs::write(
        source.path().join("constraints.tcl"),
        script.replace("site/rack", "site/row/rack")
            + "set_property RT_POSITION_MM {1000 2000 1000} [get_cells site/row/rack]\n\
               set_property RT_ROW [get_cells site/row] [get_cells site/row/rack]\n",
    )
    .unwrap();
    let specifications = source.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&specifications).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let mm = |value| json!({"value":{"literal":value},"unit":"millimeters"});
    for spec in components.iter_mut() {
        match spec["id"].as_str() {
            Some("rack.v1") => {
                spec["facts"]["width"] = mm(600);
                spec["facts"]["depth"] = mm(1000);
                spec["facts"]["height"] = mm(height);
                spec["rack_geometry"] = json!({"u_pitch_mm":"44.45", "u_origin_mm":"0"});
            }
            Some("example.server.v1") => {
                spec["port_geometry"] = json!([
                    {"face":"front", "terminals":["nic0"], "x_mm":"0", "y_mm":"10", "x_pitch_mm":"0"}
                ])
            }
            _ => {}
        }
    }
    components.push(
        json!({"id":"face.row.v1", "revision":"1", "kind":"row", "modes":[], "rack_facing":"+z",
                          "source":{"title":"Fixture", "reference":"fixture", "revision":"1"}}),
    );
    fs::write(&specifications, specs.to_string()).unwrap();
}

#[test]
fn ranked_rack_routes_refuse_a_device_with_rack_unit_face_geometry() {
    let (source, _, script) = routed_rack_fixture(&["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"]);
    give_rack_face_geometry(&source, &script, 120);
    // This fixture has physically significant height even though the routed
    // connector has an explicit point. The bound rack frame still checks the face.
    let native = resolve(source.path())
        .err()
        .expect("point anchors do not prove rack face geometry");
    assert!(
        format!("{native:#}").contains("site/row/rack/left0/nic0 on rack site/row/rack: the device slot U3..U4 ends 177.8 mm above the floor, outside the 120 mm rack height"),
        "{native:#}"
    );
}

fn ranked_reach_fixture(objectives: &[&str]) -> tempfile::TempDir {
    let (source, _, script) = routed_rack_fixture(objectives);
    give_rack_face_geometry(&source, &script, 300);
    let design = source.path().join("design.v");
    let hdl = fs::read_to_string(&design).unwrap()
        .replace("wire l0, r0, l1, r1;", "wire l0, r0, l1, r1, l2, r2;")
        .replace("row_type row(.external_l0(l0));", "row_type row(.external_l0(l2));")
        .replace("server left0(.uplink(external_l0));", "server left2(.uplink(external_l0));")
        .replace("server right0(.uplink(r0));", "server left0(.uplink(l0)); server right0(.uplink(r0)); server right2(.uplink(r2));")
        .replace("fiber1 cable1(.a(l1), .b(r1));", "fiber1 cable1(.a(l1), .b(r1)); fiber2 cable2(.a(l2), .b(r2));")
        + "\n(* blackbox, rt_spec=\"example.fiber2.v1\" *) module fiber2(inout wire a, b); endmodule\n";
    fs::write(&design, hdl).unwrap();
    let script = source.path().join("constraints.tcl");
    let mutated = fs::read_to_string(&script)
        .unwrap()
        .replace("site/row/rack/left0/uplink", "site/left0/uplink")
        .replace(
            "get_cells site/row/rack/left0",
            "get_cells site/row/rack/left2",
        )
        + "set_property RT_CONNECTOR_POSITION_MM {1000 2010 1600} [get_pins site/right2/uplink]\n";
    fs::write(script, mutated).unwrap();
    let specifications = source.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&specifications).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let mut short = components
        .iter()
        .find(|spec| spec["id"] == "example.fiber0.v1")
        .unwrap()
        .clone();
    short["id"] = json!("example.fiber2.v1");
    short["facts"]["length"]["value"]["literal"] = json!(115);
    components.push(short);
    fs::write(specifications, specs.to_string()).unwrap();
    source
}

fn put_reach_peer_in_an_opposite_rack(source: &tempfile::TempDir) {
    let design = source.path().join("design.v");
    let hdl = fs::read_to_string(&design).unwrap()
        .replace("row_type row(.external_l0(l2));", "row_type row(.external_l0(l2), .external_r2(r2));")
        .replace(" server right2(.uplink(r2));", "")
        .replace("module row_type(inout wire external_l0); rack_type rack(.external_l0(external_l0)); endmodule",
            "module row_type(inout wire external_l0, external_r2); rack_type rack(.external_l0(external_l0)); rack_type other(.external_l0(external_r2)); endmodule");
    fs::write(design, hdl).unwrap();
    let script = source.path().join("constraints.tcl");
    let constraints = fs::read_to_string(&script)
        .unwrap()
        .lines()
        .filter(|line| !line.contains("{1000 2010 1600}"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\nset_property RT_RACK_U 1 [get_cells site/row/other/left2]\n\
           set_property RT_POSITION_MM {1000 2000 2100} [get_cells site/row/other]\n\
           set_property RT_ROTATION_DEG 180 [get_cells site/row/other]\n\
           set_property RT_ROW [get_cells site/row] [get_cells site/row/other]\n";
    fs::write(script, constraints).unwrap();
}

#[test]
fn ranked_routes_reassess_the_unrouted_cable_when_a_rack_start_moves_its_port() {
    check_ranked_reach_with_peers(false);
}

#[test]
fn ranked_routes_find_the_affected_cable_with_two_derived_ends() {
    check_ranked_reach_with_peers(true);
}

fn check_ranked_reach_with_peers(derived_peer: bool) {
    use fabric_engine::model_store;

    for objectives in [
        ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"],
        ["RT_PREFERRED_ROUTE", "RT_PREFERRED_RACK_U"],
    ] {
        let source = ranked_reach_fixture(&objectives);
        if derived_peer {
            put_reach_peer_in_an_opposite_rack(&source);
        }
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve(source.path()).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let candidates = &built.resolution.candidates;
        assert_eq!(candidates.len(), 8);
        assert_eq!(
            candidates
                .iter()
                .map(|row| row.feasible)
                .collect::<Vec<_>>(),
            [true, false, true, false, false, false, false, false]
        );
        assert_eq!(built.resolution.selected_placements[0].start_u, 1);
        assert_eq!(chosen(&built.resolution.selected_routes), [1, 0]);
        for ordinal in [4, 6] {
            let message = candidates[ordinal].rejection.as_deref().unwrap();
            assert!(message.contains("physical reach site/cable2: authored cable stock 115 mm is shorter than the 133.802878 mm minimum straight-line distance"), "{message}");
            assert!(
                message.contains(
                    "site/row/rack/left2/nic0 in rack site/row/rack {1000 2098.9 1500} mm"
                ),
                "{message}"
            );
            let other = if derived_peer {
                "site/row/other/left2/nic0 in rack site/row/other {1000 2010 1600} mm"
            } else {
                "site/cable2/b at authored position {1000 2010 1600} mm"
            };
            assert!(message.contains(other), "{message}");
        }
        for ordinal in [5, 7] {
            assert_eq!(
                candidates[ordinal].constraint_failure,
                candidates[ordinal - 4].constraint_failure
            );
            assert!(candidates[ordinal]
                .rejection
                .as_deref()
                .unwrap()
                .contains("physical route site/cable1"));
        }

        // The cable remains incident to the moved face, but both ends still
        // need enough geometry to support the physical assessment.
        let script = source.path().join("constraints.tcl");
        let authored = fs::read_to_string(&script).unwrap();
        let remote_position = if derived_peer {
            "{1000 2000 2100}"
        } else {
            "{1000 2010 1600}"
        };
        let missing = authored
            .lines()
            .filter(|line| {
                !line.contains(remote_position)
                    && !(derived_peer && line.contains("RT_ROTATION_DEG 180"))
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(authored, missing);
        fs::write(script, missing).unwrap();
        let error = resolve(source.path())
            .err()
            .expect("every moved face needs a complete checked cable");
        assert!(format!("{error:#}").contains("ranked rack route moving port site/row/rack/left2/nic0 is not a located, assessed direct cable end"), "{error:#}");
        source.close().unwrap();

        let fabric = built.fabric();
        let restored = built.stored;
        let fixed: fabric_engine::build::fixed_routes_terms::StoredRoutes = serde_json::from_value(
            restored.model.root_facts[fabric_engine::build::fixed_routes_terms::STORED_FACT]
                .clone(),
        )
        .unwrap();
        assert_eq!(fixed.assignments, fabric.cable_route_assignments);
        assert_eq!(
            fixed
                .assignments
                .iter()
                .map(|route| route.cable_id.as_str())
                .collect::<Vec<_>>(),
            CABLES
        );
        assert_eq!(
            fixed.pins.pins.contains_key("site/right2/uplink"),
            !derived_peer
        );
    }
}

fn scope_ranked_reach_frames(source: &tempfile::TempDir, selector: &str) {
    let script = source.path().join("constraints.tcl");
    let root = fs::read_to_string(&script)
        .unwrap()
        .lines()
        .filter(|line| {
            !(line.starts_with("set_property RT_POSITION_MM")
                || line.starts_with("set_property RT_ROTATION_DEG"))
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(
        script,
        root + &format!(
            "\nset_property RT_POSITION_MM {{1000 2000 1000}} [get_cells site/row]\n\
         current_block row_type {{\n\
           set_property RT_POSITION_MM {{0 0 0}} [get_cells rack]\n\
           set_property RT_POSITION_MM {{0 0 1100}} [get_cells other]\n\
           set_property RT_ROTATION_DEG 180 [{selector}]\n\
         }}\n",
        ),
    )
    .unwrap();
}

#[test]
fn ranked_physical_reach_replays_root_and_local_frames() {
    use fabric_engine::model_store;

    for (selector, _set) in [
        ("get_cells other", false),
        ("get_cells -glob {othe?}", true),
    ] {
        for objectives in [
            ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"],
            ["RT_PREFERRED_ROUTE", "RT_PREFERRED_RACK_U"],
        ] {
            let source = ranked_reach_fixture(&objectives);
            put_reach_peer_in_an_opposite_rack(&source);
            scope_ranked_reach_frames(&source, selector);
            let before = model_store::flat_expansions_on_this_thread();
            let built = resolve(source.path()).unwrap();
            source.close().unwrap();
            assert_eq!(model_store::flat_expansions_on_this_thread(), before);

            assert_eq!(built.resolution.selected_placements[0].start_u, 1);
            assert_eq!(chosen(&built.resolution.selected_routes), [1, 0]);
            let rejection = &built.resolution.candidates[4];
            assert!(rejection
                .rejection
                .as_deref()
                .unwrap()
                .contains("133.802878 mm"));
            let evidence =
                &rejection.constraint_failure.as_ref().unwrap().diagnostics[0].obligations;
            assert_eq!(
                evidence
                    .iter()
                    .map(|c| (c.target.as_str(), c.scope.as_deref(), c.property.as_str()))
                    .collect::<Vec<_>>(),
                [
                    ("site/row", None, "RT_POSITION_MM"),
                    ("site/row/other", Some("site/row"), "RT_POSITION_MM"),
                    ("site/row/other", Some("site/row"), "RT_ROTATION_DEG"),
                    ("site/row/other/left2", None, "RT_RACK_U"),
                    ("site/row/rack", Some("site/row"), "RT_POSITION_MM"),
                ]
            );
        }
    }
}

#[test]
fn fixed_route_choices_share_the_scoped_installed_stock_ranks() {
    use fabric_engine::{model_store, term_graph::producer_fact};

    let mut case = Case::new(&[0, 1], &[0, 1]);
    case.objectives = vec!["RT_PREFERRED_ROUTE"];
    case.preferences = [Some(vec![1, 0]), Some(vec![1, 0])];
    let independent = oracle(&case);
    let domains = "\
create_network_domain link0
set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left0/uplink] [get_pins site/right0/uplink]] [get_domains link0]
create_network_domain link1
set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left1/uplink] [get_pins site/right1/uplink]] [get_domains link1]
";
    let script = format!(
        "{domains}{}\ncurrent_block site {{\n\
         set_property RT_PREFERRED_CABLE_STOCK {{example.fiber1.v1 example.fiber0.v1}} [get_nets l0]\n\
         }}\n",
        case.script()
    );
    for (axes, stock_axis) in [
        (["RT_PREFERRED_CABLE_STOCK", "RT_PREFERRED_ROUTE"], 0),
        (["RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"], 1),
    ] {
        let source = project(&script, &axes, &case.specifications());
        let entry = source.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        let built_archive = model_store::physical::build_archive(
            &entry,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let rebuilt_dir = tempfile::tempdir().unwrap();
        let rebuilt_seal = model_store::physical::rebuild_matching(
            &entry,
            rebuilt_dir.path(),
            ConstraintMode::Strict,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(rebuilt_seal.model_id, built_archive.seal.model_id);
        assert_eq!(rebuilt_seal.sha256, built_archive.seal.sha256);
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let restored = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let resolution: ResolutionEvidence = serde_json::from_value(
            producer_fact(&restored, "resolution")
                .unwrap()
                .expect("resolution"),
        )
        .unwrap();
        let preference_assessments: Vec<fabric_engine::verilog_constraints::PreferenceAssessment> =
            serde_json::from_value(
                producer_fact(&restored, "preference_assessments")
                    .unwrap()
                    .expect("preference_assessments"),
            )
            .unwrap();
        assert_eq!(chosen(&resolution.selected_routes), [1, 0]);
        assert_eq!(resolution.candidates.len(), 4);
        assert_eq!(preference_assessments.len(), 1);
        let stock = &preference_assessments[0];
        assert_eq!(
            (&*stock.target, &*stock.cable, stock.rank),
            ("site/l0", "site/cable0", 1)
        );
        for (candidate, expected) in resolution.candidates.iter().zip(&independent) {
            assert_eq!(candidate.feasible, expected.feasible);
            assert_eq!(chosen(&candidate.routes), expected.routes);
            if expected.feasible {
                let mut ranks = expected.ranks.clone();
                ranks.insert(stock_axis, vec![1]);
                assert_eq!(candidate.objective_ranks.as_ref(), Some(&ranks));
            } else {
                assert!(candidate.constraint_failure.is_some());
                assert!(candidate.objective_ranks.is_none());
            }
        }
    }
}

#[test]
fn fixed_route_report_proof_is_tied_to_the_verified_sqlite_snapshot() {
    use fabric_engine::{build::fixed_routes_terms::STORED_FACT, model_store};
    use fabric_model::optical::ConstraintMode;

    let mut case = Case::new(&[0, 1], &[0, 1]);
    case.objectives = vec!["RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"];
    case.preferences = [Some(vec![1, 0]), Some(vec![1, 0])];
    let domains = "\
create_network_domain link0
set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left0/uplink] [get_pins site/right0/uplink]] [get_domains link0]
create_network_domain link1
set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left1/uplink] [get_pins site/right1/uplink]] [get_domains link1]
";
    let stock_pref = "\
current_block site {
  set_property RT_PREFERRED_CABLE_STOCK {example.fiber1.v1 example.fiber0.v1} [get_nets l0]
}
";
    let source = project(
        &format!("{domains}{}{stock_pref}", case.script()),
        &case.objectives,
        &case.specifications(),
    );
    let manifest = source.path().join("design.json");
    let input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();

    fs::write(&manifest, input.to_string()).unwrap();
    let archive = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &manifest,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    source.close().unwrap();

    let file = archive.path().join(model_store::MODEL_FILE);
    let db = model_store::physical::open_sealed(&file, &built.seal).unwrap();
    let stored = model_store::physical::load_primary(&db).unwrap();
    let saved = model_store::SavedReportModel::from_physical(std::sync::Arc::new(stored)).unwrap();
    assert!(saved.proves_fixed_route_fact(STORED_FACT));
    let classes = "fixed_route_assignment_classes";
    assert!(saved.proves_fixed_route_fact(classes));
    assert!(!saved.proves_fixed_route_fact("unrelated"));
    let original_classes = saved.stored().model.root_facts[classes].clone();

    let mut changed = saved.stored().as_ref().clone();
    changed.model.root_facts.get_mut(classes).unwrap()[0]["placements"] = json!(2);
    let altered =
        model_store::SavedReportModel::from_physical(std::sync::Arc::new(changed.clone())).unwrap();
    assert!(!altered.proves_fixed_route_fact(STORED_FACT));
    assert!(!altered.proves_fixed_route_fact(classes));

    let tampered = archive.path().join("tampered.sqlite");
    fs::write(&tampered, b"corrupted").unwrap();
    assert!(format!(
        "{:#}",
        model_store::physical::open_sealed(&tampered, &built.seal)
            .err()
            .unwrap()
    )
    .contains("system model integrity mismatch"));

    changed
        .model
        .root_facts
        .insert(classes.into(), original_classes);
    let resolution = changed.producer.get_mut("resolution").unwrap();
    let rank = &mut resolution["candidates"][0]["objective_ranks"][0][0];
    *rank = json!(9);
    let err = model_store::SavedReportModel::from_physical(std::sync::Arc::new(changed))
        .err()
        .unwrap();
    assert!(
        format!("{err:#}").contains("ranks differ from authored preferences"),
        "{err:#}"
    );
}

#[test]
fn ranked_module_pathways_keep_every_physical_candidate_and_saved_order() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;
    let source = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/ranked-fixed-pathways");
    for file in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(file), source.path().join(file)).unwrap();
    }
    let input = source.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&input).unwrap()).unwrap();
    manifest["objectives"] = json!(["RT_PREFERRED_ROUTE"]);
    fs::write(&input, manifest.to_string()).unwrap();
    let inherited = fs::read_to_string(fixture.join("constraints.tcl")).unwrap();
    let (scoped, mut root): (Vec<_>, Vec<_>) = inherited
        .lines()
        .take_while(|line| !line.starts_with("current_block site"))
        .partition(|line| {
            line.starts_with("set_property RT_REQUIRED_ROUTE ")
                || line.starts_with("set_property RT_PREFERRED_ROUTE ")
        });
    root.push("current_block site {");
    let script = format!(
        "{}\n{}\n}}\n",
        root.join("\n"),
        scoped.join("\n").replace("get_cells site/", "get_cells ")
    );
    fs::write(source.path().join("constraints.tcl"), script).unwrap();
    let independent = resolve(source.path()).unwrap();
    let candidates = &independent.resolution.candidates;
    assert_eq!(
        candidates
            .iter()
            .map(|choice| choice.objective_ranks.clone())
            .collect::<Vec<_>>(),
        [Some(vec![vec![1, 1]]), None, Some(vec![vec![0, 1]]), None]
    );
    assert_eq!(chosen(&independent.resolution.selected_routes), [1, 0]);
    for (candidate, feasible) in candidates.iter().zip([true, false, true, false]) {
        assert_eq!(candidate.feasible, feasible);
        if !feasible {
            assert!(candidate.constraint_failure.is_some());
            assert_eq!(candidate.rejection.as_deref(), Some("physical route site/cable1: authored cable stock is shorter than assigned route (6 m < 8 m)"));
        }
    }

    fs::write(&input, manifest.to_string()).unwrap();
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let built_archive =
        model_store::physical::build_archive(&input, out.path(), ConstraintMode::Strict, false)
            .unwrap_or_else(|error| panic!("{error:#}"));
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &input,
        replay_dir.path(),
        ConstraintMode::Strict,
        &built_archive.seal,
    )
    .unwrap();
    assert_eq!(replay_seal, built_archive.seal);
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let stored = model_store::physical::load_primary(&db).unwrap();
    assert!(stored.model.root_facts.contains_key("fixed_routes"));
    assert!(stored
        .model
        .root_facts
        .contains_key("fixed_route_assignment_classes"));
    assert_eq!(
        stored.producer["resolution"],
        serde_json::to_value(&independent.resolution).unwrap()
    );
}

#[test]
fn ranked_pathways_from_two_declaring_modules_keep_one_ordered_search() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    let source = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/ranked-fixed-pathways");
    for file in ["design.json", "devices.json"] {
        fs::copy(fixture.join(file), source.path().join(file)).unwrap();
    }
    let source_design = fs::read_to_string(fixture.join("design.v")).unwrap();
    let (primitives, _) = source_design
        .split_once("(* rt_spec = \"example.site.v1\" *)")
        .unwrap();
    let design = format!(
        r#"{primitives}
module right_path;
    wire l, r;
    server left1(.uplink(l)); server right1(.uplink(r));
    fiber1 cable(.a(l), .b(r));
endmodule
module left_path;
    wire l, r;
    server left0(.uplink(l)); server right0(.uplink(r));
    fiber0 cable(.a(l), .b(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
    left_path a();
    right_path b();
endmodule
module design; site site(); endmodule
"#
    );
    fs::write(source.path().join("design.v"), design).unwrap();
    let input = source.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&input).unwrap()).unwrap();
    manifest["objectives"] = json!(["RT_PREFERRED_ROUTE"]);
    fs::write(&input, manifest.to_string()).unwrap();
    let inherited = fs::read_to_string(fixture.join("constraints.tcl")).unwrap();
    let (mut root, mut left, mut right) = (Vec::new(), Vec::new(), Vec::new());
    for line in inherited
        .lines()
        .take_while(|line| !line.starts_with("current_block "))
    {
        if line.starts_with("set_property RT_REQUIRED_ROUTE ")
            || line.starts_with("set_property RT_PREFERRED_ROUTE ")
        {
            if line.contains("site/cable0") {
                left.push(line.replace("site/cable0", "cable"));
            } else {
                right.push(line.replace("site/cable1", "cable"));
            }
        } else {
            root.push(
                line.replace("site/left0", "site/a/left0")
                    .replace("site/right0", "site/a/right0")
                    .replace("site/cable0", "site/a/cable")
                    .replace("site/left1", "site/b/left1")
                    .replace("site/right1", "site/b/right1")
                    .replace("site/cable1", "site/b/cable"),
            );
        }
    }
    // Author b first. Each module declares its own cable with the same local name.
    let script = format!(
        "{}\ncurrent_block right_path {{\n{}\n}}\ncurrent_block left_path {{\n{}\n}}\n",
        root.join("\n"),
        right.join("\n"),
        left.join("\n")
    );
    fs::write(source.path().join("constraints.tcl"), script).unwrap();

    let independent = resolve(source.path()).unwrap();
    let candidates = &independent.resolution.candidates;
    assert_eq!(
        candidates
            .iter()
            .map(|choice| choice.objective_ranks.clone())
            .collect::<Vec<_>>(),
        [Some(vec![vec![1, 1]]), None, Some(vec![vec![0, 1]]), None]
    );
    for (candidate, feasible) in candidates.iter().zip([true, false, true, false]) {
        assert_eq!(candidate.feasible, feasible);
        if !feasible {
            assert!(candidate.constraint_failure.is_some());
            assert_eq!(candidate.rejection.as_deref(), Some("physical route site/b/cable: authored cable stock is shorter than assigned route (6 m < 8 m)"));
        }
    }
    assert_eq!(
        independent
            .resolution
            .selected_routes
            .iter()
            .map(|route| (route.target.as_str(), route.segments.clone()))
            .collect::<Vec<_>>(),
        [("site/a/cable", route(0, 1)), ("site/b/cable", route(1, 0))]
    );

    fs::write(&input, manifest.to_string()).unwrap();
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let built_archive =
        model_store::physical::build_archive(&input, out.path(), ConstraintMode::Strict, false)
            .unwrap_or_else(|error| panic!("{error:#}"));
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &input,
        replay_dir.path(),
        ConstraintMode::Strict,
        &built_archive.seal,
    )
    .unwrap();
    assert_eq!(replay_seal, built_archive.seal);
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    source.close().unwrap();

    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let stored = model_store::physical::load_primary(&db).unwrap();
    assert!(stored.model.root_facts.contains_key("fixed_routes"));
    assert!(stored
        .model
        .root_facts
        .contains_key("fixed_route_assignment_classes"));
    assert_eq!(
        stored.producer["resolution"],
        serde_json::to_value(&independent.resolution).unwrap()
    );
}

#[test]
fn coupled_parameterized_set_and_large_repeated_route_searches_work_without_flat_expansion() {
    use fabric_engine::model_store;

    // 1. Multi-value parameter_domains + route, and Device + Route coupled product.
    for with_device in [false, true] {
        let mut case = Case::new(&[0, 1], &[0]);
        case.preferences = [Some(vec![1, 0]), None];
        let mut specs = case.specifications();
        let mut srv_b = specs["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        srv_b["id"] = json!("example.server-alt.v1");
        specs["components"].as_array_mut().unwrap().push(srv_b);
        let dir = project(
            &if with_device {
                format!(
                    "{}\nset_property RT_ALLOWED_DEVICES {{example.server.v1 example.server-alt.v1}} [get_cells site/sw/left0]\n\
                     set_property RT_PREFERRED_DEVICE {{example.server-alt.v1 example.server.v1}} [get_cells site/sw/left0]\n",
                    case.script().replace("site/left0/uplink", "site/sw/left0/uplink")
                )
            } else {
                case.script()
            },
            if with_device {
                &["RT_PREFERRED_DEVICE", "RT_PREFERRED_ROUTE"]
            } else {
                &["RT_PREFERRED_ROUTE"]
            },
            &specs,
        );
        let hdl_path = dir.path().join("design.v");
        let base_hdl = fs::read_to_string(&hdl_path).unwrap();
        let hdl = if with_device {
            base_hdl
                .replace(
                    "module design; site site(); endmodule",
                    "(* blackbox, rt_spec = \"example.server-alt.v1\" *) module server_alt(inout wire uplink); endmodule\n\
                     module design #(parameter DEV=0); site #(.DEV(DEV)) site(); endmodule",
                )
                .replace(
                    "(* rt_spec = \"example.site.v1\" *) module site;",
                    "(* rt_spec = \"example.site.v1\" *) module site #(parameter DEV=0);",
                )
                .replace(
                    "server left0(.uplink(l0));",
                    "if (DEV==0) begin : sw server left0(.uplink(l0)); end else begin : sw server_alt left0(.uplink(l0)); end",
                )
        } else {
            base_hdl.replace(
                "module design; site site(); endmodule",
                "module design #(parameter EXTRA=1); site site(); endmodule",
            )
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
        let built = resolve(dir.path()).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        assert_eq!(built.resolution.candidates.len(), 4);
        assert_eq!(chosen(&built.resolution.selected_routes), [1, 0]);
        if with_device {
            assert_eq!(
                built.resolution.selected["DEV"],
                fabric_verilog::project::ParameterValue::Integer(1)
            );
        }
    }

    // 2. Block-scoped ClauseTarget::Set + RT_ROUTE_SEGMENTS alongside RT_REQUIRED_ROUTE.
    {
        let case = Case::new(&[0, 1], &[0, 1]);
        let mut specs = case.specifications();
        for c in specs["components"].as_array_mut().unwrap() {
            if c["id"] == "example.fiber0.v1" || c["id"] == "example.fiber1.v1" {
                c["facts"]["length"]["value"]["literal"] = json!(9000);
            }
        }
        let dir = project(
            &format!(
                "{POSITIONS}\n\
                 current_block site {{\n\
                   set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells -glob {{cable0*}}]\n\
                   set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells -glob {{cable0*}}]\n\
                   set_property RT_ROUTE_SEGMENTS {{a1x a1y}} [get_cells cable1]\n\
                 }}\n"
            ),
            &["RT_PREFERRED_ROUTE"],
            &specs,
        );
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve(dir.path()).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        assert_eq!(built.resolution.candidates.len(), 2);
        assert_eq!(built.resolution.selected_routes.len(), 1);
        assert_eq!(built.resolution.selected_routes[0].segments, route(0, 1));
        let fabric = built.fabric();
        let c1 = fabric
            .cable_route_assignments
            .iter()
            .find(|a| a.cable_id == "site/cable1")
            .expect("cable1 fixed route");
        assert_eq!(c1.pathway_segments, route(1, 0));
    }

    // 3. Large repeated-parent route scope (N = 1024 >= 1000) proving select_terms variant folding
    //    succeeds without cardinality overflow and with zero flat expansions.
    {
        let case = Case::new(&[0, 1], &[0]);
        let mut specs = case.specifications();
        for c in specs["components"].as_array_mut().unwrap() {
            if c["id"] == "example.fiber0.v1" {
                c["facts"]["length"]["value"]["literal"] = json!(9000);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber0.v1" *) module fiber0(inout wire a, b); endmodule
module bay;
  wire l0, r0;
  server left0(.uplink(l0));
  server right0(.uplink(r0));
  fiber0 cable0(.a(l0), .b(r0));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  genvar i;
  generate for (i = 0; i < 1024; i = i + 1) begin : bays bay b(); end endgenerate
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block bay {\n\
               set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins left0/uplink]\n\
               set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins right0/uplink]\n\
               set_property RT_ROUTE_POLICY fixed [get_cells cable0]\n\
               set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells cable0]\n\
               set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells cable0]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_ROUTE"]
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve(dir.path()).unwrap();
        let res = &built.resolution;
        assert!(!res.selected_routes.is_empty());
        assert!(res
            .selected_routes
            .iter()
            .all(|r| r.segments == route(0, 1)));
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn r3_defect_3_multi_target_root_set_fixed_routes_match_flat_parity_and_controls_stay_green() {
    use fabric_engine::model_store;
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};

    let make_lane_project = |lanes: usize, tcl: &str, objectives: &[&str]| {
        let mut specs = Case::new(&[0, 1], &[0]).specifications();
        for c in specs["components"].as_array_mut().unwrap() {
            if c["id"] == "example.fiber0.v1" {
                c["facts"]["length"]["value"]["literal"] = json!(9000);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        let hdl = format!(
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber0.v1" *) module fiber0(inout wire a, b); endmodule
module lane;
  wire l0, r0;
  server left0(.uplink(l0));
  server right0(.uplink(r0));
  fiber0 link0(.a(l0), .b(r0));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  genvar i;
  generate for (i = 0; i < {lanes}; i = i + 1) begin : lanes
    lane item();
  end endgenerate
endmodule
module design; site site(); endmodule
"#
        );
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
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
        dir
    };

    let assert_singleton_failure = |err: &anyhow::Error, prop: &str| {
        let rendered = format!("{err:#}");
        assert!(
            rendered.contains(&format!("property {prop} requires exactly one target")),
            "unexpected error for {prop}: {rendered}"
        );
        assert!(
            !rendered.contains("while lowering candidate route choice 0"),
            "error should not wrap candidate route choice 0: {rendered}"
        );
        let failure = err
            .chain()
            .find_map(|e| e.downcast_ref::<ConstraintFailure>())
            .unwrap_or_else(|| panic!("expected ConstraintFailure for {prop}, got: {rendered}"));
        assert_eq!(failure.class, ConstraintFailureClass::InvalidConstraint);
    };

    // 1. N = 4 Challenger R2 reproducer: scoped positions + policy, root ClauseTarget::Set on RT_REQUIRED_ROUTE.
    {
        let tcl = "current_block lane {\n\
                     set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins left0/uplink]\n\
                     set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins right0/uplink]\n\
                     set_property RT_ROUTE_POLICY fixed [get_cells link0]\n\
                   }\n\
                   set_property RT_REQUIRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells -glob {site/lanes*/item/link0}]\n";
        let dir = make_lane_project(4, tcl, &[]);
        let term_err = resolve(dir.path()).unwrap_err();
        assert_singleton_failure(&term_err, "RT_REQUIRED_ROUTE");
    }

    // 2. N = 1024 Challenger R2 reproducer: root ClauseTarget::Set on both RT_ROUTE_POLICY and RT_REQUIRED_ROUTE.
    {
        let tcl = "current_block lane {\n\
                     set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins left0/uplink]\n\
                     set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins right0/uplink]\n\
                   }\n\
                   set_property RT_ROUTE_POLICY fixed [get_cells -glob {site/lanes*/item/link0}]\n\
                   set_property RT_REQUIRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells -glob {site/lanes*/item/link0}]\n";
        let dir = make_lane_project(1024, tcl, &[]);
        let term_err = resolve(dir.path()).unwrap_err();
        assert_singleton_failure(&term_err, "RT_ROUTE_POLICY");
        assert!(!format!("{term_err:#}").contains("unknown authored connector positions"));
    }

    // 3. All 5 fixed-route properties with root ClauseTarget::Set at N = 4 fail with InvalidConstraint.
    let five_cases: [(&str, &str, &[&str]); 5] = [
        (
            "RT_CONNECTOR_POSITION_MM",
            "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins -glob {site/lanes*/item/left0/uplink}]\n",
            &[],
        ),
        (
            "RT_ROUTE_POLICY",
            "set_property RT_ROUTE_POLICY fixed [get_cells -glob {site/lanes*/item/link0}]\n",
            &[],
        ),
        (
            "RT_ROUTE_SEGMENTS",
            "set_property RT_ROUTE_SEGMENTS {a0x a0y} [get_cells -glob {site/lanes*/item/link0}]\n",
            &[],
        ),
        (
            "RT_REQUIRED_ROUTE",
            "set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells -glob {site/lanes*/item/link0}]\n",
            &[],
        ),
        (
            "RT_PREFERRED_ROUTE",
            "set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells -glob {site/lanes*/item/link0}]\n",
            &["RT_PREFERRED_ROUTE"],
        ),
    ];
    for (prop, tcl, objectives) in five_cases {
        let dir = make_lane_project(4, tcl, objectives);
        let term_err = resolve(dir.path()).unwrap_err();
        assert_singleton_failure(&term_err, prop);
    }

    // 4. Control cases:
    //    (a) N = 1 root -glob (single target -> O record, succeeds with 0 flat expansions),
    //    (b) N = 1024 current_block lane -glob (bquery SO record, succeeds with 0 flat expansions).
    {
        let tcl = "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins -glob {site/lanes*/item/left0/uplink}]\n\
                   set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins -glob {site/lanes*/item/right0/uplink}]\n\
                   set_property RT_ROUTE_POLICY fixed [get_cells -glob {site/lanes*/item/link0}]\n\
                   set_property RT_REQUIRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells -glob {site/lanes*/item/link0}]\n\
                   set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells -glob {site/lanes*/item/link0}]\n";
        let dir = make_lane_project(1, tcl, &["RT_PREFERRED_ROUTE"]);
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve(dir.path()).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        assert_eq!(built.resolution.selected_routes[0].segments, route(0, 1));
    }
    {
        let tcl = "current_block lane {\n\
                     set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins -glob {left0/uplink}]\n\
                     set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins -glob {right0/uplink}]\n\
                     set_property RT_ROUTE_POLICY fixed [get_cells -glob {link*}]\n\
                     set_property RT_REQUIRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells -glob {link*}]\n\
                     set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells -glob {link*}]\n\
                   }\n";
        let dir = make_lane_project(1024, tcl, &["RT_PREFERRED_ROUTE"]);
        let before = model_store::flat_expansions_on_this_thread();
        let built = resolve(dir.path()).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        assert_eq!(built.resolution.selected_routes[0].segments, route(0, 1));
    }
}

#[test]
fn r4_defect_1_scoped_and_folded_rack_and_route_strict_warn_and_tamper() {
    use fabric_engine::model_store;

    let make_specs = |warn_optical: bool| {
        let source = json!({"title":"Configured fixture","reference":"fixture","revision":"1"});
        let max_loss = if warn_optical { 1000 } else { 10000 };
        json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "fx.rack.v1",
                    "revision": "1",
                    "kind": "rack",
                    "source": source,
                    "modes": [],
                    "facts": {"rack_units": {"value": {"literal": 10}, "unit": "rack_units"}}
                },
                {
                    "id": "fx.server.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": source,
                    "interfaces": {
                        "uplink": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["u"]}}
                    },
                    "terminals": [
                        {"id":"u","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"}
                    ],
                    "modes": [
                        {
                            "id":"eth100","protocol":"ethernet",
                            "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                            "max_channel_insertion_loss":{"value":{"literal":max_loss},"unit":"millidecibels"}
                        }
                    ],
                    "facts": {"rack_units": {"value": {"literal": 2}, "unit": "rack_units"}}
                },
                {
                    "id": "fx.fiber.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": source,
                    "interfaces": {
                        "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                        "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}
                    },
                    "terminals": [
                        {"id":"a","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
                        {"id":"b","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
                    ],
                    "cable": {
                        "medium": "fiber",
                        "positions": {"literal": 2},
                        "attenuation": {"value": {"literal": 500000}, "unit": "millidecibels_per_kilometer"}
                    },
                    "modes": [
                        {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}}
                    ],
                    "facts": {"length": {"value": {"literal": 10000}, "unit": "millimeters"}}
                },
                {
                    "id": "fx.site.v1",
                    "revision": "1",
                    "kind": "datacenter",
                    "source": source,
                    "modes": [],
                    "physical_context": {
                        "facility": {"units": "m", "rooms": [{"id": "room", "bounds": {"min": [0,0,0], "max": [20,5,20]}}]},
                        "pathways": [
                            {
                                "id": "p_a", "name": "A", "room": "room",
                                "segments": [
                                    {"id":"a0x","from":"x","to":"y","polyline":[[1,2,1],[3,2,1]]},
                                    {"id":"a0y","from":"y","to":"z","polyline":[[3,2,1],[5,2,1]]}
                                ]
                            },
                            {
                                "id": "p_b", "name": "B", "room": "room",
                                "segments": [
                                    {"id":"b0x","from":"x","to":"m1","polyline":[[1,2,1],[1,4,1]]},
                                    {"id":"b0y","from":"m1","to":"m2","polyline":[[1,4,1],[5,4,1]]},
                                    {"id":"b0z","from":"m2","to":"z","polyline":[[5,4,1],[5,2,1]]}
                                ]
                            }
                        ],
                        "route_policies": [{"id": "fixed", "objective": "manual"}]
                    }
                }
            ]
        })
    };

    let make_design = |n: usize,
                       overlap_first_start: bool,
                       with_route_segments: bool,
                       warn_optical: bool| {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(warn_optical).to_string(),
        )
        .unwrap();
        let design_v = format!(
            r#"
(* blackbox, rt_spec = "fx.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  wire l, r;
  server left0(.uplink(l));
  server right0(.uplink(r));
  fiber c0(.a(l), .b(r));
endmodule
(* rt_spec = "fx.site.v1" *) module site;
  genvar i;
  generate for (i = 0; i < {n}; i = i + 1) begin : r
    rack_mod item();
  end endgenerate
endmodule
module design; site site(); endmodule
"#
        );
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        let allowed_u = if overlap_first_start {
            "{5 7}"
        } else {
            "{1 3}"
        };
        let pref_u = if overlap_first_start {
            "{5 7}"
        } else {
            "{3 1}"
        };
        let seg_line = if with_route_segments {
            "set_property RT_ROUTE_SEGMENTS {a0x a0y} [get_cells c0]\n"
        } else {
            ""
        };
        let req_routes = if with_route_segments {
            "{{a0x a0y} {b0x b0y b0z}}"
        } else {
            "{{a0x a0y} {b0x b0y b0z}}"
        };
        let tcl = format!(
                "current_block rack_mod {{\n\
               create_network_domain link\n\
               set_property RT_REACHABILITY_TERMINALS [concat [get_pins left0/uplink] [get_pins right0/uplink]] [get_domains link]\n\
               set_property RT_ALLOWED_RACK_U {allowed_u} [get_cells left0]\n\
               set_property RT_PREFERRED_RACK_U {pref_u} [get_cells left0]\n\
               set_property RT_RACK_U 5 [get_cells right0]\n\
               set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins left0/uplink]\n\
               set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins right0/uplink]\n\
               set_property RT_ROUTE_POLICY fixed [get_cells c0]\n\
               set_property RT_REQUIRED_ROUTE {req_routes} [get_cells c0]\n\
               set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells c0]\n\
               {seg_line}\
             }}\n"
            );
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"]
            })
            .to_string(),
        )
        .unwrap();
        dir
    };

    for (n, overlap, segs, mode, warn_opt) in [
        (4usize, false, false, ConstraintMode::Strict, false),
        (4usize, false, true, ConstraintMode::Strict, false),
        (4usize, true, false, ConstraintMode::Strict, false),
        (4usize, false, false, ConstraintMode::Warn, true),
        (1024usize, false, false, ConstraintMode::Strict, false),
        (1024usize, false, true, ConstraintMode::Strict, false),
        (1024usize, true, false, ConstraintMode::Strict, false),
        (1024usize, false, false, ConstraintMode::Warn, true),
    ] {
        let dir = make_design(n, overlap, segs, warn_opt);
        let entry = dir.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let hold = tempfile::tempdir().unwrap();
        let built_archive =
            model_store::physical::build_archive(&entry, hold.path(), mode, false).unwrap_or_else(
                |e| {
                    panic!(
                        "physical build failed for N={n} overlap={overlap} segs={segs} mode={mode:?}: {e:#}"
                    )
                },
            );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        let (_, db) = model_store::physical::open_archive(hold.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        let b_res = &stored.producer["resolution"];
        let expected_u = if overlap { 7 } else { 3 };
        let expected_seg = if segs { route(0, 0) } else { route(0, 1) };
        assert_eq!(
            b_res["selected_placements"][0]["start_u"],
            json!(expected_u)
        );
        assert_eq!(b_res["selected_routes"][0]["segments"], json!(expected_seg));
        if n == 4 && overlap {
            assert_eq!(b_res["candidates"].as_array().unwrap().len(), 31);
        }
        let replayed = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &entry,
            replayed.path(),
            mode,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(replay_seal, built_archive.seal);
    }
}
