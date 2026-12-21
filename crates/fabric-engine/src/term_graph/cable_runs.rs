//! The distinct cable cells a term's closed links cross, as disjoint runs (RT-ARCH-1008).
//!
//! A closed family names the cable cells of its hops as affine columns of its box; two families
//! (or two hops of one family) can name the same cells (the lanes of one cable split over
//! families by a shuffle). [`cable_cell_runs`] takes every cable hop as a box of cells, with the
//! axes the cell does not vary along collapsed, and keeps each distinct cell once: a box is
//! joined with the boxes kept so far (`join_runs_n` on the cell columns), the cells already kept
//! are taken out of it (a strided box, or the unit-stride boxes of the complement) and the rest
//! is a new run. The rows of `tg_name` kind `link` are the runs, so a cell is named once.
mod point_paths;

use super::chains::{
    consumed_box, fold, name_of, path_text, reparam, subtract, BoxN, ClosedFamilies, ClosedFamily,
    ClosedHop, ClosedRoute,
};
use super::runs::{Edge, EdgePacker, EdgeRun, End, Link};
use super::Val;
use anyhow::{anyhow, bail, Result};
use fabric_model::affine::{join_runs_n, subtract_strided, AffN, FamilyN, StridedBox};
use fabric_model::normalized::{Model, TermKey};
use point_paths::{visit_rectangle, PointPaths};
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashSet};
use std::ops::{Bound::Included, Range};
use std::sync::Arc;

#[cfg(test)]
thread_local! {
    static CANDIDATE_BOXES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static AFFINE_OWNER_BOUNDS_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static POINT_OWNER_BOUNDS_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A sub-box of one hop of one family: `origin + stride * t`, `t < dim`, on the family's axes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopRef {
    pub family: usize,
    pub hop: usize,
    extent: HopExtent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HopExtent {
    Unshifted(Arc<[u64]>),
    Strided(Box<StridedBox>),
}

impl HopRef {
    fn unshifted(
        family: usize,
        hop: usize,
        dim: &[u64],
        dimensions: &mut HashSet<Arc<[u64]>>,
    ) -> Self {
        // Keep references to shared shapes. Family and hop still name the
        // individual source placement and its signed affine path.
        let dim = if let Some(dim) = dimensions.get(dim) {
            Arc::clone(dim)
        } else {
            let dim = Arc::<[u64]>::from(dim);
            dimensions.insert(Arc::clone(&dim));
            dim
        };
        Self {
            family,
            hop,
            extent: HopExtent::Unshifted(dim),
        }
    }

    fn new(
        family: usize,
        hop: usize,
        extent: StridedBox,
        dimensions: &mut HashSet<Arc<[u64]>>,
    ) -> Self {
        if extent.origin.iter().all(|&x| x == 0) && extent.stride.iter().all(|&x| x == 1) {
            return Self::unshifted(family, hop, &extent.count, dimensions);
        }
        Self {
            family,
            hop,
            extent: HopExtent::Strided(Box::new(extent)),
        }
    }

    /// Materialize the original box only when a consumer needs its coordinates.
    pub fn coordinates(&self) -> StridedBox {
        match &self.extent {
            HopExtent::Unshifted(dim) => StridedBox {
                origin: vec![0; dim.len()],
                stride: vec![1; dim.len()],
                count: dim.to_vec(),
            },
            HopExtent::Strided(extent) => (**extent).clone(),
        }
    }
}

/// A box of distinct cable cells of one part type below a closing term: the cell path as
/// affine columns of the box position, the unit key of the cells likewise, and the boxes of
/// family hops that cross it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CableRun {
    pub ty: TermKey,
    pub cell_path: Vec<AffN>,
    pub dim: Vec<u64>,
    pub link: AffN,
    pub hops: Vec<HopRef>,
}

pub(super) enum PackedCableRun {
    // A point's geometry and unit key are already in its first source hop.
    Fixed { first: HopRef, others: Vec<HopRef> },
    Affine(Box<CableRun>),
}

pub(super) enum CableRunRef<'run, 'source> {
    Fixed {
        route: ClosedRoute<'source>,
        hop: ClosedHop<'source>,
        first: Option<&'run HopRef>,
        others: &'run [HopRef],
    },
    Affine(&'run CableRun),
}

impl PackedCableRun {
    fn first(&self) -> &HopRef {
        match self {
            Self::Fixed { first, .. } => first,
            Self::Affine(run) => &run.hops[0],
        }
    }

    fn push_hop<'source>(
        &mut self,
        get: impl FnOnce(usize) -> ClosedRoute<'source>,
        local_types: &BTreeSet<TermKey>,
        hop: impl FnOnce() -> HopRef,
    ) {
        // The owner is still needed for names, link keys and counts. Only
        // the later incidence is unused for a proved declaration-local mode.
        if !local_types.is_empty() && local_types.contains(&self.view(get).ty()) {
            return;
        }
        let hop = hop();
        match self {
            Self::Fixed { others, .. } => others.push(hop),
            Self::Affine(run) => run.hops.push(hop),
        }
    }

    pub(super) fn view<'run, 'source>(
        &'run self,
        get: impl FnOnce(usize) -> ClosedRoute<'source>,
    ) -> CableRunRef<'run, 'source> {
        match self {
            Self::Fixed { first, others } => {
                let route = get(first.family);
                CableRunRef::Fixed {
                    route,
                    hop: route.hop(first.hop),
                    first: Some(first),
                    others,
                }
            }
            Self::Affine(run) => CableRunRef::Affine(run),
        }
    }

    fn into_owned<'a>(self, get: impl FnOnce(usize) -> ClosedRoute<'a>) -> CableRun {
        match self {
            Self::Fixed { first, others } => {
                let route = get(first.family);
                let hop = route.hop(first.hop);
                CableRun {
                    ty: hop.kind().0,
                    cell_path: hop.path().into_owned(),
                    dim: route.dim().to_vec(),
                    link: route.link().into_owned(),
                    hops: std::iter::once(first).chain(others).collect(),
                }
            }
            Self::Affine(run) => *run,
        }
    }
}

impl<'run> CableRunRef<'run, '_> {
    pub(super) fn ty(&self) -> TermKey {
        match self {
            Self::Fixed { hop, .. } => hop.kind().0,
            Self::Affine(run) => run.ty,
        }
    }

    pub(super) fn dim(&self) -> &[u64] {
        match self {
            Self::Fixed { route, .. } => route.dim(),
            Self::Affine(run) => &run.dim,
        }
    }

    pub(super) fn path(&self) -> Cow<'_, [AffN]> {
        match self {
            Self::Fixed { hop, .. } => hop.path(),
            Self::Affine(run) => Cow::Borrowed(&run.cell_path),
        }
    }

    fn depth(&self) -> usize {
        match self {
            Self::Fixed { hop, .. } => hop.depth(),
            Self::Affine(run) => run.cell_path.len(),
        }
    }

    fn base(&self, position: usize) -> i64 {
        match self {
            Self::Fixed { hop, .. } => hop.column(position).0,
            Self::Affine(run) => run.cell_path[position].base,
        }
    }

    fn bases(&self) -> impl DoubleEndedIterator<Item = i64> + '_ {
        (0..self.depth()).map(|i| self.base(i))
    }

    fn link(&self) -> Cow<'_, AffN> {
        match self {
            Self::Fixed { route, .. } => route.link(),
            Self::Affine(run) => Cow::Borrowed(&run.link),
        }
    }

    fn link_base(&self) -> i64 {
        match self {
            Self::Fixed { route, .. } => route.link_base(),
            Self::Affine(run) => run.link.base,
        }
    }

    pub(super) fn hops(&self) -> impl Iterator<Item = &'run HopRef> {
        let (first, others) = match self {
            Self::Fixed { first, others, .. } => (*first, *others),
            Self::Affine(run) => (None, run.hops.as_slice()),
        };
        first.into_iter().chain(others)
    }
}

/// `col` over the strided sub-box `s` of its box.
pub(super) fn over(col: &AffN, s: &StridedBox) -> Result<AffN> {
    Ok(AffN {
        base: col.at(&s.origin).map_err(|e| anyhow!("{e}"))?,
        coef: col
            .coef
            .iter()
            .zip(&s.stride)
            .map(|(c, st)| {
                i64::try_from(*c as i128 * *st as i128).map_err(|_| anyhow!("affine overflow"))
            })
            .collect::<Result<_>>()?,
    })
}

fn path_bounds(path: &[AffN], dim: &[u64]) -> Result<Vec<(i64, i64)>> {
    path.iter()
        .map(|col| {
            col.bounds(dim)
                .map_err(|e| anyhow!("{e}"))?
                .ok_or_else(|| anyhow!("an empty cable cell run"))
        })
        .collect()
}

fn fixed_prefix(bounds: &[(i64, i64)]) -> Vec<i64> {
    bounds
        .iter()
        .take_while(|&&(lo, hi)| lo == hi)
        .map(|&(lo, _)| lo)
        .collect()
}

struct AffineOwner {
    index: usize,
    bounds: Vec<(i64, i64)>,
}

impl AffineOwner {
    fn fixed_suffix(&self) -> Option<i64> {
        self.bounds
            .last()
            .and_then(|&(lo, hi)| (lo == hi).then_some(lo))
    }
}

enum AffineBucket {
    Flat(Vec<AffineOwner>),
    BySuffix(SuffixOwners),
}

impl Default for AffineBucket {
    fn default() -> Self {
        Self::Flat(Vec::new())
    }
}

#[derive(Default)]
struct SuffixOwners {
    fixed: BTreeMap<i64, Vec<AffineOwner>>,
    varying: Vec<AffineOwner>,
}

impl SuffixOwners {
    fn push(&mut self, owner: AffineOwner) {
        if let Some(suffix) = owner.fixed_suffix() {
            self.fixed.entry(suffix).or_default().push(owner);
        } else {
            self.varying.push(owner);
        }
    }
}

impl AffineBucket {
    fn push(&mut self, owner: AffineOwner) {
        let owners = match self {
            Self::Flat(owners) => owners,
            Self::BySuffix(index) => {
                index.push(owner);
                return;
            }
        };
        owners.push(owner);
        // Leave small or undiscriminated buckets as flat vectors. Check only
        // on doubling to keep construction linear even when nothing separates.
        let n = owners.len();
        if n < 32 || !n.is_power_of_two() {
            return;
        }
        let mut suffixes = owners.iter().filter_map(AffineOwner::fixed_suffix);
        let Some(first) = suffixes.next() else {
            return;
        };
        let (distinct, fixed) = suffixes.fold((false, 1), |(distinct, n), slot| {
            (distinct || slot != first, n + 1)
        });
        if distinct && fixed >= n / 2 {
            let mut suffixes = SuffixOwners::default();
            for owner in std::mem::take(owners) {
                suffixes.push(owner);
            }
            *self = Self::BySuffix(suffixes);
        }
    }

    fn visit(&self, suffix: Option<(i64, i64)>, add: &mut impl FnMut(&[AffineOwner])) {
        match self {
            Self::Flat(bucket) => add(bucket),
            Self::BySuffix(index) => {
                let (lo, hi) = suffix.unwrap_or((i64::MIN, i64::MAX));
                for (_, bucket) in index.fixed.range(lo..=hi) {
                    add(bucket);
                }
                add(&index.varying);
            }
        }
    }
}

/// The only live source axis and the only varying path coordinate of a line.
fn line_axes(path: &[AffN], dim: &[u64]) -> Option<(usize, usize)> {
    let mut live = dim.iter().enumerate().filter(|(_, n)| **n > 1);
    let (source, _) = live.next()?;
    if live.next().is_some() {
        return None;
    }
    let mut varying = path
        .iter()
        .enumerate()
        .filter(|(_, col)| col.coef[source] != 0);
    let (coordinate, _) = varying.next()?;
    varying.next().is_none().then_some((source, coordinate))
}

fn contiguous_axes(path: &[AffN], dim: &[u64]) -> Option<(usize, usize)> {
    line_axes(path, dim)
        .filter(|&(source, coordinate)| path[coordinate].coef[source].unsigned_abs() == 1)
}

