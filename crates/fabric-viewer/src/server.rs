use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use anyhow::{Context, Result};
use axum::extract::Request;
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use tower_http::compression::CompressionLayer;
use tracing::info;

use crate::api;
use crate::metrics;
use crate::state::AppState;

#[derive(Clone)]
pub struct ReadonlyServerState {
    pub legacy: Option<AppState>,
    /// The sealed term model of the session, when it has one: the requests it answers by address
    /// are served from its terms, not from `legacy` (RT-ARCH-1039).
    pub term: Option<std::sync::Arc<crate::term::TermModel>>,
}

pub struct ViewerServerConfig {
    /// Native app to launch after binding the loopback API.
    pub desktop: Option<crate::desktop::DesktopLaunch>,

    /// Atomic readiness handoff for an app-owned backend process.
    pub session_file: Option<PathBuf>,

    /// Original design path reported in the readiness handoff.
    pub source_input: Option<PathBuf>,
    /// Sealed native `model.sqlite` this session serves. Reported only;
    /// the model itself arrives through `term` or `expanded_fabric`.
    pub input: Option<PathBuf>,

    /// Listener from [`bind_loopback`], bound before preparation so a held
    /// port fails at once. `None` binds an available port on 127.0.0.1.
    pub listener: Option<std::net::TcpListener>,

    /// Already-expanded fabric supplied by the in-process `computwin view`
    /// workflow. This is deliberately not a CLI argument: it preserves exact
    /// logical ConnectionDefs for failure simulation while `input` remains the
    /// materialized document served to the browser.
    pub expanded_fabric: Option<fabric_model::FabricDef>,

    /// Exact reachability obligation retained by the source expansion. This
    /// is process-local evidence, not a user-entered viewer flag.
    pub reachability_scope: Option<fabric_graph::ReachabilityScopeContract>,

    /// The sealed term model this session serves by address (RT-ARCH-1039).
    pub term: Option<std::sync::Arc<crate::term::TermModel>>,

    /// Graph the caller already opened and validated for this model. Cable
    /// cuts use it when it matches the session fabric and `reachability_scope`;
    /// otherwise the viewer lowers its own on first use.
    pub persisted_graph: Option<crate::state::PersistedGraph>,

    /// Stop the session when stdin reaches end of file: the owning app
    /// holds the writer and closes it to stop the backend.
    pub stop_on_stdin_eof: bool,

    /// Stop when no request has arrived for this long (RT-ARCH-811).
    pub idle_timeout: Option<std::time::Duration>,

    /// Stop when this process (the launcher) is no longer the parent.
    pub watch_launcher: Option<u32>,
}

impl Default for ViewerServerConfig {
    fn default() -> Self {
        Self {
            desktop: None,
            session_file: None,
            source_input: None,
            input: None,
            listener: None,
            expanded_fabric: None,
            reachability_scope: None,
            persisted_graph: None,
            term: None,
            stop_on_stdin_eof: false,
            idle_timeout: None,
            watch_launcher: None,
        }
    }
}

async fn healthz() -> &'static str {
    "ok"
}

async fn readyz() -> &'static str {
    "ok"
}

/// A request the legacy (flat) state would answer, made to a session that holds only the terms
/// (RT-ARCH-1039): it gets a body that names why, never a bare status. The endpoints this applies
/// to are listed in the State section of the ticket; each is a box of it.
async fn term_only_words(
    axum::extract::State(state): axum::extract::State<ReadonlyServerState>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_owned();
    let response = next.run(request).await;
    if response.status() == StatusCode::SERVICE_UNAVAILABLE
        && state.legacy.is_none()
        && state
            .term
            .as_ref()
            .is_some_and(|term| term.companion().is_none())
    {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            format!("{path} is not yet supported for the saved system model (RT-ARCH-1039)"),
        )
            .into_response();
    }
    response
}

async fn api_not_found() -> StatusCode {
    StatusCode::NOT_FOUND
}

async fn get_mode() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "mode": "readonly" }))
}

async fn get_bootstrap() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "mode": "readonly",
        "access": {
            "experience": "local",
            "authenticated": false,
            "can_write": false
        }
    }))
}

