#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 7h: the trust root's obligations and the model invariants, composed over the
//! term model (`build::root_checks`), against the flat build.
//!
//! * failing parity: an authored fault on a small design gives the flat words from both tracks;
//! * model-row parity: a tamper of the rows of the term model gives the words of the flat
//!   function on the same tamper of the expanded model;
//! * controls: for every row the table classes as holding by construction, the field the flat
//!   check reads is tampered in the expansion of a small design and the flat check fails with its
//!   words, so the row is not vacuous;
//! * the full 2GW, no expansion, bounded; the four 200MW designs at a small size.
#[path = "support/hyperscale_closed_form.rs"]
mod closed_form;
#[path = "support/isolated.rs"]
mod isolated;
#[path = "support/shared_placement_law.rs"]
mod shared_placement_law;

mod root_flat {
    use fabric_engine::build::{
        expand, outcome::Outcome, root_checks, scoped, term_lower, BuildCx,
    };
    use fabric_model::normalized::Model;
    use fabric_model::FabricDef;
    use fabric_verilog::{constraints::ConstraintSet, elaborate::Elaborator, project::Project};
    use std::{collections::BTreeMap, path::Path, time::Duration};

    pub struct ExpandedFixture {
        pub fabric: FabricDef,
        pub constraints: ConstraintSet,
    }

    pub struct FlatVerdict {
        pub root: Result<(), String>,
        pub invariants: Vec<String>,
    }

    pub fn flat_verdict(fabric: &FabricDef) -> FlatVerdict {
        let catalog = fabric.checked_connector_catalog().unwrap();
        let root = fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::StructureBuild,
            &catalog,
            fabric_model::Unverified::new(fabric, fabric_model::Provenance::with_source("t", "t")),
        )
        .map(|_| ())
        .map_err(|e| format!("Build FabricDef root validation failed: {e}"));
        let profiles = fabric.connector_profiles().unwrap();
        FlatVerdict {
            root,
            invariants: fabric_verify::invariants::check_all_fabricdef_invariants(
                fabric, &profiles,
            )
            .iter()
            .map(|v| v.to_string())
            .collect(),
        }
    }

    pub struct Composed {
        pub root: Result<root_checks::RootReport, String>,
        pub invariants: Result<Vec<(&'static str, Outcome)>, String>,
    }

    pub fn composed(cx: &BuildCx<'_>, model: &Model) -> Composed {
        Composed {
            root: root_checks::root_obligations(cx, model).map_err(|e| format!("{e:#}")),
            invariants: root_checks::invariants(cx, model).map_err(|e| format!("{e:#}")),
        }
    }

    pub fn with_both<T>(
        design: &Path,
        f: impl FnOnce(&ExpandedFixture, &BuildCx<'_>, &Model) -> Result<T, String>,
    ) -> Result<T, String> {
        let project = Project::load(design).map_err(|e| format!("load: {e:#}"))?;
        let (registry, _) = fabric_engine::verilog::read_specifications(&project)
            .map_err(|e| format!("specifications: {e:#}"))?;
        let mut elaborator = Elaborator::default();
        elaborator.limits.timeout = Duration::from_secs(900);
        elaborator.limits.max_expansion = 10_000_000;
        elaborator.omit_index_copies = true;
        let blocks = elaborator
            .elaborate_blocks(&project, &BTreeMap::new())
            .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
        let evaluated =
            scoped::evaluate(&project, &blocks).map_err(|e| format!("scoped: {e:#}"))?;
        let cx = BuildCx::for_compilation(&blocks, &registry)
            .map_err(|e| format!("{e:#}"))?
            .with_scoped(&evaluated);
        let model = term_lower(&cx).map_err(|e| format!("term_lower: {e:#}"))?;
        let flat_design = expand::flat_design(&cx).map_err(|e| format!("flat_design: {e:#}"))?;
        let constraints =
            fabric_engine::verilog_constraints::prepare(&project, &flat_design, &BTreeMap::new())
                .map_err(|e| format!("constraints: {e:#}"))?;
        let expanded = expand::expand_full(&model, &cx, &project.root, Some(&constraints))
            .map_err(|e| format!("expand_full: {e:#}"))?;
        let fixture = ExpandedFixture {
            fabric: expanded.fabric,
            constraints,
        };
        f(&fixture, &cx, &model)
    }
}

mod root_law {
    use super::root_flat;
    use fabric_engine::build::{outcome::Outcome, root_checks, BuildCx};
    use fabric_model::normalized::Model;
    use fabric_model::schema::NodeKind;
    use fabric_model::FabricDef;
    use std::collections::BTreeMap;

    #[derive(Debug, Default, Clone, PartialEq, Eq)]
    pub struct RootCounts {
        pub passed: usize,
        pub not_applicable: usize,
        pub refused: usize,
        pub connectors: u128,
        pub located_racks: u128,
        pub top_level_devices: u128,
        pub placed: u128,
        pub conductor: bool,
    }

    pub fn flat_placement_counts(fabric: &FabricDef) -> (u128, u128) {
        let by_path: BTreeMap<&str, &fabric_model::GraphHierarchyNodeDef> = fabric
            .graph_hierarchy
            .iter()
            .map(|node| (node.path.as_str(), node))
            .collect();
        let is_device = |kind: &NodeKind| {
            matches!(
                kind,
                NodeKind::Switch
                    | NodeKind::Compute
                    | NodeKind::PatchPanel
                    | NodeKind::RackEquipment
                    | NodeKind::NvSwitch
            )
        };
        let covered = |path: &str| {
            fabric.device_rack_placements.contains_key(path)
                || fabric.rack_elevation_absences.contains_key(path)
        };
        let (mut top, mut placed) = (0u128, 0u128);
        for node in &fabric.graph_hierarchy {
            if !is_device(&node.kind) {
                continue;
            }
            let mut chain = Vec::new();
            let mut current = node.parent_path.as_deref();
            while let Some(path) = current {
                let Some(parent) = by_path.get(path) else {
                    break;
                };
                chain.push(*parent);
                current = parent.parent_path.as_deref();
            }
            if chain.iter().any(|a| is_device(&a.kind)) {
                continue;
            }
            top += 1;
            if covered(&node.path) || chain.iter().any(|a| covered(&a.path)) {
                placed += 1;
            }
        }
        (top, placed)
    }

    pub fn check(
        label: &str,
        cx: &BuildCx<'_>,
        model: &Model,
        flat: &FabricDef,
    ) -> Result<RootCounts, String> {
        let verdict = root_flat::flat_verdict(flat);
        if let Err(e) = &verdict.root {
            return Err(format!("{label}: the flat root validation fails: {e}"));
        }
        let report = root_checks::root_obligations(cx, model)
            .map_err(|e| format!("root_obligations: {e:#}"))?;
        let invariants = match (
            root_checks::invariants(cx, model),
            verdict.invariants.first(),
        ) {
            (Ok(invariants), None) => invariants,
            (Err(error), Some(flat_first)) => {
                let error = format!("{error:#}");
                let head = |text: &str| {
                    text.split_once(": [")
                        .map_or(text.to_owned(), |(h, _)| h.to_owned())
                };
                let same = error == *flat_first
                    || (flat_first.starts_with("[E2:NicCoverage]")
                        && head(&error) == head(flat_first));
                if !same {
                    return Err(format!(
                        "{label}: the invariant violation is {error:?}, the expanded {flat_first:?}"
                    ));
                }
                Vec::new()
            }
            (Ok(_), Some(flat_first)) => {
                return Err(format!(
                    "{label}: expanded violates {flat_first:?}, composed invariants pass"
                ))
            }
            (Err(error), None) => return Err(format!("invariants: {error:#}")),
        };
        let mut counts = RootCounts::default();
        for (name, outcome) in report.obligations.iter().chain(&invariants) {
            match outcome {
                Outcome::Passed => counts.passed += 1,
                Outcome::NotApplicable(_) => counts.not_applicable += 1,
                Outcome::Violated(why) => {
                    return Err(format!("{label}: {name} is violated: {why}"));
                }
                Outcome::Refused { check, step } => {
                    return Err(format!("{label}: {name} is refused: {check} ({step})"));
                }
            }
        }
        let reach = root_checks::cable_reach_counts(cx, model)
            .map_err(|e| format!("cable_reach_counts: {e:#}"))?;
        let strands = flat
            .cable_assemblies
            .iter()
            .filter(|a| a.members.is_empty())
            .count() as u128;
        let located = flat
            .racks
            .iter()
            .filter(|r| {
                r.envelope_mm.is_some() && (r.position_3d.is_some() || r.orientation.is_some())
            })
            .count() as u128;
        let cables = fabric_model::cable_reach::two_ended_cables(flat).ok();
        let estimate = (flat.connectors.len() as u128).div_ceil(2) + strands;
        let first = if estimate <= 100_000 {
            cables
                .as_ref()
                .and_then(|c| c.first().map(|c| c.id.to_owned()))
        } else {
            None
        };
        let want = root_checks::CableReachCounts {
            connectors: flat.connectors.len() as u128,
            assemblies_without_members: strands,
            located_racks: located,
            first_cable: first,
        };
        if reach != want {
            return Err(format!(
                "{label}: cable reach counts {reach:?} differ from {want:?}"
            ));
        }
        counts.connectors = reach.connectors;
        counts.located_racks = reach.located_racks;
        let placement = root_checks::placement_counts(cx, model)
            .map_err(|e| format!("placement_counts: {e:#}"))?;
        let (top, placed) = flat_placement_counts(flat);
        if (placement.top_level_devices, placement.placed) != (top, placed) {
            return Err(format!(
                "{label}: placement counts {placement:?} differ from ({top} top-level, {placed} placed)"
            ));
        }
        counts.top_level_devices = top;
        counts.placed = placed;
        let rows =
            root_checks::conductor_rows(cx, model).map_err(|e| format!("conductor_rows: {e:#}"))?;
        let flat_rows = fabric_verify::conductor_checks::conductor_checks(flat);
        let serialized = |rows: &[fabric_validate::CheckResult]| serde_json::to_value(rows);
        if serialized(&rows).map_err(|e| e.to_string())?
            != serialized(&flat_rows).map_err(|e| e.to_string())?
        {
            return Err(format!(
                "{label}: conductor checks differ, term = {rows:?}, expanded = {flat_rows:?}"
            ));
        }
        counts.conductor = !rows.is_empty();
        Ok(counts)
    }
}

use fabric_engine::build::{expand, outcome::Outcome, root_checks, scoped, term_lower, BuildCx};
use fabric_model::normalized::{Model, RowKey, Table, REL};
use fabric_model::FabricDef;
use fabric_verilog::{elaborate::Elaborator, project::Project};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path, path::PathBuf};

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

/// A copy of a fixture (a path below the repository root) with `edit` applied to it.
fn staged(fixture: &str, edit: impl FnOnce(&Path)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&root().join(fixture), dir.path());
    edit(dir.path());
    dir
}

fn replace_in(dir: &Path, file: &str, from: &str, to: &str) {
    let path = dir.join(file);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{file} has no {from:?}");
    fs::write(path, text.replace(from, to)).unwrap();
}

