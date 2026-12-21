#![cfg(feature = "verilog")]
use crate::phys::{self, PhysicalTestBuild};
use fabric_engine::model_store::{physical, MODEL_FILE};
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};

fn project(script: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec="fixture.rack.v1" *) module rack; endmodule
module room; rack a(); rack b(); endmodule
module design; room hall(); endmodule
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("devices.json"),
        json!({
            "format":"computwin.specifications.v1", "components":[{
                "id":"fixture.rack.v1", "revision":"1", "kind":"rack",
                "source":{"title":"Explicit fixture","reference":"fixture","revision":"1"},
                "interfaces":{}, "terminals":[], "modes":[],
                "facts":{"rack_units":{"value":{"literal":42},"unit":"rack_units"}}
            }]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        json!({
            "format":"computwin.design.v1", "top":"design", "sources":["design.v"],
            "specifications":["devices.json"], "constraints":["constraints.tcl"]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<PhysicalTestBuild> {
    phys::build(&dir.path().join("design.v"))
}

fn assert_archive_tamper_rejected(
    compiled: &PhysicalTestBuild,
    entry: &std::path::Path,
    label: &str,
    mutate: impl FnOnce(&rusqlite::Connection),
) {
    let copy = compiled.clone_archive();
    {
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        mutate(&db);
    }
    assert!(
        physical::open_archive(copy.path()).is_err(),
        "unresealed {label}"
    );
    let forged_seal = phys::reseal(copy.path());
    let loaded = physical::open_archive(copy.path())
        .and_then(|(_, db)| physical::load_for_graph(&db))
        .and_then(|stored| stored.flat_view());
    if loaded.is_ok() {
        let replay = tempfile::tempdir().unwrap();
        assert!(
            physical::rebuild_matching(entry, replay.path(), ConstraintMode::Strict, &forged_seal)
                .is_err(),
            "resealed {label}"
        );
    }
}

#[test]
fn unconstrained_racks_preserve_unknown_coordinates() {
    let compiled = compile(&project("")).unwrap();
    assert_eq!(compiled.fabric.racks.len(), 2);
    assert!(compiled
        .fabric
        .racks
        .iter()
        .all(|r| r.position_3d.is_none()));
    let full =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    let base = fabric_engine::materialization::materialize_base_only(&compiled.fabric).unwrap();
    for view in [&full, &base] {
        assert!(view.racks.iter().all(|r| r.position_3d.is_none()));
        assert!(fabric_trust::validate_materialized(&compiled.fabric, view).is_empty());
    }
}

#[test]
fn authored_millimeters_retain_source_and_project_only_selected_rack() {
    let dir = project("set_property RT_POSITION_MM {600 -2400 5000} [get_cells hall/a]\n");
    let compiled = compile(&dir).unwrap();
    let rack = compiled
        .fabric
        .racks
        .iter()
        .find(|r| r.id == "hall/a")
        .unwrap();
    let p = rack.position_3d.as_ref().unwrap();
    assert_eq!((p.x, p.y, p.z), (0.6, -2.4, 5.0));
    assert!(compiled
        .fabric
        .racks
        .iter()
        .find(|r| r.id == "hall/b")
        .unwrap()
        .position_3d
        .is_none());
    let view = fabric_engine::materialization::materialize_base_only(&compiled.fabric).unwrap();
    let position = view
        .racks
        .iter()
        .find(|r| r.id == "hall/a")
        .unwrap()
        .position_3d
        .unwrap();
    assert_eq!((position.x, position.y, position.z), (0.6, -2.4, 5.0));
    let unmet = fabric_trust::validate_materialized(&compiled.fabric, &view);
    assert!(unmet.is_empty(), "{unmet:?}");
    let mut forged = view.clone();
    forged
        .racks
        .iter_mut()
        .find(|r| r.id == "hall/a")
        .unwrap()
        .position_3d
        .as_mut()
        .unwrap()
        .x += 1.0;
    assert!(
        !fabric_trust::validate_materialized(&compiled.fabric, &forged).is_empty(),
        "materialized rack coordinate mutation was accepted against source"
    );
    let mut reordered = view.clone();
    reordered.racks.reverse();
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &reordered).is_empty());
    for mutation in ["unknown", "invented", "missing_rack", "duplicate_rack"] {
        let mut changed = view.clone();
        match mutation {
            "unknown" => {
                changed
                    .racks
                    .iter_mut()
                    .find(|r| r.id == "hall/a")
                    .unwrap()
                    .position_3d = None
            }
            "invented" => {
                changed
                    .racks
                    .iter_mut()
                    .find(|r| r.id == "hall/b")
                    .unwrap()
                    .position_3d = Some(Default::default())
            }
            "missing_rack" => {
                changed.racks.pop();
            }
            "duplicate_rack" => changed.racks.push(changed.racks[0].clone()),
            _ => unreachable!(),
        }
        assert!(
            !fabric_trust::validate_materialized(&compiled.fabric, &changed).is_empty(),
            "{mutation}"
        );
    }
    let db = rusqlite::Connection::open(compiled.archive_dir.path().join(MODEL_FILE)).unwrap();
    let (target, value_str, location): (String, String, String) = db
        .query_row(
            "SELECT target, value, location FROM authored_clause WHERE rule = 'RT_POSITION_MM'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(target, "hall/a");
    assert_eq!(
        serde_json::from_str::<Value>(&value_str).unwrap(),
        json!({"coordinates":[600,-2400,5000]})
    );
    assert!(location.starts_with("constraints.tcl:"), "{location}");
    drop(db);
    compiled.assert_round_trip();
}

#[test]
fn persisted_positions_cannot_be_added_removed_retargeted_or_changed() {
    let dir = project("set_property RT_POSITION_MM {600 -2400 5000} [get_cells hall/a]\n");
    let entry = dir.path().join("design.v");
    let compiled = compile(&dir).unwrap();
    for mutation in [
        "changed",
        "removed",
        "added",
        "owner",
        "missing_rack",
        "missing_clause",
    ] {
        assert_archive_tamper_rejected(&compiled, &entry, mutation, |db| {
            let changed = match mutation {
                "changed" => db
                    .execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.offset_mm[0]', 42000) WHERE collection = 'placement_frames'",
                        [],
                    )
                    .unwrap(),
                "removed" => db
                    .execute(
                        "DELETE FROM physical_fact WHERE collection = 'placement_frames'",
                        [],
                    )
                    .unwrap(),
                "added" => db
                    .execute(
                        "INSERT INTO physical_fact VALUES (0, 'placement_frames', 'hall/b', '{\"offset_mm\":[0,0,0],\"rotation_udeg\":0}')",
                        [],
                    )
                    .unwrap(),
                "missing_rack" => db
                    .execute("DELETE FROM physical_fact WHERE collection = 'racks'", [])
                    .unwrap(),
                "owner" => db
                    .execute(
                        "UPDATE authored_clause SET target = 'hall/b' WHERE rule = 'RT_POSITION_MM'",
                        [],
                    )
                    .unwrap(),
                "missing_clause" => db
                    .execute(
                        "DELETE FROM authored_clause WHERE rule = 'RT_POSITION_MM'",
                        [],
                    )
                    .unwrap(),
                _ => unreachable!(),
            };
            assert!(changed > 0, "{mutation} matched 0 SQLite rows");
        });
    }
}

#[test]
fn position_on_an_ordinary_hierarchy_scope_is_a_frame_and_places_no_rack() {
    // RT-ARCH-814 step 4b.3a: `RT_POSITION_MM` may target any cell. On a cell that is not a
    // specified Rack it is only the frame of the positions authored below it.
    let compiled = compile(&project(
        "set_property RT_POSITION_MM {0 0 0} [get_cells hall]\n",
    ))
    .unwrap();
    assert!(compiled
        .fabric
        .racks
        .iter()
        .all(|rack| rack.position_3d.is_none()));
    // A position authored in the block of the scope is relative to that scope's own position.
    let compiled = compile(&project(
        "set_property RT_POSITION_MM {1000 0 0} [get_cells hall]\ncurrent_block room {\n    set_property RT_POSITION_MM {600 0 0} [get_cells a]\n}\n",
    ))
    .unwrap();
    let rack = |name: &str| {
        compiled
            .fabric
            .racks
            .iter()
            .find(|r| r.id == name)
            .unwrap()
            .position_3d
    };
    let a = rack("hall/a").unwrap();
    assert_eq!((a.x, a.y, a.z), (1.6, 0.0, 0.0));
    assert!(rack("hall/b").is_none());
}

#[test]
fn authored_row_retains_typed_ancestor_and_exact_materialized_membership() {
    let dir = project("set_property RT_ROW [get_cells hall] [get_cells hall/a]\n");
    let entry = dir.path().join("design.v");
    let compiled = compile(&dir).unwrap();
    let rack = compiled
        .fabric
        .racks
        .iter()
        .find(|r| r.id == "hall/a")
        .unwrap();
    assert_eq!(rack.row.as_deref(), Some("hall"));
    assert!(compiled
        .fabric
        .racks
        .iter()
        .find(|r| r.id == "hall/b")
        .unwrap()
        .row
        .is_none());
    for (rack, parent) in [("hall/a", Some("hall")), ("hall/b", None)] {
        assert_eq!(
            compiled
                .fabric
                .graph_hierarchy
                .iter()
                .find(|node| node.path == rack)
                .unwrap()
                .parent_path
                .as_deref(),
            parent,
            "RT_ROW must not assign an unselected sibling through hierarchy"
        );
    }
    let db = rusqlite::Connection::open(compiled.archive_dir.path().join(MODEL_FILE)).unwrap();
    let location: String = db
        .query_row(
            "SELECT location FROM authored_clause WHERE rule = 'RT_ROW'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(location.starts_with("constraints.tcl:"), "{location}");
    drop(db);
    compiled.assert_round_trip();
    for mutation in ["row", "missing_hierarchy", "missing_clause", "retargeted"] {
        assert_archive_tamper_rejected(&compiled, &entry, mutation, |db| {
            let changed = match mutation {
                "row" => {
                    let updated = db
                        .execute(
                            "UPDATE fact_override SET value = '\"elsewhere\"' WHERE collection = 'racks' AND pointer = '/row'",
                            [],
                        )
                        .unwrap();
                    if updated == 0 {
                        db.execute(
                            "UPDATE physical_fact SET value = json_set(value, '$.row', 'elsewhere') WHERE collection = 'racks'",
                            [],
                        )
                        .unwrap()
                    } else {
                        updated
                    }
                }
                "missing_hierarchy" => db
                    .execute(
                        "DELETE FROM physical_fact WHERE collection = 'graph_hierarchy'",
                        [],
                    )
                    .unwrap(),
                "missing_clause" => db
                    .execute("DELETE FROM authored_clause WHERE rule = 'RT_ROW'", [])
                    .unwrap(),
                "retargeted" => db
                    .execute(
                        "UPDATE authored_clause SET target = 'hall/b' WHERE rule = 'RT_ROW'",
                        [],
                    )
                    .unwrap(),
                _ => unreachable!(),
            };
            assert!(changed > 0, "{mutation} matched 0 SQLite rows");
        });
    }
    let view = fabric_engine::materialization::materialize_base_only(&compiled.fabric).unwrap();
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &view).is_empty());
    let mut changed = view.clone();
    changed
        .racks
        .iter_mut()
        .find(|r| r.id == "hall/a")
        .unwrap()
        .row = None;
    assert!(!fabric_trust::validate_materialized(&compiled.fabric, &changed).is_empty());
    let mut reordered = view.clone();
    reordered.racks.reverse();
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &reordered).is_empty());
}

