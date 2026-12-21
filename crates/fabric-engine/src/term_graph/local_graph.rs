//! The adapter from the stored term graph to the connectivity engine's [`LocalGraph`]
//! (RT-ARCH-1023, shared by B4 `analyze` and B5 `simulate`).
//!
//! The input is [`TermRows`]: what the stored tables say about one term, in the shapes this
//! module reads (`tg_vertex`, the forwarding rows of `tg_edge`, the cells, `tg_chain` and
//! `tg_domain`, proposed to the writer of the tables in the same words as the row types below).
//!
//! The graph the analyses run on is the flat graph: device ports and crossbars are vertices, a
//! closed link is one edge between two device ports. A closed link belongs to the term it closes
//! in and names its two terminals below that term as `(cell path, pin)`. The adapter gives each
//! term:
//!
//! - its own vertices, the vertices of its part type (a device term);
//! - one proxy vertex for each terminal below it that a chain or a domain row of the term names
//!   (per cell, never per placement of the term); a proxy stands for the terminal and is joined
//!   to it by the wires of the cell chain;
//! - `ports`: the terminals below it that the rows above it name, as `(cell path, pin)` keys in
//!   sorted order; the demand is the union over every parent, so a cell that no row names leaves
//!   the port unwired (`None`);
//! - one edge per forwarding row (id = its index) and one per chain row (id after the forwarding
//!   edges, with the link key in [`LocalGraphs::unit_of`]: a unit spans terms and is failed as a
//!   whole);
//! - weights: a crossbar that switches weighs `KIND_SWITCH`, a domain row weighs its member
//!   terminal with its kind and domain.
//!
//! Wires are compressed into runs over consecutive cells of one child term by arithmetic
//! progression of the proxy vertex, so a hall of identical racks wired in order is one run. The
//! work and the size follow the term's own cells and rows, never the placements of the term.
mod pendant;

use super::connectivity::{
    Domain, EdgeRun, Engine, Kind, LocalGraph, Placement, RankedEdgeRun, Summary, TermId, UnitKey,
    WeightRun, Wire, WireRun, KIND_VERTEX,
};
use super::{runs, PackedRow, TermGraphs, Val};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::affine::AffN;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

mod boundary_demand;
mod degree_incidence;

mod decode;
use boundary_demand::BoundaryDemand;
#[cfg(test)]
use decode::packet_and_internal_components_are_disjoint;
pub use decode::{
    has_declared_directions, require_domains, require_no_connector_panels, rows_for_physical_cuts,
    rows_from_graph, rows_from_graph_with_variants, rows_from_model, rows_with_logical_cut_names,
    rows_with_logical_incidence, separated_saved_nvlink, separated_saved_packet_incidence,
    stored_domain_rows, SWITCHING,
};
use decode::{model_rows_with_chains, ordinary_chain, BorrowedChainRows, LogicalIncidence};
pub(crate) use decode::{packet_components_avoid_terms, separated_nvlink};
pub(super) use decode::{physical_term_structure, rows_for_nic_coverage, step_named};
#[cfg(test)]
use tests::DEGREE_ROW_FOLDS;

pub const KIND_ENDPOINT: Kind = 0;
pub const KIND_SOURCE: Kind = 1;
pub const KIND_SWITCH: Kind = 2;

/// A terminal below a term: the cell indices down to a part (`path`, empty for the term's own
/// part) and its pin.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct End {
    pub path: Vec<u32>,
    pub pin: u32,
}

/// A boundary address names either an authored pin or a physical vertex by its
/// own index. NVLink envelope forwarding targets a child chip's crossbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BoundarySlot {
    Pin(u32),
    Vertex(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct BoundaryPort {
    pub path: Vec<u32>,
    pub slot: BoundarySlot,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum SlotKind {
    #[default]
    Pin,
    Vertex,
}

impl BoundarySlot {
    fn kind(self) -> SlotKind {
        match self {
            Self::Pin(_) => SlotKind::Pin,
            Self::Vertex(_) => SlotKind::Vertex,
        }
    }

    fn index(self) -> u32 {
        match self {
            Self::Pin(index) | Self::Vertex(index) => index,
        }
    }
}

impl SlotKind {
    fn at(self, index: u32) -> BoundarySlot {
        match self {
            Self::Pin => BoundarySlot::Pin(index),
            Self::Vertex => BoundarySlot::Vertex(index),
        }
    }
}

/// The physical graph kind of a stored own vertex before domain membership is applied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PhysicalKind {
    #[default]
    Port,
    Crossbar,
    Net,
    Terminal,
}

/// A row of `tg_vertex`: an own vertex of a device term. `pin` is `Some` for a port vertex.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VertexRow {
    pub idx: u32,
    pub physical_kind: PhysicalKind,
    pub pin: Option<u32>,
    pub pin_name: Option<String>,
    pub tier: Option<TierRole>,
    pub class: VClass,
    pub node: PortNode,
    /// A crossbar of a switch: weighs `KIND_SWITCH`.
    pub switching: bool,
}

/// One end of a [`ChainRun`]: the cell path `path + pstep * i + pouter * j` (one number per
/// component) and the pin `pin + vstep * i + vouter * j`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunEnd {
    pub path: Vec<i64>,
    pub pstep: Vec<i64>,
    pub pouter: Vec<i64>,
    pub pin: i64,
    pub vstep: i64,
    pub vouter: i64,
}

/// A stored `tg_chain` row: link `(i, j)` for `i < n`, `j < outer` has the unit key
/// `link + l_step * i + l_outer * j`, the lane `lane + ln_step * i + ln_outer * j` and the ends
/// moved the same way.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChainRun {
    pub n: i64,
    pub outer: i64,
    pub link: i64,
    pub l_step: i64,
    pub l_outer: i64,
    pub lane: i64,
    pub ln_step: i64,
    pub ln_outer: i64,
    pub a: RunEnd,
    pub b: RunEnd,
}

impl ChainRun {
    /// The explicit links of the run, `i` inner.
    pub fn expand(&self) -> Vec<ChainRow> {
        let moved = |e: &RunEnd, i: i64, j: i64| End {
            path: e
                .path
                .iter()
                .enumerate()
                .map(|(k, c)| {
                    (c + e.pstep.get(k).copied().unwrap_or(0) * i
                        + e.pouter.get(k).copied().unwrap_or(0) * j) as u32
                })
                .collect(),
            pin: (e.pin + e.vstep * i + e.vouter * j) as u32,
        };
        let mut out = Vec::with_capacity((self.n * self.outer) as usize);
        for j in 0..self.outer {
            for i in 0..self.n {
                out.push(ChainRow {
                    link: (self.link + self.l_step * i + self.l_outer * j) as u64,
                    lane: (self.lane + self.ln_step * i + self.ln_outer * j) as u32,
                    a: moved(&self.a, i, j),
                    b: moved(&self.b, i, j),
                    attrs: EdgeAttrs::default(),
                });
            }
        }
        out
    }
}

/// A closed chain whose endpoint geometry has more than two independent axes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedChain {
    pub(super) dim: Vec<u64>,
    pub(super) link: AffN,
    pub(super) lane: AffN,
    /// Path components followed by the pin number.
    pub(super) ends: [Vec<AffN>; 2],
}

impl RankedChain {
    pub(crate) fn count(&self) -> Option<u64> {
        if self.dim.is_empty() || self.dim.contains(&0) {
            return None;
        }
        self.dim.iter().try_fold(1u64, |acc, &n| acc.checked_mul(n))
    }

    pub(crate) fn visit_lanes(
        &self,
        mut visit: impl FnMut(u64, u32, &[u32], u32, &[u32], u32) -> Option<()>,
    ) -> Option<()> {
        let total = self.count()?;
        let [ea, eb] = &self.ends;
        let (pin_a_col, path_a_cols) = ea.split_last()?;
        let (pin_b_col, path_b_cols) = eb.split_last()?;
        let mut coords = vec![0u64; self.dim.len()];
        let mut path_a = vec![0u32; path_a_cols.len()];
        let mut path_b = vec![0u32; path_b_cols.len()];
        for _ in 0..total {
            let link = u64::try_from(self.link.at(&coords).ok()?).ok()?;
            let lane = u32::try_from(self.lane.at(&coords).ok()?).ok()?;
            for (dst, col) in path_a.iter_mut().zip(path_a_cols) {
                *dst = u32::try_from(col.at(&coords).ok()?).ok()?;
            }
            let pin_a = u32::try_from(pin_a_col.at(&coords).ok()?).ok()?;
            for (dst, col) in path_b.iter_mut().zip(path_b_cols) {
                *dst = u32::try_from(col.at(&coords).ok()?).ok()?;
            }
            let pin_b = u32::try_from(pin_b_col.at(&coords).ok()?).ok()?;
            visit(link, lane, &path_a, pin_a, &path_b, pin_b)?;
            for axis in 0..self.dim.len() {
                coords[axis] += 1;
                if coords[axis] < self.dim[axis] {
                    break;
                }
                coords[axis] = 0;
            }
        }
        Some(())
    }

    pub(crate) fn expand(&self) -> Option<Vec<ChainRow>> {
        let mut out = Vec::with_capacity(usize::try_from(self.count()?).ok()?);
        self.visit_lanes(|link, lane, pa, va, pb, vb| {
            out.push(ChainRow {
                link,
                lane,
                a: End {
                    path: pa.to_vec(),
                    pin: va,
                },
                b: End {
                    path: pb.to_vec(),
                    pin: vb,
                },
                attrs: EdgeAttrs::default(),
            });
            Some(())
        })?;
        Some(out)
    }
}

/// A row of `tg_chain`: one closed link at the term it closes in, one per lane. `link` is the
/// connection row key (the unit identity: a link through panels is one unit), `lane` its strand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChainRow {
    pub link: u64,
    pub lane: u32,
    pub a: End,
    pub b: End,
    /// What `trace` says of the hop (empty when the tables do not store it).
    pub attrs: EdgeAttrs,
}

/// The medium of a cable hop or a conductor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Medium {
    Fiber,
    Copper,
    #[default]
    Unknown,
}

/// The attributes of one cable or forwarding edge that `trace` words (RT-ARCH-1029). Every
/// field is optional: a table that does not store one leaves it empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EdgeAttrs {
    pub flow: fabric_model::internal_topology::EdgeFlow,
    /// Public cable segment name(s).
    pub segments: Vec<String>,
    pub strand: Option<u32>,
    pub medium: Medium,
    pub length_nm: Option<u64>,
    /// The authored reason a length is unknown.
    pub unknown_reason: Option<String>,
    pub status: Option<String>,
    pub wavelength_nm: Option<u32>,
    /// For `--verbose`: connector name and position at each end, and the bundle name.
    pub connector_a: Option<(String, u32)>,
    pub connector_b: Option<(String, u32)>,
    pub bundle: Option<String>,
    /// A forwarding edge: its relation kind, owner node label and link identity.
    pub relation: Option<Relation>,
    pub owner: Option<String>,
    pub link_identity: Option<String>,
}

impl EdgeAttrs {
    /// The logical-link reader records the identity without a physical owner.
    /// Each realized internal link carries its owning topology component.
    pub(crate) fn logical_link_identity(&self) -> Option<&str> {
        if self.relation == Some(Relation::InternalLink) && self.owner.is_none() {
            self.link_identity.as_deref()
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    Forwarding,
    InternalLink,
    Conductor,
}

/// Authored physical attributes of one cable type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CableTraceFacts {
    pub strands: u32,
    pub medium: Medium,
    pub length_nm: Option<u64>,
    pub length_unknown: Option<String>,
}

/// A conductor declared by the internal topology, with the vertices it owns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conductor {
    pub vertices: BTreeSet<u32>,
    pub medium: String,
    pub length_nm: Option<u64>,
    pub length_unknown: Option<String>,
}

/// The tier role of a switching vertex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TierRole {
    Leaf,
    Spine,
    Core,
    Other,
}

/// The graph node type of a port vertex that the flags name beyond its class: an NVLink port of a
/// computer (`GenericPort`) or a port of an NVLink switch (`NvSwitchPort`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PortNode {
    #[default]
    Plain,
    NvlinkPort,
    NvSwitchPort,
}

/// The valley-free class of a vertex (`fabric-analysis` routing).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VClass {
    /// A compute NIC or device-owned endpoint.
    Endpoint,
    /// A switching vertex (see `tier`).
    Switching,
    /// A patch panel port.
    Passive,
    /// Owned by a compute, GPU or NVSwitch device: never transits.
    Blocked,
    #[default]
    Unclassified,
}

/// A row of `tg_domain`: members of a reachability domain relative to the declaring term, the
/// product of a cell range per level of the path below the term (`first[l] ..= last[l]`) and a
/// pin range (`pin ..= pin_last`). An empty path is the declaring term's own terminals. One row
/// states a domain over every rack of every row of a hall: its size does not depend on the
/// counts. `class` is the placement class of the domain (carried for the readers that group by it).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DomainRow {
    pub first: Vec<u32>,
    pub last: Vec<u32>,
    pub pin: u32,
    pub pin_last: u32,
    pub domain: Domain,
    pub kind: Kind,
    pub weight: u64,
    /// The protocol of a source member (empty for none).
    pub protocol: String,
    pub class: u32,
}

impl DomainRow {
    /// A run over the first level of cells: the terminal `end` under every cell `end.path[0] ..=
    /// last` (a one-pin row).
    pub fn run(
        end: End,
        last: u32,
        domain: Domain,
        kind: Kind,
        weight: u64,
        protocol: impl Into<String>,
    ) -> Self {
        let first = end.path.clone();
        let mut last_path = end.path;
        if let Some(l) = last_path.first_mut() {
            *l = last.max(*l);
        }
        DomainRow {
            first,
            last: last_path,
            pin: end.pin,
            pin_last: end.pin,
            domain,
            kind,
            weight,
            protocol: protocol.into(),
            class: 0,
        }
    }
}

/// The public name of a closed link of a term (`tg_name`, kind `link`): the name of the cable
/// segment the link is called by, relative to the term (cell names joined by `/`). A `passive`
/// link is a conductor or a passive part: it has no vertex of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkName {
    pub link: u64,
    pub name: String,
    pub passive: bool,
}

/// A named internal edge end is either an own indexed vertex or a part's terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InternalEnd {
    Vertex(u32),
    Terminal(End),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InternalEdge {
    pub a: InternalEnd,
    pub b: InternalEnd,
    pub attrs: EdgeAttrs,
}

/// A packed forwarding run whose endpoints use scoped physical vertex indexes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedForwardingRun {
    pub n: i64,
    pub outer: i64,
    pub a: RunEnd,
    pub b: RunEnd,
}

/// What the stored tables say about one term.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TermRows {
    pub id: i64,
    pub vertices: Vec<VertexRow>,
    /// The forwarding rows of `tg_edge`: `(a, b)` own vertices, edge id = index.
    pub forwarding: Vec<(u32, u32)>,
    /// The forwarding rows of `tg_edge` as stored: runs over own vertices, handed to the engine
    /// as its stated [`EdgeRun`]s. Their ids follow the explicit `forwarding` edges.
    pub forwarding_runs: Vec<EdgeRun>,
    pub scoped_forwarding: Vec<ScopedForwardingRun>,
    /// Stored two-axis closed links. Explicit fixture rows live in `chains`.
    pub chain_runs: Vec<ChainRun>,
    /// Closed links with independent axes that cannot be folded into two.
    pub ranked_chains: Vec<RankedChain>,
    pub internal_edges: Vec<InternalEdge>,
    pub conductors: BTreeMap<String, Conductor>,
    pub cable_trace: Option<CableTraceFacts>,
    pub internal_switches: BTreeMap<String, BTreeSet<u32>>,
    /// A descendant terminal represented by an own internal-topology vertex.
    pub vertex_aliases: BTreeMap<End, u32>,
    /// The child term of each cell, by cell index.
    pub cells: Vec<i64>,
    pub chains: Vec<ChainRow>,
    pub domains: Vec<DomainRow>,
    /// The name of each cell (`tg_name` kind `cell`), by cell index; empty = the index.
    pub cell_names: Vec<String>,
    pub link_names: Vec<LinkName>,
    /// The link names stored as runs (`tg_name` link rows), looked up by search.
    pub link_name_runs: Vec<NameRun>,
}

