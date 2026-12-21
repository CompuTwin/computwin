//! Replay all winners of a disjoint set of complete matches against one donor.
//!
//! The first affine join proves the available matches. Later donor residuals
//! can only restrict those matches, so they are solved against their winners
//! instead of reindexing every still-unmatched left end.

use super::{
    coalesce::FamilyRuns, connect_panel_match, connect_panel_points, connect_panel_slots,
    consumed_box, group_panel_ends, point_family, single_donor, ClosedFamilies, ClosedFamily, Cx,
    Fam, Kind, OrderedRoutes, PanelEnd, PanelIntersection, PanelPair, PanelSource, RouteRef,
    SlotRoute,
};
use fabric_model::affine::{Seg, StridedBox};
use std::collections::BTreeMap;

type Order = (usize, usize);
type FixedByLeft = BTreeMap<usize, Vec<(u128, Order, Fam)>>;

pub(super) fn close(
    cx: &mut Cx,
    inputs: &OrderedRoutes,
    pairs: &[PanelPair],
    compact: bool,
) -> Option<ClosedFamilies> {
    let donor = inputs.len().checked_sub(1)?;
    if donor < 2 || pairs.len() != donor {
        return None;
    }
    let donor_end = pairs[0].ends()[1];
    if donor_end.0 != donor {
        return None;
    }
    let original = inputs.get(donor)?.as_fam();
    let Kind::Panel(leaf) = original.e[donor_end.1].kind else {
        return None;
    };
    if original.e[1 - donor_end.1].kind != Kind::Dev {
        return None;
    }
    let dim: [u64; 3] = original.dim.as_slice().try_into().ok()?;
    let mut left = Vec::with_capacity(donor);
    let mut uses = 0u128;
    for (index, pair) in pairs.iter().enumerate() {
        let [(ordinal, side), right] = pair.ends();
        if ordinal != index || right != donor_end {
            return None;
        }
        let route = inputs.get(index)?;
        if route.end(1 - side).kind() != Kind::Dev {
            return None;
        }
        let (size, columns) = pair.intersection()?.axes(route.dim().len() + 3).ok()?;
        let (left_cols, donor_cols) = columns.split_at(route.dim().len());
        let taken = consumed_box(left_cols, &size).ok()?;
        if taken.count != route.dim()
            || taken.origin.iter().any(|&n| n != 0)
            || taken.stride.iter().any(|&n| n != 1)
        {
            return None;
        }
        let take = consumed_box(donor_cols, &size).ok()?;
        let &[first, second, count] = take.count.as_slice() else {
            return None;
        };
        if first != 1
            || second != 1
            || take.stride[2] != 1
            || cardinality(&size)? != u128::from(count)
        {
            return None;
        }
        left.push(single_donor::LeftInterval {
            fiber: take.origin[..2].try_into().ok()?,
            start: take.origin[2],
            count,
        });
        uses = uses.checked_add(u128::from(count))?;
    }
    if uses != cardinality(&dim)? {
        // A residual open path would have to be returned to the parent.
        return None;
    }
    let schedule = single_donor::schedule(dim, &left)?;
    let table = cx.across(leaf).ok()??;
    let mut closed = ClosedFamilies {
        single_donor: true,
        ..ClosedFamilies::default()
    };
    for (at, winners) in schedule
        .winners
        .chunk_by(|a, b| a.wave == b.wave)
        .enumerate()
    {
        let wave = winners[0].wave.checked_sub(1)?;
        if wave != at {
            return None;
        }
        let donors = &schedule.donors[wave];
        let mut by_donor = vec![Vec::new(); donors.len()];
        for winner in winners {
            let expected = &left[winner.left];
            for piece in schedule.pieces.get(winner.pieces.clone())? {
                if piece.first < expected.start
                    || piece.first.checked_add(piece.count)?
                        > expected.start.checked_add(expected.count)?
                    || piece.stride != 1
                {
                    return None;
                }
                by_donor
                    .get_mut(piece.donor)?
                    .push((winner.left, piece.local_slot));
            }
        }
        let mut ordered = Vec::with_capacity(winners.len());
        let mut fixed_by_left = BTreeMap::new();
        for (donor_ordinal, (part, winners)) in donors.iter().zip(by_donor).enumerate() {
            if winners.is_empty() {
                continue;
            }
            let right = original.sub_strided(part).ok()?;
            replay(
                inputs,
                pairs,
                (donor_ordinal, donor_end.1, &right, part),
                &table,
                winners,
                &mut fixed_by_left,
                &mut ordered,
            )?;
        }
        // The original fixed-slot path groups by the left box when both
        // boxes claim a slot. All pieces of one complete left box stay
        // together here, even when they belong to different donor residuals.
        for mut fixed in fixed_by_left.into_values() {
            fixed.sort_unstable_by_key(|(slot, _, _)| *slot);
            let mut adjacent = FamilyRuns::default();
            for (_, order, family) in fixed {
                if let Some((prior, first)) = adjacent.push_by_first_use_streaming(family, order) {
                    ordered.push((first, prior));
                }
            }
            ordered.extend(
                adjacent
                    .finish_tagged()
                    .map(|(family, order)| (order, family)),
            );
        }
        ordered.sort_unstable_by_key(|(ordinal, _)| *ordinal);
        for (_, family) in ordered {
            closed.push(ClosedFamily::unassigned(family), compact);
        }
    }
    Some(closed)
}

