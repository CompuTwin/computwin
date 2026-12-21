use fabric_verilog::specification::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn document() -> Value {
    json!({"format":"computwin.specifications.v1", "components":[{
        "id":"fixture.server.v1", "revision":"1", "kind":"computer",
        "source":{"title":"Authored fixture", "reference":"fixture:server", "revision":"1"},
        "interfaces":{"uplink":{"direction":"inout","granularity":"link",
            "binding":{"kind":"fixed","terminals":["nic0"]}}},
        "terminals":[{"id":"nic0","modes":["eth100g"],"connector":"lc_duplex"}],
        "modes":[{"id":"eth100g","protocol":"ethernet","rate_bps":{"literal":100000000000_u64},"lanes":{"literal":4}}],
        "facts":{"gpu_count":{"value":{"literal":0},"unit":"count"},
            "capacity":{"value":{"unknown":"product capacity not supplied"},"unit":"bytes"},
            "rack_units":{"value":{"parameter":"HEIGHT_U"},"unit":"rack_units"}}
    }]})
}
fn registry(v: &Value) -> Result<SpecificationRegistry, SpecificationError> {
    SpecificationRegistry::from_json(&v.to_string())
}
fn ports() -> BTreeMap<String, HdlPort> {
    BTreeMap::from([(
        "uplink".into(),
        HdlPort {
            direction: PortDirection::Inout,
            width: 1,
        },
    )])
}
fn params() -> BTreeMap<String, ParameterValue> {
    BTreeMap::from([("HEIGHT_U".into(), ParameterValue::Integer(2))])
}

#[test]
fn explicit_terminal_topology_direction_is_independent_of_hdl_direction() {
    for direction in ["up", "down", "fabric"] {
        let mut doc = document();
        doc["components"][0]["terminals"][0]["logical_index"] = json!(0);
        doc["components"][0]["terminals"][0]["topology_direction"] = json!(direction);
        let bound = registry(&doc)
            .unwrap()
            .bind("fixture.server.v1", &ports(), &params())
            .unwrap();
        let serialized = serde_json::to_value(&bound.specification).unwrap();
        assert_eq!(serialized["terminals"][0]["topology_direction"], direction);
        assert_eq!(serialized["interfaces"]["uplink"]["direction"], "inout");
    }
    for invalid in ["input", "output", "uplink", "guess"] {
        let mut doc = document();
        doc["components"][0]["terminals"][0]["topology_direction"] = json!(invalid);
        assert!(registry(&doc).is_err(), "accepted invalid role {invalid}");
    }
}

#[test]
fn topology_direction_requires_a_logical_device_terminal() {
    let mut doc = document();
    doc["components"][0]["terminals"][0]["topology_direction"] = json!("up");
    let error = registry(&doc).unwrap_err().to_string();
    assert!(error.contains("topology direction"), "{error}");
    let mut doc = document();
    doc["components"][0]["kind"] = json!("nic");
    doc["components"][0]["terminals"][0]["logical_index"] = json!(0);
    registry(&doc).expect("otherwise-valid generic NIC fixture");
    doc["components"][0]["terminals"][0]["topology_direction"] = json!("up");
    let error = registry(&doc).unwrap_err().to_string();
    assert!(error.contains("topology direction"), "{error}");
}

#[test]
fn authored_zero_unknown_and_parameter_facts_remain_distinct() {
    let bound = registry(&document())
        .unwrap()
        .bind("fixture.server.v1", &ports(), &params())
        .unwrap();
    assert_eq!(bound.facts["gpu_count"].value, Some(0));
    assert_eq!(bound.facts["capacity"].value, None);
    assert_eq!(bound.facts["rack_units"].value, Some(2));
    assert_eq!(bound.modes["eth100g"].rate_bps, Some(100_000_000_000));
    assert_eq!(bound.modes["eth100g"].lanes, Some(4));
}

#[test]
fn duplicate_specification_ids_and_cross_file_replacements_fail() {
    let mut doc = document();
    let duplicate = doc["components"][0].clone();
    doc["components"].as_array_mut().unwrap().push(duplicate);
    assert!(
        registry(&doc).is_err(),
        "duplicate specification IDs were silently overwritten"
    );
    let mut first = registry(&document()).unwrap();
    assert!(first.merge(registry(&document()).unwrap()).is_err());
}

