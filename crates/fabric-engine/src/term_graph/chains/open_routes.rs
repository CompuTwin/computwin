//! Borrowed endpoint coordinates for resolved panel routes.

use super::fixed_closed::{Coordinates, FixedClosed, FixedRoute};
use super::panel_pins::PanelKeySlot;
use super::{konst, AffN, ChainEnd, ClosedFamily, FEnd, Fam, Kind, RouteOrdinal, TermKey};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum EndpointKind {
    Device,
    Panel(TermKey),
    Port,
}

impl From<Kind> for EndpointKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Dev => Self::Device,
            Kind::Panel(leaf) => Self::Panel(leaf),
            Kind::Port => Self::Port,
        }
    }
}

impl From<EndpointKind> for Kind {
    fn from(kind: EndpointKind) -> Self {
        match kind {
            EndpointKind::Device => Self::Dev,
            EndpointKind::Panel(leaf) => Self::Panel(leaf),
            EndpointKind::Port => Self::Port,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct EndpointMeta {
    kind: EndpointKind,
    port: String,
    cell: Option<AffN>,
}

#[derive(Default)]
pub(super) struct OpenRoutes {
    points: FixedClosed,
    metadata: Vec<Arc<[EndpointMeta; 2]>>,
    meta_ids: HashMap<Arc<[EndpointMeta; 2]>, usize>,
    point_meta: Vec<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct OpenRoute<'a> {
    point: FixedRoute<'a>,
    metadata: &'a Arc<[EndpointMeta; 2]>,
}

pub(super) struct OpenEnd<'a> {
    pub(super) kind: Kind,
    pub(super) leaf: TermKey,
    pub(super) path: Coordinates<'a>,
    pub(super) pin: i64,
    pub(super) port: &'a str,
    pub(super) cell: Option<&'a AffN>,
}

impl OpenRoutes {
    pub(super) fn push(&mut self, family: Fam) -> Result<(), Fam> {
        if family.dim.iter().any(|&extent| extent != 1) {
            return Err(family);
        }
        self.push_geometry(family, false)
    }

    fn push_variable(&mut self, family: Fam) -> Result<(), Fam> {
        self.push_geometry(family, true)
    }

    fn push_geometry(&mut self, family: Fam, variable: bool) -> Result<(), Fam> {
        const MAX_SHARED_SHAPES: usize = 256;
        let Fam { dim, e, hops } = family;
        let split = |end: FEnd| {
            let FEnd {
                kind,
                leaf,
                port,
                cell,
                comps,
                pin,
            } = end;
            (
                ChainEnd {
                    ty: leaf,
                    comps,
                    pin,
                },
                EndpointMeta {
                    kind: kind.into(),
                    port,
                    cell,
                },
            )
        };
        let [(a, a_meta), (b, b_meta)] = e.map(split);
        let meta = [a_meta, b_meta];
        let rank = dim.len();
        let core = ClosedFamily {
            dim,
            a,
            b,
            hops,
            link: konst(0, rank),
            lane: konst(0, rank),
        };
        let packed = if variable {
            self.points.push_variable(core, MAX_SHARED_SHAPES)
        } else {
            self.points.push(core)
        };
        if let Err(core) = packed {
            return Err(to_fam(core, &meta));
        }
        let id = match self.meta_ids.get(&meta) {
            Some(&id) => id,
            None => {
                let id = self.metadata.len();
                let meta = Arc::new(meta);
                self.meta_ids.insert(Arc::clone(&meta), id);
                self.metadata.push(meta);
                id
            }
        };
        self.point_meta.push(id);
        Ok(())
    }

    fn release(&mut self, index: usize) {
        self.points.release(index);
    }

    fn copy_point(&mut self, point: OpenRoute<'_>) {
        self.points.copy_route(point.point);
        let id = match self.meta_ids.get(point.metadata.as_ref()) {
            Some(&id) => id,
            None => {
                let id = self.metadata.len();
                self.meta_ids.insert(Arc::clone(point.metadata), id);
                self.metadata.push(Arc::clone(point.metadata));
                id
            }
        };
        self.point_meta.push(id);
    }

    fn clear_if_empty(&mut self) {
        if !self.point_meta.is_empty() && self.points.coordinate_counts() == [0; 3] {
            *self = Self::default();
        }
    }

    pub(super) fn get(&self, ordinal: usize) -> Option<OpenRoute<'_>> {
        Some(OpenRoute {
            point: self.points.get(ordinal)?,
            metadata: &self.metadata[*self.point_meta.get(ordinal)?],
        })
    }
}

impl<'a> OpenRoute<'a> {
    pub(super) fn dim(&self) -> &'a [u64] {
        self.point.dim()
    }

