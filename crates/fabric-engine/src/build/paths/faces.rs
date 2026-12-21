//! The normalized wire ranges and closed path counts of plain cable faces.

use super::{saved::hold_closed_path_classes_from, ClosedPathClasses};
use crate::build::{
    internal::{End, PinsOf},
    reach::merged,
    routes::{CableTypeRow, FaceRow, ModelSource},
    wiring::WireSource,
};
use crate::model_store::StoredModel;
use crate::term_graph::chains::ChainSource;
use anyhow::{Context, Result};
use fabric_model::{
    normalized::{Table, TermKey},
    CableMedium,
};
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, BTreeSet};

/// The plain cables of an optical model. Their complete lane populations
/// close and each cable end mates one whole device or panel face.
pub struct PlainCablePathUsage {
    classes: ClosedPathClasses,
    cells: u128,
    lanes_per_cable: u64,
}

impl PlainCablePathUsage {
    pub fn classes(&self) -> &ClosedPathClasses {
        &self.classes
    }

    pub(crate) fn into_classes(self) -> ClosedPathClasses {
        self.classes
    }

    /// If fewer than one cable's worth of lanes join any device pair, each
    /// occupied composite cable serves multiple route tuples. Whole faces
    /// ensure that two lanes of the same tuple join the same device pair.
    pub fn shared_segments(&self, maximum_pair_lanes: u64) -> Option<u128> {
        (maximum_pair_lanes > 0
            && maximum_pair_lanes < self.lanes_per_cable
            && self.classes.values().flat_map(BTreeMap::keys).all(|link| {
                link.steps.first().is_some_and(|step| step.cable)
                    && link.steps.last().is_some_and(|step| step.cable)
                    && link.steps.iter().filter(|step| step.cable).count() >= 2
            }))
        .then_some(self.cells)
    }
}

/// MK7 has no differently spelled conductor ends when every occupied face
/// has the same self-mating connector and internal links declare no contacts.
pub fn prove_plain_cable_self_mating(stored: &StoredModel) -> Result<bool> {
    let Some(usage) = prove_plain_cable_path_usage(stored)? else {
        return Ok(false);
    };
    usage.proves_self_mating(&stored.model)
}

