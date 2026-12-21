//! Reuse a relative physical lane when no net or device boundary can change its walk.

use super::{
    highest_terminal_net_in, lane_path, lane_path_from,
    lane_runs::{LanePoint, LaneRuns},
    net_has_stub, reversible_lane, reversible_panel_lane, terms_along, LanePath, NetSections,
    Pinned, Step, WireSource, MAX_STEPS,
};
use crate::build::{
    internal::{LocalNet, LocalPin},
    LocalCell,
};
use anyhow::Result;
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::specification::ComponentKind;
use std::{collections::BTreeMap, sync::Arc};

/// A proof belongs to one immutable wire source and one relative terminal of a repeated term.
/// It retains no placement paths. Open and invalid local paths still get the complete root walk.
pub(crate) struct ClosedLanes<'a, S> {
    source: &'a S,
    counts: Option<&'a BTreeMap<TermKey, u128>>,
    outside_device: BTreeMap<TermKey, bool>,
    paths: BTreeMap<(TermKey, Pinned), Option<Arc<ClosedPath>>>,
    panel_tails: BTreeMap<(TermKey, Pinned), Option<Arc<ClosedPath>>>,
    joined: BTreeMap<Pinned, Arc<JoinedLane>>,
    panel_ranges: LaneRuns,
    sections: Option<NetSections>,
    placed_ranges: Option<super::route_regions::PlacedRegions>,
}

pub(crate) fn placement_invariant_wiring(model: &Model) -> bool {
    model.variant_contexts.is_empty()
        && crate::build::power_budget::rack_unit_contexts_preserve_wiring(model)
        && model.placement_overrides.is_empty()
}

impl<'a, S: WireSource> ClosedLanes<'a, S> {
    pub(crate) fn new(source: &'a S, model: Option<&'a Model>) -> Self {
        let counts = model
            .filter(|model| placement_invariant_wiring(model))
            .map(|model| &model.placement_counts);
        Self {
            source,
            counts,
            outside_device: BTreeMap::new(),
            paths: BTreeMap::new(),
            panel_tails: BTreeMap::new(),
            joined: BTreeMap::new(),
            panel_ranges: LaneRuns::default(),
            sections: counts.map(|_| NetSections::default()),
            placed_ranges: counts.map(|_| super::route_regions::PlacedRegions::default()),
        }
    }

    /// These ranges serve the reciprocal queue only. Later route reporting
    /// never queries them, and a new contract can prove its own queue.
    pub(crate) fn release_placed_regions(&mut self) {
        if let Some(regions) = &mut self.placed_ranges {
            *regions = Default::default();
        }
    }

    pub(crate) fn walk(&mut self, start: &Pinned) -> Result<Option<LanePath>> {
        Ok(self.walk_with_proof(start, false)?.map(|(lane, _)| lane))
    }

    /// The isolation closure can spend a successful rooted walk on both
    /// directions. A lifted relative template keeps its original behavior.
    pub(crate) fn walk_reversible(&mut self, start: &Pinned) -> Result<Option<(LanePath, bool)>> {
        self.walk_with_proof(start, true)
    }

