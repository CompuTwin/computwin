//! Rack-to-chip physical snapshot consumed by clients without HDL: structural path
//! tracing and authored per-GPU identity/capacity projection.
use crate::support;
use fabric_dev_context::target_session::TargetSession;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const GIB: u64 = 1024 * 1024 * 1024;

fn root() -> PathBuf {
    support::workspace()
}

/// Build into a sealed `model.sqlite` archive and open only through the client target session.
fn project(design: &Path) -> (tempfile::TempDir, TargetSession) {
    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_project(design, dir.path());
    let session = support::open_target(&source);
    let deps = support::session_query(&session, "dependencies", json!({})).unwrap();
    assert_eq!(
        deps["items"].as_array().unwrap().len(),
        2,
        "only the sealed model and its integrity companion"
    );
    (dir, session)
}

/// Aggregate an endpoint to the entity that clients navigate: internal ports
/// collapse to their component, fabric ports stay exact.
fn node(endpoint: &Value) -> Value {
    match endpoint["kind"].as_str().unwrap() {
        "internal_port" | "internal_component" => json!({
            "kind":"internal_component",
            "owner_path":endpoint["owner_path"],
            "component_id":endpoint["component_id"]}),
        "fabric_port" => json!({
            "kind":"fabric_port",
            "device_path":endpoint["device_path"],
            "bank":endpoint["bank"],
            "path":endpoint["path"]}),
        other => panic!("unexpected endpoint kind {other}"),
    }
}

fn endpoints(facts: &Value) -> Vec<Value> {
    match facts["kind"].as_str().unwrap() {
        "internal_link" | "fabric_link" => vec![node(&facts["from"]), node(&facts["to"])],
        "fabric_binding" => vec![node(&facts["internal"]), node(&facts["fabric_port"])],
        _ => vec![],
    }
}

fn label(node: &Value) -> String {
    match node["kind"].as_str().unwrap() {
        "internal_component" => format!(
            "{}::{}",
            node["owner_path"].as_str().unwrap(),
            node["component_id"].as_str().unwrap()
        ),
        _ => format!("port::{}", node["path"].as_str().unwrap()),
    }
}

#[test]
fn rack_relations_trace_memory_cpu_pcie_nic_and_fabric_path_structurally() {
    let (_dir, session) = project(&root().join("examples/designs/rack-to-chip/design.v"));
    let host = "rack/servers[0]/host";
    let s = "hardware/sockets[0]/socket";
    let component =
        |id: String| json!({"kind":"internal_component","owner_path":host,"component_id":id});
    let port = |device: &str, path: &str| json!({"kind":"fabric_port","device_path":device,"bank":"ports","path":path});
    let hops = vec![
        component(format!("{s}/dimms[0]/dimm")),
        component(format!("{s}/dimms[0]/channel")),
        component(format!("{s}/cpu/die")),
        component(format!("{s}/upstream")),
        component(format!("{s}/pcie_switch")),
        component(format!("{s}/nic_link")),
        component(format!("{s}/nic")),
        port(host, &format!("{host}/nic0")),
        port("rack/tor_a_switch", "rack/tor_a_switch/p0"),
        json!({"kind":"internal_component","owner_path":"rack/tor_a_switch","component_id":"asic"}),
    ];
    let mut kinds = Vec::new();
    for pair in hops.windows(2) {
        let target = label(&pair[1]);
        let incident = support::session_connections(&session, pair[0].clone(), "both").unwrap();
        let relation = incident
            .iter()
            .find(|r| endpoints(r).iter().any(|e| label(e) == target))
            .unwrap_or_else(|| panic!("no relation from {} to {target}", label(&pair[0])));
        kinds.push(relation["kind"].as_str().unwrap().to_string());
    }
    assert_eq!(
        kinds,
        [
            "internal_link",
            "internal_link",
            "internal_link",
            "internal_link",
            "internal_link",
            "internal_link",
            "fabric_binding",
            "fabric_link",
            "fabric_binding",
        ]
    );
    // Negative control: the socket-1 NIC is not adjacent to the socket-0 switch,
    // and the socket-0 NIC is not bound to ToR B.
    let wrong = label(&component("hardware/sockets[1]/socket/nic".into()));
    assert!(
        !support::session_connections(&session, component(format!("{s}/nic_link")), "both")
            .unwrap()
            .iter()
            .any(|r| endpoints(r).iter().any(|e| label(e) == wrong))
    );
    let tor_b = label(&port("rack/tor_b_switch", "rack/tor_b_switch/p0"));
    assert!(
        !support::session_connections(&session, port(host, &format!("{host}/nic0")), "both")
            .unwrap()
            .iter()
            .any(|r| endpoints(r).iter().any(|e| label(e) == tor_b))
    );
}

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