    pub(super) fn ends(&self) -> [OpenEnd<'a>; 2] {
        let [a, b] = self.point.ends();
        let [am, bm] = self.metadata.as_ref();
        let end = |core: super::fixed_closed::FixedEnd<'a>, meta: &'a EndpointMeta| OpenEnd {
            kind: meta.kind.into(),
            leaf: core.ty,
            path: core.cells,
            pin: core.pin,
            port: &meta.port,
            cell: meta.cell.as_ref(),
        };
        [end(a, am), end(b, bm)]
    }

    pub(super) fn end(&self, side: usize) -> OpenEnd<'a> {
        let [a, b] = self.ends();
        if side == 0 {
            a
        } else {
            b
        }
    }

    pub(super) fn to_fam(&self) -> Fam {
        to_fam(self.point.to_family(), self.metadata)
    }

    pub(super) fn hops(&self) -> impl ExactSizeIterator<Item = super::fixed_closed::FixedHop<'a>> {
        self.point.hops()
    }

    pub(super) fn same_layout(self, other: Self) -> bool {
        self.point.shares_layout(other.point)
            && (Arc::ptr_eq(self.metadata, other.metadata)
                || self
                    .metadata
                    .iter()
                    .zip(other.metadata.iter())
                    .all(|(a, b)| {
                        a.kind == b.kind
                            && a.port == b.port
                            && a.cell.as_ref().map(|c| &c.coef) == b.cell.as_ref().map(|c| &c.coef)
                    }))
    }

    pub(super) fn columns(self) -> impl Iterator<Item = (i64, &'a [i64])> {
        let [a, b] = self.ends();
        let starts = [2, 3 + a.path.len()];
        let widths = [a.path.len() + 1, b.path.len() + 1];
        let hops = starts[1] + widths[1];
        let column = move |index| self.point.affine_column(index);
        [a.cell, b.cell]
            .into_iter()
            .zip(starts.into_iter().zip(widths))
            .flat_map(move |(cell, (start, width))| {
                cell.into_iter()
                    .map(|column| (column.base, column.coef.as_slice()))
                    .chain((start..start + width).map(column))
            })
            .chain((hops..self.point.column_count()).map(column))
    }
}

fn to_fam(core: ClosedFamily, metadata: &[EndpointMeta; 2]) -> Fam {
    let ClosedFamily {
        dim, a, b, hops, ..
    } = core;
    let [a_meta, b_meta] = metadata;
    let end = |core: ChainEnd, meta: &EndpointMeta| FEnd {
        kind: meta.kind.into(),
        leaf: core.ty,
        port: meta.port.clone(),
        cell: meta.cell.clone(),
        comps: core.comps,
        pin: core.pin,
    };
    Fam {
        dim,
        e: [end(a, a_meta), end(b, b_meta)],
        hops,
    }
}

#[cfg(test)]
mod tests {
    use super::super::Hop;
    use super::*;
    use std::mem::size_of;

    fn make(placement: i64) -> Fam {
        let column = |base| AffN {
            base,
            coef: vec![-3, 9],
        };
        let end = |kind, leaf, port: &str, path: Vec<i64>, pin, cell: Option<i64>| FEnd {
            kind,
            leaf: TermKey(leaf),
            port: port.to_owned(),
            cell: cell.map(column),
            comps: path.into_iter().map(column).collect(),
            pin: column(pin),
        };
        Fam {
            dim: vec![1, 1],
            e: [
                end(
                    Kind::Panel(TermKey(8)),
                    8,
                    "",
                    vec![-1, placement],
                    4,
                    None::<i64>,
                ),
                end(
                    Kind::Port,
                    2,
                    "exports[1]/bit",
                    vec![placement, 6, -20],
                    2,
                    Some(-3),
                ),
            ],
            hops: vec![Hop {
                cell_path: vec![column(-8), column(placement), column(13)],
                ty: TermKey(19),
                cable: true,
                pin_in: None,
                pin_out: Some(column(-7)),
            }],
        }
    }

