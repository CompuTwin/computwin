#![cfg(feature = "verilog")]
use crate::phys;
use fabric_engine::model_store::{physical, MODEL_FILE};
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};
use std::fs;

fn fixture(equipment: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source =
        json!({"title":"Configured passive equipment", "reference":"fixture", "revision":"1"});
    let rack = json!({"id":"rack.v1","revision":"1","kind":"rack","source":source,"modes":[],"facts":{"rack_units":{"value":{"literal":12},"unit":"rack_units"}}});
    let mut specs = vec![rack];
    let design = if equipment {
        for (id, role, height) in [("cooler.v1", "cooling", 2), ("power.v1", "power", 1)] {
            specs.push(json!({"id":id,"revision":"1","kind":"rack_equipment","rack_equipment":{"role":role},"source":source,"modes":[],"facts":{"rack_units":{"value":{"literal":height},"unit":"rack_units"}}}));
        }
        "module design; rack_type rack(); endmodule\n(* rt_spec=\"rack.v1\" *) module rack_type; cooler_type cooler(); power_type supply(); endmodule\n(* blackbox, rt_spec=\"cooler.v1\" *) module cooler_type; endmodule\n(* blackbox, rt_spec=\"power.v1\" *) module power_type; endmodule\n"
    } else {
        "module design; rack_type rack(); endmodule\n(* blackbox, rt_spec=\"rack.v1\" *) module rack_type; endmodule\n"
    };
    fs::write(dir.path().join("design.v"), design).unwrap();
    fs::write(
        dir.path().join("specifications.json"),
        json!({"format":"computwin.specifications.v1","components":specs}).to_string(),
    )
    .unwrap();
    let constraints = if equipment {
        "set_property RT_RACK_U 9 [get_cells rack/cooler]\nset_property RT_RACK_U 8 [get_cells rack/supply]\n"
    } else {
        ""
    };
    fs::write(dir.path().join("constraints.tcl"), constraints).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["specifications.json"],"constraints":["constraints.tcl"]}).to_string(),
    )
    .unwrap();
    dir
}