/// Test-local illustrative variant with explicit per-GPU capacity and
/// configured execution ordinal; the shipped baseline stays unknown.
fn gpu_identity_design(bytes: [u64; 2], ordinals: [u64; 2]) -> tempfile::TempDir {
    let root = root();
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&root.join("examples/designs/rack-to-chip"), dir.path());
    copy_tree(&root.join("libraries"), &dir.path().join("libraries"));
    copy_tree(
        &root.join("specifications"),
        &dir.path().join("specifications"),
    );
    let p = dir.path().join("design.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    v["library_dirs"] = json!(["libraries/devices", "libraries/topologies"]);
    v["specifications"] = json!(["specifications/illustrative.json"]);
    fs::write(p, serde_json::to_vec(&v).unwrap()).unwrap();
    let p = dir.path().join("specifications/illustrative.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    let gpu = v["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == "illustrative.gpu.v1")
        .unwrap();
    gpu["id"] = json!("illustrative.gpu.identity-variant.v1");
    gpu["facts"]["capacity"]["value"] = json!({"parameter":"CAPACITY_BYTES"});
    gpu["facts"]["cuda_ordinal"] = json!({"value":{"parameter":"ORDINAL"},"unit":"ordinal"});
    fs::write(p, serde_json::to_vec(&v).unwrap()).unwrap();
    let p = dir.path().join("libraries/devices/rack_components.v");
    let hdl = fs::read_to_string(&p)
        .unwrap()
        .replace(
            "rt_spec=\"illustrative.gpu.v1\" *) module rt_gpu(inout",
            "rt_spec=\"illustrative.gpu.identity-variant.v1\" *) module rt_gpu #(parameter CAPACITY_BYTES=64'd1, ORDINAL=0)(inout",
        )
        .replace(
            "module rt_socket #(parameter GPU_COUNT=0)",
            "module rt_socket #(parameter GPU_COUNT=0, GPU_BYTES=64'd1, GPU_ORDINAL=0)",
        )
        .replace(
            "rt_gpu gpu(",
            "rt_gpu #(.CAPACITY_BYTES(GPU_BYTES),.ORDINAL(GPU_ORDINAL)) gpu(",
        )
        .replace(
            "rt_socket #(.GPU_COUNT(GPU_COUNT/2))",
            &format!(
                "rt_socket #(.GPU_COUNT(GPU_COUNT/2),.GPU_BYTES(s==0 ? 64'd{} : 64'd{}),.GPU_ORDINAL(s==0 ? {} : {}))",
                bytes[0], bytes[1], ordinals[0], ordinals[1]
            ),
        );
    assert!(hdl.contains("GPU_ORDINAL(s==0"));
    fs::write(p, hdl).unwrap();
    dir
}

fn gpu_properties(session: &TargetSession) -> BTreeMap<(String, String), Value> {
    let mut found = BTreeMap::new();
    for server in 0..8 {
        let owner = format!("rack/servers[{server}]/host");
        let device = support::session_inspect(session, json!({"kind":"device","path":owner}));
        assert_eq!(
            device["properties"]["configured_gpu_count"]["value"],
            if server < 4 { 0 } else { 2 }
        );
        assert!(device["properties"]
            .get("configured_cuda_ordinal")
            .is_none());
        for socket in 0..2 {
            let id = format!("hardware/sockets[{socket}]/socket/with_gpu/gpu");
            let subject = json!({"kind":"internal_component","owner_path":owner,"component_id":id});
            if server < 4 {
                assert!(
                    support::session_query(session, "inspect", json!({"entity": subject})).is_err(),
                    "CPU-only {owner} has a GPU"
                );
                continue;
            }
            let detail = support::session_inspect(session, subject);
            assert_eq!(
                detail["properties"]["component_kind"]["value"],
                "gpu_package"
            );
            found.insert((owner.clone(), id), detail["properties"].clone());
        }
        let nic = support::session_inspect(
            session,
            json!({
                "kind":"internal_component","owner_path":owner,
                "component_id":"hardware/sockets[0]/socket/nic"
            }),
        );
        assert!(nic["properties"].get("configured_cuda_ordinal").is_none());
    }
    found
}

#[test]
fn authored_per_gpu_identity_and_capacity_project_with_evidence_and_unknowns() {
    let (_b, baseline) = project(&root().join("examples/designs/rack-to-chip/design.v"));
    let unknown = gpu_properties(&baseline);
    assert_eq!(unknown.len(), 8);
    for properties in unknown.values() {
        assert_eq!(properties["capacity_bytes"]["state"], "unknown");
        assert_eq!(properties["configured_cuda_ordinal"]["state"], "unknown");
        assert!(properties["configured_cuda_ordinal"].get("value").is_none());
    }
    for (bytes, ordinals) in [([40, 80], [0, 1]), ([40, 96], [1, 0])] {
        let design = gpu_identity_design(bytes.map(|b| b * GIB), ordinals);
        let (_d, session) = project(&design.path().join("design.v"));
        drop(design); // Clients read only the sealed model after source removal.
        let known = gpu_properties(&session);
        assert_eq!(known.len(), 8);
        for ((_, id), properties) in &known {
            let socket = usize::from(id.starts_with("hardware/sockets[1]"));
            let ordinal = &properties["configured_cuda_ordinal"];
            assert_eq!(ordinal["state"], "known");
            assert_eq!(ordinal["value"], ordinals[socket]);
            assert!(ordinal["evidence_index"].is_u64());
            let capacity = &properties["capacity_bytes"];
            assert_eq!(capacity["value"], (bytes[socket] * GIB).to_string());
            assert_eq!(capacity["unit"], "bytes");
        }
    }
}