    fn same(actual: &Fam, expected: &Fam) {
        assert_eq!(actual.dim, expected.dim);
        assert_eq!(actual.hops, expected.hops);
        for (end, want) in actual.e.iter().zip(&expected.e) {
            assert_eq!(
                (&end.kind, &end.leaf, &end.port, &end.cell, &end.comps, &end.pin),
                (
                    &want.kind,
                    &want.leaf,
                    &want.port,
                    &want.cell,
                    &want.comps,
                    &want.pin
                ),
            );
        }
    }

    #[test]
    fn stored_exit_layouts_coalesce_across_groups_with_exact_signed_columns() {
        let point = |placement| {
            let mut family = make(placement);
            family.e[1].kind = Kind::Dev;
            family.e[1].cell.as_mut().unwrap().base = placement * 3;
            family
        };
        let ordinals = [2, 4, 6, 8, 11, 17, 23, 101];
        let mut expected = super::super::coalesce::FamilyRuns::default();
        for placement in ordinals {
            expected.push(point(placement));
        }
        let expected: Vec<_> = expected.finish().collect();
        assert_eq!(
            expected
                .iter()
                .map(|family| family.dim.clone())
                .collect::<Vec<_>>(),
            [vec![1, 4], vec![1, 3], vec![1, 1]]
        );

        let mut run = super::super::coalesce::FamilyRuns::default();
        let mut stored = OrderedRoutes::default();
        for (group, placements) in ordinals.chunks(3).enumerate() {
            let mut arena = OpenRoutes::default();
            for &placement in placements {
                arena.push(point(placement)).unwrap();
            }
            let arena = Arc::new(arena);
            for (index, &placement) in placements.iter().enumerate() {
                let row = if group == 1 && index == 0 {
                    ResolvedRow::Family(point(placement))
                } else {
                    ResolvedRow::Point {
                        arena: Arc::clone(&arena),
                        index,
                    }
                };
                if let Some((ready, ())) = run.push_streaming(row, ()) {
                    stored.push_resolved(ready);
                }
            }
        }
        for row in run.finish() {
            stored.push_resolved(row);
        }
        assert_eq!(stored.copied_exit_points, 1);
        assert_eq!(stored.len(), expected.len());
        for (actual, expected) in stored.iter().zip(&expected) {
            same(&actual.as_fam(), expected);
        }
    }

    #[test]
    fn resolved_open_affine_routes_share_geometry_without_changing_their_coordinates() {
        let mut routes = OrderedRoutes::default();
        for placement in 0..128 {
            let mut family = make(placement);
            family.dim = vec![4, 3];
            family.e[1].kind = Kind::Dev;
            routes.push(family);
        }
        for placement in 0..128 {
            let mut expected = make(placement);
            expected.dim = vec![4, 3];
            expected.e[1].kind = Kind::Dev;
            let route = routes.get(placement as usize).unwrap();
            assert!(!matches!(route, RouteRef::Affine(_)));
            same(&route.as_fam(), &expected);
            for side in 0..2 {
                assert_eq!(route.key(side), expected.family(expected.key(side)));
                let end = route.end(side);
                assert_eq!(
                    end.pin_bounds().unwrap(),
                    expected.e[side].pin.bounds(&expected.dim).unwrap()
                );
                for (column, coords) in expected.e[side].comps.iter().enumerate() {
                    assert_eq!(
                        end.bounds(column).unwrap(),
                        coords.bounds(&expected.dim).unwrap()
                    );
                    assert!(!end.fixed(column));
                }
            }
        }
        let keep = 39;
        let previous = routes.get(keep).unwrap().dim().as_ptr();
        let expected = routes.get(keep).unwrap().as_fam().into_owned();
        for ordinal in 0..128 {
            if ordinal != keep {
                routes.discard(ordinal);
            }
        }
        routes.next_round(vec![make(-42)], vec![(1, keep)], true);
        assert_eq!(routes.len(), 2);
        same(&routes.get(0).unwrap().as_fam(), &make(-42));
        let retained = routes.get(1).unwrap();
        assert_eq!(retained.dim().as_ptr(), previous);
        same(&retained.as_fam(), &expected);
        routes.discard(1);
        assert_eq!(routes.ranges.points.coordinate_counts(), [0; 3]);
    }

