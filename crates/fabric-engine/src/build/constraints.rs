//! Flat constraints as an input, projected per term (RT-ARCH-814 step 4b.2).
//!
//! Today's `ConstraintSet` is an obligation list over absolute paths. Here each obligation is
//! resolved against the block tree without a flat instance list ([`resolve`], one hash lookup per
//! path segment boundary), given an owner by the rule of `normalize.rs` (the deepest placement that
//! is a prefix of every path the record names) and stored relative to that owner as chains of
//! (term, cell) ids, never as a path string. [`ConstraintIndex`] does this once for the whole
//! design; [`ConstraintView`] groups the placements of one term into classes of equal fact lists.
//!
//! Families. The placement family (`RT_POSITION_MM`, `RT_ROW`, `RT_RACK_U`) is consumed by the
//! tables moved so far (rack `position_3d` and `row`, `device_rack_placements`). The board family
//! (`RT_PLACEMENT`, `RT_NO_CONNECT`) is consumed by the topology instances (step 4b.4). Every other
//! property is projected and counted, not consumed: nothing reads it yet.
//!
//! For the placement family the record a fact lands in decides the owner, not the target cell: a
//! rack fact is owned like the rack row (the placement of the rack's Row when it has one, else the
//! rack's own placement), a rack-unit fact like the `device_rack_placements` row (the rack that
//! holds the device).
use super::parts::{bound_of, Bound};
use super::set_nodes::RelSet;
use super::wiring::Structure;
use super::{BuildCx, Chain, DenseKey, Fact, LocalCell, TermIds};
use crate::verilog_placement_choice::PlacementChoice;
use anyhow::{bail, ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::constraints::{
    ConstraintObligation, ConstraintProperty, ConstraintValue, ObjectKind,
};
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// The key of a fact about the whole design: one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Whole;

impl DenseKey for Whole {
    fn index(self) -> usize {
        0
    }
    fn size(_: &TermIds<'_>) -> usize {
        1
    }
}

// ---------------------------------------------------------------------------------------------
// Paths

/// A path resolved to cells: the chain of cells from the root (every one a placement but, at most,
/// the last) and what remains after the deepest cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub chain: Chain,
    /// The text after the deepest cell and its `/`: a port or pin name, kept verbatim. Empty when
    /// the path names the cell itself.
    pub tail: String,
}

/// Resolve a scalar net or one explicitly indexed wire in its declaring module.
pub(super) fn selected_wire(cx: &BuildCx<'_>, term: TermKey, selector: &str) -> Option<u64> {
    use fabric_verilog::{elaborate::Bit, identity::escape};
    let (name, index) = match selector.strip_suffix(']').and_then(|s| s.rsplit_once('[')) {
        Some((name, index)) => (name, Some(index.parse::<i64>().ok()?)),
        None => (selector, None),
    };
    let module = &cx.design().modules[cx.ids().name(term)];
    let (_, net) = module.netnames.iter().find(|(id, _)| escape(id) == name)?;
    let width = net.bits.len();
    let position = match index {
        None if width == 1 => 0,
        Some(index) => {
            let nth = usize::try_from(index.checked_sub(net.offset)?).ok()?;
            if nth >= width {
                return None;
            }
            if net.upto == 0 {
                nth
            } else {
                width - 1 - nth
            }
        }
        None => return None,
    };
    match net.bits.get(position)? {
        Bit::Wire(wire) => Some(wire),
        _ => None,
    }
}

/// `CellIndex`: the rendered relative path of each cell of a term (which can hold several
/// `/`-separated segments, the generate scopes between the term and the cell) to the cell.
pub struct CellIndex;

/// The ordinal selected by the existing name index, and any earlier cells
/// with that spelling. Only a repeated spelling allocates a predecessor entry.
pub(super) struct CellOrdinals<K> {
    by_path: HashMap<K, LocalCell>,
    previous: HashMap<LocalCell, LocalCell>,
}

impl<K: Eq + std::hash::Hash + std::borrow::Borrow<str>> CellOrdinals<K> {
    pub(super) fn new(names: impl Iterator<Item = K>) -> Self {
        let mut by_path = HashMap::with_capacity(names.size_hint().0);
        let mut previous = HashMap::new();
        for (ordinal, name) in names.enumerate() {
            let cell = LocalCell(ordinal as u32);
            if let Some(prior) = by_path.insert(name, cell) {
                previous.insert(cell, prior);
            }
        }
        Self { by_path, previous }
    }

    pub(super) fn matching(&self, name: &str) -> impl Iterator<Item = LocalCell> + '_ {
        std::iter::successors(self.by_path.get(name).copied(), |cell| {
            self.previous.get(cell).copied()
        })
    }
}

pub struct CellIndexOf {
    pub(super) cells: CellOrdinals<Arc<str>>,
    ordered_names: Arc<[Arc<str>]>,
}

impl CellIndexOf {
    pub(super) fn cell_named(&self, name: &str) -> Option<LocalCell> {
        self.cells.by_path.get(name).copied()
    }
}

