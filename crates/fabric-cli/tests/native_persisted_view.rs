//! Saved native viewer admission must not depend on HDL sources or tools.
use crate::common::build;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Child, Command},
    time::{Duration, Instant},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn succeeded(output: std::process::Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn get_response(address: &str, path: &str) -> Vec<u8> {
    get_response_with_accept(address, path, None)
}

fn get_response_with_accept(address: &str, path: &str, accept: Option<&str>) -> Vec<u8> {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nHost: {address}\r\nConnection: close\r\n"
    )
    .unwrap();
    if let Some(accept) = accept {
        write!(stream, "Accept: {accept}\r\n").unwrap();
    }
    write!(stream, "\r\n").unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    response
}

fn get_bytes(address: &str, path: &str) -> Vec<u8> {
    let response = get_response(address, path);
    assert!(
        response.starts_with(b"HTTP/1.0 200"),
        "{path}: {}",
        String::from_utf8_lossy(&response)
    );
    let split = response.windows(4).position(|s| s == b"\r\n\r\n").unwrap();
    response[split + 4..].to_vec()
}
fn get_body(address: &str, path: &str) -> String {
    String::from_utf8(get_bytes(address, path)).unwrap()
}
fn get(address: &str, path: &str) -> Value {
    serde_json::from_str(&get_body(address, path)).unwrap()
}

fn escape_query(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Visit each actual scope and all of its pages. A flat viewer returns all rows at the root;
/// a term viewer only returns rows owned by the requested placement.
pub(super) fn listing(address: &str, path: &str) -> Value {
    let mut merged = serde_json::Map::new();
    let mut scopes = vec![String::new()];
    let mut visited = std::collections::BTreeSet::new();
    while let Some(scope) = scopes.pop() {
        assert!(
            visited.insert(scope.clone()),
            "duplicate placement run for {scope}"
        );
        let mut request = format!("{path}?limit=100000");
        if !scope.is_empty() {
            request.push_str(&format!("&scope={}", escape_query(&scope)));
        }
        let mut cursor = None::<String>;
        loop {
            let page = if let Some(cursor) = &cursor {
                get(
                    address,
                    &format!("{request}&cursor={}", escape_query(cursor)),
                )
            } else {
                get(address, &request)
            };
            assert_eq!(page["scope"], scope);
            if cursor.is_none() {
                for run in page["runs"].as_array().unwrap().iter().rev() {
                    let address = run["address"].as_str().unwrap();
                    let first = run["first"].as_u64().unwrap();
                    let count = run["count"].as_u64().unwrap();
                    for index in (first..first + count).rev() {
                        scopes.push(address.replacen("{}", &index.to_string(), 1));
                    }
                }
            }
            for (family, rows) in page["records"].as_object().unwrap() {
                merged
                    .entry(family.clone())
                    .or_insert_with(|| Value::Array(Vec::new()))
                    .as_array_mut()
                    .unwrap()
                    .extend(rows.as_array().unwrap().iter().cloned().map(|mut row| {
                        if !scope.is_empty() {
                            for field in ["id", "path"] {
                                if let Some(local) = row[field].as_str() {
                                    let absolute = if local.is_empty() {
                                        scope.clone()
                                    } else {
                                        format!("{scope}/{local}")
                                    };
                                    row[field] = json!(absolute);
                                }
                            }
                        }
                        if let Some(y) = row["y"].as_f64().filter(|_| path == "/api/layout") {
                            // The viewer composes the scope frame before adding any diagram offset.
                            // Rotation around Y does not change the rack elevation coordinate.
                            let scope_y = page["frame"]["offset_m"][1].as_f64().unwrap_or(0.0);
                            let diagram_y =
                                row["diagram_frame"]["offset_m"][1].as_f64().unwrap_or(0.0);
                            row["y"] = json!(y + scope_y + diagram_y);
                        }
                        row
                    }));
            }
            match page["page"]["next_cursor"].as_str() {
                Some(next) => cursor = Some(next.to_owned()),
                None => break,
            }
        }
    }
    Value::Object(merged)
}
#[derive(Default)]
struct PackedInventory {
    cables: std::collections::BTreeMap<String, Option<u64>>,
    connectors: std::collections::BTreeSet<String>,
}

fn packed_inventory(host: &str) -> PackedInventory {
    let mut result = PackedInventory::default();
    let mut scopes = vec![String::new()];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(scope) = scopes.pop() {
        assert!(seen.insert(scope.clone()), "repeated packed scope {scope}");
        let base = get(
            host,
            &format!("/api/packed/base?scope={}", escape_query(&scope)),
        );
        assert_eq!(base["format"], "computwin.viewer-packed-base.v1");
        assert_eq!(base["scope"], scope);
        let mut cursor: Option<String> = None;
        loop {
            let mut path = format!("/api/packed/cables?limit=3&scope={}", escape_query(&scope));
            if let Some(cursor) = &cursor {
                path.push_str(&format!("&cursor={}", escape_query(cursor)));
            }
            let page = get(host, &path);
            assert_eq!(page["format"], "computwin.viewer-packed-cables.v1");
            assert_eq!(page["scope"], scope);
            if cursor.is_none() {
                for run in page["runs"].as_array().unwrap().iter().rev() {
                    let first = run["first"].as_u64().unwrap();
                    let count = run["count"].as_u64().unwrap();
                    let address = run["address"].as_str().unwrap();
                    assert!(page["terms"].get(run["term"].as_str().unwrap()).is_some());
                    for index in (first..first + count).rev() {
                        scopes.push(address.replacen("{}", &index.to_string(), 1));
                    }
                }
            }
            let records = &page["records"];
            let response = get_response_with_accept(host, &path, Some("application/octet-stream"));
            assert!(
                response.starts_with(b"HTTP/1.0 200"),
                "{}",
                String::from_utf8_lossy(&response)
            );
            let split = response.windows(4).position(|s| s == b"\r\n\r\n").unwrap();
            let head = std::str::from_utf8(&response[..split]).unwrap();
            let header = |field: &str| {
                head.lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case(field))
                    .map(|(_, value)| value.trim())
            };
            assert!(header("vary")
                .unwrap()
                .split(',')
                .any(|value| value.trim().eq_ignore_ascii_case("accept")));
            assert_eq!(header("x-computwin-scope"), Some(scope.as_str()));
            let held_next = page["page"]["next_cursor"].as_str();
            assert_eq!(header("x-computwin-next-cursor"), held_next);
            let bytes = &response[split + 4..];
            let wire = fabric_viewer::packed::decode_packed_cable_wire_header(bytes).unwrap();
            let cable_ids = fabric_viewer::packed::decode_packed_cable_ids(bytes, &wire).unwrap();
            assert_eq!(json!(cable_ids), records["cable_ids"]);
            assert_eq!(
                wire.num_connectors(),
                records["connector_addresses"].as_array().unwrap().len()
            );
            let cable_offset = wire.section_offsets().cables;
            for (i, id) in cable_ids.into_iter().enumerate() {
                let start = cable_offset + 16 * i + 8;
                let length = u64::from_le_bytes(bytes[start..start + 8].try_into().unwrap());
                assert_eq!(records["cables"][i][2].as_u64(), Some(length));
                assert!(result.cables.insert(id, Some(length)).is_none());
            }
            for row in records["unplaced_cables"].as_array().unwrap() {
                let id = row["id"].as_str().unwrap().to_owned();
                let length = row["length_m"].as_f64().map(|m| (m * 1.0e9).round() as u64);
                assert!(result.cables.insert(id, length).is_none());
            }
            result.connectors.extend(
                records["connector_addresses"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|value| value.as_str().unwrap().to_owned())
                    .chain(
                        records["unplaced_connectors"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|value| value["id"].as_str().unwrap().to_owned()),
                    ),
            );
            match held_next {
                Some(next) => cursor = Some(next.to_owned()),
                None => break,
            }
        }
    }
    result
}

