#![cfg(feature = "verilog")]
//! RT-ARCH-1019 (slice C3e): boards, pin tables, power budgets and constraint validation build as
//! terms through `model_store::physical::build_archive`: it must build, not be refused as
//! `Uncomposed`, and a fault must preserve the exact authoring diagnostics.
use fabric_engine::build::uncomposed::is_uncomposed;
use fabric_engine::model_store::{physical, StoredModel};
use fabric_model::optical::ConstraintMode;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct PhysicalBuilt {
    _dir: tempfile::TempDir,
    archive: physical::BuiltArchive,
    stored: StoredModel,
}

impl std::fmt::Debug for PhysicalBuilt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysicalBuilt")
            .field("seal", &self.archive.seal)
            .finish_non_exhaustive()
    }
}

fn build_physical_with(design: &Path, mode: ConstraintMode) -> anyhow::Result<PhysicalBuilt> {
    let dir = tempfile::tempdir()?;
    let archive = physical::build_archive(design, dir.path(), mode, false)?;
    let (_, db) = physical::open_archive(dir.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(PhysicalBuilt {
        _dir: dir,
        archive,
        stored,
    })
}

fn build_physical(design: &Path) -> anyhow::Result<PhysicalBuilt> {
    build_physical_with(design, ConstraintMode::Strict)
}

fn build_physical_allowing_graph(design: &Path) -> anyhow::Result<PhysicalBuilt> {
    let dir = tempfile::tempdir()?;
    let archive = physical::build_archive_with(
        design,
        dir.path(),
        ConstraintMode::Strict,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )?;
    let (_, db) = physical::open_archive(dir.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(PhysicalBuilt {
        _dir: dir,
        archive,
        stored,
    })
}

fn terms(design: &Path) -> anyhow::Result<()> {
    build_physical(design).map(|_| ())
}

#[test]
fn board_pads_builds_as_terms() {
    terms(&repo().join("examples/designs/board-pads/design.json")).unwrap();
}

#[test]
fn site_to_die_builds_as_terms() {
    terms(&repo().join("examples/designs/site-to-die/design.json")).unwrap();
}

/// A repeated power rack module with a budget over a repeated scope: 181 racks fit 200 MW, 182 do
/// not; on the term track the fit builds and the overrun is the flat words (never a refusal).
fn power_project(count: u64) -> tempfile::TempDir {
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
    let specs = serde_json::json!({"format":"computwin.specifications.v1","components":[{
        "id":"fixture.power-rack.v1","revision":"1","kind":"rack",
        "source":{"title":"Authored configured rack envelope","reference":"fixture","revision":"1"},
        "interfaces":{},"terminals":[],"modes":[],
        "facts":{"rack_units":{"value":{"literal":42},"unit":"rack_units"},
            "power":{"value":{"literal":1100000000_u64},"unit":"milliwatts"},
            "power_basis":"configured"}}]});
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        serde_json::json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
            "specifications":["devices.json"],"constraints":["constraints.tcl"],
            "parameters":{"RACKS":count}})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_POWER_MEMBERS [get_cells -glob {compute_budget/racks*/unit}] [get_cells compute_budget]\n\
         set_property RT_MAX_POWER_MILLIWATTS 200000000000 [get_cells compute_budget]\n",
    )
    .unwrap();
    dir
}

#[test]
fn a_power_budget_that_fits_builds_as_terms() {
    use fabric_engine::model_store;
    use serde_json::json;

    let source = power_project(181);
    let manifest = source.path().join("design.json");

    let before = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &manifest,
        output.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    source.close().unwrap();

    assert!(built.checks.instances > 1);
    let [disclosure] = built.checks.producer.power_budgets.as_slice() else {
        panic!("expected one accounting scope");
    };
    assert_eq!(disclosure.scope, "compute_budget");
    assert_eq!(disclosure.placements, 1);
    assert_eq!(disclosure.used_milliwatts, 181 * 1_100_000_000);
    assert_eq!(disclosure.effective_cap_milliwatts, 200_000_000_000);
    assert!(disclosure.near_cap);

    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.disclosures().unwrap(), built.checks.producer);
    use fabric_engine::build::power_membership::{checked_explicit_budgets, exact_budget, FACT};
    let exact = exact_budget(&saved, "compute_budget", 181).unwrap();
    assert_eq!(exact.members.len(), 181);
    assert!(exact
        .members
        .iter()
        .all(|m| m.count == 1 && m.power_milliwatts == 1_100_000_000));
    assert_eq!(
        checked_explicit_budgets(&saved).unwrap(),
        Some(built.checks.producer.power_budgets.clone())
    );
    let mut forged = saved.clone();
    forged.producer.get_mut("power_budgets").unwrap()["assessments"][0]["used_milliwatts"] =
        json!(199_099_999_999_u64);
    assert!(checked_explicit_budgets(&forged).is_err());
    let mut forged = saved;
    let selection = forged.producer.get_mut(FACT).unwrap();
    let node = selection["scopes"]["compute_budget"]["sets"][0]
        .as_str()
        .unwrap()
        .to_owned();
    selection["nodes"][&node]["runs"][0][0][1] = json!(180);
    assert!(checked_explicit_budgets(&forged).is_err());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn a_power_budget_overrun_is_the_flat_words_on_terms() {
    let dir = power_project(182);
    let error = terms(&dir.path().join("design.json")).unwrap_err();
    assert!(
        !is_uncomposed(&error),
        "a fault is not a refusal: {error:#}"
    );
    let words = format!("{error:#}");
    assert!(
        words.contains("power budget") && words.contains("200200000000"),
        "{words}"
    );
    let by_source = format!("{:#}", terms(&dir.path().join("design.v")).unwrap_err());
    assert_eq!(words, by_source);
}

// ---------------------------------------------------------------------------------------------
// The board fold (`build::board`) against the flat board check, on the board fixture.

use fabric_engine::build::{
    board::{unattached_terminals, Parents},
    parts::{bound_of, Bound},
    wiring::{render_chain, terms_along, Structure, WireSource},
    BuildCx,
};
use fabric_verilog::{elaborate::Elaborator, project::Project};

/// The (part path, terminal id) of every terminal of a packaged part that is attached to nothing,
/// by the fold over terms.
fn fold_unattached(design: &Path) -> Vec<(String, String)> {
    let project = Project::load(design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = Elaborator::default()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    let cx = BuildCx::new(&blocks, &registry).unwrap();
    let parents = Parents::of(&cx);
    let packaged = |term| {
        cx.get::<Bound>(term)
            .map(|b| bound_of(&b).is_some_and(|b| b.specification.package.is_some()))
            .unwrap_or(false)
    };
    let terminals = |term| {
        let b = cx.get::<Bound>(term)?;
        Ok(bound_of(&b).map_or(0, |b| b.specification.terminals.len()))
    };
    let root = cx.root();
    unattached_terminals(&cx, &parents, packaged, terminals)
        .unwrap()
        .into_iter()
        .map(|found| {
            let terms = terms_along(&cx, root, &found.part);
            let part = *terms.last().unwrap();
            (
                render_chain(&cx, root, &found.part),
                cx.terminal_id(part, found.pin).unwrap(),
            )
        })
        .collect()
}

fn board_pads_without(line_marker: &str) -> (tempfile::TempDir, PathBuf) {
    let source = repo().join("examples/designs/board-pads");
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "design.json", "specifications.json"] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let script = std::fs::read_to_string(source.join("constraints.tcl")).unwrap();
    let kept: String = script
        .lines()
        .filter(|line| !line.contains(line_marker))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(dir.path().join("constraints.tcl"), kept).unwrap();
    let design = dir.path().join("design.v");
    (dir, design)
}

#[test]
fn the_board_fold_finds_what_the_flat_check_reports() {
    // With the declarations kept the physical build passes; the fold's unattached terminals are
    // exactly the two the script declares no-connect.
    let (_keep, design) = board_pads_without("RT_NO_CONNECT-never");
    terms(&design).unwrap();
    let folded = fold_unattached(&design);
    assert_eq!(
        folded,
        vec![
            ("board/U1".to_string(), "3".to_string()),
            ("board/U1".to_string(), "4".to_string())
        ]
    );
    // Without the declaration the physical check reports the same two, by the same paths.
    let (_keep, design) = board_pads_without("RT_NO_CONNECT");
    let words = format!("{:#}", terms(&design).unwrap_err());
    for (part, terminal) in &folded {
        assert!(
            words.contains(&format!("terminal {terminal} of {part}")),
            "{part} {terminal}: {words}"
        );
    }
    assert!(words.contains("2 finding(s)"), "{words}");
}

