//! Internal topology on the term track (RT-ARCH-814 step 4b.4): classes, device forwarding, the
//! per-owner topology instances, rack-scope logical links, required NVLink ports and the chip
//! hierarchy nodes of the NVLink projection.
//!
//! Classes. Two terms share a class when their `internal` aspect keys are equal (known from the
//! source, never by comparing results); without the native front end's term view, or with
//! `COMPUTWIN_BUILD_NO_CLASSES=1`, every term is its own class. A fact keyed by class is computed
//! once from the class's first term and holds class-local data only: typed relative path segments
//! below the term ([`PartTable`]), [`InternalPart`] numbers into that table and payloads whose
//! paths are relative to their owner. The table selects one part by number.
//! [`InternalCells`] explicitly lists the cell chains of a term.
//!
//! The universe. An owner's topology reads nets that cross the blocks below it (a link's two ends
//! sit in different parts; the end that meets it may be a chip inside a device the owner carries),
//! so the class of a term lowers the subtree its `internal` aspect reads (the term and every cell
//! below it that is an internal part, [`descends`]) once, with the very functions the flat track
//! calls (`exports`, `external_ports`, `canonical_attachments`, `verilog_internal::lower_in`,
//! `project_hierarchy`), over typed paths rooted at a synthetic owner path. The universe is a
//! transient of the compute; the value keeps the rows the term owns, relative to it.
mod boundary_join;
mod boundary_replay;
mod child_universe;
mod joined_contexts;
mod net_ranks;
mod owned_topology;
mod part_table;
pub(super) mod placed_export_wiring;
mod placed_hierarchy;
mod placement_prefix;
mod rack_owner;
mod reference_nets;
mod terminal_nets;
mod universe_body;
use boundary_join::BoundaryJoins;
pub use part_table::{PartLocation, PartTable};
use placed_hierarchy::{ExportTargets, PlacedHierarchy};
use reference_nets::{Frame, NetView, ReferenceNets, UniverseNets};

use super::parts::{bound_of, Bound, Row};
use super::{BuildCx, DenseKey, Fact, LocalCell, TermIds};
use crate::verilog::{
    auxiliary_switch_kind, compute_def, hierarchy_node_kind, logical_plane_ordinal, physical_kind,
    port_banks, port_bit_terminals, switch_def, AttachmentPeers,
};
use crate::verilog_internal::{
    check_forwarding, exported_mode_limits, exports_resolving_targets, external_ports_in,
    forwarding_port_modes, forwards, lower_in_bounded, required_nvlink_ports, Aliases,
    ComponentLookup, Endpoint, ExportedModeLimits, HierarchyLookup, Paths,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use fabric_model::{
    internal_topology::InterfaceMode,
    normalized::{relativize, Table, TermKey, REL},
    schema::NodeKind,
    FabricDef, GraphHierarchyNodeDef,
};
use fabric_verilog::{
    aspects::{classify, Aspect, AspectTable},
    constraints::ConstraintProperty,
    elaborate::{Bit, BlockDesign},
    identity::{escape, HierarchyPath, PathSegment},
    native::TermDesign,
    specification::{
        BoundSpecification, ComponentKind, SpecificationRegistry, SwitchTier, TerminalBinding,
    },
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

// ---------------------------------------------------------------------------------------------
// Classes

/// A class of terms with one `internal` aspect key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InternalClass(pub u32);

impl DenseKey for InternalClass {
    fn index(self) -> usize {
        self.0 as usize
    }
    /// A class is at most one term, so the term count bounds the keys.
    fn size(ids: &TermIds<'_>) -> usize {
        ids.len()
    }
}

/// The classes of a design: the class of each term and the terms of each class (ascending).
#[derive(Debug, Clone)]
pub struct Classes {
    of: Vec<InternalClass>,
    terms: Vec<Vec<TermKey>>,
}

impl Classes {
    /// Every term its own class.
    pub fn identity(terms: usize) -> Self {
        Self {
            of: (0..terms as u32).map(InternalClass).collect(),
            terms: (0..terms as u32).map(|t| vec![TermKey(t)]).collect(),
        }
    }

    /// Classes by `internal` aspect key. Identity without the native front end's term view, when
    /// the keys cannot be built, or when `COMPUTWIN_BUILD_NO_CLASSES=1`.
    pub fn of_design(
        design: &BlockDesign,
        registry: &SpecificationRegistry,
        ids: &TermIds<'_>,
    ) -> Self {
        if std::env::var("COMPUTWIN_BUILD_NO_CLASSES").is_ok_and(|v| v == "1") {
            return Self::identity(ids.len());
        }
        let Some(terms) = design.terms.as_ref().and_then(|t| t.get::<TermDesign>()) else {
            return Self::identity(ids.len());
        };
        let kinds = |spec: &str| registry.components.get(spec).map(|c| c.kind);
        let Ok(table) = AspectTable::build(&design.modules, terms, &kinds) else {
            return Self::identity(ids.len());
        };
        let mut by_key = BTreeMap::new();
        let mut of = Vec::with_capacity(ids.len());
        let mut members: Vec<Vec<TermKey>> = Vec::new();
        for term in ids.keys() {
            let Some(id) = terms.term_of.get(ids.name(term)) else {
                return Self::identity(ids.len());
            };
            let key = table.id_of(Aspect::Internal, *id);
            let class = *by_key.entry(key).or_insert_with(|| {
                members.push(Vec::new());
                InternalClass(members.len() as u32 - 1)
            });
            members[class.index()].push(term);
            of.push(class);
        }
        Self { of, terms: members }
    }

    pub fn count(&self) -> usize {
        self.terms.len()
    }
}

impl BuildCx<'_> {
    /// The class of a term.
    pub fn internal_class(&self, term: TermKey) -> InternalClass {
        self.classes().of[term.0 as usize]
    }

    /// The terms of a class, ascending; the first is the one a class fact is computed from.
    pub fn class_terms(&self, class: InternalClass) -> &[TermKey] {
        &self.classes().terms[class.index()]
    }

    /// The number of internal classes.
    pub fn class_count(&self) -> usize {
        self.classes().count()
    }
}

// ---------------------------------------------------------------------------------------------
// What the `internal` aspect reads of a term

/// `InternalReach`: whether a cell of this term is something the `internal` aspect reads: a part
/// whose kind is an internal part, or a module with such a part somewhere below it.
pub struct InternalReach;

impl Fact for InternalReach {
    type Key = TermKey;
    type Value = bool;
    const NAME: &'static str = "InternalReach";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
        let own = cx.get::<Bound>(term)?;
        if let Some(bound) = bound_of(&own) {
            return Ok(classify(bound.specification.kind).internal);
        }
        let ids = cx.ids();
        for index in 0..ids.block(term).cells.len() {
            if *cx.get::<InternalReach>(ids.child(term, LocalCell(index as u32)))? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// `RelationFree`: whether no part below the term (the term included) can relate two parts of a
/// universe: every internal part below it is a leaf computer or switch with no interface that
/// attaches to another part (a pin or bus interface, a service link, a package), and no part
/// below it is an internal link, a component or any other internal kind. The universe of a
/// spec-less term for which this holds has nothing to look for below its own cells: the owners
/// it keeps are the term and its direct leaf cells, and what lies deeper is held by the
/// universes of the terms that hold it (RT-ARCH-1028).
pub struct RelationFree;

impl Fact for RelationFree {
    type Key = TermKey;
    type Value = bool;
    const NAME: &'static str = "RelationFree";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
        let own = cx.get::<Bound>(term)?;
        let ids = cx.ids();
        if let Some(bound) = bound_of(&own) {
            let spec = &bound.specification;
            if !classify(spec.kind).internal {
                // A cable, a panel, a rack, a scope: no part of a universe below it.
                return Ok(true);
            }
            let leaf_device = matches!(spec.kind, ComponentKind::Computer | ComponentKind::Switch)
                && ids.block(term).cells.is_empty()
                && spec.service_link.is_none()
                && spec.package.is_none()
                && !spec.interfaces.values().any(|interface| {
                    matches!(
                        interface.granularity,
                        fabric_verilog::specification::Granularity::Pin
                            | fabric_verilog::specification::Granularity::Bus
                    )
                });
            return Ok(leaf_device);
        }
        for &child in ids.distinct_children(term) {
            if !*cx.get::<RelationFree>(child)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Whether the universe of `term` needs no descent below its own cells: it is spec-less and
/// [`RelationFree`].
pub(super) fn skips_descent(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    let own = cx.get::<Bound>(term)?;
    Ok(bound_of(&own).is_none() && *cx.get::<RelationFree>(term)?)
}

/// How a cell enters the universe of the term that holds it: whether it is a component (a cable is
/// not read by the `internal` aspect, so it is not) and whether the walk goes into it.
pub(super) fn role(cx: &BuildCx<'_>, child: TermKey) -> Result<(bool, bool)> {
    let bound = cx.get::<Bound>(child)?;
    let has_cells = !cx.ids().block(child).cells.is_empty();
    Ok(match bound_of(&bound) {
        Some(bound) => (
            // The universe holds the parts the `internal` aspect reads, and panels, which an
            // internal link may end on. A rack, a row or a facility scope is a leaf of its
            // parent's universe that nothing in it reads, and a cable is cabling.
            classify(bound.specification.kind).internal
                || bound.specification.kind == ComponentKind::Panel,
            has_cells && classify(bound.specification.kind).internal,
        ),
        None => (false, has_cells && *cx.get::<InternalReach>(child)?),
    })
}

/// How a cell enters the nets of a term (`Pins`): every cell with a specification is a part with
/// terminals, and the walk goes into every cell that has cells (a net reaches a cable through
/// racks and halls as it reaches a chip through a device).
fn wire_role(cx: &BuildCx<'_>, child: TermKey) -> Result<(bool, bool)> {
    let bound = cx.get::<Bound>(child)?;
    Ok((
        bound_of(&bound).is_some(),
        !cx.ids().block(child).cells.is_empty(),
    ))
}

/// A part of a term as the class knows it: the number among the cells the universe holds as
/// components, in depth-first cell order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InternalPart(pub u32);

fn walk_part_chains(cx: &BuildCx<'_>, term: TermKey) -> Result<Vec<Vec<LocalCell>>> {
    fn go(
        cx: &BuildCx<'_>,
        term: TermKey,
        chain: &mut Vec<LocalCell>,
        out: &mut Vec<Vec<LocalCell>>,
        skip: bool,
    ) -> Result<()> {
        let ids = cx.ids();
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(term, cell);
            let (component, descend) = role(cx, child)?;
            let descend = descend && !skip;
            cx.get::<InternalReach>(child)?;
            chain.push(cell);
            if component {
                out.push(chain.clone());
            }
            if descend {
                go(cx, child, chain, out, false)?;
            }
            chain.pop();
        }
        Ok(())
    }
    let mut out = Vec::new();
    // Only the term's own cells are listed when nothing below can relate two parts: the parts
    // deeper down belong to the terms that hold them (RT-ARCH-1028).
    go(
        cx,
        term,
        &mut Vec::new(),
        &mut out,
        skips_descent(cx, term)?,
    )?;
    Ok(out)
}

/// `InternalCells`: the cell chain below the term of each [`InternalPart`] of its class.
pub struct InternalCells;

impl Fact for InternalCells {
    type Key = TermKey;
    type Value = Vec<Vec<LocalCell>>;
    const NAME: &'static str = "InternalCells";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        walk_part_chains(cx, term)
    }
}

/// The typed segments of a chain of cells below a term.
pub(super) fn chain_segments(
    ids: &TermIds<'_>,
    term: TermKey,
    chain: &[LocalCell],
) -> Vec<PathSegment> {
    let mut out = Vec::new();
    let mut at = term;
    for cell in chain {
        out.extend_from_slice(ids.paths(at).segments(*cell));
        at = ids.child(at, *cell);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Pins

/// A terminal of a cell's specification, by its index in `specification.terminals`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalPin(pub u32);

/// A net class of a term (an index into [`PinsOf::nets`]): a bundle of nets, one per offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalNet(pub u32);

/// One end of a net inside a term.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum End {
    /// A terminal of a cell of this term that is a part (any cell with a specification: a device,
    /// a cable, a panel, a rack, a chip). Over a run (`len > 1`) the terminals `pin..pin + len`
    /// are on the nets `offset..offset + len`, in order: a terminal run an interface binds
    /// consecutively is one entry, not one per terminal.
    Part { cell: LocalCell, pin: LocalPin },
    /// A net of the child cell's type that this net contains: what lies behind it is the child's
    /// own `nets[class]` at `offset`, found by walking down (one level deep here, never copied up).
    /// Over a run, the child's offsets continue where this one starts.
    Stub {
        cell: LocalCell,
        class: LocalNet,
        offset: u64,
    },
}

/// An end on the nets `offset..offset + len` of a bundle (a part terminal is one net, a stub is a
/// run of the nets that reach something).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NetEnd {
    pub offset: u64,
    pub len: u64,
    pub end: End,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalNetEnds {
    pub ends: Vec<NetEnd>,
}

/// A range of port bits of the type that reach a part's terminal, and the nets they are on:
/// bits `offset..offset + len` of the port are the nets `net_offset..` of the bundle `net`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stub {
    pub port: String,
    pub offset: u64,
    pub len: u64,
    pub net: LocalNet,
    pub net_offset: u64,
}

/// The terminals `pin..pin + len` of cell `cell` sit on the nets `offset..offset + len` of the
/// bundle `net`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PinRun {
    pub cell: LocalCell,
    pub pin: LocalPin,
    pub len: u64,
    pub net: LocalNet,
    pub offset: u64,
}

/// The nets `lo..lo + len` of the child cell's bundle `class` are the nets `offset..` of this
/// term's bundle `net`: how a net leaves its term upward, found by offset arithmetic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UpRun {
    pub cell: LocalCell,
    pub class: LocalNet,
    pub lo: u64,
    pub len: u64,
    pub net: LocalNet,
    pub offset: u64,
}

/// `Pins` value: the type's net classes with the terminals of every part inside them (devices,
/// cables, panels, racks, chips: every cell with a specification) and the port bits of the type
/// that lead to one (RT-ARCH-814 step 4b.5a).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinsOf {
    pub nets: Vec<LocalNetEnds>,
    pub stubs: Vec<Stub>,
    /// Per class: the offsets that have an end, as sorted disjoint `[lo, hi)` ranges.
    pub reach: Vec<Vec<(u64, u64)>>,
    /// The part ends by terminal, sorted by (cell, first pin): where a terminal's net is.
    pub pin_runs: Vec<PinRun>,
    /// The stub ends by child net, sorted by (cell, child bundle, first offset): where a child's
    /// net continues in this term.
    pub up_runs: Vec<UpRun>,
    /// Per class: an index of its ends by offset when it has many (empty otherwise), derived from
    /// `nets` by [`PinsOf::index`]; it only speeds up [`PinsOf::ends_covering`].
    pub end_index: Vec<EndIndex>,
}

/// The ends of one net class sorted by offset, as an implicit interval tree over the sorted array
/// (the node of a range is its middle element, `max_end` the greatest end of its range), so the
/// ends covering one offset are found in O(log n + found) instead of by scanning every end.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EndIndex {
    order: Vec<u32>,
    max_end: Vec<u64>,
}

/// Classes with at most this many ends are scanned.
const SCANNED_ENDS: usize = 16;

impl EndIndex {
    fn new(ends: &[NetEnd]) -> Self {
        if ends.len() <= SCANNED_ENDS {
            return Self::default();
        }
        let mut order: Vec<u32> = (0..ends.len() as u32).collect();
        order.sort_by_key(|&i| (ends[i as usize].offset, i));
        let mut max_end = vec![0; order.len()];
        fn build(order: &[u32], ends: &[NetEnd], max_end: &mut [u64], lo: usize, hi: usize) -> u64 {
            if lo >= hi {
                return 0;
            }
            let mid = lo + (hi - lo) / 2;
            let e = &ends[order[mid] as usize];
            let m = (e.offset + e.len)
                .max(build(order, ends, max_end, lo, mid))
                .max(build(order, ends, max_end, mid + 1, hi));
            max_end[mid] = m;
            m
        }
        build(&order, ends, &mut max_end, 0, order.len());
        Self { order, max_end }
    }

    /// The positions in `ends` of the ends covering `offset`, unordered.
    fn stab(&self, ends: &[NetEnd], offset: u64, lo: usize, hi: usize, out: &mut Vec<u32>) {
        if lo >= hi {
            return;
        }
        let mid = lo + (hi - lo) / 2;
        if self.max_end[mid] <= offset {
            return;
        }
        self.stab(ends, offset, lo, mid, out);
        let e = &ends[self.order[mid] as usize];
        if e.offset <= offset {
            if offset < e.offset + e.len {
                out.push(self.order[mid]);
            }
            self.stab(ends, offset, mid + 1, hi, out);
        }
    }
}

impl PinsOf {
    /// The ends of the net class `net` that cover `offset`, in the order of `nets[net].ends`.
    pub fn ends_covering(&self, net: LocalNet, offset: u64) -> Vec<NetEnd> {
        let ends = &self.nets[net.0 as usize].ends;
        let covers = |e: &NetEnd| offset >= e.offset && offset < e.offset + e.len;
        match self.end_index.get(net.0 as usize) {
            Some(index) if !index.order.is_empty() => {
                let mut found = Vec::new();
                index.stab(ends, offset, 0, index.order.len(), &mut found);
                found.sort_unstable();
                found.into_iter().map(|i| ends[i as usize]).collect()
            }
            _ => ends.iter().filter(|e| covers(e)).copied().collect(),
        }
    }

    /// Derive the indexes from the net ends: the part ends by terminal (`pin_runs`), the stub ends
    /// by child net (`up_runs`) and the offsets that have an end (`reach`). Both the build and the
    /// decoding of a stored `Nets` row call this, so the indexes cannot differ.
    pub fn index(&mut self) {
        self.pin_runs.clear();
        self.up_runs.clear();
        for (class, net) in self.nets.iter().enumerate() {
            for e in &net.ends {
                match e.end {
                    End::Part { cell, pin } => self.pin_runs.push(PinRun {
                        cell,
                        pin,
                        len: e.len,
                        net: LocalNet(class as u32),
                        offset: e.offset,
                    }),
                    End::Stub {
                        cell,
                        class: child_class,
                        offset: lo,
                    } => self.up_runs.push(UpRun {
                        cell,
                        class: child_class,
                        lo,
                        len: e.len,
                        net: LocalNet(class as u32),
                        offset: e.offset,
                    }),
                }
            }
        }
        self.pin_runs.sort_unstable();
        self.up_runs.sort_unstable();
        self.end_index = self
            .nets
            .iter()
            .map(|net| EndIndex::new(&net.ends))
            .collect();
        self.reach = self
            .nets
            .iter()
            .map(|net| {
                merged(
                    net.ends
                        .iter()
                        .map(|e| (e.offset, e.offset + e.len))
                        .collect(),
                )
            })
            .collect();
    }

