//! `view` on a sealed term model (RT-ARCH-833 piece R4c), in process.
//!
//! The law: on small designs the term entry builds, the flat project and the term project of the
//! same source give two view sessions, and every endpoint of the viewer's router that answers from
//! the model answers the same bytes on both. The router is the one `serve` builds, reached over a
//! loopback socket as `fabric-viewer`'s own `loopback_boundary` tests reach it (no test calls the
//! endpoints in process: `serve` builds the router itself).
use crate::cmd::{
    prepare_view_session, run_design_checks_with_graph, verilog_check_inputs, AuthorityPolicy,
    ViewSession,
};
use crate::term_graph::{MODEL_FILE, SEAL_FILE};
use crate::term_graph_tests::{
    copy_dir, design, dimension, formulas, seal_of, term_project, words, SMALL,
};
use serde_json::{json, Value};
use std::path::Path;

/// The hyperscale-2gw fixture staged at 2 halls, 2 floors, 2 spine halls and 2 rows of 2 racks: a
/// design that builds both ways and has internal components (node racks of computers and NVLink
/// switch trays).
pub(crate) fn small_2gw() -> (tempfile::TempDir, std::path::PathBuf) {
    small_2gw_with_halls(2)
}

/// The same staging with `halls` halls: the fixture turns the halls from the fourth on by 180
/// degrees (its hot and cold aisles), so four halls give a design with rotated frames.
pub(crate) fn small_2gw_with_halls(halls: u32) -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/hyperscale-2gw");
    let dir = root.path().join("two-gw");
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        std::fs::copy(source.join(name), dir.join(name)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = json!({
        "HALLS": halls, "FLOORS": 2, "SPINE_HALLS": 2, "ROWS_PER_HALL": 2, "RACKS_PER_ROW": 2,
        "FLOOR_SCOPE": 0, "SPINE_FACES": 128
    });
    manifest["resource_budgets"] = json!({
        "constraint_seconds": 1800,
        "constraint_commands": 50000000,
        "constraint_memory_bytes": 34359738368u64
    });
    std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();
    (root, dir.join("design.json"))
}

/// A viewer served on a loopback socket from a prepared session. The runtime owns the server task
/// and ends it when the value drops.
struct Served {
    _runtime: tokio::runtime::Runtime,
    base: String,
    _session: tempfile::TempDir,
    _oracle_graph: Option<tempfile::TempDir>,
    /// One client for every request: a client builds its TLS configuration and a thread when it is
    /// made, which a client per call repeated on every request (RT-ARCH-909).
    client: reqwest::blocking::Client,
}

fn serve(session: ViewSession) -> Served {
    serve_with_graph(session, None)
}

fn serve_with_graph(session: ViewSession, oracle_graph: Option<tempfile::TempDir>) -> Served {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("session.json");
    let config = fabric_viewer::server::ViewerServerConfig {
        session_file: Some(file.clone()),
        expanded_fabric: session.expanded_fabric,
        reachability_scope: session.reachability_scope,
        persisted_graph: session.persisted_graph,
        term: session.term,
        ..Default::default()
    };
    let task = runtime.spawn(fabric_viewer::server::serve(config));
    for _ in 0..1500 {
        assert!(
            !task.is_finished(),
            "the viewer server exited before readiness"
        );
        if let Ok(bytes) = std::fs::read(&file) {
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            return Served {
                _runtime: runtime,
                base: value["api_url"].as_str().unwrap().to_owned(),
                _session: directory,
                _oracle_graph: oracle_graph,
                client: reqwest::blocking::Client::new(),
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the viewer server did not publish its session handoff");
}

fn expanded_graph_dir(
    term_dir: &Path,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    fabric_model::FabricDef,
    fabric_graph::FabricGraph,
) {
    let (_, stored) = crate::term_graph::load_model_pair(term_dir, "viewer graph oracle").unwrap();
    let fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
    let (tmp, graph) = crate::cmd::build_validation_graph(&fabric, scope, None).unwrap();
    let graph_path = tmp.path().join("validate.graph");
    (tmp, graph_path, fabric, graph)
}

fn expanded_oracle_session(
    term_dir: &Path,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    fabric_model::FabricDef,
    ViewSession,
) {
    let (_, stored) = crate::term_graph::load_model_pair(term_dir, "viewer oracle").unwrap();
    let fabric = stored.flat_view().unwrap().fabric;
    let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
    let (tmp, graph) = crate::cmd::build_validation_graph(&fabric, scope.clone(), None).unwrap();
    let graph_path = tmp.path().join("validate.graph");
    let persisted = fabric_viewer::state::PersistedGraph {
        graph: std::sync::Arc::new(graph),
        connections: fabric.connections.clone(),
        reachability_scope: scope.clone(),
    };
    let session = ViewSession {
        expanded_fabric: Some(fabric.clone()),
        system_model_path: None,
        reachability_scope: Some(scope),
        persisted_graph: Some(persisted),
        term: None,
    };
    (tmp, graph_path, fabric, session)
}

fn serve_expanded_oracle_with_fabric(term_dir: &Path) -> (fabric_model::FabricDef, Served) {
    let (tmp, _graph_path, fabric, session) = expanded_oracle_session(term_dir);
    (fabric, serve_with_graph(session, Some(tmp)))
}

fn serve_expanded_oracle(term_dir: &Path) -> Served {
    serve_expanded_oracle_with_fabric(term_dir).1
}

/// One answer: the status, the content type and the body bytes.
#[derive(PartialEq, Eq, Debug, Clone)]
struct Answer {
    status: u16,
    content_type: Option<String>,
    body: Vec<u8>,
}

impl Served {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> Answer {
        let url = format!("{}{path}", self.base);
        let request = match method {
            "GET" => self.client.get(url),
            _ => self
                .client
                .post(url)
                .json(&body.expect("a POST has a body")),
        };
        let response = request.send().unwrap_or_else(|e| panic!("{path}: {e}"));
        Answer {
            status: response.status().as_u16(),
            content_type: response
                .headers()
                .get("content-type")
                .map(|v| v.to_str().unwrap().to_owned()),
            body: response.bytes().unwrap().to_vec(),
        }
    }

    fn json(&self, path: &str) -> Value {
        let answer = self.call("GET", path, None);
        assert_eq!(
            answer.status,
            200,
            "{path}: {}",
            String::from_utf8_lossy(&answer.body)
        );
        serde_json::from_slice(&answer.body).unwrap()
    }
}

fn encoded(segment: &str) -> String {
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

/// The requests of a design, chosen from the design (one switch, one compute node, one panel, one
/// pair of hosts with a path, one cable cut, the root and one inner node of the hierarchy), with
/// the parameters read from the fabric of the term session and the flat session's logical links.
fn requests(
    fabric: &fabric_model::FabricDef,
    flat: &Served,
) -> Vec<(&'static str, String, Option<Value>)> {
    let switches: Vec<&fabric_model::SwitchDef> = fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|g| &g.switches))
        .collect();
    let computes: Vec<&fabric_model::ComputeDef> = fabric
        .computes
        .iter()
        .chain(fabric.groups.iter().flat_map(|g| &g.computes))
        .collect();
    let switch = &switches[0].path;
    let compute = &computes[0].path;
    let panel = fabric.panels.first().map_or("no-such-panel", |p| &p.id);
    let cable = fabric
        .connections
        .iter()
        .find_map(|c| c.segment_cable_ids.first().cloned())
        .expect("a connection with a public cable id");
    let root = fabric
        .graph_hierarchy
        .iter()
        .find(|n| n.parent_path.is_none())
        .expect("a hierarchy root");
    let inner = fabric
        .graph_hierarchy
        .iter()
        .find(|n| {
            n.parent_path.is_some()
                && fabric
                    .graph_hierarchy
                    .iter()
                    .any(|c| c.parent_path.as_deref() == Some(n.path.as_str()))
        })
        .unwrap_or(root);
    let logical = flat.json("/api/logical");
    let link = logical["links"][0]["id"]
        .as_str()
        .expect("a logical link id")
        .to_owned();
    // A pair of host ports with a path between them: the first port each of the first and the
    // last compute node has on a connection (the path endpoint is a port path: a device path is
    // refused with 422, which is what the first form of this search asked 10,296 times on the
    // two-hall staging, one routing view built per refusal; RT-ARCH-909). The flat session has to
    // answer it, and the same pair is asked of the term session.
    let port_of = |c: &fabric_model::ComputeDef| {
        let prefix = format!("{}/", c.path);
        fabric
            .connections
            .iter()
            .flat_map(|k| [&k.src_path, &k.dst_path])
            .find(|p| p.starts_with(&prefix))
            .cloned()
            .unwrap_or_else(|| panic!("{}: a port on a connection", c.path))
    };
    let path = format!(
        "/api/path?from={}&to={}",
        encoded(&port_of(computes[0])),
        encoded(&port_of(computes[computes.len() - 1]))
    );
    let t = std::time::Instant::now();
    let answer = flat.call("GET", &path, None);
    eprintln!(
        "view_timing path {path}: flat {:.2}s",
        t.elapsed().as_secs_f64()
    );
    assert_eq!(
        answer.status,
        200,
        "{path}: {}",
        String::from_utf8_lossy(&answer.body)
    );
    vec![
        ("healthz", "/healthz".into(), None),
        ("readyz", "/readyz".into(), None),
        ("mode", "/api/mode".into(), None),
        ("bootstrap", "/api/bootstrap".into(), None),
        ("fabric", "/api/fabric".into(), None),
        ("fabric base", "/api/fabric/base".into(), None),
        ("fabric cables", "/api/fabric/cables".into(), None),
        ("layout", "/api/layout".into(), None),
        ("packed base", "/api/packed/base".into(), None),
        ("packed cables", "/api/packed/cables".into(), None),
        ("packed arrow", "/api/packed/cables.arrow".into(), None),
        (
            "packed positions",
            "/api/packed/cables/positions".into(),
            Some(json!({"cable_ids": [cable.clone(), "no-such-cable"]})),
        ),
        ("packed hall 0", "/api/packed/cables/hall/0".into(), None),
        (
            "detail device",
            format!("/api/detail?kind=device&address={}", encoded(switch)),
            None,
        ),
        (
            "detail cable",
            format!("/api/detail?kind=cable&address={}", encoded(&cable)),
            None,
        ),
        (
            "hierarchy root",
            format!("/api/hierarchy/children?path={}", encoded(&root.path)),
            None,
        ),
        (
            "hierarchy inner",
            format!("/api/hierarchy/children?path={}", encoded(&inner.path)),
            None,
        ),
        ("logical", "/api/logical".into(), None),
        (
            "logical link",
            format!("/api/logical/link/{}", encoded(&link)),
            None,
        ),
        ("panel", format!("/api/panel/{}", encoded(panel)), None),
        (
            "switch detail",
            format!("/api/switch-detail?path={}", encoded(switch)),
            None,
        ),
        ("switch", format!("/api/switch/{}", encoded(switch)), None),
        (
            "compute",
            format!("/api/compute/{}", encoded(compute)),
            None,
        ),
        ("path", path, None),
        (
            "cable cut",
            "/api/simulate/cable-cut".into(),
            Some(json!({"cable_id": cable})),
        ),
        ("drift", "/api/drift".into(), None),
        ("sim status", "/api/sim/v1/status".into(), None),
        ("unknown api route", "/api/no-such-route".into(), None),
    ]
}

/// The one place that lists what may differ between the two sessions, and why. No answer names
/// the saved form (no path, no digest of the model file). The one field that differs is
/// `session` of the hierarchy answers: a navigation token the viewer mints at random for each
/// process (`new_navigation_session`), different even between two sessions of the same project.
/// Anything else that differs is a failure.
const SESSION_FIELDS: [&str; 1] = ["session"];

fn strip_session_fields(answer: &mut Answer) {
    if answer.content_type.as_deref() != Some("application/json") {
        return;
    }
    let mut value: Value = serde_json::from_slice(&answer.body).unwrap();
    fn remove(value: &mut Value, fields: &[&str]) {
        match value {
            Value::Object(map) => {
                for field in fields {
                    map.remove(*field);
                }
                map.values_mut().for_each(|v| remove(v, fields));
            }
            Value::Array(items) => items.iter_mut().for_each(|v| remove(v, fields)),
            _ => {}
        }
    }
    remove(&mut value, &SESSION_FIELDS);
    answer.body = serde_json::to_vec(&value).unwrap();
}

fn viewer_work() -> [usize; 3] {
    [
        fabric_engine::model_store::flat_expansions_started(),
        fabric_engine::graph_lowerings_in_process(),
        fabric_engine::build::expand::placement_listings_in_process(),
    ]
}

fn saved_report_matches_graph(
    name: &str,
    flat_dir: &Path,
    scope: fabric_graph::ReachabilityScopeContract,
    fabric: &fabric_model::FabricDef,
    disclosures: &fabric_model::disclosures::ProducerDisclosures,
    checks: &[Value],
) {
    let report = run_design_checks_with_graph(
        verilog_check_inputs(fabric, disclosures),
        None,
        fabric_graph::FabricGraph::open(flat_dir).unwrap(),
        scope,
    )
    .unwrap()
    .report;
    assert!(report.passed(), "{name}");
    assert_eq!(
        serde_json::to_value(checks).unwrap(),
        serde_json::to_value(report.checks()).unwrap(),
        "{name}: ordered validation findings"
    );
}

fn compare_sessions(name: &str, term_dir: &Path) {
    let t = std::time::Instant::now();
    let (graph_tmp, graph_dir, wire_oracle, flat_session) = expanded_oracle_session(term_dir);
    eprintln!(
        "view_timing {name}: prepare flat session {:.2}s",
        t.elapsed().as_secs_f64()
    );
    let (_, stored) = crate::term_graph::load_model_pair(term_dir, "viewer test").unwrap();

    assert!(stored.instances > 1, "{name}");
    let term_scope = fabric_engine::native_reachability_scope_contract(&wire_oracle).unwrap();
    assert_eq!(
        flat_session.reachability_scope.as_ref(),
        Some(&term_scope),
        "{name}"
    );
    let flat_connections = &flat_session.persisted_graph.as_ref().unwrap().connections;
    assert!(!flat_connections.is_empty(), "{name}");
    assert_eq!(
        serde_json::to_value(flat_connections).unwrap(),
        serde_json::to_value(&wire_oracle.connections).unwrap(),
        "{name}: connections",
    );
    assert!(stored.producer.contains_key("optical_budgets"), "{name}");
    let term_producer = stored.disclosures().unwrap();
    assert_eq!(
        term_producer,
        fabric_model::disclosures::ProducerDisclosures::default(),
        "{name}"
    );
    // Reuse the independent lowered GraphIR and compare the actual rows
    // which the viewer admits, including each complete finding.
    saved_report_matches_graph(
        name,
        &graph_dir,
        flat_session.reachability_scope.clone().unwrap(),
        &wire_oracle,
        &term_producer,
        &stored.checks,
    );
    drop(stored);
    let before = viewer_work();
    assert!(
        before.into_iter().all(|n| n > 0),
        "{name}: the independent setup must move all counters: {before:?}"
    );
    let t = std::time::Instant::now();
    let term_session = prepare_view_session(term_dir, None).unwrap();
    eprintln!(
        "view_timing {name}: prepare term session {:.2}s",
        t.elapsed().as_secs_f64()
    );
    assert!(term_session.term.is_some(), "{name}");
    assert!(term_session.expanded_fabric.is_none(), "{name}");
    assert!(term_session.persisted_graph.is_none(), "{name}");
    // Every endpoint of the router.
    let t = std::time::Instant::now();
    let (flat, term) = (
        serve_with_graph(flat_session, Some(graph_tmp)),
        serve(term_session),
    );
    eprintln!(
        "view_timing {name}: serve both {:.2}s",
        t.elapsed().as_secs_f64()
    );
    let t = std::time::Instant::now();
    let requests = requests(&wire_oracle, &flat);
    eprintln!(
        "view_timing {name}: choose requests {:.2}s",
        t.elapsed().as_secs_f64()
    );
    let mut compared = 0;
    for (label, uri, body) in requests {
        let method = if body.is_some() { "POST" } else { "GET" };
        let t = std::time::Instant::now();
        let mut a = flat.call(method, &uri, body.clone());
        let flat_s = t.elapsed().as_secs_f64();
        let t = std::time::Instant::now();
        let mut b = if label == "logical link" {
            assert_eq!(a.status, 200, "{name}: archived {uri}");
            let link: Value = serde_json::from_slice(&a.body).unwrap();
            let local = term.json(&format!(
                "/api/logical?scope={}&limit=100000",
                encoded(link["source_device"].as_str().unwrap())
            ));
            let id = local["links"]
                .as_array()
                .unwrap()
                .iter()
                .find(|candidate| candidate["identity"] == link["identity"])
                .unwrap()["id"]
                .as_str()
                .unwrap();
            term.call(method, &format!("/api/logical/link/{}", encoded(id)), body)
        } else {
            term.call(method, &uri, body)
        };
        eprintln!(
            "view_timing {name}: {label} flat {flat_s:.2}s term {:.2}s",
            t.elapsed().as_secs_f64()
        );
        if matches!(label, "fabric" | "packed hall 0") {
            if label == "packed hall 0" {
                check_archived_hall_chunk(&wire_oracle, &flat, &a);
            } else {
                assert_eq!(a.status, 200, "{name}: archived {uri}");
            }
            assert_eq!(b.status, 404, "{name}: {uri}");
            let guidance = if label == "fabric" {
                "removed: read /api/fabric/base, /api/layout and /api/fabric/cables by scope=<address>"
            } else {
                "removed: a hall is a scope, use scope=<address>"
            };
            assert_eq!(b.body, guidance.as_bytes(), "{name}: {uri}");
            compared += 1;
            continue;
        }
        if matches!(label, "packed base" | "packed cables") {
            assert_eq!(a.status, 200, "{name}: archived {uri}");
            assert_eq!(b.status, 200, "{name}: {uri}");
            compare_packed_pages(name, &uri, &flat, &term);
            compared += 1;
            continue;
        }
        if label == "packed arrow" {
            assert_eq!(a.status, 200, "{name}: archived {uri}");
            assert_eq!(b.status, 200, "{name}: {uri}");
            compare_packed_arrow(&a.body, &flat, &term);
            compared += 1;
            continue;
        }
        if label == "packed positions" {
            compare_named_positions(&flat, &a, &b);
            compared += 1;
            continue;
        }
        // Byte-identical bodies are the rule; only a body that differs is read again with the
        // listed session fields removed.
        if a.body != b.body {
            strip_session_fields(&mut a);
            strip_session_fields(&mut b);
        }
        assert_eq!(a.status, b.status, "{name}: {label} ({uri}): status");
        assert_eq!(
            a.content_type, b.content_type,
            "{name}: {label} ({uri}): content type"
        );
        if matches!(label, "fabric base" | "fabric cables" | "layout") {
            let flat_page: Value = serde_json::from_slice(&a.body).unwrap();
            let term_page: Value = serde_json::from_slice(&b.body).unwrap();
            for field in ["format", "scope", "units"] {
                assert_eq!(flat_page[field], term_page[field], "{name}: {uri} {field}");
            }
            assert_eq!(flat_page["page"]["limit"], term_page["page"]["limit"]);
            assert!(flat_page["runs"].as_array().unwrap().is_empty());
            assert!(!term_page["runs"].as_array().unwrap().is_empty());
        }
        match label {
            "fabric base" => compare_scoped_inventory(
                name,
                &uri,
                &[
                    "racks",
                    "panels",
                    "devices",
                    "transceivers",
                    "rack_equipment",
                ],
                &flat,
                &term,
            ),
            "fabric cables" => {
                compare_scoped_inventory(name, &uri, &["connectors", "cables"], &flat, &term)
            }
            "layout" => compare_scoped_inventory(
                name,
                &uri,
                &[
                    "racks",
                    "devices",
                    "panels",
                    "rack_equipment",
                    "unplaced_devices",
                ],
                &flat,
                &term,
            ),
            "logical" => {
                let archived = flat.json("/api/logical?max_links=100000");
                let reference = logical_reference(&archived);
                let page: Value = serde_json::from_slice(&b.body).unwrap();
                assert_eq!(page["total_links"], archived["total_links"], "{name}");
                assert_eq!(
                    page["total_port_links"], archived["total_port_links"],
                    "{name}"
                );
                check_saved_logical_page(&page, &archived, &reference)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            "logical link" => {
                let archived: Value = serde_json::from_slice(&a.body).unwrap();
                let detail: Value = serde_json::from_slice(&b.body).unwrap();
                assert_eq!(
                    comparable_logical_detail(detail),
                    comparable_logical_detail(archived),
                    "{name}"
                );
            }
            _ => assert!(
                a.body == b.body,
                "{name}: {label} ({uri}): the bodies differ ({} and {} bytes)",
                a.body.len(),
                b.body.len()
            ),
        }
        // The answers are real ones, not a pair of refusals.
        if [
            "fabric",
            "fabric base",
            "fabric cables",
            "packed base",
            "packed cables",
            "packed positions",
            "detail device",
            "detail cable",
            "hierarchy root",
            "layout",
            "logical",
            "logical link",
            "switch detail",
            "switch",
            "compute",
            "path",
            "cable cut",
            "drift",
            "sim status",
        ]
        .contains(&label)
        {
            assert_eq!(b.status, 200, "{name}: {label} ({uri})");
        }
        compared += 1;
    }
    assert!(compared >= 25, "{name}: {compared}");
    // Neither the derived graph session nor the term session serves a separate system-model JSON.
    assert_eq!(
        flat.call("GET", "/api/system-model", None).status,
        404,
        "{name}"
    );
    assert_eq!(
        term.call("GET", "/api/system-model", None).status,
        404,
        "{name}"
    );
    // The answers are real ones, not a pair of refusals.
    let base = term.json("/api/fabric/base");
    assert!(!base.as_object().unwrap().is_empty(), "{name}");
    assert_eq!(
        term.call("GET", "/api/switch-detail?path=x", None).status,
        404
    );
    compare_hierarchy(name, &wire_oracle, &flat, &term);
    let detail_stride = if name.starts_with("two-gw") { 7 } else { 1 };
    assert!(compare_device_details(name, &wire_oracle, &flat, &term, detail_stride) >= 3);
    assert_eq!(viewer_work(), before, "{name}: flat expansion, GraphIR lowering or placement listing during viewer admission or HTTP reads");
}

/// A legacy hall ordinal exists only for a hall that owns an archived rack.
fn check_archived_hall_chunk(fabric: &fabric_model::FabricDef, flat: &Served, answer: &Answer) {
    use fabric_model::{schema::NodeKind, GraphHierarchyIndex};
    use fabric_viewer::packed::{decode_packed_cable_wire_header, PackedCablePayloadKind};
    use std::collections::BTreeSet;

    let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy).unwrap();
    let expected: BTreeSet<_> = fabric
        .racks
        .iter()
        .filter_map(|rack| hierarchy.ancestor(&rack.id, NodeKind::Hall).unwrap())
        .map(|hall| hall.path.as_str())
        .collect();
    let base = flat.json("/api/packed/base");
    let names = base["string_tables"]["hall_names"].as_array().unwrap();
    let actual: BTreeSet<_> = names.iter().map(|name| name.as_str().unwrap()).collect();
    assert_eq!(actual, expected);
    assert_eq!(names.len(), expected.len());
    if expected.is_empty() {
        assert_eq!(answer.status, 404);
    } else {
        assert_eq!(answer.status, 200);
        assert_eq!(
            answer.content_type.as_deref(),
            Some("application/octet-stream")
        );
        assert_eq!(
            decode_packed_cable_wire_header(&answer.body)
                .unwrap()
                .kind(),
            PackedCablePayloadKind::HallChunk
        );
    }
}

/// Resolve the packed table's page-local columns before comparing to the
/// archived renderer. The decoder intentionally reads the old RTCB bytes.
fn packed_lookup(table: &Value, field: &str, index: &Value) -> Value {
    let index = index.as_f64().unwrap();
    if field == "rows" && index == -1.0 {
        return Value::Null;
    }
    assert!(
        index >= 0.0 && index.fract() == 0.0,
        "invalid {field} index {index}"
    );
    table["string_tables"][field][index as usize].clone()
}

fn packed_base_rows(table: &Value, frame: Frame) -> Vec<((String, String), Value)> {
    let names = &table["string_tables"];
    let mut out = Vec::new();
    let mut record = |family: &str, address: &str, body| {
        out.push(((family.to_owned(), address.to_owned()), body));
    };
    let point =
        |row: &[Value], indices: [usize; 3]| frame.apply(indices.map(|i| row[i].as_f64().unwrap()));
    for (i, row) in table["racks"].as_array().unwrap().iter().enumerate() {
        let address = names["rack_ids"][i].as_str().unwrap();
        if let Some(owned) = table["owned_racks"].as_array() {
            if !owned.iter().any(|id| id.as_str() == Some(address)) {
                continue;
            }
        }
        let [x, _, z] = frame.apply([row[0].as_f64().unwrap(), 0.0, row[1].as_f64().unwrap()]);
        record(
            "rack",
            address,
            json!([
                x,
                z,
                row[2],
                row[3],
                row[4],
                packed_lookup(table, "rows", &row[5]),
                table["rack_position_kinds"][i],
            ]),
        );
    }
    for (family, paths, kinds) in [
        ("devices", "device_paths", "device_position_kinds"),
        ("panels", "panel_ids", "panel_position_kinds"),
    ] {
        for (i, row) in table[family].as_array().unwrap().iter().enumerate() {
            let row = row.as_array().unwrap();
            let device = family == "devices";
            record(
                family,
                names[paths][i].as_str().unwrap(),
                json!([
                    packed_lookup(table, "rack_ids", &row[0]),
                    point(row, [1, 2, 3]),
                    device.then(|| packed_lookup(table, "device_types", &row[4])),
                    device.then(|| &row[5]),
                    table[kinds][i],
                ]),
            );
        }
    }
    for (family, address_field) in [
        ("rack_equipment", "path"),
        ("unplaced_devices", "path"),
        ("unplaced_panels", "id"),
        ("unplaced_cables", "id"),
    ] {
        for row in table[family].as_array().unwrap() {
            record(
                family,
                row[address_field].as_str().unwrap(),
                composed(row.clone(), &frame),
            );
        }
    }
    out
}

fn packed_pages(term: &Served, endpoint: &str, mut consume: impl FnMut(&str, &Value)) {
    let mut scopes = vec![String::new()];
    while let Some(scope) = scopes.pop() {
        let request = format!("{endpoint}?scope={}&limit=128", encoded(&scope));
        let mut uri = request.clone();
        loop {
            let page = term.json(&uri);
            assert_eq!(page["scope"], scope);
            if uri == request {
                scopes.extend(run_scopes(&page));
            }
            consume(&uri, &page);
            let Some(next) = page["page"]["next_cursor"].as_str() else {
                break;
            };
            uri = format!("{request}&cursor={}", encoded(next));
        }
    }
}

fn packed_cable_rows(
    bytes: &[u8],
    owners: &Value,
    frame: Frame,
) -> (std::collections::BTreeMap<String, Value>, Vec<Value>) {
    use fabric_viewer::packed::{
        decode_packed_cable_ids, decode_packed_cable_optional_columns,
        decode_packed_cable_wire_header,
    };
    let header = decode_packed_cable_wire_header(bytes).unwrap();
    let ids = decode_packed_cable_ids(bytes, &header).unwrap();
    let (cross_x, weight) = decode_packed_cable_optional_columns(bytes, &header).unwrap();
    let offsets = header.section_offsets();
    let word = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let end = |index: u32| {
        let at = offsets.connectors + 24 * index as usize;
        let rack = json!(word(at + 12));
        let owner = json!(word(at + 20));
        let kind = bytes[at + 16];
        let coordinates =
            frame.apply([0, 4, 8].map(|shift| f32::from_bits(word(at + shift)) as f64));
        json!([
            coordinates,
            packed_lookup(owners, "rack_ids", &rack),
            kind,
            packed_lookup(
                owners,
                if kind == 0 {
                    "device_paths"
                } else {
                    "panel_ids"
                },
                &owner
            ),
        ])
    };
    let peers = (0..header.num_panel_peers())
        .map(|i| {
            let at = offsets.panel_peers + 8 * i;
            json!([end(word(at)), end(word(at + 4))])
        })
        .collect();
    let cables = ids
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            let at = offsets.cables + 16 * i;
            let length = u64::from_le_bytes(bytes[at + 8..at + 16].try_into().unwrap());
            let row = json!([
                end(word(at)),
                end(word(at + 4)),
                length,
                bytes[offsets.segment_types + i],
                cross_x[i].map(|x| frame.apply([x as f64, 0.0, 0.0])[0]),
                weight[i],
            ]);
            (id, row)
        })
        .collect();
    (cables, peers)
}

