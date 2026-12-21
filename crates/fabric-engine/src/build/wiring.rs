//! Wiring on the term track (RT-ARCH-814 step 4b.5a): cable segments per term, panel crossings,
//! and the law that composes them into the flat model's connections.
//!
//! The flat model stores a connection as a logical link between two device ports that names every
//! cable segment it runs through; in the lane-shuffled 2GW the two ends of one link lie in a
//! compute hall and a spine hall, so the deepest block holding both is the datacenter and there
//! are millions of them. The algebra here stores what is real and small instead: a cable is a cell
//! of the term that instantiates it, a passive part's wiring is a fixed map between its faces, a
//! net bundle carries a range of nets across a term boundary. A connection is the composition of
//! segments along a lane: it is derived ([`lane_path`]), never stored.
//!
//! Facts (all keyed by block type):
//! - [`Exports`]: the one-step export alias of each terminal of a part (a device's terminal to the
//!   chip terminal behind it), as cells below the part and a pin.
//! - [`CableMap`]: the lane pairs of a cable type (which of its terminals continue into which),
//!   its length fact and its end faces.
//! - [`PanelMap`]: the front and back terminals of a panel type and its wiring map between them.
//! - [`Segments`]: per term, one [`Segment`] per cable cell and one [`Crossing`] per panel cell.
//!   A cable end is a [`SegmentEnd`]: the terminals of this term it meets (found through [`Pins`],
//!   down through the stubs of the cells below) and the port bits of the term it leaves through.
//!
//! Nothing here reads the flat instance list or the flat model. A terminal is a [`Pinned`]: the
//! cells from a root term down to the part and the pin; a path string is rendered only for a row,
//! an error or a test.
use super::internal::{LocalNet, LocalPin, PinsOf};
use super::parts::{bound_of, Bound};
use super::{BuildCx, Fact, LocalCell};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    identity::escape,
    specification::{ComponentKind, TerminalBinding},
};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pub(crate) mod closed_lanes;
mod lane_runs;
mod net_sections;
mod route_regions;
pub(crate) use net_sections::NetSections;

// ---------------------------------------------------------------------------------------------
// Where the wiring reads its facts

/// The export aliases of a part type: terminal pin to the cells below the part and the pin there.
pub type ExportMap = HashMap<u32, (Vec<LocalCell>, LocalPin)>;

/// The block structure the rows are read against: the cells of each term and the term of each
/// cell. The [`BuildCx`] answers it from the block tree, a stored `Model` from its cells table
/// (RT-ARCH-814 step 5a).
pub trait Structure: Sync {
    fn root(&self) -> TermKey;
    /// The term of the cell `cell` of `term`.
    fn child(&self, term: TermKey, cell: LocalCell) -> TermKey;
    /// The term reached by following `chain` from `root`, including `root` for an empty chain.
    fn term_at(&self, root: TermKey, chain: &[LocalCell]) -> TermKey {
        chain
            .iter()
            .fold(root, |term, &cell| self.child(term, cell))
    }
    /// The canonical spelling of a cell of `term`.
    fn render_cell(&self, term: TermKey, cell: LocalCell) -> String;
    fn cell_count(&self, term: TermKey) -> usize;
}

impl Structure for BuildCx<'_> {
    fn root(&self) -> TermKey {
        self.ids().root()
    }
    fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
        self.ids().child(term, cell)
    }
    fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
        self.ids().paths(term).render(cell)
    }
    fn cell_count(&self, term: TermKey) -> usize {
        self.ids().block(term).cells.len()
    }
}

/// A stored model answers the structure from its cells table. A variant term has no cells of its
/// own: it reads those of the term it is a variant of.
impl Structure for fabric_model::normalized::Model {
    fn root(&self) -> TermKey {
        self.root
    }
    fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
        self.cells_of(term)[cell.index()].child
    }
    fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
        self.cells_of(term)[cell.index()].name.clone()
    }
    fn cell_count(&self, term: TermKey) -> usize {
        self.cells_of(term).len()
    }
}

/// What net resolution reads (RT-ARCH-814 step 4b.5b-1): the block structure, the nets of each
/// term, the exports and kind of each part type and the id of each terminal. Two sources answer
/// it, the [`BuildCx`] facts and the rows of a term-track model
/// (`build::routes::ModelSource`), and every function below runs over either: one algorithm, so
/// the rows cannot drift from the facts.
/// A value a source holds for a term: borrowed from the source (no reference count touched, so
/// threads reading the same hot term do not contend on it) or shared.
pub enum Held<'a, T> {
    Borrowed(&'a T),
    Shared(Arc<T>),
}

impl<T> std::ops::Deref for Held<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        match self {
            Held::Borrowed(value) => value,
            Held::Shared(value) => value,
        }
    }
}

pub trait WireSource: Structure {
    fn pins(&self, term: TermKey) -> Result<Held<'_, PinsOf>>;
    fn exports(&self, term: TermKey) -> Result<Held<'_, ExportMap>>;
    /// The part kind of the term; `None` when it carries no specification.
    fn kind(&self, term: TermKey) -> Result<Option<ComponentKind>>;
    /// The id of a terminal of a part type.
    fn terminal_id(&self, term: TermKey, pin: LocalPin) -> Result<String>;
    /// The terminal a lane entering the cable type at `pin` leaves by; `None` when it does not
    /// continue (an unmated lane).
    fn cable_partner(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>>;
    /// The terminal a lane entering the panel type at `pin` leaves by.
    fn panel_across(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>>;

    /// A named HDL wire can be exported even when it reaches no local
    /// physical terminal. Physical connectivity keeps using PinsOf.
    fn named_net_above(
        &self,
        parent: TermKey,
        cell: LocalCell,
        net: LocalNet,
        offset: u64,
    ) -> Result<Option<(LocalNet, u64)>> {
        Ok(self.pins(parent)?.net_above(cell, net, offset))
    }

    fn named_net_has_exit(&self, term: TermKey, net: LocalNet, offset: u64) -> Result<bool> {
        Ok(net_has_stub(&*self.pins(term)?, net, offset))
    }
}

impl WireSource for BuildCx<'_> {
    fn pins(&self, term: TermKey) -> Result<Held<'_, PinsOf>> {
        Ok(Held::Shared(self.get::<super::internal::Pins>(term)?))
    }
    fn named_net_above(
        &self,
        parent: TermKey,
        cell: LocalCell,
        net: LocalNet,
        offset: u64,
    ) -> Result<Option<(LocalNet, u64)>> {
        if let Some(bound) = self.pins(parent)?.net_above(cell, net, offset) {
            return Ok(Some(bound));
        }
        let types = &self.design().nets.types;
        let parent_nets = &types[self.ids().name(parent)];
        let child_nets = &types[self.ids().name(self.ids().child(parent, cell))];
        Ok(parent_nets.cells[cell.index()]
            .parent_net(child_nets, net.0, offset)
            .map(|(net, offset)| (LocalNet(net), offset)))
    }

    fn named_net_has_exit(&self, term: TermKey, net: LocalNet, offset: u64) -> Result<bool> {
        if net_has_stub(&*self.pins(term)?, net, offset) {
            return Ok(true);
        }
        let nets = &self.design().nets.types[self.ids().name(term)];
        Ok(nets.atoms_of(net.0).iter().any(|&atom| {
            offset < nets.atoms[atom as usize].len
                && nets.pieces_of_atom(atom as usize).next().is_some()
        }))
    }

    fn exports(&self, term: TermKey) -> Result<Held<'_, ExportMap>> {
        Ok(Held::Shared(self.get::<Exports>(term)?))
    }
    fn kind(&self, term: TermKey) -> Result<Option<ComponentKind>> {
        let bound = self.get::<Bound>(term)?;
        Ok(bound_of(&bound).map(|b| b.specification.kind))
    }
    fn terminal_id(&self, term: TermKey, pin: LocalPin) -> Result<String> {
        let bound = self.get::<Bound>(term)?;
        let bound = bound_of(&bound).context("a terminal of a module with no specification")?;
        Ok(bound.specification.terminals[pin.0 as usize].id.clone())
    }
    fn cable_partner(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
        let map = self.get::<CableMap>(term)?;
        let map = map
            .as_ref()
            .as_ref()
            .context("a cable type has lane maps")?;
        Ok(map.partner(pin))
    }
    fn panel_across(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
        let map = self.get::<PanelMap>(term)?;
        let map = map
            .as_ref()
            .as_ref()
            .context("a panel type has a wiring map")?;
        Ok(map.across(pin))
    }
}

// ---------------------------------------------------------------------------------------------
// Terminals of a placement

/// A terminal of a placement: the cells from a root term down to the part, outermost first, and
/// the index of the terminal in the part's specification.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pinned {
    pub chain: Vec<LocalCell>,
    pub pin: LocalPin,
}

/// The terms along a chain: element `i` is the term whose body holds `chain[i]`; the last is the
/// term of the part itself.
pub fn terms_along<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
) -> Vec<TermKey> {
    let mut terms = Vec::with_capacity(chain.len() + 1);
    terms.push(root);
    for cell in chain {
        let at = *terms.last().expect("a root");
        terms.push(cx.child(at, *cell));
    }
    terms
}

fn kind_of<S: WireSource + ?Sized>(cx: &S, term: TermKey) -> Result<Option<ComponentKind>> {
    cx.kind(term)
}

/// Whether a cable may end on a part of this kind without being a device or a panel (the rule of
/// `verilog_internal::external_ports_in`, whose `ends_a_cable` is the same test).
pub fn ends_a_cable(kind: ComponentKind) -> bool {
    kind != ComponentKind::InternalLink && crate::verilog_internal::kind(kind, false).is_some()
}

