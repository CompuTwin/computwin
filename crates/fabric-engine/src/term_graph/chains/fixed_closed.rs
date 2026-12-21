//! Contiguous coordinates for fixed closed routes. Coefficients of singleton axes
//! remain in the shared shape so replay can reproduce the original affine columns.

use super::{AffN, ChainEnd, ClosedFamily, Hop, TermKey};
use std::collections::HashMap;
use std::sync::Arc;

mod affine_points;
use affine_points::PointColumn;
pub(super) use affine_points::BLOCK_LENGTH as POINT_BLOCK_LENGTH;
mod bases;
pub(in crate::term_graph) use bases::Coordinates;
use bases::{Bases, Offset, Width};

#[derive(Debug, PartialEq, Eq, Hash)]
struct EndShape {
    ty: TermKey,
    depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct HopShape {
    ty: TermKey,
    cable: bool,
    depth: usize,
    has_in: bool,
    has_out: bool,
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct Shape {
    ends: [EndShape; 2],
    hops: Vec<HopShape>,
    dim: Vec<u64>,
    coefficients: Vec<i64>,
    columns: usize,
}

// Report exact shape equality for a fixed-size sample only. The guards bound
// coefficient storage below 768 KiB and total requested scratch below 1 MiB.
const PROFILE_SAMPLES: usize = 128;
pub(super) const PROFILE_RANK: usize = 8;
const PROFILE_COLUMNS: usize = 96;
const PROFILE_HOPS: usize = 16;

#[derive(Default)]
pub(super) struct VariableGeometryProfile {
    population: usize,
    sampled: usize,
    unsupported: usize,
    distinct: usize,
    singletons: usize,
    largest: usize,
    coordinates: [usize; 3],
    coefficient_words: usize,
}

impl std::fmt::Display for VariableGeometryProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [short, medium, wide] = self.coordinates;
        let sample_dense_bytes = short * 2 + medium * 4 + wide * 8;
        write!(
            f,
            "{} variable families, {} sampled ({} unsupported), {} exact sampled shapes ({} singleton, largest {}), sampled i16/i32/i64 coordinates {:?} ({sample_dense_bytes} dense bytes), {} sampled shared coefficient words",
            self.population, self.sampled, self.unsupported, self.distinct, self.singletons,
            self.largest, self.coordinates, self.coefficient_words,
        )
    }
}

pub(super) fn profile_variable_geometry<'a>(
    population: usize,
    mut families: impl Iterator<Item = &'a ClosedFamily>,
) -> VariableGeometryProfile {
    let mut report = VariableGeometryProfile {
        population,
        ..Default::default()
    };
    let count = population.min(PROFILE_SAMPLES);
    let span = population.saturating_sub(1);
    let intervals = count.saturating_sub(1).max(1);
    let mut shapes = HashMap::<Shape, usize>::new();
    let mut next = 0;
    for sample in 0..count {
        let ordinal = sample * (span / intervals) + sample * (span % intervals) / intervals;
        let Some(family) = families.nth(ordinal - next) else {
            break;
        };
        next = ordinal + 1;
        report.sampled += 1;
        let Some((shape, width)) = sampled_geometry(family) else {
            report.unsupported += 1;
            continue;
        };
        let width_index = match width {
            Width::Short => 0,
            Width::Medium => 1,
            Width::Wide => 2,
        };
        report.coordinates[width_index] += shape.columns;
        *shapes.entry(shape).or_default() += 1;
    }
    report.distinct = shapes.len();
    for (shape, count) in shapes {
        report.singletons += usize::from(count == 1);
        report.largest = report.largest.max(count);
        report.coefficient_words += shape.coefficients.len();
    }
    report
}

fn sampled_geometry(family: &ClosedFamily) -> Option<(Shape, Width)> {
    let rank = family.dim.len();
    if rank > PROFILE_RANK || family.hops.len() > PROFILE_HOPS {
        return None;
    }
    let ends = [&family.a, &family.b];
    let columns = || geometry_columns(family);
    let count = columns().take(PROFILE_COLUMNS + 1).count();
    if count > PROFILE_COLUMNS {
        return None;
    }

    let mut width = if family
        .hops
        .iter()
        .any(|hop| hop.cable && hop.cell_path.len() > bases::STACK_PATH)
    {
        Width::Wide
    } else {
        Width::Short
    };
    let mut coefficients = Vec::with_capacity(count * rank);
    for column in columns() {
        if column.coef.len() != rank {
            return None;
        }
        width = width.include(column.base);
        coefficients.extend_from_slice(&column.coef);
    }
    let shape = Shape {
        ends: ends.map(|end| EndShape {
            ty: end.ty,
            depth: end.comps.len(),
        }),
        hops: family
            .hops
            .iter()
            .map(|hop| HopShape {
                ty: hop.ty,
                cable: hop.cable,
                depth: hop.cell_path.len(),
                has_in: hop.pin_in.is_some(),
                has_out: hop.pin_out.is_some(),
            })
            .collect(),
        dim: family.dim.clone(),
        coefficients,
        columns: count,
    };
    Some((shape, width))
}

fn geometry_columns(family: &ClosedFamily) -> impl Iterator<Item = &AffN> {
    [&family.link, &family.lane]
        .into_iter()
        .chain(
            [&family.a, &family.b]
                .into_iter()
                .flat_map(|end| end.comps.iter().chain([&end.pin])),
        )
        .chain(
            family
                .hops
                .iter()
                .flat_map(|hop| hop.cell_path.iter().chain(&hop.pin_in).chain(&hop.pin_out)),
        )
}

struct PointBlock {
    shape: usize,
    columns: Box<[PointColumn]>,
    live: usize,
}

const ALIAS_WARMUP: u8 = 8;
const ALIAS_FIELD_LIMIT: usize = 128;

#[derive(Clone, Copy)]
enum AliasState {
    Warming(u8),
    Active(usize),
    Dense,
}

struct AliasLayout {
    shape: usize,
    representatives: Box<[u8]>,
    columns: Box<[u8]>,
}

impl AliasLayout {
    fn refine(shape: usize, values: &[i64], previous: Option<&Self>) -> Option<Self> {
        // Split existing groups on disagreement with this row. Never merge
        // old groups, so each later recipe strictly increases its field count.
        // Old records still borrow their original immutable recipes.
        let mut keys = [(0u8, 0i64); ALIAS_FIELD_LIMIT];
        let mut representatives = [0u8; ALIAS_FIELD_LIMIT];
        let mut columns = [0u8; ALIAS_FIELD_LIMIT];
        let mut count = 0;
        for (index, &value) in values.iter().enumerate() {
            let group = previous.map_or(0, |layout| layout.columns[index]);
            let key = (group, value);
            let code = keys[..count]
                .iter()
                .position(|old| *old == key)
                .unwrap_or(count);
            if code == count {
                representatives[count] = index as u8;
                keys[count] = key;
                count += 1;
            }
            columns[index] = code as u8;
        }
        // A descriptor and scattered reads need more than one omitted field
        // to earn their keep. Ordinary rows remain exact at every width.
        (count + 1 < values.len()).then(|| Self {
            shape,
            representatives: representatives[..count].into(),
            columns: columns[..values.len()].into(),
        })
    }

    fn matches(&self, values: &[i64]) -> bool {
        self.columns.iter().zip(values).all(|(&physical, &value)| {
            value == values[usize::from(self.representatives[usize::from(physical)])]
        })
    }
}

#[derive(Debug)]
struct Record {
    // Even layouts are bare shape IDs. Odd layouts identify a recipe whose
    // exact shape is separately tracked, preserving the original record size.
    layout: usize,
    first: Offset,
}

impl Record {
    fn layout_id(index: usize, aliased: bool) -> usize {
        index
            .checked_mul(2)
            .expect("a route layout index fits its allocation")
            | usize::from(aliased)
    }

    fn alias(&self) -> Option<usize> {
        (self.layout & 1 != 0).then_some(self.layout >> 1)
    }

    fn live(&self) -> bool {
        self.layout != usize::MAX
    }
}

