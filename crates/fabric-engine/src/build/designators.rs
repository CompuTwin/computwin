//! Reference designator uniqueness over the stored rows (RT-ARCH-1019): the flat rule "two parts
//! of one board cannot print the same designator; a part with no board above it belongs to the
//! design" (`verilog_reference_designators`), checked by counting per term, never by listing.
//!
//! The rows are `Table::ReferenceDesignators`: per designated part (relative to its owning term)
//! the designator and its board, as a path below the term (`""` the term itself), or null when the
//! board is above the term. For a term, [`Summary::export`] counts the parts whose board lies above
//! it, by designator, with the two least paths that hold each; a term whose kind scopes
//! designators absorbs the exports of its cells into its own [`Summary::set`] and exports nothing.
//! A designator whose count in a set is above one is the fault, worded as the flat build words it
//! with the first two holders in path order. A variant is a context of its block term: its rows
//! stand in place of the base's in that context, and the contexts below it follow the edges of
//! the model, so every context of every term is summarized once and a placement of a repeated
//! board that differs is found without listing a placement (the words name the context's first
//! placement in natural order).
use super::context_index::ContextIndex;
use super::LocalCell;
use anyhow::{bail, Result};
use fabric_model::normalized::{Model, RowKey, Table, TermKey};
use std::collections::{BTreeMap, HashMap};

/// One designator in one scope: how many parts print it and the two least paths among them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    count: u128,
    least: Vec<String>,
}

impl Entry {
    fn one(path: String) -> Self {
        Entry {
            count: 1,
            least: vec![path],
        }
    }

    fn absorb(&mut self, other: Entry) {
        self.count += other.count;
        self.least.extend(other.least);
        self.least.sort();
        self.least.truncate(2);
    }
}

type Counts = BTreeMap<String, Entry>;

