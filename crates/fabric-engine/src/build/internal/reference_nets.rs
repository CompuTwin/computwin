//! The nets of a complete bare universe, composed from shared child frames.
//!
//! A frame records the rank of its own wires and the spans of its children.
//! Parent coverage changes which wires originate in the frame. The actual
//! parent slot decides where a covered wire goes, in both directions.
use super::{
    bound_of,
    boundary_join::{BoundaryJoins, JoinPlan},
    merged,
    net_ranks::{NetRankPlans, Phase},
    overlap,
    placed_hierarchy::PlacedHierarchy,
    skips_descent,
    terminal_nets::{visit_slots, NetCoordinate, OwnerTerminalNets, RootNetPartition},
    universe_body::{BodyCell, BodyCells, BodyPart, PartBody},
    Bound, BuildCx, End, LocalCell, LocalTerminalWire, LocalWiring, Pins, TermKey, UniverseCells,
};
use crate::{
    verilog::RawAttachmentLookup,
    verilog_internal::{
        is_internal_peer, mode_key, same_mode, ClosedInternalMate, Endpoint, ModeKey,
        TerminalNetLookup,
    },
};
use anyhow::{ensure, Context, Result};
use fabric_verilog::specification::ComponentKind;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

use std::sync::atomic::{AtomicUsize, Ordering};

/// Complete bare owners share references. The existing partial builders also
/// support selections that deliberately omit descendants.
pub(super) enum UniverseNets {
    Placed(OwnerTerminalNets),
    Shared(ReferenceNets),
}

impl UniverseNets {
    pub(super) fn placed_mut(&mut self) -> Option<&mut OwnerTerminalNets> {
        match self {
            Self::Placed(nets) => Some(nets),
            Self::Shared(_) => None,
        }
    }

    pub(super) fn view<'a, 'source>(
        &'a self,
        paths: &'a PlacedHierarchy<'source>,
    ) -> NetView<'a, 'source> {
        NetView { nets: self, paths }
    }

    pub(super) fn join_coordinates(&mut self, pairs: &[[NetCoordinate; 2]]) {
        match self {
            Self::Placed(nets) => nets.join_coordinates(pairs),
            Self::Shared(nets) => nets.join_coordinates(pairs),
        }
    }

    pub(super) fn join_roots(&mut self, partition: &[usize]) {
        match self {
            Self::Placed(nets) => nets.join_roots(partition),
            Self::Shared(nets) => nets.join_roots(partition),
        }
    }

    pub(super) fn owner_count(&self) -> usize {
        match self {
            Self::Placed(nets) => nets.owner_count(),
            Self::Shared(nets) => nets.root.owners,
        }
    }

    pub(super) fn peer_storage(&self) -> (usize, usize) {
        match self {
            Self::Placed(nets) => nets.peer_storage(),
            // Placed owner names come from the existing hierarchy directory.
            Self::Shared(nets) => (nets.root.terminals, 0),
        }
    }

    pub(super) fn plan_observation(&self) -> (usize, usize, usize) {
        match self {
            Self::Placed(nets) => nets.plan_observation(),
            Self::Shared(nets) => nets.ranks.observations(),
        }
    }

    pub(super) fn reference_shapes(&self) -> Option<(usize, usize)> {
        match self {
            Self::Placed(_) => None,
            Self::Shared(nets) => Some(nets.shapes),
        }
    }

    pub(super) fn internal_mate_work(&self) -> (usize, usize) {
        match self {
            Self::Placed(_) => (0, 0),
            Self::Shared(nets) => (
                nets.internal_mate_checks.load(Ordering::Relaxed),
                nets.internal_mate_replays.load(Ordering::Relaxed),
            ),
        }
    }

    pub(super) fn closed_peer_work(&self) -> (usize, usize) {
        match self {
            Self::Placed(nets) => nets.closed_peer_work(),
            Self::Shared(nets) => (
                nets.closed_peer_walks.load(Ordering::Relaxed),
                nets.shared_peer_reads.load(Ordering::Relaxed),
            ),
        }
    }
}

pub(super) struct NetView<'a, 'source> {
    nets: &'a UniverseNets,
    paths: &'a PlacedHierarchy<'source>,
}

impl NetView<'_, '_> {
    pub(super) fn unjoined_net_of(&self, endpoint: &Endpoint) -> Option<usize> {
        let UniverseNets::Shared(nets) = self.nets else {
            return None;
        };
        nets.unjoined_net_of(self.paths.ordinal(&endpoint.0)?, &endpoint.1)
    }

    pub(super) fn joined_net(&self, net: usize) -> usize {
        let UniverseNets::Shared(nets) = self.nets else {
            unreachable!("only shared frames replay export net pairs");
        };
        nets.joined_net(net)
    }