/// Size the global rayon pool the viewer computes on, and return its
/// effective size. Call before anything uses rayon: preparing the model does,
/// and the first use creates the default pool (one thread per CPU), after
/// which the size cannot change. `None` keeps that default.
pub fn configure_threads(threads: Option<usize>) -> Result<usize> {
    if let Some(threads) = threads {
        anyhow::ensure!(threads > 0, "--threads must be at least 1");
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build_global()
            .map_err(|error| {
                anyhow::anyhow!("cannot apply --threads {threads}: the thread pool is already running ({error})")
            })?;
    }
    let effective = rayon::current_num_threads();
    info!("Rayon thread pool: {effective} threads");
    Ok(effective)
}

pub async fn serve(mut cli: ViewerServerConfig) -> Result<()> {
    let app_state = if let Some(fabric) = cli.expanded_fabric.take() {
        Some({
            info!("Loading exact fabric from computwin view session");
            match cli.reachability_scope.take() {
                Some(scope) => match cli.persisted_graph.take() {
                    Some(persisted) => {
                        AppState::from_fabric_with_persisted_graph(fabric, scope, persisted)
                            .context("Failed to build exact viewer state")?
                    }
                    None => AppState::from_fabric_with_reachability_scope(fabric, scope)
                        .context("Failed to build exact viewer state")?,
                },
                None => AppState::from_fabric(fabric)
                    .context("Failed to build viewer state without simulation evidence")?,
            }
        })
    } else if cli.term.is_some() {
        None
    } else {
        anyhow::bail!(
            "public viewer server requires an admitted native system model; use \
             `computwin view <design.v | built graph directory>` to launch the viewer"
        );
    };

    if let Some(app_state) = &app_state {
        info!(
            "Loaded: {} racks, {} cables, {} connectors{}",
            app_state.materialized.racks.len(),
            app_state.materialized.cables.len(),
            app_state.materialized.connectors.len(),
            if app_state.drift.is_some() {
                let d = app_state.drift.as_ref().unwrap();
                format!(
                    ", drift: {} diffs ({} missing, {} unexpected, {} conflicts, {} stale)",
                    d.plan.diffs.len(),
                    d.plan.summary.missing,
                    d.plan.summary.unexpected,
                    d.plan.summary.conflicts,
                    d.plan.summary.stale,
                )
            } else {
                String::new()
            },
        );
    }

    // Create simulation state (shared across requests).
    let sim_state = fabric_sim::viewer::new_sim_state();

    let server_state = ReadonlyServerState {
        legacy: app_state,
        term: cli.term.take(),
    };

    // Legacy single-fabric routes.
    let legacy_routes = Router::new()
        .route("/api/fabric", get(api::get_fabric))
        .route("/api/fabric/base", get(api::get_fabric_base))
        .route("/api/fabric/cables", get(api::get_fabric_cables))
        .route("/api/packed/base", get(api::get_packed_base))
        .route("/api/packed/cables", get(api::get_packed_cables))
        .route("/api/packed/cables.arrow", get(api::get_packed_arrow_ipc))
        .route(
            "/api/packed/cables/positions",
            post(api::resolve_packed_cable_positions),
        )
        .route(
            "/api/packed/cables/hall/:hall_idx",
            get(api::get_packed_cables_hall),
        )
        .route("/api/detail", get(api::get_entity_detail))
        .route("/api/hierarchy/children", get(api::get_hierarchy_children))
        .route("/api/layout", get(api::get_layout))
        .route("/api/logical", get(api::get_logical))
        .route("/api/logical/link/:link_id", get(api::get_logical_link))
        .route("/api/panel/:id", get(api::get_panel))
        .route("/api/switch-detail", get(api::get_switch_detail))
        .route("/api/switch/:path", get(api::get_switch))
        .route("/api/compute/:path", get(api::get_compute))
        .route("/api/simulate/cable-cut", post(api::simulate_cable_cut))
        .route("/api/path", get(api::get_path))
        .route("/api/drift", get(api::get_drift));

    // Simulation topology is loaded on the first start, after archive admission.
    let simulation_server_state = server_state.clone();
    let sim_routes = fabric_sim::viewer::sim_router_topology_lazy(sim_state, move || {
        type Topology = std::sync::Arc<dyn fabric_sim::topology::PacketTopology>;
        if let Some(archived) = &simulation_server_state.legacy {
            return archived.graph().map(|topology| topology as Topology);
        }
        if let Some(term) = &simulation_server_state.term {
            if let Some(companion) = term.companion() {
                return Ok(companion.graph.clone() as Topology);
            }
            return term.packet_topology_for_flow();
        }
        anyhow::bail!("viewer state is unavailable for simulation")
    });

    let term_session = server_state.term.is_some();
    let app_routes = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/api/mode", get(get_mode))
        .route("/api/bootstrap", get(get_bootstrap))
        .route(
            "/api/system-model",
            get(move || async move {
                use axum::response::IntoResponse;
                if term_session {
                    (
                        StatusCode::NOT_FOUND,
                        [(
                            axum::http::header::CONTENT_TYPE,
                            "text/plain; charset=utf-8",
                        )],
                        "read the saved system model by scope using /api/fabric/base",
                    )
                        .into_response()
                } else {
                    StatusCode::NOT_FOUND.into_response()
                }
            }),
        )
        .route(
            "/assets/hardware/aria-switch-800g.webp",
            get(crate::assets::aria_switch_photo),
        )
        .route("/metrics", get(metrics::render_metrics))
        .merge(legacy_routes)
        .route("/api/*path", any(api_not_found))
        .layer(middleware::from_fn_with_state(
            server_state.clone(),
            term_only_words,
        ))
        .layer(middleware::from_fn(metrics::track_http_requests))
        .layer(CompressionLayer::new().gzip(true).br(true).zstd(true));

    let mut base_app = app_routes.with_state(server_state.clone());

    // Merge sim routes after with_state since the simulation router owns its state.
    base_app = base_app.merge(sim_routes);

    if let Some(launch) = &cli.desktop {
        launch.prepare().await?;
    }
    // Register the stop signals before readiness is reported, so a stop sent
    // right after readiness shuts down gracefully instead of killing the
    // process with its temporary files in place.
    let activity = Activity::new();
    let automatic = automatic_stop(cli.idle_timeout, cli.watch_launcher, activity.clone());
    let stop = stop_requested(cli.stop_on_stdin_eof, automatic)?;
    let listener = match cli.listener.take() {
        Some(listener) => listener,
        None => bind_loopback(0)?,
    };
    listener
        .set_nonblocking(true)
        .context("Failed to prepare the viewer listener")?;
    let listener = tokio::net::TcpListener::from_std(listener)
        .context("Failed to prepare the viewer listener")?;
    let bound = listener.local_addr()?;
    let boundary = LoopbackBoundary::for_bound_address(bound)?;
    // No CORS layer: the embedded/native clients are same-origin or
    // non-browser, and the exact Host/Origin boundary rejects everything else.
    let app = base_app
        .layer(middleware::from_fn_with_state(
            boundary.clone(),
            enforce_loopback_boundary,
        ))
        .layer(middleware::from_fn_with_state(activity, record_activity));
    let api_url = format!("http://{bound}");
    info!("Listening on {api_url} (IPv4 loopback only; IPv6 loopback is not bound)");
    info!("{}", boundary.describe());
    info!("Readonly viewer mode enabled");

    if let Some(path) = &cli.session_file {
        crate::desktop::write_session(path, &api_url, cli.source_input.as_deref())?;
    } else if cli.desktop.is_none() {
        println!("Local viewer API ready at {api_url}");
    }
    if let Some(launch) = &cli.desktop {
        let mut command = launch.command(&api_url);
        if let Some(input) = &cli.source_input {
            command.env("COMPUTWIN_DESIGN_PATH", input);
        }
        let mut child = command
            .spawn()
            .context("Failed to launch CompuTwin desktop viewer")?;
        let (exit_tx, exit_rx) = tokio::sync::oneshot::channel();
        let first = stop.first();
        let (began_tx, began_rx) = tokio::sync::watch::channel(false);
        let graceful = axum::serve(listener, app).with_graceful_shutdown(async move {
            let exit = tokio::select! {
                result = child.wait() => Some(result),
                () = first => None,
            };
            info!("Stopping viewer session");
            let _ = began_tx.send(true);
            let _ = exit_tx.send(exit);
        });
        drain_bounded(graceful, began_rx, stop).await?;
        if let Some(result) = exit_rx.await.context("Desktop shutdown handoff was lost")? {
            let status = result.context("Could not wait for the desktop viewer")?;
            if !status.success() {
                anyhow::bail!("Desktop viewer exited with {status}");
            }
        }
    } else {
        let first = stop.first();
        let (began_tx, began_rx) = tokio::sync::watch::channel(false);
        let graceful = axum::serve(listener, app).with_graceful_shutdown(async move {
            first.await;
            info!("Stopping viewer session");
            let _ = began_tx.send(true);
        });
        drain_bounded(graceful, began_rx, stop).await?;
    }

    Ok(())
}

