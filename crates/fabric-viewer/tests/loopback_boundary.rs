//! RT-ARCH-042: the served viewer API stays on an exact IPv4 loopback
//! authority and grants no cross-origin browser access.
//!
//! These tests drive the real `serve()` composition over TCP. Each negative
//! case fails if permissive CORS is restored or the exact Host/Origin boundary
//! is removed.

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
}

impl Reply {
    fn has_header_prefix(&self, prefix: &str) -> bool {
        self.headers
            .iter()
            .any(|(name, _)| name.starts_with(prefix))
    }
}

struct RunningViewer {
    address: SocketAddr,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
    _directory: tempfile::TempDir,
}

impl Drop for RunningViewer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start_viewer() -> RunningViewer {
    let directory = tempfile::tempdir().expect("temporary directory");
    let fixture_dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/panels");
    let staged = tempfile::tempdir().expect("staged fixture");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(fixture_dir.join(file), staged.path().join(file)).unwrap();
    }
    let manifest = std::fs::read_to_string(staged.path().join("design.json"))
        .unwrap()
        .replace(
            "\"constraints\": []",
            "\"constraints\": [\"constraints.tcl\"]",
        );
    std::fs::write(staged.path().join("design.json"), manifest).unwrap();
    std::fs::write(
        staged.path().join("constraints.tcl"),
        "for {set i 0} {$i < 3} {incr i} {\n  set_property RT_REACHABILITY_TERMINALS [concat [get_pins \"rack/pairs\\[$i\\]/left/uplink\"] [get_pins \"rack/pairs\\[$i\\]/right/uplink\"]] [create_network_domain \"pair_$i\"]\n}\n",
    )
    .unwrap();
    let fixture = staged.path().join("design.v");
    let archive = tempfile::tempdir().expect("archive directory");
    fabric_engine::model_store::physical::build_archive(
        &fixture,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .expect("compile native viewer fixture");
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let session = directory.path().join("session.json");
    let task = tokio::spawn(fabric_viewer::server::serve(
        fabric_viewer::server::ViewerServerConfig {
            expanded_fabric: Some(fabric),
            session_file: Some(session.clone()),
            ..Default::default()
        },
    ));
    let address = wait_for_session(&session, &task).await;
    RunningViewer {
        address,
        task,
        _directory: directory,
    }
}

async fn wait_for_session(
    session: &Path,
    task: &tokio::task::JoinHandle<anyhow::Result<()>>,
) -> SocketAddr {
    for _ in 0..500 {
        assert!(!task.is_finished(), "viewer server exited before readiness");
        if let Ok(bytes) = std::fs::read(session) {
            let value: serde_json::Value =
                serde_json::from_slice(&bytes).expect("atomic session JSON");
            let url = value["api_url"].as_str().expect("api_url").to_owned();
            let authority = url
                .strip_prefix("http://")
                .unwrap_or_else(|| panic!("session URL must be plain loopback HTTP: {url}"));
            return authority.parse().expect("session reports an exact socket");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("viewer server did not publish its session handoff");
}

async fn raw_request(address: SocketAddr, request: String) -> Reply {
    let mut stream = tokio::net::TcpStream::connect(address)
        .await
        .expect("connect to viewer");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("send request");
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut bytes))
        .await
        .expect("response must complete")
        .expect("read response");
    let text = String::from_utf8_lossy(&bytes);
    let head = text.split("\r\n\r\n").next().unwrap_or_default();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status = status_line
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("invalid status line: {status_line:?}"));
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    Reply { status, headers }
}

