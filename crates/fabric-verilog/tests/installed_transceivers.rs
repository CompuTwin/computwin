use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};

fn document() -> Value {
    json!({"format":"computwin.specifications.v1","components":[{
        "id":"fixture.optic.v1", "revision":"1", "kind":"switch", "switch_tier":"leaf",
        "source":{"title":"Authored installed optic","reference":"fixture","revision":"1"},
        "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["face0","face1"]}}},
        "terminals":[{"id":"face0","logical_index":0,"connector":"Mpo12","modes":["eth400"]},{"id":"face1","logical_index":1,"connector":"Mpo12","modes":["eth400"]}],
        "modes":[{"id":"eth400","protocol":"ethernet","rate_bps":{"literal":400000000000_u64}}],
        "port_capacity_partitions":[{"id":"cage0","form_factor":"OSFP","capacity_bps":800000000000_u64,
          "slices":[{"terminal":"face0","capacity_bps":400000000000_u64},{"terminal":"face1","capacity_bps":400000000000_u64}],"lane_mapping_unknown":"No conductor map"}]
    }]})
}
fn binding() -> Value {
    json!({"id":"xcvr0","partition":"cage0","catalog_ref":"opaque-catalog-key","part_number":"EXACT-OPN","port_index":0,"port_label":"1"})
}
#[test]
fn optional_installed_optic_identity_preserves_exact_catalog_and_part_separately() {
    let mut value = document();
    SpecificationRegistry::from_json(&value.to_string()).unwrap();
    value["components"][0]["transceivers"] = json!([binding()]);
    let registry = SpecificationRegistry::from_json(&value.to_string()).unwrap();
    let result = serde_json::to_value(&registry.components["fixture.optic.v1"]).unwrap();
    assert_eq!(result["transceivers"][0], binding());
}
#[test]
fn installed_optics_reject_inconsistent_or_ambiguous_bindings() {
    for mutation in [
        "id",
        "catalog",
        "part",
        "label",
        "partition",
        "duplicate_id",
        "duplicate_index",
        "duplicate_partition",
        "missing_connector",
        "zero_capacity",
        "kind",
    ] {
        let mut value = document();
        value["components"][0]["transceivers"] = json!([binding()]);
        let spec = &mut value["components"][0];
        match mutation {
            "id" => spec["transceivers"][0]["id"] = json!(""),
            "catalog" => spec["transceivers"][0]["catalog_ref"] = json!(" "),
            "part" => spec["transceivers"][0]["part_number"] = json!(""),
            "label" => spec["transceivers"][0]["port_label"] = json!(""),
            "partition" => spec["transceivers"][0]["partition"] = json!("absent"),
            "duplicate_id" | "duplicate_index" | "duplicate_partition" => {
                let mut second = binding();
                let mut partition = spec["port_capacity_partitions"][0].clone();
                partition["id"] = json!("cage1");
                for i in 0..2 {
                    let mut terminal = spec["terminals"][i].clone();
                    terminal["id"] = json!(format!("face{}", i + 2));
                    terminal["logical_index"] = json!(i + 2);
                    spec["terminals"].as_array_mut().unwrap().push(terminal);
                    partition["slices"][i]["terminal"] = json!(format!("face{}", i + 2));
                }
                spec["interfaces"]["p"]["binding"]["terminals"] =
                    json!(["face0", "face1", "face2", "face3"]);
                spec["port_capacity_partitions"]
                    .as_array_mut()
                    .unwrap()
                    .push(partition);
                if mutation != "duplicate_id" {
                    second["id"] = json!("other");
                }
                if mutation != "duplicate_index" {
                    second["port_index"] = json!(1);
                }
                if mutation != "duplicate_partition" {
                    second["partition"] = json!("cage1");
                }
                spec["transceivers"].as_array_mut().unwrap().push(second);
            }
            "missing_connector" => {
                spec["terminals"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("connector");
            }
            "zero_capacity" => {
                spec["port_capacity_partitions"][0]["capacity_bps"] = json!(0);
                spec["port_capacity_partitions"][0]["slices"][0]["capacity_bps"] = json!(0);
                spec["port_capacity_partitions"][0]["slices"][1]["capacity_bps"] = json!(0);
            }
            "kind" => {
                spec["kind"] = json!("network_asic");
                spec.as_object_mut().unwrap().remove("switch_tier");
            }
            _ => unreachable!(),
        }
        let error = SpecificationRegistry::from_json(&value.to_string())
            .err()
            .unwrap_or_else(|| panic!("accepted {mutation}"));
        // RT-ARCH-764 (766 review): the zero-capacity case must fail on the
        // positive-capacity partition rule, not on some unrelated check.
        if mutation == "zero_capacity" {
            let message = format!("{error:#}");
            assert!(
                message.contains("port capacity partition requires")
                    && message.contains("positive capacity"),
                "zero_capacity failed for another reason: {message}"
            );
        }
    }
}

#[test]
fn unbound_cages_and_unknown_product_identity_do_not_create_facts() {
    let mut value = document();
    value["components"][0]["transceivers"] = json!([{
        "id":"xcvr0", "partition":"cage0", "port_index":0,
        "catalog_ref":"opaque-catalog-key"
    }]);
    let registry = SpecificationRegistry::from_json(&value.to_string()).unwrap();
    let spec = &registry.components["fixture.optic.v1"];
    assert_eq!(spec.transceivers[0].part_number, None);
    assert_eq!(spec.transceivers[0].port_label, None);
    value["components"][0]
        .as_object_mut()
        .unwrap()
        .remove("transceivers");
    let registry = SpecificationRegistry::from_json(&value.to_string()).unwrap();
    assert!(registry.components["fixture.optic.v1"]
        .transceivers
        .is_empty());
}

/// RT-ARCH-766 (F5): installed modules need only a positive bit/s capacity,
/// so 100 Mb/s, 2.5 Gb/s and 5 Gb/s cages take a module. The values are test
/// inputs, not sourced hardware facts.
#[test]
fn installed_optics_accept_sub_gigabit_and_fractional_capacity() {
    let one_face = |capacity: u64| {
        json!({"format":"computwin.specifications.v1","components":[{
            "id":"fixture.optic.v1", "revision":"1", "kind":"switch", "switch_tier":"leaf",
            "source":{"title":"Authored installed optic","reference":"fixture","revision":"1"},
            "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["face0"]}}},
            "terminals":[{"id":"face0","logical_index":0,"connector":"LcDuplex","modes":["eth"]}],
            "modes":[{"id":"eth","protocol":"ethernet","rate_bps":{"literal":capacity}}],
            "port_capacity_partitions":[{"id":"cage0","form_factor":"SFP","capacity_bps":capacity,
              "slices":[{"terminal":"face0","capacity_bps":capacity}],"lane_mapping_unknown":"No conductor map"}],
            "transceivers":[{"id":"xcvr0","partition":"cage0","port_index":0}]
        }]})
    };
    for capacity in [100_000_000_u64, 2_500_000_000, 5_000_000_000] {
        SpecificationRegistry::from_json(&one_face(capacity).to_string())
            .unwrap_or_else(|error| panic!("{capacity} bit/s: {error:#}"));
    }
}
