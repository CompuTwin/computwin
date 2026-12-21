use super::{CableRow, ClosedRoute, SavedRouteRanges, TermKey};
use crate::build::{
    ids::LocalCell,
    internal::LocalPin,
    routes::{CableTypeRow, ModelSource},
    wiring::{render_chain, render_terminal, terms_along, Pinned},
};
use anyhow::{Context, Result};
use fabric_model::{
    affine::AffN,
    normalized::{CheckedRoutePoint, CheckedRoutePoints, RowKey, Table},
    Length,
};
use std::collections::HashMap;

enum Projection {
    Miss,
    Point(Vec<u64>),
    Variable,
}

fn at_cable(route: ClosedRoute<'_>, hop: usize, cable: i64) -> Projection {
    let hop = route.hop(hop);
    let dim = route.dim();
    let (base, steps) = hop.column(hop.depth() - 1);
    let mut point = vec![0; dim.len()];
    let mut axes = dim.iter().enumerate().filter(|&(_, extent)| *extent > 1);
    let Some((axis, &extent)) = axes.next() else {
        return if base == cable {
            Projection::Point(point)
        } else {
            Projection::Miss
        };
    };
    if axes.next().is_some() || steps[axis] == 0 {
        return Projection::Variable;
    }
    let step = i128::from(steps[axis]);
    let delta = i128::from(cable) - i128::from(base);
    match u64::try_from(delta / step) {
        Ok(value) if delta % step == 0 && value < extent => {
            point[axis] = value;
            Projection::Point(point)
        }
        _ => Projection::Miss,
    }
}

fn cells(columns: &[AffN], at: &[u64]) -> Result<Vec<LocalCell>> {
    columns
        .iter()
        .map(|column| Ok(LocalCell(u32::try_from(column.at(at)?)?)))
        .collect()
}

fn absolute(prefix: &str, relative: String) -> String {
    if prefix.is_empty() {
        relative
    } else {
        format!("{prefix}/{relative}")
    }
}

impl SavedRouteRanges {
    /// Exact checked records for a cable row where selecting that cable leaves
    /// a point of each candidate box in a singleton closing scope. A range with
    /// remaining axes stays in the existing range reader. This reads stored
    /// route records without expanding a box or composing a placed cable.
    pub fn checked_points(&self, term: TermKey, row: &str) -> Result<Option<CheckedRoutePoints>> {
        let model = &self.stored.model;
        let Some(cable) = CableRow::find(model, term, row) else {
            return Ok(None);
        };
        if !model.context_overrides.is_empty()
            || !model.placement_overrides.is_empty()
            || model.terms.values().any(|term| term.variant_of.is_some())
        {
            return Ok(None);
        }
        let source = ModelSource::new(model, model);
        let mut prefixes = HashMap::new();
        let mut lengths = HashMap::new();
        let mut points = CheckedRoutePoints::new();
        for entry in self.index.entries(&cable) {
            let closing = entry.closing;
            let route = self.families[&closing].get(entry.family);
            let at = match at_cable(route, entry.hop, cable.index) {
                Projection::Miss => continue,
                Projection::Point(at) => at,
                Projection::Variable => return Ok(None),
            };
            let family = route.family();
            let owning_hop = &family.hops[entry.hop];
            let placed = cells(&owning_hop.cell_path, &at)?;
            let placed_terms = terms_along(&source, closing, &placed);
            if placed_terms[placed.len() - 1] != term {
                continue;
            }
            if model.placement_counts.get(&closing) != Some(&1) {
                return Ok(None);
            }
            let prefix = match prefixes.entry(closing) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                    model
                        .nth_free_path(closing, 0)?
                        .context("a singleton closing term has a path")?,
                ),
            };
            let end = |end: &crate::term_graph::chains::ChainEnd| -> Result<String> {
                Ok(absolute(
                    prefix,
                    render_terminal(
                        &source,
                        closing,
                        &Pinned {
                            chain: cells(&end.comps, &at)?,
                            pin: LocalPin(u32::try_from(end.pin.at(&at)?)?),
                        },
                    )?,
                ))
            };
            let mut ends = [end(&family.a)?, end(&family.b)?];
            let mut cables = Vec::new();
            let mut length = Length::ZERO;
            for hop in family.hops.iter().filter(|hop| hop.cable) {
                let stock = match lengths.entry(hop.ty) {
                    std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let key = RowKey {
                            term: hop.ty,
                            table: Table::CableTypes,
                            key: String::new(),
                        };
                        let Some(value) = model.rows.get(&key) else {
                            return Ok(None);
                        };
                        let stock: CableTypeRow = serde_json::from_value(value.clone())?;
                        let Some(length) = stock.length_nm.filter(|_| stock.harness.is_none())
                        else {
                            return Ok(None);
                        };
                        *entry.insert(length)
                    }
                };
                length = length
                    .checked_add(stock)
                    .context("passive cable path length exceeds native range")?;
                cables.push(absolute(
                    prefix,
                    render_chain(&source, closing, &cells(&hop.cell_path, &at)?),
                ));
            }
            if fabric_model::path_order::compare_paths(&ends[0], &ends[1]).is_gt() {
                ends.swap(0, 1);
                cables.reverse();
            }
            let path = absolute(prefix, render_chain(&source, closing, &placed));
            points.entry(path).or_default().push(CheckedRoutePoint {
                ends,
                cables,
                length,
            });
        }
        for routes in points.values_mut() {
            routes.sort_by(|a, b| {
                fabric_model::path_order::compare_paths(&a.ends[0], &b.ends[0])
                    .then_with(|| fabric_model::path_order::compare_paths(&a.ends[1], &b.ends[1]))
            });
            routes.dedup();
        }
        Ok(Some(points))
    }
}