/// The canonical spelling of a cell chain below `root` (no path string is kept anywhere).
pub fn render_chain<S: WireSource + ?Sized>(cx: &S, root: TermKey, chain: &[LocalCell]) -> String {
    let mut at = root;
    let mut parts = Vec::with_capacity(chain.len());
    for cell in chain {
        parts.push(cx.render_cell(at, *cell));
        at = cx.child(at, *cell);
    }
    parts.join("/")
}

/// Prefix a term-local path with the first placement of `term` from the design root so fault
/// diagnostics inside submodules match the flat compiler's full paths.
pub(super) fn from_root(cx: &BuildCx<'_>, term: TermKey, below: String) -> String {
    if term == cx.ids().root() {
        return below;
    }
    match super::placement_runs::first_placement(cx, term)
        .map(|chain| super::constraints::render_chain(cx.ids(), &chain))
    {
        Some(placement) if !placement.is_empty() => {
            if below.is_empty() {
                placement
            } else {
                format!("{placement}/{below}")
            }
        }
        _ => below,
    }
}

/// The id of a terminal of a part's specification.
pub fn terminal_id<S: WireSource + ?Sized>(cx: &S, term: TermKey, pin: LocalPin) -> Result<String> {
    cx.terminal_id(term, pin)
}

/// A terminal as the flat model spells an end: `<part path>/<escaped terminal id>`.
pub fn render_terminal<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    end: &Pinned,
) -> Result<String> {
    let terms = terms_along(cx, root, &end.chain);
    let id = terminal_id(cx, *terms.last().expect("a part"), end.pin)?;
    let path = render_chain(cx, root, &end.chain);
    Ok(if path.is_empty() {
        escape(&id)
    } else {
        format!("{path}/{}", escape(&id))
    })
}

// ---------------------------------------------------------------------------------------------
// Exports

/// `Exports`: for each terminal of a part's specification that exports a terminal of a part below
/// it, the cells below the part that lead there and the terminal's pin. A terminal whose target
/// interface is not fixed (a pool, which a constraint chooses) has no entry: the term track has no
/// constraint choices to read, and no net carries such a terminal.
pub struct Exports;

impl Fact for Exports {
    type Key = TermKey;
    type Value = ExportMap;
    const NAME: &'static str = "Exports";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let bound = cx.get::<Bound>(term)?;
        let mut out = HashMap::new();
        let Some(bound) = bound_of(&bound) else {
            return Ok(out);
        };
        let ids = cx.ids();
        let mut by_name: HashMap<TermKey, HashMap<String, LocalCell>> = HashMap::new();
        for (pin, terminal) in bound.specification.terminals.iter().enumerate() {
            let Some(export) = &terminal.export else {
                continue;
            };
            // The cells below the part named by the selector: exact canonical segments.
            let wanted = export.instance.join("/");
            ensure!(
                !export.instance.is_empty()
                    && export
                        .instance
                        .iter()
                        .all(|p| !p.is_empty() && !p.contains('/')),
                "invalid relative component selector"
            );
            let mut chain = Vec::new();
            let mut at = term;
            let mut rest = wanted.as_str();
            let leaf_term = loop {
                let names = by_name.entry(at).or_insert_with(|| {
                    let paths = ids.paths(at);
                    (0..ids.block(at).cells.len())
                        .map(|i| (paths.render(LocalCell(i as u32)), LocalCell(i as u32)))
                        .collect()
                });
                if let Some(cell) = names.get(rest) {
                    chain.push(*cell);
                    break ids.child(at, *cell);
                }
                // Descend into the cell whose path is a prefix of the selector.
                let next = names
                    .iter()
                    .filter(|(name, _)| {
                        rest.len() > name.len()
                            && rest.starts_with(name.as_str())
                            && rest.as_bytes()[name.len()] == b'/'
                    })
                    .max_by_key(|(name, _)| name.len());
                let Some((name, cell)) = next else {
                    bail!(
                        "missing or ambiguous component reference {}/{wanted}",
                        ids.name(term)
                    );
                };
                rest = &rest[name.len() + 1..];
                chain.push(*cell);
                at = ids.child(at, *cell);
            };
            let child = cx.get::<Bound>(leaf_term)?;
            let child =
                bound_of(&child).context("export references a cell with no specification")?;
            let interface = child
                .specification
                .interfaces
                .get(&export.interface)
                .context("export references an unbound physical interface")?;
            let pools;
            let terminals = match &interface.binding {
                TerminalBinding::Fixed { terminals } => terminals,
                TerminalBinding::Pool { .. } => {
                    pools = cx.pool_terminals(leaf_term, &child.specification)?;
                    pools
                        .get(&export.interface)
                        .context("export references an unselected pool")?
                }
                TerminalBinding::Template { .. } => continue,
            };
            let id = terminals
                .get(export.bit)
                .context("export bit is outside declared interface")?;
            let target = child
                .specification
                .terminals
                .iter()
                .position(|t| &t.id == id)
                .context("export references a missing physical terminal")?;
            out.insert(pin as u32, (chain, LocalPin(target as u32)));
        }
        Ok(out)
    }
}

/// The terminal at the end of the export chain of `p`: itself when nothing is exported.
pub fn canonical<S: WireSource + ?Sized>(cx: &S, root: TermKey, p: &Pinned) -> Result<Pinned> {
    let mut at = p.clone();
    for _ in 0..256 {
        let part = cx.term_at(root, &at.chain);
        let exports = cx.exports(part)?;
        match exports.get(&at.pin.0) {
            Some((below, pin)) => {
                at.chain.extend(below.iter().copied());
                at.pin = *pin;
            }
            None => return Ok(at),
        }
    }
    bail!("cyclic physical export")
}

// ---------------------------------------------------------------------------------------------
// Cable and panel maps

/// The lane structure of a cable type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CableMapOf {
    /// One entry per terminal that continues: the pairs of terminals one logical connection joins.
    pub pairs: Vec<(LocalPin, LocalPin)>,
    /// The terminals of each end face, lane order: two ends of a lane cable, the common face and
    /// each branch of a harness.
    pub ends: Vec<Vec<LocalPin>>,
    pub harness: bool,
    /// `None` when the specification states no length; `Some(None)` is an explicitly unknown one.
    pub length: Option<Option<fabric_model::Length>>,
    pub partner: HashMap<u32, u32>,
}

impl CableMapOf {
    /// The terminal the cable continues into from `pin`, when it does.
    pub fn partner(&self, pin: LocalPin) -> Option<LocalPin> {
        self.partner.get(&pin.0).map(|p| LocalPin(*p))
    }
}

/// `CableMap`: the lane pairs, the end faces and the length fact of a cable type.
pub struct CableMap;

impl Fact for CableMap {
    type Key = TermKey;
    type Value = Option<Arc<CableMapOf>>;
    const NAME: &'static str = "CableMap";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&bound).filter(|b| b.specification.kind == ComponentKind::Cable)
        else {
            return Ok(None);
        };
        let name = cx.ids().name(term);
        let spec = &bound.specification;
        let pin = |id: &str| -> Result<LocalPin> {
            spec.terminals
                .iter()
                .position(|t| t.id == id)
                .map(|i| LocalPin(i as u32))
                .context("validated lane terminal")
        };
        let length = bound
            .facts
            .get("length")
            .map(|q| q.exact_length().map_err(anyhow::Error::msg))
            .transpose()?;
        let (pairs, ends, harness) = if crate::verilog_harness::is_harness(bound) {
            let catalog = cx.catalog()?;
            let shape = crate::verilog_harness::harness(&catalog, name, bound)?;
            let mut ends = vec![shape
                .common
                .terminals
                .iter()
                .map(|id| pin(id))
                .collect::<Result<Vec<_>>>()?];
            for branch in &shape.branches {
                ends.push(
                    branch
                        .lanes
                        .iter()
                        .map(|t| pin(&t.id))
                        .collect::<Result<Vec<_>>>()?,
                );
            }
            let mut pairs = Vec::new();
            for leg in &shape.legs {
                let branch = shape
                    .branches
                    .iter()
                    .find(|b| b.id == leg.to_terminal)
                    .context("a harness leg reaches an unknown branch")?;
                pairs.push((
                    pin(&shape.common.terminals[leg.from_pair])?,
                    pin(&branch.lanes[leg.to_pair].id)?,
                ));
            }
            (pairs, ends, true)
        } else {
            let ends: Vec<Vec<LocalPin>> = if spec.lane_groups.is_empty() {
                ensure!(
                    spec.terminals.len() == 2,
                    "multi-terminal cable {name} requires assembly lowering"
                );
                (0..2).map(|i| vec![LocalPin(i)]).collect()
            } else {
                ensure!(
                    spec.lane_groups.len() == 2
                        && spec.terminals.iter().all(|t| t.lane_group.is_some())
                        && spec.lane_groups[0].terminals.len() == spec.lane_groups[1].terminals.len(),
                    "unsupported lane group lowering at {name}; a lane cable has exactly two equal whole-face ends; a plug that populates some lanes of a face, or ends of different sizes, is a harness whose common end is the plug (RT-ARCH-1000)"
                );
                spec.lane_groups
                    .iter()
                    .map(|g| g.terminals.iter().map(|id| pin(id)).collect())
                    .collect::<Result<_>>()?
            };
            let lanes = ends[0].len();
            let mapping = crate::verilog_binary_cable_map::from_specification(name, spec)?;
            let mut pairs = Vec::with_capacity(lanes);
            for lane in 0..lanes {
                let to = match &mapping {
                    Some(m) => m
                        .lane_from(&m.connector_a, lane)
                        .map_err(anyhow::Error::msg)?,
                    None => lane,
                };
                let dst = ends[1].get(to).copied().with_context(|| {
                    format!("binary cable position map lane {to} out of bounds for {name}")
                })?;
                pairs.push((ends[0][lane], dst));
            }
            (pairs, ends, false)
        };
        let mut partner = HashMap::new();
        for (a, b) in &pairs {
            partner.insert(a.0, b.0);
            partner.insert(b.0, a.0);
        }
        Ok(Some(Arc::new(CableMapOf {
            pairs,
            ends,
            harness,
            length,
            partner,
        })))
    }
}

