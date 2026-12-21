//! Factored route geometry on declared child placement axes.
//!
//! Legacy slices retain their original order and affine storage shape. A native
//! consumer that works over route bodies may use the checked boxes instead.

use super::{ChainEnd, ClosedFamily, Hop};
use fabric_model::{
    affine::{AffN, AffineError},
    normalized::{Cell, Model, TermKey},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
};

pub(in crate::term_graph) struct NativeFamilies<'a> {
    legacy: &'a [ClosedFamily],
    direct: OrderedProjection,
    nested: Option<Vec<RepeatedFamily>>,
}

/// Exact original writer visits into the shared geometry of each declaration.
#[derive(Default)]
pub(super) struct OrderedProjection {
    repeated: BTreeMap<usize, RepeatedFamily>,
    replaced: Vec<Option<Projection>>,
    nested: Option<NestedWriter>,
}

pub(in crate::term_graph) enum NativeFamily<'a> {
    Affine(&'a ClosedFamily),
    Repeated(&'a NativeClosedFamily),
}

/// One closed route body over its declared axes. The identity columns
/// retain the original cable contact's unit and lane election.
pub struct NativeClosedFamily {
    pub dim: Vec<u64>,
    pub a: ChainEnd,
    pub b: ChainEnd,
    pub hops: Vec<Hop>,
    identity: RouteIdentity,
}

type RepeatedFamily = NativeClosedFamily;

enum RouteIdentity {
    Affine([AffN; 2]),
    FirstAndTail { first: [AffN; 2], tail: [AffN; 2] },
}

impl From<ClosedFamily> for NativeClosedFamily {
    fn from(family: ClosedFamily) -> Self {
        Self {
            dim: family.dim,
            a: family.a,
            b: family.b,
            hops: family.hops,
            identity: RouteIdentity::Affine([family.link, family.lane]),
        }
    }
}

impl NativeClosedFamily {
    pub fn uses(&self) -> u128 {
        self.dim.iter().map(|&n| u128::from(n)).product()
    }
}

#[derive(Clone, Copy)]
struct ChildAxis {
    first: i64,
    stride: i64,
    count: usize,
}

/// One original affine row, with the placement interval it covers.
/// Its geometry and writer ordinal stay in the original source list.
#[derive(Clone, Copy)]
struct Slice {
    ordinal: usize,
    start: u64,
    count: u64,
    axis: Option<usize>,
    origin: u64,
    reversed: bool,
}

#[derive(Clone, Copy)]
struct Projection {
    first_ordinal: usize,
    slice: Slice,
}

impl Slice {
    fn column(self, col: &AffN) -> ColumnSlice<'_> {
        let delta = self.axis.map_or(0, |axis| i128::from(col.coef[axis]));
        ColumnSlice {
            base: i128::from(col.base) + i128::from(self.origin) * delta,
            coef: &col.coef,
            count: self.count,
            step: if self.reversed { -delta } else { delta },
        }
    }
}

#[derive(Clone, Copy)]
struct ColumnSlice<'a> {
    base: i128,
    coef: &'a [i64],
    count: u64,
    step: i128,
}

impl ColumnSlice<'_> {
    fn after_first(self) -> Option<Self> {
        let base = self.base.checked_add(self.step)?;
        Some(Self {
            base,
            count: self.count - 1,
            ..self
        })
    }
}

#[derive(PartialEq, Eq, Hash)]
struct Anchor {
    child: TermKey,
    terminal: TermKey,
    dim: Vec<u64>,
    suffix: Vec<AffN>,
}

impl<'a> NativeFamilies<'a> {
    pub(in crate::term_graph) fn take(
        model: &Model,
        owner: TermKey,
        legacy: Vec<ClosedFamily>,
    ) -> Vec<NativeClosedFamily> {
        let NativeFamilies {
            direct:
                OrderedProjection {
                    mut repeated,
                    replaced,
                    ..
                },
            nested,
            ..
        } = NativeFamilies::from_model(model, owner, &legacy);
        if let Some(families) = nested {
            return families;
        }
        legacy
            .into_iter()
            .enumerate()
            .filter_map(|(index, row)| {
                if let Some(family) = repeated.remove(&index) {
                    Some(family)
                } else if replaced.get(index).is_some_and(Option::is_some) {
                    None
                } else {
                    Some(row.into())
                }
            })
            .collect()
    }

    pub(in crate::term_graph) fn from_model(
        model: &Model,
        owner: TermKey,
        legacy: &'a [ClosedFamily],
    ) -> Self {
        let mut view = Self::from_declared_cells(model.cells_of(owner), legacy);
        if view.direct.repeated.is_empty() {
            view.nested = prove_nested_axis(
                model,
                owner,
                legacy.len(),
                |i| Cow::Borrowed(&legacy[i]),
                |_, _, _| Some(()),
            );
        }
        view
    }

    pub(in crate::term_graph) fn from_declared_cells(
        cells: &[Cell<TermKey>],
        legacy: &'a [ClosedFamily],
    ) -> Self {
        let direct =
            OrderedProjection::build(cells, legacy.len(), |row| Cow::Borrowed(&legacy[row]));
        Self {
            legacy,
            direct,
            nested: None,
        }
    }