fn contains_line(
    owner: &CableRun,
    path: &[AffN],
    dim: &[u64],
    axis: usize,
    coordinate: usize,
) -> bool {
    let Some((owner_axis, owner_coordinate)) = line_axes(&owner.cell_path, &owner.dim) else {
        return false;
    };
    if owner_coordinate != coordinate
        || owner
            .cell_path
            .iter()
            .zip(path)
            .enumerate()
            .any(|(index, (old, new))| index != coordinate && old.base != new.base)
    {
        return false;
    }
    let owner_column = &owner.cell_path[coordinate];
    let column = &path[coordinate];
    let stride = owner_column.coef[owner_axis].unsigned_abs();
    if column.base.abs_diff(owner_column.base) % stride != 0
        || column.coef[axis].unsigned_abs() % stride != 0
    {
        return false;
    }
    let extent = |column: &AffN, axis: usize, count: u64| {
        let start = i128::from(column.base);
        let end = start + i128::from(column.coef[axis]) * i128::from(count - 1);
        (start.min(end), start.max(end))
    };
    let (owner_lo, owner_hi) = extent(owner_column, owner_axis, owner.dim[owner_axis]);
    let (lo, hi) = extent(column, axis, dim[axis]);
    owner_lo <= lo && hi <= owner_hi
}

#[derive(Default)]
struct FixedLineOwners {
    // Each key is the complete tuple of fixed coordinates followed by the
    // interval's end. Ends and starts are both increasing within a line.
    by_axis: BTreeMap<usize, BTreeMap<Vec<i64>, (i64, usize)>>,
}

fn other_coordinates(
    bounds: &[(i64, i64)],
    axis: usize,
) -> impl Iterator<Item = (i64, i64)> + Clone + '_ {
    bounds
        .iter()
        .enumerate()
        .filter_map(move |(c, &interval)| (c != axis).then_some(interval))
}

impl FixedLineOwners {
    fn insert(&mut self, bounds: &[(i64, i64)], axis: usize, owner: usize) -> bool {
        let index = self.by_axis.entry(axis).or_default();
        let (lo, hi) = bounds[axis];
        let mut end: Vec<_> = other_coordinates(bounds, axis).map(|(lo, _)| lo).collect();
        end.push(i64::MAX);
        let mut start = end.clone();
        start[bounds.len() - 1] = lo;
        let interval = (Included(start.as_slice()), Included(end.as_slice()));
        if index
            .range::<[i64], _>(interval)
            .next()
            .is_some_and(|(_, &(start, _))| start <= hi)
        {
            return false;
        }
        start[bounds.len() - 1] = hi;
        index.insert(start, (lo, owner));
        true
    }

    fn candidates(&self, bounds: &[(i64, i64)], owners: &mut Vec<usize>) {
        for (&axis, index) in &self.by_axis {
            let (lo, hi) = bounds[axis];
            let fixed = other_coordinates(bounds, axis);
            let mut start: Vec<_> = fixed.clone().map(|(lo, _)| lo).collect();
            let mut end: Vec<_> = fixed.clone().map(|(_, hi)| hi).collect();
            let single_line = start == end;
            start.push(lo);
            end.push(i64::MAX);
            if single_line {
                let interval = (Included(start.as_slice()), Included(end.as_slice()));
                for (_, &(first, owner)) in index.range::<[i64], _>(interval) {
                    #[cfg(test)]
                    AFFINE_OWNER_BOUNDS_TESTS.with(|tests| tests.set(tests.get() + 1));
                    if first > hi {
                        break;
                    }
                    owners.push(owner);
                }
                continue;
            }

            let _inspected = visit_rectangle(index, start, &end, |&(first, owner)| {
                if first <= hi {
                    owners.push(owner);
                }
            });
            #[cfg(test)]
            AFFINE_OWNER_BOUNDS_TESTS.with(|tests| tests.set(tests.get() + _inspected));
        }
    }
}

#[derive(Default)]
struct Owners {
    points: PointPaths,
    contiguous: BTreeMap<i64, (i64, usize)>,
    lines: FixedLineOwners,
    affine: BTreeMap<Vec<i64>, AffineBucket>,
}

impl Owners {
    fn record(&mut self, run: &CableRun, index: usize) -> Result<()> {
        if run.dim.iter().all(|&n| n == 1) {
            self.points.insert(
                run.cell_path.iter().map(|col| col.base).collect::<Vec<_>>(),
                index,
            );
        } else {
            let bounds = path_bounds(&run.cell_path, &run.dim)?;
            if let Some((_, axis)) = contiguous_axes(&run.cell_path, &run.dim) {
                if let [(lo, hi)] = bounds.as_slice() {
                    // Actual owned cells are disjoint. If that cannot be assumed for
                    // this interval, leave it in the general affine index.
                    let overlaps = self
                        .contiguous
                        .range(*lo..)
                        .next()
                        .is_some_and(|(_, &(start, _))| start <= *hi);
                    if !overlaps {
                        self.contiguous.insert(*hi, (*lo, index));
                        return Ok(());
                    }
                } else if self.lines.insert(&bounds, axis, index) {
                    return Ok(());
                }
            }
            self.affine
                .entry(fixed_prefix(&bounds))
                .or_default()
                .push(AffineOwner { index, bounds });
        }
        Ok(())
    }

    fn has_affine(&self) -> bool {
        !(self.contiguous.is_empty() && self.lines.by_axis.is_empty() && self.affine.is_empty())
    }

    fn candidates(&self, path: &[AffN], dim: &[u64], point: bool) -> Result<Vec<usize>> {
        if !self.has_affine() && (point || self.points.is_empty()) {
            return Ok(Vec::new());
        }
        let bounds = path_bounds(path, dim)?;
        Ok(self.bound_candidates(&bounds, point))
    }

    fn point_candidates(&self, path: &[i64]) -> Vec<usize> {
        if !self.has_affine() {
            return Vec::new();
        }
        let mut bounds = [(0, 0); 16];
        if let Some(short) = bounds.get_mut(..path.len()) {
            for (bound, &coordinate) in short.iter_mut().zip(path) {
                *bound = (coordinate, coordinate);
            }
            self.bound_candidates(short, true)
        } else {
            let bounds: Vec<_> = path
                .iter()
                .map(|&coordinate| (coordinate, coordinate))
                .collect();
            self.bound_candidates(&bounds, true)
        }
    }

    fn bound_candidates(&self, bounds: &[(i64, i64)], point: bool) -> Vec<usize> {
        let mut owners = Vec::new();
        if !point && !self.points.is_empty() {
            let lo: Vec<_> = bounds.iter().map(|&(lo, _)| lo).collect();
            let hi: Vec<_> = bounds.iter().map(|&(_, hi)| hi).collect();
            let _inspected = self
                .points
                .visit_rectangle(lo, hi, |owner| owners.push(owner));
            #[cfg(test)]
            POINT_OWNER_BOUNDS_TESTS.with(|tests| tests.set(tests.get() + _inspected));
        }
        if let [(lo, hi)] = bounds {
            for (_, &(start, index)) in self.contiguous.range(*lo..) {
                #[cfg(test)]
                AFFINE_OWNER_BOUNDS_TESTS.with(|tests| tests.set(tests.get() + 1));
                if start > *hi {
                    break;
                }
                owners.push(index);
            }
        }
        self.lines.candidates(bounds, &mut owners);
        if !self.affine.is_empty() {
            self.affine_candidates(bounds, &mut owners);
        }
        // Keep previous ownership order independent of the paths' lexical order.
        owners.sort_unstable();
        owners
    }

    fn affine_candidates(&self, bounds: &[(i64, i64)], owners: &mut Vec<usize>) {
        let mut add = |bucket: &[AffineOwner]| {
            owners.extend(bucket.iter().filter_map(|owner| {
                #[cfg(test)]
                AFFINE_OWNER_BOUNDS_TESTS.with(|tests| tests.set(tests.get() + 1));
                owner
                    .bounds
                    .iter()
                    .zip(bounds)
                    .all(|(&(lo, hi), &(other_lo, other_hi))| lo <= other_hi && other_lo <= hi)
                    .then_some(owner.index)
            }));
        };

        let prefix = fixed_prefix(bounds);
        let suffix = bounds.last().copied();
        // A shorter or equal fixed prefix has to agree with the query's fixed columns.
        for n in 0..=prefix.len() {
            if let Some(bucket) = self.affine.get(&prefix[..n]) {
                bucket.visit(suffix, &mut add);
            }
        }
        if let Some(&(lo, hi)) = bounds.get(prefix.len()) {
            // A longer fixed prefix has to start within the next column's interval.
            // The maximum suffix admits every longer key at the upper endpoint.
            let mut start = prefix.clone();
            start.push(lo);
            let mut end = prefix;
            end.push(hi);
            end.resize(bounds.len(), i64::MAX);
            let interval = (Included(start.as_slice()), Included(end.as_slice()));
            for (_, bucket) in self.affine.range::<[i64], _>(interval) {
                bucket.visit(suffix, &mut add);
            }
        }
    }
}

fn cable_hops<'a>(
    len: usize,
    get: impl Fn(usize) -> ClosedRoute<'a> + Copy + 'a,
) -> impl Iterator<Item = (usize, usize)> + 'a {
    (0..len).flat_map(move |family| {
        get(family)
            .hops()
            .enumerate()
            .filter_map(move |(hop, item)| item.kind().1.then_some((family, hop)))
    })
}

/// A closed cable can only share ownership with a path of the same depth
/// whose leading cell interval overlaps. Preserve each independent component
/// in input order, keeping large repeated child subtrees in separate joins.
fn partition_hops<'a>(
    len: usize,
    get: impl Fn(usize) -> ClosedRoute<'a> + Copy + 'a,
) -> Option<Vec<Vec<(usize, usize)>>> {
    partition_hops_for(len, get, None)
}

fn partition_hops_for<'a>(
    len: usize,
    get: impl Fn(usize) -> ClosedRoute<'a> + Copy + 'a,
    local_types: Option<&BTreeSet<TermKey>>,
) -> Option<Vec<Vec<(usize, usize)>>> {
    let mut intervals = BTreeMap::<usize, BTreeMap<i64, (i64, usize)>>::new();
    for (family, hop) in cable_hops(len, get) {
        let row = get(family);
        let path = row.hop(hop);
        if local_types.is_some_and(|types| !types.contains(&path.kind().0)) {
            return None;
        }
        let (lo, hi) = if path.depth() == 0 {
            (0, 0)
        } else {
            path.column_bounds(0, row.dim()).ok()??
        };
        let (upper, count) = intervals
            .entry(path.depth())
            .or_default()
            .entry(lo)
            .or_insert((hi, 0));
        *upper = (*upper).max(hi);
        *count = count.checked_add(1)?;
    }

    let mut components = BTreeMap::<usize, BTreeMap<i64, usize>>::new();
    let mut counts = Vec::<usize>::new();
    for (depth, intervals) in intervals {
        let starts = components.entry(depth).or_default();
        let mut end = None;
        for (lo, (hi, count)) in intervals {
            if end.is_none_or(|upper| lo > upper) {
                starts.insert(lo, counts.len());
                counts.push(count);
            } else {
                let size = counts
                    .last_mut()
                    .expect("an open component has a hop count");
                *size = size.checked_add(count)?;
            }
            end = Some(end.map_or(hi, |upper| hi.max(upper)));
        }
    }
    if counts.len() < 2 {
        return None;
    }

    // A cable's base belongs to its nonempty leading interval, so the
    // component counted above also receives that hop in source order below.
    let mut partitions: Vec<_> = counts.into_iter().map(Vec::with_capacity).collect();

    for (family, hop) in cable_hops(len, get) {
        let path = get(family).hop(hop);
        let start = if path.depth() == 0 {
            0
        } else {
            path.column(0).0
        };
        let (_, &partition) = components[&path.depth()].range(..=start).next_back()?;
        partitions[partition].push((family, hop));
    }
    Some(partitions)
}

