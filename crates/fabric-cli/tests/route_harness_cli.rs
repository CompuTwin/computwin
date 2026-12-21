//! RT-ARCH-796: `computwin route` checks routed copper against the links that
//! must connect, and runs only a router the user installed.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn board() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/route/small.dsn")
}

fn computwin(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .env_remove("COMPUTWIN_FREEROUTING_JAR")
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Write a job for `nets` on a copy of the board; returns (dir, board, job).
fn make_job(nets: &[&str], budgets: &[&str]) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("board.dsn");
    std::fs::copy(board(), &copy).unwrap();
    let job = dir.path().join("job.json");
    let mut args = vec![
        "route".to_owned(),
        "job".to_owned(),
        copy.display().to_string(),
        "-o".to_owned(),
        job.display().to_string(),
    ];
    for net in nets {
        args.extend(["--net".to_owned(), (*net).to_owned()]);
    }
    for budget in budgets {
        args.extend(["--budget".to_owned(), (*budget).to_owned()]);
    }
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let output = computwin(&args);
    assert!(output.status.success(), "{}", text(&output));
    (dir, copy, job)
}

fn check(job: &Path, board: &Path) -> Output {
    computwin(&[
        "route",
        "check",
        &job.display().to_string(),
        &board.display().to_string(),
    ])
}

#[test]
fn routed_link_within_budget_passes_and_lengths_are_readable() {
    let (_dir, board, job) = make_job(&["SIG"], &["SIG=4mm"]);
    let json = std::fs::read_to_string(&job).unwrap();
    assert!(json.contains("\"max\": \"4 mm\""), "{json}");
    let output = check(&job, &board);
    assert!(output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("Links: 1 passed, 0 failed, 0 unassessed"));
}

#[test]
fn over_budget_and_open_links_fail_with_reasons() {
    let (_dir, board, job) = make_job(&["SIG"], &["SIG=3.99mm"]);
    let output = check(&job, &board);
    assert!(!output.status.success());
    assert!(
        text(&output).contains("SIG is 4 mm, over its 3.99 mm budget"),
        "{}",
        text(&output)
    );
    let (_dir, board, job) = make_job(&["GND"], &[]);
    let output = check(&job, &board);
    assert!(!output.status.success());
    assert!(text(&output).contains("GND is open"), "{}", text(&output));
}

fn site_to_die() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/site-to-die")
}

/// Build the reference design and write the routed board `edit` of its own
/// board; returns (dir, built graph, board, job made from that board).
fn design_and_board(
    edit: impl Fn(String) -> String,
) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("graph");
    let built = computwin(&[
        "build",
        &site_to_die().join("design.json").display().to_string(),
        "-o",
        &graph.display().to_string(),
    ]);
    assert!(built.status.success(), "{}", text(&built));
    let board = dir.path().join("board.dsn");
    let original = std::fs::read_to_string(site_to_die().join("board/st-board.dsn")).unwrap();
    std::fs::write(&board, edit(original)).unwrap();
    let job = dir.path().join("job.json");
    let made = computwin(&[
        "route",
        "job",
        &board.display().to_string(),
        "-o",
        &job.display().to_string(),
    ]);
    assert!(made.status.success(), "{}", text(&made));
    (dir, graph, board, job)
}

fn check_against_design(job: &Path, board: &Path, graph: &Path) -> (bool, String) {
    let output = computwin(&[
        "route",
        "check",
        &job.display().to_string(),
        &board.display().to_string(),
        "--design",
        &graph.display().to_string(),
    ]);
    (output.status.success(), text(&output))
}

const RX_WIRE: &str =
    "    (wire (path F.Cu 200  6500 -3000  11000 -3000)(net RX_CAP_CAGE)(type normal))\n";
const RX_NET: &str = "    (net RX_CAP_CAGE (pins C1-b1 J1-host_rx))\n";

fn without(text: &str, part: &str) -> String {
    assert!(text.contains(part), "the board no longer has {part:?}");
    text.replace(part, "")
}

