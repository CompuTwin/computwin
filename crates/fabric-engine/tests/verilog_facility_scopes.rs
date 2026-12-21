#![cfg(feature = "verilog")]
use serde_json::{json, Value};
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    let evidence = specs["components"][0]["source"].clone();
    for kind in ["datacenter", "hall", "row", "plane"] {
        specs["components"].as_array_mut().unwrap().push(
            json!({"id":format!("scope.{kind}"),"revision":"1","kind":kind,"source":evidence}),
        );
    }
    specs["components"].as_array_mut().unwrap().push(json!({"id":"scope.rack", "revision":"1", "kind":"rack", "source":evidence,
        "modes":[{"id":"eth","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}}]
    }));
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(dir.path().join("design.json"),json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"],"constraints":["constraints.tcl"]}).to_string()).unwrap();
    std::fs::write(dir.path().join("constraints.tcl"), "set_property RT_ROW [get_cells alpha/beta/gamma/delta] [get_cells alpha/beta/gamma/delta/rho]\n").unwrap();
    std::fs::write(dir.path().join("design.v"), r#"
(* blackbox, rt_spec="example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec="example.fiber.v1" *) module fiber(inout wire a,b); endmodule
(* rt_spec="scope.rack" *) module rack(inout wire a,b); server left(.uplink(a)); server right(.uplink(b)); endmodule
(* rt_spec="scope.row" *) module row(inout wire a,b); rack rho(.a(a),.b(b)); endmodule
(* rt_spec="scope.plane" *) module plane(inout wire a,b); row delta(.a(a),.b(b)); endmodule
(* rt_spec="scope.hall" *) module hall(inout wire a,b); plane gamma(.a(a),.b(b)); endmodule
(* rt_spec="scope.datacenter" *) module dc; wire a,b; hall beta(.a(a),.b(b)); fiber cable(.a(a),.b(b)); endmodule
module design; dc alpha(); endmodule
"#).unwrap();
    dir
}
#[test]
fn declared_facility_roles_preserve_typed_ancestry_without_owning_terminals() {
    let dir = project();
    let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(model.fabric.computes.len(), 2);
    assert_eq!(model.fabric.connections.len(), 1);
    use fabric_model::schema::NodeKind;
    for (path, parent, kind) in [
        ("alpha", None, NodeKind::Datacenter),
        ("alpha/beta", Some("alpha"), NodeKind::Hall),
        ("alpha/beta/gamma", Some("alpha/beta"), NodeKind::Plane),
        (
            "alpha/beta/gamma/delta",
            Some("alpha/beta/gamma"),
            NodeKind::Row,
        ),
        (
            "alpha/beta/gamma/delta/rho",
            Some("alpha/beta/gamma/delta"),
            NodeKind::Rack,
        ),
    ] {
        let node = model
            .fabric
            .graph_hierarchy
            .iter()
            .find(|n| n.path == path)
            .unwrap();
        assert_eq!(node.kind, kind);
        assert_eq!(node.parent_path.as_deref(), parent);
    }
    let view =
        fabric_engine::materialization::materialize(&model.fabric, Default::default()).unwrap();
    assert_eq!(view.racks[0].hall_id.as_deref(), Some("alpha/beta"));
    assert_eq!(view.racks[0].row.as_deref(), Some("alpha/beta/gamma/delta"));
    assert!(view.racks[0].position_3d.is_none());
    assert!(fabric_trust::validate_materialized(&model.fabric, &view).is_empty());
    model.assert_round_trip();
    for field in ["parent_path", "kind"] {
        let copy = model.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join("model.sqlite")).unwrap();
            let sql = if field == "kind" {
                "UPDATE physical_fact SET value = json_set(value, '$.kind', 'hall') WHERE collection = 'graph_hierarchy' AND value LIKE '%delta%'"
            } else {
                "UPDATE physical_fact SET value = json_set(value, '$.parent_path', 'alpha') WHERE collection = 'graph_hierarchy' AND value LIKE '%delta%'"
            };
            let changed = db.execute(sql, []).unwrap();
            assert!(changed > 0);
        }
        assert!(
            fabric_engine::model_store::physical::open_archive(copy.path()).is_err(),
            "unresealed {field} tamper must fail archive open"
        );
        let seal = crate::phys::reseal(copy.path());
        let loaded = fabric_engine::model_store::physical::open_archive(copy.path())
            .and_then(|(_, db)| fabric_engine::model_store::physical::load_for_graph(&db));
        let rejected_on_open = match loaded {
            Err(_) => true,
            Ok(stored) => {
                fabric_engine::term_graph::check_hierarchy_definitions(&stored).is_err()
                    || stored.flat_view().is_err()
            }
        };
        let replay = tempfile::tempdir().unwrap();
        let rejected_on_rebuild = fabric_engine::model_store::physical::rebuild_matching(
            &dir.path().join("design.v"),
            replay.path(),
            fabric_model::optical::ConstraintMode::Strict,
            &seal,
        )
        .is_err();
        assert!(rejected_on_open || rejected_on_rebuild, "{field} tamper");
    }
    let tampered_archive = model.clone_archive();
    {
        let db = rusqlite::Connection::open(tampered_archive.path().join("model.sqlite")).unwrap();
        db.execute(
            "delete from physical_fact where collection='graph_hierarchy'",
            [],
        )
        .unwrap();
    }
    assert!(
        fabric_engine::model_store::physical::open_archive(tampered_archive.path()).is_err(),
        "unresealed graph_hierarchy removal must fail integrity check"
    );
    let seal = crate::phys::reseal(tampered_archive.path());
    assert!(fabric_engine::model_store::physical::rebuild_matching(
        &dir.path().join("design.v"),
        tempfile::tempdir().unwrap().path(),
        fabric_model::optical::ConstraintMode::Strict,
        &seal,
    )
    .is_err());
    // A specified Row is sufficient even without a redundant RT_ROW clause.
    std::fs::write(dir.path().join("constraints.tcl"), "").unwrap();
    let implicit = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(implicit.fabric.racks[0].row, model.fabric.racks[0].row);
}
#[test]
fn facility_roles_reject_conflicts_and_physical_terminal_facts() {
    let dir = project();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_ROW [get_cells alpha/beta] [get_cells alpha/beta/gamma/delta/rho]\n",
    )
    .unwrap();
    let error = format!(
        "{:#}",
        crate::phys::build(&dir.path().join("design.v"))
            .err()
            .unwrap()
    );
    assert!(error.contains("Row") || error.contains("row"), "{error}");
    let path = dir.path().join("devices.json");
    let original: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::write(dir.path().join("constraints.tcl"), "").unwrap();
    for field in ["facts", "terminals"] {
        let mut specs = original.clone();
        let hall = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "scope.hall")
            .unwrap();
        hall[field] = if field == "facts" {
            json!({"rack_units":{"value":{"literal":1},"unit":"rack_units"}})
        } else {
            json!([{"id":"fake","modes":[]}])
        };
        std::fs::write(&path, specs.to_string()).unwrap();
        assert!(crate::phys::build(&dir.path().join("design.v")).is_err());
    }
}

