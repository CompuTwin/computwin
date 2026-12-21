//! In-process tests of `validate` on a sealed term model within its bound (RT-ARCH-833 piece R6).
//!
//! The law: within its bound a term project prints, for `validate`, what the flat project of the
//! same design prints, byte for byte, and ends with the same status. The command prints to the
//! process's standard output, so each run is a child of this test binary (`law_child`, run with
//! `--nocapture`) whose output between two marker lines is the output compared.
use crate::cli::ValidateFormat;
use crate::cmd::{cmd_validate, AuthorityPolicy};
use crate::term_graph::{MODEL_FILE, SEAL_FILE};
use crate::term_graph_tests::{copy_dir, design, query_graph, seal_of, term_project, SMALL};
use fabric_engine::model_store::{self, StoredModel};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const BEGIN: &str = "<<<r6-output>>>";
const END_OK: &str = "<<<r6-ok>>>";
const END_ERR: &str = "<<<r6-error>>>";

/// What one run printed and how it ended: `Ok(output)` or `Err(output and the error words)`.
type Ran = std::result::Result<String, String>;

/// The one place that lists what is not compared, and why: the wall time of the run (`in 12ms` on
/// the result line, `"duration_ms": 12` in the two documents), which is a fact about the run and
/// not about the model. Nothing else is stripped: `validate` prints no path and no digest of the
/// model file.
pub(crate) fn comparable(output: &str) -> String {
    output
        .lines()
        .map(|line| {
            if line.starts_with("Result: ") {
                // `Result: PASS (...) in 12ms: reasons`
                if let Some((before, after)) = line.split_once(" in ") {
                    if let Some((_, tail)) = after.split_once("ms") {
                        return format!("{before} in <ms>{tail}");
                    }
                }
            }
            let line = line;
            blank_duration(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `"duration_ms": 12` (the json document) and `"duration_ms":"12"` (the ledger) read as
/// `"duration_ms":<ms>`.
fn blank_duration(line: &str) -> String {
    const KEY: &str = "\"duration_ms\":";
    let Some(at) = line.find(KEY) else {
        return line.to_owned();
    };
    let (head, rest) = line.split_at(at + KEY.len());
    let rest = rest.trim_start();
    let quoted = rest.starts_with('"');
    let rest = rest.trim_start_matches('"');
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let rest = &rest[digits..];
    let rest = if quoted {
        rest.strip_prefix('"').unwrap_or(rest)
    } else {
        rest
    };
    format!("{head}<ms>{}", blank_duration(rest))
}

/// Run `validate` with `spec` in a child of this test binary and return its output.
fn run_child(spec: &Value) -> Ran {
    run_child_timed(spec, false).0
}

/// [`run_child`], with the child's stage timing (`COMPUTWIN_STAGE_TIMING`) when `timing`, and the
/// child's standard error.
fn run_child_timed(spec: &Value, timing: bool) -> (Ran, String) {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "term_validate_tests::law_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("R6_CHILD", spec.to_string())
        .env_remove("RUST_LOG");
    if timing {
        command.env("COMPUTWIN_STAGE_TIMING", "1");
    }
    if spec["source_free"] == json!(true) {
        command.env("COMPUTWIN_YOSYS", "/no-authoring-tool-for-saved-nanodc");
    }
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    (ran_of(&output), stderr)
}

fn ran_of(output: &std::process::Output) -> Ran {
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
        panic!(
            "the child did not finish:\n{text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    }
}

/// The child: runs when `R6_CHILD` names a command, does nothing otherwise.
#[test]
fn law_child() {
    let Ok(spec) = std::env::var("R6_CHILD") else {
        return;
    };
    let spec: Value = serde_json::from_str(&spec).unwrap();
    let dir = PathBuf::from(spec["dir"].as_str().unwrap());
    let denied: Vec<String> = spec["deny"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default();
    let format = match spec["format"].as_str() {
        Some("json") => ValidateFormat::Json,
        Some("validation-report-v1") => ValidateFormat::ValidationReportV1,
        _ => ValidateFormat::Text,
    };
    println!("{BEGIN}");
    let expansions = model_store::flat_expansions_on_this_thread();
    let result = if spec["inspect"] == json!(true) {
        crate::cmd::cmd_inspect(&dir)
    } else if spec["oracle"] == json!(true) {
        crate::cmd::cmd_validate_graph_oracle(
            &dir,
            spec["checks"].as_str(),
            &denied,
            format,
            if spec["require_checked"] == json!(true) {
                AuthorityPolicy::RequireChecked
            } else {
                AuthorityPolicy::DiagnosticReview
            },
        )
    } else {
        cmd_validate(
            &dir,
            spec["checks"].as_str().map(str::to_owned),
            &denied,
            format,
            None,
            if spec["require_checked"] == json!(true) {
                AuthorityPolicy::RequireChecked
            } else {
                AuthorityPolicy::DiagnosticReview
            },
            Default::default(),
            spec["sources"].as_str().map(Path::new),
        )
    };
    if spec["source_free"] == json!(true) {
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
    // With the stage timing on, the last line says what the process peaked at.
    fabric_model::stage_timing::mark("validate_child_done");
    match result {
        Ok(()) => println!("{END_OK}"),
        Err(error) => println!("{END_ERR} {error:#}"),
    }
}

/// One invocation: the format, a `--checks` filter and the denied warnings.
#[derive(Clone, Default)]
struct Mode {
    format: &'static str,
    checks: Option<&'static str>,
    deny: Vec<&'static str>,
}

fn validate(dir: &Path, mode: &Mode) -> Ran {
    run_child(&json!({
        "dir": dir,
        "format": mode.format,
        "checks": mode.checks,
        "deny": mode.deny,
    }))
}

fn validate_oracle(dir: &Path, mode: &Mode) -> Ran {
    run_child(&json!({
        "dir": dir,
        "oracle": true,
        "format": mode.format,
        "checks": mode.checks,
        "deny": mode.deny,
    }))
}

fn oracle_child(dir: &Path, checks: Option<&str>, require_checked: bool) -> Ran {
    run_child(&json!({
        "dir": dir,
        "oracle": true,
        "format": "json",
        "checks": checks,
        "require_checked": require_checked,
    }))
}

fn oracle_report(dir: &Path, checks: Option<&str>, require_checked: bool) -> Value {
    let output =
        oracle_child(dir, checks, require_checked).unwrap_or_else(|e| panic!("{dir:?}: {e}"));
    serde_json::from_str(&output.replace("<ms>", "0")).unwrap()
}

fn try_build_archive_mode(
    source: &Path,
    mode: fabric_model::optical::ConstraintMode,
) -> anyhow::Result<(tempfile::TempDir, PathBuf)> {
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("built.graph");
    crate::snapshot_compiler::build_archive(source, &archive, mode, false)?;
    Ok((root, archive))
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

const FORMATS: [&str; 3] = ["text", "json", "validation-report-v1"];
const OPT_IN: &str = "graph.fabric_only_n_minus_1_resilience";
const OPT_IN_PER_NIC: &str = "graph.fabric_only_n_minus_1_per_nic_resilience";
/// A check every small design has as a warning row (its modeled cable reach is unassessed).
const WARNED: &str = "verify.CableLengthFeasibility";
const MODES_PER_FORMAT: usize = 7;

/// The modes of `validate` the law is held on: the default, `--checks` filters, each opt-in check
/// alone and both beside a prefix, and `--deny-warning` on a warning the design has, in each
/// format.
fn modes() -> Vec<(String, Mode)> {
    let mut modes = Vec::new();
    for format in FORMATS {
        let with = |checks: Option<&'static str>, deny: Vec<&'static str>| Mode {
            format,
            checks,
            deny,
        };
        modes.push((format!("{format} default"), with(None, vec![])));
        modes.push((
            format!("{format} --checks graph."),
            with(Some("graph."), vec![]),
        ));
        modes.push((
            format!("{format} --checks verify.,graph.no_bridges"),
            with(Some("verify.,graph.no_bridges"), vec![]),
        ));
        modes.push((format!("{format} opt-in"), with(Some(OPT_IN), vec![])));
        modes.push((
            format!("{format} opt-in per NIC"),
            with(Some(OPT_IN_PER_NIC), vec![]),
        ));
        modes.push((
            format!("{format} both opt-in with graph."),
            with(
                Some(
                    "graph.,graph.fabric_only_n_minus_1_resilience,\
                     graph.fabric_only_n_minus_1_per_nic_resilience",
                ),
                vec![],
            ),
        ));
        modes.push((format!("{format} --deny-warning"), with(None, vec![WARNED])));
    }
    modes
}

/// Within its bound, `validate <term project>` prints what `validate <flat project>` prints of the
/// same source, byte for byte, and ends the same way: in every format, with `--checks` filters,
/// with each opt-in check and with `--deny-warning` on a warning the design has (all three small
/// designs have warning rows, among them `verify.CableLengthFeasibility`; the denied one fails the
/// run on both projects).
#[test]
fn validate_on_a_term_project_prints_what_the_flat_project_prints() {
    // The three small designs, and the 2GW fixture staged small: a design with internal components
    // (node racks of computers and NVLink switch trays) that builds both ways.
    let (_staged, small_2gw) = crate::term_view_tests::small_2gw();
    let mut designs: Vec<(String, PathBuf)> = SMALL
        .iter()
        .map(|name| ((*name).to_owned(), design(name)))
        .collect();
    designs.push(("hyperscale-2gw-small".to_owned(), small_2gw));
    for (name, path) in designs {
        let (_term_root, term) = term_project(&path);
        let mut compared = 0;
        let mut denied_failed = 0;
        for (label, mode) in modes() {
            let (got, want) = (validate(&term, &mode), validate_oracle(&term, &mode));
            assert_same(&got, &want, &format!("{name}, {label}"));
            let (Ok(text) | Err(text)) = &got;
            assert!(
                !text.contains("validate.rederivation"),
                "{name}, {label}: a recomputed report has no row that says it was not"
            );
            if !mode.deny.is_empty() {
                assert!(
                    got.is_err(),
                    "{name}, {label}: the denied warning fails the run"
                );
                denied_failed += 1;
            }
            compared += 1;
        }
        assert_eq!(compared, FORMATS.len() * MODES_PER_FORMAT, "{name}");
        assert_eq!(denied_failed, FORMATS.len(), "{name}");
    }
}

#[test]
fn saved_nanodc_domains_match_flat_and_open_usb_is_rejected_by_both_producers() {
    let source = design("nanodc-mixed-media");
    let sources = tempfile::tempdir().unwrap();
    copy_dir(source.parent().unwrap(), sources.path());
    let staged = sources.path().join("design.v");
    let (_term_root, term) = term_project(&staged);
    assert!(!term.join("meta.json").is_file());

    let held = model_store::read_sealed(&term.join(MODEL_FILE), &seal_of(&term)).unwrap();
    assert!(held.model.rows.keys().all(|row| !matches!(
        row.table,
        fabric_model::normalized::Table::ComponentStandIns
            | fabric_model::normalized::Table::ComponentOmissions
    )));
    let tray = &held.bindings.specifications["nanodc-mixed-media.compute-tray.v1"];
    assert_eq!(tray["modes"][0]["protocol"], "uart");
    assert_eq!(tray["terminals"][0]["connector"], "BenchUart3Socket");

    for file in [
        "design.v",
        "design.json",
        "specifications.json",
        "constraints.tcl",
    ] {
        std::fs::remove_file(sources.path().join(file)).unwrap();
    }
    let saved = |dir: &Path| {
        run_child(&json!({
            "dir": dir,
            "format": "text",
            "checks": "graph.full_mesh_reachability,graph.fabric_only_reachability,graph.no_partitions",
            "source_free": true,
        })).unwrap()
    };
    let want = run_child(&json!({
        "dir": term,
        "oracle": true,
        "format": "text",
        "checks": "graph.full_mesh_reachability,graph.fabric_only_reachability,graph.no_partitions",
    }))
    .unwrap();
    let got = saved(&term);
    fn graph_row(report: &str, check: &str) -> String {
        report
            .lines()
            .find(|line| line.split_whitespace().any(|part| part == check))
            .unwrap_or_else(|| panic!("missing {check}: {report}"))
            .trim()
            .to_owned()
    }
    for (check, subjects) in [
        (
            "graph.full_mesh_reachability",
            &[
                "data_a: 3 NICs",
                "data_b: 3 NICs",
                "management_usb: 3 USB endpoints",
            ][..],
        ),
        (
            "graph.fabric_only_reachability",
            &[
                "data_a: 3 NICs",
                "data_b: 3 NICs",
                "management_usb) are assessed by graph.full_mesh_reachability",
            ][..],
        ),
        (
            "graph.no_partitions",
            &["3 connected components", "data_a, data_b, management_usb"][..],
        ),
    ] {
        let expected = graph_row(&want, check);
        assert!(expected.contains("PASS"), "{expected}");
        assert!(
            subjects.iter().all(|subject| expected.contains(subject)),
            "{expected}"
        );
        assert_eq!(graph_row(&got, check), expected);
    }

    let bridges = |dir: &Path| {
        let report = run_child(&json!({
            "dir": dir,
            "format": "json",
            "checks": "graph.no_bridges",
            "source_free": true,
        }))
        .unwrap();
        serde_json::from_str::<Value>(&report.replace("<ms>", "0")).unwrap()["checks"].clone()
    };
    let flat_bridges = oracle_report(&term, Some("graph.no_bridges"), false)["checks"].clone();
    assert_eq!(bridges(&term), flat_bridges);
    assert_eq!(flat_bridges.as_array().unwrap().len(), 1);
    let details = flat_bridges[0]["details"].as_object().unwrap();
    assert_eq!(details["endpoint_attachment_cable_bridges"], json!(10));
    assert_eq!(details["fabric_cable_bridges"], json!(0));
    let samples = details["sample_attachment_bridges"].as_array().unwrap();
    assert_eq!(samples.len(), 10);
    for link in [
        "lab/bench/operator_station/hub/net/p0",
        "lab/bench/operator_station/hub/net/p1",
    ] {
        assert!(samples.contains(&json!(link)), "{samples:?}");
    }

    let broken = tempfile::tempdir().unwrap();
    copy_dir(source.parent().unwrap(), broken.path());
    let manifest = broken.path().join("design.json");
    let mut input: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    input["parameters"]["OPEN_USB"] = json!(1);
    std::fs::write(manifest, input.to_string()).unwrap();
    let broken = broken.path().join("design.v");
    let term_error = try_build_archive_mode(&broken, Default::default())
        .err()
        .expect("archive compiler accepted the open USB leg");
    let message = format!("{term_error:#}");
    for expected in [
        "domain:management_usb",
        "lab/bench/east_station/usb",
        "lab/bench/operator_station/usb0",
        "unreachable",
    ] {
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn nanodc_usb_hop_bound_counts_cables_and_internal_hub_spokes() {
    let source = design("nanodc-mixed-media");
    let sources = tempfile::tempdir().unwrap();
    copy_dir(source.parent().unwrap(), sources.path());
    let staged = sources.path().join("design.v");
    let constraints = sources.path().join("constraints.tcl");
    let original = std::fs::read_to_string(&constraints).unwrap();
    let set_cap = |cap| {
        std::fs::write(
            &constraints,
            format!(
                "{original}\nset_property RT_MAX_HOP_COUNT {cap} [get_domains management_usb]\n"
            ),
        )
        .unwrap();
    };

    set_cap(3);
    let term = try_build_archive_mode(&staged, Default::default())
        .err()
        .expect("archive compiler accepted a three-hop cap on a four-edge path");
    let expected = "hop domain domain:management_usb: path lab/bench/east_station/usb -> \
                    lab/bench/west_station/usb is 4 graph-edge hops, exceeding 3";
    let term = format!("{term:#}");
    assert!(term.contains(expected), "{term}");

    set_cap(4);
    try_build_archive_mode(&staged, Default::default()).unwrap();
}

/// The opt-in check comes out of the same recomputation as on the flat path, in the place the flat
/// report has it: a row of the report after the graph rows the report always has, not a row of the
/// stored model.
#[test]
fn the_opt_in_check_is_a_recomputed_row_in_the_place_the_flat_report_has_it() {
    let (_root, term) = term_project(&design("lane-shuffle-800g"));
    let mode = Mode {
        format: "text",
        checks: Some("graph."),
        deny: vec![],
    };
    let plain = validate(&term, &mode).unwrap();
    // The design's single-homed devices fail the check: the run ends in a failure that has
    // printed its rows.
    let (Ok(opted) | Err(opted)) = validate(
        &term,
        &Mode {
            checks: Some("graph.,verify.,graph.fabric_only_n_minus_1_resilience"),
            ..mode
        },
    );
    assert!(!plain.contains(OPT_IN), "{plain}");
    let rows: Vec<&str> = opted
        .lines()
        .filter(|line| line.starts_with("  "))
        .collect();
    let at = |needle: &str| rows.iter().position(|row| row.contains(needle)).unwrap();
    // After the graph rows the report always has, before the rest.
    assert!(at("graph.uniform_degree") < at(OPT_IN), "{opted}");
    assert!(at(OPT_IN) < at("verify.CableLengthFeasibility"), "{opted}");
}

/// Compare the complete failed report, including the physical archive's clause replay.
fn assert_physical_failure(archive: &Path, actual: Ran, reference: &str) {
    let actual = actual.expect_err("the saved design must reproduce the reference failure");
    let (actual_doc, actual_error) = actual.split_once("\nERROR").unwrap();
    let (reference_doc, reference_error) = reference.split_once("\nERROR").unwrap();
    let parse = |text: &str| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();
    let (_, db) = model_store::physical::open_archive(archive).unwrap();
    let clauses = model_store::physical::replay_authored_clauses(&db).unwrap();
    let mut expected = parse(reference_doc);
    expected["authored_replay"] = serde_json::to_value(clauses).unwrap();
    assert_eq!(parse(actual_doc), expected);
    assert_eq!(actual_error, reference_error);
}

/// An untrusted certificate can claim the freshly resealed ID. The report must
/// still be rejected on its merits after this outer identity check succeeds.
fn claim_report_certificate(original: &Path, forged: &Path) {
    use fabric_trust::native_certificate::{read_native_certificate, write_native_certificate};
    use fabric_trust::native_term_certificate::TERM_IDENTITY_PREFIX;
    let mut certificate = read_native_certificate(original).unwrap();
    assert_eq!(
        certificate.fabric_identity,
        format!("{TERM_IDENTITY_PREFIX}{}", seal_of(original).model_id)
    );
    certificate.fabric_identity = format!("{TERM_IDENTITY_PREFIX}{}", seal_of(forged).model_id);
    write_native_certificate(forged, &certificate).unwrap();
}

/// Change only the published report, using the archive's own storage format.
fn resealed_checks_with(
    root: &Path,
    archive: &Path,
    change: impl FnOnce(&mut Vec<Value>),
) -> PathBuf {
    resealed_physical_with(root, archive, |tx| {
        let mut checks: Vec<Value> = tx
            .prepare("select result from validation order by position")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|row| serde_json::from_str(&row.unwrap()).unwrap())
            .collect();
        change(&mut checks);
        tx.execute("delete from validation", []).unwrap();
        for (position, row) in checks.iter().enumerate() {
            tx.execute(
                "insert into validation(position,result) values(?,?)",
                rusqlite::params![i64::try_from(position).unwrap(), row.to_string()],
            )
            .unwrap();
        }
    })
}

fn resealed_physical_with(
    root: &Path,
    archive: &Path,
    change: impl FnOnce(&rusqlite::Transaction<'_>),
) -> PathBuf {
    let original = seal_of(archive);
    let out = root.join("resealed");
    copy_dir(archive, &out);
    let path = out.join(MODEL_FILE);
    let mut db = rusqlite::Connection::open(&path).unwrap();
    let tx = db.transaction().unwrap();
    change(&tx);
    tx.commit().unwrap();
    drop(db);
    let seal = model_store::physical::seal(&path).unwrap();
    // The physical identity covers every byte, including all ordered findings.
    assert_ne!(seal.sha256, original.sha256);
    assert_eq!(seal.model_id, format!("sha256:{}", seal.sha256));
    std::fs::write(out.join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
    out
}

#[path = "../../fabric-engine/tests/support/board_ownership.rs"]
mod board_ownership;

#[test]
fn detached_partitions_count_independent_and_enclosed_board_placements() {
    use board_ownership::{stage_board_ownership, BoardScope};
    for (scope, count) in [
        (BoardScope::Shared, 6),
        (BoardScope::Variant, 6),
        (BoardScope::NoConstraints, 8),
    ] {
        staged_validation_rejects_a_resealed_change(
            stage_board_ownership("board", scope),
            "graph.no_partitions",
            true,
            "details",
            |row| {
                let idle = &mut row["details"]["components_without_endpoints_or_switches"];
                assert_eq!(*idle, count);
                *idle = json!(count / 2);
            },
        );
    }
}

#[test]
fn board_placement_variants_share_wiring_only_when_every_wiring_fact_matches() {
    use board_ownership::{stage_board_ownership, BoardScope};
    use fabric_engine::build::power_budget::{conductor_variant_terms, wiring_variant_terms};
    use fabric_model::normalized::Table;

    let source = stage_board_ownership("board", BoardScope::Variant);
    let (_owner, archive) = term_project(&source.path().join("design.v"));
    source.close().unwrap();
    let model =
        model_store::read_normalized(&archive.join(MODEL_FILE), &seal_of(&archive)).unwrap();
    let (variant, base) = model
        .terms
        .iter()
        .find_map(|(&term, variant)| variant.variant_of.map(|base| (term, base)))
        .unwrap();
    assert_eq!(
        wiring_variant_terms(&model),
        Some([variant, base].into_iter().collect())
    );
    assert!(conductor_variant_terms(&model).is_none());

    for (field, replacement) in [("placement", json!({})), ("ports", json!([]))] {
        let mut changed = model.clone();
        let (_, row) = changed
            .rows
            .iter_mut()
            .find(|(key, _)| key.term == variant && key.table == Table::TopoInstances)
            .unwrap();
        let part = row["topology"]["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|part| part["id"] == "U1")
            .unwrap();
        part[field] = replacement;
        assert!(wiring_variant_terms(&changed).is_none(), "{field}");
    }
}

#[test]
fn board_placement_variants_keep_explicit_cable_geometry_distinct() {
    use board_ownership::{stage_board_ownership, BoardScope};
    use fabric_model::optical::ConstraintMode;

    let report = |input: &Path| {
        let output = run_child(&json!({"dir":input,"format":"json","source_free":true})).unwrap();
        serde_json::from_str::<Value>(&output.replace("<ms>", "0")).unwrap()
    };
    for right_mm in [1500, 3000] {
        let staged = stage_board_ownership("board", BoardScope::Variant);
        let source = staged.path().join("design.v");
        let design = std::fs::read_to_string(&source).unwrap().replace(
            "module design;",
            "(* rt_spec=\"test.board-site.v1\" *) module board_site;",
        );
        std::fs::write(
            &source,
            format!("{design}\nmodule design; board_site site(); endmodule\n"),
        )
        .unwrap();
        let specifications = staged.path().join("specifications.json");
        let mut specs: Value =
            serde_json::from_slice(&std::fs::read(&specifications).unwrap()).unwrap();
        specs["components"].as_array_mut().unwrap().push(json!({
            "id":"test.board-site.v1","revision":"1","kind":"datacenter",
            "source":{"title":"Fixture geometry","reference":"fixture","revision":"1"},
            "physical_context":{
                "facility":{"units":"m","rooms":[{
                    "id":"room","bounds":{"min":[0,0,0],"max":[10,10,10]}
                }]},
                "pathways":[],
                "route_policies":[]
            }
        }));
        std::fs::write(specifications, specs.to_string()).unwrap();
        let constraints = staged.path().join("constraints.tcl");
        let script = std::fs::read_to_string(&constraints)
            .unwrap()
            .replace("{board/", "{site/board/")
            .replace("{enclosed/", "{site/enclosed/")
            .replace("get_cells board/", "get_cells site/board/")
            .replace("get_cells enclosed/", "get_cells site/enclosed/");
        std::fs::write(constraints, format!(
            "{script}\nset_property RT_CONNECTOR_POSITION_MM {{1000 1000 1000}} [get_pins site/a_host/uplink]\n\
             set_property RT_CONNECTOR_POSITION_MM {{{right_mm} 1000 1000}} [get_pins site/b_host/uplink]\n"
        )).unwrap();
        if right_mm == 3000 {
            let term = try_build_archive_mode(&source, ConstraintMode::Strict).unwrap_err();
            let message = format!("{term:#}");
            assert!(message.contains("site/lead"), "{message}");
            assert!(message.contains("straight-line span 2 m"), "{message}");
            continue;
        }
        let (saved_owner, saved) = term_project(&source);
        staged.close().unwrap();

        let find = |document: &Value, name: &str| {
            document["checks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["check_name"] == name)
                .cloned()
        };
        let flat = oracle_report(&saved, None, false);
        let detached = report(&saved);
        let name = "verify.CableLengthFeasibility";
        let expected = find(&flat, name).unwrap();
        assert_eq!(
            expected["details"]["exact_position_assessed_cable_count"],
            1
        );
        assert_eq!(expected["details"]["under_reach_cable_count"], 0);
        assert_eq!(find(&detached, name), Some(expected));
        let coverage = find(&detached, "validate.rederivation").unwrap();
        assert!(coverage["message"].as_str().unwrap().contains(name));

        let forged = resealed_checks_with(saved_owner.path(), &saved, |checks| {
            let row = checks
                .iter_mut()
                .find(|row| row["check_name"] == name)
                .unwrap();
            row["details"]["exact_position_assessed_cable_count"] = json!(0);
        });
        let error = run_child(&json!({
            "dir":forged, "format":"json", "source_free":true, "checks":"graph.no_partitions"
        }))
        .unwrap_err();
        assert!(
            error.contains("the stored check verify.CableLengthFeasibility differs"),
            "{error}"
        );
    }
}

#[test]
fn empty_switch_degree_requires_agreement_between_owner_and_graph_rows() {
    use fabric_engine::term_graph::{derive::SWITCHING, Val};
    use fabric_model::normalized::Table;

    let (_owner, dir) = term_project(&design("board-pads"));
    let load = || model_store::read_sealed(&dir.join(MODEL_FILE), &seal_of(&dir)).unwrap();
    let degree = crate::term_certificate::rederive_uniform_degree;
    let mut stored = load();
    assert!(!stored.model.root_facts.contains_key("switch_tiers"));
    assert!(degree(&stored).unwrap().is_some());

    let (_, instance) = stored
        .model
        .rows
        .iter_mut()
        .find(|(key, _)| key.table == Table::TopoInstances)
        .unwrap();
    instance["topology"]["components"][0]["kind"] = json!("switch");
    assert!(degree(&stored).unwrap().is_none());

    let mut stored = load();
    let mut vertex = stored.graph.rows("tg_vertex")[0].clone();
    vertex[6] = Val::Int(SWITCHING);
    stored.graph.push("tg_vertex", vertex);
    assert!(degree(&stored).unwrap().is_none());

    let mut stored = load();
    stored
        .model
        .root_facts
        .insert("switch_tiers".into(), Value::Null);
    assert!(degree(&stored).unwrap().is_none());
}

#[test]
fn saved_facility_geometry_without_route_claims_rederives_the_complete_report() {
    use fabric_engine::build::fixed_routes_terms::{stored_findings, STORED_FACT};

    let parse = |text: &str| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();
    let validate = |path: &Path| run_child(&json!({"dir":path,"format":"json","source_free":true}));
    for name in [
        "facility-evolution-01_ideal",
        "facility-evolution-05_segment_limited_split",
    ] {
        let staged = tempfile::tempdir().unwrap();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repo.join(shared), staged.path().join(shared)).unwrap();
        }
        let project = staged.path().join("examples/designs").join(name);
        copy_dir(design(name).parent().unwrap(), &project);
        let source = project.join("design.v");
        let (_archive_owner, archive) = term_project(&source);
        let positioned = name.ends_with("ideal").then(|| {
            let tcl = project.join("constraints.tcl");
            let mut script = std::fs::read_to_string(&tcl).unwrap();
            script.push_str("\nset_property RT_CONNECTOR_POSITION_MM {100 100 100} [get_pins {DC/HALL/ROW_0/racks[0]/rack/computes[0]/computer/p}]\n");
            std::fs::write(tcl, script).unwrap();
            term_project(&source)
        });
        staged.close().unwrap();
        assert!(!source.exists());

        let seal = seal_of(&archive);
        assert!(seal.graph.is_none());
        // Inspect the historical facts independently of admission of the connector report.
        // The malformed-pin control below exercises the report verifier itself.
        let load = |dir: &Path| -> StoredModel {
            model_store::read_sealed(&dir.join(MODEL_FILE), &seal_of(dir)).unwrap()
        };
        let stored = load(&archive);
        let context = stored_findings(&stored.model).unwrap().unwrap();
        assert!(context.inputs["facility"].is_object());
        assert!(
            context.assignments.is_empty()
                && context.pins.pins.is_empty()
                && context.positions.is_empty()
        );
        assert!(context.findings.routes.is_empty() && context.findings.selections.is_empty());
        assert!(
            crate::term_certificate::verify_saved_report(&stored).unwrap(),
            "{name}: inert facility context must permit complete rederivation"
        );

        let reference = oracle_report(&archive, None, false);
        let checks = reference["checks"].as_array().unwrap();
        assert_eq!(checks.len(), 6, "{name}");
        for input in [&archive, &archive.join(MODEL_FILE)] {
            let got = parse(&validate(input).unwrap());
            assert_eq!(got["checks"], reference["checks"], "{input:?}");
            assert_eq!(got["authority"]["evidence_level"], "diagnostic_only");
        }

        let forge_owner = tempfile::tempdir().unwrap();
        let forged = resealed_checks_with(forge_owner.path(), &archive, |checks| {
            let reach = checks
                .iter_mut()
                .find(|row| row["check_name"] == "verify.CableLengthFeasibility")
                .unwrap();
            assert_eq!(reach["details"]["unassessed_cable_count"], 128);
            reach["details"]["unassessed_cable_count"] = json!(127);
        });
        let refused = validate(&forged).unwrap_err();
        assert!(
            refused.contains("verify.CableLengthFeasibility differs"),
            "{refused}"
        );

        if let Some((_owner, positioned)) = positioned {
            let active = load(&positioned);
            let evidence = stored_findings(&active.model).unwrap().unwrap();
            assert_eq!(evidence.positions.len(), 1);
            assert_eq!(evidence.positions[0].position_m, [0.1; 3]);
            assert!(!evidence.pins.pins.is_empty());
            assert!(!crate::term_certificate::verify_saved_report(&active).unwrap());
            let owner = tempfile::tempdir().unwrap();
            let erased = resealed_physical_with(owner.path(), &positioned, |tx| {
                assert_eq!(
                    tx.execute(
                        "update design_fact set value = ?1 where name = ?2",
                        rusqlite::params![
                            stored.model.root_facts[STORED_FACT].to_string(),
                            STORED_FACT
                        ],
                    )
                    .unwrap(),
                    1
                );
            });
            assert!(!crate::term_certificate::verify_saved_report(&load(&erased)).unwrap());

            let assignment = json!([{"cable_id":"DC/HALL/LEAF_ROW/racks[0]/rack/patches[0]/patch","policy":"unproved","pathway_segments":["unknown"]}]);
            let mut assigned_inputs = context.inputs.clone();
            assigned_inputs["cable_route_assignments"] = assignment.clone();
            for (location, value) in [
                ("assignments", assignment),
                ("pins", json!({"pins":[]})),
                ("inputs", assigned_inputs),
                (
                    "findings",
                    json!({"routes": [],"selections":[["unproved",[]]]}),
                ),
            ] {
                let owner = tempfile::tempdir().unwrap();
                let mut fact = stored.model.root_facts[STORED_FACT].clone();
                fact[location] = value;
                let changed = resealed_physical_with(owner.path(), &archive, |tx| {
                    assert_eq!(
                        tx.execute(
                            "update design_fact set value = ?1 where name = ?2",
                            rusqlite::params![fact.to_string(), STORED_FACT],
                        )
                        .unwrap(),
                        1
                    );
                });
                assert!(
                    !crate::term_certificate::verify_saved_report(&load(&changed)).unwrap(),
                    "{location} must stay outside the complete proof"
                );
            }
        }
    }
}

#[test]
fn inspect_reports_saved_findings_with_diagnostic_authority() {
    let (root, original) = term_project(&design("minimal-leaf-spine"));
    let forged = resealed_checks_with(root.path(), &original, |checks| {
        checks[0]["message"] = json!("producer report not independently verified");
    });
    let raw = run_child(&json!({"dir":forged,"inspect":true,"source_free":true})).unwrap();
    let inspect: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(inspect["model_id"], seal_of(&forged).model_id);
    assert_eq!(
        inspect["checks"][0]["message"],
        "producer report not independently verified"
    );
    assert_eq!(inspect["evidence_level"], "diagnostic_only");
}

type Change = Box<dyn FnOnce(&mut Vec<Value>)>;

/// A model whose stored rows disagree with the rows recomputed from it is refused by the name of
/// the check that differs: a changed message, a flipped verdict, a removed row, an added row, two
/// rows swapped. Nothing of any report is printed before the refusal.
#[test]
fn a_model_whose_stored_rows_disagree_with_the_recomputed_rows_is_refused_by_name() {
    let (_root, term) = term_project(&design("lane-shuffle-800g"));
    assert!(validate(&term, &Mode::default()).is_ok());
    let cases: Vec<(&str, Change, &str)> = vec![
        (
            "a changed message",
            Box::new(|checks| checks[2]["message"] = json!("a different message")),
            "the stored report row graph.no_partitions differs from the independently recomputed finding",
        ),
        (
            "a flipped verdict",
            Box::new(|checks| {
                checks[0]["passed"] = json!(false);
                checks[0]["severity"] = json!("warning");
            }),
            "the stored report row graph.full_mesh_reachability differs from the independently recomputed finding",
        ),
        (
            "a removed row",
            Box::new(|checks| {
                checks.pop();
            }),
            "the stored report row verify.RackPlacementCoverage differs from the independently recomputed finding",
        ),
        (
            "an added row",
            Box::new(|checks| {
                let mut row = checks[0].clone();
                row["check_name"] = json!("graph.invented");
                checks.push(row);
            }),
            "the stored report has additional findings outside the rederived report",
        ),
        (
            "two rows swapped",
            Box::new(|checks| checks.swap(0, 1)),
            "the stored report row graph.full_mesh_reachability differs from the independently recomputed finding",
        ),
    ];
    for (label, change, want) in cases {
        let case_root = tempfile::tempdir().unwrap();
        let model = resealed_checks_with(case_root.path(), &term, change);
        for format in FORMATS {
            let ran = validate(
                &model,
                &Mode {
                    format,
                    ..Mode::default()
                },
            );
            let Err(said) = ran else {
                panic!("{label}, {format}: a model whose stored rows differ validated");
            };
            let (printed, error) = said.rsplit_once("ERROR ").unwrap();
            assert!(
                !printed.contains("full_mesh"),
                "{label}, {format}: {printed}"
            );
            assert!(error.starts_with(want), "{label}, {format}: {error}");
        }
    }
}

/// A changed `model.sqlite` and a changed seal are each refused before any
/// check is recomputed, with the words of the check that catches it.
#[test]
fn a_tampered_model_seal_or_graph_is_refused_before_any_check_is_recomputed() {
    let (root, term) = term_project(&design("lane-shuffle-800g"));
    assert!(validate(&term, &Mode::default()).is_ok());
    let refused = |dir: &Path, label: &str| -> String {
        let Err(said) = validate(dir, &Mode::default()) else {
            panic!("{label}: validated");
        };
        let (printed, error) = said.rsplit_once("ERROR ").unwrap();
        assert!(
            !printed.contains("full_mesh"),
            "{label}: a row was printed: {printed}"
        );
        error.to_owned()
    };
    // A byte of model.sqlite.
    let changed_model = root.path().join("changed-model");
    copy_dir(&term, &changed_model);
    let file = changed_model.join(MODEL_FILE);
    let mut bytes = std::fs::read(&file).unwrap();
    let at = bytes.len() / 2;
    bytes[at] ^= 1;
    std::fs::write(&file, bytes).unwrap();
    let said = refused(&changed_model, "a changed model.sqlite");
    eprintln!("a changed model.sqlite: {said}");
    assert_eq!(said, "system model integrity mismatch");
    // The seal, with its model id edited.
    let changed_seal = root.path().join("changed-seal");
    copy_dir(&term, &changed_seal);
    let mut seal: Value =
        serde_json::from_slice(&std::fs::read(changed_seal.join(SEAL_FILE)).unwrap()).unwrap();
    seal["model_id"] = json!(format!("sha256:{}", "0".repeat(64)));
    std::fs::write(
        changed_seal.join(SEAL_FILE),
        serde_json::to_vec(&seal).unwrap(),
    )
    .unwrap();
    let said = refused(&changed_seal, "a changed seal");
    eprintln!("a changed seal: {said}");
    assert!(!said.is_empty());
}

#[test]
fn graph_free_validation_recomputes_the_saved_checks_from_both_entry_points() {
    let (_root, term) = term_project(&design("lane-shuffle-800g"));
    let (stored, _) = crate::term_graph::load_for_inspect(&term).unwrap();

    let validate_pair = |input: &Path| {
        run_child(&json!({
            "dir": input, "format": "json", "source_free": true,
        }))
        .unwrap()
    };
    let expected = validate_pair(&term);
    let value: Value = serde_json::from_str(&expected.replace("<ms>", "0")).unwrap();
    assert_eq!(
        value["checks"],
        serde_json::to_value(&stored.checks).unwrap()
    );
    assert_eq!(validate_pair(&term.join(MODEL_FILE)), expected);
}

/// Over the bound the reachability, partition, routed bridge, and switch-port degree rows are rederived.
/// The report includes the complete seven findings.
/// The opt-in checks are refused with the graph words (`--sources` at any size is held by
/// `validate_with_sources_lowers_the_graph_again_and_fails_when_a_source_changes` and the 2GW test).
#[test]
fn over_its_bound_validate_rederives_the_complete_lane_shuffle_report() {
    let name = "lane-shuffle-800g";
    let (_root, term) = term_project(&design(name));
    let seal = seal_of(&term);
    assert_eq!(seal.graph, None);
    let stored = model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    assert!(
        !fabric_engine::build::routes::saved_passive_routes_are_inactive(&stored.model).unwrap()
    );
    let mut primary_without_panels = stored.model.clone();
    primary_without_panels
        .rows
        .retain(|key, _| key.table != fabric_model::normalized::Table::Panels);
    assert!(
        !fabric_engine::build::routes::saved_passive_routes_are_inactive(&primary_without_panels)
            .unwrap()
    );
    for format in FORMATS {
        let said = validate(
            &term,
            &Mode {
                format,
                ..Mode::default()
            },
        )
        .unwrap();
        if format == "validation-report-v1" {
            // The ledger prints only the total of the independently verified rows.
            assert!(
                said.contains(&format!("\"total\":\"{}\"", stored.checks.len())),
                "{said}"
            );
            continue;
        }
        assert_eq!(
            said.matches("validate.rederivation").count(),
            0,
            "{format}: {said}"
        );
        for row in &stored.checks {
            assert!(
                said.contains(row["check_name"].as_str().unwrap()),
                "{format}: {said}"
            );
        }
        if format == "json" {
            let report: Value = serde_json::from_str(&said.replace("<ms>", "0")).unwrap();
            assert_eq!(
                report["checks"],
                serde_json::to_value(&stored.checks).unwrap()
            );
        }
    }
    let mode = Mode {
        checks: Some(OPT_IN),
        ..Mode::default()
    };
    assert_same(
        &validate(&term, &mode),
        &validate_oracle(&term, &mode),
        name,
    );

    // This breakout routes whole cables through saved passive faces.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/panel-breakout/design.v");
    let (_temp, panel) = term_project(&fixture);
    assert_same(
        &validate(&panel, &mode),
        &validate_oracle(&panel, &mode),
        "panel-breakout",
    );
}

fn sealed_only_validation_rejects_a_resealed_wrong_check(
    design: &str,
    check_name: &str,
    complete: bool,
) -> Value {
    sealed_only_validation_rejects_a_resealed_change(
        design,
        check_name,
        complete,
        "message",
        |row| row["message"] = json!("invented graph verdict"),
    )
}

fn sealed_only_validation_rejects_a_resealed_change(
    design: &str,
    check_name: &str,
    complete: bool,
    differing_fields: &str,
    change: impl FnOnce(&mut Value),
) -> Value {
    let source = self::design(design);
    let inputs = tempfile::tempdir().unwrap();
    copy_dir(source.parent().unwrap(), inputs.path());
    let manifest = inputs.path().join("design.json");
    let mut document: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    for (index, specification) in document["specifications"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        let path = specification.as_str().unwrap();
        if path.starts_with("../") {
            let name = format!("specification-{index}.json");
            std::fs::copy(
                source.parent().unwrap().join(path),
                inputs.path().join(&name),
            )
            .unwrap();
            *specification = json!(name);
        }
    }
    for (index, entry) in document["sources"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        let path = entry.as_str().unwrap();
        if path.starts_with("../") {
            let name = format!("source-{index}.v");
            std::fs::copy(
                source.parent().unwrap().join(path),
                inputs.path().join(&name),
            )
            .unwrap();
            *entry = json!(name);
        }
    }
    let mut copied_dirs = std::collections::BTreeMap::new();
    for (field, prefix) in [("library_dirs", "library"), ("include_dirs", "include")] {
        let Some(directories) = document.get_mut(field).and_then(Value::as_array_mut) else {
            continue;
        };
        for (index, directory) in directories.iter_mut().enumerate() {
            let path = directory.as_str().unwrap();
            if path.starts_with("../") {
                let name = copied_dirs.entry(path.to_owned()).or_insert_with(|| {
                    let name = format!("{prefix}-{index}");
                    copy_dir(
                        &source.parent().unwrap().join(path),
                        &inputs.path().join(&name),
                    );
                    name
                });
                *directory = json!(name);
            }
        }
    }
    std::fs::write(manifest, document.to_string()).unwrap();
    staged_validation_rejects_a_resealed_change(
        inputs,
        check_name,
        complete,
        differing_fields,
        change,
    )
}

fn staged_validation_rejects_a_resealed_change(
    inputs: tempfile::TempDir,
    check_name: &str,
    complete: bool,
    differing_fields: &str,
    change: impl FnOnce(&mut Value),
) -> Value {
    let staged = inputs.path().join("design.v");
    let (root, term) = term_project(&staged);
    inputs.close().unwrap();
    assert!(seal_of(&term).graph.is_none());
    let check = |dir: &Path, check| {
        run_child(&json!({
            "dir": dir, "format": "json", "checks": check, "source_free": true,
        }))
    };
    let row = |dir| {
        let report = check(dir, check_name).unwrap();
        let report: Value = serde_json::from_str(&report.replace("<ms>", "0")).unwrap();
        let rows = report["checks"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{report}");
        assert_eq!(rows[0]["check_name"], check_name);
        rows[0].clone()
    };
    let expected = oracle_report(&term, Some(check_name), false)["checks"][0].clone();
    assert_eq!(row(&term), expected);
    let report = |dir: &Path| {
        let text = run_child(&json!({"dir": dir, "format": "json", "source_free": true})).unwrap();
        serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap()
    };
    let full = report(&term);
    assert_eq!(full["authority"]["evidence_level"], "diagnostic_only");
    if complete {
        assert_eq!(full["checks"], oracle_report(&term, None, false)["checks"]);
    } else {
        assert!(full["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["check_name"] == "validate.rederivation"));
    }
    let changed = resealed_checks_with(root.path(), &term, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == check_name)
            .unwrap();
        change(row);
    });
    assert!(seal_of(&changed).graph.is_none());
    let unrelated = if check_name == "graph.uniform_degree" {
        "graph.no_bridges"
    } else {
        "graph.uniform_degree"
    };
    let error =
        check(&changed, unrelated).expect_err("integrity alone accepted a wrong graph verdict");
    let diagnostic = if complete {
        format!(
            "the stored report row {check_name} differs from the independently recomputed finding"
        )
    } else if check_name == "graph.uniform_degree" {
        format!(
            "the stored check {check_name} differs from the check recomputed from the saved terms"
        )
    } else {
        format!("the stored check {check_name} of this model differs from the check recomputed from it ({differing_fields} differ)")
    };
    assert!(error.contains(&diagnostic), "{error}");
    expected
}

#[test]
fn saved_two_stage_nonuniform_degrees_belong_to_the_complete_report() {
    let row = sealed_only_validation_rejects_a_resealed_change(
        "lane-shuffle-two-stage",
        "graph.uniform_degree",
        true,
        "details",
        |row| {
            let tier = &mut row["details"]["non_uniform_tiers"][0];
            assert_eq!(tier["tier"], "leaf");
            assert_eq!(tier["vertex_count"], 40);
            let bins = &mut tier["degree_distribution"];
            assert_eq!(
                (bins[0]["degree"].as_u64(), bins[0]["count"].as_u64()),
                (Some(3), Some(32))
            );
            assert_eq!(
                (bins[1]["degree"].as_u64(), bins[1]["count"].as_u64()),
                (Some(13), Some(8))
            );
            assert_eq!(bins[1]["ports"][0], "plane/leaves[0]/leaf/d0");
            bins[1]["ports"][0] = json!("plane/leaves[0]/leaf/d1");
        },
    );
    assert_eq!(row["passed"], false);
}

#[test]
fn sealed_only_validation_rederives_nonuniform_switch_port_degrees() {
    let row = sealed_only_validation_rejects_a_resealed_change(
        "lane-shuffle-800g",
        "graph.uniform_degree",
        true,
        "message, details",
        |row| {
            let bins = &mut row["details"]["non_uniform_tiers"][0]["degree_distribution"];
            assert_eq!(bins[0]["count"], 128);
            assert_eq!(bins[1]["count"], 16);
            bins[0]["count"] = json!(127);
            bins[1]["count"] = json!(17);
            let mut message = row["message"].as_str().unwrap().to_owned();
            for (old, new) in [
                ("128 with degree 3", "127 with degree 3"),
                ("125 more", "124 more"),
                ("16 with degree 17", "17 with degree 17"),
                ("13 more", "14 more"),
            ] {
                assert_eq!(message.matches(old).count(), 1);
                message = message.replacen(old, new, 1);
            }
            row["message"] = json!(message);
        },
    );
    let tier = &row["details"]["non_uniform_tiers"][0];
    assert_eq!(tier["tier"], "leaf");
    assert_eq!(tier["tier_ordinal"], 0);
    assert_eq!(tier["vertex_count"], 144);
    assert_eq!(tier["degree_distribution"][0]["degree"], 3);
    assert_eq!(tier["degree_distribution"][1]["degree"], 17);
}

#[test]
fn saved_graph_checks_replay_striped_row_with_a_rack_placement_variant() {
    use fabric_model::normalized::Table;

    let original = design("striped-row-800g");
    let original = original.parent().unwrap();
    let inputs = tempfile::tempdir().unwrap();
    for name in ["design.v", "components.v"] {
        std::fs::copy(original.join(name), inputs.path().join(name)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(original.join("design.json")).unwrap()).unwrap();
    let specification = manifest["specifications"][0].as_str().unwrap();
    std::fs::copy(
        original.join(specification),
        inputs.path().join("specification.json"),
    )
    .unwrap();
    manifest["specifications"] = json!(["specification.json"]);
    std::fs::write(inputs.path().join("design.json"), manifest.to_string()).unwrap();
    let constraints = std::fs::read_to_string(original.join("constraints.tcl")).unwrap();
    let placement =
        "set_property RT_RACK_U [expr {1+2*$n}] [get_cells [format {nodes[%d]/node} $n]]";
    assert_eq!(constraints.matches(placement).count(), 1);
    let anchor = "# The site: plane P over both rows.";
    let override_row = r#"set_property RT_RACK_U 21 [get_cells -regexp {^site/rows\[0\]/row/node_racks\[0\]/rack/nodes\[0\]/node$}]"#;
    assert_eq!(constraints.matches(anchor).count(), 1);
    let constraints = constraints
        .replace(placement, &format!("if {{$n>0}} {{{placement}}}"))
        .replace(anchor, &format!("{override_row}\n{anchor}"));
    std::fs::write(inputs.path().join("constraints.tcl"), constraints).unwrap();

    let source = inputs.path().join("design.v");
    let (_term_owner, term) = term_project(&source);
    inputs.close().unwrap();
    let seal = seal_of(&term);
    assert!(seal.graph.is_none());
    let stored = model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    assert_eq!(stored.model.variant_contexts.len(), 1);
    let variant = *stored.model.variant_contexts.keys().next().unwrap();
    let base = stored.model.terms[&variant].variant_of.unwrap();
    let placements = |term| {
        stored
            .model
            .rows
            .iter()
            .filter(|(key, _)| key.term == term && key.table == Table::DeviceRackPlacements)
            .count()
    };
    assert_ne!(placements(base), placements(variant));
    let mut changed_wiring = stored.clone();
    let (mut key, mut nets) = stored
        .model
        .rows
        .iter()
        .find(|(key, _)| key.term == base && key.table == Table::Nets)
        .map(|(key, nets)| (key.clone(), nets.clone()))
        .unwrap();
    key.term = variant;
    assert!(nets["nets"].as_array_mut().unwrap().pop().is_some());
    assert!(changed_wiring.model.rows.insert(key, nets).is_none());
    assert!(
        !fabric_engine::term_graph::direct_lengths::saved_routed_connector_invariants(
            &changed_wiring
        )
        .unwrap()
    );
    assert!(!crate::term_certificate::verify_saved_report(&changed_wiring).unwrap());
    drop(stored);

    let validate = |dir: &Path, checks: Option<&str>| {
        run_child(&json!({"dir": dir, "format": "json", "checks": checks, "source_free": true}))
    };
    let extra_owner = tempfile::tempdir().unwrap();
    let extra = resealed_checks_with(extra_owner.path(), &term, |checks| {
        checks.push(json!({
            "check_name": "verify.UnprovedExtra",
            "severity": "info",
            "passed": true,
            "message": "An additional unproved finding",
            "stage": "graph",
        }));
    });
    let error = validate(&extra, Some("graph.no_partitions"))
        .expect_err("the complete stripe report must refuse an extra finding");
    assert!(
        error.contains("the stored report has additional findings outside the rederived report"),
        "{error}"
    );
    let omitted_owner = tempfile::tempdir().unwrap();
    let omitted = resealed_checks_with(omitted_owner.path(), &term, |checks| {
        assert_eq!(
            checks.last().unwrap()["check_name"],
            "verify.RackPlacementCoverage"
        );
        checks.pop();
    });
    let error = validate(&omitted, Some("graph.no_partitions"))
        .expect_err("the complete stripe report must refuse an omitted finding");
    assert!(
        error.contains("the stored report row verify.RackPlacementCoverage differs"),
        "{error}"
    );
    let finding = |dir: &Path, name: &str| {
        let output = validate(dir, Some(name)).unwrap();
        let report: Value = serde_json::from_str(&output.replace("<ms>", "0")).unwrap();
        assert_eq!(report["checks"].as_array().unwrap().len(), 1);
        assert_eq!(report["checks"][0]["check_name"], name);
        report["checks"][0].clone()
    };
    let oracle_finding = |name: &str| oracle_report(&term, Some(name), false)["checks"][0].clone();
    assert_eq!(
        finding(&term, "graph.uniform_degree"),
        oracle_finding("graph.uniform_degree")
    );
    let flat_bridges = oracle_finding("graph.no_bridges");
    assert_eq!(flat_bridges["details"]["shared_risk_segments"], 240);
    assert_eq!(finding(&term, "graph.no_bridges"), flat_bridges);
    let flat_reach = oracle_finding(WARNED);
    assert_eq!(flat_reach["details"]["unassessed_cable_count"], 240);
    assert_eq!(
        flat_reach["details"]["rack_envelope_bounded_cable_count"],
        0
    );
    assert_eq!(finding(&term, WARNED), flat_reach);

    let mut spatial = model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    let rack = spatial
        .model
        .rows
        .iter_mut()
        .find(|(key, _)| key.term == variant && key.table == Table::Racks)
        .unwrap()
        .1;
    rack["position_3d"] = json!({"x": 0, "y": 0, "z": 0});
    rack["envelope_mm"] = json!({"width_mm": 600, "depth_mm": 1000, "height_mm": 2000});
    assert!(crate::term_certificate::rederive_cable_reach(&spatial)
        .unwrap()
        .is_none());
    assert!(!crate::term_certificate::verify_saved_report(&spatial).unwrap());

    let altered_owner = tempfile::tempdir().unwrap();
    let altered = resealed_checks_with(altered_owner.path(), &term, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.uniform_degree")
            .unwrap();
        row["message"] = json!("switch port vertices have uniform degree 1000007");
    });
    let error = validate(&altered, Some("graph.no_partitions"))
        .expect_err("the rack-only variant still has an independently checkable switch degree");
    assert!(
        error.contains("the stored report row graph.uniform_degree differs"),
        "{error}"
    );

    let altered_bridges_owner = tempfile::tempdir().unwrap();
    let altered_bridges = resealed_checks_with(altered_bridges_owner.path(), &term, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_bridges")
            .unwrap();
        row["details"]["shared_risk_segments"] = json!(241);
        let message = row["message"].as_str().unwrap();
        assert_eq!(message.matches("240 physical segment(s)").count(), 1);
        row["message"] =
            json!(message.replace("240 physical segment(s)", "241 physical segment(s)"));
    });
    let error = validate(&altered_bridges, Some("graph.no_partitions"))
        .expect_err("a rack-only variant still has independently checkable shared routes");
    assert!(
        error.contains("the stored report row graph.no_bridges differs"),
        "{error}"
    );

    let altered_reach_owner = tempfile::tempdir().unwrap();
    let altered_reach = resealed_checks_with(altered_reach_owner.path(), &term, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == WARNED)
            .unwrap();
        row["details"]["unknown_geometry_cable_count"] = json!(241);
        let message = row["message"].as_str().unwrap();
        assert_eq!(message.matches("240 unassessed").count(), 1);
        row["message"] = json!(message.replace("240 unassessed", "241 unassessed"));
    });
    let error = validate(&altered_reach, Some("graph.no_partitions"))
        .expect_err("a rack-assignment variant without geometry has checkable cable reach");
    assert!(error.contains(WARNED), "{error}");

    let full = validate(&term, None).unwrap();
    let report: Value = serde_json::from_str(&full.replace("<ms>", "0")).unwrap();
    let flat_report = oracle_report(&term, None, false);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(report["checks"], flat_report["checks"]);
    assert_eq!(report["checks"].as_array().unwrap().len(), 7);

    let error = run_child(&json!({
        "dir": term, "format": "json", "source_free": true, "require_checked": true
    }))
    .expect_err("a complete report still requires separately checked authority");
    assert!(
        error.contains("validation produced diagnostic_only evidence"),
        "{error}"
    );
}

#[test]
fn saved_lane_panel_bridge_report_matches_independent_graph() {
    for name in ["lane-trace-panels", "panel-breakout"] {
        compare_rederived_panel_bridges(name);
    }
}

fn compare_rederived_panel_bridges(name: &str) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog")
        .join(name);
    let staged = tempfile::tempdir().unwrap();
    copy_dir(&fixture, staged.path());
    let source = staged.path().join("design.v");

    let output = tempfile::tempdir().unwrap();
    let archive = output.path().join("lane-panels.graph");
    crate::cmd::cmd_build(
        &source,
        &archive,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    let archive_files = [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
        .map(|name| std::fs::read(archive.join(name)).unwrap());
    let seal = seal_of(&archive);
    assert!(seal.graph.is_none());
    let stored = model_store::read_sealed(&archive.join(MODEL_FILE), &seal).unwrap();
    drop(staged);
    assert!(!source.exists());

    let read = |path: &Path, filter: Option<&str>| {
        run_child(&json!({"dir":path,"format":"json","source_free":true,"checks":filter}))
    };
    let bridge = |report: &Value| {
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == "graph.no_bridges")
            .unwrap()
            .clone()
    };
    let expected = oracle_report(&archive, None, false);
    let source_bridge = bridge(&json!({"checks":stored.checks}));
    assert_eq!(
        source_bridge,
        bridge(&expected),
        "{name}: producer bridge row"
    );
    if name == "lane-trace-panels" {
        assert_eq!(
            source_bridge["details"]["endpoint_attachment_cable_bridges"],
            8
        );
        assert_eq!(source_bridge["details"]["shared_risk_segments"], 4);
    }
    let observed = read(&archive, None).unwrap_or_else(|error| {
        panic!("{name}: the genuine lane panel seal must validate: {error}")
    });
    let observed: Value = serde_json::from_str(&observed.replace("<ms>", "0")).unwrap();
    assert_eq!(observed["checks"], expected["checks"], "{name}: detached");
    assert_eq!(
        archive_files,
        [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
            .map(|name| std::fs::read(archive.join(name)).unwrap())
    );

    let damaged = resealed_checks_with(output.path(), &archive, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_bridges")
            .unwrap();
        let attachment = &mut row["details"]["endpoint_attachment_cable_bridges"];
        *attachment = json!(attachment.as_u64().unwrap() + 1);
    });
    for filter in [None, Some("graph.no_bridges")] {
        let error =
            read(&damaged, filter).expect_err("a resealed wrong attachment total must fail");
        assert!(error.contains("graph.no_bridges"), "{error}");
    }
}

#[test]
fn sealed_only_validation_rederives_shuffled_route_bridges() {
    let row = sealed_only_validation_rejects_a_resealed_change(
        "lane-shuffle-800g",
        "graph.no_bridges",
        true,
        "message, details",
        |row| {
            assert_eq!(row["details"]["shared_risk_segments"], 48);
            row["details"]["shared_risk_segments"] = json!(49);
            let message = row["message"].as_str().unwrap();
            assert!(message.contains("48 physical segment(s)"));
            row["message"] =
                json!(message.replacen("48 physical segment(s)", "49 physical segment(s)", 1));
        },
    );
    assert_eq!(row["details"]["fabric_cable_bridges"], 0);
    assert_eq!(row["details"]["endpoint_attachment_cable_bridges"], 16);
    assert_eq!(row["details"]["shared_risk_segments"], 48);
}

#[test]
fn sealed_only_validation_rederives_shuffled_fabric_only_reachability() {
    let row = sealed_only_validation_rejects_a_resealed_change(
        "lane-shuffle-800g",
        "graph.fabric_only_reachability",
        true,
        "message, details",
        |row| {
            assert!(row.get("details").is_none());
            let message = row["message"].as_str().unwrap();
            assert!(message.ends_with("16 NICs"));
            row["message"] = json!(message.replacen("16 NICs", "17 NICs", 1));
            row["details"] = json!({"fabric_paired_nics": 17});
        },
    );
    assert_eq!(row["passed"], true);
    assert_eq!(
        row["message"],
        "all NIC pairs are reachable through usable fabric paths within 1 declared domain(s): plane%3Afabric: 16 NICs"
    );
    assert!(row.get("details").is_none());
}

#[test]
fn sealed_only_validation_rejects_a_resealed_wrong_connected_partitions_check() {
    sealed_only_validation_rejects_a_resealed_wrong_check(
        "lane-shuffle-800g",
        "graph.no_partitions",
        true,
    );
}

#[test]
fn sealed_only_validation_rejects_a_resealed_wrong_aligned_partitions_check() {
    sealed_only_validation_rejects_a_resealed_wrong_check(
        "nanodc-mixed-media",
        "graph.no_partitions",
        true,
    );
}

#[test]
fn sealed_only_validation_rejects_a_resealed_wrong_full_mesh_check() {
    sealed_only_validation_rejects_a_resealed_wrong_check(
        "nanodc-mixed-media",
        "graph.full_mesh_reachability",
        true,
    );
}

#[test]
fn sealed_only_validation_rederives_connector_mating() {
    let row = sealed_only_validation_rejects_a_resealed_wrong_check(
        "nanodc-mixed-media",
        "MK7:ConnectorMating",
        true,
    );
    assert_eq!(row["passed"], true);
    assert_eq!(
        row["message"],
        "16 conductor end(s) meet a face spelled differently, and each pair mates"
    );
}

#[test]
fn saved_site_conductor_checks_rederive_with_designator_variants() {
    const CHECK: &str = "MK7:ConnectorMating";
    for (fixture, links, exports, required, downstream) in [
        ("site-to-die", 17, 12, 17, 63),
        ("site-to-die-fursoy", 21, 16, 21, 79),
    ] {
        let inputs = tempfile::tempdir().unwrap();
        for name in ["site-to-die", "site-to-die-fursoy"] {
            let destination = inputs.path().join(name);
            copy_dir(design(name).parent().unwrap(), &destination);
        }
        let input = inputs.path().join(fixture).join("design.v");
        use fabric_engine::term_graph::direct_lengths::{saved_direct_lengths, DirectLength};
        let root = tempfile::tempdir().unwrap();
        let term = root.path().join("site.graph");
        crate::cmd::cmd_build(
            &input,
            &term,
            false,
            AuthorityPolicy::RequireChecked,
            Default::default(),
        )
        .unwrap();
        inputs.close().unwrap();
        assert!(seal_of(&term).graph.is_none());

        let stored_for_expand =
            model_store::read_sealed(&term.join(MODEL_FILE), &seal_of(&term)).unwrap();
        let mut reference =
            fabric_engine::build::expand::expand_stored(&stored_for_expand).unwrap();
        let catalog = reference.connector_profiles().unwrap();
        let violations =
            fabric_verify::invariants::check_all_fabricdef_invariants(&reference, &catalog);
        assert!(violations.is_empty(), "{fixture}: {violations:?}");
        let mut flat_lengths = std::collections::BTreeMap::<DirectLength, u128>::new();
        for connection in &reference.connections {
            let length = match connection.length_nm {
                Some(length) => DirectLength::Known(length),
                None => DirectLength::Unknown(connection.length_unknown.clone().unwrap()),
            };
            *flat_lengths.entry(length).or_default() += 1;
        }
        if fixture == "site-to-die" {
            use fabric_verify::invariants::{assert_nic_coverage, assert_port_allocation_unique};
            assert_port_allocation_unique(&reference.connections).unwrap();
            assert_nic_coverage(&reference).unwrap();
            use fabric_verify::invariants::{
                assert_cable_length_positive, check_cable_routing_invariants,
            };
            assert!(check_cable_routing_invariants(&reference, &catalog).is_empty());
            assert_cable_length_positive(&reference).unwrap();
            let original = reference.connections[0].length_nm.unwrap();
            reference.connections[0].length_nm =
                Some(fabric_model::Length::from_nm(original.nm() + 1));
            let length_error = check_cable_routing_invariants(&reference, &catalog);
            assert!(
                length_error
                    .iter()
                    .any(|finding| finding.invariant == "R2:DirectLength"),
                "{length_error:?}"
            );
            reference.connections[0].length_nm = Some(original);
            // Reuse an existing source and leave the number of physical connections unchanged.
            let source = reference.connections[0].src_path.clone();
            reference.connections[1].src_path = source;
            assert_eq!(
                assert_port_allocation_unique(&reference.connections)
                    .unwrap_err()
                    .invariant,
                "E1:PortAllocationUnique"
            );
            let nic = reference
                .computes
                .iter()
                .flat_map(|compute| &compute.ports)
                .next()
                .unwrap()
                .path
                .clone();
            reference
                .connections
                .retain(|edge| edge.src_path != nic && edge.dst_path != nic);
            assert_eq!(
                assert_nic_coverage(&reference).unwrap_err().invariant,
                "E2:NicCoverage"
            );
        }

        let check = |dir: &Path, selected, strict| {
            run_child(&json!({
                "dir":dir, "format":"json", "checks":selected,
                "source_free":true, "require_checked":strict,
            }))
        };
        let json_report =
            |out: &str| serde_json::from_str::<Value>(&out.replace("<ms>", "0")).unwrap();
        let names_row = |error: &str, name: &str| {
            error.contains(&format!("the stored check {name}"))
                || error.contains(&format!("the stored report row {name}"))
        };
        let findings = [
            ("P1:DownstreamPowerBudget", format!("the load downstream of each of {downstream} power terminal(s) and conductor(s) fits its              current limit")),
            ("verify.RackPlacementCoverage", "1 of 7 devices have no rack placement while the others are placed: SITE/hall/mgmt (no rack ancestor)".to_owned()),
            ("graph.uniform_degree", "switch port vertices have uniform GraphIR adjacency degree within each tier; switch port counts are not assessed".to_owned()),
            (CHECK, "26 conductor end(s) meet a face spelled differently, and each pair mates".to_owned()),
            ("P2:PowerLinkCompatibility", format!("{links} power link(s) and {exports} export(s) agree on direction and voltage range")),
            ("P3:PowerLoadSourced", format!("{required} required power terminal(s) have a conductor wired to them")),
        ];
        for (name, message) in findings {
            let expected = oracle_report(&term, Some(name), false);
            let actual = json_report(&check(&term, Some(name), false).unwrap());
            assert_eq!(actual["checks"], expected["checks"], "{fixture}");
            assert_eq!(expected["checks"][0]["message"], message);
            let forge_root = tempfile::tempdir().unwrap();
            let forged = resealed_checks_with(forge_root.path(), &term, |checks| {
                checks
                    .iter_mut()
                    .find(|row| row["check_name"] == name)
                    .unwrap()["message"] = json!("invented saved finding");
            });
            claim_report_certificate(&term, &forged);
            let error = check(&forged, Some("graph.no_partitions"), true)
                .expect_err("a resealed finding must fail even under a different filter");
            assert!(names_row(&error, name), "{error}");
        }

        const BRIDGES: &str = "graph.no_bridges";
        let expected = oracle_report(&term, Some(BRIDGES), false);
        let actual = json_report(&check(&term, Some(BRIDGES), false).unwrap());
        assert_eq!(actual["checks"], expected["checks"], "{fixture}");
        let details = &expected["checks"][0]["details"];
        assert_eq!(details["fabric_cable_bridges"], 5);
        assert_eq!(details["fabric_cable_bridges_losing_required_pairs"], 3);
        assert_eq!(
            details["endpoint_attachment_cable_bridges"],
            if fixture == "site-to-die" { 93 } else { 105 }
        );
        let forge_root = tempfile::tempdir().unwrap();
        let forged = resealed_checks_with(forge_root.path(), &term, |checks| {
            checks
                .iter_mut()
                .find(|row| row["check_name"] == BRIDGES)
                .unwrap()["details"]["fabric_cable_bridges_losing_required_pairs"] = json!(4);
        });
        claim_report_certificate(&term, &forged);
        let error = check(&forged, Some("graph.uniform_degree"), true)
            .expect_err("a resealed bridge count must fail even under a different filter");
        assert!(names_row(&error, BRIDGES), "{error}");

        const REACH: &str = "verify.CableLengthFeasibility";
        let expected = oracle_report(&term, Some(REACH), false);
        let actual = json_report(&check(&term, Some(REACH), false).unwrap());
        assert_eq!(actual["checks"], expected["checks"], "{fixture}");
        let details = &expected["checks"][0]["details"];
        assert_eq!(details["physical_cable_count"], 18);
        assert_eq!(details["rack_envelope_bounded_cable_count"], 5);
        assert_eq!(details["unknown_geometry_cable_count"], 13);
        let forge_root = tempfile::tempdir().unwrap();
        let forged = resealed_checks_with(forge_root.path(), &term, |checks| {
            checks
                .iter_mut()
                .find(|row| row["check_name"] == REACH)
                .unwrap()["details"]["rack_envelope_bounded_cable_count"] = json!(6);
        });
        claim_report_certificate(&term, &forged);
        let error = check(&forged, Some("graph.uniform_degree"), true)
            .expect_err("a resealed cable-reach tally must fail even under a different filter");
        assert!(names_row(&error, REACH), "{error}");

        // A connector fact in an effective context must not be covered by
        // the base-term replay. Keep the injected row off the checked artifact.
        use fabric_model::normalized::{ChangeKind, ContextOverride, Table};
        let mut alternate =
            model_store::read_sealed(&term.join(MODEL_FILE), &seal_of(&term)).unwrap();
        assert!(
            fabric_engine::build::routes::saved_passive_routes_are_inactive(&alternate.model)
                .unwrap(),
            "{fixture}"
        );
        assert!(
            fabric_engine::term_graph::saved_direct_port_invariants(&alternate).unwrap(),
            "{fixture}"
        );
        let lengths = saved_direct_lengths(&alternate)
            .unwrap()
            .expect("direct routes");
        assert_eq!(lengths, flat_lengths, "{fixture}");
        assert_eq!(lengths.values().sum::<u128>(), 18, "{fixture}");
        use fabric_engine::term_graph::direct_lengths::saved_direct_connector_invariants;
        assert!(saved_direct_connector_invariants(&alternate).unwrap());
        let mut unknown_connector = alternate.clone();
        unknown_connector
            .model
            .rows
            .iter_mut()
            .find(|(key, _)| key.table == Table::CableTypes)
            .unwrap()
            .1["ends"][0]["connector"] = json!("no such connector");
        assert!(!saved_direct_connector_invariants(&unknown_connector).unwrap());
        let mut contradictory_length = alternate.clone();
        let cable = contradictory_length
            .model
            .rows
            .iter_mut()
            .find(|(key, _)| key.table == Table::Cables)
            .unwrap()
            .1;
        cable["length_nm"] = json!(1);
        assert!(
            saved_direct_lengths(&contradictory_length)
                .unwrap()
                .is_none(),
            "{fixture}"
        );
        let mut unknown_stock = alternate.clone();
        let cable = unknown_stock
            .model
            .rows
            .iter_mut()
            .find(|(key, _)| key.table == Table::CableTypes)
            .unwrap()
            .1;
        cable["length_nm"] = Value::Null;
        cable["length_unknown"] = json!("stock length withheld");
        let lengths = saved_direct_lengths(&unknown_stock)
            .unwrap()
            .expect("explicit unknown");
        assert_eq!(lengths.values().sum::<u128>(), 18);
        assert!(lengths.contains_key(&DirectLength::Unknown("stock length withheld".to_owned())));
        let cable = unknown_stock
            .model
            .rows
            .iter_mut()
            .find(|(key, _)| key.table == Table::CableTypes)
            .unwrap()
            .1;
        cable["length_unknown"] = json!("  ");
        assert!(saved_direct_lengths(&unknown_stock).unwrap().is_none());
        let mut repeated_end = alternate.clone();
        {
            use fabric_engine::term_graph::{Val, TABLES};
            let cols = TABLES
                .iter()
                .find(|table| table.name == "tg_chain")
                .unwrap()
                .cols;
            let column = |name| cols.iter().position(|&key| key == name).unwrap();
            let rows = repeated_end.graph.tamper_rows_mut("tg_chain");
            let index = (0..rows.len())
                .find_map(|first| {
                    let a = &rows[first];
                    if a[column("n")] != Val::Int(1) || a[column("outer")] != Val::Int(1) {
                        return None;
                    }
                    ((first + 1)..rows.len())
                        .find(|&second| {
                            let b = &rows[second];
                            b[column("term")] == a[column("term")]
                                && b[column("n")] == Val::Int(1)
                                && b[column("outer")] == Val::Int(1)
                                && (b[column("a_path")] != a[column("a_path")]
                                    || b[column("a_pin")] != a[column("a_pin")])
                        })
                        .map(|second| (first, second))
                })
                .unwrap();
            for name in ["a_path", "a_pin"] {
                let col = column(name);
                rows[index.1][col] = rows[index.0][col].clone();
            }
        }
        assert!(
            !fabric_engine::term_graph::saved_direct_port_invariants(&repeated_end).unwrap(),
            "{fixture}"
        );
        let mut missing_net = alternate.clone();
        let leaf = missing_net
            .model
            .rows
            .keys()
            .find(|key| key.table == Table::PowerParts)
            .unwrap()
            .term;
        missing_net
            .model
            .rows
            .retain(|key, _| !(key.term == leaf && key.table == Table::Nets));
        assert!(
            fabric_engine::build::power_budget::saved_downstream_power_checks(&missing_net)
                .unwrap()
                .is_none(),
            "{fixture}"
        );
        let mut missing_power = alternate.clone();
        missing_power
            .model
            .rows
            .retain(|key, _| key.table != Table::PowerParts);
        assert!(
            crate::term_certificate::rederive_bridges(&missing_power)
                .unwrap()
                .is_none(),
            "{fixture}"
        );
        let mut unplaced = alternate.clone();
        unplaced
            .model
            .rows
            .retain(|key, _| key.table != Table::DeviceRackPlacements);
        let unplaced = fabric_engine::build::design_rows::saved_placement_row(&unplaced)
            .unwrap()
            .unwrap();
        assert_eq!(unplaced.placed, 0, "{fixture}");
        assert_eq!(unplaced.unplaced_total, 7, "{fixture}");
        assert!(unplaced.unplaced_sample.is_empty(), "{fixture}");
        let mut alternate_switch = alternate.clone();
        let terminal = alternate_switch
            .model
            .rows
            .iter_mut()
            .filter(|(key, _)| key.table == Table::TopoInstances)
            .find_map(|(_, row)| {
                row["topology"]["components"]
                    .as_array_mut()?
                    .iter_mut()
                    .find(|candidate| candidate["kind"] == "switch")
            })
            .unwrap();
        terminal["port_modes"]["ac"][0]["protocol"] = json!("ethernet");
        assert!(
            crate::term_certificate::rederive_uniform_degree(&alternate_switch)
                .unwrap()
                .is_none()
        );

        let (&variant, contexts) = alternate.model.variant_contexts.iter().next().unwrap();
        alternate.model.context_overrides.push(ContextOverride {
            term: variant,
            context: contexts[0],
            table: Table::Faces,
            key: "usb".to_owned(),
            pointer: "/connector".to_owned(),
            kind: ChangeKind::Other,
            value: json!("other-connector"),
        });
        assert!(
            fabric_engine::build::power_budget::saved_mating_checks(&alternate)
                .unwrap()
                .is_none()
        );

        assert!(
            fabric_engine::build::power_budget::saved_power_terminal_checks(&alternate)
                .unwrap()
                .is_none()
        );

        let strict = json_report(&check(&term, None, true).unwrap());
        let expected = oracle_report(&term, None, false);
        let strict_rows = strict["checks"].as_array().unwrap();
        let flat_rows = expected["checks"].as_array().unwrap();
        assert_eq!(flat_rows.len(), 11);
        assert_eq!(strict_rows, flat_rows, "{fixture}");
        let forge_root = tempfile::tempdir().unwrap();
        let forged = resealed_checks_with(forge_root.path(), &term, |checks| {
            checks.pop().unwrap();
        });
        claim_report_certificate(&term, &forged);
        let error = check(&forged, None, true).expect_err("missing report finding");
        assert!(names_row(&error, "verify.RackPlacementCoverage"), "{error}");
    }
}

#[test]
fn sealed_only_validation_rederives_mixed_media_bridge_findings() {
    let row = sealed_only_validation_rejects_a_resealed_wrong_check(
        "nanodc-mixed-media",
        "graph.no_bridges",
        true,
    );
    assert_eq!(row["details"]["endpoint_attachment_cable_bridges"], 10);
    assert_eq!(row["details"]["fabric_cable_bridges"], 0);
    assert_eq!(
        row["details"]["sample_attachment_bridges"][7],
        "lab/bench/operator_station/hub/net/p0"
    );
}

#[test]
fn sealed_only_validation_rederives_the_no_nic_fabric_check() {
    let row = sealed_only_validation_rejects_a_resealed_wrong_check(
        "xiao-uart-cluster",
        "graph.fabric_only_reachability",
        true,
    );
    assert_eq!(row["passed"], false);
    assert_eq!(row["severity"], "info");
    assert_eq!(
        row["message"],
        "no compute NIC endpoints; fabric-only NIC reachability does not apply"
    );
}

#[test]
fn sealed_only_validation_rederives_fabric_reachability_with_other_domains() {
    let row = sealed_only_validation_rejects_a_resealed_wrong_check(
        "site-to-die-fursoy",
        "graph.fabric_only_reachability",
        true,
    );
    assert_eq!(row["passed"], true);
    assert_eq!(
        row["message"],
        concat!(
            "all NIC pairs are reachable through usable fabric paths within 1 declared domain(s): ",
            "data: 4 NICs; 2 domain(s) with no NIC (power, recovery) are assessed by graph.full_mesh_reachability"
        )
    );
}

#[test]
fn sealed_only_validation_rederives_full_mesh_with_other_graph_components() {
    sealed_only_validation_rejects_a_resealed_wrong_check(
        "site-to-die-fursoy",
        "graph.full_mesh_reachability",
        true,
    );
}

#[test]
fn sealed_only_validation_rederives_partitions_with_idle_graph_components() {
    let row = sealed_only_validation_rejects_a_resealed_wrong_check(
        "site-to-die-fursoy",
        "graph.no_partitions",
        true,
    );
    assert_eq!(row["details"]["num_components"], 3);
    assert_eq!(
        row["details"]["components_without_endpoints_or_switches"],
        4372
    );
}

#[test]
fn sealed_partition_rederivation_does_not_count_an_isolated_nvswitch_as_idle() {
    let (inputs, staged) = crate::term_view_tests::small_2gw();
    let (_root, term) = term_project(&staged);
    inputs.close().unwrap();
    let report = |dir: &Path| {
        let text = run_child(&json!({"dir": dir, "format": "json", "source_free": true})).unwrap();
        serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap()
    };
    let flat = oracle_report(&term, None, false);
    let term = report(&term);
    let row = |report: &Value, name| {
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == name)
            .unwrap()
            .clone()
    };
    let partition = row(&flat, "graph.no_partitions");
    assert_eq!(partition["details"]["num_components"], 176);
    assert_eq!(partition["details"]["declared_domains"], 32);
    assert_eq!(row(&term, "graph.no_partitions"), partition);
    assert_eq!(
        row(&term, "graph.fabric_only_reachability"),
        row(&flat, "graph.fabric_only_reachability")
    );
    assert_eq!(term["checks"], flat["checks"]);
}

/// The 200MW design and Blue Gene/L, in process: the term project validates by recomputation,
/// with no warning row, and the recomputed rows equal the stored rows (the command holds them to
/// each other, so a pass is the proof). It needs about 10 GB: it runs on the cluster, never on the
/// workstation. The wall time and the stage split of each `validate` are printed (`r6_measure`
/// lines).
#[test]
fn the_200mw_term_project_validates_by_recomputation_and_equals_its_stored_rows() {
    for name in ["hyperscale-200mw", "showcase-blue-gene-l"] {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("out.graph");
        crate::cmd::cmd_build(
            &design(name),
            &output,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        let seal = seal_of(&output);
        let stored_rows = model_store::read_sealed(&output.join(MODEL_FILE), &seal)
            .unwrap()
            .checks;
        assert!(!stored_rows.is_empty());
        for format in FORMATS {
            let started = std::time::Instant::now();
            let (ran, stderr) =
                run_child_timed(&json!({"dir": output, "format": format}), format == "text");
            eprintln!(
                "r6_measure {name} term {format} wall_s={:.1}",
                started.elapsed().as_secs_f64()
            );
            for line in stderr.lines().filter(|l| l.starts_with("stage_timing ")) {
                eprintln!("r6_measure {name} term {line}");
            }
            let said = ran.unwrap_or_else(|error| panic!("{name}, {format}: {error}"));
            assert!(!said.contains("validate.rederivation"), "{name}, {format}");
            match format {
                "text" => {
                    for row in &stored_rows {
                        assert!(
                            said.contains(row["check_name"].as_str().unwrap()),
                            "{name}: {said}"
                        );
                    }
                }
                "json" => {
                    let report: Value = serde_json::from_str(&said.replace("<ms>", "0")).unwrap();
                    assert_eq!(report["checks"], json!(stored_rows), "{name}");
                }
                "validation-report-v1" => {
                    // This wire carries the verdict and exact ledger counts. The ordinary
                    // JSON format above carries the individual owned check records.
                    let normalized = said.replace("<ms>", "\"0\"");
                    let wire = fabric_validate::report_wire::ValidationReportWire::decode_json(
                        &normalized,
                    )
                    .unwrap();
                    let failed = |severity: &str| {
                        stored_rows
                            .iter()
                            .filter(|r| r["passed"] == false && r["severity"] == severity)
                            .count()
                    };
                    let passed = stored_rows.iter().filter(|r| r["passed"] == true).count();
                    let total = stored_rows.len().to_string();
                    let expected = json!({
                        "schema": "computwin.validation-report/v1",
                        "passed": failed("error") == 0, "checks_passed": failed("error") == 0,
                        "authority": {"policy":"diagnostic_review","evidence_level":"diagnostic_only","policy_satisfied":true},
                        "warning_denial":null, "display_filter":null, "omitted_findings":"0", "duration_ms":"0",
                        "summary": {"total":total, "owned_findings":total, "grouped_findings":"0",
                            "passed":passed.to_string(), "failed_errors":failed("error").to_string(),
                            "failed_warnings":failed("warning").to_string(), "failed_informational":failed("info").to_string()},
                        "finding_categories":[], "finding_groups":[]
                    });
                    assert_eq!(serde_json::to_value(wire).unwrap(), expected, "{name}");
                }
                _ => unreachable!("format from FORMATS"),
            }
        }
    }
}

#[test]
fn saved_200mw_report_holds_explicit_nvlink_forwarding() {
    let (inputs, project) = crate::term_simulate_tests::stage_200mw(Some(json!({
        "ROWS": 2, "RACKS": 3, "LEAF_RACKS": 2, "UPLINKS": 30, "SPINES": 4
    })));
    let (_term_root, term) = term_project(&project);
    assert!(seal_of(&term).graph.is_none());
    inputs.close().unwrap();

    let report = |dir: &Path| {
        let output =
            run_child(&json!({"dir": dir, "format": "json", "source_free": true})).unwrap();
        serde_json::from_str::<Value>(&output.replace("<ms>", "0")).unwrap()
    };
    let expected = oracle_report(&term, None, false);
    let saved = report(&term);
    assert_eq!(saved["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(saved["checks"], expected["checks"]);

    let missing_root = tempfile::tempdir().unwrap();
    let missing = resealed_physical_with(missing_root.path(), &term, |tx| {
        assert_eq!(
            tx.execute(
                "delete from physical_fact where (term,collection,key)=(
                    select term,collection,key from physical_fact
                    where collection='internal_topology.device_forwarding' order by term,key limit 1)",
                [],
            )
            .unwrap(),
            1
        );
    });
    let partial = report(&missing);
    assert_eq!(partial["authority"]["evidence_level"], "diagnostic_only");
    let rows = partial["checks"].as_array().unwrap();
    assert_eq!(rows.last().unwrap()["check_name"], "validate.rederivation");
    assert_eq!(
        &rows[..rows.len() - 1],
        expected["checks"].as_array().unwrap()
    );
}

#[test]
fn saved_checked_report_covers_repeated_closed_packet_domains() {
    let (inputs, source) = crate::target_term_tests::authored_repeated_domains();

    let out = tempfile::tempdir().unwrap();
    let saved = out.path().join("saved.graph");
    crate::cmd::cmd_build(
        &source,
        &saved,
        false,
        AuthorityPolicy::RequireChecked,
        Default::default(),
    )
    .unwrap();
    inputs.close().unwrap();
    assert!(!source.exists() && seal_of(&saved).graph.is_none());
    assert!(saved.join("trust/native-design.json").is_file());
    // The checked report can omit the hierarchy recipe from its admissible
    // fact set only after independently verifying it against the model.
    let recipe = fabric_engine::build::rack_hierarchy::FACT;
    let mut wrong_owner =
        model_store::read_sealed(&saved.join(MODEL_FILE), &seal_of(&saved)).unwrap();
    assert_eq!(
        wrong_owner.model.root_facts.get(recipe),
        Some(&json!(wrong_owner.model.root.0))
    );
    wrong_owner
        .model
        .root_facts
        .insert(recipe.into(), json!(u32::MAX));
    let error = fabric_dev_context::term_certificate::verify_saved_report(&wrong_owner)
        .expect_err("a forged hierarchy recipe must still be independently refused");
    assert!(
        format!("{error:#}").contains("a structural rack owner is the sole cell of the design"),
        "{error:#}"
    );

    let validate = |dir: &Path, require_checked| {
        run_child(&json!({
            "dir":dir,"format":"json","source_free":true,"require_checked":require_checked,
        }))
    };
    let expected = oracle_report(&saved, None, false);
    let want = expected["checks"].as_array().unwrap();
    assert_eq!(want.len(), 6);
    let partition = want
        .iter()
        .find(|row| row["check_name"] == "graph.no_partitions")
        .unwrap();
    assert_eq!(
        partition["details"]["component_sizes"],
        json!([20, 20, 19, 19])
    );
    let strict: Value =
        serde_json::from_str(&validate(&saved, true).unwrap().replace("<ms>", "0")).unwrap();
    assert_eq!(strict["authority"]["evidence_level"], "checked");
    assert_eq!(strict["authority"]["policy_satisfied"], true);
    assert_eq!(strict["checks"].as_array().unwrap(), want);

    let forge_root = tempfile::tempdir().unwrap();
    let forged = resealed_checks_with(forge_root.path(), &saved, |checks| {
        let partition = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_partitions")
            .unwrap();
        partition["details"]["component_sizes"] = json!([21, 20, 19, 18]);
    });
    claim_report_certificate(&saved, &forged);
    let error = validate(&forged, true).expect_err("changed partition detail");
    assert!(
        error.contains("the stored report row graph.no_partitions")
            || error.contains("the stored check graph.no_partitions"),
        "{error}"
    );
}

#[test]
fn repeated_packet_report_checks_cable_boundaries_against_independent_wiring() {
    let (inputs, source) = crate::target_term_tests::authored_repeated_domains_with_boundary();
    let out = tempfile::tempdir().unwrap();

    let saved = out.path().join("saved.graph");
    crate::cmd::cmd_build(
        &source,
        &saved,
        false,
        AuthorityPolicy::RequireChecked,
        Default::default(),
    )
    .unwrap();
    inputs.close().unwrap();
    assert!(!source.exists() && seal_of(&saved).graph.is_none());
    assert!(saved.join("trust/native-design.json").is_file());

    let validate = |dir: &Path, strict| {
        run_child(&json!({
            "dir":dir,"format":"json","source_free":true,"require_checked":strict,
        }))
    };
    let report = |out: &str| serde_json::from_str::<Value>(&out.replace("<ms>", "0")).unwrap();
    let reference = oracle_report(&saved, None, false);
    let rows = reference["checks"].as_array().unwrap();
    assert_eq!(rows.len(), 6);
    let bridges = rows
        .iter()
        .find(|r| r["check_name"] == "graph.no_bridges")
        .unwrap();
    assert_eq!(
        bridges["details"]["sample_fabric_bridges"],
        json!(["added_a", "added_b"])
    );
    assert_eq!(bridges["details"]["endpoint_attachment_cable_bridges"], 10);
    for path in [&saved, &saved.join(MODEL_FILE)] {
        let strict = report(&validate(path, true).unwrap());
        assert_eq!(strict["authority"]["evidence_level"], "checked");
        assert_eq!(strict["authority"]["policy_satisfied"], true);
        assert_eq!(strict["checks"], reference["checks"]);
    }

    let forged_owner = tempfile::tempdir().unwrap();
    let forged = resealed_checks_with(forged_owner.path(), &saved, |checks| {
        let row = checks
            .iter_mut()
            .find(|r| r["check_name"] == "graph.no_bridges")
            .unwrap();
        row["details"]["sample_fabric_bridges"] = json!(["added_b", "added_b"]);
    });
    // The original certificate detects a replay. Even after its ID is changed
    // to match the forged file, the boundary witness is independently rejected.
    let stale = validate(&forged, true).expect_err("certificate from the original installation");
    assert!(
        stale.contains("identity differs from the certificate"),
        "{stale}"
    );
    claim_report_certificate(&saved, &forged);
    let error = validate(&forged, true).expect_err("a false saved exterior cable witness");
    assert!(
        error.contains("the stored report row graph.no_bridges")
            || error.contains("the stored check graph.no_bridges"),
        "{error}"
    );
}

#[test]
fn saved_checked_site_rederives_authored_circuit_budget() {
    let inputs = tempfile::tempdir().unwrap();
    copy_dir(design("site-to-die").parent().unwrap(), inputs.path());
    let source = inputs.path().join("design.v");
    let tcl = inputs.path().join("constraints.tcl");
    let authored = std::fs::read_to_string(&tcl).unwrap();
    let cases: Value =
        serde_json::from_slice(&std::fs::read(inputs.path().join("cases.json")).unwrap()).unwrap();
    let a18 = cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == "A18")
        .unwrap();
    let edit = &a18["variant"]["edits"][0];
    assert_eq!(edit["file"], "constraints.tcl");
    let anchor = edit["find"].as_str().unwrap();
    let rejected = edit["replace"].as_str().unwrap();
    assert_eq!(authored.matches(anchor).count(), 1);
    assert_eq!(rejected.matches("359999").count(), 1);
    std::fs::write(&tcl, authored.replace(anchor, rejected)).unwrap();
    let error = match try_build_archive_mode(&source, Default::default()) {
        Ok(_) => panic!("the archive producer accepted the undersized circuit budget"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("360000 mW") && error.contains("359999 mW"),
        "{error}"
    );
    std::fs::write(
        &tcl,
        authored.replace(anchor, &rejected.replace("359999", "360000")),
    )
    .unwrap();

    let out = tempfile::tempdir().unwrap();
    let saved = out.path().join("saved.graph");
    crate::cmd::cmd_build(
        &source,
        &saved,
        false,
        AuthorityPolicy::RequireChecked,
        Default::default(),
    )
    .unwrap();
    use fabric_engine::build::power_membership::checked_explicit_budgets;
    inputs.close().unwrap();
    assert!(!source.exists() && seal_of(&saved).graph.is_none());
    let validate = |dir: &Path, require_checked| {
        run_child(&json!({
            "dir":dir, "format":"json", "source_free":true, "require_checked":require_checked,
        }))
    };
    let parse = |out: &str| serde_json::from_str::<Value>(&out.replace("<ms>", "0")).unwrap();
    let flat = oracle_report(&saved, None, false);
    assert_eq!(flat["checks"].as_array().unwrap().len(), 12);
    assert_eq!(flat["power_budgets"].as_array().unwrap().len(), 1);
    assert_eq!(flat["power_budgets"][0]["used_milliwatts"], 360000);
    assert_eq!(flat["power_budgets"][0]["effective_cap_milliwatts"], 360000);
    assert_eq!(flat["power_budgets"][0]["headroom_milliwatts"], 0);
    let checked = parse(&validate(&saved, true).unwrap());
    assert_eq!(checked["authority"]["evidence_level"], "checked");
    assert_eq!(checked["authority"]["policy_satisfied"], true);
    assert_eq!(checked["power_budgets"], flat["power_budgets"]);
    assert_eq!(checked["checks"], flat["checks"]);

    let original = model_store::read_sealed(&saved.join(MODEL_FILE), &seal_of(&saved)).unwrap();
    let mut altered = original.clone();
    altered.producer.get_mut("power_budgets").unwrap()["assessments"][0]
        ["effective_cap_milliwatts"] = json!(360001);
    let error = checked_explicit_budgets(&altered).unwrap_err();
    assert!(
        format!("{error:#}").contains("disagrees with its authored cap"),
        "{error}"
    );

    let forge_owner = tempfile::tempdir().unwrap();
    let forged = resealed_checks_with(forge_owner.path(), &saved, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == "verify.PowerBudgetNearCap")
            .unwrap();
        row["details"]["headroom_milliwatts"] = json!(1);
    });
    claim_report_certificate(&saved, &forged);
    let error = validate(&forged, true).expect_err("changed budget finding");
    assert!(
        error.contains("the stored report row verify.PowerBudgetNearCap"),
        "{error}"
    );
}

#[test]
fn ordinary_saved_two_hall_validates_the_whole_report() {
    let (inputs, source) = crate::term_view_tests::small_2gw();

    let owned = tempfile::tempdir().unwrap();
    let term = owned.path().join("ordinary.graph");
    crate::cmd::cmd_build(
        &source,
        &term,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    assert!(seal_of(&term).graph.is_none());
    assert!(!term.join("trust/native-design.json").exists());
    inputs.close().unwrap();
    assert!(!source.exists());

    let run = |dir: &Path, require_checked| {
        run_child(&json!({
            "dir": dir, "format": "json", "source_free": true, "require_checked": require_checked,
        }))
    };
    let read = |dir: &Path| -> Value {
        serde_json::from_str(&run(dir, false).unwrap().replace("<ms>", "0")).unwrap()
    };
    let expected = oracle_report(&term, None, false);
    let actual = read(&term);
    assert_eq!(actual["authority"]["evidence_level"], "diagnostic_only");
    let changed = resealed_checks_with(owned.path(), &term, |checks| {
        let bridge = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_bridges")
            .unwrap();
        bridge["details"]["shared_risk_segments"] = json!(5761);
        bridge["message"] = json!(bridge["message"].as_str().unwrap().replacen(
            "5760 physical",
            "5761 physical",
            1,
        ));
    });
    let tampered = run(&changed, false);
    assert!(
        actual["checks"] == expected["checks"]
            && tampered
                .as_ref()
                .is_err_and(|error| error.contains("graph.no_bridges")),
        "saved checks: {}; tampered validation: {tampered:?}",
        actual["checks"].as_array().unwrap().len(),
    );
    let partition_only = |dir: &Path| {
        run_child(&json!({
            "dir": dir, "format": "json", "source_free": true,
            "checks": "graph.no_partitions",
        }))
    };
    let filtered: Value =
        serde_json::from_str(&partition_only(&term).unwrap().replace("<ms>", "0")).unwrap();
    assert_eq!(filtered["checks"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["checks"][0]["check_name"], "graph.no_partitions");
    let degree_owner = tempfile::tempdir().unwrap();
    let wrong_degree = resealed_checks_with(degree_owner.path(), &term, |checks| {
        let degree = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.uniform_degree")
            .unwrap();
        degree["passed"] = json!(false);
    });
    for (damaged, check) in [
        (&changed, "graph.no_bridges"),
        (&wrong_degree, "graph.uniform_degree"),
    ] {
        let hidden = partition_only(damaged);
        assert!(
            hidden.as_ref().is_err_and(|error| error.contains(check)),
            "{hidden:?}"
        );
    }
    assert!(
        run(&term, true).is_err(),
        "an ordinary seal has diagnostic authority"
    );
}

#[test]
fn saved_two_hall_2gw_report_matches_graph_ir_after_source_removal() {
    let (inputs, source) = crate::term_view_tests::small_2gw();
    let (_legacy_owner, legacy) = term_project(&source);

    let owned = tempfile::tempdir().unwrap();
    let term = owned.path().join("two-hall.graph");
    crate::cmd::cmd_build(
        &source,
        &term,
        false,
        AuthorityPolicy::RequireChecked,
        Default::default(),
    )
    .unwrap();
    assert!(seal_of(&term).graph.is_none());
    inputs.close().unwrap();
    assert!(!source.exists());

    let validate = |dir: &Path, require_checked| -> Value {
        let output = run_child(&json!({
            "dir":dir, "format":"json", "source_free":true, "require_checked":require_checked,
        }))
        .unwrap_or_else(|error| panic!("{dir:?}: {error}"));
        serde_json::from_str(&output.replace("<ms>", "0")).unwrap()
    };
    let term_report = validate(&term, true);
    let flat_report = oracle_report(&term, None, false);
    assert_eq!(term_report["authority"]["evidence_level"], "checked");
    assert_eq!(term_report["checks"], flat_report["checks"]);
    let actual = term_report["checks"].as_array().unwrap();
    assert_eq!(actual[3]["details"]["shared_risk_segments"], 5760);
    assert_eq!(
        actual[3]["details"]["endpoint_attachment_cable_bridges"],
        4608
    );

    use fabric_engine::{
        build::paths::{
            hold_closed_path_classes, prove_plain_cable_path_usage, prove_plain_cable_self_mating,
            prove_shared_cable_segments,
        },
        term_graph::{
            connectivity::Engine,
            local_graph::{rows_from_model, rows_with_logical_cut_names, LocalGraphs},
            physical_cuts::compact_routed_optical_cuts,
            physical_hops::proves_fabric_only_components,
            Val,
        },
    };
    use fabric_model::normalized::Table;
    let (_, db) = model_store::physical::open_archive(&term).unwrap();
    let mut primary = model_store::physical::load_primary(&db).unwrap();
    let report = model_store::SavedReportModel::from_physical(std::sync::Arc::new(
        model_store::physical::load_primary(&db).unwrap(),
    ))
    .unwrap();
    assert!(crate::term_certificate::verify_primary_saved_report(&report).unwrap());
    assert_eq!(prove_shared_cable_segments(&primary).unwrap(), Some(5760));
    use fabric_engine::term_graph::physical_cuts::{
        summarize_bridge_facts, wired_optical_partition,
    };
    assert_eq!(
        serde_json::to_value(crate::term_certificate::rederive_reachability(&primary).unwrap())
            .unwrap(),
        serde_json::to_value(&actual[..3]).unwrap(),
    );
    let wiring = wired_optical_partition(&primary, 10)
        .unwrap()
        .expect("physical cuts from installed wiring and device forwarding");
    let summary = summarize_bridge_facts(&wiring.cuts, |_| None)
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(fabric_validate::graph::word_no_bridges(&summary)).unwrap(),
        actual[3],
    );
    // Both switches still exist and the claimed owner counts are unchanged.
    let mut swapped_owners = model_store::physical::load_primary(&db).unwrap();
    let witnesses = swapped_owners.checks[2]["details"]["cut"]["listed"]
        .as_array_mut()
        .unwrap();
    let (first, remaining) = witnesses.split_first_mut().unwrap();
    let left = first["devices"].as_array_mut().unwrap();
    let right = remaining[0]["devices"].as_array_mut().unwrap();
    std::mem::swap(&mut left[0], &mut right[0]);
    for names in [left, right] {
        names.sort_by(|a, b| a.as_str().unwrap().cmp(b.as_str().unwrap()));
    }
    let swapped =
        model_store::SavedReportModel::from_physical(std::sync::Arc::new(swapped_owners)).unwrap();
    let error = crate::term_certificate::verify_primary_saved_report(&swapped)
        .expect_err("switches exchanged between physical components");
    assert!(error.to_string().contains("graph.no_partitions"), "{error}");
    // Exchange two NICs between equal-sized domains on disjoint switch components.
    // Every NIC is still present exactly once and every cable remains intact.
    let mut crossed = model_store::physical::load_primary(&db).unwrap();
    let leaves: Vec<_> = crossed
        .model
        .rows
        .iter()
        .filter(|(key, row)| {
            key.table == Table::DomainDecls
                && matches!(key.key.as_str(), "plane0" | "plane1")
                && row["own"].as_array().is_some_and(|pins| !pins.is_empty())
        })
        .map(|(key, row)| {
            (
                key.clone(),
                row["own"][0].clone(),
                row["clauses"][0]["value"]["pins"][0].clone(),
            )
        })
        .collect();
    let [first, second] = leaves.as_slice() else {
        panic!("expected two leaf domain declarations");
    };
    for (domain, peer) in [(first, second), (second, first)] {
        let row = crossed.model.rows.get_mut(&domain.0).unwrap();
        row["own"][0] = peer.1.clone();
        row["clauses"][0]["value"]["pins"][0] = peer.2.clone();
    }
    assert!(wired_optical_partition(&crossed, 10).unwrap().is_none());
    assert!(crate::term_certificate::rederive_reachability(&crossed)
        .unwrap()
        .is_empty());
    let degree = crate::term_certificate::rederive_uniform_degree(&primary)
        .unwrap()
        .expect("the physical wiring establishes the switch degrees");
    assert_eq!(serde_json::to_value(degree).unwrap(), actual[4]);
    let leaf_face = primary
        .model
        .rows
        .iter_mut()
        .find(|(key, face)| {
            key.table == Table::Faces
                && primary.model.terms[&key.term].label.ends_with("\\hs_leaf")
                && face["pin"] == json!(0)
        })
        .unwrap()
        .1;
    leaf_face["face"] = json!("different_face");
    assert_eq!(prove_shared_cable_segments(&primary).unwrap(), None);
    assert!(wired_optical_partition(&primary, 10).unwrap().is_none());
    // Changing a face label affects mating. Disconnecting its net affects adjacency.
    let mut disconnected = model_store::physical::load_primary(&db).unwrap();
    let (_, hall_nets) = disconnected
        .model
        .rows
        .iter_mut()
        .find(|(key, _)| {
            key.table == Table::Nets
                && disconnected.model.terms[&key.term]
                    .label
                    .ends_with("\\hs_hall")
        })
        .unwrap();
    hall_nets["nets"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter_map(Value::as_array_mut)
        .find(|ends| !ends.is_empty())
        .unwrap()
        .clear();
    assert!(
        crate::term_certificate::rederive_uniform_degree(&disconnected)
            .unwrap()
            .is_none()
    );

    // Historical archives also record closed path classes. Verify those cached
    // rows against the same physical findings before corrupting them below.
    let stored = model_store::read_sealed(&legacy.join(MODEL_FILE), &seal_of(&legacy)).unwrap();
    let classes = hold_closed_path_classes(&stored).unwrap().unwrap();
    let lanes = classes
        .iter()
        .map(|(term, classes)| {
            classes.values().copied().map(u128::from).sum::<u128>()
                * stored.model.placement_counts[term]
        })
        .sum::<u128>();
    assert_eq!(lanes, 9216);
    let usage = prove_plain_cable_path_usage(&stored).unwrap().unwrap();
    assert_eq!(usage.shared_segments(2), Some(5760));
    assert_eq!(usage.shared_segments(4), None);
    assert_eq!(prove_shared_cable_segments(&stored).unwrap(), Some(5760));
    assert!(prove_plain_cable_self_mating(&stored).unwrap());

    let mut wrong_mate = stored.clone();
    let peer = wrong_mate
        .model
        .rows
        .iter_mut()
        .find(|(key, face)| {
            key.table == Table::Faces
                && stored.model.terms[&key.term].label.ends_with("\\hs_leaf")
                && face["pin"] == json!(0)
        })
        .unwrap()
        .1;
    peer["connector"] = json!("different_spelling");
    assert!(!prove_plain_cable_self_mating(&wrong_mate).unwrap());

    let mut split_face = stored.clone();
    let face = split_face
        .model
        .rows
        .iter_mut()
        .find(|(key, face)| {
            key.table == Table::Faces
                && stored.model.terms[&key.term].label.ends_with("\\hs_leaf")
                && face["pin"] == json!(0)
        })
        .unwrap()
        .1;
    face["face"] = json!("different_face");
    assert!(prove_plain_cable_path_usage(&split_face).unwrap().is_none());
    assert_eq!(prove_shared_cable_segments(&split_face).unwrap(), None);

    let named = rows_with_logical_cut_names(&stored.model, &stored.graph).unwrap();
    let optical = LocalGraphs::from_rows(&named, i64::from(stored.model.root.0)).unwrap();
    let cuts = compact_routed_optical_cuts(&stored, &named, &optical, 10)
        .unwrap()
        .expect("the compact proof can refine the coarse groups that cut on this scale");
    assert_eq!(
        (cuts.fabric, cuts.attachment, cuts.shared_segments),
        (0, 4608, 5760)
    );
    let mut terms = optical.physical_terms();
    terms[optical.root].ports.clear();
    let physical = Engine::default().summarize(&terms, optical.root, &[]);
    assert!(proves_fabric_only_components(&stored.model, &named, &physical).unwrap());

    let mut unavailable = named.clone();
    let closing = unavailable
        .iter_mut()
        .position(|row| !row.chain_runs.is_empty())
        .unwrap();
    let explicit = unavailable[closing].chain_runs.remove(0).expand();
    let route = unavailable[closing].chains.len();
    unavailable[closing].chains.extend(explicit);
    assert!(proves_fabric_only_components(&stored.model, &unavailable, &physical).unwrap());
    unavailable[closing].chains[route].attrs.status = Some("unknown".to_owned());
    assert!(!proves_fabric_only_components(&stored.model, &unavailable, &physical).unwrap());
    assert_eq!(
        json!(cuts
            .attachment_sample
            .iter()
            .map(|bridge| bridge.label())
            .collect::<Vec<_>>()),
        actual[3]["details"]["sample_attachment_bridges"],
    );

    assert!(
        compact_routed_optical_cuts(&split_face, &named, &optical, 10)
            .unwrap()
            .is_none()
    );

    let degree = |model: &StoredModel| {
        crate::term_certificate::rederive_uniform_degree(model)
            .ok()
            .flatten()
            .is_some()
    };
    assert!(degree(&stored));

    let mut changed = stored.clone();
    let cable = changed
        .model
        .rows
        .iter_mut()
        .find(|(key, _)| key.table == Table::CableTypes)
        .unwrap()
        .1;
    cable["lane_positions"] = json!(1);
    assert!(!degree(&changed));
    assert!(hold_closed_path_classes(&changed).is_err());

    let mut changed = stored.clone();
    changed.graph.push(
        "tg_link",
        vec![
            Val::Int(0),
            Val::Text("[]".to_owned()),
            Val::Text("[0,0,[]]".to_owned()),
            Val::Text("[0,0]".to_owned()),
            Val::Int(1),
        ],
    );
    changed.graph.push(
        "tg_closed",
        vec![
            Val::Int(i64::from(stored.model.root.0)),
            Val::Int(0),
            Val::Int(1),
            Val::Int(1),
            Val::Int(1),
            Val::Int(0),
            Val::Int(0),
            Val::Int(0),
            Val::Int(0),
        ],
    );
    let error = hold_closed_path_classes(&changed).unwrap_err();
    assert!(
        error.to_string().contains("closed path classes differ"),
        "{error:#}"
    );

    let mut changed = stored.clone();
    let map = changed
        .model
        .rows
        .iter_mut()
        .find(|(key, _)| key.table == Table::CableTypes)
        .unwrap()
        .1["lane_map"]
        .as_array_mut()
        .unwrap();
    map.swap(0, 1);
    let error = fabric_engine::build::paths::hold_cable_map_bindings(&changed).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("differs from its bound cable map"),
        "{error:#}"
    );

    let forge_owner = tempfile::tempdir().unwrap();
    let forged = resealed_checks_with(forge_owner.path(), &term, |checks| {
        let bridge = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_bridges")
            .unwrap();
        bridge["details"]["shared_risk_segments"] = json!(5761);
        bridge["message"] = json!(bridge["message"].as_str().unwrap().replacen(
            "5760 physical",
            "5761 physical",
            1
        ));
    });
    claim_report_certificate(&term, &forged);
    let error = run_child(&json!({
        "dir":forged, "format":"json", "source_free":true, "require_checked":true,
    }))
    .expect_err("the route proof must reject a coherently changed count");
    assert!(
        error.contains("stored report row graph.no_bridges differs"),
        "{error}"
    );
}

#[test]
fn saved_2gw_partition_warning_rederives_islands_and_cut_witnesses() {
    let (inputs, source) = crate::term_view_tests::small_2gw_with_halls(1);
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&source).unwrap()).unwrap();
    manifest["parameters"]["FLOORS"] = json!(1);
    manifest["parameters"]["SPINE_HALLS"] = json!(1);
    std::fs::write(&source, manifest.to_string()).unwrap();
    let term_owner = tempfile::tempdir().unwrap();
    let term = term_owner.path().join("bounded.graph");
    crate::cmd::cmd_build(
        &source,
        &term,
        false,
        AuthorityPolicy::RequireChecked,
        Default::default(),
    )
    .unwrap();
    assert!(seal_of(&term).graph.is_none());
    assert!(term.join("trust/native-design.json").is_file());
    inputs.close().unwrap();
    assert!(!source.exists());

    let run = |dir: &Path| run_child(&json!({"dir":dir, "format":"json", "source_free":true}));
    let report = |text: &str| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();
    let row = |report: &Value, name| {
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == name)
            .unwrap()
            .clone()
    };
    let flat_report = oracle_report(&term, None, false);
    let expected = row(&flat_report, "graph.no_partitions");
    assert_eq!(expected["severity"], "warning");
    assert_eq!(expected["details"]["num_components"], 104);
    let sizes: Vec<_> = std::iter::repeat_n(380, 32)
        .chain(std::iter::repeat_n(145, 72))
        .collect();
    assert_eq!(expected["details"]["component_sizes"], json!(sizes));
    assert_eq!(expected["details"]["declared_domains"], 32);
    assert_eq!(
        expected["details"]["components_without_endpoints_or_switches"],
        0
    );
    assert_eq!(expected["details"]["cut"]["components"], 32);
    let witnesses = expected["details"]["cut"]["listed"].as_array().unwrap();
    assert_eq!(witnesses.len(), 4);
    assert!(witnesses
        .iter()
        .all(|witness| witness["devices"].as_array().unwrap().len() == 20));

    let term_report = run_child(&json!({
        "dir":term, "format":"json","require_checked":true,"source_free":true,
    }))
    .unwrap();
    let term_report = report(&term_report);
    assert_eq!(term_report["authority"]["evidence_level"], "checked");
    assert_eq!(term_report["checks"], flat_report["checks"]);
    assert_eq!(row(&term_report, "graph.no_partitions"), expected);
    let degree = row(&flat_report, "graph.uniform_degree");
    assert_eq!(degree["passed"], true);
    assert_eq!(row(&term_report, "graph.uniform_degree"), degree);
    let bridges = row(&flat_report, "graph.no_bridges");
    assert_eq!(bridges["details"]["fabric_cable_bridges"], 0);
    assert_eq!(
        bridges["details"]["endpoint_attachment_cable_bridges"],
        2304
    );
    assert_eq!(bridges["details"]["shared_risk_segments"], 2880);
    assert_eq!(bridges["details"]["shared_risk_assessed"], false);
    assert_eq!(row(&term_report, "graph.no_bridges"), bridges);

    let bridge_owner = tempfile::tempdir().unwrap();
    let forged = resealed_checks_with(bridge_owner.path(), &term, |checks| {
        let bridges = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_bridges")
            .unwrap();
        bridges["details"]["shared_risk_segments"] = json!(2881);
        bridges["message"] = json!(bridges["message"].as_str().unwrap().replacen(
            "2880 physical",
            "2881 physical",
            1
        ));
    });
    claim_report_certificate(&term, &forged);
    let error = run(&forged).expect_err("wrong shared-risk count");
    assert!(error.contains("graph.no_bridges"), "{error}");

    let degree_owner = tempfile::tempdir().unwrap();
    let forged = resealed_checks_with(degree_owner.path(), &term, |checks| {
        let degree = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.uniform_degree")
            .unwrap();
        degree["message"] = json!("the saved degree finding was changed");
    });
    claim_report_certificate(&term, &forged);
    let error = run(&forged).expect_err("wrong uniform degree finding");
    assert!(error.contains("graph.uniform_degree"), "{error}");

    // A logical edge that names a real cabled packet-switch port cannot
    // be discarded from the GraphIR degree proof.
    let (_oracle_dir, oracle) = query_graph(&term);
    let ordinary = format!("{}/d0_0", witnesses[0]["devices"][0].as_str().unwrap());
    let vertex = oracle
        .vertex_by_path(&ordinary)
        .expect("ordinary physical switch port");
    assert!(oracle
        .edges_of(vertex.id())
        .any(|(id, _)| oracle.edge_by_id(id).is_some_and(|edge| {
            matches!(edge.relation(), fabric_graph::EdgeRelation::PhysicalCable)
        })));
    let seal = seal_of(&term);
    let mut stored = model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    let before = model_store::flat_expansions_on_this_thread();
    let routed_invariants =
        fabric_engine::term_graph::direct_lengths::saved_routed_connector_invariants;
    assert!(routed_invariants(&stored).unwrap());
    let mut unbalanced = stored.clone();
    let panel = unbalanced
        .model
        .rows
        .iter_mut()
        .find(|(key, _)| key.table == fabric_model::normalized::Table::Panels)
        .unwrap()
        .1;
    panel["back_connector"] = json!("undeclared connector");
    assert!(!routed_invariants(&unbalanced).unwrap());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    let (mut key, mut link) = stored
        .model
        .rows
        .iter()
        .find(|(key, _)| key.table == fabric_model::normalized::Table::TopoLogicalLinks)
        .map(|(key, row)| (key.clone(), row.clone()))
        .unwrap();
    stored.model.rows.get_mut(&key).unwrap()["id"] = json!("");
    let error = crate::term_certificate::rederive_bridges(&stored)
        .expect_err("a malformed logical cut name cannot verify");
    assert!(error.to_string().contains("malformed identity"), "{error}");
    stored.model.rows.insert(key.clone(), link.clone());
    let rel = fabric_model::normalized::REL;
    key.term = stored.model.root;
    key.key = "degree-ordinary-boundary".to_owned();
    link["owner_path"] = json!(rel.to_string());
    link["id"] = json!(format!("{rel}/degree-ordinary-boundary"));
    link["from_port"] = json!(format!("{rel}/{ordinary}"));
    link["to_port"] = json!(format!("{rel}/DC/single_floor/halls[0]/hall/rows[0]/row/node_racks[0]/rack/switches[0]/unit/nvlink0"));
    assert!(stored.model.rows.insert(key, link).is_none());
    let before = model_store::flat_expansions_on_this_thread();
    assert!(crate::term_certificate::rederive_uniform_degree(&stored)
        .unwrap()
        .is_none());
    assert!(crate::term_certificate::rederive_bridges(&stored)
        .unwrap()
        .is_none());
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);

    let forged_owner = tempfile::tempdir().unwrap();
    let forged = resealed_checks_with(forged_owner.path(), &term, |checks| {
        let check = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_partitions")
            .unwrap();
        let witnesses = check["details"]["cut"]["listed"].as_array_mut().unwrap();
        let first = witnesses[0]["devices"][0].clone();
        witnesses[0]["devices"][0] = witnesses[1]["devices"][0].clone();
        witnesses[1]["devices"][0] = first;
        for witness in &mut witnesses[..2] {
            witness["devices"]
                .as_array_mut()
                .unwrap()
                .sort_by(|a, b| a.as_str().unwrap().cmp(b.as_str().unwrap()));
        }
    });
    claim_report_certificate(&term, &forged);
    let error = run(&forged).expect_err("wrong physical cut owner");
    assert!(error.contains("graph.no_partitions"), "{error}");

    let numeric_owner = tempfile::tempdir().unwrap();
    let forged = resealed_checks_with(numeric_owner.path(), &term, |checks| {
        let check = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_partitions")
            .unwrap();
        check["details"]["component_sizes"][0] = json!(381);
        check["details"]["component_sizes"][31] = json!(379);
    });
    claim_report_certificate(&term, &forged);
    let error = run(&forged).expect_err("wrong component sizes with same total");
    assert!(error.contains("graph.no_partitions"), "{error}");
}

#[test]
fn saved_optical_fabric_without_panels_rejects_additional_findings() {
    let source = design("onboarding-leaf-spine");
    let (_term, detached) = term_project(&source);
    let original = seal_of(&detached);
    assert!(original.graph.is_none());
    let stored = model_store::read_sealed(&detached.join(MODEL_FILE), &original).unwrap();
    let holds = fabric_engine::term_graph::direct_lengths::saved_routed_connector_invariants;
    assert!(holds(&stored).unwrap());
    use fabric_model::normalized::Table;
    let mut changed = stored.clone();
    let panel = serde_json::to_value(fabric_verilog::specification::ComponentKind::Panel).unwrap();
    let spec = changed
        .bindings
        .specifications
        .values_mut()
        .find(|spec| spec["kind"] == "switch")
        .unwrap();
    spec["kind"] = panel.clone();
    assert!(
        !holds(&changed).unwrap(),
        "a bound panel must have panel evidence"
    );
    let mut changed = stored;
    let (_, nets) = changed
        .model
        .rows
        .iter_mut()
        .find(|(key, row)| key.table == Table::Nets && row["kind"] == "switch")
        .unwrap();
    nets["kind"] = panel;
    assert!(
        !holds(&changed).unwrap(),
        "the wiring still identifies a panel"
    );
    let read = |dir: &Path, filter: Option<&str>| {
        run_child(&json!({"dir": dir, "format":"json", "checks": filter, "source_free": true}))
    };
    let owner = tempfile::tempdir().unwrap();
    let extra = resealed_checks_with(owner.path(), &detached, |checks| {
        let mut added = checks[0].clone();
        added["check_name"] = json!("verify.UnprovedExtra");
        checks.push(added);
    });
    let error = read(&extra, Some("graph.no_partitions"))
        .expect_err("the complete optical report must refuse an extra finding");
    assert!(
        error.contains("additional findings outside the rederived report"),
        "{error}"
    );
    let report = |dir: &Path| {
        let text = read(dir, None).unwrap();
        serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap()
    };
    let current = report(&detached);
    assert_eq!(current["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(
        current["checks"],
        oracle_report(&detached, None, false)["checks"]
    );
}

#[test]
fn saved_optical_plane_contracts_judge_each_complete_cable_route() {
    let row = sealed_only_validation_rejects_a_resealed_change(
        "custom-pairing",
        "graph.no_bridges",
        true,
        "details",
        |row| {
            let count = &mut row["details"]["endpoint_attachment_cable_bridges"];
            assert_eq!(*count, json!(16));
            *count = json!(17);
        },
    );
    assert_eq!(row["details"]["fabric_cable_bridges"], 0);
    assert_eq!(row["details"]["contract_unjudged_bridges"], 0);
}

#[test]
fn saved_listed_plane_claims_replay_routes_and_reject_a_changed_switch_cut() {
    let source = tempfile::tempdir().unwrap();
    copy_dir(design("striped-planes").parent().unwrap(), source.path());
    let path = source.path().join("design.v");
    let (root, detached) = term_project(&path);
    source.close().unwrap();
    let seal = seal_of(&detached);
    assert!(seal.graph.is_none());
    let stored = model_store::read_sealed(&detached.join(MODEL_FILE), &seal).unwrap();
    let recorded = stored.disclosures().unwrap();
    let independently_replayed = fabric_engine::verilog_isolation::compose_saved_contracts(&stored)
        .unwrap()
        .expect("the detached explicit plane declarations must replay from placed switches and cable lanes");
    assert_eq!(independently_replayed.contracts, recorded.plane_contracts);
    assert_eq!(independently_replayed.findings, recorded.isolation_findings);
    assert_eq!(recorded.plane_contracts[0].cuts.len(), 8);
    let report = |dir: &Path| {
        let text = run_child(&json!({"dir": dir, "format": "json", "source_free": true})).unwrap();
        serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap()
    };
    let genuine = report(&detached);
    assert_eq!(genuine["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(
        genuine["checks"],
        oracle_report(&detached, None, false)["checks"]
    );
    let mut isolation = stored.producer["isolation_constraints"].clone();
    assert_eq!(isolation["contracts"][0]["cuts"][0]["pairs_affected"], 28);
    isolation["contracts"][0]["cuts"][0]["pairs_affected"] = json!(27);
    let altered = resealed_physical_with(root.path(), &detached, |tx| {
        assert_eq!(
            tx.execute(
                "update assessment set result = ?1 where name = 'isolation_constraints'",
                [isolation.to_string()],
            )
            .unwrap(),
            1
        );
    });
    for filter in [None, Some("graph.uniform_degree")] {
        let error = run_child(
            &json!({"dir": altered, "checks": filter, "format": "json", "source_free": true}),
        )
        .expect_err("an incorrect saved switch cut must be rejected before display filtering");
        assert!(error.contains("isolation disclosures"), "{error}");
    }
}

#[test]
fn saved_listed_plane_claims_honor_an_authored_shared_chassis_exception() {
    let source = tempfile::tempdir().unwrap();
    copy_dir(design("striped-planes").parent().unwrap(), source.path());
    let path = source.path().join("design.v");
    std::fs::copy(
        source.path().join("design-shared-chassis-allowed.json"),
        source.path().join("design.json"),
    )
    .unwrap();
    let (_owner, detached) = term_project(&path);
    source.close().unwrap();
    let stored = model_store::read_sealed(&detached.join(MODEL_FILE), &seal_of(&detached)).unwrap();
    let actual = fabric_engine::verilog_isolation::compose_saved_contracts(&stored)
        .unwrap()
        .expect("the shared-chassis allow-list can be verified against the detached routes");
    assert_eq!(
        actual.contracts,
        stored.disclosures().unwrap().plane_contracts
    );
    assert_eq!(actual.contracts[0].cuts.len(), 8);
    let report = |dir: &Path| {
        let text = run_child(&json!({"dir":dir,"format":"json","source_free":true})).unwrap();
        serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap()
    };
    assert_eq!(
        report(&detached)["checks"],
        oracle_report(&detached, None, false)["checks"]
    );
}

#[test]
fn derived_plane_allowance_replays_the_remaining_crossed_trunk_findings() {
    use fabric_engine::verilog_isolation::{self, IsolationConstraints};
    use fabric_model::isolation::IsolationFindingKind;

    const ALLOWED: &str = "hall/rows[1]/row/spine_rack/spines[0]/spine";
    const OTHER: &str = "hall/rows[0]/row/spine_rack/spines[0]/spine";
    let source = tempfile::tempdir().unwrap();
    copy_dir(design("dual-rail-clos").parent().unwrap(), source.path());
    let manifest = source.path().join("design.json");
    std::fs::copy(source.path().join("design-crossed-warning.json"), &manifest).unwrap();
    let script = source.path().join("constraints-warning.tcl");
    let original = std::fs::read_to_string(&script).unwrap();
    let scoped = format!(
        "{original}\nset_property RT_CONTRACT_ALLOW_SHARED [get_cells {{{ALLOWED}}}] [get_contracts dual_rail]\n"
    );
    let read_isolation = |entry: &Path| -> IsolationConstraints {
        let (_root, dir) = term_project(entry);
        let stored = model_store::read_sealed(&dir.join(MODEL_FILE), &seal_of(&dir)).unwrap();
        serde_json::from_value(stored.producer["isolation_constraints"].clone()).unwrap()
    };
    let independent = read_isolation(&manifest);
    assert_eq!(independent.findings.len(), 4);
    std::fs::write(&script, &scoped).unwrap();

    let before = model_store::flat_expansions_on_this_thread();
    let (term_owner, detached) = term_project(&manifest);
    assert!(seal_of(&detached).graph.is_none());
    source.close().unwrap();

    let saved = model_store::read_sealed(&detached.join(MODEL_FILE), &seal_of(&detached)).unwrap();
    let expected: IsolationConstraints =
        serde_json::from_value(saved.producer["isolation_constraints"].clone()).unwrap();
    assert_eq!(expected.findings.len(), 3);
    assert_eq!(
        expected.findings,
        independent
            .findings
            .into_iter()
            .filter(|finding| finding.element.as_deref() != Some(ALLOWED))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        expected.findings[0].kind,
        IsolationFindingKind::SharedElement
    );
    assert_eq!(expected.findings[0].element.as_deref(), Some(OTHER));
    assert!(expected.findings[1..]
        .iter()
        .all(|finding| finding.kind == IsolationFindingKind::CrossingLink));

    assert_eq!(
        verilog_isolation::compose_saved_contracts(&saved).unwrap(),
        Some(expected.clone())
    );
    let recorded = saved.disclosures().unwrap();
    assert_eq!(recorded.plane_contracts, expected.contracts);
    assert_eq!(recorded.isolation_findings, expected.findings);
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);

    let report = |dir: &Path| {
        let text = run_child(&json!({"dir": dir, "format": "json", "source_free": true})).unwrap();
        serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap()
    };
    assert_eq!(
        report(&detached)["checks"],
        oracle_report(&detached, None, false)["checks"]
    );

    let mut isolation = saved.producer["isolation_constraints"].clone();
    let pairs = &mut isolation["contracts"][0]["cuts"][0]["pairs_affected"];
    let found = pairs.as_u64().unwrap();
    assert!(found > 0);
    *pairs = json!(found - 1);
    let altered = resealed_physical_with(term_owner.path(), &detached, |tx| {
        assert_eq!(
            tx.execute(
                "update assessment set result = ?1 where name = 'isolation_constraints'",
                [isolation.to_string()],
            )
            .unwrap(),
            1
        );
    });
    let error = run_child(&json!({
        "dir": altered, "checks": "graph.uniform_degree", "format": "json", "source_free": true
    }))
    .expect_err("the independent replay must reject the forged cut before display filtering");
    assert!(error.contains("isolation disclosures"), "{error}");
}

#[test]
fn saved_plane_and_wiring_findings_match_independent_routes_and_hdl_ranges() {
    use fabric_engine::{
        term_graph::Val,
        verilog_isolation::{self, IsolationConstraints},
    };

    for (map, expected_count) in [("p; d", 0), ("p; (d+1)%nd", 64)] {
        let project = tempfile::tempdir().unwrap();
        copy_dir(design("dual-rail-clos").parent().unwrap(), project.path());
        let source = project.path().join("design.json");
        let manifest = std::fs::read_to_string(&source).unwrap();
        let script = project.path().join("constraints-contract.tcl");
        let original = std::fs::read_to_string(&script).unwrap();
        std::fs::write(
            &script,
            format!(
                r"{original}
set r [create_wiring_rule trunk_a]
set_property RT_WIRING_FROM [get_pins -regexp {{^hall/rows\[[01]\]/row/leaf_racks\[[0-3]\]/rack/leaf_a/up\[[0-7]\]$}}] $r
set_property RT_WIRING_TO [get_pins -regexp {{^hall/rows\[0\]/row/spine_rack/spines\[[0-7]\]/spine/down\[[0-7]\]$}}] $r
set_property RT_WIRING_PATTERN full_bipartite $r
set_property RT_WIRING_MAP {{{map}}} $r
set_property RT_WIRING_SEVERITY warning $r
"
            ),
        )
        .unwrap();
        let input: Value = serde_json::from_str(&manifest).unwrap();

        std::fs::write(&source, input.to_string()).unwrap();
        let (owner, detached) = term_project(&source);
        let seal = seal_of(&detached);
        assert!(seal.graph.is_none());
        let saved = model_store::read_sealed(&detached.join(MODEL_FILE), &seal).unwrap();
        let independent: IsolationConstraints =
            serde_json::from_value(saved.producer["isolation_constraints"].clone()).unwrap();
        assert_eq!(independent.findings.len(), expected_count);
        assert!(independent
            .findings
            .iter()
            .all(|item| item.message.starts_with("wiring_mismatch:")));

        project.close().unwrap();
        let replayed = verilog_isolation::compose_saved_contracts(&saved)
            .unwrap()
            .expect("the routed plane and authored wiring rules both need an independent proof");
        assert_eq!(replayed, independent);
        let result = run_child(&json!({"dir":detached,"format":"json","source_free":true}));
        let detached_report: Value =
            serde_json::from_str(&result.unwrap().replace("<ms>", "0")).unwrap();
        let expected = oracle_report(&detached, None, false);
        assert_eq!(detached_report["checks"], expected["checks"]);

        let (target_term, mut range) = saved
            .graph
            .rows("term_fact")
            .iter()
            .filter(|row| row[1] == Val::text("fixed_port_alias_ranges"))
            .find_map(|row| {
                let (Val::Int(term), Val::Text(text)) = (&row[0], &row[2]) else {
                    return None;
                };
                let range = serde_json::from_str::<Value>(text).unwrap();
                range["up"].is_object().then_some((*term, range))
            })
            .expect("the selected switch interface has an HDL range");
        let ascending = range["up"]["ascending"].as_bool().unwrap();
        range["up"]["ascending"] = json!(!ascending);
        let changed = resealed_physical_with(owner.path(), &detached, |tx| {
            tx.execute(
                "insert or replace into definition_assessment(term,name,result) values(?1,'fixed_port_alias_ranges',?2)",
                rusqlite::params![target_term, range.to_string()],
            )
            .unwrap();
        });
        let error = run_child(&json!({
            "dir":changed,"checks":"graph.uniform_degree","format":"json","source_free":true
        }))
        .expect_err("changed HDL-to-physical mapping must fail before report filtering");
        assert!(
            error.contains("wiring pin binding") || error.contains("saved pin range differs"),
            "{error}"
        );
    }
}

#[test]
fn saved_global_nic_designs_recompute_reachability_and_physical_bridges() {
    let reach = sealed_only_validation_rejects_a_resealed_wrong_check(
        "dragonfly",
        "graph.full_mesh_reachability",
        true,
    );
    assert!(reach["message"]
        .as_str()
        .unwrap()
        .contains("under the global contract"));
    let cuts = sealed_only_validation_rejects_a_resealed_change(
        "edge-modular-90kw",
        "graph.no_bridges",
        true,
        "details",
        |row| {
            let count = row["details"]["endpoint_attachment_cable_bridges"]
                .as_u64()
                .unwrap();
            assert!(count > 0);
            row["details"]["endpoint_attachment_cable_bridges"] = json!(count - 1);
        },
    );
    assert_eq!(cuts["details"]["fabric_cable_bridges"], 0);
}

#[test]
fn saved_global_optical_fabric_replays_all_findings_and_counts_terminal_attachments() {
    let row = sealed_only_validation_rejects_a_resealed_change(
        "hardware-nvidia-sn5600",
        "graph.no_bridges",
        true,
        "details",
        |row| {
            let count = &mut row["details"]["endpoint_attachment_cable_bridges"];
            assert_eq!(*count, json!(2));
            *count = json!(3);
        },
    );
    assert_eq!(row["details"]["fabric_cable_bridges"], 0);

    let (_owner, path) = term_project(&design("hardware-nvidia-sn5600"));
    let mut stored = model_store::read_sealed(&path.join(MODEL_FILE), &seal_of(&path)).unwrap();
    use fabric_engine::term_graph::direct_lengths::saved_routed_connector_invariants;
    assert!(saved_routed_connector_invariants(&stored).unwrap());
    let roots = stored.model.cells.get_mut(&stored.model.root).unwrap();
    assert!(roots.len() > 1);
    roots.last_mut().unwrap().name = "NMS-spare".into();
    assert!(
        !saved_routed_connector_invariants(&stored).unwrap(),
        "every root cable prefix must exclude the no-match sentinel"
    );
}

#[test]
fn saved_inferred_plain_panel_routes_rederive_the_complete_checked_report() {
    use crate::cmd::{run_design_checks, verilog_check_inputs};
    let project = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), project.path().join(shared)).unwrap();
    }
    let source = project
        .path()
        .join("examples/designs/cutsheet-sample-infer");
    copy_dir(design("cutsheet-sample-infer").parent().unwrap(), &source);
    let input = source.join("design.v");
    let (_term_owner, term) = term_project(&input);
    let seal = seal_of(&term);
    assert!(seal.graph.is_none());
    std::fs::remove_dir_all(&source).unwrap();
    let stored = model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    let flat_fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let producer = stored.disclosures().unwrap();
    let expected =
        run_design_checks(verilog_check_inputs(&flat_fabric, &producer), None, None).unwrap();
    let expected: Vec<Value> =
        serde_json::from_value(serde_json::to_value(expected.checks()).unwrap()).unwrap();
    assert_eq!(stored.graph.row_count("tg_domain"), 0);
    assert_eq!(stored.checks, expected);
    assert!(
        crate::term_certificate::verify_saved_report(&stored).unwrap(),
        "sealed inferred plain-panel routes must rederive the complete saved report"
    );

    let damaged = tempfile::tempdir().unwrap();
    let forged = resealed_checks_with(damaged.path(), &term, |checks| {
        let bridge = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_bridges")
            .unwrap();
        assert_eq!(bridge["details"]["endpoint_attachment_cable_bridges"], 8);
        bridge["details"]["endpoint_attachment_cable_bridges"] = json!(7);
    });
    let resealed = seal_of(&forged);
    assert_ne!(seal.model_id, resealed.model_id);
    let forged = model_store::read_sealed(&forged.join(MODEL_FILE), &resealed).unwrap();
    let error = crate::term_certificate::verify_saved_report(&forged).unwrap_err();
    assert!(format!("{error:#}").contains("graph.no_bridges differs"));
}

#[test]
fn saved_mapped_cable_fabrics_rederive_the_complete_flat_report() {
    for (design, fabric, attachments, pairs) in [
        ("designer-shuffle", 2u64, 2u64, [(28, 28), (12, 28)]),
        ("binary-cable-shuffle", 0, 2, [(1, 1), (1, 1)]),
    ] {
        // The generated inputs use a project-root generation lock. Keep
        // its original file names, relative paths, and exact closed inputs.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let relative = Path::new("examples/designs").join(design);
        let original = root.join(&relative);
        let inputs = tempfile::tempdir().unwrap();
        let staging = inputs.path().join(&relative);
        copy_dir(&original, &staging);
        let read = |name| -> Value {
            serde_json::from_slice(&std::fs::read(original.join(name)).unwrap()).unwrap()
        };
        let copy_input = |relative: &Path| {
            let destination = inputs.path().join(relative);
            std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
            std::fs::copy(root.join(relative), destination).unwrap();
        };
        let manifest = read("design.json");
        for field in ["sources", "specifications"] {
            for entry in manifest[field].as_array().unwrap() {
                let input = original
                    .join(entry.as_str().unwrap())
                    .canonicalize()
                    .unwrap();
                copy_input(input.strip_prefix(&root).unwrap());
            }
        }
        let lock = read("generation.lock.json");
        copy_input(Path::new(lock["generator"]["path"].as_str().unwrap()));
        for field in ["inputs", "outputs"] {
            for name in lock[field].as_object().unwrap().keys() {
                copy_input(Path::new(name));
            }
        }

        let source = staging.join("design.v");
        let (owner, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        inputs.close().unwrap();
        assert!(!source.exists());

        if design == "binary-cable-shuffle" {
            let run_opt_in = |input: &Path| {
                run_child(&json!({
                    "dir": input,
                    "checks": format!("{OPT_IN_PER_NIC},{OPT_IN}"),
                    "format": "json",
                    "source_free": true,
                }))
            };
            let expected = oracle_child(&saved, Some(&format!("{OPT_IN_PER_NIC},{OPT_IN}")), false);
            for input in [&saved, &saved.join(MODEL_FILE)] {
                assert_same(
                    &run_opt_in(input),
                    &expected,
                    "binary switch-removal report",
                );
            }
        }

        let (_graph_dir, graph) = query_graph(&saved);
        let bridges = crate::cmd::bridge_answer(&graph).unwrap();
        assert_eq!(
            (bridges.fabric, bridges.attachment),
            (u128::from(fabric), u128::from(attachments))
        );
        let combined = crate::term_analyze::cut_answers(&saved, true, true)
            .unwrap()
            .expect("the detached mapped cable routes cover both cut analyses");
        assert_eq!(combined.bridges, Some(bridges), "{design}");
        assert_eq!(
            combined.articulation,
            Some(crate::cmd::articulation_answer(&graph)),
            "{design}"
        );
        crate::term_graph_tests::assert_saved_reachability_matches_graphir(&saved, &graph, pairs);

        let run = |dir: &Path, checks: Option<&str>| {
            run_child(&json!({"dir": dir, "format": "json", "checks": checks, "source_free": true}))
        };
        let report = |dir: &Path| -> Value {
            serde_json::from_str(&run(dir, None).unwrap().replace("<ms>", "0")).unwrap()
        };
        let flat = oracle_report(&saved, None, false);
        let held = report(&saved);
        let bridge = flat["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == "graph.no_bridges")
            .unwrap();
        assert_eq!(
            bridge["details"]["fabric_cable_bridges"], fabric,
            "{design}"
        );
        assert_eq!(
            bridge["details"]["endpoint_attachment_cable_bridges"], attachments,
            "{design}"
        );
        assert_eq!(held["authority"]["evidence_level"], "diagnostic_only");
        assert_eq!(held["checks"], flat["checks"], "{design}");
        let wrong = resealed_checks_with(owner.path(), &saved, |checks| {
            let bridge = checks
                .iter_mut()
                .find(|row| row["check_name"] == "graph.no_bridges")
                .unwrap();
            bridge["details"]["endpoint_attachment_cable_bridges"] = json!(attachments + 1);
        });
        for filter in [None, Some("graph.uniform_degree")] {
            let error = run(&wrong, filter).expect_err("incorrect bridge detail");
            assert!(
                error.contains("the stored report row graph.no_bridges differs"),
                "{error}"
            );
        }
    }
}

#[test]
fn routed_plane_contracts_replay_with_separate_gpu_incidence() {
    let bridge = sealed_only_validation_rejects_a_resealed_change(
        "onboarding-rack-elevation",
        "graph.no_bridges",
        true,
        "details",
        |row| {
            assert_eq!(row["details"]["endpoint_attachment_cable_bridges"], 128);
            row["details"]["endpoint_attachment_cable_bridges"] = json!(129);
        },
    );
    assert_eq!(bridge["passed"], false);
    assert_eq!(bridge["details"]["fabric_cable_bridges"], 0);
}

#[test]
fn packet_contract_replay_declines_a_logical_link_to_a_real_nic() {
    use fabric_engine::term_graph::local_graph::{
        rows_with_logical_incidence, LocalGraphs, PhysicalKind, PortNode, VClass,
    };
    use fabric_engine::verilog_isolation::compose_saved_contracts;
    use fabric_model::normalized::{absolutize_str, Table};

    let (_root, detached) = term_project(&design("onboarding-rack-elevation"));
    let seal = seal_of(&detached);
    assert!(seal.graph.is_none());
    let mut stored = model_store::read_sealed(&detached.join(MODEL_FILE), &seal).unwrap();
    let proved = compose_saved_contracts(&stored).unwrap().unwrap();
    let disclosed = stored.disclosures().unwrap();
    assert_eq!(proved.contracts, disclosed.plane_contracts);
    assert_eq!(proved.findings, disclosed.isolation_findings);

    let rows = rows_with_logical_incidence(&stored.model, &stored.graph).unwrap();
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(stored.model.root.0)).unwrap();
    let (key, link) = stored
        .model
        .rows
        .iter_mut()
        .find(|(key, row)| {
            key.table == Table::TopoLogicalLinks
                && row["from_port"]
                    .as_str()
                    .is_some_and(|port| port.contains("/node/"))
        })
        .unwrap();
    let from = link["from_port"].as_str().unwrap();
    let (device, _) = from.rsplit_once('/').unwrap();
    let resolved = graph
        .resolve_scope_from(
            graph.ids[&i64::from(key.term.0)],
            absolutize_str(device, "").trim_start_matches('/'),
        )
        .unwrap();
    let packet = graph.info[resolved.term]
        .iter()
        .find(|port| {
            !port.proxy
                && port.node == PortNode::Plain
                && port.class == VClass::Endpoint
                && port.physical_kind == PhysicalKind::Port
        })
        .unwrap();
    let packet = packet.pin_name.as_deref().unwrap();
    link["from_port"] = json!(format!("{device}/{packet}"));
    assert_eq!(link["mode"]["protocol"], "nvlink");
    assert!(compose_saved_contracts(&stored).unwrap().is_none());
    for policy in [
        fabric_analysis::RoutingPolicy::Any,
        fabric_analysis::RoutingPolicy::ValleyFree,
    ] {
        assert!(
            crate::term_analyze::reachability_from_model(&stored, false, policy)
                .unwrap()
                .is_none(),
            "{policy:?} accepted the logical link carried into a physical packet terminal"
        );
    }
}

#[test]
fn saved_repeated_isolated_computes_rederive_every_finding() {
    let inputs = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), inputs.path().join(shared)).unwrap();
    }
    let source = inputs.path().join("examples/designs/fill-in-gpu-node");
    copy_dir(design("fill-in-gpu-node").parent().unwrap(), &source);
    let input = source.join("design.v");
    let (owner, saved) = term_project(&input);
    assert!(seal_of(&saved).graph.is_none());
    inputs.close().unwrap();
    let run = |dir: &Path, filter: Option<&str>| {
        run_child(&json!({"dir":dir, "checks":filter, "format":"json", "source_free":true}))
    };
    let report = |dir: &Path| -> Value {
        serde_json::from_str(&run(dir, None).unwrap().replace("<ms>", "0")).unwrap()
    };
    let expected = oracle_report(&saved, None, false);
    let actual = report(&saved);
    assert_eq!(expected["checks"].as_array().unwrap().len(), 6);
    assert_eq!(
        expected["checks"][2]["details"]["component_sizes"],
        json!([1, 1])
    );
    assert_eq!(actual["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(actual["checks"], expected["checks"]);
    let forged = resealed_checks_with(owner.path(), &saved, |checks| {
        let row = checks
            .iter_mut()
            .find(|r| r["check_name"] == "graph.no_partitions")
            .unwrap();
        row["details"]["num_components"] = json!(1);
    });
    for filter in [None, Some("graph.uniform_degree")] {
        let error = run(&forged, filter).expect_err("false number of isolated components");
        assert!(error.contains("graph.no_partitions differs"), "{error}");
    }
}

#[test]
fn saved_nvl72_racks_recompute_their_plane_and_bridge_findings() {
    let plane = sealed_only_validation_rejects_a_resealed_wrong_check(
        "nvl72-one-rack",
        "verify.IsolationIndependence",
        true,
    );
    assert_eq!(
        plane["message"],
        "1 plane contract(s) hold: independent_planes"
    );
    let cut = sealed_only_validation_rejects_a_resealed_change(
        "nvl72-two-racks",
        "graph.no_bridges",
        true,
        "details",
        |row| {
            let bridges = row["details"]["fabric_cable_bridges"].as_u64().unwrap();
            row["details"]["fabric_cable_bridges"] = json!(bridges + 1);
        },
    );
    assert!(
        cut["details"]["endpoint_attachment_cable_bridges"]
            .as_u64()
            .unwrap()
            > 0
    );
}

#[test]
fn detached_scoped_power_budgets_validate_as_counted_families() {
    use fabric_engine::build::power_membership::{FACT, POLICY_FACT};
    const NEAR: &str = "verify.PowerBudgetNearCap";
    let run = |dir: &Path| run_child(&json!({"dir":dir, "format":"json", "source_free":true}));
    let find_power_row = |report: &Value| {
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == NEAR)
            .unwrap()
            .clone()
    };
    let parse = |text: &str| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();
    for manifest in ["design.json", "design-pico.json"] {
        let input = tempfile::tempdir().unwrap();
        copy_dir(design("dual-rail-clos").parent().unwrap(), input.path());
        let source = input.path().join(manifest);

        let (_owner, archive) = term_project(&source);
        assert!(seal_of(&archive).graph.is_none());
        let source_driven = parse(&run_child(&json!({"dir":source, "format":"json"})).unwrap());
        let replayed =
            run_child(&json!({"dir":archive, "sources":source, "format":"json"})).unwrap();
        assert_eq!(
            parse(&replayed)["power_budgets"],
            source_driven["power_budgets"]
        );
        input.close().unwrap();

        let reference = oracle_report(&archive, None, false);
        let saved = parse(&run(&archive).unwrap());
        let families = saved["power_budgets"].as_array().unwrap();
        assert_eq!(find_power_row(&saved), find_power_row(&reference));
        assert_eq!(saved["power_budgets"], source_driven["power_budgets"]);
        let scoped = families.len() == 5;
        if !scoped {
            assert_eq!(families.len(), 10, "legacy root scope");
            continue;
        }
        for family in families {
            assert_eq!(family["placements"], 2);
            let scope = family["scope"].as_str().unwrap();
            assert!(scope.contains("rows[0]"), "{scope}");
        }
        let subject = families[0]["scope"].as_str().unwrap();
        let baseline =
            model_store::read_sealed(&archive.join(MODEL_FILE), &seal_of(&archive)).unwrap();

        for field in ["count", "owner", "placement", "stale wording"] {
            let forged_owner = tempfile::tempdir().unwrap();
            let tampered = match field {
                "count" => {
                    let mut fact = baseline.producer["power_budgets"].clone();
                    fact["assessments"][0]["placements"] = json!(1);
                    resealed_physical_with(forged_owner.path(), &archive, |tx| {
                        assert_eq!(
                            tx.execute(
                                "update assessment set result = ?1 where name = 'power_budgets'",
                                [fact.to_string()],
                            )
                            .unwrap(),
                            1
                        );
                    })
                }
                "owner" => {
                    let mut fact = baseline.producer[POLICY_FACT].clone();
                    fact[subject]["declaring_term"] = json!(baseline.model.root.0);
                    resealed_physical_with(forged_owner.path(), &archive, |tx| {
                        assert_eq!(
                            tx.execute(
                                "update assessment set result = ?1 where name = ?2",
                                rusqlite::params![fact.to_string(), POLICY_FACT],
                            )
                            .unwrap(),
                            1
                        );
                    })
                }
                "placement" => {
                    let other = subject.replace("rows[0]", "rows[1]");
                    let chain = baseline.model.chain_of_path(&other).unwrap();
                    let mut fact = baseline.producer[FACT].clone();
                    fact["scopes"][subject]["chain"] = json!(chain);
                    resealed_physical_with(forged_owner.path(), &archive, |tx| {
                        assert_eq!(
                            tx.execute(
                                "update assessment set result = ?1 where name = ?2",
                                rusqlite::params![fact.to_string(), FACT],
                            )
                            .unwrap(),
                            1
                        );
                    })
                }
                _ => resealed_checks_with(forged_owner.path(), &archive, |checks| {
                    checks
                        .iter_mut()
                        .find(|row| row["check_name"] == NEAR)
                        .unwrap()["message"] = json!("6 power budget(s) at or below 80% of cap");
                }),
            };
            let error = run(&tampered).expect_err(field);
            let named = match field {
                "count" => "stored power_budgets assessments differ from derived budgets",
                "owner" => "stored power_budget_authored_caps differs from authored caps",
                "placement" => "stored power_budget_membership differs from derived membership",
                _ => "verify.PowerBudgetNearCap",
            };
            assert!(error.contains(named), "{manifest} {error}");
        }
    }
}

#[test]
fn saved_datacenter_recomputes_its_plane_contract_with_the_power_budget() {
    let plane = sealed_only_validation_rejects_a_resealed_wrong_check(
        "datacenter",
        "verify.IsolationIndependence",
        true,
    );
    assert_eq!(
        plane["message"],
        "1 plane contract(s) hold: independent_planes"
    );
}

#[test]
fn saved_cm2_recomputes_connectivity_across_logical_scopes_and_physical_rows() {
    use fabric_model::normalized::{Table, REL};

    let inputs = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), inputs.path().join(shared)).unwrap();
    }
    let staged = inputs.path().join("examples/designs/showcase-cm-2");
    copy_dir(design("showcase-cm-2").parent().unwrap(), &staged);
    let manifest = staged.join("design.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    doc["parameters"]["DIMENSIONS"] = json!(4);
    std::fs::write(manifest, doc.to_string()).unwrap();
    let design = staged.join("design.v");
    let (owner, saved) = term_project(&design);
    inputs.close().unwrap();
    assert!(seal_of(&saved).graph.is_none());
    let run = |path: &Path, filter: Option<&str>| {
        run_child(&json!({"dir":path, "checks":filter, "format":"json", "source_free":true}))
    };
    let report = |path: &Path| -> Value {
        serde_json::from_str(&run(path, None).unwrap().replace("<ms>", "0")).unwrap()
    };
    let expected = oracle_report(&saved, None, false);
    assert_eq!(expected["checks"].as_array().unwrap().len(), 6);
    assert!(expected["checks"][0]["message"]
        .as_str()
        .unwrap()
        .contains("16 NICs"));
    let actual = report(&saved);
    assert_eq!(actual["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(actual["checks"], expected["checks"]);

    let baseline = model_store::read_sealed(&saved.join(MODEL_FILE), &seal_of(&saved)).unwrap();
    let (rack_key, mut rack_row) = baseline
        .model
        .rows
        .iter()
        .find(|(key, _)| key.table == Table::Racks)
        .map(|(k, v)| (k.clone(), v.clone()))
        .unwrap();
    assert_eq!(rack_row["row"], REL.to_string());
    let id = rack_row["id"].as_str().unwrap().to_owned();
    let (scope, _) = id.rsplit_once('/').unwrap();
    assert!(scope.ends_with("/node"));
    rack_row["row"] = json!(scope);
    let wrong_row = resealed_physical_with(owner.path(), &saved, |tx| {
        assert_eq!(
            tx.execute(
                "update physical_fact set value = ?1
                 where term = ?2 and collection = 'racks' and key = ?3",
                rusqlite::params![
                    rack_row.to_string(),
                    i64::from(rack_key.term.0),
                    rack_key.key
                ],
            )
            .unwrap(),
            1
        );
    });
    assert!(report(&wrong_row)["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["check_name"] == "validate.rederivation"));

    let omitted = tempfile::tempdir().unwrap();
    let no_claims = resealed_physical_with(omitted.path(), &saved, |tx| {
        tx.execute(
            "delete from physical_fact where collection = 'graph_hierarchy' and json_extract(value, '$.kind') = 'row'",
            [],
        )
        .unwrap();
        tx.execute(
            "update physical_fact set value = json_set(value, '$.row', null) where collection = 'racks'",
            [],
        )
        .unwrap();
    });
    assert!(report(&no_claims)["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["check_name"] == "validate.rederivation"));

    let change = tempfile::tempdir().unwrap();
    let wrong_check = resealed_checks_with(change.path(), &saved, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.full_mesh_reachability")
            .unwrap();
        row["message"] = json!("invented reachability result");
    });
    let error = run(&wrong_check, Some("graph.uniform_degree")).unwrap_err();
    assert!(
        error.contains("graph.full_mesh_reachability differs"),
        "{error}"
    );
}

#[test]
fn saved_single_member_planes_rederive_named_nics() {
    for (design, check) in [
        (
            "lane-diversity-800g-1xmpo16",
            "graph.full_mesh_reachability",
        ),
        ("lane-diversity-800g-8xlc", "graph.fabric_only_reachability"),
    ] {
        let row = sealed_only_validation_rejects_a_resealed_change(
            design,
            check,
            true,
            "message",
            |row| {
                let message = row["message"].as_str().unwrap();
                assert!(message.contains("node0/nic2"));
                row["message"] = json!(message.replace("node0/nic2", "node0/nic7"));
            },
        );
        let message = row["message"].as_str().unwrap();
        assert!(message.contains("8 NICs alone in its domain"));
        assert!(message.ends_with("and 5 more)"));
    }
}

#[test]
fn saved_directly_cabled_racks_rederive_source_findings() {
    for (name, attachments, fabric_bridges) in
        [("rack-to-chip", 16, 0), ("oriented-frames", 32, 32)]
    {
        let inputs = tempfile::tempdir().unwrap();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repo.join(shared), inputs.path().join(shared)).unwrap();
        }
        let source = inputs.path().join("examples/designs").join(name);
        copy_dir(design(name).parent().unwrap(), &source);
        let input = source.join("design.v");
        let (owner, saved) = term_project(&input);
        inputs.close().unwrap();
        let run = |dir: &Path, filter: Option<&str>| {
            run_child(&json!({"dir":dir, "format":"json", "source_free":true, "checks":filter}))
        };
        let report = |dir: &Path| -> Value {
            serde_json::from_str(&run(dir, None).unwrap().replace("<ms>", "0")).unwrap()
        };
        let expected = oracle_report(&saved, None, false);
        let held = report(&saved);
        let bridge = expected["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["check_name"] == "graph.no_bridges")
            .unwrap();
        assert_eq!(
            bridge["details"]["endpoint_attachment_cable_bridges"],
            attachments
        );
        assert_eq!(bridge["details"]["fabric_cable_bridges"], fabric_bridges);
        assert_eq!(held["authority"]["evidence_level"], "diagnostic_only");
        assert_eq!(held["checks"], expected["checks"], "{name}");
        let forged = resealed_checks_with(owner.path(), &saved, |checks| {
            let bridge = checks
                .iter_mut()
                .find(|r| r["check_name"] == "graph.no_bridges")
                .unwrap();
            bridge["details"]["fabric_cable_bridges"] = json!(fabric_bridges + 1);
        });
        for filter in [None, Some("verify.CableLengthFeasibility")] {
            let failure = run(&forged, filter).expect_err("changed cable bridge count");
            assert!(
                failure.contains("graph.no_bridges differs"),
                "{name}: {failure}"
            );
        }
    }
}

#[test]
fn sealed_disjoint_ranked_pairs_rederive_the_attached_cut_and_singletons() {
    use std::fs;

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let source = tempfile::tempdir().unwrap();
    let stage = source.path();
    let from = fixture.join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(from).unwrap()).unwrap();
    let server = &mut specs["components"][0];
    let port = &server["terminals"][0];
    let ports = ["p0", "p1", "p2"]
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let mut terminal = port.clone();
            terminal["id"] = json!(name);
            terminal["logical_index"] = json!(index);
            if name == "p2" {
                terminal["connector"] = json!("Mpo12");
            }
            terminal
        })
        .collect::<Vec<_>>();
    server["terminals"] = json!(ports);
    server["interfaces"]["uplink"]["binding"] =
        json!({"kind":"pool", "width":2, "allowed":["p0","p1","p2"]});
    fs::write(stage.join("devices.json"), specs.to_string()).unwrap();

    let hdl = fs::read_to_string(fixture.join("design.v")).unwrap()
        .replace("inout wire uplink", "inout wire [1:0] uplink")
        .replace("wire left_end, right_end;", "wire [1:0] left_end, right_end;")
        .replace("server right(", "right_server right(")
        .replace("fiber cable(.a(left_end), .b(right_end));",
            "fiber cable0(.a(left_end[0]), .b(right_end[0]));\n    fiber cable1(.a(left_end[1]), .b(right_end[1]));")
        + "(* blackbox, rt_spec = \"example.server.v1\" *)\nmodule right_server(inout wire [1:0] uplink); endmodule\n";
    fs::write(stage.join("design.v"), hdl).unwrap();
    fs::write(
        stage.join("constraints.tcl"),
        "set_property RT_PHYSICAL_PORT p0 [get_pins {right/uplink[0]}]\n\
         set_property RT_PREFERRED_PORT {p2 p1 p0} [get_pins {left/uplink[1]}]\n",
    )
    .unwrap();
    let mut fields: Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    fields["constraints"] = json!(["constraints.tcl"]);
    fields["objectives"] = json!(["RT_PREFERRED_PORT"]);
    let entry = stage.join("design.json");
    fs::write(&entry, fields.to_string()).unwrap();

    let ids = [
        "graph.full_mesh_reachability",
        "graph.fabric_only_reachability",
        "graph.no_partitions",
    ];

    fs::write(&entry, fields.to_string()).unwrap();
    let run = |dir: &Path, source_free| {
        run_child(&json!({"dir": dir, "format": "json", "source_free": source_free}))
            .expect_err("the required cross-pair NIC paths are absent")
    };
    let parse = |output: &str| {
        let (json, _) = output.split_once("\nERROR ").unwrap();
        serde_json::from_str::<Value>(&json.replace("<ms>", "0"))
            .unwrap_or_else(|error| panic!("{error}: {output}"))
    };
    let reported = run(&entry, false);
    let observed = parse(&reported);
    let checks = observed["checks"].as_array().unwrap().clone();
    assert!(checks
        .iter()
        .any(|row| row["check_name"] == "E2:NicCoverage"
            && row["message"].as_str().unwrap().contains("left/p2")
            && row["message"].as_str().unwrap().contains("right/p2")));

    let scratch = tempfile::tempdir().unwrap();
    let rejected = scratch.path().join("rejected.graph");
    let error = crate::cmd::cmd_build(
        &entry,
        &rejected,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("[E2:NicCoverage]"));
    assert!(!rejected.exists());

    let archive = scratch.path().join("pairs.graph");
    model_store::physical::build_archive_with(
        &entry,
        &archive,
        Default::default(),
        false,
        model_store::physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .unwrap();
    drop(source);
    assert!(!entry.exists());

    let stored = model_store::read_sealed(&archive.join(MODEL_FILE), &seal_of(&archive)).unwrap();
    // An additional incidence at an already paired NIC breaks the matching proof.
    let mut shared = stored.model.clone();
    let cables = |name| fabric_model::normalized::RowKey {
        table: fabric_model::normalized::Table::Cables,
        term: stored.model.root,
        key: name,
    };
    let endpoint = shared.rows[&cables("cable0".to_owned())]["ends"][1][0].clone();
    shared.rows.get_mut(&cables("cable1".to_owned())).unwrap()["ends"][1][0] = endpoint;
    assert!(
        fabric_engine::build::design_rows::disconnected_direct_nics(&shared)
            .unwrap()
            .is_none()
    );

    let expanded = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let (_graph_dir, graph) = crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap();
    let (reference, _) = fabric_verify::design_validation::with_design_validation(
        fabric_verify::design_validation::DesignCheckInputs {
            fabric: &expanded,
            producer: &Default::default(),
        },
        graph,
        Default::default(),
        |mut report| {
            let total = report.summary().total as usize;
            Ok(report
                .page(None, total)?
                .items
                .into_iter()
                .map(|row| serde_json::to_value(row.check))
                .collect::<Result<Vec<_>, _>>()?)
        },
    )
    .unwrap();
    let find = |id| {
        reference
            .iter()
            .find(|row| row["check_name"] == id)
            .unwrap()
    };
    assert_eq!(find(ids[0])["details"]["unreachable_count"], 4);
    assert_eq!(find(ids[0])["details"]["cut"]["components"], 2);
    assert_eq!(
        find(ids[2])["details"]["component_sizes"],
        json!([2, 2, 1, 1])
    );
    assert_eq!(
        find(ids[2])["details"]["cut"]["listed"][3]["members"],
        json!(["right/p2"])
    );
    assert_eq!(observed["checks"], json!(reference));

    let files = [MODEL_FILE, SEAL_FILE].map(|name| fs::read(archive.join(name)).unwrap());
    let (detached, stages) = run_child_timed(
        &json!({"dir":archive, "format":"json", "source_free":true}),
        true,
    );
    assert_eq!(
        parse(&detached.unwrap_err())["checks"],
        json!(reference),
        "{stages}"
    );
    assert_eq!(
        files,
        [MODEL_FILE, SEAL_FILE].map(|name| fs::read(archive.join(name)).unwrap())
    );

    for (id, changed) in [
        (ids[0], "unreachable_count"),
        (ids[1], "sample_unreachable"),
        (ids[2], "component_sizes"),
        ("E2:NicCoverage", "coverage"),
    ] {
        let damaged = tempfile::tempdir().unwrap();
        let forged = resealed_checks_with(damaged.path(), &archive, |checks| {
            let row = checks
                .iter_mut()
                .find(|row| row["check_name"] == id)
                .unwrap();
            if changed == "coverage" {
                row["message"] = json!("one unattached NIC");
            } else {
                row["details"][changed] = json!(0);
            }
        });
        let result = run(&forged, true);
        assert!(
            result.contains(&format!("the stored report row {id} differs")),
            "{result}"
        );
    }
}

#[path = "../../fabric-engine/tests/support/rail_boards.rs"]
mod rail_boards_fixture;

#[test]
fn detached_power_rails_rederive_the_entire_independent_report() {
    let project = rail_boards_fixture::rail_boards();
    let source = project.path().join("design.v");
    let read = |path: &Path, filter| {
        run_child(&json!({
            "dir": path, "format": "json", "source_free": true, "checks": filter
        }))
    };
    let parse = |text: String| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();

    let saved = tempfile::tempdir().unwrap();
    let archive = saved.path().join("rail.graph");
    crate::cmd::cmd_build(
        &source,
        &archive,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    let seal = seal_of(&archive);
    assert!(seal.graph.is_none());
    project.close().unwrap();
    assert!(!source.exists());

    let expected = oracle_report(&archive, None, false);
    let expected_rows = expected["checks"].as_array().unwrap();
    assert_eq!(expected_rows.len(), 9);
    assert_eq!(
        expected_rows[2]["details"]["components_without_endpoints_or_switches"],
        2
    );
    assert_eq!(expected_rows[5]["check_name"], "P1:DownstreamPowerBudget");
    assert!(expected_rows[5]["message"]
        .as_str()
        .unwrap()
        .contains("2 power terminal(s)"));

    for input in [&archive, &archive.join(MODEL_FILE)] {
        let actual = parse(read(input, None).unwrap());
        assert_eq!(actual["checks"], expected["checks"]);
        assert_eq!(actual["authority"]["evidence_level"], "diagnostic_only");
    }
    assert_eq!(seal_of(&archive), seal);

    // The binding still records the conductor when its normalized row is omitted.
    let mut held = model_store::read_sealed(&archive.join(MODEL_FILE), &seal).unwrap();
    let held_absent = fabric_engine::build::power_budget::saved_power_conductors_absent;
    assert!(!held_absent(&held).unwrap());
    held.model.rows.retain(|key, row| {
        key.table != fabric_model::normalized::Table::PowerParts || row["conductor"] != true
    });
    assert!(!held_absent(&held).unwrap());

    for check in ["P1:DownstreamPowerBudget", "graph.no_partitions"] {
        let forge = tempfile::tempdir().unwrap();
        let altered = resealed_checks_with(forge.path(), &archive, |checks| {
            let row = checks
                .iter_mut()
                .find(|row| row["check_name"] == check)
                .unwrap();
            if check == "graph.no_partitions" {
                row["details"]["components_without_endpoints_or_switches"] = json!(1);
            } else {
                row["message"] = json!(row["message"]
                    .as_str()
                    .unwrap()
                    .replace("2 power terminal(s)", "1 power terminal(s)"));
            }
        });
        let error = read(&altered, Some("graph.uniform_degree")).unwrap_err();
        assert!(error.contains(check), "{error}");
    }

    let physical_owner = tempfile::tempdir().unwrap();
    let physical_missing_rating = resealed_physical_with(physical_owner.path(), &archive, |tx| {
        assert_eq!(
            tx.execute(
                "update physical_fact set value=json_remove(value,'$.current_rating_ma')
             where collection='power_parts' and json_extract(value,'$.conductor')=1
               and json_type(value,'$.current_rating_ma') is not null",
                [],
            )
            .unwrap(),
            1
        );
    });
    let physical_partial = parse(read(&physical_missing_rating, None).unwrap());
    let partial_checks = physical_partial["checks"].as_array().unwrap();
    let (prefix, last) = partial_checks.split_at(partial_checks.len() - 1);
    assert_eq!(prefix, expected_rows.as_slice());
    let warning = &last[0];
    assert_eq!(warning["check_name"], "validate.rederivation");
    let coverage = warning["message"]
        .as_str()
        .unwrap()
        .strip_suffix(&seal_of(&physical_missing_rating).model_id)
        .unwrap();
    assert!(!coverage.contains("P1:DownstreamPowerBudget"));
    assert_eq!(
        physical_partial["authority"]["evidence_level"],
        "diagnostic_only"
    );
}
#[test]
fn nested_power_boards_rederive_the_independent_report_after_source_retirement() {
    let project = rail_boards_fixture::rail_boards();
    let source = project.path().join("design.v");
    let hdl = std::fs::read_to_string(&source).unwrap();
    let original = "module design;\n    board b1();\n    board b2();\nendmodule";
    assert!(hdl.contains(original));
    std::fs::write(
        &source,
        hdl.replace(
            original,
            "module island; board unit(); endmodule
         module row; genvar i; for(i=0; i<4; i=i+1) begin: boards island unit(); end endmodule
         module design; genvar i; for(i=0; i<4; i=i+1) begin: rows row unit(); end endmodule",
        ),
    )
    .unwrap();
    let read = |path: &Path| {
        let report =
            run_child(&json!({"dir": path, "format": "json", "source_free": true})).unwrap();
        serde_json::from_str::<Value>(&report.replace("<ms>", "0")).unwrap()
    };

    let saved = tempfile::tempdir().unwrap();
    let archive = saved.path().join("nested.graph");
    crate::cmd::cmd_build(
        &source,
        &archive,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    let seal = seal_of(&archive);
    assert!(seal.graph.is_none());
    project.close().unwrap();
    let expected = oracle_report(&archive, None, false);
    assert_eq!(expected["checks"].as_array().unwrap().len(), 9);
    assert_eq!(
        expected["checks"][2]["details"]["components_without_endpoints_or_switches"],
        16
    );
    for path in [&archive, &archive.join(MODEL_FILE)] {
        let actual = read(path);
        assert_eq!(actual["checks"], expected["checks"]);
        assert_eq!(actual["authority"]["evidence_level"], "diagnostic_only");
    }
    assert_eq!(seal_of(&archive), seal);
    let forge = tempfile::tempdir().unwrap();
    let altered = resealed_checks_with(forge.path(), &archive, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == "P1:DownstreamPowerBudget")
            .unwrap();
        row["message"] = json!("forged downstream count");
    });
    let error = run_child(&json!({"dir": altered, "format": "json", "source_free": true, "checks": "graph.no_partitions"})).unwrap_err();
    assert!(error.contains("P1:DownstreamPowerBudget"), "{error}");
}

#[path = "../../fabric-engine/tests/support/mixed_panel_domain.rs"]
mod mixed_panel_domain;

#[test]
fn sealed_mixed_panel_domains_reject_a_switch_as_the_lone_nic() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let inputs = mixed_panel_domain::stage_placed_panel_latency(&repo);
    // Check the reachability report independently of the figure-limit mode.
    let constraints = inputs.path().join("constraints.tcl");
    let source = std::fs::read_to_string(&constraints).unwrap();
    let unconstrained = source
        .lines()
        .filter(|line| !line.contains("RT_MAX_LATENCY_PS"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(constraints, unconstrained).unwrap();
    let row = staged_validation_rejects_a_resealed_change(
        inputs,
        "graph.fabric_only_reachability",
        true,
        "message",
        |row| {
            let message = row["message"].as_str().unwrap();
            assert!(message.contains("alpha/SRC/node/nic0, zeta/SRC/node/nic0"));
            row["message"] = json!(message.replace("alpha/SRC/node/nic0", "alpha/DST/leaf/p0"));
        },
    );
    assert_eq!(
        row["message"],
        "no declared domain has two NICs, so no NIC has a peer to reach; 2 NICs alone in its domain, not assessed (alpha/SRC/node/nic0, zeta/SRC/node/nic0)"
    );
}

#[test]
fn sealed_repeated_mixed_panel_domains_hold_all_cable_cut_rows() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let inputs = mixed_panel_domain::stage_panel_with_peer(&repo, true);
    let row = staged_validation_rejects_a_resealed_change(
        inputs,
        "graph.no_bridges",
        true,
        "details",
        |row| {
            assert_eq!(row["details"]["endpoint_attachment_cable_bridges"], 6);
            row["details"]["endpoint_attachment_cable_bridges"] = json!(7);
        },
    );
    assert_eq!(
        row["details"]["fabric_cable_bridges_losing_required_pairs"],
        0
    );
}

#[path = "../../fabric-engine/tests/support/switch_domain_members.rs"]
mod switch_domain_fixture;

#[test]
fn a_partly_cabled_switch_pin_keeps_the_ordered_degree_witnesses_after_source_retirement() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for hole in [7, 0] {
        let inputs = switch_domain_fixture::switch_domain_members(&repo, 2, true);
        if hole == 0 {
            let text = |path: &Path| std::fs::read_to_string(path).unwrap();
            let source = inputs.path().join("design.v");
            std::fs::write(&source, text(&source).replace("l != 7", "l != 0")).unwrap();
            let rules = inputs.path().join("constraints.tcl");
            std::fs::write(
                &rules,
                text(&rules)
                    .replace("$l != 7", "$l != 0")
                    .replace("[0-1]", "[1-2]"),
            )
            .unwrap();
        }
        let row = staged_validation_rejects_a_resealed_change(
            inputs,
            "graph.uniform_degree",
            true,
            "details",
            |row| {
                let bin = &mut row["details"]["non_uniform_tiers"][0]["degree_distribution"][1];
                assert_eq!(bin["count"], 15);
                bin["ports"][0] = json!("a switch terminal absent from this bin");
            },
        );
        let tier = &row["details"]["non_uniform_tiers"][0];
        assert_eq!(tier["vertex_count"], 143);
        let bins = &tier["degree_distribution"];
        assert_eq!(
            (&bins[0]["degree"], &bins[0]["count"]),
            (&json!(3), &json!(128))
        );
        assert_eq!(bins[1]["degree"], 17);
        let first = if hole == 0 {
            "plane/leaves[0]/leaf/d1"
        } else {
            "plane/leaves[0]/leaf/d0"
        };
        assert_eq!(bins[1]["ports"][0], first);
    }
}

fn stage_c04_sources() -> (tempfile::TempDir, PathBuf, Value) {
    use std::fs;

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = repo.join("tests/fixtures/verilog/progression/C04");
    let input = tempfile::tempdir().unwrap();
    copy_dir(&fixture, input.path());
    fs::copy(
        repo.join("libraries/topologies/full_bipartite.v"),
        input.path().join("full_bipartite.v"),
    )
    .unwrap();
    let source = input.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&source).unwrap()).unwrap();
    manifest["sources"][0] = json!("full_bipartite.v");
    fs::write(&source, manifest.to_string()).unwrap();
    (input, source, manifest)
}

