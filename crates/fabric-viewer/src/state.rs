use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use anyhow::{Context, Result};
use bytes::Bytes;
use tempfile::TempDir;

use fabric_engine::materialization::materialize;
use fabric_graph::{CableId, EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata};
use fabric_model::{FabricDef, MaterializeDefaults, MaterializedView};
use fabric_reconcile::{Diff, Lens, ObservedTopology, ReconcileOptions, ReconcilePlan};

use crate::layout::{compute_layout, compute_layout_from_source, LayoutResponse};
use crate::packed;
use crate::packed_soa;

/// Bundle of packed base outputs stored in a single OnceLock to avoid race conditions.
struct PackedBaseBundle {
    halls: Vec<Vec<usize>>,
    json: Bytes,
}

pub(crate) struct PackedCableApiMetadata {
    pub length_nm: u64,
    pub segment_type: u8,
    pub parent_type_a: u8,
    pub parent_type_b: u8,
    pub rack_idx_a: u32,
    pub rack_idx_b: u32,
    pub cross_x: Option<f32>,
}

type CachedResult<T> = std::result::Result<T, String>;

fn cached_value<T>(result: &CachedResult<T>) -> Result<&T> {
    result
        .as_ref()
        .map_err(|reason| anyhow::anyhow!(reason.clone()))
}

/// Exact public-cable resolution failures at the simulation boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CableResolutionError {
    /// The loaded input does not carry the logical connection provenance needed
    /// to relate materialized cable segments to graph cables.
    SimulationUnavailable { reason: String },
    /// The state has an exact mapping, but this public segment ID is absent.
    PublicCableNotFound { cable_id: String },
    /// Exact mapping construction failed because the preserved model is invalid.
    MappingFailed { reason: String },
}

impl std::fmt::Display for CableResolutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SimulationUnavailable { reason } => {
                write!(f, "cable-cut simulation is unavailable: {reason}")
            }
            Self::PublicCableNotFound { cable_id } => {
                write!(f, "public cable ID '{cable_id}' does not exist")
            }
            Self::MappingFailed { reason } => {
                write!(f, "exact public-to-graph cable mapping failed: {reason}")
            }
        }
    }
}

impl std::error::Error for CableResolutionError {}

#[derive(Clone, Debug)]
enum SimulationConnectionModel {
    Exact,
    Unavailable { reason: String },
}

/// Pre-computed drift information for the viewer.
#[derive(Clone)]
pub struct DriftState {
    pub plan: ReconcilePlan,
    /// For each diff index, the cable IDs it maps to in the materialized view.
    pub diff_cable_map: Vec<Vec<String>>,
}

impl DriftState {
    fn new(plan: ReconcilePlan, diff_cable_map: Vec<Vec<String>>) -> Result<Self> {
        validate_diff_cable_map_cardinality(plan.diffs.len(), diff_cable_map.len())?;
        Ok(Self {
            plan,
            diff_cable_map,
        })
    }

    pub(crate) fn validate(&self) -> Result<()> {
        validate_diff_cable_map_cardinality(self.plan.diffs.len(), self.diff_cable_map.len())
    }
}

fn validate_diff_cable_map_cardinality(diff_count: usize, map_count: usize) -> Result<()> {
    if diff_count != map_count {
        anyhow::bail!(
            "drift cable-map cardinality {map_count} does not match diff cardinality {diff_count}"
        );
    }
    Ok(())
}

/// A graph the caller already opened and validated against an admitted
/// fabric, offered to the viewer so it need not lower the graph again.
///
/// `connections` and `reachability_scope` are those the graph was admitted
/// from. The viewer keeps the graph only when its own session fabric has
/// exactly the same connection cable sets and scope; otherwise it lowers a
/// fresh graph on first use.
pub struct PersistedGraph {
    pub graph: Arc<FabricGraph>,
    pub connections: Vec<fabric_model::ConnectionDef>,
    pub reachability_scope: fabric_graph::ReachabilityScopeContract,
}

/// Every connection's endpoints and sorted physical segment cable set, in
/// connection order: what a cable cut resolves against.
fn connection_cable_sets(
    connections: &[fabric_model::ConnectionDef],
) -> Vec<(&str, &str, Vec<&str>)> {
    connections
        .iter()
        .map(|connection| {
            let mut segments: Vec<&str> = connection
                .segment_cable_ids
                .iter()
                .map(String::as_str)
                .collect();
            segments.sort_unstable();
            (
                connection.src_path.as_str(),
                connection.dst_path.as_str(),
                segments,
            )
        })
        .collect()
}

/// Thread-safe lazy graph holder.
/// The graph is only built on first access (analysis/simulation endpoints),
/// not during startup — making the viewer load instantly for 3D rendering.
#[derive(Clone)]
pub struct LazyGraph {
    fabric: Arc<FabricDef>,
    /// ConnectionDefs stored separately — the viewer strips them from the main
    /// FabricDef to save memory, but the graph builder needs them.
    connections: Arc<Vec<fabric_model::ConnectionDef>>,
    /// Persisted reachability obligation supplied by the producing layer.
    /// Absence is not interpreted as Global.
    reachability_scope: Option<fabric_graph::ReachabilityScopeContract>,
    /// The graph and, when this session lowered it, the temporary directory
    /// holding its files. A matching persisted graph has no directory here.
    inner: Arc<OnceLock<std::result::Result<BuiltGraph, String>>>,
    /// Test hook run at the start of a graph build, to hold one open.
    #[cfg(test)]
    build_hook: Arc<std::sync::Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
}

type BuiltGraph = (Arc<FabricGraph>, Option<Arc<TempDir>>);

impl LazyGraph {
    fn new(
        fabric: Arc<FabricDef>,
        connections: Vec<fabric_model::ConnectionDef>,
        reachability_scope: Option<fabric_graph::ReachabilityScopeContract>,
    ) -> Self {
        Self::seeded(fabric, connections, reachability_scope, None)
    }

    /// Like [`Self::new`], keeping `persisted` only when it was admitted from
    /// exactly this session's connection cable sets and reachability scope.
    fn seeded(
        fabric: Arc<FabricDef>,
        connections: Vec<fabric_model::ConnectionDef>,
        reachability_scope: Option<fabric_graph::ReachabilityScopeContract>,
        persisted: Option<PersistedGraph>,
    ) -> Self {
        let seed = persisted.and_then(|persisted| {
            let matches = reachability_scope.as_ref() == Some(&persisted.reachability_scope)
                && connection_cable_sets(&connections)
                    == connection_cable_sets(&persisted.connections);
            if matches {
                Some((persisted.graph, None))
            } else {
                tracing::debug!(
                    "persisted graph does not match the viewer session's connections or \
                     reachability scope; it will be lowered again on first use"
                );
                None
            }
        });
        let inner = OnceLock::new();
        if let Some(seed) = seed {
            let _ = inner.set(Ok(seed));
        }
        Self {
            fabric,
            connections: Arc::new(connections),
            reachability_scope,
            inner: Arc::new(inner),
            #[cfg(test)]
            build_hook: Default::default(),
        }
    }

    /// The same session with no reachability scope, so its build fails.
    #[cfg(test)]
    pub(crate) fn without_scope(&self) -> Self {
        Self::new(Arc::clone(&self.fabric), (*self.connections).clone(), None)
    }

    /// Return the graph if it has already been built, without triggering a build.
    /// A build that failed reports its error.
    pub fn try_get(&self) -> Result<Option<Arc<FabricGraph>>> {
        match self.inner.get() {
            None => Ok(None),
            Some(Ok((graph, _))) => Ok(Some(Arc::clone(graph))),
            Some(Err(reason)) => Err(anyhow::anyhow!("{reason}")),
        }
    }

    /// Get the graph, building it lazily on first call.
    ///
    /// The build is a blocking, many-second lowering: async handlers call this
    /// from `spawn_blocking`. Concurrent first callers wait on one build, and
    /// the outcome, a failure included, is kept.
    pub fn get(&self) -> Result<Arc<FabricGraph>> {
        let built = self
            .inner
            .get_or_init(|| self.build().map_err(|error| format!("{error:#}")));
        match built {
            Ok((graph, _)) => Ok(Arc::clone(graph)),
            Err(reason) => Err(anyhow::anyhow!("{reason}")),
        }
    }

    fn build(&self) -> Result<BuiltGraph> {
        #[cfg(test)]
        {
            let hook = self.build_hook.lock().expect("build hook").clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        let reachability_scope = self.reachability_scope.clone().ok_or_else(|| {
            anyhow::anyhow!(
                "cable-cut simulation is unavailable: no authoritative persisted reachability scope was supplied"
            )
        })?;
        // Reconstruct a FabricDef with connections for the graph builder.
        let mut graph_fabric = (*self.fabric).clone();
        graph_fabric.connections = (*self.connections).clone();
        let dir = tempfile::Builder::new()
            .prefix("computwin-view-graph-")
            .tempdir()
            .context("Failed to create temp dir for graph")?;
        let graph = Arc::new(build_graph(&graph_fabric, reachability_scope, dir.path())?);
        Ok((graph, Some(Arc::new(dir))))
    }
}

/// Shared application state passed to all handlers.
pub(crate) fn new_navigation_session() -> Arc<str> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let clock = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{:x}-{:x}-{:x}",
        std::process::id(),
        clock,
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
    .into()
}

#[derive(Clone)]
pub struct AppState {
    /// Per-instance token for correlating navigation across a viewer reload.
    pub(crate) navigation_session: Arc<str>,
    pub(crate) fabric: Arc<FabricDef>,
    pub(crate) materialized: Arc<MaterializedView>,
    /// Lazy graph — only built on first analysis/simulation request.
    pub lazy_graph: LazyGraph,
    /// Reconciliation drift data (present when observed state is loaded).
    pub drift: Option<Arc<DriftState>>,
    /// Lazy fabric JSON — only built on first /api/fabric request.
    lazy_fabric_json: Arc<OnceLock<CachedResult<Bytes>>>,
    /// Lazy base JSON (racks/panels/devices only, no cables).
    lazy_base_json: Arc<OnceLock<CachedResult<Bytes>>>,
    /// Lazy cables JSON (connectors + cables only).
    lazy_cables_json: Arc<OnceLock<CachedResult<Bytes>>>,
    /// Pre-computed JSON string for /api/layout.
    pub cached_layout_json: Bytes,
    /// Pre-computed layout response — avoids redundant compute_layout in packed base.
    cached_layout: Arc<LayoutResponse>,
    /// Lazy index: rack_id → set of connector IDs on that rack.
    /// Used by cables_for_racks() for O(1) lookup instead of scanning all connectors.
    lazy_rack_connector_index: Arc<OnceLock<CachedResult<RackConnectorIndex>>>,
    /// Lazy index: connector_id → index into materialized.connectors.
    lazy_connector_by_id: Arc<OnceLock<HashMap<String, usize>>>,
    /// Lazy packed base: maps, halls, and JSON bundled together in a single OnceLock
    /// to avoid a race condition where maps is set but halls/json aren't yet.
    lazy_packed_base: Arc<OnceLock<CachedResult<PackedBaseBundle>>>,
    /// Lazy RTCB packed cables, encoded straight from the columns.
    lazy_packed_cables_bin: Arc<OnceLock<CachedResult<Bytes>>>,
    /// Lazy per-hall row lists; hall chunks are encoded on demand from them.
    lazy_hall_buckets: Arc<OnceLock<CachedResult<packed::HallBuckets>>>,
    /// Lazy columnar connector data (SoA) — built once, shared by all packed builders.
    lazy_connector_cols: Arc<OnceLock<CachedResult<packed_soa::ConnectorColumns>>>,
    /// Fabric, materialized view, and diagnostic index bound by one
    /// correspondence check for all rendering endpoints.
    diagnostic_rendering: Arc<fabric_engine::detail::DiagnosticRenderingContext>,
    /// Lazy traced active-endpoint logical paths — shared by topology and link detail.
    lazy_logical_trace_cache: Arc<OnceLock<CachedResult<crate::logical::LogicalTraceCache>>>,
    /// Lazy default logical topology — built once, shared by 2D and 3D logical layers.
    lazy_logical_topology:
        Arc<OnceLock<CachedResult<Arc<crate::logical::LogicalTopologyResponse>>>>,
    /// Lazy index from MaterializedView cable id (incl. panel-routed
    /// patch.src/trunk/patch.dst segments) to the graph CableId used by
    /// the failure simulator. Built on first failure-impact request.
    lazy_mv_cable_to_graph: Arc<OnceLock<CachedResult<HashMap<String, fabric_graph::CableId>>>>,
    /// Whether this state retained authoritative logical ConnectionDefs.
    simulation_connection_model: SimulationConnectionModel,
    /// Test hooks run at the start of a lazy build, to hold one open.
    #[cfg(test)]
    test_build_hooks: Arc<TestBuildHooks>,
}

