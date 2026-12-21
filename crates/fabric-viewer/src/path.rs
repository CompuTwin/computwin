//! `GET /api/path`: the path between two endpoints, hop by hop (RT-ARCH-819 stage a).
//!
//! The path is the engine's answer, the one `computwin trace` gives: the same routing view, the
//! same failure sets and the same refusal wording (`fabric_analysis::trace_between_explained`).
//! The app draws it and never computes it.
//!
//! Alternatives. The minimum-hop paths between the endpoints under the routing policy are
//! enumerated by `RoutingView::shortest_paths`: a breadth-first layering from the source stopped
//! at the target's layer, a backward marking of the states that reach the target, then a
//! depth-first walk in canonical directed hop-key order. The count is exact up to [`ALTERNATIVES_CAP`]; over
//! it `complete` is false and `count` is the cap. The work is one pass over the states within
//! the target's distance plus at most `(cap + 1) * hops` walk steps, so a pair with more paths
//! than the cap still answers in bounded time. The answer for a pair is kept for the next
//! request (stepping through alternatives), keyed by the session, routing, endpoints and
//! failures.
//!
//! Graph vertex to layout entity. A vertex path is a port (`leaf_a/p0`, `hosts[0]/server/nic0`)
//! or a virtual crossbar (`leaf_a#crossbar`). The layout entities (`/api/layout`: devices and
//! passive rack equipment by `path`, panels by `id`, unplaced devices by `path`) are the parts
//! that own those vertices, so a vertex maps to the entity with the longest path that is a
//! prefix of the vertex path on a `/` boundary (a `#` suffix is cut first). `null` when no
//! entity owns it. A hop's `cable_ids` are the exact public segment ids persisted on the graph
//! edge, which are the materialized cable ids that `/api/packed/cables/positions` and the cable
//! inventory resolve. This membership list is sorted by natural path order. A cable's connector owners (panels crossed inside a link) join the
//! `entities` list that the app highlights.
//!
//! Per-hop latency and optical loss are not served: see [`UNAVAILABLE_FIGURES`].

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use fabric_analysis::{RoutingPolicy, RoutingView, ShortestPaths, TraceDiagnosis, TraceError};
use fabric_graph::{FabricGraph, FailureSet};
use serde_json::{json, Value};

use crate::state::AppState;

/// The most equal paths counted and enumerated for one pair.
pub const ALTERNATIVES_CAP: usize = 4096;

/// Why latency and optical loss are not served per hop. The latency and optical assessments
/// fold the specification facts (cable `propagation_delay`, port-mode `forwarding_latency` and
/// `optic_latency`, panel `internal_latency`, link loss terms) over the engine's own lowering of
/// the elaborated design, per path class, and the sealed model the viewer opens carries the
/// resulting class figures but neither those facts nor that lowering; the flat model has no
/// per-edge figure to read.
pub const UNAVAILABLE_FIGURES: &str = "per-hop figures need the specification facts and the engine's elaborated link lowering, which the sealed model does not carry";

/// One request of `GET /api/path`.
#[derive(Debug, Clone, Default)]
pub struct PathRequest {
    pub from: String,
    pub to: String,
    pub routing: Option<String>,
    pub alternative: usize,
    pub fail_scope: Vec<String>,
    pub fail_cable: Vec<String>,
}

impl PathRequest {
    /// Parse a raw query string; `fail_scope` and `fail_cable` may repeat.
    pub fn parse(query: &str) -> Result<Self, PathError> {
        let pairs: Vec<(String, String)> = serde_urlencoded::from_str(query)
            .map_err(|error| PathError::BadRequest(format!("invalid query: {error}")))?;
        let mut request = Self::default();
        let mut have = (false, false);
        for (key, value) in pairs {
            match key.as_str() {
                "from" => {
                    request.from = value;
                    have.0 = true;
                }
                "to" => {
                    request.to = value;
                    have.1 = true;
                }
                "routing" => request.routing = Some(value),
                "alternative" => {
                    request.alternative = value.parse().map_err(|_| {
                        PathError::BadRequest(format!(
                            "alternative must be a 0-based index, got '{value}'"
                        ))
                    })?
                }
                "fail_scope" => request.fail_scope.push(value),
                "fail_cable" => request.fail_cable.push(value),
                other => {
                    return Err(PathError::BadRequest(format!(
                        "unknown query parameter '{other}'"
                    )))
                }
            }
        }
        if !have.0 || !have.1 {
            return Err(PathError::BadRequest(
                "from and to are required endpoint vertex paths".to_owned(),
            ));
        }
        Ok(request)
    }
}

