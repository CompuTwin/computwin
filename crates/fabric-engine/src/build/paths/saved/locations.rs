//! Locate cable paths with the same per-definition hop fold used by the source compiler.
use super::{ClosedPathClasses, SavedPaths};
use crate::build::{
    graph_fabric::Union,
    hop_runs::{HopFold, HopRunsOf, LocalClass, Shape, SitesOf},
    paths::PathTable,
    placement_runs::{cell_contexts_from, chain_at, count},
    wiring::{Held, WireSource},
    LocalCell,
};
use crate::model_store::StoredModel;
use crate::term_graph::chains::ChainSource;
use anyhow::{Context, Result};
use fabric_model::normalized::{Model, TermKey};
use std::collections::BTreeMap;

/// Switch components are indexed by the same physical device ordinals as the hop fold.
pub(crate) struct LocatedPairs {
    pub maximum: u64,
    layout: BTreeMap<TermKey, SitesOf>,
    pieces: Vec<(u32, u32)>,
}

impl LocatedPairs {
    pub fn origin(&self, model: &Model, mut term: TermKey, path: &[LocalCell]) -> Option<u32> {
        let mut site = 0u64;
        for cell in path {
            site = site.checked_add(*self.layout.get(&term)?.offset.get(cell.index())?)?;
            term = model.cells_of(term).get(cell.index())?.child;
        }
        u32::try_from(site).ok()
    }

    /// Invert the source compiler's natural device ordering at one placed site.
    pub fn device_at(
        &self,
        model: &Model,
        mut term: TermKey,
        site: u32,
    ) -> Option<(Vec<u32>, TermKey)> {
        let mut site = u64::from(site);
        let mut cells = Vec::new();
        loop {
            let layout = self.layout.get(&term)?;
            if site >= layout.count {
                return None;
            }
            if layout.order.is_empty() {
                return (site == 0 && layout.count == 1).then_some((cells, term));
            }
            let upper = layout.order.partition_point(|(base, _)| *base <= site);
            let &(base, cell) = layout.order.get(upper.checked_sub(1)?)?;
            site -= base;
            cells.push(cell);
            term = model.cells_of(term).get(cell as usize)?.child;
        }
    }

    pub fn connected_pairs(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.pieces.iter().copied().filter(|(a, b)| a != b)
    }

    pub fn origins(&self, model: &Model, term: TermKey) -> Option<Vec<u32>> {
        cell_contexts_from(model, model.root, term)
            .into_iter()
            .flat_map(|path| (0..count(&path)).map(move |rank| chain_at(&path, rank)))
            .map(|path| {
                let cells: Vec<_> = path.into_iter().map(|(_, c)| c).collect();
                self.origin(model, model.root, &cells)
            })
            .collect()
    }

    /// Copy a definition's spanning forest to each of its physical placements.
    /// Switches with no inter-switch link keep their own component.
    pub fn switch_components(&self, model: &Model, fabric: TermKey) -> Option<Vec<u32>> {
        let n = u32::try_from(self.layout.get(&model.root)?.count).ok()?;
        let mut components = Union::new(n as usize);
        for base in self.origins(model, fabric)? {
            for &(a, b) in &self.pieces {
                let a = base.checked_add(a)?;
                let b = base.checked_add(b)?;
                if a >= n || b >= n {
                    return None;
                }
                components.unite(a, b);
            }
        }
        Some((0..n).map(|site| components.find(site)).collect())
    }
}

