use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};
fn document() -> Value {
    json!({"format":"computwin.specifications.v1","components":[{
        "id":"fixture.leaf.v1", "revision":"1", "kind":"switch", "switch_tier":"leaf",
        "source":{"title":"Source datacenter configured port envelope","reference":"fixture","revision":"1"},
        "interfaces":{"faces":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["face0","face1"]}}},
        "terminals":[{"id":"face0","logical_index":0,"connector":"mpo8","modes":["eth400g"]},{"id":"face1","logical_index":1,"connector":"mpo8","modes":["eth400g"]}],
        "modes":[{"id":"eth400g","protocol":"ethernet","rate_bps":{"literal":400000000000_u64}}],"facts":{}
    }]})
}
fn partition() -> Value {
    json!({"id":"osfp0","form_factor":"OSFP-XD","capacity_bps":800000000000_u64,
        "slices":[{"terminal":"face0","capacity_bps":400000000000_u64},{"terminal":"face1","capacity_bps":400000000000_u64}],
        "lane_mapping_unknown":"Generic source does not identify a product or lane map"})
}
#[test]
fn ordinary_two_terminal_specification_remains_valid() {
    SpecificationRegistry::from_json(&document().to_string()).unwrap();
}
#[test]
fn fixed_parent_capacity_partition_is_a_typed_specification_fact() {
    let mut value = document();
    value["components"][0]["port_capacity_partitions"] = json!([partition()]);
    let registry = SpecificationRegistry::from_json(&value.to_string()).unwrap();
    let actual = serde_json::to_value(&registry.components["fixture.leaf.v1"]).unwrap();
    assert!(actual.to_string().contains("lane_mapping_unknown"));
}

#[test]
fn partitions_reject_invalid_arithmetic_membership_ownership_and_rates() {
    for mutation in [
        "under",
        "over",
        "overflow",
        "duplicate",
        "overlap",
        "missing",
        "parent_terminal",
        "empty_reason",
        "kind",
        "unknown_rate",
        "excess_rate",
    ] {
        let mut value = document();
        value["components"][0]["port_capacity_partitions"] = json!([partition()]);
        let spec = &mut value["components"][0];
        match mutation {
            "under" => {
                spec["port_capacity_partitions"][0]["capacity_bps"] = json!(900000000000_u64)
            }
            "over" => spec["port_capacity_partitions"][0]["capacity_bps"] = json!(700000000000_u64),
            "overflow" => {
                spec["port_capacity_partitions"][0]["slices"][0]["capacity_bps"] = json!(u64::MAX)
            }
            "duplicate" => {
                spec["port_capacity_partitions"][0]["slices"][1]["terminal"] = json!("face0")
            }
            "overlap" => {
                let mut second = partition();
                second["id"] = json!("other");
                spec["port_capacity_partitions"]
                    .as_array_mut()
                    .unwrap()
                    .push(second);
            }
            "missing" => {
                spec["port_capacity_partitions"][0]["slices"][1]["terminal"] = json!("absent")
            }
            "parent_terminal" => spec["port_capacity_partitions"][0]["id"] = json!("face0"),
            "empty_reason" => {
                spec["port_capacity_partitions"][0]["lane_mapping_unknown"] = json!("")
            }
            "kind" => {
                spec["kind"] = json!("network_asic");
                spec.as_object_mut().unwrap().remove("switch_tier");
            }
            "unknown_rate" => spec["modes"][0]["rate_bps"] = json!({"unknown":"unspecified"}),
            "excess_rate" => spec["modes"][0]["rate_bps"] = json!({"literal":800000000000_u64}),
            _ => unreachable!(),
        }
        let error = SpecificationRegistry::from_json(&value.to_string()).unwrap_err();
        assert!(
            error.to_string().contains("port capacity"),
            "{mutation}: {error}"
        );
    }
}

#[test]
fn parameterized_mode_rates_are_checked_after_exact_binding() {
    use fabric_verilog::specification::{HdlPort, ParameterValue, PortDirection};
    use std::collections::BTreeMap;
    let mut value = document();
    value["components"][0]["port_capacity_partitions"] = json!([partition()]);
    value["components"][0]["modes"][0]["rate_bps"] = json!({"parameter":"RATE"});
    let registry = SpecificationRegistry::from_json(&value.to_string()).unwrap();
    let ports = BTreeMap::from([(
        "faces".into(),
        HdlPort {
            direction: PortDirection::Inout,
            width: 2,
        },
    )]);
    for (rate, valid) in [(400000000000_u64, true), (800000000000, false)] {
        let params = BTreeMap::from([("RATE".into(), ParameterValue::Integer(rate as i64))]);
        assert_eq!(
            registry.bind("fixture.leaf.v1", &ports, &params).is_ok(),
            valid
        );
    }
}

/// RT-ARCH-766 F13 (RT-ARCH-741 inner-chip box 4): a specification error
/// carries its `specification <id>: ` prefix exactly once.
#[test]
fn specification_errors_carry_their_prefix_once() {
    let mut value = document();
    let spec = &mut value["components"][0];
    spec["port_capacity_partitions"] = json!([partition()]);
    spec["kind"] = json!("network_asic");
    spec.as_object_mut().unwrap().remove("switch_tier");
    let error = SpecificationRegistry::from_json(&value.to_string())
        .unwrap_err()
        .to_string();
    assert_eq!(
        error.matches("specification fixture.leaf.v1: ").count(),
        1,
        "{error}"
    );
    assert!(
        error.contains(
            "specification fixture.leaf.v1: port capacity partitions require Computer or Switch ownership"
        ),
        "{error}"
    );
}
