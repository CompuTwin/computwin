//! In-process tests of `simulate`, `route --design` and the opt-in resilience check on a sealed
//! term model (RT-ARCH-833 piece R4b).
//!
//! The law: within its bound a term project gives each reader what the flat project of the same
//! design gives. The commands print to the process's standard output, so each run is a child of
//! this test binary (`law_child`, run with `--nocapture`) whose output between two marker lines is
//! the output compared, byte for byte.
use crate::cli::ValidateFormat;
use crate::cmd::{cmd_simulate, cmd_validate, AuthorityPolicy};
use crate::term_graph::{MODEL_FILE, SEAL_FILE};
use anyhow::Result;
use fabric_analysis::RoutingPolicy;
use fabric_graph::NodeType;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[allow(dead_code)]
#[path = "../../fabric-engine/tests/support/hyperscale_closed_form.rs"]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-engine/tests/support/hyperscale_inventory.rs"]
mod formulas;
mod forwarding;

/// Small designs that build both ways.
const SMALL: [&str; 3] = [
    "lane-shuffle-800g",
    "striped-row-800g",
    "lane-shuffle-two-stage",
];

const BEGIN: &str = "<<<r4b-output>>>";
const END_OK: &str = "<<<r4b-ok>>>";
const END_ERR: &str = "<<<r4b-error>>>";

fn design(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(name)
        .join("design.v")
}

fn term_project(design: &Path) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("out.graph");
    crate::cmd::cmd_build(
        design,
        &output,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    (root, output)
}

fn physical_project(design: &Path) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("out.graph");
    crate::snapshot_compiler::build_archive(design, &output, Default::default(), false).unwrap();
    (root, output)
}

#[test]
fn mixed_simulation_validates_the_tier_without_materializing_the_model() {
    let (_root, project) = term_project(&design("lane-shuffle-800g"));
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let error = cmd_simulate(
        Some(project.join(MODEL_FILE)),
        None,
        Vec::new(),
        Some("unknown".to_owned()),
        Vec::new(),
        Some("".to_owned()),
        1,
        RoutingPolicy::Any,
        false,
        false,
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("Invalid tier"), "{error:#}");
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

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

fn words<T>(result: Result<T>) -> String {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(error) => format!("{error:#}"),
    }
}

/// What one command printed and how it ended: `Ok(output)` or `Err(output and the error words)`.
type Ran = std::result::Result<String, String>;