/// Why no path is served.
#[derive(Debug)]
pub enum PathError {
    /// The request is malformed or names an unknown cable, scope or alternative.
    BadRequest(String),
    /// The graph is not available for this design.
    Unavailable(String),
    /// The engine answers that there is no path (or no endpoint), in `computwin trace`'s words.
    Refused {
        kind: &'static str,
        message: String,
        failed: Value,
    },
}

pub(crate) fn dedup(names: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    names
        .iter()
        .filter(|name| seen.insert(name.as_str()))
        .cloned()
        .collect()
}

type Cache = Mutex<Option<(String, Arc<ShortestPaths>)>>;

fn cache() -> &'static Cache {
    static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// The layout entity ids, longest-prefix lookup of a vertex path.
struct Entities<'a> {
    ids: HashSet<&'a str>,
}

impl<'a> Entities<'a> {
    fn new(app: &'a AppState) -> Self {
        let layout = app.layout();
        let mut ids = HashSet::new();
        ids.extend(layout.devices.iter().map(|d| d.path.as_str()));
        ids.extend(layout.panels.iter().map(|p| p.id.as_str()));
        ids.extend(layout.rack_equipment.iter().map(|e| e.path.as_str()));
        ids.extend(layout.unplaced_devices.iter().map(|d| d.path.as_str()));
        Self { ids }
    }

    fn of(&self, vertex_path: &str) -> Option<String> {
        let mut path = vertex_path.split('#').next().unwrap_or(vertex_path);
        loop {
            if self.ids.contains(path) {
                return Some(path.to_owned());
            }
            path = path.rsplit_once('/')?.0;
        }
    }
}

fn relation_name(relation: &fabric_graph::EdgeRelation) -> &'static str {
    match relation {
        fabric_graph::EdgeRelation::PhysicalCable => "physical-cable",
        fabric_graph::EdgeRelation::InternalForwarding { .. } => "internal-forwarding",
        fabric_graph::EdgeRelation::InternalLink { .. } => "internal-link",
    }
}

#[derive(Clone, Copy)]
enum GraphPathSource<'a> {
    Fabric(&'a AppState),
    Companion(
        &'a crate::term::TermModel,
        &'a crate::term::HistoricalCompanion,
    ),
}

fn unavailable(error: anyhow::Error) -> PathError {
    PathError::Unavailable(format!("{error:#}"))
}

fn failure_of(
    source: GraphPathSource<'_>,
    graph: &FabricGraph,
    scopes: &[String],
    cables: &[String],
) -> Result<FailureSet, PathError> {
    let mut failed = FailureSet::new();
    for scope in scopes {
        let unit = match source {
            GraphPathSource::Fabric(app) => graph
                .fail_scope(Some(app.fabric()), scope)
                .map_err(anyhow::Error::from),
            GraphPathSource::Companion(model, companion) => model
                .scoped()
                .map_err(unavailable)?
                .historical_scope(graph, &companion.panel_names, scope),
        }
        .map_err(|error| PathError::BadRequest(format!("cannot fail scope '{scope}': {error}")))?;
        failed.merge(&unit.failure);
    }
    for cable in cables {
        let set = match graph.fail_cable_by_name(cable) {
            Ok(set) => set,
            // The app names cables by their materialized ids, which can be a segment of a link.
            Err(_) => match source {
                GraphPathSource::Fabric(app) => app.graph_cable_id_for_public_id(cable).ok(),
                GraphPathSource::Companion(model, _) => {
                    let records = model.scoped().map_err(unavailable)?;
                    records
                        .has_cable_at(cable)
                        .then(|| fabric_graph::CableId::from_name(cable))
                }
            }
            .and_then(|id| graph.fail_cable(id).ok())
            .ok_or_else(|| PathError::BadRequest(format!("unknown public cable '{cable}'")))?,
        };
        failed.merge(&set);
    }
    Ok(failed)
}