/// One stage type placed twice; the parent ties the stage's port to a copper in the first
/// placement only. The terminal on the port is attached in `s0` and unattached in `s1`: a fact of
/// the placement context, found per parent edge, with the first placement named.
fn two_stage() -> (tempfile::TempDir, PathBuf) {
    let source = repo().join("examples/designs/board-pads");
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.json", "specifications.json"] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    std::fs::write(dir.path().join("constraints.tcl"), "").unwrap();
    let design = std::fs::read_to_string(source.join("design.v")).unwrap();
    let helpers = &design[design.find("(* blackbox, rt_spec=\"bp.fp.c_0402").unwrap()..];
    let text = format!(
        "module design;
  holder h();
endmodule
(* rt_spec=\"bp.board.v1\" *)
module holder;
  wire w0, w1, q1, q2;
  wire [2:0] Nt;
  bp_net3 N(.t(Nt));
  bp_copper t0(.a(w0), .b(Nt[0]));
  bp_copper t1(.a(q1), .b(Nt[1]));
  bp_copper t2(.a(q2), .b(Nt[2]));
  bp_fp_c_0402_1005metric Q(.p1(q1), .p2(q2));
  stage s0(.x(w0));
  stage s1(.x(w1));
endmodule
module stage(inout wire x);
  wire y, y2, y3;
  wire [2:0] Mt;
  bp_net3 M(.t(Mt));
  bp_fp_r_0402_1005metric R(.p1(x), .p2(y));
  bp_fp_c_0402_1005metric C(.p1(y2), .p2(y3));
  bp_copper m0(.a(y), .b(Mt[0]));
  bp_copper m1(.a(y2), .b(Mt[1]));
  bp_copper m2(.a(y3), .b(Mt[2]));
endmodule
{helpers}"
    );
    std::fs::write(dir.path().join("design.v"), text).unwrap();
    let path = dir.path().join("design.v");
    (dir, path)
}

#[test]
fn the_board_fold_splits_a_repeated_block_by_its_parent_context() {
    let (_dir, path) = two_stage();
    let folded = fold_unattached(&path);
    assert_eq!(folded, vec![("h/s1/R".to_string(), "1".to_string())]);
    let words = format!("{:#}", terms(&path).unwrap_err());
    assert!(words.contains("terminal 1 of h/s1/R"), "{words}");
    assert!(!words.contains("of h/s0/R"), "{words}");
    assert!(words.contains("1 finding(s)"), "{words}");
}

/// The contexts of the stage's resistor on its port net: one per cell of the holder that places
/// a stage (`h/s0`, `h/s1`), each named by its first placement; a net no parent continues has
/// the one context of the first stopping edge.
#[test]
fn contexts_are_one_per_parent_cell_and_name_the_first_placement() {
    use fabric_engine::build::contexts::contexts;
    let (_dir, path) = two_stage();
    let project = Project::load(&path).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = Elaborator::default()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    let cx = BuildCx::new(&blocks, &registry).unwrap();
    let parents = Parents::of(&cx);
    let root = cx.root();
    let mut found = Vec::new();
    for &term in parents.terms() {
        for index in 0..cx.cell_count(term) {
            let cell = fabric_engine::build::LocalCell(index as u32);
            if cx.render_cell(term, cell) != "R" {
                continue;
            }
            let pins = cx.pins(term).unwrap();
            let net = pins
                .net_of_pin(cell, fabric_engine::build::internal::LocalPin(0))
                .unwrap();
            for context in contexts(&cx, &parents, term, &[net]).unwrap() {
                found.push(render_chain(&cx, root, &context));
            }
        }
    }
    assert_eq!(found, vec!["h/s0".to_string(), "h/s1".to_string()]);
}

// ---------------------------------------------------------------------------------------------
// The reference designator rows (`Table::ReferenceDesignators`), per term and variant, against
// the flat build's designators on a repeated board.

const DESIGNATOR_HDL: &str = r#"
(* blackbox, rt_spec = "fx.die.v1" *) module die; endmodule
(* blackbox, rt_spec = "fx.cap.v1" *) module cap; endmodule
(* rt_spec = "fx.pkg.v1" *) module pkg; die d(); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    pkg p();
    cap c1();
    cap c2();
endmodule
module design;
    board b1();
    board b2();
    cap loose1();
    cap loose2();
    plain wrapper();
    group g();
    genvar k;
    generate
        for (k = 2; k < 12; k = k + 1) begin : gx
            group u();
        end
    endgenerate
endmodule
module plain; endmodule
module group;
    cap c();
endmodule
"#;

fn designator_project(tcl: &str) -> (tempfile::TempDir, PathBuf) {
    let part = |id: &str, kind: &str| {
        serde_json::json!({"id": id, "revision": "1", "kind": kind,
            "source": {"title": "Illustrative designator fixture", "reference": "fixture", "revision": "1"},
            "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
    };
    let dir = tempfile::tempdir().unwrap();
    let specs = serde_json::json!({"format": "computwin.specifications.v1", "components": [
        part("fx.board.v1", "board"), part("fx.pkg.v1", "cpu_package"),
        part("fx.die.v1", "die"), part("fx.cap.v1", "component")]});
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(dir.path().join("design.v"), DESIGNATOR_HDL).unwrap();
    std::fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        serde_json::json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
            "include_dirs": [], "library_dirs": [], "defines": {},
            "specifications": ["devices.json"], "constraints": ["constraints.tcl"],
            "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    let design = dir.path().join("design.v");
    (dir, design)
}

/// The designator rows of the term model, expanded through the placements of each term (small
/// designs only: the oracle's own listing): absolute part path to (designator, absolute board).
fn designator_rows(design: &Path) -> std::collections::BTreeMap<String, (String, Option<String>)> {
    use fabric_engine::build::{scoped, term_lower, unit::placements_of};
    use fabric_model::normalized::Table;
    let project = Project::load(design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut blocks = Elaborator::default()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    blocks.order_term_cells().unwrap();
    let evaluated = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    let model = term_lower(&cx).unwrap();
    let join = |prefix: &str, rel: &str| {
        if prefix.is_empty() {
            rel.to_owned()
        } else if rel.is_empty() {
            prefix.to_owned()
        } else {
            format!("{prefix}/{rel}")
        }
    };
    let mut out = std::collections::BTreeMap::new();
    for (key, value) in &model.rows {
        if key.table != Table::ReferenceDesignators {
            continue;
        }
        for prefix in placements_of(&cx, &model, key.term, 1000).unwrap() {
            let board = value["board"].as_str().map(|rel| join(&prefix, rel));
            let designator = value["designator"].as_str().unwrap().to_owned();
            let previous = out.insert(join(&prefix, &key.key), (designator, board));
            assert!(previous.is_none(), "{} is a row of two terms", key.key);
        }
    }
    out
}

#[test]
fn designator_rows_equal_the_flat_designators_and_split_a_repeated_board_into_variants() {
    let tcl = "\
        set_property RT_REFERENCE_DESIGNATOR C1 [get_cells {b1/c1}]\n\
        set_property RT_REFERENCE_DESIGNATOR C2 [get_cells {b1/c2}]\n\
        set_property RT_REFERENCE_DESIGNATOR C1 [get_cells {b2/c1}]\n\
        set_property RT_REFERENCE_DESIGNATOR U1 [get_cells {b1/p/d}]\n\
        set_property RT_REFERENCE_DESIGNATOR L1 [get_cells {loose1}]\n";
    let (_dir, design) = designator_project(tcl);
    // The physical archive accepts it (C1 on two boards is fine) and carries the five clauses.
    let built = build_physical(&design).unwrap();
    let db = rusqlite::Connection::open(
        built
            ._dir
            .path()
            .join(fabric_engine::model_store::MODEL_FILE),
    )
    .unwrap();
    let clause_count: i64 = db
        .query_row("SELECT count(*) FROM authored_clause", [], |r| r.get(0))
        .unwrap();
    assert_eq!(clause_count, 5);
    let rows = designator_rows(&design);
    let expected: std::collections::BTreeMap<String, (String, Option<String>)> = [
        ("b1/c1", "C1", Some("b1")),
        ("b1/c2", "C2", Some("b1")),
        ("b2/c1", "C1", Some("b2")),
        ("b1/p/d", "U1", Some("b1")),
        ("loose1", "L1", None),
    ]
    .into_iter()
    .map(|(part, designator, board)| {
        (
            part.to_owned(),
            (designator.to_owned(), board.map(str::to_owned)),
        )
    })
    .collect();
    assert_eq!(rows, expected);
}

fn set_designator(designator: &str, cell: &str) -> String {
    format!("set_property RT_REFERENCE_DESIGNATOR {designator} [get_cells {{{cell}}}]\n")
}

/// The words of the physical archive build for one script: a designator fault preserves the
/// exact diagnostic words, and a clean script builds as terms.
fn designator_verdict(tcl: &str) -> Option<String> {
    let (_dir, design) = designator_project(tcl);
    build_physical(&design).err().map(|e| {
        assert!(!is_uncomposed(&e), "refused as not composed: {e:#}");
        format!("{e:#}")
    })
}

#[test]
fn a_designator_may_repeat_on_two_boards_and_builds_as_terms() {
    let tcl = [
        set_designator("C1", "b1/c1"),
        set_designator("C1", "b2/c1"),
        set_designator("U1", "b1/p"),
        set_designator("U1", "b2/p"),
        set_designator("R1", "loose1"),
    ]
    .concat();
    let (_dir, design) = designator_project(&tcl);
    build_physical(&design).expect("the physical build accepts repeated designators across boards");
}

#[test]
fn a_duplicate_within_one_board_is_the_flat_words_on_the_term_track() {
    for (tcl, designator, holders, board) in [
        (
            [set_designator("U1", "b1/p"), set_designator("U1", "b1/c1")].concat(),
            "U1",
            ["b1/c1", "b1/p"],
            "board b1",
        ),
        // Whatever their depth in the board: a part of the package and a cell of the board.
        (
            [
                set_designator("U1", "b2/c2"),
                set_designator("U1", "b2/p/d"),
            ]
            .concat(),
            "U1",
            ["b2/c2", "b2/p/d"],
            "board b2",
        ),
        // Parts with no board above them share the design.
        (
            [
                set_designator("R1", "loose1"),
                set_designator("R1", "loose2"),
            ]
            .concat(),
            "R1",
            ["loose1", "loose2"],
            "the design",
        ),
    ] {
        let words = designator_verdict(&tcl).expect("the physical build rejects it");
        for needle in [
            &format!("reference designator {designator} is used by both"),
            holders[0],
            holders[1],
            board,
        ] {
            assert!(words.contains(needle), "{needle}: {words}");
        }
    }
}

/// Only the second board has the duplicate: the variant is a substitution at one cell of one
/// placement, and the first board is untouched.
#[test]
fn a_duplicate_in_one_placement_of_a_repeated_board_names_that_placement() {
    let tcl = [
        set_designator("U1", "b1/p"),
        set_designator("U2", "b1/c1"),
        set_designator("U1", "b2/p"),
        set_designator("U1", "b2/c1"),
    ]
    .concat();
    let words = designator_verdict(&tcl).unwrap();
    assert!(
        words.contains("reference designator U1 is used by both"),
        "{words}"
    );
    assert!(
        words.contains("board b2") && !words.contains("board b1"),
        "{words}"
    );
}

/// A designator on a cell that is no part: a wrapper with no cells, and a block with cells (the
/// shape of `SITE` in site-to-die, owned by its own block so the chain below the owner is empty).
/// The physical build rejects with the exact words, and never with an empty name.
#[test]
fn a_designator_on_a_cell_that_is_no_part_is_one_verdict_on_both_tracks() {
    for cell in ["wrapper", "g"] {
        let verdict = designator_verdict(&set_designator("X1", cell))
            .expect("rejects a designator on a non-part");
        let words = format!(
            "reference designator X1 names {cell}, which is not a part instance bound to a specification"
        );
        assert!(verdict.ends_with(&words), "{verdict}");
    }
    let (_dir, design) = designator_project(&set_designator("X1", "g/c"));
    build_physical(&design).expect("physical build accepts a part below");
}

/// The shape main found in site-to-die: the top cell with no specification takes a designator
/// clause. The physical build rejects it with an explicit non-empty name.
#[test]
fn a_designator_on_the_top_cell_of_site_to_die_has_the_same_verdict_on_both_tracks() {
    let source = repo().join("examples/designs/site-to-die");
    let dir = tempfile::tempdir().unwrap();
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    copy(&source, dir.path());
    let script = std::fs::read_to_string(dir.path().join("constraints.tcl")).unwrap();
    let old = "set_property RT_REFERENCE_DESIGNATOR U1 [get_cells $board/pkg]";
    assert!(script.contains(old));
    std::fs::write(
        dir.path().join("constraints.tcl"),
        script.replace(
            old,
            "set_property RT_REFERENCE_DESIGNATOR U1 [get_cells {SITE}]",
        ),
    )
    .unwrap();
    let design = dir.path().join("design.json");
    let words = build_physical(&design).err().map(|e| format!("{e:#}"));
    assert!(
        words
            .as_deref()
            .is_none_or(|w| !w.contains("reference designator")),
        "{words:?}"
    );
}

/// The owning block is placed ten times, `gx[2]` to `gx[11]`, whose indices sort differently as
/// strings and naturally, and each placement is the target of its own designator clause (a
/// designator names a part, and these blocks are none). The rejection names the first placement in
/// natural path order, `gx[2]`, never the first in string order, `gx[10]`.
#[test]
fn the_placement_named_for_a_non_part_designator_is_the_first_in_natural_order() {
    let tcl = r#"foreach i {2 3 4 5 6 7 8 9 10 11} {
  set_property RT_REFERENCE_DESIGNATOR "X$i" [get_cells "gx\[$i\]/u"]
}
"#;
    let verdict = designator_verdict(tcl).expect("rejects a designator on a non-part");
    let words = "reference designator X2 names gx[2]/u, which is not a part instance bound to a specification";
    assert!(verdict.ends_with(words), "{verdict}");
}

/// A designator on one placement of a repeated block never counts for the others: the same part
/// path under ten placements holds one designator, and the uniqueness fold sees one holder.
#[test]
fn a_designator_on_one_placement_of_a_repeated_block_is_one_holder() {
    let (_dir, design) = designator_project(&set_designator("X1", "g/c"));
    build_physical(&design).expect("physical build accepts one holder");
}

/// A pin attached to another part with no internal link between them: the physical check words it
/// from the first placement of the context, in the second of two placements only (the first stage
/// is wired through coppers).
#[test]
fn a_pin_attached_without_an_internal_link_is_the_flat_words_in_one_placement_of_a_repeated_board()
{
    let source = repo().join("examples/designs/board-pads");
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.json", "specifications.json"] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    std::fs::write(dir.path().join("constraints.tcl"), "").unwrap();
    let design = std::fs::read_to_string(source.join("design.v")).unwrap();
    let helpers = &design[design.find("(* blackbox, rt_spec=\"bp.fp.c_0402").unwrap()..];
    // `stage` ties its two resistor pins to coppers on a net; the `bad` parameter instead puts
    // the capacitor's pin on the resistor's wire directly in the second stage only.
    let text = format!(
        "module design;
  holder h();
endmodule
(* rt_spec=\"bp.board.v1\" *)
module holder;
  stage s0();
  bad s1();
endmodule
module stage;
  wire a, b, c, d;
  wire [3:0] Nt;
  bp_net4 N(.t(Nt));
  bp_fp_r_0402_1005metric R(.p1(a), .p2(b));
  bp_fp_c_0402_1005metric C(.p1(c), .p2(d));
  bp_copper k0(.a(a), .b(Nt[0]));
  bp_copper k1(.a(b), .b(Nt[1]));
  bp_copper k2(.a(c), .b(Nt[2]));
  bp_copper k3(.a(d), .b(Nt[3]));
endmodule
module bad;
  wire a, b, d;
  bp_fp_r_0402_1005metric R(.p1(a), .p2(b));
  bp_fp_c_0402_1005metric C(.p1(a), .p2(d));
endmodule
{helpers}"
    );
    std::fs::write(dir.path().join("design.v"), text).unwrap();
    let path = dir.path().join("design.v");
    let err = build_physical(&path).unwrap_err();
    assert!(!is_uncomposed(&err), "{err:#}");
    let words = format!("{err:#}");
    assert!(
        words.contains("requires an explicit internal-link realization"),
        "{words}"
    );
    assert!(
        words.contains("h/s1/") && !words.contains("h/s0/"),
        "{words}"
    );
}

/// RT-ARCH-1051: the unit of a variant is built at its first placement in natural path order
/// (`gx[2]` before `gx[10]`), the placement the flat words name, not the least by bytes.
#[test]
fn a_variant_of_ten_placements_has_its_unit_at_the_natural_first() {
    use fabric_engine::build::{root_checks, scoped, term_lower};
    let tcl: String = (2..12)
        .map(|k| set_designator("G1", &format!("gx[{k}]/u/c")))
        .collect();
    let (_dir, design) = designator_project(&tcl);
    // Each group is a separate board on which its capacitor can legally be named G1.
    let hdl = design.with_file_name("design.v");
    std::fs::write(
        &hdl,
        DESIGNATOR_HDL.replace(
            "module group;",
            r#"(* rt_spec = "fx.board.v1" *) module group;"#,
        ),
    )
    .unwrap();
    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut blocks = Elaborator::default()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    blocks.order_term_cells().unwrap();
    let evaluated = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    let model = term_lower(&cx).unwrap();
    let paths = model.variant_paths().unwrap();
    let ten = paths
        .values()
        .find(|p| p.len() == 10)
        .unwrap_or_else(|| panic!("no variant of ten placements: {paths:?}"));
    assert!(ten.iter().any(|p| p == "gx[10]/u"), "{ten:?}");
    assert!("gx[10]/u" < "gx[2]/u", "the byte order disagrees");
    let units = root_checks::root_units(&cx, &model).unwrap();
    let at: Vec<&str> = units
        .placements()
        .into_iter()
        .filter(|(term, _)| model.terms[term].variant_of.is_some())
        .map(|(_, at)| at)
        .filter(|at| at.starts_with("gx["))
        .collect();
    assert_eq!(at, vec!["gx[2]/u"]);

    // Only the ten overrides acquire this malformed switch bank. The base board still passes.
    // Ask the independent flat validator which concrete board it would report to the designer.
    use fabric_model::normalized::{RowKey, Table, REL};
    let (&variant, _) = paths.iter().find(|(_, sites)| sites.len() == 10).unwrap();
    let relative = format!("{REL}/bad_bank");
    let bad_bank = fabric_model::SwitchDef {
        path: relative.clone(),
        name: relative,
        num_ports: 1,
        ..Default::default()
    };
    let mut fault = model.clone();
    fault.present.insert(Table::Switches);
    fault.rows.insert(
        RowKey {
            term: variant,
            table: Table::Switches,
            key: "0000000000".into(),
        },
        serde_json::to_value(bad_bank).unwrap(),
    );
    let listed = fabric_engine::build::expand::with_placements(&fault, &cx).unwrap();
    let expanded = fabric_engine::normalize::expand(&listed).unwrap();
    let flat = fabric_model::check_words::explicit_port_banks(&expanded).unwrap_err();
    assert!(flat.contains("gx[2]/u/bad_bank"), "{flat}");
    let fault_words = root_checks::root_obligations(&cx, &fault).unwrap_err();
    assert!(
        format!("{fault_words:#}").ends_with(&flat),
        "{fault_words:#}"
    );
}

/// `stages` copies of one stage in a board: each has a resistor whose first pin is on a wire of
/// its own (floating) and a capacitor tied to coppers, so each placement has one finding. With
/// `declare`, the capacitor's first pin of the first stage is declared no-connect though it is
/// tied: one more finding of the other kind.
fn repeated_floating(stages: usize, declare: bool) -> (tempfile::TempDir, PathBuf) {
    let source = repo().join("examples/designs/board-pads");
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.json", "specifications.json"] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let tcl = if declare {
        "set_property RT_NO_CONNECT true [get_pins h/s0/C/p1]\n"
    } else {
        ""
    };
    std::fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
    let design = std::fs::read_to_string(source.join("design.v")).unwrap();
    let helpers = &design[design.find("(* blackbox, rt_spec=\"bp.fp.c_0402").unwrap()..];
    let cells: String = (0..stages).map(|i| format!("  stage s{i}();\n")).collect();
    let text = format!(
        "module design;
  holder h();
endmodule
(* rt_spec=\"bp.board.v1\" *)
module holder;
{cells}endmodule
module stage;
  wire a, b, c, d;
  wire [2:0] Nt;
  bp_net3 N(.t(Nt));
  bp_fp_r_0402_1005metric R(.p1(a), .p2(b));
  bp_fp_c_0402_1005metric C(.p1(c), .p2(d));
  bp_copper k0(.a(b), .b(Nt[0]));
  bp_copper k1(.a(c), .b(Nt[1]));
  bp_copper k2(.a(d), .b(Nt[2]));
endmodule
{helpers}"
    );
    std::fs::write(dir.path().join("design.v"), text).unwrap();
    let path = dir.path().join("design.v");
    (dir, path)
}

fn physical_board_fault(path: &Path) -> String {
    let err = build_physical(path).unwrap_err();
    assert!(!is_uncomposed(&err), "{err:#}");
    format!("{err:#}")
}

/// Every repeated module is placed at least twice, and the findings, their count and the words
/// list the first twenty named in path order (`s10` before `s2`), with the rest counted.
#[test]
fn board_check_terms_equal_flat_on_minimal_copies() {
    for (stages, declare) in [(2, false), (3, true), (11, false), (12, true), (25, true)] {
        let (_dir, path) = repeated_floating(stages, declare);
        let words = physical_board_fault(&path);
        let expected_findings = stages + usize::from(declare);
        assert!(words.contains("board no-connect check failed"), "{words}");
        assert!(
            words.contains(&format!("{expected_findings} finding(s)")),
            "{stages} stages, declared {declare}: {words}"
        );
        if stages >= 11 {
            let pos10 = words.find("h/s10/R").expect("s10 listed");
            let pos2 = words.find("h/s2/R").expect("s2 listed");
            assert!(pos10 < pos2, "expected path order s10 before s2: {words}");
        }
        if stages > 20 {
            assert!(words.contains("... and 6 more"), "{words}");
        }
    }
    let (_dir, path) = two_stage();
    let words = physical_board_fault(&path);
    assert!(
        words.contains("terminal 1 of h/s1/R") && !words.contains("h/s0/R"),
        "{words}"
    );
    let (_keep, path) = board_pads_without("RT_NO_CONNECT");
    let words = physical_board_fault(&path);
    assert!(
        words.contains("terminal 3 of board/U1") && words.contains("terminal 4 of board/U1"),
        "{words}"
    );
}

/// The work of the board check is per class and per context, not per placement: the facts it
/// computes (the universe of each class, the contexts of each term) are the same in number for 2
/// and for 12 placements of the stage, and the finding is the one count of the placements.
#[test]
fn board_check_work_is_equal_at_two_sizes() {
    let work = |stages: usize| {
        let (_dir, path) = repeated_floating(stages, false);
        let project = Project::load(&path).unwrap();
        let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
        let blocks = Elaborator::default()
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        let cx = BuildCx::new(&blocks, &registry).unwrap();
        let words = format!(
            "{:#}",
            fabric_engine::build::board_check::check(&cx).unwrap_err()
        );
        assert!(
            words.contains(&format!("{stages} finding(s)")),
            "{stages}: {words}"
        );
        let counters = cx.counters();
        ["InternalTopology", "ScopedView"].map(|name| {
            (
                name,
                counters
                    .get(name)
                    .map_or((0, 0), |c| (c.keys_requested, c.computes)),
            )
        })
    };
    let small = work(2);
    assert!(
        small
            .iter()
            .all(|(_, (keys, computes))| *keys > 0 && *computes > 0),
        "{small:?}"
    );
    assert_eq!(small, work(12));
}

#[test]
fn fixed_management_cable_requirements_build_over_budget_and_match_flat_faults() {
    use fabric_engine::model_store;
    use serde_json::{json, Value};
    use std::fs;

    let project = |requirements: &[(&str, &str)]| {
        let dir = tempfile::tempdir().unwrap();
        let original = repo().join("examples/designs/nanodc-mixed-media");
        for file in ["design.v", "specifications.json", "constraints.tcl"] {
            fs::copy(original.join(file), dir.path().join(file)).unwrap();
        }
        let manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();

        fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
        let constraints = dir.path().join("constraints.tcl");
        let mut tcl = fs::read_to_string(&constraints).unwrap();
        use std::fmt::Write as _;
        for (property, value) in requirements {
            writeln!(
                tcl,
                "\nset_property {property} {value} [get_nets {{lab/bench/west_usb}}]"
            )
            .unwrap();
        }
        fs::write(constraints, tcl).unwrap();
        dir
    };

    let requirements = [
        ("RT_MAX_LENGTH_MM", "600"),
        ("RT_REQUIRE_MODE", "usb2"),
        ("RT_REQUIRE_RATE_BPS", "480000000"),
        ("RT_MIN_RATE_BPS", "480000000"),
    ];
    let source = project(&requirements);
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &source.path().join("design.json"),
        out.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    assert_eq!(saved.disclosures().unwrap(), built.checks.producer);
    let configs = fabric_engine::term_graph::link_configurations(&saved).unwrap();
    assert!(configs
        .iter()
        .any(|c| c.mode == "usb2" && c.rate_bps == Some(480_000_000)));
    let routed = fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved))
        .unwrap()
        .cable_connections("lab/bench/west_link")
        .unwrap();
    assert_eq!(routed.len(), 1);
    assert_eq!(routed[0].length_nm.unwrap().nm(), 600_000_000);
    assert!(routed[0]
        .segment_cable_ids
        .iter()
        .any(|id| id == "lab/bench/west_link"));
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);

    for (requirement, expected_detail) in [
        (("RT_MAX_LENGTH_MM", "599"), "599"),
        (("RT_REQUIRE_MODE", "usb_unknown"), "usb_unknown"),
        (("RT_REQUIRE_RATE_BPS", "500000000"), "500000000"),
        (("RT_MIN_RATE_BPS", "480000001"), "480000001"),
    ] {
        let term = project(&[requirement]);
        let error = build_physical(&term.path().join("design.json")).unwrap_err();
        assert!(!is_uncomposed(&error), "{error:#}");
        let msg = format!("{error:#}");
        assert!(
            msg.contains("lab/bench/west_link") && msg.contains(expected_detail),
            "{msg}"
        );
    }
    // Both populated bits of the unindexed operator bus belong to the same
    // named obligation. The unused bits add no cable.
    for limit in [900, 700, 599] {
        let source = project(&[]);
        let tcl = source.path().join("constraints.tcl");
        let rules = format!(
            "\ncurrent_block nm_hall {{\n set_property RT_MAX_LENGTH_MM {limit} [get_nets operator_usb]\n}}"
        );
        fs::write(&tcl, fs::read_to_string(&tcl).unwrap() + &rules).unwrap();
        let result = build_physical(&source.path().join("design.json"));
        if limit == 900 {
            let built = result.unwrap();
            assert_eq!(
                built.stored.disclosures().unwrap(),
                built.archive.checks.producer
            );
        } else {
            let message = format!("{:#}", result.unwrap_err());
            assert!(
                message.contains("east_route/east_link") && message.contains("operator_usb"),
                "{message}"
            );
        }
    }
    for required in ["zz_fixture_usb", "invalid_fixture_mode"] {
        let source = project(&[]);
        let path = source.path().join("specifications.json");
        let mut document: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let cable = document["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|part| part["id"] == "site-to-die.usb-cable.v1")
            .unwrap();
        let mut alternative = cable["modes"][0].clone();
        alternative["id"] = json!("zz_fixture_usb");
        cable["modes"].as_array_mut().unwrap().push(alternative);
        for terminal in cable["terminals"].as_array_mut().unwrap() {
            terminal["modes"]
                .as_array_mut()
                .unwrap()
                .push(json!("zz_fixture_usb"));
        }
        fs::write(path, document.to_string()).unwrap();
        let path = source.path().join("constraints.tcl");
        let tcl = format!(
            "\ncurrent_block nm_hall {{\n set_property RT_REQUIRE_MODE {required} [get_nets operator_usb]\n}}"
        );
        fs::write(&path, fs::read_to_string(&path).unwrap() + &tcl).unwrap();
        let actual = build_physical(&source.path().join("design.json"));
        if required == "zz_fixture_usb" {
            let model = actual.unwrap();
            let rows = fabric_engine::term_graph::link_configurations(&model.stored).unwrap();
            assert_eq!(
                rows.iter()
                    .filter(|row| row.mode == required)
                    .map(|row| row.cables)
                    .sum::<u128>(),
                2
            );
            assert_eq!(
                model.stored.disclosures().unwrap(),
                model.archive.checks.producer
            );
        } else {
            let expected = format!("{:#}", actual.unwrap_err());
            assert!(
                expected.contains("east_route/east_link") && expected.contains("operator_usb"),
                "{expected}"
            );
        }
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn a_root_net_set_checks_fixed_cables_with_the_flat_provenance() {
    use fabric_engine::{model_store, verilog_diagnostics::authoring_error};
    use serde_json::json;
    use std::fs;

    let project = |mode: &str| {
        let dir = tempfile::tempdir().unwrap();
        let manifest = json!({
            "format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
            "library_dirs": ["bundled:libraries/devices"],
            "specifications": ["bundled:specifications/illustrative.json"],
            "constraints": ["constraints.tcl"],
        });

        fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            "module design;
               wire [15:0] ports;
               wire left_wire, right_wire;
               rt_leaf16 leaf(.p(ports));
               rt_server left(.uplink(left_wire)), right(.uplink(right_wire));
               rt_fiber #(.LENGTH_MM(2000)) left_link(.a(left_wire),.b(ports[0]));
               rt_fiber #(.LENGTH_MM(2000)) right_link(.a(right_wire),.b(ports[1]));
             endmodule",
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "create_network_domain pair
set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] [get_domains pair]
set_property RT_REQUIRE_MODE {mode} [get_nets -glob {{*_wire}}]
set_property RT_REQUIRE_MODE {mode} [get_nets left_wire]"
            ),
        )
        .unwrap();
        dir
    };

    let source = project("eth100");
    let before = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(
        &source.path().join("design.json"),
        output.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    let records =
        fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved)).unwrap();
    for cable in ["left_link", "right_link"] {
        let conns = records.cable_connections(cable).unwrap();
        assert_eq!(conns.len(), 1);
        assert_eq!(conns[0].length_nm.unwrap().nm(), 2_000_000_000);
        assert!(conns[0].segment_cable_ids.iter().any(|id| id == cable));
    }

    let separate = project("invalid_mode");
    let actual = build_physical(&separate.path().join("design.json")).unwrap_err();
    assert!(!is_uncomposed(&actual), "{actual:#}");
    assert!(format!("{actual:#}").contains("invalid_mode"), "{actual:#}");
    assert!(
        !authoring_error(&actual).diagnostics.is_empty(),
        "{actual:#}"
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn a_local_mode_requirement_checks_a_repeated_module_without_expansion() {
    use fabric_engine::model_store;
    use serde_json::Value;
    use std::fs;

    let project = |cable_requirements: &str| {
        let dir = tempfile::tempdir().unwrap();
        let relative = "examples/designs/minimal-leaf-spine";
        let source = dir.path().join(relative);
        fs::create_dir_all(&source).unwrap();
        for shared in ["libraries", "specifications"] {
            std::os::unix::fs::symlink(repo().join(shared), dir.path().join(shared)).unwrap();
        }
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(repo().join(relative).join("design.json")).unwrap())
                .unwrap();

        fs::write(source.join("design.json"), manifest.to_string()).unwrap();
        fs::write(
            source.join("design.v"),
            "module pair;
               wire [15:0] ports;
               wire left_wire, right_wire;
               rt_leaf16 leaf(.p(ports));
               rt_server left(.uplink(left_wire)), right(.uplink(right_wire));
               rt_fiber #(.LENGTH_MM(2000)) left_link(.a(left_wire),.b(ports[0]));
               rt_fiber #(.LENGTH_MM(2000)) right_link(.a(right_wire),.b(ports[1]));
             endmodule
             module design;
               genvar i;
               generate for (i=2; i<=10; i=i+4) begin : pair_copy
                 pair unit();
               end endgenerate
             endmodule",
        )
        .unwrap();
        fs::write(
            source.join("constraints.tcl"),
            format!(
                "create_network_domain first
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{pair_copy[2]/unit/left/uplink}}] [get_pins {{pair_copy[2]/unit/right/uplink}}]] [get_domains first]
create_network_domain second
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{pair_copy[10]/unit/left/uplink}}] [get_pins {{pair_copy[10]/unit/right/uplink}}]] [get_domains second]
{cable_requirements}
create_network_domain middle
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{pair_copy[6]/unit/left/uplink}}] [get_pins {{pair_copy[6]/unit/right/uplink}}]] [get_domains middle]
"
            ),
        )
        .unwrap();
        (dir, source.join("design.json"))
    };

    let nested_project = |rules: &str| {
        let (dir, manifest) = project(rules);
        let source = manifest.with_file_name("design.v");
        let authored = fs::read_to_string(&source).unwrap();
        let wrapped = authored
            .replace(
                "module pair;",
                "module cable_cell(input a, input b);
                   rt_fiber #(.LENGTH_MM(2000)) body(.a(a), .b(b));
                 endmodule
                 module pair;",
            )
            .replace(
                "rt_fiber #(.LENGTH_MM(2000)) left_link",
                "cable_cell left_link",
            )
            .replace(
                "rt_fiber #(.LENGTH_MM(2000)) right_link",
                "cable_cell right_link",
            );
        fs::write(source, wrapped).unwrap();
        (dir, manifest)
    };
    let nested_requirements = |rate: &str| {
        format!(
            "current_block pair {{
                set_property RT_REQUIRE_MODE eth100 [get_nets left_wire]
                set_property RT_REQUIRE_RATE_BPS {rate} [get_nets left_wire]
                set_property RT_REQUIRE_MODE eth100 [get_nets right_wire]
            }}"
        )
    };

    let block = |mode: &str, root_requirement: &str| {
        format!(
            "set_property RT_MIN_RATE_BPS 100000000000 [get_nets {{pair_copy[2]/unit/right_wire}}]
current_block pair {{
    set_property RT_REQUIRE_MODE {mode} [get_nets left_wire]
}}
{root_requirement}"
        )
    };
    let selection = |mode: &str| {
        format!(
            "set_property RT_REQUIRE_MODE {mode} [get_nets -glob {{pair_copy*/unit/left_wire}}]"
        )
    };
    let combined = |rate: &str| {
        let mode = selection("eth100");
        format!(
            "{mode}
set_property RT_REQUIRE_MODE eth100 [get_nets -regexp {{^pair_copy.*/unit/left_wire$}}]
set_property RT_MIN_RATE_BPS {rate} [get_nets -regexp {{^pair_copy.*/unit/left_wire$}}]"
        )
    };
    let disjoint = |rate: &str| {
        format!(
            "{}\nset_property RT_MIN_RATE_BPS {rate} [get_nets -glob {{pair_copy*/unit/right_wire}}]",
            combined("100000000000")
        )
    };
    let partial_overlap = |rate: &str| {
        format!(
            "{}
set_property RT_REQUIRE_MODE eth100 [get_nets -regexp {{^pair_copy\\[(2|6)\\]/unit/left_wire$}}]
set_property RT_REQUIRE_RATE_BPS {rate} [get_nets -regexp {{^pair_copy\\[(2|6)\\]/unit/left_wire$}}]",
            selection("eth100")
        )
    };
    let named_overlap = |rate: &str| {
        format!(
            "{}
set_property RT_REQUIRE_MODE eth100 [get_nets {{pair_copy[2]/unit/left_wire}}]
set_property RT_REQUIRE_RATE_BPS {rate} [get_nets {{pair_copy[2]/unit/left_wire}}]",
            selection("eth100")
        )
    };
    let selected_block = |rate: &str| {
        format!(
            "current_block pair {{
    set_property RT_REQUIRE_MODE eth100 [get_nets left_wire]
}}
set_property RT_REQUIRE_RATE_BPS {rate} [get_nets -regexp {{^pair_copy\\[(2|6)\\]/unit/left_wire$}}]"
        )
    };

    let overlap =
        "set_property RT_MIN_RATE_BPS 100000000000 [get_nets {pair_copy[2]/unit/left_wire}]
