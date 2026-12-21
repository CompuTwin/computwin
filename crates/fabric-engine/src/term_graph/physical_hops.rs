//! Shortest paths from the stored physical topology. Each unmarked child is represented by its
//! boundary distance matrix. A query opens only the two selected terminal addresses.

use super::connectivity::{Counts, Domain, Dsu, Kind, TermId, WeightRun};
use super::local_graph::{LocalGraphs, Path, PhysicalKind};
use super::trace_evidence::TraceEvidence;
use crate::build::routes::PanelWires;
use anyhow::{ensure, Context, Result};
use fabric_analysis::valley_free_summary::{enter, VertexClass, STATES};
use fabric_model::normalized::Model;
use fabric_model::path_order::compare_paths;
use serde::Deserialize;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::rc::Rc;

mod anchor_cover;
pub(crate) use anchor_cover::DevicePorts;
pub use anchor_cover::{
    common_switch_cover, ordered_switch_diameter, proves_fabric_only_components,
    repeated_group_hop_bound, switch_backbone_hop_bound, switch_domain_routes,
    valley_fabric_cut_impact, valley_fabric_cut_loss, valley_peer_groups, CommonSwitchCover,
    FabricCutImpact, SwitchDomain,
};
mod boundary_profile;
mod incidence;
use incidence::LocalIncidence;
mod undirected_field;
mod valley;
pub use boundary_profile::{
    BoundaryDistanceField, BoundarySeedRun, BoundaryTerminalProfile, DistanceRun,
    ValleyDistanceField, ValleyLabels, ValleySeedRun,
};
pub use valley::switch_at_owns_part;

pub(super) const LOCAL_BALL_LIMIT: usize = 4096;
const INF: u32 = u32::MAX;
type Matrix = Vec<Vec<u32>>;
type Adjacency = Vec<Vec<(usize, u32)>>;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Terminal {
    pub path: Path,
    pub vertex: u32,
}

/// A physical hop, identified in the placement of its owning term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbor {
    pub terminal: Terminal,
    pub owner: Path,
    pub edge: u32,
}

/// The first minimum-hop paths in directed hop order and whether the list is exhaustive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortestPaths {
    pub paths: Vec<Vec<Neighbor>>,
    pub complete: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Bound {
    Within,
    Unreachable {
        from: usize,
        to: usize,
    },
    Exceeded {
        from: usize,
        to: usize,
        distance: u32,
    },
    Unsupported,
}

/// The pivot witness and upper certificate retained on a successful bound.
pub(crate) struct BoundProof {
    pub(crate) observed_lower_bound: u32,
    pub(crate) certified_upper_bound: u32,
    pub(crate) endpoints: [usize; 2],
}

/// A requested public cable name has no physical route in the model.
#[derive(Debug)]
pub struct UnknownPublicCable(pub String);

impl std::fmt::Display for UnknownPublicCable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unknown public cable '{}'", self.0)
    }
}

impl std::error::Error for UnknownPublicCable {}

/// The normalized placement roots and cable inventory of a selected scope.
pub struct ScopeWiring {
    pub placements: Vec<(Path, TermId)>,
    pub cables: BTreeSet<String>,
    pub passive_parts: usize,
}

impl ScopeWiring {
    pub fn read(graphs: &LocalGraphs, model: &Model, name: &str) -> Result<Self> {
        Self::read_wiring(graphs, &PanelWires::new(model), name)
    }

    fn read_wiring(graphs: &LocalGraphs, wires: &PanelWires<'_>, name: &str) -> Result<Self> {
        let mut placements = Vec::new();
        scope_roots(graphs, graphs.root, &mut Vec::new(), name, &mut placements);
        let mut cables = BTreeSet::new();
        let mut passive_parts = 0;
        for (path, _) in &placements {
            let (owned, passive) = wires.scope_cables(&graphs.name_of(path))?;
            cables.extend(owned);
            passive_parts += passive;
        }
        Ok(Self {
            placements,
            cables,
            passive_parts,
        })
    }

    pub fn not_found(graphs: &LocalGraphs, name: &str) -> fabric_graph::GraphError {
        fabric_graph::GraphError::VertexNotFound(format!(
            "No hierarchy scope, cable or passive part is at or below '{name}'. Nearest names: {}",
            nearest_scopes(graphs, name).join(", ")
        ))
    }
}

/// Physical cable cuts and failed ownership scopes on a concrete placement path.
#[derive(Debug, Default)]
pub struct RouteFailures {
    edges: BTreeMap<Path, BTreeSet<u32>>,
    vertices: BTreeMap<Path, BTreeSet<u32>>,
    scopes: BTreeSet<Path>,
}

impl RouteFailures {
    /// Merge exact public cable IDs into this query's overlay.
    pub fn add_named_cables(
        &mut self,
        graphs: &LocalGraphs,
        model: &Model,
        names: &[String],
    ) -> Result<()> {
        if !names.is_empty() {
            self.add_cables(graphs, model, &PanelWires::new(model), names, true)?;
        }
        Ok(())
    }

    /// The concrete owning placement and edge IDs cut by the request.
    pub fn edge_cuts(&self) -> impl Iterator<Item = (&Path, &BTreeSet<u32>)> {
        self.edges.iter()
    }

    fn add_cables(
        &mut self,
        graphs: &LocalGraphs,
        model: &Model,
        wires: &PanelWires<'_>,
        names: &[String],
        require_edge: bool,
    ) -> Result<bool> {
        let mut matched = false;
        let mut evidence = TraceEvidence::new(graphs, model);
        let distances = Distances::new(graphs);
        let locate = |port: &str| -> Result<Terminal> {
            let (path, _, vertex) = graphs.resolve_terminal(port).with_context(|| {
                format!("cable route terminal '{port}' is missing from stored graph")
            })?;
            distances
                .owned(Terminal { path, vertex })
                .with_context(|| format!("cable route terminal '{port}' has no owning vertex"))
        };
        for name in names {
            let routes = wires.cable_route_endpoints(name)?;
            if require_edge && routes.is_empty() {
                return Err(UnknownPublicCable(name.clone()).into());
            }
            matched |= !routes.is_empty();
            for (from, to) in routes {
                let (source, target) = (locate(&from)?, locate(&to)?);
                let aliases = distances.equivalents(&target);
                let mut found = false;
                for hop in distances.incidents(&source) {
                    let term = distances.term_at(&hop.owner);
                    if !graphs.is_cable(term, hop.edge) || !aliases.contains(&hop.terminal) {
                        continue;
                    }
                    let scope = graphs.name_of(&hop.owner);
                    if evidence
                        .cable((term, hop.edge), &scope, &from, &to)?
                        .is_some_and(|attrs| attrs.segments.contains(name))
                    {
                        self.edges.entry(hop.owner).or_default().insert(hop.edge);
                        found = true;
                    }
                }
                ensure!(
                    found,
                    "stored graph has no route from '{from}' to '{to}' using cable '{name}'"
                );
            }
        }
        Ok(matched)
    }

    /// Merge the vertices and physical cable segments that the selected scope owns.
    pub fn add_scope(&mut self, graphs: &LocalGraphs, model: &Model, scope: &str) -> Result<()> {
        let scope = scope.trim_end_matches('/');
        let distances = Distances::new(graphs);
        let wires = PanelWires::new(model);
        let ScopeWiring {
            placements,
            cables,
            passive_parts,
        } = ScopeWiring::read_wiring(graphs, &wires, scope)?;
        let mut accepted = passive_parts > 0;
        let mut contains_vertices = BTreeMap::new();
        for (path, term) in placements {
            if term_has_vertices(graphs, term, &mut contains_vertices) {
                accepted = true;
                for &vertex in &graphs.terms[term].ports {
                    self.remove_vertex(
                        &distances,
                        &Terminal {
                            path: path.clone(),
                            vertex,
                        },
                    );
                }
                self.scopes.insert(path.clone());
            }
        }
        let special = graphs
            .resolve_conductor(scope)
            .map(|(path, _, conductor)| (path, &conductor.vertices))
            .or_else(|| {
                graphs
                    .resolve_internal_switch(scope)
                    .map(|(path, _, vertices)| (path, vertices))
            });
        if let Some((path, vertices)) = special {
            accepted = true;
            for &vertex in vertices {
                self.remove_vertex(
                    &distances,
                    &Terminal {
                        path: path.clone(),
                        vertex,
                    },
                );
            }
        }
        let cables = cables.into_iter().collect::<Vec<_>>();
        let has_cables = self.add_cables(graphs, model, &wires, &cables, false)?;
        if !accepted && !has_cables {
            return Err(ScopeWiring::not_found(graphs, scope).into());
        }
        Ok(())
    }

    /// Remove a physical vertex at every equivalent hierarchical address.
    pub fn remove_vertex(&mut self, distances: &Distances<'_>, at: &Terminal) {
        for alias in distances.equivalents(at) {
            self.vertices
                .entry(alias.path)
                .or_default()
                .insert(alias.vertex);
        }
    }

    pub fn terminal_failed(&self, terminal: &Terminal) -> bool {
        self.contains_scope(&terminal.path)
            || self
                .vertices_at(&terminal.path)
                .is_some_and(|vertices| vertices.contains(&terminal.vertex))
    }

    fn contains_scope(&self, path: &[(usize, u64)]) -> bool {
        (0..=path.len()).any(|depth| self.scopes.contains(&path[..depth]))
    }

    fn vertices_at(&self, path: &[(usize, u64)]) -> Option<&BTreeSet<u32>> {
        self.vertices.get(path)
    }

    fn at(&self, path: &[(usize, u64)]) -> Option<&BTreeSet<u32>> {
        self.edges.get(path)
    }

    fn below(&self, path: &Path) -> bool {
        self.edges
            .range(path.clone()..)
            .next()
            .is_some_and(|(cut, _)| cut.starts_with(path))
            || self
                .vertices
                .range(path.clone()..)
                .next()
                .is_some_and(|(cut, _)| cut.starts_with(path))
            || self
                .scopes
                .range(path.clone()..)
                .next()
                .is_some_and(|cut| cut.starts_with(path))
    }

    fn is_empty(&self) -> bool {
        self.edges.is_empty() && self.vertices.is_empty() && self.scopes.is_empty()
    }
}

fn scope_roots(
    graphs: &LocalGraphs,
    term: TermId,
    path: &mut Path,
    wanted: &str,
    result: &mut Vec<(Path, TermId)>,
) {
    fn under<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
        name.strip_prefix(prefix)?.strip_prefix('/')
    }
    for (cell, name) in graphs.cell_names[term].iter().enumerate() {
        let child = graphs.cell_child[term][cell];
        if name == wanted || under(name, wanted).is_some() {
            path.push(graphs.cell_at[term][cell]);
            result.push((path.clone(), child));
            path.pop();
        } else if let Some(tail) = under(wanted, name) {
            path.push(graphs.cell_at[term][cell]);
            scope_roots(graphs, child, path, tail, result);
            path.pop();
        }
    }
}

