//! Source-bound reachability domains and exact production-graph hop obligations.
use anyhow::{ensure, Context, Result};
use fabric_graph::{
    builder::GraphMetadata, types::EdgeBatchRow, EdgeId, EdgeSink, GraphError, HierarchyNodeId,
    HierarchyNodeSpec, ReachabilityScopeContract, VertexAttrs, VertexId,
};
use fabric_model::{nvlink_projection::NvlinkProjectionContext, FabricDef};
use fabric_verilog::{
    constraints::{ConstraintProperty as P, ConstraintSet, ConstraintValue},
    identity::{escape, HierarchyPath},
    specification::BoundSpecification,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A selected scalar/indexed HDL pin and its actual physical terminal binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalBindingEvidence {
    pub owner: HierarchyPath,
    pub interface: String,
    pub position: usize,
    pub hdl_index: Option<i64>,
    pub terminal: String,
}
/// Captured typed binding context, not a checked-design capability.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HopConstraints {
    pub scopes: BTreeMap<String, HierarchyPath>,
    pub pins: BTreeMap<String, TerminalBindingEvidence>,
}
pub(crate) fn named_domain_key(name: &str) -> String {
    format!("domain:{}", escape(name))
}
/// The words of `project` about a pin and a domain's members, shared with the term track
/// (`build::domains`).
pub(crate) fn no_pin_binding_message(pin: &str) -> String {
    format!("pin {pin} has no supported direct scalar/indexed terminal binding; select an interface of a specified part")
}
pub(crate) fn pin_outside_scope_message(pin: &str, scope: &str) -> String {
    format!("pin {pin} is outside domain scope {scope}")
}
/// The words of a pin that names no lowered terminal (shared with `build::whole_model_checks`).
pub(crate) fn not_lowered_message(pin: &str) -> String {
    format!(
        "pin {pin} does not identify a lowered terminal: it is no computer NIC port and no \
         terminal that a cable or a link ends on"
    )
}
pub(crate) const PIN_IDENTITY_MESSAGE: &str = "pin selector identity mismatch";
pub(crate) const DUPLICATE_TERMINAL_MESSAGE: &str =
    "duplicate physical terminal through aliased pin selectors";
pub(crate) const MISSING_PINS_MESSAGE: &str =
    "hop cap requires explicit RT_REACHABILITY_TERMINALS domain";
pub(crate) fn relevant(property: P) -> bool {
    matches!(
        property,
        P::ReachabilityTerminals
            | P::ProveCableFailures
            | P::MaxHopCount
            | P::MaxLatencyPs
            | P::MaxLatencyPathSpreadPs
            | P::MaxLatencyPairSpreadPs
    )
}

/// Protocol names come from the terminal's complete, bound mode set.
pub(crate) fn terminal_protocol_names(
    bound: &BoundSpecification,
    tail: &str,
) -> Result<BTreeSet<String>> {
    let Some(terminal) = bound
        .specification
        .terminals
        .iter()
        .find(|terminal| crate::build::domains::terminal_id_matches(&terminal.id, tail))
    else {
        return Ok(BTreeSet::new());
    };
    terminal
        .modes
        .iter()
        .map(|id| {
            let protocol = serde_json::to_value(bound.modes[id].protocol)?;
            Ok(protocol
                .as_str()
                .context("a terminal protocol has no name")?
                .to_owned())
        })
        .collect()
}

pub(crate) fn record_domain_terminal_protocols(
    fabric: &mut FabricDef,
    bound_at: impl FnMut(&str) -> Result<Option<std::sync::Arc<BoundSpecification>>>,
) -> Result<()> {
    fabric.domain_terminal_protocols = domain_terminal_protocols(fabric, bound_at)?;
    Ok(())
}

fn domain_terminal_protocols(
    fabric: &FabricDef,
    mut bound_at: impl FnMut(&str) -> Result<Option<std::sync::Arc<BoundSpecification>>>,
) -> Result<BTreeMap<String, Vec<String>>> {
    let mut result = BTreeMap::new();
    if fabric.required_reachability_domains.is_empty() {
        return Ok(result);
    }
    let nics: BTreeSet<_> = fabric.nic_port_paths().collect();
    for path in fabric.required_reachability_domains.values().flatten() {
        if nics.contains(path.as_str()) {
            continue;
        }
        let Some((owner, terminal)) = path.rsplit_once('/') else {
            continue;
        };
        if let Some(bound) = bound_at(owner)? {
            let protocols = terminal_protocol_names(&bound, terminal)?;
            if !protocols.is_empty() {
                result.insert(path.clone(), protocols.into_iter().collect());
            }
        }
    }
    Ok(result)
}

pub(crate) struct Bound {
    pub(crate) scope: String,
    max: u32,
    pub(crate) origins: String,
    pub(crate) clauses: Vec<fabric_verilog::constraints::ConstraintObligation>,
}

