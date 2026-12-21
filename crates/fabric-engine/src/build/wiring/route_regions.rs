//! A bounded proof of physical lane regions from the authoritative typed net rows.

use super::{
    attached, enclosed_by_device, is_end, net_has_stub, terms_along, LanePath, LocalCell, LocalNet,
    LocalPin, NetSections, Pinned, Step, TermKey, WireSource, MAX_STEPS,
};
use fabric_verilog::specification::ComponentKind;
use std::{
    collections::{btree_map::Entry, BTreeMap},
    ops::Range,
};

#[derive(Clone)]
struct Axis {
    at: Pinned,
    stride: i64,
}

impl Axis {
    fn pin(&self, index: u64) -> Option<LocalPin> {
        let pin = moved(u64::from(self.at.pin.0), self.stride, index)?;
        Some(LocalPin(u32::try_from(pin).ok()?))
    }

    fn place(&self, index: u64) -> Option<Pinned> {
        Some(Pinned {
            chain: self.at.chain.clone(),
            pin: self.pin(index)?,
        })
    }

    fn advance(&self, index: u64) -> Option<Self> {
        Some(Self {
            at: self.place(index)?,
            stride: self.stride,
        })
    }
}

fn moved(point: u64, stride: i64, index: u64) -> Option<u64> {
    u64::try_from(
        i128::from(point).checked_add(i128::from(stride).checked_mul(i128::from(index))?)?,
    )
    .ok()
}

fn support(point: u64, stride: i64, bounds: &Range<u64>, request: u64) -> Option<u64> {
    if !bounds.contains(&point) {
        return None;
    }
    let count = match stride.cmp(&0) {
        std::cmp::Ordering::Less => (point - bounds.start) / stride.unsigned_abs() + 1,
        std::cmp::Ordering::Greater => (bounds.end - 1 - point) / stride.unsigned_abs() + 1,
        std::cmp::Ordering::Equal => request,
    };
    Some(count.min(request))
}

struct Attachment {
    base: u64,
    limit: u64,
    net: LocalNet,
    offset: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Net {
    depth: usize,
    owner: TermKey,
    net: LocalNet,
    offset: u64,
}

struct Piece {
    near: Axis,
    far: Axis,
    cable: bool,
}

impl Piece {
    fn place(&self, index: u64, reverse: bool) -> Option<Step> {
        let near = self.near.pin(index)?;
        let far = self.far.pin(index)?;
        let (from, to) = if reverse { (far, near) } else { (near, far) };
        let chain = self.near.at.chain.clone();
        Some(if self.cable {
            Step::Segment {
                cable: chain,
                from,
                to,
            }
        } else {
            Step::Crossing {
                panel: chain,
                from,
                to,
            }
        })
    }
}

struct Tail {
    start: u64,
    stop: u64,
    end: Axis,
    pieces: Vec<Piece>,
}

struct Span {
    extent: Range<u64>,
    middle: Piece,
    left: std::sync::Arc<Tail>,
    right: std::sync::Arc<Tail>,
}

impl Span {
    fn points(&self) -> Range<u64> {
        self.extent.clone()
    }

