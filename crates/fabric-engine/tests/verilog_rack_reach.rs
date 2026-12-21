#![cfg(feature = "verilog")]
//! RT-ARCH-754: a placed rack with authored width, depth and height bounds
//! where its equipment can be. Its `RT_POSITION_MM` is a point inside the
//! closed envelope, so every connector of its equipment lies within the
//! footprint diagonal horizontally and the full height vertically. Stock
//! below the straight-line gap between two such regions is a hard rejection
//! that names both rack positions; meeting the bound proves nothing.
//!
//! Oracle: hand-computed gaps. A 600 x 1000 mm footprint has the diagonal
//! ceil(sqrt(600^2 + 1000^2)) = 1167 mm, so two racks 10000 mm apart leave at
//! least 10000 - 2 * 1167 = 7666 mm, and 20000 mm apart leave 17666 mm.
use fabric_engine::{
    model_store::physical, verilog_constraints::ConstraintRejection,
    verilog_resolution::ResolutionFailure,
};
use fabric_model::{optical::ConstraintMode, FabricDef};
use fabric_verilog::constraint_diagnostics::ConstraintFailureClass;
use serde_json::{json, Value};
use std::{fs, path::Path};

fn copy_fixture(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog")
        .join(name);
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), dir.path().join(entry.file_name())).unwrap();
    }
    dir
}