impl Bound {
    /// A bound from the parts the term track holds (`build::domains::HopBound`).
    pub(crate) fn from_parts(
        scope: String,
        max: u32,
        origins: String,
        clauses: Vec<fabric_verilog::constraints::ConstraintObligation>,
    ) -> Self {
        Self {
            scope,
            max,
            origins,
            clauses,
        }
    }
}

/// In-memory adjacency over what lowering emits: the same vertices and undirected edges a
/// GraphIR would hold, without writing one.
#[derive(Default)]
struct HopGraphSink {
    paths: Vec<String>,
    index_of: std::collections::HashMap<VertexId, u32>,
    edges: Vec<(u32, u32)>,
    vertices_complete: bool,
    /// RT-ARCH-818: keep what each edge is, so a second pass can weigh it. Off for a design with
    /// no latency bound, which then lowers exactly as before.
    record: bool,
    kinds: Vec<EdgeKind>,
    batches: u32,
    /// The cable name of each edge batch, by ordinal (recorded with the kinds): the tie key of a
    /// cable edge (RT-ARCH-1007).
    batch_names: Vec<String>,
    /// RT-ARCH-814 step 7m: keep what a unit's graph needs besides the adjacency (the parent path
    /// and kind of each vertex, the identity of each internal link). Off for every other use.
    unit: bool,
    parents: Vec<Option<String>>,
    vertex_kinds: Vec<fabric_graph::VertexKindDef>,
    link_ids: Vec<Option<String>>,
}

/// What a lowered edge is (RT-ARCH-818), recorded when a latency bound needs weights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    /// A strand of the physical link `fabric.connections[ordinal]`, between its two terminals.
    /// A link may cross panels; the route walk weighs all of it.
    Cable(u32),
    /// One of the two internal edges of a forwarding device: terminal `a` to the device's hub `b`
    /// (a crossbar, or the hub of a modelled device). The pair is one crossing.
    Forwarding,
    /// A link between internal parts of a modelled device. It states no latency.
    InternalLink,
}

impl HopGraphSink {
    fn into_graph(self) -> HopGraph {
        let vertices = self.paths.len();
        let mut offsets = vec![0u32; vertices + 1];
        for &(a, b) in &self.edges {
            offsets[a as usize + 1] += 1;
            offsets[b as usize + 1] += 1;
        }
        for i in 0..vertices {
            offsets[i + 1] += offsets[i];
        }
        let mut cursor = offsets.clone();
        let mut neighbors = vec![0u32; self.edges.len() * 2];
        let mut slot_edge = Vec::new();
        if self.record {
            slot_edge = vec![0u32; self.edges.len() * 2];
        }
        for (edge, &(a, b)) in self.edges.iter().enumerate() {
            neighbors[cursor[a as usize] as usize] = b;
            if self.record {
                slot_edge[cursor[a as usize] as usize] = edge as u32;
            }
            cursor[a as usize] += 1;
            neighbors[cursor[b as usize] as usize] = a;
            if self.record {
                slot_edge[cursor[b as usize] as usize] = edge as u32;
            }
            cursor[b as usize] += 1;
        }
        HopGraph {
            paths: self.paths,
            index_of: self.index_of,
            offsets,
            neighbors,
            edges: if self.record { self.edges } else { Vec::new() },
            kinds: self.kinds,
            slot_edge,
            weights: Vec::new(),
            marks: Vec::new(),
            batch_names: self.batch_names,
            keys: Vec::new(),
        }
    }

    fn add_row(
        &mut self,
        a: VertexId,
        b: VertexId,
        kind: EdgeKind,
        link: Option<&str>,
    ) -> fabric_graph::Result<()> {
        if !self.vertices_complete {
            return Err(GraphError::BuilderError(
                "Must call vertices_complete() before adding edges".into(),
            ));
        }
        let endpoint = |id: VertexId| {
            self.index_of.get(&id).copied().ok_or_else(|| {
                GraphError::BuilderError(format!("edge references unknown vertex {id}"))
            })
        };
        let (a, b) = (endpoint(a)?, endpoint(b)?);
        self.edges.push((a, b));
        if self.record {
            self.kinds.push(kind);
        }
        if self.unit {
            self.link_ids.push(link.map(str::to_owned));
        }
        Ok(())
    }
}

impl EdgeSink for HopGraphSink {
    fn set_typed_identity(
        &mut self,
        _hierarchy: Vec<HierarchyNodeSpec>,
        _reachability_scope: ReachabilityScopeContract,
    ) -> fabric_graph::Result<()> {
        Ok(())
    }

    fn add_vertex(&mut self, id: VertexId, attrs: VertexAttrs) -> fabric_graph::Result<()> {
        if self.vertices_complete {
            return Err(GraphError::BuilderError(
                "Cannot add vertices after vertices_complete()".into(),
            ));
        }
        let index = u32::try_from(self.paths.len()).map_err(|_| {
            GraphError::BuilderError("vertex cardinality exceeds u32 dense-index capacity".into())
        })?;
        if self.index_of.insert(id, index).is_some() {
            return Err(GraphError::BuilderError(format!(
                "duplicate vertex {id} at {}",
                attrs.path
            )));
        }
        self.paths.push(attrs.path);
        if self.unit {
            self.parents.push(attrs.parent_path);
            self.vertex_kinds.push(attrs.kind);
        }
        Ok(())
    }