fn view(input: &Path, output: &Path, session: &Path, log: &Path) -> Running {
    spawn_view(input, output, session, log, false, false)
}
/// `source_hdl` keeps the real HDL toolchain available (source designs);
/// saved graphs are viewed with it disabled to prove they are source-free.
fn spawn_view(
    input: &Path,
    output: &Path,
    session: &Path,
    log: &Path,
    source_hdl: bool,
    record_stages: bool,
) -> Running {
    let log = fs::File::create(log).unwrap();
    let mut command = cli();
    command
        .arg("view")
        .arg(input)
        .args(["--no-open", "--port", "0", "--session-file"])
        .arg(session)
        .arg("--output-dir")
        .arg(output);
    if !source_hdl {
        command.env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys");
    }
    if record_stages {
        command.env("COMPUTWIN_STAGE_TIMING", "1");
    }
    Running(
        command
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    )
}
fn assert_view_rejected(input: &Path, scratch: &Path, fault: &str, model_file: &str) {
    let output = scratch.join("output");
    let session = scratch.join("session.json");
    let log = scratch.join("viewer.log");
    let mut child = view(input, &output, &session, &log);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert!(!status.success(), "accepted {fault}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "accepted {fault}: {}",
            fs::read_to_string(&log).unwrap()
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(!session.exists(), "published ready session for {fault}");
    assert!(
        !output.join(model_file).exists(),
        "published model for {fault}"
    );
}

#[test]
fn saved_native_view_is_source_free_exact_and_rejects_corrupt_artifacts() {
    for project in ["nvl72-gb200", "numa"] {
        let dir = tempfile::tempdir().unwrap();
        let graph = build(dir.path(), project);
        if project == "nvl72-gb200" {
            assert_nvl72_term_view(&graph, dir.path());
            continue;
        }
        use fabric_engine::model_store::{self, Seal, MODEL_FILE, SEAL_FILE};
        let bytes = fs::read(graph.join(MODEL_FILE)).unwrap();
        let seal = fs::read(graph.join(SEAL_FILE)).unwrap();
        let integrity = Seal::from_json(&seal).unwrap();
        assert_eq!(integrity.evidence_level, "diagnostic_only");
        let (expected, inspected) = crate::common::inspect_sealed_fixture(&graph);
        let computes = expected["computes"].as_array().unwrap();
        assert_eq!(computes.len(), 1);
        assert_eq!(computes[0]["path"], "host");
        assert!(computes[0]["height_u"].is_null());
        assert!(!expected["source_origins"].is_null());
        assert_eq!(inspected["evidence_level"], "diagnostic_only");

        let pair = dir.path().join("pair");
        fs::create_dir_all(pair.join("trust")).unwrap();
        let detached = pair.join(MODEL_FILE);
        fs::copy(graph.join(MODEL_FILE), &detached).unwrap();
        // Repacking the physical database changes its byte-bound identity. The
        // detached viewer must export the newly admitted bytes verbatim.
        {
            let db = rusqlite::Connection::open(&detached).unwrap();
            let page_size: i64 = db
                .query_row("PRAGMA page_size", [], |row| row.get(0))
                .unwrap();
            let alternate = if page_size == 8192 { 4096 } else { 8192 };
            db.pragma_update(None, "page_size", alternate).unwrap();
            db.execute_batch("VACUUM").unwrap();
        }
        let pair_bytes = fs::read(&detached).unwrap();
        assert_ne!(pair_bytes, bytes);
        let mut stale = integrity.clone();
        stale.sha256 = format!("{:x}", Sha256::digest(&pair_bytes));
        assert!(model_store::physical::open_sealed(&detached, &stale).is_err());
        let pair_integrity = model_store::physical::seal(&detached).unwrap();
        assert_ne!(pair_integrity.model_id, integrity.model_id);
        let pair_seal = pair_integrity.to_json().unwrap();
        fs::write(pair.join(SEAL_FILE), &pair_seal).unwrap();
        let repacked = model_store::read_sealed(&detached, &pair_integrity).unwrap();
        assert_eq!(json!(repacked.flat_view().unwrap().fabric), expected);

        for (index, (input, captured_bytes, captured_seal)) in [
            (graph.clone(), &bytes, &seal),
            (graph.join(MODEL_FILE), &bytes, &seal),
            (detached, &pair_bytes, &pair_seal),
        ]
        .into_iter()
        .enumerate()
        {
            let output = dir.path().join(format!("viewer-{index}"));
            let session = dir.path().join(format!("session-{index}.json"));
            let log = dir.path().join(format!("viewer-{index}.log"));
            let mut child = view(&input, &output, &session, &log);
            let deadline = Instant::now() + Duration::from_secs(60);
            while !session.exists() {
                assert!(
                    child.0.try_wait().unwrap().is_none(),
                    "backend exited: {}",
                    fs::read_to_string(&log).unwrap()
                );
                assert!(
                    Instant::now() < deadline,
                    "backend not ready: {}",
                    fs::read_to_string(&log).unwrap()
                );
                std::thread::sleep(Duration::from_millis(30));
            }
            let session_value: Value =
                serde_json::from_slice(&fs::read(&session).unwrap()).unwrap();
            let address = session_value["api_url"]
                .as_str()
                .unwrap()
                .strip_prefix("http://")
                .unwrap();
            assert!(address.starts_with("127.0.0.1:"));
            assert!(get_response(address, "/api/system-model").starts_with(b"HTTP/1.0 404"));
            let inventory = listing(address, "/api/fabric/base");
            let layout = listing(address, "/api/layout");
            assert_eq!(inventory["racks"], expected["racks"]);
            assert!(layout["racks"].as_array().unwrap().is_empty());
            assert!(layout["devices"].as_array().unwrap().is_empty());
            let devices = inventory["devices"].as_array().unwrap();
            assert_eq!(devices.len(), 1);
            assert_eq!(devices[0]["path"], computes[0]["path"]);
            assert!(devices[0]["height_u"].is_null());
            assert_eq!(layout["unplaced_devices"].as_array().unwrap().len(), 1);
            let cables = listing(address, "/api/fabric/cables");
            assert!(cables["cables"].as_array().unwrap().is_empty());
            assert_eq!(fs::read(output.join(MODEL_FILE)).unwrap(), *captured_bytes);
            assert_eq!(fs::read(output.join(SEAL_FILE)).unwrap(), *captured_seal);
        }
        assert_bad_view_artifacts(&graph, dir.path());
    }
}

fn assert_nvl72_term_view(graph: &Path, scratch: &Path) {
    use fabric_engine::model_store::{self, Seal};

    let bytes = fs::read(graph.join("model.sqlite")).unwrap();
    let seal_bytes = fs::read(graph.join("trust/model.sqlite.json")).unwrap();
    let seal = Seal::from_json(&seal_bytes).unwrap();
    let model = model_store::read_sealed(&graph.join("model.sqlite"), &seal).unwrap();
    let saved = model.flat_view().unwrap().fabric;
    let original =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/nvl72-gb200/design.v");
    let (_orig_archive, _orig_seal, orig_stored) = crate::common::build_physical_archive(&original);
    let orig_fabric = orig_stored.flat_view().unwrap().fabric;
    assert_eq!(json!(saved.computes), json!(orig_fabric.computes));
    assert_eq!(json!(saved.switches), json!(orig_fabric.switches));
    assert!(saved.source_origins.is_some());
    let links = |fabric: &fabric_model::FabricDef| {
        serde_json::to_value(&fabric.internal_topology.as_ref().unwrap().logical_links).unwrap()
    };
    assert_eq!(links(&saved), links(&orig_fabric));
    assert_eq!(links(&saved).as_array().unwrap().len(), 1296);
    assert_eq!((saved.computes.len(), saved.switches.len()), (18, 9));

    let output = scratch.join("viewer");
    let session = scratch.join("session.json");
    let log = scratch.join("viewer.log");
    let mut child = view(graph, &output, &session, &log);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !session.exists() {
        assert!(
            child.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
            "{}",
            fs::read_to_string(&log).unwrap()
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    let session: Value = serde_json::from_slice(&fs::read(session).unwrap()).unwrap();
    let address = session["api_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap();
    assert!(address.starts_with("127.0.0.1:"));
    assert!(get_response(address, "/api/system-model").starts_with(b"HTTP/1.0 404"));
    let inventory = listing(address, "/api/fabric/base");
    let actual = inventory["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|device| device["path"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    let expected = saved
        .computes
        .iter()
        .map(|device| device.path.as_str())
        .chain(saved.switches.iter().map(|device| device.path.as_str()))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(actual.len(), 27);
    assert_eq!(actual, expected);
    let layout = listing(address, "/api/layout");
    let racks = layout["racks"].as_array().unwrap();
    assert_eq!(racks.len(), saved.racks.len());
    for row in racks {
        let rack = saved
            .racks
            .iter()
            .find(|rack| row["id"] == rack.id)
            .unwrap();
        if rack.position_3d.is_none() {
            assert_eq!(row["position_kind"], "diagram");
            let retained = inventory["racks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["id"] == rack.id)
                .unwrap();
            assert!(retained["position_3d"].is_null());
        } else {
            assert_eq!(row["position_kind"], "model");
        }
    }
    let cables = listing(address, "/api/fabric/cables");
    assert!(cables["cables"].as_array().unwrap().is_empty());
    assert_eq!(fs::read(output.join("model.sqlite")).unwrap(), bytes);
    assert_eq!(
        fs::read(output.join("trust/model.sqlite.json")).unwrap(),
        seal_bytes
    );
    assert_eq!(seal.evidence_level, "diagnostic_only");
    drop(child);
    assert_bad_view_artifacts(graph, scratch);
}

fn assert_bad_view_artifacts(graph: &Path, scratch: &Path) {
    use fabric_engine::model_store::{Seal, MODEL_FILE, SEAL_FILE};

    let model = graph.join(MODEL_FILE);
    let seal = graph.join(SEAL_FILE);
    let bytes = fs::read(&model).unwrap();
    let seal_bytes = fs::read(&seal).unwrap();
    let meta = graph.join("meta.json");
    let has_graph = Seal::from_json(&seal_bytes).unwrap().graph.is_some();
    let old_meta = has_graph.then(|| fs::read(&meta).unwrap());
    for (index, fault) in [
        "missing seal",
        "corrupt seal",
        "corrupt model",
        "corrupt graph",
        "missing graph",
        "forged authority",
    ]
    .into_iter()
    .filter(|fault| has_graph || !matches!(*fault, "corrupt graph" | "missing graph"))
    .enumerate()
    {
        match fault {
            "missing seal" => fs::remove_file(&seal).unwrap(),
            "corrupt seal" => fs::write(&seal, b"{}").unwrap(),
            "corrupt model" => fs::write(&model, b"{}").unwrap(),
            "missing graph" => fs::remove_file(&meta).unwrap(),
            "forged authority" => {
                let mut forged: Value = serde_json::from_slice(&seal_bytes).unwrap();
                forged["evidence_level"] = json!("checked");
                fs::write(&seal, serde_json::to_vec(&forged).unwrap()).unwrap();
            }
            _ => fs::write(&meta, b"{}").unwrap(),
        }
        let rejected = scratch.join(format!("rejected-{index}"));
        fs::create_dir(&rejected).unwrap();
        assert_view_rejected(graph, &rejected, fault, MODEL_FILE);
        if fault == "forged authority" {
            let diagnostic = fs::read_to_string(rejected.join("viewer.log")).unwrap();
            assert!(
                diagnostic.contains("the seal evidence level differs from the model"),
                "{diagnostic}"
            );
        }
        fs::write(&model, &bytes).unwrap();
        fs::write(&seal, &seal_bytes).unwrap();
        if let Some(old_meta) = &old_meta {
            fs::write(&meta, old_meta).unwrap();
        }
    }
}

fn device_of(port: &str) -> &str {
    port.rsplit_once('/').unwrap().0
}
fn no_yaml_files(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            no_yaml_files(&path);
        } else {
            let name = path.file_name().unwrap().to_string_lossy().to_lowercase();
            assert!(
                !name.ends_with(".yaml") && !name.ends_with(".yml") && !name.ends_with(".yaml.gz"),
                "viewer wrote {}",
                path.display()
            );
        }
    }
}

/// The rendered rack, cables and logical topology must be exactly what the
/// sealed system model says, whichever input form the viewer was given.
fn assert_rack_to_chip_view(input: &Path, source: &Path, source_hdl: bool) {
    use fabric_engine::model_store::{MODEL_FILE, SEAL_FILE};

    let (_tmp_archive, _seal, stored) = crate::common::build_physical_archive(source);
    let independent = stored.fabric().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("viewer");
    let session = dir.path().join("session.json");
    let log = dir.path().join("viewer.log");
    let mut child = spawn_view(input, &output, &session, &log, source_hdl, false);
    let deadline = Instant::now() + Duration::from_secs(120);
    while !session.exists() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "backend exited: {}",
            fs::read_to_string(&log).unwrap()
        );
        assert!(
            Instant::now() < deadline,
            "backend not ready: {}",
            fs::read_to_string(&log).unwrap()
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    let session_value: Value = serde_json::from_slice(&fs::read(&session).unwrap()).unwrap();
    let address = session_value["api_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap()
        .to_owned();
    let (_, held) = crate::common::verified_model(&output);
    let held = held.flat_view().unwrap().fabric;
    assert_eq!(
        json!(held.device_rack_placements),
        json!(independent.device_rack_placements)
    );
    assert_eq!(json!(held.connections), json!(independent.connections));
    assert_eq!(json!(held.connectors), json!(independent.connectors));
    if !source_hdl {
        for file in [MODEL_FILE, SEAL_FILE] {
            assert_eq!(
                fs::read(output.join(file)).unwrap(),
                fs::read(input.join(file)).unwrap()
            );
        }
    }
    let fabric = json!(held);

    // Authored placements (constraints.tcl): servers at U 1+2i, ToRs at 39, 40.
    let placements = fabric["device_rack_placements"].as_object().unwrap();
    for i in 0..8u64 {
        assert_eq!(
            placements[&format!("rack/servers[{i}]/host")]["start_u"],
            1 + 2 * i
        );
    }
    assert_eq!(placements["rack/tor_a_switch"]["start_u"], 39);
    assert_eq!(placements["rack/tor_b_switch"]["start_u"], 40);

    let layout = listing(&address, "/api/layout");
    assert_eq!(layout["racks"].as_array().unwrap().len(), 1);
    let devices = layout["devices"].as_array().unwrap();
    let servers: Vec<_> = devices
        .iter()
        .filter(|d| d["node_kind"] == "compute")
        .collect();
    let tors: Vec<_> = devices
        .iter()
        .filter(|d| d["node_kind"] == "switch")
        .collect();
    assert_eq!((servers.len(), tors.len()), (8, 2));
    assert_eq!(devices.len(), 10);
    // The two spines are outside the rack and stay unplaced inventory.
    assert_eq!(layout["unplaced_devices"].as_array().unwrap().len(), 2);
    for device in devices {
        assert_eq!(device["rack_id"], "rack");
        let placement = &placements[device["path"].as_str().unwrap()];
        let start_u = placement["start_u"].as_f64().unwrap();
        assert_eq!(device["height_u"], placement["height_u"]);
        // Rack-unit pitch is 0.044 m; y is the bottom of the occupied slot.
        let y = device["y"].as_f64().unwrap();
        assert!(
            (y - (start_u - 1.0) * 0.044).abs() < 1e-9,
            "{} at U{start_u} rendered at y={y}",
            device["path"]
        );
    }

    let cables = listing(&address, "/api/fabric/cables");
    assert_eq!(
        cables["cables"].as_array().unwrap().len(),
        fabric["connections"].as_array().unwrap().len()
    );
    assert_eq!(
        cables["connectors"].as_array().unwrap().len(),
        fabric["connectors"].as_array().unwrap().len()
    );

    let logical = get(&address, "/api/logical");
    let mut expected = std::collections::BTreeMap::<(String, String), u64>::new();
    for connection in fabric["connections"].as_array().unwrap() {
        let mut ends = [
            device_of(connection["src_path"].as_str().unwrap()).to_owned(),
            device_of(connection["dst_path"].as_str().unwrap()).to_owned(),
        ];
        ends.sort();
        let [a, b] = ends;
        *expected.entry((a, b)).or_default() += 1;
    }
    assert_eq!(
        logical["total_port_links"],
        fabric["connections"].as_array().unwrap().len()
    );
    assert_eq!(logical["total_links"], expected.len());
    let mut rendered = std::collections::BTreeMap::<(String, String), u64>::new();
    for link in logical["links"].as_array().unwrap() {
        let mut ends = [
            link["source_device"].as_str().unwrap().to_owned(),
            link["target_device"].as_str().unwrap().to_owned(),
        ];
        ends.sort();
        let [a, b] = ends;
        *rendered.entry((a, b)).or_default() += link["port_count"].as_u64().unwrap();
    }
    assert_eq!(rendered, expected);

    drop(child);
    no_yaml_files(dir.path());
}

#[test]
fn rack_to_chip_source_view_matches_the_system_model() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let design = root.join("examples/designs/rack-to-chip/design.v");
    assert_rack_to_chip_view(&design, &design, true);
}

#[test]
fn rack_to_chip_saved_graph_view_matches_the_system_model() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let graph = dir.path().join("rack-to-chip.graph");
    let design = root.join("examples/designs/rack-to-chip/design.v");
    let build = cli()
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    succeeded(build);
    no_yaml_files(&graph);
    assert_rack_to_chip_view(&graph, &design, false);
}

#[test]
fn explicit_sqlite_view_serves_a_bounded_seal_without_graphir() {
    use fabric_engine::model_store::{MODEL_FILE, SEAL_FILE};

    let dir = tempfile::tempdir().unwrap();
    let graph = build(dir.path(), "minimal-leaf-spine");
    assert!(!graph.join("meta.json").exists());
    let detached = dir.path().join("detached");
    fs::create_dir_all(detached.join("trust")).unwrap();
    for file in [MODEL_FILE, SEAL_FILE] {
        fs::copy(graph.join(file), detached.join(file)).unwrap();
    }
    let input = detached.join(MODEL_FILE);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&input, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let output = dir.path().join("exported");
    let session = dir.path().join("session.json");
    let log = dir.path().join("viewer.log");
    let mut child = spawn_view(&input, &output, &session, &log, false, true);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !session.exists() {
        assert!(
            child.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
            "{}",
            fs::read_to_string(&log).unwrap()
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    let session: Value = serde_json::from_slice(&fs::read(&session).unwrap()).unwrap();
    let address = session["api_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap();
    let inventory = listing(address, "/api/fabric/base");
    assert_eq!(inventory["devices"].as_array().unwrap().len(), 11);
    let graph_loads = || {
        fs::read_to_string(&log)
            .unwrap()
            .matches("A2C_PROFILE derive part info:")
            .count()
    };
    assert_eq!(
        graph_loads(),
        0,
        "inventory decoded the graph before routing"
    );

    for file in [MODEL_FILE, SEAL_FILE] {
        assert_eq!(
            fs::read(output.join(file)).unwrap(),
            fs::read(detached.join(file)).unwrap()
        );
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(output.join(MODEL_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    // Mutate only the original graph backing. Inventory and the first route must
    // keep the admitted snapshot, even though it did not materialize graph rows.
    let db = rusqlite::Connection::open(&input).unwrap();
    assert!(
        db.execute("DELETE FROM wire_binding WHERE cell != ''", [])
            .unwrap()
            > 0
    );
    db.close().unwrap();
    assert_eq!(listing(address, "/api/fabric/base"), inventory);

    let from = "hosts[0]/server/nic0";
    let to = "hosts[1]/server/nic0";
    let query = format!(
        "/api/path?from={}&to={}",
        escape_query(from),
        escape_query(to)
    );
    let path = get(address, &query);
    assert_eq!(path["from"]["path"], from);
    assert_eq!(path["to"]["path"], to);
    assert_eq!(path["totals"]["hops"], 4);
    assert_eq!(path["totals"]["cable_length_nm"], 4_000_000_000_u64);
    assert_eq!(
        graph_loads(),
        1,
        "the first route decodes the admitted graph"
    );
    assert_eq!(get(address, &query), path);
    assert_eq!(graph_loads(), 1, "the same viewer reuses its routes");

    let query = format!("/api/path?from=leaf_a%2Fnope&to={}", escape_query(to));
    let response = get_response(address, &query);
    assert!(response.starts_with(b"HTTP/1.0 422"));
    let split = response.windows(4).position(|s| s == b"\r\n\r\n").unwrap();
    let refusal: Value = serde_json::from_slice(&response[split + 4..]).unwrap();
    assert_eq!(refusal["kind"], "endpoint_not_found");
    let error = refusal["error"].as_str().unwrap();
    assert_eq!(
        error,
        "trace endpoint not found: 'leaf_a/nope' is not a port of 'leaf_a'; its ports are:\n  \
         leaf_a/p0\n  leaf_a/p1\n  leaf_a/p10\n  leaf_a/p11\n  leaf_a/p12\n  leaf_a/p13\n  \
         leaf_a/p14\n  leaf_a/p15\n  ... and 8 more"
    );

    drop(child);

    let tampered = dir.path().join("tampered");
    fs::create_dir(&tampered).unwrap();
    assert_view_rejected(&input, &tampered, "changed original database", MODEL_FILE);

    fs::write(detached.join(SEAL_FILE), b"{}").unwrap();
    let rejected = dir.path().join("rejected");
    fs::create_dir(&rejected).unwrap();
    assert_view_rejected(&input, &rejected, "invalid detached seal", MODEL_FILE);
}

#[test]
fn persisted_view_exposes_every_copper_nvlink_cable_and_position() {
    let dir = tempfile::tempdir().unwrap();
    let graph = build(dir.path(), "../../tests/fixtures/verilog/progression/C04");
    let output = dir.path().join("copper-view");
    let session = dir.path().join("copper-session.json");
    let log = dir.path().join("copper-view.log");
    let mut child = view(&graph, &output, &session, &log);
    let deadline = Instant::now() + Duration::from_secs(60);
    while !session.exists() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "{}",
            fs::read_to_string(&log).unwrap()
        );
        assert!(
            Instant::now() < deadline,
            "{}",
            fs::read_to_string(&log).unwrap()
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    let session: Value = serde_json::from_slice(&fs::read(&session).unwrap()).unwrap();
    let address = session["api_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap();
    let inventory = listing(address, "/api/fabric/cables");
    let copper = inventory["cables"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["medium"] == "copper")
        .collect::<Vec<_>>();
    assert_eq!(copper.len(), 64);
    let mut endpoint_ids = std::collections::HashSet::new();
    for cable in copper {
        assert_eq!(cable["length_m"], 0.5);
        assert_eq!(cable["strand_count"], 1);
        endpoint_ids.insert(cable["connector_a"].as_str().unwrap());
        endpoint_ids.insert(cable["connector_b"].as_str().unwrap());
    }
    assert_eq!(endpoint_ids.len(), 128);
    let connectors = inventory["connectors"].as_array().unwrap();
    assert_eq!(
        connectors
            .iter()
            .filter(|c| endpoint_ids.contains(c["id"].as_str().unwrap()))
            .count(),
        128
    );
    let projected = copied_term_fabric(&graph, &output);
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/progression/C04/design.json");
    let (_tmp_archive, _seal, stored) = crate::common::build_physical_archive(&source);
    let expected = serde_json::to_value(stored.fabric().unwrap()).unwrap();
    let copper_rows = |fabric: &Value| {
        fabric["connectors"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["medium"] == "copper")
            .map(|c| (c["id"].as_str().unwrap().to_owned(), c.clone()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let copper_connectors = copper_rows(&projected);
    assert_eq!(copper_connectors.len(), 128);
    assert!(copper_connectors
        .values()
        .all(|c| c["connector_type"] == "Simplex"));
    assert_eq!(copper_connectors, copper_rows(&expected));
    // The desktop consumes packed inventory, not only the lean inspection API.
    let packed = packed_inventory(address);
    for cable in inventory["cables"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["medium"] == "copper")
    {
        let id = cable["id"].as_str().unwrap();
        let expected_length = cable["length_m"]
            .as_f64()
            .map(|m| (m * 1.0e9).round() as u64);
        assert_eq!(packed.cables.get(id), Some(&expected_length), "{id}");
        for field in ["connector_a", "connector_b"] {
            assert!(
                packed.connectors.contains(cable[field].as_str().unwrap()),
                "{cable}"
            );
        }
    }
    assert!(copper_connectors
        .keys()
        .all(|id| packed.connectors.contains(id)));
    let (reopened, _index) = crate::common::graph_of_saved_model(&graph);
    assert_eq!(
        reopened
            .edges()
            .filter(|e| e
                .attrs()
                .is_some_and(|a| a.medium == fabric_graph::physical::CableMedium::Copper))
            .count(),
        64
    );
}

/// Read the viewer's copied pair through the sealed-model reader, with no authoring files.
fn copied_term_fabric(graph: &Path, output: &Path) -> Value {
    use fabric_engine::model_store::{read_sealed, Seal, MODEL_FILE, SEAL_FILE};

    let document = fs::read(graph.join(MODEL_FILE)).unwrap();
    let integrity = fs::read(graph.join(SEAL_FILE)).unwrap();
    assert_eq!(fs::read(output.join(MODEL_FILE)).unwrap(), document);
    assert_eq!(fs::read(output.join(SEAL_FILE)).unwrap(), integrity);
    let seal = Seal::from_json(&integrity).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&integrity).unwrap()["evidence_level"],
        "diagnostic_only"
    );
    let store = read_sealed(&output.join(MODEL_FILE), &seal).unwrap();
    let fabric = store.flat_view().unwrap().fabric;
    serde_json::to_value(fabric).unwrap()
}

/// RT-ARCH-387, power half: the site-to-die reference design's power cords appear in `computwin view`
/// (the cable inventory the view serves: the utility cord, the two UPS-to-PDU cords and the three
/// cords of each of the two racks, copper, with the length of the cord they are), and the power
/// network the view writes holds the vendor parts of the chain (feed, UPS, PDU, PSUs) with their
/// sourced limits. The PDU, UPS and PSU are power parts, not devices: they are not in the device list.
#[test]
fn power_cords_and_parts_appear_in_the_view_of_the_reference_design() {
    let dir = tempfile::tempdir().unwrap();
    // The design is built from a copy of its whole directory (it reads a vendor pin table).
    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let source = dir.path().join("site-to-die");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/site-to-die"),
        &source,
    );
    let graph = dir.path().join("site-to-die.graph");
    succeeded(
        cli()
            .arg("build")
            .arg(source.join("design.json"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap(),
    );
    let (anchored_seal, saved_model) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(&source.join("design.json"), &anchored_seal);
    let expected = saved_model.fabric().unwrap();
    fs::remove_dir_all(&source).unwrap();
    let output = dir.path().join("power-view");
    let session = dir.path().join("power-session.json");
    let log = dir.path().join("power-view.log");
    let mut child = view(&graph, &output, &session, &log);
    let deadline = Instant::now() + Duration::from_secs(60);
    while !session.exists() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "{}",
            fs::read_to_string(&log).unwrap()
        );
        assert!(
            Instant::now() < deadline,
            "{}",
            fs::read_to_string(&log).unwrap()
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    let session: Value = serde_json::from_slice(&fs::read(&session).unwrap()).unwrap();
    let address = session["api_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap();
    let inventory = listing(address, "/api/fabric/cables");
    let length_of = |id: &str| -> f64 {
        let cable = inventory["cables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("the view does not serve the power cord {id}"));
        assert_eq!(cable["medium"], "copper", "{id}");
        cable["length_m"].as_f64().unwrap()
    };
    // The cords by formula: the utility cord, a UPS-to-PDU cord per rack, and per rack a cord to
    // each of two nodes and one to the switch.
    assert_eq!(length_of("SITE/utility"), 2.0);
    for rack in 0..2 {
        assert_eq!(
            length_of(&format!("SITE/hall/feeds[{rack}]/ups_to_pdu")),
            3.0
        );
        assert_eq!(
            length_of(&format!("SITE/hall/row/racks[{rack}]/rack/tor_cord")),
            2.0
        );
        for node in 0..2 {
            assert_eq!(
                length_of(&format!(
                    "SITE/hall/row/racks[{rack}]/rack/nodes[{node}]/node_cord"
                )),
                2.0
            );
        }
    }
    let copied_fabric = copied_term_fabric(&graph, &output);
    assert_eq!(copied_fabric, serde_json::to_value(expected).unwrap());
    let power = &copied_fabric["power_network"];
    let limit = |part: &str, terminal: &str| -> u64 {
        power[part]["terminals"][terminal]["modes"][0]["current_limit_ma"]
            .as_u64()
            .unwrap_or_else(|| panic!("{part}/{terminal} has no current limit"))
    };
    assert_eq!(limit("SITE/feed", "out"), 16_000);
    assert_eq!(limit("SITE/ups", "feed"), 16_000);
    assert_eq!(limit("SITE/ups", "out0"), 16_000);
    assert_eq!(limit("SITE/hall/row/racks[0]/rack/pdu", "feed"), 16_000);
    assert_eq!(limit("SITE/hall/row/racks[0]/rack/pdu", "out0"), 10_000);
    assert_eq!(
        limit("SITE/hall/row/racks[1]/rack/nodes[1]/node/psu", "ac"),
        10_500
    );
    assert_eq!(
        power["SITE/hall/row/racks[0]/rack/nodes[0]/node_cord"]["current_rating_ma"],
        10_000
    );
    // Every end of every power cord resolves: its connector binds a terminal that the power
    // network the view writes holds (a UPS, PDU or feed terminal as well as a node's inlet), and
    // the viewer's own code (`crates/fabric-viewer-core/src/packed.rs`, the terminal owners of
    // `internal_topology`) either gives the end a device or, for a part that is no device (a UPS, a
    // PDU, the feed), lists the cable as unplaced: the viewer gets a named cable, never an end it
    // cannot name.
    let packed = packed_inventory(address);
    let power_cords: Vec<&Value> = inventory["cables"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| {
            let id = c["id"].as_str().unwrap();
            id == "SITE/utility" || id.contains("ups_to_pdu") || id.ends_with("_cord")
        })
        .collect();
    assert_eq!(power_cords.len(), 9);
    for cord in power_cords {
        let id = cord["id"].as_str().unwrap();
        let expected_length = cord["length_m"]
            .as_f64()
            .map(|m| (m * 1.0e9).round() as u64);
        assert_eq!(packed.cables.get(id), Some(&expected_length), "{id}");
        assert!(
            packed
                .connectors
                .contains(cord["connector_a"].as_str().unwrap()),
            "{id}"
        );
        assert!(
            packed
                .connectors
                .contains(cord["connector_b"].as_str().unwrap()),
            "{id}"
        );
        for end in ["connector_a", "connector_b"] {
            let connector = inventory["connectors"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == cord[end])
                .unwrap_or_else(|| panic!("{id} {end} is not a served connector"));
            let port = connector["bind_port"].as_str().unwrap();
            let (part, terminal) = port.rsplit_once('/').unwrap();
            assert!(
                power[part]["terminals"][terminal].is_object(),
                "{id} {end} binds {port}, which the power network does not hold"
            );
        }
    }
    let devices = listing(address, "/api/fabric/base");
    assert!(
        devices["devices"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| !d["path"].as_str().unwrap().ends_with("/pdu")),
        "a PDU is a power part, not a device"
    );

    drop(child);
    let scratch = dir.path().join("corrupt-term-graph");
    fs::create_dir(&scratch).unwrap();
    fs::write(graph.join("meta.json"), b"{}").unwrap();
    assert_view_rejected(
        &graph,
        &scratch,
        "corrupt sealed term GraphIR",
        fabric_engine::model_store::MODEL_FILE,
    );
}

#[test]
fn view_verifies_checked_authority_and_allows_standalone_pair_without_authority_marker() {
    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let dst = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &dst);
            } else {
                fs::copy(entry.path(), dst).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let design = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/minimal-leaf-spine/design.v");
    let checked = dir.path().join("checked.graph");
    succeeded(
        cli()
            .args(["build", "--require-checked"])
            .arg(&design)
            .arg("-o")
            .arg(&checked)
            .output()
            .unwrap(),
    );

    let ok_out = dir.path().join("ok-out");
    let ok_session = dir.path().join("ok-session.json");
    let ok_log = dir.path().join("ok.log");
    let mut child = view(&checked, &ok_out, &ok_session, &ok_log);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ok_session.exists() {
        if let Some(status) = child.0.try_wait().unwrap() {
            panic!(
                "checked view exited {status}: {}",
                fs::read_to_string(&ok_log).unwrap()
            );
        }
        assert!(Instant::now() < deadline, "timed out waiting for view");
        std::thread::sleep(Duration::from_millis(25));
    }
    drop(child);
    let log_text = fs::read_to_string(&ok_log).unwrap();
    assert!(
        log_text.contains("Sealed term model admitted with checked evidence"),
        "expected checked admission log, got:\n{log_text}"
    );

    let tampered_cert = dir.path().join("tampered-cert.graph");
    copy_dir(&checked, &tampered_cert);
    fs::remove_file(tampered_cert.join("trust/native-design.json")).unwrap();
    let tampered_scratch = dir.path().join("tampered-cert-scratch");
    fs::create_dir_all(&tampered_scratch).unwrap();
    assert_view_rejected(
        &tampered_cert,
        &tampered_scratch,
        "checked build missing native certificate",
        fabric_engine::model_store::MODEL_FILE,
    );

    let standalone = dir.path().join("standalone");
    fs::create_dir_all(standalone.join("trust")).unwrap();
    fs::copy(
        checked.join("model.sqlite"),
        standalone.join("model.sqlite"),
    )
    .unwrap();
    fs::copy(
        checked.join("trust/model.sqlite.json"),
        standalone.join("trust/model.sqlite.json"),
    )
    .unwrap();
    let st_out = dir.path().join("st-out");
    let st_session = dir.path().join("st-session.json");
    let st_log = dir.path().join("st.log");
    let mut st_child = view(
        &standalone.join("model.sqlite"),
        &st_out,
        &st_session,
        &st_log,
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while !st_session.exists() {
        if let Some(status) = st_child.0.try_wait().unwrap() {
            panic!(
                "standalone view exited {status}: {}",
                fs::read_to_string(&st_log).unwrap()
            );
        }
        assert!(Instant::now() < deadline, "timed out waiting for view");
        std::thread::sleep(Duration::from_millis(25));
    }
    drop(st_child);

    let incomplete = dir.path().join("incomplete.graph");
    copy_dir(&checked, &incomplete);
    fs::remove_file(incomplete.join("model.sqlite")).unwrap();
    let inc_scratch = dir.path().join("incomplete-scratch");
    let inc_log = inc_scratch.join("viewer.log");
    fs::create_dir_all(&inc_scratch).unwrap();
    assert_view_rejected(
        &incomplete,
        &inc_scratch,
        "incomplete build missing model.sqlite",
        fabric_engine::model_store::MODEL_FILE,
    );
    let inc_text = fs::read_to_string(&inc_log).unwrap();
    assert!(
        inc_text.contains("has no sealed term model (model.sqlite)"),
        "expected missing model.sqlite error, got:\n{inc_text}"
    );
}