/// The one place that lists what is not compared, and why. A simulation prints its wall time as
/// `  Time: 0.00s`. The `Result:` line of `validate` carries the wall time and the totals of the
/// report, and the report of a term model has one more warning row than the flat project's: the
/// row that says its checks were decided at build and are not recomputed (`validate.rederivation`,
/// a fact about the saved form). The rows above the line are compared as printed; of the line,
/// the verdict and what follows the time. Route reconciliation prints its generation timestamp;
/// all of the modeled and observed differences are compared.
fn comparable(output: &str) -> String {
    output
        .lines()
        .filter(|line| !line.starts_with("  Time: ") && !line.starts_with("  Generated: "))
        .map(|line| match line.strip_prefix("Result: ") {
            Some(rest) => {
                let (verdict, _) = rest.split_once(' ').unwrap_or((rest, ""));
                let after = rest.split_once("ms").map_or("", |(_, after)| after);
                format!("Result: {verdict}{after}")
            }
            None => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Run the command a spec names in a child of this test binary and return its output.
fn run_child(spec: &Value) -> Ran {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    if spec["source_free"] == json!(true) {
        command.env("COMPUTWIN_YOSYS", "/no-authoring-tool-for-simulation");
    }
    if spec["no_graph_load"] == json!(true) {
        command.env("COMPUTWIN_STAGE_TIMING", "1");
    }
    let output = command
        .args([
            "--exact",
            "term_simulate_tests::law_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("R4B_CHILD", spec.to_string())
        .env_remove("RUST_LOG")
        .output()
        .unwrap();
    if spec["no_graph_load"] == json!(true) {
        let stages = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stages.contains("A2C_PROFILE model_store_graph:"),
            "the command loaded the model's graph rows:\n{stages}"
        );
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let (_, from) = text.split_once(&format!("{BEGIN}\n")).unwrap_or_else(|| {
        panic!(
            "no output of the child:\n{text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    if let Some((printed, _)) = from.split_once(END_OK) {
        Ok(comparable(printed))
    } else if let Some((printed, error)) = from.split_once(END_ERR) {
        Err(format!(
            "{}\nERROR {}",
            comparable(printed),
            error.lines().next().unwrap_or_default().trim()
        ))
    } else {
        panic!("the child did not finish:\n{text}")
    }
}

/// The two runs are equal, or the lines that differ are shown.
fn assert_same(got: &Ran, want: &Ran, context: &str) {
    if got == want {
        return;
    }
    let text = |ran: &Ran| match ran {
        Ok(text) => format!("OK\n{text}"),
        Err(text) => format!("ERR\n{text}"),
    };
    let (got, want) = (text(got), text(want));
    let (got, want): (Vec<&str>, Vec<&str>) = (got.lines().collect(), want.lines().collect());
    let mut shown = String::new();
    for i in 0..got.len().max(want.len()) {
        let (g, w) = (got.get(i).copied(), want.get(i).copied());
        if g != w {
            shown.push_str(&format!("term: {g:?}\nflat: {w:?}\n"));
        }
    }
    panic!("{context}: the term project differs from the flat project:\n{shown}");
}

/// The child: runs when `R4B_CHILD` names a command, does nothing otherwise.
#[test]
fn law_child() {
    let Ok(spec) = std::env::var("R4B_CHILD") else {
        return;
    };
    let spec: Value = serde_json::from_str(&spec).unwrap();
    let strings = |key: &str| -> Vec<String> {
        spec[key]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|item| item.as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let dir = PathBuf::from(spec["dir"].as_str().unwrap());
    println!("{BEGIN}");
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let graph_lowerings = fabric_engine::graph_lowerings_in_process();
    let result = match spec["command"].as_str().unwrap() {
        "simulate" => cmd_simulate(
            Some(dir),
            None,
            strings("fail_cable"),
            spec["fail_vertex"].as_str().map(str::to_owned),
            strings("fail_scope"),
            spec["find_critical"].as_str().map(str::to_owned),
            spec["max_critical"].as_u64().unwrap_or(10) as usize,
            match spec["routing"].as_str() {
                Some("valley-free") => RoutingPolicy::ValleyFree,
                _ => RoutingPolicy::Any,
            },
            spec["verbose"].as_bool().unwrap_or(false),
            false,
        ),
        "simulate_oracle" => crate::cmd::cmd_simulate_graph_oracle(
            &dir,
            strings("fail_cable"),
            spec["fail_vertex"].as_str().map(str::to_owned),
            strings("fail_scope"),
            spec["find_critical"].as_str().map(str::to_owned),
            spec["max_critical"].as_u64().unwrap_or(10) as usize,
            match spec["routing"].as_str() {
                Some("valley-free") => RoutingPolicy::ValleyFree,
                _ => RoutingPolicy::Any,
            },
            spec["verbose"].as_bool().unwrap_or(false),
        ),
        "validate" => cmd_validate(
            &dir,
            spec["checks"].as_str().map(str::to_owned),
            &[],
            ValidateFormat::Text,
            None,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
            None,
        ),
        "validate_oracle" => crate::cmd::cmd_validate_graph_oracle(
            &dir,
            spec["checks"].as_str(),
            &[],
            ValidateFormat::Text,
            AuthorityPolicy::DiagnosticReview,
        ),
        "route" => {
            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            let result = crate::route::run(crate::route::RouteAction::Check {
                job: PathBuf::from(spec["job"].as_str().unwrap()),
                board: PathBuf::from(spec["board"].as_str().unwrap()),
                session: None,
                design: Some(dir),
                on_board: spec["on_board"].as_str().map(str::to_owned),
                output: None,
            });
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before,
                "route check expanded the model flat",
            );
            result
        }
        other => panic!("{other}"),
    };
    if spec["source_free"] == json!(true) {
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
    if spec["no_graphir"] == json!(true) {
        assert_eq!(
            fabric_engine::graph_lowerings_in_process(),
            graph_lowerings,
            "the command lowered an instance-enumerated GraphIR"
        );
    }
    match result {
        Ok(()) => println!("{END_OK}"),
        Err(error) => println!("{END_ERR} {error:#}"),
    }
}

fn simulate(dir: &Path, modes: Value) -> Ran {
    let mut spec = modes;
    spec["command"] = json!("simulate");
    spec["dir"] = json!(dir);
    run_child(&spec)
}

fn simulate_oracle(dir: &Path, modes: Value) -> Ran {
    let mut spec = modes;
    spec["command"] = json!("simulate_oracle");
    spec["dir"] = json!(dir);
    spec["source_free"] = json!(false);
    spec["no_graphir"] = json!(false);
    spec["no_graph_load"] = json!(false);
    run_child(&spec)
}

/// The modes of `simulate` for a design, chosen from its derived query graph: a cable, a vertex,
/// the scopes (each device and the paths above it, a passive part's face where the design has one),
/// the critical search of every tier, both routing policies.
fn modes_of(name: &str, term: &Path) -> Vec<(String, Value)> {
    let (_graph_dir, graph) = crate::term_graph_tests::query_graph(term);
    let cables = graph.cable_names();
    assert!(!cables.is_empty(), "{name}: no named cable");
    let device_of = |kind: &dyn Fn(NodeType) -> bool| -> Option<String> {
        graph
            .vertices()
            .find(|vertex| kind(vertex.node_type()))
            .and_then(|vertex| {
                vertex
                    .path()
                    .rsplit_once('/')
                    .map(|(device, _)| device.to_owned())
            })
    };
    let switch = device_of(&|kind| kind != NodeType::ComputeNic).expect("a switch");
    let nic = device_of(&|kind| kind == NodeType::ComputeNic).expect("a compute device");
    let mut scopes = Vec::new();
    for device in [&switch, &nic] {
        let mut path = String::new();
        for part in device.split('/') {
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(part);
            scopes.push(path.clone());
        }
    }
    // The faces of a passive part and a cable, where the design has them.
    scopes.extend(
        [
            "plane/eor/slots[0]/part",
            "plane/eor/slots[0]/part,plane/eor/slots[1]/part",
            "plane/cassettes[1]/tray/slots[2]/cassette",
            "plane/eor/slots[1]/trunks[2]/trunk",
            "plane/halls[1]",
        ]
        .iter()
        .flat_map(|scope| scope.split(',').map(str::to_owned).collect::<Vec<_>>()),
    );
    let mut modes = vec![
        (
            "fail-cable".to_owned(),
            json!({"fail_cable": [cables[0]], "verbose": true}),
        ),
        (
            "fail-two-cables".to_owned(),
            json!({"fail_cable": [cables[0], cables[cables.len() / 2]]}),
        ),
        ("fail-vertex".to_owned(), json!({"fail_vertex": switch})),
        (
            "fail-nic-vertex".to_owned(),
            json!({"fail_vertex": nic, "routing": "valley-free"}),
        ),
    ];
    for scope in &scopes {
        modes.push(("fail-scope".to_owned(), json!({"fail_scope": [scope]})));
    }
    modes.push((
        "fail-two-scopes".to_owned(),
        json!({"fail_scope": ["plane/eor/slots[0]/part", "plane/eor/slots[1]/part"]}),
    ));
    for tier in ["compute", "leaf", "spine", "core"] {
        for routing in ["any", "valley-free"] {
            modes.push((
                format!("find-critical-{tier}-{routing}"),
                json!({"find_critical": tier, "max_critical": 3, "routing": routing}),
            ));
        }
    }
    modes
}

#[test]
fn simulate_gives_what_it_gives_on_the_flat_project() {
    let mut succeeded = std::collections::BTreeMap::<String, usize>::new();
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        assert!(crate::term_graph::is_sealed_term_model(&term));
        for (mode, spec) in modes_of(name, &term) {
            let (want, got) = (simulate_oracle(&term, spec.clone()), simulate(&term, spec));
            assert_same(&got, &want, &format!("{name} {mode}"));
            if want.is_ok() {
                *succeeded.entry(mode).or_default() += 1;
            }
        }
    }
    // Every kind of run was compared on a run that succeeded, not on two identical refusals.
    for mode in [
        "fail-cable",
        "fail-two-cables",
        "fail-vertex",
        "fail-nic-vertex",
        "fail-scope",
        "fail-two-scopes",
        "find-critical-leaf-any",
        "find-critical-compute-valley-free",
    ] {
        assert!(succeeded.get(mode).copied().unwrap_or(0) > 0, "{mode}");
    }
}

fn validate(dir: &Path, checks: &str) -> Ran {
    run_child(&json!({"command": "validate", "dir": dir, "checks": checks}))
}

fn validate_oracle(dir: &Path, checks: &str) -> Ran {
    run_child(&json!({"command": "validate_oracle", "dir": dir, "checks": checks}))
}

fn route_check(dir: &Path, on_board: Option<&str>) -> Ran {
    let work = tempfile::tempdir().unwrap();
    let board = work.path().join("board.dsn");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/route/small.dsn"),
        &board,
    )
    .unwrap();
    route_check_with_board(dir, &board, vec!["SIG".to_owned()], on_board)
}

fn route_check_with_board(
    dir: &Path,
    board: &Path,
    nets: Vec<String>,
    on_board: Option<&str>,
) -> Ran {
    let work = tempfile::tempdir().unwrap();
    let job = work.path().join("job.json");
    crate::route::run(crate::route::RouteAction::Job {
        board: board.to_owned(),
        nets,
        budgets: Vec::new(),
        output: job.clone(),
    })
    .unwrap();
    run_child(&json!({
        "no_graph_load": crate::term_graph::is_sealed_term_model(dir) || dir.file_name().is_some_and(|name| name == MODEL_FILE),
        "command": "route", "dir": dir, "job": job, "board": board,
        "on_board": on_board, "source_free": true,
    }))
}

const N1: &str = "graph.fabric_only_n_minus_1_resilience";
const PER_NIC: &str = "graph.fabric_only_n_minus_1_per_nic_resilience";

#[test]
fn the_opt_in_check_reports_what_it_reports_on_the_flat_project() {
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        for checks in [
            N1.to_owned(),
            PER_NIC.to_owned(),
            format!("graph.no_bridges,{N1},{PER_NIC}"),
            format!("{PER_NIC},{N1}"),
        ] {
            let (want, got) = (validate_oracle(&term, &checks), validate(&term, &checks));
            assert_same(&got, &want, &format!("{name} {checks}"));
            // Each of these designs fails the opt-in check: the rows compared are failing rows.
            assert!(want.is_err(), "{name} {checks}");
        }
    }
}

#[test]
fn route_design_gives_what_it_gives_on_the_flat_project() {
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        for on_board in [None, Some("plane/board")] {
            let (want, got) = (
                route_check(&term.join(MODEL_FILE), on_board),
                route_check(&term, on_board),
            );
            assert_same(&got, &want, &format!("{name} {on_board:?}"));
            let (_over_root, over) = physical_project(&design(name));
            assert_same(
                &route_check(&over, on_board),
                &want,
                &format!("{name} over {on_board:?}"),
            );
            let said = want.unwrap_err();
            assert!(
                said.contains(match on_board {
                    None => "the design has no board conductor between parts with an RT_REFERENCE_DESIGNATOR",
                    Some(_) => "the design designates no board links on plane/board",
                }),
                "{said}"
            );
        }
    }
}

/// Read-only scratch copies of the pinned downstream designs. Compare the CLI
/// result after discarding the staged source, including both forms of the saved input.
#[test]
#[ignore = "requires the pinned esp32_cube scratch fixtures"]
fn source_free_esp32_scratch_route_checks_match_flat() {
    for key in [
        "xiao-v2",
        "xiao-v1-pico",
        "nanodc",
        "mark1-square",
        "mark1-row",
    ] {
        let source = crate::ports_term_tests::minimal::external(key);
        let (_term_root, saved) = term_project(&source.design);
        drop(source);
        for board in [None, Some("missing-board")] {
            let expected = route_check(&saved, board);
            assert_same(&route_check(&saved.join(MODEL_FILE), board), &expected, key);
        }
    }
}

/// The authored routed board and the same board with its receive trace open.
/// Reopen only the SQLite and seal after dropping the staged Verilog and Tcl.
#[test]
fn route_check_compares_saved_board_copper_without_sources() {
    let source = design("site-to-die");
    let staged = tempfile::tempdir().unwrap();
    copy_dir(source.parent().unwrap(), staged.path());
    let authored = staged.path().join("design.v");
    let (_term_root, sealed) = term_project(&authored);
    assert!(sealed.join(MODEL_FILE).is_file() && sealed.join(SEAL_FILE).is_file());
    assert!(!sealed.join("meta.json").exists());
    let copper = std::fs::read_to_string(staged.path().join("board/st-board.dsn")).unwrap();
    let receive =
        "    (wire (path F.Cu 200  6500 -3000  11000 -3000)(net RX_CAP_CAGE)(type normal))\n";
    assert_eq!(copper.matches(receive).count(), 1);
    drop(staged);
    let routed = tempfile::tempdir().unwrap();
    let board = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board";
    for (opened, dsn) in [(false, copper.clone()), (true, copper.replace(receive, ""))] {
        let input = routed.path().join("board.dsn");
        std::fs::write(&input, dsn).unwrap();
        let explicit = route_check_with_board(&sealed, &input, Vec::new(), Some(board));
        for selector in [None, Some(board)] {
            let saved = route_check_with_board(&sealed, &input, Vec::new(), selector);
            assert_same(
                &saved,
                &explicit,
                &format!("open={opened} board={selector:?}"),
            );
            let file =
                route_check_with_board(&sealed.join(MODEL_FILE), &input, Vec::new(), selector);
            assert_same(
                &file,
                &explicit,
                &format!("SQLite file: open={opened} board={selector:?}"),
            );
            if opened {
                let report = saved.unwrap_err();
                assert!(report.contains("[MISSING]"), "{report}");
                assert!(report.contains("Link C1-b1 → J1-host_rx exists in design but not observed (board net RX_CAP_CAGE)"), "{report}");
                assert!(
                    report.contains("Links: 3 passed, 1 failed, 0 unassessed"),
                    "{report}"
                );
            } else {
                let report = saved.unwrap();
                assert!(report.contains("Matched: 4\n  Missing: 0"), "{report}");
                assert!(
                    report.contains("Links: 4 passed, 0 failed, 0 unassessed"),
                    "{report}"
                );
            }
        }
    }
}

/// The ambiguity words of `route check --design` name the first boards in depth-first order
/// (RT-ARCH-1035): the flat fabric lists its conductors sorted by spelling, so on twelve boards
/// the flat track must still say `racks[2]` before `racks[10]`. The design is staged at test
/// time from `site-to-die`: its devices and board placed twelve times, a designator on each
/// board's parts, instead of two racks.
#[test]
fn the_flat_track_names_boards_in_depth_first_order() {
    let source = design("site-to-die");
    let source = source.parent().unwrap();
    let staged = tempfile::tempdir().unwrap();
    copy_dir(source, staged.path());
    let text = std::fs::read_to_string(source.join("design.v")).unwrap();
    let devices = &text[..text.find("// ---- Rack:").unwrap()];
    // Twelve racks of one node each, in two groups of six on two UPSs (a UPS has ten outputs).
    let top = r#"
(* rt_spec = "site-to-die.rack.v1" *)
module st_shelf(input wire ac, inout wire up, inout wire down);
    wire node_ac, tor_ac, nic, usb;
    wire [2:0] pdu_out, p;
    st_pdu pdu(.feed(ac), .out0(pdu_out[0]), .out1(pdu_out[1]), .out2(pdu_out[2]));
    st_tor tor(.p(p), .ac(tor_ac));
    st_cord tor_cord(.a(pdu_out[2]), .b(tor_ac));
    st_node node(.ac(node_ac), .nic(nic), .usb(usb));
    st_cord node_cord(.a(pdu_out[0]), .b(node_ac));
    st_fiber nic_to_tor(.a(nic), .b(p[0]));
    assign up = p[2];
    assign down = p[1];
endmodule
(* rt_spec = "site-to-die.row.v1" *)
module st_row12(input wire [11:0] ac);
    wire [11:0] up, down;
    genvar r;
    for (r = 0; r < 12; r = r + 1) begin : racks
        st_shelf rack(.ac(ac[r]), .up(up[r]), .down(down[r]));
    end
    for (r = 0; r < 11; r = r + 1) begin : links
        st_fiber #(.LENGTH_MM(6000)) rack_to_rack(.a(up[r]), .b(down[r+1]));
    end
endmodule
(* rt_spec = "site-to-die.hall.v1" *)
module st_hall12(input wire [11:0] ac);
    wire [11:0] row_ac;
    st_row12 row(.ac(row_ac));
    genvar i;
    for (i = 0; i < 12; i = i + 1) begin : feeds
        st_cord_c19 #(.LENGTH_MM(3000)) ups_to_pdu(.a(ac[i]), .b(row_ac[i]));
    end
endmodule
(* rt_spec = "site-to-die.site.v1" *)
module st_site12;
    wire [11:0] out;
    genvar u;
    for (u = 0; u < 6; u = u + 1) begin : ups_group
        wire feed_out, ups_feed;
        st_feed feed(.out(feed_out));
        st_cord_utility #(.LENGTH_MM(2000)) utility(.a(feed_out), .b(ups_feed));
        st_ups ups(.feed(ups_feed), .out0(out[2*u]), .out1(out[2*u+1]));
    end
    st_hall12 hall(.ac(out));
endmodule
module design;
    st_site12 SITE();
endmodule
"#;
    std::fs::write(staged.path().join("design.v"), format!("{devices}\n{top}")).unwrap();
    std::fs::write(
        staged.path().join("constraints.tcl"),
        "create_network_domain data\n\
         set nics {}\n\
         for {set i 0} {$i < 12} {incr i} {\n    \
             lappend nics {*}[get_pins [format {SITE/hall/row/racks[%d]/rack/node/nic} $i]]\n    \
             create_network_domain [format {recovery_%d} $i]\n    \
             set usb [get_pins [format {SITE/hall/row/racks[%d]/rack/node/usb} $i]]\n    \
             foreach pin {tck tms tdi tdo} {\n        \
                 lappend usb {*}[get_pins [format {SITE/hall/row/racks[%d]/rack/node/board/pkg/die/%s} $i $pin]]\n    \
             }\n    \
             set_property RT_REACHABILITY_TERMINALS $usb [get_domains [format {recovery_%d} $i]]\n    \
             set board [format {SITE/hall/row/racks[%d]/rack/node/board} $i]\n    \
             set_property RT_REFERENCE_DESIGNATOR U1 [get_cells $board/pkg]\n    \
             set_property RT_REFERENCE_DESIGNATOR C1 [get_cells $board/coupling]\n    \
             set_property RT_REFERENCE_DESIGNATOR J1 [get_cells $board/cage]\n\
         }\n\
         set_property RT_REACHABILITY_TERMINALS $nics [get_domains data]\n\
         for {set u 0} {$u < 6} {incr u} {\n    \
             create_network_domain [format {power_%d} $u]\n    \
             set rail [get_pins [format {SITE/ups_group[%d]/feed/out} $u]]\n    \
             lappend rail {*}[get_pins [format {SITE/hall/row/racks[%d]/rack/node/board/pkg/die/vdd} [expr {2*$u}]]]\n    \
             lappend rail {*}[get_pins [format {SITE/hall/row/racks[%d]/rack/node/board/pkg/die/vdd} [expr {2*$u+1}]]]\n    \
             set_property RT_REACHABILITY_TERMINALS $rail [get_domains [format {power_%d} $u]]\n\
         }\n",
    )
    .unwrap();
    let (_root, saved) = term_project(&staged.path().join("design.v"));
    // Depth-first order: the index counts up, so 2 before 10; sorted by spelling it would not.
    let first: Vec<String> = (0..8)
        .map(|i| format!("SITE/hall/row/racks[{i}]/rack/node/board"))
        .collect();
    let said = route_check(&saved, None).unwrap_err();
    assert!(
        said.contains(&format!(
            "the design designates board links on 12 boards (first 8: {}, ...); name one with --on-board",
            first.join(", ")
        )),
        "{said}"
    );
    assert_eq!(
        route_check(&saved.join(MODEL_FILE), None).unwrap_err(),
        said
    );
}

/// Keep the board-pads traces, parts, reachability domains, placement constraints and deliberate
/// no-connects. Place it 13 times, with designated parts on 12 of those boards; one has a different
/// printed resistor designator. The route checker must find these differences after reopen.
#[test]
fn both_tracks_select_designated_boards_in_depth_first_order() {
    use std::fmt::Write;

    let source = design("board-pads");
    let source = source.parent().unwrap();
    let staged = tempfile::tempdir().unwrap();
    copy_dir(source, staged.path());
    let design_v = staged.path().join("design.v");
    let text = std::fs::read_to_string(&design_v).unwrap();
    let repeated = r#"module design;
        genvar i;
        for (i = 0; i < 13; i = i + 1) begin : boards
            bp_node node();
        end
    endmodule
    (* rt_spec="bp.node.v1" *)
    module bp_node;
        bp_board board();
    endmodule"#;
    std::fs::write(
        &design_v,
        text.replace("module design;\n  bp_board board();\nendmodule", repeated),
    )
    .unwrap();
    // In board-pads the board itself is the owning device. Nest its unchanged copper in a
    // board component below an owning device so that every copy scopes its own designators.
    let specs_path = staged.path().join("specifications.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&specs_path).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let mut node = components
        .iter()
        .find(|p| p["id"] == "bp.board.v1")
        .unwrap()
        .clone();
    components
        .iter_mut()
        .find(|p| p["id"] == "bp.board.v1")
        .unwrap()["kind"] = json!("board");
    node["id"] = json!("bp.node.v1");
    components.push(node);
    std::fs::write(specs_path, specs.to_string()).unwrap();
    let original = std::fs::read_to_string(source.join("constraints.tcl")).unwrap();
    let (domains, board) = original.split_once("current_block bp_board {").unwrap();
    // The enclosing node now owns this board. Scope its copper and physical
    // parts once there; the reachability domains below retain per-copy names.
    let physical = board
        .trim()
        .strip_suffix('}')
        .unwrap()
        .replace("[get_cells ", "[get_cells board/")
        .replace("[get_pins {", "[get_pins {board/");
    let mut constraints = format!("current_block bp_node {{{physical}}}\n");
    for i in 0..13 {
        let board = format!("boards[{i}]/node/board");
        constraints.push_str(
            &domains
                .replace("net_", &format!("b{i}_net_"))
                .replace("board/", &format!("{board}/")),
        );
        if i == 12 {
            continue;
        }
        for (part, name) in [
            ("U1", "U1"),
            ("C1", "C1"),
            ("C2", "C2"),
            ("R1", if i == 10 { "R9" } else { "R1" }),
            ("N_SIG", "N1"),
            ("N_GND", "N2"),
            ("N_VCC", "N3"),
        ] {
            writeln!(
                constraints,
                "set_property RT_REFERENCE_DESIGNATOR {name} [get_cells {{{board}/{part}}}]",
            )
            .unwrap();
        }
    }
    std::fs::write(staged.path().join("constraints.tcl"), constraints).unwrap();
    let (_term_root, term) = physical_project(&design_v);
    let (_built_root, built) = term_project(&design_v);
    let first = (0..8)
        .map(|i| format!("boards[{i}]/node/board"))
        .collect::<Vec<_>>();
    let ambiguity = route_check(&built, None).unwrap_err();
    assert!(
        ambiguity.contains(&format!(
            "the design designates board links on 12 boards (first 8: {}, ...)",
            first.join(", ")
        )),
        "{ambiguity}"
    );
    let selected = route_check(&built, Some("boards[10]/node/board")).unwrap_err();
    assert!(selected.contains("R9-1"), "{selected}");
    assert_equivalent_boards_reuse_inventory(&design_v, &physical, &domains);
    drop(staged);
    for on_board in [
        None,
        Some("boards[10]/node/board"),
        Some("boards[2]/node/board"),
        Some("boards[12]/node/board"),
    ] {
        assert_same(
            &route_check(&term, on_board),
            &route_check(&built.join(MODEL_FILE), on_board),
            &format!("{on_board:?}"),
        );
    }
}

/// Keep every placed board identical: the board count scales with copies, and the
/// number of local inventories opened stays fixed. Removing the context memo changes it.
fn assert_equivalent_boards_reuse_inventory(design: &Path, physical: &str, domains: &str) {
    let source = std::fs::read_to_string(design).unwrap();
    assert_eq!(source.matches("i < 13").count(), 1);
    let mut reads = Vec::new();
    for copies in [2, 13] {
        std::fs::write(design, source.replace("i < 13", &format!("i < {copies}"))).unwrap();
        let mut constraints = format!("current_block bp_node {{{physical}}}\n");
        for i in 0..copies {
            let board = format!("boards[{i}]/node/board");
            constraints.push_str(
                &domains
                    .replace("net_", &format!("b{i}_net_"))
                    .replace("board/", &format!("{board}/")),
            );
        }
        constraints.push_str(&format!(
            r#"
for {{set i 0}} {{$i < {copies}}} {{incr i}} {{
    set board [format {{boards[%d]/node/board}} $i]
    set_property RT_REFERENCE_DESIGNATOR U1 [get_cells $board/U1]
    set_property RT_REFERENCE_DESIGNATOR N1 [get_cells $board/N_SIG]
}}
"#
        ));
        std::fs::write(design.with_file_name("constraints.tcl"), constraints).unwrap();
        let (_root, saved) = physical_project(design);
        let (boards, scanned) = crate::route::TermDesign::count_inventory_reads(&saved).unwrap();
        assert_eq!(boards, copies);
        assert!(scanned > 0);
        reads.push(scanned);
    }
    assert_eq!(
        reads[0], reads[1],
        "equal board contexts were re-read per placement"
    );
}

fn seal_of(dir: &Path) -> fabric_engine::model_store::Seal {
    fabric_engine::model_store::Seal::from_json(&std::fs::read(dir.join(SEAL_FILE)).unwrap())
        .unwrap()
}

fn simulate_in_process(dir: &Path, cable: Option<&str>, vertex: Option<&str>) -> Result<()> {
    cmd_simulate(
        Some(dir.to_path_buf()),
        None,
        cable.map(str::to_owned).into_iter().collect(),
        vertex.map(str::to_owned),
        Vec::new(),
        None,
        1,
        RoutingPolicy::Any,
        false,
        false,
    )
}

#[test]
fn saved_named_cable_cut_counts_the_inferred_global_nic_domain() {
    let authored = tempfile::tempdir().unwrap();
    let project = "examples/designs/minimal-leaf-spine";
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source_dir = authored.path().join(project);
    copy_dir(&root.join(project), &source_dir);
    for input in [
        "libraries/devices/fabric.v",
        "libraries/topologies/leaf_spine.v",
        "specifications/illustrative.json",
    ] {
        let copied = authored.path().join(input);
        std::fs::create_dir_all(copied.parent().unwrap()).unwrap();
        std::fs::copy(root.join(input), copied).unwrap();
    }
    let source = source_dir.join("design.v");
    let (_root, term) = term_project(&source);
    let (_bounded_root, bounded) = term_project(&source);
    let specification = authored.path().join("specifications/illustrative.json");
    let mut facts: Value = serde_json::from_slice(&std::fs::read(&specification).unwrap()).unwrap();
    for part in facts["components"].as_array_mut().unwrap() {
        match part["id"].as_str() {
            Some("illustrative.leaf16.v1") => part["switch_tier"] = json!("spine"),
            Some("illustrative.spine16.v1") => part["switch_tier"] = json!("leaf"),
            _ => {}
        }
    }
    std::fs::write(specification, serde_json::to_vec(&facts).unwrap()).unwrap();
    let (_reversed_dir, reversed) = term_project(&source);
    authored.close().unwrap();
    assert!(!source.is_file());
    assert!(!term.join("meta.json").is_file());
    let stored =
        fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal_of(&term)).unwrap();
    assert!(stored.instances > 1);
    assert_eq!(stored.graph.row_count("tg_domain"), 0);

    let request = json!({
        "fail_cable": ["hosts[0]/first_leaf/cable"],
        "verbose": true,
        "source_free": true,
    });
    let expected = simulate_oracle(&term, request.clone());
    let answer = expected.as_ref().unwrap();
    assert!(answer.contains("Result: 1 device(s) cut off"), "{answer}");
    assert!(answer.contains("hosts[0]/server: nic0"), "{answer}");
    assert!(
        answer.contains("Lost required in-domain pairs (routing: any): 7"),
        "{answer}"
    );
    assert_same(&simulate(&term, request), &expected, "inferred NIC domain");
    let ranked = json!({
        "fail_scope": ["hosts[0]/first_leaf/cable"],
        "routing": "valley-free",
        "source_free": true,
    });
    let reference = simulate_oracle(&term, ranked.clone()).unwrap();
    assert!(reference.contains("Lost required in-domain pairs (routing: valley-free): 7"));
    for input in [&bounded, &term, &term.join(MODEL_FILE)] {
        assert_same(
            &simulate(input, ranked.clone()),
            &Ok(reference.clone()),
            "inferred ranked domain",
        );
    }
    for (saved, failed, leaf_loss, spine_loss) in [(&term, 7, 22, 16), (&reversed, 3, 6, 0)] {
        for (vertex, lost, incident) in [
            ("hosts[0]/server/nic0", 0, failed),
            ("hosts[0]/server", 0, failed),
            ("leaf_a#crossbar", leaf_loss, 0),
            ("spine", spine_loss, 0),
        ] {
            let request = json!({"routing":"valley-free", "fail_vertex":vertex, "source_free":true, "verbose":true});
            let independent = simulate_oracle(saved, request.clone()).unwrap();
            assert!(
                independent.contains(&format!(
                    "Lost required in-domain pairs (routing: valley-free): {lost}"
                )),
                "{independent}"
            );
            assert!(
                independent.contains(&format!(
                    "Required pairs lost with the failed vertex: {incident} ("
                )),
                "{independent}"
            );
            for input in [saved, &saved.join(MODEL_FILE)] {
                assert_same(
                    &simulate(input, request.clone()),
                    &Ok(independent.clone()),
                    vertex,
                );
            }
        }
        let mixed = json!({"routing":"valley-free", "fail_vertex":"hosts[0]/server/nic0", "fail_cable":["hosts[0]/first_leaf/cable"], "source_free":true, "verbose":true});
        let independent = simulate_oracle(saved, mixed.clone()).unwrap();
        for input in [saved, &saved.join(MODEL_FILE)] {
            assert_same(
                &simulate(input, mixed.clone()),
                &Ok(independent.clone()),
                "independent cable and vertex actions",
            );
        }
    }
    let partial = simulate_oracle(&reversed, ranked.clone()).unwrap();
    assert!(
        partial.contains("Lost required in-domain pairs (routing: valley-free): 3"),
        "{partial}"
    );
    let (_graph_dir, graph) = crate::term_graph_tests::query_graph(&reversed);
    let uplinks: Vec<_> = graph
        .cable_names()
        .into_iter()
        .filter(|name| name.starts_with("fabric/"))
        .collect();
    assert_eq!(uplinks.len(), 8);
    // All eight hosts share the ordinary spine. One redundant uplink leaves the
    // fabric connected; cutting all eight separates the two four-host groups.
    let mut ordinary_cuts = Vec::new();
    for (cables, loss) in [(&uplinks[..1], 0), (&uplinks[..], 16)] {
        for option in ["fail_scope", "fail_cable"] {
            let mut request =
                json!({"routing": "valley-free", "source_free": true, "verbose": true});
            request[option] = json!(cables);
            let expected = simulate_oracle(&term, request.clone()).unwrap();
            assert!(
                expected.contains(&format!(
                    "Lost required in-domain pairs (routing: valley-free): {loss}"
                )),
                "{expected}"
            );
            ordinary_cuts.push((request, expected));
        }
    }
    for (request, expected) in ordinary_cuts {
        for input in [&term, &term.join(MODEL_FILE)] {
            assert_same(
                &simulate(input, request.clone()),
                &Ok(expected.clone()),
                "ordinary uplink cut",
            );
        }
    }

    let mut cases = vec![
        (vec!["hosts[0]/first_leaf/cable".to_owned()], 3),
        (
            vec![
                "hosts[0]/first_leaf/cable".to_owned(),
                "hosts[1]/first_leaf/cable".to_owned(),
            ],
            5,
        ),
        (
            vec![
                "hosts[0]/first_leaf/cable".to_owned(),
                "hosts[4]/second_leaf/cable".to_owned(),
            ],
            6,
        ),
        (uplinks.clone(), 0),
    ];
    let mut mixed = uplinks;
    mixed.push("hosts[0]/first_leaf/cable".to_owned());
    cases.push((mixed, 3));
    for (cables, loss) in cases {
        for option in ["fail_scope", "fail_cable"] {
            let mut request =
                json!({"routing": "valley-free", "source_free": true, "verbose": true});
            request[option] = json!(cables);
            let expected = simulate_oracle(&reversed, request.clone()).unwrap();
            assert!(
                expected.contains(&format!(
                    "Lost required in-domain pairs (routing: valley-free): {loss}"
                )),
                "{expected}"
            );
            for input in [&reversed, &reversed.join(MODEL_FILE)] {
                assert_same(
                    &simulate(input, request.clone()),
                    &Ok(expected.clone()),
                    "inferred ranked cut",
                );
            }
        }
    }
}

#[test]
fn saved_simulate_checks_the_declared_companion_before_selecting_a_reader() {
    let (authored, source) = crate::source_validate_tests::variant("lane-shuffle-800g", |tcl| tcl);
    let (_term_root, term) = term_project(&source);
    drop(authored);
    assert!(!source.is_file());
    assert!(seal_of(&term).graph.is_none());

    let request = json!({
        "fail_cable": ["plane/leaves[0]/hosts[0]/fiber"],
        "verbose": true,
        "source_free": true,
    });
    let expected = simulate_oracle(&term, request.clone());
    assert!(expected
        .as_ref()
        .unwrap()
        .contains("Lost required in-domain pairs (routing: any): 15"));
    for input in [&term, &term.join(MODEL_FILE)] {
        assert_same(
            &simulate(input, request.clone()),
            &expected,
            "saved cable cut",
        );
    }

    std::fs::write(term.join("meta.json"), "{}").unwrap();
    let unexpected = simulate(&term, request.clone()).unwrap_err();
    assert!(
        unexpected.contains("a graph is beside a model whose seal records none"),
        "{unexpected}"
    );

    std::fs::remove_file(term.join(MODEL_FILE)).unwrap();
    let missing_model = simulate(&term, request).unwrap_err();
    assert!(
        missing_model.contains("simulate input has no sealed term model (model.sqlite)"),
        "{missing_model}"
    );
}

fn authored_lane_shuffle() -> (tempfile::TempDir, PathBuf) {
    let authored = tempfile::tempdir().unwrap();
    let source_dir = authored.path().join("examples/designs/lane-shuffle-800g");
    crate::term_graph_tests::copy_dir(design("lane-shuffle-800g").parent().unwrap(), &source_dir);
    let spec = "specifications/configured/lane-shuffle-800g.json";
    let copied_spec = authored.path().join(spec);
    std::fs::create_dir_all(copied_spec.parent().unwrap()).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(spec),
        copied_spec,
    )
    .unwrap();
    let source = source_dir.join("design.v");
    (authored, source)
}

#[test]
fn saved_readers_handle_named_cables_without_expanding_the_model() {
    let (authored, source) = authored_lane_shuffle();
    let (_root, term) = term_project(&source);
    authored.close().unwrap();
    assert!(!source.is_file());
    let stored =
        fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal_of(&term)).unwrap();
    assert!(stored.instances > 5);
    assert!(!term.join("meta.json").is_file());
    assert!(stored.graph.row_count("tg_domain") > 0);
    let mut incomplete = stored.graph.clone();
    incomplete.tamper_rows_mut("tg_domain").clear();
    let missing =
        fabric_engine::term_graph::local_graph::rows_for_physical_cuts(&stored.model, &incomplete)
            .err()
            .expect("a declared domain cannot be inferred after losing its saved members");
    assert!(
        missing
            .to_string()
            .contains("declares reachability domains"),
        "{missing:#}"
    );
    let (_graph_dir, graph) = crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap();
    let cable = graph.cable_names()[0].clone();
    for cables in [vec![cable.clone()], vec![cable.clone(), cable.clone()]] {
        let request = json!({"fail_cable": cables, "verbose": true, "source_free": true});
        let expected = simulate_oracle(&term, request.clone());
        let answer = expected.as_ref().unwrap();
        assert!(answer.contains("Result: 1 device(s) cut off"), "{answer}");
        assert!(
            answer.contains("plane/leaves[0]/hosts[0]/node: nic0"),
            "{answer}"
        );
        assert!(
            answer.contains("Lost required in-domain pairs (routing: any): 15"),
            "{answer}"
        );
        assert!(answer.contains("Lost graph-vertex pairs: 311"), "{answer}");
        assert!(!answer.contains("Failed physical vertices:"), "{answer}");
        assert_same(
            &simulate(&term, request),
            &expected,
            "above-bound physical cable failure",
        );
    }
    let shared = "plane/eor/slots[0]/patches[0]/patch";
    let request = json!({"fail_cable": [shared], "verbose": true, "source_free": true});
    let expected = simulate_oracle(&term, request.clone());
    let answer = expected.as_ref().unwrap();
    assert!(answer.contains("Lost graph-vertex pairs: 0"), "{answer}");
    assert!(
        answer.contains("Global graph components after: 1"),
        "{answer}"
    );
    assert_same(
        &simulate(&term, request),
        &expected,
        "shared physical tray patch",
    );

    // Isolate the other host behind its still-connected leaf port. The second witness is
    // reached inside a detached component and is not incident to any failed cable.
    let mut leaf_cut = vec![cable.clone()];
    leaf_cut.extend(graph.cable_names().into_iter().filter(|name| {
        !name.contains("/hosts[")
            && graph
                .fail_cable_by_name(name)
                .unwrap()
                .edges
                .iter()
                .any(|edge| {
                    graph.edge(edge).unwrap().endpoints().is_some_and(|(a, b)| {
                        [a, b]
                            .iter()
                            .any(|v| v.path().starts_with("plane/leaves[0]/leaf/"))
                    })
                })
    }));
    assert!(leaf_cut.len() > 1, "{leaf_cut:?}");
    let request = json!({"fail_cable": leaf_cut, "verbose": true, "source_free": true});
    let flat_result = simulate_oracle(&term, request.clone()).unwrap();
    let term_result = simulate(&term, request).unwrap();
    assert!(
        flat_result.contains("Result: 2 device(s) cut off"),
        "{flat_result}"
    );
    assert!(
        flat_result.contains("plane/leaves[0]/hosts[1]/node: nic0"),
        "{flat_result}"
    );
    assert_same(
        &Ok(term_result),
        &Ok(flat_result),
        "a lost device behind an intact cable",
    );
    let missing = "absent-cable";
    let diagnostic = words(simulate_in_process(&term, Some(missing), None));
    assert_eq!(
        diagnostic,
        words(crate::cmd::cmd_simulate_graph_oracle(
            &term,
            vec![missing.to_owned()],
            None,
            Vec::new(),
            None,
            1,
            RoutingPolicy::Any,
            false,
        ))
    );
    assert!(diagnostic.contains(missing), "{diagnostic}");
    // `route --design` reads the terms: over the bound it is read all the same (RT-ARCH-1035).
    assert!(crate::route::read_design_model(&term).is_ok());
    for checks in [N1, PER_NIC] {
        let expected = validate_oracle(&term, checks);
        let finding = expected
            .as_ref()
            .expect_err("switch removal must disconnect a host");
        assert!(
            finding.contains("8 of 24 typed switch removals"),
            "{finding}"
        );
        assert_same(&validate(&term, checks), &expected, checks);
    }
}

#[test]
fn source_free_valley_free_cable_failures_match_the_independent_graphir() {
    let (authored, source) = authored_lane_shuffle();
    let manifest = source.with_file_name("design.json");

    let (_term_root, term) = term_project(&source);
    authored.close().unwrap();
    assert!(!source.exists() && !manifest.exists());
    assert!(seal_of(&term).graph.is_none());
    let (mut stored, _) = crate::term_graph::load_for_inspect(&term).unwrap();

    let isolated = ["plane/leaves[0]/hosts[0]/fiber"];
    let redundant = ["plane/eor/slots[0]/patches[0]/patch"];
    let valley = [
        "plane/eor/slots[0]/patches[1]/patch",
        "plane/eor/slots[1]/patches[0]/patch",
    ];
    let cases = [
        (&isolated[..], 15, 15),
        (&redundant[..], 0, 0),
        (&valley[..], 0, 4),
    ];
    let mut references = Vec::new();
    for (cables, any, valley) in cases {
        for verbose in [false, true] {
            let mut request = json!({
                "fail_cable": cables, "verbose": verbose, "source_free": true
            });
            let plain = simulate_oracle(&term, request.clone()).unwrap();
            assert!(
                plain.contains(&format!(
                    "Lost required in-domain pairs (routing: any): {any}"
                )),
                "{plain}",
            );
            request["routing"] = json!("valley-free");
            let expected = simulate_oracle(&term, request.clone()).unwrap();
            assert!(
                expected.contains(&format!(
                    "Lost required in-domain pairs (routing: valley-free): {valley}"
                )),
                "{expected}",
            );
            references.push((request, expected));
        }
    }
    for (request, expected) in references {
        for input in [&term, &term.join(MODEL_FILE)] {
            assert_same(
                &simulate(input, request.clone()),
                &Ok(expected.clone()),
                "source-free valley-free cable failure",
            );
        }
    }

    let missing = json!({
        "fail_cable": ["absent-cable"],
        "routing": "valley-free",
        "source_free": true
    });
    let expected = simulate_oracle(&term, missing.clone());
    assert!(expected.as_ref().unwrap_err().contains("absent-cable"));
    assert_same(&simulate(&term, missing), &expected, "unknown named cable");

    // The content digest may authenticate incomplete authored evidence. Keep
    // the physical domain intact and omit a different member from its list.
    let (_, declaration) = stored
        .model
        .rows
        .iter_mut()
        .find(|(row, _)| row.table == fabric_model::normalized::Table::DomainDecls)
        .unwrap();
    let field = if declaration["members"].is_array() {
        "members"
    } else {
        "own"
    };
    assert_eq!(declaration[field].as_array_mut().unwrap().len(), 16);
    declaration[field].as_array_mut().unwrap().pop().unwrap();
    let refused = format!(
        "{:#}",
        crate::term_simulate::simulate_physical_cuts(
            &stored,
            &[isolated[0].to_owned()],
            &[],
            None,
            RoutingPolicy::ValleyFree,
            false,
            None,
        )
        .unwrap_err()
    );
    assert!(
        refused.contains("the physical graph disagrees with the sealed domain membership counts"),
        "{refused}"
    );
    assert!(
        !refused.contains("Lost required in-domain pairs"),
        "{refused}"
    );
}

#[test]
fn saved_power_cable_failures_name_lost_and_redundant_loads() {
    let source = tempfile::tempdir().unwrap();
    crate::init::run(source.path(), crate::init::Template::DualRackPower).unwrap();
    let design = source.path().join("design.v");
    let (_term_root, term) = term_project(&design);
    let (_current, physical) = physical_project(&design);
    let stored =
        fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal_of(&term)).unwrap();
    let expanded_fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let (_graph_dir, graph) = crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap();
    let oracle = forwarding::Forwarding::new(&graph, &expanded_fabric);
    assert!(!term.join("meta.json").is_file());
    std::fs::remove_file(&design).unwrap();
    std::fs::remove_file(source.path().join("constraints.tcl")).unwrap();
    for failure in [
        vec!["racks[0]/feed_a_cord"],
        vec!["racks[0]/feed_a_cord", "racks[0]/feed_b_cord"],
    ] {
        let request = json!({"fail_cable": failure, "verbose": true, "source_free": true});
        let mut cut = fabric_graph::FailureSet::new();
        for cable in &failure {
            cut.merge(&graph.fail_connection_by_name(cable).unwrap());
        }
        let expected = oracle.report(simulate_oracle(&term, request.clone()), &[cut]);
        let words = expected.as_ref().unwrap();
        // Each severed feed served the four servers and two ToRs of this rack.
        assert!(
            words.contains(&format!(
                "Lost required in-domain pairs (routing: any): {}\n",
                6 * failure.len()
            )),
            "{words}"
        );
        if failure.len() == 1 {
            assert!(words.contains("No device is cut off:"), "{words}");
            assert!(words.contains("lost ac0; still has ac1"), "{words}");
        } else {
            assert!(words.contains("device(s) cut off"), "{words}");
            assert!(words.contains("ac0, ac1"), "{words}");
        }
        for input in [&physical, &term, &term.join(MODEL_FILE)] {
            assert_same(
                &simulate(input, request.clone()),
                &expected,
                "source-fed cable failure",
            );
        }
    }
}

#[test]
fn saved_internal_conductor_failure_matches_flat() {
    let source = design("site-to-die");
    let (_term_root, term) = term_project(&source);
    assert!(!term.join("meta.json").is_file());
    let trace = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/tx_to_cage";
    let external = "SITE/hall/row/rack_to_rack";
    for cuts in [vec![trace], vec![trace, external]] {
        let request = json!({"fail_cable": cuts, "verbose": true, "source_free": true});
        let expected = simulate_oracle(&term, request.clone());
        let answer = expected.as_ref().unwrap();
        assert!(answer.contains("Lost graph-vertex pairs:"), "{answer}");
        assert!(
            answer.contains("Splits a previously connected GraphIR component: true"),
            "{answer}"
        );
        assert_same(
            &simulate(&term, request),
            &expected,
            "source-free internal conductor cut",
        );
    }
}

#[test]
fn saved_simulate_keeps_cable_and_connection_scope_failures_separate() {
    let source = design("site-to-die");
    let authored = tempfile::tempdir().unwrap();
    copy_dir(source.parent().unwrap(), authored.path());
    let source = authored.path().join("design.v");
    let (_term_root, term) = term_project(&source);
    authored.close().unwrap();
    assert!(!source.exists());
    assert!(seal_of(&term).graph.is_none());

    let trace = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/tx_to_cage";
    let external = "SITE/hall/row/rack_to_rack";
    let usb = "SITE/hall/recovery[0]/usb_cable";
    let external_prefix = format!("{external}/");
    for verbose in [false, true] {
        let cable = json!({"fail_cable": [external], "verbose": verbose, "source_free": true});
        let flat_cable = simulate_oracle(&term, cable).unwrap();
        for scopes in [
            vec![trace],
            vec![external],
            vec![usb],
            vec![trace, external, trace, &external_prefix],
        ] {
            let scope = json!({"fail_scope": scopes, "verbose": verbose, "source_free": true});
            let mut combined = scope.clone();
            combined["fail_cable"] = json!([external]);
            let flat_scope = simulate_oracle(&term, scope.clone()).unwrap();
            assert!(flat_scope.contains("0 device(s), 0 passive part(s), 1 cable(s)"));
            let expected = Ok(format!("{flat_cable}\n{flat_scope}"));
            assert_same(
                &simulate_oracle(&term, combined.clone()),
                &expected,
                "flat two-action control",
            );
            for input in [&term, &term.join(MODEL_FILE)] {
                assert_same(
                    &simulate(input, combined.clone()),
                    &expected,
                    "independent saved cuts",
                );
                assert_same(
                    &simulate(input, scope.clone()),
                    &Ok(flat_scope.clone()),
                    "saved connection scope only",
                );
            }
        }
    }
}

#[test]
fn source_free_vertex_failures_match_independent_graphir() {
    let source = design("site-to-die");
    let authored = tempfile::tempdir().unwrap();
    copy_dir(source.parent().unwrap(), authored.path());
    let source = authored.path().join("design.v");
    let (_term_root, term) = term_project(&source);
    let (_current, physical) = physical_project(&source);
    authored.close().unwrap();
    assert!(!source.exists());
    assert!(seal_of(&term).graph.is_none());
    let stored =
        fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal_of(&term)).unwrap();
    let expanded_fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let (_graph_dir, graph) = crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap();
    let oracle = forwarding::Forwarding::new(&graph, &expanded_fabric);
    let board = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board";
    let cable = "SITE/hall/row/rack_to_rack";
    let nic = graph
        .vertices()
        .find(|vertex| vertex.node_type() == NodeType::ComputeNic)
        .expect("a compute terminal");
    let hub = graph
        .vertices()
        .find(|vertex| {
            vertex
                .path()
                .ends_with(fabric_model::internal_graph::NET_SUFFIX)
        })
        .expect("an internal net hub");
    let crossbar = graph
        .vertices()
        .find(|vertex| vertex.path().ends_with("#crossbar"))
        .expect("a switch crossbar");
    let nic_owner = nic.path().rsplit_once('/').unwrap().0;
    for name in ["a", cable, "SITE/hall/missing"] {
        assert!(graph.vertex_by_path(name).is_none());
        let request = json!({"fail_vertex": name, "source_free": true});
        let expected = simulate_oracle(&term, request.clone());
        assert!(expected.as_ref().unwrap_err().contains("Vertex not found:"));
        assert_same(&simulate(&term, request.clone()), &expected, name);
        let mut combined = request;
        combined["fail_cable"] = json!([cable]);
        combined["fail_scope"] = json!([cable]);
        assert_same(
            &simulate(&term, combined.clone()),
            &simulate_oracle(&term, combined),
            name,
        );
    }
    assert_same(
        &simulate(
            &term,
            json!({"fail_vertex": "a", "source_free": true, "no_graph_load": true}),
        ),
        &simulate_oracle(&term, json!({"fail_vertex": "a", "source_free": true})),
        "absent root name resolved without loading the graph rows",
    );
    let conductor = format!("{board}/tx_to_cage");
    for name in [
        nic.path(),
        nic_owner,
        crossbar.path(),
        hub.path(),
        &conductor,
        board,
        "SITE/hall/row",
    ] {
        let selected: std::collections::BTreeSet<_> = match graph.vertex_by_path(name) {
            Some(vertex) => [vertex.path().to_owned()].into_iter().collect(),
            None => graph
                .hierarchy_node_by_path(name)
                .unwrap()
                .unwrap()
                .subtree_vertices()
                .into_iter()
                .map(|vertex| vertex.path().to_owned())
                .collect(),
        };
        let saved = crate::term_simulate::saved_vertex_names(&term, name).unwrap();
        assert_eq!(
            saved,
            selected,
            "{name} extra saved {:?} absent saved {:?}",
            saved.difference(&selected).collect::<Vec<_>>(),
            selected.difference(&saved).collect::<Vec<_>>(),
        );
        for verbose in [false, true] {
            let request = json!({"fail_vertex": name, "verbose": verbose, "source_free": true});
            let vertex_cut = graph.fail_vertices(
                selected
                    .iter()
                    .map(|path| graph.vertex_by_path(path).unwrap().id()),
            );
            let expected = oracle.report(
                simulate_oracle(&term, request.clone()),
                std::slice::from_ref(&vertex_cut),
            );
            assert!(expected
                .as_ref()
                .unwrap()
                .contains(&format!("Failing vertex {name}:")));
            for archive in [&term, &physical] {
                assert_same(&simulate(archive, request.clone()), &expected, name);
            }
            let mut combined = request;
            combined["fail_cable"] = json!([cable]);
            combined["fail_scope"] = json!([cable]);
            let expected = oracle.report(
                simulate_oracle(&term, combined.clone()),
                &[
                    graph.fail_connection_by_name(cable).unwrap(),
                    graph
                        .fail_scope(Some(&expanded_fabric), cable)
                        .unwrap()
                        .failure,
                    vertex_cut,
                ],
            );
            for archive in [&term, &physical] {
                assert_same(&simulate(archive, combined.clone()), &expected, name);
            }
        }
    }
}