    /// The net and offset terminal `pin` of cell `cell` sits on, if it is attached.
    pub fn net_of_pin(&self, cell: LocalCell, pin: LocalPin) -> Option<(LocalNet, u64)> {
        let at = self
            .pin_runs
            .partition_point(|r| (r.cell, r.pin) <= (cell, pin));
        let run = self.pin_runs.get(at.checked_sub(1)?)?;
        (run.cell == cell && u64::from(pin.0 - run.pin.0) < run.len)
            .then(|| (run.net, run.offset + u64::from(pin.0 - run.pin.0)))
    }

    /// The net of this term the child net (`class`, `offset`) of cell `cell` continues in.
    pub fn net_above(
        &self,
        cell: LocalCell,
        class: LocalNet,
        offset: u64,
    ) -> Option<(LocalNet, u64)> {
        let at = self
            .up_runs
            .partition_point(|r| (r.cell, r.class, r.lo) <= (cell, class, offset));
        let run = self.up_runs.get(at.checked_sub(1)?)?;
        (run.cell == cell && run.class == class && offset < run.lo + run.len)
            .then(|| (run.net, run.offset + (offset - run.lo)))
    }
}

/// Sorted disjoint `[lo, hi)` ranges from any ranges.
fn merged(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for (lo, hi) in ranges {
        match out.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// The overlap of two sorted disjoint range lists.
fn overlap(a: &[(u64, u64)], b: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() && j < b.len() {
        let (lo, hi) = (a[i].0.max(b[j].0), a[i].1.min(b[j].1));
        if lo < hi {
            out.push((lo, hi));
        }
        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// The terminals bound to HDL bits, in interface order, with each terminal's specification index.
fn fixed_pairs<'a>(
    module: &'a fabric_verilog::elaborate::Module,
    bound: &'a BoundSpecification,
    pools: &'a super::port_pools::Interfaces,
) -> Result<Vec<(Bit, LocalPin)>> {
    let specification = &bound.specification;
    let index: HashMap<&str, u32> = specification
        .terminals
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.as_str(), i as u32))
        .collect();
    port_bit_terminals(module, specification, |name| {
        let interface = &specification.interfaces[name];
        ensure!(
            module.ports[name].bits.len() == interface.binding.width(),
            "wrong-width binding of {name}"
        );
        Ok(match &interface.binding {
            TerminalBinding::Fixed { terminals } => Some(terminals.as_slice()),
            TerminalBinding::Pool { .. } => pools.get(name).map(Vec::as_slice),
            TerminalBinding::Template { .. } => None,
        })
    })?
    .into_iter()
    .map(|(bit, terminal, _)| {
        index
            .get(terminal)
            .map(|i| (bit, LocalPin(*i)))
            .with_context(|| format!("interface terminal {terminal} is not a terminal"))
    })
    .collect()
}

/// The nets of a type that carry one of its own terminals, per class as sorted disjoint ranges.
fn own_nets(cx: &BuildCx<'_>, term: TermKey) -> Result<BTreeMap<u32, Vec<(u64, u64)>>> {
    let bound = cx.get::<Bound>(term)?;
    let Some(bound) = bound_of(&bound) else {
        return Ok(BTreeMap::new());
    };
    let name = cx.ids().name(term);
    let nets = &cx.design().nets.types[name];
    let module = &cx.design().modules[name];
    let mut out: BTreeMap<u32, Vec<(u64, u64)>> = BTreeMap::new();
    let pools = cx.pool_terminals(term, &bound.specification)?;
    for (bit, _) in fixed_pairs(module, bound, &pools)? {
        if let Bit::Wire(w) = bit {
            if let Some((class, offset)) = nets.class_of_wire(w) {
                out.entry(class).or_default().push((offset, offset + 1));
            }
        }
    }
    Ok(out.into_iter().map(|(c, r)| (c, merged(r))).collect())
}

/// Where each own terminal of a part type sits on its nets: (class, offset, terminal).
pub fn own_terminal_bits(cx: &BuildCx<'_>, term: TermKey) -> Result<Vec<(u32, u64, u32)>> {
    let bound = cx.get::<Bound>(term)?;
    let Some(bound) = bound_of(&bound) else {
        return Ok(Vec::new());
    };
    let name = cx.ids().name(term);
    let nets = &cx.design().nets.types[name];
    let module = &cx.design().modules[name];
    let mut out = Vec::new();
    let pools = cx.pool_terminals(term, &bound.specification)?;
    for (bit, pin) in fixed_pairs(module, bound, &pools)? {
        if let Bit::Wire(w) = bit {
            if let Some((class, offset)) = nets.class_of_wire(w) {
                out.push((class, offset, pin.0));
            }
        }
    }
    Ok(out)
}

pub(crate) use joined_contexts::DomainGroup;

/// Split selected root cells by their roles in disjoint closed groups,
/// proved from their parent-net bindings.
pub(crate) fn domain_group_runs(
    cx: &BuildCx<'_>,
    runs: &[super::placement_runs::CellRun],
    separate_contacts: bool,
    physical_components: bool,
) -> Result<Option<Vec<Vec<DomainGroup>>>> {
    let ids = cx.ids();
    let root = ids.root();
    let bound = cx.get::<Bound>(root)?;
    if bound_of(&bound).is_some() || !ids.block(root).ports.is_empty() {
        return Ok(None);
    }
    let pins = cx.get::<Pins>(root)?;
    Ok(joined_contexts::domain_group_runs(
        ids,
        root,
        &pins,
        runs,
        separate_contacts,
        physical_components,
    ))
}

/// `Pins`: the nets of a term with the part terminals and child stubs inside them.
pub struct Pins;

impl Fact for Pins {
    type Key = TermKey;
    type Value = PinsOf;
    const NAME: &'static str = "Pins";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<PinsOf> {
        let ids = cx.ids();
        let name = ids.name(term);
        let nets = &cx.design().nets.types[name];
        let module = &cx.design().modules[name];
        let mut out = PinsOf {
            nets: vec![LocalNetEnds::default(); nets.classes as usize],
            stubs: Vec::new(),
            reach: Vec::new(),
            pin_runs: Vec::new(),
            up_runs: Vec::new(),
            end_index: Vec::new(),
        };
        for (index, cell) in ids.block(term).cells.iter().enumerate() {
            let local = LocalCell(index as u32);
            let child = ids.child(term, local);
            let (component, descend) = wire_role(cx, child)?;
            let joined = &nets.cells[index];
            ensure!(
                joined.name == cell.local_name,
                "{name}: net cell {} does not line up with block cell {}",
                joined.name,
                cell.local_name
            );
            if !component && !descend {
                continue;
            }
            let child_bound = cx.get::<Bound>(child)?;
            let child_nets = &cx.design().nets.types[ids.name(child)];
            let own = own_nets(cx, child)?;
            let pairs = match bound_of(&child_bound).filter(|_| component) {
                Some(bound) => {
                    let pools = cx.pool_terminals(child, &bound.specification)?;
                    fixed_pairs(&cx.design().modules[ids.name(child)], bound, &pools)?
                }
                None => Vec::new(),
            };
            // A terminal sits on the parent net its child net is attached to (if a pin of that
            // net is attached at all).
            for (bit, pin) in &pairs {
                if let Bit::Wire(w) = bit {
                    let Some((class, offset)) = child_nets.class_of_wire(*w) else {
                        continue;
                    };
                    if let Some((parent_class, parent_offset)) =
                        joined.parent_net(child_nets, class, offset)
                    {
                        let ends = &mut out.nets[parent_class as usize].ends;
                        // A terminal that follows the previous one of this cell on the next net
                        // extends its run.
                        if let Some(NetEnd {
                            offset: at,
                            len,
                            end:
                                End::Part {
                                    cell: last,
                                    pin: first,
                                },
                        }) = ends.last_mut()
                        {
                            if *last == local
                                && *at + *len == parent_offset
                                && u64::from(first.0) + *len == u64::from(pin.0)
                            {
                                *len += 1;
                                continue;
                            }
                        }
                        ends.push(NetEnd {
                            offset: parent_offset,
                            len: 1,
                            end: End::Part {
                                cell: local,
                                pin: *pin,
                            },
                        });
                    }
                }
            }
            // A stub on every net of the child that reaches a terminal, found per attached range
            // and per child class range, never per bit. Pins of one child net give one stub.
            let child_pins = if descend {
                Some(cx.get::<Pins>(child)?)
            } else {
                None
            };
            // (child class, child lo, child hi, parent class, parent offset of lo)
            let mut found: Vec<(u32, u64, u64, u32, u64)> = Vec::new();
            for a in &joined.attach {
                for (position, len, class, class_offset) in
                    child_nets.port_range(a.port, a.port_offset, a.len)
                {
                    let mut reach = own.get(&class).cloned().unwrap_or_default();
                    if let Some(pins) = &child_pins {
                        reach = merged(
                            reach
                                .into_iter()
                                .chain(pins.reach[class as usize].iter().copied())
                                .collect(),
                        );
                    }
                    let parent_start = a.class_offset + (position - a.port_offset);
                    for (lo, hi) in overlap(&reach, &[(class_offset, class_offset + len)]) {
                        found.push((class, lo, hi, a.class, parent_start + (lo - class_offset)));
                    }
                }
            }
            found.sort_unstable();
            let mut covered: Option<(u32, u64)> = None;
            for (class, lo, hi, parent_class, parent_offset) in found {
                let (lo, parent_offset) = match covered {
                    Some((c, end)) if c == class && lo < end => {
                        if hi <= end {
                            continue;
                        }
                        (end, parent_offset + (end - lo))
                    }
                    _ => (lo, parent_offset),
                };
                covered = Some((class, hi));
                out.nets[parent_class as usize].ends.push(NetEnd {
                    offset: parent_offset,
                    len: hi - lo,
                    end: End::Stub {
                        cell: local,
                        class: LocalNet(class),
                        offset: lo,
                    },
                });
            }
        }
        out.index();
        for (port_index, (port_name, port)) in module.ports.iter().enumerate() {
            for (position, len, class, class_offset) in
                nets.port_range(port_index as u32, 0, port.bits.len() as u64)
            {
                for (lo, hi) in overlap(
                    &out.reach[class as usize],
                    &[(class_offset, class_offset + len)],
                ) {
                    out.stubs.push(Stub {
                        port: port_name.clone(),
                        offset: position + (lo - class_offset),
                        len: hi - lo,
                        net: LocalNet(class),
                        net_offset: lo,
                    });
                }
            }
        }
        Ok(out)
    }
}

/// Every terminal behind one net (`offset` of the bundle `net`) of a term, as the chain of cells
/// below the term to the part and the terminal. Walks down through stubs (O(depth) per terminal);
/// nothing is copied up.
pub fn resolve_net(
    cx: &BuildCx<'_>,
    term: TermKey,
    net: LocalNet,
    offset: u64,
) -> Result<Vec<(Vec<LocalCell>, LocalPin)>> {
    super::wiring::resolve_net_in(cx, term, net, offset)
}

// ---------------------------------------------------------------------------------------------
// Device forwarding

/// One forwarding switch the term holds: the part (`None` for the term itself) and the modes of
/// its terminals by terminal id.
#[derive(Debug, Clone, PartialEq)]
pub struct ForwardingRow {
    pub part: Option<InternalPart>,
    pub modes: BTreeMap<String, Vec<InterfaceMode>>,
}

/// `DeviceForwarding`: the switches the term holds whose specification has `forwarding`, checked
/// once per class, in owner path order.
pub struct DeviceForwarding;

pub(super) fn has_plain_terminal_contexts(
    cx: &BuildCx<'_>,
    root: TermKey,
    ends: &super::terminal_ends::Ends,
) -> bool {
    let ids = cx.ids();
    let mut remaining = vec![root];
    let mut seen = BTreeSet::new();
    while let Some(term) = remaining.pop() {
        if !seen.insert(term) {
            continue;
        }
        let Some([context]) = ends.contexts(term) else {
            return false;
        };
        if context.has_ends() || !context.inherited_nets.is_empty() {
            return false;
        }
        remaining.extend_from_slice(ids.distinct_children(term));
    }
    true
}

pub(super) fn has_direct_service_link(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    for &child in cx.ids().distinct_children(term) {
        if bound_of(&cx.get::<Bound>(child)?)
            .is_some_and(|b| b.specification.service_link.is_some())
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn has_leaf_forwarding(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    let ids = cx.ids();
    for &child in ids.distinct_children(term) {
        if ids.block(child).cells.is_empty()
            && bound_of(&cx.get::<Bound>(child)?).is_some_and(forwards)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Fact for DeviceForwarding {
    type Key = InternalClass;
    type Value = Vec<ForwardingRow>;
    const NAME: &'static str = "DeviceForwarding";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<Self::Value> {
        let term = cx.class_terms(class)[0];
        let ids = cx.ids();
        let mut rows = Vec::new();
        let mut take = |term: TermKey, part: Option<InternalPart>| -> Result<()> {
            let bound = cx.get::<Bound>(term)?;
            if let Some(bound) = bound_of(&bound).filter(|b| forwards(b)) {
                check_forwarding(bound)?;
                rows.push(ForwardingRow {
                    part,
                    modes: forwarding_port_modes(bound),
                });
            }
            Ok(())
        };
        if !ids.block(term).cells.is_empty() {
            take(term, None)?;
        }
        let descend = !skips_descent(cx, term)?;
        if descend
            && (*cx.get::<ClosedChildUniverses>(class)?
                || physical_child_view(cx, class)?.is_some())
        {
            return Ok(rows);
        }
        if !has_leaf_forwarding(cx, term)? {
            return Ok(rows);
        }
        let cached = cx.computed::<OwnerTopology>(class);
        let owned_parts;
        let parts = match cached.as_ref().and_then(|o| o.as_ref()) {
            Some(topology) => &topology.parts,
            None => {
                owned_parts = PartTable::for_term(cx, term, descend)?;
                &owned_parts
            }
        };
        // The whole walk used to finish its binding checks before checking device modes.
        for (_, child, number) in parts.leaves() {
            take(child, Some(InternalPart(number.try_into()?)))?;
        }
        Ok(rows)
    }
}

// ---------------------------------------------------------------------------------------------
// The universe of one term

const UNIVERSE: &str = "RT_UNIVERSE";

/// What lowering the subtree of one class's first term produced for the owners the term holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TopologyOf {
    /// The service facts the flat lowering reads of the parts this universe holds (RT-ARCH-1046):
    /// typed paths, parameters and relation ends, relative to the term. `None` when no part of the
    /// universe authors a service.
    pub service_bindings: Option<crate::verilog_services::ServiceBindings>,
    pub parts: PartTable,
    boundary: Option<Arc<OwnerBoundary>>,
    separated_boundaries: Option<BTreeSet<LocalCell>>,
    island_anchors: Option<Vec<super::unit_graph::IslandAnchor>>,
    /// One per owner the term holds: itself or a leaf cell of its own.
    pub owned: Vec<OwnedTopology>,
    /// Rack-scope logical links the term's rack owns.
    pub logical_links: Vec<Value>,
    /// The required NVLink boundary ports of the devices the term holds, sorted.
    pub required: Vec<String>,
    /// The hierarchy nodes of the NVLink chips of the term's own device, in the typed path order
    /// of their cells.
    pub chips: Vec<ChipNode>,
    /// Whether any internal topology exists in the universe (the model's view exists).
    pub view: bool,
    /// The islands of the universe's graph (RT-ARCH-1010), once per class.
    pub islands: Option<Result<super::unit_graph::UniverseIslands, String>>,
    /// Which terminals of the universe's own parts are attached (RT-ARCH-1019): the packaged
    /// parts, and every part when the design declares a no-connect pin. Once per class.
    pub attachments: Vec<PartAttachment>,
    /// Canonical peer lists computed while deriving this topology.
    pub normalized_net_count: usize,
    /// Closed child net traversals and uses of a shared local peer recipe.
    pub closed_peer_work: (usize, usize),
    /// Closed internal-link checks and uses of their shared mate verdict.
    pub internal_mate_work: (usize, usize),
    pub universe_subtree_visits: usize,
    /// Inherited net points copied into child assignment maps before entering them.
    pub eager_child_net_slots: usize,
    pub local_net_rank_rows: usize,
    pub local_net_plans: usize,
    pub export_hierarchy_probes: usize,
    pub shared_export_targets: usize,
    /// Distinct inherited net pairs checked while replaying validated exports.
    pub replayed_export_net_pairs: usize,
    pub local_net_rank_bytes: usize,
    pub logical_ownership_probes: usize,
    pub template_observation: (usize, usize, usize, usize),
    /// Link drafts rendered and actual ordered link occurrences before template assembly.
    pub draft_link_work: (usize, usize),
    /// Retained placed path keys in the terminal/net index.
    pub terminal_net_owner_keys: usize,
    /// Number of raw attachment events before canonical peer merging.
    pub raw_attachment_rows: usize,
    /// Placed origin and child-reference storage, excluding shared term recipes.
    pub raw_attachment_storage_bytes: usize,
    /// Retained shared frames and child edges for a complete bare universe.
    pub reference_net_shapes: Option<(usize, usize)>,
    /// Retained entries and owned name data, excluding map nodes and shared specifications.
    pub placed_hierarchy_storage_bytes: usize,
    pub placed_component_storage_bytes: usize,
}

/// The terminals of one part of a universe, by whether anything is attached to them.
#[derive(Debug, Clone, PartialEq)]
pub struct PartAttachment {
    /// The part's path below the term (`""`: the term itself).
    pub path: String,
    /// Whether the part's specification states a package (a board part).
    pub packaged: bool,
    /// The terminal ids in specification order, with whether each is attached and the pin name
    /// an author writes for it.
    pub terminals: Vec<(String, bool, Option<String>)>,
}

/// A checked topology instance with paths relative to the term.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnedTopology {
    /// The part that owns it (`None`: the term itself).
    pub part: Option<InternalPart>,
    /// Owner only when no part encloses the term: a board or package at the top of its own chain.
    pub bare: bool,
    pub template: String,
    instance: Arc<fabric_model::internal_topology::InternalTopologyInstance>,
    placement_free: bool,
}

/// A hierarchy node of an NVLink chip below the term's device.
#[derive(Debug, Clone, PartialEq)]
pub struct ChipNode {
    pub segments: Vec<PathSegment>,
    pub local_id: String,
    /// The path below the term (without the marker).
    pub path: String,
    pub kind: NodeKind,
}

#[derive(Clone, Copy)]
enum LocalTerminalWire {
    Net((u32, u64)),
    Constant,
    MissingClass,
}

struct LocalWiring {
    pools: super::port_pools::Interfaces,
    terminals: Vec<(LocalPin, LocalTerminalWire, bool)>,
    terminal_slots: HashMap<Arc<str>, usize>,
    terminal_names: Vec<Arc<str>>,
    slots_by_wire: BTreeMap<(u32, u64), Vec<usize>>,
    terminal_fault: Option<LocalTerminalWire>,
}

impl LocalWiring {
    fn slots_by_wire(
        terminals: &[(LocalPin, LocalTerminalWire, bool)],
    ) -> BTreeMap<(u32, u64), Vec<usize>> {
        let mut slots = BTreeMap::<_, Vec<_>>::new();
        for (slot, (_, wire, _)) in terminals.iter().enumerate() {
            if let LocalTerminalWire::Net(at) = wire {
                slots.entry(*at).or_default().push(slot);
            }
        }
        slots
    }
}

/// A part's own interface bindings and terminal wires, before a parent joins
/// their local net coordinates. The same recipe serves every placement.
struct OwnPartWiring;

impl Fact for OwnPartWiring {
    type Key = TermKey;
    type Value = LocalWiring;
    const NAME: &'static str = "OwnPartWiring";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let bound = cx.get::<Bound>(term)?;
        let bound = bound_of(&bound).context("a part wiring recipe needs a bound specification")?;
        let specification = &bound.specification;
        let name = cx.ids().name(term);
        let module = &cx.design().modules[name];
        let nets = &cx.design().nets.types[name];
        let pools = cx.pool_terminals(term, specification)?;
        let pairs = fixed_pairs(module, bound, &pools)?;
        let required: BTreeSet<_> = specification
            .interfaces
            .values()
            .filter(|interface| interface.required)
            .flat_map(|interface| interface.binding.terminals().iter().map(String::as_str))
            .collect();
        let terminals: Vec<_> = pairs
            .into_iter()
            .map(|(bit, pin)| {
                let wire = match bit {
                    Bit::Wire(wire) => nets
                        .class_of_wire(wire)
                        .map_or(LocalTerminalWire::MissingClass, LocalTerminalWire::Net),
                    _ => LocalTerminalWire::Constant,
                };
                let required =
                    required.contains(specification.terminals[pin.0 as usize].id.as_str());
                (pin, wire, required)
            })
            .collect();
        // For repeated pin declarations retain the last binding, as the
        // old endpoint map did when its placed rows were inserted in order.
        let mut terminal_slots = HashMap::<Arc<str>, usize>::new();
        let terminal_names = terminals
            .iter()
            .enumerate()
            .map(|(slot, (pin, _, _))| {
                let id = specification.terminals[pin.0 as usize].id.as_str();
                let name = terminal_slots
                    .get_key_value(id)
                    .map_or_else(|| Arc::from(id), |(name, _)| Arc::clone(name));
                terminal_slots.insert(Arc::clone(&name), slot);
                name
            })
            .collect();
        let terminal_fault = terminals.iter().find_map(|(_, wire, _)| match wire {
            LocalTerminalWire::Net(_) => None,
            _ => Some(*wire),
        });
        Ok(LocalWiring {
            terminal_fault,
            slots_by_wire: LocalWiring::slots_by_wire(&terminals),
            pools: pools.into_owned(),
            terminals,
            terminal_slots,
            terminal_names,
        })
    }
}