/// The wiring of a panel type: its front and back terminals and the bijection between their lanes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelMapOf {
    pub front: Vec<LocalPin>,
    pub back: Vec<LocalPin>,
    /// Front lane `i` continues into back lane `mapping[i]` (the specification's own map, not
    /// expanded per placement).
    pub mapping: Vec<u32>,
    across: HashMap<u32, u32>,
}

impl PanelMapOf {
    pub fn new(front: Vec<LocalPin>, back: Vec<LocalPin>, mapping: Vec<u32>) -> Self {
        let mut across = HashMap::with_capacity(2 * mapping.len());
        for (i, j) in mapping.iter().enumerate() {
            across.insert(front[i].0, back[*j as usize].0);
            across.insert(back[*j as usize].0, front[i].0);
        }
        Self {
            front,
            back,
            mapping,
            across,
        }
    }

    /// The terminal a lane entering at `pin` leaves by.
    pub fn across(&self, pin: LocalPin) -> Option<LocalPin> {
        self.across.get(&pin.0).map(|p| LocalPin(*p))
    }
}

/// `PanelMap`: the wiring of a panel type.
pub struct PanelMap;

impl Fact for PanelMap {
    type Key = TermKey;
    type Value = Option<Arc<PanelMapOf>>;
    const NAME: &'static str = "PanelMap";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&bound).filter(|b| b.specification.kind == ComponentKind::Panel)
        else {
            return Ok(None);
        };
        let panel =
            bound.specification.panel.as_ref().context(
                "physical panel requires explicit front/back terminals and passive wiring",
            )?;
        let pin = |id: &String| -> Result<LocalPin> {
            bound
                .specification
                .terminals
                .iter()
                .position(|t| &t.id == id)
                .map(|i| LocalPin(i as u32))
                .context("a panel side names a missing terminal")
        };
        let front = panel.front.iter().map(pin).collect::<Result<Vec<_>>>()?;
        let back = panel.back.iter().map(pin).collect::<Result<Vec<_>>>()?;
        let mapping = panel
            .mapping()?
            .into_iter()
            .map(|j| j as u32)
            .collect::<Vec<_>>();
        Ok(Some(Arc::new(PanelMapOf::new(front, back, mapping))))
    }
}

// ---------------------------------------------------------------------------------------------
// What is on a net

/// One canonical end on a net: the leaf terminal at the end of its export chain, the part kind of
/// the leaf, and the terminal a cable or a path names as the end (`outer`): the computer or switch
/// terminal that exports the leaf, else the leaf itself where a cable may end on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    pub leaf: Pinned,
    pub kind: ComponentKind,
    pub outer: Option<Pinned>,
}

/// Whether a computer or a switch holds the part at the end of `chain` (below some other part).
pub fn enclosed_by_device<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
) -> Result<bool> {
    let terms = terms_along(cx, root, chain);
    for term in &terms[1..terms.len() - 1] {
        if kind_of(cx, *term)?.is_some_and(|device_kind| device_kind.is_device()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The canonical ends among `all` (terminals found on one net): one per leaf, with the outer end.
pub fn attached<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    all: Vec<Pinned>,
) -> Result<Vec<Attached>> {
    let mut order: Vec<Pinned> = Vec::new();
    let mut by_leaf: HashMap<Pinned, Option<Pinned>> = HashMap::new();
    for end in all {
        let leaf = canonical(cx, root, &end)?;
        let part = cx.term_at(root, &end.chain);
        let device = kind_of(cx, part)?.is_some_and(|device_kind| device_kind.is_device());
        let slot = by_leaf.entry(leaf.clone()).or_insert_with(|| {
            order.push(leaf);
            None
        });
        if device {
            ensure!(slot.is_none(), "two devices export one physical terminal");
            *slot = Some(end);
        }
    }
    let mut out = Vec::with_capacity(order.len());
    for leaf in order {
        let device = by_leaf.remove(&leaf).expect("recorded");
        let part = cx.term_at(root, &leaf.chain);
        let kind = kind_of(cx, part)?.context("a terminal of a module with no specification")?;
        let outer = match device {
            Some(device) => Some(device),
            None if enclosed_by_device(cx, root, &leaf.chain)? => None,
            None if ends_a_cable(kind) || kind == ComponentKind::Panel => Some(leaf.clone()),
            None => None,
        };
        out.push(Attached { leaf, kind, outer });
    }
    Ok(out)
}

/// The nets a cable end sits on do not count service relations and internal links as ends.
pub fn is_end(kind: ComponentKind) -> bool {
    !matches!(
        kind,
        ComponentKind::ServiceLink | ComponentKind::InternalLink
    )
}

/// Every terminal behind one net (`offset` of the bundle `net`) of a term, as the chain of cells
/// below the term to the part and the terminal. Walks down through stubs (O(depth) per terminal);
/// nothing is copied up.
pub fn resolve_net_in<S: WireSource + ?Sized>(
    cx: &S,
    term: TermKey,
    net: LocalNet,
    offset: u64,
) -> Result<Vec<(Vec<LocalCell>, LocalPin)>> {
    resolve_net_with(
        term,
        net,
        offset,
        &|term, net, offset| Ok(cx.pins(term)?.ends_covering(net, offset)),
        &|term, cell| Ok(cx.child(term, cell)),
    )
}

/// Resolve one physical net against in-memory or indexed storage, visiting only
/// the child nets reached by the selected offset.
pub(crate) fn resolve_net_with(
    term: TermKey,
    net: LocalNet,
    offset: u64,
    ends: &impl Fn(TermKey, LocalNet, u64) -> Result<Vec<super::internal::NetEnd>>,
    child: &impl Fn(TermKey, LocalCell) -> Result<TermKey>,
) -> Result<Vec<(Vec<LocalCell>, LocalPin)>> {
    use super::internal::End;
    let mut out = Vec::new();
    for e in ends(term, net, offset)? {
        match e.end {
            End::Part { cell, pin } => {
                out.push((vec![cell], LocalPin(pin.0 + (offset - e.offset) as u32)))
            }
            End::Stub {
                cell,
                class,
                offset: child_offset,
            } => {
                for (mut chain, pin) in resolve_net_with(
                    child(term, cell)?,
                    class,
                    child_offset + (offset - e.offset),
                    ends,
                    child,
                )? {
                    chain.insert(0, cell);
                    out.push((chain, pin));
                }
            }
        }
    }
    Ok(out)
}

/// The net at `(net, offset)` of the term at `depth` along `chain`, climbed to the top of the
/// placement (the root, or the highest term the net is still a net of), then every terminal behind
/// it walked down: O(depth) up and the terminals of the net down; the bundle it belongs to is
/// never enumerated.
pub(super) fn climb_and_resolve<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
    depth: usize,
    net: LocalNet,
    offset: u64,
) -> Result<Vec<Attached>> {
    let terms = terms_along(cx, root, chain);
    let at = highest_net_in(cx, &terms, chain, depth, net, offset)?;
    resolve_at_net(cx, root, chain, &terms, at)
}

/// All physical terminal views before export canonicalization. Consumers
/// checking an operating mode must retain the limits of each wired boundary.
pub(super) fn climb_and_resolve_pins<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
    net: LocalNet,
    offset: u64,
) -> Result<Vec<(Vec<LocalCell>, LocalPin)>> {
    let terms = terms_along(cx, root, chain);
    let at = highest_net_in(cx, &terms, chain, chain.len(), net, offset)?;
    Ok(resolve_pins_at_net(cx, chain, &terms, at)?.collect())
}

type NetPoint = (usize, LocalNet, u64);

fn resolve_at_net<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
    terms: &[TermKey],
    (depth, net, offset): NetPoint,
) -> Result<Vec<Attached>> {
    let all = resolve_pins_at_net(cx, chain, terms, (depth, net, offset))?
        .map(|(chain, pin)| Pinned { chain, pin })
        .collect();
    attached(cx, root, all)
}

fn resolve_pins_at_net<'a, S: WireSource + ?Sized>(
    cx: &S,
    chain: &'a [LocalCell],
    terms: &[TermKey],
    (depth, net, offset): NetPoint,
) -> Result<impl Iterator<Item = (Vec<LocalCell>, LocalPin)> + 'a> {
    Ok(resolve_net_in(cx, terms[depth], net, offset)?
        .into_iter()
        .map(move |(below, pin)| {
            let mut absolute = chain[..depth].to_vec();
            absolute.extend(below);
            (absolute, pin)
        }))
}

fn highest_net_in<S: WireSource + ?Sized>(
    cx: &S,
    terms: &[TermKey],
    chain: &[LocalCell],
    mut depth: usize,
    mut net: LocalNet,
    mut offset: u64,
) -> Result<(usize, LocalNet, u64)> {
    while depth > 0 {
        let above = cx.pins(terms[depth - 1])?;
        match above.net_above(chain[depth - 1], net, offset) {
            Some((n, o)) => {
                depth -= 1;
                net = n;
                offset = o;
            }
            None => break,
        }
    }
    Ok((depth, net, offset))
}

/// Prove that a connected terminal's net has no exit from the given scope.
pub(super) fn terminal_net_closes_in<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
    pin: LocalPin,
) -> Result<bool> {
    let Some((depth, net, offset)) = highest_terminal_net_in(cx, root, chain, pin)? else {
        return Ok(false);
    };
    Ok(depth != 0 || !net_has_stub(&*cx.pins(root)?, net, offset))
}