fn compare_packed_pages(name: &str, endpoint: &str, flat: &Served, term: &Served) {
    let flat_base = flat.json("/api/packed/base");
    let identity = Frame {
        offset: [0.0; 3],
        rotation_udeg: 0,
    };
    if endpoint.ends_with("/base") {
        let expected: std::collections::BTreeMap<_, _> =
            packed_base_rows(&flat_base, identity).into_iter().collect();
        let mut actual = std::collections::BTreeMap::new();
        packed_pages(term, endpoint, |_, page| {
            let scope = page["scope"].as_str().unwrap();
            for ((family, path), row) in
                packed_base_rows(&page["records"], Frame::of(&page["frame"]))
            {
                let address = match (scope.is_empty(), path.is_empty()) {
                    (true, _) => path,
                    (false, true) => scope.to_owned(),
                    (false, false) => format!("{scope}/{path}"),
                };
                let key = (family, address);
                assert!(
                    actual
                        .insert(key.clone(), (scope.to_owned(), row))
                        .is_none(),
                    "{name}: duplicate {key:?}"
                );
            }
        });
        assert_eq!(actual.len(), expected.len(), "{name}: packed base count");
        for (key, mut want) in expected {
            let (scope, got) = &actual[&key];
            fabric_viewer::term_scope::relative(&mut want, scope);
            assert!(
                same(&want, got),
                "{name}: packed base {key:?}: {want} versus {got}"
            );
        }
        return;
    }
    let legacy = flat.call("GET", endpoint, None);
    assert_eq!(legacy.status, 200, "{name}: legacy {endpoint}");
    let (expected, mut expected_peers) = packed_cable_rows(&legacy.body, &flat_base, identity);
    let mut actual_peers = Vec::new();
    let mut actual = std::collections::BTreeMap::new();
    packed_pages(term, endpoint, |uri, page| {
        let binary = term
            .client
            .get(format!("{}{uri}", term.base))
            .header("Accept", "application/octet-stream")
            .send()
            .unwrap()
            .error_for_status()
            .unwrap();
        let records = &page["records"];
        assert_eq!(
            binary.headers()["X-CompuTwin-Scope"],
            page["scope"].as_str().unwrap()
        );
        assert_eq!(
            binary
                .headers()
                .get("X-CompuTwin-Next-Cursor")
                .map(|v| v.to_str().unwrap()),
            page["page"]["next_cursor"].as_str()
        );
        let bytes = binary.bytes().unwrap();
        let wire = fabric_viewer::packed::decode_packed_cable_wire_header(&bytes).unwrap();
        assert_eq!(
            json!(fabric_viewer::packed::decode_packed_cable_ids(&bytes, &wire).unwrap()),
            records["cable_ids"]
        );
        assert_eq!(
            wire.num_connectors(),
            records["connector_addresses"].as_array().unwrap().len()
        );
        assert_eq!(
            wire.num_panel_peers(),
            records["panel_peers"].as_array().unwrap().len()
        );
        let (cables, mut peers) = packed_cable_rows(&bytes, records, Frame::of(&page["frame"]));
        actual_peers.append(&mut peers);
        for (id, row) in cables {
            assert!(
                actual.insert(id.clone(), row).is_none(),
                "{name}: duplicate {id}"
            );
        }
    });
    expected_peers.sort_by_key(Value::to_string);
    actual_peers.sort_by_key(Value::to_string);
    assert!(
        same(&json!(expected_peers), &json!(actual_peers)),
        "{name}: packed panel peers"
    );
    assert_eq!(actual.len(), expected.len(), "{name}: packed cable count");
    for (id, want) in expected {
        let got = &actual[&id];
        assert!(
            same(&want, got),
            "{name}: packed cable {id}: {want} versus {got}"
        );
    }
}