/// Test hook run at the start of one lazy build.
#[cfg(test)]
pub(crate) type BuildHook = Arc<dyn Fn() + Send + Sync>;

#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestBuildHooks {
    logical_trace: std::sync::Mutex<Option<BuildHook>>,
}

impl AppState {
    pub fn fabric(&self) -> &FabricDef {
        &self.fabric
    }

    pub fn materialized(&self) -> &MaterializedView {
        &self.materialized
    }

    pub(crate) fn layout(&self) -> &LayoutResponse {
        &self.cached_layout
    }

    /// Get the pre-serialized fabric JSON, building it lazily on first access.
    pub fn fabric_json(&self) -> Result<&Bytes> {
        Ok(cached_value(self.lazy_fabric_json.get_or_init(|| {
            let t0 = Instant::now();
            let json = build_filtered_fabric_json(&self.materialized)
                .map_err(|error| format!("filtered fabric serialization failed: {error}"))?;
            tracing::info!(
                "[fabric_json] built lazily: {:.2?} ({:.1} MB)",
                t0.elapsed(),
                json.len() as f64 / 1_048_576.0
            );
            Ok(Bytes::from(json))
        }))?)
    }

    /// Base fabric data: racks, panels, devices only (no cables/connectors).
    /// Small response — browser can render racks immediately.
    pub fn fabric_base_json(&self) -> Result<&Bytes> {
        Ok(cached_value(self.lazy_base_json.get_or_init(|| {
            let t0 = Instant::now();
            let json = build_base_json(&self.materialized)
                .map_err(|error| format!("fabric base serialization failed: {error}"))?;
            tracing::info!(
                "[fabric_base_json] built: {:.2?} ({:.1} MB)",
                t0.elapsed(),
                json.len() as f64 / 1_048_576.0
            );
            Ok(Bytes::from(json))
        }))?)
    }

    /// Cables + connectors data for progressive loading.
    pub fn fabric_cables_json(&self) -> Result<&Bytes> {
        Ok(cached_value(self.lazy_cables_json.get_or_init(|| {
            let t0 = Instant::now();
            let json = build_cables_json(&self.materialized)
                .map_err(|error| format!("fabric cable serialization failed: {error}"))?;
            tracing::info!(
                "[fabric_cables_json] built: {:.2?} ({:.1} MB)",
                t0.elapsed(),
                json.len() as f64 / 1_048_576.0
            );
            Ok(Bytes::from(json))
        }))?)
    }

    /// Get or lazily build the exact rack → connector/cable ordinal index.
    ///
    /// Ownership comes from the shared checked projection
    /// (`materialized_connector_rack_ownership`), never from splitting a
    /// display path. Corrupt ownership on a rendered cable fails closed and
    /// the failure is cached and served as an error.
    fn rack_connector_index(&self) -> Result<&RackConnectorIndex> {
        cached_value(self.lazy_rack_connector_index.get_or_init(|| {
            let t0 = Instant::now();
            let index = RackConnectorIndex::build(&self.materialized)
                .map_err(|error| format!("rack connector ownership is invalid: {error:#}"))?;
            tracing::info!(
                "[rack_connector_index] built: {} racks, {} owned connectors in {:.2?}",
                index.connectors_by_rack.len(),
                index
                    .connectors_by_rack
                    .values()
                    .map(|v| v.len())
                    .sum::<usize>(),
                t0.elapsed()
            );
            Ok(index)
        }))
    }

    /// Get or lazily build the connector_id → connector index.
    fn connector_by_id_index(&self) -> &HashMap<String, usize> {
        self.lazy_connector_by_id.get_or_init(|| {
            let t0 = Instant::now();
            let index: HashMap<String, usize> = self
                .materialized
                .connectors
                .iter()
                .enumerate()
                .map(|(i, c)| (c.id.to_string(), i))
                .collect();
            tracing::info!(
                "[connector_by_id_index] built: {} entries in {:.2?}",
                index.len(),
                t0.elapsed()
            );
            index
        })
    }

    pub fn materialized_connector(
        &self,
        connector_id: &fabric_model::connector_id::ConnectorId,
    ) -> Option<&fabric_model::materialized::MvConnector> {
        // The lookup index is built keyed by Display strings on the
        // ConnectorId; materialize once at the boundary so the API takes
        // the typed reference natively.
        let key = connector_id.to_string();
        self.connector_by_id_index()
            .get(key.as_str())
            .and_then(|idx| self.materialized.connectors.get(*idx))
    }

    /// Get the pre-serialized packed base JSON, building it lazily on first access.
    pub fn packed_base_json(&self) -> Result<&Bytes> {
        Ok(&self.packed_base_bundle()?.json)
    }

    /// Get the marker-bearing diagnostic index for rendering lookups.
    pub fn diagnostic_connector_index(&self) -> &fabric_engine::detail::DiagnosticConnectorIndex {
        self.diagnostic_rendering.connector_index()
    }

    pub fn diagnostic_rendering_context(
        &self,
    ) -> &fabric_engine::detail::DiagnosticRenderingContext {
        &self.diagnostic_rendering
    }

    /// MV cable id → graph `CableId`. Lets the failure simulator resolve
    /// patch.src/trunk/patch.dst segment ids back to the underlying
    /// connection's graph cable id (a single ConnectionDef expands into
    /// multiple MvCables along a panel-routed path).
    pub fn mv_cable_to_graph(
        &self,
    ) -> std::result::Result<&HashMap<String, fabric_graph::CableId>, CableResolutionError> {
        if let SimulationConnectionModel::Unavailable { reason } = &self.simulation_connection_model
        {
            return Err(CableResolutionError::SimulationUnavailable {
                reason: reason.clone(),
            });
        }
        let cached = self.lazy_mv_cable_to_graph.get_or_init(|| {
            let t0 = Instant::now();
            let idx = self.diagnostic_connector_index();
            let map =
                crate::logical::build_mv_cable_to_graph(&self.fabric, &self.materialized, idx)
                    .map_err(|error| format!("{error:#}"))?;
            tracing::info!(
                "[mv_cable_to_graph] built in {:.2?} ({} mv cable ids → {} graph ids)",
                t0.elapsed(),
                map.len(),
                map.values().collect::<std::collections::HashSet<_>>().len()
            );
            Ok(map)
        });
        cached
            .as_ref()
            .map_err(|reason| CableResolutionError::MappingFailed {
                reason: reason.clone(),
            })
    }

    /// Resolve an operator-facing/public cable id to the graph cable id used
    /// by failure simulation. Public segment identity is a closed exact map;
    /// raw graph names are not accepted through this boundary.
    pub fn graph_cable_id_for_public_id(
        &self,
        cable_id: &str,
    ) -> std::result::Result<CableId, CableResolutionError> {
        self.mv_cable_to_graph()?
            .get(cable_id)
            .copied()
            .ok_or_else(|| CableResolutionError::PublicCableNotFound {
                cable_id: cable_id.to_string(),
            })
    }

    /// Get the default logical topology, building it once per project state.
    pub fn logical_topology(
        &self,
        limit: crate::logical::LogicalQueryLimit,
    ) -> Result<Arc<crate::logical::LogicalTopologyResponse>> {
        if limit == crate::logical::LogicalQueryLimit::default() {
            let trace_cache = self.logical_trace_cache()?;
            let cached = self.lazy_logical_topology.get_or_init(|| {
                let t0 = Instant::now();
                let topology = trace_cache
                    .topology(
                        &self.materialized,
                        crate::logical::LogicalQueryLimit::default(),
                    )
                    .map_err(|error| format!("{error:#}"))?;
                tracing::info!(
                    "[logical_topology] built in {:.2?}: {} shown / {} total logical links",
                    t0.elapsed(),
                    topology.shown_links,
                    topology.total_links
                );
                Ok(Arc::new(topology))
            });
            Ok(Arc::clone(cached_value(cached)?))
        } else {
            self.logical_trace_cache()?
                .topology(&self.materialized, limit)
                .map(Arc::new)
        }
    }

    /// Get one logical link detail from the cached active-endpoint trace.
    pub fn logical_link_detail(
        &self,
        link_id: &str,
    ) -> Result<Option<crate::logical::LogicalLinkDetail>> {
        self.logical_trace_cache()?.link_detail(link_id)
    }

    fn logical_trace_cache(&self) -> Result<&crate::logical::LogicalTraceCache> {
        let cached = self.lazy_logical_trace_cache.get_or_init(|| {
            #[cfg(test)]
            {
                let hook = self.test_build_hooks.logical_trace.lock().unwrap().clone();
                if let Some(hook) = hook {
                    hook();
                }
            }
            let t0 = Instant::now();
            let cache =
                crate::logical::LogicalTraceCache::build(self.diagnostic_rendering_context())
                    .map_err(|error| format!("{error:#}"))?;
            tracing::info!(
                "[logical_trace_cache] traced {} active endpoint paths in {:.2?}",
                cache.len(),
                t0.elapsed()
            );
            Ok(cache)
        });
        cached
            .as_ref()
            .map_err(|error| anyhow::anyhow!(error.clone()))
    }

    /// Get the ConnectorColumns (SoA), building once on first access.
    /// All packed cable builders read from this cached structure.
    fn connector_columns(&self) -> Result<&packed_soa::ConnectorColumns> {
        cached_value(self.lazy_connector_cols.get_or_init(|| {
            let maps = packed_soa::build_packed_maps(&self.materialized, &self.cached_layout)
                .map_err(|error| format!("packed map construction failed: {error}"))?;
            packed_soa::build_connector_columns(&self.fabric.connectors, &self.materialized, &maps)
                .map_err(|error| format!("packed connector construction failed: {error}"))
        }))
    }