#[derive(Clone, Copy)]
enum UniverseCells<'a> {
    All,
    Omit(&'a BTreeSet<LocalCell>),
    Pruned(&'a BTreeSet<LocalCell>),
    ChildBoundaries(&'a BTreeSet<LocalCell>),
    Repeated(&'a joined_contexts::RepeatedContexts),
    First,
}

impl UniverseCells<'_> {
    fn omits(self, cell: LocalCell) -> bool {
        match self {
            Self::All | Self::ChildBoundaries(_) => false,
            Self::First => cell != LocalCell(0),
            Self::Omit(cells) | Self::Pruned(cells) => cells.contains(&cell),
            Self::Repeated(contexts) => contexts.omitted.contains(&cell),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct OwnerBoundary {
    mode_limits: ExportedModeLimits,
    external: Aliases,
}

/// The placed shape is the same in every terminal context of a term.
enum UniverseScratch<'scratch, 'source> {
    Fresh,
    Shared(&'scratch mut Option<Universe<'source>>),
}

struct BoundaryWiring {
    aliases: Aliases,
    owner: Arc<OwnerBoundary>,
    export_observations: (usize, usize),
}

struct Universe<'a> {
    subtree_visits: usize,
    all: PlacedHierarchy<'a>,
    pooled_parts: BTreeMap<String, Arc<LocalWiring>>,
    terminal_nets: UniverseNets,
    boundary_replay: Option<boundary_replay::Replay>,
    fabric: FabricDef,
    sibling: BTreeMap<Option<String>, u32>,
    /// Direct leaf cells of the term (path, local cell): owners the term holds.
    leaves: BTreeMap<String, LocalCell>,
    /// The typed parameters of each part that states service resources (RT-ARCH-1046).
    service_parameters:
        BTreeMap<String, BTreeMap<String, fabric_verilog::specification::ParameterValue>>,
}

impl<'a> Universe<'a> {
    fn compose(
        cx: &BuildCx<'a>,
        term: TermKey,
        root_path: &HierarchyPath,
        selection: UniverseCells<'_>,
    ) -> Result<Self> {
        Self::compose_using(cx, term, root_path, selection, true)
    }

    fn compose_using(
        cx: &BuildCx<'a>,
        term: TermKey,
        root_path: &HierarchyPath,
        selection: UniverseCells<'_>,
        share: bool,
    ) -> Result<Self> {
        let prune_bare = matches!(selection, UniverseCells::Pruned(_));
        let reference = if share {
            // A failing structural recipe retains the placed check and its
            // exact first terminal and error.
            ReferenceNets::new_with_selection(cx, term, selection, prune_bare).ok()
        } else {
            None
        };
        let root = root_path.canonical();
        let body = reference.as_ref().map(ReferenceNets::body);
        let mut universe = Self {
            subtree_visits: 0,
            all: body.as_ref().map_or_else(
                || PlacedHierarchy::new(root_path),
                |body| PlacedHierarchy::new_shared(root_path, Arc::clone(body)),
            ),
            pooled_parts: Default::default(),
            terminal_nets: reference.map_or_else(
                || UniverseNets::Placed(Default::default()),
                UniverseNets::Shared,
            ),
            boundary_replay: None,
            fabric: FabricDef::new("universe"),
            sibling: BTreeMap::new(),
            leaves: BTreeMap::new(),
            service_parameters: BTreeMap::new(),
        };
        if let Some(body) = body {
            let mut physical = None;
            if let Some(part) = body.own() {
                universe.emit_part(part, &root, UNIVERSE, &mut physical)?;
            }
            universe.place_bodies(&body, (&root, 0), physical, true)?;
        } else {
            let mut physical = None;
            universe.enter(cx, term, UNIVERSE, (&root, 0), &mut physical)?;
            universe.visit(cx, term, (&root, 0), physical, true, selection)?;
            universe
                .terminal_nets
                .placed_mut()
                .expect("the placed net builder")
                .finish();
        }
        universe.all.order_components();
        Ok(universe)
    }

    fn net_view(&self) -> NetView<'_, 'a> {
        self.terminal_nets.view(&self.all)
    }

    fn checked_boundary(&mut self, reuse: bool) -> Result<(Arc<BoundaryWiring>, Option<usize>)> {
        if let Some(replay) = &self.boundary_replay {
            let checked = replay.check(&self.net_view())?;
            return Ok((Arc::clone(&replay.wiring), Some(checked)));
        }
        let mut nets = boundary_replay::Prepare::default();
        let prepare = reuse && matches!(self.terminal_nets, UniverseNets::Shared(_));
        let wiring = Arc::new(self.boundary_wiring(prepare.then_some(&mut nets))?);
        if prepare {
            self.boundary_replay = Some(nets.finish(Arc::clone(&wiring)));
        }
        Ok((wiring, None))
    }

    fn boundary_wiring(
        &self,
        mut prepare: Option<&mut boundary_replay::Prepare>,
    ) -> Result<BoundaryWiring> {
        let paths = Paths::Given(&self.all);
        let nets = self.net_view();
        let mut targets = ExportTargets::new(&self.all);
        let aliases = exports_resolving_targets(
            &self.all,
            |owner, interface| self.interface(owner, interface),
            &nets,
            true,
            |owner| self.all.has_checked_interior(owner),
            |owner, selector| targets.resolve(owner, selector),
            |source, target| {
                if let Some(prepare) = &mut prepare {
                    prepare.record(&nets, source, target);
                }
            },
        )?;
        let mode_limits = exported_mode_limits(&self.all, &aliases)?;
        let external = external_ports_in(&paths, &self.all, &aliases)?;
        Ok(BoundaryWiring {
            aliases,
            owner: Arc::new(OwnerBoundary {
                mode_limits,
                external,
            }),
            export_observations: targets.observations(),
        })
    }

    fn interface(&self, owner: &str, interface: &str) -> Option<&[String]> {
        let component = self.all.get(owner)?;
        match &component.specification.interfaces.get(interface)?.binding {
            TerminalBinding::Fixed { terminals } => Some(terminals),
            TerminalBinding::Pool { .. } => self
                .all
                .part_body(owner)
                .map(|part| &part.wiring)
                .or_else(|| self.pooled_parts.get(owner))?
                .pools
                .get(interface)
                .map(Vec::as_slice),
            TerminalBinding::Template { .. } => None,
        }
    }

    /// Enter a part: its component, its bindings, its hierarchy node and device row, its terminals
    /// on the nets of `classes`. `physical` is the nearest enclosing physical node.
    fn enter(
        &mut self,
        cx: &BuildCx<'_>,
        term: TermKey,
        local_name: &str,
        (canonical, placed): (&str, usize),
        physical: &mut Option<String>,
    ) -> Result<()> {
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&bound) else {
            return Ok(());
        };
        let name = cx.ids().name(term);
        let module = &cx.design().modules[name];
        if !bound.specification.service_resources.is_empty() {
            self.service_parameters
                .insert(canonical.to_owned(), module.typed_parameters.clone());
        }
        let arc = (*cx.get::<Bound>(term)?)
            .clone()
            .expect("a bound component has a specification");
        self.all.bind(placed, arc);
        let wiring = cx.get::<OwnPartWiring>(term)?;
        if !wiring.pools.is_empty() {
            self.pooled_parts
                .insert(canonical.to_owned(), Arc::clone(&wiring));
        }
        match wiring.terminal_fault {
            Some(LocalTerminalWire::Constant) => {
                bail!("constant on a physical attachment at {canonical}")
            }
            Some(LocalTerminalWire::MissingClass) => bail!("a port wire has a net class"),
            _ => {}
        }
        if let Some(nets) = self.terminal_nets.placed_mut() {
            nets.insert(placed, term, canonical.to_owned(), wiring);
        }
        place_facets(
            &mut self.fabric,
            &mut self.sibling,
            canonical,
            local_name,
            bound,
            physical,
        )
    }

    fn emit_part(
        &mut self,
        part: &universe_body::PartBody,
        path: &str,
        local_name: &str,
        physical: &mut Option<String>,
    ) -> Result<()> {
        if let Some(parameters) = &part.service_parameters {
            self.service_parameters
                .insert(path.to_owned(), parameters.clone());
        }
        part.emit(
            &mut self.fabric,
            &mut self.sibling,
            path,
            local_name,
            physical,
        )
    }

    /// Stream the named effects in authored preorder from the shared body.
    /// Parent labels and sibling ordinals are placement data.
    fn place_bodies(
        &mut self,
        body: &Frame,
        (path, ordinal): (&str, usize),
        physical: Option<String>,
        top: bool,
    ) -> Result<()> {
        {
            self.subtree_visits += 1;
        }
        for (cell, offset, checked_interior, child) in body.children() {
            let path = format!("{path}/{}", cell.path);
            let placed = ordinal + offset;
            self.all.insert_shared(&path, placed, &cell.segments)?;
            if top && checked_interior {
                self.all.mark_checked_interior(placed);
            }
            if top && cell.leaf {
                self.leaves.insert(path.clone(), cell.slot);
            }
            let mut below = physical.clone();
            if let Some(part) = child.own() {
                self.emit_part(part, &path, &cell.name, &mut below)?;
            }
            if child.entered() {
                self.place_bodies(child, (&path, placed), below, false)?;
            }
        }
        Ok(())
    }

    fn visit(
        &mut self,
        cx: &BuildCx<'a>,
        term: TermKey,
        path: (&str, usize),
        physical: Option<String>,
        top: bool,
        selection: UniverseCells<'_>,
    ) -> Result<()> {
        let ids = cx.ids();
        {
            self.subtree_visits += 1;
        }
        if let Some(nets) = self.terminal_nets.placed_mut() {
            let joins = cx.get::<BoundaryJoins>(term)?;
            nets.set_boundary(path.1, term, joins);
            if !top && matches!(selection, UniverseCells::All) {
                nets.mark_complete_child(path.1);
            }
        }
        if matches!(selection, UniverseCells::All) {
            // A bound root always descends through its reachable children.
            self.all.mark_complete_exports(path.1, term);
        }
        let cells = &ids.block(term).cells;
        let cells = match selection {
            UniverseCells::First => &cells[..1],
            _ => cells,
        };
        for (index, cell) in cells.iter().enumerate() {
            let local = LocalCell(index as u32);
            if selection.omits(local) {
                continue;
            }
            let child = ids.child(term, local);
            let canonical = format!("{}/{}", path.0, ids.paths(term).render(local));
            let placed = self.all.insert(&canonical, path.1, &cell.segments)?;
            if let Some(nets) = self.terminal_nets.placed_mut() {
                nets.add_child(path.1, local, placed);
            }
            let has_cells = !ids.block(child).cells.is_empty();
            if top && !has_cells {
                self.leaves.insert(canonical.clone(), local);
            }
            let (component, descend) = role(cx, child)?;
            let mut below = physical.clone();
            if component {
                self.enter(
                    cx,
                    child,
                    &cell.local_name,
                    (&canonical, placed),
                    &mut below,
                )?;
            }
            if descend && !(top && skips_descent(cx, term)?) {
                if matches!(selection, UniverseCells::ChildBoundaries(cells) if cells.contains(&local))
                {
                    self.all.mark_checked_interior(placed);
                    continue;
                }
                self.visit(
                    cx,
                    child,
                    (&canonical, placed),
                    below,
                    false,
                    UniverseCells::All,
                )?;
            }
        }
        Ok(())
    }
}

/// Physical hierarchy and device ports of an actual placement.
fn place_facets(
    fabric: &mut FabricDef,
    siblings: &mut BTreeMap<Option<String>, u32>,
    canonical: &str,
    local_name: &str,
    bound: &BoundSpecification,
    physical: &mut Option<String>,
) -> Result<()> {
    if let Some(kind) = hierarchy_node_kind(&bound.specification) {
        let sibling = siblings.entry(physical.clone()).or_default();
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: local_name.to_owned(),
            path: canonical.to_owned(),
            parent_path: physical.clone(),
            kind,
            logical_plane_ordinal: logical_plane_ordinal(bound)?,
            sibling_order: *sibling,
            traversal_order: fabric.graph_hierarchy.len().try_into()?,
        });
        *sibling += 1;
        *physical = Some(canonical.to_owned());
    }
    let (ports, nvlink_ports) = port_banks(canonical, bound)?;
    match bound.specification.kind {
        ComponentKind::Computer => fabric.computes.push(compute_def(
            canonical,
            local_name,
            bound,
            ports,
            nvlink_ports,
        )?),
        ComponentKind::Switch => {
            if let Some(kind) = crate::verilog::auxiliary_switch_kind(&bound.specification) {
                fabric
                    .auxiliary_switch_kinds
                    .insert(canonical.to_owned(), kind);
            }
            fabric
                .switches
                .push(switch_def(canonical, local_name, bound, ports)?);
        }
        _ => {}
    }
    Ok(())
}

/// The checked boundary maps from the same universe used for topology rows.
#[doc(hidden)]
pub struct UniverseBoundaryEvidence {
    pub aliases: BTreeMap<(String, String), (String, String)>,
    pub external: BTreeMap<(String, String), (String, String)>,
    pub terminal_nets: BTreeMap<(String, String), usize>,
}

#[doc(hidden)]
pub fn universe_boundary_evidence(
    cx: &BuildCx<'_>,
    term: TermKey,
) -> Result<UniverseBoundaryEvidence> {
    let path = HierarchyPath(vec![PathSegment::Instance {
        name: UNIVERSE.to_owned(),
    }]);
    let root = path.canonical();
    let prefix = format!("{root}/");
    let relative = |(path, terminal): Endpoint| {
        let owner = if path == root {
            ""
        } else {
            path.strip_prefix(&prefix).unwrap()
        };
        (owner.to_owned(), terminal)
    };
    let universe = Universe::compose(cx, term, &path, UniverseCells::All)?;
    let nets = universe.net_view();
    nets.verify_raw_peers()?;
    let entries = nets.entries().into_iter().collect::<BTreeMap<_, _>>();
    if matches!(universe.terminal_nets, UniverseNets::Shared(_)) {
        let placed = Universe::compose_using(cx, term, &path, UniverseCells::All, false)?;
        universe.all.verify_shape(&placed.all)?;
        ensure!(
            serde_json::to_value(&universe.fabric)? == serde_json::to_value(&placed.fabric)?,
            "the shared body changes a placed physical hierarchy or device facet"
        );
        let placed = placed.net_view();
        placed.verify_raw_peers()?;
        let expected = placed.entries().into_iter().collect::<BTreeMap<_, _>>();
        ensure!(
            entries == expected,
            "the shared frame changes a placed terminal net rank"
        );
    }
    let BoundaryWiring { aliases, owner, .. } = universe.boundary_wiring(None)?;
    let endpoints = |map: Aliases| {
        map.into_iter()
            .map(|(from, to)| (relative(from), relative(to)))
            .collect()
    };
    Ok(UniverseBoundaryEvidence {
        aliases: endpoints(aliases),
        external: endpoints(owner.external.clone()),
        terminal_nets: entries
            .into_iter()
            .map(|(endpoint, net)| (relative(endpoint), net))
            .collect(),
    })
}

/// The attachment of every terminal of the parts the universe answers for: the parts whose
/// nearest physical ancestor is the universe's term (the term itself only where nothing encloses
/// it). A part below a nested physical part is answered for by that part's own universe.
fn attachment_state(
    cx: &BuildCx<'_>,
    term: TermKey,
    u: &Universe<'_>,
    peers: &AttachmentPeers<'_>,
    root: &str,
    aliases: &crate::verilog_internal::Aliases,
    occupied: &BTreeSet<(String, String)>,
    bare: bool,
) -> Result<Vec<PartAttachment>> {
    let everything = super::board_check::class_has_no_connect(cx, cx.internal_class(term));
    let relevant = |bound: &fabric_verilog::specification::BoundSpecification| {
        everything || bound.specification.package.is_some()
    };
    if !u.all.iter().any(|(_, bound)| relevant(bound)) {
        return Ok(Vec::new());
    }
    let boundary = crate::verilog_internal::boundary_terminals_in(&u.all, &u.all, aliases)?;
    let linked =
        |endpoint: &(String, String)| occupied.contains(endpoint) || boundary.contains(endpoint);
    let physical = |path: &str| {
        u.all
            .get(path)
            .is_some_and(|b| physical_kind(b.specification.kind).is_some())
    };
    let mut out = Vec::new();
    for (path, bound) in u.all.iter() {
        if !relevant(bound) {
            continue;
        }
        let owner = u.all.parent_of(path, &physical);
        let mine = if path == root {
            bare
        } else {
            owner.map_or(true, |owner| owner == root)
        };
        if !mine {
            continue;
        }
        let mut terminals = Vec::new();
        for terminal in &bound.specification.terminals {
            let endpoint = (path.to_owned(), terminal.id.clone());
            let attached = crate::verilog_board::is_attached(
                &endpoint,
                peers,
                &u.net_view(),
                aliases,
                &linked,
            )?;
            terminals.push((
                terminal.id.clone(),
                attached,
                crate::verilog_board::pin_hint(bound, &terminal.id),
            ));
        }
        let relative = if path == root {
            String::new()
        } else {
            path.strip_prefix(&format!("{root}/"))
                .unwrap_or(path)
                .to_owned()
        };
        out.push(PartAttachment {
            path: relative,
            packaged: bound.specification.package.is_some(),
            terminals,
        });
    }
    Ok(out)
}

/// Lower the universe of `term` and keep what its own owners hold.
/// The service bindings of one universe, relative to its root: the typed path of every part, the
/// typed parameters of the parts that state service resources and the ends of each service relation,
/// resolved on the nets of the universe exactly as the flat lowering resolves them
/// (`verilog_services::bindings_of`). No placement is listed: the value is the class's.
fn class_service_bindings(
    u: &Universe<'_>,
    peers: &AttachmentPeers<'_>,
    root: &str,
) -> Result<Option<crate::verilog_services::ServiceBindings>> {
    use crate::verilog_services::{relation_ends, RelationBinding, ServiceBindings};
    use fabric_model::normalized::relativize_str;
    if !u
        .all
        .iter()
        .any(|(_, bound)| crate::verilog_services::authors(bound))
    {
        return Ok(None);
    }
    // Relative to the root, without the marker the rows spell it with: the path a part has below
    // the term, empty for the term itself.
    let relative = |path: &str| {
        relativize_str(path, root)
            .unwrap_or_else(|| path.to_owned())
            .trim_start_matches('\u{1}')
            .trim_start_matches('/')
            .to_owned()
    };
    let none = crate::verilog_internal::Aliases::default();
    let mut paths = BTreeMap::new();
    for (path, _) in u.all.iter() {
        let mut typed = u.all.path(path).into_owned();
        typed.0.remove(0);
        paths.insert(relative(path), typed);
    }
    let mut relations = BTreeMap::new();
    for (path, bound) in u.all.iter() {
        let Some(spec) = &bound.specification.service_link else {
            continue;
        };
        let ends = relation_ends(path, spec, &u.all, peers, &u.net_view(), &none)?;
        relations.insert(
            relative(path),
            RelationBinding {
                from: (relative(&ends.from.0), ends.from.1),
                to: (relative(&ends.to.0), ends.to.1),
            },
        );
    }
    let parameters = u
        .service_parameters
        .iter()
        .map(|(path, parameters)| (relative(path), parameters.clone()))
        .collect();
    Ok(Some(
        ServiceBindings::world(paths, relations).with_parameters(parameters),
    ))
}

fn attach_universe_service_topology(
    u: &Universe<'_>,
    peers: &AttachmentPeers<'_>,
    nets: &NetView<'_, '_>,
    fabric: &mut FabricDef,
) -> Result<()> {
    let Some(view) = fabric.internal_topology.as_mut() else {
        return Ok(());
    };
    let in_universe = |path: &str| u.all.contains_key(path) && !u.all.has_checked_interior(path);
    let mut service_links = if u
        .all
        .iter()
        .any(|(_, bound)| bound.specification.service_link.is_some())
    {
        crate::verilog_services::universe_links(&u.all, &u.all, peers, nets, in_universe)?
    } else {
        BTreeMap::new()
    };
    // The published topology and its island census must see the same resources
    // and edges. Device-scope relations can join a NIC to its owner's interior
    // even when the ordinary cable and hub projection has no such vertices.
    for instance in &mut view.instances {
        if !in_universe(&instance.owner_path) {
            continue;
        }
        if let Some(bound) = u.all.get(&instance.owner_path).filter(|b| {
            b.specification.kind.is_device() && !b.specification.service_resources.is_empty()
        }) {
            instance.topology.resources = bound
                .specification
                .service_resources
                .iter()
                .map(|r| fabric_model::internal_topology::ServiceResource {
                    id: r.id.clone(),
                    capacity_bytes_per_second: None,
                })
                .collect();
        }
        if let Some(links) = service_links.remove(&instance.owner_path) {
            instance.topology.links.extend(links);
        }
    }
    ensure!(service_links.is_empty(), "missing service owner topology");
    Ok(())
}

fn collect_context_ends(
    cx: &BuildCx<'_>,
    term: TermKey,
    root: &str,
    context: Option<&super::terminal_ends::EndContext>,
    all: &PlacedHierarchy<'_>,
    root_device_ends: &mut BTreeSet<(String, String)>,
    terminal_ends: &mut BTreeSet<(String, String)>,
) {
    let Some(context) = context else {
        return;
    };
    for (owner, terminal) in &context.ends {
        let path = if owner.is_empty() {
            root.to_owned()
        } else {
            format!("{root}/{owner}")
        };
        if !all.contains_key(&path) {
            continue;
        }
        if owner.is_empty() {
            root_device_ends.insert((path, terminal.clone()));
        } else {
            terminal_ends.insert((path, terminal.clone()));
        }
    }
    if context.end_boxes.is_empty() {
        return;
    }
    let ids = cx.ids();
    let mut cell_maps: HashMap<TermKey, HashMap<String, LocalCell>> = HashMap::new();
    for (path, _) in all.iter() {
        let Some(rel) = path
            .strip_prefix(root)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            continue;
        };
        let mut cur = term;
        let mut rest = rel;
        let mut chain: Vec<(TermKey, LocalCell)> = Vec::new();
        let mut ok = true;
        while !rest.is_empty() {
            let map = cell_maps.entry(cur).or_insert_with(|| {
                let paths = ids.paths(cur);
                (0..ids.block(cur).cells.len())
                    .map(|i| {
                        let cell = LocalCell(i as u32);
                        (paths.render(cell), cell)
                    })
                    .collect()
            });
            let mut pos = 0;
            let mut matched = None;
            loop {
                let next_slash = rest[pos..].find('/').map(|i| pos + i);
                let prefix = next_slash.map_or(rest, |end| &rest[..end]);
                if let Some(&cell) = map.get(prefix) {
                    let after = next_slash.map_or("", |end| &rest[end + 1..]);
                    matched = Some((cell, after));
                }
                let Some(end) = next_slash else {
                    break;
                };
                pos = end + 1;
            }
            let Some((cell, after)) = matched else {
                ok = false;
                break;
            };
            chain.push((cur, cell));
            cur = ids.child(cur, cell);
            rest = after;
        }
        if !ok {
            continue;
        }
        for (hops, terminal) in &context.end_boxes {
            if super::placement_runs::ordinal_of(hops, &chain).is_some() {
                terminal_ends.insert((path.to_owned(), terminal.clone()));
            }
        }
    }
}

