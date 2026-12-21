//! Factored source placement ranks shared by full-domain readers.
use super::{render, DomainSet};
use crate::build::{
    ids::Chain,
    placement_runs::{chain_at, first_chain, Hop},
    BuildCx, LocalCell,
};
use anyhow::{ensure, Result};
use std::collections::BinaryHeap;

/// Factor the order of placements when later slots cannot reverse the
/// ordering between two choices for an earlier slot.
pub(super) fn order_axes<K: Ord>(
    context: &[Hop],
    mut key: impl FnMut(&Chain) -> K,
) -> Vec<Option<Vec<LocalCell>>> {
    let mut chain = first_chain(context);
    context
        .iter()
        .enumerate()
        .map(|(axis, hop)| {
            if hop.run.len() < 2 {
                return None;
            }
            let mut cells = (hop.run.start..hop.run.end)
                .map(LocalCell)
                .collect::<Vec<_>>();
            cells.sort_by_cached_key(|cell| {
                chain[axis].1 = *cell;
                key(&chain)
            });
            chain[axis].1 = LocalCell(hop.run.start);
            (!cells
                .iter()
                .map(|cell| cell.0)
                .eq(hop.run.start..hop.run.end))
            .then_some(cells)
        })
        .collect()
}

pub(super) fn ordered_occurrence(
    context: &[Hop],
    axes: &[Option<Vec<LocalCell>>],
    ordered: u128,
) -> u128 {
    chain_at(context, ordered)
        .into_iter()
        .zip(context)
        .zip(axes)
        .fold(0, |instance, (((_, cell), hop), order)| {
            let digit = cell.0 - hop.run.start;
            let cell = order.as_ref().map_or(cell, |cells| cells[digit as usize]);
            instance * u128::from(hop.run.len()) + u128::from(cell.0 - hop.run.start)
        })
}

struct ClassOrder {
    count: u128,
    axes: Vec<Option<Vec<LocalCell>>>,
}

impl ClassOrder {
    fn before(&self, domains: &DomainSet, cx: &BuildCx<'_>, class: usize, key: &str) -> u128 {
        let mut lo = 0;
        let mut hi = self.count;
        while lo < hi {
            let middle = lo + (hi - lo) / 2;
            let actual = ordered_occurrence(&domains.classes[class].context, &self.axes, middle);
            if domains.instance_key(cx, class, actual).as_str() < key {
                lo = middle + 1;
            } else {
                hi = middle;
            }
        }
        lo
    }
}

/// Order one class's complete placement set by factoring its independent cell axes.
/// The positions of every other class are compared only as ordered boxes.
pub(crate) struct SourceDomainOrder<'a, 'b> {
    domains: &'a DomainSet,
    cx: &'a BuildCx<'b>,
    classes: Vec<ClassOrder>,
}

impl<'a, 'b> SourceDomainOrder<'a, 'b> {
    pub fn new(domains: &'a DomainSet, cx: &'a BuildCx<'b>) -> Self {
        let classes = domains
            .classes
            .iter()
            .enumerate()
            .map(|(class, definition)| {
                let axes = order_axes(&definition.context, |chain| {
                    domains.key_at(class, &render(cx, chain))
                });
                ClassOrder {
                    count: definition.count,
                    axes,
                }
            })
            .collect();
        Self {
            domains,
            cx,
            classes,
        }
    }

    /// Exact global index of the known source class occurrence.
    pub fn rank(&self, class: usize, occurrence: u128) -> Result<usize> {
        ensure!(
            occurrence < self.classes[class].count,
            "unknown domain occurrence"
        );
        let sought = self.domains.instance_key(self.cx, class, occurrence);
        let mut rank = 0u128;
        for (index, order) in self.classes.iter().enumerate() {
            rank = rank
                .checked_add(order.before(self.domains, self.cx, index, &sought))
                .ok_or_else(|| anyhow::anyhow!("domain rank overflows"))?;
        }
        Ok(usize::try_from(rank)?)
    }

    /// Stream actual occurrences in the same global order as ClaimSet.
    pub fn ordered(&self) -> impl Iterator<Item = (usize, u128, String)> + '_ {
        use std::cmp::Reverse;
        let item = |class: usize, at: u128| {
            let occurrence = ordered_occurrence(
                &self.domains.classes[class].context,
                &self.classes[class].axes,
                at,
            );
            let key = self.domains.instance_key(self.cx, class, occurrence);
            Reverse((key, class, at, occurrence))
        };
        let mut candidates = BinaryHeap::new();
        for (class, order) in self.classes.iter().enumerate() {
            if order.count != 0 {
                candidates.push(item(class, 0));
            }
        }
        std::iter::from_fn(move || {
            let Reverse((key, class, ordered, occurrence)) = candidates.pop()?;
            if ordered + 1 < self.classes[class].count {
                candidates.push(item(class, ordered + 1));
            }
            Some((class, occurrence, key))
        })
    }
}
