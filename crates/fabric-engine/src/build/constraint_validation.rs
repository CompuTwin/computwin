//! Single-source-of-truth constraint validation shared by the physical producer
//! (`build::uncomposed`, `build::power_budgets`, `build::whole_model_checks`,
//! `build::specialize`, `model_store::physical`) and saved-snapshot replay (`RT-ARCH-1019`).
//!
//! Every check folds over `SetArena` (`CellRun`s), `ContextIndex`, and `ModeSource`
//! without listing placements or expanding a flat model.

mod stored;
pub(crate) use stored::verify_stored;

use super::{
    constraints::{cell_index, render_chain_in, resolve_through, term_in},
    context_index::ContextIndex,
    designators,
    internal::{LocalNet, LocalPin},
    least::join,
    passive_requirements::{self, ModeSource},
    power::{fold_members, MemberGroup},
    power_budgets::{bound_kind, fold_set, merge, merge_named, Kind, Kinds},
    power_membership::{self, AuthoredPolicy, Membership, Scope as PowerScope},
    routes::ModelSource,
    scoped::{
        evaluation_capture::{Capture, Clause as CaptureClause},
        net_bindings::{self, NamedNetAncestry},
    },
    set_nodes::{saved_cell_inventory, NetExports, SetArena},
    wiring::{
        self, attached, climb_and_resolve_named_net, net_has_stub, resolve_net_in,
        terminal_net_closes_in, terminal_net_export_in, terms_along, Attached, Pinned, Structure,
        WireSource,
    },
    Chain, LocalCell,
};
use crate::{
    model_store::{resolution_ranks, StoredModel},
    verilog,
    verilog_constraints::{
        assess_named_stock, assess_network_preference, installed_stock_in,
        validate_cable_requirement, ConfiguredCable, ConstraintRejection, PreferenceAssessment,
    },
    verilog_internal::ExportedModeLimits,
};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::{
    normalized::{Model, RowKey, Table, TermKey},
    path_order::compare_paths,
    power::{PowerBudgetAssessment, PowerMemberAssessment},
};
use fabric_verilog::{
    constraints::{
        ClauseTarget, ConstraintObligation, ConstraintProperty as P, ConstraintValue, Evaluated,
        ObjectKind, SetRef,
    },
    specification::{BoundSpecification, ComponentKind},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};

// -------------------------------------------------------------------------------------------------
// Shared hierarchy helpers (O(terms + cells), zero placement listing)

/// Reverse parent-cell edges indexed by `TermKey`: `parents[child.index()] = [(parent, cells)]`.
pub(crate) fn model_parents(model: &Model) -> Vec<Vec<(TermKey, Vec<LocalCell>)>> {
    let count = model
        .terms
        .keys()
        .next_back()
        .map_or(0, |t| t.0 as usize + 1);
    let mut grouped: Vec<BTreeMap<TermKey, Vec<LocalCell>>> = vec![BTreeMap::new(); count];
    for (&parent, _) in &model.terms {
        if model.terms[&parent].variant_of.is_some() {
            continue;
        }
        for (idx, cell) in model.cells_of(parent).iter().enumerate() {
            if let Some(slot) = grouped.get_mut(cell.child.0 as usize) {
                slot.entry(parent).or_default().push(LocalCell(idx as u32));
            }
        }
    }
    grouped
        .into_iter()
        .map(|m| m.into_iter().collect())
        .collect()
}

/// First placement path of `term` in depth-first cell order.
pub(crate) fn model_first_path(model: &Model, term: TermKey) -> String {
    let parents = super::board::Parents::of(model);
    let chain = parents.first_path(model.root, term);
    let mut at = model.root;
    let mut names = Vec::new();
    for cell in chain {
        let cells = model.cells_of(at);
        names.push(cells[cell.index()].name.clone());
        at = cells[cell.index()].child;
    }
    names.join("/")
}

/// Least placement path of `term` under `order` (`compare_paths` or bytewise).
pub(crate) fn model_least_path_by(
    model: &Model,
    target: TermKey,
    order: fn(&str, &str) -> std::cmp::Ordering,
) -> Option<String> {
    fn below(
        model: &Model,
        target: TermKey,
        term: TermKey,
        order: fn(&str, &str) -> std::cmp::Ordering,
        memo: &mut HashMap<TermKey, Option<String>>,
    ) -> Option<String> {
        if term == target {
            return Some(String::new());
        }
        if let Some(known) = memo.get(&term) {
            return known.clone();
        }
        let mut best: Option<String> = None;
        for (idx, cell) in model.cells_of(term).iter().enumerate() {
            let _ = idx;
            let Some(rest) = below(model, target, cell.child, order, memo) else {
                continue;
            };
            let path = if rest.is_empty() {
                cell.name.clone()
            } else {
                join(&cell.name, &rest)
            };
            if best.as_ref().is_none_or(|b| order(&path, b).is_lt()) {
                best = Some(path);
            }
        }
        memo.insert(term, best.clone());
        best
    }
    below(model, target, model.root, order, &mut HashMap::new())
}

fn run_starts_of_model(model: &Model, term: TermKey) -> Vec<LocalCell> {
    let cells = model.cells_of(term);
    let mut starts = Vec::new();
    let mut prev: Option<TermKey> = None;
    for (idx, cell) in cells.iter().enumerate() {
        if prev != Some(cell.child) {
            starts.push(LocalCell(idx as u32));
            prev = Some(cell.child);
        }
    }
    starts
}

pub(crate) fn named_net_rel_set(
    arena: &mut SetArena,
    owner: TermKey,
    chain: &[(TermKey, LocalCell)],
    tail: &str,
) -> super::set_nodes::RelSet {
    arena.named_net(owner, chain, tail)
}

pub(crate) fn resolve_model_chain(
    model: &Model,
    scope: TermKey,
    path: &str,
) -> Option<(TermKey, Chain, String)> {
    let mut indices: HashMap<TermKey, Arc<HashMap<String, LocalCell>>> = HashMap::new();
    resolve_model_chain_cached(model, scope, path, &mut indices)
}

pub(crate) fn resolve_model_chain_cached(
    model: &Model,
    scope: TermKey,
    path: &str,
    indices: &mut HashMap<TermKey, Arc<HashMap<String, LocalCell>>>,
) -> Option<(TermKey, Chain, String)> {
    let resolved = resolve_through(model, scope, path, &mut |term| {
        Ok(Arc::clone(
            indices
                .entry(term)
                .or_insert_with(|| Arc::new(cell_index(model, term))),
        ))
    })
    .ok()?;
    match resolved {
        Some(r) => {
            let target = term_in(model, &r.chain);
            Some((target, r.chain, r.tail))
        }
        None => Some((scope, Vec::new(), path.to_owned())),
    }
}

// -------------------------------------------------------------------------------------------------
// A. Reference designators: completeness, row validity, and uniqueness

#[derive(Clone)]
pub(crate) struct AuthoredDesignator {
    pub terms: Vec<TermKey>,
    pub target: Option<String>,
    pub target_set: Option<SetRef>,
    pub designator: String,
}

impl AuthoredDesignator {
    pub(crate) fn from_capture(model: &Model, capture: &Capture) -> Result<Vec<Self>> {
        ensure!(
            capture.is_captured_root(model),
            "captured reference designators name a different root"
        );
        let mut out = Vec::new();
        for clause in &capture.root_constraints().obligations {
            if clause.property != P::ReferenceDesignator {
                continue;
            }
            ensure!(
                clause.kind == ObjectKind::Cell,
                "a reference designator requires a cell"
            );
            let ConstraintValue::Text(designator) = &clause.value else {
                bail!("a reference designator must be text");
            };
            out.push(AuthoredDesignator {
                terms: vec![model.root],
                target: Some(clause.target.clone()),
                target_set: None,
                designator: designator.clone(),
            });
        }
        let mut scoped_entries: Vec<(usize, Vec<TermKey>, &CaptureClause)> = Vec::new();
        for (id, def, placements, obligations) in capture.block_scopes() {
            let relevant: Vec<_> = obligations
                .iter()
                .filter(|c| c.obligation.property == P::ReferenceDesignator)
                .collect();
            if relevant.is_empty() {
                continue;
            }
            let authors = Capture::effective_authors(model, TermKey(id), def, placements)?;
            for entry in relevant {
                ensure!(
                    entry.obligation.kind == ObjectKind::Cell,
                    "a reference designator requires a cell"
                );
                ensure!(
                    entry.value_sets.is_empty(),
                    "reference designator does not support value sets"
                );
                scoped_entries.push((entry.ordinal, authors.clone(), entry));
            }
        }
        scoped_entries.sort_by_key(|(ord, _, _)| *ord);
        for (_, authors, entry) in scoped_entries {
            let ConstraintValue::Text(designator) = &entry.obligation.value else {
                bail!("a reference designator must be text");
            };
            out.push(AuthoredDesignator {
                terms: authors,
                target: entry
                    .target_set
                    .is_none()
                    .then(|| entry.obligation.target.clone()),
                target_set: entry.target_set.clone(),
                designator: designator.clone(),
            });
        }
        Ok(out)
    }

    pub(crate) fn from_evaluated(model: &Model, evaluated: &Evaluated) -> Result<Vec<Self>> {
        let mut out = Vec::new();
        for clause in &evaluated.root.obligations {
            if clause.property != P::ReferenceDesignator {
                continue;
            }
            ensure!(
                clause.kind == ObjectKind::Cell,
                "a reference designator requires a cell"
            );
            let ConstraintValue::Text(designator) = &clause.value else {
                bail!("a reference designator must be text");
            };
            out.push(AuthoredDesignator {
                terms: vec![model.root],
                target: Some(clause.target.clone()),
                target_set: None,
                designator: designator.clone(),
            });
        }
        for scoped in &evaluated.scoped {
            if scoped.obligation.property != P::ReferenceDesignator {
                continue;
            }
            ensure!(
                scoped.obligation.kind == ObjectKind::Cell,
                "a reference designator requires a cell"
            );
            let ConstraintValue::Text(designator) = &scoped.obligation.value else {
                bail!("a reference designator must be text");
            };
            let (target, target_set) = match &scoped.obligation.target {
                ClauseTarget::Name(name) => (Some(name.clone()), None),
                ClauseTarget::Set(set) => (None, Some(set.clone())),
            };
            out.push(AuthoredDesignator {
                terms: vec![TermKey(scoped.term)],
                target,
                target_set,
                designator: designator.clone(),
            });
        }
        Ok(out)
    }
}