/// How long a stopped session waits for open connections to finish before it
/// returns and drops its state. It is shorter than the desktop app's 3 s kill
/// grace, so an owned backend still cleans up its temporary files.
const SHUTDOWN_DRAIN: std::time::Duration = std::time::Duration::from_secs(2);

/// Run the gracefully shutting-down server, but stop waiting for open
/// connections [`SHUTDOWN_DRAIN`] after shutdown begins, or at once on a
/// second stop signal. Returning drops the session state and its temporary
/// files; the runtime then drops the abandoned connection tasks.
async fn drain_bounded(
    serve: impl std::future::IntoFuture<Output = std::io::Result<()>>,
    mut began: tokio::sync::watch::Receiver<bool>,
    stop: StopRequests,
) -> Result<()> {
    let serve = serve.into_future();
    tokio::pin!(serve);
    let deadline = async move {
        if began.wait_for(|began| *began).await.is_err() {
            std::future::pending::<()>().await;
        }
        tokio::select! {
            () = tokio::time::sleep(SHUTDOWN_DRAIN) => {
                info!("Open connections did not finish in {SHUTDOWN_DRAIN:?}; stopping without them");
            }
            () = stop.nth(2) => {
                info!("Second stop signal; stopping without waiting for open connections");
            }
        }
    };
    tokio::select! {
        result = &mut serve => result?,
        () = deadline => {}
    }
    Ok(())
}