    fn point(&self, rank: u64) -> Option<LanePath> {
        if !self.extent.contains(&rank) {
            return None;
        }
        let left = rank - self.left.start;
        let right = rank - self.right.start;
        let path = self
            .left
            .pieces
            .iter()
            .rev()
            .map(|piece| piece.place(left, true))
            .chain(std::iter::once(self.middle.place(rank, false)))
            .chain(
                self.right
                    .pieces
                    .iter()
                    .map(|piece| piece.place(right, false)),
            )
            .collect::<Option<Vec<_>>>()?;
        Some(LanePath {
            start: self.left.end.place(left)?,
            end: self.right.end.place(right)?,
            steps: path,
        })
    }
}

#[derive(Default)]
struct Regions {
    inverse: BTreeMap<(TermKey, LocalCell, Option<LocalNet>), Option<Vec<Attachment>>>,
    sections: NetSections,
}

impl Regions {
    fn attachment(
        &mut self,
        source: &impl WireSource,
        parent: TermKey,
        cell: LocalCell,
        class: Option<LocalNet>,
        at: u64,
    ) -> Option<(Option<(LocalNet, u64)>, Range<u64>)> {
        let index = match self.inverse.entry((parent, cell, class)) {
            Entry::Occupied(index) => index.into_mut().as_ref()?,
            Entry::Vacant(index) => index
                .insert(read_intervals(source, parent, cell, class))
                .as_ref()?,
        };
        let next = index.partition_point(|row| row.base <= at);
        let mut base = 0;
        if let Some(row) = next.checked_sub(1).and_then(|i| index.get(i)) {
            if at < row.limit {
                return Some((
                    Some((row.net, row.offset.checked_add(at - row.base)?)),
                    row.base..row.limit,
                ));
            }
            base = row.limit;
        }
        Some((None, base..index.get(next).map_or(u64::MAX, |row| row.base)))
    }

    fn highest(
        &mut self,
        source: &impl WireSource,
        root: TermKey,
        here: &Axis,
        count: u64,
    ) -> Option<(Net, u64)> {
        let chain = &here.at.chain;
        let terms = terms_along(source, root, chain);
        let mut depth = chain.len().checked_sub(1)?;
        let pin = u64::from(here.at.pin.0);
        let (row, safe) = self.attachment(source, terms[depth], chain[depth], None, pin)?;
        let (mut class, mut offset) = row?;
        let mut available = support(pin, here.stride, &safe, count)?;
        while depth > 0 {
            let (outer, valid) = self.attachment(
                source,
                terms[depth - 1],
                chain[depth - 1],
                Some(class),
                offset,
            )?;
            available = support(offset, here.stride, &valid, available)?;
            let Some((parent_class, parent_offset)) = outer else {
                break;
            };
            class = parent_class;
            offset = parent_offset;
            depth -= 1;
        }
        Some((
            Net {
                depth,
                owner: terms[depth],
                net: class,
                offset,
            },
            available,
        ))
    }

    fn follow(&mut self, source: &impl WireSource, near: &Axis, count: u64) -> Option<(Axis, u64)> {
        let (far, width, _) = self.follow_in(source, source.root(), near, count)?;
        Some((far, width))
    }

    fn follow_in(
        &mut self,
        source: &impl WireSource,
        root: TermKey,
        near: &Axis,
        count: u64,
    ) -> Option<(Axis, u64, Net)> {
        let (net, count) = self.highest(source, root, near, count)?;
        let prefix = &near.at.chain[..net.depth];
        let (bounds, ends) = self
            .sections
            .terminals_with_bounds(source, net.owner, prefix, net.net, net.offset)?;
        let first = other(ends, &near.at)?;
        for leaf in [&near.at, &first] {
            let ty = source.term_at(root, &leaf.chain);
            if !source.exports(ty).ok()?.is_empty()
                || (source.kind(ty).ok()? == Some(ComponentKind::Panel)
                    && enclosed_by_device(source, root, &leaf.chain).ok()?)
            {
                return None;
            }
        }
        let far = Axis {
            at: first,
            stride: near.stride,
        };
        let (back, count) = self.highest(source, root, &far, count)?;
        if back != net || far.at.chain.get(..net.depth)? != prefix {
            return None;
        }
        let mut proved = support(net.offset, near.stride, &bounds, count)?;
        while proved < count {
            // Adjacent rank points can use distinct scalar rows. Prove those
            // sites against their actual authority interval before extending.
            let at = moved(net.offset, near.stride, proved)?;
            let (bounds, ends) = self
                .sections
                .terminals_with_bounds(source, net.owner, prefix, net.net, at)?;
            if other(ends, &near.place(proved)?)? != far.place(proved)? {
                break;
            }
            proved += support(at, near.stride, &bounds, count - proved)?;
        }
        Some((far, proved, net))
    }