#[test]
fn row_requires_one_ordinary_ancestor_and_physical_rack_target() {
    for script in [
        "set_property RT_ROW [get_cells hall/a] [get_cells hall/b]",
        "set_property RT_ROW [get_cells hall] [get_cells hall]",
        "set_property RT_ROW [concat [get_cells hall] [get_cells hall/a]] [get_cells hall/b]",
    ] {
        let error = match compile(&project(script)) {
            Ok(_) => panic!("must reject: {script}"),
            Err(err) => err,
        };
        let message = format!("{error:#}");
        assert!(
            message.contains("RT_ROW") && message.contains("constraints.tcl"),
            "{message}"
        );
    }
    let dir = project("set_property RT_ROW [get_cells unrelated] [get_cells hall/a]");
    let path = dir.path().join("design.v");
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace("room hall();", "room hall(); room unrelated();");
    std::fs::write(path, source).unwrap();
    let error = match compile(&dir) {
        Ok(_) => panic!("non-ancestor row must reject"),
        Err(err) => err,
    };
    assert!(format!("{error:#}").contains("ancestor"), "{error:#}");
}

/// Add facts to fixture.rack.v1 in an existing project directory.
fn edit_rack_spec(dir: &tempfile::TempDir, edit: impl FnOnce(&mut Value)) {
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    edit(&mut specs["components"][0]);
    std::fs::write(path, specs.to_string()).unwrap();
}