impl TermRows {
    /// Whether this term holds any explicit, two-axis, or higher-rank closed chain rows.
    pub fn has_any_chains(&self) -> bool {
        !self.chains.is_empty() || !self.chain_runs.is_empty() || !self.ranked_chains.is_empty()
    }

    /// Remove all explicit, two-axis, and higher-rank closed chain rows from this term.
    pub fn clear_all_chains(&mut self) {
        self.chains.clear();
        self.chain_runs.clear();
        self.ranked_chains.clear();
    }

    /// Total closed chain lanes held by this term across explicit rows, two-axis runs,
    /// and higher-rank runs, or `None` if any run has invalid extents or overflows `u128`.
    pub fn total_chain_lanes(&self) -> Option<u128> {
        let two_axis = self
            .chain_runs
            .iter()
            .try_fold(self.chains.len() as u128, |sum, run| {
                let n = u128::try_from(run.n).ok()?;
                let outer = u128::try_from(run.outer).ok()?;
                sum.checked_add(n.checked_mul(outer)?)
            })?;
        self.ranked_chains.iter().try_fold(two_axis, |sum, run| {
            sum.checked_add(u128::from(run.count()?))
        })
    }

    /// Expand all closed chain rows and runs of this term into explicit [`ChainRow`]s.
    pub fn expand_all_chains(&self) -> Option<Vec<ChainRow>> {
        let cap = usize::try_from(self.total_chain_lanes()?).ok()?;
        let mut out = Vec::with_capacity(cap);
        out.extend(self.chains.iter().cloned());
        for run in &self.chain_runs {
            out.extend(run.expand());
        }
        for run in &self.ranked_chains {
            out.extend(run.expand()?);
        }
        Some(out)
    }
}

/// What a vertex of a local graph is, for naming and for the readers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VertexInfo {
    pub physical_kind: PhysicalKind,
    pub pin: Option<u32>,
    pub pin_name: Option<String>,
    pub tier: Option<TierRole>,
    pub class: VClass,
    pub node: PortNode,
    /// A stand-in for a terminal below the term (joined to it by the wires).
    pub proxy: bool,
}

/// Select requested keys in one affine line and recover their indices.
fn name_targets(
    units: &BTreeSet<u64>,
    first: i128,
    step: i64,
    count: i64,
) -> impl Iterator<Item = (u64, i64)> + '_ {
    let step = i128::from(step);
    let last = first + step * i128::from(count - 1);
    let lo = first.min(last).max(0);
    let hi = last.max(first).min(i128::from(u64::MAX));
    (lo <= hi)
        .then(|| units.range(lo as u64..=hi as u64))
        .into_iter()
        .flatten()
        .filter_map(move |&unit| {
            let offset = i128::from(unit) - first;
            (offset % step == 0).then(|| (unit, (offset / step) as i64))
        })
}

/// Exact `[min, max]` range of `base + sum_a coef[a] * c_a` over `0 <= c_a < dim[a]`.
fn affine_bounds(base: i64, coef: &[i64], dim: &[u64]) -> Option<(i64, i64)> {
    if dim.is_empty() || dim.len() != coef.len() || dim.contains(&0) {
        return None;
    }
    let mut lo = i128::from(base);
    let mut hi = i128::from(base);
    for (&step, &n) in coef.iter().zip(dim) {
        if n > 1 {
            let span = i128::from(step).checked_mul(i128::from(n - 1))?;
            if span < 0 {
                lo = lo.checked_add(span)?;
            } else {
                hi = hi.checked_add(span)?;
            }
        }
    }
    Some((i64::try_from(lo).ok()?, i64::try_from(hi).ok()?))
}

/// The contiguous row-major chain ordinals a match covers across `span_dim`, if dense.
fn matched_chain_interval_n(
    start_coords: &[u64],
    count_axes: &[u64],
    coefs: &[impl AsRef<[i64]>],
    span_dim: &[u64],
) -> Option<(u128, u128)> {
    if span_dim.is_empty() || start_coords.len() < span_dim.len() || coefs.len() < span_dim.len() {
        return None;
    }
    let mut strides = Vec::with_capacity(span_dim.len());
    let mut acc = 1i128;
    for (idx, &d) in span_dim.iter().enumerate() {
        strides.push(acc);
        if idx + 1 < span_dim.len() {
            acc = acc.checked_mul(i128::from(d))?;
        }
    }
    let mut start = 0i128;
    for (&coord, &stride) in start_coords.iter().zip(&strides) {
        start = start.checked_add(i128::from(coord).checked_mul(stride)?)?;
    }
    let mut axes = Vec::new();
    for (parameter, count) in count_axes.iter().copied().enumerate() {
        if count <= 1 {
            continue;
        }
        let mut step = 0i128;
        for (axis_coef, &stride) in coefs.iter().zip(&strides) {
            let c = *axis_coef.as_ref().get(parameter)?;
            step = step.checked_add(i128::from(c).checked_mul(stride)?)?;
        }
        if step < 0 {
            start = start.checked_add(step.checked_mul(i128::from(count - 1))?)?;
        }
        axes.push((step.unsigned_abs(), count));
    }
    axes.sort_unstable();
    let mut width = 1u128;
    for (step, count) in axes {
        if step > width {
            return None;
        }
        width = width.checked_add(step.checked_mul(u128::from(count - 1))?)?;
    }
    let start = u128::try_from(start).ok()?;
    Some((start, start.checked_add(width)?))
}

/// Higher-rank dimensions and steps for a `tg_name` link run that has more than two axes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RankedNameAxes {
    pub dim: Vec<u64>,
    pub psteps: Vec<Vec<i64>>,
    pub l_steps: Vec<i64>,
}

/// A run of cable names (a `tg_name` link row): the cable cells `path + pstep * i + pouter * j`
/// (cell indices below the term), named by their cell names joined by `/`, target the unit key
/// `target + l_step * i + l_outer * j`. When `axes` is `Some`, the run varies over `axes.dim`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameRun {
    pub n: i64,
    pub outer: i64,
    pub path: Vec<i64>,
    pub pstep: Vec<i64>,
    pub pouter: Vec<i64>,
    pub target: i64,
    pub l_step: i64,
    pub l_outer: i64,
    pub passive: bool,
    pub axes: Option<Box<RankedNameAxes>>,
}

impl NameRun {
    /// Borrow the positive axis extents and target-unit steps of this run without allocating.
    pub(crate) fn axes_and_target_steps<'a>(
        &'a self,
        dim_buf: &'a mut [u64; 2],
        step_buf: &'a mut [i64; 2],
    ) -> Option<(&'a [u64], &'a [i64])> {
        if let Some(axes) = &self.axes {
            if axes.dim.is_empty() || axes.dim.contains(&0) || axes.l_steps.len() != axes.dim.len()
            {
                return None;
            }
            Some((axes.dim.as_slice(), axes.l_steps.as_slice()))
        } else {
            let n = u64::try_from(self.n).ok().filter(|&v| v > 0)?;
            let outer = u64::try_from(self.outer).ok().filter(|&v| v > 0)?;
            *dim_buf = [n, outer];
            *step_buf = [self.l_step, self.l_outer];
            Some((dim_buf.as_slice(), step_buf.as_slice()))
        }
    }

    /// Borrow the cell-path steps at `depth` across this run's axes without allocating.
    pub(crate) fn path_steps<'a>(
        &'a self,
        depth: usize,
        step_buf: &'a mut [i64; 2],
    ) -> Option<&'a [i64]> {
        if depth >= self.path.len() {
            return None;
        }
        if let Some(axes) = &self.axes {
            Some(axes.psteps.get(depth).map_or(&[], Vec::as_slice))
        } else {
            *step_buf = [
                self.pstep.get(depth).copied().unwrap_or(0),
                self.pouter.get(depth).copied().unwrap_or(0),
            ];
            Some(step_buf.as_slice())
        }
    }

    /// Evaluate the cell ordinal at `depth` for `coords`.
    pub(crate) fn path_at(&self, depth: usize, coords: &[u64]) -> Option<i64> {
        let &base = self.path.get(depth)?;
        let mut step_buf = [0i64; 2];
        let steps = self.path_steps(depth, &mut step_buf)?;
        let mut acc = i128::from(base);
        for (&s, &c) in steps.iter().zip(coords) {
            acc = acc.checked_add(i128::from(s).checked_mul(i128::from(c))?)?;
        }
        i64::try_from(acc).ok()
    }

    /// Evaluate the target unit key for `coords`.
    pub(crate) fn target_at(&self, coords: &[u64]) -> Option<i64> {
        let mut dim_buf = [0u64; 2];
        let mut step_buf = [0i64; 2];
        let (_, steps) = self.axes_and_target_steps(&mut dim_buf, &mut step_buf)?;
        let mut acc = i128::from(self.target);
        for (&s, &c) in steps.iter().zip(coords) {
            acc = acc.checked_add(i128::from(s).checked_mul(i128::from(c))?)?;
        }
        i64::try_from(acc).ok()
    }

    /// Build [`AffN`] columns for all cell-path components across `dim_len` axes.
    pub(crate) fn path_affs(&self, dim_len: usize) -> Vec<AffN> {
        self.path
            .iter()
            .enumerate()
            .map(|(depth, &base)| {
                let mut step_buf = [0i64; 2];
                let steps = self.path_steps(depth, &mut step_buf).unwrap_or(&[]);
                let mut coef = vec![0i64; dim_len];
                for (dst, &src) in coef.iter_mut().zip(steps) {
                    *dst = src;
                }
                AffN { base, coef }
            })
            .collect()
    }
}

/// The proxy vertices of the terminals below a term at one depth of the cell path: a box of cell
/// ranges (one per level) by pins, numbered row-major from `base`, so that a family of link ends
/// that steps at any level of the path is an arithmetic progression of vertices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyGroup {
    kind: SlotKind,
    /// Start of the first-cell span containing this group of second-cell bands.
    scope_start: u32,
    pub depth: usize,
    pub base: u32,
    pub lo: Vec<u32>,
    pub n: Vec<u32>,
    cell_step: Vec<u32>,
    pub pmin: u32,
    pub np: u32,
}

impl ProxyGroup {
    fn size(&self) -> u64 {
        self.n.iter().map(|&n| u64::from(n)).product::<u64>() * u64::from(self.np)
    }

    /// The step of each level, and 1 for the pin.
    fn strides(&self) -> Vec<i64> {
        let mut out = vec![0; self.depth];
        let mut acc = i64::from(self.np);
        for k in (0..self.depth).rev() {
            out[k] = acc;
            acc *= i64::from(self.n[k]);
        }
        out
    }

    fn vertex(&self, path: &[u32], pin: u32) -> Option<u32> {
        self.vertex_on(path.iter().copied(), path.len(), pin)
    }

    fn vertex_on(&self, path: impl Iterator<Item = u32>, depth: usize, pin: u32) -> Option<u32> {
        if depth != self.depth {
            return None;
        }
        let pin = pin.checked_sub(self.pmin)?;
        if pin >= self.np {
            return None;
        }
        let mut index = 0u64;
        for (k, c) in path.enumerate() {
            let d = c.checked_sub(self.lo[k])?;
            let step = self.cell_step[k];
            if d % step != 0 || d / step >= self.n[k] {
                return None;
            }
            index = index * u64::from(self.n[k]) + u64::from(d / step);
        }
        Some(self.base + (index * u64::from(self.np) + u64::from(pin)) as u32)
    }

    fn key_of(&self, vertex: u32) -> Option<(Vec<u32>, u32)> {
        let mut index = u64::from(vertex.checked_sub(self.base)?);
        if index >= self.size() {
            return None;
        }
        let pin = self.pmin + (index % u64::from(self.np)) as u32;
        index /= u64::from(self.np);
        let mut path = vec![0; self.depth];
        for k in (0..self.depth).rev() {
            path[k] = self.lo[k] + (index % u64::from(self.n[k])) as u32 * self.cell_step[k];
            index /= u64::from(self.n[k]);
        }
        Some((path, pin))
    }
}

mod chain_spans;
pub use chain_spans::ChainSpans;
use chain_spans::{Plan as SpanPlan, SpanShape};

/// The edges of one chain run (or one explicit chain) of a term: edge `(i, j)` has the id
/// `id_base + i + n * j` and the unit key `link + l_step * i + l_outer * j`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainSpan {
    pub id_base: u32,
    pub n: u64,
    pub outer: u64,
    pub link: i64,
    pub l_step: i64,
    pub l_outer: i64,
    lane: (i64, i64, i64),
}

/// Counts obtained by identifying placement aliases of the same physical vertex.
pub struct PhysicalDegrees {
    pub histogram: BTreeMap<u64, u128>,
    pub endpoint_terminals: u128,
    cabled_switch_degrees: std::collections::BTreeSet<u64>,
}

impl PhysicalDegrees {
    pub(super) fn uniform_cabled_switch_degree(&self) -> bool {
        self.cabled_switch_degrees.len() <= 1
    }
}

/// By owning term and port vertex, the adjacency degree and number of cabled placements.
pub type CabledPortDegrees = BTreeMap<(TermId, u32), BTreeMap<u64, u128>>;

/// Compute NICs in the inferred contract, distinguished by cable attachment.
#[derive(Debug, Default)]
pub struct InferredNicIncidence {
    pub attached: u128,
    pub unattached: u128,
    pub(super) unattached_with_other_edges: bool,
}

impl InferredNicIncidence {
    /// Whether each uncabled NIC has no edge beyond its terminal aliases.
    pub fn uncabled_nics_are_isolated(&self) -> bool {
        !self.unattached_with_other_edges
    }
}

/// Places where the adapter fell back to listing: each is a count a law test holds to zero on the
/// 200MW and the 2GW term models (RT-ARCH-1023).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fallbacks {
    /// Links of a chain run listed one by one because an end's cell path moves below its first
    /// cell, or an own-terminal end moves.
    pub chain_links: u64,
    /// Unit keys listed one per edge of a run (none: a run states its unit key).
    pub unit_entries: u64,
    /// Member runs enumerated over their outer dimensions (a domain row over several levels of
    /// the cell path is one run only once the engine states several dimensions on one run).
    pub member_runs_split: u64,
}

#[derive(Debug, Default)]
pub struct LocalGraphs {
    pub terms: Vec<LocalGraph>,
    pub root: TermId,
    /// The term id of each stored term id.
    pub ids: BTreeMap<i64, TermId>,
    /// Per term, per own vertex: what it is. A vertex at or past `own_vertices` is a proxy.
    pub info: Vec<Vec<VertexInfo>>,
    /// Per term, the port keys in port order.
    pub port_keys: Vec<Vec<BoundaryPort>>,
    /// Per term, the placement index and the cell number inside it of each cell index.
    pub cell_at: Vec<Vec<(usize, u64)>>,
    /// Per term and placement: the cell index of each member (`members[term][placement][k]` is
    /// the cell index of the `k`-th cell of the placement), so `cell_of` is constant time.
    pub members: Vec<Vec<Vec<u32>>>,
    /// Per term: the name of each cell, the child term of each cell, the own vertex count.
    pub cell_names: Vec<Vec<String>>,
    pub(super) run_name_indexes: super::analyze::run_names::RunNameIndexes,
    pub cell_child: Vec<Vec<TermId>>,
    pub own_vertices: Vec<u32>,
    /// Per term: explicit link names (link name -> (link key, passive)) and runs of names.
    pub link_names: Vec<BTreeMap<String, (u64, bool)>>,
    pub name_runs: Vec<Vec<NameRun>>,
    /// Per term: the chain edges as spans of ids, and where the forwarding ids end.
    pub spans: Vec<ChainSpans>,
    pub forwarding_ids: Vec<u32>,
    alias_edges: Vec<std::ops::Range<u32>>,
    pub vertex_aliases: Vec<BTreeMap<End, u32>>,
    /// Per term: the proxy boxes.
    pub groups: Vec<Vec<ProxyGroup>>,
    /// Per term: the attributes of each chain edge that states any, by edge id.
    pub edge_attrs: Vec<BTreeMap<u32, EdgeAttrs>>,
    pub conductors: Vec<BTreeMap<String, Conductor>>,
    pub cable_trace: Vec<Option<CableTraceFacts>>,
    internal_switches: Vec<BTreeMap<String, BTreeSet<u32>>>,
    /// Per term: protocols of source members as boxes `(first vertex, (count, stride) per
    /// dimension, protocol)`.
    pub protocol_runs: Vec<Vec<(u32, Vec<(u32, u32)>, String)>>,
    pub fallbacks: Fallbacks,
}