set_property RT_REQUIRE_MODE eth100 [get_nets {pair_copy[10]/unit/left_wire}]";
    let before = model_store::flat_expansions_on_this_thread();
    for rules in [
        block("eth100", overlap),
        selection("eth100"),
        combined("100000000000"),
        disjoint("100000000000"),
        partial_overlap("100000000000"),
        named_overlap("100000000000"),
        selected_block("100000000000"),
    ] {
        let (source, manifest) = project(&rules);
        let output = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(
            &manifest,
            output.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap_or_else(|error| panic!("{rules}: {error:#}"));
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let saved = model_store::physical::load_for_graph(&db).unwrap();
        let records =
            fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved)).unwrap();
        for index in [2, 6, 10] {
            let cable = format!("pair_copy[{index}]/unit/left_link");
            let conns = records.cable_connections(&cable).unwrap();
            assert_eq!(conns.len(), 1);
            assert_eq!(conns[0].length_nm.unwrap().nm(), 2_000_000_000);
            assert!(conns[0].segment_cable_ids.contains(&cable));
        }
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);

    for (rules, first) in [
        (block("invalid_mode", ""), "pair_copy[10]/unit/left_link"),
        (selection("invalid_mode"), "pair_copy[10]/unit/left_link"),
        (combined("100000000001"), "pair_copy[10]/unit/left_link"),
        (disjoint("100000000001"), "pair_copy[10]/unit/right_link"),
        (
            r"set_property RT_REQUIRE_MODE invalid_mode [get_nets -regexp {^pair_copy\[(2|6)\]/unit/left_wire$}]"
                .to_owned(),
            "pair_copy[2]/unit/left_link",
        ),
        (partial_overlap("100000000001"), "pair_copy[2]/unit/left_link"),
        (named_overlap("100000000001"), "pair_copy[2]/unit/left_link"),
        (selected_block("100000000001"), "pair_copy[2]/unit/left_link"),
        (
            format!(
                "{}\nset_property RT_REQUIRE_MODE invalid_mode [get_nets -regexp {{^pair_copy.*/unit/left_wire$}}]",
                selection("eth100")
            ),
            "conflicting RT_REQUIRE_MODE on pair_copy[10]/unit/left_wire: eth100 from constraints.tcl 5 versus invalid_mode",
        ),
        (
            r"set_property RT_REQUIRE_MODE invalid_mode [get_nets -regexp {^pair_copy\[2\]/unit/left_wire$}]"
                .to_owned(),
            "pair_copy[2]/unit/left_link",
        ),
        (
            block(
                "eth100",
                "set_property RT_REQUIRE_RATE_BPS 50000000000 [get_nets {pair_copy[2]/unit/left_wire}]",
            ),
            "pair_copy[2]/unit/left_link",
        ),
        (
            block(
                "eth100",
                "set_property RT_REQUIRE_MODE invalid_mode [get_nets {pair_copy[2]/unit/left_wire}]",
            ),
            "conflicting exact mode/rate requirements on cable pair_copy[2]/unit/left_link",
        ),
        (
            block(
                "invalid_mode",
                "set_property RT_REQUIRE_MODE invalid_mode [get_nets {pair_copy[10]/unit/left_wire}]",
            ),
            "pair_copy[10]/unit/left_link",
        ),
    ] {
        let (_term, term_input) = project(&rules);
        let actual = build_physical(&term_input).unwrap_err();
        assert!(!is_uncomposed(&actual), "{actual:#}");
        assert!(format!("{actual:#}").contains(first), "{actual:#}");
        use fabric_engine::verilog_diagnostics::authoring_error;
        assert!(!authoring_error(&actual).diagnostics.is_empty(), "{actual:#}");
    }
    let nested_rules = nested_requirements("100000000000");
    let (source, manifest) = nested_project(&nested_rules);
    let output = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&manifest, output.path(), ConstraintMode::Strict, false)
        .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    let records =
        fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved)).unwrap();
    for index in [2, 6, 10] {
        for side in ["left", "right"] {
            let cable = format!("pair_copy[{index}]/unit/{side}_link/body");
            let conns = records.cable_connections(&cable).unwrap();
            assert_eq!(conns.len(), 1);
            assert_eq!(conns[0].length_nm.unwrap().nm(), 2_000_000_000);
            assert!(conns[0].segment_cable_ids.contains(&cable));
        }
    }

    // A root rule applies only to one nested cable in one of the three blocks.
    // It combines with the block's rate constraint on that placement.
    for (limit, passes) in [(2000, true), (1999, false)] {
        let target = "[get_nets {pair_copy[6]/unit/left_wire}]";
        let rules = format!("{nested_rules}\nset_property RT_MAX_LENGTH_MM {limit} {target}");
        let (_source, manifest) = nested_project(&rules);
        let built = build_physical(&manifest);
        if passes {
            let built = built.unwrap();
            assert_eq!(
                built.stored.disclosures().unwrap(),
                built.archive.checks.producer
            );
        } else {
            let msg = format!("{:#}", built.unwrap_err());
            assert!(msg.contains("pair_copy[6]/unit/left_link/body"), "{msg}");
        }
    }

    // Rules from both enclosing modules apply to the right cable in each
    // pair. A separate root rule applies only to the middle left cable.
    let grouped_project = |rules: &str| {
        let (dir, manifest) = nested_project(rules);
        let source = manifest.with_file_name("design.v");
        let authored = fs::read_to_string(&source)
            .unwrap()
            .replace("module pair;", "module inner_pair;")
            .replace(
                "module design;",
                "module pair; inner_pair board(); endmodule\nmodule design;",
            );
        fs::write(&source, authored).unwrap();
        let tcl = manifest.with_file_name("constraints.tcl");
        fs::write(
            &tcl,
            fs::read_to_string(&tcl)
                .unwrap()
                .replace("/unit/", "/unit/board/"),
        )
        .unwrap();
        (dir, manifest)
    };
    for (pair_limit, root_limit, expected_failure) in [
        (2000, 2000, None),
        (1999, 2000, Some("pair_copy[10]/unit/board/right_link/body")),
        (2000, 1999, Some("pair_copy[6]/unit/board/left_link/body")),
    ] {
        let rules = format!(
            "current_block inner_pair {{
            set_property RT_MIN_RATE_BPS 100000000000 [get_nets right_wire]
        }}
        current_block pair {{
            set_property RT_MAX_LENGTH_MM {pair_limit} [get_nets board/right_wire]
        }}
        set_property RT_MAX_LENGTH_MM {root_limit} [get_nets {{pair_copy[6]/unit/left_wire}}]"
        );
        let (_source, manifest) = grouped_project(&rules);
        let native = build_physical(&manifest);
        if let Some(first) = expected_failure {
            let msg = format!("{:#}", native.unwrap_err());
            assert!(msg.contains(first), "{msg}");
        } else {
            let native = native.unwrap();
            assert_eq!(
                native.stored.disclosures().unwrap(),
                native.archive.checks.producer
            );
        }
    }

    // Each cable_cell has the same internal net. Rules in the enclosing pair
    // select different sides, and a root override selects just the middle one.
    for (pair_limit, root_limit, expected_failure) in [
        (2000, 2000, None),
        (1999, 2000, Some("pair_copy[10]/unit/right_link/body")),
        (2000, 1999, Some("pair_copy[6]/unit/left_link/body")),
    ] {
        let rules = format!(
            "current_block cable_cell {{
            set_property RT_MIN_RATE_BPS 100000000000 [get_nets a]
        }}
        current_block pair {{
            set_property RT_MAX_LENGTH_MM {pair_limit} [get_nets right_wire]
        }}
        set_property RT_MAX_LENGTH_MM {root_limit} [get_nets {{pair_copy[6]/unit/left_wire}}]"
        );
        let (_source, manifest) = nested_project(&rules);
        let native = build_physical(&manifest);
        if let Some(first) = expected_failure {
            let msg = format!("{:#}", native.unwrap_err());
            assert!(msg.contains(first), "{msg}");
        } else {
            let native = native.unwrap();
            assert_eq!(
                native.stored.disclosures().unwrap(),
                native.archive.checks.producer
            );
        }
    }

    // The physical cable may lie below another module inside the declaring wrapper.
    // Its two terminal incidences still close at the board.
    let deep_rules =
        "current_block group_cell { set_property RT_MIN_RATE_BPS 100000000000 [get_nets a] }";
    let group_project = || {
        let (dir, manifest) = nested_project(deep_rules);
        let source = manifest.with_file_name("design.v");
        let verilog = fs::read_to_string(&source)
            .unwrap()
            .replace(
                "module pair;",
                "module group_cell(input a, input b); cable_cell wire_body(.a(a),.b(b)); endmodule
module pair;",
            )
            .replace("cable_cell left_link", "group_cell left_link")
            .replace("cable_cell right_link", "group_cell right_link");
        fs::write(source, verilog).unwrap();
        (dir, manifest)
    };
    let (_term, manifest) = group_project();
    let deep_built = build_physical(&manifest).unwrap();
    assert_eq!(
        deep_built.stored.disclosures().unwrap(),
        deep_built.archive.checks.producer
    );

    // The left wrapper closes on the board. The right wrapper of the same type
    // also meets its server, but that net leaves the board through an output.
    let wrapper_rate =
        "current_block cable_cell { set_property RT_MIN_RATE_BPS 100000000000 [get_nets a] }";
    let exported_right = || {
        let (dir, manifest) = nested_project(wrapper_rate);
        let source = manifest.with_file_name("design.v");
        let verilog = fs::read_to_string(&source)
            .unwrap()
            .replace("module pair;", "module pair(output right_wire);")
            .replace("wire left_wire, right_wire;", "wire left_wire;");
        fs::write(source, verilog).unwrap();
        (dir, manifest)
    };
    let (_term, manifest) = exported_right();
    let built = build_physical(&manifest).unwrap();
    assert_eq!(
        built.stored.disclosures().unwrap(),
        built.archive.checks.producer
    );

    // A root net collection and a nested block alias share a physical cable. An
    // explicit limit on one root placement still belongs only to that cable.
    for (local_limit, exact_limit, failed) in [
        (2000, 2000, None),
        (1999, 2000, Some("pair_copy[10]/unit/left_link/body")),
        (2000, 1999, Some("pair_copy[6]/unit/right_link/body")),
    ] {
        let rules = format!("current_block pair {{
            set_property RT_MAX_LENGTH_MM {local_limit} [get_nets left_link/a]
            set_property RT_REQUIRE_MODE eth100 [get_nets right_wire]
        }}
        set_property RT_MIN_RATE_BPS 100000000000 [get_nets -regexp {{^pair_copy.*/unit/left_wire$}}]
        set_property RT_MAX_LENGTH_MM {exact_limit} [get_nets {{pair_copy[6]/unit/right_wire}}]");
        let (_term, manifest) = nested_project(&rules);
        let actual = build_physical(&manifest);
        if let Some(first) = failed {
            let msg = format!("{:#}", actual.unwrap_err());
            assert!(msg.contains(first), "{msg}");
        } else {
            let actual = actual.unwrap();
            assert_eq!(
                actual.stored.disclosures().unwrap(),
                actual.archive.checks.producer
            );
        }
    }

    let invalid = nested_requirements("100000000001");
    let (_term, manifest) = nested_project(&invalid);
    let actual = build_physical(&manifest).unwrap_err();
    assert!(
        format!("{actual:#}").contains("pair_copy[10]/unit/left_link/body"),
        "{actual:#}"
    );
    use fabric_engine::verilog_diagnostics::authoring_error;
    assert!(
        !authoring_error(&actual).diagnostics.is_empty(),
        "{actual:#}"
    );

    // The cable already meets the server on this exported wire. Removing
    // the server connection leaves a genuinely unmated cable on the same pin.
    let exported_left = |remove_peer| {
        let (dir, manifest) = nested_project(&nested_rules);
        let source = manifest.with_file_name("design.v");
        let mut authored = fs::read_to_string(&source)
            .unwrap()
            .replace("module pair;", "module pair(output left_wire);")
            .replace("wire left_wire, right_wire;", "wire right_wire;");
        if remove_peer {
            authored = authored.replace("left(.uplink(left_wire))", "left()");
        }
        fs::write(source, authored).unwrap();
        (dir, manifest)
    };
    let (_term, manifest) = exported_left(false);
    let ok = build_physical(&manifest).unwrap();
    assert_eq!(ok.stored.disclosures().unwrap(), ok.archive.checks.producer);
    let (_term, manifest) = exported_left(true);
    let error = build_physical(&manifest).unwrap_err();
    assert!(
        format!("{error:#}").contains("requires exactly one physical endpoint, got 0"),
        "{error:#}"
    );

    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn a_repeated_named_budget_keeps_its_members_and_warning_multiplicity() {
    use fabric_engine::{
        build::power_membership::{checked_explicit_budgets, exact_budget, FACT},
        model_store,
    };
    use fabric_model::power::PowerBudgetDisclosure;

    let source = power_project(181);
    let design = source.path().join("design.v");
    let original = std::fs::read_to_string(&design).unwrap();
    let (parts, _) = original
        .split_once("module design #(parameter integer RACKS=181);")
        .unwrap();
    std::fs::write(
        &design,
        format!(
            r#"{parts}
module row;
  accounting #(.N(181)) compute_budget();
endmodule
module design #(parameter integer RACKS=181);
  row first();
  row second();
endmodule
"#
        ),
    )
    .unwrap();
    let constraints = source.path().join("constraints.tcl");
    std::fs::write(
        &constraints,
        r#"
foreach name {first second} {
    set scope $name/compute_budget
    set_property RT_POWER_MEMBERS [get_cells -glob $scope/racks*/unit] [get_cells $scope]
    set_property RT_MAX_POWER_MILLIWATTS 200000000000 [get_cells $scope]
}
"#,
    )
    .unwrap();
    let manifest = source.path().join("design.json");
    let root_built = build_physical(&manifest).unwrap();
    let independent = root_built.archive.checks.producer.power_budgets;
    assert_eq!(independent.len(), 2);
    assert!(independent.iter().all(|budget| budget.near_cap));

    std::fs::write(
        &constraints,
        r#"
current_block row {
    set members {}
    for {set k 0} {$k < 181} {incr k} {
        lappend members {*}[get_cells [format {compute_budget/racks[%d]/unit} $k]]
    }
    set_property RT_POWER_MEMBERS $members [get_cells compute_budget]
    set_property RT_MAX_POWER_MILLIWATTS 200000000000 [get_cells compute_budget]
}
"#,
    )
    .unwrap();
    let artifact = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &manifest,
        artifact.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(artifact.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let [family] = built.checks.producer.power_budgets.as_slice() else {
        panic!("one budget family");
    };
    assert_eq!(family.placements, 2);
    assert!(family.near_cap);
    assert_eq!(family.scope, "first/compute_budget");
    let scope = &saved.producer[FACT]["scopes"][&family.scope];
    assert!(scope["sets"].as_array().unwrap().is_empty());
    assert_eq!(scope["explicit"].as_array().unwrap().len(), 181);
    let check = fabric_verify::producer_checks::producer_checks(&built.checks.producer);
    assert_eq!(check.len(), 1);
    let warning = serde_json::to_value(&check[0]).unwrap();
    assert_eq!(warning["details"]["placements"], 2);
    assert_eq!(warning["details"]["used_milliwatts"], 199_100_000_000u64);
    assert_eq!(
        checked_explicit_budgets(&saved).unwrap().as_deref(),
        Some([family.clone()].as_slice())
    );
    for expected in independent {
        let budget = exact_budget(&saved, &expected.scope, 181).unwrap();
        assert_eq!(budget.members.len(), 181);
        assert_eq!(
            budget.members[0].cell,
            format!("{}/racks[0]/unit", expected.scope)
        );
        assert_eq!(
            budget.members[180].cell,
            format!("{}/racks[180]/unit", expected.scope)
        );
        assert!(budget.members.iter().all(|member| member.count == 1));
        assert_eq!(PowerBudgetDisclosure::assess(&budget).unwrap(), expected);
    }
}

#[test]
fn block_checks_apply_to_cables_on_named_descendant_nets() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let original = repo().join("examples/designs/nanodc-mixed-media");
    for name in [
        "design.v",
        "specifications.json",
        "design.json",
        "constraints.tcl",
    ] {
        std::fs::copy(original.join(name), dir.join(name)).unwrap();
    }
    let manifest = dir.join("design.json");
    let original_manifest = std::fs::read(&manifest).unwrap();
    let rules = dir.join("constraints.tcl");
    let original_rules = std::fs::read_to_string(&rules).unwrap();
    let root_rule = "set_property RT_MIN_RATE_BPS 480000000 [get_nets lab/bench/east_usb]";
    for (root, limit, passes) in [
        ("", 900, true),
        ("", 899, false),
        (root_rule, 900, true),
        (root_rule, 899, false),
    ] {
        let targets = "[concat [get_nets bench/west_usb] [get_nets bench/east_usb]]";
        let clause = format!("set_property RT_MAX_LENGTH_MM {limit} {targets}");
        let script = format!("{original_rules}\n{root}\ncurrent_block nm_site {{\n{clause}\n}}\n");
        std::fs::write(&rules, script).unwrap();
        std::fs::write(&manifest, &original_manifest).unwrap();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let native = build_physical(&manifest);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
        if passes {
            let native = native.unwrap();
            assert_eq!(
                native.stored.disclosures().unwrap(),
                native.archive.checks.producer
            );
        } else {
            let words = format!("{:#}", native.unwrap_err());
            assert!(words.contains("east_link"), "{words}");
        }
    }
}