    fn walk_with_proof(
        &mut self,
        start: &Pinned,
        prove_reverse: bool,
    ) -> Result<Option<(LanePath, bool)>> {
        if let Some((depth, path)) = self.known_path(start, false, 2) {
            record_walk(1);
            return Ok(Some((lift(&start.chain[..depth], &path.lane), false)));
        }
        if prove_reverse {
            if let Some((path, reciprocal)) =
                self.placed_ranges.as_mut().and_then(|plan| plan.get(start))
            {
                self.check_projection(start, &path, reciprocal)?;
                if let Some(joined) = self.joined.remove(start) {
                    self.joined.remove(joined.other(start));
                }
                return Ok(Some((path, reciprocal)));
            }
            if let Some(joined) = self.joined.remove(start) {
                self.joined.remove(joined.other(start));
                record_joined(1);
                return Ok(Some((joined.oriented(start), true)));
            }
        }
        let source = self.source;
        let root = source.root();
        let panel = self.counts.filter(|_| prove_reverse).and_then(|_| {
            let term = source.term_at(root, &start.chain);
            (source.kind(term).ok()? == Some(ComponentKind::Panel)).then_some(term)
        });
        if let Some(panel) = panel {
            if let Some(point) = self.panel_ranges.get(start) {
                let lane = point.placed();
                self.remember_join(panel, point);
                record_joined(2);
                return Ok(Some((lane, false)));
            }
        }

        if prove_reverse && panel.is_none() {
            if let Some((path, device)) = self.outer_route(start) {
                if device {
                    self.check_device_projection(&path)?;
                } else {
                    self.check_projection(start, &path, true)?;
                }
                return Ok(Some((path, true)));
            }
        }
        record_walk(0);
        if !prove_reverse {
            return Ok(lane_path(source, start)?.map(|lane| (lane, false)));
        }
        let Some(panel) = panel else {
            let found = reversible_lane(source, start, self.sections.as_mut())?;
            if let (Some((lane, true)), Some(atlas), Some(sections)) =
                (&found, &mut self.placed_ranges, &mut self.sections)
            {
                atlas.discover(source, sections, lane);
            }
            return Ok(found);
        };
        let placed = reversible_panel_lane(source, root, start, self.sections.as_mut())?;
        if let Some((lane, true)) = &placed {
            let point = self
                .panel_ranges
                .remember(source, self.sections.as_mut(), lane);
            self.remember_join(panel, point);
        }
        // A requested panel face keeps its ordinary discovery behavior.
        Ok(placed.map(|(lane, _)| (lane, false)))
    }

    fn outer_route(&mut self, start: &Pinned) -> Option<(LanePath, bool)> {
        use super::route_regions::OuterPath;
        let route = self.placed_ranges.as_mut()?.attach_head(
            self.source,
            self.sections.as_mut()?,
            self.counts?,
            start,
        )?;
        let (path, device) = match route {
            OuterPath::Device(path) => (path, true),
            OuterPath::Panel(mut head, after_panel, crossing) => {
                // An exact placed attachment may land on a specialized, single-copy term.
                let (depth, tail) = self.known_path(&after_panel, true, 1)?;
                let tail = lift(&after_panel.chain[..depth], &tail.lane);
                if head.steps.len() + 1 + tail.steps.len() > MAX_STEPS {
                    return None;
                }
                head.steps.push(crossing);
                head.steps.extend(tail.steps);
                head.end = tail.end;
                (head, false)
            }
        };
        self.placed_ranges
            .as_mut()?
            .discover(self.source, self.sections.as_mut()?, &path);
        OUTER_ROUTES.with(|count| count.set(count.get() + 1));
        Some((path, device))
    }

    fn check_device_projection(&self, _path: &LanePath) -> Result<()> {
        if CHECK_PLACED_RANGES.with(std::cell::Cell::get) {
            let forward = lane_path(self.source, &_path.start)?;
            let reverse = lane_path(self.source, &_path.end)?;
            anyhow::ensure!(
                forward.as_ref() == Some(_path)
                    && reverse.is_some_and(|lane| {
                        lane.start == _path.end
                            && lane.end == _path.start
                            && lane
                                .steps
                                .into_iter()
                                .eq(_path.steps.iter().rev().map(reverse_step))
                    }),
                "the placed device route disagrees with an independently rooted lane at {:?}",
                _path.start
            );
        }
        Ok(())
    }

    fn check_projection(
        &mut self,
        _start: &Pinned,
        _path: &LanePath,
        _reciprocal: bool,
    ) -> Result<()> {
        if CHECK_PLACED_RANGES.with(std::cell::Cell::get) {
            let independent = if _reciprocal {
                reversible_lane(self.source, _start, self.sections.as_mut())?
            } else {
                reversible_panel_lane(
                    self.source,
                    self.source.root(),
                    _start,
                    self.sections.as_mut(),
                )?
            };
            anyhow::ensure!(
                independent
                    .as_ref()
                    .is_some_and(|(path, proved)| *proved && path == _path),
                "the placed range disagrees with the independently rooted lane at {_start:?}"
            );
        }
        Ok(())
    }

