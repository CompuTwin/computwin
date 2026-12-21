#![cfg(feature = "verilog")]
//! The named-200MW halls checked on the term model (RT-ARCH-814 step 7c).
//!
//! The formulas of `Hs` (`support/hyperscale_200mw_formulas.rs`) are asserted twice: by the flat
//! oracle (`support/hyperscale_200mw_flat.rs`, a built `FabricDef`) and by the term oracle
//! (`support/hyperscale_200mw_terms.rs`, the rows of `term_lower`, nothing expanded). The small
//! halls prove the term oracle against the flat one, with staged wrong sources both must reject;
//! the full halls are asserted on the term model alone.
#[path = "support/concurrently.rs"]
mod concurrently;
use fabric_model::FabricDef;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::{fs, path::Path, path::PathBuf, time::Instant};

include!("support/topology_analysis.rs");
use topo::*;
include!("support/wired_design.rs");
#[path = "support/hyperscale_200mw_flat.rs"]
mod flat;
#[path = "support/hyperscale_200mw_formulas.rs"]
mod formulas;
#[path = "support/hyperscale_200mw_terms.rs"]
mod terms;
use flat::*;
use formulas::*;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const FULL: [Hs; 4] = [
    MW200_INTENT,
    MW200_STRUCTURE,
    PLANAR_INTENT,
    PLANAR_STRUCTURE,
];

fn small(h: &Hs) -> Hs {
    Hs {
        rows: 2,
        racks: 3,
        leaf_racks: 2,
        spines: 4,
        ..*h
    }
}

fn small_parameters(h: &Hs) -> Value {
    serde_json::json!({"ROWS": h.rows, "RACKS": h.racks, "LEAF_RACKS": h.leaf_racks,
        "UPLINKS": UPLINKS, "SPINES": h.spines})
}

use terms::on_terms;

/// The term oracle on the project at `design`.
fn term_oracle(h: &Hs, design: &Path) -> Result<Vec<String>, String> {
    on_terms(design, |cx, model| terms::term_violations(h, cx, model))
}

fn validate_fabric_root(fabric: &FabricDef) -> Result<(), String> {
    let catalog = fabric
        .checked_connector_catalog()
        .map_err(|e| format!("{e:#}"))?;
    fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::StructureBuild,
        &catalog,
        fabric_model::Unverified::new(fabric, fabric_model::Provenance::with_source("t", "t")),
    )
    .map(|_| ())
    .map_err(|e| format!("Build FabricDef root validation failed: {e}"))
}

fn expand_design_fabric(design: &Path) -> Result<FabricDef, String> {
    use fabric_engine::model_store::physical::{self, FailedChecks};
    let archive = tempfile::tempdir().map_err(|e| e.to_string())?;
    match physical::build_archive(design, archive.path(), Default::default(), false) {
        Ok(_) => {
            let (_, db) = physical::open_archive(archive.path()).map_err(|e| format!("{e:#}"))?;
            physical::load_primary(&db)
                .and_then(|s| s.fabric())
                .map_err(|e| format!("{e:#}"))
        }
        Err(error) if error.downcast_ref::<FailedChecks>().is_some() => {
            on_terms(design, |cx, model| {
                fabric_engine::build::expand::expand_derived(model, cx)
                    .map_err(|e| format!("{e:#}"))
            })?
        }
        Err(error) => Err(format!("{error:#}")),
    }
}

/// The expanded `FabricDef` + materialization analyses on the project at `design`.
fn expanded_oracle(h: &Hs, design: &Path) -> Result<Vec<String>, String> {
    let fabric = expand_design_fabric(design)?;
    let view = fabric_engine::materialization::materialize(&fabric, Default::default())
        .map_err(|e| format!("{e:#}"))?;
    Ok(hall_analyses(&fabric, &view, h, &h.expected()))
}

fn head(list: &[String]) -> &[String] {
    &list[..list.len().min(4)]
}

