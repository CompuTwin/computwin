//! The latency bound of a reachability domain (RT-ARCH-818).
//!
//! The bound is the hop bound's shortest-path fold with a weight on every edge, over the same
//! lowering of the fabric (`verilog_hops`). Each edge of that graph is one of:
//!
//! * a strand of a physical link (`EdgeKind::Cable`): the whole link between two terminals, which
//!   may cross panels. Its weight is the propagation delay of each of its cables (the cable
//!   specification's `propagation_delay` times the cable's own length, rounded up to the
//!   picosecond per cable), the `internal_latency` of each passive part it crosses, and the
//!   `optic_latency` of the mode at each end when that is stated. The walk is the engine's one
//!   route validation, the same that the optical loss budget reads.
//! * one of the two internal edges of a forwarding device (`EdgeKind::Forwarding`): half of the
//!   `forwarding_latency` of the mode of the port the edge touches, so crossing from a port of
//!   one mode to a port of another costs the mean of the two figures, and from and to the same
//!   mode costs the figure itself. Weights are kept in half-picoseconds so the halves are exact.
//! * a link between internal parts of a modelled device (`EdgeKind::InternalLink`): it states no
//!   latency, so it is an unstated figure wherever it lies.
//!
//! Three states: over the bound (the stated figures alone, with every unstated one counted as
//! zero, put a pair over it: a lower bound over the bound is over the bound), unknown (not over,
//! and an unstated figure lies in the part of the fabric the domain's terminals reach), and within
//! the bound (every figure there is stated and every pair is within). Unknown is never a pass and
//! never a failure.
//!
//! Terminal pairs are grouped by the sequence of specifications along their lowest-latency path
//! (their path class). Among equal latencies a pair's path is the one a Dijkstra search from its
//! lower-numbered terminal settles first, which depends on the graph alone.
use crate::{
    physical_routes::ValidatedPhysicalRouteStep,
    verilog::BoundComponents,
    verilog_constraints::{ConfiguredCable, ConstraintRejection},
    verilog_hops::{latency_assessed, latency_cap, spread_cap, Bound, EdgeKind, HopGraph},
    verilog_optical::{end_of, EndKey, UNBOUND, UNSELECTED_MODE},
};
use anyhow::{bail, ensure, Context, Result};
use fabric_analysis::reachability::TerminalGraph;
use fabric_analysis::weighted_paths::{
    exact_weighted_terminal_diameter, hop_layered_extremes, weighted_paths,
    WeightedTerminalPathBound, UNREACHABLE,
};
use fabric_model::{
    latency::{
        ceil_ps, LatencyBounds, LatencyClass, LatencyContribution, LatencyDomain, LatencyState,
        LatencyStep, LatencyStepKind, LatencyUnstated, PairGroup, Spread, SpreadDifference,
        HALVES_PER_PS,
    },
    nvlink_projection::NvlinkProjectionContext,
    optical::ConstraintMode,
};
use fabric_verilog::constraints::{ConstraintObligation, ConstraintProperty as P, ConstraintSet};
use fabric_verilog::specification::{ComponentSpecification, Quantity, Scalar};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// What the check reads besides the lowered graph.
pub(crate) struct LatencyInputs<'a> {
    pub components: &'a BoundComponents,
    pub configurations: &'a BTreeMap<String, ConfiguredCable>,
    pub mode: ConstraintMode,
}

/// Nanometers in a meter.
const NM_PER_M: u128 = 1_000_000_000;

/// How a specification states a latency figure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stated {
    /// The field is absent.
    Absent,
    /// An explicit unknown.
    Unknown,
    Literal(u64),
}

fn stated(quantity: &Option<Quantity>) -> Stated {
    match quantity.as_ref().map(|q| &q.value) {
        None => Stated::Absent,
        Some(Scalar::Literal { literal }) => Stated::Literal(*literal),
        Some(_) => Stated::Unknown,
    }
}

/// One stated contribution of a figure.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Part {
    /// Where along the figure: 0 is the first end's optic, `1 + i` its step `i`, the last is the
    /// second end's optic.
    pub(crate) pos: usize,
    pub(crate) component: String,
    pub(crate) term: &'static str,
    pub(crate) half_ps: u64,
}

/// One unstated contribution of a figure.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Gap {
    pub(crate) component: String,
    pub(crate) term: &'static str,
}

/// What an edge weighs and why.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Figure {
    /// The stated parts' sum in half-picoseconds (the lower bound of the edge).
    pub(crate) lower: u64,
    pub(crate) parts: Vec<Part>,
    pub(crate) gaps: Vec<Gap>,
    /// The cables and passive parts of a link, source to destination.
    pub(crate) steps: Vec<LatencyStep>,
}

/// A figure as a test sees it (the figure oracle of the term track, RT-ARCH-814 step 4b.5c).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FigureView {
    pub lower: u64,
    /// `(position, component, term, half-picoseconds)`.
    pub parts: Vec<(usize, String, String, u64)>,
    /// `(component, term)`.
    pub gaps: Vec<(String, String)>,
    pub steps: Vec<LatencyStep>,
}

impl From<&Figure> for FigureView {
    fn from(figure: &Figure) -> Self {
        Self {
            lower: figure.lower,
            parts: figure
                .parts
                .iter()
                .map(|p| (p.pos, p.component.clone(), p.term.to_owned(), p.half_ps))
                .collect(),
            gaps: figure
                .gaps
                .iter()
                .map(|g| (g.component.clone(), g.term.to_owned()))
                .collect(),
            steps: figure.steps.clone(),
        }
    }
}

/// The figures one latency assessment built: per connection ordinal its link figure (`None` when
/// no route covered it), and per forwarding port its figure.
#[derive(Debug, Clone, Default)]
pub struct FigureReport {
    pub connections: Vec<Option<FigureView>>,
    pub forwarding: BTreeMap<String, FigureView>,
    /// The latency bounds the assessment returned (RT-ARCH-814 step 4b.6-1e: what the term
    /// track's latency fold is compared with); none when the assessment was rejected.
    pub latency: Option<LatencyBounds>,
}

thread_local! {
    static PROBE: std::cell::RefCell<Option<Vec<FigureReport>>> = const { std::cell::RefCell::new(None) };
}

/// Run `f` and collect the figures of every latency assessment it makes on this thread (a test
/// hook: the flat figures the term track's are compared with).
pub fn with_figure_probe<T>(f: impl FnOnce() -> T) -> (T, Vec<FigureReport>) {
    let before = PROBE.with(|cell| cell.replace(Some(Vec::new())));
    let out = f();
    let reports = PROBE.with(|cell| cell.replace(before)).unwrap_or_default();
    (out, reports)
}

/// One part of a link as the signature of its figure sees it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SigStep {
    pub(crate) cable: bool,
    pub(crate) specification: String,
    pub(crate) length_nm: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum FigureKey {
    Link {
        from: (String, String),
        to: (String, String),
        steps: Vec<SigStep>,
    },
    Forwarding {
        specification: String,
        mode: String,
    },
    /// A fixed gap: a link no route covers, a link inside a device.
    Gap(&'static str),
}

/// The figures of one lowering: one per distinct link signature, per forwarding port mode.
struct Figures {
    list: Vec<Arc<Figure>>,
    intern: HashMap<FigureKey, u32>,
    /// Per link (connection ordinal), its figure; `u32::MAX` while no route covered it.
    connection: Vec<u32>,
    /// Per graph edge.
    edge: Vec<u32>,
    /// Edges whose figure has an unstated part.
    gap_edges: Vec<u32>,
    /// Per graph edge: whether its figure has an unstated part.
    unstated: Vec<bool>,
}

/// Instance names along one link, for the contributions of the paths that are reported.
type Instances = BTreeMap<usize, Vec<String>>;

fn spec_of<'a>(components: &'a BoundComponents, owner: &str) -> Option<&'a ComponentSpecification> {
    components.get(owner).map(|bound| &bound.specification)
}

/// The device a vertex path belongs to: everything before the last `/`.
fn owner_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(owner, _)| owner)
}

impl Figures {
    fn intern(&mut self, key: FigureKey, make: impl FnOnce() -> Figure) -> u32 {
        if let Some(id) = self.intern.get(&key) {
            return *id;
        }
        let id = u32::try_from(self.list.len()).expect("figure count fits u32");
        self.list.push(Arc::new(make()));
        self.intern.insert(key, id);
        id
    }
}

/// The figure of a forwarding edge at `port`: half of the forwarding latency of the mode of the
/// port's terminal.
fn forwarding_figure(
    inputs: &LatencyInputs<'_>,
    port: &str,
    attached_mode: Option<&str>,
) -> (FigureKey, Figure) {
    let mut end = end_of(inputs.components, inputs.configurations, &[], port);
    if end.mode == UNSELECTED_MODE {
        end.mode = attached_mode.unwrap_or(UNSELECTED_MODE);
    }
    forwarding_figure_of(spec_of(inputs.components, owner_of(port)), &end)
}

/// The forwarding figure of the device `specification` at a port whose end is `end` (the term
/// track states a port by its type and terminal, not by a path).
pub(crate) fn forwarding_figure_of(
    specification: Option<&ComponentSpecification>,
    end: &EndKey<'_>,
) -> (FigureKey, Figure) {
    let key = FigureKey::Forwarding {
        specification: end.specification.to_owned(),
        mode: end.mode.to_owned(),
    };
    let gap = |component: String| Figure {
        gaps: vec![Gap {
            component,
            term: "forwarding_latency",
        }],
        ..Default::default()
    };
    let Some(specification) = specification else {
        return (key, gap(UNBOUND.to_owned()));
    };
    if end.mode == UNSELECTED_MODE {
        return (
            key,
            gap(format!("{} (mode not selected)", end.specification)),
        );
    }
    let mode = specification.modes.iter().find(|mode| mode.id == end.mode);
    let component = format!("{} mode {}", end.specification, end.mode);
    match mode.map(|mode| stated(&mode.forwarding_latency)) {
        Some(Stated::Literal(value)) => (
            key,
            Figure {
                lower: value,
                parts: vec![Part {
                    pos: 0,
                    component: end.specification.to_owned(),
                    term: "forwarding_latency",
                    half_ps: value,
                }],
                ..Default::default()
            },
        ),
        _ => (key, gap(component)),
    }
}

/// The optic an end adds, when its mode states one.
fn optic(
    specifications: &HashMap<&str, &ComponentSpecification>,
    end: &EndKey<'_>,
    pos: usize,
    figure: &mut Figure,
) -> Result<()> {
    let Some(specification) = specifications.get(end.specification) else {
        return Ok(());
    };
    if end.mode == UNSELECTED_MODE {
        // The mode cannot be told: if any of the device's modes states an optic latency, the
        // figure is unstated; if none does, there is none to add.
        if specification
            .modes
            .iter()
            .any(|mode| mode.optic_latency.is_some())
        {
            figure.gaps.push(Gap {
                component: format!("{} (mode not selected)", end.specification),
                term: "optic_latency",
            });
        }
        return Ok(());
    }
    let Some(mode) = specification.modes.iter().find(|mode| mode.id == end.mode) else {
        return Ok(());
    };
    match stated(&mode.optic_latency) {
        // An optic that states none adds nothing beyond the device's forwarding latency.
        Stated::Absent => {}
        Stated::Unknown => figure.gaps.push(Gap {
            component: format!("{} mode {}", end.specification, end.mode),
            term: "optic_latency",
        }),
        Stated::Literal(value) => {
            let half_ps = value
                .checked_mul(HALVES_PER_PS)
                .context("optic latency overflows")?;
            figure.lower = figure
                .lower
                .checked_add(half_ps)
                .context("link latency overflows")?;
            figure.parts.push(Part {
                pos,
                component: end.specification.to_owned(),
                term: "optic_latency",
                half_ps,
            });
        }
    }
    Ok(())
}

/// A cable's propagation delay in half-picoseconds: its length times the stock's delay per meter,
/// rounded up to the picosecond.
fn propagation_half_ps(length_nm: u64, ps_per_m: u64) -> Result<u64> {
    let product = u128::from(length_nm) * u128::from(ps_per_m);
    let ps = u64::try_from(product.div_ceil(NM_PER_M)).context("cable latency overflows")?;
    ps.checked_mul(HALVES_PER_PS)
        .context("cable latency overflows")
}