fn lower_universe<'source>(
    cx: &BuildCx<'source>,
    term: TermKey,
    bare: bool,
    ends: Option<&super::terminal_ends::Ends>,
    terminal_context: u32,
    selection: UniverseCells<'_>,
    scratch: UniverseScratch<'_, 'source>,
) -> Result<TopologyOf> {
    let ids = cx.ids();
    let mut out = TopologyOf::default();
    let shallow = skips_descent(cx, term)?;
    out.parts = PartTable::for_term(cx, term, !shallow)?;
    // A universe that stops at its own cells still has the topology view of what lies below: the
    // universes of the spec-less cells hold it (RT-ARCH-1028).
    if shallow {
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(term, cell);
            if ids.block(child).cells.is_empty() || bound_of(&cx.get::<Bound>(child)?).is_some() {
                continue;
            }
            let child_view = match ends
                .filter(|ends| ends.needs_variants() && ends.contexts(term).is_some())
            {
                Some(ends) => {
                    let ordinal = ends.child_context(child, term, terminal_context, cell) as usize;
                    contextual_owner_topologies(cx, child)?[ordinal].view
                }
                None => cx.get::<InternalTopology>(cx.internal_class(child))?.view,
            };
            out.view |= child_view;
        }
    }
    if !out.parts.has_internal() {
        return Ok(out);
    }
    let root_path = HierarchyPath(vec![PathSegment::Instance {
        name: UNIVERSE.to_owned(),
    }]);
    let root = root_path.canonical();
    // A term that is no physical node owns nothing by itself: what it holds belongs to the
    // enclosing owner, whose universe holds it. Alone it is the top of its own chain only where
    // nothing encloses it (`bare`); lowering it elsewhere would see links cross owners that the
    // enclosure joins. Its device forwarding needs no owner.
    let own = cx.get::<Bound>(term)?;
    let physical = bound_of(&own).is_some_and(|b| physical_kind(b.specification.kind).is_some());
    if !physical && !bare {
        out.required = forwarded_required(cx, term, &out.parts, &root_path)?;
        return Ok(out);
    }
    let reuse_boundary = matches!(&scratch, UniverseScratch::Shared(_))
        && ends
            .and_then(|ends| ends.contexts(term))
            .is_some_and(|contexts| contexts.len() > 1);
    let mut fresh;
    let (_new, u, mut fabric) = match scratch {
        UniverseScratch::Fresh => {
            fresh = Universe::compose(cx, term, &root_path, selection)?;
            let fabric = std::mem::take(&mut fresh.fabric);
            (true, &mut fresh, fabric)
        }
        UniverseScratch::Shared(shared) => {
            let new = shared.is_none();
            let universe = match shared {
                Some(universe) => universe,
                None => shared.insert(Universe::compose(cx, term, &root_path, selection)?),
            };
            // Each context fills in its own checked physical topology. The
            // placed hierarchy and local net ranks stay in the shared universe.
            let fabric = universe.fabric.clone();
            (new, universe, fabric)
        }
    };
    let previous_peer_work = u.terminal_nets.closed_peer_work();
    let previous_mate_work = u.terminal_nets.internal_mate_work();
    let context = ends
        .and_then(|ends| ends.contexts(term))
        .map(|contexts| &contexts[terminal_context as usize]);
    u.terminal_nets
        .join_coordinates(context.map_or(&[], |context| context.inherited_nets.as_slice()));
    let (boundary, _replayed_pairs) = match u.checked_boundary(reuse_boundary) {
        Ok(boundary) => boundary,
        Err(error) => match placed_export_wiring::resolve(cx, term, &u.net_view(), &error) {
            Some(placed_export_wiring::Resolution::Reject(placed)) => return Err(placed),
            Some(placed_export_wiring::Resolution::Join(partition)) => {
                u.terminal_nets.join_roots(&partition);
                u.checked_boundary(reuse_boundary)?
            }
            None => return Err(error),
        },
    };
    let aliases = &boundary.aliases;
    let OwnerBoundary {
        mode_limits: exported_modes,
        external,
    } = boundary.owner.as_ref();
    let nets = u.net_view();
    let peers = AttachmentPeers::joined(&nets, aliases);
    let paths = Paths::Given(&u.all);
    let catalog = cx.catalog()?;
    let mut occupied = BTreeSet::new();
    // The terminals a connection ends on that are no port of a device or a panel, below this
    // term (RT-ARCH-959): those of the parts the universe holds. The ends of the term's own
    // device are listed by the owner that carries it; here they only bind its exported terminals.
    let mut terminal_ends = BTreeSet::new();
    let mut root_device_ends = BTreeSet::new();
    collect_context_ends(
        cx,
        term,
        &root,
        context,
        &u.all,
        &mut root_device_ends,
        &mut terminal_ends,
    );
    let lowered = lower_in_bounded(
        &paths,
        &u.all,
        &peers,
        &nets,
        aliases,
        exported_modes,
        external,
        &terminal_ends,
        &root_device_ends,
        &catalog,
        &mut fabric,
        &mut occupied,
        &Default::default(),
    )
    .map_err(|error| diagnose_inherited_link_peer(cx, term, ends, aliases, &nets, error))?;
    out.attachments = attachment_state(cx, term, u, &peers, &root, aliases, &occupied, bare)?;
    {
        out.template_observation = lowered.template_observation;
        out.draft_link_work = lowered.link_work;
        let work = u.terminal_nets.internal_mate_work();
        out.internal_mate_work = (work.0 - previous_mate_work.0, work.1 - previous_mate_work.1);
        out.normalized_net_count = peers.normalized_count();
        let work = u.terminal_nets.closed_peer_work();
        out.closed_peer_work = (work.0 - previous_peer_work.0, work.1 - previous_peer_work.1);
        out.universe_subtree_visits = if _new { u.subtree_visits } else { 0 };
        if let Some(count) = _replayed_pairs {
            out.replayed_export_net_pairs = count;
        } else {
            (out.export_hierarchy_probes, out.shared_export_targets) = boundary.export_observations;
        }

        out.terminal_net_owner_keys = u.terminal_nets.owner_count();
        out.reference_net_shapes = u.terminal_nets.reference_shapes();
        (out.raw_attachment_rows, out.raw_attachment_storage_bytes) =
            u.terminal_nets.peer_storage();
        (
            out.local_net_plans,
            out.local_net_rank_rows,
            out.local_net_rank_bytes,
        ) = u.terminal_nets.plan_observation();
        out.placed_component_storage_bytes = u.all.component_storage_bytes();
        out.placed_hierarchy_storage_bytes = u.all.storage_bytes();
    }
    let projection = lowered.projection.map_err(anyhow::Error::msg)?;
    crate::verilog_nvlink::project_hierarchy(&mut fabric, &projection)?;
    if fabric.internal_topology.is_none() {
        return Ok(out);
    }
    let mine = |path: &str| path == root || u.leaves.contains_key(path);
    let relative = |value: Value| relativize(value, &root).map_err(anyhow::Error::msg);
    let physical_root = u
        .all
        .get(&root)
        .is_some_and(|b| physical_kind(b.specification.kind).is_some());
    let leaf_part = |path: &str| -> Result<Option<InternalPart>> {
        if path == root {
            return Ok(None);
        }
        Ok(Some(out.parts.leaf_part(u.leaves[path])?))
    };
    // The device-scope service relations the owners of this universe carry (4b.5d): resolved on
    // the nets of the universe by the code of the flat lowering, appended after the internal links.
    out.service_bindings = class_service_bindings(u, &peers, &root)?;
    attach_universe_service_topology(u, &peers, &nets, &mut fabric)?;
    out.view = true;
    match selection {
        UniverseCells::All => {
            match super::unit_graph::universe_islands_with_anchors(
                &fabric,
                &root,
                cx.ids().name(term),
            )? {
                Ok((islands, anchors)) => {
                    out.islands = Some(Ok(islands));
                    out.island_anchors = Some(anchors);
                }
                Err(reason) => {
                    out.islands = Some(Err(reason));
                }
            }
        }
        UniverseCells::Repeated(contexts) => {
            let names = cx.get::<super::constraints::CellIndex>(term)?;
            let group_of = |path: &str| {
                let relative = path.strip_prefix(&root)?.strip_prefix('/')?;
                let cell = std::iter::once(relative.len())
                    .chain(relative.rmatch_indices('/').map(|(end, _)| end))
                    .find_map(|end| names.cell_named(&relative[..end]))?;
                let group = *contexts.groups.get(&cell)?;
                Some((group, contexts.copies[group]))
            };
            if let Some((islands, anchors)) = super::unit_graph::repeated_universe_census(
                cx,
                term,
                &fabric,
                &root,
                cx.ids().name(term),
                group_of,
                &contexts.group_copies,
            ) {
                out.islands = Some(Ok(islands));
                out.island_anchors = Some(anchors);
            }
        }
        UniverseCells::Omit(_)
        | UniverseCells::Pruned(_)
        | UniverseCells::ChildBoundaries(_)
        | UniverseCells::First => {}
    };
    let view = fabric
        .internal_topology
        .as_ref()
        .expect("censused topology");
    let mut bodies = owned_topology::Bodies::default();
    for instance in &view.instances {
        if !mine(&instance.owner_path) {
            continue;
        }
        out.owned.push(bodies.instance(
            instance,
            &root,
            leaf_part(&instance.owner_path)?,
            !(instance.owner_path == root && physical_root),
        )?);
    }
    let mut placement_prefixes = placement_prefix::PlacementPrefixes::new(cx);
    for link in view.logical_links.iter() {
        ensure!(
            link.owner_path == root,
            "rack logical link {} is owned below its rack: {} (not composed yet)",
            link.id,
            link.owner_path
        );
        let mut owner_chain = None;
        let paths = [
            link.id.as_cow(),
            link.from_port.as_cow(),
            link.to_port.as_cow(),
        ];
        for path in &paths {
            let deepest = placement_prefixes.deepest(term, &root, path, selection, shallow)?;
            owner_chain = match (owner_chain, deepest) {
                (None, d) => d,
                (Some(a), Some(d)) => {
                    // The common placement prefix: the shorter when one holds the other.
                    if d.starts_with(&a) {
                        Some(a)
                    } else if a.starts_with(&d) {
                        Some(d)
                    } else {
                        bail!(
                            "rack logical link {} spans placements {a} and {d} (not composed yet)",
                            link.id
                        )
                    }
                }
                (Some(a), None) => Some(a),
            };
            // All placed prefixes are beneath this root. Its identity is
            // already the common owner regardless of any remaining endpoints.
            if owner_chain == Some(root.as_str()) {
                break;
            }
        }
        ensure!(
            owner_chain == Some(root.as_str()),
            "rack logical link {} is owned by a placement below its rack (not composed yet)",
            link.id
        );
        out.logical_links
            .push(relative(serde_json::to_value(&link)?)?);
    }
    {
        out.logical_ownership_probes = placement_prefixes.probes;
    }
    if let Some(error) = lowered.coverage_error {
        return Err(error);
    }
    out.required = view
        .required_nvlink_ports
        .iter()
        .filter(|port| {
            port.rsplit_once('/')
                .is_some_and(|(device, _)| mine(device))
        })
        .map(|port| {
            fabric_model::normalized::relativize_str(port, &root).unwrap_or_else(|| port.clone())
        })
        .collect();
    let mut chips = BTreeMap::new();
    let mut order = Vec::new();
    for owner in projection.ports.values() {
        let Some(component) = &owner.component else {
            continue;
        };
        if owner.envelope != root || chips.contains_key(&owner.path) {
            continue;
        }
        let typed = u.all.path(&owner.path);
        let node = ChipNode {
            segments: typed.0[1..].to_vec(),
            local_id: component.clone(),
            path: owner
                .path
                .strip_prefix(&format!("{root}/"))
                .unwrap_or(&owner.path)
                .to_owned(),
            kind: owner.kind.clone(),
        };
        order.push(owner.path.clone());
        chips.insert(owner.path.clone(), node);
    }
    out.chips = order
        .into_iter()
        .map(|p| chips.remove(&p).unwrap())
        .collect();
    if physical_root
        && matches!(selection, UniverseCells::All)
        && bound_of(&own).is_some_and(|bound| bound.specification.kind.is_device())
        && out.owned.iter().any(|owned| owned.part.is_none())
    {
        out.boundary = Some(Arc::clone(&boundary.owner));
    }
    {
        out.normalized_net_count = peers.normalized_count();
        let work = u.terminal_nets.closed_peer_work();
        out.closed_peer_work = (work.0 - previous_peer_work.0, work.1 - previous_peer_work.1);
        out.universe_subtree_visits = if _new { u.subtree_visits } else { 0 };
    }
    Ok(out)
}

