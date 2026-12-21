#![cfg(feature = "verilog")]
use serde_json::{json, Value};
use std::{fs, path::Path};

fn project(down: usize, up: usize, script: &str) -> tempfile::TempDir {
    project_with_protocols(down, up, script, "ethernet", "ethernet")
}

/// The aggregate fixture with the `slow` (100G) and `fast` (200G) modes
/// using the given protocols.
fn project_with_protocols(
    down: usize,
    up: usize,
    script: &str,
    slow: &str,
    fast: &str,
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(source.join("devices.json")).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        component["modes"] = json!([
            {"id":"slow","protocol":slow,"rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
            {"id":"fast","protocol":fast,"rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
        ]);
        for terminal in component["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!(["slow", "fast"]);
        }
    }
    fs::write(
        dir.path().join("devices.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    manifest["objectives"] = json!(["RT_PREFERRED_MODE"]);
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let mut hdl = String::from("(* blackbox, rt_spec = \"example.server.v1\" *) module server(inout wire uplink); endmodule\n(* blackbox, rt_spec = \"example.fiber.v1\" *) module fiber(inout wire a,b); endmodule\nmodule accounting;\n");
    for (side, count) in [("down", down), ("up", up)] {
        for i in 0..count {
            hdl.push_str(&format!("wire {side}{i}_a, {side}{i}_b; server {side}{i}(.uplink({side}{i}_a)); server {side}{i}_peer(.uplink({side}{i}_b)); fiber {side}{i}_cable(.a({side}{i}_a),.b({side}{i}_b));\n"));
        }
    }
    hdl.push_str("endmodule\nmodule design; accounting boundary(); endmodule\n");
    fs::write(dir.path().join("design.v"), hdl).unwrap();
    let members = |side: &str, count: usize| {
        (0..count)
            .map(|i| format!("[get_pins boundary/{side}{i}/uplink]"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    fs::write(dir.path().join("constraints.tcl"),format!("set_property RT_BANDWIDTH_DOWNLINKS [concat {}] [get_cells boundary]\nset_property RT_BANDWIDTH_UPLINKS [concat {}] [get_cells boundary]\nset_property RT_MAX_OVERSUBSCRIPTION {{1 1}} [get_cells boundary]\n{script}",members("down",down),members("up",up))).unwrap();
    dir
}

#[test]
fn eight_100g_downlinks_equal_four_200g_uplinks() {
    let mut script = String::new();
    for (side, count, rate) in [("down", 8, 100000000000u64), ("up", 4, 200000000000u64)] {
        for i in 0..count {
            script.push_str(&format!(
                "set_property RT_REQUIRE_RATE_BPS {rate} [get_nets boundary/{side}{i}_a]\n"
            ));
        }
    }
    let dir = project(8, 4, &script);
    let compiled = crate::phys::build(&dir.path().join("design.v"))
        .expect("equal configured aggregate capacities satisfy an exact1:1 bound despite different link counts");
    let link_configurations = compiled.link_configurations();
    assert_eq!(link_configurations.len(), 12);
    let down: u128 = link_configurations
        .iter()
        .filter(|(id, _)| id.contains("/down"))
        .map(|(_, v)| u128::from(v.rate_bps.unwrap()))
        .sum();
    let up: u128 = link_configurations
        .iter()
        .filter(|(id, _)| id.contains("/up"))
        .map(|(_, v)| u128::from(v.rate_bps.unwrap()))
        .sum();
    assert_eq!((down, up), (800000000000, 800000000000));
}

#[test]
fn aggregate_selection_rescues_preferred_modes_and_persists_without_sources() {
    let dir = project(
        2,
        1,
        "set_property RT_PREFERRED_MODE {slow fast} [get_nets boundary/up0_a]\n",
    );
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let link_configurations = compiled.link_configurations();
    assert_eq!(link_configurations["boundary/up0_cable"].mode, "fast");
    for i in 0..2 {
        assert_eq!(
            link_configurations[&format!("boundary/down{i}_cable")].mode,
            "slow"
        );
    }
    drop(dir);
    compiled.assert_round_trip();
    for mutation in [
        "mode_spec",
        "missing_clause",
        "wrong_kind",
        "ratio",
        "preference_rank",
    ] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(
                copy.path().join(fabric_engine::model_store::MODEL_FILE),
            )
            .unwrap();
            match mutation {
                "mode_spec" => {
                    let changed = db
                        .execute(
                            "UPDATE component_specification SET value = replace(value, '200000000000', '100000000000')",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                "missing_clause" => {
                    let changed = db
                        .execute(
                            "DELETE FROM authored_clause WHERE rule = 'RT_BANDWIDTH_UPLINKS'",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                "wrong_kind" => {
                    let changed = db
                        .execute(
                            "UPDATE authored_clause SET target = 'boundary/up0/uplink' WHERE rule = 'RT_MAX_OVERSUBSCRIPTION'",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                "ratio" => {
                    let changed = db
                        .execute(
                            "UPDATE authored_clause SET value = '{\"numerator\":1,\"denominator\":2}' WHERE rule = 'RT_MAX_OVERSUBSCRIPTION'",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                "preference_rank" => {
                    let changed = db
                        .execute(
                            "UPDATE assessment SET result = replace(result, '\"rank\":1', '\"rank\":0') WHERE name = 'preference_assessments'",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                _ => unreachable!(),
            }
        }
        assert!(
            fabric_engine::model_store::physical::open_archive(copy.path()).is_err(),
            "unresealed {mutation}"
        );
        crate::phys::reseal(copy.path());
        let error = crate::phys::reopen_archive(copy.path()).unwrap_err();
        assert!(
            !format!("{error:#}").contains("No such file"),
            "source-free {mutation}: {error:#}"
        );
    }
}

#[test]
fn groups_that_share_a_route_choose_one_joint_assignment() {
    let dir=project(2,2,"set_property RT_PREFERRED_MODE {slow fast} [get_nets boundary/up0_a]\nset_property RT_PREFERRED_MODE {slow fast} [get_nets boundary/up1_a]\n");
    let path = dir.path().join("design.v");
    let hdl = fs::read_to_string(&path).unwrap().replace(
        "module design; accounting boundary(); endmodule",
        "module campus; accounting boundary(); endmodule\nmodule design; campus outer(); endmodule",
    );
    fs::write(path, hdl).unwrap();
    let path = dir.path().join("constraints.tcl");
    let mut script = fs::read_to_string(&path)
        .unwrap()
        .replace("boundary", "outer/boundary");
    // Group one offers both downlinks to up0. Group two offers that same up0
    // route to up1. Independent per-group assignments could disagree on up0.
    script = script.replace(
        "[concat [get_pins outer/boundary/up0/uplink] [get_pins outer/boundary/up1/uplink]]",
        "[get_pins outer/boundary/up0/uplink]",
    );
    script.push_str("set_property RT_BANDWIDTH_DOWNLINKS [get_pins outer/boundary/up0/uplink] [get_cells outer]\nset_property RT_BANDWIDTH_UPLINKS [get_pins outer/boundary/up1/uplink] [get_cells outer]\nset_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells outer]\n");
    fs::write(path, script).unwrap();
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let link_configurations = compiled.link_configurations();
    for i in 0..2 {
        assert_eq!(
            link_configurations[&format!("outer/boundary/up{i}_cable")].mode,
            "fast"
        );
    }
}

#[test]
fn unknown_rate_is_not_exhaustive_infeasibility() {
    let dir = project(2, 1, "");
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        component["modes"][0]["rate_bps"] = Value::Null;
    }
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("unknown rate must reject"),
        Err(error) => error,
    };
    let failure = error
        .downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
        .expect("unknown alternative must remain incomplete input");
    assert_eq!(
        failure.class,
        fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts
    );
}

#[test]
fn overlapping_alias_sets_and_missing_companions_are_invalid_not_infeasible() {
    for mutation in ["alias", "overlap", "missing_bound", "outside", "panel_kind"] {
        let dir = project(1, 1, "");
        let path = dir.path().join("constraints.tcl");
        let mut script = fs::read_to_string(&path).unwrap();
        match mutation {
            "alias" => script = script.replace(
                "[concat [get_pins boundary/down0/uplink]]",
                "[concat [get_pins boundary/down0/uplink] [get_pins {boundary/down0/uplink[0]}]]",
            ),
            "overlap" => {
                script = script.replace(
                    "[concat [get_pins boundary/up0/uplink]]",
                    "[get_pins boundary/down0_peer/uplink]",
                )
            }
            "missing_bound" => {
                script = script
                    .lines()
                    .filter(|l| !l.contains("MAX_OVERSUBSCRIPTION"))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            "outside" => {
                script = script.replace("[get_cells boundary]", "[get_cells boundary/down0]")
            }
            "panel_kind" => {
                script = script.replace(
                    "[concat [get_pins boundary/up0/uplink]]",
                    "[get_pins boundary/up0_cable/a]",
                )
            }
            _ => unreachable!(),
        }
        fs::write(path, script).unwrap();
        let error = match crate::phys::build(&dir.path().join("design.v")) {
            Ok(_) => panic!("{mutation} must reject"),
            Err(error) => error,
        };
        assert!(
            !matches!(
                error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
                Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(_))
            ),
            "{mutation}: {error:#}"
        );
        assert!(
            !format!("{error:#}").contains("unsupported property"),
            "{mutation}: {error:#}"
        );
    }
}

#[test]
fn insufficient_known_capacity_is_infeasible_but_search_limit_is_not() {
    let dir = project(3, 1, "");
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("3x100G vs 1x200G must reject"),
        Err(error) => error,
    };
    assert!(
        matches!(
            error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
            Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(_))
        ),
        "{error:#}"
    );
    let dir = project(2, 1, "");
    let manifest_path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["objectives"] = json!([]);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = fabric_engine::build::bandwidth::with_candidate_budget(1, || {
        match crate::phys::build(&dir.path().join("design.v")) {
            Ok(_) => panic!("search limit 1 must reject"),
            Err(error) => error,
        }
    });
    assert!(
        matches!(
            error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
            Some(fabric_engine::verilog_resolution::ResolutionFailure::ResourceLimit(_))
        ),
        "{error:#}"
    );
}

/// RT-ARCH-124: a cable mode preference assessment cites its `RT_PREFERRED_MODE`
/// clause (line 4, after the three aggregate clauses) and is rechecked on reload.
#[test]
fn persisted_mode_preference_assessments_are_source_bound() {
    let dir = project(
        2,
        1,
        "set_property RT_PREFERRED_MODE {slow fast} [get_nets boundary/up0_a]\n",
    );
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let assessments = compiled.preference_assessments();
    assert!(!assessments.is_empty());
    for assessment in &assessments {
        assert_eq!(
            assessment.sources,
            vec![fabric_verilog::constraints::ConstraintOrigin {
                file: "constraints.tcl".into(),
                line: Some(4),
            }],
            "{assessment:?}"
        );
    }
    drop(dir);
    compiled.assert_round_trip();
    for (field, forged) in [
        ("sources", json!([{"file":"constraints.tcl","line":3}])),
        ("sources", json!([])),
        ("rank", json!(0)),
    ] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(
                copy.path().join(fabric_engine::model_store::MODEL_FILE),
            )
            .unwrap();
            let raw: String = db
                .query_row(
                    "SELECT result FROM assessment WHERE name = 'preference_assessments'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let mut value: Value = serde_json::from_str(&raw).unwrap();
            value[0][field] = forged.clone();
            db.execute(
                "UPDATE assessment SET result = ?1 WHERE name = 'preference_assessments'",
                [serde_json::to_string(&value).unwrap()],
            )
            .unwrap();
        }
        assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
        crate::phys::reseal(copy.path());
        assert!(
            crate::phys::reopen_archive(copy.path()).is_err(),
            "{field} = {forged} was accepted"
        );
    }
}

fn required_rates(down_rate: u64, up_rate: u64) -> String {
    let mut script = String::new();
    for (side, count, rate) in [("down", 8, down_rate), ("up", 4, up_rate)] {
        for i in 0..count {
            script.push_str(&format!(
                "set_property RT_REQUIRE_RATE_BPS {rate} [get_nets boundary/{side}{i}_a]\n"
            ));
        }
    }
    script
}

/// RT-ARCH-766 F7: the bound is exact arithmetic on selected rates, so an
/// InfiniBand (or any single-protocol) aggregate states it like Ethernet.
#[test]
fn infiniband_members_state_an_exact_bound() {
    let script = required_rates(100_000_000_000, 200_000_000_000);
    let dir = project_with_protocols(8, 4, &script, "infiniband", "infiniband");
    let compiled = crate::phys::build(&dir.path().join("design.v"))
        .unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(compiled.link_configurations().len(), 12);
    compiled.assert_round_trip();
    // Four 100G uplinks cannot carry eight 100G downlinks at 1:1.
    let over = required_rates(100_000_000_000, 100_000_000_000);
    let dir = project_with_protocols(8, 4, &over, "infiniband", "infiniband");
    let error = crate::phys::build(&dir.path().join("design.v"))
        .err()
        .expect("an oversubscribed InfiniBand aggregate is infeasible");
    assert!(format!("{error:#}").contains("infeasible"), "{error:#}");
}

/// RT-ARCH-766 F7: one aggregate group uses one protocol.
#[test]
fn mixed_protocol_aggregate_is_rejected() {
    let dir = project_with_protocols(8, 4, "", "ethernet", "infiniband");
    let error = crate::phys::build(&dir.path().join("design.v"))
        .err()
        .expect("a mixed-protocol aggregate must be rejected");
    assert!(format!("{error:#}").contains("one protocol"), "{error:#}");
}