    #[test]
    fn compact_open_routes_keep_first_use_exact_panel_and_export_clauses() {
        let mut points = OpenRoutes::default();
        let placements = (0..4096).rev().map(|i| i - 2048);
        let example = make(placements.clone().next().unwrap());
        for placement in placements.clone() {
            points.push(make(placement)).unwrap();
        }
        assert_eq!(points.metadata.len(), 1);
        for (ordinal, placement) in placements.enumerate() {
            let route = points.get(ordinal).unwrap();
            let [a, b] = route.ends();
            assert_eq!(
                (a.kind, a.leaf, a.path.to_vec(), a.pin),
                (Kind::Panel(TermKey(8)), TermKey(8), vec![-1, placement], 4)
            );
            assert_eq!(
                (b.kind, b.port, b.cell.unwrap().base, b.pin),
                (Kind::Port, "exports[1]/bit", -3, 2)
            );
            assert_eq!(route.dim(), [1, 1]);
            same(&route.to_fam(), &make(placement));
        }
        let (shapes, core) = points.points.storage_profile();
        assert_eq!(shapes, 1);
        let compact = core + points.point_meta.capacity() * size_of::<usize>();
        let old_per_route = size_of::<Fam>()
            + example
                .e
                .iter()
                .map(|end| {
                    end.port.len()
                        + end.comps.len() * size_of::<AffN>()
                        + (end.comps.len() + 1 + usize::from(end.cell.is_some()))
                            * 2
                            * size_of::<i64>()
                })
                .sum::<usize>()
            + size_of::<Hop>()
            + 3 * size_of::<AffN>()
            + 4 * 2 * size_of::<i64>();
        assert!(compact * 2 < 4096 * old_per_route);
        eprintln!(
            "open route numeric buffers {compact} bytes; old payload lower bound {}",
            4096 * old_per_route
        );

        let mut variable = make(0);
        variable.dim[0] = 2;
        let original = variable.clone();
        same(&points.push(variable).unwrap_err(), &original);
        assert!(points.get(4096).is_none());
    }
}

/// Original route ordinals are stable even if one representation is consumed.
#[derive(Default)]
pub(super) struct OrderedRoutes {
    order: Vec<Slot>,
    points: OpenRoutes,
    ranges: OpenRoutes,
    affine: Vec<Option<Fam>>,
    free_affine: Vec<usize>,
    pub(super) copied_exit_points: usize,
}

/// A coalescer only needs its two newest unmatched families. Finished rows
/// may be stored as borrowed routes while the other exit groups are resolved.
#[derive(Default)]
pub(super) struct ExitRoutes {
    tail: super::coalesce::FamilyRuns,
    ready: OrderedRoutes,
}

/// Resolved rows retain their stored point layout until an actual coalesced
/// run needs an affine family.
pub(super) enum ResolvedRow {
    Family(Fam),
    Point {
        arena: Arc<OpenRoutes>,
        index: usize,
    },
}

impl ResolvedRow {
    pub(super) fn into_family(self) -> Fam {
        match self {
            Self::Family(family) => family,
            Self::Point { arena, index } => arena.get(index).unwrap().to_fam(),
        }
    }
}

impl ExitRoutes {
    pub(super) fn push(&mut self, family: Fam, compact: bool) {
        if !compact {
            self.tail.push(family);
        } else if let Some((family, ())) = self.tail.push_streaming(family, ()) {
            self.ready.push(family);
        }
    }

    pub(super) fn finish(self) -> impl Iterator<Item = ResolvedRow> {
        self.ready
            .into_resolved()
            .chain(self.tail.finish().map(ResolvedRow::Family))
    }
}

#[derive(Clone, Copy)]
struct Slot(RouteOrdinal);

enum SlotLocation {
    Point(usize),
    PackedAffine(usize),
    Affine(usize),
    Taken,
}

impl Slot {
    const TAKEN: Self = Self(RouteOrdinal(3));

    fn point(index: usize) -> Self {
        Self(RouteOrdinal::new(index, 0))
    }

    fn packed_affine(index: usize) -> Self {
        Self(RouteOrdinal::new(index, 1))
    }

    fn affine(index: usize) -> Self {
        Self(RouteOrdinal::new(index, 2))
    }

    fn live(self) -> bool {
        self.0.parts().0 != 3
    }

