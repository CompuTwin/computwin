#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 7j: the persisted-model checks on the term track
//! (`fabric_engine::build::model_checks`) and sealed physical archives.
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;
#[path = "support/isolated.rs"]
mod isolated;
#[path = "support/persisted_term.rs"]
mod persisted_term;

use fabric_engine::build::model_checks::{self, Applicability, Inputs, PersistedReport};
use fabric_engine::build::outcome::Outcome;
use fabric_engine::model_store::{self, physical};
use fabric_model::optical::ConstraintMode;
use fabric_model::FabricDef;
use fabric_verilog::constraints::{ConstraintObligation, ConstraintProperty as P, ObjectKind};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A fixture copied to a temporary directory, with its specifications file edited.
fn staged(fixture: &str, specs: &str, edit: impl Fn(&mut Value)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(
        &root().join("tests/fixtures/verilog").join(fixture),
        dir.path(),
    );
    let path = dir.path().join(specs);
    let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    dir
}

fn component<'a>(specs: &'a mut Value, id: &str) -> &'a mut Value {
    specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("no component {id}"))
}

fn build_physical_error(design: &Path) -> String {
    let out = tempfile::tempdir().unwrap();
    let err = physical::build_archive(design, out.path(), ConstraintMode::Strict, false)
        .err()
        .unwrap_or_else(|| panic!("expected build_archive failure for {}", design.display()));
    format!("{err:#}")
}

