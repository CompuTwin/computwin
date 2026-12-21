//! Replay the power exports of a repeated, outward-facing internal owner.
use super::{
    LocalCell, LocalPin, ModelSource, PartSource, PlacementContexts, PlacementNames, PowerPart,
    PowerView, Structure, Table, TermKey, WireSource,
};
use crate::{
    build::{
        board::Parents,
        wiring::{canonical, render_chain, Pinned},
    },
    model_store::StoredModel,
};
use anyhow::Result;
use fabric_validate::{
    conductor_checks::{
        power_budget_report, power_terminal_report, PowerBudgetReport, PowerTerminalReport,
    },
    CheckResult,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn checks(stored: &StoredModel) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    if !model.rows.keys().any(|key| key.table == Table::PowerParts)
        || !super::saved_power_conductors_absent(stored)?
        || !power_facts_hold(stored)?
    {
        return Ok(None);
    }

    let names = PlacementNames::new(model);
    let locate = |path: &str| names.find(path);
    let mut view = PowerView {
        model,
        source: ModelSource::new(model, model),
        boundary: BTreeSet::new(),
        locate: &locate,
        without_conductors: true,
    };
    let parents = Parents::of(&view.source);
    let root = view.source.root();
    if view.source.kind(root)?.is_some() {
        return Ok(None);
    }
    let mut occupied = BTreeMap::new();
    let mut exposed = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut anchors = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(term) = pending.pop() {
        if !visited.insert(term) || !contains_power(&view.source, term, &mut occupied)? {
            continue;
        }
        if let Some(kind) = view.source.kind(term)? {
            if crate::verilog_internal::kind(kind, false).is_none()
                || !above_unbound(&view.source, &parents, term, &mut exposed)?
            {
                return Ok(None);
            }
            anchors.insert(term);
        } else {
            if view.source.power_part(term)?.is_some() {
                return Ok(None);
            }
            pending.extend(model.cells_of(term).iter().map(|cell| cell.child));
        }
    }
    if anchors.is_empty() {
        return Ok(None);
    }

    let mut contexts = PlacementContexts {
        source: &view.source,
        parents,
        occurrences: Default::default(),
        placement_sensitive: false,
    };
    let mut total_budget = PowerBudgetReport::default();
    let mut total_terminals = PowerTerminalReport::default();
    let mut named = Vec::new();
    for anchor in anchors {
        let chain = contexts.parents.first_path(root, anchor);
        let copies = contexts.count(anchor)?;
        view.boundary.clear();
        for pin in 0..view.source.terminal_count(anchor)? {
            let leaf = canonical(
                &view.source,
                root,
                &Pinned {
                    chain: chain.clone(),
                    pin: LocalPin(u32::try_from(pin)?),
                },
            )?;
            let term = view.source.term_at(root, &leaf.chain);
            view.boundary.insert((
                render_chain(&view.source, root, &leaf.chain),
                view.source.terminal_id(term, leaf.pin)?,
            ));
        }

        let mut visited = BTreeSet::new();
        let mut pending = vec![(anchor, chain)];
        while let Some((term, chain)) = pending.pop() {
            if !contains_power(&view.source, term, &mut occupied)? {
                continue;
            }
            // Only one local path to each power-bearing term. The complete
            // anchor may repeat with the same exports and outside boundary.
            if !visited.insert(term) {
                return Ok(None);
            }
            if view.source.power_part(term)?.is_some() {
                let path = render_chain(&view.source, root, &chain);
                let part = view.facts(term, &chain, &path)?;
                let budget =
                    power_budget_report(&view, [(&*path, &part)]).map_err(anyhow::Error::msg)?;
                let terminals =
                    power_terminal_report(&view, &path, &part).map_err(anyhow::Error::msg)?;
                if budget.names_subjects() || terminals.names_subjects() {
                    if copies != 1 {
                        return Ok(None);
                    }
                    named.push((path, budget, terminals));
                } else {
                    total_budget
                        .include(budget, copies)
                        .map_err(anyhow::Error::msg)?;
                    total_terminals
                        .include(terminals, copies)
                        .map_err(anyhow::Error::msg)?;
                }
            }
            for (ordinal, cell) in model.cells_of(term).iter().enumerate() {
                if contains_power(&view.source, cell.child, &mut occupied)? {
                    let mut child = chain.clone();
                    child.push(LocalCell(u32::try_from(ordinal)?));
                    pending.push((cell.child, child));
                }
            }
        }
    }
    named.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (_, budget, terminals) in named {
        total_budget
            .include(budget, 1)
            .map_err(anyhow::Error::msg)?;
        total_terminals
            .include(terminals, 1)
            .map_err(anyhow::Error::msg)?;
    }
    let mut checks = total_budget.into_checks();
    checks.extend(total_terminals.into_checks());
    Ok(Some(checks))
}

fn contains_power(
    source: &ModelSource<'_>,
    term: TermKey,
    occupied: &mut BTreeMap<TermKey, bool>,
) -> Result<bool> {
    if let Some(&value) = occupied.get(&term) {
        return Ok(value);
    }
    let mut value = source.power_part(term)?.is_some();
    for cell in 0..source.cell_count(term) {
        let child = source.child(term, LocalCell(u32::try_from(cell)?));
        value |= contains_power(source, child, occupied)?;
    }
    occupied.insert(term, value);
    Ok(value)
}

fn above_unbound(
    source: &ModelSource<'_>,
    parents: &Parents,
    term: TermKey,
    known: &mut BTreeMap<TermKey, bool>,
) -> Result<bool> {
    if term == source.root() {
        return Ok(true);
    }
    if let Some(&holds) = known.get(&term) {
        return Ok(holds);
    }
    let mut holds = true;
    for (parent, _) in parents.edges_of(term) {
        if source.kind(parent)?.is_some() || !above_unbound(source, parents, parent, known)? {
            holds = false;
            break;
        }
    }
    known.insert(term, holds);
    Ok(holds)
}

fn power_facts_hold(stored: &StoredModel) -> Result<bool> {
    let model = &stored.model;
    let bindings = &stored.bindings;
    for (&term, definition) in &model.terms {
        if let Some(base) = definition.variant_of {
            if model.cells.contains_key(&term) {
                return Ok(false);
            }
            for table in [Table::Nets, Table::PowerParts] {
                let mut alternate = model.rows_of(term, table).peekable();
                if alternate.peek().is_some() && !alternate.eq(model.rows_of(base, table)) {
                    return Ok(false);
                }
            }
            continue;
        }
        let expected = match bindings.terms.get(&term) {
            Some(id) => {
                let bound = crate::verilog_persistence::bound_from_tables(
                    &bindings.specifications,
                    &bindings.bindings,
                    id,
                )?;
                crate::verilog_power_flow::power_part("", &bound)?
            }
            None => None,
        };
        let mut rows = model.rows_of(term, Table::PowerParts);
        let actual = match rows.next() {
            Some(("", row)) => Some(serde_json::from_value::<PowerPart>(row.clone())?),
            Some(_) => return Ok(false),
            None => None,
        };
        if actual != expected || rows.next().is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}
