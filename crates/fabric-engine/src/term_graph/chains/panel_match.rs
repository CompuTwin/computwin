//! An interval index over borrowed point ends for the first mixed panel pass.

use super::{
    af, group_panel_ends, materialized_panel_pairs, same_end_panel_pairs, split, table_value,
    FamilyN, IntersectionN, PanelEnd, PanelIntersection, PanelPair, PanelSource, Result, RouteRef,
    Seg,
};
use anyhow::Context;
use fabric_model::affine::try_for_each_join_n_with_singletons_where;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};

const MIN_ENDS: usize = 4096;
const SAMPLE: usize = 64;
const MAX_RANK: usize = 16;
const OVERLAP_BUDGET_PER_END: usize = 16;

#[cfg(test)]
thread_local! {
    static PROJECTED_POINT_PAIR_ENDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct Intervals {
    rows: Vec<(i64, i64, usize)>,
    upper: Vec<i64>,
    leaves: usize,
}

impl Intervals {
    fn new(mut rows: Vec<(i64, i64, usize)>) -> Option<Self> {
        rows.sort_unstable();
        // Sampling chooses a coordinate. Bound the work on that coordinate
        // over the whole group before preparing keys or visiting pairs.
        let mut active = BinaryHeap::<Reverse<i64>>::new();
        let mut budget = rows.len().saturating_mul(OVERLAP_BUDGET_PER_END);
        for &(low, high, _) in &rows {
            while active.peek().is_some_and(|&Reverse(end)| end < low) {
                active.pop();
            }
            budget = budget.checked_sub(active.len())?;
            active.push(Reverse(high));
        }
        Some(Self::from_sorted(rows))
    }

    fn from_sorted(rows: Vec<(i64, i64, usize)>) -> Self {
        let leaves = rows.len().max(1).next_power_of_two();
        let mut upper = vec![i64::MIN; 2 * leaves];
        for (slot, &(_, high, _)) in upper[leaves..].iter_mut().zip(&rows) {
            *slot = high;
        }
        for index in (1..leaves).rev() {
            upper[index] = upper[2 * index].max(upper[2 * index + 1]);
        }
        Self {
            rows,
            upper,
            leaves,
        }
    }

    fn overlapping(&self, low: i64, high: i64, out: &mut Vec<usize>) {
        let end = self.rows.partition_point(|&(lo, _, _)| lo <= high);
        self.collect(1, 0..self.leaves, low, end, out);
    }

    fn collect(
        &self,
        node: usize,
        range: std::ops::Range<usize>,
        low: i64,
        end: usize,
        out: &mut Vec<usize>,
    ) {
        if range.start >= end || self.upper[node] < low {
            return;
        }
        if range.len() == 1 {
            out.push(self.rows[range.start].2);
            return;
        }
        let mid = range.start + range.len() / 2;
        self.collect(2 * node, range.start..mid, low, end, out);
        self.collect(2 * node + 1, mid..range.end, low, end, out);
    }
}

fn selective_coordinate(fams: &(impl PanelSource + ?Sized), ends: &[PanelEnd]) -> Option<usize> {
    let (x, side) = ends[0];
    let depth = fams.route(x).end(side).depth();
    let sample = ends.len().min(SAMPLE);
    let sampled = (0..sample).map(|i| {
        let span = ends.len() - 1;
        let intervals = (sample - 1).max(1);
        let (x, s) = ends[i * (span / intervals) + i * (span % intervals) / intervals];
        fams.route(x).end(s)
    });
    let mut best = None;
    for column in 0..depth {
        let bounds: Vec<_> = sampled
            .clone()
            .map(|end| end.bounds(column).ok().flatten())
            .collect::<Option<_>>()?;
        let collisions = bounds
            .iter()
            .map(|&(lo, hi)| bounds.iter().filter(|&&(a, b)| lo <= b && a <= hi).count())
            .sum::<usize>();
        if best.is_none_or(|(count, _)| collisions < count) {
            best = Some((collisions, column));
        }
    }
    let (collisions, column) = best?;
    (collisions * 4 <= sample * sample).then_some(column)
}

enum PointSlots<'a> {
    Empty,
    Exact(&'a [u64]),
    General,
}

/// Use a column that fixes one independent index at a time. Unresolved
/// lattice equations stay with the ordinary solver, including multiplicity.
fn solve_point<'a>(
    affine: &FamilyN,
    value: impl Fn(usize) -> i64,
    offsets: &'a mut [u64; MAX_RANK],
) -> Result<PointSlots<'a>> {
    if affine.dim.len() > MAX_RANK {
        return Ok(PointSlots::General);
    }
    let slots = &mut offsets[..affine.dim.len()];
    slots.fill(0);
    let mut unknown = affine
        .dim
        .iter()
        .enumerate()
        .fold(0u16, |mask, (axis, &n)| mask | (u16::from(n > 1) << axis));
    loop {
        let prior = unknown;
        'columns: for (index, column) in affine.cols.iter().enumerate() {
            let mut residual = i128::from(value(index)) - i128::from(column.base);
            let mut variable = None;
            for (axis, (&coef, &slot)) in column.coef.iter().zip(slots.iter()).enumerate() {
                if coef == 0 {
                    continue;
                }
                if unknown & (1 << axis) == 0 {
                    residual = residual
                        .checked_sub(i128::from(coef) * i128::from(slot))
                        .context("affine arithmetic overflow")?;
                } else if variable.replace((axis, i128::from(coef))).is_some() {
                    continue 'columns;
                }
            }
            if let Some((axis, coef)) = variable {
                let slot = residual
                    .checked_div(coef)
                    .context("affine arithmetic overflow")?;
                if residual % coef != 0 || !(0..i128::from(affine.dim[axis])).contains(&slot) {
                    return Ok(PointSlots::Empty);
                }
                slots[axis] = slot as u64;
                unknown &= !(1 << axis);
            } else if residual != 0 {
                return Ok(PointSlots::Empty);
            }
        }
        if unknown == prior {
            if unknown != 0 {
                return Ok(PointSlots::General);
            }
            for (slot, &origin) in slots.iter_mut().zip(&affine.origin) {
                *slot = slot
                    .checked_add(origin)
                    .context("affine arithmetic overflow")?;
            }
            return Ok(PointSlots::Exact(slots));
        }
    }
}