    fn location(self) -> SlotLocation {
        match self.0.parts() {
            (0, index) => SlotLocation::Point(index),
            (1, index) => SlotLocation::PackedAffine(index),
            (2, index) => SlotLocation::Affine(index),
            _ => SlotLocation::Taken,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum RouteRef<'a> {
    Point(OpenRoute<'a>),
    PackedAffine(OpenRoute<'a>),
    Affine(&'a Fam),
}

pub(super) enum PanelEndRef<'a> {
    Point(OpenEnd<'a>),
    PackedAffine(PackedEnd<'a>),
    Affine(&'a FEnd, &'a [u64]),
}

pub(super) struct PackedEnd<'a> {
    end: OpenEnd<'a>,
    coefficients: &'a [i64],
    dim: &'a [u64],
}

impl PackedEnd<'_> {
    fn coefficients(&self, column: usize) -> &[i64] {
        let rank = self.dim.len();
        &self.coefficients[column * rank..(column + 1) * rank]
    }

    fn bounds(&self, column: usize, base: i64) -> anyhow::Result<Option<(i64, i64)>> {
        super::af(fabric_model::affine::affine_bounds(
            base,
            self.coefficients(column),
            self.dim,
        ))
    }
}

impl OrderedRoutes {
    pub(super) fn len(&self) -> usize {
        self.order.len()
    }

    pub(super) fn push(&mut self, family: Fam) {
        // Keep export clauses in their affine representation until the
        // parent owns them. Resolved panel clauses can share geometry.
        let family = if family.e.iter().all(|end| end.kind != Kind::Port)
            && family
                .e
                .iter()
                .any(|end| matches!(end.kind, Kind::Panel(_)))
        {
            let point = family.dim.iter().all(|&extent| extent == 1);
            let (slot, packed) = if point {
                let index = self.points.point_meta.len();
                (Slot::point(index), self.points.push(family))
            } else {
                let index = self.ranges.point_meta.len();
                (
                    Slot::packed_affine(index),
                    self.ranges.push_variable(family),
                )
            };
            match packed {
                Ok(()) => {
                    self.order.push(slot);
                    return;
                }
                Err(family) => family,
            }
        } else {
            family
        };
        self.push_unpacked(family);
    }

    pub(super) fn push_resolved(&mut self, row: ResolvedRow) {
        match row {
            ResolvedRow::Family(family) => self.push(family),
            ResolvedRow::Point { arena, index } => {
                let ordinal = self.points.point_meta.len();
                self.points.copy_point(arena.get(index).unwrap());
                self.order.push(Slot::point(ordinal));
                self.copied_exit_points += 1;
            }
        }
    }

    pub(super) fn push_unpacked(&mut self, family: Fam) {
        let index = if let Some(index) = self.free_affine.pop() {
            self.affine[index] = Some(family);
            index
        } else {
            let index = self.affine.len();
            self.affine.push(Some(family));
            index
        };
        self.order.push(Slot::affine(index));
    }

    pub(super) fn point_count(&self) -> usize {
        self.points.point_meta.len()
    }

    pub(super) fn point_coordinate_counts(&self) -> [usize; 3] {
        self.points.points.coordinate_counts()
    }

    pub(super) fn point_storage(&self) -> (usize, usize) {
        let (shapes, bytes) = self.points.points.storage_profile();
        (
            shapes,
            bytes + self.points.point_meta.capacity() * std::mem::size_of::<usize>(),
        )
    }

    pub(super) fn affine_storage(&self) -> (usize, usize, usize) {
        let (shapes, bytes) = self.ranges.points.storage_profile();
        (
            self.ranges.point_meta.len(),
            shapes,
            bytes + self.ranges.point_meta.capacity() * std::mem::size_of::<usize>(),
        )
    }

    pub(super) fn retain_live(&mut self) {
        self.order.retain(|slot| slot.live());
    }

    pub(super) fn get(&self, ordinal: usize) -> Option<RouteRef<'_>> {
        Some(match self.order.get(ordinal)?.location() {
            SlotLocation::Point(index) => RouteRef::Point(self.points.get(index)?),
            SlotLocation::PackedAffine(index) => RouteRef::PackedAffine(self.ranges.get(index)?),
            SlotLocation::Affine(index) => RouteRef::Affine(self.affine[index].as_ref()?),
            SlotLocation::Taken => return None,
        })
    }

    pub(super) fn take(&mut self, ordinal: usize) -> Option<Fam> {
        match std::mem::replace(self.order.get_mut(ordinal)?, Slot::TAKEN).location() {
            SlotLocation::Point(index) => {
                let family = self.points.get(index)?.to_fam();
                self.points.release(index);
                Some(family)
            }
            SlotLocation::PackedAffine(index) => {
                let family = self.ranges.get(index)?.to_fam();
                self.ranges.release(index);
                Some(family)
            }
            SlotLocation::Affine(index) => {
                self.free_affine.push(index);
                self.affine[index].take()
            }
            SlotLocation::Taken => None,
        }
    }

    pub(super) fn discard(&mut self, ordinal: usize) {
        match std::mem::replace(&mut self.order[ordinal], Slot::TAKEN).location() {
            SlotLocation::Point(index) => self.points.release(index),
            SlotLocation::PackedAffine(index) => self.ranges.release(index),
            SlotLocation::Affine(index) => {
                self.affine[index] = None;
                self.free_affine.push(index);
            }
            SlotLocation::Taken => {}
        }
    }

    pub(super) fn is_live(&self, ordinal: usize) -> bool {
        self.order[ordinal].live()
    }

    /// Unchanged routes keep their arena addresses while their ordinals move.
    /// Carried pairs specify their new and previous ordinals in new order.
    pub(super) fn next_round(
        &mut self,
        fresh: Vec<Fam>,
        carried: Vec<(usize, usize)>,
        compact: bool,
    ) {
        let len = fresh.len() + carried.len();
        let order = std::mem::replace(&mut self.order, Vec::with_capacity(len));
        self.points.clear_if_empty();
        self.ranges.clear_if_empty();
        let mut fresh = fresh.into_iter();
        let mut carried = carried.into_iter().peekable();
        for ordinal in 0..len {
            if carried.peek().is_some_and(|&(new, _)| new == ordinal) {
                let (_, old) = carried.next().unwrap();
                self.order.push(order[old]);
                continue;
            }
            let family = fresh.next().unwrap();
            if compact {
                self.push(family);
            } else {
                self.push_unpacked(family);
            }
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = RouteRef<'_>> {
        (0..self.len()).filter_map(|index| self.get(index))
    }

    pub(super) fn into_iter(mut self) -> impl Iterator<Item = Fam> {
        (0..self.len()).filter_map(move |index| self.take(index))
    }

    fn into_resolved(self) -> impl Iterator<Item = ResolvedRow> {
        let Self {
            order,
            points,
            mut ranges,
            mut affine,
            ..
        } = self;
        let points = (!points.point_meta.is_empty()).then(|| Arc::new(points));
        order
            .into_iter()
            .filter_map(move |slot| match slot.location() {
                SlotLocation::Point(index) => Some(ResolvedRow::Point {
                    arena: Arc::clone(points.as_ref().unwrap()),
                    index,
                }),
                SlotLocation::PackedAffine(index) => {
                    let family = ranges.get(index).unwrap().to_fam();
                    ranges.release(index);
                    Some(ResolvedRow::Family(family))
                }
                SlotLocation::Affine(index) => affine[index].take().map(ResolvedRow::Family),
                SlotLocation::Taken => None,
            })
    }
}

impl<'a> RouteRef<'a> {
    pub(super) fn dim(self) -> &'a [u64] {
        match self {
            Self::Point(point) | Self::PackedAffine(point) => point.dim(),
            Self::Affine(family) => &family.dim,
        }
    }

    pub(super) fn is_point(self) -> bool {
        self.dim().iter().all(|&n| n == 1)
    }

    pub(super) fn end(self, side: usize) -> PanelEndRef<'a> {
        match self {
            Self::Point(point) => PanelEndRef::Point(point.end(side)),
            Self::PackedAffine(route) => PanelEndRef::PackedAffine(PackedEnd {
                end: route.end(side),
                coefficients: route.point.endpoint_coefficients(side),
                dim: route.dim(),
            }),
            Self::Affine(family) => PanelEndRef::Affine(&family.e[side], &family.dim),
        }
    }

    pub(super) fn as_fam(self) -> std::borrow::Cow<'a, Fam> {
        match self {
            Self::Point(point) | Self::PackedAffine(point) => {
                std::borrow::Cow::Owned(point.to_fam())
            }
            Self::Affine(family) => std::borrow::Cow::Borrowed(family),
        }
    }

    pub(super) fn key(self, side: usize) -> super::FamilyN {
        match self {
            Self::Point(point) | Self::PackedAffine(point) => {
                let depth = point.end(side).path.len();
                let columns = std::iter::once(depth)
                    .chain(0..depth)
                    .map(|column| point.point.endpoint_affine(side, column))
                    .collect();
                super::FamilyN::new(point.dim().to_vec(), columns)
            }
            Self::Affine(family) => family.family(family.key(side)),
        }
    }
}

impl<'a> PanelEndRef<'a> {
    pub(super) fn kind(&self) -> Kind {
        match self {
            Self::Point(end) => end.kind,
            Self::PackedAffine(end) => end.end.kind,
            Self::Affine(end, _) => end.kind,
        }
    }

