//! R-2 on the term track (RT-ARCH-1021, T2): the straight-line reach of cables between placed rack
//! envelopes, decided without a flat model.
//!
//! The flat check is `verilog_fixed_routes::straight_line_reach` over a `FabricDef`: every cable
//! has two connector ends, each bound to the face of the part it mates; a face of a device or a
//! panel lies in the rack that holds the part; a placed and enveloped rack bounds the end by a
//! region (the footprint diagonal horizontally, the full height vertically, around the rack's
//! `RT_POSITION_MM`); a cable whose authored stock is shorter than the least distance between its
//! two regions is a hard rejection naming both. This module decides the same thing from the term
//! model.
//!
//! * A cable end is the part its net meets. [`crate::build::wiring::Segments`] gives, per cable
//!   cell of a term, the end of every lane as that term sees it: the part terminals the net meets
//!   inside the term (a chain of cells below it) and the ports it leaves the term through.
//! * An end that meets a part inside the term, whose nearest enclosing rack is a rack below the
//!   term, is located by that rack. The pose of a cell is the composition of the frames written
//!   on the cells of its chain (the one rule of `verilog_placement::absolute_frames_of`), and a
//!   reach is a function of the difference of two poses, so a cable whose two ends both close in
//!   the term has one answer for every placement of the term: it is decided once per term
//!   (the context-free case). Frames above the term move both ends rigidly.
//! * An end that leaves the term through a port is located where its net closes: the far part is
//!   found by climbing the placement chain ([`crate::build::wiring::net_ends_from_stub`]). Its
//!   answer depends on the placement, so the placements of the term that holds such a cable are
//!   walked in depth-first order (cells in cell order), and only they.
//! * A failure names the first such cable in depth-first term order, with the absolute poses
//!   composed along its one chain.
//!
//! [`placed_rack_of`] is the located-rack lookup the physical-route fold of RT-ARCH-1025 shares.
use super::ids::LocalCell;
use super::parts::{bound_of, Bound};
use super::routes::{harness_unit, ModelSource};
use super::wiring::{
    net_ends_from_stub, net_ends_from_stub_closed, render_chain, terms_along, CableMap, Pinned,
    SegmentEnd, Segments, SegmentsOf, Structure, WireSource,
};
use super::BuildCx;
use crate::normalize::frame_of_value;
use crate::placement_frame::Frame;
use crate::verilog_placement::{absolute_frames_of, is_frame_property, rack_envelope_of, Placed};
use anyhow::Result;
use fabric_model::cable_reach::{minimum_reach_located, rack_region, CableReachError, Located};
use fabric_model::normalized::{Model, Table, TermKey};
use fabric_model::path_order::compare_paths;
use fabric_model::RackEnvelopeMm;
use fabric_verilog::constraints::{ConstraintObligation, Evaluated};
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, HashMap};

