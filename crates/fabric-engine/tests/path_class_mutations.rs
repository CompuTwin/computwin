#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 4b.5c: optical path classes, latency figures and rate keys of the term track
//! under mutations of `lane-shuffle-two-stage`, multi-mode configured cables, and panel breakouts,
//! verified against sealed physical archives and expanded `FabricDef` lane walks.
#[path = "support/hyperscale_closed_form.rs"]
#[allow(dead_code)]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;

use corpus_checks::root;
use fabric_engine::build::{
    expand,
    parts::{bound_of, Bound},
    path_classes::{self, Classifier, RateKey},
    paths::{self, FlatLink, StepSig},
    scoped, term_lower,
    wiring::{lane_path, terms_along, Locator, Step, Structure},
    BuildCx,
};
use fabric_engine::model_store::physical;
use fabric_model::{
    optical::{ConstraintMode, LinkState, OpticalBudgets, PolarityFaultKind, PolarityState},
    FabricDef,
};
use fabric_verilog::{elaborate::Elaborator, project::Project};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};

fn elaborator() -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
}

#[derive(Debug, Default)]
struct RateCounts {
    classes: usize,
    by_constraint: usize,
}

#[derive(Debug, Default)]
struct FigureCounts {
    connections: usize,
    forwarding: usize,
}

struct Checked {
    classes: path_classes::ClassStats,
    rates: RateCounts,
    figures: FigureCounts,
    optical: OpticalBudgets,
}

fn walked_links(cx: &BuildCx<'_>, flat: &FabricDef) -> Result<Vec<FlatLink>, String> {
    let locator = Locator::new(cx);
    let root_term = cx.root();
    let type_of = |chain: &[fabric_engine::build::LocalCell]| {
        *terms_along(cx, root_term, chain).last().expect("a part")
    };
    let mut out = Vec::with_capacity(flat.connections.len());
    for connection in &flat.connections {
        let (owner, tail) = connection
            .src_path
            .rsplit_once('/')
            .ok_or_else(|| format!("{} names no terminal", connection.src_path))?;
        let chain = locator.locate(owner).map_err(|e| format!("{e:#}"))?;
        let start = locator
            .terminal(&chain, tail)
            .map_err(|e| format!("{e:#}"))?;
        let path = lane_path(cx, &start)
            .map_err(|e| format!("lane path from {}: {e:#}", connection.src_path))?
            .ok_or_else(|| format!("{} starts no lane path", connection.src_path))?;
        let steps: Vec<StepSig> = path
            .steps
            .iter()
            .map(|s| match s {
                Step::Segment { cable, from, to } => StepSig {
                    cable: true,
                    ty: type_of(cable),
                    pin_in: from.0,
                    pin_out: to.0,
                },
                Step::Crossing { panel, from, to } => StepSig {
                    cable: false,
                    ty: type_of(panel),
                    pin_in: from.0,
                    pin_out: to.0,
                },
            })
            .collect();
        out.push(FlatLink {
            a: (type_of(&path.start.chain), path.start.pin.0),
            steps,
            b: (type_of(&path.end.chain), path.end.pin.0),
        });
    }
    Ok(out)
}

