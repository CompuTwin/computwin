#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 6b: the composed `RT_RACK_U` validation on the reduced 2 GW fixture. A fault
//! of a rack-unit clause is worded by the term track (`build::classes`) with the words of the flat
//! build (`verilog_constraints::{place_in_rack, rack_overlap}`): the same message, the absolute
//! paths of the least placement that owns the clause, where the clause was written. Each mutated
//! design is built flat and by term and the words are compared.
#[path = "support/hyperscale_closed_form.rs"]
#[allow(dead_code)]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;

use closed_form::Cfg;
use corpus_checks::root;
use fabric_engine::build::{term_lower as lower, BuildCx};
use fabric_model::optical::ConstraintMode;
use fabric_verilog::{elaborate::Elaborator, project::Project};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};

fn fixture() -> std::path::PathBuf {
    root().join("tests/fixtures/verilog/hyperscale-2gw")
}

const SMALL: Cfg = Cfg {
    halls: 1,
    floors: 1,
    spine_halls: 1,
    rows: 2,
    racks: 2,
    floor_scope: 0,
    spine_faces: 128,
};

fn stage(cfg: Cfg, constraints: impl Fn(String) -> String) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "components.v", "specifications.json"] {
        fs::copy(fixture().join(name), dir.path().join(name)).unwrap();
    }
    let script = fs::read_to_string(fixture().join("constraints.tcl")).unwrap();
    fs::write(dir.path().join("constraints.tcl"), constraints(script)).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(fixture().join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = json!({
        "HALLS": cfg.halls, "FLOORS": cfg.floors, "SPINE_HALLS": cfg.spine_halls,
        "ROWS_PER_HALL": cfg.rows, "RACKS_PER_ROW": cfg.racks, "FLOOR_SCOPE": cfg.floor_scope,
        "SPINE_FACES": cfg.spine_faces
    });
    manifest["resource_budgets"] = json!({
        "constraint_seconds": 1800, "resolution_seconds": 1800, "constraint_commands": 5000000,
        "constraint_memory_bytes": 34359738368u64
    });
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

fn archive_verdict(design: &Path) -> String {
    let archive = tempfile::tempdir().unwrap();
    match fabric_engine::model_store::physical::build_archive(
        design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    ) {
        Ok(_) => "ok".to_owned(),
        Err(e) => {
            let words = format!("{e:#}");
            match words.strip_prefix("infeasible: ") {
                Some(rest) => rest
                    .split_once("first rejection: ")
                    .map_or(words.clone(), |(_, rejection)| rejection.to_owned()),
                None => words,
            }
        }
    }
}

/// The words with which the term track refuses the design, or `ok`.
fn term(design: &Path) -> String {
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
        lower(&cx)?;
        Ok(())
    };
    match run() {
        Ok(()) => "ok".to_owned(),
        Err(e) => format!("{e:#}"),
    }
}

fn same_words(name: &str, constraints: impl Fn(String) -> String, expected: &str) -> String {
    let dir = stage(SMALL, constraints);
    let design = dir.path().join("design.v");
    let (archived, term) = (archive_verdict(&design), term(&design));
    eprintln!("rack-u {name}: {term}");
    assert!(
        archived.contains(expected),
        "{name}: build_archive says {archived}, not {expected}"
    );
    assert_eq!(archived, term, "{name}: build_archive against term");
    archived
}

fn replace(text: String, from: &str, to: &str) -> String {
    assert!(text.contains(from), "the fixture no longer holds {from}");
    text.replacen(from, to, 1)
}

#[test]
fn the_unmutated_fixture_passes_on_both_tracks() {
    let dir = stage(SMALL, |t| t);
    let design = dir.path().join("design.v");
    assert_eq!(
        (archive_verdict(&design).as_str(), term(&design).as_str()),
        ("ok", "ok")
    );
}

