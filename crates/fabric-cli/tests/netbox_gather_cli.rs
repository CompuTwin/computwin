//! RT-ARCH-758: NetBox-gathered links match design paths.
//!
//! A NetBox that mirrors the built `minimal-leaf-spine` exactly must plan as 16
//! matched links when gathered through the explicit identity map
//! (`computwin.netbox-map/v1`). The NetBox REST API is a local stub serving the
//! payloads in `tests/fixtures/netbox/minimal-leaf-spine` (shaped after the
//! NetBox 4.x REST documentation; not recorded from a live instance).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/netbox/minimal-leaf-spine")
}

fn ok(output: Output) -> Output {
    assert!(
        output.status.success(),
        "command failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Serve `devices` and `cables` JSON bodies as the NetBox REST API on a random
/// local port until the test process ends. A request without the API token is
/// answered 403.
fn serve_netbox(devices: String, cables: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut authorized = false;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if line.to_lowercase().starts_with("authorization: token ") {
                    authorized = true;
                }
            }
            let path = request_line.split_whitespace().nth(1).unwrap_or("");
            let (status, body) = if !authorized {
                ("403 Forbidden", "{}".to_string())
            } else if path.starts_with("/api/dcim/devices/") {
                ("200 OK", devices.clone())
            } else if path.starts_with("/api/dcim/cables/") {
                ("200 OK", cables.clone())
            } else {
                ("404 Not Found", "{}".to_string())
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let mut sink = Vec::new();
            let _ = reader.read_to_end(&mut sink);
        }
    });
    url
}

fn netbox_mirror() -> String {
    serve_netbox(
        std::fs::read_to_string(fixtures().join("devices.json")).unwrap(),
        std::fs::read_to_string(fixtures().join("cables.json")).unwrap(),
    )
}

fn design(ws: &Path) {
    ok(computwin()
        .arg("design")
        .arg(root().join("examples/designs/minimal-leaf-spine/design.v"))
        .arg("-w")
        .arg(ws)
        .output()
        .unwrap());
}

fn gather_netbox(ws: &Path, url: &str, map: &Path) -> Output {
    computwin()
        .args([
            "gather",
            "--provider",
            "netbox",
            "--url",
            url,
            "--token",
            "x",
        ])
        .arg("--netbox-map")
        .arg(map)
        .arg("-w")
        .arg(ws)
        .output()
        .unwrap()
}

fn latest_snapshot(ws: &Path) -> PathBuf {
    let mut snapshots: Vec<_> = std::fs::read_dir(ws.join("observed"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("snapshot_")
        })
        .collect();
    snapshots.sort();
    snapshots.pop().expect("an observed snapshot")
}

fn observed_snapshots(ws: &Path) -> usize {
    std::fs::read_dir(ws.join("observed"))
        .map(|entries| {
            entries
                .filter(|entry| {
                    entry
                        .as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with("snapshot_")
                })
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn netbox_mirror_of_the_design_matches_sixteen_of_sixteen_links() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    design(&ws);
    let url = netbox_mirror();

    let gathered = ok(gather_netbox(&ws, &url, &fixtures().join("map.json")));
    let text = stdout(&gathered);
    assert!(text.contains("Gathered: 11 devices, 16 links"), "{text}");

    let plan = ok(computwin().args(["plan", "-w"]).arg(&ws).output().unwrap());
    let text = stdout(&plan);
    assert!(text.contains("Matched: 16"), "{text}");
    assert!(text.contains("Missing: 0"), "{text}");
    assert!(text.contains("Unexpected: 0"), "{text}");
    assert!(text.contains("Conflicts: 0"), "{text}");

    // Device class and tier come from the desired model, not from NetBox.
    let latest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(latest_snapshot(&ws)).unwrap()).unwrap();
    let devices = latest["payload"]["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 11);
    let tiers: std::collections::BTreeMap<&str, &str> = devices
        .iter()
        .map(|device| {
            (
                device["path"].as_str().unwrap(),
                device["tier"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(tiers["spine"], "spine");
    assert_eq!(tiers["leaf_a"], "leaf");
    assert_eq!(tiers["hosts[0]/server"], "compute");
    assert!(devices
        .iter()
        .all(|device| device["device_type"] != "Unknown"));
    // NetBox IDs stay as evidence on devices and links.
    let link = &latest["payload"]["links"][0];
    assert!(link["cable_id"]
        .as_str()
        .unwrap()
        .starts_with("netbox:dcim.cable:"));
    assert!(link["evidence"]["source"]
        .as_str()
        .unwrap()
        .contains("a=netbox:dcim.interface:"));
}

#[test]
fn gather_without_a_map_is_rejected_before_anything_is_saved() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    design(&ws);
    let url = netbox_mirror();
    let output = computwin()
        .args([
            "gather",
            "--provider",
            "netbox",
            "--url",
            &url,
            "--token",
            "x",
        ])
        .arg("-w")
        .arg(&ws)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("--netbox-map"),
        "{}",
        stderr(&output)
    );
    assert_eq!(observed_snapshots(&ws), 0);
}

#[test]
fn unmapped_netbox_objects_are_rejected_and_named() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    design(&ws);
    let url = netbox_mirror();
    let mut map: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixtures().join("map.json")).unwrap()).unwrap();
    map["devices"].as_array_mut().unwrap().remove(0);
    map["ports"].as_array_mut().unwrap().remove(0);
    let map_path = tmp.path().join("map.json");
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();

    let output = gather_netbox(&ws, &url, &map_path);
    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("is not in the map"), "{text}");
    assert!(text.contains("netbox:dcim.cable:"), "{text}");
    assert_eq!(
        observed_snapshots(&ws),
        0,
        "a rejected gather saves nothing"
    );
}

