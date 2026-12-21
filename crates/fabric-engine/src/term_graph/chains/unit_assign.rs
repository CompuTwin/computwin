//! Closed-family failure-unit and lane progression assignment.
use super::*;

pub(super) fn hop_axis_tied(family: ClosedRoute<'_>, hop: ClosedHop<'_>, axis: usize) -> bool {
    family.dim()[axis] <= 1 || (0..hop.depth()).all(|col| hop.column(col).1[axis] == 0)
}

pub(super) fn route_class_cols(
    family: ClosedRoute<'_>,
    _tied: &[bool],
    hop: ClosedHop<'_>,
) -> FamilyN {
    let hop_tied: Vec<bool> = (0..family.dim().len())
        .map(|axis| hop_axis_tied(family, hop, axis))
        .collect();
    let dim = family
        .dim()
        .iter()
        .zip(&hop_tied)
        .map(|(&d, &t)| if t { 1 } else { d })
        .collect();
    let cols = (0..hop.depth())
        .map(|index| {
            let (base, coef) = hop.column(index);
            AffN {
                base,
                coef: coef
                    .iter()
                    .zip(&hop_tied)
                    .map(|(&v, &t)| if t { 0 } else { v })
                    .collect(),
            }
        })
        .collect();
    FamilyN::new(dim, cols)
}

/// A match of the classes of two families through one hop of each: the slots of the first family
/// and of the second as affine functions of the match's parameters `dimt`.
pub(super) struct ClassMatch {
    families: [usize; 2],
    dimt: Vec<u64>,
    source_rank: usize,
    slots: Vec<AffN>,
}

impl ClassMatch {
    pub(super) fn projection_from(&self, source: usize) -> MatchProjection<'_> {
        let [lower, upper] = self.families;
        let (left, right) = self.slots.split_at(self.source_rank);
        let (to, src, dst) = if source == lower {
            (upper, left, right)
        } else {
            debug_assert_eq!(source, upper);
            (lower, right, left)
        };
        MatchProjection {
            to,
            dimt: &self.dimt,
            src,
            dst,
        }
    }
}

pub(super) struct MatchProjection<'a> {
    to: usize,
    dimt: &'a [u64],
    src: &'a [AffN],
    dst: &'a [AffN],
}

impl MatchProjection<'_> {
    pub(super) fn shares_keys(&self, source: &AffN, destination: &AffN) -> bool {
        let project = |key: &AffN, positions: &[AffN], column: &dyn Fn(&AffN) -> i64| -> i128 {
            key.coef
                .iter()
                .zip(positions)
                .map(|(&coefficient, position)| {
                    i128::from(coefficient) * i128::from(column(position))
                })
                .sum()
        };
        let base = |column: &AffN| column.base;
        i128::from(source.base) + project(source, self.src, &base)
            == i128::from(destination.base) + project(destination, self.dst, &base)
            && self.dimt.iter().enumerate().all(|(axis, &extent)| {
                let step = |column: &AffN| column.coef[axis];
                extent == 1
                    || project(source, self.src, &step) == project(destination, self.dst, &step)
            })
    }
}

/// The key of the destination family's units as a function of its own box, when every class of
/// the destination is one class of the source (a one-to-one match): the source's key composed
/// with the match. `None` when the classes do not match one to one.
pub(super) fn align_apply(
    key_src: &AffN,
    m: &MatchProjection<'_>,
    dst_class_dim: &[u64],
) -> Result<Option<AffN>> {
    let (df, dg) = (m.src.len(), m.dst.len());
    if m.dimt.contains(&0) {
        return Ok(None);
    }
    // Each untied class axis of the destination follows one parameter with a unit step, over its
    // whole size. Extra parameters that vary only along tied axes must leave key_src invariant.
    let mut owner: Vec<Option<(usize, i64)>> = vec![None; m.dimt.len()];
    for x in 0..dg {
        if dst_class_dim[x] <= 1 {
            continue;
        }
        let a = &m.dst[x];
        let live: Vec<usize> = (0..m.dimt.len())
            .filter(|&y| m.dimt[y] > 1 && a.coef[y] != 0)
            .collect();
        match live.as_slice() {
            [y] if a.coef[*y].abs() == 1
                && m.dimt[*y] == dst_class_dim[x]
                && owner[*y].is_none() =>
            {
                owner[*y] = Some((x, a.coef[*y]));
            }
            _ => {
                paths::hit(&paths::UNIT_PIECES);
                return Ok(None);
            }
        }
    }
    // key_dst(i_dst) = key_src(i_src(t(i_dst))), t_y = c * (i_dst[x] - base_x).
    let mut base = key_src.base as i128;
    let mut coef = vec![0i128; dg];
    for w in 0..df {
        base += key_src.coef[w] as i128 * m.src[w].base as i128;
    }
    for (y, o) in owner.iter().enumerate() {
        let slope: i128 = (0..df)
            .map(|w| key_src.coef[w] as i128 * m.src[w].coef[y] as i128)
            .sum();
        match o {
            Some((x, c)) => {
                coef[*x] += slope * *c as i128;
                base -= slope * *c as i128 * m.dst[*x].base as i128;
            }
            None => {
                if m.dimt[y] > 1 && slope != 0 {
                    paths::hit(&paths::UNIT_NONBIJECTIVE);
                    return Ok(None);
                }
            }
        }
    }
    paths::hit(&paths::UNITS_ALIGNED);
    Ok(Some(AffN {
        base: narrow(base)?,
        coef: coef.into_iter().map(narrow).collect::<Result<_>>()?,
    }))
}

