#![cfg(feature = "verilog")]
//! The latency bound of a reachability domain (RT-ARCH-818), verified by analysis on
//! `examples/designs/lane-shuffle-two-stage`: the worst latency equals a closed formula computed
//! here from the values the specification states (read from it, never repeated) and the cable
//! lengths of the design; each state, mode and fact is exercised on a temporary copy of the
//! design. No saved expansion is read.
//!
//! Closed formula, computer to computer across leaves: four cables per side (the 3 m computer
//! link, the 2 m patch, the 400 m trunk, the 5 m single-lane cable), each at its delay per meter
//! rounded up to the picosecond; the two leaves and the spine, each crossed by two internal
//! edges of half its forwarding latency (a leaf's down edge is its eth400 mode, its up edge its
//! eth100 mode); the passive parts add what they state (0). Two computers on one leaf cross two
//! computer links and the leaf once.
use fabric_model::{
    latency::{LatencyBounds, LatencyDomain, LatencyState},
    optical::ConstraintMode,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const FIBER_MM: u64 = 3_000;
const PATCH_MM: u64 = 2_000;
const TRUNK_MM: u64 = 400_000;
const DUPLEX_MM: u64 = 5_000;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example() -> PathBuf {
    root().join("examples/designs/lane-shuffle-two-stage")
}

const SPEC: &str = "specifications/configured/lane-shuffle-two-stage.json";

fn spec_value() -> Value {
    serde_json::from_str(&fs::read_to_string(root().join(SPEC)).unwrap()).unwrap()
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

fn mutated(
    design: impl Fn(String) -> String,
    constraints: impl Fn(String) -> String,
    spec: impl Fn(&mut Value),
) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    copy_dir(&example(), temp.path());
    for (file, edit) in [
        ("design.v", &design as &dyn Fn(String) -> String),
        ("constraints.tcl", &constraints),
    ] {
        let text = fs::read_to_string(temp.path().join(file)).unwrap();
        fs::write(temp.path().join(file), edit(text)).unwrap();
    }
    let mut value = spec_value();
    spec(&mut value);
    fs::write(
        temp.path().join("spec.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join("design.json")).unwrap())
            .unwrap();
    manifest["specifications"] = json!(["spec.json"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

fn with_spec(spec: impl Fn(&mut Value)) -> tempfile::TempDir {
    mutated(|d| d, |c| c, spec)
}

fn with_constraints(edit: impl Fn(String) -> String) -> tempfile::TempDir {
    mutated(|d| d, edit, |_| {})
}

#[derive(Debug)]
struct LatencyModel {
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    latency_bounds: LatencyBounds,
    optical_budgets: fabric_model::optical::OpticalBudgets,
    stored: fabric_engine::model_store::StoredModel,
}

fn compile_path(entry: &Path, mode: ConstraintMode) -> anyhow::Result<LatencyModel> {
    use fabric_engine::model_store::{physical, Seal, StoredModel};
    let archive = tempfile::tempdir()?;
    match physical::build_archive(entry, archive.path(), mode, false) {
        Ok(built) => {
            let (_, db) = physical::open_archive(archive.path())?;
            let stored = physical::load_primary(&db)?;
            let latency_bounds = stored
                .latency_bounds()?
                .unwrap_or_else(|| LatencyBounds::none(mode));
            let optical_budgets = stored.optical_budgets()?;
            Ok(LatencyModel {
                archive,
                seal: built.seal,
                latency_bounds,
                optical_budgets,
                stored,
            })
        }
        Err(err) => {
            if let Some(failed) = err.downcast_ref::<physical::FailedChecks>() {
                let only_partitions = failed.violations.is_empty()
                    && failed
                        .checks
                        .report
                        .checks()
                        .iter()
                        .filter(|r| {
                            !r.passed && r.severity == fabric_validate::CheckSeverity::Error
                        })
                        .all(|r| r.check_name() == "graph.no_partitions");
                if only_partitions {
                    let project = fabric_verilog::project::Project::load(entry)?;
                    let (registry, _) = fabric_engine::verilog::read_specifications(&project)?;
                    let mut frontend = fabric_verilog::elaborate::Elaborator::default();
                    frontend.omit_index_copies = true;
                    let mut design = frontend.elaborate_blocks(&project, &Default::default())?;
                    design.order_term_cells()?;
                    let authored = fabric_engine::build::scoped::evaluate(&project, &design)?;
                    let cx = fabric_engine::build::BuildCx::for_compilation(&design, &registry)?
                        .with_scoped(&authored);
                    let model = fabric_engine::build::term_lower(&cx)?;
                    let mut stored = StoredModel::new(model)?;
                    stored.bindings = fabric_engine::build::term_build::term_bindings(&cx)?;
                    let seal = Seal {
                        model_format: fabric_model::format_id::SystemModelFormat::Physical,
                        sha256: "0".repeat(64),
                        model_id: format!("sha256:{}", "0".repeat(64)),
                        evidence_level: "diagnostic_only".into(),
                        graph: None,
                    };
                    return Ok(LatencyModel {
                        archive,
                        seal,
                        latency_bounds: failed
                            .checks
                            .latency
                            .clone()
                            .unwrap_or_else(|| LatencyBounds::none(mode)),
                        optical_budgets: failed.checks.optical.clone(),
                        stored,
                    });
                }
            }
            Err(err)
        }
    }
}

fn compile_in(dir: &tempfile::TempDir, mode: ConstraintMode) -> anyhow::Result<LatencyModel> {
    compile_path(&dir.path().join("design.v"), mode)
}

fn compile_example() -> LatencyModel {
    compile_path(&example().join("design.v"), ConstraintMode::Strict).unwrap()
}

fn component<'a>(spec: &'a mut Value, name: &str) -> &'a mut Value {
    let id = format!("lane-shuffle.{name}.v1");
    spec["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("component {id}"))
}

fn mode_of<'a>(spec: &'a mut Value, name: &str, mode: &str) -> &'a mut Value {
    component(spec, name)["modes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|m| m["id"] == mode)
        .unwrap()
}

// ---- The closed formula, from the specification's own values ----

fn literal(quantity: &Value) -> u64 {
    quantity["value"]["literal"].as_u64().unwrap()
}

fn delay(spec: &Value, name: &str) -> u64 {
    let id = format!("lane-shuffle.{name}.v1");
    let component = spec["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap();
    literal(&component["cable"]["propagation_delay"])
}

fn forwarding(spec: &Value, name: &str, mode: &str) -> u64 {
    let id = format!("lane-shuffle.{name}.v1");
    let component = spec["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap();
    let mode = component["modes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == mode)
        .unwrap();
    literal(&mode["forwarding_latency"])
}

/// A cable's delay in half-picoseconds: millimeters at picoseconds per meter, rounded up to the
/// picosecond.
fn cable_half(length_mm: u64, ps_per_m: u64) -> u64 {
    2 * (u128::from(length_mm) * u128::from(ps_per_m)).div_ceil(1000) as u64
}

struct Formula {
    cross_half: u64,
    same_leaf_half: u64,
}

fn formula(spec: &Value) -> Formula {
    let (fiber, lane, duplex) = (
        delay(spec, "fiber"),
        delay(spec, "lane-cable"),
        delay(spec, "duplex"),
    );
    let (leaf400, leaf100, spine) = (
        forwarding(spec, "leaf", "eth400"),
        forwarding(spec, "leaf", "eth100"),
        forwarding(spec, "spine", "eth100"),
    );
    let side = cable_half(FIBER_MM, fiber)
        + cable_half(PATCH_MM, lane)
        + cable_half(TRUNK_MM, lane)
        + cable_half(DUPLEX_MM, duplex);
    // A leaf crossed from its eth400 side to its eth100 side: one internal edge of each mode,
    // each half of that mode's figure, which in half-picoseconds is the figure.
    Formula {
        cross_half: 2 * side + 2 * (leaf400 + leaf100) + 2 * spine,
        same_leaf_half: 2 * cable_half(FIBER_MM, fiber) + 2 * leaf400,
    }
}

fn domain(compiled: &LatencyModel) -> &LatencyDomain {
    assert_eq!(compiled.latency_bounds.domains.len(), 1);
    &compiled.latency_bounds.domains[0]
}

// ---- The proof design ----

#[test]
fn the_worst_pair_equals_the_closed_formula_and_the_classes_are_counted() {
    let compiled = compile_example();
    let spec = spec_value();
    let expected = formula(&spec);
    let domain = domain(&compiled);
    assert_eq!(domain.state, LatencyState::WithinBound);
    assert!(domain.exact);
    assert_eq!(domain.terminals, 8);
    assert_eq!(domain.worst_half_ps, expected.cross_half);
    assert_eq!(domain.worst_ps, expected.cross_half.div_ceil(2));
    assert_eq!(domain.max_ps, 30_000_000);
    assert_eq!(
        domain.margin_ps,
        Some(30_000_000 - domain.worst_ps as i64),
        "margin is the bound minus the worst latency"
    );
    // 28 pairs: 4 on one leaf and 24 across leaves; two classes.
    assert_eq!(domain.classes.len(), 2);
    let cross = &domain.classes[0];
    assert_eq!(cross.pairs, 24);
    assert_eq!(cross.worst_half_ps, expected.cross_half);
    // The furthest pair is on different leaves; its path has three devices and eight cables.
    assert_eq!(domain.furthest, cross.worst_pair);
    let leaf_of = |name: &str| {
        name.split("leaves[")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .to_owned()
    };
    assert_ne!(leaf_of(&domain.furthest.0), leaf_of(&domain.furthest.1));
    let devices = cross
        .path
        .iter()
        .filter(|s| s.kind == fabric_model::latency::LatencyStepKind::Device)
        .count();
    assert_eq!(devices, 3);
    // Each contribution, grouped by component, adds up to the total.
    let total: u64 = cross.contributions.iter().map(|c| c.latency_half_ps).sum();
    assert_eq!(total, expected.cross_half);
    let by_component = |component: &str| {
        cross
            .contributions
            .iter()
            .filter(|c| c.component == format!("lane-shuffle.{component}.v1"))
            .count()
    };
    assert_eq!(by_component("leaf"), 2);
    assert_eq!(by_component("spine"), 1);
    assert_eq!(by_component("fiber"), 2);
    assert_eq!(by_component("lane-cable"), 4);
    assert_eq!(by_component("duplex"), 2);
    assert_eq!(by_component("shuffle"), 2);
    assert_eq!(by_component("cassette"), 2);
    let same = &domain.classes[1];
    assert_eq!(same.pairs, 4);
    assert_eq!(same.worst_half_ps, expected.same_leaf_half);
    let same_devices = same
        .path
        .iter()
        .filter(|s| s.kind == fabric_model::latency::LatencyStepKind::Device)
        .count();
    assert_eq!(same_devices, 1);
}

#[test]
fn a_realized_cable_mode_supplies_the_forwarding_latency_of_a_multi_mode_port() {
    let expected = formula(&spec_value()).cross_half;
    let expected_ps = expected.div_ceil(2);
    for cap in [expected_ps, expected_ps - 1] {
        let project = mutated(
            |design| design,
            |tcl| {
                assert_eq!(tcl.matches("30000000").count(), 1);
                tcl.replace("30000000", &cap.to_string())
            },
            |spec| {
                let spine = component(spec, "spine");
                let mut alternate = spine["modes"][0].clone();
                assert_eq!(alternate["id"], "eth100");
                alternate["id"] = json!("alternate");
                alternate["rate_bps"] = json!({"literal": 200_000_000_000_u64});
                alternate["forwarding_latency"]["value"]["literal"] = json!(9_000_000_u64);
                spine["modes"].as_array_mut().unwrap().push(alternate);
                for terminal in spine["terminal_templates"].as_array_mut().unwrap() {
                    assert_eq!(terminal["modes"], json!(["eth100"]));
                    terminal["modes"] = json!(["eth100", "alternate"]);
                }
            },
        );
        let source = project.path().join("design.v");
        let expected_state = if cap == expected_ps {
            LatencyState::WithinBound
        } else {
            LatencyState::OverBound
        };
        let warned = compile_path(&source, ConstraintMode::Warn).unwrap();
        assert_eq!(
            domain(&warned).state,
            expected_state,
            "{:#?}",
            domain(&warned)
        );
        assert_eq!(domain(&warned).worst_half_ps, expected);
        assert_eq!(
            compile_path(&source, ConstraintMode::Strict).is_ok(),
            cap == expected_ps
        );
    }
}

#[test]
fn distinct_realized_rates_share_one_switch_at_the_exact_half_ps_bound() {
    use fabric_engine::model_store;

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("design.json");
    fs::copy(
        root().join("libraries/devices/fabric.v"),
        dir.path().join("fabric.v"),
    )
    .unwrap();
    let mut specs: Value =
        serde_json::from_slice(&fs::read(root().join("specifications/illustrative.json")).unwrap())
            .unwrap();
    let parts = specs["components"].as_array_mut().unwrap();
    let quantity = |value, unit| json!({"value": {"literal": value}, "unit": unit});
    let leaf = parts
        .iter_mut()
        .find(|part| part["id"] == "illustrative.leaf16.v1")
        .unwrap();
    leaf["modes"][0]["forwarding_latency"] = quantity(6_001, "picoseconds");
    let mut fast = leaf["modes"][0].clone();
    fast["id"] = json!("eth200");
    fast["rate_bps"] = json!({"literal": 200_000_000_000_u64});
    fast["forwarding_latency"] = quantity(10_000, "picoseconds");
    leaf["modes"].as_array_mut().unwrap().push(fast);
    for terminal in leaf["terminals"].as_array_mut().unwrap() {
        terminal["modes"] = json!(["eth100", "eth200"]);
    }
    let fiber = parts
        .iter_mut()
        .find(|part| part["id"] == "illustrative.fiber.v1")
        .unwrap();
    fiber["cable"]["propagation_delay"] = quantity(5_000, "picoseconds_per_meter");
    for id in ["illustrative.server.v1", "illustrative.fiber.v1"] {
        let mut fast = parts.iter().find(|part| part["id"] == id).unwrap().clone();
        fast["id"] = json!(format!("{id}-fast"));
        fast["modes"][0]["id"] = json!("eth200");
        fast["modes"][0]["rate_bps"] = json!({"literal": 200_000_000_000_u64});
        for terminal in fast["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!(["eth200"]);
        }
        parts.push(fast);
    }
    let specification = dir.path().join("devices.json");
    fs::write(&specification, specs.to_string()).unwrap();
    fs::write(
        &source,
        json!({
            "format": "computwin.design.v1", "top": "design", "sources": ["design.v", "fabric.v"],
            "specifications": ["devices.json"], "constraints": ["constraints.tcl"]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(dir.path().join("design.v"), r#"
(* blackbox, rt_spec="illustrative.server.v1-fast" *) module host_fast(inout wire uplink); endmodule
(* blackbox, rt_spec="illustrative.fiber.v1-fast" *) module lead_fast #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
module design;
    wire [15:0] p;
    wire a,b;
    rt_leaf16 leaf(.p(p));
    rt_server left(.uplink(a)); host_fast right(.uplink(b));
    rt_fiber #(.LENGTH_MM(1000)) slow(.a(a),.b(p[0]));
    lead_fast fast(.a(b),.b(p[1]));
endmodule
"#).unwrap();
    let tcl = dir.path().join("constraints.tcl");
    let set_cap = |cap| {
        fs::write(&tcl, format!(
        "set d [create_network_domain fabric]\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] $d\nset_property RT_MAX_LATENCY_PS {cap} $d\n"
    )).unwrap()
    };
    set_cap(18_000);
    let error = compile_path(&source, ConstraintMode::Strict).unwrap_err();
    assert!(
        format!("{error:#}").contains("18001 ps, over the bound of 18000 ps by 1 ps"),
        "{error:#}"
    );
    set_cap(18_001);
    let exact = compile_path(&source, ConstraintMode::Strict).unwrap();
    let expected = domain(&exact);
    assert_eq!(
        (expected.state, expected.worst_half_ps),
        (LatencyState::WithinBound, 36_001),
        "{expected:#?}"
    );
    assert!(expected.unstated.is_empty());
    let out = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&source, out.path(), ConstraintMode::Strict, false)
        .unwrap();
    let leaf = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "illustrative.leaf16.v1")
        .unwrap();
    leaf["modes"][1]
        .as_object_mut()
        .unwrap()
        .remove("forwarding_latency")
        .unwrap();
    fs::write(&specification, specs.to_string()).unwrap();
    let unknown = compile_path(&source, ConstraintMode::Strict).unwrap();
    let gap = domain(&unknown);
    assert_eq!(
        (gap.state, gap.worst_half_ps),
        (LatencyState::Unknown, 26_001)
    );
    assert_eq!(gap.unstated.len(), 1);
    assert_eq!(gap.unstated[0].term, "forwarding_latency");
    assert_eq!(
        gap.unstated[0].component,
        "illustrative.leaf16.v1 mode eth200"
    );

    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap(), Some(exact.latency_bounds));
}

#[test]
fn a_domain_with_a_bound_is_in_the_persisted_model_and_the_metadata() {
    use fabric_engine::{model_store::physical, term_graph::producer_fact};
    let compiled = compile_example();
    let persisted = producer_fact(&compiled.stored, "latency_bounds")
        .unwrap()
        .expect("latency_bounds fact");
    assert_eq!(persisted["constraints"], "strict");
    let (_, db) = physical::open_archive(compiled.archive.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap();
    assert_eq!(
        reopened.latency_bounds().unwrap(),
        Some(compiled.latency_bounds)
    );
}

#[test]
fn a_design_with_no_latency_bound_or_facts_builds_as_before() {
    // Facts but no bound: nothing to assess.
    let unbounded = with_constraints(|c| {
        c.lines()
            .filter(|l| {
                !l.contains("RT_MAX_LATENCY_P") && !l.contains("Configured intent (RT-ARCH-818)")
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let compiled = compile_in(&unbounded, ConstraintMode::Strict).unwrap();
    assert_eq!(
        compiled.latency_bounds,
        LatencyBounds::none(ConstraintMode::Strict)
    );
    // Neither: the same design with every latency fact removed builds, and so do the others.
    let bare = mutated(
        |d| d,
        |c| {
            c.lines()
                .filter(|l| !l.contains("RT_MAX_LATENCY_P"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        strip_latency_facts,
    );
    let compiled = compile_in(&bare, ConstraintMode::Strict).unwrap();
    assert!(compiled.latency_bounds.domains.is_empty());
}

fn strip_latency_facts(spec: &mut Value) {
    for component in spec["components"].as_array_mut().unwrap() {
        if let Some(cable) = component.get_mut("cable").and_then(Value::as_object_mut) {
            cable.remove("propagation_delay");
        }
        if let Some(panel) = component.get_mut("panel").and_then(Value::as_object_mut) {
            panel.remove("internal_latency");
        }
        for mode in component
            .get_mut("modes")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let mode = mode.as_object_mut().unwrap();
            mode.remove("forwarding_latency");
            mode.remove("optic_latency");
        }
    }
}

// ---- Three states ----

#[test]
fn removing_one_fact_makes_the_domain_unknown_and_names_the_component() {
    for (what, edit, component, term) in [
        (
            "a cable's delay",
            Box::new(|s: &mut Value| {
                component(s, "duplex")["cable"]
                    .as_object_mut()
                    .unwrap()
                    .remove("propagation_delay");
            }) as Box<dyn Fn(&mut Value)>,
            "lane-shuffle.duplex.v1",
            "propagation_delay",
        ),
        (
            "a passive part's latency",
            Box::new(|s: &mut Value| {
                component(s, "cassette")["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("internal_latency");
            }),
            "lane-shuffle.cassette.v1",
            "internal_latency",
        ),
        (
            "a switch's forwarding latency",
            Box::new(|s: &mut Value| {
                mode_of(s, "spine", "eth100")
                    .as_object_mut()
                    .unwrap()
                    .remove("forwarding_latency");
            }),
            "lane-shuffle.spine.v1 mode eth100",
            "forwarding_latency",
        ),
        (
            "an explicit unknown optic latency",
            Box::new(|s: &mut Value| {
                mode_of(s, "leaf", "eth100")["optic_latency"] = json!({
                    "value": {"unknown": "FEC latency not stated"}, "unit": "picoseconds"
                });
            }),
            "lane-shuffle.leaf.v1 mode eth100",
            "optic_latency",
        ),
    ] {
        let temp = with_spec(&*edit);
        let compiled = compile_in(&temp, ConstraintMode::Strict)
            .unwrap_or_else(|e| panic!("{what}: unknown never fails the build: {e:#}"));
        let domain = domain(&compiled);
        assert_eq!(domain.state, LatencyState::Unknown, "{what}");
        assert!(!domain.exact, "{what}");
        assert_eq!(domain.margin_ps, None, "{what}");
        assert!(
            domain
                .unstated
                .iter()
                .any(|u| u.component == component && u.term == term && u.instances > 0),
            "{what}: {:?}",
            domain.unstated
        );
        // Warn does not turn unknown into a pass either.
        let warned = compile_in(&temp, ConstraintMode::Warn).unwrap();
        assert_eq!(self::domain(&warned).state, LatencyState::Unknown, "{what}");
    }
}

#[test]
fn an_unstated_figure_off_every_reachable_part_does_not_matter_and_one_on_it_does() {
    // A stray computer pair joined by a cable of a stock that states no delay: a part of the design
    // the domain cannot reach.
    let stray = |states_delay: bool| {
        mutated(
            |d| {
                d.replace(
                    "module design;\n    ls_plane plane();",
                    "module design;\n    ls_plane plane();\n    wire x, y;\n    ls_spine #(.PORTS(1)) sx(.p(x));\n    ls_spine #(.PORTS(1)) sy(.p(y));\n    ls_stray #(.LENGTH_MM(3000)) stray(.a(x),.b(y));",
                ) + "\n(* blackbox, rt_spec=\"lane-shuffle.stray.v1\" *)\nmodule ls_stray #(parameter LENGTH_MM=3000)(inout wire a,b); endmodule\n"
            },
            |c| c,
            |s| {
                let mut stray = component(s, "duplex").clone();
                stray["id"] = json!("lane-shuffle.stray.v1");
                // A cord between two optics is crossed (RT-ARCH-817: a straight one is a wrong polarity).
                stray["cable"]["polarity"] = json!("type_b");
                if !states_delay {
                    stray["cable"]
                        .as_object_mut()
                        .unwrap()
                        .remove("propagation_delay");
                }
                s["components"].as_array_mut().unwrap().push(stray);
            },
        )
    };
    // The stray stock states no delay and no terminal of the domain reaches it: still within.
    let compiled = compile_in(&stray(false), ConstraintMode::Strict).unwrap();
    let domain = domain(&compiled);
    assert_eq!(domain.state, LatencyState::WithinBound);
    assert!(domain.exact);
    // Remove a fact the domain does reach and it is unknown, with the stray still out of it.
    let reached = mutated(
        |d| d,
        |c| c,
        |s| {
            component(s, "fiber")["cable"]
                .as_object_mut()
                .unwrap()
                .remove("propagation_delay");
        },
    );
    let compiled = compile_in(&reached, ConstraintMode::Strict).unwrap();
    assert_eq!(domain_of(&compiled).state, LatencyState::Unknown);
}

fn domain_of(compiled: &LatencyModel) -> &LatencyDomain {
    domain(compiled)
}

#[test]
fn a_bound_one_picosecond_under_the_result_is_over_with_a_shortfall_of_one() {
    let worst = compile_example().latency_bounds.domains[0].worst_ps;
    let edit = |bound: u64| {
        with_constraints(move |c| {
            c.replace(
                "RT_MAX_LATENCY_PS 30000000",
                &format!("RT_MAX_LATENCY_PS {bound}"),
            )
        })
    };
    // At the result: within, margin zero.
    let at = compile_in(&edit(worst), ConstraintMode::Strict).unwrap();
    assert_eq!(domain(&at).state, LatencyState::WithinBound);
    assert_eq!(domain(&at).margin_ps, Some(0));
    // One under: strict fails with the shortfall and the clauses; warn builds and records it.
    let under = edit(worst - 1);
    let error = format!(
        "{:#}",
        compile_in(&under, ConstraintMode::Strict).unwrap_err()
    );
    assert!(error.contains("over the bound"), "{error}");
    assert!(error.contains("by 1 ps"), "{error}");
    assert!(error.contains("RT_MAX_LATENCY_PS"), "{error}");
    assert!(error.contains("--constraints warn"), "{error}");
    let warned = compile_in(&under, ConstraintMode::Warn).unwrap();
    let domain = domain(&warned);
    assert_eq!(domain.state, LatencyState::OverBound);
    assert_eq!(domain.margin_ps, Some(-1));
    assert_eq!(warned.latency_bounds.constraints, ConstraintMode::Warn);
    // A warn model reopens under warn.
    let (_, db) =
        fabric_engine::model_store::physical::open_archive(warned.archive.path()).unwrap();
    let reopened = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        reopened.latency_bounds().unwrap(),
        Some(warned.latency_bounds)
    );
}

#[test]
fn a_lower_bound_over_the_bound_is_over_even_with_a_figure_unstated() {
    let temp = mutated(
        |d| d,
        |c| c.replace("RT_MAX_LATENCY_PS 30000000", "RT_MAX_LATENCY_PS 1000000"),
        |s| {
            component(s, "duplex")["cable"]
                .as_object_mut()
                .unwrap()
                .remove("propagation_delay");
        },
    );
    let error = format!(
        "{:#}",
        compile_in(&temp, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        error.contains("over the bound") && error.contains("at least"),
        "{error}"
    );
    let warned = compile_in(&temp, ConstraintMode::Warn).unwrap();
    assert_eq!(domain(&warned).state, LatencyState::OverBound);
    assert!(!domain(&warned).exact);
}

#[test]
fn several_clauses_accumulate_to_the_smallest() {
    // At the root of a script, as the hop bound's clauses do. (Inside `current_block` a second
    // clause on one domain is the conflict the hop bound reports too: the block fold is the term
    // track's, unchanged here.)
    let script = "set pins {}\nfor {set l 0} {$l<4} {incr l} {\n for {set d 0} {$d<2} {incr d} {\n  lappend pins {*}[get_pins [format {plane/leaves[%d]/hosts[%d]/node/nic} $l $d]]\n }\n}\ncreate_network_domain fabric\nset_property RT_REACHABILITY_TERMINALS $pins [get_domains fabric]\nset_property RT_MAX_LATENCY_PS 40000000 [get_domains fabric]\nset_property RT_MAX_LATENCY_PS 26000000 [get_domains fabric]\nset_property RT_MAX_LATENCY_PS 35000000 [get_domains fabric]\n";
    let temp = with_constraints(|_| script.to_owned());
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    assert_eq!(domain(&compiled).max_ps, 26_000_000);
    assert_eq!(domain(&compiled).domain, "domain:fabric");
}

#[test]
fn an_optic_latency_adds_at_each_end_that_states_it() {
    let before = compile_example().latency_bounds.domains[0].worst_half_ps;
    let temp = with_spec(|s| {
        mode_of(s, "leaf", "eth100")["optic_latency"] =
            json!({"value": {"literal": 1000}, "unit": "picoseconds"});
    });
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    // The worst path leaves a leaf on its eth100 side once on each side of the fabric.
    assert_eq!(domain(&compiled).worst_half_ps, before + 2 * 2 * 1000);
    assert!(domain(&compiled).classes[0]
        .contributions
        .iter()
        .any(|c| c.term == "optic_latency" && c.component == "lane-shuffle.leaf.v1"));
}

// ---- Reload ----

#[test]
fn a_persisted_result_is_revalidated_and_a_tampered_one_is_refused() {
    use fabric_engine::model_store::{self, physical};
    let compiled = compile_example();
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &example().join("design.v"),
        replay_dir.path(),
        ConstraintMode::Strict,
        &compiled.seal,
    )
    .unwrap();
    assert_eq!(replayed, compiled.seal);

    let sqlite_path = compiled.archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    let tamper_err = format!(
        "{:#}",
        physical::open_sealed(&sqlite_path, &compiled.seal).unwrap_err()
    );
    assert!(tamper_err.contains("integrity mismatch"), "{tamper_err}");

    // A model built under `warn` over its bound fails `rebuild_matching` under `strict`.
    let temp =
        with_constraints(|c| c.replace("RT_MAX_LATENCY_PS 30000000", "RT_MAX_LATENCY_PS 1000000"));
    let warned = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let warn_replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(
            &temp.path().join("design.v"),
            warn_replay.path(),
            ConstraintMode::Warn,
            &warned.seal,
        )
        .unwrap(),
        warned.seal
    );
    let strict_replay = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        physical::rebuild_matching(
            &temp.path().join("design.v"),
            strict_replay.path(),
            ConstraintMode::Strict,
            &warned.seal,
        )
        .unwrap_err()
    );
    assert!(error.contains("over the bound"), "{error}");
}

// ---- Sources ----

#[test]
fn a_latency_value_without_a_cited_or_configured_source_is_refused_when_the_specification_reads() {
    let temp = with_spec(|s| {
        component(s, "duplex")["source"] = json!({
            "title": "Vendor datasheet", "reference": "a binder", "revision": "3"
        });
    });
    let error = format!(
        "{:#}",
        compile_in(&temp, ConstraintMode::Strict).unwrap_err()
    );
    assert!(error.contains("must cite its source"), "{error}");
}

#[test]
fn latency_units_are_exact_and_values_are_whole_literals() {
    for (what, edit) in [
        (
            "a delay in picoseconds, not per meter",
            Box::new(|s: &mut Value| {
                component(s, "duplex")["cable"]["propagation_delay"]["unit"] = json!("picoseconds");
            }) as Box<dyn Fn(&mut Value)>,
        ),
        (
            "a forwarding latency per meter",
            Box::new(|s: &mut Value| {
                mode_of(s, "spine", "eth100")["forwarding_latency"]["unit"] =
                    json!("picoseconds_per_meter");
            }),
        ),
        (
            "a parameter",
            Box::new(|s: &mut Value| {
                mode_of(s, "spine", "eth100")["forwarding_latency"]["value"] =
                    json!({"parameter": "PORTS"});
            }),
        ),
        (
            "a fraction",
            Box::new(|s: &mut Value| {
                component(s, "duplex")["cable"]["propagation_delay"]["value"] =
                    json!({"literal": 4.9});
            }),
        ),
    ] {
        let temp = with_spec(&*edit);
        assert!(
            compile_in(&temp, ConstraintMode::Strict).is_err(),
            "{what} is refused"
        );
    }
}

// ---- Equal latency whichever way a packet goes (RT-ARCH-818: path spread, pair spread) ----
//
// Closed formulas. A cross-leaf path is leaf, spine, leaf: it crosses two trunks, and both are
// trunks to the hall of the spine it crosses (a trunk `j` goes to hall `j % 2`). With every trunk
// 400 m the minimum-hop paths between two computers all take the same time: the spread is zero.
// Lengthen the trunks to hall 1 by `D` millimeters and a path through a hall-1 spine takes
// `2 x (cable_half(400 m + D) - cable_half(400 m))` half-picoseconds more than one through a
// hall-0 spine (`2 x ceil(D x delay per meter)` picoseconds): that is the spread of every pair of
// computers on different leaves, since each leaf has trunks to both halls. Two computers on one
// leaf cross no trunk: their only minimum-hop path is through the leaf, spread zero.
use fabric_model::latency::Spread;

const LONGER_MM: u64 = 1_234;

fn trunks_to_hall_one_longer(design: String) -> String {
    let old = "ls_lane_cable #(.LENGTH_MM(400000)) trunk(";
    assert!(design.contains(old));
    design.replace(
        old,
        &format!("ls_lane_cable #(.LENGTH_MM(400000 + (j%2)*{LONGER_MM})) trunk("),
    )
}

/// The plane domain narrowed to the pair of computers `a` and `b` (the other six are a domain of
/// their own, as every computer must be in one), bounded to a path spread of zero.
fn narrowed_to_pair(a: u32, b: u32) -> impl Fn(String) -> String {
    move |constraints: String| {
        let at = "RT_REACHABILITY_TERMINALS $pins [get_domains fabric]";
        assert!(constraints.contains(at));
        constraints.replace(
            at,
            &format!(
                "RT_REACHABILITY_TERMINALS [list [lindex $pins {a}] [lindex $pins {b}]] [get_domains fabric]
    set rest {{}}
    for {{set i 0}} {{$i<8}} {{incr i}} {{ if {{$i != {a} && $i != {b}}} {{ lappend rest [lindex $pins $i] }} }}
    create_network_domain rest
    set_property RT_REACHABILITY_TERMINALS $rest [get_domains rest]"
            ),
        )
    }
}

fn spread_of(domain: &LatencyDomain) -> &Spread {
    domain.path_spread.as_ref().expect("a domain with a spread")
}

fn pair_spread_of(domain: &LatencyDomain) -> &Spread {
    domain.pair_spread.as_ref().expect("a domain with a spread")
}

fn by_name<'a>(compiled: &'a LatencyModel, name: &str) -> &'a LatencyDomain {
    compiled
        .latency_bounds
        .domains
        .iter()
        .find(|d| d.domain.ends_with(name.trim_start_matches("domain:")))
        .unwrap_or_else(|| panic!("domain {name}"))
}

#[test]
fn equal_trunks_give_a_path_spread_of_zero_and_the_pair_spread_is_reported_per_group() {
    let compiled = compile_example();
    let spec = spec_value();
    let expected = formula(&spec);
    let domain = domain(&compiled);
    let path = spread_of(domain);
    // By formula: every minimum-hop path between two computers crosses the same cables and the
    // same specifications, so the largest minus the smallest is zero, within a bound of zero.
    assert_eq!(path.state, LatencyState::WithinBound);
    assert_eq!(path.max_ps, Some(0));
    assert_eq!((path.worst_half_ps, path.worst_ps), (0, 0));
    assert_eq!(path.margin_ps, Some(0));
    assert!(path.differs.is_empty() && path.unstated.is_empty() && path.reason.is_none());
    // The pair spread is always reported; with no bound authored it has no bound or margin.
    let pair = pair_spread_of(domain);
    assert_eq!(pair.state, LatencyState::WithinBound);
    assert_eq!((pair.max_ps, pair.margin_ps), (None, None));
    assert_eq!(pair.worst_half_ps, 0);
    // The two groups: 4 pairs on one leaf cross one switch, 24 across leaves cross three; each
    // group's pairs all take the formula's time.
    assert_eq!(pair.groups.len(), 2);
    let (same, cross) = (&pair.groups[0], &pair.groups[1]);
    assert_eq!((same.switch_crossings, same.pairs), (1, 4));
    assert_eq!(
        (same.least_half_ps, same.most_half_ps),
        (expected.same_leaf_half, expected.same_leaf_half)
    );
    assert_eq!((cross.switch_crossings, cross.pairs), (3, 24));
    assert_eq!(
        (cross.least_half_ps, cross.most_half_ps),
        (expected.cross_half, expected.cross_half)
    );
}

#[test]
fn lengthening_the_trunks_to_one_hall_makes_exactly_the_cross_leaf_pairs_spread() {
    let spec = spec_value();
    let lane = delay(&spec, "lane-cable");
    let per_trunk = cable_half(400_000 + LONGER_MM, lane) - cable_half(400_000, lane);
    let expected = 2 * per_trunk;
    assert!(expected > 0);
    for a in 0..8u32 {
        for b in a + 1..8 {
            let temp = mutated(trunks_to_hall_one_longer, narrowed_to_pair(a, b), |_| {});
            // Under warn the finding is recorded and the build succeeds.
            let compiled = compile_in(&temp, ConstraintMode::Warn).unwrap();
            let name = format!("pair {a} {b}");
            let path = spread_of(by_name(&compiled, "domain:fabric"));
            if a / 2 == b / 2 {
                // Two computers on one leaf cross no trunk.
                assert_eq!(path.worst_half_ps, 0, "{name}");
                assert_eq!(path.state, LatencyState::WithinBound, "{name}");
                assert!(path.differs.is_empty(), "{name}");
            } else {
                assert_eq!(path.worst_half_ps, expected, "{name}");
                assert_eq!(path.worst_ps, expected / 2, "{name}");
                assert_eq!(path.state, LatencyState::OverBound, "{name}");
                assert_eq!(path.margin_ps, Some(-((expected / 2) as i64)), "{name}");
                // The finding names the trunk: the one specification that differs, at both legs
                // of each path, and which cables are on one path and not on the other.
                assert_eq!(path.differs.len(), 1, "{name}: {:?}", path.differs);
                let difference = &path.differs[0];
                assert_eq!(difference.component, "lane-shuffle.lane-cable.v1", "{name}");
                assert_eq!(difference.term, "propagation_delay", "{name}");
                assert_eq!(
                    difference.slow_half_ps - difference.fast_half_ps,
                    expected,
                    "{name}"
                );
                assert_eq!(difference.slow_instances.len(), 2, "{name}");
                assert_eq!(difference.fast_instances.len(), 2, "{name}");
                for trunk in &difference.slow_instances {
                    assert!(trunk.contains("trunk"), "{name}: {trunk}");
                }
                // Both paths are the same sequence of specifications: they differ in instances.
                assert_eq!(path.slow_path, path.fast_path, "{name}");
            }
        }
    }
    // The whole plane: its spread is the largest of them, and its warning names the spread.
    let temp = mutated(trunks_to_hall_one_longer, |c| c, |_| {});
    let compiled = compile_in(&temp, ConstraintMode::Warn).unwrap();
    // The plane domain's spread is the largest of them, and its warning names the spread.
    let plane = by_name(&compiled, "domain:fabric");
    assert_eq!(spread_of(plane).worst_half_ps, expected);
    assert!(compiled.latency_bounds.messages().iter().any(|m| {
        m.contains("fabric") && m.contains("path spread") && m.contains("over the bound")
    }));
    // The pair spread compares fastest paths, which all go through hall 0: zero per group.
    assert_eq!(pair_spread_of(plane).worst_half_ps, 0);
    // Strict fails the build, naming the spread clause.
    let error = format!(
        "{:#}",
        compile_in(&temp, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        error.contains("RT_MAX_LATENCY_PATH_SPREAD_PS")
            && error.contains("path spread")
            && error.contains("--constraints warn"),
        "{error}"
    );
}

#[test]
fn a_spread_bound_at_the_spread_is_within_and_one_picosecond_under_is_over_by_one() {
    let spec = spec_value();
    let lane = delay(&spec, "lane-cable");
    let spread_ps = (2 * (cable_half(400_000 + LONGER_MM, lane) - cable_half(400_000, lane))) / 2;
    let edit = |bound: u64| {
        mutated(
            trunks_to_hall_one_longer,
            move |c| {
                c.replace(
                    "RT_MAX_LATENCY_PATH_SPREAD_PS 0",
                    &format!("RT_MAX_LATENCY_PATH_SPREAD_PS {bound}"),
                )
            },
            |_| {},
        )
    };
    let at = compile_in(&edit(spread_ps), ConstraintMode::Strict).unwrap();
    let path = spread_of(domain(&at));
    assert_eq!(path.state, LatencyState::WithinBound);
    assert_eq!(path.margin_ps, Some(0));
    let under = edit(spread_ps - 1);
    assert!(compile_in(&under, ConstraintMode::Strict).is_err());
    let warned = compile_in(&under, ConstraintMode::Warn).unwrap();
    let path = spread_of(domain(&warned));
    assert_eq!(path.state, LatencyState::OverBound);
    assert_eq!(path.margin_ps, Some(-1));
    // The spread findings persist and reload; a strict rebuild over its spread bound is refused.
    let (_, db) =
        fabric_engine::model_store::physical::open_archive(warned.archive.path()).unwrap();
    let reopened = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        reopened.latency_bounds().unwrap(),
        Some(warned.latency_bounds.clone())
    );
    let strict_replay = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        fabric_engine::model_store::physical::rebuild_matching(
            &under.path().join("design.v"),
            strict_replay.path(),
            ConstraintMode::Strict,
            &warned.seal,
        )
        .unwrap_err()
    );
    assert!(error.contains("path spread"), "{error}");
    let sqlite_path = warned
        .archive
        .path()
        .join(fabric_engine::model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    assert!(fabric_engine::model_store::physical::open_sealed(&sqlite_path, &warned.seal).is_err());
}

#[test]
fn an_unstated_figure_on_a_minimum_hop_path_makes_the_spread_unknown_never_passing() {
    // The trunks state no delay (their stock is the patch cables' too).
    let temp = with_spec(|s| {
        component(s, "lane-cable")["cable"]
            .as_object_mut()
            .unwrap()
            .remove("propagation_delay");
    });
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let compiled = compile_in(&temp, mode).expect("unknown never fails the build");
        let path = spread_of(domain(&compiled));
        assert_eq!(path.state, LatencyState::Unknown);
        assert_eq!((path.margin_ps, path.worst_half_ps), (None, 0));
        assert!(
            path.unstated
                .iter()
                .any(|u| u.component == "lane-shuffle.lane-cable.v1"
                    && u.term == "propagation_delay"
                    && u.instances > 0),
            "{:?}",
            path.unstated
        );
        // The pair spread reads the same figures.
        assert_eq!(
            pair_spread_of(domain(&compiled)).state,
            LatencyState::Unknown
        );
        assert!(compiled.latency_bounds.messages().is_empty());
    }
}

#[test]
fn an_unstated_figure_on_a_part_no_minimum_hop_path_uses_leaves_the_spread_exact() {
    // A domain of the two computers of one leaf: their only minimum-hop path crosses the leaf's
    // eth400 side. The eth100 figure is unstated, on the uplinks they never use.
    let one_leaf = narrowed_to_pair(0, 1);
    let unstated_uplink = |s: &mut Value| {
        mode_of(s, "leaf", "eth100")
            .as_object_mut()
            .unwrap()
            .remove("forwarding_latency");
    };
    let temp = mutated(|d| d, one_leaf, unstated_uplink);
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    // The latency bound reaches the unstated figure; the spread reads only the paths it compares.
    assert_eq!(domain(&compiled).state, LatencyState::Unknown);
    let path = spread_of(domain(&compiled));
    assert_eq!(path.state, LatencyState::WithinBound);
    assert_eq!((path.worst_half_ps, path.margin_ps), (0, Some(0)));
    // Across leaves the same missing figure is on every path: unknown.
    let across = mutated(|d| d, |c| c, unstated_uplink);
    let compiled = compile_in(&across, ConstraintMode::Strict).unwrap();
    assert_eq!(spread_of(domain(&compiled)).state, LatencyState::Unknown);
}

#[test]
fn a_domain_with_only_a_spread_bound_is_assessed_and_one_with_no_latency_property_is_not() {
    let only_spread = with_constraints(|c| {
        c.lines()
            .filter(|l| !l.contains("RT_MAX_LATENCY_PS"))
            .collect::<Vec<_>>()
            .join("\n")
    });
    let compiled = compile_in(&only_spread, ConstraintMode::Strict).unwrap();
    let domain = domain(&compiled);
    assert!(!domain.bounded);
    assert_eq!(spread_of(domain).max_ps, Some(0));
    assert_eq!(spread_of(domain).state, LatencyState::WithinBound);
    // The domain's own figures are still reported.
    assert_eq!(domain.worst_half_ps, formula(&spec_value()).cross_half);
    assert_eq!(domain.margin_ps, None);
    let only_pair = with_constraints(|c| {
        c.lines()
            .filter(|l| !l.contains("RT_MAX_LATENCY_PS"))
            .map(|l| {
                l.replace(
                    "RT_MAX_LATENCY_PATH_SPREAD_PS 0",
                    "RT_MAX_LATENCY_PAIR_SPREAD_PS 0",
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let compiled = compile_in(&only_pair, ConstraintMode::Strict).unwrap();
    assert_eq!(pair_spread_of(self::domain(&compiled)).max_ps, Some(0));
    assert_eq!(spread_of(self::domain(&compiled)).max_ps, None);
    let none = with_constraints(|c| {
        c.lines()
            .filter(|l| !l.contains("RT_MAX_LATENCY_P"))
            .collect::<Vec<_>>()
            .join("\n")
    });
    let compiled = compile_in(&none, ConstraintMode::Strict).unwrap();
    assert!(compiled.latency_bounds.domains.is_empty());
}

#[test]
fn a_pair_spread_bound_names_the_two_pairs_and_their_paths() {
    // Leaf 0's computers hang on 4 m fibers instead of 3 m. Fastest paths then differ between
    // pairs that cross the same number of switches: on one leaf, leaf 0's pair (two 4 m fibers)
    // against any other leaf's (two 3 m): twice the added fiber delay; across leaves, a pair with
    // one leaf-0 computer against one without: once.
    let temp = mutated(
        |d| {
            let from = "ls_fiber #(.LENGTH_MM(3000)) fiber(";
            assert!(
                d.contains(from),
                "the fiber instance moved: edit the helper"
            );
            d.replace(
                from,
                "ls_fiber #(.LENGTH_MM(3000 + (l==0 ? 1000 : 0))) fiber(",
            )
        },
        |c| {
            c.replace(
                "RT_MAX_LATENCY_PATH_SPREAD_PS 0",
                "RT_MAX_LATENCY_PAIR_SPREAD_PS 0",
            )
        },
        |_| {},
    );
    let spec = spec_value();
    let fiber = delay(&spec, "fiber");
    let added = cable_half(4_000, fiber) - cable_half(3_000, fiber);
    let warned = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let pair = pair_spread_of(domain(&warned));
    assert_eq!(pair.state, LatencyState::OverBound);
    let spreads: Vec<(u32, u64)> = pair
        .groups
        .iter()
        .map(|g| (g.switch_crossings, g.most_half_ps - g.least_half_ps))
        .collect();
    assert_eq!(spreads, vec![(1, 2 * added), (3, added)]);
    // The domain's pair spread is the largest group's, with its two pairs and their paths.
    assert_eq!(pair.worst_half_ps, 2 * added);
    assert_eq!(pair.switch_crossings, Some(1));
    assert!(pair.fast.is_some() && pair.slow != pair.fast.clone().unwrap());
    assert!(!pair.slow_path.is_empty() && !pair.fast_path.is_empty());
    assert_eq!(pair.max_ps, Some(0));
    assert_eq!(pair.margin_ps, Some(-((2 * added).div_ceil(2) as i64)));
    assert_eq!(pair.differs.len(), 1, "{:?}", pair.differs);
    assert_eq!(pair.differs[0].component, "lane-shuffle.fiber.v1");
    let error = format!(
        "{:#}",
        compile_in(&temp, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        error.contains("RT_MAX_LATENCY_PAIR_SPREAD_PS") && error.contains("pair spread"),
        "{error}"
    );
}

#[test]
fn a_domain_too_large_for_the_flat_check_is_assessed_on_the_physical_term_track() {
    // Physical term-track compilation (4b.6 / RT-ARCH-1007) folds latency spread on terms
    // independently of the legacy flat spread budget.
    let bounded = with_constraints(|c| c);
    let built = fabric_engine::verilog_hops::with_latency_spread_budget(1, || {
        compile_in(&bounded, ConstraintMode::Strict).unwrap()
    });
    let path = spread_of(domain(&built));
    assert_eq!(path.state, LatencyState::WithinBound);
    assert_eq!(
        pair_spread_of(domain(&built)).state,
        LatencyState::WithinBound
    );
    assert_eq!(domain(&built).state, LatencyState::WithinBound);
    assert!(built.latency_bounds.messages().is_empty());
}

#[test]
fn an_over_bound_spread_counts_as_a_constraint_warning_for_the_resolver() {
    use fabric_engine::verilog_resolution::constraint_warnings_of;
    let count = |compiled: &LatencyModel| {
        constraint_warnings_of(&compiled.optical_budgets, &compiled.latency_bounds)
    };
    let clean = compile_example();
    let before = count(&clean);
    // One path spread over its bound adds exactly one; a spread within its bound adds none.
    let longer = mutated(trunks_to_hall_one_longer, |c| c, |_| {});
    let warned = compile_in(&longer, ConstraintMode::Warn).unwrap();
    assert_eq!(count(&warned), before + 1);
    // The pair spread of this mutation is zero (fastest paths all use hall 0): a bound of zero on
    // it is within, so adding it changes nothing.
    let both = mutated(
        trunks_to_hall_one_longer,
        |c| {
            let at = "RT_MAX_LATENCY_PATH_SPREAD_PS 0 [get_domains fabric]";
            assert!(c.contains(at));
            c.replace(
                at,
                &format!(
                    "{at}\n    set_property RT_MAX_LATENCY_PAIR_SPREAD_PS 0 [get_domains fabric]"
                ),
            )
        },
        |_| {},
    );
    let compiled = compile_in(&both, ConstraintMode::Warn).unwrap();
    assert_eq!(count(&compiled), before + 1);
    assert_eq!(
        compiled
            .latency_bounds
            .domains
            .iter()
            .map(|d| d.over_spreads().count())
            .sum::<usize>(),
        1
    );
}