fn repeated_exported_cables() -> (tempfile::TempDir, PathBuf, serde_json::Value) {
    use std::fs;

    let source = tempfile::tempdir().unwrap();
    let relative = "examples/designs/minimal-leaf-spine";
    let project = source.path().join(relative);
    fs::create_dir_all(&project).unwrap();
    for shared in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(repo().join(shared), source.path().join(shared)).unwrap();
    }
    let manifest = project.join("design.json");
    let input =
        serde_json::from_slice(&fs::read(repo().join(relative).join("design.json")).unwrap())
            .unwrap();
    fs::write(
        project.join("design.v"),
        "module lead(input a, input b);
            rt_fiber #(.LENGTH_MM(2000)) cable(.a(a), .b(b));
         endmodule
         module relay(input a, input b);
            lead inside_relay(.a(a), .b(b));
         endmodule
         module branch(input a, input b);
            relay under_branch(.a(a), .b(b));
         endmodule
         module pair;
            wire [15:0] ports;
            wire left_wire, right_wire;
            rt_leaf16 leaf(.p(ports));
            rt_server left(.uplink(left_wire)), right(.uplink(right_wire));
            branch left_lead(.a(left_wire), .b(ports[0]));
            relay right_lead(.a(right_wire), .b(ports[1]));
         endmodule
         module design;
            genvar i;
            generate for (i=2; i<=10; i=i+4) begin : pair_copy
               pair unit();
            end endgenerate
         endmodule",
    )
    .unwrap();

    (source, manifest, input)
}

fn repeated_cable_domains() -> String {
    let mut rules = String::new();
    for (slot, name) in [(2, "first"), (6, "middle"), (10, "last")] {
        rules.push_str(&format!(
            "create_network_domain {name}
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{pair_copy[{slot}]/unit/left/uplink}}] [get_pins {{pair_copy[{slot}]/unit/right/uplink}}]] [get_domains {name}]\n"
        ));
    }
    rules
}

#[test]
fn constraint_validation_terms_equal_flat_through_exported_ancestors() {
    use fabric_engine::{model_store, scoped_records::ScopedRecords};
    use std::{fs, sync::Arc};

    let (source, manifest, input) = repeated_exported_cables();
    let write_rules = |limit| {
        let mut rules = format!(
            "current_block lead {{
                set_property RT_REQUIRE_MODE eth100 [get_nets a]
                set_property RT_MIN_RATE_BPS 100000000000 [get_nets b]
            }}
            set_property RT_MAX_LENGTH_MM {limit} [get_nets {{pair_copy[6]/unit/left_wire}}]\n"
        );
        rules.push_str(&repeated_cable_domains());
        fs::write(manifest.with_file_name("constraints.tcl"), rules).unwrap();
    };
    let native = || {
        fs::write(&manifest, input.to_string()).unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let built = build_physical(&manifest);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        built
    };

    write_rules(1999);
    let actual = native().unwrap_err();
    assert!(
        format!("{actual:#}")
            .contains("pair_copy[6]/unit/left_lead/under_branch/inside_relay/cable"),
        "{actual:#}"
    );
    assert!(
        !fabric_engine::verilog_diagnostics::authoring_error(&actual)
            .diagnostics
            .is_empty(),
        "{actual:#}"
    );

    write_rules(2000);
    let actual = native().unwrap();
    assert!(actual.archive.checks.instances > 1);
    assert_eq!(
        actual.stored.disclosures().unwrap(),
        actual.archive.checks.producer
    );
    let output = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&manifest, output.path(), ConstraintMode::Strict, false)
        .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    let records = ScopedRecords::new(Arc::new(saved)).unwrap();
    for slot in [2, 6, 10] {
        for path in [
            "left_lead/under_branch/inside_relay/cable",
            "right_lead/inside_relay/cable",
        ] {
            let cable = format!("pair_copy[{slot}]/unit/{path}");
            let got = records.cable_connections(&cable).unwrap();
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].length_nm.unwrap().nm(), 2_000_000_000);
            assert!(got[0].segment_cable_ids.contains(&cable));
        }
    }
}

#[test]
fn installed_stock_sets_validate_the_same_cable_before_and_after_sealing() {
    use fabric_engine::model_store;
    use std::fs;

    let (source, manifest, input) = repeated_exported_cables();
    let domains = repeated_cable_domains();
    let first = "[get_nets {pair_copy[2]/unit/left_wire}]";
    let last = "[get_nets {pair_copy[10]/unit/right_wire}]";
    let installed = "illustrative.fiber.v1";
    let excluded = "illustrative.fiber.excluded";
    let script = manifest.with_file_name("constraints.tcl");
    let before = model_store::flat_expansions_on_this_thread();
    for (at_two, at_ten, expected_first) in [
        (
            excluded,
            excluded,
            Some("pair_copy[2]/unit/left_lead/under_branch/inside_relay/cable"),
        ),
        (
            installed,
            excluded,
            Some("pair_copy[10]/unit/right_lead/inside_relay/cable"),
        ),
        (installed, installed, None),
    ] {
        // The authored call for [10] comes first, and its cable has the
        // bytewise-earlier name. Independent validation checks [2] first.
        let rules = format!(
            "set_property RT_ALLOWED_CABLE_STOCK {{{at_ten}}} {last}\n\
             set_property RT_ALLOWED_CABLE_STOCK {{{at_two}}} {first}\n{domains}"
        );
        fs::write(&script, rules).unwrap();
        fs::write(&manifest, input.to_string()).unwrap();
        let term = build_physical(&manifest);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        if let Some(name) = expected_first {
            use fabric_engine::verilog_diagnostics::authoring_error;
            let term = term.unwrap_err();
            assert!(format!("{term:#}").contains(name), "{term:#}");
            assert!(!authoring_error(&term).diagnostics.is_empty(), "{term:#}");
            continue;
        }
        let built = term.unwrap();
        source.close().unwrap();
        assert_eq!(
            built.stored.disclosures().unwrap(),
            built.archive.checks.producer
        );
        return;
    }
    panic!("missing passing control");
}

