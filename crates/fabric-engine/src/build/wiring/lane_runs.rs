//! Project each proved panel path through the matching offsets of its wires.

use super::{
    terms_along, LanePath, LocalCell, LocalNet, LocalPin, NetSections, Pinned, Step, TermKey,
    WireSource,
};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone)]
pub(super) struct LanePoint {
    lane: Arc<LanePath>,
    delta: u32,
}

impl LanePoint {
    pub(super) fn one(lane: &LanePath) -> Self {
        Self {
            lane: Arc::new(lane.clone()),
            delta: 0,
        }
    }

    pub(super) fn start(&self) -> Pinned {
        self.pin(&self.lane.start)
    }

    pub(super) fn end(&self) -> Pinned {
        self.pin(&self.lane.end)
    }

    fn pin(&self, pin: &Pinned) -> Pinned {
        Pinned {
            chain: pin.chain.clone(),
            pin: LocalPin(pin.pin.0 + self.delta),
        }
    }

    pub(super) fn steps(&self) -> impl Iterator<Item = Step> + DoubleEndedIterator + '_ {
        let pin = |pin: LocalPin| LocalPin(pin.0 + self.delta);
        self.lane.steps.iter().map(move |step| match step {
            Step::Segment { cable, from, to } => Step::Segment {
                cable: cable.clone(),
                from: pin(*from),
                to: pin(*to),
            },
            Step::Crossing { panel, from, to } => Step::Crossing {
                panel: panel.clone(),
                from: pin(*from),
                to: pin(*to),
            },
        })
    }

    pub(super) fn len(&self) -> usize {
        self.lane.steps.len()
    }

    pub(super) fn placed(&self) -> LanePath {
        LanePath {
            start: self.start(),
            end: self.end(),
            steps: self.steps().collect(),
        }
    }
}

#[derive(Default)]
pub(super) struct LaneRuns {
    paths: BTreeMap<Vec<LocalCell>, BTreeMap<u32, (u64, Arc<LanePath>)>>,
    maps: BTreeMap<(TermKey, bool), BTreeMap<u32, u64>>,
}

impl LaneRuns {
    pub(super) fn get(&self, start: &Pinned) -> Option<LanePoint> {
        let (&anchor, (end, lane)) = self
            .paths
            .get(&start.chain)?
            .range(..=start.pin.0)
            .next_back()?;
        (u64::from(start.pin.0) < *end).then(|| LanePoint {
            lane: Arc::clone(lane),
            delta: start.pin.0 - anchor,
        })
    }

    /// The caller already proved both directions at the point. Require both
    /// attachments and every typed lane map to agree on a whole unit stride.
    pub(super) fn remember(
        &mut self,
        source: &impl WireSource,
        sections: Option<&mut NetSections>,
        path: &LanePath,
    ) -> LanePoint {
        let lane = LanePoint::one(path);
        if let Some(width) = sections.and_then(|sections| self.width(source, sections, path)) {
            if width > 1 {
                let pin = path.start.pin.0;
                self.paths
                    .entry(path.start.chain.clone())
                    .or_default()
                    .insert(pin, (u64::from(pin) + width, Arc::clone(&lane.lane)));
            }
        }
        lane
    }

    fn width(
        &mut self,
        source: &impl WireSource,
        sections: &mut NetSections,
        lane: &LanePath,
    ) -> Option<u64> {
        let mut width = u64::MAX;
        let mut near = lane.start.clone();
        for (index, step) in lane.steps.iter().enumerate().step_by(2) {
            let Step::Segment { cable, from, to } = step else {
                return None;
            };
            width = width.min(same_net(
                source,
                sections,
                &near,
                &Pinned {
                    chain: cable.clone(),
                    pin: *from,
                },
            )?);
            let kind = source.term_at(source.root(), cable);
            width = width.min(self.map_width(source, kind, false, *from, *to)?);
            let far = Pinned {
                chain: cable.clone(),
                pin: *to,
            };
            let Some(next) = lane.steps.get(index + 1) else {
                return Some(width.min(same_net(source, sections, &far, &lane.end)?));
            };
            let Step::Crossing { panel, from, to } = next else {
                return None;
            };
            width = width.min(same_net(
                source,
                sections,
                &far,
                &Pinned {
                    chain: panel.clone(),
                    pin: *from,
                },
            )?);
            if width <= 1 {
                return Some(width);
            }
            let kind = source.term_at(source.root(), panel);
            width = width.min(self.map_width(source, kind, true, *from, *to)?);
            near = Pinned {
                chain: panel.clone(),
                pin: *to,
            };
        }
        None
    }

