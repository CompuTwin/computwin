//! RT-ARCH-1009 step 4: the `Set` form of a scoped obligation in the term track, with no Tcl.
//!
//! The scoped clauses of the 2GW fixture that several cells of one block share (same property,
//! same value) are rewritten as one clause on a set of those cells (a `SetRef` whose pattern
//! alternates their relative names). The model the term track builds from the set form must equal
//! the model it builds from the name list, on a tree of 2x2 and of 40x14 racks, and the nodes of
//! the sets must not depend on the placement count.
use crate::corpus_checks::root;
use fabric_engine::build::{scoped, term_lower, BuildCx};
use fabric_verilog::{
    constraints::{ClauseTarget, Evaluated, ObjectKind, ScopedObligation, SetMode, SetRef},
    constraints_paths::{Kind, PathSets},
    constraints_pattern::Pattern,
    elaborate::{BlockDesign, Elaborator},
    project::Project,
};
use std::{collections::BTreeMap, fs, time::Duration};

fn stage(rows: usize, racks: usize) -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "components.v", "specifications.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    // One more clause per row of a hall, all with the same value: the cells that share a clause
    // of the script, which the set form states once.
    let script = fs::read_to_string(source.join("constraints.tcl")).unwrap();
    let from = "        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]\n";
    assert!(
        script.contains(from),
        "the fixture no longer holds the row positions"
    );
    let script = script.replacen(
        from,
        &format!("{from}        set_property RT_ROTATION_DEG 0 [get_cells [format {{rows[%d]/row}} $r]]\n"),
        1,
    );
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({"HALLS":1,"FLOORS":1,
        "SPINE_HALLS":1,"ROWS_PER_HALL":rows,"RACKS_PER_ROW":racks,
        "FLOOR_SCOPE":0,"SPINE_FACES":128});
    manifest["resource_budgets"] = serde_json::json!({
        "constraint_seconds": 1800,
        "constraint_commands": 50000000,
        "constraint_memory_bytes": 34359738368u64
    });
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

fn escape(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if !(c.is_ascii_alphanumeric() || c == '_' || c == '/') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The same clauses with every group of two or more cells that share (term, property, value)
/// written as one clause on a set. Returns the clauses and how many sets were made.
fn as_sets(evaluated: &Evaluated, blocks: &BlockDesign) -> (Evaluated, usize) {
    as_sets_where(evaluated, blocks, &|property| {
        matches!(
            property,
            "RT_RACK_U" | "RT_ROW" | "RT_PLACEMENT" | "RT_NO_CONNECT" | "RT_ROTATION_DEG"
        )
    })
}

/// [`as_sets`] for the properties `accept` names.
fn as_sets_where(
    evaluated: &Evaluated,
    blocks: &BlockDesign,
    accept: &dyn Fn(&str) -> bool,
) -> (Evaluated, usize) {
    let inventory = scoped::block_inventory(blocks).unwrap();
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, clause) in evaluated.scoped.iter().enumerate() {
        let o = &clause.obligation;
        if o.kind == ObjectKind::Cell
            && o.target.name().is_some_and(|n| !n.is_empty())
            && accept(o.property.name())
        {
            let key = format!(
                "{}|{}|{}",
                clause.term,
                o.property.name(),
                serde_json::to_string(&o.value).unwrap()
            );
            groups.entry(key).or_default().push(i);
        }
    }
    let mut out = evaluated.clone();
    out.scoped.clear();
    let mut made = 0;
    let mut done = vec![false; evaluated.scoped.len()];
    for (i, clause) in evaluated.scoped.iter().enumerate() {
        if done[i] {
            continue;
        }
        let group = groups
            .values()
            .find(|g| g.len() >= 2 && g.contains(&i))
            .cloned();
        let Some(group) = group else {
            out.scoped.push(clause.clone());
            continue;
        };
        let pattern = format!(
            "^({})$",
            group
                .iter()
                .map(|g| escape(evaluated.scoped[*g].obligation.target.name().unwrap()))
                .collect::<Vec<_>>()
                .join("|")
        );
        let mut sets = PathSets::of_kind_at(
            &inventory,
            clause.term,
            Pattern::regexp(&pattern).unwrap(),
            Kind::Cell,
            1_000_000,
        )
        .unwrap();
        let set = SetRef {
            kind: ObjectKind::Cell,
            digest: sets.digest(),
            mode: SetMode::Regexp,
            pattern,
            scope: clause.term,
        };
        let mut obligation = clause.obligation.clone();
        obligation.target = ClauseTarget::Set(set);
        for g in &group {
            done[*g] = true;
            for origin in &evaluated.scoped[*g].obligation.origins {
                if !obligation.origins.contains(origin) {
                    obligation.origins.push(origin.clone());
                }
            }
        }
        out.scoped.push(ScopedObligation {
            term: clause.term,
            obligation,
            value_sets: Vec::new(),
        });
        made += 1;
    }
    (out, made)
}