/// The boundary wire a placed terminal reaches, if its net leaves this scope.
pub(super) fn terminal_net_export_in<S: WireSource + ?Sized>(
    source: &S,
    scope: TermKey,
    chain: &[LocalCell],
    pin: LocalPin,
) -> Result<Option<(LocalNet, u64)>> {
    let Some((0, net, offset)) = highest_terminal_net_in(source, scope, chain, pin)? else {
        return Ok(None);
    };
    Ok(net_has_stub(&*source.pins(scope)?, net, offset).then_some((net, offset)))
}

/// Highest net a relative terminal is attached to, within the given scope.
fn highest_terminal_net_in<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
    pin: LocalPin,
) -> Result<Option<(usize, LocalNet, u64)>> {
    let (&cell, owner) = chain
        .split_last()
        .context("a terminal has no owning cell")?;
    let terms = terms_along(cx, root, chain);
    let Some((net, offset)) = cx.pins(terms[owner.len()])?.net_of_pin(cell, pin) else {
        return Ok(None);
    };
    highest_net_in(cx, &terms, owner, owner.len(), net, offset).map(Some)
}

pub(crate) fn net_has_stub(pins: &PinsOf, net: LocalNet, offset: u64) -> bool {
    pins.stubs.iter().any(|stub| {
        stub.net == net && stub.net_offset <= offset && offset - stub.net_offset < stub.len
    })
}

/// Whether the named net at the end of `chain` is closed within the first term.
pub(super) fn named_net_closes_in<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
    net: LocalNet,
    offset: u64,
) -> Result<bool> {
    if root == cx.root() {
        return Ok(true);
    }
    Ok(named_net_export_in(cx, root, chain, net, offset)?.is_none())
}

/// The local wire point a named descendant net exposes at this scope, if any.
pub(super) fn named_net_export_in<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
    net: LocalNet,
    offset: u64,
) -> Result<Option<(LocalNet, u64)>> {
    let terms = terms_along(cx, root, chain);
    let (depth, net, offset) = highest_named_net_in(cx, &terms, chain, net, offset)?;
    Ok((depth == 0 && cx.named_net_has_exit(root, net, offset)?).then_some((net, offset)))
}

/// Resolve an authored net even if a descendant alias adds no endpoints.
pub(super) fn climb_and_resolve_named_net<S: WireSource + ?Sized>(
    source: &S,
    root: TermKey,
    chain: &[LocalCell],
    net: LocalNet,
    offset: u64,
) -> Result<Vec<Attached>> {
    let terms = terms_along(source, root, chain);
    let at = highest_named_net_in(source, &terms, chain, net, offset)?;
    resolve_at_net(source, root, chain, &terms, at)
}

fn highest_named_net_in<S: WireSource + ?Sized>(
    source: &S,
    terms: &[TermKey],
    chain: &[LocalCell],
    mut net: LocalNet,
    mut offset: u64,
) -> Result<NetPoint> {
    let mut depth = chain.len();
    while depth > 0 {
        let Some((above, position)) =
            source.named_net_above(terms[depth - 1], chain[depth - 1], net, offset)?
        else {
            break;
        };
        depth -= 1;
        net = above;
        offset = position;
    }
    Ok((depth, net, offset))
}

/// The net `end` sits on, climbed to the top of the placement and every terminal behind it walked
/// down. `None` when the terminal's net is attached to nothing.
pub fn net_ends<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    end: &Pinned,
) -> Result<Option<Vec<Attached>>> {
    Ok(located_net_ends(cx, root, end)?.map(|(_, ends)| ends))
}

fn located_net_ends<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    end: &Pinned,
) -> Result<Option<(NetPoint, Vec<Attached>)>> {
    located_net_ends_with(cx, root, end, None)
}

/// Whether `start` sits on a physical net that attaches directly to at least one cable.
pub(crate) fn terminal_has_attached_cable<S: WireSource + ?Sized>(
    cx: &S,
    start: &Pinned,
) -> Result<bool> {
    let root = cx.root();
    let here = canonical(cx, root, start)?;
    let Some((_, ends)) = located_net_ends(cx, root, start)? else {
        return Ok(false);
    };
    Ok(ends
        .iter()
        .any(|end| end.leaf != here && end.kind == ComponentKind::Cable))
}

fn located_net_ends_with<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    end: &Pinned,
    sections: Option<&mut NetSections>,
) -> Result<Option<(NetPoint, Vec<Attached>)>> {
    let terms = terms_along(cx, root, &end.chain);
    let depth = end.chain.len() - 1;
    let pins = cx.pins(terms[depth])?;
    let Some((net, offset)) = pins.net_of_pin(end.chain[depth], end.pin) else {
        return Ok(None);
    };
    let at = highest_net_in(cx, &terms, &end.chain, depth, net, offset)?;
    let (depth, net, offset) = at;
    let relative = sections.and_then(|sections| {
        sections.terminals(cx, terms[depth], &end.chain[..depth], net, offset)
    });
    let ends = match relative {
        Some(terminals) => attached(cx, root, terminals)?,
        None => resolve_at_net(cx, root, &end.chain, &terms, at)?,
    };
    Ok(Some((at, ends)))
}

/// An optional harness branch is dark only when every lane is unconnected
/// or has no physical mate on a net that closes within this scope.
pub(super) fn harness_branch_is_dark<S: WireSource + ?Sized>(
    source: &S,
    scope: TermKey,
    chain: &[LocalCell],
    pins: &[LocalPin],
) -> Result<bool> {
    for &pin in pins {
        let endpoint = Pinned {
            chain: chain.to_vec(),
            pin,
        };
        if let Some(((depth, net, offset), ends)) = located_net_ends(source, scope, &endpoint)? {
            if (depth == 0 && net_has_stub(&*source.pins(scope)?, net, offset))
                || ends
                    .iter()
                    .any(|end| end.leaf.chain != chain && end.kind != ComponentKind::ServiceLink)
            {
                return Ok(false);
            }
        }
    }
    Ok(!pins.is_empty())
}

/// Whether two placed terminals resolve to the same physical net.
pub(super) fn terminals_share_net<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    a: &Pinned,
    b: &Pinned,
) -> Result<bool> {
    let Some(net) = highest_terminal_net_in(cx, root, &a.chain, a.pin)? else {
        return Ok(false);
    };
    Ok(same_placed_net(cx, root, a, net, b))
}

/// The net that bit `bit` of port `port` of the term holding the last cell of `chain` is on,
/// climbed and walked down like [`net_ends`]: how a stub end of a cable cell finds its far end.
/// `None` when no stub of the term names that bit.
pub fn net_ends_from_stub<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
    port: &str,
    bit: u64,
) -> Result<Option<Vec<Attached>>> {
    let terms = terms_along(cx, root, chain);
    let depth = chain.len() - 1;
    let pins = cx.pins(terms[depth])?;
    let Some(stub) = pins
        .stubs
        .iter()
        .find(|s| s.port == port && s.offset <= bit && bit < s.offset + s.len)
    else {
        return Ok(None);
    };
    let (net, offset) = (stub.net, stub.net_offset + (bit - stub.offset));
    climb_and_resolve(cx, root, chain, depth, net, offset).map(Some)
}

/// [`net_ends_from_stub`] that also says whether the net still leaves `root` once climbed as far
/// as the placement goes: `Some((ends, true))` when a stub of `root` carries the net (its far end
/// is not all found below `root`), so a reader that needs the whole net climbs higher
/// (RT-ARCH-1021: the reach is decided where the net closes).
pub fn net_ends_from_stub_closed<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    chain: &[LocalCell],
    port: &str,
    bit: u64,
) -> Result<Option<(Vec<Attached>, bool)>> {
    let terms = terms_along(cx, root, chain);
    let depth = chain.len() - 1;
    let pins = cx.pins(terms[depth])?;
    let Some(stub) = pins
        .stubs
        .iter()
        .find(|s| s.port == port && s.offset <= bit && bit < s.offset + s.len)
    else {
        return Ok(None);
    };
    let (net, offset) = (stub.net, stub.net_offset + (bit - stub.offset));
    drop(pins);
    let (depth, net, offset) = highest_net_in(cx, &terms, chain, depth, net, offset)?;
    // The net reaches the top of what `root` holds when the climb stopped at depth 0: it still
    // leaves `root` when a port of `root` carries it.
    let exits = depth == 0
        && cx
            .pins(root)?
            .stubs
            .iter()
            .any(|s| s.net == net && s.net_offset <= offset && offset < s.net_offset + s.len);
    let all = resolve_net_in(cx, terms[depth], net, offset)?
        .into_iter()
        .map(|(below, pin)| {
            let mut chain = chain[..depth].to_vec();
            chain.extend(below);
            Pinned { chain, pin }
        })
        .collect();
    Ok(Some((attached(cx, root, all)?, exits)))
}

// ---------------------------------------------------------------------------------------------
// Segments

/// One end of a cable lane as the term that instantiates the cable sees it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SegmentEnd {
    /// The terminals of this term the net meets (cells below the term and the pin: a computer's
    /// port, a panel's lane), one canonical end each.
    pub terminals: Vec<Pinned>,
    /// The port bits of this term the net leaves it through: (port name, bit offset).
    pub exits: Vec<(String, u64)>,
}

/// How a [`SegmentEnd`] reads: the brief's `End`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndKind {
    /// One terminal of the term and no way out.
    Terminal,
    /// No terminal of the term; the end leaves through a port.
    Stub,
    /// A terminal of the term and a port: the far end is known only in the placement.
    Shared,
    /// Neither: the lane is not mated (a dark harness leg).
    Open,
}