/// The own vertices of one placement of a term, by kind, tier and class.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OwnCounts {
    pub ports: u64,
    pub crossbars: u64,
    pub leaf: u64,
    pub spine: u64,
    pub core: u64,
    pub endpoints: u64,
    pub blocked: u64,
    pub switching: u64,
}

/// A placement path from the root: `(placement index, cell number)` per level.
pub type Path = Vec<(usize, u64)>;

/// A segment of a unit: the cable cell below the closing term that carries part of the link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The cell indices from the closing term down to the cable cell.
    pub cells: Vec<u32>,
    /// The term of the cable cell (its lanes are that term's own cable edges).
    pub term: TermId,
}

/// A closed link resolved by its public name: the placement of the term it closes in and the
/// edges (one per lane) that fail together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CableAddr {
    pub path: Path,
    pub term: TermId,
    pub unit: u64,
    pub edges: Vec<u32>,
    /// A conductor or passive part: no vertex of its own ("Failed part" skips it).
    pub passive: bool,
}

/// A cell resolved by its path of names: its placement path, its term and, for a part with
/// vertices of its own, their range. `None` means the whole subtree below the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub path: Path,
    pub term: TermId,
    pub vertices: Option<std::ops::Range<u32>>,
}

/// The device a domain member sits on, below the term that declares the member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberDevice {
    /// Cell indices from the declaring term down to the device (the first has vertices of its own).
    pub path: Vec<u32>,
    pub term: TermId,
    pub pin: u32,
    /// The pin's name (`tg_name` kind `pin`), when stored.
    pub terminal: Option<String>,
}

/// One end of a link or a domain member, relative to a term, as an affine function of `(i, j)`:
/// the cell path, level by level, and the pin.
#[derive(Debug, Clone, Default)]
struct Aff {
    kind: SlotKind,
    vertex: Option<u32>,
    /// Own terminal (empty cell path): the pin selects an own vertex.
    own: bool,
    comps: Vec<i64>,
    step: Vec<i64>,
    outer: Vec<i64>,
    pin: i64,
    pin_step: i64,
    pin_outer: i64,
}

pub(super) fn extent(base: i64, step: i64, outer: i64, n: i64, m: i64) -> (i64, i64) {
    let a = step * (n - 1).max(0);
    let b = outer * (m - 1).max(0);
    (base + a.min(0) + b.min(0), base + a.max(0) + b.max(0))
}

fn aff_of(e: &RunEnd) -> Aff {
    owned_aff(e.clone())
}

fn owned_aff(mut end: RunEnd) -> Aff {
    end.pstep.resize(end.path.len(), 0);
    end.pouter.resize(end.path.len(), 0);
    Aff {
        kind: SlotKind::Pin,
        vertex: None,
        own: end.path.is_empty(),
        comps: end.path,
        step: end.pstep,
        outer: end.pouter,
        pin: end.pin,
        pin_step: end.vstep,
        pin_outer: end.vouter,
    }
}

pub(super) fn run_end(e: &End) -> RunEnd {
    RunEnd {
        path: e.path.iter().map(|&c| i64::from(c)).collect(),
        pin: i64::from(e.pin),
        ..RunEnd::default()
    }
}

/// Boundaries with disjoint cell spans cannot name the same terminal.
struct Bounds {
    lo: Vec<i64>,
    hi: Vec<i64>,
    step: Vec<u64>,
    pin_lo: i64,
    pin_hi: i64,
}

impl Bounds {
    fn include(&mut self, other: Self) {
        for depth in 0..self.lo.len() {
            self.step[depth] = cell_step_gcd(
                cell_step_gcd(self.step[depth], other.step[depth]),
                self.lo[depth].abs_diff(other.lo[depth]),
            );
            self.lo[depth] = self.lo[depth].min(other.lo[depth]);
            self.hi[depth] = self.hi[depth].max(other.hi[depth]);
        }
        self.pin_lo = self.pin_lo.min(other.pin_lo);
        self.pin_hi = self.pin_hi.max(other.pin_hi);
    }
}

type Boxes = BTreeMap<(usize, SlotKind), BTreeMap<i64, Bands>>;

#[derive(Default)]
struct Bands {
    last: i64,
    spans: BTreeMap<i64, Bounds>,
}

impl Bands {
    fn insert(&mut self, mut bounds: Bounds) {
        self.last = self.last.max(bounds.hi[0]);
        let axis = usize::from(bounds.lo.len() > 1);
        // Within the same first-cell scope, only overlapping second-cell
        // ranges can name a common terminal. Keep those ranges in one affine
        // box for all uses of the shared address. Depth-one paths use axis 0.
        if let Some((&start, prior)) = self.spans.range(..=bounds.lo[axis]).next_back() {
            if prior.hi[axis] >= bounds.lo[axis] {
                bounds.include(self.spans.remove(&start).expect("band exists"));
            }
        }
        while let Some((&start, _)) = self.spans.range(bounds.lo[axis]..=bounds.hi[axis]).next() {
            bounds.include(self.spans.remove(&start).expect("band exists"));
        }
        self.spans.insert(bounds.lo[axis], bounds);
    }
}

fn cell_step_gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn widen_by(
    boxes: &mut Boxes,
    kind: SlotKind,
    lo: Vec<i64>,
    hi: Vec<i64>,
    step: Vec<u64>,
    pin_lo: i64,
    pin_hi: i64,
) {
    let bands = boxes.entry((lo.len(), kind)).or_default();
    bands.entry(lo[0]).or_default().insert(Bounds {
        lo,
        hi,
        step,
        pin_lo,
        pin_hi,
    });
}

#[cfg(test)]
#[test]
fn proxy_bounds_retain_one_envelope_per_distinct_first_cell() {
    let mut boxes = Boxes::new();
    for i in 0..256 {
        for first in [63, 0] {
            let start = (17 * i % 256) * 4;
            widen_by(
                &mut boxes,
                SlotKind::Pin,
                vec![first, start],
                vec![first + 1, start + 8],
                vec![1, 8],
                i,
                i + 2,
            );
        }
    }
    assert_eq!(
        boxes[&(2, SlotKind::Pin)].len(),
        2,
        "repeated endpoints retained redundant first-cell bounds"
    );
    for (&first, bands) in &boxes[&(2, SlotKind::Pin)] {
        assert_eq!(bands.spans.len(), 1);
        let bounds = &bands.spans[&0];
        assert_eq!(bounds.lo, [first, 0]);
        assert_eq!(bounds.hi, [first + 1, 1028]);
        assert_eq!(bounds.step, [1, 4]);
        assert_eq!((bounds.pin_lo, bounds.pin_hi), (0, 257));
    }
}

fn proxy_group(
    groups: &[ProxyGroup],
    depth: usize,
    kind: SlotKind,
    first: u32,
    second: Option<u32>,
) -> Option<&ProxyGroup> {
    let key = (depth, kind, first);
    let scope = |group: &ProxyGroup| (group.depth, group.kind, group.scope_start);
    let after = groups.partition_point(|group| scope(group) <= key);
    let last = groups.get(after.checked_sub(1)?)?;
    if last.depth != depth || last.kind != kind {
        return None;
    }
    let group = if let Some(second) = second {
        let before = groups[..after].partition_point(|group| scope(group) < scope(last));
        let bands = &groups[before..after];
        let end = bands.partition_point(|group| group.lo[1] <= second);
        bands.get(end.checked_sub(1)?)?
    } else {
        last
    };
    (first.checked_sub(group.lo[0])? < group.n[0]).then_some(group)
}

fn widen(boxes: &mut Boxes, a: &Aff, n: i64, m: i64) {
    let mut lo = Vec::new();
    let mut hi = Vec::new();
    let mut step = Vec::new();
    for k in 0..a.comps.len() {
        let (l, h) = extent(a.comps[k], a.step[k], a.outer[k], n, m);
        lo.push(l);
        hi.push(h);
        step.push(cell_step_gcd(
            if n > 1 { a.step[k].unsigned_abs() } else { 0 },
            if m > 1 { a.outer[k].unsigned_abs() } else { 0 },
        ));
    }
    let (p0, p1) = extent(a.pin, a.pin_step, a.pin_outer, n, m);
    widen_by(boxes, a.kind, lo, hi, step, p0, p1);
}

/// One chain edge set of a term before vertices are numbered.
#[derive(Clone)]
struct Pending {
    a: Aff,
    b: Aff,
    n: i64,
    outer: i64,
    link: Option<i64>,
    l_step: i64,
    l_outer: i64,
    attrs: EdgeAttrs,
    lane: (i64, i64, i64),
}

impl Pending {
    fn from_chain(run: ChainRun) -> Self {
        Self {
            a: owned_aff(run.a),
            b: owned_aff(run.b),
            n: run.n,
            outer: run.outer,
            link: Some(run.link),
            l_step: run.l_step,
            l_outer: run.l_outer,
            attrs: EdgeAttrs::default(),
            lane: (run.lane, run.ln_step, run.ln_outer),
        }
    }
}

/// GraphIR blocks a conductor enclosed by a computer and any unranked part
/// inside that computer. A local compute topology can prove those roles from
/// its normalized owner rows when no enclosing switch or patch panel can
/// supply a different role to one of the interior vertices.
pub fn classify_unranked_compute_interiors(
    graphs: &mut LocalGraphs,
    model: &fabric_model::normalized::Model,
) {
    use fabric_model::normalized::{absolutize_str, Table, REL};

    let changes_role =
        |row: &serde_json::Value| matches!(row["kind"].as_str(), Some("switch" | "patch_panel"));
    let local = REL.to_string();
    let mut has_switch_or_panel = false;
    let mut computes = BTreeSet::new();
    let mut topologies = BTreeSet::new();
    let mut hierarchy_counts = BTreeMap::<TermId, u128>::new();
    for (key, row) in &model.rows {
        match key.table {
            Table::Switches | Table::Panels => has_switch_or_panel = true,
            Table::GraphHierarchy | Table::TopoHierarchy if changes_role(row) => {
                has_switch_or_panel = true;
            }
            Table::GraphHierarchy if row["kind"] == "compute" => {
                let (Some(path), Some(&owner)) =
                    (row["path"].as_str(), graphs.ids.get(&i64::from(key.term.0)))
                else {
                    continue;
                };
                let relative = absolutize_str(path, "");
                if let Ok(scope) =
                    graphs.resolve_scope_from(owner, relative.trim_start_matches('/'))
                {
                    *hierarchy_counts.entry(scope.term).or_default() +=
                        model.placement_counts.get(&key.term).copied().unwrap_or(0);
                }
            }
            Table::Computes if row["path"].as_str() == Some(local.as_str()) => {
                computes.insert(key.term);
            }
            Table::TopoInstances => {
                let Some(components) = row["topology"]["components"].as_array() else {
                    return;
                };
                if components.iter().any(changes_role) {
                    return;
                }
                if row["owner_path"].as_str() == Some(local.as_str()) {
                    topologies.insert(key.term);
                }
            }
            _ => {}
        }
    }
    // Variant rows or overrides can change the owning hierarchy in one
    // placement. Infer the same local roles only for invariant terms.
    let role_table = |table| {
        matches!(
            table,
            Table::Computes
                | Table::Switches
                | Table::Panels
                | Table::GraphHierarchy
                | Table::TopoHierarchy
                | Table::TopoInstances
        )
    };
    if model.terms.values().any(|term| term.variant_of.is_some())
        || model
            .context_overrides
            .iter()
            .any(|row| role_table(row.table))
        || model
            .placement_overrides
            .iter()
            .any(|row| role_table(row.table))
    {
        return;
    }
    if computes.is_disjoint(&topologies) {
        return;
    }
    let nested_roles = if has_switch_or_panel {
        let Some(nodes) = terms_with_nested_physical_roles(graphs, model) else {
            return;
        };
        nodes
    } else {
        BTreeSet::new()
    };
    for term in computes.intersection(&topologies) {
        let Some(&id) = graphs.ids.get(&i64::from(term.0)) else {
            continue;
        };
        if !hierarchy_counts
            .get(&id)
            .is_some_and(|weight| Some(weight) == model.placement_counts.get(term))
        {
            continue;
        }
        if nested_roles.contains(&id) {
            continue;
        }
        for info in &mut graphs.info[id][..graphs.own_vertices[id] as usize] {
            if info.class == VClass::Unclassified {
                info.class = VClass::Blocked;
            }
        }
    }
}

/// Preserve the roles of terms that an explicitly owning switch or panel can
/// affect. An unrelated owner does not change the role of a separate compute.
/// Unresolved identities leave the role unproved.
fn terms_with_nested_physical_roles(
    graphs: &LocalGraphs,
    model: &fabric_model::normalized::Model,
) -> Option<BTreeSet<TermId>> {
    use fabric_model::normalized::{Table, REL};

    let mut devices = BTreeSet::new();
    let mut physical_children = BTreeMap::<TermId, BTreeSet<TermId>>::new();
    let mut nodes = BTreeSet::new();
    for (key, row) in &model.rows {
        if !matches!(
            key.table,
            Table::GraphHierarchy | Table::TopoHierarchy | Table::Switches | Table::Panels
        ) {
            continue;
        }
        let resolve = |path: &str| {
            let (term, path) = match path.strip_prefix(REL) {
                Some(relative) => (
                    *graphs.ids.get(&i64::from(key.term.0))?,
                    relative.trim_start_matches('/'),
                ),
                None => (graphs.root, path),
            };
            Some(graphs.resolve_scope_from(term, path).ok()?.term)
        };
        if matches!(key.table, Table::Switches | Table::Panels) {
            let path = if key.table == Table::Panels {
                "id"
            } else {
                "path"
            };
            devices.insert(resolve(row[path].as_str()?)?);
            continue;
        }
        let node = resolve(row["path"].as_str()?)?;
        nodes.insert(node);
        if matches!(row["kind"].as_str()?, "switch" | "patch_panel") {
            devices.insert(node);
        }
        if let Some(parent) = row["parent_path"].as_str() {
            physical_children
                .entry(resolve(parent)?)
                .or_default()
                .insert(node);
        }
    }
    // If a computer contains another physical node, that node can override
    // its local component owner. Propagate exclusions through the term DAG.
    let mut containers = vec![Vec::new(); graphs.terms.len()];
    for (owner, graph) in graphs.terms.iter().enumerate() {
        for child in &graph.children {
            containers[child.term].push(owner);
        }
    }
    nodes.extend(&devices);
    let mut excluded = BTreeSet::new();
    let mut pending: Vec<_> = nodes.into_iter().collect();
    while let Some(term) = pending.pop() {
        for &owner in &containers[term] {
            if excluded.insert(owner) {
                pending.push(owner);
            }
        }
    }
    // Use physical parent references rather than Verilog prefixes. A shared
    // term under any role provider is conservatively excluded in all placements.
    let mut inherited = BTreeSet::new();
    let mut pending: Vec<_> = devices.into_iter().collect();
    while let Some(term) = pending.pop() {
        if inherited.insert(term) {
            excluded.insert(term);
            if let Some(children) = physical_children.get(&term) {
                pending.extend(children);
            }
        }
    }
    Some(excluded)
}

impl LocalGraphs {
    pub fn permits_step(&self, term: TermId, edge: u32, forward: bool) -> bool {
        self.edge_attrs[term]
            .get(&edge)
            .is_none_or(|attrs| attrs.flow.permits(forward))
    }

    pub fn has_directed_edges(&self) -> bool {
        self.edge_attrs.iter().any(|edges| {
            edges
                .values()
                .any(|attrs| attrs.flow != fabric_model::internal_topology::EdgeFlow::Both)
        })
    }

    pub fn from_rows(rows: &[TermRows], root: i64) -> Result<LocalGraphs> {
        Self::build_rows(Cow::Borrowed(rows), root, None)
    }

    /// Consume each term's input rows after composing the term in parent-first order.
    pub fn from_owned_rows(rows: Vec<TermRows>, root: i64) -> Result<LocalGraphs> {
        Self::build_rows(Cow::Owned(rows), root, None)
    }

    /// Compose ordinary chain rows from the packed table during the two existing graph sweeps.
    pub fn from_physical_model(
        model: &fabric_model::normalized::Model,
        graph: &TermGraphs,
    ) -> Result<Self> {
        let root = i64::from(model.root.0);
        if model.terms.values().any(|term| term.variant_of.is_some()) {
            return Self::from_owned_rows(rows_from_model(model, graph)?, root);
        }
        let mut borrowed = BorrowedChainRows {
            table: graph.packed("tg_chain"),
            ranges: BTreeMap::new(),
        };
        let rows =
            model_rows_with_chains(model, graph, LogicalIncidence::Omit, Some(&mut borrowed))?;
        Self::build_rows(Cow::Owned(rows), root, Some(&borrowed))
    }

