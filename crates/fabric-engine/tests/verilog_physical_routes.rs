#![cfg(feature = "verilog")]
use serde_json::{json, Value};
use std::{fs, path::Path};

const POSITIONS: &str = "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/left/uplink]\nset_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/right/uplink]\n";
const ASSIGNMENT: &str = "set_property RT_ROUTE_POLICY fixed [get_cells site/cable]\nset_property RT_ROUTE_SEGMENTS {first second} [get_cells site/cable]\n";
fn project(script: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("design.v");
    let design = fs::read_to_string(&path).unwrap().replace(
        "module design;",
        "(* rt_spec = \"example.site.v1\" *) module site;",
    );
    fs::write(
        path,
        format!("{design}\nmodule design; site site(); endmodule\n"),
    )
    .unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specs["components"][1]["facts"]["length"]["value"]["literal"] = json!(6000);
    specs["components"].as_array_mut().unwrap().push(json!({
        "id":"example.site.v1","revision":"1","kind":"datacenter",
        "source":{"title":"Explicit configured geometry","reference":"fixture","revision":"1"},
        "physical_context":{
            "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},
            "pathways":[{"id":"tray","name":"Tray","room":"room","segments":[
                {"id":"first","from":"left","to":"corner","polyline":[[1,2,1],[3,2,1]]},
                {"id":"second","from":"corner","to":"right","polyline":[[3,2,1],[5,2,1]]}]}],
            "route_policies":[{"id":"fixed","objective":"manual"}]
        }
    }));
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}
fn change_spec(dir: &Path, edit: impl FnOnce(&mut Value)) {
    let path = dir.join("devices.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
}
#[test]
fn native_fixed_route_preserves_authored_context_and_rejects_source_free_forgery() {
    // Independent ordinary native control before the newly required behavior.
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct/design.v");
    assert!(crate::phys::build(&source).is_ok());
    let dir = project(&format!("{POSITIONS}{ASSIGNMENT}"));
    let compiled = crate::phys::build(&dir.path().join("design.v"))
        .expect("explicit native fixed route must compile");
    let fabric = serde_json::to_value(&compiled.fabric).unwrap();
    assert_eq!(
        fabric["cable_route_assignments"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        fabric["cable_route_assignments"][0]["cable_id"],
        "site/cable"
    );
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    let view = serde_json::to_value(view).unwrap();
    assert_eq!(view["cable_routes"][0]["length_m"], 4.0);
    assert_eq!(view["cable_routes"][0]["status"], "valid");
    drop(dir);
    let (_stored, reopened) = compiled.reopen().unwrap();
    assert_eq!(reopened.fabric.facility, compiled.fabric.facility);
    compiled.assert_round_trip();

    for mutation in ["geometry", "assignment", "position", "clause"] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(
                copy.path().join(fabric_engine::model_store::MODEL_FILE),
            )
            .unwrap();
            let changed = match mutation {
                "geometry" => db
                    .execute(
                        "UPDATE component_specification SET value = replace(value, '[10.0,4.0,10.0]', '[11.0,4.0,10.0]') WHERE value LIKE '%[10.0,4.0,10.0]%'",
                        [],
                    )
                    .unwrap(),
                "assignment" => db
                    .execute(
                        "UPDATE authored_clause SET value = '[\"second\",\"first\"]' WHERE rule = 'RT_ROUTE_SEGMENTS'",
                        [],
                    )
                    .unwrap(),
                "position" => db
                    .execute(
                        "UPDATE authored_clause SET value = '{\"x\":2000,\"y\":2000,\"z\":1000}' WHERE rule = 'RT_CONNECTOR_POSITION_MM' AND target = 'site/left/uplink'",
                        [],
                    )
                    .unwrap(),
                "clause" => db
                    .execute(
                        "DELETE FROM authored_clause WHERE rule = 'RT_ROUTE_POLICY'",
                        [],
                    )
                    .unwrap(),
                _ => unreachable!(),
            };
            assert!(changed > 0);
        }
        assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
        crate::phys::reseal(copy.path());
        assert!(
            crate::phys::reopen_archive(copy.path()).is_err(),
            "{mutation}"
        );
    }
}
#[test]
fn fixed_route_known_contradictions_and_missing_facts_have_distinct_outcomes() {
    let unassigned = project("");
    let compiled = crate::phys::build(&unassigned.path().join("design.v")).unwrap();
    assert!(
        serde_json::to_value(&compiled.fabric).unwrap()["cable_route_assignments"]
            .as_array()
            .is_none_or(|a| a.is_empty())
    );
    assert!(compiled
        .fabric
        .connectors
        .iter()
        .all(|c| c.position.is_none()));
    let missing = project(ASSIGNMENT);
    let error = match crate::phys::build(&missing.path().join("design.v")) {
        Ok(_) => panic!("missing connector positions must reject"),
        Err(error) => error,
    };
    let failure = error
        .downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
        .expect("unknown geometry must be incomplete facts, not infeasible");
    assert_eq!(
        failure.class,
        fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts
    );
    for short in [false, true] {
        let dir = project(&format!("{POSITIONS}{ASSIGNMENT}"));
        change_spec(dir.path(), |specs| {
            if short {
                specs["components"][1]["facts"]["length"]["value"]["literal"] = json!(3000);
            } else {
                specs["components"][2]["physical_context"]["pathways"][0]["segments"][0]
                    ["blocked"] = json!(true);
            }
        });
        let error = match crate::phys::build(&dir.path().join("design.v")) {
            Ok(_) => panic!("short or blocked route must reject"),
            Err(error) => error,
        };
        assert!(
            error
                .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
                .is_some(),
            "known contradiction: {error:#}"
        );
    }
}
#[test]
fn fixed_route_requires_exact_target_kinds_and_companion_clauses() {
    let control = project(&format!("{POSITIONS}{ASSIGNMENT}"));
    crate::phys::build(&control.path().join("design.v")).unwrap();
    for script in [
        "set_property RT_ROUTE_POLICY fixed [get_cells site/left]",
        "set_property RT_ROUTE_POLICY fixed [get_cells site/cable]",
        "set_property RT_ROUTE_SEGMENTS {first second} [get_cells site/cable]",
        "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_cells site/left]",
    ] {
        let dir = project(script);
        assert!(
            crate::phys::build(&dir.path().join("design.v")).is_err(),
            "{script}"
        );
    }
}
/// RT-ARCH-754, RT-ARCH-796: `manual` routes are inspected and
/// `shortest_valid` routes are selected or checked; the capacity-aware
/// objectives are not implemented, so naming one is an input error naming the
/// policy and the cable, not missing facts that abort the search.
#[test]
fn route_policy_with_unimplemented_objective_is_an_input_error() {
    let dir = project(&format!("{POSITIONS}{ASSIGNMENT}"));
    change_spec(dir.path(), |specs| {
        specs["components"][2]["physical_context"]["route_policies"][0]["objective"] =
            json!("lowest_load");
    });
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("lowest_load must reject"),
        Err(error) => error,
    };
    assert!(
        error
            .downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
            .is_none(),
        "an input error, not incomplete facts: {error:#}"
    );
    assert!(
        !matches!(
            error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
            Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(_))
        ),
        "an input error, not infeasibility: {error:#}"
    );
    let message = format!("{error:#}");
    for needle in [
        "RT_ROUTE_POLICY fixed",
        "site/cable",
        "\"lowest_load\" is not implemented",
        "\"shortest_valid\"",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}