    pub(super) fn root_coordinate(&self, net: usize) -> Option<NetCoordinate> {
        match self.nets {
            UniverseNets::Placed(nets) => nets.root_coordinate(net),
            UniverseNets::Shared(nets) => nets.point(&nets.root, net),
        }
    }

    pub(super) fn root_coordinates(&self) -> Vec<NetCoordinate> {
        match self.nets {
            UniverseNets::Placed(nets) => nets.root_coordinates(),
            UniverseNets::Shared(nets) => nets.root_coordinates(),
        }
    }

    pub(super) fn entries(&self) -> Vec<(Endpoint, usize)> {
        match self.nets {
            UniverseNets::Placed(nets) => nets.entries().collect(),
            UniverseNets::Shared(nets) => {
                let mut entries = Vec::new();
                visit_owned(&nets.root, 0, &mut |node, part| {
                    let owner = self.paths.name_at(node);
                    for terminal in &part.terminal_names {
                        let endpoint = (owner.to_owned(), terminal.to_string());
                        let id = self
                            .net_of(&endpoint)
                            .expect("a checked physical terminal has a net");
                        entries.push((endpoint, id));
                    }
                });
                entries
            }
        }
    }

    pub(super) fn verify_raw_peers(&self) -> Result<()> {
        if let UniverseNets::Placed(nets) = self.nets {
            return nets.verify_raw_peers();
        }
        let UniverseNets::Shared(nets) = self.nets else {
            unreachable!()
        };
        let mut expected = BTreeMap::<_, Vec<_>>::new();
        visit_owned(&nets.root, 0, &mut |node, part| {
            let owner = self.paths.name_at(node);
            for (slot, terminal) in part.terminal_names.iter().enumerate() {
                let endpoint = (owner.to_owned(), terminal.to_string());
                let net = self
                    .net_of(&endpoint)
                    .expect("a checked physical terminal has a net");
                expected.entry(net).or_default().push((
                    owner,
                    terminal.as_ref(),
                    part.terminals[slot].2,
                ));
            }
        });
        for net in 0..nets.root.net_count {
            let rows = expected.get(&net).map_or(&[][..], Vec::as_slice);
            let mut count = 0;
            let found = self.visit_raw(net, &mut |owner, terminal, required| {
                ensure!(
                    rows.get(count) == Some(&(owner, terminal, required)),
                    "raw peer order or identity differs at net {net}, occurrence {count}"
                );
                count += 1;
                Ok(())
            })?;
            ensure!(
                found == !rows.is_empty() && count == rows.len(),
                "raw peer count differs at net {net}, occurrence {count}"
            );
        }
        Ok(())
    }
}

impl TerminalNetLookup for NetView<'_, '_> {
    fn net_of(&self, endpoint: &Endpoint) -> Option<usize> {
        match self.nets {
            UniverseNets::Placed(nets) => nets.net_of(endpoint),
            UniverseNets::Shared(nets) => {
                let node = self.paths.ordinal(&endpoint.0)?;
                nets.net_of(node, &endpoint.1)
            }
        }
    }

    fn closed_internal_mate(
        &self,
        net: usize,
        selected: &ModeKey,
    ) -> Option<ClosedInternalMate<'_>> {
        let UniverseNets::Shared(nets) = self.nets else {
            return None;
        };
        nets.internal_mate(net, selected, self.paths)
    }
}

impl RawAttachmentLookup for NetView<'_, '_> {
    fn visit_raw(
        &self,
        net: usize,
        visit: &mut dyn FnMut(&str, &str, bool) -> Result<()>,
    ) -> Result<bool> {
        match self.nets {
            UniverseNets::Placed(nets) => nets.visit_raw(net, visit),
            UniverseNets::Shared(nets) => nets.visit_raw(net, self.paths, visit),
        }
    }
}

pub(super) struct ReferenceNets {
    root: Arc<Frame>,
    ranks: NetRankPlans,
    inherited: Option<RootNetPartition>,
    closed: BTreeMap<usize, PeerRecipes>,
    internal_mates: Mutex<InternalMateRecipes>,
    internal_mate_checks: AtomicUsize,
    internal_mate_replays: AtomicUsize,
    shapes: (usize, usize),
    closed_peer_walks: AtomicUsize,
    shared_peer_reads: AtomicUsize,
}

type PeerRecipes = Mutex<BTreeMap<NetCoordinate, Arc<[RelativePeer]>>>;

struct RelativePeer {
    node: usize,
    terminal: Arc<str>,
    required: bool,
}

type InternalMateRecipes = BTreeMap<(usize, NetCoordinate), Vec<(ModeKey, MateRecipe)>>;