impl SegmentEnd {
    pub fn kind(&self) -> EndKind {
        match (self.terminals.len(), self.exits.is_empty()) {
            (0, true) => EndKind::Open,
            (0, false) => EndKind::Stub,
            (_, true) => EndKind::Terminal,
            (_, false) => EndKind::Shared,
        }
    }
}

/// A cable cell of a term: its type (the lane pairs, the length), and per end face and lane the
/// end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub cell: LocalCell,
    pub cable: TermKey,
    /// Parallel to [`CableMapOf::ends`]: for each end face, each lane's end.
    pub ends: Vec<Vec<SegmentEnd>>,
}

/// A passive part of a term: its type (the wiring map between its faces).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crossing {
    pub cell: LocalCell,
    pub panel: TermKey,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SegmentsOf {
    pub cables: Vec<Segment>,
    pub crossings: Vec<Crossing>,
}

impl SegmentsOf {
    /// The cable lanes (terminal pairs) of the term, over its segments.
    pub fn lanes(&self, cx: &BuildCx<'_>) -> Result<u64> {
        let mut n = 0;
        for segment in &self.cables {
            if let Some(map) = &*cx.get::<CableMap>(segment.cable)? {
                n += map.pairs.len() as u64;
            }
        }
        Ok(n)
    }
}

/// The ends of the net of one terminal of a cell of `term`, seen from `term`.
fn local_end(
    cx: &BuildCx<'_>,
    term: TermKey,
    cell: LocalCell,
    pin: LocalPin,
) -> Result<SegmentEnd> {
    let (peers, exits) = local_end_parts(cx, term, cell, pin)?;
    // Keep the producer's exact diagnostic and the original order of its peers.
    if peers.iter().any(|end| end.outer.is_none()) {
        return Err(unported_end_error(cx, term, cell, pin, &peers)?);
    }
    Ok(SegmentEnd {
        terminals: peers.into_iter().filter_map(|peer| peer.outer).collect(),
        exits,
    })
}

/// The same term-local net ends and emitted port escapes for original and saved cable rows.
pub(super) fn local_end_parts<S: WireSource + ?Sized>(
    source: &S,
    term: TermKey,
    cell: LocalCell,
    pin: LocalPin,
) -> Result<(Vec<Attached>, Vec<(String, u64)>)> {
    let pins = source.pins(term)?;
    let Some((net, offset)) = pins.net_of_pin(cell, pin) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let all = resolve_net_in(source, term, net, offset)?
        .into_iter()
        .map(|(chain, pin)| Pinned { chain, pin })
        .collect();
    let mut peers = attached(source, term, all)?;
    // A lane has no incidence to itself, an internal link or service relation.
    peers.retain(|end| end.leaf.chain != [cell] && is_end(end.kind));
    let exits = pins
        .stubs
        .iter()
        .filter(|stub| {
            stub.net == net && stub.net_offset <= offset && offset < stub.net_offset + stub.len
        })
        .map(|stub| (stub.port.clone(), stub.offset + (offset - stub.net_offset)))
        .collect();
    Ok((peers, exits))
}

/// The error of a cable end whose net holds an end no device exports, in the flat lowering's
/// order and words: `peers` are the ends on the net of the lane other than the cable's own.
fn unported_end_error(
    cx: &BuildCx<'_>,
    term: TermKey,
    cell: LocalCell,
    pin: LocalPin,
    peers: &[Attached],
) -> Result<anyhow::Error> {
    let ids = cx.ids();
    let child = ids.child(term, cell);
    let cable = from_root(cx, term, ids.paths(term).render(cell));
    let harness = cx
        .get::<CableMap>(child)?
        .as_ref()
        .as_ref()
        .is_some_and(|map| map.harness);
    if let [only] = peers {
        let owner = from_root(cx, term, render_chain(cx, term, &only.leaf.chain));
        return Ok(anyhow::anyhow!(
            "{}",
            crate::verilog::no_external_port_message(&cable, &owner, harness)
        ));
    }
    let id = terminal_id(cx, child, pin)?;
    let subject = if harness {
        format!(
            "cable harness {cable}/{}",
            fabric_verilog::identity::escape(&id)
        )
    } else {
        format!("cable {cable}/{id}")
    };
    let mut message = crate::verilog::endpoint_count_message(
        &subject,
        if harness { "at most" } else { "exactly" },
        peers.len(),
    );
    if !harness {
        // Every end on the net, and the remedy when the shared port is a device's only port.
        let mut ends = Vec::new();
        let mut single = None;
        for peer in peers {
            let part = peer.outer.as_ref().unwrap_or(&peer.leaf);
            let ty = cx.term_at(term, &part.chain);
            let id = terminal_id(cx, ty, part.pin)?;
            let owner = from_root(cx, term, render_chain(cx, term, &part.chain));
            if peer.outer.is_some() {
                ends.push(format!("{owner}/{}", fabric_verilog::identity::escape(&id)));
                if single.is_none()
                    && kind_of(cx, ty)?.is_some_and(|device_kind| device_kind.is_device())
                {
                    let faces = cx.get::<super::routes::Faces>(ty)?;
                    if faces.iter().filter(|(_, face)| face.fabric_port).count() == 1 {
                        single = Some(owner);
                    }
                }
            } else {
                ends.push(format!("{owner}/{id}"));
            }
        }
        message += &crate::verilog::shared_port_suffix(&ends, single.as_deref());
    }
    Ok(anyhow::anyhow!("{message}"))
}

/// The segment of one cable cell of `term`. A cable end that meets more than one terminal, or a
/// lane that meets none and leaves by no port (a plain cable's end on nothing), is the flat
/// lowering's error, worded by the same function.
fn segment_of(cx: &BuildCx<'_>, term: TermKey, cell: LocalCell) -> Result<Segment> {
    let ids = cx.ids();
    let child = ids.child(term, cell);
    let path = from_root(cx, term, ids.paths(term).render(cell));
    let map = cx
        .get::<CableMap>(child)?
        .as_ref()
        .clone()
        .context("a cable type has lane maps")?;
    // A cable without a length fact is missing facts (the flat message).
    let length = map
        .length
        .ok_or_else(|| crate::verilog_constraints::missing_length(&path))?;
    if length.is_none() {
        let bound = cx.get::<Bound>(child)?;
        let bound = bound_of(&bound).context("a cable has a specification")?;
        crate::verilog_internal::authored_unknown_length_reason(&bound.specification)
            .with_context(|| format!("cable {path} length is unknown without a reason"))?;
    }
    let mut ends = Vec::with_capacity(map.ends.len());
    for face in &map.ends {
        let mut lanes = Vec::with_capacity(face.len());
        for pin in face {
            let end = local_end(cx, term, cell, *pin)?;
            let nothing = end.terminals.is_empty() && end.exits.is_empty() && !map.harness;
            if end.terminals.len() > 1 || nothing {
                let id = terminal_id(cx, child, *pin)?;
                bail!(
                    "{}",
                    if map.harness {
                        crate::verilog::endpoint_count_message(
                            &format!("cable harness {path}/{}", escape(&id)),
                            "at most",
                            end.terminals.len(),
                        )
                    } else {
                        crate::verilog::endpoint_count_message(
                            &format!("cable {path}/{id}"),
                            "exactly",
                            end.terminals.len(),
                        )
                    }
                );
            }
            lanes.push(end);
        }
        ends.push(lanes);
    }
    Ok(Segment {
        cell,
        cable: child,
        ends,
    })
}

/// `Segments`: the cables and passive parts of one term.
pub struct Segments;

