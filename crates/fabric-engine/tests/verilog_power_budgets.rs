#![cfg(feature = "verilog")]
use crate::component_bindings;
use crate::phys::{self, PhysicalTestBuild};
use fabric_engine::model_store::{physical, MODEL_FILE};
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};

fn project(count: u64) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec="fixture.power-rack.v1" *) module power_rack; endmodule
module accounting #(parameter integer N=1);
  genvar i;
  generate for(i=0;i<N;i=i+1) begin:racks power_rack unit(); end endgenerate
endmodule
module design #(parameter integer RACKS=181);
  accounting #(.N(RACKS)) compute_budget();
  accounting #(.N(1)) other_budget();
endmodule
"#,
    )
    .unwrap();
    let specs = json!({"format":"computwin.specifications.v1", "components":[{
        "id":"fixture.power-rack.v1", "revision":"1", "kind":"rack",
        "source":{"title":"Authored configured rack envelope","reference":"fixture","revision":"1"},
        "interfaces":{}, "terminals":[], "modes":[],
        "facts": {
            "rack_units":{"value":{"literal":42},"unit":"rack_units"},
            "power":{"value":{"literal":1100000000_u64},"unit":"milliwatts"},
            "power_basis":"configured"
        }
    }]});
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        json!({
            "format":"computwin.design.v1", "top":"design", "sources":["design.v"],
            "specifications":["devices.json"], "constraints":["constraints.tcl"],
            "parameters":{"RACKS":count}
        })
        .to_string(),
    )
    .unwrap();
    write_script(
        &dir,
        "set_property RT_POWER_MEMBERS [get_cells -glob {compute_budget/racks*/unit}] [get_cells compute_budget]\nset_property RT_MAX_POWER_MILLIWATTS 200000000000 [get_cells compute_budget]\n",
    );
    dir
}

fn write_script(dir: &tempfile::TempDir, script: &str) {
    std::fs::write(dir.path().join("constraints.tcl"), script).unwrap();
}

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<PhysicalTestBuild> {
    phys::build(&dir.path().join("design.v"))
}

fn compile_err(dir: &tempfile::TempDir) -> anyhow::Error {
    match compile(dir) {
        Ok(_) => panic!("expected compilation failure"),
        Err(err) => err,
    }
}

fn rows(compiled: &PhysicalTestBuild) -> Value {
    serde_json::to_value(&compiled.power_budgets().assessments).unwrap()
}

#[test]
fn explicit_endpoint_rack_power_cap_accepts_181_and_rejects_182() {
    let valid = project(181);
    let compiled =
        compile(&valid).expect("181 configured racks fit the explicitly scoped 200 MW cap");
    assert_eq!(
        compiled.fabric.racks.len(),
        182,
        "unlisted sibling rack remains inventory"
    );
    let assessments = rows(&compiled);
    let rows = assessments.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["scope"], "compute_budget");
    assert_eq!(rows[0]["basis"], "configured");
    assert_eq!(rows[0]["used_milliwatts"], json!(181_u64 * 1_100_000_000));
    assert_eq!(
        rows[0]["effective_cap_milliwatts"],
        json!(200_000_000_000_u64)
    );
    // The 181 racks share one specification and one power fact: one group with a count.
    let members = rows[0]["members"].as_array().unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0]["count"], 181);
    assert_eq!(members[0]["power_milliwatts"], 1_100_000_000_u64);
    assert_eq!(members[0]["cell"], "compute_budget/racks[0]/unit");
    let invalid = project(182);
    let failure = compile_err(&invalid);
    assert!(matches!(
        failure.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
        Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(_))
    ));
    let error = format!("{failure:#}");
    assert!(
        error.contains("power budget")
            && error.contains("200200000000")
            && error.contains("constraints.tcl"),
        "{error}"
    );
}