fn edit_json(path: &Path, edit: impl FnOnce(&mut Value)) {
    let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

fn millimeters(value: u64) -> Value {
    json!({"value":{"literal":value},"unit":"millimeters"})
}

fn envelope(component: &mut Value, height: bool) {
    let facts = &mut component["facts"];
    facts["width"] = millimeters(600);
    facts["depth"] = millimeters(1000);
    if height {
        facts["height"] = millimeters(2000);
    }
}

/// panel-racks with enveloped racks, DST_RACK at `x` mm and trunk stock in mm.
fn panel_racks(x: u64, height: bool, trunk_mm: u64) -> tempfile::TempDir {
    let dir = copy_fixture("panel-racks");
    edit_json(&dir.path().join("devices.json"), |specs| {
        for component in specs["components"].as_array_mut().unwrap() {
            match component["id"].as_str().unwrap() {
                "pr.src_rack.v1" | "pr.dst_rack.v1" => envelope(component, height),
                "pr.trunk.v1" => component["facts"]["length"] = millimeters(trunk_mm),
                _ => {}
            }
        }
    });
    let path = dir.path().join("constraints.tcl");
    let script = fs::read_to_string(&path).unwrap().replace(
        "RT_POSITION_MM {1000 0 0} [get_cells $row/DST_RACK]",
        &format!("RT_POSITION_MM {{{x} 0 0}} [get_cells $row/DST_RACK]"),
    );
    fs::write(path, script).unwrap();
    dir
}

fn compile_fabric(entry: &Path) -> anyhow::Result<FabricDef> {
    let archive = tempfile::tempdir()?;
    physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    physical::load_primary(&db)?.fabric()
}

/// The hard rejection: its message and the typed clauses with source lines,
/// in source order.
fn rejection(dir: &tempfile::TempDir) -> (String, Vec<(String, String, Option<u32>)>) {
    let error = match compile_fabric(&dir.path().join("design.v")) {
        Ok(_) => panic!("stock below the rack-envelope gap must reject"),
        Err(error) => error,
    };
    let failure = error
        .downcast_ref::<ConstraintRejection>()
        .map(|failure| &failure.0)
        .or_else(|| match error.downcast_ref::<ResolutionFailure>() {
            Some(ResolutionFailure::Infeasible(candidates)) => {
                candidates[0].constraint_failure.as_ref()
            }
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!("a known geometric contradiction is a hard rejection: {error:#}")
        });
    assert_eq!(failure.class, ConstraintFailureClass::HardRequirement);
    let diagnostic = &failure.diagnostics[0];
    let mut clauses: Vec<_> = diagnostic
        .obligations
        .iter()
        .map(|o| {
            let source = &o.source_refs[0];
            (
                o.property.clone(),
                source.document.path.clone(),
                source.line,
            )
        })
        .collect();
    clauses.sort();
    (diagnostic.message.clone(), clauses)
}

fn position_clause(line: u32) -> (String, String, Option<u32>) {
    (
        "RT_POSITION_MM".to_owned(),
        "constraints.tcl".to_owned(),
        Some(line),
    )
}

#[test]
fn trunk_stock_below_the_rack_envelope_gap_rejects_naming_both_rack_positions() {
    let (message, clauses) = rejection(&panel_racks(10_000, true, 1500));
    for needle in [
        "DC/HALL/trunks[",
        "/trunk",
        "rack envelope",
        "7.667619242 m",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
    for rack in ["DC/HALL/ROW_0/SRC_RACK", "DC/HALL/ROW_0/DST_RACK"] {
        assert!(message.contains(rack), "{rack}: {message}");
    }
    assert_eq!(clauses, vec![position_clause(2), position_clause(3)]);

    // Near racks reach; the met bound is not a reach proof, so nothing else
    // changes about the compiled cables.
    let near = panel_racks(1000, true, 1500);
    let near_fabric =
        compile_fabric(&near.path().join("design.v")).unwrap_or_else(|error| panic!("{error:#}"));
    assert!(near_fabric.racks.iter().all(|r| r.envelope_mm.is_some()));
    assert!(near_fabric.connectors.iter().all(|c| c.position.is_none()));

    // Without a height there is no envelope and no claim, however far.
    let unknown = panel_racks(10_000, false, 1500);
    let unknown_fabric = compile_fabric(&unknown.path().join("design.v"))
        .unwrap_or_else(|error| panic!("{error:#}"));
    assert!(unknown_fabric.racks.iter().all(|r| r.envelope_mm.is_none()));
}

/// A rack specification with a height and no terminals: the rack is a transparent container whose
/// boundary is derived from the design's wiring.
fn plain_rack(id: &str) -> Value {
    let mut rack = json!({
        "id": id, "revision":"1", "kind":"rack",
        "source":{"title":"Explicit fixture","reference":"fixture","revision":"1"},
        "modes":[{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}}],
        "facts":{"rack_units":{"value":{"literal":42},"unit":"rack_units"}}
    });
    envelope(&mut rack, true);
    rack
}

fn racked_harness(pair_instances: Option<&str>) -> tempfile::TempDir {
    let dir = copy_fixture("cable-harness");
    let path = dir.path().join("design.v");
    let original = fs::read_to_string(&path).unwrap();
    let body_start = original.find("module design;").unwrap();
    let design = format!(
        "{}{}",
        &original[..body_start],
        r#"(* rt_spec = "fixture.leaf_rack.v1" *)
module leaf_rack(inout wire [3:0] host);
    wire [3:0] face;
    harness_leaf leaf(.f0(face));
    mpo8_lc4 harness(.a(face), .b(host));
endmodule
(* rt_spec = "fixture.host_rack.v1" *)
module host_rack(inout wire [3:0] host);
    server100 s0(.uplink(host[0]));
    server100 s1(.uplink(host[1]));
    server100 s2(.uplink(host[2]));
    server100 s3(.uplink(host[3]));
endmodule
module design;
    wire [3:0] host;
    leaf_rack A(.host(host));
    host_rack B(.host(host));
endmodule
"#,
    );
    let design = if let Some(instances) = pair_instances {
        let pair = design.replace("module design;", "module rack_pair;");
        format!("{pair}\nmodule design;\n    {instances}\nendmodule\n")
    } else {
        design
    };
    fs::write(&path, design).unwrap();
    edit_json(&dir.path().join("devices.json"), |specs| {
        let components = specs["components"].as_array_mut().unwrap();
        components.push(plain_rack("fixture.leaf_rack.v1"));
        components.push(plain_rack("fixture.host_rack.v1"));
    });
    edit_json(&dir.path().join("design.json"), |manifest| {
        manifest["constraints"] = json!(["constraints.tcl"]);
    });
    dir
}

#[test]
fn harness_length_below_the_rack_envelope_gap_rejects() {
    let dir = racked_harness(None);
    let path = dir.path().join("design.v");
    let place = |x: u64| {
        fs::write(
            dir.path().join("constraints.tcl"),
            format!("set_property RT_POSITION_MM {{0 0 0}} [get_cells A]\nset_property RT_POSITION_MM {{{x} 0 0}} [get_cells B]\n"),
        )
        .unwrap();
    };
    // Adjacent racks reach with the 3000 mm harness.
    place(2000);
    compile_fabric(&path).unwrap_or_else(|error| panic!("{error:#}"));
    place(20_000);
    let (message, clauses) = rejection(&dir);
    for needle in [
        "harness",
        "rack envelope",
        "17.667619242 m",
        "rack A ",
        "rack B ",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
    assert_eq!(clauses, vec![position_clause(1), position_clause(2)]);
    assert_eq!(compare_failed_geometry(&dir), message);
}

#[test]
fn harness_reach_distinguishes_the_world_frames_of_repeated_pairs() {
    let dir = racked_harness(Some(
        "rack_pair z_bad(); rack_pair a_good(); rack_pair b_bad();",
    ));
    let script = dir.path().join("constraints.tcl");
    fs::write(
        &script,
        "set_property RT_POSITION_MM {0 0 0} [get_cells a_good/A]\n\
         set_property RT_POSITION_MM {2000 0 0} [get_cells a_good/B]\n\
         set_property RT_POSITION_MM {10000 0 0} [get_cells b_bad/A]\n\
         set_property RT_POSITION_MM {30000 0 0} [get_cells b_bad/B]\n\
         set_property RT_POSITION_MM {11000 0 0} [get_cells z_bad/A]\n\
         set_property RT_POSITION_MM {41000 0 0} [get_cells z_bad/B]\n",
    )
    .unwrap();
    let (message, clauses) = rejection(&dir);
    assert!(
        message.contains("cable assembly b_bad/A/harness"),
        "{message}"
    );
    assert!(message.contains("17.667619242 m"), "{message}");
    assert_eq!(clauses, vec![position_clause(3), position_clause(4)]);
    assert_eq!(compare_failed_geometry(&dir), message);
}

#[test]
fn enveloped_harness_report_matches_feasible_and_partially_located_strands() {
    use fabric_analysis::cable_reach::summarize_cable_length_feasibility;
    use fabric_analysis::check_summary::CableReachSummary;
    use fabric_engine::{model_store, scoped_records::ScopedRecords};

    for both in [true, false] {
        let dir = racked_harness(Some("rack_pair pod();"));
        let mut script = "set_property RT_POSITION_MM {0 0 0} [get_cells pod/A]\n".to_owned();
        if both {
            script.push_str("set_property RT_POSITION_MM {4000 0 0} [get_cells pod/B]\n");
        }
        fs::write(dir.path().join("constraints.tcl"), script).unwrap();
        let manifest = dir.path().join("design.json");
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&manifest, archive.path(), Default::default(), false)
            .unwrap();
        dir.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let stored = model_store::physical::load_for_graph(&db).unwrap();
        let expected = summarize_cable_length_feasibility(&stored.fabric().unwrap());
        let CableReachSummary::Assessed(facts) = &expected else {
            panic!("no independent assembly assessment: {expected:?}");
        };
        assert_eq!(facts.assembly_cable_count, 1);
        assert_eq!(facts.rack_envelope_bounded, u64::from(both));
        assert_eq!(facts.unknown_geometry, u64::from(!both));
        let input = ScopedRecords::saved_located_cable_reach_input(&stored, 1)
            .unwrap()
            .expect("the saved rack and strand rows establish the cable reach");
        assert_eq!(summarize_cable_length_feasibility(&input), expected);
    }
}

#[test]
fn a_located_panel_harness_leg_rejects_even_with_an_unlocated_sibling() {
    let dir = copy_fixture("spine-lead-panel");
    let path = dir.path().join("design.v");
    let source = fs::read_to_string(&path).unwrap();
    let header = source.split("module hall;").next().unwrap();
    fs::write(
        &path,
        format!(
            "{header}{}",
            r#"module panel_rack(inout wire [1:0] pf, inout wire b, c);
    wire [1:0] pb;
    panel2 sh(.front(pf), .back(pb));
    cable_2_1x2 lead(.a(pb), .b(b), .c(c));
endmodule
(* rt_spec = "fixture.rack.v1" *)
module host_rack(inout wire f0);
    host1 spine(.f0(f0));
endmodule
(* rt_spec = "fixture.rack.v1" *)
module leaf_rack(inout wire [1:0] f0);
    host2 leaf(.f0(f0));
endmodule
module design;
    wire [1:0] pf, leaf;
    wire b, c;
    panel_rack A(.pf(pf), .b(b), .c(c));
    host_rack B(.f0(b));
    host_rack C(.f0(c));
    leaf_rack D(.f0(leaf));
    straight t(.a(leaf), .b(pf));
endmodule
"#,
        ),
    )
    .unwrap();
    edit_json(&dir.path().join("devices.json"), |specs| {
        let rack = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|part| part["id"] == "fixture.rack.v1")
            .unwrap();
        envelope(rack, true);
    });
    edit_json(&dir.path().join("design.json"), |m| {
        m["constraints"] = json!(["constraints.tcl"]);
    });
    fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_POSITION_MM {0 0 0} [get_cells A]\n\
         set_property RT_POSITION_MM {20000 0 0} [get_cells B]\n\
         set_property RT_POSITION_MM {1000 0 0} [get_cells D]\n",
    )
    .unwrap();
    let (message, clauses) = rejection(&dir);
    assert!(
        message.contains("physical reach cable assembly A/lead"),
        "{message}"
    );
    assert!(message.contains("17.667619242 m"), "{message}");
    assert_eq!(clauses, vec![position_clause(1), position_clause(2)]);
    assert_eq!(compare_failed_geometry(&dir), message);
}