/// The unit of each closed family of a term. Links that share a cable cell are one unit. Within
/// a family the axes along which any cable cell is the same tie the items into one unit (the
/// lanes of a cable); a unit is named by the cell of one carrier hop (the lowest part type) at
/// the tied origin, numbered row-major over the extents of the carriers of the term, so families
/// that cross the same carrier cell carry the same key. A family whose classes match the classes
/// of an earlier family through any pair of hops (one part, one to one) takes that family's key
/// through the match, so units that join through a different cable than the carrier are one.
/// The lane is the position along the tied axes. `next_key` is the first free unit key.
pub(super) type UnitCuts = BTreeMap<usize, BTreeMap<usize, BTreeSet<u64>>>;
pub(super) type UnitKeys = Vec<UnitEntry>;

/// The route supplies the rank of constant assignments. Keep any nonzero
/// coefficient, including coefficients on singleton axes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct UnitEntry {
    pub(super) bases: [i64; 2],
    pub(super) coefficients: Option<Box<[Vec<i64>; 2]>>,
}

impl UnitEntry {
    pub(super) fn new(link: AffN, lane: AffN) -> Self {
        let bases = [link.base, lane.base];
        let coefficients = [link.coef, lane.coef];
        let coefficients = coefficients
            .iter()
            .flatten()
            .any(|&value| value != 0)
            .then(|| Box::new(coefficients));
        Self {
            bases,
            coefficients,
        }
    }

    pub(super) fn column(&self, index: usize, rank: usize) -> AffN {
        let coef = self
            .coefficients
            .as_ref()
            .map_or_else(|| vec![0; rank], |cols| cols[index].clone());
        AffN {
            base: self.bases[index],
            coef,
        }
    }

    pub(super) fn unit(&self) -> (i64, i64) {
        (self.bases[0], self.bases[1])
    }
}

pub(super) fn assign_closed_units(
    families: &mut ClosedFamilies,
    next_key: &mut i64,
) -> Result<UnitKeys> {
    assign_closed_units_with_strategy(families, next_key, true, true)
}

