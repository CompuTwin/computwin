//! RT-ARCH-1009 step 4: a design whose script queries the whole design from the root scope
//! (`get_cells -regexp` outside `current_block`) builds as terms, and the term model equals the one
//! the flat constraint set gives.
//!
//! The design is the RISC-V hall of `examples/designs/riscv-hall` at its developer tuple (two rows,
//! one leaf, one spine, two trays). Three term models are built and compared:
//!
//! 1. the flat constraint set, projected per term (`with_constraints`): the oracle;
//! 2. the root-scope script as the scoped evaluator reads it, every query exact (`foreach` over
//!    the cells a pattern selects gives one clause per cell);
//! 3. the same script with the `RT_ROW` clauses of each row's compute racks written once on the
//!    set of those racks (`set_property RT_ROW $row [get_cells -regexp ...]`): a clause on a set,
//!    cut by its structure down the block tree.
use crate::corpus_checks::{resolved_choices, root};
use fabric_engine::build::{
    constraints::{render_chain, Whole},
    scoped, term_lower_with_report, BuildCx,
};
use fabric_model::normalized::Model;
use fabric_verilog::{
    constraints::{ConstraintProperty, ConstraintSet},
    elaborate::Elaborator,
    project::Project,
};
use std::{collections::BTreeMap, fs, path::PathBuf, time::Duration};

fn elaborator() -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
}

/// The hall copied three levels below a temporary directory that links the repository's
/// `libraries` and the sibling design its manifest names, at the developer tuple, with the
/// root-scope test fixture edited by `edit`. The example now uses block-scoped constraints.
fn stage(edit: impl Fn(String) -> String) -> (tempfile::TempDir, PathBuf) {
    let base = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(root().join("libraries"), base.path().join("libraries")).unwrap();
    std::fs::create_dir_all(base.path().join("a/b")).unwrap();
    std::os::unix::fs::symlink(
        root().join("examples/designs/riscv-datacenter"),
        base.path().join("a/b/riscv-datacenter"),
    )
    .unwrap();
    let dir = base.path().join("a/b/design");
    fs::create_dir_all(&dir).unwrap();
    let original = root().join("examples/designs/riscv-hall");
    for entry in fs::read_dir(&original).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
        }
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({
        "ROWS": 2, "LEAVES": 1, "SPINES": 1, "TRAYS": 2, "BOARDS": 2, "CHIPS": 1
    });
    fs::write(dir.join("design.json"), manifest.to_string()).unwrap();
    let script =
        include_str!("../../../../tests/fixtures/verilog/riscv-hall-root-queries/constraints.tcl");
    fs::write(dir.join("constraints.tcl"), edit(script.to_owned())).unwrap();
    let design = dir.join("design.v");
    (base, design)
}

/// What a build reads of the flat constraint evaluation and selected placements of a design.
struct Flat {
    parameters: BTreeMap<String, fabric_verilog::project::ParameterValue>,
    selected_placements: Vec<fabric_engine::verilog_placement_choice::PlacementChoice>,
    constraints: ConstraintSet,
}