    fn add_edge(
        &mut self,
        _id: EdgeId,
        a: VertexId,
        b: VertexId,
        _attrs: fabric_graph::EdgeAttrs,
    ) -> fabric_graph::Result<()> {
        self.add_row(a, b, EdgeKind::InternalLink, None)
    }

    fn add_forwarding_edge(
        &mut self,
        _id: EdgeId,
        a: VertexId,
        b: VertexId,
        _owner: HierarchyNodeId,
    ) -> fabric_graph::Result<()> {
        self.add_row(a, b, EdgeKind::Forwarding, None)
    }

    fn add_internal_link(
        &mut self,
        a: VertexId,
        b: VertexId,
        _owner: HierarchyNodeId,
        identity: &str,
    ) -> fabric_graph::Result<()> {
        self.add_row(a, b, EdgeKind::InternalLink, Some(identity))
    }

    fn add_edge_batch(
        &mut self,
        _cable: fabric_graph::types::EdgeCableEvidence<'_>,
        rows: &mut dyn Iterator<Item = EdgeBatchRow>,
    ) -> fabric_graph::Result<()> {
        let ordinal = self.batches;
        self.batches += 1;
        if self.record {
            self.batch_names.push(
                fabric_model::path_order::least_path(_cable.segment_cable_names)
                    .unwrap_or(_cable.cable_name)
                    .to_owned(),
            );
        }
        for row in rows {
            self.add_row(row.a, row.b, EdgeKind::Cable(ordinal), None)?;
        }
        Ok(())
    }

    fn vertices_complete(&mut self) -> fabric_graph::Result<()> {
        self.vertices_complete = true;
        Ok(())
    }

    fn finish(&mut self) -> fabric_graph::Result<GraphMetadata> {
        Err(GraphError::BuilderError(
            "the hop graph sink is read in memory and is never finished".into(),
        ))
    }
}

/// The graph of one unit of a design (RT-ARCH-814 step 7m): what lowering emits for the contents
/// of a fabric that holds one placement of a term, with what the analysis of its islands reads.
/// Vertices and edges are in emission order.
#[derive(Debug, Clone, Default)]
pub struct UnitGraph {
    pub paths: Vec<String>,
    /// The parent device (hierarchy node) path of each vertex.
    pub parent_paths: Vec<Option<String>>,
    pub kinds: Vec<fabric_graph::VertexKindDef>,
    /// The kind of each vertex's parent hierarchy node (`Other` for a component of an internal
    /// topology; `None` when the vertex has no parent).
    pub parent_kinds: Vec<Option<fabric_graph::HierarchyKind>>,
    /// Whether the vertex is the `#crossbar` of a switch or computer of the fabric (not that of a
    /// forwarding owner of an internal topology).
    pub device_crossbar: Vec<bool>,
    /// Whether the vertex belongs to a composite switch (RT-ARCH-1003): a port of it, or a vertex of
    /// a part the switch holds (a chip, a link between chips). The whole tray is part of the cabled
    /// fabric. Empty when the graph holds no composite switch.
    pub composite_owned: Vec<bool>,
    pub edges: Vec<(u32, u32)>,
    pub edge_kinds: Vec<EdgeKind>,
    /// The identity an internal link was given, per edge (`None` for every other edge).
    pub link_ids: Vec<Option<String>>,
}

/// A unit holds the rows at or under its placement, and the row of the placement itself names a
/// parent above it: the hierarchy has a dangling parent, which the validation of the topology view
/// refuses. The unit is lowered with those rows made roots (the lowering reads a hierarchy row for
/// its owner and kind, never for its parent); a fabric with no dangling parent is lowered as it is.
fn without_dangling_parents(fabric: &FabricDef) -> std::borrow::Cow<'_, FabricDef> {
    fn dangling(rows: &[fabric_model::GraphHierarchyNodeDef]) -> bool {
        let known: std::collections::HashSet<&str> =
            rows.iter().map(|row| row.path.as_str()).collect();
        rows.iter().any(|row| {
            row.parent_path
                .as_deref()
                .is_some_and(|parent| !known.contains(parent))
        })
    }
    fn detach(rows: &mut [fabric_model::GraphHierarchyNodeDef]) {
        let known: std::collections::HashSet<String> =
            rows.iter().map(|row| row.path.clone()).collect();
        for row in rows {
            if row.parent_path.as_ref().is_some_and(|p| !known.contains(p)) {
                row.parent_path = None;
            }
        }
    }
    let view = fabric.internal_topology.as_ref().map(|v| &v.hierarchy[..]);
    if !dangling(&fabric.graph_hierarchy) && !view.is_some_and(dangling) {
        return std::borrow::Cow::Borrowed(fabric);
    }
    let mut owned = fabric.clone();
    detach(&mut owned.graph_hierarchy);
    if let Some(view) = &mut owned.internal_topology {
        detach(&mut view.hierarchy);
    }
    std::borrow::Cow::Owned(owned)
}