fn edit_specs(dir: &tempfile::TempDir, update: impl FnOnce(&mut Value)) {
    let path = dir.path().join("devices.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    update(&mut value);
    std::fs::write(path, value.to_string()).unwrap();
}

fn replace_hdl(dir: &tempfile::TempDir, old: &str, new: &str) {
    let path = dir.path().join("design.v");
    let source = std::fs::read_to_string(&path).unwrap();
    assert!(source.contains(old));
    std::fs::write(path, source.replace(old, new)).unwrap();
}

#[test]
fn caps_accumulate_members_are_idempotent_and_scopes_are_independent() {
    let dir = project(2);
    let member = "set_property RT_POWER_MEMBERS [get_cells -glob {compute_budget/racks*/unit}] [get_cells compute_budget]";
    let a = "set_property RT_MAX_POWER_MILLIWATTS 3300000000 [get_cells compute_budget]";
    let b = "set_property RT_MAX_POWER_MILLIWATTS 2200000000 [get_cells compute_budget]";
    let other = "set_property RT_POWER_MEMBERS [get_cells -glob {other_budget/racks*/unit}] [get_cells other_budget]\nset_property RT_MAX_POWER_MILLIWATTS 1100000000 [get_cells other_budget]";
    for bounds in [format!("{a}\n{b}\n{a}"), format!("{b}\n{a}\n{b}")] {
        write_script(&dir, &format!("{member}\n{member}\n{bounds}\n{other}"));
        let compiled = compile(&dir).unwrap();
        let values = rows(&compiled);
        assert_eq!(values.as_array().unwrap().len(), 2);
        assert_eq!(
            values[0]["effective_cap_milliwatts"],
            json!(2_200_000_000_u64)
        );
        assert_eq!(values[0]["used_milliwatts"], json!(2_200_000_000_u64));
        assert_eq!(values[1]["scope"], "other_budget");
        assert_eq!(values[1]["used_milliwatts"], json!(1_100_000_000_u64));
        let db = rusqlite::Connection::open(compiled.archive_dir.path().join(MODEL_FILE)).unwrap();
        let clause_count: i64 = db
            .query_row("SELECT count(*) FROM authored_clause", [], |r| r.get(0))
            .unwrap();
        assert_eq!(clause_count, 5);
    }
}

#[test]
fn explicit_membership_rejects_outside_overlapping_and_missing_halves() {
    for script in [
        "set_property RT_POWER_MEMBERS [get_cells -glob {other_budget/racks*/unit}] [get_cells compute_budget]\nset_property RT_MAX_POWER_MILLIWATTS 200000000000 [get_cells compute_budget]",
        "set_property RT_MAX_POWER_MILLIWATTS 200000000000 [get_cells compute_budget]",
        "set_property RT_POWER_MEMBERS [get_cells -glob {compute_budget/racks*/unit}] [get_cells compute_budget]",
    ] {
        let dir = project(1);
        write_script(&dir, script);
        let error = format!("{:#}", compile_err(&dir));
        assert!(
            error.contains("power budget") && error.contains("constraints.tcl"),
            "{error}"
        );
    }
    let dir = project(1);
    replace_hdl(
        &dir,
        "(* blackbox, rt_spec=\"fixture.power-rack.v1\" *) module power_rack; endmodule",
        "(* blackbox, rt_spec=\"fixture.power-rack.v1\" *) module child_rack; endmodule\n(* rt_spec=\"fixture.power-rack.v1\" *) module power_rack; child_rack nested(); endmodule",
    );
    // The explicitly listed aggregate counts once, even with a powered child.
    let compiled = compile(&dir).unwrap();
    assert_eq!(
        rows(&compiled)[0]["used_milliwatts"],
        json!(1_100_000_000_u64)
    );
    write_script(
        &dir,
        "set_property RT_POWER_MEMBERS [concat [get_cells {compute_budget/racks[0]/unit}] [get_cells {compute_budget/racks[0]/unit/nested}]] [get_cells compute_budget]\nset_property RT_MAX_POWER_MILLIWATTS 200000000000 [get_cells compute_budget]",
    );
    let error = format!("{:#}", compile_err(&dir));
    assert!(error.contains("overlapping ancestor/descendant"), "{error}");
}

#[test]
fn missing_unknown_and_overflow_power_are_not_infeasibility() {
    for mutation in ["basis", "power", "unknown", "overflow"] {
        let dir = project(2);
        edit_specs(&dir, |specs| {
            let facts = specs["components"][0]["facts"].as_object_mut().unwrap();
            match mutation {
                "basis" => {
                    facts.remove("power_basis");
                }
                "power" => {
                    facts.remove("power");
                }
                "unknown" => {
                    facts.get_mut("power").unwrap()["value"] = json!({"unknown":"unpublished"});
                }
                "overflow" => {
                    facts.get_mut("power").unwrap()["value"] = json!({"literal":u64::MAX});
                }
                _ => unreachable!(),
            }
        });
        // RT-ARCH-771: this design runs no search, so the error carries no
        // candidate wording; it stays a typed authoring error, never a
        // resolution failure or a constraint rejection.
        let failure = compile_err(&dir);
        assert!(
            failure
                .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
                .is_none(),
            "{mutation}: {failure:#}"
        );
        assert!(
            failure
                .downcast_ref::<fabric_engine::verilog_constraints::ConstraintRejection>()
                .is_none(),
            "{mutation}: {failure:#}"
        );
        assert_eq!(
            fabric_engine::verilog_diagnostics::authoring_error(&failure).class,
            "authoring_error",
            "{mutation}: {failure:#}"
        );
        let error = format!("{failure:#}");
        assert!(
            error.contains("power") && error.contains("constraints.tcl"),
            "{error}"
        );
        if mutation == "overflow" {
            assert!(error.contains("overflow"), "{error}");
        }
    }
}

#[test]
fn mixed_power_bases_reject_and_unknown_unbudgeted_inventory_survives() {
    let dir = project(2);
    edit_specs(&dir, |specs| {
        let mut rated = specs["components"][0].clone();
        rated["id"] = json!("fixture.rated-rack.v1");
        rated["facts"]["power_basis"] = json!("rated");
        specs["components"].as_array_mut().unwrap().push(rated);
    });
    replace_hdl(
        &dir,
        "module accounting",
        "(* blackbox, rt_spec=\"fixture.rated-rack.v1\" *) module rated_rack; endmodule\nmodule accounting",
    );
    replace_hdl(
        &dir,
        "power_rack unit();",
        "if(i==0) begin:rated rated_rack unit(); end else begin:configured power_rack unit(); end",
    );
    let error = format!("{:#}", compile_err(&dir));
    assert!(error.contains("mixed configured/rated"), "{error}");
    let unknown = project(1);
    write_script(&unknown, "");
    edit_specs(&unknown, |specs| {
        specs["components"][0]["facts"]
            .as_object_mut()
            .unwrap()
            .remove("power_basis");
        specs["components"][0]["facts"]["power"]["value"] = json!({"unknown":"unpublished"});
    });
    let compiled = compile(&unknown).unwrap();
    assert!(rows(&compiled).as_array().unwrap().is_empty());
    assert_eq!(
        compiled.components["compute_budget/racks[0]/unit"].facts["power"].value,
        None
    );
}

#[test]
fn zero_power_and_zero_cap_are_known_values() {
    let dir = project(1);
    edit_specs(&dir, |specs| {
        specs["components"][0]["facts"]["power"]["value"] = json!({"literal":0})
    });
    write_script(
        &dir,
        "set_property RT_POWER_MEMBERS [get_cells -glob {compute_budget/racks*/unit}] [get_cells compute_budget]\nset_property RT_MAX_POWER_MILLIWATTS 0 [get_cells compute_budget]",
    );
    let compiled = compile(&dir).unwrap();
    assert_eq!(rows(&compiled)[0]["used_milliwatts"], 0);
    assert_eq!(rows(&compiled)[0]["effective_cap_milliwatts"], 0);
}

#[test]
fn persisted_power_assessments_recompute_and_reject_mutations() {
    let dir = project(2);
    let entry = dir.path().join("design.v");
    let compiled = compile(&dir).unwrap();
    let (reopened, _) = compiled.reopen().unwrap();
    assert_eq!(
        reopened.disclosures().unwrap().power_budgets,
        compiled.checks.producer.power_budgets
    );
    assert_eq!(
        reopened.producer["power_budgets"]["assessments"],
        rows(&compiled)
    );
    for mutation in ["sum", "cap", "member", "basis", "clause", "fact"] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            match mutation {
                "sum" | "cap" | "member" | "basis" => {
                    let raw: String = db
                        .query_row(
                            "SELECT result FROM assessment WHERE name = 'power_budgets'",
                            [],
                            |r| r.get(0),
                        )
                        .unwrap();
                    let mut pb: Value = serde_json::from_str(&raw).unwrap();
                    match mutation {
                        "sum" => pb["assessments"][0]["used_milliwatts"] = json!(0),
                        "cap" => pb["assessments"][0]["effective_cap_milliwatts"] = json!(u64::MAX),
                        "member" => {
                            pb["assessments"][0]["members"][0]["cell"] =
                                json!("other_budget/racks[0]/unit")
                        }
                        "basis" => pb["assessments"][0]["basis"] = json!("rated"),
                        _ => unreachable!(),
                    }
                    db.execute(
                        "UPDATE assessment SET result = ?1 WHERE name = 'power_budgets'",
                        [pb.to_string()],
                    )
                    .unwrap();
                }
                "clause" => {
                    db.execute(
                        "DELETE FROM authored_clause WHERE rule = 'RT_POWER_MEMBERS'",
                        [],
                    )
                    .unwrap();
                }
                "fact" => {
                    let old_id = compiled.component_ids["compute_budget/racks[0]/unit"].clone();
                    let spec = &compiled.component_specifications["fixture.power-rack.v1"];
                    let mut forged_binding = compiled.component_bindings[&old_id].clone();
                    forged_binding["facts"]["power"]["value"] = json!(0);
                    let new_id = component_bindings::binding_id(spec, &forged_binding);
                    db.execute(
                        "UPDATE component_binding SET id = ?1, value = ?2 WHERE id = ?3",
                        rusqlite::params![new_id, forged_binding.to_string(), old_id],
                    )
                    .unwrap();
                    db.execute(
                        "UPDATE installed_component SET binding = ?1 WHERE binding = ?2",
                        rusqlite::params![new_id, old_id],
                    )
                    .unwrap();
                }
                _ => unreachable!(),
            }
        }
        assert!(
            physical::open_archive(copy.path()).is_err(),
            "unresealed {mutation}"
        );
        let forged_seal = phys::reseal(copy.path());
        let loaded = physical::open_archive(copy.path())
            .and_then(|(_, db)| physical::load_for_graph(&db))
            .and_then(|s| s.disclosures());
        if loaded.is_ok() {
            let replay = tempfile::tempdir().unwrap();
            assert!(
                physical::rebuild_matching(
                    &entry,
                    replay.path(),
                    ConstraintMode::Strict,
                    &forged_seal
                )
                .is_err(),
                "resealed {mutation}"
            );
        }
    }
}

