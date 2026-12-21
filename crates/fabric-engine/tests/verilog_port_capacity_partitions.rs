#![cfg(feature = "verilog")]
use serde_json::{json, Value};

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    std::fs::copy(source.join("design.json"), dir.path().join("design.json")).unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec="example.server.v1" *) module server(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec="example.fiber.v1" *) module fiber(inout wire a,b); endmodule
module design;
 wire [1:0] l,r;
 server left(.uplink(l)); server right(.uplink(r));
 fiber cable0(.a(l[0]),.b(r[0])); fiber cable1(.a(l[1]),.b(r[1]));
endmodule
"#,
    )
    .unwrap();
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    let server = &mut specs["components"][0];
    server["interfaces"]["uplink"]["binding"]["terminals"] = json!(["face0", "face1"]);
    server["terminals"] = json!([
        {"id":"face0","logical_index":0,"connector":"Mpo8","modes":["eth100"]},
        {"id":"face1","logical_index":1,"connector":"Mpo8","modes":["eth100"]}
    ]);
    server["port_capacity_partitions"] = json!([{
        "id":"osfp0","form_factor":"OSFP-XD","capacity_bps":800000000000_u64,
        "slices":[{"terminal":"face0","capacity_bps":400000000000_u64},{"terminal":"face1","capacity_bps":400000000000_u64}],
        "lane_mapping_unknown":"No exact product or lane mapping supplied by generic source"
    }]);
    for spec in specs["components"].as_array_mut().unwrap() {
        spec["modes"][0]["rate_bps"] = json!({"literal":400000000000_u64});
        spec["modes"][0].as_object_mut().unwrap().remove("lanes");
        for t in spec["terminals"].as_array_mut().unwrap() {
            t["connector"] = json!("Mpo8");
        }
    }
    specs["components"][1]["cable"]["positions"] = json!({"literal":8});
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    dir
}
#[test]
fn native_fixed_partition_preserves_two_real_faces_and_unknown_lane_mapping() {
    let dir = project();
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(compiled.fabric.computes.len(), 2);
    assert_eq!(compiled.fabric.connections.len(), 2);
    for device in &compiled.fabric.computes {
        assert_eq!(
            device.ports.len(),
            2,
            "parent does not become a third network terminal"
        );
        let partition =
            &compiled.fabric.device_hardware_facts[&device.path].port_capacity_partitions[0];
        assert_eq!(partition.id, format!("{}/osfp0", device.path));
        assert_eq!(partition.capacity_bps, 800000000000);
        assert_eq!(
            partition.slices.iter().map(|s| s.capacity_bps).sum::<u64>(),
            partition.capacity_bps
        );
        assert_eq!(
            partition
                .slices
                .iter()
                .map(|s| s.terminal.as_str())
                .collect::<Vec<_>>(),
            device
                .ports
                .iter()
                .map(|p| p.path.as_str())
                .collect::<Vec<_>>()
        );
    }
    for connection in &compiled.fabric.connections {
        assert_eq!(connection.positions, 8);
    }
    for config in compiled.link_configurations().values() {
        assert_eq!(config.rate_bps, Some(400000000000));
    }
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    fabric_model::materialized::validate_materialized_identities(&view).unwrap();
    for device in &view.devices {
        assert_eq!(
            device
                .hardware_facts
                .as_ref()
                .unwrap()
                .port_capacity_partitions,
            compiled.fabric.device_hardware_facts[&device.path].port_capacity_partitions
        );
    }
    compiled.assert_round_trip();

    for mutation in ["bound_rate", "source_partition"] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(
                copy.path().join(fabric_engine::model_store::MODEL_FILE),
            )
            .unwrap();
            let changed = match mutation {
                "bound_rate" => db
                    .execute(
                        "UPDATE component_binding SET value = replace(value, '400000000000', '800000000000') WHERE value LIKE '%400000000000%'",
                        [],
                    )
                    .unwrap(),
                "source_partition" => db
                    .execute(
                        "UPDATE component_specification SET value = replace(value, '400000000000', '800000000000') WHERE id LIKE 'example.server.v1%'",
                        [],
                    )
                    .unwrap(),
                _ => unreachable!(),
            };
            assert!(changed > 0);
        }
        assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
        crate::phys::reseal(copy.path());
        let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
        assert!(
            fabric_engine::model_store::physical::load_primary(&db).is_err(),
            "{mutation}"
        );
    }
    for mutation in ["capacity", "owner"] {
        let mut altered = view.clone();
        let partition = &mut altered.devices[0]
            .hardware_facts
            .as_mut()
            .unwrap()
            .port_capacity_partitions[0];
        if mutation == "capacity" {
            partition.capacity_bps += 1;
        } else {
            partition.slices[0].terminal = "absent/face".into();
        }
        assert!(fabric_model::materialized::validate_materialized_identities(&altered).is_err());
    }
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &view).is_empty());
    let mut forged = view.clone();
    // Arithmetic still holds, so only comparison to source catches this change.
    let partition = &mut forged.devices[0]
        .hardware_facts
        .as_mut()
        .unwrap()
        .port_capacity_partitions[0];
    partition.slices[0].capacity_bps += 1;
    partition.slices[1].capacity_bps -= 1;
    fabric_model::materialized::validate_materialized_identities(&forged).unwrap();
    assert!(
        !fabric_trust::validate_materialized(&compiled.fabric, &forged).is_empty(),
        "materialized partition mutation was accepted against source"
    );
    let mut reordered = view.clone();
    reordered.devices.reverse();
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &reordered).is_empty());
    for mutation in ["missing", "reordered_slices", "unknown_reason"] {
        let mut changed = view.clone();
        let facts = &mut changed.devices[0].hardware_facts;
        match mutation {
            "missing" => *facts = None,
            "reordered_slices" => facts.as_mut().unwrap().port_capacity_partitions[0]
                .slices
                .reverse(),
            "unknown_reason" => {
                facts.as_mut().unwrap().port_capacity_partitions[0].lane_mapping_unknown =
                    "another source".into()
            }
            _ => unreachable!(),
        }
        assert!(
            !fabric_trust::validate_materialized(&compiled.fabric, &changed).is_empty(),
            "{mutation}"
        );
    }
    let before = fabric_trust::fabric_def_identity(&compiled.fabric).unwrap();
    let mut changed = compiled.fabric.clone();
    changed
        .device_hardware_facts
        .get_mut("left")
        .unwrap()
        .port_capacity_partitions[0]
        .lane_mapping_unknown
        .push_str("; revision2");
    assert_ne!(before, fabric_trust::fabric_def_identity(&changed).unwrap());
}

