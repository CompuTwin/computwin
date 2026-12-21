//! Physical fiber path tracing helpers.
//!
//! The trace API resolves endpoint identifiers to graph vertices, finds the
//! shortest usable path between them, and returns hop-by-hop edge metadata. If
//! the graph was opened with a physical index, segments are enriched with
//! cable, connector, strand, and bundle details.

use fabric_graph::{
    CableId, ConnectorId, EdgeId, FabricGraph, FailureSet, GraphColumns, NodeType, PhysicalIndex,
    StrandId, StrandStatus, VertexId,
};
use thiserror::Error;

use crate::routing::{RoutingPolicy, RoutingView};

/// Endpoint identifier accepted by path tracing helpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceEndpoint<'a> {
    /// Internal vertex index.
    Index(u32),
    /// Stable vertex ID.
    VertexId(VertexId),
    /// Human-readable vertex path.
    Path(&'a str),
}

impl TraceEndpoint<'_> {
    fn label(self) -> String {
        match self {
            Self::Index(index) => format!("index {index}"),
            Self::VertexId(id) => format!("vertex id {id}"),
            Self::Path(path) => path.to_string(),
        }
    }
}

/// Errors returned by trace construction.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum TraceError {
    /// The requested endpoint did not resolve to a vertex.
    #[error("trace endpoint not found: {endpoint}")]
    EndpointNotFound {
        /// Endpoint description supplied by the caller.
        endpoint: String,
    },

    /// A raw vertex index was outside the graph.
    #[error("vertex index {index} is outside graph vertex count {num_vertices}")]
    VertexIndexOutOfBounds {
        /// Requested vertex index.
        index: u32,
        /// Number of vertices in the graph.
        num_vertices: u64,
    },

    /// A source or target endpoint is currently failed.
    #[error("trace endpoint is failed: {path} (index {index})")]
    EndpointFailed {
        /// Internal vertex index.
        index: u32,
        /// Human-readable vertex path.
        path: String,
    },

    /// The endpoints are both active but no path connects them.
    #[error("no path between {source_path} and {target_path}")]
    NoPath {
        /// Source vertex index.
        source_index: u32,
        /// Source vertex path.
        source_path: String,
        /// Target vertex index.
        target_index: u32,
        /// Target vertex path.
        target_path: String,
    },

    /// The graph topology referenced an edge index that cannot be loaded.
    #[error("trace path references missing graph edge index {edge_index}")]
    MissingEdge {
        /// Internal edge index.
        edge_index: u32,
    },
}

/// Vertex details included at trace endpoints and segment boundaries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceVertex {
    /// Internal vertex index.
    pub index: u32,
    /// Stable vertex ID.
    pub id: VertexId,
    /// Human-readable vertex path.
    pub path: String,
    /// Vertex/node type.
    pub node_type: NodeType,
}

impl TraceVertex {
    fn from_index(graph: &GraphColumns, index: u32) -> Result<Self, TraceError> {
        let vertex = graph
            .vertex(index)
            .ok_or(TraceError::VertexIndexOutOfBounds {
                index,
                num_vertices: graph.num_vertices(),
            })?;
        Ok(Self {
            index,
            id: vertex.id(),
            path: vertex.path().to_string(),
            node_type: vertex.node_type(),
        })
    }
}

/// Connector details for a physical segment, when a physical index is present.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceConnector {
    /// Physical connector ID.
    pub id: ConnectorId,
    /// Connector display name, if known.
    pub name: Option<String>,
    /// Position within the connector.
    pub position: u8,
}

/// Physical metadata for one graph edge/strand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TracePhysicalSegment {
    /// Physical strand ID from the physical index.
    pub strand_id: StrandId,
    /// Connector at strand end A.
    pub connector_a: TraceConnector,
    /// Connector at strand end B.
    pub connector_b: TraceConnector,
    /// Bundle containing the cable, if known.
    pub bundle_id: Option<fabric_graph::BundleId>,
    /// Bundle display name, if known.
    pub bundle_name: Option<String>,
    /// Physical strand status, if known.
    pub status: Option<StrandStatus>,
}