fn merge(into: &mut Counts, from: Counts, prefix: &str) {
    for (designator, mut entry) in from {
        for path in &mut entry.least {
            *path = format!("{prefix}{path}");
        }
        match into.get_mut(&designator) {
            Some(known) => known.absorb(entry),
            None => {
                into.insert(designator, entry);
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Summary {
    /// The parts whose board is above the term (or the design, at the root).
    export: Counts,
    /// The parts of the board, for a term whose kind scopes designators.
    set: Counts,
}

/// A fault: the scope's words and the designator with its first two holders (paths below the term
/// that holds the scope).
struct Fault {
    term: TermKey,
    /// The context of `term` the scope is in (the placements of one context share their rows).
    context: u32,
    /// The board below the term the scope is (`""`: the term itself).
    board: String,
    designator: String,
    holders: Vec<String>,
}

struct Walk<'a> {
    model: &'a Model,
    scopes: &'a dyn Fn(TermKey) -> Result<bool>,
    /// By (block term, context): the summary of the term as it is in that context. A context is a
    /// variant of the term: the variant term's rows stand in place of the base's, and the child
    /// contexts below it follow the edges of the model. No placement is listed: the work is the
    /// terms times their contexts, whatever the placement count.
    memo: HashMap<(TermKey, u32), Summary>,
    index: ContextIndex,
    faults: Vec<Fault>,
}

fn join(prefix: &str, rel: &str) -> String {
    match (prefix.is_empty(), rel.is_empty()) {
        (true, _) => rel.to_owned(),
        (_, true) => prefix.to_owned(),
        _ => format!("{prefix}/{rel}"),
    }
}

impl<'a> Walk<'a> {
    fn new(model: &'a Model, scopes: &'a dyn Fn(TermKey) -> Result<bool>) -> Self {
        Walk {
            model,
            scopes,
            memo: HashMap::new(),
            index: ContextIndex::new(model),
            faults: Vec::new(),
        }
    }

    /// The cells from `term` (in `context`) that the relative path `rel` names, and the term and
    /// context it reaches.
    fn walk_rel(&self, term: TermKey, context: u32, rel: &str) -> Option<(TermKey, u32)> {
        let (mut at, mut ctx) = (term, context);
        let mut rest = rel;
        while !rest.is_empty() {
            let (index, cell) = self
                .model
                .cells_of(at)
                .iter()
                .enumerate()
                .find(|(_, cell)| {
                    rest == cell.name
                        || rest
                            .strip_prefix(cell.name.as_str())
                            .is_some_and(|after| after.starts_with('/'))
                })?;
            ctx = self
                .index
                .child_context(at, ctx, LocalCell(index as u32), cell.child);
            rest = rest[cell.name.len()..].trim_start_matches('/');
            at = cell.child;
        }
        Some((at, ctx))
    }

    fn rows(&self, term: TermKey) -> Vec<(String, String, Option<String>)> {
        let from = RowKey {
            term,
            table: Table::ReferenceDesignators,
            key: String::new(),
        };
        self.model
            .rows
            .range(from..)
            .take_while(|(k, _)| k.term == term && k.table == Table::ReferenceDesignators)
            .map(|(k, v)| {
                (
                    k.key.clone(),
                    v["designator"].as_str().unwrap_or_default().to_owned(),
                    v["board"].as_str().map(str::to_owned),
                )
            })
            .collect()
    }

    /// The summary of the block term `term` in its context `context`.
    fn summarize(&mut self, term: TermKey, context: u32) -> Result<Summary> {
        if let Some(known) = self.memo.get(&(term, context)) {
            return Ok(known.clone());
        }
        let scopes = (self.scopes)(term)?;
        let own = self.index.rows_term(term, context);
        let mut up = Counts::new();
        let mut local = Counts::new();
        let mut extra: BTreeMap<String, Counts> = BTreeMap::new();
        for (key, designator, board) in self.rows(own) {
            let entry = Counts::from([(designator, Entry::one(key))]);
            match board.as_deref() {
                None => merge(&mut up, entry, ""),
                Some("") => merge(&mut local, entry, ""),
                Some(rel) => merge(extra.entry(rel.to_owned()).or_default(), entry, ""),
            }
        }
        for index in 0..self.model.cells_of(term).len() {
            let cell = LocalCell(index as u32);
            let name = self.model.cells_of(term)[index].name.clone();
            let child = self.model.cells_of(term)[index].child;
            let child_context = self.index.child_context(term, context, cell, child);
            let summary = self.summarize(child, child_context)?;
            let prefix = format!("{name}/");
            merge(
                if scopes { &mut local } else { &mut up },
                summary.export,
                &prefix,
            );
        }
        // Parts the term owns whose board is a cell below it: they join that board's set.
        for (rel, rows) in extra {
            let Some((board, board_context)) = self.walk_rel(term, context, &rel) else {
                bail!(
                    "reference designator row names the board {rel}, which is no cell of its term"
                );
            };
            let mut joined = Counts::new();
            merge(
                &mut joined,
                self.summarize(board, board_context)?.set,
                &format!("{rel}/"),
            );
            merge(&mut joined, rows, &format!("{rel}/"));
            self.fault(term, context, &rel, &joined);
        }
        if scopes {
            self.fault(term, context, "", &local);
        }
        let summary = if scopes {
            Summary {
                export: Counts::new(),
                set: local,
            }
        } else {
            Summary {
                export: up,
                set: Counts::new(),
            }
        };
        self.memo.insert((term, context), summary.clone());
        Ok(summary)
    }

    fn fault(&mut self, term: TermKey, context: u32, board: &str, counts: &Counts) {
        if let Some((designator, entry)) = counts.iter().find(|(_, e)| e.count > 1) {
            self.faults.push(Fault {
                term,
                context,
                board: board.to_owned(),
                designator: designator.clone(),
                holders: entry.least.clone(),
            });
        }
    }
}

/// The absolute path of the first placement (in natural order) of the context `context` of the
/// block term `term`.
fn first_placement(model: &Model, term: TermKey, context: u32) -> String {
    let first = model
        .contexts
        .terms
        .get(term.0 as usize)
        .and_then(|variants| variants.get(context as usize))
        .map(|v| v.first.clone());
    if let Some(path) = first.and_then(|chain| model.chain_path(&chain).ok()) {
        return path;
    }
    let parents = super::board::Parents::of(model);
    let chain = parents.first_path(model.root, term);
    let mut at = model.root;
    let mut names = Vec::new();
    for cell in chain {
        names.push(model.cells_of(at)[cell.index()].name.clone());
        at = model.cells_of(at)[cell.index()].child;
    }
    names.join("/")
}

/// Check the uniqueness of the reference designators stored in `model`. `scopes` tells whether the
/// (base) term is a part whose kind scopes designators. The fault is the flat words of the first
/// scope (in natural path order) that has one: every context of every term is summarized once, and
/// a scope's words name the first placement of its context.
pub fn check(model: &Model, scopes: &dyn Fn(TermKey) -> Result<bool>) -> Result<()> {
    check_with_work(model, scopes).map(|_| ())
}

/// [`check`] and its work: the number of (term, context) summaries made, which does not grow with
/// the placement count.
pub fn check_with_work(model: &Model, scopes: &dyn Fn(TermKey) -> Result<bool>) -> Result<usize> {
    if !model
        .rows
        .keys()
        .any(|key| key.table == Table::ReferenceDesignators)
    {
        return Ok(0);
    }
    let mut walk = Walk::new(model, scopes);
    let root = walk.summarize(model.root, 0)?;
    for term in model.terms.keys().copied().collect::<Vec<_>>() {
        if model.terms[&term].variant_of.is_some() {
            continue;
        }
        let contexts = model
            .contexts
            .terms
            .get(term.0 as usize)
            .map_or(1, |variants| variants.len().max(1));
        for context in 0..contexts as u32 {
            walk.summarize(term, context)?;
        }
    }
    let mut words: Vec<(String, String)> = Vec::new();
    let mut report = |scope: String, prefix: String, designator: &str, holders: &[String]| {
        let both = format!(
            "reference designator {designator} is used by both {} and {} in {scope}",
            join(&prefix, &holders[0]),
            join(&prefix, &holders[1]),
        );
        words.push((prefix, both));
    };
    for fault in std::mem::take(&mut walk.faults) {
        let prefix = first_placement(model, fault.term, fault.context);
        let scope = format!("board {}", join(&prefix, &fault.board));
        report(scope, prefix, &fault.designator, &fault.holders);
    }
    if let Some((designator, entry)) = root.export.iter().find(|(_, e)| e.count > 1) {
        report(
            "the design".to_owned(),
            String::new(),
            designator,
            &entry.least,
        );
    }
    words.sort_by(|a, b| {
        fabric_model::path_order::compare_paths(&a.0, &b.0).then_with(|| a.1.cmp(&b.1))
    });
    match words.into_iter().next() {
        Some((_, message)) => bail!("{message}"),
        None => Ok(walk.memo.len()),
    }
}