fn nearest_scopes(graphs: &LocalGraphs, scope: &str) -> Vec<String> {
    let mut term = graphs.root;
    let mut prefix = String::new();
    let mut remaining = scope;
    let mut known = Vec::new();
    loop {
        known.extend(
            graphs.cell_names[term]
                .iter()
                .map(|name| format!("{prefix}{name}")),
        );
        known.extend(
            graphs.conductors[term]
                .keys()
                .map(|name| format!("{prefix}{name}")),
        );
        let Some((cell, rest)) =
            super::local_graph::step_named(&graphs.cell_names[term], remaining)
        else {
            break;
        };
        prefix.push_str(&graphs.cell_names[term][cell]);
        prefix.push('/');
        term = graphs.cell_child[term][cell];
        remaining = rest;
    }
    let known = known.iter().map(String::as_str).collect::<Vec<_>>();
    fabric_graph::scope_failure::nearest_scope_names(&known, scope)
}

fn term_has_vertices(
    graphs: &LocalGraphs,
    term: TermId,
    known: &mut BTreeMap<TermId, bool>,
) -> bool {
    if let Some(&has) = known.get(&term) {
        return has;
    }
    let has = graphs.own_vertices[term] > 0
        || graphs.terms[term]
            .children
            .iter()
            .any(|child| term_has_vertices(graphs, child.term, known));
    known.insert(term, has);
    has
}

/// Identify physical components of two terminals using connectivity, without
/// computing the all-pairs boundary distance matrices needed for a route.
pub fn connected(graphs: &LocalGraphs, from: &Terminal, to: &Terminal) -> bool {
    connected_with_cuts(graphs, from, to, None)
}

/// Compose the stored logical incidences over an existing physical graph.
pub fn connected_with_logical_incidence(
    graphs: &LocalGraphs,
    model: &Model,
    from: &Terminal,
    to: &Terminal,
) -> Option<bool> {
    use fabric_model::identifier_escape::escape;
    use fabric_model::internal_topology::LogicalInternalLink;
    use fabric_model::normalized::{absolutize_str, Table};

    // Adding a logical boundary port can widen a proxy box and activate a named
    // alias elsewhere in that box. The existing graph alone cannot certify such
    // connections, so retain the full adapter for models with aliases.
    if graphs
        .vertex_aliases
        .iter()
        .any(|aliases| !aliases.is_empty())
    {
        return None;
    }
    let mut links = BTreeMap::<TermId, Vec<[Terminal; 2]>>::new();
    for (key, value) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::TopoLogicalLinks)
    {
        let term = *graphs.ids.get(&i64::from(key.term.0))?;
        let link = LogicalInternalLink::deserialize(value).ok()?;
        let resolve = |port: &str| {
            let normalized = absolutize_str(port, "");
            let mut rest = normalized.trim_start_matches('/');
            let mut at = term;
            let mut path = Path::new();
            loop {
                // Logical links name device pins using the same escaped vocabulary as the
                // row adapter. Internal named vertices and anonymous proxy slots are excluded.
                let mut matches = graphs.info[at].iter().enumerate().filter(|(_, info)| {
                    info.pin.is_some()
                        && info
                            .pin_name
                            .as_deref()
                            .is_some_and(|name| escape(name) == rest)
                });
                if let Some((vertex, info)) = matches.next() {
                    let pin = info.pin?;
                    if matches.next().is_some()
                        || graphs.info[at]
                            .iter()
                            .filter(|info| info.pin == Some(pin))
                            .count()
                            != 1
                    {
                        return None;
                    }
                    return Some(Terminal {
                        path,
                        vertex: vertex as u32,
                    });
                }
                let (cell, tail) = super::local_graph::step_named(&graphs.cell_names[at], rest)?;
                path.push(graphs.cell_at[at][cell]);
                at = graphs.cell_child[at][cell];
                rest = tail;
            }
        };
        links
            .entry(term)
            .or_default()
            .push([resolve(&link.from_port)?, resolve(&link.to_port)?]);
    }
    Some(connected_using(graphs, from, to, None, Some(&links)))
}

fn connected_with_cuts(
    graphs: &LocalGraphs,
    from: &Terminal,
    to: &Terminal,
    cuts: Option<&RouteFailures>,
) -> bool {
    connected_using(graphs, from, to, cuts, None)
}

fn connected_using(
    graphs: &LocalGraphs,
    from: &Terminal,
    to: &Terminal,
    cuts: Option<&RouteFailures>,
    logical: Option<&BTreeMap<TermId, Vec<[Terminal; 2]>>>,
) -> bool {
    if cuts.is_some_and(|cuts| cuts.terminal_failed(from) || cuts.terminal_failed(to)) {
        return false;
    }
    let mut components = Components {
        graphs,
        cuts,
        logical,
        closed: BTreeMap::new(),
    };
    let terminals = components.compose(
        graphs.root,
        &[(&from.path, from.vertex), (&to.path, to.vertex)],
        cuts.map(|_| Path::new()).as_ref(),
    );
    let end = terminals.len();
    terminals[end - 2] == terminals[end - 1]
}

/// Counts in the addressed components of a closed scope whose relevant
/// member weights are held at that scope, including affine weight boxes.
#[derive(Debug, PartialEq, Eq)]
pub struct ScopedComponentWeights {
    pub classes: Vec<usize>,
    pub weights: BTreeMap<usize, Counts>,
    pub addressed_weights: Vec<Counts>,
}

pub fn scoped_component_weights(
    graphs: &LocalGraphs,
    scope: &[(usize, u64)],
    marks: &[Terminal],
    keys: &BTreeSet<(Kind, Domain)>,
) -> Option<ScopedComponentWeights> {
    let term_at = |mut term, path: &[(usize, u64)]| {
        for &(placement, cell) in path {
            let graph: &super::connectivity::LocalGraph = graphs.terms.get(term)?;
            let child = graph.children.get(placement)?;
            if cell >= child.cells {
                return None;
            }
            term = child.term;
        }
        Some(term)
    };
    let term = term_at(graphs.root, scope)?;
    let local = &graphs.terms[term];
    if !local.ports.is_empty() {
        return None;
    }
    // Other scopes are allowed only when they carry none of the requested
    // member keys. The proof then accounts for every weight within this scope.
    if graphs.terms.iter().enumerate().any(|(at, row)| {
        at != term
            && (row
                .weights
                .iter()
                .any(|&(_, kind, domain, _)| keys.contains(&(kind, domain)))
                || row
                    .weight_runs
                    .iter()
                    .any(|run| keys.contains(&(run.kind, run.domain))))
    }) {
        return None;
    }
    let topology = Distances::new(graphs);
    let mut addressed: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (index, mark) in marks.iter().enumerate() {
        let at = term_at(graphs.root, &mark.path)?;
        if mark.vertex >= graphs.terms[at].vertices {
            return None;
        }
        for alias in topology
            .equivalents(mark)
            .into_iter()
            .filter(|alias| alias.path == scope)
        {
            addressed.entry(alias.vertex).or_default().push(index);
        }
    }
    let mut addressed_weights = vec![Counts::new(); marks.len()];
    let marks = marks
        .iter()
        .map(|mark| {
            let relative = mark.path.strip_prefix(scope)?;
            let child = term_at(term, relative)?;
            (mark.vertex < graphs.terms[child].vertices).then_some((relative, mark.vertex))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut components = Components {
        graphs,
        cuts: None,
        logical: None,
        closed: BTreeMap::new(),
    };
    let (classes, mut partition) = components.partition(term, &marks, None);
    let mut weights: BTreeMap<_, Counts> = classes
        .iter()
        .map(|&class| (class, Counts::new()))
        .collect();
    let mut add = |vertex: u32, key, each: u64| {
        if let Some(counts) = weights.get_mut(&partition.find(vertex as usize)) {
            *counts.entry(key).or_default() += u128::from(each);
        }
        if let Some(indices) = addressed.get(&vertex) {
            for &index in indices {
                *addressed_weights[index].entry(key).or_default() += u128::from(each);
            }
        }
    };
    for &(vertex, kind, domain, each) in &local.weights {
        if keys.contains(&(kind, domain)) {
            add(vertex, (kind, domain), each);
        }
    }
    for run in &local.weight_runs {
        let key = (run.kind, run.domain);
        if keys.contains(&key) {
            visit_weight_run(run, &run.outer, run.base, &mut |vertex| {
                add(vertex, key, run.each)
            });
        }
    }
    Some(ScopedComponentWeights {
        classes,
        weights,
        addressed_weights,
    })
}

fn visit_weight_run(run: &WeightRun, axes: &[(u64, i64)], base: i64, visit: &mut impl FnMut(u32)) {
    if let Some((&(count, step), rest)) = axes.split_first() {
        for index in 0..count {
            visit_weight_run(run, rest, base + index as i64 * step, visit);
        }
    } else {
        for index in 0..run.count {
            visit((base + index as i64 * run.step) as u32);
        }
    }
}

struct Components<'a> {
    graphs: &'a LocalGraphs,
    closed: BTreeMap<TermId, Rc<Vec<usize>>>,
    cuts: Option<&'a RouteFailures>,
    logical: Option<&'a BTreeMap<TermId, Vec<[Terminal; 2]>>>,
}

impl Components<'_> {
    fn closed(&mut self, term: TermId) -> Rc<Vec<usize>> {
        if let Some(labels) = self.closed.get(&term) {
            return labels.clone();
        }
        let labels = Rc::new(self.compose(term, &[], None));
        self.closed.insert(term, labels.clone());
        labels
    }

    fn compose(
        &mut self,
        term: TermId,
        marks: &[(&[(usize, u64)], u32)],
        path: Option<&Path>,
    ) -> Vec<usize> {
        self.partition(term, marks, path).0
    }

    fn partition(
        &mut self,
        term: TermId,
        marks: &[(&[(usize, u64)], u32)],
        path: Option<&Path>,
    ) -> (Vec<usize>, Dsu) {
        let removed = self.cuts.zip(path).and_then(|(cuts, path)| cuts.at(path));
        let dead = self
            .cuts
            .zip(path)
            .and_then(|(cuts, path)| cuts.vertices_at(path));
        let local = &self.graphs.terms[term];
        let vertices = local.vertices as usize;
        let query_marks = marks.len();
        let incidences = self
            .logical
            .and_then(|logical| logical.get(&term))
            .map_or(&[][..], Vec::as_slice);
        let mut extra = Vec::new();
        let marks = if incidences.is_empty() {
            marks
        } else {
            extra.extend_from_slice(marks);
            extra.extend(
                incidences
                    .iter()
                    .flatten()
                    .map(|end| (end.path.as_slice(), end.vertex)),
            );
            &extra
        };
        let mut components = Dsu::new(vertices + marks.len());
        for pair in 0..incidences.len() {
            let first = vertices + query_marks + 2 * pair;
            components.union(first, first + 1);
        }
        for (a, b, id) in local
            .edges
            .iter()
            .copied()
            .chain(local.edge_runs.iter().flat_map(|run| run.rows()))
            .chain(local.ranked_edges.iter().flat_map(|run| run.rows()))
        {
            if removed.is_none_or(|edges| !edges.contains(&id))
                && dead.is_none_or(|vertices| !vertices.contains(&a) && !vertices.contains(&b))
            {
                components.union(a as usize, b as usize);
            }
        }
        for (marker, &(path, vertex)) in marks.iter().enumerate() {
            if path.is_empty() {
                components.union(vertices + marker, vertex as usize);
            }
        }
        let mut child_requests = BTreeMap::new();
        for (marker, &(path, vertex)) in marks.iter().enumerate() {
            if let Some((&cell, rest)) = path.split_first() {
                child_requests
                    .entry(cell)
                    .or_insert_with(Vec::new)
                    .push((vertices + marker, (rest, vertex)));
            }
        }
        for (index, placement) in local.children.iter().enumerate() {
            let labels = self.closed(placement.term);
            let mut representatives = std::collections::HashMap::new();
            for run in &placement.runs {
                if child_requests
                    .range((index, run.start)..(index, run.start + run.len))
                    .next()
                    .is_none()
                    && run.wires.iter().flatten().take(2).count() < 2
                {
                    continue;
                }
                for offset in 0..run.len {
                    let wires = run.wires.iter().map(|wire| {
                        wire.map(|wire| (wire.base + offset as i64 * wire.step) as usize)
                    });
                    let mut child_marks = Vec::new();
                    let mut extra_wires = Vec::new();
                    if let Some(requests) = child_requests.get(&(index, run.start + offset)) {
                        for &(wire, mark) in requests {
                            child_marks.push(mark);
                            extra_wires.push(Some(wire));
                        }
                    }
                    let cut_path = child_cut_path(self.cuts, path, (index, run.start + offset));
                    if self
                        .cuts
                        .zip(cut_path.as_ref())
                        .is_some_and(|(cuts, path)| cuts.contains_scope(path))
                    {
                        continue;
                    }
                    let marked;
                    let labels = if child_marks.is_empty() && cut_path.is_none() {
                        labels.as_slice()
                    } else {
                        marked = self.compose(placement.term, &child_marks, cut_path.as_ref());
                        &marked
                    };
                    representatives.clear();
                    for (&label, wire) in labels.iter().zip(wires.chain(extra_wires)) {
                        if let Some(wire) = wire {
                            if let Some(&first) = representatives.get(&label) {
                                components.union(first, wire);
                            } else {
                                representatives.insert(label, wire);
                            }
                        }
                    }
                }
            }
        }
        let labels = local
            .ports
            .iter()
            .map(|&vertex| vertex as usize)
            .chain(vertices..vertices + query_marks)
            .map(|vertex| components.find(vertex))
            .collect();
        (labels, components)
    }
}