/// Insertion order is the caller's first-use order. A shape stores only metadata
/// and coefficients, never physical addresses or unit identities.
#[derive(Default)]
pub(super) struct FixedClosed {
    shapes: Vec<Arc<Shape>>,
    shape_ids: HashMap<Arc<Shape>, usize>,
    records: Vec<Record>,
    bases: Bases,
    aliases: Vec<AliasLayout>,
    alias_state: Vec<AliasState>,
    last_copied_shape: Option<(Arc<Shape>, usize)>,
    point_blocks: Vec<PointBlock>,
}

#[derive(Clone, Copy)]
pub(in crate::term_graph) struct FixedRoute<'a> {
    shape: &'a Arc<Shape>,
    bases: Coordinates<'a>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FixedEnd<'a> {
    pub(super) ty: TermKey,
    pub(super) cells: Coordinates<'a>,
    pub(super) pin: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::term_graph) struct FixedHop<'a> {
    pub(super) ty: TermKey,
    pub(super) cable: bool,
    pub(super) cells: Coordinates<'a>,
    pub(super) pin_in: Option<i64>,
    pub(super) pin_out: Option<i64>,
    coefficients: &'a [i64],
    rank: usize,
}

impl<'a> FixedHop<'a> {
    pub(super) fn column(self, index: usize) -> (i64, &'a [i64]) {
        let start = index * self.rank;
        (
            self.cells.get(index),
            &self.coefficients[start..start + self.rank],
        )
    }
}

impl FixedClosed {
    pub(super) fn prepare_point_block(&mut self, samples: &[ClosedFamily]) -> Option<usize> {
        let (first, basis) = samples.split_first()?;
        let (shape, width) = sampled_geometry(first)?;
        if basis.len() != u8::BITS as usize || shape.dim != [1] || width == Width::Wide {
            return None;
        }
        let basis: Vec<_> = basis
            .iter()
            .map(|family| {
                let (sample, _) = sampled_geometry(family)?;
                (sample == shape).then(|| {
                    geometry_columns(family)
                        .map(|column| column.base)
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Option<_>>()?;
        let columns: Box<_> = geometry_columns(first)
            .enumerate()
            .map(|(index, column)| {
                PointColumn::fit(column.base, std::array::from_fn(|bit| basis[bit][index]))
            })
            .collect::<Option<_>>()?;
        let shape = self
            .shape_ids
            .get(&shape)
            .copied()
            .unwrap_or_else(|| self.add_shape(shape));
        let index = self.point_blocks.len();
        self.point_blocks.push(PointBlock {
            shape,
            columns,
            live: 0,
        });
        Some(index)
    }

    pub(super) fn store_point(&mut self, block: usize, at: u8, family: &ClosedFamily) -> bool {
        let block = &mut self.point_blocks[block];
        let shape = &self.shapes[block.shape];
        if shape.dim != family.dim
            || !shape
                .ends
                .iter()
                .zip([&family.a, &family.b])
                .all(|(known, got)| known.ty == got.ty && known.depth == got.comps.len())
            || shape.hops.len() != family.hops.len()
            || !shape.hops.iter().zip(&family.hops).all(|(known, got)| {
                known.ty == got.ty
                    && known.cable == got.cable
                    && known.depth == got.cell_path.len()
                    && known.has_in == got.pin_in.is_some()
                    && known.has_out == got.pin_out.is_some()
            })
            || !geometry_columns(family)
                .zip(&*block.columns)
                .zip(&shape.coefficients)
                .all(|((col, predicted), &coefficient)| {
                    col.coef == [coefficient] && col.base == predicted.at(at)
                })
        {
            return false;
        }
        block.live += 1;
        true
    }

    pub(super) fn get_point(&self, block: usize, at: u8) -> FixedRoute<'_> {
        let block = &self.point_blocks[block];
        FixedRoute {
            shape: &self.shapes[block.shape],
            bases: Coordinates::AffinePoint(&block.columns, at),
        }
    }

    pub(super) fn block_has_alternating_column(&self, block: usize) -> bool {
        self.point_blocks[block]
            .columns
            .iter()
            .any(|column| column.alternates())
    }

    /// The caller has compared these rows to the complete source projection.
    pub(super) fn record_proved_points(&mut self, block: usize, count: usize) {
        self.point_blocks[block].live += count;
    }

    #[cfg(test)]
    pub(super) fn release_point(&mut self, block: usize) {
        let block = &mut self.point_blocks[block];
        block.live -= 1;
        if block.live == 0 {
            block.columns = Box::default();
        }
    }

    pub(super) fn point_block_profile(&self) -> (usize, usize, usize) {
        self.point_blocks
            .iter()
            .filter(|block| block.live != 0)
            .fold((0, 0, 0), |(blocks, points, bytes), block| {
                (
                    blocks + 1,
                    points + block.live,
                    bytes + std::mem::size_of_val(&*block.columns),
                )
            })
    }

    pub(super) fn point_block_count(&self) -> usize {
        self.point_blocks.len()
    }

    fn add_shape(&mut self, shape: Shape) -> usize {
        let id = self.shapes.len();
        let shape = Arc::new(shape);
        self.shape_ids.insert(Arc::clone(&shape), id);
        self.shapes.push(shape);
        self.alias_state.push(AliasState::Warming(0));
        id
    }

    /// Returns the original family if it is variable or its columns have an invalid rank.
    /// The caller can keep affine families in an ordered companion stream.
    pub(super) fn push(&mut self, family: ClosedFamily) -> Result<(), ClosedFamily> {
        if family.dim.iter().any(|&length| length != 1) {
            return Err(family);
        }
        self.push_geometry(family, None)
    }

    pub(super) fn variable_shape_limit(&self) -> usize {
        self.shapes.len().saturating_add(256)
    }

    pub(super) fn push_variable(
        &mut self,
        family: ClosedFamily,
        shape_limit: usize,
    ) -> Result<(), ClosedFamily> {
        if family.dim.len() > PROFILE_RANK
            || family.hops.len() > PROFILE_HOPS
            || family.dim.contains(&0)
            || family.dim.iter().all(|&length| length == 1)
        {
            return Err(family);
        }
        self.push_geometry(family, Some(shape_limit))
    }

    fn push_geometry(
        &mut self,
        family: ClosedFamily,
        shape_limit: Option<usize>,
    ) -> Result<(), ClosedFamily> {
        let rank = family.dim.len();
        let ends = [&family.a, &family.b];
        let columns =
            || {
                [&family.link, &family.lane]
                    .into_iter()
                    .chain(
                        ends.into_iter()
                            .flat_map(|end| end.comps.iter().chain([&end.pin])),
                    )
                    .chain(family.hops.iter().flat_map(|hop| {
                        hop.cell_path.iter().chain(&hop.pin_in).chain(&hop.pin_out)
                    }))
            };
        if shape_limit.is_some() && columns().take(PROFILE_COLUMNS + 1).count() > PROFILE_COLUMNS {
            return Err(family);
        }
        // A long cable path is deliberately left wide so the ordered owner
        // index can borrow it directly instead of growing a decode buffer.
        let width = if family
            .hops
            .iter()
            .any(|hop| hop.cable && hop.cell_path.len() > bases::STACK_PATH)
        {
            Width::Wide
        } else {
            Width::Short
        };
        let Some(width) = columns().try_fold(width, |width, column| {
            (column.coef.len() == rank).then(|| width.include(column.base))
        }) else {
            return Err(family);
        };
        if shape_limit.is_some() && width == Width::Wide {
            return Err(family);
        }
        let end_shapes = ends.map(|end| EndShape {
            ty: end.ty,
            depth: end.comps.len(),
        });
        let hops = || {
            family.hops.iter().map(|hop| HopShape {
                ty: hop.ty,
                cable: hop.cable,
                depth: hop.cell_path.len(),
                has_in: hop.pin_in.is_some(),
                has_out: hop.pin_out.is_some(),
            })
        };
        let coefficients = || columns().flat_map(|column| column.coef.iter().copied());
        // Most fixed routes arrive next to other instances of their shape.
        // Compare those columns in place before allocating an interner key.
        let recent = self
            .records
            .last()
            .filter(|record| record.live())
            .filter(|record| {
                let shape = &self.shapes[self.true_shape(record)];
                shape.dim == family.dim
                    && shape.ends == end_shapes
                    && hops().eq(shape.hops.iter().cloned())
                    && coefficients().eq(shape.coefficients.iter().copied())
            });
        let shape = if let Some(record) = recent {
            self.true_shape(record)
        } else {
            let shape = Shape {
                ends: end_shapes,
                hops: hops().collect(),
                dim: family.dim.clone(),
                coefficients: coefficients().collect(),
                columns: columns().count(),
            };
            match self.shape_ids.get(&shape) {
                Some(&id) => id,
                None => {
                    let id = self.shapes.len();
                    if shape_limit.is_some_and(|limit| id >= limit) {
                        return Err(family);
                    }
                    self.add_shape(shape)
                }
            }
        };
        self.append_record(shape, width, || columns().map(|column| column.base));
        Ok(())
    }

    /// Copy exact numeric coordinates and share their layout with another
    /// arena, in the destination's ordinary first-use order.
    pub(super) fn copy_route(&mut self, route: FixedRoute<'_>) {
        let copied = self
            .last_copied_shape
            .as_ref()
            .filter(|(shape, _)| Arc::ptr_eq(shape, route.shape))
            .map(|(_, id)| *id);
        let shape = copied.unwrap_or_else(|| {
            let id = self.shape_ids.get(route.shape).copied().unwrap_or_else(|| {
                let id = self.shapes.len();
                self.shape_ids.insert(Arc::clone(route.shape), id);
                self.shapes.push(Arc::clone(route.shape));
                self.alias_state.push(AliasState::Warming(0));
                id
            });
            self.last_copied_shape = Some((Arc::clone(route.shape), id));
            id
        });
        self.append_record(shape, route.bases.width(), || route.bases.iter());
    }

    fn append_record<I: Iterator<Item = i64>>(
        &mut self,
        shape: usize,
        width: Width,
        values: impl Fn() -> I,
    ) {
        let count = self.shapes[shape].columns;
        let mut scratch = [0; ALIAS_FIELD_LIMIT];
        let alias = self.alias_for(shape, width, values(), &mut scratch);
        let (first, layout) = if let Some(alias) = alias {
            let plan = &self.aliases[alias];
            let first = self.bases.push(
                width,
                plan.representatives.len(),
                plan.representatives
                    .iter()
                    .map(|&column| scratch[usize::from(column)]),
            );
            (first, Record::layout_id(alias, true))
        } else {
            (
                self.bases.push(width, count, values()),
                Record::layout_id(shape, false),
            )
        };
        self.records.push(Record { layout, first });
    }

    fn alias_for(
        &mut self,
        shape: usize,
        width: Width,
        values: impl Iterator<Item = i64>,
        scratch: &mut [i64; ALIAS_FIELD_LIMIT],
    ) -> Option<usize> {
        let count = self.shapes[shape].columns;
        if width == Width::Wide || count > ALIAS_FIELD_LIMIT {
            return None;
        }
        let previous = match self.alias_state[shape] {
            AliasState::Dense => return None,
            AliasState::Warming(age) if age + 1 < ALIAS_WARMUP => {
                self.alias_state[shape] = AliasState::Warming(age + 1);
                return None;
            }
            AliasState::Warming(_) => None,
            AliasState::Active(index) => Some(index),
        };
        let values_held = &mut scratch[..count];
        for (slot, value) in values_held.iter_mut().zip(values) {
            *slot = value;
        }
        let old = previous.map(|index| &self.aliases[index]);
        if old.is_some_and(|layout| layout.matches(values_held)) {
            return previous;
        }
        let Some(layout) = AliasLayout::refine(shape, values_held, old) else {
            self.alias_state[shape] = AliasState::Dense;
            return None;
        };
        debug_assert!(
            old.is_none_or(|old| layout.representatives.len() > old.representatives.len())
        );
        let index = self.aliases.len();
        self.aliases.push(layout);
        self.alias_state[shape] = AliasState::Active(index);
        Some(index)
    }

    fn true_shape(&self, record: &Record) -> usize {
        record
            .alias()
            .map_or(record.layout >> 1, |index| self.aliases[index].shape)
    }

    fn coordinates(&self, record: &Record, columns: usize) -> Coordinates<'_> {
        if let Some(index) = record.alias() {
            let plan = &self.aliases[index];
            self.bases
                .row(record.first, plan.representatives.len())
                .aliased(&plan.columns)
        } else {
            self.bases.row(record.first, columns)
        }
    }

    pub(super) fn len(&self) -> usize {
        self.records.len()
    }

    pub(super) fn coordinate_counts(&self) -> [usize; 3] {
        self.bases.coordinate_counts()
    }

    pub(super) fn storage_profile(&self) -> (usize, usize) {
        if fabric_model::stage_timing::enabled()
            && std::env::var_os("COMPUTWIN_PROFILE_FIXED_COORDINATE_ALIASES").is_some()
        {
            self.profile_aliases();
        }
        (
            self.shapes.len(),
            self.records.capacity() * std::mem::size_of::<Record>() + self.bases.storage_bytes(),
        )
    }

    pub(super) fn get(&self, index: usize) -> Option<FixedRoute<'_>> {
        let record = self.records.get(index).filter(|record| record.live())?;
        let shape = &self.shapes[self.true_shape(record)];
        Some(FixedRoute {
            shape,
            bases: self.coordinates(record, shape.columns),
        })
    }

    pub(super) fn release(&mut self, index: usize) {
        let record = &mut self.records[index];
        debug_assert!(record.live());
        record.layout = usize::MAX;
        self.bases.release(record.first);
    }

    #[cfg(test)]
    pub(super) fn iter(&self) -> impl ExactSizeIterator<Item = FixedRoute<'_>> {
        (0..self.records.len()).map(|index| self.get(index).unwrap())
    }
}