/// The term model of the script as the scoped evaluator reads it, and how many of its clauses
/// name a set. The placement choices are those of the flat construction `flat`.
fn by_script(design: &PathBuf, flat: &Flat) -> (Model, usize) {
    let project = Project::load(design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let choices = resolved_choices(&project, &flat.parameters).unwrap();
    let blocks = elaborator().elaborate_blocks(&project, &choices).unwrap();
    let evaluated = scoped::evaluate(&project, &blocks).unwrap();
    assert_eq!(evaluated.bodies, 0, "the fixture exercises root scope");
    let sets = evaluated.scoped.iter().filter(|c| c.has_set()).count();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_placement_choices(&flat.selected_placements)
        .with_scoped(&evaluated);

    // Physical Row ownership can already include a directly placed rack.
    // Check the authored targets as well as the effective normalized model.
    let named_rows = |constraints: &ConstraintSet| {
        constraints
            .obligations
            .iter()
            .filter(|clause| clause.property == ConstraintProperty::Row)
            .map(|clause| (clause.target.clone(), clause.value.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let expected = named_rows(&flat.constraints);
    assert!(!expected.is_empty());
    let mut actual = named_rows(&evaluated.root);
    if sets != 0 {
        let selected = cx.get::<scoped::ScopedSets>(Whole).unwrap();
        let arena = selected.arena();
        for (clause, held) in evaluated.scoped.iter().zip(&selected.clauses) {
            assert_eq!(clause.obligation.property, ConstraintProperty::Row);
            let mut members = Vec::new();
            arena.members(&held.target.as_ref().unwrap().digest, &mut members);
            for (chain, pin) in members {
                assert!(pin.is_none());
                let old = actual.insert(
                    render_chain(cx.ids(), &chain),
                    clause.obligation.value.clone(),
                );
                assert!(old.is_none(), "a rack is assigned twice");
            }
        }
    }
    assert_eq!(actual, expected, "the exact root RT_ROW targets must agree");
    (term_lower_with_report(&cx).unwrap().0, sets)
}

/// The term model from the flat constraint set of the design.
fn by_flat(design: &PathBuf) -> (Model, Flat) {
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        design,
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let parameters: BTreeMap<String, fabric_verilog::project::ParameterValue> =
        serde_json::from_value(stored.producer["resolution"]["selected"].clone())
            .unwrap_or_default();
    let selected_placements: Vec<fabric_engine::verilog_placement_choice::PlacementChoice> =
        serde_json::from_value(stored.producer["resolution"]["selected_placements"].clone())
            .unwrap_or_default();
    let project = Project::load(design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let choices = resolved_choices(&project, &parameters).unwrap();
    let blocks = elaborator().elaborate_blocks(&project, &choices).unwrap();
    let expanded = fabric_verilog::elaborate::ElaboratedDesign {
        top: blocks.top.clone(),
        modules: blocks.modules.clone(),
        declarations: blocks.declarations.clone(),
        instances: blocks.tree.expand(10_000_000).unwrap(),
        evidence: blocks.evidence.clone(),
        terms: None,
    };
    let constraints =
        fabric_engine::verilog_constraints::prepare(&project, &expanded, &BTreeMap::new()).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_placement_choices(&selected_placements)
        .with_constraints(&constraints);
    (
        term_lower_with_report(&cx).unwrap().0,
        Flat {
            parameters,
            selected_placements,
            constraints,
        },
    )
}

/// The model without the file paths of the cells' origins, which name the staging directory, and
/// without the text of the facts of its contexts: a clause on a set and the clauses on each of its
/// racks are one context with different fact texts (a set is written as its canonical structure),
/// the contexts, their edges and their weights are what must be equal.
fn without_paths(mut model: Model) -> Model {
    for cells in model.cells.values_mut() {
        for cell in cells {
            cell.source.clear();
        }
    }
    for variants in &mut model.contexts.terms {
        for variant in variants {
            variant.fact_texts.clear();
            variant.key.facts.clear();
        }
    }
    model
}

/// The first part of two models that differs, worded.
fn difference(a: &Model, b: &Model) -> String {
    if a.terms != b.terms {
        return format!("terms: {:?} against {:?}", a.terms, b.terms);
    }
    if a.placement_counts != b.placement_counts {
        return "placement_counts".into();
    }
    if a.variant_contexts != b.variant_contexts || a.contexts != b.contexts {
        return format!(
            "variant_contexts: {:?} against {:?}",
            a.variant_contexts, b.variant_contexts
        );
    }
    if a.context_overrides != b.context_overrides {
        return format!(
            "context_overrides: {:?} against {:?}",
            a.context_overrides, b.context_overrides
        );
    }
    for (key, value) in &a.rows {
        if b.rows.get(key) != Some(value) {
            return format!("row {key:?}: {value} against {:?}", b.rows.get(key));
        }
    }
    for key in b.rows.keys() {
        if !a.rows.contains_key(key) {
            return format!("row {key:?} only in the second");
        }
    }
    for (name, same) in [
        ("cells", a.cells == b.cells),
        ("root_facts", a.root_facts == b.root_facts),
        ("present", a.present == b.present),
        ("orders", a.orders == b.orders),
        ("ranks", a.ranks == b.ranks),
        ("placements", a.placements == b.placements),
        ("root", a.root == b.root),
    ] {
        if !same {
            return name.into();
        }
    }
    "another field".into()
}

#[test]
fn a_root_scope_script_builds_as_terms_equal_to_the_flat_constraint_set() {
    let (_keep, design) = stage(|script| script);
    let (flat, built) = by_flat(&design);
    let (scripted, sets) = by_script(&design, &built);
    assert_eq!(sets, 0, "the script names no set: every query is exact");
    assert!(
        flat == scripted,
        "the root-scope script builds another term model than the flat constraint set: {}",
        difference(&flat, &scripted)
    );
}

#[test]
fn a_clause_on_a_set_of_racks_builds_the_model_of_the_clauses_on_each_rack() {
    // The RT_ROW of each row's compute racks, once, on the set of those racks.
    let (_keep, original) = stage(|script| script);
    let (flat, built) = by_flat(&original);
    let (_keep, mutated) = stage(|script| {
        let inside = "        set_property RT_ROW $row $rack\n        set_property RT_POSITION_MM [list [expr {$k*800}]";
        assert!(
            script.contains(inside),
            "the script no longer holds the rack loop"
        );
        let script = script.replacen(
            inside,
            "        set_property RT_POSITION_MM [list [expr {$k*800}]",
            1,
        );
        let before = "    set k 0\n    foreach rack";
        assert!(
            script.contains(before),
            "the script no longer holds the rack loop"
        );
        script.replacen(
            before,
            "    set_property RT_ROW $row [get_cells -regexp [format {^DC/hall/rows\\[%d\\]/row/racks\\[[0-9]+\\]/p[12][12]/rack$} $r]]\n    set k 0\n    foreach rack",
            1,
        )
    });
    let (scripted, sets) = by_script(&mutated, &built);
    let (flat, scripted) = (without_paths(flat), without_paths(scripted));
    assert_eq!(sets, 2, "one set clause for each of the two rows");
    assert!(
        flat == scripted,
        "the clause on a set builds another term model than the clauses on each rack: {}",
        difference(&flat, &scripted)
    );
}