#[test]
fn composed_valley_free_cable_cuts_match_the_independent_graphir() {
    let (authored, source) = crate::term_view_tests::small_2gw_with_halls(2);
    let (_term_root, term) = term_project(&source);
    authored.close().unwrap();
    assert!(!source.exists());
    assert!(seal_of(&term).graph.is_none());

    let (stored, _) = crate::term_graph::load_for_inspect(&term).unwrap();

    let classes =
        fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model).unwrap();
    assert!(classes
        .iter()
        .any(|class| class.count > 1 || class.term != stored.model.root));
    assert!(stored.model.rows.iter().any(|(key, row)| {
        key.table == fabric_model::normalized::Table::DomainDecls
            && row["includes"]
                .as_array()
                .is_some_and(|includes| !includes.is_empty())
    }));

    let (_graph_dir, graph) = crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap();
    let trunks: Vec<_> = graph
        .cable_names()
        .into_iter()
        .filter(|name| {
            name.ends_with("/rows[0]/row/node_racks[0]/rack/trunks[0]/trunk/cables[0]/cable")
        })
        .collect();
    assert_eq!(trunks.len(), 2);
    let mut references = Vec::new();
    for cables in [&trunks[..1], &trunks[..]] {
        for verbose in [false, true] {
            let mut request = json!({
                "fail_cable": cables,
                "routing": "valley-free",
                "verbose": verbose,
                "source_free": true
            });
            let expected = simulate_oracle(&term, request.clone()).unwrap();
            assert!(
                expected.contains(&format!("Result: {} device(s) cut off", cables.len())),
                "{expected}"
            );
            request["routing"] = json!("any");
            let physical = simulate_oracle(&term, request.clone()).unwrap();
            let valley_pairs = expected
                .lines()
                .find_map(|line| {
                    line.strip_prefix("  Lost required in-domain pairs (routing: valley-free): ")
                })
                .unwrap();
            if cables.len() == 1 {
                assert_eq!(valley_pairs, "572", "{expected}");
            } else {
                assert!(valley_pairs.parse::<u64>().unwrap() > 572, "{expected}");
            }
            assert!(
                physical.contains(&format!(
                    "Lost required in-domain pairs (routing: any): {valley_pairs}"
                )),
                "{physical}"
            );
            request["routing"] = json!("valley-free");
            let mut scoped = request.clone();
            scoped.as_object_mut().unwrap().remove("fail_cable");
            scoped["fail_scope"] = json!(cables);
            let scope_report = simulate_oracle(&term, scoped.clone()).unwrap();
            assert!(
                scope_report.contains(&format!(
                    "Lost required in-domain pairs (routing: valley-free): {valley_pairs}"
                )),
                "{scope_report}"
            );
            references.push((scoped, scope_report));
            references.push((request, expected));
        }
    }
    for (request, expected) in references {
        for input in [&term, &term.join(MODEL_FILE)] {
            assert_same(
                &simulate(input, request.clone()),
                &Ok(expected.clone()),
                "composed domain cable failure",
            );
        }
    }
    let row_pair = "DC/multi_floor/floors[0]/level/halls[0]/hall/pairs[0]/racks[0]/rack";
    let patch = |face, row| {
        let tray = face / 8;
        let slot = face % 8;
        format!("{row_pair}/trays[{tray}]/tray/slots[{slot}]/patches[{row}]/patch")
    };
    let redundant = vec![patch(0, 0)];
    let complementary: Vec<_> = (0..9)
        .map(|face| patch(face, usize::from(face < 4)))
        .collect();
    let mut fabric_references = Vec::new();
    for (cables, expected_lost) in [(redundant, 0), (complementary.clone(), 36 * 36)] {
        for verbose in [false, true] {
            let mut request = json!({
                "fail_cable": cables, "routing": "any", "verbose": verbose, "source_free": true
            });
            let unrestricted = simulate_oracle(&term, request.clone()).unwrap();
            assert!(
                unrestricted.contains("Lost required in-domain pairs (routing: any): 0"),
                "{unrestricted}"
            );
            request["routing"] = json!("valley-free");
            let expected = simulate_oracle(&term, request.clone()).unwrap();
            assert!(
                expected.contains(&format!(
                    "Lost required in-domain pairs (routing: valley-free): {expected_lost}"
                )),
                "{expected}"
            );
            fabric_references.push((request, expected));
        }
    }
    for (request, expected) in fabric_references {
        for input in [&term, &term.join(MODEL_FILE)] {
            assert_same(
                &simulate(input, request.clone()),
                &Ok(expected.clone()),
                "composed domain fabric cable failure",
            );
        }
    }

    let cases = [
        (vec![trunks[0].clone(), patch(0, 0)], (572, 572)),
        (
            std::iter::once(trunks[0].clone())
                .chain(complementary.iter().cloned())
                .collect(),
            (572, 572 + 35 * 36),
        ),
        (
            trunks.iter().cloned().chain(complementary).collect(),
            (1_140, 1_140 + 35 * 36),
        ),
    ];
    let lost_pairs = |text: &str, routing| {
        let prefix = format!("  Lost required in-domain pairs (routing: {routing}): ");
        text.lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .unwrap()
            .parse::<u128>()
            .unwrap()
    };
    let mut mixed_references = Vec::new();
    // The complementary patches still separate the same two leaves under
    // ValleyFree. The first trunk already removes one of the 36 members of
    // one affected leaf. Adding all 36 * 36 fabric losses would count that
    // NIC's 36 pairs twice.
    for (cables, expected_pairs) in cases {
        for verbose in [false, true] {
            let mut request = json!({
                "fail_cable": cables, "routing": "any", "verbose": verbose, "source_free": true
            });
            let unrestricted = simulate_oracle(&term, request.clone()).unwrap();
            let physical = lost_pairs(&unrestricted, "any");
            request["routing"] = json!("valley-free");
            let expected = simulate_oracle(&term, request.clone()).unwrap();
            let ranked = lost_pairs(&expected, "valley-free");
            assert_eq!((physical, ranked), expected_pairs, "{expected}");
            mixed_references.push((request, expected));
        }
    }
    for (request, expected) in mixed_references {
        for input in [&term, &term.join(MODEL_FILE)] {
            assert_same(
                &simulate(input, request.clone()),
                &Ok(expected.clone()),
                "composed domain mixed cable failure",
            );
        }
    }
}