impl<'a> FixedRoute<'a> {
    pub(super) fn shares_layout(self, other: Self) -> bool {
        Arc::ptr_eq(self.shape, other.shape) || self.shape == other.shape
    }

    pub(super) fn column_count(self) -> usize {
        self.shape.columns
    }

    pub(super) fn rank(self) -> usize {
        self.shape.dim.len()
    }

    pub(super) fn dim(self) -> &'a [u64] {
        &self.shape.dim
    }

    pub(super) fn unit(self) -> (i64, i64) {
        (self.bases.get(0), self.bases.get(1))
    }

    pub(super) fn link(self) -> AffN {
        let (base, coefficients) = self.affine_column(0);
        AffN {
            base,
            coef: coefficients.to_vec(),
        }
    }

    pub(super) fn affine_column(self, index: usize) -> (i64, &'a [i64]) {
        let rank = self.rank();
        (
            self.bases.get(index),
            &self.shape.coefficients[index * rank..(index + 1) * rank],
        )
    }

    pub(super) fn endpoint_column(self, column: usize) -> i64 {
        self.bases.get(2 + column)
    }

    pub(super) fn endpoint_affine(self, side: usize, column: usize) -> AffN {
        let first = 2 + if side == 0 {
            0
        } else {
            1 + self.shape.ends[0].depth
        };
        let index = first + column;
        let rank = self.rank();
        AffN {
            base: self.bases.get(index),
            coef: self.shape.coefficients[index * rank..(index + 1) * rank].to_vec(),
        }
    }

    pub(super) fn endpoint_coefficients(self, side: usize) -> &'a [i64] {
        let first = 2 + if side == 0 {
            0
        } else {
            1 + self.shape.ends[0].depth
        };
        let end = first + self.shape.ends[side].depth + 1;
        &self.shape.coefficients[first * self.rank()..end * self.rank()]
    }

    pub(super) fn ends(self) -> [FixedEnd<'a>; 2] {
        let mut bases = self.bases.split_at(2).1;
        self.shape.ends.each_ref().map(|shape| {
            let (fields, rest) = bases.split_at(shape.depth + 1);
            bases = rest;
            FixedEnd {
                ty: shape.ty,
                cells: fields.split_at(shape.depth).0,
                pin: fields.get(shape.depth),
            }
        })
    }

    pub(super) fn hops(self) -> impl ExactSizeIterator<Item = FixedHop<'a>> {
        let first = 4 + self.shape.ends.iter().map(|end| end.depth).sum::<usize>();
        let mut bases = self.bases.split_at(first).1;
        let rank = self.rank();
        let mut coefficients = &self.shape.coefficients[first * rank..];
        self.shape.hops.iter().map(move |shape| {
            let count =
                (shape.depth + usize::from(shape.has_in) + usize::from(shape.has_out)) * rank;
            let (fields, remaining) = coefficients.split_at(count);
            coefficients = remaining;
            let (cells, pins) = bases.split_at(shape.depth);
            let (pin_in, rest) = if shape.has_in {
                (Some(pins.get(0)), pins.split_at(1).1)
            } else {
                (None, pins)
            };
            let (pin_out, rest) = if shape.has_out {
                (Some(rest.get(0)), rest.split_at(1).1)
            } else {
                (None, rest)
            };
            bases = rest;
            FixedHop {
                ty: shape.ty,
                cable: shape.cable,
                cells,
                pin_in,
                pin_out,
                coefficients: fields,
                rank,
            }
        })
    }

    /// Compatibility projection when a consumer needs the original affine representation.
    pub(super) fn to_family(self) -> ClosedFamily {
        let rank = self.rank();
        let mut index = 0;
        let mut column = |base| {
            let first = index * rank;
            index += 1;
            AffN {
                base,
                coef: self.shape.coefficients[first..first + rank].to_vec(),
            }
        };
        let (link, lane) = self.unit();
        let link = column(link);
        let lane = column(lane);
        let [a, b] = self.ends().map(|end| ChainEnd {
            ty: end.ty,
            comps: end.cells.iter().map(&mut column).collect(),
            pin: column(end.pin),
        });
        let hops = self
            .hops()
            .map(|hop| Hop {
                ty: hop.ty,
                cable: hop.cable,
                cell_path: hop.cells.iter().map(&mut column).collect(),
                pin_in: hop.pin_in.map(&mut column),
                pin_out: hop.pin_out.map(&mut column),
            })
            .collect();
        ClosedFamily {
            dim: self.shape.dim.clone(),
            link,
            lane,
            a,
            b,
            hops,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    fn route(placement: i64, unit: i64, reverse: bool) -> ClosedFamily {
        let column = |base| AffN {
            base,
            coef: vec![7, -3],
        };
        let end = |offset| ChainEnd {
            ty: TermKey(11),
            comps: vec![column(-4), column(placement + offset)],
            pin: column(offset),
        };
        let hop = |ty, cable, first, second, pin_in: Option<i64>, pin_out: Option<i64>| Hop {
            ty: TermKey(ty),
            cable,
            cell_path: vec![column(first), column(second)],
            pin_in: pin_in.map(column),
            pin_out: pin_out.map(column),
        };
        let mut hops = vec![
            hop(5, true, placement, -20, Some(4), Some(5)),
            hop(7, false, -2, placement, Some(3), Some(8)),
            hop(19, true, -99, 24, None, Some(2)),
        ];
        let [a, b] = if reverse {
            hops = hops.into_iter().rev().map(Hop::reversed).collect();
            [end(1), end(0)]
        } else {
            [end(0), end(1)]
        };
        ClosedFamily {
            dim: vec![1, 1],
            link: column(unit),
            lane: column(placement),
            a,
            b,
            hops,
        }
    }

    #[test]
    fn variable_geometry_profile_reports_exact_shapes_in_a_bounded_sample() {
        let mut rows: Vec<_> = (0..257)
            .map(|index| {
                let mut row = route(index, -index, false);
                row.dim = vec![2, 3];
                row
            })
            .collect();
        rows[0].dim = vec![2, 4];
        rows[1].dim = vec![3, 4]; // Ordinal 1 is not sampled.
        rows[256].hops[0].cell_path[0].coef[0] = i64::MIN;
        rows[256].a.pin.base = i64::MIN;
        rows[2].dim.resize(PROFILE_RANK + 1, 1);
        let column = rows[0].a.pin.clone();
        let hop = rows[0].hops[0].clone();
        rows[4].a.comps.resize(PROFILE_COLUMNS + 1, column);
        rows[6].hops.resize(PROFILE_HOPS + 1, hop);
        rows[8].b.pin.coef.pop();
        let profile = profile_variable_geometry(rows.len(), rows.iter());
        assert_eq!(profile.population, 257);
        assert_eq!(profile.sampled, 128);
        assert_eq!(profile.unsupported, 4);
        assert_eq!(profile.distinct, 3);
        assert_eq!(profile.singletons, 2);
        assert_eq!(profile.largest, 122);
        assert_eq!(profile.coordinates, [123 * 19, 0, 19]);
        assert_eq!(profile.coefficient_words, 3 * 19 * 2);
        assert!(profile.to_string().contains("128 sampled (4 unsupported)"));
        assert_eq!(profile_variable_geometry(0, std::iter::empty()).sampled, 0);
    }

    #[test]
    fn fixed_routes_share_shapes_and_borrow_exact_ordered_physical_incidence() {
        let first = route(-6, 9, false);
        let second = route(5, 9, true);
        let third = route(1, 9, false);
        let mut affine = route(0, 14, false);
        affine.dim[0] = 2;
        affine.hops[2].cell_path[1] = AffN {
            base: 23,
            coef: vec![1, 0],
        };
        let mut malformed = first.clone();
        malformed.b.pin.coef.clear();

        let mut fixed = FixedClosed::default();
        fixed.push(first.clone()).unwrap();
        assert_eq!(fixed.push(affine.clone()).unwrap_err(), affine);
        fixed.push(second.clone()).unwrap();
        assert_eq!(fixed.push(malformed.clone()).unwrap_err(), malformed);
        fixed.push(third.clone()).unwrap();
        assert_eq!(fixed.shapes.len(), 2);
        let mut actual = fixed.iter();
        let a = actual.next().unwrap();
        let b = actual.next().unwrap();
        let c = actual.next().unwrap();
        assert_eq!([a.unit(), b.unit(), c.unit()], [(9, -6), (9, 5), (9, 1)]);
        assert_eq!(a.ends()[0].cells.to_vec(), [-4, -6]);
        assert_eq!(b.ends()[0].cells.to_vec(), [-4, 6]);
        let hops = |route: FixedRoute<'_>| {
            route
                .hops()
                .map(|hop| {
                    (
                        hop.ty,
                        hop.cable,
                        hop.cells.to_vec(),
                        hop.pin_in,
                        hop.pin_out,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            hops(a),
            vec![
                (TermKey(5), true, vec![-6, -20], Some(4), Some(5)),
                (TermKey(7), false, vec![-2, -6], Some(3), Some(8)),
                (TermKey(19), true, vec![-99, 24], None, Some(2)),
            ]
        );
        assert_eq!(
            hops(b),
            vec![
                (TermKey(19), true, vec![-99, 24], Some(2), None),
                (TermKey(7), false, vec![-2, 5], Some(8), Some(3)),
                (TermKey(5), true, vec![5, -20], Some(5), Some(4)),
            ]
        );
        assert_eq!(
            a.hops().last().unwrap().cells.to_vec(),
            [
                affine.hops[2].cell_path[0].base,
                affine.hops[2].cell_path[1].at(&[1, 0]).unwrap(),
            ]
        );
        let (Coordinates::Short(cells), Coordinates::Short(columns)) = (a.ends()[0].cells, a.bases)
        else {
            panic!("small point routes borrow narrow coordinates");
        };
        assert_eq!(cells.as_ptr(), columns[2..].as_ptr());
        assert_eq!(fixed.get(1).unwrap().unit(), b.unit());
        assert_eq!(a.rank(), 2);
        assert!(actual.next().is_none());
        assert_eq!(
            [a.to_family(), b.to_family(), c.to_family()],
            [first, second, third]
        );
    }

    #[test]
    fn mixed_round_trip_preserves_chain_rows_and_cable_run_memberships() {
        use super::super::super::cable_runs::{cable_cell_runs, compact_cable_cell_runs};
        use super::super::{
            assign_closed_units, closed_rows, closed_rows_for, ClosedFamilies, ClosedLocation,
        };
        use std::collections::BTreeMap;

        let mut affine = route(0, 9, false);
        affine.dim[0] = 2;
        for column in affine
            .a
            .comps
            .iter_mut()
            .chain(&mut affine.b.comps)
            .chain([&mut affine.a.pin, &mut affine.b.pin, &mut affine.lane])
            .chain(affine.hops.iter_mut().flat_map(|hop| {
                hop.cell_path
                    .iter_mut()
                    .chain(&mut hop.pin_in)
                    .chain(&mut hop.pin_out)
            }))
        {
            column.coef.fill(0);
        }
        affine.link.coef.fill(0);
        affine.lane.coef[0] = 1;
        affine.hops[2].cell_path[1] = AffN {
            base: 23,
            coef: vec![1, 0],
        };
        let mut routes = vec![route(-6, 9, false), affine, route(5, 9, true)];
        routes.extend((100..100 + i64::from(ALIAS_WARMUP)).map(|placement| {
            let mut fixed = route(placement, 9, false);
            fixed.hops[2].cell_path[0].base = placement;
            fixed
        }));
        let families = |compact| {
            let mut source = ClosedFamilies::default();
            for route in routes.iter().cloned() {
                source.push(route, compact);
            }
            source
        };
        let mut unpacked = families(false);
        let mut packed = families(true);
        assert_eq!(std::mem::size_of_val(&packed.order[0]), size_of::<usize>());
        assert!(matches!(
            [
                packed.order[0].location(),
                packed.order[1].location(),
                packed.order[2].location(),
            ],
            [
                ClosedLocation::Fixed(_),
                ClosedLocation::PendingAffine(_),
                ClosedLocation::Fixed(_),
            ]
        ));
        assert!(packed.fixed.records.last().unwrap().alias().is_some());
        let mut expected_next = 0;
        let mut actual_next = 0;
        let expected = assign_closed_units(&mut unpacked, &mut expected_next).unwrap();
        let actual = assign_closed_units(&mut packed, &mut actual_next).unwrap();
        assert_eq!(actual_next, expected_next);
        assert_eq!(actual, expected);
        assert_eq!(actual[0].unit().0, actual[2].unit().0);
        // Its first cable ties the affine route's lanes together. Preserve
        // that single affine unit key, including where the other hop meets the
        // fixed owner. Cable-run incidence below still records the contact.
        let affine_key = actual[1].column(0, packed.get(1).dim().len());
        assert_eq!(
            affine_key.at(&[0, 0]).unwrap(),
            affine_key.at(&[1, 0]).unwrap()
        );
        unpacked.apply_units(expected);
        packed.apply_units(actual);
        let before: Vec<_> = unpacked
            .iter()
            .map(|route| route.family().into_owned())
            .collect();

        let term = TermKey(42);
        for compact in [false, true] {
            let mut expected = Vec::new();
            let mut actual = Vec::new();
            closed_rows(term, &before, compact, &mut expected).unwrap();
            closed_rows_for(term, packed.len(), |i| packed.get(i), compact, &mut actual).unwrap();
            assert_eq!(actual, expected);
        }
        let before = cable_cell_runs(&BTreeMap::from([(term, before)])).unwrap();
        let after = compact_cable_cell_runs(&BTreeMap::from([(term, packed)])).unwrap();
        assert_eq!(after, before);
        let shared = after[&term]
            .iter()
            .find(|run| run.ty == TermKey(19) && run.hops.iter().any(|hop| hop.family == 0))
            .unwrap();
        assert_eq!(
            shared.hops.iter().map(|hop| hop.family).collect::<Vec<_>>(),
            [0, 1, 2]
        );
    }

    #[test]
    fn projected_fixed_routes_interleave_signed_widths_in_first_use_order() {
        let example = route(0, 9, false);
        let mut fixed = FixedClosed::default();
        let placements = (0..4096).map(|i| i - 2048);
        for placement in placements.clone() {
            fixed.push(route(placement, 9, false)).unwrap();
        }

        let medium = route(-65536, i64::from(i32::MAX), false);
        fixed.push(medium.clone()).unwrap();
        let mut wide = route(2, i64::MAX, true);
        wide.hops[0].cell_path[0].base = i64::MIN;
        fixed.push(wide.clone()).unwrap();
        let mut deep = route(10, 9, false);
        deep.hops[0].cell_path = vec![example.hops[0].cell_path[0].clone(); bases::STACK_PATH + 1];
        fixed.push(deep.clone()).unwrap();
        fixed.push(example.clone()).unwrap();

        for (index, placement) in placements.enumerate() {
            let packed = fixed.get(index).unwrap();
            assert_eq!(packed.bases.width(), Width::Short);
            assert_eq!(packed.to_family(), route(placement, 9, false));
        }
        for (index, expected) in [medium, wide, deep, example].into_iter().enumerate() {
            let packed = fixed.get(4096 + index).unwrap();
            match index {
                0 => assert_eq!(packed.bases.width(), Width::Medium),
                1 | 2 => assert_eq!(packed.bases.width(), Width::Wide),
                _ => assert_eq!(packed.bases.width(), Width::Short),
            }
            assert_eq!(packed.to_family(), expected);
        }
        let mut legacy_coordinates = Vec::new();
        for route in fixed.iter() {
            legacy_coordinates.extend(route.bases.iter());
        }
        let (_, packed) = fixed.storage_profile();
        let previous = legacy_coordinates.capacity() * size_of::<i64>()
            + fixed.records.capacity() * size_of::<Record>();
        assert!(packed * 2 < previous);
        assert_eq!(size_of::<Record>(), 2 * size_of::<usize>());
        eprintln!("width-mixed fixed storage {packed} bytes versus {previous} bytes");
    }

    #[test]
    fn variable_geometry_reopens_with_original_order_and_unit_split() {
        use super::super::super::cable_runs::compact_cable_cell_runs;
        use super::super::{assign_closed_units, closed_rows_for, ClosedFamilies};
        use std::collections::BTreeMap;
        use std::time::Instant;
        let mut original = Vec::new();
        for (group, carrier, shared) in [(9, 0, 0), (1, 0, 0), (9, 9, 2), (1, 9, 0)] {
            let mut family = route(group, 0, false);
            family.dim = vec![4, 2];
            family.hops = [(2, 0, carrier), (5, 1, shared)]
                .into_iter()
                .map(|(ty, leg, base)| {
                    let constant = |base| AffN {
                        base,
                        coef: vec![0, 0],
                    };
                    Hop {
                        ty: TermKey(ty),
                        cable: true,
                        cell_path: vec![
                            constant(group),
                            constant(leg),
                            AffN {
                                base,
                                coef: vec![1, 0],
                            },
                        ],
                        pin_in: None,
                        pin_out: None,
                    }
                })
                .collect();
            original.push(family);
        }
        original.insert(1, route(-16, 0, false));
        let assign = |rows: Vec<ClosedFamily>,
                      pack_on_insert: bool,
                      pack_before_units: bool,
                      pack_after_units: bool| {
            let mut families = ClosedFamilies::default();
            for row in rows {
                let compact = pack_on_insert || row.dim.iter().all(|&n| n == 1);
                families.push(row, compact);
            }
            if pack_before_units {
                assert_eq!(families.pack_unassigned_affines(), 4);
                assert!(families.affine.is_empty());
            }
            if pack_on_insert {
                assert_eq!(families.pack_unassigned_affines(), 0);
                assert!(families.affine.is_empty());
            }
            let mut next = 17;
            let units = assign_closed_units(&mut families, &mut next).unwrap();
            let materialized = families
                .iter()
                .map(|row| row.family().into_owned())
                .collect::<Vec<_>>();
            let decoded_units = units
                .iter()
                .zip(&materialized)
                .map(|(unit, row)| {
                    let rank = row.dim.len();
                    (unit.column(0, rank), unit.column(1, rank))
                })
                .collect::<Vec<_>>();
            families.apply_units(units);
            let assigned: Vec<_> = families.iter().map(|r| r.family().into_owned()).collect();
            if pack_after_units {
                families.pack_assigned_affines();
                assert_eq!(families.affine.len(), 0);
                assert_eq!(
                    families
                        .iter()
                        .filter(|r| matches!(r, super::super::ClosedRoute::PackedAffine(_, _)))
                        .count(),
                    6
                );
                assert_eq!(
                    families
                        .iter()
                        .filter(|r| r.dim().iter().all(|&n| n == 1))
                        .count(),
                    1
                );
                assert!(families
                    .iter()
                    .filter(|r| r.dim().iter().any(|&n| n > 1))
                    .flat_map(|r| r.hops())
                    .all(|h| h.fixed_cells().is_none()));
            }
            assert!(families
                .iter()
                .map(|r| r.family().into_owned())
                .eq(assigned));
            assert!(families
                .iter()
                .map(|route| route.family().into_owned())
                .zip(&decoded_units)
                .all(|(row, unit)| (row.link, row.lane) == *unit));
            let term = TermKey(42);
            let mut facts = Vec::new();
            closed_rows_for(
                term,
                families.len(),
                |index| families.get(index),
                true,
                &mut facts,
            )
            .unwrap();
            let runs = compact_cable_cell_runs(&BTreeMap::from([(term, families)])).unwrap();
            (materialized, decoded_units, next, facts, runs)
        };
        let input_rows = original.len();
        let started = Instant::now();
        let ordinary = assign(original.clone(), false, false, false);
        let old_time = started.elapsed();
        let started = Instant::now();
        let compact = assign(original.clone(), false, false, true);
        let new_time = started.elapsed();
        assert_eq!(compact.0.len(), 7);
        let mut dim: Vec<_> = compact
            .0
            .iter()
            .filter(|family| family.dim.iter().any(|&n| n > 1))
            .map(|family| family.dim.as_slice())
            .collect();
        dim.sort_unstable();
        assert_eq!(
            dim,
            [&[2, 2][..]; 4]
                .into_iter()
                .chain([&[4, 2][..]; 2])
                .collect::<Vec<_>>()
        );
        assert_eq!(compact, ordinary);
        let compact_before = assign(original.clone(), false, true, true);
        assert_eq!(compact_before, ordinary);
        let compact_on_insert = assign(original, true, false, true);
        assert_eq!(compact_on_insert, ordinary);
        eprintln!("variable split: {input_rows} -> {} families, {} exact cable owner runs, baseline {old_time:?} vs decoded {new_time:?}", compact.0.len(), compact.4[&TermKey(42)].len());
    }
    #[test]
    fn variable_shape_budget_keeps_exact_affine_fallback() {
        let mut sample = route(-17, 31, false);
        sample.dim = vec![4, 3];
        let mut arena = FixedClosed::default();
        arena.push_variable(sample.clone(), 1).unwrap();
        assert_eq!(arena.get(0).unwrap().to_family(), sample);
        let mut second = sample.clone();
        second.dim[1] = 9;
        assert_eq!(arena.push_variable(second.clone(), 1).unwrap_err(), second);
        second.a.pin.base = i64::MIN;
        assert_eq!(arena.push_variable(second.clone(), 2).unwrap_err(), second);
        sample.a.pin.base = -32769;
        arena.push_variable(sample.clone(), 1).unwrap();
        assert_eq!(arena.get(1).unwrap().to_family(), sample);
    }

    #[test]
    fn retained_payload_grows_by_only_one_record_and_its_base_columns() {
        let original = route(0, 9, false);
        let mut fixed = FixedClosed::default();
        for placement in -2048..2048 {
            fixed.push(route(placement, 9, false)).unwrap();
        }
        assert_eq!(fixed.shapes.len(), 1);
        let columns = fixed.shapes[0].columns;
        assert_eq!(columns, 19);
        let (_, compact) = fixed.storage_profile();
        let allocated_columns = original.a.comps.len()
            + original.b.comps.len()
            + original
                .hops
                .iter()
                .map(|hop| hop.cell_path.len())
                .sum::<usize>();
        let original_lower_bound = fixed.records.len()
            * (size_of::<ClosedFamily>()
                + original.hops.len() * size_of::<Hop>()
                + allocated_columns * size_of::<AffN>()
                + (columns * original.dim.len() + original.dim.len()) * size_of::<i64>());
        assert!(2 * compact < original_lower_bound);
    }
}

// These limits bound diagnostic scratch only. The active arena and all model
// coordinates are untouched, even when a shape lies outside this observation.
const ALIAS_SHAPES: usize = 4;
const ALIAS_COLUMNS: usize = 128;
const ALIAS_SAMPLES: usize = 1024;

struct AliasObservation {
    population: usize,
    encoded_coordinates: usize,
    seen: usize,
    samples: usize,
    first_width: usize,
    columns: usize,
    labels: [u8; ALIAS_COLUMNS],
    probes: [(u8, u8, bool); ALIAS_COLUMNS],
    probe_count: usize,
    complete_matches: usize,
}

impl AliasObservation {
    fn new(columns: usize) -> Self {
        Self {
            population: 0,
            encoded_coordinates: 0,
            seen: 0,
            samples: 0,
            first_width: 0,
            columns,
            labels: [0; ALIAS_COLUMNS],
            probes: [(0, 0, false); ALIAS_COLUMNS],
            probe_count: 0,
            complete_matches: 0,
        }
    }

    fn sample(&mut self, values: Coordinates<'_>) {
        let mut keys = [(0u8, 0i64); ALIAS_COLUMNS];
        let mut count = 0;
        for (label, value) in self.labels[..self.columns].iter_mut().zip(values.iter()) {
            let key = (*label, value);
            let index = keys[..count]
                .iter()
                .position(|old| *old == key)
                .unwrap_or(count);
            if index == count {
                keys[index] = key;
                count += 1;
            }
            *label = index as u8;
        }
        if self.samples == 0 {
            self.first_width = count;
        }
        self.samples += 1;
    }

    fn prepare_validation(&mut self) {
        let mut first = [None; ALIAS_COLUMNS];
        for (column, &label) in self.labels[..self.columns].iter().enumerate() {
            let representative = &mut first[usize::from(label)];
            if let Some(representative) = *representative {
                self.probes[self.probe_count] = (representative, column as u8, true);
                self.probe_count += 1;
            } else {
                *representative = Some(column as u8);
            }
        }
    }

    fn validate(&mut self, values: Coordinates<'_>) {
        let mut matches = true;
        for (representative, column, always_equal) in &mut self.probes[..self.probe_count] {
            let equal =
                values.get(usize::from(*representative)) == values.get(usize::from(*column));
            *always_equal &= equal;
            matches &= equal;
        }
        self.complete_matches += usize::from(matches);
    }

    // Groups dissolved by a failed full-sweep equality only retain aliases
    // that still match their original representative. This proves an exact
    // encoding width, even if a different recipe could be smaller.
    fn proven_width(&self) -> usize {
        self.columns
            - self.probes[..self.probe_count]
                .iter()
                .filter(|probe| probe.2)
                .count()
    }
}

impl FixedClosed {
    fn alias_observations(
        &self,
    ) -> (
        [Option<AliasObservation>; ALIAS_SHAPES],
        std::time::Duration,
    ) {
        let started = std::time::Instant::now();
        let mut shapes: [Option<AliasObservation>; ALIAS_SHAPES] = std::array::from_fn(|index| {
            self.shapes.get(index).and_then(|shape| {
                (shape.columns <= ALIAS_COLUMNS).then(|| AliasObservation::new(shape.columns))
            })
        });
        if shapes.iter().all(Option::is_none) {
            return (shapes, started.elapsed());
        }
        for record in self.records.iter().filter(|record| record.live()) {
            if let Some(Some(shape)) = shapes.get_mut(self.true_shape(record)) {
                shape.population += 1;
                shape.encoded_coordinates += record.alias().map_or(shape.columns, |index| {
                    self.aliases[index].representatives.len()
                });
            }
        }
        for record in self.records.iter().filter(|record| record.live()) {
            let Some(Some(shape)) = shapes.get_mut(self.true_shape(record)) else {
                continue;
            };
            let count = shape.population.min(ALIAS_SAMPLES);
            // Include both extremes and equally spaced ordinals in between.
            let selected = if count == 1 {
                0
            } else {
                let span = shape.population - 1;
                let intervals = count - 1;
                let sample = shape.samples;
                sample * (span / intervals) + sample * (span % intervals) / intervals
            };
            if count > shape.samples && shape.seen == selected {
                shape.sample(self.coordinates(record, shape.columns));
            }
            shape.seen += 1;
        }
        for shape in shapes.iter_mut().flatten() {
            shape.prepare_validation();
        }
        let sampled_at = started.elapsed();
        for record in self.records.iter().filter(|record| record.live()) {
            let Some(Some(shape)) = shapes.get_mut(self.true_shape(record)) else {
                continue;
            };
            if shape.probe_count != 0 {
                shape.validate(self.coordinates(record, shape.columns));
            } else {
                shape.complete_matches += 1;
            }
        }
        (shapes, sampled_at)
    }

    fn profile_aliases(&self) {
        let started = std::time::Instant::now();
        let (shapes, sampled_at) = self.alias_observations();
        for (index, shape) in shapes.into_iter().enumerate() {
            let Some(shape) = shape else { continue };
            let columns = shape.columns;
            let sampled_width = columns - shape.probe_count;
            let proven_width = shape.proven_width();
            let recipes = self
                .aliases
                .iter()
                .filter(|recipe| recipe.shape == index)
                .count();
            eprintln!(
                "A2C_FIXED_ALIASES shape {index}/{} records={} sampled={} columns={columns} first_width={} sampled_width={sampled_width} proven_width={proven_width} sampled_recipe_matches={} sample_s={:.3} total_s={:.3} logical_coordinates={} encoded_coordinates={} recipes={recipes}",
                self.shapes.len(), shape.population, shape.samples, shape.first_width,
                shape.complete_matches, sampled_at.as_secs_f64(), started.elapsed().as_secs_f64(),
                shape.population * columns, shape.encoded_coordinates,
            );
        }
    }
}

#[cfg(test)]
mod alias_probe {
    use super::*;
    use std::hint::black_box;
    use std::time::Instant;

    /// One recipe belongs to one exact fixed layout. Candidate equalities
    /// learned from a witness always need checking on a later record.
    struct AliasRecipe<'a> {
        shape: &'a Shape,
        representatives: Vec<u16>,
        logical: Vec<u16>,
    }

    #[derive(Clone, Copy)]
    struct Aliased<'a> {
        packed: Coordinates<'a>,
        logical: &'a [u16],
    }

    impl<'shape> AliasRecipe<'shape> {
        fn from_witness(shape: &'shape Shape, row: &[i64]) -> Option<Self> {
            if shape.columns != row.len() {
                return None;
            }
            let mut seen = HashMap::new();
            let mut representatives = Vec::new();
            let mut logical = Vec::new();
            for (column, value) in row.iter().copied().enumerate() {
                let physical = match seen.get(&value) {
                    Some(&physical) => physical,
                    None => {
                        let physical = u16::try_from(representatives.len()).ok()?;
                        representatives.push(u16::try_from(column).ok()?);
                        seen.insert(value, physical);
                        physical
                    }
                };
                logical.push(physical);
            }
            Some(Self {
                shape,
                representatives,
                logical,
            })
        }

        fn matches(&self, shape: &Shape, row: &[i64]) -> bool {
            (std::ptr::eq(shape, self.shape) || shape == self.shape)
                && row.len() == self.logical.len()
                && row.iter().zip(&self.logical).all(|(&value, &physical)| {
                    value == row[self.representatives[usize::from(physical)] as usize]
                })
        }

        fn row<'a>(&'a self, packed: Coordinates<'a>) -> Aliased<'a> {
            Aliased {
                packed,
                logical: &self.logical,
            }
        }
    }

    impl<'a> Aliased<'a> {
        fn get(self, column: usize) -> i64 {
            self.packed.get(usize::from(self.logical[column]))
        }

        fn key<'b>(self, begin: usize, scratch: &'b mut [i64]) -> &'b [i64] {
            for (index, slot) in scratch.iter_mut().enumerate() {
                *slot = self.get(begin + index);
            }
            scratch
        }

        fn iter(self) -> impl Iterator<Item = i64> + 'a {
            (0..self.logical.len()).map(move |column| self.get(column))
        }
    }

    fn layout() -> Shape {
        Shape {
            ends: [
                EndShape {
                    ty: TermKey(1),
                    depth: 5,
                },
                EndShape {
                    ty: TermKey(2),
                    depth: 5,
                },
            ],
            hops: vec![
                HopShape {
                    ty: TermKey(3),
                    cable: true,
                    depth: 3,
                    has_in: true,
                    has_out: true
                };
                4
            ],
            dim: vec![1],
            coefficients: vec![0; 34],
            columns: 34,
        }
    }

    fn open_shape(index: i64) -> [i64; 34] {
        let (floor, hall, row, rack, slot) = (
            index / 8192,
            index / 2048 % 4,
            index / 256 % 8,
            index / 16 % 16,
            index % 16,
        );
        let input = 700 + slot * 2;
        let output = 900 + slot;
        [
            0, 0, floor, hall, row, rack, slot, input, floor, hall, row, rack, 1, output, floor,
            hall, rack, input, output, floor, hall, row, output, input, floor, hall, slot, input,
            output, floor, hall, 1, output, input,
        ]
    }

    fn family(row: [i64; 34]) -> ClosedFamily {
        let column = |i: usize| AffN {
            base: row[i],
            coef: vec![0],
        };
        let end = |start, ty| ChainEnd {
            ty: TermKey(ty),
            comps: (start..start + 5).map(column).collect(),
            pin: column(start + 5),
        };
        ClosedFamily {
            dim: vec![1],
            link: column(0),
            lane: column(1),
            a: end(2, 1),
            b: end(8, 2),
            hops: (0..4)
                .map(|hop| {
                    let start = 14 + 5 * hop;
                    Hop {
                        ty: TermKey(3),
                        cable: true,
                        cell_path: (start..start + 3).map(column).collect(),
                        pin_in: Some(column(start + 3)),
                        pin_out: Some(column(start + 4)),
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn alias_refinements_preserve_old_rows_and_signed_borrowed_keys() {
        let mut arena = FixedClosed::default();
        let mut rows = vec![open_shape(0); usize::from(ALIAS_WARMUP)];
        rows.push(open_shape(0).map(|value| -value * 100_000));
        for index in 2..34 {
            let mut row = open_shape(0);
            row[..=index]
                .iter_mut()
                .enumerate()
                .for_each(|(i, val)| *val = -(i as i64) - 1);
            rows.push(row);
        }
        let mut wide = open_shape(0);
        wide[14] = i64::MIN;
        rows.insert(usize::from(ALIAS_WARMUP), wide);
        for &row in &rows {
            assert!(arena.push(family(row)).is_ok());
        }
        assert_eq!(arena.shapes.len(), 1);
        assert!(arena.aliases.len() > 8);
        assert!(arena.aliases.len() < 34);
        assert!(matches!(arena.alias_state[0], AliasState::Dense));
        let wide = usize::from(ALIAS_WARMUP);
        assert_eq!(arena.records[wide].alias(), None);
        assert!(arena.records[wide + 1].alias().is_some());
        assert_eq!(arena.get(wide + 1).unwrap().bases.width(), Width::Medium);
        assert_eq!(arena.coordinate_counts()[2], 34);
        assert!(arena.records[usize::from(ALIAS_WARMUP) - 1]
            .alias()
            .is_some());
        for (index, row) in rows.into_iter().enumerate() {
            let borrowed = arena.get(index).unwrap();
            let [a, b] = borrowed.ends();
            assert!(a.cells.iter().eq(row[2..7].iter().copied()));
            assert_eq!(a.pin, row[7]);
            assert!(b.cells.iter().eq(row[8..13].iter().copied()));
            assert_eq!(b.pin, row[13]);
            for (hop, values) in borrowed.hops().zip(row[14..].chunks_exact(5)) {
                hop.cells.with_key(|key| assert_eq!(key, &values[..3]));
            }
            assert_eq!(borrowed.to_family(), family(row));
        }
    }

    #[test]
    fn recurring_shape_aliases_reduce_the_production_coordinate_arena() {
        const ROWS: i64 = 32_768;
        let mut arena = FixedClosed::default();
        let start = Instant::now();
        for index in 0..ROWS {
            arena.push(family(open_shape(index))).unwrap();
        }
        let build = start.elapsed();
        let start = Instant::now();
        for (index, route) in (0..ROWS).zip(arena.iter()) {
            assert_eq!(route.to_family(), family(open_shape(index)));
        }
        let decoded = start.elapsed();
        let [narrow, medium, wide] = arena.coordinate_counts();
        eprintln!(
            "production aliases: {ROWS} ordered routes, {} recipes, {} logical and {narrow} retained coordinates, build {build:?}, full decode {decoded:?}",
            arena.aliases.len(), ROWS * 34,
        );
        assert_eq!([medium, wide], [0, 0]);
        assert!(narrow < ROWS as usize * 24);
        assert_eq!(arena.shapes.len(), 1);
        let (observations, _) = arena.alias_observations();
        assert_eq!(
            observations[0].as_ref().unwrap().encoded_coordinates,
            narrow
        );
    }

    #[test]
    fn survey_limits_shape_and_column_scratch_without_changing_routes() {
        let mut arena = FixedClosed::default();
        let column = |base| AffN {
            base,
            coef: vec![0],
        };
        for shape in 0..32u32 {
            for occurrence in 0..3 {
                let width = if shape == 0 { ALIAS_COLUMNS + 1 } else { 2 };
                arena
                    .push(ClosedFamily {
                        dim: vec![1],
                        link: column(0),
                        lane: column(0),
                        a: ChainEnd {
                            ty: TermKey(shape),
                            comps: vec![column(occurrence); width],
                            pin: column(3),
                        },
                        b: ChainEnd {
                            ty: TermKey(0),
                            comps: vec![column(occurrence)],
                            pin: column(3),
                        },
                        hops: Vec::new(),
                    })
                    .unwrap();
            }
        }
        assert_eq!(arena.shapes.len(), 32);
        let (_, before) = arena.storage_profile();
        let (survey, _) = arena.alias_observations();
        assert!(survey[0].is_none());
        assert!(survey
            .iter()
            .skip(1)
            .flatten()
            .all(|shape| shape.population == 3 && shape.samples == 3));
        assert_eq!(survey.into_iter().flatten().count(), ALIAS_SHAPES - 1);
        assert_eq!(arena.storage_profile().1, before);
        assert_eq!(arena.get(95).unwrap().to_family().a.ty, TermKey(31));
    }

    #[test]
    fn shape_profile_separates_witness_sample_and_complete_row_equalities() {
        let mut observation = AliasObservation::new(4);
        for values in [[1, 1, 1, 1], [2, 2, 3, 3]] {
            observation.sample(Coordinates::Short(&values));
        }
        observation.prepare_validation();
        assert_eq!(observation.first_width, 1);
        assert_eq!(observation.columns - observation.probe_count, 2);
        for values in [[1, 1, 1, 1], [2, 2, 3, 3], [5, 5, 6, 7]] {
            observation.validate(Coordinates::Short(&values));
        }
        assert_eq!(observation.proven_width(), 3);
        assert_eq!(observation.complete_matches, 2);
        let scratch = std::mem::size_of::<[Option<AliasObservation>; ALIAS_SHAPES]>()
            + std::mem::size_of::<[(u8, i64); ALIAS_COLUMNS]>()
            + std::mem::size_of::<[Option<u8>; ALIAS_COLUMNS]>();
        assert!(scratch <= 8192);
        eprintln!("fixed shape survey coordinate scratch upper bound {scratch} B");
    }

    #[test]
    fn an_alias_witness_cannot_change_a_later_route_or_its_owner_key() {
        let shape = layout();
        let witness = open_shape(0);
        let speculative = AliasRecipe::from_witness(&shape, &witness).unwrap();
        // Several index fields coincide at the origin. A different row must
        // use its ordinary exact layout if those coincidences stop holding.
        let different = open_shape(8351);
        assert!(!speculative.matches(&shape, &different));
        let mut fallback = Bases::default();
        let offset = fallback.push(Width::Short, different.len(), different.into_iter());
        assert!(fallback.row(offset, different.len()).iter().eq(different));

        let witness = open_shape(23_638);
        let candidate = AliasRecipe::from_witness(&shape, &witness).unwrap();
        assert!(candidate.matches(&layout(), &witness));
        let mut different_layout = layout();
        different_layout.hops[1].ty = TermKey(9);
        assert!(!candidate.matches(&different_layout, &witness));
        let mut different = witness;
        different[8] = -3;
        assert!(!candidate.matches(&shape, &different));
        let mut storage = Bases::default();
        let offset = storage.push(
            Width::Short,
            candidate.representatives.len(),
            candidate
                .representatives
                .iter()
                .map(|&i| witness[usize::from(i)]),
        );
        let row = candidate.row(storage.row(offset, candidate.representatives.len()));
        assert!(row.iter().eq(witness));
        assert_eq!(row.key(14, &mut [0; 3]), &witness[14..17]);
    }

    #[test]
    fn representative_open_shape_reports_alias_capacity_and_read_cost() {
        // All varying roles have distinct values at this witness. A production
        // encoder could still choose an ordinary row whenever this recipe fails.
        let shape = layout();
        let recipe = AliasRecipe::from_witness(&shape, &open_shape(23_638)).unwrap();
        let mut base = Bases::default();
        let mut packed = Bases::default();
        let mut narrow = Vec::new();
        let mut ordinary = Vec::new();
        const SAMPLES: i64 = 32_768;
        let started = Instant::now();
        for index in 0..SAMPLES {
            let source = open_shape(index);
            ordinary.push(base.push(Width::Short, source.len(), source.into_iter()));
        }
        let raw_build = started.elapsed();
        let started = Instant::now();
        for index in 0..SAMPLES {
            let source = open_shape(index);
            assert!(recipe.matches(&shape, &source));
            narrow.push(
                packed.push(
                    Width::Short,
                    recipe.representatives.len(),
                    recipe
                        .representatives
                        .iter()
                        .map(|&column| source[usize::from(column)]),
                ),
            );
        }
        let packed_build = started.elapsed();
        let mut sums = [0i64; 2];
        let mut elapsed = [std::time::Duration::ZERO; 2];
        for round in 0..2 {
            let started = Instant::now();
            for index in (0..SAMPLES as usize).map(|index| index * 15313 % SAMPLES as usize) {
                if round == 0 {
                    let coords = base.row(ordinary[index], 34);
                    sums[round] += black_box(
                        coords
                            .split_at(14)
                            .1
                            .split_at(3)
                            .0
                            .with_key(|key| key.iter().sum::<i64>()),
                    );
                } else {
                    let coords =
                        recipe.row(packed.row(narrow[index], recipe.representatives.len()));
                    sums[round] += black_box(coords.key(14, &mut [0; 3]).iter().sum::<i64>());
                }
            }
            elapsed[round] = started.elapsed();
        }
        for (index, offset) in narrow.into_iter().enumerate() {
            assert!(recipe
                .row(packed.row(offset, recipe.representatives.len()))
                .iter()
                .eq(open_shape(index as i64)));
        }
        assert_eq!(sums[0], sums[1]);
        assert!(packed.storage_bytes() * 2 < base.storage_bytes());
        eprintln!(
            "one shape, {SAMPLES} records, 34 -> {} values, numeric bytes {} -> {}, build {raw_build:?}/{packed_build:?}, probe {:?}/{:?}",
            recipe.representatives.len(), base.storage_bytes(), packed.storage_bytes(), elapsed[0], elapsed[1],
        );
    }
}