fn edit_json(dir: &Path, file: &str, edit: impl FnOnce(&mut Value)) {
    let path = dir.join(file);
    let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

const PANEL_RACKS: &str = "tests/fixtures/verilog/panel-racks";
const DIRECT: &str = "tests/fixtures/verilog/direct";

/// The flat and the composed verdicts of the design in `dir`.
fn verdicts(dir: &Path) -> (root_flat::FlatVerdict, root_flat::Composed) {
    root_flat::with_both(&dir.join("design.json"), |compiled, cx, model| {
        Ok((
            root_flat::flat_verdict(&compiled.fabric),
            root_flat::composed(cx, model),
        ))
    })
    .unwrap()
}

#[test]
fn authored_repetition_preserves_the_single_placement_exception() {
    use fabric_engine::{build::design_rows, model_store};
    use shared_placement_law::{
        assert_shared_child, calibrate_placement_listing, stage, without_placement_listing, Layout,
        LAYOUTS,
    };

    let mut ordinary_work = Vec::new();
    for layout in LAYOUTS {
        let authored = stage(&root(), layout);
        let source = authored.path().join("design.v");
        let expected_unplaced = layout.unplaced();
        let device_count = layout.pods().len() * 3;

        let (expected, trip_count) = root_flat::with_both(&source, |compiled, cx, model| {
            let flat = root_flat::flat_verdict(&compiled.fabric);
            assert_eq!(flat.root, Ok(()), "{layout:?}");
            assert!(
                flat.invariants.is_empty(),
                "{layout:?}: {:?}",
                flat.invariants
            );
            let expected = fabric_verify::placement_diagnostics::summarize_rack_placement_coverage(
                &compiled.fabric,
            );
            assert_eq!(
                expected.unplaced_total,
                usize::from(expected_unplaced.is_some())
            );
            assert_eq!(expected.placed + expected.unplaced_total, device_count);
            assert_eq!(
                expected
                    .unplaced_sample
                    .iter()
                    .map(|row| row.path.as_str())
                    .collect::<Vec<_>>(),
                expected_unplaced
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            );
            if let Some(row) = expected.unplaced_sample.first() {
                assert_eq!(
                    row.rack.as_deref(),
                    row.path.rsplit_once('/').map(|(rack, _)| rack)
                );
            }
            calibrate_placement_listing(model);
            root_checks::reset_trips();
            let (obligations, invariants, coverage) = without_placement_listing(|| {
                let units = root_checks::root_units(cx, model).unwrap();
                (
                    root_checks::root_obligations_with(cx, model, &units, false).unwrap(),
                    root_checks::invariant_rows_with(cx, model, &units, false).unwrap(),
                    root_checks::placement_counts(cx, model).unwrap(),
                )
            })
            .unwrap_or_else(|listed| {
                panic!("{layout:?}: root checks listed placements {listed} times")
            });
            assert_eq!(obligations.obligations.len(), 14);
            for (name, outcome) in obligations.obligations.iter().chain(&invariants) {
                assert!(
                    matches!(outcome, Outcome::Passed | Outcome::NotApplicable(_)),
                    "{layout:?}: {name} returned {outcome:?}"
                );
            }
            assert_eq!(
                (coverage.placed, coverage.top_level_devices),
                (expected.placed as u128, device_count as u128)
            );
            let trips = root_checks::trips();
            assert_eq!(trips.unit_builds, 1);
            assert!(trips.units > 0 && trips.coverage_transitions > 0);
            let actual = without_placement_listing(|| {
                design_rows::design_rows(cx, model)
                    .unwrap()
                    .placement
                    .unwrap()
            })
            .unwrap();
            assert_eq!(actual, expected, "{layout:?} source placement finding");
            Ok((expected, (trips.units, trips.coverage_transitions)))
        })
        .unwrap();
        if matches!(layout, Layout::Single | Layout::Repeated) {
            ordinary_work.push(trip_count);
        }

        let archive = tempfile::tempdir().unwrap();
        without_placement_listing(|| {
            model_store::physical::build_archive(
                &source,
                archive.path(),
                Default::default(),
                false,
            )
            .unwrap();
        })
        .unwrap_or_else(|listed| panic!("{layout:?}: producer listed placements {listed} times"));
        drop(authored);
        assert!(!source.exists());
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let reopened = model_store::physical::load_primary(&db).unwrap();
        if matches!(layout, Layout::SharedParents) {
            assert_shared_child(&reopened.model);
        }
        let saved = without_placement_listing(|| {
            design_rows::saved_placement_row(&reopened)
                .unwrap()
                .unwrap()
        })
        .unwrap_or_else(|listed| {
            panic!("{layout:?}: reopened check listed placements {listed} times")
        });
        assert_eq!(saved, expected, "{layout:?} archived placement finding");
        eprintln!("SHARED_ROOT {layout:?} placed={} total={device_count} unplaced={expected_unplaced:?} units={} coverage_transitions={} listings=0 calibrated=1", saved.placed, trip_count.0, trip_count.1);
    }
    assert_eq!(ordinary_work.len(), 2);
    assert_eq!(
        ordinary_work[0], ordinary_work[1],
        "identical unit and coverage states at one and four placements"
    );
}

// ---------------------------------------------------------------------------------------------
// Failing parity: an authored fault gives the flat words from both tracks

#[test]
fn a_sentinel_cable_name_gives_the_flat_words_of_mk0() {
    // MK0: the mate key of a cable is its path, and a path whose text before its first `-` is
    // `NMS`, `NMD` or `NME` is a no-match sentinel. The top cell of the design is the only cell
    // whose name can start a path.
    let dir = staged(PANEL_RACKS, |d| {
        replace_in(d, "design.v", "pr_dc DC();", "pr_dc \\NMS-1 ();");
        fs::write(d.join("constraints.tcl"), "").unwrap();
    });
    let (flat, composed) = verdicts(dir.path());
    assert_eq!(flat.root, Ok(()), "the root validation passes");
    assert_eq!(
        flat.invariants,
        vec![
            "[MK0:NoSentinelCables] connector 'NMS-1/HALL/ROW_0/DST_RACK/patch0/a' has no-match \
             sentinel mate_key 'NMS-1/HALL/ROW_0/DST_RACK/patch0'"
                .to_owned()
        ]
    );
    assert!(composed.root.is_ok());
    assert_eq!(composed.invariants.unwrap_err(), flat.invariants[0]);
}

#[test]
fn a_cable_name_that_is_not_a_sentinel_passes_mk0_on_both_tracks() {
    // `NMS/HALL/...` has no `-`: the whole key is not `NMS`.
    let dir = staged(PANEL_RACKS, |d| {
        replace_in(d, "design.v", "pr_dc DC();", "pr_dc NMS();");
        fs::write(d.join("constraints.tcl"), "").unwrap();
    });
    let (flat, composed) = verdicts(dir.path());
    assert!(flat.invariants.is_empty());
    assert!(composed.invariants.is_ok());
}

/// `direct` with a third server whose only interface is optional and uncabled.
fn optional_nic(dir: &Path) {
    replace_in(
        dir,
        "design.v",
        "    fiber cable",
        "    wire x;\n    server lonely(.uplink(x));\n    fiber cable",
    );
    edit_json(dir, "devices.json", |s| {
        s["components"][0]["interfaces"]["uplink"]["required"] = json!(false);
    });
}

#[test]
fn an_optional_nic_with_no_cable_fails_nic_coverage_with_the_flat_count() {
    let dir = staged(DIRECT, optional_nic);
    let (flat, composed) = verdicts(dir.path());
    assert_eq!(flat.root, Ok(()));
    assert_eq!(
        flat.invariants,
        vec!["[E2:NicCoverage] 1 compute NICs not in any connection: [\"lonely/nic0\"]".to_owned()]
    );
    // The count is composed from the closed links (the ends of NIC pins against the NIC ports of
    // the compute rows). The names are not: they need the placement of a type whose NIC has no
    // cable end, which no fact of the term model keeps (the report's finding). The composed
    // words carry the count and an empty sample.
    assert_eq!(
        composed.invariants.unwrap_err(),
        "[E2:NicCoverage] 1 compute NICs not in any connection: []"
    );
}

#[test]
fn a_violated_invariant_is_a_row_and_the_rows_after_it_are_still_decided() {
    // RT-ARCH-966: the term build records the violation instead of ending at it, so that
    // `validate` can print the failed row; `invariants` (the error) is the first of these rows.
    let dir = staged(DIRECT, optional_nic);
    root_flat::with_both(&dir.path().join("design.json"), |_compiled, cx, model| {
        let rows = root_checks::invariant_rows(cx, model).unwrap();
        let row = |name: &str| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, o)| o.clone())
        };
        assert_eq!(
            row("E2:NicCoverage"),
            Some(Outcome::Violated(
                "1 compute NICs not in any connection: []".to_owned()
            ))
        );
        assert_eq!(row("E7:NonEmptyOutput"), Some(Outcome::Passed));
        assert_eq!(
            root_checks::first_violation(&rows).as_deref(),
            Some("[E2:NicCoverage] 1 compute NICs not in any connection: []")
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_declared_network_with_no_connection_fails_non_empty_output() {
    // A switch and no cable: `declares_external_network` and zero connections.
    let dir = staged(DIRECT, |d| {
        replace_in(
            d,
            "design.v",
            "    fiber cable(.a(left_end), .b(right_end));\n",
            "",
        );
        edit_json(d, "devices.json", |s| {
            let server = &mut s["components"][0];
            server["kind"] = json!("switch");
            server["switch_tier"] = json!("leaf");
            server["interfaces"]["uplink"]["required"] = json!(false);
        });
    });
    let (flat, composed) = verdicts(dir.path());
    assert_eq!(
        flat.invariants,
        vec!["[E7:NonEmptyOutput] expansion produced zero connections".to_owned()]
    );
    assert_eq!(composed.invariants.unwrap_err(), flat.invariants[0]);
}

/// `direct` rebuilt as a tray with two boards, one server on each, joined by `joiner` (the cable
/// `fiber`, or a `trace`: an `internal_link` the tray owns), and a spare switch so that the design
/// declares a network (RT-ARCH-992).
fn tray_joined_by(joiner: &str) -> tempfile::TempDir {
    staged(DIRECT, |d| {
        let design = format!(
            "(* blackbox, rt_spec = \"example.server.v1\" *)\n\
             module server(inout wire uplink); endmodule\n\
             (* blackbox, rt_spec = \"example.switch.v1\" *)\n\
             module sw(inout wire q); endmodule\n\
             (* blackbox, rt_spec = \"example.{joiner}.v1\" *)\n\
             module {joiner}(inout wire a, b); endmodule\n\
             module board(inout wire io);\n    server n(.uplink(io));\nendmodule\n\
             (* rt_spec = \"example.tray.v1\" *)\n\
             module tray;\n    wire w1, w2, s;\n    board b1(.io(w1));\n    board b2(.io(w2));\n\
             \x20   sw spare(.q(s));\n    {joiner} j(.a(w1), .b(w2));\nendmodule\n\
             module design;\n    tray t();\nendmodule\n"
        );
        fs::write(d.join("design.v"), design).unwrap();
        edit_json(d, "devices.json", |s| {
            let components = s["components"].as_array_mut().unwrap();
            let mut switch = components[0].clone();
            switch["id"] = json!("example.switch.v1");
            switch["kind"] = json!("switch");
            switch["switch_tier"] = json!("leaf");
            switch["interfaces"] = json!({"q": switch["interfaces"]["uplink"].clone()});
            switch["interfaces"]["q"]["required"] = json!(false);
            let mut trace = components[1].clone();
            trace["id"] = json!("example.trace.v1");
            trace["kind"] = json!("internal_link");
            trace.as_object_mut().unwrap().remove("cable");
            trace["internal_link"] = json!({"protocol": "ethernet", "mode": "eth100",
                "topology": "point_to_point", "bidirectional": true});
            let tray = json!({"id": "example.tray.v1", "revision": "1", "kind": "tray",
                "source": components[0]["source"].clone(), "interfaces": {},
                "terminals": [], "modes": [], "facts": {}});
            components.extend([switch, trace, tray]);
        });
    })
}

/// A connection is a two-port module between terminals at every scale (RT-ARCH-992): the servers
/// are in a connection whether a cable or a tray-owned trace joins them, so E2 and E7 pass, on
/// both tracks, in both cases.
#[test]
fn nics_joined_by_a_cable_or_a_tray_owned_trace_are_in_a_connection() {
    for joiner in ["fiber", "trace"] {
        let dir = tray_joined_by(joiner);
        let (flat, composed) = verdicts(dir.path());
        assert_eq!(flat.invariants, Vec::<String>::new(), "{joiner}");
        let rows = composed
            .invariants
            .unwrap_or_else(|e| panic!("{joiner}: {e}"));
        let row = |name: &str| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, o)| o.clone())
        };
        assert_eq!(row("E2:NicCoverage"), Some(Outcome::Passed), "{joiner}");
        assert_eq!(row("E7:NonEmptyOutput"), Some(Outcome::Passed), "{joiner}");
    }
}

#[test]
fn a_binary_position_map_is_decided_per_cable_type() {
    // RT-ARCH-1013: a map is a fact of its cable type, checked once per type.
    let design = root().join("examples/designs/binary-cable-shuffle/design.json");
    root_flat::with_both(&design, |compiled, cx, model| {
        assert!(root_flat::flat_verdict(&compiled.fabric).root.is_ok());
        let report = root_checks::root_obligations(cx, model).unwrap();
        let maps: Vec<&Outcome> = report
            .obligations
            .iter()
            .filter(|(name, _)| *name == "binary-cable-position-maps")
            .map(|(_, o)| o)
            .collect();
        assert_eq!(maps.len(), 2, "obligations 2 and 13");
        for outcome in maps {
            assert_eq!(*outcome, Outcome::Passed);
        }
        Ok(())
    })
    .unwrap();
}

const SHUFFLE: &str = "examples/designs/binary-cable-shuffle";

/// Repeat the shuffle body without moving its generated inputs outside their declared lock root.
fn shuffle_copies(copies: u32) -> (tempfile::TempDir, PathBuf) {
    let source = root().join(SHUFFLE);
    let temp = tempfile::tempdir().unwrap();
    let design = temp.path().join(SHUFFLE);
    fs::create_dir_all(&design).unwrap();
    for name in ["design.json", "generation.lock.json"] {
        fs::copy(source.join(name), design.join(name)).unwrap();
    }
    let lock = fs::read(source.join("generation.lock.json")).unwrap();
    let files = fabric_design::generation_lock::parse_generation_lock(&lock).unwrap();
    for relative in files.iter().map(|file| file.path.as_str()).chain([
        "libraries/devices/binary_shuffle_support.v",
        "specifications/configured/binary-shuffle-support.json",
    ]) {
        let local = temp.path().join(relative);
        fs::create_dir_all(local.parent().unwrap()).unwrap();
        fs::copy(root().join(relative), local).unwrap();
    }
    let text = fs::read_to_string(source.join("design.v")).unwrap();
    assert_eq!(text.matches("module design;").count(), 1);
    fs::write(
        design.join("design.v"),
        format!(
            "{}\nmodule design;\n genvar i;\n generate for (i = 0; i < {copies}; i = i + 1) begin : us\n  unit u();\n end endgenerate\nendmodule\n",
            text.replace("module design;", "module unit;")
        ),
    )
    .unwrap();
    (temp, design.join("design.json"))
}