impl Fact for Segments {
    type Key = TermKey;
    type Value = SegmentsOf;
    const NAME: &'static str = "Segments";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<SegmentsOf> {
        let ids = cx.ids();
        let mut out = SegmentsOf::default();
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(term, cell);
            match kind_of(cx, child)? {
                Some(ComponentKind::Cable) => out.cables.push(segment_of(cx, term, cell)?),
                Some(ComponentKind::Panel) => out.crossings.push(Crossing { cell, panel: child }),
                _ => {}
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------
// The boundary of a rack

/// `RackBoundary`: the derived-boundary check of a rack type (`verilog_rack_boundary`): every port
/// bit of the rack reaches, inside it, exactly one terminal of a specified part or one other port
/// bit. A rack declares no terminals, so the nets and `Pins` of its type are all there is to read;
/// a type that is no rack has nothing to check.
pub struct RackBoundary;

impl Fact for RackBoundary {
    type Key = TermKey;
    type Value = ();
    const NAME: &'static str = "RackBoundary";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<()> {
        use crate::verilog_rack_boundary::{check, Reach};
        if kind_of(cx, term)? != Some(ComponentKind::Rack) {
            return Ok(());
        }
        let ids = cx.ids();
        let name = ids.name(term);
        let nets = &cx.design().nets.types[name];
        let module = &cx.design().modules[name];
        // The net of every port bit that is on one (a constant is on none), and the port bits on
        // each net.
        let mut net_of: Vec<Vec<Option<(u32, u64)>>> = Vec::with_capacity(module.ports.len());
        let mut on_net: HashMap<(u32, u64), Vec<(usize, u64)>> = HashMap::new();
        for (port_index, (_, port)) in module.ports.iter().enumerate() {
            let width = port.bits.len() as u64;
            let mut bits = vec![None; width as usize];
            for (position, len, class, class_offset) in nets.port_range(port_index as u32, 0, width)
            {
                for k in 0..len {
                    bits[(position + k) as usize] = Some((class, class_offset + k));
                    on_net
                        .entry((class, class_offset + k))
                        .or_default()
                        .push((port_index, position + k));
                }
            }
            net_of.push(bits);
        }
        let reached = cx.get::<super::reach::Reach>(term)?;
        let names: Vec<&String> = module.ports.keys().collect();
        let original = module.original_name(name);
        let mut resolved: HashMap<(u32, u64), Vec<(ComponentKind, String)>> = HashMap::new();
        for (port_index, bits) in net_of.iter().enumerate() {
            for (bit, at) in bits.iter().enumerate() {
                let mut reach = Reach::default();
                if let Some(at) = at {
                    reach.ports = on_net[at]
                        .iter()
                        .filter(|(p, b)| (*p, *b) != (port_index, bit as u64))
                        .map(|(p, b)| format!("{}[{b}]", names[*p]))
                        .collect();
                    // What the net reaches inside the rack, counted from the runs of `Reach`
                    // (`build::reach`); the things are named only when the count is wrong.
                    let (leaves, cables) =
                        super::reach::counts_at(cx, &reached, at.0 as usize, at.1)?;
                    let things = if leaves + reach.ports.len() > 0 {
                        leaves + reach.ports.len()
                    } else {
                        cables
                    };
                    if things == 1 {
                        continue;
                    }
                    if !resolved.contains_key(at) {
                        let all = resolve_net_in(cx, term, LocalNet(at.0), at.1)?
                            .into_iter()
                            .map(|(chain, pin)| Pinned { chain, pin })
                            .collect();
                        let mut ends = Vec::new();
                        for end in attached(cx, term, all)? {
                            ends.push((end.kind, render_terminal(cx, term, &end.leaf)?));
                        }
                        resolved.insert(*at, ends);
                    }
                    for (kind, name) in &resolved[at] {
                        reach.add(*kind, name.clone());
                    }
                }
                check(original, names[port_index], bit as u64, &reach)?;
            }
        }
        Ok(())
    }
}

/// Recompute every segment end of `term` from its nets and compare it with `value`: the first
/// difference is an error naming the design, the term, the cell and the end.
pub fn check_segments(
    design: &str,
    cx: &BuildCx<'_>,
    term: TermKey,
    value: &SegmentsOf,
) -> Result<()> {
    let ids = cx.ids();
    for segment in &value.cables {
        let cell = ids.paths(term).render(segment.cell);
        let fresh = segment_of(cx, term, segment.cell)
            .with_context(|| format!("{design}: term {} cell {cell}", ids.name(term)))?;
        for (face, (a, b)) in segment.ends.iter().zip(&fresh.ends).enumerate() {
            ensure!(
                a.len() == b.len(),
                "{design}: term {} cell {cell} end {face}: {} lanes against {}",
                ids.name(term),
                a.len(),
                b.len()
            );
            for (lane, (have, want)) in a.iter().zip(b).enumerate() {
                ensure!(
                    have == want,
                    "{design}: term {} cell {cell} end {face} lane {lane}: the segment end {have:?} is not the end its nets give, {want:?}",
                    ids.name(term)
                );
            }
        }
        ensure!(
            segment.ends.len() == fresh.ends.len(),
            "{design}: term {} cell {cell}: {} ends against {}",
            ids.name(term),
            segment.ends.len(),
            fresh.ends.len()
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The composition law

/// One step of a lane path: the placement of the part (cells from the root) and the terminals
/// the lane enters and leaves it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A cable segment.
    Segment {
        cable: Vec<LocalCell>,
        from: LocalPin,
        to: LocalPin,
    },
    /// A passive part: the lane crosses by the map of its wiring.
    Crossing {
        panel: Vec<LocalCell>,
        from: LocalPin,
        to: LocalPin,
    },
}

/// The composition of segments from one end of a lane to the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanePath {
    pub start: Pinned,
    pub end: Pinned,
    pub steps: Vec<Step>,
}

impl LanePath {
    /// The cable placements on the path, in order (the flat `segment_cable_ids`, as cell chains).
    pub fn cables(&self) -> impl Iterator<Item = &Vec<LocalCell>> {
        self.steps.iter().filter_map(|s| match s {
            Step::Segment { cable, .. } => Some(cable),
            Step::Crossing { .. } => None,
        })
    }
}

pub(super) const MAX_STEPS: usize = 4096;

/// The lane that leaves the terminal `start` (a device's port, or any other end a cable names):
/// from the terminal to the segment on its net, across the segment, through a crossing by its
/// map, and on, until a terminal that is no panel. `None` when no cable ends on `start` or the
/// lane is not mated at some end (a dark harness leg); an error when the wiring is not a path (a
/// net with two ends, a passive path that dangles). In O(depth) per step and the size of the nets
/// it crosses, never by listing a bundle.
pub fn lane_path<S: WireSource + ?Sized>(cx: &S, start: &Pinned) -> Result<Option<LanePath>> {
    lane_path_from(cx, cx.root(), start)
}

/// Follow a lane within the given block, using pins and cell chains relative to it.
pub(crate) fn lane_path_from<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    start: &Pinned,
) -> Result<Option<LanePath>> {
    Ok(walk_lane(cx, root, start, None, None)?.map(|(lane, _)| lane))
}

/// Read a root lane and, when the visited nets and part maps prove it, the
/// same physical lane from its far device port. An unanswered reverse check
/// does not change the forward walk or its errors.
fn reversible_lane<S: WireSource + ?Sized>(
    cx: &S,
    start: &Pinned,
    sections: Option<&mut NetSections>,
) -> Result<Option<(LanePath, bool)>> {
    walk_lane(cx, cx.root(), start, Some(LaneHead::Device), sections)
}

#[derive(Clone, Copy)]
enum LaneHead {
    Device,
    Panel,
}

/// Prove the same two-way wiring with a panel face as the starting boundary.
fn reversible_panel_lane<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    start: &Pinned,
    sections: Option<&mut NetSections>,
) -> Result<Option<(LanePath, bool)>> {
    walk_lane(cx, root, start, Some(LaneHead::Panel), sections)
}

fn walk_lane<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    start: &Pinned,
    head: Option<LaneHead>,
    mut sections: Option<&mut NetSections>,
) -> Result<Option<(LanePath, bool)>> {
    let mut reciprocal = head.is_some();
    let mut steps: Vec<Step> = Vec::new();
    let mut at = start.clone();
    loop {
        ensure!(steps.len() < MAX_STEPS, "loop in passive cable path");
        let first = steps.is_empty();
        let here = canonical(cx, root, &at)?;
        let Some((net, ends)) = located_net_ends_with(cx, root, &at, sections.as_deref_mut())?
        else {
            ensure!(
                first,
                "dangling passive cable path at {}; connect the mapped panel face",
                render_terminal(cx, root, &at)?
            );
            return Ok(None);
        };
        let others: Vec<&Attached> = ends
            .iter()
            .filter(|e| e.leaf != here && is_end(e.kind))
            .collect();
        let cable = match others.as_slice() {
            [] if first => return Ok(None),
            [] => bail!(
                "dangling passive cable path at {}; connect the mapped panel face",
                render_terminal(cx, root, &at)?
            ),
            [one] if one.kind == ComponentKind::Cable => *one,
            [_] if first => return Ok(None),
            [other] => bail!(
                "passive cable path at {} meets {}, not a cable",
                render_terminal(cx, root, &at)?,
                render_terminal(cx, root, &other.leaf)?
            ),
            many => bail!(
                "{} ends on the net of {}",
                many.len(),
                render_terminal(cx, root, &at)?
            ),
        };
        if reciprocal {
            reciprocal = two_lane_ends(&ends, &here, &cable.leaf)
                && ends.iter().any(|end| {
                    end.leaf == here
                        && end.outer.as_ref() == Some(&at)
                        && if first && matches!(head, Some(LaneHead::Device)) {
                            end.kind.is_device()
                        } else {
                            end.kind == ComponentKind::Panel
                        }
                })
                && same_placed_net(cx, root, &at, net, &cable.leaf);
        }
        let cable_terms = terms_along(cx, root, &cable.leaf.chain);
        let cable_type = *cable_terms.last().expect("a cable");
        let Some(to) = cx.cable_partner(cable_type, cable.leaf.pin)? else {
            ensure!(first, "passive path ends on an unmated cable lane");
            return Ok(None);
        };
        steps.push(Step::Segment {
            cable: cable.leaf.chain.clone(),
            from: cable.leaf.pin,
            to,
        });
        let far = Pinned {
            chain: cable.leaf.chain.clone(),
            pin: to,
        };
        let Some((net, ends)) = located_net_ends_with(cx, root, &far, sections.as_deref_mut())?
        else {
            ensure!(first, "dangling passive cable path");
            return Ok(None);
        };
        let others: Vec<&Attached> = ends
            .iter()
            .filter(|e| e.leaf.chain != cable.leaf.chain && is_end(e.kind))
            .collect();
        let peer = match others.as_slice() {
            [] if first => return Ok(None),
            [] => bail!(
                "dangling passive cable path at {}; connect the mapped panel face",
                render_terminal(cx, root, &far)?
            ),
            [one] => *one,
            many => bail!(
                "cable {} requires exactly one physical endpoint, got {}",
                render_chain(cx, root, &cable.leaf.chain),
                many.len()
            ),
        };
        let outer = peer.outer.clone().with_context(|| {
            crate::verilog::no_external_port_message(
                &render_chain(cx, root, &cable.leaf.chain),
                &render_chain(cx, root, &peer.leaf.chain),
                false,
            )
        })?;
        if reciprocal {
            reciprocal = two_lane_ends(&ends, &far, &peer.leaf)
                && same_placed_net(cx, root, &far, net, &outer)
                && cx
                    .cable_partner(cable_type, to)
                    .is_ok_and(|pin| pin == Some(cable.leaf.pin));
        }
        if peer.kind != ComponentKind::Panel {
            reciprocal &= peer.kind.is_device();
            return Ok(Some((
                LanePath {
                    start: start.clone(),
                    end: outer,
                    steps,
                },
                reciprocal,
            )));
        }
        let panel_type = cx.term_at(root, &outer.chain);
        let across = cx.panel_across(panel_type, outer.pin)?.with_context(|| {
            format!(
                "{} is no lane of its panel",
                render_terminal(cx, root, &outer).unwrap_or_default()
            )
        })?;
        if reciprocal {
            reciprocal = cx
                .panel_across(panel_type, across)
                .is_ok_and(|pin| pin == Some(outer.pin));
        }
        steps.push(Step::Crossing {
            panel: outer.chain.clone(),
            from: outer.pin,
            to: across,
        });
        at = Pinned {
            chain: outer.chain,
            pin: across,
        };
    }
}

