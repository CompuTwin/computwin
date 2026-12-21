use fabric_design::{
    identity::{HierarchyPath, PathSegment},
    project::ParameterValue,
    root::{StructuralRoot, ROOT_FORMAT},
};
use serde_json::{json, Value};
fn root() -> Value {
    json!({"format":ROOT_FORMAT,"design":{
        "top":"design",
        "modules":{
            "design":{"cells":{"device":{"type":"device","attributes":{"src":"design.v:3"},"connections":{"p":[1,2]},"port_directions":{"p":"inout"}}}},
            "device":{"attributes":{"rt_spec":"device.v1"},"ports":{"p":{"direction":"inout","bits":[1,2]}}}
        },
        "declarations":{
            "design":{"name":"design","blackbox":false,"source":"design.v:1","parameters":[],"cells":[{"name":"device","source":"design.v:3","scopes":[]}]},
            "device":{"name":"device","blackbox":true,"source":"design.v:2","parameters":[],"cells":[]}
        },
        "instances":[{"path":[{"kind":"instance","name":"device"}],"parent":[],"local_name":"device","module_type":"device","original_module":"device","specification":"device.v1","source":"design.v:3"}],
        "evidence":{"profile":"test.structural.v1","tool_version":"trusted frontend test fixture","inputs":[{"path":"design.v","sha256":"0000000000000000000000000000000000000000000000000000000000000000"}],"parameters":{}}
    }})
}
fn decode(v: &Value) -> anyhow::Result<StructuralRoot> {
    StructuralRoot::decode(&serde_json::to_vec(v).unwrap())
}
#[test]
fn the_elaborated_root_format_is_v1_and_any_other_is_rejected() {
    assert_eq!(ROOT_FORMAT, "computwin.elaborated-root.v1");
    decode(&root()).unwrap();
    for other in [
        "racktwin.elaborated-root.v1",
        "computwin.elaborated-root.v2",
        "computwin.elaborated-root.v0",
        "",
    ] {
        let mut value = root();
        value["format"] = json!(other);
        let error = format!("{:#}", decode(&value).expect_err("another format"));
        assert!(
            error.contains(&format!(
                "unsupported elaborated root format: found {other}, accepted \
                 computwin.elaborated-root.v1"
            )),
            "{error}"
        );
    }
}
#[test]
fn valid_root_and_exact_identity_parameter_roundtrip() {
    decode(&root()).unwrap();
    let path = HierarchyPath(vec![
        PathSegment::Generate {
            name: "g".into(),
            index: Some(-2),
        },
        PathSegment::Instance {
            name: "literal[0].node".into(),
        },
    ]);
    assert_eq!(path.canonical(), "g[-2]/literal%5B0%5D%2Enode");
    assert_eq!(
        serde_json::from_value::<HierarchyPath>(serde_json::to_value(&path).unwrap()).unwrap(),
        path
    );
    for value in [
        ParameterValue::Integer(-2),
        ParameterValue::String("01".into()),
    ] {
        assert_eq!(
            serde_json::from_value::<ParameterValue>(serde_json::to_value(&value).unwrap())
                .unwrap(),
            value
        );
    }
}
#[test]
fn foreign_module_width_and_instance_ownership_reject() {
    for (field, change) in [
        ("module", 0),
        ("width", 1),
        ("parent", 2),
        ("omission", 3),
        ("duplicate", 4),
        ("specification", 5),
        ("scope", 6),
    ] {
        let mut v = root();
        match change {
            0 => v["design"]["modules"]["design"]["cells"]["device"]["type"] = "foreign".into(),
            1 => {
                v["design"]["modules"]["design"]["cells"]["device"]["connections"]["p"] = json!([1])
            }
            2 => {
                v["design"]["instances"][0]["parent"] =
                    json!([{"kind":"instance","name":"foreign"}])
            }
            3 => v["design"]["instances"] = json!([]),
            4 => {
                let instance = v["design"]["instances"][0].clone();
                v["design"]["instances"]
                    .as_array_mut()
                    .unwrap()
                    .push(instance);
            }
            5 => v["design"]["instances"][0]["specification"] = "forged.v1".into(),
            6 => {
                v["design"]["instances"][0]["path"] =
                    json!([{"kind":"generate","name":"device","index":null}])
            }
            _ => unreachable!(),
        }
        assert!(decode(&v).is_err(), "accepted wrong {field}");
    }
}

#[test]
fn strict_json_field_identity_and_input_limits_reject() {
    use fabric_design::root::RootLimits;
    let mut unknown = root();
    unknown["design"]["modules"]["device"]["invented_port_inventory"] = json!([1]);
    assert!(decode(&unknown)
        .unwrap_err()
        .to_string()
        .contains("unknown elaborated root field"));
    let bytes = serde_json::to_string(&root()).unwrap();
    let duplicate = bytes.replacen("\"modules\":{", "\"modules\":{\"device\":{},", 1);
    assert!(StructuralRoot::decode(duplicate.as_bytes())
        .unwrap_err()
        .to_string()
        .contains("duplicate JSON key device"));
    let limits = RootLimits {
        max_bytes: 1,
        ..Default::default()
    };
    assert!(StructuralRoot::decode_with_limits(bytes.as_bytes(), limits)
        .unwrap_err()
        .to_string()
        .contains("byte limit"));
    let limits = RootLimits {
        max_instances: 0,
        ..Default::default()
    };
    assert!(StructuralRoot::decode_with_limits(bytes.as_bytes(), limits)
        .unwrap_err()
        .to_string()
        .contains("instance limit"));
    let limits = RootLimits {
        max_depth: 0,
        ..Default::default()
    };
    assert!(StructuralRoot::decode_with_limits(bytes.as_bytes(), limits)
        .unwrap_err()
        .to_string()
        .contains("depth limit"));
    let mut digest = root();
    digest["design"]["evidence"]["inputs"][0]["sha256"] = "not-a-hash".into();
    assert!(decode(&digest)
        .unwrap_err()
        .to_string()
        .contains("input digest"));
    let mut duplicate = root();
    let input = duplicate["design"]["evidence"]["inputs"][0].clone();
    duplicate["design"]["evidence"]["inputs"]
        .as_array_mut()
        .unwrap()
        .push(input);
    assert!(decode(&duplicate)
        .unwrap_err()
        .to_string()
        .contains("duplicate captured input"));
}

