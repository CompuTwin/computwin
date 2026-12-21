//! The reported paths of a certified domain, from ancestor subgraphs (RT-ARCH-814 step 4b.6-1f).
//!
//! The fold of [`super::latency_fold`] names the pairs of terminals whose paths the flat check
//! reports: each class's worst pair, the crossing groups' least and most pairs and the path
//! spread's pair. For each pair `x`, `y` this builds the ancestor subgraph of
//! [`crate::verilog_latency::paths`] (L4 is in its doc comment) and runs the flat path functions on
//! it:
//!
//! * the terminal chains are the lanes of `x` and `y` (`wiring::lane_path`), ending at a port of
//!   an anchor hub;
//! * a certified domain (L5) has every shortest and every minimum-hop path between two different
//!   anchors through a common neighbour, so the subgraph holds, for each hub that both anchors
//!   have a lane to, those lanes with their ports and the hub's crossbar: a superset of the
//!   vertices on those paths, which L4 allows;
//! * the vertices are keyed by [`FlatVertexKey`] and the edges by the flat emission order (strands
//!   before the crossbar's forwarding edges, the forwarding edges by the crossbar's key and the
//!   slot of the port), so the order the flat functions break ties in is the flat one, not the
//!   order this builder meets the lanes in.
//!
//! A link is read in the direction it is walked (from the lane's start), with the figure of that
//! orientation, so no flat connection is needed to give a source and a destination.
use super::figures::{ForwardingFigures, LinkFigures, Orientation};
use super::flat_order::{FlatVertexKey, VertexKey, VertexOrder};
use super::path_classes::Classifier;
use super::paths::FlatLink;
use super::skeleton::strands_of;
use super::wiring::{lane_path, render_chain, render_terminal, Locator, Pinned, Step, Structure};
#[path = "reported_paths/physical_domain.rs"]
pub(super) mod physical_domain;
#[path = "reported_paths/weighted_fabric.rs"]
pub(super) mod weighted_fabric;
use weighted_fabric::WeightedFabric;

use super::{BuildCx, LocalCell};
use crate::verilog_latency::paths::{Ancestors, Mini, Wire, WireKind};
use crate::verilog_latency::Gap;
use crate::verilog_latency::{differences, Figure, FoldSpread, FoldTally};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::latency::{LatencyContribution, LatencyStep};
use fabric_model::normalized::TermKey;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

/// One lane out of a device's port: where it leads, with the figure read from the port.
struct Lane {
    from: String,
    from_end: (TermKey, u32),
    to: String,
    to_owner: String,
    to_end: (TermKey, u32),
    end_modes: (String, String),
    figure: Arc<Figure>,
    strands: u32,
    instances: Vec<String>,
    /// Whether the start of the lane is the first end of its cable (the flat connection's source
    /// when the lane is one cable).
    from_first_end: bool,
}

/// The lanes of one device, grouped by the device at the far end.
type HubLanes = BTreeMap<String, Vec<Lane>>;

type Order = (u8, Option<VertexKey>, u32, usize);

/// What builds the ancestor subgraphs of a design. Shared by the domains.
struct PlacedModes {
    stored: crate::model_store::StoredModel,
    plan: crate::term_graph::folds::AuthoredClausePlan,
    resolved: super::path_classes::ResolvedLinkModes,
    cache: Mutex<HashMap<(TermKey, usize), Vec<crate::term_graph::folds::AuthoredClauseEntry>>>,
}

pub struct Reporter<'r, 'a, 'b> {
    cx: &'r BuildCx<'b>,
    root: TermKey,
    locator: Locator<'r, 'b>,
    order: Arc<VertexOrder>,
    view: bool,
    classifier: &'r Classifier<'a, 'b>,
    links: &'r LinkFigures<'r, 'a, 'b>,
    forwarding: &'r ForwardingFigures<'r, 'a, 'b>,
    objectives: &'r [String],
    model: Option<&'r fabric_model::normalized::Model>,
    placed_modes: std::sync::OnceLock<Result<PlacedModes, String>>,
    hubs: Mutex<HashMap<String, Arc<HubLanes>>>,
}

