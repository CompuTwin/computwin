use super::{physical, MODEL_FILE};
use fabric_model::optical::ConstraintMode;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::fs;

#[test]
fn folded_rack_weights_tile_runs_and_intra_class_port_faces_verify_and_reject_tamper() {
    let dir = tempfile::tempdir().unwrap();
    let source = json!({"title":"Configured fixture","reference":"https://example.invalid/fixture","revision":"2026-01-01"});
    let mode = json!({"id":"eth100","generation":1,"protocol":"ethernet","rate_bps":{"literal":100_000_000_000u64},"lanes":{"literal":1}});
    fs::write(
        dir.path().join("devices.json"),
        json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[],
                 "physical_context":{"facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]}},
                 "facts":{}},
                {"id":"fx.row.v1","revision":"1","kind":"row","source":source,"modes":[],
                 "rack_facing":"+z"},
                {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
                 "rack_geometry":{"u_pitch_mm":"44.45","u_origin_mm":"0"},
                 "facts":{
                     "rack_units":{"value":{"literal":10},"unit":"rack_units"},
                     "width":{"value":{"literal":600},"unit":"millimeters"},
                     "depth":{"value":{"literal":1000},"unit":"millimeters"},
                     "height":{"value":{"literal":600},"unit":"millimeters"}
                 }},
                {"id":"fx.dev.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode.clone()],
                 "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
                 "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}],
                 "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
                 "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
                {"id":"fx.cable.v1","revision":"1","kind":"cable","source":source,"modes":[mode],
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                              {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":200},"unit":"millimeters"}}}
            ]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"(* blackbox, rt_spec = "fx.dev.v1" *) module dev(inout wire p); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  wire wa, wb;
  dev right_a(.p(wa));
  dev sw_a(.p(wb));
  cab c_ra(.a(wa), .b(wb));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod;
  rack_mod rack();
endmodule
module row_cell;
  row_mod row();
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  genvar i;
  generate for (i = 0; i < 64; i = i + 1) begin : r
row_cell cell_inst();
  end endgenerate
endmodule
module design; site_mod site(); endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        "current_block row_cell {\n\
           set_property RT_ROW [get_cells row] [get_cells row/rack]\n\
           set_property RT_POSITION_MM {1000 2000 1000} [get_cells row/rack]\n\
         }\n\
         current_block rack_mod {\n\
           create_network_domain link\n\
           set_property RT_REACHABILITY_TERMINALS [concat [get_pins right_a/p] [get_pins sw_a/p]] [get_domains link]\n\
           set_property RT_RACK_U 1 [get_cells sw_a]\n\
           set_property RT_ALLOWED_RACK_U {2 8} [get_cells right_a]\n\
           set_property RT_PREFERRED_RACK_U {8 2} [get_cells right_a]\n\
         }\n",
    )
    .unwrap();
    let entry = dir.path().join("design.json");
    fs::write(
        &entry,
        json!({
            "format":"computwin.design.v1","top":"design","sources":["design.v"],
            "specifications":["devices.json"],"constraints":["constraints.tcl"],
            "objectives":["RT_PREFERRED_RACK_U"]
        })
        .to_string(),
    )
    .unwrap();

    let hold = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&entry, hold.path(), ConstraintMode::Strict, false).unwrap();
    let sqlite = hold.path().join(MODEL_FILE);
    let db = physical::open_sealed(&sqlite, &built.seal).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let rack_term = stored
        .model
        .terms
        .iter()
        .find_map(|(k, t)| (t.label == "rack_mod" && t.variant_of.is_none()).then_some(*k))
        .unwrap();
    assert_eq!(stored.model.placement_counts[&rack_term], 64);
    let resolution = stored.producer["resolution"].clone();
    let cands = resolution["candidates"].as_array().unwrap();
    let win_idx = cands.iter().position(|c| c["feasible"] == true).unwrap();
    assert_eq!(
        cands[win_idx]["objective_ranks"][0],
        json!({"tile_runs": [{"ranks": [1], "count": "64"}]})
    );

    let check_tamper = |name: &str, mutate: &dyn Fn(&Connection)| {
        let copy = hold.path().join(name);
        fs::copy(&sqlite, &copy).unwrap();
        {
            let conn = Connection::open(&copy).unwrap();
            mutate(&conn);
        }
        let resealed = physical::seal(&copy).unwrap();
        let reopened = physical::open_sealed(&copy, &resealed).unwrap();
        assert!(
            physical::load_primary(&reopened).is_err(),
            "expected tamper rejection for {name}"
        );
    };

    // 1. Tamper folded rack placement weight in physical_term
    check_tamper("t_weight.sqlite", &|conn| {
        let updated = conn
            .execute(
                "UPDATE physical_term SET placements='63' WHERE definition='rack_mod'",
                [],
            )
            .unwrap();
        assert!(updated > 0);
    });

    // 2. Tamper tile_runs count in resolution assessment
    check_tamper("t_tiles.sqlite", &|conn| {
        let mut forged = resolution.clone();
        forged["candidates"][win_idx]["objective_ranks"][0]["tile_runs"][0]["count"] = json!("63");
        let updated = conn
            .execute(
                "UPDATE assessment SET result=?1 WHERE name='resolution'",
                [forged.to_string()],
            )
            .unwrap();
        assert_eq!(updated, 1);
    });

    // 3. Tamper PortFaces in physical_fact on Folded intra-class moving face
    check_tamper("t_face.sqlite", &|conn| {
        let rows: Vec<(u32, String, String)> = conn
            .prepare(
                "SELECT term, key, value FROM physical_fact WHERE collection='port_faces' AND key LIKE '%/nic0'",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(!rows.is_empty());
        for (term, key, val) in rows {
            let mut parsed: Value = serde_json::from_str(&val).unwrap();
            parsed["y_nm"] = json!(99_000_000);
            conn.execute(
                "UPDATE physical_fact SET value=?1 WHERE term=?2 AND collection='port_faces' AND key=?3",
                rusqlite::params![parsed.to_string(), term, key],
            )
            .unwrap();
        }
    });

    // 4. Flip rejected reach candidate to feasible: true
    let rej_idx = cands.iter().position(|c| c["feasible"] == false).unwrap();
    check_tamper("t_flip.sqlite", &|conn| {
        let mut forged = resolution.clone();
        let target = &mut forged["candidates"][rej_idx];
        target["feasible"] = json!(true);
        target["objective_ranks"] = cands[win_idx]["objective_ranks"].clone();
        target["rejection"] = Value::Null;
        target["constraint_failure"] = Value::Null;
        let updated = conn
            .execute(
                "UPDATE assessment SET result=?1 WHERE name='resolution'",
                [forged.to_string()],
            )
            .unwrap();
        assert_eq!(updated, 1);
    });
}