#[test]
fn composed_mixed_cuts_require_the_proved_transit_roles() {
    let (authored, source) = crate::term_view_tests::small_2gw_with_halls(2);
    let specs = source.with_file_name("specifications.json");
    let mut document: Value = serde_json::from_slice(&std::fs::read(&specs).unwrap()).unwrap();
    // Reassign a configured transit role, keeping the same devices and wires.
    let spine = document["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "hyperscale.spine.v1")
        .unwrap();
    assert_eq!(spine["switch_tier"], "spine");
    spine["switch_tier"] = json!("core");
    std::fs::write(specs, serde_json::to_vec(&document).unwrap()).unwrap();

    let (_root, term) = term_project(&source);
    authored.close().unwrap();
    assert!(!source.exists());

    let hall = "DC/multi_floor/floors[0]/level/halls[0]/hall";
    let trunk = format!("{hall}/rows[0]/row/node_racks[0]/rack/trunks[0]/trunk/cables[0]/cable");
    let patch = format!("{hall}/pairs[0]/racks[0]/rack/trays[0]/tray/slots[0]/patches[0]/patch");
    let request = json!({
        "fail_cable": [trunk, patch], "routing": "valley-free", "source_free": true
    });
    let flat_report = simulate_oracle(&term, request.clone()).unwrap();
    assert!(
        flat_report.contains("Lost required in-domain pairs (routing: valley-free): 572"),
        "{flat_report}"
    );
    let mut request = request;
    request["no_graphir"] = json!(true);

    assert!(seal_of(&term).graph.is_none());
    for input in [&term, &term.join(MODEL_FILE)] {
        assert_same(
            &simulate(input, request.clone()),
            &Ok(flat_report.clone()),
            "saved cut with an authored core transit role",
        );
    }
}

#[test]
fn source_free_vertex_failures_match_reduced_hyperscale_graphir() {
    let (authored, source) = crate::term_view_tests::small_2gw_with_halls(2);
    let (_term_root, term) = term_project(&source);
    authored.close().unwrap();
    assert!(!source.exists());
    assert!(seal_of(&term).graph.is_none());

    let (_graph_dir, graph) = crate::term_graph_tests::query_graph(&term);
    let nic = graph
        .vertices()
        .find(|vertex| vertex.node_type() == NodeType::ComputeNic)
        .expect("a required compute terminal");
    let computer = nic.path().rsplit_once('/').unwrap().0;
    for name in [nic.path(), computer, "a"] {
        let request = json!({"fail_vertex": name, "verbose": true, "source_free": true});
        let expected = simulate_oracle(&term, request.clone());
        if name == "a" {
            assert!(expected
                .as_ref()
                .unwrap_err()
                .contains("Vertex not found: a"));
        } else {
            assert!(expected
                .as_ref()
                .unwrap()
                .contains("Failed GraphIR vertices:"));
        }
        for input in [&term, &term.join(MODEL_FILE)] {
            assert_same(&simulate(input, request.clone()), &expected, name);
        }
    }
}

#[test]
fn isolated_nics_have_singleton_failure_impact_in_graph_free_seals() {
    use crate::ports_term_tests::minimal;

    let original = design("minimal-leaf-spine");
    let attached = std::fs::read_to_string(&original)
        .unwrap()
        .replace("endmodule", "    rt_server spare(.uplink());\nendmodule");
    let isolated =
        "module design; rt_server spare(.uplink()); rt_server right(.uplink()); endmodule\n";
    for (rtl, members) in [(isolated, 2), (attached.as_str(), 9)] {
        let staged = minimal::stage(original.parent().unwrap(), &minimal::Recipe::default());
        let source = staged.design.clone();
        std::fs::write(&source, rtl).unwrap();
        std::fs::write(source.with_file_name("constraints.tcl"), "").unwrap();
        let ((_term_root, term), (_flat_root, flat)) = if rtl == isolated {
            let (t_root, t_dir) = term_project(&source);
            let (g_dir, _) = crate::term_graph_tests::query_graph(&t_dir);
            let g_path = g_dir.path().to_path_buf();
            ((t_root, t_dir), (g_dir, g_path))
        } else {
            diagnostic_mixed_nic_projects(&source)
        };
        drop(staged);
        assert!(!source.exists());
        assert!(seal_of(&term).graph.is_none());

        let graph = crate::cmd::open_graph(&flat).unwrap();
        let scope = graph.reachability_scope().unwrap();
        assert_eq!(scope.domain_count(), 2);
        assert_eq!(
            graph
                .vertices()
                .filter(|vertex| scope.domain_of(vertex.index()).is_some())
                .count(),
            members,
        );
        let mut request = json!({"fail_vertex": "spare", "verbose": true, "source_free": true});
        if let Some(cable) = graph.cable_names().first() {
            request["fail_cable"] = json!([cable]);
        }
        let expected = simulate(&flat, request.clone());
        let output = expected.as_ref().unwrap();
        assert!(output.contains("  Failed part: spare (not counted in the lists below)."));
        assert!(output.contains("  Required pairs lost with the failed vertex: 0 ("));
        assert_same(
            &simulate(&term, request),
            &expected,
            "isolated inferred NIC",
        );
    }
}

fn diagnostic_mixed_nic_projects(
    source: &Path,
) -> ((tempfile::TempDir, PathBuf), (tempfile::TempDir, PathBuf)) {
    use fabric_graph::{EdgeSink, GraphBuilder, TopologyMetadata};

    // The ordinary producer correctly rejects this partial fabric at E2.
    // Seal its finished diagnostic model with declared domains removed to exercise the reader's inference.
    let saved = tempfile::tempdir().unwrap();
    let rejected = saved.path().join("rejected.graph");
    let error =
        crate::snapshot_compiler::build_archive(source, &rejected, Default::default(), false)
            .err()
            .expect("unconnected NIC must fail E2");
    assert!(format!("{error:#}").contains("1 compute NICs"), "{error:#}");

    let rtl = std::fs::read_to_string(source).unwrap();
    assert!(rtl.contains("rt_server spare(.uplink());"));
    std::fs::write(
        source,
        rtl.replace(
            "rt_server spare(.uplink());",
            "wire spare_a, spare_b;\n    rt_server spare(.uplink(spare_a));\n    rt_server zz_spare_peer(.uplink(spare_b));\n    rt_fiber #(.LENGTH_MM(2000)) zz_spare_cable(.a(spare_a),.b(spare_b));",
        ),
    )
    .unwrap();
    let constraints = source.with_file_name("constraints.tcl");
    std::fs::write(
        &constraints,
        "set main_pins {}\n\
         for {set i 0} {$i < 8} {incr i} {\n\
             lappend main_pins {*}[get_pins [format {hosts[%d]/server/uplink} $i]]\n\
         }\n\
         create_network_domain main\n\
         set_property RT_REACHABILITY_TERMINALS $main_pins [get_domains main]\n\
         create_network_domain spare\n\
         set_property RT_REACHABILITY_TERMINALS [concat [get_pins spare/uplink] [get_pins zz_spare_peer/uplink]] [get_domains spare]\n",
    )
    .unwrap();
    let saved_path = saved.path().join("model.graph");
    crate::snapshot_compiler::build_archive(source, &saved_path, Default::default(), false)
        .unwrap();
    let sqlite = saved_path.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    db.execute_batch(
        "delete from cell where owner = 'design' and name in ('zz_spare_cable', 'zz_spare_peer');
         delete from wire_binding where owner = 'design' and cell in ('zz_spare_cable', 'zz_spare_peer', 'spare');
         delete from physical_fact where collection = 'domain_decls'
             or key like '%zz_spare_cable%' or value like '%zz_spare_cable%'
             or key like '%zz_spare_peer%' or value like '%zz_spare_peer%';
         delete from row_rank where key like '%zz_spare_cable%' or key like '%zz_spare_peer%';
         update collection set present = 0 where name = 'domain_decls';
         delete from authored_clause;
         delete from assessment where name = 'constraint_evaluation';",
    )
    .unwrap();
    drop(db);
    let resealed = fabric_engine::model_store::physical::seal(&sqlite).unwrap();
    std::fs::write(saved_path.join(SEAL_FILE), resealed.to_json().unwrap()).unwrap();
    let stored = fabric_engine::model_store::read_sealed(&sqlite, &resealed).unwrap();
    let fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();

    let bounds = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    let meta = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: bounds.num_vertices,
        estimated_edges: bounds.num_edges,
    };
    let flat = tempfile::tempdir().unwrap();
    let flat_path = flat.path().join("graph");
    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(&flat_path, meta, bounds.num_cables)
            .unwrap();
    let contract = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
    fabric_engine::lower_fabric_to_graph(&fabric, contract, &mut builder).unwrap();
    builder.finish().unwrap();
    ((saved, saved_path), (flat, flat_path))
}