struct Built {
    sets_made: usize,
    sets_nodes: usize,
    by_names: fabric_model::normalized::Model,
    by_sets: fabric_model::normalized::Model,
}

fn build(rows: usize, racks: usize) -> Built {
    let dir = stage(rows, racks);
    let project = Project::load(&dir.path().join("design.v")).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let names = scoped::evaluate(&project, &blocks).unwrap();
    let (sets, sets_made) = as_sets(&names, &blocks);
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&names);
    let by_names = term_lower(&cx).unwrap();
    let cx = BuildCx::new(&blocks, &registry).unwrap().with_scoped(&sets);
    let by_sets = term_lower(&cx).unwrap();
    let all = cx
        .get::<scoped::ScopedSets>(fabric_engine::build::constraints::Whole)
        .unwrap();
    let sets_nodes = all.arena().len();
    Built {
        sets_made,
        sets_nodes,
        by_names,
        by_sets,
    }
}

#[test]
fn the_set_form_builds_the_model_of_the_name_list_at_two_sizes() {
    let small = build(2, 2);
    let large = build(40, 14);
    for (label, built) in [("2x2", &small), ("40x14", &large)] {
        assert!(built.sets_made > 0, "{label}: no clause shares a value");
        assert!(
            built.by_names == built.by_sets,
            "{label}: the set form builds another model than the name list"
        );
    }
    assert_eq!(
        small.sets_made, large.sets_made,
        "the sets of the script do not depend on the placement count"
    );
    assert_eq!(
        small.sets_nodes, large.sets_nodes,
        "the nodes of the sets do not depend on the placement count"
    );
}

/// The outcome of the term track on a script: the model, or the error that stopped the build or
/// its ladder of checks.
fn outcome(
    project: &Project,
    blocks: &BlockDesign,
    registry: &fabric_verilog::specification::SpecificationRegistry,
    evaluated: &Evaluated,
) -> Result<fabric_model::normalized::Model, String> {
    let cx = BuildCx::new(blocks, registry)
        .map_err(|e| format!("{e:#}"))?
        .with_scoped(evaluated);
    let (model, _, _) =
        fabric_engine::build::term_lower_with_report(&cx).map_err(|e| format!("{e:#}"))?;
    fabric_engine::build::uncomposed::checks(
        &cx,
        project,
        evaluated,
        &model,
        blocks.tree.flat_instances(),
        fabric_model::optical::ConstraintMode::Strict,
    )
    .map_err(|e| format!("{e:#}"))?;
    Ok(model)
}

/// Every property a clause of the script authors, on a set where two or more cells share the
/// clause: the term track builds the model of the name list, or fails with an error that names the
/// property and "set target". A clause on a set is never silently dropped.
#[test]
fn every_property_on_a_set_equals_the_name_list_or_fails_loudly() {
    let dir = stage(2, 2);
    let project = Project::load(&dir.path().join("design.v")).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let names = scoped::evaluate(&project, &blocks).unwrap();
    let properties: std::collections::BTreeSet<&str> = names
        .scoped
        .iter()
        .map(|c| c.obligation.property.name())
        .collect();
    let by_names = outcome(&project, &blocks, &registry, &names);
    let mut table = Vec::new();
    for property in properties {
        let (sets, made) = as_sets_where(&names, &blocks, &|p| p == property);
        if made == 0 {
            table.push(format!("{property}: no two cells share a clause"));
            continue;
        }
        let by_sets = outcome(&project, &blocks, &registry, &sets);
        let verdict = match (&by_names, &by_sets) {
            (Ok(a), Ok(b)) if a == b => "equal to the name list".to_owned(),
            (Err(a), Err(b)) if a == b => "the same error".to_owned(),
            (_, Err(error)) if error.contains("set target") && error.contains(property) => {
                "fails loudly".to_owned()
            }
            (a, b) => panic!(
                "{property} on a set neither equals the name list nor fails loudly: names {:?}, sets {:?}",
                a.as_ref().map(|_| "a model"),
                b.as_ref().map(|_| "a model").map_err(|e| e.clone())
            ),
        };
        table.push(format!("{property}: {verdict} ({made} sets)"));
    }
    eprintln!("{}", table.join("\n"));
    assert!(
        table.iter().filter(|t| t.contains("sets)")).count() >= 2,
        "{table:?}"
    );
}