/// Stop requests seen so far: SIGINT, SIGTERM or, with `stop_on_stdin_eof`,
/// end of stdin. The first one starts a graceful shutdown; a second signal
/// ends it at once. The streams replace the default signal handlers, so every
/// later signal is counted here rather than lost.
#[derive(Clone)]
struct StopRequests(tokio::sync::watch::Receiver<u32>);

impl StopRequests {
    /// Resolve once `count` stop requests have arrived.
    async fn nth(mut self, count: u32) {
        if self.0.wait_for(|seen| *seen >= count).await.is_err() {
            std::future::pending::<()>().await;
        }
    }

    fn first(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        self.clone().nth(1)
    }
}

/// Start counting stop requests. The signal handlers are installed before
/// this returns.
fn stop_requested(
    stop_on_stdin_eof: bool,
    automatic: Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>>,
) -> Result<StopRequests> {
    #[cfg(unix)]
    let (mut interrupt, mut terminate) = {
        use tokio::signal::unix::{signal, SignalKind};
        (
            signal(SignalKind::interrupt()).context("Failed to handle SIGINT")?,
            signal(SignalKind::terminate()).context("Failed to handle SIGTERM")?,
        )
    };
    let mut stdin_eof = stop_on_stdin_eof.then(|| {
        let (eof_tx, eof_rx) = tokio::sync::oneshot::channel::<()>();
        // A plain thread: tokio's stdin reader would keep the runtime from
        // shutting down while it blocks.
        std::thread::spawn(move || {
            use std::io::Read;
            let mut stdin = std::io::stdin().lock();
            let mut discard = [0u8; 4096];
            loop {
                match stdin.read(&mut discard) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = eof_tx.send(());
        });
        eof_rx
    });
    let mut automatic = automatic;
    let (seen_tx, seen_rx) = tokio::sync::watch::channel(0u32);
    tokio::spawn(async move {
        loop {
            let auto = async {
                match automatic.as_mut() {
                    Some(stop) => stop.await,
                    None => std::future::pending().await,
                }
            };
            let eof = async {
                match stdin_eof.as_mut() {
                    Some(eof) => {
                        let _ = eof.await;
                    }
                    None => std::future::pending().await,
                }
            };
            #[cfg(unix)]
            let from_stdin = tokio::select! {
                _ = interrupt.recv() => false,
                _ = terminate.recv() => false,
                () = eof => true,
                () = auto => {
                    automatic = None;
                    false
                }
            };
            #[cfg(not(unix))]
            let from_stdin = tokio::select! {
                _ = tokio::signal::ctrl_c() => false,
                () = eof => true,
                () = auto => {
                    automatic = None;
                    false
                }
            };
            if from_stdin {
                // End of stdin happens once.
                stdin_eof = None;
            }
            seen_tx.send_modify(|seen| *seen += 1);
        }
    });
    Ok(StopRequests(seen_rx))
}

/// When the last request arrived, in milliseconds since the server started.
#[derive(Clone)]
struct Activity {
    started: std::time::Instant,
    last_ms: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Requests being served right now. A long blocking build (the logical
    /// trace takes over a minute on datacenter) is activity, not idleness.
    in_flight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

/// Counts one request in flight until dropped, also when the client cancels it.
struct InFlight(Activity);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0
            .in_flight
            .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        self.0.touch();
    }
}

impl Activity {
    fn new() -> Self {
        Self {
            started: std::time::Instant::now(),
            last_ms: Default::default(),
            in_flight: Default::default(),
        }
    }

    fn begin(&self) -> InFlight {
        self.in_flight
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.touch();
        InFlight(self.clone())
    }

    fn touch(&self) {
        let now = self.started.elapsed().as_millis() as u64;
        self.last_ms
            .store(now, std::sync::atomic::Ordering::Relaxed);
    }

    fn idle(&self) -> std::time::Duration {
        if self.in_flight.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            return std::time::Duration::ZERO;
        }
        let last = self.last_ms.load(std::sync::atomic::Ordering::Relaxed);
        self.started
            .elapsed()
            .saturating_sub(std::time::Duration::from_millis(last))
    }
}