pub(super) fn assign_closed_units_with_strategy(
    families: &mut ClosedFamilies,
    next_key: &mut i64,
    mut reuse: bool,
    mut partition_initial: bool,
) -> Result<UnitKeys> {
    loop {
        let mut after = *next_key;
        let mut partition = None;
        let mut result = None;
        if partition_initial
            && families
                .iter()
                .any(|route| route.dim().iter().any(|&n| n > 1))
        {
            if let Ok(proof) = unit_contacts::prepare(families) {
                let largest = proof.largest();
                if largest > 1 && largest < families.len() {
                    result = assign_partitioned_units(families, &mut after, &proof).ok();
                }
                partition = Some(proof);
            }
        }
        partition_initial = false;
        let (units, cuts, extent) = if let Some(result) = result {
            result
        } else {
            after = *next_key;
            assign_unit_pass(UnitFamilies::all(families), &mut after, None)?
        };
        if cuts.is_empty() {
            *next_key = after;
            return Ok(units);
        }
        let affected = if reuse {
            // If the guarded subset replay fails, resume the ordinary full
            // passes without paying for repeated partition attempts.
            reuse = false;
            let marked = match partition.as_ref() {
                Some(proof) => Ok(proof.affected(&cuts)),
                None => unit_contacts::affected(families, &cuts),
            };
            match marked {
                Ok(marked) if marked.iter().any(|&point| !point) => Some(marked),
                Err(error) if std::env::var_os("COMPUTWIN_PROFILE_UNIT_CONTACTS").is_some() => {
                    eprintln!("A2C_UNIT_CONTACTS unavailable: {error}");
                    None
                }
                _ => None,
            }
        } else {
            None
        };
        drop(partition);
        let selected = refine_closed_order(families, cuts, affected.as_deref())?;
        let Some(affected) = affected else { continue };
        // Recompute the canonical global extent before reusing even a
        // single key, including any offset of a later cable depth.
        if !carrier_extents(UnitFamilies::all(families)).is_ok_and(|current| current == extent) {
            continue;
        }
        let mut partial_after = *next_key;
        let view = UnitFamilies {
            families,
            selected: Some(&selected),
        };
        let Ok((partial, remaining, _)) = assign_unit_pass(view, &mut partial_after, Some(&extent))
        else {
            continue;
        };
        if !remaining.is_empty() || partial_after != after {
            continue;
        }
        let mut units = units;
        units.reserve_exact(families.len() - units.len());
        units.resize_with(families.len(), UnitEntry::default);
        let mut changed = selected.into_iter().zip(partial).rev().peekable();
        let mut unchanged = affected
            .into_iter()
            .enumerate()
            .rev()
            .filter_map(|(index, marked)| (!marked).then_some(index));
        // A cut only adds slots. Merging backwards leaves every unread
        // assignment at its original index and reuses the existing table.
        for index in (0..families.len()).rev() {
            if changed.peek().is_some_and(|(next, _)| *next == index) {
                units[index] = changed.next().unwrap().1;
            } else {
                let previous = unchanged.next().unwrap();
                debug_assert!(previous <= index);
                units.swap(previous, index);
            }
        }
        *next_key = after;
        return Ok(units);
    }
}