#[test]
fn saved_packet_cut_uses_authored_domain_key_order_for_vocabulary() {
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_partitions, word_no_partitions},
    };
    use std::fs;

    let (input, source, manifest) = stage_c04_sources();
    let rules = input.path().join("constraints.tcl");

    let authored = fs::read_to_string(&rules).unwrap();
    let original_mixed = authored
        .lines()
        .find(|line| line.ends_with("[get_domains plane0]"))
        .unwrap();
    let pure = original_mixed
        .strip_prefix("set_property RT_REACHABILITY_TERMINALS ")
        .unwrap()
        .strip_suffix(" [get_domains plane0]")
        .unwrap();
    let mixed = format!(
        "set_property RT_REACHABILITY_TERMINALS [concat {pure} [get_pins {{DC/HALL/LEAF_ROW0/PLANE0/LEAF_RACK/sw/p[0]}}]] [get_domains plane0]"
    );
    let local_members = (0..2)
        .flat_map(|rack| (0..4).map(move |node| (rack, node)))
        .map(|(rack, node)| format!("[get_pins {{COMPUTE_RACK{rack}/node{node}/p[1]}}]"))
        .collect::<Vec<_>>()
        .join(" ");
    let scoped = format!(
        "current_block compute_row {{\ncreate_network_domain plane1\nset_property RT_REACHABILITY_TERMINALS [concat {local_members}] [get_domains plane1]\n}}\n"
    );
    let authored = authored
        .replace(original_mixed, &mixed)
        .lines()
        .filter(|line| {
            *line != "create_network_domain plane1" && !line.ends_with("[get_domains plane1]")
        })
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    fs::write(&rules, authored + &scoped).unwrap();

    let mode = fabric_model::optical::ConstraintMode::default();
    fs::write(&source, manifest.to_string()).unwrap();
    let output = tempfile::tempdir().unwrap();
    let archive = output.path().join("stock.graph");
    crate::cmd::cmd_build(
        &source,
        &archive,
        false,
        AuthorityPolicy::DiagnosticReview,
        mode,
    )
    .unwrap();
    let stored = model_store::read_sealed(&archive.join(MODEL_FILE), &seal_of(&archive)).unwrap();
    let flat = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let first = flat
        .required_reachability_domains
        .first_key_value()
        .unwrap();
    assert_ne!(first.0, "domain:plane0");
    assert_eq!(first.1.len(), 8);
    assert_eq!(flat.required_reachability_domains["domain:plane0"].len(), 9);
    let (_graph_dir, graph) = crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap();
    let expected = serde_json::to_value(word_no_partitions(&summarize_no_partitions(
        &graph,
        &DomainDescriptors::from_fabric(&flat),
    )))
    .unwrap();
    assert!(expected["message"]
        .as_str()
        .unwrap()
        .contains("component 1: switches DC/HALL/LEAF_ROW0/PLANE0/LEAF_RACK/sw"));
    assert_eq!(expected["details"]["cut"]["listed"][0]["member_count"], 9);

    let retained = [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
        .map(|file| fs::read(archive.join(file)).unwrap());
    let cut = |printed: &str| {
        let report: Value = serde_json::from_str(&printed.replace("<ms>", "0")).unwrap();
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == "graph.no_partitions")
            .unwrap()
            .clone()
    };
    let replay = run_child(&json!({"dir": archive, "sources": source, "format": "json"})).unwrap();
    assert_eq!(cut(&replay), expected);
    input.close().unwrap();
    assert!(!source.exists());

    for path in [archive.clone(), archive.join(MODEL_FILE)] {
        let report = run_child(&json!({
            "dir": path, "format": "json", "source_free": true
        }))
        .unwrap();
        assert_eq!(cut(&report), expected);
    }
    assert_eq!(
        [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
            .map(|file| fs::read(archive.join(file)).unwrap()),
        retained
    );

    let wrong_vocabulary = resealed_checks_with(output.path(), &archive, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.no_partitions")
            .unwrap();
        let message = row["message"].as_str().unwrap();
        assert!(message.contains("component 1: switches"));
        row["message"] = json!(message.replacen(
            "component 1: switches",
            "component 1: NIC/Ethernet hubs and switches",
            1,
        ));
    });
    let error = run_child(&json!({
        "dir": wrong_vocabulary, "format": "json", "source_free": true,
        "checks": "graph.no_bridges"
    }))
    .expect_err("a resealed wrong cut word must fail even under an unrelated filter");
    assert!(
        error.contains("graph.no_partitions") && error.contains("message differ"),
        "{error}"
    );
}