/// The distinct cable cells of every term's closed families, as disjoint runs.
pub fn cable_cell_runs(
    families: &BTreeMap<TermKey, Vec<ClosedFamily>>,
) -> Result<BTreeMap<TermKey, Vec<CableRun>>> {
    families
        .iter()
        .map(|(&term, list)| {
            let get = |index| ClosedRoute::Affine(&list[index]);
            let runs = runs_for(term, list.len(), get, &BTreeSet::new())?;
            Ok((
                term,
                runs.into_iter().map(|run| run.into_owned(get)).collect(),
            ))
        })
        .collect()
}

pub(super) fn packed_cable_cell_runs<'a>(
    families: impl IntoIterator<Item = (&'a TermKey, &'a ClosedFamilies)>,
    local_types: &BTreeSet<TermKey>,
) -> Result<BTreeMap<TermKey, Vec<PackedCableRun>>> {
    families
        .into_iter()
        .map(|(&term, list)| {
            Ok((
                term,
                runs_for(term, list.len(), |index| list.get(index), local_types)?,
            ))
        })
        .collect()
}

#[cfg(test)]
pub(super) fn compact_cable_cell_runs(
    families: &BTreeMap<TermKey, ClosedFamilies>,
) -> Result<BTreeMap<TermKey, Vec<CableRun>>> {
    Ok(packed_cable_cell_runs(families, &BTreeSet::new())?
        .into_iter()
        .map(|(term, runs)| {
            let family = &families[&term];
            (
                term,
                runs.into_iter()
                    .map(|run| run.into_owned(|index| family.get(index)))
                    .collect(),
            )
        })
        .collect())
}

fn runs_for<'a>(
    term: TermKey,
    len: usize,
    get: impl Fn(usize) -> ClosedRoute<'a> + Copy + 'a,
    local_types: &BTreeSet<TermKey>,
) -> Result<Vec<PackedCableRun>> {
    let timed = fabric_model::stage_timing::enabled().then(std::time::Instant::now);
    let Some(partitions) = partition_hops(len, get) else {
        return assemble_runs(get, cable_hops(len, get), local_types);
    };
    if let Some(started) = timed {
        let largest = partitions.iter().map(Vec::len).max().unwrap_or(0);
        super::stage_mark(
            &format!(
                "cable owners term {}: {} disjoint components, {largest} hops in the largest",
                term.0,
                partitions.len()
            ),
            started,
        );
    }
    // Release each ownership index before opening the next component.
    // Retain the finished runs, which are needed by the cable-mode fold.
    let assembled = (|| -> Result<Vec<_>> {
        let mut ranges = Vec::with_capacity(partitions.len());
        let mut runs = Vec::new();
        for hops in partitions {
            let hop_count = hops.len();
            let mut group = assemble_runs(get, hops, local_types)?;
            if let Some(started) = timed.filter(|_| hop_count >= 4096) {
                let points = group
                    .iter()
                    .filter(|run| matches!(run, PackedCableRun::Fixed { .. }))
                    .count();
                let uses: usize = group.iter().map(|run| run.view(get).hops().count()).sum();
                let bytes = group.capacity() * std::mem::size_of::<PackedCableRun>()
                    + group
                        .iter()
                        .map(|run| match run {
                            PackedCableRun::Fixed { others, .. } => {
                                others.capacity() * std::mem::size_of::<HopRef>()
                            }
                            PackedCableRun::Affine(run) => {
                                std::mem::size_of::<CableRun>()
                                    + run.dim.capacity() * std::mem::size_of::<u64>()
                                    + run.cell_path.capacity() * std::mem::size_of::<AffN>()
                                    + run
                                        .cell_path
                                        .iter()
                                        .chain([&run.link])
                                        .map(|col| col.coef.capacity() * std::mem::size_of::<i64>())
                                        .sum::<usize>()
                                    + run.hops.capacity() * std::mem::size_of::<HopRef>()
                            }
                        })
                        .sum::<usize>();
                super::stage_mark(
                    &format!(
                        "cable owners term {} assembled {} runs, {points} points and {uses} hop references in {bytes} retained buffer bytes",
                        term.0,
                        group.len()
                    ),
                    started,
                );
            }
            let start = runs.len();
            runs.append(&mut group);
            ranges.push(start..runs.len());
        }
        order_runs(&mut runs, &mut ranges, PackedCableRun::first);
        Ok(runs)
    })();
    let runs = match assembled {
        Ok(runs) => runs,
        // Retain the original first authored diagnostic if more than one
        // independent component contains an invalid overlap.
        Err(_) => assemble_runs(get, cable_hops(len, get), local_types)?,
    };
    Ok(runs)
}

fn order_runs<R>(runs: &mut [R], groups: &mut [Range<usize>], first: impl Fn(&R) -> &HopRef) {
    // Merge the ordered components by index and apply the result in place.
    // Residual pieces of one hop all came from the same component.
    let mut next = BinaryHeap::new();
    let key = |index: usize, group| {
        let first = first(&runs[index]);
        Reverse((first.family, first.hop, group))
    };
    for (group, range) in groups.iter().enumerate() {
        if !std::ops::Range::is_empty(&*range) {
            next.push(key(range.start, group));
        }
    }
    let mut destination = vec![0; runs.len()];
    let mut target = 0;
    while let Some(Reverse((_, _, group))) = next.pop() {
        let range = &mut groups[group];
        let source = range.next().expect("the queued group has a run");
        destination[source] = target;
        target += 1;
        if !std::ops::Range::is_empty(&*range) {
            next.push(key(range.start, group));
        }
    }
    for i in 0..runs.len() {
        while destination[i] != i {
            let target = destination[i];
            runs.swap(i, target);
            destination.swap(i, target);
        }
    }
}

/// Packed name output for a term whose closed cable modes are all local.
/// The mode writer observes the original owner count and coverage, while
/// affine exceptions retain their original relative order.
pub(super) struct CompactLocalOwners {
    pub(super) count: usize,
    pub(super) connected: BTreeMap<TermKey, u128>,
    affine: Vec<Box<CableRun>>,
    points: Vec<EdgeRun>,
}

pub(super) fn compact_local_owners<'a>(
    term: TermKey,
    len: usize,
    get: impl Fn(usize) -> ClosedRoute<'a> + Copy + 'a,
    local_types: &BTreeSet<TermKey>,
) -> Option<CompactLocalOwners> {
    let started = std::time::Instant::now();
    // On an unavailable proof or a component error, keep the ordinary path.
    // In particular it preserves first-error order across components.
    let partitions = partition_hops_for(len, get, Some(local_types))?;
    let mut groups = Vec::with_capacity(partitions.len());
    let mut affine = Vec::new();
    let mut packers = BTreeMap::new();
    let mut count = 0;
    let mut short_keys = 0;
    let mut direct_fixed = 0;
    let mut connected = BTreeMap::new();
    for hops in partitions {
        let OwnerIndex {
            runs,
            owners,
            direct_fixed: inserted,
        } = assemble_owner_index(get, hops, local_types, true).ok()?;
        direct_fixed += inserted;
        count += runs.len();
        // The partitioner orders disjoint leading intervals of a given
        // depth. Each point index already traverses its full path in order.
        // Feed the same group packer across component boundaries.
        for (depth, index) in owners {
            short_keys += index.points.short_count();
            index.points.into_ordered(|path, owner| {
                let run = runs.view(owner, get);
                let packer: &mut EdgePacker = packers
                    .entry((run.ty(), depth))
                    .or_insert_with(|| EdgePacker::new(0));
                packer.push(name_point(path, run.link_base()));
            });
        }
        for owner in 0..runs.len() {
            let run = runs.view(owner, get);
            *connected.entry(run.ty()).or_default() +=
                run.dim().iter().copied().map(u128::from).product::<u128>();
        }
        let start = affine.len();
        affine.extend(runs.stored.into_iter().filter_map(|run| match run {
            PackedCableRun::Affine(run) if run.dim.iter().any(|&n| n > 1) => Some(run),
            _ => None,
        }));
        groups.push(start..affine.len());
    }
    order_runs(&mut affine, &mut groups, |run| &run.hops[0]);
    for run in &mut affine {
        run.hops = Vec::new();
    }
    let mut points = Vec::new();
    for (_, packer) in packers {
        let forward = packer.finish_runs();
        if forward.len() <= 1 {
            points.extend(forward);
            continue;
        }
        let reverse = reverse_name_cover(&forward)?;
        points.extend(if reverse.len() < forward.len() {
            reverse
        } else {
            forward
        });
    }
    if fabric_model::stage_timing::enabled() {
        super::stage_mark(
            &format!(
                "cable owners term {} streamed {count} owners ({short_keys} compact path keys, {direct_fixed} fixed paths checked in place) into {} point rows and {} affine owners",
                term.0,
                points.len(),
                affine.len()
            ),
            started,
        );
    }
    Some(CompactLocalOwners {
        count,
        connected,
        affine,
        points,
    })
}

fn assemble_runs<'a>(
    get: impl Fn(usize) -> ClosedRoute<'a>,
    hops: impl IntoIterator<Item = (usize, usize)>,
    local_types: &BTreeSet<TermKey>,
) -> Result<Vec<PackedCableRun>> {
    Ok(assemble_owner_index(get, hops, local_types, false)?
        .runs
        .stored)
}

#[derive(Clone, Copy)]
struct OwnerSlot(u64);

impl OwnerSlot {
    fn fixed(family: usize, hop: usize) -> Option<Self> {
        let family = u64::from(u32::try_from(family).ok()?);
        let hop = u32::try_from(hop).ok()?.checked_mul(2)?;
        Some(Self((family << u32::BITS) | u64::from(hop | 1)))
    }

    fn stored(index: usize) -> Self {
        Self((index as u64).checked_mul(2).unwrap())
    }

    fn fixed_source(self) -> Option<(usize, usize)> {
        (self.0 & 1 != 0).then_some((
            (self.0 >> u32::BITS) as usize,
            (self.0 as u32 >> 1) as usize,
        ))
    }
}

/// During local-only name emission, fixed owners borrow the geometry and unit
/// of their source. Only general owners need an incidence allocation.
struct OwnerRuns {
    slots: Option<Vec<OwnerSlot>>,
    stored: Vec<PackedCableRun>,
}

impl OwnerRuns {
    fn new(local_names: bool) -> Self {
        Self {
            slots: local_names.then(Vec::new),
            stored: Vec::new(),
        }
    }

    fn len(&self) -> usize {
        self.slots.as_ref().map_or(self.stored.len(), Vec::len)
    }

    fn slot(&self, ordinal: usize) -> OwnerSlot {
        self.slots
            .as_ref()
            .map_or_else(|| OwnerSlot::stored(ordinal), |slots| slots[ordinal])
    }

    fn push(&mut self, owner: PackedCableRun) {
        if let Some(slots) = &mut self.slots {
            slots.push(OwnerSlot::stored(self.stored.len()));
        }
        self.stored.push(owner);
    }

    fn push_fixed(
        &mut self,
        local: bool,
        family: usize,
        hop: usize,
        first: impl FnOnce() -> HopRef,
    ) {
        if local {
            if let (Some(slots), Some(slot)) = (&mut self.slots, OwnerSlot::fixed(family, hop)) {
                slots.push(slot);
                return;
            }
        }
        self.push(PackedCableRun::Fixed {
            first: first(),
            others: Vec::new(),
        });
    }

    fn affine(&self, ordinal: usize) -> Option<&CableRun> {
        let slot = self.slot(ordinal);
        if slot.fixed_source().is_some() {
            return None;
        }
        match &self.stored[(slot.0 >> 1) as usize] {
            PackedCableRun::Affine(run) => Some(run),
            _ => None,
        }
    }