async fn request(
    address: SocketAddr,
    method: &str,
    path: &str,
    host: Option<&str>,
    extra: &[(&str, &str)],
) -> Reply {
    let mut request = format!("{method} {path} HTTP/1.1\r\n");
    if let Some(host) = host {
        request.push_str(&format!("Host: {host}\r\n"));
    }
    for (name, value) in extra {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("Connection: close\r\n\r\n");
    raw_request(address, request).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn served_viewer_binds_exact_ipv4_loopback_and_admits_its_own_authority() {
    let viewer = start_viewer().await;
    let address = viewer.address;
    assert_eq!(address.ip(), std::net::Ipv4Addr::LOCALHOST, "{address}");
    assert_ne!(address.port(), 0);
    let own = format!("127.0.0.1:{}", address.port());
    let localhost = format!("localhost:{}", address.port());
    let own_origin = format!("http://{own}");

    for host in [own.as_str(), localhost.as_str()] {
        let reply = request(address, "GET", "/api/mode", Some(host), &[]).await;
        assert_eq!(reply.status, 200, "exact loopback authority {host}");
        assert!(!reply.has_header_prefix("access-control-"));
    }

    // Same-origin access needs no CORS grant. A permissive CORS layer would
    // add `access-control-allow-origin` here.
    let reply = request(
        address,
        "GET",
        "/api/mode",
        Some(&own),
        &[("Origin", &own_origin)],
    )
    .await;
    assert_eq!(reply.status, 200);
    assert!(
        !reply.has_header_prefix("access-control-"),
        "same-origin response must not carry CORS grants: {:?}",
        reply.headers
    );

    // The viewer listens on IPv4 loopback only; IPv6 loopback is not bound.
    let ipv6: SocketAddr = format!("[::1]:{}", address.port()).parse().unwrap();
    assert!(
        tokio::net::TcpStream::connect(ipv6).await.is_err(),
        "IPv6 loopback must not reach the IPv4-only viewer listener"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn served_viewer_rejects_untrusted_origins_and_grants_no_cors() {
    let viewer = start_viewer().await;
    let address = viewer.address;
    let own = format!("127.0.0.1:{}", address.port());
    let other_port_origin = format!("http://127.0.0.1:{}", address.port() ^ 1);

    for origin in [
        "http://evil.example",
        "null",
        "http://localhost.evil.example",
        "https://127.0.0.1",
        other_port_origin.as_str(),
    ] {
        let reply = request(
            address,
            "GET",
            "/api/mode",
            Some(&own),
            &[("Origin", origin)],
        )
        .await;
        assert_eq!(reply.status, 403, "untrusted origin {origin}");
        assert!(
            !reply.has_header_prefix("access-control-"),
            "untrusted origin {origin} must receive no CORS grant: {:?}",
            reply.headers
        );

        let preflight = request(
            address,
            "OPTIONS",
            "/api/simulate/cable-cut",
            Some(&own),
            &[
                ("Origin", origin),
                ("Access-Control-Request-Method", "POST"),
                ("Access-Control-Request-Headers", "content-type"),
            ],
        )
        .await;
        assert_eq!(preflight.status, 403, "preflight from {origin}");
        assert!(
            !preflight.has_header_prefix("access-control-"),
            "preflight from {origin} must receive no CORS grant: {:?}",
            preflight.headers
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn served_viewer_rejects_rebinding_and_ambiguous_host_authorities() {
    let viewer = start_viewer().await;
    let address = viewer.address;
    let port = address.port();
    let wrong_port = format!("127.0.0.1:{}", port ^ 1);
    let rebinding = format!("evil.example:{port}");
    let suffix = format!("localhost.evil.example:{port}");
    let bare = "127.0.0.1".to_string();
    let wildcard = format!("0.0.0.0:{port}");
    let ipv6 = format!("[::1]:{port}");
    let userinfo = format!("user@127.0.0.1:{port}");

    for host in [
        rebinding.as_str(),
        suffix.as_str(),
        wrong_port.as_str(),
        bare.as_str(),
        wildcard.as_str(),
        ipv6.as_str(),
        userinfo.as_str(),
    ] {
        let reply = request(address, "GET", "/api/mode", Some(host), &[]).await;
        assert_eq!(reply.status, 421, "untrusted Host authority {host}");
        assert!(!reply.has_header_prefix("access-control-"));
    }

    // HTTP/1.0 permits omitting Host; the boundary must not treat absence as
    // trust.
    let reply = raw_request(
        address,
        "GET /api/mode HTTP/1.0\r\nConnection: close\r\n\r\n".to_string(),
    )
    .await;
    assert_eq!(reply.status, 421, "missing Host authority");

    // Two Host headers are ambiguous even when one is exact.
    let reply = raw_request(
        address,
        format!(
            "GET /api/mode HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nHost: {rebinding}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert!(
        reply.status == 421 || reply.status == 400,
        "duplicate Host authority must be rejected, got {}",
        reply.status
    );
}

#[tokio::test]
async fn desktop_spawn_failure_names_current_product() {
    let directory = tempfile::tempdir().unwrap();
    let error = fabric_viewer::server::serve(fabric_viewer::server::ViewerServerConfig {
        expanded_fabric: Some(fabric_model::FabricDef::new("empty")),
        desktop: Some(fabric_viewer::desktop::DesktopLaunch {
            executable: directory.path().join("missing-viewer"),
            project: None,
        }),
        ..Default::default()
    })
    .await
    .expect_err("missing desktop executable must fail");
    let message = format!("{error:#}");
    assert!(
        message.contains("Failed to launch CompuTwin desktop viewer"),
        "{message}"
    );
}

#[tokio::test]
async fn metrics_use_computwin_names_on_loopback() {
    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.json");
    let task = tokio::spawn(fabric_viewer::server::serve(
        fabric_viewer::server::ViewerServerConfig {
            expanded_fabric: Some(fabric_model::FabricDef::new("empty")),
            session_file: Some(session.clone()),
            ..Default::default()
        },
    ));
    let address = wait_for_session(&session, &task).await;
    let fabric_request =
        format!("GET /api/fabric HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    assert_eq!(raw_request(address, fabric_request).await.status, 200);
    let request = format!("GET /metrics HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    task.abort();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(
        text.contains("# HELP computwin_build_info CompuTwin build metadata."),
        "{text}"
    );
    assert!(text.contains("computwin_build_info{version=\""), "{text}");
    assert!(
        text.contains(
            "computwin_http_requests_total{method=\"get\",route=\"/api/fabric\",status=\"200\"} 1"
        ),
        "{text}"
    );
    assert!(text.contains("computwin_http_request_duration_seconds_count{method=\"get\",route=\"/api/fabric\",status=\"200\"} 1"), "{text}");
    assert!(
        text.contains("computwin_http_requests_in_flight{method=\"get\",route=\"/metrics\"} 1"),
        "{text}"
    );
    assert!(!text.contains("racktwin_"), "{text}");
    assert!(!text.contains("RackTwin"), "{text}");
}