impl Fact for CellIndex {
    type Key = TermKey;
    type Value = CellIndexOf;
    const NAME: &'static str = "CellIndex";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let paths = cx.ids().paths(term);
        let ordered_names: Arc<[Arc<str>]> = (0..paths.len())
            .map(|i| Arc::from(paths.render(LocalCell(i as u32))))
            .collect();
        Ok(CellIndexOf {
            cells: CellOrdinals::new(ordered_names.iter().cloned()),
            ordered_names,
        })
    }
}

/// Cell names in local ordinal order for a consumer that can outlive the build context.
/// Both directions share the same canonical label payload.
pub(super) fn ordered_cell_names(cx: &BuildCx<'_>, term: TermKey) -> Result<Arc<[Arc<str>]>> {
    let index = cx.get::<CellIndex>(term)?;
    Ok(Arc::clone(&index.ordered_names))
}

/// The cell at the start of `rest` (a whole number of `/`-separated segments): the cell and the
/// length of its rendered path.
fn match_cell<K>(index: &HashMap<K, LocalCell>, rest: &str) -> Option<(LocalCell, usize)>
where
    K: std::borrow::Borrow<str> + std::hash::Hash + Eq,
{
    for (end, _) in rest.match_indices('/') {
        if let Some(&cell) = index.get(&rest[..end]) {
            return Some((cell, end));
        }
    }
    index.get(rest).map(|&cell| (cell, rest.len()))
}

/// Resolve an absolute path to the chain of cells it names, walking from the root term and
/// matching rendered cell paths at `/` boundaries: O(depth) lookups. `None` when the path names no
/// cell (a domain, a plane, a contract, a wiring rule or a net).
pub fn resolve(cx: &BuildCx<'_>, target: &str) -> Result<Option<Resolved>> {
    resolve_from(cx, cx.ids().root(), target)
}

/// [`resolve`] from `start`: the chain below that term, for a path relative to it. A path that
/// names no cell below `start` gives `None`.
pub fn resolve_from(cx: &BuildCx<'_>, start: TermKey, target: &str) -> Result<Option<Resolved>> {
    resolve_with(cx, start, target, &mut |term, rest| {
        let index = cx.get::<CellIndex>(term)?;
        Ok(match_cell(&index.cells.by_path, rest))
    })
}

/// [`resolve_from`] over any [`Structure`], with `index` answering the [`CellIndex`] of a term
/// (the fact of a build, a cache of a stored model): one walk for both.
pub fn resolve_through(
    structure: &dyn Structure,
    start: TermKey,
    target: &str,
    index: &mut dyn FnMut(TermKey) -> Result<Arc<HashMap<String, LocalCell>>>,
) -> Result<Option<Resolved>> {
    resolve_with(structure, start, target, &mut |term, rest| {
        let index = index(term)?;
        Ok(match_cell(index.as_ref(), rest))
    })
}

fn resolve_with(
    structure: &dyn Structure,
    start: TermKey,
    target: &str,
    find: &mut dyn FnMut(TermKey, &str) -> Result<Option<(LocalCell, usize)>>,
) -> Result<Option<Resolved>> {
    let mut term = start;
    let mut rest = target;
    let mut chain = Vec::new();
    loop {
        if structure.cell_count(term) == 0 {
            break;
        }
        let Some((cell, end)) = find(term, rest)? else {
            break;
        };
        chain.push((term, cell));
        term = structure.child(term, cell);
        rest = &rest[end..];
        match rest.strip_prefix('/') {
            Some(after) => rest = after,
            None => {
                debug_assert!(rest.is_empty());
                break;
            }
        }
    }
    if chain.is_empty() {
        return Ok(None);
    }
    Ok(Some(Resolved {
        chain,
        tail: rest.to_owned(),
    }))
}

/// The rendered cell paths of a term of any [`Structure`], to the cell.
pub fn cell_index(structure: &dyn Structure, term: TermKey) -> HashMap<String, LocalCell> {
    (0..structure.cell_count(term))
        .map(|i| {
            let cell = LocalCell(i as u32);
            (structure.render_cell(term, cell), cell)
        })
        .collect()
}

/// The path of a chain below its start term, rendered through the path tables: for a row, an
/// override's placement or an error.
pub fn render_chain(ids: &TermIds<'_>, chain: &[(TermKey, LocalCell)]) -> String {
    let mut out = String::new();
    for (term, cell) in chain {
        if !out.is_empty() {
            out.push('/');
        }
        fabric_verilog::identity::append_canonical(&mut out, ids.paths(*term).segments(*cell));
    }
    out
}

/// [`render_chain`] over any [`Structure`].
pub fn render_chain_in(structure: &dyn Structure, chain: &[(TermKey, LocalCell)]) -> String {
    let mut out = String::new();
    for (term, cell) in chain {
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(&structure.render_cell(*term, *cell));
    }
    out
}

/// [`term_of`] over any [`Structure`].
pub fn term_in(structure: &dyn Structure, chain: &[(TermKey, LocalCell)]) -> TermKey {
    chain.last().map_or(structure.root(), |(term, cell)| {
        structure.child(*term, *cell)
    })
}

/// The term a chain ends in: the root for the empty chain.
pub fn term_of(ids: &TermIds<'_>, chain: &[(TermKey, LocalCell)]) -> TermKey {
    chain
        .last()
        .map_or(ids.root(), |(term, cell)| ids.child(*term, *cell))
}