#[test]
fn exact_hdl_interfaces_reject_missing_extra_wrong_width_and_direction() {
    let specs = registry(&document()).unwrap();
    assert!(specs
        .bind("fixture.server.v1", &BTreeMap::new(), &params())
        .is_err());
    let mut p = ports();
    p.insert(
        "invented".into(),
        HdlPort {
            direction: PortDirection::Inout,
            width: 1,
        },
    );
    assert!(specs.bind("fixture.server.v1", &p, &params()).is_err());
    for port in [
        HdlPort {
            direction: PortDirection::Inout,
            width: 2,
        },
        HdlPort {
            direction: PortDirection::Input,
            width: 1,
        },
    ] {
        assert!(specs
            .bind(
                "fixture.server.v1",
                &BTreeMap::from([("uplink".into(), port)]),
                &params()
            )
            .is_err());
    }
}

#[test]
fn pin_maps_reject_missing_terminals_and_duplicate_physical_occupancy() {
    let mut doc = document();
    doc["components"][0]["interfaces"]["uplink"]["binding"]["terminals"] = json!(["absent"]);
    assert!(registry(&doc).is_err());
    let mut doc = document();
    doc["components"][0]["interfaces"]["second"] =
        doc["components"][0]["interfaces"]["uplink"].clone();
    assert!(
        registry(&doc).is_err(),
        "two interfaces occupy the same physical terminal"
    );
    let mut doc = document();
    let duplicate = doc["components"][0]["terminals"][0].clone();
    doc["components"][0]["terminals"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    assert!(registry(&doc).is_err());
}

#[test]
fn unsupported_units_modes_and_unknown_metadata_fail_closed() {
    let mut doc = document();
    doc["components"][0]["facts"]["capacity"]["unit"] = json!("count");
    assert!(registry(&doc).is_err());
    let mut doc = document();
    doc["components"][0]["terminals"][0]["modes"] = json!(["invented"]);
    assert!(registry(&doc).is_err());
    let mut doc = document();
    doc["components"][0]["rt_capacity_guess"] = json!(42);
    assert!(registry(&doc).is_err());
    let mut doc = document();
    doc["format"] = json!("computwin.specifications.v99");
    assert!(registry(&doc).is_err());
}

#[test]
fn explicit_parameter_references_do_not_evaluate_strings_or_missing_values() {
    let specs = registry(&document()).unwrap();
    for p in [
        BTreeMap::new(),
        BTreeMap::from([("HEIGHT_U".into(), ParameterValue::String("1+1".into()))]),
        BTreeMap::from([("HEIGHT_U".into(), ParameterValue::Integer(-1))]),
    ] {
        assert!(specs.bind("fixture.server.v1", &ports(), &p).is_err());
    }
}

#[test]
fn port_pools_require_known_distinct_candidates_and_sufficient_cardinality() {
    let mut doc = document();
    doc["components"][0]["interfaces"]["uplink"]["binding"] =
        json!({"kind":"pool","allowed":["nic0"],"width":1});
    assert!(registry(&doc)
        .unwrap()
        .bind("fixture.server.v1", &ports(), &params())
        .is_ok());
    doc["components"][0]["interfaces"]["uplink"]["binding"]["width"] = json!(2);
    assert!(registry(&doc).is_err());
    doc["components"][0]["interfaces"]["uplink"]["binding"] =
        json!({"kind":"pool","allowed":["invented"],"width":1});
    assert!(registry(&doc).is_err());
}

#[test]
fn socket_and_die_are_distinct_kinds_not_inferred_from_names() {
    let mut doc = document();
    doc["components"][0]["kind"] = json!("socket");
    let socket = registry(&doc)
        .unwrap()
        .bind("fixture.server.v1", &ports(), &params())
        .unwrap();
    assert_eq!(socket.specification.kind, ComponentKind::Socket);
    doc["components"][0]["kind"] = json!("die");
    let die = registry(&doc)
        .unwrap()
        .bind("fixture.server.v1", &ports(), &params())
        .unwrap();
    assert_eq!(die.specification.kind, ComponentKind::Die);
}

#[test]
fn scalar_references_are_exclusive_and_u64_overflow_is_rejected() {
    let mut doc = document();
    doc["components"][0]["facts"]["capacity"]["value"] =
        json!({"literal":0,"parameter":"CAPACITY"});
    assert!(registry(&doc).is_err());
    let oversized = document()
        .to_string()
        .replace("100000000000", "18446744073709551616");
    assert!(SpecificationRegistry::from_json(&oversized).is_err());
    let mut doc = document();
    doc["components"][0]["modes"][0]["lanes"] = json!({"parameter":"LANES"});
    let mut p = params();
    p.insert("LANES".into(), ParameterValue::Integer(0));
    assert!(registry(&doc)
        .unwrap()
        .bind("fixture.server.v1", &ports(), &p)
        .is_err());
}

#[test]
fn cable_stock_and_bound_facts_survive_language_independent_serialization() {
    let mut doc = document();
    let spec = &mut doc["components"][0];
    spec["kind"] = json!("cable");
    spec["cable"] = json!({"medium":"fiber","positions":{"literal":2}});
    spec["facts"]["length"] = json!({"value":{"literal":1000},"unit":"millimeters"});
    let bound = registry(&doc)
        .unwrap()
        .bind("fixture.server.v1", &ports(), &params())
        .unwrap();
    assert_eq!(bound.cable.as_ref().unwrap().positions, Some(2));
    assert_eq!(bound.facts["length"].value, Some(1000));
    let serialized = serde_json::to_string(&bound).unwrap();
    assert_eq!(
        serde_json::from_str::<BoundSpecification>(&serialized).unwrap(),
        bound
    );
    doc["components"][0]["kind"] = json!("computer");
    assert!(registry(&doc).is_err());
}

#[test]
fn wrapper_exports_preserve_child_identity_and_reject_duplicate_ownership() {
    let mut doc = document();
    doc["components"][0]["terminals"][0]["export"] =
        json!({"instance":["board","nic"],"interface":"uplink","bit":0});
    doc["components"][0]["terminals"][0]["logical_index"] = json!(0);
    let specs = registry(&doc).unwrap();
    let bound = specs
        .bind("fixture.server.v1", &ports(), &params())
        .unwrap();
    assert_eq!(
        bound.specification.terminals[0]
            .export
            .as_ref()
            .unwrap()
            .instance,
        vec!["board", "nic"]
    );
    let mut duplicate = doc["components"][0]["terminals"][0].clone();
    duplicate["id"] = json!("nic1");
    duplicate["logical_index"] = json!(1);
    doc["components"][0]["terminals"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    assert!(
        registry(&doc).is_err(),
        "two wrapper terminals cannot own the same child terminal"
    );
}

#[test]
fn containment_checks_both_parent_and_child_permissions() {
    let mut doc = document();
    doc["components"][0]["containment"] = json!({"allowed_children":["socket"]});
    let registry = registry(&doc).unwrap();
    let parent = &registry.components["fixture.server.v1"];
    let mut child = parent.clone();
    child.kind = ComponentKind::Socket;
    child.containment = Containment {
        allowed_parents: vec![ComponentKind::Computer],
        allowed_children: vec![],
    };
    assert!(parent.validate_child(&child).is_ok());
    child.kind = ComponentKind::Core;
    assert!(parent.validate_child(&child).is_err());
    child.kind = ComponentKind::Socket;
    child.containment.allowed_parents = vec![ComponentKind::Board];
    assert!(parent.validate_child(&child).is_err());
}

#[test]
fn lane_group_and_breakout_mappings_require_reciprocal_distinct_terminals() {
    let mut doc = document();
    doc["components"][0]["terminals"][0]["lane_group"] = json!("lane0");
    doc["components"][0]["lane_groups"] = json!([{"id":"lane0","terminals":["nic0"]}]);
    assert!(registry(&doc).is_ok());
    doc["components"][0]["lane_groups"][0]["terminals"] = json!(["missing"]);
    assert!(registry(&doc).is_err());
    let mut doc = document();
    doc["components"][0]["breakouts"] =
        json!([{"id":"split","upstream":"nic0","downstream":["nic0"]}]);
    assert!(registry(&doc).is_err());
    doc["components"][0]["terminals"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"branch0","modes":["eth100g"]}));
    doc["components"][0]["breakouts"][0]["downstream"] = json!(["branch0"]);
    assert!(registry(&doc).is_ok());
}

