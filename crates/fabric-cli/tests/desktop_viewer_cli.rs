use fabric_engine::model_store::{MODEL_FILE, SEAL_FILE};
use std::process::Command;

#[allow(dead_code)] // shared helpers: this file uses a subset
mod common;

#[test]
fn desktop_launch_options_are_discoverable() {
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["view", "--help"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let help = String::from_utf8(result.stdout).unwrap();
    assert!(
        help.contains("--no-open"),
        "native/backend-only lifecycle must be documented: {help}"
    );
    for input in ["built graph directory", "model.sqlite", "without HDL"] {
        assert!(
            help.contains(input),
            "saved native input must be documented: {help}"
        );
    }
    assert!(
        !help.contains("--legacy-browser"),
        "retired browser viewer must not be advertised: {help}"
    );
    assert!(
        help.contains("desktop"),
        "default native experience must be documented: {help}"
    );
}

#[test]
fn retired_browser_launch_is_rejected() {
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["view", "--legacy-browser"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("unexpected argument '--legacy-browser'"),
        "{error}"
    );
}

struct Running(std::process::Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn example() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/rack-to-chip/design.v")
}

#[test]
fn app_owned_backend_publishes_actual_port_and_serves_real_layout() {
    assert_backend_serves_real_layout(None);
}

#[test]
fn app_owned_backend_finds_stdlib_from_an_unrelated_workspace() {
    let unrelated = tempfile::tempdir().unwrap();
    std::fs::write(unrelated.path().join("Cargo.lock"), "version = 3\n").unwrap();
    assert_backend_serves_real_layout(Some(unrelated.path()));
}

/// Hang guard for backend readiness, which includes elaborating the design;
/// a loaded gate host can take well over a minute (RT-ARCH-385).
const READY_WATCHDOG: std::time::Duration = std::time::Duration::from_secs(300);

fn assert_backend_serves_real_layout(working_directory: Option<&std::path::Path>) {
    use std::io::{Read, Write};
    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.json");
    let output = directory.path().join("model");
    let log_path = directory.path().join("backend.log");
    let log = std::fs::File::create(&log_path).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    if let Some(path) = working_directory {
        command
            .current_dir(path)
            .env_remove("CARGO_MANIFEST_DIR")
            .env_remove("COMPUTWIN_LIB");
    }
    let mut child = Running(
        command
            .arg("view")
            .arg(example())
            .args(["--no-open", "--port", "0", "--session-file"])
            .arg(&session)
            .arg("--output-dir")
            .arg(&output)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    let deadline = std::time::Instant::now() + READY_WATCHDOG;
    while !session.exists() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "backend exited: {}",
            std::fs::read_to_string(&log_path).unwrap()
        );
        assert!(
            std::time::Instant::now() < deadline,
            "no ready session: {}",
            std::fs::read_to_string(&log_path).unwrap()
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&session).unwrap()).unwrap();
    assert_eq!(value["version"], 1);
    let address = value["api_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap();
    assert!(address.starts_with("127.0.0.1:"));
    assert!(!address.ends_with(":0"));
    let layout =
        |path: &str| serde_json::from_str::<serde_json::Value>(&get_text(address, path)).unwrap();
    let root_layout = layout("/api/layout");
    let racks: Vec<_> = root_layout["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|run| run["kind"] == "rack")
        .collect();
    assert_eq!(racks.len(), 1);
    assert_eq!(racks[0]["address"], "rack");
    assert_eq!(racks[0]["count"], 1);
    let rack = layout("/api/layout?scope=rack");
    assert_eq!(rack["records"]["racks"].as_array().unwrap().len(), 1);
    let mut placed = vec![];
    for run in rack["runs"].as_array().unwrap() {
        if !matches!(run["kind"].as_str(), Some("computer" | "switch")) {
            continue;
        }
        let first = run["first"].as_u64().unwrap();
        let count = run["count"].as_u64().unwrap();
        for index in first..first + count {
            let scope = run["address"]
                .as_str()
                .unwrap()
                .replacen("{}", &index.to_string(), 1);
            let encoded = scope.replace('[', "%5B").replace(']', "%5D");
            let page = layout(&format!("/api/layout?scope={encoded}"));
            assert_eq!(page["scope"], scope);
            assert_eq!(page["records"]["devices"].as_array().unwrap().len(), 1);
            placed.push(scope);
        }
    }
    placed.sort();
    placed.dedup();
    assert_eq!(placed.len(), 10);
    let (_, exported) = common::verified_model(&output);
    assert_eq!(exported.evidence_level, "diagnostic_only");

    // Retirement must not remove the catalog photo consumed by switch detail.
    for (path, status) in [
        ("/api/system-model", 404),
        ("/", 404),
        ("/index.html", 404),
        ("/design/example", 404),
        ("/assets/hardware/aria-switch-800g.webp", 200),
    ] {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.0\r\nHost: {address}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let header_end = response
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .unwrap();
        let headers = String::from_utf8_lossy(&response[..header_end]);
        assert!(
            headers.starts_with(&format!("HTTP/1.0 {status}")),
            "{path}: {headers}"
        );
        if status == 200 {
            assert!(headers.contains("content-type: image/webp"), "{headers}");
            let body = &response[header_end + 4..];
            assert!(body.starts_with(b"RIFF"));
            assert_eq!(&body[8..12], b"WEBP");
        }
    }
}

#[cfg(unix)]
#[test]
fn native_viewer_receives_bound_url_and_its_exit_stops_backend() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let viewer = directory.path().join("Native Viewer");
    let received = directory.path().join("arguments.txt");
    std::fs::write(
        &viewer,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$COMPUTWIN_TEST_ARGUMENTS\"\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&viewer, std::fs::Permissions::from_mode(0o755)).unwrap();
    let tmpdir = tempfile::tempdir().unwrap();
    let mut child = Running(
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("view")
            .arg(example())
            .env("TMPDIR", tmpdir.path())
            .env("COMPUTWIN_DESKTOP_BIN", &viewer)
            .env("COMPUTWIN_TEST_ARGUMENTS", &received)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = std::time::Instant::now() + READY_WATCHDOG;
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "backend outlived desktop viewer"
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let args = std::fs::read_to_string(received).unwrap();
    let parts: Vec<_> = args.lines().collect();
    assert_eq!(parts.len(), 3, "{args}");
    assert_eq!(&parts[..2], &["--", "--api"]);
    assert!(parts[2].starts_with("http://127.0.0.1:"));
    assert!(!parts[2].ends_with(":0"));
    assert!(
        !parts[2].ends_with(":3001"),
        "native sessions must choose a free port by default"
    );
    assert!(
        std::net::TcpStream::connect(parts[2].strip_prefix("http://").unwrap()).is_err(),
        "backend listener must close with app"
    );
    assert_eq!(entries_under(tmpdir.path()), Vec::<String>::new());
}

#[test]
fn explicitly_missing_desktop_runtime_returns_actionable_error() {
    let directory = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("view")
        .arg(example())
        .env(
            "COMPUTWIN_DESKTOP_BIN",
            directory.path().join("missing-runtime"),
        )
        .output()
        .unwrap();
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("Desktop runtime does not exist"), "{error}");
}

#[cfg(target_os = "macos")]
#[test]
fn installed_macos_app_is_found_without_a_developer_runtime() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let viewer = directory
        .path()
        .join("Applications/CompuTwin.app/Contents/MacOS/CompuTwin");
    std::fs::create_dir_all(viewer.parent().unwrap()).unwrap();
    let received = directory.path().join("arguments.txt");
    std::fs::write(
        &viewer,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$COMPUTWIN_TEST_ARGUMENTS\"\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&viewer, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Discovery must work without authoring tools; prepare the native graph
    // before removing PATH instead of attempting source elaboration without Tcl.
    let graph = directory.path().join("installed.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(example())
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("view")
        .arg(&graph)
        .env("HOME", directory.path())
        .env("PATH", "")
        .env("COMPUTWIN_TEST_ARGUMENTS", &received)
        .env_remove("COMPUTWIN_DESKTOP_BIN")
        .env_remove("COMPUTWIN_GODOT")
        .env_remove("COMPUTWIN_DESKTOP_PROJECT")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let arguments = std::fs::read_to_string(received).unwrap();
    assert!(arguments.starts_with("--\n--api\nhttp://127.0.0.1:"));
}

#[cfg(unix)]
#[test]
fn editor_session_forwards_literal_paths_and_backend_options() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let viewer = directory.path().join("Native Viewer");
    let received = directory.path().join("arguments.txt");
    let session = directory.path().join("editor $(literal).json");
    std::fs::write(&session, "{}").unwrap();
    std::fs::write(&viewer,
        "#!/bin/sh\nprintf '%s\\n' \"$COMPUTWIN_BIN\" \"$COMPUTWIN_VIEWER_ARGS\" \"$@\" > \"$COMPUTWIN_TEST_ARGUMENTS\"\n"
    ).unwrap();
    std::fs::set_permissions(&viewer, std::fs::Permissions::from_mode(0o755)).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("view")
        .arg(example())
        .arg("--editor-session")
        .arg(&session)
        .args(["--threads", "2", "--port", "0"])
        .env("COMPUTWIN_DESKTOP_BIN", &viewer)
        .env("COMPUTWIN_TEST_ARGUMENTS", &received)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let arguments = std::fs::read_to_string(received).unwrap();
    let parts: Vec<_> = arguments.lines().collect();
    assert_eq!(
        std::path::Path::new(parts[0]).canonicalize().unwrap(),
        std::path::Path::new(env!("CARGO_BIN_EXE_computwin"))
            .canonicalize()
            .unwrap()
    );
    let options: Vec<String> = serde_json::from_str(parts[1]).unwrap();
    assert_eq!(options, ["--port", "0", "--threads", "2"]);
    assert_eq!(&parts[2..4], &["--", "--editor-session"]);
    assert_eq!(
        std::path::Path::new(parts[4]),
        session.canonicalize().unwrap()
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn app_owned_backend_stdin_eof_stops_only_opted_in_sessions() {
    use std::io::Write;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    for owned in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let tmpdir = tempfile::tempdir().unwrap();
        let session = directory.path().join("session.json");
        let log_path = directory.path().join("backend.log");
        let log = std::fs::File::create(&log_path).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
        command
            .env("TMPDIR", tmpdir.path())
            .arg("view")
            .arg(minimal_example())
            .args(["--no-open", "--port", "0", "--session-file"])
            .arg(&session);
        if owned {
            command.arg("--exit-on-stdin-close");
        }
        let mut child = Running(
            command
                .stdin(Stdio::piped())
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + READY_WATCHDOG;
        while !session.is_file() {
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "backend exited before readiness: {}",
                std::fs::read_to_string(&log_path).unwrap()
            );
            assert!(Instant::now() < deadline, "backend readiness timed out");
            std::thread::sleep(Duration::from_millis(30));
        }
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&session).unwrap()).unwrap();
        let address = value["api_url"]
            .as_str()
            .unwrap()
            .strip_prefix("http://")
            .unwrap();
        // Bytes alone are not loss of ownership; only the writer's EOF is.
        child
            .0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"owner still alive\n")
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(child.0.try_wait().unwrap().is_none());
        cut_minimal_cable(address);
        drop(child.0.stdin.take());
        if owned {
            // The backend stops by itself and removes its temporary graph;
            // the guardian's kill is only a backstop.
            let status = wait_for_exit(&mut child, Duration::from_secs(5))
                .expect("owned backend survived its lifetime pipe EOF");
            assert!(
                status.success(),
                "{status}: {}",
                std::fs::read_to_string(&log_path).unwrap()
            );
            assert!(
                std::net::TcpStream::connect(address).is_err(),
                "owned API survived stdin EOF"
            );
            assert_eq!(entries_under(tmpdir.path()), Vec::<String>::new());
        } else {
            std::thread::sleep(Duration::from_millis(300));
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "external API incorrectly depends on stdin"
            );
            assert!(std::net::TcpStream::connect(address).is_ok());
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn app_owned_guard_rejects_a_shared_shell_job_group() {
    use std::os::unix::process::CommandExt;
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("view")
        .arg(example())
        .args(["--no-open", "--exit-on-stdin-close"])
        .stdin(std::process::Stdio::piped())
        // A group leader within the caller's session may have pipeline peers.
        // It cannot create a private session, so it must fail before arming.
        .process_group(0)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr)
        .contains("Failed to isolate the app-owned backend session"));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn app_owned_guard_requires_a_pipe_instead_of_ambient_stdin() {
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("view")
        .arg(example())
        .args(["--no-open", "--exit-on-stdin-close"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("stdin must be its owner's pipe"));
}

fn minimal_example() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/minimal-leaf-spine/design.v")
}

/// A `view --no-open` backend with its own TMPDIR, ready to serve.
struct Viewer {
    child: Running,
    address: String,
    log: std::path::PathBuf,
}

impl Viewer {
    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }
}