fn rows(report: &PersistedReport) -> String {
    report
        .rows
        .iter()
        .map(|(n, name, outcome)| format!("{n:>2} {name}: {outcome:?}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn refusal(report: &PersistedReport, row: u8) -> Option<(&str, &'static str)> {
    match report.outcome(row) {
        Outcome::Refused { check, step } => Some((check.as_str(), *step)),
        _ => None,
    }
}

fn sample_obligation(constraints: &fabric_verilog::constraints::Evaluated) -> ConstraintObligation {
    constraints
        .root
        .obligations
        .first()
        .cloned()
        .or_else(|| {
            constraints
                .scoped
                .first()
                .and_then(|s| s.obligation.as_obligation().ok())
        })
        .expect("fixture has at least one obligation")
}

const LANE_TRACE: &str = "tests/fixtures/verilog/lane-trace-direct/design.json";

// ---------------------------------------------------------------------------------------------
// The table

/// A design with nothing special: every row has a decision in canonical order; the rows owned by
/// step 6 are refused with the words of their step until decided, and nothing is skipped.
#[test]
fn every_row_has_a_decision_in_the_order_of_encode() {
    let design = root().join(LANE_TRACE);
    let out = tempfile::tempdir().unwrap();
    physical::build_archive(&design, out.path(), ConstraintMode::Strict, false).unwrap();

    let report = persisted_term::term_report(&design).unwrap();
    let numbers: Vec<u8> = report.rows.iter().map(|r| r.0).collect();
    assert_eq!(numbers, (1..=33).collect::<Vec<u8>>());
    let refused: Vec<u8> = report.refused().iter().map(|r| r.0).collect();
    // The rows owned by step 6 (10 and 18), until the ladder decides them (`Decided`).
    assert_eq!(refused, vec![10, 18], "{}", rows(&report));
    // Check 24 looked at the capacity slices of this design.
    assert!(report.capacity.sliced_ends > 0, "{:?}", report.capacity);
    assert_eq!(report.outcome(24), &Outcome::Passed);
}

// ---------------------------------------------------------------------------------------------
// Non-vacuous persisted-check controls & archive tamper controls

#[test]
fn persisted_checks_controls_reject_tampered_inputs_clauses_and_seal() {
    let design = root().join(LANE_TRACE);

    // Control 1 (row 1): non-relative aggregate bandwidth member source path.
    let err = persisted_term::with_term_parts(
        &design,
        |cx, model, constraints, evidence, project_root| {
            let resolution = Default::default();
            let inputs = Inputs {
                evidence,
                root: project_root,
                resolution: &resolution,
                bandwidth_member_sources: vec!["/abs/constraints.tcl:1:1".into()],
                mode: ConstraintMode::Strict,
                decided: Default::default(),
            };
            model_checks::persisted_checks(cx, model, constraints, &inputs)
                .map_err(|e| format!("{e:#}"))
                .unwrap_err()
        },
    )
    .unwrap();
    assert!(
        err.contains("canonical project-relative metadata: /abs/constraints.tcl"),
        "row 1 member source control: {err}"
    );

    // Control 2 (row 6): clause target kind rejected by property descriptor.
    let err = persisted_term::with_term(&design, |cx, model, constraints, inputs| {
        let mut tampered = constraints.clone();
        let mut bad = sample_obligation(constraints);
        bad.property = P::PositionMm;
        bad.kind = ObjectKind::Domain;
        tampered.root.obligations.push(bad);
        model_checks::persisted_checks(cx, model, &tampered, inputs)
            .map_err(|e| format!("{e:#}"))
            .unwrap_err()
    })
    .unwrap();
    assert!(
        err.contains("persisted RT_POSITION_MM has an invalid target kind Domain"),
        "row 6 target kind control: {err}"
    );

    // Control 3 (row 7): cell-membership bandwidth clause without aggregate member cell capture.
    let err = persisted_term::with_term(&design, |cx, model, constraints, inputs| {
        let mut tampered = constraints.clone();
        let mut bad = sample_obligation(constraints);
        bad.property = P::BandwidthDownlinkCells;
        bad.kind = P::BandwidthDownlinkCells.descriptor().kinds[0];
        tampered.root.obligations.push(bad);
        model_checks::persisted_checks(cx, model, &tampered, inputs)
            .map_err(|e| format!("{e:#}"))
            .unwrap_err()
    })
    .unwrap();
    assert!(
        err.contains("missing aggregate member cell capture"),
        "row 7 cell bandwidth control: {err}"
    );

    // Control 4 (sealed physical archive): tampering model.sqlite breaks SHA-256 seal verification.
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(&design, archive.path(), ConstraintMode::Strict, false).unwrap();
    let sqlite_path = archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x5a;
    fs::write(&sqlite_path, bytes).unwrap();
    let tamper_err = physical::open_archive(archive.path())
        .err()
        .expect("tampered model.sqlite must fail seal verification");
    let tamper_msg = format!("{tamper_err:#}");
    assert!(
        tamper_msg.contains("seal")
            || tamper_msg.contains("sha256")
            || tamper_msg.contains("hash")
            || tamper_msg.contains("integrity mismatch"),
        "unexpected seal tamper message: {tamper_msg}"
    );
}

// ---------------------------------------------------------------------------------------------
// The rows that read the inputs of the build (M-fact): rows 1 and 11

/// A label that is no project-relative metadata fails row 1, and a constraint source that is none
/// fails row 11, with exact canonical error words.
#[test]
fn the_source_labels_and_the_constraint_evidence_fail_with_the_flat_words() {
    let design = root().join(LANE_TRACE);

    let term_error = persisted_term::with_term_parts(
        &design,
        |cx, model, constraints, evidence, project_root| {
            evidence.inputs[0].path = "/abs/design.v".into();
            let resolution = Default::default();
            let inputs = Inputs {
                evidence,
                root: project_root,
                resolution: &resolution,
                bandwidth_member_sources: Vec::new(),
                mode: ConstraintMode::Strict,
                decided: Default::default(),
            };
            model_checks::persisted_checks(cx, model, constraints, &inputs)
                .map_err(|e| format!("{e:#}"))
                .unwrap_err()
        },
    )
    .unwrap();
    assert_eq!(
        term_error,
        "producer input path must be canonical project-relative metadata: /abs/design.v"
    );

    let term_error = persisted_term::with_term_parts(
        &design,
        |cx, model, constraints, evidence, project_root| {
            let digest = evidence.inputs[0].sha256.clone();
            constraints
                .root
                .source_documents
                .insert("/abs/constraints.tcl".into(), digest);
            let resolution = Default::default();
            let inputs = Inputs {
                evidence,
                root: project_root,
                resolution: &resolution,
                bandwidth_member_sources: Vec::new(),
                mode: ConstraintMode::Strict,
                decided: Default::default(),
            };
            model_checks::persisted_checks(cx, model, constraints, &inputs)
                .map_err(|e| format!("{e:#}"))
                .unwrap_err()
        },
    )
    .unwrap();
    assert_eq!(
        term_error,
        "constraint source path must be canonical project-relative metadata: \
         /abs/constraints.tcl"
    );
}

// ---------------------------------------------------------------------------------------------
// The rows of class (d): a predicate, or a refusal by name

/// Each predicate of the table is the no-op condition: a clause of its property makes the row a
/// named refusal (the ladder's words where the ladder has the entry), and without one the row says
/// why it does not apply.
#[test]
fn a_clause_of_each_property_turns_its_row_into_a_named_refusal() {
    let design = root().join(LANE_TRACE);
    // RT-ARCH-1020: bandwidth checks compose (`LADDER_BANDWIDTH` retired), so no row in {5, 7}
    // refuses.
    for property in [P::BandwidthDownlinks] {
        let report = persisted_term::with_term(&design, |cx, model, constraints, inputs| {
            let mut clauses = constraints.clone();
            let mut clause = sample_obligation(constraints);
            clause.property = property;
            clause.kind = property.descriptor().kinds[0];
            clauses.root.obligations.push(clause);
            model_checks::persisted_checks(cx, model, &clauses, inputs).unwrap()
        })
        .unwrap();
        let refused: Vec<u8> = report
            .refused()
            .iter()
            .filter(|(r, _, _)| *r == 5 || *r == 7)
            .map(|r| r.0)
            .collect();
        assert!(
            refused.is_empty(),
            "{property:?}: {refused:?}\n{}",
            rows(&report)
        );
    }

    let ladder = [
        (vec![P::PhysicalPort], vec![12], model_checks::LADDER_PORTS),
        (vec![P::PreferredPort], vec![12], model_checks::LADDER_PORTS),
        (vec![P::AllowedRackU], vec![13], model_checks::LADDER_RACK_U),
        (
            vec![P::PreferredRackU],
            vec![13],
            model_checks::LADDER_RACK_U,
        ),
        (
            vec![P::RequiredRoute],
            vec![14],
            model_checks::LADDER_ROUTES,
        ),
        (
            vec![P::PreferredRoute],
            vec![14],
            model_checks::LADDER_ROUTES,
        ),
        (
            vec![P::AllowedDevices],
            vec![19],
            model_checks::LADDER_DEVICES,
        ),
        (
            vec![P::PreferredDevice],
            vec![19],
            model_checks::LADDER_DEVICES,
        ),
    ];
    for (properties, expected, words) in ladder {
        let report = persisted_term::with_term(&design, |cx, model, constraints, inputs| {
            let mut clauses = constraints.clone();
            let template = sample_obligation(constraints);
            for property in &properties {
                let mut clause = template.clone();
                clause.property = *property;
                clause.kind = if matches!(property, P::AllowedCableStock | P::PreferredCableStock)
                    && property.descriptor().kinds.contains(&ObjectKind::Cell)
                {
                    ObjectKind::Cell
                } else {
                    property.descriptor().kinds[0]
                };
                clauses.root.obligations.push(clause);
            }
            model_checks::persisted_checks(cx, model, &clauses, inputs).unwrap()
        })
        .unwrap();
        let refused: Vec<u8> = report
            .refused()
            .iter()
            .filter(|(_, check, _)| *check == words)
            .map(|r| r.0)
            .collect();
        assert_eq!(refused, expected, "{properties:?}\n{}", rows(&report));
        // Every refusal of the ladder's words names step 6.
        for row in expected {
            assert_eq!(refusal(&report, row).unwrap().1, "step 6", "{properties:?}");
        }
    }
}

/// The rows whose feature a design states in its specifications rather than its clauses.
#[test]
fn a_feature_of_the_specifications_turns_its_row_into_a_named_refusal() {
    // A position map (R-1): checks 2 and 3.
    let design = root().join("tests/fixtures/verilog/binary-cable-shuffle/design.json");
    let report = persisted_term::term_report(&design).unwrap();
    // RT-ARCH-1013: composed per cable type, so no refusal.
    for row in [2, 3] {
        assert_eq!(refusal(&report, row), None, "{}", rows(&report));
    }
}

// ---------------------------------------------------------------------------------------------
// Gap G1: the straight-line reach between placed rack envelopes

/// `panel-racks` with an envelope on both racks (100 mm in each direction, racks 1000 mm apart)
/// and the trunk of `length` mm.
fn envelopes(length: u64) -> impl Fn(&mut Value) {
    move |specs| {
        for id in ["pr.src_rack.v1", "pr.dst_rack.v1"] {
            for dimension in ["width", "depth", "height"] {
                component(specs, id)["facts"][dimension] =
                    json!({"value": {"literal": 100}, "unit": "millimeters"});
            }
        }
        component(specs, "pr.trunk.v1")["facts"]["length"]["value"]["literal"] = json!(length);
    }
}

/// Row 4 of the persisted checks composes straight-line reach per term (RT-ARCH-1021): it passes
/// the long enough cable and fails the short one with exact reach words.
#[test]
fn g1_a_cable_too_short_for_the_straight_line_fails_on_row_4_with_the_flat_words() {
    let long = staged("panel-racks", "devices.json", envelopes(1500));
    let short = staged("panel-racks", "devices.json", envelopes(100));
    let words =
        "authored cable stock 100 mm is shorter than the 717.157286 mm minimum straight-line \
                 distance between connector DC/HALL/trunks[0]/trunk/a inside the rack envelope of \
                 rack DC/HALL/ROW_0/SRC_RACK";
    let report = persisted_term::term_report(&long.path().join("design.json"))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(refusal(&report, 4), None, "{}", rows(&report));
    assert_eq!(report.outcome(4), &Outcome::Passed, "{}", rows(&report));
    let term_error = persisted_term::term_report(&short.path().join("design.json")).unwrap_err();
    assert!(term_error.contains(words), "{term_error}");
    let applicable = persisted_term::with_term(
        &short.path().join("design.json"),
        |cx, _, constraints, _| model_checks::applicability(cx, constraints).unwrap(),
    )
    .unwrap();
    assert!(applicable.rack_envelope && !applicable.fixed_routes);
}

/// RT-ARCH-1021 T2: `physical::build_archive` composes the straight-line reach. A cable too short
/// for the straight line fails with the reach words; a long enough cable does not fail R-2.
#[test]
fn t2_the_term_entry_composes_the_straight_line_reach_with_the_flat_words() {
    let short = staged("panel-racks", "devices.json", envelopes(100));
    let design = short.path().join("design.json");
    wrap_in_top_block(short.path());
    let archive_error = build_physical_error(&design);
    assert!(
        !archive_error.contains("is not yet composed"),
        "R-2 is composed: {archive_error}"
    );
    let words = "authored cable stock 100 mm is shorter than the 717.157286 mm minimum \
                 straight-line distance between connector DC/HALL/trunks[0]/trunk/a inside the \
                 rack envelope of rack DC/HALL/ROW_0/SRC_RACK";
    assert!(archive_error.contains(words), "{archive_error}");

    let long = staged("panel-racks", "devices.json", envelopes(1500));
    wrap_in_top_block(long.path());
    let out = tempfile::tempdir().unwrap();
    if let Err(error) = physical::build_archive(
        &long.path().join("design.json"),
        out.path(),
        ConstraintMode::Strict,
        false,
    ) {
        let msg = format!("{error:#}");
        assert!(!msg.contains("shorter than the"), "{msg}");
    }
}

/// `panel-racks` rebuilt so that the trunk sits inside the source rack and its far end leaves the
/// rack through a port (a `Stub` end of the cable's term): the far part is the computer in the
/// other rack, found only through the placement. Same envelopes and positions as the base fixture.
fn stub_trunk(length: u64) -> tempfile::TempDir {
    let dir = staged("panel-racks", "devices.json", envelopes(length));
    fs::write(
        dir.path().join("design.v"),
        r#"(* blackbox, rt_spec="pr.computer.v1" *) module pr_computer(inout wire [1:0] p); endmodule
(* blackbox, rt_spec="pr.trunk.v1" *) module pr_trunk(inout wire a, b); endmodule
(* rt_spec="pr.src_rack.v1" *) module pr_src_rack(inout wire q);
    wire [1:0] c;
    pr_computer node(.p(c));
    pr_trunk trunk(.a(c[0]), .b(q));
endmodule
(* rt_spec="pr.dst_rack.v1" *) module pr_dst_rack(inout wire q);
    wire d;
    pr_computer node(.p({d, q}));
endmodule
(* rt_spec="pr.row.v1" *) module pr_row;
    wire w;
    pr_src_rack SRC_RACK(.q(w));
    pr_dst_rack DST_RACK(.q(w));
endmodule
(* rt_spec="pr.hall.v1" *) module pr_hall;
    pr_row ROW_0();
endmodule
(* rt_spec="pr.dc.v1" *) module pr_dc;
    pr_hall HALL();
endmodule
module design;
    pr_dc DC();
endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        "set row DC/HALL/ROW_0\nset_property RT_POSITION_MM {0 0 0} [get_cells $row/SRC_RACK]\nset_property RT_POSITION_MM {1000 0 0} [get_cells $row/DST_RACK]\n",
    )
    .unwrap();
    dir
}

/// RT-ARCH-1021 T2, the stub end: a cable inside a rack whose far end leaves the rack is located
/// where its net closes. A short stock fails naming the cable inside the rack; a long enough one
/// passes row 4.
#[test]
fn t2_a_cable_end_that_leaves_its_rack_is_located_where_its_net_closes() {
    let short = stub_trunk(100);
    let words = "authored cable stock 100 mm is shorter than the 717.157286 mm minimum straight-line \
                 distance between connector DC/HALL/ROW_0/SRC_RACK/trunk/a inside the rack envelope \
                 of rack DC/HALL/ROW_0/SRC_RACK";
    wrap_in_top_block(short.path());
    let archive_error = build_physical_error(&short.path().join("design.json"));
    assert!(archive_error.contains(words), "{archive_error}");

    let long = stub_trunk(1500);
    wrap_in_top_block(long.path());
    let report = persisted_term::term_report(&long.path().join("design.json")).unwrap();
    assert_eq!(report.outcome(4), &Outcome::Passed, "{}", rows(&report));
    let out = tempfile::tempdir().unwrap();
    if let Err(error) = physical::build_archive(
        &long.path().join("design.json"),
        out.path(),
        ConstraintMode::Strict,
        false,
    ) {
        assert!(
            !format!("{error:#}").contains("shorter than the"),
            "{error:#}"
        );
    }
}

/// The clauses of `constraints.tcl` inside `current_block design { .. }` (the top block is the
/// design, so no path changes).
fn wrap_in_top_block(dir: &Path) {
    let path = dir.join("constraints.tcl");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("current_block design {{\n{text}\n}}\n")).unwrap();
}

/// RT-ARCH-1021 T16b: a design with no instance is rejected with the empty-inventory fault, never
/// a refusal to compose.
#[test]
fn t16_an_empty_design_is_the_flat_fault_on_the_term_entry() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"), "module design;\nendmodule\n").unwrap();
    fs::write(
        dir.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"include_dirs":[],"library_dirs":[],"defines":{},"specifications":[],"constraints":[],"parameters":{},"parameter_domains":{},"objectives":[]}"#,
    )
    .unwrap();
    let design = dir.path().join("design.json");
    let out = tempfile::tempdir().unwrap();
    let err = physical::build_archive(&design, out.path(), ConstraintMode::Strict, false)
        .err()
        .expect("empty design must fail");
    assert!(
        !fabric_engine::build::uncomposed::is_uncomposed(&err),
        "a fault of the design, not a refusal to compose: {err:#}"
    );
    let fault = format!("{err:#}");
    assert!(
        fault.contains("design has no supported physical inventory"),
        "{fault}"
    );
}