/// A successful forward walk can filter out two terminals of its own cable
/// from the far net. The reverse would see both as distinct cable ends.
fn two_lane_ends(ends: &[Attached], a: &Pinned, b: &Pinned) -> bool {
    let mut ends = ends.iter().filter(|end| is_end(end.kind));
    match (ends.next(), ends.next(), ends.next()) {
        (Some(x), Some(y), None) => {
            (&x.leaf == a && &y.leaf == b) || (&x.leaf == b && &y.leaf == a)
        }
        _ => false,
    }
}

/// Resolve the reverse terminal's upward location as well as its membership.
/// An alias at a different ancestor is not the same physical net.
fn same_placed_net<S: WireSource + ?Sized>(
    cx: &S,
    root: TermKey,
    from: &Pinned,
    net: NetPoint,
    to: &Pinned,
) -> bool {
    highest_terminal_net_in(cx, root, &to.chain, to.pin)
        .is_ok_and(|place| place == Some(net) && from.chain[..net.0] == to.chain[..net.0])
}

/// The cell whose name is the longest proper prefix of `rest` followed by a '/' (the length of the
/// name, and the cell). A name is unique, so the prefixes cut at each '/' are looked up longest
/// first; a name that is a string prefix of `rest` without a '/' after it (`a/b` against
/// `a/bc/x`) is no match, as the scan this replaced required (`rest[name.len()] == b'/'`).
fn longest_cell_prefix<'n, V>(names: &'n HashMap<String, V>, rest: &str) -> Option<(usize, &'n V)> {
    rest.rmatch_indices('/')
        .find_map(|(end, _)| names.get(&rest[..end]).map(|cell| (end, cell)))
}

/// Finds the placement of an absolute path without listing placements: at each term the cell
/// whose canonical spelling is the longest prefix of the rest of the path. The names of a term's
/// cells are kept after the first use.
pub struct Locator<'a, 'b> {
    cx: &'a BuildCx<'b>,
    names: Vec<std::sync::OnceLock<HashMap<String, LocalCell>>>,
}

impl<'a, 'b> Locator<'a, 'b> {
    pub fn new(cx: &'a BuildCx<'b>) -> Self {
        Self {
            cx,
            names: cx
                .ids()
                .keys()
                .map(|_| std::sync::OnceLock::new())
                .collect(),
        }
    }

    fn names_of(&self, term: TermKey) -> &HashMap<String, LocalCell> {
        self.names[term.0 as usize].get_or_init(|| {
            let ids = self.cx.ids();
            let paths = ids.paths(term);
            (0..ids.block(term).cells.len())
                .map(|i| (paths.render(LocalCell(i as u32)), LocalCell(i as u32)))
                .collect()
        })
    }

    /// The cells from the root to the part at `path`.
    pub fn locate(&self, path: &str) -> Result<Vec<LocalCell>> {
        let ids = self.cx.ids();
        let mut at = ids.root();
        let mut rest = path;
        let mut chain = Vec::new();
        while !rest.is_empty() {
            let names = self.names_of(at);
            let cell = match names.get(rest) {
                Some(cell) => {
                    rest = "";
                    *cell
                }
                None => {
                    // The cell whose name is the longest proper prefix of `rest` that ends at a
                    // '/': the prefixes are looked up longest first (a name is unique), not found
                    // by a scan of every cell name of the term.
                    let (len, cell) = longest_cell_prefix(names, rest)
                        .with_context(|| format!("{path} names no placement (at {rest})"))?;
                    rest = &rest[len + 1..];
                    *cell
                }
            };
            chain.push(cell);
            at = ids.child(at, cell);
        }
        Ok(chain)
    }

    /// The terminal of the part at `part` that `tail` (an escaped terminal id) names.
    pub fn terminal(&self, part: &[LocalCell], tail: &str) -> Result<Pinned> {
        terminal_from(self.cx, self.cx.ids().root(), part, tail)
    }
}

/// Escaped terminal names resolve to the same specification pin at every placement of a term.
struct TerminalPins;

impl Fact for TerminalPins {
    type Key = TermKey;
    type Value = HashMap<String, LocalPin>;
    const NAME: &'static str = "TerminalPins";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let bound = cx.get::<Bound>(term)?;
        let bound = bound_of(&bound).context("a terminal of a module with no specification")?;
        let mut pins = HashMap::with_capacity(bound.specification.terminals.len());
        for (i, terminal) in bound.specification.terminals.iter().enumerate() {
            pins.entry(escape(&terminal.id))
                .or_insert(LocalPin(i as u32));
        }
        Ok(pins)
    }
}

/// Locate a specified terminal along a cell chain relative to `root`.
pub(crate) fn terminal_from(
    cx: &BuildCx<'_>,
    root: TermKey,
    part: &[LocalCell],
    tail: &str,
) -> Result<Pinned> {
    let term = part.iter().fold(root, |term, &cell| cx.child(term, cell));
    let pins = cx.get::<TerminalPins>(term)?;
    let pin = *pins
        .get(tail)
        .with_context(|| format!("no terminal {tail}"))?;
    Ok(Pinned {
        chain: part.to_vec(),
        pin,
    })
}