/// Start `view INPUT --no-open --port 0 --session-file S EXTRA...` with
/// TMPDIR set to `tmpdir`, and wait for its readiness handoff. `scratch`
/// holds the session file and log, outside `tmpdir`.
fn start_viewer(
    input: &std::path::Path,
    extra: &[&std::ffi::OsStr],
    tmpdir: &std::path::Path,
    scratch: &std::path::Path,
) -> Viewer {
    let session = scratch.join("session.json");
    let log_path = scratch.join("backend.log");
    let log = std::fs::File::create(&log_path).unwrap();
    let mut child = Running(
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("view")
            .arg(input)
            .args(["--no-open", "--port", "0", "--session-file"])
            .arg(&session)
            .args(extra)
            .env("TMPDIR", tmpdir)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    let deadline = std::time::Instant::now() + READY_WATCHDOG;
    while !session.is_file() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "backend exited before readiness: {}",
            std::fs::read_to_string(&log_path).unwrap()
        );
        assert!(
            std::time::Instant::now() < deadline,
            "backend readiness timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&session).unwrap()).unwrap();
    let address = value["api_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap()
        .to_string();
    Viewer {
        child,
        address,
        log: log_path,
    }
}

/// POST a JSON body and return the status line and the body.
fn post_json(address: &str, path: &str, body: &str) -> (String, String) {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(120)))
        .unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.0\r\nHost: {address}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    (head.lines().next().unwrap().to_string(), body.to_string())
}