/// Lower the contents of a unit's fabric and keep its graph (RT-ARCH-814 step 7m).
pub fn unit_graph(fabric: &FabricDef) -> Result<UnitGraph> {
    let fabric = &*without_dangling_parents(fabric);
    // Lowering and the unit's envelope classification read the same immutable topology.
    let _topology = fabric.topology_scope();
    let mut sink = HopGraphSink {
        record: true,
        unit: true,
        ..Default::default()
    };
    crate::graph_lowering::lower_unit_contents(fabric, &mut sink)
        .context("lowering the contents of a unit")?;
    let internal = fabric.internal_graph().map_err(anyhow::Error::msg)?;
    let mut hierarchy: std::collections::HashMap<String, fabric_graph::HierarchyKind> =
        std::collections::HashMap::new();
    let mut parent_of: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    for node in internal.lowered_hierarchy(&fabric.graph_hierarchy) {
        parent_of.insert(node.path.clone(), node.parent_path.clone());
        let kind = match &node.kind {
            fabric_model::internal_graph::LoweredKind::Physical(kind) => {
                crate::graph_lowering::graph_hierarchy_kind(
                    kind,
                    fabric.topology_scopes.get(&node.path).copied(),
                )
                .with_context(|| {
                    format!(
                        "topology-scope hierarchy node '{}' has no persisted role",
                        node.path
                    )
                })?
            }
            fabric_model::internal_graph::LoweredKind::Component {
                name,
                forwarding_owner,
            } => crate::graph_lowering::component_hierarchy_kind(name, *forwarding_owner).kind(),
        };
        hierarchy.insert(node.path, kind);
    }
    let devices: std::collections::HashSet<&str> = fabric
        .switches
        .iter()
        .map(|s| s.path.as_str())
        .chain(fabric.computes.iter().map(|c| c.path.as_str()))
        .chain(fabric.groups.iter().flat_map(|group| {
            group
                .switches
                .iter()
                .map(|s| s.path.as_str())
                .chain(group.computes.iter().map(|c| c.path.as_str()))
        }))
        .collect();
    // The crossbar of an NVLink envelope (an NVLink switch, a computer whose ports belong to its
    // chips) belongs to the owner the projection names, not to the device.
    let projection_context = fabric_model::nvlink_projection::NvlinkProjectionContext::new(fabric);
    let envelopes = &projection_context
        .nvlink_projection()
        .map_err(anyhow::Error::msg)?
        .envelopes;
    let mut parent_kinds = Vec::with_capacity(sink.paths.len());
    let mut device_crossbar = Vec::with_capacity(sink.paths.len());
    for (index, parent) in sink.parents.iter().enumerate() {
        parent_kinds.push(match parent {
            None => None,
            Some(parent) => Some(*hierarchy.get(parent).with_context(|| {
                format!(
                    "{} has a parent device {parent} that no hierarchy row of the unit names",
                    sink.paths[index]
                )
            })?),
        });
        device_crossbar.push(
            sink.vertex_kinds[index].well_known() == Some(fabric_graph::NodeType::CrossbarPort)
                && parent
                    .as_deref()
                    .is_some_and(|p| devices.contains(p) && !envelopes.contains(p)),
        );
    }
    // The vertices of a composite switch: a vertex whose owning node is the switch or has it above.
    let composites = fabric.composite_switches();
    let composite_owned = if composites.is_empty() {
        Vec::new()
    } else {
        sink.parents
            .iter()
            .map(|parent| {
                let mut at = parent.as_deref();
                while let Some(node) = at {
                    if composites.contains(node) {
                        return true;
                    }
                    at = parent_of.get(node).and_then(|up| up.as_deref());
                }
                false
            })
            .collect()
    };
    Ok(UnitGraph {
        composite_owned,
        paths: sink.paths,
        parent_paths: sink.parents,
        kinds: sink.vertex_kinds,
        parent_kinds,
        device_crossbar,
        edges: sink.edges,
        edge_kinds: sink.kinds,
        link_ids: sink.link_ids,
    })
}

pub(crate) struct HopGraph {
    paths: Vec<String>,
    index_of: std::collections::HashMap<VertexId, u32>,
    offsets: Vec<u32>,
    neighbors: Vec<u32>,
    /// Recorded for a latency bound only: each edge's endpoints and kind, the edge each
    /// adjacency slot belongs to, and the slot weights (half-picoseconds, an unstated figure
    /// counted as zero). With no weights every edge weighs 1: the hop graph.
    pub(crate) edges: Vec<(u32, u32)>,
    pub(crate) kinds: Vec<EdgeKind>,
    slot_edge: Vec<u32>,
    weights: Vec<u64>,
    /// Per adjacency slot: whether the edge's weight is unstated (empty: none is).
    marks: Vec<bool>,
    /// The cable name of each edge batch, by ordinal.
    batch_names: Vec<String>,
    /// Per adjacency slot: the rank of the edge's instance path under the natural path order, the
    /// tie key of the shortest paths (RT-ARCH-1007; empty: no keys, every edge key 0). A cable
    /// edge is named by its cable's path, any other edge by the path of the pin it enters.
    keys: Vec<u32>,
}