    /// Get the packed base bundle (maps + halls + json), building atomically on first access.
    /// Uses ConnectorColumns for connector/cable counts (no redundant mate_groups HashMap).
    fn packed_base_bundle(&self) -> Result<&PackedBaseBundle> {
        cached_value(self.lazy_packed_base.get_or_init(|| {
            let t0 = Instant::now();
            let cols = self
                .connector_columns()
                .map_err(|error| format!("{error:#}"))?;
            let (base, _) = packed::build_packed_base_with_layout_and_connectors(
                &self.materialized,
                &self.cached_layout,
                &self.fabric.connectors,
                Some((cols.packed_count, cols.cable_a.len())),
            )
            .map_err(|error| format!("packed base construction failed: {error}"))?;
            let halls = base.halls.clone();
            let json = serde_json::to_string(&base)
                .map_err(|error| format!("packed base serialization failed: {error}"))?;
            tracing::info!(
                "[packed_base_json] built: {:.2?} ({:.1} MB)",
                t0.elapsed(),
                json.len() as f64 / 1_048_576.0
            );
            Ok(PackedBaseBundle {
                halls,
                json: Bytes::from(json),
            })
        }))
    }

    /// Get the RTCB packed cables, encoded once straight from the columns.
    pub fn packed_cables_binary(&self) -> Result<&Bytes> {
        Ok(cached_value(self.lazy_packed_cables_bin.get_or_init(
            || {
                let cols = self
                    .connector_columns()
                    .map_err(|error| format!("{error:#}"))?;
                packed_soa::encode_packed_cables_from_columns(cols)
                    .map(Bytes::from)
                    .map_err(|error| format!("packed binary encoding failed: {error}"))
            },
        ))?)
    }

    /// Get detail metadata for the entity of `kind` at `address`.
    pub fn entity_detail(&self, kind: &str, address: &str) -> Result<Option<packed::EntityDetail>> {
        Ok(packed::build_entity_detail(
            kind,
            address,
            &self.materialized,
        ))
    }

    /// Get the per-hall row lists, building them once.
    fn hall_buckets(&self) -> Result<&packed::HallBuckets> {
        cached_value(self.lazy_hall_buckets.get_or_init(|| {
            let bundle = self
                .packed_base_bundle()
                .map_err(|error| format!("{error:#}"))?;
            let cols = self
                .connector_columns()
                .map_err(|error| format!("{error:#}"))?;
            packed::HallBuckets::from_columns(cols, &bundle.halls)
                .map_err(|error| format!("packed hall bucket construction failed: {error}"))
        }))
    }

    /// Encode the Arrow IPC bundle (connectors + cables + panel_peers) on
    /// demand. Blocking work: async handlers call it off the async workers.
    pub fn packed_arrow_ipc_binary(&self) -> Result<Vec<u8>> {
        let t0 = Instant::now();
        let ipc = packed_soa::arrow_ipc_from_columns(self.connector_columns()?)
            .map_err(|error| anyhow::anyhow!("packed Arrow IPC construction failed: {error}"))?;
        tracing::info!(
            "[packed_arrow_ipc_binary] total: {:.2?} ({:.1} MB)",
            t0.elapsed(),
            ipc.bundle.len() as f64 / 1_048_576.0
        );
        Ok(ipc.bundle)
    }

    /// Encode one hall's cable chunk on demand; `None` for an unknown hall.
    /// Blocking work: async handlers call it off the async workers.
    pub fn hall_cable_chunk(&self, hall_idx: usize) -> Result<Option<Vec<u8>>> {
        let buckets = self.hall_buckets()?;
        packed_soa::encode_hall_chunk_from_columns(self.connector_columns()?, buckets, hall_idx)
            .map_err(|error| anyhow::anyhow!("packed hall chunk encoding failed: {error}"))
    }

    pub(crate) fn packed_cable_ids(&self) -> Result<&[String]> {
        Ok(&self.connector_columns()?.cable_ids)
    }

    pub(crate) fn packed_cable_api_metadata(
        &self,
        cable_index: usize,
    ) -> Result<PackedCableApiMetadata> {
        let columns = self.connector_columns()?;
        let row = |values: &[u32], label: &str| {
            values.get(cable_index).copied().ok_or_else(|| {
                anyhow::anyhow!("packed cable index {cable_index} has no {label} row")
            })
        };
        let endpoint_a = row(&columns.cable_a, "endpoint A")? as usize;
        let endpoint_b = row(&columns.cable_b, "endpoint B")? as usize;
        let connector_row = |values: &[u32], endpoint: usize, label: &str| {
            values.get(endpoint).copied().ok_or_else(|| {
                anyhow::anyhow!(
                    "packed cable index {cable_index} {label} connector {endpoint} is missing"
                )
            })
        };
        let parent_row = |values: &[u8], endpoint: usize, label: &str| {
            values.get(endpoint).copied().ok_or_else(|| {
                anyhow::anyhow!(
                    "packed cable index {cable_index} {label} connector {endpoint} is missing"
                )
            })
        };
        Ok(PackedCableApiMetadata {
            length_nm: columns
                .cable_length_nm
                .get(cable_index)
                .copied()
                .ok_or_else(|| {
                    anyhow::anyhow!("packed cable index {cable_index} has no length row")
                })?,
            segment_type: columns
                .cable_segment_type
                .get(cable_index)
                .copied()
                .ok_or_else(|| {
                    anyhow::anyhow!("packed cable index {cable_index} has no segment row")
                })?,
            parent_type_a: parent_row(&columns.parent_type, endpoint_a, "endpoint A")?,
            parent_type_b: parent_row(&columns.parent_type, endpoint_b, "endpoint B")?,
            rack_idx_a: connector_row(&columns.rack_idx, endpoint_a, "endpoint A")?,
            rack_idx_b: connector_row(&columns.rack_idx, endpoint_b, "endpoint B")?,
            cross_x: *columns.cable_cross_x.get(cable_index).ok_or_else(|| {
                anyhow::anyhow!("packed cable index {cable_index} has no crossing row")
            })?,
        })
    }

    /// Build cables JSON filtered to cables touching the given rack IDs.
    /// Used for viewport-aware progressive cable loading at hyperscale.
    ///
    /// Every cable with an endpoint owned by a requested rack appears exactly
    /// once, in materialized order, with both endpoint connector rows.
    pub fn cables_for_racks(&self, rack_ids: &HashSet<String>) -> Result<String> {
        let t0 = Instant::now();
        let mv = &self.materialized;
        let index = self.rack_connector_index()?;

        let mut cable_indices: std::collections::BTreeSet<usize> =
            std::collections::BTreeSet::new();
        for rack_id in rack_ids {
            if let Some(connectors) = index.connectors_by_rack.get(rack_id) {
                for &connector in connectors {
                    cable_indices.extend(index.cables_by_connector[connector].iter().copied());
                }
            }
        }

        let cables: Vec<LeanCable> = cable_indices
            .iter()
            .map(|&i| &mv.cables[i])
            .map(|c| LeanCable {
                id: &c.id,
                connector_a: &c.connector_a,
                connector_b: &c.connector_b,
                strand_count: c.strand_count,
                length_m: c.length_m,
                medium: &c.medium,
                bundle: c.bundle.as_deref(),
                cable_class: c.cable_class.as_deref(),
                weight_kg_per_m: c.weight_kg_per_m,
                total_weight_kg: c.total_weight_kg,
                weight_source: c.weight_source,
            })
            .collect();

        // Both endpoint rows of every admitted cable, by exact ordinal.
        let needed_connectors: std::collections::BTreeSet<usize> = cable_indices
            .iter()
            .flat_map(|&cable| index.cable_endpoints[cable])
            .collect();
        let connectors: Vec<LeanConnector> = needed_connectors
            .into_iter()
            .map(|ordinal| {
                let c = &mv.connectors[ordinal];
                LeanConnector {
                    id: &c.id,
                    bind_port: c.bind_port.as_deref(),
                    parent: c.parent.as_deref(),
                    parent_index: c.parent_index,
                    position: &c.position,
                }
            })
            .collect();

        tracing::info!(
            "[cables_for_racks] {} racks → {} connectors, {} cables in {:.2?}",
            rack_ids.len(),
            connectors.len(),
            cables.len(),
            t0.elapsed()
        );

        #[derive(serde::Serialize)]
        struct CablesResponse<'a> {
            connectors: Vec<LeanConnector<'a>>,
            cables: Vec<LeanCable<'a>>,
        }

        safe_serialize(&CablesResponse { connectors, cables }, "cables_for_racks")
    }
}

/// Exact per-device port-bank admission shared by every viewer load path
/// (RT-ARCH-146): `from_fabric*` applies it to the view it materializes and
/// `from_materialized_view` to the reloaded view, so the two cannot drift.
///
/// RT-ARCH-138: `PortDef.index` is the 0-based ordinal within its own bank
/// (`ports` or `nvlink_ports`); identities are the port paths.
fn validate_device_port_banks(device: &fabric_model::MvDevice) -> Result<()> {
    let mut port_paths = HashSet::with_capacity(
        device
            .ports
            .len()
            .checked_add(device.nvlink_ports.len())
            .context("materialized device port count overflow")?,
    );
    for (bank, ports) in [
        ("interface", &device.ports),
        ("NVLink", &device.nvlink_ports),
    ] {
        for (ordinal, port) in ports.iter().enumerate() {
            if usize::try_from(port.index).ok() != Some(ordinal) {
                anyhow::bail!(
                    "materialized device '{}' {} port record {} has index {}, expected {}",
                    device.path,
                    bank,
                    ordinal,
                    port.index,
                    ordinal
                );
            }
            if port.path.is_empty() {
                anyhow::bail!(
                    "materialized device '{}' has an empty path for port {}",
                    device.path,
                    port.index
                );
            }
            if !port_paths.insert(port.path.as_str()) {
                anyhow::bail!(
                    "materialized device '{}' repeats port path '{}' across its exact port banks",
                    device.path,
                    port.path
                );
            }
        }
    }
    Ok(())
}

/// Apply [`validate_device_port_banks`] to every device of a view.
fn validate_materialized_port_banks(mv: &MaterializedView) -> Result<()> {
    mv.devices.iter().try_for_each(validate_device_port_banks)
}

/// Exact rack → connector → cable ordinals for viewport cable filtering
/// (RT-ARCH-103). Built from the shared checked ownership projection.
#[derive(Debug, Clone)]
pub(crate) struct RackConnectorIndex {
    /// Rack ID → ordinals into `materialized.connectors`, ascending.
    connectors_by_rack: HashMap<String, Vec<usize>>,
    /// Connector ordinal → ordinals into `materialized.cables`, ascending.
    cables_by_connector: Vec<Vec<usize>>,
    /// Cable ordinal → [endpoint A, endpoint B] connector ordinals.
    cable_endpoints: Vec<[usize; 2]>,
}