    /// An exported face may appear beside its physical leaf on the same raw
    /// net. Require a unique owning device and the exact same placed net in
    /// the reverse direction.
    fn device_alias(&mut self, source: &impl WireSource, near: &Axis) -> Option<Pinned> {
        let root = source.root();
        let (net, _) = self.highest(source, root, near, 1)?;
        let prefix = &near.at.chain[..net.depth];
        let terminals = self
            .sections
            .terminals(source, net.owner, prefix, net.net, net.offset)?;
        let ends = attached(source, root, terminals).ok()?;
        let mut ends = ends.into_iter().filter(|end| is_end(end.kind));
        let (mut cable, mut peer) = (ends.next()?, ends.next()?);
        if ends.next().is_some() {
            return None;
        }
        if cable.leaf != near.at {
            std::mem::swap(&mut cable, &mut peer);
        }
        if cable.leaf != near.at
            || cable.kind != ComponentKind::Cable
            || peer.kind == ComponentKind::Panel
        {
            return None;
        }
        let outer = peer.outer?;
        let term = source.term_at(root, &outer.chain);
        if outer == peer.leaf
            || !source.kind(term).ok()??.is_device()
            || outer.chain.get(..net.depth)? != prefix
        {
            return None;
        }
        let candidate = Axis {
            at: outer,
            stride: 0,
        };
        let (back, _) = self.highest(source, root, &candidate, 1)?;
        (back == net).then_some(candidate.at)
    }

    // The preceding joins close inside the local root. The last cable output
    // or crossed panel contact may be attached by the surrounding placement.
    fn head(&mut self, source: &impl WireSource, root: TermKey, start: &Pinned) -> Option<Head> {
        let mut near = Axis {
            at: start.clone(),
            stride: 0,
        };
        let mut steps = Vec::new();
        let mut closed = Vec::new();
        let root_pins = source.pins(root).ok()?;
        let remember = |closed: &mut Vec<_>, net: Net| {
            if net.depth == 0 {
                if net_has_stub(&root_pins, net.net, net.offset) {
                    return None;
                }
                closed.push((net.net, net.offset));
            }
            Some(())
        };
        while steps.len() < MAX_STEPS {
            let (cable, _, attached) = self.follow_in(source, root, &near, 1)?;
            remember(&mut closed, attached)?;
            let term = source.term_at(root, &cable.at.chain);
            if source.kind(term).ok()? != Some(ComponentKind::Cable) {
                return None;
            }
            let (far, _) = transition(source, term, &cable, 1, true)?;
            steps.push(Step::Segment {
                cable: cable.at.chain,
                from: cable.at.pin,
                to: far.at.pin,
            });
            let (exit, _) = self.highest(source, root, &far, 1)?;
            if exit.depth == 0 && net_has_stub(&root_pins, exit.net, exit.offset) {
                return Some(Head {
                    lane: LanePath {
                        start: start.clone(),
                        end: far.at,
                        steps,
                    },
                    exit,
                    closed,
                });
            }

            let (panel, _, attached) = self.follow_in(source, root, &far, 1)?;
            remember(&mut closed, attached)?;
            let ty = source.term_at(root, &panel.at.chain);
            if source.kind(ty).ok()? != Some(ComponentKind::Panel) {
                return None;
            }
            let (across, _) = transition(source, ty, &panel, 1, false)?;
            steps.push(Step::Crossing {
                panel: panel.at.chain,
                from: panel.at.pin,
                to: across.at.pin,
            });
            let (exit, _) = self.highest(source, root, &across, 1)?;
            if exit.depth == 0 && net_has_stub(&root_pins, exit.net, exit.offset) {
                return Some(Head {
                    lane: LanePath {
                        start: start.clone(),
                        end: across.at,
                        steps,
                    },
                    exit,
                    closed,
                });
            }
            near = across;
        }
        None
    }

