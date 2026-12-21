use super::fixed_closed::{Coordinates, FixedEnd, FixedHop, FixedRoute};
use super::open_routes::{OpenRoute, RouteRef};
use super::{konst, narrow, AffN, FEnd, Fam, Hop, Kind, PanelIntersection, Result, TermKey};
use anyhow::Context;
use std::borrow::Cow;

/// A side of a fixed match. Stored point coordinates can be projected from
/// their original buffers when every source slot is zero.
pub(super) enum SlotRoute<'a> {
    Point(OpenRoute<'a>),
    Family(Cow<'a, Fam>),
}

impl<'a> SlotRoute<'a> {
    pub(super) fn new(route: RouteRef<'a>, anchor: Option<&'a Fam>) -> Self {
        if let Some(anchor) = anchor {
            return Self::Family(Cow::Borrowed(anchor));
        }
        match route {
            RouteRef::Point(point) => Self::Point(point),
            _ => Self::Family(route.as_fam()),
        }
    }

    pub(super) fn rank(&self) -> usize {
        match self {
            Self::Point(route) => route.dim().len(),
            Self::Family(family) => family.dim.len(),
        }
    }

    pub(super) fn for_slots(self, start: usize, intersection: &PanelIntersection) -> Self {
        if let Self::Point(point) = self {
            let rank = point.dim().len();
            if rank == 0 || (start..start + rank).any(|axis| intersection.slot(axis) != Some(0)) {
                return Self::Family(Cow::Owned(point.to_fam()));
            }
        }
        self
    }

    pub(super) fn projection<'s>(
        &'s self,
        column: &'s ColumnProjection<'s>,
    ) -> PanelProjection<'s> {
        match self {
            Self::Point(route) => PanelProjection::Point(*route),
            Self::Family(family) => PanelProjection::Family(family, column),
        }
    }
}