    fn view<'source>(
        &self,
        ordinal: usize,
        get: impl FnOnce(usize) -> ClosedRoute<'source>,
    ) -> CableRunRef<'_, 'source> {
        let slot = self.slot(ordinal);
        if let Some((family, index)) = slot.fixed_source() {
            let route = get(family);
            return CableRunRef::Fixed {
                route,
                hop: route.hop(index),
                first: None,
                others: &[],
            };
        }
        self.stored[(slot.0 >> 1) as usize].view(get)
    }

    fn push_hop<'source>(
        &mut self,
        ordinal: usize,
        get: impl FnOnce(usize) -> ClosedRoute<'source>,
        local_types: &BTreeSet<TermKey>,
        hop: impl FnOnce() -> HopRef,
    ) {
        let slot = self.slot(ordinal);
        if slot.fixed_source().is_none() {
            self.stored[(slot.0 >> 1) as usize].push_hop(get, local_types, hop);
        }
    }
}

struct OwnerIndex {
    runs: OwnerRuns,
    owners: BTreeMap<usize, Owners>,
    direct_fixed: usize,
}

fn assemble_owner_index<'a>(
    get: impl Fn(usize) -> ClosedRoute<'a>,
    hops: impl IntoIterator<Item = (usize, usize)>,
    local_types: &BTreeSet<TermKey>,
    local_names: bool,
) -> Result<OwnerIndex> {
    let mut runs = OwnerRuns::new(local_names);
    let mut by_depth: BTreeMap<usize, Owners> = BTreeMap::new();
    let mut dimensions = HashSet::new();
    let mut direct_fixed = 0;
    for (fi, hi) in hops {
        let route = get(fi);
        let hop = route.hop(hi);
        let indexes = by_depth.entry(hop.depth()).or_default();
        let fixed_candidates = if let Some(cells) = hop.fixed_cells() {
            let candidates = cells.with_key(|key| {
                if let Some(owner) = indexes.points.get(key) {
                    runs.push_hop(owner, &get, local_types, || {
                        HopRef::unshifted(fi, hi, route.dim(), &mut dimensions)
                    });
                    return None;
                }
                // A stored point already proves every column has the route's
                // rank. Probe the same owner's bounds from its exact path.
                let candidates = indexes.point_candidates(key);
                if candidates.is_empty() {
                    indexes.points.insert(key, runs.len());
                    runs.push_fixed(local_types.contains(&hop.kind().0), fi, hi, || {
                        HopRef::unshifted(fi, hi, route.dim(), &mut dimensions)
                    });
                    direct_fixed += 1;
                    return None;
                }
                Some(candidates)
            });
            let Some(candidates) = candidates else {
                continue;
            };
            Some(candidates)
        } else {
            None
        };
        // Only this hop needs affine columns when creating a new owner or
        // intersecting an earlier run.
        let path = hop.path();
        let box_dim = route.dim();
        // The box of cells: the axes the cell does not vary along collapse.
        let dim: Vec<u64> = (0..box_dim.len())
            .map(|x| {
                if box_dim[x] > 1 && path.iter().any(|c| c.coef[x] != 0) {
                    box_dim[x]
                } else {
                    1
                }
            })
            .collect();
        let point = dim.iter().all(|&n| n == 1);
        if point && hop.fixed_cells().is_none() {
            let path: Vec<_> = path.iter().map(|col| col.base).collect();
            if let Some(owner) = indexes.points.get(&path) {
                // The run sets are disjoint. A point with an exact
                // owner cannot intersect a second, affine run.
                runs.push_hop(owner, &get, local_types, || {
                    HopRef::unshifted(fi, hi, &dim, &mut dimensions)
                });
                continue;
            }
        }
        let owners = match fixed_candidates {
            Some(candidates) => candidates,
            None => indexes.candidates(&path, &dim, point)?,
        };
        let mut taken: Vec<StridedBox> = Vec::new();
        let mut covered: u128 = 0;
        let mut diagonal = false;
        let mut crossed: Vec<(usize, StridedBox)> = Vec::new();
        if !owners.is_empty() {
            let axes = line_axes(&path, &dim);
            if let ([owner], Some((axis, coordinate))) = (owners.as_slice(), axes) {
                if runs
                    .affine(*owner)
                    .is_some_and(|run| contains_line(run, &path, &dim, axis, coordinate))
                {
                    // The hop is wholly within the same affine line.
                    // Keep its original source indices.
                    runs.push_hop(*owner, &get, local_types, || {
                        HopRef::unshifted(fi, hi, &dim, &mut dimensions)
                    });
                    continue;
                }
            }
            let direct = axes.filter(|&(axis, coordinate)| {
                path[coordinate].coef[axis].unsigned_abs() == 1
                    && owners
                        .iter()
                        .all(|&i| runs.view(i, &get).dim().iter().all(|&n| n == 1))
            });
            if let Some((axis, coordinate)) = direct {
                // The index admitted only points inside these bounds. With one
                // unit-stride coordinate the path fills the bounds exactly, and
                // each point selects one position on the hop's live axis.
                covered = owners.len() as u128;
                for owner in owners {
                    let mut origin = vec![0; dim.len()];
                    origin[axis] = path[coordinate]
                        .base
                        .abs_diff(runs.view(owner, &get).base(coordinate));
                    let part = StridedBox {
                        origin,
                        stride: vec![1; dim.len()],
                        count: vec![1; dim.len()],
                    };
                    taken.push(part.clone());
                    crossed.push((owner, part));
                }
            } else {
                let kept: Vec<FamilyN> = owners
                    .iter()
                    .map(|&i| {
                        let owner = runs.view(i, &get);
                        FamilyN::new(owner.dim().to_vec(), owner.path().into_owned())
                    })
                    .collect();
                #[cfg(test)]
                CANDIDATE_BOXES.with(|count| count.set(count.get() + kept.len()));
                let key = FamilyN::new(dim.clone(), path.to_vec());
                let parts = join_runs_n(&[key], &kept).map_err(|e| anyhow!("{e}"))?;
                for p in parts {
                    let (pdim, ax) = reparam(&p.m)?;
                    let db = dim.len();
                    let mut live = vec![false; pdim.len()];
                    for a in &ax[..db] {
                        for (y, l) in live.iter_mut().enumerate() {
                            *l |= pdim[y] > 1 && a.coef[y] != 0;
                        }
                    }
                    covered += (0..pdim.len())
                        .filter(|y| live[*y])
                        .map(|y| pdim[y] as u128)
                        .product::<u128>();
                    match consumed_box(&ax[..db], &pdim) {
                        Ok(b) => {
                            crossed.push((owners[p.b], b.clone()));
                            taken.push(b);
                        }
                        Err(_) => diagonal = true,
                    }
                }
            }
        }
        let total: u128 = dim.iter().map(|d| *d as u128).product();
        let pieces: Vec<StridedBox> = if covered >= total && !diagonal {
            Vec::new()
        } else if diagonal {
            bail!("cable cells of a term overlap along a diagonal");
        } else if taken.is_empty() {
            vec![StridedBox {
                origin: vec![0; dim.len()],
                stride: vec![1; dim.len()],
                count: dim.clone(),
            }]
        } else if taken.iter().all(|b| b.stride.iter().all(|s| *s == 1)) {
            let boxes: Vec<BoxN> = taken
                .iter()
                .map(|b| (b.origin.clone(), b.count.clone()))
                .collect();
            subtract(&dim, &boxes)
                .into_iter()
                .map(|(lo, size)| StridedBox {
                    stride: vec![1; lo.len()],
                    origin: lo,
                    count: size,
                })
                .collect()
        } else if taken.len() == 1 {
            subtract_strided(&dim, &taken[0]).map_err(|e| anyhow!("{e}"))?
        } else {
            bail!("several strided overlaps of cable cells in one term");
        };
        for (owner, b) in crossed {
            runs.push_hop(owner, &get, local_types, || {
                HopRef::new(fi, hi, b, &mut dimensions)
            });
        }
        for s in pieces {
            if let Some(cells) = hop.fixed_cells() {
                debug_assert_eq!(s.count, route.dim());
                debug_assert!(s.origin.iter().all(|&base| base == 0));
                debug_assert!(s.stride.iter().all(|&step| step == 1));
                cells.with_key(|key| indexes.points.insert(key, runs.len()));
                runs.push_fixed(local_types.contains(&hop.kind().0), fi, hi, || {
                    HopRef::unshifted(fi, hi, route.dim(), &mut dimensions)
                });
                continue;
            }
            let run = CableRun {
                ty: hop.kind().0,
                cell_path: path.iter().map(|c| over(c, &s)).collect::<Result<_>>()?,
                dim: s.count.clone(),
                link: over(&route.link(), &s)?,
                hops: vec![HopRef::new(fi, hi, s, &mut dimensions)],
            };
            indexes.record(&run, runs.len())?;
            runs.push(PackedCableRun::Affine(Box::new(run)));
        }
    }
    Ok(OwnerIndex {
        runs,
        owners: by_depth,
        direct_fixed,
    })
}

/// The `link` rows of `tg_name` of a term: the first cell of each run (its name), the cells as a
/// path run and the unit key as a run, one row per run.
pub fn link_name_rows(model: &Model, term: TermKey, runs: &[CableRun]) -> Result<Vec<Vec<Val>>> {
    runs.iter()
        .map(|run| link_name_row(model, term, CableRunRef::Affine(run)))
        .collect()
}

pub(super) fn packed_link_name_rows(
    model: &Model,
    term: TermKey,
    families: &ClosedFamilies,
    runs: &[PackedCableRun],
) -> Result<Vec<Vec<Val>>> {
    runs.iter()
        .map(|run| link_name_row(model, term, run.view(|index| families.get(index))))
        .collect()
}

fn link_name_row(model: &Model, term: TermKey, run: CableRunRef<'_, '_>) -> Result<Vec<Val>> {
    let path = run.path();
    let link = run.link();
    let mut cols: Vec<&AffN> = path.iter().collect();
    cols.push(&link);
    let base_path: Vec<_> = path.iter().map(|c| c.base).collect();
    let dim = run.dim();
    let Some((folded_dim, steps)) = fold(dim, &cols) else {
        let live: Vec<_> = (0..dim.len()).filter(|&axis| dim[axis] > 1).collect();
        let axes = super::runs::ChainAxes {
            dim: live.iter().map(|&axis| dim[axis]).collect(),
            steps: cols
                .iter()
                .map(|column| live.iter().map(|&axis| column.coef[axis]).collect())
                .collect(),
        };
        axes.count()?;
        let zero_steps = vec![[0i64; 2]; cols.len()];
        let mut row = stored_link_name(model, term, &base_path, link.base, [1, 1], &zero_steps)?;
        row[4] = Val::Text(serde_json::to_string(&axes)?);
        return Ok(row);
    };
    stored_link_name(model, term, &base_path, link.base, folded_dim, &steps)
}

fn stored_link_name(
    model: &Model,
    term: TermKey,
    path: &[i64],
    target: i64,
    dim: [u64; 2],
    steps: &[[i64; 2]],
) -> Result<Vec<Val>> {
    let comps: Vec<u32> = path.iter().map(|c| *c as u32).collect();
    let (link, path_steps) = steps.split_last().expect("a stored link key column");
    let path_step = |axis| path_text(&path_steps.iter().map(|s| s[axis]).collect::<Vec<_>>());
    Ok(vec![
        Val::Int(i64::from(term.0)),
        Val::text(name_of(model, term, &comps)?),
        Val::text("link"),
        Val::Int(target),
        Val::Int(dim[0] as i64),
        Val::Int(dim[1] as i64),
        path_text(path),
        path_step(0),
        path_step(1),
        Val::Int(link[0]),
        Val::Int(link[1]),
    ])
}

/// Pack paths with the same cable type and depth. In one order the deepest
/// coordinate varies first, in the other the shallowest. Both encode the
/// same path-to-unit map, so choose the smaller exact cover for each group.
fn pack_name_points<'run, 'source>(
    group: &mut [usize],
    get: &impl Fn(usize) -> CableRunRef<'run, 'source>,
) -> Vec<EdgeRun> {
    let Some(&first) = group.first() else {
        return Vec::new();
    };
    let depth = get(first).depth();
    if depth <= 8 {
        // Resolve each shared source hop once before either sort. The
        // signed slots have the same ordering as the original paths.
        let keys: Option<Vec<_>> = group
            .iter()
            .map(|&index| {
                let run = get(index);
                let mut path = [0i16; 8];
                for (out, coordinate) in path.iter_mut().zip(run.bases()) {
                    *out = i16::try_from(coordinate).ok()?;
                }
                Some((path, run.link_base()))
            })
            .collect();
        if let Some(mut keys) = keys {
            return pack_short_name_points(&mut keys, depth);
        }
    }
    pack_wide_name_points(group, get)
}