#[test]
fn passive_rack_equipment_preserves_inventory_placement_and_source_free_identity() {
    let control = fixture(false);
    let bare = phys::build(&control.path().join("design.v")).expect("existing rack-only control");
    assert_eq!(bare.fabric.racks.len(), 1);
    let directory = fixture(true);
    let entry = directory.path().join("design.v");
    let compiled = phys::build(&entry)
        .expect("authored cooling and power equipment must retain typed physical inventory");
    let fabric = serde_json::to_value(&compiled.fabric).unwrap();
    let equipment = fabric["rack_equipment"].as_array().unwrap();
    assert_eq!(equipment.len(), 2);
    for (path, role, height, start) in [
        ("rack/cooler", "cooling", 2, 9),
        ("rack/supply", "power", 1, 8),
    ] {
        let item = equipment.iter().find(|v| v["path"] == path).unwrap();
        assert_eq!(item["role"], role);
        assert_eq!(item["height_u"], height);
        assert!(item["part"].is_null());
        assert_eq!(
            fabric["device_rack_placements"][path],
            json!({"rack_path":"rack","start_u":start,"height_u":height})
        );
        assert!(compiled.components[path]
            .facts
            .get("power")
            .is_none_or(|p| p.value.is_none()));
    }
    assert!(compiled.fabric.computes.is_empty() && compiled.fabric.switches.is_empty());
    assert!(compiled.fabric.connections.is_empty() && compiled.fabric.connectors.is_empty());
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    assert!(view.cables.is_empty() && view.connectors.is_empty());
    assert!(
        view.devices.is_empty(),
        "passive inventory is not a network device"
    );
    let materialized = serde_json::to_value(&view).unwrap();
    assert_eq!(materialized["rack_equipment"], fabric["rack_equipment"]);
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &view).is_empty());
    let base = fabric_engine::materialization::materialize_base_only(&compiled.fabric).unwrap();
    assert_eq!(
        serde_json::to_value(&base.rack_equipment).unwrap(),
        fabric["rack_equipment"]
    );

    for field in ["role", "rack_path", "height_u", "part", "path"] {
        let mut tampered = serde_json::to_value(&view).unwrap();
        tampered["rack_equipment"][0][field] = match field {
            "height_u" => json!(7),
            "part" => {
                json!({"part_number":"FORGED","manufacturer":"","qty":1,"uom":"each","tags":[]})
            }
            "role" => json!("power"),
            _ => json!("foreign"),
        };
        let tampered: fabric_model::MaterializedView = serde_json::from_value(tampered).unwrap();
        assert!(
            !fabric_trust::validate_materialized(&compiled.fabric, &tampered).is_empty(),
            "materialized {field}"
        );
    }
    let digest = fabric_trust::fabric_def_identity(&compiled.fabric).unwrap();
    let mut missing = compiled.fabric.clone();
    missing.rack_equipment.clear();
    assert_ne!(digest, fabric_trust::fabric_def_identity(&missing).unwrap());

    for mutation in [
        "missing",
        "role",
        "path",
        "height",
        "part",
        "placement",
        "owner",
        "spec_role",
    ] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            let changed = match mutation {
                "missing" => db
                    .execute(
                        "DELETE FROM physical_fact WHERE collection = 'rack_equipment'",
                        [],
                    )
                    .unwrap(),
                "role" => db
                    .execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.role', 'power') WHERE collection = 'rack_equipment' AND value LIKE '%cooler%'",
                        [],
                    )
                    .unwrap(),
                "path" => db
                    .execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.path', 'other/rack/equipment') WHERE collection = 'rack_equipment' AND value LIKE '%cooler%'",
                        [],
                    )
                    .unwrap(),
                "owner" => db
                    .execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.rack_path', 'foreign') WHERE collection = 'rack_equipment' AND value LIKE '%cooler%'",
                        [],
                    )
                    .unwrap(),
                "height" => db
                    .execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.height_u', 7) WHERE collection = 'rack_equipment' AND value LIKE '%cooler%'",
                        [],
                    )
                    .unwrap(),
                "part" => db
                    .execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.part', json('{\"part_number\":\"FORGED\",\"manufacturer\":\"\",\"qty\":1,\"uom\":\"each\",\"tags\":[]}')) WHERE collection = 'rack_equipment' AND value LIKE '%cooler%'",
                        [],
                    )
                    .unwrap(),
                "placement" => db
                    .execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.start_u', 1) WHERE collection = 'device_rack_placements' AND key LIKE '%cooler%'",
                        [],
                    )
                    .unwrap(),
                "spec_role" => {
                    let mut spec: Value = compiled.component_specifications["cooler.v1"].clone();
                    spec["rack_equipment"]["role"] = json!("power");
                    db.execute(
                        "UPDATE component_specification SET value = ?1 WHERE id = 'cooler.v1'",
                        [spec.to_string()],
                    )
                    .unwrap()
                }
                _ => unreachable!(),
            };
            assert!(changed > 0, "{mutation} matched 0 SQLite rows");
        }
        assert!(
            physical::open_archive(copy.path()).is_err(),
            "unresealed {mutation}"
        );
        let forged_seal = phys::reseal(copy.path());
        let loaded = physical::open_archive(copy.path())
            .and_then(|(_, db)| physical::load_for_graph(&db))
            .and_then(|s| s.flat_view());
        if loaded.is_ok() {
            let replay = tempfile::tempdir().unwrap();
            assert!(
                physical::rebuild_matching(
                    &entry,
                    replay.path(),
                    ConstraintMode::Strict,
                    &forged_seal
                )
                .is_err(),
                "resealed {mutation}"
            );
        }
    }

    drop(directory);
    compiled.assert_round_trip();
}

#[test]
fn passive_equipment_preserves_explicit_part_and_checks_rack_capacity_and_overlap() {
    let directory = fixture(true);
    let spec_path = directory.path().join("specifications.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&spec_path).unwrap()).unwrap();
    specs["components"][1]["part_number"] = json!("CONFIGURED-COOLER");
    specs["components"][1]["part_model"] = json!("Configured manifold label");
    fs::write(&spec_path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let compiled = phys::build(&directory.path().join("design.v")).unwrap();
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    let item = &view.rack_equipment[0];
    let part = item.part.as_ref().unwrap();
    assert_eq!(part.part_number, "CONFIGURED-COOLER");
    assert_eq!(part.model.as_deref(), Some("Configured manifold label"));
    assert!(part.manufacturer.is_empty() && part.unit_price.is_none());
    assert!(view.bom.iter().any(|b| b.component == item.path
        && b.category == "rack_equipment"
        && b.part.part_number == part.part_number));
    compiled.assert_round_trip();
    for (cooler, supply, diagnostic) in [(12, 8, "capacity"), (9, 10, "overlap")] {
        fs::write(
            directory.path().join("constraints.tcl"),
            format!(
                "set_property RT_RACK_U {cooler} [get_cells rack/cooler]\nset_property RT_RACK_U {supply} [get_cells rack/supply]\n"
            ),
        )
        .unwrap();
        let error = phys::build(&directory.path().join("design.v"))
            .err()
            .unwrap();
        assert!(
            format!("{error:#}").contains(diagnostic),
            "{diagnostic}: {error:#}"
        );
    }
}