#[test]
fn a_term_model_has_no_plane_contracts() {
    for name in SMALL {
        let (_root, term) = term_project(&design(name));
        let stored =
            fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal_of(&term))
                .unwrap();
        assert!(stored.disclosures().unwrap().plane_contracts.is_empty());
    }
}

#[test]
fn the_component_tables_of_a_term_model_are_those_of_the_flat_project() {
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        let tables = crate::term_simulate::tables_of(&term).expect("component tables");
        let stored =
            fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal_of(&term))
                .unwrap();
        let flat_view = stored.flat_view().unwrap();
        assert_eq!(tables.components, flat_view.components, "{name}");
        assert_eq!(
            tables.component_bindings, flat_view.component_bindings,
            "{name}"
        );
        assert_eq!(
            tables.component_specifications, flat_view.component_specifications,
            "{name}"
        );
        assert!(!tables.components.is_empty(), "{name}");
    }
}

fn term_fixture(files: &[(&str, String)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

fn build_stored_from(path: &Path) -> Result<fabric_engine::model_store::StoredModel> {
    let out = tempfile::tempdir()?;
    crate::snapshot_compiler::build_archive(path, out.path(), Default::default(), false)?;
    let (_, db) = fabric_engine::model_store::physical::open_archive(out.path())?;
    fabric_engine::model_store::physical::load_for_graph(&db)
}

/// The words of the term entry on a project written to a temporary directory.
fn term_refusal(files: &[(&str, String)]) -> String {
    let dir = term_fixture(files);
    words(build_stored_from(&dir.path().join("design.v")))
}

fn manifest(sources: &[&str], specifications: &[&str]) -> String {
    json!({
        "format": "computwin.design.v1", "top": "design", "sources": sources,
        "include_dirs": [], "library_dirs": [], "defines": {},
        "specifications": specifications, "constraints": ["constraints.tcl"],
        "parameters": {}, "parameter_domains": {}, "objectives": []
    })
    .to_string()
}

/// The term entry checks the reference designators (a duplicate is the flat compile's error, in its
/// words), stores valid designators on a NIC-less board and rejects an unsupported plane contract
/// at its named step.
#[test]
fn reference_designators_are_checked_and_plane_contracts_are_refused() {
    // A reference designator on a part of a board, in the scoped form the term entry reads.
    let part = |id: &str, kind: &str| {
        let source = json!({"title": "fixture", "reference": "fixture", "revision": "1"});
        json!({"id": id, "revision": "1", "kind": kind, "source": source,
               "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
    };
    let specifications = json!({
        "format": "computwin.specifications.v1",
        "components": [part("fx.board.v1", "board"), part("fx.cap.v1", "component")],
    });
    let designators = |second: &str| {
        term_fixture(&[
            ("devices.json", specifications.to_string()),
            (
                "design.v",
                "(* blackbox, rt_spec = \"fx.cap.v1\" *) module cap; endmodule\n\
                 (* rt_spec = \"fx.board.v1\" *) module board; cap c1(); cap c2(); endmodule\n\
                 module design; board b1(); endmodule\n"
                    .to_owned(),
            ),
            (
                "constraints.tcl",
                format!(
                    "current_block design {{\n set_property RT_REFERENCE_DESIGNATOR C1 \
                     [get_cells {{b1/c1}}]\n set_property RT_REFERENCE_DESIGNATOR {second} \
                     [get_cells {{b1/c2}}]\n}}\n"
                ),
            ),
            ("design.json", manifest(&["design.v"], &["devices.json"])),
        ])
    };
    // Two parts of one board with one designator: the flat compile's error, in its words.
    let duplicate = designators("C1");
    let said = words(build_stored_from(&duplicate.path().join("design.v")));
    assert!(
        said.contains("reference designator C1 is used by both b1/c1 and b1/c2 in board b1"),
        "{said}"
    );
    // Distinct designators survive native validation on the board.
    let accepted = designators("C2");
    let stored = build_stored_from(&accepted.path().join("design.v")).unwrap();
    let designators = stored
        .model
        .rows
        .iter()
        .filter(|(key, _)| key.table == fabric_model::normalized::Table::ReferenceDesignators)
        .map(|(key, row)| (key.key.as_str(), row["designator"].as_str().unwrap()))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(designators.len(), 2, "{designators:?}");
    for (part, designator) in [("c1", "C1"), ("c2", "C2")] {
        assert!(
            designators
                .iter()
                .any(|(path, &value)| path.split('/').next_back() == Some(part)
                    && value == designator),
            "{designators:?}"
        );
    }
    // Planes and a contract over two declared network domains.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let library = std::fs::read_to_string(root.join("libraries/devices/fabric.v"))
        .unwrap()
        .replace(
            "module rt_server(inout wire uplink)",
            "module rt_server(inout wire [1:0] uplink)",
        );
    let mut specs: Value = serde_json::from_slice(
        &std::fs::read(root.join("specifications/illustrative.json")).unwrap(),
    )
    .unwrap();
    let server = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "illustrative.server.v1")
        .unwrap();
    server["interfaces"]["uplink"]["binding"]["terminals"] = json!(["nic0", "nic1"]);
    let mut nic1 = server["terminals"][0].clone();
    nic1["id"] = json!("nic1");
    nic1["logical_index"] = json!(1);
    server["terminals"].as_array_mut().unwrap().push(nic1);
    let mut script = String::from("current_block design {\n");
    for plane in 0..2 {
        script.push_str(&format!(
            "create_network_domain plane{plane}\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{net/left/uplink[{plane}]}}] \
             [get_pins {{net/right/uplink[{plane}]}}]] [get_domains plane{plane}]\n\
             set_property RT_MAX_HOP_COUNT 4 [get_domains plane{plane}]\n\
             set_property RT_PLANE_FROM_DOMAIN [get_domains plane{plane}] [create_plane plane{plane}]\n"
        ));
    }
    script.push_str(
        "set contract [create_contract independent_planes]\n\
         set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $contract\n\
         set_property RT_CONTRACT_DISJOINT {switch cable} $contract\n}\n",
    );
    let said = term_refusal(&[
        ("fabric.v", library),
        ("devices.json", specs.to_string()),
        (
            "design.v",
            "module network;\n wire [15:0] p0,p1;\n wire [1:0] a,b;\n \
             rt_leaf16 plane0(.p(p0)); rt_leaf16 plane1(.p(p1));\n \
             rt_server left(.uplink(a)); rt_server right(.uplink(b));\n \
             rt_fiber #(.LENGTH_MM(1000)) ca0(.a(a[0]),.b(p0[0]));\n \
             rt_fiber #(.LENGTH_MM(1000)) cb0(.a(b[0]),.b(p0[1]));\n \
             rt_fiber #(.LENGTH_MM(1000)) ca1(.a(a[1]),.b(p1[0]));\n \
             rt_fiber #(.LENGTH_MM(1000)) cb1(.a(b[1]),.b(p1[1]));\nendmodule\n\
             module design; network net(); endmodule\n"
                .to_owned(),
        ),
        ("constraints.tcl", script),
        (
            "design.json",
            manifest(&["design.v", "fabric.v"], &["devices.json"]),
        ),
    ]);
    // Stage A refuses a plane or contract inside a block, earlier than the isolation step, and
    // still names isolation (step 7) as the reason.
    assert!(
        said.contains(
            "create_plane is not supported inside current_block yet (isolation is step 7)"
        ),
        "{said}"
    );
}

/// The default of a parameter of the 200MW `design` module, or of the `.NAME(n)` its datacenter
/// is instantiated with: the dimensions are read from the design, never copied.
fn dimension(text: &str, name: &str) -> u128 {
    let at = text
        .find(&format!("{name}="))
        .map(|at| at + name.len() + 1)
        .or_else(|| {
            text.find(&format!(".{name}("))
                .map(|at| at + name.len() + 2)
        })
        .unwrap_or_else(|| panic!("no {name} in the design"));
    text[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap()
}

fn peak_mib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("VmHWM:")?
                    .trim()
                    .strip_suffix("kB")?
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
        })
        .map_or(0, |kb| kb / 1024)
}

pub(crate) fn stage_200mw(parameters: Option<Value>) -> (tempfile::TempDir, PathBuf) {
    let original = design("hyperscale-200mw");
    let original = original.parent().unwrap();
    let inputs = tempfile::tempdir().unwrap();
    let manifest = std::fs::read(original.join("design.json")).unwrap();
    let mut manifest: Value = serde_json::from_slice(&manifest).unwrap();
    for field in ["sources", "specifications", "constraints"] {
        for (index, source) in manifest[field]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            let from = original.join(source.as_str().unwrap());
            let name = format!(
                "{field}-{index}.{}",
                from.extension().unwrap().to_str().unwrap()
            );
            std::fs::copy(from, inputs.path().join(&name)).unwrap();
            *source = name.into();
        }
    }
    if let Some(parameters) = parameters {
        manifest["parameters"] = parameters;
    }
    let project = inputs.path().join("design.json");
    std::fs::write(&project, manifest.to_string()).unwrap();
    (inputs, project)
}

#[test]
fn saved_cable_failures_count_logical_nvlink_edges_in_graph_components() {
    let (inputs, project) = stage_200mw(Some(
        json!({"ROWS": 2, "RACKS": 3, "LEAF_RACKS": 2, "UPLINKS": 30, "SPINES": 4}),
    ));
    let (_term_root, term) = term_project(&project);
    assert!(!term.join("meta.json").exists());
    inputs.close().unwrap();

    let cable = "DC/HALL/rows[0]/row/racks[0]/unit/planes[0]/computers[0]/cable";
    let request = json!({"fail_cable": [cable], "verbose": true, "source_free": true});
    let expected = simulate_oracle(&term, request.clone()).unwrap();
    for line in [
        "Result: 1 device(s) cut off",
        "Lost required in-domain pairs (routing: any): 47",
        "Global graph components before: 50",
        "Global graph components after: 51",
    ] {
        assert!(expected.contains(line), "{expected}");
    }
    assert_eq!(simulate(&term, request).unwrap(), expected);

    let logical_link = "DC/HALL/rows[0]/row/racks[0]/unit/nvlink[0]/ports[0]/link";
    let request = json!({"fail_cable": [logical_link], "source_free": true});
    assert!(simulate_oracle(&term, request.clone()).is_err());
    assert!(simulate(&term, request).is_err());
}