    /// Recover the lane column in a legacy row's exact original rank.
    /// Consumers that allocate names or project lane cuts keep those rows in
    /// source order even when their shared geometry has been factored.
    pub(in crate::term_graph) fn ordered_lane(
        &self,
        ordinal: usize,
    ) -> Result<Cow<'_, AffN>, AffineError> {
        let original = &self.legacy[ordinal].lane;
        let Some((body, slice)) = self.direct.row(ordinal) else {
            return Ok(Cow::Borrowed(original));
        };
        Ok(Cow::Owned(body.project_identity(slice, original, 1)?))
    }

    pub(in crate::term_graph) fn iter(&self) -> impl Iterator<Item = NativeFamily<'_>> {
        self.nested
            .iter()
            .flatten()
            .map(NativeFamily::Repeated)
            .chain(
                self.legacy
                    .iter()
                    .enumerate()
                    .filter_map(|(index, family)| {
                        if self.nested.is_some() {
                            None
                        } else if let Some(repeated) = self.direct.repeated.get(&index) {
                            Some(NativeFamily::Repeated(repeated))
                        } else if self.direct.replaced.get(index).is_some_and(Option::is_some) {
                            None
                        } else {
                            Some(NativeFamily::Affine(family))
                        }
                    }),
            )
    }
}

impl OrderedProjection {
    pub(super) fn for_writer<'a>(
        model: &Model,
        term: TermKey,
        single_donor: bool,
        count: usize,
        read: impl Fn(usize) -> Cow<'a, ClosedFamily>,
    ) -> Self {
        let started = fabric_model::stage_timing::enabled().then(std::time::Instant::now);
        if single_donor {
            if let Some(nested) = NestedWriter::prove(model, term, count, &read) {
                if let Some(started) = started {
                    super::super::stage_mark(
                        &format!(
                            "chains writer term {}: {} nested bodies, {count} projections",
                            term.0,
                            nested.bodies.len()
                        ),
                        started,
                    );
                }
                return Self {
                    nested: Some(nested),
                    ..Self::default()
                };
            }
        }
        let cells = model.cells_of(term);
        let mut seen = BTreeMap::new();
        let interleaved = cells.iter().enumerate().any(|(index, cell)| {
            !cell.source.is_empty()
                && cell.name.contains('[')
                && seen
                    .insert((cell.child, &cell.source), index)
                    .is_some_and(|previous| previous + 1 < index)
        });
        if !interleaved {
            return Self::default();
        }
        let proof = Self::build(cells, count, read);
        if let Some(started) = started {
            super::super::stage_mark(
                &format!(
                    "chains writer term {}: {} declared bodies, {count} ordered rows",
                    term.0,
                    proof.repeated.len()
                ),
                started,
            );
        }
        proof
    }

    fn build<'a>(
        cells: &[Cell<TermKey>],
        count: usize,
        read: impl Fn(usize) -> Cow<'a, ClosedFamily>,
    ) -> Self {
        let mut slots = BTreeMap::<_, Vec<_>>::new();
        let mut declarations = BTreeMap::new();
        for (ordinal, cell) in cells.iter().enumerate() {
            slots.entry(cell.child).or_default().push(ordinal);
            if !cell.source.is_empty() && cell.name.contains('[') {
                declarations
                    .entry((&cell.source, &cell.original_module))
                    .and_modify(|(first_child, variants)| *variants |= *first_child != cell.child)
                    .or_insert((cell.child, false));
            }
        }
        let axes: BTreeMap<_, _> = slots
            .into_iter()
            .filter_map(|(child, slots)| {
                let &[first, ref rest @ ..] = slots.as_slice() else {
                    return None;
                };
                let step = match rest.first() {
                    Some(&second) => second - first,
                    None => {
                        // A parameterized generate declaration can place a
                        // single member of each specialization at its
                        // smallest extent. Retain its declared placement axis.
                        let cell = &cells[first];
                        if !declarations
                            .get(&(&cell.source, &cell.original_module))
                            .is_some_and(|&(_, variants)| variants)
                        {
                            return None;
                        }
                        1
                    }
                };
                slots
                    .windows(2)
                    .all(|pair| pair[1] - pair[0] == step)
                    .then_some({
                        (
                            child,
                            ChildAxis {
                                first: i64::try_from(first).ok()?,
                                stride: i64::try_from(step).ok()?,
                                count: slots.len(),
                            },
                        )
                    })
            })
            .collect();
        let mut result = Self::default();
        if axes.is_empty() {
            return result;
        }

        let mut groups = HashMap::<Anchor, Vec<Slice>>::new();
        for ordinal in 0..count {
            let family = read(ordinal);
            let Some(cell) = family.a.comps.first() else {
                continue;
            };
            let Some(placement) = usize::try_from(cell.base).ok().and_then(|i| cells.get(i)) else {
                continue;
            };
            let Some(axis) = axes.get(&placement.child) else {
                continue;
            };
            let Some((slice, dim)) = prove_slice(ordinal, &family, *axis) else {
                continue;
            };
            let suffix = family.a.comps[1..]
                .iter()
                .chain(std::iter::once(&family.a.pin))
                .map(|col| AffN {
                    base: col.base,
                    coef: inner_coefficients(&dim, &col.coef).collect(),
                })
                .collect();
            let anchor = Anchor {
                child: placement.child,
                terminal: family.a.ty,
                dim,
                suffix,
            };
            groups.entry(anchor).or_default().push(slice);
        }

        for (anchor, mut group) in groups {
            let axis = axes[&anchor.child];
            group.sort_unstable_by_key(|slice| slice.start);
            let mut next = 0;
            if group.iter().any(|slice| {
                if slice.start != next {
                    return true;
                }
                next += slice.count;
                false
            }) || next != axis.count as u64
            {
                continue;
            }
            let rows: Vec<_> = group
                .iter()
                .map(|&slice| (slice, read(slice.ordinal)))
                .collect();
            let references: Vec<_> = rows
                .iter()
                .map(|(slice, row)| (*slice, row.as_ref()))
                .collect();
            let Some(repeated) = RepeatedFamily::prove(&anchor.dim, next, &references) else {
                continue;
            };
            let first = group.iter().map(|slice| slice.ordinal).min().unwrap();
            if result.replaced.is_empty() {
                result.replaced.resize(count, None);
            }
            for slice in group {
                result.replaced[slice.ordinal] = Some(Projection {
                    first_ordinal: first,
                    slice,
                });
            }
            result.repeated.insert(first, repeated);
        }
        result
    }

    fn row(&self, ordinal: usize) -> Option<(&RepeatedFamily, Slice)> {
        let projection = self.replaced.get(ordinal).copied().flatten()?;
        Some((&self.repeated[&projection.first_ordinal], projection.slice))
    }

    pub(super) fn at(
        &self,
        ordinal: usize,
        read: impl FnOnce() -> ClosedFamily,
    ) -> Result<Option<ClosedFamily>, AffineError> {
        if let Some(nested) = &self.nested {
            return Ok(Some(nested.project(ordinal, read())?));
        }
        let Some((body, slice)) = self.row(ordinal) else {
            return Ok(None);
        };
        Ok(Some(body.project_row(slice, read())?))
    }
}