/// The key of the cable type that holds a binary position map.
fn mapped_type(model: &Model) -> RowKey<fabric_model::normalized::TermKey> {
    model
        .rows
        .iter()
        .find(|(k, v)| {
            k.table == Table::CableTypes && v.get("binary_map").is_some_and(|m| !m.is_null())
        })
        .map(|(k, _)| k.clone())
        .expect("a cable type with a binary map")
}

/// The binary position maps are validated once per cable type: passed on copies of the design, with
/// the same work counter at two sizes, and equal to the flat build.
#[test]
fn a_binary_position_map_is_validated_per_cable_type_at_two_sizes() {
    let mut counters = Vec::new();
    for copies in [2u32, 4] {
        let (_dir, design) = shuffle_copies(copies);
        root_flat::with_both(&design, |compiled, cx, model| {
            assert!(root_flat::flat_verdict(&compiled.fabric).root.is_ok());
            assert_eq!(
                compiled.fabric.binary_cable_position_maps.len() as u32 % copies,
                0,
                "the flat build holds a map per placement"
            );
            root_checks::reset_trips();
            let report = root_checks::root_obligations(cx, model).unwrap();
            let maps: Vec<&Outcome> = report
                .obligations
                .iter()
                .filter(|(name, _)| *name == "binary-cable-position-maps")
                .map(|(_, o)| o)
                .collect();
            assert_eq!(maps, vec![&Outcome::Passed, &Outcome::Passed], "2 and 13");
            counters.push(root_checks::trips().map_types);
            Ok(())
        })
        .unwrap();
    }
    assert!(counters[0] > 0, "{counters:?}");
    assert_eq!(counters[0], counters[1], "the same work at both sizes");
}