/// Every placement of every cell below the root, by absolute path: the instance list of the
/// design, for tests and the oracle only (the term track never builds it).
pub fn placements_by_path(cx: &BuildCx<'_>) -> BTreeMap<String, Vec<LocalCell>> {
    fn go(
        cx: &BuildCx<'_>,
        term: TermKey,
        prefix: &str,
        chain: &mut Vec<LocalCell>,
        out: &mut BTreeMap<String, Vec<LocalCell>>,
    ) {
        let ids = cx.ids();
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let rendered = ids.paths(term).render(cell);
            let path = if prefix.is_empty() {
                rendered
            } else {
                format!("{prefix}/{rendered}")
            };
            chain.push(cell);
            out.insert(path.clone(), chain.clone());
            go(cx, ids.child(term, cell), &path, chain, out);
            chain.pop();
        }
    }
    let mut out = BTreeMap::new();
    go(cx, cx.ids().root(), "", &mut Vec::new(), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lookup by prefixes equals the scan of every name it replaced, on names that are string
    /// prefixes of each other with and without a separator after them.
    #[test]
    fn locating_by_prefix_equals_scanning_every_name() {
        let names: HashMap<String, usize> = [
            "a", "a/b", "a/b/c", "ab", "a/bc", "x[0]", "x[0]/y", "x", "", "p q", "p q/r",
        ]
        .iter()
        .enumerate()
        .map(|(i, n)| ((*n).to_owned(), i))
        .collect();
        let scan = |rest: &str| {
            names
                .iter()
                .filter(|(name, _)| {
                    rest.len() > name.len()
                        && rest.starts_with(name.as_str())
                        && rest.as_bytes()[name.len()] == b'/'
                })
                .max_by_key(|(name, _)| name.len())
                .map(|(name, cell)| (name.len(), cell))
        };
        for rest in [
            "a/bc/x", "a/b/c/d", "a/b", "a/b/", "a/bcd", "ab/c", "a/bc", "a/bc/", "x[0]/y/z",
            "x[0]y/z", "x/y", "/q", "p q/r/s", "p qr/s", "zzz", "a", "", "a//b", "a/b//c",
        ] {
            assert_eq!(longest_cell_prefix(&names, rest), scan(rest), "{rest:?}");
        }
        // `a/b` is no prefix of `a/bc/x` (a `c` follows it); the longest match is the cell `a/bc`.
        assert_eq!(
            longest_cell_prefix(&names, "a/bc/x").map(|(n, _)| n),
            Some(4)
        );
    }

    /// A tiny deterministic permutation (a Fisher-Yates shuffle over an LCG).
    fn permutation(n: usize, seed: u64) -> Vec<u32> {
        let mut p: Vec<u32> = (0..n as u32).collect();
        let mut state = seed;
        for i in (1..n).rev() {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            p.swap(i, (state >> 33) as usize % (i + 1));
        }
        p
    }

    fn panel(mapping: Vec<u32>) -> PanelMapOf {
        let n = mapping.len() as u32;
        PanelMapOf::new(
            (0..n).map(LocalPin).collect(),
            (n..2 * n).map(LocalPin).collect(),
            mapping,
        )
    }

    /// Crossing by a map and back by its inverse is the identity, on every lane.
    #[test]
    fn a_crossing_and_its_inverse_is_the_identity() {
        for seed in 1..20 {
            let n = 7 + seed as usize * 3;
            let map = panel(permutation(n, seed));
            for lane in 0..n as u32 {
                let there = map.across(LocalPin(lane)).unwrap();
                assert!(there.0 >= n as u32, "front crosses to back");
                assert_eq!(map.across(there), Some(LocalPin(lane)));
            }
        }
    }

    /// Two panels in a row compose as the permutation `g . f`: lane `i` enters the first by its
    /// front, leaves by its back, enters the second by its front and leaves by its back.
    #[test]
    fn composing_two_shuffles_is_the_shuffle_of_the_composed_permutation() {
        for seed in 1..20 {
            let n = 16 + seed as usize;
            let (f, g) = (permutation(n, seed), permutation(n, seed + 100));
            let (first, second) = (panel(f.clone()), panel(g.clone()));
            let composed: Vec<u32> = (0..n).map(|i| g[f[i] as usize]).collect();
            let both = panel(composed.clone());
            for i in 0..n as u32 {
                let mid = first.across(LocalPin(i)).unwrap().0 - n as u32;
                let out = second.across(LocalPin(mid)).unwrap().0 - n as u32;
                assert_eq!(out, composed[i as usize]);
                assert_eq!(both.across(LocalPin(i)).unwrap().0 - n as u32, out);
            }
        }
    }

    #[test]
    fn a_segment_end_reads_by_what_it_meets() {
        let end = |t: usize, x: usize| SegmentEnd {
            terminals: (0..t)
                .map(|i| Pinned {
                    chain: vec![LocalCell(i as u32)],
                    pin: LocalPin(0),
                })
                .collect(),
            exits: (0..x).map(|i| ("p".to_owned(), i as u64)).collect(),
        };
        assert_eq!(end(0, 0).kind(), EndKind::Open);
        assert_eq!(end(0, 1).kind(), EndKind::Stub);
        assert_eq!(end(1, 0).kind(), EndKind::Terminal);
        assert_eq!(end(1, 1).kind(), EndKind::Shared);
    }

    #[test]
    fn cable_map_rejects_unequal_or_single_lane_group_without_panicking() {
        use fabric_verilog::{
            block_tree::BlockTree,
            elaborate::{BlockDesign, Module, ModuleDeclaration},
            net_classes::NetClasses,
            specification::SpecificationRegistry,
        };
        use serde_json::json;

        let source = json!({
            "title": "Bad lane-group cable fixture",
            "reference": "https://example.invalid/bad_cab",
            "revision": "1"
        });
        let mode = json!({
            "id": "eth50",
            "protocol": "ethernet",
            "rate_bps": {"literal": 50_000_000_000u64},
            "lanes": {"literal": 1}
        });
        let connectors = json!([
            {
                "id": "Hdr4",
                "kind": "electrical",
                "positions": 12,
                "active_pairs": [
                    {"tx_position": 0, "rx_position": 4},
                    {"tx_position": 1, "rx_position": 5},
                    {"tx_position": 2, "rx_position": 6},
                    {"tx_position": 3, "rx_position": 7}
                ],
                "contacts": (0..12).map(|p| {
                    let f = if p < 4 {
                        format!("tx{p}")
                    } else if p < 8 {
                        format!("rx{}", p - 4)
                    } else {
                        "ground".to_owned()
                    };
                    json!({"position": p, "function": f})
                }).collect::<Vec<_>>()
            },
            {
                "id": "Hdr1",
                "kind": "electrical",
                "positions": 3,
                "active_pairs": [{"tx_position": 0, "rx_position": 1}],
                "contacts": [
                    {"position": 0, "function": "tx0"},
                    {"position": 1, "function": "rx0"},
                    {"position": 2, "function": "ground"}
                ]
            }
        ]);

        let cases = [
            (
                "single_group",
                json!({
                    "id": "fx.bad_cab.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": source,
                    "modes": [mode],
                    "cable": {"medium": "copper", "positions": {"literal": 4}},
                    "interfaces": {
                        "a": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["a0", "a1", "a2", "a3"]}},
                        "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b0"]}}
                    },
                    "terminals": [
                        {"id": "a0", "logical_index": 0, "connector": "Hdr4", "modes": ["eth50"], "lane_group": "a"},
                        {"id": "a1", "logical_index": 1, "connector": "Hdr4", "modes": ["eth50"], "lane_group": "a"},
                        {"id": "a2", "logical_index": 2, "connector": "Hdr4", "modes": ["eth50"], "lane_group": "a"},
                        {"id": "a3", "logical_index": 3, "connector": "Hdr4", "modes": ["eth50"], "lane_group": "a"},
                        {"id": "b0", "logical_index": 4, "connector": "Hdr1", "modes": ["eth50"]}
                    ],
                    "lane_groups": [{"id": "a", "terminals": ["a0", "a1", "a2", "a3"]}]
                }),
                json!({"a": [2, 3, 4, 5], "b": [6]}),
                json!({
                    "a": {"direction": "inout", "bits": [2, 3, 4, 5]},
                    "b": {"direction": "inout", "bits": [6]}
                }),
            ),
            (
                "unequal_4_1",
                json!({
                    "id": "fx.bad_cab.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": source,
                    "modes": [mode],
                    "cable": {"medium": "copper", "positions": {"literal": 4}},
                    "interfaces": {
                        "a": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["a0", "a1", "a2", "a3"]}},
                        "b": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["b0"]}}
                    },
                    "terminals": [
                        {"id": "a0", "logical_index": 0, "connector": "Hdr4", "modes": ["eth50"], "lane_group": "a"},
                        {"id": "a1", "logical_index": 1, "connector": "Hdr4", "modes": ["eth50"], "lane_group": "a"},
                        {"id": "a2", "logical_index": 2, "connector": "Hdr4", "modes": ["eth50"], "lane_group": "a"},
                        {"id": "a3", "logical_index": 3, "connector": "Hdr4", "modes": ["eth50"], "lane_group": "a"},
                        {"id": "b0", "logical_index": 4, "connector": "Hdr1", "modes": ["eth50"], "lane_group": "b"}
                    ],
                    "lane_groups": [
                        {"id": "a", "terminals": ["a0", "a1", "a2", "a3"]},
                        {"id": "b", "terminals": ["b0"]}
                    ]
                }),
                json!({"a": [2, 3, 4, 5], "b": [6]}),
                json!({
                    "a": {"direction": "inout", "bits": [2, 3, 4, 5]},
                    "b": {"direction": "inout", "bits": [6]}
                }),
            ),
            (
                "three_groups",
                json!({
                    "id": "fx.bad_cab.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": source,
                    "modes": [mode],
                    "cable": {"medium": "copper", "positions": {"literal": 1}},
                    "interfaces": {
                        "a": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["a0"]}},
                        "b": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["b0"]}},
                        "c": {"direction": "inout", "granularity": "lane", "binding": {"kind": "fixed", "terminals": ["c0"]}}
                    },
                    "terminals": [
                        {"id": "a0", "logical_index": 0, "connector": "Hdr1", "modes": ["eth50"], "lane_group": "a"},
                        {"id": "b0", "logical_index": 1, "connector": "Hdr1", "modes": ["eth50"], "lane_group": "b"},
                        {"id": "c0", "logical_index": 2, "connector": "Hdr1", "modes": ["eth50"], "lane_group": "c"}
                    ],
                    "lane_groups": [
                        {"id": "a", "terminals": ["a0"]},
                        {"id": "b", "terminals": ["b0"]},
                        {"id": "c", "terminals": ["c0"]}
                    ]
                }),
                json!({"a": [2], "b": [3], "c": [4]}),
                json!({
                    "a": {"direction": "inout", "bits": [2]},
                    "b": {"direction": "inout", "bits": [3]},
                    "c": {"direction": "inout", "bits": [4]}
                }),
            ),
        ];

        for (label, cab_spec, connections, ports) in cases {
            let registry = SpecificationRegistry::from_json(
                &json!({
                    "format": "computwin.specifications.v1",
                    "connectors": connectors,
                    "components": [cab_spec]
                })
                .to_string(),
            )
            .unwrap();
            let modules: BTreeMap<String, Module> = serde_json::from_value(json!({
                "top": {
                    "cells": {
                        "c0": {
                            "type": "cab",
                            "attributes": {"rt_spec": "fx.bad_cab.v1", "src": "design.v:2"},
                            "connections": connections
                        }
                    }
                },
                "cab": {
                    "attributes": {"blackbox": 1, "rt_spec": "fx.bad_cab.v1"},
                    "ports": ports
                }
            }))
            .unwrap();
            let declarations: BTreeMap<String, ModuleDeclaration> = serde_json::from_value(json!({
                "top": {
                    "name": "top",
                    "blackbox": false,
                    "source": "design.v:1",
                    "parameters": [],
                    "cells": [{"name": "c0", "source": "design.v:2", "scopes": []}]
                },
                "cab": {
                    "name": "cab",
                    "blackbox": true,
                    "source": "design.v:1",
                    "parameters": [],
                    "cells": []
                }
            }))
            .unwrap();
            let tree = BlockTree::build("top", &modules, &declarations, 1024, 32).unwrap();
            let nets = NetClasses::build("top", &modules).unwrap();
            let blocks = BlockDesign {
                top: "top".into(),
                modules,
                declarations,
                tree,
                nets,
                terms: None,
                evidence: fabric_verilog::elaborate::Evidence {
                    profile: fabric_verilog::elaborate::PROFILE.into(),
                    tool_version: fabric_verilog::elaborate::NATIVE_TOOL_VERSION.into(),
                    inputs: vec![],
                    parameters: BTreeMap::new(),
                },
            };
            let cx = BuildCx::new(&blocks, &registry).unwrap();
            let cab_term = cx.ids().child(cx.ids().root(), LocalCell(0));
            let err = cx
                .get::<CableMap>(cab_term)
                .expect_err("invalid lane-group cable must return Err without panicking");
            let msg = format!("{err:#}");
            assert!(
                msg.contains("unsupported lane group lowering"),
                "{label}: unexpected error: {msg}"
            );
            assert!(
                msg.contains("two equal whole-face ends"),
                "{label}: unexpected error: {msg}"
            );
        }
    }
}
