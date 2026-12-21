//! The difference of two sealed term models, read from their terms (RT-ARCH-1036).
//!
//! A flat comparison lists every instance of a repeated term. This one compares the terms: the
//! rows and the cells of each term, and how many times each is placed. A change is reported once
//! per (term, row) with the number of placements it holds in; unfolded to the placements of the
//! term (a test oracle's work) it is the flat report. Its cost is the terms and their rows, never
//! the placements.
use fabric_model::normalized::{Model, TermKey};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// How a row or a cell differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Added,
    Removed,
    Changed,
}

/// A row (`table`, `key`) or a cell (`table` is `cell`, `key` its name) of a term that differs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RowChange {
    pub table: String,
    pub key: String,
    pub change: Change,
}

/// A term present in both models whose placements, rows or cells differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermChange {
    /// The identity of the term: its label, with `#n` for the nth term of that label.
    pub term: String,
    pub placements_before: u128,
    pub placements_after: u128,
    pub rows: Vec<RowChange>,
}

/// A term present in one model only, with the number of its placements.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TermRun {
    pub term: String,
    pub count: u128,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermDelta {
    /// Root facts (name, facility, ...) that differ, by name.
    pub root_facts: Vec<String>,
    pub terms_added: Vec<TermRun>,
    pub terms_removed: Vec<TermRun>,
    pub terms_changed: Vec<TermChange>,
}

impl TermDelta {
    pub fn is_empty(&self) -> bool {
        self.root_facts.is_empty()
            && self.terms_added.is_empty()
            && self.terms_removed.is_empty()
            && self.terms_changed.is_empty()
    }
}

/// The module a term label names: a parametrized module is labelled `$paramod\NAME\P=v...`, and
/// the terms of one module with other parameter values are the same thing in another design.
fn module_of(label: &str) -> &str {
    // `$paramod\NAME\P=v...` or `$paramod$HASH\NAME`: the name follows the first backslash.
    label
        .strip_prefix("$paramod")
        .and_then(|rest| rest.split_once('\\'))
        .and_then(|(_, rest)| rest.split('\\').next())
        .unwrap_or(label)
}

/// The terms of `model` by identity: the module the label names, where the term first stands
/// (the path of its first placement), and `#n` for a term with no placement. The same module with other parameter values at the
/// same place is the same term in the other design, and two terms of one module placed in
/// different places stay two.
pub fn identities(model: &Model) -> BTreeMap<String, TermKey> {
    let index = crate::term_runs::PlacementIndex::new(model);
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (key, term) in &model.terms {
        let module = module_of(&term.label);
        let first = if term.variant_of.is_some() {
            model
                .variant_first_paths(*key, 1)
                .ok()
                .and_then(|paths| paths.into_iter().next())
        } else if index.total(*key) > 0 {
            index
                .unrank(0, *key)
                .map(|chain| index.names_of(&chain).join("/"))
        } else {
            None
        };
        let base = match first {
            Some(path) => format!("{module}@{path}"),
            None => module.to_owned(),
        };
        let n = seen.entry(base.clone()).or_default();
        let id = if *n == 0 { base } else { format!("{base}#{n}") };
        *n += 1;
        out.insert(id, *key);
    }
    out
}

/// The identities of `model` by term.
pub fn identities_by_term(model: &Model) -> BTreeMap<TermKey, String> {
    identities(model)
        .into_iter()
        .map(|(id, key)| (key, id))
        .collect()
}

/// The identity of term `key` in `model` (its label, `#n` for the nth of that label).
pub fn term_identity(model: &Model, key: TermKey) -> String {
    identities(model)
        .into_iter()
        .find(|(_, k)| *k == key)
        .map_or_else(String::new, |(id, _)| id)
}

/// The term of `model` that has the identity `id`.
pub fn term_by_identity(model: &Model, id: &str) -> Option<TermKey> {
    identities(model).get(id).copied()
}