const MINIMAL_CABLE: &str = "fabric/valid/leaves[0]/spines[0]/links[0]/cable";

fn cut_minimal_cable(address: &str) -> String {
    let (status, body) = post_json(
        address,
        "/api/simulate/cable-cut",
        &format!("{{\"cable_id\":\"{MINIMAL_CABLE}\"}}"),
    );
    assert!(status.contains(" 200"), "{status}: {body}");
    body
}

/// Every path under `root`, relative to it.
fn entries_under(root: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            found.push(
                path.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
            if path.is_dir() {
                pending.push(path);
            }
        }
    }
    found.sort();
    found
}

#[test]
fn view_without_output_dir_writes_no_model_copy() {
    let tmpdir = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let viewer = start_viewer(&minimal_example(), &[], tmpdir.path(), scratch.path());
    let leftovers: Vec<String> = entries_under(tmpdir.path())
        .into_iter()
        .filter(|path| path.contains("computwin-view-") || path.ends_with(MODEL_FILE))
        .collect();
    assert!(
        leftovers.is_empty(),
        "view wrote a model copy: {leftovers:?}"
    );
    assert!(
        !viewer.log().contains("Viewer system input written to"),
        "{}",
        viewer.log()
    );
    drop(viewer);

    let output = scratch.path().join("out");
    let scratch = tempfile::tempdir().unwrap();
    let viewer = start_viewer(
        &minimal_example(),
        &["--output-dir".as_ref(), output.as_os_str()],
        tmpdir.path(),
        scratch.path(),
    );
    common::verified_model(&output);
    assert!(output.join(SEAL_FILE).is_file());
    assert!(
        viewer.log().contains(&format!(
            "Viewer system input written to {}",
            output.join(MODEL_FILE).display()
        )),
        "{}",
        viewer.log()
    );
}