/// The corpus designs whose racks state an envelope beside a position clause: `physical::build_archive`
/// builds them with no refusal of R-2 (RT-ARCH-1021, T2, law 2: each on its minimal copy where the
/// manifest has one).
const R2_DESIGNS: &[&str] = &[
    "examples/designs/a100-brownfield-fixed-racks/design.v",
    "examples/designs/datacenter/design.v",
    "examples/designs/fill-in-cpu-node/design.v",
    "examples/designs/fill-in-gpu-node/design.v",
    "examples/designs/hyperscale-200mw/design.v",
    "examples/designs/hyperscale-200mw-planar/design.v",
    "examples/designs/hyperscale-200mw-structure/design.v",
    "examples/designs/numa/design.v",
    "examples/designs/numa-interleaved/design.v",
    "examples/designs/riscv-datacenter/design.v",
    "examples/designs/site-to-die/design.v",
    "examples/designs/site-to-die-fursoy/design.v",
];

#[test]
fn t2_no_corpus_design_is_refused_by_the_reach_check() {
    let mut refused = Vec::new();
    for design in R2_DESIGNS {
        let path = corpus_checks::minimal::design_path(design);
        let out = tempfile::tempdir().unwrap();
        let term =
            physical::build_archive(&path, out.path(), ConstraintMode::Strict, false).map(|_| ());
        let named = |r: &anyhow::Result<()>| {
            r.as_ref()
                .err()
                .is_some_and(|e| format!("{e:#}").contains("straight-line reach"))
        };
        eprintln!(
            "t2 corpus {design}: {}",
            term.as_ref().map_or_else(
                |e| format!("{e:#}").chars().take(120).collect(),
                |()| "ok".to_owned()
            ),
        );
        if named(&term) {
            refused.push(*design);
        }
    }
    assert!(refused.is_empty(), "refused by R-2: {refused:?}");
}