fn millimeters(value: u64) -> Value {
    json!({"value":{"literal":value},"unit":"millimeters"})
}

/// RT-ARCH-754: a Rack's authored width, depth and height are the native
/// envelope; any missing, unknown or stand-in-covered dimension gives none.
#[test]
fn rack_dimensions_project_into_the_native_envelope() {
    let dimensions = |rack: &mut Value| {
        rack["facts"]["width"] = millimeters(600);
        rack["facts"]["depth"] = millimeters(1000);
        rack["facts"]["height"] = millimeters(2000);
    };
    let dir = project("set_property RT_POSITION_MM {0 0 0} [get_cells hall/a]\n");
    edit_rack_spec(&dir, dimensions);
    let entry = dir.path().join("design.v");
    let compiled = compile(&dir).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(compiled.fabric.racks.len(), 2);
    for rack in &compiled.fabric.racks {
        let envelope = rack.envelope_mm.expect("authored envelope");
        assert_eq!(
            (
                envelope.width_mm.get(),
                envelope.depth_mm.get(),
                envelope.height_mm.get()
            ),
            (600, 1000, 2000),
            "{}",
            rack.id
        );
    }
    compiled.assert_round_trip();
    assert_archive_tamper_rejected(&compiled, &entry, "envelope_width", |db| {
        db.execute(
            "UPDATE physical_fact SET value = json_set(value, '$.envelope_mm.width_mm', 601) WHERE collection = 'racks'",
            [],
        )
        .unwrap();
    });

    for case in ["unknown_height", "width_only", "stand_in"] {
        let dir = project("");
        edit_rack_spec(&dir, |rack| match case {
            "unknown_height" => {
                dimensions(rack);
                rack["facts"]["height"] =
                    json!({"value":{"unknown":"not published"},"unit":"millimeters"});
            }
            "width_only" => rack["facts"]["width"] = millimeters(600),
            "stand_in" => {
                dimensions(rack);
                rack["stand_ins"] = json!([{
                    "fact":"/facts/width","actual":"Bench frame","reason":"prototype stand-in"
                }]);
            }
            _ => unreachable!(),
        });
        let compiled = compile(&dir).unwrap_or_else(|error| panic!("{case}: {error:#}"));
        assert!(
            compiled
                .fabric
                .racks
                .iter()
                .all(|r| r.envelope_mm.is_none()),
            "{case}"
        );
        if case == "stand_in" {
            assert!(!compiled.fabric.component_stand_ins.is_empty());
        }
        compiled.assert_round_trip();
    }
}