impl RackConnectorIndex {
    pub(crate) fn build(mv: &MaterializedView) -> Result<Self> {
        use fabric_viewer_core::packed::{
            materialized_connector_rack_ownership, ConnectorRackOwnership,
        };
        let ownership = materialized_connector_rack_ownership(mv)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let mut connectors_by_rack: HashMap<String, Vec<usize>> = HashMap::new();
        for (ordinal, owner) in ownership.iter().enumerate() {
            if let ConnectorRackOwnership::Rack(rack) = owner {
                connectors_by_rack
                    .entry(mv.racks[*rack].id.clone())
                    .or_default()
                    .push(ordinal);
            }
        }
        let by_id: HashMap<&fabric_model::connector_id::ConnectorId, usize> = mv
            .connectors
            .iter()
            .enumerate()
            .map(|(ordinal, connector)| (&connector.id, ordinal))
            .collect();
        let mut cables_by_connector = vec![Vec::new(); mv.connectors.len()];
        let mut cable_endpoints = Vec::with_capacity(mv.cables.len());
        for (cable_ordinal, cable) in mv.cables.iter().enumerate() {
            // The ownership projection already proved every endpoint exists.
            let a = by_id[&cable.connector_a];
            let b = by_id[&cable.connector_b];
            cables_by_connector[a].push(cable_ordinal);
            if b != a {
                cables_by_connector[b].push(cable_ordinal);
            }
            cable_endpoints.push([a, b]);
        }
        Ok(Self {
            connectors_by_rack,
            cables_by_connector,
            cable_endpoints,
        })
    }
}

/// Lean connector for viewer JSON — only fields the viewer actually reads.
#[derive(serde::Serialize)]
struct LeanConnector<'a> {
    id: &'a fabric_model::connector_id::ConnectorId,
    #[serde(skip_serializing_if = "Option::is_none")]
    bind_port: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: &'a Option<fabric_model::PositionDef>,
}

/// Lean cable for viewer JSON — only fields the viewer actually reads.
#[derive(serde::Serialize)]
struct LeanCable<'a> {
    id: &'a str,
    connector_a: &'a fabric_model::connector_id::ConnectorId,
    connector_b: &'a fabric_model::connector_id::ConnectorId,
    strand_count: u16,
    /// `null` for an authored unknown length (RT-ARCH-794).
    length_m: Option<f64>,
    medium: &'a fabric_model::CableMedium,
    #[serde(skip_serializing_if = "Option::is_none")]
    bundle: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cable_class: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    weight_kg_per_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_weight_kg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    weight_source: Option<fabric_model::MvWeightSource>,
}

/// Wrapper struct for direct serialization (avoids intermediate serde_json::Value).
#[derive(serde::Serialize)]
struct FabricResponse<'a> {
    units: &'a str,
    racks: &'a [fabric_model::MvRack],
    panels: &'a [fabric_model::MvPatchPanel],
    devices: Vec<&'a fabric_model::MvDevice>,
    transceivers: Vec<&'a fabric_model::MvTransceiver>,
    connectors: Vec<LeanConnector<'a>>,
    cables: Vec<LeanCable<'a>>,
    strands: [(); 0],
    bundles: &'a [fabric_model::MvBundle],
    cable_classes: &'a std::collections::BTreeMap<String, fabric_model::CableClassSpec>,
    cable_overrides: &'a [fabric_model::CableWeightOverrideSpec],
    trunk_overrides: &'a [fabric_model::TrunkWeightOverrideSpec],
    trunk_groups: &'a [fabric_model::MvTrunkGroup],
    bom: [(); 0],
    cable_count: usize,
    connector_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    facility: Option<&'a fabric_model::MvFacility>,
    pathways: &'a [fabric_model::MvPathway],
    cable_routes: &'a [fabric_model::MvCableRoute],
    power_domains: &'a [fabric_model::MvPowerDomain],
    route_policies: &'a [fabric_model::RoutePolicySpec],
    constraint_results: &'a [fabric_model::MvConstraintResult],
}

/// Build the filtered fabric JSON string for /api/fabric.
///
/// Keeps physical NVSwitch trays, but strips GPUs, internal connectors, strands,
/// and BOM to keep the response small for 3D rendering.
/// Uses lean structs (only viewer-needed fields) and direct serialization.
fn safe_serialize<T: serde::Serialize>(value: &T, context: &str) -> Result<String> {
    serde_json::to_string(value).with_context(|| format!("{context} JSON serialization failed"))
}

fn build_filtered_fabric_json(mv: &MaterializedView) -> Result<String> {
    let internal_device_paths: HashSet<String> = mv
        .devices
        .iter()
        .filter(|device| matches!(device.node_kind, fabric_model::schema::NodeKind::Gpu))
        .map(|d| d.path.clone())
        .collect();
    let internal_ports = packed::internal_bind_ports(mv);

    let devices: Vec<_> = mv
        .devices
        .iter()
        .filter(|d| !internal_device_paths.contains(&d.path))
        .collect();
    let transceivers: Vec<_> = mv
        .transceivers
        .iter()
        .filter(|t| {
            t.device_path
                .as_ref()
                .map_or(true, |path| !internal_device_paths.contains(path))
        })
        .collect();

    // Referenced cable endpoints remain inspectable without geometry. Avoid
    // expanding unused unpositioned inventory at hyperscale.
    let referenced: HashSet<_> = mv
        .cables
        .iter()
        .flat_map(|c| [&c.connector_a, &c.connector_b])
        .collect();
    let connectors: Vec<LeanConnector> = mv
        .connectors
        .iter()
        .filter(|c| {
            if c.position.is_none() && !referenced.contains(&c.id) {
                return false;
            }
            if let Some(ref bp) = c.bind_port {
                !packed::is_internal_bind_port(bp, &internal_ports)
            } else {
                true
            }
        })
        .map(|c| LeanConnector {
            id: &c.id,
            bind_port: c.bind_port.as_deref(),
            parent: c.parent.as_deref(),
            parent_index: c.parent_index,
            position: &c.position,
        })
        .collect();

    let retained_connectors: HashSet<&fabric_model::connector_id::ConnectorId> =
        connectors.iter().map(|c| c.id).collect();

    let cables: Vec<LeanCable> = mv
        .cables
        .iter()
        .filter(|cab| {
            retained_connectors.contains(&cab.connector_a)
                && retained_connectors.contains(&cab.connector_b)
        })
        .map(|c| LeanCable {
            id: &c.id,
            connector_a: &c.connector_a,
            connector_b: &c.connector_b,
            strand_count: c.strand_count,
            length_m: c.length_m,
            medium: &c.medium,
            bundle: c.bundle.as_deref(),
            cable_class: c.cable_class.as_deref(),
            weight_kg_per_m: c.weight_kg_per_m,
            total_weight_kg: c.total_weight_kg,
            weight_source: c.weight_source,
        })
        .collect();

    let resp = FabricResponse {
        units: &mv.units,
        racks: &mv.racks,
        panels: &mv.panels,
        devices,
        transceivers,
        connectors,
        cables,
        strands: [],
        bundles: &mv.bundles,
        cable_classes: &mv.cable_classes,
        cable_overrides: &mv.cable_overrides,
        trunk_overrides: &mv.trunk_overrides,
        trunk_groups: &mv.trunk_groups,
        bom: [],
        cable_count: mv.cables.len(),
        connector_count: mv.connectors.len(),
        facility: mv.facility.as_ref(),
        pathways: &mv.pathways,
        cable_routes: &mv.cable_routes,
        power_domains: &mv.power_domains,
        route_policies: &mv.route_policies,
        constraint_results: &mv.constraint_results,
    };
    safe_serialize(&resp, "build_filtered_fabric_json")
}

/// Build the base fabric JSON (racks, panels, devices — no cables/connectors).
/// Small response suitable for immediate 3D rendering.
fn build_base_json(mv: &MaterializedView) -> Result<String> {
    let internal_device_paths: HashSet<String> = mv
        .devices
        .iter()
        .filter(|device| matches!(device.node_kind, fabric_model::schema::NodeKind::Gpu))
        .map(|d| d.path.clone())
        .collect();

    let devices: Vec<_> = mv
        .devices
        .iter()
        .filter(|d| !internal_device_paths.contains(&d.path))
        .collect();
    let transceivers: Vec<_> = mv
        .transceivers
        .iter()
        .filter(|t| {
            t.device_path
                .as_ref()
                .map_or(true, |path| !internal_device_paths.contains(path))
        })
        .collect();

    #[derive(serde::Serialize)]
    struct BaseResponse<'a> {
        units: &'a str,
        racks: &'a [fabric_model::MvRack],
        panels: &'a [fabric_model::MvPatchPanel],
        devices: Vec<&'a fabric_model::MvDevice>,
        transceivers: Vec<&'a fabric_model::MvTransceiver>,
        bundles: &'a [fabric_model::MvBundle],
        cable_classes: &'a std::collections::BTreeMap<String, fabric_model::CableClassSpec>,
        cable_overrides: &'a [fabric_model::CableWeightOverrideSpec],
        trunk_overrides: &'a [fabric_model::TrunkWeightOverrideSpec],
        trunk_groups: &'a [fabric_model::MvTrunkGroup],
        #[serde(skip_serializing_if = "Option::is_none")]
        facility: Option<&'a fabric_model::MvFacility>,
        pathways: &'a [fabric_model::MvPathway],
        cable_routes: &'a [fabric_model::MvCableRoute],
        power_domains: &'a [fabric_model::MvPowerDomain],
        route_policies: &'a [fabric_model::RoutePolicySpec],
        constraint_results: &'a [fabric_model::MvConstraintResult],
        /// Total cable count, so the viewer knows how much data is pending.
        cable_count: usize,
        connector_count: usize,
    }

    let resp = BaseResponse {
        units: &mv.units,
        racks: &mv.racks,
        panels: &mv.panels,
        devices,
        transceivers,
        bundles: &mv.bundles,
        cable_classes: &mv.cable_classes,
        cable_overrides: &mv.cable_overrides,
        trunk_overrides: &mv.trunk_overrides,
        trunk_groups: &mv.trunk_groups,
        facility: mv.facility.as_ref(),
        pathways: &mv.pathways,
        cable_routes: &mv.cable_routes,
        power_domains: &mv.power_domains,
        route_policies: &mv.route_policies,
        constraint_results: &mv.constraint_results,
        cable_count: mv.cables.len(),
        connector_count: mv.connectors.len(),
    };
    safe_serialize(&resp, "build_base_json")
}

/// Build the cables JSON (connectors + cables only) for progressive loading.
///
/// Retain exact public cable membership even when physical placement is absent.
/// Unmated unpositioned connectors remain excluded to bound inventory size.
fn build_cables_json(mv: &MaterializedView) -> Result<String> {
    // Filter 1: Exclude NVLink-internal device connectors.
    let internal_ports = packed::internal_bind_ports(mv);

    // Cable inspection does not require geometry. Include referenced endpoints
    // while excluding unused unpositioned connector inventory.
    let referenced: HashSet<_> = mv
        .cables
        .iter()
        .flat_map(|c| [&c.connector_a, &c.connector_b])
        .collect();
    let connectors: Vec<LeanConnector> = mv
        .connectors
        .iter()
        .filter(|c| {
            if c.position.is_none() && !referenced.contains(&c.id) {
                return false;
            }
            // Skip NVLink-internal connectors
            if let Some(ref bp) = c.bind_port {
                if packed::is_internal_bind_port(bp, &internal_ports) {
                    return false;
                }
            }
            true
        })
        .map(|c| LeanConnector {
            id: &c.id,
            bind_port: c.bind_port.as_deref(),
            parent: c.parent.as_deref(),
            parent_index: c.parent_index,
            position: &c.position,
        })
        .collect();

    let retained_connectors: HashSet<&fabric_model::connector_id::ConnectorId> =
        connectors.iter().map(|c| c.id).collect();

    // Preserve cables with both exact public endpoint records, placed or not.
    let cables: Vec<LeanCable> = mv
        .cables
        .iter()
        .filter(|cab| {
            retained_connectors.contains(&cab.connector_a)
                && retained_connectors.contains(&cab.connector_b)
        })
        .map(|c| LeanCable {
            id: &c.id,
            connector_a: &c.connector_a,
            connector_b: &c.connector_b,
            strand_count: c.strand_count,
            length_m: c.length_m,
            medium: &c.medium,
            bundle: c.bundle.as_deref(),
            cable_class: c.cable_class.as_deref(),
            weight_kg_per_m: c.weight_kg_per_m,
            total_weight_kg: c.total_weight_kg,
            weight_source: c.weight_source,
        })
        .collect();

    #[derive(serde::Serialize)]
    struct CablesResponse<'a> {
        connectors: Vec<LeanConnector<'a>>,
        cables: Vec<LeanCable<'a>>,
        cable_routes: &'a [fabric_model::MvCableRoute],
    }

    tracing::info!(
        "[build_cables_json] {} connectors, {} cables (from {} total connectors, {} total cables)",
        connectors.len(),
        cables.len(),
        mv.connectors.len(),
        mv.cables.len()
    );

    let resp = CablesResponse {
        connectors,
        cables,
        cable_routes: &mv.cable_routes,
    };
    safe_serialize(&resp, "build_cables_json")
}

