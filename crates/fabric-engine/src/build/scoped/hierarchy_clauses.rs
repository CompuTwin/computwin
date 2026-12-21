//! Original authoring identities for hierarchy decisions, once per declaring term.
use super::{evaluation_capture::Capture, singleton_selector};
use crate::build::BuildCx;
use crate::model_store::StoredModel;
use crate::term_graph::{TermGraphs, Val};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{absolutize_str, join, Model, Table, TermKey};
use fabric_verilog::constraints::{
    BlockInventory, BlockTermObjects, ClauseTarget, ConstraintObligation, ConstraintProperty,
    ConstraintSet, ConstraintValue, Evaluated, ObjectKind, ScopedClause, SetRef,
};
use fabric_verilog::constraints_paths::{Kind, PathSets};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const FACT: &str = "authored_hierarchy_clauses";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    /// First source clause controls effective scope when equal singleton values overlap.
    order: usize,
    clause: ConstraintObligation,
}

fn relevant(property: ConstraintProperty) -> bool {
    matches!(
        property,
        ConstraintProperty::SiblingOrder | ConstraintProperty::Row
    )
}

pub(crate) fn write(
    cx: &BuildCx<'_>,
    evaluated: &Evaluated,
    model: &Model,
    graph: &mut TermGraphs,
) -> Result<()> {
    let root = cx.ids().root();
    let mut classes = BTreeMap::<_, Vec<Entry>>::new();
    for (order, clause) in evaluated.root.obligations.iter().enumerate() {
        if relevant(clause.property) {
            classes.entry(root).or_default().push(Entry {
                order,
                clause: clause.clone(),
            });
        }
    }
    for (index, scoped) in evaluated.scoped.iter().enumerate() {
        let mut clause = scoped.obligation.clone();
        if !relevant(clause.property) {
            continue;
        }
        // Preserve the producer's supported set clauses even when this disclosure cannot
        // represent a multi-target selector. No partial provenance fact is written.
        let Ok(target) = singleton_selector(cx, index, scoped) else {
            return Ok(());
        };
        clause.scope = clause.target.name().is_some().then(String::new);
        clause.target = ClauseTarget::Name(target);
        classes
            .entry(TermKey(scoped.term))
            .or_default()
            .push(Entry {
                order: evaluated.root.obligations.len() + index,
                clause: clause.as_obligation()?,
            });
    }
    // A physical typed Row can have identical saved geometry with implicit and explicit
    // RT_ROW. Mark a completed empty scan only when those historical shapes are ambiguous.
    if classes.is_empty()
        && model
            .rows
            .iter()
            .any(|(key, row)| key.table == Table::GraphHierarchy && row["kind"] == "row")
    {
        graph.set_term_fact(i64::from(root.0), FACT, "[]".into());
    }
    for (term, entries) in classes {
        graph.set_term_fact(
            i64::from(term.0),
            FACT,
            crate::model_store::json_text(&serde_json::to_value(entries)?)?,
        );
    }
    Ok(())
}

/// Source-order keys and declaring definitions, before any placement is visited.
pub(crate) type Classes = BTreeMap<usize, (TermKey, ConstraintObligation)>;

pub(crate) fn has_receipt(stored: &StoredModel) -> bool {
    stored
        .graph
        .rows("term_fact")
        .iter()
        .any(|row| matches!(&row[1], Val::Text(name) if name == FACT))
}

pub(crate) fn has_captured_clauses(stored: &StoredModel) -> bool {
    Capture::has_hierarchy_authoring(stored)
}