    fn remember_join(&mut self, panel: TermKey, outward: LanePoint) {
        let start = outward.start();
        let end = outward.end();
        let source = self.source;
        let Some(across) = source.panel_across(panel, start.pin).ok().flatten() else {
            return;
        };
        if !source
            .panel_across(panel, across)
            .is_ok_and(|pin| pin == Some(start.pin))
        {
            return;
        }
        let opposite = Pinned {
            chain: start.chain.clone(),
            pin: across,
        };
        let Some((depth, path)) = self.known_path(&opposite, true, 2) else {
            return;
        };
        let local = LiftedPath {
            prefix: opposite.chain[..depth].to_vec(),
            path,
        };
        let inside = local.end();
        if inside == end
            || local.path.lane.steps.len() + 1 + outward.len() > MAX_STEPS
            || self.joined.contains_key(&inside)
            || self.joined.contains_key(&end)
        {
            return;
        }
        let crossing = Step::Crossing {
            panel: start.chain.clone(),
            from: across,
            to: start.pin,
        };
        let join = Arc::new(JoinedLane {
            inside: inside.clone(),
            local,
            outside: end.clone(),
            outward,
            crossing,
        });
        self.joined.insert(inside, Arc::clone(&join));
        self.joined.insert(end, join);
        record_joined(0);
    }

    fn known_path(
        &mut self,
        start: &Pinned,
        panel: bool,
        minimum_placements: u128,
    ) -> Option<(usize, Arc<ClosedPath>)> {
        let counts = self.counts?;
        let source = self.source;
        let terms = terms_along(source, source.root(), &start.chain);
        // `attached` examines containing devices even where a net is closed. Do not remove
        // one from the walk's ancestry by rebasing below it. An unknown kind is also unproved.
        let scopes = terms[..start.chain.len()]
            .iter()
            .take_while(|&&term| {
                *self.outside_device.entry(term).or_insert_with(|| {
                    source
                        .kind(term)
                        .is_ok_and(|kind| kind.is_none_or(|kind| !kind.is_device()))
                })
            })
            .count();
        for depth in (1..scopes).rev() {
            let term = terms[depth];
            if counts.get(&term).copied().unwrap_or_default() < minimum_placements {
                continue;
            }
            let relative = Pinned {
                chain: start.chain[depth..].to_vec(),
                pin: start.pin,
            };
            let paths = if panel {
                &mut self.panel_tails
            } else {
                &mut self.paths
            };
            let path = paths
                .entry((term, relative))
                .or_insert_with_key(|(_, relative)| {
                    let path = prove(source, term, relative, panel).ok().flatten();
                    if path.is_some() && !panel {
                        record_walk(2);
                    }
                    path.map(Arc::new)
                });
            let Some(path) = path else { continue };
            let prefix = &start.chain[..depth];
            if !path.fits_cells(source, terms[depth - 1], std::iter::once(prefix[depth - 1])) {
                continue;
            }
            return Some((depth, Arc::clone(path)));
        }
        None
    }
}

struct ClosedPath {
    lane: LanePath,
    root_nets: Vec<(LocalNet, u64)>,
}

impl ClosedPath {
    /// Private child nets can still be connected by a parent row. Check the
    /// actual cells across which a relative route will be reused.
    fn fits_cells(
        &self,
        source: &impl WireSource,
        parent: TermKey,
        mut cells: impl Iterator<Item = LocalCell>,
    ) -> bool {
        self.root_nets.is_empty()
            || source.pins(parent).is_ok_and(|pins| {
                cells.all(|cell| {
                    self.root_nets
                        .iter()
                        .all(|&(net, offset)| pins.net_above(cell, net, offset).is_none())
                })
            })
    }
}