/// One hop in a fiber trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FiberTraceSegment {
    /// Typed traversal semantics; logical hops have no mechanical attributes.
    pub relation: fabric_graph::EdgeRelation,
    /// Zero-based hop index in the trace.
    pub hop_index: usize,
    /// Vertex the segment leaves.
    pub from: TraceVertex,
    /// Vertex the segment reaches.
    pub to: TraceVertex,
    /// Internal graph edge index.
    pub edge_index: u32,
    /// Stable graph edge ID.
    pub edge_id: EdgeId,
    /// Cable ID from edge attributes.
    pub cable_id: Option<CableId>,
    /// Cable display name from the physical index, if known.
    pub cable_name: Option<String>,
    /// Exact operator-facing physical cable segment IDs persisted on the edge.
    ///
    /// This is distinct from `cable_id`/`cable_name`, which identify the
    /// graph-level failure domain and may deliberately combine several
    /// physical cable segments.
    pub public_cable_ids: Vec<String>,
    /// Strand index within the cable from edge attributes.
    pub strand_index: Option<u16>,
    /// Exact segment length in nanometers (RT-ARCH-797).
    pub length_nm: Option<u64>,
    /// Edge/strand operational status from edge attributes.
    pub status: Option<StrandStatus>,
    /// Wavelength in nanometers, if modeled.
    pub wavelength_nm: Option<u16>,
    /// Cable medium from edge attributes; `Unknown` when not modeled.
    pub medium: Option<fabric_graph::physical::CableMedium>,
    /// Physical index enrichment, if available and aligned with this edge.
    pub physical: Option<TracePhysicalSegment>,
}

/// Complete shortest-path fiber trace between two endpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FiberTrace {
    /// Source endpoint.
    pub source: TraceVertex,
    /// Target endpoint.
    pub target: TraceVertex,
    /// Ordered graph/physical segments from source to target.
    pub segments: Vec<FiberTraceSegment>,
    /// Sum of the lengths of the trace's physical cable segments, in exact
    /// nanometers.
    ///
    /// Logical hops (internal forwarding and internal links) carry no
    /// mechanical length and do not contribute. `None` only when a physical
    /// cable segment has no length evidence; `Some(0)` for a trace with no
    /// cable segments.
    pub cable_length_nm: Option<u64>,
}

impl FiberTrace {
    /// Number of logical graph hops in the trace, cable and internal alike.
    pub fn hop_count(&self) -> usize {
        self.segments.len()
    }

    /// Number of physical cable segments in the trace.
    pub fn cable_segment_count(&self) -> usize {
        self.segments
            .iter()
            .filter(|segment| segment.relation == fabric_graph::EdgeRelation::PhysicalCable)
            .count()
    }

    /// True when source and target resolved to the same vertex.
    pub fn is_zero_length(&self) -> bool {
        self.segments.is_empty()
    }
}

/// Trace the shortest path between two endpoint identifiers.
pub fn trace_between(
    graph: &FabricGraph,
    source: TraceEndpoint<'_>,
    target: TraceEndpoint<'_>,
    failed: &FailureSet,
) -> Result<FiberTrace, TraceError> {
    let routing = RoutingView::new(graph, RoutingPolicy::Any)
        .expect("the any-path policy needs no routing evidence");
    trace_between_with_routing(&routing, source, target, failed)
}

/// Trace the shortest path accepted by `routing` between two endpoint
/// identifiers. Under [`RoutingPolicy::ValleyFree`] a topology that connects
/// the endpoints only through a valley gives [`TraceError::NoPath`].
pub fn trace_between_with_routing<G: AsRef<GraphColumns>>(
    routing: &RoutingView<'_, G>,
    source: TraceEndpoint<'_>,
    target: TraceEndpoint<'_>,
    failed: &FailureSet,
) -> Result<FiberTrace, TraceError> {
    let graph = routing.graph().as_ref();
    let source = resolve_endpoint(graph, source)?;
    let target = resolve_endpoint(graph, target)?;
    trace_resolved_vertices(routing, source, target, failed)
}

/// Trace the shortest path between two endpoint path strings.
pub fn trace_between_paths(
    graph: &FabricGraph,
    source_path: &str,
    target_path: &str,
    failed: &FailureSet,
) -> Result<FiberTrace, TraceError> {
    trace_between(
        graph,
        TraceEndpoint::Path(source_path),
        TraceEndpoint::Path(target_path),
        failed,
    )
}