/// Fail one authored compute attachment through the full 200 MW sealed model.
/// This test runs on the cluster.
#[test]
fn the_200mw_term_project_simulates_a_cable_failure() {
    let design = design("hyperscale-200mw");
    let text = std::fs::read_to_string(&design).unwrap();
    let dimensions = formulas::Mw200 {
        rows: dimension(&text, "ROWS"),
        racks: dimension(&text, "RACKS"),
        leaf_racks: dimension(&text, "LEAF_RACKS"),
        uplinks: dimension(&text, "UPLINKS"),
        spines: dimension(&text, "SPINES"),
        nics: dimension(&text, "NICS"),
    };
    let (inputs, project) = stage_200mw(None);
    let (_root, term) = term_project(&project);
    inputs.close().unwrap();
    assert!(!term.join("meta.json").exists());
    let cable = "DC/HALL/rows[0]/row/racks[0]/unit/planes[0]/computers[0]/cable";
    let started = std::time::Instant::now();
    let ran = simulate(
        &term,
        json!({"fail_cable": [cable], "verbose": true, "source_free": true}),
    )
    .unwrap();
    eprintln!(
        "stage_cost simulate_fail_cable seconds={:.1} peak_mib={}",
        started.elapsed().as_secs_f64(),
        peak_mib()
    );
    // The cable is a computer's own: its NIC on that plane is cut off, and every other member of
    // the plane's domain (one terminal per computer) loses the pair with it. The graph has one
    // component per plane and one per computer (its NVLink fabric); the cut adds one.
    let computers = formulas::mw200(&dimensions)
        .into_iter()
        .find(|(table, _)| *table == "computes")
        .unwrap()
        .1;
    let line = |text: &str| {
        ran.lines()
            .find_map(|l| l.trim().strip_prefix(text))
            .unwrap_or_else(|| panic!("no line {text}:\n{ran}"))
            .to_owned()
    };
    assert!(ran.contains(&format!("Failing cable(s) {cable}:")), "{ran}");
    assert!(
        ran.contains("Result: 1 device(s) cut off, 0 device(s) lost some redundancy"),
        "{ran}"
    );
    assert!(
        ran.contains("DC/HALL/rows[0]/row/racks[0]/unit/computers[0]/unit: nic0"),
        "{ran}"
    );
    assert_eq!(
        line("Lost required in-domain pairs (routing: any): "),
        (computers - 1).to_string()
    );
    assert_eq!(
        line("Global graph components before: "),
        (dimensions.nics + computers).to_string()
    );
    assert_eq!(
        line("Global graph components after: "),
        (dimensions.nics + computers + 1).to_string()
    );
    assert_eq!(line("Newly isolated surviving GraphIR vertices: "), "1");
}

#[test]
fn detached_valley_vertex_failures_preserve_surviving_and_failed_pairs() {
    for reversed in [false, true] {
        let (authored, source) = authored_lane_shuffle();
        if reversed {
            // A spine-to-leaf-to-spine path connects hosts physically but reverses
            // direction under the ranked policy. A failed NIC loses only its
            // local leaf partner in that policy, versus all 15 physical partners.
            let spec = authored
                .path()
                .join("specifications/configured/lane-shuffle-800g.json");
            let mut facts: Value = serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
            for device in facts["components"].as_array_mut().unwrap() {
                match device.get("switch_tier").and_then(Value::as_str) {
                    Some("leaf") => device["switch_tier"] = json!("spine"),
                    Some("spine") => device["switch_tier"] = json!("leaf"),
                    _ => {}
                }
            }
            std::fs::write(spec, serde_json::to_vec(&facts).unwrap()).unwrap();
        }
        let (_term_root, term) = term_project(&source);
        authored.close().unwrap();
        assert!(!source.exists() && seal_of(&term).graph.is_none());
        let (_graph_dir, graph) = crate::term_graph_tests::query_graph(&term);
        let nic = graph
            .vertices()
            .find(|v| v.node_type() == NodeType::ComputeNic)
            .unwrap();
        let fabric = graph
            .vertices()
            .find(|v| v.path().ends_with("#crossbar"))
            .unwrap();
        for name in [
            nic.path(),
            fabric.path(),
            nic.path().rsplit_once('/').unwrap().0,
        ] {
            for verbose in [false, true] {
                let request = json!({"fail_vertex": name, "routing": "valley-free",
                                 "verbose": verbose, "source_free": true});
                let reference = simulate_oracle(&term, request.clone()).unwrap();
                assert!(
                    reference.contains("Lost required in-domain pairs (routing: valley-free):"),
                    "{reference}"
                );
                assert!(
                    reference.contains(&format!("Failing vertex {name}:")),
                    "{reference}"
                );
                if name == nic.path() {
                    let expected = if reversed { 1 } else { 15 };
                    assert!(
                        reference.contains(&format!(
                            "Required pairs lost with the failed vertex: {expected} ("
                        )),
                        "{reference}"
                    );
                }
                for saved in [&term, &term.join(MODEL_FILE)] {
                    assert_same(
                        &simulate(saved, request.clone()),
                        &Ok(reference.clone()),
                        name,
                    );
                }
            }
        }
    }
}

#[test]
fn detached_valley_connection_scopes_use_their_own_routed_failure_set() {
    let (authored, source) = authored_lane_shuffle();
    let (_term_root, term) = term_project(&source);
    authored.close().unwrap();
    assert!(!source.exists());
    let (_stored, _) = crate::term_graph::load_for_inspect(&term).unwrap();
    assert!(seal_of(&term).graph.is_none());

    let first = "plane/eor/slots[0]/patches[1]/patch";
    let second = "plane/eor/slots[1]/patches[0]/patch";
    let leaf = "plane/leaves[0]/hosts[0]/fiber";
    for verbose in [false, true] {
        let mut scope = json!({"fail_scope": [first, second, first], "routing": "any",
                              "verbose": verbose, "source_free": true});
        let unrestricted = simulate_oracle(&term, scope.clone()).unwrap();
        assert!(unrestricted.contains("Lost required in-domain pairs (routing: any): 0"));
        scope["routing"] = json!("valley-free");
        let ranked = simulate_oracle(&term, scope.clone()).unwrap();
        assert!(
            ranked.contains("Lost required in-domain pairs (routing: valley-free): 4"),
            "{ranked}"
        );
        let cable = json!({"fail_cable": [leaf], "routing": "valley-free",
                          "verbose": verbose, "source_free": true});
        let separate = simulate_oracle(&term, cable).unwrap();
        assert!(separate.contains("Lost required in-domain pairs (routing: valley-free): 15"));
        let mut both = scope.clone();
        both["fail_cable"] = json!([leaf]);
        let combined = format!("{separate}\n{ranked}");
        assert_same(
            &simulate_oracle(&term, both.clone()),
            &Ok(combined.clone()),
            "independent actions",
        );
        for input in [&term, &term.join(MODEL_FILE)] {
            assert_same(
                &simulate(input, scope.clone()),
                &Ok(ranked.clone()),
                "ranked scopes",
            );
            assert_same(
                &simulate(input, both.clone()),
                &Ok(combined.clone()),
                "ranked cable and scopes",
            );
        }
    }
}