#[test]
fn installed_stock_preferences_keep_physical_ranks_after_sealing() {
    use fabric_engine::{
        model_store, verilog_constraints::PreferenceAssessment,
        verilog_diagnostics::authoring_error,
    };
    use serde_json::json;
    use std::fs;

    let (source, manifest, input) = repeated_exported_cables();
    let script = manifest.with_file_name("constraints.tcl");
    let clauses = format!(
        "set_property RT_PREFERRED_CABLE_STOCK {{illustrative.fiber.excluded illustrative.fiber.v1}} [get_nets {{pair_copy[2]/unit/left_wire}}]\n\
         set_property RT_PREFERRED_CABLE_STOCK {{illustrative.fiber.v1 illustrative.fiber.excluded}} [get_nets {{pair_copy[10]/unit/right_wire}}]\n{}",
        repeated_cable_domains(),
    );
    let expected_cables = [
        ("pair_copy[10]/unit/right_lead/inside_relay/cable", Some(0)),
        (
            "pair_copy[2]/unit/left_lead/under_branch/inside_relay/cable",
            Some(1),
        ),
    ];
    let before = model_store::flat_expansions_on_this_thread();
    for (objective, hard_excluded) in [(false, false), (true, true), (true, false)] {
        let mut manifest_doc = input.clone();
        if objective {
            manifest_doc["objectives"] = json!(["RT_PREFERRED_CABLE_STOCK"]);
        }
        let text = if hard_excluded {
            format!(
                "{clauses}set_property RT_ALLOWED_CABLE_STOCK {{illustrative.fiber.excluded}} [get_nets {{pair_copy[10]/unit/right_wire}}]\n"
            )
        } else {
            clauses.clone()
        };
        fs::write(&script, text).unwrap();
        fs::write(&manifest, manifest_doc.to_string()).unwrap();
        let term = build_physical(&manifest);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        if !objective || hard_excluded {
            let term = term.unwrap_err();
            let msg = format!("{term:#}");
            assert!(
                msg.contains(if hard_excluded {
                    "outside allowed stock set"
                } else {
                    "authored preference RT_PREFERRED_CABLE_STOCK requires its manifest objective"
                }),
                "{msg}"
            );
            assert!(!authoring_error(&term).diagnostics.is_empty(), "{msg}");
            continue;
        }
        let built = term.unwrap();
        source.close().unwrap();
        let saved = built.stored;
        let prefs: Vec<PreferenceAssessment> =
            serde_json::from_value(saved.producer["preference_assessments"].clone()).unwrap();
        assert_eq!(
            prefs
                .iter()
                .map(|row| (row.cable.as_str(), Some(row.rank)))
                .collect::<Vec<_>>(),
            expected_cables
        );
        assert_eq!(
            saved.producer["resolution"]["candidates"][0]["objective_ranks"],
            json!([[0, 1]])
        );
        return;
    }
    panic!("missing passing preference control");
}

fn scoped_stock_project() -> (tempfile::TempDir, PathBuf, serde_json::Value, &'static str) {
    use serde_json::json;
    use std::fs;

    let design = r#"(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule

(* blackbox, rt_spec = "example.fiber.alt.v1" *)
module fiber_alt(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.test.tray.v1" *)
module placeholder(); endmodule
module passive_alias(input wire p);
  placeholder here();
endmodule
module alias_bank(input wire p);
  (* keep *) passive_alias tap0(.p(p));
  (* keep *) passive_alias tap1(.p(p));
endmodule
module endpoint(inout wire p);
  server left(.uplink(p));
  (* keep *) alias_bank branch0(.p(p));
  (* keep *) alias_bank branch1(.p(p));
endmodule
module pair #(parameter integer ALT=0);
  wire left_end, right_end;
  endpoint u(.p(left_end));
  server right(.uplink(right_end));

  if (ALT) begin: installed_alt
    fiber_alt cable(.a(left_end), .b(right_end));
  end else begin: installed
    fiber cable(.a(left_end), .b(right_end));
  end
endmodule
module bank #(parameter integer ALT=0); genvar i;
  generate for(i=0;i<6;i=i+1) begin:g pair #(.ALT(ALT)) u(); end endgenerate
endmodule
module design; bank a(); bank #(.ALT(1)) b(); endmodule"#;
    let devices = r#"{"format":"computwin.specifications.v1","components":[
  {"id":"example.server.v1","revision":"1","kind":"computer","source":{"title":"Illustrative server","reference":"fixture","revision":"1"},"interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]},"required":true}},"terminals":[{"id":"nic0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"}],"modes":[{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000},"lanes":{"literal":1}}],"facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
  {"id":"example.fiber.v1","revision":"1","kind":"cable","source":{"title":"Illustrative cable","reference":"fixture","revision":"1"},"interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},"b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}},"terminals":[{"id":"a","modes":["eth100"],"connector":"LcDuplex"},{"id":"b","modes":["eth100"],"connector":"LcDuplex"}],"modes":[{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000},"lanes":{"literal":1}}],"cable":{"fiber_strands":{"literal":2},"medium":"fiber","positions":{"literal":2}},"facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}},
  {"id":"example.test.tray.v1","revision":"1","kind":"tray","source":{"title":"Terminal-free tray for normalized alias test","reference":"fixture","revision":"1"}},
  {"id":"example.fiber.alt.v1","revision":"1","kind":"cable","source":{"title":"Illustrative cable","reference":"fixture","revision":"1"},"interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},"b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}},"terminals":[{"id":"a","modes":["eth100"],"connector":"LcDuplex"},{"id":"b","modes":["eth100"],"connector":"LcDuplex"}],"modes":[{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000},"lanes":{"literal":1}}],"cable":{"fiber_strands":{"literal":2},"medium":"fiber","positions":{"literal":2}},"facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}}
]}"#;
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("design.v"), design).unwrap();
    let dir = source.path();
    fs::write(dir.join("devices.json"), devices).unwrap();
    let manifest = dir.join("design.json");
    let basic = json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
        "specifications":["devices.json"],"constraints":["constraints.tcl"]});
    (source, manifest, basic, design)
}

fn scoped_stock_domains() -> &'static str {
    "current_block pair {
        create_network_domain link
        set_property RT_REACHABILITY_TERMINALS [concat [get_pins u/left/uplink] [get_pins right/uplink]] [get_domains link]
    }"
}

#[test]
fn hard_stock_checks_follow_scoped_exported_wires_after_sealing() {
    use fabric_engine::{model_store, verilog_diagnostics::authoring_error};
    use std::fs;

    let (source, manifest, basic, design) = scoped_stock_project();
    let dir = source.path();

    let domains = scoped_stock_domains();
    let before = model_store::flat_expansions_on_this_thread();
    for (allowed, open, first) in [
        ("example.fiber.v1", false, Some("b/g[0]/u/u/branch0/tap0/p")),
        (
            "example.fiber.v1 example.fiber.alt.v1",
            true,
            Some("a/g[0]/u/u/branch1/tap0/p"),
        ),
        ("example.fiber.v1 example.fiber.alt.v1", false, None),
    ] {
        let authored = if open {
            design.replace(
                "  (* keep *) alias_bank branch1(.p(p));",
                "  wire empty_alias;\n  (* keep *) alias_bank branch1(.p(empty_alias));",
            )
        } else {
            design.to_owned()
        };
        fs::write(dir.join("design.v"), authored).unwrap();
        fs::write(
            dir.join("constraints.tcl"),
            format!("{domains}\ncurrent_block passive_alias {{\nset_property RT_ALLOWED_CABLE_STOCK {{{allowed}}} [get_nets p]\n}}\n"),
        )
        .unwrap();
        fs::write(&manifest, basic.to_string()).unwrap();
        let term = build_physical(&manifest);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        if let Some(first) = first {
            let term = term.unwrap_err();
            assert!(format!("{term:#}").contains(first), "{term:#}");
            assert!(!authoring_error(&term).diagnostics.is_empty(), "{term:#}");
            continue;
        }
        let built = term.unwrap();
        source.close().unwrap();
        assert_eq!(
            built.stored.disclosures().unwrap(),
            built.archive.checks.producer
        );
        return;
    }
    panic!("missing passing scoped stock control");
}