fn build_diagnostic_rendering_context(
    fabric: FabricDef,
    materialized: Arc<MaterializedView>,
    materialize_defaults: MaterializeDefaults,
    source_context: &str,
) -> Result<Arc<fabric_engine::detail::DiagnosticRenderingContext>> {
    let context = fabric_engine::physical_routes::diagnose_source_rendering_context(
        fabric,
        materialized,
        materialize_defaults,
    )
    .with_context(|| format!("invalid physical route model {source_context}"))?;
    Ok(Arc::new(context))
}

impl AppState {
    /// Build state from a desired FabricDef plus an observed topology.
    /// Runs reconciliation and pre-computes the diff-to-cable mapping.
    pub fn from_fabric_with_observed(
        fabric: FabricDef,
        observed: &ObservedTopology,
        lens: Lens,
    ) -> Result<Self> {
        Self::from_fabric_with_observed_and_optional_scope(fabric, observed, lens, None)
    }

    /// Build desired/observed state with an authoritative persisted
    /// reachability contract for cable simulation.
    pub fn from_fabric_with_observed_and_reachability_scope(
        fabric: FabricDef,
        observed: &ObservedTopology,
        lens: Lens,
        reachability_scope: fabric_graph::ReachabilityScopeContract,
    ) -> Result<Self> {
        Self::from_fabric_with_observed_and_optional_scope(
            fabric,
            observed,
            lens,
            Some(reachability_scope),
        )
    }

    fn from_fabric_with_observed_and_optional_scope(
        fabric: FabricDef,
        observed: &ObservedTopology,
        lens: Lens,
        reachability_scope: Option<fabric_graph::ReachabilityScopeContract>,
    ) -> Result<Self> {
        let options = ReconcileOptions {
            lens,
            stale_days: 90,
        };
        let plan = fabric_reconcile::reconcile(&fabric, observed, &options);

        let materialize_defaults = MaterializeDefaults::default();
        let materialized =
            materialize(&fabric, materialize_defaults).map_err(|e| anyhow::anyhow!("{}", e))?;
        validate_materialized_port_banks(&materialized)
            .context("invalid port bank in desired fabric")?;
        let diff_cable_map = build_diff_cable_map(&plan.diffs, &materialized);

        let layout = compute_layout_from_source(&materialized, &fabric);
        packed::validate_packed_base_layout(&layout)
            .context("invalid packed layout identity, ownership, or coordinates")?;
        packed::validate_packed_layout_correspondence(&materialized, &layout)
            .context("invalid source ownership or layout correspondence")?;
        let cached_layout = Arc::new(layout);
        let cached_layout_json = Bytes::from(safe_serialize(&*cached_layout, "build_layout_json")?);

        let materialized = Arc::new(materialized);
        let diagnostic_rendering = build_diagnostic_rendering_context(
            fabric,
            Arc::clone(&materialized),
            materialize_defaults,
            "in desired fabric",
        )
        .context("could not persist exact logical-to-physical cable membership")?;
        let fabric = diagnostic_rendering.fabric_arc_for_diagnostic_rendering();
        let connections = fabric.connections.clone();

        let simulation_connection_model = if reachability_scope.is_some() {
            SimulationConnectionModel::Exact
        } else {
            SimulationConnectionModel::Unavailable {
                reason: "desired fabric has exact logical connections but no authoritative persisted reachability scope"
                    .to_string(),
            }
        };

        Ok(AppState {
            navigation_session: new_navigation_session(),
            lazy_graph: LazyGraph::new(Arc::clone(&fabric), connections, reachability_scope),
            fabric,
            drift: Some(Arc::new(DriftState::new(plan, diff_cable_map)?)),
            materialized,
            lazy_fabric_json: Arc::new(OnceLock::new()),
            lazy_base_json: Arc::new(OnceLock::new()),
            lazy_cables_json: Arc::new(OnceLock::new()),
            cached_layout_json,
            cached_layout,
            lazy_rack_connector_index: Arc::new(OnceLock::new()),
            lazy_connector_by_id: Arc::new(OnceLock::new()),
            lazy_packed_base: Arc::new(OnceLock::new()),
            lazy_packed_cables_bin: Arc::new(OnceLock::new()),
            lazy_hall_buckets: Arc::new(OnceLock::new()),
            lazy_connector_cols: Arc::new(OnceLock::new()),
            diagnostic_rendering,
            lazy_logical_trace_cache: Arc::new(OnceLock::new()),
            #[cfg(test)]
            test_build_hooks: Default::default(),
            lazy_logical_topology: Arc::new(OnceLock::new()),
            lazy_mv_cable_to_graph: Arc::new(OnceLock::new()),
            simulation_connection_model,
        })
    }