#[test]
fn duplicate_json_interface_names_do_not_silently_replace_pin_maps() {
    let raw = document().to_string();
    let repeated = raw.replace("\"interfaces\":{", "\"interfaces\":{\"uplink\":{\"direction\":\"inout\",\"granularity\":\"link\",\"binding\":{\"kind\":\"fixed\",\"terminals\":[\"invented\"]}},");
    assert!(SpecificationRegistry::from_json(&repeated).is_err());
}

#[test]
fn internal_links_and_configured_numa_are_explicit_not_external_cables() {
    let mut doc = document();
    let link = &mut doc["components"][0];
    link["kind"] = json!("internal_link");
    link["internal_link"] = json!({"protocol":"pcie","mode":"pcie4x8","topology":"point_to_point","bidirectional":true});
    link["modes"] =
        json!([{"id":"pcie4x8","protocol":"pcie","generation":4,"lanes":{"literal":8}}]);
    link["terminals"][0]["modes"] = json!(["pcie4x8"]);
    assert!(
        registry(&doc).is_ok(),
        "explicit internal link schema is required"
    );
    doc["components"][0]["internal_link"]["protocol"] = json!("ddr");
    assert!(registry(&doc).is_err());
    let mut doc = document();
    doc["components"][0]["numa"] = json!({"sockets":[{"id":"s0","path":["socket0"]}],"domains":[{"id":"n0","socket_id":"s0","cpu":[{"path":["socket0","cpu"]}],"memory":[],"devices":[{"path":["socket0","gpu"],"when":{"parameter":"GPUS","equals":2}}]}]});
    let mut p = params();
    p.insert("GPUS".into(), ParameterValue::Integer(0));
    let bound = registry(&doc)
        .unwrap()
        .bind("fixture.server.v1", &ports(), &p)
        .unwrap();
    let serialized = serde_json::to_value(bound).unwrap();
    assert_eq!(serialized["numa"]["domains"][0]["devices"], json!([]));
}

