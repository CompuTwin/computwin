//! RT-ARCH-814 steps 7z and 7v: `computwin build` of the full 2 GW fixture, 34.9 million
//! instances, publishes a sealed normalized model. Every reader of a build
//! directory reopens that model or diagnoses the requested operation. `computwin validate`
//! verifies the saved model and re-derives it from its sources on request.
#[allow(dead_code)]
#[path = "../../fabric-engine/tests/support/hyperscale_closed_form.rs"]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-engine/tests/support/hyperscale_inventory.rs"]
mod formulas;
#[path = "../../fabric-engine/tests/support/hyperscale_2gw_handoff.rs"]
mod full_2gw_handoff;

use std::{
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, Instant},
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command.current_dir(root());
    command
}

fn saved_model_cli() -> Command {
    let mut command = cli();
    command.env("COMPUTWIN_YOSYS", "/unavailable/authoring-runtime");
    command
}

/// The `stage_timing` lines of a child, written to the real stderr: libtest captures `eprint!` of a
/// passing test and not a direct write, and the stage lines belong in the test log.
fn echo_stage_lines(label: &str, output: &Output) {
    let mut stderr = std::io::stderr().lock();
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        if line.starts_with("stage_timing ") {
            stderr
                .write_all(format!("{label} {line}\n").as_bytes())
                .unwrap();
        }
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Each plane contains one NIC on every computer. In the stock wiring the first
/// longest path goes from the first NIC to its counterpart in the next row.
fn check_reachability(stdout: &str, cfg: &closed_form::Cfg, policy: &str) {
    let nodes = cfg.nodes() as u128;
    let planes = closed_form::PLANES as u128;
    let members = nodes * planes;
    let pairs = planes * nodes * (nodes - 1) / 2;
    let nic = |row| format!("{}/computers[0]/unit/n0_0", cfg.node_rack_path(0, row, 0));
    for expected in [
        format!("Required in-domain pairs reachable: {pairs} of {pairs}"),
        format!("Compute vertices analyzed: {members}"),
        format!("Fully reachable within domain: {members} (100.0%)"),
        "Partially reachable within domain: 0".to_owned(),
        "Isolated within domain: 0".to_owned(),
        "Avg required in-domain peer reachability: 100.0%".to_owned(),
        format!("Longest required in-domain shortest path: 10 graph-edge hops (routing: {policy})"),
        format!("between {} and {}", nic(0), nic(1)),
    ] {
        assert_eq!(
            stdout
                .lines()
                .filter(|line| line.trim() == expected)
                .count(),
            1,
            "expected one line matching {expected:?} in {stdout}"
        );
    }
}

/// Each down-facing leaf port attaches one NIC. Each local ASIC crossbar
/// joins 72 switch-tray ports, each with one GPU terminal behind it. Every
/// spine face of this fixture is occupied and the interswitch mesh survives
/// the removal of a single switch or switch port.
fn check_full_articulation(stdout: &str, cfg: &closed_form::Cfg) {
    assert_eq!(cfg.faces(), cfg.ports() * 2);
    let asics = cfg.halls * cfg.rows * cfg.racks * closed_form::MODULES * 2;
    let count = cfg.leaves() + cfg.node_lanes() + asics * (1 + 72);
    assert_eq!(
        stdout.lines().next(),
        Some(format!("GraphIR articulation vertices: {count}").as_str())
    );
    let leaf = format!("{}/leaves[0]/leaf", cfg.group_path(0, 0, 0));
    let mut expected = vec![format!("{leaf}#crossbar")];
    for face in 0..cfg.d() {
        for lane in 0..4 {
            expected.push(format!("{leaf}/d{face}_{lane}"));
        }
    }
    expected.sort();
    expected.truncate(10);
    let sample: Vec<_> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("    "))
        .collect();
    assert_eq!(sample, expected, "{stdout}");
}

fn first_compute_device(cfg: &closed_form::Cfg) -> String {
    format!("{}/computers[0]/unit", cfg.node_rack_path(0, 0, 0))
}

/// A NIC is a leaf in its plane. Removing it loses its own peer pairs and
/// leaves the surviving component connected. Downlinks and uplinks each
/// contribute two endpoints, and each switch contributes one crossbar.
fn check_failed_nic(stdout: &str, cfg: &closed_form::Cfg) {
    let device = first_compute_device(cfg);
    let plane = closed_form::PLANES;
    let members = cfg.nodes();
    assert_eq!(cfg.node_lanes(), members * plane);
    assert_eq!(cfg.faces(), cfg.ports() * 2);
    let component =
        (2 * (cfg.node_lanes() + cfg.uplink_lanes()) + cfg.leaves() + cfg.spines()) / plane;
    for expected in [
        format!("Failing vertex {device}/n0_0:"),
        "No device is cut off: 0 device(s) lost redundancy and stay connected.".to_owned(),
        "Devices that lost every member they depended on: 0 device(s)".to_owned(),
        "Devices that lost some members but stay connected through others (redundancy lost): 0 device(s)".to_owned(),
        "Devices that failed with it and so lost their source: 1 device(s)".to_owned(),
        format!("{device}: n0_0"),
        "Lost required in-domain pairs (routing: any): 0".to_owned(),
        format!("Required pairs lost with the failed vertex: {} (pairs that had a terminal on the failed vertex itself; the count above is only pairs between surviving terminals that lost their path, so the two do not overlap)", members - 1),
        "Newly isolated surviving GraphIR vertices: 0".to_owned(),
        format!("Lost graph-vertex pairs: {}", component - 1),
        "Failed GraphIR vertices: 1".to_owned(),
        "Splits a previously connected GraphIR component: false".to_owned(),
        "Newly isolated vertex fraction: 0.0000".to_owned(),
    ] {
        assert_eq!(
            stdout.lines().filter(|line| line.trim() == expected).count(),
            1,
            "expected one line matching {expected:?} in {stdout}"
        );
    }
}

fn entries(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap();
            out.push(relative.to_string_lossy().into_owned());
            if path.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Real CLI invocations against the same sealed model. The change uses the workspace just saved.
fn readers(model: &Path, scratch: &Path) -> Vec<(&'static str, Vec<String>)> {
    let model = model.to_string_lossy().into_owned();
    let nic = format!("{}/n0_0", first_compute_device(&closed_form::FULL));
    let workspace = scratch.join("workspace").to_string_lossy().into_owned();
    let args = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    // A route job and its board: `route check --design` reads them before the design.
    let board = scratch.join("board.dsn");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/route/small.dsn"),
        &board,
    )
    .unwrap();
    let job = scratch.join("job.json");
    let made = cli()
        .args(["route", "job"])
        .arg(&board)
        .arg("-o")
        .arg(&job)
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", text(&made.stderr));
    vec![
        ("info", args(&["info", &model])),
        ("analyze", args(&["analyze", &model, "--reachability"])),
        (
            "analyze valley-free",
            args(&[
                "analyze",
                &model,
                "--reachability",
                "--routing",
                "valley-free",
            ]),
        ),
        (
            "analyze articulation",
            args(&["analyze", &model, "--articulation-points"]),
        ),
        (
            "simulate",
            args(&["simulate", &model, "--fail-vertex", "a"]),
        ),
        (
            "simulate NIC",
            args(&["simulate", &model, "--fail-vertex", &nic, "--verbose"]),
        ),
        (
            "trace",
            args(&["trace", &model, "--from", "a", "--to", "b"]),
        ),
        ("ports", args(&["ports", &model, "a"])),
        (
            "design",
            args(&["design", &model, "--workspace", &workspace]),
        ),
        (
            "change apply",
            args(&[
                "change",
                "apply",
                "--workspace",
                &workspace,
                "-m",
                "Reopen the saved 2 GW design",
                &model,
            ]),
        ),
        ("target", args(&["target", "describe", &model, "--json"])),
        (
            "route --design",
            args(&[
                "route",
                "check",
                &job.to_string_lossy(),
                &board.to_string_lossy(),
                "--design",
                &model,
            ]),
        ),
    ]
}