async fn record_activity(
    axum::extract::State(activity): axum::extract::State<Activity>,
    request: Request,
    next: Next,
) -> axum::response::Response {
    let _in_flight = activity.begin();
    next.run(request).await
}

/// Resolve, after saying why on stderr, when the viewer should stop by itself:
/// no request for `idle_timeout`, or the launcher process is gone.
fn automatic_stop(
    idle_timeout: Option<std::time::Duration>,
    launcher: Option<u32>,
    activity: Activity,
) -> Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>> {
    if idle_timeout.is_none() && launcher.is_none() {
        return None;
    }
    Some(Box::pin(async move {
        let idle = async {
            let Some(limit) = idle_timeout else {
                return std::future::pending::<()>().await;
            };
            loop {
                let idle = activity.idle();
                if idle >= limit {
                    break;
                }
                tokio::time::sleep(limit - idle).await;
            }
            eprintln!(
                "computwin view: stopping: idle for {}s with no request (--idle-timeout)",
                limit.as_secs()
            );
        };
        let orphaned = async {
            let Some(pid) = launcher else {
                return std::future::pending::<()>().await;
            };
            while parent_is(pid) {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            eprintln!(
                "computwin view: stopping: the launching process (pid {pid}) exited and this viewer has no terminal"
            );
        };
        tokio::select! {
            () = idle => {}
            () = orphaned => {}
        }
    }))
}

#[cfg(unix)]
fn parent_is(pid: u32) -> bool {
    std::os::unix::process::parent_id() == pid
}

#[cfg(not(unix))]
fn parent_is(_pid: u32) -> bool {
    true
}

/// Exact HTTP authority policy for the loopback viewer API (RT-ARCH-042).
///
/// The policy is derived only from the address the listener actually bound.
/// It admits `Host` values naming that exact loopback authority and, when a
/// browser sends `Origin`, only the matching same-origin values. There is no
/// CORS grant, origin reflection, suffix matching, or wildcard: trust is never
/// inferred from what a client claims, only compared against this exact list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopbackBoundary {
    address: SocketAddr,
    hosts: [String; 2],
    origins: [String; 2],
}