pub(crate) fn classes(stored: &StoredModel) -> Result<Option<Classes>> {
    let model = &stored.model;
    let mut ordered = BTreeMap::new();
    let mut completed_empty = false;
    for row in stored.graph.rows("term_fact") {
        let [Val::Int(term), Val::Text(name), Val::Text(text)] = row.as_slice() else {
            continue;
        };
        if name != FACT {
            continue;
        }
        let term = TermKey(u32::try_from(*term)?);
        let entries: Vec<Entry> = serde_json::from_str(text)?;
        if entries.is_empty() {
            ensure!(
                term == model.root && !completed_empty,
                "empty saved hierarchy authoring class must be the root receipt"
            );
            completed_empty = true;
        }
        for entry in entries {
            let valid_scope = match entry.clause.scope.as_deref() {
                None => term == model.root,
                Some(scope) => scope.is_empty(),
            };
            ensure!(
                valid_scope
                    && relevant(entry.clause.property)
                    && entry.clause.kind == ObjectKind::Cell,
                "invalid saved hierarchy authoring class"
            );
            ensure!(
                ordered.insert(entry.order, (term, entry.clause)).is_none(),
                "repeated saved hierarchy source order"
            );
        }
    }
    ensure!(
        !completed_empty || ordered.is_empty(),
        "empty saved hierarchy authoring receipt conflicts with retained clauses"
    );
    if ordered.is_empty() && !completed_empty {
        return recover_captured_clauses(stored);
    }
    Ok(Some(ordered))
}

/// Recover the original hierarchy decisions from the evaluated Tcl. Named
/// targets already identify their placements. A selector also needs the saved
/// cell inventory and the rack rows it selected.
fn recover_captured_clauses(stored: &StoredModel) -> Result<Option<Classes>> {
    if !has_captured_clauses(stored) {
        return Ok(None);
    }
    let capture =
        Capture::read(stored)?.context("saved hierarchy clauses have no evaluated Tcl")?;
    let model = &stored.model;
    let mut cells = None;
    let mut output = Vec::new();
    for (term, clause, selector) in capture.hierarchy_clauses(model)? {
        let Some(selector) = selector else {
            output.push((term, clause));
            continue;
        };
        ensure!(
            term == model.root
                && clause.scope.is_none()
                && selector.scope == term.0
                && selector.kind == ObjectKind::Cell
                && clause.kind == ObjectKind::Cell,
            "saved hierarchy selector does not name the root cell scope"
        );
        if cells.is_none() {
            cells = Some(cell_inventory(model)?);
        }
        let targets = selected_racks(model, cells.as_ref().unwrap(), &clause, selector)?;
        output.extend(targets.into_iter().map(|target| {
            let mut clause = clause.clone();
            clause.target = target;
            (term, clause)
        }));
    }
    Ok(Some(output.into_iter().enumerate().collect()))
}

fn cell_inventory(model: &Model) -> Result<BlockInventory> {
    let mut terms = Vec::new();
    for (&term, definition) in model.terms.iter().filter(|(_, t)| t.variant_of.is_none()) {
        ensure!(
            term.0 as usize == terms.len(),
            "saved selector has noncanonical term numbering"
        );
        terms.push(BlockTermObjects {
            label: definition.label.clone(),
            module: String::new(),
            cells: model
                .cells_of(term)
                .iter()
                .map(|cell| (cell.name.clone(), Some(cell.child.0)))
                .collect(),
            pins: Vec::new(),
            nets: Vec::new(),
            ports: Vec::new(),
        });
    }
    Ok(BlockInventory {
        terms,
        declared: Vec::new(),
        top: model.root.0,
    })
}

