//! A device-pair bound for the closed lanes of an authenticated term graph.

use super::{prove_plain_cable_path_usage, PlainCablePathUsage};
use crate::build::{routes::ModelSource, wiring::WireSource};
use crate::model_store::StoredModel;
use crate::term_graph::{
    chains::ChainSource,
    local_graph::{rows_from_model, RunEnd, TermRows},
};
use anyhow::{Context, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, BTreeSet};

/// Prove the shared-segment census from normalized cable faces and the held
/// closing lanes. The calling reader must authenticate the term graph.
pub fn prove_shared_cable_segments(stored: &StoredModel) -> Result<Option<u128>> {
    let Some(usage) = prove_plain_cable_path_usage(stored)? else {
        return Ok(None);
    };
    shared_cable_segments(stored, &usage, None)
}

pub(crate) fn shared_cable_segments(
    stored: &StoredModel,
    usage: &PlainCablePathUsage,
    rows: Option<&[TermRows]>,
) -> Result<Option<u128>> {
    if usage.shared_segments(1).is_none() {
        return Ok(None);
    }
    let model = &stored.model;
    if stored.is_physical() {
        if let Some(count) = super::saved::device_pair_bounds(stored, usage.classes(), None)?
            .and_then(|bound| usage.shared_segments(bound.maximum))
        {
            return Ok(Some(count));
        }
        if rows.is_none() && stored.graph.packed("tg_link").is_empty() {
            return Ok(None);
        }
    }
    let derived;
    let rows = match rows {
        Some(rows) => rows,
        None => {
            derived = rows_from_model(model, &stored.graph)?;
            &derived
        }
    };
    let sites = DeviceSites::of(model)?;
    let mut max_pair_lanes = 0u64;
    for row in rows {
        let term = TermKey(u32::try_from(row.id)?);
        let expected = usage
            .classes()
            .get(&term)
            .map_or(0, |paths| paths.values().sum());
        let Some(local) = local_pair_bound(&sites, term, row, expected)? else {
            return Ok(None);
        };
        // Distinct placements of a term have disjoint device identities. Two
        // routes of one pair can close at different ancestor terms, so add
        // the bounds across terms even when the actual pairs are disjoint.
        max_pair_lanes = max_pair_lanes
            .checked_add(local)
            .context("device-pair lane count overflow")?;
    }
    Ok(usage.shared_segments(max_pair_lanes))
}

pub(crate) struct DeviceSites {
    devices: BTreeSet<TermKey>,
    children: BTreeMap<TermKey, Vec<(TermKey, u32)>>,
    sizes: BTreeMap<TermKey, u32>,
}

impl DeviceSites {
    pub(crate) fn of(model: &Model) -> Result<Self> {
        let source = ModelSource::new(model, model);
        let mut devices = BTreeSet::new();
        let mut children = BTreeMap::new();
        let mut sizes = BTreeMap::<TermKey, u32>::new();
        for term in model.terms_bottom_up() {
            let own = matches!(
                source.kind(term)?,
                Some(ComponentKind::Computer | ComponentKind::Switch)
            );
            if own {
                devices.insert(term);
            }
            let mut size = u32::from(own);
            let mut offsets = Vec::new();
            for cell in model.cells_of(term) {
                offsets.push((cell.child, size));
                size = size
                    .checked_add(sizes[&cell.child])
                    .context("device site count overflow")?;
            }
            sizes.insert(term, size);
            children.insert(term, offsets);
        }
        Ok(Self {
            devices,
            children,
            sizes,
        })
    }

    pub(crate) fn size(&self, term: TermKey) -> Option<u32> {
        self.sizes.get(&term).copied()
    }

    pub(crate) fn device(
        &self,
        term: TermKey,
        path: impl IntoIterator<Item = Option<u32>>,
    ) -> Option<(u32, TermKey)> {
        let (site, term) = self.origin_of(term, path)?;
        self.devices.contains(&term).then_some((site, term))
    }

    /// Device-site offset and term at a concrete descendant cell path.
    pub(crate) fn origin_of(
        &self,
        mut term: TermKey,
        path: impl IntoIterator<Item = Option<u32>>,
    ) -> Option<(u32, TermKey)> {
        let mut site = 0u32;
        for slot in path {
            if self.devices.contains(&term) {
                // A terminating physical device must have one owner address.
                return None;
            }
            let &(child, offset) = self.children.get(&term)?.get(slot? as usize)?;
            site = site.checked_add(offset)?;
            term = child;
        }
        Some((site, term))
    }