impl NativeFamily<'_> {
    pub(in crate::term_graph) fn dim(&self) -> &[u64] {
        match self {
            Self::Affine(family) => &family.dim,
            Self::Repeated(family) => &family.dim,
        }
    }

    pub(in crate::term_graph) fn hops(&self) -> &[Hop] {
        match self {
            Self::Affine(family) => &family.hops,
            Self::Repeated(family) => &family.hops,
        }
    }
}

/// The ordered target leaf within one repeated child, and the independent
/// source device. The route pins over that target axis are proved below.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct TargetAxis {
    source: (TermKey, Vec<i64>),
    target: (TermKey, Vec<i64>, i64),
}

fn prove_nested_axis<'a>(
    model: &Model,
    owner: TermKey,
    count: usize,
    read: impl Fn(usize) -> Cow<'a, ClosedFamily>,
    mut record: impl FnMut(usize, u64, &[Slice]) -> Option<()>,
) -> Option<Vec<RepeatedFamily>> {
    if count == 0 {
        return None;
    }
    let mut groups = BTreeMap::<TargetAxis, Vec<Slice>>::new();
    let mut target_extents = BTreeMap::new();
    let mut original_uses = 0u128;
    for ordinal in 0..count {
        let row = read(ordinal);
        original_uses = original_uses.checked_add(row.uses())?;
        let &[extent] = row.dim.as_slice() else {
            return None;
        };
        let [holder, repeated, leaf @ ..] = row.b.comps.as_slice() else {
            return None;
        };
        if extent == 0
            || leaf.is_empty()
            || row.a.comps.is_empty()
            || row
                .a
                .comps
                .iter()
                .chain(&row.b.comps)
                .chain([&row.a.pin, &row.b.pin])
                .any(|col| col.coef.len() != 1)
        {
            return None;
        }
        let coefficient = |col: &AffN| *col.coef.first().unwrap();
        if extent > 1 && coefficient(holder) != 0 {
            return None;
        }
        let holder = model
            .cells_of(owner)
            .get(usize::try_from(holder.base).ok()?)?
            .child;
        let target_extent = (*target_extents.entry(holder).or_insert_with(|| {
            let targets = model.cells_of(holder);
            let first = targets.first()?;
            (targets.len() > 1 && targets.iter().all(|cell| cell.child == first.child))
                .then_some(targets.len() as u64)
        }))?;
        let varies = |cols: &[AffN]| extent > 1 && cols.iter().any(|c| coefficient(c) != 0);
        let independent = extent > 1 && varies(&row.a.comps);
        let pieces = if independent {
            // The original chart can put several declared source devices
            // on one axis. Visit only that local declaration grouping.
            let (last, prefix) = row.a.comps.split_last()?;
            if varies(prefix) || coefficient(last).unsigned_abs() != 1 {
                return None;
            }
            let mut parent = owner;
            for col in prefix {
                parent = model
                    .cells_of(parent)
                    .get(usize::try_from(col.base).ok()?)?
                    .child;
            }
            let peers = model.cells_of(parent);
            let end = last.at(&[extent - 1]).ok()?;
            let low = usize::try_from(last.base.min(end)).ok()?;
            let high = usize::try_from(last.base.max(end)).ok()?;
            if peers
                .get(low..=high)?
                .iter()
                .any(|cell| cell.child != row.a.ty)
            {
                return None;
            }
            extent
        } else {
            1
        };
        if pieces == 1
            && (varies(leaf)
                || (extent > 1 && coefficient(&row.b.pin) != 0)
                || (extent > 1 && coefficient(repeated).unsigned_abs() != 1))
        {
            return None;
        }
        for position in 0..pieces {
            let count = if independent { 1 } else { extent };
            let reverse = count > 1 && coefficient(repeated) < 0;
            let origin = if reverse { extent - 1 } else { position };
            let at = |col: &AffN| col.at(&[origin]).ok();
            let mut after = vec![row.b.comps[0].base];
            after.extend(leaf.iter().map(at).collect::<Option<Vec<_>>>()?);
            let start = u64::try_from(at(repeated)?).ok()?;
            if start.checked_add(count)? > target_extent {
                return None;
            }
            let key = TargetAxis {
                source: (
                    row.a.ty,
                    row.a.comps.iter().map(at).collect::<Option<Vec<_>>>()?,
                ),
                target: (row.b.ty, after, at(&row.b.pin)?),
            };
            groups.entry(key).or_default().push(Slice {
                ordinal,
                start,
                count,
                axis: (extent > 1).then_some(0),
                origin,
                reversed: reverse,
            });
        }
    }

    let mut seen = 0u128;
    let mut native = Vec::with_capacity(groups.len());
    for (_, mut slices) in groups {
        slices.sort_unstable_by_key(|slice| slice.start);
        let first = slices[0].start;
        let mut next = first;
        for slice in &slices {
            if slice.start != next {
                return None;
            }
            next = next.checked_add(slice.count)?;
        }
        let count = next - first;
        seen = seen.checked_add(u128::from(count))?;
        let rows: Vec<_> = slices
            .iter()
            .map(|&slice| (slice, read(slice.ordinal)))
            .collect();
        let references: Vec<_> = rows
            .iter()
            .map(|(slice, row)| (*slice, row.as_ref()))
            .collect();
        record(native.len(), first, &slices)?;
        native.push(RepeatedFamily::prove(&[1], count, &references)?);
    }
    (seen == original_uses).then_some(native)
}

