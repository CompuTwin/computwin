//! Passive equipment remains a distinct source-free query entity without network relations.
use crate::support;
use fabric_dev_context::target_session::TargetSession;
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
    if equipment {
        specs[2]["part_number"] = json!("CONFIGURED-SHELF");
        specs[2]["part_model"] = json!("Configured power shelf");
    }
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
    fs::write(dir.path().join("design.json"),json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["specifications.json"],"constraints":["constraints.tcl"]}).to_string()).unwrap();
    dir
}

struct Opened {
    _dir: tempfile::TempDir,
    session: TargetSession,
}

/// Build the fixture into a sealed `model.sqlite` archive and open the query session over it.
fn open(equipment: bool) -> Opened {
    let source = fixture(equipment);
    let dir = tempfile::tempdir().unwrap();
    let model = support::compile_project(&source.path().join("design.v"), dir.path());
    drop(source);
    let session = support::open_target(&model);
    Opened { _dir: dir, session }
}

#[test]
fn source_free_passive_inventory_has_exact_membership_and_no_network_relations() {
    let Opened { _dir, session } = open(true);
    let all_kinds = [
        "device",
        "panel",
        "rack",
        "rack_equipment",
        "internal_component",
        "internal_port",
        "fabric_port",
        "service_resource",
        "cable",
        "panel_port",
        "reachability_domain",
    ];
    let all = support::session_list_all(&session, &all_kinds, json!({}));
    let refs: Vec<Value> = all.iter().map(|i| i["entity"].clone()).collect();
    assert_eq!(
        refs,
        vec![
            json!({"kind":"rack","path":"rack"}),
            json!({"kind":"rack_equipment","path":"rack/cooler"}),
            json!({"kind":"rack_equipment","path":"rack/supply"})
        ]
    );
    assert_eq!(
        support::session_export_records(&session, &["relation"]).len(),
        0
    );
    let equipment: Vec<_> = refs
        .iter()
        .filter(|r| r["kind"] == "rack_equipment")
        .cloned()
        .collect();
    let mut request = json!({"kinds": ["rack_equipment"], "page_size": 1});
    let mut listed = Vec::new();
    loop {
        let body = support::session_query(&session, "list", request.clone()).unwrap();
        assert_eq!(body["authority"]["evidence_level"], "diagnostic_only");
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        for row in body["items"].as_array().unwrap() {
            listed.push(row["entity"].clone());
            assert_eq!(
                row["source_refs"][0]["selector"]["collection"],
                "term.rack_equipment"
            );
            let conns =
                support::session_connections(&session, row["entity"].clone(), "both").unwrap();
            assert_eq!(conns.len(), 0);
            let detail = support::session_inspect(&session, row["entity"].clone());
            let properties = &detail["properties"];
            let cooling = row["entity"]["path"] == "rack/cooler";
            assert_eq!(properties["node_kind"]["value"], "rack_equipment");
            assert_eq!(properties["hierarchy_ancestry"]["state"], "known");
            assert_eq!(
                properties["hierarchy_ancestry"]["value"],
                json!([
                    {"path": row["entity"]["path"], "parent_path": "rack", "kind": "rack_equipment"},
                    {"path": "rack", "parent_path": null, "kind": "rack"}
                ])
            );
            assert_eq!(
                properties["equipment_role"]["value"],
                if cooling { "cooling" } else { "power" }
            );
            assert_eq!(properties["rack_id"]["value"], "rack");
            assert_eq!(
                properties["height_u"]["value"].as_f64(),
                Some(if cooling { 2.0 } else { 1.0 })
            );
            assert_eq!(
                properties["start_u"]["value"].as_f64(),
                Some(if cooling { 9.0 } else { 8.0 })
            );
            if cooling {
                assert_eq!(properties["part"]["state"], "unknown");
            } else {
                assert_eq!(
                    properties["part"]["value"],
                    json!({
                        "manufacturer":"", "part_number":"CONFIGURED-SHELF", "sku":null,
                        "vendor":null, "model":"Configured power shelf", "description":null,
                        "uom":"each", "qty":1, "tags":[], "unit_price":null, "currency":null
                    })
                );
            }
            assert!(properties.get("capacity_bytes_per_second").is_none());
            assert_eq!(detail["related_counts"]["relations"], 0);
        }
        if body["next_cursor"].is_null() {
            break;
        }
        request["cursor"] = body["next_cursor"].clone();
    }
    assert_eq!(listed, equipment);
    assert!(support::session_query(
        &session,
        "inspect",
        json!({"entity": {"kind": "rack_equipment", "path": "foreign"}}),
    )
    .is_err());
}

#[test]
fn racks_are_listable_and_inspectable() {
    let opened = open(true);
    let page = support::session_query(
        &opened.session,
        "list",
        json!({"kinds": ["rack"], "page_size": 10}),
    )
    .unwrap();
    let items = page["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["entity"], json!({"kind":"rack","path":"rack"}));
    assert_eq!(
        items[0]["source_refs"][0]["selector"]["collection"],
        "term.racks"
    );
    let detail = support::session_inspect(&opened.session, json!({"kind":"rack","path":"rack"}));
    let properties = &detail["properties"];
    assert_eq!(properties["node_kind"]["value"], "rack");
    assert_eq!(
        properties["hierarchy_ancestry"]["value"],
        json!([{"path": "rack", "parent_path": null, "kind": "rack"}])
    );
    assert_eq!(properties["specification_id"]["value"], "rack.v1");
    assert_eq!(properties["specification_sha256"]["state"], "known");
    assert_eq!(detail["related_counts"]["relations"], 0);
}