    /// Build state from an in-memory MaterializedView projection without
    /// re-materializing. No product path loads a persisted view; this is the
    /// strict reload contract exercised by the native projection tests.
    pub fn from_materialized_view(mv: MaterializedView) -> Result<Self> {
        if let Some(topology) = &mv.internal_topology {
            topology
                .validate(&mv.devices)
                .map_err(anyhow::Error::msg)
                .context("invalid typed internal topology in materialized view")?;
        }
        fabric_model::materialized::validate_materialized_rack_placements(&mv)?;
        for panel in &mv.panels {
            if panel.height_u == Some(0) {
                anyhow::bail!(
                    "materialized patch panel '{}' requires a positive height_u",
                    panel.id
                );
            }
        }
        for transceiver in &mv.transceivers {
            transceiver
                .validate_standard_physical_model()
                .with_context(|| {
                    format!(
                        "materialized transceiver '{}' has invalid capacity or connector metadata",
                        transceiver.id
                    )
                })?;
        }
        for device in &mv.devices {
            if device.height_u == Some(0) || (device.rack_id.is_some() && device.height_u.is_none())
            {
                anyhow::bail!(
                    "materialized device '{}' requires a positive height_u",
                    device.path
                );
            }
            if device.ports.len() != device.num_ports as usize {
                anyhow::bail!(
                    "materialized device '{}' declares {} ports but preserves {} port records",
                    device.path,
                    device.num_ports,
                    device.ports.len()
                );
            }
            if !matches!(device.node_kind, fabric_model::schema::NodeKind::Compute)
                && !device.nvlink_ports.is_empty()
            {
                anyhow::bail!(
                    "materialized non-compute device '{}' carries a compute NVLink port bank",
                    device.path
                );
            }
            validate_device_port_banks(device)?;
            let role = fabric_viewer_core::device_role::viewer_device_role(device)?;
            // SwitchDef reconstruction carries a tier; the role itself comes
            // only from the typed node_kind, never from this display string.
            if role.is_switch_shaped() && device.tier.as_deref().map_or(true, str::is_empty) {
                anyhow::bail!(
                    "materialized switch '{}' requires an explicit nonempty tier",
                    device.path
                );
            }
        }

        // Reconstruct a minimal FabricDef from the MV for layout/detail queries.
        let mut fabric = FabricDef::new("viewer");
        fabric.binary_cable_position_maps = mv.binary_cable_position_maps.clone();
        fabric.cable_classes = mv.cable_classes.clone();
        fabric.cable_overrides = mv.cable_overrides.clone();
        fabric.trunk_overrides = mv.trunk_overrides.clone();
        fabric.pathways = mv.pathways.clone();
        fabric.power_domains = mv
            .power_domains
            .iter()
            .map(|domain| fabric_model::PowerDomainSpec {
                id: domain.id.clone(),
                name: domain.name.clone(),
                max_kw: domain.max_kw,
                selector: domain.selector.clone(),
                members: domain.members.clone(),
                source: None,
            })
            .collect();
        fabric.route_policies = mv.route_policies.clone();
        fabric.facility = mv.facility.clone();
        fabric.internal_topology = mv.internal_topology.clone();
        fabric.device_geometry = mv.device_geometry.clone();
        fabric.device_rack_placements = mv.device_rack_placements.clone();
        fabric.rack_equipment = mv.rack_equipment.clone();

        for c in &mv.connectors {
            let mapped_owner = mv
                .binary_cable_position_maps
                .iter()
                .find_map(|(owner, mapping)| {
                    (mapping.connector_a == c.id || mapping.connector_b == c.id)
                        .then(|| owner.clone())
                });
            fabric.add_connector(fabric_model::ConnectorDef {
                authored_cable_id: mapped_owner,
                id: c.id.clone(),
                connector_type: c.connector_type.clone(),
                bind_port: c.bind_port.clone(),
                parent: c.parent.clone(),
                parent_index: c.parent_index,
                position: c.position,
                mate_key: c.mate_key.clone(),
                bundle_name: c.bundle.clone(),
                label: c.label.clone(),
                label_positions: None,
                // Materialized display length stays on MvCable; reconstruction
                // must not relabel projected geometry as authored evidence.
                length_m: None,
                part: c.part.clone(),
                medium: c.medium,
            });
        }

        for r in &mv.racks {
            fabric.add_rack(fabric_model::RackDef {
                id: r.id.clone(),
                row: r.row.clone(),
                position: r.position,
                position_3d: r.position_3d,
                rack_type: r.rack_type.clone(),
                template: r.template.clone(),
                part: None,
                rotation_udeg: None,
                orientation: None,
                envelope_mm: None,
            });
        }

        for p in &mv.panels {
            fabric.add_panel(fabric_model::PatchPanelDef {
                front_ports: (p.port_indexing
                    == fabric_model::materialized::PanelPortIndexing::Ordered)
                    .then(|| p.ports_front.clone()),
                back_ports: (p.port_indexing
                    == fabric_model::materialized::PanelPortIndexing::Ordered)
                    .then(|| p.ports_back.clone()),
                geometry: p.geometry,
                row_layout: p.row_layout,
                id: p.id.clone(),
                rack_id: p.rack_id.clone(),
                positions: p.positions,
                connector_type: p.connector_type.clone(),
                panel_type: p.panel_type.clone(),
                label: p.label.clone(),
                position_3d: p.position_3d,
                height_u: p.height_u,
                tray: p.tray.as_ref().map(|at| fabric_model::TrayPosition {
                    tray: at.tray_id.clone(),
                    position: at.position,
                }),
                part: None,
                modules: Vec::new(),
                accessories: Vec::new(),
                template: None,
                wiring: p.wiring.clone(),
                front_connector: p.front_connector.clone(),
                back_connector: p.back_connector.clone(),
                back_positions: p.back_positions,
            });
        }

        // Reconstruct switches/computes from MV devices for graph building.
        for dev in &mv.devices {
            use fabric_viewer_core::device_role::{viewer_device_role, ViewerDeviceRole};
            match viewer_device_role(dev)? {
                ViewerDeviceRole::Switch | ViewerDeviceRole::Gpu | ViewerDeviceRole::NvSwitch => {
                    if matches!(
                        &dev.node_kind,
                        fabric_model::schema::NodeKind::Gpu
                            | fabric_model::schema::NodeKind::NvSwitch
                    ) {
                        fabric
                            .auxiliary_switch_kinds
                            .insert(dev.path.clone(), dev.node_kind.clone());
                    }
                    fabric.add_switch(fabric_model::SwitchDef {
                        name: dev.name.clone(),
                        path: dev.path.clone(),
                        tier: dev
                            .tier
                            .clone()
                            .expect("switch tier validated before reconstruction"),
                        num_ports: dev.num_ports,
                        ports: dev.ports.clone(),
                        position_3d: dev.position,
                        part: dev.part.clone(),
                        height_u: dev.height_u,
                        ..Default::default()
                    });
                }
                ViewerDeviceRole::Compute => {
                    fabric.add_compute(fabric_model::ComputeDef {
                        name: dev.name.clone(),
                        path: dev.path.clone(),
                        num_nics: dev.num_ports,
                        ports: dev.ports.clone(),
                        num_nvlink_ports: u32::try_from(dev.nvlink_ports.len())
                            .context("materialized NVLink port count overflows u32")?,
                        nvlink_ports: dev.nvlink_ports.clone(),
                        position_3d: dev.position,
                        part: dev.part.clone(),
                        height_u: dev.height_u,
                        ..Default::default()
                    });
                }
            }
        }

        // Retain the exact materialized rack/device ownership needed to bind
        // rendering metadata to the reconstructed diagnostic fabric.
        let mut traversal_order = 0u32;
        let mut hall_paths = std::collections::BTreeSet::new();
        for rack in &mv.racks {
            if let Some(hall_id) = &rack.hall_id {
                hall_paths.insert(hall_id.clone());
            }
        }
        for (sibling_order, hall_path) in hall_paths.into_iter().enumerate() {
            fabric
                .graph_hierarchy
                .push(fabric_model::GraphHierarchyNodeDef {
                    local_id: hall_path.clone(),
                    path: hall_path,
                    parent_path: None,
                    kind: fabric_model::schema::NodeKind::Hall,
                    logical_plane_ordinal: None,
                    sibling_order: u32::try_from(sibling_order)
                        .context("materialized hall hierarchy ordinal overflows u32")?,
                    traversal_order,
                });
            traversal_order = traversal_order
                .checked_add(1)
                .context("materialized hierarchy traversal ordinal overflows u32")?;
        }
        for (sibling_order, rack) in mv.racks.iter().enumerate() {
            fabric
                .graph_hierarchy
                .push(fabric_model::GraphHierarchyNodeDef {
                    local_id: rack.id.clone(),
                    path: rack.id.clone(),
                    parent_path: rack.hall_id.clone(),
                    kind: fabric_model::schema::NodeKind::Rack,
                    logical_plane_ordinal: None,
                    sibling_order: u32::try_from(sibling_order)
                        .context("materialized rack hierarchy ordinal overflows u32")?,
                    traversal_order,
                });
            traversal_order = traversal_order
                .checked_add(1)
                .context("materialized hierarchy traversal ordinal overflows u32")?;
        }
        for (sibling_order, device) in mv.devices.iter().enumerate() {
            fabric
                .graph_hierarchy
                .push(fabric_model::GraphHierarchyNodeDef {
                    local_id: device.path.clone(),
                    path: device.path.clone(),
                    parent_path: device.rack_id.clone(),
                    kind: device.node_kind.clone(),
                    logical_plane_ordinal: None,
                    sibling_order: u32::try_from(sibling_order)
                        .context("materialized device hierarchy ordinal overflows u32")?,
                    traversal_order,
                });
            traversal_order = traversal_order
                .checked_add(1)
                .context("materialized hierarchy traversal ordinal overflows u32")?;
        }

        for (ordinal, item) in mv.rack_equipment.iter().enumerate() {
            fabric
                .graph_hierarchy
                .push(fabric_model::GraphHierarchyNodeDef {
                    local_id: item.path.clone(),
                    path: item.path.clone(),
                    parent_path: Some(item.rack_path.clone()),
                    // A module tray is a tray in the hierarchy; every other item is passive
                    // equipment.
                    kind: if item.role == fabric_model::RackEquipmentRole::ModuleTray {
                        fabric_model::schema::NodeKind::Tray
                    } else {
                        fabric_model::schema::NodeKind::RackEquipment
                    },
                    logical_plane_ordinal: None,
                    sibling_order: u32::try_from(mv.devices.len() + ordinal)
                        .context("passive equipment sibling ordinal overflows u32")?,
                    traversal_order,
                });
            traversal_order = traversal_order
                .checked_add(1)
                .context("passive equipment traversal ordinal overflows u32")?;
        }

        if let Some(topology) = &fabric.internal_topology {
            // Internal topology carries exact typed ancestry, including chip owners.
            // Keep it instead of the fallback hierarchy assembled from flat MV rows.
            fabric.graph_hierarchy = topology.hierarchy.clone();
            let projection = fabric.nvlink_projection().map_err(anyhow::Error::msg)?;
            let devices: HashSet<_> = mv
                .devices
                .iter()
                .map(|d| d.path.as_str())
                .chain(projection.ports.values().map(|owner| owner.path.as_str()))
                .collect();
            let racks: HashSet<_> = mv.racks.iter().map(|rack| rack.id.as_str()).collect();
            let panels: HashSet<_> = mv.panels.iter().map(|panel| panel.id.as_str()).collect();
            use fabric_model::schema::NodeKind;
            for node in &fabric.graph_hierarchy {
                let known = match node.kind {
                    NodeKind::Rack => racks.contains(node.path.as_str()),
                    NodeKind::Compute | NodeKind::Switch | NodeKind::Gpu | NodeKind::NvSwitch => {
                        devices.contains(node.path.as_str())
                    }
                    NodeKind::PatchPanel => panels.contains(node.path.as_str()),
                    NodeKind::RackEquipment => mv.rack_equipment.iter().any(|e| {
                        e.path == node.path && e.role != fabric_model::RackEquipmentRole::ModuleTray
                    }),
                    _ => true,
                };
                anyhow::ensure!(
                    known,
                    "materialized hierarchy contains foreign physical owner '{}'",
                    node.path
                );
            }
            let hierarchy = fabric_model::GraphHierarchyIndex::build(&fabric.graph_hierarchy)
                .map_err(anyhow::Error::msg)?;
            for rack in &mv.racks {
                anyhow::ensure!(
                    hierarchy.node(&rack.id).map_err(anyhow::Error::msg)?.kind == NodeKind::Rack,
                    "materialized rack has a different hierarchy role"
                );
                if let Some(row) = &rack.row {
                    anyhow::ensure!(
                        hierarchy
                            .ancestor(&rack.id, NodeKind::Row)
                            .map_err(anyhow::Error::msg)?
                            .is_some_and(|node| &node.path == row),
                        "materialized rack row differs from typed ancestry"
                    );
                }
            }
        }

        fabric_model::rack_equipment::validate(&fabric).map_err(anyhow::Error::msg)?;

        fabric.transceivers = mv
            .transceivers
            .iter()
            .map(|t| fabric_model::TransceiverDef {
                id: t.id.clone(),
                catalog_ref: t.catalog_ref.clone(),
                form_factor: t.form_factor.clone(),
                capacity_bps: t.capacity_bps,
                bind_port: t.bind_port.clone(),
                connector_ids: t.connectors.clone(),
                connector_types: t.connector_types.clone(),
                connector_lane_ports: t.connector_lane_ports.clone(),
                device_path: t.device_path.clone(),
                port_index: t.port_index,
                port_label: t.port_label.clone(),
                part: t.part.clone(),
            })
            .collect();

        let materialized = Arc::new(mv);
        let diagnostic_rendering =
            fabric_engine::physical_routes::diagnose_materialized_rendering_context(
                fabric,
                Arc::clone(&materialized),
            )
            .context("invalid physical route model reconstructed from materialized view")?;
        let diagnostic_rendering = Arc::new(diagnostic_rendering);
        let fabric = diagnostic_rendering.fabric_arc_for_diagnostic_rendering();

        let layout = compute_layout(&materialized);
        packed::validate_packed_base_layout(&layout)
            .context("invalid packed layout identity, ownership, or coordinates")?;
        packed::validate_packed_layout_correspondence(&materialized, &layout)
            .context("invalid source ownership or layout correspondence")?;
        let cached_layout = Arc::new(layout);
        let cached_layout_json = Bytes::from(safe_serialize(&*cached_layout, "build_layout_json")?);

        let connections = fabric.connections.clone();

        Ok(AppState {
            navigation_session: new_navigation_session(),
            lazy_graph: LazyGraph::new(Arc::clone(&fabric), connections, None),
            fabric,
            materialized,
            drift: None,
            lazy_fabric_json: Arc::new(OnceLock::new()),
            lazy_base_json: Arc::new(OnceLock::new()),
            lazy_cables_json: Arc::new(OnceLock::new()),
            cached_layout_json,
            cached_layout,
            lazy_rack_connector_index: Arc::new(OnceLock::new()),
            lazy_connector_by_id: Arc::new(OnceLock::new()),
            lazy_packed_base: Arc::new(OnceLock::new()),
            lazy_packed_cables_bin: Arc::new(OnceLock::new()),
            lazy_hall_buckets: Arc::new(OnceLock::new()),
            lazy_connector_cols: Arc::new(OnceLock::new()),
            diagnostic_rendering,
            lazy_logical_trace_cache: Arc::new(OnceLock::new()),
            #[cfg(test)]
            test_build_hooks: Default::default(),
            lazy_logical_topology: Arc::new(OnceLock::new()),
            lazy_mv_cable_to_graph: Arc::new(OnceLock::new()),
            simulation_connection_model: SimulationConnectionModel::Unavailable {
                reason: "materialized input does not contain authoritative logical connections or an exact segment map"
                    .to_string(),
            },
        })
    }

    /// Build state from an already-expanded FabricDef.
    /// Cable simulation remains unavailable until the producing layer supplies
    /// the exact reachability contract through
    /// [`Self::from_fabric_with_reachability_scope`].
    pub fn from_fabric(fabric: FabricDef) -> Result<Self> {
        Self::from_fabric_with_optional_scope(fabric, None, None)
    }

    /// Build state from an expanded FabricDef and its authoritative persisted
    /// reachability contract.
    pub fn from_fabric_with_reachability_scope(
        fabric: FabricDef,
        reachability_scope: fabric_graph::ReachabilityScopeContract,
    ) -> Result<Self> {
        Self::from_fabric_with_optional_scope(fabric, Some(reachability_scope), None)
    }