/// How many leading cells of a chain are placements (a cell whose type has cells of its own): all
/// of them, or all but a last leaf cell.
pub(super) fn placement_prefix(ids: &TermIds<'_>, chain: &[(TermKey, LocalCell)]) -> usize {
    match chain.last() {
        Some((term, cell)) if ids.block(ids.child(*term, *cell)).cells.is_empty() => {
            chain.len() - 1
        }
        _ => chain.len(),
    }
}

pub(super) fn common(a: &[(TermKey, LocalCell)], b: &[(TermKey, LocalCell)]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

// ---------------------------------------------------------------------------------------------
// Relativized facts

/// A path below an owner: the cells below it and the remainder after the deepest cell.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RelPath {
    pub chain: Chain,
    pub tail: String,
}

/// A constraint value with every path made a [`RelPath`] below the owner. Ordered, so a fact list
/// has a canonical order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum RelValue {
    Unsigned(u64),
    Ratio(u64, u64),
    PositionMm([i64; 3]),
    RotationUdeg(i64),
    OrientationAxes([[i64; 2]; 3], [[i64; 2]; 3]),
    PositionNm([i64; 3]),
    Placement(i64, i64, i64, String),
    Text(String),
    Alternatives(Vec<String>),
    Cells(Vec<RelPath>),
    Pins(Vec<RelPath>),
}

/// One obligation below its owner: property, kind, target and value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RelFact {
    /// The cell, pin or port the fact is about; the empty path when the target is a set.
    pub target: RelPath,
    /// The `Set` form of the target (RT-ARCH-1009): the members of a set below the owner, named by
    /// structure. A fact with a target set passes down the block tree as a set and is expanded to
    /// path facts only at the term that consumes its members.
    pub target_set: Option<RelSet>,
    pub property: ConstraintProperty,
    pub kind: ObjectKind,
    pub value: RelValue,
    /// Sets whose members are part of a `Cells` or `Pins` value, beside its paths.
    pub value_sets: Vec<RelSet>,
}

/// A fact with the placement that owns it, as a chain from the root.
#[derive(Debug, Clone)]
pub struct Owned {
    pub owner: Chain,
    pub fact: RelFact,
}

/// The paths a value names. Exhaustive on purpose: a new value variant must say whether it holds
/// cell paths before it compiles. `Text` and `Alternatives` hold identifiers and enumerations
/// (specification ids, route names, start units, designators), never cell paths.
pub(super) fn value_paths(value: &ConstraintValue) -> &[String] {
    match value {
        ConstraintValue::CellReferences { cells } => cells,
        ConstraintValue::PinReferences { pins } => pins,
        ConstraintValue::Unsigned(_)
        | ConstraintValue::Ratio { .. }
        | ConstraintValue::PositionMm { .. }
        | ConstraintValue::RotationUdeg { .. }
        | ConstraintValue::OrientationAxes { .. }
        | ConstraintValue::PositionNm { .. }
        | ConstraintValue::Placement { .. }
        | ConstraintValue::Text(_)
        | ConstraintValue::Alternatives(_) => &[],
    }
}

pub(super) fn rel_value(value: &ConstraintValue, owner: usize, paths: &[Resolved]) -> RelValue {
    let rel = |paths: &[Resolved]| {
        paths
            .iter()
            .map(|p| RelPath {
                chain: p.chain[owner..].to_vec(),
                tail: p.tail.clone(),
            })
            .collect::<Vec<_>>()
    };
    match value {
        ConstraintValue::Unsigned(n) => RelValue::Unsigned(*n),
        ConstraintValue::Ratio {
            numerator,
            denominator,
        } => RelValue::Ratio(*numerator, *denominator),
        ConstraintValue::PositionMm { coordinates } => RelValue::PositionMm(*coordinates),
        ConstraintValue::RotationUdeg { rotation_udeg } => RelValue::RotationUdeg(*rotation_udeg),
        ConstraintValue::OrientationAxes { x_axis, y_axis } => {
            RelValue::OrientationAxes(*x_axis, *y_axis)
        }
        ConstraintValue::PositionNm { coordinates_nm } => RelValue::PositionNm(*coordinates_nm),
        ConstraintValue::Placement {
            x_nm,
            y_nm,
            rotation_udeg,
            side,
        } => RelValue::Placement(*x_nm, *y_nm, *rotation_udeg, side.clone()),
        ConstraintValue::Text(text) => RelValue::Text(text.clone()),
        ConstraintValue::Alternatives(items) => RelValue::Alternatives(items.clone()),
        ConstraintValue::CellReferences { .. } => RelValue::Cells(rel(paths)),
        ConstraintValue::PinReferences { .. } => RelValue::Pins(rel(paths)),
    }
}

// ---------------------------------------------------------------------------------------------
// Families

/// Whether the tables moved so far consume a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    /// `RT_ROW`, `RT_RACK_U`: rack placement.
    Placement,
    /// `RT_POSITION_MM`, `RT_ROTATION_DEG`, `RT_ORIENTATION_AXES`: a frame, stored as a `PlacementFrames` row of the term that authored it
    /// (the root term for a clause outside any block). It never makes placements differ.
    Frame,
    /// `RT_PLACEMENT`, `RT_NO_CONNECT`: where a part sits on its board and which of its pins are
    /// open on purpose, read by the topology instance of the part's owner; `RT_REFERENCE_DESIGNATOR`
    /// (RT-ARCH-1019), stored as a `ReferenceDesignators` row of the owner.
    Board,
    /// Everything else: projected and counted.
    Other(ConstraintProperty),
}