#[test]
fn small_halls_satisfy_the_formulas_on_both_tracks() {
    for full in FULL {
        let h = small(&full);
        let dir = stage(h.project, Some(small_parameters(&h)));
        let design = dir.path().join("design.v");
        let flat = expanded_oracle(&h, &design).unwrap();
        assert!(flat.is_empty(), "{} flat: {:#?}", h.project, head(&flat));
        let term = term_oracle(&h, &design).unwrap();
        assert!(term.is_empty(), "{} terms: {:#?}", h.project, head(&term));
        // The oracle is not vacuous: the other original's panel unit and plane ordinals differ.
        let other = Hs {
            panel_u: if h.panel_u.is_some() { None } else { Some(32) },
            plane_ordinals: !h.plane_ordinals,
            ..h
        };
        let wrong = term_oracle(&other, &design).unwrap();
        assert!(
            wrong.iter().any(|w| w.contains("panel unit"))
                && wrong.iter().any(|w| w.contains("plane ordinal")),
            "{}: {wrong:#?}",
            h.project
        );
    }
}

const PARAMETER_SEARCH_PART: &str = "RT_1017_200MW_SEARCH_PART";
const PARAMETER_SEARCH_TEST: &str = "hyperscale_200mw_parameter_search_has_no_flat_calls";
const FLAT_BOUNDARIES: [&str; 6] = [
    "flat_hdl_expand",
    "flat_fabric_construct",
    "flat_fabric_expand_full",
    "flat_fabric_expand_stored",
    "flat_fabric_view",
    "flat_model_list_placements",
];

/// Run the reduced law in the normal suite. The cluster also runs this law at
/// the stock population with `RT_1017_FULL_200MW=1`.
#[test]
fn hyperscale_200mw_parameter_search_has_no_flat_calls() {
    if let Ok(part) = std::env::var(PARAMETER_SEARCH_PART) {
        run_parameter_search_part(&part);
        return;
    }
    if std::env::var("RT_1017_FULL_200MW").as_deref() == Ok("1") {
        parameter_search_part("full", 2);
        return;
    }
    let length = parameter_search_part("length", 2);
    assert_eq!(length["selected"]["TRUNK_MM"], 3000);
    let guarded = parameter_search_part("guarded", 1);
    assert_eq!(guarded["selected"]["RACKS"], 3);
}

fn parameter_search_part(part: &str, lowered: usize) -> Value {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([PARAMETER_SEARCH_TEST, "--exact", "--nocapture"])
        .env(PARAMETER_SEARCH_PART, part)
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{part}: {stdout}\n{stderr}");
    let events = |name: &str| {
        let prefix = format!("stage_timing {name} ");
        stderr
            .lines()
            .filter(|line| line.starts_with(&prefix))
            .count()
    };
    let flat_calls = FLAT_BOUNDARIES.map(events);
    assert_eq!(flat_calls, [0; FLAT_BOUNDARIES.len()], "{part}");
    let lower_stage = format!("lower_{}_track", "term");
    assert_eq!(events(&lower_stage), lowered, "{part}");
    let receipt = stdout
        .lines()
        .find_map(|line| line.strip_prefix("RT1017 search "))
        .unwrap();
    let resolution = serde_json::from_str(receipt).unwrap();
    println!("RT1017 part={part} flat_calls={flat_calls:?} {receipt}");
    resolution
}

fn run_parameter_search_part(part: &str) {
    use fabric_engine::model_store;

    let full = part == "full";
    let guarded = part.ends_with("guarded");
    let h = if full {
        MW200_INTENT
    } else {
        small(&MW200_INTENT)
    };
    let dir = stage(h.project, (!full).then(|| small_parameters(&h)));
    let entry = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
    let (parameter, candidates, selected) = if guarded {
        manifest["parameters"]
            .as_object_mut()
            .unwrap()
            .remove("RACKS");
        ("RACKS", [3, 0], 3)
    } else {
        ("TRUNK_MM", [3100, 3000], 3000)
    };
    manifest["parameter_domains"] = serde_json::json!({(parameter): candidates});
    fs::write(&entry, serde_json::to_vec(&manifest).unwrap()).unwrap();

    let before = model_store::flat_expansions_started();
    let archive = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&entry, archive.path(), Default::default(), false)
            .unwrap();
    assert!(sealed.checks.instances > 1);
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let loaded = model_store::physical::load_primary(&db).unwrap();
    let model = &loaded.model;
    let computes: u128 = model
        .rows
        .keys()
        .filter(|row| row.table == fabric_model::normalized::Table::Computes)
        .map(|row| model.placement_counts.get(&row.term).copied().unwrap_or(0))
        .sum();
    assert_eq!(computes, h.computes() as u128);
    let resolution = loaded.producer["resolution"].clone();
    assert_eq!(model_store::flat_expansions_started(), before);
    println!(
        "RT1017 computes={computes} model_id={} sqlite_sha256={}",
        sealed.seal.model_id, sealed.seal.sha256
    );
    let records = resolution["candidates"].as_array().unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["parameters"][parameter], candidates[1]);
    assert_eq!(records[1]["parameters"][parameter], candidates[0]);
    assert_eq!(records[0]["feasible"], !guarded);
    assert_eq!(records[1]["feasible"], true);
    assert_eq!(resolution["selected"][parameter], selected);
    println!("RT1017 search {resolution}");
}

