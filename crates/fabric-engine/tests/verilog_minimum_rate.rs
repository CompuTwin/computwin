#![cfg(feature = "verilog")]
use fabric_engine::verilog_constraints::{
    select_cable_mode, ConfiguredCable, ConstraintRejection, NetworkContext,
};
use fabric_verilog::constraints::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path};

fn clauses(floors: &[u64], exact: Option<u64>, preference: &[&str]) -> ConstraintSet {
    let minimum = serde_json::from_value(json!("MinRateBps")).unwrap();
    let mut obligations: Vec<_> = floors
        .iter()
        .map(|rate| ConstraintObligation {
            target: "link".into(),
            kind: ObjectKind::Net,
            property: minimum,
            value: ConstraintValue::Unsigned(*rate),
            origins: vec![],
            is_default: false,
            scope: None,
        })
        .collect();
    if let Some(rate) = exact {
        obligations.push(ConstraintObligation {
            property: ConstraintProperty::RequireRateBps,
            value: ConstraintValue::Unsigned(rate),
            ..obligations[0].clone()
        });
    }
    obligations.push(ConstraintObligation {
        property: ConstraintProperty::PreferredMode,
        value: ConstraintValue::Alternatives(preference.iter().map(|s| (*s).into()).collect()),
        ..obligations[0].clone()
    });
    ConstraintSet {
        profile: "test".into(),
        tcl_version: "test".into(),
        source_documents: BTreeMap::new(),
        domains: Default::default(),
        planes: Default::default(),
        contracts: Default::default(),
        wiring_rules: Default::default(),
        obligations,
    }
}

fn network() -> NetworkContext {
    NetworkContext {
        net_cables: BTreeMap::from([("link".into(), BTreeSet::from(["cable".into()]))]),
        cables: BTreeMap::new(),
        length_unknown: BTreeMap::new(),
    }
}