thread_local! {
    /// The placements the reach fold walked one by one on this thread (law 1: zero where the
    /// fold is closed in the run index).
    static WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The placements walked one by one by the reach fold on this thread so far.
pub fn walked_placements() -> u64 {
    WALKED.with(std::cell::Cell::get)
}

thread_local! {
    /// The terms the fold read placement by placement on this thread, with why and how many
    /// placements the term has (a report for the laws; nothing reads it back).
    static WALKED_TERMS: std::cell::RefCell<Vec<(String, u128, &'static str)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The terms walked on this thread: name, placements of the term, and the reason.
pub fn walked_terms() -> Vec<(String, u128, &'static str)> {
    WALKED_TERMS.with(|w| w.borrow().clone())
}

/// A placed and enveloped rack, as a cable end is located by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedRack {
    /// The rack's path below the root the chain was given from.
    pub path: String,
    /// The rack's `RT_POSITION_MM`, as exact nanometers.
    pub center_nm: [i64; 3],
    pub envelope: RackEnvelopeMm,
}

impl PlacedRack {
    pub fn located(&self) -> Result<Located> {
        rack_region(&self.path, self.envelope, self.center_nm).map_err(anyhow::Error::from)
    }
}

/// The frame clauses of a build: the `PlacementFrames` rows of every term, by relative key.
struct Frames {
    rows: HashMap<TermKey, BTreeMap<String, Frame>>,
}

impl Frames {
    fn of(model: &Model) -> Result<Self> {
        let mut rows: HashMap<TermKey, BTreeMap<String, Frame>> = HashMap::new();
        for (key, value) in &model.rows {
            if key.table == Table::PlacementFrames {
                rows.entry(key.term)
                    .or_default()
                    .insert(key.key.clone(), frame_of_value(value)?);
            }
        }
        Ok(Self { rows })
    }

    fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// The envelope of every term that is a rack with a complete one.
fn envelopes(cx: &BuildCx<'_>) -> Result<Vec<Option<RackEnvelopeMm>>> {
    let mut out = vec![None; cx.ids().len()];
    for term in cx.ids().keys() {
        let bound = cx.get::<Bound>(term)?;
        if let Some(bound) = bound_of(&bound) {
            out[term.0 as usize] = rack_envelope_of(cx.ids().name(term), bound)?;
        }
    }
    Ok(out)
}

/// The spelling of the cells `chain[from..=to]` from the term that holds `chain[from]`.
fn spelled(
    cx: &BuildCx<'_>,
    terms: &[TermKey],
    chain: &[LocalCell],
    from: usize,
    to: usize,
) -> String {
    (from..=to)
        .map(|k| cx.render_cell(terms[k], chain[k]))
        .collect::<Vec<_>>()
        .join("/")
}

/// The pose of every cell of `chain` (below `root`) that a frame clause targets, by the spelling of
/// the cell from `root`. A clause written by the term at position `i` of the chain has the
/// placement `chain[..i]` as its scope; one written by `root` has none (its value is absolute
/// there). The rule is `absolute_frames_of`'s.
fn poses_of(
    cx: &BuildCx<'_>,
    frames: &Frames,
    root: TermKey,
    chains: &[&[LocalCell]],
) -> Result<BTreeMap<String, Placed>> {
    let mut clauses: BTreeMap<String, (Frame, Option<String>)> = BTreeMap::new();
    for chain in chains {
        let terms = terms_along(cx, root, chain);
        for j in 0..chain.len() {
            for i in 0..=j {
                let Some(rows) = frames.rows.get(&terms[i]) else {
                    continue;
                };
                // The root keeps the path, any other term writes it below `REL`.
                let path = spelled(cx, &terms, chain, i, j);
                let key = if terms[i] == cx.root() {
                    path
                } else {
                    format!("{}/{path}", fabric_model::normalized::REL)
                };
                if let Some(frame) = rows.get(&key) {
                    let target = spelled(cx, &terms, chain, 0, j);
                    let scope = (i > 0).then(|| spelled(cx, &terms, chain, 0, i - 1));
                    clauses.insert(target, (*frame, scope));
                }
            }
        }
    }
    absolute_frames_of(
        clauses
            .iter()
            .map(|(target, (frame, scope))| (target.as_str(), *frame, scope.as_deref())),
    )
}

/// What the end of a cable face is, as the term holding the cable sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EndAt {
    /// The part is below the term and a rack below the term holds it: the chain from the term to
    /// the rack cell.
    Rack(Vec<LocalCell>),
    /// The part is below the term and no rack below the term holds it (the rack that holds the
    /// term, if any, does).
    NoRackBelow,
    /// The part is no device and no panel, or the end is open: no claim.
    Unlocated,
    /// The net leaves the term; the far part is known in the placement.
    Leaves,
}

/// The nearest rack cell on `chain` (from `root`): its index.
fn nearest_rack(cx: &BuildCx<'_>, root: TermKey, chain: &[LocalCell]) -> Result<Option<usize>> {
    let terms = terms_along(cx, root, chain);
    let mut found = None;
    for (k, term) in terms.iter().enumerate().skip(1) {
        if cx.kind(*term)? == Some(ComponentKind::Rack) {
            found = Some(k - 1);
        }
    }
    Ok(found)
}

/// Whether the part at the end of `chain` is one a cable end is located by: a device or a panel.
fn is_located_part(cx: &BuildCx<'_>, root: TermKey, chain: &[LocalCell]) -> Result<bool> {
    let terms = terms_along(cx, root, chain);
    Ok(cx
        .kind(*terms.last().expect("a part"))?
        .is_some_and(|kind| kind.is_device() || kind == ComponentKind::Panel))
}

/// The end of a cable face from the lane the face is read by, as the term sees it.
fn end_at(cx: &BuildCx<'_>, term: TermKey, end: &SegmentEnd) -> Result<EndAt> {
    let Some(part) = end.terminals.first() else {
        return Ok(if end.exits.is_empty() {
            EndAt::Unlocated
        } else {
            EndAt::Leaves
        });
    };
    if !is_located_part(cx, term, &part.chain)? {
        return Ok(EndAt::Unlocated);
    }
    Ok(match nearest_rack(cx, term, &part.chain)? {
        Some(rack) => EndAt::Rack(part.chain[..=rack].to_vec()),
        None => EndAt::NoRackBelow,
    })
}

/// The placed rack at the end of `chain` (cells from `root`), or `None` when the cell is no rack,
/// has no complete envelope or authors no `RT_POSITION_MM` of its own.
pub fn placed_rack_of(
    cx: &BuildCx<'_>,
    model: &Model,
    root: TermKey,
    chain: &[LocalCell],
) -> Result<Option<PlacedRack>> {
    let frames = Frames::of(model)?;
    let envelopes = envelopes(cx)?;
    placed_rack(cx, &frames, &envelopes, root, chain)
}

fn placed_rack(
    cx: &BuildCx<'_>,
    frames: &Frames,
    envelopes: &[Option<RackEnvelopeMm>],
    root: TermKey,
    chain: &[LocalCell],
) -> Result<Option<PlacedRack>> {
    let terms = terms_along(cx, root, chain);
    let Some(envelope) = *terms
        .last()
        .and_then(|t| envelopes.get(t.0 as usize))
        .unwrap_or(&None)
    else {
        return Ok(None);
    };
    let placed = poses_of(cx, frames, root, &[chain])?;
    let path = render_chain(cx, root, chain);
    let Some(placed) = placed.get(&path) else {
        return Ok(None);
    };
    if placed.orientation.is_some() {
        return Err(CableReachError::RackOrientation { rack: path }.into());
    }
    let position = crate::verilog_placement::position_of_mm(&placed.position_mm)?;
    let center_nm =
        fabric_model::cable_geometry::exact_position_nm(&position, "rack").map_err(|source| {
            CableReachError::RackPosition {
                rack: path.clone(),
                source,
            }
        })?;
    Ok(Some(PlacedRack {
        path,
        center_nm,
        envelope,
    }))
}

/// One cable cell the fold can decide: its path below the root it is read from, and the two ends.
struct Cable<'a> {
    cell: LocalCell,
    /// The stated stock; `None` when the type has none (no claim, but a cable all the same).
    stock: Option<fabric_model::Length>,
    /// The names of the two end connectors (`a`, `b` of the flat model).
    ends: [String; 2],
    lanes: [&'a SegmentEnd; 2],
}

/// The cables of a term the fold reads: plain two-ended cables with a stated stock.
fn cables_of<'a>(cx: &BuildCx<'_>, segments: &'a SegmentsOf) -> Result<Vec<Cable<'a>>> {
    let mut out = Vec::new();
    for segment in &segments.cables {
        let Some(map) = cx
            .get::<super::wiring::CableMap>(segment.cable)?
            .as_ref()
            .clone()
        else {
            continue;
        };
        let stock = map.length.flatten();
        if map.harness || segment.ends.len() != 2 {
            continue;
        }
        let (Some(a), Some(b)) = (
            segment.ends[0]
                .iter()
                .find(|e| !e.terminals.is_empty() || !e.exits.is_empty()),
            segment.ends[1]
                .iter()
                .find(|e| !e.terminals.is_empty() || !e.exits.is_empty()),
        ) else {
            continue;
        };
        out.push(Cable {
            cell: segment.cell,
            stock,
            ends: end_names(cx, segment.cable)?,
            lanes: [a, b],
        });
    }
    Ok(out)
}

/// The names the flat connectors carry for the two end faces of a cable type (`cable_ends`).
fn end_names(cx: &BuildCx<'_>, cable: TermKey) -> Result<[String; 2]> {
    let bound = cx.get::<Bound>(cable)?;
    let bound = bound_of(&bound).ok_or_else(|| anyhow::anyhow!("a cable has a specification"))?;
    let ends = crate::verilog_cable_rows::cable_ends("", &bound.specification)?;
    Ok([ends[0].0.to_owned(), ends[1].0.to_owned()])
}

/// A failed cable: where it is in depth-first order and its words.
struct Failure {
    /// The path of the cable, compared in natural path order (`fabric_model::path_order`).
    path: String,
    error: anyhow::Error,
}

/// R-2 on the term model: `Ok` when no cable is shorter than the straight line between its two
/// placed rack regions, else the flat words of the first such cable in depth-first order.
pub fn check(cx: &BuildCx<'_>, model: &Model, scoped: &Evaluated) -> Result<()> {
    let envelopes = envelopes(cx)?;
    if envelopes.iter().all(Option::is_none) {
        return Ok(());
    }
    let frames = Frames::of(model)?;
    if frames.is_empty() {
        return Ok(());
    }
    // A frame a term above `term` writes may address a cell below it (a script that names the
    // design's cells by path): such a term is read placement by placement, as a term whose cable
    // leaves it is.
    let above = framed_above(cx, &frames);
    let fold = Fold {
        cx,
        scoped: Some(scoped),
        frames,
        envelopes,
        placed: Default::default(),
    };
    let mut worst: Option<Failure> = None;
    let mut keep = |failure: Failure| {
        if worst
            .as_ref()
            .is_none_or(|w| compare_paths(&failure.path, &w.path).is_lt())
        {
            worst = Some(failure);
        }
    };
    let root = cx.root();
    let mut context_dependent: Vec<(TermKey, Vec<usize>)> = Vec::new();
    let has_assemblies = has_enveloped_assembly_reach(model);
    let has_face_geo = has_face_geometry_reach(model);
    let mut stocked_assemblies: Vec<(TermKey, Vec<(LocalCell, bool)>)> = Vec::new();
    for term in cx.ids().keys() {
        let segments = cx.get::<Segments>(term)?;
        let cables = cables_of(cx, &segments)?;
        if has_assemblies || has_face_geo {
            let mut assemblies = Vec::new();
            for segment in &segments.cables {
                if let Some(map) = cx.get::<CableMap>(segment.cable)?.as_ref().as_ref() {
                    if map.length.flatten().is_some()
                        && ((map.harness && has_assemblies) || (!map.harness && has_face_geo))
                    {
                        assemblies.push((segment.cell, map.harness));
                    }
                }
            }
            if !assemblies.is_empty() {
                stocked_assemblies.push((term, assemblies));
            }
        }
        let mut open: Vec<usize> = Vec::new();
        for (index, cable) in cables.iter().enumerate() {
            if cable.stock.is_none() {
                continue;
            }
            if above[term.0 as usize] {
                open.push(index);
                continue;
            }
            match fold.decide_in_term(term, cable)? {
                Decided::Pass => {}
                Decided::Fail(error) => {
                    // The first placement of the term in natural order, then the cell.
                    if let Some(mut first) = first_placement(cx, root, term) {
                        first.push(cable.cell);
                        let path = render_chain(cx, root, &first);
                        keep(Failure { path, error });
                    }
                }
                Decided::Context => open.push(index),
            }
        }
        if !open.is_empty() {
            context_dependent.push((term, open));
        }
    }
    let counts = super::paths::placements(cx);
    for (term, open) in context_dependent {
        WALKED_TERMS.with(|w| {
            w.borrow_mut().push((
                cx.ids().name(term).to_owned(),
                counts[term.0 as usize],
                if above[term.0 as usize] {
                    "a frame row above names a cell inside"
                } else {
                    "a cable end leaves the term"
                },
            ));
        });
        let segments = cx.get::<Segments>(term)?;
        let cables = cables_of(cx, &segments)?;
        fold.cover(term, &open, &cables, &above, &mut keep)?;
    }
    match worst {
        Some(failure) => Err(failure.error),
        None => fold.check_assemblies(model, &scoped.root, stocked_assemblies),
    }
}

enum Decided {
    Pass,
    Fail(anyhow::Error),
    /// An end leaves the term: decided by the walk over the placements.
    Context,
}

struct Fold<'a, 'b> {
    cx: &'a BuildCx<'b>,
    scoped: Option<&'a Evaluated>,
    frames: Frames,
    envelopes: Vec<Option<RackEnvelopeMm>>,
    /// The placed racks looked up by their chain from the design root: many cables meet one rack.
    placed: std::cell::RefCell<HashMap<(TermKey, Vec<LocalCell>), Option<PlacedRack>>>,
}

impl Fold<'_, '_> {
    /// Stock reach uses the actual installed strand endpoints. Even identical wiring terms can
    /// meet different rack geometry, so use each placing chain that holds a stocked harness.
    fn check_assemblies(
        &self,
        model: &Model,
        constraints: &fabric_verilog::constraints::ConstraintSet,
        holders: Vec<(TermKey, Vec<(LocalCell, bool)>)>,
    ) -> Result<()> {
        if holders.is_empty() {
            return Ok(());
        }
        let cx = self.cx;
        let root = cx.root();
        let source = ModelSource::new(model, cx);
        let mut first: Option<Failure> = None;
        for (term, cells) in holders {
            let reach = reaches(cx, term);
            self.each_placement(root, term, &reach, &mut Vec::new(), &mut |parent| {
                let mut chain = parent.to_vec();
                for &(cell, is_harness) in &cells {
                    chain.push(cell);
                    let path = render_chain(cx, root, &chain);
                    // Assembly rows are emitted in lexical component order by the source oracle.
                    if first.as_ref().is_none_or(|found| path < found.path) {
                        if let Err(error) =
                            check_assembly(cx, model, constraints, &source, &chain, is_harness)
                        {
                            first = Some(Failure { path, error });
                        }
                    }
                    chain.pop();
                }
                Ok(())
            })?;
        }
        first.map_or(Ok(()), |failure| Err(failure.error))
    }

    /// [`placed_rack`] from the design root, remembered by chain.
    fn placed_abs(&self, chain: &[LocalCell]) -> Result<Option<PlacedRack>> {
        self.placed_at(self.cx.root(), chain)
    }

    /// [`placed_rack`] below `root`, remembered by the pair.
    fn placed_at(&self, root: TermKey, chain: &[LocalCell]) -> Result<Option<PlacedRack>> {
        let key = (root, chain.to_vec());
        if let Some(done) = self.placed.borrow().get(&key) {
            return Ok(done.clone());
        }
        let found = placed_rack(self.cx, &self.frames, &self.envelopes, root, chain)?;
        self.placed.borrow_mut().insert(key, found.clone());
        Ok(found)
    }

    /// A cable whose two ends close in the term, decided once for every placement of the term.
    fn decide_in_term(&self, term: TermKey, cable: &Cable<'_>) -> Result<Decided> {
        if cable.stock.is_none() {
            return Ok(Decided::Pass);
        }
        let a = end_at(self.cx, term, cable.lanes[0])?;
        let b = end_at(self.cx, term, cable.lanes[1])?;
        match (&a, &b) {
            (EndAt::Leaves, _) | (_, EndAt::Leaves) => Ok(Decided::Context),
            (EndAt::Rack(ra), EndAt::Rack(rb)) => {
                if ra == rb {
                    return Ok(Decided::Pass);
                }
                let (Some(pa), Some(pb)) = (
                    placed_rack(self.cx, &self.frames, &self.envelopes, term, ra)?,
                    placed_rack(self.cx, &self.frames, &self.envelopes, term, rb)?,
                ) else {
                    return Ok(Decided::Pass);
                };
                self.judge_in_term(term, cable, ra, rb, &pa, &pb)
            }
            _ => Ok(Decided::Pass),
        }
    }

    /// The reach of two located racks below `term` against the stock; on a failure the words are
    /// those of the first placement of `term` in depth-first order.
    fn judge_in_term(
        &self,
        term: TermKey,
        cable: &Cable<'_>,
        ra: &[LocalCell],
        rb: &[LocalCell],
        pa: &PlacedRack,
        pb: &PlacedRack,
    ) -> Result<Decided> {
        let reach = minimum_reach_located(pa.located()?, pb.located()?);
        if reach.minimum_reach() <= cable.stock.expect("a decided cable has a stock") {
            return Ok(Decided::Pass);
        }
        let Some(at) = first_placement(self.cx, self.cx.root(), term) else {
            return Ok(Decided::Pass);
        };
        let (mut ca, mut cb) = (at.clone(), at.clone());
        ca.extend_from_slice(ra);
        cb.extend_from_slice(rb);
        let mut cable_chain = at;
        cable_chain.push(cable.cell);
        Ok(Decided::Fail(self.words(
            &cable_chain,
            cable,
            (&ca, &cb),
        )?))
    }

    /// The flat words of a cable that is too short, from the chains (from the root) of the cable
    /// cell and of the two racks; the poses are composed along those chains.
    fn words(
        &self,
        cable_chain: &[LocalCell],
        cable: &Cable<'_>,
        racks: (&[LocalCell], &[LocalCell]),
    ) -> Result<anyhow::Error> {
        let root = self.cx.root();
        let pa = self
            .placed_abs(racks.0)?
            .ok_or_else(|| anyhow::anyhow!("a located rack has a position"))?;
        let pb = self
            .placed_abs(racks.1)?
            .ok_or_else(|| anyhow::anyhow!("a located rack has a position"))?;
        let reach = minimum_reach_located(pa.located()?, pb.located()?);
        let path = render_chain(self.cx, root, cable_chain);
        let connector = |end: usize| {
            format!(
                "{path}/{}",
                fabric_verilog::identity::escape(&cable.ends[end])
            )
        };
        let message = crate::verilog_fixed_routes::reach_message(
            &path,
            cable.stock.expect("a failed cable has a stock"),
            reach.span(),
            &crate::verilog_fixed_routes::describe_rack_end(
                &format!("connector {}", connector(0)),
                &pa.path,
                pa.center_nm,
                pa.envelope,
            ),
            &crate::verilog_fixed_routes::describe_rack_end(
                &format!("connector {}", connector(1)),
                &pb.path,
                pb.center_nm,
                pb.envelope,
            ),
        );
        let rejection = crate::verilog_constraints::ConstraintRejection::new(message);
        Ok(match self.scoped {
            Some(scoped) => {
                let clauses = self.clauses_behind(scoped, &[racks.0, racks.1]);
                rejection.with_obligations(&clauses, &scoped.root).into()
            }
            None => rejection.into(),
        })
    }

    /// The frame clauses that position the racks at the ends of `chains` (from the root): those
    /// that target a rack cell or a cell above it, in source order.
    fn clauses_behind(
        &self,
        scoped: &Evaluated,
        chains: &[&[LocalCell]],
    ) -> Vec<ConstraintObligation> {
        let cx = self.cx;
        let root = cx.root();
        let mut out: Vec<ConstraintObligation> = Vec::new();
        for chain in chains {
            let terms = terms_along(cx, root, chain);
            for j in 0..chain.len() {
                let absolute = spelled(cx, &terms, chain, 0, j);
                out.extend(
                    scoped
                        .root
                        .obligations
                        .iter()
                        .filter(|o| is_frame_property(o.property) && o.target == absolute)
                        .cloned(),
                );
                for i in 0..=j {
                    let key = spelled(cx, &terms, chain, i, j);
                    out.extend(
                        scoped
                            .scoped
                            .iter()
                            .filter(|s| {
                                s.term == terms[i].0
                                    && is_frame_property(s.obligation.property)
                                    && s.obligation.target.name() == Some(key.as_str())
                            })
                            .filter_map(|s| s.obligation.as_obligation().ok()),
                    );
                }
            }
        }
        out.dedup();
        out
    }

    /// The reach of the cables of `t` that an end leaving the term, or a frame written above it,
    /// leaves open: decided at the lowest term that holds the whole question (RT-ARCH-1021). A
    /// candidate evaluation term `x` (first `t` itself, then its parents, upward) holds it when no
    /// frame row written above `x` names a cell inside it and every net of the cables closes
    /// inside `x`. The placements of `t` below one placement of `x` are the cell chains from `x`
    /// (the suffixes); they are the same under every placement of `x`, so they are walked once, in
    /// natural path order, and the first failing one is named under the first placement of `x`.
    fn cover(
        &self,
        t: TermKey,
        cables: &[usize],
        all: &[Cable<'_>],
        above: &[bool],
        keep: &mut impl FnMut(Failure),
    ) -> Result<()> {
        let cx = self.cx;
        let mut parents: HashMap<TermKey, Vec<(TermKey, Vec<LocalCell>)>> = HashMap::new();
        for p in cx.ids().keys() {
            for index in 0..cx.ids().block(p).cells.len() {
                let cell = LocalCell(index as u32);
                let child = cx.ids().child(p, cell);
                let list = parents.entry(child).or_default();
                match list.iter_mut().find(|(q, _)| *q == p) {
                    Some((_, cells)) => cells.push(cell),
                    None => list.push((p, vec![cell])),
                }
            }
        }
        let mut order: Vec<usize> = cables.to_vec();
        order.sort_by(|a, b| {
            compare_paths(
                &cx.ids().paths(t).render(all[*a].cell),
                &cx.ids().paths(t).render(all[*b].cell),
            )
        });
        self.climb(t, vec![Vec::new()], &order, all, above, &parents, keep)
    }

    #[allow(clippy::too_many_arguments)]
    fn climb_from(
        &self,
        x: TermKey,
        mut suffixes: Vec<Vec<LocalCell>>,
        order: &[usize],
        all: &[Cable<'_>],
        above: &[bool],
        parents: &HashMap<TermKey, Vec<(TermKey, Vec<LocalCell>)>>,
        keep: &mut impl FnMut(Failure),
    ) -> Result<()> {
        let cx = self.cx;
        if !above[x.0 as usize] {
            suffixes
                .sort_by(|a, b| compare_paths(&render_chain(cx, x, a), &render_chain(cx, x, b)));
            let mut first: Option<(Vec<LocalCell>, usize, [Vec<LocalCell>; 2])> = None;
            let mut open = false;
            'all: for s in &suffixes {
                WALKED.with(|w| w.set(w.get() + 1));
                for index in order {
                    match self.decide_at(x, s, &all[*index])? {
                        At::Pass => {}
                        At::Exits => {
                            open = true;
                            break 'all;
                        }
                        At::Fail(ra, rb) => {
                            if first.is_none() {
                                first = Some((s.clone(), *index, [ra, rb]));
                            }
                        }
                    }
                }
            }
            if !open {
                if let Some((s, index, [ra, rb])) = first {
                    if let Some(under) = first_placement(cx, cx.root(), x) {
                        let join = |rest: &[LocalCell]| -> Vec<LocalCell> {
                            under.iter().chain(rest).copied().collect()
                        };
                        let cable = &all[index];
                        let mut at = join(&s);
                        at.push(cable.cell);
                        let path = render_chain(cx, cx.root(), &at);
                        let error = self.words(&at, cable, (&join(&ra), &join(&rb)))?;
                        keep(Failure { path, error });
                    }
                }
                return Ok(());
            }
        }
        // Not decided at `x`: the same chains, one level up.
        for (p, cells) in parents.get(&x).into_iter().flatten() {
            let mut up: Vec<Vec<LocalCell>> = Vec::with_capacity(cells.len() * suffixes.len());
            for cell in cells {
                for s in &suffixes {
                    let mut chain = vec![*cell];
                    chain.extend_from_slice(s);
                    up.push(chain);
                }
            }
            self.climb_from(*p, up, order, all, above, parents, keep)?;
        }
        Ok(())
    }

    fn climb(
        &self,
        t: TermKey,
        suffixes: Vec<Vec<LocalCell>>,
        order: &[usize],
        all: &[Cable<'_>],
        above: &[bool],
        parents: &HashMap<TermKey, Vec<(TermKey, Vec<LocalCell>)>>,
        keep: &mut impl FnMut(Failure),
    ) -> Result<()> {
        self.climb_from(t, suffixes, order, all, above, parents, keep)
    }

    /// One cable of one placement below `x` (`chain` leads from `x` to the term holding the
    /// cable): `Exits` when an end's net still leaves `x`, `Fail` with the racks of the two ends
    /// (chains from `x`) when the stock is shorter than their reach, else `Pass`.
    fn decide_at(&self, x: TermKey, chain: &[LocalCell], cable: &Cable<'_>) -> Result<At> {
        let cx = self.cx;
        let Some(stock) = cable.stock else {
            return Ok(At::Pass);
        };
        let mut racks: Vec<Option<Vec<LocalCell>>> = Vec::new();
        for lane in cable.lanes {
            let part: Option<Pinned> = match lane.terminals.first() {
                Some(part) => {
                    let mut full = chain.to_vec();
                    full.extend_from_slice(&part.chain);
                    Some(Pinned {
                        chain: full,
                        pin: part.pin,
                    })
                }
                None => {
                    let Some((port, bit)) = lane.exits.first() else {
                        racks.push(None);
                        continue;
                    };
                    let mut at = chain.to_vec();
                    at.push(cable.cell);
                    match net_ends_from_stub_closed(cx, x, &at, port, *bit)? {
                        None => None,
                        Some((_, true)) => return Ok(At::Exits),
                        Some((ends, false)) => ends
                            .into_iter()
                            .filter(|e| e.leaf.chain != at && super::wiring::is_end(e.kind))
                            .find_map(|e| e.outer),
                    }
                }
            };
            let Some(part) = part else {
                racks.push(None);
                continue;
            };
            if !is_located_part(cx, x, &part.chain)? {
                racks.push(None);
                continue;
            }
            racks.push(nearest_rack(cx, x, &part.chain)?.map(|k| part.chain[..=k].to_vec()));
        }
        let (Some(ra), Some(rb)) = (racks[0].clone(), racks[1].clone()) else {
            return Ok(At::Pass);
        };
        if ra == rb {
            return Ok(At::Pass);
        }
        let (Some(pa), Some(pb)) = (self.placed_at(x, &ra)?, self.placed_at(x, &rb)?) else {
            return Ok(At::Pass);
        };
        let reach = minimum_reach_located(pa.located()?, pb.located()?);
        if reach.minimum_reach() <= stock {
            return Ok(At::Pass);
        }
        Ok(At::Fail(ra, rb))
    }

    /// The rack cell (a chain from the root) that holds the part each end of the cable meets, in
    /// the placement whose cells from the root are `chain`; `None` when the end meets no device or
    /// panel, or no rack holds the part.
    fn rack_chains(
        &self,
        chain: &[LocalCell],
        cable: &Cable<'_>,
    ) -> Result<[Option<Vec<LocalCell>>; 2]> {
        let cx = self.cx;
        let root = cx.root();
        let mut racks: Vec<Option<Vec<LocalCell>>> = Vec::new();
        for lane in cable.lanes {
            let part: Option<Pinned> = match lane.terminals.first() {
                Some(part) => {
                    let mut full = chain.to_vec();
                    full.extend_from_slice(&part.chain);
                    Some(Pinned {
                        chain: full,
                        pin: part.pin,
                    })
                }
                None => {
                    let Some((port, bit)) = lane.exits.first() else {
                        racks.push(None);
                        continue;
                    };
                    let mut at = chain.to_vec();
                    at.push(cable.cell);
                    let ends = net_ends_from_stub(cx, root, &at, port, *bit)?;
                    ends.and_then(|ends| {
                        ends.into_iter()
                            .filter(|e| e.leaf.chain != at && super::wiring::is_end(e.kind))
                            .find_map(|e| e.outer)
                    })
                }
            };
            let Some(part) = part else {
                racks.push(None);
                continue;
            };
            if !is_located_part(cx, root, &part.chain)? {
                racks.push(None);
                continue;
            }
            racks.push(nearest_rack(cx, root, &part.chain)?.map(|k| part.chain[..=k].to_vec()));
        }
        Ok([racks[0].clone(), racks[1].clone()])
    }
}

fn check_assembly(
    cx: &BuildCx<'_>,
    model: &Model,
    constraints: &fabric_verilog::constraints::ConstraintSet,
    source: &ModelSource<'_>,
    chain: &[LocalCell],
    is_harness: bool,
) -> Result<()> {
    use super::fixed_routes_terms::{bound_geometry, with_geometry_clauses};

    let path = render_chain(cx, cx.root(), chain);
    let routes = if is_harness {
        let mut unit = harness_unit(source, chain)?;
        unit.routes
            .cable_assemblies
            .retain(|assembly| assembly.id == path);
        anyhow::ensure!(
            unit.routes.cable_assemblies.len() == 1,
            "no unique assembly for cable {path}"
        );
        unit.routes.connectors.clear();
        unit.routes
    } else {
        let mut routes = super::routes::expand_cable_routes(model, cx, &[chain.to_vec()])?;
        let prefix = format!("{path}/");
        routes
            .connectors
            .retain(|connector| connector.id.to_string().starts_with(&prefix));
        if routes.connectors.len() != 2 {
            return Ok(());
        }
        routes.cable_assemblies.clear();
        routes
    };
    let (Some(geometry), clauses) = bound_geometry(cx, model, &routes)? else {
        return Ok(());
    };
    let constraints = with_geometry_clauses(constraints, clauses)?;
    let mut assembly = fabric_model::FabricDef::new("assembly reach");
    if is_harness {
        assembly.cable_assemblies = routes.cable_assemblies;
    } else {
        assembly.connectors = routes.connectors;
    }
    if let Some(fact) = model.root_facts.get(super::fixed_routes_terms::STORED_FACT) {
        super::fixed_routes_terms::apply_stored(&mut assembly, model, fact)?;
    }
    crate::verilog_fixed_routes::straight_line_reach(
        &constraints,
        &assembly,
        &HashMap::new(),
        &geometry,
    )
}

/// What one cable of one placement below the evaluation term says.
enum At {
    Pass,
    /// An end's net still leaves the evaluation term: decide one level up.
    Exits,
    /// The stock is shorter than the reach of the racks (chains from the evaluation term).
    Fail(Vec<LocalCell>, Vec<LocalCell>),
}

/// The cells from `from` to the cell a frame row's key names, or `None` when the key names no cell
/// (the key is spelled as a cell path below `from`, one cell name or several).
fn resolve_key(cx: &BuildCx<'_>, from: TermKey, key: &str) -> Option<Vec<(TermKey, LocalCell)>> {
    let key = key
        .strip_prefix(fabric_model::normalized::REL)
        .map_or(key, |rest| rest.strip_prefix('/').unwrap_or(rest));
    let mut at = from;
    let mut rest = key;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let paths = cx.ids().paths(at);
        let len = cx.ids().block(at).cells.len();
        let find = |name: &str| (0..len).find(|i| paths.render(LocalCell(*i as u32)) == name);
        let (cell, used) = match find(rest) {
            Some(i) => (LocalCell(i as u32), rest.len()),
            None => rest.rmatch_indices('/').find_map(|(slash, _)| {
                find(&rest[..slash]).map(|i| (LocalCell(i as u32), slash))
            })?,
        };
        out.push((at, cell));
        at = cx.ids().child(at, cell);
        rest = rest[used..].strip_prefix('/').unwrap_or(&rest[used..]);
    }
    Some(out)
}

/// Per term: whether a frame row written by a term above it names a cell inside it (a row whose
/// key passes through the term's placement). Such a row addresses cells of the term, so the poses
/// of the term's racks are not a function of the term alone. A row naming a cell of the writer
/// itself, or the cell of the term, addresses nothing inside.
fn framed_above(cx: &BuildCx<'_>, frames: &Frames) -> Vec<bool> {
    let mut out = vec![false; cx.ids().len()];
    for (writer, rows) in &frames.rows {
        for key in rows.keys() {
            let Some(chain) = resolve_key(cx, *writer, key) else {
                // A key that is no cell path: unknown, so every term below the writer.
                let mut stack: Vec<TermKey> = (0..cx.ids().block(*writer).cells.len())
                    .map(|i| cx.ids().child(*writer, LocalCell(i as u32)))
                    .collect();
                while let Some(term) = stack.pop() {
                    if !std::mem::replace(&mut out[term.0 as usize], true) {
                        for i in 0..cx.ids().block(term).cells.len() {
                            stack.push(cx.ids().child(term, LocalCell(i as u32)));
                        }
                    }
                }
                continue;
            };
            // The cells after the first live in the terms the key passes through.
            for (term, _) in chain.iter().skip(1) {
                out[term.0 as usize] = true;
            }
        }
    }
    out
}

/// Whether each term is `target` or holds it somewhere below.
fn reaches(cx: &BuildCx<'_>, target: TermKey) -> Vec<bool> {
    fn visit(cx: &BuildCx<'_>, term: TermKey, target: TermKey, memo: &mut [Option<bool>]) -> bool {
        if let Some(done) = memo[term.0 as usize] {
            return done;
        }
        let mut any = term == target;
        for index in 0..cx.ids().block(term).cells.len() {
            let child = cx.ids().child(term, LocalCell(index as u32));
            any |= visit(cx, child, target, memo);
        }
        memo[term.0 as usize] = Some(any);
        any
    }
    let mut memo = vec![None; cx.ids().len()];
    for term in cx.ids().keys() {
        visit(cx, term, target, &mut memo);
    }
    memo.into_iter().map(|m| m.unwrap_or(false)).collect()
}

/// The cells of a term in natural order of their names (`fabric_model::path_order`).
fn natural_cells(cx: &BuildCx<'_>, term: TermKey) -> Vec<LocalCell> {
    let paths = cx.ids().paths(term);
    let mut cells: Vec<(String, LocalCell)> = (0..cx.ids().block(term).cells.len())
        .map(|i| (paths.render(LocalCell(i as u32)), LocalCell(i as u32)))
        .collect();
    cells.sort_by(|a, b| compare_paths(&a.0, &b.0));
    cells.into_iter().map(|(_, cell)| cell).collect()
}

/// The first placement of `target` in natural path order: the cells from the root. `None` when no
/// placement leads to it.
fn first_placement(cx: &BuildCx<'_>, root: TermKey, target: TermKey) -> Option<Vec<LocalCell>> {
    let reach = reaches(cx, target);
    let mut chain = Vec::new();
    let mut at = root;
    if !reach[at.0 as usize] {
        return None;
    }
    while at != target {
        let next = natural_cells(cx, at)
            .into_iter()
            .find(|cell| reach[cx.ids().child(at, *cell).0 as usize])?;
        chain.push(next);
        at = cx.ids().child(at, next);
    }
    Some(chain)
}

/// The located-rack form of `verify.CableLengthFeasibility` (RT-ARCH-1021): every plain cable of
/// the design assessed by what its two ends know. No end is an exact point on this track, so a
/// cable is *bounded* (a stock, both ends in placed and enveloped racks, a minimum reach within
/// the stock), *under reach* (the hard failure R-2 raises first), or unassessed for an unknown
/// stock and/or an end no placed rack locates. The counts and the first cable by mate key are the
/// flat ones; the first example's words are made by `fabric-verify` from the data here.
///
/// The row assesses only designs within its diagnostic budget (`budget` cables); over it `None`
/// says so and the row's words are the over-budget ones, which read counts alone.
pub fn tally(
    cx: &BuildCx<'_>,
    model: &Model,
    budget: u128,
) -> Result<Option<fabric_analysis::check_summary::LocatedReach>> {
    let placed = super::paths::placements(cx);
    let mut holders: Vec<TermKey> = Vec::new();
    let mut total = 0u128;
    for term in cx.ids().keys() {
        let segments = cx.get::<Segments>(term)?;
        let cables = cables_of(cx, &segments)?;
        if !cables.is_empty() {
            total += placed[term.0 as usize] * cables.len() as u128;
            holders.push(term);
        }
    }
    if total > budget {
        return Ok(None);
    }
    let envelopes = envelopes(cx)?;
    let frames = Frames::of(model)?;
    let fold = Fold {
        cx,
        scoped: None,
        frames,
        envelopes,
        placed: Default::default(),
    };
    let root = cx.root();
    let mut out = fabric_analysis::check_summary::LocatedReach {
        any_located: false,
        bounded: 0,
        under_reach: 0,
        unknown_stock: 0,
        unknown_geometry: 0,
        first: None,
    };
    for term in holders {
        let segments = cx.get::<Segments>(term)?;
        let cables = cables_of(cx, &segments)?;
        let reach_map = reaches(cx, term);
        let mut chain: Vec<LocalCell> = Vec::new();
        fold.each_placement(root, term, &reach_map, &mut chain, &mut |chain| {
            for cable in &cables {
                fold.tally_one(chain, cable, &mut out)?;
            }
            Ok(())
        })?;
    }
    Ok(Some(out))
}

impl Fold<'_, '_> {
    /// Call `f` with the cells from the root of each placement of `target`, in depth-first order.
    fn each_placement(
        &self,
        at: TermKey,
        target: TermKey,
        reaches: &[bool],
        chain: &mut Vec<LocalCell>,
        f: &mut dyn FnMut(&[LocalCell]) -> Result<()>,
    ) -> Result<()> {
        if at == target {
            return f(chain);
        }
        for index in 0..self.cx.ids().block(at).cells.len() {
            let cell = LocalCell(index as u32);
            let child = self.cx.ids().child(at, cell);
            if !reaches[child.0 as usize] {
                continue;
            }
            chain.push(cell);
            self.each_placement(child, target, reaches, chain, f)?;
            chain.pop();
        }
        Ok(())
    }

    /// One cable of one placement: classify it and keep the least cable by mate key.
    fn tally_one(
        &self,
        chain: &[LocalCell],
        cable: &Cable<'_>,
        out: &mut fabric_analysis::check_summary::LocatedReach,
    ) -> Result<()> {
        let cx = self.cx;
        let root = cx.root();
        let racks = self.rack_chains(chain, cable)?;
        let mut ends: [Option<PlacedRack>; 2] = [None, None];
        for (slot, rack) in ends.iter_mut().zip(&racks) {
            if let Some(rack) = rack {
                *slot = self.placed_abs(rack)?;
            }
        }
        out.any_located |= ends.iter().any(Option::is_some);
        let reach = match (&ends[0], &ends[1]) {
            (Some(a), Some(b)) => Some(minimum_reach_located(a.located()?, b.located()?)),
            _ => None,
        };
        match (cable.stock, reach) {
            (Some(stock), Some(reach)) if reach.minimum_reach() > stock => out.under_reach += 1,
            (Some(_), Some(_)) => out.bounded += 1,
            (stock, reach) => {
                if stock.is_none() {
                    out.unknown_stock += 1;
                }
                if reach.is_none() {
                    out.unknown_geometry += 1;
                }
            }
        }
        let mut cable_chain = chain.to_vec();
        cable_chain.push(cable.cell);
        let label = render_chain(cx, root, &cable_chain);
        if out
            .first
            .as_ref()
            .is_none_or(|first| compare_paths(&label, &first.label).is_lt())
        {
            let why = ends.iter().position(Option::is_none).map(|end| {
                format!(
                    "connector {label}/{} could not be located: no authored position or placed rack envelope",
                    fabric_verilog::identity::escape(&cable.ends[end])
                )
            });
            out.first = Some(fabric_analysis::check_summary::ReachExample {
                label,
                stock_nm: cable.stock.map(|l| l.nm() as i64),
                minimum_reach_nm: reach.map(|r| r.span().nm() as u64),
                why,
            });
        }
        Ok(())
    }
}

/// Whether any term of the design is a rack with a complete envelope: R-2 reads nothing else.
pub fn applies(cx: &BuildCx<'_>) -> Result<bool> {
    Ok(envelopes(cx)?.iter().any(Option::is_some))
}

/// The detached reach proof needs assembly routes as well as the installed rack geometry.
pub fn has_enveloped_assembly_reach(model: &Model) -> bool {
    model.present.contains(&Table::PlacementFrames)
        && model
            .rows
            .iter()
            .any(|(key, row)| key.table == Table::Racks && !row["envelope_mm"].is_null())
        && model
            .rows
            .iter()
            .any(|(key, row)| key.table == Table::CableTypes && !row["harness"].is_null())
}

pub fn has_face_geometry_reach(model: &Model) -> bool {
    model.present.contains(&Table::PlacementFrames)
        && (model.present.contains(&Table::RackFaceGeometry)
            || model.present.contains(&Table::PortFaces))
        && model
            .rows
            .iter()
            .any(|(key, row)| key.table == Table::Racks && !row["envelope_mm"].is_null())
}