fn child_cut_path(
    cuts: Option<&RouteFailures>,
    parent: Option<&Path>,
    child: (usize, u64),
) -> Option<Path> {
    let (cuts, parent) = cuts.zip(parent)?;
    let mut path = parent.clone();
    path.push(child);
    cuts.below(&path).then_some(path)
}

#[derive(Clone, Copy)]
enum Metric {
    Undirected,
    ValleyFree,
}

impl Metric {
    fn states(self) -> usize {
        match self {
            Self::Undirected => 1,
            Self::ValleyFree => STATES,
        }
    }
}

pub struct Distances<'a> {
    graphs: &'a LocalGraphs,
    ordered_ports: Vec<std::cell::OnceCell<bool>>,
    incidence: Vec<LocalIncidence>,
    closed: BTreeMap<TermId, Rc<Matrix>>,
    valley_closed: BTreeMap<TermId, Rc<Matrix>>,
    valley_classes: BTreeMap<(TermId, u32), VertexClass>,
    cuts: Option<&'a RouteFailures>,
}

/// One fixed end of an undirected search. Keep a root field and descend only
/// into the placements queried by this row. A failure changes the wiring of a
/// particular placement, so it still needs the cut-aware pair calculation.
struct DistanceRow<'a> {
    center: &'a Terminal,
    fields: Option<BTreeMap<Path, BoundaryDistanceField>>,
}

impl<'a> DistanceRow<'a> {
    fn new(distances: &Distances<'_>, center: &'a Terminal) -> Self {
        let fields = if distances.cuts.is_none() {
            distances
                .undirected_field(distances.graphs.root, &[], &[(&center.path, center.vertex)])
                .ok()
                .map(|root| BTreeMap::from([(Path::new(), root)]))
        } else {
            None
        };
        Self { center, fields }
    }

    fn get(&mut self, distances: &mut Distances<'_>, at: &Terminal) -> Option<u32> {
        if let Some(fields) = &mut self.fields {
            if let Ok(label) = distances.route_target_label(self.center, at, fields) {
                return label;
            }
            // An unsupported field is not evidence of disconnection.
            self.fields = None;
        }
        distances.distance(self.center, at)
    }
}

impl<'a> Distances<'a> {
    pub fn new(graphs: &'a LocalGraphs) -> Self {
        Self {
            graphs,
            ordered_ports: vec![std::cell::OnceCell::new(); graphs.terms.len()],
            incidence: (0..graphs.terms.len())
                .map(|_| LocalIncidence::default())
                .collect(),
            cuts: None,
            closed: BTreeMap::new(),
            valley_closed: BTreeMap::new(),
            valley_classes: BTreeMap::new(),
        }
    }

    pub fn with_failures(graphs: &'a LocalGraphs, cuts: &'a RouteFailures) -> Self {
        Self {
            cuts: (!cuts.is_empty()).then_some(cuts),
            ..Self::new(graphs)
        }
    }

    pub fn distance(&mut self, from: &Terminal, to: &Terminal) -> Option<u32> {
        if self
            .cuts
            .is_some_and(|cuts| cuts.terminal_failed(from) || cuts.terminal_failed(to))
        {
            return None;
        }
        let root = self.graphs.root;
        let port_count = self.graphs.terms[root].ports.len();
        let marks = [(&from.path[..], from.vertex), (&to.path[..], to.vertex)];
        let matrix = self.compose(
            root,
            &marks,
            self.cuts.map(|_| Path::new()).as_ref(),
            Metric::Undirected,
        );
        let distance = matrix[port_count][port_count + 1];
        (distance < INF).then_some(distance)
    }

    /// Enumerate exact any-routing paths between two physical terminal addresses.
    /// Strands of a cable between the same terminals share one alternative.
    /// Distinct cables and non-cable relations retain their original edges.
    /// A terminal reaches itself in zero hops.
    pub fn shortest_paths(&mut self, from: &Terminal, to: &Terminal, cap: usize) -> ShortestPaths {
        let mut result = ShortestPaths {
            paths: Vec::new(),
            complete: true,
        };
        let (Some(from), Some(to)) = (self.owned(from.clone()), self.owned(to.clone())) else {
            return result;
        };
        if self
            .cuts
            .is_some_and(|cuts| cuts.terminal_failed(&from) || cuts.terminal_failed(&to))
        {
            return result;
        }
        if from == to || self.equivalents(&from).contains(&to) {
            result.paths.push(Vec::new());
            return result;
        }

        let bounded = self.nearby_distances_to(&from, &to, 2);
        if bounded.is_none() && !connected_with_cuts(self.graphs, &from, &to, self.cuts) {
            return result;
        }
        // All branches of an intact search have the same destination. Reuse
        // its root field and descend into the scopes the alternatives reach.
        let mut target = bounded.is_none().then(|| DistanceRow::new(self, &to));
        let mut remaining = bounded.unwrap_or_default();
        let mut distance = |this: &mut Self, at: &Terminal| -> Option<u32> {
            let Some(target) = &mut target else {
                return remaining.get(at).copied();
            };
            let d = remaining
                .entry(at.clone())
                .or_insert_with(|| target.get(this, at).unwrap_or(INF));
            (*d < INF).then_some(*d)
        };
        let Some(d) = distance(self, &from) else {
            return result;
        };

        let mut cable_names = BTreeMap::new();
        let branches = |at: &Terminal, next_distance: u32| {
            let mut hops = self.incidents(at);
            hops.retain(|hop| distance(self, &hop.terminal) == Some(next_distance));
            self.ordered_hops(hops, &mut cable_names)
                .into_iter()
                .map(|hop| (hop.terminal.clone(), hop))
                .collect()
        };
        collect_paths(&from, d, cap, branches)
    }

    fn ordered_hops(
        &self,
        hops: Vec<Neighbor>,
        cable_names: &mut BTreeMap<(Path, u64), Option<String>>,
    ) -> Vec<Neighbor> {
        let mut named: Vec<_> = hops
            .into_iter()
            .map(|hop| {
                let term = self.term_at(&hop.owner);
                let owner = self.graphs.name_of(&hop.owner);
                let entered = self.name(&hop.terminal).unwrap_or_default();
                let unit = self.graphs.unit_of(term, hop.edge);
                let key = unit
                    .and_then(|unit| {
                        cable_names
                            .entry((hop.owner.clone(), unit))
                            .or_insert_with(|| {
                                if let Some(name) = self.graphs.edge_attrs[term]
                                    .get(&hop.edge)
                                    .and_then(|attrs| {
                                        fabric_model::path_order::least_path(&attrs.segments)
                                    })
                                {
                                    return Some(name.to_owned());
                                }
                                self.graphs
                                    .unit_named_segments(term, unit)
                                    .into_iter()
                                    .map(|(name, _)| {
                                        if owner.is_empty() {
                                            name
                                        } else {
                                            format!("{owner}/{name}")
                                        }
                                    })
                                    .min_by(|a, b| compare_paths(a, b))
                            })
                            .clone()
                    })
                    .unwrap_or_else(|| entered.clone());
                (key, entered, owner, unit, hop)
            })
            .collect();
        named.sort_unstable_by(
            |(a, entered_a, owner_a, _, hop_a), (b, entered_b, owner_b, _, hop_b)| {
                compare_paths(a, b)
                    .then_with(|| compare_paths(entered_a, entered_b))
                    .then_with(|| compare_paths(owner_a, owner_b))
                    .then_with(|| hop_a.edge.cmp(&hop_b.edge))
                    .then_with(|| hop_a.terminal.cmp(&hop_b.terminal))
                    .then_with(|| hop_a.owner.cmp(&hop_b.owner))
            },
        );
        let mut units = BTreeSet::new();
        let mut edges = BTreeSet::new();
        named.retain(|(_, _, _, unit, hop)| match unit {
            Some(unit) => units.insert((hop.terminal.clone(), hop.owner.clone(), *unit)),
            None => edges.insert((hop.owner.clone(), hop.edge)),
        });
        named
            .into_iter()
            .rev()
            .map(|(_, _, _, _, hop)| hop)
            .collect::<Vec<_>>()
    }