#[test]
fn a_map_for_a_path_the_design_lacks_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    design(&ws);
    let url = netbox_mirror();
    let mut map: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixtures().join("map.json")).unwrap()).unwrap();
    map["devices"][0]["design_path"] = "no/such/device".into();
    let map_path = tmp.path().join("map.json");
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();

    let output = gather_netbox(&ws, &url, &map_path);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("no/such/device"),
        "{}",
        stderr(&output)
    );
    assert_eq!(observed_snapshots(&ws), 0);
}

#[test]
fn a_map_proposal_is_not_a_map() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    design(&ws);
    let url = netbox_mirror();
    let proposal = tmp.path().join("proposal.json");
    std::fs::write(
        &proposal,
        br#"{"format":"computwin.netbox-map-proposal/v1","map":{},"suggestions":[],"unresolved":[]}"#,
    )
    .unwrap();
    let output = gather_netbox(&ws, &url, &proposal);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("computwin.netbox-map-proposal/v1"),
        "{}",
        stderr(&output)
    );
    assert_eq!(observed_snapshots(&ws), 0);
}

fn propose(ws: &Path, url: &str, out: &Path) -> Output {
    computwin()
        .args([
            "gather",
            "--provider",
            "netbox",
            "--url",
            url,
            "--token",
            "x",
        ])
        .arg("--propose-map")
        .arg(out)
        .arg("-w")
        .arg(ws)
        .output()
        .unwrap()
}

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn proposal_map_holds_every_exact_match_and_gathers_sixteen_of_sixteen() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    design(&ws);
    let url = netbox_mirror();
    let out = tmp.path().join("proposal.json");

    let output = ok(propose(&ws, &url, &out));
    assert!(
        stdout(&output).contains("Nothing was gathered"),
        "{}",
        stdout(&output)
    );
    assert_eq!(observed_snapshots(&ws), 0, "a proposal gathers nothing");

    let proposal = read_json(&out);
    assert_eq!(proposal["format"], "computwin.netbox-map-proposal/v1");
    let fixture = read_json(&fixtures().join("map.json"));
    assert_eq!(proposal["map"]["devices"], fixture["devices"]);
    assert_eq!(proposal["map"]["ports"], fixture["ports"]);
    assert_eq!(proposal["suggestions"].as_array().unwrap().len(), 0);
    // The cable type needs an authored connector and medium: it is listed, not guessed.
    let unresolved = proposal["unresolved"].as_array().unwrap();
    assert_eq!(unresolved.len(), 1, "{unresolved:?}");
    assert_eq!(unresolved[0]["kind"], "cable_type");
    assert_eq!(unresolved[0]["netbox_name"], "mmf-om4");

    // A person reviews the proposal, adds the cable type and saves the map.
    let mut map = proposal["map"].clone();
    map["cable_types"] = fixture["cable_types"].clone();
    let map_path = tmp.path().join("map.json");
    std::fs::write(&map_path, serde_json::to_vec_pretty(&map).unwrap()).unwrap();
    ok(gather_netbox(&ws, &url, &map_path));
    let plan = ok(computwin().args(["plan", "-w"]).arg(&ws).output().unwrap());
    assert!(stdout(&plan).contains("Matched: 16"), "{}", stdout(&plan));
    assert!(stdout(&plan).contains("Missing: 0"), "{}", stdout(&plan));
    assert!(stdout(&plan).contains("Unexpected: 0"), "{}", stdout(&plan));
}

#[test]
fn a_renamed_device_is_only_a_suggestion_and_gather_rejects_the_proposal_file() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    design(&ws);
    let rename = |name: &str| {
        std::fs::read_to_string(fixtures().join(name))
            .unwrap()
            .replace("\"leaf_a\"", "\"Leaf-A\"")
    };
    let url = serve_netbox(rename("devices.json"), rename("cables.json"));
    let out = tmp.path().join("proposal.json");
    ok(propose(&ws, &url, &out));

    let proposal = read_json(&out);
    let mapped: Vec<&str> = proposal["map"]["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|device| device["design_path"].as_str().unwrap())
        .collect();
    assert!(!mapped.contains(&"leaf_a"), "{mapped:?}");
    assert_eq!(mapped.len(), 10);
    let suggestions = proposal["suggestions"].as_array().unwrap();
    let device = suggestions
        .iter()
        .find(|suggestion| suggestion["kind"] == "device")
        .expect("the renamed device is suggested");
    assert_eq!(device["netbox_name"], "Leaf-A");
    assert_eq!(device["match_kind"], "normalized");
    assert_eq!(device["candidates"][0]["design_path"], "leaf_a");
    // The class and tier are the design's.
    assert_eq!(device["candidates"][0]["tier"], "leaf");

    // Handing the proposal to gather is rejected by its format identity.
    let output = gather_netbox(&ws, &url, &out);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("computwin.netbox-map-proposal/v1"),
        "{}",
        stderr(&output)
    );
    assert_eq!(observed_snapshots(&ws), 0);

    // Saving the proposal's map as-is is rejected too: the renamed device's
    // cables name unmapped NetBox objects.
    let map_path = tmp.path().join("map.json");
    std::fs::write(&map_path, serde_json::to_vec(&proposal["map"]).unwrap()).unwrap();
    let output = gather_netbox(&ws, &url, &map_path);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("is not in the map"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn propose_map_never_overwrites_a_file() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    design(&ws);
    let url = netbox_mirror();
    let out = tmp.path().join("proposal.json");
    std::fs::write(&out, b"reviewed").unwrap();
    let output = propose(&ws, &url, &out);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("never overwrites"),
        "{}",
        stderr(&output)
    );
    assert_eq!(std::fs::read(&out).unwrap(), b"reviewed");
}