    pub(super) fn depth(&self) -> usize {
        match self {
            Self::Point(end) => end.path.len(),
            Self::PackedAffine(end) => end.end.path.len(),
            Self::Affine(end, _) => end.comps.len(),
        }
    }

    pub(super) fn pin(&self) -> i64 {
        match self {
            Self::Point(end) => end.pin,
            Self::PackedAffine(end) => end.end.pin,
            Self::Affine(end, _) => end.pin.base,
        }
    }

    pub(super) fn coordinate(&self, index: usize) -> i64 {
        match self {
            Self::Point(end) => end.path.get(index),
            Self::PackedAffine(end) => end.end.path.get(index),
            Self::Affine(end, _) => end.comps[index].base,
        }
    }

    pub(super) fn compare_path(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Point(a), Self::Point(b)) => a.path.compare(b.path),
            _ => (0..self.depth())
                .map(|i| self.coordinate(i))
                .cmp((0..other.depth()).map(|i| other.coordinate(i))),
        }
    }

    pub(super) fn fixed(&self, index: usize) -> bool {
        match self {
            Self::Point(_) => true,
            Self::PackedAffine(end) => end
                .coefficients(index)
                .iter()
                .zip(end.dim)
                .all(|(&c, &n)| c == 0 || n <= 1),
            Self::Affine(end, dim) => end.comps[index]
                .coef
                .iter()
                .zip(*dim)
                .all(|(&c, &n)| c == 0 || n <= 1),
        }
    }

    pub(super) fn bounds(&self, index: usize) -> anyhow::Result<Option<(i64, i64)>> {
        match self {
            Self::Point(end) => Ok(Some((end.path.get(index), end.path.get(index)))),
            Self::PackedAffine(end) => end.bounds(index, end.end.path.get(index)),
            Self::Affine(end, dim) => super::af(end.comps[index].bounds(dim)),
        }
    }

    pub(super) fn pin_bounds(&self) -> anyhow::Result<Option<(i64, i64)>> {
        match self {
            Self::Point(end) => Ok(Some((end.pin, end.pin))),
            Self::PackedAffine(end) => end.bounds(end.end.path.len(), end.end.pin),
            Self::Affine(end, dim) => super::af(end.pin.bounds(dim)),
        }
    }
}