    /// A meeting of the two complete balls at the given radius proves the minimum distance.
    /// Mark all source-side predecessors that can reach a minimum-distance meeting,
    /// then use target layers for the rest. A miss defers to composed distances.
    pub fn nearby_distances_to(
        &self,
        from: &Terminal,
        to: &Terminal,
        radius: u32,
    ) -> Option<BTreeMap<Terminal, u32>> {
        let ball = |start: &Terminal, incoming| {
            let mut order = vec![start.clone()];
            let mut levels = BTreeMap::from([(start.clone(), 0)]);
            let mut head = 0;
            while let Some(at) = order.get(head) {
                let next = levels[at] + 1;
                if next > radius {
                    break;
                }
                for hop in self.complete_forwarding(at, incoming)? {
                    if let std::collections::btree_map::Entry::Vacant(entry) =
                        levels.entry(hop.terminal)
                    {
                        order.push(entry.key().clone());
                        entry.insert(next);
                        if order.len() > LOCAL_BALL_LIMIT {
                            return None;
                        }
                    }
                }
                head += 1;
            }
            // Multiple owned addresses of one physical vertex may give the
            // two walks different names for the same meeting point.
            if order.iter().any(|at| {
                self.equivalents(at)
                    .into_iter()
                    .any(|other| &other != at && self.is_owned(&other))
            }) {
                return None;
            }
            Some((levels, order))
        };
        let (source, order) = ball(from, false)?;
        let (mut target, _) = ball(to, true)?;
        let d = source
            .iter()
            .filter_map(|(at, steps)| target.get(at).map(|left| steps + left))
            .min()?;
        for at in order.into_iter().rev() {
            let steps = source[&at];
            if steps < d
                && self
                    .complete_forwarding(&at, false)?
                    .into_iter()
                    .any(|hop| {
                        source.get(&hop.terminal) == Some(&(steps + 1))
                            && target.get(&hop.terminal) == Some(&(d - steps - 1))
                    })
            {
                target.insert(at, d - steps);
            }
        }
        Some(target)
    }

    pub fn term_at(&self, path: &[(usize, u64)]) -> TermId {
        path.iter().fold(self.graphs.root, |term, &(placement, _)| {
            self.graphs.terms[term].children[placement].term
        })
    }

    /// Walk only the zero-length identifications that give one physical vertex its
    /// addresses in adjacent terms.
    pub fn equivalents(&self, terminal: &Terminal) -> BTreeSet<Terminal> {
        let mut visited = BTreeSet::new();
        let mut work = vec![terminal.clone()];
        while let Some(at) = work.pop() {
            if !visited.insert(at.clone()) {
                continue;
            }
            let term = self.term_at(&at.path);
            let local = &self.graphs.terms[term];
            for (a, b, id) in self.incidence[term].explicit(local, at.vertex) {
                if !self.graphs.is_alias_edge(term, id) {
                    continue;
                }
                let neighbor = if a == at.vertex {
                    Some(b)
                } else if b == at.vertex {
                    Some(a)
                } else {
                    None
                };
                if let Some(vertex) = neighbor {
                    work.push(Terminal {
                        path: at.path.clone(),
                        vertex,
                    });
                }
            }
            if let Some((&(placement, cell), parent)) = at.path.split_last() {
                let parent_term = self.term_at(parent);
                let places = &self.graphs.terms[parent_term].children[placement];
                if let Some(run) = places
                    .runs
                    .iter()
                    .find(|run| (run.start..run.start + run.len).contains(&cell))
                {
                    let ports = &local.ports;
                    // Several exported keys can name one physical vertex.
                    let slots = if *self.ordered_ports[term].get_or_init(|| ports.is_sorted()) {
                        ports.partition_point(|&port| port < at.vertex)
                            ..ports.partition_point(|&port| port <= at.vertex)
                    } else {
                        0..ports.len()
                    };
                    for index in slots {
                        if let Some(wire) = run.wires[index].filter(|_| ports[index] == at.vertex) {
                            work.push(Terminal {
                                path: parent.to_vec(),
                                vertex: (wire.base + wire.step * (cell - run.start) as i64) as u32,
                            });
                        }
                    }
                }
            }
            if let Some((placement, cell, vertex)) = self.graphs.wired_child(term, at.vertex) {
                let mut path = at.path;
                path.push((placement, cell));
                work.push(Terminal { path, vertex });
            }
        }
        visited
    }

    fn is_owned(&self, at: &Terminal) -> bool {
        at.vertex < self.graphs.own_vertices[self.term_at(&at.path)]
    }

    /// The physical vertex represented by either an owned or a placement address.
    pub fn owned(&self, terminal: Terminal) -> Option<Terminal> {
        if self.is_owned(&terminal) {
            Some(terminal)
        } else {
            self.equivalents(&terminal)
                .into_iter()
                .find(|at| self.is_owned(at))
        }
    }

    /// The owned terminal at either end of a stored edge, excluding placement aliases.
    pub fn edge_ends(&self, path: &Path, edge: u32) -> Option<(Terminal, Terminal)> {
        let term = self.term_at(path);
        if self.graphs.is_alias_edge(term, edge) {
            return None;
        }
        let local = &self.graphs.terms[term];
        let (a, b, _) = local
            .edges
            .iter()
            .copied()
            .find(|row| row.2 == edge)
            .or_else(|| {
                local
                    .edge_runs
                    .iter()
                    .find_map(|run| run.named_row(edge).transpose())
                    .transpose()
                    .ok()
                    .flatten()
            })
            .or_else(|| {
                local
                    .ranked_edges
                    .iter()
                    .find_map(|run| run.named_row(edge).ok().flatten())
            })?;
        let at = |vertex| {
            self.owned(Terminal {
                path: path.clone(),
                vertex,
            })
        };
        Some((at(a)?, at(b)?))
    }

    /// Prove that the alias class has exactly one non-alias edge. An edge to
    /// an unresolved proxy still counts as an incidence for this proof.
    pub fn has_only_edge(&self, at: &Terminal, owner: &Path, edge: u32) -> bool {
        let mut matched = false;
        for address in self.equivalents(at) {
            let term = self.term_at(&address.path);
            let local = &self.graphs.terms[term];
            for (_, _, id) in self.incidence[term].rows(local, address.vertex) {
                if self.graphs.is_alias_edge(term, id) {
                    continue;
                }
                if id != edge || address.path != *owner {
                    return false;
                }
                matched = true;
            }
        }
        matched
    }

    /// Physical incident edges, retaining parallel edges so their cuts are assessed independently.
    pub fn incidents(&self, at: &Terminal) -> Vec<Neighbor> {
        self.incidents_with_completeness(at, None).0
    }

    /// All held incidences, only when each far terminal is resolved.
    pub fn complete_incidents(&self, at: &Terminal) -> Option<Vec<Neighbor>> {
        let (neighbors, complete) = self.incidents_with_completeness(at, None);
        complete.then_some(neighbors)
    }

    /// Permitted forwarding steps. A search starting at its destination needs
    /// incoming arcs, including at a physical vertex with placement aliases.
    pub fn complete_forwarding(&self, at: &Terminal, incoming: bool) -> Option<Vec<Neighbor>> {
        let (neighbors, complete) = self.incidents_with_completeness(at, Some(incoming));
        complete.then_some(neighbors)
    }

    fn incidents_with_completeness(
        &self,
        at: &Terminal,
        incoming: Option<bool>,
    ) -> (Vec<Neighbor>, bool) {
        let mut neighbors = Vec::new();
        let mut complete = true;
        if self.cuts.is_some_and(|cuts| cuts.terminal_failed(at)) {
            return (neighbors, complete);
        }
        for address in self.equivalents(at) {
            let term = self.term_at(&address.path);
            let local = &self.graphs.terms[term];
            for (a, b, edge) in self.incidence[term].rows(local, address.vertex) {
                if self.graphs.is_alias_edge(term, edge)
                    || self
                        .cuts
                        .and_then(|cuts| cuts.at(&address.path))
                        .is_some_and(|edges| edges.contains(&edge))
                {
                    continue;
                }
                if incoming.is_some_and(|reverse| {
                    !self
                        .graphs
                        .permits_step(term, edge, (address.vertex == a) != reverse)
                }) {
                    continue;
                }
                let peer = if a == address.vertex {
                    Some(b)
                } else if b == address.vertex {
                    Some(a)
                } else {
                    None
                };
                let Some(terminal) = peer.and_then(|vertex| {
                    self.owned(Terminal {
                        path: address.path.clone(),
                        vertex,
                    })
                }) else {
                    complete = false;
                    continue;
                };
                if self
                    .cuts
                    .is_some_and(|cuts| cuts.terminal_failed(&terminal))
                {
                    continue;
                }
                neighbors.push(Neighbor {
                    terminal,
                    owner: address.path.clone(),
                    edge,
                });
            }
        }
        (neighbors, complete)
    }

    pub fn neighbors(&self, at: &Terminal) -> Vec<Neighbor> {
        let mut neighbors = BTreeMap::new();
        for hop in self.incidents(at) {
            neighbors.entry(hop.terminal.clone()).or_insert(hop);
        }
        neighbors.into_values().collect()
    }

    pub fn name(&self, term: &Terminal) -> Option<String> {
        let at = self.term_at(&term.path);
        let scope = self.graphs.name_of(&term.path);
        let info = self.graphs.info[at].get(term.vertex as usize)?;
        if let Some(name) = &info.pin_name {
            return Some(if scope.is_empty() {
                name.clone()
            } else {
                format!("{scope}/{name}")
            });
        }
        // A crossbar still belongs to its placement when its routing class blocks transit.
        (info.physical_kind == PhysicalKind::Crossbar).then(|| format!("{scope}#crossbar"))
    }

    /// The same pivot and midpoint certificates as the flat check. When several
    /// predecessors are equally short, use their physical graph emission order
    /// or prove that every choice reaches the same midpoint.
    pub fn bound<K: Ord>(
        &mut self,
        members: &[Terminal],
        max: u32,
        key: impl FnMut(&Terminal) -> anyhow::Result<Option<K>>,
    ) -> anyhow::Result<Bound> {
        self.bound_with_proof(members, max, key)
            .map(|(bound, _)| bound)
    }

    pub(crate) fn bound_with_proof<K: Ord>(
        &mut self,
        members: &[Terminal],
        max: u32,
        mut key: impl FnMut(&Terminal) -> anyhow::Result<Option<K>>,
    ) -> anyhow::Result<(Bound, Option<BoundProof>)> {
        if members.is_empty() {
            return Ok((Bound::Unsupported, None));
        }
        let mut upper = vec![INF; members.len()];
        let mut pivot = 0;
        let mut global_upper = INF;
        let mut midpoints = BTreeSet::new();
        let mut lower = 0;
        let mut endpoints = [0, 0];
        let certified_upper_bound = loop {
            let mut source = DistanceRow::new(self, &members[pivot]);
            let (mut radius, mut farthest) = (0, 0);
            let mut row = Vec::with_capacity(members.len());
            for (to, target) in members.iter().enumerate() {
                let Some(distance) = source.get(self, target) else {
                    return Ok((Bound::Unreachable { from: pivot, to }, None));
                };
                if distance > radius {
                    (radius, farthest) = (distance, to);
                }
                row.push(distance);
            }
            if radius > max {
                return Ok((
                    Bound::Exceeded {
                        from: pivot,
                        to: farthest,
                        distance: radius,
                    },
                    None,
                ));
            }
            if radius > lower {
                lower = radius;
                endpoints = [pivot, farthest];
            }
            let (upper_bound, mut next) = tighten(&mut upper, &row, radius);
            let held = upper_bound.min(global_upper);
            if held <= max {
                break held;
            }
            let Some(midpoint) =
                self.shortest_midpoint(&mut source, &members[farthest], radius, &mut key)?
            else {
                return Ok((Bound::Unsupported, None));
            };
            if midpoints.insert(midpoint.clone()) {
                let mut center = DistanceRow::new(self, &midpoint);
                let mut row = Vec::with_capacity(members.len());
                let (mut largest, mut second) = (0, 0);
                for (to, target) in members.iter().enumerate() {
                    let Some(distance) = center.get(self, target) else {
                        return Ok((Bound::Unreachable { from: pivot, to }, None));
                    };
                    if distance >= largest {
                        (largest, second) = (distance, largest);
                    } else {
                        second = second.max(distance);
                    }
                    row.push(distance);
                }
                global_upper = global_upper.min(largest.saturating_add(second));
                let (held, chosen) = tighten(&mut upper, &row, largest);
                let held = held.min(global_upper);
                if held <= max {
                    break held;
                }
                next = chosen;
            }
            pivot = next;
        };
        Ok((
            Bound::Within,
            Some(BoundProof {
                observed_lower_bound: lower,
                certified_upper_bound,
                endpoints,
            }),
        ))
    }