#[test]
fn persisted_configured_rate_cannot_exceed_partition_slice() {
    let dir = project();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for spec in specs["components"].as_array_mut().unwrap() {
        spec["modes"][0]["rate_bps"] = json!({"literal": 800000000000_u64});
    }
    std::fs::write(&path, specs.to_string()).unwrap();
    assert!(
        crate::phys::build(&dir.path().join("design.v")).is_err(),
        "configured 800G rate was accepted on fixed 400G slice"
    );
}

/// RT-ARCH-766 (F5): tests/fixtures/verilog/direct with a 100 Mb/s, 2.5 Gb/s
/// or 5 Gb/s cage, mode and installed module on each server lowers the exact
/// capacity in bit/s (RT-ARCH-764 766 review: one case per sub-gigabit and
/// fractional-gigabit rate). The rates are test inputs, not sourced hardware
/// facts.
#[test]
fn installed_sub_and_fractional_gigabit_transceivers_lower_exact_capacity_bps() {
    for rate in [100_000_000_u64, 2_500_000_000, 5_000_000_000] {
        installed_transceiver_lowers_exact_capacity_bps(rate);
    }
}

fn installed_transceiver_lowers_exact_capacity_bps(rate: u64) {
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    for file in ["design.json", "design.v"] {
        std::fs::copy(source.join(file), dir.path().join(file)).unwrap();
    }
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    for spec in specs["components"].as_array_mut().unwrap() {
        spec["modes"][0]["rate_bps"] = json!({ "literal": rate });
    }
    let server = &mut specs["components"][0];
    server["port_capacity_partitions"] = json!([{
        "id":"sfp0","form_factor":"SFP","capacity_bps":rate,
        "slices":[{"terminal":"nic0","capacity_bps":rate}],
        "lane_mapping_unknown":"No conductor map"
    }]);
    server["transceivers"] = json!([{"id":"xcvr0","partition":"sfp0","port_index":0}]);
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();

    let compiled = crate::phys::build(&dir.path().join("design.v"))
        .unwrap_or_else(|error| panic!("{rate} bit/s fixture: {error:#}"));
    assert_eq!(compiled.fabric.transceivers.len(), 2, "{rate} bit/s");
    for transceiver in &compiled.fabric.transceivers {
        assert_eq!(transceiver.capacity_bps, rate, "{}", transceiver.id);
    }
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    assert_eq!(view.transceivers.len(), 2, "{rate} bit/s");
    assert!(
        view.transceivers.iter().all(|t| t.capacity_bps == rate),
        "{rate} bit/s"
    );
    assert!(
        fabric_trust::validate_materialized(&compiled.fabric, &view).is_empty(),
        "{rate} bit/s"
    );
    compiled.assert_round_trip();
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        compiled.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{rate} bit/s routes: {error:#}"));
}