/// Each original chart has one affine parameter. Its zero and, when live,
/// next coordinate determine its columns, even when those coordinates fall
/// in different declared device bodies. The proof checks the entire chart.
struct NestedWriter {
    bodies: Vec<RepeatedFamily>,
    ordered: Vec<[Option<WriterPoint>; 2]>,
}

#[derive(Clone, Copy)]
struct WriterPoint {
    body: usize,
    at: [u64; 2],
}

impl NestedWriter {
    fn prove<'a>(
        model: &Model,
        owner: TermKey,
        count: usize,
        read: impl Fn(usize) -> Cow<'a, ClosedFamily>,
    ) -> Option<Self> {
        let mut ordered = vec![[None; 2]; count];
        let bodies = prove_nested_axis(model, owner, count, &read, |body, first, slices| {
            for slice in slices {
                for (slot, visit) in ordered[slice.ordinal].iter_mut().enumerate() {
                    let Some(step) = (if slice.reversed {
                        slice.origin.checked_sub(slot as u64)
                    } else {
                        (slot as u64).checked_sub(slice.origin)
                    }) else {
                        continue;
                    };
                    let offset = slice.start.checked_sub(first)?;
                    if step < slice.count
                        && visit
                            .replace(WriterPoint {
                                body,
                                at: [0, offset.checked_add(step)?],
                            })
                            .is_some()
                    {
                        return None;
                    }
                }
            }
            Some(())
        })?;
        for (ordinal, points) in ordered.iter().enumerate() {
            if points[0].is_none() || points[1].is_some() != (read(ordinal).dim.as_slice()[0] > 1) {
                return None;
            }
        }
        Some(Self { bodies, ordered })
    }

    fn project(&self, ordinal: usize, mut row: ClosedFamily) -> Result<ClosedFamily, AffineError> {
        let [first, next] = self.ordered[ordinal];
        let first = first.ok_or(AffineError::Shape)?;
        let first_body = &self.bodies[first.body];
        let next_body = next.map_or(first_body, |visit| &self.bodies[visit.body]);
        let project = |first_col: &AffN, next_col: &AffN, target: &mut AffN| {
            target.base = first_col.at(&first.at)?;
            if let Some(next) = next {
                target.coef[0] = difference(next_col.at(&next.at)?, target.base)?;
            }
            Ok(())
        };
        project_body(first_body, next_body, &mut row, project)?;
        let identity =
            |body: &NativeClosedFamily, visit| body.identity_at(visit).ok_or(AffineError::Overflow);
        (row.link.base, row.lane.base) = identity(first_body, &first.at)?;
        if let Some(next) = next {
            let (link, lane) = identity(next_body, &next.at)?;
            row.link.coef[0] = difference(link, row.link.base)?;
            row.lane.coef[0] = difference(lane, row.lane.base)?;
        }
        Ok(row)
    }
}

fn difference(next: i64, first: i64) -> Result<i64, AffineError> {
    next.checked_sub(first).ok_or(AffineError::Overflow)
}