    fn shortest_midpoint<K: Ord>(
        &mut self,
        source: &mut DistanceRow<'_>,
        target: &Terminal,
        radius: u32,
        key: &mut impl FnMut(&Terminal) -> Result<Option<K>>,
    ) -> Result<Option<Terminal>> {
        let mut midpoint = target.clone();
        for remaining in (radius / 2 + 1..=radius).rev() {
            let mut predecessors: Vec<_> = self
                .neighbors(&midpoint)
                .into_iter()
                .filter_map(|neighbor| {
                    (source.get(self, &neighbor.terminal) == Some(remaining - 1))
                        .then_some(neighbor.terminal)
                })
                .collect();
            if predecessors.len() == 1 {
                midpoint = predecessors.pop().unwrap();
                continue;
            }
            let mut best = None;
            for candidate in predecessors {
                let Some(rank) = key(&candidate)? else {
                    return Ok(self.common_midpoint(source, midpoint, remaining, radius / 2));
                };
                if best.as_ref().is_none_or(|(first, _)| rank < *first) {
                    best = Some((rank, candidate));
                }
            }
            let Some((_, next)) = best else {
                return Ok(None);
            };
            midpoint = next;
        }
        Ok(Some(midpoint))
    }

    /// Once a predecessor order is unknown, keep every possible shortest
    /// predecessor on each remaining layer. A single midpoint proves the
    /// flat check's exact vertex regardless of the unresolved order.
    fn common_midpoint(
        &mut self,
        source: &mut DistanceRow<'_>,
        start: Terminal,
        remaining: u32,
        midpoint_distance: u32,
    ) -> Option<Terminal> {
        let mut layer = BTreeSet::from([start]);
        for distance in (midpoint_distance..remaining).rev() {
            let mut next = BTreeSet::new();
            for at in layer {
                let mut found = false;
                for hop in self.complete_incidents(&at)? {
                    if source.get(self, &hop.terminal)? == distance {
                        next.insert(hop.terminal);
                        found = true;
                    }
                }
                if !found {
                    return None;
                }
            }
            layer = next;
        }
        if layer.len() == 1 {
            layer.pop_first()
        } else {
            None
        }
    }

    fn closed(&mut self, term: TermId, metric: Metric) -> Rc<Matrix> {
        let cache = match metric {
            Metric::Undirected => &mut self.closed,
            Metric::ValleyFree => &mut self.valley_closed,
        };
        if let Some(done) = cache.get(&term) {
            return done.clone();
        }
        let value = Rc::new(self.compose(term, &[], None, metric));
        match metric {
            Metric::Undirected => &mut self.closed,
            Metric::ValleyFree => &mut self.valley_closed,
        }
        .insert(term, value.clone());
        value
    }

    fn compose(
        &mut self,
        term: TermId,
        marks: &[(&[(usize, u64)], u32)],
        path: Option<&Path>,
        metric: Metric,
    ) -> Matrix {
        let (adjacency, terminals) = self.compose_adjacency(term, marks, path, metric);
        terminals
            .iter()
            .map(|&source| measure(&adjacency, source, &terminals))
            .collect()
    }

    fn own_adjacency(&mut self, term: TermId, path: Option<&Path>, metric: Metric) -> Adjacency {
        let states = metric.states();
        let graphs = self.graphs;
        let removed = self.cuts.zip(path).and_then(|(cuts, path)| cuts.at(path));
        let dead = self
            .cuts
            .zip(path)
            .and_then(|(cuts, path)| cuts.vertices_at(path));
        let local = &graphs.terms[term];
        let mut adjacency = vec![Vec::new(); local.vertices as usize * states];
        for (a, b, id) in local.all_edges() {
            if removed.is_some_and(|edges| edges.contains(&id))
                || dead.is_some_and(|vertices| vertices.contains(&a) || vertices.contains(&b))
            {
                continue;
            }
            let alias = graphs.is_alias_edge(term, id);
            match metric {
                Metric::Undirected => {
                    edge(&mut adjacency, a as usize, b as usize, u32::from(!alias))
                }
                Metric::ValleyFree if alias => {
                    for slot in 0..states {
                        edge(
                            &mut adjacency,
                            a as usize * states + slot,
                            b as usize * states + slot,
                            0,
                        );
                    }
                }
                Metric::ValleyFree => {
                    for (start, end) in [(a, b), (b, a)] {
                        if !graphs.permits_step(term, id, start == a)
                            || !self.valley_class(term, start).transits()
                        {
                            continue;
                        }
                        let class = self.valley_class(term, end);
                        for slot in 0..states {
                            if let Some((phase, rank)) = enter(class, slot / 4, slot % 4) {
                                adjacency[start as usize * states + slot]
                                    .push((end as usize * states + phase * 4 + rank, 1));
                            }
                        }
                    }
                }
            }
        }
        adjacency
    }

