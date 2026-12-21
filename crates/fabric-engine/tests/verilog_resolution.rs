#![cfg(feature = "verilog")]
use std::fs;

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let source = fs::read_to_string(dir.path().join("design.v"))
        .unwrap()
        .replace(
            "module fiber(inout",
            "module fiber #(parameter LENGTH_MM = 1000)(inout",
        )
        .replace(
            "module design;",
            "module design #(parameter LENGTH_MM = 1000);",
        )
        .replace("fiber cable(", "fiber #(.LENGTH_MM(LENGTH_MM)) cable(");
    fs::write(dir.path().join("design.v"), source).unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specs["components"][1]["facts"]["length"]["value"] =
        serde_json::json!({"parameter":"LENGTH_MM"});
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["parameter_domains"] = serde_json::json!({"LENGTH_MM":[2000,1000]});
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_MAX_LENGTH_MM 1500 [get_nets {left_end}]\n",
    )
    .unwrap();
    dir
}

#[test]
fn finite_authored_parameter_choices_find_the_feasible_native_design() {
    let dir = project();
    let result = run_resolve(dir.path())
        .expect("finite authored choices must produce the valid cable configuration");
    assert_eq!(
        result.fabric.connections[0].length_nm.unwrap().nm(),
        1000000000
    );
    assert_eq!(
        result.evidence().parameters["LENGTH_MM"],
        fabric_verilog::project::ParameterValue::Integer(1000)
    );
    result.assert_round_trip();
    let resolution_json = serde_json::to_value(result.resolution()).unwrap();
    let rejected = resolution_json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .position(|candidate| candidate["feasible"] == false)
        .unwrap();
    for mutation in 0..3 {
        let mut bad = resolution_json.clone();
        let failure = &mut bad["candidates"][rejected]["constraint_failure"];
        match mutation {
            0 => {
                failure["diagnostics"][0]["obligations"][0]["id"] =
                    serde_json::json!(format!("sha256:{}", "0".repeat(64)))
            }
            1 => {
                failure["diagnostics"][0]["obligations"][0]["source_refs"][0]["document"]
                    ["sha256"] = serde_json::json!("0".repeat(64))
            }
            _ => failure["class"] = serde_json::json!("invalid_constraint"),
        }
        let parsed: Result<fabric_engine::verilog_resolution::ResolutionEvidence, _> =
            serde_json::from_value(bad);
        let valid = parsed.as_ref().is_ok_and(|ev| {
            ev.candidates[rejected]
                .constraint_failure
                .as_ref()
                .unwrap()
                .validate()
                .is_ok()
                && ev.candidates[rejected]
                    .constraint_failure
                    .as_ref()
                    .unwrap()
                    .class
                    == fabric_verilog::constraint_diagnostics::ConstraintFailureClass::HardRequirement
                && result.stored.sources.iter().any(|s| {
                    Some(s.sha256.as_str())
                        == ev.candidates[rejected]
                            .constraint_failure
                            .as_ref()
                            .unwrap()
                            .diagnostics[0]
                            .obligations[0]
                            .source_refs[0]
                            .document
                            .sha256
                            .as_deref()
                })
        });
        assert!(!valid, "mutation {mutation}");
    }
}

fn run_resolve(dir: &std::path::Path) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&dir.join("design.v"))
}

#[test]
fn stale_specification_registry_cannot_claim_current_source_evidence() {
    let dir = project();
    let built = run_resolve(dir.path()).unwrap();
    let path = dir.path().join("devices.json");
    let original = fs::read_to_string(&path).unwrap();
    let mut changed: serde_json::Value = serde_json::from_str(&original).unwrap();
    changed["components"][1]["facts"]["length"]["value"] = serde_json::json!({"literal":1000});
    fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
    let rebuild_dir = tempfile::tempdir().unwrap();
    let error = fabric_engine::model_store::physical::rebuild_matching(
        &dir.path().join("design.v"),
        rebuild_dir.path(),
        Default::default(),
        &built.seal,
    )
    .expect_err("changed specifications cannot match sealed source evidence");
    assert!(
        format!("{error:#}").contains("the model was not built from these sources"),
        "{error:#}"
    );
    assert!(error
        .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
        .is_none());
}