#[test]
fn graph_directory_cable_cut_reuses_the_persisted_graph() {
    let built = tempfile::tempdir().unwrap();
    let graph = common::build(built.path(), "minimal-leaf-spine");

    let tmpdir = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let viewer = start_viewer(&graph, &[], tmpdir.path(), scratch.path());
    let reused = cut_minimal_cable(&viewer.address);
    assert_eq!(
        entries_under(tmpdir.path()),
        Vec::<String>::new(),
        "{}",
        viewer.log()
    );
    drop(viewer);

    let tmpdir = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let model = detached_saved_model(&built.path().join("detached"));
    let viewer = start_viewer(&model, &[], tmpdir.path(), scratch.path());
    let lowered = cut_minimal_cable(&viewer.address);
    assert_eq!(reused, lowered);
}

/// An explicit `model.sqlite` path exercises source-free viewing and simulation
/// independently of the `.graph` directory entry point.
fn detached_saved_model(dir: &std::path::Path) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    common::build(dir, "minimal-leaf-spine").join(MODEL_FILE)
}

/// Wait up to `limit` for the process to exit.
fn wait_for_exit(
    child: &mut Running,
    limit: std::time::Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = std::time::Instant::now() + limit;
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            return Some(status);
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}

fn send_signal(child: &Running, signal: &str) {
    let status = Command::new("kill")
        .arg(format!("-{signal}"))
        .arg(child.0.id().to_string())
        .status()
        .unwrap();
    assert!(status.success(), "kill -{signal} failed");
}