/// One staged wrong source: the edits, as (file of the staged project, text, replacement).
struct Edit {
    name: &'static str,
    /// Applies to a staged project; panics when the text it edits is not there exactly once.
    apply: fn(&Path),
}

const FABRIC: &str = "lib/topologies_hyperscale_200mw_fabric.v";

fn edit(dir: &Path, file: &str, from: &str, to: &str) {
    let path = dir.join(file);
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches(from).count(), 1, "{file}: {from}");
    fs::write(path, text.replacen(from, to, 1)).unwrap();
}

const RANK: &str = "rt_hs200_decimal_rank(k*8+t,(k*8+t)%LEAF_RACKS,LEAF_RACKS,ORDINALS)";
const UPLINK_FIBER: &str = "rt_hs200_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(UPLINK_MM)) cable(";

/// Replace the authored `set panel_u` value of the constraints with another one.
fn change_panel_unit(dir: &Path) {
    let path = dir.join("constraints.tcl");
    let text = fs::read_to_string(&path).unwrap();
    let line = text
        .lines()
        .find(|l| l.trim_start().starts_with("set panel_u "))
        .expect("a panel unit");
    let value = line.trim().trim_start_matches("set panel_u ").trim();
    let new = match value.parse::<u32>() {
        Ok(1) => "2".to_owned(),
        Ok(u) => (u - 1).to_string(),
        Err(_) => "7".to_owned(),
    };
    fs::write(path, text.replacen(line, &line.replace(value, &new), 1)).unwrap();
}

const EVERY_DESIGN: [&str; 3] = [
    "swap two leaf ports of one trunk",
    "change the panel rack unit",
    "remove one uplink",
];

fn edits() -> Vec<Edit> {
    vec![
        Edit {
            name: "swap two leaf ports of one trunk",
            apply: |d| {
                edit(
                    d,
                    FABRIC,
                    RANK,
                    "rt_hs200_decimal_rank((k==0&&t==0)?2:((k==0&&t==2)?0:k*8+t),(k*8+t)%LEAF_RACKS,LEAF_RACKS,ORDINALS)",
                )
            },
        },
        Edit {
            name: "change one trunk length",
            apply: |d| {
                edit(
                    d,
                    FABRIC,
                    "rt_hs200_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(TRUNK_MM)) cable(",
                    "rt_hs200_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM((k==0&&t==0&&p==0)?TRUNK_MM+100:TRUNK_MM)) cable(",
                )
            },
        },
        Edit {
            name: "move one compute to another panel position",
            apply: |d| {
                edit(
                    d,
                    FABRIC,
                    ".a(compute_back[k*NICS*8+p*8+(t+rt_hs200_rotation(k))%8]),",
                    ".a(compute_back[k*NICS*8+p*8+(((k==0&&p==0&&t==0)?1:((k==0&&p==0&&t==1)?0:t))+rt_hs200_rotation(k))%8]),",
                )
            },
        },
        Edit {
            name: "drop one NIC from one plane's domain",
            apply: |d| {
                edit(
                    d,
                    "constraints.tcl",
                    "foreach p [array names pins] {lappend pins($p) {*}[get_pins [format {%s/uplink[%d]} $computer $p]]}",
                    "foreach p [array names pins] {if {$t==7 && $p==1} {continue}; lappend pins($p) {*}[get_pins [format {%s/uplink[%d]} $computer $p]]}",
                )
            },
        },
        Edit {
            name: "swap two uplinks between spines",
            apply: |d| {
                edit(
                    d,
                    FABRIC,
                    ".b(targets[g*UPLINKS+u]));",
                    ".b(targets[g*UPLINKS+((g==0&&u==0)?1:((g==0&&u==1)?0:u))]));",
                )
            },
        },
        Edit {
            name: "change the panel rack unit",
            apply: change_panel_unit,
        },
        Edit {
            name: "rotate one rack's tray order",
            apply: |d| {
                edit(
                    d,
                    FABRIC,
                    ".ROT(rt_hs200_rotation(k))",
                    ".ROT((k==1)?((rt_hs200_rotation(k)+1)%8):rt_hs200_rotation(k))",
                )
            },
        },
        Edit {
            name: "remove one uplink",
            apply: |d| {
                edit(
                    d,
                    FABRIC,
                    UPLINK_FIBER,
                    "if(!(g==0&&u==0)) rt_hs200_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(UPLINK_MM)) cable(",
                )
            },
        },
        Edit {
            name: "change one uplink length",
            apply: |d| {
                edit(
                    d,
                    FABRIC,
                    UPLINK_FIBER,
                    "rt_hs200_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM((g==1&&u==3)?UPLINK_MM+500:UPLINK_MM)) cable(",
                )
            },
        },
    ]
}