#[test]
fn saved_packet_degree_excludes_typed_physical_auxiliary_switches() {
    use fabric_analysis::check_summary::{DegreeCount, DegreeSummary, TierDegrees};
    use fabric_graph::{EdgeRelation, HierarchyKind, NodeType};
    use fabric_model::normalized::Table;
    use fabric_validate::graph::{summarize_uniform_degree, word_uniform_degree};
    use std::{collections::BTreeMap, fs};

    let (inputs, source, manifest) = stage_c04_sources();
    let mode = Default::default();
    fs::write(&source, manifest.to_string()).unwrap();
    let output = tempfile::tempdir().unwrap();
    let archive = output.path().join("stock.graph");
    crate::cmd::cmd_build(
        &source,
        &archive,
        false,
        AuthorityPolicy::DiagnosticReview,
        mode,
    )
    .unwrap();
    let seal = seal_of(&archive);
    let db = archive.join(MODEL_FILE);
    let retained = [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
        .map(|file| fs::read(archive.join(file)).unwrap());
    let (_reference, graph) = query_graph(&archive);
    let names: BTreeMap<_, _> = graph
        .switch_tiers()
        .unwrap()
        .into_iter()
        .map(|tier| (tier.ordinal, tier.name))
        .collect();
    let mut bins = BTreeMap::new();
    for vertex in graph.vertices().filter(|v| {
        matches!(
            v.node_type(),
            NodeType::LeafPort | NodeType::SpinePort | NodeType::CorePort | NodeType::GenericPort
        )
    }) {
        let parent = vertex.parent_device().unwrap();
        if parent.kind() == HierarchyKind::Switch
            && graph.edges_of(vertex.id()).any(|(id, _)| {
                graph
                    .edge_by_id(id)
                    .is_some_and(|edge| edge.relation() == EdgeRelation::PhysicalCable)
            })
        {
            let tier = names[&parent.switch_tier_ordinal().unwrap()];
            *bins
                .entry((tier, graph.degree(vertex.index())))
                .or_insert(0) += 1;
        }
    }
    assert_eq!(
        bins,
        BTreeMap::from([(("leaf", 3), 64), (("spine", 3), 32)])
    );
    let expected =
        serde_json::to_value(word_uniform_degree(&summarize_uniform_degree(&graph))).unwrap();
    assert_eq!(expected["passed"], true);

    let read = |path: &Path| -> Value {
        let report = run_child(&json!({"dir":path,"format":"json","source_free":true})).unwrap();
        serde_json::from_str(&report.replace("<ms>", "0")).unwrap()
    };
    inputs.close().unwrap();
    assert!(!source.exists());
    for path in [&archive, &db] {
        let report = read(path);
        let checks = report["checks"].as_array().unwrap();
        let degree = checks
            .iter()
            .find(|row| row["check_name"] == "graph.uniform_degree")
            .unwrap();
        assert_eq!(degree, &expected);
        if let Some(coverage) = checks
            .iter()
            .find(|row| row["check_name"] == "validate.rederivation")
        {
            let message = coverage["message"].as_str().unwrap();
            let covered = message
                .strip_prefix("recomputed from the stored terms: ")
                .and_then(|message| message.split_once(';'))
                .map(|(covered, _)| covered)
                .unwrap_or_else(|| panic!("{message}"));
            assert!(
                covered
                    .split(", ")
                    .any(|name| name == "graph.uniform_degree"),
                "{message}"
            );
            eprintln!("{message}");
        }
    }
    assert_eq!(
        [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
            .map(|file| fs::read(archive.join(file)).unwrap()),
        retained
    );

    let load = || model_store::read_sealed(&db, &seal).unwrap();
    let stored = load();
    assert!(!stored
        .model
        .rows
        .keys()
        .any(|key| key.table == Table::TopoLogicalLinks));
    let auxiliary = stored
        .model
        .rows
        .keys()
        .find(|key| key.table == Table::AuxiliarySwitchKinds)
        .unwrap()
        .clone();
    let switch = stored
        .model
        .rows
        .iter()
        .find(|(key, row)| key.table == Table::Switches && row["tier"] == "nvlink")
        .unwrap()
        .0
        .clone();
    let hierarchy = stored
        .model
        .rows
        .iter()
        .find(|(key, row)| key.table == Table::GraphHierarchy && row["kind"] == "nv_switch")
        .unwrap()
        .0
        .clone();
    let rederive = crate::term_certificate::rederive_uniform_degree;
    assert_eq!(
        serde_json::to_value(rederive(&stored).unwrap().unwrap()).unwrap(),
        expected
    );

    let mut missing = load();
    missing.model.rows.remove(&auxiliary).unwrap();
    assert!(rederive(&missing).unwrap().is_none());

    let mut misplaced = load();
    let description = misplaced.model.rows.remove(&auxiliary).unwrap();
    let mut wrong = auxiliary.clone();
    wrong.key = misplaced.model.rows[&hierarchy]["parent_path"]
        .as_str()
        .unwrap()
        .into();
    misplaced.model.rows.insert(wrong, description);
    assert!(rederive(&misplaced).unwrap().is_none());

    let mut wrong_role = load();
    wrong_role.model.rows.get_mut(&switch).unwrap()["tier"] = json!("leaf");
    assert!(rederive(&wrong_role).unwrap().is_none());

    let mut omitted = load();
    let row = omitted.model.rows.get_mut(&switch).unwrap();
    row["ports"].as_array_mut().unwrap().pop().unwrap();
    row["num_ports"] = json!(row["ports"].as_array().unwrap().len());
    assert!(rederive(&omitted).unwrap().is_none());

    let forged = resealed_checks_with(output.path(), &archive, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == "graph.uniform_degree")
            .unwrap();
        let false_degree = DegreeSummary::Tiers {
            non_uniform: vec![TierDegrees {
                tier: "leaf".into(),
                ordinal: 0,
                cabled_ports: 64,
                distribution: vec![
                    DegreeCount {
                        degree: 2,
                        count: 1,
                        sample_ports: vec!["DC/HALL/LEAF_ROW0/PLANE0/LEAF_RACK/sw/p0".into()],
                    },
                    DegreeCount {
                        degree: 3,
                        count: 63,
                        sample_ports: vec!["DC/HALL/LEAF_ROW0/PLANE0/LEAF_RACK/sw/p1".into()],
                    },
                ],
            }],
        };
        *row = serde_json::to_value(word_uniform_degree(&false_degree)).unwrap();
    });
    let error = run_child(
        &json!({"dir":forged,"format":"json","source_free":true,"checks":"graph.no_partitions"}),
    )
    .expect_err("the verified physical degree contradicts the forged count");
    assert!(error.contains("graph.uniform_degree"), "{error}");
}

