//! RT-ARCH-128 box 6d: one unauthored fact stays unknown through every client
//! of a native build: `inspect` (the persisted-model export), the packed viewer
//! inventory and layout, and analysis. It is never reported as zero or a
//! default, and a persisted model that writes a zero is refused by its seal.
//! The memdev capture half is asserted by
//! `fabric-dev-context/tests/verilog_system_model.rs::client_facts_match_the_independent_reference_model`
//! (the same facts appear there as `unknown` reference rows).
//!
//! Facts, from the authored contracts:
//! - `numa`: the host's height and placement are unknown (README).
//! - `rack-to-chip`: GPU package capacity is unknown, while computer height is
//!   an authored 2U (`specifications/README.md#illustrative-rack-v1`).
use super::native_persisted_view::listing;
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Child, Command, Output},
    time::{Duration, Instant},
};

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn inspect(graph: &Path) -> Result<Value, String> {
    let output = computwin()
        .arg("inspect")
        .arg(graph)
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .output()
        .unwrap();
    if output.status.success() {
        Ok(serde_json::from_slice(&output.stdout).unwrap())
    } else {
        Err(text(&output))
    }
}

fn analysis(graph: &Path) -> String {
    let output = computwin()
        .arg("analyze")
        .arg(graph)
        .arg("--reachability")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    text(&output)
}

/// Every object below `value` whose `kind` equals `kind`.
fn objects_of_kind<'a>(value: &'a Value, kind: &str, found: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if map.get("kind").and_then(Value::as_str) == Some(kind) {
                found.push(value);
            }
            map.values()
                .for_each(|child| objects_of_kind(child, kind, found));
        }
        Value::Array(items) => items
            .iter()
            .for_each(|child| objects_of_kind(child, kind, found)),
        _ => {}
    }
}