#[test]
fn all_known_rejections_are_reported_as_exhaustive_infeasibility() {
    let dir = project();
    fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_MAX_LENGTH_MM 500 [get_nets {left_end}]",
    )
    .unwrap();
    let error = match run_resolve(dir.path()) {
        Ok(_) => panic!("all candidates infeasible must reject"),
        Err(error) => error,
    };
    match error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>() {
        Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(candidates)) => {
            assert_eq!(candidates.len(), 2);
            assert!(candidates
                .iter()
                .all(|candidate| !candidate.feasible && candidate.rejection.is_some()));
            for candidate in candidates {
                let failure = candidate
                    .constraint_failure
                    .as_ref()
                    .expect("typed candidate rejection");
                failure.validate().unwrap();
                assert_eq!(
                    failure.diagnostics[0].obligations[0].property,
                    "RT_MAX_LENGTH_MM"
                );
                assert_eq!(failure.diagnostics[0].obligations[0].target, "left_end");
            }
        }
        other => panic!("expected exhaustive infeasibility, got {other:?}: {error:#}"),
    }
}

#[test]
fn missing_physical_facts_do_not_become_infeasibility() {
    let dir = project();
    let path = dir.path().join("devices.json");
    let mut specifications: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specifications["components"][1]["facts"]["length"]["value"] =
        serde_json::json!({"unknown":"not supplied"});
    fs::write(path, serde_json::to_vec(&specifications).unwrap()).unwrap();
    let error = match run_resolve(dir.path()) {
        Ok(_) => panic!("unknown length under constraint must reject"),
        Err(error) => error,
    };
    assert!(error
        .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
        .is_none());
    assert!(
        format!("{error:#}").contains("cable cable length is explicitly unknown (not supplied)"),
        "{error:#}"
    );
}

/// Make the cable length fact unknown: an untyped lowering error.
fn unknown_length(dir: &std::path::Path) {
    let path = dir.join("devices.json");
    let mut specifications: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specifications["components"][1]["facts"]["length"]["value"] =
        serde_json::json!({"unknown":"not supplied"});
    fs::write(path, serde_json::to_vec(&specifications).unwrap()).unwrap();
}

/// RT-ARCH-771: under a search, the lowering context names the candidate as
/// `NAME=value`, never as a Rust Debug map or five choice coordinates.
#[test]
fn untyped_lowering_error_names_the_candidate_as_name_value() {
    let dir = project();
    unknown_length(dir.path());
    let error = match run_resolve(dir.path()) {
        Ok(_) => panic!("unknown length must reject"),
        Err(error) => error,
    };
    let chain = format!("{error:#}");
    assert!(
        chain.contains("while lowering candidate LENGTH_MM=1000"),
        "{chain}"
    );
    assert!(!chain.contains("Integer("), "{chain}");
    assert!(!chain.contains("port candidate"), "{chain}");
}

/// RT-ARCH-771: without parameter domains or choices no search ran, so the
/// lowering error carries no candidate context at all.
#[test]
fn untyped_lowering_error_without_search_has_no_candidate_context() {
    let dir = project();
    unknown_length(dir.path());
    let path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["parameter_domains"] = serde_json::json!({});
    manifest["parameters"] = serde_json::json!({"LENGTH_MM": 1000});
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = match run_resolve(dir.path()) {
        Ok(_) => panic!("unknown length must reject"),
        Err(error) => error,
    };
    let chain = format!("{error:#}");
    assert!(!chain.contains("candidate"), "{chain}");
    assert!(
        error
            .root_cause()
            .to_string()
            .contains("cable cable length is explicitly unknown (not supplied)"),
        "{chain}"
    );
}

#[test]
fn candidate_budget_never_publishes_a_partial_result() {
    let dir = project();
    let path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let domain: Vec<i64> = (1000..=5096).collect();
    manifest["parameter_domains"] = serde_json::json!({"LENGTH_MM": domain});
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = match run_resolve(dir.path()) {
        Ok(_) => panic!("exceeding candidate budget must reject"),
        Err(error) => error,
    };
    assert!(matches!(
        error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
        Some(fabric_engine::verilog_resolution::ResolutionFailure::ResourceLimit(_))
    ));
}