/// Bound the lanes between any one pair of physical devices. Distinct copies
/// of a definition occupy disjoint sites. The same pair can close lanes at
/// several ancestor definitions, so their local maxima are added.
pub(crate) fn device_pair_bounds(
    stored: &StoredModel,
    classes: &ClosedPathClasses,
    verify_cuts_in: Option<TermKey>,
) -> Result<Option<LocatedPairs>> {
    let model = &stored.model;
    let order = model.terms_bottom_up();
    let Some(wires) = SavedPaths::prepare(stored, &order, false)? else {
        return Ok(None);
    };
    if model
        .terms
        .keys()
        .any(|term| term.0 as usize >= order.len())
    {
        return Ok(None);
    }
    let mut shapes = vec![Shape::NotDevice; order.len()];
    let mut sites = BTreeMap::<TermKey, SitesOf>::new();
    let mut hops = BTreeMap::<TermKey, HopRunsOf>::new();
    let table = PathTable::new();
    let mut bound = 0u64;
    let mut pieces = Vec::new();
    for term in order {
        let local = if wires.model.kind(term)?.is_some_and(|k| k.is_device()) {
            if wires
                .below
                .get(&term)
                .is_some_and(|&(inside_device, _)| inside_device)
            {
                return Ok(None);
            }
            shapes[term.0 as usize] = Shape::Device;
            SitesOf {
                count: 1,
                ..Default::default()
            }
        } else {
            SitesOf::of_children(&wires.model, term, |child| Ok(sites[&child].count))?
        };
        let located = HopFold {
            source: &wires,
            shapes: &shapes,
            table: &table,
            sites: &local,
            below: wires.below.get(&term).copied().unwrap_or_default(),
            composite: None,
        }
        .compute(term, &model.terms[&term].label, |child| {
            Ok(Held::Borrowed(&hops[&child]))
        })?;
        if located.unsupported.is_some() {
            return Ok(None);
        }
        let (maximum, lanes, cuts_preserved) =
            count_pairs(&located, verify_cuts_in == Some(term), &mut pieces)?;
        if !cuts_preserved {
            return Ok(None);
        }
        let expected: u128 = classes
            .get(&term)
            .into_iter()
            .flat_map(|c| c.values())
            .map(|&n| u128::from(n))
            .sum();
        if lanes != expected {
            return Ok(None);
        }
        bound = bound
            .checked_add(maximum)
            .context("device-pair lane count overflow")?;
        sites.insert(term, local);
        hops.insert(term, located);
    }
    Ok(Some(LocatedPairs {
        maximum: bound,
        layout: sites,
        pieces,
    }))
}

fn count_pairs(
    located: &HopRunsOf,
    verify_cuts: bool,
    pieces: &mut Vec<(u32, u32)>,
) -> Result<(u64, u128, bool)> {
    // Every endpoint is its physical device site. The projection partitions
    // repeated components into disjoint site sets and visits each shape once.
    let projection = located.project(
        |c, rows| {
            rows.push(c);
            Ok::<_, anyhow::Error>(())
        },
        |rows| summarize(rows.into_iter(), verify_cuts),
    )?;
    let (mut maximum, mut total, local) = summarize(projection.rows.into_iter(), verify_cuts);
    let mut preserved = local.is_some();
    pieces.extend(local.into_iter().flatten());
    for (sites, stats) in projection.regions {
        maximum = maximum.max(stats.0);
        total += stats.1;
        if let Some(shape) = &stats.2 {
            for &(a, b) in shape {
                pieces.push((sites[a as usize], sites[b as usize]));
            }
        } else {
            preserved = false;
        }
    }
    Ok((u64::try_from(maximum)?, total, preserved))
}

fn summarize(
    rows: impl Iterator<Item = LocalClass>,
    verify_cuts: bool,
) -> (u128, u128, Option<Vec<(u32, u32)>>) {
    let mut pairs = std::collections::HashMap::new();
    let mut maximum = 0;
    let mut total = 0;
    for c in rows {
        let lanes = u128::from(c.lanes);
        let count = pairs.entry((c.lo.min(c.hi), c.lo.max(c.hi))).or_default();
        *count += lanes;
        maximum = maximum.max(*count);
        total += lanes;
    }
    // No route escapes a projected component. Each edge on a cycle of its
    // component is on the same cycle in the union of all placed components.
    let preserved = if verify_cuts {
        crate::build::graph_bridges::bridgeless_components(pairs.keys().copied())
    } else {
        Some(Vec::new())
    };
    (maximum, total, preserved)
}