struct Viewer(Child);
impl Drop for Viewer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Start `racktwin view` on a built graph; `Err(log)` when it refuses it.
fn view(graph: &Path, dir: &Path) -> Result<(Viewer, String), String> {
    let session = dir.join("session.json");
    let log_path = dir.join("viewer.log");
    let log = fs::File::create(&log_path).unwrap();
    let mut child = Viewer(
        computwin()
            .arg("view")
            .arg(graph)
            .args(["--no-open", "--port", "0", "--session-file"])
            .arg(&session)
            .arg("--output-dir")
            .arg(dir.join("viewer"))
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    while !session.exists() {
        if child.0.try_wait().unwrap().is_some() {
            return Err(fs::read_to_string(&log_path).unwrap());
        }
        assert!(
            Instant::now() < deadline,
            "viewer not ready: {}",
            fs::read_to_string(&log_path).unwrap()
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    let session: Value = serde_json::from_slice(&fs::read(&session).unwrap()).unwrap();
    let address = session["api_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap()
        .to_owned();
    Ok((child, address))
}

#[test]
fn one_unknown_fact_is_unknown_in_every_client() {
    let dir = tempfile::tempdir().unwrap();

    // numa: unknown height and placement.
    let numa_fixture = dir.path().join("numa");
    fs::create_dir(&numa_fixture).unwrap();
    let numa = crate::common::build(&numa_fixture, "numa");
    let (fabric, summary) = crate::common::inspect_sealed_fixture(&numa);
    assert_eq!(summary["inventory"]["computes"], 1);
    let computes = fabric["computes"].as_array().unwrap();
    assert_eq!(computes.len(), 1);
    assert!(computes[0]["height_u"].is_null(), "{}", computes[0]);
    assert!(fabric["racks"].as_array().unwrap().is_empty());
    {
        let viewer_dir = dir.path().join("numa-view");
        fs::create_dir(&viewer_dir).unwrap();
        let (_viewer, address) = view(&numa, &viewer_dir).unwrap();
        let inventory = listing(&address, "/api/fabric/base");
        let devices = inventory["devices"].as_array().unwrap();
        assert_eq!(devices.len(), 1);
        assert!(devices[0]["height_u"].is_null(), "{}", devices[0]);
        assert!(inventory["racks"].as_array().unwrap().is_empty());
        let layout = listing(&address, "/api/layout");
        assert_eq!(layout["unplaced_devices"].as_array().unwrap().len(), 1);
        assert!(layout["devices"].as_array().unwrap().is_empty());
        assert!(layout["racks"].as_array().unwrap().is_empty());
    }
    let report = analysis(&numa);
    assert!(
        report.contains("Compute vertices analyzed: 1\n"),
        "{report}"
    );
    assert!(!report.contains("height"), "{report}");

    // A persisted zero in place of the unknown is not current output: the seal
    // refuses it in every client that admits the model.
    let path = numa.join(fabric_engine::model_store::MODEL_FILE);
    let original = fs::read(&path).unwrap();
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        let altered = db
            .execute(
                "UPDATE physical_fact SET value = json_set(value, '$.height_u', 0) \
             WHERE collection = 'computes' AND json_extract(value, '$.height_u') IS NULL",
                [],
            )
            .unwrap();
        assert_eq!(altered, 1);
    }
    let refused = inspect(&numa).expect_err("inspect accepted a forged zero height");
    assert!(
        refused.contains("system model integrity mismatch"),
        "{refused}"
    );
    let viewer_dir = dir.path().join("numa-forged-view");
    fs::create_dir(&viewer_dir).unwrap();
    let refused = match view(&numa, &viewer_dir) {
        Ok(_) => panic!("viewer accepted a forged zero height"),
        Err(error) => error,
    };
    assert!(
        refused.contains("system model integrity mismatch"),
        "{refused}"
    );
    fs::write(&path, &original).unwrap();
    assert!(inspect(&numa).is_ok(), "restored model must be admitted");

    // rack-to-chip: unknown GPU capacity next to an authored 2U height.
    let rack_fixture = dir.path().join("rack");
    fs::create_dir(&rack_fixture).unwrap();
    let rack = crate::common::build(&rack_fixture, "rack-to-chip");
    let (fabric, summary) = crate::common::inspect_sealed_fixture(&rack);
    let (_, stored) = crate::common::verified_model(&rack);
    let specification = &stored.bindings.specifications["illustrative.gpu.v1"];
    assert_eq!(specification["kind"], "gpu_package");
    assert!(
        specification["facts"]["capacity"]["value"]["unknown"].is_string(),
        "{specification}"
    );
    let description = computwin()
        .args(["target", "describe"])
        .arg(&rack)
        .arg("--json")
        .output()
        .unwrap();
    assert!(description.status.success(), "{}", text(&description));
    let description: Value = serde_json::from_slice(&description.stdout).unwrap();
    let group = description["hardware_groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["specification"]["id"] == "illustrative.gpu.v1")
        .expect("the sealed target names the authored GPU");
    assert_eq!(group["count"], 8);
    assert_eq!(group["specification"]["definition"], *specification);
    let reviewed = computwin()
        .args(["target", "inspect"])
        .arg(&rack)
        .arg("--entity")
        .arg(group["example"]["entity"].to_string())
        .arg("--json")
        .output()
        .unwrap();
    assert!(reviewed.status.success(), "{}", text(&reviewed));
    let reviewed: Value = serde_json::from_slice(&reviewed.stdout).unwrap();
    assert_eq!(
        reviewed["detail"]["properties"]["capacity_bytes"]["state"],
        "unknown"
    );
    assert!(reviewed["detail"]["properties"]["capacity_bytes"]
        .get("value")
        .is_none());
    assert_eq!(summary["inventory"]["computes"], 8);

    for compute in fabric["computes"].as_array().unwrap() {
        assert_eq!(compute["height_u"], 2, "{compute}");
    }
    let mut gpus = Vec::new();
    objects_of_kind(&fabric, "gpu_package", &mut gpus);
    assert_eq!(gpus.len(), 8, "four GPU computers x two sockets");
    for gpu in gpus {
        assert!(gpu["capacity_bytes"].is_null(), "{gpu}");
    }
    let report = analysis(&rack);
    assert!(
        report.contains("Compute vertices analyzed: 16\n"),
        "{report}"
    );
    assert!(!report.contains("capacity"), "{report}");
}