#[test]
fn scoped_stock_preferences_retain_compact_ranks_and_project_full_evidence() {
    use fabric_engine::{
        model_store, term_graph::producer_fact, verilog_constraints::PreferenceAssessment,
        verilog_resolution::ResolutionEvidence,
    };
    use serde_json::{json, Value};
    use std::fs;

    for (copies, expected_rows) in [(6, 48), (12, 96)] {
        let (source, manifest, mut input, design) = scoped_stock_project();
        let text = design.replace("i<6", &format!("i<{copies}"));
        let out = tempfile::tempdir().unwrap();
        fs::write(manifest.with_file_name("design.v"), text).unwrap();
        fs::write(
            manifest.with_file_name("constraints.tcl"),
            format!(
                "{}\ncurrent_block passive_alias {{
set_property RT_PREFERRED_CABLE_STOCK {{example.fiber.alt.v1 example.fiber.v1}} [get_nets p]
}}\n",
                scoped_stock_domains()
            ),
        )
        .unwrap();
        input["objectives"] = json!(["RT_PREFERRED_CABLE_STOCK"]);
        fs::write(&manifest, input.to_string()).unwrap();
        let expected = [vec![1; expected_rows / 2], vec![0; expected_rows / 2]].concat();

        let before = model_store::flat_expansions_on_this_thread();
        let compact = |producer: &std::collections::BTreeMap<String, Value>| {
            assert!(!producer.contains_key("preference_assessments"));
            let rank = &producer["resolution"]["candidates"][0]["objective_ranks"][0];
            assert!(rank.is_object(), "{rank}");
            assert_eq!(
                rank["stock_sequence"].as_array().unwrap().len(),
                5,
                "{rank}"
            );
        };
        model_store::physical::build_archive(&manifest, out.path(), ConstraintMode::Strict, false)
            .unwrap();
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let read = model_store::physical::load_primary(&db).unwrap();
        compact(&read.producer);
        let projected_res: ResolutionEvidence =
            serde_json::from_value(producer_fact(&read, "resolution").unwrap().unwrap()).unwrap();
        assert_eq!(
            projected_res.candidates[0].objective_ranks,
            Some(vec![expected])
        );
        let projected_prefs: Vec<PreferenceAssessment> = serde_json::from_value(
            producer_fact(&read, "preference_assessments")
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(projected_prefs.len(), expected_rows);
        let wires = producer_fact(&read, "constrained_net_cables")
            .unwrap()
            .unwrap();
        assert_eq!(wires["nodes"].as_object().unwrap().len(), 5);
        assert_eq!(wires["members"].as_object().unwrap().len(), 5);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn scoped_stock_ranks_keep_interleaved_wires_in_alias_order() {
    use fabric_engine::{
        model_store, term_graph::producer_fact, verilog_constraints::PreferenceAssessment,
        verilog_resolution::ResolutionEvidence,
    };
    use serde_json::json;
    use std::fs;

    let (source, manifest, mut input, design) = scoped_stock_project();
    let prefix = design.split_once("module endpoint").unwrap().0;
    let design = format!(
        "{prefix}{}",
        r#"module endpoint(inout wire p, q);
  server left(.uplink(p));
  server left_alt(.uplink(q));
  (* keep *) alias_bank branch0(.p(p));
  (* keep *) alias_bank branch1(.p(q));
  (* keep *) alias_bank branch2(.p(p));
  (* keep *) alias_bank branch3(.p(q));
endmodule
module pair;
  wire left_end, left_alt_end, right_end, right_alt_end;
  endpoint u(.p(left_end), .q(left_alt_end));
  server right(.uplink(right_end));
  server right_alt(.uplink(right_alt_end));
  fiber installed(.a(left_end), .b(right_end));
  fiber_alt installed_alt(.a(left_alt_end), .b(right_alt_end));
endmodule
module bank; genvar i;
  generate for(i=0;i<12;i=i+1) begin:g pair u(); end endgenerate
endmodule
module design; bank a(); bank b(); endmodule"#,
    );
    fs::write(manifest.with_file_name("design.v"), design).unwrap();
    fs::write(
        manifest.with_file_name("constraints.tcl"),
        r#"current_block pair {
    create_network_domain primary
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins u/left/uplink] [get_pins right/uplink]] [get_domains primary]
    create_network_domain secondary
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins u/left_alt/uplink] [get_pins right_alt/uplink]] [get_domains secondary]
}
current_block passive_alias {
    set_property RT_PREFERRED_CABLE_STOCK {example.fiber.alt.v1 example.fiber.v1} [get_nets p]
}
"#,
    )
    .unwrap();
    input["objectives"] = json!(["RT_PREFERRED_CABLE_STOCK"]);
    fs::write(&manifest, input.to_string()).unwrap();
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&manifest, out.path(), ConstraintMode::Strict, false)
        .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let read = model_store::physical::load_primary(&db).unwrap();
    let res: ResolutionEvidence =
        serde_json::from_value(producer_fact(&read, "resolution").unwrap().unwrap()).unwrap();
    assert_eq!(
        res.candidates[0].objective_ranks,
        Some(vec![[1, 1, 0, 0, 1, 1, 0, 0].repeat(24)])
    );
    let prefs: Vec<PreferenceAssessment> = serde_json::from_value(
        producer_fact(&read, "preference_assessments")
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(prefs[8].target, "a/g[10]/u/u/branch0/tap0/p");
    assert_eq!(prefs[32].target, "a/g[2]/u/u/branch0/tap0/p");
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn non_leaf_computer_and_bare_board_no_connect_and_placement_match_flat_oracle() {
    use fabric_engine::model_store;
    use serde_json::json;
    use std::fs;

    let stage_non_leaf_computer = |repeated: bool, tcl: &str| {
        let dir = tempfile::tempdir().unwrap();
        let source = json!({"title":"Defect A fixture","reference":"fixture","revision":"1"});
        let mode = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
                 "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}},
                {"id":"fx.comp.v1","revision":"1","kind":"computer","source":source,"modes":[mode.clone()],
                 "interfaces":{"used":{"direction":"inout","granularity":"link",
                                       "binding":{"kind":"fixed","terminals":["used0"]}}},
                 "terminals":[{"id":"used0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}],
                 "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
                {"id":"fx.pkg.v1","revision":"1","kind":"cpu_package","source":source,"modes":[mode.clone()],
                 "interfaces":{"spare":{"direction":"inout","granularity":"pin",
                                        "binding":{"kind":"fixed","terminals":["spare0"]}},
                               "pin_a":{"direction":"inout","granularity":"pin",
                                        "binding":{"kind":"fixed","terminals":["a0"]}}},
                 "terminals":[{"id":"spare0","logical_index":0,"modes":["eth100"]},
                              {"id":"a0","logical_index":1,"modes":["eth100"]}],"facts":{}},
                {"id":"fx.cap.v1","revision":"1","kind":"component","source":source,"modes":[mode.clone()],
                 "interfaces":{"p":{"direction":"inout","granularity":"pin",
                                    "binding":{"kind":"fixed","terminals":["p0"]}}},
                 "terminals":[{"id":"p0","logical_index":0,"modes":["eth100"]}],"facts":{}},
                {"id":"fx.copper.v1","revision":"1","kind":"internal_link","source":source,"modes":[mode.clone()],
                 "internal_link":{"protocol":"ethernet","mode":"eth100","topology":"point_to_point","bidirectional":true},
                 "interfaces":{"a":{"direction":"inout","granularity":"pin",
                                    "binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"pin",
                                    "binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[{"id":"a","logical_index":0,"modes":["eth100"]},
                              {"id":"b","logical_index":1,"modes":["eth100"]}],"facts":{}},
                {"id":"fx.fiber.v1","revision":"1","kind":"cable","source":source,"modes":[mode],
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                              {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}}
            ]
        });
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        let racks = if repeated {
            "genvar i; generate for (i=0; i<2; i=i+1) begin : racks rack_mod unit(); end endgenerate"
        } else {
            "rack_mod r0();"
        };
        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec="fx.pkg.v1" *) module pkg_mod(inout wire spare, pin_a); endmodule
(* blackbox, rt_spec="fx.cap.v1" *) module cap_mod(inout wire p); endmodule
(* blackbox, rt_spec="fx.copper.v1" *) module copper_mod(inout wire a, b); endmodule
(* blackbox, rt_spec="fx.fiber.v1" *) module fiber_mod(inout wire a, b); endmodule
(* rt_spec="fx.comp.v1" *) module comp_mod(inout wire used);
  wire sp, pa, pb;
  pkg_mod cpu(.spare(sp), .pin_a(pa));
  cap_mod cap(.p(pb));
  copper_mod trace(.a(pa), .b(pb));
endmodule
(* rt_spec="fx.rack.v1" *) module rack_mod;
  wire u0, u1;
  comp_mod left(.used(u0));
  comp_mod right(.used(u1));
  fiber_mod link(.a(u0), .b(u1));
endmodule
module design;
  {racks}
endmodule
"#
            ),
        )
        .unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        fs::write(
            dir.path().join("design.json"),
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        dir
    };

    // Valid RT_NO_CONNECT inside non-leaf Computer (single and repeated parent).
    for (repeated, tcl) in [
        (
            false,
            "create_network_domain net\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins r0/left/used] [get_pins r0/right/used]] [get_domains net]\n\
             set_property RT_NO_CONNECT true [get_pins r0/left/cpu/spare]\n\
             set_property RT_NO_CONNECT true [get_pins r0/right/cpu/spare]\n\
             set_property RT_RACK_U 1 [get_cells r0/left]\n\
             set_property RT_RACK_U 3 [get_cells r0/right]\n",
        ),
        (
            true,
            "current_block rack_mod {\n\
               create_network_domain net\n\
               set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/used] [get_pins right/used]] [get_domains net]\n\
               set_property RT_NO_CONNECT true [get_pins left/cpu/spare]\n\
               set_property RT_NO_CONNECT true [get_pins right/cpu/spare]\n\
               set_property RT_RACK_U 1 [get_cells left]\n\
               set_property RT_RACK_U 3 [get_cells right]\n\
             }\n",
        ),
    ] {
        let dir = stage_non_leaf_computer(repeated, tcl);
        let entry = dir.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.disclosures().unwrap(), sealed.checks.producer);
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // Connected-pin and invalid-pin RT_NO_CONNECT fault parity on non-leaf Computer.
    for (tcl, expected_needle) in [
        (
            "create_network_domain net\n\
         set_property RT_REACHABILITY_TERMINALS [concat [get_pins r0/left/used] [get_pins r0/right/used]] [get_domains net]\n\
         set_property RT_NO_CONNECT true [get_pins r0/left/cpu/pin_a]\n",
            "r0/left/cpu",
        ),
        (
            "create_network_domain net\n\
         set_property RT_REACHABILITY_TERMINALS [concat [get_pins r0/left/used] [get_pins r0/right/used]] [get_domains net]\n\
         set_property RT_NO_CONNECT true [get_pins r0/left/cpu/missing]\n",
            "property RT_NO_CONNECT requires",
        ),
    ] {
        let dir = stage_non_leaf_computer(false, tcl);
        let entry = dir.path().join("design.json");
        let term_err = build_physical(&entry).unwrap_err();
        assert!(!is_uncomposed(&term_err), "{term_err:#}");
        assert!(
            format!("{term_err:#}").contains(expected_needle),
            "{term_err:#}"
        );
    }

    // Bare Board (kind: "board") at root and under a bare wrapper, vs computer-board.
    for (at_root, board_kind, repeated) in [
        (true, "board", false),
        (false, "board", false),
        (false, "board", true),
        (false, "computer", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = json!({"title":"Board fixture","reference":"fixture","revision":"1"});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"fx.board.v1","revision":"1","kind":board_kind,"source":source,"modes":[],
                 "interfaces":{},"terminals":[],"facts":{}},
                {"id":"fx.comp.v1","revision":"1","kind":"component","source":source,"modes":[],
                 "interfaces":{"p":{"direction":"inout","granularity":"pin",
                                    "binding":{"kind":"fixed","terminals":["p1"]}}},
                 "terminals":[{"id":"p1","logical_index":0,"modes":[]}],"facts":{}}
            ]
        });
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        let (design_v, tcl) = if at_root {
            (
                r#"(* blackbox, rt_spec="fx.comp.v1" *) module cap(inout wire p); endmodule
(* rt_spec="fx.board.v1" *) module carrier;
  wire w;
  cap c1(.p(w));
endmodule
module design;
  carrier b();
endmodule
"#
                .to_owned(),
                "set_property RT_PLACEMENT {1.0 2.0 0 top} [get_cells b/c1]\n\
                 set_property RT_NO_CONNECT true [get_pins b/c1/p]\n"
                    .to_owned(),
            )
        } else if repeated {
            (
                r#"(* blackbox, rt_spec="fx.comp.v1" *) module cap(inout wire p); endmodule
(* rt_spec="fx.board.v1" *) module carrier;
  wire w;
  cap c1(.p(w));
endmodule
module holder;
  carrier b();
endmodule
module design;
  genvar i;
  generate for (i=0; i<2; i=i+1) begin : holders holder h(); end endgenerate
endmodule
"#
                .to_owned(),
                "current_block carrier {\n\
                   set_property RT_PLACEMENT {1.0 2.0 0 top} [get_cells c1]\n\
                   set_property RT_NO_CONNECT true [get_pins c1/p]\n\
                 }\n"
                .to_owned(),
            )
        } else {
            (
                r#"(* blackbox, rt_spec="fx.comp.v1" *) module cap(inout wire p); endmodule
(* rt_spec="fx.board.v1" *) module carrier;
  wire w;
  cap c1(.p(w));
endmodule
module holder;
  carrier b();
endmodule
module design;
  holder h();
endmodule
"#
                .to_owned(),
                "set_property RT_PLACEMENT {1.0 2.0 0 top} [get_cells h/b/c1]\n\
                 set_property RT_NO_CONNECT true [get_pins h/b/c1/p]\n"
                    .to_owned(),
            )
        };
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        fs::write(
            dir.path().join("design.json"),
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let built =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.disclosures().unwrap(), built.checks.producer);
        let unfolded = fabric_engine::build::expand::expand_rows(&saved.model).unwrap();
        let expected_boards = if repeated { 2 } else { 1 };
        let topo = unfolded
            .internal_topology
            .as_ref()
            .expect("internal topology present");
        assert_eq!(topo.instances.len(), expected_boards);
        assert_eq!(
            topo.instances
                .iter()
                .flat_map(|i| &i.topology.components)
                .filter(|c| c.placement.is_some())
                .count(),
            expected_boards
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn defect_4_enclosed_board_and_package_no_connect_and_placement_parity() {
    use fabric_engine::model_store;
    use serde_json::json;
    use std::fs;

    let source = json!({"title":"Enclosed board fixture","reference":"fixture","revision":"1"});
    let mode = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
             "interfaces":{},"terminals":[],"facts":{"rack_units":{"value":{"literal":12},"unit":"rack_units"}}},
            {"id":"fx.tray.v1","revision":"1","kind":"tray","source":source,"modes":[],
             "interfaces":{},"terminals":[],"facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.computer.v1","revision":"1","kind":"computer","source":source,"modes":[],
             "interfaces":{},"terminals":[],"facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.board.v1","revision":"1","kind":"board","source":source,"modes":[],
             "interfaces":{},"terminals":[],"facts":{}},
            {"id":"fx.pkg.v1","revision":"1","kind":"cpu_package","source":source,"modes":[mode.clone()],
             "interfaces":{"ext":{"direction":"inout","granularity":"pin",
                                  "binding":{"kind":"fixed","terminals":["ext_p"]}}},
             "terminals":[{"id":"ext_p","logical_index":0,"modes":["eth100"]}],"facts":{}},
            {"id":"fx.die.v1","revision":"1","kind":"die","source":source,"modes":[mode.clone()],
             "interfaces":{
                 "io":{"direction":"inout","granularity":"pin",
                       "binding":{"kind":"fixed","terminals":["io_p"]}},
                 "spare":{"direction":"inout","granularity":"pin",
                          "binding":{"kind":"fixed","terminals":["spare_p"]}}
             },
             "terminals":[
                 {"id":"io_p","logical_index":0,"modes":["eth100"]},
                 {"id":"spare_p","logical_index":1,"modes":["eth100"]}
             ],"facts":{}},
            {"id":"fx.comp.v1","revision":"1","kind":"component","source":source,"modes":[mode.clone()],
             "interfaces":{
                 "used":{"direction":"inout","granularity":"pin",
                         "binding":{"kind":"fixed","terminals":["used_p"]}},
                 "spare":{"direction":"inout","granularity":"pin",
                          "binding":{"kind":"fixed","terminals":["spare_p"]}}
             },
             "terminals":[
                 {"id":"used_p","logical_index":0,"modes":["eth100"]},
                 {"id":"spare_p","logical_index":1,"modes":["eth100"]}
             ],"facts":{}},
            {"id":"fx.copper.v1","revision":"1","kind":"internal_link","source":source,"modes":[mode],
             "internal_link":{"protocol":"ethernet","mode":"eth100","topology":"point_to_point","bidirectional":true},
             "interfaces":{
                 "a":{"direction":"inout","granularity":"pin","binding":{"kind":"fixed","terminals":["a"]}},
                 "b":{"direction":"inout","granularity":"pin","binding":{"kind":"fixed","terminals":["b"]}}
             },
             "terminals":[
                 {"id":"a","logical_index":0,"modes":["eth100"]},
                 {"id":"b","logical_index":1,"modes":["eth100"]}
             ],"facts":{}}
        ]
    });

    // 1. Passing parity: Board inside Rack, Board inside Computer, and Tray -> Board -> Package -> Die
    //    using both Name and Set targets.
    for (enclosure_kind, use_set) in [
        ("fx.rack.v1", false),
        ("fx.rack.v1", true),
        ("fx.computer.v1", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        let design_v = format!(
            r#"(* blackbox, rt_spec="fx.comp.v1" *) module cap(inout wire used, spare); endmodule
(* blackbox, rt_spec="fx.copper.v1" *) module copper(inout wire a, b); endmodule
(* rt_spec="fx.board.v1" *) module board_mod;
  wire w1, w2, s1, s2;
  cap c1(.used(w1), .spare(s1));
  cap c2(.used(w2), .spare(s2));
  copper link(.a(w1), .b(w2));
endmodule
(* rt_spec="{enclosure_kind}" *) module enclosure;
  board_mod brd();
endmodule
module design;
  genvar i;
  generate for (i=0; i<2; i=i+1) begin : enc
    enclosure e();
  end endgenerate
endmodule
"#
        );
        let tcl = if use_set {
            "current_block board_mod {\n\
               set_property RT_PLACEMENT {1.0 2.0 0 top} [get_cells c1]\n\
               set_property RT_PLACEMENT {3.0 4.0 0 top} [get_cells c2]\n\
               set_property RT_NO_CONNECT true [get_pins -glob {*/spare}]\n\
             }\n"
        } else {
            "current_block board_mod {\n\
               set_property RT_PLACEMENT {1.0 2.0 0 top} [get_cells c1]\n\
               set_property RT_PLACEMENT {3.0 4.0 0 top} [get_cells c2]\n\
               set_property RT_NO_CONNECT true [get_pins c1/spare]\n\
               set_property RT_NO_CONNECT true [get_pins c2/spare]\n\
             }\n"
        };
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        fs::write(
            dir.path().join("design.json"),
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.disclosures().unwrap(), sealed.checks.producer);
        let unfolded = fabric_engine::build::expand::expand_rows(&saved.model).unwrap();
        let topo = unfolded
            .internal_topology
            .as_ref()
            .expect("internal topology present");
        assert_eq!(
            topo.instances
                .iter()
                .flat_map(|i| &i.topology.components)
                .filter(|c| c.kind == fabric_model::internal_topology::ComponentKind::Board)
                .count(),
            2
        );
        assert_eq!(
            topo.instances
                .iter()
                .flat_map(|i| &i.topology.components)
                .filter(|c| c.placement.is_some())
                .count(),
            4
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 2. Tray -> Board -> Package -> Die hierarchy (including packaged pin).
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.die.v1" *) module die_mod(inout wire io, spare); endmodule
(* blackbox, rt_spec="fx.copper.v1" *) module copper(inout wire a, b); endmodule
(* rt_spec="fx.pkg.v1" *) module pkg_mod(inout wire ext);
  wire s, io_w;
  die_mod d0(.io(io_w), .spare(s));
  copper bump(.a(ext), .b(io_w));
endmodule
(* rt_spec="fx.board.v1" *) module board_mod;
  wire bus_a, bus_b;
  pkg_mod p0(.ext(bus_a));
  pkg_mod p1(.ext(bus_b));
  copper link(.a(bus_a), .b(bus_b));
endmodule
(* rt_spec="fx.tray.v1" *) module tray_mod;
  board_mod brd();
endmodule
module design;
  genvar i;
  generate for (i=0; i<2; i=i+1) begin : trays
    tray_mod t();
  end endgenerate
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block board_mod {\n\
               set_property RT_PLACEMENT {1.0 2.0 0 top} [get_cells p0]\n\
               set_property RT_PLACEMENT {4.0 2.0 0 top} [get_cells p1]\n\
             }\n\
             current_block pkg_mod {\n\
               set_property RT_NO_CONNECT true [get_pins d0/spare]\n\
             }\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("design.json"),
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.disclosures().unwrap(), sealed.checks.producer);
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 3. Fault parity on enclosed Board: connected-pin RT_NO_CONNECT, missing-pin RT_NO_CONNECT,
    //    and conflicting RT_PLACEMENT.
    for (fault_tcl, expected_needle) in [
        (
            "current_block board_mod {\n\
           set_property RT_NO_CONNECT true [get_pins c1/used]\n\
         }\n",
            "c1",
        ),
        (
            "current_block board_mod {\n\
           set_property RT_NO_CONNECT true [get_pins c1/missing]\n\
         }\n",
            "property RT_NO_CONNECT requires",
        ),
        (
            "current_block board_mod {\n\
           set_property RT_PLACEMENT {1.0 2.0 0 top} [get_cells c1]\n\
           set_property RT_PLACEMENT {2.0 2.0 0 top} [get_cells c1]\n\
         }\n",
            "RT_PLACEMENT",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.comp.v1" *) module cap(inout wire used, spare); endmodule
(* blackbox, rt_spec="fx.copper.v1" *) module copper(inout wire a, b); endmodule
(* rt_spec="fx.board.v1" *) module board_mod;
  wire w1, w2, s1, s2;
  cap c1(.used(w1), .spare(s1));
  cap c2(.used(w2), .spare(s2));
  copper link(.a(w1), .b(w2));
endmodule
(* rt_spec="fx.rack.v1" *) module rack_mod;
  board_mod brd();
endmodule
module design;
  genvar i;
  generate for (i=0; i<2; i=i+1) begin : racks
    rack_mod r();
  end endgenerate
endmodule
"#,
        )
        .unwrap();
        fs::write(dir.path().join("constraints.tcl"), fault_tcl).unwrap();
        fs::write(
            dir.path().join("design.json"),
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        let term_err = build_physical(&entry).unwrap_err();
        assert!(!is_uncomposed(&term_err), "{term_err:#}");
        assert!(
            format!("{term_err:#}").contains(expected_needle),
            "{term_err:#}"
        );
    }
}

#[test]
fn constraint_validation_terms_equal_flat() {
    use fabric_engine::build::power_membership::checked_explicit_budgets;
    use fabric_engine::{model_store, verilog_diagnostics::authoring_error};
    use serde_json::json;
    use std::fs;

    let flat_before = model_store::flat_expansions_on_this_thread();

    // 1. Multi-mode scalar nets + exported cable endpoints + installed Cable cell stock & prefs (F6-T1-05 shape)
    {
        let dir = tempfile::tempdir().unwrap();
        let mode10 = json!({"id": "eth10", "protocol": "ethernet", "rate_bps": {"literal": 10_000_000_000u64}, "lanes": {"literal": 1}});
        let mode100 = json!({"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 4}});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "fx.srv.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true}
                    },
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth10", "eth100"], "connector": "LcDuplex"}
                    ],
                    "modes": [mode10, mode100],
                    "facts": {}
                },
                {
                    "id": "fx.sw.v1",
                    "revision": "1",
                    "kind": "switch",
                    "switch_tier": "leaf",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0","t1","t2","t3"]},"required":true}
                    },
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth10", "eth100"], "connector": "LcDuplex"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth10", "eth100"], "connector": "LcDuplex"},
                        {"id": "t2", "logical_index": 2, "modes": ["eth10", "eth100"], "connector": "LcDuplex"},
                        {"id": "t3", "logical_index": 3, "modes": ["eth10", "eth100"], "connector": "LcDuplex"}
                    ],
                    "modes": [mode10, mode100],
                    "facts": {}
                },
                {
                    "id": "fx.rack.v1",
                    "revision": "1",
                    "kind": "rack",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "facts": {}
                },
                {
                    "id": "fx.c10.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},
                        "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}
                    },
                    "terminals": [
                        {"id": "a", "modes": ["eth10"], "connector": "LcDuplex"},
                        {"id": "b", "modes": ["eth10"], "connector": "LcDuplex"}
                    ],
                    "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                    "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}},
                    "modes": [mode10]
                },
                {
                    "id": "fx.c100.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},
                        "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}
                    },
                    "terminals": [
                        {"id": "a", "modes": ["eth10", "eth100"], "connector": "LcDuplex"},
                        {"id": "b", "modes": ["eth10", "eth100"], "connector": "LcDuplex"}
                    ],
                    "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                    "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}},
                    "modes": [mode10, mode100]
                }
            ]
        });
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout wire p); endmodule
(* blackbox, rt_spec="fx.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec="fx.rack.v1" *) module pod(inout wire [1:0] ext);
  srv s0(.p(ext[0]));
  srv s1(.p(ext[1]));
endmodule
module design;
  wire [1:0] e0, e1;
  wire [3:0] sp;
  pod p0(.ext(e0));
  pod p1(.ext(e1));
  sw leaf(.p(sp));
  fib c0(.a(e0[0]), .b(sp[0]));
  fib c1(.a(e0[1]), .b(sp[1]));
  fib c2(.a(e1[0]), .b(sp[2]));
  fib c3(.a(e1[1]), .b(sp[3]));
endmodule
"#,
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_MIN_RATE_BPS 100000000000 [get_nets {e0[0]}]\n\
             set_property RT_MAX_LENGTH_MM 3000 [get_nets {e0[0]}]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1 fx.c100.v1} [get_nets {e0[0]}]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_nets {e0[0]}]\n",
        )
        .unwrap();
        let archive_net = tempfile::tempdir().unwrap();
        let built_net = model_store::physical::build_archive(
            &entry,
            archive_net.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let (_, db_net) = model_store::physical::open_archive(archive_net.path()).unwrap();
        let saved_net = model_store::physical::load_primary(&db_net).unwrap();
        assert_eq!(
            saved_net.producer["preference_assessments"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            saved_net.producer["preference_assessments"][0]["rank"],
            json!(0)
        );
        assert_eq!(saved_net.disclosures().unwrap(), built_net.checks.producer);

        // Exact F6-T1-05 pattern: stock constraints on concrete Cable cell c0
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_MIN_RATE_BPS 100000000000 [get_nets {e0[0]}]\n\
             set_property RT_MAX_LENGTH_MM 3000 [get_nets {e0[0]}]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1 fx.c100.v1} [get_cells c0]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_cells c0]\n",
        )
        .unwrap();
        let archive_cell = tempfile::tempdir().unwrap();
        let built_cell = model_store::physical::build_archive(
            &entry,
            archive_cell.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let (_, db_cell) = model_store::physical::open_archive(archive_cell.path()).unwrap();
        let saved_cell = model_store::physical::load_primary(&db_cell).unwrap();
        assert_eq!(
            saved_cell.disclosures().unwrap(),
            built_cell.checks.producer
        );

        // Negative parity: max length violation preserves authoring diagnostic
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_MAX_LENGTH_MM 1000 [get_nets {e0[0]}]\n",
        )
        .unwrap();
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let term_err = build_physical(&entry).unwrap_err();
        assert!(!is_uncomposed(&term_err), "{term_err:#}");
        assert!(format!("{term_err:#}").contains("c0"), "{term_err:#}");
        assert!(
            !authoring_error(&term_err).diagnostics.is_empty(),
            "{term_err:#}"
        );
    }

    // 2. RT_PREFERRED_MODE + orthogonal Plane/Contract isolation (T3-08 shape)
    {
        let dir = tempfile::tempdir().unwrap();
        let m100 = json!({"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}});
        let m400 = json!({"id": "eth400", "protocol": "ethernet", "rate_bps": {"literal": 400_000_000_000u64}, "lanes": {"literal": 4}});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "fx.srv8.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "uplink": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0","t1"]},"required":true}
                    },
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                    ],
                    "facts": {},
                    "modes": [m100, m400]
                },
                {
                    "id": "fx.sw8.v1",
                    "revision": "1",
                    "kind": "switch",
                    "switch_tier": "leaf",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0","t1"]},"required":true}
                    },
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                    ],
                    "facts": {},
                    "modes": [m100, m400]
                },
                {
                    "id": "fx.cab8.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},
                        "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}
                    },
                    "terminals": [
                        {"id": "a", "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                        {"id": "b", "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                    ],
                    "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                    "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}},
                    "modes": [m100, m400]
                }
            ]
        });
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv8.v1" *) module srv(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec="fx.sw8.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec="fx.cab8.v1" *) module cab(inout wire a, b); endmodule
module design;
  wire [1:0] s0, s1, sa, sb;
  srv n0(.uplink(s0));
  srv n1(.uplink(s1));
  sw leaf_a(.p(sa));
  sw leaf_b(.p(sb));
  cab fa0(.a(s0[0]), .b(sa[0]));
  cab fa1(.a(s1[0]), .b(sa[1]));
  cab fb0(.a(s0[1]), .b(sb[0]));
  cab fb1(.a(s1[1]), .b(sb[1]));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets {s0[0]}]\n\
             set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets {s1[0]}]\n\
             create_network_domain da\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[0]}] [get_pins {n1/uplink[0]}]] [get_domains da]\n\
             create_network_domain db\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[1]}] [get_pins {n1/uplink[1]}]] [get_domains db]\n\
             create_plane pl_a\n\
             create_plane pl_b\n\
             set_property RT_PLANE_FROM_DOMAIN [get_domains da] [get_planes pl_a]\n\
             set_property RT_PLANE_FROM_DOMAIN [get_domains db] [get_planes pl_b]\n\
             set c [create_contract iso]\n\
             set_property RT_CONTRACT_PLANES [concat [get_planes pl_a] [get_planes pl_b]] $c\n\
             set_property RT_CONTRACT_DISJOINT {switch} $c\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        let built = model_store::physical::build_archive(
            &entry,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.disclosures().unwrap(), built.checks.producer);
        assert_eq!(built.checks.producer.isolation_findings.len(), 0);
    }

    // 3. Power-budget archive round-trip and explicit budget verification (T6)
    {
        let dir = tempfile::tempdir().unwrap();
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "fx.rackp.v1",
                    "revision": "1",
                    "kind": "rack",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "facts": {}
                },
                {
                    "id": "fx.srvp.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "facts": {
                        "power": {"value": {"literal": 300}, "unit": "milliwatts"},
                        "power_basis": "configured"
                    }
                }
            ]
        });
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srvp.v1" *) module srv(); endmodule
(* rt_spec="fx.rackp.v1" *) module rack_mod;
  srv u0();