fn prove_slice(
    ordinal: usize,
    family: &ClosedFamily,
    child: ChildAxis,
) -> Option<(Slice, Vec<u64>)> {
    let cell = family.a.comps.first()?;
    if family.dim.contains(&0) || cell.coef.len() != family.dim.len() {
        return None;
    }
    let start = u64::try_from((cell.base - child.first) / child.stride).ok()?;
    let mut varying = cell
        .coef
        .iter()
        .zip(&family.dim)
        .enumerate()
        .filter(|(_, (&c, &n))| c != 0 && n > 1);
    let mut dim = family.dim.clone();
    let (axis, count) = if let Some((axis, (&step, &count))) = varying.next() {
        if step != child.stride
            || varying.next().is_some()
            || family.a.comps[1..]
                .iter()
                .chain(std::iter::once(&family.a.pin))
                .any(|col| col.coef.get(axis) != Some(&0))
        {
            return None;
        }
        dim[axis] = 1;
        (Some(axis), count)
    } else {
        (None, 1)
    };
    if start.checked_add(count)? > child.count as u64 {
        return None;
    }
    Some((
        Slice {
            ordinal,
            start,
            count,
            axis,
            origin: 0,
            reversed: false,
        },
        dim,
    ))
}

impl RepeatedFamily {
    fn prove(inner: &[u64], count: u64, rows: &[(Slice, &ClosedFamily)]) -> Option<Self> {
        let &(_, first) = rows.first()?;
        if rows.iter().any(|&(_, row)| !same_body(first, row)) {
            return None;
        }
        let mut dim = inner.to_vec();
        dim.push(count);
        let project = |column: fn(&ClosedFamily) -> &AffN| {
            repeat_column(
                inner,
                rows.iter().map(|(slice, row)| slice.column(column(row))),
            )
        };
        let end = |select: fn(&ClosedFamily) -> &ChainEnd, pin: fn(&ClosedFamily) -> &AffN| {
            let first = select(first);
            Some(ChainEnd {
                ty: first.ty,
                comps: (0..first.comps.len())
                    .map(|i| {
                        repeat_column(
                            inner,
                            rows.iter()
                                .map(|(slice, row)| slice.column(&select(row).comps[i])),
                        )
                    })
                    .collect::<Option<_>>()?,
                pin: project(pin)?,
            })
        };
        let hops = (0..first.hops.len())
            .map(|i| {
                let initial = &first.hops[i];
                let pin = |select: fn(&Hop) -> Option<&AffN>| {
                    if select(initial).is_none() {
                        return Some(None);
                    }
                    Some(Some(repeat_column(
                        inner,
                        rows.iter()
                            .map(|(slice, row)| slice.column(select(&row.hops[i]).unwrap())),
                    )?))
                };
                Some(Hop {
                    ty: initial.ty,
                    cable: initial.cable,
                    cell_path: (0..initial.cell_path.len())
                        .map(|j| {
                            repeat_column(
                                inner,
                                rows.iter()
                                    .map(|(slice, row)| slice.column(&row.hops[i].cell_path[j])),
                            )
                        })
                        .collect::<Option<_>>()?,
                    pin_in: pin(|hop| hop.pin_in.as_ref())?,
                    pin_out: pin(|hop| hop.pin_out.as_ref())?,
                })
            })
            .collect::<Option<_>>()?;
        let identity = |select: fn(&ClosedFamily) -> &AffN| {
            let original = rows.iter().map(|(slice, row)| slice.column(select(row)));
            let first = original.clone().next()?;
            // n=1 in the first slice keeps the original coordinate exactly;
            // the remaining slices must all represent a whole affine tail.
            let rest = if first.count > 1 {
                Some(first.after_first()?)
            } else {
                None
            };
            let first = repeat_column(
                inner,
                std::iter::once(ColumnSlice {
                    count: 1,
                    step: 0,
                    ..first
                }),
            )?;
            let tail = if count == 1 {
                first.clone()
            } else {
                repeat_column(inner, rest.into_iter().chain(original.skip(1)))?
            };
            Some((first, tail))
        };
        let unit = identity(|row| &row.link)?;
        let lane = identity(|row| &row.lane)?;
        Some(Self {
            dim,
            hops,
            a: end(|row| &row.a, |row| &row.a.pin)?,
            b: end(|row| &row.b, |row| &row.b.pin)?,
            identity: RouteIdentity::FirstAndTail {
                first: [unit.0, lane.0],
                tail: [unit.1, lane.1],
            },
        })
    }

    fn project_row(
        &self,
        slice: Slice,
        mut row: ClosedFamily,
    ) -> Result<ClosedFamily, AffineError> {
        let project = |source: &AffN, target: &mut AffN| {
            let (&step, inner) = source.coef.split_last().ok_or(AffineError::Shape)?;
            target.base =
                i64::try_from(i128::from(source.base) + i128::from(slice.start) * i128::from(step))
                    .map_err(|_| AffineError::Overflow)?;
            for (axis, (&source, target)) in inner.iter().zip(&mut target.coef).enumerate() {
                if self.dim[axis] > 1 {
                    *target = source;
                }
            }
            if let Some(axis) = slice.axis {
                target.coef[axis] = step;
            }
            Ok::<(), AffineError>(())
        };
        project_body(self, self, &mut row, |first, _, target| {
            project(first, target)
        })?;
        row.link = self.project_identity(slice, &row.link, 0)?;
        row.lane = self.project_identity(slice, &row.lane, 1)?;
        Ok(row)
    }