impl PlainCablePathUsage {
    /// Check connector compatibility using the same complete lane populations.
    pub fn proves_self_mating(&self, model: &fabric_model::normalized::Model) -> Result<bool> {
        let Some(connectors) = model.root_facts.get("authored_connectors") else {
            return Ok(false);
        };
        let fabric = fabric_model::FabricDef {
            authored_connectors: serde_json::from_value(connectors.clone())?,
            ..Default::default()
        };
        let catalog = fabric
            .checked_connector_catalog()
            .map_err(anyhow::Error::msg)?;
        let mut common = None;
        for (key, row) in &model.rows {
            if key.table != Table::CableTypes {
                continue;
            }
            let ty: CableTypeRow = serde_json::from_value(row.clone())?;
            for end in ty.ends {
                if !end.mates_itself
                    || !catalog.mates_itself(&end.connector)
                    || common
                        .as_ref()
                        .is_some_and(|spelling| spelling != &end.connector)
                {
                    return Ok(false);
                }
                common = Some(end.connector);
            }
        }
        let Some(common) = common else {
            return Ok(false);
        };
        for (key, row) in &model.rows {
            if key.table != Table::Faces {
                continue;
            }
            let face: FaceRow = serde_json::from_value(row.clone())?;
            if face.face.is_some()
                && face.lanes.map(u64::from) == Some(self.lanes_per_cable)
                && face.connector.as_deref() != Some(common.as_str())
            {
                return Ok(false);
            }
        }
        let wires = ModelSource::new(model, model);
        for &term in model.terms.keys() {
            if wires.kind(term)? == Some(ComponentKind::InternalLink)
                && wires.has_internal_contacts(term)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Check route occupancy against normalized wiring and count every cable face.
pub fn prove_plain_cable_path_usage(stored: &StoredModel) -> Result<Option<PlainCablePathUsage>> {
    prove_plain_cable_path_usage_from(
        stored,
        &[stored.graph.packed("tg_link")],
        &[stored.graph.packed("tg_closed")],
    )
}

/// The same path proof using only the verified compact link and closed
/// sections. A reader can hold these without loading cable identity rows.
pub fn prove_plain_cable_path_usage_from(
    stored: &StoredModel,
    links: &[crate::term_graph::PackedRows<'_>],
    closed: &[crate::term_graph::PackedRows<'_>],
) -> Result<Option<PlainCablePathUsage>> {
    let model = &stored.model;
    let Some(classes) = hold_closed_path_classes_from(stored, links, closed)? else {
        return Ok(None);
    };
    let mut cables = BTreeMap::new();
    let mut faces = BTreeMap::new();
    for (key, row) in &model.rows {
        match key.table {
            Table::CableTypes => {
                let ty: CableTypeRow = serde_json::from_value(row.clone())?;
                cables.insert(key.term, ty);
            }
            Table::Faces => {
                let face: FaceRow = serde_json::from_value(row.clone())?;
                if faces
                    .insert((key.term, u64::from(face.pin)), face)
                    .is_some()
                {
                    return Ok(None);
                }
            }
            _ => {}
        }
    }
    let order = model.terms_bottom_up();
    let mut copies = BTreeMap::from([(model.root, 1u128)]);
    for &term in order.iter().rev() {
        let here = copies.get(&term).copied().unwrap_or_default();
        for child in model.cells_of(term) {
            let count = copies.entry(child.child).or_default();
            *count = count
                .checked_add(here)
                .context("placed cable count overflow")?;
        }
    }
    let installed = crate::term_graph::cable_totals(model)?;
    let wires = ModelSource::new(model, model);
    prove_usage(
        &wires,
        &order,
        &copies,
        &cables,
        &faces,
        classes,
        Some(&installed),
    )
}

/// The producer's closed families and peer faces come from the same term facts
/// that populate the normalized model. No containing placement is visited.
pub(crate) fn source_plain_cable_path_usage(
    cx: &crate::build::BuildCx<'_>,
) -> Result<Option<PlainCablePathUsage>> {
    use crate::build::{
        constraints::Whole,
        paths::{flat_of, PathSigs, Paths},
        routes::{CableTypes, Faces},
    };
    let mut order: Vec<_> = cx.ids().keys().collect();
    order.sort_by_key(|&term| cx.ids().block(term).height);
    let table = cx.get::<PathSigs>(Whole)?;
    let mut classes = ClosedPathClasses::new();
    let mut copies = BTreeMap::new();
    let mut cables = BTreeMap::new();
    let mut faces = BTreeMap::new();
    for &term in &order {
        copies.insert(term, cx.ids().block(term).placements);
        if let Some(cable) = cx.get::<CableTypes>(term)?.as_ref() {
            cables.insert(term, cable.as_ref().clone());
        }
        for (_, face) in cx.get::<Faces>(term)?.iter() {
            faces.insert((term, u64::from(face.pin)), face.clone());
        }
        for &(id, count) in &cx.get::<Paths>(term)?.closed {
            let flat = flat_of(&table, &table.link_sig(id)).canonical();
            let entry = classes.entry(term).or_default().entry(flat).or_default();
            *entry = entry
                .checked_add(count)
                .context("source closed path count overflow")?;
        }
    }
    prove_usage(cx, &order, &copies, &cables, &faces, classes, None)
}

fn prove_usage(
    wires: &impl WireSource,
    order: &[TermKey],
    copies: &BTreeMap<TermKey, u128>,
    cables: &BTreeMap<TermKey, CableTypeRow>,
    faces: &BTreeMap<(TermKey, u64), FaceRow>,
    classes: ClosedPathClasses,
    installed: Option<&BTreeMap<u32, u128>>,
) -> Result<Option<PlainCablePathUsage>> {
    let mut widths = BTreeMap::new();
    let mut common = None;
    for (&term, ty) in cables {
        let lanes = u64::try_from(ty.lane_map.len())?;
        if ty.medium != CableMedium::Fiber
            || lanes == 0
            || common.replace(lanes).is_some_and(|width| width != lanes)
            || ty.ends.iter().any(|end| !whole_pin_group(&end.pins, lanes))
        {
            return Ok(None);
        }
        widths.insert(
            term,
            ty.ends.iter().map(|end| u64::from(end.pins[0])).collect(),
        );
    }
    let Some(width) = common else { return Ok(None) };
    let mut occupied = BTreeMap::<u32, u128>::new();
    for (term, links) in &classes {
        for (link, &count) in links {
            let lanes = u128::from(count)
                .checked_mul(copies.get(term).copied().unwrap_or_default())
                .context("closed path usage overflow")?;
            for step in link.steps.iter().filter(|step| step.cable) {
                let used = occupied.entry(step.ty.0).or_default();
                *used = used
                    .checked_add(lanes)
                    .context("closed cable usage overflow")?;
            }
        }
    }
    let cells: BTreeMap<_, _> = widths
        .keys()
        .filter_map(|term| {
            let here = copies.get(term).copied().unwrap_or_default();
            (here > 0).then_some((term.0, here))
        })
        .collect();
    if cells.is_empty()
        || installed.is_some_and(|expected| *expected != cells)
        || cells.len() != occupied.len()
        || cells
            .iter()
            .any(|(ty, count)| count.checked_mul(u128::from(width)) != occupied.get(ty).copied())
    {
        return Ok(None);
    }
    let total = cells
        .values()
        .try_fold(0u128, |total, count| total.checked_add(*count))
        .context("cable population overflow")?;
    let profile = FaceProfile {
        width,
        cables: widths,
    };
    let Some(faces) = profile.count_mated_faces(faces, wires, order, copies)? else {
        return Ok(None);
    };
    Ok(
        (total.checked_mul(2) == Some(faces)).then_some(PlainCablePathUsage {
            classes,
            cells: total,
            lanes_per_cable: width,
        }),
    )
}

fn whole_pin_group(pins: &[u32], width: u64) -> bool {
    let Some(&first) = pins.first() else {
        return false;
    };
    let first = u64::from(first);
    first % width == 0 && pins.iter().copied().map(u64::from).eq(first..first + width)
}

type Interval = (u64, u64);
type Net = (TermKey, u32);
type Ranges = BTreeMap<Net, Vec<Interval>>;

fn intersect(a: Interval, b: Interval) -> Option<Interval> {
    let lo = a.0.max(b.0);
    let hi = a.1.min(b.1);
    (lo < hi).then_some((lo, hi))
}

#[derive(Clone, Copy)]
struct StubLink {
    window: Interval,
    target: Net,
    target_offset: u64,
}

struct FaceProfile {
    width: u64,
    cables: BTreeMap<TermKey, Vec<u64>>,
}

impl FaceProfile {
    /// Propagate only the cable's intervals through stubs. A class can contain
    /// logical wiring on other bits, even when all of its cable faces are whole.
    fn cable_ranges(&self, wires: &impl WireSource, order: &[TermKey]) -> Result<Option<Ranges>> {
        let mut links = BTreeMap::<Net, Vec<StubLink>>::new();
        let mut ranges = Ranges::new();
        for &term in order {
            for (class, net) in wires.pins(term)?.nets.iter().enumerate() {
                let here = (term, u32::try_from(class)?);
                for entry in &net.ends {
                    let window = window(entry.offset, entry.len)?;
                    match entry.end {
                        End::Part { cell, .. }
                            if self.cables.contains_key(&wires.child(term, cell)) =>
                        {
                            ranges.entry(here).or_default().push(window);
                        }
                        End::Stub {
                            cell,
                            class,
                            offset,
                        } => {
                            let target = (wires.child(term, cell), class.0);
                            let child_window = (
                                offset,
                                offset
                                    .checked_add(entry.len)
                                    .context("stub range overflow")?,
                            );
                            links.entry(here).or_default().push(StubLink {
                                window,
                                target,
                                target_offset: offset,
                            });
                            links.entry(target).or_default().push(StubLink {
                                window: child_window,
                                target: here,
                                target_offset: entry.offset,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        for intervals in ranges.values_mut() {
            *intervals = merged(std::mem::take(intervals));
        }
        for _ in 0..order.len().saturating_mul(2) {
            let mut updates = Ranges::new();
            for (net, intervals) in &ranges {
                for link in links.get(net).into_iter().flatten() {
                    for &range in intervals {
                        if let Some((lo, hi)) = intersect(link.window, range) {
                            if !self.aligned([link.window.0, link.window.1, link.target_offset]) {
                                return Ok(None);
                            }
                            updates.entry(link.target).or_default().push(translate(
                                (lo, hi),
                                link.window.0,
                                link.target_offset,
                            )?);
                        }
                    }
                }
            }
            let mut changed = false;
            for (net, update) in updates {
                let previous = ranges.entry(net).or_default();
                let next = merged(previous.iter().copied().chain(update).collect());
                changed |= *previous != next;
                *previous = next;
            }
            if !changed {
                return Ok(Some(ranges));
            }
        }
        Ok(None)
    }

    fn aligned(&self, offsets: impl IntoIterator<Item = u64>) -> bool {
        offsets.into_iter().all(|offset| offset % self.width == 0)
    }

    fn count_mated_faces(
        &self,
        faces: &BTreeMap<(TermKey, u64), FaceRow>,
        wires: &impl WireSource,
        order: &[TermKey],
        copies: &BTreeMap<TermKey, u128>,
    ) -> Result<Option<u128>> {
        let Some(ranges) = self.cable_ranges(wires, order)? else {
            return Ok(None);
        };
        let mut proved_groups = BTreeSet::new();
        let mut exposed = BTreeMap::<Net, Vec<NetTally>>::new();
        let mut total = 0u128;
        for &term in order {
            let pins = wires.pins(term)?;
            let mut terminals = BTreeMap::<_, Vec<Interval>>::new();
            let mut stubs = BTreeMap::<_, Vec<Interval>>::new();
            for (&net, intervals) in ranges.range((term, 0)..=(term, u32::MAX)) {
                let mut events = BTreeMap::<u64, Tally>::new();
                for &interval in intervals {
                    event(
                        &mut events,
                        interval,
                        Tally {
                            optical: 1,
                            ..Default::default()
                        },
                    );
                }
                if term != wires.root() {
                    if !self.add_exports(&pins, net, intervals, &mut events)? {
                        return Ok(None);
                    }
                }
                let Some(wiring) = pins.nets.get(net.1 as usize) else {
                    return Ok(None);
                };
                for entry in &wiring.ends {
                    let connection = window(entry.offset, entry.len)?;
                    for reach in intervals
                        .iter()
                        .filter_map(|&range| intersect(connection, range))
                    {
                        if !self.aligned([connection.0, connection.1, reach.0, reach.1]) {
                            return Ok(None);
                        }
                        match entry.end {
                            End::Part { cell, pin } => {
                                let child = wires.child(term, cell);
                                let first = u64::from(pin.0);
                                if !self.aligned([first]) {
                                    return Ok(None);
                                }
                                let ends = translate(reach, connection.0, first)?;
                                terminals.entry(cell).or_default().push(ends);
                                let cable = self.cables.get(&child);
                                if cable.is_none()
                                    && !matches!(
                                        wires.kind(child)?,
                                        Some(
                                            ComponentKind::Computer
                                                | ComponentKind::Switch
                                                | ComponentKind::Panel
                                        )
                                    )
                                {
                                    return Ok(None);
                                }
                                for first in (ends.0..ends.1).step_by(usize::try_from(self.width)?)
                                {
                                    if proved_groups.insert((child, first)) {
                                        let whole = if let Some(cable) = cable {
                                            cable.contains(&first)
                                        } else {
                                            self.whole_peer_face(wires, faces, child, first)?
                                        };
                                        if !whole {
                                            return Ok(None);
                                        }
                                    }
                                }
                                let count = if cable.is_some() {
                                    Tally {
                                        cables: 1,
                                        ..Default::default()
                                    }
                                } else {
                                    Tally {
                                        peers: 1,
                                        ..Default::default()
                                    }
                                };
                                event(&mut events, reach, count);
                            }
                            End::Stub {
                                cell,
                                class,
                                offset,
                            } => {
                                let bounds = translate(reach, connection.0, offset)?;
                                stubs.entry((cell, class.0)).or_default().push(bounds);
                                let child_net = (wires.child(term, cell), class.0);
                                for child in exposed.get(&child_net).into_iter().flatten() {
                                    if let Some((a, b)) = intersect(bounds, child.range) {
                                        event(
                                            &mut events,
                                            translate((a, b), bounds.0, reach.0)?,
                                            child.count,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                let Some((ended, continues)) = finish_net(events, self.width) else {
                    return Ok(None);
                };
                let here = ended
                    .checked_mul(copies.get(&term).copied().unwrap_or_default())
                    .context("placed face count overflow")?;
                total = total
                    .checked_add(here)
                    .context("placed face count overflow")?;
                exposed.insert(net, continues);
            }
            if duplicates(terminals) || duplicates(stubs) {
                return Ok(None);
            }
        }
        Ok(Some(total))
    }

    fn add_exports(
        &self,
        pins: &PinsOf,
        net: Net,
        ranges: &[Interval],
        events: &mut BTreeMap<u64, Tally>,
    ) -> Result<bool> {
        let mut exported = Vec::new();
        for stub in pins.stubs.iter().filter(|stub| stub.net.0 == net.1) {
            let coverage = window(stub.net_offset, stub.len)?;
            for &range in ranges {
                if let Some(reach) = intersect(coverage, range) {
                    if !self.aligned([stub.offset, coverage.0, coverage.1]) {
                        return Ok(false);
                    }
                    exported.push(reach);
                }
            }
        }
        for span in merged(exported) {
            event(
                events,
                span,
                Tally {
                    exports: 1,
                    ..Default::default()
                },
            );
        }
        Ok(true)
    }

    fn whole_peer_face(
        &self,
        wires: &impl WireSource,
        faces: &BTreeMap<(TermKey, u64), FaceRow>,
        part: TermKey,
        first: u64,
    ) -> Result<bool> {
        let Some(face) = faces
            .get(&(part, first))
            .and_then(|row| row.face.as_deref())
        else {
            return Ok(false);
        };
        let exports = wires.exports(part)?;
        Ok((0..self.width).all(|i| {
            let pin = first + i;
            u32::try_from(pin).is_ok_and(|pin| !exports.contains_key(&pin))
                && faces.get(&(part, pin)).is_some_and(|row| {
                    row.face.as_deref() == Some(face)
                        && row.lane.map(u64::from) == Some(i)
                        && row.lanes.map(u64::from) == Some(self.width)
                })
        }))
    }
}

fn window(first: u64, length: u64) -> Result<Interval> {
    Ok((
        first,
        first
            .checked_add(length)
            .context("optical net range overflow")?,
    ))
}

fn translate(range: Interval, from: u64, to: u64) -> Result<Interval> {
    Ok((
        to.checked_add(range.0 - from)
            .context("optical net range overflow")?,
        to.checked_add(range.1 - from)
            .context("optical net range overflow")?,
    ))
}

fn duplicates<K: Ord>(mut by_end: BTreeMap<K, Vec<Interval>>) -> bool {
    by_end.values_mut().any(|rows| {
        rows.sort_unstable();
        rows.windows(2).any(|pair| pair[0].1 > pair[1].0)
    })
}

#[derive(Clone, Copy, Default)]
struct Tally {
    optical: i64,
    exports: i64,
    cables: i64,
    peers: i64,
}

impl Tally {
    fn add(&mut self, other: Self, sign: i64) {
        self.optical += sign * other.optical;
        self.exports += sign * other.exports;
        self.cables += sign * other.cables;
        self.peers += sign * other.peers;
    }
}

struct NetTally {
    range: Interval,
    count: Tally,
}

fn event(events: &mut BTreeMap<u64, Tally>, range: Interval, count: Tally) {
    events.entry(range.0).or_default().add(count, 1);
    events.entry(range.1).or_default().add(count, -1);
}

fn finish_net(events: BTreeMap<u64, Tally>, width: u64) -> Option<(u128, Vec<NetTally>)> {
    let mut continues: Vec<NetTally> = Vec::new();
    let mut ends = 0u128;
    let mut count = Tally::default();
    let mut events = events.into_iter().peekable();
    while let Some((first, change)) = events.next() {
        count.add(change, 1);
        let Some(&(end, _)) = events.peek() else {
            break;
        };
        if count.optical == 0 {
            continue;
        }
        match (count.cables, count.peers) {
            (0, 0) => {}
            (cables, peers) if count.exports > 0 => {
                let residual = Tally {
                    cables,
                    peers,
                    ..Default::default()
                };
                if let Some(previous) = continues.last_mut().filter(|previous| {
                    previous.range.1 == first
                        && previous.count.cables == residual.cables
                        && previous.count.peers == residual.peers
                }) {
                    previous.range.1 = end;
                } else {
                    continues.push(NetTally {
                        range: (first, end),
                        count: residual,
                    });
                }
            }
            (1, 1) => ends += u128::from((end - first) / width),
            _ => return None,
        }
    }
    Some((ends, continues))
}

#[cfg(test)]
mod tests {
    use super::{event, finish_net, Interval, NetTally, Tally};
    use std::collections::BTreeMap;

    fn projected(regions: &[NetTally]) -> Vec<(Interval, i64, i64)> {
        regions
            .iter()
            .map(|region| (region.range, region.count.cables, region.count.peers))
            .collect()
    }

    #[test]
    fn finish_net_coalesces_adjacent_equal_exported_residuals() {
        let mut events = BTreeMap::new();
        let residual = Tally {
            optical: 1,
            exports: 1,
            cables: 1,
            ..Default::default()
        };
        event(&mut events, (0, 4), residual);
        event(&mut events, (4, 8), residual);

        let (ends, regions) = finish_net(events, 4).unwrap();

        assert_eq!(ends, 0);
        assert_eq!(projected(&regions), [((0, 8), 1, 0)]);
    }

    #[test]
    fn finish_net_keeps_interrupted_equal_exported_residuals_separate() {
        let mut events = BTreeMap::new();
        let residual = Tally {
            optical: 1,
            exports: 1,
            cables: 1,
            ..Default::default()
        };
        event(&mut events, (0, 4), residual);
        event(&mut events, (8, 12), residual);

        let (ends, regions) = finish_net(events, 4).unwrap();

        assert_eq!(ends, 0);
        assert_eq!(projected(&regions), [((0, 4), 1, 0), ((8, 12), 1, 0)]);
    }

    #[test]
    fn finish_net_keeps_adjacent_distinct_exported_residuals_separate() {
        let mut events = BTreeMap::new();
        event(
            &mut events,
            (0, 4),
            Tally {
                optical: 1,
                exports: 1,
                cables: 1,
                ..Default::default()
            },
        );
        event(
            &mut events,
            (4, 8),
            Tally {
                optical: 1,
                exports: 1,
                peers: 1,
                ..Default::default()
            },
        );

        let (ends, regions) = finish_net(events, 4).unwrap();

        assert_eq!(ends, 0);
        assert_eq!(projected(&regions), [((0, 4), 1, 0), ((4, 8), 0, 1)]);
    }

    #[test]
    fn finish_net_counts_closed_face_coverage_exactly() {
        let mut events = BTreeMap::new();
        event(
            &mut events,
            (0, 8),
            Tally {
                optical: 1,
                cables: 1,
                peers: 1,
                ..Default::default()
            },
        );

        let (ends, regions) = finish_net(events, 4).unwrap();

        assert_eq!(ends, 2);
        assert!(regions.is_empty());
    }
}