    fn build_rows(
        mut rows: Cow<'_, [TermRows]>,
        root: i64,
        borrowed: Option<&BorrowedChainRows<'_>>,
    ) -> Result<LocalGraphs> {
        let mut ids = BTreeMap::new();
        for (i, r) in rows.iter().enumerate() {
            ensure!(ids.insert(r.id, i).is_none(), "term {} appears twice", r.id);
        }
        let Some(&root_id) = ids.get(&root) else {
            bail!("the root term {root} has no rows");
        };
        for r in rows.iter() {
            for c in &r.cells {
                ensure!(
                    ids.contains_key(c),
                    "a cell of term {} places unknown term {c}",
                    r.id
                );
            }
        }
        // Parents before children (Kahn over the cell edges).
        let mut parents = vec![0usize; rows.len()];
        for r in rows.iter() {
            for c in &r.cells {
                parents[ids[c]] += 1;
            }
        }
        let mut order = Vec::new();
        let mut ready: Vec<usize> = (0..rows.len()).filter(|&i| parents[i] == 0).collect();
        while let Some(t) = ready.pop() {
            order.push(t);
            for c in &rows[t].cells {
                let ci = ids[c];
                parents[ci] -= 1;
                if parents[ci] == 0 {
                    ready.push(ci);
                }
            }
        }
        ensure!(
            order.len() == rows.len(),
            "the cells of the terms are cyclic"
        );

        let n_terms = rows.len();
        let mut demand: Vec<BoundaryDemand> =
            (0..n_terms).map(|_| BoundaryDemand::default()).collect();
        let mut out = LocalGraphs {
            terms: vec![LocalGraph::default(); n_terms],
            root: root_id,
            ids: ids.clone(),
            info: vec![Vec::new(); n_terms],
            port_keys: vec![Vec::new(); n_terms],
            cell_at: vec![Vec::new(); n_terms],
            members: vec![Vec::new(); n_terms],
            cell_names: vec![Vec::new(); n_terms],
            run_name_indexes: Default::default(),
            cell_child: vec![Vec::new(); n_terms],
            own_vertices: vec![0; n_terms],
            link_names: vec![BTreeMap::new(); n_terms],
            name_runs: vec![Vec::new(); n_terms],
            spans: vec![ChainSpans::default(); n_terms],
            forwarding_ids: vec![0; n_terms],
            alias_edges: vec![0..0; n_terms],
            vertex_aliases: vec![BTreeMap::new(); n_terms],
            groups: vec![Vec::new(); n_terms],
            edge_attrs: vec![BTreeMap::new(); n_terms],
            conductors: vec![BTreeMap::new(); n_terms],
            cable_trace: vec![None; n_terms],
            internal_switches: vec![BTreeMap::new(); n_terms],
            protocol_runs: vec![Vec::new(); n_terms],
            fallbacks: Fallbacks::default(),
        };
        for &t in &order {
            let r = match &mut rows {
                Cow::Borrowed(rows) => Cow::Borrowed(&rows[t]),
                Cow::Owned(rows) => Cow::Owned(std::mem::take(&mut rows[t])),
            };
            out.conductors[t] = r.conductors.clone();
            out.cable_trace[t] = r.cable_trace.clone();
            out.internal_switches[t] = r.internal_switches.clone();
            let own = r.vertices.len() as u32;
            let own_by_pin: BTreeMap<u32, u32> = r
                .vertices
                .iter()
                .filter_map(|v| v.pin.map(|p| (p, v.idx)))
                .collect();

            // The chain edge sets: runs as stored, explicit rows as runs of one. A run whose
            // ends move below their first cell is listed link by link (counted).
            let mut pending: Vec<Pending> = Vec::new();
            let end_of = |end: &InternalEnd| match end {
                InternalEnd::Vertex(vertex) => Aff {
                    own: true,
                    vertex: Some(*vertex),
                    ..Aff::default()
                },
                InternalEnd::Terminal(end) => aff_of(&run_end(end)),
            };
            for run in &r.scoped_forwarding {
                let end = |stored: &RunEnd| {
                    let mut endpoint = aff_of(stored);
                    endpoint.kind = SlotKind::Vertex;
                    endpoint
                };
                for stored in [&run.a, &run.b]
                    .into_iter()
                    .filter(|end| end.path.is_empty())
                {
                    let (first, last) =
                        extent(stored.pin, stored.vstep, stored.vouter, run.n, run.outer);
                    ensure!(
                        first >= 0 && last < i64::from(own),
                        "term {}: forwarding names an absent own vertex",
                        r.id
                    );
                }
                pending.push(Pending {
                    a: end(&run.a),
                    b: end(&run.b),
                    n: run.n,
                    outer: run.outer,
                    link: None,
                    l_step: 0,
                    l_outer: 0,
                    attrs: EdgeAttrs::default(),
                    lane: (0, 0, 0),
                });
            }
            for edge in &r.internal_edges {
                pending.push(Pending {
                    a: end_of(&edge.a),
                    b: end_of(&edge.b),
                    n: 1,
                    outer: 1,
                    link: None,
                    l_step: 0,
                    l_outer: 0,
                    attrs: edge.attrs.clone(),
                    lane: (0, 0, 0),
                });
            }
            fn listed(pending: &mut Vec<Pending>, c: &ChainRow) {
                pending.push(Pending {
                    a: aff_of(&run_end(&c.a)),
                    b: aff_of(&run_end(&c.b)),
                    n: 1,
                    outer: 1,
                    link: Some(c.link as i64),
                    l_step: 0,
                    l_outer: 0,
                    attrs: c.attrs.clone(),
                    lane: (i64::from(c.lane), 0, 0),
                });
            }
            for c in &r.chains {
                listed(&mut pending, c);
            }
            // Stored chain endpoints are needed during the bounds sweep and again after
            // numbering. Project each run as it is read instead of retaining a second copy.
            let edges = || {
                let runs = r
                    .chain_runs
                    .iter()
                    .cloned()
                    .map(|run| Ok(Cow::Owned(Pending::from_chain(run))));
                let held = borrowed
                    .into_iter()
                    .flat_map(|rows| rows.for_term(r.id))
                    .map(|row| ordinary_chain(row).map(|run| Cow::Owned(Pending::from_chain(run))));
                pending
                    .iter()
                    .map(|p| Ok(Cow::Borrowed(p)))
                    .chain(runs)
                    .chain(held)
            };
            // The domain members: the product of a cell range per level and a pin range.
            struct Member {
                first: Vec<i64>,
                last: Vec<i64>,
                pin: i64,
                pin_last: i64,
                kind: Kind,
                domain: Domain,
                weight: u64,
                protocol: String,
            }
            let mut members: Vec<Member> = Vec::new();
            for d in &r.domains {
                ensure!(
                    d.first.len() == d.last.len(),
                    "term {}: a domain row has {} first and {} last cells",
                    r.id,
                    d.first.len(),
                    d.last.len()
                );
                members.push(Member {
                    first: d.first.iter().map(|&c| i64::from(c)).collect(),
                    last: d.last.iter().map(|&c| i64::from(c)).collect(),
                    pin: i64::from(d.pin),
                    pin_last: i64::from(d.pin_last.max(d.pin)),
                    kind: d.kind,
                    domain: d.domain,
                    weight: d.weight,
                    protocol: d.protocol.clone(),
                });
            }

            // Keep affine bands for overlapping cell spans at each depth.
            let mut boxes: Boxes = BTreeMap::new();
            let mut span_plan = SpanPlan::new(true);
            let (mut listed_edges, mut affine_edges, mut listed_units) = (0, 0, 0);
            for p in edges() {
                let p = p?;
                let listed = p.n == 1 && p.outer == 1;
                listed_edges += usize::from(listed);
                affine_edges += usize::from(!listed);
                listed_units += usize::from(listed && p.link.is_some());
                if p.link.is_some() {
                    span_plan.observe(SpanShape {
                        n: p.n as u64,
                        outer: p.outer as u64,
                        l_step: p.l_step,
                        l_outer: p.l_outer,
                        lane: p.lane,
                    });
                }
                for e in [&p.a, &p.b] {
                    if !e.own {
                        widen(&mut boxes, e, p.n, p.outer);
                    }
                }
            }
            for run in &r.ranked_chains {
                for end in &run.ends {
                    if let Some((pin, path)) = end.split_last() {
                        if path.is_empty() {
                            continue;
                        }
                        let bounds = |c: &AffN| -> Result<(i64, i64)> {
                            c.bounds(&run.dim)?.context("empty ranked chain axis")
                        };
                        let (lo, hi): (Vec<_>, Vec<_>) = path
                            .iter()
                            .map(bounds)
                            .collect::<Result<Vec<_>>>()?
                            .into_iter()
                            .unzip();
                        let step = path
                            .iter()
                            .map(|column| {
                                column
                                    .coef
                                    .iter()
                                    .zip(&run.dim)
                                    .filter(|(_, n)| **n > 1)
                                    .map(|(c, _)| c.unsigned_abs())
                                    .fold(0, cell_step_gcd)
                            })
                            .collect();
                        let (pmin, pmax) = bounds(pin)?;
                        widen_by(&mut boxes, SlotKind::Pin, lo, hi, step, pmin, pmax);
                    }
                }
            }
            for m in &members {
                if !m.first.is_empty() {
                    widen_by(
                        &mut boxes,
                        SlotKind::Pin,
                        m.first.clone(),
                        m.last.clone(),
                        m.first
                            .iter()
                            .zip(&m.last)
                            .map(|(a, b)| u64::from(a != b))
                            .collect(),
                        m.pin,
                        m.pin_last,
                    );
                }
            }
            let ports = std::mem::take(&mut demand[t]).into_ports();
            let alias = |key: &BoundaryPort| match key.slot {
                BoundarySlot::Pin(pin) => r
                    .vertex_aliases
                    .get(&End {
                        path: key.path.clone(),
                        pin,
                    })
                    .copied(),
                BoundarySlot::Vertex(_) => None,
            };
            for key in &ports {
                if alias(key).is_some() {
                    continue;
                }
                if let Some(&cell) = key.path.first() {
                    // A key under a cell this term does not have is a ghost (below).
                    if (cell as usize) >= r.cells.len() {
                        continue;
                    }
                    let at: Vec<i64> = key.path.iter().map(|&c| i64::from(c)).collect();
                    widen_by(
                        &mut boxes,
                        key.slot.kind(),
                        at.clone(),
                        at,
                        vec![0; key.path.len()],
                        i64::from(key.slot.index()),
                        i64::from(key.slot.index()),
                    );
                }
            }
            let mut groups: Vec<ProxyGroup> = Vec::new();
            let mut next_vertex = own;
            for ((depth, kind), spans) in boxes {
                let mut spans = spans.into_iter().peekable();
                let mut partitioned = Vec::new();
                while let Some((start, mut bands)) = spans.next() {
                    while spans.peek().is_some_and(|(first, _)| *first <= bands.last) {
                        let (_, connected) = spans.next().expect("the next bands exist");
                        for bounds in connected.spans.into_values() {
                            bands.insert(bounds);
                        }
                    }
                    partitioned.extend(bands.spans.into_values().map(|bounds| (start, bounds)));
                }
                for (scope_start, bounds) in partitioned {
                    let Bounds {
                        lo,
                        hi,
                        step,
                        pin_lo,
                        pin_hi,
                    } = bounds;
                    ensure!(
                        lo.iter().all(|&c| c >= 0)
                            && pin_lo >= 0
                            && (hi[0] as usize) < r.cells.len().max(1),
                        "term {} names a terminal outside its cells (cells {}, first level {}..={})",
                        r.id,
                        r.cells.len(),
                        lo[0],
                        hi[0]
                    );
                    // Every address in the merged families is congruent to the low endpoint
                    // modulo the gcd of its affine steps and the differences between bases.
                    // Keep the first axis dense: it selects the existing first-cell group.
                    let cell_step: Vec<u32> = step
                        .into_iter()
                        .enumerate()
                        .map(|(axis, step)| u32::try_from(if axis == 0 { 1 } else { step.max(1) }))
                        .collect::<std::result::Result<_, _>>()?;
                    let group = ProxyGroup {
                        kind,
                        scope_start: u32::try_from(scope_start)?,
                        depth,
                        base: next_vertex,
                        n: lo
                            .iter()
                            .zip(hi)
                            .zip(&cell_step)
                            .map(|((&l, h), &step)| (h - l) as u32 / step + 1)
                            .collect(),
                        cell_step,
                        lo: lo.into_iter().map(|c| c as u32).collect(),
                        pmin: pin_lo as u32,
                        np: (pin_hi - pin_lo + 1) as u32,
                    };
                    let end = u64::from(next_vertex) + group.size();
                    ensure!(
                        end < u64::from(u32::MAX),
                        "term {}: the proxy vertices overflow",
                        r.id
                    );
                    next_vertex = end as u32;
                    groups.push(group);
                }
            }
            // An end as `(base, step, outer)` over vertices.
            let vertices_of = |e: &Aff, n: i64, m: i64| -> Result<(i64, i64, i64)> {
                if let Some(vertex) = e.vertex {
                    return Ok((i64::from(vertex), 0, 0));
                }
                if e.own {
                    if e.kind == SlotKind::Vertex {
                        return Ok((e.pin, e.pin_step, e.pin_outer));
                    }
                    ensure!(
                        e.pin_step == 0 && e.pin_outer == 0,
                        "term {}: an own-terminal end moves",
                        r.id
                    );
                    let v = own_by_pin.get(&(e.pin as u32)).ok_or_else(|| {
                        anyhow::anyhow!("term {} has no vertex on pin {}", r.id, e.pin)
                    })?;
                    return Ok((i64::from(*v), 0, 0));
                }
                let g = proxy_group(
                    &groups,
                    e.comps.len(),
                    e.kind,
                    e.comps[0] as u32,
                    e.comps.get(1).map(|&c| c as u32),
                )
                .expect("every named end has a box");
                let strides = g.strides();
                let (mut base, mut step, mut outer) = (
                    i64::from(g.base) + (e.pin - i64::from(g.pmin)),
                    e.pin_step,
                    e.pin_outer,
                );
                for k in 0..e.comps.len() {
                    let cell_step = i64::from(g.cell_step[k]);
                    base += (e.comps[k] - i64::from(g.lo[k])) / cell_step * strides[k];
                    if n > 1 {
                        step += e.step[k] / cell_step * strides[k];
                    }
                    if m > 1 {
                        outer += e.outer[k] / cell_step * strides[k];
                    }
                }
                Ok((base, step, outer))
            };

            let mut g = LocalGraph {
                vertices: next_vertex,
                ..LocalGraph::default()
            };
            for (i, &(a, b)) in r.forwarding.iter().enumerate() {
                g.edges.push((a, b, i as u32));
            }
            g.edge_runs = r.forwarding_runs.clone();
            let forwarding_ids = r.forwarding.len() as u32
                + r.forwarding_runs
                    .iter()
                    .map(|e| (e.count * e.outer) as u32)
                    .sum::<u32>();
            let mut next = i64::from(forwarding_ids);
            // A local chain or domain box can use the same terminal that a parent addresses
            // through an internal vertex. Join its proxy to the one physical vertex.
            for (end, &vertex) in &r.vertex_aliases {
                if let Some(proxy) = end
                    .path
                    .first()
                    .and_then(|&first| {
                        proxy_group(
                            &groups,
                            end.path.len(),
                            SlotKind::Pin,
                            first,
                            end.path.get(1).copied(),
                        )
                    })
                    .and_then(|group| group.vertex(&end.path, end.pin))
                {
                    g.edges.push((vertex, proxy, u32::try_from(next)?));
                    next += 1;
                }
            }
            out.alias_edges[t] = forwarding_ids..u32::try_from(next)?;
            out.vertex_aliases[t] = r.vertex_aliases.clone();
            let scoped_edges: i64 = r
                .scoped_forwarding
                .iter()
                .map(|run| run.n * run.outer)
                .sum();
            out.forwarding_ids[t] =
                u32::try_from(next + scoped_edges + r.internal_edges.len() as i64)?;
            g.edges.reserve_exact(listed_edges);
            g.edge_runs.reserve_exact(affine_edges);
            g.units.reserve_exact(listed_units);
            let mut chain_spans = span_plan.build();
            for p in edges() {
                let p = p?;
                let a = vertices_of(&p.a, p.n, p.outer)?;
                let b = vertices_of(&p.b, p.n, p.outer)?;
                if p.n == 1 && p.outer == 1 {
                    g.edges.push((a.0 as u32, b.0 as u32, next as u32));
                    if let Some(link) = p.link {
                        g.units.push((next as u32, link as u64));
                    }
                } else {
                    g.edge_runs.push(EdgeRun {
                        count: p.n as u64,
                        outer: p.outer as u64,
                        a_base: a.0,
                        a_step: a.1,
                        a_outer: a.2,
                        b_base: b.0,
                        b_step: b.1,
                        b_outer: b.2,
                        id_base: next,
                        id_step: 1,
                        id_outer: p.n,
                        unit: p.link.map(|link| UnitKey {
                            base: link as u64,
                            step: p.l_step,
                            outer: p.l_outer,
                        }),
                    });
                }
                if let Some(link) = p.link {
                    chain_spans.push(ChainSpan {
                        id_base: next as u32,
                        n: p.n as u64,
                        outer: p.outer as u64,
                        link,
                        l_step: p.l_step,
                        l_outer: p.l_outer,
                        lane: p.lane,
                    });
                }
                if p.attrs != EdgeAttrs::default() {
                    out.edge_attrs[t].insert(next as u32, p.attrs.clone());
                }
                next += p.n * p.outer;
            }
            out.spans[t] = chain_spans.finish();
            for run in &r.ranked_chains {
                let endpoint = |end: &[AffN]| -> Result<AffN> {
                    let (pin, path) = end.split_last().context("ranked chain has no end pin")?;
                    let mut vertex = pin.clone();
                    if path.is_empty() {
                        ensure!(
                            pin.coef.iter().all(|&step| step == 0),
                            "term {}: an own-terminal end moves",
                            r.id
                        );
                        vertex.base =
                            i64::from(*own_by_pin.get(&(pin.base as u32)).with_context(|| {
                                format!("term {} has no vertex on pin {}", r.id, pin.base)
                            })?);
                        return Ok(vertex);
                    }
                    let group = proxy_group(
                        &groups,
                        path.len(),
                        SlotKind::Pin,
                        path[0].base as u32,
                        path.get(1).map(|c| c.base as u32),
                    )
                    .context("ranked chain end has no proxy box")?;
                    vertex.base += i64::from(group.base) - i64::from(group.pmin);
                    for (k, (column, stride)) in path.iter().zip(group.strides()).enumerate() {
                        let cell_step = i64::from(group.cell_step[k]);
                        vertex.base += (column.base - i64::from(group.lo[k])) / cell_step * stride;
                        for ((target, &step), &n) in
                            vertex.coef.iter_mut().zip(&column.coef).zip(&run.dim)
                        {
                            if n > 1 {
                                *target += step / cell_step * stride;
                            }
                        }
                    }
                    Ok(vertex)
                };
                let ranked = RankedEdgeRun {
                    dim: run.dim.clone(),
                    a: endpoint(&run.ends[0])?,
                    b: endpoint(&run.ends[1])?,
                    id_base: u32::try_from(next)?,
                    unit: run.link.clone(),
                    lane: run.lane.clone(),
                };
                next += i64::try_from(ranked.count())?;
                u32::try_from(next)?;
                g.ranked_edges.push(ranked);
            }
            for v in &r.vertices {
                if v.switching {
                    g.weights.push((v.idx, KIND_SWITCH, 0, 1));
                }
            }
            for m in &members {
                if m.first.is_empty() {
                    // The declaring term's own terminals: one weight per pin.
                    for pin in m.pin..=m.pin_last {
                        let v = *own_by_pin.get(&(pin as u32)).ok_or_else(|| {
                            anyhow::anyhow!("term {} has no vertex on pin {pin}", r.id)
                        })?;
                        g.weights.push((v, m.kind, m.domain, m.weight));
                        if !m.protocol.is_empty() {
                            out.protocol_runs[t].push((v, Vec::new(), m.protocol.clone()));
                        }
                    }
                    continue;
                }
                let grp = proxy_group(
                    &groups,
                    m.first.len(),
                    SlotKind::Pin,
                    m.first[0] as u32,
                    m.first.get(1).map(|&c| c as u32),
                )
                .expect("every member has a box");
                let strides = grp.strides();
                let mut base = i64::from(grp.base) + (m.pin - i64::from(grp.pmin));
                let mut dims: Vec<(u64, i64)> = Vec::new();
                for k in 0..m.first.len() {
                    base += (m.first[k] - i64::from(grp.lo[k])) / i64::from(grp.cell_step[k])
                        * strides[k];
                    let count = (m.last[k] - m.first[k] + 1) as u64;
                    if count > 1 {
                        dims.push((count, strides[k]));
                    }
                }
                let pins = (m.pin_last - m.pin + 1) as u64;
                if pins > 1 {
                    dims.push((pins, 1));
                }
                // The innermost dimension is the run; the other dimensions are its stated outer
                // dimensions (one pair of count and step per level of the path): one run.
                let (count, step) = dims.pop().unwrap_or((1, 0));
                let outer: Vec<(u64, i64)> = dims.iter().rev().copied().collect();
                g.weight_runs.push(WeightRun {
                    base,
                    step,
                    count,
                    kind: m.kind,
                    domain: m.domain,
                    each: m.weight,
                    outer,
                });
                if !m.protocol.is_empty() {
                    let mut all = dims.clone();
                    all.push((count, step));
                    out.protocol_runs[t].push((
                        base as u32,
                        all.iter().map(|&(n, st)| (n as u32, st as u32)).collect(),
                        m.protocol.clone(),
                    ));
                }
            }
            // Ports: the vertex of each exported key. A key that names nothing in this term (a
            // pin its part does not have, a cell it does not have) is a ghost: an isolated
            // vertex, so that the port list stays the union over the parents.
            let mut ghosts = 0u32;
            for key in &ports {
                let v = alias(key).or_else(|| {
                    if key.path.is_empty() {
                        match key.slot {
                            BoundarySlot::Pin(pin) => own_by_pin.get(&pin).copied(),
                            BoundarySlot::Vertex(vertex) => (vertex < own).then_some(vertex),
                        }
                    } else {
                        proxy_group(
                            &groups,
                            key.path.len(),
                            key.slot.kind(),
                            key.path[0],
                            key.path.get(1).copied(),
                        )
                        .and_then(|g| g.vertex(&key.path, key.slot.index()))
                    }
                });
                g.ports.push(v.unwrap_or_else(|| {
                    ghosts += 1;
                    next_vertex + ghosts - 1
                }));
            }
            g.vertices = next_vertex + ghosts;

            // Children: the cells of one child term are one placement.
            let mut placement_of: BTreeMap<i64, usize> = BTreeMap::new();
            let mut cell_at = Vec::new();
            let mut members_of: Vec<Vec<u32>> = Vec::new();
            for (cell, child) in r.cells.iter().enumerate() {
                let p = *placement_of.entry(*child).or_insert_with(|| {
                    members_of.push(Vec::new());
                    members_of.len() - 1
                });
                cell_at.push((p, members_of[p].len() as u64));
                members_of[p].push(cell as u32);
                if p == g.children.len() {
                    g.children.push(Placement {
                        term: ids[child],
                        cells: 0,
                        runs: Vec::new(),
                    });
                }
            }
            for (p, cells) in members_of.iter().enumerate() {
                g.children[p].cells = cells.len() as u64;
            }
            out.members[t] = members_of;
            // The demand of the children: under every cell of a box's first level, every sub-path
            // of the box and every pin.
            for grp in &groups {
                for c0 in grp.lo[0]..grp.lo[0] + grp.n[0] {
                    let ci = ids[&r.cells[c0 as usize]];
                    let mut sub: Vec<u32> = grp.lo[1..].to_vec();
                    loop {
                        demand[ci].insert(&sub, grp.kind, grp.pmin..grp.pmin + grp.np);
                        // The next sub-path, odometer style over levels 1..depth.
                        let mut k = grp.depth - 1;
                        loop {
                            if k == 0 {
                                break;
                            }
                            let at = (sub[k - 1] - grp.lo[k]) / grp.cell_step[k];
                            if at + 1 < grp.n[k] {
                                sub[k - 1] += grp.cell_step[k];
                                break;
                            }
                            sub[k - 1] = grp.lo[k];
                            k -= 1;
                        }
                        if k == 0 {
                            break;
                        }
                    }
                }
            }
            out.info[t] = r
                .vertices
                .iter()
                .map(|v| VertexInfo {
                    physical_kind: v.physical_kind,
                    pin: v.pin,
                    pin_name: v.pin_name.clone(),
                    tier: v.tier,
                    class: if v.physical_kind == PhysicalKind::Crossbar
                        && v.class == VClass::Unclassified
                        && ports.iter().any(|key| {
                            key.path.is_empty() && key.slot == BoundarySlot::Vertex(v.idx)
                        }) {
                        VClass::Blocked
                    } else {
                        v.class
                    },
                    node: v.node,
                    proxy: false,
                })
                .collect();
            out.terms[t] = g;
            out.port_keys[t] = ports;
            out.cell_at[t] = cell_at;
            out.cell_names[t] = (0..r.cells.len())
                .map(|i| match r.cell_names.get(i) {
                    Some(n) if !n.is_empty() => n.clone(),
                    _ => i.to_string(),
                })
                .collect();
            out.cell_child[t] = r.cells.iter().map(|c| ids[c]).collect();
            out.own_vertices[t] = own;
            for l in &r.link_names {
                out.link_names[t].insert(l.name.clone(), (l.link, l.passive));
            }
            out.name_runs[t] = r.link_name_runs.clone();
            out.groups[t] = groups;
        }
        drop(rows);
        // Second pass: wires, now that every child's ports are fixed.
        for t in 0..n_terms {
            for (p, cells) in out.members[t].iter().enumerate() {
                let child = out.terms[t].children[p].term;
                let keys = &out.port_keys[child];
                let groups = &out.groups[t];
                let wires = cells.iter().map(|&cell| {
                    keys.iter()
                        .map(|k| {
                            proxy_group(
                                groups,
                                1 + k.path.len(),
                                k.slot.kind(),
                                cell,
                                k.path.first().copied(),
                            )
                            .and_then(|g| {
                                g.vertex_on(
                                    std::iter::once(cell).chain(k.path.iter().copied()),
                                    1 + k.path.len(),
                                    k.slot.index(),
                                )
                            })
                            .map(i64::from)
                        })
                        .collect()
                });
                out.terms[t].children[p].runs = compress(wires);
            }
        }
        Ok(out)
    }