/// Trace the shortest path between two stable vertex IDs.
pub fn trace_between_vertex_ids(
    graph: &FabricGraph,
    source: VertexId,
    target: VertexId,
    failed: &FailureSet,
) -> Result<FiberTrace, TraceError> {
    trace_between(
        graph,
        TraceEndpoint::VertexId(source),
        TraceEndpoint::VertexId(target),
        failed,
    )
}

/// Trace the shortest path between two internal vertex indices.
pub fn trace_shortest_path(
    graph: &FabricGraph,
    source: u32,
    target: u32,
    failed: &FailureSet,
) -> Result<FiberTrace, TraceError> {
    trace_between(
        graph,
        TraceEndpoint::Index(source),
        TraceEndpoint::Index(target),
        failed,
    )
}

/// Why a trace under failures gave no path, in the words `computwin trace` uses.
#[derive(Debug)]
pub enum TraceDiagnosis {
    /// The requested failures, not the topology, removed every path; the text says so.
    Failures(String),
    /// Under valley-free routing the topology has no accepted path; the text says so.
    NoValleyFreePath(String),
    /// An endpoint did not resolve; the caller words the hint.
    EndpointNotFound {
        /// The endpoint as given.
        endpoint: String,
    },
    /// Any other trace error.
    Other(TraceError),
}

impl std::fmt::Display for TraceDiagnosis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failures(text) | Self::NoValleyFreePath(text) => f.write_str(text),
            Self::EndpointNotFound { endpoint } => {
                write!(f, "trace endpoint not found: {endpoint}")
            }
            Self::Other(error) => write!(f, "{error}"),
        }
    }
}

/// Trace `from` to `to` under `failed` and explain a refusal as `computwin trace` does: a
/// no-path that only the failures cause (`failed_names` lists them; `unit` names what they are,
/// `cable` for cables), and a valley-free no-path.
pub fn trace_between_explained<G: AsRef<GraphColumns>>(
    routing: &RoutingView<'_, G>,
    from: &str,
    to: &str,
    failed: &FailureSet,
    failed_names: &[String],
    unit: &str,
) -> Result<FiberTrace, TraceDiagnosis> {
    let trace_under = |failed: &FailureSet| {
        trace_between_with_routing(
            routing,
            TraceEndpoint::Path(from),
            TraceEndpoint::Path(to),
            failed,
        )
    };
    match trace_under(failed) {
        Ok(trace) => Ok(trace),
        Err(TraceError::NoPath { .. })
            if !failed_names.is_empty() && trace_under(&FailureSet::new()).is_ok() =>
        {
            Err(TraceDiagnosis::Failures(match routing.policy() {
                RoutingPolicy::Any => format!(
                    "every path between '{from}' and '{to}' uses a failed {unit} (failed: {})",
                    failed_names.join(", ")
                ),
                RoutingPolicy::ValleyFree => format!(
                    "no valley-free path between '{from}' and '{to}' avoids the failed {unit}s (failed: {})",
                    failed_names.join(", ")
                ),
            }))
        }
        Err(TraceError::NoPath { .. }) if routing.policy() == RoutingPolicy::ValleyFree => {
            // An any-path route that crosses a part that forwards and cannot be ranked says why
            // (RT-ARCH-993): the first such part on it.
            let graph = routing.graph().as_ref();
            let why = graph
                .vertex_by_path(from)
                .zip(graph.vertex_by_path(to))
                .and_then(|(source, target)| {
                    crate::routing::first_untiered_forwarder(graph, source.index(), target.index())
                })
                .map(|part| format!(": {}", crate::routing::untiered_forwarder_text(&part)))
                .unwrap_or_default();
            Err(TraceDiagnosis::NoValleyFreePath(format!(
                "no valley-free path between '{from}' and '{to}'{why}"
            )))
        }
        Err(TraceError::EndpointNotFound { endpoint }) => {
            Err(TraceDiagnosis::EndpointNotFound { endpoint })
        }
        Err(error) => Err(TraceDiagnosis::Other(error)),
    }
}