    fn tail(
        &mut self,
        source: &impl WireSource,
        middle: &Axis,
        count: u64,
    ) -> Option<Vec<std::sync::Arc<Tail>>> {
        let mut start = 0;
        let mut tails = Vec::new();
        while start < count {
            let (mut here, mut width) =
                self.follow(source, &middle.advance(start)?, count - start)?;
            let mut pieces = Vec::new();
            loop {
                let term = source.term_at(source.root(), &here.at.chain);
                let kind = source.kind(term).ok()??;
                if kind.is_device() {
                    if width == 0 {
                        return None;
                    }
                    tails.push(std::sync::Arc::new(Tail {
                        start,
                        stop: start + width,
                        end: here,
                        pieces,
                    }));
                    start += width;
                    break;
                }
                if kind != ComponentKind::Panel || pieces.len() + 2 >= MAX_STEPS {
                    return None;
                }
                let (across, next) = transition(source, term, &here, width, false)?;
                pieces.push(Piece {
                    near: here,
                    far: across.clone(),
                    cable: false,
                });
                let (cable, next) = self.follow(source, &across, next)?;
                let term = source.term_at(source.root(), &cable.at.chain);
                if source.kind(term).ok()? != Some(ComponentKind::Cable) {
                    return None;
                }
                let (far, next) = transition(source, term, &cable, next, true)?;
                pieces.push(Piece {
                    near: cable,
                    far: far.clone(),
                    cable: true,
                });
                (here, width) = self.follow(source, &far, next)?;
            }
        }
        Some(tails)
    }