#[test]
fn the_design_board_matches_its_own_routed_copper() {
    let (_dir, graph, board, job) = design_and_board(|b| b);
    let (ok, out) = check_against_design(&job, &board, &graph);
    assert!(ok, "{out}");
    assert!(out.contains("Desired links: 4"), "{out}");
    assert!(
        out.contains("Missing: 0") && out.contains("Unexpected: 0"),
        "{out}"
    );
}

#[test]
fn a_design_link_the_copper_lacks_is_missing_and_names_the_board_net() {
    let (_dir, graph, board, job) = design_and_board(|b| without(&b, RX_WIRE));
    let (ok, out) = check_against_design(&job, &board, &graph);
    assert!(!ok, "{out}");
    assert!(out.contains("Reconciliation Plan"), "{out}");
    assert!(
        out.lines().any(|l| l.contains("[MISSING]")
            && l.contains("C1-b1")
            && l.contains("J1-host_rx")
            && l.contains("RX_CAP_CAGE")),
        "{out}"
    );
}

#[test]
fn a_netlist_that_omits_the_design_link_still_reports_it_missing() {
    // The board's own netlist no longer has the net, and the copper no longer
    // makes the link: the job made from that netlist has nothing to say, and
    // the design still does.
    let (_dir, graph, board, job) = design_and_board(|b| without(&without(&b, RX_WIRE), RX_NET));
    let (ok, out) = check_against_design(&job, &board, &graph);
    assert!(!ok, "{out}");
    assert!(
        out.contains("Links: 3 passed, 0 failed, 0 unassessed"),
        "{out}"
    );
    assert!(
        out.lines()
            .any(|l| l.contains("[MISSING]") && l.contains("C1-b1") && l.contains("J1-host_rx")),
        "{out}"
    );
}

#[test]
fn a_netlist_that_invents_a_net_cannot_make_a_missing_link_pass() {
    // The copper is gone; the netlist declares the same pins under another
    // name. Declaring a net joins nothing.
    let (_dir, graph, board, job) = design_and_board(|b| {
        without(&b, RX_WIRE).replace(
            "(net RX_CAP_CAGE (pins C1-b1 J1-host_rx))",
            "(net INVENTED (pins C1-b1 J1-host_rx))",
        )
    });
    let (ok, out) = check_against_design(&job, &board, &graph);
    assert!(!ok, "{out}");
    assert!(
        out.lines()
            .any(|l| l.contains("[MISSING]") && l.contains("C1-b1") && l.contains("J1-host_rx")),
        "{out}"
    );
    assert!(out.contains("Missing: 1"), "{out}");
}

#[test]
fn copper_joining_pins_the_design_does_not_connect_is_unexpected() {
    // A track from the package's B2 ball down to its B1 ball joins two nets
    // of the design, whatever the netlist says.
    let (_dir, graph, board, job) = design_and_board(|b| {
        b.replace(
            "  )\n)",
            "    (wire (path F.Cu 200  1000 -1000  1000 -3000)(net TX_PKG_CAP)(type normal))\n  )\n)",
        )
    });
    let (ok, out) = check_against_design(&job, &board, &graph);
    assert!(!ok, "{out}");
    assert!(out.lines().any(|l| l.contains("[UNEXPECTED]")), "{out}");
}

#[test]
fn a_board_changed_after_the_job_is_unassessed_never_passed() {
    let (_dir, board, job) = make_job(&["SIG"], &["SIG=4mm"]);
    let mut changed = std::fs::read_to_string(&board).unwrap();
    changed.push('\n');
    std::fs::write(&board, changed).unwrap();
    let output = check(&job, &board);
    assert!(!output.status.success());
    assert!(
        text(&output).contains("0 passed, 0 failed, 1 unassessed"),
        "{}",
        text(&output)
    );
}

#[test]
fn a_missing_router_fails_clearly_and_nothing_is_bundled() {
    let (dir, board, job) = make_job(&["SIG"], &[]);
    let output = computwin(&[
        "route",
        "run",
        &job.display().to_string(),
        &board.display().to_string(),
        "--freerouting-jar",
        "/missing/freerouting.jar",
        "-o",
        &dir.path().join("run").display().to_string(),
    ]);
    assert!(!output.status.success());
    assert!(
        text(&output).contains("does not bundle Freerouting"),
        "{}",
        text(&output)
    );
}

