#![cfg(feature = "verilog")]
//! RT-ARCH-814 decision 27: under `--constraints warn` the resolver prefers a candidate with no
//! constraint warning. Staged on temporary copies of `examples/designs/lane-shuffle-two-stage`
//! with a searched trunk length (`TRUNK_MM`: 500 m is over the 400 m class reach, 400 m closes)
//! and a searched count of long trunks (`LONG`). Selection order: feasibility, accepted
//! isolation findings, constraint warnings, authored objectives.
use fabric_engine::verilog_resolution::CandidateOutcome;
use fabric_model::optical::ConstraintMode;
use fabric_verilog::project::ParameterValue;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const SPEC: &str = "specifications/configured/lane-shuffle-two-stage.json";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

const PARAMETERIZE: [(&str, &str); 4] = [
    (
        "module design;\n    ls_plane plane();",
        "module design #(parameter TRUNK_MM=400000, parameter LONG=0);\n    ls_plane #(.TRUNK_MM(TRUNK_MM), .LONG(LONG)) plane();",
    ),
    (
        "module ls_plane;",
        "module ls_plane #(parameter TRUNK_MM=400000, parameter LONG=0);",
    ),
    // The trunks are in the shuffle tray, so the searched values reach it as parameters.
    (
        "module ls_shuffle_tray #(parameter POPULATED=2)",
        "module ls_shuffle_tray #(parameter POPULATED=2, parameter TRUNK_MM=400000, parameter LONG=0)",
    ),
    (
        "ls_shuffle_tray #(.POPULATED(UPLINKS)) eor(",
        "ls_shuffle_tray #(.POPULATED(UPLINKS), .TRUNK_MM(TRUNK_MM), .LONG(LONG)) eor(",
    ),
];

/// The proof design with `TRUNK_MM` and `LONG` as searched parameters over the given domains and
/// the trunk length given by an expression over them and the trunk index `j`.
fn staged(
    domains: Value,
    constraints: impl Fn(String) -> String,
    trunk_expr: &str,
) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    copy_dir(
        &root().join("examples/designs/lane-shuffle-two-stage"),
        temp.path(),
    );
    let mut design = fs::read_to_string(temp.path().join("design.v")).unwrap();
    for (from, to) in PARAMETERIZE {
        assert_eq!(
            design.matches(from).count(),
            1,
            "the design no longer has exactly one `{from}`; the staging would not apply"
        );
        design = design.replace(from, to);
    }
    let from = "LENGTH_MM(400000)) trunk(";
    assert!(design.contains(from));
    design = design.replace(from, &format!("LENGTH_MM({trunk_expr})) trunk("));
    fs::write(temp.path().join("design.v"), design).unwrap();
    let text = fs::read_to_string(temp.path().join("constraints.tcl")).unwrap();
    fs::write(temp.path().join("constraints.tcl"), constraints(text)).unwrap();
    let spec: Value =
        serde_json::from_str(&fs::read_to_string(root().join(SPEC)).unwrap()).unwrap();
    fs::write(
        temp.path().join("spec.json"),
        serde_json::to_vec(&spec).unwrap(),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join("design.json")).unwrap())
            .unwrap();
    manifest["specifications"] = json!(["spec.json"]);
    manifest["parameter_domains"] = domains;
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

/// Candidates are tried in sorted parameter order. Value 1 is the over-budget (500 m) trunk and
/// value 2 the clean (400 m) one, so candidate order alone would select the over-budget one.
const KIND: &str = "(TRUNK_MM==1 ? 500000 : 400000)";

fn trunk_staged(domain: Value) -> tempfile::TempDir {
    staged(json!({ "TRUNK_MM": domain }), |c| c, KIND)
}

fn compile(
    dir: &tempfile::TempDir,
    mode: ConstraintMode,
) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build_with(&dir.path().join("design.v"), mode)
}

fn int(outcome: &CandidateOutcome, name: &str) -> i64 {
    match outcome.parameters[name] {
        ParameterValue::Integer(value) => value,
        ref other => panic!("{other:?}"),
    }
}

fn selected_trunk(compiled: &crate::phys::PhysicalTestBuild) -> ParameterValue {
    compiled.resolution().selected["TRUNK_MM"].clone()
}

