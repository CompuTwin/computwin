//! Panel endpoint resolution, frontier matching, and remainder reparameterization.
use super::*;

/// Resolve the `^port` ends of the families that left a child cell through the exit runs of
/// the term: a family keeps only the items an exit resolves.
#[cfg(test)]
pub(super) fn resolve(
    cx: &mut Cx,
    term: TermKey,
    fams: Vec<Fam>,
    exits: &[ExitRun],
) -> Result<Vec<Fam>> {
    let exits = exit_map::ExitMap::Original(exits.to_vec());
    let mut first = Vec::new();
    resolve_side(cx, term, fams, &exits, 0, false, |row| {
        first.push(row.into_family())
    })?;
    let mut second = Vec::new();
    resolve_side(cx, term, first, &exits, 1, false, |row| {
        second.push(row.into_family())
    })?;
    Ok(second)
}

pub(super) fn resolve_for_panels(
    cx: &mut Cx,
    term: TermKey,
    fams: Vec<Fam>,
    exits: &exit_map::ExitMap,
    bundle_routes: bool,
) -> Result<OrderedRoutes> {
    let mut resolved = OrderedRoutes::default();
    if bundle_routes {
        let mut items = Vec::new();
        if fams
            .iter()
            .all(|f| f.e[1].kind != Kind::Port || f.e[1].cell.is_none())
        {
            resolve_side(cx, term, fams, exits, 0, false, |row| {
                items.push(row.into_family())
            })?;
        } else {
            let mut first = Vec::new();
            resolve_side(cx, term, fams, exits, 0, false, |row| {
                first.push(row.into_family())
            })?;
            let first = bundle::bundle_families(first);
            resolve_side(cx, term, first, exits, 1, false, |row| {
                items.push(row.into_family())
            })?;
        }
        for fam in bundle::bundle_families(items) {
            resolved.push(fam);
        }
        return Ok(resolved);
    }
    // Resolving endpoint zero only projects endpoint one's existing clause.
    // It cannot introduce a new exposed port or attach a parent cell there.
    if fams
        .iter()
        .all(|f| f.e[1].kind != Kind::Port || f.e[1].cell.is_none())
    {
        resolve_side(cx, term, fams, exits, 0, true, |row| {
            resolved.push_resolved(row)
        })?;
    } else {
        let mut first = Vec::new();
        resolve_side(cx, term, fams, exits, 0, false, |row| {
            first.push(row.into_family())
        })?;
        resolve_side(cx, term, first, exits, 1, true, |row| {
            resolved.push_resolved(row)
        })?;
    }
    Ok(resolved)
}

pub(super) fn resolve_side(
    cx: &mut Cx,
    term: TermKey,
    mut fams: Vec<Fam>,
    exits: &exit_map::ExitMap,
    s: usize,
    compact: bool,
    mut emit: impl FnMut(ResolvedRow),
) -> Result<()> {
    let mut ports: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (x, f) in fams.iter().enumerate() {
        if f.e[s].kind == Kind::Port && f.e[s].cell.is_some() {
            ports.entry(f.e[s].port.clone()).or_default().push(x);
        }
    }
    let mut gone = vec![false; fams.len()];
    for (port, idxs) in ports {
        let xs = exits.for_port(&port);
        let kf: Vec<FamilyN> = idxs
            .iter()
            .map(|x| {
                let f = &fams[*x];
                f.family(vec![f.e[s].cell.clone().unwrap(), f.e[s].pin.clone()])
            })
            .collect();
        let kx: Vec<FamilyN> = xs.iter().map(|row| row.key()).collect::<Result<_>>()?;
        for x in &idxs {
            gone[*x] = true;
        }
        // Fuse natural-order runs first, including those spanning several exit rows.
        // Route each finished run by its first exit so remaining interleaved
        // families can still combine with their exit's neighbors.
        let mut in_order = coalesce::FamilyRuns::default();
        let mut by_exit: Vec<_> = (0..xs.len())
            .map(|_| open_routes::ExitRoutes::default())
            .collect();
        try_for_each_join_n_with_singletons(&kf, &kx, |a, b, joined| -> Result<()> {
            let g = resolve_join(&fams[idxs[a]], xs[b], s, joined)?;
            for family in cx.tag(term, g, s)? {
                if let Some((family, exit)) = in_order.push_streaming(family, b) {
                    by_exit[exit].push(family, compact);
                }
            }
            Ok(())
        })?;
        for (family, exit) in in_order.finish_tagged() {
            by_exit[exit].push(family, compact);
        }
        let mut resolved = coalesce::FamilyRuns::default();
        for exit in by_exit {
            for family in exit.finish() {
                if let Some((family, ())) = resolved.push_streaming(family, ()) {
                    emit(family);
                }
            }
        }
        for family in resolved.finish() {
            emit(family);
        }
    }
    for (x, f) in fams.drain(..).enumerate() {
        if !gone[x] {
            emit(ResolvedRow::Family(f));
        }
    }
    Ok(())
}

pub(super) fn resolve_join(
    family: &Fam,
    exit: exit_map::ExitView<'_>,
    side: usize,
    joined: IntersectionN<'_>,
) -> Result<Fam> {
    let place =
        |dim, mine: &dyn Fn(&AffN) -> Result<AffN>, theirs: &dyn Fn(&AffN) -> Result<AffN>| {
            let retained = family.e[1 - side].map(mine)?;
            let resolved = exit.map_end(theirs)?;
            let e = if side == 0 {
                [resolved, retained]
            } else {
                [retained, resolved]
            };
            Ok(Fam {
                dim,
                e,
                hops: family
                    .hops
                    .iter()
                    .map(|hop| hop.map(mine))
                    .collect::<Result<_>>()?,
            })
        };
    let resolve_affine = |m: &MatchD| {
        let (dim, axes) = reparam(m)?;
        let (left, right) = axes.split_at(family.dim.len());
        place(dim, &|column| comp(column, left), &|column| {
            comp(column, right)
        })
    };
    match joined {
        IntersectionN::Singleton { left, right } => {
            // The old singleton matrix has one size-one output axis and only
            // constant slot indices. Project the retained columns directly.
            for &slot in left.iter().chain(right) {
                narrow(i128::from(slot))?;
            }
            let at = |column: &AffN, slots: &[u64]| {
                let base = column.coef.iter().zip(slots).try_fold(
                    i128::from(column.base),
                    |base, (&step, &slot)| {
                        base.checked_add(i128::from(step) * i128::from(slot))
                            .context("affine overflow")
                    },
                )?;
                Ok(konst(narrow(base)?, 1))
            };
            paths::axes(1);
            place(vec![1], &|column| at(column, left), &|column| {
                at(column, right)
            })
        }
        IntersectionN::Affine(m) => resolve_affine(&m),
        IntersectionN::SharedAffine(m) => resolve_affine(&m),
    }
}

/// Keep exactly one orientation of each two-way panel continuation. A source slot is kept
/// when its mapped pin is greater than its own pin. The restriction of an affine segment is
/// another segment and costs one calculation regardless of its length.
pub(super) fn forward_panel_table(table: &[Seg]) -> Result<Vec<Seg>> {
    let mut forward = Vec::new();
    for s in table {
        let delta = s.base as i128 - s.lo as i128;
        let slope = s.step as i128 - 1;
        let n = s.n as i128;
        let (lo, hi) = match slope.cmp(&0) {
            std::cmp::Ordering::Greater => ((-delta).div_euclid(slope) + 1, n),
            std::cmp::Ordering::Less => (0, (delta - 1).div_euclid(-slope) + 1),
            std::cmp::Ordering::Equal if delta > 0 => (0, n),
            std::cmp::Ordering::Equal => continue,
        };
        let (lo, hi) = (lo.max(0), hi.min(n));
        if lo < hi {
            forward.push(Seg {
                lo: narrow(s.lo as i128 + lo)?,
                n: u64::try_from(hi - lo)?,
                base: narrow(s.base as i128 + s.step as i128 * lo)?,
                step: s.step,
            });
        }
    }
    Ok(forward)
}

pub(super) type PanelEnd = (usize, usize);
pub(super) fn changed_end(changed: &[bool], end: PanelEnd) -> bool {
    changed.get(end.0).copied().unwrap_or(true)
}

#[derive(Clone)]
pub(super) enum PanelIntersection {
    Slot { axis: usize, index: u64 },
    PackedSlots { axes: u64, values: u64 },
    Slots(Box<[u64]>),
    Range(Arc<MatchD>),
}

impl PanelIntersection {
    pub(super) fn new(hit: IntersectionN<'_>) -> Self {
        match hit {
            IntersectionN::Singleton { left, right } => {
                let slots = left.iter().chain(right).copied();
                Self::inline_slots(slots.clone()).unwrap_or_else(|| Self::Slots(slots.collect()))
            }
            IntersectionN::Affine(m) if m.count.iter().all(|&n| n == 1) => {
                Self::inline_slots(m.start.iter().copied())
                    .unwrap_or_else(|| Self::Slots(m.start.into_boxed_slice()))
            }
            IntersectionN::Affine(m) => Self::Range(Arc::new(m)),
            IntersectionN::SharedAffine(m) if m.count.iter().all(|&n| n == 1) => {
                Self::inline_slots(m.start.iter().copied())
                    .unwrap_or_else(|| Self::Slots(m.start.as_slice().into()))
            }
            IntersectionN::SharedAffine(m) => Self::Range(m),
        }
    }