    fn compose_adjacency(
        &mut self,
        term: TermId,
        marks: &[(&[(usize, u64)], u32)],
        path: Option<&Path>,
        metric: Metric,
    ) -> (Adjacency, Vec<usize>) {
        let states = metric.states();
        let graphs = self.graphs;
        let local = &graphs.terms[term];
        let mut adjacency = self.own_adjacency(term, path, metric);
        let mut terminals: Vec<_> = local.ports.iter().map(|&vertex| vertex as usize).collect();
        terminals.extend(marks.iter().map(|&(path, vertex)| {
            if path.is_empty() {
                vertex as usize
            } else {
                let id = adjacency.len() / states;
                adjacency.resize_with(adjacency.len() + states, Vec::new);
                id
            }
        }));
        for (index, placement) in local.children.iter().enumerate() {
            for run in &placement.runs {
                for cell in run.start..run.start + run.len {
                    let offset = (cell - run.start) as i64;
                    let mut boundary: Vec<_> = run
                        .wires
                        .iter()
                        .map(|wire| wire.map(|wire| (wire.base + offset * wire.step) as usize))
                        .collect();
                    let mut child_marks = Vec::new();
                    for (marker, &(path, vertex)) in marks.iter().enumerate() {
                        if let Some((&at, rest)) = path.split_first() {
                            if at == (index, cell) {
                                child_marks.push((rest, vertex));
                                boundary.push(Some(terminals[local.ports.len() + marker]));
                            }
                        }
                    }
                    if boundary.iter().flatten().count() < if states == 1 { 2 } else { 1 } {
                        continue;
                    }
                    let cut_path = child_cut_path(self.cuts, path, (index, cell));
                    if self
                        .cuts
                        .zip(cut_path.as_ref())
                        .is_some_and(|(cuts, path)| cuts.contains_scope(path))
                    {
                        continue;
                    }
                    let summary = if child_marks.is_empty() && cut_path.is_none() {
                        self.closed(placement.term, metric)
                    } else {
                        Rc::new(self.compose(
                            placement.term,
                            &child_marks,
                            cut_path.as_ref(),
                            metric,
                        ))
                    };
                    for (i, a) in boundary.iter().enumerate() {
                        let Some(a) = *a else { continue };
                        for (j, b) in boundary.iter().enumerate() {
                            let Some(b) = *b else { continue };
                            for x in 0..states {
                                for y in 0..states {
                                    let distance = summary[i * states + x][j * states + y];
                                    if distance < INF && (a, x) != (b, y) {
                                        adjacency[a * states + x].push((b * states + y, distance));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let terminals = terminals
            .into_iter()
            .flat_map(|vertex| vertex * states..(vertex + 1) * states)
            .collect::<Vec<_>>();
        (adjacency, terminals)
    }
}

fn collect_paths<S>(
    start: &S,
    distance: u32,
    cap: usize,
    mut branches: impl FnMut(&S, u32) -> Vec<(S, Neighbor)>,
) -> ShortestPaths {
    let mut result = ShortestPaths {
        paths: Vec::new(),
        complete: true,
    };
    let mut path = Vec::new();
    let mut stack = vec![branches(start, distance - 1)];
    while let Some(frame) = stack.last_mut() {
        let Some((state, hop)) = frame.pop() else {
            stack.pop();
            path.pop();
            continue;
        };
        let left = distance - stack.len() as u32;
        if left == 0 {
            if result.paths.len() == cap {
                result.complete = false;
                break;
            }
            path.push(hop);
            result.paths.push(path.clone());
            path.pop();
        } else {
            stack.push(branches(&state, left - 1));
            path.push(hop);
        }
    }
    result
}

fn tighten(upper: &mut [u32], row: &[u32], radius: u32) -> (u32, usize) {
    upper
        .iter_mut()
        .zip(row)
        .enumerate()
        .map(|(index, (upper, distance))| {
            *upper = (*upper).min(radius.saturating_add(*distance));
            (*upper, Reverse(index))
        })
        .max()
        .map(|(bound, Reverse(index))| (bound, index))
        .expect("a pivot has at least one member")
}

fn edge(adjacency: &mut [Vec<(usize, u32)>], a: usize, b: usize, length: u32) {
    adjacency[a].push((b, length));
    adjacency[b].push((a, length));
}

fn measure(adjacency: &[Vec<(usize, u32)>], source: usize, terminals: &[usize]) -> Vec<u32> {
    let distances = measure_all(adjacency, std::iter::once((source, 0)));
    terminals.iter().map(|&vertex| distances[vertex]).collect()
}

fn measure_all(
    adjacency: &[Vec<(usize, u32)>],
    seeds: impl IntoIterator<Item = (usize, u32)>,
) -> Vec<u32> {
    let mut distances = vec![INF; adjacency.len()];
    let mut heap = BinaryHeap::new();
    for (vertex, distance) in seeds {
        if distance < distances[vertex] {
            distances[vertex] = distance;
            heap.push(Reverse((distance, vertex)));
        }
    }
    while let Some(Reverse((distance, at))) = heap.pop() {
        if distance != distances[at] {
            continue;
        }
        for &(neighbor, weight) in &adjacency[at] {
            let next = distance.saturating_add(weight);
            if next < distances[neighbor] {
                distances[neighbor] = next;
                heap.push(Reverse((next, neighbor)));
            }
        }
    }
    distances
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::local_graph::{TermRows, TierRole, VClass, VertexRow};
    use fabric_analysis::reachability::{
        exact_terminal_path_bound, ExactTerminalPathBound, TerminalGraph,
    };

    #[test]
    fn local_incidence_visits_only_runs_that_can_touch_the_vertex() {
        use super::incidence::INCIDENCE_SOLVER_CALLS;
        use crate::term_graph::connectivity::{EdgeRun, LocalGraph, RankedEdgeRun};
        use fabric_model::affine::AffN;

        let compact = |base, id_base| EdgeRun {
            count: 3,
            outer: 2,
            a_base: base,
            a_step: -2,
            a_outer: 5,
            b_base: base + 2,
            b_step: 2,
            b_outer: -4,
            id_base,
            id_step: 1,
            id_outer: 3,
            unit: None,
        };
        let columns = |base, x, y| AffN {
            base,
            coef: vec![x, y],
        };
        let ranked = |base, id_base| RankedEdgeRun {
            dim: vec![3, 2],
            a: columns(base, -2, 5),
            b: columns(base + 2, 2, -4),
            id_base,
            unit: columns(0, 1, 3),
            lane: columns(0, 0, 0),
        };
        let mut local = LocalGraph {
            edges: vec![(10, 8, 4), (3, 10, 2), (10, 10, 1), (11, 9, 3)],
            edge_runs: (0..512)
                .map(|i| compact(100 + 16 * i, 100 + 6 * i))
                .collect(),
            ranked_edges: (0..512)
                .map(|i| ranked(100 + 16 * i64::from(i), 4_000 + 6 * i))
                .collect(),
            ..LocalGraph::default()
        };
        local.edge_runs.insert(211, compact(10, 6));
        local.ranked_edges.insert(118, ranked(10, 10_000));
        let exact: Vec<_> = local
            .edges
            .iter()
            .copied()
            .chain(local.edge_runs.iter().flat_map(|run| run.rows()))
            .chain(local.ranked_edges.iter().flat_map(|run| run.rows()))
            .filter(|&(a, b, _)| a == 10 || b == 10)
            .collect();
        assert_eq!(exact.len(), 7, "two matching rows in each signed run");
        INCIDENCE_SOLVER_CALLS.with(|count| count.set(0));
        let index = LocalIncidence::default();
        assert_eq!(index.rows(&local, 10).collect::<Vec<_>>(), exact);
        assert_eq!(INCIDENCE_SOLVER_CALLS.with(|count| count.get()), 2);
        // A coordinate inside both bounds but outside the image still needs the solver.
        assert!(index.rows(&local, 7).next().is_none());
    }

    #[test]
    fn local_incidence_keeps_the_whole_run_fallback_for_uncertain_bounds() {
        use super::incidence::INCIDENCE_SOLVER_CALLS;
        use crate::term_graph::connectivity::{LocalGraph, RankedEdgeRun};
        use fabric_model::affine::AffN;

        let constant = AffN {
            base: 7,
            coef: vec![0],
        };
        let local = LocalGraph {
            ranked_edges: vec![RankedEdgeRun {
                dim: vec![0],
                a: AffN {
                    base: 7,
                    coef: Vec::new(),
                },
                b: constant.clone(),
                id_base: 0,
                unit: constant.clone(),
                lane: constant,
            }],
            ..LocalGraph::default()
        };
        assert!(local.ranked_edges[0].incident_rows(10).is_err());
        INCIDENCE_SOLVER_CALLS.with(|count| count.set(0));
        let index = LocalIncidence::default();
        assert!(index.rows(&local, 10).next().is_none());
        assert_eq!(INCIDENCE_SOLVER_CALLS.with(|count| count.get()), 1);
    }

    #[test]
    fn a_domain_pivot_does_not_materialize_the_switch_port_matrix() {
        use crate::term_graph::local_graph::{End, InternalEdge, InternalEnd};
        let width = 32;
        let endpoint = |cell, pin| {
            InternalEnd::Terminal(End {
                path: vec![cell],
                pin,
            })
        };
        let mut root = TermRows {
            cells: vec![1; width as usize],
            internal_edges: (0..width)
                .map(|i| InternalEdge {
                    a: endpoint(i, 0),
                    b: endpoint(width, i),
                    attrs: Default::default(),
                })
                .collect(),
            ..Default::default()
        };
        root.cells.push(2);
        let host = TermRows {
            id: 1,
            vertices: vec![VertexRow {
                pin: Some(0),
                ..Default::default()
            }],
            ..Default::default()
        };
        let switch = TermRows {
            id: 2,
            vertices: (0..=width)
                .map(|idx| VertexRow {
                    idx,
                    pin: (idx < width).then_some(idx),
                    switching: idx == width,
                    ..Default::default()
                })
                .collect(),
            forwarding: (0..width).map(|i| (i, width)).collect(),
            ..Default::default()
        };
        let graphs = LocalGraphs::from_rows(&[root, host, switch], 0).unwrap();
        let members: Vec<_> = (0..width)
            .map(|i| Terminal {
                path: vec![graphs.cell_at[graphs.root][i as usize]],
                vertex: 0,
            })
            .collect();
        let mut distances = Distances::new(&graphs);
        let (verdict, proof) = distances
            .bound_with_proof(&members, 4, |t| Ok(Some(t.clone())))
            .unwrap();
        assert_eq!(verdict, Bound::Within);
        let proof = proof.unwrap();
        assert_eq!(
            (proof.observed_lower_bound, proof.certified_upper_bound),
            (4, 4)
        );
        assert_eq!(proof.endpoints, [0, 1]);
        assert_eq!(
            distances
                .bound(&members, 3, |t| Ok(Some(t.clone())))
                .unwrap(),
            Bound::Exceeded {
                from: 0,
                to: 1,
                distance: 4
            }
        );
        assert!(
            distances.closed.is_empty(),
            "a point-to-many proof built all pairs of switch ports"
        );
    }

    #[test]
    fn marked_component_proof_matches_the_boundary_distance_oracle() {
        use crate::term_graph::local_graph::{End, InternalEdge, InternalEnd};
        let endpoint = |child| {
            InternalEnd::Terminal(End {
                path: vec![child],
                pin: 0,
            })
        };
        let root = TermRows {
            id: 0,
            cells: vec![1, 1, 1],
            internal_edges: vec![InternalEdge {
                a: endpoint(0),
                b: endpoint(2),
                attrs: Default::default(),
            }],
            ..TermRows::default()
        };
        let child = TermRows {
            id: 1,
            vertices: vec![VertexRow {
                pin: Some(0),
                ..VertexRow::default()
            }],
            ..TermRows::default()
        };
        let graphs = LocalGraphs::from_rows(&[root, child], 0).unwrap();
        let port = |cell| Terminal {
            path: vec![(0, cell)],
            vertex: 0,
        };
        for (from, to, expected) in [(0, 2, true), (0, 1, false), (1, 1, true)] {
            assert_eq!(
                Distances::new(&graphs)
                    .distance(&port(from), &port(to))
                    .is_some(),
                expected
            );
            assert_eq!(connected(&graphs, &port(from), &port(to)), expected);
        }
        let mut distances = Distances::new(&graphs);
        let route = distances.shortest_paths(&port(0), &port(2), 1);
        assert!(route.complete);
        let [path] = route.paths.as_slice() else {
            panic!("expected one path: {route:?}");
        };
        let [hop] = path.as_slice() else {
            panic!("expected one hop: {path:?}");
        };
        assert!(hop.owner.is_empty(), "the root owns this edge");
        assert_eq!(hop.terminal, port(2));
        assert_eq!(
            distances.edge_ends(&hop.owner, hop.edge),
            Some((port(0), port(2)))
        );
    }

    #[test]
    fn saved_alternatives_preserve_shortest_ties_and_owned_edges() {
        let endpoint = |vertex| Terminal {
            path: Vec::new(),
            vertex,
        };
        // Two equal three-hop terminal sequences, one parallel relation, one longer path,
        // and an isolated terminal. Names reverse the stored index order.
        let graph = LocalGraphs::from_rows(
            &[TermRows {
                vertices: [
                    "start", "z", "a", "y", "b", "end", "long", "lonely", "longer", "l1", "l2",
                    "l3",
                ]
                .iter()
                .enumerate()
                .map(|(idx, name)| VertexRow {
                    idx: idx as u32,
                    pin_name: Some((*name).into()),
                    ..VertexRow::default()
                })
                .collect(),
                forwarding: vec![
                    (0, 1),
                    (0, 2),
                    (0, 2),
                    (1, 3),
                    (2, 4),
                    (3, 5),
                    (4, 5),
                    (0, 6),
                    (6, 8),
                    (8, 4),
                    (5, 9),
                    (9, 10),
                    (10, 11),
                ],
                ..TermRows::default()
            }],
            0,
        )
        .unwrap();
        let mut distances = Distances::new(&graph);
        let all = distances.shortest_paths(&endpoint(0), &endpoint(5), 3);
        assert!(all.complete);
        let witnesses: Vec<Vec<_>> = all
            .paths
            .iter()
            .map(|path| {
                path.iter()
                    .map(|hop| (hop.terminal.vertex, hop.edge))
                    .collect()
            })
            .collect();
        assert_eq!(
            witnesses,
            [
                vec![(2, 1), (4, 4), (5, 6)],
                vec![(2, 2), (4, 4), (5, 6)],
                vec![(1, 0), (3, 3), (5, 5)]
            ]
        );
        assert!(distances
            .nearby_distances_to(&endpoint(0), &endpoint(11), 2)
            .is_none());
        let long = distances.shortest_paths(&endpoint(0), &endpoint(11), 3);
        assert!(long.complete);
        assert_eq!(long.paths.len(), 3);
        for (long_path, short_path) in long.paths.iter().zip(&all.paths) {
            assert_eq!(&long_path[..3], short_path);
            assert_eq!(
                long_path[3..]
                    .iter()
                    .map(|hop| hop.terminal.vertex)
                    .collect::<Vec<_>>(),
                [9, 10, 11]
            );
        }
        let one = distances.shortest_paths(&endpoint(0), &endpoint(5), 1);
        assert!(!one.complete);
        assert_eq!(one.paths, all.paths[..1]);
        let zero = distances.shortest_paths(&endpoint(0), &endpoint(5), 0);
        assert!(!zero.complete);
        assert!(zero.paths.is_empty());
        let disconnected = distances.shortest_paths(&endpoint(0), &endpoint(7), 1);
        assert!(disconnected.complete);
        assert!(disconnected.paths.is_empty());
        let same = distances.shortest_paths(&endpoint(0), &endpoint(0), 0);
        assert!(same.complete);
        assert_eq!(same.paths, [Vec::new()]);
    }

    #[test]
    fn saved_alternatives_collapse_only_strands_of_the_same_named_cable() {
        use crate::term_graph::local_graph::{ChainRow, End, LinkName};
        let end = |cell| End {
            path: vec![cell],
            pin: 0,
        };
        let root = TermRows {
            cells: vec![1, 1],
            cell_names: vec!["from".into(), "to".into()],
            chains: [(0, 0), (0, 1), (1, 0), (1, 1)]
                .into_iter()
                .map(|(link, lane)| ChainRow {
                    link,
                    lane,
                    a: end(0),
                    b: end(1),
                    ..ChainRow::default()
                })
                .collect(),
            link_names: [(0, "cable[10]"), (1, "cable[2]")]
                .into_iter()
                .map(|(link, name)| LinkName {
                    link,
                    name: name.into(),
                    passive: false,
                })
                .collect(),
            ..TermRows::default()
        };
        let child = TermRows {
            id: 1,
            vertices: vec![VertexRow {
                pin: Some(0),
                pin_name: Some("p".into()),
                ..VertexRow::default()
            }],
            ..TermRows::default()
        };
        let graphs = LocalGraphs::from_rows(&[root, child], 0).unwrap();
        let terminal = |cell| Terminal {
            path: vec![(0, cell)],
            vertex: 0,
        };
        let mut distances = Distances::new(&graphs);
        let routes = distances.shortest_paths(&terminal(0), &terminal(1), 2);
        assert!(routes.complete);
        assert_eq!(routes.paths.len(), 2);
        for (path, unit) in routes.paths.iter().zip([1, 0]) {
            let [hop] = path.as_slice() else {
                panic!("expected one hop: {path:?}");
            };
            assert!(hop.owner.is_empty());
            assert_eq!(hop.terminal, terminal(1));
            assert_eq!(graphs.unit_of(0, hop.edge), Some(unit));
            assert_eq!(graphs.strand_of(0, hop.edge), Some(0));
        }
        let cuts = RouteFailures {
            edges: BTreeMap::from([(Vec::new(), graphs.edges_of_unit(0, 1).into_iter().collect())]),
            ..RouteFailures::default()
        };
        let remaining =
            Distances::with_failures(&graphs, &cuts).shortest_paths(&terminal(0), &terminal(1), 2);
        assert!(remaining.complete);
        assert_eq!(remaining.paths, routes.paths[1..]);
    }

    #[test]
    fn owned_aliases_are_zero_hops_even_when_they_have_different_addresses() {
        use crate::term_graph::local_graph::{End, InternalEdge, InternalEnd};
        let end = |cell| End {
            path: vec![cell],
            pin: 0,
        };
        let root = TermRows {
            cells: vec![1, 1],
            vertices: vec![VertexRow::default()],
            vertex_aliases: BTreeMap::from([(end(0), 0)]),
            internal_edges: vec![InternalEdge {
                a: InternalEnd::Terminal(end(0)),
                b: InternalEnd::Terminal(end(1)),
                attrs: Default::default(),
            }],
            ..TermRows::default()
        };
        let child = TermRows {
            id: 1,
            vertices: vec![VertexRow {
                pin: Some(0),
                ..VertexRow::default()
            }],
            ..TermRows::default()
        };
        let graph = LocalGraphs::from_rows(&[root, child], 0).unwrap();
        let child = |cell| Terminal {
            path: vec![(0, cell)],
            vertex: 0,
        };
        let own = Terminal {
            path: Vec::new(),
            vertex: 0,
        };
        let mut distances = Distances::new(&graph);
        assert_ne!(distances.owned(own.clone()), distances.owned(child(0)));
        assert_eq!(distances.distance(&own, &child(0)), Some(0));
        let mut fields = Distances::new(&graph);
        for sources in [
            vec![own.clone()],
            vec![child(1)],
            vec![own.clone(), child(1)],
        ] {
            for cell in 0..2 {
                let point = child(cell);
                let expected = sources
                    .iter()
                    .filter_map(|source| distances.distance(source, &point))
                    .min();
                let chain = fields
                    .boundary_distance_fields_from(&sources, &point.path)
                    .unwrap();
                assert_eq!(
                    chain.last().unwrap().vertex_distance(point.vertex),
                    expected
                );
            }
        }
        assert!(fields.closed.is_empty());
        assert_eq!(
            distances.shortest_paths(&own, &child(0), 1).paths,
            [Vec::new()]
        );
        assert!(distances.nearby_distances_to(&own, &child(1), 2).is_none());
        let route = distances.shortest_paths(&own, &child(1), 1);
        assert!(route.complete);
        assert_eq!(route.paths.len(), 1);
        assert_eq!(route.paths[0].len(), 1);
        assert_eq!(route.paths[0][0].terminal, child(1));
    }

    #[test]
    fn a_cable_failure_reopens_only_its_concrete_child_summary() {
        use crate::term_graph::local_graph::{ChainRow, End, InternalEdge, InternalEnd, LinkName};
        let terminal = |path| End { path, pin: 0 };
        let root = TermRows {
            cells: vec![1, 1],
            cell_names: vec!["branch[0]".into(), "branch[1]".into()],
            vertices: vec![
                VertexRow::default(),
                VertexRow {
                    idx: 1,
                    ..VertexRow::default()
                },
            ],
            internal_edges: (0..2)
                .flat_map(|branch| {
                    (0..2).map(move |side| InternalEdge {
                        a: InternalEnd::Vertex(side),
                        b: InternalEnd::Terminal(terminal(vec![branch, side])),
                        attrs: Default::default(),
                    })
                })
                .collect(),
            ..TermRows::default()
        };
        let branch = TermRows {
            id: 1,
            cells: vec![2, 2],
            chains: vec![ChainRow {
                link: 0,
                a: terminal(vec![0]),
                b: terminal(vec![1]),
                ..ChainRow::default()
            }],
            link_names: vec![LinkName {
                link: 0,
                name: "cable".into(),
                passive: false,
            }],
            ..TermRows::default()
        };
        let port = TermRows {
            id: 2,
            vertices: vec![VertexRow {
                pin: Some(0),
                ..VertexRow::default()
            }],
            ..TermRows::default()
        };
        let graphs = LocalGraphs::from_rows(&[root, branch, port], 0).unwrap();
        let endpoint = |vertex| Terminal {
            path: Vec::new(),
            vertex,
        };
        let from = endpoint(0);
        let to = endpoint(1);
        let all = Distances::new(&graphs).shortest_paths(&from, &to, 3);
        assert!(all.complete);
        assert_eq!(all.paths.len(), 2);

        let affected = |branches: std::ops::Range<u64>| RouteFailures {
            edges: branches
                .map(|cell| {
                    (
                        vec![(0, cell)],
                        graphs.edges_of_unit(1, 0).into_iter().collect(),
                    )
                })
                .collect(),
            ..RouteFailures::default()
        };
        let cuts = affected(0..1);
        let mut cut = Distances::with_failures(&graphs, &cuts);
        assert_eq!(cut.distance(&from, &to), Some(3));
        assert_eq!(cut.shortest_paths(&from, &to, 3).paths, all.paths[1..]);

        let cuts = affected(0..2);
        let mut cut = Distances::with_failures(&graphs, &cuts);
        assert_eq!(cut.distance(&from, &to), None);
        assert!(cut.shortest_paths(&from, &to, 3).paths.is_empty());
        assert_eq!(
            cut.bound(&[from, to], 3, |t| Ok(Some(t.clone()))).unwrap(),
            Bound::Unreachable { from: 0, to: 1 }
        );
    }

    #[test]
    fn bounded_valley_distances_keep_target_order_and_endpoint_transit_rules() {
        let graphs = LocalGraphs::from_rows(
            &[TermRows {
                vertices: (0..4)
                    .map(|idx| VertexRow {
                        idx,
                        class: VClass::Endpoint,
                        ..VertexRow::default()
                    })
                    .collect(),
                forwarding: vec![(0, 1), (1, 2)],
                ..TermRows::default()
            }],
            0,
        )
        .unwrap();
        let [source, middle, beyond, isolated] = std::array::from_fn(|vertex| Terminal {
            path: Vec::new(),
            vertex: vertex as u32,
        });
        let distances = Distances::new(&graphs);
        assert_eq!(
            distances.bounded_valley_distances(
                &source,
                &[
                    beyond.clone(),
                    middle.clone(),
                    source.clone(),
                    isolated,
                    middle.clone()
                ]
            ),
            Some(vec![None, Some(1), Some(0), None, Some(1)])
        );
        assert_eq!(
            distances.bounded_valley_distances(&middle, &[source, beyond]),
            Some(vec![Some(1), Some(1)])
        );
    }

    #[test]
    fn valley_field_reenters_root_and_reaches_a_second_child_at_the_same_phase() {
        use crate::term_graph::local_graph::{ChainRow, End};

        let vertex = |idx, tier| VertexRow {
            idx,
            pin: Some(idx),
            pin_name: Some(format!("p{idx}")),
            tier: Some(tier),
            class: VClass::Switching,
            ..VertexRow::default()
        };
        let own = |pin| End {
            pin,
            ..End::default()
        };
        let child = |cell, pin| End {
            path: vec![cell],
            pin,
        };
        let chain = |link, a, b| ChainRow {
            link,
            a,
            b,
            ..ChainRow::default()
        };

        // The only path crosses two child quotients and returns to the root
        // between them. When child 0 is a leaf, leaving its descent for the
        // next spine is a valley. A core in the same position is legal.
        for (first_rank, expected) in [(TierRole::Core, Some(5)), (TierRole::Leaf, None)] {
            let root = TermRows {
                id: 0,
                cells: vec![1, 2],
                vertices: vec![vertex(0, TierRole::Spine), vertex(1, TierRole::Spine)],
                chains: vec![
                    chain(0, own(0), child(0, 0)),
                    chain(1, child(0, 1), child(1, 0)),
                    chain(2, child(1, 1), own(1)),
                ],
                ..TermRows::default()
            };
            let child_term = |id, rank| TermRows {
                id,
                vertices: vec![vertex(0, rank), vertex(1, rank)],
                forwarding: vec![(0, 1)],
                ..TermRows::default()
            };
            let graph = LocalGraphs::from_rows(
                &[
                    root,
                    child_term(1, first_rank),
                    child_term(2, TierRole::Spine),
                ],
                0,
            )
            .unwrap();
            let mut distances = Distances::new(&graph);
            let mut seeds = [None; STATES];
            seeds[VertexClass::Rank(1).start_last()] = Some(0);
            let labels = distances
                .seeded_valley_field(graph.root, &[(0, seeds)])
                .unwrap();
            assert_eq!(labels.labels(1).into_iter().flatten().min(), expected);
            let points = [0, 1].map(|vertex| Terminal {
                path: Vec::new(),
                vertex,
            });
            // One source field can cross both child boundaries without ever
            // materializing a matrix of distances between every pair of ports.
            let mut scalar = Distances::new(&graph);
            let field = scalar.boundary_distance_field(&points[0], &[]).unwrap();
            assert_eq!(field.vertex_distance(1), Some(5));
            assert!(
                scalar.closed.is_empty(),
                "a source field built a port-pair matrix"
            );
            let paths = distances
                .valley_free_paths(&points[0], &points[1], 1)
                .unwrap();
            assert_eq!(paths.paths.first().map(|path| path.len() as u32), expected);
            assert_eq!(distances.distance(&points[0], &points[1]), Some(5));
            for (from, to) in [(0, 1), (1, 0)] {
                assert_eq!(
                    distances
                        .bounded_valley_distances(&points[from], std::slice::from_ref(&points[to])),
                    Some(vec![expected])
                );
            }

            seeds[VertexClass::Rank(1).start_last()] = None;
            seeds[4 + VertexClass::Rank(1).start_last()] = Some(0);
            let already_down = distances
                .seeded_valley_field(graph.root, &[(0, seeds)])
                .unwrap();
            assert_eq!(already_down.labels(1), [None; STATES]);

            let inside_first = Terminal {
                path: vec![graph.cell_at[graph.root][0]],
                vertex: 0,
            };
            let corner = if first_rank == TierRole::Core { 3 } else { 1 };
            let mut descending = [None; STATES];
            descending[4 + corner] = Some(0);
            let scope = vec![graph.cell_at[graph.root][1]];
            let fields = distances
                .seeded_valley_fields_from(&[(inside_first, descending)], &scope)
                .unwrap();
            assert_eq!(
                fields[0].labels(1).into_iter().flatten().min(),
                expected.map(|_| 4)
            );
            assert_eq!(
                fields[1].labels(1).into_iter().flatten().min(),
                expected.map(|_| 3)
            );
        }
    }

    #[test]
    fn valley_routes_obey_directed_edges_across_the_boundary_fold() {
        use super::super::local_graph::{EdgeAttrs, InternalEdge, InternalEnd};
        use fabric_model::internal_topology::EdgeFlow;

        let row = TermRows {
            vertices: (0..6)
                .map(|idx| VertexRow {
                    idx,
                    pin: Some(idx),
                    pin_name: Some(format!("p{idx}")),
                    class: VClass::Switching,
                    tier: Some(TierRole::Leaf),
                    ..Default::default()
                })
                .collect(),
            internal_edges: (0..6)
                .map(|idx| InternalEdge {
                    a: InternalEnd::Vertex(idx),
                    b: InternalEnd::Vertex((idx + 1) % 6),
                    attrs: EdgeAttrs {
                        flow: EdgeFlow::Forward,
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let graph = LocalGraphs::from_rows(&[row], 0).unwrap();
        let terminal = |vertex| Terminal {
            path: vec![],
            vertex,
        };
        let mut query = Distances::new(&graph);
        for (from, to, length) in [(0, 5, 5), (5, 0, 1)] {
            assert_eq!(
                query.bounded_valley_distances(&terminal(from), &[terminal(to)]),
                Some(vec![Some(length)])
            );
            let result = query
                .valley_free_paths(&terminal(from), &terminal(to), 2)
                .unwrap();
            let [path] = result.paths.as_slice() else {
                panic!("expected one directed route")
            };
            assert_eq!(path.len(), length as usize);
            assert!(result.complete);
        }
        let members = [vec![terminal(0), terminal(2), terminal(4)]];
        let impacts = query.single_failure_pairs(&members).unwrap();
        for v in 0..6 {
            let vertex = terminal(v);
            let expected_failed = if members[0].contains(&vertex) { 2 } else { 0 };
            assert_eq!(
                impacts.get(&vertex).copied().unwrap_or_default(),
                (0, expected_failed)
            );
        }
    }

    #[test]
    fn valley_free_boundaries_keep_the_last_rank_and_report_exact_caps() {
        let mut graph = LocalGraphs::from_rows(
            &[TermRows {
                vertices: [
                    TierRole::Spine,
                    TierRole::Leaf,
                    TierRole::Spine,
                    TierRole::Core,
                    TierRole::Core,
                    TierRole::Spine,
                    TierRole::Spine,
                    TierRole::Core,
                ]
                .into_iter()
                .enumerate()
                .map(|(idx, tier)| VertexRow {
                    idx: idx as u32,
                    pin_name: Some(format!("p{idx}")),
                    tier: Some(tier),
                    class: VClass::Switching,
                    ..VertexRow::default()
                })
                .collect(),
                forwarding: vec![
                    (0, 1),
                    (1, 2), // short physical route, with a forbidden ascent
                    (0, 3),
                    (0, 7),
                    (3, 4),
                    (7, 4),
                    (4, 5),
                    (5, 6),
                    (6, 2),
                ],
                ..TermRows::default()
            }],
            0,
        )
        .unwrap();
        let terminal = |vertex| Terminal {
            path: Vec::new(),
            vertex,
        };
        let mut distances = Distances::new(&graph);
        assert_eq!(
            distances
                .shortest_paths(&terminal(0), &terminal(2), 1)
                .paths[0]
                .len(),
            2
        );
        let full = distances
            .valley_free_paths(&terminal(0), &terminal(2), 2)
            .unwrap();
        assert!(full.complete);
        let mut up = [None; STATES];
        up[VertexClass::Rank(1).start_last()] = Some(0);
        let field = distances
            .seeded_valley_leaf_field(graph.root, &[(0, up)])
            .unwrap();
        assert_eq!(field.labels(2).into_iter().flatten().min(), Some(5));

        // From the same spine already descending, neither ascent via a
        // peer leaf nor ascent into either core is permitted.
        let mut down = [None; STATES];
        down[4 + VertexClass::Rank(1).start_last()] = Some(0);
        let field = distances
            .seeded_valley_leaf_field(graph.root, &[(0, down)])
            .unwrap();
        assert_eq!(field.labels(2), [None; STATES]);
        assert_eq!(
            field.labels(1)[4 + VertexClass::Rank(0).start_last()],
            Some(1)
        );
        let vertices = |hops: &[Neighbor]| {
            hops.iter()
                .map(|hop| hop.terminal.vertex)
                .collect::<Vec<_>>()
        };
        assert_eq!(vertices(&full.paths[0]), [3, 4, 5, 6, 2]);
        assert_eq!(vertices(&full.paths[1]), [7, 4, 5, 6, 2]);
        let cap = distances
            .valley_free_paths(&terminal(0), &terminal(2), 1)
            .unwrap();
        assert!(!cap.complete);
        assert_eq!(cap.paths, full.paths[..1]);
        let cut = RouteFailures {
            vertices: BTreeMap::from([(Vec::new(), BTreeSet::from([4]))]),
            ..RouteFailures::default()
        };
        let mut distances = Distances::with_failures(&graph, &cut);
        assert_eq!(
            distances.bounded_valley_distances(&terminal(0), &[terminal(2)]),
            None
        );
        assert_eq!(distances.distance(&terminal(0), &terminal(2)), Some(2));
        let disconnected = distances
            .valley_free_paths(&terminal(0), &terminal(2), 1)
            .unwrap();
        assert!(disconnected.complete);
        assert!(disconnected.paths.is_empty());

        // If the shorter path has an unresolved role, the legal minimum is
        // unproved. It cannot be discarded as if that vertex were blocked.
        graph.info[0][1].tier = None;
        graph.info[0][1].class = VClass::Unclassified;
        assert_eq!(
            Distances::new(&graph).bounded_valley_distances(&terminal(0), &[terminal(2)]),
            None
        );
        let error = Distances::new(&graph)
            .valley_free_paths(&terminal(0), &terminal(2), 1)
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("lacks a ranked or terminal role"));
    }

    struct Flat(Vec<(u32, u32)>);

    impl TerminalGraph for Flat {
        fn vertex_count(&self) -> u64 {
            9
        }
        fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32)) {
            for &(a, b) in &self.0 {
                if a == vertex {
                    visit(b);
                }
                if b == vertex {
                    visit(a);
                }
            }
        }
    }

    #[test]
    fn a_later_pivot_uses_the_flat_midpoint_tie() {
        let mut edges: Vec<_> = (0..6).map(|v| (v, v + 1)).collect();
        edges.extend([(0, 7), (7, 8), (8, 3)]);
        let flat = Flat(edges.clone());
        let graph = LocalGraphs::from_rows(
            &[TermRows {
                vertices: (0..9)
                    .map(|idx| VertexRow {
                        idx,
                        ..VertexRow::default()
                    })
                    .collect(),
                forwarding: edges,
                ..TermRows::default()
            }],
            0,
        )
        .unwrap();
        let symbols = [3, 0, 6];
        let members = symbols.map(|vertex| Terminal {
            path: Vec::new(),
            vertex,
        });
        let mut measured = 0;
        let got = Distances::new(&graph)
            .bound(&members, 5, |vertex| {
                measured += 1;
                Ok(Some(vertex.vertex))
            })
            .unwrap();
        let ExactTerminalPathBound::Exceeded {
            distance,
            endpoints,
        } = exact_terminal_path_bound(&flat, &symbols, 5)
        else {
            panic!("the flat failure is after the first pivot")
        };
        let Bound::Exceeded {
            from,
            to,
            distance: found,
        } = got
        else {
            panic!("the term bound must reject: {got:?}")
        };
        assert_ne!(from, 0);
        assert!(measured > 0);
        assert_eq!((found, (symbols[from], symbols[to])), (distance, endpoints));
    }

    #[test]
    fn shortest_predecessor_ties_can_share_a_single_midpoint() {
        let edges = vec![(0, 1), (1, 2), (2, 3), (2, 4), (3, 5), (4, 5), (5, 6)];
        let graph = LocalGraphs::from_rows(
            &[TermRows {
                vertices: (0..9)
                    .map(|idx| VertexRow {
                        idx,
                        ..VertexRow::default()
                    })
                    .collect(),
                forwarding: edges.clone(),
                ..TermRows::default()
            }],
            0,
        )
        .unwrap();
        let members = [0, 6].map(|vertex| Terminal {
            path: Vec::new(),
            vertex,
        });
        assert!(matches!(
            exact_terminal_path_bound(&Flat(edges), &[0, 6], 5),
            ExactTerminalPathBound::Within { diameter: 5, .. }
        ));
        assert_eq!(
            Distances::new(&graph)
                .bound(&members, 5, |_| Ok(None::<u32>))
                .unwrap(),
            Bound::Within
        );
    }

    #[test]
    fn divergent_midpoints_need_the_exact_order_to_choose_a_later_witness() {
        let edges = vec![
            (0, 1),
            (0, 4),
            (1, 3),
            (1, 5),
            (2, 3),
            (2, 5),
            (4, 5),
            (5, 6),
        ];
        let graph = LocalGraphs::from_rows(
            &[TermRows {
                vertices: (0..9)
                    .map(|idx| VertexRow {
                        idx,
                        ..VertexRow::default()
                    })
                    .collect(),
                forwarding: edges.clone(),
                ..TermRows::default()
            }],
            0,
        )
        .unwrap();
        let symbols = [1, 3, 2, 4, 6];
        let members = symbols.map(|vertex| Terminal {
            path: Vec::new(),
            vertex,
        });
        for reverse in [false, true] {
            let rank = |vertex| if reverse { 6 - vertex } else { vertex };
            let flat = Flat(edges.iter().map(|&(a, b)| (rank(a), rank(b))).collect());
            let expected = if reverse { (3, 4) } else { (4, 3) };
            let ExactTerminalPathBound::Exceeded {
                distance,
                endpoints,
            } = exact_terminal_path_bound(&flat, &symbols.map(rank), 2)
            else {
                panic!("a later pivot finds the three-hop witness");
            };
            assert_eq!(
                (distance, endpoints),
                (3, (rank(expected.0), rank(expected.1)))
            );
            let got = Distances::new(&graph)
                .bound(&members, 2, |vertex| Ok(Some(rank(vertex.vertex))))
                .unwrap();
            let Bound::Exceeded { from, to, distance } = got else {
                panic!("the saved graph must prove the same later witness: {got:?}");
            };
            assert_eq!((distance, (symbols[from], symbols[to])), (3, expected));
        }
        assert_eq!(
            Distances::new(&graph)
                .bound(&members, 2, |_| Ok(None::<u32>))
                .unwrap(),
            Bound::Unsupported
        );
    }
}