/// The first four port paths, sorted, at any depth under `prefix` (for example
/// `hosts[0]/server/nic0` under `hosts[0]`): the trace hint for an endpoint that names a device
/// rather than a port. Every listed path is a valid trace endpoint; virtual crossbar vertices
/// are left out.
pub fn ports_under(graph: &GraphColumns, prefix: &str) -> Vec<String> {
    let under = format!("{prefix}/");
    let mut paths = std::collections::BTreeSet::new();
    for vertex in graph.vertices() {
        let path = vertex.path();
        if vertex.node_type() != NodeType::CrossbarPort
            && path
                .strip_prefix(&under)
                .is_some_and(|rest| !rest.is_empty())
        {
            paths.insert(path);
            if paths.len() > 4 {
                paths.pop_last();
            }
        }
    }
    paths.into_iter().map(str::to_owned).collect()
}

/// The parts whose path ends with or contains what was typed, those that end with it first,
/// each group in natural path order (`fabric_model::path_order`). When nothing matches the whole
/// text, the last segment of it is tried alone, so a wrong prefix still finds the part.
pub fn rank_candidate_parts(
    parts: &std::collections::BTreeSet<String>,
    typed: &str,
) -> Vec<String> {
    let mut ordered: Vec<String> = parts.iter().cloned().collect();
    ordered.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
    rank_candidate_parts_sorted(&ordered, typed)
}

/// [`rank_candidate_parts`] over parts already in natural path order (a reader that ranks many
/// texts sorts once).
pub fn rank_candidate_parts_sorted(ordered: &[String], typed: &str) -> Vec<String> {
    rank_candidate_parts_first(ordered, typed, usize::MAX).0
}

/// The first `limit` of [`rank_candidate_parts_sorted`] and how many parts match in all, without
/// building the whole list.
pub fn rank_candidate_parts_first(
    ordered: &[String],
    typed: &str,
    limit: usize,
) -> (Vec<String>, usize) {
    let typed = typed.trim_matches('/');
    if typed.is_empty() {
        return (Vec::new(), 0);
    }
    let rank = |needle: &str| -> (Vec<String>, usize) {
        let mut first = Vec::new();
        let mut total = 0usize;
        let mut take = |part: &String| {
            total += 1;
            if first.len() < limit {
                first.push(part.clone());
            }
        };
        ordered
            .iter()
            .filter(|part| part.ends_with(needle))
            .for_each(&mut take);
        ordered
            .iter()
            .filter(|part| !part.ends_with(needle) && part.contains(needle))
            .for_each(&mut take);
        (first, total)
    };
    let found = rank(typed);
    match typed.rsplit_once('/') {
        Some((_, last)) if found.1 == 0 && !last.is_empty() => rank(last),
        _ => found,
    }
}

/// Build a trace from an accepted path of `(from, to, edge index)` hops, as
/// [`trace_between_with_routing`] builds its answer.
pub fn trace_from_hops(
    graph: &FabricGraph,
    source: TraceVertex,
    target: TraceVertex,
    hops: Vec<(u32, u32, u32)>,
) -> Result<FiberTrace, TraceError> {
    build_trace(graph, source, target, hops)
}

fn resolve_endpoint(
    graph: &GraphColumns,
    endpoint: TraceEndpoint<'_>,
) -> Result<TraceVertex, TraceError> {
    match endpoint {
        TraceEndpoint::Index(index) => TraceVertex::from_index(graph, index),
        TraceEndpoint::VertexId(id) => graph
            .vertex_by_id(id)
            .map(|vertex| TraceVertex {
                index: vertex.index(),
                id: vertex.id(),
                path: vertex.path().to_string(),
                node_type: vertex.node_type(),
            })
            .ok_or_else(|| TraceError::EndpointNotFound {
                endpoint: endpoint.label(),
            }),
        TraceEndpoint::Path(path) => graph
            .vertex_by_path(path)
            .map(|vertex| TraceVertex {
                index: vertex.index(),
                id: vertex.id(),
                path: vertex.path().to_string(),
                node_type: vertex.node_type(),
            })
            .ok_or_else(|| TraceError::EndpointNotFound {
                endpoint: endpoint.label(),
            }),
    }
}