/// Run `f` with a reporter over `cx`.
pub fn with_reporter<T>(
    cx: &BuildCx<'_>,
    f: impl FnOnce(&Reporter<'_, '_, '_>) -> Result<T>,
) -> Result<T> {
    with_reporter_objectives(cx, None, &[], f)
}

fn with_reporter_objectives<T>(
    cx: &BuildCx<'_>,
    model: Option<&fabric_model::normalized::Model>,
    objectives: &[String],
    f: impl FnOnce(&Reporter<'_, '_, '_>) -> Result<T>,
) -> Result<T> {
    let classifier = Classifier::new(cx)?;
    let links = LinkFigures::new(&classifier);
    let forwarding = ForwardingFigures::new(&classifier);
    let view = super::internal::has_topology_view(cx)?;
    let reporter = Reporter {
        cx,
        root: cx.ids().root(),
        locator: Locator::new(cx),
        order: cx.get::<FlatVertexKey>(super::constraints::Whole)?,
        view,
        classifier: &classifier,
        links: &links,
        forwarding: &forwarding,
        objectives,
        model,
        placed_modes: Default::default(),
        hubs: Mutex::new(HashMap::new()),
    };
    f(&reporter)
}

fn owner_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(owner, _)| owner)
}

struct Builder<'x, 'r, 'a, 'b> {
    rep: &'x Reporter<'r, 'a, 'b>,
    index: HashMap<String, usize>,
    vertices: Vec<(VertexKey, String, String)>,
    wires: Vec<Wire<Order>>,
    forwarded: std::collections::HashSet<(usize, usize)>,
    /// Vertices inside a composite switch are being added (they have no flat order key of their own).
    in_composite: bool,
}

impl<'x, 'r, 'a, 'b> Builder<'x, 'r, 'a, 'b> {
    fn new(rep: &'x Reporter<'r, 'a, 'b>) -> Self {
        Self {
            rep,
            index: HashMap::new(),
            vertices: Vec::new(),
            wires: Vec::new(),
            forwarded: Default::default(),
            in_composite: false,
        }
    }

    fn spec(&self, term: TermKey) -> String {
        self.rep
            .classifier
            .spec(term)
            .map_or(crate::verilog_optical::UNBOUND, |s| s.id.as_str())
            .to_owned()
    }

    fn vertex(&mut self, name: &str, term: TermKey) -> Result<usize> {
        if let Some(&at) = self.index.get(name) {
            return Ok(at);
        }
        let key = match self.rep.order.key(self.rep.cx, name, self.rep.view)? {
            Some(key) => key,
            // A vertex inside a modelled device (a composite switch's chip net, an internal link
            // port): after every port and crossbar, in the order it is met.
            None if self.in_composite => VertexKey::Internal {
                owner: owner_of(name).to_owned(),
                local: self.vertices.len() as u32,
            },
            None => bail!("{name} has no flat order key"),
        };
        let spec = self.spec(term);
        self.vertices.push((key, name.to_owned(), spec));
        self.index.insert(name.to_owned(), self.vertices.len() - 1);
        Ok(self.vertices.len() - 1)
    }

    /// The device of a path and its crossbar vertex.
    fn crossbar(&mut self, owner: &str, term: TermKey) -> Result<usize> {
        self.vertex(&format!("{owner}#crossbar"), term)
    }

    /// All strands of this lane have the same endpoints, cable instances and latency.
    /// One edge represents them in a path witness. Each distinct lane still contributes an edge.
    fn cable(&mut self, lane: &Lane, a: usize, b: usize) {
        let at = self.wires.len();
        self.wires.push(Wire {
            a,
            b,
            order: (0, None, 0, at),
            figure: Arc::clone(&lane.figure),
            kind: WireKind::Cable {
                instances: lane.instances.clone(),
            },
        });
    }