    fn project_identity(
        &self,
        slice: Slice,
        original: &AffN,
        column: usize,
    ) -> Result<AffN, AffineError> {
        let RouteIdentity::FirstAndTail { first, tail } = &self.identity else {
            return Err(AffineError::Shape);
        };
        let first = &first[column];
        let tail = &tail[column];
        let (source, base) = if slice.start == 0 {
            (first, first.base)
        } else {
            let start = i128::from(slice.start - 1);
            let step = i128::from(*tail.coef.last().ok_or(AffineError::Shape)?);
            let base = i64::try_from(i128::from(tail.base) + start * step)
                .map_err(|_| AffineError::Overflow)?;
            (tail, base)
        };
        let mut coef = source.coef[..source.coef.len() - 1].to_vec();
        for (axis, coefficient) in coef.iter_mut().enumerate() {
            if self.dim[axis] == 1 {
                // Inactive legacy coefficients can still be part of the raw
                // record. The original row knows exactly which to retain.
                *coefficient = original.coef[axis];
            }
        }
        if let Some(axis) = slice.axis {
            coef[axis] = if slice.start == 0 {
                tail.base
                    .checked_sub(first.base)
                    .ok_or(AffineError::Overflow)?
            } else {
                *tail.coef.last().ok_or(AffineError::Shape)?
            };
        }
        Ok(AffN { base, coef })
    }

    /// The legacy key and lane for a native point. The first-contact
    /// exception applies only to the first declared placement.
    pub fn identity_at(&self, at: &[u64]) -> Option<(i64, i64)> {
        if at.len() != self.dim.len() || at.iter().zip(&self.dim).any(|(&at, &n)| at >= n) {
            return None;
        }
        let read = |columns: &[AffN; 2], at: &[u64]| {
            Some((columns[0].at(at).ok()?, columns[1].at(at).ok()?))
        };
        match &self.identity {
            RouteIdentity::Affine(columns) => read(columns, at),
            RouteIdentity::FirstAndTail { first, tail } => {
                let (&outer, inner) = at.split_last()?;
                if outer == 0 {
                    return read(first, at);
                }
                let mut slot = inner.to_vec();
                slot.push(outer - 1);
                read(tail, &slot)
            }
        }
    }
}

fn project_body(
    first: &NativeClosedFamily,
    next: &NativeClosedFamily,
    row: &mut ClosedFamily,
    project: impl Fn(&AffN, &AffN, &mut AffN) -> Result<(), AffineError>,
) -> Result<(), AffineError> {
    for (first, next, target) in [
        (&first.a, &next.a, &mut row.a),
        (&first.b, &next.b, &mut row.b),
    ] {
        for ((first, next), target) in first.comps.iter().zip(&next.comps).zip(&mut target.comps) {
            project(first, next, target)?;
        }
        project(&first.pin, &next.pin, &mut target.pin)?;
    }
    for ((first, next), target) in first.hops.iter().zip(&next.hops).zip(&mut row.hops) {
        fn columns(hop: &Hop) -> impl Iterator<Item = &AffN> {
            hop.cell_path.iter().chain(&hop.pin_in).chain(&hop.pin_out)
        }
        for ((first, next), target) in columns(first).zip(columns(next)).zip(
            target
                .cell_path
                .iter_mut()
                .chain(&mut target.pin_in)
                .chain(&mut target.pin_out),
        ) {
            project(first, next, target)?;
        }
    }
    Ok(())
}

fn same_body(first: &ClosedFamily, row: &ClosedFamily) -> bool {
    first.a.ty == row.a.ty
        && first.b.ty == row.b.ty
        && first.a.comps.len() == row.a.comps.len()
        && first.b.comps.len() == row.b.comps.len()
        && first.hops.len() == row.hops.len()
        && first.hops.iter().zip(&row.hops).all(|(a, b)| {
            a.ty == b.ty
                && a.cable == b.cable
                && a.cell_path.len() == b.cell_path.len()
                && a.pin_in.is_some() == b.pin_in.is_some()
                && a.pin_out.is_some() == b.pin_out.is_some()
        })
}

fn inner_coefficients<'a>(dim: &'a [u64], coef: &'a [i64]) -> impl Iterator<Item = i64> + 'a {
    coef.iter()
        .zip(dim)
        .map(|(&step, &n)| if n == 1 { 0 } else { step })
}