impl HopGraph {
    pub(crate) fn vertex_by_path(&self, path: &str) -> Option<u32> {
        let index = *self.index_of.get(&VertexId::from_path(path))?;
        (self.paths[index as usize] == path).then_some(index)
    }

    pub(crate) fn path(&self, vertex: u32) -> &str {
        &self.paths[vertex as usize]
    }

    /// Weigh every edge: `weight_of_edge[e]` is the weight of edge `e`.
    pub(crate) fn set_edge_weights(&mut self, weight_of_edge: &[u64]) {
        self.weights = self
            .slot_edge
            .iter()
            .map(|&edge| weight_of_edge[edge as usize])
            .collect();
        self.set_edge_keys();
    }

    /// Name the cable of each edge batch, by ordinal (a graph built from rows, not from a lowering):
    /// the tie key of a cable edge is the least of its segments' paths.
    pub(crate) fn set_batch_names(&mut self, names: Vec<String>) {
        self.batch_names = names;
    }

    /// Rank the instance path of every adjacency slot's edge (RT-ARCH-1007): distinct edges have
    /// distinct paths, so equal-length shortest paths are ordered with no residual tie.
    fn set_edge_keys(&mut self) {
        if self.slot_edge.is_empty() {
            return;
        }
        let names = self
            .slot_edge
            .iter()
            .zip(&self.neighbors)
            .map(|(&edge, &neighbor)| {
                // A named cable keys on its least segment. Other edges key on the pin entered.
                if let Some(EdgeKind::Cable(batch)) = self.kinds.get(edge as usize) {
                    if let Some(name) = self
                        .batch_names
                        .get(*batch as usize)
                        .filter(|n| !n.is_empty())
                    {
                        return name.as_str();
                    }
                }
                self.paths[neighbor as usize].as_str()
            });
        let mut ranks = HashMap::new();
        for name in names.clone() {
            ranks.entry(name).or_insert(0);
        }
        let mut ordered: Vec<_> = ranks.iter_mut().collect();
        ordered.sort_unstable_by(|(a, _), (b, _)| fabric_model::path_order::compare_paths(a, b));
        for (rank, (_, value)) in ordered.into_iter().enumerate() {
            *value = rank as u32;
        }
        self.keys = names.map(|name| ranks[name]).collect();
    }

    /// Mark the edges whose weight is unstated: `unstated[e]` is true for edge `e`.
    pub(crate) fn set_edge_marks(&mut self, unstated: &[bool]) {
        self.marks = self
            .slot_edge
            .iter()
            .map(|&edge| unstated[edge as usize])
            .collect();
    }

    /// The edges leaving `vertex` as (neighbour, edge, weight), in adjacency order.
    pub(crate) fn edges_of(&self, vertex: u32) -> impl Iterator<Item = (u32, u32, u64)> + '_ {
        let range =
            self.offsets[vertex as usize] as usize..self.offsets[vertex as usize + 1] as usize;
        range.map(move |slot| {
            (
                self.neighbors[slot],
                self.slot_edge[slot],
                self.weights.get(slot).copied().unwrap_or(1),
            )
        })
    }
}

impl fabric_analysis::reachability::TerminalGraph for HopGraph {
    fn vertex_count(&self) -> u64 {
        self.paths.len() as u64
    }

    fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32)) {
        let range =
            self.offsets[vertex as usize] as usize..self.offsets[vertex as usize + 1] as usize;
        for &neighbor in &self.neighbors[range] {
            visit(neighbor);
        }
    }

    fn for_each_weighted_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64)) {
        let range =
            self.offsets[vertex as usize] as usize..self.offsets[vertex as usize + 1] as usize;
        if self.weights.is_empty() {
            for &neighbor in &self.neighbors[range] {
                visit(neighbor, 1);
            }
        } else {
            for slot in range {
                visit(self.neighbors[slot], self.weights[slot]);
            }
        }
    }

    fn for_each_marked_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64, bool)) {
        let range =
            self.offsets[vertex as usize] as usize..self.offsets[vertex as usize + 1] as usize;
        for slot in range {
            visit(
                self.neighbors[slot],
                self.weights.get(slot).copied().unwrap_or(1),
                self.marks.get(slot).copied().unwrap_or(false),
            );
        }
    }

    fn for_each_keyed_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64, u32)) {
        let range =
            self.offsets[vertex as usize] as usize..self.offsets[vertex as usize + 1] as usize;
        for slot in range {
            visit(
                self.neighbors[slot],
                self.weights.get(slot).copied().unwrap_or(1),
                self.keys.get(slot).copied().unwrap_or(0),
            );
        }
    }
}

/// Run `f` with the latency spread's size budget forced to `budget` on this thread (RT-ARCH-818;
/// a test hook for the size guard).
pub fn with_latency_spread_budget<T>(budget: u64, f: impl FnOnce() -> T) -> T {
    crate::verilog_latency::with_spread_budget(budget, f)
}