#[test]
fn power_basis_is_explicit_typed_and_optional_for_unbudgeted_inventory() {
    let mut input = document();
    input["components"][0]["facts"]["power"] =
        json!({"value":{"literal":1000},"unit":"milliwatts"});
    let registry = SpecificationRegistry::from_json(&input.to_string()).unwrap();
    assert_eq!(
        registry.components["fixture.server.v1"].facts.power_basis,
        None
    );
    for (value, expected) in [
        ("configured", PowerBasis::Configured),
        ("rated", PowerBasis::Rated),
    ] {
        input["components"][0]["facts"]["power_basis"] = json!(value);
        let registry = SpecificationRegistry::from_json(&input.to_string()).unwrap();
        assert_eq!(
            registry.components["fixture.server.v1"].facts.power_basis,
            Some(expected)
        );
    }
    input["components"][0]["facts"]["power_basis"] = json!("estimated_workload");
    assert!(SpecificationRegistry::from_json(&input.to_string()).is_err());
}

#[test]
fn specifications_v1_is_read_and_any_other_format_is_rejected_with_the_common_message() {
    let mut doc = document();
    doc["format"] = json!("computwin.specifications.v1");
    assert!(registry(&doc).is_ok());
    for found in [
        "computwin.specifications.v2",
        "computwin.specifications.v0",
        "racktwin.specifications.v1",
        "",
    ] {
        doc["format"] = json!(found);
        let error = registry(&doc)
            .err()
            .expect("another format is rejected")
            .to_string();
        assert!(
            error.contains(&format!(
                "format: found {found}, accepted computwin.specifications.v1"
            )),
            "{error}"
        );
    }
}