fn repeat_column<'a>(
    dim: &[u64],
    columns: impl Iterator<Item = ColumnSlice<'a>> + Clone,
) -> Option<AffN> {
    let mut first_rows = columns.clone();
    let first = first_rows.next()?;
    let step = if first.count > 1 {
        first.step
    } else if let Some(second) = first_rows.next() {
        second.base.checked_sub(first.base)?
    } else {
        0
    };
    let mut start = 0u64;
    for column in columns {
        if column.coef.len() != dim.len()
            || (column.count > 1 && column.step != step)
            || column.base
                != first
                    .base
                    .checked_add(i128::from(start).checked_mul(step)?)?
            || !inner_coefficients(dim, column.coef).eq(inner_coefficients(dim, first.coef))
        {
            return None;
        }
        start = start.checked_add(column.count)?;
    }
    let mut coef = inner_coefficients(dim, first.coef).collect::<Vec<_>>();
    coef.push(i64::try_from(step).ok()?);
    Some(AffN {
        base: i64::try_from(first.base).ok()?,
        coef,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aff(base: i64, step: i64) -> AffN {
        AffN {
            base,
            coef: vec![step],
        }
    }

    fn cell(child: u32, ordinal: usize) -> Cell<TermKey> {
        Cell {
            name: format!("rack[{ordinal}]"),
            child: TermKey(child),
            specification: None,
            original_module: "rack".into(),
            source: "declared rack".into(),
        }
    }

    fn route(pair: i64, unit: i64) -> ClosedFamily {
        ClosedFamily {
            dim: vec![2],
            link: aff(unit, 0),
            lane: aff(0, 1),
            a: ChainEnd {
                ty: TermKey(3),
                comps: vec![aff(2 * pair, 0), aff(5, 0)],
                pin: aff(70, 1),
            },
            b: ChainEnd {
                ty: TermKey(4),
                comps: vec![aff(7, 0), aff(2 + pair, 0)],
                pin: aff(36 * pair, 2),
            },
            hops: vec![Hop {
                ty: TermKey(5),
                cable: true,
                cell_path: vec![aff(2 * pair, 0), aff(3, 0)],
                pin_in: Some(aff(7, 1)),
                pin_out: None,
            }],
        }
    }

    #[test]
    fn declared_rank_keeps_first_contact_and_whole_typed_lanes() {
        let cells: Vec<_> = (0..8).map(|i| cell((i % 2) as u32 + 1, i)).collect();
        let legacy = [route(2, 88), route(0, 3), route(3, 132), route(1, 44)];
        let view = NativeFamilies::from_declared_cells(&cells, &legacy);
        let all: Vec<_> = view.iter().collect();
        let [NativeFamily::Repeated(family)] = all.as_slice() else {
            panic!("every declared placement has the same verified body")
        };
        assert_eq!(family.dim, [2, 4]);
        for row in &legacy {
            let pair = (row.a.comps[0].base / 2) as u64;
            for lane in 0..2 {
                let at = [lane, pair];
                let expected = |new: &AffN, old: &AffN| assert_eq!(new.at(&at), old.at(&[lane]));
                for (new, old) in family.a.comps.iter().zip(&row.a.comps) {
                    expected(new, old);
                }
                for (new, old) in family.b.comps.iter().zip(&row.b.comps) {
                    expected(new, old);
                }
                expected(&family.a.pin, &row.a.pin);
                expected(&family.b.pin, &row.b.pin);
                let hop = &family.hops[0];
                for (new, old) in hop.cell_path.iter().zip(&row.hops[0].cell_path) {
                    expected(new, old);
                }
                expected(
                    hop.pin_in.as_ref().unwrap(),
                    row.hops[0].pin_in.as_ref().unwrap(),
                );
                assert!(hop.pin_out.is_none());
                assert_eq!(family.identity_at(&at), Some((row.link.base, lane as i64)));
            }
        }
        assert_eq!(family.identity_at(&[0, 4]), None);
        // Native compaction leaves the separate ordered writer source intact.
        assert!(std::ptr::eq(view.legacy.as_ptr(), legacy.as_ptr()));
        assert_eq!(view.legacy[0].link.base, 88);
        for (ordinal, original) in legacy.iter().enumerate() {
            assert_eq!(view.ordered_lane(ordinal).unwrap().as_ref(), &original.lane);
            assert_eq!(
                view.direct
                    .at(ordinal, || original.clone())
                    .unwrap()
                    .as_ref(),
                Some(original)
            );
        }
    }

    #[test]
    fn a_declared_specialization_retains_its_singleton_placement_axis() {
        let row = route(0, 3);
        let mut cells = [cell(1, 0), cell(2, 1)];
        let proved = NativeFamilies::from_declared_cells(&cells, std::slice::from_ref(&row));
        assert_eq!(proved.iter().next().unwrap().dim(), &[2, 1]);
        cells[1].source = "another rack declaration".into();
        let unrelated = NativeFamilies::from_declared_cells(&cells, std::slice::from_ref(&row));
        assert_eq!(unrelated.iter().next().unwrap().dim(), &[2]);
    }

    #[test]
    fn whole_affine_tail_joins_first_piece_without_listing_its_placements() {
        let cells: Vec<_> = (0..8).map(|i| cell((i % 2) as u32 + 1, i)).collect();
        let mut first = route(0, 3);
        first.dim = vec![1];
        first.a.comps[0].coef = vec![2];
        let mut tail = route(1, 44);
        tail.dim = vec![3];
        tail.a.comps[0].coef = vec![2];
        tail.a.pin.coef = vec![0];
        tail.b.comps[1].coef = vec![1];
        tail.b.pin.coef = vec![36];
        tail.hops[0].cell_path[0].coef = vec![2];
        tail.hops[0].pin_in.as_mut().unwrap().coef = vec![0];
        tail.link.coef = vec![44];
        tail.lane.coef = vec![0];
        let legacy = [tail, first];
        let folded = NativeFamilies::from_declared_cells(&cells, &legacy);
        let items: Vec<_> = folded.iter().collect();
        let [NativeFamily::Repeated(row)] = items.as_slice() else {
            panic!("a whole repeated tail is one source slice");
        };
        assert_eq!(row.dim, [1, 4]);
        assert_eq!(
            (0..4)
                .map(|j| row.identity_at(&[0, j]).unwrap())
                .collect::<Vec<_>>(),
            [(3, 0), (44, 0), (88, 0), (132, 0)],
        );
        assert_eq!(row.b.pin.at(&[0, 3]).unwrap(), 108);
        assert_eq!(row.hops[0].cell_path[0].at(&[0, 3]).unwrap(), 6);
        for (ordinal, original) in legacy.iter().enumerate() {
            assert_eq!(
                folded.ordered_lane(ordinal).unwrap().as_ref(),
                &original.lane
            );
            assert_eq!(
                folded
                    .direct
                    .at(ordinal, || original.clone())
                    .unwrap()
                    .as_ref(),
                Some(original)
            );
        }
    }

    #[test]
    fn nested_target_axis_keeps_reversed_intervals_and_local_device_slices() {
        let root = TermKey(10);
        let mut model = Model {
            terms: BTreeMap::new(),
            placements: Vec::new(),
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: BTreeMap::new(),
            cells: BTreeMap::new(),
            placement_overrides: Vec::new(),
            root,
            root_facts: BTreeMap::new(),
            present: Default::default(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        model.cells.insert(
            root,
            vec![
                Cell {
                    name: "source".into(),
                    source: "source holder".into(),
                    ..cell(11, 0)
                },
                Cell {
                    name: "target".into(),
                    source: "target holder".into(),
                    ..cell(12, 1)
                },
            ],
        );
        model
            .cells
            .insert(TermKey(11), vec![cell(3, 0), cell(3, 1)]);
        model
            .cells
            .insert(TermKey(12), (0..4).map(|i| cell(20, i)).collect());
        model.cells.insert(TermKey(20), vec![cell(4, 0)]);

        let family = |device, rack, extent, d_step, r_step| {
            let mut row = route(0, 0);
            row.dim = vec![extent];
            row.a.comps = vec![aff(0, 0), aff(device, d_step)];
            row.a.pin = aff(70 + rack * 32, r_step * 32);
            row.b.comps = vec![aff(1, 0), aff(rack, r_step), aff(0, 0)];
            row.b.pin = aff(8, 0);
            row.hops[0].cell_path = vec![aff(0, 0), aff(device, d_step), aff(rack, r_step)];
            row.hops[0].pin_in = Some(aff(0, 0));
            row.link = aff(device * 256 + rack * 37, d_step * 256 + r_step * 37);
            row.lane = aff(0, 0);
            row
        };
        let source = [
            family(0, 3, 3, 0, -1),
            family(1, 3, 3, 0, -1),
            family(0, 0, 2, 1, 0),
        ];
        let view = NativeFamilies::from_model(&model, root, &source);
        let native = view.nested.as_ref().unwrap();
        assert_eq!(native.len(), 2);
        let writer = NestedWriter::prove(&model, root, source.len(), |ordinal| {
            Cow::Borrowed(&source[ordinal])
        })
        .unwrap();
        for (ordinal, original) in source.iter().enumerate() {
            assert_eq!(
                &writer.project(ordinal, original.clone()).unwrap(),
                original
            );
        }
        for (device, body) in native.iter().enumerate() {
            assert_eq!(body.dim, [1, 4]);
            for j in 0..4 {
                let point = [0, j];
                assert_eq!(body.a.comps[1].at(&point).unwrap(), device as i64);
                assert_eq!(body.b.comps[1].at(&point).unwrap(), j as i64);
                assert_eq!(
                    body.identity_at(&point),
                    Some((device as i64 * 256 + j as i64 * 37, 0))
                );
            }
        }
        model.cells.get_mut(&TermKey(12)).unwrap()[2].child = TermKey(21);
        let fallback = NativeFamilies::from_model(&model, root, &source);
        assert!(fallback.nested.is_none());
        assert_eq!(fallback.iter().count(), 3);
    }

    #[test]
    fn missing_copies_and_changed_body_or_tail_keep_original_rows() {
        let cells: Vec<_> = (0..8).map(|i| cell((i % 2) as u32 + 1, i)).collect();
        let check = |rows: &[ClosedFamily]| {
            let view = NativeFamilies::from_declared_cells(&cells, rows);
            for (native, original) in view.iter().zip(rows) {
                let NativeFamily::Affine(native) = native else {
                    panic!("unproved geometry keeps its original rows");
                };
                assert!(std::ptr::eq(native, original));
            }
            assert_eq!(view.iter().count(), rows.len());
        };
        let legacy = [route(0, 3), route(1, 44), route(2, 88), route(3, 132)];
        check(&legacy[..3]);
        let mut wrong = legacy.clone();
        wrong[3].b.pin.base += 1;
        check(&wrong);
        let mut wrong = legacy.clone();
        wrong[3].link.base += 1;
        check(&wrong);
        let mut wrong = legacy;
        wrong[3] = wrong[1].clone();
        check(&wrong);
    }
}