    /// What the own vertices of one placement of `term` are, by kind, tier and class: the counts
    /// a reader multiplies by the placements of the term (`info` sums them over the model).
    pub fn own_counts(&self, term: TermId) -> OwnCounts {
        let mut c = OwnCounts::default();
        for v in &self.info[term] {
            if v.pin.is_some() {
                c.ports += 1;
            } else {
                c.crossbars += 1;
            }
            match v.tier {
                Some(TierRole::Leaf) => c.leaf += 1,
                Some(TierRole::Spine) => c.spine += 1,
                Some(TierRole::Core) => c.core += 1,
                _ => {}
            }
            match v.class {
                VClass::Endpoint => c.endpoints += 1,
                VClass::Blocked => c.blocked += 1,
                VClass::Switching => c.switching += 1,
                _ => {}
            }
        }
        c
    }

    /// Components counted in physical vertices, ignoring the stand-ins used by placement wires.
    pub fn physical_components(&self) -> Summary {
        Engine::default().summarize(&self.physical_terms(), self.root, &[])
    }

    /// Total of one weight in the closed root. In the absence of root boundary ports,
    /// connectivity only distributes the weights among closed components.
    pub fn closed_weight_total(&self, kind: Kind, domain: Domain) -> Result<Option<u128>> {
        if !self.terms[self.root].ports.is_empty() {
            return Ok(None);
        }
        fn total(
            terms: &[LocalGraph],
            term: TermId,
            kind: Kind,
            domain: Domain,
            memo: &mut [Option<u128>],
        ) -> Option<u128> {
            if let Some(held) = memo[term] {
                return Some(held);
            }
            let graph = &terms[term];
            let explicit = graph
                .weights
                .iter()
                .filter(|&&(_, k, d, _)| (k, d) == (kind, domain))
                .try_fold(0u128, |sum, &(_, _, _, count)| {
                    sum.checked_add(u128::from(count))
                })?;
            let local = graph
                .weight_runs
                .iter()
                .filter(|run| (run.kind, run.domain) == (kind, domain))
                .try_fold(explicit, |sum, run| {
                    let run_weight = run.outer.iter().try_fold(
                        u128::from(run.count) * u128::from(run.each),
                        |count, &(copies, _)| count.checked_mul(u128::from(copies)),
                    )?;
                    sum.checked_add(run_weight)
                })?;
            let held = graph.children.iter().try_fold(local, |sum, child| {
                let copies = child.runs.iter().map(|run| u128::from(run.len)).sum();
                let child_weight = total(terms, child.term, kind, domain, memo)?;
                sum.checked_add(child_weight.checked_mul(copies)?)
            })?;
            memo[term] = Some(held);
            Some(held)
        }

        total(
            &self.terms,
            self.root,
            kind,
            domain,
            &mut vec![None; self.terms.len()],
        )
        .map(Some)
        .context("closed term graph weight exceeds its cardinality representation")
    }

    /// Terms weighted by owned physical vertices, for before-and-after component reports.
    pub fn physical_terms(&self) -> Vec<LocalGraph> {
        let mut terms = self.terms.clone();
        for (term, &owned) in terms.iter_mut().zip(&self.own_vertices) {
            term.weights
                .extend((0..owned).map(|vertex| (vertex, KIND_VERTEX, 0, 1)));
        }
        terms
    }

    /// Keep the exact placed aliases and mark incidences without crossing an
    /// edge. Ports demanded solely by a conservative boundary box stay idle.
    fn alias_incidence_terms(&self, cabled: Kind, other: Option<Kind>) -> Vec<LocalGraph> {
        let mut terms = self.terms.clone();
        for (index, term) in terms.iter_mut().enumerate() {
            term.weights.clear();
            term.weight_runs.clear();
            let kind_of = |id| self.is_cable(index, id).then_some(cabled).or(other);
            term.edges.retain(|&(a, b, id)| {
                if self.is_alias_edge(index, id) {
                    return true;
                }
                if let Some(kind) = kind_of(id) {
                    term.weights.extend([(a, kind, 0, 1), (b, kind, 0, 1)]);
                }
                false
            });
            for edge in term.edge_runs.drain(..) {
                if let Some(kind) = kind_of(edge.id_base as u32) {
                    term.weight_runs.extend(edge.incidence_weights(kind, 0, 1));
                }
            }
            for edge in term.ranked_edges.drain(..) {
                term.weight_runs.extend(edge.weights(cabled, 0, 1));
            }
        }
        terms[self.root].ports.clear();
        terms
    }