    /// Like [`Self::from_fabric_with_reachability_scope`], serving cable cuts
    /// from `persisted` when it was admitted from exactly this fabric's
    /// connection cable sets and scope, instead of lowering a new graph.
    pub fn from_fabric_with_persisted_graph(
        fabric: FabricDef,
        reachability_scope: fabric_graph::ReachabilityScopeContract,
        persisted: PersistedGraph,
    ) -> Result<Self> {
        Self::from_fabric_with_optional_scope(fabric, Some(reachability_scope), Some(persisted))
    }

    fn from_fabric_with_optional_scope(
        fabric: FabricDef,
        reachability_scope: Option<fabric_graph::ReachabilityScopeContract>,
        persisted: Option<PersistedGraph>,
    ) -> Result<Self> {
        let t0 = Instant::now();
        let viewer_opts = MaterializeDefaults {
            skip_strands: true,
            skip_bom: true,
            ..MaterializeDefaults::default()
        };
        let materialized =
            materialize(&fabric, viewer_opts).map_err(|e| anyhow::anyhow!("{}", e))?;
        validate_materialized_port_banks(&materialized)
            .context("invalid port bank in expanded fabric")?;
        tracing::info!(
            "[from_fabric] materialize: {:.2?} | {} racks, {} devices, {} cables, {} connectors",
            t0.elapsed(),
            materialized.racks.len(),
            materialized.devices.len(),
            materialized.cables.len(),
            materialized.connectors.len()
        );

        let t2 = Instant::now();
        let layout = compute_layout_from_source(&materialized, &fabric);
        packed::validate_packed_base_layout(&layout)
            .context("invalid packed layout identity, ownership, or coordinates")?;
        packed::validate_packed_layout_correspondence(&materialized, &layout)
            .context("invalid source ownership or layout correspondence")?;
        let cached_layout = Arc::new(layout);
        let cached_layout_json = Bytes::from(safe_serialize(&*cached_layout, "build_layout_json")?);
        tracing::info!(
            "[from_fabric] layout JSON: {:.2?} ({:.1} MB)",
            t2.elapsed(),
            cached_layout_json.len() as f64 / 1_048_576.0
        );

        let materialized = Arc::new(materialized);
        let diagnostic_rendering = build_diagnostic_rendering_context(
            fabric,
            Arc::clone(&materialized),
            viewer_opts,
            "in expanded fabric",
        )
        .context("could not persist exact logical-to-physical cable membership")?;
        let fabric = diagnostic_rendering.fabric_arc_for_diagnostic_rendering();
        let connections = fabric.connections.clone();

        let simulation_connection_model = if reachability_scope.is_some() {
            SimulationConnectionModel::Exact
        } else {
            SimulationConnectionModel::Unavailable {
                reason: "expanded fabric has exact logical connections but no authoritative persisted reachability scope"
                    .to_string(),
            }
        };

        Ok(AppState {
            navigation_session: new_navigation_session(),
            lazy_graph: LazyGraph::seeded(
                Arc::clone(&fabric),
                connections,
                reachability_scope,
                persisted,
            ),
            fabric,
            materialized,
            drift: None,
            lazy_fabric_json: Arc::new(OnceLock::new()),
            lazy_base_json: Arc::new(OnceLock::new()),
            lazy_cables_json: Arc::new(OnceLock::new()),
            cached_layout_json,
            cached_layout,
            lazy_rack_connector_index: Arc::new(OnceLock::new()),
            lazy_connector_by_id: Arc::new(OnceLock::new()),
            lazy_packed_base: Arc::new(OnceLock::new()),
            lazy_packed_cables_bin: Arc::new(OnceLock::new()),
            lazy_hall_buckets: Arc::new(OnceLock::new()),
            lazy_connector_cols: Arc::new(OnceLock::new()),
            diagnostic_rendering,
            lazy_logical_trace_cache: Arc::new(OnceLock::new()),
            #[cfg(test)]
            test_build_hooks: Default::default(),
            lazy_logical_topology: Arc::new(OnceLock::new()),
            lazy_mv_cable_to_graph: Arc::new(OnceLock::new()),
            simulation_connection_model,
        })
    }

    /// Hold the next logical trace build open until `hook` returns.
    #[cfg(test)]
    pub(crate) fn set_logical_trace_build_hook(&self, hook: BuildHook) {
        *self.test_build_hooks.logical_trace.lock().unwrap() = Some(hook);
    }

    /// Hold the next graph build open until `hook` returns.
    #[cfg(test)]
    pub(crate) fn set_graph_build_hook(&self, hook: BuildHook) {
        *self.lazy_graph.build_hook.lock().unwrap() = Some(hook);
    }

    /// Access the graph, building it lazily if needed.
    /// Call this from analysis/simulation endpoints only.
    pub fn graph(&self) -> Result<Arc<FabricGraph>> {
        self.lazy_graph.get()
    }

    /// Return the graph if it has already been built, without triggering a build.
    /// Use this for non-critical queries (e.g., summary stats) to avoid blocking.
    pub fn try_graph(&self) -> Result<Option<Arc<FabricGraph>>> {
        self.lazy_graph.try_get()
    }
}

/// Build graph from FabricDef.
fn build_graph(
    fabric: &FabricDef,
    reachability_scope: fabric_graph::ReachabilityScopeContract,
    dir: &Path,
) -> Result<FabricGraph> {
    let cardinality =
        fabric_engine::graph_lowering_cardinality(fabric).map_err(|e| anyhow::anyhow!("{}", e))?;
    tracing::info!(
        "Lazily building graph ({} exact vertices, {} exact edges, {} connections)...",
        cardinality.num_vertices,
        cardinality.num_edges,
        fabric.connections.len()
    );
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };

    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(dir, metadata, cardinality.num_cables)
            .map_err(|e| anyhow::anyhow!("{}", e))?;

    fabric_engine::lower_fabric_to_graph(fabric, reachability_scope, &mut builder)
        .map_err(|e| anyhow::anyhow!("{}", e))?;
    builder.finish().map_err(|e| anyhow::anyhow!("{}", e))?;

    FabricGraph::open(dir).map_err(|e| anyhow::anyhow!("{}", e))
}

/// Map each diff to the cable IDs it affects in the materialized view.
fn build_diff_cable_map(diffs: &[Diff], mv: &MaterializedView) -> Vec<Vec<String>> {
    // port path → connector IDs (rendered to display strings for the
    // downstream join key, which is shared with reconcile diff records).
    let mut port_to_connectors: HashMap<String, Vec<String>> = HashMap::new();
    for c in &mv.connectors {
        if let Some(ref bp) = c.bind_port {
            port_to_connectors
                .entry(bp.clone())
                .or_default()
                .push(c.id.to_string());
        }
    }

    // connector ID → cable IDs
    let mut connector_to_cables: HashMap<String, Vec<String>> = HashMap::new();
    for cable in &mv.cables {
        connector_to_cables
            .entry(cable.connector_a.to_string())
            .or_default()
            .push(cable.id.clone());
        connector_to_cables
            .entry(cable.connector_b.to_string())
            .or_default()
            .push(cable.id.clone());
    }

    diffs
        .iter()
        .map(|diff| {
            let (src, dst) = match diff {
                Diff::Missing {
                    desired_src,
                    desired_dst,
                    ..
                } => (desired_src.as_str(), desired_dst.as_str()),
                Diff::Unexpected {
                    observed_src,
                    observed_dst,
                    ..
                } => (observed_src.as_str(), observed_dst.as_str()),
                Diff::Conflict {
                    desired_src,
                    desired_dst,
                    ..
                } => (desired_src.as_str(), desired_dst.as_str()),
                Diff::Stale {
                    observed_src,
                    observed_dst,
                    ..
                } => (observed_src.as_str(), observed_dst.as_str()),
            };

            let mut cable_ids = Vec::new();
            // Observed paths use "device:port" format; design uses "device/port".
            // Try both separators.
            for path in [src, dst] {
                let normalized = path.replace(':', "/");
                for variant in [path, normalized.as_str()] {
                    if let Some(conn_ids) = port_to_connectors.get(variant) {
                        for conn_id in conn_ids {
                            if let Some(cables) = connector_to_cables.get(conn_id) {
                                cable_ids.extend(cables.iter().cloned());
                            }
                        }
                    }
                }
            }
            cable_ids.sort();
            cable_ids.dedup();
            cable_ids
        })
        .collect()
}

#[cfg(test)]
mod invariant_tests {
    use super::*;

    fn build_fabric(entry: &Path) -> FabricDef {
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            entry,
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let (_seal, db) =
            fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap()
    }

    #[test]
    fn nvl72_live_inventory_keeps_central_nvlink_trays() {
        use fabric_model::schema::NodeKind;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fabric = build_fabric(&root.join("examples/designs/gb200-aria-800g/design.v"));
        let state = AppState::from_fabric(fabric).unwrap();
        let layout = compute_layout(state.materialized());
        let switches: Vec<_> = layout
            .devices
            .iter()
            .filter(|d| d.node_kind == NodeKind::NvSwitch)
            .collect();
        assert_eq!(
            switches.len(),
            8 * 9,
            "physical NVLink trays must be visible"
        );
        for rack in &layout.racks {
            let bank: Vec<_> = switches
                .iter()
                .filter(|d| d.rack_id.as_deref() == Some(&rack.id))
                .collect();
            if bank.is_empty() {
                continue;
            }
            let low = bank.iter().map(|d| d.y).fold(f64::INFINITY, f64::min);
            let high = bank.iter().map(|d| d.y).fold(f64::NEG_INFINITY, f64::max);
            let compute: Vec<_> = layout
                .devices
                .iter()
                .filter(|d| {
                    d.node_kind == NodeKind::Compute && d.rack_id.as_deref() == Some(&rack.id)
                })
                .collect();
            assert_eq!(compute.iter().filter(|d| d.y < low).count(), 8);
            assert_eq!(compute.iter().filter(|d| d.y > high).count(), 10);
        }
        for json in [
            state.fabric_base_json().unwrap(),
            state.fabric_json().unwrap(),
        ] {
            let value: serde_json::Value = serde_json::from_slice(json).unwrap();
            assert_eq!(
                value["devices"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|d| d["node_kind"] == "nv_switch")
                    .count(),
                72
            );
        }
        state
            .packed_base_json()
            .expect("packed layout agrees with visible tray inventory");
        let cables: serde_json::Value =
            serde_json::from_slice(state.fabric_cables_json().unwrap()).unwrap();
        assert!(cables["cables"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["medium"] != "copper_nvlink"));
        assert!(layout.devices.iter().all(|d| d.node_kind != NodeKind::Gpu));
    }

