#![cfg(feature = "verilog")]
use crate::phys;
use fabric_engine::model_store::{physical, MODEL_FILE};
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};
use std::{fs, path::Path};

#[test]
fn authored_topology_roles_survive_lowering_and_source_free_admission() {
    let dir = tempfile::tempdir().unwrap();
    let original =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    fs::copy(original.join("design.json"), dir.path().join("design.json")).unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec="example.server.v1" *) module server(inout wire [3:0] uplink); endmodule
(* blackbox, rt_spec="example.switch.v1" *) module network_switch(inout wire [3:0] uplink); endmodule
(* blackbox, rt_spec="example.fiber.v1" *) module fiber(inout wire a,b); endmodule
module design;
    wire [3:0] a,b;
    server left(.uplink(a)); network_switch right(.uplink(b));
    genvar i;
    generate for(i=0;i<4;i=i+1) begin:links
        fiber cable(.a(a[i]),.b(b[i]));
    end endgenerate
endmodule
"#,
    )
    .unwrap();
    let mut specs: Value =
        serde_json::from_slice(&fs::read(original.join("devices.json")).unwrap()).unwrap();
    let server = &mut specs["components"][0];
    server["interfaces"]["uplink"]["binding"]["terminals"] = json!(["p0", "p1", "p2", "p3"]);
    let template = server["terminals"][0].clone();
    server["terminals"] = json!(["up", "down", "fabric", "omitted"]
        .iter()
        .enumerate()
        .map(|(i, direction)| {
            let mut terminal = template.clone();
            terminal["id"] = json!(format!("p{i}"));
            terminal["logical_index"] = json!(i);
            if *direction != "omitted" {
                terminal["topology_direction"] = json!(direction);
            }
            terminal
        })
        .collect::<Vec<_>>());
    let mut switch = server.clone();
    switch["id"] = json!("example.switch.v1");
    switch["kind"] = json!("switch");
    switch["switch_tier"] = json!("leaf");
    specs["components"].as_array_mut().unwrap().push(switch);
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();

    let entry = dir.path().join("design.v");
    let compiled = phys::build(&entry).unwrap();
    for ports in compiled
        .fabric
        .computes
        .iter()
        .map(|d| &d.ports)
        .chain(compiled.fabric.switches.iter().map(|d| &d.ports))
    {
        assert_eq!(
            serde_json::to_value(ports.iter().map(|p| p.direction).collect::<Vec<_>>()).unwrap(),
            json!(["Up", "Down", "Fabric", "Fabric"])
        );
    }
    assert_eq!(compiled.fabric.computes.len(), 1);
    assert_eq!(compiled.fabric.switches.len(), 1);
    assert_eq!(compiled.fabric.connections.len(), 4);

    for kind in ["computes", "switches"] {
        for (index, replacement) in [(0, "Fabric"), (1, "Up"), (2, "Down"), (3, "Up")] {
            let copy = compiled.clone_archive();
            {
                let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
                let pointer = format!("$.ports[{index}].direction");
                db.execute(
                    "UPDATE physical_fact SET value = json_set(value, ?1, ?2) WHERE collection = ?3",
                    rusqlite::params![pointer, replacement, kind],
                )
                .unwrap();
            }
            assert!(
                physical::open_archive(copy.path()).is_err(),
                "unresealed {kind}[{index}]={replacement}"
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
                    "resealed {kind}[{index}]={replacement}"
                );
            }
        }
    }

    // A switch's authored placement role is part of the captured facts too.
    // Port inventory and cable connectivity are unchanged by this corruption.
    for tamper in ["physical_fact", "specification"] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            match tamper {
                "physical_fact" => {
                    db.execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.tier', 'core') WHERE collection = 'switches'",
                        [],
                    )
                    .unwrap();
                }
                "specification" => {
                    let mut sw = compiled.component_specifications["example.switch.v1"].clone();
                    sw["switch_tier"] = json!("core");
                    db.execute(
                        "UPDATE component_specification SET value = ?1 WHERE id = 'example.switch.v1'",
                        [sw.to_string()],
                    )
                    .unwrap();
                }
                _ => unreachable!(),
            }
        }
        assert!(
            physical::open_archive(copy.path()).is_err(),
            "unresealed {tamper}"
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
                "resealed {tamper}"
            );
        }
    }

    dir.close().unwrap();
    compiled.assert_round_trip();
}