#[test]
fn warn_selects_the_clean_candidate_though_the_over_budget_one_is_first() {
    let temp = trunk_staged(json!([1, 2]));
    let warn = compile(&temp, ConstraintMode::Warn).unwrap();
    let resolution = warn.resolution();
    let outcomes = &resolution.candidates;
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.iter().all(|o| o.feasible));
    assert_eq!(int(&outcomes[0], "TRUNK_MM"), 1);
    assert!(outcomes[0].constraint_warnings > 0);
    assert_eq!(outcomes[1].constraint_warnings, 0);
    assert_eq!(selected_trunk(&warn), ParameterValue::Integer(2));
    // The count is the over-budget link count of that candidate, no more.
    let over = compile(&trunk_staged(json!([1])), ConstraintMode::Warn).unwrap();
    let links: u64 = over.checks.optical.over_budget().map(|c| c.links).sum();
    assert!(links > 0);
    assert_eq!(
        outcomes[0].constraint_warnings,
        usize::try_from(links).unwrap()
    );
    // Persisted: the field is written on the warned candidate and absent on the clean one.
    let raw_resolution = warn.producer_fact("resolution").unwrap();
    let candidates = raw_resolution["candidates"].as_array().unwrap();
    assert_eq!(candidates[0]["constraint_warnings"], json!(links));
    assert!(candidates[1].get("constraint_warnings").is_none());
}

#[test]
fn ranked_rack_choices_match_flat_with_optical_warnings() {
    for (domain, expected_trunk) in [(json!([1, 2]), 2), (json!([1]), 1)] {
        let temp = staged(
            json!({"TRUNK_MM": domain}),
            |script| {
                let fixed = "set_property RT_RACK_U 1 [get_cells eor]";
                assert!(script.contains(fixed));
                script.replace(
                    fixed,
                    "set_property RT_ALLOWED_RACK_U {1 4} [get_cells eor]\n    \
                     set_property RT_PREFERRED_RACK_U {4 1} [get_cells eor]",
                )
            },
            KIND,
        );
        let entry = temp.path().join("design.json");
        let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
        manifest["objectives"] = json!(["RT_PREFERRED_RACK_U"]);
        fs::write(&entry, manifest.to_string()).unwrap();

        let out = tempfile::tempdir().unwrap();
        let built = fabric_engine::model_store::physical::build_archive(
            &entry,
            out.path(),
            ConstraintMode::Warn,
            false,
        )
        .unwrap();
        assert!(built
            .checks
            .latency
            .as_ref()
            .unwrap()
            .findings()
            .next()
            .is_none());
        temp.close().unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(out.path()).unwrap();
        let reopened = fabric_engine::model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(reopened.producer["resolution"].clone()).unwrap();
        let candidates = &resolution.candidates;
        assert_eq!(candidates.len(), 2 * domain.as_array().unwrap().len());
        assert!(candidates.iter().all(|candidate| candidate.feasible));
        assert!(candidates[0].constraint_warnings > 0);
        assert_eq!(
            candidates[0].constraint_warnings,
            candidates[1].constraint_warnings
        );
        assert_eq!(
            candidates.last().unwrap().constraint_warnings == 0,
            expected_trunk == 2
        );
        assert_eq!(
            resolution.selected["TRUNK_MM"],
            ParameterValue::Integer(expected_trunk)
        );
        assert_eq!(resolution.selected_placements[0].start_u, 4);
    }
}

#[test]
fn ranked_rack_choices_count_all_folded_latency_warnings() {
    use fabric_engine::model_store;

    let stock = compile(&trunk_staged(json!([2])), ConstraintMode::Strict).unwrap();
    let cap = stock.checks.latency.as_ref().unwrap().domains[0]
        .worst_ps
        .checked_sub(1)
        .unwrap();
    let temp = staged(
        json!({"TRUNK_MM": [2]}),
        |script| {
            script
                .replace(
                    "RT_MAX_LATENCY_PS 30000000",
                    &format!("RT_MAX_LATENCY_PS {cap}"),
                )
                .lines()
                .filter(|line| !line.contains("set_property RT_RACK_U "))
                .collect::<Vec<_>>()
                .join("\n")
                + "\ncurrent_block ranked_site {\n\
                   set_property RT_ALLOWED_RACK_U {1 4} [get_cells plane/eor]\n\
                   set_property RT_PREFERRED_RACK_U {4 1} [get_cells plane/eor]\n}\n"
        },
        KIND,
    );
    let design = temp.path().join("design.v");
    let contents = fs::read_to_string(&design).unwrap();
    let top = "module design #(parameter TRUNK_MM=400000, parameter LONG=0);\n    ls_plane #(.TRUNK_MM(TRUNK_MM), .LONG(LONG)) plane();\nendmodule";
    assert!(contents.contains(top));
    fs::write(
        &design,
        contents.replace(
            top,
            "module ranked_site; ls_plane #(.TRUNK_MM(2)) plane(); endmodule\n\
             module repeat_site; ls_plane #(.TRUNK_MM(2)) plane(); endmodule\n\
             module design #(parameter TRUNK_MM=2, parameter LONG=0);\n\
             ranked_site rank(); repeat_site a(); repeat_site b(); repeat_site c();\nendmodule",
        ),
    )
    .unwrap();
    let entry = temp.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
    manifest["objectives"] = json!(["RT_PREFERRED_RACK_U"]);
    fs::write(&entry, manifest.to_string()).unwrap();

    let out = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Warn, false)
            .unwrap();
    assert!(sealed.checks.optical.findings().next().is_none());
    let replay_dir = tempfile::tempdir().unwrap();
    let replay = model_store::physical::rebuild_matching(
        &entry,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(replay.model_id, sealed.seal.model_id);
    assert_eq!(replay.sha256, sealed.seal.sha256);
    temp.close().unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
    assert_eq!(
        resolution
            .candidates
            .iter()
            .map(|candidate| candidate.constraint_warnings)
            .collect::<Vec<_>>(),
        [4, 4]
    );
    assert_eq!(resolution.selected_placements[0].start_u, 4);
    let latency = saved.latency_bounds().unwrap().unwrap();
    let weights: Vec<_> = latency
        .over_bound()
        .map(|domain| domain.instances)
        .collect();
    assert!(weights.iter().any(|&instances| instances > 1));
    assert_eq!(weights.iter().sum::<u64>(), 4);
}