    fn centered(
        &mut self,
        source: &impl WireSource,
        cable: &[LocalCell],
        face: Face,
    ) -> Option<Vec<Span>> {
        let Face { left, right, count } = face;
        let lane = |pin| Axis {
            at: Pinned {
                chain: cable.to_vec(),
                pin: LocalPin(pin),
            },
            stride: 1,
        };
        let left = lane(left);
        let right = lane(right);
        let heads = self.tail(source, &left, count)?;
        let tails = self.tail(source, &right, count)?;
        let mut rows = Vec::new();
        let (mut a, mut b, mut rank) = (0, 0, 0);
        while rank < count {
            let (head, tail) = (&heads[a], &tails[b]);
            if head.pieces.len() + tail.pieces.len() + 1 > MAX_STEPS {
                return None;
            }
            let stop = head.stop.min(tail.stop);
            rows.push(Span {
                extent: rank..stop,
                middle: Piece {
                    near: left.clone(),
                    far: right.clone(),
                    cable: true,
                },
                left: head.clone(),
                right: tail.clone(),
            });
            rank = stop;
            a += usize::from(rank == head.stop);
            b += usize::from(rank == tail.stop);
        }
        Some(rows)
    }
}

#[derive(Clone, Copy)]
struct Face {
    left: u32,
    right: u32,
    count: u64,
}

fn cable_face(
    source: &impl WireSource,
    cable: &[LocalCell],
    from: LocalPin,
    to: LocalPin,
) -> Option<Face> {
    let term = source.term_at(source.root(), cable);
    if source.kind(term).ok()? != Some(ComponentKind::Cable)
        || source.cable_partner(term, from).ok()? != Some(to)
    {
        return None;
    }
    let matched = |pin: LocalPin, peer: LocalPin| {
        source.cable_partner(term, pin).ok().flatten() == Some(peer)
            && source.cable_partner(term, peer).ok().flatten() == Some(pin)
    };
    let (mut left, mut right) = (from.0, to.0);
    while let (Some(a), Some(b)) = (left.checked_sub(1), right.checked_sub(1)) {
        if !matched(LocalPin(a), LocalPin(b)) {
            break;
        }
        (left, right) = (a, b);
    }
    let mut count = 0;
    for (a, b) in (left..=u32::MAX).zip(right..=u32::MAX) {
        if !matched(LocalPin(a), LocalPin(b)) {
            break;
        }
        count += 1;
    }
    if count < 2 {
        return None;
    }
    Some(Face { left, right, count })
}

fn other(ends: Vec<Pinned>, near: &Pinned) -> Option<Pinned> {
    let [a, b]: [Pinned; 2] = ends.try_into().ok()?;
    if a.chain == b.chain {
        return None;
    }
    if &a == near {
        Some(b)
    } else if &b == near {
        Some(a)
    } else {
        None
    }
}

fn transition(
    source: &impl WireSource,
    term: TermKey,
    near: &Axis,
    count: u64,
    cable: bool,
) -> Option<(Axis, u64)> {
    let partner = |pin| {
        if cable {
            source.cable_partner(term, pin).ok().flatten()
        } else {
            source.panel_across(term, pin).ok().flatten()
        }
    };
    let mut far = Axis {
        at: Pinned {
            chain: near.at.chain.clone(),
            pin: partner(near.at.pin)?,
        },
        stride: 0,
    };
    if partner(far.at.pin) != Some(near.at.pin) {
        return None;
    }
    for i in 1..count {
        let Some(a) = near.place(i) else {
            return Some((far, i));
        };
        let Some(b) = partner(a.pin) else {
            return Some((far, i));
        };
        if partner(b) != Some(a.pin) {
            return Some((far, i));
        }
        if i == 1 {
            far.stride = i64::from(b.0) - i64::from(far.at.pin.0);
        } else if far.place(i)?.pin != b {
            return Some((far, i));
        }
    }
    Some((far, count))
}

fn read_intervals(
    source: &impl WireSource,
    parent: TermKey,
    cell: LocalCell,
    class: Option<LocalNet>,
) -> Option<Vec<Attachment>> {
    let pins = source.pins(parent).ok()?;
    let mut out: Vec<Attachment> = Vec::new();
    let mut add = |base: u64, width: u64, net: LocalNet, offset: u64| -> Option<()> {
        let limit = base.checked_add(width)?;
        offset.checked_add(width)?;
        if width == 0 {
            return None;
        }
        if let Some(last) = out.last_mut() {
            if last.limit > base {
                return None;
            }
            if last.limit == base
                && last.net == net
                && last.offset.checked_add(last.limit - last.base)? == offset
            {
                last.limit = limit;
                return Some(());
            }
        }
        out.push(Attachment {
            base,
            limit,
            net,
            offset,
        });
        Some(())
    };
    if let Some(class) = class {
        let first = pins
            .up_runs
            .partition_point(|r| (r.cell, r.class) < (cell, class));
        for row in pins.up_runs[first..]
            .iter()
            .take_while(|r| (r.cell, r.class) == (cell, class))
        {
            add(row.lo, row.len, row.net, row.offset)?;
        }
    } else {
        let first = pins.pin_runs.partition_point(|r| r.cell < cell);
        for row in pins.pin_runs[first..].iter().take_while(|r| r.cell == cell) {
            add(u64::from(row.pin.0), row.len, row.net, row.offset)?;
        }
    }
    Some(out)
}

#[derive(Clone, Copy)]
struct Endpoint {
    // The rank in the proven group whose first endpoint starts this row.
    pin: u32,
    step: i64,
    first: u64,
    count: u64,
    walk: View,
    span: usize,
}

#[derive(Clone, Copy)]
enum View {
    Full(bool),
    Panel { back: bool, crossing: usize },
}

struct Head {
    lane: LanePath,
    exit: Net,
    closed: Vec<(LocalNet, u64)>,
}

pub(super) enum OuterPath {
    Device(LanePath),
    Panel(LanePath, Pinned, Step),
}

#[derive(Default)]
pub(super) struct PlacedRegions {
    bands: Regions,
    heads: BTreeMap<(TermKey, Pinned), Option<Head>>,
    rows: Vec<Span>,
    endpoints: BTreeMap<Vec<LocalCell>, Vec<Endpoint>>,
    attempted: std::collections::BTreeSet<(Vec<LocalCell>, LocalPin)>,
}

impl PlacedRegions {
    pub(super) fn attach_head(
        &mut self,
        source: &impl WireSource,
        sections: &mut NetSections,
        counts: &BTreeMap<TermKey, u128>,
        start: &Pinned,
    ) -> Option<OuterPath> {
        let terms = terms_along(source, source.root(), &start.chain);
        if !source.kind(*terms.last()?).ok()??.is_device() {
            return None;
        }
        // The relative proof removes only ancestry with no outer device.
        let scopes = terms[..start.chain.len()]
            .iter()
            .take_while(|&&term| {
                source
                    .kind(term)
                    .is_ok_and(|kind| kind.is_none_or(|kind| !kind.is_device()))
            })
            .count();
        std::mem::swap(sections, &mut self.bands.sections);
        let attached = (1..scopes)
            .rev()
            .filter(|&depth| counts.get(&terms[depth]).is_some_and(|&uses| uses > 1))
            .find_map(|depth| self.placed_head(source, &terms, start, depth));
        std::mem::swap(sections, &mut self.bands.sections);
        attached
    }