/// A broken map gives the flat words: a repeated position, an end that is no connector, a
/// connector that is no MPO8.
#[test]
fn a_broken_binary_position_map_gives_the_flat_words() {
    let (_dir, design) = shuffle_copies(2);
    root_flat::with_both(&design, |compiled, cx, model| {
        let key = mapped_type(model);
        let cases: Vec<(&str, Box<dyn Fn(&mut Model)>, &str)> = vec![
            (
                "shape",
                Box::new({
                    let key = key.clone();
                    move |m: &mut Model| {
                        let row = m.rows.get_mut(&key).unwrap();
                        let first = row["binary_map"]["strands"][0]["b"]["position"].clone();
                        row["binary_map"]["strands"][1]["b"]["position"] = first;
                    }
                }),
                "binary position map repeats a physical position",
            ),
            (
                "end",
                Box::new({
                    let key = key.clone();
                    move |m: &mut Model| {
                        let row = m.rows.get_mut(&key).unwrap();
                        let bogus = json!(format!("{REL}/bogus"));
                        row["binary_map"]["connector_a"] = bogus.clone();
                        for strand in row["binary_map"]["strands"].as_array_mut().unwrap() {
                            strand["a"]["terminal"] = bogus.clone();
                        }
                    }
                }),
                "binary map end a is missing",
            ),
            (
                "profile",
                Box::new({
                    let key = key.clone();
                    move |m: &mut Model| {
                        let row = m.rows.get_mut(&key).unwrap();
                        row["ends"][0]["connector"] = json!("Lc");
                    }
                }),
                "map requires exclusive two-ended MPO8 fiber ownership",
            ),
        ];
        for (name, edit, words) in cases {
            let (flat, composed) = tampered(compiled, cx, model, &design, |m| edit(m));
            let flat_error = flat.root.unwrap_err();
            assert!(
                flat_error.contains("obligation 'binary-cable-position-maps'")
                    && flat_error.ends_with(words),
                "{name}: {flat_error}"
            );
            assert_eq!(composed.root.err(), Some(flat_error), "{name}");
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_harness_gets_the_flat_assembly_verdict() {
    let design = root().join("tests/fixtures/verilog/cable-harness/design.json");
    root_flat::with_both(&design, |compiled, cx, model| {
        assert!(root_flat::flat_verdict(&compiled.fabric).root.is_ok());
        let report = root_checks::root_obligations(cx, model).unwrap();
        let (name, outcome) = report.obligations.last().unwrap();
        assert_eq!(*name, "cable-assemblies");
        assert!(matches!(outcome, Outcome::Passed), "{outcome:?}");

        // Both validators see the same invalid assembly schema on the real harness.
        let mut invalid = compiled.fabric.clone();
        assert_eq!(invalid.cable_assemblies.len(), 1);
        invalid.cable_assemblies[0].schema_version = 999;
        let flat = root_flat::flat_verdict(&invalid).root.unwrap_err();
        assert!(
            flat.contains("cable-assemblies") && flat.contains("999"),
            "{flat}"
        );

        let mut altered = model.clone();
        let rows: Vec<_> = altered
            .rows
            .iter_mut()
            .filter(|(k, row)| k.table == Table::CableTypes && row["harness"].is_object())
            .collect();
        assert_eq!(rows.len(), 1);
        for (_, row) in rows {
            row["harness"]["template"]["schema_version"] = json!(999);
        }
        assert_eq!(root_flat::composed(cx, &altered).root.err(), Some(flat));
        Ok(())
    })
    .unwrap();
}

// ---------------------------------------------------------------------------------------------
// Model-row parity: a tamper of the rows against the same tamper of the expansion

/// The rows of `table` of the term labelled `label`.
fn rows_of(
    model: &Model,
    label: &str,
    table: Table,
) -> Vec<RowKey<fabric_model::normalized::TermKey>> {
    model
        .rows
        .keys()
        .filter(|k| k.table == table && model.terms[&k.term].label == label)
        .cloned()
        .collect()
}

/// `model` with `edit` applied, and the flat verdict of its expansion.
fn tampered(
    compiled: &root_flat::ExpandedFixture,
    cx: &BuildCx<'_>,
    model: &Model,
    design: &Path,
    edit: impl Fn(&mut Model),
) -> (root_flat::FlatVerdict, root_flat::Composed) {
    let mut model = model.clone();
    edit(&mut model);
    let expanded = expand::expand_full(
        &model,
        cx,
        design.parent().unwrap(),
        Some(&compiled.constraints),
    )
    .unwrap();
    (
        root_flat::flat_verdict(&expanded.fabric),
        root_flat::composed(cx, &model),
    )
}

#[test]
fn a_tampered_row_gives_the_words_of_the_flat_function_on_the_same_tamper() {
    let design = root().join(PANEL_RACKS).join("design.json");
    root_flat::with_both(&design, |compiled, cx, model| {
        // Obligation 6: a switch row that declares one port more than it carries.
        let (flat, composed) = tampered(compiled, cx, model, &design, |m| {
            let key = rows_of(m, "pr_src_rack", Table::Switches).remove(0);
            m.rows.get_mut(&key).unwrap()["num_ports"] = json!(5);
        });
        let want = "Build FabricDef root validation failed: FabricDef root from source \
                    'structure-build' fails obligation 'explicit-port-banks': switch bank of \
                    'DC/HALL/ROW_0/SRC_RACK/sw' declares 5 ports but carries 4 explicit PortDef \
                    records";
        assert_eq!(flat.root, Err(want.to_owned()));
        assert_eq!(composed.root.err(), Some(want.to_owned()));

        // Obligation 10: a rack whose row is not its typed physical Row.
        let (flat, composed) = tampered(compiled, cx, model, &design, |m| {
            let key = rows_of(m, "pr_row", Table::Racks).remove(0);
            m.rows.get_mut(&key).unwrap()["row"] = json!("bogus");
        });
        let flat_error = flat.root.unwrap_err();
        assert!(
            flat_error.contains("physical-row-topology-scope"),
            "{flat_error}"
        );
        assert_eq!(composed.root.err(), Some(flat_error));

        // Obligation 5: a switch listed twice. The flat words name the position of the record in
        // the whole model (`switches[1]`); a unit holds the chain of one placement, so the
        // position is the unit's. The identity is the same.
        let (flat, composed) = tampered(compiled, cx, model, &design, |m| {
            let key = rows_of(m, "pr_src_rack", Table::Switches).remove(0);
            let row = m.rows[&key].clone();
            m.rows.insert(
                RowKey {
                    key: "0000000001".into(),
                    ..key
                },
                row,
            );
        });
        let identity = "duplicate semantic identity \"DC/HALL/ROW_0/SRC_RACK/sw\"";
        assert!(flat.root.unwrap_err().contains(identity));
        let error = composed.root.unwrap_err();
        assert!(
            error.contains("unique-identities") && error.contains(identity),
            "{error}"
        );

        // Invariant E4: a panel whose front and back capacities differ.
        let (flat, composed) = tampered(compiled, cx, model, &design, |m| {
            let key = rows_of(m, "pr_src_rack", Table::Panels).remove(0);
            m.rows.get_mut(&key).unwrap()["back_positions"] = json!(5);
        });
        assert!(
            flat.invariants[0].starts_with("[E4:PanelPortConservation] panel "),
            "{:?}",
            flat.invariants
        );
        assert_eq!(composed.invariants.unwrap_err(), flat.invariants[0]);
        Ok(())
    })
    .unwrap();
}

// ---------------------------------------------------------------------------------------------
// Controls: the field a class (a) row reads, tampered in the expansion of a small design

/// The flat root error or the invariant violations that a tamper of the expansion of `design`
/// gives.
fn control(design: &Path, tamper: impl FnOnce(&mut FabricDef)) -> root_flat::FlatVerdict {
    root_flat::with_both(design, |compiled, cx, model| {
        let mut fabric = expand::expand_full(
            model,
            cx,
            design.parent().unwrap(),
            Some(&compiled.constraints),
        )
        .unwrap()
        .fabric;
        assert!(
            root_flat::flat_verdict(&fabric).root.is_ok(),
            "the untampered expansion passes"
        );
        tamper(&mut fabric);
        Ok(root_flat::flat_verdict(&fabric))
    })
    .unwrap()
}

#[test]
fn the_class_a_obligations_are_not_vacuous() {
    let design = root().join(PANEL_RACKS).join("design.json");
    let root_error = |tamper: &dyn Fn(&mut FabricDef), obligation: &str, words: &str| {
        let verdict = control(&design, |f| tamper(f));
        let error = verdict.root.expect_err(obligation);
        assert!(
            error.contains(obligation) && error.contains(words),
            "{obligation}: {error}"
        );
    };
    // 3 nvlink-ownership: a switch that carries the reserved tier without the typed kind.
    let verdict = control(&design, |f| f.switches[0].tier = "nvlink".into());
    assert!(verdict.root.unwrap_err().contains(
        "invalid native NVLink ownership: switch DC/HALL/ROW_0/SRC_RACK/sw carries the \
             reserved nvlink tier without an auxiliary NvSwitch kind"
    ));
    // 4 source-origins: an origin of a device the fabric does not hold.
    let verdict = control(&design, |f| {
        let origins = f.source_origins.get_or_insert_with(Default::default);
        if origins.documents.is_empty() {
            origins
                .documents
                .push(fabric_model::source_origins::SourceDocument {
                    path: "/unavailable/source.v".into(),
                    sha256: "a".repeat(64),
                });
            origins
                .locations
                .push(fabric_model::source_origins::SourceLocation {
                    document: 0,
                    span: None,
                });
        }
        origins.devices.insert("nowhere".into(), 0);
    });
    assert!(verdict.root.unwrap_err().contains(
        "invalid native source origins: source origin refers to an absent native entity"
    ));
    // 5 unique-identities: a device declared twice.
    root_error(
        &|f| f.switches.push(f.switches[0].clone()),
        "unique-identities",
        "duplicate semantic identity \"DC/HALL/ROW_0/SRC_RACK/sw\"",
    );
    // 7 connection-endpoints: a connection that joins a port to itself, one to an undeclared port.
    root_error(
        &|f| f.connections[0].dst_path = f.connections[0].src_path.clone(),
        "connection-endpoints",
        "joins port",
    );
    root_error(
        &|f| f.connections[0].dst_path = "nowhere/p".into(),
        "connection-endpoints",
        "references undeclared port 'nowhere/p'",
    );
    // 8 mated-connector-pairs: a mate key that pairs one connector, and a pair of two media.
    root_error(
        &|f| f.connectors[0].mate_key = Some("lonely".into()),
        "mated-connector-pairs",
        "pairs 1 connectors (expected exactly 2)",
    );
    root_error(
        &|f| f.connectors[0].medium = Some(fabric_model::CableMedium::Copper),
        "mated-connector-pairs",
        "mates connectors of differing media",
    );
    // 9 device-geometry: the native lowering writes none; a record that does not validate.
    root_error(
        &|f| {
            f.device_geometry.insert(
                "DC/HALL/ROW_0/SRC_RACK/sw".into(),
                fabric_model::device_geometry::DeviceGeometry {
                    width_m: -1.0,
                    height_m: 0.0,
                    depth_m: 0.0,
                    connector_z_offset_m: 0.0,
                    port_span_m: 0.0,
                    port_count: 0,
                    port_rows: 0,
                    port_columns: 0,
                    port_row_pitch_m: 0.0,
                    port_top_m: 0.0,
                    catalog_layout: None,
                },
            );
        },
        "device-geometry",
        "device geometry for 'DC/HALL/ROW_0/SRC_RACK/sw' is invalid",
    );
    // 12 connector-catalog: an authored connector the catalog of the root does not hold.
    let design_dir = design.clone();
    root_flat::with_both(&design_dir, |compiled, cx, model| {
        let mut fabric = expand::expand_full(
            model,
            cx,
            design.parent().unwrap(),
            Some(&compiled.constraints),
        )
        .unwrap()
        .fabric;
        let catalog = fabric.checked_connector_catalog().unwrap();
        fabric
            .authored_connectors
            .push(fabric_model::authored_connectors::AuthoredConnector {
                id: "zz-extra".into(),
                kind: fabric_model::authored_connectors::AuthoredConnectorKind::Optical,
                positions: 2,
                active_pairs: Vec::new(),
                mates_with: Vec::new(),
                contacts: Vec::new(),
                mated_pair_loss: None,
            });
        let error = fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::StructureBuild,
            &catalog,
            fabric_model::Unverified::new(&fabric, fabric_model::Provenance::with_source("t", "t")),
        )
        .map(|_| ())
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("connector-catalog") && error.contains("differs"),
            "{error}"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_class_a_invariants_are_not_vacuous() {
    let design = root().join(PANEL_RACKS).join("design.json");
    let violations = |tamper: &dyn Fn(&mut FabricDef)| control(&design, |f| tamper(f)).invariants;
    let first = |tamper: &dyn Fn(&mut FabricDef), prefix: &str| {
        let all = violations(tamper);
        assert!(
            all.iter().any(|v| v.starts_with(prefix)),
            "no {prefix} among {all:?}"
        );
    };
    // E1: two connections from one port.
    first(
        &|f| f.connections[1].src_path = f.connections[0].src_path.clone(),
        "[E1:PortAllocationUnique]",
    );
    // E3: two connectors with one id.
    first(
        &|f| f.connectors[1].id = f.connectors[0].id.clone(),
        "[E3:ConnectorIdUnique]",
    );
    // E6: a connection that carries the mate key of a connector of another medium.
    first(
        &|f| {
            f.connections[0].mate_key = f.connectors[0].mate_key.clone();
            f.connections[0].medium = fabric_model::CableMedium::Copper;
        },
        "[E6:MediumPreservation]",
    );
    // MK1: an empty mate key. MK2: a connector of an unknown type. MK3: two capacities.
    first(
        &|f| f.connectors[0].mate_key = Some(String::new()),
        "[MK1:MateKeyPairing]",
    );
    first(
        &|f| f.connectors[0].connector_type = "NoSuchConnector".into(),
        "[MK2:ConnectorCapacity]",
    );
    first(
        &|f| f.connectors[0].connector_type = "Mpo8".into(),
        "[MK3:ConnectorCapacityMatch]",
    );
    // MK4: a connector with no medium.
    first(
        &|f| f.connectors[0].medium = None,
        "[MK4:ConnectorMediumMatch]",
    );
    // MK6: a connection whose strands differ from its connector pair.
    first(
        &|f| {
            f.connections[0].mate_key = f.connectors[0].mate_key.clone();
            f.connections[0].positions += 1;
        },
        "[MK6:ConnectionStrandsMatch]",
    );
    // R1: the two connectors of a cable with two lengths. R2: a connection whose length is not its
    // connector's.
    first(
        &|f| f.connectors[0].length_m = Some(f.connectors[0].length_m.unwrap_or(1.0) + 1.0),
        "[R1:ThroughPanelLength]",
    );
    // (A through-panel connection is R1's; R2 reads a direct cable, as `direct` has.)
    let direct = root().join(DIRECT).join("design.json");
    let all = control(&direct, |f| {
        f.connections[0].length_nm = Some(fabric_model::Length::from_cm(1).unwrap())
    })
    .invariants;
    assert!(
        all.iter().any(|v| v.starts_with("[R2:DirectLength]")),
        "{all:?}"
    );
    // R3 and R4: a panel-face connector that names no panel.
    let face = |mate: Option<String>| {
        move |f: &mut FabricDef| {
            let mut connector = f.connectors[0].clone();
            connector.id = fabric_model::connector_id::ConnectorId::panel_face_at(
                "nowhere",
                0,
                fabric_model::connector_id::PanelSide::Front,
            );
            connector.mate_key = mate.clone();
            f.connectors.push(connector);
        }
    };
    first(&face(None), "[R3:PanelCapacity]");
    // R5: a mate key held by one connector.
    first(
        &|f| f.connectors[0].mate_key = Some("one".into()),
        "[R5:RouteCompleteness]",
    );
    // E8: a connection with neither a length nor a reason.
    first(
        &|f| {
            f.connections[0].length_nm = None;
            f.connections[0].length_unknown = None;
        },
        "[E8:CableLengthPositive]",
    );
    // R4 reads the same panel-face connector once it has a mate key (a group of three here).
    let key = Some("DC/HALL/ROW_0/DST_RACK/patch0".to_owned());
    first(&face(key), "[R4:PanelBalance]");
}

// ---------------------------------------------------------------------------------------------
// The full 2GW, no expansion, bounded

/// The cables of a 2GW build by its dimensions: a node rack holds 8 trunks of 18 cables, a row's
/// leaf racks 144 patches per node rack, an end-of-row rack 4 cables per part and a spine one
/// patch per face in use.
fn cables(cfg: &closed_form::Cfg) -> u128 {
    let (halls, rows, racks) = (cfg.halls as u128, cfg.rows as u128, cfg.racks as u128);
    let node_and_leaf = rows * racks * (8 * 18 + 144);
    let eor = (cfg.hp() * cfg.er()) as u128 * 4 * (cfg.pl() * cfg.d()) as u128;
    halls * (node_and_leaf + eor) + (cfg.spines() * cfg.faces()) as u128
}

/// The devices with no device above them: a node rack holds 18 computers and 9 NVLink switches
/// and, in its leaf racks, 36 shuffle modules a node rack of the row; a row 32 leaf switches; an
/// end-of-row rack its parts; a spine a switch and a frame.
fn top_level(cfg: &closed_form::Cfg) -> u128 {
    let node_racks = (cfg.halls * cfg.rows * cfg.racks) as u128;
    let parts = (cfg.pl() * cfg.d()) as u128;
    node_racks * (18 + 9 + 36)
        + (cfg.halls * cfg.rows) as u128 * 32
        + (cfg.halls * cfg.hp() * cfg.er()) as u128 * parts
        + 2 * cfg.spines() as u128
}

#[test]
fn the_full_2gw_root_checks_are_composed_within_the_budget() {
    // Plain test, own process. Measured at 7h (debug, workstation): the checks below take about
    // 2 s; the model they read takes about 9 s to build and is not part of the bound.
    let Some(cost) = isolated::run(
        "the_full_2gw_root_checks_are_composed_within_the_budget",
        full_2gw,
    ) else {
        return;
    };
    assert!(cost.peak_mib < 1024, "peaked at {} MiB", cost.peak_mib);
}

fn full_2gw() {
    let design = root().join("tests/fixtures/verilog/hyperscale-2gw/design.v");
    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let scoped = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    let model = term_lower(&cx).unwrap();
    let started = isolated::thread_cpu_seconds();
    let report = root_checks::root_obligations(&cx, &model).unwrap();
    let invariants = root_checks::invariants(&cx, &model).unwrap();
    let reach = root_checks::cable_reach_counts(&cx, &model).unwrap();
    let placement = root_checks::placement_counts(&cx, &model).unwrap();
    let conductor = root_checks::conductor_rows(&cx, &model).unwrap();
    // The thread's CPU time: wall time grows when other processes share the machine.
    let seconds = isolated::thread_cpu_seconds() - started;
    eprintln!(
        "2gw root checks {seconds:.2} s: {} obligations, {} invariants, {reach:?}, {placement:?}",
        report.obligations.len(),
        invariants.len()
    );
    assert!(seconds < 10.0, "the root checks took {seconds:.1} s");
    // Nothing refuses but what waits for step 5c.
    for (name, outcome) in report.obligations.iter().chain(&invariants) {
        match outcome {
            Outcome::Refused { step, .. } => {
                assert_eq!(*step, "step 5c", "{name}")
            }
            _ => {}
        }
    }
    let cfg = closed_form::FULL;
    assert_eq!(reach.connectors, 2 * cables(&cfg));
    assert_eq!(reach.assemblies_without_members, 0);
    assert_eq!(
        reach.located_racks, 0,
        "no rack of the fixture has an envelope and a position"
    );
    assert_eq!(
        reach.first_cable, None,
        "over the diagnostic budget the flat check names none"
    );
    assert_eq!(placement.top_level_devices, top_level(&cfg));
    // Every device is placed: a shuffle module sits in a tray that has a rack placement, so there
    // is no `verify.RackPlacementCoverage` row.
    assert_eq!(placement.placed, top_level(&cfg));
    assert!(
        conductor.is_empty(),
        "the 2GW has no power network and no end face"
    );
}

// ---------------------------------------------------------------------------------------------
// The 200MW designs at a small size

struct Hall200 {
    project: &'static str,
    nics: usize,
    panel_u: Option<i64>,
}

/// A copy of a 200MW design with flattened libraries and small dimensions.
fn stage_200mw(h: &Hall200) -> tempfile::TempDir {
    let original = root().join("examples/designs").join(h.project);
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), dir.path().join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    let mut sources = vec![Value::from("design.v")];
    for source in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = original.join(source.as_str().unwrap());
        let name = format!(
            "{}_{}",
            path.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            path.file_name().unwrap().to_str().unwrap()
        );
        fs::copy(&path, dir.path().join("lib").join(&name)).unwrap();
        sources.push(format!("lib/{name}").into());
    }
    manifest["sources"] = sources.into();
    let mut specifications = Vec::new();
    for (index, specification) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{index}.json");
        fs::copy(
            original.join(specification.as_str().unwrap()),
            dir.path().join(&name),
        )
        .unwrap();
        specifications.push(Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    manifest["parameters"] =
        json!({"ROWS": 2, "RACKS": 3, "LEAF_RACKS": 2, "UPLINKS": 30, "SPINES": 4});
    let _ = (h.nics, h.panel_u);
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

const HALLS_200MW: [&str; 4] = [
    "hyperscale-200mw",
    "hyperscale-200mw-planar",
    "hyperscale-200mw-structure",
    "hyperscale-200mw-planar-structure",
];

#[test]
fn the_four_200mw_designs_pass_where_the_flat_build_passes() {
    for project in HALLS_200MW {
        let dir = stage_200mw(&Hall200 {
            project,
            nics: 2,
            panel_u: None,
        });
        let counts =
            root_flat::with_both(&dir.path().join("design.json"), |compiled, cx, model| {
                root_law::check(project, cx, model, &compiled.fabric)
            })
            .unwrap();
        eprintln!("200mw {project}: {counts:?}");
        assert!(
            counts.connectors > 0 && counts.top_level_devices > 0,
            "{project}"
        );
    }
}

#[test]
fn a_rack_row_that_is_not_its_typed_row_fails_obligation_10_on_a_200mw_design() {
    // No authored fault reaches obligation 10: the lowering rejects an RT_ROW that is not the
    // typed Row ancestor of its rack (`verilog_placement.rs`: "RT_ROW differs from nearest typed
    // Row ancestor", "RT_ROW scope must be a strict typed ancestor of the rack"), and it writes
    // `rack.row` from the hierarchy itself. The staged fault is therefore a tamper of the row of
    // the term model, against the flat function on the same tamper of the expansion.
    let dir = stage_200mw(&Hall200 {
        project: "hyperscale-200mw",
        nics: 2,
        panel_u: None,
    });
    let design = dir.path().join("design.json");
    root_flat::with_both(&design, |compiled, cx, model| {
        let label = model
            .rows
            .keys()
            .find(|k| k.table == Table::Racks && model.rows[k]["row"].as_str().is_some())
            .map(|k| model.terms[&k.term].label.clone())
            .expect("a rack with a row");
        let (flat, composed) = tampered(compiled, cx, model, &design, |m| {
            let key = rows_of(m, &label, Table::Racks)
                .into_iter()
                .find(|k| m.rows[k]["row"].as_str().is_some())
                .unwrap();
            m.rows.get_mut(&key).unwrap()["row"] = json!(format!("{REL}/elsewhere"));
        });
        let error = flat.root.unwrap_err();
        assert!(error.contains("physical-row-topology-scope"), "{error}");
        assert_eq!(composed.root.err(), Some(error));
        Ok(())
    })
    .unwrap();
}

// ---------------------------------------------------------------------------------------------
// RT-ARCH-1044: the unit work does not follow the placements of a repeated module

/// Nested generate loops (`mids` of a `mid` that holds `pods` of one spec-less `pod`).
fn nested_pods(mids: u32, pods: u32) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    fs::create_dir_all(&lib).unwrap();
    for (from, to) in [
        ("libraries/devices/fabric.v", "lib/fabric.v"),
        ("libraries/topologies/leaf_spine.v", "lib/leaf_spine.v"),
        ("specifications/illustrative.json", "illustrative.json"),
    ] {
        fs::copy(root().join(from), dir.path().join(to)).unwrap();
    }
    let design = format!(
        "module pod;\n wire [15:0] p; wire n;\n rt_leaf16 leaf(.p(p));\n rt_server s(.uplink(n));\n \
         rt_fiber #(.LENGTH_MM(1000)) cable(.a(n),.b(p[0]));\nendmodule\n\
         module mid;\n genvar j;\n generate for (j = 0; j < {pods}; j = j + 1) begin : pods\n  pod p();\n end endgenerate\nendmodule\n\
         module design;\n genvar i;\n generate for (i = 0; i < {mids}; i = i + 1) begin : mids\n  mid m();\n end endgenerate\nendmodule\n"
    );
    fs::write(dir.path().join("design.v"), design).unwrap();
    fs::write(dir.path().join("constraints.tcl"), "").unwrap();
    fs::write(
        dir.path().join("design.json"),
        r#"{"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
 "library_dirs": ["lib"], "specifications": ["illustrative.json"],
 "constraints": ["constraints.tcl"], "parameters": {}, "parameter_domains": {}, "objectives": []}"#,
    )
    .unwrap();
    dir
}

/// Small independent historical fixture: enumerate the physical root rows from
/// the reference design, as models prior to the ranked hierarchy stored them.
fn explicit_pod_hierarchy(model: &Model, flat: &FabricDef) -> Model {
    let mut explicit = model.clone();
    assert!(explicit
        .root_facts
        .remove(fabric_engine::build::rack_hierarchy::FACT)
        .is_some());
    for (rank, node) in flat.graph_hierarchy.iter().enumerate() {
        assert!(node.parent_path.is_none());
        let mut row = serde_json::to_value(node).unwrap();
        row["sibling_order"] = Value::Null;
        row["traversal_order"] = Value::Null;
        let key = RowKey {
            term: model.root,
            table: Table::GraphHierarchy,
            key: fabric_engine::normalize::ordinal(rank as u64),
        };
        assert!(explicit.rows.insert(key, row).is_none());
    }
    explicit
}

/// The trip counters of the root checks of the nested design and the root hierarchy's row count.
fn nested_trips(mids: u32, pods: u32, explicit: bool) -> (root_checks::RootTrips, u64) {
    let dir = nested_pods(mids, pods);
    root_flat::with_both(&dir.path().join("design.json"), |compiled, cx, model| {
        let flat = root_flat::flat_verdict(&compiled.fabric);
        assert_eq!(flat.root, Ok(()));
        assert!(flat.invariants.is_empty(), "{:?}", flat.invariants);
        let hierarchy = fabric_engine::build::rack_hierarchy::RackHierarchy::from_model(model)
            .unwrap()
            .unwrap();
        assert_eq!(hierarchy.len(), compiled.fabric.graph_hierarchy.len());
        assert_eq!(hierarchy.len(), (2 * mids * pods) as usize);
        let historical = explicit.then(|| explicit_pod_hierarchy(model, &compiled.fabric));
        let model = historical.as_ref().unwrap_or(model);
        root_checks::reset_trips();
        let units = root_checks::root_units(cx, model).map_err(|e| format!("{e:#}"))?;
        let report = root_checks::root_obligations_with(cx, model, &units, false)
            .map_err(|e| format!("{e:#}"))?;
        assert!(report
            .obligations
            .iter()
            .all(|(_, o)| !matches!(o, Outcome::Violated(_))));
        let rows = root_checks::invariant_rows_with(cx, model, &units, false)
            .map_err(|e| format!("{e:#}"))?;
        assert!(
            rows.iter().all(|(_, o)| !matches!(o, Outcome::Violated(_))),
            "{rows:?}"
        );
        let listed = model
            .rows
            .iter()
            .filter(|(k, _)| k.term == model.root && k.table == Table::GraphHierarchy)
            .count() as u64;
        Ok((root_checks::trips(), listed))
    })
    .unwrap()
}

#[test]
fn the_root_checks_build_the_units_once_and_carry_the_root_listing_once() {
    let (small, small_listed) = nested_trips(3, 3, true);
    let (large, large_listed) = nested_trips(6, 6, true);
    // One build of the units serves both reports, and the units are the block types, not the
    // placements.
    assert_eq!(small.unit_builds, 1);
    assert_eq!(large.unit_builds, 1);
    assert_eq!(small.units, large.units, "units follow the block types");
    assert_eq!((small_listed, large_listed), (18, 72));
    assert_eq!(
        (small.scope_role_nodes, large.scope_role_nodes),
        (0, 0),
        "the native pod models contain no scope roles"
    );
    assert_eq!(
        (small.root_hierarchy_rows, large.root_hierarchy_rows),
        (small_listed, large_listed),
        "each source hierarchy row is copied into one unit"
    );
    let (small, small_listed) = nested_trips(3, 3, false);
    let (large, large_listed) = nested_trips(6, 6, false);
    assert_eq!(
        small.first_placement_cells, large.first_placement_cells,
        "root validation should inspect one representative for each child type",
    );
    assert_eq!((small_listed, large_listed), (0, 0));
    assert_eq!((small.unit_builds, large.unit_builds), (1, 1));
    assert_eq!(
        (small.units, small.unit_rows),
        (large.units, large.unit_rows)
    );
    assert_eq!(
        (small.root_hierarchy_rows, large.root_hierarchy_rows),
        (0, 0)
    );
}

#[test]
fn root_units_hold_explicit_child_parents_to_the_flat_hierarchy() {
    let design = root().join(PANEL_RACKS).join("design.json");
    root_flat::with_both(&design, |compiled, cx, model| {
        assert_eq!(root_flat::flat_verdict(&compiled.fabric).root, Ok(()));
        assert!(root_flat::composed(cx, model).root.is_ok());

        let key = rows_of(model, "pr_dc", Table::GraphHierarchy)
            .into_iter()
            .find(|key| model.rows[key]["path"] == json!(format!("{REL}/HALL")))
            .expect("the hall row is held by the placed datacenter");
        let mut flat = compiled.fabric.clone();
        let hall = flat
            .graph_hierarchy
            .iter_mut()
            .find(|node| node.path == "DC/HALL")
            .unwrap();
        assert_eq!(hall.parent_path.as_deref(), Some("DC"));
        hall.parent_path = Some("absent-parent".to_owned());
        let expected = root_flat::flat_verdict(&flat).root.unwrap_err();
        assert!(expected.contains("references unknown explicit parent 'absent-parent'"));

        let mut damaged = model.clone();
        damaged.rows.get_mut(&key).unwrap()["parent_path"] = json!("absent-parent");
        assert_eq!(root_flat::composed(cx, &damaged).root.err(), Some(expected));
        Ok(())
    })
    .unwrap();
}

#[test]
fn root_units_check_scope_rows_without_a_local_hierarchy() {
    use fabric_model::topology_scope::TopologyScopeRole;

    let source = nested_pods(2, 2);
    root_flat::with_both(&source.path().join("design.json"), |compiled, cx, model| {
        let mid = model
            .terms
            .iter()
            .find_map(|(&term, data)| (data.label == "mid").then_some(term))
            .expect("the repeated ordinary mid scope");
        assert!(!model.rows.keys().any(|key| {
            key.term == mid && matches!(key.table, Table::GraphHierarchy | Table::TopologyScopes)
        }));
        assert_eq!(root_flat::flat_verdict(&compiled.fabric).root, Ok(()));
        assert!(root_flat::composed(cx, model).root.is_ok());

        for (suffix, table, expected_fragment) in [
            (
                "",
                Table::TopologyScopes,
                "names hierarchy node 'mids[0]/m' that is absent",
            ),
            (
                "/pods[1]/p/leaf",
                Table::TopologyScopes,
                "cannot annotate hierarchy node 'mids[0]/m/pods[1]/p/leaf' of kind Switch",
            ),
            (
                "",
                Table::DedicatedLeafRowOrdinals,
                "dedicated leaf-row ordinal 7 names hierarchy node 'mids[0]/m' that is absent",
            ),
        ] {
            let mut flat = compiled.fabric.clone();
            for ordinal in 0..2 {
                let path = format!("mids[{ordinal}]/m{suffix}");
                if table == Table::TopologyScopes {
                    flat.topology_scopes
                        .insert(path, TopologyScopeRole::DragonflyGroup);
                } else {
                    flat.dedicated_leaf_row_ordinals.insert(path, 7);
                }
            }
            let expected = root_flat::flat_verdict(&flat).root.unwrap_err();
            assert!(expected.contains(expected_fragment), "{expected}");
            for mut damaged in [
                model.clone(),
                explicit_pod_hierarchy(model, &compiled.fabric),
            ] {
                damaged.present.insert(table);
                damaged.rows.insert(
                    RowKey {
                        term: mid,
                        table,
                        key: format!("{REL}{suffix}"),
                    },
                    if table == Table::TopologyScopes {
                        json!(TopologyScopeRole::DragonflyGroup)
                    } else {
                        json!(7)
                    },
                );
                assert_eq!(
                    root_flat::composed(cx, &damaged).root.err().as_ref(),
                    Some(&expected)
                );
            }
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn root_units_hold_local_racks_to_the_shared_hierarchy() {
    let source = nested_pods(2, 2);
    root_flat::with_both(&source.path().join("design.json"), |compiled, cx, model| {
        let mid = model
            .terms
            .iter()
            .find_map(|(&term, data)| (data.label == "mid").then_some(term))
            .unwrap();
        let mut flat = compiled.fabric.clone();
        for ordinal in 0..2 {
            flat.racks.push(
                serde_json::from_value(json!({
                    "id": format!("mids[{ordinal}]/m"),
                    "row": format!("mids[{ordinal}]/m/pods[0]/p/leaf"),
                    "rack_type": "test"
                }))
                .unwrap(),
            );
        }
        let expected = root_flat::flat_verdict(&flat).root.unwrap_err();
        assert!(expected.contains(
            "rack 'mids[0]/m' names typed Switch node 'mids[0]/m/pods[0]/p/leaf' as its physical row"
        ));

        for (mut damaged, explicit_count) in [(model.clone(), 0), (explicit_pod_hierarchy(model, &compiled.fabric), 8)] {
        damaged.present.insert(Table::Racks);
        damaged.rows.insert(
            RowKey {
                term: mid,
                table: Table::Racks,
                key: "0000000000".to_owned(),
            },
            json!({
                "id": REL.to_string(),
                "row": format!("{REL}/pods[0]/p/leaf"),
                "rack_type": "test"
            }),
        );
        root_checks::reset_trips();
        let units = root_checks::root_units(cx, &damaged).map_err(|e| format!("{e:#}"))?;
        let error = root_checks::root_obligations_with(cx, &damaged, &units, false).unwrap_err();
        assert_eq!(format!("{error:#}"), expected);
        assert_eq!(root_checks::trips().root_hierarchy_rows, explicit_count);
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn root_units_keep_authored_topology_scopes() {
    let source = nested_pods(2, 2);
    let path = source.path().join("design.v");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(
        path,
        text.replacen(
            "module pod;",
            "(* rt_spec = \"configured.showcase.alps.group.v1\" *) module pod;",
            1,
        ),
    )
    .unwrap();
    fs::copy(
        root().join("specifications/configured/showcase-alps.json"),
        source.path().join("alps.json"),
    )
    .unwrap();
    edit_json(source.path(), "design.json", |manifest| {
        manifest["specifications"]
            .as_array_mut()
            .unwrap()
            .push(json!("alps.json"));
    });
    fs::write(
        source.path().join("constraints.tcl"),
        "current_block pod {\n\
         create_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS [get_pins s/uplink] [get_domains fabric]\n}\n",
    )
    .unwrap();
    root_flat::with_both(&source.path().join("design.json"), |compiled, cx, model| {
        assert_eq!(compiled.fabric.topology_scopes.len(), 4);
        assert!(compiled
            .fabric
            .topology_scopes
            .contains_key("mids[1]/m/pods[1]/p"));
        root_checks::reset_trips();
        root_law::check("scoped pods", cx, model, &compiled.fabric)?;
        assert!(root_checks::trips().scope_role_nodes > 0);

        let mut flat_missing = compiled.fabric.clone();
        flat_missing.topology_scopes.clear();
        let expected = root_flat::flat_verdict(&flat_missing).root.unwrap_err();
        assert!(
            expected.contains("physical-row-topology-scope"),
            "{expected}"
        );
        let mut missing = model.clone();
        missing
            .rows
            .retain(|key, _| key.table != Table::TopologyScopes);
        assert_eq!(root_flat::composed(cx, &missing).root.err(), Some(expected));
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_first_cable_path_folds_repeated_scopes() {
    let mut visits = Vec::new();
    for (mids, pods) in [(3, 3), (6, 6)] {
        let source = nested_pods(mids, pods);
        let work =
            root_flat::with_both(&source.path().join("design.json"), |compiled, cx, model| {
                let flat = fabric_model::cable_reach::two_ended_cables(&compiled.fabric).unwrap();
                assert_eq!(flat.len(), (mids * pods) as usize);
                assert_eq!(flat[0].id, "mids[0]/m/pods[0]/p/cable");
                root_checks::reset_trips();
                let stats = root_checks::cable_reach_counts(cx, model).unwrap();
                assert_eq!(stats.connectors, u128::from(mids * pods) * 2);
                assert_eq!(stats.first_cable.as_deref(), Some(flat[0].id));
                let visited = root_checks::trips().cable_path_terms;
                assert_eq!(visited, cx.ids().len() as u64);
                eprintln!(
                    "first cable witness folded {visited} terms for {} cables",
                    mids * pods
                );
                Ok(visited)
            })
            .unwrap();
        visits.push(work);
    }
    assert_eq!(
        visits[0], visits[1],
        "one visit per term, regardless of placements: {visits:?}"
    );
}

#[test]
fn a_hall_frame_does_not_locate_a_rack_without_its_own_frame() {
    let stage = tempfile::tempdir().unwrap();
    let source = root().join("examples/designs/site-to-die");
    for file in [
        "design.v",
        "design.json",
        "connectors.json",
        "site-and-network.json",
        "package.json",
        "power.json",
        "recovery.json",
        "vendor/st-package-pins.csv",
        "rtl/st_core.v",
    ] {
        let path = stage.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(source.join(file), path).unwrap();
    }
    let authored = fs::read_to_string(source.join("constraints.tcl")).unwrap();
    let old = "    set_property RT_POSITION_MM [list [expr {$r*800}] 0 0] $rack";
    assert_eq!(authored.matches(old).count(), 1);
    let new = "    if {$r == 0} {set_property RT_POSITION_MM {0 0 0} $rack}";
    fs::write(
        stage.path().join("constraints.tcl"),
        format!(
            "set_property RT_POSITION_MM {{100 0 0}} [get_cells SITE/hall]\n{}",
            authored.replace(old, new)
        ),
    )
    .unwrap();
    root_flat::with_both(&stage.path().join("design.json"), |compiled, cx, model| {
        let flat = compiled
            .fabric
            .racks
            .iter()
            .filter(|rack| {
                rack.envelope_mm.is_some()
                    && (rack.position_3d.is_some() || rack.orientation.is_some())
            })
            .count() as u128;
        assert_eq!(flat, 1);
        assert_eq!(
            root_checks::cable_reach_counts(cx, model)
                .unwrap()
                .located_racks,
            flat
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn ranked_placement_counts_include_physical_devices_at_both_widths() {
    for width in [4, 40] {
        let dir = nested_pods(4, width);
        root_flat::with_both(&dir.path().join("design.json"), |compiled, cx, model| {
            let expected = root_law::flat_placement_counts(&compiled.fabric);
            assert_eq!(expected, (u128::from(8 * width), 0));
            let historical = explicit_pod_hierarchy(model, &compiled.fabric);
            for representation in [model, &historical] {
                let (counts, work) =
                    root_checks::placement_counts_with_work(cx, representation).unwrap();
                assert_eq!((counts.top_level_devices, counts.placed), expected);
                assert_eq!(work, 6);
            }
            Ok(())
        })
        .unwrap();
    }
}

fn mixed_rack_coverage_ladder(width: u32) -> tempfile::TempDir {
    let dir = nested_pods(1, 1);
    let source = dir.path().join("design.v");
    let site_catalog: Value = serde_json::from_slice(
        &fs::read(root().join("specifications/configured/cutsheet-sample-infer.json")).unwrap(),
    )
    .unwrap();
    let catalog = dir.path().join("illustrative.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    specs["components"].as_array_mut().unwrap().push(
        site_catalog["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["kind"] == "datacenter")
            .unwrap()
            .clone(),
    );
    fs::write(&catalog, serde_json::to_vec(&specs).unwrap()).unwrap();
    fs::write(
        &source,
        r#"
(* rt_spec = "illustrative.rack42.v1" *)
module enclosure(inout wire a,b);
    rt_server placed(.uplink(a));
    rt_server free_host(.uplink(b));
endmodule
module pair;
    wire a,b;
    wire [15:0] p;
    enclosure rack(.a(a),.b(b));
    rt_leaf16 outside(.p(p));
    rt_fiber #(.LENGTH_MM(1000)) one(.a(a),.b(p[0]));
    rt_fiber #(.LENGTH_MM(1000)) two(.a(b),.b(p[1]));
endmodule
(* rt_spec = "configured.cutsheet_infer.datacenter.v1" *)
module site;
    genvar i;
    generate for(i=0;i<12;i=i+1) begin: g
        pair unit();
    end endgenerate
endmodule
module design; site site(); endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        r#"current_block enclosure {
 set_property RT_RACK_U 1 [get_cells placed]
}
current_block enclosure {
    create_network_domain local
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins placed/uplink] [get_pins free_host/uplink]] [get_domains local]
}
"#,
    )
    .unwrap();
    let text = fs::read_to_string(&source)
        .unwrap()
        .replace("i<12", &format!("i<{width}"));
    fs::write(source, text).unwrap();
    dir
}

#[test]
fn ranked_placement_summary_preserves_mixed_rack_witnesses_after_reopen() {
    use fabric_engine::{build::design_rows, model_store};
    let dir = mixed_rack_coverage_ladder(12);
    let source = dir.path().join("design.v");
    let expected = root_flat::with_both(&source, |compiled, cx, model| {
        let ranked = fabric_engine::build::rack_hierarchy::RackHierarchy::from_model(model)
            .unwrap()
            .unwrap();
        assert_eq!(ranked.len(), 24);
        let expected = fabric_verify::placement_diagnostics::summarize_rack_placement_coverage(
            &compiled.fabric,
        );
        assert_eq!((expected.placed, expected.unplaced_total), (12, 24));
        assert!(expected.unplaced_sample.iter().any(|w| w.rack.is_some()));
        assert!(expected.unplaced_sample.iter().any(|w| w.rack.is_none()));
        assert_eq!(
            design_rows::design_rows(cx, model)
                .unwrap()
                .placement
                .unwrap(),
            expected
        );
        Ok(expected)
    })
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&source, archive.path(), Default::default(), false)
        .unwrap();
    drop(dir);
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let reopened = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        design_rows::saved_placement_row(&reopened)
            .unwrap()
            .unwrap(),
        expected
    );
}

fn repeated_rack_locations(width: u32, script: &str) -> tempfile::TempDir {
    let dir = nested_pods(1, 1);
    let catalog = dir.path().join("illustrative.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    let site: Value = serde_json::from_slice(
        &fs::read(root().join("examples/designs/site-to-die/site-and-network.json")).unwrap(),
    )
    .unwrap();
    specs["components"].as_array_mut().unwrap().extend(
        site["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| {
                matches!(
                    s["kind"].as_str(),
                    Some("datacenter" | "hall" | "row" | "rack")
                )
            })
            .cloned(),
    );
    fs::write(catalog, serde_json::to_vec(&specs).unwrap()).unwrap();
    let hdl = r#"
(* rt_spec = "site-to-die.rack.v1" *)
module enclosure;
    wire a;
    wire [15:0] p;
    rt_server host(.uplink(a));
    rt_leaf16 leaf(.p(p));
    rt_fiber #(.LENGTH_MM(1000)) cable(.a(a),.b(p[0]));
endmodule
module unit; enclosure rack(); endmodule
(* rt_spec = "site-to-die.row.v1" *)
module row;
    genvar i;
    generate for(i=0;i<WIDTH;i=i+1) begin:g unit u(); end endgenerate
endmodule
(* rt_spec = "site-to-die.hall.v1" *) module hall; row row0(); endmodule
(* rt_spec = "site-to-die.site.v1" *) module site; hall hall0(); endmodule
module design; site site(); endmodule
"#;
    fs::write(
        dir.path().join("design.v"),
        hdl.replace("WIDTH", &width.to_string()),
    )
    .unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

#[test]
fn repeated_rack_locations_count_equal_child_states_once() {
    let every = "current_block unit {\n set_property RT_POSITION_MM {0 0 0} [get_cells rack]\n}\n";
    let one =
        "current_block row {\n set_property RT_POSITION_MM {0 0 0} [get_cells {g[1]/u/rack}]\n}\n";
    for (script, expected) in [("", [0, 0]), (every, [4, 40]), (one, [1, 1])] {
        let mut work = Vec::new();
        for (width, expected) in [4, 40].into_iter().zip(expected) {
            let dir = repeated_rack_locations(width, script);
            root_flat::with_both(&dir.path().join("design.v"), |compiled,cx,model| {
                let flat=compiled.fabric.racks.iter().filter(|r| r.envelope_mm.is_some() && (r.position_3d.is_some() || r.orientation.is_some())).count() as u128;
                assert_eq!(flat,expected);
                root_checks::reset_trips();
                let count=root_checks::cable_reach_counts(cx,model).unwrap().located_racks;
                assert_eq!(count,flat);
                let transitions=root_checks::trips().rack_location_transitions;
                assert!(transitions>0);
                eprintln!("LOCATED width={width} independent={flat} counted={count} transitions={transitions}");
                work.push(transitions);
                Ok(())
            }).unwrap();
        }
        assert_eq!(work[0], work[1]);
    }
}

#[test]
fn root_units_project_only_the_overrides_on_their_representative_chains() {
    let script = r#"
current_block unit {
    set_property RT_RACK_U 1 [get_cells a/host]
    set_property RT_RACK_U 2 [get_cells rack/host]
    set_property RT_RACK_U 12 [get_cells a/leaf]
    set_property RT_RACK_U 12 [get_cells rack/leaf]
}
"#;
    let mut work = Vec::new();
    for width in [4, 40] {
        let project = repeated_rack_locations(width, script);
        let original = "module unit; enclosure rack(); endmodule";
        replace_in(
            project.path(),
            "design.v",
            original,
            "module unit; enclosure a(); enclosure rack(); endmodule",
        );
        root_flat::with_both(&project.path().join("design.v"), |compiled, cx, model| {
            let expected = root_flat::flat_verdict(&compiled.fabric);
            assert!(expected.root.is_ok() && expected.invariants.is_empty());
            let retained = model.context_overrides.len();
            assert!(
                retained > 0,
                "fixture must exercise a real context override"
            );
            let all = model.listed_overrides().unwrap();
            assert_eq!(all.len(), retained * width as usize);
            let starts = &compiled.fabric.device_rack_placements;
            assert_eq!(starts["site/hall0/row0/g[0]/u/a/host"].start_u, 1);
            assert_eq!(starts["site/hall0/row0/g[0]/u/rack/host"].start_u, 2);

            root_checks::reset_trips();
            let units = root_checks::root_units(cx, model).unwrap();
            let obligations = root_checks::root_obligations_with(cx, model, &units, false).unwrap();
            let invariants = root_checks::invariant_rows_with(cx, model, &units, false).unwrap();
            assert_eq!(obligations.obligations.len(), 14);
            assert!(invariants
                .iter()
                .all(|(_, outcome)| *outcome == Outcome::Passed));
            let trips = root_checks::trips();
            eprintln!(
                "OVERRIDES width={width} retained={retained} flat={} trips={trips:?}",
                all.len()
            );
            work.push(trips.unit_override_placements);

            let over = &model.context_overrides[0];
            let base = model.terms[&over.term].variant_of.unwrap_or(over.term);
            let first = units
                .placements()
                .into_iter()
                .find_map(|(term, path)| (term == base).then_some(path))
                .expect("the real overridden rack term has a representative");
            let chain = model.chain_of_path(first).unwrap();
            let (_, context) = model.context_of_chain(&chain).unwrap();

            let mut malformed = model.clone();
            malformed.context_overrides[0].context = context;
            malformed.context_overrides[0].pointer = "/bad-root-override".to_owned();
            let error = root_checks::root_units(cx, &malformed).err().unwrap();
            assert!(
                format!("{error:#}")
                    .contains("override pointer /bad-root-override is not in the row"),
                "{error:#}"
            );

            let modern = &malformed.context_overrides[0];
            malformed
                .placement_overrides
                .push(fabric_model::normalized::PlacementOverride {
                    placement: first.to_owned(),
                    table: modern.table,
                    key: modern.key.clone(),
                    pointer: "/bad-legacy-root-override".to_owned(),
                    kind: modern.kind,
                    value: modern.value.clone(),
                });
            let error = root_checks::root_units(cx, &malformed).err().unwrap();
            assert!(
                format!("{error:#}")
                    .contains("override pointer /bad-legacy-root-override is not in the row"),
                "{error:#}"
            );

            malformed.context_overrides[0].context = u32::MAX;
            let error = root_checks::root_units(cx, &malformed).err().unwrap();
            assert_eq!(
                error.to_string(),
                format!("no variant {} of term {}", u32::MAX, base.0)
            );
            let mut malformed = model.clone();
            let context = malformed.context_overrides[0].context as usize;
            let parent = &mut malformed.contexts.terms[base.0 as usize][context].edges[0];
            parent.parent_context = u32::MAX;
            let parent_term = parent.parent_term;
            let error = root_checks::root_units(cx, &malformed).err().unwrap();
            assert_eq!(
                error.to_string(),
                format!("no variant {} of term {}", u32::MAX, parent_term)
            );
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(
        work[0], work[1],
        "only representative placements may be rendered"
    );
}

#[test]
fn source_and_saved_coverage_skip_equivalent_state_transitions() {
    use fabric_engine::{build::design_rows, model_store};
    let mut measures = Vec::new();
    for mixed in [false, true] {
        let mut samples = Vec::new();
        for width in [64, 128] {
            let dir = if mixed {
                mixed_rack_coverage_ladder(width)
            } else {
                nested_pods(4, width)
            };
            let source = dir.path().join("design.v");
            let (expected, source_count) = root_flat::with_both(&source, |compiled, cx, model| {
                let expected =
                    fabric_verify::placement_diagnostics::summarize_rack_placement_coverage(
                        &compiled.fabric,
                    );
                root_checks::reset_trips();
                let counts = root_checks::placement_counts(cx, model).unwrap();
                assert_eq!(
                    counts.top_level_devices,
                    (expected.placed + expected.unplaced_total) as u128
                );
                assert_eq!(counts.placed, expected.placed as u128);
                Ok((expected, root_checks::trips().coverage_transitions))
            })
            .unwrap();
            let archive = tempfile::tempdir().unwrap();
            let reopened = match model_store::physical::build_archive(
                &source,
                archive.path(),
                Default::default(),
                false,
            ) {
                Ok(_) => {
                    drop(dir);
                    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
                    model_store::physical::load_primary(&db).unwrap()
                }
                Err(err) => {
                    let failed = err
                        .downcast::<model_store::physical::FailedChecks>()
                        .unwrap();
                    assert!(failed.violations.is_empty(), "{:?}", failed.violations);
                    let s = root_flat::with_both(&source, |_, cx, model| {
                        let mut s = model_store::StoredModel::new(model.clone()).unwrap();
                        s.bindings = fabric_engine::build::term_build::term_bindings(cx).unwrap();
                        Ok(s)
                    })
                    .unwrap();
                    drop(dir);
                    s
                }
            };
            root_checks::reset_trips();
            let saved = design_rows::saved_placement_row(&reopened)
                .unwrap()
                .unwrap();
            assert_eq!(
                (saved.placed, saved.unplaced_total),
                (expected.placed, expected.unplaced_total)
            );
            if mixed {
                assert_eq!(saved.unplaced_sample.len(), 100);
                assert_eq!(saved, expected);
            } else {
                assert_eq!(saved.placed, 0);
            }
            let work = root_checks::trips();
            assert_eq!(source_count, work.coverage_transitions);
            assert!(work.coverage_transitions > 0 && work.coverage_local_cells >= u64::from(width));
            assert_eq!(work.coverage_sample_steps > 0, mixed);
            eprintln!("COVER_STATES width={width} mixed={mixed} devices={} placed={} source={source_count} saved={} local_cell_rows={} named_steps={} witnesses={}",
                saved.placed + saved.unplaced_total, saved.placed, work.coverage_transitions,
                work.coverage_local_cells, work.coverage_sample_steps, saved.unplaced_sample.len());
            samples.push((
                source_count,
                work.coverage_transitions,
                work.coverage_sample_steps,
            ));
        }
        measures.push(samples);
    }
    for samples in measures {
        assert_eq!(
            samples[0], samples[1],
            "same coverage states and bounded sample"
        );
    }
}

fn covered_rack_prefix(width: u32, sparse: bool) -> tempfile::TempDir {
    let dir = mixed_rack_coverage_ladder(width);
    let path = dir.path().join("design.v");
    let source = fs::read_to_string(&path).unwrap();
    let cut = r#"(* rt_spec = "configured.cutsheet_infer.datacenter.v1" *)
module site;"#;
    let cover = r#"
(* rt_spec = "illustrative.rack42.v1" *)
module covered_rack;
    wire a,b;
    wire [15:0] p;
    rt_server host(.uplink(a));
    rt_server peer(.uplink(b));
    rt_leaf16 leaf(.p(p));
    rt_fiber #(.LENGTH_MM(1000)) one(.a(a),.b(p[0]));
    rt_fiber #(.LENGTH_MM(1000)) two(.a(b),.b(p[1]));
endmodule
module covered_unit; covered_rack rack(); endmodule
(* rt_spec = "configured.cutsheet_infer.datacenter.v1" *)
module site;
    pair z_suffix();
"#;
    assert_eq!(source.matches(cut).count(), 1);
    let children = if sparse {
        format!(
            r#"if (i == 2 || i == 10 || i == {width}) begin: pick
            pair unit();
        end else begin: pick
            covered_unit unit();
        end"#
        )
    } else {
        "covered_unit unit();".to_owned()
    };
    let source = source
        .replace(cut, cover)
        .replace("pair unit();", &children);
    let source = source.replace("    pair z_suffix();\n", "");
    let source = if sparse {
        source.replace(&format!("i<{width}"), &format!("i<{}", width + 1))
    } else {
        source.replace(
            "    end endgenerate\nendmodule\nmodule design;",
            "    end endgenerate\n    generate if (1) begin: z_tail\n        pair unit();\n    end endgenerate\nendmodule\nmodule design;",
        )
    };
    fs::write(path, source).unwrap();
    let path = dir.path().join("constraints.tcl");
    let mut clauses = fs::read_to_string(&path).unwrap();
    clauses.push_str(r#"
current_block covered_rack {
    set_property RT_RACK_U 1 [get_cells host]
    set_property RT_RACK_U 6 [get_cells peer]
    set_property RT_RACK_U 12 [get_cells leaf]
    create_network_domain local
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins host/uplink] [get_pins peer/uplink]] [get_domains local]
}
"#);
    fs::write(path, clauses).unwrap();
    dir
}

#[test]
fn source_and_saved_witnesses_skip_the_full_ranked_prefix() {
    use fabric_engine::{build::design_rows, model_store};
    let mut visits = Vec::new();
    for (width, sparse) in [(64, false), (128, false), (64, true)] {
        let dir = covered_rack_prefix(width, sparse);
        let source = dir.path().join("design.v");
        let (expected, source_steps) = root_flat::with_both(&source, |compiled, cx, model| {
            let ranked = fabric_engine::build::rack_hierarchy::RackHierarchy::from_model(model)
                .unwrap()
                .expect("the fixture uses the ranked physical hierarchy");
            assert_eq!(ranked.len(), width as usize + if sparse { 4 } else { 2 });
            let mut names = Vec::new();
            if sparse {
                let cells = model.cells_of(ranked.owner());
                let slot_of = |name: &str| cells.iter().position(|cell| cell.name == name).unwrap();
                assert!(slot_of("g[10]/pick/unit") < slot_of("g[2]/pick/unit"));
                for index in [2, 10] {
                    let base = format!("site/g[{index}]/pick/unit");
                    names.extend([
                        (format!("{base}/outside"), None),
                        (
                            format!("{base}/rack/free_host"),
                            Some(format!("{base}/rack")),
                        ),
                    ]);
                }
            }
            let tail = if sparse {
                format!("site/g[{width}]/pick/unit")
            } else {
                "site/z_tail/unit".to_owned()
            };
            if !sparse {
                assert_eq!(ranked.at(0).unwrap().path, "site/g[0]/unit/rack");
                assert_eq!(
                    ranked.at(width as usize - 1).unwrap().path,
                    format!("site/g[{}]/unit/rack", width - 1)
                );
                assert_eq!(
                    ranked.at(width as usize).unwrap().path,
                    format!("{tail}/outside")
                );
            }
            names.extend([
                (format!("{tail}/outside"), None),
                (
                    format!("{tail}/rack/free_host"),
                    Some(format!("{tail}/rack")),
                ),
            ]);
            let expected = fabric_verify::placement_diagnostics::summarize_rack_placement_coverage(
                &compiled.fabric,
            );
            assert_eq!(
                expected.placed,
                3 * width as usize + 1 - if sparse { 4 } else { 0 }
            );
            assert_eq!(expected.unplaced_total, names.len());
            assert_eq!(
                expected
                    .unplaced_sample
                    .iter()
                    .map(|w| (w.path.clone(), w.rack.clone()))
                    .collect::<Vec<_>>(),
                names,
            );
            root_checks::reset_trips();
            let row = design_rows::design_rows(cx, model)
                .unwrap()
                .placement
                .unwrap();
            assert_eq!(row, expected);
            Ok((expected, root_checks::trips().coverage_sample_steps))
        })
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        let reopened = match model_store::physical::build_archive(
            &source,
            archive.path(),
            Default::default(),
            false,
        ) {
            Ok(_) => {
                drop(dir);
                let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
                model_store::physical::load_primary(&db).unwrap()
            }
            Err(err) => {
                let failed = err
                    .downcast::<model_store::physical::FailedChecks>()
                    .unwrap();
                assert!(failed.violations.is_empty(), "{:?}", failed.violations);
                let s = root_flat::with_both(&source, |_, cx, model| {
                    let mut s = model_store::StoredModel::new(model.clone()).unwrap();
                    s.bindings = fabric_engine::build::term_build::term_bindings(cx).unwrap();
                    Ok(s)
                })
                .unwrap();
                drop(dir);
                s
            }
        };
        root_checks::reset_trips();
        assert_eq!(
            design_rows::saved_placement_row(&reopened)
                .unwrap()
                .unwrap(),
            expected,
        );
        let work = root_checks::trips();
        let saved_steps = work.coverage_sample_steps;
        assert_eq!(source_steps, saved_steps);
        eprintln!(
            "COVER_PREFIX width={width} sparse={sparse} placed={} unplaced={} source={source_steps} saved={saved_steps} local_cell_rows={} ranked_slots={}",
            expected.placed, expected.unplaced_total, work.coverage_local_cells, work.coverage_rank_slots
        );
        if !sparse {
            visits.push((source_steps, saved_steps));
        }
    }
    assert_eq!(visits[0], visits[1], "same unresolved ranked child states");
}

/// The stock lane-shuffle has two live downlinks of every physical leaf.
#[path = "support/switch_domain_members.rs"]
mod switch_domain_fixture;

fn switch_domain_members(width: u32, partial: bool) -> tempfile::TempDir {
    switch_domain_fixture::switch_domain_members(&root(), width, partial)
}

#[test]
fn root_switch_members_hold_as_grouped_port_runs() {
    let mut work = Vec::new();
    for width in [2, 8] {
        let dir = switch_domain_members(width, false);
        let expected =
            root_flat::with_both(&dir.path().join("design.json"), |compiled, cx, model| {
                let flat = root_flat::flat_verdict(&compiled.fabric);
                assert!(flat.root.is_ok() && flat.invariants.is_empty());
                let domains = &compiled.fabric.required_reachability_domains;
                assert_eq!(domains.len(), 1);
                let (_, members) = domains.iter().next().unwrap();
                assert_eq!(members.len(), 16 + width as usize);
                assert_eq!(
                    members
                        .iter()
                        .filter(|member| member.ends_with("leaf/d0"))
                        .map(String::as_str)
                        .collect::<Vec<_>>(),
                    (0..width)
                        .map(|leaf| format!("plane/leaves[{leaf}]/leaf/d0"))
                        .collect::<Vec<_>>()
                );
                use fabric_engine::build::whole_model_checks as checks;
                assert_eq!(checks::required_domain_held_runs(cx, model).unwrap(), 2);
                let lowered = checks::lowered_members_work(cx, model).unwrap();
                let full = checks::required_domains_work(cx, model).unwrap();
                eprintln!("SWITCH-DOMAIN width={width} lowered={lowered} required={full}");
                work.push((lowered, full));
                Ok(domains.clone())
            })
            .unwrap();
        let out = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.json"),
            out.path(),
            Default::default(),
            false,
        )
        .unwrap();
        dir.close().unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(out.path()).unwrap();
        let reopened = fabric_engine::model_store::physical::load_primary(&db).unwrap();
        let oracle = reopened.flat_view().unwrap();
        assert_eq!(oracle.fabric.required_reachability_domains, expected);
    }
    assert_eq!(
        work[0], work[1],
        "work follows the two retained member boxes"
    );
}

#[test]
fn root_mixed_switch_wiring_retains_the_first_unlowered_port() {
    let valid = switch_domain_members(2, true);
    let design = valid.path().join("design.json");
    root_flat::with_both(&design, |compiled, cx, model| {
        assert_eq!(
            compiled
                .fabric
                .required_reachability_domains
                .values()
                .next()
                .unwrap()
                .len(),
            17
        );
        assert!(root_flat::flat_verdict(&compiled.fabric).root.is_ok());
        assert_eq!(
            root_checks::root_obligations(cx, model)
                .unwrap()
                .obligations
                .len(),
            14
        );
        // The root domain is valid. The degree report has its own separate
        // unsupported partial-lane shape (RT-ARCH-1790).
        Ok(())
    })
    .unwrap();

    let invalid = switch_domain_members(8, true);
    let design = invalid.path().join("design.json");
    let out = tempfile::tempdir().unwrap();
    let term = fabric_engine::model_store::physical::build_archive(
        &design,
        out.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("one typed lane cannot stand in for the unwired sibling");
    let term = format!("{term:#}");
    assert!(term.contains("plane/leaves[7]/leaf/down[0]"), "{term}");
}

#[test]
fn locally_closed_switch_ports_hold_with_an_idle_sibling_of_the_same_type() {
    let mut work = Vec::new();
    for width in [2, 8] {
        let dir = switch_domain_members(width, false);
        replace_in(
            dir.path(),
            "design.v",
            "    ls8_plane plane();",
            "    ls8_plane plane();\n    ls8_leaf standby();",
        );
        root_flat::with_both(&dir.path().join("design.json"), |compiled, cx, model| {
            assert!(root_flat::flat_verdict(&compiled.fabric).root.is_ok());
            let members = compiled
                .fabric
                .required_reachability_domains
                .values()
                .next()
                .unwrap();
            assert_eq!(members.len(), 16 + width as usize);
            assert_eq!(
                members
                    .iter()
                    .filter(|pin| pin.ends_with("/leaf/d0"))
                    .cloned()
                    .collect::<Vec<_>>(),
                (0..width)
                    .map(|leaf| format!("plane/leaves[{leaf}]/leaf/d0"))
                    .collect::<Vec<_>>(),
            );
            assert!(compiled
                .fabric
                .all_switches()
                .any(|switch| switch.path == "standby"));
            let wired = compiled
                .fabric
                .connections
                .iter()
                .flat_map(|c| [&c.src_path, &c.dst_path])
                .collect::<std::collections::HashSet<_>>();
            assert!(members.iter().all(|pin| wired.contains(pin)));
            assert!(!wired.iter().any(|pin| pin.starts_with("standby/")));
            use fabric_engine::build::whole_model_checks as checks;
            assert_eq!(checks::required_domain_held_runs(cx, model).unwrap(), 2);
            let lowered = checks::lowered_members_work(cx, model).unwrap();
            eprintln!("LOCAL-SWITCH-DOMAIN width={width} lowered={lowered}");
            work.push(lowered);
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(
        work[0], work[1],
        "the closed local routes prove both typed boxes"
    );
}

#[test]
fn moving_a_closed_switch_lane_outside_the_domain_does_not_replace_its_member() {
    let dir = switch_domain_members(8, true);
    replace_in(
        dir.path(),
        "design.v",
        "    ls8_plane plane();",
        r#"    ls8_plane plane();
    wire extra;
    wire [1:0] down;
    ls8_leaf standby(.down(down));
    ls8_computer standby_node(.nic(extra));
    ls8_fiber #(.LENGTH_MM(3000)) standby_link(.a(extra),.b(down[0]));"#,
    );
    let design = dir.path().join("design.json");
    let out = tempfile::tempdir().unwrap();
    let term = fabric_engine::model_store::physical::build_archive(
        &design,
        out.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("the whole-design count cannot replace a selected port");
    let term = format!("{term:#}");
    assert!(term.contains("plane/leaves[7]/leaf/down[0]"), "{term}");
}

#[test]
fn partly_cabled_switch_slots_keep_the_independent_degree_witnesses() {
    let dir = switch_domain_members(2, true);
    let source = dir.path().join("design.json");
    root_flat::with_both(&source, |expanded, cx, model| {
        let scope = fabric_engine::native_reachability_scope_contract(&expanded.fabric).unwrap();
        let (graph, _owner) =
            fabric_verify::generators::build_graph_from_def_with_scope(&expanded.fabric, scope)
                .unwrap();
        let expected = fabric_validate::graph::summarize_uniform_degree(&graph);
        let actual = fabric_engine::build::design_rows::design_rows(cx, model)
            .unwrap()
            .degree;
        assert_eq!(actual, Ok(expected));
        Ok(())
    })
    .unwrap();
}

#[test]
fn an_empty_rack_has_one_identity_in_typed_and_selected_row_scopes() {
    use fabric_engine::build::{expand::expand_rows, root_checks};
    use fabric_model::normalized::{RowKey, Table};

    for (scope, target, row) in [
        ("typed", "DC/HALL/ROW_0/SPARE", Some("DC/HALL/ROW_0")),
        ("selected", "DC/HALL/ROW_0/SPARE", Some("DC/HALL/ROW_0")),
        ("outside", "DC/HALL/SPARE", None),
    ] {
        let dir = staged(PANEL_RACKS, |dir| {
            let design = dir.join("design.v");
            let mut hdl = fs::read_to_string(&design).unwrap();
            if scope == "outside" {
                hdl = hdl.replace("module pr_hall;", "module pr_hall; pr_empty_rack SPARE();");
            } else {
                hdl = hdl.replace(
                    "pr_dst_rack DST_RACK(.p(u));",
                    "pr_dst_rack DST_RACK(.p(u)); pr_empty_rack SPARE();",
                );
            }
            if scope == "selected" {
                hdl = hdl.replace("(* rt_spec=\"pr.row.v1\" *) module pr_row", "module pr_row");
            }
            hdl += "\n(* rt_spec=\"pr.src_rack.v1\" *) module pr_empty_rack; endmodule\n";
            fs::write(design, hdl).unwrap();
            let source = dir.join("constraints.tcl");
            let mut script = fs::read_to_string(&source).unwrap();
            script += &format!("\nset_property RT_POSITION_MM {{2500 0 0}} [get_cells {target}]\n");
            if scope == "selected" {
                script += &format!("set_property RT_ROW [get_cells $row] [get_cells {target}]\n");
            }
            fs::write(source, script).unwrap();
        });
        let entry = dir.path().join("design.json");
        root_flat::with_both(&entry, |independent, cx, model| {
            let reference = &independent.fabric.racks;
            assert_eq!(reference.len(), 3, "{scope}");
            let spare = reference.iter().find(|rack| rack.id == target).unwrap();
            assert_eq!(spare.row.as_deref(), row, "{scope}");
            assert_eq!(spare.position_3d.as_ref().unwrap().x, 2.5);
            assert!(root_flat::flat_verdict(&independent.fabric).root.is_ok());
            root_checks::root_obligations(cx, model)
                .map_err(|error| format!("{scope}: {error:#}"))?;
            let normalized = expand_rows(model).map_err(|error| format!("{error:#}"))?;
            assert_eq!(
                serde_json::to_value(normalized.racks).unwrap(),
                serde_json::to_value(reference).unwrap(),
                "{scope}"
            );
            if scope == "typed" {
                let (key, rack) = model
                    .rows
                    .iter()
                    .find(|(key, rack)| {
                        key.table == Table::Racks
                            && rack["id"].as_str().is_some_and(|id| id.ends_with("/SPARE"))
                    })
                    .unwrap();
                let mut duplicate = model.clone();
                duplicate.rows.insert(
                    RowKey {
                        key: "0000009999".to_owned(),
                        ..key.clone()
                    },
                    rack.clone(),
                );
                let error = root_checks::root_obligations(cx, &duplicate)
                    .err()
                    .expect("duplicate rack still violates root identity");
                let words = format!("{error:#}");
                assert!(
                    words.contains("unique-identities")
                        && words.contains("duplicate semantic identity \"DC/HALL/ROW_0/SPARE\""),
                    "{words}"
                );
            }
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn root_obligations_compose_and_refuse_mixed_child_switch_without_placement_walks() {
    use fabric_engine::build::domains::legacy_claims_built;

    let stage_case = |hdl: &str, tcl: &str| {
        let dir = tempfile::tempdir().unwrap();
        let source =
            json!({"title": "RT-ARCH-1044 root fixture", "reference": "fixture", "revision": "1"});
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
        let jtag_modes = json!([{
            "id": "jtag",
            "protocol": "jtag",
            "rate_bps": {"literal": 10_000_000u64},
            "lanes": {"literal": 1}
        }]);
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "rc1044.tray.v1",
                    "revision": "1",
                    "kind": "tray",
                    "source": source,
                    "interfaces": {},
                    "terminals": [],
                    "modes": [],
                    "facts": {}
                },
                {
                    "id": "rc1044.node.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": source,
                    "interfaces": {"up": link_if("nic0", true), "ep": link_if("ep0", false)},
                    "terminals": [
                        {"id": "nic0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                        {"id": "ep0", "modes": ["jtag"]}
                    ],
                    "modes": [modes[0].clone(), jtag_modes[0].clone()],
                    "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
                },
                {
                    "id": "rc1044.sw.v1",
                    "revision": "1",
                    "kind": "switch",
                    "switch_tier": "leaf",
                    "source": source,
                    "interfaces": {"q": link_if("t0", false), "r": link_if("t1", false)},
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth100"], "connector": "LcDuplex"}
                    ],
                    "modes": modes,
                    "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
                },
                {
                    "id": "rc1044.fiber.v1",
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
        fs::write(dir.path().join("specs.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let design = dir.path().join("design.json");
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
        (dir, design)
    };

    // 1. Replicated exporting switch + `add_domain_ends` face: root_obligations & invariant_rows parity
    //    against root_flat, plus equal RootTrips at N=2 vs N=16.
    let mut trips_seen = Vec::new();
    for n in [2usize, 16] {
        let (_dir, design) = stage_case(
            &format!(
                r#"
(* blackbox, rt_spec = "rc1044.node.v1" *) module node(inout wire up, ep); endmodule
(* blackbox, rt_spec = "rc1044.sw.v1" *) module sw(inout wire q, r); endmodule
(* blackbox, rt_spec = "rc1044.fiber.v1" *) module fiber(inout wire a, b); endmodule
module sw_wrap(inout wire ext_q);
    wire r;
    sw s(.q(ext_q), .r(r));
endmodule
(* rt_spec = "rc1044.tray.v1" *)
module pod;
    wire n0, s0, ep;
    node n(.up(n0), .ep(ep));
    sw_wrap w(.ext_q(s0));
    fiber f(.a(n0), .b(s0));
endmodule
module design;
    genvar i;
    generate for (i = 0; i < {n}; i = i + 1) begin: pods
        pod p();
    end endgenerate
endmodule
"#
            ),
            r#"
current_block pod {
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins n/up] {*}[get_pins w/s/q]] [get_domains fabric]
    create_network_domain ext_face
    set_property RT_REACHABILITY_TERMINALS [get_pins n/ep] [get_domains ext_face]
}
"#,
        );
        let t = root_flat::with_both(&design, |compiled, cx, model| {
            let flat = root_flat::flat_verdict(&compiled.fabric);
            assert_eq!(flat.root, Ok(()));
            assert!(flat.invariants.is_empty());
            root_checks::reset_trips();
            let before_claims = legacy_claims_built();
            let obligations = root_checks::root_obligations(cx, model).unwrap();
            let invariants = root_checks::invariant_rows(cx, model).unwrap();
            assert_eq!(legacy_claims_built() - before_claims, 0);
            for (name, outcome) in obligations.obligations.iter().chain(&invariants) {
                assert!(
                    matches!(outcome, Outcome::Passed | Outcome::NotApplicable(_)),
                    "N={n}: {name} returned {outcome:?}"
                );
            }
            let trips = root_checks::trips();
            Ok((trips.units, trips.coverage_transitions, trips.unit_builds))
        })
        .unwrap();
        trips_seen.push(t);
    }
    assert_eq!(trips_seen[0], trips_seen[1]);

    // 2. Mixed child switch block: `root_obligations` returns `Outcome::Refused { step: "uncomposed", .. }`
    //    for the `required_reachability_domains` obligation across N=2 and N=16.
    for n in [2usize, 16] {
        let (_dir, design) = stage_case(
            &format!(
                r#"
(* blackbox, rt_spec = "rc1044.node.v1" *) module node(inout wire up, ep); endmodule
(* blackbox, rt_spec = "rc1044.sw.v1" *) module sw(inout wire q, r); endmodule
(* blackbox, rt_spec = "rc1044.fiber.v1" *) module fiber(inout wire a, b); endmodule
module child_pod(inout wire sw_r);
    wire n0, ep, s0;
    node n(.up(n0), .ep(ep));
    sw active(.q(s0), .r(sw_r));
    fiber f(.a(n0), .b(s0));
endmodule
module design;
    wire [15:0] ext;
    wire anchor_n, anchor_ep;
    node anchor(.up(anchor_n), .ep(anchor_ep));
    fiber f_anchor(.a(anchor_n), .b(ext[0]));
    genvar i;
    generate for (i = 0; i < {n}; i = i + 1) begin: pods
        child_pod p(.sw_r(ext[i]));
    end endgenerate
endmodule
"#
            ),
            r#"
current_block child_pod {
    create_network_domain pod_dom
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins n/up] {*}[get_pins active/r]] [get_domains pod_dom]
}
create_network_domain anchor_dom
set_property RT_REACHABILITY_TERMINALS [get_pins anchor/up] [get_domains anchor_dom]
"#,
        );
        let project = Project::load(&design).unwrap();
        let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
        let blocks = Elaborator::default()
            .elaborate_blocks(&project, &BTreeMap::new())
            .unwrap();
        let evaluated = scoped::evaluate(&project, &blocks).unwrap();
        let cx = BuildCx::new(&blocks, &registry)
            .unwrap()
            .with_scoped(&evaluated);
        let model = term_lower(&cx).unwrap();
        let report = root_checks::root_obligations(&cx, &model).unwrap();
        let domain_ob = report
            .obligations
            .iter()
            .find(|(name, _)| *name == "reachability-domains")
            .expect("reachability-domains obligation");
        assert!(
            matches!(
                domain_ob.1,
                Outcome::Refused {
                    step: "uncomposed",
                    ..
                }
            ),
            "N={n}: expected Refused(uncomposed), got {:?}",
            domain_ob.1
        );
    }
}