#[test]
fn route_lint_with_session_ignores_ripped_up_normal_wires() {
    let dir = tempfile::tempdir().unwrap();
    let dsn_path = dir.path().join("boxed.dsn");
    let ses_path = dir.path().join("ripped.ses");
    // R1-1 (GND) at (500, -1000) um is boxed in by a normal SIG wire in the DSN,
    // which the router ripped up (omitted) in the SES.
    let dsn = std::fs::read_to_string(board()).unwrap();
    let dsn = dsn
        .replace(
            "  (structure\n",
            "  (structure\n    (rule (width 200) (clearance 200))\n",
        )
        .replace(
            "  (wiring\n",
            "  (wiring\n    (wire (path F.Cu 200  -200 -100  1200 -100  1200 -1900  -200 -1900  -200 -100)(net SIG)(type normal))\n",
        );
    std::fs::write(&dsn_path, dsn).unwrap();
    std::fs::write(
        &ses_path,
        "(session boxed.dsn\n  (base_design boxed.dsn)\n  (routes\n    (resolution um 10)\n    (network_out\n    )\n  )\n)\n",
    )
    .unwrap();

    let without_ses = computwin(&["route", "lint", &dsn_path.display().to_string()]);
    assert!(!without_ses.status.success(), "{}", text(&without_ses));
    assert!(
        text(&without_ses).contains("Blocked R1-1"),
        "{}",
        text(&without_ses)
    );

    let with_ses = computwin(&[
        "route",
        "lint",
        &dsn_path.display().to_string(),
        "--session",
        &ses_path.display().to_string(),
    ]);
    assert!(with_ses.status.success(), "{}", text(&with_ses));
    assert!(
        text(&with_ses).contains("Pins with no exit: 0"),
        "{}",
        text(&with_ses)
    );
}

#[test]
fn route_check_design_matches_hyphenated_reference_designators() {
    let dir = tempfile::tempdir().unwrap();
    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let dst = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &dst);
            } else {
                std::fs::copy(entry.path(), dst).unwrap();
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for rel in [
        "examples/designs/site-to-die",
        "libraries",
        "specifications",
    ] {
        copy_tree(&root.join(rel), &dir.path().join(rel));
    }
    let design_dir = dir.path().join("examples/designs/site-to-die");
    let tcl_path = design_dir.join("constraints.tcl");
    let tcl = std::fs::read_to_string(&tcl_path)
        .unwrap()
        .replace(
            "RT_REFERENCE_DESIGNATOR U1 ",
            "RT_REFERENCE_DESIGNATOR U1-A ",
        )
        .replace(
            "RT_REFERENCE_DESIGNATOR J1 ",
            "RT_REFERENCE_DESIGNATOR J-USB ",
        );
    std::fs::write(&tcl_path, tcl).unwrap();

    let board_path = dir.path().join("board.dsn");
    let dsn = std::fs::read_to_string(design_dir.join("board/st-board.dsn"))
        .unwrap()
        .replace("U1-", "U1-A-")
        .replace("(place U1 ", "(place U1-A ")
        .replace("J1-", "J-USB-")
        .replace("(place J1 ", "(place J-USB ");
    std::fs::write(&board_path, dsn).unwrap();

    let graph = dir.path().join("graph");
    let built = computwin(&[
        "build",
        &design_dir.join("design.json").display().to_string(),
        "-o",
        &graph.display().to_string(),
    ]);
    assert!(built.status.success(), "{}", text(&built));
    let job_path = dir.path().join("job.json");
    let made = computwin(&[
        "route",
        "job",
        &board_path.display().to_string(),
        "-o",
        &job_path.display().to_string(),
    ]);
    assert!(made.status.success(), "{}", text(&made));

    let (ok, out) = check_against_design(&job_path, &board_path, &graph);
    assert!(ok, "{out}");
    assert!(out.contains("Desired links: 4"), "{out}");
    assert!(
        out.contains("Missing: 0") && out.contains("Unexpected: 0"),
        "{out}"
    );
}