pub fn family(property: ConstraintProperty) -> Family {
    match property {
        ConstraintProperty::PositionMm
        | ConstraintProperty::RotationDeg
        | ConstraintProperty::OrientationAxes => Family::Frame,
        ConstraintProperty::Row | ConstraintProperty::RackU => Family::Placement,
        ConstraintProperty::Placement
        | ConstraintProperty::NoConnect
        | ConstraintProperty::ReferenceDesignator => Family::Board,
        other => Family::Other(other),
    }
}

/// Per property: obligations seen and obligations resolved to cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PropertyStat {
    pub obligations: usize,
    pub resolved: usize,
}

/// `ConstraintIndex` value: every obligation of the design, by family and owner term.
#[derive(Debug, Default)]
pub struct Index {
    /// The frames of the flat clauses, all owned by the root: the target cell chain from the root
    /// and its offset in millimeters.
    pub frames: Vec<Frame>,
    /// The placement family, by owner term index.
    pub placement: Vec<Vec<Owned>>,
    /// The board family, by owner term index (the term holding the topology instance of the
    /// part's owner).
    pub board: Vec<Vec<Owned>>,
    /// Every other property, by owner term index.
    pub other: Vec<Vec<Owned>>,
    pub obligations: usize,
    /// Obligations that name no cell (domains, planes, contracts, wiring rules, nets): they stay
    /// root entries.
    pub root_entries: usize,
    pub by_property: BTreeMap<ConstraintProperty, PropertyStat>,
}

/// The frame of one cell, from its `RT_POSITION_MM` and `RT_ROTATION_DEG` clauses: the cell it
/// places, relative to the term that authored it. A property no clause gave is `None` (the offset
/// zero, no turn); a second clause of one property is a second `Frame`, which `check_frames`
/// refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub target: Chain,
    pub offset: Option<[i64; 3]>,
    pub rotation_udeg: Option<i64>,
    /// `RT_ORIENTATION_AXES` (RT-ARCH-820 stage a): the turn in three dimensions. A frame holds
    /// this or `rotation_udeg`, never both.
    pub axes: Option<crate::placement_frame::Axes>,
}

impl Frame {
    /// The frame the clauses give, in the form every reader composes.
    pub fn frame(&self) -> crate::placement_frame::Frame {
        crate::placement_frame::Frame {
            offset_mm: self.offset.unwrap_or([0; 3]),
            rotation_udeg: self.rotation_udeg.unwrap_or(0),
            axes: self.axes,
        }
    }

    /// Record the clause of a frame property (`offset` or `rotation`, as the clause's value) for
    /// `target` in `frames`: into the frame of that target that lacks the property, else as a
    /// new frame.
    pub fn record(
        frames: &mut Vec<Frame>,
        target: &Chain,
        value: &ConstraintValue,
    ) -> Result<usize> {
        let (offset, rotation_udeg, axes) = match value {
            ConstraintValue::PositionMm { coordinates } => (Some(*coordinates), None, None),
            ConstraintValue::RotationUdeg { rotation_udeg } => (None, Some(*rotation_udeg), None),
            ConstraintValue::OrientationAxes { x_axis, y_axis } => {
                let axes = crate::placement_frame::Axes {
                    x: *x_axis,
                    y: *y_axis,
                };
                axes.check()?;
                (None, None, Some(axes))
            }
            _ => bail!("a placement frame clause holds neither a position nor a turn"),
        };
        // A property goes into the frame of its target that lacks it; the two turns exclude each
        // other, so a cell with both gets two frames, which `check_frames` reports as a conflict.
        let free = frames.iter().position(|f| {
            f.target == *target
                && (offset.is_none() || f.offset.is_none())
                && (rotation_udeg.is_none() || (f.rotation_udeg.is_none() && f.axes.is_none()))
                && (axes.is_none() || (f.axes.is_none() && f.rotation_udeg.is_none()))
        });
        match free {
            Some(at) => {
                frames[at].offset = frames[at].offset.or(offset);
                frames[at].rotation_udeg = frames[at].rotation_udeg.or(rotation_udeg);
                frames[at].axes = frames[at].axes.or(axes);
                Ok(at)
            }
            None => {
                frames.push(Frame {
                    target: target.clone(),
                    offset,
                    rotation_udeg,
                    axes,
                });
                Ok(frames.len() - 1)
            }
        }
    }