#[test]
fn strict_is_unchanged_the_over_budget_candidate_is_infeasible_and_no_field_is_written() {
    let temp = trunk_staged(json!([1, 2]));
    let strict = compile(&temp, ConstraintMode::Strict).unwrap();
    let strict_res = strict.resolution();
    let outcomes = &strict_res.candidates;
    assert!(!outcomes[0].feasible);
    assert!(outcomes[0]
        .rejection
        .as_deref()
        .unwrap()
        .contains("over budget"));
    assert!(outcomes[1].feasible);
    assert_eq!(selected_trunk(&strict), ParameterValue::Integer(2));
    assert!(
        !serde_json::to_string(&strict.producer_fact("resolution").unwrap())
            .unwrap()
            .contains("constraint_warnings"),
        "a strict model never carries the field"
    );
    // With only clean candidates, warn and strict select and serialise the resolution alike.
    let clean = staged(json!({ "TRUNK_MM": [400000, 390000] }), |c| c, "TRUNK_MM");
    let warn_res = compile(&clean, ConstraintMode::Warn)
        .unwrap()
        .producer_fact("resolution")
        .unwrap();
    let strict_clean_res = compile(&clean, ConstraintMode::Strict)
        .unwrap()
        .producer_fact("resolution")
        .unwrap();
    assert_eq!(warn_res, strict_clean_res);
}

#[test]
fn with_both_over_budget_the_one_with_fewer_failing_links_wins_and_the_search_does_not_stop_early()
{
    // No objective: the first candidate has more long trunks, so more failing links. Candidate
    // order alone would stop at it; the cleaner second candidate must still be reached.
    let temp = staged(
        json!({ "LONG": [1, 4] }),
        |c| c,
        "(j<5-LONG ? 500000 : 400000)",
    );
    let warn = compile(&temp, ConstraintMode::Warn).unwrap();
    let resolution = warn.resolution();
    let outcomes = &resolution.candidates;
    assert_eq!(outcomes.len(), 2, "the search continued past the first");
    assert!(outcomes.iter().all(|o| o.feasible));
    assert!(outcomes[0].constraint_warnings > 0);
    assert!(outcomes[1].constraint_warnings > 0);
    assert!(
        outcomes[1].constraint_warnings < outcomes[0].constraint_warnings,
        "{} vs {}",
        outcomes[1].constraint_warnings,
        outcomes[0].constraint_warnings
    );
    assert_eq!(
        resolution.selected["LONG"],
        ParameterValue::Integer(4),
        "fewer failing links win"
    );
}

#[test]
fn a_latency_bound_is_a_warning_and_a_clean_candidate_is_preferred() {
    let closed =
        crate::phys::build(&root().join("examples/designs/lane-shuffle-two-stage/design.v"))
            .unwrap();
    let worst = closed.checks.latency.as_ref().unwrap().domains[0].worst_ps;
    let temp = staged(
        json!({ "TRUNK_MM": [1, 2] }),
        move |c| {
            c.replace(
                "RT_MAX_LATENCY_PS 30000000",
                &format!("RT_MAX_LATENCY_PS {worst}"),
            )
        },
        KIND,
    );
    let strict = compile(&temp, ConstraintMode::Strict).unwrap();
    assert!(!strict.resolution().candidates[0].feasible);
    let warn = compile(&temp, ConstraintMode::Warn).unwrap();
    let warn_res = warn.resolution();
    let outcomes = &warn_res.candidates;
    assert!(outcomes.iter().all(|o| o.feasible));
    assert!(outcomes[0].constraint_warnings > 0);
    assert_eq!(outcomes[1].constraint_warnings, 0);
    assert_eq!(selected_trunk(&warn), ParameterValue::Integer(2));
}