#[test]
fn wrong_small_halls_are_rejected_on_both_tracks() {
    // The staged edits are independent builds: side by side, a few at a time.
    let mut jobs = Vec::new();
    for full in FULL {
        let h = small(&full);
        for edit in edits() {
            // All nine edits on the standard intent (2 planes) and the planar intent (4 planes);
            // three of them on the two structure originals, which build the same wiring.
            let every = full.panel_u.is_some() && full.plane_ordinals;
            if !every && !EVERY_DESIGN.contains(&edit.name) {
                continue;
            }
            jobs.push((h, edit));
        }
    }
    let outcomes = concurrently::map(&jobs, 4, |_, (h, edit)| {
        let dir = stage(h.project, Some(small_parameters(h)));
        (edit.apply)(dir.path());
        let design = dir.path().join("design.v");
        let on_flat = expanded_oracle(h, &design);
        let on_terms = term_oracle(h, &design);
        let label = format!("{} / {}", h.project, edit.name);
        // A track rejects an edit by a violation of its oracle or by refusing to build it.
        let verdict = |what: &str, r: &Result<Vec<String>, String>| match r {
            Ok(v) if v.is_empty() => panic!("{label}: the {what} oracle accepts the edit"),
            Ok(v) => format!("{} violations, e.g. {}", v.len(), v[0]),
            Err(e) => format!(
                "refuses to build: {}",
                e.chars().take(120).collect::<String>()
            ),
        };
        if on_flat.is_err() && on_terms.is_err() {
            return Some(format!("{label}: both refuse"));
        }
        eprintln!(
            "{label}\n  flat: {}\n  terms: {}",
            verdict("flat", &on_flat),
            verdict("term", &on_terms)
        );
        None
    });
    let rejected = outcomes.iter().filter(|o| o.is_none()).count();
    let refused: Vec<String> = outcomes.into_iter().flatten().collect();
    for line in &refused {
        eprintln!("{line}");
    }
    // Every staged edit builds on both tracks (an edit both refuse is replaced, not recorded).
    assert!(refused.is_empty(), "{refused:#?}");
    assert_eq!(rejected, 2 * edits().len() + 2 * EVERY_DESIGN.len());
}

// ---------------------------------------------------------------------------------------------
// Step 7y: the assertions of the flat full-size tests that `term_violations` does not cover (the
// unit functions, the authored elevations and frames, the distances between the sampled NICs, the
// root report, the store round trip), on all four designs, at full size and on the small halls.

/// Every step-7y assertion of one design: `(name, violations)`.
fn more_oracle(h: &Hs, design: &Path) -> Result<Vec<(&'static str, Vec<String>)>, String> {
    on_terms(design, |cx, model| terms::more_violations(h, cx, model))
}