#[test]
fn generated_scope_identity_and_complete_coverage_are_discovered() {
    use fabric_design::root::StructuralCapability;
    let mut v = root();
    let cell = v["design"]["modules"]["design"]["cells"]
        .as_object_mut()
        .unwrap()
        .remove("device")
        .unwrap();
    v["design"]["modules"]["design"]["cells"]["g[-2].device"] = cell;
    v["design"]["declarations"]["design"]["cells"][0]["scopes"] =
        json!([{"name":"g","indexed":true}]);
    v["design"]["instances"][0]["local_name"] = "g[-2].device".into();
    v["design"]["instances"][0]["path"] =
        json!([{"kind":"generate","name":"g","index":-2},{"kind":"instance","name":"device"}]);
    v["design"]["modules"]["design"]["typed_parameters"]["N"] = (-2).into();
    v["design"]["evidence"]["parameters"]["N"] = (-2).into();
    v["design"]["modules"]["device"]["netnames"]["named"] = json!({"bits":[1,"0"]});
    let root = decode(&v).unwrap();
    let requirements = root.required_capabilities().unwrap();
    assert_eq!(requirements.len(), 8);
    assert!(requirements.contains(&StructuralCapability::GeneratedScopes));
    assert!(requirements.contains(&StructuralCapability::ConstantBits));
    root.require_coverage(&requirements).unwrap();
    for omitted in &requirements {
        let mut incomplete = requirements.clone();
        incomplete.remove(omitted);
        assert!(root
            .require_coverage(&incomplete)
            .unwrap_err()
            .to_string()
            .contains("unsupported structural capabilities"));
    }
    assert!(serde_json::from_str::<StructuralCapability>("\"invented_capability\"").is_err());
}

#[test]
fn coherent_parent_cycles_canonical_collisions_and_parameter_forgery_reject() {
    let mut cycle = root();
    cycle["design"]["modules"]["design"]["cells"]["device"]["type"] = "design".into();
    cycle["design"]["modules"]["design"]["cells"]["device"]["connections"] = json!({});
    cycle["design"]["modules"]["design"]["cells"]["device"]["port_directions"] = json!({});
    cycle["design"]["instances"][0]["module_type"] = "design".into();
    cycle["design"]["instances"][0]["original_module"] = "design".into();
    cycle["design"]["instances"][0]["specification"] = Value::Null;
    assert!(decode(&cycle)
        .unwrap_err()
        .to_string()
        .contains("recursive module hierarchy"));
    let mut collision = root();
    let mut second = collision["design"]["instances"][0].clone();
    second["path"] = json!([{"kind":"generate","name":"device","index":null}]);
    collision["design"]["instances"]
        .as_array_mut()
        .unwrap()
        .push(second);
    assert!(decode(&collision)
        .unwrap_err()
        .to_string()
        .contains("colliding canonical"));
    let mut parameter = root();
    parameter["design"]["evidence"]["parameters"]["N"] = 1.into();
    assert!(decode(&parameter)
        .unwrap_err()
        .to_string()
        .contains("selected top parameter"));
    let mut direction = root();
    direction["design"]["modules"]["design"]["cells"]["device"]["port_directions"]["p"] =
        "input".into();
    assert!(decode(&direction)
        .unwrap_err()
        .to_string()
        .contains("attachment direction"));
    let mut bit = root();
    bit["design"]["modules"]["device"]["ports"]["p"]["bits"][0] = "invented".into();
    assert!(decode(&bit)
        .unwrap_err()
        .to_string()
        .contains("invalid structural constant"));
}

#[test]
fn configured_cable_claim_preserves_exact_serialized_shape_and_unknowns() {
    use fabric_design::constraints::ConfiguredCable;
    for rate_bps in [None, Some(100_000_000_000)] {
        let claim = ConfiguredCable {
            mode: "configured-mode".into(),
            rate_bps,
            length_nm: Some(1_000_000_000),
        };
        let expected =
            json!({"mode":"configured-mode","rate_bps":rate_bps,"length_nm":1_000_000_000u64});
        assert_eq!(serde_json::to_value(&claim).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<ConfiguredCable>(expected).unwrap(),
            claim
        );
    }
}

#[test]
fn manifest_rejects_retired_instance_budget() {
    let error = serde_json::from_value::<fabric_design::project::ResourceBudgets>(
        serde_json::json!({"elaboration_instances": 1}),
    )
    .expect_err("the manifest must reject the retired instance-count setting");
    assert!(
        error
            .to_string()
            .contains("unknown field `elaboration_instances`"),
        "{error}"
    );
}