    /// Return authored cell indices in the native elaborator's text order. Saved
    /// placements can use numeric coordinates even when e.g. [10] preceded [2].
    pub fn authored_cell_order(&self, term: TermId) -> Option<Vec<usize>> {
        use fabric_verilog::identity::{cell_segments, elaborated_local_name};
        let names = &self.cell_names[term];
        if names.len() != self.cell_child[term].len() {
            return None;
        }
        let mut ordered = Vec::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            ordered.push((elaborated_local_name(&cell_segments(name).ok()?)?, index));
        }
        ordered.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        if ordered.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return None;
        }
        Some(ordered.into_iter().map(|(_, i)| i).collect())
    }
    /// For each physical NIC, count its incident non-alias edges and verify the
    /// domain memberships on the same physical vertex. Multiple strands can
    /// raise the edge count, so a count above one leaves the proof open.
    pub fn pendant_nic_domain_membership(&self) -> Option<u128> {
        if let Some(count) = pendant::membership(self) {
            return Some(count);
        }
        const NIC: Kind = 4;
        const INCIDENT: Kind = 5;
        const OWN: Kind = 6;
        let mut aliases = self.alias_incidence_terms(INCIDENT, Some(INCIDENT));
        for (id, term) in aliases.iter_mut().enumerate() {
            for (vertex, info) in self.info[id][..self.own_vertices[id] as usize]
                .iter()
                .enumerate()
            {
                term.weights.push((vertex as u32, OWN, 0, 1));
                if super::network::is_compute_nic(info.class, info.node, info.pin) {
                    term.weights.push((vertex as u32, NIC, 0, 1));
                }
            }
            term.weights.extend(
                self.terms[id]
                    .weights
                    .iter()
                    .copied()
                    .filter(|&(_, kind, _, _)| kind == KIND_ENDPOINT),
            );
            term.weight_runs.extend(
                self.terms[id]
                    .weight_runs
                    .iter()
                    .filter(|run| run.kind == KIND_ENDPOINT)
                    .cloned(),
            );
        }
        let census = Engine::default().summarize(&aliases, self.root, &[]);
        let mut members = 0u128;
        for (weights, copies) in census.closed_by_counts {
            let nics = weights.get(&(NIC, 0)).copied().unwrap_or_default();
            let marked: u128 = weights
                .iter()
                .filter(|((kind, _), _)| *kind == KIND_ENDPOINT)
                .map(|(_, weight)| *weight)
                .sum();
            if nics > 1
                || marked > nics
                || (nics == 1 && weights.get(&(OWN, 0)) != Some(&1))
                || (nics == 1 && weights.get(&(INCIDENT, 0)).is_some_and(|&n| n > 1))
            {
                return None;
            }
            members = members.checked_add(marked.checked_mul(copies)?)?;
        }
        Some(members)
    }

    /// Return the local switch port IDs that meet a real cable in any
    /// placement of each selected effective term.
    pub(crate) fn attached_switch_ports_of(
        &self,
        switches: &BTreeSet<TermId>,
    ) -> Result<BTreeMap<TermId, BTreeSet<u32>>> {
        const CABLED: Kind = 5;
        const PORT: Kind = 6;
        let mut terms = self.alias_incidence_terms(CABLED, None);
        let mut keys = Vec::new();
        for &term in switches {
            for (vertex, info) in self.info[term][..self.own_vertices[term] as usize]
                .iter()
                .enumerate()
            {
                if info.physical_kind == PhysicalKind::Port
                    && info.class == VClass::Switching
                    && info.node == PortNode::Plain
                {
                    terms[term]
                        .weights
                        .push((vertex as u32, PORT, u32::try_from(keys.len())?, 1));
                    keys.push((term, vertex as u32));
                }
            }
        }
        let mut attached = BTreeMap::<_, BTreeSet<_>>::new();
        for counts in Engine::default()
            .summarize(&terms, self.root, &[])
            .closed_by_counts
            .keys()
        {
            if !counts.contains_key(&(CABLED, 0)) {
                continue;
            }
            for &(kind, id) in counts.keys() {
                if kind == PORT {
                    let (term, vertex) = keys[id as usize];
                    attached.entry(term).or_default().insert(vertex);
                }
            }
        }
        Ok(attached)
    }

    /// Fold physical incidences into terminal aliases. Count each attached NIC
    /// once regardless of strands, and retain separate unattached NICs.
    pub fn inferred_nic_incidence(&self) -> InferredNicIncidence {
        const NIC: Kind = 4;
        const CABLED: Kind = 5;
        const OTHER: Kind = 6;
        let mut terms = self.alias_incidence_terms(CABLED, Some(OTHER));
        for (index, term) in terms.iter_mut().enumerate() {
            term.weights
                .extend(
                    self.info[index]
                        .iter()
                        .enumerate()
                        .filter_map(|(vertex, info)| {
                            super::network::is_compute_nic(info.class, info.node, info.pin)
                                .then_some((vertex as u32, NIC, 0, 1))
                        }),
                );
        }
        let aliases = Engine::default().summarize(&terms, self.root, &[]);
        let mut incidence = InferredNicIncidence::default();
        for (counts, copies) in aliases.closed_by_counts {
            let nics = counts.get(&(NIC, 0)).copied().unwrap_or_default() * copies;
            if counts.contains_key(&(CABLED, 0)) {
                incidence.attached += nics;
            } else {
                incidence.unattached += nics;
                incidence.unattached_with_other_edges |=
                    nics > 0 && counts.contains_key(&(OTHER, 0));
            }
        }
        incidence
    }

    /// Degrees of the owned physical vertices. Placement wires and aliases unify alternative
    /// addresses of a terminal while each real edge contributes one incidence at each end.
    pub fn physical_degrees(&self, strands: &[Option<u64>]) -> Result<PhysicalDegrees> {
        self.physical_degree_tally(strands, false)
    }

    /// All occupied ordinary switch ports have the same physical adjacency degree.
    /// This sufficient condition proves uniform degree within each authored tier.
    pub fn uniform_cabled_switch_degree(&self) -> Result<bool> {
        Ok(self
            .physical_degree_tally(&[], true)?
            .uniform_cabled_switch_degree())
    }

    /// Prove ordinary switch degree when every typed cable and closed class has the same
    /// strand width. The class counts must cover the held chain lanes in each closing term.
    pub fn uniform_cabled_switch_degree_from_closed_classes(
        &self,
        stored: &crate::model_store::StoredModel,
    ) -> Result<Option<bool>> {
        use crate::build::routes::CableTypeRow;
        use fabric_model::{normalized::Table, CableMedium};

        let mut width = None;
        for (key, row) in &stored.model.rows {
            if key.table != Table::CableTypes {
                continue;
            }
            let ty: CableTypeRow = serde_json::from_value(row.clone())?;
            let strands = u64::from(ty.lane_positions);
            if ty.medium != CableMedium::Fiber
                || ty.harness.is_some()
                || ty.binary_map.is_some()
                || strands == 0
                || width
                    .replace(strands)
                    .is_some_and(|previous| previous != strands)
            {
                return Ok(None);
            }
        }
        let Some(width) = width else { return Ok(None) };
        let mut classes = BTreeSet::new();
        for row in stored.graph.packed("tg_link").iter() {
            for (class, _, strands) in row.link_items()? {
                if u64::try_from(strands).ok() != Some(width) || !classes.insert(class) {
                    return Ok(None);
                }
            }
        }
        let mut expected = BTreeMap::<i64, u128>::new();
        let mut seen = BTreeSet::new();
        for row in stored.graph.packed("tg_closed").iter() {
            for (term, class, lanes) in row.closed_items()? {
                if lanes <= 0 || !classes.contains(&class) || !seen.insert((term, class)) {
                    return Ok(None);
                }
                *expected.entry(term).or_default() += lanes as u128;
            }
        }
        if expected.is_empty() {
            return Ok(None);
        }
        for (&term, &index) in &self.ids {
            let lanes = self.spans[index]
                .views()
                .map(|span| u128::from(span.n) * u128::from(span.outer))
                .sum::<u128>()
                + self.terms[index]
                    .ranked_edges
                    .iter()
                    .map(|run| u128::from(run.count()))
                    .sum::<u128>();
            if expected.remove(&term).unwrap_or_default() != lanes {
                return Ok(None);
            }
        }
        if !expected.is_empty() {
            return Ok(None);
        }
        let widths = vec![Some(width); self.terms.len()];
        Ok(Some(
            self.physical_degree_tally(&widths, true)?
                .uniform_cabled_switch_degree(),
        ))
    }

    /// Fold degrees for each owned fabric switch port through its placement aliases.
    /// A cabled port needs exactly one closed attachment before strand weights can count
    /// GraphIR adjacency edges without sharing an edge identity with another attachment.
    pub fn cabled_switch_port_degrees(&self) -> Result<Option<CabledPortDegrees>> {
        use degree_incidence::{CABLED, DEGREE, SWITCH_PORT};
        const OWNER: Kind = 11;
        let mut terms = self.physical_degree_terms(&[], true)?;
        let mut slots = Vec::new();
        for (term, graph) in terms.iter_mut().enumerate() {
            let mut owners = Vec::new();
            for &(vertex, kind, domain, _) in &graph.weights {
                if (kind, domain) == SWITCH_PORT && vertex < self.own_vertices[term] {
                    let slot = Domain::try_from(slots.len())?;
                    slots.push((term, vertex));
                    owners.push((vertex, OWNER, slot, 1));
                }
            }
            graph.weights.extend(owners);
        }
        terms[self.root].ports.clear();
        let summary = Engine::default().summarize(&terms, self.root, &[]);
        let mut degrees = CabledPortDegrees::new();
        for (counts, copies) in summary.closed_by_counts {
            if !counts.contains_key(&SWITCH_PORT) || !counts.contains_key(&CABLED) {
                continue;
            }
            let mut owners = counts.iter().filter(|((kind, _), _)| *kind == OWNER);
            let Some(((_, slot), 1)) = owners.next() else {
                return Ok(None);
            };
            if owners.next().is_some()
                || counts.get(&CABLED) != Some(&1)
                || counts.get(&(KIND_VERTEX, 0)) != Some(&1)
            {
                return Ok(None);
            }
            let Some(degree) = counts.get(&DEGREE).copied().filter(|&degree| degree != 0) else {
                return Ok(None);
            };
            *degrees
                .entry(slots[*slot as usize])
                .or_default()
                .entry(u64::try_from(degree)?)
                .or_default() += copies;
        }
        Ok(Some(degrees))
    }

    fn physical_degree_terms(
        &self,
        strands: &[Option<u64>],
        classify_switches: bool,
    ) -> Result<Vec<LocalGraph>> {
        use degree_incidence::{CABLED, DEGREE, MEMBER, SWITCH_PORT, TERMINAL};
        let physical = (KIND_VERTEX, 0);
        let mut terms = self.physical_terms();
        for (index, term) in terms.iter_mut().enumerate() {
            let mut cable_weights = BTreeMap::new();
            let preset = strands.get(index).copied().flatten();
            let const_segments = if preset.is_none() {
                let mut const_units = BTreeSet::new();
                for span in self.spans[index].views() {
                    if span.l_step == 0 && span.l_outer == 0 {
                        if let Ok(unit) = u64::try_from(span.link) {
                            const_units.insert(unit);
                        }
                    }
                }
                for edge in &term.ranked_edges {
                    if edge.unit.coef.iter().all(|&step| step == 0) {
                        if let Ok(unit) = u64::try_from(edge.unit.base) {
                            const_units.insert(unit);
                        }
                    }
                }
                (!const_units.is_empty()).then(|| self.unit_segments_for(index, &const_units))
            } else {
                None
            };
            let segments_strands = |unit: i64| -> Option<u64> {
                let unit = u64::try_from(unit).ok()?;
                let segments = const_segments.as_ref()?.get(&unit)?;
                let mut factors = segments.iter().map(|part| {
                    self.cable_trace[part.term]
                        .as_ref()
                        .map(|facts| u64::from(facts.strands))
                });
                let factor = factors.next()??;
                factors.all(|other| other == Some(factor)).then_some(factor)
            };
            for span in self.spans[index].views() {
                let each = preset
                    .or_else(|| {
                        if span.l_step == 0 && span.l_outer == 0 {
                            segments_strands(span.link)
                        } else {
                            self.span_strands(index, &span)
                        }
                    })
                    .with_context(|| {
                        format!(
                            "term {index} has no strand count for its closed cable run at edge {}",
                            span.id_base
                        )
                    })?;
                cable_weights.insert(span.id_base, each);
            }
            term.weights.retain_mut(|(_, kind, domain, _)| {
                let kept = (*kind, *domain) == physical;
                if matches!(*kind, KIND_ENDPOINT | KIND_SOURCE) {
                    (*kind, *domain) = MEMBER;
                    true
                } else {
                    kept
                }
            });
            term.weight_runs.retain_mut(|run| {
                if matches!(run.kind, KIND_ENDPOINT | KIND_SOURCE) {
                    (run.kind, run.domain) = MEMBER;
                    true
                } else {
                    false
                }
            });
            term.weights
                .extend(
                    self.info[index]
                        .iter()
                        .enumerate()
                        .filter_map(|(vertex, info)| {
                            (info.physical_kind == PhysicalKind::Terminal).then_some((
                                vertex as u32,
                                TERMINAL.0,
                                TERMINAL.1,
                                1,
                            ))
                        }),
                );
            if classify_switches {
                term.weights
                    .extend(
                        self.info[index]
                            .iter()
                            .enumerate()
                            .filter_map(|(vertex, info)| {
                                (info.physical_kind == PhysicalKind::Port
                                    && info.node == PortNode::Plain
                                    && info.class == VClass::Switching)
                                    .then_some((vertex as u32, SWITCH_PORT.0, SWITCH_PORT.1, 1))
                            }),
                    );
            }
            term.edges.retain(|&(a, b, id)| {
                if self.is_alias_edge(index, id) {
                    return true;
                }
                let cable = cable_weights.get(&id).copied();
                if classify_switches && cable.is_some() {
                    term.weights
                        .extend([(a, CABLED.0, CABLED.1, 1), (b, CABLED.0, CABLED.1, 1)]);
                }
                let each = cable.unwrap_or(1);
                term.weights
                    .extend([(a, DEGREE.0, DEGREE.1, each), (b, DEGREE.0, DEGREE.1, each)]);
                false
            });
            for edge in term.ranked_edges.drain(..) {
                let each = preset
                    .or_else(|| {
                        if edge.unit.coef.iter().all(|&step| step == 0) {
                            segments_strands(edge.unit.base)
                        } else {
                            self.span_strands_for_unit(
                                index,
                                &edge.dim,
                                edge.unit.base,
                                &edge.unit.coef,
                            )
                        }
                    })
                    .with_context(|| {
                        format!(
                            "term {index} has no strand count for its ranked cable run at edge {}",
                            edge.id_base
                        )
                    })?;
                term.weight_runs
                    .extend(edge.weights(DEGREE.0, DEGREE.1, each));
                if classify_switches {
                    term.weight_runs.extend(edge.weights(CABLED.0, CABLED.1, 1));
                }
            }
            for edge in term.edge_runs.drain(..) {
                let cable = cable_weights.get(&(edge.id_base as u32)).copied();
                if classify_switches && cable.is_some() {
                    term.weight_runs
                        .extend(edge.incidence_weights(CABLED.0, CABLED.1, 1));
                }
                let each = cable.unwrap_or(1);
                term.weight_runs
                    .extend(edge.incidence_weights(DEGREE.0, DEGREE.1, each));
            }
        }
        Ok(terms)
    }

    /// Add a proven uniform external degree to the owned port of each device
    /// definition before composing the placement aliases of its internal edges.
    pub(super) fn degrees_with_cable_pins(
        &self,
        pins: &BTreeMap<(fabric_model::normalized::TermKey, u32), u64>,
    ) -> Result<Option<PhysicalDegrees>> {
        let mut terms = self.physical_degree_terms(&[], true)?;
        let mut seen = BTreeSet::new();
        let (kind, domain) = degree_incidence::DEGREE;
        for (&id, &term) in &self.ids {
            let key = fabric_model::normalized::TermKey(u32::try_from(id)?);
            for (index, vertex) in self.info[term].iter().enumerate() {
                let Some(pin) = vertex.pin else {
                    continue;
                };
                let Some(&degree) = pins.get(&(key, pin)) else {
                    continue;
                };
                if vertex.physical_kind != PhysicalKind::Port || vertex.node != PortNode::Plain {
                    continue;
                }
                if index >= self.own_vertices[term] as usize || !seen.insert((key, pin)) {
                    return Ok(None);
                }
                let index = u32::try_from(index)?;
                let weights = &mut terms[term].weights;
                weights.push((index, kind, domain, degree));
                let (kind, domain) = degree_incidence::CABLED;
                weights.push((index, kind, domain, 1));
            }
        }
        if seen.len() != pins.len() {
            return Ok(None);
        }
        Ok(Some(self.fold_physical_degrees(&terms)?))
    }

    fn physical_degree_tally(
        &self,
        strands: &[Option<u64>],
        classify_switches: bool,
    ) -> Result<PhysicalDegrees> {
        let terms = self.physical_degree_terms(strands, classify_switches)?;
        self.fold_physical_degrees(&terms)
    }

    fn fold_physical_degrees(&self, terms: &[LocalGraph]) -> Result<PhysicalDegrees> {
        use degree_incidence::{CABLED, DEGREE, MEMBER, SWITCH_PORT, TERMINAL};
        let physical = (KIND_VERTEX, 0);
        fabric_model::stage_timing::mark("info_degree_weights");
        if let Some(stats) = degree_incidence::fold(terms, self.root) {
            fabric_model::stage_timing::mark("info_degree_summary");
            return Ok(stats);
        }
        #[cfg(test)]
        DEGREE_ROW_FOLDS.set(DEGREE_ROW_FOLDS.get() + 1);
        let summary = Engine::default().summarize(&terms, self.root, &[]);
        fabric_model::stage_timing::mark("info_degree_summary");
        let mut stats = PhysicalDegrees {
            histogram: BTreeMap::new(),
            endpoint_terminals: 0,
            cabled_switch_degrees: Default::default(),
        };
        for (counts, copies) in summary.closed_by_counts {
            let owned = counts.get(&physical).copied().unwrap_or_default();
            let degree = counts.get(&DEGREE).copied().unwrap_or_default();
            if owned == 0 && degree == 0 && !counts.contains_key(&MEMBER) {
                continue;
            }
            ensure!(owned == 1, "a physical degree refers to {owned} vertices");
            if counts.contains_key(&TERMINAL) && counts.contains_key(&MEMBER) {
                stats.endpoint_terminals += copies;
            }
            let degree = u64::try_from(degree)?;
            *stats.histogram.entry(degree).or_default() += copies;
            if counts.contains_key(&SWITCH_PORT) && counts.contains_key(&CABLED) {
                stats.cabled_switch_degrees.insert(degree);
            }
        }
        Ok(stats)
    }

    /// Read the strand count from the cable types at the run's typed addresses.
    fn span_strands(&self, term: TermId, span: &ChainSpan) -> Option<u64> {
        self.span_strands_for_unit(
            term,
            &[span.n, span.outer],
            span.link,
            &[span.l_step, span.l_outer],
        )
    }

    fn span_strands_for_unit(
        &self,
        term: TermId,
        span_dim: &[u64],
        unit_base: i64,
        unit_coef: &[i64],
    ) -> Option<u64> {
        use super::chains::ClaimBitmap;
        use fabric_model::affine::{join_runs_n, FamilyN};

        if unit_coef.iter().all(|&step| step == 0) {
            let segments = self.unit_segments(term, u64::try_from(unit_base).ok()?);
            let mut factors = segments.iter().map(|part| {
                self.cable_trace[part.term]
                    .as_ref()
                    .map(|facts| u64::from(facts.strands))
            });
            let factor = factors.next()??;
            return factors.all(|other| other == Some(factor)).then_some(factor);
        }

        let (unit_lo, unit_hi) = affine_bounds(unit_base, unit_coef, span_dim)?;
        let total = span_dim
            .iter()
            .try_fold(1u128, |acc, &d| acc.checked_mul(u128::from(d)))?;
        let r = span_dim.len();
        let mut span_fam: Option<[FamilyN; 1]> = None;
        let mut fully_covered = false;
        let mut coverage = Vec::new();
        let mut sparse_pieces: Vec<FamilyN> = Vec::new();
        let mut saw_sparse = false;
        let mut strands = None;
        let mut dim_buf = [0u64; 2];
        let mut step_buf = [0i64; 2];

        for names in &self.name_runs[term] {
            let Some((dim, steps)) = names.axes_and_target_steps(&mut dim_buf, &mut step_buf)
            else {
                return None;
            };
            let (lo, hi) = affine_bounds(names.target, steps, dim)?;
            if hi < unit_lo || lo > unit_hi {
                continue;
            }
            if names.target == unit_base && dim == span_dim && steps == unit_coef {
                let factor = self.name_run_strands(term, names, dim)?;
                if strands.replace(factor).is_some_and(|other| other != factor) {
                    return None;
                }
                fully_covered = true;
                continue;
            }
            let family = span_fam.get_or_insert_with(|| {
                [FamilyN::new(
                    span_dim.to_vec(),
                    vec![AffN {
                        base: unit_base,
                        coef: unit_coef.to_vec(),
                    }],
                )]
            });
            let keys = [FamilyN::new(
                dim.to_vec(),
                vec![AffN {
                    base: names.target,
                    coef: steps.to_vec(),
                }],
            )];
            let joined = join_runs_n(family, &keys).ok()?;
            if joined.is_empty() {
                continue;
            }
            let factor = self.name_run_strands(term, names, dim)?;
            if strands.replace(factor).is_some_and(|other| other != factor) {
                return None;
            }
            if !fully_covered {
                for piece in &joined {
                    if let Some(interval) = matched_chain_interval_n(
                        &piece.m.start,
                        &piece.m.count,
                        &piece.m.coef,
                        span_dim,
                    ) {
                        coverage.push(interval);
                    } else {
                        saw_sparse = true;
                    }
                    let cols = (0..r)
                        .map(|a| {
                            Ok(AffN {
                                base: i64::try_from(piece.m.start[a])?,
                                coef: piece.m.coef[a].clone(),
                            })
                        })
                        .collect::<std::result::Result<Vec<_>, std::num::TryFromIntError>>()
                        .ok()?;
                    sparse_pieces.push(FamilyN::new(piece.m.count.clone(), cols));
                }
            }
        }
        if !fully_covered {
            coverage.sort_unstable();
            let mut end = 0u128;
            for &(lo, hi) in &coverage {
                if lo > end {
                    break;
                }
                end = end.max(hi);
            }
            if end == total {
                fully_covered = true;
            } else if saw_sparse {
                let mut bmp = ClaimBitmap::new(span_dim)?;
                for proj in &sparse_pieces {
                    if !bmp.mark_family(proj) {
                        return None;
                    }
                }
                fully_covered = bmp.all_claimed();
            }
        }
        strands.filter(|_| fully_covered)
    }

    fn name_run_strands(&self, term: TermId, names: &NameRun, dim: &[u64]) -> Option<u64> {
        let stack_origin = [0u64; 8];
        let heap_origin;
        let origin = if dim.len() <= stack_origin.len() {
            &stack_origin[..dim.len()]
        } else {
            heap_origin = vec![0u64; dim.len()];
            &heap_origin
        };
        self.name_run_strands_at(term, names, 0, origin, dim)
    }

    /// Follow the affine name through constant runs of effective child terms across `1..=K` axes.
    fn name_run_strands_at(
        &self,
        term: TermId,
        names: &NameRun,
        depth: usize,
        origin: &[u64],
        dim: &[u64],
    ) -> Option<u64> {
        use fabric_model::affine::{split_by_table_n, FamilyN, Seg};

        if depth >= names.path.len() {
            return self.cable_trace[term]
                .as_ref()
                .map(|facts| u64::from(facts.strands));
        }
        let local_base = names.path_at(depth, origin)?;
        let mut step_buf = [0i64; 2];
        let raw_steps = names.path_steps(depth, &mut step_buf)?;
        let mut stack_coef = [0i64; 8];
        let heap_coef;
        let coef: &[i64] = if raw_steps.len() == dim.len() {
            raw_steps
        } else if dim.len() <= stack_coef.len() {
            for (dst, &src) in stack_coef[..dim.len()].iter_mut().zip(raw_steps) {
                *dst = src;
            }
            &stack_coef[..dim.len()]
        } else {
            let mut v = vec![0i64; dim.len()];
            for (dst, &src) in v.iter_mut().zip(raw_steps) {
                *dst = src;
            }
            heap_coef = v;
            &heap_coef
        };
        let (lo, hi) = affine_bounds(local_base, coef, dim)?;
        let lo_idx = usize::try_from(lo).ok()?;
        let hi_idx = usize::try_from(hi).ok()?;
        let children = self.cell_child.get(term)?;
        if hi_idx >= children.len() {
            return None;
        }
        let first_child = children[lo_idx];
        if children[lo_idx..=hi_idx].iter().all(|&c| c == first_child) {
            return self.name_run_strands_at(first_child, names, depth + 1, origin, dim);
        }
        let mut offset = 0;
        let table: Vec<_> = children
            .chunk_by(|a, b| a == b)
            .map(|run| {
                let segment = Seg {
                    lo: offset,
                    n: run.len() as u64,
                    base: run[0] as i64,
                    step: 0,
                };
                offset += run.len() as i64;
                segment
            })
            .collect();
        let local = AffN {
            base: local_base,
            coef: coef.to_vec(),
        };
        let (pieces, holes) =
            split_by_table_n(&FamilyN::new(dim.to_vec(), vec![local]), 0, &table).ok()?;
        if !holes.is_empty() {
            return None;
        }
        let mut factors = pieces.into_iter().map(|piece| {
            let child_lo = piece.cols[0].bounds(&piece.dim).ok()??;
            if child_lo.0 != child_lo.1 {
                return None;
            }
            let next_origin: Vec<u64> = origin
                .iter()
                .zip(&piece.origin)
                .map(|(&a, &b)| a + b)
                .collect();
            self.name_run_strands_at(
                child_lo.0 as TermId,
                names,
                depth + 1,
                &next_origin,
                &piece.dim,
            )
        });
        let factor = factors.next()??;
        factors.all(|other| other == Some(factor)).then_some(factor)
    }

    /// The direct forwarding rows of the part, before aliases and scoped edges.
    pub fn is_own_forwarding(&self, term: TermId, edge: u32) -> bool {
        edge < self.alias_edges[term].start
    }

    /// A synthetic edge identifies two addresses of the same physical terminal.
    pub fn is_alias_edge(&self, term: TermId, edge: u32) -> bool {
        self.alias_edges[term].contains(&edge)
    }

    /// Whether `vertex` of `term` is a proxy (a stand-in for a terminal below the term).
    pub fn is_proxy(&self, term: TermId, vertex: u32) -> bool {
        vertex >= self.own_vertices[term]
    }

    /// The typed boundary address represented by a proxy.
    pub fn proxy_address(&self, term: TermId, vertex: u32) -> Option<BoundaryPort> {
        let groups = &self.groups[term];
        let next = groups.partition_point(|group| group.base <= vertex);
        let group = groups.get(next.checked_sub(1)?)?;
        let (path, index) = group.key_of(vertex)?;
        Some(BoundaryPort {
            path,
            slot: group.kind.at(index),
        })
    }

    /// Invert the same (cell, exported key) used to construct a placement wire.
    /// Bounds can contain padding. Only a key exported by the addressed child is wired.
    pub fn wired_child(&self, term: TermId, vertex: u32) -> Option<(usize, u64, u32)> {
        let address = self.proxy_address(term, vertex)?;
        let (&cell, tail) = address.path.split_first()?;
        let &(placement, index) = self.cell_at[term].get(cell as usize)?;
        let child = self.terms[term].children[placement].term;
        let port = self.port_keys[child]
            .binary_search_by(|key| (key.path.as_slice(), key.slot).cmp(&(tail, address.slot)))
            .ok()?;
        Some((placement, index, self.terms[child].ports[port]))
    }

    /// The pin a proxy stands for, excluding descendant forwarding vertices.
    pub fn proxy_key(&self, term: TermId, vertex: u32) -> Option<(u32, Vec<u32>, u32)> {
        let address = self.proxy_address(term, vertex)?;
        let BoundarySlot::Pin(pin) = address.slot else {
            return None;
        };
        Some((address.path[0], address.path[1..].to_vec(), pin))
    }

    /// Whether edge `id` of `term` is a cable (a closed link), not the forwarding inside a part.
    pub fn is_cable(&self, term: TermId, id: u32) -> bool {
        id >= self.forwarding_ids[term]
    }

    /// The builder assigns successive, disjoint edge ID intervals to these runs.
    fn chain_address(&self, term: TermId, edge: u32) -> Option<(ChainSpan, i64, i64)> {
        self.spans[term].at_edge(edge)
    }

    fn ranked_address(&self, term: TermId, edge: u32) -> Option<(&RankedEdgeRun, Vec<u64>)> {
        let runs = &self.terms[term].ranked_edges;
        let next = runs.partition_point(|run| run.id_base <= edge);
        let run = runs.get(next.checked_sub(1)?)?;
        Some((run, run.address(edge)?))
    }

    /// The unit key of chain edge `id` of `term`.
    pub fn unit_of(&self, term: TermId, id: u32) -> Option<u64> {
        if let Some((span, i, j)) = self.chain_address(term, id) {
            return Some((span.link + span.l_step * i + span.l_outer * j) as u64);
        }
        let (run, at) = self.ranked_address(term, id)?;
        u64::try_from(run.unit.at(&at).ok()?).ok()
    }

    /// The stored strand number of a closed link edge.
    pub fn strand_of(&self, term: TermId, edge: u32) -> Option<u32> {
        if let Some((span, i, j)) = self.chain_address(term, edge) {
            let (lane, step, outer) = span.lane;
            return u32::try_from(lane + step * i + outer * j).ok();
        }
        let (run, at) = self.ranked_address(term, edge)?;
        u32::try_from(run.lane.at(&at).ok()?).ok()
    }

    /// Public names of a unit's physical segments, relative to the term where it closes.
    /// A linked cable cell also supplies the authored facts of its type.
    pub fn unit_named_segments(&self, term: TermId, unit: u64) -> Vec<(String, Option<TermId>)> {
        let mut names: BTreeMap<String, Option<TermId>> = self.link_names[term]
            .iter()
            .filter(|(_, (key, passive))| *key == unit && !passive)
            .map(|(name, _)| (name.clone(), None))
            .collect();
        names.extend(self.unit_segments(term, unit).iter().map(|seg| {
            let cells: Vec<_> = seg.cells.iter().map(|&cell| i64::from(cell)).collect();
            (self.spell(term, &cells), Some(seg.term))
        }));
        names.into_iter().collect()
    }

    /// The edges of the closed link with unit key `unit` in `term`: found by arithmetic over the
    /// spans, not from a list.
    pub fn edges_of_unit(&self, term: TermId, unit: u64) -> Vec<u32> {
        let mut out = Vec::new();
        for s in self.spans[term].views() {
            let d = unit as i64 - s.link;
            let (ni, no) = (s.n as i64, s.outer as i64);
            if s.l_step == 0 && s.l_outer == 0 {
                if d == 0 {
                    out.extend((0..s.n * s.outer).map(|k| s.id_base + k as u32));
                }
                continue;
            }
            // One unknown at a time when the other step is zero; else a search of the run.
            for j in 0..no {
                if s.l_step != 0 && s.l_outer == 0 {
                    let r = d;
                    if r % s.l_step == 0 && (0..ni).contains(&(r / s.l_step)) {
                        out.push(s.id_base + (r / s.l_step) as u32 + (s.n as u32) * j as u32);
                    }
                    continue;
                }
                for i in 0..ni {
                    if s.l_step * i + s.l_outer * j == d {
                        out.push(s.id_base + i as u32 + (s.n as u32) * j as u32);
                    }
                }
            }
        }
        for run in &self.terms[term].ranked_edges {
            if let Ok(unit) = i64::try_from(unit) {
                out.extend(
                    run.edges_of_unit(unit)
                        .expect("validated ranked unit progression"),
                );
            }
        }
        out
    }

    /// The device a member vertex belongs to: for a proxy vertex of `term`, the cell path below
    /// `term` to the first cell whose term has vertices of its own, that part's term, the pin and
    /// its name when stored. `None` for an own vertex of `term` (no device below it) or a ghost.
    pub fn member_device(&self, term: TermId, vertex: u32) -> Option<MemberDevice> {
        let (cell, rest, pin) = self.proxy_key(term, vertex)?;
        let mut path = vec![cell];
        let mut here = *self.cell_child[term].get(cell as usize)?;
        let mut deeper = rest.iter();
        while self.own_vertices[here] == 0 {
            let c = *deeper.next()?;
            path.push(c);
            here = *self.cell_child[here].get(c as usize)?;
        }
        let name = self.info[here]
            .iter()
            .find(|v| v.pin == Some(pin))
            .and_then(|v| v.pin_name.clone());
        Some(MemberDevice {
            path,
            term: here,
            pin,
            terminal: name,
        })
    }

    /// The protocol of a source-member vertex of a term (empty for none).
    pub fn protocol_of(&self, term: TermId, vertex: u32) -> &str {
        for (base, dims, protocol) in &self.protocol_runs[term] {
            let Some(mut rest) = vertex.checked_sub(*base) else {
                continue;
            };
            // Strides nest (each is at least the span of the next), so the decomposition of the
            // offset is unique: from the largest stride down.
            let mut order: Vec<&(u32, u32)> = dims.iter().collect();
            order.sort_by_key(|&&(_, stride)| std::cmp::Reverse(stride));
            let mut hit = true;
            for &&(count, stride) in &order {
                if stride == 0 {
                    continue;
                }
                let i = rest / stride;
                if i >= count {
                    hit = false;
                    break;
                }
                rest -= i * stride;
            }
            if hit && rest == 0 {
                return protocol;
            }
        }
        ""
    }

    /// The cable cells a unit is made of, below its closing term.
    pub fn unit_segments(&self, closing_term: TermId, unit: u64) -> Vec<Segment> {
        self.unit_segments_for(closing_term, &BTreeSet::from([unit]))
            .remove(&unit)
            .unwrap_or_default()
    }

    /// Find the segment names of the requested local units. For each name run, intersect each
    /// affine line of unit keys with just the keys in its range, then solve for the exact cell
    /// coordinate across `1..=K` axes. No term placements or unselected names are listed.
    pub(super) fn unit_segments_for(
        &self,
        closing_term: TermId,
        units: &BTreeSet<u64>,
    ) -> BTreeMap<u64, Vec<Segment>> {
        let mut found = BTreeMap::<u64, Vec<Segment>>::new();
        let (Some(&min_unit), Some(&max_unit)) = (units.first(), units.last()) else {
            return found;
        };
        let mut dim_buf = [0u64; 2];
        let mut step_buf = [0i64; 2];
        for run in &self.name_runs[closing_term] {
            let Some((dim, l_steps)) = run.axes_and_target_steps(&mut dim_buf, &mut step_buf)
            else {
                continue;
            };
            self.collect_unit_segments(
                closing_term,
                run,
                dim,
                l_steps,
                units,
                min_unit,
                max_unit,
                &mut found,
            );
        }
        found
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_unit_segments(
        &self,
        closing_term: TermId,
        run: &NameRun,
        dim: &[u64],
        l_steps: &[i64],
        units: &BTreeSet<u64>,
        min_unit: u64,
        max_unit: u64,
        found: &mut BTreeMap<u64, Vec<Segment>>,
    ) {
        let base = i128::from(run.target);
        let (mut lo, mut hi) = (base, base);
        for (&step, &n) in l_steps.iter().zip(dim) {
            if n > 1 {
                let span = i128::from(step) * i128::from(n - 1);
                if span < 0 {
                    lo += span;
                } else {
                    hi += span;
                }
            }
        }
        let q_lo = lo.max(0);
        let q_hi = hi.min(i128::from(u64::MAX));
        if q_lo > q_hi
            || (q_hi as u64) < min_unit
            || (q_lo as u64) > max_unit
            || units.range(q_lo as u64..=q_hi as u64).next().is_none()
        {
            return;
        }

        let mut active = Vec::new();
        let mut free = Vec::new();
        for (a, (&n, &step)) in dim.iter().zip(l_steps).enumerate() {
            if n > 1 {
                if step != 0 {
                    active.push(a);
                } else {
                    free.push(a);
                }
            }
        }
        if let Some(max_pos) = (0..active.len()).max_by_key(|&i| dim[active[i]]) {
            let last = active.len() - 1;
            active.swap(max_pos, last);
        }

        let mut stack_coords = [0u64; 8];
        let mut heap_coords;
        let coords = if dim.len() <= stack_coords.len() {
            &mut stack_coords[..dim.len()]
        } else {
            heap_coords = vec![0u64; dim.len()];
            &mut heap_coords[..]
        };

        if active.is_empty() {
            if let Ok(unit) = u64::try_from(base) {
                if units.contains(&unit) {
                    self.emit_free_segments(
                        closing_term,
                        run,
                        dim,
                        &free,
                        coords,
                        found.entry(unit).or_default(),
                    );
                }
            }
            return;
        }

        self.search_active_unit_segments(
            closing_term,
            run,
            dim,
            l_steps,
            &active,
            &free,
            0,
            base,
            coords,
            units,
            found,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn search_active_unit_segments(
        &self,
        closing_term: TermId,
        run: &NameRun,
        dim: &[u64],
        l_steps: &[i64],
        active: &[usize],
        free: &[usize],
        pos: usize,
        cur_target: i128,
        coords: &mut [u64],
        units: &BTreeSet<u64>,
        found: &mut BTreeMap<u64, Vec<Segment>>,
    ) {
        let mut lo = cur_target;
        let mut hi = cur_target;
        for &a in &active[pos..] {
            let span = i128::from(l_steps[a]) * i128::from(dim[a] - 1);
            if span < 0 {
                lo += span;
            } else {
                hi += span;
            }
        }
        let q_lo = lo.max(0);
        let q_hi = hi.min(i128::from(u64::MAX));
        if q_lo > q_hi || units.range(q_lo as u64..=q_hi as u64).next().is_none() {
            return;
        }
        let a = active[pos];
        if pos + 1 == active.len() {
            let Some(count) = i64::try_from(dim[a]).ok() else {
                return;
            };
            for (unit, idx) in name_targets(units, cur_target, l_steps[a], count) {
                coords[a] = idx as u64;
                self.emit_free_segments(
                    closing_term,
                    run,
                    dim,
                    free,
                    coords,
                    found.entry(unit).or_default(),
                );
            }
            return;
        }
        let step = i128::from(l_steps[a]);
        for idx in 0..dim[a] {
            coords[a] = idx;
            self.search_active_unit_segments(
                closing_term,
                run,
                dim,
                l_steps,
                active,
                free,
                pos + 1,
                cur_target + step * i128::from(idx),
                coords,
                units,
                found,
            );
        }
    }

    fn emit_free_segments(
        &self,
        closing_term: TermId,
        run: &NameRun,
        dim: &[u64],
        free: &[usize],
        coords: &mut [u64],
        out: &mut Vec<Segment>,
    ) {
        for &a in free {
            coords[a] = 0;
        }
        loop {
            out.push(self.name_segment_at(closing_term, run, coords));
            let advanced = free.iter().copied().any(|a| {
                coords[a] += 1;
                if coords[a] < dim[a] {
                    true
                } else {
                    coords[a] = 0;
                    false
                }
            });
            if !advanced {
                break;
            }
        }
    }

    fn name_segment_at(&self, closing_term: TermId, run: &NameRun, coords: &[u64]) -> Segment {
        let cells: Vec<u32> = (0..run.path.len())
            .map(|depth| run.path_at(depth, coords).unwrap_or(0) as u32)
            .collect();
        let mut term = closing_term;
        for &cell in &cells {
            let Some(&child) = self.cell_child[term].get(cell as usize) else {
                break;
            };
            term = child;
        }
        Segment { cells, term }
    }

    /// The name of the cable cell reached by `comps` below `term`: cell names joined by `/`.
    pub(super) fn spell(&self, term: TermId, comps: &[i64]) -> String {
        let mut here = term;
        let mut names = Vec::with_capacity(comps.len());
        for &c in comps {
            let c = c as usize;
            names.push(self.cell_names[here].get(c).cloned().unwrap_or_default());
            here = self.cell_child[here].get(c).copied().unwrap_or(here);
        }
        names.join("/")
    }

    /// The cell of `term` whose name starts `rest`, with the longest such name, and what is left
    /// of `rest` after it.
    fn step<'a>(&self, term: TermId, rest: &'a str) -> Option<(usize, &'a str)> {
        step_named(&self.cell_names[term], rest)
    }

    /// The placement path and term of the cell named by `path` (cell names joined by `/`),
    /// from the root. An empty path is the root.
    pub fn resolve_scope(&self, path: &str) -> Result<Resolved> {
        self.resolve_scope_from(self.root, path)
    }

    /// Resolve one stored scope-relative cell path without listing its placements.
    pub fn resolve_scope_from(&self, start: TermId, path: &str) -> Result<Resolved> {
        let (mut term, mut at, mut rest) = (start, Path::new(), path);
        while !rest.is_empty() {
            let Some((cell, left)) = self.step(term, rest) else {
                bail!("'{path}' names no cell: nothing called '{rest}' below the term reached");
            };
            at.push(self.cell_at[term][cell]);
            term = self.cell_child[term][cell];
            rest = left;
        }
        Ok(Resolved {
            path: at,
            term,
            vertices: None,
        })
    }

    /// A device by its path of names: the part's own vertices as one range, or the whole
    /// subtree (`None`) when the cell is not a part with vertices of its own.
    pub fn resolve_device(&self, path: &str) -> Result<Resolved> {
        let mut r = self.resolve_scope(path)?;
        let own = self.own_vertices[r.term];
        if own > 0 {
            r.vertices = Some(0..own);
        }
        Ok(r)
    }

    /// Parse a `/` path of cell names below `term` into exact cell ordinals.
    fn parse_local_cell_path(&self, term: TermId, rest: &str) -> Option<Vec<i64>> {
        if rest.is_empty() {
            return None;
        }
        let mut here = term;
        let mut cur = rest;
        let mut comps = Vec::new();
        while !cur.is_empty() {
            let (cell, left) = self.step(here, cur)?;
            comps.push(cell as i64);
            here = *self.cell_child.get(here)?.get(cell)?;
            cur = left;
        }
        (self.spell(term, &comps) == rest).then_some(comps)
    }

    /// The unit key of the cable named `rest` in `term`: an explicit name, else an O(depth)
    /// algebraic solve over the name runs across `1..=K` axes (falling back to search only when
    /// synthetic cell names are unpopulated).
    fn link_named(&self, term: TermId, rest: &str) -> Option<(u64, bool)> {
        use fabric_model::affine::{join_runs_n, FamilyN};
        if let Some(&hit) = self.link_names[term].get(rest) {
            return Some(hit);
        }
        let mut dim_buf = [0u64; 2];
        let mut step_buf = [0i64; 2];
        if let Some(wanted) = self.parse_local_cell_path(term, rest) {
            let point = [FamilyN::new(
                vec![1],
                wanted
                    .iter()
                    .map(|&v| AffN {
                        base: v,
                        coef: vec![0],
                    })
                    .collect(),
            )];
            for run in &self.name_runs[term] {
                if run.path.len() != wanted.len() {
                    continue;
                }
                let Some((dim, _)) = run.axes_and_target_steps(&mut dim_buf, &mut step_buf) else {
                    continue;
                };
                let cols = run.path_affs(dim.len());
                if cols.iter().zip(&wanted).any(|(col, &w)| {
                    col.bounds(dim)
                        .ok()
                        .flatten()
                        .is_none_or(|(lo, hi)| w < lo || w > hi)
                }) {
                    continue;
                }
                let fam = [FamilyN::new(dim.to_vec(), cols)];
                if let Ok(hits) = join_runs_n(&fam, &point) {
                    if let Some(hit) = hits.first() {
                        if let Some(key) = run.target_at(&hit.m.start[..dim.len()]) {
                            return Some((key as u64, run.passive));
                        }
                    }
                }
            }
            return None;
        }
        for run in &self.name_runs[term] {
            let Some((dim, _)) = run.axes_and_target_steps(&mut dim_buf, &mut step_buf) else {
                continue;
            };
            let Some(count) = dim.iter().try_fold(1u64, |a, &b| a.checked_mul(b)) else {
                continue;
            };
            let mut coords = vec![0u64; dim.len()];
            let mut comps = vec![0i64; run.path.len()];
            for _ in 0..count {
                for (k, dst) in comps.iter_mut().enumerate() {
                    *dst = run.path_at(k, &coords).unwrap_or(0);
                }
                if self.spell(term, &comps) == rest {
                    let key = run.target_at(&coords).unwrap_or(0);
                    return Some((key as u64, run.passive));
                }
                for (coord, &extent) in coords.iter_mut().zip(dim) {
                    *coord += 1;
                    if *coord < extent {
                        break;
                    }
                    *coord = 0;
                }
            }
        }
        None
    }

    /// A closed link by its public name, with the edges that fail together.
    pub fn resolve_cable(&self, name: &str) -> Result<CableAddr> {
        let (mut term, mut at, mut rest) = (self.root, Path::new(), name);
        loop {
            if let Some((unit, passive)) = self.link_named(term, rest) {
                let edges = self.edges_of_unit(term, unit);
                return Ok(CableAddr {
                    path: at,
                    term,
                    unit,
                    edges,
                    passive,
                });
            }
            let Some((cell, left)) = self.step(term, rest) else {
                bail!("'{name}' names no cable");
            };
            if left.is_empty() {
                bail!("'{name}' names a cell, not a cable");
            }
            at.push(self.cell_at[term][cell]);
            term = self.cell_child[term][cell];
            rest = left;
        }
    }

    /// A physical terminal by its full path, including terminals owned by an internal topology.
    pub fn resolve_terminal(&self, name: &str) -> Option<(Path, TermId, u32)> {
        let (mut term, mut path, mut rest) = (self.root, Path::new(), name);
        loop {
            if let Some(vertex) = self.info[term]
                .iter()
                .position(|info| info.pin_name.as_deref() == Some(rest))
            {
                return Some((path, term, vertex as u32));
            }
            let (cell, left) = self.step(term, rest)?;
            path.push(self.cell_at[term][cell]);
            term = self.cell_child[term][cell];
            rest = left;
        }
    }

    /// An internal topology conductor by its public name, without expanding other placements.
    pub fn resolve_conductor(&self, name: &str) -> Option<(Path, TermId, &Conductor)> {
        self.resolve_relative(name, &self.conductors)
    }

    /// A network ASIC inside a physical part and the terminal and forwarding vertices it owns.
    pub fn resolve_internal_switch(&self, name: &str) -> Option<(Path, TermId, &BTreeSet<u32>)> {
        self.resolve_relative(name, &self.internal_switches)
    }

    fn resolve_relative<'a, T>(
        &self,
        name: &str,
        table: &'a [BTreeMap<String, T>],
    ) -> Option<(Path, TermId, &'a T)> {
        let (mut term, mut path, mut rest) = (self.root, Path::new(), name);
        loop {
            if let Some(value) = table[term].get(rest) {
                return Some((path, term, value));
            }
            let (cell, left) = self.step(term, rest)?;
            path.push(self.cell_at[term][cell]);
            term = self.cell_child[term][cell];
            rest = left;
        }
    }

    /// The cell index in `term` of the `k`-th cell of placement `placement`, in constant time.
    pub fn cell_of(&self, term: TermId, placement: usize, k: u64) -> u32 {
        self.members[term][placement][k as usize]
    }

    /// The name of the cell a placement path reaches (cell names joined by `/`).
    pub fn name_of(&self, path: &[(usize, u64)]) -> String {
        let mut term = self.root;
        let mut parts = Vec::new();
        for &(p, k) in path {
            let cell = self.cell_of(term, p, k) as usize;
            parts.push(self.cell_names[term][cell].clone());
            term = self.cell_child[term][cell];
        }
        parts.join("/")
    }

    /// The adapter's fallbacks as named counts, in the style of `BuildCx::counters`.
    pub fn counters(&self) -> BTreeMap<&'static str, u64> {
        BTreeMap::from([
            ("local_graph.chain_links_listed", self.fallbacks.chain_links),
            (
                "local_graph.unit_entries_listed",
                self.fallbacks.unit_entries,
            ),
            (
                "local_graph.member_runs_split",
                self.fallbacks.member_runs_split,
            ),
        ])
    }
}