    /// The property two frames of one cell both give, for the conflict message.
    pub fn clash(&self, other: &Frame) -> &'static str {
        let turns = |f: &Frame| (f.rotation_udeg.is_some(), f.axes.is_some());
        let turn = match (
            self.offset.is_some() && other.offset.is_some(),
            turns(self),
            turns(other),
        ) {
            // Both frames turn the cell by the one property, or by the two that exclude each other.
            (_, (true, _), (true, _)) => Some("RT_ROTATION_DEG"),
            (_, (_, true), (_, true)) => Some("RT_ORIENTATION_AXES"),
            (_, (true, _), (_, true)) | (_, (_, true), (true, _)) => {
                return "RT_ROTATION_DEG and RT_ORIENTATION_AXES";
            }
            _ => None,
        };
        match (self.offset.is_some() && other.offset.is_some(), turn) {
            (true, None) => "RT_POSITION_MM",
            (false, Some(turn)) => turn,
            (true, Some("RT_ROTATION_DEG")) => "RT_POSITION_MM and RT_ROTATION_DEG",
            (true, Some(_)) => "RT_POSITION_MM and RT_ORIENTATION_AXES",
            (false, None) => "RT_POSITION_MM and RT_ROTATION_DEG",
        }
    }
}

/// The `PlacementFrames` row key of a frame in the term that authored it: the root keeps the
/// path, any other term writes the target below `REL`.
pub fn frame_key(ids: &TermIds<'_>, root: bool, target: &Chain) -> String {
    let path = render_chain(ids, target);
    if root {
        path
    } else {
        format!("{}/{path}", fabric_model::normalized::REL)
    }
}

/// `ConstraintIndex`: one pass over the obligations of the constraint set (and the resolver's
/// selected rack starts), resolved, owned and relativized.
pub struct ConstraintIndex;

/// An obligation whose target and value paths resolved.
struct Pending<'a> {
    obligation: &'a ConstraintObligation,
    target: Resolved,
    values: Vec<Resolved>,
}

/// The unpinned start units the resolver selected, as `RT_RACK_U` obligations (the pinned ones are
/// authored obligations already).
fn choice_obligations(choices: &[PlacementChoice]) -> Vec<ConstraintObligation> {
    choices
        .iter()
        .filter(|choice| !choice.pinned)
        .map(|choice| ConstraintObligation {
            target: choice.target.clone(),
            kind: ObjectKind::Cell,
            property: ConstraintProperty::RackU,
            value: ConstraintValue::Unsigned(choice.start_u),
            origins: Vec::new(),
            is_default: true,
            scope: None,
        })
        .collect()
}

fn resolve_obligation<'a>(
    cx: &BuildCx<'_>,
    obligation: &'a ConstraintObligation,
) -> Result<Option<Pending<'a>>> {
    if !matches!(
        obligation.kind,
        ObjectKind::Cell | ObjectKind::Port | ObjectKind::Pin
    ) {
        return Ok(None);
    }
    let Some(target) = resolve(cx, &obligation.target)? else {
        return Ok(None);
    };
    let mut values = Vec::new();
    for path in value_paths(&obligation.value) {
        let Some(resolved) = resolve(cx, path)? else {
            return Ok(None);
        };
        values.push(resolved);
    }
    Ok(Some(Pending {
        obligation,
        target,
        values,
    }))
}