enum MateRecipe {
    NeedsAliases,
    Count(usize),
    One {
        node: usize,
        terminal: Arc<str>,
        admits_mode: bool,
    },
}

impl MateRecipe {
    fn check(frame: &Frame, point: NetCoordinate, selected: &ModeKey) -> Self {
        let mut needs_aliases = false;
        let mut count = 0;
        let mut first = None;
        visit_frame(frame, 0, &[point], &mut |node, wiring, slot| {
            let part = frame.at(node).own().expect("a raw occurrence has a part");
            let name = &wiring.terminal_names[slot];
            let terminal = part
                .bound
                .specification
                .terminals
                .iter()
                .find(|terminal| terminal.id.as_str() == name.as_ref())
                .expect("a raw occurrence has a declared terminal");
            // An alias can turn even a filtered conductor or wrapper into a
            // physical peer, or make two distinct raw slots one peer. Keep
            // those nets on the exact canonical attachment reader.
            needs_aliases |= terminal.export.is_some();
            if is_internal_peer(part.bound.specification.kind) {
                count += 1;
                if count == 1 {
                    let admits_mode = terminal
                        .modes
                        .iter()
                        .any(|id| same_mode(selected, &mode_key(&part.bound.modes[id])));
                    first = Some(Self::One {
                        node,
                        terminal: Arc::clone(name),
                        admits_mode,
                    });
                }
            }
            Ok(())
        })
        .expect("a closed mate visit is infallible");
        if needs_aliases {
            Self::NeedsAliases
        } else if count == 1 {
            first.expect("the one peer was retained")
        } else {
            Self::Count(count)
        }
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Descend {
    Full,
    Shallow,
    None,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct FrameKey {
    term: TermKey,
    bind: bool,
    depth: Descend,
    coverage: usize,
}

pub(super) struct Frame {
    shape: usize,
    term: TermKey,
    depth: Descend,
    own: Option<Arc<PartBody>>,
    cells: Option<Arc<Vec<BodyCell>>>,
    cell_slots: Option<Vec<Option<usize>>>,
    complete_exports: bool,
    boundary: Option<Arc<JoinPlan>>,
    own_ranks: usize,
    boundary_ranks: usize,
    node_count: usize,
    net_count: usize,
    children: Vec<ChildFrame>,
    owners: usize,
    terminals: usize,
}

struct ChildFrame {
    node_start: usize,
    net_start: usize,
    slot: LocalCell,
    checked_interior: bool,
    frame: Arc<Frame>,
}

impl Frame {
    pub(super) fn children(&self) -> impl Iterator<Item = (&BodyCell, usize, bool, &Frame)> {
        self.cells
            .as_deref()
            .into_iter()
            .flatten()
            .zip(&self.children)
            .map(|(cell, child)| {
                (
                    cell,
                    child.node_start,
                    child.checked_interior,
                    child.frame.as_ref(),
                )
            })
    }

    pub(super) fn entered(&self) -> bool {
        self.depth != Descend::None
    }

    pub(super) fn own(&self) -> Option<&PartBody> {
        self.own.as_deref()
    }

    fn edge_at(&self, node: usize) -> (&BodyCell, &ChildFrame) {
        let index = self
            .children
            .partition_point(|child| child.node_start <= node)
            - 1;
        (
            &self.cells.as_ref().expect("a child has a body cell")[index],
            &self.children[index],
        )
    }

    pub(super) fn at(&self, mut node: usize) -> &Self {
        let mut frame = self;
        while node != 0 {
            let (_, child) = frame.edge_at(node);
            node -= child.node_start;
            frame = &child.frame;
        }
        frame
    }

    pub(super) fn export_term(&self) -> Option<TermKey> {
        (self.complete_exports
            && self.entered()
            && self.own().is_some_and(|part| {
                part.bound
                    .specification
                    .terminals
                    .iter()
                    .any(|port| port.export.is_some())
            }))
        .then_some(self.term)
    }

    pub(super) fn visit_segments(
        &self,
        mut node: usize,
        mut visit: impl FnMut(&[fabric_verilog::identity::PathSegment]),
    ) {
        let mut frame = self;
        while node != 0 {
            let (cell, child) = frame.edge_at(node);
            visit(&cell.segments);
            node -= child.node_start;
            frame = &child.frame;
        }
    }

    /// Search real owning ancestors in the same nearest-first order as the placed reader.
    pub(super) fn nearest<T>(
        &self,
        relative: usize,
        start: usize,
        select: &impl Fn(usize) -> Option<T>,
    ) -> Option<T> {
        if relative == 0 {
            return None;
        }
        let (_, child) = self.edge_at(relative);
        child
            .frame
            .nearest(
                relative - child.node_start,
                start + child.node_start,
                select,
            )
            .or_else(|| select(start))
    }
}

enum Wire {
    Local(usize),
    Parent(NetCoordinate),
}

struct Builder {
    frames: HashMap<FrameKey, Arc<Frame>>,
    ranks: NetRankPlans,
    prune_bare: bool,
}

fn add_active_range(
    active: &mut BTreeMap<u32, Vec<(u64, u64)>>,
    class: u32,
    lo: u64,
    hi: u64,
) -> bool {
    if lo >= hi {
        return false;
    }
    let ranges = active.entry(class).or_default();
    if !overlap(ranges, &[(lo, hi)]).is_empty() {
        let fully_covered = ranges.iter().any(|&(a, b)| a <= lo && hi <= b);
        if fully_covered {
            return false;
        }
    }
    ranges.push((lo, hi));
    *ranges = merged(std::mem::take(ranges));
    true
}

fn active_bare_cells(
    cx: &BuildCx<'_>,
    term: TermKey,
    coverage_ranges: &[(u32, u64, u64)],
    cells: &[BodyCell],
) -> Result<Vec<bool>> {
    let mut active = BTreeMap::<u32, Vec<(u64, u64)>>::new();
    for &(class, lo, hi) in coverage_ranges {
        active
            .entry(class)
            .or_default()
            .push((lo, hi.saturating_add(1)));
    }
    for ranges in active.values_mut() {
        *ranges = merged(std::mem::take(ranges));
    }
    let pins = cx.get::<Pins>(term)?;
    let mut is_internal_link = vec![false; cells.len()];
    for (i, body) in cells.iter().enumerate() {
        if body.component
            && bound_of(&cx.get::<Bound>(body.term)?)
                .is_some_and(|b| b.specification.kind == ComponentKind::InternalLink)
        {
            is_internal_link[i] = true;
        }
    }
    let mut link_coords: BTreeMap<usize, Vec<(u32, u64, u64)>> = BTreeMap::new();
    let mut bare_stubs: BTreeMap<(usize, u32), Vec<(u32, u64, u64, u64, u64)>> = BTreeMap::new();
    let mut cell_coords: Vec<(usize, u32, u64, u64)> = Vec::new();
    for (net_idx, net) in pins.nets.iter().enumerate() {
        let net_class = net_idx as u32;
        for end in &net.ends {
            if end.len == 0 {
                continue;
            }
            let lo = end.offset;
            let hi = end.offset.saturating_add(end.len);
            match end.end {
                End::Part { cell, .. } => {
                    let idx = cell.index();
                    cell_coords.push((idx, net_class, lo, hi));
                    if is_internal_link[idx] {
                        link_coords
                            .entry(idx)
                            .or_default()
                            .push((net_class, lo, hi));
                    }
                }
                End::Stub {
                    cell,
                    class: sub_class,
                    offset: sub_offset,
                } => {
                    let idx = cell.index();
                    cell_coords.push((idx, net_class, lo, hi));
                    if !cells[idx].component {
                        bare_stubs.entry((idx, sub_class.0)).or_default().push((
                            net_class,
                            lo,
                            hi,
                            sub_offset,
                            sub_offset.saturating_add(end.len),
                        ));
                    }
                }
            }
        }
    }
    loop {
        let mut changed = false;
        for coords in link_coords.values() {
            let touches = coords.iter().any(|&(net_class, lo, hi)| {
                active
                    .get(&net_class)
                    .is_some_and(|ranges| !overlap(ranges, &[(lo, hi)]).is_empty())
            });
            if touches {
                for &(net_class, lo, hi) in coords {
                    changed |= add_active_range(&mut active, net_class, lo, hi);
                }
            }
        }
        for stubs in bare_stubs.values() {
            if stubs.len() < 2 {
                continue;
            }
            let mut active_sub = Vec::new();
            for &(net_class, lo, hi, sub_lo, _) in stubs {
                let Some(ranges) = active.get(&net_class) else {
                    continue;
                };
                for (a, b) in overlap(ranges, &[(lo, hi)]) {
                    active_sub.push((sub_lo + (a - lo), sub_lo + (b - lo)));
                }
            }
            if active_sub.is_empty() {
                continue;
            }
            let active_sub = merged(active_sub);
            for &(net_class, lo, _, sub_lo, sub_hi) in stubs {
                for (a, b) in overlap(&active_sub, &[(sub_lo, sub_hi)]) {
                    changed |= add_active_range(
                        &mut active,
                        net_class,
                        lo + (a - sub_lo),
                        lo + (b - sub_lo),
                    );
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut keep = vec![false; cells.len()];
    for (idx, net_class, lo, hi) in cell_coords {
        if active
            .get(&net_class)
            .is_some_and(|ranges| !overlap(ranges, &[(lo, hi)]).is_empty())
        {
            keep[idx] = true;
        }
    }
    Ok(keep)
}

impl Builder {
    fn frame(&mut self, cx: &BuildCx<'_>, key: FrameKey) -> Result<Arc<Frame>> {
        if let Some(frame) = self.frames.get(&key) {
            return Ok(Arc::clone(frame));
        }
        let own = key.bind.then(|| cx.get::<BodyPart>(key.term)).transpose()?;
        let cells = (key.depth != Descend::None)
            .then(|| cx.get::<BodyCells>(key.term))
            .transpose()?;
        let boundary = if key.depth == Descend::None {
            None
        } else {
            let plan = cx.get::<BoundaryJoins>(key.term)?;
            (!plan.is_empty()).then_some(plan)
        };
        let own_ranks = own
            .as_ref()
            .filter(|part| !part.wiring.terminals.is_empty())
            .map_or(0, |part| {
                self.ranks
                    .plan(key.term, Phase::Terminals, key.coverage, |emit| {
                        for (_, wire, _) in &part.wiring.terminals {
                            let LocalTerminalWire::Net(point) = *wire else {
                                unreachable!("the shared terminal recipe was checked")
                            };
                            emit(point);
                        }
                    })
            });
        let boundary_ranks = boundary.as_ref().map_or(0, |plan| {
            self.ranks.plan(
                key.term,
                Phase::Boundary { own: own_ranks },
                key.coverage,
                |emit| plan.replay(|parent, _, _| emit(parent)),
            )
        });
        let mut frame = Frame {
            shape: 0,
            term: key.term,
            depth: key.depth,
            owners: usize::from(
                own.as_ref()
                    .is_some_and(|part| !part.wiring.terminals.is_empty()),
            ),
            terminals: own.as_ref().map_or(0, |part| part.wiring.terminals.len()),
            own,
            cells: cells.clone(),
            cell_slots: None,
            complete_exports: true,
            boundary,
            own_ranks,
            boundary_ranks,
            node_count: 1,
            net_count: self.ranks.get(own_ranks).len() + self.ranks.get(boundary_ranks).len(),
            children: Vec::new(),
        };
        if let Some(cells) = cells {
            let keep = if self.prune_bare && !key.bind && key.depth == Descend::Full {
                Some(active_bare_cells(
                    cx,
                    key.term,
                    self.ranks.coverage_ranges(key.coverage),
                    &cells,
                )?)
            } else {
                None
            };
            let mut kept_cells = Vec::new();
            let mut cell_slots = Vec::new();
            let mut omitted_any = false;
            for (i, body) in cells.iter().enumerate() {
                if keep.as_ref().is_some_and(|k| !k[i]) {
                    cell_slots.push(None);
                    omitted_any = true;
                    continue;
                }
                let cell = body.slot;
                let coverage = frame.boundary.as_ref().map_or(0, |plan| {
                    self.ranks.coverage(key.term, cell, || plan.coverage(cell))
                });
                let child = self.frame(
                    cx,
                    FrameKey {
                        term: body.term,
                        bind: body.component,
                        depth: if body.descend && key.depth == Descend::Full {
                            Descend::Full
                        } else {
                            Descend::None
                        },
                        coverage,
                    },
                )?;
                cell_slots.push(Some(frame.children.len()));
                kept_cells.push(body.clone());
                let edge = ChildFrame {
                    node_start: frame.node_count,
                    net_start: frame.net_count,
                    slot: cell,
                    checked_interior: false,
                    frame: child,
                };
                frame.node_count = frame
                    .node_count
                    .checked_add(edge.frame.node_count)
                    .context("too many universe nodes")?;
                frame.net_count = frame
                    .net_count
                    .checked_add(edge.frame.net_count)
                    .context("too many universe nets")?;
                {
                    frame.owners += edge.frame.owners;
                    frame.terminals += edge.frame.terminals;
                }
                frame.children.push(edge);
            }
            if omitted_any {
                frame.cells = Some(Arc::new(kept_cells));
                frame.cell_slots = Some(cell_slots);
                frame.complete_exports = false;
            }
        }
        frame.shape = self.frames.len();
        let frame = Arc::new(frame);
        self.frames.insert(key, Arc::clone(&frame));
        Ok(frame)
    }

    fn root_frame(
        &mut self,
        cx: &BuildCx<'_>,
        term: TermKey,
        bind: bool,
        depth: Descend,
        selection: UniverseCells<'_>,
    ) -> Result<Arc<Frame>> {
        if matches!(selection, UniverseCells::All) {
            return self.frame(
                cx,
                FrameKey {
                    term,
                    bind,
                    depth,
                    coverage: 0,
                },
            );
        }
        let own = bind.then(|| cx.get::<BodyPart>(term)).transpose()?;
        let cells = (depth != Descend::None)
            .then(|| cx.get::<BodyCells>(term))
            .transpose()?;
        let boundary = if depth == Descend::None {
            None
        } else {
            let plan = cx.get::<BoundaryJoins>(term)?;
            (!plan.is_empty()).then_some(plan)
        };
        let own_ranks = own
            .as_ref()
            .filter(|part| !part.wiring.terminals.is_empty())
            .map_or(0, |part| {
                self.ranks.plan(term, Phase::Terminals, 0, |emit| {
                    for (_, wire, _) in &part.wiring.terminals {
                        let LocalTerminalWire::Net(point) = *wire else {
                            unreachable!("the shared terminal recipe was checked")
                        };
                        emit(point);
                    }
                })
            });
        let boundary_ranks = boundary.as_ref().map_or(0, |plan| {
            self.ranks
                .plan(term, Phase::Boundary { own: own_ranks }, 0, |emit| {
                    plan.replay(|parent, _, _| emit(parent))
                })
        });
        let mut frame = Frame {
            shape: usize::MAX,
            term,
            depth,
            owners: usize::from(
                own.as_ref()
                    .is_some_and(|part| !part.wiring.terminals.is_empty()),
            ),
            terminals: own.as_ref().map_or(0, |part| part.wiring.terminals.len()),
            own,
            cells: cells.clone(),
            cell_slots: None,
            complete_exports: false,
            boundary,
            own_ranks,
            boundary_ranks,
            node_count: 1,
            net_count: self.ranks.get(own_ranks).len() + self.ranks.get(boundary_ranks).len(),
            children: Vec::new(),
        };
        if let Some(cells) = cells {
            let mut kept_cells = Vec::new();
            let mut cell_slots = Vec::with_capacity(cells.len());
            let mut omitted_any = false;
            for body in cells.iter() {
                let cell = body.slot;
                if selection.omits(cell) {
                    cell_slots.push(None);
                    omitted_any = true;
                    continue;
                }
                let is_boundary = matches!(selection, UniverseCells::ChildBoundaries(cells) if cells.contains(&cell));
                let coverage = frame.boundary.as_ref().map_or(0, |plan| {
                    self.ranks.coverage(term, cell, || plan.coverage(cell))
                });
                let child = self.frame(
                    cx,
                    FrameKey {
                        term: body.term,
                        bind: body.component,
                        depth: if body.descend && depth == Descend::Full && !is_boundary {
                            Descend::Full
                        } else {
                            Descend::None
                        },
                        coverage,
                    },
                )?;
                cell_slots.push(Some(frame.children.len()));
                kept_cells.push(body.clone());
                let edge = ChildFrame {
                    node_start: frame.node_count,
                    net_start: frame.net_count,
                    slot: cell,
                    checked_interior: is_boundary,
                    frame: child,
                };
                frame.node_count = frame
                    .node_count
                    .checked_add(edge.frame.node_count)
                    .context("too many universe nodes")?;
                frame.net_count = frame
                    .net_count
                    .checked_add(edge.frame.net_count)
                    .context("too many universe nets")?;
                {
                    frame.owners += edge.frame.owners;
                    frame.terminals += edge.frame.terminals;
                }
                frame.children.push(edge);
            }
            if omitted_any {
                frame.cells = Some(Arc::new(kept_cells));
                frame.cell_slots = Some(cell_slots);
            }
        }
        Ok(Arc::new(frame))
    }
}

impl ReferenceNets {
    pub(super) fn new_with_selection(
        cx: &BuildCx<'_>,
        term: TermKey,
        selection: UniverseCells<'_>,
        prune_bare: bool,
    ) -> Result<Self> {
        let mut builder = Builder {
            frames: HashMap::new(),
            ranks: NetRankPlans::default(),
            prune_bare,
        };
        let root = builder.root_frame(
            cx,
            term,
            bound_of(&cx.get::<Bound>(term)?).is_some(),
            if skips_descent(cx, term)? {
                Descend::Shallow
            } else {
                Descend::Full
            },
            selection,
        )?;
        let mut closed = BTreeMap::new();
        for frame in builder.frames.values() {
            if frame.term != term
                && frame.boundary.is_some()
                && cx.ids().block(frame.term).placements > 1
            {
                closed.entry(frame.shape).or_insert_with(Mutex::default);
            }
        }
        builder.ranks.finish();
        Ok(Self {
            root,
            ranks: builder.ranks,
            inherited: None,
            closed,
            internal_mates: Mutex::default(),
            internal_mate_checks: AtomicUsize::new(0),
            internal_mate_replays: AtomicUsize::new(0),
            shapes: (
                builder.frames.len(),
                builder
                    .frames
                    .values()
                    .map(|frame| frame.children.len())
                    .sum(),
            ),
            closed_peer_walks: AtomicUsize::new(0),
            shared_peer_reads: AtomicUsize::new(0),
        })
    }

    pub(super) fn body(&self) -> Arc<Frame> {
        Arc::clone(&self.root)
    }

    fn local_width(&self, frame: &Frame) -> usize {
        self.ranks.get(frame.own_ranks).len() + self.ranks.get(frame.boundary_ranks).len()
    }

    fn point(&self, frame: &Frame, relative: usize) -> Option<NetCoordinate> {
        let own = self.ranks.get(frame.own_ranks);
        own.point(relative).or_else(|| {
            self.ranks
                .get(frame.boundary_ranks)
                .point(relative.checked_sub(own.len())?)
        })
    }

    fn root_coordinates(&self) -> Vec<NetCoordinate> {
        (0..self.local_width(&self.root))
            .map(|rank| self.point(&self.root, rank).unwrap())
            .collect()
    }

    fn join_roots(&mut self, partition: &[usize]) {
        self.inherited = Some(RootNetPartition::new(partition, |net| {
            self.point(&self.root, net)
        }));
    }

    fn join_coordinates(&mut self, pairs: &[[NetCoordinate; 2]]) {
        self.inherited = (!pairs.is_empty())
            .then(|| RootNetPartition::from_coordinates(self.root_coordinates(), pairs));
    }

    fn net_of(&self, node: usize, terminal: &str) -> Option<usize> {
        Some(self.joined_net(self.unjoined_net_of(node, terminal)?))
    }

    fn unjoined_net_of(&self, node: usize, terminal: &str) -> Option<usize> {
        let Wire::Local(net) = self.resolve(&self.root, node, 0, terminal)? else {
            return None;
        };
        Some(net)
    }

    fn joined_net(&self, net: usize) -> usize {
        self.inherited
            .as_ref()
            .map_or(net, |partition| partition.representative(net))
    }

    fn resolve(
        &self,
        frame: &Frame,
        node: usize,
        first_net: usize,
        terminal: &str,
    ) -> Option<Wire> {
        let point = if node == 0 {
            let wiring = &frame.own.as_ref()?.wiring;
            let slot = *wiring.terminal_slots.get(terminal)?;
            let LocalTerminalWire::Net(point) = wiring.terminals[slot].1 else {
                return None;
            };
            point
        } else {
            let index = frame
                .children
                .partition_point(|child| child.node_start <= node)
                .checked_sub(1)?;
            let child = &frame.children[index];
            match self.resolve(
                &child.frame,
                node - child.node_start,
                first_net + child.net_start,
                terminal,
            )? {
                Wire::Local(net) => return Some(Wire::Local(net)),
                Wire::Parent(point) => frame.boundary.as_ref()?.parent_at(child.slot, point)?,
            }
        };
        let own = self.ranks.get(frame.own_ranks);
        if let Some(rank) = own.rank(point) {
            return Some(Wire::Local(first_net + rank));
        }
        if let Some(rank) = self.ranks.get(frame.boundary_ranks).rank(point) {
            return Some(Wire::Local(first_net + own.len() + rank));
        }
        Some(Wire::Parent(point))
    }

    fn internal_mate<'a>(
        &self,
        net: usize,
        selected: &ModeKey,
        paths: &'a PlacedHierarchy<'_>,
    ) -> Option<ClosedInternalMate<'a>> {
        let (frame, placed, point) = self.locate(net)?;
        // Parent joins and inherited partitions can change root nets only.
        // A local net originated here because its coordinate was not
        // covered by its parent. All occurrences are in this exact frame.
        if placed == 0 || !self.closed.contains_key(&frame.shape) {
            return None;
        }
        let mut recipes = self
            .internal_mates
            .lock()
            .expect("a shared mate recipe lock");
        let modes = recipes.entry((frame.shape, point)).or_default();
        let (index, _reused) =
            if let Some(index) = modes.iter().position(|(key, _)| key == selected) {
                (index, true)
            } else {
                modes.push((selected.clone(), MateRecipe::check(frame, point, selected)));
                (modes.len() - 1, false)
            };
        let recipe = &modes[index].1;
        if !matches!(recipe, MateRecipe::NeedsAliases) {
            let count = if _reused {
                &self.internal_mate_replays
            } else {
                &self.internal_mate_checks
            };
            count.fetch_add(1, Ordering::Relaxed);
        }
        match recipe {
            MateRecipe::NeedsAliases => None,
            MateRecipe::Count(count) => Some(ClosedInternalMate::Count(*count)),
            MateRecipe::One {
                node,
                terminal,
                admits_mode,
            } => Some(ClosedInternalMate::One {
                owner: paths.name_at(placed + node),
                terminal: Arc::clone(terminal),
                admits_mode: *admits_mode,
            }),
        }
    }

    fn locate(&self, net: usize) -> Option<(&Frame, usize, NetCoordinate)> {
        if net >= self.root.net_count {
            return None;
        }
        let mut frame = self.root.as_ref();
        let mut node = 0;
        let mut remainder = net;
        while remainder >= self.local_width(frame) {
            let index = frame
                .children
                .partition_point(|child| child.net_start + child.frame.net_count <= remainder);
            let child = &frame.children[index];
            remainder -= child.net_start;
            node += child.node_start;
            frame = &child.frame;
        }
        self.point(frame, remainder)
            .map(|point| (frame, node, point))
    }

    fn visit_raw(
        &self,
        net: usize,
        paths: &PlacedHierarchy<'_>,
        visit: &mut dyn FnMut(&str, &str, bool) -> Result<()>,
    ) -> Result<bool> {
        if net >= self.root.net_count {
            return Ok(false);
        }
        if let Some(roots) = &self.inherited {
            if let Some(points) = roots.members(net) {
                return visit_frame(&self.root, 0, points, &mut |node, wiring, slot| {
                    visit(
                        paths.name_at(node),
                        &wiring.terminal_names[slot],
                        wiring.terminals[slot].2,
                    )
                });
            }
            if roots.representative(net) != net {
                return Ok(false);
            }
        }
        let (frame, node, point) = self.locate(net).expect("a shared net has a rank");
        if node != 0 {
            if let Some(closed) = self
                .closed
                .get(&frame.shape)
                .filter(|_| frame.boundary.is_some())
            {
                let peers = {
                    let mut by_net = closed.lock().expect("a shared peer recipe lock");
                    match by_net.entry(point) {
                        std::collections::btree_map::Entry::Occupied(entry) => {
                            self.shared_peer_reads.fetch_add(1, Ordering::Relaxed);
                            Arc::clone(entry.get())
                        }
                        std::collections::btree_map::Entry::Vacant(entry) => {
                            self.closed_peer_walks.fetch_add(1, Ordering::Relaxed);
                            let mut peers = Vec::new();
                            visit_frame(frame, 0, &[point], &mut |node, wiring, slot| {
                                peers.push(RelativePeer {
                                    node,
                                    terminal: Arc::clone(&wiring.terminal_names[slot]),
                                    required: wiring.terminals[slot].2,
                                });
                                Ok(())
                            })?;
                            Arc::clone(entry.insert(peers.into()))
                        }
                    }
                };
                for peer in peers.iter() {
                    visit(
                        paths.name_at(node + peer.node),
                        &peer.terminal,
                        peer.required,
                    )?;
                }
                return Ok(!peers.is_empty());
            }
            if frame.boundary.is_some() {
                self.closed_peer_walks.fetch_add(1, Ordering::Relaxed);
            }
        }
        visit_frame(frame, node, &[point], &mut |node, wiring, slot| {
            visit(
                paths.name_at(node),
                &wiring.terminal_names[slot],
                wiring.terminals[slot].2,
            )
        })
    }
}

fn visit_frame(
    frame: &Frame,
    node: usize,
    points: &[NetCoordinate],
    visit: &mut impl FnMut(usize, &LocalWiring, usize) -> Result<()>,
) -> Result<bool> {
    let mut found = false;
    if let Some(part) = &frame.own {
        let wiring = &part.wiring;
        found = visit_slots(wiring, points, |slot| visit(node, wiring, slot))?;
    }
    if let Some(boundary) = &frame.boundary {
        super::terminal_nets::visit_children(boundary, points, |cell, points| {
            let child_idx = match &frame.cell_slots {
                Some(slots) => match slots.get(cell.0 as usize).copied().flatten() {
                    Some(idx) => idx,
                    None => return Ok(()),
                },
                None => cell.0 as usize,
            };
            let child = &frame.children[child_idx];
            found |= visit_frame(&child.frame, node + child.node_start, points, visit)?;
            Ok(())
        })?;
    }
    Ok(found)
}

fn visit_owned<'a>(frame: &'a Frame, node: usize, visit: &mut impl FnMut(usize, &'a LocalWiring)) {
    if let Some(part) = &frame.own {
        visit(node, &part.wiring);
    }
    for child in &frame.children {
        visit_owned(&child.frame, node + child.node_start, visit);
    }
}