/// Run `f` with every latency tally on this thread checked against the per-terminal reference
/// tally (RT-ARCH-818; a test hook, a difference panics).
pub fn with_latency_oracle<T>(f: impl FnOnce() -> T) -> T {
    crate::verilog_latency::with_latency_oracle(f)
}

/// The figures every latency assessment inside `f` built (RT-ARCH-814 step 4b.5c; a test hook,
/// the flat figures the term track's are compared with).
pub fn with_figure_probe<T>(f: impl FnOnce() -> T) -> (T, Vec<FigureReport>) {
    crate::verilog_latency::with_figure_probe(f)
}

pub use crate::verilog_latency::{FigureReport, FigureView};

/// The flat hop graph of a fabric as lowering emits it: the vertex paths in index order, the edges
/// as pairs of vertex indices in emission order, and what each edge is (RT-ARCH-814 step 4b.6-1b;
/// a test hook, the order the term track's flat order keys are compared with).
pub struct FlatHops {
    pub paths: Vec<String>,
    pub edges: Vec<(u32, u32)>,
    pub kinds: Vec<EdgeKind>,
}

/// Lower any fabric into the in-memory hop graph (not only a hop-bounded one) and return it.
pub fn flat_hop_graph(fabric: &FabricDef) -> Result<FlatHops> {
    let projection = NvlinkProjectionContext::new(fabric);
    let scope = crate::native_reachability_scope_contract(fabric)?;
    crate::graph_lowering::check_lowering_preconditions(&projection)?;
    let mut sink = HopGraphSink {
        record: true,
        ..Default::default()
    };
    crate::graph_lowering::lower_fabric_to_graph_with_projection(&projection, scope, &mut sink)?;
    let graph = sink.into_graph();
    Ok(FlatHops {
        paths: graph.paths,
        edges: graph.edges,
        kinds: graph.kinds,
    })
}

/// The latency bounds of `bounds` over the flat lowering of `fabric`: the check the term track's
/// latency fold falls back to for a domain it cannot certify (RT-ARCH-814 step 4b.6-1e). The
/// hop bounds are checked first, as in the build.
pub fn flat_latency_bounds(
    fabric: &FabricDef,
    bounds: &[crate::build::domains::HopBound],
    constraints: &ConstraintSet,
    components: &crate::verilog::BoundComponents,
    configurations: &BTreeMap<String, crate::verilog_constraints::ConfiguredCable>,
    mode: fabric_model::optical::ConstraintMode,
) -> Result<fabric_model::latency::LatencyBounds> {
    let bounds: Vec<Bound> = bounds
        .iter()
        .map(|b| Bound::from_parts(b.scope.clone(), b.max, b.origins.clone(), b.clauses.clone()))
        .collect();
    validate_graph_with_latency(
        fabric,
        &bounds,
        constraints,
        Some(&crate::verilog_latency::LatencyInputs {
            components,
            configurations,
            mode,
        }),
    )
}

impl Bound {
    /// A bound with no clauses, for the tally's unit tests.
    #[cfg(test)]
    pub(crate) fn synthetic(scope: &str) -> Self {
        Self {
            scope: scope.to_owned(),
            max: 0,
            origins: String::new(),
            clauses: Vec::new(),
        }
    }
}

impl HopGraph {
    /// A graph of named vertices and kinded edges, in the order given: the tally's unit tests, and
    /// the ancestor subgraph of a reported path (RT-ARCH-814 step 4b.6-1f). Its vertex lookup by
    /// path is not built.
    pub(crate) fn synthetic(paths: &[String], edges: &[(u32, u32, EdgeKind)]) -> Self {
        HopGraphSink {
            paths: paths.to_vec(),
            edges: edges.iter().map(|&(a, b, _)| (a, b)).collect(),
            vertices_complete: true,
            record: true,
            kinds: edges.iter().map(|&(_, _, kind)| kind).collect(),
            ..Default::default()
        }
        .into_graph()
    }
}

/// The smallest latency clause of a bound, in picoseconds (RT-ARCH-818).
pub(crate) fn latency_cap(bound: &Bound) -> Option<u64> {
    bound
        .clauses
        .iter()
        .filter_map(|clause| match (&clause.property, &clause.value) {
            (P::MaxLatencyPs, ConstraintValue::Unsigned(value)) => Some(*value),
            _ => None,
        })
        .min()
}

/// The smallest clause of one spread property of a bound, in picoseconds (RT-ARCH-818); zero is
/// a bound.
pub(crate) fn spread_cap(bound: &Bound, property: P) -> Option<u64> {
    bound
        .clauses
        .iter()
        .filter_map(|clause| match (&clause.property, &clause.value) {
            (p, ConstraintValue::Unsigned(value)) if *p == property => Some(*value),
            _ => None,
        })
        .min()
}