    fn internal(&mut self, a: usize, b: usize, figure: Arc<Figure>) {
        let at = self.wires.len();
        self.wires.push(Wire {
            a,
            b,
            order: (3, None, 0, at),
            figure,
            kind: WireKind::InternalLink,
        });
    }

    /// The forwarding edge of a port of a device whose crossbar is `crossbar`. Once per port.
    fn forward(
        &mut self,
        port: usize,
        crossbar: usize,
        end: (TermKey, u32),
        mode: &str,
    ) -> Result<()> {
        let slot = match &self.vertices[port].0 {
            VertexKey::Device { slot, .. } => *slot,
            other => bail!("the port {} has key {other:?}", self.vertices[port].1),
        };
        if !self.forwarded.insert((port, crossbar)) {
            return Ok(());
        }
        let key = self.vertices[crossbar].0.clone();
        self.wires.push(Wire {
            a: port,
            b: crossbar,
            order: (1, Some(key), slot, 0),
            figure: self.rep.forwarding.figure_with_mode(end, Some(mode)),
            kind: WireKind::Forwarding,
        });
        Ok(())
    }
}

impl Reporter<'_, '_, '_> {
    fn term_of(&self, chain: &[LocalCell]) -> TermKey {
        self.cx.term_at(self.root, chain)
    }

    fn modes(&self) -> Result<&PlacedModes> {
        self.placed_modes
            .get_or_init(|| self.mode_plan().map_err(|e| format!("{e:#}")))
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn mode_plan(&self) -> Result<PlacedModes> {
        let cx = self.cx;
        let model = match self.model {
            Some(model) => model.clone(),
            None => super::term_lower(cx)?,
        };
        let mut stored = crate::model_store::StoredModel::new(model)?;
        stored.bindings = crate::build::term_build::term_bindings(cx)?;
        let capture = if let Some(scoped) = cx.scoped() {
            crate::build::scoped::net_bindings::write(
                cx,
                scoped,
                &stored.model,
                &mut stored.graph,
            )?;
            Some(crate::build::scoped::evaluation_capture::from_evaluation(
                cx.design(),
                scoped,
                None,
                None,
                Default::default(),
            )?)
        } else {
            None
        };
        let plan = crate::term_graph::folds::authored_clause_plan(
            &stored,
            self.objectives,
            capture.as_ref(),
        )?;
        Ok(PlacedModes {
            stored,
            plan,
            resolved: self.placed_link_modes()?,
            cache: Default::default(),
        })
    }

    fn placed_link_modes(&self) -> Result<super::path_classes::ResolvedLinkModes> {
        let mut modes =
            super::bandwidth::resolved_link_modes_with_objectives(self.cx, Some(self.objectives))?;
        let Some(evaluated) = self.cx.scoped() else {
            return Ok(modes);
        };
        let passive = if self.objectives.is_empty()
            && super::passive_requirements::scoped_unranked_scope(
                &evaluated.root,
                evaluated
                    .scoped
                    .iter()
                    .map(|c| (c.obligation.kind, c.obligation.property)),
            ) {
            super::passive_requirements::scoped_unranked_source_choices(self.cx, &evaluated.root)?
        } else {
            None
        };
        let choices = match passive {
            Some(choices) => choices,
            None => {
                let mut choices = super::port_pools::CableChoices::default();
                super::specialize::fill_hard_cable_modes(
                    self.cx,
                    evaluated,
                    self.objectives,
                    &BTreeMap::new(),
                    &mut choices,
                )?;
                choices
            }
        };
        let groups = std::iter::once((self.root, choices.modes)).chain(
            choices
                .defaults
                .into_iter()
                .map(|group| (group.term, group.modes)),
        );
        for (owner, selected) in groups {
            for (name, mode) in selected {
                let location = super::constraints::resolve_from(self.cx, owner, &name)?
                    .context("the selected cable has no placed address")?;
                anyhow::ensure!(location.tail.is_empty(), "the selected cable is not a cell");
                let chain = location.chain.into_iter().map(|(_, cell)| cell).collect();
                modes
                    .cable_overrides
                    .entry((owner, chain))
                    .or_insert(mode.mode);
            }
        }
        Ok(modes)
    }

    /// The lane that leaves the terminal at `name` (a port path), with its figure and the names
    /// along it.
    fn lane_from(&self, start: &Pinned, from: &str) -> Result<Option<Lane>> {
        let Some(path) =
            lane_path(self.cx, start).with_context(|| format!("the lane path from {from}"))?
        else {
            return Ok(None);
        };
        self.lane_from_path(&path, from).map(Some)
    }

    fn lane_from_path(&self, path: &super::wiring::LanePath, from: &str) -> Result<Lane> {
        let flat = FlatLink::from_lane(self.cx, self.root, path);
        let instances: Vec<String> = path
            .steps
            .iter()
            .map(|s| match s {
                Step::Segment { cable, .. } => render_chain(self.cx, self.root, cable),
                Step::Crossing { panel, .. } => render_chain(self.cx, self.root, panel),
            })
            .collect();
        let sig = if let Some(sig) = self.links.resolved_sig(&flat) {
            sig
        } else {
            let modes = self.modes()?;
            let model = &modes.stored.model;
            let cables = path
                .cables()
                .map(|chain| (self.root, chain.clone()))
                .collect::<Vec<_>>();
            let clauses = crate::term_graph::folds::link_clauses_for_cables(
                &modes.plan,
                model,
                &super::routes::ModelSource::new(model, model),
                &cables,
                &mut modes.cache.lock().unwrap_or_else(|e| e.into_inner()),
            );
            let (from, to) = self
                .classifier
                .resolve_placed_modes(
                    self.cx,
                    self.root,
                    &flat,
                    path,
                    Some(&modes.resolved),
                    &clauses,
                    self.objectives,
                )
                .context("a lane's optic figure depends on an unproved cable mode")?;
            self.links.sig(&flat, Some((&from, &to)))
        };
        let figure = self.links.figure(&sig, Orientation::AsStored)?;
        let to = render_terminal(self.cx, self.root, &path.end)?;
        let strands = strands_of(self.cx, &flat)?;
        let from_first_end = match path.steps.first() {
            Some(Step::Segment { cable, from, .. }) => {
                let map = self
                    .cx
                    .get::<super::wiring::CableMap>(self.term_of(cable))?;
                map.as_ref()
                    .as_ref()
                    .is_none_or(|map| map.ends.first().is_none_or(|end| end.contains(from)))
            }
            _ => true,
        };
        Ok(Lane {
            from: from.to_owned(),
            from_end: flat.a,
            to_owner: owner_of(&to).to_owned(),
            to,
            to_end: flat.b,
            end_modes: (sig.from.1, sig.to.1),
            figure,
            strands,
            instances,
            from_first_end,
        })
    }

    fn pinned(&self, port: &str) -> Result<Pinned> {
        let (owner, tail) = port
            .rsplit_once('/')
            .with_context(|| format!("{port} is no terminal path"))?;
        let part = self.locator.locate(owner)?;
        self.locator.terminal(&part, tail)
    }

    /// Every lane out of the ports of the device at `owner`.
    fn hub(&self, owner: &str) -> Result<Arc<HubLanes>> {
        if let Some(found) = self
            .hubs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(owner)
        {
            return Ok(Arc::clone(found));
        }
        let part = self.locator.locate(owner)?;
        let term = self.term_of(&part);
        let info = self
            .order
            .device(term)
            .with_context(|| format!("{owner} is no device"))?;
        let mut tails: Vec<&String> = info.slots.keys().collect();
        tails.sort();
        let mut by_far = HubLanes::new();
        for tail in tails {
            let start = self.locator.terminal(&part, tail)?;
            let from = format!("{owner}/{tail}");
            if let Some(lane) = self.lane_from(&start, &from)? {
                by_far.entry(lane.to_owner.clone()).or_default().push(lane);
            }
        }
        let hub = Arc::new(by_far);
        self.hubs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(owner.to_owned(), Arc::clone(&hub));
        Ok(hub)
    }

    /// The graph inside a composite switch at `owner`: its ports reach their chips through
    /// internal edges, a chip's link ports reach the chip's net through forwarding edges, and an
    /// internal link is a device of its own between two chips, as the flat lowering emits them.
    fn composite_graph(&self, b: &mut Builder, owner: &str, term: TermKey) -> Result<()> {
        let steps = super::composite_steps::composite_steps(self.cx, term)?
            .context("a composite switch has its internal graph")?;
        b.in_composite = true;
        let internal = Arc::new(Figure {
            gaps: vec![Gap {
                component: super::composite_steps::INTERNAL_GAP.0.to_owned(),
                term: super::composite_steps::INTERNAL_GAP.1,
            }],
            steps: vec![super::composite_steps::internal_step()],
            ..Default::default()
        });
        let forward = |b: &mut Builder, port: usize, net: usize, end: (TermKey, u32)| {
            let at = b.wires.len();
            b.wires.push(Wire {
                a: port,
                b: net,
                order: (3, None, 0, at),
                figure: self.forwarding.figure(end),
                kind: WireKind::Forwarding,
            });
        };
        for (site, chip) in steps.chips.iter().enumerate() {
            let net = b.vertex(&format!("{owner}/{chip}#net"), steps.chip_terms[site])?;
            for port in &steps.ports[site] {
                let port = b.vertex(&format!("{owner}/{port}"), term)?;
                b.internal(port, net, Arc::clone(&internal));
            }
        }
        for link in &steps.links {
            let link_term = link.link_ends[0].0;
            let net = b.vertex(&format!("{owner}/{}#net", link.link), link_term)?;
            for end in 0..2 {
                let chip_term = link.chip_ends[end].0;
                let chip_net = b.vertex(&format!("{owner}/{}#net", link.chips[end]), chip_term)?;
                let chip_port = b.vertex(
                    &format!("{owner}/{}/{}", link.chips[end], link.chip_ports[end]),
                    chip_term,
                )?;
                let link_port = b.vertex(
                    &format!("{owner}/{}/{}", link.link, link.ports[end]),
                    link_term,
                )?;
                forward(b, chip_port, chip_net, link.chip_ends[end]);
                forward(b, link_port, net, link.link_ends[end]);
                b.internal(link_port, chip_port, Arc::clone(&internal));
            }
        }
        Ok(())
    }

    /// Replay the concrete alternatives between two plain crossbars. The
    /// caller proves that a two-chain middle strictly beats any longer route.
    pub(super) fn weighted_middle(
        &self,
        from: u32,
        to: u32,
        weight: u64,
    ) -> Result<Option<Vec<LatencyStep>>> {
        let from = super::skeleton::site_path(self.cx, u64::from(from))?;
        let to = super::skeleton::site_path(self.cx, u64::from(to))?;
        let (left, right) = (self.hub(&from)?, self.hub(&to)?);
        let mut b = Builder::new(self);
        let mut plain = BTreeSet::new();
        for (owner, first) in left.iter() {
            let Some(last) = right.get(owner) else {
                continue;
            };
            for lane in first.iter().chain(last) {
                weighted_fabric::check_lane(self, lane, &mut plain)?;
                weighted_fabric::add_lane(&mut b, lane, [false; 2])?;
            }
        }
        let mini = Ancestors {
            vertices: b.vertices,
            wires: b.wires,
        }
        .build();
        let (found, path) =
            mini.fastest_with_weight(&format!("{from}#crossbar"), &format!("{to}#crossbar"))?;
        if found != weight {
            return Ok(None);
        }
        let steps = mini.steps(&path, false);
        Ok(Some(steps[1..steps.len() - 1].to_vec()))
    }

    /// The ancestor subgraph of the pair `x`, `y` of terminals.
    fn mini(&self, x: &str, y: &str, fabric: Option<&WeightedFabric>) -> Result<Mini> {
        let mut b = Builder::new(self);
        let mut anchors: Vec<(String, TermKey, String)> = Vec::new();
        for name in [x, y] {
            let start = self.pinned(name)?;
            let lane = self
                .lane_from(&start, name)?
                .with_context(|| format!("the terminal {name} has no lane"))?;
            let term = lane.from_end.0;
            let far = b.vertex(&lane.to, lane.to_end.0)?;
            let near = b.vertex(name, term)?;
            b.cable(&lane, near, far);
            if lane.to == (if name == x { y } else { x }) {
                // A cable between two devices with no crossbar: the lane is the whole path.
                return Ok(Ancestors {
                    vertices: b.vertices,
                    wires: b.wires,
                }
                .build());
            }
            let owner = lane.to_owner;
            if super::hop_runs::composite_of(self.cx, lane.to_end.0)?.is_none() {
                let crossbar = b.crossbar(&owner, lane.to_end.0)?;
                b.forward(far, crossbar, lane.to_end, &lane.end_modes.1)?;
            }
            anchors.push((owner, lane.to_end.0, lane.to));
        }
        let (first, second) = (&anchors[0], &anchors[1]);
        if let Some(fabric) = fabric {
            fabric.include_witnesses(self, &mut b, &first.2, &second.2)?;
            return Ok(Ancestors {
                vertices: b.vertices,
                wires: b.wires,
            }
            .build());
        }
        if first.0 == second.0 && super::hop_runs::composite_of(self.cx, first.1)?.is_some() {
            // Two ports of one composite switch: the path is inside it.
            self.composite_graph(&mut b, &first.0, first.1)?;
            return Ok(Ancestors {
                vertices: b.vertices,
                wires: b.wires,
            }
            .build());
        }
        // The anchors of both ends are the devices the lanes lead to; a composite switch is no
        // crossbar: its internal graph is added once, whatever lane meets it.
        let mut composites: BTreeSet<String> = BTreeSet::new();
        for anchor in [first, second] {
            if super::hop_runs::composite_of(self.cx, anchor.1)?.is_some()
                && composites.insert(anchor.0.clone())
            {
                self.composite_graph(&mut b, &anchor.0, anchor.1)?;
            }
        }
        if first.0 != second.0 {
            let (lanes_x, lanes_y) = (self.hub(&first.0)?, self.hub(&second.0)?);
            // The flat witness order is direct lanes, then lanes through each shared hub.
            let via = lanes_x.iter().filter_map(|(owner, outward)| {
                if *owner == first.0 {
                    return None;
                }
                Some(outward.iter().chain(lanes_y.get(owner)?))
            });
            let direct = lanes_x.get(&second.0).into_iter().flatten();
            let mut lanes = direct.chain(via.flatten()).peekable();
            ensure!(
                lanes.peek().is_some(),
                "the anchors {} and {} share no neighbour",
                first.0,
                second.0
            );
            for lane in lanes {
                let here = b.vertex(&lane.from, lane.from_end.0)?;
                let there = b.vertex(&lane.to, lane.to_end.0)?;
                b.cable(lane, here, there);
                for (vertex, owner, end, mode) in [
                    (here, owner_of(&lane.from), lane.from_end, &lane.end_modes.0),
                    (
                        there,
                        lane.to_owner.as_str(),
                        lane.to_end,
                        &lane.end_modes.1,
                    ),
                ] {
                    if super::hop_runs::composite_of(self.cx, end.0)?.is_some() {
                        if composites.insert(owner.to_owned()) {
                            self.composite_graph(&mut b, owner, end.0)?;
                        }
                        continue;
                    }
                    let crossbar = b.crossbar(owner, end.0)?;
                    b.forward(vertex, crossbar, end, mode)?;
                }
            }
        }
        Ok(Ancestors {
            vertices: b.vertices,
            wires: b.wires,
        }
        .build())
    }
}