// ---------------------------------------------------------------------------------------------
// Gap G3: port pools

#[test]
fn g3_fixed_port_assertions_build_as_terms_and_reject_a_different_pin() {
    let dir = staged("direct", "devices.json", |_| {});
    let design = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&design).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(&design, manifest.to_string()).unwrap();
    let clauses = dir.path().join("constraints.tcl");
    let write = |terminal| {
        fs::write(
            &clauses,
            format!(
                "set_property RT_PHYSICAL_PORT {terminal} [get_pins left/uplink]\n\
                 current_block design {{\n\
                    set_property RT_PHYSICAL_PORT nic0 [get_pins {{right/uplink[0]}}]\n\
                 }}\n",
            ),
        )
        .unwrap();
    };

    write("nic0");
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    physical::build_archive(&design, out.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|error| panic!("fixed pin restatements must build as terms: {error:#}"));
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    let (_, db) = physical::open_archive(out.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let view = stored.flat_view().unwrap();
    assert_eq!(view.fabric.connections.len(), 1);
    assert_eq!(view.fabric.connections[0].src_path, "left/nic0");
    assert_eq!(view.fabric.connections[0].dst_path, "right/nic0");

    let report = persisted_term::with_term(&design, |cx, model, constraints, inputs| {
        let mut inputs = Inputs {
            evidence: inputs.evidence,
            root: inputs.root,
            resolution: inputs.resolution,
            bandwidth_member_sources: Vec::new(),
            mode: inputs.mode,
            decided: model_checks::Decided {
                fixed_ports: true,
                ..Default::default()
            },
        };
        inputs.decided.fixed_ports = true;
        model_checks::persisted_checks(cx, model, constraints, &inputs).unwrap()
    })
    .unwrap();
    assert_eq!(report.outcome(12), &Outcome::Passed);

    write("not_nic0");
    let out_bad = tempfile::tempdir().unwrap();
    let term_error =
        physical::build_archive(&design, out_bad.path(), ConstraintMode::Strict, false)
            .err()
            .unwrap();
    let message = "immutable pin map left/uplink binds to nic0, not not_nic0";
    assert!(
        format!("{term_error:#}").contains(message),
        "{term_error:#}"
    );
    assert!(!fabric_engine::build::uncomposed::is_uncomposed(
        &term_error
    ));
}