    pub(super) fn inline_slots(slots: impl Iterator<Item = u64> + Clone) -> Option<Self> {
        if let Some(single) = Self::single_slot(slots.clone()) {
            return Some(single);
        }
        // The axis mask determines the width and position of each nonzero
        // coordinate. Keep the complete tuple when it needs more than a word.
        let (mut axes, mut bits) = (0u64, 0u32);
        for (axis, value) in slots.clone().enumerate().filter(|&(_, value)| value != 0) {
            axes |= 1u64.checked_shl(u32::try_from(axis).ok()?)?;
            bits = bits.max(u64::BITS - value.leading_zeros());
        }
        let width = u64::BITS / axes.count_ones();
        if bits > width {
            return None;
        }
        let values = slots
            .filter(|&value| value != 0)
            .zip(0..)
            .fold(0, |word, (value, index)| word | value << (index * width));
        Some(Self::PackedSlots { axes, values })
    }

    pub(super) fn single_slot(slots: impl Iterator<Item = u64>) -> Option<Self> {
        let mut slots = slots.enumerate().filter(|&(_, index)| index != 0);
        let (axis, index) = slots.next().unwrap_or_default();
        slots.next().is_none().then_some(Self::Slot { axis, index })
    }

    pub(super) fn slot(&self, at: usize) -> Option<u64> {
        match self {
            Self::Slot { axis, index } => Some(if at == *axis { *index } else { 0 }),
            Self::PackedSlots { axes, values } => {
                if at >= u64::BITS as usize || axes & (1 << at) == 0 {
                    return Some(0);
                }
                let width = u64::BITS / axes.count_ones();
                let index = (axes & ((1 << at) - 1)).count_ones();
                Some(values >> (index * width) & ((1 << width) - 1))
            }
            Self::Slots(slots) => slots.get(at).copied(),
            Self::Range(_) => None,
        }
    }

    pub(super) fn axes(&self, rank: usize) -> Result<(Vec<u64>, Vec<AffN>)> {
        match self {
            Self::Range(m) => reparam(m),
            Self::Slot { .. } | Self::PackedSlots { .. } | Self::Slots(_) => {
                let axes = (0..rank)
                    .map(|at| Ok(konst(narrow(i128::from(self.slot(at).unwrap()))?, 1)))
                    .collect::<Result<_>>()?;
                paths::axes(1);
                Ok((vec![1], axes))
            }
        }
    }
}

pub(super) fn point_family(family: &Fam) -> bool {
    family.dim.iter().all(|&n| n == 1)
}

/// A single intersection consumes one mixed-radix slot from each family.
/// A whole singleton needs no box claim.
pub(super) fn panel_box_slots(
    group: &[PanelPair],
    inputs: &OrderedRoutes,
) -> Option<[Option<u128>; 2]> {
    let [pair] = group else {
        return None;
    };
    let [(fa, _), (fb, _)] = pair.ends();
    if fa == fb {
        return None;
    }
    let intersection = pair.intersection()?;
    let (a, b) = (inputs.get(fa)?, inputs.get(fb)?);
    intersection.slot(0)?;
    let claim = |family: RouteRef<'_>, offset| {
        if family.is_point() {
            return Some(None);
        }
        let (mut ordinal, mut stride) = (0, 1u128);
        for (axis, &extent) in family.dim().iter().enumerate() {
            let index = intersection.slot(offset + axis)?;
            if index >= extent {
                return None;
            }
            let next_stride = stride.checked_mul(u128::from(extent))?;
            ordinal += stride * u128::from(index);
            stride = next_stride;
        }
        Some(Some(ordinal))
    };
    Some([claim(a, 0)?, claim(b, a.dim().len())?])
}

/// Record touched words only, so distant claims do not allocate their intervening slots.
#[derive(Default)]
pub(super) struct ClaimedPanelSlots {
    pub(super) words: BTreeMap<u128, u128>,
    pub(super) len: usize,
}

impl ClaimedPanelSlots {
    const WORD_BITS: u128 = u128::BITS as u128;

    pub(super) fn contains(&self, ordinal: u128) -> bool {
        self.words
            .get(&(ordinal / Self::WORD_BITS))
            .is_some_and(|word| word & (1 << (ordinal % Self::WORD_BITS)) != 0)
    }

    pub(super) fn insert(&mut self, ordinal: u128) {
        let bit = 1 << (ordinal % Self::WORD_BITS);
        let word = self.words.entry(ordinal / Self::WORD_BITS).or_default();
        self.len += usize::from(*word & bit == 0);
        *word |= bit;
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = u128> + '_ {
        self.words.iter().flat_map(|(&index, &bits)| {
            let base = index * Self::WORD_BITS;
            let mut bits = bits;
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let slot = base + u128::from(bits.trailing_zeros());
                bits &= bits - 1;
                Some(slot)
            })
        })
    }
}

#[cfg(test)]
impl FromIterator<u128> for ClaimedPanelSlots {
    fn from_iter<T: IntoIterator<Item = u128>>(slots: T) -> Self {
        let mut claimed = Self::default();
        for slot in slots {
            claimed.insert(slot);
        }
        claimed
    }
}

/// Infer a product of arithmetic progressions from distinct claimed slots.
/// Every slot lies in the inferred lattice, so equal cardinality proves coverage.
pub(super) fn claimed_panel_lattice(
    dimensions: &[u64],
    strides: &[u128],
    claimed: &ClaimedPanelSlots,
) -> Option<StridedBox> {
    let mut slots = claimed.iter();
    let first = slots.next()?;
    let digits = |slot: u128| {
        dimensions
            .iter()
            .zip(strides)
            .map(move |(&extent, &stride)| (slot / stride % u128::from(extent)) as u64)
    };
    let mut origin: Vec<_> = digits(first).collect();
    let mut upper = origin.clone();
    let mut stride = vec![0; dimensions.len()];
    for slot in slots {
        for (axis, value) in digits(slot).enumerate() {
            if stride[axis] != 1 {
                stride[axis] = projection::gcd(stride[axis], value.abs_diff(origin[axis]));
            }
            origin[axis] = origin[axis].min(value);
            upper[axis] = upper[axis].max(value);
        }
    }
    stride.iter_mut().for_each(|step| *step = (*step).max(1));
    let count: Vec<_> = origin
        .iter()
        .zip(upper)
        .zip(&stride)
        .map(|((&first, last), &step)| (last - first) / step + 1)
        .collect();
    let size: u128 = count.iter().map(|&n| u128::from(n)).product();
    // The strided complement costs at most a prefix and one run per residue
    // on each axis. For very sparse claims, the ordered gaps are cheaper.
    let complement_work: u128 = stride.iter().map(|&step| u128::from(step) + 1).sum();
    (size == claimed.len as u128 && complement_work <= claimed.len as u128).then_some(StridedBox {
        origin,
        stride,
        count,
    })
}

/// Cover gaps in the claimed mixed-radix ordinals with aligned affine boxes.
/// A gap needs only slabs at its ends, even when it contains a large number
/// of untouched strands.
pub(super) fn remaining_panel_box(
    family: &Fam,
    claimed: &ClaimedPanelSlots,
    out: &mut Vec<Fam>,
) -> Result<()> {
    visit_panel_remainder(&family.dim, claimed, |slice| {
        out.push(match slice {
            PanelSlice::Dense(origin, count) => family.sub(origin, count)?,
            PanelSlice::Strided(part) => family.sub_strided(part)?,
        });
        Ok(())
    })
}

pub(super) enum PanelSlice<'a> {
    Dense(&'a [u64], &'a [u64]),
    Strided(&'a StridedBox),
}