fn pack_wide_name_points<'run, 'source>(
    group: &mut [usize],
    get: &impl Fn(usize) -> CableRunRef<'run, 'source>,
) -> Vec<EdgeRun> {
    let pack = |items: &[usize]| {
        pack_name_order(items.iter().map(|&index| {
            let run = get(index);
            (run.bases().collect(), run.link_base())
        }))
    };
    group.sort_unstable_by(|&a, &b| get(a).bases().cmp(get(b).bases()));
    let forward = pack(group);
    if forward.len() <= 1 {
        return forward;
    }
    group.sort_unstable_by(|&a, &b| get(a).bases().rev().cmp(get(b).bases().rev()));
    let reverse = pack(group);
    if reverse.len() < forward.len() {
        reverse
    } else {
        forward
    }
}

fn pack_short_name_points(group: &mut [([i16; 8], i64)], depth: usize) -> Vec<EdgeRun> {
    let pack = |items: &[([i16; 8], i64)]| {
        pack_name_order(
            items
                .iter()
                .map(|(path, key)| (path[..depth].iter().copied().map(i64::from).collect(), *key)),
        )
    };
    group.sort_unstable_by_key(|&(path, _)| path);
    let forward = pack(group);
    if forward.len() <= 1 {
        return forward;
    }
    group.sort_unstable_by(|(a, _), (b, _)| a.iter().rev().cmp(b.iter().rev()));
    let reverse = pack(group);
    if reverse.len() < forward.len() {
        reverse
    } else {
        forward
    }
}

fn pack_name_order(items: impl IntoIterator<Item = (Vec<i64>, i64)>) -> Vec<EdgeRun> {
    let mut packer = EdgePacker::new(0);
    for (comps, key) in items {
        packer.push(name_point(comps, key));
    }
    packer.finish_runs()
}

fn name_point(comps: Vec<i64>, key: i64) -> Edge {
    let end = End {
        head: String::new(),
        comps,
        vertex: Some(0),
        null: false,
    };
    Edge::new("link", Link::Int(key), end, End::null())
}

/// Replay the exact second name order from a disjoint forward cover. A
/// row is a set of monotonic lines along its longer axis. Keep one heap
/// entry per line, rather than sorting a new record for every point.
fn reverse_name_cover(forward: &[EdgeRun]) -> Option<Vec<EdgeRun>> {
    struct Line {
        row: usize,
        axis: usize,
        at: [u64; 2],
        remaining: u64,
        backwards: bool,
    }
    let mut heap = BinaryHeap::new();
    let mut lines = Vec::new();
    for (index, row) in forward.iter().enumerate() {
        let dims = [row.n, row.outer];
        let axis = usize::from(row.n < row.outer);
        let other = 1 - axis;
        let depth = row.tpl.a.comps.len();
        let backwards = row.cols[..depth]
            .iter()
            .rev()
            .map(|c| [c.step, c.outer][axis])
            .find(|&step| step != 0)
            .is_some_and(|step| step < 0);
        for j in 0..dims[other] {
            let mut at = [0; 2];
            at[other] = j;
            if backwards {
                at[axis] = dims[axis] - 1;
            }
            let key = reverse_coordinate(row, at)?;
            heap.push(Reverse((key, lines.len())));
            lines.push(Line {
                row: index,
                axis,
                at,
                remaining: dims[axis],
                backwards,
            });
        }
    }
    let mut packer = EdgePacker::new(0);
    while let Some(Reverse((key, index))) = heap.pop() {
        let line = &mut lines[index];
        let row = &forward[line.row];
        let unit = point_column(row.cols[row.tpl.a.comps.len() + 2], line.at)?;
        packer.push(name_point(key.into_iter().rev().collect(), unit));
        line.remaining -= 1;
        if line.remaining != 0 {
            if line.backwards {
                line.at[line.axis] -= 1;
            } else {
                line.at[line.axis] += 1;
            }
            heap.push(Reverse((reverse_coordinate(row, line.at)?, index)));
        }
    }
    Some(packer.finish_runs())
}

fn point_column(col: fabric_model::affine::Aff, [i, j]: [u64; 2]) -> Option<i64> {
    i128::from(col.base)
        .checked_add(i128::from(col.step) * i128::from(i))?
        .checked_add(i128::from(col.outer) * i128::from(j))?
        .try_into()
        .ok()
}

fn reverse_coordinate(row: &EdgeRun, at: [u64; 2]) -> Option<Vec<i64>> {
    row.cols[..row.tpl.a.comps.len()]
        .iter()
        .rev()
        .map(|&col| point_column(col, at))
        .collect()
}

pub(super) fn packed_compact_link_name_rows(
    model: &Model,
    term: TermKey,
    families: &ClosedFamilies,
    runs: &[PackedCableRun],
) -> Result<Vec<Vec<Val>>> {
    let get = |index: usize| runs[index].view(|family| families.get(family));
    let mut rows = Vec::new();
    let mut points = BTreeMap::<_, Vec<_>>::new();
    for index in 0..runs.len() {
        let run = get(index);
        if run.dim().iter().all(|&count| count == 1) {
            points
                .entry((run.ty(), run.depth()))
                .or_default()
                .push(index);
        } else {
            rows.push(link_name_row(model, term, run)?);
        }
    }
    for (_, mut group) in points {
        for run in pack_name_points(&mut group, &get) {
            rows.push(packed_name_row(model, term, &run)?);
        }
    }
    Ok(rows)
}

fn packed_name_row(model: &Model, term: TermKey, run: &EdgeRun) -> Result<Vec<Val>> {
    let path = &run.tpl.a.comps;
    let key = run.cols[path.len() + 2];
    let steps = run.cols[..path.len()]
        .iter()
        .chain([&key])
        .map(|column| [column.step, column.outer])
        .collect::<Vec<_>>();
    stored_link_name(model, term, path, key.base, [run.n, run.outer], &steps)
}

impl CompactLocalOwners {
    pub(super) fn name_rows(&self, model: &Model, term: TermKey) -> Result<Vec<Vec<Val>>> {
        self.affine
            .iter()
            .map(|run| link_name_row(model, term, CableRunRef::Affine(run)))
            .chain(
                self.points
                    .iter()
                    .map(|run| packed_name_row(model, term, run)),
            )
            .collect()
    }

    #[cfg(all(test, feature = "verilog"))]
    pub(super) fn take_name_rows(&mut self, model: &Model, term: TermKey) -> Result<Vec<Vec<Val>>> {
        let affine = std::mem::take(&mut self.affine);
        let points = std::mem::take(&mut self.points);
        affine
            .into_iter()
            .map(|run| link_name_row(model, term, CableRunRef::Affine(&run)))
            .chain(
                points
                    .into_iter()
                    .map(|run| packed_name_row(model, term, &run)),
            )
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::chains::{ChainEnd, Hop};
    use super::*;

    // The work counters are thread-local. Exercise the same owner solver
    // on this thread when a fixture asserts its exact candidate counts.
    fn measure_owner_solver(
        families: &BTreeMap<TermKey, Vec<ClosedFamily>>,
    ) -> Result<BTreeMap<TermKey, Vec<CableRun>>> {
        families
            .iter()
            .map(|(term, list)| {
                let get = |index| ClosedRoute::Affine(&list[index]);
                let runs = assemble_runs(get, cable_hops(list.len(), get), &BTreeSet::new())?;
                Ok((
                    *term,
                    runs.into_iter().map(|run| run.into_owned(get)).collect(),
                ))
            })
            .collect()
    }

    #[test]
    fn disjoint_leading_placements_keep_cable_ownership_and_source_order() {
        let col = |base, step| AffN {
            base,
            coef: vec![step],
        };
        let fixed = |first, tail, link| family(vec![1], link, vec![col(first, 0), col(tail, 0)]);
        let mut families = vec![
            fixed(11, 6, 1),
            fixed(2, 6, 2),
            fixed(11, 7, 3),
            fixed(4, 6, 4),
            family(vec![3], 5, vec![col(4, -1), col(6, 0)]),
            family(vec![2], 6, vec![col(11, 0), col(6, 1)]),
            fixed(11, 9, 7),
            family(vec![5], 8, vec![col(11, 0), col(7, 1)]),
        ];
        // An identical leading coordinate at another depth is another cable path.
        let shallow = Hop {
            cell_path: vec![col(4, 0)],
            ..families[3].hops[0].clone()
        };
        families[3].hops.push(shallow);
        let partitions =
            partition_hops(families.len(), |i| ClosedRoute::Affine(&families[i])).unwrap();
        assert_eq!(
            partitions,
            [
                vec![(3, 1)],
                vec![(1, 0), (3, 0), (4, 0)],
                vec![(0, 0), (2, 0), (5, 0), (6, 0), (7, 0)]
            ]
        );
        assert_eq!(
            partitions.iter().map(Vec::capacity).collect::<Vec<_>>(),
            [1, 3, 5]
        );
        let term = TermKey(1);
        let grouped = BTreeMap::from([(term, families)]);
        let expected = measure_owner_solver(&grouped).unwrap();
        let actual = cable_cell_runs(&grouped).unwrap();
        assert_eq!(actual, expected);
        assert_eq!(actual[&term].len(), 9);
        assert_eq!(
            actual[&term]
                .iter()
                .map(|row| row.link.base)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4, 4, 5, 7, 8, 8]
        );
    }

    #[test]
    fn partitioned_cable_errors_follow_source_order() {
        let col = |base, coef| AffN { base, coef };
        let families = [
            family(
                vec![2],
                0,
                vec![col(9, vec![0]), col(i64::MAX, vec![1]), col(0, vec![0])],
            ),
            family(
                vec![2],
                1,
                vec![col(2, vec![0]), col(0, vec![1]), col(0, vec![1])],
            ),
            family(
                vec![3, 3],
                2,
                vec![col(2, vec![0, 0]), col(0, vec![1, 0]), col(0, vec![0, 1])],
            ),
        ];
        let term = TermKey(1);
        let local_types = BTreeSet::from([TermKey(2)]);
        let get = |index| ClosedRoute::Affine(&families[index]);
        let partitions = partition_hops_for(families.len(), get, Some(&local_types)).unwrap();
        let component_error = assemble_runs(get, partitions[0].iter().copied(), &local_types)
            .err()
            .unwrap();
        assert_eq!(
            component_error.to_string(),
            "cable cells of a term overlap along a diagonal"
        );
        let source_error = assemble_runs(get, cable_hops(families.len(), get), &local_types)
            .err()
            .unwrap()
            .to_string();
        assert_ne!(source_error, component_error.to_string());
        assert!(source_error.contains("overflow"), "{source_error}");
        assert!(compact_local_owners(term, families.len(), get, &local_types).is_none());
        assert_eq!(
            runs_for(term, families.len(), get, &local_types)
                .err()
                .unwrap()
                .to_string(),
            source_error
        );
    }

    fn hop_ref(
        family: usize,
        hop: usize,
        origin: Vec<u64>,
        stride: Vec<u64>,
        count: Vec<u64>,
    ) -> HopRef {
        HopRef::new(
            family,
            hop,
            StridedBox {
                origin,
                stride,
                count,
            },
            &mut HashSet::new(),
        )
    }

