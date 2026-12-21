#![cfg(feature = "verilog")]
//! RT-ARCH-1013 (C3c): breakout occupancy, cable assemblies and binary cable maps are decided by
//! the term track's ladder (`build::uncomposed::checks`) with the words of the flat build, and no
//! named refusal stands in for them. Each design is built flat (the oracle) and through the
//! ladder: a design the flat build accepts passes the ladder, and a design the flat build rejects
//! is rejected by the ladder with the same words.
use fabric_engine::build::{term_lower as lower, uncomposed, BuildCx};
use fabric_model::optical::ConstraintMode;
use fabric_verilog::{elaborate::Elaborator, project::Project};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The words of the physical archive build for `design`, or `None` when it builds.
fn archive_build(design: &Path) -> Option<String> {
    let dir = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive_with(
        design,
        dir.path(),
        ConstraintMode::Strict,
        false,
        fabric_engine::model_store::physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .err()
    .map(|error| format!("{error:#}"))
}

/// The words of the ladder for `design`, or `None` when it decides every check.
fn ladder(design: &Path) -> Option<String> {
    let run = || -> anyhow::Result<()> {
        let project = Project::load(design)?;
        let (registry, _) = fabric_engine::verilog::read_specifications(&project)?;
        let mut elaborator = Elaborator::default();
        elaborator.limits.timeout = Duration::from_secs(900);
        elaborator.limits.max_expansion = 10_000_000;
        elaborator.omit_index_copies = true;
        let blocks = elaborator.elaborate_blocks(&project, &BTreeMap::new())?;
        let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks)?;
        let cx = BuildCx::new(&blocks, &registry)?.with_scoped(&scoped);
        let model = lower(&cx)?;
        uncomposed::checks(
            &cx,
            &project,
            &scoped,
            &model,
            10_000_000,
            ConstraintMode::Strict,
        )
        .map(|_| ())
    };
    run().err().map(|error| format!("{error:#}"))
}

/// The ladder agrees with the physical archive build on `design`: the same acceptance, and the
/// expected words inside both when it rejects.
fn agrees(label: &str, design: &Path, expect: Option<&str>) {
    let archive = archive_build(design);
    let ladder = ladder(design);
    match (&archive, &ladder) {
        (None, None) => {
            assert_eq!(
                expect, None,
                "{label}: the archive build accepts the design"
            );
        }
        (None, Some(ladder)) if foreign_refusal(ladder) => {
            assert_eq!(
                expect, None,
                "{label}: the archive build accepts the design"
            );
        }
        (Some(archive), Some(ladder)) => {
            let expect = expect.unwrap_or_else(|| panic!("{label}: archive rejects: {archive}"));
            assert!(archive.contains(expect), "{label}: archive words {archive}");
            assert!(
                ladder.contains(expect),
                "{label}: the ladder words {ladder} lack {expect:?}"
            );
            assert!(
                !ladder.contains("is not yet composed"),
                "{label}: a named refusal, not the diagnostic words: {ladder}"
            );
        }
        _ => panic!("{label}: archive {archive:?} but ladder {ladder:?}"),
    }
}

/// A named refusal of a check this slice does not own.
fn foreign_refusal(words: &str) -> bool {
    // A script that addresses the whole design is C3a's (T1), whatever the checks that follow.
    (words.contains("addresses the whole design") && words.contains("model validation ("))
        || words.contains("is not yet composed")
            && !words.contains("breakout occupancy")
            && !words.contains("validate_cable_assemblies")
            && !words.contains("validate_fabric_cable_assemblies")
            && !words.contains("binary cable")
}

fn fixture(name: &str) -> std::path::PathBuf {
    root().join("tests/fixtures/verilog").join(name)
}

#[test]
fn a_stock_harness_has_one_operating_configuration_for_all_addressed_legs() {
    for (name, legs, length, left, right, scoped) in [
        ("cable-harness", 4, 3000, "host[1]", "host[3]", false),
        ("multilane-harness", 8, 5000, "l0f[1]", "l1f[3]", false),
        ("cable-harness", 4, 3000, "host[1]", "host[3]", true),
    ] {
        check_stock_harness_requirements(name, legs, length, left, right, scoped);
    }
}

fn stock_harness_requirements(name: &str, clauses: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixture(name), dir.path());
    let manifest = dir.path().join("design.json");
    let mut project: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["constraints"] = json!(["constraints.tcl"]);
    fs::write(&manifest, project.to_string()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), clauses).unwrap();
    dir
}

fn check_stock_harness_requirements(
    name: &str,
    legs: usize,
    length_mm: u64,
    mode_net: &str,
    length_net: &str,
    scoped: bool,
) {
    let dir = stock_harness_requirements(
        name,
        &format!(
            "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {{face[0]}}]\n\
             set_property RT_REQUIRE_MODE eth100 [get_nets {{{mode_net}}}]\n\
             set_property RT_MIN_RATE_BPS 100000000000 [get_nets {{face[2]}}]\n\
             set_property RT_MAX_LENGTH_MM {length_mm} [get_nets {{{length_net}}}]\n"
        ),
    );
    let names = if scoped {
        wrap_repeated_harness(dir.path());
        &["first/harness", "second/harness"][..]
    } else {
        &["harness"][..]
    };
    check_saved_harnesses(dir, names, legs, "eth100", 100_000_000_000, length_mm);
}

fn wrap_repeated_harness(dir: &Path) {
    let source = dir.join("design.v");
    let mut hdl = fs::read_to_string(&source)
        .unwrap()
        .replace("module design;", "module unit;");
    hdl.push_str("\nmodule design; unit second(); unit first(); endmodule\n");
    fs::write(source, hdl).unwrap();
    let tcl = dir.join("constraints.tcl");
    let clauses = fs::read_to_string(&tcl).unwrap();
    fs::write(tcl, format!("current_block unit {{\n{clauses}}}\n")).unwrap();
}

fn resolve_instance_in(
    model: &fabric_model::normalized::Model,
    target: &str,
) -> (
    fabric_model::normalized::TermKey,
    Vec<(
        fabric_model::normalized::TermKey,
        fabric_engine::build::LocalCell,
    )>,
) {
    let mut term = model.root;
    let mut rest = target;
    let mut chain = Vec::new();
    while !rest.is_empty() {
        let (idx, cell, next) = model
            .cells_of(term)
            .iter()
            .enumerate()
            .find_map(|(i, c)| {
                if rest == c.name {
                    Some((i, c, ""))
                } else {
                    rest.strip_prefix(&c.name)
                        .and_then(|tail| tail.strip_prefix('/'))
                        .map(|tail| (i, c, tail))
                }
            })
            .unwrap_or_else(|| panic!("cannot resolve {rest:?} in {target:?}"));
        chain.push((term, fabric_engine::build::LocalCell(idx as u32)));
        term = cell.child;
        rest = next;
    }
    (term, chain)
}