#[test]
fn exhaustive_exact_integer_oracle_distinguishes_floors_preferences_and_infeasibility() {
    let rates = [
        ("a", (1u64 << 53) - 1),
        ("b", (1u64 << 53) + 1),
        ("c", u64::MAX),
    ];
    for mask in 1..8 {
        for floor in [1, 1u64 << 53, (1u64 << 53) + 1, (1u64 << 53) + 2, u64::MAX] {
            for exact in [None, Some(rates[0].1), Some(rates[1].1)] {
                for preference in [["a", "b", "c"], ["c", "b", "a"]] {
                    let available: Vec<_> = rates
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| mask & (1 << i) != 0)
                        .map(|(_, entry)| *entry)
                        .collect();
                    // Independent finite truth table, using integer comparisons only.
                    let expected = preference.iter().find(|name| {
                        available.iter().any(|(id, rate)| {
                            id == *name
                                && *rate >= floor
                                && exact.is_none_or(|required| *rate == required)
                        })
                    });
                    for reverse in [false, true] {
                        let mut candidates: Vec<_> = available
                            .iter()
                            .map(|(id, rate)| ConfiguredCable {
                                mode: (*id).into(),
                                rate_bps: Some(*rate),
                                length_nm: Some(1_000_000_000),
                            })
                            .collect();
                        if reverse {
                            candidates.reverse();
                        }
                        let floors = if reverse {
                            vec![floor, 1, floor]
                        } else {
                            vec![1, floor, floor]
                        };
                        let result = select_cable_mode(
                            "cable",
                            &candidates,
                            &clauses(&floors, exact, &preference),
                            &network(),
                            &["RT_PREFERRED_MODE".into()],
                        );
                        match expected {
                            Some(id) => assert_eq!(result.unwrap().mode, *id),
                            None => assert!(result
                                .unwrap_err()
                                .downcast_ref::<ConstraintRejection>()
                                .is_some()),
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn missing_required_rates_never_prove_infeasibility() {
    let unknown = ConfiguredCable {
        mode: "unknown".into(),
        rate_bps: None,
        length_nm: Some(1_000_000_000),
    };
    let known = ConfiguredCable {
        mode: "known".into(),
        rate_bps: Some(200),
        length_nm: Some(1_000_000_000),
    };
    for candidates in [
        vec![unknown.clone()],
        vec![known.clone(), unknown.clone()],
        vec![unknown, known],
    ] {
        let error = select_cable_mode(
            "cable",
            &candidates,
            &clauses(&[100], None, &["known", "unknown"]),
            &network(),
            &["RT_PREFERRED_MODE".into()],
        )
        .unwrap_err();
        assert!(
            error.downcast_ref::<ConstraintRejection>().is_none(),
            "{error:#}"
        );
        assert_eq!(
            error
                .downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
                .unwrap()
                .class,
            fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts
        );
        assert!(format!("{error:#}").contains("missing configured link rate"));
    }
}

#[test]
fn contradictory_exact_and_minimum_clauses_need_no_guessed_rate() {
    let candidates = [ConfiguredCable {
        mode: "unknown".into(),
        rate_bps: None,
        length_nm: Some(1_000_000_000),
    }];
    let error = select_cable_mode(
        "cable",
        &candidates,
        &clauses(&[200], Some(100), &["unknown"]),
        &network(),
        &["RT_PREFERRED_MODE".into()],
    )
    .unwrap_err();
    assert!(
        error.downcast_ref::<ConstraintRejection>().is_some(),
        "the authored integer constraints alone prove contradiction: {error:#}"
    );
}

#[test]
fn real_tcl_floor_clauses_accumulate_and_preserve_exact_sources() {
    let objects = [
        ConstraintObject::new("link", ObjectKind::Net),
        ConstraintObject::new("host", ObjectKind::Cell),
    ];
    let limits = ConstraintLimits {
        enabled_properties: ConstraintProperty::ALL.into_iter().collect(),
        ..Default::default()
    };
    let eval = |source: String| {
        evaluate_constraints(
            &objects,
            &[ConstraintScript {
                path: "rate.tcl".into(),
                source,
            }],
            &limits,
        )
    };
    for (a, b) in [(100, 200), (200, 100)] {
        let result = eval(format!("set_property RT_MIN_RATE_BPS {a} [get_nets link]\nset_property RT_MIN_RATE_BPS {b} [get_nets link]\nset_property RT_MIN_RATE_BPS {a} [get_nets link]\nif {{[get_property RT_MIN_RATE_BPS [get_nets link]] != 200}} {{error wrong_effective_floor}}\n")).unwrap();
        assert_eq!(result.obligations.len(), 2);
        assert_eq!(
            result
                .obligations
                .iter()
                .map(|v| v.origins.len())
                .sum::<usize>(),
            3
        );
    }
    let max = eval(format!(
        "set_property RT_MIN_RATE_BPS {} [get_nets link]",
        u64::MAX
    ))
    .unwrap();
    assert_eq!(
        max.obligations[0].value,
        ConstraintValue::Unsigned(u64::MAX)
    );
    for command in [
        "set_property RT_MIN_RATE_BPS 1 [get_cells host]",
        "set_property RT_MIN_RATE_BPS 0 [get_nets link]",
        "set_property RT_MIN_RATE_BPS -1 [get_nets link]",
        "set_property RT_MIN_RATE_BPS 18446744073709551616 [get_nets link]",
    ] {
        assert!(eval(command.into()).is_err(), "{command}");
    }
}

fn project(script: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        component["modes"] = json!([
            {"id":"slow","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
            {"id":"medium","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}},
            {"id":"fast","protocol":"ethernet","rate_bps":{"literal":400000000000u64},"lanes":{"literal":1}}
        ]);
        for terminal in component["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!(["slow", "medium", "fast"]);
        }
    }
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    manifest["objectives"] = json!(["RT_PREFERRED_MODE"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

#[test]
fn minimum_rate_filters_modes_before_preferences() {
    let dir = project("set_property RT_MIN_RATE_BPS 150000000000 [get_nets left_end]\nset_property RT_PREFERRED_MODE {slow medium fast} [get_nets left_end]\n");
    let compiled = crate::phys::build(&dir.path().join("design.v"))
        .expect("a positive minimum rate must be enforced before the slow-mode preference");
    let configs = compiled.link_configurations();
    assert_eq!(configs["cable"].mode, "medium");
    assert_eq!(configs["cable"].rate_bps, Some(200000000000));
}

#[test]
fn source_free_minimum_rate_admission_rejects_configuration_and_membership_tampering() {
    let dir = project("set_property RT_MIN_RATE_BPS 150000000000 [get_nets left_end]\nset_property RT_REQUIRE_RATE_BPS 200000000000 [get_nets left_end]\n");
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let expected_configs = compiled.link_configurations();
    drop(dir);
    let (reopened_stored, _) = compiled.reopen().unwrap();
    let reopened_configs = crate::phys::link_configurations_of(&reopened_stored);
    assert_eq!(reopened_configs, expected_configs);
    compiled.assert_round_trip();

    for mutation in [
        "conflicting_floor",
        "wrong_kind",
        "wrong_target",
        "missing_clause",
    ] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(
                copy.path().join(fabric_engine::model_store::MODEL_FILE),
            )
            .unwrap();
            let changed = match mutation {
                "conflicting_floor" => db
                    .execute(
                        "UPDATE authored_clause SET value = '400000000000' WHERE rule = 'RT_MIN_RATE_BPS'",
                        [],
                    )
                    .unwrap(),
                "wrong_kind" => db
                    .execute(
                        "UPDATE authored_clause SET target = 'left' WHERE rule = 'RT_MIN_RATE_BPS'",
                        [],
                    )
                    .unwrap(),
                "wrong_target" => db
                    .execute(
                        "UPDATE authored_clause SET target = 'invented' WHERE rule = 'RT_MIN_RATE_BPS'",
                        [],
                    )
                    .unwrap(),
                "missing_clause" => db
                    .execute(
                        "DELETE FROM authored_clause WHERE rule = 'RT_MIN_RATE_BPS'",
                        [],
                    )
                    .unwrap(),
                _ => unreachable!(),
            };
            assert!(changed > 0);
        }
        assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
        crate::phys::reseal(copy.path());
        let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
        let error = fabric_engine::model_store::physical::load_for_graph(&db).unwrap_err();
        assert!(
            !format!("{error:#}").contains("No such file"),
            "must validate captured facts: {error:#}"
        );
    }
}