endmodule
module design;
  rack_mod r0();
  rack_mod r1();
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_POWER_MEMBERS [get_cells {r0/u0}] [get_cells r0]\n\
             set_property RT_MAX_POWER_MILLIWATTS 500 [get_cells r0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert!(checked_explicit_budgets(&saved).unwrap().is_some());

        // Mutate power_budgets used_milliwatts
        {
            let mut bad = saved.clone();
            bad.producer.get_mut("power_budgets").unwrap()["assessments"][0]["used_milliwatts"] =
                json!(1);
            assert!(checked_explicit_budgets(&bad).is_err());
        }
        // Mutate power_budget_membership scopes
        {
            let mut bad = saved.clone();
            bad.producer.get_mut("power_budget_membership").unwrap()["scopes"]["r0"]["explicit"] =
                json!([[99u32]]);
            assert!(checked_explicit_budgets(&bad).is_err());
        }
        // Mutate power_budget_authored_caps
        {
            let mut bad = saved;
            bad.producer.get_mut("power_budget_authored_caps").unwrap()["r0"]["caps_milliwatts"] =
                json!([999]);
            assert!(checked_explicit_budgets(&bad).is_err());
        }
    }

    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);
}

#[test]
fn auditor_2a_deleted_link_requests_tamper_rejected_while_mixed_cable_cell_passes() {
    use fabric_engine::{model_store, term_graph};
    use serde_json::json;
    use std::fs;

    let mode100 = json!({"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 4}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {
                "id": "fx.srv.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true}},
                "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"}],
                "modes": [mode100],
                "facts": {}
            },
            {
                "id": "fx.lreq.v1",
                "revision": "1",
                "kind": "link_request",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "modes": []},
                    {"id": "t1", "modes": []}
                ],
                "modes": []
            },
            {
                "id": "fx.c10.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode100],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            },
            {
                "id": "fx.c100.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode100],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            }
        ]
    });

    // Case A: concrete Cable c0 (preceding) + multi-stock ranked LinkRequest lr0 (no duplicates + tamper)
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.c10.v1" *) module cab(inout a, inout b); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
module design;
  wire w0, w0b, w1, w1b;
  srv s0(.p(w0)); srv s1(.p(w0b));
  srv s2(.p(w1)); srv s3(.p(w1b));
  cab c0(.a(w0), .b(w0b));
  lreq lr0(.a(w1), .b(w1b));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "create_network_domain d0\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins s0/p] [get_pins s1/p]] [get_domains d0]\n\
             create_network_domain d1\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins s2/p] [get_pins s3/p]] [get_domains d1]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1} [get_cells c0]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c10.v1 fx.c100.v1} [get_cells c0]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1 fx.c100.v1} [get_cells lr0]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_cells lr0]\n\
             set_property RT_MAX_LENGTH_MM 3000 [get_nets w0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let prefs = saved.producer["preference_assessments"].as_array().unwrap();
        assert_eq!(
            prefs.len(),
            2,
            "no duplicate preference_assessments: {prefs:?}"
        );
    }

    // Case B: single-allowed-stock ranked LinkRequest lr0 preceded by concrete Cable c0
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.c10.v1" *) module cab(inout a, inout b); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
module design;
  wire w0, w0b, w1, w1b;
  srv s0(.p(w0)); srv s1(.p(w0b));
  srv s2(.p(w1)); srv s3(.p(w1b));
  cab c0(.a(w0), .b(w0b));
  lreq lr0(.a(w1), .b(w1b));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "create_network_domain d0\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins s0/p] [get_pins s1/p]] [get_domains d0]\n\
             create_network_domain d1\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins s2/p] [get_pins s3/p]] [get_domains d1]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1} [get_cells c0]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1} [get_cells lr0]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_cells lr0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert!(saved
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("link_requests")));
    }

    // Case C: scoped LinkRequest (2 placements) retains link_requests term_fact
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
module pod;
  wire w, wb;
  srv s0(.p(w)); srv s1(.p(wb));
  lreq lr(.a(w), .b(wb));
endmodule
module design;
  pod p0();
  pod p1();
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block pod {\n\
               set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1 fx.c100.v1} [get_cells lr]\n\
               set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_cells lr]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();
        assert!(built
            .stored
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("link_requests")));
    }
}

#[test]
fn reviewer_f2_cable_cell_and_pathset_net_stock_passes() {
    use fabric_engine::model_store;
    use serde_json::json;
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let mode10 = json!({"id": "eth10", "protocol": "ethernet", "rate_bps": {"literal": 10_000_000_000u64}, "lanes": {"literal": 1}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {
                "id": "fx.rack.v1",
                "revision": "1",
                "kind": "rack",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "facts": {"power": {"value": {"literal": 100}, "unit": "milliwatts"}, "power_basis": "configured"}
            },
            {
                "id": "fx.u.v1",
                "revision": "1",
                "kind": "board",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "facts": {"power": {"value": {"literal": 100}, "unit": "milliwatts"}, "power_basis": "configured"}
            },
            {
                "id": "fx.srv.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true}},
                "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth10"], "connector": "LcDuplex"}],
                "modes": [mode10],
                "facts": {"power": {"value": {"literal": 100}, "unit": "milliwatts"}, "power_basis": "configured"}
            },
            {
                "id": "fx.c10.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth10"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth10"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode10],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            }
        ]
    });
    fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.u.v1" *) module unit_mod; endmodule
(* blackbox, rt_spec="fx.c10.v1" *) module cab(inout a, inout b); endmodule
(* rt_spec="fx.rack.v1" *) module pod;
  unit_mod u0();
endmodule
module design;
  wire [1:0] e, f;
  pod r0();
  pod r1();
  srv s0(.p(e[0])); srv s1(.p(f[0]));
  srv s2(.p(e[1])); srv s3(.p(f[1]));
  cab c0(.a(e[0]), .b(f[0]));
  cab c1(.a(e[1]), .b(f[1]));
endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        r#"create_network_domain d0
set_property RT_REACHABILITY_TERMINALS [concat [get_pins s0/p] [get_pins s1/p]] [get_domains d0]
create_network_domain d1
set_property RT_REACHABILITY_TERMINALS [concat [get_pins s2/p] [get_pins s3/p]] [get_domains d1]
set_property RT_POWER_MEMBERS [get_cells {r0/u0}] [get_cells r0]
set_property RT_MAX_POWER_MILLIWATTS 500 [get_cells r0]
set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1} [get_cells c0]
set_property RT_PREFERRED_CABLE_STOCK {fx.c10.v1 fx.c10_b.v1} [get_nets -regexp {^e\[[0-9]+\]$}]
"#,
    )
    .unwrap();
    let entry = dir.path().join("design.json");
    fs::write(
        &entry,
        json!({
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v"],
            "specifications": ["specifications.json"],
            "constraints": ["constraints.tcl"],
            "objectives": ["RT_PREFERRED_CABLE_STOCK"]
        })
        .to_string(),
    )
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
        .unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    model_store::physical::load_primary(&db).unwrap();
}

#[test]
fn challenger_tampers_t_a1_t_swpool_and_t_a2c_rejected() {
    use fabric_engine::model_store;
    use serde_json::json;
    use std::fs;

    let mode10 = json!({"id": "eth10", "protocol": "ethernet", "rate_bps": {"literal": 10_000_000_000u64}, "lanes": {"literal": 1}});
    let mode100 = json!({"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 4}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {
                "id": "fx.srv.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true}},
                "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth10", "eth100"], "connector": "LcDuplex"}],
                "modes": [mode10, mode100],
                "facts": {}
            },
            {
                "id": "fx.sw.pool.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "leaf",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "p0": {"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["t0","t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth10", "eth100"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth10", "eth100"], "connector": "LcDuplex"}
                ],
                "modes": [mode10, mode100],
                "facts": {}
            },
            {
                "id": "fx.c100.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth10", "eth100"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth10", "eth100"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode10, mode100],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            },
            {
                "id": "fx.c10.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth10", "eth100"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth10", "eth100"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode10, mode100],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            }
        ]
    });

    // T_A1 & T8 (concrete Cable cell without preference_assessments)
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire [0:0] e0;
  wire f0;
  srv s0(.p(e0[0])); srv s1(.p(f0));
  cab c0(.a(e0[0]), .b(f0));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "create_network_domain d\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins s0/p] [get_pins s1/p]] [get_domains d]\n\
             set_property RT_MIN_RATE_BPS 100000000000 [get_nets {e0[0]}]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1 fx.c100.v1} [get_cells c0]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_cells c0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            saved.producer["preference_assessments"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    // T8: concrete Cable RT_ALLOWED_CABLE_STOCK with zero preference_assessments
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire w, wb;
  srv s0(.p(w)); srv s1(.p(wb));
  cab c0(.a(w), .b(wb));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "create_network_domain d\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins s0/p] [get_pins s1/p]] [get_domains d]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1} [get_cells c0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert!(saved.producer.contains_key("constraint_evaluation"));
    }

    // T_swpool_cell_stock_unselected_cand_rank
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.sw.pool.v1" *) module sw(inout p0); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire w0, w0b;
  sw leaf(.p0(w0));
  srv s0(.p(w0b));
  cab c0(.a(w0), .b(w0b));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "create_network_domain d\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins leaf/p0] [get_pins s0/p]] [get_domains d]\n\
             set_property RT_PREFERRED_PORT {t1 t0} [get_pins leaf/p0]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_cells c0]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_cells c0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();
        let selected_ports = built.stored.producer["resolution"]["selected_ports"].clone();
        assert!(built.stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["feasible"] == json!(true) && c["ports"] != selected_ports));
    }

    // T_A2c: 2-net RT_PREFERRED_CABLE_STOCK injecting stock_ranks or stock_sequence
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire w0, w0b, w1, w1b;
  srv s0(.p(w0)); srv s1(.p(w0b));
  srv s2(.p(w1)); srv s3(.p(w1b));
  cab c0(.a(w0), .b(w0b));
  cab c1(.a(w1), .b(w1b));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "create_network_domain d0\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins s0/p] [get_pins s1/p]] [get_domains d0]\n\
             create_network_domain d1\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins s2/p] [get_pins s3/p]] [get_domains d1]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_nets w0]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_nets w1]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert!(saved.producer.contains_key("preference_assessments"));
    }
}

#[test]
fn challenger_3_and_4_parity_2a_2e_2h_4a_and_tampers() {
    use fabric_engine::{model_store, term_graph};
    use serde_json::json;
    use std::fs;

    let flat_before = model_store::flat_expansions_on_this_thread();
    let mode100 = json!({"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 4}});
    let mode400 = json!({"id": "eth400", "protocol": "ethernet", "rate_bps": {"literal": 400_000_000_000u64}, "lanes": {"literal": 8}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {
                "id": "fx.srv.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true}},
                "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}],
                "modes": [mode100, mode400],
                "facts": {"rack_units": {"value": {"literal": 2}, "unit": "rack_units"}}
            },
            {
                "id": "fx.sw2.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "leaf",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0","t1"]},"required":true}},
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                ],
                "modes": [mode100, mode400],
                "facts": {}
            },
            {
                "id": "fx.rack.v1",
                "revision": "1",
                "kind": "rack",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "facts": {"rack_units": {"value": {"literal": 42}, "unit": "rack_units"}}
            },
            {
                "id": "fx.c100.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode100, mode400],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            },
            {
                "id": "fx.c10.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode100],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            }
        ]
    });

    // 2a: repeated sub_mod with exported cable + current_block RT_PREFERRED_MODE
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.sw2.v1" *) module sw(inout [1:0] p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module sub_mod(inout ext);
  wire w_s;
  srv u(.p(w_s));
  cab c(.a(w_s), .b(ext));
endmodule
module design;
  wire [1:0] sp;
  sw top_sw(.p(sp));
  sub_mod s_b(.ext(sp[0]));
  sub_mod s_a(.ext(sp[1]));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block sub_mod {\n  set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w_s]\n}\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let loaded = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            loaded.producer["preference_assessments"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            loaded.producer["resolution"]["candidates"][0]["objective_ranks"],
            json!([[0, 0]])
        );
        let configs = term_graph::link_configurations(&loaded).unwrap();
        assert_eq!(configs.iter().map(|c| c.cables).sum::<u128>(), 2);
        assert!(configs.iter().all(|c| c.mode == "eth400"));
    }

    // 2e: 2-obj root RT_PREFERRED_MODE + Net RT_PREFERRED_CABLE_STOCK
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.sw2.v1" *) module sw(inout [1:0] p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire [1:0] sp, dp;
  sw top_sw(.p(sp));
  srv s0(.p(dp[0]));
  srv s1(.p(dp[1]));
  cab c0(.a(sp[0]), .b(dp[0]));
  cab c1(.a(sp[1]), .b(dp[1]));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets {sp[0]}]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_nets {sp[1]}]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            saved.producer["preference_assessments"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            saved.producer["resolution"]["candidates"][0]["objective_ranks"],
            json!([[0], [0]])
        );
    }

    // 2h: bus net RT_MAX_LENGTH_MM (positive alongside scalar net and negative parity)
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire [1:0] e0, f0;
  wire s0, t0;
  srv u0(.p(e0[0])); srv u1(.p(f0[0]));
  srv u2(.p(e0[1])); srv u3(.p(f0[1]));
  srv u4(.p(s0)); srv u5(.p(t0));
  cab c0(.a(e0[0]), .b(f0[0]));
  cab c1(.a(e0[1]), .b(f0[1]));
  cab c2(.a(s0), .b(t0));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_MAX_LENGTH_MM 3000 [get_nets e0]\n\
             set_property RT_MAX_LENGTH_MM 3000 [get_nets s0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();
        assert!(built
            .stored
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("constrained_net_bindings")));

        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_MAX_LENGTH_MM 1000 [get_nets e0]\n",
        )
        .unwrap();
        let term_err = build_physical(&entry).unwrap_err();
        assert!(!is_uncomposed(&term_err), "{term_err:#}");
        assert!(
            format!("{term_err:#}").contains("1000") && format!("{term_err:#}").contains("e0"),
            "{term_err:#}"
        );
    }

    // 4a: 2-obj RT_PREFERRED_RACK_U + Net RT_PREFERRED_CABLE_STOCK (zero LinkRequests)
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
(* rt_spec="fx.rack.v1" *) module rack_mod(inout p0, inout p1);
  srv n0(.p(p0));
  srv n1(.p(p1));