/// A copy of a model directory, for a case that tampers with one file of it.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A child process that is killed and reaped when the guard drops, so a panic of the test cannot
/// leave it running.
struct KillOnDrop(Option<std::process::Child>);

impl KillOnDrop {
    fn finish(mut self) -> Output {
        self.0.take().unwrap().wait_with_output().unwrap()
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// `validate <dir>` with `extra` arguments: its exit status and every word it printed.
fn validate(dir: &Path, extra: &[&str]) -> (bool, String) {
    let (passed, stdout, stderr) = validate_split(dir, extra);
    (passed, format!("{stdout}{stderr}"))
}

/// `validate <dir>` with `extra` arguments: its exit status, its stdout (the report) and its
/// stderr (errors and, under `RUST_LOG`, log lines).
fn validate_split(dir: &Path, extra: &[&str]) -> (bool, String, String) {
    let started = Instant::now();
    let output = saved_model_cli()
        .arg("validate")
        .arg(dir)
        .args(extra)
        .output()
        .unwrap();
    eprintln!(
        "cli_step hyperscale_2gw_validate seconds={:.2}",
        started.elapsed().as_secs_f64()
    );
    (
        output.status.success(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

fn sha256_of(path: &Path) -> String {
    use sha2::Digest as _;
    let mut file = std::fs::File::open(path).unwrap();
    let mut hash = sha2::Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let bytes = file.read(&mut buffer).unwrap();
        if bytes == 0 {
            break;
        }
        hash.update(&buffer[..bytes]);
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Rewrite one field of a JSON file.
fn edit_json(path: &Path, field: &str, value: serde_json::Value) {
    let mut document: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    document[field] = value;
    std::fs::write(path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
}

fn has_exact_engine_receipt(stdout: &str, expected: &str) -> bool {
    // With --nocapture, libtest can leave its progress prefix on the first output line.
    let progress = format!("test {} ... ", full_2gw_handoff::ENGINE_TEST);
    let mut receipts = stdout
        .lines()
        .map(|line| line.strip_prefix(&progress).unwrap_or(line))
        .filter(|line| line.starts_with("verified CLI 2GW handoff:"));
    receipts.next() == Some(expected) && receipts.next().is_none()
}

/// The canonical runner can attach the exact engine test binary from its built manifest.
fn attest_cli_build_with_engine_oracle(output: &Path) {
    use fabric_engine::model_store::Seal;

    let binary = std::env::var_os("COMPUTWIN_2GW_ENGINE_TEST_BINARY");
    let digest = std::env::var_os("COMPUTWIN_2GW_ENGINE_TEST_SHA256");
    let (binary, digest) = match (binary, digest) {
        (None, None) => return,
        (Some(binary), Some(digest)) => (PathBuf::from(binary), digest),
        _ => panic!("a CLI 2GW handoff requires both the engine binary and its SHA-256"),
    };
    assert!(binary.is_absolute());
    assert_eq!(sha256_of(&binary), digest.to_str().unwrap());
    let output = output.canonicalize().unwrap();
    std::fs::create_dir(output.parent().unwrap().join("engine-oracle")).unwrap();
    let seal_path = output.join("trust/model.sqlite.json");
    let seal_bytes = std::fs::read(&seal_path).unwrap();
    let seal = Seal::from_json(&seal_bytes).unwrap();

    let run = Command::new(binary)
        .current_dir(root().join("crates/fabric-engine"))
        .args([
            full_2gw_handoff::ENGINE_TEST,
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(full_2gw_handoff::CLI_AGAIN_DIRECTORY, &output)
        .output()
        .unwrap();
    let stdout = text(&run.stdout);
    let stderr = text(&run.stderr);
    // Prefix the nested harness lines so the scheduler's exact shard test counter
    // sees only the outer harness results.
    let mut log = std::io::stderr().lock();
    for line in stdout.lines().chain(stderr.lines()) {
        writeln!(log, "2gw engine: {line}").unwrap();
    }
    assert!(run.status.success(), "{stdout}\n{stderr}");
    let receipt = full_2gw_handoff::receipt(&seal);
    assert!(
        has_exact_engine_receipt(&stdout, &receipt),
        "expected one exact engine handoff receipt: {receipt}\n{stdout}"
    );
    assert_eq!(std::fs::read(seal_path).unwrap(), seal_bytes);
    assert_eq!(sha256_of(&output.join("model.sqlite")), seal.sha256);
}

#[test]
fn the_full_2gw_builds_reopens_validates_and_detects_tampering() {
    use closed_form::FULL;
    let scratch = tempfile::tempdir().unwrap();
    let output = scratch.path().join("out.graph");
    let source = scratch.path().join("hyperscale-2gw");
    copy_dir(
        &root().join("tests/fixtures/verilog/hyperscale-2gw"),
        &source,
    );
    let manifest = source.join("design.json");
    let started = Instant::now();
    let built = cli()
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    let seconds = started.elapsed().as_secs_f64();
    echo_stage_lines(
        "the_full_2gw_builds_reopens_validates_and_detects_tampering",
        &built,
    );
    eprintln!("cli_step hyperscale_2gw_build seconds={seconds:.2}");
    let stdout = text(&built.stdout);
    assert!(built.status.success(), "{stdout}\n{}", text(&built.stderr));
    assert_eq!(
        entries(&output),
        [
            "model.sqlite",
            "trust",
            "trust/authority.json",
            "trust/model.sqlite.json"
        ]
    );
    // The check table: the six design rows and the totals of the full 2GW.
    for row in [
        "graph.full_mesh_reachability",
        "graph.fabric_only_reachability",
        "graph.no_partitions",
        "graph.no_bridges",
        "graph.uniform_degree",
        "verify.CableLengthFeasibility",
    ] {
        assert_eq!(
            stdout.lines().filter(|line| line.contains(row)).count(),
            1,
            "{row}: {stdout}"
        );
    }
    assert!(
        stdout.contains("Result: PASS (3 passed, 1 info, 2 warnings, 0 errors)"),
        "{stdout}"
    );
    let instances = closed_form::flat_instances(&FULL);
    let seal: serde_json::Value =
        serde_json::from_slice(&std::fs::read(output.join("trust/model.sqlite.json")).unwrap())
            .unwrap();
    let bytes = std::fs::metadata(output.join("model.sqlite"))
        .unwrap()
        .len();
    // RT-ARCH-822: the model is a function of the design, so every machine and checkout directory
    // gives this id and size (the design, formats or the tool version change them: update both).
    // The physical archive seal identifies the complete published SQLite file.
    assert_eq!(
        (seal["model_id"].as_str().unwrap(), bytes),
        (
            "sha256:3d540fa3caf8de2abf2cc56ae957c58eda7f19b1f09522b268bfc06d46ee5597",
            20553728
        )
    );
    let (_, db) = fabric_engine::model_store::physical::open_archive(&output).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let terms = stored.model.terms.len();
    assert_eq!(stored.instances, instances);
    drop((stored, db));
    assert!(
        stdout.contains(&format!(
            "Built system model: {instances} components in {terms} terms\n"
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "Model: {} ({bytes} bytes, model id {})\n",
            output.join("model.sqlite").display(),
            seal["model_id"].as_str().unwrap()
        )),
        "{stdout}"
    );
    assert!(
        !stdout.contains("Not written:") && !stdout.contains("expansion budget"),
        "a full build must report the same model contract as a small build: {stdout}"
    );
    assert!(
        stdout.contains(&format!(" design '{}'\n", output.display())),
        "the artifact export hint must open the sealed output: {stdout}"
    );
    // Graph queries derive their results from the same sealed database at every size.
    assert!(seal.get("graph").is_none(), "{seal}");
    let authority: serde_json::Value =
        serde_json::from_slice(&std::fs::read(output.join("trust/authority.json")).unwrap())
            .unwrap();
    assert_eq!(
        authority["system_model_format"],
        "computwin.physical-snapshot.v1"
    );
    let model_sha256 = sha256_of(&output.join("model.sqlite"));
    assert_eq!(seal["sha256"], model_sha256);
    std::fs::rename(&source, scratch.path().join("removed-source")).unwrap();
    assert!(!manifest.exists());
    attest_cli_build_with_engine_oracle(&output);
    for (reader, args) in readers(&output, scratch.path()) {
        let response = saved_model_cli().args(&args).output().unwrap();
        let words = format!("{}{}", text(&response.stdout), text(&response.stderr));
        match reader {
            "simulate NIC" => {
                assert!(response.status.success(), "{reader}: {words}");
                check_failed_nic(&text(&response.stdout), &FULL);
                continue;
            }
            "analyze articulation" => {
                assert!(response.status.success(), "{reader}: {words}");
                check_full_articulation(&text(&response.stdout), &FULL);
                continue;
            }
            "analyze" | "analyze valley-free" => {
                assert!(response.status.success(), "{reader}: {words}");
                let policy = if reader == "analyze" {
                    "any"
                } else {
                    "valley-free"
                };
                check_reachability(&text(&response.stdout), &FULL, policy);
                continue;
            }
            "info" => {
                assert!(response.status.success(), "{reader}: {words}");
                check_info(&text(&response.stdout), &FULL);
                continue;
            }
            "target" => {
                assert!(response.status.success(), "{reader}: {words}");
                let target: serde_json::Value = serde_json::from_slice(&response.stdout).unwrap();
                assert_eq!(target["format"], "computwin.target-description.v1");
                assert_eq!(target["source"]["sha256"], format!("sha256:{model_sha256}"));
                continue;
            }
            "design" | "change apply" => {
                assert!(response.status.success(), "{reader}: {words}");
                let saved = scratch.path().join("workspace/desired/model.sqlite");
                assert_eq!(sha256_of(&saved), model_sha256);
                continue;
            }
            _ => {}
        }
        assert!(!response.status.success(), "{reader} succeeded: {words}");
        let expected = if reader == "route --design" {
            // Read from the terms at any size (RT-ARCH-1035): the 2GW has no designated board.
            "the design has no board conductor between parts with an RT_REFERENCE_DESIGNATOR"
                .to_owned()
        } else if reader == "ports" {
            // RT-ARCH-1033: `ports` reads the stored model; part `a` is no part of this design.
            "no part 'a' with ports in ".to_owned()
        } else if reader == "trace" {
            assert!(words.contains("DC/multi_floor/"), "{words}");
            "trace endpoint not found: 'a' has no part 'a'".to_owned()
        } else if reader == "simulate" {
            assert_eq!(response.status.code(), Some(1), "{words}");
            assert!(response.stdout.is_empty(), "{words}");
            let error = "Error: Vertex not found: a. A passive part (a shuffle part, a breakout cassette), a scope without devices or a cable has no vertex; fail it as a unit with `--fail-scope a`";
            assert!(
                text(&response.stderr).lines().any(|line| line == error),
                "{words}"
            );
            continue;
        } else {
            panic!("{reader} has no expected refusal words");
        };
        assert!(words.contains(&expected), "{reader}: {words}");
    }
    inspect_by_formula(&output, seal["model_id"].as_str().unwrap(), instances, None);
    check_saved_paths(&output, &FULL);
    view_by_formula(saved_model_cli(), &output, scratch.path(), &FULL);
    validates_and_refuses_tampering(&output, scratch.path());
}

/// Check named ports, the routed paths and the exact impact of an authored
/// four-lane trunk against the fixture dimensions after source removal.
fn check_saved_paths(model: &Path, cfg: &closed_form::Cfg) {
    let row = format!("{}/rows[0]/row", cfg.hall_path(0));
    let rack = format!("{row}/node_racks[0]/rack");
    let device = format!("{rack}/computers[0]/unit");
    let neighbor_rack = format!("{row}/node_racks[1]/rack");
    let from = format!("{device}/n0_0");
    let to = format!("{neighbor_rack}/computers[0]/unit/n0_2");
    let other_plane = format!("{neighbor_rack}/computers[0]/unit/n0_0");
    let cable = format!("{rack}/trunks[0]/trunk/cables[0]/cable");
    let other_cable = format!("{neighbor_rack}/trunks[0]/trunk/cables[0]/cable");
    let panel = format!("{row}/leaf_racks[0]/rack/groups[0]/group/panels[0]/tray");
    let run = |name, extra: &[&str]| {
        saved_model_cli()
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .arg(name)
            .arg(model)
            .args(extra)
            .output()
            .unwrap()
    };
    let ports = run("ports", &[&device]);
    assert!(ports.status.success(), "{}", text(&ports.stderr));
    let rows = text(&ports.stdout);
    assert!(
        rows.lines()
            .any(|line| line == format!("Ports of {device}: {}", closed_form::PLANES + 72)),
        "{rows}"
    );
    assert!(
        rows.lines()
            .any(|line| line.contains(&format!("{from}  from port nic[0]"))),
        "{rows}"
    );

    let trace = run("trace", &["--from", &from, "--to", &to]);
    assert!(trace.status.success(), "{}", text(&trace.stderr));
    let hops = text(&trace.stdout);
    assert!(
        hops.contains("Logical hops: 4 (2 cable segments, 2 internal hops)"),
        "{hops}"
    );
    assert!(hops.contains("Cable length: 33 m"), "{hops}");
    let route_in = format!("cable={cable} -> {panel}/slots[0]/legs[0]/patch");
    let route_out = format!("cable={panel}/slots[4]/legs[0]/patch -> {other_cable}");
    assert!(
        hops.find(&route_in).unwrap() < hops.find(&route_out).unwrap(),
        "{hops}"
    );
    for (destination, cut) in [(&other_plane, false), (&to, true)] {
        let mut args = vec!["--from", &from, "--to", destination];
        if cut {
            args.extend(["--fail-cable", &cable]);
        }
        let trace = run("trace", &args);
        let error = text(&trace.stderr);
        assert_eq!(trace.status.code(), Some(1), "{error}");
        assert!(error.contains(destination), "{error}");
        if cut {
            assert!(error.contains("uses a failed cable"), "{error}");
            assert!(error.contains("trace_cut_endpoint_isolated"), "{error}");
        } else {
            assert!(error.contains("no path between"), "{error}");
        }
    }

    let cut = run("simulate", &["--fail-cable", &cable]);
    assert!(cut.status.success(), "{}", text(&cut.stderr));
    let timing = text(&cut.stderr);
    assert!(timing.contains("simulate_connected_leaf_cut"), "{timing}");
    let report = text(&cut.stdout);
    let peers = cfg.node_lanes() / closed_form::PLANES - 1;
    assert!(
        report.contains(&format!("{device}: n0_0, n0_1, n0_2, n0_3")),
        "{report}"
    );
    assert!(
        report.lines().any(|line| line.trim()
            == format!(
                "Lost required in-domain pairs (routing: any): {}",
                4 * peers
            )),
        "{report}"
    );
}

/// Query the public viewer without GraphIR or the authoring runtime. The
/// expected inventory comes from the fixture's authored dimensions.
fn view_by_formula(mut reader: Command, model: &Path, scratch: &Path, cfg: &closed_form::Cfg) {
    assert!(!model.join("meta.json").exists());
    let session = scratch.join("viewer-session.json");
    let log_path = scratch.join("viewer.log");
    let log = std::fs::File::create(&log_path).unwrap();
    let started = Instant::now();
    let mut child = KillOnDrop(Some(
        reader
            .current_dir(scratch)
            .env("COMPUTWIN_YOSYS", "/unavailable/authoring-runtime")
            .arg("view")
            .arg(model)
            .args(["--no-open", "--port", "0", "--session-file"])
            .arg(&session)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    ));
    let address = loop {
        if let Ok(bytes) = std::fs::read(&session) {
            let session: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            break session["api_url"].as_str().unwrap().to_owned();
        }
        assert!(
            started.elapsed() < Duration::from_secs(120)
                && child.0.as_mut().unwrap().try_wait().unwrap().is_none(),
            "viewer did not publish a session: {}",
            std::fs::read_to_string(&log_path).unwrap()
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .no_proxy()
        .build()
        .unwrap();
    let get = |endpoint, query: &[(&str, &str)]| {
        client
            .get(format!("{address}{endpoint}"))
            .query(query)
            .send()
            .unwrap()
    };
    let json = |endpoint, query: &[(&str, &str)]| -> serde_json::Value {
        let response = get(endpoint, query);
        let status = response.status();
        let bytes = response.bytes().unwrap();
        assert!(
            status.is_success(),
            "{endpoint} returned {status}: {}",
            text(&bytes)
        );
        serde_json::from_slice(&bytes).unwrap()
    };
    let inventory = json("/api/fabric/base", &[("limit", "2")]);
    assert_eq!(inventory["format"], "computwin.viewer-fabric-base.v1");
    assert_eq!(inventory["scope"], "");
    assert_eq!(inventory["page"]["limit"], 2);
    assert_eq!(inventory["runs"][0]["address"], "DC");
    assert_eq!(inventory["runs"][0]["count"], 1);
    let expected: std::collections::BTreeMap<_, _> = formulas::gw2(cfg).into_iter().collect();
    for (field, count) in [
        ("computer", expected["computes"]),
        ("rack", expected["racks"]),
        ("switch", expected["switches"]),
        ("cable", expected["connectors"] / 2),
        ("instances", closed_form::flat_instances(cfg)),
    ] {
        assert_eq!(inventory["counts"][field], count.to_string(), "{field}");
    }
    if cfg.multi_floor() {
        assert_eq!(inventory["counts"]["floor"], cfg.floors.to_string());
    } else {
        assert!(inventory["counts"].get("floor").is_none());
    }
    let hierarchy = json("/api/hierarchy/children", &[("path", "DC"), ("limit", "2")]);
    assert_eq!(hierarchy["parent"]["path"], "DC");
    let compute_scopes = if cfg.multi_floor() {
        cfg.floors
    } else {
        cfg.halls
    };
    let scopes = compute_scopes + cfg.spine_halls;
    assert_eq!(hierarchy["total"], scopes);
    assert_eq!(hierarchy["children"].as_array().unwrap().len(), 2);
    assert_eq!(
        hierarchy["next_offset"],
        serde_json::json!((scopes > 2).then_some(2))
    );
    let rack = format!("{}/rows[0]/row/node_racks[0]/rack", cfg.hall_path(0));
    let device = format!("{rack}/computers[0]/unit");
    let detail = json(
        "/api/detail",
        &[("kind", "device"), ("address", device.as_str())],
    );
    assert_eq!(detail["id"], device);
    assert_eq!(detail["rack_id"], rack);
    assert_eq!(detail["entity_type"], "device");
    assert_eq!(detail["num_ports"], closed_form::PLANES);

    // The first computes in adjacent racks attach to the same leaf through
    // different ports. The four-lane rotation moves plane zero to n0_2.
    let row = format!("{}/rows[0]/row", cfg.hall_path(0));
    let first = format!("{device}/n0_0");
    let second = format!("{row}/node_racks[1]/rack/computers[0]/unit");
    let same_plane = format!("{second}/n0_2");
    let path = json("/api/path", &[("from", &first), ("to", &same_plane)]);
    assert_eq!(path["from"]["path"], first);
    assert_eq!(path["from"]["entity"], device);
    assert_eq!(path["from"]["node_type"], "ComputeNic");
    assert_eq!(path["to"]["path"], same_plane);
    assert_eq!(path["totals"]["hops"], 4);
    assert_eq!(path["totals"]["cable_segments"], 2);
    assert_eq!(path["totals"]["cable_length_nm"], 33_000_000_000_u64);
    assert_eq!(
        path["alternatives"],
        serde_json::json!({"index": 0, "count": 1, "complete": true})
    );
    let leaf = format!("{row}/leaf_racks[0]/rack/groups[0]/group");
    assert_eq!(
        path["hops"][0]["to_path"],
        format!("{leaf}/leaves[0]/leaf/d0_0")
    );
    assert_eq!(
        path["hops"][0]["cable_ids"],
        serde_json::json!([
            format!("{leaf}/panels[0]/tray/slots[0]/legs[0]/patch"),
            format!("{rack}/trunks[0]/trunk/cables[0]/cable")
        ])
    );
    assert_eq!(path["hops"][1]["relation"], "internal-forwarding");
    assert_eq!(path["hops"][2]["relation"], "internal-forwarding");
    assert_eq!(
        path["hops"][2]["to_path"],
        format!("{leaf}/leaves[0]/leaf/d4_2")
    );
    assert_eq!(
        path["hops"][3]["cable_ids"],
        serde_json::json!([
            format!("{leaf}/panels[0]/tray/slots[4]/legs[0]/patch"),
            format!("{row}/node_racks[1]/rack/trunks[0]/trunk/cables[0]/cable")
        ])
    );
    let other_plane = format!("{second}/n0_0");
    let no_path = get("/api/path", &[("from", &first), ("to", &other_plane)]);
    assert_eq!(no_path.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);
    let no_path: serde_json::Value = no_path.json().unwrap();
    assert_eq!(no_path["kind"], "no_path");
    assert_eq!(no_path["failed"]["paths_removed"], false);
    assert_eq!(
        get("/api/system-model", &[]).status(),
        reqwest::StatusCode::NOT_FOUND
    );
    let mut stderr = std::io::stderr().lock();
    writeln!(
        stderr,
        "cli_step hyperscale_2gw_view seconds={:.2}",
        started.elapsed().as_secs_f64()
    )
    .unwrap();
}

const REDUCED_VIEW: closed_form::Cfg = closed_form::Cfg {
    halls: 2,
    floors: 2,
    spine_halls: 2,
    rows: 2,
    racks: 2,
    ..closed_form::FULL
};

fn stage_reduced_2gw_source(source: &Path, cfg: &closed_form::Cfg) -> PathBuf {
    copy_dir(
        &root().join("tests/fixtures/verilog/hyperscale-2gw"),
        source,
    );
    let manifest = source.join("design.json");
    let mut manifest_value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    manifest_value["parameters"] = serde_json::json!({
        "HALLS": cfg.halls,
        "FLOORS": cfg.floors,
        "SPINE_HALLS": cfg.spine_halls,
        "ROWS_PER_HALL": cfg.rows,
        "RACKS_PER_ROW": cfg.racks,
        "FLOOR_SCOPE": cfg.floor_scope,
        "SPINE_FACES": cfg.spine_faces
    });
    std::fs::write(&manifest, serde_json::to_vec(&manifest_value).unwrap()).unwrap();
    manifest
}

/// Replay the same independently derived HTTP assertions on an existing verified producer seal.
/// Set `COMPUTWIN_SAVED_VIEW_PROFILE` to `2gw`, `2gw-reduced`, or `2gw-one-hall`. Provide the absolute
/// `COMPUTWIN_SAVED_VIEW_MODEL_DIR` and `COMPUTWIN_SAVED_VIEW_READER` paths, and pin
/// `COMPUTWIN_SAVED_VIEW_READER_SHA256`. The regular viewer test selects this replay when
/// any of those inputs are set and requires the complete set.
/// The full profile expects the producer source-removal and byte receipts beside the seal directory.
fn replay_saved_2gw_viewer() {
    fn absolute_input(name: &str) -> PathBuf {
        let path =
            PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("missing {name}")));
        assert!(path.is_absolute(), "{name} must be absolute");
        path.canonicalize().unwrap()
    }

    let archive = absolute_input("COMPUTWIN_SAVED_VIEW_MODEL_DIR");
    let reader = absolute_input("COMPUTWIN_SAVED_VIEW_READER");
    let reader_sha = sha256_of(&reader);
    assert_eq!(
        reader_sha,
        std::env::var("COMPUTWIN_SAVED_VIEW_READER_SHA256").unwrap()
    );
    let profile = std::env::var("COMPUTWIN_SAVED_VIEW_PROFILE").unwrap();
    let cfg = match profile.as_str() {
        "2gw" => closed_form::FULL,
        "2gw-reduced" => REDUCED_VIEW,
        "2gw-one-hall" => closed_form::Cfg {
            halls: 1,
            floors: 1,
            spine_halls: 1,
            ..REDUCED_VIEW
        },
        _ => panic!("unknown saved-view replay profile {profile}"),
    };
    let database = archive.join("model.sqlite");
    let seal_path = archive.join("trust/model.sqlite.json");
    let seal_bytes = std::fs::read(&seal_path).unwrap();
    let seal: serde_json::Value = serde_json::from_slice(&seal_bytes).unwrap();
    let model_sha = sha256_of(&database);
    assert_eq!(seal["sha256"], model_sha);
    if profile == "2gw" {
        let producer = archive.parent().unwrap();
        let source_removal =
            std::fs::read_to_string(producer.join("source-unavailable.txt")).unwrap();
        let (original, retired) = source_removal.trim().split_once(" moved to ").unwrap();
        assert!(original.ends_with("hyperscale-2gw/design.json"));
        assert!(Path::new(retired).is_absolute());
        let expected_bytes = std::fs::read_to_string(producer.join("model-bytes.txt")).unwrap();
        assert_eq!(
            database.metadata().unwrap().len(),
            expected_bytes.trim().parse::<u64>().unwrap()
        );
        eprintln!("producer source removal {source_removal}");
    }

    let scratch = tempfile::tempdir().unwrap();
    let model = scratch.path().join("sealed.graph");
    std::fs::create_dir_all(model.join("trust")).unwrap();
    std::fs::copy(database, model.join("model.sqlite")).unwrap();
    std::fs::write(model.join("trust/model.sqlite.json"), &seal_bytes).unwrap();
    let model_files = entries(&model);
    view_by_formula(Command::new(reader), &model, scratch.path(), &cfg);
    assert_eq!(entries(&model), model_files);
    assert_eq!(sha256_of(&model.join("model.sqlite")), model_sha);
    assert_eq!(
        std::fs::read(model.join("trust/model.sqlite.json")).unwrap(),
        seal_bytes
    );
    eprintln!("saved-view profile={profile} model_sha256={model_sha} reader_sha256={reader_sha}");
}

#[test]
fn viewer_inventory_and_device_detail_work_from_a_seal_without_sources() {
    if [
        "COMPUTWIN_SAVED_VIEW_PROFILE",
        "COMPUTWIN_SAVED_VIEW_MODEL_DIR",
        "COMPUTWIN_SAVED_VIEW_READER",
        "COMPUTWIN_SAVED_VIEW_READER_SHA256",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some())
    {
        replay_saved_2gw_viewer();
        return;
    }
    let cfg = REDUCED_VIEW;
    let scratch = tempfile::tempdir().unwrap();
    let source = scratch.path().join("source");
    let manifest = stage_reduced_2gw_source(&source, &cfg);
    let output = scratch.path().join("reduced.graph");
    let built = cli()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", text(&built.stderr));
    std::fs::rename(&source, scratch.path().join("removed-source")).unwrap();
    assert!(!manifest.exists());
    check_saved_paths(&output, &cfg);
    let row = format!("{}/rows[0]/row", cfg.hall_path(0));
    let racks = [0, 1].map(|rack| format!("{row}/node_racks[{rack}]/rack"));
    let trunks = racks
        .each_ref()
        .map(|rack| format!("{rack}/trunks[0]/trunk/cables[0]/cable"));
    let two_cuts = saved_model_cli()
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .arg("simulate")
        .arg(&output)
        .args(["--fail-cable", &trunks[0], "--fail-cable", &trunks[1]])
        .output()
        .unwrap();
    let timing = text(&two_cuts.stderr);
    assert!(
        two_cuts.status.success() && timing.contains("simulate_connected_leaf_cut"),
        "{timing}"
    );
    let reports = text(&two_cuts.stdout);
    for (rack, pins) in racks
        .iter()
        .zip(["n0_0, n0_1, n0_2, n0_3", "n0_2, n0_3, n0_0, n0_1"])
    {
        assert!(
            reports.contains(&format!("{rack}/computers[0]/unit: {pins}")),
            "{reports}"
        );
    }
    let survivors = cfg.node_lanes() / closed_form::PLANES - 2;
    assert!(
        reports.lines().any(|line| line.trim()
            == format!(
                "Lost required in-domain pairs (routing: any): {}",
                4 * (2 * survivors + 1)
            )),
        "{reports}"
    );
    view_by_formula(saved_model_cli(), &output, scratch.path(), &cfg);
}

/// Derive the complete info report from the authored rack, switch and four-lane cable layout.
struct GraphCensus {
    vertices: usize,
    edges: usize,
    nic_ports: usize,
    leaf_ports: usize,
    spine_ports: usize,
    nvlink: usize,
    crossbars: usize,
}

fn graph_census(cfg: &closed_form::Cfg) -> GraphCensus {
    let racks = cfg.halls * cfg.rows * cfg.racks;
    let asics = racks * closed_form::MODULES * 2; // two NVSwitch ASICs per switch tray
    let nvlink = asics * 72;
    let nic_ports = cfg.node_lanes();
    let leaf_ports = 2 * cfg.uplink_lanes();
    let spine_ports = cfg.spines() * cfg.ports() * 8;
    let crossbars = asics + cfg.leaves() + cfg.spines();
    let vertices = nic_ports + leaf_ports + spine_ports + 2 * nvlink + crossbars;
    // One logical NVLink incidence and one ASIC forwarding edge per ASIC port.
    // The four-lane fiber cable has eight strands, two per carried Ethernet lane.
    let edges = 2 * nvlink + leaf_ports + spine_ports + 2 * (nic_ports + cfg.uplink_lanes());
    GraphCensus {
        vertices,
        edges,
        nic_ports,
        leaf_ports,
        spine_ports,
        nvlink,
        crossbars,
    }
}

fn check_info(report: &str, cfg: &closed_form::Cfg) {
    let GraphCensus {
        vertices,
        edges,
        nic_ports,
        leaf_ports,
        spine_ports,
        nvlink,
        crossbars,
    } = graph_census(cfg);
    let max_degree = 72.max(8 * cfg.d()).max(8 * cfg.ports());
    for line in [
        "Graph: design".to_owned(),
        format!("  Vertices: {vertices}"),
        format!("  Edges: {edges}"),
        format!("  ComputeNic: {nic_ports}"),
        format!("  LeafPort: {leaf_ports}"),
        format!("  SpinePort: {spine_ports}"),
        format!("  GenericPort: {nvlink}"),
        format!("  NvSwitchPort: {nvlink}"),
        format!("  CrossbarPort: {crossbars}"),
        format!(
            "  0 leaf (Leaf role): switches {}, vertices {}",
            cfg.leaves(),
            leaf_ports + cfg.leaves()
        ),
        format!(
            "  1 spine (Spine role): switches {}, vertices {}",
            cfg.spines(),
            spine_ports + cfg.spines()
        ),
        format!(
            "Reachability: domains {}, compute endpoints {nic_ports}",
            closed_form::PLANES
        ),
        "Degree statistics (exact):".to_owned(),
        "  Min degree: 1".to_owned(),
        format!("  Max degree: {max_degree}"),
        format!("  Avg degree: {:.2}", 2.0 * edges as f64 / vertices as f64),
    ] {
        assert!(
            report.lines().any(|actual| actual == line),
            "missing {line:?}\n{report}"
        );
    }
}

/// RT-ARCH-833 piece R2: `inspect <dir>` of the sealed model of the full 2GW prints the summary
/// document with no flat view: its inventory is computed by multiplication from the rows and the
/// placement counts, and it equals the formulas of the fixture's parameters.
fn inspect_by_formula(
    model: &Path,
    model_id: &str,
    instances: u128,
    missing_archive_evidence: Option<&str>,
) {
    use closed_form::FULL;
    let started = Instant::now();
    let output = saved_model_cli()
        .arg("inspect")
        .arg(model)
        .output()
        .unwrap();
    eprintln!(
        "cli_step hyperscale_2gw_inspect seconds={:.2}",
        started.elapsed().as_secs_f64()
    );
    assert!(
        output.status.success(),
        "{}{}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["format"], "computwin.model.v1");
    assert_eq!(document["model_id"], model_id);
    assert_eq!(document["instances"].as_u64().unwrap() as u128, instances);
    assert!(document.get("expansion_budget").is_none());
    assert!(document["graph"].is_null(), "the 2GW has no graph");
    let definitions = document["terms"]["definitions"].as_object().unwrap();
    assert_eq!(
        document["terms"]["count"].as_u64(),
        Some(definitions.len() as u64)
    );
    let placements: u128 = definitions
        .values()
        .map(|term| {
            term["placements"]
                .as_str()
                .unwrap()
                .parse::<u128>()
                .unwrap()
        })
        .sum();
    assert_eq!(placements, instances + 1, "the census includes the root");
    match missing_archive_evidence {
        None => assert_eq!(
            document["producer_facts"]["hierarchy_context"],
            serde_json::json!({"$ref": "#/terms"}),
            "{}",
            document["producer_facts_unavailable"]["hierarchy_context"]
        ),
        Some(reason) => {
            assert!(document["producer_facts"]
                .get("hierarchy_context")
                .is_none());
            assert_eq!(
                document["producer_facts_unavailable"]["hierarchy_context"],
                reason
            );
        }
    }
    assert!(definitions.values().any(|term| term["placements"]
        .as_str()
        .unwrap()
        .parse::<u128>()
        .unwrap()
        > 1));
    assert_eq!(document["checks"].as_array().unwrap().len(), 6);
    assert!(!document["sources"].as_array().unwrap().is_empty());
    // By formula of the parameters (HALLS, ROWS_PER_HALL, RACKS_PER_ROW, ...), computed by
    // multiplication from the rows and the placement counts: no flat view of 34.9 million
    // instances is built.
    for (table, want) in formulas::gw2(&FULL) {
        assert_eq!(
            document["inventory"][table].as_u64().map(u128::from),
            Some(want),
            "{table}"
        );
    }
    // The route tables of a design with panels are not counted by multiplication.
    assert!(document["inventory_not_counted"]["connections"].is_string());
}

/// The independent GraphIR policy charges one baseline visit to each vertex,
/// strand and required pair before it considers any switch removals.
fn check_n_minus_1_work_limit(report: &serde_json::Value, cfg: &closed_form::Cfg) {
    use serde_json::json;

    const CHECK: &str = "graph.fabric_only_n_minus_1_resilience";
    const MAX_WORK: u128 = 50_000_000;
    let graph = graph_census(cfg);
    let members = cfg.nodes() as u128;
    let required_pairs = closed_form::PLANES as u128 * members * (members - 1) / 2;
    let work = graph.vertices as u128 + graph.edges as u128 + required_pairs;
    assert!(work > MAX_WORK);
    assert_eq!(report["format"], "computwin.validate-json/v1");
    assert_eq!(report["passed"], false);
    assert_eq!(
        report["authority"],
        json!({
            "policy": "diagnostic_review",
            "evidence_level": "diagnostic_only",
            "policy_satisfied": true,
        })
    );
    assert_eq!(report["display_filter"], json!([CHECK]));
    assert_eq!(report["summary"]["total"], 7);
    assert_eq!(report["summary"]["failed_errors"], 1);
    assert_eq!(
        report["checks"],
        json!([{
            "check_name": CHECK,
            "passed": false,
            "severity": "error",
            "stage": "graph",
            "message": format!(
                "exact fabric-only N-1 work estimate {work} exceeds the opt-in limit {MAX_WORK}"
            ),
            "details": {
                "estimated_work": work.to_string(),
                "max_estimated_work": MAX_WORK,
                "switches": null,
                "sampled": false,
            },
        }])
    );
}

/// RT-ARCH-814 step 7v: `validate <dir>` of the sealed model of the full 2GW.
fn validates_and_refuses_tampering(model: &Path, scratch: &Path) {
    // The re-derivation from the sources builds the model again (a full build): it runs beside
    // the other cases.
    let rederivation = KillOnDrop(Some(
        cli()
            .arg("validate")
            .arg(model)
            .args([
                "--sources",
                "tests/fixtures/verilog/hyperscale-2gw/design.json",
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    ));
    let started = Instant::now();
    // The report is what the command prints on stdout; the log lines of `RUST_LOG` go to stderr.
    let (passed, words, _log) = validate_split(model, &[]);
    assert!(passed, "{words}");
    for row in [
        "graph.full_mesh_reachability",
        "graph.fabric_only_reachability",
        "graph.no_partitions",
        "graph.no_bridges",
        "graph.uniform_degree",
        "verify.CableLengthFeasibility",
    ] {
        assert_eq!(
            words
                .lines()
                .filter(|line| line.split_whitespace().nth(1) == Some(row))
                .count(),
            1,
            "{row}: {words}"
        );
    }
    assert!(!words.contains("validate.rederivation"), "{words}");
    assert!(
        words.contains(
            "Authority: policy=diagnostic_review, evidence_level=diagnostic_only, \
             policy_satisfied=true\n"
        ),
        "{words}"
    );
    assert!(
        words.contains("Result: PASS (3 passed, 1 info, 2 warnings, 0 errors) in "),
        "{words}"
    );
    // The same rows as JSON.
    let (passed, json, log) = validate_split(model, &["--format", "json"]);
    assert!(passed, "{json}\n{log}");
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    // RT-ARCH-871: the size of the report, to the real stderr (libtest captures
    // `eprintln!`).
    {
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(
            stderr,
            "cli_step hyperscale_2gw_validate_json bytes={} lines={}",
            json.len(),
            json.lines().count()
        );
    }
    assert_eq!(report["passed"], true);
    let checks = report["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 6);
    let row = |name| {
        checks
            .iter()
            .find(|check| check["check_name"] == name)
            .unwrap()
    };
    let bridges = row("graph.no_bridges");
    assert_eq!(bridges["details"]["fabric_cable_bridges"], 0);
    assert_eq!(
        bridges["details"]["endpoint_attachment_cable_bridges"],
        serde_json::json!(closed_form::FULL.node_lanes())
    );
    assert_eq!(bridges["details"]["shared_risk_segments"], 11_059_200);
    assert_eq!(row("graph.uniform_degree")["passed"], true);
    let planes = closed_form::PLANES;
    let members = closed_form::FULL.node_lanes() / planes;
    let mut names: Vec<_> = (0..planes)
        .map(|plane| format!("DC%3Aplane{plane}"))
        .collect();
    names.sort_unstable();
    let sample: Vec<_> = names
        .iter()
        .take(6)
        .map(|name| format!("{name}: {members} NICs"))
        .collect();
    assert_eq!(row("graph.full_mesh_reachability")["passed"], true);
    assert_eq!(
        row("graph.full_mesh_reachability")["message"],
        format!(
            "all members reach each other within {planes} declared domain(s): {}, and {} more",
            sample.join(", "),
            planes - sample.len()
        )
    );
    assert_eq!(row("graph.fabric_only_reachability")["passed"], true);
    assert_eq!(
        row("graph.fabric_only_reachability")["message"],
        format!(
            "all NIC pairs are reachable through usable fabric paths within {planes} declared domain(s): {}, and {} more",
            sample.join(", "),
            planes - sample.len()
        )
    );
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    // Opt-in computation honors the exact GraphIR work limit on the sealed
    // model. An ordinary name filter selects stored rows.
    let (passed, json, log) = validate_split(
        model,
        &[
            "--checks",
            "graph.fabric_only_n_minus_1_resilience",
            "--format",
            "json",
        ],
    );
    assert!(!passed, "{json}\n{log}");
    let report = serde_json::from_str(&json).unwrap_or_else(|err| panic!("{err}: {json}\n{log}"));
    check_n_minus_1_work_limit(&report, &closed_form::FULL);
    let (passed, words) = validate(model, &["--checks", "graph.no_bridges"]);
    assert!(passed, "{words}");
    assert_eq!(
        words
            .lines()
            .filter(|line| line.contains("graph.") && !line.contains("Display filter"))
            .count(),
        1,
        "{words}"
    );
    // Tampering, each on a copy of the one built directory.
    let case = |name: &str| {
        let copy = scratch.join(name);
        copy_dir(model, &copy);
        copy
    };
    // A work-limit refusal still verifies producer findings outside the display filter.
    let forged = case("forged-report");
    let file = forged.join("model.sqlite");
    let rows = rusqlite::Connection::open(&file)
        .unwrap()
        .execute(
            "UPDATE validation SET result=json_set(result,'$.message','altered')
             WHERE json_extract(result,'$.check_name')='graph.uniform_degree'",
            [],
        )
        .unwrap();
    assert_eq!(rows, 1);
    let seal = fabric_engine::model_store::physical::seal(&file).unwrap();
    std::fs::write(
        forged.join("trust/model.sqlite.json"),
        seal.to_json().unwrap(),
    )
    .unwrap();
    let (passed, words) = validate(
        &forged,
        &["--checks", "graph.fabric_only_n_minus_1_resilience"],
    );
    assert!(
        !passed
            && words.contains(
                "the stored report row graph.uniform_degree differs from the independently recomputed finding"
            ),
        "{words}"
    );
    // Changing a cable row changes the identity of the entire installation.
    let changed_row = case("changed-row");
    let modified = rusqlite::Connection::open(changed_row.join("model.sqlite"))
        .unwrap()
        .execute(
            "UPDATE physical_fact SET value=json_set(value,'$.cell',-1)
             WHERE (term,collection,key)=(SELECT term,collection,key FROM physical_fact
               WHERE collection='cables' ORDER BY term,key LIMIT 1)",
            [],
        )
        .unwrap();
    assert_eq!(modified, 1);
    // Unsealed, the file digest notices first.
    let (passed, words) = validate(&changed_row, &[]);
    assert!(
        !passed && words.contains("system model integrity mismatch"),
        "{words}"
    );
    edit_json(
        &changed_row.join("trust/model.sqlite.json"),
        "sha256",
        sha256_of(&changed_row.join("model.sqlite")).into(),
    );
    let (passed, words) = validate(&changed_row, &[]);
    assert!(
        !passed && words.contains("system model integrity mismatch"),
        "{words}"
    );
    // V2: a seal that names another model.
    let changed_seal = case("changed-seal");
    edit_json(
        &changed_seal.join("trust/model.sqlite.json"),
        "model_id",
        format!("sha256:{}", "0".repeat(64)).into(),
    );
    let (passed, words) = validate(&changed_seal, &[]);
    assert!(
        !passed && words.contains("system model integrity mismatch"),
        "{words}"
    );
    // V2: no seal at all.
    let no_seal = case("no-seal");
    std::fs::remove_file(no_seal.join("trust/model.sqlite.json")).unwrap();
    let (passed, words) = validate(&no_seal, &[]);
    assert!(
        !passed && words.contains("no model integrity seal"),
        "{words}"
    );
    // V4: an authority record that claims checked evidence the model cannot show.
    let claimed = case("claimed-authority");
    edit_json(
        &claimed.join("trust/authority.json"),
        "evidence_level",
        "checked".into(),
    );
    let (passed, words) = validate(&claimed, &[]);
    assert!(
        !passed
            && words.contains(
                "graph metadata claims checked evidence but the native certificate did not re-derive"
            ),
        "{words}"
    );
    eprintln!(
        "cli_step hyperscale_2gw_validate_cases seconds={:.2}",
        started.elapsed().as_secs_f64()
    );
    // V5: the same sources give the same model and the same rows.
    let rederived = rederivation.finish();
    let words = text(&rederived.stdout);
    assert!(
        rederived.status.success(),
        "{words}\n{}",
        text(&rederived.stderr)
    );
    assert!(!words.contains("validate.rederivation"), "{words}");
    assert!(
        words.contains("Result: PASS (3 passed, 1 info, 2 warnings, 0 errors) in "),
        "{words}"
    );
    eprintln!(
        "cli_step hyperscale_2gw_validate_sources seconds={:.2}",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn stage_timing_is_quiet_unless_asked() {
    let scratch = tempfile::tempdir().unwrap();
    let design = "examples/designs/minimal-leaf-spine/design.json";
    let manifest = if root().join(design).is_file() {
        design
    } else {
        "examples/designs/minimal-leaf-spine/design.v"
    };
    let quiet = cli()
        .env_remove("COMPUTWIN_STAGE_TIMING")
        .args(["build", manifest, "-o"])
        .arg(scratch.path().join("quiet.graph"))
        .output()
        .unwrap();
    assert!(quiet.status.success(), "{}", text(&quiet.stderr));
    assert!(
        !text(&quiet.stderr).contains("stage_timing "),
        "{}",
        text(&quiet.stderr)
    );
    assert!(!text(&quiet.stdout).contains("stage_timing "));
    let loud = cli()
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .args(["build", manifest, "-o"])
        .arg(scratch.path().join("loud.graph"))
        .output()
        .unwrap();
    assert!(loud.status.success(), "{}", text(&loud.stderr));
    let lines = text(&loud.stderr)
        .lines()
        .filter(|line| line.starts_with("stage_timing "))
        .count();
    assert!(lines >= 1, "{}", text(&loud.stderr));
}

#[test]
fn the_engine_handoff_accepts_one_exact_receipt_with_libtest_progress() {
    let model_id = "a".repeat(64);
    let digest = "b".repeat(64);
    let receipt = format!("verified CLI 2GW handoff: sha256:{model_id} {digest}");
    let progress = format!("test {} ... ", full_2gw_handoff::ENGINE_TEST);
    let captured = format!("running 1 test\n{progress}{receipt}\nok\n");
    assert!(has_exact_engine_receipt(&captured, &receipt));
    assert!(has_exact_engine_receipt(&format!("{receipt}\n"), &receipt));

    let wrong_model = captured.replace(&model_id, &"c".repeat(64));
    let wrong_digest = captured.replace(&digest, &"c".repeat(64));
    let suffix = format!("{progress}{receipt} ok\n");
    let duplicate = format!("{captured}{receipt}\n");
    let conflicting = format!("{captured}{wrong_digest}");
    let unexpected_test = format!("test unrelated ... {receipt}\n");
    let missing = format!("{progress}ok\n");
    for stdout in [
        wrong_model,
        wrong_digest,
        suffix,
        duplicate,
        conflicting,
        unexpected_test,
        missing,
    ] {
        assert!(!has_exact_engine_receipt(&stdout, &receipt), "{stdout}");
    }
}

#[test]
fn a_verified_cli_2gw_handoff_matches_the_independent_engine_seal() {
    use fabric_engine::model_store;

    let cfg = closed_form::Cfg {
        halls: 1,
        floors: 1,
        spine_halls: 1,
        ..REDUCED_VIEW
    };
    let scratch = tempfile::tempdir().unwrap();
    let scratch = scratch.path();
    let source = scratch.join("source");
    let manifest = stage_reduced_2gw_source(&source, &cfg);
    let snapshot = || -> Vec<_> {
        entries(&source)
            .into_iter()
            .map(|path| source.join(path))
            .filter(|path| path.is_file())
            .map(|path| (sha256_of(&path), path))
            .collect()
    };
    let before = snapshot();
    let engine_archive = scratch.join("oracle.graph");
    let flat_before = model_store::flat_expansions_on_this_thread();
    let built_engine = model_store::physical::build_archive(
        &manifest,
        &engine_archive,
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    assert_eq!(
        model_store::flat_expansions_on_this_thread(),
        flat_before,
        "no flat expansion at build_archive"
    );
    assert_eq!(built_engine.checks.report.checks().len(), 6);
    let engine_path = engine_archive.join("model.sqlite");
    let engine_seal = built_engine.seal;

    let graph = scratch.join("cli.graph");
    let result = cli()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", text(&result.stderr));
    assert_eq!(snapshot(), before);
    let cli_path = graph.join("model.sqlite");
    let cli_seal = full_2gw_handoff::verify_again(&engine_path, &engine_seal, &graph).unwrap();
    let engine_db = model_store::physical::open_sealed(&engine_path, &engine_seal).unwrap();
    let engine_stored = model_store::physical::load_primary(&engine_db).unwrap();
    let physical = model_store::physical::open_sealed(&cli_path, &cli_seal).unwrap();
    let verified = model_store::physical::load_primary(&physical).unwrap();
    assert_eq!(engine_stored.checks, verified.checks);

    let again = scratch.join("again.graph");
    let run = cli()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&again)
        .output()
        .unwrap();
    assert!(run.status.success(), "{}", text(&run.stderr));
    let second = full_2gw_handoff::verify_again(&engine_path, &engine_seal, &again).unwrap();
    assert_eq!(second, cli_seal);
    assert_eq!(sha256_of(&again.join("model.sqlite")), sha256_of(&cli_path));

    // A stale, internally valid model has its own seal and must still be refused.
    let stale = scratch.join("stale.graph");
    std::fs::create_dir_all(stale.join("trust")).unwrap();
    let stale_path = stale.join("model.sqlite");
    std::fs::copy(&engine_path, &stale_path).unwrap();
    rusqlite::Connection::open(&stale_path)
        .unwrap()
        .execute("update compiler set version = version || '-stale'", [])
        .unwrap();
    let stale_seal = model_store::physical::seal(&stale_path).unwrap();
    std::fs::write(
        stale.join("trust/model.sqlite.json"),
        stale_seal.to_json().unwrap(),
    )
    .unwrap();
    assert!(
        full_2gw_handoff::verify_again(&engine_path, &engine_seal, &stale)
            .unwrap_err()
            .to_string()
            .contains("model id differs")
    );

    // The physical file identity includes its SQLite schema cookie.
    let reencoded = scratch.join("reencoded.graph");
    std::fs::create_dir_all(reencoded.join("trust")).unwrap();
    let reencoded_path = reencoded.join("model.sqlite");
    std::fs::copy(&engine_path, &reencoded_path).unwrap();
    rusqlite::Connection::open(&reencoded_path)
        .unwrap()
        .pragma_update(None, "schema_version", 42)
        .unwrap();
    let reencoded_seal = model_store::physical::seal(&reencoded_path).unwrap();
    std::fs::write(
        reencoded.join("trust/model.sqlite.json"),
        reencoded_seal.to_json().unwrap(),
    )
    .unwrap();
    let mismatch =
        full_2gw_handoff::verify_again(&engine_path, &engine_seal, &reencoded).unwrap_err();
    assert!(
        mismatch.to_string().contains("model id differs"),
        "{mismatch:#}"
    );

    // The physical file identity includes its schema cookie. Changing a finding
    // and resealing the changed file must also fail the independent comparison.
    let changed_path = again.join("model.sqlite");
    rusqlite::Connection::open(&changed_path)
        .unwrap()
        .execute(
            "update validation set result=json_set(result, '$.message', 'forged') where position=0",
            [],
        )
        .unwrap();
    let changed = model_store::physical::seal(&changed_path).unwrap();
    assert_ne!(changed.model_id, cli_seal.model_id);
    std::fs::write(
        again.join("trust/model.sqlite.json"),
        changed.to_json().unwrap(),
    )
    .unwrap();
    let error = full_2gw_handoff::verify_again(&engine_path, &engine_seal, &again).unwrap_err();
    assert!(
        format!("{error:#}").contains("handoff report differs"),
        "{error:#}"
    );

    // A copied expected seal cannot authenticate these changed bytes.
    std::fs::copy(
        graph.join("trust/model.sqlite.json"),
        stale.join("trust/model.sqlite.json"),
    )
    .unwrap();
    let mismatch = full_2gw_handoff::verify_again(&engine_path, &engine_seal, &stale).unwrap_err();
    assert!(
        format!("{mismatch:#}").contains("integrity mismatch"),
        "{mismatch:#}"
    );
}