/// The unstated figures of a link, by `(component, term)`: those of its own figure (cables, panels,
/// optics: the figures of the connection), and those of the forwarding figure of its first and of
/// its second end (the figures of the devices).
#[derive(Debug, Clone, Default)]
pub(crate) struct LinkGaps {
    pub connection: Vec<(String, String)>,
    pub first_end: Vec<(String, String)>,
    pub second_end: Vec<(String, String)>,
    /// The terminal of the first (second) end, when that end is a port of a composite switch: it
    /// reaches its chip through an internal edge, so no forwarding figure is on it.
    pub first_port: Option<String>,
    pub second_port: Option<String>,
}

/// A lane out of a port of a device, as the unstated figures name it.
#[derive(Debug, Clone)]
pub(crate) struct LaneInfo {
    pub from: String,
    pub to: String,
    pub to_owner: String,
    pub gaps: Vec<(String, String)>,
    /// The instances of the cables and panels along the lane, in order.
    pub instances: Vec<String>,
    pub from_first_end: bool,
}

impl Reporter<'_, '_, '_> {
    /// The unstated figures of the link `link` of the path table.
    pub(crate) fn link_gaps(&self, link: u32) -> Result<LinkGaps> {
        let table = self
            .cx
            .get::<super::paths::PathSigs>(super::constraints::Whole)?;
        let sig = table.link_sig(link);
        let flat = super::paths::flat_of(&table, &sig);
        let sig = self
            .links
            .resolved_sig(&flat)
            .context("a lane's optic figure depends on an unproved cable mode")?;
        let figure = self.links.figure(&sig, Orientation::AsStored)?;
        let keys = |gaps: &[crate::verilog_latency::Gap]| -> Vec<(String, String)> {
            let mut out: Vec<(String, String)> = gaps
                .iter()
                .map(|g| (g.component.clone(), g.term.to_owned()))
                .collect();
            out.sort();
            out.dedup();
            out
        };
        let end =
            |end: (TermKey, u32), mode: &str| -> Result<(Vec<(String, String)>, Option<String>)> {
                if super::hop_runs::composite_of(self.cx, end.0)?.is_some() {
                    let port = super::wiring::WireSource::terminal_id(
                        self.cx,
                        end.0,
                        super::internal::LocalPin(end.1),
                    )?;
                    return Ok((Vec::new(), Some(port)));
                }
                Ok((
                    keys(&self.forwarding.figure_with_mode(end, Some(mode)).gaps),
                    None,
                ))
            };
        let (first_end, first_port) = end(flat.a, &sig.from.1)?;
        let (second_end, second_port) = end(flat.b, &sig.to.1)?;
        Ok(LinkGaps {
            connection: keys(&figure.gaps),
            first_end,
            second_end,
            first_port,
            second_port,
        })
    }

    /// Every lane out of the ports of the device at `owner`.
    pub(crate) fn lanes_at(&self, owner: &str) -> Result<Vec<LaneInfo>> {
        let hub = self.hub(owner)?;
        let mut out = Vec::new();
        for lanes in hub.values() {
            for lane in lanes {
                let mut gaps: Vec<(String, String)> = lane
                    .figure
                    .gaps
                    .iter()
                    .map(|g| (g.component.clone(), g.term.to_owned()))
                    .collect();
                gaps.sort();
                gaps.dedup();
                out.push(LaneInfo {
                    from: lane.from.clone(),
                    to: lane.to.clone(),
                    to_owner: lane.to_owner.clone(),
                    gaps,
                    instances: lane.instances.clone(),
                    from_first_end: lane.from_first_end,
                });
            }
        }
        Ok(out)
    }
}