#[test]
fn reload_refuses_a_selection_that_is_not_the_optimum_and_a_tampered_count() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use rusqlite::Connection;

    let temp = staged(
        json!({"TRUNK_MM": [1, 2]}),
        |script| {
            script.replace(
                "set_property RT_RACK_U 1 [get_cells eor]",
                "set_property RT_ALLOWED_RACK_U {1 4} [get_cells eor]\n    \
                 set_property RT_PREFERRED_RACK_U {4 1} [get_cells eor]",
            )
        },
        KIND,
    );
    let entry = temp.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
    manifest["objectives"] = json!(["RT_PREFERRED_RACK_U"]);
    fs::write(&entry, manifest.to_string()).unwrap();

    let warn = crate::phys::build_with(&entry, ConstraintMode::Warn).unwrap();
    warn.assert_round_trip();
    let base_res = warn.producer_fact("resolution").unwrap();

    let refused =
        |source: &crate::phys::PhysicalTestBuild, base: &Value, edit: &dyn Fn(&mut Value)| {
            let mut forged = base.clone();
            edit(&mut forged);
            let copy = source.clone_archive();
            {
                let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
                db.execute(
                    "UPDATE assessment SET result = ?1 WHERE name = 'resolution'",
                    [forged.to_string()],
                )
                .unwrap();
            }
            assert!(physical::open_archive(copy.path()).is_err());
            crate::phys::reseal(copy.path());
            let (_seal, db) = physical::open_archive(copy.path()).unwrap();
            format!("{:#}", physical::load_primary(&db).err().unwrap())
        };
    let error = refused(&warn, &base_res, &|v| {
        v["selected"]["TRUNK_MM"] = json!(1);
        v["selected_placements"] = v["candidates"][0]["placements"].clone();
    });
    assert!(
        error.contains("canonical optimum") || error.contains("realized rack placement"),
        "{error}"
    );
    let error = refused(&warn, &base_res, &|v| {
        v["candidates"][2]["constraint_warnings"] = json!(99);
        v["candidates"][3]["constraint_warnings"] = json!(99);
        v["candidates"][0]
            .as_object_mut()
            .unwrap()
            .remove("constraint_warnings");
        v["candidates"][1]
            .as_object_mut()
            .unwrap()
            .remove("constraint_warnings");
    });
    assert!(
        error.contains("canonical optimum")
            || error.contains("warnings")
            || error.contains("optimum"),
        "{error}"
    );

    let strict = crate::phys::build_with(&entry, ConstraintMode::Strict).unwrap();
    let strict_res = strict.producer_fact("resolution").unwrap();
    let error = refused(&strict, &strict_res, &|v| {
        v["candidates"][0]["constraint_warnings"] = json!(2);
    });
    assert!(
        error.contains("infeasible candidate")
            || error.contains("warnings")
            || error.contains("inconsistent evidence"),
        "{error}"
    );
}

fn outcome(findings: usize, warnings: usize, rank: u64) -> CandidateOutcome {
    CandidateOutcome {
        parameters: Default::default(),
        feasible: true,
        rejection: None,
        constraint_failure: None,
        objective_ranks: Some(vec![vec![rank]]),
        isolation_findings: findings,
        constraint_warnings: warnings,
        ports: Vec::new(),
        placements: Vec::new(),
        routes: Vec::new(),
    }
}

/// A preference never outranks a warning, and a warning never outranks an isolation finding.
/// The proof design has no authored objective that varies with a parameter and no warning-severity
/// plane contract, so the order is exercised on constructed outcomes.
#[test]
fn the_selection_key_orders_findings_then_warnings_then_objectives() {
    // An objective that prefers the warned candidate does not win.
    let preferred_but_warned = outcome(0, 1, 0);
    let clean = outcome(0, 0, 9);
    assert!(clean.selection_key() < preferred_but_warned.selection_key());
    // Findings rank first: a candidate with a warning and no finding beats one with a finding
    // and no warning.
    let finding = outcome(1, 0, 0);
    let warned = outcome(0, 1, 9);
    assert!(warned.selection_key() < finding.selection_key());
    // Fewer warnings win; equal warnings fall to the objective.
    assert!(outcome(0, 1, 9).selection_key() < outcome(0, 2, 0).selection_key());
    assert!(outcome(0, 1, 0).selection_key() < outcome(0, 1, 9).selection_key());
    // The canonical optimum uses the same key.
    let evidence = fabric_engine::verilog_resolution::ResolutionEvidence {
        candidates: vec![finding, preferred_but_warned, warned, clean.clone()],
        ..Default::default()
    };
    let best = evidence.canonical_optimum().unwrap();
    assert_eq!(best.selection_key(), clean.selection_key());
}

const LONG_STOCK: &str = "lane-shuffle.stock-a.v1";
const SHORT_STOCK: &str = "lane-shuffle.stock-b.v1";
const DROP_REQUEST: &str = "plane/cassettes[0]/tray/slots[0]/fibers[0]/requested/cable";