/// The nearest ancestor cell of the last cell of `chain` whose specification is of `kind`: the
/// index of that cell.
pub(super) fn nearest_ancestor(
    cx: &BuildCx<'_>,
    chain: &Chain,
    kind: ComponentKind,
) -> Result<Option<usize>> {
    let ids = cx.ids();
    for i in (0..chain.len().saturating_sub(1)).rev() {
        let (term, cell) = chain[i];
        let bound = cx.get::<Bound>(ids.child(term, cell))?;
        if bound_of(&bound).is_some_and(|b| b.specification.kind == kind) {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// The length of the owner chain of a placement-family obligation: the record it lands in is a
/// rack row (position and row) or a `device_rack_placements` row (rack unit).
fn placement_owner(
    cx: &BuildCx<'_>,
    pending: &Pending<'_>,
    row_of: &HashMap<&Chain, &Resolved>,
) -> Result<usize> {
    let ids = cx.ids();
    let chain = &pending.target.chain;
    let own = placement_prefix(ids, chain);
    match pending.obligation.property {
        ConstraintProperty::Row => {
            if let Some(scope) = row_of.get(chain) {
                let prefix = placement_prefix(ids, &scope.chain);
                Ok(common(&chain[..own], &scope.chain[..prefix]))
            } else if let Some(row) = nearest_ancestor(cx, chain, ComponentKind::Row)? {
                Ok(own.min(row + 1))
            } else {
                Ok(own)
            }
        }
        ConstraintProperty::RackU => {
            let rack = nearest_ancestor(cx, chain, ComponentKind::Rack)?.with_context(|| {
                format!(
                    "RT_RACK_U on {}: rack placement requires an explicit physical rack ancestor",
                    pending.obligation.target
                )
            })?;
            Ok(own.min(rack + 1))
        }
        other => bail!("{} is not a placement property", other.name()),
    }
}

/// The length of the owner chain of a board-family obligation: the record it lands in is the
/// topology instance of the part's owner, the nearest enclosing physical node or, with none, the
/// outermost specified part of its chain (the internal topology owner rule).
fn board_owner(cx: &BuildCx<'_>, pending: &Pending<'_>) -> Result<usize> {
    let ids = cx.ids();
    let chain = &pending.target.chain;
    let own = placement_prefix(ids, chain);
    let bound_at = |i: usize| -> Result<
        Option<std::sync::Arc<fabric_verilog::specification::BoundSpecification>>,
    > {
        let (term, cell) = chain[i];
        Ok((*cx.get::<Bound>(ids.child(term, cell))?).clone())
    };
    for i in (0..chain.len().saturating_sub(1)).rev() {
        if bound_at(i)?
            .is_some_and(|b| crate::verilog::physical_kind(b.specification.kind).is_some())
        {
            return Ok(own.min(i + 1));
        }
    }
    for i in 0..chain.len() {
        if bound_at(i)?.is_some() {
            return Ok(own.min(i + 1));
        }
    }
    Ok(own)
}

/// The length of the owner chain of any other obligation: the deepest placement that is a prefix
/// of the target and of every path in the value.
fn general_owner(ids: &TermIds<'_>, pending: &Pending<'_>) -> usize {
    let target = &pending.target.chain;
    let mut owner = placement_prefix(ids, target);
    for value in &pending.values {
        let prefix = placement_prefix(ids, &value.chain);
        owner = common(&target[..owner], &value.chain[..prefix]);
    }
    owner
}

impl Fact for ConstraintIndex {
    type Key = Whole;
    type Value = Index;
    const NAME: &'static str = "ConstraintIndex";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<Index> {
        let ids = cx.ids();
        let mut index = Index {
            placement: vec![Vec::new(); ids.len()],
            board: vec![Vec::new(); ids.len()],
            other: vec![Vec::new(); ids.len()],
            ..Index::default()
        };
        let Some(set) = cx.constraints() else {
            return Ok(index);
        };
        let selected = choice_obligations(cx.placement_choices());
        let mut pending = Vec::new();
        for obligation in set.obligations.iter().chain(&selected) {
            index.obligations += 1;
            let stat = index.by_property.entry(obligation.property).or_default();
            stat.obligations += 1;
            match resolve_obligation(cx, obligation)? {
                Some(p) => {
                    stat.resolved += 1;
                    pending.push(p);
                }
                None => {
                    ensure!(
                        family(obligation.property) != Family::Placement,
                        "{} on {}: a placement obligation names no cell",
                        obligation.property.name(),
                        obligation.target
                    );
                    index.root_entries += 1;
                }
            }
        }
        // The Row each rack selects by `RT_ROW`: a rack fact lands in the row of the rack's Row.
        let row_of: HashMap<&Chain, &Resolved> = pending
            .iter()
            .filter(|p| p.obligation.property == ConstraintProperty::Row)
            .filter_map(|p| p.values.first().map(|scope| (&p.target.chain, scope)))
            .collect();
        for p in &pending {
            let property = p.obligation.property;
            let family = family(property);
            if family == Family::Frame {
                ensure!(
                    p.obligation.scope.is_none(),
                    "{} on {} was written in the block {:?}: a flat constraint set of a \
                     module-scoped script cannot be an input of the term track; evaluate it with \
                     `build::scoped::evaluate` and give the build `with_scoped`",
                    p.obligation.property.name(),
                    p.obligation.target,
                    p.obligation.scope
                );
                ensure!(
                    matches!(
                        p.obligation.value,
                        ConstraintValue::PositionMm { .. }
                            | ConstraintValue::RotationUdeg { .. }
                            | ConstraintValue::OrientationAxes { .. }
                    ),
                    "{} on {} holds no value of its kind",
                    p.obligation.property.name(),
                    p.obligation.target
                );
                ensure!(
                    p.obligation.kind == ObjectKind::Cell && p.target.tail.is_empty(),
                    "{} on {} requires a cell",
                    p.obligation.property.name(),
                    p.obligation.target
                );
                Frame::record(&mut index.frames, &p.target.chain, &p.obligation.value)?;
                continue;
            }
            let owner = match family {
                Family::Frame => unreachable!("frames are handled above"),
                Family::Placement => placement_owner(cx, p, &row_of)?,
                Family::Board => board_owner(cx, p)?,
                Family::Other(_) => general_owner(ids, p),
            };
            let fact = RelFact {
                target: RelPath {
                    chain: p.target.chain[owner..].to_vec(),
                    tail: p.target.tail.clone(),
                },
                target_set: None,
                property,
                kind: p.obligation.kind,
                value: rel_value(&p.obligation.value, owner, &p.values),
                value_sets: Vec::new(),
            };
            let owner_chain = p.target.chain[..owner].to_vec();
            let term = term_of(ids, &owner_chain).index();
            let owned = Owned {
                owner: owner_chain,
                fact,
            };
            match family {
                Family::Frame => unreachable!("frames are handled above"),
                Family::Placement => index.placement[term].push(owned),
                Family::Board => index.board[term].push(owned),
                Family::Other(_) => index.other[term].push(owned),
            }
        }
        Ok(index)
    }
}

// ---------------------------------------------------------------------------------------------
// The view of one term

/// The placements of a term that own the same placement-family facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Class {
    /// In canonical order (target chain, property, value), never obligation or origin order.
    pub facts: Vec<RelFact>,
    /// The owner chains of the placements, sorted.
    pub placements: Vec<Chain>,
}

/// `ConstraintView` value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub classes: Vec<Class>,
    /// Placements of the term owning no placement-family fact.
    pub unconstrained: u128,
}

impl View {
    /// The number of distinct fact lists among all placements (the unconstrained ones count as
    /// one list).
    pub fn kinds(&self) -> usize {
        self.classes.len() + usize::from(self.unconstrained > 0)
    }
}