#[test]
fn facility_scope_cannot_be_contained_by_a_physical_rack() {
    let dir = project();
    std::fs::write(dir.path().join("constraints.tcl"), "").unwrap();
    let path = dir.path().join("design.v");
    let source = std::fs::read_to_string(&path).unwrap().replace(
        "server right(.uplink(b)); endmodule",
        "server right(.uplink(b)); empty_hall misplaced(); endmodule",
    );
    std::fs::write(
        &path,
        format!("{source}\n(* rt_spec=\"scope.hall\" *) module empty_hall; endmodule\n"),
    )
    .unwrap();
    let error = format!("{:#}", crate::phys::build(&path).err().unwrap());
    assert!(
        error.contains("facility scope") && error.contains("incompatible parent"),
        "{error}"
    );
}

#[test]
fn four_authored_floors_preserve_hall_parentage_and_reject_reparenting() {
    let dir = project();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let evidence = specs["components"][0]["source"].clone();
    specs["components"].as_array_mut().unwrap().push(json!({
        "id":"scope.floor", "revision":"1", "kind":"floor", "source":evidence
    }));
    std::fs::write(&path, specs.to_string()).unwrap();
    let reach: String = (0..4)
        .map(|f| {
            format!(
                "create_network_domain d{f}\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins {{alpha/floors[{f}]/level/beta/gamma/delta/rho/left/uplink}}] [get_pins {{alpha/floors[{f}]/level/beta/gamma/delta/rho/right/uplink}}]] [get_domains d{f}]\n"
            )
        })
        .collect();
    std::fs::write(dir.path().join("constraints.tcl"), reach).unwrap();
    let path = dir.path().join("design.v");
    let source = std::fs::read_to_string(&path).unwrap().replace(
        "wire a,b; hall beta(.a(a),.b(b)); fiber cable(.a(a),.b(b));",
        "genvar f; generate for(f=0;f<4;f=f+1) begin:floors floor level(); end endgenerate",
    );
    std::fs::write(&path, format!("{source}\n(* rt_spec=\"scope.floor\" *) module floor; wire a,b; hall beta(.a(a),.b(b)); fiber cable(.a(a),.b(b)); endmodule\n")).unwrap();
    let model = crate::phys::build(&path).unwrap();
    assert_eq!(model.fabric.racks.len(), 4);
    assert_eq!(model.fabric.connections.len(), 4);
    for f in 0..4 {
        let floor = format!("alpha/floors[{f}]/level");
        let hall = format!("{floor}/beta");
        let floor_node = model
            .fabric
            .graph_hierarchy
            .iter()
            .find(|n| n.path == floor)
            .unwrap();
        assert_eq!(floor_node.kind, fabric_model::schema::NodeKind::Floor);
        assert_eq!(floor_node.parent_path.as_deref(), Some("alpha"));
        let hall_node = model
            .fabric
            .graph_hierarchy
            .iter()
            .find(|n| n.path == hall)
            .unwrap();
        assert_eq!(hall_node.parent_path.as_deref(), Some(floor.as_str()));
    }
    model.assert_round_trip();
    let tampered_archive = model.clone_archive();
    {
        let db = rusqlite::Connection::open(tampered_archive.path().join("model.sqlite")).unwrap();
        let changed = db
            .execute(
                "UPDATE physical_fact SET value = json_set(value, '$.parent_path', 'alpha/floors[1]/level') WHERE collection = 'graph_hierarchy' AND value LIKE '%beta%'",
                [],
            )
            .unwrap();
        assert!(changed > 0);
    }
    assert!(fabric_engine::model_store::physical::open_archive(tampered_archive.path()).is_err());
    let seal = crate::phys::reseal(tampered_archive.path());
    let loaded = fabric_engine::model_store::physical::open_archive(tampered_archive.path())
        .and_then(|(_, db)| fabric_engine::model_store::physical::load_for_graph(&db));
    let rejected_on_open = match loaded {
        Err(_) => true,
        Ok(stored) => {
            fabric_engine::term_graph::check_hierarchy_definitions(&stored).is_err()
                || stored.flat_view().is_err()
        }
    };
    let replay = tempfile::tempdir().unwrap();
    let rejected_on_rebuild = fabric_engine::model_store::physical::rebuild_matching(
        &path,
        replay.path(),
        fabric_model::optical::ConstraintMode::Strict,
        &seal,
    )
    .is_err();
    assert!(rejected_on_open || rejected_on_rebuild);
    let view =
        fabric_engine::materialization::materialize(&model.fabric, Default::default()).unwrap();
    assert!(fabric_trust::validate_materialized(&model.fabric, &view).is_empty());
    assert_eq!(
        view.racks
            .iter()
            .filter_map(|r| r.hall_id.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    // A floor is a facility, not an alternative rack/terminal owner.
    let floor_spec = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == "scope.floor")
        .unwrap();
    floor_spec["facts"] = json!({"rack_units":{"value":{"literal":1},"unit":"rack_units"}});
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    assert!(crate::phys::build(&path).is_err());
}