pub(super) trait PanelSource: Sync {
    fn route(&self, index: usize) -> RouteRef<'_>;

    fn key_slot(&self, _: (usize, usize)) -> Option<&PanelKeySlot> {
        None
    }
}

pub(super) struct CachedPanelSource<'a> {
    pub(super) routes: &'a OrderedRoutes,
    pub(super) keys: &'a [[PanelKeySlot; 2]],
}

impl PanelSource for CachedPanelSource<'_> {
    fn route(&self, index: usize) -> RouteRef<'_> {
        self.routes.route(index)
    }

    fn key_slot(&self, (index, side): (usize, usize)) -> Option<&PanelKeySlot> {
        self.keys.get(index).map(|keys| &keys[side])
    }
}

impl PanelSource for OrderedRoutes {
    fn route(&self, index: usize) -> RouteRef<'_> {
        self.get(index).unwrap()
    }
}

impl PanelSource for [Fam] {
    fn route(&self, index: usize) -> RouteRef<'_> {
        RouteRef::Affine(&self[index])
    }
}

impl PanelSource for Vec<Fam> {
    fn route(&self, index: usize) -> RouteRef<'_> {
        self.as_slice().route(index)
    }
}

#[cfg(test)]
impl<const N: usize> PanelSource for [Fam; N] {
    fn route(&self, index: usize) -> RouteRef<'_> {
        self.as_slice().route(index)
    }
}