/// The caller proves the ancestral scopes are outside devices. The same
/// complete physical route must hold across every selected child of the parent.
pub(crate) fn closed_in_run(
    source: &impl WireSource,
    term: TermKey,
    start: &Pinned,
    parent: &crate::build::placement_runs::Hop,
) -> Option<LanePath> {
    let path = prove(source, term, start, false).ok().flatten()?;
    path.fits_cells(
        source,
        parent.parent,
        (parent.run.start..parent.run.end).map(LocalCell),
    )
    .then_some(path.lane)
}

fn prove(
    source: &impl WireSource,
    term: TermKey,
    start: &Pinned,
    panel: bool,
) -> Result<Option<ClosedPath>> {
    let mut root_nets = Vec::new();
    let mut record = |chain: &[LocalCell], pin: LocalPin| -> Result<bool> {
        let Some((depth, net, offset)) = highest_terminal_net_in(source, term, chain, pin)? else {
            return Ok(false);
        };
        if depth == 0 {
            if net_has_stub(&*source.pins(term)?, net, offset) {
                return Ok(false);
            }
            root_nets.push((net, offset));
        }
        Ok(true)
    };
    if !record(&start.chain, start.pin)? {
        return Ok(None);
    }
    let lane = if panel {
        reversible_panel_lane(source, term, start, None)?
            .and_then(|(lane, reversible)| reversible.then_some(lane))
    } else {
        lane_path_from(source, term, start)?
    };
    let Some(lane) = lane else {
        return Ok(None);
    };
    // The walker follows the starting net, the far side of every cable and the exit of every
    // passive mapping. This includes the last net, where the receiving device is elected.
    for step in &lane.steps {
        let (chain, pin) = match step {
            Step::Segment { cable, to, .. } => (cable, *to),
            Step::Crossing { panel, to, .. } => (panel, *to),
        };
        if !record(chain, pin)? {
            return Ok(None);
        }
    }
    Ok(Some(ClosedPath { lane, root_nets }))
}

struct LiftedPath {
    prefix: Vec<LocalCell>,
    path: Arc<ClosedPath>,
}

impl LiftedPath {
    fn placed(&self) -> LanePath {
        lift(&self.prefix, &self.path.lane)
    }

    fn end(&self) -> Pinned {
        let relative = &self.path.lane.end;
        Pinned {
            chain: self.prefix.iter().chain(&relative.chain).copied().collect(),
            pin: relative.pin,
        }
    }
}

struct JoinedLane {
    inside: Pinned,
    local: LiftedPath,
    crossing: Step,
    outside: Pinned,
    outward: LanePoint,
}

fn reverse_step(step: &Step) -> Step {
    match step {
        Step::Segment { cable, from, to } => Step::Segment {
            cable: cable.clone(),
            from: *to,
            to: *from,
        },
        Step::Crossing { panel, from, to } => Step::Crossing {
            panel: panel.clone(),
            from: *to,
            to: *from,
        },
    }
}

impl JoinedLane {
    fn other(&self, start: &Pinned) -> &Pinned {
        if start == &self.inside {
            &self.outside
        } else {
            &self.inside
        }
    }

    fn oriented(&self, start: &Pinned) -> LanePath {
        let local = self.local.placed();
        let steps = if start == &self.inside {
            local
                .steps
                .iter()
                .rev()
                .map(reverse_step)
                .chain(std::iter::once(self.crossing.clone()))
                .chain(self.outward.steps())
                .collect()
        } else {
            self.outward
                .steps()
                .rev()
                .map(|step| reverse_step(&step))
                .chain(std::iter::once(reverse_step(&self.crossing)))
                .chain(local.steps)
                .collect()
        };
        LanePath {
            start: start.clone(),
            end: self.other(start).clone(),
            steps,
        }
    }
}

thread_local! {
    static JOINS: std::cell::Cell<[usize; 3]> = const { std::cell::Cell::new([0; 3]) };
}

pub(crate) fn joined_counts() -> [usize; 3] {
    JOINS.with(std::cell::Cell::get)
}