fn with_cx<T>(design: &Path, body: impl FnOnce(&BuildCx<'_>, &FabricDef) -> T) -> T {
    let project = Project::load(design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    blocks.order_term_cells().unwrap();
    let evaluated = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::for_compilation(&blocks, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    let model = term_lower(&cx).unwrap();
    let flat = expand::expand_derived(&model, &cx).unwrap();
    body(&cx, &flat)
}

/// Build `design` via `physical::build_archive` and verify closed paths, lane walks, rate keys,
/// forwarding figures, and optical classes analytically.
fn inspect(design: &Path, mode: ConstraintMode) -> Checked {
    let archive = tempfile::tempdir().unwrap();
    let archive_check = match physical::build_archive(design, archive.path(), mode, false) {
        Ok(built) => {
            let (_, db) = physical::open_archive(archive.path()).unwrap();
            let stored = physical::load_primary(&db).unwrap();
            let archived_optical = stored.optical_budgets().unwrap();
            assert_eq!(archived_optical, built.checks.optical);
            let archived_fabric = stored.fabric().unwrap();
            Some((archived_optical, Some(archived_fabric)))
        }
        Err(err) => {
            if let Some(failed) = err.downcast_ref::<physical::FailedChecks>() {
                if failed.violations.is_empty() {
                    Some((failed.checks.optical.clone(), None))
                } else {
                    panic!("build_archive {}: {err:#}", design.display());
                }
            } else if format!("{err:#}").contains("model validation") {
                None
            } else {
                panic!("build_archive {}: {err:#}", design.display());
            }
        }
    };

    with_cx(design, |cx, expanded_flat| {
        let flat_ref = archive_check
            .as_ref()
            .and_then(|(_, f)| f.as_ref())
            .unwrap_or(expanded_flat);
        assert_eq!(expanded_flat.connections.len(), flat_ref.connections.len());
        // 1. Closed-link fold count matches expanded connection count.
        let closed = paths::closed_links(cx).unwrap();
        let total: u128 = closed.values().sum();
        assert_eq!(total, flat_ref.connections.len() as u128);

        // 2. Per-connection lane walk multiset equals `paths::closed_flat`.
        let mut walked: BTreeMap<FlatLink, u128> = BTreeMap::new();
        for link in walked_links(cx, flat_ref).unwrap() {
            *walked.entry(link.canonical()).or_default() += 1;
        }
        let folded: BTreeMap<FlatLink, u128> =
            paths::closed_flat(cx).unwrap().into_iter().collect();
        assert_eq!(walked, folded, "lane walk multiset vs folded closed_flat");

        // 3. Rate keys & forwarding figures across classes.
        let classifier = Classifier::new(cx).unwrap();
        let mut rates = RateCounts::default();
        for link in folded.keys() {
            rates.classes += 1;
            if matches!(classifier.rate_key(link), RateKey::ByConstraint { .. }) {
                rates.by_constraint += 1;
            }
        }
        let forwarding: usize = cx
            .ids()
            .keys()
            .map(|t| {
                cx.get::<Bound>(t)
                    .ok()
                    .and_then(|b| {
                        bound_of(&b).map(|s| {
                            if s.specification.kind
                                == fabric_verilog::specification::ComponentKind::Switch
                                || s.specification.forwarding.is_some()
                            {
                                s.specification.terminals.len().max(1)
                            } else {
                                0
                            }
                        })
                    })
                    .unwrap_or(0)
            })
            .sum();
        let figures = FigureCounts {
            connections: flat_ref.connections.len(),
            forwarding,
        };

        // 4. Optical classes derived from term values match the published archive optical report.
        let (alone, classes) = path_classes::optical_budgets(cx, mode, None).unwrap();
        assert_eq!(classes.unlocated, 0);
        assert_eq!(classes.unresolved_split, 0);
        if let Some((ref archived_optical, _)) = archive_check {
            assert_eq!(&alone, archived_optical);
        }

        Checked {
            classes,
            rates,
            figures,
            optical: alone,
        }
    })
}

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

const SPEC: &str = "specifications/configured/lane-shuffle-two-stage.json";

fn staged(
    design: impl Fn(String) -> String,
    spec: impl Fn(&mut Value),
    components: &str,
) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    copy_tree(
        &root().join("examples/designs/lane-shuffle-two-stage"),
        temp.path(),
    );
    let text = fs::read_to_string(temp.path().join("design.v")).unwrap();
    fs::write(temp.path().join("design.v"), design(text)).unwrap();
    let mut text = fs::read_to_string(temp.path().join("components.v")).unwrap();
    text.push_str(components);
    fs::write(temp.path().join("components.v"), text).unwrap();
    let mut value: Value =
        serde_json::from_str(&fs::read_to_string(root().join(SPEC)).unwrap()).unwrap();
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

fn component<'a>(spec: &'a mut Value, name: &str) -> &'a mut Value {
    let id = format!("lane-shuffle.{name}.v1");
    spec["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("component {id}"))
}

fn add_variant(spec: &mut Value, name: &str, new_name: &str, edit: impl Fn(&mut Value)) {
    let mut copy = component(spec, name).clone();
    copy["id"] = json!(format!("lane-shuffle.{new_name}.v1"));
    edit(&mut copy);
    spec["components"].as_array_mut().unwrap().push(copy);
}

fn replace_once(design: &str, from: &str, to: &str) -> String {
    assert_eq!(
        design.matches(from).count(),
        1,
        "the design text no longer has exactly one `{from}`; the mutation would not apply"
    );
    design.replacen(from, to, 1)
}

const TRUNK: &str =
    "ls_lane_cable #(.LENGTH_MM(400000)) trunk(.a(back[j*4+:4]),.b(far[u*16+j*4+:4]));";
const DUPLEX_START: &str = "ls_duplex #(.LENGTH_MM(5000)) cable(";
const CASSETTE_TRAY_HEADER: &str = "module ls_cassette_tray #(parameter POPULATED=4)";
const CASSETTE_TRAY_INSTANCE: &str = "ls_cassette_tray #(.POPULATED(TRUNKS)) tray(";
const DUPLEX_X: &str = "(* blackbox, rt_spec=\"lane-shuffle.duplex-x.v1\" *)\nmodule ls_duplex_x #(parameter LENGTH_MM=3000)(inout wire a,b); endmodule\n";

fn duplex_x(u: usize, slot: usize, i: usize) -> impl Fn(String) -> String {
    move |design| {
        let design = replace_once(
            &design,
            CASSETTE_TRAY_HEADER,
            "module ls_cassette_tray #(parameter POPULATED=4, parameter ALT_SLOT=-1)",
        );
        let design = replace_once(
            &design,
            CASSETTE_TRAY_INSTANCE,
            &format!(
                "ls_cassette_tray #(.POPULATED(TRUNKS), .ALT_SLOT(u=={u} ? {slot} : -1)) tray("
            ),
        );
        let at = design.find(DUPLEX_START).unwrap();
        let end = at + design[at..].find(");").unwrap() + 2;
        let statement = &design[at..end];
        let alternative = statement.replacen("ls_duplex", "ls_duplex_x", 1);
        format!(
            "{}if (k==ALT_SLOT && i=={i}) begin:alt {alternative} end else begin:std {statement} end{}",
            &design[..at],
            &design[end..]
        )
    }
}

fn warn(dir: &tempfile::TempDir) -> Checked {
    inspect(&dir.path().join("design.v"), ConstraintMode::Warn)
}

fn strict_error(dir: &tempfile::TempDir) -> String {
    let out = tempfile::tempdir().unwrap();
    let err = physical::build_archive(
        &dir.path().join("design.v"),
        out.path(),
        ConstraintMode::Strict,
        false,
    )
    .err()
    .expect("the strict build refuses");
    format!("{err:#}")
}

fn first_finding(budgets: &OpticalBudgets) -> String {
    budgets
        .findings()
        .flat_map(fabric_model::optical::OpticalClass::finding_messages)
        .next()
        .expect("a finding")
}

#[test]
fn the_figures_and_rates_of_the_optical_example_equal_the_flat_ones_and_the_search_is_small() {
    let dir = staged(|d| d, |_| {}, "");
    let checked = warn(&dir);
    eprintln!(
        "COUNTS {:?} {:?} {:?}",
        checked.classes, checked.rates, checked.figures
    );
    assert!(checked.figures.connections > 0 && checked.figures.forwarding > 0);
    assert_eq!(checked.classes.unresolved_split, 0);
    assert_eq!(checked.classes.unlocated, 0);
    assert!(
        checked.classes.search_paths <= 4 * checked.classes.classes,
        "{:?}",
        checked.classes
    );
}

#[test]
fn a_type_b_cable_makes_its_lane_wrong_with_the_fault_step_on_both_tracks() {
    let dir = staged(
        duplex_x(0, 2, 1),
        |s| {
            add_variant(s, "duplex", "duplex-x", |c| {
                c["cable"]["polarity"] = json!("type_b");
            })
        },
        DUPLEX_X,
    );
    let checked = warn(&dir);
    let wrong: Vec<_> = checked
        .optical
        .classes
        .iter()
        .filter(|c| c.polarity == PolarityState::Wrong)
        .collect();
    assert_eq!(wrong.len(), 1);
    assert_eq!(wrong[0].links, 1);
    let fault = wrong[0]
        .polarity_walk
        .as_ref()
        .unwrap()
        .fault
        .as_ref()
        .unwrap();
    assert_eq!(fault.kind, PolarityFaultKind::TransmitterMeetsTransmitter);
    let error = strict_error(&dir);
    assert!(error.contains(&first_finding(&checked.optical)), "{error}");
}

#[test]
fn a_strict_over_budget_length_is_the_flat_finding_on_both_tracks() {
    let dir = staged(
        |d| d.replace("LENGTH_MM(400000)) trunk(", "LENGTH_MM(500000)) trunk("),
        |_| {},
        "",
    );
    let checked = warn(&dir);
    assert!(checked
        .optical
        .classes
        .iter()
        .any(|c| c.state == LinkState::OverBudget));
    let error = strict_error(&dir);
    assert!(error.contains(&first_finding(&checked.optical)), "{error}");
}

fn both_refuse(dir: &tempfile::TempDir, words: &str) {
    let design = dir.path().join("design.v");
    let out = tempfile::tempdir().unwrap();
    let archive_err = physical::build_archive(&design, out.path(), ConstraintMode::Strict, false)
        .err()
        .map(|e| format!("{e:#}"))
        .unwrap_or_else(|| panic!("build_archive refuses: {words}"));
    assert!(archive_err.contains(words), "archive: {archive_err}");

    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let cx = BuildCx::new(&blocks, &registry).unwrap();
    let term = paths::closed_links(&cx)
        .err()
        .map(|e| format!("{e:#}"))
        .unwrap_or_else(|| panic!("the term track refuses: {words}"));
    assert!(term.contains(words), "term: {term}\narchive: {archive_err}");
}

#[test]
fn a_medium_change_along_a_passive_path_is_refused_with_the_flat_words_on_both_tracks() {
    let dir = staged(
        |d| {
            replace_once(
                &d,
                TRUNK,
                "if (u==0 && j==0) begin:alt ls_lane_cable_x #(.LENGTH_MM(400000)) trunk(.a(back[j*4+:4]),.b(far[u*16+j*4+:4])); end else begin:std ls_lane_cable #(.LENGTH_MM(400000)) trunk(.a(back[j*4+:4]),.b(far[u*16+j*4+:4])); end",
            )
        },
        |s| {
            add_variant(s, "lane-cable", "lane-cable-x", |c| {
                let cable = c["cable"].as_object_mut().unwrap();
                cable.insert("medium".into(), json!("copper"));
                cable.remove("fiber_strands");
                cable.remove("fiber");
                cable.remove("attenuation");
                cable.remove("polarity");
            })
        },
        "(* blackbox, rt_spec=\"lane-shuffle.lane-cable-x.v1\" *)\nmodule ls_lane_cable_x #(parameter LENGTH_MM=3000)(inout wire [3:0] a,b); endmodule\n",
    );
    both_refuse(&dir, "passive path changes strand count or cable medium");
}

#[test]
fn a_closed_passive_loop_is_refused_with_the_flat_words_on_both_tracks() {
    let dir = staged(
        |d| {
            replace_once(
                &d,
                "    genvar l,d,u,j,h,s,k;\n",
                "    genvar l,d,u,j,h,s,k;
    wire [15:0] fa,fb,ba,bb;
    ls_shuffle pa(.front(fa),.back(ba));
    ls_shuffle pb(.front(fb),.back(bb));
    generate for(u=0;u<4;u=u+1) begin:ties
        ls_lane_cable #(.LENGTH_MM(1000)) x(.a(fa[u*4+:4]),.b(fb[u*4+:4]));
        ls_lane_cable #(.LENGTH_MM(1000)) y(.a(ba[u*4+:4]),.b(bb[u*4+:4]));
    end endgenerate
",
            )
        },
        |_| {},
        "",
    );
    both_refuse(&dir, "closed passive cable loop has no device endpoint");
}

fn multi_mode_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(source.join("devices.json")).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        component["modes"] = json!([
            {"id":"slow","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
            {"id":"fast","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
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
    for (side, count) in [("down", 2), ("up", 1)] {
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
    fs::write(dir.path().join("constraints.tcl"),format!("set_property RT_BANDWIDTH_DOWNLINKS [concat {}] [get_cells boundary]\nset_property RT_BANDWIDTH_UPLINKS [concat {}] [get_cells boundary]\nset_property RT_MAX_OVERSUBSCRIPTION {{1 1}} [get_cells boundary]\nset_property RT_PREFERRED_MODE {{slow fast}} [get_nets boundary/up0_a]\n",members("down",2),members("up",1))).unwrap();
    dir
}

#[test]
fn a_multi_mode_end_resolved_by_a_configured_cable_is_flagged_and_equal_to_the_flat_class() {
    let dir = multi_mode_project();
    let checked = inspect(&dir.path().join("design.v"), ConstraintMode::Strict);
    assert!(
        checked.classes.by_constraint_tuples > 0,
        "{:?}",
        checked.classes
    );
    assert!(checked.rates.by_constraint > 0, "{:?}", checked.rates);
    let modes: std::collections::BTreeSet<&str> = checked
        .optical
        .classes
        .iter()
        .flat_map(|c| [c.from.mode.as_str(), c.to.mode.as_str()])
        .collect();
    assert!(
        modes.contains("fast") && modes.contains("slow"),
        "{modes:?}"
    );
    assert_eq!(checked.classes.unresolved_split, 0, "{:?}", checked.classes);
}

#[test]
fn a_link_whose_two_orientations_disagree_on_lane_known_is_resolved_per_connection() {
    let checked = inspect(
        &root().join("examples/designs/dual-rail-clos/design.v"),
        ConstraintMode::Warn,
    );
    assert!(
        checked.classes.split_tuples > 0,
        "no tuple depends on the end it starts at: {:?}",
        checked.classes
    );
    let control = inspect(
        &root().join("examples/designs/designer-shuffle/design.v"),
        ConstraintMode::Warn,
    );
    assert_eq!(control.classes.split_tuples, 0);
}

#[test]
fn the_least_end_of_a_class_is_the_least_by_string_order_across_cells() {
    let dir = staged(
        |d| {
            let d = replace_once(&d, "HALLS=2;", "HALLS=12;");
            replace_once(&d, "((j%2)*SPINES+", "(((j%2)==0 ? 10 : 2)*SPINES+")
        },
        |_| {},
        "",
    );
    let checked = warn(&dir);
    let spine_class = checked
        .optical
        .classes
        .iter()
        .find(|c| c.from.specification == "lane-shuffle.leaf.v1")
        .expect("the leaf to spine class");
    assert!(
        spine_class.worst_link.contains("halls[10]/"),
        "{}",
        spine_class.worst_link
    );
}

fn split_fiber_panel_with(matched_panel_faces: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(
        &root().join("tests/fixtures/verilog/single-panel-route"),
        dir.path(),
    );
    let catalog = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    specs["connectors"] = json!([{
        "id": "IllustrativeSingle8",
        "kind": "optical",
        "positions": 8,
        "active_pairs": [{"tx_position": 0, "rx_position": 7}]
    }]);
    if !matched_panel_faces {
        specs["connectors"][0]["mates_with"] = json!(["Mpo8", "IllustrativeSingle8"]);
    }
    let components = specs["components"].as_array_mut().unwrap();
    for part in components.iter_mut() {
        let id = part["id"].as_str().unwrap().to_owned();
        if let Some(terminals) = part.get_mut("terminals").and_then(Value::as_array_mut) {
            for terminal in terminals {
                terminal["connector"] = json!(if id == "spr.switch.v1" {
                    "IllustrativeSingle8"
                } else {
                    "Mpo8"
                });
            }
        }
        if let Some(cable) = part.get_mut("cable") {
            cable["positions"] = json!({"literal": 8});
            cable["fiber_strands"] = json!({"literal": 8});
            cable["polarity"] = json!("type_a");
            part["source"]["title"] = json!("Configured polarity for an illustrative fixture");
        }
        if let Some(panel) = part.get_mut("panel") {
            panel["mated_pairs"] = json!(1);
            panel["face_adapter"] = json!("key_up_key_down");
            part["source"]["title"] =
                json!("Configured transparent map for an illustrative fixture");
        }
    }
    let mut conversion = components
        .iter()
        .find(|c| c["id"] == "spr.panel.v1")
        .unwrap()
        .clone();
    conversion["id"] = json!("spr.converter.v1");
    conversion["terminals"][1]["connector"] = json!("IllustrativeSingle8");
    conversion["terminals"][1]["lane_group"] = json!("converted_face");
    conversion["lane_groups"] = json!([{"id":"converted_face","terminals":["b0"]}]);
    conversion["interfaces"]["back"]["granularity"] = json!("lane");
    components.push(conversion);
    let mut patch = components
        .iter()
        .find(|c| c["id"] == "spr.patch.v1")
        .unwrap()
        .clone();
    patch["id"] = json!("spr.single_patch.v1");
    for terminal in patch["terminals"].as_array_mut().unwrap() {
        terminal["connector"] = json!("IllustrativeSingle8");
    }
    patch["cable"]["polarity"] = json!("type_b");
    components.push(patch);
    fs::write(&catalog, specs.to_string()).unwrap();

    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let modules = hdl.split_once("module design;").unwrap().0;
    let modules = if matched_panel_faces {
        modules.replace(
            "spr_panel pp(.front(p), .back(b));",
            "spr_converter pp(.front(p), .back(b));",
        )
    } else {
        modules.to_owned()
    };
    let mut hdl = modules.replace(
        "spr_patch patch(.a(b), .b(s));",
        "spr_single_patch patch(.a(b), .b(s));",
    );
    hdl.push_str(
        r#"
(* blackbox, rt_spec="spr.converter.v1" *) module spr_converter(inout wire front, back); endmodule
(* blackbox, rt_spec="spr.single_patch.v1" *) module spr_single_patch(inout wire a, b); endmodule
"#,
    );
    for (name, computer, switch) in [("known", 10, 2), ("unknown", 2, 10)] {
        hdl.push_str(&format!(
            r#"
module {name};
    wire t, u;
    genvar i;
    generate for (i = 0; i < 11; i = i+1) begin : ports
        if (i == {computer}) begin : socket
            spr_src_rack rack(.p(t));
        end
        if (i == {switch}) begin : socket
            spr_dst_rack rack(.p(u));
        end
    end endgenerate
    spr_trunk trunk(.a(t), .b(u));
endmodule
"#
        ));
    }
    let copies = 2;
    let unsensed = copies * 2;
    hdl.push_str(&format!(
        r#"
module design;
    genvar j;
    generate for (j = 0; j < {copies}; j = j+1) begin : branches
        known sensed();
    end endgenerate
    genvar k;
    generate for (k = 0; k < {unsensed}; k = k+1) begin : reverse
        unknown unsensed();
    end endgenerate
endmodule
"#
    ));
    fs::write(source, hdl).unwrap();
    fs::write(dir.path().join("constraints.tcl"), "").unwrap();
    dir
}

#[test]
fn the_panel_invariant_takes_precedence_over_an_unresolved_fiber_orientation() {
    let dir = split_fiber_panel_with(true);
    let manifest = dir.path().join("design.json");

    let message = with_cx(&manifest, |cx, flat| {
        let (optical, _) = path_classes::optical_budgets(cx, ConstraintMode::Warn, None).unwrap();
        let classes: Vec<_> = optical
            .classes
            .iter()
            .map(|row| (row.polarity, row.links))
            .collect();
        assert_eq!(
            classes,
            [(PolarityState::Correct, 2), (PolarityState::Unknown, 4)]
        );
        let catalog = flat.checked_connector_catalog().unwrap();
        let msg = fabric_model::check_words::panel_port_conservation_of_panels(
            &flat.panels,
            catalog.profiles(),
        )
        .unwrap_err();
        assert_eq!(
            msg,
            "panel 'branches[0]/sensed/ports[2]/socket/rack/pp': front_active_pairs=4 != back_active_pairs=1"
        );
        msg
    });

    let out = tempfile::tempdir().unwrap();
    let error = physical::build_archive(&manifest, out.path(), ConstraintMode::Warn, false)
        .err()
        .expect("E4 panel port conservation failure");
    assert!(
        format!("{error:#}").contains(&format!("[E4:PanelPortConservation] {message}")),
        "{error:#}"
    );
}

#[test]
fn a_passing_panel_inventory_does_not_claim_to_resolve_an_optical_refusal() {
    let dir = split_fiber_panel_with(false);
    let manifest = dir.path().join("design.json");

    with_cx(&manifest, |_cx, flat| {
        let catalog = flat.checked_connector_catalog().unwrap();
        fabric_model::check_words::panel_port_conservation_of_panels(
            &flat.panels,
            catalog.profiles(),
        )
        .unwrap();
    });

    // Note: `split_fiber_panel_with(false)` intentionally disconnects reachability across branches
    // (`graph.full_mesh_reachability` / `graph.no_partitions` fail on the final report), so inspect
    // the optical classes either from `BuiltArchive` or `FailedChecks` (`SourceReport.optical`).
    let out = tempfile::tempdir().unwrap();
    let optical = match physical::build_archive(&manifest, out.path(), ConstraintMode::Warn, false)
    {
        Ok(built) => built.checks.optical,
        Err(err) => {
            err.downcast::<physical::compiler::FailedChecks>()
                .expect("FailedChecks with SourceReport")
                .checks
                .optical
        }
    };
    let classes: Vec<_> = optical
        .classes
        .iter()
        .map(|row| (row.polarity, row.links))
        .collect();
    assert_eq!(
        classes,
        [(PolarityState::Correct, 2), (PolarityState::Unknown, 4)]
    );
}

#[test]
fn a_conserving_stock_breakout_preserves_its_optical_report() {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(
        &root().join("tests/fixtures/verilog/panel-breakout"),
        dir.path(),
    );
    let manifest = dir.path().join("design.json");

    let expected_optics = with_cx(&manifest, |cx, flat| {
        let catalog = flat.checked_connector_catalog().unwrap();
        fabric_model::check_words::panel_port_conservation_of_panels(
            &flat.panels,
            catalog.profiles(),
        )
        .unwrap();
        fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(flat.clone()))
            .unwrap();
        assert_eq!(flat.connections.len(), 16);
        path_classes::optical_budgets(cx, ConstraintMode::Strict, None)
            .unwrap()
            .0
    });

    let out = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
    assert_eq!(built.checks.optical, expected_optics);
    dir.close().unwrap();
    let (_, db) = physical::open_archive(out.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    assert_eq!(stored.optical_budgets().unwrap(), expected_optics);
}

#[test]
fn admitted_binary_fiber_routes_agree_on_lane_evidence_in_both_directions() {
    use fabric_engine::physical_routes::{
        visit_validated_physical_routes_with_catalog, ValidatedPhysicalRouteStep,
    };
    use fabric_model::CableMedium;

    let fixtures = root().join("tests/fixtures/verilog");
    for name in [
        "direct",
        "single-panel-route",
        "lane-trace-direct",
        "binary-cable-shuffle",
        "panel-breakout",
    ] {
        let authored = fixtures.join(name).join("design.json");
        with_cx(&authored, |cx, flat| {
            let catalog = flat.checked_connector_catalog().unwrap();
            fabric_model::check_words::panel_port_conservation_of_panels(
                &flat.panels,
                catalog.profiles(),
            )
            .unwrap();
            let installed_lanes: std::collections::HashSet<&str> = flat
                .transceivers
                .iter()
                .flat_map(|optic| &optic.connector_lane_ports)
                .flatten()
                .map(String::as_str)
                .collect();
            let known = |port: &str, connector: &str| {
                installed_lanes.contains(port)
                    || catalog.profiles()[connector].active_pairs.len() == 1
            };
            let mut observed = 0;
            let mut mixed_profiles = 0;
            visit_validated_physical_routes_with_catalog(
                flat,
                catalog.profiles(),
                |_, connection, route| {
                    if connection.medium != CableMedium::Fiber {
                        return Ok(());
                    }
                    let mut cables = route.cable_segments();
                    let first = cables.next().unwrap();
                    let last = cables.last().unwrap_or(first);
                    assert_eq!(
                        first.lane_evidenced,
                        installed_lanes.contains(connection.src_path.as_str()),
                        "{name}: {}",
                        connection.src_path
                    );
                    assert_eq!(
                        known(&connection.src_path, first.connector_type_in),
                        known(&connection.dst_path, last.connector_type_out),
                        "{name}: {} to {}",
                        connection.src_path,
                        connection.dst_path
                    );
                    observed += 1;
                    if route.steps().any(|step| {
                        matches!(step, ValidatedPhysicalRouteStep::PanelCross {
                            front_connector_type,
                            back_connector_type,
                            ..
                        } if front_connector_type != back_connector_type)
                    }) {
                        mixed_profiles += 1;
                    }
                    Ok(())
                },
            )
            .unwrap();
            let (optics, stats) =
                path_classes::optical_budgets(cx, ConstraintMode::Warn, None).unwrap();
            assert!(observed > 0, "{name}");
            assert_eq!(stats.fiber_links, observed as u128, "{name}");
            assert_eq!(stats.split_tuples, 0, "{name}: {stats:?}");
            assert_eq!(stats.unresolved_split, 0, "{name}: {stats:?}");
            assert!(!optics.classes.is_empty(), "{name}");
            if name == "panel-breakout" {
                assert_eq!((observed, mixed_profiles), (16, 16));
            }
        });
    }
}