/// The required NVLink ports of the forwarding switches a term holds as leaf cells, from their
/// forwarding alone (an owner's bindings are another owner's rows).
fn forwarded_required(
    cx: &BuildCx<'_>,
    term: TermKey,
    parts: &PartTable,
    root: &HierarchyPath,
) -> Result<Vec<String>> {
    if !has_leaf_forwarding(cx, term)? {
        return Ok(Vec::new());
    }
    let ids = cx.ids();
    let prefix = root.canonical();
    let mut components = crate::verilog::BoundComponents::new();
    let mut view = fabric_model::internal_topology::InternalTopologyView::default();
    for (cell, child, _) in parts.leaves() {
        let bound = cx.get::<Bound>(child)?;
        let Some(spec) = bound_of(&bound).filter(|b| forwards(b)) else {
            continue;
        };
        let path = root.joined(ids.paths(term).segments(cell)).canonical();
        components.insert(path.clone(), (*bound).clone().expect("bound"));
        view.device_forwarding
            .push(fabric_model::internal_topology::DeviceLogicalForwarding {
                owner_path: path.clone(),
                forwarding: fabric_model::internal_topology::PortForwarding::AllPorts,
                port_modes: forwarding_port_modes(spec)
                    .into_iter()
                    .map(|(id, modes)| (format!("{path}/{}", escape(&id)), modes))
                    .collect(),
            });
    }
    Ok(required_nvlink_ports(&components, &view)?
        .iter()
        .map(|port| {
            fabric_model::normalized::relativize_str(port, &prefix).unwrap_or_else(|| port.clone())
        })
        .collect())
}

/// `LogicalLinks`: the rack-scope logical links the term's rack owns, resolved through the nets to
/// the device boundary ports they reach (the flat code's `external` lookup), with its checks.
pub struct LogicalLinks;

impl Fact for LogicalLinks {
    type Key = InternalClass;
    type Value = Vec<Value>;
    const NAME: &'static str = "LogicalLinks";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<Self::Value> {
        let (owned, _) = topology_for_rows(cx, class)?;
        Ok(owned.map_or_else(Vec::new, |topology| topology.logical_links.clone()))
    }
}

/// What a class holds of the NVLink projection.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NvlinkOf {
    /// The required boundary ports of the devices the term holds, sorted, relative to the term.
    pub required: Vec<String>,
    /// The hierarchy nodes of the chips that own the NVLink ports of the term's own device.
    pub chips: Vec<ChipNode>,
}

/// `NvlinkPorts`: the required NVLink boundary ports and the chip hierarchy nodes of a class,
/// from the owners the NVLink projection finds for the expected ports.
pub struct NvlinkPorts;

impl Fact for NvlinkPorts {
    type Key = InternalClass;
    type Value = NvlinkOf;
    const NAME: &'static str = "NvlinkPorts";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<Self::Value> {
        let (owned, _) = topology_for_rows(cx, class)?;
        let Some(topology) = owned else {
            return Ok(NvlinkOf::default());
        };
        Ok(NvlinkOf {
            required: topology.required.clone(),
            chips: topology.chips.clone(),
        })
    }
}

/// A term's own inherited quotient has no endpoint from another owner.
/// Resolve an apparently missing exported link end in the actual enclosing
/// graph before selecting a physical-ownership diagnostic.
fn diagnose_inherited_link_peer(
    cx: &BuildCx<'_>,
    term: TermKey,
    ends: Option<&super::terminal_ends::Ends>,
    aliases: &Aliases,
    nets: &NetView<'_, '_>,
    error: anyhow::Error,
) -> anyhow::Error {
    use crate::verilog_internal::{InternalLinkPeerError, TerminalNetLookup};
    let Some(InternalLinkPeerError::Missing(endpoint)) =
        error.downcast_ref::<InternalLinkPeerError>()
    else {
        return error;
    };
    let root = cx.ids().root();
    if root == term
        || nets
            .net_of(endpoint)
            .and_then(|net| nets.root_coordinate(net))
            .is_none()
        || !aliases.values().any(|target| target == endpoint)
        || !matches!(skips_descent(cx, root), Ok(false))
    {
        return error;
    }
    let actual = lower_universe(
        cx,
        root,
        true,
        ends,
        0,
        UniverseCells::All,
        UniverseScratch::Fresh,
    );
    let Some(InternalLinkPeerError::CrossesOwner { endpoint, .. }) = actual
        .as_ref()
        .err()
        .and_then(|cause| cause.downcast_ref::<InternalLinkPeerError>())
    else {
        return error;
    };
    let Some(endpoint) = endpoint
        .strip_prefix(UNIVERSE)
        .and_then(|path| path.strip_prefix('/'))
    else {
        return error;
    };
    InternalLinkPeerError::CrossesOwner {
        endpoint: endpoint.to_owned(),
        placed: true,
    }
    .into()
}

/// Word an error from the universe with the real path of the term's first placement.
fn name_the_universe(cx: &BuildCx<'_>, term: TermKey, error: anyhow::Error) -> anyhow::Error {
    if error.is::<placed_export_wiring::PlacedExportError>() {
        return error;
    }
    let at = cx
        .get::<super::constraints::FirstPlacement>(term)
        .map(|chain| super::constraints::render_chain(cx.ids(), &chain))
        .unwrap_or_default();
    name_universe_at(cx, term, &at, error)
}

fn name_universe_at(
    cx: &BuildCx<'_>,
    term: TermKey,
    at: &str,
    error: anyhow::Error,
) -> anyhow::Error {
    if error.is::<placed_export_wiring::PlacedExportError>()
        || matches!(
            error.downcast_ref::<crate::verilog_internal::InternalLinkPeerError>(),
            Some(crate::verilog_internal::InternalLinkPeerError::CrossesOwner { placed: true, .. })
        )
    {
        return error;
    }
    let message = format!("{error:#}")
        .replace(
            &format!("{UNIVERSE}/"),
            &if at.is_empty() {
                String::new()
            } else {
                format!("{at}/")
            },
        )
        .replace(UNIVERSE, at);
    anyhow!("{} (internal topology of {})", message, cx.ids().name(term))
}

/// The topology of a term at every distinct terminal-end context.
pub struct ContextTopologies;

impl Fact for ContextTopologies {
    type Key = TermKey;
    type Value = Vec<TopologyOf>;
    const NAME: &'static str = "ContextTopologies";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let ends = super::terminal_ends::terminal_end_contexts(cx)?
            .context("a terminal context requires terminal ends")?;
        let enclosures = cx.get::<Enclosures>(super::constraints::Whole)?;
        let bare = enclosures[term.index()].below_none;
        let contexts = ends.contexts(term).unwrap_or_default();
        let mut shared = None;
        contexts
            .iter()
            .enumerate()
            .map(|(ordinal, context)| {
                lower_universe(
                    cx,
                    term,
                    bare,
                    Some(&ends),
                    ordinal as u32,
                    UniverseCells::All,
                    if contexts.len() > 1 {
                        UniverseScratch::Shared(&mut shared)
                    } else {
                        UniverseScratch::Fresh
                    },
                )
                .map_err(|error| {
                    let ids = cx.ids();
                    let mut parent = ids.root();
                    let mut names = Vec::new();
                    for &cell in &context.first {
                        let cell = LocalCell(cell);
                        names.push(ids.paths(parent).render(cell));
                        parent = ids.child(parent, cell);
                    }
                    name_universe_at(cx, term, &names.join("/"), error)
                })
            })
            .collect()
    }
}

/// A physical scope with portless copies of one leaf-device cabling block.
/// The identical leaf devices own no internal components and their closed
/// nets cannot meet siblings. Check one copy under its real enclosing owner.
fn closed_compute_copies(
    cx: &BuildCx<'_>,
    term: TermKey,
    ends: Option<&super::terminal_ends::Ends>,
) -> Result<bool> {
    let ids = cx.ids();
    let block = ids.block(term);
    let &[child] = ids.distinct_children(term) else {
        return Ok(false);
    };
    if block.cells.len() < 2 || !block.ports.is_empty() {
        return Ok(false);
    }
    let binding = cx.get::<Bound>(term)?;
    let Some(owner) = bound_of(&binding) else {
        return Ok(false);
    };
    let plain = |bound: &BoundSpecification| {
        bound.numa.is_none()
            && !bound.specification.inventory_complete
            && bound.specification.package.is_none()
            && bound.specification.internal_link.is_none()
            && !crate::verilog_services::authors(bound)
            && bound
                .specification
                .terminals
                .iter()
                .all(|terminal| terminal.export.is_none())
    };
    if owner.specification.kind != ComponentKind::Datacenter
        || !owner.specification.terminals.is_empty()
        || !plain(owner)
        || bound_of(&cx.get::<Bound>(child)?).is_some()
        || !ids.block(child).ports.is_empty()
        || ends.is_some_and(|ends| {
            ends.needs_variants()
                && !cx
                    .class_terms(cx.internal_class(term))
                    .iter()
                    .all(|&m| has_plain_terminal_contexts(cx, m, ends))
        })
        || !super::board_check::class_has_no_owner_checks(cx, cx.internal_class(term))
    {
        return Ok(false);
    }
    let child_block = ids.block(child);
    for &part in ids.distinct_children(child) {
        let binding = cx.get::<Bound>(part)?;
        let Some(bound) = bound_of(&binding) else {
            return Ok(false);
        };
        if !ids.block(part).cells.is_empty()
            || !matches!(
                bound.specification.kind,
                ComponentKind::Computer | ComponentKind::Cable
            )
            || !plain(bound)
        {
            return Ok(false);
        }
    }
    let in_range = block
        .cells
        .len()
        .checked_mul(child_block.cells.len())
        .is_some_and(|size| size < u32::MAX as usize);
    Ok(in_range && disjoint_child_paths(ids, term))
}

/// `InternalTopology`: the owners a term holds, lowered once per class.
pub struct InternalTopology;

impl Fact for InternalTopology {
    type Key = InternalClass;
    type Value = TopologyOf;
    const NAME: &'static str = "InternalTopology";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<TopologyOf> {
        let terms = cx.class_terms(class);
        let term = terms[0];
        let enclosures = cx.get::<Enclosures>(super::constraints::Whole)?;
        let bare = terms.iter().any(|t| enclosures[t.0 as usize].below_none);
        // The design-wide terminal ends first: a refusal of theirs is not a fault of this universe.
        let ends = super::terminal_ends::terminal_end_contexts(cx)?;
        if term == cx.ids().root() {
            if let Ok(Some(topology)) = mixed_owner_topology(
                cx,
                class,
                &enclosures,
                ends.as_deref(),
                BareProjection::Islands,
            ) {
                return Ok(topology);
            }
        }
        if closed_compute_copies(cx, term, ends.as_deref())? {
            if let Ok(topology) = lower_universe(
                cx,
                term,
                bare,
                ends.as_deref(),
                0,
                UniverseCells::First,
                UniverseScratch::Fresh,
            ) {
                if !topology.view && topology.attachments.is_empty() {
                    return Ok(topology);
                }
            }
        }
        lower_universe(
            cx,
            term,
            bare,
            ends.as_deref(),
            0,
            UniverseCells::All,
            UniverseScratch::Fresh,
        )
        .map_err(|e| name_the_universe(cx, term, e))
    }
}

/// The class universe when it can emit itself or a direct cell as an owner.
/// Keep the design-wide binding and terminal-end checks on the empty path.
pub fn topology_for_owners(
    cx: &BuildCx<'_>,
    class: InternalClass,
) -> Result<Option<Arc<TopologyOf>>> {
    Ok((*cx.get::<OwnerTopology>(class)?).clone())
}

/// The self-owned physical topology, indexed by actual term. Readers that
/// only need the term's local body share an already checked owner projection.
pub(super) struct TermPhysicalTopology;

impl Fact for TermPhysicalTopology {
    type Key = TermKey;
    type Value = Option<OwnedTopology>;
    const NAME: &'static str = "TermPhysicalTopology";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        Ok(
            topology_for_owners(cx, cx.internal_class(term))?.and_then(|topology| {
                topology
                    .owned
                    .iter()
                    .find(|row| row.part.is_none())
                    .cloned()
            }),
        )
    }
}

/// Island evidence from the rack's already checked child references and owned links.
pub(super) fn checked_rack_islands(
    cx: &BuildCx<'_>,
    class: InternalClass,
) -> Result<Arc<Option<super::unit_graph::UniverseIslands>>> {
    cx.get::<rack_owner::RackIslands>(class)
}

/// Service bindings can be required at the containing term even when each
/// physical child has an isolated boundary.
struct HasUniverseServices;