pub(crate) fn link_figure(
    specifications: &HashMap<&str, &ComponentSpecification>,
    from: &(String, String),
    to: &(String, String),
    steps: &[SigStep],
) -> Result<Figure> {
    let mut figure = Figure::default();
    let end = |side: &(String, String)| -> (String, String) { side.clone() };
    let (from, to) = (end(from), end(to));
    optic(
        specifications,
        &EndKey {
            specification: &from.0,
            mode: &from.1,
        },
        0,
        &mut figure,
    )?;
    for (index, step) in steps.iter().enumerate() {
        let specification = specifications.get(step.specification.as_str());
        let pos = index + 1;
        figure.steps.push(LatencyStep {
            kind: if step.cable {
                LatencyStepKind::Cable
            } else {
                LatencyStepKind::Panel
            },
            specification: step.specification.clone(),
        });
        let mut add = |term: &'static str, half_ps: u64| -> Result<()> {
            figure.lower = figure
                .lower
                .checked_add(half_ps)
                .context("link latency overflows")?;
            figure.parts.push(Part {
                pos,
                component: step.specification.clone(),
                term,
                half_ps,
            });
            Ok(())
        };
        let mut gaps = Vec::new();
        if step.cable {
            let delay = specification
                .and_then(|specification| specification.cable.as_ref())
                .map(|cable| stated(&cable.propagation_delay));
            if step.length_nm.is_none() {
                gaps.push("length");
            }
            match (delay, step.length_nm) {
                (Some(Stated::Literal(ps_per_m)), Some(nm)) => {
                    add("propagation_delay", propagation_half_ps(nm, ps_per_m)?)?
                }
                (Some(Stated::Literal(_)), None) => {}
                _ => gaps.push("propagation_delay"),
            }
        } else {
            let latency = specification
                .and_then(|specification| specification.panel.as_ref())
                .map(|panel| stated(&panel.internal_latency));
            match latency {
                Some(Stated::Literal(value)) => add(
                    "internal_latency",
                    value
                        .checked_mul(HALVES_PER_PS)
                        .context("panel latency overflows")?,
                )?,
                _ => gaps.push("internal_latency"),
            }
        }
        for term in gaps {
            figure.gaps.push(Gap {
                component: step.specification.clone(),
                term,
            });
        }
    }
    optic(
        specifications,
        &EndKey {
            specification: &to.0,
            mode: &to.1,
        },
        steps.len() + 1,
        &mut figure,
    )?;
    Ok(figure)
}

/// The instance names (cable, panel) along each link a path crosses, from one more walk of the
/// routes. Only the links that are asked for are kept.
fn instances_of(
    projection: &NvlinkProjectionContext<'_>,
    inputs: &LatencyInputs<'_>,
    needed: &BTreeSet<usize>,
) -> Result<Instances> {
    let fabric = projection.fabric();
    let cable_ids = cable_ids(fabric);
    let mut instances = Instances::new();
    walk(projection, &mut |ordinal, _, view| {
        if !needed.contains(&ordinal) {
            return Ok(());
        }
        let mut names = Vec::new();
        for step in view.steps() {
            names.push(match step {
                ValidatedPhysicalRouteStep::Cable(segment) => cable_ids
                    .get(segment.mate_key)
                    .map_or_else(|| segment.mate_key.to_owned(), |id| (*id).to_owned()),
                ValidatedPhysicalRouteStep::PanelCross { panel_id, .. } => panel_id.to_owned(),
            });
        }
        instances.insert(ordinal, names);
        Ok(())
    })?;
    let _ = inputs;
    Ok(instances)
}

fn cable_ids(fabric: &fabric_model::FabricDef) -> HashMap<&str, &str> {
    fabric
        .connectors
        .iter()
        .filter_map(|c| Some((c.mate_key.as_deref()?, c.authored_cable_id.as_deref()?)))
        .collect()
}

/// The one validation of the physical routes, shown to `visit`.
fn walk(
    projection: &NvlinkProjectionContext<'_>,
    visit: &mut impl FnMut(
        usize,
        &fabric_model::ConnectionDef,
        crate::physical_routes::ValidatedPhysicalRouteView<'_>,
    ) -> Result<()>,
) -> Result<()> {
    match crate::physical_routes::validate_physical_routes_with_projection_visiting(
        projection, visit,
    ) {
        Ok(_) => Ok(()),
        Err(crate::physical_routes::PhysicalRouteValidationError::Route(error)) => {
            Err(anyhow::Error::new(error)
                .context("a latency bound needs consistent physical routes"))
        }
        Err(crate::physical_routes::PhysicalRouteValidationError::Visitor(error)) => Err(error),
    }
}

impl Figures {
    fn build(
        graph: &HopGraph,
        projection: &NvlinkProjectionContext<'_>,
        inputs: &LatencyInputs<'_>,
        domain_terminals: &[Vec<u32>],
    ) -> Result<Self> {
        let fabric = projection.fabric();
        let specifications: HashMap<&str, &ComponentSpecification> = inputs
            .components
            .values()
            .map(|bound| (bound.specification.id.as_str(), &bound.specification))
            .collect();
        let cable_ids = cable_ids(fabric);
        let mut figures = Self {
            list: Vec::new(),
            intern: HashMap::new(),
            connection: vec![u32::MAX; fabric.connections.len()],
            edge: Vec::with_capacity(graph.edges.len()),
            gap_edges: Vec::new(),
            unstated: Vec::with_capacity(graph.edges.len()),
        };
        let mut attached_modes = HashMap::<u32, String>::new();
        walk(projection, &mut |ordinal, connection, view| {
            let mut cables = Vec::new();
            let mut steps = Vec::new();
            for step in view.steps() {
                match step {
                    ValidatedPhysicalRouteStep::Cable(segment) => {
                        let id = cable_ids.get(segment.mate_key).copied();
                        cables.extend(id);
                        steps.push(SigStep {
                            cable: true,
                            specification: id
                                .and_then(|id| spec_of(inputs.components, id))
                                .map_or(UNBOUND, |specification| specification.id.as_str())
                                .to_owned(),
                            length_nm: segment.length.map(|length| length.nm()),
                        });
                    }
                    ValidatedPhysicalRouteStep::PanelCross { panel_id, .. } => {
                        steps.push(SigStep {
                            cable: false,
                            specification: spec_of(inputs.components, panel_id)
                                .map_or(UNBOUND, |specification| specification.id.as_str())
                                .to_owned(),
                            length_nm: None,
                        });
                    }
                }
            }
            let mut end = |port: &str| -> (String, String) {
                let EndKey {
                    specification,
                    mode,
                } = end_of(inputs.components, inputs.configurations, &cables, port);
                if spec_of(inputs.components, owner_of(port))
                    .is_some_and(|specification| specification.kind.forwards_network())
                    && end_of(inputs.components, inputs.configurations, &[], port).mode
                        == UNSELECTED_MODE
                {
                    if let Some(vertex) = graph.vertex_by_path(port) {
                        let selected = attached_modes
                            .entry(vertex)
                            .or_insert_with(|| mode.to_owned());
                        if selected != mode {
                            // A single spoke cannot assert a particular mode if its
                            // incident routes disagree or one is unproved.
                            *selected = UNSELECTED_MODE.to_owned();
                        }
                    }
                }
                (specification.to_owned(), mode.to_owned())
            };
            let (from, to) = (end(&connection.src_path), end(&connection.dst_path));
            let key = FigureKey::Link {
                from: from.clone(),
                to: to.clone(),
                steps: steps.clone(),
            };
            if let Some(id) = figures.intern.get(&key) {
                figures.connection[ordinal] = *id;
                return Ok(());
            }
            let figure = link_figure(&specifications, &from, &to, &steps)?;
            figures.connection[ordinal] = figures.intern(key, || figure);
            Ok(())
        })?;
        let unrouted = figures.intern(FigureKey::Gap("unrouted link"), || Figure {
            gaps: vec![Gap {
                component: "<link with no validated route>".to_owned(),
                term: "propagation_delay",
            }],
            ..Default::default()
        });
        let internal = figures.intern(FigureKey::Gap("internal link"), || Figure {
            gaps: vec![Gap {
                component: "<link inside a modelled device>".to_owned(),
                term: "internal_latency",
            }],
            steps: vec![LatencyStep {
                kind: LatencyStepKind::InternalLink,
                specification: "<link inside a modelled device>".to_owned(),
            }],
            ..Default::default()
        });
        let assessed_terminals: BTreeSet<u32> =
            domain_terminals.iter().flatten().copied().collect();
        for (index, (kind, (a, _))) in graph.kinds.iter().zip(&graph.edges).enumerate() {
            let mut dormant = false;
            let figure = match kind {
                EdgeKind::Cable(ordinal) => {
                    let figure = figures.connection[*ordinal as usize];
                    if figure == u32::MAX {
                        unrouted
                    } else {
                        figure
                    }
                }
                EdgeKind::Forwarding => {
                    let (key, figure) = forwarding_figure(
                        inputs,
                        graph.path(*a),
                        attached_modes.get(a).map(String::as_str),
                    );
                    // An unselected, unwired spoke outside the assessed terminal
                    // sets is a dead end. It cannot affect a terminal-to-terminal
                    // path, although the port itself still has an unknown figure.
                    if let FigureKey::Forwarding {
                        specification,
                        mode,
                    } = &key
                    {
                        dormant = mode == UNSELECTED_MODE
                            && specification != UNBOUND
                            && !attached_modes.contains_key(a)
                            && !assessed_terminals.contains(a)
                            && graph.edges_of(*a).take(2).count() == 1;
                    }
                    figures.intern(key, || figure)
                }
                EdgeKind::InternalLink => internal,
            };
            let has_gap = !dormant && !figures.list[figure as usize].gaps.is_empty();
            if has_gap {
                figures.gap_edges.push(index as u32);
            }
            figures.unstated.push(has_gap);
            figures.edge.push(figure);
        }
        Ok(figures)
    }

    fn unstated_edges(&self) -> Vec<bool> {
        self.unstated.clone()
    }

    fn lower_bounds(&self) -> Vec<u64> {
        self.edge
            .iter()
            .map(|figure| self.list[*figure as usize].lower)
            .collect()
    }
}

/// One path class while the pairs are tallied.
#[derive(Debug, PartialEq)]
struct ClassDraft {
    pairs: u64,
    worst_half_ps: u64,
    /// The path of the worst pair, oriented as the class's steps read.
    worst_path: Vec<u32>,
}

/// What a spread's figure is before it is set against a bound.
#[derive(Debug, PartialEq)]
enum SpreadFigure {
    Exact,
    /// A figure on a path it reads is unstated.
    Unknown,
    NotAssessed(String),
}

#[derive(Debug, PartialEq)]
struct SpreadDraft {
    figure: SpreadFigure,
    worst_half_ps: u64,
    /// The path spread's pair, or the pair spread's pair with the largest fastest path.
    slow: Option<(u32, u32)>,
    /// The pair spread's pair with the smallest fastest path.
    fast: Option<(u32, u32)>,
    crossings: Option<u32>,
    slow_path: Vec<u32>,
    fast_path: Vec<u32>,
    /// Whether `slow_path` is the slowest of the minimum-hop paths (a slowest parallel edge at
    /// each step) rather than a fastest path.
    slowest: bool,
    groups: Vec<PairGroup>,
    unstated: Vec<LatencyUnstated>,
}

impl SpreadDraft {
    fn exact() -> Self {
        Self {
            figure: SpreadFigure::Exact,
            worst_half_ps: 0,
            slow: None,
            fast: None,
            crossings: None,
            slow_path: Vec::new(),
            fast_path: Vec::new(),
            slowest: false,
            groups: Vec::new(),
            unstated: Vec::new(),
        }
    }

    fn not_assessed(reason: String) -> Self {
        Self {
            figure: SpreadFigure::NotAssessed(reason),
            ..Self::exact()
        }
    }
}

struct DomainDraft<'a> {
    bound: &'a Bound,
    cap: Option<u64>,
    path_cap: Option<u64>,
    pair_cap: Option<u64>,
    terminals: u64,
    worst_half_ps: u64,
    furthest: (u32, u32),
    classes: BTreeMap<Vec<LatencyStep>, ClassDraft>,
    unstated: Vec<LatencyUnstated>,
    path_spread: SpreadDraft,
    pair_spread: SpreadDraft,
}

/// The lowest-weight edge between two adjacent vertices of a path, or the highest-weight one
/// when `slowest` (the slowest of the minimum-hop paths takes the slowest of parallel edges).
fn edge_between(graph: &HopGraph, from: u32, to: u32, slowest: bool) -> u32 {
    let between = graph
        .edges_of(from)
        .filter(|(neighbor, _, _)| *neighbor == to);
    if slowest {
        between
            .max_by_key(|(_, edge, weight)| (*weight, std::cmp::Reverse(*edge)))
            .map(|(_, edge, _)| edge)
    } else {
        between
            .min_by_key(|(_, _, weight)| *weight)
            .map(|(_, edge, _)| edge)
    }
    .expect("consecutive vertices of a path share an edge")
}

/// What a path is described against when the graph is not the whole lowered fabric: the
/// specification of each vertex's device and the two ends of each connection (RT-ARCH-814 step
/// 4b.6-1f, the ancestor subgraph of a reported path).
pub(crate) struct Local {
    pub ends: Vec<String>,
    pub by_name: HashMap<String, u32>,
}

struct Describe<'a> {
    graph: &'a HopGraph,
    figures: &'a Figures,
    inputs: Option<&'a LatencyInputs<'a>>,
    fabric: Option<&'a fabric_model::FabricDef>,
    local: Option<&'a Local>,
}

impl<'a> Describe<'a> {
    fn flat(
        graph: &'a HopGraph,
        figures: &'a Figures,
        inputs: &'a LatencyInputs<'a>,
        fabric: &'a fabric_model::FabricDef,
    ) -> Self {
        Self {
            graph,
            figures,
            inputs: Some(inputs),
            fabric: Some(fabric),
            local: None,
        }
    }

    fn vertex_by_path(&self, path: &str) -> Option<u32> {
        match self.local {
            Some(local) => local.by_name.get(path).copied(),
            None => self.graph.vertex_by_path(path),
        }
    }

    fn end_specification(&self, vertex: u32) -> String {
        if let Some(local) = self.local {
            return local.ends[vertex as usize].clone();
        }
        let inputs = self.inputs.expect("a flat description has its inputs");
        spec_of(inputs.components, owner_of(self.graph.path(vertex)))
            .map_or(UNBOUND, |specification| specification.id.as_str())
            .to_owned()
    }

