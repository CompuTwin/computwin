//! Axum endpoints for simulation control and data access.
//!
//! All routes are behind the `viewer` feature flag. The API is versioned by
//! path: every route lives under `/api/sim/v1` (RT-ARCH-756).
//!
//! State machine. `POST start` replaces any simulation with a new one in
//! state `running`. `POST pause` moves `running` to `paused`, and `POST
//! resume` moves `paused` back to `running`. `POST step` advances a `running`
//! or `paused` simulation by `ticks` and leaves its state unchanged, so a
//! paused simulation can be single-stepped. `POST stop`, or a step that
//! reaches `duration_ticks`, moves it to `stopped`, which is final: step,
//! pause and resume then answer 409 until a new start. Pausing a paused
//! simulation or resuming a running one is also 409. `GET status` reports
//! `state` (`inactive`, `running`, `paused` or `stopped`) and `running`
//! (true only in `running`). Nothing advances a simulation except step; the
//! running/paused distinction tells a stepping client whether to keep going.
//!
//! Status codes: 400 for request and scenario errors (including every JSON or
//! query extractor rejection, unknown fields and a step past `duration_ticks`),
//! 404 for an unknown vertex, 409 when no simulation is active or the request
//! does not apply to its state, and 500 for engine or graph build failures.
//! Every error body is JSON `{"error": "..."}`.

#[cfg(feature = "viewer")]
mod handlers {
    use std::sync::Arc;