impl Fact for HasUniverseServices {
    type Key = TermKey;
    type Value = bool;
    const NAME: &'static str = "HasUniverseServices";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
        if bound_of(&cx.get::<Bound>(term)?).is_some_and(crate::verilog_services::authors) {
            return Ok(true);
        }
        for &child in cx.ids().distinct_children(term) {
            let (component, descend) = role(cx, child)?;
            if (component || descend) && *cx.get::<Self>(child)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A bare wrapper of portless modules has disjoint child universes. Each child retains its
/// internal links and exports. The wrapper has no immediate owner, term-local disclosures or
/// terminal-end variants to rederive, and its view can read its existing child class facts.
pub(super) struct ClosedChildUniverses;

fn disjoint_child_paths(ids: &TermIds<'_>, term: TermKey) -> bool {
    let len = ids.block(term).cells.len();
    let paths: BTreeSet<_> = (0..len)
        .map(|slot| ids.paths(term).render(LocalCell(slot as u32)))
        .collect();
    paths.len() == len
        && paths.iter().all(|path| {
            !path.is_empty()
                && !path
                    .match_indices('/')
                    .any(|(at, _)| paths.contains(&path[..at]))
        })
}

/// The view of a bare wrapper containing only independent physical owners.
/// With no terminal at a child's boundary, its attachment checks belong to
/// that child. The wrapper contributes neither topology rows nor board pads.
struct PhysicalChildViews;

struct ChildViews {
    topology: bool,
    service_bindings: bool,
}

impl Fact for PhysicalChildViews {
    type Key = InternalClass;
    type Value = Option<ChildViews>;
    const NAME: &'static str = "PhysicalChildViews";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<Self::Value> {
        let ids = cx.ids();
        let members = cx.class_terms(class);
        let term = members[0];
        let enclosures = cx.get::<Enclosures>(super::constraints::Whole)?;
        let ends = super::terminal_ends::terminal_end_contexts(cx)?;
        if let Some(ends) = ends.as_deref().filter(|e| e.needs_variants()) {
            if !members
                .iter()
                .all(|&m| has_plain_terminal_contexts(cx, m, ends))
            {
                return Ok(None);
            }
        }
        let mut has_portful = false;
        for &member in members {
            let enclosure = enclosures[member.index()];
            let block = ids.block(member);
            if !enclosure.below_none
                || enclosure.below_a_part
                || block.cells.is_empty()
                || bound_of(&cx.get::<Bound>(member)?).is_some()
            {
                return Ok(None);
            }
            if !block.ports.is_empty() {
                has_portful = true;
                if ends
                    .as_deref()
                    .is_some_and(|e| !has_plain_terminal_contexts(cx, member, e))
                {
                    return Ok(None);
                }
            }
            for &child in ids.distinct_children(member) {
                let binding = cx.get::<Bound>(child)?;
                let child_role = role(cx, child)?;
                match bound_of(&binding) {
                    Some(bound)
                        if physical_kind(bound.specification.kind).is_some()
                            && child_role == (true, true)
                            && bound.specification.package.is_none()
                            && bound
                                .specification
                                .terminals
                                .iter()
                                .all(|t| t.export.is_none()) =>
                    {
                        if !bound.specification.terminals.is_empty()
                            || !ids.block(child).ports.is_empty()
                        {
                            has_portful = true;
                        }
                    }
                    Some(_) if child_role == (false, false) => {}
                    Some(_) => return Ok(None),
                    None => {
                        let child_class = cx.internal_class(child);
                        let representative = cx.class_terms(child_class)[0];
                        if ids.block(representative).height >= block.height
                            || !matches!(cx.get::<Self>(child_class), Ok(view) if view.is_some())
                        {
                            return Ok(None);
                        }
                        if !ids.block(child).ports.is_empty() {
                            has_portful = true;
                        }
                    }
                }
            }
        }
        for &member in members {
            if !disjoint_child_paths(ids, member)
                || (members.len() > 1 && *cx.get::<HasUniverseServices>(member)?)
            {
                return Ok(None);
            }
            if has_portful {
                if !matches!(super::board_check::no_owner_checks(cx, member), Ok(true))
                    || has_direct_service_link(cx, member)?
                    || *cx.get::<HasRackLinks>(member)?
                {
                    return Ok(None);
                }
                let joins = cx.get::<BoundaryJoins>(member)?;
                if joins.coupled_cells().is_none_or(|cells| !cells.is_empty()) {
                    return Ok(None);
                }
                let pins = cx.get::<Pins>(member)?;
                if !child_universe::preserves_child_partition(&pins.up_runs)
                    || child_universe::observes_coupled_parent_net(cx, member, &pins)?
                {
                    return Ok(None);
                }
            }
        }
        let mut view = ChildViews {
            topology: false,
            service_bindings: false,
        };
        for &child in ids.distinct_children(term) {
            if role(cx, child)? == (false, false) {
                continue;
            }
            let child_class = cx.internal_class(child);
            let child_term = cx.class_terms(child_class)[0];
            if ids.block(child_term).height >= ids.block(term).height {
                return Ok(None);
            }
            if let Some(child_view) = cx.get::<Self>(child_class)?.as_ref() {
                view.topology |= child_view.topology;
                view.service_bindings |= child_view.service_bindings;
            } else {
                let Ok((topology, child_view)) = topology_for_rows(cx, child_class) else {
                    return Ok(None);
                };
                let service_bindings = topology
                    .as_ref()
                    .is_some_and(|t| t.service_bindings.is_some())
                    || service_bindings_for_owners(cx, child_class)?.is_some();
                // The parent might include the child's own service-authoring part
                // even when the child's local universe has no internal rows.
                if !service_bindings && *cx.get::<HasUniverseServices>(child)? {
                    return Ok(None);
                }
                view.topology |= child_view;
                view.service_bindings |= service_bindings;
            }
        }
        Ok(Some(view))
    }
}

pub(super) fn physical_child_view(cx: &BuildCx<'_>, class: InternalClass) -> Result<Option<bool>> {
    Ok(cx
        .get::<PhysicalChildViews>(class)?
        .as_ref()
        .as_ref()
        .map(|view| view.topology))
}

fn world_service_paths(
    cx: &BuildCx<'_>,
    term: TermKey,
    parts: &PartTable,
) -> Result<BTreeMap<String, HierarchyPath>> {
    let mut paths = BTreeMap::new();
    if bound_of(&cx.get::<Bound>(term)?).is_some() {
        paths.insert(String::new(), HierarchyPath(Vec::new()));
    }
    parts.visit_paths(|segments| {
        let path = HierarchyPath(segments.to_vec());
        paths.insert(path.canonical(), path);
    });
    Ok(paths)
}

/// A portless child owns its checked service relations as well as its topology.
/// Only the named service projection spells its descendant paths at each use.
pub(super) fn service_bindings_for_owners(
    cx: &BuildCx<'_>,
    class: InternalClass,
) -> Result<Option<crate::verilog_services::ServiceBindings>> {
    use crate::verilog_services::ServiceBindings;

    let term = cx.class_terms(class)[0];
    if !*cx.get::<HasUniverseServices>(term)? {
        return Ok(None);
    }
    let views = cx.get::<PhysicalChildViews>(class)?;
    if let Some(views) = views.as_ref() {
        if !views.service_bindings {
            return Ok(None);
        }
        let parts = PartTable::for_term(cx, term, true)?;
        let paths = world_service_paths(cx, term, &parts)?;
        let mut bindings = ServiceBindings::world(paths, BTreeMap::new());
        place_child_service_facts(cx, class, "", &mut bindings)?;
        return Ok(Some(bindings));
    }
    if *cx.get::<ClosedChildUniverses>(class)? {
        if cx.class_terms(class).len() > 1
            || skips_descent(cx, term)?
            || !*cx.get::<HasUniverseServices>(term)?
        {
            return Ok(None);
        }
        let parts = PartTable::for_term(cx, term, true)?;
        let paths = world_service_paths(cx, term, &parts)?;
        let mut bindings = ServiceBindings::world(paths, BTreeMap::new());
        let ids = cx.ids();
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(term, cell);
            if !*cx.get::<HasUniverseServices>(child)? {
                continue;
            }
            let child_class = cx.internal_class(child);
            let path = ids.paths(term).render(cell);
            place_child_service_facts(cx, child_class, &path, &mut bindings)?;
        }
        return Ok(Some(bindings));
    }
    let Some(topology) = topology_for_owners(cx, class)? else {
        return Ok(None);
    };
    if topology.service_bindings.is_some() {
        return Ok(topology.service_bindings.clone());
    }
    if cx.class_terms(class).len() == 1
        && !skips_descent(cx, term)?
        && !has_direct_service_link(cx, term)?
        && *cx.get::<HasUniverseServices>(term)?
    {
        let parts = PartTable::for_term(cx, term, true)?;
        let paths = world_service_paths(cx, term, &parts)?;
        let mut bindings = ServiceBindings::world(paths, BTreeMap::new());
        let ids = cx.ids();
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(term, cell);
            if role(cx, child)? == (false, false) || !*cx.get::<HasUniverseServices>(child)? {
                continue;
            }
            let child_class = cx.internal_class(child);
            let path = ids.paths(term).render(cell);
            place_child_service_facts(cx, child_class, &path, &mut bindings)?;
        }
        return Ok(Some(bindings));
    }
    Ok(None)
}

fn place_child_service_facts(
    cx: &BuildCx<'_>,
    class: InternalClass,
    prefix: &str,
    output: &mut crate::verilog_services::ServiceBindings,
) -> Result<()> {
    let views = cx.get::<PhysicalChildViews>(class)?;
    if let Some(view) = views.as_ref() {
        if !view.service_bindings {
            return Ok(());
        }
        let term = cx.class_terms(class)[0];
        let ids = cx.ids();
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child_term = ids.child(term, cell);
            if role(cx, child_term)? == (false, false) {
                continue;
            }
            let child = cx.internal_class(child_term);
            let path = ids.paths(term).render(cell);
            let path = if prefix.is_empty() {
                path
            } else {
                format!("{prefix}/{path}")
            };
            place_child_service_facts(cx, child, &path, output)?;
        }
    } else if let Some(bindings) = service_bindings_for_owners(cx, class)? {
        output.append_placed_facts(prefix, &bindings);
    }
    Ok(())
}

impl Fact for ClosedChildUniverses {
    type Key = InternalClass;
    type Value = bool;
    const NAME: &'static str = "ClosedChildUniverses";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<bool> {
        let ids = cx.ids();
        let members = cx.class_terms(class);
        let term = members[0];
        let enclosures = cx.get::<Enclosures>(super::constraints::Whole)?;
        for &member in members {
            let enclosure = enclosures[member.index()];
            let block = ids.block(member);
            if !enclosure.below_none
                || enclosure.below_a_part
                || block.cells.is_empty()
                || !block.ports.is_empty()
                || bound_of(&cx.get::<Bound>(member)?).is_some()
            {
                return Ok(false);
            }
            for &child in ids.distinct_children(member) {
                if !ids.block(child).ports.is_empty()
                    || bound_of(&cx.get::<Bound>(child)?).is_some()
                {
                    return Ok(false);
                }
            }
            if !disjoint_child_paths(ids, member) {
                return Ok(false);
            }
        }
        if !super::board_check::class_has_no_owner_checks(cx, class) {
            return Ok(false);
        }
        if let Some(ends) =
            super::terminal_ends::terminal_end_contexts(cx)?.filter(|ends| ends.needs_variants())
        {
            if !members
                .iter()
                .all(|&member| has_plain_terminal_contexts(cx, member, &ends))
            {
                return Ok(false);
            }
        }
        if members.len() > 1 {
            for &member in members {
                if *cx.get::<HasUniverseServices>(member)? {
                    return Ok(false);
                }
            }
        }
        for &child in ids.distinct_children(term) {
            let child_class = cx.internal_class(child);
            let child_term = cx.class_terms(child_class)[0];
            // Descend by representative height. On a child refusal keep the original whole
            // universe and its diagnostic order for the enclosing wrapper.
            if ids.block(child_term).height >= ids.block(term).height
                || cx.get::<ClassTopologyView>(child_class).is_err()
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The child slots whose local nets the parent joins. An interval maps its
/// parent offsets to one child, class and offset delta. Overlaps of distinct
/// mappings join siblings or short two local nets of the same child.
fn coupled_children(pins: &PinsOf) -> BTreeSet<LocalCell> {
    let mut spans = Vec::new();
    let mut coupled = BTreeSet::new();
    for net in &pins.nets {
        spans.clear();
        spans.extend(net.ends.iter().filter_map(|end| match end.end {
            End::Stub {
                cell,
                class,
                offset,
            } if end.len != 0 => Some((
                end.offset,
                end.offset + end.len,
                (cell, class, i128::from(offset) - i128::from(end.offset)),
            )),
            _ => None,
        }));
        spans.sort_unstable();
        // If the active intervals already held different mappings, their
        // slots were marked when the first distinct mapping arrived. Otherwise
        // every active interval has the mapping of the farthest one.
        let mut farthest: Option<(u64, (LocalCell, LocalNet, i128))> = None;
        for &(start, end, mapping) in &spans {
            if let Some((previous_end, previous_mapping)) = farthest {
                if start < previous_end && previous_mapping != mapping {
                    coupled.insert(mapping.0);
                    coupled.insert(previous_mapping.0);
                }
                if end <= previous_end {
                    continue;
                }
            }
            farthest = Some((end, mapping));
        }
    }
    coupled
}

#[derive(Clone, Copy)]
enum BareProjection {
    Owners,
    Islands,
}

/// A bare wrapper checks independent child universes and equivalent joined
/// contexts once. The whole island census weights independent representatives
/// when their graph has no named islands.
fn mixed_owner_topology(
    cx: &BuildCx<'_>,
    class: InternalClass,
    enclosures: &[Enclosure],
    ends: Option<&super::terminal_ends::Ends>,
    projection: BareProjection,
) -> Result<Option<TopologyOf>> {
    let ids = cx.ids();
    let terms = cx.class_terms(class);
    let term = terms[0];
    if ends.is_some_and(|ends| {
        ends.needs_variants()
            && !terms
                .iter()
                .all(|&m| has_plain_terminal_contexts(cx, m, ends))
    }) || !super::board_check::class_has_no_owner_checks(cx, class)
    {
        return Ok(None);
    }
    for &member in terms {
        let enclosure = enclosures[member.index()];
        if !enclosure.below_none
            || enclosure.below_a_part
            || !ids.block(member).ports.is_empty()
            || bound_of(&cx.get::<Bound>(member)?).is_some()
        {
            return Ok(None);
        }
        for &child in ids.distinct_children(member) {
            if bound_of(&cx.get::<Bound>(child)?).is_some() {
                return Ok(None);
            }
        }
    }
    let mut reaching = BTreeSet::new();
    let mut inherited_view = false;
    for &child in ids.distinct_children(term) {
        if *cx.get::<InternalReach>(child)? {
            reaching.insert(child);
        }
    }
    if reaching.is_empty() {
        return Ok(None);
    }
    let pins = cx.get::<Pins>(term)?;
    let coupled = coupled_children(&pins);
    if coupled.is_empty() {
        return Ok(None);
    }
    let census = matches!(projection, BareProjection::Islands);
    let repeated =
        joined_contexts::duplicate_children(ids, term, &pins, &coupled, census).unwrap_or_default();
    if census && repeated.omitted.is_empty() {
        return Ok(None);
    }
    let mut omitted = BTreeSet::new();
    let mut closed = BTreeSet::new();
    let mut prune_coupled = false;
    for index in 0..ids.block(term).cells.len() {
        let cell = LocalCell(index as u32);
        let child = ids.child(term, cell);
        if !census && !coupled.contains(&cell) && reaching.contains(&child) {
            omitted.insert(cell);
            closed.insert(child);
        } else if repeated.omitted.contains(&cell) {
            omitted.insert(cell);
        } else if !census
            && coupled.contains(&cell)
            && bound_of(&cx.get::<Bound>(child)?).is_none()
            && !ids.block(child).cells.is_empty()
        {
            prune_coupled = true;
        }
    }
    let prune_non_omitted =
        omitted.is_empty() && !census && prune_coupled && !*cx.get::<HasUniverseServices>(term)?;
    if omitted.is_empty() && !prune_non_omitted {
        return Ok(None);
    }
    for &member in terms {
        if ((terms.len() > 1 || has_direct_service_link(cx, member)?)
            && *cx.get::<HasUniverseServices>(member)?)
            || !disjoint_child_paths(ids, member)
        {
            return Ok(None);
        }
    }
    if prune_non_omitted {
        for &child in ids.distinct_children(term) {
            if !reaching.contains(&child) {
                continue;
            }
            let child_class = cx.internal_class(child);
            let child_term = cx.class_terms(child_class)[0];
            if ids.block(child_term).height >= ids.block(term).height {
                return Ok(None);
            }
            match cx.get::<ClassTopologyView>(child_class) {
                Ok(view) => inherited_view |= *view,
                Err(_) => return Ok(None),
            }
        }
    } else {
        for &child in &closed {
            let child_class = cx.internal_class(child);
            let child_term = cx.class_terms(child_class)[0];
            if ids.block(child_term).height >= ids.block(term).height {
                return Ok(None);
            }
            match cx.get::<ClassTopologyView>(child_class) {
                Ok(view) => inherited_view |= *view,
                Err(_) => return Ok(None),
            }
        }
    }
    let selection = if census {
        UniverseCells::Repeated(&repeated)
    } else if prune_non_omitted {
        UniverseCells::Pruned(&omitted)
    } else {
        UniverseCells::Omit(&omitted)
    };
    let Ok(mut topology) =
        lower_universe(cx, term, true, ends, 0, selection, UniverseScratch::Fresh)
    else {
        return Ok(None);
    };
    if !topology.owned.is_empty() || !topology.logical_links.is_empty() {
        return Ok(None);
    }
    // The wrapper can inherit a checked view and retain every part address.
    // Additional placement-sensitive rows still need the full universe.
    if !repeated.omitted.is_empty()
        && (!topology.required.is_empty()
            || !topology.chips.is_empty()
            || !topology.attachments.is_empty()
            || topology.service_bindings.is_some())
    {
        return Ok(None);
    }
    if census && topology.islands.is_none() {
        return Ok(None);
    }
    topology.view |= inherited_view;
    Ok(Some(topology))
}

/// Rack-scope links are lowered by the enclosing rack. Even a device
/// with independent outer terminals can contain this outward obligation.
struct HasRackLinks;

impl Fact for HasRackLinks {
    type Key = TermKey;
    type Value = bool;
    const NAME: &'static str = "HasRackLinks";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
        use fabric_verilog::specification::InternalLinkScope;

        let own = cx.get::<Bound>(term)?;
        if bound_of(&own).is_some_and(|part| {
            part.specification
                .internal_link
                .as_ref()
                .is_some_and(|link| link.scope == InternalLinkScope::Rack)
        }) {
            return Ok(true);
        }
        for &child in cx.ids().distinct_children(term) {
            if *cx.get::<Self>(child)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A physical owner can reuse child owners whose active boundary spans are
/// independent. Outward cables still close in the route fold. The owner
/// projection needs its own rows, while an explicit whole-universe census
/// retains the actual combined graph.
fn compose_separated_service_bindings(
    cx: &BuildCx<'_>,
    term: TermKey,
    boundaries: &BTreeSet<LocalCell>,
    topology: &mut TopologyOf,
) -> Result<bool> {
    use crate::verilog_services::ServiceBindings;

    let ids = cx.ids();
    let mut cache: BTreeMap<InternalClass, Option<ServiceBindings>> = BTreeMap::new();
    let mut has_child_services = false;
    for &cell in boundaries {
        let child = ids.child(term, cell);
        if !*cx.get::<HasUniverseServices>(child)? {
            continue;
        }
        has_child_services = true;
        let child_class = cx.internal_class(child);
        if !cache.contains_key(&child_class) {
            let bindings = service_bindings_for_owners(cx, child_class)?;
            if bindings.is_none() {
                return Ok(false);
            }
            cache.insert(child_class, bindings);
        }
    }
    if !has_child_services {
        return Ok(topology.service_bindings.is_some());
    }
    let paths = world_service_paths(cx, term, &topology.parts)?;
    let mut bindings = match &topology.service_bindings {
        Some(existing) => {
            let mut value = serde_json::to_value(existing)?;
            value["paths"] = serde_json::to_value(&paths)?;
            serde_json::from_value(value)?
        }
        None => ServiceBindings::world(paths, BTreeMap::new()),
    };
    for &cell in boundaries {
        let child = ids.child(term, cell);
        let child_class = cx.internal_class(child);
        if let Some(Some(child_bindings)) = cache.get(&child_class) {
            let path = ids.paths(term).render(cell);
            bindings.append_placed_facts(&path, child_bindings);
        }
    }
    topology.service_bindings = Some(bindings);
    Ok(true)
}

fn separated_child_owners(
    cx: &BuildCx<'_>,
    class: InternalClass,
    bare: bool,
    ends: Option<&super::terminal_ends::Ends>,
    terminal_context: Option<u32>,
) -> Result<Option<TopologyOf>> {
    let &[term] = cx.class_terms(class) else {
        return Ok(None);
    };
    let binding = cx.get::<Bound>(term)?;
    let Some(owner) = bound_of(&binding) else {
        return Ok(None);
    };
    if physical_kind(owner.specification.kind).is_none()
        || role(cx, term)? != (false, false)
        || owner.specification.inventory_complete
        || !owner.specification.terminals.is_empty()
    {
        return Ok(None);
    }

    let contextual = match (ends.filter(|ends| ends.needs_variants()), terminal_context) {
        (None, None) => None,
        (Some(ends), Some(ordinal)) => {
            let Some(context) = ends
                .contexts(term)
                .and_then(|contexts| contexts.get(ordinal as usize))
            else {
                return Ok(None);
            };
            if !context.inherited_nets.is_empty() {
                return Ok(None);
            }
            Some((ends, ordinal))
        }
        _ => return Ok(None),
    };
    let ids = cx.ids();
    let mut candidates = BTreeMap::new();
    for &child in ids.distinct_children(term) {
        let child_class = cx.internal_class(child);
        if role(cx, child)? != (true, true) || cx.class_terms(child_class) != [child] {
            continue;
        }
        let binding = cx.get::<Bound>(child)?;
        if bound_of(&binding).is_some_and(|part| {
            part.specification.kind.is_device() && part.specification.package.is_none()
        }) {
            candidates.insert(child, child_class);
        }
    }
    if candidates.is_empty() {
        return Ok(None);
    }

    let joins = cx.get::<BoundaryJoins>(term)?;
    let coupling = if contextual.is_some() {
        joins.contextual_coupling()
    } else {
        joins.coupled_cells().map(|cells| (cells, BTreeMap::new()))
    };
    let Some((coupled, within)) = coupling else {
        return Ok(None);
    };
    let mut no_connect_cells = BTreeSet::new();
    if super::board::declares_no_connect(cx) {
        for context in &cx.get::<super::scoped::ScopedView>(term)?.contexts {
            for owned in &context.owned {
                if owned.fact.property == ConstraintProperty::NoConnect {
                    if let Some((owner_term, cell)) = owned.fact.target.chain.first() {
                        if *owner_term == term {
                            no_connect_cells.insert(*cell);
                        }
                    }
                }
            }
        }
    }
    let mut checked = BTreeMap::new();
    let mut boundaries = BTreeSet::new();
    for index in 0..ids.block(term).cells.len() {
        let cell = LocalCell(index as u32);
        let child = ids.child(term, cell);
        let Some(&child_class) = candidates.get(&child) else {
            continue;
        };
        if coupled.contains(&cell) || no_connect_cells.contains(&cell) {
            continue;
        }
        let context = if let Some((ends, ordinal)) = contextual {
            let child_context = ends.child_context(child, term, ordinal, cell);
            let Some(selected) = ends
                .contexts(child)
                .and_then(|contexts| contexts.get(child_context as usize))
            else {
                return Ok(None);
            };
            if !joins.matches_child_partition(
                cell,
                &selected.inherited_nets,
                within.get(&cell).copied().unwrap_or(0),
            ) {
                continue;
            }
            Some(child_context)
        } else {
            None
        };
        let proven = match checked.entry((child, context)) {
            std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                if *cx.get::<HasRackLinks>(child)? {
                    entry.insert(false);
                    continue;
                }
                let scoped;
                let ordinary;
                let topology = if let Some(ordinal) = context {
                    let Ok(contexts) = contextual_owner_topologies(cx, child) else {
                        return Ok(None);
                    };
                    scoped = contexts;
                    &scoped[ordinal as usize]
                } else if let Ok(Some(owned)) = topology_for_owners(cx, child_class) {
                    ordinary = owned;
                    ordinary.as_ref()
                } else {
                    let Ok(topology) = cx.get::<InternalTopology>(child_class) else {
                        return Ok(None);
                    };
                    ordinary = topology;
                    ordinary.as_ref()
                };
                *entry.insert(
                    topology.owned.iter().any(|part| part.part.is_none())
                        && topology.logical_links.is_empty()
                        && topology.required.is_empty()
                        && topology.chips.is_empty(),
                )
            }
        };
        if proven {
            boundaries.insert(cell);
        }
    }
    if boundaries.is_empty() || !disjoint_child_paths(ids, term) {
        return Ok(None);
    }
    let has_services = *cx.get::<HasUniverseServices>(term)?;
    if has_services && (terminal_context.is_some() || has_direct_service_link(cx, term)?) {
        return Ok(None);
    }
    let Ok(mut topology) = lower_universe(
        cx,
        term,
        bare,
        ends,
        terminal_context.unwrap_or(0),
        UniverseCells::ChildBoundaries(&boundaries),
        UniverseScratch::Fresh,
    ) else {
        return Ok(None);
    };
    if has_services && !compose_separated_service_bindings(cx, term, &boundaries, &mut topology)? {
        return Ok(None);
    }
    topology.view = true;
    topology.separated_boundaries = Some(boundaries);
    Ok(Some(topology))
}

/// Contextual owner rows reuse the exact independently checked child
/// contexts. Complete placed topology and island readers keep their fact.
struct ContextOwnerTopologies;

#[derive(Clone)]
pub(crate) enum ContextOwnerRows {
    Several(Arc<Vec<TopologyOf>>),
    One(Arc<TopologyOf>),
}

impl std::ops::Deref for ContextOwnerRows {
    type Target = [TopologyOf];

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Several(topologies) => topologies.as_slice(),
            Self::One(topology) => std::slice::from_ref(topology.as_ref()),
        }
    }
}

impl Fact for ContextOwnerTopologies {
    type Key = TermKey;
    type Value = Option<ContextOwnerRows>;
    const NAME: &'static str = "ContextOwnerTopologies";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let ends = super::terminal_ends::terminal_end_contexts(cx)?;
        let Some(ends) = ends.as_ref().filter(|ends| ends.needs_variants()) else {
            return Ok(None);
        };
        let Some(contexts) = ends.contexts(term) else {
            return Ok(None);
        };
        let enclosures = cx.get::<Enclosures>(super::constraints::Whole)?;
        let class = cx.internal_class(term);
        let plain_class = contexts.len() == 1
            && cx
                .class_terms(class)
                .iter()
                .all(|&m| has_plain_terminal_contexts(cx, m, ends));
        if plain_class {
            let ids = cx.ids();
            if ids.block(term).cells.is_empty() {
                return Ok(Some(ContextOwnerRows::One(Arc::new(TopologyOf::default()))));
            }
            if let Some(view) = physical_child_view(cx, class)? {
                return Ok(Some(ContextOwnerRows::One(Arc::new(TopologyOf {
                    view,
                    ..Default::default()
                }))));
            }
            let mut can_own =
                !skips_descent(cx, term)? && !*cx.get::<ClosedChildUniverses>(class)?;
            if !can_own {
                for &child in ids.distinct_children(term) {
                    let bound = cx.get::<Bound>(child)?;
                    if bound_of(&bound)
                        .is_some_and(|bound| classify(bound.specification.kind).internal)
                    {
                        can_own = true;
                        break;
                    }
                }
            }
            if !can_own {
                return Ok(Some(ContextOwnerRows::One(Arc::new(TopologyOf {
                    view: *cx.get::<ClassTopologyView>(class)?,
                    ..Default::default()
                }))));
            }
            if let Ok(Some(rack)) = rack_owner::owner_projection(cx, class) {
                return Ok(Some(ContextOwnerRows::One(rack)));
            }
            if let Ok(Some(topology)) =
                child_universe::owner_projection(cx, class, &enclosures, Some(ends))
            {
                return Ok(Some(ContextOwnerRows::One(Arc::new(topology))));
            }
            if let Ok(Some(topology)) =
                separated_child_owners(cx, class, enclosures[term.index()].below_none, None, None)
            {
                return Ok(Some(ContextOwnerRows::One(Arc::new(topology))));
            }
            if let Some(topology) =
                mixed_owner_topology(cx, class, &enclosures, Some(ends), BareProjection::Owners)?
            {
                return Ok(Some(ContextOwnerRows::One(Arc::new(topology))));
            }
        }
        if cx.class_terms(class) != [term] {
            return Ok(None);
        }
        if contexts.len() == 1 {
            if let Ok(Some(rack)) = rack_owner::owner_projection(cx, class) {
                return Ok(Some(ContextOwnerRows::One(rack)));
            }
        }
        let mut rows = Vec::with_capacity(contexts.len());
        for ordinal in 0..contexts.len() {
            let enclosure = enclosures[term.index()];
            if let Ok(Some(topology)) = child_universe::contextual_owner_projection(
                cx,
                term,
                enclosure,
                ends,
                ordinal as u32,
            ) {
                rows.push(topology);
                continue;
            }
            let Ok(Some(topology)) = separated_child_owners(
                cx,
                class,
                enclosures[term.index()].below_none,
                Some(ends),
                Some(ordinal as u32),
            ) else {
                return Ok(None);
            };
            rows.push(topology);
        }
        Ok(Some(ContextOwnerRows::Several(Arc::new(rows))))
    }
}