    /// Visit the device-site origin of every occurrence of one term below
    /// a single fabric scope. Descendants of the attachment term stay folded.
    pub(crate) fn attachment_origins(
        &self,
        model: &Model,
        owner: TermKey,
        attachment: TermKey,
    ) -> Option<Vec<u32>> {
        let mut relevant = BTreeSet::new();
        for term in model.terms_bottom_up() {
            if term == attachment
                || self
                    .children
                    .get(&term)?
                    .iter()
                    .any(|(child, _)| relevant.contains(child))
            {
                relevant.insert(term);
            }
        }
        let mut origins = Vec::new();
        let mut stack = vec![(owner, 0u32)];
        while let Some((term, origin)) = stack.pop() {
            if term == attachment {
                origins.push(origin);
            } else {
                for &(child, offset) in self.children.get(&term)? {
                    if relevant.contains(&child) {
                        stack.push((child, origin.checked_add(offset)?));
                    }
                }
            }
        }
        Some(origins)
    }

    pub(crate) fn run_device(
        &self,
        term: TermKey,
        end: &RunEnd,
        i: i64,
        j: i64,
    ) -> Option<(u32, TermKey)> {
        self.device(
            term,
            end.path.iter().enumerate().map(|(axis, &base)| {
                let along = end
                    .pstep
                    .get(axis)
                    .copied()
                    .unwrap_or_default()
                    .checked_mul(i)?;
                let outer = end
                    .pouter
                    .get(axis)
                    .copied()
                    .unwrap_or_default()
                    .checked_mul(j)?;
                u32::try_from(base.checked_add(along)?.checked_add(outer)?).ok()
            }),
        )
    }

    /// Visit the terminal pins of each stored lane using device ordinals local
    /// to the closing term. An unsupported address or lane shape declines the fold.
    pub(crate) fn visit_lanes(
        &self,
        term: TermKey,
        row: &TermRows,
        mut visit: impl FnMut(((u32, TermKey), u32), ((u32, TermKey), u32)) -> Option<()>,
    ) -> Option<()> {
        for chain in &row.chains {
            let end = |e: &crate::term_graph::local_graph::End| {
                Some((self.device(term, e.path.iter().copied().map(Some))?, e.pin))
            };
            visit(end(&chain.a)?, end(&chain.b)?)?;
        }
        for run in &row.chain_runs {
            if run.n <= 0 || run.outer <= 0 {
                return None;
            }
            for j in 0..run.outer {
                for i in 0..run.n {
                    let end = |e: &RunEnd| {
                        let pin = i128::from(e.pin)
                            + i128::from(e.vstep) * i128::from(i)
                            + i128::from(e.vouter) * i128::from(j);
                        Some((self.run_device(term, e, i, j)?, u32::try_from(pin).ok()?))
                    };
                    visit(end(&run.a)?, end(&run.b)?)?;
                }
            }
        }
        for run in &row.ranked_chains {
            run.visit_lanes(|_link, _lane, pa, va, pb, vb| {
                let a = (self.device(term, pa.iter().copied().map(Some))?, va);
                let b = (self.device(term, pb.iter().copied().map(Some))?, vb);
                visit(a, b)
            })?;
        }
        Some(())
    }
}

const MAX_LOCAL_PAIR_LANES: u64 = 16 * 1024 * 1024;

fn local_pair_bound(
    sites: &DeviceSites,
    term: TermKey,
    row: &TermRows,
    expected: u64,
) -> Result<Option<u64>> {
    if expected > MAX_LOCAL_PAIR_LANES {
        return Ok(None);
    }
    let Some(lanes) = row
        .total_chain_lanes()
        .and_then(|total| u64::try_from(total).ok())
    else {
        return Ok(None);
    };
    if lanes != expected {
        return Ok(None);
    }

    let key =
        |first: u32, last: u32| (u64::from(first.min(last)) << 32) | u64::from(first.max(last));
    let mut pairs = Vec::with_capacity(lanes as usize);
    if sites
        .visit_lanes(term, row, |((a, _), _), ((b, _), _)| {
            pairs.push(key(a, b));
            Some(())
        })
        .is_none()
    {
        return Ok(None);
    }
    pairs.sort_unstable();
    let most = pairs
        .chunk_by(|a, b| a == b)
        .map(|run| run.len() as u64)
        .max()
        .unwrap_or(0);
    Ok(Some(most))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::local_graph::ChainRun;

    #[test]
    fn repeated_lane_axes_count_for_the_same_device_pair() {
        let scope = TermKey(0);
        let part = TermKey(1);
        let sites = DeviceSites {
            devices: BTreeSet::from([part]),
            children: BTreeMap::from([(scope, vec![(part, 0), (part, 1), (part, 2)])]),
            sizes: BTreeMap::from([(scope, 3), (part, 1)]),
        };
        let row = TermRows {
            chain_runs: vec![ChainRun {
                n: 2,
                outer: 2,
                a: RunEnd {
                    path: vec![0],
                    vstep: 1,
                    ..Default::default()
                },
                b: RunEnd {
                    path: vec![1],
                    vouter: 1,
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(local_pair_bound(&sites, scope, &row, 4).unwrap(), Some(4));
        assert_eq!(local_pair_bound(&sites, scope, &row, 3).unwrap(), None);
    }
}