/// The reported paths of a certified domain's tally: each class's contributions, and the paths
/// and differences of both spreads.
pub(super) fn fill(
    rep: &Reporter<'_, '_, '_>,
    tally: &mut FoldTally,
    fabric: Option<&WeightedFabric>,
) -> Result<()> {
    // The spread witnesses also occur in the path classes. Keep only those subgraphs,
    // scoped to this placed domain and the requested walking direction.
    let path_pair = match &tally.path_spread {
        FoldSpread::Exact { slow, .. } | FoldSpread::Unknown { slow, .. } => slow.as_ref(),
        _ => None,
    };
    let (slow, fast) = match &tally.pair_spread {
        FoldSpread::Exact { slow, fast, .. } => (slow.as_ref(), fast.as_ref()),
        _ => (None, None),
    };
    let mut witnesses: Vec<(_, Option<Arc<Mini>>)> = [path_pair, slow, fast]
        .into_iter()
        .flatten()
        .map(|pair| (pair.clone(), None))
        .collect();
    let mut graph = |x: &str, y: &str| -> Result<Arc<Mini>> {
        if let Some((_, slot)) = witnesses.iter_mut().find(|((a, b), _)| x == a && y == b) {
            if let Some(mini) = slot {
                return Ok(Arc::clone(mini));
            }
            let mini = Arc::new(rep.mini(x, y, fabric)?);
            *slot = Some(Arc::clone(&mini));
            return Ok(mini);
        }
        Ok(Arc::new(rep.mini(x, y, fabric)?))
    };
    for class in &mut tally.classes {
        let (x, y) = if class.flip {
            (class.worst_pair.1.clone(), class.worst_pair.0.clone())
        } else {
            class.worst_pair.clone()
        };
        let mini = graph(&x, &y)?;
        let mut path = mini.fastest(&x, &y)?;
        if class.flip {
            path.reverse();
        }
        class.contributions = mini.contributions(&path, false);
    }
    let spread = match &mut tally.path_spread {
        FoldSpread::Exact {
            slow: Some(pair),
            slow_path,
            fast_path,
            differs,
            ..
        } => Some((pair, slow_path, fast_path, Some(differs))),
        FoldSpread::Unknown {
            slow: Some(pair),
            slow_path,
            fast_path,
            ..
        } => Some((pair, slow_path, fast_path, None)),
        _ => None,
    };
    if let Some(((x, y), slow_path, fast_path, differs)) = spread {
        let mini = graph(x, y)?;
        let (least, most) = mini.hop_extremes(x, y)?;
        *slow_path = mini.steps(&most, true);
        *fast_path = mini.steps(&least, false);
        if let Some(differs) = differs {
            *differs = differences(
                &mini.contributions(&most, true),
                &mini.contributions(&least, false),
            );
        }
    }
    if let FoldSpread::Exact {
        slow: Some(slow),
        fast: Some(fast),
        slow_path,
        fast_path,
        differs,
        ..
    } = &mut tally.pair_spread
    {
        let mut walk =
            |pair: &(String, String)| -> Result<(Vec<LatencyStep>, Vec<LatencyContribution>)> {
                let mini = graph(&pair.0, &pair.1)?;
                let path = mini.fastest(&pair.0, &pair.1)?;
                Ok((mini.steps(&path, false), mini.contributions(&path, false)))
            };
        let (slow_steps, slow_contributions) = walk(slow)?;
        let (fast_steps, fast_contributions) = walk(fast)?;
        *slow_path = slow_steps;
        *fast_path = fast_steps;
        *differs = differences(&slow_contributions, &fast_contributions);
    }
    Ok(())
}