#[test]
fn critical_rankings_on_a_normalized_project_match_the_independent_graph() {
    use crate::ports_term_tests::minimal;
    let mut failures = Vec::new();
    for name in [
        "lane-shuffle-800g",
        "lane-shuffle-two-stage",
        "striped-row-800g",
        "minimal-leaf-spine",
        "hdd-stream",
        "c-layout-machine",
    ] {
        let orig = design(name);
        let staged = minimal::stage(orig.parent().unwrap(), &minimal::Recipe::default());
        let (_normalized, term) = term_project(&staged.design);
        let path = staged.design.clone();
        drop(staged);
        assert!(!path.exists());
        if name == "lane-shuffle-800g" {
            for routing in ["any", "valley-free"] {
                let spec = json!({"find_critical":"leaf","max_critical":1,"routing":routing,"fail_vertex":"plane/leaves[0]/leaf","source_free":true});
                let want = simulate_oracle(&term, spec.clone());
                assert!(want.as_ref().unwrap().contains("Device-level answer"));
                for path in [&term, &term.join("model.sqlite")] {
                    assert_eq!(simulate(path, spec.clone()), want);
                }
            }
        }
        let mut established = 0;
        for tier in ["compute", "leaf", "spine", "core"] {
            for routing in ["any", "valley-free"] {
                let spec = json!({"find_critical":tier,"max_critical":3,"routing":routing,"source_free":true});
                let want = simulate_oracle(&term, spec.clone());
                if let Ok(text) = &want {
                    assert!(text.contains("Device-level answer"));
                }
                established += 1;
                for path in [&term, &term.join("model.sqlite")] {
                    let got = simulate(path, spec.clone());
                    if got != want {
                        failures.push(format!("{name}/{tier}/{routing}: got {got:?} vs {want:?}"));
                    }
                }
            }
        }
        assert_eq!(established, 8);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn saved_critical_rankings_keep_native_tie_order_and_first_unranked_tier() {
    use crate::ports_term_tests::minimal;
    for invalid in [false, true] {
        let orig = design("minimal-leaf-spine");
        let stage = minimal::stage(orig.parent().unwrap(), &minimal::Recipe::default());
        let source = stage.design.clone();
        let constraints = source.with_file_name("constraints.tcl");
        if invalid {
            std::fs::write(&constraints,
                "set_property RT_SWITCH_TIER access [get_cells {spine}]\nset_property RT_SWITCH_TIER endpoint [get_cells {leaf_a}]\nset_property RT_SWITCH_TIER endpoint [get_cells {leaf_b}]\n").unwrap();
        } else {
            let base = std::fs::read_to_string(&source).unwrap();
            assert!(base.contains("module design;"));
            let plane = base.replace("module design;", "module ranked_plane;");
            std::fs::write(&source, format!("{plane}\nmodule design; genvar i; generate for (i=2;i<=10;i=i+8) begin:planes ranked_plane plane(); end endgenerate endmodule\n")).unwrap();
            let mut domains = String::new();
            for plane in [2, 10] {
                let pins = (0..8)
                    .map(|host| {
                        format!("[get_pins {{planes[{plane}]/plane/hosts[{host}]/server/uplink}}]")
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                domains.push_str(&format!("create_network_domain plane{plane}\nset_property RT_REACHABILITY_TERMINALS [concat {pins}] [get_domains plane{plane}]\n"));
            }
            std::fs::write(&constraints, domains).unwrap();
        }
        let (_saved, term) = term_project(&source);
        drop(stage);
        assert!(!source.exists());
        for policy in ["any", "valley-free"] {
            let spec = json!({"find_critical":"leaf","routing":policy,"max_critical":128,"source_free":true});
            let expected = simulate_oracle(&term, spec.clone());
            if invalid && policy == "valley-free" {
                assert!(
                    expected.as_ref().unwrap_err().contains("endpoint"),
                    "{expected:?}"
                );
            } else if !invalid {
                let text = expected.as_ref().unwrap();
                let ten = text.find("planes[10]/plane/leaf_a").unwrap();
                let two = text.find("planes[2]/plane/leaf_a").unwrap();
                assert!(ten < two, "{text}");
            }
            for path in [&term, &term.join("model.sqlite")] {
                assert_eq!(
                    simulate(path, spec.clone()),
                    expected,
                    "invalid={invalid}, policy={policy}"
                );
            }
        }
    }
}

#[test]
fn source_retired_ranked_vertices_preserve_plane_contract_judgments() {
    for name in ["striped-planes", "dual-rail-clos"] {
        let source = tempfile::tempdir().unwrap();
        copy_dir(design(name).parent().unwrap(), source.path());
        let design = source.path().join("design.v");
        let (_normalized, archive) = term_project(&design);
        drop(source);
        assert!(!design.exists());
        let mut found_judgment = false;
        for tier in ["leaf", "spine"] {
            for routing in ["any", "valley-free"] {
                let spec = json!({"find_critical":tier,"max_critical":8,"routing":routing,"source_free":true});
                let expected = simulate_oracle(&archive, spec.clone());
                if let Ok(text) = &expected {
                    assert!(text.contains("Judged by plane contract"), "{name}: {text}");
                    found_judgment |= text.contains(" under ");
                }
                for path in [&archive, &archive.join("model.sqlite")] {
                    assert_eq!(
                        simulate(path, spec.clone()),
                        expected,
                        "{name}/{tier}/{routing}"
                    );
                }
            }
        }
        assert!(found_judgment, "{name} must judge a specific failed vertex");
    }
}

const RANKED_BACKBONE: &str = r#"module leaf_row(inout wire [1:0] uplinks);
    wire [15:0] pins; wire host_pin;
    assign uplinks = pins[9:8];
    rt_leaf16 leaf(.p(pins)); rt_server server(.uplink(host_pin));
    rt_fiber #(.LENGTH_MM(2000)) cable(.a(host_pin),.b(pins[0]));
endmodule
module upper #(parameter WITH_HOST=0)(inout wire [1:0] uplinks);
    wire [15:0] pins;
    rt_spine16 spine(.p(pins)); assign uplinks = pins[1:0];
    if (WITH_HOST) begin : service
        wire host_pin; rt_server server(.uplink(host_pin));
        rt_fiber #(.LENGTH_MM(2000)) cable(.a(host_pin),.b(pins[2]));
    end
endmodule
module design #(parameter WITH_HOST=0);
    wire [3:0] leaf_pins, spine_pins;
    leaf_row row_a(.uplinks(leaf_pins[1:0]));
    leaf_row row_b(.uplinks(leaf_pins[3:2]));
    upper #(.WITH_HOST(WITH_HOST)) path_a(.uplinks(spine_pins[1:0]));
    upper path_b(.uplinks(spine_pins[3:2]));
    rt_leaf_spine_links #(.LEAVES(2),.SPINES(2),.LINKS_PER_PAIR(1),.LENGTH_MM(8000))
        fabric(.leaf_ports(leaf_pins), .spine_ports(spine_pins));
endmodule
"#;

#[test]
fn source_retired_spine_failures_preserve_a_host_on_the_backbone() {
    use crate::ports_term_tests::minimal;
    use fabric_engine::term_graph::{analyze::unaffected_switch_tier, local_graph::TierRole};

    for with_host in [false, true] {
        let stage = minimal::stage(
            design("minimal-leaf-spine").parent().unwrap(),
            &minimal::Recipe::default(),
        );
        let source = stage.design.clone();
        std::fs::write(
            &source,
            RANKED_BACKBONE.replace(
                "module design #(parameter WITH_HOST=0)",
                if with_host {
                    "module design #(parameter WITH_HOST=1)"
                } else {
                    "module design #(parameter WITH_HOST=0)"
                },
            ),
        )
        .unwrap();
        std::fs::write(
            source.with_file_name("constraints.tcl"),
            "current_block leaf_row {set_property RT_PHYSICAL_PORT nic0 [get_pins server/uplink]}",
        )
        .unwrap();
        let (_saved, archive) = term_project(&source);
        drop(stage);
        assert!(!source.exists());
        for policy in ["any", "valley-free"] {
            let q = json!({"find_critical":"spine","routing":policy,"max_critical":3,"source_free":true});
            let expected = simulate_oracle(&archive, q.clone()).unwrap();
            let lost = if !with_host {
                0
            } else if policy == "any" {
                2
            } else {
                4
            };
            assert!(expected.contains(&format!(": {lost} found")), "{expected}");
            for form in [&archive, &archive.join("model.sqlite")] {
                assert_eq!(simulate(form, q.clone()).unwrap(), expected);
            }
        }
        let (stored, _) = crate::term_graph::load_for_inspect(&archive).unwrap();
        let graph = fabric_engine::term_graph::cable_impact::CableCutIndex::new(&stored)
            .unwrap()
            .graphs;
        for policy in [
            fabric_analysis::RoutingPolicy::Any,
            fabric_analysis::RoutingPolicy::ValleyFree,
        ] {
            assert_eq!(
                unaffected_switch_tier(&stored, &graph, TierRole::Spine, policy).unwrap(),
                !with_host,
                "shared exterior wiring may bypass a failed spine only if no member depends on it"
            );
        }
    }
}

#[test]
fn a_cycle_preserves_unrestricted_paths_but_can_lose_valley_free_pairs() {
    use crate::ports_term_tests::minimal;
    use fabric_engine::term_graph::{analyze::unaffected_switch_tier, local_graph::TierRole};
    let stage = minimal::stage(
        design("minimal-leaf-spine").parent().unwrap(),
        &minimal::Recipe::default(),
    );
    let source = stage.design.clone();
    let mut body = RANKED_BACKBONE
        .split("module design")
        .next()
        .unwrap()
        .to_owned();
    body.push_str(
        "module design; wire [5:0] leaves, spines;
",
    );
    for i in 0..3 {
        body += &format!(
            "leaf_row r{i}(.uplinks(leaves[{}:{}])); upper s{i}(.uplinks(spines[{}:{}]));
",
            2 * i + 1,
            2 * i,
            2 * i + 1,
            2 * i
        );
        for (side, other) in [(0, i), (1, (i + 2) % 3)] {
            body += &format!(
                "rt_fiber #(.LENGTH_MM(8000)) link{i}_{side}(.a(leaves[{}]), .b(spines[{}]));
",
                2 * i + side,
                2 * other + side
            );
        }
    }
    body += "endmodule
";
    std::fs::write(&source, body).unwrap();
    std::fs::write(
        source.with_file_name("constraints.tcl"),
        "current_block leaf_row {set_property RT_PHYSICAL_PORT nic0 [get_pins server/uplink]}",
    )
    .unwrap();
    let (_owner, archive) = term_project(&source);
    drop(stage);
    assert!(!source.exists());
    let (stored, _) = crate::term_graph::load_for_inspect(&archive).unwrap();
    let graph = fabric_engine::term_graph::cable_impact::CableCutIndex::new(&stored)
        .unwrap()
        .graphs;
    for (policy, name) in [
        (fabric_analysis::RoutingPolicy::Any, "any"),
        (fabric_analysis::RoutingPolicy::ValleyFree, "valley-free"),
    ] {
        let q = json!({"find_critical":"spine","routing":name,"max_critical":3,"source_free":true});
        let expected = simulate_oracle(&archive, q.clone()).unwrap();
        assert_eq!(expected.contains(": 0 found"), name == "any", "{expected}");
        for path in [&archive, &archive.join("model.sqlite")] {
            assert_eq!(simulate(path, q.clone()).unwrap(), expected);
        }
        assert_eq!(
            unaffected_switch_tier(&stored, &graph, TierRole::Spine, policy).unwrap(),
            name == "any"
        );
    }
}
#[test]
fn leaf_rankings_preserve_unused_ports_and_a_service_on_the_backbone() {
    use crate::ports_term_tests::minimal;
    for with_host in [false, true] {
        let stage = minimal::stage(
            design("minimal-leaf-spine").parent().unwrap(),
            &minimal::Recipe::default(),
        );
        let source = stage.design.clone();
        let mut body = RANKED_BACKBONE.replacen(
            "endmodule",
            r#"
    wire second_pin;
    rt_server second(.uplink(second_pin));
    rt_fiber #(.LENGTH_MM(2000)) second_cable(.a(second_pin),.b(pins[1]));
endmodule"#,
            1,
        );
        if with_host {
            body = body.replace(
                "module design #(parameter WITH_HOST=0)",
                "module design #(parameter WITH_HOST=1)",
            );
        }
        std::fs::write(&source, body).unwrap();
        let mut members = vec![
            "row_a/server",
            "row_a/second",
            "row_b/server",
            "row_b/second",
        ];
        if with_host {
            members.push("path_a/service/server");
        }
        let pins = members
            .iter()
            .map(|name| format!("[get_pins {{{name}/uplink}}]"))
            .collect::<Vec<_>>()
            .join(" ");
        std::fs::write(source.with_file_name("constraints.tcl"),format!("create_network_domain fabric\nset_property RT_REACHABILITY_TERMINALS [concat {pins}] [get_domains fabric]\n")).unwrap();
        let (_saved, archive) = term_project(&source);
        drop(stage);
        assert!(!source.exists());
        for policy in ["any", "valley-free"] {
            for max in [0, 1, 12] {
                let query = json!({"find_critical":"leaf","routing":policy,"max_critical":max,"source_free":true});
                let expected = simulate_oracle(&archive, query.clone()).unwrap();
                let critical = if with_host && policy == "valley-free" {
                    8
                } else {
                    6
                };
                assert!(
                    expected.contains(&format!(": {critical} found")),
                    "{expected}"
                );
                if max > 0 {
                    let lost = if with_host { 7 } else { 5 };
                    assert!(expected.contains(&format!("required in-domain compute pairs lost: {lost}, endpoint pairs lost with the failed vertex: 0, newly isolated surviving GraphIR vertices: 12")),"{expected}");
                }
                for form in [&archive, &archive.join("model.sqlite")] {
                    assert_eq!(simulate(form, query.clone()).unwrap(), expected);
                }
            }
        }
        let (stored, _) = crate::term_graph::load_for_inspect(&archive).unwrap();
        let graph = fabric_engine::term_graph::cable_impact::CableCutIndex::new(&stored)
            .unwrap()
            .graphs;
        assert_eq!(
            fabric_engine::term_graph::analyze::uniform_leaf_failures(
                &stored,
                &graph,
                RoutingPolicy::Any
            )
            .unwrap()
            .is_some(),
            !with_host
        );
    }
}

#[test]
fn two_nics_of_one_host_in_a_domain_count_as_one_lost_device() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let library = std::fs::read_to_string(root.join("libraries/devices/fabric.v"))
        .unwrap()
        .replace(
            "module rt_server(inout wire uplink)",
            "module rt_server(inout wire [1:0] uplink)",
        );
    let mut specs: Value = serde_json::from_slice(
        &std::fs::read(root.join("specifications/illustrative.json")).unwrap(),
    )
    .unwrap();
    let server = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "illustrative.server.v1")
        .unwrap();
    server["interfaces"]["uplink"]["binding"]["terminals"] = json!(["nic0", "nic1"]);
    let mut nic = server["terminals"][0].clone();
    nic["id"] = json!("nic1");
    nic["logical_index"] = json!(1);
    server["terminals"].as_array_mut().unwrap().push(nic);
    let body = RANKED_BACKBONE
        .replacen("wire host_pin;", "wire [1:0] host_pin;", 1)
        .replacen(".a(host_pin),.b(pins[0])", ".a(host_pin[0]),.b(pins[0])", 1)
        .replacen(
            "endmodule",
            "rt_fiber #(.LENGTH_MM(2000)) sibling(.a(host_pin[1]),.b(pins[1]));\nendmodule",
            1,
        );
    let pins = ["row_a", "row_b"]
        .iter()
        .flat_map(|name| (0..2).map(move |i| format!("[get_pins {{{name}/server/uplink[{i}]}}]")))
        .collect::<Vec<_>>()
        .join(" ");
    let source=term_fixture(&[
        ("design.v",body),("fabric.v",library),
        ("leaf_spine.v",std::fs::read_to_string(root.join("libraries/topologies/leaf_spine.v")).unwrap()),
        ("devices.json",specs.to_string()),
        ("constraints.tcl",format!("create_network_domain net\nset_property RT_REACHABILITY_TERMINALS [concat {pins}] [get_domains net]\n")),
        ("design.json",manifest(&["design.v","fabric.v","leaf_spine.v"],&["devices.json"]))
    ]);
    let design = source.path().join("design.v");
    let (_saved, archive) = term_project(&design);
    drop(source);
    assert!(!design.exists());
    let (stored, _) = crate::term_graph::load_for_inspect(&archive).unwrap();
    let graph = fabric_engine::term_graph::cable_impact::CableCutIndex::new(&stored)
        .unwrap()
        .graphs;
    for (name, policy) in [
        ("any", RoutingPolicy::Any),
        ("valley-free", RoutingPolicy::ValleyFree),
    ] {
        let query =
            json!({"find_critical":"leaf","routing":name,"max_critical":8,"source_free":true});
        let expected = simulate_oracle(&archive, query.clone()).unwrap();
        assert_eq!(
            expected
                .matches("1 device(s) cut off, 0 lose redundancy")
                .count(),
            2,
            "{expected}"
        );
        for form in [&archive, &archive.join("model.sqlite")] {
            assert_eq!(simulate(form, query.clone()).unwrap(), expected);
        }
        assert!(
            fabric_engine::term_graph::analyze::uniform_leaf_failures(&stored, &graph, policy)
                .unwrap()
                .is_none()
        );
    }
}
#[test]
fn single_access_port_ranks_against_its_crossbar_by_real_isolation() {
    use crate::ports_term_tests::minimal;
    for (spines, parallel) in [(2usize, 1usize), (2, 7), (3, 5)] {
        let stage = minimal::stage(
            design("minimal-leaf-spine").parent().unwrap(),
            &minimal::Recipe::default(),
        );
        let source = stage.design.clone();
        let up = spines * parallel;
        let mut body=format!("module edge_row(inout wire [{}:0] uplinks); wire [15:0] pins; wire host; assign uplinks=pins[{}:1]; rt_leaf16 leaf(.p(pins)); rt_server server(.uplink(host)); rt_fiber #(.LENGTH_MM(2000)) access_link(.a(host),.b(pins[0])); endmodule\nmodule design; wire [{}:0] a,b; edge_row edge_a(.uplinks(a)); edge_row edge_b(.uplinks(b));\n",up-1,up,up-1);
        for s in 0..spines {
            body += &format!("wire [15:0] upper{s}; rt_spine16 spine{s}(.p(upper{s}));\n");
            for (index, wire) in ["a", "b"].iter().enumerate() {
                for lane in 0..parallel {
                    let source_pin = s * parallel + lane;
                    let dest_pin = index * parallel + lane;
                    body+=&format!("rt_fiber #(.LENGTH_MM(2000)) link_{s}_{index}_{lane}(.a({wire}[{source_pin}]),.b(upper{s}[{dest_pin}]));\n");
                }
            }
        }
        body += "endmodule\n";
        std::fs::write(&source, body).unwrap();
        std::fs::write(source.with_file_name("constraints.tcl"),"create_network_domain net\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins edge_a/server/uplink] [get_pins edge_b/server/uplink]] [get_domains net]\n").unwrap();
        let (_held, archive) = term_project(&source);
        drop(stage);
        assert!(!source.exists());
        for (policy, name) in [
            (RoutingPolicy::Any, "any"),
            (RoutingPolicy::ValleyFree, "valley-free"),
        ] {
            let query =
                json!({"find_critical":"leaf","routing":name,"max_critical":4,"source_free":true});
            let expected = simulate_oracle(&archive, query.clone()).unwrap();
            assert!(expected.contains(": 4 found"), "{expected}");
            assert_eq!(
                expected
                    .matches("2 device(s) cut off, 0 lose redundancy")
                    .count(),
                2,
                "{expected}"
            );
            let ordered: Vec<_> = expected
                .lines()
                .filter(|s| s.contains(" - required in-domain compute pairs lost: "))
                .map(|s| s.contains("(switch crossbar:"))
                .collect();
            let want = match 15 - up {
                0 => vec![false, false, true, true],
                1 => vec![false, true, false, true],
                _ => vec![true, true, false, false],
            };
            assert_eq!(ordered, want, "{expected}");
            for form in [&archive, &archive.join("model.sqlite")] {
                assert_eq!(simulate(form, query.clone()).unwrap(), expected);
            }
            let (stored, _) = crate::term_graph::load_for_inspect(&archive).unwrap();
            let g = fabric_engine::term_graph::cable_impact::CableCutIndex::new(&stored)
                .unwrap()
                .graphs;
            assert!(
                fabric_engine::term_graph::analyze::uniform_leaf_failures(&stored, &g, policy)
                    .unwrap()
                    .is_some(),
                "single attached NIC with {up} exterior ports"
            );
        }
    }
}

#[test]
fn saved_ranking_refusals_use_no_whole_model_expansion() {
    use crate::ports_term_tests::minimal;
    use fabric_engine::model_store::flat_expansions_on_this_thread;
    let stage = minimal::stage(
        design("minimal-leaf-spine").parent().unwrap(),
        &minimal::Recipe::default(),
    );
    let source = stage.design.clone();
    std::fs::write(
        source.with_file_name("constraints.tcl"),
        "set_property RT_SWITCH_TIER endpoint [get_cells {leaf_a}]\n",
    )
    .unwrap();
    let (_saved, project) = term_project(&source);
    drop(stage);
    assert!(!source.exists());
    let (stored, _) = crate::term_graph::load_for_inspect(&project).unwrap();

    let calibration = flat_expansions_on_this_thread();
    drop(stored.fabric().unwrap());
    assert_eq!(flat_expansions_on_this_thread(), calibration + 1);
    let rank = |path: &Path, vertex: Option<&str>| {
        let error = crate::cmd::cmd_simulate(
            Some(path.to_owned()),
            None,
            vec![],
            vertex.map(str::to_owned),
            vec![],
            Some("leaf".into()),
            10,
            fabric_analysis::RoutingPolicy::ValleyFree,
            false,
            false,
        )
        .unwrap_err();
        format!("{error:#}")
    };
    let rank_oracle = |path: &Path, vertex: Option<&str>| {
        let error = crate::cmd::cmd_simulate_graph_oracle(
            path,
            vec![],
            vertex.map(str::to_owned),
            vec![],
            Some("leaf".into()),
            10,
            fabric_analysis::RoutingPolicy::ValleyFree,
            false,
        )
        .unwrap_err();
        format!("{error:#}")
    };
    for vertex in [None, Some("leaf_a")] {
        let expected = rank_oracle(&project, vertex);
        assert!(expected.contains("switch tier 'endpoint'"), "{expected}");
        for input in [&project, &project.join(MODEL_FILE)] {
            let before = flat_expansions_on_this_thread();
            assert_eq!(rank(input, vertex), expected);
            assert_eq!(
                flat_expansions_on_this_thread(),
                before,
                "refusing an unranked tier with vertex cut {vertex:?} expanded the saved model"
            );
        }
    }
}

#[test]
fn saved_device_scope_failures_preserve_named_devices_and_routing() {
    use crate::ports_term_tests::minimal;

    let original = design("minimal-leaf-spine");
    let staged = minimal::stage(original.parent().unwrap(), &minimal::Recipe::default());
    let source = staged.design.clone();
    let (_owner, archive) = term_project(&source);
    drop(staged);
    assert!(!source.exists());

    assert!(seal_of(&archive).graph.is_none());

    for policy in ["any", "valley-free"] {
        for unknown in ["leaf_q", "leaf_a/p0"] {
            let request = json!({"routing":policy, "fail_scope":[unknown]});
            let expected = simulate_oracle(&archive, request.clone());
            let error = expected.as_ref().unwrap_err();
            assert!(error.contains("Nearest names: 'leaf_a'"), "{error}");
            let mut detached = request.clone();
            detached["source_free"] = json!(true);
            detached["no_graphir"] = json!(true);
            for input in [&archive, &archive.join(MODEL_FILE)] {
                assert_same(&simulate(input, detached.clone()), &expected, unknown);
            }
        }
        let vertex = json!({"routing":policy,"fail_vertex":"leaf_a/p0","verbose":true});
        let expected = simulate_oracle(&archive, vertex.clone());
        assert!(expected
            .as_ref()
            .unwrap()
            .contains("Failed GraphIR vertices: 1"));
        let mut detached = vertex;
        detached["source_free"] = json!(true);
        detached["no_graphir"] = json!(true);
        assert_same(
            &simulate(&archive, detached),
            &expected,
            "the exact port is still a vertex",
        );
        for verbose in [false, true] {
            for scopes in [
                vec!["leaf_a"],
                vec!["leaf_a", "leaf_b", "leaf_a"],
                vec!["leaf_a", "leaf_a/"],
            ] {
                let mut request = json!({"routing":policy,"fail_scope":scopes,"verbose":verbose});
                let expected = simulate_oracle(&archive, request.clone());
                let text = expected.as_ref().unwrap();
                assert!(text.contains("Failing scope leaf_a: 1 device(s)"), "{text}");
                assert!(
                    text.contains("17 graph vertices") || text.contains("34 graph vertices"),
                    "{text}"
                );
                assert!(text.contains("Failed part: leaf_a"), "{text}");
                request["source_free"] = json!(true);
                request["no_graphir"] = json!(true);
                for input in [&archive, &archive.join(MODEL_FILE)] {
                    assert_same(
                        &simulate(input, request.clone()),
                        &expected,
                        "a whole switch scope",
                    );
                }
            }
        }
    }
}

#[test]
fn saved_rack_scopes_keep_internal_crossbars_and_placements_distinct() {
    let (_root, archive) = term_project(&design("nvl72-two-racks"));
    let first = "DC/HALL/ROW_0/RACK_0";
    let second = "DC/HALL/ROW_0/RACK_1";
    for scopes in [vec![first], vec![second], vec![first, second]] {
        let request = json!({
            "fail_scope": scopes, "verbose": true,
            "source_free": true, "no_graphir": true, "no_graph_load": true,
        });
        let expected = simulate_oracle(&archive, request.clone());
        let text = expected.as_ref().unwrap();
        // Each rack includes 144 NICs, 2,592 link endpoints and 18 crossbars.
        let vertices = 2754 * scopes.len();
        assert!(
            text.contains(&format!("({vertices} graph vertices)")),
            "{text}"
        );
        for rack in [first, second] {
            assert_eq!(
                text.contains(&format!("{rack}/")),
                scopes.contains(&rack),
                "{text}"
            );
        }
        assert_same(
            &simulate(&archive, request),
            &expected,
            "rack failure with internal switches",
        );
    }

    // Selecting one of those same crossbars by name must cut only that vertex.
    let crossbar = format!("{first}/nvswitch_tray_s1_0/asics[0]/chip#crossbar");
    let request = json!({
        "fail_vertex": crossbar, "verbose": true,
        "source_free": true, "no_graphir": true, "no_graph_load": true,
    });
    let expected = simulate_oracle(&archive, request.clone());
    let text = expected.as_ref().unwrap();
    assert!(text.contains("Failed GraphIR vertices: 1\n"), "{text}");
    assert_same(&simulate(&archive, request), &expected, &crossbar);
}

#[test]
fn saved_scopes_compose_passive_and_overlapping_physical_units() {
    let (authoring, source) = authored_lane_shuffle();
    let (_owner, model) = term_project(&source);
    authoring.close().unwrap();
    assert!(!source.exists());
    assert!(seal_of(&model).graph.is_none());

    let part = "plane/eor/slots[0]/part";
    let leaf = "plane/leaves[0]/leaf";
    let group = "plane/leaves[0]";
    for policy in ["any", "valley-free"] {
        for scopes in [vec![part], vec![leaf, part], vec![group, leaf, part, part]] {
            let mut request = json!({"routing":policy,"fail_scope":scopes,"verbose":true});
            let expected = simulate_oracle(&model, request.clone());
            let words = expected.as_ref().unwrap();
            assert!(
                words.contains(&format!(
                    "Failing scope {part}: 0 device(s), 1 passive part(s)"
                )),
                "{words}"
            );
            if scopes.contains(&leaf) {
                assert!(
                    words.contains(&format!("Failing scope {leaf}: 1 device(s)")),
                    "{words}"
                );
                assert!(words.contains("Failed part:"), "{words}");
            }
            request["source_free"] = json!(true);
            request["no_graphir"] = json!(true);
            for input in [&model, &model.join(MODEL_FILE)] {
                assert_same(
                    &simulate(input, request.clone()),
                    &expected,
                    "composed failure scope",
                );
            }
        }
    }
}

#[test]
fn composed_valley_free_switch_scopes_match_the_physical_graph() {
    let (authoring, source) = crate::term_view_tests::small_2gw_with_halls(1);
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&source).unwrap()).unwrap();
    manifest["parameters"]["FLOORS"] = json!(1);
    manifest["parameters"]["SPINE_HALLS"] = json!(1);
    std::fs::write(&source, manifest.to_string()).unwrap();
    let (_owner, model) = term_project(&source);
    authoring.close().unwrap();
    assert!(!source.exists());
    assert!(seal_of(&model).graph.is_none());
    let (stored, _) = crate::term_graph::load_for_inspect(&model).unwrap();

    let domains =
        fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model).unwrap();
    assert_eq!(domains.len(), 32);
    assert!(domains.iter().all(|domain| domain.members == 72));
    assert!(stored.model.rows.iter().any(|(key, row)| {
        key.table == fabric_model::normalized::Table::DomainDecls
            && row["includes"]
                .as_array()
                .is_some_and(|includes| !includes.is_empty())
    }));

    let row = "DC/single_floor/halls[0]/hall/rows[0]/row";
    let switch = format!("{row}/leaf_racks[0]/rack/groups[0]/group/leaves[0]/leaf");
    let compute = format!("{row}/node_racks[0]/rack/computers[0]/unit");
    let crossbar = format!("{switch}#crossbar");
    let nic = format!("{compute}/n0_0");
    for routing in ["any", "valley-free"] {
        for (selection, name, surviving_pairs, physical) in [
            ("fail_scope", compute.as_str(), 0, "104 graph vertices"),
            (
                "fail_vertex",
                crossbar.as_str(),
                1926,
                "Failed GraphIR vertices: 1",
            ),
            ("fail_vertex", nic.as_str(), 0, "Failed GraphIR vertices: 1"),
        ] {
            let mut request = json!({"routing": routing, "verbose": true});
            request[selection] = if selection == "fail_scope" {
                json!([name])
            } else {
                json!(name)
            };
            let expected = simulate_oracle(&model, request.clone());
            let words = expected.as_ref().unwrap();
            assert!(words.contains(physical), "{words}");
            assert!(
                words.contains(&format!(
                    "Lost required in-domain pairs (routing: {routing}): {surviving_pairs}"
                )),
                "{words}"
            );
            if selection == "fail_vertex" {
                let failed_pairs = if name == nic { 71 } else { 0 };
                assert!(
                    words.contains(&format!(
                        "Required pairs lost with the failed vertex: {failed_pairs} ("
                    )),
                    "{words}"
                );
                assert!(
                    words.contains("Newly isolated surviving GraphIR vertices: 0"),
                    "{words}"
                );
            }
            request["source_free"] = json!(true);
            request["no_graphir"] = json!(true);
            for input in [&model, &model.join(MODEL_FILE)] {
                assert_same(&simulate(input, request.clone()), &expected, name);
            }
        }
    }

    let other_row = switch.replace("/rows[0]/row/", "/rows[1]/row/");
    for (scopes, vertices, isolated, pairs) in [
        (vec![switch.clone()], 73, 36, 1926),
        (
            vec![switch.clone(), other_row, switch.clone()],
            146,
            72,
            2556,
        ),
        (vec![compute.to_owned(), switch.clone()], 177, 35, 1855),
    ] {
        for routing in ["any", "valley-free"] {
            let request = json!({"routing":routing, "fail_scope":scopes, "verbose":true});
            let expected = simulate_oracle(&model, request.clone());
            let words = expected.as_ref().unwrap();
            assert!(
                words.contains(&format!("{vertices} graph vertices")),
                "{words}"
            );
            assert!(
                words.contains(&format!("Result: {isolated} device(s) cut off")),
                "{words}"
            );
            assert!(
                words.contains(&format!(
                    "Newly isolated surviving GraphIR vertices: {isolated}"
                )),
                "{words}"
            );
            assert!(
                words.contains(&format!(
                    "Lost required in-domain pairs (routing: {routing}): {pairs}"
                )),
                "{words}"
            );
            let mut detached = request;
            detached["source_free"] = json!(true);
            detached["no_graphir"] = json!(true);
            for input in [&model, &model.join(MODEL_FILE)] {
                assert_same(
                    &simulate(input, detached.clone()),
                    &expected,
                    "composition through the placed leaves",
                );
            }
        }
    }
}