pub(crate) fn contextual_owner_topologies(
    cx: &BuildCx<'_>,
    term: TermKey,
) -> Result<ContextOwnerRows> {
    match cx.get::<ContextOwnerTopologies>(term)?.as_ref() {
        Some(rows) => Ok(rows.clone()),
        None => cx
            .get::<ContextTopologies>(term)
            .map(ContextOwnerRows::Several),
    }
}

fn separated_parent_fabric(
    cx: &BuildCx<'_>,
    term: TermKey,
    ends: Option<&super::terminal_ends::Ends>,
    terminal_context: u32,
    boundaries: &BTreeSet<LocalCell>,
) -> Result<(String, FabricDef)> {
    let root_path = HierarchyPath(vec![PathSegment::Instance {
        name: UNIVERSE.to_owned(),
    }]);
    let root = root_path.canonical();
    let reuse_boundary = false;
    let mut u = Universe::compose(
        cx,
        term,
        &root_path,
        UniverseCells::ChildBoundaries(boundaries),
    )?;
    let mut fabric = std::mem::take(&mut u.fabric);
    let context = ends
        .and_then(|ends| ends.contexts(term))
        .map(|contexts| &contexts[terminal_context as usize]);
    u.terminal_nets
        .join_coordinates(context.map_or(&[], |context| context.inherited_nets.as_slice()));
    let (boundary, _) = match u.checked_boundary(reuse_boundary) {
        Ok(boundary) => boundary,
        Err(error) => match placed_export_wiring::resolve(cx, term, &u.net_view(), &error) {
            Some(placed_export_wiring::Resolution::Reject(placed)) => return Err(placed),
            Some(placed_export_wiring::Resolution::Join(partition)) => {
                u.terminal_nets.join_roots(&partition);
                u.checked_boundary(reuse_boundary)?
            }
            None => return Err(error),
        },
    };
    let aliases = &boundary.aliases;
    let OwnerBoundary {
        mode_limits: exported_modes,
        external,
    } = boundary.owner.as_ref();
    let nets = u.net_view();
    let peers = AttachmentPeers::joined(&nets, aliases);
    let paths = Paths::Given(&u.all);
    let catalog = cx.catalog()?;
    let mut occupied = BTreeSet::new();
    let mut terminal_ends = BTreeSet::new();
    let mut root_device_ends = BTreeSet::new();
    collect_context_ends(
        cx,
        term,
        &root,
        context,
        &u.all,
        &mut root_device_ends,
        &mut terminal_ends,
    );
    let lowered = lower_in_bounded(
        &paths,
        &u.all,
        &peers,
        &nets,
        aliases,
        exported_modes,
        external,
        &terminal_ends,
        &root_device_ends,
        &catalog,
        &mut fabric,
        &mut occupied,
        &Default::default(),
    )
    .map_err(|error| diagnose_inherited_link_peer(cx, term, ends, aliases, &nets, error))?;
    let projection = lowered.projection.map_err(anyhow::Error::msg)?;
    crate::verilog_nvlink::project_hierarchy(&mut fabric, &projection)?;
    attach_universe_service_topology(&u, &peers, &nets, &mut fabric)?;
    if let Some(error) = lowered.coverage_error {
        return Err(error);
    }
    Ok((root, fabric))
}

fn has_nested_physical_hierarchy(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    let ids = cx.ids();
    let mut pending = ids.distinct_children(term).to_vec();
    let mut seen = BTreeSet::new();
    while let Some(child) = pending.pop() {
        if !seen.insert(child) {
            continue;
        }
        if bound_of(&cx.get::<Bound>(child)?)
            .and_then(|part| physical_kind(part.specification.kind))
            .is_some()
        {
            return Ok(true);
        }
        pending.extend_from_slice(ids.distinct_children(child));
    }
    Ok(false)
}

type AnchoredIslands = (
    Result<super::unit_graph::UniverseIslands, String>,
    Vec<super::unit_graph::IslandAnchor>,
);

fn separated_islands(
    cx: &BuildCx<'_>,
    term: TermKey,
    ends: Option<&super::terminal_ends::Ends>,
    terminal_context: Option<u32>,
    boundaries: &BTreeSet<LocalCell>,
) -> Result<Option<AnchoredIslands>> {
    let ids = cx.ids();
    let mut fast_disjoint = true;
    for &cell in boundaries {
        let child = ids.child(term, cell);
        let bound = cx.get::<Bound>(child)?;
        let ok = ids.block(child).ports.is_empty()
            && bound_of(&bound).is_some_and(|b| {
                b.specification.terminals.is_empty()
                    && !forwards(b)
                    && b.specification.switch_tier != Some(SwitchTier::Nvlink)
                    && auxiliary_switch_kind(&b.specification).is_none()
            });
        if !ok {
            fast_disjoint = false;
            break;
        }
    }
    let Ok((root, mut fabric)) =
        separated_parent_fabric(cx, term, ends, terminal_context.unwrap_or(0), boundaries)
    else {
        return Ok(None);
    };
    if fast_disjoint {
        if let Ok(Ok((parent_islands, parent_anchors))) =
            super::unit_graph::universe_islands_with_anchors(&fabric, &root, ids.name(term))
        {
            let mut groups = vec![(String::new(), parent_islands, parent_anchors)];
            let mut fast_ok = true;
            for &cell in boundaries {
                let child = ids.child(term, cell);
                let rel = ids.paths(term).render(cell);
                let child_res = match (ends.filter(|e| e.needs_variants()), terminal_context) {
                    (Some(ends), Some(ordinal)) => {
                        let child_ctx = ends.child_context(child, term, ordinal, cell) as usize;
                        cx.get::<ContextOwnerIslands>(child)?
                            .as_ref()
                            .as_ref()
                            .and_then(|v| v.get(child_ctx))
                            .and_then(|o| o.clone())
                    }
                    _ => cx
                        .get::<OwnerIslands>(cx.internal_class(child))?
                        .as_ref()
                        .clone(),
                };
                match child_res {
                    Some((Ok(ci), ca)) if ca.len() == ci.islands.len() => {
                        groups.push((rel, ci, ca));
                    }
                    _ => {
                        fast_ok = false;
                        break;
                    }
                }
            }
            if fast_ok {
                if let Some((merged, anchors)) =
                    super::unit_graph::merge_sorted_islands(cx, term, &root, groups)
                {
                    return Ok(Some((Ok(merged), anchors)));
                }
            }
        }
    }
    for &cell in boundaries {
        let child = ids.child(term, cell);
        if has_nested_physical_hierarchy(cx, child)? {
            return Ok(None);
        }
        let rel = ids.paths(term).render(cell);
        let owner_path = format!("{root}/{rel}");
        let child_topology = match (ends.filter(|e| e.needs_variants()), terminal_context) {
            (Some(ends), Some(ordinal)) => {
                let child_ctx = ends.child_context(child, term, ordinal, cell) as usize;
                let Ok(rows) = contextual_owner_topologies(cx, child) else {
                    return Ok(None);
                };
                rows[child_ctx].clone()
            }
            _ => {
                let child_class = cx.internal_class(child);
                match topology_for_owners(cx, child_class)? {
                    Some(owned) => (*owned).clone(),
                    None => {
                        let Ok(topology) = cx.get::<InternalTopology>(child_class) else {
                            return Ok(None);
                        };
                        (*topology).clone()
                    }
                }
            }
        };
        let [owner] = child_topology.owned.as_slice() else {
            return Ok(None);
        };
        if owner.part.is_some() {
            return Ok(None);
        }
        let view = fabric
            .internal_topology
            .get_or_insert_with(Default::default);
        view.instances.push(owner.located(&owner_path)?);
        view.required_nvlink_ports.extend(
            child_topology
                .required
                .iter()
                .map(|port| fabric_model::normalized::absolutize_str(port, &owner_path)),
        );
    }
    if let Some(view) = fabric.internal_topology.as_mut() {
        view.hierarchy = fabric.graph_hierarchy.clone();
    }
    let projection = fabric.nvlink_projection().map_err(anyhow::Error::msg)?;
    crate::verilog_nvlink::project_hierarchy(&mut fabric, &projection)?;
    match super::unit_graph::universe_islands_with_anchors(&fabric, &root, ids.name(term))? {
        Ok((islands, anchors)) => Ok(Some((Ok(islands), anchors))),
        Err(reason) => Ok(Some((Err(reason), Vec::new()))),
    }
}

struct OwnerIslands;