impl LoopbackBoundary {
    /// Build the policy for an already-bound listener. Anything other than an
    /// exact IPv4 loopback address with a concrete port fails closed.
    pub fn for_bound_address(address: SocketAddr) -> Result<Self> {
        let SocketAddr::V4(v4) = address else {
            anyhow::bail!("viewer listener must bind IPv4 loopback 127.0.0.1, not {address}");
        };
        anyhow::ensure!(
            *v4.ip() == Ipv4Addr::LOCALHOST,
            "viewer listener must bind IPv4 loopback 127.0.0.1, not {address}"
        );
        anyhow::ensure!(
            v4.port() != 0,
            "viewer loopback policy requires the concrete bound port, not port 0"
        );
        let port = v4.port();
        let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
        let origins = hosts.clone().map(|host| format!("http://{host}"));
        Ok(Self {
            address,
            hosts,
            origins,
        })
    }

    /// Operator-visible statement of the effective boundary.
    pub fn describe(&self) -> String {
        format!(
            "Viewer HTTP boundary: listener {}; Host must be exactly one of [{}]; \
             browser Origin, when present, must be exactly one of [{}]; no CORS grants",
            self.address,
            self.hosts.join(", "),
            self.origins.join(", ")
        )
    }

    fn check(&self, headers: &HeaderMap) -> Result<(), (StatusCode, &'static str)> {
        let mut hosts = headers.get_all(header::HOST).iter();
        let host = match (hosts.next(), hosts.next()) {
            (Some(host), None) => host.to_str().ok(),
            _ => None,
        };
        if !host.is_some_and(|host| self.hosts.iter().any(|allowed| allowed == host)) {
            return Err((
                StatusCode::MISDIRECTED_REQUEST,
                "request Host is not this viewer's exact loopback authority",
            ));
        }
        let mut origins = headers.get_all(header::ORIGIN).iter();
        match (origins.next(), origins.next()) {
            (None, _) => Ok(()),
            (Some(origin), None)
                if origin
                    .to_str()
                    .is_ok_and(|origin| self.origins.iter().any(|allowed| allowed == origin)) =>
            {
                Ok(())
            }
            _ => Err((
                StatusCode::FORBIDDEN,
                "cross-origin access to the local viewer is not permitted",
            )),
        }
    }
}

async fn enforce_loopback_boundary(
    axum::extract::State(boundary): axum::extract::State<LoopbackBoundary>,
    request: Request,
    next: Next,
) -> Response {
    match boundary.check(request.headers()) {
        Ok(()) => next.run(request).await,
        Err((status, reason)) => (status, reason).into_response(),
    }
}

/// Bind the viewer's port on IPv4 loopback 127.0.0.1 only (0 selects an
/// available port). The error is one message naming the address, with no
/// source chain, so the address stays on the first line of the report.
pub fn bind_loopback(port: u16) -> Result<std::net::TcpListener> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    std::net::TcpListener::bind(addr)
        .map_err(|error| anyhow::anyhow!("cannot listen on {addr}: {error}"))
}