/// Group `owned` facts by owner chain, then owners by equal canonical fact list.
pub fn classes_of(owned: &[Owned]) -> Vec<Class> {
    let mut by_owner: BTreeMap<&Chain, Vec<RelFact>> = BTreeMap::new();
    for entry in owned {
        by_owner
            .entry(&entry.owner)
            .or_default()
            .push(entry.fact.clone());
    }
    let mut by_facts: BTreeMap<Vec<RelFact>, Vec<Chain>> = BTreeMap::new();
    for (owner, mut facts) in by_owner {
        facts.sort();
        facts.dedup();
        by_facts.entry(facts).or_default().push(owner.clone());
    }
    by_facts
        .into_iter()
        .map(|(facts, placements)| Class { facts, placements })
        .collect()
}

/// `ConstraintView`: the classes of a term's placements over the facts the moved tables consume.
pub struct ConstraintView;

impl Fact for ConstraintView {
    type Key = TermKey;
    type Value = View;
    const NAME: &'static str = "ConstraintView";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<View> {
        let index = cx.get::<ConstraintIndex>(Whole)?;
        let mut consumed = index.placement[term.index()].clone();
        consumed.extend(index.board[term.index()].iter().cloned());
        let classes = classes_of(&consumed);
        let owners: u128 = classes.iter().map(|c| c.placements.len() as u128).sum();
        let placements = cx.ids().block(term).placements;
        ensure!(
            owners <= placements,
            "{} owns facts in {owners} placements but is placed {placements} times",
            cx.ids().name(term)
        );
        Ok(View {
            classes,
            unconstrained: placements - owners,
        })
    }
}

// ---------------------------------------------------------------------------------------------
// RT_ROW on an ordinary scope

/// `RowSelection`: the cells of an ordinary scope (a term with no Row specification) whose racks
/// select the scope as their Row with `RT_ROW`. The scope is then a Row node of its parent, the
/// selecting racks (and the hierarchy nodes below them) belong to it, and its other cells keep
/// the context the scope itself has (`verilog_placement::hierarchy` and `add_typed_rows`). Every
/// placement of the scope must carry the same selection: otherwise the term needs variants. Empty
/// for a Row, for a scope nobody selects and for a build without constraints.
pub struct RowSelection;

impl Fact for RowSelection {
    type Key = TermKey;
    type Value = Vec<Chain>;
    const NAME: &'static str = "RowSelection";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Vec<Chain>> {
        let ids = cx.ids();
        let own = cx.get::<Bound>(term)?;
        if bound_of(&own).is_some_and(|b| b.specification.kind == ComponentKind::Row)
            || ids.block(term).cells.is_empty()
            || ids.block(term).placements == 0
        {
            return Ok(Vec::new());
        }
        if cx.scoped().is_some() {
            return super::scoped::row_selection(cx, term);
        }
        if cx.constraints().is_none() {
            return Ok(Vec::new());
        }
        let index = cx.get::<ConstraintIndex>(Whole)?;
        let mut by_owner: BTreeMap<&Chain, BTreeSet<Chain>> = BTreeMap::new();
        for owned in &index.placement[term.index()] {
            if let Some(chain) = selecting_chain(ids, term, &owned.fact)? {
                by_owner.entry(&owned.owner).or_default().insert(chain);
            }
        }
        let mut sets = by_owner.values();
        let Some(first) = sets.next() else {
            return Ok(Vec::new());
        };
        ensure!(
            sets.all(|set| set == first) && by_owner.len() as u128 == ids.block(term).placements,
            "{}: only some of its {} placements select it with RT_ROW, or they select different \
             racks; the term needs variants",
            ids.name(term),
            ids.block(term).placements
        );
        Ok(first.iter().cloned().collect())
    }
}

/// The placing chain below `term` a fact makes a rack that selects `term` as its Row, if it is an
/// `RT_ROW` fact owned by `term` whose scope is the term itself.
pub(super) fn selecting_chain(
    ids: &TermIds<'_>,
    term: TermKey,
    fact: &RelFact,
) -> Result<Option<Chain>> {
    if fact.property != ConstraintProperty::Row {
        return Ok(None);
    }
    let RelValue::Cells(scopes) = &fact.value else {
        return Ok(None);
    };
    if scopes.first().is_none_or(|scope| !scope.chain.is_empty()) {
        return Ok(None);
    }
    let chain = &fact.target.chain;
    ensure!(
        chain.first().is_some_and(|&(t, _)| t == term) && fact.target.tail.is_empty(),
        "RT_ROW on {} selects the scope {}, but the rack is not below the scope",
        render_chain(ids, chain),
        ids.name(term)
    );
    Ok(Some(chain.clone()))
}

// ---------------------------------------------------------------------------------------------
// Placements of one term

/// `FirstPlacement`: the first placement of a term in the producer's placement order (depth first
/// in cell order), without enumerating placements: a walk that enters each type once reaches
/// every type first at its first placement.
pub struct FirstPlacement;