    fn map_width(
        &mut self,
        source: &impl WireSource,
        part: TermKey,
        panel: bool,
        from: LocalPin,
        to: LocalPin,
    ) -> Option<u64> {
        let starts = self.maps.entry((part, panel)).or_default();
        if let Some((_, &end)) = starts.range(..=from.0).next_back() {
            if let Some(width) = end
                .checked_sub(u64::from(from.0))
                .filter(|width| *width > 0)
            {
                // The existing run covers this exact point. Its forward
                // and reverse transforms are unique functions on the type.
                return Some(width);
            }
        }
        let partner = |pin| {
            if panel {
                source.panel_across(part, pin).ok().flatten()
            } else {
                source.cable_partner(part, pin).ok().flatten()
            }
        };
        let mut width = 0u32;
        while let (Some(a), Some(b)) = (from.0.checked_add(width), to.0.checked_add(width)) {
            if partner(LocalPin(a)) != Some(LocalPin(b))
                || partner(LocalPin(b)) != Some(LocalPin(a))
            {
                break;
            }
            let Some(next) = width.checked_add(1) else {
                return None;
            };
            width = next;
        }
        if width == 0 {
            return None;
        }
        starts.insert(from.0, u64::from(from.0) + u64::from(width));
        Some(u64::from(width))
    }
}

fn same_net(
    source: &impl WireSource,
    sections: &mut NetSections,
    a: &Pinned,
    b: &Pinned,
) -> Option<u64> {
    let (depth, owner, net, offset, left_width) = highest(source, a)?;
    let (right_depth, right_owner, right_net, right_offset, right_width) = highest(source, b)?;
    let prefix = &a.chain[..depth];
    if (depth, owner, net, offset) != (right_depth, right_owner, right_net, right_offset)
        || prefix != &b.chain[..depth]
    {
        return None;
    }
    // The raw endpoints of the section have fixed owning chains. The band
    // may move the pins, so only bodies with no alias remapping are eligible.
    let (width, ends) = sections.terminals_with_width(source, owner, prefix, net, offset)?;
    for end in ends {
        let part = source.term_at(source.root(), &end.chain);
        if !source.exports(part).ok()?.is_empty() {
            return None;
        }
    }
    Some(left_width.min(right_width).min(width))
}

fn highest(source: &impl WireSource, at: &Pinned) -> Option<(usize, TermKey, LocalNet, u64, u64)> {
    let terms = terms_along(source, source.root(), &at.chain);
    let (&cell, parent) = at.chain.split_last()?;
    let mut depth = parent.len();
    let pins = source.pins(terms[depth]).ok()?;
    let index = pins
        .pin_runs
        .partition_point(|r| (r.cell, r.pin) <= (cell, at.pin));
    let run = pins.pin_runs.get(index.checked_sub(1)?)?;
    if run.cell != cell {
        return None;
    }
    let step = u64::from(at.pin.0 - run.pin.0);
    let mut width = run
        .len
        .checked_sub(step)?
        .min(u64::from(u32::MAX - at.pin.0) + 1);
    if let Some(next) = pins.pin_runs.get(index).filter(|r| r.cell == cell) {
        width = width.min(u64::from(next.pin.0 - at.pin.0));
    }
    if width == 0 {
        return None;
    }
    let mut net = run.net;
    let mut offset = run.offset.checked_add(step)?;
    while depth > 0 {
        let cell = parent[depth - 1];
        let above = source.pins(terms[depth - 1]).ok()?;
        let index = above
            .up_runs
            .partition_point(|r| (r.cell, r.class, r.lo) <= (cell, net, offset));
        if let Some(next) = above
            .up_runs
            .get(index)
            .filter(|r| (r.cell, r.class) == (cell, net))
        {
            width = width.min(next.lo.checked_sub(offset)?);
        }
        let Some(up) = index
            .checked_sub(1)
            .and_then(|index| above.up_runs.get(index))
            .filter(|r| (r.cell, r.class) == (cell, net) && offset - r.lo < r.len)
        else {
            break;
        };
        let delta = offset - up.lo;
        width = width.min(up.len - delta);
        offset = up.offset.checked_add(delta)?;
        width = width.min((u64::MAX - offset).saturating_add(1));
        net = up.net;
        depth -= 1;
    }
    Some((depth, terms[depth], net, offset, width))
}