// Keep the ordinary left piece order and the ordinary right input order.
// The interval lookup only narrows candidates. It never determines ownership.
pub(super) fn try_pairs(
    fams: &(impl PanelSource + ?Sized),
    ends: &[PanelEnd],
    table: &[Seg],
    mut visit: impl FnMut(PanelEnd, PanelEnd, IntersectionN<'_>) -> Result<()>,
) -> Result<bool> {
    if ends.len() < MIN_ENDS {
        return Ok(false);
    }
    let mut points = 0;
    for &(x, _) in ends {
        match fams.route(x) {
            RouteRef::Point(_) => points += 1,
            // Preserve the original shape validation for unpacked points.
            RouteRef::Affine(row) if row.dim.iter().all(|&extent| extent == 1) => return Ok(false),
            RouteRef::Affine(_) | RouteRef::PackedAffine(_) => {}
        }
    }
    if points < ends.len() - ends.len() / 4 || points == ends.len() {
        return Ok(false);
    }
    let Some(coordinate) = selective_coordinate(fams, ends) else {
        return Ok(false);
    };
    let column = coordinate + 1; // Pin is the first solver column.
    let mut intervals = Vec::with_capacity(ends.len());
    for (index, &(x, side)) in ends.iter().enumerate() {
        let route = fams.route(x);
        let Some((lo, hi)) = route.end(side).bounds(coordinate)? else {
            continue;
        };
        intervals.push((lo, hi, index));
    }
    let Some(index) = Intervals::new(intervals) else {
        if fabric_model::stage_timing::enabled() {
            fabric_model::stage_timing::mark(&format!(
                "panel_index_overlap_budget_exceeded_ends_{}",
                ends.len()
            ));
        }
        return Ok(false);
    };
    let mut boxes = HashMap::new();
    for &(_, _, end_index) in &index.rows {
        let (x, side) = ends[end_index];
        let route = fams.route(x);
        if !route.is_point() {
            let family = route.key(side);
            for key in &family.cols {
                let _ = af(key.bounds(&family.dim))?;
            }
            boxes.insert(end_index, family);
        }
    }
    let zero = [0u64; MAX_RANK];
    let mut offsets = [0; MAX_RANK];
    let mut candidates = Vec::new();
    for (left_index, &left) in ends.iter().enumerate() {
        let left_route = fams.route(left.0);
        let end = left_route.end(left.1);
        let left_box = boxes.get(&left_index);
        if let Some(family) = left_box {
            let (pieces, _) = split("panel join pin", family, table)?;
            for piece in pieces {
                for key in &piece.cols {
                    let _ = af(key.bounds(&piece.dim))?;
                }
                let Some((lo, hi)) = af(piece.cols[column].bounds(&piece.dim))? else {
                    continue;
                };
                candidates.clear();
                index.overlapping(lo, hi, &mut candidates);
                candidates.sort_unstable();
                for &right_index in &candidates {
                    let right = ends[right_index];
                    if left > right {
                        continue;
                    }
                    let right_route = fams.route(right.0);
                    let right_end = right_route.end(right.1);
                    if right_route.is_point() && right_route.dim().len() <= MAX_RANK {
                        let value = |c| {
                            if c == 0 {
                                right_end.pin()
                            } else {
                                right_end.coordinate(c - 1)
                            }
                        };
                        match solve_point(&piece, value, &mut offsets)? {
                            PointSlots::Empty => continue,
                            PointSlots::Exact(slots) => {
                                visit(
                                    left,
                                    right,
                                    IntersectionN::Singleton {
                                        left: slots,
                                        right: &zero[..right_route.dim().len()],
                                    },
                                )?;
                                continue;
                            }
                            PointSlots::General => {}
                        }
                    }
                    let owned;
                    let right_key = if let Some(family) = boxes.get(&right_index) {
                        family
                    } else {
                        owned = right_route.key(right.1);
                        &owned
                    };
                    visit_pair(left, right, &piece, right_key, &mut visit)?;
                }
            }
        } else if left_route.is_point() {
            let Some(pin) = table_value(end.pin(), table)? else {
                continue;
            };
            let base = end.coordinate(coordinate);
            let value = |c| if c == 0 { pin } else { end.coordinate(c - 1) };
            candidates.clear();
            index.overlapping(base, base, &mut candidates);
            candidates.sort_unstable();
            for &right_index in &candidates {
                let right = ends[right_index];
                if left > right {
                    continue;
                }
                let right_route = fams.route(right.0);
                let right_end = right_route.end(right.1);
                if let Some(affine) = boxes.get(&right_index) {
                    if left_route.dim().len() <= MAX_RANK {
                        match solve_point(affine, value, &mut offsets)? {
                            PointSlots::Empty => continue,
                            PointSlots::Exact(slots) => {
                                visit(
                                    left,
                                    right,
                                    IntersectionN::Singleton {
                                        left: &zero[..left_route.dim().len()],
                                        right: slots,
                                    },
                                )?;
                                continue;
                            }
                            PointSlots::General => {}
                        }
                    }
                } else if !(0..=right_end.depth()).all(|c| {
                    let right_base = if c == 0 {
                        right_end.pin()
                    } else {
                        right_end.coordinate(c - 1)
                    };
                    value(c) == right_base
                }) {
                    continue;
                }
                let mut left_key = left_route.key(left.1);
                left_key.cols[0].base = pin;
                let owned;
                let right_key = if let Some(family) = boxes.get(&right_index) {
                    family
                } else {
                    owned = right_route.key(right.1);
                    &owned
                };
                visit_pair(left, right, &left_key, right_key, &mut visit)?;
            }
        }
    }
    Ok(true)
}

fn visit_pair(
    left: PanelEnd,
    right: PanelEnd,
    left_key: &FamilyN,
    right_key: &FamilyN,
    visit: &mut impl FnMut(PanelEnd, PanelEnd, IntersectionN<'_>) -> Result<()>,
) -> Result<()> {
    try_for_each_join_n_with_singletons_where(
        std::slice::from_ref(left_key),
        std::slice::from_ref(right_key),
        |_, _| true,
        |_, _, hit| visit(left, right, hit),
    )
}

type FixedTuples = BTreeMap<Vec<usize>, HashMap<Vec<i64>, TupleBucket>>;

#[derive(Default)]
struct TupleBucket {
    ordinals: Vec<usize>,
    intervals: Option<(usize, Intervals)>,
}

impl TupleBucket {
    fn index_ranges(&mut self, entries: &[ProjectedEnd]) {
        if self.ordinals.len() <= OVERLAP_BUDGET_PER_END {
            return;
        }
        let bounds = |entry: usize, column: usize| entries[entry].bounds[column];
        let score = |column| {
            let (mut low, mut high, mut widths) = (i64::MAX, i64::MIN, 0u128);
            for &entry in &self.ordinals {
                let (a, b) = bounds(entry, column);
                low = low.min(a);
                high = high.max(b);
                widths += u128::from(a.abs_diff(b)) + 1;
            }
            widths as f64 / (u128::from(low.abs_diff(high)) + 1) as f64
        };
        let Some((column, coverage)) = (0..entries[self.ordinals[0]].bounds.len())
            .map(|column| (column, score(column)))
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
        else {
            return;
        };
        if coverage >= self.ordinals.len() as f64 {
            return;
        }
        let mut ranges = std::mem::take(&mut self.ordinals)
            .into_iter()
            .map(|entry| {
                let (lo, hi) = bounds(entry, column);
                (lo, hi, entry)
            })
            .collect::<Vec<_>>();
        ranges.sort_unstable();
        self.intervals = Some((column, Intervals::from_sorted(ranges)));
    }

    fn candidates(&self, value: impl Fn(usize) -> i64, out: &mut Vec<usize>) {
        if let Some((column, index)) = &self.intervals {
            let point = value(*column);
            index.overlapping(point, point, out);
        } else {
            out.extend_from_slice(&self.ordinals);
        }
    }
}

struct ProjectedEnd {
    end: PanelEnd,
    key: FamilyN,
    bounds: Vec<(i64, i64)>,
}

#[derive(Default)]
struct ProjectedBoxes {
    tuples: FixedTuples,
    entries: Vec<ProjectedEnd>,
}

impl ProjectedBoxes {
    fn insert(&mut self, end: PanelEnd, family: FamilyN) -> Result<()> {
        let mut columns = Vec::new();
        let mut key = Vec::new();
        let mut bounds = Vec::with_capacity(family.cols.len());
        for (column, value) in family.cols.iter().enumerate() {
            if let Some((lo, hi)) = af(value.bounds(&family.dim))? {
                bounds.push((lo, hi));
                if lo == hi {
                    columns.push(column);
                    key.push(lo);
                }
            } else {
                return Ok(());
            }
        }
        self.tuples
            .entry(columns)
            .or_default()
            .entry(key)
            .or_default()
            .ordinals
            .push(self.entries.len());
        self.entries.push(ProjectedEnd {
            end,
            key: family,
            bounds,
        });
        Ok(())
    }

    fn index_ranges(&mut self) {
        for tuples in self.tuples.values_mut() {
            for bucket in tuples.values_mut() {
                bucket.index_ranges(&self.entries);
            }
        }
    }
}

/// A group can be crowded along every individual column while affine boxes
/// still fix distinct tuples. Index only those boxes and probe them directly
/// with borrowed singleton ends. Match each endpoint pair in original order.
pub(super) fn try_projected_pairs(
    fams: &(impl PanelSource + ?Sized),
    ends: &[PanelEnd],
    table: &[Seg],
    pairs: &mut Vec<PanelPair>,
) -> Result<bool> {
    if ends.len() < MIN_ENDS {
        return Ok(false);
    }
    let mut point_count = 0;
    let mut affines = Vec::new();
    for &end in ends {
        let route = fams.route(end.0);
        if matches!(route, RouteRef::Point(_)) {
            point_count += 1;
        } else if route.is_point() {
            return Ok(false);
        } else {
            affines.push(end);
        }
    }
    if affines.is_empty() || point_count < ends.len() - ends.len() / 4 {
        return Ok(false);
    }
    let mut raw = ProjectedBoxes::default();
    let mut opposite = ProjectedBoxes::default();
    for &end @ (family, side) in &affines {
        let key = fams.route(family).key(side);
        let (pieces, _) = split("panel join pin", &key, table)?;
        raw.insert(end, key)?;
        for piece in pieces {
            opposite.insert(end, piece)?;
        }
    }
    // Too many distinct projections would re-scan each point too often. A
    // free box offers no fixed coordinates to narrow its possible contacts.
    const MAX_PROJECTIONS: usize = 8;
    if [&raw, &opposite]
        .iter()
        .any(|index| index.tuples.len() > MAX_PROJECTIONS || index.tuples.contains_key(&[][..]))
    {
        if fabric_model::stage_timing::enabled() {
            fabric_model::stage_timing::mark(&format!(
                "panel_tuple_projection_rejected_ends_{}_masks_{}_{}",
                ends.len(),
                raw.tuples.len(),
                opposite.tuples.len()
            ));
        }
        return Ok(false);
    }
    raw.index_ranges();
    opposite.index_ranges();
    let mut remaining = ends.len().saturating_mul(OVERLAP_BUDGET_PER_END);
    let mut remaining_bounds = remaining.saturating_mul(4);
    let mut key = Vec::new();
    let mut candidates = Vec::new();
    let mut offsets = [0; MAX_RANK];
    let zero = [0; MAX_RANK];
    let (mut pin_low, mut pin_high) = (i64::MAX, i64::MIN);
    let (mut mapped_low, mut mapped_high) = (i64::MAX, i64::MIN);
    for &point @ (family, side) in ends {
        let route = fams.route(family);
        if !matches!(route, RouteRef::Point(_)) {
            continue;
        }
        let point_end = route.end(side);
        let pin = point_end.pin();
        let mapped = table_value(pin, table)?;
        pin_low = pin_low.min(pin);
        pin_high = pin_high.max(pin);
        if let Some(pin) = mapped {
            mapped_low = mapped_low.min(pin);
            mapped_high = mapped_high.max(pin);
        }
        for (index, point_first, pin) in [(&raw, true, mapped), (&opposite, false, Some(pin))] {
            let Some(pin) = pin else { continue };
            let value = |column| {
                if column == 0 {
                    pin
                } else {
                    point_end.coordinate(column - 1)
                }
            };
            candidates.clear();
            for (columns, tuples) in &index.tuples {
                key.clear();
                key.extend(columns.iter().copied().map(value));
                let Some(bucket) = tuples.get(key.as_slice()) else {
                    continue;
                };
                let start = candidates.len();
                bucket.candidates(value, &mut candidates);
                let Some(budget) = remaining_bounds.checked_sub(candidates.len() - start) else {
                    if fabric_model::stage_timing::enabled() {
                        fabric_model::stage_timing::mark(&format!(
                            "panel_tuple_interval_budget_exceeded_ends_{}_fixed_columns_{}",
                            ends.len(),
                            columns.len(),
                        ));
                    }
                    return Ok(false);
                };
                remaining_bounds = budget;
            }
            // Split pieces of one affine end may fix different columns.
            // Restore their authored solver order across projection buckets.
            candidates.sort_unstable();
            for &candidate in &candidates {
                let ProjectedEnd {
                    end: other,
                    key: affine,
                    bounds,
                } = &index.entries[candidate];
                let [left, right] = if point_first {
                    [point, *other]
                } else {
                    [*other, point]
                };
                if left >= right {
                    continue;
                }
                if !bounds
                    .iter()
                    .enumerate()
                    .all(|(column, &(lo, hi))| (lo..=hi).contains(&value(column)))
                {
                    continue;
                }
                let Some(budget) = remaining.checked_sub(1) else {
                    if fabric_model::stage_timing::enabled() {
                        fabric_model::stage_timing::mark(&format!(
                            "panel_tuple_projection_budget_exceeded_ends_{}",
                            ends.len(),
                        ));
                    }
                    return Ok(false);
                };
                remaining = budget;
                let mut record = |left, right, hit: IntersectionN<'_>| {
                    pairs.push(PanelPair::new(
                        left,
                        right,
                        Some(PanelIntersection::new(hit)),
                    ));
                    Ok(())
                };
                if route.dim().len() <= MAX_RANK {
                    match solve_point(affine, value, &mut offsets)? {
                        PointSlots::Empty => continue,
                        PointSlots::Exact(slots) => {
                            let point_slots = &zero[..route.dim().len()];
                            let (left_slots, right_slots) = if point_first {
                                (point_slots, slots)
                            } else {
                                (slots, point_slots)
                            };
                            record(
                                left,
                                right,
                                IntersectionN::Singleton {
                                    left: left_slots,
                                    right: right_slots,
                                },
                            )?;
                            continue;
                        }
                        PointSlots::General => {}
                    }
                }
                let mut point_key = route.key(side);
                point_key.cols[0].base = pin;
                let (left_key, right_key) = if point_first {
                    (&point_key, affine)
                } else {
                    (affine, &point_key)
                };
                visit_pair(left, right, left_key, right_key, &mut record)?;
            }
        }
    }
    drop(raw);
    drop(opposite);
    // A pair of points needs the continuation of one input pin to appear
    // among the other input pins. Disjoint bounds rule out the whole point
    // join, regardless of the placement paths or source order.
    if mapped_low <= mapped_high && pin_low <= mapped_high && mapped_low <= pin_high {
        let mut points = Vec::with_capacity(point_count);
        points.extend(
            ends.iter()
                .copied()
                .filter(|&(family, _)| matches!(fams.route(family), RouteRef::Point(_))),
        );
        let (family, side) = points[0];
        let depth = fams.route(family).end(side).depth();
        #[cfg(test)]
        PROJECTED_POINT_PAIR_ENDS.with(|count| count.set(count.get() + points.len()));
        group_panel_ends(fams, &mut points, depth, &[], table, pairs)?;
    }
    let mut same_end = BTreeSet::new();
    materialized_panel_pairs(fams, &affines, &[], table, pairs, &mut same_end)?;
    same_end_panel_pairs(fams, same_end, table, pairs)?;
    if fabric_model::stage_timing::enabled() {
        let candidates = ends.len().saturating_mul(OVERLAP_BUDGET_PER_END) - remaining;
        fabric_model::stage_timing::mark(&format!(
            "panel_tuple_projection_ends_{}_candidates_{candidates}",
            ends.len()
        ));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::{
        konst, materialized_panel_pairs, record_panel_pair, AffN, FEnd, Fam, Kind, OrderedRoutes,
        PanelPair, TermKey,
    };
    use super::*;
    use std::collections::BTreeSet;

    fn route(dim: Vec<u64>, pin: i64, comps: Vec<AffN>) -> Fam {
        let endpoint = |kind, comps| FEnd {
            kind,
            leaf: TermKey(3),
            port: String::new(),
            cell: None,
            comps,
            pin: konst(pin, dim.len()),
        };
        let e = [
            endpoint(Kind::Dev, Vec::new()),
            endpoint(Kind::Panel(TermKey(3)), comps),
        ];
        Fam {
            dim,
            e,
            hops: Vec::new(),
        }
    }

    #[test]
    fn borrowed_mixed_panel_join_preserves_order_and_every_general_solution() {
        let column = |base, steps: &[i64]| AffN {
            base,
            coef: steps.to_vec(),
        };
        let varying = || {
            route(
                vec![4, 3],
                11,
                vec![column(-3, &[1, 0]), column(2, &[0, -2])],
            )
        };
        let repeated = || {
            route(
                vec![2, 3],
                11,
                vec![column(-1, &[0, 0]), column(-2, &[0, 0])],
            )
        };
        let mut routes = OrderedRoutes::default();
        routes.push(varying()); // affine → point
        for x in -(MIN_ENDS as i64) / 2..MIN_ENDS as i64 / 2 {
            routes.push(route(vec![1], 10, vec![column(x, &[0]), column(-2, &[0])]));
        }
        routes.push(varying()); // point → affine
        routes.push(repeated()); // one point matches every valid slot here
        routes.push(route(vec![1], 11, vec![column(-1, &[0]), column(-2, &[0])]));
        routes.push(route(vec![1], 11, vec![column(-1, &[0]), column(-2, &[0])]));
        let ends: Vec<_> = (0..routes.len()).map(|n| (n, 1)).collect();
        let table = [
            Seg {
                lo: 10,
                n: 1,
                base: 11,
                step: 0,
            },
            Seg {
                lo: 11,
                n: 1,
                base: 10,
                step: 0,
            },
        ];
        let mut baseline = Vec::new();
        let mut same_baseline = BTreeSet::new();
        materialized_panel_pairs(
            &routes,
            &ends,
            &[],
            &table,
            &mut baseline,
            &mut same_baseline,
        )
        .unwrap();
        let mut direct = Vec::new();
        let mut same_direct = BTreeSet::new();
        assert!(try_pairs(
            &routes,
            &ends,
            &table,
            |left, right, hit| record_panel_pair(
                &routes,
                &mut direct,
                &mut same_direct,
                left,
                right,
                hit
            )
        )
        .unwrap());
        let exact = |pairs: Vec<PanelPair>| {
            pairs
                .into_iter()
                .map(|pair| {
                    let [a, b] = pair.ends();
                    let rank = routes.route(a.0).dim().len() + routes.route(b.0).dim().len();
                    (
                        pair.order(),
                        pair.intersection().map(|hit| hit.axes(rank).unwrap()),
                    )
                })
                .collect::<Vec<_>>()
        };
        let baseline = exact(baseline);
        assert_eq!(exact(direct), baseline);
        assert_eq!(same_direct, same_baseline);
        assert!(baseline.iter().any(|(_, value)| value
            .as_ref()
            .is_some_and(|(d, _)| d.iter().product::<u64>() == 6)));
        assert_eq!(
            baseline.iter().filter(|(_, value)| value.is_none()).count(),
            2
        );
        assert!(selective_coordinate(&routes, &[(1, 1); SAMPLE]).is_none());
    }

    #[test]
    fn crowded_panel_coordinates_match_by_the_full_fixed_tuple() {
        use super::super::{panel_pairs, paths::PANEL_MATERIALIZED_POINT_KEYS};

        let mut routes = OrderedRoutes::default();
        let affine = |x, y| {
            route(
                vec![2],
                11,
                vec![
                    konst(x, 1),
                    konst(y, 1),
                    AffN {
                        base: 0,
                        coef: vec![1],
                    },
                ],
            )
        };
        routes.push(affine(10, 20));
        for x in 0..64 {
            for y in 0..64 {
                routes.push(route(
                    vec![1],
                    10,
                    vec![konst(x, 1), konst(y, 1), konst(1, 1)],
                ));
            }
        }
        routes.push(affine(20, 10));
        routes.push(route(
            vec![1],
            11,
            vec![konst(3, 1), konst(4, 1), konst(1, 1)],
        ));
        let ends: Vec<_> = (0..routes.len()).map(|n| (n, 1)).collect();
        let table = [
            Seg {
                lo: 10,
                n: 1,
                base: 11,
                step: 0,
            },
            Seg {
                lo: 11,
                n: 1,
                base: 10,
                step: 0,
            },
        ];
        let mut pairs = Vec::new();
        PANEL_MATERIALIZED_POINT_KEYS.with(|count| count.set(0));
        panel_pairs(&routes, &ends, &[], &table, &mut pairs).unwrap();
        pairs.sort_by_key(PanelPair::order);
        let at = |x: usize, y: usize| 1 + x * 64 + y;
        assert_eq!(pairs.len(), 3);
        assert_eq!(pairs[0].ends(), [(0, 1), (at(10, 20), 1)]);
        assert_eq!(pairs[1].ends(), [(at(3, 4), 1), (4098, 1)]);
        assert_eq!(pairs[2].ends(), [(at(20, 10), 1), (4097, 1)]);
        assert_eq!(pairs[0].intersection().unwrap().slot(0), Some(1));
        assert!(pairs[1].intersection().is_none());
        assert_eq!(pairs[2].intersection().unwrap().slot(1), Some(1));
        assert_eq!(PANEL_MATERIALIZED_POINT_KEYS.with(|count| count.get()), 0);

        let mut projected = Vec::new();
        PROJECTED_POINT_PAIR_ENDS.with(|count| count.set(0));
        assert!(try_projected_pairs(&routes, &ends, &table, &mut projected).unwrap());
        projected.sort_by_key(PanelPair::order);
        assert_eq!(PROJECTED_POINT_PAIR_ENDS.with(|count| count.get()), 4097);
        assert!(pairs.iter().zip(&projected).all(|(old, new)| {
            old.ends() == new.ends()
                && old.intersection().map(|hit| hit.axes(2).unwrap())
                    == new.intersection().map(|hit| hit.axes(2).unwrap())
        }));
        assert_eq!(pairs.len(), projected.len());
    }

    #[test]
    fn projected_panel_matches_preserve_split_piece_order_across_masks() {
        let table = [
            Seg {
                lo: 1,
                n: 1,
                base: 20,
                step: 0,
            },
            Seg {
                lo: 2,
                n: 2,
                base: 20,
                step: 0,
            },
        ];
        let mut routes = OrderedRoutes::default();
        let mut affine = route(
            vec![2, 2],
            0,
            vec![
                konst(42, 2),
                AffN {
                    base: 0,
                    coef: vec![1, 1],
                },
            ],
        );
        affine.e[1].pin.coef = vec![1, 2];
        routes.push(affine);
        for x in 0..MIN_ENDS as i64 {
            routes.push(route(vec![1], 20, vec![konst(42, 1), konst(x, 1)]));
        }
        let ends: Vec<_> = (0..routes.len()).map(|n| (n, 1)).collect();
        let positions = |rows: Vec<PanelPair>| {
            rows.into_iter()
                .filter(|pair| pair.ends() == [(0, 1), (2, 1)])
                .map(|pair| {
                    let hit = pair.intersection().unwrap();
                    [hit.slot(0).unwrap(), hit.slot(1).unwrap()]
                })
                .collect::<Vec<_>>()
        };
        let mut ordinary = Vec::new();
        materialized_panel_pairs(
            &routes,
            &ends,
            &[],
            &table,
            &mut ordinary,
            &mut BTreeSet::new(),
        )
        .unwrap();
        let expected = positions(ordinary);
        assert_eq!(expected, [[1, 0], [0, 1]]);
        let mut projected = Vec::new();
        assert!(try_projected_pairs(&routes, &ends, &table, &mut projected).unwrap());
        assert_eq!(positions(projected), expected);
    }

    #[test]
    fn crowded_fixed_tuple_can_index_the_remaining_pin_ranges() {
        let mut routes = OrderedRoutes::default();
        let width = 32;
        let groups = MIN_ENDS / width;
        let offset = 10_000;
        for group in 0..groups {
            let mut affine = route(
                vec![width as u64],
                offset + (width * group) as i64,
                vec![konst(42, 1)],
            );
            affine.e[1].pin.coef[0] = 1;
            routes.push(affine);
        }
        for pin in 0..MIN_ENDS as i64 {
            routes.push(route(vec![1], pin, vec![konst(42, 1)]));
        }
        let ends: Vec<_> = (0..routes.len()).map(|n| (n, 1)).collect();
        let table = [
            Seg {
                lo: 0,
                n: MIN_ENDS as u64,
                base: offset,
                step: 1,
            },
            Seg {
                lo: offset,
                n: MIN_ENDS as u64,
                base: 0,
                step: 1,
            },
        ];
        let mut pairs = Vec::new();
        PROJECTED_POINT_PAIR_ENDS.with(|count| count.set(0));
        assert!(try_projected_pairs(&routes, &ends, &table, &mut pairs).unwrap());
        assert_eq!(PROJECTED_POINT_PAIR_ENDS.with(|count| count.get()), 0);
        assert_eq!(pairs.len(), MIN_ENDS);
        for (pin, pair) in pairs.into_iter().enumerate() {
            assert_eq!(pair.ends(), [(pin / width, 1), (groups + pin, 1)]);
            assert_eq!(
                pair.intersection().unwrap().slot(0),
                Some((pin % width) as u64)
            );
        }
    }

    #[test]
    fn a_selective_sample_does_not_admit_a_crowded_coordinate() {
        let mut routes = OrderedRoutes::default();
        for coordinate in 0..64 {
            for _ in 0..64 {
                routes.push(route(vec![1], 10, vec![konst(coordinate, 1)]));
            }
        }
        routes.push(route(
            vec![2],
            11,
            vec![AffN {
                base: 0,
                coef: vec![63],
            }],
        ));
        let ends: Vec<_> = (0..routes.len()).map(|n| (n, 1)).collect();
        assert_eq!(selective_coordinate(&routes, &ends), Some(0));
        let table = [Seg {
            lo: 10,
            n: 1,
            base: 11,
            step: 0,
        }];
        assert!(!try_pairs(&routes, &ends, &table, |_, _, _| Ok(())).unwrap());
    }

    #[test]
    fn borrowed_slot_solver_keeps_signed_axes_and_origin_and_leaves_lattices_to_fallback() {
        let family = FamilyN {
            dim: vec![3, 4, 2],
            origin: vec![4, 7, 9],
            cols: vec![
                AffN {
                    base: -20,
                    coef: vec![0, -3, 0],
                },
                AffN {
                    base: 3,
                    coef: vec![-5, 2, 0],
                },
                AffN {
                    base: -1,
                    coef: vec![3, -2, -1],
                },
            ],
        };
        let point = [-26, 2, -3];
        let mut offsets = [0; MAX_RANK];
        let PointSlots::Exact(slots) = solve_point(&family, |i| point[i], &mut offsets).unwrap()
        else {
            panic!("exact separable solution");
        };
        assert_eq!(slots, [5, 9, 10]);
        assert!(matches!(
            solve_point(&family, |i| point[i] + i64::from(i == 0), &mut offsets).unwrap(),
            PointSlots::Empty
        ));
        let unresolved = FamilyN::new(
            vec![3, 3],
            vec![AffN {
                base: -2,
                coef: vec![1, -1],
            }],
        );
        assert!(matches!(
            solve_point(&unresolved, |_| -2, &mut offsets).unwrap(),
            PointSlots::General
        ));
    }
}