#[test]
fn persisted_stock_forgery_below_the_rack_envelope_gap_rejects_on_reopen() {
    let dir = panel_racks(10_000, true, 10_000);
    let entry = dir.path().join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|error| panic!("{error:#}"));
    let sqlite_path = archive.path().join("model.sqlite");
    let tamper_db = rusqlite::Connection::open(&sqlite_path).unwrap();
    let changed = tamper_db
        .execute(
            "update component_specification set value = replace(value, '10000', '1500')",
            [],
        )
        .unwrap();
    assert!(changed > 0);
    drop(tamper_db);
    assert!(
        physical::open_sealed(&sqlite_path, &built.seal).is_err(),
        "forged SQLite stock length passed seal verification"
    );

    edit_json(&dir.path().join("devices.json"), |specs| {
        for component in specs["components"].as_array_mut().unwrap() {
            if component["id"] == "pr.trunk.v1" {
                component["facts"]["length"] = millimeters(1500);
            }
        }
    });
    let replay_dir = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &built.seal
        )
        .unwrap_err()
    );
    assert!(error.contains("rack envelope"), "{error}");
}

fn positioned_panel_racks(x: u64) -> tempfile::TempDir {
    let dir = panel_racks(1000, true, 1500);
    let path = dir.path().join("constraints.tcl");
    let mut script = fs::read_to_string(&path).unwrap();
    script.push_str(&format!(
            "set_property RT_CONNECTOR_POSITION_MM {{{x} 0 0}} [get_pins {{DC/HALL/ROW_0/DST_RACK/node0/p[0]}}]\n"
        ));
    fs::write(path, script).unwrap();
    // Connector positions are world facts: the site declares its context.
    edit_json(&dir.path().join("devices.json"), |specs| {
        for component in specs["components"].as_array_mut().unwrap() {
            if component["id"] == "pr.dc.v1" {
                component["physical_context"] = json!({
                    "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[100,10,10]}}]},
                    "pathways":[],
                    "route_policies":[]
                });
            }
        }
    });
    dir
}