fn find_first(
    ids: &TermIds<'_>,
    from: TermKey,
    target: TermKey,
    seen: &mut [bool],
    path: &mut Chain,
) -> bool {
    for index in 0..ids.block(from).cells.len() {
        let cell = LocalCell(index as u32);
        let child = ids.child(from, cell);
        if ids.block(child).cells.is_empty() {
            continue;
        }
        path.push((from, cell));
        if child == target {
            return true;
        }
        if !seen[child.index()] {
            seen[child.index()] = true;
            if find_first(ids, child, target, seen, path) {
                return true;
            }
        }
        path.pop();
    }
    false
}

impl Fact for FirstPlacement {
    type Key = TermKey;
    type Value = Chain;
    const NAME: &'static str = "FirstPlacement";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Chain> {
        let ids = cx.ids();
        let mut path = Vec::new();
        if term != ids.root() {
            let mut seen = vec![false; ids.len()];
            seen[ids.root().index()] = true;
            ensure!(
                find_first(ids, ids.root(), term, &mut seen, &mut path),
                "{} is not placed below the top",
                ids.name(term)
            );
        }
        Ok(path)
    }
}

/// `PlacementsOf`: every placement of a term as a chain, in the producer's order (depth first,
/// cell order). It lists placements, so it is for the few terms whose placements differ and for
/// designs within the expansion budget.
pub struct PlacementsOf;

impl Fact for PlacementsOf {
    type Key = TermKey;
    type Value = Vec<Chain>;
    const NAME: &'static str = "PlacementsOf";

    fn compute(cx: &BuildCx<'_>, target: TermKey) -> Result<Vec<Chain>> {
        Ok(placements_in(cx, target))
    }
}

/// Every placement of `target` as a chain, in the producer's order (depth first, cell order),
/// over any [`Structure`].
pub fn placements_in(structure: &dyn Structure, target: TermKey) -> Vec<Chain> {
    // Which terms hold the target below them, by memoized descent from the root.
    fn holds(
        s: &dyn Structure,
        memo: &mut HashMap<TermKey, bool>,
        term: TermKey,
        target: TermKey,
    ) -> bool {
        if let Some(known) = memo.get(&term) {
            return *known;
        }
        let found = term == target
            || (0..s.cell_count(term))
                .any(|i| holds(s, memo, s.child(term, LocalCell(i as u32)), target));
        memo.insert(term, found);
        found
    }
    fn walk(
        s: &dyn Structure,
        memo: &mut HashMap<TermKey, bool>,
        from: TermKey,
        target: TermKey,
        path: &mut Chain,
        out: &mut Vec<Chain>,
    ) {
        for index in 0..s.cell_count(from) {
            let cell = LocalCell(index as u32);
            let child = s.child(from, cell);
            if !holds(s, memo, child, target) || s.cell_count(child) == 0 {
                continue;
            }
            path.push((from, cell));
            if child == target {
                out.push(path.clone());
            } else {
                walk(s, memo, child, target, path, out);
            }
            path.pop();
        }
    }
    let mut out = Vec::new();
    if target == structure.root() {
        out.push(Vec::new());
    } else {
        walk(
            structure,
            &mut HashMap::new(),
            structure.root(),
            target,
            &mut Vec::new(),
            &mut out,
        );
    }
    out
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    const IDENTITY: ([[i64; 2]; 3], [[i64; 2]; 3]) =
        ([[1, 0], [0, 0], [0, 0]], [[0, 0], [1, 0], [0, 0]]);

    fn axes() -> ConstraintValue {
        ConstraintValue::OrientationAxes {
            x_axis: IDENTITY.0,
            y_axis: IDENTITY.1,
        }
    }

    /// A position and orientation axes of one cell are one frame; a rotation and orientation axes
    /// of one cell are two (the turns exclude each other), which `check_frames` reports as the
    /// conflict named by `clash`.
    #[test]
    fn orientation_axes_join_a_position_and_exclude_a_rotation() {
        let target: Chain = Vec::new();
        let mut frames = Vec::new();
        Frame::record(
            &mut frames,
            &target,
            &ConstraintValue::PositionMm {
                coordinates: [1, 2, 3],
            },
        )
        .unwrap();
        Frame::record(&mut frames, &target, &axes()).unwrap();
        assert_eq!(frames.len(), 1);
        let frame = frames[0].frame();
        assert_eq!(frame.offset_mm, [1, 2, 3]);
        assert!(frame.axes.is_some() && frame.rotation_udeg == 0);

        let mut frames = Vec::new();
        Frame::record(
            &mut frames,
            &target,
            &ConstraintValue::RotationUdeg {
                rotation_udeg: 90_000_000,
            },
        )
        .unwrap();
        Frame::record(&mut frames, &target, &axes()).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(
            frames[0].clash(&frames[1]),
            "RT_ROTATION_DEG and RT_ORIENTATION_AXES"
        );
        // Two orientations of one cell clash by their own name.
        let mut frames = Vec::new();
        Frame::record(&mut frames, &target, &axes()).unwrap();
        Frame::record(&mut frames, &target, &axes()).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].clash(&frames[1]), "RT_ORIENTATION_AXES");
        // Axes that are not orthogonal never become a frame.
        let bad = ConstraintValue::OrientationAxes {
            x_axis: [[1, 0], [0, 0], [0, 0]],
            y_axis: [[1, 0], [1, 0], [0, 0]],
        };
        assert!(Frame::record(&mut Vec::new(), &target, &bad).is_err());
    }
}
