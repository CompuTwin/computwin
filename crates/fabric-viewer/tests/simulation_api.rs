//! RT-ARCH-756: the packet-simulation HTTP API (`/api/sim/v1`) answers real
//! HTTP errors, rejects unknown request fields and metrics, enforces its run
//! bounds and runs steps off the async executor.

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Waker};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use fabric_graph::{
    CableId, EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, GraphError, HierarchyKind,
    HierarchyNodeId, HierarchyNodeSpec, NodeType, ReachabilityScopeContract, SwitchTierRef,
    TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_sim::{
    error::Result as SimResult,
    stats::AggregationError,
    topology::{PacketOwner, PacketScope, PacketTopology, PacketVertex},
    viewer::{new_sim_state, sim_router, sim_router_topology_lazy},
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Lower `examples/designs/<name>` once per test binary into a kept TempDir.
pub(crate) fn native_graph(name: &str) -> Arc<FabricGraph> {
    static CACHE: OnceLock<Mutex<Vec<(String, TempDir, Arc<FabricGraph>)>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    if let Some((_, _, graph)) = cache.iter().find(|(n, _, _)| n == name) {
        return Arc::clone(graph);
    }
    let archive = TempDir::new().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &workspace_root().join(format!("examples/designs/{name}/design.v")),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|error| panic!("{name}: native compile: {error:#}"));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("fixture.graph");
    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        &path,
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        &fabric,
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = Arc::new(FabricGraph::open(&path).unwrap());
    cache.push((name.to_string(), dir, Arc::clone(&graph)));
    graph
}

fn app() -> Router {
    fabric_sim::viewer::sim_router(
        fabric_sim::viewer::new_sim_state(),
        native_graph("minimal-leaf-spine"),
    )
}

fn post(uri: &str, body: Value) -> Request<Body> {
    Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

async fn call(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        panic!(
            "{status}: body is not JSON ({error}): {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, value)
}

fn percent_encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn error_text(body: &Value) -> &str {
    body["error"]
        .as_str()
        .unwrap_or_else(|| panic!("no JSON error in {body}"))
}

async fn assert_inactive(app: &Router) {
    let (status, body) = call(app, get("/api/sim/v1/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["active"], false, "{body}");
}

/// The same GraphIR as the ordinary router, served through the checked local-query entry.
struct LocalQueryGraph {
    graph: Arc<FabricGraph>,
    incidences: Mutex<BTreeSet<u32>>,
    vertex_queries: Mutex<BTreeSet<u32>>,
    missing_incidence: Option<(u32, u32)>,
}

impl LocalQueryGraph {
    fn new(graph: Arc<FabricGraph>, missing_incidence: Option<(u32, u32)>) -> Self {
        Self {
            graph,
            incidences: Mutex::default(),
            vertex_queries: Mutex::default(),
            missing_incidence,
        }
    }
}

impl PacketTopology for LocalQueryGraph {
    fn num_vertices(&self) -> u64 {
        self.graph.num_vertices()
    }

    fn vertex(&self, index: u32) -> Option<PacketVertex<'_>> {
        self.vertex_queries.lock().unwrap().insert(index);
        PacketTopology::vertex(self.graph.as_ref(), index)
    }

    fn vertex_index(&self, path: &str) -> Option<u32> {
        PacketTopology::vertex_index(self.graph.as_ref(), path)
    }

    fn visit_neighbors(
        &self,
        index: u32,
        visit: &mut dyn FnMut(u32, Option<CableId>, u32),
    ) -> SimResult<()> {
        self.incidences.lock().unwrap().insert(index);
        PacketTopology::visit_neighbors(self.graph.as_ref(), index, &mut |peer, cable, edge| {
            if self.missing_incidence != Some((index, peer)) {
                visit(peer, cable, edge);
            }
        })
    }

    fn checked_local_packet_queries(&self) -> bool {
        true
    }

    fn tiers(&self) -> Result<Vec<SwitchTierRef<'_>>, GraphError> {
        PacketTopology::tiers(self.graph.as_ref())
    }

    fn scope(&self) -> Result<PacketScope<'_>, GraphError> {
        PacketTopology::scope(self.graph.as_ref())
    }

    fn owner(&self, index: u32) -> Result<PacketOwner<'_>, AggregationError> {
        PacketTopology::owner(self.graph.as_ref(), index)
    }
}

async fn compare_ok(query: &Router, dense: &Router, uri: &str, body: Option<Value>) -> Value {
    let request = || {
        body.as_ref()
            .map_or_else(|| get(uri), |body| post(uri, body.clone()))
    };
    let result = call(query, request()).await;
    // Include the status and the complete JSON, including all ordering and statistics.
    assert_eq!(result, call(dense, request()).await, "{uri}");
    assert_eq!(result.0, StatusCode::OK, "{uri}: {}", result.1);
    result.1
}

#[tokio::test]
async fn checked_local_fixed_flows_match_dense_packet_http_responses() {
    let graph = native_graph("minimal-leaf-spine");
    for mode in ["shortest-path", "fat-tree"] {
        let topology = Arc::new(LocalQueryGraph::new(graph.clone(), None));
        let query = sim_router_topology_lazy(new_sim_state(), move || {
            Ok::<_, Infallible>(topology.clone() as Arc<dyn PacketTopology>)
        });
        let dense_state = new_sim_state();
        let dense = sim_router(dense_state.clone(), graph.clone());
        let started = compare_ok(
            &query, &dense, "/api/sim/v1/start",
            Some(json!({"routing": mode, "num_senders": 7, "send_interval": 1, "duration_ticks": 60})),
        ).await;
        let target = started["target_vertex"].as_u64().unwrap();
        assert_eq!(started["senders"], 7);
        // Expose the reference's original slots before the first tick so it
        // uses the full packet-table transition and dense snapshot history.
        dense_state
            .write()
            .await
            .as_mut()
            .unwrap()
            .engine
            .states_mut();
        for ticks in [13, 37] {
            compare_ok(
                &query,
                &dense,
                "/api/sim/v1/step",
                Some(json!({"ticks":ticks})),
            )
            .await;
        }
        let status = compare_ok(&query, &dense, "/api/sim/v1/status", None).await;
        assert_eq!(status["tick"], 50);

        for index in 0..graph.num_vertices() as u32 {
            let path = percent_encode(graph.vertex(index).unwrap().path());
            let row = compare_ok(&query, &dense, &format!("/api/sim/v1/stats/{path}"), None).await;
            let history = compare_ok(
                &query,
                &dense,
                &format!("/api/sim/v1/timeseries?vertex={index}"),
                None,
            )
            .await;
            if u64::from(index) == target {
                assert!(row["packets_delivered"].as_u64().unwrap() > 0);
                let ticks: Vec<_> = history
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|sample| sample["tick"].as_u64().unwrap())
                    .collect();
                assert_eq!(ticks, [0, 10, 20, 30, 40]);
            }
        }
        for by in ["tier", "placement"] {
            let rows = compare_ok(
                &query,
                &dense,
                &format!("/api/sim/v1/aggregate?by={by}"),
                None,
            )
            .await;
            assert!(rows.as_array().unwrap().len() > 1);
        }
        let heatmap = compare_ok(
            &query,
            &dense,
            "/api/sim/v1/heatmap?metric=packets_dropped",
            None,
        )
        .await;
        assert!(heatmap["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["value"] == 1.0));
    }
}

fn disconnected_graph() -> (TempDir, Arc<FabricGraph>) {
    let dir = TempDir::new().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "disconnected-packet-query".into(),
            num_vertices: 4,
            estimated_edges: 2,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("root");
    let owners = ["source", "target", "spare"].map(HierarchyNodeId::from_stable_name);
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "root"),
                HierarchyNodeSpec::new(
                    owners[0],
                    Some(root),
                    HierarchyKind::Compute,
                    0,
                    1,
                    "source",
                ),
                HierarchyNodeSpec::new(
                    owners[1],
                    Some(root),
                    HierarchyKind::Compute,
                    1,
                    2,
                    "target",
                ),
                HierarchyNodeSpec::new(owners[2], Some(root), HierarchyKind::Switch, 2, 3, "spare"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    let paths = ["source/nic", "target/nic", "spare/a", "spare/b"];
    let vertices = paths.map(VertexId::from_path);
    for (index, path) in paths.into_iter().enumerate() {
        let kind = if index < 2 {
            NodeType::ComputeNic
        } else {
            NodeType::GenericPort
        };
        builder
            .add_vertex(
                vertices[index],
                VertexAttrs::new(kind, path).with_parent_id(owners[index.min(2)]),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (a, b, cable) in [(0, 1, "active-cable"), (2, 3, "spare-cable")] {
        builder
            .add_edge(
                EdgeId::from_vertices(vertices[a], vertices[b], 0),
                vertices[a],
                vertices[b],
                EdgeAttrs::new(cable, 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = Arc::new(FabricGraph::open(dir.path()).unwrap());
    (dir, graph)
}

#[tokio::test]
async fn checked_local_start_uses_only_the_flow_and_retains_it_on_rejected_replacement() {
    let (_owner, graph) = disconnected_graph();
    let vertex = |path| graph.vertex_by_path(path).unwrap().index();
    let (source, target) = (vertex("source/nic"), vertex("target/nic"));
    let topology = Arc::new(LocalQueryGraph::new(graph.clone(), None));
    let missing_incidence = Arc::new(Mutex::new(None));
    let selected_fault = missing_incidence.clone();
    let healthy = topology.clone();
    let underlying = graph.clone();
    let app = sim_router_topology_lazy(new_sim_state(), move || {
        let provider = match *selected_fault.lock().unwrap() {
            Some(edge) => Arc::new(LocalQueryGraph::new(underlying.clone(), Some(edge))),
            None => healthy.clone(),
        };
        Ok::<_, Infallible>(provider as Arc<dyn PacketTopology>)
    });
    let start = json!({"routing":"shortest-path","target_vertex":target,"num_senders":1});
    let (status, body) = call(&app, post("/api/sim/v1/start", start.clone())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&app, post("/api/sim/v1/step", json!({"ticks":12}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let active = BTreeSet::from([source, target]);
    assert_eq!(*topology.incidences.lock().unwrap(), active);
    assert_eq!(*topology.vertex_queries.lock().unwrap(), active);
    let status_uri = "/api/sim/v1/status";
    let stats_uri = format!("/api/sim/v1/stats/{}", percent_encode("target/nic"));
    let previous = call(&app, get(status_uri)).await;
    let delivery = call(&app, get(&stats_uri)).await;

    let (status, error) = call(
        &app,
        post(
            "/api/sim/v1/start",
            json!({"target_vertex":vertex("spare/a")}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(
        error_text(&error).contains("not a ComputeNic endpoint"),
        "{error}"
    );
    assert_eq!(call(&app, get(status_uri)).await, previous);

    for edge in [(source, target), (target, source)] {
        *missing_incidence.lock().unwrap() = Some(edge);
        let (status, error) = call(&app, post("/api/sim/v1/start", start.clone())).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{error}");
        assert!(
            error_text(&error).contains("no matching reverse incidence"),
            "{error}"
        );
        assert_eq!(call(&app, get(status_uri)).await, previous);
        assert_eq!(call(&app, get(&stats_uri)).await, delivery);
    }
    let (status, continued) = call(&app, post("/api/sim/v1/step", json!({"ticks":5}))).await;
    assert_eq!(status, StatusCode::OK, "{continued}");
    assert_eq!(continued["tick"], 17);
    let current = call(&app, get(&stats_uri)).await;
    assert!(
        current.1["packets_delivered"].as_u64().unwrap()
            > delivery.1["packets_delivered"].as_u64().unwrap(),
        "{current:?} after {delivery:?}"
    );
}

#[tokio::test]
async fn start_rejects_an_out_of_range_target() {
    let app = app();
    let (status, body) = call(
        &app,
        post("/api/sim/v1/start", json!({"target_vertex": 99999})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(error_text(&body).contains("99999"), "{body}");
    assert_inactive(&app).await;
}

#[tokio::test]
async fn start_rejects_unknown_fields_and_scenarios() {
    let app = app();
    for (request, named) in [
        (json!({"fail_cable": "x"}), "fail_cable"),
        (json!({"scenario": "all-to-all"}), "all-to-all"),
        (json!({"routing": "valley"}), "valley"),
    ] {
        let (status, body) = call(&app, post("/api/sim/v1/start", request.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{request}: {body}");
        assert!(error_text(&body).contains(named), "{request}: {body}");
        assert_inactive(&app).await;
    }

    let (status, body) = call(
        &app,
        post("/api/sim/v1/start", json!({"routing": "shortest-path"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["routing"], "shortest-path", "{body}");
    let (_, body) = call(&app, get("/api/sim/v1/status")).await;
    assert_eq!(body["routing"], "shortest-path", "{body}");

    let (status, body) = call(
        &app,
        get("/api/sim/v1/heatmap?metric=max_queue_depth&foo=1"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(error_text(&body).contains("foo"), "{body}");
    let (status, body) = call(&app, post("/api/sim/v1/step", json!({"tick": 3}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(error_text(&body).contains("tick"), "{body}");
}

#[tokio::test]
async fn heatmap_rejects_unknown_metrics() {
    let app = app();
    let (status, _) = call(
        &app,
        post(
            "/api/sim/v1/start",
            json!({"num_senders": 8, "send_interval": 1}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&app, post("/api/sim/v1/step", json!({"ticks": 50}))).await;
    assert_eq!(status, StatusCode::OK);

    for metric in ["dropped", "bogus"] {
        let (status, body) = call(&app, get(&format!("/api/sim/v1/heatmap?metric={metric}"))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{metric}: {body}");
        let error = error_text(&body);
        for known in ["max_queue_depth", "packets_forwarded", "packets_dropped"] {
            assert!(error.contains(known), "{metric}: {body}");
        }
    }

    let (status, body) = call(&app, get("/api/sim/v1/heatmap?metric=packets_dropped")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["metric"], "packets_dropped");
    let entries = body["entries"].as_array().unwrap();
    let hottest = entries
        .iter()
        .find(|entry| entry["value"] == 1.0)
        .unwrap_or_else(|| panic!("no vertex dropped anything: {body}"));
    let mut most_drops = 0;
    let mut hottest_drops = None;
    for entry in entries.iter().filter(|entry| entry["value"] != 0.0) {
        let path = entry["path"].as_str().unwrap();
        let encoded = percent_encode(path);
        let (status, stats) = call(&app, get(&format!("/api/sim/v1/stats/{encoded}"))).await;
        assert_eq!(status, StatusCode::OK, "{path}: {stats}");
        let drops = stats["packets_dropped"].as_u64().unwrap();
        most_drops = most_drops.max(drops);
        if entry["vertex_idx"] == hottest["vertex_idx"] {
            hottest_drops = Some(drops);
        }
    }
    assert!(most_drops > 0);
    assert_eq!(hottest_drops, Some(most_drops), "{hottest}");

    let (status, body) = call(&app, get("/api/sim/v1/aggregate?by=row")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let error = error_text(&body);
    assert!(
        error.contains("row") && error.contains("tier") && error.contains("placement"),
        "{body}"
    );
}

#[tokio::test]
async fn requests_without_a_simulation_conflict() {
    let app = app();
    for request in [
        post("/api/sim/v1/stop", json!(null)),
        post("/api/sim/v1/pause", json!(null)),
        post("/api/sim/v1/resume", json!(null)),
        post("/api/sim/v1/step", json!({"ticks": 1})),
        get("/api/sim/v1/heatmap"),
        get("/api/sim/v1/stats/x"),
        get("/api/sim/v1/aggregate"),
        get("/api/sim/v1/timeseries?vertex=0"),
    ] {
        let uri = request.uri().clone();
        let (status, body) = call(&app, request).await;
        assert_eq!(status, StatusCode::CONFLICT, "{uri}: {body}");
        error_text(&body);
    }
    assert_inactive(&app).await;
}

/// Malformed requests are 400 with a JSON error whether or not a simulation is
/// active: the stats path extractor maps its rejection to `{"error"}`, and the
/// timeseries query is parsed before the simulation lock (RT-ARCH-756 review).
#[tokio::test]
async fn malformed_requests_are_bad_requests_with_json_errors() {
    let app = app();
    for active in [false, true] {
        if active {
            let (status, _) = call(&app, post("/api/sim/v1/start", json!({}))).await;
            assert_eq!(status, StatusCode::OK);
        }
        for uri in [
            "/api/sim/v1/stats/%FF",
            "/api/sim/v1/timeseries?vertex=x",
            "/api/sim/v1/timeseries",
        ] {
            let (status, body) = call(&app, get(uri)).await;
            assert_eq!(
                status,
                StatusCode::BAD_REQUEST,
                "active={active} {uri}: {body}"
            );
            error_text(&body);
        }
    }
}

#[tokio::test]
async fn unknown_vertices_are_not_found() {
    let app = app();
    let (status, _) = call(&app, post("/api/sim/v1/start", json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    for uri in [
        "/api/sim/v1/stats/no-such-vertex",
        "/api/sim/v1/timeseries?vertex=99999",
    ] {
        let (status, body) = call(&app, get(uri)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
        error_text(&body);
    }
}

#[test]
fn step_runs_off_the_async_executor() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let app = app();
        let (status, _) = call(&app, post("/api/sim/v1/start", json!({}))).await;
        assert_eq!(status, StatusCode::OK);

        let mut step = Box::pin(
            app.clone()
                .oneshot(post("/api/sim/v1/step", json!({"ticks": 1000}))),
        );
        let mut context = Context::from_waker(Waker::noop());
        assert!(
            step.as_mut().poll(&mut context).is_pending(),
            "a 1000-tick step completed inside the first executor poll"
        );
        let response = step.await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["tick"], 1000, "{body}");

        for ticks in [0, 1001] {
            let (status, body) =
                call(&app, post("/api/sim/v1/step", json!({"ticks": ticks}))).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{ticks}: {body}");
        }
        let (_, body) = call(&app, get("/api/sim/v1/status")).await;
        assert_eq!(body["tick"], 1000, "{body}");
    });
}

#[tokio::test]
async fn step_honours_duration_and_stop() {
    let app = app();
    let (status, body) = call(
        &app,
        post("/api/sim/v1/start", json!({"duration_ticks": 30})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["duration_ticks"], 30, "{body}");

    let (status, body) = call(&app, post("/api/sim/v1/step", json!({"ticks": 20}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (body["tick"].clone(), body["running"].clone()),
        (json!(20), json!(true))
    );

    let (status, body) = call(&app, post("/api/sim/v1/step", json!({"ticks": 20}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(error_text(&body).contains("10"), "{body}");
    let (_, body) = call(&app, get("/api/sim/v1/status")).await;
    assert_eq!(body["tick"], 20, "{body}");

    let (status, body) = call(&app, post("/api/sim/v1/step", json!({"ticks": 10}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (body["tick"].clone(), body["running"].clone()),
        (json!(30), json!(false))
    );
    let (status, body) = call(&app, post("/api/sim/v1/step", json!({"ticks": 1}))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, body) = call(&app, post("/api/sim/v1/start", json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["duration_ticks"], Value::Null, "{body}");
    let (status, body) = call(&app, post("/api/sim/v1/step", json!({"ticks": 5}))).await;
    assert_eq!((status, body["tick"].clone()), (StatusCode::OK, json!(5)));
    let (status, body) = call(&app, post("/api/sim/v1/stop", json!(null))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["running"], false, "{body}");
    let (status, body) = call(&app, post("/api/sim/v1/step", json!({"ticks": 1}))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (_, body) = call(&app, get("/api/sim/v1/status")).await;
    assert_eq!(body["tick"], 5, "{body}");
}

/// XIAO retest (RT-ARCH-779): a simulation is running, paused or stopped.
/// Pause and resume toggle running and paused; step advances a running or
/// paused simulation and leaves its state unchanged; stop (or reaching
/// `duration_ticks`) is final, and then step, pause and resume answer 409.
#[tokio::test]
async fn pause_resume_and_step_follow_the_state_machine() {
    let app = app();
    let state = |body: &Value| (body["state"].clone(), body["running"].clone());
    let (status, body) = call(&app, post("/api/sim/v1/start", json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state(&body), (json!("running"), json!(true)), "{body}");

    let (status, body) = call(&app, post("/api/sim/v1/pause", json!(null))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(state(&body), (json!("paused"), json!(false)), "{body}");
    let (status, body) = call(&app, post("/api/sim/v1/step", json!({"ticks": 3}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tick"], 3, "{body}");
    assert_eq!(state(&body), (json!("paused"), json!(false)), "{body}");
    let (status, body) = call(&app, post("/api/sim/v1/pause", json!(null))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, body) = call(&app, post("/api/sim/v1/resume", json!(null))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(state(&body), (json!("running"), json!(true)), "{body}");
    let (status, body) = call(&app, post("/api/sim/v1/resume", json!(null))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, body) = call(&app, post("/api/sim/v1/stop", json!(null))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state(&body), (json!("stopped"), json!(false)), "{body}");
    for request in [
        post("/api/sim/v1/step", json!({"ticks": 1})),
        post("/api/sim/v1/pause", json!(null)),
        post("/api/sim/v1/resume", json!(null)),
    ] {
        let uri = request.uri().clone();
        let (status, body) = call(&app, request).await;
        assert_eq!(status, StatusCode::CONFLICT, "{uri}: {body}");
        assert!(error_text(&body).contains("stopped"), "{uri}: {body}");
    }
    let (_, body) = call(&app, get("/api/sim/v1/status")).await;
    assert_eq!(
        (body["tick"].clone(), body["state"].clone()),
        (json!(3), json!("stopped"))
    );
}

#[tokio::test]
async fn start_rejects_empty_or_zero_size_runs() {
    let app = app();
    for field in ["packet_size", "send_interval", "num_senders"] {
        let (status, body) = call(&app, post("/api/sim/v1/start", json!({ field: 0 }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}: {body}");
        assert!(error_text(&body).contains(field), "{field}: {body}");
        assert_inactive(&app).await;
    }
}

#[tokio::test]
async fn start_reports_senders_and_rejects_non_endpoints() {
    let app = app();
    let (status, body) = call(&app, post("/api/sim/v1/start", json!({"num_senders": 20}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["senders"], 7, "every other NIC sends: {body}");
    let (_, body) = call(&app, get("/api/sim/v1/status")).await;
    assert_eq!(body["senders"], 7, "{body}");

    let graph = native_graph("minimal-leaf-spine");
    let leaf_port = (0..graph.num_vertices() as u32)
        .find(|&v| graph.vertex(v).unwrap().node_type() == fabric_graph::NodeType::LeafPort)
        .unwrap();
    let (status, body) = call(
        &app,
        post("/api/sim/v1/start", json!({"target_vertex": leaf_port})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let error = error_text(&body);
    assert!(
        error.contains(&leaf_port.to_string()) && error.contains("LeafPort"),
        "{body}"
    );
}

/// RT-ARCH-756: minimal-leaf-spine has no typed rack; placement aggregation
/// groups by owning device, and tier groups follow persisted switch tiers.
#[tokio::test]
async fn aggregate_by_placement_works_without_racks() {
    let app = app();
    let (status, _) = call(&app, post("/api/sim/v1/start", json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&app, post("/api/sim/v1/step", json!({"ticks": 20}))).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(&app, get("/api/sim/v1/aggregate?by=placement")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let groups = body.as_array().unwrap_or_else(|| panic!("{body}"));
    assert!(groups.len() > 1, "{body}");
    let vertices: u64 = groups
        .iter()
        .map(|group| group["vertex_count"].as_u64().unwrap())
        .sum();
    let (_, status_body) = call(&app, get("/api/sim/v1/status")).await;
    assert_eq!(vertices, status_body["num_vertices"].as_u64().unwrap());

    let (status, body) = call(&app, get("/api/sim/v1/aggregate?by=tier")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let names: Vec<&str> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["group"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"endpoint"), "{names:?}");
    assert!(
        names.iter().any(|name| name.starts_with("tier:")),
        "{names:?}"
    );

    let (status, body) = call(&app, get("/api/sim/v1/aggregate?by=rack")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(error_text(&body).contains("placement"), "{body}");
}