/// Whether a domain carries any latency property, and so is assessed.
pub(crate) fn latency_assessed(bound: &Bound) -> bool {
    latency_cap(bound).is_some()
        || spread_cap(bound, P::MaxLatencyPathSpreadPs).is_some()
        || spread_cap(bound, P::MaxLatencyPairSpreadPs).is_some()
}

/// Whether a property is one of the three latency properties.
pub(crate) fn is_latency_property(property: P) -> bool {
    matches!(
        property,
        P::MaxLatencyPs | P::MaxLatencyPathSpreadPs | P::MaxLatencyPairSpreadPs
    )
}

/// The clauses that concern the hop bound: the membership and the hop cap, not the latency
/// properties, so a latency clause never changes what a hop failure names.
fn hop_clauses(
    bound: &Bound,
) -> impl Iterator<Item = &fabric_verilog::constraints::ConstraintObligation> {
    bound
        .clauses
        .iter()
        .filter(|clause| !is_latency_property(clause.property))
}

#[cfg(test)]
fn validate_graph_input(
    fabric: &FabricDef,
    bounds: &[Bound],
    constraints: &ConstraintSet,
) -> Result<()> {
    validate_graph_with_latency(fabric, bounds, constraints, None).map(|_| ())
}

/// The words of a hop failure after the domain's name: the pair of terminals and what is wrong
/// with it. Shared by the flat check and the term track's, so the two say the same thing.
pub fn hop_failure_words(failure: HopFailure<'_>) -> String {
    match failure {
        HopFailure::Exceeded {
            distance,
            max,
            from,
            to,
        } => format!("path {from} -> {to} is {distance} graph-edge hops, exceeding {max}"),
        HopFailure::Unreachable { from, to } => {
            format!("required terminals {from} -> {to} are unreachable (not a finite hop distance)")
        }
    }
}

/// A hop failure, by the paths of the pair it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HopFailure<'a> {
    Exceeded {
        distance: u32,
        max: u32,
        from: &'a str,
        to: &'a str,
    },
    Unreachable {
        from: &'a str,
        to: &'a str,
    },
}

/// The rejection of a hop domain over its bound, as the constraint rejection words it.
pub fn hop_rejection_words(origins: &str, scope: &str, failure: &str) -> String {
    format!("{origins}: hop domain {scope}: {failure}")
}

/// The failure of one domain's hop bound over a lowered graph, in words (`None`: the bound
/// holds).
fn hop_failure_text(
    graph: &HopGraph,
    terminals: &[u32],
    max: u32,
    scope: &str,
) -> Result<Option<String>> {
    use fabric_analysis::reachability::{
        exact_terminal_path_bound, ExactTerminalPathBound as Outcome,
    };
    Ok(Some(
        match exact_terminal_path_bound(graph, terminals, max) {
            Outcome::Within { .. } | Outcome::WithinBound { .. } => return Ok(None),
            Outcome::Exceeded {
                distance,
                endpoints,
            } => hop_failure_words(HopFailure::Exceeded {
                distance,
                max,
                from: graph.path(endpoints.0),
                to: graph.path(endpoints.1),
            }),
            Outcome::Unreachable { endpoints } => hop_failure_words(HopFailure::Unreachable {
                from: graph.path(endpoints.0),
                to: graph.path(endpoints.1),
            }),
            _ => anyhow::bail!("invalid exact graph terminal set in {scope}"),
        },
    ))
}

/// The first hop bound of `bounds` the fabric breaks over its production lowering, with the
/// rejection's words (RT-ARCH-814 step 4b.6-1d: the flat check of a design the skeleton does not
/// model, and the oracle's reference). The fabric holds the domains' members.
pub fn flat_hop_failure(
    fabric: &FabricDef,
    bounds: &[crate::build::domains::HopBound],
) -> Result<Option<(usize, String)>> {
    if bounds.is_empty() {
        return Ok(None);
    }
    let projection = NvlinkProjectionContext::new(fabric);
    let scope = crate::native_reachability_scope_contract(fabric)?;
    crate::graph_lowering::check_lowering_preconditions(&projection)?;
    let mut sink = HopGraphSink::default();
    crate::graph_lowering::lower_fabric_to_graph_with_projection(&projection, scope, &mut sink)?;
    let graph = sink.into_graph();
    for (i, bound) in bounds.iter().enumerate() {
        let terminals = fabric.required_reachability_domains[&bound.scope]
            .iter()
            .map(|p| {
                graph
                    .vertex_by_path(p)
                    .with_context(|| format!("missing graph terminal {p}"))
            })
            .collect::<Result<Vec<_>>>()?;
        if let Some(failure) = hop_failure_text(&graph, &terminals, bound.max, &bound.scope)? {
            return Ok(Some((
                i,
                hop_rejection_words(&bound.origins, &bound.scope, &failure),
            )));
        }
    }
    Ok(None)
}