/// Viewer diagnostics name public terminal paths independently of backend vertex indexes.
pub(crate) fn failed_endpoint_message(from: &str, to: &str, failed: &str) -> String {
    format!("failed to trace path from '{from}' to '{to}': trace endpoint is failed: {failed}")
}

/// Hint text for an endpoint that is not a vertex, as `computwin trace` words it where the
/// graph alone can say.
pub(crate) fn missing_port_message(endpoint: &str, part: &str, mut ports: Vec<String>) -> String {
    const LISTED: usize = 8;
    ports.sort();
    let more = ports.len().saturating_sub(LISTED);
    let listed: Vec<String> = ports
        .iter()
        .take(LISTED)
        .map(|p| format!("  {p}"))
        .collect();
    let remaining = if more > 0 {
        format!("\n  ... and {more} more")
    } else {
        String::new()
    };
    format!(
        "trace endpoint not found: '{endpoint}' is not a port of '{part}'; its ports are:\n{}{remaining}",
        listed.join("\n"),
    )
}

fn endpoint_message(graph: &FabricGraph, endpoint: &str) -> String {
    const LISTED: usize = 8;
    if let Some((part, _)) = endpoint.rsplit_once('/') {
        let prefix = format!("{part}/");
        let ports: Vec<String> = graph
            .vertices()
            .filter(|vertex| vertex.node_type() != fabric_graph::NodeType::CrossbarPort)
            .map(|vertex| vertex.path().to_owned())
            .filter(|path| {
                path.strip_prefix(&prefix)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
            })
            .collect();
        if !ports.is_empty() {
            return missing_port_message(endpoint, part, ports);
        }
    }
    let under = fabric_analysis::ports_under(graph, endpoint);
    if !under.is_empty() {
        return format!(
            "trace endpoint not found: '{endpoint}' names a device, not a port; trace a port path under it, for example {}",
            under.join(", ")
        );
    }
    let part = endpoint.rsplit_once('/').map_or(endpoint, |(part, _)| part);
    let mut parts: BTreeSet<String> = BTreeSet::new();
    for vertex in graph.vertices() {
        if vertex.node_type() != fabric_graph::NodeType::CrossbarPort {
            if let Some((owner, _)) = vertex.path().rsplit_once('/') {
                parts.insert(owner.to_owned());
            }
        }
    }
    let found = fabric_analysis::rank_candidate_parts(&parts, part);
    if found.is_empty() {
        return format!("trace endpoint not found: {endpoint}");
    }
    let mut hint = format!("\nparts whose path ends with or contains '{part}':");
    for name in found.iter().take(LISTED) {
        hint.push_str(&format!("\n  {name}"));
    }
    if found.len() > LISTED {
        hint.push_str(&format!(
            "\n  ... and {} more; type more of the path to narrow them",
            found.len() - LISTED
        ));
    }
    format!("trace endpoint not found: '{endpoint}' has no part '{part}'{hint}")
}

/// Serve one request.
pub fn find_path(app: &AppState, request: &PathRequest) -> Result<Value, PathError> {
    find_graph_path(GraphPathSource::Fabric(app), request)
}

pub(crate) fn find_companion_path(
    model: &crate::term::TermModel,
    companion: &crate::term::HistoricalCompanion,
    request: &PathRequest,
) -> Result<Value, PathError> {
    find_graph_path(GraphPathSource::Companion(model, companion), request)
}