/// A design with a port pool and no clause: the term track (RT-ARCH-1017) reads the pool through
/// the component's default selection, the first complete matching of its own slots (`nic0..nic7`),
/// and decides rows 12 and 15 with it.
#[test]
fn g3_a_port_pool_builds_on_the_term_track_with_the_flat_selection() {
    let dir = staged("lane-trace-direct", "devices.json", |specs| {
        let terminals: Vec<Value> = (0..8).map(|i| json!(format!("nic{i}"))).collect();
        component(specs, "ltd.computer.v1")["interfaces"]["p"]["binding"] =
            json!({"kind": "pool", "allowed": terminals, "width": 8});
    });
    let design = dir.path().join("design.json");
    let report = persisted_term::term_report(&design).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(refusal(&report, 12), None, "{}", rows(&report));
    assert_eq!(refusal(&report, 15), None, "{}", rows(&report));
    assert_eq!(report.outcome(12), &Outcome::Passed);
    assert_eq!(report.outcome(15), &Outcome::Passed);
    assert!(report.applicability.pools);

    let terms = persisted_term::with_term(&design, |_, model, _, _| {
        fabric_engine::build::expand::expand_rows(model).unwrap()
    })
    .unwrap();
    assert_eq!(terms.connections.len(), 8);
    for (slot, conn) in terms.connections.iter().enumerate() {
        let suffix = format!("/nic{slot}");
        assert!(
            conn.src_path.ends_with(&suffix) || conn.dst_path.ends_with(&suffix),
            "slot {slot}: {} <-> {}",
            conn.src_path,
            conn.dst_path
        );
    }

    let stored =
        persisted_term::with_term_parts(&design, |cx, model, _, evidence, project_root| {
            let project = fabric_verilog::project::Project::load(&design).unwrap();
            let portable =
                fabric_engine::build::term_build::portable_cells(project_root, model.clone())
                    .unwrap();
            let mut s = fabric_engine::model_store::StoredModel::new(portable).unwrap();
            s.sources = fabric_engine::build::term_build::sources(&project, evidence, evidence);
            s.bindings = fabric_engine::build::term_build::term_bindings(cx).unwrap();
            s.graph = fabric_engine::term_graph::derive(&s).unwrap();
            s
        })
        .unwrap();
    let archived = stored.flat_view().unwrap().fabric;
    assert_eq!(
        serde_json::to_value(&terms.connections).unwrap(),
        serde_json::to_value(&archived.connections).unwrap()
    );
}

// ---------------------------------------------------------------------------------------------
// Gap G2: the module trays of a rack