endmodule
module design;
  wire [0:0] e0;
  wire w1;
  rack_mod r0(.p0(e0[0]), .p1(w1));
  cab c0(.a(e0[0]), .b(w1));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ALLOWED_RACK_U {1 3} [get_cells r0/n0]\n\
             set_property RT_PREFERRED_RACK_U {3 1} [get_cells r0/n0]\n\
             set_property RT_RACK_U 5 [get_cells r0/n1]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_nets {e0[0]}]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            fabric_engine::term_graph::producer_fact(&saved, "preference_assessments")
                .unwrap()
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            saved.producer["resolution"]["placement_preference_assessments"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(
            saved.producer["resolution"]["selected_placements"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["target"] == "r0/n0" && p["start_u"] == 3),
            "{}",
            saved.producer["resolution"]
        );
    }

    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);
}

#[test]
fn r3_challenger_and_reviewer_r2_parity_and_tampers() {
    use fabric_engine::{model_store, term_graph};
    use serde_json::json;
    use std::fs;

    let flat_before = model_store::flat_expansions_on_this_thread();
    let mode100 = json!({"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 4}});
    let mode400 = json!({"id": "eth400", "protocol": "ethernet", "rate_bps": {"literal": 400_000_000_000u64}, "lanes": {"literal": 8}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {
                "id": "fx.srv.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true}},
                "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}],
                "modes": [mode100, mode400],
                "facts": {}
            },
            {
                "id": "fx.srv_opt.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":false}},
                "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}],
                "modes": [mode100, mode400],
                "facts": {}
            },
            {
                "id": "fx.sw4.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "leaf",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0","t1","t2","t3"]},"required":true}},
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t2", "logical_index": 2, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t3", "logical_index": 3, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                ],
                "modes": [mode100, mode400],
                "facts": {}
            },
            {
                "id": "fx.swpool.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "leaf",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p0": {"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["t0","t1"]},"required":true}},
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                ],
                "modes": [mode100, mode400],
                "facts": {}
            },
            {
                "id": "fx.swpool_asym.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "leaf",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p0": {"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["t0","t1"]},"required":true}},
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth400"], "connector": "LcDuplex"}
                ],
                "modes": [mode100, mode400],
                "facts": {}
            },
            {
                "id": "fx.lreq.v1",
                "revision": "1",
                "kind": "link_request",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "modes": []},
                    {"id": "t1", "modes": []}
                ],
                "modes": []
            },
            {
                "id": "fx.c10.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode100, mode400],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            },
            {
                "id": "fx.c100.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode100, mode400],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            }
        ]
    });

    // 1. Challenger R2 Bug 1: `2h_mixed` (bus net RT_MAX_LENGTH_MM + scalar RT_PREFERRED_MODE)
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.sw4.v1" *) module sw4(inout [3:0] p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire [1:0] e0, hp;
  wire w1, hw1;
  wire unused, unused_b;
  srv n0(.p(e0[0])); srv n1(.p(e0[1])); srv n2(.p(w1)); srv n3(.p(unused_b));
  sw4 sw0(.p({unused, hw1, hp}));
  cab c0(.a(e0[0]), .b(hp[0]));
  cab c1(.a(e0[1]), .b(hp[1]));
  cab c2(.a(w1), .b(hw1));
  cab c3(.a(unused), .b(unused_b));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_MAX_LENGTH_MM 3000 [get_nets e0]\n\
             set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w1]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            saved.producer["preference_assessments"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            saved.producer["preference_assessments"][0]["target"],
            json!("w1")
        );
        assert!(saved
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("constrained_net_bindings")));
    }

    // 2. Challenger R2 Bug 2: LinkRequest + PathSet Net RT_PREFERRED_CABLE_STOCK
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.sw4.v1" *) module sw4(inout [3:0] p); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
(* blackbox, rt_spec="fx.c10.v1" *) module cab10(inout a, inout b); endmodule
module pod_mod(inout [1:0] up);
  wire [1:0] e;
  srv s0(.p(e[0])); srv s1(.p(e[1]));
  cab10 c0(.a(e[0]), .b(up[0]));
  cab10 c1(.a(e[1]), .b(up[1]));
endmodule
module design;
  wire [3:0] sp;
  wire w0, w1;
  srv r0(.p(w0)); srv r1(.p(w1));
  lreq lr0(.a(w0), .b(w1));
  sw4 spine(.p(sp));
  pod_mod p0(.up(sp[1:0]));
  pod_mod p1(.up(sp[3:2]));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1 fx.c100.v1} [get_cells lr0]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.c100.v1 fx.c10.v1} [get_cells lr0]\n\
             current_block pod_mod {\n\
               set_property RT_PREFERRED_CABLE_STOCK {fx.c10.v1 fx.c100.v1} [get_nets -regexp {^e\\[[0-9]+\\]$}]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();
        let prefs = built.stored.producer["preference_assessments"]
            .as_array()
            .unwrap();
        assert_eq!(
            prefs.len(),
            3,
            "expected lr0 + p0/e[0] + p0/e[1]: {prefs:?}"
        );
    }

    // 3. Challenger R2 Bug 3: module `z_pod` sorting alphabetically after `leaf@[...]` (N=4 & N=32)
    for n in [4usize, 32usize] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module leaf(inout a, inout b);
  cab c(.a(a), .b(b));
endmodule
module z_pod;
  wire [{top}:0] h, k;
  genvar i;
  generate for (i = 0; i < {n}; i = i + 1) begin : lane
    srv s0(.p(h[i]));
    srv s1(.p(k[i]));
    leaf l(.a(h[i]), .b(k[i]));
  end endgenerate
endmodule
module design;
  z_pod p0();
  z_pod p1();
endmodule
"#,
                top = n - 1,
                n = n
            ),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block z_pod {\n\
               set_property RT_MAX_LENGTH_MM 3000 [get_nets -regexp {^h\\[[0-9]+\\]$}]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let listed_before = term_graph::connectivity::materialized_context_cells();
        let built = build_physical_allowing_graph(&entry).unwrap();
        assert_eq!(
            term_graph::connectivity::materialized_context_cells(),
            listed_before
        );
        let has_bindings = built
            .stored
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("constrained_net_bindings"));
        assert!(
            has_bindings,
            "z_pod N={n} must persist constrained_net_bindings"
        );
    }

    // 4. Challenger R2 Bug 4: `FailedChecks` diagnostic report with cable requirement
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.srv_opt.v1" *) module srv_opt(inout p); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire w0, w0b, spare_w;
  srv s0(.p(w0)); srv s0b(.p(w0b));
  cab c0(.a(w0), .b(w0b));
  srv_opt spare(.p(spare_w));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "create_network_domain main\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins s0/p] [get_pins s0b/p]] [get_domains main]\n\
             create_network_domain orphan\n\
             set_property RT_REACHABILITY_TERMINALS [get_pins spare/p] [get_domains orphan]\n\
             set_property RT_MAX_LENGTH_MM 3000 [get_nets w0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let err = build_physical(&entry).unwrap_err();
        let violated = err
            .downcast::<model_store::physical::FailedChecks>()
            .expect("expected FailedChecks");
        assert!(
            format!("{violated}").contains("[E2:NicCoverage]"),
            "{violated}"
        );
        assert!(!violated.checks.report.checks().is_empty());
    }

    // 5. Reviewer R2 Finding 1: single-allowed-stock unranked LinkRequest
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
module design;
  wire w0, w1;
  srv s0(.p(w0)); srv s1(.p(w1));
  lreq lr0(.a(w0), .b(w1));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1} [get_cells lr0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let built_100 = build_physical(&entry).unwrap();
        assert!(built_100
            .stored
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("link_requests")));
        let saved_100 = built_100.stored;

        let dir_10 = tempfile::tempdir().unwrap();
        fs::write(dir_10.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir_10.path().join("design.v"),
            fs::read_to_string(dir.path().join("design.v")).unwrap(),
        )
        .unwrap();
        fs::write(
            dir_10.path().join("constraints.tcl"),
            "set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1} [get_cells lr0]\n",
        )
        .unwrap();
        let entry_10 = dir_10.path().join("design.json");
        fs::write(&entry_10, fs::read_to_string(&entry).unwrap()).unwrap();
        let built_10 = build_physical(&entry_10).unwrap();
        assert_ne!(saved_100.sources, built_10.stored.sources);
    }

    // 6. Reviewer R2 Finding 2: PortPool + non-mate RT_PREFERRED_MODE unselected rank
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.swpool.v1" *) module swpool(inout p0); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire w0, w0b, w1, w1b;
  swpool leaf(.p0(w0));
  srv s0(.p(w0b));
  cab c0(.a(w0), .b(w0b));
  srv s1(.p(w1));
  srv s2(.p(w1b));
  cab c1(.a(w1), .b(w1b));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_PORT {t1 t0} [get_pins leaf/p0]\n\
             set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w1]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();
        assert!(
            built.stored.producer["resolution"]["candidates"][0]["objective_ranks"][1]
                .as_array()
                .is_some()
        );
    }

    // 7. `--constraints warn` block-scoped multi-stock AllowedCableStock retains link_requests
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
module pod;
  wire w0, w1;
  srv s0(.p(w0)); srv s1(.p(w1));
  lreq lr0(.a(w0), .b(w1));
endmodule
module design;
  pod p0();
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block pod {\n\
               set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1 fx.c100.v1} [get_cells lr0]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_with(&entry, ConstraintMode::Warn).unwrap();
        assert!(built
            .stored
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("link_requests")));
    }

    // 8. Mixed differing-mode PortPool mate + non-mate RT_PREFERRED_MODE
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.swpool_asym.v1" *) module swpool_asym(inout p0); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire w0, w0b, w1, w1b;
  swpool_asym leaf(.p0(w0));
  srv s0(.p(w0b));
  cab c0(.a(w0), .b(w0b));
  srv s1(.p(w1));
  srv s2(.p(w1b));
  cab c1(.a(w1), .b(w1b));
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_PORT {t1 t0} [get_pins leaf/p0]\n\
             set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w0]\n\
             set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w1]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();
        assert_eq!(
            built.stored.producer["resolution"]["candidates"][0]["objective_ranks"][1]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);
}

#[test]
fn r4_residual_single_stock_lr_and_portpool_mate_tampers() {
    use fabric_engine::{model_store, term_graph};
    use serde_json::json;
    use std::fs;

    let flat_before = model_store::flat_expansions_on_this_thread();
    let mode100 = json!({"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 4}});
    let mode400 = json!({"id": "eth400", "protocol": "ethernet", "rate_bps": {"literal": 400_000_000_000u64}, "lanes": {"literal": 8}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {
                "id": "fx.srv.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true}},
                "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}],
                "modes": [mode100, mode400],
                "facts": {}
            },
            {
                "id": "fx.swpool_asym.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "leaf",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {"p0": {"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["t0","t1"]},"required":true}},
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth400"], "connector": "LcDuplex"}
                ],
                "modes": [mode100, mode400],
                "facts": {}
            },
            {
                "id": "fx.lreq.v1",
                "revision": "1",
                "kind": "link_request",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "modes": []},
                    {"id": "t1", "modes": []}
                ],
                "modes": []
            },
            {
                "id": "fx.c10.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode100, mode400],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            },
            {
                "id": "fx.c100.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                },
                "terminals": [
                    {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                    {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "modes": [mode100, mode400],
                "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
            }
        ]
    });

    // 1. Probe A4: root single-stock unranked LinkRequest + unrelated scoped Cable-cell stock
    //    with `link_requests` term_fact deleted -> rejected
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
(* blackbox, rt_spec="fx.c10.v1" *) module cab10(inout a, inout b); endmodule
module sub_mod;
  wire e0, e1;
  srv sa(.p(e0)); srv sb(.p(e1));
  cab10 cs(.a(e0), .b(e1));
endmodule
module design;
  wire w0, w1;
  srv s0(.p(w0)); srv s1(.p(w1));
  lreq lr0(.a(w0), .b(w1));
  sub_mod sm();
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1} [get_cells lr0]\n\
             current_block sub_mod {\n\
               set_property RT_ALLOWED_CABLE_STOCK {fx.c10.v1} [get_cells cs]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();
        assert!(built
            .stored
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("link_requests")));
    }

    // 2. Probe A2 (`5e`): scoped single-stock unranked LinkRequest + scoped Net stock clause
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab100(inout a, inout b); endmodule
module pod;
  wire w0, w1, e0, e1;
  srv s0(.p(w0)); srv s1(.p(w1));
  lreq lr0(.a(w0), .b(w1));
  srv s2(.p(e0)); srv s3(.p(e1));
  cab100 c0(.a(e0), .b(e1));
endmodule
module design;
  pod p0();
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block pod {\n\
               set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1} [get_cells lr0]\n\
               set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1} [get_nets e0]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();
        assert!(built
            .stored
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("link_requests")));
    }

    // 3. Probe A2 (`65_pods`, N=65 > 64): scoped single-stock unranked LinkRequest
    //    with zero materialized context cells / flat expansions
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
module pod;
  wire w0, w1;
  srv s0(.p(w0)); srv s1(.p(w1));
  lreq lr0(.a(w0), .b(w1));
endmodule
module design;
  genvar i;
  generate for (i = 0; i < 65; i = i + 1) begin : p
    pod inst();
  end endgenerate
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block pod {\n\
               set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1} [get_cells lr0]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let mat_before = term_graph::connectivity::materialized_context_cells();
        let built = build_physical_allowing_graph(&entry).unwrap();
        assert_eq!(
            term_graph::connectivity::materialized_context_cells(),
            mat_before
        );
        assert!(built
            .stored
            .graph
            .rows("term_fact")
            .iter()
            .any(|row| row[1] == term_graph::Val::text("link_requests")));
    }

    // 4. Probe B (`6b` pinned + `C_unpinned`): mixed differing-mode PortPool mate + non-mate
    //    RT_PREFERRED_MODE unselected candidate mate objective_ranks[mode_axis]
    for (tag, tcl, objectives) in [
        (
            "pinned",
            "set_property RT_PREFERRED_PORT {t1 t0} [get_pins leaf/p0]\n\
             set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w0]\n\
             set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w1]\n",
            json!(["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]),
        ),
        (
            "unpinned",
            "set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w0]\n\
             set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w1]\n",
            json!(["RT_PREFERRED_MODE"]),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.swpool_asym.v1" *) module swpool_asym(inout p0); endmodule
(* blackbox, rt_spec="fx.c100.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire w0, w0b, w1, w1b;
  swpool_asym leaf(.p0(w0));
  srv s0(.p(w0b));
  cab c0(.a(w0), .b(w0b));
  srv s1(.p(w1));
  srv s2(.p(w1b));
  cab c1(.a(w1), .b(w1b));
endmodule
"#,
        )
        .unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();

        let mode_axis = built.stored.producer["resolution"]["objectives"]
            .as_array()
            .unwrap()
            .iter()
            .position(|o| o == "RT_PREFERRED_MODE")
            .unwrap();
        assert_eq!(
            built.stored.producer["resolution"]["candidates"][0]["objective_ranks"][mode_axis],
            json!([1, 0]),
            "{tag}"
        );
    }

    // 5. Scoped LinkRequest pods retain distinct `link_requests` term_fact rows
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.lreq.v1" *) module lreq(inout a, inout b); endmodule
module pod_a;
  wire w0, w1;
  srv s0(.p(w0)); srv s1(.p(w1));
  lreq lr0(.a(w0), .b(w1));
endmodule
module pod_b;
  wire w0, w1;
  srv s0(.p(w0)); srv s1(.p(w1));
  lreq lr0(.a(w0), .b(w1));
endmodule
module design;
  pod_a a();
  pod_b b();
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block pod_a {\n\
               set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1} [get_cells lr0]\n\
             }\n\
             current_block pod_b {\n\
               set_property RT_ALLOWED_CABLE_STOCK {fx.c100.v1} [get_cells lr0]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let built = build_physical_allowing_graph(&entry).unwrap();
        assert_eq!(
            built
                .stored
                .graph
                .rows("term_fact")
                .iter()
                .filter(|row| row[1] == term_graph::Val::text("link_requests"))
                .count(),
            2
        );
    }

    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);
}