/// Adds a 6 m detour from `left` to `right` beside the 4 m direct run.
fn with_detour(dir: &Path, objective: Option<&str>) {
    change_spec(dir, |specs| {
        let context = &mut specs["components"][2]["physical_context"];
        context["pathways"][0]["segments"]
            .as_array_mut()
            .unwrap()
            .extend([
                json!({"id":"up","from":"left","to":"high","polyline":[[1,2,1],[1,3,1]]}),
                json!({"id":"over","from":"high","to":"right","polyline":[[1,3,1],[5,3,1],[5,2,1]]}),
            ]);
        let policy = &mut context["route_policies"][0];
        match objective {
            None => {
                policy.as_object_mut().unwrap().remove("objective");
            }
            Some(objective) => policy["objective"] = json!(objective),
        }
    });
}

/// RT-ARCH-796: a `shortest_valid` policy without segments selects the
/// shortest valid pathway route, and reopening re-derives the same choice.
/// The default objective is `shortest_valid`.
#[test]
fn shortest_valid_policy_selects_the_shortest_route_and_reopens() {
    let policy = "set_property RT_ROUTE_POLICY fixed [get_cells site/cable]\n";
    for objective in [None, Some("shortest_valid")] {
        let dir = project(&format!("{POSITIONS}{policy}"));
        with_detour(dir.path(), objective);
        let compiled = crate::phys::build(&dir.path().join("design.v"))
            .unwrap_or_else(|error| panic!("{objective:?}: {error:#}"));
        assert_eq!(
            compiled.fabric.cable_route_assignments[0].pathway_segments,
            ["first", "second"]
        );
        let view =
            fabric_engine::materialization::materialize(&compiled.fabric, Default::default())
                .unwrap();
        let view = serde_json::to_value(view).unwrap();
        assert_eq!(view["cable_routes"][0]["length_m"], 4.0);
        assert_eq!(view["cable_routes"][0]["status"], "valid");
        compiled.assert_round_trip();
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(
                copy.path().join(fabric_engine::model_store::MODEL_FILE),
            )
            .unwrap();
            let changed = db
                .execute(
                    "UPDATE design_fact SET value = replace(value, '\"first\",\"second\"', '\"up\",\"over\"') WHERE name LIKE 'fixed_route%' AND value LIKE '%first%'",
                    [],
                )
                .unwrap();
            assert!(changed > 0);
        }
        assert!(
            fabric_engine::model_store::physical::open_archive(copy.path()).is_err(),
            "a forged longer route reopens"
        );
    }
    // Blocking the direct run leaves the detour as the shortest valid route.
    let dir = project(&format!("{POSITIONS}{policy}"));
    with_detour(dir.path(), Some("shortest_valid"));
    change_spec(dir.path(), |specs| {
        specs["components"][2]["physical_context"]["pathways"][0]["segments"][1]["blocked"] =
            json!(true);
    });
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(
        compiled.fabric.cable_route_assignments[0].pathway_segments,
        ["up", "over"]
    );
}

