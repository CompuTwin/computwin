//! RT-ARCH-808 sixth first-use trial (findings on `validate --checks list`, the elaborator
//! remedy, the `init` preflight, `simulate --fail-vertex` and the `build` hint). Every test reads
//! only what the commands print and runs in an empty working directory.
use std::{
    path::Path,
    process::{Command, Output},
};

fn command(cwd: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command
        .args(args)
        .current_dir(cwd)
        .env_remove("RUST_LOG")
        .env_remove("COMPUTWIN_SHARE");
    command
}

fn run(cwd: &Path, args: &[&str]) -> Output {
    command(cwd, args).output().unwrap()
}

fn ok(cwd: &Path, args: &[&str]) -> String {
    let output = run(cwd, args);
    assert!(
        output.status.success(),
        "{args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn template_graph(cwd: &Path) {
    ok(cwd, &["init", "cluster", "--template", "dual-rack-power"]);
    ok(cwd, &["build", "cluster/design.v", "-o", "cluster.graph"]);
}

/// Finding 1: the check list needs no elaborator and no design file.
#[test]
fn checks_list_prints_the_names_without_the_elaborator() {
    let cwd = tempfile::tempdir().unwrap();
    let output = command(
        cwd.path(),
        &["validate", "no-such-design.v", "--checks", "list"],
    )
    .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
    .output()
    .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("Valid check names"), "{stdout}");
    assert!(stdout.contains("  graph.no_bridges\n"), "{stdout}");
    assert!(
        stdout.contains("graph.fabric_only_n_minus_1_resilience"),
        "{stdout}"
    );
}

/// Finding 2: the remedy states the version, the override and where the install script is (the
/// path-or-source-repository choice is unit-tested beside the code).
#[test]
fn the_elaborator_error_serves_a_binary_only_user() {
    let cwd = tempfile::tempdir().unwrap();
    ok(cwd.path(), &["init", "d"]);
    let validate = || {
        let mut cli = command(cwd.path(), &["validate", "d/design.v"]);
        cli.env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys");
        cli
    };
    let native = validate()
        .env("COMPUTWIN_FRONTEND", "native")
        .output()
        .unwrap();
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    let output = validate()
        .env("COMPUTWIN_FRONTEND", "yosys")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("computwin needs exactly Yosys 0.70"),
        "{stderr}"
    );
    assert!(
        stderr.contains("set COMPUTWIN_YOSYS to its path"),
        "{stderr}"
    );
    // This binary runs from a checkout, so the script is given by full path.
    assert!(
        stderr.contains("python3.12 /") && stderr.contains("tools/verilog/install.py --output DIR"),
        "{stderr}"
    );
}

/// Finding 3: `init` still succeeds but warns, before `Next:`, when the elaborator is unusable.
#[test]
fn init_warns_about_a_missing_elaborator_before_next() {
    let cwd = tempfile::tempdir().unwrap();
    let output = command(cwd.path(), &["init", "d"])
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let warning = stdout
        .find("Warning: the Verilog elaborator is not usable")
        .expect(&stdout);
    let next = stdout.find("Next:").expect(&stdout);
    assert!(warning < next, "{stdout}");
    assert!(stdout.contains("COMPUTWIN_YOSYS"), "{stdout}");
    assert!(cwd.path().join("d/design.v").is_file());
    // With a working elaborator there is no warning.
    let fine = ok(cwd.path(), &["init", "e"]);
    assert!(!fine.contains("Warning"), "{fine}");
}

/// Finding 4: a failed switch is the failed part, not a device that lost its own ports, and a
/// failure that cuts nothing off says so first.
#[test]
fn a_failed_switch_leads_with_the_verdict_and_is_not_listed_as_lost() {
    let cwd = tempfile::tempdir().unwrap();
    template_graph(cwd.path());
    let text = ok(
        cwd.path(),
        &[
            "simulate",
            "cluster.graph",
            "--fail-vertex",
            "racks[0]/rack/tor_a",
        ],
    );
    let verdict = "  No device is cut off: 4 device(s) lost redundancy and stay connected.";
    assert_eq!(text.lines().nth(1).unwrap(), verdict, "{text}");
    assert!(
        text.contains("  Failed part: racks[0]/rack/tor_a (not counted in the lists below).\n"),
        "{text}"
    );
    assert!(!text.contains("racks[0]/rack/tor_a: lost"), "{text}");
    assert!(
        text.contains("racks[0]/rack/servers[0]/server: lost nic0; still has nic1"),
        "{text}"
    );
    assert!(text.contains("Lost required in-domain pairs"), "{text}");
    // A failure that does cut a device off keeps the counted result line. The template is
    // dual-fed throughout, so leave racks[0]/rack/tor_a's second input out of the power_b domain:
    // the model then sees that switch fed by feed A only.
    let constraints = cwd.path().join("cluster/constraints.tcl");
    let tcl = std::fs::read_to_string(&constraints).unwrap();
    let marker = "        foreach tor {a b} {\n";
    assert!(tcl.contains(marker), "{tcl}");
    let single_fed = tcl.replace(
        marker,
        "        foreach tor {a b} {\n            if {$r == 0 && $tor eq {a} && $bit == 1} continue\n",
    );
    std::fs::write(&constraints, single_fed).unwrap();
    ok(
        cwd.path(),
        &["build", "cluster/design.v", "-o", "single-fed.graph"],
    );
    let feed = ok(
        cwd.path(),
        &["simulate", "single-fed.graph", "--fail-vertex", "feed_a"],
    );
    assert!(
        feed.contains("  Result: 1 device(s) cut off, 11 device(s) lost"),
        "{feed}"
    );
    assert!(feed.contains("racks[0]/rack/tor_a"), "{feed}");
    assert!(!feed.contains("No device is cut off"), "{feed}");
}

/// Finding 5: `build` ends with the design then artifacts hint, and it runs as printed.
#[test]
fn build_ends_with_the_design_then_artifacts_hint() {
    let cwd = tempfile::tempdir().unwrap();
    ok(
        cwd.path(),
        &["init", "cluster", "--template", "dual-rack-power"],
    );

    let graph = "sealed [cluster].graph";
    let built = ok(cwd.path(), &["build", "cluster/design.v", "-o", graph]);
    let model = cwd.path().join(graph);
    assert!(model.join("model.sqlite").is_file(), "{built}");
    assert!(!model.join("meta.json").exists(), "{built}");
    std::fs::remove_dir_all(cwd.path().join("cluster")).unwrap();

    let next = built.rsplit("Next:").next().expect(&built);
    assert!(next.contains("design 'sealed [cluster].graph'"), "{built}");
    assert!(
        next.find("design 'sealed").unwrap() < next.find("' artifacts").unwrap(),
        "{built}"
    );
    for line in next
        .lines()
        .filter(|line| line.trim_start().starts_with('\''))
    {
        let output = Command::new("sh")
            .args(["-c", line.trim()])
            .current_dir(cwd.path())
            .env("COMPUTWIN_YOSYS", cwd.path().join("disabled-yosys"))
            .env_remove("COMPUTWIN_SHARE")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{line}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let artifacts = cwd.path().join("fabric.workspace/artifacts");
    assert_eq!(
        std::fs::read_to_string(artifacts.join("cable_schedule.csv"))
            .unwrap()
            .lines()
            .count(),
        53
    );
    assert!(artifacts.join("bom.csv").is_file());
}