fn placements(model: &Model, key: TermKey) -> u128 {
    model.placement_counts.get(&key).copied().unwrap_or(0)
}

/// The cells and rows of `key` as comparable entries: a cell is its child's label and its
/// specification, a row its value.
fn entries(model: &Model, key: TermKey) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    for cell in model.cells.get(&key).into_iter().flatten() {
        let child = model
            .terms
            .get(&cell.child)
            .map_or("", |t| t.label.as_str());
        out.insert(
            ("cell".to_owned(), cell.name.clone()),
            format!(
                "{child}|{}|{}",
                cell.specification.as_deref().unwrap_or(""),
                cell.original_module
            ),
        );
    }
    for (row, value) in &model.rows {
        if row.term == key {
            out.insert(
                (row.table.name().to_owned(), row.key.clone()),
                value.to_string(),
            );
        }
    }
    out
}

/// The difference between `from` and `to`, term by term.
pub fn term_delta(from: &Model, to: &Model) -> TermDelta {
    let (a, b) = (identities(from), identities(to));
    let mut delta = TermDelta::default();
    let names: BTreeSet<&String> = from.root_facts.keys().chain(to.root_facts.keys()).collect();
    for name in names {
        if from.root_facts.get(name) != to.root_facts.get(name) {
            delta.root_facts.push(name.clone());
        }
    }
    for (id, key) in &a {
        match b.get(id) {
            None => delta.terms_removed.push(TermRun {
                term: id.clone(),
                count: placements(from, *key),
            }),
            Some(other) => {
                let (before, after) = (entries(from, *key), entries(to, *other));
                let mut rows = Vec::new();
                for (k, v) in &before {
                    let change = match after.get(k) {
                        None => Change::Removed,
                        Some(w) if w != v => Change::Changed,
                        Some(_) => continue,
                    };
                    rows.push(RowChange {
                        table: k.0.clone(),
                        key: k.1.clone(),
                        change,
                    });
                }
                for k in after.keys().filter(|k| !before.contains_key(*k)) {
                    rows.push(RowChange {
                        table: k.0.clone(),
                        key: k.1.clone(),
                        change: Change::Added,
                    });
                }
                rows.sort();
                let (pb, pa) = (placements(from, *key), placements(to, *other));
                if !rows.is_empty() || pb != pa {
                    delta.terms_changed.push(TermChange {
                        term: id.clone(),
                        placements_before: pb,
                        placements_after: pa,
                        rows,
                    });
                }
            }
        }
    }
    for (id, key) in &b {
        if !a.contains_key(id) {
            delta.terms_added.push(TermRun {
                term: id.clone(),
                count: placements(to, *key),
            });
        }
    }
    delta.terms_added.sort();
    delta.terms_removed.sort();
    delta.terms_changed.sort_by(|x, y| x.term.cmp(&y.term));
    delta
}

/// A model with no terms: what a design that does not exist yet is, as a term model.
pub fn empty_model() -> Model {
    Model {
        terms: BTreeMap::new(),
        placements: Vec::new(),
        placement_counts: BTreeMap::new(),
        variant_contexts: BTreeMap::new(),
        rows: BTreeMap::new(),
        cells: BTreeMap::new(),
        placement_overrides: Vec::new(),
        root: TermKey(0),
        root_facts: BTreeMap::new(),
        present: BTreeSet::new(),
        orders: BTreeMap::new(),
        components_indexed: false,
        ranks: BTreeMap::new(),
        context_overrides: Vec::new(),
        contexts: Default::default(),
    }
}

/// Whether a row of `table` decides the ends, length or lanes of a cable (a change of one marks
/// the cables it describes as changed links).
fn bears_links(table: &str) -> bool {
    use fabric_model::normalized::{RowClass, Table};
    Table::ALL.iter().any(|t| {
        t.name() == table
            && (matches!(t.class(), RowClass::Route | RowClass::Link)
                || matches!(
                    t,
                    Table::CableTypes | Table::PassiveMaps | Table::Faces | Table::PlacementFrames
                ))
    })
}