impl Fact for OwnerIslands {
    type Key = InternalClass;
    type Value = Option<AnchoredIslands>;
    const NAME: &'static str = "OwnerIslands";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<Self::Value> {
        if let Some(islands) = checked_rack_islands(cx, class)?.as_ref() {
            return Ok(Some((Ok(islands.clone()), Vec::new())));
        }
        let Some(owner) = cx.get::<OwnerTopology>(class)?.as_ref().as_ref().cloned() else {
            return Ok(None);
        };
        if let Some(res) = &owner.islands {
            return Ok(Some(match res {
                Ok(u) => (
                    Ok(u.clone()),
                    owner.island_anchors.clone().unwrap_or_default(),
                ),
                Err(e) => (Err(e.clone()), Vec::new()),
            }));
        }
        let ends = super::terminal_ends::terminal_end_contexts(cx)?;
        let term = cx.class_terms(class)[0];
        if ends
            .as_deref()
            .is_some_and(|e| e.needs_variants() && e.contexts(term).is_some())
        {
            if let Some(contexts) = cx.get::<ContextOwnerIslands>(term)?.as_ref() {
                if let Some(entry) = contexts.first().cloned().flatten() {
                    return Ok(Some(entry));
                }
            }
        }
        if let Some(boundaries) = &owner.separated_boundaries {
            return separated_islands(cx, term, ends.as_deref(), None, boundaries);
        }
        Ok(None)
    }
}

struct ContextOwnerIslands;

impl Fact for ContextOwnerIslands {
    type Key = TermKey;
    type Value = Option<Vec<Option<AnchoredIslands>>>;
    const NAME: &'static str = "ContextOwnerIslands";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let Some(rows) = cx
            .get::<ContextOwnerTopologies>(term)?
            .as_ref()
            .as_ref()
            .cloned()
        else {
            return Ok(None);
        };
        let class = cx.internal_class(term);
        if rows.len() == 1 {
            if let Some(islands) = checked_rack_islands(cx, class)?.as_ref() {
                return Ok(Some(vec![Some((Ok(islands.clone()), Vec::new()))]));
            }
        }
        let ends = super::terminal_ends::terminal_end_contexts(cx)?;
        let plain = rows.len() == 1
            && ends
                .as_deref()
                .is_some_and(|e| has_plain_terminal_contexts(cx, term, e));
        let mut out = Vec::with_capacity(rows.len());
        for (ordinal, row) in rows.iter().enumerate() {
            if let Some(res) = &row.islands {
                out.push(Some(match res {
                    Ok(u) => (
                        Ok(u.clone()),
                        row.island_anchors.clone().unwrap_or_default(),
                    ),
                    Err(e) => (Err(e.clone()), Vec::new()),
                }));
            } else if let Some(boundaries) = &row.separated_boundaries {
                let tc = if plain { None } else { Some(ordinal as u32) };
                let Some(entry) = separated_islands(cx, term, ends.as_deref(), tc, boundaries)?
                else {
                    return Ok(None);
                };
                out.push(Some(entry));
            } else {
                return Ok(None);
            }
        }
        Ok(Some(out))
    }
}

pub(super) fn owner_islands(
    cx: &BuildCx<'_>,
    class: InternalClass,
) -> Result<Option<Result<super::unit_graph::UniverseIslands, String>>> {
    Ok(cx
        .get::<OwnerIslands>(class)?
        .as_ref()
        .as_ref()
        .map(|(res, _)| res.clone()))
}

pub(super) fn context_owner_islands(
    cx: &BuildCx<'_>,
    term: TermKey,
) -> Result<Option<Vec<Option<Result<super::unit_graph::UniverseIslands, String>>>>> {
    Ok(cx
        .get::<ContextOwnerIslands>(term)?
        .as_ref()
        .as_ref()
        .map(|rows| {
            rows.iter()
                .map(|entry| entry.as_ref().map(|(res, _)| res.clone()))
                .collect()
        }))
}

/// A wrapper can inherit a child's view, but it only walks its own cells for
/// owned rows when it is relation-free. With no immediate internal part, it
/// returns before it can lower owners or service bindings.
struct OwnerTopology;

impl Fact for OwnerTopology {
    type Key = InternalClass;
    type Value = Option<Arc<TopologyOf>>;
    const NAME: &'static str = "OwnerTopology";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<Self::Value> {
        let enclosures = cx.get::<Enclosures>(super::constraints::Whole)?;
        let ends = super::terminal_ends::terminal_end_contexts(cx)?;
        let term = cx.class_terms(class)[0];
        let ids = cx.ids();
        if ids.block(term).cells.is_empty() {
            return Ok(None);
        }
        if physical_child_view(cx, class)?.is_some() {
            return Ok(None);
        }
        let mut can_own = !skips_descent(cx, term)? && !*cx.get::<ClosedChildUniverses>(class)?;
        if !can_own {
            for &child in ids.distinct_children(term) {
                let bound = cx.get::<Bound>(child)?;
                if bound_of(&bound).is_some_and(|bound| classify(bound.specification.kind).internal)
                {
                    can_own = true;
                    break;
                }
            }
        }
        if can_own {
            if let Ok(Some(topology)) = rack_owner::owner_projection(cx, class) {
                return Ok(Some(topology));
            }
            if let Ok(Some(topology)) =
                child_universe::owner_projection(cx, class, &enclosures, ends.as_deref())
            {
                return Ok(Some(Arc::new(topology)));
            }
            if ends.as_ref().is_some_and(|ends| ends.needs_variants()) {
                let projected = cx.get::<ContextOwnerTopologies>(term)?;
                if let Some(topology) = projected.as_ref().as_ref().and_then(|rows| rows.first()) {
                    return Ok(Some(Arc::new(topology.clone())));
                }
            }
            if let Ok(Some(topology)) = separated_child_owners(
                cx,
                class,
                enclosures[term.index()].below_none,
                ends.as_deref(),
                None,
            ) {
                return Ok(Some(Arc::new(topology)));
            }
            if let Some(topology) = mixed_owner_topology(
                cx,
                class,
                &enclosures,
                ends.as_deref(),
                BareProjection::Owners,
            )? {
                return Ok(Some(Arc::new(topology)));
            }
            return Ok(Some(cx.get::<InternalTopology>(class)?));
        }
        Ok(None)
    }
}

/// The presence of topology in a class and the classes whose view it inherits.
struct ClassTopologyView;

impl Fact for ClassTopologyView {
    type Key = InternalClass;
    type Value = bool;
    const NAME: &'static str = "ClassTopologyView";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<bool> {
        if let Some(topology) = topology_for_owners(cx, class)? {
            return Ok(topology.view || !topology.owned.is_empty());
        }
        if let Some(view) = physical_child_view(cx, class)? {
            return Ok(view);
        }
        let term = cx.class_terms(class)[0];
        let ids = cx.ids();
        let mut view = false;
        for &child in ids.distinct_children(term) {
            if !ids.block(child).cells.is_empty() && bound_of(&cx.get::<Bound>(child)?).is_none() {
                // Universe composition checks each inherited class, even after one
                // reports a view. Keep failure propagation through that same order.
                view |= *cx.get::<ClassTopologyView>(cx.internal_class(child))?;
            }
        }
        Ok(view)
    }
}

/// Rows use the topology of their owner. A relation-free wrapper can inherit a view
/// from its children without emitting any owned links, endpoints or parts.
pub(super) fn topology_for_rows(
    cx: &BuildCx<'_>,
    class: InternalClass,
) -> Result<(Option<Arc<TopologyOf>>, bool)> {
    let topology = topology_for_owners(cx, class)?;
    let view = match &topology {
        Some(topology) => topology.view,
        None => *cx.get::<ClassTopologyView>(class)?,
    };
    Ok((topology, view))
}

/// Whether any universe has a topology view, including universes that only exist in
/// placements with a non-base terminal context.
pub fn has_topology_view(cx: &BuildCx<'_>) -> Result<bool> {
    let ends = super::terminal_ends::terminal_end_contexts(cx)?;
    let variable_ends = ends.as_ref().filter(|ends| ends.needs_variants());
    for term in cx.ids().keys() {
        let class = cx.internal_class(term);
        let view = match variable_ends.and_then(|ends| ends.contexts(term)) {
            None => *cx.get::<ClassTopologyView>(class)?,
            Some(contexts) => {
                let same_as_rep = contexts.len() == 1 && {
                    let rep = cx.class_terms(class)[0];
                    term == rep
                        || variable_ends
                            .and_then(|ends| ends.contexts(rep))
                            .is_some_and(|rep_ctx| {
                                rep_ctx.len() == 1
                                    && rep_ctx[0].ends == contexts[0].ends
                                    && rep_ctx[0].end_boxes == contexts[0].end_boxes
                                    && rep_ctx[0].inherited_nets == contexts[0].inherited_nets
                            })
                };
                if same_as_rep || topology_for_owners(cx, class)?.is_none() {
                    *cx.get::<ClassTopologyView>(class)?
                } else {
                    let contexts = contextual_owner_topologies(cx, term)?;
                    contexts
                        .iter()
                        .any(|topology| topology.view || !topology.owned.is_empty())
                }
            }
        };
        if view {
            return Ok(true);
        }
    }
    Ok(false)
}

// ---------------------------------------------------------------------------------------------
// Rows

/// How a term spells a path under it: the root term's owner is the empty path, so plain; any
/// other writes [`REL`].
fn unmarked(value: Value) -> Value {
    fn strip(s: &str) -> String {
        match s.strip_prefix(REL) {
            Some(rest) => rest.strip_prefix('/').unwrap_or(rest).to_owned(),
            None => s.to_owned(),
        }
    }
    match value {
        Value::String(s) => Value::String(strip(&s)),
        Value::Array(items) => Value::Array(items.into_iter().map(unmarked).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (strip(&k), unmarked(v)))
                .collect(),
        ),
        other => other,
    }
}

/// What a term's context decides: whether some placement of it sits below a part, and whether some
/// placement sits below none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Enclosure {
    pub below_a_part: bool,
    pub below_none: bool,
}

/// `Enclosures`: the enclosure of every term, top down over the block types.
pub struct Enclosures;

impl Fact for Enclosures {
    type Key = super::constraints::Whole;
    type Value = Vec<Enclosure>;
    const NAME: &'static str = "Enclosures";

    fn compute(cx: &BuildCx<'_>, _: super::constraints::Whole) -> Result<Vec<Enclosure>> {
        enclosures(cx)
    }
}

fn enclosures(cx: &BuildCx<'_>) -> Result<Vec<Enclosure>> {
    let ids = cx.ids();
    let mut out = vec![Enclosure::default(); ids.len()];
    out[ids.root().0 as usize].below_none = true;
    let mut order: Vec<_> = ids.keys().collect();
    order.sort_by_key(|term| std::cmp::Reverse(ids.block(*term).height));
    for term in order {
        let own = cx.get::<Bound>(term)?;
        let spec = bound_of(&own).is_some();
        let here = out[term.0 as usize];
        for &child in ids.distinct_children(term) {
            out[child.index()].below_a_part |= spec || here.below_a_part;
            out[child.index()].below_none |= !spec && here.below_none;
        }
    }
    Ok(out)
}

/// The internal topology rows of one term (all tables of this stage but the hierarchy), and the
/// chip nodes of its own device. `enclosure` says whether bare owners count here.
pub struct TermTopology {
    pub rows: Vec<Row>,
    /// Whether the term's class holds an internal topology view at all.
    pub view: bool,
}

pub fn term_rows(
    cx: &BuildCx<'_>,
    term: TermKey,
    enclosure: Enclosure,
    terminal_context: Option<u32>,
) -> Result<TermTopology> {
    let ids = cx.ids();
    let class = cx.internal_class(term);
    let topologies;
    let shared;
    let empty = TopologyOf::default();
    let (topology, view) = match terminal_context {
        Some(ordinal) => {
            topologies = contextual_owner_topologies(cx, term)?;
            let topology = &topologies[ordinal as usize];
            (topology, topology.view)
        }
        None => {
            let (owned, view) = topology_for_rows(cx, class)?;
            shared = owned;
            (shared.as_deref().unwrap_or(&empty), view)
        }
    };
    let forwarding = cx.get::<DeviceForwarding>(class)?;
    let root = term == ids.root();
    let spell = |value: Value| if root { unmarked(value) } else { value };
    let mut rows = Vec::new();
    let mut next: BTreeMap<Table, u64> = BTreeMap::new();
    let mut push = |rows: &mut Vec<Row>, table: Table, value: Value| {
        let slot = next.entry(table).or_default();
        let key = crate::normalize::ordinal(*slot);
        *slot += 1;
        rows.push(Row { table, key, value });
    };
    let has_bare = topology.owned.iter().any(|o| o.bare);
    ensure!(
        !(has_bare && enclosure.below_a_part && enclosure.below_none),
        "{} holds a part that owns its own topology only when nothing encloses it, and is placed \
         both below a part and outside every part: it needs variants",
        ids.name(term)
    );
    let keep_bare = !enclosure.below_a_part;
    let table_for_term = terminal_context.is_some() || cx.class_terms(class)[0] == term;
    let has_numbered_owner = forwarding.iter().any(|row| row.part.is_some())
        || topology
            .owned
            .iter()
            .any(|row| row.part.is_some() && (!row.bare || keep_bare));
    let actual_parts = if has_numbered_owner && (!table_for_term || topology.parts.is_empty()) {
        Some(PartTable::for_term(cx, term, !skips_descent(cx, term)?)?)
    } else {
        None
    };
    let owner_parts = actual_parts.as_ref().unwrap_or(&topology.parts);
    if !forwarding.is_empty() {
        let mut keyed: Vec<(String, Value)> = Vec::new();
        for row in forwarding.iter() {
            let (owner, cell_path) = match row.part {
                None => (spell(Value::String(REL.to_string())), String::new()),
                Some(part) => {
                    let rel = owner_parts.render(part);
                    (spell(Value::String(format!("{REL}/{rel}"))), rel)
                }
            };
            let owner = owner.as_str().unwrap_or_default().to_owned();
            let port_modes: BTreeMap<String, &Vec<InterfaceMode>> = row
                .modes
                .iter()
                .map(|(id, modes)| {
                    let port = if owner.is_empty() {
                        escape(id)
                    } else {
                        format!("{owner}/{}", escape(id))
                    };
                    (port, modes)
                })
                .collect();
            let value = serde_json::json!({
                "owner_path": owner,
                "forwarding": "all_ports",
                "port_modes": port_modes,
            });
            keyed.push((cell_path, value));
        }
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, value) in keyed {
            push(&mut rows, Table::TopoDeviceForwarding, value);
        }
    }
    let mut owned: Vec<&OwnedTopology> = topology
        .owned
        .iter()
        .filter(|o| !o.bare || keep_bare)
        .collect();
    owned.sort_by_key(|o| o.part.map(|p| topology.parts.render(p)).unwrap_or_default());
    if !owned.is_empty() {
        for instance in owned {
            let mut payload = instance.payload()?;
            // The owner's service resources are a function of its own term.
            let owner = instance
                .part
                .map(|part| owner_parts.owner(part))
                .unwrap_or(term);
            let resources = super::services::owner_resources(cx, owner)?;
            if !resources.is_empty() {
                payload["topology"]["resources"] = serde_json::to_value(&resources)?;
            }
            push(&mut rows, Table::TopoInstances, spell(payload));
        }
    }
    for link in &topology.logical_links {
        push(&mut rows, Table::TopoLogicalLinks, spell(link.clone()));
    }
    for port in &topology.required {
        push(
            &mut rows,
            Table::TopoRequiredNvlinkPorts,
            spell(Value::String(port.clone())),
        );
    }
    let view = view || !forwarding.is_empty();
    Ok(TermTopology { rows, view })
}

#[cfg(test)]
mod end_index_tests {
    use super::*;

    #[test]
    fn sibling_joins_and_child_shorts_match_the_bit_oracle() {
        let stub = |cell, class, child_offset, offset, len| NetEnd {
            offset,
            len,
            end: End::Stub {
                cell: LocalCell(cell),
                class: LocalNet(class),
                offset: child_offset,
            },
        };
        let a = stub(0, 1, 2, 5, 5);
        let alias = stub(0, 1, 4, 7, 3);
        let other_cell = stub(2, 1, 4, 7, 2);
        let other_class = stub(0, 2, 4, 7, 1);
        let other_offset = stub(0, 1, 5, 7, 2);
        let disjoint = stub(3, 2, 1, 10, 2);
        let parts = [a, alias, other_cell, other_class, other_offset, disjoint];
        for subset in 0..(1 << parts.len()) {
            let ends: Vec<_> = parts
                .iter()
                .enumerate()
                .filter_map(|(index, end)| ((subset & (1 << index)) != 0).then_some(*end))
                .collect();
            let mut actual = BTreeSet::new();
            for parent_bit in 0..12 {
                let points: BTreeSet<_> = ends
                    .iter()
                    .filter_map(|end| match end.end {
                        End::Stub {
                            cell,
                            class,
                            offset,
                        } if (end.offset..end.offset + end.len).contains(&parent_bit) => {
                            Some((cell, class, offset + parent_bit - end.offset))
                        }
                        _ => None,
                    })
                    .collect();
                if points.len() > 1 {
                    actual.extend(points.into_iter().map(|(cell, _, _)| cell));
                }
            }
            let pins = PinsOf {
                nets: vec![LocalNetEnds { ends }],
                ..Default::default()
            };
            assert_eq!(
                coupled_children(&pins),
                actual,
                "parent aliases in subset {subset:06b}"
            );
        }
    }

    /// `ends_covering` returns what a scan of the ends returns, in the same order, for ends that
    /// overlap, repeat, have no length, and are not sorted.
    #[test]
    fn ends_covering_equals_the_scan() {
        let mut seed = 12345u64;
        let mut next = move |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for size in [0usize, 5, 16, 17, 100, 1000] {
            let ends: Vec<NetEnd> = (0..size)
                .map(|i| NetEnd {
                    offset: next(200),
                    len: if next(10) == 0 { next(60) } else { next(3) },
                    end: End::Part {
                        cell: LocalCell(i as u32),
                        pin: LocalPin(0),
                    },
                })
                .collect();
            let mut pins = PinsOf {
                nets: vec![LocalNetEnds { ends: ends.clone() }],
                ..PinsOf::default()
            };
            pins.index();
            for offset in 0..270 {
                let want: Vec<NetEnd> = ends
                    .iter()
                    .filter(|e| offset >= e.offset && offset < e.offset + e.len)
                    .copied()
                    .collect();
                assert_eq!(
                    pins.ends_covering(LocalNet(0), offset),
                    want,
                    "{size} {offset}"
                );
            }
        }
    }
}