/// RT-ARCH-796: the route the harness gets from the pathway router is the
/// route lowering selected: same segments, same length, for each fixture.
#[test]
fn the_pathway_router_returns_the_route_lowering_selected() {
    use fabric_engine::pathway_router::PathwayRouter;
    use fabric_route::{run_harness, FileIdentity, HarnessOutcome, LinkObligation, RouterSettings};
    let policy = "set_property RT_ROUTE_POLICY fixed [get_cells site/cable]\n";
    for (objective, block_direct) in [
        (None, false),
        (Some("shortest_valid"), false),
        (Some("shortest_valid"), true),
    ] {
        let dir = project(&format!("{POSITIONS}{policy}"));
        with_detour(dir.path(), objective);
        if block_direct {
            change_spec(dir.path(), |specs| {
                specs["components"][2]["physical_context"]["pathways"][0]["segments"][1]
                    ["blocked"] = json!(true);
            });
        }
        let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
        let selected = &compiled.fabric.cable_route_assignments[0];
        let view =
            fabric_engine::materialization::materialize(&compiled.fabric, Default::default())
                .unwrap();
        let view = serde_json::to_value(view).unwrap();
        let board = dir.path().join("snapshot.json");
        fs::write(&board, serde_json::to_vec_pretty(&compiled.fabric).unwrap()).unwrap();
        let job = fabric_route::RouteJob {
            format: fabric_route::contract::JOB_FORMAT.into(),
            board: FileIdentity {
                path: board.display().to_string(),
                sha256: fabric_route::router::sha256_file(&board).unwrap(),
            },
            links: vec![LinkObligation {
                id: selected.cable_id.clone(),
                nets: vec![selected.cable_id.clone()],
                length_budget: None,
                matched_group: None,
                pathway_limits: vec![],
            }],
            matched_groups: vec![],
        };
        let report = run_harness(
            &PathwayRouter::new(&selected.policy),
            &job,
            &board,
            &dir.path().join("route"),
            &[RouterSettings::default()],
        )
        .unwrap();
        assert!(
            matches!(report.outcome, HarnessOutcome::Passed { .. }),
            "{objective:?}"
        );
        let net = report.attempts[0]
            .result
            .as_ref()
            .unwrap()
            .net(&selected.cable_id)
            .unwrap();
        assert_eq!(
            net.pathway_segments, selected.pathway_segments,
            "{objective:?}"
        );
        let metres = view["cable_routes"][0]["length_m"].as_f64().unwrap();
        assert_eq!(
            net.routed_length.0,
            (metres * 1e9).round() as u64,
            "{objective:?}"
        );
    }
}