fn find_graph_path(source: GraphPathSource<'_>, request: &PathRequest) -> Result<Value, PathError> {
    let policy = match request.routing.as_deref() {
        None => RoutingPolicy::default(),
        Some(name) => RoutingPolicy::parse(name).ok_or_else(|| {
            PathError::BadRequest(format!("unknown routing '{name}'; use any or valley-free"))
        })?,
    };
    let (graph, session) = match source {
        GraphPathSource::Fabric(app) => {
            (app.graph().map_err(unavailable)?, &app.navigation_session)
        }
        GraphPathSource::Companion(model, companion) => {
            (Arc::clone(&companion.graph), &model.navigation_session)
        }
    };
    let view = RoutingView::new(&graph, policy).map_err(|error| {
        PathError::BadRequest(format!(
            "cannot trace under {} routing: {error}",
            policy.name()
        ))
    })?;
    let scopes = dedup(&request.fail_scope);
    let cables = dedup(&request.fail_cable);
    let failed = failure_of(source, &graph, &scopes, &cables)?;
    let names: Vec<String> = cables.iter().chain(scopes.iter()).cloned().collect();
    let failed_json =
        |removed: bool| json!({"scopes": scopes, "cables": cables, "paths_removed": removed});

    let trace = fabric_analysis::trace_between_explained(
        &view,
        &request.from,
        &request.to,
        &failed,
        &names,
        if scopes.is_empty() { "cable" } else { "unit" },
    )
    .map_err(|diagnosis| match diagnosis {
        TraceDiagnosis::Failures(message) => PathError::Refused {
            kind: "no_path_failures",
            message,
            failed: failed_json(true),
        },
        TraceDiagnosis::NoValleyFreePath(message) => PathError::Refused {
            kind: "no_path",
            message,
            failed: failed_json(false),
        },
        TraceDiagnosis::EndpointNotFound { endpoint } => PathError::Refused {
            kind: "endpoint_not_found",
            message: endpoint_message(&graph, &endpoint),
            failed: failed_json(false),
        },
        TraceDiagnosis::Other(TraceError::EndpointFailed { path, .. }) => PathError::Refused {
            kind: "no_path",
            message: failed_endpoint_message(&request.from, &request.to, &path),
            failed: failed_json(false),
        },
        TraceDiagnosis::Other(error) => PathError::Refused {
            kind: "no_path",
            message: format!(
                "failed to trace path from '{}' to '{}': {error}",
                request.from, request.to
            ),
            failed: failed_json(false),
        },
    })?;

    let key = format!(
        "{}|{}|{}|{}|{:?}|{:?}",
        session,
        policy.name(),
        request.from,
        request.to,
        scopes,
        cables
    );
    let found = {
        let mut slot = cache().lock().expect("path cache");
        match &*slot {
            Some((held, found)) if *held == key => Arc::clone(found),
            _ => {
                let found = Arc::new(view.shortest_paths(
                    trace.source.index,
                    trace.target.index,
                    &failed,
                    ALTERNATIVES_CAP,
                ));
                *slot = Some((key, Arc::clone(&found)));
                found
            }
        }
    };
    let count = found.paths.len();
    let Some(hops) = found.paths.get(request.alternative) else {
        return Err(PathError::BadRequest(format!(
            "alternative {} is out of range: the pair has {count} minimum-hop path{}",
            request.alternative,
            if count == 1 { "" } else { "s" }
        )));
    };
    let chosen = fabric_analysis::trace_from_hops(
        &graph,
        trace.source.clone(),
        trace.target.clone(),
        hops.clone(),
    )
    .map_err(|error| PathError::Unavailable(error.to_string()))?;

    let entities = match source {
        GraphPathSource::Fabric(app) => Some(Entities::new(app)),
        GraphPathSource::Companion(_, _) => None,
    };
    let entity = |path: &str| match source {
        GraphPathSource::Fabric(_) => entities.as_ref().expect("fabric layout").of(path),
        GraphPathSource::Companion(model, _) => crate::term_path::path_entity(model, path),
    };
    let mut on_path: Vec<String> = Vec::new();
    let mut note = |id: Option<&String>| {
        if let Some(id) = id {
            if !on_path.contains(id) {
                on_path.push(id.clone());
            }
        }
    };
    let endpoint = |vertex: &fabric_analysis::TraceVertex| {
        json!({
            "path": vertex.path,
            "entity": entity(&vertex.path),
            "node_type": format!("{:?}", vertex.node_type),
        })
    };
    let mut wanted: HashSet<&str> = HashSet::new();
    for segment in &chosen.segments {
        wanted.extend(segment.public_cable_ids.iter().map(String::as_str));
    }
    let owners = match source {
        GraphPathSource::Fabric(app) => {
            cable_owners(app, entities.as_ref().expect("fabric layout"), &wanted)
        }
        GraphPathSource::Companion(model, _) => {
            let records = model.scoped().map_err(unavailable)?;
            let mut owners = HashMap::new();
            for &id in &wanted {
                if records.has_cable_at(id) {
                    let record = records
                        .cable_record(id, crate::term_scope::PARTS)
                        .map_err(unavailable)?;
                    let mut list = Vec::new();
                    for end in [&record.cable.connector_a, &record.cable.connector_b] {
                        if let Some(connector) =
                            record.routes.connectors.iter().find(|c| &c.id == end)
                        {
                            if let Some(owner) = connector
                                .parent
                                .as_deref()
                                .and_then(&entity)
                                .or_else(|| connector.bind_port.as_deref().and_then(&entity))
                            {
                                if !list.contains(&owner) {
                                    list.push(owner);
                                }
                            }
                        }
                    }
                    owners.insert(id, list);
                }
            }
            owners
        }
    };
    let mut rows = Vec::new();
    for segment in &chosen.segments {
        let from_entity = entity(&segment.from.path);
        let to_entity = entity(&segment.to.path);
        note(from_entity.as_ref());
        note(to_entity.as_ref());
        let mut cable_ids = segment.public_cable_ids.iter().collect::<Vec<_>>();
        cable_ids.sort_unstable_by(|a, b| fabric_model::path_order::compare_paths(a, b));
        for id in cable_ids.iter().copied() {
            for owner in owners.get(id.as_str()).into_iter().flatten() {
                note(Some(owner));
            }
        }
        let is_cable = segment.relation == fabric_graph::EdgeRelation::PhysicalCable;
        rows.push(json!({
            "index": segment.hop_index,
            "relation": relation_name(&segment.relation),
            "from_path": segment.from.path,
            "to_path": segment.to.path,
            "from_entity": from_entity,
            "to_entity": to_entity,
            "cable_name": segment.cable_name,
            "cable_ids": cable_ids,
            "medium": segment.medium.map(|m| format!("{m:?}")),
            "length_nm": segment.length_nm,
            "length_unknown": is_cable && segment.length_nm.is_none(),
            "latency_ps": {"unavailable": UNAVAILABLE_FIGURES},
            "loss_mdb": {"unavailable": UNAVAILABLE_FIGURES},
        }));
    }
    Ok(json!({
        "from": endpoint(&chosen.source),
        "to": endpoint(&chosen.target),
        "routing": policy.name(),
        "alternatives": {"index": request.alternative, "count": count, "complete": found.complete},
        "hops": rows,
        "entities": on_path,
        "totals": {
            "hops": chosen.hop_count(),
            "cable_segments": chosen.cable_segment_count(),
            "cable_length_nm": chosen.cable_length_nm,
            "latency_ps": {"unavailable": UNAVAILABLE_FIGURES},
            "loss_mdb": {"unavailable": UNAVAILABLE_FIGURES},
        },
        "failed": failed_json(false),
    }))
}

/// For each wanted cable id, the layout entities that own its two connectors.
fn cable_owners<'a>(
    app: &AppState,
    entities: &Entities<'_>,
    wanted: &HashSet<&'a str>,
) -> HashMap<&'a str, Vec<String>> {
    let mut owners: HashMap<&'a str, Vec<String>> = HashMap::new();
    if wanted.is_empty() {
        return owners;
    }
    for cable in &app.materialized().cables {
        let Some(&id) = wanted.get(cable.id.as_str()) else {
            continue;
        };
        let mut list = Vec::new();
        for connector in [&cable.connector_a, &cable.connector_b] {
            let Some(connector) = app.materialized_connector(connector) else {
                continue;
            };
            let owner = connector
                .parent
                .as_deref()
                .and_then(|parent| entities.of(parent))
                .or_else(|| connector.bind_port.as_deref().and_then(|p| entities.of(p)));
            if let Some(owner) = owner {
                if !list.contains(&owner) {
                    list.push(owner);
                }
            }
        }
        owners.insert(id, list);
    }
    owners
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod path_tests;