fn repeated_harness_length_fixture(
    copies: usize,
    known_length: bool,
    exported: bool,
) -> tempfile::TempDir {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/cable-harness");
    let project = tempfile::tempdir().unwrap();
    copy_dir(&fixture, project.path());
    let entry = project.path().join("design.v");
    let mut unit =
        std::fs::read_to_string(&entry)
            .unwrap()
            .replacen("module design;", "module unit;", 1);
    let cell = if exported {
        unit = unit
            .replace("module unit;", "module unit(inout wire [3:0] face);")
            .replace("wire [3:0] face, host;", "wire [3:0] host;")
            .replace("harness_leaf leaf(.f0(face));", "");
        "wire [3:0] face; unit cell(.face(face)); harness_leaf leaf(.f0(face));"
    } else {
        "unit cell();"
    };
    std::fs::write(
        entry,
        format!(
            "{unit}\nmodule design; genvar i;
             for (i=0; i<{copies}; i=i+1) begin : banks {cell} end
             endmodule\n"
        ),
    )
    .unwrap();
    std::fs::write(
        project.path().join("constraints.tcl"),
        r#"current_block unit {
    create_network_domain clients
    set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^hosts\[[0-3]\]/server/uplink$}] [get_domains clients]
}
"#,
    )
    .unwrap();
    if !known_length {
        let specs = project.path().join("devices.json");
        let mut value: Value = serde_json::from_slice(&std::fs::read(&specs).unwrap()).unwrap();
        let harness = value["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["id"] == "fixture.mpo8_lc4.v1")
            .unwrap();
        harness["facts"]["length"]["value"] = json!({"unknown":"no length supplied by fixture"});
        std::fs::write(specs, value.to_string()).unwrap();
    }
    let manifest = project.path().join("design.json");
    let mut fields: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    fields["constraints"] = json!(["constraints.tcl"]);
    std::fs::write(manifest, fields.to_string()).unwrap();
    project
}