    use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
    use axum::extract::{Path, Query, State};
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Json, Response};
    use axum::routing::{get, post};
    use axum::Router;
    use serde::{Deserialize, Serialize};
    use tokio::sync::RwLock;

    use fabric_graph::FabricGraph;

    use crate::engine::{RoutingMode, SimEngine};
    use crate::machines::{UnifiedSm, UnifiedStats};
    use crate::scenarios::IncastScenario;
    use crate::stats::{
        aggregate_topology_by_placement, aggregate_topology_by_tier, AggregationError,
        HeatmapBuilder, PacketDomain, Routing, StatFields, TickWindow,
    };
    use crate::topology::PacketTopology;

    /// Path prefix of the current simulation API.
    pub const SIM_API_PREFIX: &str = "/api/sim/v1";

    /// Most ticks one step request may run.
    pub const MAX_STEP_TICKS: u64 = 1000;

    #[derive(Clone, Serialize)]
    pub struct PortStatsSummary {
        pub vertex_idx: u32,
        pub path: String,
        pub packets_generated: u64,
        pub packets_forwarded: u64,
        pub packets_delivered: u64,
        pub packets_dropped: u64,
        pub packets_blackholed: u64,
        pub max_queue_depth: u32,
    }

    /// Lifecycle state of an active simulation (see the module docs).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
    #[serde(rename_all = "snake_case")]
    pub enum RunState {
        Running,
        Paused,
        /// After stop or once `duration_ticks` is reached; final.
        Stopped,
    }

    /// Shared simulation handle.
    pub struct SimHandle {
        pub engine: SimEngine<UnifiedSm, dyn PacketTopology>,
        pub state: RunState,
        pub target_vertex: Option<u32>,
        /// Senders actually configured (all in the target's reachability domain).
        pub senders: usize,
        /// Total ticks the run may execute, or `None` for no bound.
        pub duration_ticks: Option<u64>,
    }

    /// Simulation state accessible from route handlers.
    pub type SimState = Arc<RwLock<Option<SimHandle>>>;

    type GraphLoader = Arc<dyn Fn() -> Result<Arc<dyn PacketTopology>, String> + Send + Sync>;

    /// An API error rendered as a JSON `{"error": ...}` body.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ApiError {
        BadRequest(String),
        NotFound(String),
        Conflict(String),
        Internal(String),
    }

    impl ApiError {
        fn status(&self) -> StatusCode {
            match self {
                ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
                ApiError::NotFound(_) => StatusCode::NOT_FOUND,
                ApiError::Conflict(_) => StatusCode::CONFLICT,
                ApiError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
            }
        }

        fn message(&self) -> &str {
            match self {
                ApiError::BadRequest(m)
                | ApiError::NotFound(m)
                | ApiError::Conflict(m)
                | ApiError::Internal(m) => m,
            }
        }

        fn no_simulation() -> Self {
            ApiError::Conflict(format!(
                "no simulation is active; POST {SIM_API_PREFIX}/start first"
            ))
        }
    }

    impl IntoResponse for ApiError {
        fn into_response(self) -> Response {
            if matches!(self, ApiError::Internal(_)) {
                tracing::error!(error = self.message(), "simulation API failure");
            }
            (
                self.status(),
                Json(serde_json::json!({ "error": self.message() })),
            )
                .into_response()
        }
    }

    impl From<JsonRejection> for ApiError {
        fn from(rejection: JsonRejection) -> Self {
            ApiError::BadRequest(rejection.body_text())
        }
    }

    impl From<QueryRejection> for ApiError {
        fn from(rejection: QueryRejection) -> Self {
            ApiError::BadRequest(rejection.body_text())
        }
    }

    impl From<PathRejection> for ApiError {
        fn from(rejection: PathRejection) -> Self {
            ApiError::BadRequest(rejection.body_text())
        }
    }

    type ApiResult<T> = Result<Json<T>, ApiError>;

    #[derive(Clone)]
    struct SimulationRouterState {
        simulation: SimState,
        graph: GraphLoader,
    }

    impl SimulationRouterState {
        fn load_graph(&self) -> Result<Arc<dyn PacketTopology>, ApiError> {
            (self.graph)().map_err(ApiError::Internal)
        }
    }

    /// Create a new SimState.
    pub fn new_sim_state() -> SimState {
        Arc::new(RwLock::new(None))
    }

    // ─── Request/Response Types ─────────────────────────────────

    /// The scenarios the simulation API can start.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum ScenarioKind {
        #[default]
        Incast,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct StartRequest {
        pub scenario: Option<ScenarioKind>,
        /// Defaults to `fat-tree`.
        pub routing: Option<Routing>,
        pub num_senders: Option<usize>,
        pub target_vertex: Option<u32>,
        pub packet_size: Option<u16>,
        pub send_interval: Option<u16>,
        /// Total ticks the run may execute; absent means no bound.
        pub duration_ticks: Option<u64>,
    }

    #[derive(Serialize)]
    pub struct StatusResponse {
        pub active: bool,
        /// `inactive`, `running`, `paused` or `stopped`.
        pub state: &'static str,
        /// True only in state `running`.
        pub running: bool,
        pub tick: u64,
        pub num_vertices: usize,
        pub target_vertex: Option<u32>,
        /// Senders actually configured; may be fewer than requested.
        pub senders: usize,
        pub routing: Option<Routing>,
        pub duration_ticks: Option<u64>,
    }

    impl StatusResponse {
        fn inactive() -> Self {
            Self {
                active: false,
                state: "inactive",
                running: false,
                tick: 0,
                num_vertices: 0,
                target_vertex: None,
                senders: 0,
                routing: None,
                duration_ticks: None,
            }
        }

        fn of(handle: &SimHandle) -> Self {
            Self {
                active: true,
                state: match handle.state {
                    RunState::Running => "running",
                    RunState::Paused => "paused",
                    RunState::Stopped => "stopped",
                },
                running: handle.state == RunState::Running,
                tick: handle.engine.tick(),
                num_vertices: handle.engine.num_vertices(),
                target_vertex: handle.target_vertex,
                senders: handle.senders,
                routing: Some(handle.engine.routing_mode().into()),
                duration_ticks: handle.duration_ticks,
            }
        }
    }

    /// Per-vertex metric a heatmap normalizes.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum HeatmapMetric {
        #[default]
        MaxQueueDepth,
        PacketsForwarded,
        PacketsDelivered,
        PacketsDropped,
        PacketsBlackholed,
    }

    impl HeatmapMetric {
        fn value(self, stats: &UnifiedStats) -> f64 {
            match self {
                HeatmapMetric::MaxQueueDepth => stats.max_queue_depth() as f64,
                HeatmapMetric::PacketsForwarded => stats.packets_forwarded() as f64,
                HeatmapMetric::PacketsDelivered => stats.packets_delivered() as f64,
                HeatmapMetric::PacketsDropped => stats.packets_dropped() as f64,
                HeatmapMetric::PacketsBlackholed => stats.packets_blackholed() as f64,
            }
        }
    }

    #[derive(Serialize)]
    pub struct HeatmapEntry {
        pub vertex_idx: u32,
        pub path: String,
        pub value: f32,
    }

    #[derive(Serialize)]
    pub struct HeatmapResponse {
        pub tick: u64,
        pub metric: HeatmapMetric,
        pub entries: Vec<HeatmapEntry>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct HeatmapQuery {
        #[serde(default)]
        pub metric: HeatmapMetric,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct StepRequest {
        /// Ticks to run, `1..=MAX_STEP_TICKS`; defaults to 1.
        pub ticks: Option<u64>,
    }

    /// Grouping of an aggregate request.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum AggregateBy {
        #[default]
        Tier,
        /// Typed Rack, else the owning device (RT-ARCH-756).
        Placement,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct AggregateQuery {
        #[serde(default)]
        pub by: AggregateBy,
    }

    /// One aggregate group. Every entry states the statistics window and the
    /// reachability domain its counters cover.
    #[derive(Serialize)]
    pub struct AggregateEntry {
        pub window: TickWindow,
        pub domain: PacketDomain,
        pub group: String,
        pub vertex_count: usize,
        pub packets_generated: u64,
        pub packets_blocked: u64,
        pub packets_forwarded: u64,
        pub packets_delivered: u64,
        pub packets_dropped: u64,
        pub packets_blackholed: u64,
        pub max_queue_depth: u32,
    }

    #[derive(Serialize)]
    pub struct TimeseriesEntry {
        pub tick: u64,
        pub packets_forwarded: u64,
        pub packets_delivered: u64,
        pub packets_dropped: u64,
        pub packets_blackholed: u64,
        pub max_queue_depth: u32,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct TimeseriesQuery {
        pub vertex: u32,
    }

    // ─── Route Handlers ─────────────────────────────────────────

    fn positive<T: PartialEq + Default + std::fmt::Display>(
        name: &str,
        value: Option<T>,
        default: T,
    ) -> Result<T, ApiError> {
        match value {
            Some(v) if v == T::default() => Err(ApiError::BadRequest(format!(
                "{name} must be at least 1, got {v}"
            ))),
            Some(v) => Ok(v),
            None => Ok(default),
        }
    }

    /// Build and configure a simulation. Engine or graph failures are
    /// internal errors; scenario configuration failures are request errors.
    fn build_simulation(
        graph: Arc<dyn PacketTopology>,
        req: StartRequest,
    ) -> Result<SimHandle, ApiError> {
        let ScenarioKind::Incast = req.scenario.unwrap_or_default();
        let routing = match req.routing.unwrap_or(Routing::FatTree) {
            Routing::FatTree => RoutingMode::FatTree,
            Routing::ShortestPath => RoutingMode::ShortestPath,
        };
        let scenario = IncastScenario {
            num_senders: req.num_senders.unwrap_or(8),
            target_vertex: req.target_vertex,
            packet_size: req.packet_size.unwrap_or(1500),
            send_interval: req.send_interval.unwrap_or(1),
            duration_ticks: positive("duration_ticks", req.duration_ticks, u64::MAX)?,
            destination_receive: Default::default(),
        };
        let scenario_error = |error| ApiError::BadRequest(format!("incast scenario: {error}"));
        let engine_error = |error| ApiError::Internal(format!("simulation engine: {error}"));
        let (engine, incast) = if graph.checked_local_packet_queries() {
            let (incast, destination) = scenario.prepare(graph.as_ref()).map_err(scenario_error)?;
            let mut engine =
                SimEngine::for_selected_incast(graph, routing, &incast).map_err(engine_error)?;
            scenario.apply(&mut engine, &incast, destination);
            (engine, incast)
        } else {
            let mut engine =
                SimEngine::new(graph, UnifiedSm::new(), routing).map_err(engine_error)?;
            let incast = scenario.configure(&mut engine).map_err(scenario_error)?;
            (engine, incast)
        };
        Ok(SimHandle {
            engine,
            state: RunState::Running,
            target_vertex: Some(incast.target),
            senders: incast.senders.len(),
            duration_ticks: req.duration_ticks,
        })
    }

    async fn start_sim(
        State(state): State<SimulationRouterState>,
        req: Result<Json<StartRequest>, JsonRejection>,
    ) -> ApiResult<StatusResponse> {
        let Json(req) = req?;
        let loader = state.clone();
        let handle =
            tokio::task::spawn_blocking(move || build_simulation(loader.load_graph()?, req))
                .await
                .map_err(|error| ApiError::Internal(format!("simulation setup task: {error}")))??;
        let response = StatusResponse::of(&handle);
        *state.simulation.write().await = Some(handle);
        Ok(Json(response))
    }

    async fn stop_sim(State(state): State<SimulationRouterState>) -> ApiResult<StatusResponse> {
        let mut sim = state.simulation.write().await;
        let handle = sim.as_mut().ok_or_else(ApiError::no_simulation)?;
        handle.state = RunState::Stopped;
        Ok(Json(StatusResponse::of(handle)))
    }

    fn stopped(handle: &SimHandle) -> ApiError {
        ApiError::Conflict(format!(
            "the simulation is stopped at tick {}; start a new one",
            handle.engine.tick()
        ))
    }

    /// Move `from` to `to`; any other state is a 409.
    async fn transition(
        state: &SimulationRouterState,
        from: RunState,
        to: RunState,
    ) -> ApiResult<StatusResponse> {
        let mut sim = state.simulation.write().await;
        let handle = sim.as_mut().ok_or_else(ApiError::no_simulation)?;
        if handle.state == RunState::Stopped {
            return Err(stopped(handle));
        }
        if handle.state != from {
            return Err(ApiError::Conflict(format!(
                "the simulation is already {}",
                StatusResponse::of(handle).state
            )));
        }
        handle.state = to;
        Ok(Json(StatusResponse::of(handle)))
    }

    async fn pause_sim(State(state): State<SimulationRouterState>) -> ApiResult<StatusResponse> {
        transition(&state, RunState::Running, RunState::Paused).await
    }

    async fn resume_sim(State(state): State<SimulationRouterState>) -> ApiResult<StatusResponse> {
        transition(&state, RunState::Paused, RunState::Running).await
    }

    async fn step_sim(
        State(state): State<SimulationRouterState>,
        req: Result<Json<StepRequest>, JsonRejection>,
    ) -> ApiResult<StatusResponse> {
        let Json(req) = req?;
        let ticks = req.ticks.unwrap_or(1);
        if !(1..=MAX_STEP_TICKS).contains(&ticks) {
            return Err(ApiError::BadRequest(format!(
                "ticks must be in 1..={MAX_STEP_TICKS}, got {ticks}"
            )));
        }
        let mut sim = Arc::clone(&state.simulation).write_owned().await;
        let handle = sim.as_mut().ok_or_else(ApiError::no_simulation)?;
        if handle.state == RunState::Stopped {
            return Err(stopped(handle));
        }
        if let Some(duration) = handle.duration_ticks {
            let remaining = duration.saturating_sub(handle.engine.tick());
            if ticks > remaining {
                return Err(ApiError::BadRequest(format!(
                    "{ticks} ticks requested but only {remaining} remain before \
                     duration_ticks {duration}"
                )));
            }
        }
        tokio::task::spawn_blocking(move || {
            let handle = sim.as_mut().expect("checked above");
            handle.engine.run(ticks);
            if handle.duration_ticks == Some(handle.engine.tick()) {
                handle.state = RunState::Stopped;
            }
            Json(StatusResponse::of(handle))
        })
        .await
        .map_err(|error| ApiError::Internal(format!("simulation step task: {error}")))
    }

    async fn get_status(State(state): State<SimulationRouterState>) -> Json<StatusResponse> {
        let sim = state.simulation.read().await;
        Json(
            sim.as_ref()
                .map_or_else(StatusResponse::inactive, StatusResponse::of),
        )
    }

    async fn get_heatmap(
        State(state): State<SimulationRouterState>,
        query: Result<Query<HeatmapQuery>, QueryRejection>,
    ) -> ApiResult<HeatmapResponse> {
        let Query(query) = query?;
        let sim = state.simulation.read().await;
        let handle = sim.as_ref().ok_or_else(ApiError::no_simulation)?;
        let graph = handle.engine.graph();
        let metric = query.metric;
        let values = HeatmapBuilder::build(handle.engine.stats(), |s| metric.value(s));
        let entries = values
            .iter()
            .enumerate()
            .map(|(i, &value)| HeatmapEntry {
                vertex_idx: i as u32,
                path: graph.vertex_path(i as u32).unwrap_or_default().into_owned(),
                value,
            })
            .collect();
        Ok(Json(HeatmapResponse {
            tick: handle.engine.tick(),
            metric,
            entries,
        }))
    }

    async fn get_port_stats(
        State(state): State<SimulationRouterState>,
        path: Result<Path<String>, PathRejection>,
    ) -> ApiResult<PortStatsSummary> {
        let Path(path) = path?;
        let sim = state.simulation.read().await;
        let handle = sim.as_ref().ok_or_else(ApiError::no_simulation)?;
        let graph = handle.engine.graph();
        let idx = graph
            .vertex_index(&path)
            .ok_or_else(|| ApiError::NotFound(format!("no vertex with path '{path}'")))?;
        let vertex = graph
            .vertex_path(idx)
            .ok_or_else(|| ApiError::Internal(format!("vertex {idx} is missing")))?;
        let s = handle
            .engine
            .stats_for(idx)
            .ok_or_else(|| ApiError::Internal(format!("vertex {idx} has no statistics")))?;
        Ok(Json(PortStatsSummary {
            vertex_idx: idx,
            path: vertex.into_owned(),
            packets_generated: s.packets_generated(),
            packets_forwarded: s.packets_forwarded(),
            packets_delivered: s.packets_delivered(),
            packets_dropped: s.packets_dropped(),
            packets_blackholed: s.packets_blackholed(),
            max_queue_depth: s.max_queue_depth(),
        }))
    }

    /// Aggregate the engine's current statistics by tier or placement over the
    /// engine's own window and domain.
    pub fn aggregate_entries(
        engine: &SimEngine<UnifiedSm, impl PacketTopology + ?Sized>,
        by: AggregateBy,
    ) -> Result<Vec<AggregateEntry>, String> {
        let attested = |window: Option<TickWindow>| {
            window.ok_or_else(|| AggregationError::UnattestedWindow.to_string())
        };
        match by {
            AggregateBy::Tier => aggregate_topology_by_tier(engine)
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|a| {
                    Ok(AggregateEntry {
                        window: attested(a.window)?,
                        domain: a.domain,
                        group: a.tier,
                        vertex_count: a.vertex_count,
                        packets_generated: a.total_packets_generated,
                        packets_blocked: a.total_packets_blocked,
                        packets_forwarded: a.total_packets_forwarded,
                        packets_delivered: a.total_packets_delivered,
                        packets_dropped: a.total_packets_dropped,
                        packets_blackholed: a.total_packets_blackholed,
                        max_queue_depth: a.max_queue_depth,
                    })
                })
                .collect(),
            AggregateBy::Placement => aggregate_topology_by_placement(engine)
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|a| {
                    Ok(AggregateEntry {
                        window: attested(a.window)?,
                        domain: a.domain,
                        group: format!("{} [{:016x}]", a.placement_label, a.placement_id.raw()),
                        vertex_count: a.vertex_count,
                        packets_generated: a.total_packets_generated,
                        packets_blocked: a.total_packets_blocked,
                        packets_forwarded: a.total_packets_forwarded,
                        packets_delivered: a.total_packets_delivered,
                        packets_dropped: a.total_packets_dropped,
                        packets_blackholed: a.total_packets_blackholed,
                        max_queue_depth: a.max_queue_depth,
                    })
                })
                .collect(),
        }
    }

    async fn get_aggregate(
        State(state): State<SimulationRouterState>,
        query: Result<Query<AggregateQuery>, QueryRejection>,
    ) -> ApiResult<Vec<AggregateEntry>> {
        let Query(query) = query?;
        let sim = state.simulation.read().await;
        let handle = sim.as_ref().ok_or_else(ApiError::no_simulation)?;
        aggregate_entries(&handle.engine, query.by)
            .map(Json)
            .map_err(ApiError::Internal)
    }

    async fn get_timeseries(
        State(state): State<SimulationRouterState>,
        query: Result<Query<TimeseriesQuery>, QueryRejection>,
    ) -> ApiResult<Vec<TimeseriesEntry>> {
        let Query(query) = query?;
        let sim = state.simulation.read().await;
        let handle = sim.as_ref().ok_or_else(ApiError::no_simulation)?;
        let nv = handle.engine.num_vertices();
        if query.vertex as usize >= nv {
            return Err(ApiError::NotFound(format!(
                "vertex {} is out of range (graph has {nv} vertices)",
                query.vertex
            )));
        }
        let ts = handle.engine.stats_collector().timeseries(query.vertex);
        Ok(Json(
            ts.into_iter()
                .map(|(tick, s)| TimeseriesEntry {
                    tick,
                    packets_forwarded: s.packets_forwarded(),
                    packets_delivered: s.packets_delivered(),
                    packets_dropped: s.packets_dropped(),
                    packets_blackholed: s.packets_blackholed(),
                    max_queue_depth: s.max_queue_depth(),
                })
                .collect(),
        ))
    }

    /// Build the simulation router.
    pub fn sim_router(sim_state: SimState, graph: Arc<FabricGraph>) -> Router {
        sim_router_lazy(sim_state, move || {
            Ok::<_, std::convert::Infallible>(Arc::clone(&graph))
        })
    }

    /// Build simulation routes around a graph loader. The loader runs only when
    /// a simulation starts, and failures become explicit HTTP 500 responses
    /// instead of making the route set disappear.
    pub fn sim_router_lazy<F, E>(sim_state: SimState, load_graph: F) -> Router
    where
        F: Fn() -> Result<Arc<FabricGraph>, E> + Send + Sync + 'static,
        E: std::fmt::Display,
    {
        sim_router_topology_lazy(sim_state, move || {
            load_graph().map(|graph| graph as Arc<dyn PacketTopology>)
        })
    }

    /// Build the same routes from an authenticated topology read on the first start request.
    pub fn sim_router_topology_lazy<F, E>(sim_state: SimState, load_graph: F) -> Router
    where
        F: Fn() -> Result<Arc<dyn PacketTopology>, E> + Send + Sync + 'static,
        E: std::fmt::Display,
    {
        let graph: GraphLoader = Arc::new(move || load_graph().map_err(|error| error.to_string()));
        let v1 = |path: &str| format!("{SIM_API_PREFIX}/{path}");
        Router::new()
            .route(&v1("start"), post(start_sim))
            .route(&v1("stop"), post(stop_sim))
            .route(&v1("pause"), post(pause_sim))
            .route(&v1("resume"), post(resume_sim))
            .route(&v1("step"), post(step_sim))
            .route(&v1("status"), get(get_status))
            .route(&v1("heatmap"), get(get_heatmap))
            .route(&v1("stats/:path"), get(get_port_stats))
            .route(&v1("aggregate"), get(get_aggregate))
            .route(&v1("timeseries"), get(get_timeseries))
            .with_state(SimulationRouterState {
                simulation: sim_state,
                graph,
            })
    }
}

#[cfg(feature = "viewer")]
pub use handlers::*;