/// Preserve the original mixed-radix gap order for every consumer of a donor.
pub(super) fn visit_panel_remainder(
    dim: &[u64],
    claimed: &ClaimedPanelSlots,
    mut visit: impl FnMut(PanelSlice<'_>) -> Result<()>,
) -> Result<()> {
    let mut strides = Vec::with_capacity(dim.len());
    let mut total = 1u128;
    for &extent in dim {
        strides.push(total);
        total = total
            .checked_mul(u128::from(extent))
            .context("panel box is too large")?;
    }
    if claimed.len as u128 == total {
        return Ok(());
    }
    if let Some(lattice) = claimed_panel_lattice(dim, &strides, claimed) {
        for remaining in af(subtract_strided(dim, &lattice))? {
            visit(PanelSlice::Strided(&remaining))?;
        }
        return Ok(());
    }
    let mut start = 0;
    for stop in claimed.iter().chain(std::iter::once(total)) {
        while start < stop {
            let lo: Vec<_> = strides
                .iter()
                .zip(dim)
                .map(|(&stride, &extent)| (start / stride % u128::from(extent)) as u64)
                .collect();
            let (axis, count) = strides
                .iter()
                .enumerate()
                .rev()
                .filter(|&(_, &stride)| start % stride == 0)
                .find_map(|(axis, &stride)| {
                    let count = ((stop - start) / stride).min(u128::from(dim[axis] - lo[axis]));
                    (count > 0).then_some((axis, count as u64))
                })
                .expect("the unit stride always fits a nonempty gap");
            let mut size = vec![1; dim.len()];
            size[..axis].copy_from_slice(&dim[..axis]);
            size[axis] = count;
            visit(PanelSlice::Dense(&lo, &size))?;
            start += strides[axis] * u128::from(count);
        }
        start = stop.saturating_add(1);
    }
    Ok(())
}

pub(super) fn table_value(key: i64, table: &[Seg]) -> Result<Option<i64>> {
    let index = table.partition_point(|seg| seg.end() <= i128::from(key));
    let Some(seg) = table.get(index).filter(|seg| seg.lo <= key) else {
        return Ok(None);
    };
    Ok(Some(narrow(
        i128::from(seg.base) + i128::from(seg.step) * (i128::from(key) - i128::from(seg.lo)),
    )?))
}

/// All these ends are singleton families at one exact placement. A panel joins
/// them by its continuation pin alone, so there are no affine boxes to solve.
pub(super) fn point_panel_pairs(
    fams: &(impl PanelSource + ?Sized),
    ends: &mut [PanelEnd],
    changed: &[bool],
    table: &[Seg],
    pairs: &mut Vec<PanelPair>,
) -> Result<()> {
    let pin = |&(x, s): &PanelEnd| fams.route(x).end(s).pin();
    ends.sort_unstable_by_key(|end| (pin(end), *end));
    for &end in ends.iter() {
        let Some(target) = table_value(pin(&end), table)? else {
            continue;
        };
        let start = ends.partition_point(|e| (pin(e), *e) <= (target, end));
        for &dest in ends[start..].iter().take_while(|e| pin(e) == target) {
            if changed_end(changed, end) || changed_end(changed, dest) {
                pairs.push(PanelPair::new(end, dest, None));
            }
        }
    }
    Ok(())
}

/// An unchanged end needs a changed end at the same placement and an opposite pin.
/// Separate per-column unions give necessary conditions without building affine keys.
pub(super) fn panel_frontier(
    fams: &(impl PanelSource + ?Sized),
    ends: &[PanelEnd],
    changed: &[bool],
    table: &[Seg],
) -> Option<Vec<PanelEnd>> {
    if changed.is_empty() || ends.len() < 32 {
        return None;
    }
    let active = ends.iter().filter(|&&end| changed_end(changed, end));
    let count = active.clone().count();
    // A dense frontier needs the ordinary join and is unlikely to repay the index.
    if count == 0 || count > ends.len() / 2 {
        return None;
    }
    let (x, s) = ends[0];
    let mut frontier: Vec<_> = (0..fams.route(x).end(s).depth())
        .map(|_| Vec::with_capacity(count))
        .collect();
    let mut pins = Vec::with_capacity(count);
    for &(x, s) in active {
        let end = fams.route(x).end(s);
        pins.push(end.pin_bounds().ok()??);
        for (column, intervals) in frontier.iter_mut().enumerate() {
            intervals.push(end.bounds(column).ok()??);
        }
    }
    let pins = panel_pins::PinFrontier::new(pins.into_iter(), table);
    for intervals in &mut frontier {
        intervals.sort_unstable();
        let mut merged = 0;
        for i in 0..intervals.len() {
            let (lo, hi) = intervals[i];
            if merged > 0 && lo <= intervals[merged - 1].1 {
                intervals[merged - 1].1 = intervals[merged - 1].1.max(hi);
            } else {
                intervals[merged] = (lo, hi);
                merged += 1;
            }
        }
        intervals.truncate(merged);
    }
    let can_meet = |end @ (x, s)| {
        if changed_end(changed, end) {
            return true;
        }
        let end = fams.route(x).end(s);
        pins.allows_bounds(end.pin_bounds().ok().flatten(), table)
            && frontier.iter().enumerate().all(|(column, intervals)| {
                let Ok(Some((lo, hi))) = end.bounds(column) else {
                    return true;
                };
                let at = intervals.partition_point(|&(_, end)| end < lo);
                intervals.get(at).is_some_and(|&(start, _)| start <= hi)
            })
    };
    let first = ends.iter().position(|&end| !can_meet(end))?;
    let mut retained = ends[..first].to_vec();
    retained.extend(
        ends[first + 1..]
            .iter()
            .copied()
            .filter(|&end| can_meet(end)),
    );
    Some(retained)
}

pub(super) fn record_panel_pair(
    fams: &(impl PanelSource + ?Sized),
    pairs: &mut Vec<PanelPair>,
    same_end: &mut BTreeSet<PanelEnd>,
    left: PanelEnd,
    right: PanelEnd,
    hit: IntersectionN<'_>,
) -> Result<()> {
    panel_hit(fams, left, right, hit).append(pairs, same_end);
    Ok(())
}

pub(super) enum PanelHit {
    Pair(PanelPair),
    Same(PanelEnd),
}

impl PanelHit {
    pub(super) fn append(self, pairs: &mut Vec<PanelPair>, same_end: &mut BTreeSet<PanelEnd>) {
        match self {
            Self::Pair(pair) => pairs.push(pair),
            Self::Same(end) => {
                same_end.insert(end);
            }
        }
    }
}

pub(super) fn panel_hit(
    fams: &(impl PanelSource + ?Sized),
    left: PanelEnd,
    right: PanelEnd,
    hit: IntersectionN<'_>,
) -> PanelHit {
    if left < right {
        // A single index from a larger family still needs its slice offset.
        let intersection = (!(fams.route(left.0).is_point() && fams.route(right.0).is_point()))
            .then(|| PanelIntersection::new(hit));
        PanelHit::Pair(PanelPair::new(left, right, intersection))
    } else {
        PanelHit::Same(left)
    }
}

/// Match opposite pins among ends that can lie at the same panel placement.
pub(super) fn panel_pairs(
    fams: &(impl PanelSource + ?Sized),
    ends: &[PanelEnd],
    changed: &[bool],
    table: &[Seg],
    pairs: &mut Vec<PanelPair>,
) -> Result<()> {
    let frontier = panel_frontier(fams, ends, changed, table);
    match_panel_ends(
        fams,
        frontier.as_deref().unwrap_or(ends),
        changed,
        table,
        pairs,
    )
}

pub(super) fn match_panel_ends(
    fams: &(impl PanelSource + ?Sized),
    ends: &[PanelEnd],
    changed: &[bool],
    table: &[Seg],
    pairs: &mut Vec<PanelPair>,
) -> Result<()> {
    let mut same_end = BTreeSet::new();
    let original_count = pairs.len();
    if changed.is_empty() {
        let joined = panel_match::try_pairs(fams, ends, table, |left, right, hit| {
            record_panel_pair(fams, pairs, &mut same_end, left, right, hit)
        });
        if matches!(joined, Ok(true)) {
            return same_end_panel_pairs(fams, same_end, table, pairs);
        }
        // Keep the original errors and their precedence if the indexed path
        // encounters an input it cannot handle.
        pairs.truncate(original_count);
        same_end.clear();
        if matches!(joined, Ok(false))
            && matches!(
                panel_match::try_projected_pairs(fams, ends, table, pairs),
                Ok(true)
            )
        {
            return Ok(());
        }
        pairs.truncate(original_count);
    }
    materialized_panel_pairs(fams, ends, changed, table, pairs, &mut same_end)?;
    same_end_panel_pairs(fams, same_end, table, pairs)
}

pub(super) fn materialized_panel_pairs(
    fams: &(impl PanelSource + ?Sized),
    ends: &[PanelEnd],
    changed: &[bool],
    table: &[Seg],
    pairs: &mut Vec<PanelPair>,
    same_end: &mut BTreeSet<PanelEnd>,
) -> Result<()> {
    // The left keys carry the opposite pin. Keep both directions of the
    // changed/unchanged join, accepting only pairs in original end order.
    let mut left_keys = [Vec::new(), Vec::new()];
    let mut left_ends = [Vec::new(), Vec::new()];
    let mut right_keys = Vec::with_capacity(ends.len());
    let mut changed_ends = Vec::new();
    let mixed = !changed.is_empty() && ends.iter().any(|&end| !changed_end(changed, end));
    let mut pin_splits =
        (!changed.is_empty() && ends.len() >= 4096).then(|| panel_pins::PinSplits::new(table));
    let mut built_keys = 0;
    let mut reused_keys = 0;
    let mut point_ends = false;
    for &end @ (x, s) in ends {
        let active = changed_end(changed, end);
        let class = usize::from(!active);
        let route = fams.route(x);
        if route.is_point() {
            point_ends = true;
            #[cfg(test)]
            paths::PANEL_MATERIALIZED_POINT_KEYS.with(|count| count.set(count.get() + 1));
            let key = route.key(s);
            if let Some(pin) = table_value(key.cols[0].base, table)? {
                let mut mapped = key.clone();
                mapped.cols[0].base = pin;
                left_keys[class].push(Cow::Owned(mapped.into()));
                left_ends[class].push(end);
            }
            right_keys.push(Cow::Owned(key.into()));
        } else if let Some(slot) = fams.key_slot(end) {
            let geometry = if let Some(keys) = slot.get() {
                reused_keys += 1;
                keys
            } else {
                built_keys += 1;
                let keys = panel_key_geometry(route, s, table, &mut pin_splits)?;
                let _ = slot.set(Box::new(keys));
                slot.get().unwrap()
            };
            right_keys.push(Cow::Borrowed(&geometry.raw));
            for key in &geometry.opposite {
                left_keys[class].push(Cow::Borrowed(key));
                left_ends[class].push(end);
            }
        } else {
            let geometry = panel_key_geometry(route, s, table, &mut pin_splits)?;
            right_keys.push(Cow::Owned(geometry.raw));
            for piece in geometry.opposite {
                left_keys[class].push(Cow::Owned(piece));
                left_ends[class].push(end);
            }
        }
        if mixed && active {
            changed_ends.push(end);
        }
    }
    paths::add(&paths::PANEL_KEYS_BUILT, built_keys);
    paths::add(&paths::PANEL_KEYS_REUSED, reused_keys);
    if let Some(splits) = pin_splits {
        paths::add(&paths::PANEL_PIN_SPLITS_REUSED, splits.reused);
    }
    let [active_pieces, inactive_pieces] = left_keys;
    let [active_sources, inactive_sources] = left_ends;
    if !point_ends
        && !changed.is_empty()
        && (4096..=150_000).contains(&ends.len())
        && rayon::current_num_threads() > 1
        && !active_pieces.is_empty()
        && !inactive_pieces.is_empty()
        && ends.is_sorted()
        && !changed_ends.is_empty()
    {
        let changed_keys: Vec<_> = right_keys
            .iter()
            .zip(ends)
            .filter_map(|(key, &end)| {
                changed_end(changed, end).then(|| Cow::Borrowed(key.as_ref()))
            })
            .collect();
        let batches = [
            panel_components::Batch {
                left: &active_pieces,
                sources: &active_sources,
                right: &right_keys,
                destinations: ends,
            },
            panel_components::Batch {
                left: &inactive_pieces,
                sources: &inactive_sources,
                right: &changed_keys,
                destinations: &changed_ends,
            },
        ];
        if let Some(hits) = panel_components::try_join(&batches, |left, right, hit| {
            panel_hit(fams, left, right, hit)
        }) {
            for hit in hits {
                hit.append(pairs, same_end);
            }
            return Ok(());
        }
    }
    let mut record = |left, right, hit: IntersectionN<'_>| {
        record_panel_pair(fams, pairs, same_end, left, right, hit)
    };
    let mut join = |pieces: &[Cow<'_, PreparedJoinKey>],
                    sources: &[PanelEnd],
                    keys: &[Cow<'_, PreparedJoinKey>],
                    destinations: &[PanelEnd]| {
        let visit = |a, b, hit: IntersectionN<'_>| record(sources[a], destinations[b], hit);
        let suffix = |a: usize| destinations.partition_point(|&end| end < sources[a]);
        let sorted = !changed.is_empty() && destinations.is_sorted();
        try_for_each_prepared_join_n_with_singletons(
            pieces,
            keys,
            sorted.then_some(&suffix as &dyn Fn(usize) -> usize),
            |a, b| sorted || sources[a] <= destinations[b],
            visit,
        )
    };
    if !active_pieces.is_empty() {
        join(&active_pieces, &active_sources, &right_keys, ends)?;
    }
    drop(active_pieces);
    drop(active_sources);
    if !inactive_pieces.is_empty() && !changed_ends.is_empty() {
        // The first join has finished with these keys. Keep the changed
        // subsequence in the same order without copying its affine columns.
        let changed_keys: Vec<_> = right_keys
            .into_iter()
            .zip(ends)
            .filter_map(|(key, &end)| changed_end(changed, end).then_some(key))
            .collect();
        join(
            &inactive_pieces,
            &inactive_sources,
            &changed_keys,
            &changed_ends,
        )?;
    }
    Ok(())
}

pub(super) fn panel_key_geometry(
    route: RouteRef<'_>,
    side: usize,
    table: &[Seg],
    pin_splits: &mut Option<panel_pins::PinSplits<'_>>,
) -> Result<panel_pins::PanelKeys> {
    let raw = route.key(side);
    let opposite = if let Some(splits) = pin_splits {
        splits.pieces(&raw)?
    } else {
        split("panel join pin", &raw, table)?.0
    };
    Ok(panel_pins::PanelKeys {
        raw: raw.into(),
        opposite: opposite.into_iter().map(Into::into).collect(),
    })
}

pub(super) fn same_end_panel_pairs(
    fams: &(impl PanelSource + ?Sized),
    same_end: BTreeSet<PanelEnd>,
    table: &[Seg],
    pairs: &mut Vec<PanelPair>,
) -> Result<()> {
    if !same_end.is_empty() {
        let forward = forward_panel_table(table)?;
        for (x, s) in same_end {
            let key = fams.route(x).key(s);
            let (pieces, _) = split("same-family panel join pin", &key, &forward)?;
            try_for_each_join_n(&pieces, &[key], |joined| -> Result<()> {
                pairs.push(PanelPair::new(
                    (x, s),
                    (x, s),
                    Some(PanelIntersection::new(IntersectionN::Affine(joined.m))),
                ));
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// Choose one placement coordinate for a conservative interval sweep.
pub(super) fn panel_interval_column(
    fams: &(impl PanelSource + ?Sized),
    ends: &[PanelEnd],
    depth: usize,
) -> Option<usize> {
    let mut best = None::<(f64, usize)>;
    for column in 0..depth {
        let (mut low, mut high) = (i64::MAX, i64::MIN);
        let (mut widest, mut coverage) = (0, 0u128);
        for &(x, s) in ends {
            let (lo, hi) = fams.route(x).end(s).bounds(column).ok()??;
            let width = lo.abs_diff(hi);
            low = low.min(lo);
            high = high.max(hi);
            widest = widest.max(width);
            coverage += u128::from(width) + 1;
        }
        let span = low.abs_diff(high);
        // One interval spans all the others, so a sweep of this column cannot split them.
        if widest == span {
            continue;
        }
        let score = coverage as f64 / (u128::from(span) + 1) as f64;
        if best.is_none_or(|(other, _)| score < other) {
            best = Some((score, column));
        }
    }
    best.map(|(_, column)| column)
}

pub(super) const MAX_PARALLEL_INTERVAL_ENDS: usize = 262_144;

/// Ends in disjoint interval components cannot meet at one panel. Use one sweep at this
/// fallback and run the unchanged affine solver inside the components that can participate.
pub(super) fn bounded_panel_pairs(
    fams: &(impl PanelSource + ?Sized),
    ends: &[PanelEnd],
    depth: usize,
    changed: &[bool],
    table: &[Seg],
    pairs: &mut Vec<PanelPair>,
) -> Result<()> {
    let frontier = panel_frontier(fams, ends, changed, table);
    let ends = frontier.as_deref().unwrap_or(ends);
    // Tiny groups are cheaper to pass straight to the solver.
    let Some(column) = (ends.len() >= 32)
        .then(|| panel_interval_column(fams, ends, depth))
        .flatten()
    else {
        return match_panel_ends(fams, ends, changed, table, pairs);
    };
    #[cfg(test)]
    paths::PANEL_INTERVAL_ENDS.with(|count| count.set(count.get() + ends.len()));
    let mut intervals = ends
        .iter()
        .enumerate()
        .map(|(index, &(x, s))| {
            fams.route(x).end(s).bounds(column).map(|bounds| {
                let (lo, hi) = bounds.expect("the interval column was checked");
                (lo, hi, index)
            })
        })
        .collect::<Result<Vec<_>>>()?;
    intervals.par_sort_unstable();
    let mut remaining = intervals.as_mut_slice();
    let parallel = (16_384..=MAX_PARALLEL_INTERVAL_ENDS).contains(&ends.len());
    let mut groups = Vec::new();
    let mut component = Vec::new();
    let join = |group: &mut [(i64, i64, usize)], component: &mut Vec<_>, pairs: &mut Vec<_>| {
        // Restore original end order before applying the pin split. The caller orders
        // pairs from different components by their original ends before consuming slots.
        group.sort_unstable_by_key(|&(_, _, i)| i);
        component.clear();
        component.extend(group.iter().map(|&(_, _, i)| ends[i]));
        panel_pairs(fams, component, changed, table, pairs)
    };
    while let Some(&(_, mut high, _)) = remaining.first() {
        let stop = remaining[1..]
            .iter()
            .position(|&(lo, hi, _)| {
                if lo > high {
                    return true;
                }
                high = high.max(hi);
                false
            })
            .map_or(remaining.len(), |i| i + 1);
        if stop == ends.len() {
            return match_panel_ends(fams, ends, changed, table, pairs);
        }
        let (group, rest) = remaining.split_at_mut(stop);
        remaining = rest;
        if group.iter().any(|&(_, _, i)| changed_end(changed, ends[i])) {
            if parallel {
                groups.push(group);
            } else {
                join(group, &mut component, pairs)?;
            }
        }
    }
    if groups.len() > 1 {
        let results: Vec<Result<Vec<_>>> = groups
            .into_par_iter()
            .map_init(Vec::new, |component, group| {
                let mut pairs = Vec::new();
                join(group, component, &mut pairs)?;
                Ok(pairs)
            })
            .collect();
        for result in results {
            pairs.extend(result?);
        }
    } else {
        for group in groups {
            join(group, &mut component, pairs)?;
        }
    }
    Ok(())
}

/// Group ends by the coordinates that are fixed throughout every family's box.
/// A continuation changes the pin alone. If one coordinate varies in any
/// family, the affine join retains that coordinate to find partial matches.
pub(super) fn group_panel_ends(
    fams: &(impl PanelSource + ?Sized),
    ends: &mut [PanelEnd],
    depth: usize,
    changed: &[bool],
    table: &[Seg],
    pairs: &mut Vec<PanelPair>,
) -> Result<()> {
    let columns: Vec<_> = (0..depth).collect();
    group_panel_columns(fams, ends, depth, &columns, changed, table, pairs)
}

pub(super) fn group_panel_columns(
    fams: &(impl PanelSource + ?Sized),
    ends: &mut [PanelEnd],
    depth: usize,
    columns: &[usize],
    changed: &[bool],
    table: &[Seg],
    pairs: &mut Vec<PanelPair>,
) -> Result<()> {
    if !changed.is_empty() && !ends.iter().any(|&end| changed_end(changed, end)) {
        return Ok(());
    }
    if ends.iter().all(|&(x, _)| fams.route(x).is_point()) {
        let compare = |&(x, s): &PanelEnd, &(y, t): &PanelEnd| {
            let a = fams.route(x).end(s);
            let b = fams.route(y).end(t);
            a.compare_path(&b)
        };
        ends.par_sort_unstable_by(compare);
        return join_panel_groups(
            ends,
            |a, b| compare(a, b).is_eq(),
            pairs,
            |group, pairs| point_panel_pairs(fams, group, changed, table, pairs),
        );
    }
    let fixed: Vec<_> = columns
        .iter()
        .copied()
        .filter(|&i| ends.iter().all(|&(x, s)| fams.route(x).end(s).fixed(i)))
        .collect();
    if fixed.is_empty() {
        // A parent group already established its shared coordinates and put
        // equal placements in original end order.
        if columns.len() != depth && ends.len() > MAX_PARALLEL_INTERVAL_ENDS {
            return panel_pairs(fams, ends, changed, table, pairs);
        }
        return bounded_panel_pairs(fams, ends, depth, changed, table, pairs);
    }
    let remaining: Vec<_> = columns
        .iter()
        .copied()
        .filter(|column| fixed.binary_search(column).is_err())
        .collect();
    let compare = |&(x, s): &PanelEnd, &(y, t): &PanelEnd| {
        let a = fams.route(x).end(s);
        let b = fams.route(y).end(t);
        fixed
            .iter()
            .map(|&i| a.coordinate(i))
            .cmp(fixed.iter().map(|&i| b.coordinate(i)))
    };
    ends.par_sort_unstable_by(|a, b| compare(a, b).then_with(|| a.cmp(b)));
    let parent_len = ends.len();
    join_panel_groups(
        ends,
        |a, b| compare(a, b).is_eq(),
        pairs,
        |group, pairs| {
            if group.len() == parent_len {
                if group.len() <= MAX_PARALLEL_INTERVAL_ENDS {
                    bounded_panel_pairs(fams, group, depth, changed, table, pairs)
                } else {
                    panel_pairs(fams, group, changed, table, pairs)
                }
            } else {
                // Disjoint placements may have more fixed coordinates or only singleton ends.
                // Each subdivision fixes at least one more coordinate along this path.
                group_panel_columns(fams, group, depth, &remaining, changed, table, pairs)
            }
        },
    )
}

/// A pair of ends can be produced in only one of the disjoint groups. Within
/// a group the join order is unchanged, and the caller sorts by the original
/// end indices before deciding which families a match consumes.
pub(super) fn join_panel_groups(
    ends: &mut [PanelEnd],
    same_group: impl Fn(&PanelEnd, &PanelEnd) -> bool + Send + Sync,
    pairs: &mut Vec<PanelPair>,
    join: impl Fn(&mut [PanelEnd], &mut Vec<PanelPair>) -> Result<()> + Send + Sync,
) -> Result<()> {
    const PARALLEL_ENDS: usize = 16_384;
    if ends.len() < PARALLEL_ENDS || same_group(&ends[0], &ends[ends.len() - 1]) {
        for group in ends.chunk_by_mut(same_group) {
            join(group, pairs)?;
        }
        return Ok(());
    }
    let batches: Vec<Vec<PanelPair>> = ends
        .par_chunk_by_mut(same_group)
        .try_fold(Vec::new, |mut batch, group| {
            join(group, &mut batch)?;
            Ok::<_, anyhow::Error>(batch)
        })
        .collect::<Result<_>>()?;
    pairs.reserve(batches.iter().map(Vec::len).sum());
    for mut batch in batches {
        pairs.append(&mut batch);
    }
    Ok(())
}

/// Every coordinate of either input is at its base. Reuse the owned paths
/// and normalize their columns to the single output axis.
pub(super) fn connect_panel_points(
    mut left: Fam,
    side_left: usize,
    mut right: Fam,
    side_right: usize,
) -> Fam {
    let reverse = |hops: &mut [Hop]| {
        hops.reverse();
        for hop in hops {
            std::mem::swap(&mut hop.pin_in, &mut hop.pin_out);
        }
    };
    if side_left == 0 {
        reverse(&mut left.hops);
        left.e.swap(0, 1);
    }
    if side_right == 1 {
        reverse(&mut right.hops);
        right.e.swap(0, 1);
    }
    let [from, panel_in] = left.e;
    let [panel_out, to] = right.e;
    left.hops.push(Hop {
        cell_path: panel_in.comps,
        ty: panel_in.leaf,
        cable: false,
        pin_in: Some(panel_in.pin),
        pin_out: Some(panel_out.pin),
    });
    left.hops.extend(right.hops);
    left.e = [from, to];
    left.dim.resize(1, 1);
    for end in &mut left.e {
        for col in end
            .comps
            .iter_mut()
            .chain(&mut end.cell)
            .chain(std::iter::once(&mut end.pin))
        {
            col.coef.resize(1, 0);
            col.coef[0] = 0;
        }
    }
    for hop in &mut left.hops {
        for col in hop
            .cell_path
            .iter_mut()
            .chain(&mut hop.pin_in)
            .chain(&mut hop.pin_out)
        {
            col.coef.resize(1, 0);
            col.coef[0] = 0;
        }
    }
    paths::axes(1);
    left
}

pub(super) fn is_closed(family: &Fam) -> bool {
    family.e.iter().all(|end| end.kind == Kind::Dev)
}

pub(super) fn connect_panel_match(
    left: (&Fam, usize),
    right: (&Fam, usize),
    dim: &[u64],
    axes: &[AffN],
) -> Result<Fam> {
    let (left_axes, right_axes) = axes.split_at(left.0.dim.len());
    let left_col = |col: &AffN| comp(col, left_axes);
    let right_col = |col: &AffN| comp(col, right_axes);
    connect_panel_projected(
        (PanelProjection::Family(left.0, &left_col), left.1),
        (PanelProjection::Family(right.0, &right_col), right.1),
        dim,
    )
}

/// A fixed panel match already carries the source slots. Project the path
/// columns at those slots without allocating a vector of affine axes.
pub(super) fn connect_panel_slots(
    (left, left_side): (SlotRoute<'_>, usize),
    (right, right_side): (SlotRoute<'_>, usize),
    intersection: &PanelIntersection,
) -> Result<Fam> {
    let left_rank = left.rank();
    let right_rank = right.rank();
    let index = |axis| {
        let slot = intersection
            .slot(axis)
            .context("missing fixed panel slot")?;
        narrow(i128::from(slot))
    };
    for axis in 0..left_rank + right_rank {
        index(axis)?;
    }
    let at = |column: &AffN, start, rank| {
        let mut value = i128::from(column.base);
        for (axis, &coefficient) in column.coef.iter().take(rank).enumerate() {
            if coefficient != 0 {
                let slot = index(start + axis)?;
                value = value
                    .checked_add(i128::from(coefficient) * i128::from(slot))
                    .context("affine overflow")?;
            }
        }
        Ok(konst(narrow(value)?, usize::from(rank != 0)))
    };
    paths::axes(1);
    let left = left.for_slots(0, intersection);
    let right = right.for_slots(left_rank, intersection);
    let left_col = |column: &AffN| at(column, 0, left_rank);
    let right_col = |column: &AffN| at(column, left_rank, right_rank);
    connect_panel_projected(
        (left.projection(&left_col), left_side),
        (right.projection(&right_col), right_side),
        &[1],
    )
}

pub(super) fn connect_panel_projected(
    (left, left_side): (PanelProjection<'_>, usize),
    (right, right_side): (PanelProjection<'_>, usize),
    dim: &[u64],
) -> Result<Fam> {
    let mut hops = Vec::with_capacity(left.hop_count() + right.hop_count() + 1);
    left.append_hops(left_side == 0, &mut hops)?;
    hops.push(Hop {
        cell_path: left.path(left_side)?,
        ty: left.leaf(left_side),
        cable: false,
        pin_in: Some(left.pin(left_side)?),
        pin_out: Some(right.pin(right_side)?),
    });
    right.append_hops(right_side == 1, &mut hops)?;
    Ok(Fam {
        dim: dim.to_vec(),
        e: [left.end(1 - left_side)?, right.end(1 - right_side)?],
        hops,
    })
}

#[derive(Default)]
pub(super) struct PanelRoundKeys {
    pub(super) current: Vec<[panel_pins::PanelKeySlot; 2]>,
    carried: Vec<[panel_pins::PanelKeySlot; 2]>,
}

impl PanelRoundKeys {
    pub(super) fn carry(&mut self, old: usize, new: usize) {
        if let Some(keys) = self.current.get_mut(old) {
            // Replaced or sliced inputs between these two ordinals start empty.
            self.carried.resize_with(new, Default::default);
            self.carried.push(std::mem::take(keys));
        }
    }

    pub(super) fn advance(&mut self, len: usize) {
        // Later sparse rounds use the same keys repeatedly. Leave the
        // initial dense and small tail matches to their ordinary paths.
        if (4096..=MAX_PARALLEL_INTERVAL_ENDS).contains(&len) {
            self.carried.resize_with(len, Default::default);
            std::mem::swap(&mut self.current, &mut self.carried);
        } else {
            self.current.clear();
        }
        self.carried.clear();
    }
}

#[derive(Default)]
pub(super) struct PanelWorkers {
    keyed: OnceLock<Option<rayon::ThreadPool>>,
}

impl PanelWorkers {
    pub(super) fn run<T: Send>(&self, keyed: bool, work: impl FnOnce() -> T + Send) -> T {
        const MATCH_WORKERS: usize = 10;
        if !keyed || rayon::current_num_threads() <= MATCH_WORKERS {
            return work();
        }
        // Continuation rounds reuse the prepared keys. Keep their transient
        // sorting and solving allocations on the same workers across rounds.
        let pool = self.keyed.get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(MATCH_WORKERS)
                .thread_name(|index| format!("panel-match-{index}"))
                .build()
                .ok()
        });
        match pool {
            Some(pool) => pool.install(work),
            None => work(),
        }
    }
}

pub(super) fn batched_panel_leaf_pairs(
    cx: &mut Cx,
    source: &(impl PanelSource + ?Sized),
    groups: BTreeMap<(TermKey, usize), Vec<PanelEnd>>,
    changed: &[bool],
    workers: &PanelWorkers,
    keyed: bool,
) -> Result<Vec<PanelPair>> {
    // Matching one leaf/depth group reads only its own ends.
    // Commit results and errors in the original group order.
    let groups: Vec<_> = groups
        .into_iter()
        .map(|((leaf, depth), ends)| cx.across(leaf).map(|table| (depth, ends, table)))
        .collect();
    let results: Vec<Result<Vec<_>>> = workers.run(keyed, || {
        groups
            .into_par_iter()
            .map(|group| {
                let (depth, mut ends, table) = group?;
                let mut pairs = Vec::new();
                if let Some(table) = table {
                    group_panel_ends(source, &mut ends, depth, changed, &table, &mut pairs)?;
                }
                Ok(pairs)
            })
            .collect()
    });
    let mut pairs = Vec::new();
    for result in results {
        let mut rows = result?;
        if pairs.is_empty() {
            pairs = rows;
        } else {
            pairs.append(&mut rows);
        }
    }
    Ok(pairs)
}

/// Join the families that end at the two pins of one panel lane, until none joins.
/// Once both ends are devices, the route cannot participate in any later pass.
pub(super) fn join_panel_families(
    cx: &mut Cx,
    mut fams: OrderedRoutes,
    compact: bool,
    bundle_routes: bool,
) -> Result<(ClosedFamilies, Vec<Fam>)> {
    #[derive(Default)]
    struct RemainderClaims {
        taken: Vec<StridedBox>,
        projections: Vec<FamilyN>,
        covered: u128,
        diagonal: bool,
        bitmap: Option<Option<bundle::ClaimBitmap>>,
    }
    let profile =
        (fams.len() >= 4096 && fabric_model::stage_timing::enabled()).then(std::time::Instant::now);
    let mut closed = ClosedFamilies::default();
    for index in 0..fams.len() {
        let route = fams.get(index).unwrap();
        if route.end(0).kind() == Kind::Dev && route.end(1).kind() == Kind::Dev {
            closed.push(ClosedFamily::unassigned(fams.take(index).unwrap()), compact);
        }
    }
    fams.retain_live();
    let mut round = 0usize;
    let mut changed = Vec::new();
    let mut keys = PanelRoundKeys::default();
    let workers = PanelWorkers::default();
    loop {
        round += 1;
        let mut by_leaf: BTreeMap<(TermKey, usize), Vec<PanelEnd>> = BTreeMap::new();
        for (x, f) in fams.iter().enumerate() {
            #[cfg(test)]
            if f.end(0).kind() == Kind::Dev && f.end(1).kind() == Kind::Dev {
                paths::CLOSED_PANEL_SCANS.with(|count| count.set(count.get() + 1));
            }
            for s in 0..2 {
                let end = f.end(s);
                if let Kind::Panel(leaf) = end.kind() {
                    by_leaf.entry((leaf, end.depth())).or_default().push((x, s));
                }
            }
        }
        let round_timing = profile.filter(|_| round.is_power_of_two());
        if let Some(started) = round_timing {
            let ends = by_leaf.values().flatten();
            let changed_ends = ends
                .clone()
                .filter(|&&end| changed_end(&changed, end))
                .count();
            let point_ends = ends
                .clone()
                .filter(|&&(x, _)| fams.get(x).unwrap().is_point())
                .count();
            super::super::stage_mark(
                &format!(
                    "chains panel round {round}: {} ends, {point_ends} point ends, {changed_ends} changed ends",
                    ends.count()
                ),
                started,
            );
        }
        let mut pairs = Vec::new();
        let source = CachedPanelSource {
            routes: &fams,
            keys: &keys.current,
        };
        let end_count: usize = by_leaf.values().map(Vec::len).sum();
        let parallel = !changed.is_empty()
            && (4096..=150_000).contains(&end_count)
            && (2..=4).contains(&by_leaf.len())
            && by_leaf
                .values()
                .filter(|group| group.iter().any(|&end| changed_end(&changed, end)))
                .take(2)
                .count()
                == 2;
        let keyed = !keys.current.is_empty();
        if parallel {
            pairs = batched_panel_leaf_pairs(cx, &source, by_leaf, &changed, &workers, keyed)?;
            paths::hit(&paths::PANEL_LEAF_BATCHES);
        } else {
            for ((leaf, depth), mut ends) in by_leaf {
                if let Some(table) = cx.across(leaf)? {
                    workers.run(keyed, || {
                        group_panel_ends(&source, &mut ends, depth, &changed, &table, &mut pairs)
                    })?;
                }
            }
        }
        if let Some(started) = round_timing {
            let compact_pairs = pairs.iter().filter(|pair| pair.is_inline()).count();
            let point_pairs = pairs
                .iter()
                .filter(|pair| pair.intersection().is_none())
                .count();
            let inline_pairs = pairs
                .iter()
                .filter(|pair| {
                    matches!(
                        pair.intersection().as_deref(),
                        Some(
                            PanelIntersection::Slot { .. } | PanelIntersection::PackedSlots { .. }
                        )
                    )
                })
                .count();
            let heap_pairs = pairs
                .iter()
                .filter(|pair| {
                    matches!(
                        pair.intersection().as_deref(),
                        Some(PanelIntersection::Slots(_))
                    )
                })
                .count();
            let shared_ranges = pairs
                .iter()
                .filter(|pair| {
                    matches!(
                        pair.intersection().as_deref(),
                        Some(PanelIntersection::Range(part)) if Arc::strong_count(part) > 1
                    )
                })
                .count();
            super::super::stage_mark(
                &format!(
                    "chains panel round {round}: {} open families, {} closed families, {point_pairs} point pairs, {inline_pairs} inline and {heap_pairs} heap fixed slices, {} affine ranges ({shared_ranges} shared), {compact_pairs} compact candidates",
                    fams.len(),
                    closed.len(),
                    pairs.len() - point_pairs - inline_pairs - heap_pairs
                ),
                started,
            );
        }
        if pairs.is_empty() {
            let mut open_out: Vec<Fam> = fams.into_iter().collect();
            if bundle_routes && open_out.len() >= 2 {
                open_out = bundle::bundle_families(open_out);
            }
            return Ok((closed, open_out));
        }
        pairs.sort_by_key(PanelPair::order);
        if round == 1 && closed.len() == 0 {
            if let Some(routes) = single_donor_match::close(cx, &fams, &pairs, compact) {
                if let Some(started) = profile {
                    super::super::stage_mark(
                        &format!(
                            "chains scheduled donor: {} incident families, {} closed families",
                            pairs.len(),
                            routes.len(),
                        ),
                        started,
                    );
                }
                return Ok((routes, Vec::new()));
            }
        }
        let len = fams.len();
        let mut inputs = fams;
        let mut used = vec![false; len];
        // Whole points and fixed slots never need affine remainder state.
        let mut remainders: HashMap<usize, RemainderClaims> = HashMap::new();
        let mut box_slots: HashMap<usize, ClaimedPanelSlots> = HashMap::new();
        let mut built = coalesce::FamilyRuns::<usize>::default();
        let mut open_joined = Vec::new();
        const STREAM_CLOSED_BUNDLE_BATCH: usize = 32_768;
        let mut packed_closed = Vec::new();
        let mut round_closed_fams: Vec<Fam> = Vec::new();
        let mut pending_closed_fams: Vec<Fam> = Vec::new();
        // A chosen match's ordinal already orders it relative to all other
        // joins. Store the slot in sortable words without u128 alignment.
        struct ClosedSlot {
            pair: usize,
            slot: [u64; 2],
        }
        let mut closed_by_panel: HashMap<PanelEnd, Vec<ClosedSlot>> = HashMap::new();
        let mut joined = 0;
        let mut retain_join = |family: Fam, order| {
            if is_closed(&family) {
                // A completed path was a distinct row and an open-run
                // boundary. Keep that boundary without retaining its Fam.
                open_joined.extend(std::mem::take(&mut built).finish_tagged());
                if bundle_routes {
                    pending_closed_fams.push(family);
                    if pending_closed_fams.len() >= STREAM_CLOSED_BUNDLE_BATCH {
                        round_closed_fams.extend(bundle::bundle_families(std::mem::take(
                            &mut pending_closed_fams,
                        )));
                    }
                } else {
                    packed_closed.push((
                        closed.insert(ClosedFamily::unassigned(family), compact),
                        order,
                    ));
                }
            } else if family
                .e
                .iter()
                .any(|end| matches!(end.kind, Kind::Panel(_)))
            {
                built.push_tagged(family, order);
            } else {
                built.push_distinct(family, order);
            }
        };
        let mut at = 0;
        while at < pairs.len() {
            let first = at;
            let [(fa, sa), (fb, sb)] = pairs[first].ends();
            let mut end = at;
            while end < pairs.len() && pairs[end].order() == pairs[first].order() {
                end += 1;
            }
            let group = &pairs[at..end];
            at = end;
            let fixed_slots = panel_box_slots(group, &inputs);
            if let Some(slots) = fixed_slots {
                let claims = [fa, fb].into_iter().zip(slots);
                if claims.clone().any(|(family, slot)| {
                    used[family]
                        && !slot.is_some_and(|n| {
                            box_slots
                                .get(&family)
                                .is_some_and(|claims| !claims.contains(n))
                        })
                }) {
                    continue;
                }
                for (family, slot) in claims {
                    if let Some(slot) = slot {
                        box_slots.entry(family).or_default().insert(slot);
                    }
                }
            } else if used[fa] || used[fb] {
                if !bundle_routes || fa == fb || group[0].intersection().is_none() {
                    continue;
                }
                let can_share = |fam_idx: usize| {
                    !used[fam_idx]
                        || (inputs.is_live(fam_idx)
                            && !box_slots.contains_key(&fam_idx)
                            && remainders.get(&fam_idx).is_some_and(|r| !r.diagonal))
                };
                if !can_share(fa) || !can_share(fb) {
                    continue;
                }
                let (f_ref, g_ref) = (inputs.get(fa).unwrap(), inputs.get(fb).unwrap());
                let (da, db) = (f_ref.dim().len(), g_ref.dim().len());
                let rank = da + db;
                let mut proposed_a = Vec::with_capacity(group.len());
                let mut proposed_b = Vec::with_capacity(group.len());
                let mut ok = true;
                for pair in group {
                    let Ok((dim, ax)) = pair.intersection().unwrap().axes(rank) else {
                        ok = false;
                        break;
                    };
                    match (consumed_box(&ax[..da], &dim), consumed_box(&ax[da..], &dim)) {
                        (Ok(ba), Ok(bb)) => {
                            proposed_a.push(ba);
                            proposed_b.push(bb);
                        }
                        (ba, bb) => {
                            if (ba.is_err() && used[fa]) || (bb.is_err() && used[fb]) {
                                ok = false;
                                break;
                            }
                            if let Ok(ba) = ba {
                                proposed_a.push(ba);
                            }
                            if let Ok(bb) = bb {
                                proposed_b.push(bb);
                            }
                        }
                    }
                }
                let mut disjoint_with_prior =
                    |fam_idx: usize, fam_dim: &[u64], boxes: &[StridedBox]| {
                        for i in 0..boxes.len() {
                            for j in i + 1..boxes.len() {
                                if !bundle::strided_boxes_disjoint(&boxes[i], &boxes[j]) {
                                    return false;
                                }
                            }
                        }
                        if let Some(prior) = remainders.get_mut(&fam_idx) {
                            let bmp_opt = prior.bitmap.get_or_insert_with(|| {
                                let mut bmp = bundle::ClaimBitmap::new(fam_dim)?;
                                for ob in &prior.taken {
                                    if !bmp.insert(ob) {
                                        return None;
                                    }
                                }
                                Some(bmp)
                            });
                            if let Some(bmp) = bmp_opt.as_ref() {
                                if let Some(ans) = bmp.is_disjoint(boxes) {
                                    return ans;
                                }
                            }
                            for nb in boxes {
                                for ob in &prior.taken {
                                    if !bundle::strided_boxes_disjoint(nb, ob) {
                                        return false;
                                    }
                                }
                            }
                        }
                        true
                    };
                if !ok
                    || !disjoint_with_prior(fa, f_ref.dim(), &proposed_a)
                    || !disjoint_with_prior(fb, g_ref.dim(), &proposed_b)
                {
                    continue;
                }
            }
            used[fa] = true;
            used[fb] = true;
            if group[0].intersection().is_none() {
                // A one-item family cannot meet itself at two ends without
                // consuming the same strand twice.
                anyhow::ensure!(
                    fa != fb,
                    "positions joined through opposite ends of one family overlap at a panel"
                );
                let left = inputs.take(fa).unwrap();
                let right = inputs.take(fb).unwrap();
                retain_join(connect_panel_points(left, sa, right, sb), first);
                joined += 1;
                continue;
            }
            let (f, g) = (inputs.get(fa).unwrap(), inputs.get(fb).unwrap());
            let closed_slot = fixed_slots
                .filter(|_| f.end(1 - sa).kind() == Kind::Dev && g.end(1 - sb).kind() == Kind::Dev)
                .and_then(|[left, right]| {
                    left.map(|slot| ((fa, sa), slot))
                        .or_else(|| right.map(|slot| ((fb, sb), slot)))
                });
            if let Some((anchor, slot)) = closed_slot {
                closed_by_panel.entry(anchor).or_default().push(ClosedSlot {
                    pair: first,
                    slot: [(slot >> 64) as u64, slot as u64],
                });
                joined += 1;
                continue;
            }
            let (f, g) = (f.as_fam(), g.as_fam());
            let da = f.dim.len();
            let rank = da + g.dim.len();
            if fa == fb && sa != sb {
                // One item may appear in only one role of this join. Otherwise it would be
                // consumed twice, as in the case of a strand closing back on itself.
                let (left, right): (Vec<_>, Vec<_>) = group
                    .iter()
                    .map(|pair| -> Result<_> {
                        let (dim, axes) = pair.intersection().unwrap().axes(rank)?;
                        Ok((
                            FamilyN::new(dim.clone(), axes[..da].to_vec()),
                            FamilyN::new(dim, axes[da..].to_vec()),
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .unzip();
                anyhow::ensure!(
                    af(join_runs_n(&left, &right))?.is_empty(),
                    "positions joined through opposite ends of one family overlap at a panel"
                );
            }
            for (offset, pair) in group.iter().enumerate() {
                let (dim, ax) = pair.intersection().unwrap().axes(rank)?;
                retain_join(
                    connect_panel_match((&f, sa), (&g, sb), &dim, &ax)?,
                    first + offset,
                );
                joined += 1;
                if fixed_slots.is_some() {
                    continue;
                }
                for (x, lo, hi) in [(fa, 0, da), (fb, da, ax.len())] {
                    let mut live: Vec<bool> = vec![false; dim.len()];
                    for a in &ax[lo..hi] {
                        for (y, l) in live.iter_mut().enumerate() {
                            *l |= dim[y] > 1 && a.coef[y] != 0;
                        }
                    }
                    let claims = remainders.entry(x).or_default();
                    claims.covered += (0..dim.len())
                        .filter(|y| live[*y])
                        .map(|y| dim[y] as u128)
                        .product::<u128>();
                    claims
                        .projections
                        .push(FamilyN::new(dim.clone(), ax[lo..hi].to_vec()));
                    match consumed_box(&ax[lo..hi], &dim) {
                        Ok(b) => {
                            if let Some(Some(bmp)) = claims.bitmap.as_mut() {
                                if !bmp.insert(&b) {
                                    claims.bitmap = Some(None);
                                }
                            }
                            claims.taken.push(b);
                        }
                        Err(_) => claims.diagonal = true,
                    }
                }
            }
            if let Some(slots) = fixed_slots {
                for (family, slot) in [fa, fb].into_iter().zip(slots) {
                    if slot.is_none() {
                        inputs.discard(family);
                    }
                }
            }
        }
        // Ownership was already decided in match order. Pack only the
        // completed routes by slot, keeping the earliest join order of each run.
        let panel_families = closed_by_panel.len();
        let closed_fixed: usize = closed_by_panel.values().map(Vec::len).sum();
        let mut direct_points = 0;
        for ((anchor_index, _), mut matches) in closed_by_panel {
            matches.sort_unstable_by_key(|claim| claim.slot);
            let anchor = inputs.get(anchor_index).unwrap().as_fam().into_owned();
            let project = |inputs: &OrderedRoutes, pair: &PanelPair| -> Result<_> {
                let [(fa, sa), (fb, sb)] = pair.ends();
                let left = inputs.get(fa).unwrap();
                let right = inputs.get(fb).unwrap();
                let discard = [
                    left.is_point().then_some(fa),
                    right.is_point().then_some(fb),
                ];
                let left = SlotRoute::new(left, (fa == anchor_index).then_some(&anchor));
                let right = SlotRoute::new(right, (fb == anchor_index).then_some(&anchor));
                let family = connect_panel_slots(
                    (left, sa),
                    (right, sb),
                    pair.intersection().as_deref().unwrap(),
                )?;
                Ok((family, discard))
            };
            let mut runs = coalesce::FamilyRuns::default();
            let block_length = fixed_closed::POINT_BLOCK_LENGTH;
            let dense = compact && matches.len() >= 16 * block_length;
            for chunk in matches.chunks(block_length) {
                // The samples only propose a compact representation. Each
                // retained row must still match its full projected geometry.
                let block = if dense && chunk.len() == block_length {
                    let samples = std::iter::once(0)
                        .chain((0..u8::BITS).map(|bit| 1 << bit))
                        .map(|at| {
                            project(&inputs, &pairs[chunk[at].pair])
                                .map(|(family, _)| ClosedFamily::unassigned(family))
                        })
                        .collect::<Result<Vec<_>>>();
                    samples
                        .ok()
                        .and_then(|samples| closed.fixed.prepare_point_block(&samples))
                } else {
                    None
                };
                let proved = block.filter(|&block| {
                    closed.fixed.block_has_alternating_column(block)
                        && chunk.iter().enumerate().all(|(at, claim)| {
                            let pair = &pairs[claim.pair];
                            let [(fa, sa), (fb, sb)] = pair.ends();
                            let left = SlotRoute::new(
                                inputs.get(fa).unwrap(),
                                (fa == anchor_index).then_some(&anchor),
                            );
                            let right = SlotRoute::new(
                                inputs.get(fb).unwrap(),
                                (fb == anchor_index).then_some(&anchor),
                            );
                            panel_projection::matches_fixed_slots(
                                (left, sa),
                                (right, sb),
                                pair.intersection().as_deref().unwrap(),
                                closed.fixed.get_point(block, at as u8),
                            )
                            .unwrap_or(false)
                        })
                });
                let mut at = 0;
                while at < chunk.len() {
                    if bundle_routes {
                        let claim = &chunk[at];
                        let (family, discard) = project(&inputs, &pairs[claim.pair])?;
                        pending_closed_fams.push(family);
                        if pending_closed_fams.len() >= STREAM_CLOSED_BUNDLE_BATCH {
                            round_closed_fams.extend(bundle::bundle_families(std::mem::take(
                                &mut pending_closed_fams,
                            )));
                        }
                        for point in discard.into_iter().flatten() {
                            inputs.discard(point);
                        }
                        at += 1;
                        continue;
                    }
                    // An alternating exact column rules out any run of three
                    // points inside this block. The original coalescer owns
                    // both boundaries, including an active run from a prior box.
                    if let Some(block) = proved.filter(|&block| {
                        at == 5
                            && runs.has_unmerged_tail(
                                &(chunk[3].pair, Some((block, 3))),
                                &(chunk[4].pair, Some((block, 4))),
                            )
                    }) {
                        packed_closed.extend(std::mem::take(&mut runs).finish_tagged().map(
                            |(family, (order, from_block))| {
                                (
                                    closed.insert_closed_point(family, from_block, compact),
                                    order,
                                )
                            },
                        ));
                        let stop = chunk.len() - 2;
                        closed.fixed.record_proved_points(block, stop - at);
                        direct_points += stop - at;
                        while at < stop {
                            let claim = &chunk[at];
                            packed_closed
                                .push((ClosedIndex::point_block(block, at as u8), claim.pair));
                            for (family, _) in pairs[claim.pair].ends() {
                                if inputs.get(family).unwrap().is_point() {
                                    inputs.discard(family);
                                }
                            }
                            at += 1;
                        }
                        continue;
                    }
                    let claim = &chunk[at];
                    let (family, discard) = project(&inputs, &pairs[claim.pair])?;
                    let from_block = block.map(|block| (block, at as u8));
                    if let Some((family, (order, from_block))) =
                        runs.push_by_first_use_streaming(family, (claim.pair, from_block))
                    {
                        packed_closed.push((
                            closed.insert_closed_point(family, from_block, compact),
                            order,
                        ));
                    }
                    for point in discard.into_iter().flatten() {
                        inputs.discard(point);
                    }
                    at += 1;
                }
            }
            packed_closed.extend(runs.finish_tagged().map(|(family, (order, from_block))| {
                (
                    closed.insert_closed_point(family, from_block, compact),
                    order,
                )
            }));
        }
        let mut next: Vec<Fam> = Vec::new();
        let mut carried = Vec::new();
        changed.clear();
        for x in 0..len {
            if !used[x] {
                // A valid match between two untouched families would have
                // been consumed in this round. Revisit only new strands and
                // the residual slices of any family that took part in a join.
                if inputs.is_live(x) {
                    let ordinal = next.len() + carried.len();
                    changed.resize(ordinal, true);
                    changed.push(false);
                    keys.carry(x, ordinal);
                    carried.push((ordinal, x));
                }
                continue;
            }
            let Some(f) = inputs.take(x) else { continue };
            if let Some(slots) = box_slots.remove(&x) {
                remaining_panel_box(&f, &slots, &mut next)?;
                continue;
            }
            let total: u128 = f.dim.iter().map(|d| *d as u128).product();
            let mut claims = remainders.remove(&x).unwrap_or_default();
            if claims.covered == total && !claims.diagonal {
                // consumed whole (a stride or a shuffle consumes every item)
                if claims.taken.iter().any(|b| b.stride.iter().any(|s| *s > 1)) {
                    paths::hit(&paths::STRIDED_WHOLE);
                }
                continue;
            }
            if claims.diagonal {
                next.extend(
                    unjoined(&f, &claims.projections)
                        .inspect_err(|_| paths::hit(&paths::DIAGONAL))?,
                );
                continue;
            }
            let unit = |b: &StridedBox| b.stride.iter().all(|s| *s == 1);
            if claims.taken.iter().all(unit) {
                let boxes: Vec<BoxN> = claims
                    .taken
                    .iter()
                    .map(|b| (b.origin.clone(), b.count.clone()))
                    .collect();
                for (lo, size) in subtract(&f.dim, &boxes) {
                    next.push(f.sub(&lo, &size)?);
                }
            } else if claims.taken.len() == 1 {
                paths::hit(&paths::STRIDED_PARTIAL);
                for b in af(subtract_strided(&f.dim, &claims.taken[0]))? {
                    next.push(f.sub_strided(&b)?);
                }
            } else if let Some(rest) = bundle_routes
                .then(|| bundle::subtract_strided_many(&f.dim, &claims.taken))
                .flatten()
            {
                paths::hit(&paths::STRIDED_PARTIAL);
                for b in rest {
                    next.push(f.sub_strided(&b)?);
                }
            } else if let Some(boxes) = (bundle_routes && claims.projections.len() > 16)
                .then(|| {
                    claims
                        .bitmap
                        .take()
                        .flatten()
                        .or_else(|| {
                            let mut bmp = bundle::ClaimBitmap::new(&f.dim)?;
                            for ob in &claims.taken {
                                if !bmp.insert(ob) {
                                    return None;
                                }
                            }
                            Some(bmp)
                        })
                        .and_then(|bmp| bmp.unclaimed_boxes())
                })
                .flatten()
            {
                paths::hit(&paths::STRIDED_PARTIAL);
                for (lo, size) in boxes {
                    next.push(f.sub(&lo, &size)?);
                }
            } else {
                paths::hit(&paths::STRIDED_PARTIAL);
                next.extend(unjoined(&f, &claims.projections)?);
            }
        }
        open_joined.extend(built.finish_tagged());
        let joined_open_fams: Vec<Fam> = if bundle_routes && open_joined.len() >= 2 {
            bundle::bundle_families(open_joined.into_iter().map(|(f, _)| f).collect())
        } else {
            open_joined.into_iter().map(|(f, _)| f).collect()
        };
        let open_joined_count = joined_open_fams.len();
        next.extend(joined_open_fams);
        let next_len = next.len() + carried.len();
        if bundle_routes && (!round_closed_fams.is_empty() || !pending_closed_fams.is_empty()) {
            let bundled_closed = if round_closed_fams.is_empty() {
                bundle::bundle_families(pending_closed_fams)
            } else {
                if !pending_closed_fams.is_empty() {
                    round_closed_fams.extend(bundle::bundle_families(pending_closed_fams));
                }
                bundle::bundle_families(round_closed_fams)
            };
            for fam in bundled_closed {
                let idx = closed.insert(ClosedFamily::unassigned(fam), compact);
                packed_closed.push((idx, 0));
            }
        } else {
            packed_closed.sort_unstable_by_key(|&(_, order)| order);
        }
        #[cfg(test)]
        paths::PANEL_DIRECT_CLOSED_POINTS.with(|count| count.set(count.get() + direct_points));
        if let Some(started) = round_timing {
            super::super::stage_mark(
                &format!(
                    "chains panel round {round}: {} carried families and {} joined families from {joined} matches ({closed_fixed} fixed closures across {panel_families} panel families, {direct_points} checked in place)",
                    next_len - open_joined_count,
                    packed_closed.len() + open_joined_count
                ),
                started,
            );
        }
        closed
            .order
            .extend(packed_closed.into_iter().map(|(index, _)| index));
        changed.resize(next_len, true);
        keys.advance(next_len);
        inputs.next_round(next, carried, compact);
        fams = inputs;
    }
}

#[cfg(test)]
pub(super) fn join_panels(cx: &mut Cx, fams: Vec<Fam>) -> Result<Vec<Fam>> {
    let mut input = OrderedRoutes::default();
    for family in fams {
        input.push_unpacked(family);
    }
    let (mut closed, open) = join_panel_families(cx, input, false, false)?;
    Ok(closed
        .order
        .into_iter()
        .map(move |index| match index.location() {
            ClosedLocation::Affine(index) => closed.affine[index].take().unwrap().into_fam(),
            ClosedLocation::Fixed(_)
            | ClosedLocation::PointBlock(..)
            | ClosedLocation::PendingAffine(_)
            | ClosedLocation::PackedAffine(_) => {
                unreachable!("test oracle requests undiscarded families")
            }
        })
        .chain(open)
        .collect())
}

/// Reparameterize the entire strand, including retained panel ends and carrier hops.
pub(super) fn unjoined(family: &Fam, cuts: &[FamilyN]) -> Result<Vec<Fam>> {
    match projection::remainder(&family.dim, cuts) {
        Ok(pieces) => pieces
            .into_iter()
            .map(|piece| {
                let mut rest = family.map(&|column| comp(column, &piece.cols))?;
                rest.dim = piece.dim;
                Ok(rest)
            })
            .collect(),
        Err(err) => {
            let Some(mut bmp) = bundle::ClaimBitmap::new(&family.dim) else {
                return Err(err);
            };
            for cut in cuts {
                if !bmp.mark_family(cut) {
                    return Err(err);
                }
            }
            let Some(boxes) = bmp.unclaimed_boxes() else {
                return Err(err);
            };
            boxes
                .into_iter()
                .map(|(lo, size)| family.sub(&lo, &size))
                .collect()
        }
    }
}