#[test]
fn tie_breaking_is_canonical_and_records_all_candidates() {
    let dir = project();
    fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_MAX_LENGTH_MM 2500 [get_nets {left_end}]",
    )
    .unwrap();
    let result = run_resolve(dir.path()).unwrap();
    assert_eq!(
        result.fabric.connections[0].length_nm.unwrap().nm(),
        1000000000
    );
    let resolution = result.resolution();
    assert_eq!(resolution.candidates.len(), 2);
    assert!(resolution
        .candidates
        .iter()
        .all(|candidate| candidate.feasible));
    assert_eq!(
        resolution.selected["LENGTH_MM"],
        fabric_verilog::project::ParameterValue::Integer(1000)
    );
}

fn stock_project(maximum: u64) -> tempfile::TempDir {
    let dir = project();
    fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.short.v1" *)
module short_cable(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.long.v1" *)
module long_cable(inout wire a, b); endmodule
module design #(parameter CABLE_PROFILE = 0);
 wire left_end, right_end;
 server left(.uplink(left_end));
 server right(.uplink(right_end));
 generate if (CABLE_PROFILE == 0) begin: short_stock
   short_cable cable(.a(left_end), .b(right_end));
 end else begin: long_stock
   long_cable cable(.a(left_end), .b(right_end));
 end endgenerate
endmodule
"#,
    )
    .unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let mut cable = components[1].clone();
    components[1]["id"] = serde_json::json!("example.short.v1");
    components[1]["facts"]["length"]["value"] = serde_json::json!({"literal":1000});
    cable["id"] = serde_json::json!("example.long.v1");
    cable["facts"]["length"]["value"] = serde_json::json!({"literal":2000});
    components.push(cable);
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["parameter_domains"] = serde_json::json!({"CABLE_PROFILE":[0,1]});
    manifest["objectives"] = serde_json::json!(["RT_PREFERRED_CABLE_STOCK"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), format!(
        "set_property RT_MAX_LENGTH_MM {maximum} [get_nets {{left_end}}]\nset_property RT_PREFERRED_CABLE_STOCK {{example.long.v1 example.short.v1}} [get_nets {{left_end}}]\n"
    )).unwrap();
    dir
}

#[test]
fn cable_stock_preference_changes_the_selected_parameter_assignment() {
    let dir = stock_project(2500);
    let result = run_resolve(dir.path())
        .expect("registered stock preference must rank complete feasible designs");
    let resolution = result.resolution();
    assert_eq!(
        resolution.selected["CABLE_PROFILE"],
        fabric_verilog::project::ParameterValue::Integer(1)
    );
    assert_eq!(
        result.fabric.connections[0].length_nm.unwrap().nm(),
        2000000000
    );
    let prefs = result.preference_assessments();
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].rank, 0);
    assert!(resolution
        .candidates
        .iter()
        .all(|candidate| candidate.feasible));
}

#[test]
fn cable_stock_preference_never_relaxes_hard_length() {
    let dir = stock_project(1500);
    let result =
        run_resolve(dir.path()).expect("less preferred feasible stock must remain selectable");
    let resolution = result.resolution();
    assert_eq!(
        resolution.selected["CABLE_PROFILE"],
        fabric_verilog::project::ParameterValue::Integer(0)
    );
    assert_eq!(
        result.fabric.connections[0].length_nm.unwrap().nm(),
        1000000000
    );
    assert_eq!(result.preference_assessments()[0].rank, 1);
    assert_eq!(
        resolution
            .candidates
            .iter()
            .filter(|candidate| candidate.feasible)
            .count(),
        1
    );
}