struct Pair<'a>(RouteRef<'a>, &'a Fam);

impl PanelSource for Pair<'_> {
    fn route(&self, index: usize) -> RouteRef<'_> {
        if index == 0 {
            self.0
        } else {
            RouteRef::Affine(self.1)
        }
    }
}

fn replay(
    inputs: &OrderedRoutes,
    initial: &[PanelPair],
    (donor_ordinal, right_side, right, part): (usize, usize, &Fam, &StridedBox),
    table: &[Seg],
    mut winners: Vec<(usize, Option<u128>)>,
    fixed_by_left: &mut FixedByLeft,
    ordered: &mut Vec<(Order, Fam)>,
) -> Option<()> {
    winners.sort_unstable_by_key(|&(_, slot)| slot);
    let mut adjacent = FamilyRuns::default();
    for (ordinal, slot) in winners {
        let left = inputs.get(ordinal)?;
        let order = (ordinal, donor_ordinal);
        let left_side = initial[ordinal].ends()[0].1;
        let mut ends: [PanelEnd; 2] = [(0, left_side), (1, right_side)];
        let depth = left.end(left_side).depth();
        let mut matches = Vec::new();
        group_panel_ends(
            &Pair(left, right),
            &mut ends,
            depth,
            &[],
            table,
            &mut matches,
        )
        .ok()?;
        let [matched] = matches.as_slice() else {
            return None;
        };
        if matched.ends() != [(0, left_side), (1, right_side)] {
            return None;
        }
        let family = match matched.intersection().as_deref() {
            // The scheduler records the donor's sole slot as zero. The
            // ordinary matcher represents two whole points without a slot.
            None if slot == Some(0) && left.is_point() && point_family(right) => {
                connect_panel_points(
                    left.as_fam().into_owned(),
                    left_side,
                    right.clone(),
                    right_side,
                )
            }
            Some(hit) if slot.is_some() => {
                if mixed_radix_slot(hit, left.dim().len(), &part.count)? != slot? {
                    return None;
                }
                let anchor = (!left.is_point()).then(|| left.as_fam());
                let family = connect_panel_slots(
                    (SlotRoute::new(left, anchor.as_deref()), left_side),
                    (
                        SlotRoute::new(RouteRef::Affine(right), Some(right)),
                        right_side,
                    ),
                    hit,
                )
                .ok()?;
                if left.is_point() {
                    if let Some((prior, first)) =
                        adjacent.push_by_first_use_streaming(family, order)
                    {
                        ordered.push((first, prior));
                    }
                } else {
                    let slot = mixed_radix_slot(hit, 0, left.dim())?;
                    fixed_by_left
                        .entry(ordinal)
                        .or_default()
                        .push((slot, order, family));
                }
                continue;
            }
            Some(hit @ PanelIntersection::Range(_)) if slot.is_none() => {
                let (size, axes) = hit.axes(left.dim().len() + right.dim.len()).ok()?;
                if cardinality(&size)? != cardinality(left.dim())? {
                    return None;
                }
                connect_panel_match(
                    (&left.as_fam(), left_side),
                    (right, right_side),
                    &size,
                    &axes,
                )
                .ok()?
            }
            _ => return None,
        };
        ordered.push((order, family));
    }
    ordered.extend(
        adjacent
            .finish_tagged()
            .map(|(family, ordinal)| (ordinal, family)),
    );
    Some(())
}

fn mixed_radix_slot(hit: &PanelIntersection, offset: usize, dim: &[u64]) -> Option<u128> {
    let (mut slot, mut stride) = (0u128, 1u128);
    for (axis, &n) in dim.iter().enumerate() {
        let index = hit.slot(offset + axis)?;
        if index >= n {
            return None;
        }
        slot = slot.checked_add(stride.checked_mul(u128::from(index))?)?;
        stride = stride.checked_mul(u128::from(n))?;
    }
    Some(slot)
}

fn cardinality(dim: &[u64]) -> Option<u128> {
    dim.iter()
        .try_fold(1u128, |total, &n| total.checked_mul(u128::from(n)))
}