fn check_saved_harnesses(
    dir: tempfile::TempDir,
    names: &[&str],
    legs: usize,
    mode: &str,
    rate_bps: u64,
    length_mm: u64,
) -> fabric_engine::model_store::StoredModel {
    use fabric_engine::{
        build::routes::{harness_unit, ModelSource},
        model_store, term_graph,
    };

    let manifest = dir.path().join("design.json");
    limit_to_one_instance(&manifest);
    let expansions = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let hooks = model_store::physical::ArchiveHooks {
        allow_failed_graph_checks: true,
        ..Default::default()
    };
    let sealed = model_store::physical::build_archive_with(
        &manifest,
        output.path(),
        ConstraintMode::Strict,
        false,
        hooks,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let again = model_store::physical::rebuild_matching_with(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
        hooks,
    )
    .unwrap();
    assert_eq!(
        (&sealed.seal.model_id, &sealed.seal.sha256),
        (&again.model_id, &again.sha256)
    );
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    let source = ModelSource::new(&saved.model, &saved.model);
    if names.len() == 2 && names[0] == "first/harness" {
        let owner = resolve_instance_in(&saved.model, "first").0;
        assert_eq!(resolve_instance_in(&saved.model, "second").0, owner);
        assert_eq!(saved.model.placement_counts[&owner], 2);
    }
    let mut assemblies = Vec::new();
    let mut connections = Vec::new();
    for name in names {
        let (_, chain) = resolve_instance_in(&saved.model, name);
        let path: Vec<_> = chain.into_iter().map(|(_, cell)| cell).collect();
        let actual = harness_unit(&source, &path).unwrap();
        assemblies.extend(actual.routes.cable_assemblies);
        connections.extend(actual.routes.connections);
    }
    assert_eq!(assemblies.len(), names.len());
    assert_eq!(connections.len(), legs * names.len());
    assert_closed_harness_count(&saved, connections.len());
    let classes = term_graph::link_configurations(&saved).unwrap();
    let [actual] = classes.as_slice() else {
        panic!("{classes:?}");
    };
    assert_eq!(actual.cables, names.len() as u128);
    assert_eq!(actual.mode, mode);
    assert_eq!(actual.rate_bps, Some(rate_bps));
    assert_eq!(actual.length_nm, Some(length_mm * 1_000_000));
    if let Some(prefs_val) = saved.producer.get("preference_assessments") {
        let prefs: Vec<fabric_engine::verilog_constraints::PreferenceAssessment> =
            serde_json::from_value(prefs_val.clone()).unwrap();
        if !prefs.is_empty() {
            let expected: Vec<_> = names
                .iter()
                .flat_map(|name| {
                    let prefix = name.strip_suffix("harness").unwrap();
                    [
                        (format!("{prefix}face[0]"), 0),
                        (format!("{prefix}host[1]"), 1),
                    ]
                })
                .collect();
            assert_eq!(
                prefs
                    .iter()
                    .map(|assessment| (assessment.target.clone(), assessment.rank))
                    .collect::<Vec<_>>(),
                expected
            );
            assert!(saved.producer.get("resolution").is_some());
            assert_eq!(saved.optical_budgets().unwrap(), sealed.checks.optical);
        }
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    let expanded = saved.fabric().unwrap();
    assert_eq!(assemblies, expanded.cable_assemblies);
    assert_eq!(connections, expanded.connections);
    saved
}

fn assert_closed_harness_count(saved: &fabric_engine::model_store::StoredModel, links: usize) {
    use fabric_engine::term_graph::local_graph::LocalGraphs;
    use fabric_model::normalized::TermKey;

    let graphs = LocalGraphs::from_physical_model(&saved.model, &saved.graph).unwrap();
    let closed: u128 = graphs
        .ids
        .iter()
        .map(|(&term, &index)| {
            let lanes = graphs.spans[index]
                .views()
                .map(|span| u128::from(span.n) * u128::from(span.outer))
                .sum::<u128>()
                + graphs.terms[index]
                    .ranked_edges
                    .iter()
                    .map(|run| u128::from(run.count()))
                    .sum::<u128>();
            saved.model.placement_counts[&TermKey(u32::try_from(term).unwrap())] * lanes
        })
        .sum();
    assert_eq!(closed, links as u128);
}

#[test]
fn a_harness_selects_one_configuration_across_competing_physical_modes() {
    let required = "set_property RT_REQUIRE_RATE_BPS 50000000000 [get_nets {face[0]}]\n\
                    set_property RT_REQUIRE_MODE second50 [get_nets {host[1]}]\n\
                    set_property RT_MIN_RATE_BPS 50000000000 [get_nets {face[2]}]\n\
                    set_property RT_MAX_LENGTH_MM 3000 [get_nets {host[3]}]\n";
    let baseline = two_mode_harness("", true);
    check_saved_harnesses(baseline, &["harness"], 4, "eth100", 100_000_000_000, 3000);

    let root = two_mode_harness(required, true);
    check_saved_harnesses(root, &["harness"], 4, "second50", 50_000_000_000, 3000);

    let block = two_mode_harness(required, true);
    wrap_repeated_harness(block.path());
    check_saved_harnesses(
        block,
        &["first/harness", "second/harness"],
        4,
        "second50",
        50_000_000_000,
        3000,
    );
}

#[test]
fn a_ranked_harness_reconciles_competing_preferences_across_its_legs() {
    for (preferred, alternative, rate) in [
        ("second50", "eth100", 50_000_000_000),
        ("eth100", "second50", 100_000_000_000),
    ] {
        let clauses = format!(
            "set_property RT_PREFERRED_MODE {{{alternative} {preferred}}} [get_nets {{host[1]}}]\n\
             set_property RT_PREFERRED_MODE {{{preferred} {alternative}}} [get_nets {{face[0]}}]\n"
        );
        let dir = ranked_harness(&clauses);
        check_saved_harnesses(dir, &["harness"], 4, preferred, rate, 3000);

        let repeated = ranked_harness(&clauses);
        wrap_repeated_harness(repeated.path());
        check_saved_harnesses(
            repeated,
            &["first/harness", "second/harness"],
            4,
            preferred,
            rate,
            3000,
        );
    }
}

fn ranked_harness(clauses: &str) -> tempfile::TempDir {
    let dir = two_mode_harness(clauses, true);
    let manifest = dir.path().join("design.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    doc["objectives"] = json!(["RT_PREFERRED_MODE"]);
    fs::write(manifest, doc.to_string()).unwrap();
    dir
}

#[test]
fn a_ranked_harness_keeps_one_counted_default_for_unmentioned_siblings() {
    check_ranked_harness_siblings(false);
}

#[test]
fn a_ranked_harness_keeps_a_wholly_dark_optional_branch_on_its_siblings() {
    check_ranked_harness_siblings(true);
}

#[test]
fn a_wholly_dark_optional_harness_branch_preserves_its_live_lanes() {
    for (name, before, after, legs, length) in [
        ("cable-harness", "i < 4", "i < 3", 3, 3000),
        (
            "multilane-harness",
            "    leaf8 leaf1(.f0(l1f));\n",
            "",
            4,
            5000,
        ),
    ] {
        let dir = stock_harness_requirements(name, "");
        let source = dir.path().join("design.v");
        let hdl = fs::read_to_string(&source).unwrap();
        assert_eq!(hdl.matches(before).count(), 1);
        fs::write(source, hdl.replace(before, after)).unwrap();
        check_saved_harnesses(dir, &["harness"], legs, "eth100", 100_000_000_000, length);
    }
}

fn harness_with_exported_branch() -> tempfile::TempDir {
    let dir = stock_harness_requirements("cable-harness", "");
    let source = dir.path().join("design.v");
    let mut hdl = fs::read_to_string(&source)
        .unwrap()
        .replace("module design;", "module unit(inout wire last_branch);")
        .replace(".b(host)", ".b({last_branch, host[2:0]})")
        .replace("i < 4", "i < 3");
    hdl.push_str(
        "\nmodule design; wire branch; unit inside(.last_branch(branch)); \
             server100 outside(.uplink(branch)); endmodule\n",
    );
    fs::write(source, hdl).unwrap();
    dir
}

#[test]
fn an_exported_harness_branch_keeps_its_path_to_a_mate_above_the_owner() {
    use fabric_engine::{build::paths, verilog};

    let dir = harness_with_exported_branch();
    let manifest = dir.path().join("design.json");
    let built = crate::phys::build(&manifest).unwrap();
    assert_eq!(built.fabric.connections.len(), 4);
    let project = Project::load(&manifest).unwrap();
    let (registry, _) = verilog::read_specifications(&project).unwrap();
    let blocks = Elaborator::default()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let cx = BuildCx::new(&blocks, &registry).unwrap();
    assert_eq!(paths::dangling(&cx).unwrap(), 0);
    assert_eq!(
        paths::closed_flat(&cx).unwrap().values().sum::<u128>(),
        built.fabric.connections.len() as u128
    );
}

#[test]
fn a_fixed_harness_counts_once_when_its_legs_close_in_two_owners() {
    use fabric_engine::{term_graph, term_graph::Val};

    let mut saved = check_saved_harnesses(
        harness_with_exported_branch(),
        &["inside/harness"],
        4,
        "eth100",
        100_000_000_000,
        3000,
    );
    let (harness_ty, chain) = resolve_instance_in(&saved.model, "inside/harness");
    let owner = chain[0].0;
    let region = json!({
        "cable_type": harness_ty.0,
        "axes": [],
        "path": chain.iter().map(|(_, c)| (i64::from(c.0), Vec::<i64>::new())).collect::<Vec<_>>(),
        "mode": "eth100"
    });
    saved.graph.set_term_fact(
        i64::from(owner.0),
        "cable_mode_choices",
        json!({ "regions": [region.clone(), region], "unconnected": null }).to_string(),
    );
    let error = term_graph::link_configurations(&saved)
        .expect_err("a second mode row for one declared cable must fail");
    assert!(
        format!("{error:#}").contains("2 cables on closed paths, 1 in the model"),
        "{error:#}"
    );
}

#[test]
fn a_partly_mated_multilane_branch_is_still_rejected() {
    let dir = stock_harness_requirements("multilane-harness", "");
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let before = "leaf8 leaf1(.f0(l1f))";
    assert_eq!(hdl.matches(before).count(), 1);
    fs::write(
        &source,
        hdl.replace(before, "leaf8 leaf1(.f0({l1f[3:1], loose[0]}))"),
    )
    .unwrap();
    let manifest = dir.path().join("design.json");
    limit_to_one_instance(&manifest);
    let output = tempfile::tempdir().unwrap();
    let error = fabric_engine::model_store::physical::build_archive(
        &manifest,
        output.path(),
        ConstraintMode::Strict,
        false,
    )
    .err()
    .expect("three out of four lanes are not one whole face");
    assert!(
        format!("{error:#}").contains("is partly mated")
            || format!("{error:#}").contains("a passive cable path dangles"),
        "{error:#}"
    );
}

fn check_ranked_harness_siblings(dark_branches: bool) {
    use fabric_engine::{
        build::routes::{harness_unit, ModelSource},
        model_store, term_graph,
    };

    let clauses = "set_property RT_PREFERRED_MODE {second50 eth100} [get_nets {first/host[1]}]\n";
    let dir = ranked_harness(clauses);
    wrap_repeated_harness(dir.path());
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let hdl = if dark_branches {
        hdl.replace("module unit;", "module unit #(parameter ACTIVE=4);")
            .replace("i < 4", "i < ACTIVE")
            .replace(
                "unit second(); unit first();",
                "unit #(.ACTIVE(3)) third(); unit #(.ACTIVE(3)) second(); unit first();",
            )
    } else {
        hdl.replace(
            "unit second(); unit first();",
            "unit third(); unit second(); unit first();",
        )
    };
    fs::write(&source, hdl).unwrap();
    fs::write(dir.path().join("constraints.tcl"), clauses).unwrap();
    let manifest = dir.path().join("design.json");
    limit_to_one_instance(&manifest);
    let expansions = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let hooks = model_store::physical::ArchiveHooks {
        allow_failed_graph_checks: true,
        ..Default::default()
    };
    let sealed = model_store::physical::build_archive_with(
        &manifest,
        output.path(),
        ConstraintMode::Strict,
        false,
        hooks,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let again = model_store::physical::rebuild_matching_with(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
        hooks,
    )
    .unwrap();
    assert_eq!(
        (&sealed.seal.model_id, &sealed.seal.sha256),
        (&again.model_id, &again.sha256)
    );
    dir.close().unwrap();

    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    let prefs: Vec<fabric_engine::verilog_constraints::PreferenceAssessment> =
        serde_json::from_value(saved.producer["preference_assessments"].clone()).unwrap();
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].cable, "first/harness");
    assert!(saved.producer.contains_key("resolution"));
    assert_eq!(saved.optical_budgets().unwrap(), sealed.checks.optical);
    let named = resolve_instance_in(&saved.model, "first").0;
    let default = resolve_instance_in(&saved.model, "second").0;
    assert_ne!(named, default);
    assert_eq!(resolve_instance_in(&saved.model, "third").0, default);
    assert_eq!(saved.model.placement_counts[&default], 2);

    let source = ModelSource::new(&saved.model, &saved.model);
    let mut assemblies = Vec::new();
    let mut connections = Vec::new();
    for name in ["first/harness", "second/harness", "third/harness"] {
        let (_, chain) = resolve_instance_in(&saved.model, name);
        let path: Vec<_> = chain.into_iter().map(|(_, cell)| cell).collect();
        let actual = harness_unit(&source, &path).unwrap();
        assemblies.extend(actual.routes.cable_assemblies);
        connections.extend(actual.routes.connections);
    }
    assert_eq!(connections.len(), if dark_branches { 10 } else { 12 });
    assert_closed_harness_count(&saved, connections.len());
    let actual: BTreeMap<_, _> = term_graph::link_configurations(&saved)
        .unwrap()
        .into_iter()
        .map(|class| ((class.mode, class.rate_bps, class.length_nm), class.cables))
        .collect();
    assert_eq!(
        actual,
        BTreeMap::from([
            (
                ("eth100".into(), Some(100_000_000_000), Some(3_000_000_000)),
                2
            ),
            (
                ("second50".into(), Some(50_000_000_000), Some(3_000_000_000)),
                1
            ),
        ])
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    let expanded = saved.fabric().unwrap();
    assert_eq!(assemblies, expanded.cable_assemblies);
    assert_eq!(connections, expanded.connections);
}

#[test]
fn a_ranked_harness_composes_the_unmentioned_assembly_in_its_own_block() {
    use fabric_engine::{
        build::{
            expand,
            routes::{harness_unit, ModelSource},
        },
        model_store, term_graph,
    };

    let clauses = "set_property RT_PREFERRED_MODE {second50 eth100} [get_nets {host[1]}]\n";
    let dir = ranked_harness(clauses);
    let catalog = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    let leaf = component(&mut specs, "fixture.harness_leaf.v1");
    // Distinct physical faces share a forwarding part so the ordinary global
    // reachability contract holds even though the cable choices are disjoint.
    let pins: Vec<_> = (4..8).map(|index| format!("l{index}")).collect();
    let mut interface = leaf["interfaces"]["f0"].clone();
    interface["binding"]["terminals"] = json!(pins);
    leaf["interfaces"]["f1"] = interface;
    for (index, pin) in pins.iter().enumerate() {
        let mut terminal = leaf["terminals"][index].clone();
        terminal["id"] = json!(pin);
        terminal["logical_index"] = json!(index + 4);
        terminal["lane_group"] = json!("face1");
        leaf["terminals"].as_array_mut().unwrap().push(terminal);
    }
    leaf["lane_groups"].as_array_mut().unwrap().push(json!({
        "id": "face1",
        "terminals": pins,
    }));
    let mut cage = leaf["port_capacity_partitions"][0].clone();
    cage["id"] = json!("cage1");
    for (slice, pin) in cage["slices"].as_array_mut().unwrap().iter_mut().zip(&pins) {
        slice["terminal"] = json!(pin);
    }
    leaf["port_capacity_partitions"]
        .as_array_mut()
        .unwrap()
        .push(cage);
    let mut transceiver = leaf["transceivers"][0].clone();
    transceiver["id"] = json!("xcvr1");
    transceiver["partition"] = json!("cage1");
    transceiver["port_index"] = json!(1);
    leaf["transceivers"]
        .as_array_mut()
        .unwrap()
        .push(transceiver);
    fs::write(catalog, specs.to_string()).unwrap();
    let source = dir.path().join("design.v");
    let mut hdl = fs::read_to_string(&source)
        .unwrap()
        .replace("inout wire [3:0] f0)", "inout wire [3:0] f0, f1)")
        .replace("leaf(.f0(face))", "leaf(.f0(face), .f1(other_face))");
    let end = hdl.rfind("endmodule").expect("the end of the top module");
    hdl.insert_str(
        end,
        r#"
    wire [3:0] other_face, other_host;
    mpo8_lc4 other_harness(.a(other_face), .b(other_host));
    genvar j;
    generate for (j = 0; j < 4; j = j + 1) begin: other_hosts
        server100 server(.uplink(other_host[j]));
    end endgenerate
"#,
    );
    fs::write(&source, hdl).unwrap();
    let manifest = dir.path().join("design.json");
    limit_to_one_instance(&manifest);
    let expansions = model_store::flat_expansions_on_this_thread();
    let placement_listings = expand::placement_listings();
    let output = tempfile::tempdir().unwrap();
    let hooks = model_store::physical::ArchiveHooks {
        allow_failed_graph_checks: true,
        ..Default::default()
    };
    let sealed = model_store::physical::build_archive_with(
        &manifest,
        output.path(),
        ConstraintMode::Strict,
        false,
        hooks,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let again = model_store::physical::rebuild_matching_with(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
        hooks,
    )
    .unwrap();
    assert_eq!(
        (&sealed.seal.sha256, &sealed.seal.model_id),
        (&again.sha256, &again.model_id)
    );
    dir.close().unwrap();

    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    let prefs: Vec<fabric_engine::verilog_constraints::PreferenceAssessment> =
        serde_json::from_value(saved.producer["preference_assessments"].clone()).unwrap();
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].cable, "harness");
    assert!(saved.producer.contains_key("resolution"));
    let source = ModelSource::new(&saved.model, &saved.model);
    let mut assemblies = Vec::new();
    let mut connections = Vec::new();
    for name in ["harness", "other_harness"] {
        let (_, chain) = resolve_instance_in(&saved.model, name);
        let path: Vec<_> = chain.into_iter().map(|(_, cell)| cell).collect();
        let actual = harness_unit(&source, &path).unwrap();
        assemblies.extend(actual.routes.cable_assemblies);
        connections.extend(actual.routes.connections);
    }
    assert_eq!(connections.len(), 8);
    assert_closed_harness_count(&saved, connections.len());
    let actual: BTreeMap<_, _> = term_graph::link_configurations(&saved)
        .unwrap()
        .into_iter()
        .map(|mode| ((mode.mode, mode.rate_bps, mode.length_nm), mode.cables))
        .collect();
    assert_eq!(
        actual,
        BTreeMap::from([
            (
                ("eth100".into(), Some(100_000_000_000), Some(3_000_000_000)),
                1
            ),
            (
                ("second50".into(), Some(50_000_000_000), Some(3_000_000_000)),
                1
            ),
        ])
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    assert_eq!(expand::placement_listings(), placement_listings);
    let expanded = saved.fabric().unwrap();
    assert_eq!(assemblies, expanded.cable_assemblies);
    assert_eq!(connections, expanded.connections);
}

#[test]
fn a_ranked_harness_composes_with_independent_reachability_domains() {
    use fabric_engine::{
        build::{
            domains,
            hop_bound::HopClause,
            routes::{harness_unit, ModelSource},
        },
        model_store, term_graph,
    };
    use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};
    use fabric_verilog::constraints::ConstraintProperty;

    let clauses = r#"
set_property RT_PREFERRED_MODE {second50 eth100} [get_nets {host[1]}]
create_network_domain first
create_network_domain second
set first_members [list]
set second_members [list]
foreach i {0 1 2 3} {
    set first_members [concat $first_members [get_pins [format {hosts[%d]/server/uplink} $i]]]
    set second_members [concat $second_members [get_pins [format {other_hosts[%d]/server/uplink} $i]]]
}
set_property RT_REACHABILITY_TERMINALS $first_members [get_domains first]
set_property RT_REACHABILITY_TERMINALS $second_members [get_domains second]
"#;
    let dir = ranked_harness(clauses);
    let source = dir.path().join("design.v");
    let mut hdl = fs::read_to_string(&source).unwrap();
    let end = hdl.rfind("endmodule").unwrap();
    hdl.insert_str(
        end,
        r#"
    wire [3:0] other_face, other_host;
    harness_leaf other_leaf(.f0(other_face));
    mpo8_lc4 other_harness(.a(other_face), .b(other_host));
    genvar j;
    generate for (j = 0; j < 4; j = j + 1) begin: other_hosts
        server100 server(.uplink(other_host[j]));
    end endgenerate
"#,
    );
    fs::write(&source, hdl).unwrap();
    let manifest = dir.path().join("design.json");
    let baseline = crate::phys::build(&manifest).unwrap();
    fabric_engine::native_reachability_scope_contract(&baseline.fabric).unwrap();
    assert_eq!(baseline.fabric.required_reachability_domains.len(), 2);
    assert!(baseline
        .fabric
        .required_reachability_domains
        .values()
        .all(|members| members.len() == 4));

    let constraint_path = dir.path().join("constraints.tcl");
    let incomplete = clauses.replace("foreach i {0 1 2 3}", "foreach i {0 1 2}");
    let key = "explicit reachability domains omit NIC terminals: ";
    let expected = "2 NIC terminals are in no domain, the first is hosts[3]/server/nic0";

    let cap = |hops| format!("{clauses}set_property RT_MAX_HOP_COUNT {hops} [get_domains first]\n");
    fs::write(&constraint_path, cap(4)).unwrap();
    model_store::physical::build_archive(
        &manifest,
        tempfile::tempdir().unwrap().path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    fs::write(&constraint_path, cap(3)).unwrap();
    limit_to_one_instance(&manifest);
    let expansions = model_store::flat_expansions_on_this_thread();
    let listings = fabric_engine::build::expand::placement_listings();
    let rejected = model_store::physical::build_archive(
        &manifest,
        tempfile::tempdir().unwrap().path(),
        ConstraintMode::Strict,
        false,
    )
    .err()
    .expect("the same four-leg assembly needs four graph-edge hops");
    assert!(
        failure(&rejected)
            .to_string()
            .contains("4 graph-edge hops, exceeding 3"),
        "{rejected:#}"
    );
    fs::write(&constraint_path, &incomplete).unwrap();
    let actual = format!(
        "{:#}",
        model_store::physical::build_archive(
            &manifest,
            tempfile::tempdir().unwrap().path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .unwrap()
    );
    assert_eq!(
        actual
            .split_once(key)
            .expect("missing native domain fault")
            .1,
        expected
    );

    fs::write(&constraint_path, cap(100)).unwrap();
    let output = tempfile::tempdir().unwrap();
    let hooks = model_store::physical::ArchiveHooks {
        allow_failed_graph_checks: true,
        ..Default::default()
    };
    let sealed = model_store::physical::build_archive_with(
        &manifest,
        output.path(),
        ConstraintMode::Strict,
        false,
        hooks,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let again = model_store::physical::rebuild_matching_with(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
        hooks,
    )
    .unwrap();
    assert_eq!(
        (&sealed.seal.sha256, &sealed.seal.model_id),
        (&again.sha256, &again.model_id)
    );
    dir.close().unwrap();

    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let stored = model_store::physical::load_for_graph(&db).unwrap();
    let bounds: Vec<fabric_engine::build::hop_bound::HopFact> = serde_json::from_str(
        stored
            .graph
            .term_fact(i64::from(stored.model.root.0), "hop_bounds")
            .unwrap(),
    )
    .unwrap();
    let [first, second] = bounds.as_slice() else {
        panic!("expected both independent domains: {bounds:?}");
    };
    assert_eq!(
        (&*first.scope, first.max, first.terminals),
        ("domain:first", 100, 4)
    );
    let constraints_decl: fabric_verilog::constraints::ConstraintSet = serde_json::from_value(
        term_graph::producer_fact(&stored, "constraints")
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let authored_cap = constraints_decl
        .obligations
        .iter()
        .find(|clause| clause.property == ConstraintProperty::MaxHopCount)
        .map(HopClause::from)
        .unwrap();
    assert!(first.clauses.contains(&authored_cap), "{first:?}");
    assert_eq!(
        (&*second.scope, second.max, second.terminals),
        ("domain:second", u32::MAX, 4)
    );
    let source = ModelSource::new(&stored.model, &stored.model);
    let mut assemblies = Vec::new();
    let mut connections = Vec::new();
    for name in ["harness", "other_harness"] {
        let (_, chain) = resolve_instance_in(&stored.model, name);
        let path: Vec<_> = chain.into_iter().map(|(_, cell)| cell).collect();
        let actual = harness_unit(&source, &path).unwrap();
        assemblies.extend(actual.routes.cable_assemblies);
        connections.extend(actual.routes.connections);
    }
    assert_eq!(assemblies, baseline.fabric.cable_assemblies);
    assert_eq!(connections, baseline.fabric.connections);
    assert_closed_harness_count(&stored, connections.len());
    for (name, expected) in &baseline.fabric.required_reachability_domains {
        let (reference, members) = domains::inspect_domain(&stored.model, &stored.model, name, 4)
            .unwrap()
            .expect("missing independent saved domain");
        assert_eq!(&reference.name, name);
        let mut expected = expected.clone();
        expected.sort_unstable();
        assert_eq!(members, expected);
    }
    assert_eq!(
        stored.producer["preference_assessments"],
        baseline.stored.producer["preference_assessments"]
    );
    assert_eq!(
        stored.producer["resolution"],
        baseline.stored.producer["resolution"]
    );
    let actual: BTreeMap<_, _> = term_graph::link_configurations(&stored)
        .unwrap()
        .into_iter()
        .map(|mode| ((mode.mode, mode.rate_bps, mode.length_nm), mode.cables))
        .collect();
    assert_eq!(
        actual,
        BTreeMap::from([
            (
                ("eth100".into(), Some(100_000_000_000), Some(3_000_000_000)),
                1
            ),
            (
                ("second50".into(), Some(50_000_000_000), Some(3_000_000_000)),
                1
            ),
        ])
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    assert_eq!(fabric_engine::build::expand::placement_listings(), listings);

    let expanded = stored.fabric().unwrap();
    let (graph, _dir) = fabric_verify::generators::build_graph_from_def_with_scope(
        &expanded,
        fabric_engine::native_reachability_scope_contract(&expanded).unwrap(),
    )
    .unwrap();
    let (expected_checks, _) = with_design_validation(
        DesignCheckInputs {
            fabric: &expanded,
            producer: &stored.disclosures().unwrap(),
        },
        graph,
        Default::default(),
        |report| Ok(json!(report.into_display_report()?.checks())),
    )
    .unwrap();
    assert_eq!(json!(sealed.checks.report.checks()), expected_checks);
}

fn ranked_harness_and_binary() -> tempfile::TempDir {
    let dir =
        ranked_harness("set_property RT_PREFERRED_MODE {second50 eth100} [get_nets {host[1]}]\n");
    let catalog = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    let server = component(&mut specs, "fixture.server100.v1").clone();
    let leaf = component(&mut specs, "fixture.harness_leaf.v1");
    let mut terminal = server["terminals"][0].clone();
    terminal["id"] = json!("solo");
    terminal["logical_index"] = json!(4);
    leaf["terminals"].as_array_mut().unwrap().push(terminal);
    let mut interface = server["interfaces"]["uplink"].clone();
    interface["binding"]["terminals"] = json!(["solo"]);
    leaf["interfaces"]["solo"] = interface;
    let mut patch_catalog: Value = serde_json::from_slice(
        &fs::read(fixture("single-panel-route").join("devices.json")).unwrap(),
    )
    .unwrap();
    let patch = component(&mut patch_catalog, "spr.patch.v1");
    patch["id"] = json!("fixture.binary_patch.v1");
    patch["modes"] = server["modes"].clone();
    for terminal in patch["terminals"].as_array_mut().unwrap() {
        terminal["modes"] = server["terminals"][0]["modes"].clone();
    }
    specs["components"]
        .as_array_mut()
        .unwrap()
        .push(patch.clone());
    fs::write(catalog, specs.to_string()).unwrap();
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source)
        .unwrap()
        .replace(
            "inout wire [3:0] f0);",
            "inout wire [3:0] f0, inout wire solo);",
        )
        .replace(
            "module design;",
            r#"
(* blackbox, rt_spec="fixture.binary_patch.v1" *) module binary_patch(inout wire a,b); endmodule
module design;"#,
        )
        .replace(
            "harness_leaf leaf(.f0(face));",
            r#"
    wire extra, link;
    harness_leaf leaf(.f0(face),.solo(extra));
    binary_patch ordinary(.a(extra),.b(link));
    server100 spare(.uplink(link));"#,
        );
    fs::write(source, hdl).unwrap();
    dir
}

#[test]
fn a_ranked_harness_keeps_a_closed_binary_cables_default() {
    check_ranked_harness_and_binary("", "eth100");
}

fn check_ranked_harness_and_binary(clauses: &str, binary_mode: &str) {
    use fabric_engine::{
        build::{
            expand,
            routes::{cable_connections, harness_unit, ModelSource},
        },
        model_store, term_graph,
    };

    let dir = ranked_harness_and_binary();
    let script = dir.path().join("constraints.tcl");
    let mut constraints = fs::read_to_string(&script).unwrap();
    constraints.push_str(clauses);
    fs::write(script, constraints).unwrap();
    let manifest = dir.path().join("design.json");
    limit_to_one_instance(&manifest);
    let expansions = model_store::flat_expansions_on_this_thread();
    let listed = expand::placement_listings();
    let output = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &manifest,
        output.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    assert_eq!(sealed.checks.optical.classes.len(), 1);
    assert_eq!(sealed.checks.optical.classes[0].links, 1);
    let replay_dir = tempfile::tempdir().unwrap();
    let again = model_store::physical::rebuild_matching(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&sealed.seal.model_id, &sealed.seal.sha256),
        (&again.model_id, &again.sha256)
    );
    dir.close().unwrap();

    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    let prefs: Vec<fabric_engine::verilog_constraints::PreferenceAssessment> =
        serde_json::from_value(saved.producer["preference_assessments"].clone()).unwrap();
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].cable, "harness");
    assert!(saved.producer.contains_key("resolution"));
    let source = ModelSource::new(&saved.model, &saved.model);
    let chain = |name| {
        resolve_instance_in(&saved.model, name)
            .1
            .into_iter()
            .map(|(_, cell)| cell)
            .collect::<Vec<_>>()
    };
    let assembly = harness_unit(&source, &chain("harness")).unwrap();
    assert_eq!(assembly.routes.cable_assemblies.len(), 1);
    let mut connections = assembly.routes.connections;
    connections.extend(cable_connections(&source, &chain("ordinary")).unwrap());
    assert_eq!(connections.len(), 5);
    assert_closed_harness_count(&saved, connections.len());
    assert_eq!(saved.optical_budgets().unwrap(), sealed.checks.optical);

    let binary_rate = match binary_mode {
        "eth100" => 100_000_000_000,
        "second50" => 50_000_000_000,
        other => panic!("unexpected mode {other}"),
    };
    let mut expected = BTreeMap::<_, u128>::new();
    *expected
        .entry((
            "second50".to_owned(),
            Some(50_000_000_000u64),
            Some(3_000_000_000u64),
        ))
        .or_default() += 1;
    *expected
        .entry((
            binary_mode.to_owned(),
            Some(binary_rate),
            Some(1_000_000_000u64),
        ))
        .or_default() += 1;
    let actual: BTreeMap<_, _> = term_graph::link_configurations(&saved)
        .unwrap()
        .into_iter()
        .map(|mode| ((mode.mode, mode.rate_bps, mode.length_nm), mode.cables))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    assert_eq!(expand::placement_listings(), listed);

    let expanded = saved.fabric().unwrap();
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(expanded.clone()))
        .unwrap();
    assert_eq!(assembly.routes.cable_assemblies, expanded.cable_assemblies);
    assert_eq!(connections, expanded.connections);
}

#[test]
fn a_ranked_harness_still_requires_the_binary_cable_to_close_in_its_owner() {
    use fabric_engine::{model_store, term_graph::Val};
    use fabric_model::normalized::Table;

    let dir = ranked_harness_and_binary();
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source)
        .unwrap()
        .replace(
            "module design;",
            "module lead(inout wire a,b); binary_patch cable(.a(a),.b(b)); endmodule\nmodule design;",
        )
        .replace("binary_patch ordinary(", "lead ordinary(");
    fs::write(source, hdl).unwrap();
    let manifest = dir.path().join("design.json");
    limit_to_one_instance(&manifest);
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive_with(
        &manifest,
        archive.path(),
        ConstraintMode::Strict,
        false,
        model_store::physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let stored = model_store::physical::load_for_graph(&db).unwrap();
    let configs = crate::phys::link_configurations_of(&stored);
    let check_mode = |path: &str, expected: &str| {
        assert_eq!(
            configs.get(path).map(|c| c.mode.as_str()),
            Some(expected),
            "saved mode for {path}: {configs:?}"
        );
    };
    check_mode("ordinary/cable", "eth100");
    check_mode("harness", "second50");
    assert_eq!(
        stored
            .model
            .rows
            .iter()
            .filter(|(key, row)| {
                key.table == Table::Cables
                    && row.get("cable_type").and_then(Value::as_str) == Some("binary_patch")
            })
            .count(),
        1
    );
    assert_eq!(stored.fabric().unwrap().connections.len(), 5);
}

#[test]
fn a_ranked_harness_preserves_the_requirement_on_a_named_binary_cable() {
    check_ranked_harness_and_binary(
        "set_property RT_REQUIRE_MODE second50 [get_nets extra]\n\
         set_property RT_REQUIRE_RATE_BPS 50000000000 [get_nets link]\n",
        "second50",
    );
}

#[test]
fn a_ranked_harness_rejects_incompatible_requirements_on_the_named_binary_cable() {
    let dir = ranked_harness_and_binary();
    let script = dir.path().join("constraints.tcl");
    let mut constraints = fs::read_to_string(&script).unwrap();
    constraints.push_str(
        "set_property RT_REQUIRE_MODE second50 [get_nets extra]\n\
         set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets link]\n",
    );
    fs::write(script, constraints).unwrap();
    let manifest = dir.path().join("design.json");
    limit_to_one_instance(&manifest);
    let archive = tempfile::tempdir().unwrap();
    let native = fabric_engine::model_store::physical::build_archive(
        &manifest,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .err()
    .unwrap();
    assert!(format!("{native:#}").contains("ordinary"), "{native:#}");
}

fn two_mode_harness(clauses: &str, last_common_lane_accepts_both: bool) -> tempfile::TempDir {
    let dir = stock_harness_requirements("cable-harness", clauses);
    let catalog = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    for id in [
        "fixture.harness_leaf.v1",
        "fixture.server100.v1",
        "fixture.mpo8_lc4.v1",
    ] {
        let part = component(&mut specs, id);
        let mut alternative = part["modes"][0].clone();
        alternative["id"] = json!("second50");
        alternative["rate_bps"]["literal"] = json!(50_000_000_000u64);
        part["modes"].as_array_mut().unwrap().push(alternative);
        for terminal in part["terminals"].as_array_mut().unwrap() {
            if last_common_lane_accepts_both
                || id != "fixture.harness_leaf.v1"
                || terminal["id"] != "l3"
            {
                terminal["modes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("second50"));
            }
        }
    }
    fs::write(catalog, specs.to_string()).unwrap();
    dir
}

#[test]
fn a_harness_cannot_select_a_mode_excluded_by_any_leg() {
    let alternate = "set_property RT_REQUIRE_MODE second50 [get_nets {host[1]}]\n";
    let other_rate = "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {face[0]}]\n";
    for (rules, both, targets) in [
        (
            format!("{alternate}{other_rate}"),
            true,
            &["host[1]", "face[0]"][..],
        ),
        (alternate.to_owned(), false, &["host[1]"][..]),
    ] {
        let dir = two_mode_harness(&rules, both);
        let manifest = dir.path().join("design.json");
        limit_to_one_instance(&manifest);
        let error = fabric_engine::model_store::physical::build_archive(
            &manifest,
            tempfile::tempdir().unwrap().path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("physical harness candidates must satisfy all addressed legs");
        let actual = failure(&error);
        for &target in targets {
            assert!(actual
                .diagnostics
                .iter()
                .flat_map(|d| &d.obligations)
                .any(|obligation| obligation.target == target));
        }
    }
}

#[test]
fn stock_harness_requirements_fail_on_the_whole_assembly() {
    let required = "set_property RT_REQUIRE_MODE eth100 [get_nets {face[0]}]\n";
    for (clause, target) in [
        ("RT_REQUIRE_MODE eth200", "host[1]"),
        ("RT_REQUIRE_RATE_BPS 200000000000", "host[2]"),
        ("RT_MIN_RATE_BPS 200000000000", "host[3]"),
        ("RT_MAX_LENGTH_MM 2999", "host[3]"),
    ] {
        let dir = stock_harness_requirements(
            "cable-harness",
            &format!("{required}set_property {clause} [get_nets {{{target}}}]\n"),
        );
        let manifest = dir.path().join("design.json");
        limit_to_one_instance(&manifest);
        let actual = fabric_engine::model_store::physical::build_archive(
            &manifest,
            tempfile::tempdir().unwrap().path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("the whole harness must fail the addressed requirement");
        let f = failure(&actual);
        assert!(f.to_string().contains("harness"), "{f}");
        assert!(f
            .diagnostics
            .iter()
            .flat_map(|d| &d.obligations)
            .any(|obligation| obligation.target == target));
    }
}

#[test]
fn the_harness_and_cable_fixtures_pass_the_ladder_as_they_pass_the_flat_build() {
    for name in [
        "cable-harness",
        "multilane-harness",
        "partial-plug",
        "spine-lead-panel",
        "binary-cable-shuffle",
        "authored-copper",
        "carrier-face",
    ] {
        agrees(name, &fixture(name).join("design.v"), None);
    }
    for name in ["designer-shuffle", "dual-rail-clos", "striped-planes"] {
        agrees(
            name,
            &root().join("examples/designs").join(name).join("design.v"),
            None,
        );
    }
}

// ---- RT-ARCH-960: terminal ends by context ----

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// `rows` rows of `per_row` racks (one part type `st_rack`); only the first rack of the first row
/// is fed by a cord, through the row's port `ac0`. One part type placed with different ends.
fn staged_partial_racks(rows: usize, per_row: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&root().join("examples/designs/site-to-die"), dir.path());
    let source = dir.path().join("design.v");
    let text = fs::read_to_string(&source).unwrap();
    let at = text
        .find("// ---- Devices ----")
        .expect("the devices marker");
    fs::write(
        &source,
        format!(
            "{}\n(* blackbox, rt_spec = \"site-to-die.tor.v1\" *)\n\
             module st_tor(inout wire [2:0] p, input wire ac); endmodule\n\n\
             (* rt_spec = \"site-to-die.rack.v1\" *)\n\
             module st_rack(input wire ac);\n    \
             wire tor_ac, out2;\n    wire [2:0] p;\n    \
             st_tor tor(.p(p), .ac(tor_ac));\n    \
             st_cord tor_cord(.a(out2), .b(tor_ac));\n    \
             st_pdu pdu(.feed(ac), .out2(out2));\nendmodule\n\n\
             module st_row(input wire ac0);\n    \
             st_rack first(.ac(ac0));\n    genvar i;\n    \
             for (i = 1; i < {per_row}; i = i + 1) begin : racks\n        \
             st_rack rack(.ac());\n    end\nendmodule\n\n\
             module design;\n    wire feed_out, rack_ac;\n    \
             st_feed feed(.out(feed_out));\n    \
             st_cord_utility #(.LENGTH_MM(2000)) cord(.a(feed_out), .b(rack_ac));\n    \
             st_row first_row(.ac0(rack_ac));\n    genvar r;\n    \
             for (r = 1; r < {rows}; r = r + 1) begin : rows\n        \
             st_row row(.ac0());\n    end\nendmodule\n",
            &text[..at]
        ),
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        r#"{"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
            "include_dirs": [], "library_dirs": [], "defines": {},
            "specifications": ["connectors.json", "site-and-network.json", "power.json",
                               "recovery.json"],
            "constraints": ["constraints.tcl"], "parameters": {}, "parameter_domains": {},
            "objectives": []}"#,
    )
    .unwrap();
    fs::write(dir.path().join("constraints.tcl"), "# no constraints\n").unwrap();
    dir
}

/// The contexts of the term whose name contains `name`: (ends below, placements) in ordinal order,
/// from the blocks alone (no flat build), and the seconds the derivation took.
fn end_contexts_of(design: &Path, name: &str) -> (Vec<(usize, u128)>, u128, f64) {
    let started = std::time::Instant::now();
    let project = Project::load(design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.limits.max_expansion = 1_000_000_000;
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let cx = BuildCx::new(&blocks, &registry).unwrap();
    let ends = fabric_engine::build::terminal_ends::terminal_end_contexts(&cx)
        .expect("the ends derive")
        .expect("the design has terminal ends");
    let ids = cx.ids();
    let term = ids
        .keys()
        .find(|term| ids.name(*term).contains(name))
        .expect("the term");
    let list = ends.contexts(term).expect("the term has contexts");
    let placements = ids.block(term).placements;
    // The same contexts as a variant table: every weight is its count by edges, and the weights
    // of a term add up to its placements.
    let all: Vec<u128> = ids.keys().map(|t| ids.block(t).placements).collect();
    ends.variant_table(all.len())
        .check(&all)
        .expect("the variant table counts every term's placements");
    (
        list.iter()
            .map(|context| (context.ends.len(), context.weight))
            .collect(),
        placements,
        started.elapsed().as_secs_f64(),
    )
}

/// One part type placed with different ends has one context per distinct set, each counted by its
/// edges, and the weights add up to the placements of the type, at any size: 10^7 placements are
/// counted in seconds, because the work is the distinct (term, context) pairs and never the
/// placements.
#[test]
fn a_part_type_placed_with_different_ends_has_one_context_per_distinct_set_by_counting() {
    let small = staged_partial_racks(3, 4);
    let (contexts, placements, _) = end_contexts_of(&small.path().join("design.v"), "st_rack");
    assert_eq!(placements, 12);
    assert_eq!(
        contexts.iter().map(|c| c.1).sum::<u128>(),
        12,
        "{contexts:?}"
    );
    assert_eq!(contexts.len(), 2, "{contexts:?}");
    // Every rack has its own cord ends (2); the fed one has the feed's end besides.
    let most = contexts.iter().map(|c| c.0).max().unwrap();
    let fed: Vec<_> = contexts.iter().filter(|c| c.0 == most).collect();
    assert_eq!(fed.len(), 1, "{contexts:?}");
    assert_eq!(fed[0].1, 1, "one rack has the cord");
    assert_eq!(contexts.iter().map(|c| c.0).min().unwrap() + 1, most);
    // 3163 x 3163 = 10_004_569 placements.
    let large = staged_partial_racks(3163, 3163);
    let (contexts, placements, seconds) =
        end_contexts_of(&large.path().join("design.v"), "st_rack");
    assert_eq!(placements, 3163 * 3163);
    assert_eq!(contexts.iter().map(|c| c.1).sum::<u128>(), placements);
    assert_eq!(contexts.len(), 2, "{contexts:?}");
    assert!(
        seconds < 60.0,
        "took {seconds}s for {placements} placements"
    );
}

// ---- breakouts (the designs of verilog_breakouts.rs) ----

const LIBRARY: &str = r#"
(* blackbox, rt_spec = "fixture.breakout_leaf.v1" *)
module leaf_switch(inout wire p0, inout wire p1, inout wire [3:0] b0, inout wire [3:0] b1); endmodule
(* blackbox, rt_spec = "fixture.server100.v1" *)
module server100(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.server200.v1" *)
module server200(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.server400.v1" *)
module server400(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.server_ib100.v1" *)
module server_ib100(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.fiber100.v1" *)
module fiber100(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.fiber200.v1" *)
module fiber200(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.fiber400.v1" *)
module fiber400(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.fiber_ib100.v1" *)
module fiber_ib100(inout wire a, b); endmodule
"#;

/// Four 100G hosts on cage 0's branches; one 400G host on cage 1's parent.
const BASELINE: &str = r#"
module design;
    wire [3:0] host, port;
    wire big_host, big_port;
    leaf_switch leaf(.p1(big_port), .b0(port));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: hosts
        server100 server(.uplink(host[i]));
        fiber100 cable(.a(host[i]), .b(port[i]));
    end endgenerate
    server400 big(.uplink(big_host));
    fiber400 big_cable(.a(big_host), .b(big_port));
endmodule
"#;

fn mode(id: &str, protocol: &str, gbps: u64) -> Value {
    json!({"id": id, "protocol": protocol, "rate_bps": {"literal": gbps * 1_000_000_000}})
}

fn source() -> Value {
    json!({"title": "Illustrative breakout fixture", "reference": "fixture", "revision": "1"})
}

fn link(terminals: &[&str], required: bool) -> Value {
    json!({"direction": "inout", "granularity": "link",
           "binding": {"kind": "fixed", "terminals": terminals}, "required": required})
}

fn all_modes() -> Vec<Value> {
    vec![
        mode("eth100", "ethernet", 100),
        mode("eth200", "ethernet", 200),
        mode("eth400", "ethernet", 400),
        mode("eth800", "ethernet", 800),
        mode("ib100", "infiniband", 100),
    ]
}

fn leaf() -> Value {
    let mut terminals = Vec::new();
    let mut index = 0;
    for cage in 0..2 {
        terminals.push(json!({"id": format!("p{cage}"), "logical_index": index,
            "modes": ["eth400"], "connector": "LcDuplex"}));
        index += 1;
        for branch in 0..4 {
            terminals.push(
                json!({"id": format!("p{cage}_{branch}"), "logical_index": index,
                "modes": ["eth100"], "connector": "LcDuplex"}),
            );
            index += 1;
        }
    }
    let branches =
        |cage: usize| -> Vec<String> { (0..4).map(|b| format!("p{cage}_{b}")).collect() };
    let b0: Vec<&str> = ["p0_0", "p0_1", "p0_2", "p0_3"].to_vec();
    let b1: Vec<&str> = ["p1_0", "p1_1", "p1_2", "p1_3"].to_vec();
    json!({
        "id": "fixture.breakout_leaf.v1", "revision": "1", "kind": "switch",
        "switch_tier": "leaf", "source": source(),
        "interfaces": {"p0": link(&["p0"], false), "p1": link(&["p1"], false),
                       "b0": link(&b0, false), "b1": link(&b1, false)},
        "terminals": terminals,
        "modes": all_modes(),
        "breakouts": [
            {"id": "cage0", "upstream": "p0", "downstream": branches(0)},
            {"id": "cage1", "upstream": "p1", "downstream": branches(1)}
        ],
        // No capacity partition: its check is `validate_port_partitions`, not occupancy.
        "port_capacity_partitions": [],
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

fn server(id: &str, mode_id: &str) -> Value {
    json!({
        "id": id, "revision": "1", "kind": "computer", "source": source(),
        "interfaces": {"uplink": link(&["nic0"], true)},
        "terminals": [{"id": "nic0", "logical_index": 0, "modes": [mode_id], "connector": "LcDuplex"}],
        "modes": all_modes(),
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

fn fiber(id: &str, mode_id: &str) -> Value {
    json!({
        "id": id, "revision": "1", "kind": "cable", "source": source(),
        "interfaces": {"a": link(&["a"], true), "b": link(&["b"], true)},
        "terminals": [{"id": "a", "modes": [mode_id], "connector": "LcDuplex"},
                      {"id": "b", "modes": [mode_id], "connector": "LcDuplex"}],
        "modes": all_modes(),
        "cable": {"medium": "fiber", "positions": {"literal": 2}},
        "facts": {"length": {"value": {"literal": 3000}, "unit": "millimeters"}}
    })
}

fn specifications() -> Value {
    json!({"format": "computwin.specifications.v1", "components": [
        leaf(),
        server("fixture.server100.v1", "eth100"),
        server("fixture.server200.v1", "eth200"),
        server("fixture.server400.v1", "eth400"),
        server("fixture.server_ib100.v1", "ib100"),
        fiber("fixture.fiber100.v1", "eth100"),
        fiber("fixture.fiber200.v1", "eth200"),
        fiber("fixture.fiber400.v1", "eth400"),
        fiber("fixture.fiber_ib100.v1", "ib100"),
    ]})
}

fn component<'a>(specs: &'a mut Value, id: &str) -> &'a mut Value {
    specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap()
}

fn stage(body: &str, change: impl FnOnce(&mut Value)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut specs = specifications();
    change(&mut specs);
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), format!("{LIBRARY}{body}")).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    dir
}

fn widen(specs: &mut Value) {
    let leaf = component(specs, "fixture.breakout_leaf.v1");
    for terminal in leaf["terminals"].as_array_mut().unwrap() {
        if terminal["id"].as_str().unwrap().starts_with("p0_") {
            terminal["modes"] = json!(["eth100", "eth200"]);
        }
    }
    leaf["port_capacity_partitions"] = json!([]);
}

fn at_200(count: usize) -> String {
    BASELINE
        .replace(
            "for (i = 0; i < 4; i = i + 1) begin: hosts",
            &format!("for (i = 0; i < {count}; i = i + 1) begin: hosts"),
        )
        .replace("server100 server", "server200 server")
        .replace("fiber100 cable", "fiber200 cable")
}

#[test]
fn a_multimode_breakout_cable_uses_the_rate_admitted_by_its_peer() {
    use fabric_engine::model_store::physical;
    for (branches, fast, rejected_total) in [
        (4, 0, None),
        (4, 4, Some(800_000_000_000u64)),
        (3, 1, None),
        (4, 2, Some(600_000_000_000)),
    ] {
        let design = BASELINE
            .replace("i < 4", &format!("i < {branches}"))
            .replace(
                "server100 server(.uplink(host[i]));",
                &format!(
                    "if (i < {fast}) begin: fast_peer server200 server(.uplink(host[i])); end
                 else begin: slow_peer server100 server(.uplink(host[i])); end"
                ),
            );
        let source = stage(&design, |specs| {
            widen(specs);
            let cable = component(specs, "fixture.fiber100.v1");
            for face in cable["terminals"].as_array_mut().unwrap() {
                face["modes"] = json!(["eth100", "eth200"]);
            }
        });
        let manifest = source.path().join("design.json");
        let expected_error = rejected_total
            .map(|rate| format!("configured branch rates total {rate} bit/s exceed 400000000000"));
        let archive = tempfile::tempdir().unwrap();
        let actual = physical::build_archive_with(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
            physical::ArchiveHooks {
                allow_failed_graph_checks: true,
                ..Default::default()
            },
        );
        if let Some(words) = &expected_error {
            let explanation = format!("{:#}", actual.err().expect("oversubscribed cage"));
            assert!(explanation.contains(words), "{explanation}");
        } else {
            actual.unwrap();
            let (_, db) = physical::open_archive(archive.path()).unwrap();
            let saved = physical::load_for_graph(&db).unwrap();
            let mut configured = BTreeMap::new();
            saved_branch_modes(&saved, saved.model.root, "", &mut configured);
            for i in 0..branches {
                assert_eq!(
                    configured[&format!("hosts[{i}]/cable")].rate_bps,
                    Some(if i < fast {
                        200_000_000_000
                    } else {
                        100_000_000_000
                    })
                );
            }
        }
    }
}

#[test]
fn breakout_occupancy_is_decided_by_the_ladder_with_the_flat_words() {
    let path = |dir: &tempfile::TempDir| dir.path().join("design.v");
    let ok = stage(BASELINE, |_| {});
    agrees("baseline", &path(&ok), None);
    // A parent and a branch of one cage used together.
    let both = stage(
        &BASELINE.replace(
            "leaf_switch leaf(.p1(big_port), .b0(port));",
            "leaf_switch leaf(.p0(extra_port), .p1(big_port), .b0(port));\n    \
             wire extra_host, extra_port;\n    \
             server400 extra(.uplink(extra_host));\n    \
             fiber400 extra_cable(.a(extra_host), .b(extra_port));",
        ),
        |_| {},
    );
    agrees("both", &path(&both), Some("simultaneously"));
    // 2 x 200G exactly fills the 400G parent; 3 x 200G over-subscribes it.
    let fits = stage(&at_200(2), widen);
    agrees("fits", &path(&fits), None);
    let over = stage(&at_200(3), widen);
    agrees("over", &path(&over), Some("over-subscribes upstream p0"));
    // A branch configured for a protocol the parent lacks.
    let protocol = stage(
        &BASELINE
            .replace("server100 server", "server_ib100 server")
            .replace("fiber100 cable", "fiber_ib100 cable"),
        |specs| {
            let leaf = component(specs, "fixture.breakout_leaf.v1");
            for terminal in leaf["terminals"].as_array_mut().unwrap() {
                if terminal["id"].as_str().unwrap().starts_with("p0_") {
                    terminal["modes"] = json!(["eth100", "ib100"]);
                }
            }
        },
    );
    agrees(
        "protocol",
        &path(&protocol),
        Some("which upstream p0 does not support"),
    );
}

#[test]
fn repeated_breakout_branches_close_locally_and_parent_links_close_outside() {
    let shelf = r#"
module shelf(inout wire primary, secondary);
    wire [3:0] host, port;
    leaf_switch leaf(.p0(primary), .p1(secondary), .b0(port));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: hosts
        server100 server(.uplink(host[i]));
        fiber100 cable(.a(host[i]), .b(port[i]));
    end endgenerate
endmodule
"#;
    for (first, second, conflicting_shelf) in [
        ("a1", "b1", None),
        ("a1", "b0", Some("rack_b")),
        ("a0", "b1", Some("rack_a")),
        ("a0", "b0", Some("rack_a")),
    ] {
        let body = format!(
            "{shelf}
module design;
    wire a0, a1, b0, b1, left_end, right_end;
    shelf rack_a(.primary(a0), .secondary(a1));
    shelf rack_b(.primary(b0), .secondary(b1));
    server400 left_host(.uplink(left_end));
    server400 right_host(.uplink(right_end));
    fiber400 left_cable(.a(left_end), .b({first}));
    fiber400 right_cable(.a(right_end), .b({second}));
endmodule"
        );
        let source = stage(&body, |_| {});
        let manifest = source.path().join("design.json");
        let archive = tempfile::tempdir().unwrap();
        let actual = fabric_engine::model_store::physical::build_archive_with(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
            fabric_engine::model_store::physical::ArchiveHooks {
                allow_failed_graph_checks: true,
                ..Default::default()
            },
        );
        if let Some(shelf) = conflicting_shelf {
            let expected = format!(
                "breakout cage0 at {shelf}/leaf uses upstream p0 and branch p0_0 simultaneously"
            );
            let words = format!(
                "{:#}",
                actual.err().expect("simultaneous parent and branch use")
            );
            assert!(words.contains(&expected), "{words}");
        } else {
            actual.unwrap();
        }
    }
}

fn stage_required_modes(design: &str, constraints: &str) -> tempfile::TempDir {
    let project = stage(design, |specs| {
        widen(specs);
        for ty in ["fixture.server100.v1", "fixture.fiber100.v1"] {
            for face in component(specs, ty)["terminals"].as_array_mut().unwrap() {
                face["modes"] = json!(["eth100", "eth200"]);
            }
        }
    });
    fs::write(project.path().join("constraints.tcl"), constraints).unwrap();
    let manifest = project.path().join("design.json");
    let mut document: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    document["constraints"] = json!(["constraints.tcl"]);
    fs::write(manifest, document.to_string()).unwrap();
    project
}

fn limit_to_one_instance(manifest: &Path) {}

fn failure(error: &anyhow::Error) -> &fabric_verilog::constraint_diagnostics::ConstraintFailure {
    use fabric_engine::{
        verilog_constraints::ConstraintRejection, verilog_resolution::ResolutionFailure,
    };
    if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
        return &rejected.0;
    }
    let Some(ResolutionFailure::Infeasible(candidates)) = error.downcast_ref::<ResolutionFailure>()
    else {
        panic!("expected a typed constraint rejection: {error:#}");
    };
    assert_eq!(candidates.len(), 1);
    candidates[0]
        .constraint_failure
        .as_ref()
        .expect("attributed constraint failure")
}

#[test]
fn a_cable_with_conflicting_required_modes_keeps_its_identity_and_both_origins() {
    let project = stage_required_modes(
        "module design; wire left, right; server100 a(.uplink(left)); server100 b(.uplink(right)); fiber100 wire_ab(.a(left),.b(right)); endmodule",
        "set_property RT_REQUIRE_MODE eth100 [get_nets left]\nset_property RT_REQUIRE_MODE eth200 [get_nets right]\n",
    );
    let manifest = project.path().join("design.json");
    limit_to_one_instance(&manifest);
    let error = fabric_engine::model_store::physical::build_archive(
        &manifest,
        tempfile::tempdir().unwrap().path(),
        ConstraintMode::Strict,
        false,
    )
    .err()
    .expect("conflicting requirements");
    let rejected = failure(&error);
    assert!(rejected
        .to_string()
        .contains("conflicting exact mode/rate requirements on cable wire_ab"));
    let refs = &rejected.diagnostics[0].obligations;
    let origins: Vec<_> = refs
        .iter()
        .flat_map(|clause| {
            clause
                .source_refs
                .iter()
                .map(|entry| (clause.target.as_str(), entry.line))
        })
        .collect();
    assert_eq!(origins, [("left", Some(1)), ("right", Some(2))]);
}

/// Read each cable's saved configuration at its physical placement. The fixtures
/// close each cable directly in its owning switch shelf.
fn saved_branch_modes(
    saved: &fabric_engine::model_store::StoredModel,
    _owner: fabric_model::normalized::TermKey,
    _prefix: &str,
    configured: &mut BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable>,
) {
    for (path, cfg) in crate::phys::link_configurations_of(saved) {
        let (ty, _) = resolve_instance_in(&saved.model, &path);
        let bound = fabric_engine::verilog_persistence::bound_from_tables(
            &saved.bindings.specifications,
            &saved.bindings.bindings,
            &saved.bindings.terms[&ty],
        )
        .unwrap();
        if bound.specification.id == "fixture.fiber100.v1" {
            for face in &bound.specification.terminals {
                assert_eq!(
                    face.modes,
                    ["eth100", "eth200"],
                    "physical cable capabilities"
                );
            }
            configured.insert(path, cfg);
        }
    }
}

#[test]
fn breakout_uses_each_branches_required_mode_when_both_peers_admit_several() {
    required_branch_configurations(false);
}

#[test]
fn an_exact_branch_rate_selects_its_jointly_admitted_mode() {
    required_branch_configurations(true);
}

#[test]
fn an_equal_rate_leaves_the_protocol_to_the_required_mode() {
    use fabric_engine::{model_store, term_graph};
    let project = stage_required_modes(
        "module design; wire left, right; server100 a(.uplink(left)); server100 b(.uplink(right)); fiber100 wire_ab(.a(left),.b(right)); endmodule",
        "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets left]\nset_property RT_REQUIRE_MODE ib100 [get_nets right]\n",
    );
    let inventory = project.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&inventory).unwrap()).unwrap();
    for ty in ["fixture.server100.v1", "fixture.fiber100.v1"] {
        for face in component(&mut specs, ty)["terminals"]
            .as_array_mut()
            .unwrap()
        {
            face["modes"] = json!(["eth100", "ib100"]);
        }
    }
    fs::write(&inventory, specs.to_string()).unwrap();
    let manifest = project.path().join("design.json");
    limit_to_one_instance(&manifest);
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&manifest, archive.path(), ConstraintMode::Strict, false)
        .unwrap();
    project.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let classes = term_graph::link_configurations(&saved).unwrap();
    let [assignment] = classes.as_slice() else {
        panic!("unexpected configurations {classes:?}")
    };
    assert_eq!(assignment.cables, 1);
    assert_eq!(assignment.mode, "ib100");
    assert_eq!(assignment.rate_bps, Some(100_000_000_000));
    assert_eq!(assignment.length_nm, Some(3_000_000_000));
}

fn required_branch_configurations(by_rate: bool) {
    use fabric_engine::{model_store, verilog_constraints::ConfiguredCable};
    let cases: &[(&[&str], Option<u64>)] = &[
        (&["eth100", "eth100", "eth100", "eth100"], None),
        (&["eth200", "eth100", "eth100"], None),
        (&["eth100", "eth100", "eth200"], None),
        (
            &["eth100", "eth100", "eth100", "eth200"],
            Some(500_000_000_000),
        ),
        (
            &["eth200", "eth100", "eth100", "eth100"],
            Some(500_000_000_000),
        ),
    ];
    for repeated in [false, true] {
        for &(modes, overload) in cases {
            let mut design =
                String::from("module design;\nwire [3:0] slots;\nleaf_switch leaf(.b0(slots));\n");
            let mut constraints = String::new();
            for (i, mode) in modes.iter().enumerate() {
                design.push_str(&format!("wire host_net_{i};\nserver100 host_{i}(.uplink(host_net_{i}));\nfiber100 cable_{i}(.a(host_net_{i}), .b(slots[{i}]));\n"));
                let (property, value) = match (by_rate, *mode) {
                    (false, mode) => ("RT_REQUIRE_MODE", mode),
                    (true, "eth100") => ("RT_REQUIRE_RATE_BPS", "100000000000"),
                    (true, "eth200") => ("RT_REQUIRE_RATE_BPS", "200000000000"),
                    _ => unreachable!(),
                };
                constraints.push_str(&format!(
                    "set_property {property} {value} [get_nets host_net_{i}]\n"
                ));
            }
            design.push_str("endmodule\n");
            if repeated {
                design = design.replacen("module design;", "module shelf;", 1);
                design.push_str("module design; shelf first(); shelf second(); endmodule\n");
                constraints = format!("current_block shelf {{\n{constraints}}}\n");
            }
            let project = stage_required_modes(&design, &constraints);
            let manifest = project.path().join("design.json");
            limit_to_one_instance(&manifest);
            let archive = tempfile::tempdir().unwrap();
            let built = model_store::physical::build_archive_with(
                &manifest,
                archive.path(),
                ConstraintMode::Strict,
                false,
                model_store::physical::ArchiveHooks {
                    allow_failed_graph_checks: true,
                    ..Default::default()
                },
            );
            if let Some(total) = overload {
                let err = built.err().expect("normalized cage rejects overload");
                let reason = err.root_cause().to_string();
                assert!(
                    reason.contains(&format!(
                        "configured branch rates total {total} bit/s exceed 400000000000"
                    )),
                    "{reason}"
                );
            } else {
                built.expect("normalized cage admits chosen modes");
                project.close().unwrap();
                let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
                let stored = model_store::physical::load_for_graph(&db).unwrap();
                let mut expected = BTreeMap::new();
                let prefixes: &[&str] = if repeated {
                    &["first/", "second/"]
                } else {
                    &[""]
                };
                for prefix in prefixes {
                    for (i, &mode) in modes.iter().enumerate() {
                        let rate_bps = Some(if mode == "eth200" {
                            200_000_000_000
                        } else {
                            100_000_000_000
                        });
                        expected.insert(
                            format!("{prefix}cable_{i}"),
                            ConfiguredCable {
                                mode: mode.to_owned(),
                                rate_bps,
                                length_nm: Some(3_000_000_000),
                            },
                        );
                    }
                }
                let mut actual = BTreeMap::new();
                saved_branch_modes(&stored, stored.model.root, "", &mut actual);
                assert_eq!(actual, expected, "modes {modes:?}, repeated {repeated}");
            }
        }
    }
}

/// Anonymous hierarchy above a harness stores its five device components at their owning term.
#[test]
fn a_repeated_bare_harness_keeps_its_parts_on_the_owning_definition() {
    use fabric_engine::build::internal::InternalCells;

    let width: usize = std::env::var("RT_1028_HARNESS_WIDTH")
        .map(|value| value.parse().unwrap())
        .unwrap_or(3);
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixture("cable-harness"), dir.path());
    let path = dir.path().join("design.v");
    let body = fs::read_to_string(&path)
        .unwrap()
        .replace("module design;", "module harness_cell;");
    fs::write(&path, format!("{body}\nmodule row; genvar j; generate for (j=0;j<{width};j=j+1) begin: cells harness_cell c(); end endgenerate endmodule\nmodule design; genvar k; generate for (k=0;k<{width};k=k+1) begin: rows row r(); end endgenerate endmodule\n")).unwrap();
    let project = Project::load(&path).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let cx = BuildCx::new(&blocks, &registry).unwrap();
    let started = std::time::Instant::now();
    let model = lower(&cx).unwrap();
    let elapsed = started.elapsed();
    let mut total = 0;
    for term in cx.ids().keys() {
        let name = cx.ids().name(term);
        let cells = cx.get::<InternalCells>(term).unwrap();
        if name == "harness_cell" {
            assert_eq!(cx.ids().block(term).placements, (width as u128).pow(2));
            assert_eq!(cells.len(), 5, "{name}");
            assert!(cells.iter().all(|chain| chain.len() == 1));
        } else {
            assert!(cells.is_empty(), "{name} retained {} parts", cells.len());
        }
        total += cells.len();
    }
    assert_eq!(total, 5);
    let frontier = fabric_engine::build::rack_hierarchy::RackHierarchy::from_model(&model)
        .unwrap()
        .unwrap();
    assert_eq!(frontier.len(), 5 * width.pow(2));
    for row in [0, width / 2, width - 1] {
        for cell in [0, width / 2, width - 1] {
            let prefix = format!("rows[{row}]/r/cells[{cell}]/c");
            for slot in 0..5 {
                let (suffix, kind) = if slot == 0 {
                    (String::from("leaf"), fabric_model::schema::NodeKind::Switch)
                } else {
                    (
                        format!("hosts[{}]/server", slot - 1),
                        fabric_model::schema::NodeKind::Compute,
                    )
                };
                let path = format!("{prefix}/{suffix}");
                let rank = (row * width + cell) * 5 + slot;
                let selected = frontier.at(rank).unwrap();
                assert_eq!(selected.path, path);
                assert_eq!(selected.kind, kind);
                assert_eq!(selected.sibling_order as usize, rank);
                assert_eq!(frontier.node(&path).unwrap(), Some(selected));
            }
        }
    }
    if width <= 3 {
        let expanded = fabric_engine::build::expand::expand_rows(&model)
            .unwrap()
            .graph_hierarchy;
        assert_eq!(expanded.len(), 5 * width.pow(2));
        assert!(expanded.iter().all(|node| node.parent_path.is_none()));
        for node in &expanded {
            let ranked = frontier.at(node.sibling_order as usize).unwrap();
            assert_eq!(
                (&ranked.path, &ranked.local_id, &ranked.kind),
                (&node.path, &node.local_id, &node.kind)
            );
        }
    }
    let hierarchy_rows = model
        .rows
        .keys()
        .filter(|key| key.table == fabric_model::normalized::Table::GraphHierarchy)
        .count();
    assert!(
        hierarchy_rows <= total,
        "{hierarchy_rows} stored hierarchy rows for {total} physical part definitions"
    );

    fabric_engine::build::assemblies::check(&cx, &model).unwrap();
    println!(
        "RT1028 width={width} cells={} part_chains={total} model_rows={} term_lower_s={:.3}",
        (width as u128).pow(2),
        model.rows.len(),
        elapsed.as_secs_f64()
    );
}

#[test]
fn an_unmated_harness_gets_the_independent_build_verdict() {
    for (live_harness, wrapped) in [(false, false), (true, false), (true, true)] {
        let dir = stock_harness_requirements("cable-harness", "");
        let source = dir.path().join("design.v");
        let hdl = fs::read_to_string(&source).unwrap();
        let hdl = if live_harness {
            hdl
        } else {
            hdl.replace("mpo8_lc4 harness(.a(face), .b(host));", "")
        };
        let spare = "wire [3:0] spare_a, spare_b; mpo8_lc4 spare(.a(spare_a), .b(spare_b));";
        let hdl = if wrapped {
            let wrapper =
                "module wrapped(inout wire [3:0] a, b); mpo8_lc4 spare(.a(a), .b(b)); endmodule";
            let hdl = hdl.replace(
                "mpo8_lc4 harness(.a(face), .b(host));",
                "wrapped working(.a(face), .b(host));",
            );
            format!(
                "{wrapper}\n{}",
                hdl.replace(
                    "module design;",
                    "module design; wire [3:0] a, b; wrapped extra(.a(a), .b(b));"
                )
            )
        } else {
            hdl.replace("module design;", &format!("module design; {spare}"))
        };
        fs::write(&source, hdl).unwrap();
        let archive = tempfile::tempdir().unwrap();
        let normalized = fabric_engine::model_store::physical::build_archive(
            &source,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .map(|error| format!("{error:#}"));
        let name = if wrapped { "extra/spare" } else { "spare" };
        assert_eq!(
            normalized,
            Some(format!(
                "cable harness {name} common face must mate one device face"
            ))
        );
    }
}