#[test]
fn a_device_past_the_capacity_of_its_rack_is_worded_as_the_flat_build_words_it() {
    // The first leaf of each group from U 48: its two units end past the 48 of the rack. (One
    // block type holds every leaf rack, so the fault is in one term.)
    let words = same_words(
        "capacity",
        |t| {
            replace(
                t,
                "        for {set o 0} {$o<4} {incr o} {\n            set_property RT_RACK_U [expr {$base+2*$pairs+2*$o}]",
                "        for {set o 0} {$o<4} {incr o} {\n            set_property RT_RACK_U [expr {$o==0 ? 48 : $base+2*$pairs+2*$o}]",
            )
        },
        "exceeding",
    );
    // The first placement of the rack by string order, with where the clause was written.
    assert!(words.contains("constraints.tcl:"), "{words}");
    assert!(
        words.contains("/leaf_racks[0]/rack/groups[0]/group/leaves[0]/leaf occupies U48..U49"),
        "{words}"
    );
}

#[test]
fn a_target_that_is_not_equipment_is_worded_as_the_flat_build_words_it() {
    let words = same_words(
        "not equipment",
        |t| {
            replace(t, "    for {set g 0} {$g<2} {incr g} {\n        set base", "    set_property RT_RACK_U 1 [get_cells {groups[0]/group/panels[0]/tray/slots[0]/legs[0]/patch}]\n    for {set g 0} {$g<2} {incr g} {\n        set base")
        },
        "cannot occupy rack units",
    );
    assert!(words.contains("component kind Cable"), "{words}");
}

#[test]
fn two_block_types_that_fault_are_worded_by_the_natural_first_fault_on_both_tracks() {
    // The node racks of even and odd position are two block types (PARITY), both with a fault.
    // Both tracks word the natural first fault: the flat build checks the clauses in natural path
    // order of their targets (computers[1] before computers[10], node_racks[0] before [1]), and the
    // term track words the class whose first placement is first in natural path order. The
    // words are the same, the placement included.
    let dir = stage(SMALL, |t| {
        replace(
            t,
            "[expr {$c+1}] [get_cells [format {computers[%d]/unit} $c]]",
            "[expr {$c+48}] [get_cells [format {computers[%d]/unit} $c]]",
        )
    });
    let design = dir.path().join("design.v");
    let (archived, term) = (archive_verdict(&design), term(&design));
    assert!(
        archived.contains("/node_racks[0]/rack/computers[1]/unit occupies U49..U49"),
        "{archived}"
    );
    assert_eq!(archived, term);
}

#[test]
fn a_module_of_a_tray_is_worded_as_the_flat_build_words_it() {
    same_words(
        "tray module",
        |t| {
            replace(t, "    for {set g 0} {$g<2} {incr g} {\n        set base", "    set_property RT_RACK_U 1 [get_cells {groups[0]/group/panels[0]/tray/slots[0]/part}]\n    for {set g 0} {$g<2} {incr g} {\n        set base")
        },
        "has no rack height of its own; place the tray",
    );
}

#[test]
fn two_leaves_on_one_unit_overlap_as_the_flat_build_words_it() {
    let words = same_words(
        "overlap",
        |t| replace(t, "[expr {$base+2*$pairs+2*$o}]", "[expr {$base+2*$pairs}]"),
        " overlap: ",
    );
    // Both origins are named.
    assert_eq!(words.matches("constraints.tcl:").count(), 2, "{words}");
}

#[test]
fn a_clause_that_gives_a_target_two_starts_is_worded_as_the_flat_build_words_it() {
    same_words(
        "conflicting",
        |t| {
            replace(t, "    for {set s 0} {$s<9} {incr s} {\n        set_property RT_RACK_U [expr {19+$s}]", "    set_property RT_RACK_U 40 [get_cells {computers[0]/unit}]\n    for {set s 0} {$s<9} {incr s} {\n        set_property RT_RACK_U [expr {19+$s}]")
        },
        "conflicting",
    );
}