fn a_drop_request(allowed: &[&str], lengths: [u64; 2], ranked: bool) -> tempfile::TempDir {
    let stage = staged(
        json!({}),
        |constraints| {
            let mut tcl = constraints
                .lines()
                .filter(|line| !line.contains("RT_MAX_LATENCY"))
                .collect::<Vec<_>>()
                .join("\n");
            use std::fmt::Write as _;
            writeln!(
                tcl,
                "\nset_property RT_ALLOWED_CABLE_STOCK {{{}}} [get_cells {{{DROP_REQUEST}}}]",
                allowed.join(" ")
            )
            .unwrap();
            if ranked {
                writeln!(
                    tcl,
                    "set_property RT_PREFERRED_CABLE_STOCK {{{LONG_STOCK} {SHORT_STOCK}}} [get_cells {{{DROP_REQUEST}}}]"
                )
                .unwrap();
            }
            tcl
        },
        "400000",
    );

    let design = stage.path().join("design.v");
    let source = fs::read_to_string(&design).unwrap();
    let edited = source
        .replace(
            "module ls_cassette_tray #(parameter POPULATED=4)",
            "module ls_cassette_tray #(parameter POPULATED=4, parameter NAMED=0)",
        )
        .replace(
            "ls_cassette_tray #(.POPULATED(TRUNKS)) tray(",
            "ls_cassette_tray #(.POPULATED(TRUNKS), .NAMED(u==0)) tray(",
        )
        .replace(
            "ls_duplex #(.LENGTH_MM(5000)) cable(.a(lanes[i]),.b(drops[k*4+i]));",
            r#"if (NAMED && k==0 && i==0) begin : requested
                ls_named_stock cable(.a(lanes[i]),.b(drops[k*4+i]));
            end else begin : fixed_stock
                ls_duplex #(.LENGTH_MM(5000)) cable(.a(lanes[i]),.b(drops[k*4+i]));
            end"#,
        );
    assert!(edited.contains(".NAMED(u==0)") && edited.contains("begin : requested"));
    fs::write(
        &design,
        format!("{edited}\n(* blackbox, rt_spec=\"lane-shuffle.stock-request.v1\" *)\nmodule ls_named_stock(inout wire a, b); endmodule\n"),
    )
    .unwrap();

    let spec_path = stage.path().join("spec.json");
    let mut spec: Value = serde_json::from_slice(&fs::read(&spec_path).unwrap()).unwrap();
    let components = spec["components"].as_array_mut().unwrap();
    let cable = components
        .iter()
        .find(|component| component["id"] == "lane-shuffle.duplex.v1")
        .unwrap()
        .clone();
    // The two-stage fixture's original duplex length, and the 500 m stock
    // length already exercised by its optical reach test.
    for (id, length) in [LONG_STOCK, SHORT_STOCK].into_iter().zip(lengths) {
        let mut stock = cable.clone();
        stock["id"] = json!(id);
        stock["facts"]["length"]["value"] = json!({"literal": length});
        components.push(stock);
    }
    components.push(json!({
        "id": "lane-shuffle.stock-request.v1",
        "revision": "1",
        "kind": "link_request",
        "source": {"title": "Logical connection request", "reference": "fixture", "revision": "1"},
        "interfaces": cable["interfaces"],
        "terminals": [{"id": "a0", "modes": []}, {"id": "b0", "modes": []}],
        "modes": []
    }));
    fs::write(&spec_path, serde_json::to_vec(&spec).unwrap()).unwrap();
    let manifest = stage.path().join("design.json");
    let mut fields: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    if ranked {
        fields["objectives"] = json!(["RT_PREFERRED_CABLE_STOCK"]);
    }
    fs::write(manifest, serde_json::to_vec(&fields).unwrap()).unwrap();
    stage
}