    fn connection_names(&self, edge: usize, ordinal: u32) -> (&str, &str) {
        if self.local.is_some() {
            let (src, dst) = self.graph.edges[edge];
            return (self.graph.path(src), self.graph.path(dst));
        }
        let fabric = self.fabric.expect("a flat description has its fabric");
        let connection = &fabric.connections[ordinal as usize];
        (&connection.src_path, &connection.dst_path)
    }

    /// The specifications along a path, ends included.
    fn steps(&self, path: &[u32]) -> Vec<LatencyStep> {
        self.steps_with(path, false)
    }

    fn steps_with(&self, path: &[u32], slowest: bool) -> Vec<LatencyStep> {
        let end = |vertex: u32| LatencyStep {
            kind: LatencyStepKind::End,
            specification: self.end_specification(vertex),
        };
        let mut steps = vec![end(path[0])];
        for pair in path.windows(2) {
            let edge = edge_between(self.graph, pair[0], pair[1], slowest) as usize;
            let entering = self.graph.edges[edge].0 == pair[0];
            let figure = &self.figures.list[self.figures.edge[edge] as usize];
            match self.graph.kinds[edge] {
                EdgeKind::Cable(_) => {
                    if entering {
                        steps.extend(figure.steps.iter().cloned());
                    } else {
                        steps.extend(figure.steps.iter().rev().cloned());
                    }
                }
                // The pair of edges of a device is one crossing: it counts entering the hub.
                EdgeKind::Forwarding => {
                    if entering {
                        steps.push(LatencyStep {
                            kind: LatencyStepKind::Device,
                            specification: self.end_specification(pair[0]),
                        });
                    }
                }
                EdgeKind::InternalLink => steps.extend(figure.steps.iter().cloned()),
            }
        }
        steps.push(end(*path.last().expect("a path has a vertex")));
        steps
    }

    /// Each component's contribution along a path, in order. The two internal edges of a
    /// forwarding device are one contribution.
    fn contributions(&self, instances: &Instances, path: &[u32]) -> Vec<LatencyContribution> {
        self.contributions_with(instances, path, false)
    }

    fn contributions_with(
        &self,
        instances: &Instances,
        path: &[u32],
        slowest: bool,
    ) -> Vec<LatencyContribution> {
        let mut out: Vec<LatencyContribution> = Vec::new();
        let mut device: Option<(String, String, u64)> = None;
        fn flush(device: &mut Option<(String, String, u64)>, out: &mut Vec<LatencyContribution>) {
            if let Some((component, instance, half)) = device.take() {
                out.push(contribution(
                    component,
                    instance,
                    "forwarding_latency",
                    half,
                ));
            }
        }
        for pair in path.windows(2) {
            let edge = edge_between(self.graph, pair[0], pair[1], slowest) as usize;
            let entering = self.graph.edges[edge].0 == pair[0];
            let figure = &self.figures.list[self.figures.edge[edge] as usize];
            match self.graph.kinds[edge] {
                EdgeKind::Cable(ordinal) => {
                    flush(&mut device, &mut out);
                    let (src, dst) = self.connection_names(edge, ordinal);
                    let names = instances.get(&(ordinal as usize));
                    let last = figure.steps.len() + 1;
                    let mut parts: Vec<&Part> = figure.parts.iter().collect();
                    parts.sort_by_key(|part| if entering { part.pos } else { last - part.pos });
                    for part in parts {
                        let instance = if part.pos == 0 {
                            owner_of(src).to_owned()
                        } else if part.pos == last {
                            owner_of(dst).to_owned()
                        } else {
                            names
                                .and_then(|names| names.get(part.pos - 1))
                                .cloned()
                                .unwrap_or_else(|| format!("{src} -> {dst}"))
                        };
                        out.push(contribution(
                            part.component.clone(),
                            instance,
                            part.term,
                            part.half_ps,
                        ));
                    }
                }
                EdgeKind::Forwarding => {
                    let port = self.graph.edges[edge].0;
                    let owner = owner_of(self.graph.path(port)).to_owned();
                    let half: u64 = figure.parts.iter().map(|part| part.half_ps).sum();
                    match &mut device {
                        Some((_, instance, total)) if *instance == owner => *total += half,
                        _ => {
                            flush(&mut device, &mut out);
                            device = Some((self.end_specification(port), owner, half));
                        }
                    }
                }
                EdgeKind::InternalLink => flush(&mut device, &mut out),
            }
        }
        flush(&mut device, &mut out);
        out
    }
}

fn contribution(
    component: String,
    instance: String,
    term: &str,
    half_ps: u64,
) -> LatencyContribution {
    LatencyContribution {
        component,
        instance,
        term: term.to_owned(),
        latency_half_ps: half_ps,
        latency_ps: ceil_ps(half_ps),
    }
}

/// The state of a domain: over the bound when the stated figures alone (a lower bound of every
/// latency) exceed it; otherwise unknown when a figure the domain reaches is unstated; otherwise
/// within. `worst_half_ps` is the worst latency with every unstated figure counted as zero.
fn state_of(worst_half_ps: u64, cap_ps: u64, unstated_reachable: bool) -> LatencyState {
    if worst_half_ps > cap_ps.saturating_mul(HALVES_PER_PS) {
        LatencyState::OverBound
    } else if unstated_reachable {
        LatencyState::Unknown
    } else {
        LatencyState::WithinBound
    }
}

/// What the flat check may spend on the path spread: it runs one breadth-first search per anchor
/// (a terminal, or the vertex where its chain of two-neighbour parts meets the rest of the
/// fabric; see `tally`) over every edge, so it costs anchors x edges. A domain over the budget is not assessed
/// (RT-ARCH-818; the per-term fold of stage 4b.6 is what removes the limit). Measured against the
/// corpus: the largest hop-bounded domain there is far below it (see the ticket's Result).
pub const SPREAD_BUDGET: u64 = 5_000_000_000;