fn record_joined(slot: usize) {
    JOINS.with(|counts| {
        let mut data = counts.get();
        data[slot] += 1;
        counts.set(data);
    });
}

pub(super) fn lift(prefix: &[LocalCell], relative: &LanePath) -> LanePath {
    let chain = |cells: &[LocalCell]| prefix.iter().chain(cells).copied().collect();
    let terminal = |pin: &Pinned| Pinned {
        chain: chain(&pin.chain),
        pin: pin.pin,
    };
    LanePath {
        start: terminal(&relative.start),
        end: terminal(&relative.end),
        steps: relative
            .steps
            .iter()
            .map(|step| match step {
                Step::Segment { cable, from, to } => Step::Segment {
                    cable: chain(cable),
                    from: *from,
                    to: *to,
                },
                Step::Crossing { panel, from, to } => Step::Crossing {
                    panel: chain(panel),
                    from: *from,
                    to: *to,
                },
            })
            .collect(),
    }
}

pub(crate) fn net_section_counts() -> [usize; 2] {
    super::net_sections::counts()
}

thread_local! {
    static LANE_WALKS: std::cell::Cell<[usize; 3]> = const { std::cell::Cell::new([0; 3]) };
}

pub(crate) fn walk_counts() -> [usize; 3] {
    LANE_WALKS.with(std::cell::Cell::get)
}