fn clamp(n: u128) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn cable_owners(model: &Model, term: TermKey) -> impl Iterator<Item = TermKey> {
    std::iter::once(term).chain(
        model
            .terms
            .get(&term)
            .and_then(|definition| definition.variant_of),
    )
}

fn declares_cable(model: &Model, term: TermKey, row: &str) -> bool {
    use fabric_model::normalized::{RowKey, Table};
    model.rows.contains_key(&RowKey {
        term,
        table: Table::Cables,
        key: row.to_owned(),
    })
}

pub(crate) fn has_cable_row(model: &Model, term: TermKey, row: &str) -> bool {
    cable_owners(model, term).any(|owner| declares_cable(model, owner, row))
}

fn declared_cables(model: &Model, term: TermKey) -> impl Iterator<Item = &str> {
    use fabric_model::normalized::{RowKey, Table};
    let start = RowKey {
        term,
        table: Table::Cables,
        key: String::new(),
    };
    model
        .rows
        .range(start..)
        .take_while(move |(key, _)| key.term == term && key.table == Table::Cables)
        .map(|(key, _)| key.key.as_str())
}

/// Cable declarations are shared with the structural owner. Historical
/// variant rows can also name a cable explicitly.
fn cable_rows(model: &Model, term: TermKey) -> BTreeSet<&str> {
    cable_owners(model, term)
        .flat_map(|owner| declared_cables(model, owner))
        .collect()
}

pub(crate) fn placed_cable_rows(model: &Model) -> impl Iterator<Item = (TermKey, &str)> {
    use fabric_model::normalized::Table;
    let declared = model
        .rows
        .keys()
        .filter(|key| key.table == Table::Cables)
        .map(|key| (key.term, key.key.as_str()));
    let inherited = model
        .terms
        .iter()
        .filter_map(|(&term, def)| Some((term, def.variant_of?)))
        .flat_map(move |(term, base)| {
            declared_cables(model, base)
                .filter(move |row| !declares_cable(model, term, row))
                .map(move |row| (term, row))
        });
    declared.chain(inherited)
}