/// The hop bounds and the latency bounds over one lowering of the fabric (RT-ARCH-818): the
/// latency bound is the same shortest-path fold with the weight each edge states, so it reads the
/// graph the hop bound reads. Hop bounds are checked first and are unchanged by it.
fn validate_graph_with_latency(
    fabric: &FabricDef,
    bounds: &[Bound],
    constraints: &ConstraintSet,
    latency: Option<&crate::verilog_latency::LatencyInputs<'_>>,
) -> Result<fabric_model::latency::LatencyBounds> {
    let mode = latency.map_or_else(Default::default, |inputs| inputs.mode);
    // Lowering here only serves the bounds; the production lowering checks the rest.
    if bounds.is_empty() {
        return Ok(fabric_model::latency::LatencyBounds::none(mode));
    }
    let latency_bounded = bounds.iter().any(latency_assessed);
    ensure!(
        !latency_bounded || latency.is_some(),
        "a latency bound needs the bound components and link configurations"
    );
    let fresh_projection = NvlinkProjectionContext::new(fabric);
    let projection = &fresh_projection;
    let fabric = projection.fabric();
    let scope = crate::native_reachability_scope_contract(fabric)?;
    fabric_model::stage_timing::mark("hops_scope_contract");
    // The bounds only need adjacency and terminal paths, so lowering streams into memory
    // instead of writing, encoding and reopening a GraphIR directory (RT-ARCH-760).
    crate::graph_lowering::check_lowering_preconditions(projection)?;
    fabric_model::stage_timing::mark("hops_lowering_preconditions");
    let mut sink = HopGraphSink {
        record: latency_bounded,
        ..Default::default()
    };
    crate::graph_lowering::lower_fabric_to_graph_with_projection(projection, scope, &mut sink)?;
    fabric_model::stage_timing::mark("hops_graph_lowered");
    let mut graph = sink.into_graph();
    fabric_model::stage_timing::mark("hops_graph_built");
    let mut domain_terminals = Vec::with_capacity(bounds.len());
    for bound in bounds {
        let terminals = fabric.required_reachability_domains[&bound.scope]
            .iter()
            .map(|p| {
                graph
                    .vertex_by_path(p)
                    .with_context(|| format!("missing graph terminal {p}"))
            })
            .collect::<Result<Vec<_>>>()?;
        let outcome = hop_failure_text(&graph, &terminals, bound.max, &bound.scope)?;
        domain_terminals.push(terminals);
        let Some(failure) = outcome else { continue };
        return Err(
            crate::verilog_constraints::ConstraintRejection::new(hop_rejection_words(
                &bound.origins,
                &bound.scope,
                &failure,
            ))
            .with_obligations(hop_clauses(bound), constraints)
            .into(),
        );
    }
    fabric_model::stage_timing::mark("hops_domain_bounds");
    let Some(inputs) = latency.filter(|_| latency_bounded) else {
        return Ok(fabric_model::latency::LatencyBounds::none(mode));
    };
    crate::verilog_latency::assess(
        &mut graph,
        projection,
        bounds,
        &domain_terminals,
        constraints,
        inputs,
    )
}

#[cfg(test)]
mod projection_order_tests {
    use super::*;

    fn malformed_topology() -> FabricDef {
        let mut fabric = FabricDef::new("hop-projection-order");
        fabric.add_switch(fabric_model::SwitchDef {
            path: "sw".into(),
            tier: "leaf".into(),
            num_ports: 2,
            ports: (0..2)
                .map(|index| fabric_model::PortDef {
                    index,
                    path: format!("port-{index}"),
                    direction: fabric_model::PortDirection::Fabric,
                })
                .collect(),
            ..Default::default()
        });
        fabric.internal_topology = Some(Default::default());
        fabric
    }

    fn check(fabric: &FabricDef, bounded: bool) -> Result<()> {
        let bounds = if bounded {
            vec![Bound {
                scope: "unused-before-rejection".into(),
                max: 4,
                origins: "guard".into(),
                clauses: vec![],
            }]
        } else {
            vec![]
        };
        let constraints = ConstraintSet {
            profile: "guard".into(),
            tcl_version: "guard".into(),
            source_documents: Default::default(),
            domains: Default::default(),
            planes: Default::default(),
            contracts: Default::default(),
            wiring_rules: Default::default(),
            obligations: vec![],
        };
        validate_graph_input(fabric, &bounds, &constraints)
    }

    #[test]
    fn fresh_hop_projection_keeps_bank_errors_before_topology_errors() {
        let mut fabric = malformed_topology();
        assert!(fabric.nvlink_projection().is_err());
        fabric.switches[0].ports[1].index = 0;
        let error = check(&fabric, true).unwrap_err();
        assert!(
            error.to_string().contains("duplicate PortDef index"),
            "{error}"
        );
    }

    #[test]
    fn fresh_hop_projection_checks_topology_when_bounded() {
        let fabric = malformed_topology();
        let expected = fabric.nvlink_projection().unwrap_err();
        assert_eq!(
            check(&fabric, true).unwrap_err().to_string(),
            format!("Builder error: {expected}")
        );
    }

    #[test]
    fn empty_hop_bounds_do_not_project_malformed_topology() {
        let fabric = malformed_topology();
        assert!(fabric.nvlink_projection().is_err());
        check(&fabric, false).unwrap();
    }
}