fn names_with_violations(all: &[(&'static str, Vec<String>)]) -> Vec<&'static str> {
    all.iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(n, _)| *n)
        .collect()
}

#[test]
fn small_halls_satisfy_the_added_assertions_on_both_tracks() {
    for full in FULL {
        let h = small(&full);
        let dir = stage(h.project, Some(small_parameters(&h)));
        let design = dir.path().join("design.v");
        // The flat counterpart: the whole oracle and the trust root of the flat build.
        let flat = expanded_oracle(&h, &design).unwrap();
        assert!(flat.is_empty(), "{} flat: {:#?}", h.project, head(&flat));
        let expanded = expand_design_fabric(&design).unwrap();
        assert!(
            validate_fabric_root(&expanded).is_ok(),
            "{} flat root",
            h.project
        );
        let terms = more_oracle(&h, &design).unwrap();
        for (name, violations) in &terms {
            assert!(
                violations.is_empty(),
                "{} {name}: {:#?}",
                h.project,
                head(violations)
            );
        }
        // The unit functions cover every rack of the hall (by formula, inside the function), and
        // the units are not the whole hall: a unit term of a small hall is a rack, a leaf plane or
        // a spine plane.
        let covered =
            on_terms(&design, |cx, model| terms::unit_violations(&h, cx, model).1).unwrap();
        assert_eq!(covered.compute, (h.rows * h.racks) as u128, "{}", h.project);
        assert_eq!(
            covered.leaf,
            (h.rows * h.nics * h.leaf_racks) as u128,
            "{}",
            h.project
        );
        assert_eq!(covered.spine, (h.nics * h.spines) as u128, "{}", h.project);
        eprintln!("{} units: {covered:?}", h.project);
        // The assertions are not vacuous: the other original's formulas are rejected where they
        // differ (the panel unit is in the units and in the elevation rows).
        let other = Hs {
            panel_u: if h.panel_u.is_some() { None } else { Some(32) },
            ..h
        };
        let wrong = more_oracle(&other, &design).unwrap();
        let rejecting = names_with_violations(&wrong);
        assert!(
            rejecting.contains(&"units") && rejecting.contains(&"elevations"),
            "{}: {rejecting:?}",
            h.project
        );
    }
}

/// One staged wrong source and the step-7y assertions that must reject it (their names in
/// `more_violations`), besides the flat oracle.
struct Fault {
    name: &'static str,
    rejected_by: &'static [&'static str],
    apply: fn(&Path),
}

const DEVICES: &str = "lib/devices_hyperscale_200mw.v";
const COMPUTE_LINK: &str = ".b(switch_ports[(v%8)*576+t*72+v/8]));";

fn faults() -> Vec<Fault> {
    vec![
        Fault {
            // Two incidences of one computer trade NVSwitch ports (T5).
            name: "swap two NVLink incidences",
            rejected_by: &["units"],
            apply: |d| {
                edit(
                    d,
                    DEVICES,
                    COMPUTE_LINK,
                    ".b(switch_ports[(t==0&&v==0)?1:((t==0&&v==8)?0:((v%8)*576+t*72+v/8))]));",
                )
            },
        },
        Fault {
            // Two NVSwitch trays trade rack units (no overlap, no gap): the computers' still hold.
            name: "swap the rack units of two NVSwitch trays",
            rejected_by: &["units", "elevations"],
            apply: |d| {
                edit(
                    d,
                    "constraints.tcl",
                    "set_property RT_RACK_U [expr {40-$t}] [get_cells [format {trays[%d]/unit} $t]]",
                    "set_property RT_RACK_U [expr {($t==0)?39:(($t==1)?40:(40-$t))}] [get_cells [format {trays[%d]/unit} $t]]",
                )
            },
        },
        Fault {
            name: "move the leaf one unit down",
            rejected_by: &["units", "elevations"],
            apply: |d| {
                edit(
                    d,
                    "constraints.tcl",
                    "set_property RT_RACK_U 46 [get_cells leaf]",
                    "set_property RT_RACK_U 45 [get_cells leaf]",
                )
            },
        },
        Fault {
            name: "move the spine one unit down",
            rejected_by: &["units", "elevations"],
            apply: |d| {
                edit(
                    d,
                    "constraints.tcl",
                    "set_property RT_RACK_U 48 [get_cells spine]",
                    "set_property RT_RACK_U 47 [get_cells spine]",
                )
            },
        },
        Fault {
            name: "change the pitch of the racks of a row",
            rejected_by: &["frames"],
            apply: |d| edit(d, "constraints.tcl", "{$k*600}", "{$k*610}"),
        },
        Fault {
            name: "change the pitch of the leaf racks",
            rejected_by: &["frames"],
            apply: |d| {
                edit(
                    d,
                    "constraints.tcl",
                    "($width+$p*$leaf_racks+$l)*600",
                    "($width+$p*$leaf_racks+$l)*601",
                )
            },
        },
        Fault {
            name: "change the pitch of the spine racks",
            rejected_by: &["frames"],
            apply: |d| edit(d, "constraints.tcl", "{$s*600}", "{$s*610}"),
        },
        Fault {
            name: "change the spacing of the rows",
            rejected_by: &["frames"],
            apply: |d| edit(d, "constraints.tcl", "{$r*2400}", "{$r*2500}"),
        },
        Fault {
            name: "move the spine rows",
            rejected_by: &["frames"],
            apply: |d| {
                edit(
                    d,
                    "constraints.tcl",
                    "{($rows+$p)*2400}",
                    "{($rows+$p)*2400+100}",
                )
            },
        },
        Fault {
            // Two computers trade their trunk targets, so that the last computer of row 0 hangs
            // on the leaf of the first one: the formula graph puts them four hops apart (through
            // a spine), the lowered graph and the composed distances two leaf hops apart.
            name: "two computers trade their leaf ports",
            rejected_by: &["distances"],
            apply: |d| {
                const O: &str = "((k==RACKS-1&&t==7)?6:((k==0&&t==6)?(RACKS*8-1):(k*8+t)))";
                edit(
                    d,
                    FABRIC,
                    "leaf_back[(p*LEAF_RACKS+(k*8+t)%LEAF_RACKS)*30",
                    &format!("leaf_back[(p*LEAF_RACKS+{O}%LEAF_RACKS)*30"),
                );
                edit(
                    d,
                    FABRIC,
                    "+rt_hs200_decimal_rank(k*8+t,(k*8+t)%LEAF_RACKS,LEAF_RACKS,ORDINALS)]",
                    &format!("+rt_hs200_decimal_rank({O},{O}%LEAF_RACKS,LEAF_RACKS,ORDINALS)]"),
                );
            },
        },
    ]
}

#[test]
fn staged_faults_are_rejected_by_the_assertion_that_covers_them() {
    // The two intents: two and four planes. The staged faults are independent builds: side by
    // side, a few at a time.
    let mut jobs = Vec::new();
    for full in [MW200_INTENT, PLANAR_INTENT] {
        let h = small(&full);
        for fault in faults() {
            jobs.push((h, fault));
        }
    }
    let count = concurrently::map(&jobs, 4, |_, (h, fault)| {
        let dir = stage(h.project, Some(small_parameters(h)));
        (fault.apply)(dir.path());
        let design = dir.path().join("design.v");
        let label = format!("{} / {}", h.project, fault.name);
        let flat = expanded_oracle(h, &design);
        // A track rejects a fault by a violation or by refusing to build it; here both must
        // build, since each fault is authored to be a wrong design and no more.
        let flat = flat.unwrap_or_else(|e| panic!("{label}: the flat build refuses: {e}"));
        assert!(
            !flat.is_empty(),
            "{label}: the flat oracle accepts the fault"
        );
        let terms = more_oracle(h, &design)
            .unwrap_or_else(|e| panic!("{label}: the term build refuses: {e}"));
        let rejecting = names_with_violations(&terms);
        for name in fault.rejected_by {
            assert!(
                rejecting.contains(name),
                "{label}: {name} accepts the fault; rejecting: {rejecting:?}"
            );
        }
        eprintln!(
            "{label}: flat {} violations; terms reject by {rejecting:?}",
            flat.len()
        );
    })
    .len();
    assert_eq!(count, 2 * faults().len());
}

/// The first unit of the term of a compute rack, a leaf plane and a spine plane of a small hall,
/// tampered as the flat tests tamper the model: each tamper is rejected by the unit function that
/// covers it, and by the flat function it is the same as (`Racks::all` of the flat entry points).
#[test]
fn tampered_units_are_rejected_by_the_unit_functions() {
    use fabric_engine::build::unit;
    let h = small(&MW200_INTENT);
    let dir = stage(h.project, Some(small_parameters(&h)));
    on_terms(&dir.path().join("design.v"), |cx, model| {
        let mut seen = BTreeSet::new();
        for term in unit::oracle_terms(cx, model, 16_384).unwrap() {
            let u = unit::unit(cx, model, term).unwrap();
            let racks = Racks::under(&h, &u.at);
            let good = &u.fabric;
            assert!(!racks.is_empty(), "{}", u.at);
            if !racks.compute.is_empty() && seen.insert("compute") {
                assert!(compute_inventory(good, &h, &racks.compute).is_empty());
                assert!(nvlink_violations_over(good, &h, &racks.compute).is_empty());
                // NVLink: two incidences trade NVSwitch ports.
                let mut nvlink = good.clone();
                let links = &mut nvlink.internal_topology.as_mut().unwrap().logical_links;
                let last = links.len() - 1;
                let first = links.get(0).unwrap().to_port.to_string();
                let last_port = links.get(last).unwrap().to_port.to_string();
                links.get_mut(0).unwrap().to_port = last_port;
                links.get_mut(last).unwrap().to_port = first;
                assert!(!nvlink_violations_over(&nvlink, &h, &racks.compute).is_empty());
                // A lost incidence.
                let mut lost = good.clone();
                let links = &mut lost.internal_topology.as_mut().unwrap().logical_links;
                let second = links.get(1).unwrap().to_port.to_string();
                links.get_mut(0).unwrap().to_port = second;
                assert!(!nvlink_violations_over(&lost, &h, &racks.compute).is_empty());
                // The GPU-owned boundaries of a computer.
                let mut owned = good.clone();
                owned.internal_topology.as_mut().unwrap().instances[0]
                    .bindings
                    .pop();
                assert!(!nvlink_violations_over(&owned, &h, &racks.compute).is_empty());
                // The NVSwitch forwarding of a tray.
                let mut forwarding = good.clone();
                forwarding
                    .internal_topology
                    .as_mut()
                    .unwrap()
                    .device_forwarding
                    .pop();
                assert!(!nvlink_violations_over(&forwarding, &h, &racks.compute).is_empty());
                // Computer facts and an elevation.
                let mut facts = good.clone();
                facts.computes[0].num_nics += 1;
                assert!(!compute_inventory(&facts, &h, &racks.compute).is_empty());
                let mut elevated = good.clone();
                for placement in elevated.device_rack_placements.values_mut() {
                    placement.start_u += 1;
                }
                assert!(!compute_inventory(&elevated, &h, &racks.compute).is_empty());
                // One more rack visited than the unit holds.
                let mut more = racks.compute.clone();
                more.push((h.rows, h.racks));
                assert!(!compute_inventory(good, &h, &more).is_empty());
                assert!(!nvlink_violations_over(good, &h, &more).is_empty());
            }
            if !racks.leaf.is_empty() && seen.insert("leaf") {
                assert!(switch_elevations(good, &h, &racks.leaf, &[]).is_empty());
                let mut elevated = good.clone();
                for placement in elevated.device_rack_placements.values_mut() {
                    placement.start_u += 1;
                }
                assert!(!switch_elevations(&elevated, &h, &racks.leaf, &[]).is_empty());
            }
            if !racks.spine.is_empty() && seen.insert("spine") {
                assert!(switch_elevations(good, &h, &[], &racks.spine).is_empty());
                let mut elevated = good.clone();
                for placement in elevated.device_rack_placements.values_mut() {
                    placement.start_u += 1;
                }
                assert!(!switch_elevations(&elevated, &h, &[], &racks.spine).is_empty());
            }
            // The transceivers, the optics and the hierarchy of every unit.
            assert!(bound_transceiver_violations(good).is_empty());
            assert!(hierarchy_violations(good).is_empty());
            let mut lost = good.clone();
            if lost.transceivers.pop().is_some() {
                assert!(!bound_transceiver_violations(&lost).is_empty());
            }
            let mut optic = good.clone();
            if let Some(t) = optic.transceivers.first_mut() {
                t.catalog_ref = Some("OTHER-OPTIC".into());
                let mut union = optics_classes(good);
                for (class, catalogs) in optics_classes(&optic) {
                    union.entry(class).or_default().extend(catalogs);
                }
                assert!(optics_violations(&optics_classes(good)).is_empty());
                assert!(!optics_violations(&union).is_empty());
            }
            let mut orphan = good.clone();
            let gone = orphan
                .computes
                .first()
                .map(|d| d.path.clone())
                .or_else(|| orphan.switches.first().map(|s| s.path.clone()))
                .unwrap();
            orphan.graph_hierarchy.retain(|n| n.path != gone);
            assert!(!hierarchy_violations(&orphan).is_empty());
        }
        assert_eq!(
            seen.len(),
            3,
            "a compute, a leaf and a spine unit: {seen:?}"
        );
    })
    .unwrap();
}

/// The root report fails on a rack row that is not its typed Row (obligation 10, the one a
/// 200MW design can reach by a tamper: the lowering rejects the authored faults), with the
/// flat words, as the flat root of the expansion of the same tamper.
#[test]
fn a_tampered_rack_row_fails_the_root_report_as_it_fails_the_flat_root() {
    use fabric_engine::build::{expand, root_checks};
    use fabric_model::normalized::{Table, REL};
    let h = small(&MW200_INTENT);
    let dir = stage(h.project, Some(small_parameters(&h)));
    let design = dir.path().join("design.json");
    let clean_fabric = expand_design_fabric(&design).unwrap();
    assert!(validate_fabric_root(&clean_fabric).is_ok());
    on_terms(&design, |cx, model| {
        assert!(terms::root_violations(cx, model).is_empty());
        let mut tampered = model.clone();
        let key = tampered
            .rows
            .keys()
            .find(|k| k.table == Table::Racks && tampered.rows[k]["row"].as_str().is_some())
            .cloned()
            .expect("a rack with a row");
        tampered.rows.get_mut(&key).unwrap()["row"] = serde_json::json!(format!("{REL}/elsewhere"));
        let expanded = expand::expand_derived(&tampered, cx).unwrap();
        let flat = validate_fabric_root(&expanded).unwrap_err();
        assert!(flat.contains("physical-row-topology-scope"), "{flat}");
        let composed = root_checks::root_obligations(cx, &tampered).unwrap_err();
        assert_eq!(format!("{composed:#}"), flat);
        assert!(terms::root_violations(cx, &tampered)
            .iter()
            .any(|v| v.contains("physical-row-topology-scope")));
    })
    .unwrap();
}

/// The store: a file that was changed after it was sealed is refused by `open_sealed`, and a model
/// that is not the lowered one (another hall) is not equal to it.
#[test]
fn a_changed_store_file_is_refused_and_another_hall_is_not_the_loaded_model() {
    use fabric_engine::model_store;
    let h = small(&MW200_INTENT);
    let dir = stage(h.project, Some(small_parameters(&h)));
    let other = Hs {
        spines: h.spines + 1,
        ..h
    };
    let other_dir = stage(h.project, Some(small_parameters(&other)));
    let other_project =
        fabric_verilog::project::Project::load(other_dir.path().join("design.v")).unwrap();
    let other_model = on_terms(&other_dir.path().join("design.v"), |_, m| {
        fabric_engine::build::term_build::portable_cells(&other_project.root, m.clone()).unwrap()
    })
    .unwrap();
    let project = fabric_verilog::project::Project::load(dir.path().join("design.v")).unwrap();
    let out = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &dir.path().join("design.v"),
        out.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let path = out.path().join("model.sqlite");
    on_terms(&dir.path().join("design.v"), |_cx, model| {
        let portable =
            fabric_engine::build::term_build::portable_cells(&project.root, model.clone()).unwrap();
        let db = model_store::physical::open_sealed(&path, &built.seal).unwrap();
        let loaded = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(loaded.model, portable);
        assert_ne!(loaded.model, other_model);
        let mut bytes = fs::read(&path).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xff;
        fs::write(&path, bytes).unwrap();
        assert!(model_store::physical::open_sealed(&path, &built.seal).is_err());
    })
    .unwrap();
}