#[test]
fn saved_valley_free_board_and_mixed_media_cuts_reuse_proved_roles() {
    for (fixture, requests) in [
        (
            "board-pads",
            vec![
                json!({"fail_vertex":"board/C1/2"}),
                json!({"fail_scope":["board/C1"]}),
                json!({"fail_scope":["board"]}),
            ],
        ),
        (
            "nanodc-mixed-media",
            vec![json!({"fail_vertex":"lab/bench/east_station/usb"})],
        ),
    ] {
        let source = design(fixture);
        let authoring = tempfile::tempdir().unwrap();
        copy_dir(source.parent().unwrap(), authoring.path());
        let source = authoring.path().join("design.v");
        let (_archive_owner, archive) = term_project(&source);
        authoring.close().unwrap();
        assert!(!source.exists() && seal_of(&archive).graph.is_none());
        for routing in ["any", "valley-free"] {
            for mut request in requests.clone() {
                request["routing"] = json!(routing);
                request["verbose"] = json!(true);
                let expected = simulate_oracle(&archive, request.clone());
                let independent = expected.as_ref().unwrap();
                assert!(independent.contains(&format!(
                    "Lost required in-domain pairs (routing: {routing}): 0"
                )));
                if request.get("fail_vertex").is_some() {
                    let pairs = match (fixture, routing) {
                        ("board-pads", "any") => 3,
                        ("nanodc-mixed-media", "any") => 2,
                        _ => 0,
                    };
                    assert!(independent.contains(&format!(
                        "Required pairs lost with the failed vertex: {pairs} ("
                    )));
                }
                request["source_free"] = json!(true);
                request["no_graphir"] = json!(true);
                for input in [&archive, &archive.join(MODEL_FILE)] {
                    assert_same(&simulate(input, request.clone()), &expected, fixture);
                }
            }
        }
    }
}

#[test]
fn saved_valley_free_board_conductor_cut_uses_the_actual_removed_vertices() {
    let source = design("board-pads");
    let authoring = tempfile::tempdir().unwrap();
    copy_dir(source.parent().unwrap(), authoring.path());
    let source = authoring.path().join("design.v");
    let (_archive_owner, archive) = term_project(&source);
    authoring.close().unwrap();
    assert!(!source.exists() && seal_of(&archive).graph.is_none());
    use fabric_engine::term_graph::{
        cable_impact::{connection_cuts, CableCutIndex},
        connectivity::Target,
        physical_hops::{Distances, Terminal},
    };
    let stored =
        fabric_engine::model_store::read_sealed(&archive.join(MODEL_FILE), &seal_of(&archive))
            .unwrap();
    let index = CableCutIndex::new(&stored).unwrap();
    let selected = "board/c_C1__2";
    let (cuts, failures) =
        connection_cuts(&index.graphs, &stored.model, &[selected.to_owned()]).unwrap();
    assert_eq!(cuts.len(), 3);
    for cut in cuts {
        let Target::Vertex(vertex) = cut.target else {
            panic!("a board conductor is removed by its owned vertices");
        };
        let at = Distances::new(&index.graphs)
            .owned(Terminal {
                path: cut.path,
                vertex,
            })
            .unwrap();
        assert!(failures.terminal_failed(&at));
    }
    let (path, _, unrelated) = index.graphs.resolve_conductor("board/c_C1__1").unwrap();
    assert_eq!(unrelated.vertices.len(), 3);
    for &vertex in &unrelated.vertices {
        assert!(!failures.terminal_failed(&Terminal {
            path: path.clone(),
            vertex
        }));
    }

    for routing in ["any", "valley-free"] {
        let mut request = json!({
            "fail_cable": ["board/c_C1__2"],
            "routing": routing,
            "verbose": true
        });
        let expected = simulate_oracle(&archive, request.clone());
        assert!(expected
            .as_ref()
            .unwrap()
            .contains("Failed physical vertices: 3"));
        eprintln!("{routing} conductor: {}", expected.as_ref().unwrap());
        request["source_free"] = json!(true);
        request["no_graphir"] = json!(true);
        for input in [&archive, &archive.join(MODEL_FILE)] {
            assert_same(&simulate(input, request.clone()), &expected, routing);
        }
    }
}

#[test]
fn saved_valley_free_board_cut_keeps_the_unranked_tier_error() {
    let source = design("site-to-die");
    let authoring = tempfile::tempdir().unwrap();
    copy_dir(source.parent().unwrap(), authoring.path());
    let source = authoring.path().join("design.v");
    let (_owner, archive) = term_project(&source);
    authoring.close().unwrap();
    assert!(!source.exists());
    let mut request = json!({
        "fail_cable": ["SITE/hall/row/rack_to_rack"],
        "routing": "valley-free"
    });
    let expected = simulate_oracle(&archive, request.clone());
    assert!(expected
        .as_ref()
        .unwrap_err()
        .contains("switch tier 'access' has no leaf/spine/core role"));
    request["source_free"] = json!(true);
    request["no_graphir"] = json!(true);

    assert!(seal_of(&archive).graph.is_none());
    for input in [&archive, &archive.join(MODEL_FILE)] {
        assert_same(&simulate(input, request.clone()), &expected, "generic tier");
    }
}

#[test]
fn ranked_failures_follow_domain_members_contributed_by_child_racks() {
    let author = tempfile::tempdir().unwrap();
    copy_dir(design("site-to-die").parent().unwrap(), author.path());
    let network = author.path().join("site-and-network.json");
    let specification = std::fs::read_to_string(&network).unwrap();
    std::fs::write(
        network,
        specification.replace(r#""switch_tier": "access""#, r#""switch_tier": "leaf""#),
    )
    .unwrap();
    let constraints = author.path().join("constraints.tcl");
    let mut script = std::fs::read_to_string(&constraints).unwrap();
    let start = script.find("create_network_domain data").unwrap();
    let end = script.find("# Recovery:").unwrap();
    script.replace_range(
        start..end,
        r#"
current_block st_rack {
    create_network_domain data
    set nics {}
    for {set n 0} {$n < 2} {incr n} {
        lappend nics {*}[get_pins [format {nodes[%d]/node/nic} $n]]
    }
    set_property RT_REACHABILITY_TERMINALS $nics [get_domains data]
}
current_block st_row {
    create_network_domain data
    set pieces {}
    for {set r 0} {$r < 2} {incr r} {
        lappend pieces {*}[get_domains [format {racks[%d]/rack:data} $r]]
    }
    set_property RT_REACHABILITY_TERMINALS $pieces [get_domains data]
}
"#,
    );
    std::fs::write(constraints, script).unwrap();
    let source = author.path().join("design.v");
    let archives = [term_project(&source), physical_project(&source)];
    author.close().unwrap();

    for mut request in [
        json!({"fail_vertex": "SITE/feed"}),
        json!({"fail_scope": ["SITE/hall/row/racks[0]/rack"]}),
        json!({"fail_cable": ["SITE/hall/feeds[0]/ups_to_pdu"]}),
    ] {
        request["routing"] = json!("valley-free");
        request["verbose"] = json!(true);
        request["source_free"] = json!(true);
        let expected = simulate_oracle(&archives[0].1, request.clone()).unwrap();
        assert!(expected.contains("Lost required in-domain pairs (routing: valley-free)"));
        request["no_graphir"] = json!(true);
        for (_, dir) in &archives {
            for path in [dir.clone(), dir.join(MODEL_FILE)] {
                assert_same(
                    &simulate(&path, request.clone()),
                    &Ok(expected.clone()),
                    "rack domain",
                );
            }
        }
    }
}

#[test]
fn ranked_site_to_die_failures_match_the_saved_physical_owners() {
    let author = tempfile::tempdir().unwrap();
    copy_dir(design("site-to-die").parent().unwrap(), author.path());
    let network = author.path().join("site-and-network.json");
    let original = std::fs::read_to_string(&network).unwrap();
    let ranked = original.replace(r#""switch_tier": "access""#, r#""switch_tier": "leaf""#);
    assert_ne!(ranked, original);
    std::fs::write(network, ranked).unwrap();
    let source = author.path().join("design.v");
    let archives = [term_project(&source), physical_project(&source)];
    author.close().unwrap();
    for (name, mut request, lost_graph_pairs) in [
        ("SITE/feed/out", json!({"fail_vertex": "SITE/feed/out"}), 76),
        (
            "SITE/hall/row/racks[0]/rack",
            json!({"fail_scope": ["SITE/hall/row/racks[0]/rack"]}),
            15930,
        ),
    ] {
        request["routing"] = json!("valley-free");
        request["verbose"] = json!(true);
        request["source_free"] = json!(true);
        request["no_graphir"] = json!(true);
        let oracle = simulate_oracle(&archives[0].1, request.clone()).unwrap();
        assert!(oracle.contains(&format!("Lost graph-vertex pairs: {lost_graph_pairs}")));
        for (_, archive) in &archives {
            for input in [archive.clone(), archive.join(MODEL_FILE)] {
                assert_same(
                    &simulate(&input, request.clone()),
                    &Ok(oracle.clone()),
                    name,
                );
            }
        }
    }
    let (_independent_dir, independent) = crate::term_graph_tests::query_graph(&archives[1].1);
    crate::term_graph_tests::assert_saved_reachability_matches_graphir(
        &archives[1].1,
        &independent,
        [(292, 292), (10, 292)],
    );
    // The power-feed and rack cuts lose no surviving ranked pairs. Check
    // each blocked or passive vertex as well, including the panels
    // and the conductors enclosed by a computer that block transit.
    use fabric_analysis::routing::RoutingView;
    use fabric_analysis::valley_free_summary::VertexClass;
    use fabric_engine::term_graph::{
        cable_impact::CableCutIndex,
        local_graph::classify_unranked_compute_interiors,
        physical_hops::{Distances, Terminal},
    };
    let (stored, _) = crate::term_analyze::load_verified_with_seal(&archives[1].1).unwrap();
    let mut index = CableCutIndex::new(&stored).unwrap();
    let graphs = &mut index.graphs;
    classify_unranked_compute_interiors(graphs, &stored.model);
    let distances = Distances::new(graphs);
    let owners = crate::term_simulate::vertex::Selector::new(graphs, &stored.model).unwrap();
    let routing = RoutingView::new(&independent, RoutingPolicy::ValleyFree).unwrap();
    let (mut blocked, mut passive) = (0, 0);
    for (vertex, expected) in independent.vertices().zip(routing.vertex_classes()) {
        if !matches!(expected, VertexClass::Blocked | VertexClass::Passive) {
            continue;
        }
        let (path, _, local) = graphs.resolve_terminal(vertex.path()).unwrap();
        let at = distances
            .owned(Terminal {
                path,
                vertex: local,
            })
            .unwrap();
        assert_eq!(
            owners.routing_class(&distances, &at),
            Some(expected),
            "{}",
            vertex.path()
        );
        blocked += usize::from(expected == VertexClass::Blocked);
        passive += usize::from(expected == VertexClass::Passive);
    }
    assert_eq!((blocked, passive), (316, 16));
}