/// RT-ARCH-796: an explicit route under `shortest_valid` must be a shortest
/// one, and no admissible route is a known contradiction, not a guess.
#[test]
fn shortest_valid_rejects_a_longer_explicit_route_and_reports_no_route() {
    let detour = "set_property RT_ROUTE_POLICY fixed [get_cells site/cable]\nset_property RT_ROUTE_SEGMENTS {up over} [get_cells site/cable]\n";
    let dir = project(&format!("{POSITIONS}{detour}"));
    with_detour(dir.path(), Some("shortest_valid"));
    let message = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("longer explicit route under shortest_valid must reject"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        message.contains("assigned route of 6 m is longer than the shortest valid route of 4 m"),
        "{message}"
    );
    let dir = project(&format!(
        "{POSITIONS}set_property RT_ROUTE_POLICY fixed [get_cells site/cable]\n"
    ));
    change_spec(dir.path(), |specs| {
        specs["components"][2]["physical_context"]["route_policies"][0]["objective"] =
            json!("shortest_valid");
        specs["components"][2]["physical_context"]["pathways"][0]["segments"][0]["blocked"] =
            json!(true);
    });
    let message = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("blocked pathway with no route must reject"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        message.contains("found no valid pathway route between the authored connector positions"),
        "{message}"
    );
}

/// RT-ARCH-754: a route policy's authored `service_allowance_mm` is added to
/// the route length before it is compared with the cable stock. The default
/// allowance is zero, so an exact fit stays feasible.
#[test]
fn route_policy_service_allowance_is_added_to_the_route_before_the_stock_check() {
    let script = format!("{POSITIONS}{ASSIGNMENT}");
    let build = |stock: u64, allowance: Option<u64>| {
        let dir = project(&script);
        change_spec(dir.path(), |specs| {
            specs["components"][1]["facts"]["length"]["value"]["literal"] = json!(stock);
            if let Some(allowance) = allowance {
                specs["components"][2]["physical_context"]["route_policies"][0]
                    ["service_allowance_mm"] = json!(allowance);
            }
        });
        let compiled = crate::phys::build(&dir.path().join("design.v"));
        (dir, compiled)
    };
    // The route is exactly 4000 mm.
    assert!(
        build(4000, None).1.is_ok(),
        "zero allowance is an exact fit"
    );
    assert!(build(4000, Some(0)).1.is_ok());
    assert!(
        build(4050, Some(50)).1.is_ok(),
        "stock covers route plus allowance"
    );
    let (_, short) = build(4049, Some(50));
    let error = match short {
        Ok(_) => panic!("4049 mm stock must not cover 4000 mm + 50 mm allowance"),
        Err(error) => error,
    };
    assert!(
        error
            .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
            .is_some(),
        "{error:#}"
    );
    assert!(format!("{error:#}").contains("allowance"), "{error:#}");
    let (_, without) = build(4049, None);
    assert!(
        without.is_ok(),
        "the same stock passes without an allowance"
    );
    // The allowance persists and reopens.
    let (_, ok) = build(4050, Some(50));
    let ok = ok.unwrap();
    assert_eq!(ok.fabric.route_policies[0].service_allowance_mm, 50);
    let (_stored, reopened) = ok.reopen().unwrap();
    assert_eq!(reopened.fabric.route_policies[0].service_allowance_mm, 50);
    ok.assert_round_trip();
    // A tampered specification allowance fails open_archive and load_primary.
    let copy = ok.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let changed = db
            .execute(
                "UPDATE component_specification SET value = replace(value, '\"service_allowance_mm\":50', '\"service_allowance_mm\":51')",
                [],
            )
            .unwrap();
        assert!(changed > 0);
    }
    assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());
    // Malformed allowances are rejected when the specification is read.
    for bad in [json!(-1), json!(1.5), json!("50")] {
        let dir = project(&script);
        change_spec(dir.path(), |specs| {
            specs["components"][2]["physical_context"]["route_policies"][0]
                ["service_allowance_mm"] = bad.clone();
        });
        assert!(
            crate::phys::build(&dir.path().join("design.v")).is_err(),
            "{bad}"
        );
    }
}