/// The history delta of two term models, as runs: a cable row that differs, or whose cable type or
/// wiring differs, is one run over the placements of the term that holds it, never one entry per
/// placement. `context` is empty (from the first placement of the term).
pub fn structural_delta_of_terms(from: &Model, to: &Model) -> crate::delta::StructuralDelta {
    use crate::delta::{LinkRun, StructuralDelta};
    use fabric_model::normalized::Table;
    let delta = term_delta(from, to);
    let mut out = StructuralDelta::default();
    let (a, b) = (identities(from), identities(to));
    let run = |term: &str, row: &str, count: u128| LinkRun {
        term: term.to_owned(),
        row: row.to_owned(),
        context: Vec::new(),
        count: clamp(count),
    };
    for added in &delta.terms_added {
        for row in cable_rows(to, b[&added.term]) {
            out.runs_added.push(run(&added.term, &row, added.count));
        }
    }
    for removed in &delta.terms_removed {
        for row in cable_rows(from, a[&removed.term]) {
            out.runs_removed
                .push(run(&removed.term, &row, removed.count));
        }
    }
    let cable = Table::Cables.name();
    for changed in &delta.terms_changed {
        let (after, before) = (changed.placements_after, changed.placements_before);
        let key = b[&changed.term];
        let mut touched = BTreeSet::new();
        let rows_of_term = cable_rows(to, key);
        for row in changed.rows.iter().filter(|r| {
            r.table == cable || (r.table == "cell" && rows_of_term.contains(r.key.as_str()))
        }) {
            touched.insert(row.key.as_str());
            let (list, count) = match row.change {
                Change::Added => (&mut out.runs_added, after),
                Change::Removed => (&mut out.runs_removed, before),
                Change::Changed => (&mut out.runs_changed, after.min(before)),
            };
            list.push(run(&changed.term, &row.key, count));
        }
        // Rows both models hold: placed more or fewer times, or described by a changed fact.
        let facts_changed = changed
            .rows
            .iter()
            .any(|r| r.table != cable && bears_links(&r.table));
        for row in rows_of_term {
            if touched.contains(row) {
                continue;
            }
            if after > before {
                out.runs_added
                    .push(run(&changed.term, &row, after - before));
            } else if before > after {
                out.runs_removed
                    .push(run(&changed.term, &row, before - after));
            }
            if facts_changed {
                out.runs_changed
                    .push(run(&changed.term, &row, after.min(before)));
            }
        }
        // A changed cable type changes the cables of every term that places it.
        if facts_changed {
            for (parent_id, &parent) in &b {
                for cell in to.cells_of(parent).iter().filter(|cell| cell.child == key) {
                    if has_cable_row(to, parent, &cell.name) {
                        out.runs_changed
                            .push(run(parent_id, &cell.name, placements(to, parent)));
                    }
                }
            }
        }
    }
    for list in [
        &mut out.runs_added,
        &mut out.runs_removed,
        &mut out.runs_changed,
    ] {
        list.retain(|r| r.count > 0);
        list.sort();
        list.dedup();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::normalized::{Cell, RowKey, Table, Term};
    use serde_json::json;

    fn model(rows: &[(&str, &str, serde_json::Value)], placements: u128) -> Model {
        let (root, leaf) = (TermKey(0), TermKey(1));
        let mut m = Model {
            terms: BTreeMap::new(),
            placements: Vec::new(),
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::new(),
            rows: BTreeMap::new(),
            cells: BTreeMap::new(),
            placement_overrides: Vec::new(),
            root,
            root_facts: BTreeMap::new(),
            present: BTreeSet::new(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
            context_overrides: Vec::new(),
            contexts: Default::default(),
        };
        for (key, label) in [(root, "top"), (leaf, "leaf")] {
            m.terms.insert(
                key,
                Term {
                    label: label.into(),
                    variant_of: None,
                    reason: None,
                },
            );
        }
        m.placement_counts.insert(root, 1);
        m.placement_counts.insert(leaf, placements);
        m.cells.insert(
            root,
            vec![Cell {
                name: "u".into(),
                child: leaf,
                specification: None,
                original_module: "leaf".into(),
                source: String::new(),
            }],
        );
        for (table, key, value) in rows {
            let table = Table::ALL
                .iter()
                .copied()
                .find(|t| t.name() == *table)
                .unwrap();
            m.rows.insert(
                RowKey {
                    term: leaf,
                    table,
                    key: (*key).into(),
                },
                value.clone(),
            );
        }
        m
    }

    #[test]
    fn a_row_of_a_repeated_term_is_one_entry_with_its_placement_count() {
        let a = model(&[("switches", "0", json!({"name": "s"}))], 1000);
        let b = model(&[("switches", "0", json!({"name": "t"}))], 1000);
        assert!(term_delta(&a, &a).is_empty());
        let d = term_delta(&a, &b);
        assert_eq!(d.terms_changed.len(), 1);
        let c = &d.terms_changed[0];
        assert_eq!((c.term.as_str(), c.placements_after), ("leaf@u", 1000));
        assert_eq!(
            c.rows,
            vec![RowChange {
                table: "switches".into(),
                key: "0".into(),
                change: Change::Changed
            }]
        );
        let more = model(&[("switches", "0", json!({"name": "s"}))], 1001);
        let d = term_delta(&a, &more);
        assert_eq!(
            (
                d.terms_changed[0].placements_before,
                d.terms_changed[0].placements_after
            ),
            (1000, 1001)
        );
    }
}