/// Check the same projection used for an owned join against a proposed point.
/// A wide or unusual operand goes through the ordered owned projection.
pub(super) fn matches_fixed_slots(
    (left, left_side): (SlotRoute<'_>, usize),
    (right, right_side): (SlotRoute<'_>, usize),
    intersection: &PanelIntersection,
    expected: FixedRoute<'_>,
) -> Result<bool> {
    let (left_rank, right_rank) = (left.rank(), right.rank());
    let mut slots = [0i64; 32];
    if left_rank == 0 || right_rank == 0 || left_rank + right_rank > slots.len() {
        return Ok(false);
    }
    for (axis, slot) in slots[..left_rank + right_rank].iter_mut().enumerate() {
        *slot = narrow(i128::from(
            intersection
                .slot(axis)
                .context("missing fixed panel slot")?,
        ))?;
    }
    let (left_slots, right_slots) = slots[..left_rank + right_rank].split_at(left_rank);
    if matches!(&left, SlotRoute::Point(_)) && left_slots.iter().any(|&n| n != 0)
        || matches!(&right, SlotRoute::Point(_)) && right_slots.iter().any(|&n| n != 0)
    {
        return Ok(false);
    }
    let [a, b] = expected.ends();
    if !matches_fixed_end(&left, 1 - left_side, left_slots, a)?
        || !matches_fixed_end(&right, 1 - right_side, right_slots, b)?
    {
        return Ok(false);
    }
    let mut hops = expected.hops();
    if !matches_fixed_hops(&left, left_side == 0, left_slots, &mut hops)? {
        return Ok(false);
    }
    let Some(panel) = hops.next() else {
        return Ok(false);
    };
    if panel.cable
        || panel.pin_in != Some(fixed_pin(&left, left_side, left_slots)?)
        || panel.pin_out != Some(fixed_pin(&right, right_side, right_slots)?)
    {
        return Ok(false);
    }
    let panel_matches = match &left {
        SlotRoute::Point(route) => {
            let end = route.end(left_side);
            panel.ty == end.leaf && panel.cells == end.path
        }
        SlotRoute::Family(family) => {
            let end = &family.e[left_side];
            panel.ty == end.leaf && matches_cells(panel.cells, &end.comps, left_slots)?
        }
    };
    Ok(panel_matches
        && matches_fixed_hops(&right, right_side == 1, right_slots, &mut hops)?
        && hops.next().is_none())
}

fn fixed_value(column: &AffN, slots: &[i64]) -> Result<i64> {
    let mut value = i128::from(column.base);
    for (&coefficient, &slot) in column.coef.iter().zip(slots) {
        value = value
            .checked_add(i128::from(coefficient) * i128::from(slot))
            .context("affine overflow")?;
    }
    narrow(value)
}

fn matches_cells(expected: Coordinates<'_>, columns: &[AffN], slots: &[i64]) -> Result<bool> {
    if expected.len() != columns.len() {
        return Ok(false);
    }
    for (coordinate, column) in expected.iter().zip(columns) {
        if fixed_value(column, slots)? != coordinate {
            return Ok(false);
        }
    }
    Ok(true)
}

fn fixed_pin(route: &SlotRoute<'_>, side: usize, slots: &[i64]) -> Result<i64> {
    match route {
        SlotRoute::Point(route) => Ok(route.end(side).pin),
        SlotRoute::Family(family) => fixed_value(&family.e[side].pin, slots),
    }
}

fn matches_fixed_end(
    route: &SlotRoute<'_>,
    side: usize,
    slots: &[i64],
    expected: FixedEnd<'_>,
) -> Result<bool> {
    match route {
        SlotRoute::Point(route) => {
            let end = route.end(side);
            Ok(end.kind == Kind::Dev
                && end.port.is_empty()
                && end.cell.is_none()
                && expected.ty == end.leaf
                && expected.pin == end.pin
                && expected.cells == end.path)
        }
        SlotRoute::Family(family) => {
            let end = &family.e[side];
            Ok(end.kind == Kind::Dev
                && end.port.is_empty()
                && end.cell.is_none()
                && expected.ty == end.leaf
                && expected.pin == fixed_value(&end.pin, slots)?
                && matches_cells(expected.cells, &end.comps, slots)?)
        }
    }
}

fn matches_fixed_hops<'a>(
    route: &SlotRoute<'_>,
    reverse: bool,
    slots: &[i64],
    expected: &mut impl Iterator<Item = FixedHop<'a>>,
) -> Result<bool> {
    let count = match route {
        SlotRoute::Point(route) => route.hops().len(),
        SlotRoute::Family(family) => family.hops.len(),
    };
    for index in 0..count {
        let Some(hop) = expected.next() else {
            return Ok(false);
        };
        let at = if reverse { count - 1 - index } else { index };
        let mut pins = [hop.pin_in, hop.pin_out];
        if reverse {
            pins.swap(0, 1);
        }
        let matched = match route {
            SlotRoute::Point(route) => {
                let source = route.hops().nth(at).unwrap();
                hop.ty == source.ty
                    && hop.cable == source.cable
                    && pins == [source.pin_in, source.pin_out]
                    && hop.cells == source.cells
            }
            SlotRoute::Family(family) => {
                let source = &family.hops[at];
                hop.ty == source.ty
                    && hop.cable == source.cable
                    && pins[0]
                        == source
                            .pin_in
                            .as_ref()
                            .map(|pin| fixed_value(pin, slots))
                            .transpose()?
                    && pins[1]
                        == source
                            .pin_out
                            .as_ref()
                            .map(|pin| fixed_value(pin, slots))
                            .transpose()?
                    && matches_cells(hop.cells, &source.cell_path, slots)?
            }
        };
        if !matched {
            return Ok(false);
        }
    }
    Ok(true)
}

type ColumnProjection<'a> = dyn Fn(&AffN) -> Result<AffN> + 'a;

pub(super) enum PanelProjection<'a> {
    Point(OpenRoute<'a>),
    Family(&'a Fam, &'a ColumnProjection<'a>),
}

impl PanelProjection<'_> {
    pub(super) fn hop_count(&self) -> usize {
        match self {
            Self::Point(point) => point.hops().len(),
            Self::Family(family, _) => family.hops.len(),
        }
    }

    pub(super) fn append_hops(&self, reverse: bool, hops: &mut Vec<Hop>) -> Result<()> {
        match self {
            Self::Point(point) => {
                let start = hops.len();
                for hop in point.hops() {
                    let mut projected = Hop {
                        cell_path: hop.cells.iter().map(|base| konst(base, 1)).collect(),
                        ty: hop.ty,
                        cable: hop.cable,
                        pin_in: hop.pin_in.map(|base| konst(base, 1)),
                        pin_out: hop.pin_out.map(|base| konst(base, 1)),
                    };
                    if reverse {
                        projected = projected.reversed();
                    }
                    hops.push(projected);
                }
                if reverse {
                    hops[start..].reverse();
                }
            }
            Self::Family(family, column) => {
                if reverse {
                    for hop in family.hops.iter().rev() {
                        hops.push(hop.map(column)?.reversed());
                    }
                } else {
                    for hop in &family.hops {
                        hops.push(hop.map(column)?);
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn path(&self, side: usize) -> Result<Vec<AffN>> {
        match self {
            Self::Point(route) => Ok(route
                .end(side)
                .path
                .iter()
                .map(|base| konst(base, 1))
                .collect()),
            Self::Family(family, column) => family.e[side].comps.iter().map(column).collect(),
        }
    }

    pub(super) fn leaf(&self, side: usize) -> TermKey {
        match self {
            Self::Point(route) => route.end(side).leaf,
            Self::Family(family, _) => family.e[side].leaf,
        }
    }

    pub(super) fn pin(&self, side: usize) -> Result<AffN> {
        match self {
            Self::Point(route) => Ok(konst(route.end(side).pin, 1)),
            Self::Family(family, column) => column(&family.e[side].pin),
        }
    }

    pub(super) fn end(&self, side: usize) -> Result<FEnd> {
        match self {
            Self::Point(route) => {
                let point = route.end(side);
                Ok(FEnd {
                    kind: point.kind,
                    leaf: point.leaf,
                    port: point.port.to_owned(),
                    cell: point.cell.map(|column| konst(column.base, 1)),
                    comps: point.path.iter().map(|base| konst(base, 1)).collect(),
                    pin: konst(point.pin, 1),
                })
            }
            Self::Family(family, column) => family.e[side].map(column),
        }
    }
}