/// RT-ARCH-754 review: an exact `RT_CONNECTOR_POSITION_MM` on equipment in a
/// placed, enveloped rack must lie inside that rack's region. A point outside
/// it contradicts the rack's authored position and envelope, so compile
/// rejects it naming the connector pin and the rack position clauses.
#[test]
fn connector_position_outside_its_bound_rack_envelope_rejects() {
    // The DST_RACK center (1000 mm) is inside its 1167 mm footprint radius.
    compile_fabric(&positioned_panel_racks(1000).path().join("design.v"))
        .unwrap_or_else(|error| panic!("{error:#}"));
    compare_failed_geometry(&positioned_panel_racks(50_000));
    let (message, clauses) = rejection(&positioned_panel_racks(50_000));
    for needle in ["{50000 0 0}", "outside", "DC/HALL/ROW_0/DST_RACK"] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
    assert!(
        clauses.contains(&position_clause(3))
            && clauses
                .iter()
                .any(|(property, _, _)| property == "RT_CONNECTOR_POSITION_MM"),
        "{clauses:?}"
    );
}

fn compare_failed_geometry(dir: &tempfile::TempDir) -> String {
    let design = dir.path().join("design.json");
    let archive = tempfile::tempdir().unwrap();
    let normalized =
        physical::build_archive(&design, archive.path(), ConstraintMode::Strict, false)
            .err()
            .expect("the normalized producer must reject the contradictory cable geometry");
    let actual = normalized
        .downcast_ref::<ConstraintRejection>()
        .map(|failure| &failure.0)
        .or_else(|| match normalized.downcast_ref::<ResolutionFailure>() {
            Some(ResolutionFailure::Infeasible(candidates)) => {
                candidates[0].constraint_failure.as_ref()
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected a typed geometry failure: {normalized:#}"));
    assert_eq!(actual.class, ConstraintFailureClass::HardRequirement);
    actual.diagnostics[0].message.clone()
}

#[test]
fn identical_pin_positions_respect_each_racks_own_frame() {
    let dir = positioned_panel_racks(1000);
    let hdl = dir.path().join("design.v");
    let source = fs::read_to_string(&hdl).unwrap();
    fs::write(
        &hdl,
        source.replace("pr_hall HALL();", "pr_hall HALL(); pr_hall HALL_B();"),
    )
    .unwrap();
    let path = dir.path().join("constraints.tcl");
    let source = fs::read_to_string(&path).unwrap();
    let (first, _) = source
        .rsplit_once("set_property RT_CONNECTOR_POSITION_MM")
        .unwrap();
    let other = first
        .replace("DC/HALL/", "DC/HALL_B/")
        .replace("{0 0 0}", "{10000 0 0}")
        .replace("{1000 0 0}", "{11000 0 0}");
    fs::write(&path, format!("{first}{other}current_block pr_dst_rack {{\nset_property RT_CONNECTOR_POSITION_MM {{1000 0 0}} [get_pins {{node0/p[0]}}]\n}}\n")).unwrap();
    let message = compare_failed_geometry(&dir);
    assert!(
        message.contains("outside") && message.contains("DC/HALL_B/ROW_0/DST_RACK"),
        "{message}"
    );
}

#[test]
fn two_impossible_connectors_report_the_same_first_rack_as_the_independent_build() {
    let dir = positioned_panel_racks(50_000);
    let hdl = dir.path().join("design.v");
    let source = fs::read_to_string(&hdl).unwrap();
    fs::write(
        &hdl,
        source.replace("pr_hall HALL();", "pr_hall Z_FIRST(); pr_hall A_SECOND();"),
    )
    .unwrap();
    let path = dir.path().join("constraints.tcl");
    let source = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        source.replace("DC/HALL/", "DC/Z_FIRST/") + &source.replace("DC/HALL/", "DC/A_SECOND/"),
    )
    .unwrap();
    let message = compare_failed_geometry(&dir);
    assert!(message.contains("outside the placed envelope"), "{message}");
}

#[test]
fn a_rack_frame_declared_in_a_block_remains_a_source_of_the_rejection() {
    let dir = positioned_panel_racks(2167);
    let path = dir.path().join("constraints.tcl");
    let script = fs::read_to_string(&path).unwrap().replace(
        "set_property RT_POSITION_MM {1000 0 0} [get_cells $row/DST_RACK]",
        "current_block pr_row {\nset_property RT_POSITION_MM {1000 0 0} [get_cells DST_RACK]\n}",
    );
    fs::write(path, script).unwrap();
    let message = compare_failed_geometry(&dir);
    assert!(
        message.contains("outside") && message.contains("{2167 0 0}"),
        "{message}"
    );
}

#[test]
fn an_exact_panel_end_and_a_remote_rack_bound_the_trunk_stock() {
    let dir = positioned_panel_racks(0);
    let path = dir.path().join("constraints.tcl");
    let script = fs::read_to_string(&path)
        .unwrap()
        .replace(
            "{1000 0 0} [get_cells $row/DST_RACK]",
            "{5000 0 0} [get_cells $row/DST_RACK]",
        )
        .replace("DST_RACK/node0/p[0]", "SRC_RACK/pp1/back[0]");
    fs::write(path, script).unwrap();
    edit_json(&dir.path().join("devices.json"), |specs| {
        for part in specs["components"].as_array_mut().unwrap() {
            if part["id"] == "pr.trunk.v1" {
                part["facts"]["length"] = millimeters(3000);
            }
        }
    });
    let message = compare_failed_geometry(&dir);
    assert!(
        message.contains("trunks[0]/trunk")
            && message.contains("3.833809621 m")
            && message.contains("rack envelope"),
        "{message}"
    );
}

#[test]
fn feasible_connector_positions_survive_their_source_and_unknown_dimensions() {
    use fabric_engine::{build::fixed_routes_terms::stored_connector_position, model_store};
    for (x, known) in [(1000, true), (2166, true), (50000, false)] {
        let dir = positioned_panel_racks(x);
        if !known {
            edit_json(&dir.path().join("devices.json"), |specs| {
                for spec in specs["components"].as_array_mut().unwrap() {
                    if spec["id"] == "pr.dst_rack.v1" {
                        spec["facts"].as_object_mut().unwrap().remove("height");
                    }
                }
            });
        }
        let manifest = dir.path().join("design.json");
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&manifest, archive.path(), Default::default(), false)
            .unwrap();
        dir.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let fabric = saved.fabric().unwrap();
        let positioned: Vec<_> = fabric
            .connectors
            .iter()
            .filter_map(|end| {
                end.position
                    .map(|pos| (end.id.to_string(), [pos.x, pos.y, pos.z]))
            })
            .collect();
        assert_eq!(positioned.len(), 1);
        assert_eq!(positioned[0].1, [x as f64 / 1000.0, 0.0, 0.0]);
        for (id, point) in positioned {
            assert_eq!(
                stored_connector_position(&saved.model, &id).unwrap(),
                Some(point),
                "{id}"
            );
        }
    }
}