/// RT-ARCH-077 native-path guarantee. Native Verilog resolution has no tier
/// solver and makes no count-minimality claim. It guarantees instead that the
/// published design is the rank-least feasible member of the complete finite
/// authored candidate set, with exact ties kept at the first candidate in
/// canonical order. This independent check recomputes that from the
/// persisted evidence alone.
fn assert_rank_least_of_complete_candidate_set(
    dir: &std::path::Path,
    result: &crate::phys::PhysicalTestBuild,
) {
    use fabric_verilog::project::ParameterValue;
    use std::collections::BTreeMap;
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("design.json")).unwrap()).unwrap();
    // Completeness: the recorded parameter assignments are exactly the
    // cartesian product of the authored domains, in canonical sorted order.
    let mut product: Vec<BTreeMap<String, ParameterValue>> = vec![BTreeMap::new()];
    for (name, domain) in manifest["parameter_domains"].as_object().unwrap() {
        product = product
            .into_iter()
            .flat_map(|assignment| {
                domain.as_array().unwrap().iter().map(move |value| {
                    let mut next = assignment.clone();
                    next.insert(
                        name.clone(),
                        match value {
                            serde_json::Value::Number(n) => {
                                ParameterValue::Integer(n.as_i64().unwrap())
                            }
                            serde_json::Value::String(s) => ParameterValue::String(s.clone()),
                            other => panic!("unexpected domain value {other}"),
                        },
                    );
                    next
                })
            })
            .collect();
    }
    product.sort();
    let resolution = result.resolution();
    let candidates = &resolution.candidates;
    let mut seen = candidates
        .iter()
        .map(|candidate| candidate.parameters.clone())
        .collect::<Vec<_>>();
    assert!(
        seen.windows(2).all(|pair| pair[0] <= pair[1]),
        "candidates are recorded in canonical order"
    );
    seen.dedup();
    assert_eq!(seen, product, "every authored assignment was considered");
    // Verdicts: feasible candidates carry ranks, rejected ones a rejection.
    for candidate in candidates {
        assert_eq!(candidate.feasible, candidate.objective_ranks.is_some());
        assert_eq!(candidate.feasible, candidate.rejection.is_none());
    }
    // Selection: the first candidate whose ranks are least.
    let least = candidates
        .iter()
        .filter_map(|candidate| candidate.objective_ranks.as_ref())
        .min()
        .expect("a published design has a feasible candidate");
    let first = candidates
        .iter()
        .find(|candidate| candidate.objective_ranks.as_ref() == Some(least))
        .unwrap();
    assert_eq!(resolution.selected, first.parameters);
    assert_eq!(result.evidence().parameters, first.parameters);
}

#[test]
fn native_resolution_publishes_the_rank_least_member_of_the_complete_candidate_set() {
    // No objectives: every candidate ties, so the first feasible one wins.
    let dir = project();
    let result = run_resolve(dir.path()).unwrap();
    assert_rank_least_of_complete_candidate_set(dir.path(), &result);

    // A preference reaching past the first candidate.
    let dir = stock_project(2500);
    let result = run_resolve(dir.path()).unwrap();
    assert_eq!(
        result.resolution().selected["CABLE_PROFILE"],
        fabric_verilog::project::ParameterValue::Integer(1)
    );
    assert_rank_least_of_complete_candidate_set(dir.path(), &result);

    // A hard limit excluding the preferred candidate.
    let dir = stock_project(1500);
    let result = run_resolve(dir.path()).unwrap();
    assert_rank_least_of_complete_candidate_set(dir.path(), &result);

    // A declared objective with equal ranks everywhere: an exact tie keeps
    // the first canonical candidate, never a later one.
    let dir = stock_project(2500);
    fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_MAX_LENGTH_MM 2500 [get_nets {left_end}]\n",
    )
    .unwrap();
    let result = run_resolve(dir.path()).unwrap();
    let resolution = result.resolution();
    assert_eq!(
        resolution
            .candidates
            .iter()
            .filter(|candidate| candidate.feasible)
            .count(),
        2
    );
    assert_eq!(
        resolution.selected["CABLE_PROFILE"],
        fabric_verilog::project::ParameterValue::Integer(0)
    );
    assert_rank_least_of_complete_candidate_set(dir.path(), &result);
}
