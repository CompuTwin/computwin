//! Authored net ancestry omitted by physical terminal reach. This records
//! only the selected wire points and local crossings needed by inspection.

use super::Bindings;
use crate::{
    build::{
        internal::LocalNet,
        wiring::{net_has_stub, Structure, WireSource},
        BuildCx, LocalCell,
    },
    model_store::StoredModel,
    term_graph::{TermGraphs, Val},
};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Model, TermKey};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

type Point = (u32, u64);

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    exits: Vec<Point>,
    // No binding is an authoritative absence at this local cell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parents: Vec<(u32, Point, Option<Point>)>,
}

#[derive(Default)]
pub(crate) struct NamedNetAncestry {
    exits: BTreeSet<(TermKey, Point)>,
    parents: BTreeMap<(TermKey, LocalCell, Point), Option<Point>>,
}

impl NamedNetAncestry {
    pub(crate) const FACT: &str = "constrained_net_ancestry";

    pub(crate) fn exits(&self, term: TermKey, net: LocalNet, offset: u64) -> bool {
        self.exits.contains(&(term, (net.0, offset)))
    }

    pub(crate) fn parent(
        &self,
        term: TermKey,
        cell: LocalCell,
        net: LocalNet,
        offset: u64,
    ) -> Option<Option<(LocalNet, u64)>> {
        self.parents
            .get(&(term, cell, (net.0, offset)))
            .map(|point| point.map(|(net, offset)| (LocalNet(net), offset)))
    }

    pub(super) fn read(stored: &StoredModel, wiring: &impl WireSource) -> Result<Self> {
        let rows =
            stored
                .graph
                .rows("term_fact")
                .iter()
                .filter_map(|entry| match entry.as_slice() {
                    [Val::Int(term), Val::Text(name), Val::Text(raw)] if name == Self::FACT => {
                        Some((*term, raw.as_str()))
                    }
                    _ => None,
                });
        Self::from_rows(&stored.model, wiring, rows)
    }

    pub(crate) fn from_rows(
        model: &Model,
        wiring: &impl WireSource,
        rows: impl IntoIterator<Item = (i64, impl AsRef<str>)>,
    ) -> Result<Self> {
        let mut result = Self::default();
        for (term, raw) in rows {
            let term = TermKey(u32::try_from(term)?);
            ensure!(
                model.terms.contains_key(&term),
                "saved named wire has no term"
            );
            let row: Row = serde_json::from_str(raw.as_ref())?;
            let pins = wiring.pins(term)?;
            for point @ (net, offset) in row.exits {
                ensure!(
                    (net as usize) < pins.nets.len()
                        && !net_has_stub(&pins, LocalNet(net), offset)
                        && result.exits.insert((term, point)),
                    "invalid saved terminal-free exit in term {}",
                    term.0
                );
            }
            for (cell, point @ (net, offset), parent) in row.parents {
                let cell = LocalCell(cell);
                let child = model
                    .cells_of(term)
                    .get(cell.index())
                    .context("saved named wire has no placing cell")?
                    .child;
                ensure!(
                    (net as usize) < wiring.pins(child)?.nets.len()
                        && parent.is_none_or(|(n, _)| (n as usize) < pins.nets.len())
                        && pins.net_above(cell, LocalNet(net), offset).is_none()
                        && result.parents.insert((term, cell, point), parent).is_none(),
                    "invalid saved terminal-free crossing in term {}",
                    term.0
                );
            }
        }
        for &(term, cell, point @ (net, offset)) in result.parents.keys() {
            let child = model.child(term, cell);
            ensure!(
                result.exits.contains(&(child, point))
                    || net_has_stub(&*wiring.pins(child)?, LocalNet(net), offset),
                "saved named wire crossing has no declared exit"
            );
        }
        Ok(result)
    }
}

pub(super) fn write(
    cx: &BuildCx<'_>,
    model: &Model,
    named: &BTreeMap<TermKey, Bindings>,
    graph: &mut TermGraphs,
) -> Result<()> {
    let mut initial = BTreeMap::<TermKey, BTreeSet<Point>>::new();
    for (&term, bindings) in named {
        if term == model.root {
            continue;
        }
        let physical = cx.pins(term)?;
        for &(net, offset) in bindings.values() {
            if !net_has_stub(&physical, LocalNet(net), offset)
                && cx.named_net_has_exit(term, LocalNet(net), offset)?
            {
                initial.entry(term).or_default().insert((net, offset));
            }
        }
    }
    if initial.is_empty() {
        return Ok(());
    }
    let mut exports = BTreeMap::<TermKey, BTreeSet<Point>>::new();
    for &term in cx.ids().levels().iter().flatten() {
        let row = collect_term(
            cx,
            model,
            initial.remove(&term).unwrap_or_default(),
            &exports,
            term,
        )?;
        if !row.0.is_empty() {
            exports.insert(term, row.0);
        }
        if !row.1.exits.is_empty() || !row.1.parents.is_empty() {
            graph.set_term_fact(
                i64::from(term.0),
                NamedNetAncestry::FACT,
                serde_json::to_string(&row.1)?,
            );
        }
    }
    Ok(())
}

fn collect_term(
    cx: &BuildCx<'_>,
    model: &Model,
    mut points: BTreeSet<Point>,
    exports: &BTreeMap<TermKey, BTreeSet<Point>>,
    term: TermKey,
) -> Result<(BTreeSet<Point>, Row)> {
    let mut row = Row::default();
    if points.is_empty()
        && model
            .cells_of(term)
            .iter()
            .all(|cell| !exports.contains_key(&cell.child))
    {
        return Ok((BTreeSet::new(), row));
    }
    let physical = cx.pins(term)?;
    for (index, cell) in model.cells_of(term).iter().enumerate() {
        let Some(child_points) = exports.get(&cell.child) else {
            continue;
        };
        let at = LocalCell(u32::try_from(index)?);
        for &(net, offset) in child_points {
            let physically_joined = physical.net_above(at, LocalNet(net), offset);
            let declared = cx.named_net_above(term, at, LocalNet(net), offset)?;
            if physically_joined.is_none() {
                row.parents
                    .push((at.0, (net, offset), declared.map(|(n, o)| (n.0, o))));
            }
            if let Some((net, offset)) = declared {
                points.insert((net.0, offset));
            }
        }
    }
    let mut open = BTreeSet::new();
    if term != model.root {
        for (net, offset) in points {
            // Physical ancestry is complete again once this wire has a
            // terminal path through the term's own boundary.
            if !net_has_stub(&physical, LocalNet(net), offset)
                && cx.named_net_has_exit(term, LocalNet(net), offset)?
            {
                open.insert((net, offset));
                row.exits.push((net, offset));
            }
        }
    }
    Ok((open, row))
}