#[test]
fn finite_rack_population_choices_discharge_power_caps_before_selection() {
    let dir = project(181);
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["parameters"] = json!({});
    manifest["parameter_domains"] = json!({"RACKS":[182,181]});
    std::fs::write(path, manifest.to_string()).unwrap();
    let compiled = compile(&dir).unwrap();
    let resolution = compiled.resolution();
    assert_eq!(resolution.candidates.len(), 2);
    assert_eq!(
        resolution
            .candidates
            .iter()
            .filter(|candidate| candidate.feasible)
            .count(),
        1
    );
    assert_eq!(
        resolution.selected["RACKS"],
        fabric_verilog::specification::ParameterValue::Integer(181)
    );
    assert!(resolution
        .candidates
        .iter()
        .find(|candidate| !candidate.feasible)
        .unwrap()
        .rejection
        .as_ref()
        .unwrap()
        .contains("power budget"));
    assert_eq!(rows(&compiled)[0]["members"][0]["count"], 181);
}

/// RT-ARCH-123: the over-cap rejection is a typed hard requirement that names
/// the selected scope, the integer-milliwatt totals and exactly the scope's
/// membership and cap clauses with their source lines, as the CLI reports it.
#[test]
fn power_cap_rejection_is_source_bound_to_its_scope_clauses() {
    let invalid = project(182);
    let error = compile_err(&invalid);
    let report =
        serde_json::to_value(fabric_engine::verilog_diagnostics::authoring_error(&error)).unwrap();
    // Resolution reports the candidate set infeasible; the diagnostic itself
    // is the typed hard requirement.
    assert_eq!(report["class"], "infeasible", "{report}");
    let diagnostic = report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| {
            d["message"]
                .as_str()
                .is_some_and(|m| m.contains("power budget compute_budget uses"))
        })
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(diagnostic["code"], "hard_requirement");
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("uses 200200000000 mW, exceeding 200000000000 mW"),
        "{diagnostic}"
    );
    let mut clauses: Vec<(String, String, String, u64)> = diagnostic["obligations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            (
                o["property"].as_str().unwrap().to_owned(),
                o["target"].as_str().unwrap().to_owned(),
                o["source_refs"][0]["document"]["path"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                o["source_refs"][0]["line"].as_u64().unwrap(),
            )
        })
        .collect();
    clauses.sort();
    assert_eq!(
        clauses,
        vec![
            (
                "RT_MAX_POWER_MILLIWATTS".into(),
                "compute_budget".into(),
                "constraints.tcl".into(),
                2
            ),
            (
                "RT_POWER_MEMBERS".into(),
                "compute_budget".into(),
                "constraints.tcl".into(),
                1
            ),
        ]
    );
}