thread_local! {
    static BUDGET_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Run `f` with the spread budget forced to `budget` on this thread (a test hook).
pub fn with_spread_budget<T>(budget: u64, f: impl FnOnce() -> T) -> T {
    let before = BUDGET_OVERRIDE.with(|cell| cell.replace(Some(budget)));
    let out = f();
    BUDGET_OVERRIDE.with(|cell| cell.set(before));
    out
}

thread_local! {
    static ORACLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` with every latency tally on this thread checked against the per-terminal reference
/// (a test hook: a difference panics, naming the field).
pub fn with_latency_oracle<T>(f: impl FnOnce() -> T) -> T {
    let before = ORACLE.with(|cell| cell.replace(true));
    let out = f();
    ORACLE.with(|cell| cell.set(before));
    out
}

/// Two tallies of one domain are equal field by field, or both fail the same way.
fn assert_same(fast: &Result<DomainDraft<'_>>, reference: &Result<DomainDraft<'_>>) {
    match (fast, reference) {
        (Ok(a), Ok(b)) => {
            assert_eq!(a.cap, b.cap, "cap");
            assert_eq!(a.path_cap, b.path_cap, "path_cap");
            assert_eq!(a.pair_cap, b.pair_cap, "pair_cap");
            assert_eq!(a.terminals, b.terminals, "terminals");
            assert_eq!(a.worst_half_ps, b.worst_half_ps, "worst_half_ps");
            assert_eq!(a.furthest, b.furthest, "furthest");
            assert_eq!(a.classes, b.classes, "classes");
            assert_eq!(a.unstated, b.unstated, "unstated");
            assert_eq!(a.path_spread, b.path_spread, "path_spread");
            assert_eq!(a.pair_spread, b.pair_spread, "pair_spread");
        }
        (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string(), "error"),
        (a, b) => panic!(
            "the anchored tally and the per-terminal tally disagree: {:?} against {:?}",
            a.as_ref().map(|_| ()).map_err(ToString::to_string),
            b.as_ref().map(|_| ()).map_err(ToString::to_string)
        ),
    }
}

fn spread_budget() -> u64 {
    BUDGET_OVERRIDE
        .with(std::cell::Cell::get)
        .unwrap_or(SPREAD_BUDGET)
}

/// The spreads' properties and the words the findings use for them.
const SPREADS: [(&str, P); 2] = [
    ("path spread", P::MaxLatencyPathSpreadPs),
    ("pair spread", P::MaxLatencyPairSpreadPs),
];

/// The latency bounds of the domains of a lowered fabric, over the graph the hop bounds just
/// read. `domain_terminals[i]` are the terminals of `bounds[i]`.
pub(crate) fn assess(
    graph: &mut HopGraph,
    projection: &NvlinkProjectionContext<'_>,
    bounds: &[Bound],
    domain_terminals: &[Vec<u32>],
    constraints: &ConstraintSet,
    inputs: &LatencyInputs<'_>,
) -> Result<LatencyBounds> {
    let fabric = projection.fabric();
    let figures = Figures::build(graph, projection, inputs, domain_terminals)?;
    fabric_model::stage_timing::mark("latency_figures");
    PROBE.with(|cell| {
        if let Some(reports) = cell.borrow_mut().as_mut() {
            let mut report = FigureReport {
                connections: figures
                    .connection
                    .iter()
                    .map(|id| {
                        (*id != u32::MAX)
                            .then(|| FigureView::from(figures.list[*id as usize].as_ref()))
                    })
                    .collect(),
                forwarding: BTreeMap::new(),
                latency: None,
            };
            for (index, (kind, (a, _))) in graph.kinds.iter().zip(&graph.edges).enumerate() {
                if matches!(kind, EdgeKind::Forwarding) {
                    report.forwarding.insert(
                        graph.path(*a).to_owned(),
                        FigureView::from(figures.list[figures.edge[index] as usize].as_ref()),
                    );
                }
            }
            reports.push(report);
        }
    });
    graph.set_edge_weights(&figures.lower_bounds());
    graph.set_edge_marks(&figures.unstated_edges());
    let graph = &*graph;
    let describe = Describe::flat(graph, &figures, inputs, fabric);
    let budget = spread_budget();
    let mut drafts = Vec::new();
    for (bound, terminals) in bounds.iter().zip(domain_terminals) {
        if !latency_assessed(bound) {
            continue;
        }
        let draft = tally(graph, &figures, &describe, bound, terminals, budget);
        if ORACLE.with(std::cell::Cell::get) {
            let reference =
                tally_per_terminal(graph, &figures, &describe, bound, terminals, budget);
            assert_same(&draft, &reference);
        }
        drafts.push(draft?);
    }
    fabric_model::stage_timing::mark("latency_tally");
    // The cables and panels of the paths that are reported, named from one more walk.
    let mut needed = BTreeSet::new();
    let mut need = |path: &[u32], slowest: bool| {
        for pair in path.windows(2) {
            if let EdgeKind::Cable(ordinal) =
                graph.kinds[edge_between(graph, pair[0], pair[1], slowest) as usize]
            {
                needed.insert(ordinal as usize);
            }
        }
    };
    for draft in &drafts {
        for class in draft.classes.values() {
            need(&class.worst_path, false);
        }
        for spread in [&draft.path_spread, &draft.pair_spread] {
            need(&spread.slow_path, spread.slowest);
            need(&spread.fast_path, false);
        }
    }
    let instances = if needed.is_empty() {
        Instances::new()
    } else {
        instances_of(projection, inputs, &needed)?
    };
    let mut domains = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let bound = draft.bound;
        let domain = finish(&describe, &instances, draft);
        if inputs.mode == ConstraintMode::Strict {
            if let Some((words, clauses)) = strict_rejection(&domain, bound) {
                return Err(ConstraintRejection::new(words)
                    .with_obligations(&clauses, constraints)
                    .into());
            }
        }
        domains.push(domain);
    }
    let bounds = LatencyBounds {
        constraints: inputs.mode,
        domains,
    };
    PROBE.with(|cell| {
        if let Some(report) = cell.borrow_mut().as_mut().and_then(|r| r.last_mut()) {
            report.latency = Some(bounds.clone());
        }
    });
    Ok(bounds)
}

/// The strict mode's rejection of a finished domain, if it has one: over its bound, a spread over
/// its bound, or a spread that cannot be assessed under a bound. One function for the flat check
/// and the per-term fold, so the words are the same.
pub(crate) fn strict_rejection(
    domain: &LatencyDomain,
    bound: &Bound,
) -> Option<(String, Vec<ConstraintObligation>)> {
    let reject = |message: String, keep: &dyn Fn(P) -> bool| {
        let words = format!(
            "{}: {message}; build with --constraints warn to record it as a warning instead",
            bound.origins
        );
        let clauses = bound
            .clauses
            .iter()
            .filter(|clause| keep(clause.property))
            .cloned()
            .collect();
        Some((words, clauses))
    };
    if domain.bounded && domain.state == LatencyState::OverBound {
        return reject(domain.over_bound_message(), &|property| {
            property != P::MaxHopCount && !SPREADS.iter().any(|(_, spread)| *spread == property)
        });
    }
    for (what, property) in SPREADS {
        let spread = if property == P::MaxLatencyPathSpreadPs {
            &domain.path_spread
        } else {
            &domain.pair_spread
        };
        let Some(spread) = spread else { continue };
        let keep = |p: P| p == P::ReachabilityTerminals || p == property;
        if spread.state == LatencyState::OverBound {
            return reject(spread.over_bound_message(&domain.domain, what), &keep);
        }
        if spread.state == LatencyState::NotAssessed && spread.max_ps.is_some() {
            return reject(
                format!(
                    "latency domain {}: the {what} cannot be assessed: {}",
                    domain.domain,
                    spread.reason.as_deref().unwrap_or("not assessed")
                ),
                &keep,
            );
        }
    }
    None
}

/// The natural order of two cell names: digit runs compare as numbers (the order the term track
/// numbers the devices of a block in).
pub(crate) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let (x, y) = (
                std::str::from_utf8(&a[si..i])
                    .unwrap_or("")
                    .trim_start_matches('0'),
                std::str::from_utf8(&b[sj..j])
                    .unwrap_or("")
                    .trim_start_matches('0'),
            );
            let ord = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            if a[i] != b[j] {
                return a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

/// The design order of two device paths (RT-ARCH-1007): component by component in the natural
/// order of the cell names, an ancestor before its descendants. It is the order of the term
/// track's site numbers.
pub(crate) fn design_order(a: &str, b: &str) -> std::cmp::Ordering {
    let mut x = a.split('/');
    let mut y = b.split('/');
    loop {
        match (x.next(), y.next()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(p), Some(q)) => {
                let ord = natural_cmp(p, q);
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// The unstated figures on `edges`, by component and term. The example of each is the first
/// instance in design order (RT-ARCH-1007): for a forwarding figure the first device; for a
/// connection the one whose lowest hub end comes first, then the other end, then the name; the
/// connection is named source first as the lowering wrote it.
fn unstated_of(describe: &Describe<'_>, edges: impl Iterator<Item = u32>) -> Vec<LatencyUnstated> {
    let (graph, figures) = (describe.graph, describe.figures);
    type Rank = (String, String, String);
    let is_hub = |owner: &str| -> bool {
        describe
            .vertex_by_path(&format!("{owner}#crossbar"))
            .is_some_and(|crossbar| {
                let mut seen: Vec<u32> = Vec::with_capacity(3);
                for (neighbor, _, _) in graph.edges_of(crossbar) {
                    if !seen.contains(&neighbor) {
                        seen.push(neighbor);
                        if seen.len() == 3 {
                            return true;
                        }
                    }
                }
                false
            })
    };
    let mut gaps: BTreeMap<(String, &'static str), BTreeMap<String, Rank>> = BTreeMap::new();
    for edge in edges {
        let (a, _) = graph.edges[edge as usize];
        let (instance, rank): (String, Rank) = match graph.kinds[edge as usize] {
            EdgeKind::Cable(ordinal) => {
                let (src, dst) = describe.connection_names(edge as usize, ordinal);
                let name = format!("{src} -> {dst}");
                let (x, y) = (owner_of(src), owner_of(dst));
                let (first, second) = match (is_hub(x), is_hub(y)) {
                    (true, false) => (x, y),
                    (false, true) => (y, x),
                    _ if design_order(x, y) != std::cmp::Ordering::Greater => (x, y),
                    _ => (y, x),
                };
                (name.clone(), (first.to_owned(), second.to_owned(), name))
            }
            EdgeKind::Forwarding => {
                let owner = owner_of(graph.path(a)).to_owned();
                (owner.clone(), (owner, String::new(), String::new()))
            }
            EdgeKind::InternalLink => {
                let path = graph.path(a).to_owned();
                (path.clone(), (path, String::new(), String::new()))
            }
        };
        for gap in &figures.list[figures.edge[edge as usize] as usize].gaps {
            gaps.entry((gap.component.clone(), gap.term))
                .or_default()
                .insert(instance.clone(), rank.clone());
        }
    }
    gaps.into_iter()
        .map(|((component, term), instances)| {
            let example = instances
                .values()
                .min_by(|p, q| {
                    design_order(&p.0, &q.0)
                        .then_with(|| design_order(&p.1, &q.1))
                        .then_with(|| p.2.cmp(&q.2))
                })
                .map(|rank| {
                    if rank.2.is_empty() {
                        rank.0.clone()
                    } else {
                        rank.2.clone()
                    }
                })
                .unwrap_or_default();
            LatencyUnstated {
                component,
                term: term.to_owned(),
                instances: instances.len() as u64,
                example,
            }
        })
        .collect()
}

/// The pairs whose fastest paths cross one number of forwarding devices.
#[derive(Debug, PartialEq)]
struct GroupDraft {
    pairs: u64,
    /// (fastest-path latency, the pair, the path) of the pair with the smallest and the one with
    /// the largest; the first by terminal order among equals.
    least: (u64, u32, u32, Vec<u32>),
    most: (u64, u32, u32, Vec<u32>),
}

/// The vertices from a terminal to its anchor, both ends included, or the terminal alone when it
/// is its own anchor.
///
/// A terminal with exactly one distinct neighbour, followed by vertices that each have exactly
/// two distinct neighbours and are not terminals of the domain, reaches the rest of the graph
/// only through the far end of that chain. The anchor is the first vertex reached with three or
/// more distinct neighbours. Anything else (a terminal with several neighbours, a chain that ends
/// on another terminal or on a dead end, a self-loop on the chain) is its own anchor. Distinct
/// neighbours are counted, never adjacency slots: parallel edges exist.
fn chain_of(graph: &HopGraph, is_terminal: &[bool], terminal: u32) -> Vec<u32> {
    // At most three distinct neighbours of `vertex`.
    let distinct = |vertex: u32| -> Vec<u32> {
        let mut out: Vec<u32> = Vec::with_capacity(3);
        for (neighbor, _, _) in graph.edges_of(vertex) {
            if !out.contains(&neighbor) {
                out.push(neighbor);
                if out.len() == 3 {
                    break;
                }
            }
        }
        out
    };
    let first = distinct(terminal);
    if first.len() != 1 || first[0] == terminal {
        return vec![terminal];
    }
    let limit = graph.vertex_count() as usize;
    let mut chain = vec![terminal];
    let (mut previous, mut current) = (terminal, first[0]);
    loop {
        if is_terminal[current as usize] || chain.len() > limit {
            return vec![terminal];
        }
        let near = distinct(current);
        match near.len() {
            3 => {
                chain.push(current);
                return chain;
            }
            2 if !near.contains(&current) => {
                let Some(next) = near.iter().copied().find(|&vertex| vertex != previous) else {
                    return vec![terminal];
                };
                chain.push(current);
                (previous, current) = (current, next);
            }
            _ => return vec![terminal],
        }
    }
}

/// What a chain contributes to every pair that has it at one end: the weight of its cheapest
/// walk (the lowest edge of each step), of its dearest, whether an unstated figure lies on it,
/// and its unstated edges (parallel edges included).
fn chain_figures(graph: &HopGraph, figures: &Figures, chain: &[u32]) -> (u64, u64, bool, Vec<u32>) {
    let (mut least, mut most, mut marked) = (0u64, 0u64, false);
    let mut unstated = Vec::new();
    for pair in chain.windows(2) {
        let (mut low, mut high) = (u64::MAX, 0u64);
        for (neighbor, edge, weight) in graph.edges_of(pair[0]) {
            if neighbor != pair[1] {
                continue;
            }
            low = low.min(weight);
            high = high.max(weight);
            if figures.unstated[edge as usize] {
                marked = true;
                unstated.push(edge);
            }
        }
        least = least.saturating_add(low);
        most = most.saturating_add(high);
    }
    (least, most, marked, unstated)
}

/// Step lists as small integers: equal steps have equal ids, and `compare` orders two lists of
/// ids as the lists of steps they stand for.
#[derive(Default)]
pub(crate) struct StepIds {
    ids: BTreeMap<LatencyStep, u32>,
    pub(crate) list: Vec<LatencyStep>,
}

impl StepIds {
    pub(crate) fn id(&mut self, step: &LatencyStep) -> u32 {
        if let Some(&id) = self.ids.get(step) {
            return id;
        }
        let id = self.list.len() as u32;
        self.ids.insert(step.clone(), id);
        self.list.push(step.clone());
        id
    }

    pub(crate) fn ids(&mut self, steps: &[LatencyStep]) -> Vec<u32> {
        steps.iter().map(|step| self.id(step)).collect()
    }

    pub(crate) fn compare(&self, a: &[u32], b: &[u32]) -> std::cmp::Ordering {
        for (x, y) in a.iter().zip(b) {
            if x != y {
                return self.list[*x as usize].cmp(&self.list[*y as usize]);
            }
        }
        a.len().cmp(&b.len())
    }
}

/// Terminals that share an anchor and everything a pair's result reads of their chain.
struct AnchorGroup {
    anchor: u32,
    /// Positions in the domain's terminal list, ascending.
    members: Vec<u32>,
    /// The terminal's own end step.
    end: u32,
    /// The steps between the ends of the walk from the terminal to the anchor, and back.
    inward: Vec<u32>,
    outward: Vec<u32>,
    in_devices: u32,
    out_devices: u32,
    /// Weight of the chain (the cheapest walk) and of its dearest walk.
    least: u64,
    most: u64,
    marked: bool,
    /// The unstated edges on the members' chains.
    unstated: BTreeSet<u32>,
}

/// The pairs of two groups in one direction (a member of `source` first, a member of `target`
/// above it in the terminal list): how many, and the smallest by (first, second).
fn pair_stats(source: &[u32], target: &[u32], same: bool) -> Option<(u64, (u32, u32))> {
    if same {
        let n = source.len() as u64;
        return (n >= 2).then(|| (n * (n - 1) / 2, (source[0], source[1])));
    }
    let (mut at, mut count, mut first) = (0usize, 0u64, None);
    for &i in source {
        while at < target.len() && target[at] < i {
            at += 1;
        }
        if at < target.len() {
            count += (target.len() - at) as u64;
            first.get_or_insert((i, target[at]));
        }
    }
    first.map(|pair| (count, pair))
}

/// Keep the candidate with the larger value, the smaller pair among equal values.
pub(crate) fn keep_largest(slot: &mut Option<(u64, (u32, u32))>, value: u64, pair: (u32, u32)) {
    match slot {
        Some((best, at)) if value < *best || (value == *best && *at <= pair) => {}
        _ => *slot = Some((value, pair)),
    }
}

fn keep_smallest(slot: &mut (u64, (u32, u32)), value: u64, pair: (u32, u32)) {
    if value < slot.0 || (value == slot.0 && pair < slot.1) {
        *slot = (value, pair);
    }
}

fn keep_largest_of(slot: &mut (u64, (u32, u32)), value: u64, pair: (u32, u32)) {
    if value > slot.0 || (value == slot.0 && pair < slot.1) {
        *slot = (value, pair);
    }
}

struct ClassAcc {
    pairs: u64,
    distance: u64,
    pair: (u32, u32),
    /// Whether the class's steps read the pair's path backwards.
    flip: bool,
}

struct CrossAcc {
    pairs: u64,
    least: (u64, (u32, u32)),
    most: (u64, (u32, u32)),
}

/// Every pair of terminals, by its lowest-latency path, and the two spreads.
///
/// One search per anchor, and the pairs tallied per pair of groups, with the result of the flat
/// per-terminal tally (`tally_per_terminal`, kept as the test reference). Why it is exact:
///
/// * A terminal `t` whose chain ends at `anchor(t)` (see [`chain_of`]) reaches the rest of the
///   graph only through that chain, so every path out of `t` follows it, and
///   `d(t1, t2) = c1 + d(a1, a2) + c2` with `c` the chain's weight (the lowest edge of each step);
///   for `a1 == a2` it is `c1 + c2`.
/// * Dijkstra from `t1` settles the vertices beyond `a1` in the same (distance, index) order as
///   Dijkstra from `a1`, every distance shifted by `c1`, and the chain vertices of `t1` relax
///   nothing beyond `a1`; so the predecessor tree beyond `a1` is the same, tie-breaks included,
///   and the vertex path `t1 -> t2` is `chain(t1)`, then the tree path `a1 -> a2`, then
///   `chain(t2)` reversed.
/// * Minimum-hop paths likewise: hops add, `least` adds the chain's lowest weights, `most` its
///   dearest, `marked` ORs the chain's unstated marks. The unstated edges on the minimum-hop
///   paths between two terminals do not depend on the direction: they are the chain edges of
///   both terminals and the back-walk in `a1`'s layers from `a2` to `a1`.
/// * Terminals are grouped by (anchor, chain signature): the signature is everything a pair's
///   result reads of the chain (its steps walked in and out, its end step, its weights, its
///   mark). Members of a group differ only by their position in `terminals` and their own chain
///   vertices (read for the unstated edges and the paths).
/// * The flat loop goes through `i` ascending and `j > i` ascending and replaces only on a
///   strict `>` or `<`, so each "first pair that attains X" is the smallest `(i, j)`, `i < j`,
///   among the pairs that attain X. A pair of groups contributes one direction per order of its
///   two members; in one direction the smallest pair is the smallest member of the source with a
///   member of the target above it, and the smallest member of the target above that. The
///   results of a direction are the same for all its pairs (the same anchors and signatures), so
///   they are compared across directions by value and then by that smallest pair.
fn tally<'a>(
    graph: &HopGraph,
    figures: &Figures,
    describe: &Describe<'_>,
    bound: &'a Bound,
    terminals: &[u32],
    budget: u64,
) -> Result<DomainDraft<'a>> {
    ensure!(
        !terminals.is_empty(),
        "latency domain {} has no terminals",
        bound.scope
    );
    let vertices = graph.vertex_count() as usize;
    let mut is_terminal = vec![false; vertices];
    for &terminal in terminals {
        is_terminal[terminal as usize] = true;
    }
    let mut steps = StepIds::default();
    let mut chains: Vec<Vec<u32>> = Vec::with_capacity(terminals.len());
    let mut groups: Vec<AnchorGroup> = Vec::new();
    type Signature = (u32, u32, Vec<u32>, Vec<u32>, u64, u64, bool);
    let mut group_of: HashMap<Signature, usize> = HashMap::new();
    for (position, &terminal) in terminals.iter().enumerate() {
        let chain = chain_of(graph, &is_terminal, terminal);
        let anchor = *chain.last().expect("a chain has a vertex");
        let inward = describe.steps(&chain);
        let backward: Vec<u32> = chain.iter().rev().copied().collect();
        let outward = describe.steps(&backward);
        let (least, most, marked, unstated) = chain_figures(graph, figures, &chain);
        let end = steps.id(&inward[0]);
        let inner_in = &inward[1..inward.len() - 1];
        let inner_out = &outward[1..outward.len() - 1];
        let signature: Signature = (
            anchor,
            end,
            steps.ids(inner_in),
            steps.ids(inner_out),
            least,
            most,
            marked,
        );
        let devices = |inner: &[LatencyStep]| {
            inner
                .iter()
                .filter(|step| step.kind == LatencyStepKind::Device)
                .count() as u32
        };
        let at = *group_of.entry(signature.clone()).or_insert_with(|| {
            groups.push(AnchorGroup {
                anchor,
                members: Vec::new(),
                end,
                inward: signature.2.clone(),
                outward: signature.3.clone(),
                in_devices: devices(inner_in),
                out_devices: devices(inner_out),
                least,
                most,
                marked,
                unstated: BTreeSet::new(),
            });
            groups.len() - 1
        });
        groups[at].members.push(position as u32);
        groups[at].unstated.extend(unstated);
        chains.push(chain);
    }
    let mut by_anchor: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (at, group) in groups.iter().enumerate() {
        by_anchor.entry(group.anchor).or_default().push(at);
    }
    let anchors = by_anchor.len() as u64;
    let too_large = anchors.saturating_mul(graph.edges.len() as u64) > budget;

    let mut classes: HashMap<Vec<u32>, ClassAcc> = HashMap::new();
    let mut crossings: BTreeMap<u32, CrossAcc> = BTreeMap::new();
    let mut worst: Option<(u64, (u32, u32))> = None;
    let mut widest: Option<(u64, (u32, u32))> = None;
    let mut first_marked: Option<(u32, u32)> = None;
    let mut marked_groups: BTreeSet<usize> = BTreeSet::new();
    let mut marked_edges: BTreeSet<u32> = BTreeSet::new();
    let mut unreachable: Option<(u32, u32)> = None;
    let mut key: Vec<u32> = Vec::new();
    let mut reverse: Vec<u32> = Vec::new();
    for (&anchor, sources) in &by_anchor {
        let paths = weighted_paths(graph, anchor);
        let layers = (!too_large).then(|| hop_layered_extremes(graph, anchor));
        // The steps and the forwarding crossings of the tree path from this anchor to another.
        let mut mids: HashMap<u32, (Vec<u32>, u32)> = HashMap::new();
        let mut marked_targets: Vec<u32> = Vec::new();
        for &g1 in sources {
            for g2 in 0..groups.len() {
                let (first, second) = (&groups[g1], &groups[g2]);
                let Some((count, pair)) = pair_stats(&first.members, &second.members, g1 == g2)
                else {
                    continue;
                };
                let target = second.anchor;
                let middle = paths.distance[target as usize];
                if middle == UNREACHABLE {
                    unreachable = Some(unreachable.map_or(pair, |best| best.min(pair)));
                    continue;
                }
                let distance = first
                    .least
                    .saturating_add(middle)
                    .saturating_add(second.least);
                let (mid_ids, mid_devices) = mids.entry(target).or_insert_with(|| {
                    if target == anchor {
                        return (Vec::new(), 0);
                    }
                    let path = paths
                        .path_to(target)
                        .expect("a reachable vertex has a path");
                    let walked = describe.steps(&path);
                    let inner = &walked[1..walked.len() - 1];
                    let devices = inner
                        .iter()
                        .filter(|step| step.kind == LatencyStepKind::Device)
                        .count() as u32;
                    (steps.ids(inner), devices)
                });
                let device_crossings = first.in_devices + *mid_devices + second.out_devices;
                key.clear();
                key.push(first.end);
                key.extend_from_slice(&first.inward);
                key.extend_from_slice(mid_ids);
                key.extend_from_slice(&second.outward);
                key.push(second.end);
                reverse.clear();
                reverse.extend(key.iter().rev());
                let flip = steps.compare(&reverse, &key) == std::cmp::Ordering::Less;
                let class_key: &[u32] = if flip { &reverse } else { &key };
                match classes.get_mut(class_key) {
                    Some(class) => {
                        class.pairs += count;
                        if distance > class.distance
                            || (distance == class.distance && pair < class.pair)
                        {
                            class.distance = distance;
                            class.pair = pair;
                            class.flip = flip;
                        }
                    }
                    None => {
                        classes.insert(
                            class_key.to_vec(),
                            ClassAcc {
                                pairs: count,
                                distance,
                                pair,
                                flip,
                            },
                        );
                    }
                }
                match crossings.get_mut(&device_crossings) {
                    Some(group) => {
                        group.pairs += count;
                        keep_smallest(&mut group.least, distance, pair);
                        keep_largest_of(&mut group.most, distance, pair);
                    }
                    None => {
                        crossings.insert(
                            device_crossings,
                            CrossAcc {
                                pairs: count,
                                least: (distance, pair),
                                most: (distance, pair),
                            },
                        );
                    }
                }
                keep_largest(&mut worst, distance, pair);
                if let Some(layers) = &layers {
                    let at = target as usize;
                    if first.marked || second.marked || layers.marked[at] {
                        if first_marked.is_none_or(|best| pair < best) {
                            first_marked = Some(pair);
                        }
                        marked_targets.push(target);
                        marked_groups.insert(g1);
                        marked_groups.insert(g2);
                    } else {
                        let most = first
                            .most
                            .saturating_add(layers.most[at])
                            .saturating_add(second.most);
                        let least = first
                            .least
                            .saturating_add(layers.least[at])
                            .saturating_add(second.least);
                        keep_largest(&mut widest, most - least, pair);
                    }
                }
            }
        }
        if let (Some(layers), false) = (&layers, marked_targets.is_empty()) {
            // The unstated edges on the minimum-hop paths between the anchors of the marked
            // pairs: walk back along the edges that go one hop closer to this anchor.
            let mut seen = vec![false; vertices];
            let mut stack = Vec::new();
            for &target in &marked_targets {
                if !std::mem::replace(&mut seen[target as usize], true) {
                    stack.push(target);
                }
            }
            while let Some(vertex) = stack.pop() {
                for (neighbor, edge, _) in graph.edges_of(vertex) {
                    if layers.hops[neighbor as usize].checked_add(1)
                        != Some(layers.hops[vertex as usize])
                    {
                        continue;
                    }
                    if figures.unstated[edge as usize] {
                        marked_edges.insert(edge);
                    }
                    if !std::mem::replace(&mut seen[neighbor as usize], true) {
                        stack.push(neighbor);
                    }
                }
            }
        }
    }
    if let Some((i, j)) = unreachable {
        bail!(
            "required terminals {} -> {} are unreachable",
            graph.path(terminals[i as usize]),
            graph.path(terminals[j as usize])
        );
    }
    for &group in &marked_groups {
        marked_edges.extend(groups[group].unstated.iter().copied());
    }

    // The paths that are reported, from one search per anchor they start at.
    let mut wanted: BTreeSet<(u32, u32)> = BTreeSet::new();
    wanted.extend(classes.values().map(|class| class.pair));
    for group in crossings.values() {
        wanted.insert(group.least.1);
        wanted.insert(group.most.1);
    }
    let anchor_of = |position: u32| *chains[position as usize].last().expect("a chain");
    let mut by_source: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    for &(i, j) in &wanted {
        by_source.entry(anchor_of(i)).or_default().push((i, j));
    }
    let mut walked: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for (anchor, pairs) in by_source {
        let paths = weighted_paths(graph, anchor);
        for (i, j) in pairs {
            let middle = paths
                .path_to(anchor_of(j))
                .expect("a reported pair is reachable");
            let mut path = chains[i as usize].clone();
            path.extend_from_slice(&middle[1..]);
            path.extend(chains[j as usize].iter().rev().skip(1));
            walked.insert((i, j), path);
        }
    }
    let classes: BTreeMap<Vec<LatencyStep>, ClassDraft> = classes
        .into_iter()
        .map(|(key, class)| {
            let mut path = walked[&class.pair].clone();
            if class.flip {
                path.reverse();
            }
            (
                key.iter()
                    .map(|&id| steps.list[id as usize].clone())
                    .collect(),
                ClassDraft {
                    pairs: class.pairs,
                    worst_half_ps: class.distance,
                    worst_path: path,
                },
            )
        })
        .collect();
    let groups: BTreeMap<u32, GroupDraft> = crossings
        .into_iter()
        .map(|(device_crossings, group)| {
            let (least, most) = (group.least, group.most);
            (
                device_crossings,
                GroupDraft {
                    pairs: group.pairs,
                    least: (least.0, least.1 .0, least.1 .1, walked[&least.1].clone()),
                    most: (most.0, most.1 .0, most.1 .1, walked[&most.1].clone()),
                },
            )
        })
        .collect();
    let terminal_of = |position: u32| terminals[position as usize];
    let worst = match worst {
        Some((distance, (i, j))) if distance > 0 => (distance, terminal_of(i), terminal_of(j)),
        _ => (0, terminals[0], terminals[0]),
    };
    // The groups name terminals, not positions.
    let groups: BTreeMap<u32, GroupDraft> = groups
        .into_iter()
        .map(|(device_crossings, mut group)| {
            group.least.1 = terminal_of(group.least.1);
            group.least.2 = terminal_of(group.least.2);
            group.most.1 = terminal_of(group.most.1);
            group.most.2 = terminal_of(group.most.2);
            (device_crossings, group)
        })
        .collect();
    conclude(
        graph,
        figures,
        describe,
        bound,
        terminals,
        anchors,
        budget,
        Tallied {
            classes,
            worst,
            groups,
            widest: widest.map(|(spread, (i, j))| (spread, terminal_of(i), terminal_of(j))),
            first_marked: first_marked.map(|(i, j)| (terminal_of(i), terminal_of(j))),
            marked_edges,
        },
    )
}

/// How many anchors the terminals have.
fn anchor_count(graph: &HopGraph, terminals: &[u32]) -> u64 {
    let mut is_terminal = vec![false; graph.vertex_count() as usize];
    for &terminal in terminals {
        is_terminal[terminal as usize] = true;
    }
    terminals
        .iter()
        .map(|&terminal| {
            *chain_of(graph, &is_terminal, terminal)
                .last()
                .expect("a vertex")
        })
        .collect::<BTreeSet<u32>>()
        .len() as u64
}

/// What the pair tally hands to [`conclude`].
struct Tallied {
    classes: BTreeMap<Vec<LatencyStep>, ClassDraft>,
    /// The largest distance, and the first pair (by terminal order) that attains it.
    worst: (u64, u32, u32),
    groups: BTreeMap<u32, GroupDraft>,
    widest: Option<(u64, u32, u32)>,
    first_marked: Option<(u32, u32)>,
    marked_edges: BTreeSet<u32>,
}

/// The checks and the spreads that follow the pair tally. `anchors` is the number of searches the
/// path spread costs (see [`tally`]).
#[allow(clippy::too_many_arguments)]
fn conclude<'a>(
    graph: &HopGraph,
    figures: &Figures,
    describe: &Describe<'_>,
    bound: &'a Bound,
    terminals: &[u32],
    anchors: u64,
    budget: u64,
    tallied: Tallied,
) -> Result<DomainDraft<'a>> {
    let cost = anchors.saturating_mul(graph.edges.len() as u64);
    let too_large = cost > budget;
    let Tallied {
        classes,
        worst,
        groups,
        widest,
        first_marked,
        marked_edges,
    } = tallied;
    // The pair search and the pivot search over the same weights must agree.
    let started = std::time::Instant::now();
    let diameter_check = exact_weighted_terminal_diameter(graph, terminals);
    if fabric_model::stage_timing::enabled() {
        eprintln!(
            "stage_timing latency_diameter_check ms={} terminals={}",
            started.elapsed().as_millis(),
            terminals.len()
        );
    }
    match diameter_check {
        WeightedTerminalPathBound::Diameter { diameter, .. } => ensure!(
            diameter == worst.0,
            "latency domain {}: the pair search ({}) and the diameter search ({diameter}) disagree",
            bound.scope,
            worst.0
        ),
        other => bail!("latency domain {}: {other:?}", bound.scope),
    }
    // The unstated figures the domain reaches: those on an edge of the part of the graph its
    // terminals reach.
    let mut reached = vec![false; graph.vertex_count() as usize];
    let mut stack = Vec::new();
    for &terminal in terminals {
        if !std::mem::replace(&mut reached[terminal as usize], true) {
            stack.push(terminal);
        }
    }
    while let Some(vertex) = stack.pop() {
        for (neighbor, _, _) in graph.edges_of(vertex) {
            if !std::mem::replace(&mut reached[neighbor as usize], true) {
                stack.push(neighbor);
            }
        }
    }
    let unstated = unstated_of(
        describe,
        figures
            .gap_edges
            .iter()
            .copied()
            .filter(|&edge| reached[graph.edges[edge as usize].0 as usize]),
    );

    // The path spread.
    let path_spread = if too_large {
        SpreadDraft::not_assessed(format!(
            "the flat check reads every minimum-hop path with one search per anchor (a terminal, \
             or the vertex where its chain of two-neighbour parts meets the rest of the fabric): \
             {} anchors x {} edges = {cost} exceeds its budget of {budget}; this domain is too \
             large for it and needs the per-term fold (RT-ARCH-814 stage 4b.6)",
            anchors,
            graph.edges.len()
        ))
    } else if let Some(pair) = first_marked {
        let layers = hop_layered_extremes(graph, pair.0);
        SpreadDraft {
            figure: SpreadFigure::Unknown,
            slow: Some(pair),
            slow_path: layers.most_path_to(pair.1).unwrap_or_default(),
            fast_path: layers.least_path_to(pair.1).unwrap_or_default(),
            slowest: true,
            unstated: unstated_of(describe, marked_edges.iter().copied()),
            ..SpreadDraft::exact()
        }
    } else if let Some((half_ps, from, to)) = widest {
        let layers = hop_layered_extremes(graph, from);
        SpreadDraft {
            worst_half_ps: half_ps,
            slow: Some((from, to)),
            slow_path: layers.most_path_to(to).unwrap_or_default(),
            fast_path: layers.least_path_to(to).unwrap_or_default(),
            slowest: true,
            ..SpreadDraft::exact()
        }
    } else {
        SpreadDraft {
            slowest: true,
            ..SpreadDraft::exact()
        }
    };

    // The pair spread: the group with the largest difference.
    let pair_spread = {
        let mut pick: Option<(u64, u32)> = None;
        for (&crossings, group) in &groups {
            let spread = group.most.0 - group.least.0;
            if pick.is_none_or(|(best, _)| spread > best) {
                pick = Some((spread, crossings));
            }
        }
        if !unstated.is_empty() {
            SpreadDraft {
                figure: SpreadFigure::Unknown,
                unstated: unstated.clone(),
                ..SpreadDraft::exact()
            }
        } else if let Some((half_ps, crossings)) = pick {
            let group = &groups[&crossings];
            SpreadDraft {
                worst_half_ps: half_ps,
                slow: Some((group.most.1, group.most.2)),
                fast: Some((group.least.1, group.least.2)),
                crossings: Some(crossings),
                slow_path: group.most.3.clone(),
                fast_path: group.least.3.clone(),
                groups: groups
                    .iter()
                    .map(|(&switch_crossings, group)| PairGroup {
                        switch_crossings,
                        pairs: group.pairs,
                        least_half_ps: group.least.0,
                        most_half_ps: group.most.0,
                    })
                    .collect(),
                ..SpreadDraft::exact()
            }
        } else {
            SpreadDraft::exact()
        }
    };
    Ok(DomainDraft {
        bound,
        cap: latency_cap(bound),
        path_cap: spread_cap(bound, P::MaxLatencyPathSpreadPs),
        pair_cap: spread_cap(bound, P::MaxLatencyPairSpreadPs),
        terminals: terminals.len() as u64,
        worst_half_ps: worst.0,
        furthest: (worst.1, worst.2),
        classes,
        unstated,
        path_spread,
        pair_spread,
    })
}

/// The flat tally, one search per terminal and one path per pair: the reference [`tally`] must
/// equal, field by field.
fn tally_per_terminal<'a>(
    graph: &HopGraph,
    figures: &Figures,
    describe: &Describe<'_>,
    bound: &'a Bound,
    terminals: &[u32],
    budget: u64,
) -> Result<DomainDraft<'a>> {
    ensure!(
        !terminals.is_empty(),
        "latency domain {} has no terminals",
        bound.scope
    );
    let anchors = anchor_count(graph, terminals);
    let too_large = anchors.saturating_mul(graph.edges.len() as u64) > budget;
    let mut classes: BTreeMap<Vec<LatencyStep>, ClassDraft> = BTreeMap::new();
    let mut worst = (0u64, terminals[0], terminals[0]);
    let mut groups: BTreeMap<u32, GroupDraft> = BTreeMap::new();
    // The path spread: the pair with the largest, the first pair that reads an unstated figure,
    // and the unstated edges on the minimum-hop paths of every such pair.
    let mut widest: Option<(u64, u32, u32)> = None;
    let mut first_marked: Option<(u32, u32)> = None;
    let mut marked_edges: BTreeSet<u32> = BTreeSet::new();
    for (index, &from) in terminals.iter().enumerate() {
        let paths = weighted_paths(graph, from);
        let layers = (!too_large).then(|| hop_layered_extremes(graph, from));
        let mut marked_targets = Vec::new();
        for &to in &terminals[index + 1..] {
            let distance = paths.distance[to as usize];
            ensure!(
                distance != UNREACHABLE,
                "required terminals {} -> {} are unreachable",
                graph.path(from),
                graph.path(to)
            );
            let path = paths.path_to(to).expect("a reachable terminal has a path");
            let forward = describe.steps(&path);
            let crossings = forward
                .iter()
                .filter(|step| step.kind == LatencyStepKind::Device)
                .count() as u32;
            match groups.get_mut(&crossings) {
                None => {
                    groups.insert(
                        crossings,
                        GroupDraft {
                            pairs: 1,
                            least: (distance, from, to, path.clone()),
                            most: (distance, from, to, path.clone()),
                        },
                    );
                }
                Some(group) => {
                    group.pairs += 1;
                    if distance < group.least.0 {
                        group.least = (distance, from, to, path.clone());
                    }
                    if distance > group.most.0 {
                        group.most = (distance, from, to, path.clone());
                    }
                }
            }
            let mut backward = forward.clone();
            backward.reverse();
            let (key, oriented) = if backward < forward {
                let mut path = path;
                path.reverse();
                (backward, path)
            } else {
                (forward, path)
            };
            let class = classes.entry(key).or_insert_with(|| ClassDraft {
                pairs: 0,
                worst_half_ps: 0,
                worst_path: oriented.clone(),
            });
            if class.pairs == 0 || distance > class.worst_half_ps {
                class.worst_half_ps = distance;
                class.worst_path = oriented;
            }
            class.pairs += 1;
            if distance > worst.0 {
                worst = (distance, from, to);
            }
            if let Some(layers) = &layers {
                let at = to as usize;
                if layers.marked[at] {
                    first_marked.get_or_insert((from, to));
                    marked_targets.push(to);
                } else {
                    let spread = layers.most[at] - layers.least[at];
                    if widest.is_none_or(|(best, _, _)| spread > best) {
                        widest = Some((spread, from, to));
                    }
                }
            }
        }
        if let (Some(layers), false) = (&layers, marked_targets.is_empty()) {
            // The unstated edges on the minimum-hop paths to the targets that read one: walk
            // back along the edges that go one hop closer to the source.
            let mut seen = vec![false; graph.vertex_count() as usize];
            let mut stack = Vec::new();
            for &target in &marked_targets {
                if !std::mem::replace(&mut seen[target as usize], true) {
                    stack.push(target);
                }
            }
            while let Some(vertex) = stack.pop() {
                for (neighbor, edge, _) in graph.edges_of(vertex) {
                    if layers.hops[neighbor as usize].checked_add(1)
                        != Some(layers.hops[vertex as usize])
                    {
                        continue;
                    }
                    if figures.unstated[edge as usize] {
                        marked_edges.insert(edge);
                    }
                    if !std::mem::replace(&mut seen[neighbor as usize], true) {
                        stack.push(neighbor);
                    }
                }
            }
        }
    }
    conclude(
        graph,
        figures,
        describe,
        bound,
        terminals,
        anchors,
        budget,
        Tallied {
            classes,
            worst,
            groups,
            widest,
            first_marked,
            marked_edges,
        },
    )
}

/// The contribution of each component along two paths, and where they differ: the components
/// whose total differs, with the parts of them that only one path crosses.
pub(crate) fn differences(
    slow: &[LatencyContribution],
    fast: &[LatencyContribution],
) -> Vec<SpreadDifference> {
    // Per (component, term): every contribution along the path as (half-picoseconds, instance).
    type Side = BTreeMap<(String, String), Vec<(u64, String)>>;
    fn side(contributions: &[LatencyContribution]) -> Side {
        let mut out = Side::new();
        for c in contributions {
            out.entry((c.component.clone(), c.term.clone()))
                .or_default()
                .push((c.latency_half_ps, c.instance.clone()));
        }
        out
    }
    let (slow, fast) = (side(slow), side(fast));
    let keys: BTreeSet<_> = slow.keys().chain(fast.keys()).cloned().collect();
    keys.into_iter()
        .filter_map(|key| {
            let (s, f) = (
                slow.get(&key).cloned().unwrap_or_default(),
                fast.get(&key).cloned().unwrap_or_default(),
            );
            let (total_s, total_f): (u64, u64) = (
                s.iter().map(|(half, _)| half).sum(),
                f.iter().map(|(half, _)| half).sum(),
            );
            if total_s == total_f {
                return None;
            }
            // The parts that are on one path only: a part of one path cancels against a part of
            // the other that contributes the same (two patch cables of one length are not a
            // difference, whichever instance each path crosses).
            let mut unmatched_fast = f.clone();
            let mut only_slow = Vec::new();
            for (half, instance) in s {
                match unmatched_fast.iter().position(|(h, _)| *h == half) {
                    Some(at) => {
                        unmatched_fast.remove(at);
                    }
                    None => only_slow.push(instance),
                }
            }
            let only_fast = unmatched_fast.into_iter().map(|(_, i)| i);
            Some(SpreadDifference {
                component: key.0,
                term: key.1,
                slow_half_ps: total_s,
                fast_half_ps: total_f,
                slow_ps: ceil_ps(total_s),
                fast_ps: ceil_ps(total_f),
                slow_instances: only_slow,
                fast_instances: only_fast.collect(),
            })
        })
        .collect()
}

/// The persisted spread of a draft against its bound.
fn spread_of(
    describe: &Describe<'_>,
    instances: &Instances,
    draft: SpreadDraft,
    cap: Option<u64>,
) -> Spread {
    let graph = describe.graph;
    let name = |vertex: u32| graph.path(vertex).to_owned();
    let pair = |pair: Option<(u32, u32)>| pair.map(|(a, b)| (name(a), name(b)));
    let slow_path = if draft.slow_path.is_empty() {
        Vec::new()
    } else {
        describe.steps_with(&draft.slow_path, draft.slowest)
    };
    let fast_path = if draft.fast_path.is_empty() {
        Vec::new()
    } else {
        describe.steps_with(&draft.fast_path, false)
    };
    let (state, worst_half_ps, reason) = match &draft.figure {
        SpreadFigure::Exact => {
            let over =
                cap.is_some_and(|cap| draft.worst_half_ps > cap.saturating_mul(HALVES_PER_PS));
            (
                if over {
                    LatencyState::OverBound
                } else {
                    LatencyState::WithinBound
                },
                draft.worst_half_ps,
                None,
            )
        }
        SpreadFigure::Unknown => (LatencyState::Unknown, 0, None),
        SpreadFigure::NotAssessed(reason) => (LatencyState::NotAssessed, 0, Some(reason.clone())),
    };
    let differs = if matches!(draft.figure, SpreadFigure::Exact)
        && !draft.slow_path.is_empty()
        && !draft.fast_path.is_empty()
    {
        differences(
            &describe.contributions_with(instances, &draft.slow_path, draft.slowest),
            &describe.contributions_with(instances, &draft.fast_path, false),
        )
    } else {
        Vec::new()
    };
    let worst_ps = ceil_ps(worst_half_ps);
    let margin_ps = (state == LatencyState::OverBound || state == LatencyState::WithinBound)
        .then(|| cap.and_then(|cap| i64::try_from(i128::from(cap) - i128::from(worst_ps)).ok()))
        .flatten();
    Spread {
        state,
        max_ps: cap,
        worst_half_ps,
        worst_ps,
        margin_ps,
        slow: pair(draft.slow).unwrap_or_default(),
        fast: pair(draft.fast),
        switch_crossings: draft.crossings,
        slow_path,
        fast_path,
        differs,
        groups: draft.groups,
        unstated: draft.unstated,
        reason,
    }
}

/// The persisted domain, with each class's contributions named.
fn finish(describe: &Describe<'_>, instances: &Instances, draft: DomainDraft<'_>) -> LatencyDomain {
    let graph = describe.graph;
    let worst_ps = ceil_ps(draft.worst_half_ps);
    let unstated_reachable = !draft.unstated.is_empty();
    let state = match draft.cap {
        Some(cap) => state_of(draft.worst_half_ps, cap, unstated_reachable),
        None if unstated_reachable => LatencyState::Unknown,
        None => LatencyState::WithinBound,
    };
    let margin_ps = draft
        .cap
        .filter(|_| state != LatencyState::Unknown)
        .and_then(|cap| i64::try_from(i128::from(cap) - i128::from(worst_ps)).ok());
    // The class of the furthest pair leads, then the others by worst latency.
    let furthest_key = (draft.classes.iter())
        .find(|(_, class)| {
            class.worst_half_ps == draft.worst_half_ps
                && class.worst_path.first().copied() == Some(draft.furthest.0)
                && class.worst_path.last().copied() == Some(draft.furthest.1)
                || class.worst_path.first().copied() == Some(draft.furthest.1)
                    && class.worst_path.last().copied() == Some(draft.furthest.0)
                    && class.worst_half_ps == draft.worst_half_ps
        })
        .map(|(key, _)| key.clone());
    let mut classes: Vec<(bool, Vec<LatencyStep>, ClassDraft)> = draft
        .classes
        .into_iter()
        .map(|(key, class)| (Some(&key) != furthest_key.as_ref(), key, class))
        .collect();
    classes.sort_by(|a, b| {
        (a.0, std::cmp::Reverse(a.2.worst_half_ps), &a.1).cmp(&(
            b.0,
            std::cmp::Reverse(b.2.worst_half_ps),
            &b.1,
        ))
    });
    let classes: Vec<LatencyClass> = classes
        .into_iter()
        .map(|(_, path, class)| {
            let first = *class.worst_path.first().expect("a class has a path");
            let last = *class.worst_path.last().expect("a class has a path");
            LatencyClass {
                path,
                pairs: class.pairs,
                worst_half_ps: class.worst_half_ps,
                worst_ps: ceil_ps(class.worst_half_ps),
                worst_pair: (graph.path(first).to_owned(), graph.path(last).to_owned()),
                contributions: describe.contributions(instances, &class.worst_path),
            }
        })
        .collect();
    let furthest = classes.first().map_or_else(
        || {
            let name = graph.path(draft.furthest.0).to_owned();
            (name.clone(), name)
        },
        |class| class.worst_pair.clone(),
    );
    LatencyDomain {
        domain: draft.bound.scope.clone(),
        origins: draft.bound.origins.clone(),
        bounded: draft.cap.is_some(),
        max_ps: draft.cap.unwrap_or(0),
        terminals: draft.terminals,
        instances: 1,
        state,
        exact: draft.unstated.is_empty(),
        worst_half_ps: draft.worst_half_ps,
        worst_ps,
        furthest,
        margin_ps,
        classes,
        unstated: draft.unstated,
        path_spread: Some(spread_of(
            describe,
            instances,
            draft.path_spread,
            draft.path_cap,
        )),
        pair_spread: Some(spread_of(
            describe,
            instances,
            draft.pair_spread,
            draft.pair_cap,
        )),
    }
}

/// One path class of a domain as the per-term fold gives it (RT-ARCH-814 step 4b.6-1e): the pair
/// by name, no path.
#[derive(Clone)]
pub(crate) struct FoldClass {
    pub path: Vec<LatencyStep>,
    pub pairs: u64,
    pub worst_half_ps: u64,
    /// The worst pair, oriented as the class's steps read.
    pub worst_pair: (String, String),
    /// Whether the class's steps read the pair's path backwards (the pair is then named in the
    /// order of the steps, and the path is walked from the other name).
    pub flip: bool,
    /// What each component contributes along the worst pair's path, in the order the steps read
    /// (filled by the reported paths, step 4b.6-1f).
    pub contributions: Vec<LatencyContribution>,
}

/// A spread as the per-term fold gives it, before it is set against its bound.
#[derive(Clone)]
pub(crate) enum FoldSpread {
    Exact {
        worst_half_ps: u64,
        slow: Option<(String, String)>,
        fast: Option<(String, String)>,
        crossings: Option<u32>,
        groups: Vec<PairGroup>,
        /// The steps of the slow and of the fast path, and where they differ (filled by the
        /// reported paths, step 4b.6-1f).
        slow_path: Vec<LatencyStep>,
        fast_path: Vec<LatencyStep>,
        differs: Vec<SpreadDifference>,
    },
    /// A figure on a minimum-hop path of the first marked pair is unstated: the pair, the slowest
    /// and the fastest of its minimum-hop paths (filled by the reported paths), and the unstated
    /// figures on the minimum-hop paths of every marked pair (filled by the caller).
    Unknown {
        slow: Option<(String, String)>,
        slow_path: Vec<LatencyStep>,
        fast_path: Vec<LatencyStep>,
        unstated: Vec<LatencyUnstated>,
    },
    NotAssessed(String),
}

/// The tally of one domain the per-term fold made: the inputs of [`finish_fold`], which are what
/// `finish` reads of the flat tally except the paths (the paths are RT-ARCH-814 step 4b.6-1f).
#[derive(Clone)]
pub(crate) struct FoldTally {
    pub scope: String,
    pub origins: String,
    pub cap: Option<u64>,
    pub path_cap: Option<u64>,
    pub pair_cap: Option<u64>,
    pub terminals: u64,
    pub worst_half_ps: u64,
    pub furthest: (String, String),
    /// In the order of the path keys.
    pub classes: Vec<FoldClass>,
    /// The unstated figures the domain reaches (filled by the caller, which names the instances).
    pub unstated: Vec<LatencyUnstated>,
    pub path_spread: FoldSpread,
    pub pair_spread: FoldSpread,
}

fn fold_spread(
    spread: FoldSpread,
    cap: Option<u64>,
    domain_unstated: &[LatencyUnstated],
    pair_spread: bool,
) -> Spread {
    let mut unstated = Vec::new();
    let (state, worst_half_ps, reason, slow, fast, crossings, groups, paths) = match spread {
        // The pair spread of a domain that reaches an unstated figure reads none: it is unknown
        // and names the figures of the whole domain, with no pair.
        _ if pair_spread && !domain_unstated.is_empty() => {
            unstated = domain_unstated.to_vec();
            (
                LatencyState::Unknown,
                0,
                None,
                None,
                None,
                None,
                Vec::new(),
                (Vec::new(), Vec::new(), Vec::new()),
            )
        }
        FoldSpread::Unknown {
            slow,
            slow_path,
            fast_path,
            unstated: marked,
        } => {
            unstated = marked;
            (
                LatencyState::Unknown,
                0,
                None,
                slow,
                None,
                None,
                Vec::new(),
                (slow_path, fast_path, Vec::new()),
            )
        }
        FoldSpread::Exact {
            worst_half_ps,
            slow,
            fast,
            crossings,
            groups,
            slow_path,
            fast_path,
            differs,
        } => {
            let over = cap.is_some_and(|cap| worst_half_ps > cap.saturating_mul(HALVES_PER_PS));
            (
                if over {
                    LatencyState::OverBound
                } else {
                    LatencyState::WithinBound
                },
                worst_half_ps,
                None,
                slow,
                fast,
                crossings,
                groups,
                (slow_path, fast_path, differs),
            )
        }
        FoldSpread::NotAssessed(reason) => (
            LatencyState::NotAssessed,
            0,
            Some(reason),
            None,
            None,
            None,
            Vec::new(),
            (Vec::new(), Vec::new(), Vec::new()),
        ),
    };
    let worst_ps = ceil_ps(worst_half_ps);
    let margin_ps = (state == LatencyState::OverBound || state == LatencyState::WithinBound)
        .then(|| cap.and_then(|cap| i64::try_from(i128::from(cap) - i128::from(worst_ps)).ok()))
        .flatten();
    Spread {
        state,
        max_ps: cap,
        worst_half_ps,
        worst_ps,
        margin_ps,
        slow: slow.unwrap_or_default(),
        fast,
        switch_crossings: crossings,
        slow_path: paths.0,
        fast_path: paths.1,
        differs: paths.2,
        groups,
        unstated,
        reason,
    }
}

/// The persisted domain of a fold tally, as `finish` writes it. The paths are what the tally holds: empty until the reported paths
/// (`build::reported_paths`) have filled them.
pub(crate) fn finish_fold(tally: FoldTally) -> LatencyDomain {
    let worst_ps = ceil_ps(tally.worst_half_ps);
    let state = match tally.cap {
        Some(cap) => state_of(tally.worst_half_ps, cap, !tally.unstated.is_empty()),
        None if !tally.unstated.is_empty() => LatencyState::Unknown,
        None => LatencyState::WithinBound,
    };
    let margin_ps = tally
        .cap
        .filter(|_| state != LatencyState::Unknown)
        .and_then(|cap| i64::try_from(i128::from(cap) - i128::from(worst_ps)).ok());
    let furthest = &tally.furthest;
    let furthest_key = tally
        .classes
        .iter()
        .find(|class| {
            class.worst_half_ps == tally.worst_half_ps
                && (class.worst_pair == *furthest
                    || (class.worst_pair.0 == furthest.1 && class.worst_pair.1 == furthest.0))
        })
        .map(|class| class.path.clone());
    let mut classes: Vec<(bool, FoldClass)> = tally
        .classes
        .into_iter()
        .map(|class| (Some(&class.path) != furthest_key.as_ref(), class))
        .collect();
    classes.sort_by(|a, b| {
        (a.0, std::cmp::Reverse(a.1.worst_half_ps), &a.1.path).cmp(&(
            b.0,
            std::cmp::Reverse(b.1.worst_half_ps),
            &b.1.path,
        ))
    });
    let classes: Vec<LatencyClass> = classes
        .into_iter()
        .map(|(_, class)| LatencyClass {
            path: class.path,
            pairs: class.pairs,
            worst_half_ps: class.worst_half_ps,
            worst_ps: ceil_ps(class.worst_half_ps),
            worst_pair: class.worst_pair,
            contributions: class.contributions,
        })
        .collect();
    let furthest = classes.first().map_or_else(
        || (tally.furthest.0.clone(), tally.furthest.0.clone()),
        |class| class.worst_pair.clone(),
    );
    LatencyDomain {
        domain: tally.scope,
        origins: tally.origins,
        bounded: tally.cap.is_some(),
        max_ps: tally.cap.unwrap_or(0),
        terminals: tally.terminals,
        instances: 1,
        state,
        exact: tally.unstated.is_empty(),
        worst_half_ps: tally.worst_half_ps,
        worst_ps,
        furthest,
        margin_ps,
        classes,
        path_spread: Some(fold_spread(
            tally.path_spread,
            tally.path_cap,
            &tally.unstated,
            false,
        )),
        pair_spread: Some(fold_spread(
            tally.pair_spread,
            tally.pair_cap,
            &tally.unstated,
            true,
        )),
        unstated: tally.unstated,
    }
}

#[cfg(test)]
#[path = "verilog_latency_fold_tests.rs"]
mod fold_tests;

#[path = "verilog_latency_paths.rs"]
pub(crate) mod paths;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cable_delay_rounds_up_to_the_picosecond_and_is_kept_in_halves() {
        // 1 m at 5000 ps/m is exactly 5000 ps.
        assert_eq!(propagation_half_ps(1_000_000_000, 5_000).unwrap(), 10_000);
        // One nanometer more costs one more picosecond, never zero or a half.
        assert_eq!(propagation_half_ps(1_000_000_001, 5_000).unwrap(), 10_002);
        // 1 mm at 5 ps/m is 0.005 ps: one picosecond.
        assert_eq!(propagation_half_ps(1_000_000, 5).unwrap(), 2);
        assert_eq!(propagation_half_ps(0, 5_000).unwrap(), 0);
        assert!(propagation_half_ps(u64::MAX, u64::MAX).is_err());
    }

    /// One edge of a synthetic graph.
    #[derive(Clone)]
    struct Wire {
        a: u32,
        b: u32,
        kind: EdgeKind,
        weight: u64,
        unstated: bool,
        steps: Vec<LatencyStep>,
    }

    fn cable_step(name: &str) -> LatencyStep {
        LatencyStep {
            kind: LatencyStepKind::Cable,
            specification: name.to_owned(),
        }
    }

    /// A synthetic graph: vertex `i` is `d{i}/p`, so every vertex is a device of its own.
    struct Net {
        vertices: u32,
        wires: Vec<Wire>,
    }

    impl Net {
        fn new(vertices: u32) -> Self {
            Self {
                vertices,
                wires: Vec::new(),
            }
        }

        fn cable(&mut self, a: u32, b: u32, weight: u64, step: &str) -> &mut Self {
            self.wires.push(Wire {
                a,
                b,
                kind: EdgeKind::Cable(0),
                weight,
                unstated: false,
                steps: vec![cable_step(step)],
            });
            self
        }

        fn forwarding(&mut self, port: u32, hub: u32, weight: u64) -> &mut Self {
            self.wires.push(Wire {
                a: port,
                b: hub,
                kind: EdgeKind::Forwarding,
                weight,
                unstated: false,
                steps: Vec::new(),
            });
            self
        }

        fn internal(&mut self, a: u32, b: u32, weight: u64, unstated: bool) -> &mut Self {
            self.wires.push(Wire {
                a,
                b,
                kind: EdgeKind::InternalLink,
                weight,
                unstated,
                steps: Vec::new(),
            });
            self
        }
    }

    /// What one run of both tallies found.
    #[derive(Debug)]
    struct Found {
        anchors: u64,
        pairs: u64,
        error: Option<String>,
        marked: bool,
    }

    /// Run the anchored tally and the per-terminal reference on `net` and require them equal.
    fn check(net: &Net, terminals: &[u32], budget: u64) -> Found {
        let paths: Vec<String> = (0..net.vertices).map(|i| format!("d{i}/p")).collect();
        let edges: Vec<(u32, u32, EdgeKind)> = net
            .wires
            .iter()
            .map(|wire| (wire.a, wire.b, wire.kind))
            .collect();
        let mut graph = HopGraph::synthetic(&paths, &edges);
        let mut figures = Figures {
            list: Vec::new(),
            intern: HashMap::new(),
            connection: Vec::new(),
            edge: Vec::new(),
            gap_edges: Vec::new(),
            unstated: Vec::new(),
        };
        for (at, wire) in net.wires.iter().enumerate() {
            figures.list.push(Arc::new(Figure {
                lower: wire.weight,
                gaps: if wire.unstated {
                    vec![Gap {
                        component: format!("gap{at}"),
                        term: "latency",
                    }]
                } else {
                    Vec::new()
                },
                steps: wire.steps.clone(),
                ..Default::default()
            }));
            figures.edge.push(at as u32);
            figures.unstated.push(wire.unstated);
            if wire.unstated {
                figures.gap_edges.push(at as u32);
            }
        }
        graph.set_edge_weights(&figures.lower_bounds());
        graph.set_edge_marks(&figures.unstated_edges());
        let components = BoundComponents::new();
        let configurations = BTreeMap::new();
        let inputs = LatencyInputs {
            components: &components,
            configurations: &configurations,
            mode: ConstraintMode::Strict,
        };
        let fabric = fabric_model::FabricDef::default();
        let describe = Describe::flat(&graph, &figures, &inputs, &fabric);
        let bound = Bound::synthetic("net");
        let fast = tally(&graph, &figures, &describe, &bound, terminals, budget);
        let reference = tally_per_terminal(&graph, &figures, &describe, &bound, terminals, budget);
        assert_same(&fast, &reference);
        let anchors = anchor_count(&graph, terminals);
        match fast {
            Ok(draft) => Found {
                anchors,
                pairs: draft.classes.values().map(|class| class.pairs).sum(),
                error: None,
                marked: matches!(draft.path_spread.figure, SpreadFigure::Unknown),
            },
            Err(error) => Found {
                anchors,
                pairs: 0,
                error: Some(error.to_string()),
                marked: false,
            },
        }
    }

    const NO_LIMIT: u64 = u64::MAX;

    /// Two leaf hubs (0, 1) joined to two spine hubs (2, 3), and per leaf `per_leaf` terminals,
    /// each through a port vertex of two neighbours (a chain of one non-terminal vertex).
    fn leaf_spine(per_leaf: u32) -> (Net, Vec<u32>) {
        let mut net = Net::new(4 + 2 * 2 * per_leaf);
        let mut terminals = Vec::new();
        for spine in [2, 3] {
            for leaf in [0, 1] {
                net.forwarding(spine, leaf, 5);
            }
        }
        let mut next = 4;
        for leaf in [0, 1] {
            for k in 0..per_leaf {
                let (port, terminal) = (next, next + 1);
                next += 2;
                net.forwarding(port, leaf, 3);
                net.cable(terminal, port, 10 + u64::from(k), "fibre");
                terminals.push(terminal);
            }
        }
        (net, terminals)
    }

    #[test]
    fn a_terminal_chain_through_a_port_contracts_to_its_leaf_hub() {
        let (net, terminals) = leaf_spine(3);
        let found = check(&net, &terminals, NO_LIMIT);
        assert_eq!(found.error, None);
        // Six terminals on two hubs: two anchors, the hubs.
        assert_eq!(found.anchors, 2);
        assert_eq!(found.pairs, 15);
    }

    #[test]
    fn a_terminal_directly_on_a_hub_has_a_chain_of_length_zero() {
        // Terminals 4 and 5 hang straight on hub 0, 6 on hub 1; the hubs joined by two spines.
        let mut net = Net::new(7);
        for spine in [2, 3] {
            for leaf in [0, 1] {
                net.cable(spine, leaf, 7, "trunk");
            }
        }
        net.cable(4, 0, 2, "drop")
            .cable(5, 0, 2, "drop")
            .cable(6, 1, 9, "drop");
        let found = check(&net, &[4, 5, 6], NO_LIMIT);
        assert_eq!(found.error, None);
        assert_eq!(found.anchors, 2);
        assert_eq!(found.pairs, 3);
    }

    #[test]
    fn a_chain_through_two_non_terminal_vertices_and_parallel_edges_of_different_weights() {
        // Terminal 6 - 4 - 5 - hub 0; parallel edges on the first step (weights 3 and 8) and on
        // the last (a tie). Terminal 7 hangs on hub 1 with parallel edges of two weights.
        let mut net = Net::new(8);
        for spine in [2, 3] {
            for leaf in [0, 1] {
                net.forwarding(spine, leaf, 4);
            }
        }
        net.cable(6, 4, 3, "a").cable(6, 4, 8, "b");
        net.cable(4, 5, 6, "c");
        net.cable(5, 0, 1, "d").cable(5, 0, 1, "d");
        net.cable(7, 1, 2, "e").cable(7, 1, 5, "e");
        let found = check(&net, &[6, 7], NO_LIMIT);
        assert_eq!(found.error, None);
        assert_eq!(found.anchors, 2);
        // The same pair the other way round: the terminals interleave the other way by index.
        check(&net, &[7, 6], NO_LIMIT);
    }

    #[test]
    fn two_terminals_on_one_anchor_and_a_terminal_next_to_a_terminal() {
        // 4 and 5 on hub 0 through chains of different weight; 6 and 7 are adjacent terminals
        // (no contraction, and each has two neighbours); 8 hangs on hub 1.
        let mut net = Net::new(9);
        for spine in [2, 3] {
            for leaf in [0, 1] {
                net.cable(spine, leaf, 4, "trunk");
            }
        }
        net.cable(4, 0, 1, "x")
            .cable(5, 0, 2, "x")
            .cable(6, 7, 3, "y");
        net.cable(6, 1, 4, "z")
            .cable(7, 0, 5, "z")
            .cable(8, 1, 6, "w");
        let found = check(&net, &[4, 5, 6, 7, 8], NO_LIMIT);
        assert_eq!(found.error, None);
        // Hubs 0 and 1 anchor 4, 5 and 8; 6 and 7 are their own anchors.
        assert_eq!(found.anchors, 4);
    }

    #[test]
    fn an_unstated_figure_on_a_chain_edge_marks_the_pairs_and_the_unstated_union() {
        let mut net = Net::new(8);
        for spine in [2, 3] {
            for leaf in [0, 1] {
                net.forwarding(spine, leaf, 4);
            }
        }
        // 4 - 5 - hub 0 with the first step unstated; 6 - 7 - hub 1 stated.
        net.internal(4, 5, 0, true).forwarding(5, 0, 3);
        net.cable(6, 7, 2, "s").forwarding(7, 1, 3);
        let found = check(&net, &[4, 6], NO_LIMIT);
        assert_eq!(found.error, None);
        assert!(found.marked, "{found:?}");
        // The unstated figure on an edge no minimum-hop path between the terminals uses.
        let mut net = Net::new(8);
        for spine in [2, 3] {
            for leaf in [0, 1] {
                net.forwarding(spine, leaf, 4);
            }
        }
        net.cable(4, 0, 1, "s")
            .cable(6, 1, 1, "s")
            .internal(2, 3, 1, true);
        let found = check(&net, &[4, 6], NO_LIMIT);
        assert!(!found.marked, "{found:?}");
    }

    #[test]
    fn equal_latency_paths_break_ties_as_the_flat_search_does() {
        // A square of four hubs with equal weights: two equal paths between opposite corners.
        let mut net = Net::new(12);
        for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
            net.cable(a, b, 5, "side");
        }
        // Terminals in an order that interleaves the groups by index.
        for (terminal, hub) in [
            (4, 0),
            (5, 2),
            (6, 0),
            (7, 2),
            (8, 1),
            (9, 3),
            (10, 1),
            (11, 3),
        ] {
            net.cable(terminal, hub, 2, "drop");
        }
        let found = check(&net, &[4, 5, 6, 7, 8, 9, 10, 11], NO_LIMIT);
        assert_eq!(found.error, None);
        assert_eq!(found.pairs, 28);
    }

    #[test]
    fn the_first_unreachable_pair_in_terminal_order_is_named() {
        let mut net = Net::new(8);
        for spine in [2, 3] {
            for leaf in [0, 1] {
                net.cable(spine, leaf, 4, "trunk");
            }
        }
        net.cable(4, 0, 1, "d").cable(5, 1, 1, "d");
        // 6 and 7 form a component of their own.
        net.cable(6, 7, 1, "d");
        let found = check(&net, &[4, 6, 5, 7], NO_LIMIT);
        assert!(found.error.is_some_and(|e| e.contains("are unreachable")));
    }

    #[test]
    fn the_budget_counts_anchors_and_over_it_the_path_spread_is_not_assessed() {
        let (net, terminals) = leaf_spine(4);
        // 8 terminals on 2 anchors, 20 edges: the cost is 40.
        check(&net, &terminals, 40);
        check(&net, &terminals, 39);
    }

    /// A small deterministic generator.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// A random graph of hubs, chains of two-neighbour vertices hanging off them with terminals at
    /// their ends, terminals of other shapes, parallel edges, ties and unstated figures, its
    /// vertices numbered in random order.
    fn random_net(rng: &mut Rng) -> (Net, Vec<u32>) {
        // (from, to, kind, weight, unstated, step)
        type Row = (u32, u32, u8, u64, bool, u8);
        let mut edges: Vec<Row> = Vec::new();
        let mut vertices = 0u32;
        fn wire(edges: &mut Vec<Row>, rng: &mut Rng, a: u32, b: u32) {
            let copies = if rng.below(5) == 0 { 2 } else { 1 };
            for _ in 0..copies {
                let unstated = rng.below(14) == 0;
                edges.push((
                    a,
                    b,
                    rng.below(3) as u8,
                    rng.below(4),
                    unstated,
                    rng.below(3) as u8,
                ));
            }
        }
        let mut vertex = || {
            vertices += 1;
            vertices - 1
        };
        let hubs: Vec<u32> = (0..3 + rng.below(4)).map(|_| vertex()).collect();
        for at in 0..hubs.len() {
            wire(&mut edges, rng, hubs[at], hubs[(at + 1) % hubs.len()]);
        }
        for _ in 0..rng.below(4) {
            let (a, b) = (rng.below(hubs.len() as u64), rng.below(hubs.len() as u64));
            if a != b {
                wire(&mut edges, rng, hubs[a as usize], hubs[b as usize]);
            }
        }
        let mut terminals: Vec<u32> = Vec::new();
        for _ in 0..2 + rng.below(9) {
            let hub = hubs[rng.below(hubs.len() as u64) as usize];
            match rng.below(8) {
                // Two neighbours: its own anchor.
                0 => {
                    let t = vertex();
                    let other = hubs[rng.below(hubs.len() as u64) as usize];
                    wire(&mut edges, rng, t, hub);
                    wire(&mut edges, rng, t, other);
                    terminals.push(t);
                }
                // Next to another terminal.
                1 if !terminals.is_empty() => {
                    let t = vertex();
                    let near = terminals[rng.below(terminals.len() as u64) as usize];
                    wire(&mut edges, rng, t, near);
                    terminals.push(t);
                }
                _ => {
                    let mut at = hub;
                    for _ in 0..rng.below(4) {
                        let step = vertex();
                        wire(&mut edges, rng, at, step);
                        at = step;
                    }
                    let t = vertex();
                    wire(&mut edges, rng, at, t);
                    terminals.push(t);
                }
            }
        }
        // Number the vertices in random order.
        let mut order: Vec<u32> = (0..vertices).collect();
        for at in (1..order.len()).rev() {
            order.swap(at, rng.below(at as u64 + 1) as usize);
        }
        let mut net = Net::new(vertices);
        let steps = ["s0", "s1", "s2"];
        for (a, b, kind, weight, unstated, step) in edges {
            let (a, b) = (order[a as usize], order[b as usize]);
            let (a, b) = if rng.below(2) == 0 { (a, b) } else { (b, a) };
            let (kind, unstated) = match kind {
                0 => (EdgeKind::Cable(0), false),
                1 => (EdgeKind::Forwarding, false),
                _ => (EdgeKind::InternalLink, unstated),
            };
            net.wires.push(Wire {
                a,
                b,
                kind,
                weight,
                unstated,
                steps: if kind == EdgeKind::Forwarding {
                    Vec::new()
                } else {
                    vec![cable_step(steps[step as usize])]
                },
            });
        }
        let mut terminals: Vec<u32> = terminals.iter().map(|&t| order[t as usize]).collect();
        for at in (1..terminals.len()).rev() {
            terminals.swap(at, rng.below(at as u64 + 1) as usize);
        }
        (net, terminals)
    }

    #[test]
    fn the_anchored_tally_equals_the_per_terminal_tally_on_random_graphs() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let (mut contracted, mut marked) = (0, 0);
        for round in 0..4000 {
            let (net, terminals) = random_net(&mut rng);
            let budget = if round % 7 == 0 { 30 } else { NO_LIMIT };
            let found = check(&net, &terminals, budget);
            contracted += u32::from(found.anchors < terminals.len() as u64);
            marked += u32::from(found.marked);
        }
        // The sweep must reach the shapes it is for.
        assert!(contracted > 1000, "{contracted}");
        assert!(marked > 100, "{marked}");
    }

    #[test]
    fn a_lower_bound_over_the_bound_is_over_even_when_a_figure_is_unstated() {
        // Bound 100 ps is 200 half-picoseconds.
        assert_eq!(state_of(200, 100, false), LatencyState::WithinBound);
        assert_eq!(state_of(201, 100, false), LatencyState::OverBound);
        assert_eq!(state_of(201, 100, true), LatencyState::OverBound);
        // Not over, with an unstated figure on a reached edge: unknown, never within.
        assert_eq!(state_of(200, 100, true), LatencyState::Unknown);
        assert_eq!(state_of(0, 100, true), LatencyState::Unknown);
    }
}