#[cfg(unix)]
#[test]
fn no_open_backend_cleans_up_on_sigint_and_sigterm() {
    let built = tempfile::tempdir().unwrap();
    let model = detached_saved_model(built.path());
    for signal in ["INT", "TERM"] {
        let tmpdir = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let mut viewer = start_viewer(&model, &[], tmpdir.path(), scratch.path());
        cut_minimal_cable(&viewer.address);
        send_signal(&viewer.child, signal);
        let status = wait_for_exit(&mut viewer.child, std::time::Duration::from_secs(10))
            .unwrap_or_else(|| panic!("SIG{signal} did not stop the backend"));
        assert!(status.success(), "SIG{signal}: {status}: {}", viewer.log());
        assert!(std::net::TcpStream::connect(&viewer.address).is_err());
        assert_eq!(
            entries_under(tmpdir.path()),
            Vec::<String>::new(),
            "SIG{signal}"
        );
    }
}

/// Open a connection that has sent half a request, so graceful shutdown would
/// wait on it forever.
fn hold_open_connection(address: &str) -> std::net::TcpStream {
    use std::io::Write;
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    write!(stream, "GET /api/mode HTTP/1.1\r\nHost: {address}\r\n").unwrap();
    stream.flush().unwrap();
    // Let the server accept the connection and start reading the request.
    std::thread::sleep(std::time::Duration::from_millis(300));
    stream
}

#[cfg(unix)]
#[test]
fn held_open_connection_does_not_block_exit_after_a_stop_signal() {
    let built = tempfile::tempdir().unwrap();
    let model = detached_saved_model(built.path());

    // One signal: the drain is bounded, then the session state is dropped.
    let tmpdir = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let mut viewer = start_viewer(&model, &[], tmpdir.path(), scratch.path());
    cut_minimal_cable(&viewer.address);
    let held = hold_open_connection(&viewer.address);
    send_signal(&viewer.child, "TERM");
    let status = wait_for_exit(&mut viewer.child, std::time::Duration::from_secs(8))
        .unwrap_or_else(|| panic!("a held-open connection blocked exit: {}", viewer.log()));
    assert!(status.success(), "{status}: {}", viewer.log());
    assert_eq!(entries_under(tmpdir.path()), Vec::<String>::new());
    drop(held);

    // A second signal during the drain exits at once, still after cleanup.
    let tmpdir = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let mut viewer = start_viewer(&model, &[], tmpdir.path(), scratch.path());
    cut_minimal_cable(&viewer.address);
    let held = hold_open_connection(&viewer.address);
    send_signal(&viewer.child, "INT");
    std::thread::sleep(std::time::Duration::from_millis(200));
    let second = std::time::Instant::now();
    send_signal(&viewer.child, "INT");
    let status = wait_for_exit(&mut viewer.child, std::time::Duration::from_secs(8))
        .unwrap_or_else(|| panic!("a second SIGINT did not stop the backend: {}", viewer.log()));
    assert!(
        second.elapsed() < std::time::Duration::from_millis(1500),
        "a second SIGINT waited for the drain: {:?}",
        second.elapsed()
    );
    assert!(status.success(), "{status}: {}", viewer.log());
    assert_eq!(entries_under(tmpdir.path()), Vec::<String>::new());
    drop(held);
}