pub fn serve_blocking(cli: ViewerServerConfig) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("Failed to create viewer runtime")?;
    let result = runtime.block_on(serve(cli));
    // Do not wait on tasks that outlive the session, such as a blocked
    // simulation request; the session state is already dropped.
    runtime.shutdown_timeout(std::time::Duration::from_secs(2));
    result
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn viewer_listener_accepts_ipv4_loopback_connections() {
        let listener = super::bind_loopback(0).expect("bind ephemeral port");
        listener.set_nonblocking(true).unwrap();
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let address = listener.local_addr().expect("bound address");
        assert!(address.is_ipv4() && address.ip().is_loopback(), "{address}");
        assert_ne!(
            address.port(),
            0,
            "OS must assign the requested ephemeral port"
        );

        let client = tokio::net::TcpStream::connect(address);
        let server = listener.accept();
        let (client, server) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(client, server)
        })
        .await
        .expect("loopback connection must complete");
        assert_eq!(client.expect("connect").peer_addr().unwrap(), address);
        assert!(server.expect("accept").1.ip().is_loopback());
    }

    #[test]
    fn loopback_boundary_rejects_every_non_exact_listener_address() {
        for address in [
            "0.0.0.0:3001",
            "192.168.1.10:3001",
            "127.0.0.2:3001",
            "[::1]:3001",
            "[::]:3001",
            "127.0.0.1:0",
        ] {
            let address: std::net::SocketAddr = address.parse().unwrap();
            assert!(
                super::LoopbackBoundary::for_bound_address(address).is_err(),
                "{address} must not produce a viewer boundary"
            );
        }
        let boundary =
            super::LoopbackBoundary::for_bound_address("127.0.0.1:4555".parse().unwrap())
                .expect("exact IPv4 loopback");
        let description = boundary.describe();
        assert!(description.contains("127.0.0.1:4555"), "{description}");
        assert!(description.contains("no CORS grants"), "{description}");
        assert!(!description.contains("0.0.0.0"), "{description}");
    }

    #[test]
    fn loopback_boundary_compares_exact_host_and_origin_values() {
        use axum::http::{HeaderMap, HeaderValue};
        let boundary =
            super::LoopbackBoundary::for_bound_address("127.0.0.1:4555".parse().unwrap()).unwrap();
        let headers = |host: Option<&str>, origin: Option<&str>| {
            let mut map = HeaderMap::new();
            if let Some(host) = host {
                map.insert("host", HeaderValue::from_str(host).unwrap());
            }
            if let Some(origin) = origin {
                map.insert("origin", HeaderValue::from_str(origin).unwrap());
            }
            map
        };
        for (host, origin) in [
            ("127.0.0.1:4555", None),
            ("localhost:4555", None),
            ("127.0.0.1:4555", Some("http://127.0.0.1:4555")),
            ("127.0.0.1:4555", Some("http://localhost:4555")),
        ] {
            assert!(boundary.check(&headers(Some(host), origin)).is_ok());
        }
        for (host, origin, status) in [
            (None, None, StatusCode::MISDIRECTED_REQUEST),
            (
                Some("LOCALHOST:4555"),
                None,
                StatusCode::MISDIRECTED_REQUEST,
            ),
            (
                Some("127.0.0.1:4555."),
                None,
                StatusCode::MISDIRECTED_REQUEST,
            ),
            (
                Some("127.0.0.1:4556"),
                None,
                StatusCode::MISDIRECTED_REQUEST,
            ),
            (
                Some("127.0.0.1:4555"),
                Some("http://127.0.0.1:4555/"),
                StatusCode::FORBIDDEN,
            ),
            (Some("127.0.0.1:4555"), Some("*"), StatusCode::FORBIDDEN),
            (Some("127.0.0.1:4555"), Some(""), StatusCode::FORBIDDEN),
        ] {
            assert_eq!(
                boundary.check(&headers(host, origin)).unwrap_err().0,
                status,
                "{host:?} {origin:?}"
            );
        }
        let mut duplicated = headers(Some("127.0.0.1:4555"), Some("http://127.0.0.1:4555"));
        duplicated.append("origin", HeaderValue::from_static("http://127.0.0.1:4555"));
        assert_eq!(
            boundary.check(&duplicated).unwrap_err().0,
            StatusCode::FORBIDDEN
        );
    }

    /// RT-811 with RT-ARCH-760: a request still being served is not idleness,
    /// so a long blocking build off the workers cannot trip `--idle-timeout`.
    #[test]
    fn a_request_in_flight_is_not_idle() {
        let activity = super::Activity::new();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(activity.idle() >= std::time::Duration::from_millis(30));
        let request = activity.begin();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert_eq!(activity.idle(), std::time::Duration::ZERO);
        drop(request);
        assert!(activity.idle() < std::time::Duration::from_millis(30));
    }

    #[tokio::test]
    async fn simulation_routes_remain_present_when_lazy_graph_build_fails() {
        let app = fabric_sim::viewer::sim_router_lazy(fabric_sim::viewer::new_sim_state(), || {
            Err::<Arc<fabric_graph::FabricGraph>, _>("deliberate graph build failure")
        });
        let response = app
            .oneshot(
                Request::post("/api/sim/v1/start")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .expect("valid request"),
            )
            .await
            .expect("router response");

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