/// Group consecutive cells whose wires advance by one arithmetic step per port (or are all
/// unwired) into runs.
fn compress(rows: impl Iterator<Item = Vec<Option<i64>>>) -> Vec<WireRun> {
    let mut runs: Vec<WireRun> = Vec::new();
    for (cell, row) in rows.enumerate() {
        if let Some(run) = runs.last_mut() {
            let continues = run
                .wires
                .iter()
                .zip(&row)
                .all(|(wire, vertex)| match (wire, vertex) {
                    (None, None) => true,
                    (Some(wire), Some(vertex)) => {
                        run.len == 1
                            || i128::from(*vertex) - i128::from(wire.base)
                                == i128::from(run.len) * i128::from(wire.step)
                    }
                    _ => false,
                });
            if continues {
                if run.len == 1 {
                    for (wire, vertex) in run.wires.iter_mut().zip(row) {
                        if let (Some(wire), Some(vertex)) = (wire, vertex) {
                            wire.step = vertex - wire.base;
                        }
                    }
                }
                run.len += 1;
                continue;
            }
        }
        runs.push(WireRun {
            start: cell as u64,
            len: 1,
            wires: row
                .into_iter()
                .map(|v| v.map(|base| Wire { base, step: 0 }))
                .collect(),
        });
    }
    runs
}

#[cfg(test)]
mod tests;