/// Start an app-owned backend (`--exit-on-stdin-close`) on the minimal built
/// model with a private TMPDIR, and wait for readiness.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn start_owned_backend(
    model: &std::path::Path,
    tmpdir: &std::path::Path,
    scratch: &std::path::Path,
    piped_output: bool,
) -> (Running, String) {
    use std::process::Stdio;
    let session = scratch.join("session.json");
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command
        .env("TMPDIR", tmpdir)
        .arg("view")
        .arg(model)
        .args([
            "--no-open",
            "--port",
            "0",
            "--exit-on-stdin-close",
            "--session-file",
        ])
        .arg(&session)
        .stdin(Stdio::piped());
    if piped_output {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    } else {
        let log = std::fs::File::create(scratch.join("backend.log")).unwrap();
        command.stdout(log.try_clone().unwrap()).stderr(log);
    }
    let mut child = Running(command.spawn().unwrap());
    let deadline = std::time::Instant::now() + READY_WATCHDOG;
    while !session.is_file() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "backend exited before readiness"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "backend readiness timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&session).unwrap()).unwrap();
    let address = value["api_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap()
        .to_string();
    (child, address)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn stopped_owned_backend_is_killed_after_the_grace() {
    use std::os::unix::process::ExitStatusExt;
    let built = tempfile::tempdir().unwrap();
    let model = common::build(built.path(), "minimal-leaf-spine");
    let tmpdir = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let (mut child, _) = start_owned_backend(&model, tmpdir.path(), scratch.path(), false);
    send_signal(&child, "STOP");
    drop(child.0.stdin.take());
    // A stopped backend cannot stop itself; the guardian kills it once the
    // 3 s grace elapses.
    let status = wait_for_exit(&mut child, std::time::Duration::from_secs(5))
        .expect("stopped owned backend outlived the guardian's grace");
    assert_eq!(status.signal(), Some(9), "{status}");
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn owned_backend_exits_cleanly_when_its_output_pipes_close_first() {
    let built = tempfile::tempdir().unwrap();
    let model = common::build(built.path(), "minimal-leaf-spine");
    let tmpdir = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let (mut child, address) = start_owned_backend(&model, tmpdir.path(), scratch.path(), true);
    cut_minimal_cable(&address);
    // A killed owner loses the read ends of the backend's output first, then
    // its stdin writer.
    drop(child.0.stdout.take());
    drop(child.0.stderr.take());
    drop(child.0.stdin.take());
    let status = wait_for_exit(&mut child, std::time::Duration::from_secs(5))
        .expect("owned backend survived its lifetime pipe EOF");
    assert!(status.success(), "{status}");
    assert_eq!(entries_under(tmpdir.path()), Vec::<String>::new());
}

fn get_text(address: &str, path: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.0 200"), "{response}");
    response.split_once("\r\n\r\n").unwrap().1.to_string()
}

#[test]
fn view_threads_sets_the_effective_rayon_pool() {
    let built = tempfile::tempdir().unwrap();
    let graph = common::build(built.path(), "minimal-leaf-spine");
    for threads in ["2", "3"] {
        let tmpdir = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let viewer = start_viewer(
            &graph,
            &["--threads".as_ref(), threads.as_ref()],
            tmpdir.path(),
            scratch.path(),
        );
        let metrics = get_text(&viewer.address, "/metrics");
        let gauge = metrics
            .lines()
            .find(|line| line.starts_with("computwin_viewer_rayon_threads "))
            .unwrap_or_else(|| panic!("no rayon thread gauge: {metrics}"));
        assert_eq!(
            gauge,
            format!("computwin_viewer_rayon_threads {threads}"),
            "{}",
            viewer.log()
        );
    }
}

#[test]
fn view_reports_a_held_port_before_preparation() {
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let tmpdir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("view")
        .arg(example())
        .args(["--no-open", "--port", &port.to_string()])
        .env("TMPDIR", tmpdir.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stdout}{stderr}");
    let error = stderr
        .lines()
        .find(|line| line.starts_with("Error:"))
        .unwrap_or_else(|| panic!("no error line: {stderr}"));
    assert!(error.contains(&format!("127.0.0.1:{port}")), "{error}");
    assert!(error.contains("Address already in use"), "{error}");
    assert!(!stdout.contains("Prepared viewer input"), "{stdout}");
}

/// Generous bound for a stop that the viewer decides by itself, counted from
/// the moment its readiness is published (RT-ARCH-811).
const SELF_STOP_BOUND: std::time::Duration = std::time::Duration::from_secs(120);

fn wait_for_file(path: &std::path::Path, what: &str) {
    let deadline = std::time::Instant::now() + READY_WATCHDOG;
    while std::fs::metadata(path).map_or(true, |meta| meta.len() == 0) {
        assert!(std::time::Instant::now() < deadline, "no {what}");
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}

#[test]
fn idle_backend_without_a_client_stops_and_says_why() {
    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.json");
    let log_path = directory.path().join("backend.log");
    let log = std::fs::File::create(&log_path).unwrap();
    let mut child = Running(
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("view")
            .arg(example())
            .args([
                "--no-open",
                "--port",
                "0",
                "--idle-timeout",
                "2",
                "--session-file",
            ])
            .arg(&session)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    wait_for_file(&session, "ready session");
    let deadline = std::time::Instant::now() + SELF_STOP_BOUND;
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "idle backend did not stop: {}",
            std::fs::read_to_string(&log_path).unwrap()
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
    let log = std::fs::read_to_string(&log_path).unwrap();
    assert!(log.contains("idle for 2s"), "{log}");
}

#[test]
fn view_help_documents_the_automatic_stop_rules() {
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["view", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(result.stdout).unwrap();
    for text in [
        "--idle-timeout",
        "launching process",
        "controlling terminal",
    ] {
        assert!(help.contains(text), "{text} missing from: {help}");
    }
}

#[cfg(unix)]
fn process_is_running(pid: u32) -> bool {
    let pid = rustix::process::Pid::from_raw(pid as i32).unwrap();
    if rustix::process::test_kill_process(pid).is_err() {
        return false;
    }
    // An orphan whose new parent does not reap it stays a zombie.
    match std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero())) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .map_or(true, |rest| !rest.trim_start().starts_with('Z')),
        Err(_) => true,
    }
}

#[cfg(unix)]
#[test]
fn backend_stops_when_its_automated_launcher_exits() {
    use std::os::unix::process::CommandExt;
    let directory = tempfile::tempdir().unwrap();
    let log_path = directory.path().join("backend.log");
    let pid_path = directory.path().join("backend.pid");
    // The launcher is a shell with no terminal (its own session, null stdin),
    // like an agent's tool call: it starts the viewer and exits. It waits
    // until the viewer has started, because a viewer already orphaned at
    // start (parent PID 1) cannot tell a dead launcher from a service manager.
    let mut launcher = Command::new("sh");
    launcher
        .arg("-c")
        .arg(
            "\"$@\" > \"$LOG\" 2>&1 < /dev/null & echo $! > \"$PIDFILE\"; \
             until grep -q 'Prepared viewer input' \"$LOG\"; do sleep 0.2; done",
        )
        .arg("sh")
        .arg(env!("CARGO_BIN_EXE_computwin"))
        .arg("view")
        .arg(example())
        .args(["--no-open", "--port", "0"])
        .env("LOG", &log_path)
        .env("PIDFILE", &pid_path)
        .stdin(std::process::Stdio::null());
    // SAFETY: setsid is async-signal-safe and runs before exec.
    unsafe {
        launcher.pre_exec(|| {
            rustix::process::setsid()
                .map(|_| ())
                .map_err(std::io::Error::from)
        });
    }
    assert!(launcher.status().unwrap().success());
    wait_for_file(&pid_path, "backend pid");
    let pid: u32 = std::fs::read_to_string(&pid_path)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let deadline = std::time::Instant::now() + READY_WATCHDOG + SELF_STOP_BOUND;
    while process_is_running(pid) {
        if std::time::Instant::now() >= deadline {
            let _ = rustix::process::kill_process(
                rustix::process::Pid::from_raw(pid as i32).unwrap(),
                rustix::process::Signal::KILL,
            );
            panic!(
                "backend outlived its launcher: {}",
                std::fs::read_to_string(&log_path).unwrap_or_default()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let log = std::fs::read_to_string(&log_path).unwrap();
    assert!(log.contains("launching process"), "{log}");
}

/// GET a path and return the status code and the body, whatever the status.
fn get_status(address: &str, path: &str) -> (u16, String) {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(120)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, body.to_string())
}

/// The hops `computwin trace --verbose` prints, as `(from, to)` pairs.
fn trace_hops(graph: &std::path::Path, args: &[&str]) -> Result<Vec<(String, String)>, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("trace")
        .arg(graph)
        .args(args)
        .arg("--verbose")
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut hops = Vec::new();
    for line in text.lines() {
        let Some((number, rest)) = line.trim_start().split_once(". ") else {
            continue;
        };
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some((from, rest)) = rest.split_once(" -> ") else {
            continue;
        };
        let to = rest.split_whitespace().next().unwrap();
        hops.push((from.to_string(), to.to_string()));
    }
    Ok(hops)
}

/// RT-ARCH-819 stage a: the route's hop list is `computwin trace`'s for the same pair, routing
/// and failed cables, and a refusal is worded as the CLI words it. The backend is stopped when
/// the test ends (`Running` kills it on drop).
#[test]
fn path_route_equals_computwin_trace_on_a_view_backend() {
    let built = tempfile::tempdir().unwrap();
    let graph = common::build(built.path(), "minimal-leaf-spine");
    let tmpdir = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let viewer = start_viewer(&graph, &[], tmpdir.path(), scratch.path());

    let (from, to) = ("hosts[0]/server/nic0", "hosts[7]/server/nic0");
    let enc = |text: &str| {
        text.replace('[', "%5B")
            .replace(']', "%5D")
            .replace('/', "%2F")
    };
    let cases: [(&str, &[&str]); 3] = [
        ("any", &[]),
        ("any", &[MINIMAL_CABLE]),
        ("valley-free", &[]),
    ];
    let mut compared = 0;
    for (routing, failed) in cases {
        let mut url = format!(
            "/api/path?from={}&to={}&routing={routing}",
            enc(from),
            enc(to)
        );
        let mut cli = vec!["--from", from, "--to", to, "--routing", routing];
        for cable in failed {
            url.push_str(&format!("&fail_cable={}", enc(cable)));
            cli.extend(["--fail-cable", cable]);
        }
        let (status, body) = get_status(&viewer.address, &url);
        assert_eq!(
            status,
            200,
            "{routing} {failed:?}: {body}\n{}",
            viewer.log()
        );
        let route: serde_json::Value = serde_json::from_str(&body).unwrap();
        let from_route: Vec<(String, String)> = route["hops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hop| {
                (
                    hop["from_path"].as_str().unwrap().to_string(),
                    hop["to_path"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let from_cli = trace_hops(&graph, &cli).unwrap_or_else(|error| panic!("{error}"));
        assert!(!from_cli.is_empty());
        assert_eq!(from_route, from_cli, "{routing} {failed:?}");
        assert_eq!(route["alternatives"]["index"], 0);
        assert_eq!(
            route["failed"]["cables"].as_array().unwrap().len(),
            failed.len()
        );
        compared += 1;
    }
    assert_eq!(compared, 3);

    // A failure that removes every path: the CLI's words.
    let own = "hosts[0]/first_leaf/cable";
    let (status, body) = get_status(
        &viewer.address,
        &format!(
            "/api/path?from={}&to={}&fail_cable={}",
            enc(from),
            enc(to),
            enc(own)
        ),
    );
    assert_eq!(status, 422, "{body}");
    let refusal: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(refusal["failed"]["paths_removed"], true);
    let cli = trace_hops(&graph, &["--from", from, "--to", to, "--fail-cable", own]).unwrap_err();
    assert!(
        cli.contains(refusal["error"].as_str().unwrap()),
        "route: {refusal}\ncli: {cli}"
    );

    // An unknown endpoint and a bad alternative are refused, not answered with a path.
    let (status, _) = get_status(&viewer.address, "/api/path?from=nowhere/p0&to=leaf_a%2Fp0");
    assert_eq!(status, 422);
    let (status, _) = get_status(
        &viewer.address,
        &format!(
            "/api/path?from={}&to={}&alternative=9999",
            enc(from),
            enc(to)
        ),
    );
    assert_eq!(status, 400);
    let (status, _) = get_status(&viewer.address, "/api/path?from=a");
    assert_eq!(status, 400);
    drop(viewer);
}