/// Build the split geometry in the original family order, then expand the
/// ordinal list from the end. Only the replacements need separate storage.
pub(super) fn refine_closed_order(
    families: &mut ClosedFamilies,
    cuts: UnitCuts,
    affected: Option<&[bool]>,
) -> Result<Vec<usize>> {
    let mut order = std::mem::take(&mut families.order);
    let old_len = order.len();
    let mut replacements = Vec::with_capacity(cuts.len());
    let mut pieces = Vec::new();
    let mut selected = Vec::new();
    let mut previous = 0;
    let mut added = 0;
    for (index, axes) in cuts.into_iter().take_while(|(index, _)| *index < old_len) {
        if let Some(marked) = affected {
            selected.extend((previous..index).filter(|&i| marked[i]).map(|i| i + added));
        }
        let slot = order[index];
        let family = match slot.location() {
            ClosedLocation::Affine(slot) => families.take_affine(slot),
            ClosedLocation::PendingAffine(slot) => families.take_packed_affine(slot),
            _ => unreachable!("only a variable route can split during unit assignment"),
        }
        .into_fam();
        let mut regions = vec![(vec![0; family.dim.len()], family.dim.clone())];
        for (axis, breaks) in axes {
            regions = regions
                .into_iter()
                .flat_map(|(lo, size)| {
                    let mut start = 0;
                    breaks
                        .iter()
                        .copied()
                        .chain(std::iter::once(family.dim[axis]))
                        .map(|end| {
                            let (mut lo, mut size) = (lo.clone(), size.clone());
                            lo[axis] = start;
                            size[axis] = end - start;
                            start = end;
                            (lo, size)
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
        }
        let start = pieces.len();
        for (lo, size) in regions {
            pieces.push(families.insert(ClosedFamily::unassigned(family.sub(&lo, &size)?), true));
        }
        let count = pieces.len() - start;
        replacements.push((index, start..pieces.len()));
        if affected.is_some() {
            selected.extend(index + added..index + added + count);
        }
        added += count - 1;
        previous = index + 1;
    }
    if let Some(marked) = affected {
        selected.extend(
            (previous..old_len)
                .filter(|&i| marked[i])
                .map(|i| i + added),
        );
    }

    order.reserve_exact(added);
    order.resize(old_len + added, ClosedIndex::fixed(0));
    let mut source = old_len;
    let mut destination = order.len();
    for (index, replacement) in replacements.into_iter().rev() {
        let unchanged = index + 1..source;
        destination -= unchanged.len();
        order.copy_within(unchanged, destination);
        source = index;
        destination -= replacement.len();
        order[destination..destination + replacement.len()].copy_from_slice(&pieces[replacement]);
    }
    debug_assert_eq!(destination, source);
    families.order = order;
    Ok(selected)
}

pub(super) fn assign_partitioned_units(
    families: &ClosedFamilies,
    next_key: &mut i64,
    partition: &unit_contacts::Partition,
) -> Result<(UnitKeys, UnitCuts, CarrierExtents)> {
    let profile = fabric_model::stage_timing::enabled().then(std::time::Instant::now);
    let extent = carrier_extents(UnitFamilies::all(families))?;
    let order = partition.ordered();
    let mut units = Vec::with_capacity(families.len());
    units.resize_with(families.len(), UnitEntry::default);
    let mut cuts = UnitCuts::new();
    let start = *next_key;
    let solve = |group: &[u32]| -> Result<_> {
        let selected: Vec<_> = group.iter().map(|&index| index as usize).collect();
        let mut after = start;
        let (keys, split, _) = assign_unit_pass(
            UnitFamilies {
                families,
                selected: Some(&selected),
            },
            &mut after,
            Some(&extent),
        )?;
        Ok((keys, split, after))
    };
    let mut record = |group: &[u32], (keys, split, after): (UnitKeys, UnitCuts, i64)| {
        for (&index, unit) in group.iter().zip(keys) {
            units[index as usize] = unit;
        }
        for (index, axes) in split {
            cuts.insert(group[index] as usize, axes);
        }
        *next_key = after;
    };
    let groups: Vec<_> = order
        .chunk_by(|&a, &b| partition.root(a as usize) == partition.root(b as usize))
        .collect();
    let count = groups.len();
    let largest = partition.largest();
    // Each contact component uses the same global key extents. Keep a
    // bounded number of small joins live together and apply them in order.
    let workers = if count >= 8 && (16_384..=131_072).contains(&largest) {
        4
    } else {
        1
    };
    with_unit_contact_workers(workers, || {
        for batch in groups.chunks(workers) {
            if let [group] = batch {
                record(group, solve(group)?);
            } else {
                let solved = solve_unit_batch(batch, &solve);
                for (group, result) in batch.iter().zip(solved) {
                    record(group, result?);
                }
            }
        }
        Ok::<_, anyhow::Error>(())
    })?;
    if let Some(started) = profile {
        super::super::stage_mark(
            &format!(
                "chains unit contact components: {} families in {count} groups, largest {largest}, batch size {workers}",
                families.len()
            ),
            started,
        );
    }
    Ok((units, cuts, extent))
}

pub(super) fn with_unit_contact_workers<T: Send>(
    width: usize,
    assign: impl FnOnce() -> T + Send,
) -> T {
    if width == 1 || rayon::current_num_threads() <= width {
        return assign();
    }
    // Reuse the workers across waves so the join scratch does not accumulate
    // in new worker arenas as successive waves are stolen by the ambient pool.
    match rayon::ThreadPoolBuilder::new()
        .num_threads(width)
        .thread_name(|index| format!("unit-contact-{index}"))
        .build()
    {
        Ok(pool) => pool.install(assign),
        Err(_) => assign(),
    }
}

pub(super) fn solve_unit_batch<T: Send>(
    batch: &[&[u32]],
    solve: &(impl Fn(&[u32]) -> T + Sync),
) -> Vec<T> {
    batch.par_iter().map(|group| solve(group)).collect()
}

#[cfg(test)]
pub(super) fn assign_units(
    families: Vec<Fam>,
    next_key: &mut i64,
) -> Result<(Vec<Fam>, Vec<(AffN, AffN)>)> {
    let mut closed = ClosedFamilies::default();
    for family in families {
        closed.push(ClosedFamily::unassigned(family), false);
    }
    let units = assign_closed_units(&mut closed, next_key)?;
    let units = units
        .into_iter()
        .zip(closed.iter())
        .map(|(unit, route)| {
            let rank = route.dim().len();
            (unit.column(0, rank), unit.column(1, rank))
        })
        .collect();
    Ok((
        closed
            .iter()
            .map(|r| r.family().into_owned().into_fam())
            .collect(),
        units,
    ))
}

pub(super) type CarrierExtents = BTreeMap<usize, Vec<(i64, i64)>>;

#[derive(Clone, Copy)]
pub(super) struct UnitFamilies<'a> {
    families: &'a ClosedFamilies,
    selected: Option<&'a [usize]>,
}

impl<'a> UnitFamilies<'a> {
    pub(super) fn all(families: &'a ClosedFamilies) -> Self {
        Self {
            families,
            selected: None,
        }
    }

    pub(super) fn len(self) -> usize {
        self.selected
            .map_or(self.families.len(), |selected| selected.len())
    }

    pub(super) fn get(self, index: usize) -> ClosedRoute<'a> {
        self.families
            .get(self.selected.map_or(index, |selected| selected[index]))
    }

    pub(super) fn iter(self) -> impl Iterator<Item = ClosedRoute<'a>> {
        (0..self.len()).map(move |index| self.get(index))
    }
}

pub(super) fn class_carrier(f: ClosedRoute<'_>, all: &mut Vec<bool>) -> Result<usize> {
    let mut best: Option<(usize, TermKey)> = None;
    all.clear();
    all.resize(f.dim().len(), false);
    for (i, h) in f.hops().enumerate().filter(|(_, h)| h.kind().1) {
        for (x, extent) in f.dim().iter().enumerate() {
            all[x] |= *extent > 1 && (0..h.depth()).all(|i| h.column(i).1[x] == 0);
        }
        if best.map_or(true, |(_, bty)| h.kind().0 < bty) {
            best = Some((i, h.kind().0));
        }
    }
    let Some((i, _)) = best else {
        bail!("a closed link crosses no cable cell");
    };
    Ok(i)
}

pub(super) fn include_carrier_extent(
    extent: &mut CarrierExtents,
    f: ClosedRoute<'_>,
    carrier: usize,
    tied: &[bool],
    class_dim: &mut Vec<u64>,
) -> Result<()> {
    let path = f.hop(carrier);
    let e = extent
        .entry(path.depth())
        .or_insert_with(|| vec![(i64::MAX, i64::MIN); path.depth()]);
    class_dim.clear();
    class_dim.extend(f.dim().iter().zip(tied).map(
        |(&extent, &lane)| {
            if lane {
                1
            } else {
                extent
            }
        },
    ));
    for (t, extent) in e.iter_mut().enumerate() {
        let (lo, hi) = af(path.column_bounds(t, &class_dim))?.expect("a non-empty box");
        *extent = (extent.0.min(lo), extent.1.max(hi));
    }
    Ok(())
}

pub(super) fn carrier_extents(families: UnitFamilies<'_>) -> Result<CarrierExtents> {
    let mut extent = BTreeMap::new();
    let mut tied = Vec::new();
    let mut class_dim = Vec::new();
    for family in families.iter() {
        let carrier = class_carrier(family, &mut tied)?;
        include_carrier_extent(&mut extent, family, carrier, &tied, &mut class_dim)?;
    }
    Ok(extent)
}

pub(super) fn assign_unit_pass(
    fams: UnitFamilies<'_>,
    next_key: &mut i64,
    global_extent: Option<&CarrierExtents>,
) -> Result<(UnitKeys, UnitCuts, CarrierExtents)> {
    #[cfg(test)]
    {
        paths::UNIT_JOIN_FAMILIES.with(|count| count.set(count.get() + fams.len()));
        paths::UNIT_JOIN_PEAK_FAMILIES.with(|peak| peak.set(peak.get().max(fams.len())));
    }
    let profile =
        (fams.len() >= 4096 && fabric_model::stage_timing::enabled()).then(std::time::Instant::now);
    let mut carrier = Vec::with_capacity(fams.len());
    let mut tied = unit_adjacency::TiedAxes::new(fams.len());
    let mut extent = global_extent.cloned().unwrap_or_default();
    let mut class_dim = Vec::new();
    let mut all = Vec::new();
    for f in fams.iter() {
        let c = class_carrier(f, &mut all)?;
        if global_extent.is_none() {
            include_carrier_extent(&mut extent, f, c, &all, &mut class_dim)?;
        }
        carrier.push(c);
        tied.push(&all);
    }
    let mut first: BTreeMap<usize, i64> = BTreeMap::new();
    for (depth, e) in &extent {
        let mut size: i128 = 1;
        for (lo, hi) in e {
            size *= (*hi as i128 - *lo as i128) + 1;
        }
        first.insert(*depth, *next_key);
        *next_key = narrow(*next_key as i128 + size)?;
    }
    let mut keys: Vec<AffN> = Vec::with_capacity(fams.len());
    for (n, f) in fams.iter().enumerate() {
        let path = f.hop(carrier[n]);
        let e = &extent[&path.depth()];
        let d = f.dim().len();
        let mut base = first[&path.depth()] as i128;
        let mut coef = vec![0i128; d];
        let mut stride: i128 = 1;
        for t in (0..path.depth()).rev() {
            let (value, coefficients) = path.column(t);
            base += (value as i128 - e[t].0 as i128) * stride;
            for x in 0..d {
                if !tied[n][x] {
                    coef[x] += coefficients[x] as i128 * stride;
                }
            }
            stride *= (e[t].1 as i128 - e[t].0 as i128) + 1;
        }
        keys.push(AffN {
            base: narrow(base)?,
            coef: coef.into_iter().map(narrow).collect::<Result<_>>()?,
        });
        paths::hit(&paths::UNITS_BY_CARRIER);
    }
    if let Some(started) = profile {
        super::super::stage_mark(
            &format!("chains unit carrier keys: {} families", fams.len()),
            started,
        );
    }
    // The classes of two families that share a cable cell are one unit: join the class columns
    // of every cable hop of every family (one join per path depth), then walk the matches from
    // the lowest family of each component, giving every family the key of its root through the
    // matches. Both adjacency entries reference the same coordinate record.
    let mut class_matches = Vec::new();
    #[cfg(test)]
    let mut accepted_matches = 0;
    let mut fixed_pairs = Vec::new();
    let mut by_depth: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
    for (n, f) in fams.iter().enumerate() {
        for (i, h) in f.hops().enumerate() {
            if h.kind().1 {
                by_depth.entry(h.depth()).or_default().push((n, i));
            }
        }
    }
    for (depth, mut list) in by_depth {
        let point_hop = |n: usize, hop_idx: usize| {
            let fam = fams.get(n);
            let hop = fam.hop(hop_idx);
            fam.dim()
                .iter()
                .zip(&tied[n])
                .all(|(&extent, &lane)| extent == 1 || lane)
                && (0..fam.dim().len()).all(|axis| hop_axis_tied(fam, hop, axis))
        };
        let uses = list.len();
        let all_fixed = list.iter().all(|&(n, i)| point_hop(n, i));
        {
            // A fixed class has just one cable cell at this depth. Its
            // first use represents the others in joins against ranges too.
            // The star preserves connectivity without materializing the
            // repeated point-to-point and point-to-range intersections.
            let mut first: HashMap<Vec<i64>, usize> = HashMap::new();
            let mut path = Vec::new();
            list.retain(|&(family, hop)| {
                if !point_hop(family, hop) {
                    return true;
                }
                path.clear();
                let hop = fams.get(family).hop(hop);
                path.extend((0..hop.depth()).map(|index| hop.column(index).0));
                if let Some(&owner) = first.get(path.as_slice()) {
                    if owner != family {
                        fixed_pairs.push([owner, family]);
                    }
                    false
                } else {
                    first.insert(path.clone(), family);
                    true
                }
            });
        }
        if all_fixed {
            if let Some(started) = profile {
                super::super::stage_mark(
                    &format!(
                        "chains unit fixed depth {depth}: {uses} cable uses at {} paths",
                        list.len()
                    ),
                    started,
                );
            }
            continue;
        }
        if let Some(started) = profile {
            super::super::stage_mark(
                &format!(
                    "chains unit mixed depth {depth}: {uses} cable uses, {} join inputs",
                    list.len()
                ),
                started,
            );
        }
        let keys: Vec<FamilyN> = list
            .iter()
            .map(|(n, i)| route_class_cols(fams.get(*n), &tied[*n], fams.get(*n).hop(*i)))
            .collect();
        // The affine join visits (left, right) in index order. The list
        // stays ordered by family and hop, so the first usable hop pair
        // still wins without collecting every intersection at this depth.
        let keep = |a: usize, b: usize, matched: Option<MatchD>| -> Result<()> {
            let Some(matched) = matched else {
                paths::hit(&paths::UNIT_PIECES);
                return Ok(());
            };
            let (fa, fb) = (list[a].0, list[b].0);
            let (dimt, slots) = reparam(&matched)?;
            class_matches.push(ClassMatch {
                families: [fa, fb],
                dimt,
                source_rank: fams.get(fa).dim().len(),
                slots,
            });
            #[cfg(test)]
            {
                accepted_matches += 1;
            }
            Ok(())
        };
        try_for_each_first_unique_group_join_n(&keys, |index| list[index].0, keep)?;
        if let Some(started) = profile {
            super::super::stage_mark(&format!("chains unit mixed depth {depth} matched"), started);
        }
    }
    #[cfg(test)]
    paths::UNIT_MATCH_PROJECTIONS.with(|n| {
        let (hits, records) = n.get();
        n.set((hits + accepted_matches, records + class_matches.len()));
    });
    let fixed_neighbors = unit_adjacency::Adjacency::new(
        fams.len(),
        fixed_pairs.iter().flat_map(|&[a, b]| [(a, b), (b, a)]),
    );
    drop(fixed_pairs);
    let adj = unit_adjacency::Adjacency::new(
        fams.len(),
        class_matches
            .iter()
            .enumerate()
            .flat_map(|(index, row)| row.families.map(|family| (family, index))),
    );
    let mut visited = vec![false; fams.len()];
    let mut queue = std::collections::VecDeque::new();
    for root in 0..fams.len() {
        if visited[root] {
            continue;
        }
        visited[root] = true;
        queue.push_back(root);
        while let Some(u) = queue.pop_front() {
            for &to in &fixed_neighbors[u] {
                if !visited[to] {
                    keys[to].base = keys[u].base;
                    keys[to].coef.fill(0);
                    visited[to] = true;
                    queue.push_back(to);
                }
            }
            for &index in &adj[u] {
                let m = class_matches[index].projection_from(u);
                if visited[m.to] {
                    continue;
                }
                // The class dims of the destination through its first cable hop.
                let dst_dim = fams
                    .get(m.to)
                    .dim()
                    .iter()
                    .zip(&tied[m.to])
                    .map(|(d, t)| if *t { 1 } else { *d })
                    .collect::<Vec<_>>();
                if let Some(k) = align_apply(&keys[u], &m, &dst_dim)? {
                    keys[m.to] = k;
                    visited[m.to] = true;
                    queue.push_back(m.to);
                }
            }
        }
    }
    drop(adj);
    drop(fixed_neighbors);
    // A key can be composed through a whole class match. Where only part of a
    // box shares a cable and the keys still disagree, separate the overlap.
    // Projected rectangular cuts keep all tied axes of the cable's lanes.
    let mut cuts = UnitCuts::new();
    for class_match in &class_matches {
        let from = class_match.families[0];
        let m = class_match.projection_from(from);
        if m.shares_keys(&keys[from], &keys[m.to]) {
            continue;
        }
        for (index, positions) in [(from, m.src), (m.to, m.dst)] {
            let Ok(overlap) = consumed_box(positions, m.dimt) else {
                continue;
            };
            if overlap.stride.iter().any(|&stride| stride != 1) {
                continue;
            }
            for (axis, &extent) in fams.get(index).dim().iter().enumerate() {
                if tied[index][axis] {
                    continue;
                }
                let start = overlap.origin[axis];
                let end = start + overlap.count[axis];
                for bound in [start, end].into_iter().filter(|&p| 0 < p && p < extent) {
                    cuts.entry(index)
                        .or_default()
                        .entry(axis)
                        .or_default()
                        .insert(bound);
                }
            }
        }
    }
    drop(class_matches);
    let mut out = Vec::with_capacity(fams.len());
    for (n, (f, key)) in fams.iter().zip(keys).enumerate() {
        let d = f.dim().len();
        let mut lane = vec![0i64; d];
        let mut lanes = 1i64;
        for x in 0..d {
            if tied[n][x] {
                lane[x] = lanes;
                lanes *= f.dim()[x] as i64;
            }
        }
        out.push(UnitEntry::new(
            key,
            AffN {
                base: 0,
                coef: lane,
            },
        ));
    }
    Ok((out, cuts, extent))
}