    fn placed_head(
        &mut self,
        source: &impl WireSource,
        terms: &[TermKey],
        start: &Pinned,
        depth: usize,
    ) -> Option<OuterPath> {
        let relative = Pinned {
            chain: start.chain[depth..].to_vec(),
            pin: start.pin,
        };
        let head = self
            .heads
            .entry((terms[depth], relative))
            .or_insert_with_key(|(term, at)| self.bands.head(source, *term, at))
            .as_ref()?;
        let parent = terms[depth - 1];
        let cell = start.chain[depth - 1];
        for &(net, offset) in &head.closed {
            if self
                .bands
                .attachment(source, parent, cell, Some(net), offset)?
                .0
                .is_some()
            {
                return None;
            }
        }
        // A cached local end is a real boundary here only if this placement
        // actually takes its exported net upward.
        self.bands
            .attachment(source, parent, cell, Some(head.exit.net), head.exit.offset)?
            .0?;
        let mut lane = super::closed_lanes::lift(&start.chain[..depth], &head.lane);
        let mut exit = Axis {
            at: lane.end.clone(),
            stride: 0,
        };
        let panel_exit = matches!(lane.steps.last(), Some(Step::Crossing { .. }));
        if panel_exit {
            // The outside relation can include a cable owned above the panel.
            let (peer, _) = self.bands.follow(source, &exit, 1)?;
            let ty = source.term_at(source.root(), &peer.at.chain);
            if source.kind(ty).ok()? != Some(ComponentKind::Cable) {
                return None;
            }
            let (far, _) = transition(source, ty, &peer, 1, true)?;
            lane.steps.push(Step::Segment {
                cable: peer.at.chain,
                from: peer.at.pin,
                to: far.at.pin,
            });
            exit = far;
        }
        let Some((peer, _)) = self.bands.follow(source, &exit, 1) else {
            lane.end = self.bands.device_alias(source, &exit)?;
            return (lane.steps.len() < MAX_STEPS).then_some(OuterPath::Device(lane));
        };
        let root = source.root();
        let peer_term = source.term_at(root, &peer.at.chain);
        let kind = source.kind(peer_term).ok()??;
        if kind.is_device()
            && !enclosed_by_device(source, root, &start.chain).ok()?
            && !enclosed_by_device(source, root, &peer.at.chain).ok()?
        {
            // Both pins have the same placed two-ended net. Keep the actual
            // exterior pin while reusing the relative cable and panel head.
            lane.end = peer.at;
            return (lane.steps.len() < MAX_STEPS).then_some(OuterPath::Device(lane));
        }
        if kind != ComponentKind::Panel || (!panel_exit && lane.steps.len() < 3) {
            return None;
        }
        let (out, _) = transition(source, peer_term, &peer, 1, false)?;
        let crossing = Step::Crossing {
            panel: peer.at.chain,
            from: peer.at.pin,
            to: out.at.pin,
        };
        Some(OuterPath::Panel(lane, out.at, crossing))
    }