fn packed_arrow_projection(bytes: &[u8]) -> Value {
    use arrow::{
        array::{
            Array, Float32Array, Int32Array, StringArray, UInt32Array, UInt64Array, UInt8Array,
        },
        ipc::reader::FileReader,
        record_batch::RecordBatch,
    };
    fn column<'a, T: Array + 'static>(batch: &'a RecordBatch, name: &str) -> &'a T {
        batch
            .column_by_name(name)
            .unwrap()
            .as_any()
            .downcast_ref()
            .unwrap()
    }
    let mut start = 12;
    let mut read = |offset| {
        let length = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let mut table =
            FileReader::try_new(std::io::Cursor::new(&bytes[start..start + length]), None).unwrap();
        start += length;
        let batch = table.next().unwrap().unwrap();
        assert!(table.next().is_none());
        batch
    };
    let connectors = read(0);
    let cables = read(4);
    let peers = read(8);
    assert_eq!(start, bytes.len());
    let point = |batch, name, i| column::<Float32Array>(batch, name).value(i);
    let number = |batch, name, i| column::<UInt32Array>(batch, name).value(i);
    let optional = |name| {
        let column = column::<Float32Array>(&cables, name);
        (0..column.len())
            .map(|i| (!column.is_null(i)).then(|| column.value(i)))
            .collect::<Vec<_>>()
    };
    for batch in [&connectors, &cables] {
        assert!(column::<Int32Array>(batch, "idx")
            .values()
            .iter()
            .copied()
            .eq(0..batch.num_rows() as i32));
    }
    json!({
        "connectors": (0..connectors.num_rows()).map(|i| (
            point(&connectors, "x", i), point(&connectors, "y", i), point(&connectors, "z", i),
            number(&connectors, "rack_idx", i), column::<UInt8Array>(&connectors, "parent_type").value(i),
            number(&connectors, "parent_idx", i),
        )).collect::<Vec<_>>(),
        "cables": (0..cables.num_rows()).map(|i| (
            number(&cables, "conn_a", i), number(&cables, "conn_b", i),
            column::<UInt64Array>(&cables, "length_nm").value(i),
        )).collect::<Vec<_>>(),
        "cable_ids": (0..cables.num_rows()).map(|i| column::<StringArray>(&cables, "cable_id").value(i)).collect::<Vec<_>>(),
        "cable_segment_type": column::<UInt8Array>(&cables, "segment_type").values().as_ref(),
        "cable_cross_x": optional("cross_x"),
        "cable_weight_kg_per_m": optional("weight_kg_per_m"),
        "panel_peers": (0..peers.num_rows()).map(|i| (
            number(&peers, "front_idx", i), number(&peers, "back_idx", i),
        )).collect::<Vec<_>>(),
    })
}

fn compare_packed_arrow(legacy: &[u8], flat: &Served, term: &Served) {
    let expected = packed_arrow_projection(legacy);
    let rtcb = flat.call("GET", "/api/packed/cables", None);
    assert_eq!(rtcb.status, 200);
    let wire = fabric_viewer::packed::decode_packed_cable_wire_header(&rtcb.body).unwrap();
    let ids = fabric_viewer::packed::decode_packed_cable_ids(&rtcb.body, &wire).unwrap();
    assert_eq!(expected["cable_ids"], json!(ids));
    assert_eq!(
        expected["connectors"].as_array().unwrap().len(),
        wire.num_connectors()
    );
    assert_eq!(
        expected["panel_peers"].as_array().unwrap().len(),
        wire.num_panel_peers()
    );
    let mut cursors = std::collections::BTreeMap::<String, String>::new();
    packed_pages(term, "/api/packed/cables", |_, wire_page| {
        let scope = wire_page["scope"].as_str().unwrap();
        let limit = wire_page["page"]["limit"].as_u64().unwrap().to_string();
        let mut request = term
            .client
            .get(format!("{}/api/packed/cables.arrow", term.base))
            .query(&[("scope", scope), ("limit", limit.as_str())]);
        if let Some(cursor) = cursors.remove(scope) {
            request = request.query(&[("cursor", cursor)]);
        }
        let arrow = request.send().unwrap().error_for_status().unwrap();
        assert_eq!(arrow.headers()["X-CompuTwin-Scope"], scope);
        assert_eq!(arrow.headers()["Content-Type"], "application/octet-stream");
        let next = arrow.headers().get("X-CompuTwin-Next-Cursor");
        assert_eq!(next.is_some(), wire_page["page"]["next_cursor"].is_string());
        if let Some(cursor) = next {
            cursors.insert(scope.to_string(), cursor.to_str().unwrap().to_string());
        }
        let rows = packed_arrow_projection(&arrow.bytes().unwrap());
        for (name, held) in rows.as_object().unwrap() {
            assert_eq!(held, &wire_page["records"][name], "{scope}: Arrow {name}");
        }
    });
    assert!(cursors.is_empty());
}

fn compare_named_positions(flat: &Served, old: &Answer, new: &Answer) {
    assert_eq!(old.status, 200);
    assert_eq!(new.status, 200, "{}", String::from_utf8_lossy(&new.body));
    let base = flat.json("/api/packed/base");
    let mut expected: Value = serde_json::from_slice(&old.body).unwrap();
    for cable in expected["cables"].as_array_mut().unwrap() {
        let fields = cable.as_object_mut().unwrap();
        fields.remove("cable_index").unwrap();
        for (index, address) in [("rack_idx_a", "rack_id_a"), ("rack_idx_b", "rack_id_b")] {
            let index = fields.remove(index).unwrap();
            fields.insert(address.into(), packed_lookup(&base, "rack_ids", &index));
        }
    }
    let actual: Value = serde_json::from_slice(&new.body).unwrap();
    assert_eq!(actual, expected);
}

/// The flat response lists the whole inventory at the root. The term response
/// distributes the same inventory among concrete scopes and reusable terms.
fn compare_scoped_inventory(
    name: &str,
    endpoint: &str,
    families: &[&str],
    flat: &Served,
    term: &Served,
) {
    let expected = pages(flat, endpoint, families, 256);
    let actual = pages(term, endpoint, families, 256);
    assert!(
        !expected.is_empty(),
        "{name} {endpoint}: empty flat inventory"
    );
    for ((family, id), (_, flat_record)) in &expected {
        let (scope, actual_record) = actual
            .get(&(family.clone(), id.clone()))
            .unwrap_or_else(|| panic!("{name} {endpoint}: missing {family} record {id}"));
        let mut expected_record = flat_record.clone();
        fabric_viewer::term_scope::relative(&mut expected_record, scope);
        for field in cable_endpoint_fields(family) {
            expected_record[*field] = flat_record[*field].clone();
        }
        assert!(
            same(actual_record, &expected_record),
            "{name} {endpoint} {family} {id}: {actual_record} vs {expected_record}"
        );
    }
    assert_eq!(
        actual.len(),
        expected.len(),
        "{name} {endpoint}: extra records"
    );
}

#[test]
fn named_cable_cuts_match_the_archived_viewer() {
    let staged = tempfile::tempdir().unwrap();
    let path = stage_logical_design("minimal-leaf-spine", staged.path());
    let (_owner, archive) = term_project(&path);
    staged.close().unwrap();
    assert!(!path.exists());

    let (graph_tmp, _graph_dir, _fabric, session) = expanded_oracle_session(&archive);
    let names: std::collections::BTreeSet<String> = session
        .persisted_graph
        .as_ref()
        .unwrap()
        .connections
        .iter()
        .flat_map(|connection| connection.segment_cable_ids.iter().cloned())
        .collect();
    assert!(names.len() > 1);
    let reference = serve_with_graph(session, Some(graph_tmp));
    let cut = |service: &Served, name: &str| {
        service.call(
            "POST",
            "/api/simulate/cable-cut",
            Some(json!({"cable_id": name})),
        )
    };
    let expected: Vec<_> = names
        .iter()
        .map(|name| {
            let response = cut(&reference, name);
            assert_eq!(response.status, 200, "{name}");
            let counts: Value = serde_json::from_slice(&response.body).unwrap();
            (name, response.body, counts)
        })
        .collect();
    assert!(
        expected.iter().any(|(_, _, counts)| {
            counts["lost_pairs"] == 0 && counts["isolated_vertices"] == 0
        }),
        "a redundant cable cut"
    );
    assert!(
        expected.iter().any(|(_, _, counts)| {
            counts["lost_pairs"].as_u64().unwrap() > 0
                && counts["isolated_vertices"].as_u64().unwrap() > 0
        }),
        "a cut with newly isolated vertices"
    );
    for input in [archive.clone(), archive.join(MODEL_FILE)] {
        let saved = serve(prepare_view_session(&input, None).unwrap());
        for (name, body, _) in &expected {
            let got = cut(&saved, name);
            assert_eq!(
                got.status,
                200,
                "{name}: {}",
                String::from_utf8_lossy(&got.body)
            );
            assert_eq!(&got.body, body, "{name}");
        }
        let missing = cut(&saved, "absent-cable");
        assert_eq!(missing.status, 404);
        assert!(String::from_utf8_lossy(&missing.body).contains("absent-cable"));
    }
}

/// Run an isolated viewer case without placing its nested test harness output in
/// the outer shard's execution receipt. Diagnostic output stays with the parent test.
fn run_isolated_viewer_test(
    name: &str,
    marker: &str,
    value: &str,
    ignored: bool,
) -> Result<(), String> {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .env(marker, value)
        .args(["--exact", name, "--nocapture", "--test-threads=1"]);
    if ignored {
        command.arg("--ignored");
    }
    let output = command.output().map_err(|error| error.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success()
        || !stdout
            .lines()
            .any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;"))
    {
        return Err(format!(
            "{name} ({value}): {}\n{stdout}\n{stderr}",
            output.status
        ));
    }
    eprint!("{stderr}");
    Ok(())
}

#[test]
fn a_missing_isolated_viewer_case_fails_even_if_the_child_exits_successfully() {
    let error = run_isolated_viewer_test(
        "term_view_tests::no_such_viewer_case",
        "COMPUTWIN_STOCK_VIEWER_CHILD",
        "unused",
        true,
    )
    .expect_err("the child matched zero tests");
    assert!(error.contains("0 passed; 0 failed"), "{error}");
}

#[test]
fn every_endpoint_answers_a_term_project_as_it_answers_the_flat_project() {
    // Keep the process counters exclusive to this test, including Tokio's
    // blocking handlers, while other libtest workers run in the outer process.
    const CHILD: &str = "COMPUTWIN_VIEW_CORPUS_CHILD";
    if std::env::var_os(CHILD).is_none() {
        run_isolated_viewer_test(
            "term_view_tests::every_endpoint_answers_a_term_project_as_it_answers_the_flat_project",
            CHILD,
            "1",
            false,
        )
        .unwrap_or_else(|error| panic!("{error}"));
        return;
    }
    let only = std::env::var("COMPUTWIN_VIEW_CORPUS_DESIGN").ok();
    let mut matched = 0;
    for name in SMALL.into_iter().chain(["two-gw (2 halls)"]) {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        matched += 1;
        let (source, path) = if name.starts_with("two-gw") {
            small_2gw()
        } else {
            let source = tempfile::tempdir().unwrap();
            let path = stage_logical_design(name, source.path());
            (source, path)
        };
        let t = std::time::Instant::now();
        let (_term_root, term) = term_project(&path);
        eprintln!(
            "view_timing {name}: term build {:.2}s",
            t.elapsed().as_secs_f64()
        );
        drop(source);
        assert!(!path.exists(), "{name}: source retirement");
        let t = std::time::Instant::now();
        compare_sessions(name, &term);
        eprintln!(
            "view_timing {name}: compare total {:.2}s",
            t.elapsed().as_secs_f64()
        );
    }
    assert!(matched != 0, "no viewer design matched {only:?}");
}

#[test]
fn detached_packet_incast_matches_the_archived_viewer() {
    let staged = tempfile::tempdir().unwrap();
    let source = stage_logical_design("minimal-leaf-spine", staged.path());
    compare_detached_packet_incast(staged, source, "global", None, 7, None);
}

#[test]
fn detached_packet_incast_uses_checked_2gw_placement_queries() {
    let (staged, source) = small_2gw();
    compare_detached_packet_incast(staged, source, "domains:32", None, 8, None);
}

#[test]
fn detached_packet_incast_preserves_authored_c04_domains() {
    let staged = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = "tests/fixtures/verilog/progression/C04";
    let project = staged.path().join(fixture);
    copy_dir(&root.join(fixture), &project);
    let helper = "libraries/topologies/full_bipartite.v";
    let target = staged.path().join(helper);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::copy(root.join(helper), target).unwrap();
    compare_detached_packet_incast(
        staged,
        project.join("design.v"),
        "domains:4",
        Some("nic3"),
        7,
        None,
    );
}

#[test]
fn detached_packet_incast_uses_stock_nvl72_internal_wires() {
    for (name, wires) in [("nvl72-one-rack", 1296), ("nvl72-two-racks", 2592)] {
        let staged = tempfile::tempdir().unwrap();
        let source = stage_logical_design(name, staged.path());
        stage_stock_siblings(design(name).parent().unwrap(), &source);
        compare_detached_packet_incast(staged, source, "domains:4", None, 8, Some(wires));
    }
}

fn compare_detached_packet_incast(
    staged: tempfile::TempDir,
    source: std::path::PathBuf,
    scope: &str,
    sender_port: Option<&str>,
    default_senders: u64,
    authored_wires: Option<usize>,
) {
    let (_term_root, archive) = term_project(&source);
    assert!(seal_of(&archive).graph.is_none());
    drop(staged);
    assert!(!source.exists());

    let flat = serve_expanded_oracle(&archive);
    let term = serve(prepare_view_session(&archive.join(MODEL_FILE), None).unwrap());
    let root = "/api/sim/v1";
    let mut transcript = Vec::new();
    let mut step = |method: &str, suffix: &str, body: Option<Value>, status: u16| {
        let request = format!("{root}/{suffix}");
        let answer = flat.call(method, &request, body.clone());
        assert_eq!(answer.status, status, "{request}: {answer:?}");
        let value: Value = serde_json::from_slice(&answer.body).unwrap();
        transcript.push((method.to_owned(), request, body, answer));
        value
    };
    assert_eq!(step("GET", "status", None, 200)["state"], "inactive");
    let start = step(
        "POST",
        "start",
        Some(
            json!({"routing":"shortest-path", "num_senders":2, "send_interval":8,
            "packet_size":256, "duration_ticks":40}),
        ),
        200,
    );
    assert_eq!(start["senders"], 2);
    let target = start["target_vertex"].as_u64().unwrap();
    assert_eq!(
        step("POST", "pause", Some(json!({})), 200)["state"],
        "paused"
    );
    assert_eq!(
        step("POST", "resume", Some(json!({})), 200)["state"],
        "running"
    );
    assert_eq!(
        step("POST", "step", Some(json!({"ticks":32})), 200)["tick"],
        32
    );
    let heatmap = step("GET", "heatmap?metric=packets_delivered", None, 200);
    let entry = &heatmap["entries"][target as usize];
    let path = entry["path"].as_str().unwrap();
    assert_eq!(entry["vertex_idx"], target);
    let target_stats = step("GET", &format!("stats/{}", encoded(path)), None, 200);
    assert!(target_stats["packets_delivered"].as_u64().unwrap() > 0);
    if let Some(sender_port) = sender_port {
        assert_eq!(path.rsplit_once('/').unwrap().1, sender_port);
        let mut senders = Vec::new();
        for vertex in heatmap["entries"].as_array().unwrap() {
            let path = vertex["path"].as_str().unwrap();
            let port = path.rsplit_once('/').unwrap().1;
            if !port.starts_with("nic") {
                continue;
            }
            let statistics = step("GET", &format!("stats/{}", encoded(path)), None, 200);
            if statistics["packets_generated"].as_u64().unwrap() > 0 {
                senders.push(port);
            }
        }
        assert_eq!(senders, [sender_port; 2]);
    }
    step("GET", &format!("timeseries?vertex={target}"), None, 200);
    for by in ["tier", "placement"] {
        let statistics = step("GET", &format!("aggregate?by={by}"), None, 200);
        let groups = statistics.as_array().unwrap();
        assert!(!groups.is_empty());
        assert!(groups
            .iter()
            .all(|entry| entry["window"] == json!({"start":0,"stop":32})));
        assert!(groups
            .iter()
            .all(|entry| entry["domain"]["reachability_scope"] == scope));
    }
    assert_eq!(
        step("POST", "stop", Some(json!({})), 200)["state"],
        "stopped"
    );
    step("POST", "step", Some(json!({"ticks":1})), 409);
    let default_start = step("POST", "start", Some(json!({})), 200);
    assert_eq!(default_start["routing"], "fat-tree");
    assert_eq!(default_start["target_vertex"], target);
    assert_eq!(default_start["senders"], default_senders);
    step("POST", "step", Some(json!({"ticks":32})), 200);
    let default_stats = step("GET", &format!("stats/{}", encoded(path)), None, 200);
    assert!(default_stats["packets_delivered"].as_u64().unwrap() > 0);
    step("POST", "stop", Some(json!({})), 200);
    step(
        "POST",
        "start",
        Some(json!({"target_vertex":u32::MAX})),
        400,
    );

    for (method, request, body, expected) in transcript {
        let actual = term.call(&method, &request, body);
        assert_eq!(
            actual.status,
            expected.status,
            "{method} {request}: {}",
            String::from_utf8_lossy(&actual.body)
        );
        assert_eq!(actual, expected, "{method} {request}");
    }
    if let Some(wires) = authored_wires {
        let (_graph_tmp, historical, _fabric, _graph) = expanded_graph_dir(&archive);
        check_detached_packet_adjacency(&historical, &archive, wires);
    }
}

fn check_detached_packet_adjacency(historical: &Path, archive: &Path, wires: usize) {
    use fabric_engine::model_store;
    use fabric_graph::{EdgeRelationKind, FabricGraph};
    use fabric_model::normalized::Table;

    let archived = FabricGraph::open(historical).unwrap();
    assert_eq!(
        archived
            .edges()
            .filter(|edge| edge.relation_kind() == EdgeRelationKind::InternalLink)
            .count(),
        wires
    );
    let session = prepare_view_session(&archive.join(MODEL_FILE), None).unwrap();
    let topo = session.term.unwrap().packet_topology().unwrap();
    assert_eq!(topo.num_vertices(), archived.num_vertices());
    for index in 0..archived.num_vertices() as u32 {
        let stored = topo.vertex(index).unwrap();
        let flat = archived.vertex(index).unwrap();
        assert_eq!((stored.path, stored.kind), (flat.path(), flat.node_type()));
        let expected: Vec<_> = archived
            .neighbors_with_edges(index)
            .map(|(other, edge)| (other, archived.edge(edge).unwrap().cable_id()))
            .collect();
        let mut actual = Vec::new();
        topo.visit_neighbors(index, &mut |other, cable, _| actual.push((other, cable)))
            .unwrap();
        assert_eq!(actual, expected, "neighbors of {}", stored.path);
    }

    let seal = seal_of(archive);
    let stored = model_store::read_sealed(&archive.join(MODEL_FILE), &seal).unwrap();
    let first_wire = stored
        .model
        .rows
        .keys()
        .find(|key| key.table == Table::TopoLogicalLinks)
        .unwrap()
        .clone();
    if wires > 1296 {
        let owner = stored
            .model
            .family_path_at(first_wire.term, 0)
            .unwrap()
            .unwrap();
        assert!(stored
            .model
            .family_path_at(first_wire.term, 1)
            .unwrap()
            .is_some());
        let relative = stored.model.rows[&first_wire]["from_port"]
            .as_str()
            .unwrap();
        assert!(relative.starts_with("\u{1}/"));
        let absolutized = fabric_model::normalized::absolutize_str(relative, &owner);
        let mutated = tempfile::tempdir().unwrap();
        copy_dir(archive, mutated.path());
        let sqlite = mutated.path().join(MODEL_FILE);
        let db = rusqlite::Connection::open(&sqlite).unwrap();
        assert_eq!(
            db.execute(
                "update physical_fact set value = json_set(value, '$.from_port', ?1)
                 where term = ?2 and collection = 'internal_topology.logical_links' and key = ?3",
                rusqlite::params![absolutized, i64::from(first_wire.term.0), first_wire.key],
            )
            .unwrap(),
            1
        );
        drop(db);
        let resealed = model_store::physical::seal(&sqlite).unwrap();
        std::fs::write(mutated.path().join(SEAL_FILE), resealed.to_json().unwrap()).unwrap();
        assert_ne!(resealed.model_id, seal.model_id);
        let viewer = serve_terms_only(mutated.path());
        let response = viewer.call("POST", "/api/sim/v1/start", Some(json!({})));
        assert_eq!(response.status, 500);
        let diagnostic = String::from_utf8_lossy(&response.body);
        assert!(
            diagnostic.contains("duplicate logical internal link terminal occupancy"),
            "{diagnostic}"
        );
    }
    let mut rows = stored
        .model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::TopoLogicalLinks);
    let (_, first) = rows.next().unwrap();
    let (second_key, second) = rows.next().unwrap();
    assert_ne!(first["from_port"], second["from_port"]);
    let duplicate_port = first["from_port"].as_str().unwrap();
    let damaged = tempfile::tempdir().unwrap();
    copy_dir(archive, damaged.path());
    let sqlite = damaged.path().join(MODEL_FILE);
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    assert_eq!(
        db.execute(
            "update physical_fact set value = json_set(value, '$.from_port', ?1)
             where term = ?2 and collection = 'internal_topology.logical_links' and key = ?3",
            rusqlite::params![duplicate_port, i64::from(second_key.term.0), second_key.key],
        )
        .unwrap(),
        1
    );
    drop(db);
    let resealed = model_store::physical::seal(&sqlite).unwrap();
    std::fs::write(damaged.path().join(SEAL_FILE), resealed.to_json().unwrap()).unwrap();
    assert_ne!(resealed.model_id, seal.model_id);
    let damaged = serve_terms_only(damaged.path());
    let response = damaged.call("POST", "/api/sim/v1/start", Some(json!({})));
    assert_eq!(response.status, 500);
    assert!(String::from_utf8_lossy(&response.body)
        .contains("duplicate logical internal link terminal occupancy"));
}

#[test]
fn a_saved_switch_detail_includes_the_authored_port_routes() {
    for (fixture, switch) in [
        ("lane-shuffle-800g", "plane/halls[0]/spines[0]/spine"),
        (
            "striped-row-800g",
            "site/halls[0]/hall/planes[0]/rack/spines[0]/spine",
        ),
    ] {
        let path = design(fixture);
        let (_term_root, term_dir) = term_project(&path);
        let flat = serve_expanded_oracle(&term_dir);
        let term = serve_terms_only(&term_dir);
        let switch = encoded(switch);
        for request in [
            format!("/api/switch-detail?path={switch}"),
            format!("/api/switch/{switch}"),
        ] {
            let expected = flat.call("GET", &request, None);
            let actual = term.call("GET", &request, None);
            assert_eq!(expected.status, 200, "{request}");
            assert_eq!(actual.status, 200, "{request}");
            assert_eq!(actual.content_type, expected.content_type, "{request}");
            assert_eq!(actual.body, expected.body, "{request}");
            let detail: Value = serde_json::from_slice(&actual.body).unwrap();
            assert!(detail["ports"].as_array().unwrap().iter().any(|port| {
                port["connected_to"].is_string()
                    && !port["cable_ids"].as_array().unwrap().is_empty()
            }));
        }
        for request in ["/api/switch-detail?path=missing", "/api/switch/missing"] {
            assert_eq!(flat.call("GET", request, None).status, 404, "{request}");
            assert_eq!(term.call("GET", request, None).status, 404, "{request}");
        }
    }
}

#[test]
fn detached_logical_links_page_in_exact_source_order() {
    #[path = "../../fabric-engine/tests/support/hyperscale_closed_form.rs"]
    mod closed_form;

    let (sources, source) = small_2gw();
    let (_archive_root, archive) = term_project(&source);
    let cfg = closed_form::Cfg {
        halls: 2,
        floors: 2,
        spine_halls: 2,
        rows: 2,
        racks: 2,
        floor_scope: 0,
        spine_faces: 128,
    };
    sources.close().unwrap();
    assert!(!source.exists());
    let seal = seal_of(&archive);
    assert!(seal.graph.is_none());
    let expected_port_links = cfg.node_lanes() + cfg.uplink_lanes();
    let expected_links = cfg.node_lanes() + cfg.uplink_lanes() / 2;

    for input in [archive.clone(), archive.join(MODEL_FILE)] {
        let view = serve(prepare_view_session(&input, None).unwrap());
        let first = view.json("/api/logical?limit=18");
        assert_eq!(first["total_links"], expected_links);
        assert_eq!(first["total_port_links"], expected_port_links);
        assert_eq!(first["shown_links"], 18);
        assert!(first["links"].as_array().unwrap().iter().all(|link| {
            link["source_device"] == format!("{}/leaves[0]/leaf", cfg.group_path(0, 0, 0))
                && link["port_count"] == 2
                && link["total_strands"] == 4
        }));
        let cursor = first["page"]["next_cursor"].as_str().unwrap();
        let next = view.json(&format!("/api/logical?limit=2&cursor={}", encoded(cursor)));
        assert_eq!(next["total_links"], expected_links);
        assert_eq!(next["total_port_links"], expected_port_links);
        let link = &next["links"][0];
        let map = closed_form::up_map(&cfg, 0, 0, 1, 0, 0);
        assert_eq!(
            link["source_device"],
            format!("{}/leaves[1]/leaf", cfg.group_path(0, 0, 0))
        );
        assert_eq!(
            link["target_device"],
            format!("{}/spine", cfg.spine_rack_path(map.spine_hall, map.spine))
        );
        for bad_source in [
            format!("{}/leaves[0]/leaf", cfg.group_path(0, 0, 0)),
            "absent/device".to_owned(),
        ] {
            let id = format!("logical/{}", json!([bad_source, "absent/target", "fiber"]));
            let bad = json!(["logical", "", id]).to_string();
            let answer = view.call(
                "GET",
                &format!("/api/logical?limit=2&cursor={}", encoded(&bad)),
                None,
            );
            assert_eq!(answer.status, 400);
            assert_eq!(&answer.body, b"cursor does not belong to this scope");
        }
    }
}

#[test]
fn a_tampered_graph_model_or_seal_is_refused_before_anything_is_served() {
    let source = design("lane-shuffle-800g");
    let (root, term) = term_project(&source);
    prepare_view_session(&term, None).unwrap();
    // One byte of the model.
    let model = root.path().join("model");
    copy_dir(&term, &model);
    let mut bytes = std::fs::read(model.join(MODEL_FILE)).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(model.join(MODEL_FILE), bytes).unwrap();
    assert_eq!(
        words(prepare_view_session(&model, None)),
        "system model integrity mismatch"
    );
    // The seal edited: the model hash.
    let edited = root.path().join("seal-sha256");
    copy_dir(&term, &edited);
    let mut seal: Value =
        serde_json::from_slice(&std::fs::read(edited.join(SEAL_FILE)).unwrap()).unwrap();
    seal["sha256"] = json!("0".repeat(64));
    std::fs::write(edited.join(SEAL_FILE), serde_json::to_vec(&seal).unwrap()).unwrap();
    let got = words(prepare_view_session(&edited, None));
    assert!(
        got.starts_with("system model integrity mismatch"),
        "sha256: {got}"
    );
    // An undeclared graph is rejected even when the SQLite pair is valid.
    let (_graph_tmp, flat, _fabric, _graph) = expanded_graph_dir(&term);
    let unrecorded = root.path().join("unrecorded");
    copy_dir(&term, &unrecorded);
    for file in fabric_graph::GRAPH_FORMAT_FILES {
        if !flat.join(file).exists() {
            continue;
        }
        let target = unrecorded.join(file);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(flat.join(file), target).unwrap();
    }
    let said = words(prepare_view_session(&unrecorded, None));
    assert!(
        said.starts_with("a graph is beside a model whose seal records none:"),
        "{said}"
    );
}

#[test]
fn a_graph_free_model_below_its_bound_opens_by_directory_or_file() {
    let (_root, dir) = term_project(&design("lane-shuffle-800g"));
    assert!(seal_of(&dir).graph.is_none());
    let file = dir.join(MODEL_FILE);
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    for input in [&dir, &file] {
        let session = prepare_view_session(input, None).unwrap();
        assert!(session.term.is_some());
        assert!(session.expanded_fabric.is_none());
        assert!(session.persisted_graph.is_none());
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn output_dir_copies_the_sealed_term_pair_exactly() {
    let (root, term) = term_project(&design("striped-row-800g"));
    let out = root.path().join("saved");
    let session = prepare_view_session(&term, Some(out.clone())).unwrap();
    assert_eq!(session.system_model_path, Some(out.join(MODEL_FILE)));
    for file in [MODEL_FILE, SEAL_FILE] {
        assert_eq!(
            std::fs::read(out.join(file)).unwrap(),
            std::fs::read(term.join(file)).unwrap(),
            "{file}"
        );
    }
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
}

#[test]
fn normalized_companion_checks_internal_links_and_their_identity() {
    use fabric_engine::scoped_records::ScopedRecords;
    use fabric_model::normalized::Table;

    for name in [
        "minimal-leaf-spine",
        "board-pads",
        "nvl72-one-rack",
        "site-to-die",
    ] {
        let source = design(name);
        let (_root, archive) = term_project(&source);
        let (_graph_tmp, _graph_dir, _fabric, graph) = expanded_graph_dir(&archive);
        let (mut saved, _) = crate::term_graph::load_for_inspect(&archive).unwrap();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let hierarchy = |saved| {
            crate::term_view::check_companion_physical_hierarchy(
                &ScopedRecords::new(std::sync::Arc::new(saved))?,
                &graph,
            )
        };
        hierarchy(saved.clone()).unwrap_or_else(|error| panic!("{name}: {error:#}"));
        if name == "minimal-leaf-spine" {
            let mut missing = saved.clone();
            let key = missing
                .model
                .rows
                .iter()
                .find(|(key, value)| {
                    key.table == Table::GraphHierarchy && value["path"] == "leaf_a"
                })
                .unwrap()
                .0
                .clone();
            missing.model.rows.remove(&key);
            let error = hierarchy(missing).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("undeclared hierarchy node 'leaf_a'"),
                "{error:#}"
            );
        }
        let check = |saved| {
            crate::term_view::check_companion_internal_links(
                &ScopedRecords::new(std::sync::Arc::new(saved))?,
                &graph,
            )
        };
        check(saved.clone()).unwrap_or_else(|error| panic!("{name}: {error:#}"));
        if name == "nvl72-one-rack" {
            let mut wrong_mode = saved.clone();
            let (_, link) = wrong_mode
                .model
                .rows
                .iter_mut()
                .find(|(key, _)| key.table == Table::TopoLogicalLinks)
                .unwrap();
            link["mode"]["protocol"] = json!("ethernet");
            let error = check(wrong_mode).unwrap_err();
            assert!(format!("{error:#}").contains("NVLink mode"), "{error:#}");
            let (_, link) = saved
                .model
                .rows
                .iter_mut()
                .find(|(key, _)| key.table == Table::TopoLogicalLinks)
                .unwrap();
            link["id"] = json!("other-logical-wire");
            let error = check(saved).unwrap_err();
            assert!(
                format!("{error:#}").contains("other-logical-wire"),
                "{error:#}"
            );
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}

#[test]
fn normalized_companion_checks_every_physical_strand_and_its_medium() {
    use fabric_engine::scoped_records::ScopedRecords;
    use fabric_model::normalized::Table;
    for name in ["minimal-leaf-spine", "lane-shuffle-800g", "nvl72-one-rack"] {
        let source = design(name);
        let (_root, archive) = term_project(&source);
        let (_graph_tmp, _graph_dir, _fabric, graph) = expanded_graph_dir(&archive);
        let (mut saved, _) = crate::term_graph::load_for_inspect(&archive).unwrap();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let check = |saved| {
            crate::term_view::check_companion_strands(
                &ScopedRecords::new(std::sync::Arc::new(saved))?,
                &graph,
            )
        };
        check(saved.clone()).unwrap_or_else(|error| panic!("{name}: {error:#}"));
        if name == "lane-shuffle-800g" {
            assert!(graph.edges().any(|edge| edge
                .attrs_ref()
                .is_some_and(|attrs| attrs.segment_cable_names.len() > 1)));
        }
        for (_, cable) in saved
            .model
            .rows
            .iter_mut()
            .filter(|(key, _)| key.table == Table::CableTypes)
        {
            cable["medium"] = if cable["medium"] == "fiber" {
                json!("copper")
            } else {
                json!("fiber")
            };
        }
        let error = check(saved).unwrap_err();
        assert!(format!("{error:#}").contains("medium"), "{name}: {error:#}");
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}

#[test]
fn normalized_companion_requires_the_physical_hierarchy_parent_and_kind() {
    use fabric_engine::scoped_records::ScopedRecords;
    use fabric_model::normalized::Table;

    let sources = tempfile::tempdir().unwrap();
    let source = stage_logical_design("nvl72-one-rack", sources.path());
    stage_stock_siblings(design("nvl72-one-rack").parent().unwrap(), &source);
    let (_root, normalized) = term_project(&source);
    sources.close().unwrap();
    let (_graph_tmp, _graph_dir, _fabric, graph) = expanded_graph_dir(&normalized);
    let (saved, _) = crate::term_graph::load_for_inspect(&normalized).unwrap();
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let check = |saved| {
        crate::term_view::check_companion_physical_hierarchy(
            &ScopedRecords::new(std::sync::Arc::new(saved))?,
            &graph,
        )
    };
    check(saved.clone()).unwrap();
    let key = saved
        .model
        .rows
        .iter()
        .find(|(key, row)| {
            key.table == Table::GraphHierarchy
                && row["parent_path"].is_string()
                && row["kind"] != "rack"
        })
        .unwrap()
        .0
        .clone();
    for (field, value) in [("parent_path", Value::Null), ("kind", json!("rack"))] {
        let mut changed = saved.clone();
        changed.model.rows.get_mut(&key).unwrap()[field] = value;
        let error = check(changed).unwrap_err();
        assert!(
            error.to_string().contains("physical hierarchy node"),
            "{field}: {error:#}"
        );
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn normalized_companion_binds_stock_nvlink_ports_to_their_chips() {
    let source = design("nvl72-one-rack");
    let (_root, normalized) = term_project(&source);
    let (_graph_tmp, _graph_dir, _fabric, graph) = expanded_graph_dir(&normalized);
    let (saved, _) = crate::term_graph::load_for_inspect(&normalized).unwrap();
    let records =
        fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved)).unwrap();
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    crate::term_view::check_companion_device_ports(&records, &graph).unwrap();
    // Move the same two valid boundary identities between chips. Port counts, names,
    // node kinds and the complete set of exported chip terminals are unchanged.
    for bank in ["gpus[", "asics["] {
        let (mut changed, _) = crate::term_graph::load_for_inspect(&normalized).unwrap();
        let bindings = changed
            .model
            .rows
            .iter_mut()
            .filter(|(key, _)| key.table == fabric_model::normalized::Table::TopoInstances)
            .filter_map(|(_, row)| row["bindings"].as_array_mut())
            .find(|ports| {
                ports.iter().any(|p| {
                    p["endpoint"]["component"]
                        .as_str()
                        .is_some_and(|component| component.starts_with(bank))
                })
            })
            .unwrap();
        let mut slots = bindings
            .iter()
            .enumerate()
            .filter(|(_, port)| port["endpoint"]["port"] == "nvlink0");
        let (first, a) = slots.next().unwrap();
        let (second, b) = slots
            .find(|(_, b)| b["endpoint"]["component"] != a["endpoint"]["component"])
            .unwrap();
        let (a_path, b_path) = (a["fabric_port_path"].clone(), b["fabric_port_path"].clone());
        bindings[first]["fabric_port_path"] = b_path;
        bindings[second]["fabric_port_path"] = a_path;
        let altered =
            fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(changed))
                .unwrap();
        let error = crate::term_view::check_companion_device_ports(&altered, &graph).unwrap_err();
        assert!(error.to_string().contains("owner"), "{bank}: {error:#}");
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn normalized_compute_nics_check_the_historical_vertex_owner() {
    use fabric_engine::scoped_records::ScopedRecords;
    use fabric_graph::{FabricGraph, NodeType};
    use std::sync::Arc;

    let sources = tempfile::tempdir().unwrap();
    let source = stage_logical_design("minimal-leaf-spine", sources.path());
    let (_root, normalized) = term_project(&source);
    sources.close().unwrap();
    let (_graph_tmp, _graph_dir, _fabric, graph) = expanded_graph_dir(&normalized);
    let (saved, _) = crate::term_graph::load_for_inspect(&normalized).unwrap();
    let mut duplicate = saved.clone();
    let group = serde_json::json!({"name": "duplicate", "switches": [], "computes": []});
    duplicate
        .model
        .root_facts
        .insert("groups".to_string(), serde_json::json!([group, group]));
    let duplicate = ScopedRecords::new(Arc::new(duplicate)).unwrap();
    let error = crate::term_view::check_companion_device_ports(&duplicate, &graph).unwrap_err();
    assert!(
        error.to_string().contains("duplicate semantic identity"),
        "{error:#}"
    );
    let mut invalid = saved.clone();
    let (_, device) = invalid
        .model
        .rows
        .iter_mut()
        .find(|(key, row)| {
            key.table == fabric_model::normalized::Table::Computes
                && row["ports"]
                    .as_array()
                    .is_some_and(|ports| !ports.is_empty())
        })
        .unwrap();
    device["ports"][0]["index"] = serde_json::json!(u32::MAX);
    let invalid = ScopedRecords::new(Arc::new(invalid)).unwrap();
    let error = crate::term_view::check_companion_device_ports(&invalid, &graph).unwrap_err();
    assert!(
        error.to_string().contains("out-of-range index"),
        "{error:#}"
    );

    let records = ScopedRecords::new(Arc::new(saved)).unwrap();
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    crate::term_view::check_companion_device_ports(&records, &graph).unwrap();

    let names: Vec<_> = graph
        .vertices()
        .filter(|vertex| vertex.node_type() == NodeType::ComputeNic)
        .map(|vertex| vertex.path().to_string())
        .collect();
    assert_eq!(names.len(), 8);
    let substituted = tempfile::tempdir().unwrap();
    use fabric_graph::{
        EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec,
        ReachabilityScopeContract, TopologyMetadata, VertexAttrs, VertexId,
    };
    let owner = HierarchyNodeId::from_stable_name("substituted-server");
    let mut writer = GraphBuilder::new(
        substituted.path(),
        TopologyMetadata {
            name: "same NICs with a different owner".into(),
            num_vertices: names.len() as u64,
            estimated_edges: 0,
        },
    )
    .unwrap();
    writer
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                owner,
                None,
                HierarchyKind::Compute,
                0,
                0,
                "substituted-server",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for name in &names {
        writer
            .add_vertex(
                VertexId::from_path(name),
                VertexAttrs::new(NodeType::ComputeNic, name.as_str()).with_parent_id(owner),
            )
            .unwrap();
    }
    writer.vertices_complete().unwrap();
    writer.finish().unwrap();
    let wrong = FabricGraph::open(substituted.path()).unwrap();
    let error = crate::term_view::check_companion_device_ports(&records, &wrong).unwrap_err();
    assert!(
        error.to_string().contains("declared type and owner"),
        "{error}"
    );
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn normalized_companion_domains_distinguish_equal_size_partitions() {
    use fabric_engine::build::domains::check_companion_domains;

    let sources = tempfile::tempdir().unwrap();
    let source = stage_logical_design("minimal-leaf-spine", sources.path());
    let constraints = source.with_file_name("constraints.tcl");
    let original = std::fs::read_to_string(&constraints).unwrap();
    let partition = |left: &[usize], right: &[usize]| {
        let mut hdl = String::from(
            "module design;
             wire [7:0] servers;
             wire [15:0] left_ports, right_ports;
             rt_leaf16 leaf_a(.p(left_ports));
             rt_leaf16 leaf_b(.p(right_ports));
             genvar i;
             generate for (i=0; i<8; i=i+1) begin : hosts
               rt_server server(.uplink(servers[i]));
             end endgenerate\n",
        );
        let mut tcl = original.clone();
        for (name, members) in [("left", left), ("right", right)] {
            for (port, host) in members.iter().enumerate() {
                hdl.push_str(&format!(
                    "rt_fiber #(.LENGTH_MM(2000)) cable_{host}(.a(servers[{host}]),.b({name}_ports[{port}]));\n"
                ));
            }
            tcl.push_str(&format!(
                "\ncreate_network_domain {name}\nset members {{}}\n"
            ));
            for index in members {
                tcl.push_str(&format!(
                    "lappend members {{*}}[get_pins {{hosts[{index}]/server/uplink}}]\n"
                ));
            }
            tcl.push_str(&format!(
                "set_property RT_REACHABILITY_TERMINALS $members [get_domains {name}]\n"
            ));
        }
        hdl.push_str("endmodule\n");
        std::fs::write(&source, hdl).unwrap();
        std::fs::write(&constraints, tcl).unwrap();
    };
    partition(&[0, 1, 2, 3], &[4, 5, 6, 7]);
    let (_root, normalized) = term_project(&source);
    partition(&[0, 1, 2, 4], &[3, 5, 6, 7]);
    let (_second_root, second_normalized) = term_project(&source);
    sources.close().unwrap();

    let (saved, _) = crate::term_graph::load_for_inspect(&normalized).unwrap();
    let (_first_tmp, _first_dir, _first_fabric, first) = expanded_graph_dir(&normalized);
    let (_second_tmp, _second_dir, _second_fabric, second) = expanded_graph_dir(&second_normalized);
    assert_eq!(first.reachability_scope().unwrap().domain_count(), 2);
    assert_eq!(second.reachability_scope().unwrap().domain_count(), 2);
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    check_companion_domains(&saved.model, &first).unwrap();
    let error = check_companion_domains(&saved.model, &second).unwrap_err();
    assert!(error.to_string().contains("domain membership"), "{error}");
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn output_dir_alias_is_a_verified_read_through() {
    let (root, historical) = term_project(&design("minimal-leaf-spine"));
    for explicit in [false, true] {
        let archive = root.path().join(format!("same-{explicit}"));
        copy_dir(&historical, &archive);
        let database = archive.join(MODEL_FILE);
        let model_bytes = std::fs::read(&database).unwrap();
        let seal_bytes = std::fs::read(archive.join(SEAL_FILE)).unwrap();
        let input = if explicit { &database } else { &archive };
        let output = archive.join(".");
        let session = prepare_view_session(input, Some(output.clone())).unwrap();
        assert_eq!(session.system_model_path, Some(output.join(MODEL_FILE)));
        assert!(
            std::fs::read(&database).unwrap() == model_bytes,
            "archive model bytes changed"
        );
        assert_eq!(std::fs::read(archive.join(SEAL_FILE)).unwrap(), seal_bytes);
        assert!(prepare_view_session(&archive, None).unwrap().term.is_some());
        let mut changed = model_bytes;
        let last = changed.len() - 1;
        changed[last] ^= 1;
        std::fs::write(&database, &changed).unwrap();
        assert!(words(prepare_view_session(input, Some(output))).contains("integrity mismatch"));
        assert_eq!(std::fs::read(&database).unwrap(), changed);
    }
}

#[test]
fn output_dir_failed_publication_preserves_existing_files() {
    let (root, archive) = term_project(&design("minimal-leaf-spine"));
    let output = root.path().join("occupied");
    std::fs::create_dir_all(output.join(SEAL_FILE)).unwrap();
    std::fs::write(output.join(MODEL_FILE), b"previous model").unwrap();
    std::fs::write(output.join(SEAL_FILE).join("note"), b"foreign file").unwrap();
    std::fs::write(output.join("artifact.csv"), b"existing artifact").unwrap();

    assert!(prepare_view_session(&archive, Some(output.clone())).is_err());
    assert_eq!(
        std::fs::read(output.join(MODEL_FILE)).unwrap(),
        b"previous model"
    );
    assert_eq!(
        std::fs::read(output.join(SEAL_FILE).join("note")).unwrap(),
        b"foreign file"
    );
    assert_eq!(
        std::fs::read(output.join("artifact.csv")).unwrap(),
        b"existing artifact"
    );
}

/// Over the bound the model records, `view` is not refused: the session holds the terms and no
/// flat fabric, graph or system-model document (RT-ARCH-1039).
#[test]
fn over_its_bound_view_serves_the_terms_and_makes_no_flat_view() {
    let (_root, term) = term_project(&design("lane-shuffle-800g"));
    let session = prepare_view_session(&term, None).unwrap();
    assert!(session.term.is_some());
    assert!(session.expanded_fabric.is_none());
    assert!(session.persisted_graph.is_none());
    assert!(session.reachability_scope.is_none());
}

/// The 200MW design: the view session of its term project, with the counts it exposes derived by
/// formula from the design's dimensions. It needs about 10 GB: it runs on the cluster, never on the
/// workstation. No flat build of the design is made.
#[test]
fn the_200mw_term_project_is_viewed_within_its_bound() {
    let design = design("hyperscale-200mw");
    let text = std::fs::read_to_string(&design).unwrap();
    let dimensions = formulas::Mw200 {
        rows: dimension(&text, "ROWS"),
        racks: dimension(&text, "RACKS"),
        leaf_racks: dimension(&text, "LEAF_RACKS"),
        uplinks: dimension(&text, "UPLINKS"),
        spines: dimension(&text, "SPINES"),
        nics: dimension(&text, "NICS"),
    };
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("out.graph");
    crate::cmd::cmd_build(
        &design,
        &output,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    let started = std::time::Instant::now();
    let session = prepare_view_session(&output, None).unwrap();
    eprintln!(
        "stage_cost view_session seconds={:.1}",
        started.elapsed().as_secs_f64()
    );
    assert!(session.expanded_fabric.is_none());
    assert!(session.persisted_graph.is_none());
    let viewer = session.term.as_ref().unwrap();
    let base = viewer.base(&Default::default()).unwrap();
    let cables = viewer.cables(&Default::default()).unwrap();
    assert_eq!(base["counts"], cables["counts"]);
    let (seal, stored) = crate::term_graph::load_model_pair(&output, "viewer test").unwrap();
    let inspection = crate::term_graph::inspect_document(&stored, &seal).unwrap();
    let expected: std::collections::BTreeMap<_, _> =
        formulas::mw200(&dimensions).into_iter().collect();
    for (table, count) in &expected {
        assert_eq!(
            inspection["inventory"][*table].as_u64().map(u128::from),
            Some(*count),
            "{table}"
        );
    }
    assert_eq!(
        cables["counts"]["cable"]
            .as_str()
            .unwrap()
            .parse::<u128>()
            .unwrap(),
        expected["connectors"] / 2
    );
}

/// `view <design.v>` of a design the term entry builds is the session `view <dir>` gives on the
/// project `build` writes from the same sources (RT-ARCH-901): no system-model document (404 at
/// `/api/system-model`), the fabric of the model's flat view, the graph of the build, and
/// `--output-dir` holds what `build` writes of the model (the sealed SQLite pair),
/// byte for byte.
fn build_view_project(source: &Path) -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("built.graph");
    crate::cmd::cmd_build(
        source,
        &archive,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    (root, archive)
}

#[test]
fn view_of_sources_is_the_session_view_of_the_built_project_gives() {
    for name in SMALL {
        let (root, term) = build_view_project(&design(name));
        let from_dir = prepare_view_session(&term, None).unwrap();
        let from_sources = prepare_view_session(&design(name), None).unwrap();
        assert!(from_sources.expanded_fabric.is_none(), "{name}");
        assert!(from_dir.persisted_graph.is_none(), "{name}");
        let source_view = from_sources.term.as_ref().unwrap();
        let saved_view = from_dir.term.as_ref().unwrap();
        assert_eq!(
            source_view.base(&Default::default()).unwrap(),
            saved_view.base(&Default::default()).unwrap(),
            "{name}"
        );
        assert_eq!(
            source_view.cables(&Default::default()).unwrap(),
            saved_view.cables(&Default::default()).unwrap(),
            "{name}"
        );
        // `--output-dir` of the sources holds the project's model and seal.
        let out = root.path().join("saved");
        let session = prepare_view_session(&design(name), Some(out.clone())).unwrap();
        assert_eq!(
            session.system_model_path,
            Some(out.join(MODEL_FILE)),
            "{name}"
        );
        for file in [MODEL_FILE, SEAL_FILE] {
            assert_eq!(
                std::fs::read(out.join(file)).unwrap(),
                std::fs::read(term.join(file)).unwrap(),
                "{name}: {file}"
            );
        }
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2, "{name}");
    }
}

/// A viewer that serves only the terms of a sealed model: no flat fabric, no flat graph, no
/// system-model document (RT-ARCH-1039). Every request that is not answered from the terms is
/// unavailable (503).
fn serve_terms_only(dir: &Path) -> Served {
    let (_, db) = fabric_engine::model_store::physical::open_archive(dir).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    serve(ViewSession {
        expanded_fabric: None,
        system_model_path: None,
        reachability_scope: None,
        persisted_graph: None,
        term: Some(std::sync::Arc::new(
            fabric_viewer::term::TermModel::from_physical_records(stored.into()),
        )),
    })
}

#[test]
fn detached_ranked_rack_siblings_match_independent_source_pages() {
    let stage = tempfile::tempdir().unwrap();
    let project = stage.path().join("authored");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    copy_dir(&fixture, &project);
    let source = project.join("design.v");
    let original = std::fs::read_to_string(&source).unwrap();
    let (parts, _) = original.split_once("module design;").unwrap();
    std::fs::write(
        &source,
        format!(
            r#"{parts}
(* rt_spec = "example.rack.v1" *)
module rack(inout wire face); server host(.uplink(face)); endmodule
module pair;
    wire a, b;
    rack left(.face(a)); rack right(.face(b)); fiber cable(.a(a), .b(b));
endmodule
module row; genvar i; generate for(i=0;i<2;i=i+1) begin:g pair unit(); end endgenerate endmodule
module hall; genvar i; generate for(i=0;i<2;i=i+1) begin:g row unit(); end endgenerate endmodule
(* rt_spec = "example.site.v1" *)
module site; genvar i; generate for(i=0;i<12;i=i+1) begin:g hall unit(); end endgenerate endmodule
module design; site site(); endmodule
"#
        ),
    )
    .unwrap();
    let specs_file = project.join("devices.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&specs_file).unwrap()).unwrap();
    let source_ref = json!({"title":"Fixture", "reference":"fixture", "revision":"1"});
    let mm = |literal| json!({"value":{"literal":literal},"unit":"millimeters"});
    specs["components"].as_array_mut().unwrap().extend([
        json!({"id":"example.rack.v1", "kind":"rack", "revision":"1", "source":source_ref,
            "facts":{"rack_units":{"value":{"literal":42},"unit":"rack_units"},
            "width":mm(600),"height":mm(2000),"depth":mm(1000)}}),
        json!({"id":"example.site.v1", "kind":"datacenter", "revision":"1", "source":source_ref}),
    ]);
    std::fs::write(&specs_file, serde_json::to_vec(&specs).unwrap()).unwrap();
    let manifest_file = project.join("design.json");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(&manifest_file).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    std::fs::write(&manifest_file, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(project.join("constraints.tcl"), r#"current_block pair {
    create_network_domain peers
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/host/uplink] [get_pins right/host/uplink]] [get_domains peers]
}
"#).unwrap();
    let (_normalized_root, normalized) = term_project(&source);
    let checked = stage.path().join("checked.graph");
    crate::cmd::cmd_build(
        &source,
        &checked,
        false,
        AuthorityPolicy::RequireChecked,
        Default::default(),
    )
    .unwrap();
    let seal = seal_of(&normalized);
    assert!(seal.graph.is_none());
    let sqlite = normalized.join(MODEL_FILE);
    let before = std::fs::read(&sqlite).unwrap();
    let seal_before = std::fs::read(normalized.join(SEAL_FILE)).unwrap();
    std::fs::remove_dir_all(&project).unwrap();
    let stored = fabric_engine::model_store::read_sealed(&sqlite, &seal).unwrap();
    let rack_hierarchy =
        fabric_engine::build::rack_hierarchy::RackHierarchy::from_model(&stored.model)
            .unwrap()
            .unwrap();
    assert_eq!(rack_hierarchy.len(), 96);
    let inspected = crate::term_graph::inspect_document(&stored, &seal).unwrap();
    assert_eq!(
        inspected["producer_facts"]["hierarchy_context"],
        json!({"$ref":"#/terms"})
    );
    let definition = &inspected["terms"]["definitions"][rack_hierarchy.owner().0.to_string()];
    assert_eq!(definition["ranked_rack_children"]["count"], "96");
    assert_eq!(
        definition["ranked_rack_children"]["rack_terms"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(definition["rows"]["graph_hierarchy"].is_null());
    assert_eq!(inspected["inventory"]["graph_hierarchy"], 193);
    let reconstructed = fabric_engine::term_graph::producer_fact(&stored, "hierarchy_context")
        .unwrap()
        .unwrap();
    let expanded_nodes = fabric_engine::build::expand::expand_stored(&stored)
        .unwrap()
        .graph_hierarchy;
    assert_eq!(expanded_nodes.len(), 193);
    assert_eq!(
        reconstructed["modeled_scopes"].as_array().unwrap().len(),
        193
    );
    assert_eq!(
        reconstructed["sibling_order"].as_object().unwrap().len(),
        193
    );
    for node in &expanded_nodes {
        assert_eq!(
            reconstructed["sibling_order"][&node.path]["sibling_order"],
            json!(node.sibling_order),
            "detached hierarchy sibling order differs at {}",
            node.path
        );
    }

    assert!(seal_of(&checked).graph.is_none());
    crate::cmd::cmd_validate(
        &checked,
        None,
        &[],
        crate::cli::ValidateFormat::Json,
        None,
        AuthorityPolicy::RequireChecked,
        Default::default(),
        None,
    )
    .unwrap();
    let mut forged = stored.clone();
    let wrong_owner = forged.model.cells_of(rack_hierarchy.owner())[0].child;
    forged.model.root_facts.insert(
        fabric_engine::build::rack_hierarchy::FACT.into(),
        json!(wrong_owner.0),
    );
    assert!(crate::term_certificate::verify_saved_report(&forged)
        .unwrap_err()
        .to_string()
        .contains("not the physical site"));

    let flat = serve_expanded_oracle(&normalized);
    for input in [&normalized, &sqlite] {
        let saved = serve(prepare_view_session(input, None).unwrap());
        let session_of = |viewer: &Served| {
            viewer.json("/api/hierarchy/children?path=site&limit=1")["session"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let flat_session = session_of(&flat);
        let saved_session = session_of(&saved);
        for (path, offset, limit, total) in [
            ("site", 0, 2, 96),
            ("site", 16, 3, 96),
            ("site", 80, 2, 96),
            ("site", 96, 1, 96),
            ("site/g[10]/unit/g[1]/unit/g[1]/unit/right", 0, 1, 1),
        ] {
            let address = format!(
                "/api/hierarchy/children?path={}&limit={limit}&offset={offset}",
                encoded(path)
            );
            let mut expected = flat.call(
                "GET",
                &format!("{address}&session={}", encoded(&flat_session)),
                None,
            );
            let mut actual = saved.call(
                "GET",
                &format!("{address}&session={}", encoded(&saved_session)),
                None,
            );
            assert_eq!(expected.status, 200, "{address}: {expected:?}");
            assert_eq!(actual.status, 200, "{input:?} {address}: {actual:?}");
            assert_eq!(
                serde_json::from_slice::<Value>(&actual.body).unwrap()["total"],
                total
            );
            strip_session_fields(&mut expected);
            strip_session_fields(&mut actual);
            assert_eq!(actual, expected, "{input:?} {address}");
        }
    }
    assert_eq!(std::fs::read(sqlite).unwrap(), before);
    assert_eq!(
        std::fs::read(normalized.join(SEAL_FILE)).unwrap(),
        seal_before
    );
}

pub(crate) fn assert_saved_valley_refusals(sealed_dir: &Path, cases: &[(&str, &str, &str)]) {
    let flat = serve_expanded_oracle(sealed_dir);
    let sealed = serve_terms_only(sealed_dir);
    for &(from, to, owner) in cases {
        let path = format!(
            "/api/path?from={}&to={}&routing=valley-free",
            encoded(from),
            encoded(to)
        );
        let expected = flat.call("GET", &path, None);
        assert!(
            String::from_utf8_lossy(&expected.body).contains(&format!("'{owner}' forwards")),
            "{expected:?}"
        );
        assert_eq!(sealed.call("GET", &path, None), expected, "{from} -> {to}");
    }
}

/// The hierarchy answers by address are the flat session's, from the terms alone: for every node
/// of the hierarchy, its children and the components it owns, and the paged forms, on each small
/// design, with the model also over its bound (where no flat view exists to answer from).
#[test]
fn hierarchy_children_from_the_terms_equal_the_flat_session() {
    let name = "site-to-die";
    let source = design(name);
    let (_term_root, term) = term_project(&source);
    let (fabric, flat) = serve_expanded_oracle_with_fabric(&term);
    compare_hierarchy(name, &fabric, &flat, &serve_terms_only(&term));
}

fn compare_hierarchy(name: &str, fabric: &fabric_model::FabricDef, flat: &Served, term: &Served) {
    let nodes: Vec<_> = fabric
        .graph_hierarchy
        .iter()
        .map(|node| node.path.as_str())
        .collect();
    assert!(!nodes.is_empty(), "{name}");
    compare_hierarchy_paths(name, &nodes, flat, term);
}

fn compare_hierarchy_paths(name: &str, nodes: &[&str], flat: &Served, term: &Served) {
    for path in nodes {
        let request = format!("/api/hierarchy/children?path={}", encoded(path));
        let mut want = flat.call("GET", &request, None);
        let mut got = term.call("GET", &request, None);
        // The paged forms and the components a node owns need the session token of the
        // server that gave the first page.
        let tokens = |a: &Answer| {
            serde_json::from_slice::<Value>(&a.body).unwrap()["session"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        let (want_token, got_token) = (tokens(&want), tokens(&got));
        let first: Value = serde_json::from_slice(&want.body).unwrap();
        let mut extra: Vec<String> = vec!["&limit=1".into()];
        if first["total"].as_u64().unwrap_or(0) > 1 {
            extra.push("&limit=1&offset=1".into());
        }
        if let Some(component) = first["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|child| child["component_id"].as_str())
        {
            extra.push(format!("&component={}", encoded(component)));
        }
        strip_session_fields(&mut want);
        strip_session_fields(&mut got);
        assert_eq!(want.status, 200, "{name} {path}");
        assert_eq!(got, want, "{name} {path}");
        for more in extra {
            let mut want = flat.call(
                "GET",
                &format!("{request}{more}&session={}", encoded(&want_token)),
                None,
            );
            let mut got = term.call(
                "GET",
                &format!("{request}{more}&session={}", encoded(&got_token)),
                None,
            );
            strip_session_fields(&mut want);
            strip_session_fields(&mut got);
            assert_eq!(got, want, "{name} {path} {more}");
        }
    }
}

#[test]
fn saved_hierarchy_pages_keep_named_sibling_pins_under_repeated_racks() {
    let stage = tempfile::tempdir().unwrap();
    let project = stage.path().join("authored");
    copy_dir(design("oriented-frames").parent().unwrap(), &project);
    let script = project.join("constraints.tcl");
    let clauses = std::fs::read_to_string(&script).unwrap();
    std::fs::write(
        &script,
        clauses
            + "\ncurrent_block od_pod {\n    set_property RT_SIBLING_ORDER 0 [get_cells node]\n}\n",
    )
    .unwrap();
    let source = project.join("design.v");
    let (_term_root, artifact) = term_project(&source);
    let seal = seal_of(&artifact);
    assert!(seal.graph.is_none());
    std::fs::remove_dir_all(&project).unwrap();
    let flat = serve_expanded_oracle(&artifact);
    let term = serve(prepare_view_session(&artifact.join(MODEL_FILE), None).unwrap());

    for parent in ["shell/faces[0]/pod", "shell/faces[10]/pod"] {
        let request = format!("/api/hierarchy/children?path={}", encoded(parent));
        let first_page = |viewer: &Served| {
            let answer = viewer.call("GET", &format!("{request}&limit=1"), None);
            let doc: Value = serde_json::from_slice(&answer.body).unwrap();
            assert_eq!(answer.status, 200);
            assert_eq!(doc["total"], 2);
            assert_eq!(doc["next_offset"], 1);
            let session = doc["session"].as_str().unwrap().to_owned();
            (answer, doc, session)
        };
        let (mut want, oracle, flat_session) = first_page(&flat);
        let (mut got, observed, term_session) = first_page(&term);
        assert_eq!(oracle["children"][0]["local_id"], "node");
        assert_eq!(observed["children"][0]["local_id"], "node", "{parent}");
        strip_session_fields(&mut want);
        strip_session_fields(&mut got);
        assert_eq!(got, want, "first page at {parent}");
        let later = |viewer: &Served, session: &str| {
            let mut answer = viewer.call(
                "GET",
                &format!("{request}&limit=1&offset=1&session={}", encoded(session)),
                None,
            );
            assert_eq!(answer.status, 200);
            strip_session_fields(&mut answer);
            answer
        };
        assert_eq!(
            later(&term, &term_session),
            later(&flat, &flat_session),
            "second page at {parent}"
        );
    }

    let stored =
        fabric_engine::model_store::read_sealed(&artifact.join(MODEL_FILE), &seal).unwrap();
    let author = stored.model.terms[&stored.model.root].label.clone();
    let mut pins = stored.model.root_facts["authored_hierarchy_pins"]
        .as_array()
        .unwrap()
        .clone();
    pins.push(json!({
        "author": author, "owner": "shell/faces[0]/pod", "target": "leaf", "slot": 0
    }));
    let damaged = stage.path().join("damaged.graph");
    copy_dir(&artifact, &damaged);
    let model = damaged.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&model).unwrap();
    assert_eq!(
        db.execute(
            "update design_fact set value = ?1 where name = 'authored_hierarchy_pins'",
            [serde_json::to_string(&pins).unwrap()],
        )
        .unwrap(),
        1
    );
    drop(db);
    let new_seal = fabric_engine::model_store::physical::seal(&model).unwrap();
    assert_ne!(new_seal.model_id, seal.model_id);
    std::fs::write(damaged.join(SEAL_FILE), new_seal.to_json().unwrap()).unwrap();
    let damaged = serve(prepare_view_session(&model, None).unwrap());
    let request = |parent| format!("/api/hierarchy/children?limit=1&path={}", encoded(parent));
    assert_eq!(
        damaged
            .call("GET", &request("shell/faces[0]/pod"), None)
            .status,
        400,
        "two saved pins claimed slot zero"
    );
    let mut unaffected = damaged.call("GET", &request("shell/faces[10]/pod"), None);
    let mut expected = flat.call("GET", &request("shell/faces[10]/pod"), None);
    strip_session_fields(&mut unaffected);
    strip_session_fields(&mut expected);
    assert_eq!(unaffected, expected);
}

/// The requests that read no model are answered by a term-only session as by the flat one:
/// liveness, mode, bootstrap, drift with no observed state, the simulation status and an unknown
/// route.
#[test]
fn the_requests_that_read_no_model_are_answered_by_the_terms_alone() {
    let name = "lane-shuffle-800g";
    let (_term_root, term) = term_project(&design(name));
    let flat_served = serve_expanded_oracle(&term);
    let term_served = serve_terms_only(&term);
    for path in [
        "/healthz",
        "/readyz",
        "/api/mode",
        "/api/bootstrap",
        "/api/drift",
        "/api/sim/v1/status",
        "/api/no-such-route",
    ] {
        let want = flat_served.call("GET", path, None);
        let got = term_served.call("GET", path, None);
        assert_eq!(got, want, "{path}");
    }
    // A term model has no system-model document: its sessions answer 404 where a flat project
    // serves the document.
    assert_eq!(
        term_served.call("GET", "/api/system-model", None).status,
        404
    );
}

/// The scopes below `scope` that a page's runs name, expanded to addresses (a test helper: the
/// product never expands a run).
fn run_scopes(page: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for run in page["runs"].as_array().into_iter().flatten() {
        let address = run["address"].as_str().unwrap();
        let (first, count) = (
            run["first"].as_u64().unwrap(),
            run["count"].as_u64().unwrap(),
        );
        for i in first..first + count {
            out.push(if address.contains("{}") {
                address.replace("{}", &i.to_string())
            } else {
                address.to_owned()
            });
        }
    }
    out
}

/// Every page of `/api/fabric/base` of every scope of a term-only session, with the records
/// made absolute again: (family, absolute path) to (scope, body).
fn base_pages(
    served: &Served,
    limit: usize,
) -> std::collections::BTreeMap<(String, String), (String, Value)> {
    pages(
        served,
        "/api/fabric/base",
        &[
            "racks",
            "panels",
            "devices",
            "transceivers",
            "rack_equipment",
        ],
        limit,
    )
}

/// A placement frame of a listing: an offset in metres and a turn about Y in micro-degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    offset: [f64; 3],
    rotation_udeg: i64,
}

impl Frame {
    fn of(value: &Value) -> Frame {
        let offset = &value["offset_m"];
        Frame {
            offset: [0, 1, 2].map(|i| offset[i].as_f64().unwrap()),
            rotation_udeg: value["rotation_udeg"].as_i64().unwrap(),
        }
    }

    /// The point `v` of the frame in the frame above it.
    fn apply(&self, v: [f64; 3]) -> [f64; 3] {
        let radians = (self.rotation_udeg as f64 / 1e6).to_radians();
        let (sin, cos) = radians.sin_cos();
        [
            self.offset[0] + v[0] * cos + v[2] * sin,
            self.offset[1] + v[1],
            self.offset[2] - v[0] * sin + v[2] * cos,
        ]
    }

    /// This frame (placed in `outer`) as a frame in the frame above `outer`.
    fn in_outer(&self, outer: &Frame) -> Frame {
        Frame {
            offset: outer.apply(self.offset),
            rotation_udeg: self.rotation_udeg + outer.rotation_udeg,
        }
    }
}

/// The record `body` with its coordinates (x, y, z; position_3d; bounds.center) taken from the
/// frame of its placement to the frame above.
fn composed(mut body: Value, frame: &Frame) -> Value {
    let point = |v: &Value| -> Option<[f64; 3]> {
        Some([v["x"].as_f64()?, v["y"].as_f64()?, v["z"].as_f64()?])
    };
    let set = |v: &mut Value, p: [f64; 3]| {
        v["x"] = json!(p[0]);
        v["y"] = json!(p[1]);
        v["z"] = json!(p[2]);
    };
    let diagram = body
        .as_object_mut()
        .and_then(|row| row.remove("diagram_frame"));
    let diagram = diagram.map_or([0.0; 3], |frame| {
        assert_eq!(body["position_kind"], "diagram");
        Frame::of(&json!({"offset_m": frame["offset_m"], "rotation_udeg": 0})).offset
    });
    let world = |point| {
        let p = frame.apply(point);
        [0, 1, 2].map(|axis| p[axis] + diagram[axis])
    };
    if let Some(p) = point(&body) {
        set(&mut body, world(p));
    }
    if let Some(p) = point(&body["position_3d"]) {
        set(&mut body["position_3d"], world(p));
    }
    if let Some(p) = point(&body["bounds"]["center"]) {
        set(&mut body["bounds"]["center"], world(p));
    }
    body
}

/// Two JSON values equal, numbers to a millimetre.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-6
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

fn cable_endpoint_fields(family: &str) -> &[&str] {
    match family {
        "connectors" => &["bind_port"],
        "cables" => &["connector_a", "connector_b"],
        _ => &[],
    }
}

/// The `terms` and `runs` of a page unfold to what the member scopes say themselves: for the
/// first and the last member of every run, the term's records placed by the run's frame (in the
/// frame of the page's scope) are the member scope's own records placed by its own frame
/// (a test helper: the product never expands a run).
fn unfolds_to_the_member_scopes(
    served: &Served,
    endpoint: &str,
    families: &[&str],
    page: &Value,
    scope_frame: &Frame,
) {
    for run in page["runs"].as_array().into_iter().flatten() {
        let address = run["address"].as_str().unwrap();
        let (first, count) = (
            run["first"].as_u64().unwrap(),
            run["count"].as_u64().unwrap(),
        );
        let term = &page["terms"][run["term"].as_str().unwrap()];
        assert!(term.is_object(), "run {address}: no term {}", run["term"]);
        let step = &run["frame"]["step_m"];
        for i in [0, count - 1] {
            let member = if address.contains("{}") {
                address.replace("{}", &(first + i).to_string())
            } else {
                address.to_owned()
            };
            let mut at = Frame::of(&run["frame"]);
            at.offset = [0, 1, 2].map(|k| at.offset[k] + i as f64 * step[k].as_f64().unwrap());
            let placed = at.in_outer(scope_frame);
            let child = served.json(&format!(
                "{endpoint}?scope={}&limit=100000",
                encoded(&member)
            ));
            let own = Frame::of(&child["frame"]);
            assert!(
                same(&json!(placed.offset), &json!(own.offset))
                    && placed.rotation_udeg == own.rotation_udeg,
                "{member}: the run's frame {placed:?} is not the scope's own {own:?}"
            );
            for family in families {
                if endpoint == "/api/layout"
                    && *family == "racks"
                    && run["diagram_frame"].is_object()
                {
                    let offset = [0, 1, 2].map(|axis| {
                        run["diagram_frame"]["offset_m"][axis].as_f64().unwrap()
                            + i as f64 * run["diagram_frame"]["step_m"][axis].as_f64().unwrap()
                    });
                    for (template, concrete) in term["records"][*family]
                        .as_array()
                        .unwrap()
                        .iter()
                        .zip(child["records"][*family].as_array().unwrap())
                    {
                        let mut template = template.clone();
                        assert_eq!(template["position_kind"], "diagram");
                        template["diagram_frame"] = json!({"offset_m": offset});
                        let template = composed(template, &placed);
                        let concrete = composed(concrete.clone(), &own);
                        for axis in ["x", "y", "z"] {
                            assert!(
                                same(&template[axis], &concrete[axis]),
                                "{member} {axis}: {template} vs {concrete}"
                            );
                        }
                    }
                }
                // The connector positions of a cable listing are absolute: a `terms` entry
                // carries none (the positions endpoint answers them by address).
                let template_rows = |rows: &Value, page: bool| -> Value {
                    let mut rows = rows.as_array().unwrap().clone();
                    if page && !endpoint.ends_with("/cables") {
                        for row in &mut rows {
                            row.as_object_mut().unwrap().remove("diagram_frame");
                            let enclosing = |field| {
                                row[field].as_str().is_some_and(|owner| {
                                    !owner.is_empty() && member.starts_with(&format!("{owner}/"))
                                })
                            };
                            let external_rack = enclosing("rack_id");
                            if enclosing("hall_id") {
                                row.as_object_mut().unwrap().remove("hall_id");
                            }
                            if external_rack {
                                row["rack_id"] = Value::Null;
                            }
                        }
                    }
                    if endpoint.ends_with("/cables") {
                        for row in &mut rows {
                            let row = row.as_object_mut().unwrap();
                            row.remove("position");
                            if page {
                                for field in cable_endpoint_fields(family) {
                                    let value = row.get_mut(*field).unwrap();
                                    if *field == "bind_port" && value.is_string() {
                                        let port = value.as_str().unwrap();
                                        *value = if port == member {
                                            json!("")
                                        } else {
                                            port.strip_prefix(&format!("{member}/"))
                                                .map_or(Value::Null, |local| json!(local))
                                        };
                                    } else {
                                        fabric_viewer::term_scope::relative(value, &member);
                                    }
                                }
                                if *family == "strands" {
                                    for end in ["end_a", "end_b"] {
                                        let connector =
                                            &mut row.get_mut(end).unwrap()["connector_id"];
                                        fabric_viewer::term_scope::relative(connector, &member);
                                    }
                                }
                                if *family == "cable_assemblies" {
                                    for terminal in
                                        row.get_mut("terminals").unwrap().as_array_mut().unwrap()
                                    {
                                        for reference in
                                            ["bind_port", "lane_ports", "segment_cable_id"]
                                        {
                                            if let Some(value) =
                                                terminal["termination"].get_mut(reference)
                                            {
                                                fabric_viewer::term_scope::relative(value, &member);
                                            }
                                        }
                                    }
                                    if let Some(members) =
                                        row.get_mut("members").and_then(Value::as_array_mut)
                                    {
                                        for item in members {
                                            fabric_viewer::term_scope::relative(
                                                &mut item["segment_cable_id"],
                                                &member,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                    json!(rows)
                };
                let mut from_term = template_rows(&term["records"][*family], false);
                for row in from_term.as_array_mut().unwrap() {
                    if row["name_from_placement"].as_bool() == Some(true) {
                        assert!(row["name"].is_null());
                        let parent = page["scope"].as_str().unwrap();
                        let local = if parent.is_empty() {
                            member.as_str()
                        } else {
                            member.strip_prefix(&format!("{parent}/")).unwrap()
                        };
                        row["name"] = json!(local.replace('/', "."));
                        row.as_object_mut().unwrap().remove("name_from_placement");
                    }
                }
                let from_scope = template_rows(&child["records"][*family], true);
                assert!(
                    same(&from_term, &from_scope),
                    "{member} {family}: the term's records differ from the member scope's\nterm {from_term}\nscope {from_scope}"
                );
            }
        }
    }
}

/// Every page of a scoped listing endpoint of every scope.
fn pages(
    served: &Served,
    endpoint: &str,
    families: &[&str],
    limit: usize,
) -> std::collections::BTreeMap<(String, String), (String, Value)> {
    let mut records = std::collections::BTreeMap::new();
    let mut pending = vec![String::new()];
    while let Some(scope) = pending.pop() {
        let mut cursor: Option<String> = None;
        let mut previous = std::collections::BTreeMap::<&str, String>::new();
        loop {
            let mut request = format!("{endpoint}?scope={}&limit={limit}", encoded(&scope));
            if let Some(cursor) = &cursor {
                request.push_str(&format!("&cursor={}", encoded(cursor)));
            }
            let page = served.json(&request);
            assert_eq!(page["scope"], scope.as_str());
            assert_eq!(page["page"]["limit"], limit);
            let rows: usize = families
                .iter()
                .map(|family| page["records"][*family].as_array().unwrap().len())
                .sum();
            assert!(
                rows <= limit,
                "{endpoint} {scope}: {rows} rows over requested {limit}"
            );
            let frame = Frame::of(&page["frame"]);
            for family in families {
                let listed = page["records"][*family]
                    .as_array()
                    .unwrap_or_else(|| panic!("{endpoint} {scope:?} {family}: {page}"));
                for body in listed {
                    let key = ["path", "id"]
                        .iter()
                        .find_map(|k| body[k].as_str())
                        .unwrap()
                        .to_owned();
                    if let Some(last) = previous.insert(family, key.clone()) {
                        assert!(
                            fabric_model::path_order::compare_paths(&last, &key).is_lt(),
                            "{endpoint} {scope} {family}: {last} does not precede {key}"
                        );
                    }
                    let absolute = match (scope.is_empty(), key.is_empty()) {
                        (true, _) => key,
                        (false, true) => scope.clone(),
                        (false, false) => format!("{scope}/{key}"),
                    };
                    let was = records.insert(
                        ((*family).to_owned(), absolute.clone()),
                        (scope.clone(), composed(body.clone(), &frame)),
                    );
                    assert!(
                        was.is_none(),
                        "{family} {absolute} listed twice: scope {:?} and {scope:?}",
                        was.map(|w| w.0)
                    );
                }
            }
            // Every page of a scope names its runs; the scopes are opened once.
            if cursor.is_none() {
                pending.extend(run_scopes(&page));
                unfolds_to_the_member_scopes(served, endpoint, families, &page, &frame);
            }
            match page["page"]["next_cursor"].as_str() {
                Some(next) => cursor = Some(next.to_owned()),
                None => break,
            }
        }
    }
    records
}

/// `GET /api/fabric/base` of a term-only session, scope by scope and page by page, holds the
/// records of the flat session's payload: the same keys, and each body equal once the flat one is
/// made relative to the scope that owns it (RT-ARCH-1039, stage 1 of the contract).
#[test]
fn fabric_base_pages_from_the_terms_hold_the_flat_payload() {
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        let flat_served = serve_expanded_oracle(&term);
        // The flat session pages the same listing from the whole design (scope = the root).
        let want = base_pages(&flat_served, 3);
        assert_eq!(
            want,
            base_pages(&flat_served, 100_000),
            "{name}: flat paging"
        );
        let served = serve_terms_only(&term);
        let got = base_pages(&served, 3);
        // The same records page by page and in one page.
        assert_eq!(got, base_pages(&served, 100_000), "{name}: paging");
        let mut expected = 0;
        for ((family, key), (_, body)) in &want {
            let (scope, listed) = got
                .get(&(family.clone(), key.clone()))
                .unwrap_or_else(|| panic!("{name}: {family} {key} is in no scope"));
            let mut relative = body.clone();
            fabric_viewer::term_scope::relative(&mut relative, scope);
            assert!(
                same(listed, &relative),
                "{name}: {family} {key}: {listed} vs {relative}"
            );
            expected += 1;
        }
        assert_eq!(
            got.len(),
            expected,
            "{name}: records the flat payload lacks"
        );
    }
}

#[test]
fn diagram_rack_rank_and_authored_units_match_the_flat_layout() {
    let source = design("striped-row-800g");
    let rack = "site/halls[0]/hall/planes[1]/rack";
    let spine = format!("{rack}/spines[0]/spine");
    let families = ["racks", "devices"];
    let (_term_root, term) = term_project(&source);
    let flat_served = serve_expanded_oracle(&term);
    let want = pages(&flat_served, "/api/layout", &families, 100_000);
    let served = serve_terms_only(&term);
    let got = pages(&served, "/api/layout", &families, 100_000);
    for (family, id, y) in [("racks", rack, 0.0), ("devices", spine.as_str(), 0.044)] {
        let key = (family.to_owned(), id.to_owned());
        let (scope, listed) = &got[&key];
        let mut expected = want[&key].1.clone();
        assert_eq!(expected["position_kind"], "diagram");
        assert!(same(&expected["x"], &json!(1.5)));
        assert!(same(&expected["y"], &json!(y)));
        fabric_viewer::term_scope::relative(&mut expected, scope);
        assert!(same(listed, &expected), "{id}: {listed} vs {expected}");
    }
}

fn striped_with_one_placed_rack() -> (tempfile::TempDir, std::path::PathBuf) {
    staged_striped_frames(
        "\ncurrent_block sr_site {\n    set_property RT_POSITION_MM {4500 2000 3000} [get_cells {halls[0]/hall/planes[0]/rack}]\n}\n",
    )
}

fn staged_striped_frames(script: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let original = design("striped-row-800g");
    let stage = tempfile::tempdir().unwrap();
    copy_dir(original.parent().unwrap(), stage.path());
    let source = stage.path().join("design.v");
    let manifest_path = source.with_file_name("design.json");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    std::fs::copy(
        original
            .parent()
            .unwrap()
            .join(manifest["specifications"][0].as_str().unwrap()),
        source.with_file_name("specifications.json"),
    )
    .unwrap();
    manifest["specifications"] = json!(["specifications.json"]);
    std::fs::write(manifest_path, manifest.to_string()).unwrap();
    let constraints = source.with_file_name("constraints.tcl");
    let authored = std::fs::read_to_string(&constraints).unwrap();
    std::fs::write(constraints, authored + script).unwrap();
    (stage, source)
}

#[test]
fn an_authored_rack_sets_the_world_origin_of_the_diagram_grid() {
    let (_stage, source) = striped_with_one_placed_rack();
    let physical = "site/halls[0]/hall/planes[0]/rack";
    let diagram = "site/halls[0]/hall/planes[1]/rack";
    let spine = format!("{diagram}/spines[0]/spine");
    let families = ["racks", "devices"];
    let (_term_root, term) = term_project(&source);
    let flat_served = serve_expanded_oracle(&term);
    let want = pages(&flat_served, "/api/layout", &families, 100_000);
    let served = serve_terms_only(&term);
    for (family, scope, id, position) in [
        ("racks", physical, physical, [4.5, 2.0, 3.0]),
        ("racks", diagram, diagram, [7.5, 0.0, 0.0]),
        ("devices", diagram, spine.as_str(), [7.5, 0.044, 0.0]),
    ] {
        let key = (family.to_owned(), id.to_owned());
        let page = served.json(&format!("/api/layout?scope={}", encoded(scope)));
        let frame = Frame::of(&page["frame"]);
        let mut expected = want[&key].1.clone();
        fabric_viewer::term_scope::relative(&mut expected, scope);
        let field = if family == "racks" { "id" } else { "path" };
        let listed = page["records"][family]
            .as_array()
            .unwrap()
            .iter()
            .find(|record| record[field] == expected[field])
            .unwrap_or_else(|| panic!("{id}: {page}"));
        let listed = composed(listed.clone(), &frame);
        for (axis, value) in ["x", "y", "z"].into_iter().zip(position) {
            assert!(
                same(&expected[axis], &json!(value)),
                "{id} {axis}: {expected}"
            );
        }
        assert!(same(&listed, &expected), "{id}: {listed} vs {expected}");
    }
}

#[test]
fn repeated_oriented_rack_frames_set_the_diagram_grid_once() {
    let (_stage, source) = staged_striped_frames(
        "\ncurrent_block sr_spine_hall {\n    set_property RT_POSITION_MM {4500 2000 3000} [get_cells {planes[0]/rack}]\n}\ncurrent_block sr_site {\n    set_property RT_POSITION_MM {12000 0 0} [get_cells {halls[1]/hall}]\n    set_property RT_ROTATION_DEG 180 [get_cells {halls[1]/hall}]\n}\n",
    );
    let (_term_root, term) = term_project(&source);
    let flat_served = serve_expanded_oracle(&term);
    let families = ["racks"];
    let want = pages(&flat_served, "/api/layout", &families, 100_000);
    let saved = serve_terms_only(&term);
    // A client drawing the unopened rack has the hall listing and its run.
    let hall = saved.json(&format!(
        "/api/layout?scope={}",
        encoded("site/halls[0]/hall")
    ));
    let diagram_run = hall["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|run| run["address"] == "site/halls[0]/hall/planes[{}]/rack" && run["first"] == 1)
        .unwrap();
    assert!(same(
        &diagram_run["diagram_frame"]["offset_m"],
        &json!([10.5, 0.0, 0.0])
    ));
    for hall_index in 0..=1 {
        let path = format!("site/halls[{hall_index}]/hall");
        let page = saved.json(&format!("/api/layout?scope={}", encoded(&path)));
        unfolds_to_the_member_scopes(
            &saved,
            "/api/layout",
            &families,
            &page,
            &Frame::of(&page["frame"]),
        );
    }
    for (address, xyz, provenance) in [
        (
            "site/halls[0]/hall/planes[0]/rack",
            [4.5, 2.0, 3.0],
            "materialized",
        ),
        (
            "site/halls[1]/hall/planes[0]/rack",
            [7.5, 2.0, -3.0],
            "materialized",
        ),
        (
            "site/halls[0]/hall/planes[1]/rack",
            [10.5, 0.0, 0.0],
            "diagram",
        ),
        (
            "site/halls[1]/hall/planes[1]/rack",
            [21.0, 0.0, 0.0],
            "diagram",
        ),
        (
            "site/halls[1]/hall/planes[2]/rack",
            [10.5, 0.0, 2.0],
            "diagram",
        ),
    ] {
        let mut expected = want[&("racks".to_string(), address.to_string())].1.clone();
        assert_eq!(expected["position_kind"], provenance);
        for (axis, value) in ["x", "y", "z"].into_iter().zip(xyz) {
            assert!(
                same(&expected[axis], &json!(value)),
                "{address} {axis}: {expected}"
            );
        }
        fabric_viewer::term_scope::relative(&mut expected, address);
        let page = saved.json(&format!("/api/layout?scope={}", encoded(address)));
        let row = composed(
            page["records"]["racks"][0].clone(),
            &Frame::of(&page["frame"]),
        );
        assert!(same(&row, &expected), "{address}: {row} vs {expected}");
    }
}

#[test]
fn repeated_outer_scope_frames_set_nested_racks_in_the_diagram_order() {
    let (_stage, source) = staged_striped_frames(
        "\ncurrent_block sr_spine_shell {\n    set_property RT_POSITION_MM {4500 2000 3000} [get_cells {core/planes[0]/rack}]\n}\ncurrent_block sr_site {\n    set_property RT_POSITION_MM {12000 0 0} [get_cells {halls[1]/hall}]\n    set_property RT_ROTATION_DEG 180 [get_cells {halls[1]/hall}]\n}\n",
    );
    let text = std::fs::read_to_string(&source).unwrap();
    let wrapper = "module sr_spine_shell #(parameter PLANES=8, PAIRS=1, S=1, PATCH_MM=3000)(inout wire [PLANES*PAIRS*S*4-1:0] trunk);\n    sr_spine_hall #(.PLANES(PLANES),.PAIRS(PAIRS),.S(S),.PATCH_MM(PATCH_MM)) core(.trunk(trunk));\nendmodule\n\nmodule sr_site;";
    let text = text
        .replacen(
            "            sr_spine_hall #(",
            "            sr_spine_shell #(",
            1,
        )
        .replacen("module sr_site;", wrapper, 1);
    std::fs::write(&source, text).unwrap();
    let (_term_root, term) = term_project(&source);
    let flat_served = serve_expanded_oracle(&term);
    let families = [
        "racks",
        "devices",
        "panels",
        "rack_equipment",
        "unplaced_devices",
    ];
    let want = pages(&flat_served, "/api/layout", &families, 100_000);
    let saved = serve_terms_only(&term);
    let listed = pages(&saved, "/api/layout", &families, 100_000);
    assert_eq!(want.len(), listed.len());
    for (key, (_, body)) in &want {
        let (scope, found) = &listed[key];
        let mut expected = body.clone();
        fabric_viewer::term_scope::relative(&mut expected, scope);
        assert!(same(found, &expected), "{key:?}: {found} vs {expected}");
    }
    for (address, point) in [
        ("site/halls[0]/hall/core/planes[0]/rack", [4.5, 2.0, 3.0]),
        ("site/halls[1]/hall/core/planes[0]/rack", [7.5, 2.0, -3.0]),
        ("site/halls[0]/hall/core/planes[1]/rack", [10.5, 0.0, 0.0]),
    ] {
        let mut flat = want[&("racks".to_string(), address.to_string())].1.clone();
        for (axis, value) in ["x", "y", "z"].into_iter().zip(point) {
            assert!(same(&flat[axis], &json!(value)), "{address} {axis}: {flat}");
        }
        fabric_viewer::term_scope::relative(&mut flat, address);
        let page = saved.json(&format!("/api/layout?scope={}", encoded(address)));
        let row = composed(
            page["records"]["racks"][0].clone(),
            &Frame::of(&page["frame"]),
        );
        assert!(same(&row, &flat), "{address}: {row} vs {flat}");
    }
}

#[test]
fn rack_templates_preserve_distinct_placement_provenance_and_poses() {
    let (_stage, source) = striped_with_one_placed_rack();
    let (_term_root, term) = term_project(&source);
    let flat_served = serve_expanded_oracle(&term);
    let served = serve_terms_only(&term);
    for (hall, offset, provenance) in [
        (0, [4.5, 2.0, 3.0], "materialized"),
        (1, [0.0, 0.0, 0.0], "diagram"),
    ] {
        let scope = format!("site/halls[{hall}]/hall");
        let address = format!("{scope}/planes[0]/rack");
        let hall = served.json(&format!("/api/layout?scope={}", encoded(&scope)));
        let child = served.json(&format!("/api/layout?scope={}", encoded(&address)));
        assert!(same(&child["frame"]["offset_m"], &json!(offset)));
        assert_eq!(child["records"]["racks"][0]["position_kind"], provenance);
        assert_eq!(
            run_scopes(&hall)
                .iter()
                .filter(|member| **member == address)
                .count(),
            1
        );
        unfolds_to_the_member_scopes(
            &served,
            "/api/layout",
            &["racks"],
            &hall,
            &Frame::of(&hall["frame"]),
        );
    }
    let families = ["racks", "devices"];
    let flat = pages(&flat_served, "/api/layout", &families, 100_000);
    let saved = pages(&served, "/api/layout", &families, 100_000);
    assert_eq!(flat.len(), saved.len());
    for (key, (_, body)) in flat {
        let (scope, listed) = &saved[&key];
        let mut expected = body.clone();
        fabric_viewer::term_scope::relative(&mut expected, scope);
        assert!(same(listed, &expected), "{key:?}: {listed} vs {expected}");
    }
}

/// `GET /api/layout` of a term-only session, scope by scope and page by page, holds the flat
/// session's layout record for record (stage 1 of the contract).
#[test]
fn layout_pages_from_the_terms_hold_the_flat_payload() {
    let families = [
        "racks",
        "devices",
        "panels",
        "rack_equipment",
        "unplaced_devices",
    ];
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        let flat_served = serve_expanded_oracle(&term);
        let want = pages(&flat_served, "/api/layout", &families, 3);
        let served = serve_terms_only(&term);
        let got = pages(&served, "/api/layout", &families, 3);
        assert_eq!(
            got,
            pages(&served, "/api/layout", &families, 100_000),
            "{name}: paging"
        );
        let mut expected = 0;
        for ((family, key), (_, body)) in &want {
            let (scope, listed) = got
                .get(&(family.clone(), key.clone()))
                .unwrap_or_else(|| panic!("{name}: {family} {key} is in no scope"));
            let mut relative = body.clone();
            fabric_viewer::term_scope::relative(&mut relative, scope);
            assert!(
                same(listed, &relative),
                "{name}: {family} {key}: {listed} vs {relative}"
            );
            expected += 1;
        }
        assert_eq!(got.len(), expected, "{name}: records the flat layout lacks");
    }
}

/// Compare the scope and child run frames with the independent flat placement.
#[test]
fn layout_and_base_compose_through_rotated_frames() {
    let (_staged, source) = small_2gw_with_halls(4);
    let constraints = source.with_file_name("constraints.tcl");
    let text = std::fs::read_to_string(&constraints).unwrap();
    // This staging places only two halls per floor. Turn the second hall explicitly.
    let clause = "        set cell [get_cells [format {halls[%d]/hall} $h]]";
    assert!(text.contains(clause));
    std::fs::write(
        constraints,
        text.replacen(
            clause,
            &format!("        if {{$h == 1}} {{set turn 180}}\n{clause}"),
            1,
        ),
    )
    .unwrap();
    let (_term_root, term) = term_project(&source);
    let flat_served = serve_expanded_oracle(&term);
    let served = serve_terms_only(&term);
    for (hall, level_y) in [(0, 0.0), (1, 5.0)] {
        let address = format!("DC/spine_halls[{hall}]/hall/racks[0]/rack");
        let page = served.json(&format!("/api/layout?scope={}", encoded(&address)));
        let devices = page["records"]["devices"].as_array().unwrap();
        assert_eq!(devices.len(), 16);
        let spine = devices
            .iter()
            .find(|device| device["path"] == "spines[0]/spine")
            .unwrap();
        let world = composed(spine.clone(), &Frame::of(&page["frame"]));
        assert!(same(&world["y"], &json!(level_y + 0.044)));
    }
    let mut turned = 0;
    for (endpoint, families) in [
        (
            "/api/layout",
            vec![
                "racks",
                "devices",
                "panels",
                "rack_equipment",
                "unplaced_devices",
            ],
        ),
        (
            "/api/fabric/base",
            vec!["racks", "panels", "devices", "transceivers"],
        ),
    ] {
        let hall = "DC/multi_floor/floors[1]/level/halls[1]/hall";
        let rack = format!("{hall}/pairs[0]/racks[0]/rack");
        let hall_page = served.json(&format!("{endpoint}?scope={}", encoded(hall)));
        assert_eq!(
            run_scopes(&hall_page)
                .iter()
                .filter(|scope| **scope == rack)
                .count(),
            1,
            "{endpoint}: the framed rack must occur in exactly one run"
        );
        let rack_page = served.json(&format!("{endpoint}?scope={}", encoded(&rack)));
        let rack_facts = rack_page["records"]["racks"].as_array().unwrap();
        assert_eq!(rack_facts.len(), 1, "{endpoint}: {rack}");
        assert_eq!(rack_facts[0]["hall_id"], hall, "{endpoint}: {rack}");
        let pose = Frame::of(&rack_page["frame"]);
        // The selected hall is at [-19.8, 5.0, -61.6]. Its row-end rack is
        // 3.6 m along the hall's positive x axis before the half turn.
        assert_eq!(pose.rotation_udeg, 180_000_000);
        assert!(same(&json!(pose.offset), &json!([-23.4, 5.0, -61.6])));
        let want = pages(&flat_served, endpoint, &families, 100_000);
        let got = pages(&served, endpoint, &families, 100_000);
        for ((family, key), (_, body)) in &want {
            let (scope, listed) = got
                .get(&(family.clone(), key.clone()))
                .unwrap_or_else(|| panic!("{endpoint}: {family} {key} is in no scope"));
            let mut relative = body.clone();
            fabric_viewer::term_scope::relative(&mut relative, scope);
            assert!(
                same(listed, &relative),
                "{endpoint} {family} {key}: {listed} vs {relative}"
            );
        }
        assert_eq!(got.len(), want.len(), "{endpoint}: record counts");
    }
    // Some frame of the design is turned: a law that never sees a rotation proves no rotation.
    let mut pending = vec![String::new()];
    while let Some(scope) = pending.pop() {
        let page = served.json(&format!(
            "/api/layout?scope={}&limit=100000",
            encoded(&scope)
        ));
        if page["frame"]["rotation_udeg"].as_i64().unwrap() != 0 {
            turned += 1;
        }
        pending.extend(run_scopes(&page));
    }
    assert!(turned > 0, "no scope of the staged design is turned");
}

/// `GET /api/fabric/cables` of a term-only session, scope by scope, holds the flat session's
/// connectors and cables: the cables a scope's own rows hold are listed by that scope.
#[test]
fn cable_pages_from_the_terms_hold_the_flat_payload() {
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        let flat = serve_expanded_oracle(&term);
        let term = serve_terms_only(&term);
        compare_cable_pages(name, &flat, &term);
    }
}

fn compare_cable_pages(name: &str, flat: &Served, term: &Served) {
    let families = ["connectors", "cables", "strands"];
    let want = pages(flat, "/api/fabric/cables", &families, 3);
    assert!(!want.is_empty(), "{name}: the flat design has cables");
    let got = pages(term, "/api/fabric/cables", &families, 3);
    assert_eq!(
        got,
        pages(term, "/api/fabric/cables", &families, 100_000),
        "{name}: paging"
    );
    for ((family, key), (_, body)) in &want {
        let (scope, listed) = got
            .get(&(family.clone(), key.clone()))
            .unwrap_or_else(|| panic!("{name}: {family} {key} is in no scope"));
        let mut relative = body.clone();
        fabric_viewer::term_scope::relative(&mut relative, scope);
        for field in cable_endpoint_fields(family) {
            // A page has scope-relative record IDs and absolute endpoint references.
            relative[*field] = body[*field].clone();
        }
        if family == "strands" {
            for end in ["end_a", "end_b"] {
                relative[end]["connector_id"] = body[end]["connector_id"].clone();
            }
        }
        assert!(
            same(listed, &relative),
            "{name} {family} {key}: {listed} vs {relative}"
        );
    }
    assert_eq!(got.len(), want.len(), "{name}: record counts");
}

/// The device detail endpoints answer by address from the terms alone, byte for byte as the flat
/// session does (RT-ARCH-1039, V1-VD): every switch, compute node, panel, cable and panel-face
/// connector the sample holds, on the small designs and on the two-gw staging with its halls
/// turned (rotated frames).
#[test]
fn device_detail_from_the_terms_equals_the_flat_session() {
    let (_source, path) = small_2gw_with_halls(4);
    let (_term_root, term) = term_project(&path);
    let (fabric, flat) = serve_expanded_oracle_with_fabric(&term);
    assert!(
        compare_device_details(
            "two-gw four halls",
            &fabric,
            &flat,
            &serve_terms_only(&term),
            23,
        ) >= 3
    );
}

fn compare_device_details(
    name: &str,
    fabric: &fabric_model::FabricDef,
    flat: &Served,
    term: &Served,
    step: usize,
) -> usize {
    let mut asked = Vec::new();
    let sample = |all: Vec<String>| -> Vec<String> { all.into_iter().step_by(step).collect() };
    let switches: Vec<String> = fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|g| &g.switches))
        .map(|s| s.path.clone())
        .collect();
    let computes: Vec<String> = fabric
        .computes
        .iter()
        .chain(fabric.groups.iter().flat_map(|g| &g.computes))
        .map(|s| s.path.clone())
        .collect();
    for path in sample(switches) {
        asked.push(format!("/api/switch-detail?path={}", encoded(&path)));
        asked.push(format!("/api/switch/{}", encoded(&path)));
        asked.push(format!(
            "/api/detail?kind=device&address={}",
            encoded(&path)
        ));
    }
    for path in sample(computes) {
        asked.push(format!("/api/compute/{}", encoded(&path)));
        asked.push(format!(
            "/api/detail?kind=device&address={}",
            encoded(&path)
        ));
    }
    for panel in sample(fabric.panels.iter().map(|p| p.id.clone()).collect()) {
        asked.push(format!("/api/panel/{}", encoded(&panel)));
        asked.push(format!(
            "/api/detail?kind=panel&address={}",
            encoded(&panel)
        ));
        asked.push(format!(
            "/api/detail?kind=connector&address={}",
            encoded(&format!("{panel}.p0.front"))
        ));
    }
    let cables: Vec<String> = fabric
        .connections
        .iter()
        .flat_map(|c| c.segment_cable_ids.clone())
        .collect();
    for cable in sample(cables) {
        asked.push(format!(
            "/api/detail?kind=cable&address={}",
            encoded(&cable)
        ));
    }
    for connector in sample(fabric.connectors.iter().map(|c| c.id.to_string()).collect()) {
        asked.push(format!(
            "/api/detail?kind=connector&address={}",
            encoded(&connector)
        ));
    }
    asked.push("/api/switch-detail?path=no-such".into());
    asked.push("/api/panel/no-such".into());
    asked.push("/api/compute/no-such".into());
    asked.push("/api/detail?kind=device&address=no-such".into());
    let mut real = 0;
    for uri in asked {
        let a = flat.call("GET", &uri, None);
        let b = term.call("GET", &uri, None);
        assert_eq!(a.status, b.status, "{name}: {uri}: status");
        assert!(
            a.body == b.body,
            "{name}: {uri}: the bodies differ:\n{}\n{}",
            String::from_utf8_lossy(&a.body),
            String::from_utf8_lossy(&b.body)
        );
        real += usize::from(a.status == 200);
    }
    real
}

/// A detached archive and its sealed database serve the same public scope page.
#[test]
fn the_normalized_viewer_serves_the_same_inventory_from_the_directory_and_database() {
    let source = design("striped-row-800g");
    let mut baseline = None;
    let (_root, model) = term_project(&source);
    for input in [model.clone(), model.join(MODEL_FILE)] {
        let served = serve(prepare_view_session(&input, None).unwrap());
        for (path, guidance) in [
            ("/api/fabric", "removed: read /api/fabric/base, /api/layout and /api/fabric/cables by scope=<address>"),
            ("/api/packed/cables/hall/0", "removed: a hall is a scope, use scope=<address>"),
        ] {
            let answer = served.call("GET", path, None);
            assert_eq!(answer.status, 404, "{path}");
            assert_eq!(answer.body, guidance.as_bytes(), "{path}");
        }
        let inventory = served.json("/api/fabric/base?limit=2");
        assert!(!inventory["runs"].as_array().unwrap().is_empty());
        assert!(!inventory["terms"].as_object().unwrap().is_empty());
        assert_eq!(inventory["page"]["limit"], 2);
        if let Some(expected) = &baseline {
            assert_eq!(&inventory, expected);
        } else {
            baseline = Some(inventory);
        }
    }
}

/// A saved-only viewer still serves the same exact found and unknown panel responses.
#[test]
fn a_saved_panel_matches_the_archived_viewer() {
    let source = design("striped-row-800g");
    let (_root, term) = term_project(&source);
    let served = serve_terms_only(&term);
    let (fabric, oracle) = serve_expanded_oracle_with_fabric(&term);
    let panel = &fabric.panels[0].id;
    let path = format!("/api/panel/{}", encoded(panel));
    for (url, status) in [(path.as_str(), 200), ("/api/panel/no-such-panel", 404)] {
        let want = oracle.call("GET", url, None);
        let got = served.call("GET", url, None);
        assert_eq!(want.status, status, "{url}");
        assert_eq!(got.status, want.status, "{url}");
        assert_eq!(got.body, want.body, "{url}");
    }
}

#[test]
fn sealed_logical_links_page_and_resolve_by_address() {
    for name in [
        "lane-shuffle-800g",
        "minimal-leaf-spine",
        "binary-cable-shuffle",
    ] {
        let staged = tempfile::tempdir().unwrap();
        let source = stage_logical_design(name, staged.path());
        let (_new, archive) = term_project(&source);
        assert!(seal_of(&archive).graph.is_none());
        drop(staged);
        assert!(!source.exists());

        let flat = serve_expanded_oracle(&archive);
        let saved = serve(prepare_view_session(&archive.join(MODEL_FILE), None).unwrap());
        let expected = flat.json("/api/logical");
        let first = saved.json("/api/logical?limit=2");
        assert_eq!(first["links"].as_array().unwrap().len(), 2, "{name}");
        let first_cursor = first["page"]["next_cursor"].as_str().unwrap().to_owned();
        let reference = logical_reference(&expected);
        assert_eq!(
            expected["total_links"],
            reference.len(),
            "{name}: whole bounded oracle"
        );
        let mut seen = std::collections::BTreeSet::new();
        let mut page = first.clone();
        loop {
            assert_eq!(page["scope"], "", "{name}");
            assert_eq!(page["total_links"], expected["total_links"], "{name}");
            assert_eq!(
                page["total_port_links"], expected["total_port_links"],
                "{name}"
            );
            check_saved_logical_page(&page, &expected, &reference)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            for link in page["links"].as_array().unwrap() {
                assert!(
                    seen.insert(link["identity"].to_string()),
                    "{name}: repeated link {link}"
                );
            }
            let Some(cursor) = page["page"]["next_cursor"].as_str() else {
                break;
            };
            page = saved.json(&format!("/api/logical?limit=71&cursor={}", encoded(cursor)));
        }
        assert_eq!(seen.len(), reference.len(), "{name}: complete link pages");

        let old_link = if name == "binary-cable-shuffle" {
            expected["links"]
                .as_array()
                .unwrap()
                .iter()
                .find(|link| link["source_device"] == "left" && link["target_device"] == "right")
                .unwrap()
        } else {
            &expected["links"][0]
        };
        let scope = old_link["target_device"].as_str().unwrap();
        let relative = saved.json(&format!("/api/logical?scope={}&limit=100", encoded(scope)));
        assert_eq!(relative["scope"], scope, "{name}");
        check_saved_logical_page(&relative, &expected, &reference)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let incident = reference
            .values()
            .filter(|link| link["source_device"] == scope || link["target_device"] == scope)
            .count();
        assert_eq!(
            relative["total_links"], incident,
            "{name}: links cross the leaf scope"
        );
        let new_link = relative["links"]
            .as_array()
            .unwrap()
            .iter()
            .find(|link| link["identity"] == old_link["identity"])
            .unwrap();
        let old_id = old_link["id"].as_str().unwrap();
        let new_id = new_link["id"].as_str().unwrap();
        let wanted = flat.json(&format!("/api/logical/link/{old_id}"));
        let fresh = serve(prepare_view_session(&archive.join(MODEL_FILE), None).unwrap());
        let got = fresh.json(&format!("/api/logical/link/{}", encoded(new_id)));
        assert!(
            !wanted["connections"].as_array().unwrap().is_empty(),
            "{name}"
        );
        assert_eq!(
            comparable_logical_detail(got),
            comparable_logical_detail(wanted),
            "{name}: exact logical detail"
        );

        let mut geometry = first.clone();
        geometry["materialized"]["cables"][0]["path"][0]["x"] = json!(123456789.0);
        assert!(check_saved_logical_page(&geometry, &expected, &reference)
            .unwrap_err()
            .contains("does not join"));
        let mut broken = first;
        broken["links"][0]["target_device"] = json!("forged-endpoint");
        assert!(check_saved_logical_page(&broken, &expected, &reference)
            .unwrap_err()
            .contains("link fields"));
        for (request, status) in [
            ("/api/logical?scope=missing".into(), 404),
            ("/api/logical?limit=0".into(), 400),
            ("/api/logical/link/unsupported-id".into(), 400),
            (format!("/api/logical/link/{old_id}"), 404),
            (
                format!(
                    "/api/logical/link/{}",
                    encoded(r#"logical/["missing-a","missing-b","fiber"]"#)
                ),
                404,
            ),
            (
                format!(
                    "/api/logical?scope={}&cursor={}",
                    encoded(scope),
                    encoded(&first_cursor)
                ),
                400,
            ),
        ] {
            assert_eq!(
                saved.call("GET", &request, None).status,
                status,
                "{name}: {request}"
            );
        }
    }
}

#[test]
fn a_saved_logical_link_resolves_an_authored_harness_leg() {
    for name in ["cable-harness", "multilane-harness"] {
        let project = tempfile::tempdir().unwrap();
        let original = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog")
            .join(name);
        copy_dir(&original, project.path());
        let source = project.path().join("design.v");
        let (_term_root, term_dir) = term_project(&source);
        assert!(seal_of(&term_dir).graph.is_none());
        drop(project);
        assert!(!source.exists());

        let flat = serve_expanded_oracle(&term_dir);
        let term = serve(prepare_view_session(&term_dir, None).unwrap());
        let old = flat.json("/api/logical");
        let page = term.json("/api/logical");
        let reference = logical_reference(&old);
        assert_eq!(page["total_links"], old["total_links"], "{name}");
        assert_eq!(page["total_port_links"], old["total_port_links"], "{name}");
        check_saved_logical_page(&page, &old, &reference)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let links = page["links"].as_array().unwrap();
        assert_eq!(links.len(), reference.len(), "{name}");
        assert!(links.len() >= 2, "{name}");
        for link in links {
            let old_id = reference[&link["identity"].to_string()]["id"]
                .as_str()
                .unwrap();
            let saved_id = link["id"].as_str().unwrap();
            let old_detail = flat.json(&format!("/api/logical/link/{old_id}"));
            let paths = old_detail["connections"].as_array().unwrap();
            assert!(!paths.is_empty());
            for path in paths {
                assert_eq!(path["physical_path"].as_array().unwrap().len(), 1, "{name}");
                let segment = &path["physical_path"][0];
                assert_eq!(segment["role"], "assembly_leg", "{name}");
                assert_eq!(segment["cable_id"], "harness", "{name}");
            }
            let saved_detail = term.json(&format!("/api/logical/link/{}", encoded(saved_id)));
            assert_eq!(
                comparable_logical_detail(saved_detail),
                comparable_logical_detail(old_detail),
                "{name}"
            );
        }
    }
}

fn logical_reference(archive: &Value) -> std::collections::BTreeMap<String, &Value> {
    archive["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|link| (link["identity"].to_string(), link))
        .collect()
}

fn comparable_logical_detail(mut value: Value) -> Value {
    value.as_object_mut().unwrap().remove("id");
    for path in value["connections"].as_array_mut().unwrap() {
        path.as_object_mut().unwrap().remove("id");
    }
    value
}

fn check_saved_logical_page(
    page: &Value,
    archived: &Value,
    reference: &std::collections::BTreeMap<String, &Value>,
) -> Result<(), String> {
    let scope = page["scope"].as_str().unwrap();
    let links = page["links"].as_array().unwrap();
    let geometry = page["materialized"]["cables"].as_array().unwrap();
    let nodes = page["materialized"]["nodes"].as_array().unwrap();
    let old_nodes = archived["nodes"].as_array().unwrap();
    let old_geometry_nodes = archived["materialized"]["nodes"].as_array().unwrap();
    if page["diagnostic_rendering_authority"] != archived["diagnostic_rendering_authority"]
        || page["materialized"]["units"] != "m"
        || page["shown_links"] != links.len()
        || geometry.len() != links.len()
    {
        return Err("logical page envelope differs".into());
    }
    for node in page["nodes"].as_array().unwrap() {
        if !old_nodes.contains(node) {
            return Err(format!("logical node differs: {node}"));
        }
    }
    for node in nodes {
        let mut old_node = old_geometry_nodes
            .iter()
            .find(|old| old["path"] == node["path"])
            .ok_or_else(|| format!("unknown rendered logical node {node}"))?
            .clone();
        if node["position_kind"] == "diagram" {
            old_node["position"] = node["position"].clone();
        }
        if *node != old_node {
            return Err(format!(
                "rendered logical node differs: {node} vs {old_node}"
            ));
        }
    }
    for (link, cable) in links.iter().zip(geometry) {
        let mut old = (*reference
            .get(&link["identity"].to_string())
            .ok_or_else(|| format!("unknown logical link {link}"))?)
        .clone();
        let id = old["id"].clone();
        old["id"] = link["id"].clone();
        if *link != old {
            return Err(format!("logical link fields differ: {link} vs {old}"));
        }
        let mut old_cable = archived["materialized"]["cables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|cable| cable["id"] == id)
            .unwrap()
            .clone();
        let source = nodes
            .iter()
            .find(|node| node["id"] == cable["source"])
            .unwrap();
        let target = nodes
            .iter()
            .find(|node| node["id"] == cable["target"])
            .unwrap();
        let touches = |path: &Value| {
            let path = path.as_str().unwrap();
            scope.is_empty()
                || path == scope
                || path
                    .strip_prefix(scope)
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        if !touches(&source["path"]) && !touches(&target["path"]) {
            return Err(format!("logical link outside scope {scope}: {link}"));
        }
        let path = cable["path"].as_array().unwrap();
        if path.first() != Some(&source["position"]) || path.last() != Some(&target["position"]) {
            return Err(format!(
                "logical geometry does not join its endpoints: {cable}"
            ));
        }
        old_cable["id"] = cable["id"].clone();
        if source["position_kind"] == "diagram" || target["position_kind"] == "diagram" {
            // Diagrams may be rearranged for the nodes visible on one page.
            old_cable["path"] = cable["path"].clone();
        }
        if *cable != old_cable {
            return Err(format!(
                "logical cable fields differ: {cable} vs {old_cable}"
            ));
        }
    }
    Ok(())
}

fn stage_logical_design(name: &str, workspace: &Path) -> std::path::PathBuf {
    let original = design(name);
    let original = original.parent().unwrap();
    let repository = original.join("../../..");
    let project = workspace.join("examples/designs").join(name);
    copy_dir(original, &project);
    let entry: Value =
        serde_json::from_slice(&std::fs::read(project.join("design.json")).unwrap()).unwrap();
    let stage_input = |input: &str| {
        let source = repository.join(input);
        let target = workspace.join(input);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        if source.is_dir() {
            copy_dir(&source, &target);
        } else {
            std::fs::copy(source, target).unwrap();
        }
    };
    for field in ["sources", "library_dirs", "specifications"] {
        for path in entry[field].as_array().into_iter().flatten() {
            if let Some(input) = path.as_str().unwrap().strip_prefix("../../../") {
                stage_input(input);
            }
        }
    }
    for declaration in entry["generation_locks"].as_array().into_iter().flatten() {
        let lock = declaration["path"].as_str().unwrap();
        let root = declaration["root"].as_str().unwrap();
        let document: Value =
            serde_json::from_slice(&std::fs::read(original.join(lock)).unwrap()).unwrap();
        let generator = document["generator"]["path"].as_str().unwrap();
        let files =
            std::iter::once(generator).chain(["inputs", "outputs"].into_iter().flat_map(|kind| {
                document[kind]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
            }));
        for name in files {
            let destination = project.join(root).join(name);
            std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
            std::fs::copy(original.join(root).join(name), destination).unwrap();
        }
    }
    project.join("design.v")
}

#[test]
fn view_of_supported_cpu_sources_uses_the_term_session() {
    let source = design("fill-in-cpu-node");
    let output = tempfile::tempdir().unwrap();
    let session = prepare_view_session(&source, Some(output.path().to_owned())).unwrap();
    assert!(session.term.is_some());
    assert_eq!(
        session.system_model_path,
        Some(output.path().join(MODEL_FILE))
    );
    fabric_engine::model_store::physical::open_sealed(
        &output.path().join(MODEL_FILE),
        &seal_of(output.path()),
    )
    .unwrap();

    let viewer = serve(session);
    assert_eq!(viewer.call("GET", "/api/system-model", None).status, 404);
    let path = "Lab/FillIn/machine/host";
    let compute = viewer.json(&format!("/api/compute/{}", encoded(path)));
    assert_eq!(compute["path"], path);
    assert_eq!(compute["num_nics"], 1);
}

/// Both placements retain their devices in a source-hidden normalized session.
#[test]
fn view_and_inspect_preserve_the_two_internal_cpu_labs() {
    let original = design("fill-in-cpu-node");
    let fixture = tempfile::tempdir().unwrap();
    copy_dir(original.parent().unwrap(), fixture.path());
    let source = fixture.path().join("design.v");
    let authored = std::fs::read_to_string(&source).unwrap();
    assert!(authored.contains("fill_in_lab Lab();"));
    std::fs::write(
        &source,
        authored.replace("fill_in_lab Lab();", "fill_in_lab Lab(), Spare();"),
    )
    .unwrap();
    let manifest_path = fixture.path().join("design.json");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    for group in ["sources", "specifications"] {
        for entry in manifest[group].as_array_mut().unwrap() {
            let relative = Path::new(entry.as_str().unwrap());
            if relative == Path::new("design.v") {
                continue;
            }
            let name = relative.file_name().unwrap().to_str().unwrap();
            std::fs::copy(
                original.parent().unwrap().join(relative),
                fixture.path().join(name),
            )
            .unwrap();
            *entry = json!(name);
        }
    }
    std::fs::write(manifest_path, manifest.to_string()).unwrap();

    let output = tempfile::tempdir().unwrap();
    prepare_view_session(&source, Some(output.path().to_owned())).unwrap();
    crate::cmd::cmd_inspect(&source).unwrap();
    drop(fixture);
    assert!(!source.exists());

    crate::cmd::cmd_inspect(&output.path().join(MODEL_FILE)).unwrap();
    let viewer = serve(prepare_view_session(output.path(), None).unwrap());
    assert_eq!(viewer.call("GET", "/api/system-model", None).status, 404);
    let legacy_viewer = serve_expanded_oracle(output.path());
    for lab in ["Lab", "Spare"] {
        let path = format!("{lab}/FillIn/machine/host");
        let url = format!("/api/compute/{}", encoded(&path));
        let actual = viewer.json(&url);
        let expected = legacy_viewer.json(&url);
        assert_eq!(actual["path"], path);
        assert_eq!(actual["num_nics"], 1);
        assert_eq!(actual, expected);
    }
}

#[test]
fn named_unranked_switch_path_refusal_keeps_flat_device_order_without_sources() {
    for (leaf_tier, spine_tier, first_switch, expected_tier) in [
        ("access", "endpoint", "leaf_a", "access"),
        ("endpoint", "access", "leaf_a", "endpoint"),
        ("access", "endpoint", "a_spine", "endpoint"),
        ("access", "endpoint", "e_later_generic", "endpoint"),
        ("access", "endpoint", "numbered[10]/late/spine", "endpoint"),
    ] {
        let stage = tempfile::tempdir().unwrap();
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repository.join(shared), stage.path().join(shared)).unwrap();
        }
        let source = stage.path().join("examples/designs/named-generic");
        copy_dir(design("minimal-leaf-spine").parent().unwrap(), &source);
        let input = source.join("design.v");
        let (first_leaf, second_leaf, generic_spine) = match first_switch {
            "a_spine" => {
                let text = std::fs::read_to_string(&input).unwrap();
                assert!(text.contains("rt_spine16 spine("));
                std::fs::write(
                    &input,
                    text.replace("rt_spine16 spine(", "rt_spine16 a_spine("),
                )
                .unwrap();
                ("leaf_a", Some("leaf_b"), "a_spine")
            }
            "e_later_generic" => {
                // The initial leaf establishes group zero, then a spine establishes group
                // one. The earlier generic leaf follows the spine. After the second leaf, the
                // later generic switch carries group zero and comes first in GraphIR.
                let text = std::fs::read_to_string(&input)
                    .unwrap()
                    .replace("rt_leaf16 leaf_a(", "rt_leaf16 c_first_generic(")
                    .replace("rt_leaf16 leaf_b(", "rt_leaf16 d_group_zero(")
                    .replace("rt_spine16 spine(", "rt_spine16 b_group_one(")
                    .replace(
                        "    assign leaf_uplinks",
                        "    wire [15:0] additional_leaf, late_generic;\n\
                         rt_leaf16 a_group_zero(.p(additional_leaf));\n\
                         rt_spine16 e_later_generic(.p(late_generic));\n\
                         rt_fiber #(.LENGTH_MM(3000)) extra_a(.a(additional_leaf[0]), .b(spine_ports[8]));\n\
                         rt_fiber #(.LENGTH_MM(3000)) extra_b(.a(late_generic[0]), .b(spine_ports[9]));\n\
                         assign leaf_uplinks",
                    );
                std::fs::write(&input, text).unwrap();
                ("c_first_generic", None, "e_later_generic")
            }
            "numbered[10]/late/spine" => {
                // Stored coordinates place [2] before [10]. The flat producer visits
                // elaborated cell names in text order, so [10] comes first.
                let text = std::fs::read_to_string(&input)
                    .unwrap()
                    .replace("    rt_leaf16 leaf_a(.p(leaf0));\n", "")
                    .replace(
                        "    rt_spine16 spine(.p(spine_ports));",
                        "    genvar s;\n\
                         generate for (s=2; s<=10; s=s+8) begin: numbered\n\
                             if (s==2) begin: early\n\
                                 rt_leaf16 leaf_a(.p(leaf0));\n\
                             end else begin: late\n\
                                 rt_spine16 spine(.p(spine_ports));\n\
                             end\n\
                         end endgenerate",
                    );
                std::fs::write(&input, text).unwrap();
                ("numbered[2]/early/leaf_a", None, "numbered[10]/late/spine")
            }
            _ => ("leaf_a", Some("leaf_b"), "spine"),
        };
        let mut script = format!(
            "set_property RT_SWITCH_TIER {leaf_tier} [get_cells {{{first_leaf}}}]\n\
             set_property RT_SWITCH_TIER {spine_tier} [get_cells {{{generic_spine}}}]\n"
        );
        if let Some(second_leaf) = second_leaf {
            script.push_str(&format!(
                "set_property RT_SWITCH_TIER {leaf_tier} [get_cells {second_leaf}]\n"
            ));
        }
        std::fs::write(source.join("constraints.tcl"), script).unwrap();
        let (_term_root, term_dir) = term_project(&input);
        assert!(seal_of(&term_dir).graph.is_none());
        std::fs::remove_dir_all(&source).unwrap();
        let (_graph_tmp, flat_dir, _fabric, graph) = expanded_graph_dir(&term_dir);
        let tiers = graph.switch_tiers().unwrap();
        let owner = graph
            .vertices()
            .map(|vertex| vertex.parent_device().unwrap())
            .find(|device| {
                device.kind() == fabric_graph::HierarchyKind::Switch
                    && device.switch_tier_ordinal().is_some_and(|tier| {
                        tiers[tier as usize].role == fabric_graph::SwitchTierRole::Generic
                    })
            })
            .unwrap();
        assert_eq!(owner.label(), first_switch);
        drop(graph);

        let flat = serve_expanded_oracle(&term_dir);
        let term = serve_terms_only(&term_dir);
        let from = "hosts[0]/server/nic0";
        let to = "hosts[4]/server/nic0";
        let base = format!("/api/path?from={}&to={}", encoded(from), encoded(to));
        let ranked = format!("{base}&routing=valley-free");
        let expected = flat.call("GET", &ranked, None);
        assert_eq!(expected.status, 400);
        let message = format!("switch tier '{expected_tier}' has no leaf/spine/core role");
        assert!(String::from_utf8_lossy(&expected.body).contains(&message));
        assert_eq!(term.call("GET", &ranked, None), expected, "{first_switch}");

        let expected_path = flat.call("GET", &base, None);
        assert_eq!(expected_path.status, 200, "{expected_path:?}");
        assert_eq!(term.call("GET", &base, None), expected_path);

        let trace = |input| {
            crate::cmd::cmd_trace(
                input,
                from,
                to,
                &[],
                fabric_analysis::RoutingPolicy::ValleyFree,
                false,
            )
            .unwrap_err()
        };
        assert_eq!(
            format!("{:#}", trace(&term_dir)),
            format!("{:#}", trace(&flat_dir))
        );

        if first_switch == "leaf_a" && leaf_tier == "access" {
            // Both leaves use one physical term. Contradict their stored names without
            // changing the local graph role, then reseal to exercise the evidence check.
            use fabric_engine::model_store;
            let seal = seal_of(&term_dir);
            let damaged = tempfile::tempdir().unwrap();
            copy_dir(&term_dir, damaged.path());
            let sqlite = damaged.path().join(MODEL_FILE);
            let db = rusqlite::Connection::open(&sqlite).unwrap();
            assert_eq!(
                db.execute(
                    "update physical_fact set value = json_set(value, '$.tier', 'endpoint')
                     where collection = 'switches' and json_extract(value, '$.path') = 'leaf_a'",
                    [],
                )
                .unwrap(),
                1
            );
            drop(db);
            let resealed = model_store::physical::seal(&sqlite).unwrap();
            assert_ne!(resealed.model_id, seal.model_id);
            std::fs::write(damaged.path().join(SEAL_FILE), resealed.to_json().unwrap()).unwrap();
            let response = serve_terms_only(damaged.path()).call("GET", &ranked, None);
            assert_eq!(response.status, 400);
            assert!(String::from_utf8_lossy(&response.body)
                .contains("the sealed graph lacks a ranked or terminal role"));
        }
    }
}

#[test]
fn source_free_saved_paths_apply_public_cable_failures() {
    let source = tempfile::tempdir().unwrap();
    copy_dir(design("site-to-die").parent().unwrap(), source.path());
    let project = source.path().join("design.v");
    let (_term_root, term_dir) = term_project(&project);
    assert!(!term_dir.join("meta.json").exists());
    source.close().unwrap();
    assert!(!project.exists());
    let (_graph_tmp, flat_dir, _fabric, _graph) = expanded_graph_dir(&term_dir);
    let flat = serve_expanded_oracle(&term_dir);
    let term = serve_terms_only(&term_dir);

    let endpoint = |rack| format!("SITE/hall/row/racks[{rack}]/rack/tor/p2");
    let base = format!(
        "/api/path?from={}&to={}",
        encoded(&endpoint(0)),
        encoded(&endpoint(1))
    );
    let trace_under_valley_free = |input| {
        crate::cmd::cmd_trace(
            input,
            &endpoint(0),
            &endpoint(1),
            &[],
            fabric_analysis::RoutingPolicy::ValleyFree,
            false,
        )
        .unwrap_err()
    };
    let flat_refusal = trace_under_valley_free(&flat_dir);
    let saved_refusal = trace_under_valley_free(&term_dir);
    assert_eq!(format!("{saved_refusal:#}"), format!("{flat_refusal:#}"));
    assert!(
        format!("{flat_refusal:#}").contains("switch tier 'access' has no leaf/spine/core role")
    );

    let ranked = format!("{base}&routing=valley-free");
    let expected = flat.call("GET", &ranked, None);
    let actual = term.call("GET", &ranked, None);
    let expected_body = String::from_utf8(expected.body).unwrap();
    assert_eq!(expected.status, 400);
    assert!(
        expected_body.contains("switch tier 'access' has no leaf/spine/core role"),
        "{expected_body}"
    );
    assert_eq!(actual.status, expected.status);
    assert_eq!(String::from_utf8(actual.body).unwrap(), expected_body);
    let link = "SITE/hall/row/rack_to_rack";
    let failed_switch = "SITE/hall/row/racks[0]/rack/tor";
    for (suffix, status) in [
        (
            format!("fail_cable={0}&fail_cable={0}", encoded("SITE/utility")),
            200,
        ),
        (format!("fail_cable={0}&fail_cable={0}", encoded(link)), 422),
        (
            format!("fail_cable={0}&fail_cable={0}", encoded("unknown-cable")),
            400,
        ),
        (
            format!("fail_scope={}", encoded(&format!("{failed_switch}/"))),
            422,
        ),
        (
            format!(
                "fail_scope={}&fail_cable={}",
                encoded(failed_switch),
                encoded("SITE/utility")
            ),
            422,
        ),
        (format!("fail_scope={}", encoded(link)), 422),
        (
            format!(
                "fail_scope={}",
                encoded(&format!("{failed_switch}-missing"))
            ),
            400,
        ),
    ] {
        let request = format!("{base}&{suffix}");
        let expected = flat.call("GET", &request, None);
        let actual = term.call("GET", &request, None);
        assert_eq!(
            expected.status,
            status,
            "{request}: {}",
            String::from_utf8_lossy(&expected.body)
        );
        assert_eq!(
            actual.status,
            expected.status,
            "{request}: {}",
            String::from_utf8_lossy(&actual.body)
        );
        let expected: Value = serde_json::from_slice(&expected.body).unwrap();
        let actual: Value = serde_json::from_slice(&actual.body).unwrap();
        assert_eq!(actual, expected, "{request}");
    }

    let node = |rack| format!("SITE/hall/row/racks[{rack}]/rack/nodes[0]/node/nic");
    let request = format!(
        "/api/path?from={}&to={}&fail_scope={}",
        encoded(&node(0)),
        encoded(&node(1)),
        encoded(failed_switch)
    );
    let expected = flat.call("GET", &request, None);
    let actual = term.call("GET", &request, None);
    assert_eq!(expected.status, 422);
    assert_eq!(actual.status, 422);
    let expected: Value = serde_json::from_slice(&expected.body).unwrap();
    let actual: Value = serde_json::from_slice(&actual.body).unwrap();
    assert_eq!(expected["kind"], "no_path_failures");
    assert_eq!(expected["failed"]["paths_removed"], true);
    assert_eq!(actual, expected, "{request}");
}

#[test]
fn source_free_saved_paths_cut_every_route_through_one_panel_segment() {
    let source = tempfile::tempdir().unwrap();
    let input = design("lane-shuffle-800g");
    let project = source.path().join("examples/designs/lane-shuffle-800g");
    copy_dir(input.parent().unwrap(), &project);
    let spec = "specifications/configured/lane-shuffle-800g.json";
    let copy = source.path().join(spec);
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(spec),
        copy,
    )
    .unwrap();
    let project = project.join("design.v");
    let (_term_root, term_dir) = term_project(&project);
    assert!(!term_dir.join("meta.json").exists());
    source.close().unwrap();
    assert!(!project.exists());
    let (_graph_tmp, flat_dir, _fabric, _graph) = expanded_graph_dir(&term_dir);

    assert_saved_valley_free_matches_flat(&flat_dir, &term_dir);

    let from = "plane/halls[1]/spines[1]/spine/p0_0";
    let to = "plane/leaves[0]/leaf/u0_3";
    let failed = ["plane/eor/slots[0]/patches[0]/patch".to_owned()];
    crate::cmd::cmd_trace(
        &term_dir,
        from,
        to,
        &failed,
        fabric_analysis::RoutingPolicy::Any,
        true,
    )
    .expect("the source-free CLI keeps neighboring lanes after a shared patch cut");
    let denied = crate::cmd::cmd_trace(
        &term_dir,
        from,
        to,
        &failed,
        fabric_analysis::RoutingPolicy::ValleyFree,
        true,
    )
    .unwrap_err();
    assert_eq!(
        denied.to_string(),
        format!(
            "no valley-free path between '{from}' and '{to}' avoids the failed cables (failed: {})",
            failed[0],
        )
    );

    let graph = fabric_graph::FabricGraph::open(&flat_dir).unwrap();
    let cable = "plane/eor/slots[0]/patches[0]/patch";
    let failed = graph.fail_cable_by_name(cable).unwrap();
    let mut units = std::collections::BTreeMap::new();
    for edge in graph
        .edges()
        .filter(|edge| failed.is_edge_failed(edge.index()))
    {
        let (Some(unit), Some((from, to))) = (edge.cable_id(), edge.endpoints()) else {
            panic!("flat failure removed a non-cable edge");
        };
        units
            .entry(unit.raw())
            .or_insert((from.path().to_owned(), to.path().to_owned()));
    }
    assert_eq!(
        units.len(),
        8,
        "the tray patch crosses eight flat cable units"
    );
    let flat = serve_expanded_oracle(&term_dir);
    let term = serve_terms_only(&term_dir);
    for (from, to) in units.values() {
        let base = format!("/api/path?from={}&to={}", encoded(from), encoded(to));
        for (parameter, failed) in [
            ("fail_cable", cable),
            ("fail_scope", "plane/eor/slots[0]/part"),
        ] {
            let request = format!("{base}&{parameter}={}", encoded(failed));
            let expected = flat.call("GET", &request, None);
            let actual = term.call("GET", &request, None);
            assert_eq!(
                actual.status,
                expected.status,
                "{request}: sealed {}, flat {}",
                String::from_utf8_lossy(&actual.body),
                String::from_utf8_lossy(&expected.body)
            );
            let expected: Value = serde_json::from_slice(&expected.body).unwrap();
            let actual: Value = serde_json::from_slice(&actual.body).unwrap();
            if expected.get("hops").is_some() {
                assert!(expected["hops"].as_array().unwrap().iter().all(|hop| {
                    !hop["cable_ids"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|id| id == cable)
                }));
            }
            assert_eq!(actual, expected, "{request}");
        }
    }

    // Each request alone leaves a fabric route between the leaves. Together
    // they remove both physical exits from leaf zero.
    let from = "plane/leaves[0]/leaf/d0";
    let to = "plane/leaves[1]/leaf/d0";
    let base = format!("/api/path?from={}&to={}", encoded(from), encoded(to));
    let scope = format!("fail_scope={}", encoded("plane/eor/slots[0]/part"));
    let cable = format!(
        "fail_cable={}",
        encoded("plane/eor/slots[1]/patches[0]/patch")
    );
    for (suffix, status) in [
        (scope.clone(), 200),
        (cable.clone(), 200),
        (format!("{scope}&{cable}"), 422),
    ] {
        let request = format!("{base}&{suffix}");
        let expected = flat.call("GET", &request, None);
        let actual = term.call("GET", &request, None);
        assert_eq!(
            expected.status,
            status,
            "flat {request}: {}",
            String::from_utf8_lossy(&expected.body)
        );
        assert_eq!(
            actual.status,
            status,
            "saved {request}: {}",
            String::from_utf8_lossy(&actual.body)
        );
        let expected: Value = serde_json::from_slice(&expected.body).unwrap();
        let actual: Value = serde_json::from_slice(&actual.body).unwrap();
        assert_eq!(actual, expected, "{request}");
    }
}

fn assert_saved_valley_free_matches_flat(flat_dir: &Path, term_dir: &Path) {
    let flat = serve_expanded_oracle(term_dir);
    let term = serve_terms_only(term_dir);
    let leaf = |index| format!("plane/leaves[{index}]/leaf/d0");
    let spine = |index| format!("plane/halls[0]/spines[{index}]/spine/p0_0");
    let trace = |input: &Path| {
        crate::cmd::cmd_trace(
            &input.to_path_buf(),
            &spine(0),
            &spine(1),
            &[],
            fabric_analysis::RoutingPolicy::ValleyFree,
            false,
        )
        .unwrap_err()
        .to_string()
    };
    assert_eq!(trace(term_dir), trace(flat_dir));
    assert!(trace(flat_dir).starts_with("no valley-free path between"));
    let panel = encoded("plane/eor/slots[0]/part");
    for (from, to, routing, suffix, status) in [
        (leaf(0), leaf(1), "valley-free", String::new(), 200),
        (
            leaf(0),
            leaf(1),
            "valley-free",
            "&alternative=1".into(),
            200,
        ),
        (
            leaf(0),
            leaf(1),
            "valley-free",
            format!("&fail_scope={panel}"),
            200,
        ),
        (spine(0), spine(1), "any", String::new(), 200),
        (spine(0), spine(1), "valley-free", String::new(), 422),
        (
            leaf(0),
            leaf(1),
            "valley-free",
            format!(
                "&fail_scope={panel}&fail_cable={}",
                encoded("plane/eor/slots[1]/patches[0]/patch")
            ),
            422,
        ),
    ] {
        let request = format!(
            "/api/path?from={}&to={}&routing={routing}{suffix}",
            encoded(&from),
            encoded(&to),
        );
        let expected = flat.call("GET", &request, None);
        let actual = term.call("GET", &request, None);
        assert_eq!(
            expected.status,
            status,
            "flat {request}: {}",
            String::from_utf8_lossy(&expected.body)
        );
        assert_eq!(
            actual.status,
            status,
            "saved {request}: {}",
            String::from_utf8_lossy(&actual.body)
        );
        let expected: Value = serde_json::from_slice(&expected.body).unwrap();
        let actual: Value = serde_json::from_slice(&actual.body).unwrap();
        assert_eq!(actual, expected, "{request}");
    }
}

#[test]
fn source_free_saved_paths_use_typed_local_routes_in_nanodc() {
    let source = tempfile::tempdir().unwrap();
    copy_dir(
        design("nanodc-mixed-media").parent().unwrap(),
        source.path(),
    );
    let project = source.path().join("design.v");
    let (_term_root, term_dir) = term_project(&project);
    assert!(!term_dir.join("meta.json").exists());
    source.close().unwrap();
    assert!(!project.exists());
    let flat = serve_expanded_oracle(&term_dir);
    let term = serve_terms_only(&term_dir);

    let node = |tray, rail| format!("lab/bench/data/rack/trays[{tray}]/node/uart_{rail}");
    let cut = encoded("lab/bench/data/rack/trays[0]/data_a");
    for (to, suffix, status) in [
        (node(1, 'a'), String::new(), 200),
        (node(1, 'b'), String::new(), 422),
        (node(1, 'a'), format!("&fail_cable={cut}"), 422),
    ] {
        let request = format!(
            "/api/path?from={}&to={}&routing=valley-free{suffix}",
            encoded(&node(0, 'a')),
            encoded(&to)
        );
        let expected = flat.call("GET", &request, None);
        let actual = term.call("GET", &request, None);
        assert_eq!(
            expected.status,
            status,
            "flat {request}: {}",
            String::from_utf8_lossy(&expected.body)
        );
        let expected: Value = serde_json::from_slice(&expected.body).unwrap();
        if status == 200 {
            assert_eq!(expected["entities"], json!([]));
            assert!(expected["from"]["entity"].is_null());
            assert_eq!(expected["totals"]["hops"], 4);
            assert_eq!(expected["totals"]["cable_length_nm"], 600_000_000);
            assert_eq!(
                expected["alternatives"],
                json!({"index": 0, "count": 1, "complete": true})
            );
        }
        assert_eq!(
            actual.status,
            status,
            "saved {request}: {}",
            String::from_utf8_lossy(&actual.body)
        );
        let actual: Value = serde_json::from_slice(&actual.body).unwrap();
        assert_eq!(actual, expected, "{request}");
    }
}

#[test]
fn source_free_saved_paths_explain_unranked_nanodc_management_hub() {
    let source = tempfile::tempdir().unwrap();
    copy_dir(
        design("nanodc-mixed-media").parent().unwrap(),
        source.path(),
    );
    let project = source.path().join("design.v");
    let (_term_root, term_dir) = term_project(&project);
    assert!(!term_dir.join("meta.json").exists());
    source.close().unwrap();
    assert!(!project.exists());
    let (_graph_tmp, flat_dir, _fabric, _graph) = expanded_graph_dir(&term_dir);
    let trace_error = |path: &std::path::PathBuf, cuts: &[String]| {
        crate::cmd::cmd_trace(
            path,
            "lab/bench/west_station/usb",
            "lab/bench/east_station/usb",
            cuts,
            fabric_analysis::RoutingPolicy::ValleyFree,
            false,
        )
        .unwrap_err()
        .to_string()
    };
    for cuts in [vec![], vec!["lab/bench/west_link".to_owned()]] {
        let expected = trace_error(&flat_dir, &cuts);
        assert!(
            expected.contains("'lab/bench/operator_station/hub' forwards"),
            "{expected}"
        );
        assert_eq!(trace_error(&term_dir.join(MODEL_FILE), &cuts), expected);
    }
    let flat = serve_expanded_oracle(&term_dir);
    let term = serve_terms_only(&term_dir);
    for (target, policy, cut, status) in [
        ("lab/bench/east_station/usb", "valley-free", "", 422),
        ("lab/bench/east_station/usb", "any", "", 200),
        ("lab/bench/operator_station/usb0", "any", "", 200),
        (
            "lab/bench/east_station/usb",
            "any",
            "&fail_cable=lab%2Fbench%2Fwest_link",
            422,
        ),
    ] {
        let request = format!(
            "/api/path?from={}&to={}&routing={policy}{cut}",
            encoded("lab/bench/west_station/usb"),
            encoded(target),
        );
        let expected = flat.call("GET", &request, None);
        let actual = term.call("GET", &request, None);
        assert_eq!(
            expected.status,
            status,
            "{request}: {}",
            String::from_utf8_lossy(&expected.body)
        );
        assert_eq!(
            actual.status,
            expected.status,
            "{request}: {}",
            String::from_utf8_lossy(&actual.body)
        );
        let expected: Value = serde_json::from_slice(&expected.body).unwrap();
        if policy == "valley-free" {
            assert_eq!(
                expected["error"],
                "no valley-free path between 'lab/bench/west_station/usb' and 'lab/bench/east_station/usb': 'lab/bench/operator_station/hub' forwards but has no persisted tier, so valley-free routing cannot rank it"
            );
        } else if !cut.is_empty() {
            assert_eq!(expected["kind"], "no_path_failures");
        } else if target.ends_with("/east_station/usb") {
            assert_eq!(expected["totals"]["hops"], 4);
            assert_eq!(expected["totals"]["cable_length_nm"], 1_500_000_000u64);
        }
        assert_eq!(
            serde_json::from_slice::<Value>(&actual.body).unwrap(),
            expected,
            "{request}"
        );
    }
}

#[test]
fn detached_inventory_cursors_require_their_endpoint_scope_and_record() {
    let staged = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = "tests/fixtures/verilog/progression/C04";
    let project = staged.path().join(fixture);
    copy_dir(&root.join(fixture), &project);
    let helper = "libraries/topologies/full_bipartite.v";
    let destination = staged.path().join(helper);
    std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
    std::fs::copy(root.join(helper), destination).unwrap();
    let source = project.join("design.v");
    let (_archive_root, archive) = term_project(&source);
    staged.close().unwrap();
    assert!(!source.exists());

    let scope = "DC/HALL/COMPUTE_ROW/COMPUTE_RACK0";
    let sibling = "DC/HALL/COMPUTE_ROW/COMPUTE_RACK1";
    let listings = [
        (
            "/api/fabric/base",
            "panels",
            "id",
            "pp",
            "devices",
            "path",
            "nvs",
        ),
        (
            "/api/fabric/cables",
            "connectors",
            "id",
            "nv_0_0/a",
            "connectors",
            "id",
            "nv_0_0/b",
        ),
        (
            "/api/layout",
            "devices",
            "path",
            "nvs",
            "panels",
            "id",
            "pp",
        ),
    ];
    let reject = |answer: reqwest::blocking::Response| {
        assert_eq!(answer.status().as_u16(), 400, "{}", answer.url());
        assert_eq!(
            answer.text().unwrap(),
            "cursor does not belong to this scope"
        );
    };
    for input in [archive.clone(), archive.join(MODEL_FILE)] {
        let view = serve(prepare_view_session(&input, None).unwrap());
        let fetch =
            |path: &str, owner: &str, limit: &str, cursor: Option<&str>, accept: Option<&str>| {
                let mut request = view
                    .client
                    .get(format!("{}{path}", view.base))
                    .query(&[("scope", owner), ("limit", limit)]);
                if let Some(cursor) = cursor {
                    request = request.query(&[("cursor", cursor)]);
                }
                if let Some(accept) = accept {
                    request = request.header("Accept", accept);
                }
                request.send().unwrap()
            };
        let json = |reply: reqwest::blocking::Response| -> Value {
            reply.error_for_status().unwrap().json().unwrap()
        };
        let missing = |cursor: &str| format!("{}|absent/cell", cursor.rsplit_once('|').unwrap().0);
        for (path, family, field, first_id, next_family, next_field, second_id) in listings {
            let first = json(fetch(path, scope, "1", None, None));
            assert_eq!(first["records"][family][0][field], first_id);
            let cursor = first["page"]["next_cursor"].as_str().unwrap();
            for (other, ..) in listings {
                if other != path {
                    reject(fetch(other, scope, "1", Some(cursor), None));
                }
            }
            reject(fetch(path, sibling, "1", Some(cursor), None));
            reject(fetch(path, scope, "1", Some(&missing(cursor)), None));
            let remaining = json(fetch(path, scope, "1000", Some(cursor), None));
            assert_eq!(remaining["records"][next_family][0][next_field], second_id);
            assert!(remaining["page"]["next_cursor"].is_null());
            let whole = json(fetch(path, scope, "1000", None, None));
            for (name, items) in whole["records"].as_object().unwrap() {
                let mut joined = first["records"][name].as_array().unwrap().clone();
                joined.extend(
                    remaining["records"][name]
                        .as_array()
                        .unwrap()
                        .iter()
                        .cloned(),
                );
                assert_eq!(
                    &joined,
                    items.as_array().unwrap(),
                    "{input:?} {path} {name}"
                );
            }
        }
        for (path, accept) in [
            ("/api/packed/base", None),
            ("/api/packed/cables", None),
            ("/api/packed/cables", Some("application/octet-stream")),
            ("/api/packed/cables.arrow", None),
        ] {
            let reply = fetch(path, scope, "1", None, accept)
                .error_for_status()
                .unwrap();
            let cursor = match reply.headers().get("X-CompuTwin-Next-Cursor") {
                Some(value) => value.to_str().unwrap().to_owned(),
                None => json(reply)["page"]["next_cursor"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            };
            assert!(fetch(path, scope, "1", Some(&cursor), accept)
                .status()
                .is_success());
            reject(fetch(path, scope, "1", Some(&missing(&cursor)), accept));
        }
    }
}

#[test]
fn normalized_packed_scope_endpoints_read_the_sealed_direct_design() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct/design.v");
    let staged = tempfile::tempdir().unwrap();
    copy_dir(fixture.parent().unwrap(), staged.path());
    let source = staged.path().join("design.v");
    let (_first, original) = term_project(&source);
    let authored = std::fs::read_to_string(&source).unwrap();
    assert!(authored.contains("fiber cable("));
    std::fs::write(
        &source,
        authored.replace("fiber cable(", "fiber renamed_cable("),
    )
    .unwrap();
    let (_second, changed) = term_project(&source);
    drop(staged);
    assert!(!source.exists());

    let legacy = serve_expanded_oracle(&original).json("/api/packed/base");
    let viewer = serve_terms_only(&original);
    let base = viewer.json("/api/packed/base");
    let cables = viewer.json("/api/packed/cables");
    assert_eq!(base["format"], "computwin.viewer-packed-base.v1");
    assert_eq!(cables["format"], "computwin.viewer-packed-cables.v1");
    assert_eq!(base["scope"], "");
    assert_eq!(cables["scope"], "");
    assert_eq!(
        base["records"]["unplaced_devices"],
        legacy["unplaced_devices"]
    );
    assert_eq!(
        base["records"]["unplaced_cables"],
        legacy["unplaced_cables"]
    );
    assert_eq!(
        cables["records"]["unplaced_cables"],
        legacy["unplaced_cables"]
    );
    assert_eq!(
        cables["records"]["unplaced_connectors"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let renamed = serve_terms_only(&changed).json("/api/packed/cables");
    assert_eq!(
        renamed["records"]["unplaced_cables"][0]["id"],
        "renamed_cable"
    );
    assert_eq!(renamed["records"]["unplaced_cables"][0]["length_m"], 1.0);
    assert_eq!(
        renamed["records"]["unplaced_cables"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let first = viewer.json("/api/packed/base?limit=1");
    let cursor = first["page"]["next_cursor"].as_str().unwrap();
    let bad = viewer
        .client
        .get(format!("{}/api/packed/cables", viewer.base))
        .query(&[("cursor", cursor)])
        .send()
        .unwrap();
    assert_eq!(bad.status().as_u16(), 400);
    assert_eq!(bad.text().unwrap(), "cursor does not belong to this scope");
    assert_eq!(
        viewer
            .call("GET", "/api/packed/cables?limit=0", None)
            .status,
        400
    );
    assert_eq!(
        viewer
            .call("GET", "/api/packed/base?scope=missing", None)
            .status,
        404
    );
}

#[test]
fn packed_binary_and_json_keep_the_exact_positioned_cable_of_the_scope() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/panel-racks");
    let staged = tempfile::tempdir().unwrap();
    copy_dir(&fixture, staged.path());
    // Reuse the fixture's rack, switch, compute and cable specifications. The
    // directly bound cable has equipment owners and needs no panel placement.
    let source = staged.path().join("design.v");
    std::fs::write(
        &source,
        r#"(* blackbox, rt_spec="pr.computer.v1" *) module pr_computer(inout wire [1:0] p); endmodule
(* blackbox, rt_spec="pr.switch.v1" *) module pr_switch(inout wire [3:0] p); endmodule
(* blackbox, rt_spec="pr.patch.v1" *) module pr_patch(inout wire a, b); endmodule
(* rt_spec="pr.dst_rack.v1" *) module pr_rack;
    wire [3:0] s;
    wire [1:0] n;
    pr_switch sw(.p(s));
    pr_computer node0(.p(n));
    pr_patch patch0(.a(s[0]), .b(n[0]));
    pr_patch patch1(.a(s[1]), .b(n[1]));
endmodule
(* rt_spec="pr.row.v1" *) module pr_row; pr_rack RACK(); endmodule
(* rt_spec="pr.hall.v1" *) module pr_hall; pr_row ROW_0(); endmodule
(* rt_spec="pr.dc.v1" *) module pr_dc; pr_hall HALL(); endmodule
module design; pr_dc DC(); endmodule
"#,
    )
    .unwrap();
    let scope = "DC/HALL/ROW_0/RACK";
    std::fs::write(
        staged.path().join("constraints.tcl"),
        format!(
            "set_property RT_POSITION_MM {{1000 0 0}} [get_cells {scope}]\n\
             set_property RT_RACK_U 1 [get_cells {scope}/sw]\n\
             set_property RT_RACK_U 3 [get_cells {scope}/node0]\n\
             set_property RT_CONNECTOR_POSITION_MM {{1000 0 0}} [get_pins {{{scope}/node0/p[0]}}]\n\
             set_property RT_CONNECTOR_POSITION_MM {{1100 0 0}} [get_pins {{{scope}/sw/p[0]}}]\n"
        ),
    )
    .unwrap();
    let facts = staged.path().join("devices.json");
    let mut definitions: Value = serde_json::from_slice(&std::fs::read(&facts).unwrap()).unwrap();
    let dc = definitions["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "pr.dc.v1")
        .unwrap();
    dc["physical_context"] = json!({
        "facility": {"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[100,10,10]}}]},
        "pathways": [],
        "route_policies": [],
    });
    std::fs::write(facts, serde_json::to_vec(&definitions).unwrap()).unwrap();
    let (_term, archive) = term_project(&source);
    drop(staged);
    assert!(!source.exists());

    let read_lengths = |body: &[u8]| {
        let wire = fabric_viewer::packed::decode_packed_cable_wire_header(body).unwrap();
        let ids = fabric_viewer::packed::decode_packed_cable_ids(body, &wire).unwrap();
        let start = wire.section_offsets().cables;
        ids.into_iter()
            .enumerate()
            .map(|(row, id)| {
                let length = u64::from_le_bytes(
                    body[start + row * 16 + 8..start + row * 16 + 16]
                        .try_into()
                        .unwrap(),
                );
                (id, length)
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let legacy = serve_expanded_oracle(&archive);
    let expected = read_lengths(&legacy.call("GET", "/api/packed/cables", None).body);
    let id = format!("{scope}/patch0");
    assert_eq!(expected, [(id.clone(), 750_000_000)].into_iter().collect());
    let length = expected[&id];
    let viewer = serve_terms_only(&archive);
    let request = format!("{}/api/packed/cables", viewer.base);
    let query = [("scope", scope), ("limit", "1")];
    let json: Value = viewer
        .client
        .get(&request)
        .query(&query)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let binary = viewer
        .client
        .get(&request)
        .query(&query)
        .header("Accept", "application/octet-stream")
        .send()
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(binary.headers()["X-CompuTwin-Scope"], scope);
    assert_eq!(
        binary.headers()["X-CompuTwin-Next-Cursor"],
        json["page"]["next_cursor"].as_str().unwrap()
    );
    assert_eq!(json["records"]["cable_ids"], json!([id]));
    assert_eq!(json["records"]["cables"][0][2], length);
    assert_eq!(
        read_lengths(&binary.bytes().unwrap()),
        [(id.clone(), length)].into_iter().collect()
    );
    let arrow_uri = format!("{}/api/packed/cables.arrow", viewer.base);
    let first = viewer
        .client
        .get(&arrow_uri)
        .query(&query)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(first.headers()["X-CompuTwin-Scope"], scope);
    let next = first.headers()["X-CompuTwin-Next-Cursor"]
        .to_str()
        .unwrap()
        .to_owned();
    let rows = packed_arrow_projection(&first.bytes().unwrap());
    for (name, held) in rows.as_object().unwrap() {
        assert_eq!(held, &json["records"][name], "Arrow {name}");
    }
    assert_eq!(rows["cables"][0][2], length);
    let second = viewer
        .client
        .get(&arrow_uri)
        .query(&query)
        .query(&[("cursor", &next)])
        .send()
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(!second.headers().contains_key("X-CompuTwin-Next-Cursor"));
    assert_eq!(
        packed_arrow_projection(&second.bytes().unwrap())["cable_ids"],
        json!([])
    );
    let wrong_cursor = json["page"]["next_cursor"].as_str().unwrap();
    assert_eq!(
        viewer
            .client
            .get(&arrow_uri)
            .query(&query)
            .query(&[("cursor", wrong_cursor)])
            .send()
            .unwrap()
            .status()
            .as_u16(),
        400
    );

    let unplaced = format!("{scope}/patch1");
    let requested = json!({"cable_ids": ["missing", id, unplaced, id]});
    let positions = "/api/packed/cables/positions";
    let old = legacy.call("POST", positions, Some(requested.clone()));
    let saved = viewer.call("POST", positions, Some(requested));
    compare_named_positions(&legacy, &old, &saved);
    let saved: Value = serde_json::from_slice(&saved.body).unwrap();
    assert_eq!(saved["not_found"], json!(["missing", unplaced]));
    assert_eq!(saved["cables"].as_array().unwrap().len(), 2);
    assert_eq!(saved["cables"][0]["length_nm"], length);
    assert_eq!(saved["cables"][0]["rack_id_a"], scope);
    assert_eq!(saved["cables"][0]["routing"]["kind"], "layout_guidance");
    let over = json!({"cable_ids": vec![id; 513]});
    assert_eq!(viewer.call("POST", positions, Some(over)).status, 400);
}

#[test]
fn source_free_named_cable_connector_detail_needs_only_its_address() {
    let source = tempfile::tempdir().unwrap();
    let entry = stage_logical_design("minimal-leaf-spine", source.path());
    let (_term_root, term) = term_project(&entry);
    drop(source);
    assert!(!entry.exists());

    let (fabric, flat) = serve_expanded_oracle_with_fabric(&term);
    let connector = fabric
        .connectors
        .iter()
        .find_map(|c| {
            let address = c.id.to_string();
            let (cable, end) = address.rsplit_once('/')?;
            (end == "a"
                && fabric
                    .connections
                    .iter()
                    .any(|c| c.segment_cable_ids.contains(&cable.to_owned())))
            .then(|| (address.clone(), cable.to_owned()))
        })
        .expect("an independently authored named cable connector");
    let wrong = fabric
        .connections
        .iter()
        .flat_map(|c| &c.segment_cable_ids)
        .find(|cable| **cable != connector.1)
        .unwrap()
        .clone();
    let query = format!(
        "/api/detail?kind=connector&address={}",
        encoded(&connector.0)
    );
    let expected = flat.call("GET", &query, None);
    assert_eq!(expected.status, 200);
    for input in [term.clone(), term.join(MODEL_FILE)] {
        let term = serve(prepare_view_session(&input, None).unwrap());
        let with_hint = format!("{query}&cable={}", encoded(&connector.1));
        let wrong_hint = format!("{query}&cable={}", encoded(&wrong));
        assert_eq!(term.call("GET", &with_hint, None), expected);
        assert_eq!(term.call("GET", &wrong_hint, None).status, 404);
        assert_eq!(term.call("GET", &query, None), expected);
    }
}

#[test]
fn source_free_base_first_page_carries_authored_facility_context() {
    let inputs = tempfile::tempdir().unwrap();
    let path = stage_logical_design("facility-constraints", inputs.path());
    let (_term_root, archive) = term_project(&path);
    let (_, stored) = crate::term_graph::load_model_pair(&archive, "viewer test").unwrap();
    let old_fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let material =
        fabric_engine::materialization::materialize(&old_fabric, Default::default()).unwrap();
    assert_eq!(material.facility.as_ref().unwrap().obstacles.len(), 2);
    assert!(!material.pathways.is_empty());
    assert!(!material.route_policies.is_empty());
    assert!(!material.cable_classes.is_empty());
    assert!(material.constraint_results.iter().any(|finding| {
        finding.constraint == "room_height_consistency" && finding.id == "room-height:hall_a"
    }));
    let expected = [
        ("facility", json!(material.facility)),
        ("pathways", json!(material.pathways)),
        ("route_policies", json!(material.route_policies)),
        ("cable_classes", json!(material.cable_classes)),
        ("constraint_results", json!(material.constraint_results)),
    ];
    drop(inputs);
    assert!(!path.exists());
    for entry in [archive.clone(), archive.join(MODEL_FILE)] {
        let viewer = serve(prepare_view_session(&entry, None).unwrap());
        let root = viewer.json("/api/fabric/base?limit=1");
        for (field, value) in &expected {
            assert_eq!(root.get(field), Some(value), "{}: {field}", entry.display());
        }
        let child = viewer.json("/api/fabric/base?scope=DC&limit=1");
        for (field, _) in &expected {
            assert!(
                child.get(field).is_none(),
                "{field} appeared on the child page"
            );
        }
        if let Some(cursor) = root["page"]["next_cursor"].as_str() {
            let page = viewer.json(&format!(
                "/api/fabric/base?limit=1&cursor={}",
                encoded(cursor)
            ));
            for (field, _) in &expected {
                assert!(
                    page.get(field).is_none(),
                    "{field} appeared on a continuation"
                );
            }
        }
    }
}

#[test]
fn source_free_base_pages_list_every_named_rack_equipment_record() {
    let inputs = tempfile::tempdir().unwrap();
    let path = stage_logical_design("nvl72-greenfield-fill", inputs.path());
    let (_term_root, archive) = term_project(&path);
    let (_, stored) = crate::term_graph::load_model_pair(&archive, "viewer test").unwrap();
    let old_fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let inventory = &old_fabric.rack_equipment;
    assert_eq!(inventory.len(), 72);
    drop(inputs);
    assert!(!path.exists());
    let viewer = serve(prepare_view_session(&archive, None).unwrap());
    let mut racks = std::collections::BTreeMap::<&str, Vec<&fabric_model::RackEquipmentDef>>::new();
    for equipment in inventory {
        racks
            .entry(&equipment.rack_path)
            .or_default()
            .push(equipment);
    }
    assert_eq!(racks.len(), 8);
    for (address, items) in racks {
        let mut expected: Vec<_> = items
            .into_iter()
            .map(|equipment| {
                let mut row = json!(equipment);
                fabric_viewer::term_scope::relative(&mut row, address);
                row
            })
            .collect();
        expected.sort_by(|a, b| {
            fabric_model::path_order::compare_paths(
                a["path"].as_str().unwrap(),
                b["path"].as_str().unwrap(),
            )
        });
        let uri = format!("/api/fabric/base?scope={}&limit=1", encoded(address));
        let mut page = viewer.json(&uri);
        let mut actual = Vec::new();
        loop {
            actual.extend(
                page["records"]["rack_equipment"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .cloned(),
            );
            let Some(cursor) = page["page"]["next_cursor"].as_str() else {
                break;
            };
            page = viewer.json(&format!("{uri}&cursor={}", encoded(cursor)));
        }
        assert_eq!(actual, expected, "{uri}");
    }
}

#[test]
fn source_free_cable_pages_preserve_manufactured_strand_positions() {
    let inputs = tempfile::tempdir().unwrap();
    let path = stage_logical_design("binary-cable-shuffle", inputs.path());
    let (_term_root, archive) = term_project(&path);
    let (_, stored) = crate::term_graph::load_model_pair(&archive, "viewer test").unwrap();
    let old_fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let material =
        fabric_engine::materialization::materialize(&old_fabric, Default::default()).unwrap();
    assert_eq!(material.strands.len(), 20);
    assert!(material.strands.iter().any(|strand| {
        strand.cable_id == "a_reverse" && strand.end_a.position != strand.end_b.position
    }));
    drop(inputs);
    assert!(!path.exists());

    let expected: std::collections::BTreeMap<_, _> = material
        .strands
        .iter()
        .map(|strand| (strand.id.as_str(), json!(strand)))
        .collect();
    for entry in [archive.clone(), archive.join(MODEL_FILE)] {
        let viewer = serve(prepare_view_session(&entry, None).unwrap());
        let mut seen = std::collections::BTreeSet::new();
        let mut pending = vec![String::new()];
        let mut continuations = 0;
        while let Some(scope) = pending.pop() {
            let uri = format!("/api/fabric/cables?scope={}&limit=3", encoded(&scope));
            let mut page = viewer.json(&uri);
            pending.extend(run_scopes(&page));
            loop {
                let strands = page["records"]["strands"]
                    .as_array()
                    .unwrap_or_else(|| panic!("{uri}: missing strands family"));
                let n = ["connectors", "cables", "strands"]
                    .iter()
                    .map(|name| page["records"][*name].as_array().unwrap().len())
                    .sum::<usize>();
                assert!(n <= 3, "{uri}: {n} records beyond the limit");
                for strand in strands {
                    let id = strand["id"].as_str().unwrap();
                    let id = if scope.is_empty() {
                        id.to_owned()
                    } else {
                        format!("{scope}/{id}")
                    };
                    let mut want = expected[id.as_str()].clone();
                    fabric_viewer::term_scope::relative(&mut want, &scope);
                    for end in ["end_a", "end_b"] {
                        want[end]["connector_id"] =
                            expected[id.as_str()][end]["connector_id"].clone();
                    }
                    assert_eq!(strand, &want, "{id}");
                    assert!(seen.insert(id), "{uri}: repeated strand");
                }
                let Some(cursor) = page["page"]["next_cursor"].as_str() else {
                    break;
                };
                continuations += 1;
                page = viewer.json(&format!("{uri}&cursor={}", encoded(cursor)));
            }
        }
        assert!(continuations > 0);
        assert_eq!(seen.len(), expected.len());
    }
}

/// One authenticated historical GraphIR and normalized archive per official
/// stock design. Run this on the diagnostic cluster to cover the complete
/// manifest, with the same minimal recipes as the independent engine corpus.
#[test]
#[ignore = "the complete authored corpus runs on the diagnostic cluster"]
fn source_free_stock_viewer_matches_the_independent_corpus() {
    const CHILD: &str = "COMPUTWIN_STOCK_VIEWER_CHILD";
    if let Some(rel) = std::env::var_os(CHILD) {
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::ERROR)
            .try_init()
            .unwrap();
        stock_viewer_case(rel.to_str().expect("a UTF-8 stock design path"));
        return;
    }
    let matrix: Value = serde_json::from_str(include_str!(
        "../../../tests/verilog/oracles/corpus-shards.json"
    ))
    .unwrap();
    let design_filter = std::env::var("COMPUTWIN_STOCK_VIEWER_FILTER").ok();
    let exact = "term_view_tests::source_free_stock_viewer_matches_the_independent_corpus";
    let mut designs = std::collections::BTreeSet::new();
    for shard in matrix["shards"].as_array().unwrap() {
        for design in shard["designs"].as_array().unwrap() {
            let design = design.as_str().unwrap();
            assert!(designs.insert(design), "repeated corpus design {design}");
        }
    }
    let mut failures = Vec::new();
    let mut examined = 0;
    for design in designs {
        if design_filter.as_ref().is_some_and(|filter| {
            !filter
                .split(',')
                .any(|name| Path::new(design).parent().unwrap().file_name().unwrap() == name)
        }) {
            continue;
        }
        examined += 1;
        match run_isolated_viewer_test(exact, CHILD, design, true) {
            Ok(()) => eprintln!("stock_viewer_result {design} passed"),
            Err(error) => failures.push(format!("{design}: {error}")),
        }
    }
    assert!(examined > 0, "no official stock viewer designs selected");
    assert!(
        failures.is_empty(),
        "{} of {examined} stock viewer designs failed: {failures:?}",
        failures.len()
    );
}

fn stock_viewer_case(rel: &str) {
    use crate::ports_term_tests::minimal;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let input = root.join(rel);
    let original = input.parent().unwrap();
    let name = original.file_name().unwrap().to_str().unwrap();
    let exact = matches!(name, "binary-cable-shuffle" | "designer-shuffle")
        .then(|| tempfile::tempdir().unwrap());
    let minimal = exact
        .is_none()
        .then(|| minimal::stage(original, &minimal::of(rel).unwrap_or_default()));
    let source = if let Some(home) = &exact {
        stage_logical_design(name, home.path())
    } else {
        let source = &minimal.as_ref().unwrap().design;
        stage_stock_siblings(original, source);
        source.clone()
    };
    if name == "opg256-shared-nics" {
        check_stock_viewer_typed_refusal(&source);
        return;
    }
    eprintln!("stock_viewer_step {name} build normalized");
    let (_normalized, term_dir) = build_view_project(&source);
    drop((minimal, exact));
    assert!(
        !source.exists(),
        "{name}: the authored project still exists"
    );

    eprintln!("stock_viewer_step {name} check archive");
    let (graph_tmp, flat_dir, fabric, flat_session) = expanded_oracle_session(&term_dir);
    let (_, db) = fabric_engine::model_store::physical::open_archive(&term_dir).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();

    let disclosures = stored.disclosures().unwrap();
    saved_report_matches_graph(
        name,
        &flat_dir,
        flat_session.reachability_scope.clone().unwrap(),
        &fabric,
        &disclosures,
        &stored.checks,
    );
    drop(stored);

    let before = viewer_work();
    let term_session = prepare_view_session(&term_dir, None).unwrap();
    assert!(term_session.term.is_some(), "{name}");
    assert!(term_session.expanded_fabric.is_none(), "{name}");
    assert!(term_session.persisted_graph.is_none(), "{name}");
    let (flat, term) = (
        serve_with_graph(flat_session, Some(graph_tmp)),
        serve(term_session),
    );

    // Every small named node. For large minimal copies, exercise the first and
    // last node of each typed kind, plus the complete public root response.
    let mut hierarchy: Vec<&str> = fabric
        .graph_hierarchy
        .iter()
        .map(|node| node.path.as_str())
        .collect();
    if hierarchy.len() > 512 {
        let mut kinds = std::collections::BTreeMap::new();
        for node in &fabric.graph_hierarchy {
            let (_, last) = kinds
                .entry(format!("{:?}", node.kind))
                .or_insert((&node.path, &node.path));
            *last = &node.path;
        }
        hierarchy = kinds
            .into_values()
            .flat_map(|(first, last)| [first.as_str(), last.as_str()])
            .collect();
        hierarchy.extend(
            fabric
                .graph_hierarchy
                .iter()
                .filter(|node| node.parent_path.is_none())
                .map(|node| node.path.as_str()),
        );
        hierarchy.sort_unstable();
        hierarchy.dedup();
    }
    compare_hierarchy_paths(name, &hierarchy, &flat, &term);
    for viewer in [&flat, &term] {
        assert_eq!(
            viewer
                .call("GET", "/api/hierarchy/children?path=", None)
                .status,
            400,
            "{name}: a missing hierarchy address must be rejected"
        );
    }

    // Test all families. The archive controls which of the endpoint kinds
    // exist on this design, including empty network inventories.
    let count = fabric.switches.len()
        + fabric.computes.len()
        + fabric.panels.len()
        + fabric.connectors.len()
        + fabric.connections.len()
        + fabric
            .groups
            .iter()
            .map(|g| g.switches.len() + g.computes.len())
            .sum::<usize>();
    let stride = count.div_ceil(128).max(1);
    let real = compare_device_details(name, &fabric, &flat, &term, stride);
    if count != 0 {
        assert!(real > 0, "{name}: no public address detail succeeded");
    }
    for endpoint in ["/api/fabric/base", "/api/layout", "/api/fabric/cables"] {
        let page = term.json(&format!("{endpoint}?limit=1"));
        assert_eq!(page["scope"], "", "{name}: {endpoint}");
        assert_eq!(page["page"]["limit"], 1, "{name}: {endpoint}");
        let returned = page["records"]
            .as_object()
            .unwrap()
            .values()
            .map(|rows| rows.as_array().unwrap().len())
            .sum::<usize>();
        assert!(
            returned <= 1,
            "{name}: {endpoint} returned more than one row"
        );
    }
    if name == "cm2-hypercube" {
        compare_cable_pages(name, &flat, &term);
    }
    assert_eq!(
        viewer_work(),
        before,
        "{name}: normalized viewer expanded placements"
    );
    eprintln!(
        "stock_viewer_equal {name} {} hierarchy addresses {real} detail answers",
        hierarchy.len()
    );
}

/// The shared minimal stager copies the project itself and repository-level
/// libraries/specifications. A few stock manifests also import a sibling.
fn stage_stock_siblings(original: &Path, staged: &Path) {
    use std::path::Component;
    let project = staged.parent().unwrap();
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(project.join("design.json")).unwrap()).unwrap();
    for field in [
        "sources",
        "specifications",
        "constraints",
        "include_dirs",
        "library_dirs",
        "vendor_pin_tables",
    ] {
        for entry in manifest[field].as_array().into_iter().flatten() {
            let Some(name) = entry.as_str().or_else(|| entry["path"].as_str()) else {
                continue;
            };
            let path = Path::new(name);
            let mut components = path.components();
            if components.next() != Some(Component::ParentDir)
                || !matches!(components.next(), Some(Component::Normal(_)))
            {
                continue;
            }
            let from = original.join(path);
            let to = project.join(path);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            if from.is_dir() {
                copy_dir(&from, &to);
            } else {
                std::fs::copy(&from, &to).unwrap();
            }
        }
    }
}

fn check_stock_viewer_typed_refusal(source: &Path) {
    use crate::snapshot_compiler::FailedChecks;

    let output = tempfile::tempdir().unwrap();
    let error = prepare_view_session(source, Some(output.path().to_owned()))
        .err()
        .expect("invalid source does not publish a viewer session");
    let typed = error
        .downcast::<FailedChecks>()
        .expect("typed design validation report");
    assert!(!typed.violations.is_empty());
    assert!(typed.violations[0]
        .to_string()
        .contains("[E2:NicCoverage] 64 compute NICs not in any connection"));
    let actual: Vec<_> = typed
        .checks
        .report
        .checks()
        .iter()
        .filter(|row| !row.passed && row.severity == fabric_validate::CheckSeverity::Error)
        .collect();
    let expected_rows: Vec<_> = typed
        .violations
        .iter()
        .map(fabric_verify::design_validation::adapt_formal_invariant_violation)
        .collect();
    assert_eq!(
        serde_json::to_value(actual).unwrap(),
        serde_json::to_value(expected_rows).unwrap()
    );
    assert_eq!(typed.to_string(), typed.violations[0].to_string());
    assert!(!output.path().join(MODEL_FILE).exists());
    eprintln!("stock_viewer_equal opg256-shared-nics typed E2 refusal");
}

#[test]
fn source_free_a100_compute_detail_needs_its_exact_forwarding_rows() {
    let inputs = tempfile::tempdir().unwrap();
    let source = stage_logical_design("a100-brownfield-fixed-racks", inputs.path());
    let (_new, archive) = term_project(&source);
    drop(inputs);
    assert!(!source.exists());
    let path = "DC/HALL/rows[0]/row/racks[0]/rack/computers[0]/unit";
    let request = format!("/api/compute/{}", encoded(path));
    let archived = serve_expanded_oracle(&archive);
    let expected = archived.call("GET", &request, None);
    assert_eq!(expected.status, 200);
    let body: Value = serde_json::from_slice(&expected.body).unwrap();
    assert_eq!(body["path"], path);
    assert!(body["nvlink_summary"]["gpu_count"].as_u64().unwrap() > 0);
    assert!(
        body["nvlink_summary"]["total_nvlink_lanes"]
            .as_u64()
            .unwrap()
            > 0
    );
    for model in [archive.clone(), archive.join(MODEL_FILE)] {
        let normalized = serve(prepare_view_session(&model, None).unwrap());
        assert_eq!(normalized.call("GET", &request, None), expected);
        assert_eq!(
            normalized.call("GET", "/api/compute/no-such", None).status,
            404
        );
    }

    let seal = seal_of(&archive);
    let damaged = tempfile::tempdir().unwrap();
    copy_dir(&archive, damaged.path());
    let sqlite = damaged.path().join(MODEL_FILE);
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    assert!(
        db.execute(
            "delete from physical_fact where collection = 'internal_topology.device_forwarding'",
            [],
        )
        .unwrap()
            > 0
    );
    drop(db);
    let resealed = fabric_engine::model_store::physical::seal(&sqlite).unwrap();
    std::fs::write(damaged.path().join(SEAL_FILE), resealed.to_json().unwrap()).unwrap();
    assert_ne!(resealed.model_id, seal.model_id);
    let malformed = serve(prepare_view_session(damaged.path(), None).unwrap());
    assert_eq!(malformed.call("GET", &request, None).status, 500);
}

#[test]
#[ignore = "diagnostic pass over the genuine full CM2 archive"]
fn full_cm2_saved_first_cable_page_stays_within_request_limit() {
    let saved = std::env::var_os("COMPUTWIN_CM2_VERIFIED_ARCHIVE").map(std::path::PathBuf::from);
    let fresh = saved.is_none().then(|| {
        let inputs = tempfile::tempdir().unwrap();
        let source = stage_logical_design("cm2-hypercube", inputs.path());
        // Keep the authored twelve-dimensional full design here. Only the
        // independent corpus comparison uses the three-dimensional recipe.
        let output = term_project(&source);
        drop(inputs);
        assert!(!source.exists());
        output
    });
    let path = saved.unwrap_or_else(|| fresh.as_ref().unwrap().1.join(MODEL_FILE));
    let started = std::time::Instant::now();
    let session = prepare_view_session(&path, None).unwrap();
    let viewer = serve(session);
    eprintln!(
        "cm2_open_and_listen_s {:.6}",
        started.elapsed().as_secs_f64()
    );

    let started = std::time::Instant::now();
    let answer = viewer
        .client
        .get(format!("{}/api/fabric/cables?limit=1", viewer.base))
        .send()
        .and_then(|response| {
            let status = response.status().as_u16();
            Ok((status, response.bytes()?))
        });
    eprintln!(
        "cm2_first_cable_page_s {:.6}",
        started.elapsed().as_secs_f64()
    );
    let (status, body) = match answer {
        Ok(value) => value,
        Err(error) => {
            eprintln!("cm2_timeout={} {error:#}", error.is_timeout());
            // A timed-out control leaves a blocking old route operation. End this
            // isolated process so shutdown does not obscure the request interval.
            std::process::exit(124);
        }
    };
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let page: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(page["scope"], "");
    assert_eq!(page["page"]["limit"], 1);
    assert!(page["page"]["next_cursor"].is_string());
    assert_eq!(page["records"]["connectors"].as_array().unwrap().len(), 1);
    let run = page["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|run| run["address"] == "topology")
        .unwrap();
    let records = &page["terms"][run["term"].as_str().unwrap()]["records"];
    assert_eq!(records["cables"].as_array().unwrap().len(), 24576);
    assert_eq!(records["connectors"].as_array().unwrap().len(), 49152);
    assert_eq!(records["strands"].as_array().unwrap().len(), 49152);
    assert!(records["cables"]
        .as_array()
        .unwrap()
        .iter()
        .all(|cable| cable["length_m"] == 2.0));
    eprintln!("cm2_first_page_bytes {}", body.len());
}

#[test]
fn source_free_assembly_switch_details_follow_exact_physical_lanes() {
    use fabric_model::cable_assembly::AssemblyTermination;
    use fabric_model::normalized::Table;

    let fixtures = [
        ("designer-shuffle", "rack/groups[0]/leaf", 4),
        (
            "dual-rail-clos",
            "hall/rows[0]/row/leaf_racks[0]/rack/leaf_a",
            8,
        ),
        ("striped-planes", "separate/planes[0]/rack/switch", 8),
    ];
    let mut idle_checked = false;
    for (name, path, legs) in fixtures {
        let inputs = tempfile::tempdir().unwrap();
        let source = stage_logical_design(name, inputs.path());
        let (_normalized, archive) = term_project(&source);
        drop(inputs);
        assert!(!source.exists());

        let (fabric, reference) = serve_expanded_oracle_with_fabric(&archive);
        let switches: Vec<_> = fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| &group.switches))
            .collect();
        let device = switches.iter().find(|s| s.path == path).unwrap();
        let catalog = fabric.checked_connector_catalog().unwrap();
        let requests = format!("/api/switch-detail?path={}", encoded(path));
        let term = serve(prepare_view_session(&archive.join(MODEL_FILE), None).unwrap());
        let actual = term.json(&requests);
        let port_rows = actual["ports"].as_array().unwrap();
        assert_eq!(
            port_rows
                .iter()
                .map(|port| port["path"].as_str().unwrap())
                .collect::<Vec<_>>(),
            device
                .ports
                .iter()
                .map(|port| port.path.as_str())
                .collect::<Vec<_>>(),
            "{name}: logical port order"
        );
        let mut evaluated = 0;
        for port in port_rows {
            let here = port["path"].as_str().unwrap();
            let Some((conn, there)) = fabric.connections.iter().find_map(|conn| {
                if conn.src_path == here {
                    Some((conn, conn.dst_path.as_str()))
                } else if conn.dst_path == here {
                    Some((conn, conn.src_path.as_str()))
                } else {
                    None
                }
            }) else {
                continue;
            };
            let [id] = conn.segment_cable_ids.as_slice() else {
                continue;
            };
            let Some(assembly) = fabric.cable_assemblies.iter().find(|a| a.id == *id) else {
                continue;
            };
            let endpoints = |terminal_id: &str, lane: usize| {
                let terminal = assembly
                    .terminals
                    .iter()
                    .find(|t| t.id == terminal_id)
                    .unwrap();
                let AssemblyTermination::Mated { lane_ports, .. } = &terminal.termination else {
                    panic!("the observed leg has a nonmated terminal");
                };
                (terminal, lane_ports[lane].as_str())
            };
            let active = assembly.active_legs(&catalog).unwrap();
            let terminal = active
                .iter()
                .find_map(|leg| {
                    let (from, source) = endpoints(&leg.from_terminal, leg.from_pair);
                    let (to, destination) = endpoints(&leg.to_terminal, leg.to_pair);
                    if (source, destination) == (here, there) {
                        Some(from)
                    } else if (destination, source) == (here, there) {
                        Some(to)
                    } else {
                        None
                    }
                })
                .expect("the archived port pair is physically realized by an active leg");
            assert_eq!(port["connected_to"], there, "{name}: {here}");
            assert_eq!(port["cable_id"], *id, "{name}: {here}");
            assert_eq!(port["cable_ids"], json!([id]), "{name}: {here}");
            assert_eq!(
                port["connector_type"],
                json!(terminal.connector_type),
                "{name}: {here}"
            );
            assert_eq!(port["strand_count"], conn.positions, "{name}: {here}");
            assert_eq!(port["medium"], json!(conn.medium), "{name}: {here}");
            evaluated += 1;
        }
        assert_eq!(
            evaluated, legs,
            "{name}: independently proved assembly ports"
        );

        if let Some((device, spare)) = switches.iter().find_map(|switch| {
            switch
                .ports
                .iter()
                .find(|port| {
                    !fabric
                        .connections
                        .iter()
                        .any(|conn| conn.src_path == port.path || conn.dst_path == port.path)
                })
                .map(|port| (switch, port))
        }) {
            let detail = term.json(&format!(
                "/api/switch-detail?path={}",
                encoded(&device.path)
            ));
            let spare = detail["ports"]
                .as_array()
                .unwrap()
                .iter()
                .find(|port| port["path"] == spare.path)
                .unwrap();
            assert!(spare["connected_to"].is_null());
            assert_eq!(spare["cable_ids"], json!([]));
            idle_checked = true;
        }

        assert_eq!(
            term.call("GET", &requests, None),
            reference.call("GET", &requests, None),
            "{name}: complete diagnostic body"
        );
        if name == "designer-shuffle" {
            let (seal, mut stored) =
                crate::term_graph::load_model_pair(&archive, "viewer test").unwrap();
            let (cable_key, cable_row) = stored
                .model
                .rows
                .iter_mut()
                .find(|(key, row)| {
                    key.table == Table::CableTypes
                        && row
                            .pointer("/harness/template/strands")
                            .is_some_and(Value::is_array)
                })
                .unwrap();
            let strands = cable_row
                .pointer_mut("/harness/template/strands")
                .unwrap()
                .as_array_mut()
                .unwrap();
            assert_ne!(strands[1]["b"], strands[0]["b"]);
            strands[1]["b"] = strands[0]["b"].clone();
            let bad = tempfile::tempdir().unwrap();
            copy_dir(&archive, bad.path());
            let sqlite = bad.path().join(MODEL_FILE);
            let db = rusqlite::Connection::open(&sqlite).unwrap();
            assert_eq!(
                db.execute(
                    "update physical_fact set value = ?1
                     where term = ?2 and collection = 'cable_types' and key = ?3",
                    rusqlite::params![
                        serde_json::to_string(cable_row).unwrap(),
                        i64::from(cable_key.term.0),
                        cable_key.key
                    ],
                )
                .unwrap(),
                1
            );
            drop(db);
            let resealed = fabric_engine::model_store::physical::seal(&sqlite).unwrap();
            std::fs::write(bad.path().join(SEAL_FILE), resealed.to_json().unwrap()).unwrap();
            assert_ne!(resealed.model_id, seal.model_id);
            let err = match prepare_view_session(bad.path(), None) {
                Ok(_) => panic!("duplicate assembly strand position must fail"),
                Err(err) => err,
            };
            assert!(
                format!("{err:#}").contains("belongs to more than one strand"),
                "{err:#}"
            );
        }
    }
    assert!(
        idle_checked,
        "the stock fixtures must exercise an authored idle port"
    );
}

#[test]
fn source_free_cable_pages_match_packed_and_archived_assembly_rows() {
    for name in ["designer-shuffle", "dual-rail-clos", "striped-planes"] {
        let authoring = tempfile::tempdir().unwrap();
        let source = stage_logical_design(name, authoring.path());
        let (_normalized, archive) = term_project(&source);
        drop(authoring);
        assert!(!source.exists());

        let (old_fabric, historical) = serve_expanded_oracle_with_fabric(&archive);
        let mut assemblies: std::collections::BTreeMap<_, _> = old_fabric
            .cable_assemblies
            .iter()
            .map(|assembly| (assembly.id.clone(), json!(assembly)))
            .collect();
        assert!(!assemblies.is_empty(), "{name}: no authored assembly");
        let term = serve(prepare_view_session(&archive.join(MODEL_FILE), None).unwrap());
        let records = pages(
            &term,
            "/api/fabric/cables",
            &["connectors", "cables", "strands", "cable_assemblies"],
            31,
        );
        let actual: std::collections::BTreeMap<_, _> = records
            .into_iter()
            .filter_map(|((family, id), (scope, mut record))| {
                if family != "cable_assemblies" {
                    return None;
                }
                assert!(assemblies.contains_key(&id), "{name}: unexpected {id}");
                record["id"] = json!(id);
                Some((id, (scope, record)))
            })
            .collect();
        if name == "striped-planes" {
            // The root owns only assemblies, so the first cursor anchors
            // an assembly row on this real source-retired model.
            let endpoint = "/api/fabric/cables";
            let first = term.json(&format!("{endpoint}?limit=1"));
            let cursor = encoded(first["page"]["next_cursor"].as_str().unwrap());
            let next = term.json(&format!("{endpoint}?limit=1&cursor={cursor}"));
            let keys: Vec<_> = actual.keys().take(2).collect();
            assert_eq!(first["records"]["cable_assemblies"][0]["id"], *keys[0]);
            assert_eq!(next["records"]["cable_assemblies"][0]["id"], *keys[1]);
            for foreign in [
                format!("/api/packed/cables?limit=1&cursor={cursor}"),
                format!("{endpoint}?scope=nodes%5B0%5D%2Fnode&limit=1&cursor={cursor}"),
            ] {
                assert_eq!(term.call("GET", &foreign, None).status, 400, "{foreign}");
            }
        }
        assert_eq!(
            actual.len(),
            assemblies.len(),
            "{name}: whole physical inventory"
        );
        for (id, (_, record)) in &actual {
            assert_eq!(record, &assemblies[id], "{name}: {id}");
        }

        packed_pages(&term, "/api/packed/cables", |_, page| {
            let scope = page["scope"].as_str().unwrap();
            for record in page["records"]["cable_assemblies"].as_array().unwrap() {
                let id = record["id"].as_str().unwrap();
                assert_eq!(actual[id].0, scope, "{name}: placed ownership for {id}");
                assert_eq!(record, &actual[id].1, "{name}: packed versus ordinary {id}");
                assert_eq!(
                    assemblies.remove(id).as_ref(),
                    Some(record),
                    "{name}: duplicate {id}"
                );
            }
        });
        assert!(assemblies.is_empty(), "{name}: packed assembly omitted");
        let whole = pages(&historical, "/api/fabric/cables", &["cable_assemblies"], 31);
        assert_eq!(
            whole.len(),
            actual.len(),
            "{name}: historical assembly count"
        );
        for ((_, id), (_, record)) in whole {
            assert_eq!(record, actual[&id].1, "{name}: historical {id}");
        }
    }
}

#[test]
fn normalized_companion_strands_hold_the_cable_maps_to_the_saved_specification() {
    use fabric_engine::scoped_records::ScopedRecords;
    use fabric_model::normalized::Table;

    for (name, field) in [
        ("binary-cable-shuffle", "binary_map"),
        ("designer-shuffle", "harness"),
    ] {
        let source = design(name);
        let (_root, archive) = term_project(&source);
        let (_graph_tmp, _graph_dir, _fabric, graph) = expanded_graph_dir(&archive);
        let (saved, _) = crate::term_graph::load_for_inspect(&archive).unwrap();
        let check = |stored| {
            crate::term_view::check_companion_strands(
                &ScopedRecords::new(std::sync::Arc::new(stored))?,
                &graph,
            )
        };
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        check(saved.clone()).unwrap();
        let key = saved
            .model
            .rows
            .iter()
            .find(|(key, row)| key.table == Table::CableTypes && row[field].is_object())
            .unwrap()
            .0
            .clone();
        for remove in [false, true] {
            let mut changed = saved.clone();
            let map = &mut changed.model.rows.get_mut(&key).unwrap()[field];
            if remove {
                *map = serde_json::Value::Null;
            } else if field == "harness" {
                map["template"]["schema_version"] = serde_json::json!(99);
            } else {
                map["specification_revision"] = serde_json::json!("unrelated-revision");
            }
            let error = check(changed).unwrap_err();
            assert!(error.to_string().contains("bound cable"), "{error:#}");
        }
        assert_eq!(
            before,
            fabric_engine::model_store::flat_expansions_on_this_thread()
        );
    }
}

#[test]
fn normalized_companion_rejects_swapped_hierarchy_siblings() {
    use fabric_engine::scoped_records::ScopedRecords;
    use fabric_model::normalized::Table;

    let source = design("minimal-leaf-spine");
    let (_root, normalized) = term_project(&source);
    let (_graph_tmp, _graph_dir, _fabric, graph) = expanded_graph_dir(&normalized);
    let (mut saved, _) = crate::term_graph::load_for_inspect(&normalized).unwrap();
    let check = |saved| {
        crate::term_view::check_companion_physical_hierarchy(
            &ScopedRecords::new(std::sync::Arc::new(saved))?,
            &graph,
        )
    };
    let before = fabric_engine::build::expand::placement_listings();
    check(saved.clone()).unwrap();
    let keys: Vec<_> = saved
        .model
        .rows
        .keys()
        .filter(|key| key.table == Table::GraphHierarchy && key.term == saved.model.root)
        .take(2)
        .cloned()
        .collect();
    assert_eq!(keys.len(), 2);
    let a = saved.model.rows[&keys[0]].clone();
    let b = saved.model.rows[&keys[1]].clone();
    saved.model.rows.insert(keys[0].clone(), b);
    saved.model.rows.insert(keys[1].clone(), a);
    let error = check(saved).unwrap_err();
    assert!(error.to_string().contains("hierarchy order"), "{error:#}");
    assert_eq!(before, fabric_engine::build::expand::placement_listings());
}

#[test]
fn normalized_companion_checks_geometry_and_orphan_topology_roles() {
    use fabric_model::normalized::{RowKey, Table};
    use fabric_model::topology_scope::TopologyScopeRole;

    let source = design("minimal-leaf-spine");
    let (_root, archive) = term_project(&source);
    let (_graph_tmp, _graph_dir, _fabric, graph) = expanded_graph_dir(&archive);
    let (saved, _) = crate::term_graph::load_for_inspect(&archive).unwrap();
    let check = |saved| {
        crate::term_view::check_companion_physical_hierarchy(
            &fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved))?,
            &graph,
        )
    };
    check(saved.clone()).unwrap();
    for (field, rows) in [
        (
            "power_domains",
            json!([{"id":"feed","max_kw":10.0},{"id":"feed","max_kw":12.0}]),
        ),
        ("route_policies", json!([{"id":"route"},{"id":"route"}])),
        (
            "pathways",
            json!([{"name":"tray"},{"id":"tray","name":"other"}]),
        ),
    ] {
        let mut changed = saved.clone();
        if field == "power_domains" {
            changed.model.root_facts.insert(field.into(), rows);
        } else {
            changed.model.root_facts.insert(
                fabric_engine::build::fixed_routes_terms::STORED_FACT.into(),
                json!({"inputs":{(field):rows}}),
            );
        }
        let error = check(changed).unwrap_err();
        assert!(
            format!("{error:#}").contains("duplicate semantic identity"),
            "{field}: {error:#}"
        );
    }
    let mut geometry =
        fabric_model::device_geometry::DeviceGeometry::resolve(None, 8, 0.6, 0.04445, 1, 0.0);
    geometry.width_m = -1.0;
    for (table, value) in [
        (
            Table::DeviceGeometry,
            serde_json::to_value(geometry).unwrap(),
        ),
        (
            Table::TopologyScopes,
            serde_json::to_value(TopologyScopeRole::TorusNode).unwrap(),
        ),
        (Table::DedicatedLeafRowOrdinals, serde_json::json!(1)),
    ] {
        let mut changed = saved.clone();
        changed.model.present.insert(table);
        changed.model.rows.insert(
            RowKey {
                term: changed.model.root,
                table,
                key: "missing-from-hierarchy".into(),
            },
            value,
        );
        let error = check(changed).unwrap_err();
        let words = format!("{error:#}");
        assert!(
            words.contains("missing-from-hierarchy"),
            "{table:?}: {words}"
        );
    }
}

#[test]
fn normalized_companion_source_locations_require_a_captured_document_and_valid_span() {
    let source = design("minimal-leaf-spine");
    let (_root, normalized) = term_project(&source);
    let (saved, _) = crate::term_graph::load_for_inspect(&normalized).unwrap();
    let check = |model: &fabric_model::normalized::Model| {
        fabric_engine::build::origins::check_saved_locations(model, &saved.sources)
    };
    check(&saved.model).unwrap();
    for unknown_document in [false, true] {
        let mut model = saved.model.clone();
        let cell = model
            .cells
            .values_mut()
            .flatten()
            .find(|c| !c.source.is_empty())
            .unwrap();
        let (file, _) = cell.source.rsplit_once(':').unwrap();
        cell.source = if unknown_document {
            "absent-from-the-seal.v:1.1-2.2".into()
        } else {
            format!("{file}:2.2-1.1")
        };
        let words = format!("{:#}", check(&model).unwrap_err());
        let expected = if unknown_document {
            "outside the stored sources"
        } else {
            "invalid source origin span"
        };
        assert!(words.contains(expected), "{words}");
    }
}