#[test]
fn named_stock_warnings_precede_the_authored_preference_in_the_public_search() {
    use fabric_engine::{model_store, term_graph};
    for (allowed, stock, decisions) in [
        (
            &[SHORT_STOCK, LONG_STOCK][..],
            SHORT_STOCK,
            &[(1usize, 0u64), (0, 1)][..],
        ),
        (&[LONG_STOCK][..], LONG_STOCK, &[(1, 0)][..]),
    ] {
        let stage = a_drop_request(allowed, [500000, 5000], true);
        let path = stage.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let output = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&path, output.path(), ConstraintMode::Warn, false)
                .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay = model_store::physical::rebuild_matching(
            &path,
            replay_dir.path(),
            ConstraintMode::Warn,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (replay.model_id, replay.sha256),
            (sealed.seal.model_id.clone(), sealed.seal.sha256.clone())
        );

        stage.close().unwrap();
        assert!(!path.exists());
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let verified = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(verified.optical_budgets().unwrap(), sealed.checks.optical);
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(verified.producer["resolution"].clone()).unwrap();
        assert_eq!(
            resolution
                .candidates
                .iter()
                .map(|candidate| {
                    assert!(candidate.feasible);
                    (
                        candidate.constraint_warnings,
                        candidate.objective_ranks.as_ref().unwrap()[0][0],
                    )
                })
                .collect::<Vec<_>>(),
            decisions,
        );
        let assessments: Vec<fabric_engine::verilog_constraints::PreferenceAssessment> =
            serde_json::from_value(verified.producer["preference_assessments"].clone()).unwrap();
        assert_eq!(assessments.len(), 1);
        let facts = term_graph::producer_fact(&verified, "link_requests")
            .unwrap()
            .unwrap();
        assert_eq!(facts[0]["fact"]["realizations"][0]["stock"], stock);
        assert!(!facts[0]["fact"]["realizations"][0]["sources"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn unranked_stock_warning_search_stops_at_the_first_clean_feasible_stock() {
    use fabric_engine::{model_store, term_graph};
    for (lengths, winner, warnings) in [
        ([500000, 5000], SHORT_STOCK, &[1, 0][..]),
        ([5000, 500000], LONG_STOCK, &[0][..]),
        ([500000, 500000], LONG_STOCK, &[1, 1][..]),
    ] {
        let stage = a_drop_request(&[SHORT_STOCK, LONG_STOCK], lengths, false);
        let path = stage.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let output = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&path, output.path(), ConstraintMode::Warn, false)
                .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay = model_store::physical::rebuild_matching(
            &path,
            replay_dir.path(),
            ConstraintMode::Warn,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(replay.model_id, sealed.seal.model_id);
        assert_eq!(replay.sha256, sealed.seal.sha256);
        stage.close().unwrap();
        assert!(!path.exists());
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let held = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(held.optical_budgets().unwrap(), sealed.checks.optical);
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(held.producer["resolution"].clone()).unwrap();
        assert!(resolution.objectives.is_empty());
        assert_eq!(
            resolution
                .candidates
                .iter()
                .map(|candidate| {
                    assert!(candidate.feasible);
                    assert_eq!(candidate.objective_ranks, Some(Vec::new()));
                    candidate.constraint_warnings
                })
                .collect::<Vec<_>>(),
            warnings
        );
        let fact = term_graph::producer_fact(&held, "link_requests")
            .unwrap()
            .unwrap();
        assert_eq!(fact[0]["fact"]["realizations"][0]["stock"], winner);
        assert!(!fact[0]["fact"]["realizations"][0]["sources"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn rack_candidates_hold_the_complete_named_stock_product_in_order() {
    use fabric_engine::model_store;
    const SECOND: &str = "plane/cassettes[0]/tray/slots[0]/fibers[1]/requested/cable";
    const RACK: &str = "RT_PREFERRED_RACK_U";
    const STOCK: &str = "RT_PREFERRED_CABLE_STOCK";

    for (objectives, design_wide) in [
        ([RACK, STOCK], false),
        ([STOCK, RACK], false),
        ([STOCK, RACK], true),
    ] {
        let stage = a_drop_request(&[SHORT_STOCK, LONG_STOCK], [500000, 5000], true);
        let hdl = stage.path().join("design.v");
        let text = fs::read_to_string(&hdl).unwrap();
        assert_eq!(text.matches("NAMED && k==0 && i==0").count(), 1);
        fs::write(
            hdl,
            text.replace("NAMED && k==0 && i==0", "NAMED && k==0 && i<2"),
        )
        .unwrap();
        let tcl = stage.path().join("constraints.tcl");
        let text = fs::read_to_string(&tcl).unwrap();
        let fixed = "set_property RT_RACK_U 1 [get_cells eor]";
        let text = if design_wide {
            text.replace(fixed, "")
                + "\nset cells [get_cells -regexp {^plane/eor$}]\n\
                set_property RT_ALLOWED_RACK_U {4 2 1} $cells\n\
                set_property RT_PREFERRED_RACK_U {2 4 1} $cells\n"
        } else {
            text.replace(
                fixed,
                "set_property RT_ALLOWED_RACK_U {4 2 1} [get_cells eor]\n\
                set_property RT_PREFERRED_RACK_U {2 4 1} [get_cells eor]",
            )
        };
        fs::write(
            tcl,
            text + &format!(
                "\nset_property RT_ALLOWED_CABLE_STOCK {{{SHORT_STOCK} {LONG_STOCK}}} [get_cells {{{SECOND}}}]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{SHORT_STOCK} {LONG_STOCK}}} [get_cells {{{SECOND}}}]\n"
            ),
        )
        .unwrap();
        let entry = stage.path().join("design.json");
        let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
        manifest["objectives"] = json!(objectives);
        fs::write(&entry, manifest.to_string()).unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let hold = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, hold.path(), ConstraintMode::Warn, false)
                .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let repeated = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Warn,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (repeated.model_id, repeated.sha256),
            (sealed.seal.model_id.clone(), sealed.seal.sha256.clone())
        );
        stage.close().unwrap();
        let (_, db) = model_store::physical::open_archive(hold.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        let candidates = &resolution.candidates;
        assert_eq!(candidates.len(), 12);
        for (group, u) in candidates.chunks_exact(4).zip([1, 2, 4]) {
            assert!(group
                .iter()
                .all(|candidate| candidate.placements[0].start_u == u));
            if u == 2 {
                assert!(
                    group.iter().all(|candidate| {
                        !candidate.feasible
                            && candidate.objective_ranks.is_none()
                            && candidate.constraint_failure.is_some()
                            && candidate.rejection.as_deref().unwrap().contains("overlap")
                    }),
                    "{group:?}"
                );
            } else {
                let ranks = [[0, 1], [0, 0], [1, 1], [1, 0]];
                for (candidate, stock) in group.iter().zip(ranks) {
                    let rack = vec![if u == 4 { 1 } else { 2 }];
                    let rank_vector = if objectives[0] == RACK {
                        vec![rack, stock.to_vec()]
                    } else {
                        vec![stock.to_vec(), rack]
                    };
                    assert!(candidate.feasible, "{candidate:?}");
                    assert_eq!(candidate.objective_ranks.as_ref(), Some(&rank_vector));
                }
                assert!(group[0].constraint_warnings > 0);
                assert_eq!(group[3].constraint_warnings, 0);
            }
        }
        assert_eq!(resolution.selected_placements[0].start_u, 4);
        for req_path in [DROP_REQUEST, SECOND] {
            let chain = saved.model.chain_of_path(req_path).unwrap();
            let mut cur = saved.model.root;
            for &ord in &chain[..chain.len() - 1] {
                cur = saved.model.cells_of(cur)[ord as usize].child;
            }
            let local = &saved.model.cells_of(cur)[*chain.last().unwrap() as usize].name;
            let requests: fabric_engine::verilog_link_requests::LinkRequests =
                serde_json::from_str(
                    saved
                        .graph
                        .term_fact(i64::from(cur.0), "link_requests")
                        .unwrap(),
                )
                .unwrap();
            let actual = requests
                .realizations
                .iter()
                .find(|realized| &realized.request == local)
                .unwrap();
            assert_eq!(actual.stock, SHORT_STOCK);
            assert!(!actual.sources.is_empty());
        }
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn several_unranked_named_stocks_follow_the_first_clean_rule() {
    use fabric_engine::model_store;
    const SECOND: &str = "plane/cassettes[0]/tray/slots[0]/fibers[1]/requested/cable";

    const OTHER_LONG_STOCK: &str = "lane-shuffle.stock-c.v1";
    for (lengths, second_all_dirty, winner, warnings) in [
        (
            [500000, 5000],
            false,
            [SHORT_STOCK, SHORT_STOCK],
            &[2, 1, 1, 0][..],
        ),
        ([5000, 500000], false, [LONG_STOCK, LONG_STOCK], &[0][..]),
        (
            [500000, 500000],
            false,
            [LONG_STOCK, LONG_STOCK],
            &[2, 2, 2, 2][..],
        ),
        (
            [500000, 5000],
            true,
            [SHORT_STOCK, LONG_STOCK],
            &[2, 2, 1, 1][..],
        ),
    ] {
        let stage = a_drop_request(&[SHORT_STOCK, LONG_STOCK], lengths, false);
        let hdl = stage.path().join("design.v");
        let text = fs::read_to_string(&hdl).unwrap();
        assert_eq!(text.matches("NAMED && k==0 && i==0").count(), 1);
        fs::write(
            hdl,
            text.replace("NAMED && k==0 && i==0", "NAMED && k==0 && i<2"),
        )
        .unwrap();
        let tcl = stage.path().join("constraints.tcl");
        let text = fs::read_to_string(&tcl).unwrap();
        let second = if second_all_dirty {
            let spec = stage.path().join("spec.json");
            let mut value: Value = serde_json::from_slice(&fs::read(&spec).unwrap()).unwrap();
            let components = value["components"].as_array_mut().unwrap();
            let mut clone = components
                .iter()
                .find(|component| component["id"] == LONG_STOCK)
                .unwrap()
                .clone();
            clone["id"] = json!(OTHER_LONG_STOCK);
            components.push(clone);
            fs::write(spec, value.to_string()).unwrap();
            OTHER_LONG_STOCK
        } else {
            SHORT_STOCK
        };
        fs::write(tcl, text + &format!("\nset_property RT_ALLOWED_CABLE_STOCK {{{second} {LONG_STOCK}}} [get_cells {{{SECOND}}}]\n")).unwrap();
        let path = stage.path().join("design.json");

        let before = model_store::flat_expansions_on_this_thread();
        let output = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&path, output.path(), ConstraintMode::Warn, false)
                .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let repeated = model_store::physical::rebuild_matching(
            &path,
            replay_dir.path(),
            ConstraintMode::Warn,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (repeated.model_id, repeated.sha256),
            (sealed.seal.model_id.clone(), sealed.seal.sha256.clone())
        );
        stage.close().unwrap();
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.optical_budgets().unwrap(), sealed.checks.optical);
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert_eq!(
            resolution
                .candidates
                .iter()
                .map(|candidate| {
                    assert!(candidate.feasible);
                    assert_eq!(candidate.objective_ranks, Some(Vec::new()));
                    candidate.constraint_warnings
                })
                .collect::<Vec<_>>(),
            warnings
        );
        for (req_path, expected_stock) in [(DROP_REQUEST, winner[0]), (SECOND, winner[1])] {
            let chain = saved.model.chain_of_path(req_path).unwrap();
            let mut cur = saved.model.root;
            for &ord in &chain[..chain.len() - 1] {
                cur = saved.model.cells_of(cur)[ord as usize].child;
            }
            let own = &saved.model.cells_of(cur)[*chain.last().unwrap() as usize].name;
            let requests: fabric_engine::verilog_link_requests::LinkRequests =
                serde_json::from_str(
                    saved
                        .graph
                        .term_fact(i64::from(cur.0), "link_requests")
                        .unwrap(),
                )
                .unwrap();
            let actual = requests
                .realizations
                .iter()
                .find(|r| &r.request == own)
                .unwrap();
            assert_eq!(actual.stock, expected_stock);
            assert!(!actual.sources.is_empty());
        }
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn rack_choices_preserve_accepted_isolation_findings_and_prefer_clean() {
    use fabric_engine::model_store;

    for domain in [json!([2]), json!([1, 2])] {
        let temp = staged(
            json!({"TRUNK_MM": domain}),
            |script| {
                let fixed = "set_property RT_RACK_U 1 [get_cells eor]";
                assert!(script.contains(fixed));
                let replaced = script
                    .replace(
                        fixed,
                        "set_property RT_ALLOWED_RACK_U {1 4} [get_cells eor]\n    \
                         set_property RT_PREFERRED_RACK_U {4 1} [get_cells eor]",
                    )
                    .replace(
                        "create_network_domain fabric\n    \
                         set_property RT_REACHABILITY_TERMINALS $pins [get_domains fabric]\n    \
                         set_property RT_MAX_HOP_COUNT 10 [get_domains fabric]\n    \
                         # Configured intent (RT-ARCH-818): 30 microseconds between the two furthest computers.\n    \
                         set_property RT_MAX_LATENCY_PS 30000000 [get_domains fabric]",
                        "",
                    )
                    .replace(
                        "set_property RT_MAX_LATENCY_PATH_SPREAD_PS 0 [get_domains fabric]",
                        "",
                    );
                format!(
                    "{replaced}\n\
                     create_network_domain d0\n\
                     set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{plane/leaves[0]/hosts[0]/node/nic}}] [get_pins {{plane/leaves[0]/hosts[1]/node/nic}}] [get_pins {{plane/leaves[1]/hosts[0]/node/nic}}] [get_pins {{plane/leaves[1]/hosts[1]/node/nic}}]] [get_domains d0]\n\
                     set_property RT_MAX_LATENCY_PS 30000000 [get_domains d0]\n\
                     create_network_domain d1\n\
                     set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{plane/leaves[2]/hosts[0]/node/nic}}] [get_pins {{plane/leaves[2]/hosts[1]/node/nic}}] [get_pins {{plane/leaves[3]/hosts[0]/node/nic}}] [get_pins {{plane/leaves[3]/hosts[1]/node/nic}}]] [get_domains d1]\n\
                     set_property RT_MAX_LATENCY_PS 30000000 [get_domains d1]\n\
                     set_property RT_PLANE_FROM_DOMAIN [get_domains d0] [create_plane p0]\n\
                     set_property RT_PLANE_FROM_DOMAIN [get_domains d1] [create_plane p1]\n\
                     set c [create_contract independent_planes]\n\
                     set_property RT_CONTRACT_PLANES [get_planes -glob {{p*}}] $c\n\
                     set_property RT_CONTRACT_DISJOINT {{switch}} $c\n\
                     set_property RT_CONTRACT_SEVERITY warning $c\n"
                )
            },
            KIND,
        );
        let entry = temp.path().join("design.json");
        let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
        manifest["objectives"] = json!(["RT_PREFERRED_RACK_U"]);
        fs::write(&entry, manifest.to_string()).unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &entry,
            archive.path(),
            ConstraintMode::Warn,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Warn,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (replay_seal.model_id, replay_seal.sha256),
            (sealed.seal.model_id.clone(), sealed.seal.sha256.clone())
        );
        temp.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let verified = model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(verified.producer["resolution"].clone()).unwrap();
        let candidates = &resolution.candidates;
        assert_eq!(candidates.len(), 2 * domain.as_array().unwrap().len());
        assert!(candidates
            .iter()
            .all(|candidate| candidate.feasible && candidate.isolation_findings > 0));
        assert_eq!(resolution.selected["TRUNK_MM"], ParameterValue::Integer(2));
        assert_eq!(resolution.selected_placements[0].start_u, 4);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}