    #[test]
    fn unshifted_hop_extents_share_the_same_dimensions() {
        let cable = |tail, link| {
            family(
                vec![2],
                link,
                vec![
                    AffN {
                        base: 3,
                        coef: vec![0],
                    },
                    AffN {
                        base: tail,
                        coef: vec![1],
                    },
                ],
            )
        };
        let term = TermKey(1);
        let runs =
            cable_cell_runs(&BTreeMap::from([(term, vec![cable(0, 1), cable(4, 2)])])).unwrap();
        let [first, second] = runs[&term].as_slice() else {
            panic!("expected two disjoint cable runs");
        };
        let (HopExtent::Unshifted(left), HopExtent::Unshifted(right)) =
            (&first.hops[0].extent, &second.hops[0].extent)
        else {
            panic!("both hops should keep their whole source shape");
        };
        assert_eq!(left.as_ref(), &[2]);
        assert_eq!(first.hops[0].family, 0);
        assert_eq!(second.hops[0].family, 1);
        assert!(std::ptr::eq(left.as_ref(), right.as_ref()));
    }

    #[test]
    fn cable_hop_references_keep_their_box_in_a_compact_record() {
        assert!(std::mem::size_of::<HopRef>() <= std::mem::size_of::<[usize; 6]>());
        for extent in [
            StridedBox {
                origin: vec![0, 0, 0],
                stride: vec![1, 1, 1],
                count: vec![1, 5, 6],
            },
            StridedBox {
                origin: vec![4, 0],
                stride: vec![1, 3],
                count: vec![7, 2],
            },
        ] {
            let hop = HopRef::new(12, 19, extent.clone(), &mut HashSet::new());
            assert_eq!((hop.family, hop.hop), (12, 19));
            assert_eq!(hop.coordinates(), extent);
        }
    }

    #[test]
    fn cached_signed_name_keys_keep_the_full_affine_cover() {
        let col = |base| AffN {
            base,
            coef: vec![0],
        };
        let mut points = Vec::new();
        for row in (0..17).rev() {
            for slot in (0..31).rev() {
                points.push(CableRun {
                    ty: TermKey(4),
                    cell_path: vec![col(row - 32_768), col(32_767 - 2 * slot), col(-7)],
                    dim: vec![1],
                    link: col(row + 32 * slot),
                    hops: Vec::new(),
                });
            }
        }
        let compare = |points: &[CableRun]| {
            let get = |index: usize| CableRunRef::Affine(&points[index]);
            let mut indices = (0..points.len()).collect::<Vec<_>>();
            let fields = |runs: Vec<EdgeRun>| {
                runs.into_iter()
                    .map(|run| (run.tpl, run.n, run.outer, run.cols))
                    .collect::<Vec<_>>()
            };
            let expected = pack_wide_name_points(&mut indices.clone(), &get);
            assert_eq!(
                fields(pack_name_points(&mut indices, &get)),
                fields(expected)
            );
        };
        compare(&points);
        for point in &mut points {
            point.cell_path[0].base -= 1;
        }
        compare(&points);
    }