/// Compare the complete selector census with the matching rows of one fixed Row owner. This
/// walks the selector DAG and that owner's existing rows, not placements of repeated terms.
fn selected_racks(
    model: &Model,
    inventory: &BlockInventory,
    clause: &ConstraintObligation,
    selector: &SetRef,
) -> Result<BTreeSet<String>> {
    let ConstraintValue::CellReferences { cells } = &clause.value else {
        anyhow::bail!("saved RT_ROW selector does not name one Row")
    };
    let [row] = cells.as_slice() else {
        anyhow::bail!("saved RT_ROW selector does not name one Row")
    };
    ensure!(
        clause.property == ConstraintProperty::Row && !row.is_empty(),
        "unsupported saved hierarchy selector"
    );
    let mut selected = PathSets::of_kind_at(
        inventory,
        selector.scope,
        selector.compile()?,
        Kind::Cell,
        0,
    )?;
    ensure!(
        selected.digest() == selector.digest,
        "saved RT_ROW selector digest differs from the stored cell hierarchy"
    );
    let count = selected.len();
    let chain = model
        .chain_of_path(row)
        .with_context(|| format!("saved RT_ROW scope {row} is absent"))?;
    let mut owner = String::new();
    let mut term = model.root;
    let mut typed_row = false;
    for step in chain.iter().map(Some).chain(std::iter::once(None)) {
        let rows_term = model.variant_term_at(&owner).unwrap_or(term);
        typed_row |= model
            .rows_of(rows_term, Table::GraphHierarchy)
            .any(|(_, value)| {
                value["kind"] == "row"
                    && value["path"]
                        .as_str()
                        .is_some_and(|path| absolutize_str(path, &owner) == *row)
            });
        if let Some(&cell) = step {
            let child = &model.cells_of(term)[cell as usize];
            term = child.child;
            owner = join(&owner, &child.name);
        }
    }
    ensure!(
        typed_row && owner == *row,
        "saved RT_ROW scope {row} has no typed Row identity"
    );
    let rows_term = model.variant_term_at(row).unwrap_or(term);
    ensure!(
        !model
            .context_overrides
            .iter()
            .any(|change| change.term == rows_term
                && change.table == Table::Racks
                && matches!(change.pointer.as_str(), "/row" | "/id"))
            && !model
                .placement_overrides
                .iter()
                .any(|change| change.placement == *row
                    && change.table == Table::Racks
                    && matches!(change.pointer.as_str(), "/row" | "/id")),
        "saved RT_ROW selector encounters placement-specific rack identities"
    );
    let mut targets = BTreeSet::new();
    for (_, rack) in model.rows_of(rows_term, Table::Racks) {
        let absolute = absolutize_str(
            rack["id"].as_str().context("saved rack has no identity")?,
            row,
        );
        let chain = model
            .chain_of_path(&absolute)
            .context("saved rack has no cell path")?;
        if !set_contains_cell(&selected, &chain) {
            continue;
        }
        ensure!(
            absolute
                .strip_prefix(row)
                .is_some_and(|tail| tail.starts_with('/'))
                && model.chain_path(&chain)? == absolute
                && rack["row"]
                    .as_str()
                    .is_some_and(|path| absolutize_str(path, row) == *row)
                && targets.insert(absolute),
            "saved RT_ROW selector disagrees with the rack rows of {row}"
        );
    }
    ensure!(
        count != 0 && targets.len() as u128 == count,
        "saved RT_ROW selector disagrees with the rack rows of {row}"
    );
    Ok(targets)
}

fn set_contains_cell(selected: &PathSets<'_>, chain: &[u32]) -> bool {
    let edge_at = |id, cell| {
        let edges = &selected.get(id).edges;
        let index = edges.binary_search_by_key(&cell, |edge| edge.cell).ok()?;
        Some(&edges[index])
    };
    let mut node = selected.root();
    let Some((&last, parents)) = chain.split_last() else {
        return false;
    };
    for &cell in parents {
        node = node.and_then(|id| edge_at(id, cell)?.below);
    }
    node.and_then(|id| edge_at(id, last))
        .is_some_and(|edge| edge.hit)
}

pub(crate) fn placed(stored: &StoredModel) -> Result<Option<ConstraintSet>> {
    let model = &stored.model;
    let Some(ordered) = classes(stored)? else {
        return Ok(None);
    };
    let mut constraints = crate::verilog_constraints::uninvoked();
    constraints.source_documents = stored
        .sources
        .iter()
        .filter(|source| source.kind == "constraint")
        .map(|source| (source.path.clone(), source.sha256.clone()))
        .collect();
    let mut placed = Vec::new();
    for (term, clause) in ordered.into_values() {
        if clause.scope.is_none() {
            constraints.obligations.push(clause);
            continue;
        }
        let clause = ScopedClause::named(clause);
        let count = model
            .placement_counts
            .get(&term)
            .context("missing hierarchy authoring term")?;
        for ordinal in 0..*count {
            let owner = model
                .family_path_at(term, ordinal)?
                .context("missing hierarchy authoring placement")?;
            placed.push(crate::constraint_blocks::placed_obligation(
                &clause, &owner,
            )?);
        }
    }
    let root = std::mem::take(&mut constraints.obligations);
    let root = crate::constraint_blocks::merge_placed_obligations(&constraints, Vec::new(), root)?;
    constraints.obligations =
        crate::constraint_blocks::merge_placed_obligations(&constraints, root, placed)?;
    constraints.validate_source_origins()?;
    Ok(Some(constraints))
}