fn trace_resolved_vertices<G: AsRef<GraphColumns>>(
    routing: &RoutingView<'_, G>,
    source: TraceVertex,
    target: TraceVertex,
    failed: &FailureSet,
) -> Result<FiberTrace, TraceError> {
    let graph = routing.graph().as_ref();
    if failed.is_vertex_failed(source.index) {
        return Err(TraceError::EndpointFailed {
            index: source.index,
            path: source.path,
        });
    }
    if failed.is_vertex_failed(target.index) {
        return Err(TraceError::EndpointFailed {
            index: target.index,
            path: target.path,
        });
    }

    if source.index == target.index {
        return Ok(FiberTrace {
            source,
            target,
            segments: Vec::new(),
            cable_length_nm: Some(0),
        });
    }

    let path = routing
        .shortest_path(source.index, target.index, failed)
        .ok_or_else(|| TraceError::NoPath {
            source_index: source.index,
            source_path: source.path.clone(),
            target_index: target.index,
            target_path: target.path.clone(),
        })?;

    build_trace(graph, source, target, path)
}

fn build_trace(
    graph: &GraphColumns,
    source: TraceVertex,
    target: TraceVertex,
    path: Vec<(u32, u32, u32)>,
) -> Result<FiberTrace, TraceError> {
    let mut cable_length_nm = Some(0u64);
    let mut segments = Vec::with_capacity(path.len());
    for (hop_index, (from_idx, to_idx, edge_index)) in path.into_iter().enumerate() {
        let edge = graph
            .edge(edge_index)
            .ok_or(TraceError::MissingEdge { edge_index })?;
        let attrs = edge.attrs_ref();
        if edge.relation() == fabric_graph::EdgeRelation::PhysicalCable {
            // One unknown hop length (RT-ARCH-794) makes the total unknown.
            cable_length_nm = cable_length_nm
                .zip(attrs.and_then(|a| a.length_nm))
                .and_then(|(sum, length)| sum.checked_add(length));
        }
        let cable_id = attrs.map(|a| a.cable_id);
        let cable_name = cable_id
            .and_then(|id| graph.physical().and_then(|p| p.cable_name(id)))
            .map(str::to_string);
        segments.push(FiberTraceSegment {
            relation: edge.relation(),
            hop_index,
            from: TraceVertex::from_index(graph, from_idx)?,
            to: TraceVertex::from_index(graph, to_idx)?,
            edge_index,
            edge_id: edge.id(),
            cable_id,
            cable_name,
            public_cable_ids: attrs.map_or_else(Vec::new, |a| a.segment_cable_names.to_vec()),
            strand_index: attrs.map(|a| a.strand_index),
            length_nm: attrs.and_then(|a| a.length_nm),
            status: attrs.map(|a| a.status),
            wavelength_nm: attrs.and_then(|a| a.wavelength_nm),
            medium: attrs.map(|a| a.medium),
            physical: cable_id.and_then(|id| physical_segment(graph.physical(), edge_index, id)),
        });
    }

    Ok(FiberTrace {
        source,
        target,
        segments,
        cable_length_nm,
    })
}

fn physical_segment(
    physical: Option<&PhysicalIndex>,
    edge_index: u32,
    cable_id: CableId,
) -> Option<TracePhysicalSegment> {
    let physical = physical?;
    let strand = physical.strand(edge_index)?;
    if physical.strand_cable(edge_index) != Some(cable_id) {
        return None;
    }

    let (connector_a_id, connector_b_id) = physical.strand_connectors(edge_index)?;
    let bundle_id = physical.cable_bundle(cable_id);
    let bundle_name = bundle_id
        .and_then(|id| physical.bundle_name(id))
        .map(str::to_string);

    Some(TracePhysicalSegment {
        strand_id: physical.strand_id(edge_index)?,
        connector_a: TraceConnector {
            id: connector_a_id,
            name: physical.connector_name(connector_a_id).map(str::to_string),
            position: strand.end_a_position,
        },
        connector_b: TraceConnector {
            id: connector_b_id,
            name: physical.connector_name(connector_b_id).map(str::to_string),
            position: strand.end_b_position,
        },
        bundle_id,
        bundle_name,
        status: physical.strand_status(edge_index),
    })
}