#[test]
fn detached_closed_harnesses_verify_all_six_findings() {
    for copies in [3, 12] {
        compare_repeated_harness_report(copies);
    }
}

fn compare_repeated_harness_report(copies: usize) {
    const CHECK: &str = "verify.CableLengthFeasibility";
    const DEGREE: &str = "graph.uniform_degree";
    let project = repeated_harness_length_fixture(copies, true, false);
    let source = project.path().join("design.v");
    let read = |path: &Path, filter| {
        run_child(&json!({"dir":path,"format":"json","source_free":true,"checks":filter}))
    };
    let parse = |text: String| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();
    let row = |report: &Value, name| {
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == name)
            .cloned()
    };

    let saved = tempfile::tempdir().unwrap();
    let archive = saved.path().join("harness.graph");
    crate::cmd::cmd_build(
        &source,
        &archive,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    let seal = seal_of(&archive);
    assert!(seal.graph.is_none());
    let db = archive.join(MODEL_FILE);
    let held = [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
        .map(|file| std::fs::read(archive.join(file)).unwrap());
    project.close().unwrap();
    assert!(!source.exists());

    let oracle = oracle_report(&archive, None, false);
    assert_eq!(oracle["checks"].as_array().unwrap().len(), 6);
    let exact_degree = row(&oracle, DEGREE).unwrap();
    assert_eq!(exact_degree["passed"], true);
    let expected = row(&oracle, CHECK).unwrap();
    let details = &expected["details"];
    assert_eq!(details["physical_cable_count"], copies);
    assert_eq!(details["assembly_cable_count"], copies);
    assert_eq!(details["unassessed_cable_count"], copies);
    assert_eq!(details["unknown_geometry_cable_count"], copies);
    assert_eq!(details["unknown_stock_cable_count"], 0);
    assert_eq!(details["assessed_cable_count"], 0);
    let sighting = "first cable assembly 'banks[0]/cell/harness' has stock 3 m and minimum reach unknown (terminal a could not be located)";
    assert!(
        expected["message"].as_str().unwrap().contains(sighting),
        "{expected}"
    );

    let stored = model_store::read_sealed(&db, &seal).unwrap();
    assert_eq!(
        serde_json::to_value(
            crate::term_certificate::rederive_uniform_degree(&stored)
                .unwrap()
                .unwrap()
        )
        .unwrap(),
        exact_degree
    );
    assert!(crate::term_certificate::verify_saved_report(&stored).unwrap());
    let mut unranked = stored.clone();
    unranked
        .model
        .root_facts
        .remove(fabric_engine::build::rack_hierarchy::FACT)
        .unwrap();
    assert!(crate::term_certificate::rederive_uniform_degree(&unranked)
        .unwrap()
        .is_none());
    let mut wrong_kind = stored.clone();
    let term = wrong_kind
        .model
        .rows
        .iter()
        .find(|(key, row)| {
            key.table == fabric_model::normalized::Table::Nets && row["kind"] == "switch"
        })
        .map(|(key, _)| key.term)
        .unwrap();
    let binding = &wrong_kind.bindings.terms[&term];
    let spec = wrong_kind.bindings.bindings[binding]["specification_id"]
        .as_str()
        .unwrap();
    wrong_kind.bindings.specifications.get_mut(spec).unwrap()["kind"] = json!("computer");
    let error = crate::term_certificate::rederive_uniform_degree(&wrong_kind).unwrap_err();
    assert!(
        error.to_string().contains("bound specification"),
        "{error:#}"
    );

    for input in [&archive, &db] {
        let actual = parse(read(input, None).unwrap());
        assert_eq!(row(&actual, CHECK).unwrap(), expected);
        assert_eq!(
            actual["checks"], oracle["checks"],
            "detached report: {actual}"
        );
    }
    assert_eq!(
        [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
            .map(|file| std::fs::read(archive.join(file)).unwrap()),
        held
    );

    for wrong_wording in [
        None,
        Some(("banks[0]/cell/harness", "banks[1]/cell/harness")),
        Some(("minimum reach unknown", "minimum reach at least 4 m")),
    ] {
        let forge = tempfile::tempdir().unwrap();
        let altered = resealed_checks_with(forge.path(), &archive, |checks| {
            let row = checks
                .iter_mut()
                .find(|row| row["check_name"] == CHECK)
                .unwrap();
            if let Some((before, after)) = wrong_wording {
                row["message"] = json!(row["message"].as_str().unwrap().replace(before, after));
            } else {
                row["details"]["assembly_cable_count"] = json!(copies - 1);
            }
        });
        for input in [&altered, &altered.join(MODEL_FILE)] {
            let error = read(input, Some("graph.no_bridges")).unwrap_err();
            assert!(error.contains(CHECK), "{error}");
        }
    }
    let forge = tempfile::tempdir().unwrap();
    let altered = resealed_checks_with(forge.path(), &archive, |checks| {
        let row = checks
            .iter_mut()
            .find(|row| row["check_name"] == DEGREE)
            .unwrap();
        *row = serde_json::to_value(fabric_validate::graph::word_uniform_degree(
            &fabric_analysis::check_summary::DegreeSummary::Tiers {
                non_uniform: vec![fabric_analysis::check_summary::TierDegrees {
                    tier: "leaf".into(),
                    ordinal: 0,
                    cabled_ports: copies * 4,
                    distribution: vec![
                        fabric_analysis::check_summary::DegreeCount {
                            degree: 2,
                            count: 1,
                            sample_ports: vec!["banks[0]/cell/leaf/l0".into()],
                        },
                        fabric_analysis::check_summary::DegreeCount {
                            degree: 3,
                            count: copies * 4 - 1,
                            sample_ports: vec!["banks[0]/cell/leaf/l1".into()],
                        },
                    ],
                }],
            },
        ))
        .unwrap();
    });
    for input in [&altered, &altered.join(MODEL_FILE)] {
        let error = read(input, Some("verify.CableLengthFeasibility")).unwrap_err();
        assert!(error.contains(DEGREE), "{error}");
    }
}

#[test]
fn detached_closed_harnesses_keep_required_stock_evidence_and_owner_boundary() {
    use fabric_engine::build::assemblies::prove_saved_cable_assemblies;
    use fabric_model::optical::ConstraintMode;

    let unknown = repeated_harness_length_fixture(3, false, false);
    let manifest = unknown.path().join("design.json");
    let native = try_build_archive_mode(&manifest, ConstraintMode::Strict)
        .err()
        .expect("a manufactured harness requires a stock length");
    assert!(
        format!("{native:#}").contains("missing cable length fact"),
        "{native:#}"
    );

    let open = repeated_harness_length_fixture(3, true, true);
    let entry = open.path().join("design.v");
    let (_term_owner, archive) = term_project(&entry);
    open.close().unwrap();
    let stored = model_store::read_sealed(&archive.join(MODEL_FILE), &seal_of(&archive)).unwrap();
    let flat = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    assert_eq!(flat.cable_assemblies.len(), 3);
    assert_eq!(flat.connections.len(), 12);
    assert!(prove_saved_cable_assemblies(&stored.model)
        .unwrap()
        .is_none());
    assert!(!crate::term_certificate::verify_saved_report(&stored).unwrap());
    assert!(crate::term_certificate::rederive_cable_reach(&stored)
        .unwrap()
        .is_none());
}

#[test]
fn detached_repeated_nic_pairs_rederive_complete_attachment_reports() {
    const BRIDGE: &str = "graph.no_bridges";
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let read = |input: &Path, checks| {
        run_child(&json!({"dir":input,"format":"json","source_free":true,"checks":checks}))
    };
    let parse = |text: String| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();
    for width in [6, 12] {
        let project = tempfile::tempdir().unwrap();
        copy_dir(&fixture, project.path());
        let source = project.path().join("design.v");
        let hdl = std::fs::read_to_string(&source)
            .unwrap()
            .replace("module design;", "module pair;")
            .replace(
                "server left(.uplink(left_end));",
                "endpoint u(.p(left_end));",
            );
        std::fs::write(
            &source,
            format!(
                r#"{hdl}
module endpoint(inout wire p);
  wire q;
  assign q = p;
  server left(.uplink(q));
endmodule
module bank; genvar i;
  generate for (i=0; i<{width}; i=i+1) begin : g pair u(); end endgenerate
endmodule
module design; bank a(); bank b(); endmodule
"#
            ),
        )
        .unwrap();
        std::fs::write(
            project.path().join("constraints.tcl"),
            r#"current_block pair {
  create_network_domain link
  set_property RT_REACHABILITY_TERMINALS [concat [get_pins u/left/uplink] [get_pins right/uplink]] [get_domains link]
}
set_property RT_REQUIRE_MODE eth100 [get_nets -regexp {^(a|b)/g\[(1|2|5)\]/u/u/(p|q)$}]
"#,
        )
        .unwrap();
        let manifest = project.path().join("design.json");
        let mut fields: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        fields["constraints"] = json!(["constraints.tcl"]);
        std::fs::write(&manifest, fields.to_string()).unwrap();
        let saved = tempfile::tempdir().unwrap();
        let archive = saved.path().join("pairs.graph");
        crate::cmd::cmd_build(
            &source,
            &archive,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        let seal = seal_of(&archive);
        assert!(seal.graph.is_none());
        let db = archive.join(MODEL_FILE);
        let retained = [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
            .map(|file| std::fs::read(archive.join(file)).unwrap());
        project.close().unwrap();
        assert!(!source.exists());
        let expected = oracle_report(&archive, None, false);
        let bridge = expected["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == BRIDGE)
            .unwrap();
        assert_eq!(
            bridge["details"]["endpoint_attachment_cable_bridges"],
            width * 2
        );
        assert_eq!(bridge["details"]["fabric_cable_bridges"], 0);
        let mut witness = ["a", "b"]
            .into_iter()
            .flat_map(|bank| (0..width).map(move |slot| format!("{bank}/g[{slot}]/u/cable")))
            .collect::<Vec<_>>();
        witness.sort();
        witness.truncate(10);
        assert_eq!(
            bridge["details"]["sample_attachment_bridges"],
            json!(witness)
        );
        for input in [&archive, &db] {
            let actual = parse(read(input, None).unwrap());
            assert_eq!(actual["checks"], expected["checks"], "{actual}");
            assert_eq!(actual["authority"]["evidence_level"], "diagnostic_only");
        }
        assert_eq!(
            [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
                .map(|file| std::fs::read(archive.join(file)).unwrap()),
            retained
        );

        for forgery in ["count", "first witness"] {
            let forged = tempfile::tempdir().unwrap();
            let altered = resealed_checks_with(forged.path(), &archive, |checks| {
                let bridge = checks
                    .iter_mut()
                    .find(|row| row["check_name"] == BRIDGE)
                    .unwrap();
                if forgery == "count" {
                    bridge["details"]["endpoint_attachment_cable_bridges"] = json!(width * 2 + 1);
                } else {
                    bridge["details"]["sample_attachment_bridges"]
                        .as_array_mut()
                        .unwrap()
                        .swap(0, 1);
                }
            });
            for input in [&altered, &altered.join(MODEL_FILE)] {
                let error = read(input, Some("graph.full_mesh_reachability")).unwrap_err();
                assert!(error.contains(BRIDGE), "{forgery}: {error}");
            }
        }
    }
}

#[test]
fn detached_inferred_direct_copper_verifies_the_complete_flat_report() {
    let read = |input: &Path, checks| {
        run_child(&json!({"dir":input,"format":"json","source_free":true,"checks":checks}))
    };
    let parse = |text: String| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog");
    for count in [1, 2] {
        let project = tempfile::tempdir().unwrap();
        let dir = project.path();
        copy_dir(&fixtures.join("direct"), dir);
        let parts = dir.join("devices.json");
        let mut specs: Value = serde_json::from_slice(&std::fs::read(&parts).unwrap()).unwrap();
        let catalog: Value = serde_json::from_slice(
            &std::fs::read(fixtures.join("authored-copper/devices.json")).unwrap(),
        )
        .unwrap();
        let hdr = catalog["connectors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|connector| connector["id"] == "Hdr1")
            .unwrap();
        specs["connectors"] = json!([hdr]);
        let components = specs["components"].as_array_mut().unwrap();
        for component in &mut *components {
            for terminal in component["terminals"].as_array_mut().unwrap() {
                terminal["connector"] = json!("Hdr1");
            }
            component["modes"][0]["protocol"] = json!("uart");
            component["modes"][0]["rate_bps"]["literal"] = json!(5_000_000);
        }
        components[1]["cable"] = json!({"medium":"copper","positions":{"literal":3}});
        let mut switch = components[0].clone();
        switch["id"] = json!("example.electrical_switch.v1");
        switch["kind"] = json!("switch");
        switch["switch_tier"] = json!("leaf");
        switch["terminals"] = json!((0..count)
            .map(|index| {
                let mut port = components[0]["terminals"][0].clone();
                port["id"] = json!(format!("p{index}"));
                port["logical_index"] = json!(index);
                port
            })
            .collect::<Vec<_>>());
        switch["interfaces"]["uplink"]["binding"]["terminals"] =
            json!((0..count).map(|i| format!("p{i}")).collect::<Vec<_>>());
        components.push(switch);
        std::fs::write(parts, specs.to_string()).unwrap();

        let source = dir.join("design.v");
        std::fs::write(
            &source,
            format!(
                r#"
(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module copper(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.electrical_switch.v1" *)
module fabric_switch(inout wire [{last}:0] uplink); endmodule
module design;
    wire [{last}:0] hosts, ports;
    fabric_switch leaf(.uplink(ports));
    genvar i;
    for (i=0; i<{count}; i=i+1) begin : branch
        server host(.uplink(hosts[i]));
        copper attachment(.a(hosts[i]), .b(ports[i]));
    end
endmodule
"#,
                last = count - 1,
            ),
        )
        .unwrap();
        let saved = tempfile::tempdir().unwrap();
        let archive = saved.path().join("copper.graph");
        crate::cmd::cmd_build(
            &source,
            &archive,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        let seal = seal_of(&archive);
        assert!(seal.graph.is_none());
        let sqlite = archive.join(MODEL_FILE);
        let files = [MODEL_FILE, SEAL_FILE, "trust/authority.json"];
        let archived = files.map(|file| std::fs::read(archive.join(file)).unwrap());
        project.close().unwrap();
        assert!(!source.exists());
        let expected = oracle_report(&archive, None, false);
        let check = |name| {
            expected["checks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["check_name"] == name)
                .unwrap()
        };
        assert_eq!(
            check("graph.no_bridges")["details"]["endpoint_attachment_cable_bridges"],
            count
        );
        assert_eq!(check("graph.no_partitions")["details"]["num_components"], 1);
        assert_eq!(check("graph.full_mesh_reachability")["passed"], true);
        assert_eq!(check("graph.fabric_only_reachability")["passed"], true);
        for input in [&archive, &sqlite] {
            let actual = parse(read(input, None).unwrap());
            assert_eq!(actual["checks"], expected["checks"], "{actual}");
            assert_eq!(actual["authority"]["evidence_level"], "diagnostic_only");
        }
        assert_eq!(
            files.map(|file| std::fs::read(archive.join(file)).unwrap()),
            archived
        );

        let mut missing_catalog = model_store::read_sealed(&sqlite, &seal).unwrap();
        missing_catalog
            .model
            .root_facts
            .remove("authored_connectors")
            .unwrap();
        assert!(!crate::term_certificate::verify_saved_report(&missing_catalog).unwrap());

        for name in [
            "graph.full_mesh_reachability",
            "graph.fabric_only_reachability",
            "graph.no_partitions",
            "graph.no_bridges",
        ] {
            let forge = tempfile::tempdir().unwrap();
            let altered = resealed_checks_with(forge.path(), &archive, |checks| {
                let row = checks
                    .iter_mut()
                    .find(|row| row["check_name"] == name)
                    .unwrap();
                row["message"] = json!(format!(
                    "{} (changed electrical scope)",
                    row["message"].as_str().unwrap()
                ));
            });
            for input in [&altered, &altered.join(MODEL_FILE)] {
                let error = read(input, Some("verify.CableLengthFeasibility")).unwrap_err();
                assert!(error.contains(name), "{error}");
            }
        }
    }
}

#[test]
fn saved_ranked_fixed_pathways_rederive_the_complete_checked_report() {
    let owner = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/ranked-fixed-pathways");
    copy_dir(&fixture, owner.path());
    let source = owner.path().join("design.v");

    let output = tempfile::tempdir().unwrap();
    let archived = output.path().join("ranked.graph");
    crate::cmd::cmd_build(
        &source,
        &archived,
        false,
        AuthorityPolicy::RequireChecked,
        Default::default(),
    )
    .unwrap();
    owner.close().unwrap();
    assert!(!source.exists() && seal_of(&archived).graph.is_none());

    let sqlite = archived.join(MODEL_FILE);
    let unqualified = model_store::read_sealed(&sqlite, &seal_of(&archived)).unwrap();
    assert!(!crate::term_certificate::verify_saved_report(&unqualified).unwrap());
    let validate = |path: &Path, require_checked| {
        run_child(&json!({"dir":path,"format":"json","source_free":true,"require_checked":require_checked})).unwrap()
    };
    let document = |text: &str| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();
    let independent = oracle_report(&archived, None, false);
    assert_eq!(independent["checks"].as_array().unwrap().len(), 6);
    for path in [&archived, &sqlite] {
        let verified = document(&validate(path, true));
        assert_eq!(verified["authority"]["evidence_level"], "checked");
        assert_eq!(verified["authority"]["policy_satisfied"], true);
        assert_eq!(verified["checks"], independent["checks"]);
    }

    for (path, replacement, reason) in [
        (
            "$.fixed_stock_ranks.stock_sequence[0].values[0]",
            0,
            "installed stock ranks",
        ),
        (
            "$.candidates[0].objective_ranks[0][0]",
            2,
            "ranks differ from authored preferences",
        ),
    ] {
        let forged = output.path().join(format!("forged-{replacement}.graph"));
        copy_dir(&archived, &forged);
        let file = forged.join(MODEL_FILE);
        let db = rusqlite::Connection::open(&file).unwrap();
        assert_eq!(
            db.execute(
                "update assessment set result=json_set(result, ?1, ?2) where name='resolution'",
                rusqlite::params![path, replacement],
            )
            .unwrap(),
            1
        );
        drop(db);
        let seal = model_store::physical::seal(&file).unwrap();
        std::fs::write(forged.join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
        for input in [&forged, &file] {
            let error = run_child(
                &json!({"dir":input,"format":"json","source_free":true,"require_checked":true}),
            )
            .unwrap_err();
            assert!(error.contains(reason), "{path}: {error}");
        }
    }
}
fn rebind_optical_link(root: &Path, archive: &Path, terminal: &str) -> PathBuf {
    resealed_physical_with(root, archive, |tx| {
        let collection = fabric_model::normalized::Table::TopoLogicalLinks.name();
        let (term, key, value): (u32, String, String) = tx.query_row(
                    "select term,key,value from physical_fact where collection=? order by term,key limit 1",
                    [collection],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                ).unwrap();
        let mut link: Value = serde_json::from_str(&value).unwrap();
        let (owner, _) = link["from_port"]
            .as_str()
            .unwrap()
            .rsplit_once('/')
            .unwrap();
        // The target is a real terminal on the same device, outside
        // the original typed GPU incidence.
        link["from_port"] = json!(format!("{owner}/{terminal}"));
        assert_eq!(
            tx.execute(
                "update physical_fact set value=? where term=? and collection=? and key=?",
                rusqlite::params![link.to_string(), term, collection, key],
            )
            .unwrap(),
            1
        );
    })
}

#[test]
fn reduced_optical_switch_removal_reports_match_the_independent_graph() {
    use fabric_engine::term_graph::failure_checks::FailureCheck;

    let query = |input: &Path| {
        run_child(&json!({
            "dir": input, "checks": format!("{OPT_IN},{OPT_IN_PER_NIC}"),
            "format": "json", "source_free": true,
        }))
    };
    let mut work = Vec::new();
    // This is a change of authored topology: the smaller build loses
    // a floor, a compute hall and a spine hall, including their NICs.
    for halls in [2, 1] {
        let (inputs, source) = crate::term_view_tests::small_2gw_with_halls(halls);
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&source).unwrap()).unwrap();
        manifest["parameters"]["FLOORS"] = json!(halls);
        manifest["parameters"]["SPINE_HALLS"] = json!(halls);
        std::fs::write(&source, manifest.to_string()).unwrap();
        let storage = tempfile::tempdir().unwrap();
        let saved = storage.path().join("optical.graph");
        crate::cmd::cmd_build(
            &source,
            &saved,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        let seal = seal_of(&saved);
        assert!(seal.graph.is_none());
        inputs.close().unwrap();
        assert!(!source.exists());
        let (_graph_dir, graph) = query_graph(&saved);

        let sqlite = saved.join(MODEL_FILE);
        let before = model_store::flat_expansions_on_this_thread();
        let db = model_store::physical::open_sealed(&sqlite, &seal).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap();
        let census = FailureCheck::prepare(std::sync::Arc::new(stored))
            .unwrap()
            .expect("an exact normalized optical and packet census");
        assert_eq!(census.vertices, graph.num_vertices());
        assert_eq!(census.edges, graph.num_edges());
        let (devices, degrees) = census
            .device_degrees()
            .unwrap()
            .expect("uniform packet contacts");
        use fabric_engine::term_graph::connectivity::KIND_ENDPOINT;
        assert!(
            devices.terms.iter().all(|term| {
                term.weights
                    .iter()
                    .all(|&(_, kind, _, _)| kind != KIND_ENDPOINT)
                    && term.weight_runs.iter().all(|run| run.kind != KIND_ENDPOINT)
            }),
            "device-degree projection expanded domain members"
        );
        let mut expected_degrees = std::collections::BTreeMap::new();
        for vertex in 0..u32::try_from(graph.num_vertices()).unwrap() {
            *expected_degrees
                .entry(graph.degree(vertex) as u64)
                .or_insert(0u128) += 1;
        }
        assert_eq!(degrees.histogram, expected_degrees);
        assert_eq!(census.domain_count(), 32);
        assert_eq!(census.nics, 32 * 72 * halls as usize);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);

        let expected = oracle_child(&saved, Some(&format!("{OPT_IN},{OPT_IN_PER_NIC}")), false);
        let oracle = expected
            .as_ref()
            .expect_err("the exact work is over budget");
        let report: Value = serde_json::from_str(
            &oracle
                .split_once("\nERROR ")
                .unwrap()
                .0
                .replace("<ms>", "0"),
        )
        .unwrap();
        let [device, per_nic] = report["checks"].as_array().unwrap().as_slice() else {
            panic!("two opt-in rows: {oracle}");
        };
        assert_eq!(device["check_name"], OPT_IN);
        assert_eq!(per_nic["check_name"], OPT_IN_PER_NIC);
        assert_eq!(device["details"], per_nic["details"]);
        assert_eq!(device["details"]["switches"], census.switches);
        let estimate = device["details"]["estimated_work"]
            .as_str()
            .unwrap()
            .parse::<u128>()
            .unwrap();
        work.push(estimate);
        if halls == 2 {
            assert_eq!(
                (census.vertices, census.edges, census.switches),
                (40016, 52992, 704)
            );
            assert_eq!(estimate, 297_848_400);
        }
        for input in [&saved, &sqlite] {
            let (got, timing) = run_child_timed(
                &json!({"dir":input, "checks":format!("{OPT_IN},{OPT_IN_PER_NIC}"),
                    "format":"json", "source_free":true}),
                true,
            );
            assert_physical_failure(&saved, got, oracle);
            assert!(!timing.contains("flat_fabric_expand"), "{timing}");
        }

        if halls == 2 {
            let forgery = tempfile::tempdir().unwrap();
            let altered = rebind_optical_link(forgery.path(), &saved, "n0_0");
            assert_ne!(seal_of(&altered).model_id, seal.model_id);
            for input in [&altered, &altered.join(MODEL_FILE)] {
                let error = query(input).expect_err("a logical link cannot borrow the NIC's role");
                assert!(
                    error.contains("saved switch-removal NVLink incidence"),
                    "{error}"
                );
                assert!(
                    !error.contains("exact fabric-only N-1 work estimate"),
                    "{error}"
                );
            }
        }
    }
    assert!(work[0] > work[1]);
}

#[test]
fn detached_switch_checks_keep_direct_nic_cables_and_checked_authority() {
    for (fixture, work) in [("direct", 5), ("ranked-fixed-pathways", 10)] {
        let source = tempfile::tempdir().unwrap();
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog")
            .join(fixture);
        copy_dir(&input, source.path());
        let design = source.path().join("design.json");
        let checks = format!("{OPT_IN_PER_NIC},{OPT_IN}");
        let query = |path: &Path, require_checked: bool| {
            run_child_timed(
                &json!({"dir":path, "checks":checks, "format":"json", "source_free":true,
                    "require_checked":require_checked}),
                true,
            )
        };
        let document =
            |text: &str| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();

        let source_report = run_child(&json!({"dir":design, "checks":checks, "format":"json"}));
        let source_report = document(
            source_report
                .as_ref()
                .unwrap_or_else(|error| panic!("{fixture}: {error}")),
        );

        let archive = tempfile::tempdir().unwrap();
        let saved = archive.path().join("direct.graph");
        crate::cmd::cmd_build(
            &design,
            &saved,
            false,
            AuthorityPolicy::RequireChecked,
            Default::default(),
        )
        .unwrap();
        source.close().unwrap();
        let seal = seal_of(&saved);
        assert!(seal.graph.is_none());
        let db = saved.join(MODEL_FILE);

        let reference = oracle_report(&saved, Some(&checks), false);
        let expected = reference["checks"].as_array().unwrap();
        assert_eq!(expected.len(), 2);
        for check in expected {
            assert_eq!(check["passed"], true);
            assert_eq!(check["details"]["switches_tested"], 0);
            assert_eq!(check["details"]["vacuous"], true);
            assert_eq!(check["details"]["estimated_work"], work);
        }
        assert_eq!(source_report["checks"], json!(expected));

        for input in [&saved, &db] {
            let (actual, timing) = query(input, true);
            let actual = document(
                actual
                    .as_ref()
                    .unwrap_or_else(|error| panic!("{fixture}: {error}")),
            );
            assert_eq!(actual["checks"], json!(expected));
            assert_eq!(actual["authority"]["evidence_level"], "checked");
            assert!(!timing.contains("validate_flat_view"), "{timing}");
        }

        let forged = resealed_physical_with(archive.path(), &saved, |tx| {
            let (term, key, value): (u32, String, String) = tx
                .query_row(
                    "select term,key,value from physical_fact where collection='cables' order by term,key limit 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            let mut cable: Value = serde_json::from_str(&value).unwrap();
            cable["ends"][0][0] = cable["ends"][1][0].clone();
            assert_eq!(
                tx.execute(
                    "update physical_fact set value=?1 where term=?2 and collection='cables' and key=?3",
                    rusqlite::params![cable.to_string(), term, key],
                )
                .unwrap(),
                1
            );
        });
        claim_report_certificate(&saved, &forged);
        let (denied, _) = query(&forged, true);
        assert!(
            denied.is_err(),
            "a resealed direct cable with a misbound endpoint must fail"
        );
    }
}

#[test]
fn detached_switch_removal_replays_mixed_packet_and_optical_topology() {
    let fixtures = [
        ("dragonfly-source", 163_404, 1, 16, [16, 16]),
        ("hardware-nvidia-sn5600", 1695, 1, 2, [0, 1]),
        ("nvl72-one-rack", 1_400_034, 4, 56, [0, 24]),
        ("nvl72-two-racks", 2_275_212, 4, 56, [0, 24]),
        ("gb200-nvl72-pod", 1_832_628, 20, 20, [20, 20]),
        ("gb200-nvl72-aria-800g-pod", 958_692, 20, 20, [20, 20]),
    ];
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checks = format!("{OPT_IN_PER_NIC},{OPT_IN}");
    let read = |path: &Path| {
        run_child(&json!({"dir":path,"format":"json","source_free":true,"checks":checks}))
    };
    let report = |outcome: Ran| {
        let log = outcome.expect_err("the strict per-NIC check must have real switch failures");
        let (document, _) = log.split_once("\nERROR").unwrap_or_else(|| panic!("{log}"));
        serde_json::from_str::<Value>(&document.replace("<ms>", "0"))
            .unwrap_or_else(|error| panic!("{error}: {log}"))
    };
    for (fixture, work, domains, switches, failed) in fixtures {
        let inputs = tempfile::tempdir().unwrap();
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repo.join(shared), inputs.path().join(shared)).unwrap();
        }
        let designs = inputs.path().join("examples/designs");
        let dir = repo.join("examples/designs");
        copy_dir(&dir.join(fixture), &designs.join(fixture));
        if fixture == "nvl72-two-racks" {
            let shared = "nvl72-one-rack";
            copy_dir(&dir.join(shared), &designs.join(shared));
        }
        let source = designs.join(fixture).join("design.json");
        let published = tempfile::tempdir().unwrap();
        let archive = published.path().join("nvl.graph");
        crate::cmd::cmd_build(
            &source,
            &archive,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        assert!(seal_of(&archive).graph.is_none());
        inputs.close().unwrap();
        assert!(!source.exists());
        let expected = report(oracle_child(&archive, Some(&checks), false));
        let findings = expected["checks"].as_array().unwrap();
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0]["check_name"], OPT_IN);
        assert_eq!(findings[1]["check_name"], OPT_IN_PER_NIC);
        for (row, failed) in findings.iter().zip(failed) {
            assert_eq!(row["details"]["estimated_work"], work);
            assert_eq!(row["details"]["required_domains"], domains);
            assert_eq!(row["details"]["switches_tested"], switches);
            assert_eq!(row["passed"], failed == 0);
            assert_eq!(
                row["details"]["failed_switches"].as_u64().unwrap_or(0),
                failed
            );
        }
        for input in [&archive, &archive.join(MODEL_FILE)] {
            assert_eq!(
                report(read(input))["checks"],
                expected["checks"],
                "{fixture}"
            );
        }

        if fixture == "nvl72-one-rack" {
            let forged = rebind_optical_link(published.path(), &archive, "nic0");
            let error = read(&forged).expect_err("a logical link rebound to a real NIC");
            assert!(
                error.contains("NVLink incidence differs from its typed topology"),
                "{error}"
            );
        }
    }
}

#[test]
fn detached_switch_removal_names_the_first_non_nic_in_an_authored_domain() {
    for expected_terminal in [
        "lab/bench/east_station/usb",
        "lab/bench/operator_station/usb0",
    ] {
        let source = design("nanodc-mixed-media");
        let inputs = tempfile::tempdir().unwrap();
        copy_dir(source.parent().unwrap(), inputs.path());
        let source = inputs.path().join("design.json");
        if expected_terminal.ends_with("/usb0") {
            let clauses = inputs.path().join("constraints.tcl");
            let original = std::fs::read_to_string(&clauses).unwrap();
            let east_member = " \\\n    [get_pins {lab/bench/east_station/usb}]";
            let changed = original.replace(east_member, "");
            assert_ne!(original, changed);
            std::fs::write(clauses, changed).unwrap();
        }
        let checks = format!("{OPT_IN_PER_NIC},{OPT_IN}");
        let query = |path: &Path| {
            run_child_timed(
                &json!({"dir":path,"format":"json","source_free":true,"checks":checks}),
                true,
            )
        };

        let (source_result, timing) =
            run_child_timed(&json!({"dir":source,"format":"json","checks":checks}), true);
        let source_error = source_result.expect_err("the same typed scope fails on source input");
        let (source_json, _) = source_error.split_once("\nERROR").unwrap();
        let source_report: Value = serde_json::from_str(&source_json.replace("<ms>", "0")).unwrap();
        assert!(!timing.contains("validate_flat_view"), "{timing}");

        let out = tempfile::tempdir().unwrap();
        let archive = out.path().join("nanodc.graph");
        crate::cmd::cmd_build(
            &source,
            &archive,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        assert!(seal_of(&archive).graph.is_none());
        inputs.close().unwrap();
        assert!(!source.exists());

        let expected = oracle_child(&archive, Some(&checks), false);
        let failed = expected
            .as_ref()
            .expect_err("the authored USB domain is not a NIC obligation");
        let (json_result, _) = failed.split_once("\nERROR").unwrap();
        let report: Value = serde_json::from_str(&json_result.replace("<ms>", "0")).unwrap();
        assert_eq!(report["checks"].as_array().unwrap().len(), 2);
        let id = fabric_graph::VertexId::from_path(expected_terminal);
        for finding in report["checks"].as_array().unwrap() {
            assert_eq!(finding["passed"], false);
            assert_eq!(
                finding["message"],
                format!("required compute NIC {id} must be directly owned by a Compute")
            );
        }
        assert_eq!(source_report["checks"], report["checks"]);
        for input in [&archive, &archive.join(MODEL_FILE)] {
            let (actual, timing) = query(input);
            assert_physical_failure(&archive, actual, failed);
            assert!(!timing.contains("validate_flat_view"), "{timing}");
        }

        let forged = resealed_physical_with(out.path(), &archive, |tx| {
            assert!(
                tx.execute(
                    "delete from physical_fact where (term,collection,key)=(
                        select term,collection,key from physical_fact
                        where collection='domain_decls' order by term,key limit 1)",
                    [],
                )
                .unwrap()
                    == 1
            );
        });
        let (denied, _) = query(&forged);
        assert!(
            denied.is_err(),
            "a resealed domain declaration missing an authored domain must fail"
        );
    }
}

#[test]
fn detached_switch_removal_skips_valid_nics_when_naming_a_mixed_domain_member() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checks = format!("{OPT_IN_PER_NIC},{OPT_IN}");
    let query = |path: &Path| {
        run_child(&json!({"dir":path,"format":"json","source_free":true,"checks":checks}))
    };
    for (destination, expected_terminal) in [
        ("DST", "alpha/DST/leaf/p0"),
        ("Z_DST", "alpha/Z_DST/leaf/p0"),
    ] {
        let inputs = mixed_panel_domain::stage_placed_panel_latency(&repo);
        let source = inputs.path().join("design.v");
        let design = std::fs::read_to_string(&source).unwrap();
        std::fs::write(&source, design.replace("DST", destination)).unwrap();
        let constraints = inputs.path().join("constraints.tcl");
        let script = std::fs::read_to_string(&constraints).unwrap();
        let unconstrained = script
            .lines()
            .filter(|line| !line.contains("RT_MAX_LATENCY_PS"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(constraints, unconstrained.replace("DST", destination)).unwrap();
        let (_archive_owner, archive) = term_project(&source);
        assert!(seal_of(&archive).graph.is_none());
        inputs.close().unwrap();
        assert!(!source.exists());
        let expected = oracle_child(&archive, Some(&checks), false);
        let failure = expected
            .as_ref()
            .expect_err("a real switch terminal is not a compute NIC");
        let terminal = fabric_graph::VertexId::from_path(expected_terminal);
        assert_eq!(
            failure
                .matches(&format!(
                    "required compute NIC {terminal} must be directly owned by a Compute"
                ))
                .count(),
            2,
            "{failure}"
        );
        assert!(failure.contains("\"passed\": false"));
        for input in [&archive, &archive.join(MODEL_FILE)] {
            assert_same(&query(input), &expected, expected_terminal);
        }
    }
}

#[test]
fn positioned_direct_cable_rederives_the_complete_checked_saved_report() {
    use fabric_model::optical::ConstraintMode;

    let owner = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/ranked-fixed-pathways");
    copy_dir(&fixture, owner.path());
    let hdl = owner.path().join("design.v");
    let text = std::fs::read_to_string(&hdl).unwrap();
    let lines = text
        .lines()
        .filter(|line| !line.contains("server left1") && !line.contains("fiber1 cable1"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(hdl, lines).unwrap();

    let tcl = owner.path().join("constraints.tcl");
    let text = std::fs::read_to_string(&tcl).unwrap();
    let lines = text
        .lines()
        .filter(|line| {
            line.contains("RT_CONNECTOR_POSITION_MM")
                && (line.contains("/left0/") || line.contains("/right0/"))
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(lines.lines().count(), 2);
    std::fs::write(tcl, lines + "\n").unwrap();

    let source = owner.path().join("design.json");
    let mut options: Value = serde_json::from_slice(&std::fs::read(&source).unwrap()).unwrap();
    options["objectives"] = json!([]);
    std::fs::write(&source, options.to_string()).unwrap();
    let read = |input: &Path, checked| {
        run_child(&json!({
            "dir": input,
            "format": "json",
            "source_free": true,
            "require_checked": checked,
        }))
    };
    let document =
        |text: String| serde_json::from_str::<Value>(&text.replace("<ms>", "0")).unwrap();

    let saved = tempfile::tempdir().unwrap();
    let archive = saved.path().join("positioned.graph");
    crate::cmd::cmd_build(
        &source,
        &archive,
        false,
        AuthorityPolicy::RequireChecked,
        ConstraintMode::Warn,
    )
    .unwrap();
    let sqlite = archive.join(MODEL_FILE);
    let seal = seal_of(&archive);
    assert!(seal.graph.is_none());
    let files = [MODEL_FILE, SEAL_FILE, "trust/authority.json"];
    let before = files.map(|name| std::fs::read(archive.join(name)).unwrap());
    owner.close().unwrap();

    let expected = oracle_report(&archive, None, false);
    assert_eq!(expected["checks"].as_array().unwrap().len(), 6);
    for name in [
        "graph.full_mesh_reachability",
        "graph.fabric_only_reachability",
        "graph.no_partitions",
        "graph.no_bridges",
    ] {
        assert!(expected["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["check_name"] == name));
    }

    for input in [&archive, &sqlite] {
        let checked = document(read(input, true).unwrap());
        assert_eq!(checked["authority"]["evidence_level"], "checked");
        assert_eq!(checked["checks"], expected["checks"], "{checked}");
    }
    assert_eq!(
        files.map(|name| std::fs::read(archive.join(name)).unwrap()),
        before,
    );

    for (change, words) in [
        ("coordinate", "persisted connector position differs"),
        (
            "duplicate",
            "saved connector positions do not cover the exact physical connectors",
        ),
        ("pin", "ranked fixed route pin has no normalized terminal"),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let forged = scratch.path().join("forged.graph");
        copy_dir(&archive, &forged);
        let file = forged.join(MODEL_FILE);
        let db = rusqlite::Connection::open(&file).unwrap();
        let raw: String = db
            .query_row(
                "select value from design_fact where name='fixed_routes'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let mut fact: Value = serde_json::from_str(&raw).unwrap();
        match change {
            "coordinate" => fact["positions"][0]["position_m"][0] = json!(2.0),
            "duplicate" => {
                let positions = fact["positions"].as_array_mut().unwrap();
                positions.push(positions[0].clone());
            }
            "pin" => fact["pins"]["pins"]["site/left0/uplink"]["terminal"] = json!("unowned"),
            _ => unreachable!(),
        }
        assert_eq!(
            db.execute(
                "update design_fact set value=? where name='fixed_routes'",
                [fact.to_string()]
            )
            .unwrap(),
            1
        );
        drop(db);
        let seal = model_store::physical::seal(&file).unwrap();
        std::fs::write(forged.join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
        let stored = model_store::read_sealed(&file, &seal).unwrap();
        let error = model_store::SavedReportModel::from_physical(std::sync::Arc::new(stored))
            .err()
            .expect("resealed positioned report passed independent verification");
        assert!(format!("{error:#}").contains(words), "{change}: {error:#}");
        for input in [&forged, &forged.join(MODEL_FILE)] {
            let error = read(input, true).unwrap_err();
            assert!(error.contains(words), "{change}: {error}");
        }
    }
}