/// The shuffle example with its tray's module count set to `positions`.
fn shuffle_trays(positions: u64) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(
        &root().join("examples/designs/lane-shuffle-800g"),
        dir.path(),
    );
    let spec = root().join("specifications/configured/lane-shuffle-800g.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(spec).unwrap()).unwrap();
    component(&mut specs, "lane-shuffle-800g.tray-1u4.v1")["facts"]["module_positions"]["value"]
        ["literal"] = json!(positions);
    fs::write(
        dir.path().join("specs.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(dir.path().join("design.json")).unwrap()).unwrap();
    manifest["specifications"] = json!(["specs.json"]);
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

/// Two modules cannot sit at one tray position (a module's position is its ordinal among the
/// tray's modules) and a position past the tray's count is refused where the row of the panel is
/// built. Row 22 runs `validate_tray_modules` on the rows of each rack: a tampered row fails with
/// the exact tray validator words.
#[test]
fn g2_the_module_trays_are_checked_per_rack_term_with_the_flat_words() {
    let good = shuffle_trays(4);
    let design = good.path().join("design.json");
    let report = persisted_term::term_report(&design).unwrap();
    assert_eq!(report.outcome(22), &Outcome::Passed, "{}", rows(&report));

    let expanded = persisted_term::with_term(&design, |_, model, _, _| {
        fabric_engine::build::expand::expand_rows(model).unwrap()
    })
    .unwrap();
    assert!(expanded.panels.iter().any(|p| p.tray.is_some()));

    // A position past the tray's count is refused at lowering.
    let bad = shuffle_trays(1);
    let term_error = persisted_term::term_report(&bad.path().join("design.json")).unwrap_err();
    assert!(
        term_error.contains("holds at most 1 modules; panel"),
        "{term_error}"
    );
    assert!(term_error.contains("plane/eor"), "{term_error:?}");
    let archive_error = build_physical_error(&bad.path().join("design.json"));
    assert!(
        archive_error.contains("holds at most 1 modules; panel"),
        "{archive_error}"
    );

    // Two modules at one position: expanded validator and term row 22 produce identical words.
    let mut tampered_fabric = expanded.clone();
    let taken = tampered_fabric
        .panels
        .iter()
        .find_map(|p| p.tray.clone())
        .unwrap();
    let second = tampered_fabric
        .panels
        .iter_mut()
        .filter(|p| p.tray.as_ref().is_some_and(|t| t.tray == taken.tray))
        .nth(1)
        .unwrap();
    second.tray = Some(taken);
    let expected_error = fabric_model::rack_equipment::validate_tray_modules(&tampered_fabric)
        .expect_err("two modules at one position");
    assert!(
        expected_error.contains("is outside the tray, in another rack or taken"),
        "{expected_error}"
    );

    let term_error = persisted_term::with_term(&design, |cx, model, constraints, inputs| {
        let mut trays: std::collections::BTreeMap<(_, String), Vec<_>> = Default::default();
        for (key, value) in &model.rows {
            if key.table == fabric_model::normalized::Table::Panels && !value["tray"].is_null() {
                let tray = value["tray"]["tray"].as_str().unwrap().to_owned();
                trays.entry((key.term, tray)).or_default().push(key.clone());
            }
        }
        let keys = trays
            .into_values()
            .find(|keys| keys.len() >= 2)
            .expect("a tray with two modules");
        let position = model.rows[&keys[0]]["tray"]["position"].clone();
        model.rows.get_mut(&keys[1]).unwrap()["tray"]["position"] = position;
        model_checks::persisted_checks(cx, model, constraints, inputs)
            .map_err(|e| format!("{e:#}"))
            .unwrap_err()
    })
    .unwrap();
    assert_eq!(term_error, expected_error);
}

// ---------------------------------------------------------------------------------------------
// Check 24, per link class

/// The 2GW fixture reduced (RT-ARCH-814 decisions 35 to 38): one hall, one floor, two rows of two
/// racks.
fn reduced_2gw() -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = json!({"HALLS": 1, "FLOORS": 1, "SPINE_HALLS": 1,
        "ROWS_PER_HALL": 2, "RACKS_PER_ROW": 2, "FLOOR_SCOPE": 0, "SPINE_FACES": 128});
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

/// The ends of the expanded connections that are capacity slices, and whether any terminal is the
/// end of two connections (the lemma the overlap decision rests on).
fn slice_ends(fabric: &FabricDef) -> (u128, bool) {
    let capacities: std::collections::BTreeSet<&str> = fabric
        .device_hardware_facts
        .values()
        .flat_map(|facts| &facts.port_capacity_partitions)
        .flat_map(|partition| &partition.slices)
        .map(|slice| slice.terminal.as_str())
        .collect();
    let mut taken = std::collections::BTreeSet::new();
    let (mut ends, mut twice) = (0u128, false);
    for connection in &fabric.connections {
        for endpoint in [&connection.src_path, &connection.dst_path] {
            if capacities.contains(endpoint.as_str()) {
                ends += 1;
                twice |= !taken.insert(endpoint.as_str());
            }
        }
    }
    (ends, twice)
}

/// The class fold looks at exactly the sliced ends of the expanded connections: the same number,
/// and no terminal is the end of two connections.
#[test]
fn check_24_looks_at_the_sliced_ends_of_the_flat_connections_and_passes() {
    let reduced = reduced_2gw();
    for (design, expected_min) in [
        (root().join(LANE_TRACE), 16u128),
        (reduced.path().join("design.json"), 1_000u128),
    ] {
        let (report, expanded) =
            persisted_term::with_term(&design, |cx, model, constraints, inputs| {
                let report = model_checks::persisted_checks(cx, model, constraints, inputs)
                    .unwrap_or_else(|e| panic!("{}: {e:#}", design.display()));
                let expanded = fabric_engine::build::expand::expand_rows(model).unwrap();
                (report, expanded)
            })
            .unwrap();
        let (ends, twice) = slice_ends(&expanded);
        assert!(
            ends >= expected_min,
            "{}: expected >= {expected_min} sliced ends, got {ends}",
            design.display()
        );
        assert!(
            !twice,
            "{}: a slice is the end of two connections",
            design.display()
        );
        assert_eq!(report.outcome(24), &Outcome::Passed, "{}", rows(&report));
        assert_eq!(report.capacity.sliced_ends, ends, "{}", design.display());
        eprintln!(
            "check 24 {}: {} sliced ends over {} classes and {} terminals",
            design.display(),
            ends,
            report.capacity.classes,
            report.capacity.terminals
        );
    }
}

/// The 200MW designs have capacity slices too; the term track decides check 24 on them with no
/// expansion.
#[test]
fn the_acceptance_fixtures_are_refused_by_no_entry_of_this_piece() {
    for design in [
        "examples/designs/hyperscale-200mw/design.json",
        "examples/designs/hyperscale-200mw-structure/design.json",
        "examples/designs/hyperscale-200mw-planar/design.json",
        "examples/designs/hyperscale-200mw-planar-structure/design.json",
        "tests/fixtures/verilog/hyperscale-2gw/design.json",
    ] {
        let (_, _, _, report) = term_over_budget(&root().join(design));
        let report = report.unwrap_or_else(|e| panic!("{design}: {e}"));
        for row in [2, 3, 4, 12, 15, 25] {
            assert!(
                matches!(
                    report.outcome(row),
                    Outcome::Passed | Outcome::NotApplicable(_)
                ),
                "{design}: row {row} was {:?}",
                report.outcome(row)
            );
        }
        assert!(!report.applicability.pools, "{design}");
        assert!(!report.applicability.rack_envelope, "{design}");
    }
}

#[test]
fn check_24_passes_on_the_200mw_with_slices_looked_at() {
    for design in [
        "examples/designs/hyperscale-200mw/design.json",
        "examples/designs/hyperscale-200mw-planar/design.json",
    ] {
        let (_, _, _, report) = term_over_budget(&root().join(design));
        let report = report.unwrap();
        assert_eq!(report.outcome(24), &Outcome::Passed, "{design}");
        assert!(
            report.capacity.sliced_ends > 0,
            "{design}: {:?}",
            report.capacity
        );
        eprintln!("check 24 {design}: {:?}", report.capacity);
    }
}

// ---------------------------------------------------------------------------------------------
// The full 2GW

/// The term build of a project over the budget: (seconds of `term_lower`, seconds of the checks,
/// how far the checks raised the peak resident set in MiB, the report).
fn term_over_budget(
    design: &Path,
) -> (
    f64,
    f64,
    u64,
    Result<fabric_engine::build::model_checks::PersistedReport, String>,
) {
    use fabric_engine::build::{scoped, term_lower, BuildCx};
    use fabric_verilog::project::Project;
    let project = Project::load(design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = persisted_term::blocks_of(&project).unwrap();
    let evaluated = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    let started = std::time::Instant::now();
    let model = term_lower(&cx).unwrap();
    let lowered = started.elapsed().as_secs_f64();
    let mut evidence = blocks.evidence.clone();
    for input in &mut evidence.inputs {
        input.path = fabric_verilog::project::project_relative(&project.root, &input.path)
            .unwrap()
            .into();
    }
    let resolution = Default::default();
    let inputs = Inputs {
        evidence: &evidence,
        root: &project.root,
        resolution: &resolution,
        bandwidth_member_sources: Vec::new(),
        mode: ConstraintMode::Strict,
        decided: Default::default(),
    };
    fabric_engine::build::composed_bounds::decide(&cx, Some(&model), &evaluated, inputs.mode)
        .unwrap();
    let peak = isolated::peak_rss_mib();
    let started = std::time::Instant::now();
    let report =
        fabric_engine::build::model_checks::persisted_checks(&cx, &model, &evaluated, &inputs)
            .map_err(|e| format!("{e:#}"));
    let seconds = started.elapsed().as_secs_f64();
    (
        lowered,
        seconds,
        isolated::peak_rss_mib().saturating_sub(peak),
        report,
    )
}

/// What each of the 33 rows is on the full 2GW, by the class of the design:
/// `P` passed, `N` not applicable, `R` refused.
const CLASSES_2GW: [(u8, char); 33] = [
    (1, 'P'),
    (2, 'N'),
    (3, 'N'),
    (4, 'N'),
    (5, 'P'),
    (6, 'P'),
    (7, 'N'),
    (8, 'N'),
    (9, 'P'),
    (10, 'R'),
    (11, 'P'),
    (12, 'N'),
    (13, 'N'),
    (14, 'N'),
    (15, 'N'),
    (16, 'P'),
    (17, 'N'),
    (18, 'R'),
    (19, 'N'),
    (20, 'P'),
    (21, 'P'),
    (22, 'P'),
    (23, 'P'),
    (24, 'P'),
    (25, 'N'),
    (26, 'P'),
    (27, 'P'),
    (28, 'P'),
    (29, 'P'),
    (30, 'N'),
    (31, 'N'),
    (32, 'P'),
    (33, 'N'),
];

fn full_2gw_body() {
    let (lowered, checked, raised, report) =
        term_over_budget(&root().join("tests/fixtures/verilog/hyperscale-2gw/design.v"));
    let report = report.unwrap();
    assert_eq!(
        report.applicability,
        Applicability {
            bandwidth: true,
            ..Applicability::default()
        }
    );
    eprintln!(
        "full 2GW: term_lower {lowered:.2} s, persisted checks {checked:.2} s (+{raised} MiB \
         peak); check 24 {:?}",
        report.capacity
    );
    for ((row, class), (n, name, outcome)) in CLASSES_2GW.iter().zip(&report.rows) {
        assert_eq!(row, n, "{name}");
        let got = match outcome {
            Outcome::Passed => 'P',
            Outcome::NotApplicable(_) => 'N',
            Outcome::Refused { .. } => 'R',
            Outcome::Violated(_) => 'V',
        };
        assert_eq!(*class, got, "row {n} {name}: {outcome:?}");
    }
    let links: u128 = 32 * (276_480 + 276_480);
    assert_eq!(report.capacity.sliced_ends, 2 * links);
    assert!(checked < 10.0, "the persisted checks took {checked:.1} s");
    assert!(
        raised < 1024,
        "the persisted checks raised the peak by {raised} MiB"
    );
}

/// The applicability flags of the full 2GW, read without any expansion.
#[test]
fn full_2gw_applicability_and_every_row_decided_within_the_budget() {
    let Some(cost) = isolated::run(
        "full_2gw_applicability_and_every_row_decided_within_the_budget",
        full_2gw_body,
    ) else {
        return;
    };
    eprintln!("full 2GW persisted checks, whole body: {cost:?}");
    assert!(cost.seconds < 120.0, "took {:.1} s", cost.seconds);
    assert!(cost.peak_mib < 4096, "peaked at {} MiB", cost.peak_mib);
}

#[test]
fn row_29_bounds_refuses_all_uncomposed_bounds_and_propagates_rejections() {
    use fabric_engine::build::uncomposed;
    use fabric_model::normalized::{RowKey, Table, Term, TermKey};

    let dir = tempfile::tempdir().unwrap();
    let root_dir = dir.path();
    let source = json!({"title": "Row 29 fixture", "reference": "fixture", "revision": "1"});
    let link_if = |terminal: &str, required: bool| {
        json!({
            "direction": "inout",
            "granularity": "link",
            "binding": {"kind": "fixed", "terminals": [terminal]},
            "required": required
        })
    };
    let modes = json!([{
        "id": "eth100",
        "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64},
        "lanes": {"literal": 1}
    }]);
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {
                "id": "r29.node.v1",
                "revision": "1",
                "kind": "computer",
                "source": source,
                "interfaces": {"up": link_if("nic0", true)},
                "terminals": [{"id": "nic0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"}],
                "modes": modes,
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
            },
            {
                "id": "r29.sw.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "leaf",
                "source": source,
                "interfaces": {"a": link_if("p0", false), "b": link_if("p1", false)},
                "terminals": [
                    {"id": "p0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                    {"id": "p1", "logical_index": 1, "modes": ["eth100"], "connector": "LcDuplex"}
                ],
                "modes": modes,
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
            },
            {
                "id": "r29.cable.v1",
                "revision": "1",
                "kind": "cable",
                "source": source,
                "interfaces": {"a": link_if("a", true), "b": link_if("b", true)},
                "terminals": [
                    {"id": "a", "modes": ["eth100"], "connector": "LcDuplex"},
                    {"id": "b", "modes": ["eth100"], "connector": "LcDuplex"}
                ],
                "modes": modes,
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}}
            }
        ]
    });
    fs::write(root_dir.join("specs.json"), specs.to_string()).unwrap();
    fs::write(
        root_dir.join("design.v"),
        r#"
(* blackbox, rt_spec = "r29.node.v1" *) module node(inout wire up); endmodule
(* blackbox, rt_spec = "r29.sw.v1" *) module sw(inout wire a, b); endmodule
(* blackbox, rt_spec = "r29.cable.v1" *) module cable(inout wire a, b); endmodule
module design;
    wire n0, n1, s0, s1;
    node h0(.up(n0));
    node h1(.up(n1));
    sw leaf(.a(s0), .b(s1));
    cable c0(.a(n0), .b(s0));
    cable c1(.a(n1), .b(s1));
endmodule
"#,
    )
    .unwrap();
    fs::write(
        root_dir.join("constraints.tcl"),
        "create_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins h0/up] {*}[get_pins h1/up]] [get_domains fabric]\n\
         set_property RT_MAX_HOP_COUNT 4 [get_domains fabric]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n",
    )
    .unwrap();
    let design = root_dir.join("design.json");
    fs::write(
        &design,
        json!({
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v"],
            "include_dirs": [],
            "library_dirs": [],
            "defines": {},
            "specifications": ["specs.json"],
            "constraints": ["constraints.tcl"],
            "parameters": {},
            "parameter_domains": {},
            "objectives": []
        })
        .to_string(),
    )
    .unwrap();

    // 1. ConstraintRejection (RT_MAX_HOP_COUNT 1 on a 4-hop path) must stay an Err, never Refused.
    fs::write(
        root_dir.join("constraints.tcl"),
        "current_block design {\n\
         create_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins h0/up] {*}[get_pins h1/up]] [get_domains fabric]\n\
         set_property RT_MAX_HOP_COUNT 1 [get_domains fabric]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n\
         }\n",
    )
    .unwrap();
    let err = persisted_term::with_term(&design, |cx, model, constraints, inputs| {
        model_checks::persisted_checks(cx, model, constraints, inputs)
    })
    .unwrap()
    .unwrap_err();
    assert!(
        !uncomposed::is_uncomposed(&err),
        "unexpected Uncomposed: {err:#}"
    );

    // 2. Restore RT_MAX_HOP_COUNT to 4, then exercise Uncomposed from both hop_bound and latency_fold.
    fs::write(
        root_dir.join("constraints.tcl"),
        "create_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins h0/up] {*}[get_pins h1/up]] [get_domains fabric]\n\
         set_property RT_MAX_HOP_COUNT 4 [get_domains fabric]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n",
    )
    .unwrap();

    // (a) hop_bound Uncomposed -> row 29 Outcome::Refused { step: "step 7" }.
    persisted_term::with_term(&design, |cx, model, constraints, inputs| {
        let sw_term = model.root;
        let variant = TermKey(model.terms.keys().map(|k| k.0).max().unwrap() + 1);
        model.terms.insert(
            variant,
            Term {
                label: model.terms[&sw_term].label.clone(),
                variant_of: Some(sw_term),
                reason: None,
            },
        );
        model.variant_contexts.insert(variant, vec![0]);
        if model.contexts.terms.len() <= sw_term.0 as usize {
            model
                .contexts
                .terms
                .resize_with(sw_term.0 as usize + 1, Vec::new);
        }
        let contexts = &mut model.contexts.terms[sw_term.0 as usize];
        if contexts.is_empty() {
            contexts.push(fabric_model::variants::Variant::new(
                sw_term.0,
                vec!["end  p0".to_owned()],
                1,
                vec![],
                vec![],
            ));
        } else {
            contexts[0].fact_texts.push("end  p0".to_owned());
        }
        model.rows.insert(
            RowKey {
                term: variant,
                table: Table::TopoInstances,
                key: "synthetic".to_owned(),
            },
            json!({"owner_path": "", "topology": {"components": [], "links": []}}),
        );
        model.rows.insert(
            RowKey {
                term: model.root,
                table: Table::TopoLogicalLinks,
                key: "synthetic".to_owned(),
            },
            json!({}),
        );
        let direct = fabric_engine::build::composed_bounds::decide(
            cx,
            Some(model),
            constraints,
            inputs.mode,
        )
        .unwrap_err();
        assert!(uncomposed::is_uncomposed(&direct), "{direct:#}");
        assert!(
            format!("{direct:#}").contains("cannot compose this hop bound"),
            "{direct:#}"
        );
        let report = model_checks::persisted_checks(cx, model, constraints, inputs).unwrap();
        assert!(
            matches!(report.outcome(29), Outcome::Refused { step: "step 7", .. }),
            "row 29 was {:?}",
            report.outcome(29)
        );
    })
    .unwrap();

    // (b) latency_fold Uncomposed -> row 29 Outcome::Refused { step: "step 7" }.
    let mut unk_specs: Value =
        serde_json::from_slice(&fs::read(root_dir.join("specs.json")).unwrap()).unwrap();
    component(&mut unk_specs, "r29.cable.v1")["facts"]["length"] =
        json!({"value": {"unknown": "tbd"}, "unit": "millimeters"});
    fs::write(root_dir.join("specs.json"), unk_specs.to_string()).unwrap();
    persisted_term::with_term(&design, |cx, model, constraints, inputs| {
        fabric_engine::build::latency_fold::with_forced_fallback(|| {
            let direct = fabric_engine::build::composed_bounds::decide(
                cx,
                Some(model),
                constraints,
                inputs.mode,
            )
            .unwrap_err();
            assert!(uncomposed::is_uncomposed(&direct), "{direct:#}");
            assert!(
                format!("{direct:#}")
                    .contains("requires a placed path that the normalized model cannot assess"),
                "{direct:#}"
            );
            let report = model_checks::persisted_checks(cx, model, constraints, inputs).unwrap();
            assert!(
                matches!(report.outcome(29), Outcome::Refused { step: "step 7", .. }),
                "row 29 was {:?}",
                report.outcome(29)
            );
        });
    })
    .unwrap();
}