fn record_walk(index: usize) {
    LANE_WALKS.with(|counts| {
        let mut current = counts.get();
        current[index] += 1;
        counts.set(current);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{
        internal::{End, LocalNetEnds, NetEnd, PinsOf, Stub},
        wiring::{ExportMap, Held, Structure},
    };
    use fabric_verilog::specification::ComponentKind as Kind;

    struct Boundary {
        pins: [PinsOf; 2],
        plain: PinsOf,
        exports: ExportMap,
        one_way_lead: bool,
    }

    impl Structure for Boundary {
        fn root(&self) -> TermKey {
            TermKey(0)
        }
        fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
            match (term.0, cell.0) {
                (0, 0 | 1) => TermKey(1),
                (0, 2) | (1, 2) => TermKey(4),
                (1, 0) => TermKey(2),
                (1, 1) => TermKey(3),
                _ => unreachable!(),
            }
        }
        fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
            match (term.0, cell.0) {
                (0, n) => format!("copy[{n}]"),
                (1, 0) => "host".to_owned(),
                (1, 1) => "lead".to_owned(),
                (1, 2) => "switch".to_owned(),
                _ => unreachable!(),
            }
        }
        fn cell_count(&self, term: TermKey) -> usize {
            if term.0 < 2 {
                3
            } else {
                0
            }
        }
    }

    impl WireSource for Boundary {
        fn pins(&self, term: TermKey) -> Result<Held<'_, PinsOf>> {
            Ok(Held::Borrowed(
                self.pins.get(term.0 as usize).unwrap_or(&self.plain),
            ))
        }
        fn exports(&self, _: TermKey) -> Result<Held<'_, ExportMap>> {
            Ok(Held::Borrowed(&self.exports))
        }
        fn kind(&self, term: TermKey) -> Result<Option<Kind>> {
            Ok(match term.0 {
                2 => Some(Kind::Computer),
                3 => Some(Kind::Cable),
                4 => Some(Kind::Switch),
                _ => None,
            })
        }
        fn terminal_id(&self, _: TermKey, pin: LocalPin) -> Result<String> {
            Ok(pin.0.to_string())
        }
        fn cable_partner(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
            assert_eq!(term, TermKey(3));
            if self.one_way_lead && pin == LocalPin(1) {
                return Ok(None);
            }
            Ok(Some(LocalPin(1 - pin.0)))
        }
        fn panel_across(&self, _: TermKey, _: LocalPin) -> Result<Option<LocalPin>> {
            unreachable!()
        }
    }

    #[test]
    fn shared_net_sections_project_ordered_overlap_and_both_parent_placements() {
        let part = |offset, len, cell, pin| NetEnd {
            offset,
            len,
            end: End::Part {
                cell: LocalCell(cell),
                pin: LocalPin(pin),
            },
        };
        let stub = |offset, cell| NetEnd {
            offset,
            len: 12,
            end: End::Stub {
                cell: LocalCell(cell),
                class: LocalNet(0),
                offset: 7,
            },
        };
        let scope = |ends| PinsOf {
            nets: vec![LocalNetEnds { ends }],
            ..Default::default()
        };
        let mut source = Boundary {
            pins: [
                scope(vec![
                    part(0, 12, 2, 0),
                    stub(12, 1),
                    stub(0, 0),
                    part(12, 12, 2, 20),
                ]),
                scope(vec![part(11, 10, 1, 40), part(7, 5, 0, 10)]),
            ],
            plain: PinsOf::default(),
            exports: ExportMap::new(),
            one_way_lead: false,
        };
        source.pins.iter_mut().for_each(PinsOf::index);
        let mut shared = NetSections::default();
        let read = |shared: &mut NetSections, offset| {
            shared
                .terminals(&source, TermKey(0), &[], LocalNet(0), offset)
                .unwrap()
        };
        // Hit both ends of each band and a dark offset in a nonmonotone order.
        for offset in [16, 12, 4, 11, 25, 0, 3, 5, 15, 17, 23, 4, 16] {
            let expected: Vec<_> =
                super::super::resolve_net_in(&source, TermKey(0), LocalNet(0), offset)
                    .unwrap()
                    .into_iter()
                    .map(|(chain, pin)| Pinned { chain, pin })
                    .collect();
            assert_eq!(read(&mut shared, offset), expected, "offset {offset}");
        }
        let first = read(&mut shared, 4);
        let second = read(&mut shared, 16);
        assert_eq!(
            first[0],
            Pinned {
                chain: vec![LocalCell(2)],
                pin: LocalPin(4)
            }
        );
        assert_eq!(
            second[2],
            Pinned {
                chain: vec![LocalCell(2)],
                pin: LocalPin(24)
            }
        );
        assert_eq!(first[1].chain, [LocalCell(0), LocalCell(1)]);
        assert_eq!(second[0].chain, [LocalCell(1), LocalCell(1)]);
    }

    #[test]
    fn a_relative_closed_lane_still_checks_the_particular_parent_net() {
        let net = |ends: Vec<End>| LocalNetEnds {
            ends: ends
                .into_iter()
                .map(|end| NetEnd {
                    offset: 0,
                    len: 1,
                    end,
                })
                .collect(),
        };
        let part = |cell, pin| End::Part {
            cell: LocalCell(cell),
            pin: LocalPin(pin),
        };
        let parent = PinsOf {
            nets: vec![net(vec![
                End::Stub {
                    cell: LocalCell(0),
                    class: LocalNet(1),
                    offset: 0,
                },
                part(2, 0),
            ])],
            ..Default::default()
        };
        let child = PinsOf {
            nets: vec![
                net(vec![part(0, 0), part(1, 0)]),
                net(vec![part(1, 1), part(2, 0)]),
            ],
            ..Default::default()
        };
        let mut source = Boundary {
            pins: [parent, child],
            plain: PinsOf::default(),
            exports: ExportMap::new(),
            one_way_lead: false,
        };
        source.pins.iter_mut().for_each(PinsOf::index);
        let terminal = |owner| Pinned {
            chain: vec![LocalCell(owner), LocalCell(0)],
            pin: LocalPin(0),
        };
        let counts = BTreeMap::from([(TermKey(1), 2)]);
        for declared_stub in [false, true] {
            if declared_stub {
                source.pins[1].stubs.push(Stub {
                    port: "uplink".to_owned(),
                    offset: 0,
                    len: 1,
                    net: LocalNet(1),
                    net_offset: 0,
                });
            }
            let mut lanes = ClosedLanes::new(&source, None);
            lanes.counts = Some(&counts);
            let private = terminal(1);
            let open = terminal(0);
            let expected = lane_path(&source, &private).unwrap().unwrap();
            assert_eq!(expected.end.chain, [LocalCell(1), LocalCell(2)]);
            assert_eq!(lanes.walk(&private).unwrap(), Some(expected.clone()));
            let relative = Pinned {
                chain: vec![LocalCell(0)],
                pin: LocalPin(0),
            };
            assert_eq!(
                lanes.paths[&(TermKey(1), relative)].is_some(),
                !declared_stub
            );
            let error = lane_path(&source, &open).unwrap_err().to_string();
            assert_eq!(
                error,
                "cable copy[0]/lead requires exactly one physical endpoint, got 2"
            );
            assert_eq!(lanes.walk(&open).unwrap_err().to_string(), error);
            let mut sections = NetSections::default();
            assert_eq!(
                reversible_lane(&source, &private, Some(&mut sections))
                    .unwrap()
                    .map(|(lane, _)| lane),
                Some(expected.clone())
            );
            assert_eq!(
                reversible_lane(&source, &open, Some(&mut sections))
                    .unwrap_err()
                    .to_string(),
                error
            );
            assert_eq!(lanes.walk(&private).unwrap(), Some(expected));
        }
    }
    #[test]
    fn a_root_lane_proves_the_actual_reverse_partners_and_both_net_ends() {
        let end = |cell, pin| NetEnd {
            offset: 0,
            len: 1,
            end: End::Part {
                cell: LocalCell(cell),
                pin: LocalPin(pin),
            },
        };
        let mut source = Boundary {
            pins: [
                PinsOf::default(),
                PinsOf {
                    nets: vec![
                        LocalNetEnds {
                            ends: vec![end(0, 0), end(1, 0)],
                        },
                        LocalNetEnds {
                            ends: vec![end(1, 1), end(2, 0)],
                        },
                    ],
                    ..Default::default()
                },
            ],
            plain: PinsOf::default(),
            exports: ExportMap::new(),
            one_way_lead: false,
        };
        source.pins.iter_mut().for_each(PinsOf::index);
        let host = Pinned {
            chain: vec![LocalCell(0), LocalCell(0)],
            pin: LocalPin(0),
        };
        let switch = Pinned {
            chain: vec![LocalCell(0), LocalCell(2)],
            pin: LocalPin(0),
        };
        let forward = lane_path(&source, &host).unwrap().unwrap();
        let reverse = lane_path(&source, &switch).unwrap().unwrap();
        assert_eq!(forward.end, switch);
        assert_eq!(reverse.end, host);
        assert_eq!(
            reversible_lane(&source, &host, None).unwrap(),
            Some((forward.clone(), true))
        );
        assert_eq!(
            reversible_lane(&source, &switch, None).unwrap(),
            Some((reverse, true))
        );

        source.one_way_lead = true;
        assert_eq!(
            reversible_lane(&source, &host, None).unwrap(),
            Some((forward.clone(), false))
        );
        assert_eq!(lane_path(&source, &switch).unwrap(), None);

        source.one_way_lead = false;
        source.pins[1].nets[1].ends.push(end(1, 2));
        source.pins[1].index();
        assert_eq!(
            reversible_lane(&source, &host, None).unwrap(),
            Some((forward, false))
        );
        assert_eq!(
            lane_path(&source, &switch).unwrap_err().to_string(),
            "2 ends on the net of copy[0]/switch/0"
        );
    }
}

pub(crate) fn placed_range_counts() -> [usize; 2] {
    super::route_regions::counts()
}

thread_local! {
    static CHECK_PLACED_RANGES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn check_placed_ranges<T>(run: impl FnOnce() -> T) -> T {
    struct Restore(bool);

    impl Drop for Restore {
        fn drop(&mut self) {
            CHECK_PLACED_RANGES.with(|check| check.set(self.0));
        }
    }

    let _restore = Restore(CHECK_PLACED_RANGES.with(|check| check.replace(true)));
    run()
}

thread_local! {
    static OUTER_ROUTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn outer_route_count() -> usize {
    OUTER_ROUTES.with(std::cell::Cell::get)
}