    pub(super) fn discover(
        &mut self,
        source: &impl WireSource,
        sections: &mut NetSections,
        path: &LanePath,
    ) -> Option<()> {
        let [_, Step::Segment { cable, from, to }, _] = path.steps.windows(3).find(|run| {
            matches!(
                run,
                [
                    Step::Crossing { .. },
                    Step::Segment { .. },
                    Step::Crossing { .. }
                ]
            )
        })?
        else {
            return None;
        };
        let face = cable_face(source, cable, *from, *to)?;
        let key = (cable.clone(), LocalPin(face.left.min(face.right)));
        if !self.attempted.insert(key) {
            return None;
        }
        std::mem::swap(sections, &mut self.bands.sections);
        let choices = self.bands.centered(source, cable, face);
        std::mem::swap(sections, &mut self.bands.sections);
        let choices = choices?;
        // Hold the initial exact witness to the family before lending it to a different lookup.
        let rank = u64::from(from.0.checked_sub(face.left)?);
        let plain = choices
            .iter()
            .find(|span| span.extent.contains(&rank))
            .and_then(|span| span.point(rank))
            .as_ref()
            == Some(path);
        if !plain {
            return None;
        }
        for span in choices {
            let extent = span.points();
            let count = extent.end - extent.start;
            if count < 2 {
                continue;
            }
            let mut insert = |at: Axis, walk| {
                let entry = Endpoint {
                    pin: at.at.pin.0,
                    step: at.stride,
                    first: extent.start,
                    count,
                    walk,
                    span: self.rows.len(),
                };
                if entry.step != 0 {
                    self.endpoints.entry(at.at.chain).or_default().push(entry);
                }
            };
            insert(
                span.left.end.advance(extent.start - span.left.start)?,
                View::Full(false),
            );
            insert(
                span.right.end.advance(extent.start - span.right.start)?,
                View::Full(true),
            );
            for (tail, reverse) in [(&span.left, true), (&span.right, false)] {
                let skip = if reverse {
                    0
                } else {
                    span.left.pieces.len() + 1
                };
                for (index, piece) in tail.pieces.iter().enumerate() {
                    if piece.cable {
                        continue;
                    }
                    let crossing = skip
                        + if reverse {
                            span.left.pieces.len() - index - 1
                        } else {
                            index
                        };
                    let a = piece.near.advance(extent.start - tail.start)?;
                    let b = piece.far.advance(extent.start - tail.start)?;
                    insert(
                        a,
                        View::Panel {
                            crossing,
                            back: !reverse,
                        },
                    );
                    insert(
                        b,
                        View::Panel {
                            crossing,
                            back: reverse,
                        },
                    );
                }
            }
            record(0);
            self.rows.push(span);
        }
        Some(())
    }

    pub(super) fn get(&mut self, at: &Pinned) -> Option<(LanePath, bool)> {
        let entries = self.endpoints.get(&at.chain)?;
        for entry in entries {
            let delta = i64::from(at.pin.0) - i64::from(entry.pin);
            if delta % entry.step != 0 {
                continue;
            }
            let Ok(rank) = u64::try_from(delta / entry.step) else {
                continue;
            };
            if rank >= entry.count {
                continue;
            }
            let mut path = self.rows[entry.span].point(entry.first + rank)?;
            let (reverse, reciprocal) = match entry.walk {
                View::Full(reverse) => (reverse, true),
                View::Panel {
                    back: true,
                    crossing,
                } => {
                    path.end = at.clone();
                    path.steps.truncate(crossing);
                    (true, false)
                }
                View::Panel {
                    back: false,
                    crossing,
                } => {
                    path.start = at.clone();
                    path.steps.drain(..=crossing);
                    (false, false)
                }
            };
            if reverse {
                std::mem::swap(&mut path.start, &mut path.end);
                path.steps.reverse();
                for piece in &mut path.steps {
                    match piece {
                        Step::Segment { from, to, .. } | Step::Crossing { from, to, .. } => {
                            std::mem::swap(from, to)
                        }
                    }
                }
            }
            record(1);
            return Some((path, reciprocal));
        }
        None
    }
}

thread_local! {
    static REGIONS: std::cell::Cell<[usize; 2]> = const { std::cell::Cell::new([0; 2]) };
}

fn record(index: usize) {
    REGIONS.with(|counter| {
        let mut counts = counter.get();
        counts[index] += 1;
        counter.set(counts);
    });
}

pub(crate) fn counts() -> [usize; 2] {
    REGIONS.with(std::cell::Cell::get)
}