fn well_formed_designator(designator: &str) -> bool {
    !designator.is_empty()
        && designator
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

type BoardDesigCounts = BTreeMap<(Option<(TermKey, u32)>, String), u128>;

#[derive(Clone, Default)]
struct DesigSummary {
    export: BTreeMap<String, u128>,
}

fn merge_desig(
    into: &mut BTreeMap<String, u128>,
    from: &BTreeMap<String, u128>,
    mult: u128,
) -> Result<()> {
    for (d, &c) in from {
        let add = c.checked_mul(mult).context("designator count overflow")?;
        let slot = into.entry(d.clone()).or_default();
        *slot = slot.checked_add(add).context("designator count overflow")?;
    }
    Ok(())
}

/// Validate `Table::ReferenceDesignators` uniqueness, row structure, and exact completeness
/// against captured/evaluated `RT_REFERENCE_DESIGNATOR` clauses.
pub(crate) fn validate_designators(
    model: &Model,
    authored: Option<&[AuthoredDesignator]>,
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<()> {
    let scopes_fn = |term: TermKey| -> Result<bool> {
        Ok(bound_of(term)?.is_some_and(|b| b.specification.kind.scopes_designators()))
    };
    designators::check(model, &scopes_fn)?;

    // Validate every stored ReferenceDesignators row's target, well-formedness, and board field.
    for (RowKey { term, table, key }, value) in &model.rows {
        if *table != Table::ReferenceDesignators {
            continue;
        }
        let designator = value["designator"]
            .as_str()
            .context("ReferenceDesignators row missing designator")?;
        ensure!(
            well_formed_designator(designator),
            "reference designator {designator:?} must be one token of letters, digits, '_', '-' and '.'"
        );
        let board = value["board"].as_str();
        let chain = if key.is_empty() {
            Vec::new()
        } else {
            let Some((_, chain, tail)) = resolve_model_chain(model, *term, key) else {
                bail!(
                    "ReferenceDesignators row names missing cell {key} in term {}",
                    term.0
                );
            };
            ensure!(
                tail.is_empty(),
                "ReferenceDesignators row {key} is not a cell"
            );
            chain
        };
        let part = if chain.is_empty() {
            *term
        } else {
            term_in(model, &chain)
        };
        ensure!(
            bound_of(part)?.is_some(),
            "reference designator {designator} names non-bound part {key}"
        );
        let mut expected_board: Option<String> = None;
        for length in (1..chain.len()).rev() {
            if scopes_fn(term_in(model, &chain[..length]))? {
                expected_board = Some(render_chain_in(model, &chain[..length]));
                break;
            }
        }
        if expected_board.is_none() && !chain.is_empty() && scopes_fn(*term)? {
            expected_board = Some(String::new());
        }
        ensure!(
            board == expected_board.as_deref(),
            "ReferenceDesignators row {key} has board {board:?}, expected {expected_board:?}"
        );
    }

    let Some(authored) = authored else {
        return Ok(());
    };
    let has_rows = model
        .rows
        .keys()
        .any(|k| k.table == Table::ReferenceDesignators);
    if authored.is_empty() {
        ensure!(
            !has_rows,
            "stored ReferenceDesignators rows exist without authored RT_REFERENCE_DESIGNATOR clauses"
        );
        return Ok(());
    }

    let index = ContextIndex::new(model);

    // 1. Compute exact actual counts from Table::ReferenceDesignators per (board_ctx, designator).
    let mut actual_weights: HashMap<(TermKey, u32), u128> = HashMap::new();
    {
        // Topological top-down propagation over reachable (term, ctx) pairs.
        let mut order = Vec::new();
        let mut seen = HashSet::from([(model.root, 0u32)]);
        let mut queue = vec![(model.root, 0u32)];
        while let Some((t, ctx)) = queue.pop() {
            order.push((t, ctx));
            let base = model.terms[&t].variant_of.unwrap_or(t);
            let starts = run_starts_of_model(model, base);
            for (_, child, c_ctx) in
                index.child_spans_at(base, ctx, model.cells_of(base).len(), &starts, |cell| {
                    model.cells_of(base)[cell.index()].child
                })
            {
                if seen.insert((child, c_ctx)) {
                    queue.push((child, c_ctx));
                }
            }
        }
        actual_weights.insert((model.root, 0), 1);
        for &(t, ctx) in &order {
            let w = actual_weights.get(&(t, ctx)).copied().unwrap_or(0);
            if w == 0 {
                continue;
            }
            let base = model.terms[&t].variant_of.unwrap_or(t);
            let starts = run_starts_of_model(model, base);
            for (span, child, c_ctx) in
                index.child_spans_at(base, ctx, model.cells_of(base).len(), &starts, |cell| {
                    model.cells_of(base)[cell.index()].child
                })
            {
                let add = w
                    .checked_mul(span.len() as u128)
                    .context("placement weight overflow")?;
                let slot = actual_weights.entry((child, c_ctx)).or_default();
                *slot = slot.checked_add(add).context("placement weight overflow")?;
            }
        }
    }

    let mut actual_counts: BoardDesigCounts = BTreeMap::new();
    let mut actual_memo: HashMap<(TermKey, u32), DesigSummary> = HashMap::new();
    fn summarize_actual(
        model: &Model,
        index: &ContextIndex,
        scopes_fn: &dyn Fn(TermKey) -> Result<bool>,
        weights: &HashMap<(TermKey, u32), u128>,
        memo: &mut HashMap<(TermKey, u32), DesigSummary>,
        out: &mut BoardDesigCounts,
        term: TermKey,
        ctx: u32,
    ) -> Result<DesigSummary> {
        if let Some(known) = memo.get(&(term, ctx)) {
            return Ok(known.clone());
        }
        let scopes = scopes_fn(term)?;
        let own = index.rows_term(term, ctx);
        let mut up = BTreeMap::new();
        let mut local = BTreeMap::new();
        let mut extra: BTreeMap<String, BTreeMap<String, u128>> = BTreeMap::new();
        let from = RowKey {
            term: own,
            table: Table::ReferenceDesignators,
            key: String::new(),
        };
        for (_, v) in model
            .rows
            .range(from..)
            .take_while(|(k, _)| k.term == own && k.table == Table::ReferenceDesignators)
        {
            let desig = v["designator"].as_str().unwrap_or_default().to_owned();
            match v["board"].as_str() {
                None => *up.entry(desig).or_default() += 1,
                Some("") => *local.entry(desig).or_default() += 1,
                Some(rel) => {
                    *extra
                        .entry(rel.to_owned())
                        .or_default()
                        .entry(desig)
                        .or_default() += 1
                }
            }
        }
        let base = model.terms[&term].variant_of.unwrap_or(term);
        let starts = run_starts_of_model(model, base);
        for (span, child, c_ctx) in
            index.child_spans_at(base, ctx, model.cells_of(base).len(), &starts, |cell| {
                model.cells_of(base)[cell.index()].child
            })
        {
            let child_sum =
                summarize_actual(model, index, scopes_fn, weights, memo, out, child, c_ctx)?;
            merge_desig(
                if scopes { &mut local } else { &mut up },
                &child_sum.export,
                span.len() as u128,
            )?;
        }
        let w = weights.get(&(term, ctx)).copied().unwrap_or(0);
        for (rel, counts) in extra {
            let mut at = term;
            let mut c = ctx;
            let mut rest = rel.as_str();
            while !rest.is_empty() {
                let (idx, cell) = model
                    .cells_of(at)
                    .iter()
                    .enumerate()
                    .find(|(_, cell)| {
                        rest == cell.name
                            || rest
                                .strip_prefix(cell.name.as_str())
                                .is_some_and(|after| after.starts_with('/'))
                    })
                    .with_context(|| format!("missing board cell {rel}"))?;
                c = index.child_context(at, c, LocalCell(idx as u32), cell.child);
                rest = rest[cell.name.len()..].trim_start_matches('/');
                at = cell.child;
            }
            for (d, cnt) in counts {
                let add = cnt.checked_mul(w).context("designator count overflow")?;
                let slot = out.entry((Some((at, c)), d)).or_default();
                *slot = slot.checked_add(add).context("designator count overflow")?;
            }
        }
        if scopes {
            for (d, &cnt) in &local {
                let add = cnt.checked_mul(w).context("designator count overflow")?;
                let slot = out.entry((Some((term, ctx)), d.clone())).or_default();
                *slot = slot.checked_add(add).context("designator count overflow")?;
            }
        }
        let summary = if scopes {
            DesigSummary {
                export: BTreeMap::new(),
            }
        } else {
            DesigSummary { export: up }
        };
        memo.insert((term, ctx), summary.clone());
        Ok(summary)
    }

    let actual_root = summarize_actual(
        model,
        &index,
        &scopes_fn,
        &actual_weights,
        &mut actual_memo,
        &mut actual_counts,
        model.root,
        0,
    )?;
    for (d, cnt) in actual_root.export {
        let slot = actual_counts.entry((None, d)).or_default();
        *slot = slot.checked_add(cnt).context("designator count overflow")?;
    }

    // 2. Fold expected counts from authored RT_REFERENCE_DESIGNATOR clauses via SetArena + ContextIndex.
    let (inventory, slots) = saved_cell_inventory(model)?;
    let mut arena = SetArena::new();
    #[derive(Clone, Hash, PartialEq, Eq)]
    enum DesigTarget {
        Set(String),
        Chain(Vec<LocalCell>),
    }
    let mut per_author: HashMap<TermKey, Vec<(DesigTarget, String)>> = HashMap::new();
    for clause in authored {
        ensure!(
            well_formed_designator(&clause.designator),
            "reference designator {:?} must be one token of letters, digits, '_', '-' and '.'",
            clause.designator
        );
        for &author in &clause.terms {
            if let Some(set_ref) = &clause.target_set {
                let mut rebased = set_ref.clone();
                rebased.scope = author.0;
                if let Some(rel) = arena.add_ref(&inventory, &rebased, u64::MAX, &slots)? {
                    per_author
                        .entry(author)
                        .or_default()
                        .push((DesigTarget::Set(rel.digest), clause.designator.clone()));
                }
            } else if let Some(target) = &clause.target {
                let Some((_, chain, tail)) = resolve_model_chain(model, author, target) else {
                    bail!(
                        "reference designator {} names missing target {}",
                        clause.designator,
                        target
                    );
                };
                ensure!(
                    tail.is_empty(),
                    "RT_REFERENCE_DESIGNATOR requires a cell, got {target}"
                );
                let cells: Vec<LocalCell> = chain.into_iter().map(|(_, c)| c).collect();
                per_author
                    .entry(author)
                    .or_default()
                    .push((DesigTarget::Chain(cells), clause.designator.clone()));
            }
        }
    }

    let mut unit_memo: HashMap<
        (TermKey, u32, Vec<(DesigTarget, String)>),
        (BTreeMap<String, u128>, BoardDesigCounts),
    > = HashMap::new();
    fn fold_expected_unit(
        model: &Model,
        arena: &SetArena,
        index: &ContextIndex,
        scopes_fn: &dyn Fn(TermKey) -> Result<bool>,
        bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
        per_author: &HashMap<TermKey, Vec<(DesigTarget, String)>>,
        memo: &mut HashMap<
            (TermKey, u32, Vec<(DesigTarget, String)>),
            (BTreeMap<String, u128>, BoardDesigCounts),
        >,
        term: TermKey,
        ctx: u32,
        incoming: Vec<(DesigTarget, String)>,
    ) -> Result<(BTreeMap<String, u128>, BoardDesigCounts)> {
        let base = model.terms[&term].variant_of.unwrap_or(term);
        let mut active = incoming;
        if let Some(own) = per_author.get(&base) {
            active.extend(own.iter().cloned());
        }
        let key = (term, ctx, active.clone());
        if let Some(cached) = memo.get(&key) {
            return Ok(cached.clone());
        }
        let own_desig = active
            .iter()
            .rev()
            .find(|(t, _)| match t {
                DesigTarget::Set(d) => arena.view(d).own,
                DesigTarget::Chain(c) => c.is_empty(),
            })
            .map(|(_, desig)| desig.clone());
        if own_desig.is_some() {
            ensure!(
                bound_of(term)?.is_some(),
                "reference designator names non-bound part in term {}",
                term.0
            );
        }
        let cell_count = model.cells_of(base).len();
        let starts = run_starts_of_model(model, base);
        let mut cuts: Vec<usize> = vec![0, cell_count];
        cuts.extend(starts.iter().map(|c| c.index()));
        for (target, _) in &active {
            match target {
                DesigTarget::Set(digest) => {
                    for (run, _) in &arena.view(digest).runs {
                        cuts.push((run.start as usize).min(cell_count));
                        cuts.push((run.end as usize).min(cell_count));
                    }
                }
                DesigTarget::Chain(cells) => {
                    if let Some(&first) = cells.first() {
                        let idx = first.index();
                        if idx < cell_count {
                            cuts.push(idx);
                            cuts.push(idx + 1);
                        }
                    }
                }
            }
        }
        for (span, _, _) in index.child_spans_at(base, ctx, cell_count, &starts, |c| {
            model.cells_of(base)[c.index()].child
        }) {
            cuts.push(span.start);
            cuts.push(span.end);
        }
        cuts.sort_unstable();
        cuts.dedup();

        let scopes = scopes_fn(term)?;
        let mut export = BTreeMap::new();
        let mut local = BTreeMap::new();
        let mut boards = BoardDesigCounts::new();
        if let Some(desig) = own_desig {
            *export.entry(desig).or_default() += 1;
        }
        for win in cuts.windows(2) {
            let (s, e) = (win[0], win[1]);
            if s >= e {
                continue;
            }
            let rep_cell = LocalCell(s as u32);
            let child = model.cells_of(base)[s].child;
            let c_ctx = index.child_context(base, ctx, rep_cell, child);
            let mut sub_active = Vec::new();
            for (target, desig) in &active {
                match target {
                    DesigTarget::Set(digest) => {
                        if let Some(below) = arena.below(digest, rep_cell) {
                            sub_active.push((DesigTarget::Set(below.to_owned()), desig.clone()));
                        }
                    }
                    DesigTarget::Chain(cells) => {
                        if cells.first().copied() == Some(rep_cell) {
                            sub_active
                                .push((DesigTarget::Chain(cells[1..].to_vec()), desig.clone()));
                        }
                    }
                }
            }
            let span_len = (e - s) as u128;
            let (child_export, child_boards) = fold_expected_unit(
                model, arena, index, scopes_fn, bound_of, per_author, memo, child, c_ctx,
                sub_active,
            )?;
            merge_desig(
                if scopes { &mut local } else { &mut export },
                &child_export,
                span_len,
            )?;
            for ((b_key, d), cnt) in child_boards {
                let add = cnt
                    .checked_mul(span_len)
                    .context("designator count overflow")?;
                let slot = boards.entry((b_key, d)).or_default();
                *slot = slot.checked_add(add).context("designator count overflow")?;
            }
        }
        if scopes {
            for (d, cnt) in local {
                let slot = boards.entry((Some((term, ctx)), d)).or_default();
                *slot = slot.checked_add(cnt).context("designator count overflow")?;
            }
        }
        let res = (export, boards);
        memo.insert(key, res.clone());
        Ok(res)
    }

    let (exp_root, mut exp_boards) = fold_expected_unit(
        model,
        &arena,
        &index,
        &scopes_fn,
        bound_of,
        &per_author,
        &mut unit_memo,
        model.root,
        0,
        Vec::new(),
    )?;
    for (d, cnt) in exp_root {
        let slot = exp_boards.entry((None, d)).or_default();
        *slot = slot.checked_add(cnt).context("designator count overflow")?;
    }
    let expected_counts = exp_boards;

    ensure!(
        actual_counts == expected_counts,
        "stored ReferenceDesignators rows differ from authored RT_REFERENCE_DESIGNATOR clauses"
    );
    Ok(())
}

// -------------------------------------------------------------------------------------------------
// B. Power budgets (named scopes + PathSet scopes + PathSet/explicit members)

#[derive(Clone)]
pub(crate) struct AuthoredPowerClause {
    pub terms: Vec<TermKey>,
    pub property: P,
    pub kind: ObjectKind,
    pub target: Option<String>,
    pub target_set: Option<SetRef>,
    pub value: ConstraintValue,
    pub value_sets: Vec<SetRef>,
    pub origin: String,
    pub obligation: Option<ConstraintObligation>,
}

impl AuthoredPowerClause {
    pub(crate) fn from_evaluated(model: &Model, evaluated: &Evaluated) -> Vec<Self> {
        let is_power = |p: P| matches!(p, P::PowerMembers | P::MaxPowerMilliwatts);
        let mut out = Vec::new();
        for o in &evaluated.root.obligations {
            if is_power(o.property) {
                out.push(AuthoredPowerClause {
                    terms: vec![model.root],
                    property: o.property,
                    kind: o.kind,
                    target: Some(o.target.clone()),
                    target_set: None,
                    value: o.value.clone(),
                    value_sets: Vec::new(),
                    origin: format!("{} {}", o.source_description(), o.property.name()),
                    obligation: Some(o.clone()),
                });
            }
        }
        for scoped in &evaluated.scoped {
            let o = &scoped.obligation;
            if !is_power(o.property) {
                continue;
            }
            let (target, target_set) = match &o.target {
                ClauseTarget::Name(n) => (Some(n.clone()), None),
                ClauseTarget::Set(s) => (None, Some(s.clone())),
            };
            out.push(AuthoredPowerClause {
                terms: vec![TermKey(scoped.term)],
                property: o.property,
                kind: o.kind,
                target,
                target_set,
                value: o.value.clone(),
                value_sets: scoped.value_sets.clone(),
                origin: format!("{} {}", o.source_description(), o.property.name()),
                obligation: o.as_obligation().ok(),
            });
        }
        out
    }

    pub(crate) fn from_capture(model: &Model, capture: &Capture) -> Result<Vec<Self>> {
        let is_power = |p: P| matches!(p, P::PowerMembers | P::MaxPowerMilliwatts);
        let mut out = Vec::new();
        for o in &capture.root_constraints().obligations {
            if is_power(o.property) {
                out.push(AuthoredPowerClause {
                    terms: vec![model.root],
                    property: o.property,
                    kind: o.kind,
                    target: Some(o.target.clone()),
                    target_set: None,
                    value: o.value.clone(),
                    value_sets: Vec::new(),
                    origin: format!("{} {}", o.source_description(), o.property.name()),
                    obligation: Some(o.clone()),
                });
            }
        }
        let mut scoped_entries = Vec::new();
        for (id, def, placements, obligations) in capture.block_scopes() {
            let relevant: Vec<_> = obligations
                .iter()
                .filter(|c| is_power(c.obligation.property))
                .collect();
            if relevant.is_empty() {
                continue;
            }
            let authors = Capture::effective_authors(model, TermKey(id), def, placements)?;
            for entry in relevant {
                scoped_entries.push((entry.ordinal, authors.clone(), entry));
            }
        }
        scoped_entries.sort_by_key(|(ord, _, _)| *ord);
        for (_, authors, entry) in scoped_entries {
            let o = &entry.obligation;
            out.push(AuthoredPowerClause {
                terms: authors,
                property: o.property,
                kind: o.kind,
                target: entry.target_set.is_none().then(|| o.target.clone()),
                target_set: entry.target_set.clone(),
                value: o.value.clone(),
                value_sets: entry.value_sets.clone(),
                origin: format!("{} {}", o.source_description(), o.property.name()),
                obligation: Some(o.clone()),
            });
        }
        Ok(out)
    }
}

/// Derive canonical `(PowerBudgetAssessment, Membership)` for both named and `PathSet` scope
/// targets without listing placements.
pub(crate) fn derive_power_budgets(
    model: &Model,
    clauses: &[AuthoredPowerClause],
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<(Vec<PowerBudgetAssessment>, Membership)> {
    derive_power_budgets_with_root(model, clauses, bound_of, None)
}

pub(crate) fn derive_power_budgets_with_root(
    model: &Model,
    clauses: &[AuthoredPowerClause],
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    root_constraints: Option<&fabric_verilog::constraints::ConstraintSet>,
) -> Result<(Vec<PowerBudgetAssessment>, Membership)> {
    let mut exact = Membership::default();
    if clauses.is_empty() {
        return Ok((Vec::new(), exact));
    }
    let (inventory, slots) = saved_cell_inventory(model)?;
    let mut arena = SetArena::new();
    let index = ContextIndex::new(model);

    enum PreparedKind {
        Members {
            unique: BTreeSet<String>,
            explicit_chains: Vec<Chain>,
            value_digests: Vec<String>,
        },
        Cap(u64),
    }

    #[derive(Clone)]
    enum ScopeTarget {
        Set(String),
        Chain(Vec<LocalCell>),
    }

    struct PreparedClause<'a> {
        origin: &'a str,
        obligation: Option<&'a ConstraintObligation>,
        target: ScopeTarget,
        kind: PreparedKind,
    }

    // Group prepared clauses by `author` term.
    let mut by_author: BTreeMap<TermKey, Vec<PreparedClause<'_>>> = BTreeMap::new();
    for clause in clauses {
        ensure!(
            clause.kind == ObjectKind::Cell,
            "{}: {} requires a cell scope",
            clause.origin,
            clause.property.name()
        );
        for &author in &clause.terms {
            if model.placement_counts.get(&author).copied().unwrap_or(0) == 0 {
                continue;
            }
            let target = if let Some(set_ref) = &clause.target_set {
                let mut rebased = set_ref.clone();
                rebased.scope = author.0;
                let Some(rel) = arena.add_ref(&inventory, &rebased, u64::MAX, &slots)? else {
                    continue;
                };
                ensure!(
                    rel.kind == ObjectKind::Cell,
                    "{}: {} requires a cell scope",
                    clause.origin,
                    clause.property.name()
                );
                ScopeTarget::Set(rel.digest)
            } else {
                let target_name = clause.target.as_deref().unwrap_or_default();
                let prefix = model_first_path(model, author);
                let scope_path = join(&prefix, target_name);
                let Some((_, chain, tail)) = resolve_model_chain(model, author, target_name) else {
                    bail!(
                        "power budget {scope_path}: {}: missing typed power budget scope {scope_path}",
                        clause.origin
                    );
                };
                ensure!(
                    tail.is_empty() && !chain.is_empty(),
                    "power budget {scope_path}: {}: missing typed power budget scope {scope_path}",
                    clause.origin
                );
                ScopeTarget::Chain(chain.into_iter().map(|(_, c)| c).collect())
            };

            let kind = match (clause.property, &clause.value) {
                (P::PowerMembers, ConstraintValue::CellReferences { cells }) => {
                    let mut value_digests = Vec::with_capacity(clause.value_sets.len());
                    for set_ref in &clause.value_sets {
                        let mut rebased = set_ref.clone();
                        rebased.scope = author.0;
                        if let Some(rel) = arena.add_ref(&inventory, &rebased, u64::MAX, &slots)? {
                            value_digests.push(rel.digest);
                        }
                    }
                    ensure!(
                        !cells.is_empty() || !value_digests.is_empty(),
                        "{}: power budget requires explicit nonempty membership",
                        clause.origin
                    );
                    let unique: BTreeSet<String> = cells.iter().cloned().collect();
                    ensure!(
                        unique.len() == cells.len(),
                        "{}: duplicate power budget member",
                        clause.origin
                    );
                    let mut explicit_chains = Vec::with_capacity(unique.len());
                    for name in &unique {
                        let Some((_, m_chain, tail)) = resolve_model_chain(model, author, name)
                        else {
                            bail!("{}: missing typed member identity {name}", clause.origin);
                        };
                        ensure!(
                            tail.is_empty() && !m_chain.is_empty(),
                            "{}: missing typed member identity {name}",
                            clause.origin
                        );
                        explicit_chains.push(m_chain);
                    }
                    PreparedKind::Members {
                        unique,
                        explicit_chains,
                        value_digests,
                    }
                }
                (P::MaxPowerMilliwatts, ConstraintValue::Unsigned(cap)) => PreparedKind::Cap(*cap),
                _ => bail!(
                    "invalid typed power budget clause {}",
                    clause.property.name()
                ),
            };

            by_author.entry(author).or_default().push(PreparedClause {
                origin: &clause.origin,
                obligation: clause.obligation.as_ref(),
                target,
                kind,
            });
        }
    }

    let part_kind = |term: TermKey, at: &str| -> Result<Kind> {
        let bound = bound_of(term)?
            .with_context(|| format!("missing physical specification for power member {at}"))?;
        bound_kind(&bound, at)
    };

    let mut collected: BTreeMap<(TermKey, String), PowerBudgetAssessment> = BTreeMap::new();
    let mut memo: HashMap<String, Kinds> = HashMap::new();

    for (author, author_clauses) in by_author {
        let author_prefix = model_first_path(model, author);
        let author_placements = model.placement_counts.get(&author).copied().unwrap_or(1);
        let active_targets: Vec<(usize, ScopeTarget)> = author_clauses
            .iter()
            .enumerate()
            .map(|(i, c)| (i, c.target.clone()))
            .collect();
        let active_values: BTreeMap<usize, Vec<String>> = author_clauses
            .iter()
            .enumerate()
            .filter_map(|(i, c)| match &c.kind {
                PreparedKind::Members { value_digests, .. } => Some((i, value_digests.clone())),
                PreparedKind::Cap(_) => None,
            })
            .collect();

        #[allow(clippy::too_many_arguments)]
        fn walk_scopes(
            model: &Model,
            arena: &SetArena,
            index: &ContextIndex,
            author: TermKey,
            author_prefix: &str,
            author_placements: u128,
            author_clauses: &[PreparedClause<'_>],
            root_constraints: Option<&fabric_verilog::constraints::ConstraintSet>,
            part_kind: &dyn Fn(TermKey, &str) -> Result<Kind>,
            memo: &mut HashMap<String, Kinds>,
            exact: &mut Membership,
            collected: &mut BTreeMap<(TermKey, String), PowerBudgetAssessment>,
            at_term: TermKey,
            at_ctx: u32,
            rep_chain: &mut Chain,
            run_mult: u128,
            active_targets: Vec<(usize, ScopeTarget)>,
            active_values: BTreeMap<usize, Vec<String>>,
        ) -> Result<()> {
            let matching: Vec<usize> = active_targets
                .iter()
                .filter_map(|(i, target)| {
                    let is_own = match target {
                        ScopeTarget::Set(d) => arena.view(d).own,
                        ScopeTarget::Chain(c) => c.is_empty(),
                    };
                    is_own.then_some(*i)
                })
                .collect();

            if !matching.is_empty() {
                let rel_scope = render_chain_in(model, rep_chain);
                let scope_path = join(author_prefix, &rel_scope);
                let origins = matching
                    .iter()
                    .map(|&i| author_clauses[i].origin)
                    .collect::<Vec<_>>()
                    .join("; ");
                let assessed = (|| -> Result<PowerBudgetAssessment> {
                    ensure!(
                        !rep_chain.is_empty(),
                        "missing typed power budget scope {scope_path}"
                    );
                    let mut abs_chain = Vec::new();
                    if !author_prefix.is_empty() {
                        let Some((_, root_chain, tail)) =
                            resolve_model_chain(model, model.root, author_prefix)
                        else {
                            bail!("power budget scope has no absolute term address");
                        };
                        ensure!(
                            tail.is_empty(),
                            "power budget scope has no absolute term address"
                        );
                        abs_chain.extend(root_chain.iter().map(|&(_, c)| c.0));
                    }
                    abs_chain.extend(rep_chain.iter().map(|&(_, c)| c.0));
                    let mut selection = PowerScope {
                        chain: abs_chain,
                        explicit: Vec::new(),
                        sets: Vec::new(),
                    };
                    let mut kinds = Kinds::new();
                    let mut membership: Option<(&BTreeSet<String>, Vec<String>)> = None;
                    let mut caps = Vec::new();
                    for &idx in &matching {
                        match &author_clauses[idx].kind {
                            PreparedKind::Members {
                                unique,
                                explicit_chains,
                                ..
                            } => {
                                let descended = active_values
                                    .get(&idx)
                                    .cloned()
                                    .unwrap_or_default();
                                ensure!(
                                    descended.len()
                                        == match &author_clauses[idx].kind {
                                            PreparedKind::Members { value_digests, .. } =>
                                                value_digests.len(),
                                            _ => 0,
                                        },
                                    "power budget member set is outside scope {scope_path}"
                                );
                                match &membership {
                                    Some((prev_u, prev_d)) => ensure!(
                                        *prev_u == unique && *prev_d == descended,
                                        "conflicting exact power budget membership"
                                    ),
                                    None => {
                                        membership = Some((unique, descended.clone()));
                                        let mut ordered_explicit: Vec<(&Chain, &str)> =
                                            explicit_chains
                                                .iter()
                                                .zip(unique.iter())
                                                .map(|(c, n)| (c, n.as_str()))
                                                .collect();
                                        ordered_explicit.sort_by(|a, b| a.0.cmp(b.0));
                                        for pair in ordered_explicit.windows(2) {
                                            let (a_chain, a_name) = pair[0];
                                            let (b_chain, b_name) = pair[1];
                                            ensure!(
                                                !b_chain.starts_with(a_chain),
                                                "overlapping ancestor/descendant power budget members {a_name} and {b_name}"
                                            );
                                        }
                                        for (name, m_chain) in unique.iter().zip(explicit_chains) {
                                            ensure!(
                                                m_chain.len() > rep_chain.len()
                                                    && m_chain.starts_with(rep_chain),
                                                "power budget member {name} is outside scope {scope_path}"
                                            );
                                            let rel_cells = &m_chain[rep_chain.len()..];
                                            for node in &descended {
                                                let mut cur = node.as_str();
                                                let mut hit = true;
                                                for &(_, cell) in rel_cells {
                                                    if arena.view(cur).own {
                                                        bail!("overlapping ancestor/descendant power budget members: {name}");
                                                    }
                                                    match arena.below(cur, cell) {
                                                        Some(next) => cur = next,
                                                        None => {
                                                            hit = false;
                                                            break;
                                                        }
                                                    }
                                                }
                                                if hit {
                                                    let v = arena.view(cur);
                                                    ensure!(
                                                        !v.own && v.runs.is_empty(),
                                                        "overlapping ancestor/descendant power budget members: {name}"
                                                    );
                                                }
                                            }
                                            selection.explicit.push(
                                                m_chain[rep_chain.len()..]
                                                    .iter()
                                                    .map(|(_, cell)| cell.0)
                                                    .collect(),
                                            );
                                            let part = term_in(model, m_chain);
                                            let mut one = part_kind(part, name)?;
                                            one.first = name.clone();
                                            merge_named(&mut kinds, one)?;
                                        }
                                        for node in &descended {
                                            ensure!(
                                                !arena.view(node).own,
                                                "power budget member is the scope {scope_path} itself"
                                            );
                                            let below = fold_set(
                                                arena,
                                                node,
                                                memo,
                                                &|t| part_kind(t, &model.terms[&t].label),
                                                &|t, cell| model.cells_of(t)[cell.0 as usize].name.clone(),
                                            )?;
                                            exact.record_set(arena, node);
                                            selection.sets.push(node.clone());
                                            merge(&mut kinds, &below, 1, &rel_scope)?;
                                        }
                                    }
                                }
                            }
                            PreparedKind::Cap(cap) => caps.push(*cap),
                        }
                    }
                    membership.context("power budget cap requires explicit RT_POWER_MEMBERS")?;
                    let effective_cap_milliwatts = caps
                        .iter()
                        .copied()
                        .min()
                        .context("power budget membership requires RT_MAX_POWER_MILLIWATTS")?;
                    let groups: Vec<MemberGroup> = kinds
                        .iter()
                        .map(|k| MemberGroup {
                            first: join(author_prefix, &k.first),
                            count: k.count,
                            power_milliwatts: k.power_milliwatts,
                            basis: k.basis,
                        })
                        .collect();
                    let (basis, used) = fold_members(&scope_path, &groups)?;
                    let used_milliwatts = u64::try_from(used)
                        .ok()
                        .context("power budget arithmetic overflow")?;
                    if used_milliwatts > effective_cap_milliwatts {
                        let mut rejection = ConstraintRejection::new(format!(
                            "power budget {scope_path} uses {used_milliwatts} mW, exceeding {effective_cap_milliwatts} mW"
                        ));
                        if let Some(root_set) = root_constraints {
                            let placed_obligations: Vec<ConstraintObligation> = matching
                                .iter()
                                .filter_map(|&i| {
                                    let mut ob = author_clauses[i].obligation.cloned()?;
                                    if author != model.root {
                                        ob.target = scope_path.clone();
                                        ob.scope = Some(author_prefix.to_owned());
                                    }
                                    Some(ob)
                                })
                                .collect();
                            rejection =
                                rejection.with_obligations(placed_obligations.iter(), root_set);
                        }
                        return Err(rejection.into());
                    }
                    exact.scopes.entry(scope_path.clone()).or_insert(selection);
                    exact.policies.entry(scope_path.clone()).or_insert(AuthoredPolicy {
                        declaring_term: author.0,
                        caps_milliwatts: caps,
                    });
                    let total_placements = author_placements
                        .checked_mul(run_mult)
                        .context("power budget placement count overflow")?;
                    Ok(PowerBudgetAssessment {
                        scope: scope_path.clone(),
                        basis,
                        members: kinds
                            .iter()
                            .map(|k| PowerMemberAssessment {
                                cell: join(author_prefix, &k.first),
                                specification: k.specification.clone(),
                                count: u64::try_from(k.count).unwrap_or(u64::MAX),
                                power_milliwatts: k.power_milliwatts,
                            })
                            .collect(),
                        used_milliwatts,
                        effective_cap_milliwatts,
                        placements: u64::try_from(total_placements).unwrap_or(u64::MAX),
                    })
                })()
                .with_context(|| format!("power budget {scope_path}: {origins}"))?;
                collected.insert((author, rel_scope), assessed);
            }

            // Descend into child cell spans split by targets, values, and ContextIndex.
            let base = model.terms[&at_term].variant_of.unwrap_or(at_term);
            let cell_count = model.cells_of(base).len();
            if cell_count == 0 {
                return Ok(());
            }
            let starts = run_starts_of_model(model, base);
            let mut cuts: Vec<usize> = vec![0, cell_count];
            cuts.extend(starts.iter().map(|c| c.index()));
            for (_, target) in &active_targets {
                match target {
                    ScopeTarget::Set(digest) => {
                        for (run, _) in &arena.view(digest).runs {
                            cuts.push((run.start as usize).min(cell_count));
                            cuts.push((run.end as usize).min(cell_count));
                        }
                    }
                    ScopeTarget::Chain(cells) => {
                        if let Some(&first) = cells.first() {
                            let idx = first.index();
                            if idx < cell_count {
                                cuts.push(idx);
                                cuts.push(idx + 1);
                            }
                        }
                    }
                }
            }
            for digests in active_values.values() {
                for digest in digests {
                    for (run, _) in &arena.view(digest).runs {
                        cuts.push((run.start as usize).min(cell_count));
                        cuts.push((run.end as usize).min(cell_count));
                    }
                }
            }
            for (span, _, _) in index.child_spans_at(base, at_ctx, cell_count, &starts, |c| {
                model.cells_of(base)[c.index()].child
            }) {
                cuts.push(span.start);
                cuts.push(span.end);
            }
            cuts.sort_unstable();
            cuts.dedup();

            for win in cuts.windows(2) {
                let (s, e) = (win[0], win[1]);
                if s >= e {
                    continue;
                }
                let rep_cell = LocalCell(s as u32);
                let child = model.cells_of(base)[s].child;
                let c_ctx = index.child_context(base, at_ctx, rep_cell, child);
                let next_targets: Vec<(usize, ScopeTarget)> = active_targets
                    .iter()
                    .filter_map(|(i, target)| match target {
                        ScopeTarget::Set(digest) => arena
                            .below(digest, rep_cell)
                            .map(|below| (*i, ScopeTarget::Set(below.to_owned()))),
                        ScopeTarget::Chain(cells) => (cells.first().copied() == Some(rep_cell))
                            .then(|| (*i, ScopeTarget::Chain(cells[1..].to_vec()))),
                    })
                    .collect();
                if next_targets.is_empty() {
                    continue;
                }
                let next_values: BTreeMap<usize, Vec<String>> = active_values
                    .iter()
                    .filter_map(|(&i, ds)| {
                        let sub: Vec<_> = ds
                            .iter()
                            .filter_map(|d| arena.below(d, rep_cell).map(str::to_owned))
                            .collect();
                        (!sub.is_empty()).then_some((i, sub))
                    })
                    .collect();
                let span_len = (e - s) as u128;
                let next_mult = run_mult
                    .checked_mul(span_len)
                    .context("power budget multiplicity overflow")?;
                rep_chain.push((base, rep_cell));
                walk_scopes(
                    model,
                    arena,
                    index,
                    author,
                    author_prefix,
                    author_placements,
                    author_clauses,
                    root_constraints,
                    part_kind,
                    memo,
                    exact,
                    collected,
                    child,
                    c_ctx,
                    rep_chain,
                    next_mult,
                    next_targets,
                    next_values,
                )?;
                rep_chain.pop();
            }
            Ok(())
        }

        let mut rep_chain = Vec::new();
        walk_scopes(
            model,
            &arena,
            &index,
            author,
            &author_prefix,
            author_placements,
            &author_clauses,
            root_constraints,
            &part_kind,
            &mut memo,
            &mut exact,
            &mut collected,
            author,
            0,
            &mut rep_chain,
            1,
            active_targets,
            active_values,
        )?;
    }

    Ok((collected.into_values().collect(), exact))
}

/// Verify stored `power_budgets`, `power_budget_membership`, and `power_budget_authored_caps`
/// against `Capture` using the single shared derivation.
pub(crate) fn verify_power_budgets(stored: &StoredModel, capture: Option<&Capture>) -> Result<()> {
    let clauses = match capture {
        Some(c) => AuthoredPowerClause::from_capture(&stored.model, c)?,
        None => Vec::new(),
    };
    let bound_cache: std::cell::RefCell<HashMap<TermKey, Option<Arc<BoundSpecification>>>> =
        std::cell::RefCell::new(HashMap::new());
    let bound_of = |term: TermKey| -> Result<Option<Arc<BoundSpecification>>> {
        if let Some(cached) = bound_cache.borrow().get(&term) {
            return Ok(cached.clone());
        }
        let found = match stored.bindings.terms.get(&term) {
            Some(oid) => Some(Arc::new(crate::verilog_persistence::bound_from_tables(
                &stored.bindings.specifications,
                &stored.bindings.bindings,
                oid,
            )?)),
            None => None,
        };
        bound_cache.borrow_mut().insert(term, found.clone());
        Ok(found)
    };
    let (expected_assessments, expected_membership) =
        derive_power_budgets(&stored.model, &clauses, &bound_of)?;

    if expected_assessments.is_empty() {
        ensure!(
            !stored.producer.contains_key("power_budgets")
                && !stored.producer.contains_key(power_membership::FACT)
                && !stored.producer.contains_key(power_membership::POLICY_FACT),
            "stored power budgets exist without authored power-budget clauses"
        );
        return Ok(());
    }
    let stored_budgets: Vec<PowerBudgetAssessment> = serde_json::from_value(
        stored
            .producer
            .get("power_budgets")
            .context("missing stored power budgets")?
            .get("assessments")
            .context("missing stored power assessments")?
            .clone(),
    )?;
    ensure!(
        stored_budgets == expected_assessments,
        "stored power_budgets assessments differ from derived budgets"
    );
    let stored_membership: Membership = serde_json::from_value(
        stored
            .producer
            .get(power_membership::FACT)
            .context("exact power-budget membership was not stored in this model")?
            .clone(),
    )?;
    ensure!(
        stored_membership.scopes == expected_membership.scopes
            && stored_membership.nodes == expected_membership.nodes,
        "stored power_budget_membership differs from derived membership"
    );
    let stored_policies: BTreeMap<String, AuthoredPolicy> = serde_json::from_value(
        stored
            .producer
            .get(power_membership::POLICY_FACT)
            .context("missing stored power_budget_authored_caps")?
            .clone(),
    )?;
    ensure!(
        stored_policies == expected_membership.policies,
        "stored power_budget_authored_caps differs from authored caps"
    );
    Ok(())
}

// -------------------------------------------------------------------------------------------------
// C. Cable endpoint incidence & multi-mode selection

/// Generalized `cable_pin_closes_above`: prove that an exported cable pin closes in every
/// placing context above `wrapper`, and collect the compatible modes at each closing boundary.
///
/// Works across `Scope::Root`, `Scope::Block`, `Scope::Selection`, multi-mode cables, harnesses,
/// and exported/onward board ports without listing placements.
pub(crate) fn prove_cable_pin_incidence(
    source: &impl ModeSource,
    parents: &[Vec<(TermKey, Vec<LocalCell>)>],
    wrapper: TermKey,
    cable: &[LocalCell],
    pin: LocalPin,
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<Vec<BTreeSet<crate::verilog_internal::ModeKey>>>> {
    let Some((net, offset)) = terminal_net_export_in(source, wrapper, cable, pin)? else {
        return Ok(None);
    };
    let ends = |term: TermKey, net: LocalNet, offset: u64| -> Result<Vec<Attached>> {
        let pins = resolve_net_in(source, term, net, offset)?
            .into_iter()
            .map(|(chain, pin)| Pinned { chain, pin })
            .collect();
        attached(source, term, pins)
    };
    fn mated_pair(ends: &[Attached]) -> Option<(&Attached, &Attached)> {
        let [a, b] = ends else { return None };
        if a.kind == ComponentKind::Cable && b.kind != ComponentKind::Cable && b.outer.is_some() {
            Some((a, b))
        } else if b.kind == ComponentKind::Cable
            && a.kind != ComponentKind::Cable
            && a.outer.is_some()
        {
            Some((b, a))
        } else {
            None
        }
    }
    let inside = ends(wrapper, net, offset)?;
    if !inside.iter().any(|end| {
        end.kind == ComponentKind::Cable && end.leaf.chain == cable && end.leaf.pin == pin
    }) || (inside.len() != 1 && mated_pair(&inside).is_none())
    {
        return Ok(None);
    }

    let narrow_closing = |closing_term: TermKey,
                          c_net: LocalNet,
                          c_off: u64|
     -> Result<Option<BTreeSet<crate::verilog_internal::ModeKey>>> {
        let list = ends(closing_term, c_net, c_off)?;
        let Some((cable_end, peer_end)) = mated_pair(&list) else {
            return Ok(None);
        };
        let cable_term = *terms_along(source, closing_term, &cable_end.leaf.chain)
            .last()
            .context("missing cable term at closing boundary")?;
        let Some(cable_bound) = bound_of(cable_term)? else {
            return Ok(None);
        };
        let peer_term = *terms_along(source, closing_term, &peer_end.leaf.chain)
            .last()
            .context("missing peer term at closing boundary")?;
        let Some(peer_bound) = bound_of(peer_term)? else {
            return Ok(None);
        };
        let cable_name = wiring::render_chain(source, closing_term, &cable_end.leaf.chain);
        let peer_name = wiring::render_chain(source, closing_term, &peer_end.leaf.chain);
        let cable_terminal = &cable_bound.specification.terminals[cable_end.leaf.pin.0 as usize];
        let peer_terminal = &peer_bound.specification.terminals[peer_end.leaf.pin.0 as usize];
        let mut export_limits = ExportedModeLimits::new();
        let mut bound_lookup = |t: TermKey| bound_of(t);
        if !passive_requirements::export_mode_limits(
            source,
            closing_term,
            &cable_end.leaf,
            &cable_name,
            &cable_terminal.id,
            &mut bound_lookup,
            &mut export_limits,
        )? || !passive_requirements::export_mode_limits(
            source,
            closing_term,
            &peer_end.leaf,
            &peer_name,
            &peer_terminal.id,
            &mut bound_lookup,
            &mut export_limits,
        )? {
            return Ok(None);
        }
        let mut compatible = verilog::all_cable_modes(&cable_bound);
        let narrow = |c: &mut BTreeSet<crate::verilog_internal::ModeKey>| {
            verilog::narrow_compatible(
                c,
                [
                    (&cable_name, &cable_bound, cable_terminal),
                    (&peer_name, &peer_bound, peer_terminal),
                ],
                &Default::default(),
                &export_limits,
            )
        };
        narrow(&mut compatible)?;
        Ok(Some(compatible))
    };

    let mut per_context = Vec::new();
    let mut open = vec![(wrapper, net, offset)];
    let mut seen = HashSet::from([(wrapper, net, offset)]);
    while let Some((term, net, offset)) = open.pop() {
        let placers = parents.get(term.0 as usize).map_or(&[][..], Vec::as_slice);
        if placers.is_empty() {
            return Ok(None);
        }
        for (parent, cells) in placers {
            let pins = source.pins(*parent)?;
            for &cell in cells {
                let Some((above, bit)) = pins.net_above(cell, net, offset) else {
                    // Unbound port at this placement: physical net stops at `term`.
                    let Some(compat) = narrow_closing(term, net, offset)? else {
                        return Ok(None);
                    };
                    per_context.push(compat);
                    continue;
                };
                if !seen.insert((*parent, above, bit)) {
                    continue;
                }
                if net_has_stub(&pins, above, bit) {
                    open.push((*parent, above, bit));
                } else {
                    let Some(compat) = narrow_closing(*parent, above, bit)? else {
                        return Ok(None);
                    };
                    per_context.push(compat);
                }
            }
        }
    }
    Ok(Some(per_context))
}

/// Compute compatible `ConfiguredCable` candidates for a cable cell at `chain` below `scope`,
/// supporting both closed nets inside `scope` and exported cable pins above `scope` as well as
/// exported/onward board ports.
pub(crate) fn cable_candidates_for_scope(
    source: &impl ModeSource,
    parents: &[Vec<(TermKey, Vec<LocalCell>)>],
    scope: TermKey,
    chain: &[LocalCell],
    name: &str,
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<Vec<ConfiguredCable>>> {
    cable_candidates_for_scope_with_ports(source, parents, scope, chain, name, bound_of, None)
}

fn cable_candidates_for_scope_with_ports(
    source: &impl ModeSource,
    parents: &[Vec<(TermKey, Vec<LocalCell>)>],
    scope: TermKey,
    chain: &[LocalCell],
    name: &str,
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    port_override: Option<(
        &[crate::verilog_constraints::PortChoice],
        &[crate::verilog_constraints::PortChoice],
    )>,
) -> Result<Option<Vec<ConfiguredCable>>> {
    let term = *terms_along(source, scope, chain)
        .last()
        .context("cable path has no term")?;
    let Some(bound) = bound_of(term)? else {
        return Ok(None);
    };
    if bound.specification.kind != ComponentKind::Cable {
        return Ok(None);
    }
    let harness = crate::verilog_harness::is_harness(&bound);
    let terminals = bound.specification.terminals.len();
    if !harness && terminals != 2 {
        return Ok(None);
    }
    let mut dark = Vec::new();
    if harness {
        let spec = &bound.specification;
        let common = crate::verilog_harness::common_face(name, spec)?;
        for branch in crate::verilog_harness::branch_faces(name, spec, common)? {
            let pins = branch
                .lanes
                .iter()
                .map(|lane| {
                    spec.terminals
                        .iter()
                        .position(|t| t.id == lane.id)
                        .map(|i| LocalPin(i as u32))
                        .context("unknown harness branch terminal")
                })
                .collect::<Result<Vec<_>>>()?;
            if wiring::harness_branch_is_dark(source, scope, chain, &pins)? {
                dark.extend(pins);
            }
        }
    }

    let mut compatible = verilog::all_cable_modes(&bound);
    for (idx, terminal) in bound.specification.terminals.iter().enumerate() {
        let local = LocalPin(idx as u32);
        if dark.contains(&local) {
            continue;
        }
        let pin = Pinned {
            chain: chain.to_vec(),
            pin: local,
        };
        if scope != source.root() && !terminal_net_closes_in(source, scope, chain, local)? {
            let Some(per_ctx) =
                prove_cable_pin_incidence(source, parents, scope, chain, local, bound_of)?
            else {
                return Ok(None);
            };
            if per_ctx.is_empty() {
                return Ok(None);
            }
            // Intersect compatible modes when every external context agrees; if contexts differ,
            // fall back to the common intersection (or bail if empty so caller handles per-placement).
            let mut joined = per_ctx[0].clone();
            for ctx_set in &per_ctx[1..] {
                if *ctx_set != per_ctx[0] {
                    joined = joined.intersection(ctx_set).cloned().collect();
                }
            }
            compatible.retain(|k| joined.contains(k));
            continue;
        }
        let Some(ends) = wiring::net_ends(source, scope, &pin)? else {
            return Ok(None);
        };
        let Some(peer) = passive_requirements::mated_end(&ends) else {
            return Ok(None);
        };
        let peer_pin = &peer.leaf;
        let peer_term = source.term_at(scope, &peer_pin.chain);
        let Some(peer_bound) = bound_of(peer_term)? else {
            return Ok(None);
        };
        let peer_name = wiring::render_chain(source, scope, &peer_pin.chain);
        let mut peer_terminal = &peer_bound.specification.terminals[peer_pin.pin.0 as usize];
        if let Some((selected_ports, candidate_ports)) = port_override {
            if let Some(selected_choice) = selected_ports
                .iter()
                .find(|choice| choice.owner == peer_name && choice.terminal == peer_terminal.id)
            {
                if let Some(cand_choice) = candidate_ports.iter().find(|choice| {
                    choice.owner == selected_choice.owner
                        && choice.interface == selected_choice.interface
                        && choice.position == selected_choice.position
                }) {
                    peer_terminal = peer_bound
                        .specification
                        .terminals
                        .iter()
                        .find(|t| t.id == cand_choice.terminal)
                        .with_context(|| {
                            format!(
                                "candidate port terminal {} absent from specification of {}",
                                cand_choice.terminal, peer_name
                            )
                        })?;
                }
            }
        }
        let mut export_limits = ExportedModeLimits::new();
        let mut bound_lookup = |t: TermKey| bound_of(t);
        if !passive_requirements::export_mode_limits(
            source,
            scope,
            &pin,
            name,
            &terminal.id,
            &mut bound_lookup,
            &mut export_limits,
        )? || !passive_requirements::export_mode_limits(
            source,
            scope,
            peer_pin,
            &peer_name,
            &peer_terminal.id,
            &mut bound_lookup,
            &mut export_limits,
        )? {
            return Ok(None);
        }
        let name_owned = name.to_owned();
        verilog::narrow_compatible(
            &mut compatible,
            [
                (&name_owned, &bound, terminal),
                (&peer_name, &peer_bound, peer_terminal),
            ],
            &Default::default(),
            &export_limits,
        )?;
    }

    let candidates = if compatible.is_empty() {
        Vec::new()
    } else {
        let (length, _) = crate::verilog_cable_rows::cable_length(name, &bound)?;
        verilog::cable_candidates_of(&bound, &compatible, length)
    };
    Ok(Some(candidates))
}

// -------------------------------------------------------------------------------------------------
// D. Cable stock assertions & preferences (Net + Cable Cell + coupled candidates)

#[derive(Clone)]
pub(crate) struct AuthoredStockClause {
    pub terms: Vec<TermKey>,
    pub property: P,
    pub kind: ObjectKind,
    pub target: Option<String>,
    pub target_set: Option<SetRef>,
    pub value: ConstraintValue,
    pub obligation: ConstraintObligation,
}

impl AuthoredStockClause {
    pub(crate) fn from_evaluated(model: &Model, evaluated: &Evaluated) -> Vec<Self> {
        let is_stock = |p: P| matches!(p, P::AllowedCableStock | P::PreferredCableStock);
        let mut out = Vec::new();
        for o in &evaluated.root.obligations {
            if is_stock(o.property) {
                out.push(AuthoredStockClause {
                    terms: vec![model.root],
                    property: o.property,
                    kind: o.kind,
                    target: Some(o.target.clone()),
                    target_set: None,
                    value: o.value.clone(),
                    obligation: o.clone(),
                });
            }
        }
        for scoped in &evaluated.scoped {
            let o = &scoped.obligation;
            if !is_stock(o.property) {
                continue;
            }
            let (target, target_set, as_ob) = match &o.target {
                ClauseTarget::Name(n) => {
                    let Ok(as_ob) = o.as_obligation() else {
                        continue;
                    };
                    (Some(n.clone()), None, as_ob)
                }
                ClauseTarget::Set(s) => {
                    let mut cloned = o.clone();
                    cloned.target = ClauseTarget::Name(s.marker());
                    let Ok(as_ob) = cloned.as_obligation() else {
                        continue;
                    };
                    (None, Some(s.clone()), as_ob)
                }
            };
            out.push(AuthoredStockClause {
                terms: vec![TermKey(scoped.term)],
                property: o.property,
                kind: o.kind,
                target,
                target_set,
                value: o.value.clone(),
                obligation: as_ob,
            });
        }
        out
    }

    pub(crate) fn from_capture(model: &Model, capture: &Capture) -> Result<Vec<Self>> {
        let is_stock = |p: P| matches!(p, P::AllowedCableStock | P::PreferredCableStock);
        let mut out = Vec::new();
        for o in &capture.root_constraints().obligations {
            if is_stock(o.property) {
                out.push(AuthoredStockClause {
                    terms: vec![model.root],
                    property: o.property,
                    kind: o.kind,
                    target: Some(o.target.clone()),
                    target_set: None,
                    value: o.value.clone(),
                    obligation: o.clone(),
                });
            }
        }
        let mut scoped_entries = Vec::new();
        for (id, def, placements, obligations) in capture.block_scopes() {
            let relevant: Vec<_> = obligations
                .iter()
                .filter(|c| is_stock(c.obligation.property))
                .collect();
            if relevant.is_empty() {
                continue;
            }
            let authors = Capture::effective_authors(model, TermKey(id), def, placements)?;
            for entry in relevant {
                ensure!(
                    entry.value_sets.is_empty(),
                    "cable stock does not support value sets"
                );
                scoped_entries.push((entry.ordinal, authors.clone(), entry));
            }
        }
        scoped_entries.sort_by_key(|(ord, _, _)| *ord);
        for (_, authors, entry) in scoped_entries {
            let o = &entry.obligation;
            out.push(AuthoredStockClause {
                terms: authors,
                property: o.property,
                kind: o.kind,
                target: entry.target_set.is_none().then(|| o.target.clone()),
                target_set: entry.target_set.clone(),
                value: o.value.clone(),
                obligation: o.clone(),
            });
        }
        Ok(out)
    }
}

/// Validate installed `Cable`-cell stock clauses (`ObjectKind::Cell` on non-`LinkRequest`
/// `ComponentKind::Cable` cells, e.g. `F6-T1-05`) and `Net` stock clauses (named + `PathSet`,
/// root + `current_block`, uniform or non-uniform wiring), returning `PreferenceAssessment`s in
/// canonical `(property, target, cable)` order.
pub(crate) fn validate_cable_stock(
    source: &impl ModeSource,
    model: &Model,
    clauses: &[AuthoredStockClause],
    objectives: &[String],
    wire_at: &mut dyn FnMut(TermKey, &str) -> Result<Option<(LocalNet, u64)>>,
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    is_link_request: &dyn Fn(TermKey, &str) -> Result<bool>,
    net_inv: Option<(
        &fabric_verilog::constraints::BlockInventory,
        &[Vec<LocalCell>],
        u64,
    )>,
    check_missing_objective: bool,
) -> Result<Vec<PreferenceAssessment>> {
    Ok(validate_cable_stock_with_obligations(
        source,
        model,
        clauses,
        objectives,
        wire_at,
        bound_of,
        is_link_request,
        net_inv,
        check_missing_objective,
    )?
    .into_iter()
    .map(|(_, assessment)| assessment)
    .collect())
}

pub(crate) fn validate_cable_stock_partitioned(
    source: &impl ModeSource,
    model: &Model,
    clauses: &[AuthoredStockClause],
    objectives: &[String],
    wire_at: &mut dyn FnMut(TermKey, &str) -> Result<Option<(LocalNet, u64)>>,
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    is_link_request: &dyn Fn(TermKey, &str) -> Result<bool>,
    net_inv: Option<(
        &fabric_verilog::constraints::BlockInventory,
        &[Vec<LocalCell>],
        u64,
    )>,
    check_missing_objective: bool,
) -> Result<(Vec<PreferenceAssessment>, Vec<PreferenceAssessment>)> {
    let mut lr_prefs = Vec::new();
    let non_lr = validate_cable_stock_with_obligations_inner(
        source,
        model,
        clauses,
        objectives,
        wire_at,
        bound_of,
        is_link_request,
        net_inv,
        check_missing_objective,
        Some(&mut lr_prefs),
    )?
    .into_iter()
    .map(|(_, assessment)| assessment)
    .collect();
    Ok((non_lr, lr_prefs))
}

pub(crate) fn validate_cable_stock_with_obligations(
    source: &impl ModeSource,
    model: &Model,
    clauses: &[AuthoredStockClause],
    objectives: &[String],
    wire_at: &mut dyn FnMut(TermKey, &str) -> Result<Option<(LocalNet, u64)>>,
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    is_link_request: &dyn Fn(TermKey, &str) -> Result<bool>,
    net_inv: Option<(
        &fabric_verilog::constraints::BlockInventory,
        &[Vec<LocalCell>],
        u64,
    )>,
    check_missing_objective: bool,
) -> Result<Vec<(Option<ConstraintObligation>, PreferenceAssessment)>> {
    validate_cable_stock_with_obligations_inner(
        source,
        model,
        clauses,
        objectives,
        wire_at,
        bound_of,
        is_link_request,
        net_inv,
        check_missing_objective,
        None,
    )
}

fn validate_cable_stock_with_obligations_inner(
    source: &impl ModeSource,
    model: &Model,
    clauses: &[AuthoredStockClause],
    objectives: &[String],
    wire_at: &mut dyn FnMut(TermKey, &str) -> Result<Option<(LocalNet, u64)>>,
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    is_link_request: &dyn Fn(TermKey, &str) -> Result<bool>,
    net_inv: Option<(
        &fabric_verilog::constraints::BlockInventory,
        &[Vec<LocalCell>],
        u64,
    )>,
    check_missing_objective: bool,
    mut lr_prefs: Option<&mut Vec<PreferenceAssessment>>,
) -> Result<Vec<(Option<ConstraintObligation>, PreferenceAssessment)>> {
    if clauses.is_empty() {
        return Ok(Vec::new());
    }
    let has_stock_objective = objectives.iter().any(|o| o == "RT_PREFERRED_CABLE_STOCK");
    let (inventory, slots) = saved_cell_inventory(model)?;
    let mut arena = SetArena::new();
    let mut exports = NetExports::default();
    let index = ContextIndex::new(model);
    let parents = model_parents(model);

    let mut cell_clauses: Vec<(String, ConstraintObligation, Arc<BoundSpecification>)> = Vec::new();
    let mut net_assessments: Vec<(Option<ConstraintObligation>, PreferenceAssessment)> = Vec::new();

    for clause in clauses {
        match clause.kind {
            ObjectKind::Cell => {
                let ConstraintValue::Alternatives(stocks) = &clause.value else {
                    bail!(
                        "{}: {} requires a set of specification IDs",
                        clause.obligation.source_description(),
                        clause.property.name()
                    );
                };
                ensure!(
                    !stocks.is_empty() && stocks.iter().all(|id| !id.is_empty()),
                    "{}: cable stock set must be nonempty",
                    clause.obligation.source_description()
                );
                for &author in &clause.terms {
                    if model.placement_counts.get(&author).copied().unwrap_or(0) == 0 {
                        continue;
                    }
                    let author_prefix =
                        model_least_path_by(model, author, compare_paths).unwrap_or_default();
                    let mut targets: Vec<(String, String, TermKey)> = Vec::new();
                    if let Some(set_ref) = &clause.target_set {
                        let mut rebased = set_ref.clone();
                        rebased.scope = author.0;
                        if let Some(rel) = arena.add_ref(&inventory, &rebased, u64::MAX, &slots)? {
                            let mut members = Vec::new();
                            arena.members(&rel.digest, &mut members);
                            for (chain, _) in members {
                                let t = if chain.is_empty() {
                                    author
                                } else {
                                    chain
                                        .last()
                                        .map(|&(p, c)| model.cells_of(p)[c.index()].child)
                                        .unwrap()
                                };
                                let rel_path = super::constraints::render_chain_in(model, &chain);
                                targets.push((join(&author_prefix, &rel_path), rel_path, t));
                            }
                        }
                    } else if let Some(target_name) = &clause.target {
                        let Some((leaf, _, tail)) = resolve_model_chain(model, author, target_name)
                        else {
                            bail!("cable stock on cell {target_name} requires a link_request cell");
                        };
                        ensure!(
                            tail.is_empty(),
                            "cable stock on cell {target_name} requires a link_request cell"
                        );
                        targets.push((
                            join(&author_prefix, target_name),
                            target_name.clone(),
                            leaf,
                        ));
                    }
                    for (abs_target, rel_target, leaf_term) in targets {
                        if clause.property == P::PreferredCableStock
                            && is_link_request(author, &abs_target)?
                        {
                            if let Some(lr_out) = lr_prefs.as_deref_mut() {
                                if !check_missing_objective || has_stock_objective {
                                    let count =
                                        model.placement_counts.get(&author).copied().unwrap_or(0);
                                    if author != model.root && count > 1 {
                                        for ctx in super::placement_runs::contexts_of(
                                            &ModelSource::new(model, model),
                                            author,
                                        ) {
                                            let total = super::placement_runs::count(&ctx);
                                            for ord in 0..total {
                                                let chain =
                                                    super::placement_runs::chain_at(&ctx, ord);
                                                let cells: Vec<LocalCell> =
                                                    chain.iter().map(|&(_, c)| c).collect();
                                                let pfx = wiring::render_chain(
                                                    &ModelSource::new(model, model),
                                                    model.root,
                                                    &cells,
                                                );
                                                let each_target = join(&pfx, &rel_target);
                                                let each_leaf = resolve_model_chain(
                                                    model,
                                                    model.root,
                                                    &each_target,
                                                )
                                                .map(|(t, _, _)| t)
                                                .unwrap_or(leaf_term);
                                                let Some(bound) = bound_of(each_leaf)? else {
                                                    bail!("cable stock on cell {each_target} requires a link_request cell");
                                                };
                                                let mut placed_ob = clause.obligation.clone();
                                                placed_ob.target = each_target;
                                                placed_ob.scope = Some(pfx);
                                                lr_out.push(
                                                    crate::verilog_constraints::assess_named_stock(
                                                        &placed_ob,
                                                        &bound.specification.id,
                                                    )?,
                                                );
                                            }
                                        }
                                    } else {
                                        let Some(bound) = bound_of(leaf_term)? else {
                                            bail!("cable stock on cell {abs_target} requires a link_request cell");
                                        };
                                        let mut placed_ob = clause.obligation.clone();
                                        placed_ob.target = abs_target.clone();
                                        if author != model.root {
                                            placed_ob.scope = Some(author_prefix.clone());
                                        }
                                        lr_out.push(
                                            crate::verilog_constraints::assess_named_stock(
                                                &placed_ob,
                                                &bound.specification.id,
                                            )?,
                                        );
                                    }
                                }
                            }
                            continue;
                        }
                        let Some(bound) = bound_of(leaf_term)? else {
                            bail!("cable stock on cell {abs_target} requires a link_request cell");
                        };
                        if bound.specification.kind != ComponentKind::Cable {
                            bail!("cable stock on cell {abs_target} requires a link_request cell");
                        }
                        let mut placed_ob = clause.obligation.clone();
                        placed_ob.target = abs_target.clone();
                        if author != model.root {
                            placed_ob.scope = Some(author_prefix.clone());
                        }
                        cell_clauses.push((abs_target, placed_ob, bound));
                    }
                }
            }
            ObjectKind::Net => {
                let ConstraintValue::Alternatives(stocks) = &clause.value else {
                    bail!(
                        "{}: {} requires a set of specification IDs",
                        clause.obligation.source_description(),
                        clause.property.name()
                    );
                };
                ensure!(
                    !stocks.is_empty() && stocks.iter().all(|id| !id.is_empty()),
                    "{}: cable stock set must be nonempty",
                    clause.obligation.source_description()
                );
                if clause.property == P::PreferredCableStock && check_missing_objective {
                    ensure!(
                        has_stock_objective,
                        "authored preference RT_PREFERRED_CABLE_STOCK requires its manifest objective"
                    );
                }

                for &author in &clause.terms {
                    if model.placement_counts.get(&author).copied().unwrap_or(0) == 0 {
                        continue;
                    }
                    let author_prefix = model_first_path(model, author);
                    let set = if let Some(set_ref) = &clause.target_set {
                        let mut rebased = set_ref.clone();
                        rebased.scope = author.0;
                        let (blocks, cell_map, bits) = match net_inv {
                            Some((nb, ns, bits)) => (nb, ns, bits),
                            None => (&inventory, slots.as_slice(), u64::MAX),
                        };
                        let Some(rel) = arena.add_ref(blocks, &rebased, bits, cell_map)? else {
                            continue;
                        };
                        rel
                    } else {
                        let target_name = clause.target.as_deref().unwrap_or_default();
                        let Some((term, chain, tail)) =
                            resolve_model_chain(model, author, target_name)
                        else {
                            bail!(
                                "{}: {} on {}: target net not found",
                                clause.obligation.source_description(),
                                clause.property.name(),
                                target_name
                            );
                        };
                        arena.named_net(term, &chain, &tail)
                    };
                    let located =
                        match exports
                            .relocate(&mut arena, source, &set, &mut |t, n| wire_at(t, n))?
                        {
                            Some(rel) => rel,
                            None if author != model.root => set.clone(),
                            None => bail!(
                                "{}: {} on {}: unproved exported net",
                                clause.obligation.source_description(),
                                clause.property.name(),
                                clause.obligation.target
                            ),
                        };

                    // Collect cables at each selected wire without listing placements when uniform;
                    // when variant contexts differ (`!uniform_wiring`), context-walk `ContextIndex`.
                    let mut inspect_node = |node_term: TermKey,
                                            rel_net: &str,
                                            abs_prefix: &str|
                     -> Result<()> {
                        let Some((net_term, chain, tail)) =
                            resolve_model_chain(model, node_term, rel_net)
                        else {
                            bail!(
                                "{}: {} on {}: net not found",
                                clause.obligation.source_description(),
                                clause.property.name(),
                                join(abs_prefix, rel_net)
                            );
                        };
                        let Some((net, offset)) = wire_at(net_term, &tail)? else {
                            bail!(
                                "{}: {} on {}: net has no proved wire",
                                clause.obligation.source_description(),
                                clause.property.name(),
                                join(abs_prefix, rel_net)
                            );
                        };
                        let raw_chain: Vec<_> = chain.iter().map(|&(_, c)| c).collect();
                        let ends = climb_and_resolve_named_net(
                            source, node_term, &raw_chain, net, offset,
                        )?;
                        let mut cables = BTreeMap::new();
                        for end in ends.into_iter().filter(|e| e.kind == ComponentKind::Cable) {
                            let c_term = *terms_along(source, node_term, &end.leaf.chain)
                                .last()
                                .context("installed cable has no definition")?;
                            let bound = bound_of(c_term)?
                                .context("installed cable has no specification")?;
                            let c_name = join(
                                abs_prefix,
                                &wiring::render_chain(source, node_term, &end.leaf.chain),
                            );
                            cables.insert(c_name, bound.specification.id.clone());
                        }
                        if cables.is_empty() && net_term != model.root {
                            let mut open = vec![(net_term, net, offset)];
                            let mut seen = HashSet::from([(net_term, net, offset)]);
                            while let Some((t, n, off)) = open.pop() {
                                for (parent, cells) in
                                    parents.get(t.0 as usize).into_iter().flatten()
                                {
                                    for &cell in cells {
                                        if let Some((above, bit)) =
                                            source.named_net_above(*parent, cell, n, off)?
                                        {
                                            if !seen.insert((*parent, above, bit)) {
                                                continue;
                                            }
                                            let p_ends = climb_and_resolve_named_net(
                                                source,
                                                *parent,
                                                &[],
                                                above,
                                                bit,
                                            )?;
                                            let p_prefix = model_first_path(model, *parent);
                                            for end in p_ends
                                                .into_iter()
                                                .filter(|e| e.kind == ComponentKind::Cable)
                                            {
                                                let c_term =
                                                    *terms_along(source, *parent, &end.leaf.chain)
                                                        .last()
                                                        .context(
                                                            "installed cable has no definition",
                                                        )?;
                                                let bound = bound_of(c_term)?.context(
                                                    "installed cable has no specification",
                                                )?;
                                                let c_name = join(
                                                    &p_prefix,
                                                    &wiring::render_chain(
                                                        source,
                                                        *parent,
                                                        &end.leaf.chain,
                                                    ),
                                                );
                                                cables
                                                    .insert(c_name, bound.specification.id.clone());
                                            }
                                            if *parent != model.root {
                                                open.push((*parent, above, bit));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ensure!(
                            !cables.is_empty(),
                            "allowed-stock target has no realized physical cable"
                        );
                        let abs_target = join(abs_prefix, rel_net);
                        match clause.property {
                            P::AllowedCableStock => {
                                for (c_name, stock) in &cables {
                                    installed_stock_in(c_name, stock, stocks).map_err(|e| {
                                        if let Some(rej) = e.downcast_ref::<ConstraintRejection>() {
                                            anyhow::Error::new(rej.clone().with_obligations(
                                                [&clause.obligation],
                                                &crate::verilog_constraints::uninvoked(),
                                            ))
                                        } else {
                                            e
                                        }
                                    })?;
                                }
                            }
                            P::PreferredCableStock => {
                                let mut placed = clause.obligation.clone();
                                placed.target = abs_target;
                                if author != model.root {
                                    placed.scope = Some(author_prefix.clone());
                                }
                                for (c_name, stock) in &cables {
                                    net_assessments.push((
                                        Some(placed.clone()),
                                        assess_network_preference(&placed, c_name, stock)?,
                                    ));
                                }
                            }
                            _ => {}
                        }
                        Ok(())
                    };

                    // Walk SetArena DAG; if `clause.property == AllowedCableStock` and uniform,
                    // each SetArena digest is checked once! If `PreferredCableStock`, materialize
                    // per placed witness only when needed for `PreferenceAssessment`s.
                    let mut checked_digests = HashSet::new();
                    let mut stack = vec![(located.digest, author_prefix.clone())];
                    while let Some((digest, pfx)) = stack.pop() {
                        if clause.property == P::AllowedCableStock
                            && net_bindings::uniform_wiring(model)
                            && !checked_digests.insert(digest.clone())
                        {
                            continue;
                        }
                        let view = arena.view(&digest);
                        for tail in &view.tails {
                            inspect_node(view.term, tail, &pfx)?;
                        }
                        for group in arena.wire_groups(&digest) {
                            let mut aliases = Vec::new();
                            arena.members(&group.members, &mut aliases);
                            for (a_chain, a_tail) in aliases {
                                if let Some(a_tail) = a_tail {
                                    let rel_a = join(&render_chain_in(model, &a_chain), &a_tail);
                                    inspect_node(view.term, &rel_a, &pfx)?;
                                }
                            }
                        }
                        for (run, below) in &view.runs {
                            if clause.property == P::AllowedCableStock
                                && net_bindings::uniform_wiring(model)
                            {
                                let rep_cell = LocalCell(run.start);
                                let c_name =
                                    model.cells_of(view.term)[rep_cell.index()].name.clone();
                                stack.push((below.clone(), join(&pfx, &c_name)));
                            } else {
                                for idx in run.start..run.end {
                                    let c_name =
                                        model.cells_of(view.term)[idx as usize].name.clone();
                                    stack.push((below.clone(), join(&pfx, &c_name)));
                                }
                            }
                        }
                    }
                }
            }
            _ => bail!("stock clause requires cell or net target"),
        }
    }

    // Check Cell-targeted Cable stock in natural path order (matching Flat).
    cell_clauses
        .sort_by(|a, b| compare_paths(&a.0, &b.0).then_with(|| a.1.property.cmp(&b.1.property)));
    let mut assessments = net_assessments;
    for (target, obligation, bound) in &cell_clauses {
        match obligation.property {
            P::AllowedCableStock => {
                let ConstraintValue::Alternatives(allowed) = &obligation.value else {
                    bail!("allowed cable stock requires a set of specification IDs");
                };
                installed_stock_in(target, &bound.specification.id, allowed).with_context(
                    || {
                        format!(
                            "{}: {} on {}",
                            obligation.source_description(),
                            obligation.property.name(),
                            obligation.target
                        )
                    },
                )?;
            }
            P::PreferredCableStock => {
                if check_missing_objective {
                    ensure!(
                        has_stock_objective,
                        "authored preference RT_PREFERRED_CABLE_STOCK requires its manifest objective"
                    );
                }
                assessments.push((
                    None,
                    assess_named_stock(obligation, &bound.specification.id)?,
                ));
            }
            _ => {}
        }
    }

    let _ = index;
    assessments.sort_by(|(_, a), (_, b)| {
        (a.property, &a.target, &a.cable).cmp(&(b.property, &b.target, &b.cable))
    });
    Ok(assessments)
}

#[cfg(test)]
mod tests;