    #[test]
    fn native_rack_unit_placements_survive_materialized_only_reload() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fabric = build_fabric(&root.join("examples/designs/rack-to-chip/design.v"));
        let placements = fabric.device_rack_placements.clone();
        assert!(
            !placements.is_empty(),
            "fixture must exercise real RT_RACK_U constraints"
        );
        let view =
            fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
        assert!(view.devices.iter().all(|d| d.position.is_none()));
        let before = serde_json::to_value(&view).unwrap();
        let state = AppState::from_materialized_view(view).unwrap();
        assert_eq!(state.fabric().device_rack_placements, placements);
        assert_eq!(state.materialized().device_rack_placements, placements);
        assert_eq!(serde_json::to_value(state.materialized()).unwrap(), before);
        assert!(state
            .layout()
            .devices
            .iter()
            .all(|d| d.position_kind == fabric_viewer_core::layout::PositionKind::Diagram));
        state
            .packed_base_json()
            .expect("packed correspondence must retain exact rack-relative layout");
    }

    #[test]
    fn canonical_nvl_partial_facts_survive_materialized_only_reload() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fabric = build_fabric(&root.join("examples/designs/nvl72-one-rack/design.v"));
        let view =
            fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
        assert_eq!(view.panels.len(), 8);
        assert!(view.panels.iter().all(|panel| panel.row_layout
            == Some(fabric_model::PanelRowLayout {
                positions_per_row: 128,
                row_height_u: 1,
            })
            && panel.geometry.is_none()));
        assert_eq!(
            view.devices
                .iter()
                .filter(|device| device.part.is_some())
                .count(),
            56
        );
        assert_eq!(
            view.devices
                .iter()
                .filter(|device| device.node_kind == fabric_model::schema::NodeKind::NvSwitch)
                .count(),
            9
        );
        let encoded = serde_json::to_vec(&view).unwrap();
        drop(fabric);
        // Only serialized language-independent materialization enters this loader.
        let reloaded: MaterializedView = serde_json::from_slice(&encoded).unwrap();
        let state = AppState::from_materialized_view(reloaded).unwrap();
        assert_eq!(
            state.fabric().graph_hierarchy,
            view.internal_topology.as_ref().unwrap().hierarchy
        );
        assert_eq!(
            serde_json::to_value(state.materialized()).unwrap(),
            serde_json::to_value(&view).unwrap()
        );
        assert!(state.fabric().panels.iter().all(|panel| panel.row_layout
            == view
                .panels
                .iter()
                .find(|p| p.id == panel.id)
                .unwrap()
                .row_layout));
        assert_eq!(
            state
                .fabric()
                .switches
                .iter()
                .filter(|device| device.part.is_some())
                .count(),
            56
        );
        assert_eq!(
            state
                .layout()
                .devices
                .iter()
                .filter(|device| device.node_kind == fabric_model::schema::NodeKind::NvSwitch)
                .count(),
            9
        );
        state
            .packed_base_json()
            .expect("canonical native reload retains display correspondence");
    }

    #[test]
    fn native_sparse_logical_indices_reload_as_bank_ordinals() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = root.join("examples/designs/nvl72-one-rack");
        let dir = tempfile::tempdir().unwrap();
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
        for field in ["sources", "specifications", "constraints"] {
            for input in manifest[field].as_array_mut().unwrap() {
                let origin = source.join(input.as_str().unwrap());
                let name = origin.file_name().unwrap();
                std::fs::copy(&origin, dir.path().join(name)).unwrap();
                *input = serde_json::json!(name.to_str().unwrap());
            }
        }
        let specs_path = dir.path().join("specifications.json");
        let mut specs: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&specs_path).unwrap()).unwrap();
        for component in specs["components"].as_array_mut().unwrap() {
            if component["kind"] == "computer" {
                for terminal in component["terminals"].as_array_mut().unwrap() {
                    terminal["logical_index"] =
                        serde_json::json!(terminal["logical_index"].as_u64().unwrap() * 2 + 4);
                }
            }
        }
        std::fs::write(specs_path, serde_json::to_vec(&specs).unwrap()).unwrap();
        std::fs::write(
            dir.path().join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let fabric = build_fabric(&dir.path().join("design.v"));
        let view =
            fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
        let compute = view
            .devices
            .iter()
            .position(|device| !device.nvlink_ports.is_empty())
            .unwrap();
        // RT-ARCH-138: sparse configured logical indices order each bank, but
        // persisted PortDef indices are 0-based ordinals within their bank.
        for bank in [
            &view.devices[compute].ports,
            &view.devices[compute].nvlink_ports,
        ] {
            assert!(!bank.is_empty());
            for (ordinal, port) in bank.iter().enumerate() {
                assert_eq!(port.index as usize, ordinal, "{}", port.path);
            }
        }
        let state = AppState::from_materialized_view(view.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&state.fabric().internal_topology).unwrap(),
            serde_json::to_value(&view.internal_topology).unwrap()
        );
        assert_eq!(
            serde_json::to_value(state.materialized()).unwrap(),
            serde_json::to_value(&view).unwrap()
        );
        state.packed_base_json().unwrap();
        for mutation in [
            "duplicate_nvlink",
            "offset_nvlink_bank",
            "sparse_interface",
            "duplicate_path",
            "unknown_endpoint",
            "missing_port",
        ] {
            let mut invalid = view.clone();
            let device = &mut invalid.devices[compute];
            match mutation {
                "duplicate_nvlink" => device.nvlink_ports[1].index = device.nvlink_ports[0].index,
                "offset_nvlink_bank" => {
                    device.nvlink_ports[0].index = device.ports.len() as u32;
                }
                "sparse_interface" => device.ports[0].index = 4,
                "duplicate_path" => device.nvlink_ports[0].path = device.ports[0].path.clone(),
                "unknown_endpoint" => device.nvlink_ports[0].path.push_str("_unknown"),
                "missing_port" => {
                    device.ports.pop();
                }
                _ => unreachable!(),
            }
            assert!(
                AppState::from_materialized_view(invalid).is_err(),
                "{mutation} must reject"
            );
        }
        for mutation in ["missing", "foreign", "wrong_kind", "wrong_parent"] {
            let mut invalid = view.clone();
            let nodes = &mut invalid.internal_topology.as_mut().unwrap().hierarchy;
            let owner = view.devices[compute].path.as_str();
            match mutation {
                "missing" => nodes.retain(|node| node.path != owner),
                "foreign" => nodes.push(fabric_model::GraphHierarchyNodeDef {
                    local_id: "foreign".into(),
                    path: "foreign".into(),
                    parent_path: None,
                    kind: fabric_model::schema::NodeKind::Compute,
                    logical_plane_ordinal: None,
                    sibling_order: 1,
                    traversal_order: nodes.len().try_into().unwrap(),
                }),
                "wrong_kind" => {
                    nodes
                        .iter_mut()
                        .find(|node| node.path == owner)
                        .unwrap()
                        .kind = fabric_model::schema::NodeKind::Switch
                }
                "wrong_parent" => {
                    nodes
                        .iter_mut()
                        .find(|node| node.path == owner)
                        .unwrap()
                        .parent_path = Some(
                        view.racks
                            .iter()
                            .find(|rack| Some(&rack.id) != view.devices[compute].rack_id.as_ref())
                            .unwrap()
                            .id
                            .clone(),
                    )
                }
                _ => unreachable!(),
            }
            assert!(
                AppState::from_materialized_view(invalid).is_err(),
                "hierarchy {mutation} must reject"
            );
        }
        let mut invalid_forwarding = view.clone();
        invalid_forwarding
            .internal_topology
            .as_mut()
            .unwrap()
            .device_forwarding
            .push(fabric_model::internal_topology::DeviceLogicalForwarding {
                owner_path: view.devices[compute].path.clone(),
                forwarding: fabric_model::internal_topology::PortForwarding::AllPorts,
                port_modes: Default::default(),
            });
        assert!(AppState::from_materialized_view(invalid_forwarding).is_err());
        let mut overflow = serde_json::to_value(&view).unwrap();
        overflow["devices"][compute]["nvlink_ports"][0]["index"] =
            serde_json::json!(u64::from(u32::MAX) + 1);
        assert!(serde_json::from_value::<MaterializedView>(overflow).is_err());
    }

    #[test]
    fn native_numa_unknown_dimensions_stay_unplaced_in_viewer() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for project in ["numa", "numa-interleaved"] {
            let fabric = build_fabric(&root.join(format!("examples/designs/{project}/design.v")));
            let state = AppState::from_fabric(fabric).unwrap();
            assert_eq!(state.fabric().computes[0].height_u, None);
            assert!(state.fabric().device_geometry.is_empty());
            assert!(state.fabric().device_rack_placements.is_empty());
            let layout = state.layout();
            assert!(layout.racks.is_empty());
            assert!(layout.devices.is_empty());
            assert_eq!(layout.unplaced_devices.len(), 1);
            assert_eq!(layout.unplaced_devices[0].path, "host");
            assert!(state.materialized().devices[0].position.is_none());
            let packed: serde_json::Value =
                serde_json::from_slice(state.packed_base_json().unwrap()).unwrap();
            assert_eq!(packed["unplaced_devices"].as_array().unwrap().len(), 1);
            assert!(packed["devices"].as_array().unwrap().is_empty());
            let reloaded = AppState::from_materialized_view(state.materialized().clone()).unwrap();
            assert_eq!(reloaded.fabric().computes[0].height_u, None);
            assert!(reloaded.layout().devices.is_empty());
            assert_eq!(reloaded.layout().unplaced_devices.len(), 1);
        }
    }

    #[test]
    fn drift_cable_map_rejects_short_or_long_cardinality() {
        assert!(validate_diff_cable_map_cardinality(2, 1).is_err());
        assert!(validate_diff_cable_map_cardinality(1, 2).is_err());
        validate_diff_cable_map_cardinality(2, 2).expect("equal cardinality is exact");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_leaf_spine() -> (FabricDef, fabric_graph::ReachabilityScopeContract) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &root.join("examples/designs/minimal-leaf-spine/design.v"),
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let (_seal, db) =
            fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let fabric = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
        (fabric, scope)
    }

    fn holds_temporary_directory(state: &AppState) -> bool {
        matches!(state.lazy_graph.inner.get(), Some(Ok((_, Some(_)))))
    }

    #[test]
    fn seeded_graph_is_kept_only_when_it_matches_the_session_fabric() {
        let (fabric, scope) = minimal_leaf_spine();
        // The graph a build would persist, lowered from this session's fabric
        // after the rendering-context rewrite of segment cable IDs.
        let reference =
            AppState::from_fabric_with_reachability_scope(fabric.clone(), scope.clone()).unwrap();
        let graph = reference.graph().unwrap();
        let admitted = reference.fabric.connections.clone();
        let seed =
            |connections: Vec<fabric_model::ConnectionDef>,
             reachability_scope: fabric_graph::ReachabilityScopeContract| {
                PersistedGraph {
                    graph: Arc::clone(&graph),
                    connections,
                    reachability_scope,
                }
            };

        let kept = AppState::from_fabric_with_persisted_graph(
            fabric.clone(),
            scope.clone(),
            seed(admitted.clone(), scope.clone()),
        )
        .unwrap();
        assert!(Arc::ptr_eq(&kept.graph().unwrap(), &graph));
        assert!(!holds_temporary_directory(&kept));

        let mut moved = admitted.clone();
        moved[0]
            .segment_cable_ids
            .push("not-this-sessions-cable".to_string());
        let other_scope = match &scope {
            fabric_graph::ReachabilityScopeContract::Global => {
                fabric_graph::ReachabilityScopeContract::Domains(Vec::new())
            }
            fabric_graph::ReachabilityScopeContract::Domains(_) => {
                fabric_graph::ReachabilityScopeContract::Global
            }
        };
        for stale in [seed(moved, scope.clone()), seed(admitted, other_scope)] {
            let state =
                AppState::from_fabric_with_persisted_graph(fabric.clone(), scope.clone(), stale)
                    .unwrap();
            assert!(state.try_graph().unwrap().is_none());
            let lowered = state.graph().unwrap();
            assert!(!Arc::ptr_eq(&lowered, &graph));
            assert!(holds_temporary_directory(&state));
        }
    }
}
