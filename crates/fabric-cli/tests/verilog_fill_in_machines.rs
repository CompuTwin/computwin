//! Fill-in machines remain usable as saved models with no authoring runtime.
use super::native_persisted_view::listing;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::PathBuf,
    process::{Child, Command, Output},
    time::{Duration, Instant},
};
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn succeeded(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn response(address: &str, path: &str) -> String {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut body = String::new();
    stream.read_to_string(&mut body).unwrap();
    body
}

#[test]
fn fill_in_machine_cli_and_viewer_keep_unknown_facts_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, owners) in [
        ("cpu", vec!["Lab/FillIn/machine/host"]),
        (
            "gpu",
            vec![
                "Lab/FillIn/node0/accelerator",
                "Lab/FillIn/node1/accelerator",
            ],
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        let original = root.join(format!("examples/designs/fill-in-{name}-node"));
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        for key in ["sources", "specifications"] {
            for input in manifest[key].as_array_mut().unwrap() {
                let path = original
                    .join(input.as_str().unwrap())
                    .canonicalize()
                    .unwrap();
                let basename = path.file_name().unwrap();
                assert!(
                    !source.join(basename).exists(),
                    "fixture source flattening collision"
                );
                fs::copy(&path, source.join(basename)).unwrap();
                *input = json!(basename.to_str().unwrap());
            }
        }
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let validated: Value = serde_json::from_slice(&succeeded(
            cli()
                .arg("validate")
                .arg(source.join("design.v"))
                .args(["--format", "json"])
                .output()
                .unwrap(),
        ))
        .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
        let graph = dir.path().join("machine.graph");
        succeeded(
            cli()
                .arg("build")
                .arg(source.join("design.v"))
                .arg("-o")
                .arg(&graph)
                .output()
                .unwrap(),
        );
        use fabric_engine::model_store::{MODEL_FILE, SEAL_FILE};

        assert!(!graph.join("system-model.json").exists());
        let (fabric, expected) = crate::common::inspect_sealed_fixture(&graph);
        let (anchored_seal, _) = crate::common::verified_model(&graph);
        crate::common::assert_source_anchor_rebuilds(&source.join("design.v"), &anchored_seal);
        if name == "cpu" {
            assert_eq!(
                fabric["internal_topology"]["instances"]
                    .as_array()
                    .unwrap()
                    .len(),
                owners.len()
            );
        } else {
            assert!(fabric["internal_topology"].is_null());
        }
        assert!(fabric.get("validation_scope").is_none());
        assert_eq!(fabric["computes"].as_array().unwrap().len(), owners.len());
        assert!(!fabric["source_origins"].is_null());
        fs::remove_dir_all(source).unwrap();
        let inspected: Value = serde_json::from_slice(&succeeded(
            cli()
                .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                .arg("inspect")
                .arg(&graph)
                .output()
                .unwrap(),
        ))
        .unwrap();
        assert_eq!(inspected, expected);
        let validated: Value = serde_json::from_slice(&succeeded(
            cli()
                .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                .arg("validate")
                .arg(&graph)
                .args(["--format", "json"])
                .output()
                .unwrap(),
        ))
        .unwrap();
        assert_eq!(validated["passed"], true);
        let session = dir.path().join("session.json");
        let log_path = dir.path().join("view.log");
        let log = fs::File::create(&log_path).unwrap();
        let mut running = Running(
            cli()
                .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                .arg("view")
                .arg(&graph)
                .args(["--no-open", "--port", "0", "--session-file"])
                .arg(&session)
                .arg("--output-dir")
                .arg(dir.path().join("view"))
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(60);
        while !session.exists() {
            assert!(
                running.0.try_wait().unwrap().is_none(),
                "{}",
                fs::read_to_string(&log_path).unwrap()
            );
            assert!(
                Instant::now() < deadline,
                "viewer not ready: {}",
                fs::read_to_string(&log_path).unwrap()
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
        let body = response(address, "/api/system-model");
        assert!(body.starts_with("HTTP/1.0 404"), "{body}");
        let output = dir.path().join("view");
        for file in [MODEL_FILE, SEAL_FILE] {
            assert_eq!(
                fs::read(output.join(file)).unwrap(),
                fs::read(graph.join(file)).unwrap()
            );
        }
        let seal: Value =
            serde_json::from_slice(&fs::read(output.join(SEAL_FILE)).unwrap()).unwrap();
        assert_eq!(seal["evidence_level"], "diagnostic_only");
        let inventory = listing(address, "/api/fabric/base");
        assert!(inventory["racks"].as_array().unwrap().is_empty());
        let cables = listing(address, "/api/fabric/cables");
        assert!(cables["cables"].as_array().unwrap().is_empty());
        let devices = inventory["devices"].as_array().unwrap();
        assert_eq!(
            devices
                .iter()
                .map(|d| d["path"].as_str().expect("materialized device path"))
                .collect::<BTreeSet<_>>(),
            owners.iter().copied().collect()
        );
        for device in devices {
            assert!(
                device["height_u"].is_null()
                    && device["position"].is_null()
                    && device["rack_id"].is_null()
            );
        }
        assert_eq!(
            listing(address, "/api/layout")["unplaced_devices"]
                .as_array()
                .unwrap()
                .len(),
            owners.len()
        );
    }
}