    #[test]
    fn streamed_local_names_keep_the_smaller_cover_across_owner_partitions() {
        let term = TermKey(1);
        let local_types = BTreeSet::from([TermKey(2)]);
        let col = |base, step| AffN {
            base,
            coef: vec![step],
        };
        let mut routes = Vec::new();
        for x in (-1..=1).rev() {
            for (y, offset) in [(2, 30), (1, 10), (0, 0)] {
                routes.push(family(
                    vec![1],
                    100 + x - offset,
                    vec![col(x, 0), col(y, 0)],
                ));
            }
        }
        routes.push(family(vec![4], 80, vec![col(5, 0), col(0, 1)]));
        let get = |index| ClosedRoute::Affine(&routes[index]);
        let baseline = runs_for(term, routes.len(), get, &local_types).unwrap();
        let actual = compact_local_owners(term, routes.len(), get, &local_types).unwrap();
        assert_eq!(actual.count, baseline.len());
        assert_eq!(actual.connected, BTreeMap::from([(TermKey(2), 13)]));

        let points = |index: usize| baseline[index].view(get);
        let mut indices = (0..9).collect::<Vec<_>>();
        let expected = pack_name_points(&mut indices, &points);
        assert_eq!(expected.len(), 2);
        let forward = pack_name_order((-1..=1).flat_map(|x| {
            [(0, 0), (1, 10), (2, 30)]
                .into_iter()
                .map(move |(y, offset)| (vec![x, y], 100 + x - offset))
        }));
        assert!(forward.len() > expected.len());
        let fields = |runs: &[EdgeRun]| {
            runs.iter()
                .map(|run| (run.tpl.clone(), run.n, run.outer, run.cols.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(fields(&actual.points), fields(&expected));
        assert_eq!(actual.affine.len(), 1);
        assert_eq!(actual.affine[0].dim, baseline[9].view(get).dim());
        assert!(actual.affine[0].hops.is_empty());
    }

    #[test]
    fn cable_name_points_keep_every_unit_key_in_two_packed_axes() {
        let mut points = Vec::new();
        for lane in 0..4 {
            for tray in (0..16).rev() {
                for floor in (0..12).rev() {
                    let base = |base| AffN {
                        base,
                        coef: vec![0],
                    };
                    points.push(CableRun {
                        ty: TermKey(9),
                        cell_path: vec![base(floor), base(tray * 2), base(lane)],
                        dim: vec![1],
                        link: base(floor * 10000 + tray * 1024 + lane % 3),
                        hops: Vec::new(),
                    });
                }
            }
        }
        let mut group = (0..points.len()).collect::<Vec<_>>();
        let packed = pack_name_points(&mut group, &|index| CableRunRef::Affine(&points[index]));
        assert_eq!(packed.len(), 4);
        let mut expanded = Vec::new();
        for run in &packed {
            for j in 0..run.outer as i64 {
                for i in 0..run.n as i64 {
                    let value = |column: usize| {
                        let col = run.cols[column];
                        col.base + col.step * i + col.outer * j
                    };
                    expanded.push(([value(0), value(1), value(2)], value(5)));
                }
            }
        }
        expanded.sort_unstable();
        let mut expected = points
            .iter()
            .map(|run| {
                (
                    [
                        run.cell_path[0].base,
                        run.cell_path[1].base,
                        run.cell_path[2].base,
                    ],
                    run.link.base,
                )
            })
            .collect::<Vec<_>>();
        expected.sort_unstable();
        assert_eq!(expanded, expected);
    }

    fn family(dim: Vec<u64>, link: i64, cell_path: Vec<AffN>) -> ClosedFamily {
        let ty = TermKey(2);
        let constant = |base| AffN {
            base,
            coef: vec![0; dim.len()],
        };
        let a = ChainEnd {
            ty,
            comps: Vec::new(),
            pin: constant(0),
        };
        ClosedFamily {
            link: constant(link),
            lane: constant(0),
            dim,
            a: a.clone(),
            b: a,
            hops: vec![Hop {
                cell_path,
                ty,
                cable: true,
                pin_in: None,
                pin_out: None,
            }],
        }
    }

    #[test]
    fn local_modes_omit_only_later_references_of_the_same_first_owners() {
        let term = TermKey(1);
        let fixed = TermKey(2);
        let mixed = TermKey(3);
        let route = |ty, base, step, count, link| {
            let mut route = family(
                vec![count],
                link,
                vec![AffN {
                    base,
                    coef: vec![step],
                }],
            );
            route.hops[0].ty = ty;
            route
        };
        // Separate types share test shape, not cells. The later affine
        // crossing also overlaps a point and extends either type's cover.
        let families = [
            route(fixed, 0, 0, 1, 10),
            route(mixed, 20, 0, 1, 20),
            route(fixed, 1, 1, 3, 30),
            route(mixed, 21, 1, 3, 40),
            route(fixed, 0, 0, 1, 50),
            route(mixed, 20, 0, 1, 60),
            route(fixed, 0, 1, 5, 70),
            route(mixed, 20, 1, 5, 80),
        ];
        let get = |i| ClosedRoute::Affine(&families[i]);
        let all = runs_for(term, families.len(), get, &BTreeSet::new()).unwrap();
        let retained = runs_for(term, families.len(), get, &BTreeSet::from([fixed])).unwrap();
        assert_eq!(all.len(), 6);
        assert_eq!(retained.len(), all.len());
        let mut omitted = 0;
        for (index, (before, after)) in all.into_iter().zip(retained).enumerate() {
            let before = before.into_owned(get);
            let after = after.into_owned(get);
            assert_eq!(after.ty, before.ty);
            assert_eq!(after.cell_path, before.cell_path);
            assert_eq!(after.link, before.link);
            assert_eq!(after.dim, before.dim);
            if after.ty == fixed {
                assert_eq!(after.hops, before.hops[..1]);
                omitted += before.hops.len() - 1;
            } else {
                assert_eq!(after.hops, before.hops);
            }
            #[cfg(feature = "verilog")]
            {
                // Provide independent per-route classifications to the actual
                // fold's selection rule. Only the later leg of the mixed
                // point supplies a conflicting mode.
                let fold = |run: &CableRun, conflicting| -> Result<_> {
                    let mut selected = None;
                    for hop in &run.hops {
                        let mode = if conflicting && hop.family == 5 {
                            ("fast", 200)
                        } else {
                            ("slow", 100)
                        };
                        super::super::folds::merge_run_mode(
                            &mut selected,
                            (mode.0.to_owned(), Some(mode.1)),
                            term,
                            index,
                        )?;
                    }
                    Ok(selected.unwrap())
                };
                assert_eq!(fold(&after, false).unwrap(), ("slow".into(), Some(100)));
                assert_eq!(fold(&after, false).unwrap(), fold(&before, false).unwrap());
                if before.hops.iter().any(|hop| hop.family == 5) {
                    let conflict = fold(&after, true).unwrap_err().to_string();
                    assert_eq!(conflict, fold(&before, true).unwrap_err().to_string());
                    assert_eq!(conflict, "the cables of term 1 run 1 are given the modes (\"slow\", Some(100)) and (\"fast\", Some(200)) by their legs");
                }
            }
        }
        assert_eq!(omitted, 3);
    }

    #[test]
    fn singleton_cable_paths_reuse_their_first_owner_without_rebuilding_affine_keys() {
        const PLACEMENTS: i64 = 512;
        let term = TermKey(1);
        let cable_type = TermKey(2);
        let path = |at: i64| [0, 4, at, 2, 9, at % 13];
        let mut families = Vec::new();
        for copies in [false, true] {
            for at in (0..PLACEMENTS).rev() {
                let rank = if copies { 2 } else { 1 };
                let col = |base| AffN {
                    base,
                    coef: vec![0; rank],
                };
                families.push(family(
                    if copies { vec![8, 1] } else { vec![1] },
                    at + i64::from(copies) * PLACEMENTS,
                    path(at).into_iter().map(col).collect(),
                ));
            }
        }
        let before = CANDIDATE_BOXES.with(|c| c.get());
        let runs = measure_owner_solver(&BTreeMap::from([(term, families)])).unwrap();
        assert_eq!(runs[&term].len(), PLACEMENTS as usize);
        for (i, run) in runs[&term].iter().enumerate() {
            let owner = PLACEMENTS - i as i64 - 1;
            assert_eq!(run.ty, cable_type);
            assert_eq!(
                run.cell_path.iter().map(|c| c.base).collect::<Vec<_>>(),
                path(owner)
            );
            assert_eq!(run.link.base, owner);
            assert_eq!(
                run.hops,
                vec![
                    hop_ref(i, 0, vec![0], vec![1], vec![1]),
                    hop_ref(
                        i + PLACEMENTS as usize,
                        0,
                        vec![0, 0],
                        vec![1, 1],
                        vec![1, 1]
                    ),
                ]
            );
        }
        assert_eq!(CANDIDATE_BOXES.with(|c| c.get()) - before, 0);
    }

    #[test]
    fn cable_owners_skip_disjoint_contiguous_intervals_on_one_path_axis() {
        for depth in [1, 3] {
            check_contiguous_interval_owners(depth);
        }
    }

    #[test]
    fn crossing_a_fixed_suffix_skips_unrelated_cable_lines() {
        const ROWS: i64 = 32;
        const SUFFIXES: i64 = 128;
        let mut lines = FixedLineOwners::default();
        for row in 0..ROWS {
            for suffix in 0..SUFFIXES {
                let index = usize::try_from(row * SUFFIXES + suffix).unwrap();
                assert!(lines.insert(&[(5, 7), (row, row), (suffix, suffix)], 0, index));
            }
        }
        let before = AFFINE_OWNER_BOUNDS_TESTS.with(|count| count.get());
        let mut candidates = Vec::new();
        lines.candidates(&[(6, 6), (0, ROWS - 1), (53, 53)], &mut candidates);
        let expected = (0..ROWS)
            .map(|row| usize::try_from(row * SUFFIXES + 53).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(candidates, expected);
        let tested = AFFINE_OWNER_BOUNDS_TESTS.with(|count| count.get()) - before;
        assert!(tested <= 3 * ROWS as usize, "visited {tested} line bounds");
    }

    #[test]
    fn a_deep_affine_cable_box_skips_unrelated_point_suffixes() {
        const ROWS: i64 = 32;
        const PORTS: i64 = 256;
        let mut owners = Owners::default();
        for row in 0..ROWS {
            for port in 0..PORTS {
                owners
                    .points
                    .insert(vec![5, row, 8, port], (row * PORTS + port) as usize);
            }
        }
        let col = |base, step| AffN {
            base,
            coef: vec![step],
        };
        let before = POINT_OWNER_BOUNDS_TESTS.with(|count| count.get());
        let actual = owners
            .candidates(
                &[col(5, 0), col(0, 1), col(8, 0), col(63, 0)],
                &[ROWS as u64],
                false,
            )
            .unwrap();
        let expected = (0..ROWS)
            .map(|row| (row * PORTS + 63) as usize)
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        let inspected = POINT_OWNER_BOUNDS_TESTS.with(|count| count.get()) - before;
        assert!(
            inspected <= 3 * ROWS as usize,
            "inspected {inspected} point bounds"
        );
    }

    #[test]
    fn cable_line_box_seeks_match_the_exhaustive_bounds_oracle() {
        let mut lines = FixedLineOwners::default();
        let mut original = Vec::new();
        for row in [-3, 1, 4] {
            for column in [-2, 0, 3] {
                for (lo, hi) in [(-8, -4), (-2, 3), (5, 9)] {
                    let bounds = [(lo, hi), (row, row), (column, column)];
                    assert!(lines.insert(&bounds, 0, original.len()));
                    original.push(bounds);
                }
            }
        }
        let limits = [i64::MIN, -8, -4, -2, -1, 0, 2, 5, 9, i64::MAX];
        let intervals = limits
            .into_iter()
            .enumerate()
            .flat_map(|(index, lo)| limits[index..].iter().map(move |&hi| (lo, hi)))
            .collect::<Vec<_>>();
        for &depth in &intervals {
            for &row in &intervals {
                for &column in &intervals {
                    let bounds = [depth, row, column];
                    let expected = original
                        .iter()
                        .enumerate()
                        .filter_map(|(owner, candidate)| {
                            bounds
                                .iter()
                                .zip(candidate)
                                .all(|(&(lo, hi), &(first, last))| lo <= last && first <= hi)
                                .then_some(owner)
                        })
                        .collect::<Vec<_>>();
                    let mut actual = Vec::new();
                    lines.candidates(&bounds, &mut actual);
                    assert_eq!(actual, expected, "query {bounds:?}");
                }
            }
        }
    }

    #[test]
    fn a_contained_cable_line_appends_the_original_hop_box_without_an_affine_join() {
        let term = TermKey(20);
        let fixed = |base, rank| AffN {
            base,
            coef: vec![0; rank],
        };
        let owner = vec![
            fixed(0, 1),
            fixed(0, 1),
            fixed(4, 1),
            AffN {
                base: 3,
                coef: vec![-1],
            },
        ];
        let query = vec![
            fixed(0, 2),
            fixed(0, 2),
            fixed(4, 2),
            AffN {
                base: 1,
                coef: vec![0, 1],
            },
        ];
        let input = vec![
            family(vec![4], 7, owner.clone()),
            family(vec![2, 3], 9, query),
        ];
        let before = CANDIDATE_BOXES.with(|count| count.get());
        let runs = measure_owner_solver(&BTreeMap::from([(term, input)])).unwrap();
        assert_eq!(
            runs[&term],
            [CableRun {
                ty: TermKey(2),
                cell_path: owner,
                dim: vec![4],
                link: fixed(7, 1),
                hops: vec![
                    hop_ref(0, 0, vec![0], vec![1], vec![4]),
                    hop_ref(1, 0, vec![0, 0], vec![1, 1], vec![1, 3]),
                ],
            }]
        );
        assert_eq!(CANDIDATE_BOXES.with(|count| count.get()) - before, 0);
    }

    #[test]
    fn a_strided_cable_line_reuses_only_a_compatible_owner() {
        let term = TermKey(20);
        let col = |base, step| AffN {
            base,
            coef: vec![step],
        };
        let path = |base, step| vec![col(5, 0), col(base, step), col(8, 0)];
        let owner = family(vec![6], 11, path(21, -4));
        let covered = family(vec![3], 12, path(5, 8));
        let other_phase = family(vec![3], 13, path(3, 4));

        let before = CANDIDATE_BOXES.with(|count| count.get());
        let runs = measure_owner_solver(&BTreeMap::from([(
            term,
            vec![owner.clone(), covered.clone()],
        )]))
        .unwrap();
        assert_eq!(CANDIDATE_BOXES.with(|count| count.get()) - before, 0);
        assert_eq!(runs[&term].len(), 1);
        assert_eq!(runs[&term][0].link.base, 11);
        assert_eq!(
            runs[&term][0].hops,
            [
                hop_ref(0, 0, vec![0], vec![1], vec![6]),
                hop_ref(1, 0, vec![0], vec![1], vec![3]),
            ]
        );

        let runs =
            cable_cell_runs(&BTreeMap::from([(term, vec![owner, covered, other_phase])])).unwrap();
        assert_eq!(runs[&term].len(), 2);
        assert_eq!(runs[&term][1].cell_path, path(3, 4));
        assert_eq!(runs[&term][1].link.base, 13);
        assert_eq!(
            runs[&term][1].hops,
            [hop_ref(2, 0, vec![0], vec![1], vec![3])]
        );
    }

    fn check_contiguous_interval_owners(depth: usize) {
        let term = TermKey(17);
        let ty = TermKey(2);
        let path = |base, step| {
            let axis = AffN {
                base,
                coef: vec![step],
            };
            if depth == 1 {
                vec![axis]
            } else {
                let fixed = |base| AffN {
                    base,
                    coef: vec![0],
                };
                vec![fixed(1), axis, fixed(12)]
            }
        };
        let hop = |family, origin, count| hop_ref(family, 0, vec![origin], vec![1], vec![count]);
        let run = |base, step, count, link, hops| CableRun {
            ty,
            cell_path: path(base, step),
            dim: vec![count],
            link: AffN {
                base: link,
                coef: vec![0],
            },
            hops,
        };
        // Both the shallow 200 MW owners and the reduced 2 GW panel owners
        // have one varying cell coordinate. Reverse half the slopes and
        // register the intervals in descending placement order.
        let mut families = Vec::new();
        let mut expected = Vec::new();
        for n in (0..128).rev() {
            let (base, step, count) = if n % 2 == 0 {
                (12 * n, 1, 2)
            } else {
                (12 * n + 8, -1, 9)
            };
            let at = families.len();
            families.push(family(vec![count], n, path(base, step)));
            expected.push(run(base, step, count, n, vec![hop(at, 0, count)]));
        }
        families.push(family(vec![3], 800, path(2000, 2)));
        families.push(family(vec![3], 801, path(2001, 1)));
        families.push(family(vec![13], 802, path(1, 1)));
        expected[126].hops.push(hop(130, 11, 2));
        expected[127].hops.push(hop(130, 0, 1));
        expected.extend([
            run(2000, 2, 3, 800, vec![hop(128, 0, 3), hop(129, 1, 1)]),
            run(2001, 1, 1, 801, vec![hop(129, 0, 1)]),
            run(2003, 1, 1, 801, vec![hop(129, 2, 1)]),
            run(2, 1, 10, 802, vec![hop(130, 1, 10)]),
        ]);
        let before = AFFINE_OWNER_BOUNDS_TESTS.with(|c| c.get());
        let actual = measure_owner_solver(&BTreeMap::from([(term, families)])).unwrap();
        assert_eq!(actual[&term], expected);
        let tested = AFFINE_OWNER_BOUNDS_TESTS.with(|c| c.get()) - before;
        assert!(
            tested <= 140,
            "{tested} bounds visits for disjoint intervals at depth {depth}"
        );
    }

    #[test]
    fn cable_cells_find_owners_along_a_different_path_axis() {
        let const_col = |base| AffN {
            base,
            coef: vec![0],
        };
        let grow = |base| AffN {
            base,
            coef: vec![1],
        };
        let term = TermKey(5);
        let paths = [
            vec![const_col(1), grow(20), const_col(13)],
            vec![const_col(1), grow(20), const_col(12)],
            vec![const_col(0), grow(20), const_col(12)],
            vec![const_col(1), const_col(21), grow(11)],
        ];
        let families = paths
            .iter()
            .enumerate()
            .map(|(i, path)| family(vec![3], i as i64, path.clone()))
            .collect();
        let runs = cable_cell_runs(&BTreeMap::from([(term, families)])).unwrap();
        let hop = |family, origin, dim| hop_ref(family, 0, vec![origin], vec![1], vec![dim]);
        assert_eq!(
            runs[&term],
            [
                CableRun {
                    ty: TermKey(2),
                    cell_path: paths[0].clone(),
                    dim: vec![3],
                    link: const_col(0),
                    hops: vec![hop(0, 0, 3), hop(3, 2, 1)]
                },
                CableRun {
                    ty: TermKey(2),
                    cell_path: paths[1].clone(),
                    dim: vec![3],
                    link: const_col(1),
                    hops: vec![hop(1, 0, 3), hop(3, 1, 1)]
                },
                CableRun {
                    ty: TermKey(2),
                    cell_path: paths[2].clone(),
                    dim: vec![3],
                    link: const_col(2),
                    hops: vec![hop(2, 0, 3)]
                },
                CableRun {
                    ty: TermKey(2),
                    cell_path: paths[3].clone(),
                    dim: vec![1],
                    link: const_col(3),
                    hops: vec![hop(3, 0, 1)]
                },
            ]
        );
    }

    #[test]
    fn affine_owner_lookup_uses_fixed_suffixes_after_a_varying_coordinate() {
        let term = TermKey(1);
        let ty = TermKey(2);
        let path = |suffix, start| {
            vec![
                AffN {
                    base: 0,
                    coef: vec![0],
                },
                AffN {
                    base: start,
                    coef: vec![2],
                },
                AffN {
                    base: suffix,
                    coef: vec![0],
                },
            ]
        };
        let hop = |family, origin, count| hop_ref(family, 0, vec![origin], vec![1], vec![count]);
        let run = |suffix, start, count, link, hops| CableRun {
            ty,
            cell_path: path(suffix, start),
            dim: vec![count],
            link: AffN {
                base: link,
                coef: vec![0],
            },
            hops,
        };
        let mut families = Vec::new();
        let mut expected = Vec::new();
        for suffix in (0..256).rev() {
            let index = families.len();
            families.push(family(vec![3], suffix, path(suffix, 10)));
            expected.push(run(suffix, 10, 3, suffix, vec![hop(index, 0, 3)]));
        }
        families.push(family(vec![3], 800, path(0, 12)));
        expected[255].hops.push(hop(256, 0, 2));
        expected.push(run(0, 16, 1, 800, vec![hop(256, 2, 1)]));

        let mut varying_suffix = path(700, 20);
        varying_suffix[2].coef[0] = 1;
        families.push(family(vec![3], 900, varying_suffix.clone()));
        families.push(family(vec![3], 901, path(702, 22)));
        expected.push(CableRun {
            cell_path: varying_suffix,
            ..run(700, 20, 3, 900, vec![hop(257, 0, 3), hop(258, 1, 1)])
        });
        expected.push(run(702, 22, 1, 901, vec![hop(258, 0, 1)]));
        expected.push(run(702, 26, 1, 901, vec![hop(258, 2, 1)]));

        let before = AFFINE_OWNER_BOUNDS_TESTS.with(|c| c.get());
        let actual = measure_owner_solver(&BTreeMap::from([(term, families)])).unwrap();
        assert_eq!(actual[&term], expected);
        let tested = AFFINE_OWNER_BOUNDS_TESTS.with(|c| c.get()) - before;
        assert!(
            tested <= 512,
            "{tested} owner scans for 256 unrelated suffixes"
        );

        let mut owners = Owners::default();
        for (index, run) in actual[&term].iter().enumerate() {
            owners.record(run, index).unwrap();
        }
        let mut query = path(0, 10);
        query[2].coef[0] = 1;
        assert_eq!(
            owners.candidates(&query, &[3], false).unwrap(),
            [253, 254, 255]
        );
    }

    #[test]
    fn affine_cable_joins_do_not_scan_other_fixed_prefixes() {
        let term = TermKey(1);
        let ty = TermKey(2);
        let path = |prefix, suffix, step| {
            vec![
                AffN {
                    base: 0,
                    coef: vec![0],
                },
                AffN {
                    base: prefix,
                    coef: vec![0],
                },
                AffN {
                    base: suffix,
                    coef: vec![step],
                },
            ]
        };
        let hop = |family, origin, count| hop_ref(family, 0, vec![origin], vec![1], vec![count]);
        let run = |prefix, suffix, count, link, hops| CableRun {
            ty,
            cell_path: path(prefix, suffix, 2),
            dim: vec![count],
            link: AffN {
                base: link,
                coef: vec![0],
            },
            hops,
        };
        let mut families = Vec::new();
        let mut expected = Vec::new();
        for prefix in (0..256).rev() {
            let index = families.len();
            families.push(family(vec![3], prefix, path(prefix, 10, 2)));
            expected.push(run(prefix, 10, 3, prefix, vec![hop(index, 0, 3)]));
        }
        families.push(family(vec![3], 800, path(0, 12, 2)));
        expected[255].hops.push(hop(256, 0, 2));
        expected.push(run(0, 16, 1, 800, vec![hop(256, 2, 1)]));

        let before = AFFINE_OWNER_BOUNDS_TESTS.with(|c| c.get());
        let actual = measure_owner_solver(&BTreeMap::from([(term, families)])).unwrap();
        assert_eq!(actual[&term], expected);
        assert_eq!(AFFINE_OWNER_BOUNDS_TESTS.with(|c| c.get()) - before, 1);
    }

    #[test]
    fn affine_cable_joins_skip_unrelated_point_prefixes() {
        let term = TermKey(1);
        let ty = TermKey(2);
        let path = |prefix, suffix, step| {
            vec![
                AffN {
                    base: prefix,
                    coef: vec![0],
                },
                AffN {
                    base: suffix,
                    coef: vec![step],
                },
            ]
        };
        let hop = |family, origin, count| hop_ref(family, 0, vec![origin], vec![1], vec![count]);
        let run = |prefix, suffix, step, count, link, hops| CableRun {
            ty,
            cell_path: path(prefix, suffix, step),
            dim: vec![count],
            link: AffN {
                base: link,
                coef: vec![0],
            },
            hops,
        };
        let mut families = Vec::new();
        let mut expected = Vec::new();
        for prefix in (8..=263).rev() {
            let index = families.len();
            families.push(family(vec![1], prefix, path(prefix, 14, 0)));
            expected.push(run(prefix, 14, 0, 1, prefix, vec![hop(index, 0, 1)]));
        }
        let point = families.len();
        families.push(family(vec![1], 300, path(7, 14, 0)));
        families.push(family(vec![3], 100, path(7, 10, 1)));
        families.push(family(vec![5], 400, path(7, 11, 1)));
        expected.extend([
            run(
                7,
                14,
                0,
                1,
                300,
                vec![hop(point, 0, 1), hop(point + 2, 3, 1)],
            ),
            run(
                7,
                10,
                1,
                3,
                100,
                vec![hop(point + 1, 0, 3), hop(point + 2, 0, 2)],
            ),
            run(7, 13, 1, 1, 400, vec![hop(point + 2, 2, 1)]),
            run(7, 15, 1, 1, 400, vec![hop(point + 2, 4, 1)]),
        ]);
        let before = CANDIDATE_BOXES.with(|count| count.get());
        let actual = measure_owner_solver(&BTreeMap::from([(term, families)])).unwrap();
        assert_eq!(actual[&term], expected);
        assert_eq!(CANDIDATE_BOXES.with(|count| count.get()) - before, 2);
    }

    #[test]
    fn bounded_owners_keep_insertion_order_with_a_varying_prefix() {
        let col = |base, step| AffN {
            base,
            coef: vec![step],
        };
        let mut owners = Owners::default();
        for (i, (prefix, suffix, count)) in [
            ((8, 0), (99, 0), 1), // lexically in range, but disjoint on the suffix
            ((8, 0), (4, 1), 3),
            ((9, 0), (5, 0), 1),
            ((7, 0), (5, 0), 1),
            ((7, 1), (99, 0), 3), // an unrelated affine owner
        ]
        .into_iter()
        .enumerate()
        {
            owners
                .record(
                    &CableRun {
                        ty: TermKey(2),
                        cell_path: vec![col(prefix.0, prefix.1), col(suffix.0, suffix.1)],
                        dim: vec![count],
                        link: col(0, 0),
                        hops: Vec::new(),
                    },
                    i,
                )
                .unwrap();
        }
        assert_eq!(
            owners
                .candidates(&[col(7, 1), col(5, 0)], &[3], false)
                .unwrap(),
            [1, 2, 3]
        );
    }

    #[test]
    fn a_reversed_cable_line_crosses_point_owners_without_the_affine_solver() {
        let term = TermKey(1);
        let path = |base, step| {
            vec![
                AffN {
                    base: 0,
                    coef: vec![0, 0],
                },
                AffN {
                    base: 4,
                    coef: vec![0, 0],
                },
                AffN {
                    base,
                    coef: vec![0, step],
                },
            ]
        };
        let mut families = vec![
            family(vec![1, 1], 100, path(3, 17)),
            family(vec![1, 1], 200, path(7, 19)),
            family(vec![5, 6], 300, path(7, -1)),
        ];
        families[2].link.coef[1] = 1;
        let here = BTreeMap::from([(term, families)]);
        let before = CANDIDATE_BOXES.with(|count| count.get());
        let rows = measure_owner_solver(&here).unwrap();
        let hop =
            |family, origin, size| hop_ref(family, 0, vec![0, origin], vec![1, 1], vec![1, size]);
        let expected = [
            (
                path(3, 17),
                100,
                0,
                vec![1, 1],
                vec![hop(0, 0, 1), hop(2, 4, 1)],
            ),
            (
                path(7, 19),
                200,
                0,
                vec![1, 1],
                vec![hop(1, 0, 1), hop(2, 0, 1)],
            ),
            (path(6, -1), 301, 1, vec![1, 3], vec![hop(2, 1, 3)]),
            (path(2, -1), 305, 1, vec![1, 1], vec![hop(2, 5, 1)]),
        ];
        assert_eq!(
            rows[&term],
            expected.map(|(cell_path, base, step, dim, hops)| CableRun {
                ty: TermKey(2),
                cell_path,
                dim,
                link: AffN {
                    base,
                    coef: vec![0, step]
                },
                hops,
            })
        );
        assert_eq!(CANDIDATE_BOXES.with(|count| count.get()) - before, 0);
    }

    #[test]
    fn point_and_affine_owners_preserve_every_crossing_and_their_order() {
        let term = TermKey(1);
        let path = |base, step| {
            vec![
                AffN {
                    base: 7,
                    coef: vec![0],
                },
                AffN {
                    base,
                    coef: vec![step],
                },
            ]
        };
        let families = vec![
            family(vec![3], 100, path(10, 1)),
            family(vec![1], 200, path(12, 11)),
            family(vec![1], 300, path(14, 13)),
            family(vec![5], 400, path(11, 1)),
        ];
        let by_term = BTreeMap::from([(term, families)]);
        let runs = cable_cell_runs(&by_term).unwrap();
        let runs = &runs[&term];
        assert_eq!(runs.len(), 4);
        let mut owners = Vec::new();
        for run in runs {
            let mut crossings = BTreeMap::<i64, Vec<usize>>::new();
            for hop in &run.hops {
                let extent = hop.coordinates();
                for rank in 0..extent.count[0] {
                    let at = extent.origin[0] + rank * extent.stride[0];
                    let cable = &by_term[&term][hop.family].hops[hop.hop];
                    let coord = cable.cell_path[1].at(&[at]).unwrap();
                    crossings.entry(coord).or_default().push(hop.family);
                }
            }
            for at in 0..run.dim[0] {
                let coord = run.cell_path[1].at(&[at]).unwrap();
                owners.push((coord, run.link.base, crossings.remove(&coord).unwrap()));
            }
            assert!(crossings.is_empty());
        }
        assert_eq!(
            owners,
            [
                (10, 100, vec![0]),
                (11, 100, vec![0, 3]),
                (12, 100, vec![0, 1, 3]),
                (14, 300, vec![2, 3]),
                (13, 400, vec![3]),
                (15, 400, vec![3]),
            ]
        );
    }

    #[test]
    fn fixed_paths_probe_the_same_affine_owners_including_stride_gaps() {
        let constant = |base| AffN {
            base,
            coef: vec![0],
        };
        let mut owners = Owners::default();
        owners
            .record(
                &CableRun {
                    ty: TermKey(2),
                    cell_path: vec![
                        constant(7),
                        AffN {
                            base: 14,
                            coef: vec![-2],
                        },
                    ],
                    dim: vec![3],
                    link: constant(1),
                    hops: Vec::new(),
                },
                13,
            )
            .unwrap();
        for (path, expected) in [
            ([7, 12], vec![13]),
            ([7, 11], vec![13]),
            ([7, 15], Vec::new()),
            ([8, 12], Vec::new()),
        ] {
            assert_eq!(owners.point_candidates(&path), expected);
            let affine = path.map(constant);
            assert_eq!(owners.candidates(&affine, &[1], true).unwrap(), expected);
        }
    }

    #[test]
    fn local_fixed_owners_keep_source_geometry_and_general_incidence_order() {
        let paths = [(-11, 42), (17, 69)];
        let families = paths.map(|(base, key)| {
            family(
                vec![1],
                key,
                vec![AffN {
                    base,
                    coef: vec![0],
                }],
            )
        });
        let get = |index| ClosedRoute::Affine(&families[index]);
        let mut owners = OwnerRuns::new(true);
        owners.push_fixed(true, 0, 0, || {
            panic!("a local point already owns its source")
        });
        owners.push_fixed(false, 1, 0, || hop_ref(1, 0, vec![0], vec![1], vec![1]));
        assert_eq!(owners.len(), 2);
        assert_eq!(owners.stored.len(), 1);
        for (ordinal, (base, key)) in paths.into_iter().enumerate() {
            let view = owners.view(ordinal, get);
            assert_eq!(view.base(0), base);
            assert_eq!(view.link_base(), key);
            assert_eq!(view.hops().count(), ordinal);
        }
        owners.push_hop(0, get, &BTreeSet::new(), || {
            panic!("local incidence was already proved")
        });
        owners.push_hop(1, get, &BTreeSet::new(), || {
            hop_ref(0, 0, vec![0], vec![1], vec![1])
        });
        assert_eq!(
            owners
                .view(1, get)
                .hops()
                .map(|hop| hop.family)
                .collect::<Vec<_>>(),
            [1, 0]
        );
        if let Ok(wide_family) = usize::try_from(u64::from(u32::MAX) + 1) {
            assert!(OwnerSlot::fixed(wide_family, 0).is_none());
        }
    }
}
