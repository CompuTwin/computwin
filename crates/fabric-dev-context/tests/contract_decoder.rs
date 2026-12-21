use fabric_dev_context::contract::{
    decode_contract, decode_typed, validate_contract, ContractError, DecodeOptions, Stage,
};
use fabric_dev_context::generated::{RtCapabilitiesResponse, RtCommonSafeCount};
use fabric_dev_context::resource_policy::ResourcePolicy;
use serde_json::{json, Value};

const BASE: &str = "https://computwin.invalid/contracts/development/v1/";
const CORPORA: [&str; 2] = [
    include_str!("../../../contracts/development/v1/fixtures/cases.json"),
    include_str!("../../../contracts/development/v1/fixtures/machine-tools.json"),
];

fn fixture(id: &str) -> Value {
    CORPORA
        .iter()
        .flat_map(|raw| serde_json::from_str::<Vec<Value>>(raw).unwrap())
        .find(|case| case["id"] == id)
        .unwrap()
}
fn fails(stage: Stage, result: Result<Value, ContractError>) {
    assert_eq!(result.unwrap_err().stage, stage);
}

#[test]
fn decoder_agrees_with_every_independent_machine_fixture_and_failure_layer() {
    let mut checked = 0;
    for corpus in CORPORA {
        let cases: Vec<Value> = serde_json::from_str(corpus).unwrap();
        for case in cases {
            let raw = case["json"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| serde_json::to_string(&case["value"]).unwrap());
            let resource_policy = match case["context"].get("resource_policy") {
                None => ResourcePolicy::Enforced,
                Some(policy) if policy == "report_only" => ResourcePolicy::ReportOnly,
                Some(policy) if policy == "enforced" => ResourcePolicy::Enforced,
                Some(policy) => panic!("{}: unknown resource policy {policy}", case["id"]),
            };
            let options = DecodeOptions {
                request: case["context"].get("request"),
                limits: case["context"].get("limits"),
                resource_policy,
                ..DecodeOptions::default()
            };
            let result = decode_contract(
                &format!("{BASE}{}", case["schema"].as_str().unwrap()),
                &raw,
                options,
            );
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}: {result:?}",
                case["id"]
            );
            if let (Err(error), Some(stage)) = (result, case["failure_stage"].as_str()) {
                assert_eq!(
                    error.stage.as_str(),
                    stage,
                    "{} failed at the wrong layer",
                    case["id"]
                );
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 363, "fixture coverage changed; review the corpus");
}

#[test]
fn strict_raw_json_rejects_duplicate_decoded_keys_and_non_finite_numbers() {
    let reference = format!("{BASE}capabilities.request.schema.json");
    for raw in [
        "",
        "null null",
        "NaN",
        "Infinity",
        "1e400",
        "01",
        "[1,]",
        r#"{"contract_version":1,}"#,
        r#"{/*comment*/"contract_version":1}"#,
        r#"{"contract_version":1,"contract_\u0076ersion":2}"#,
        r#"{"contract_version":1,"nested":{"a":1,"\u0061":2}}"#,
        r#"{"contract_version":1,"bad":"\x00"}"#,
    ] {
        fails(
            Stage::Decode,
            decode_contract(&reference, raw, DecodeOptions::default()),
        );
    }
    fails(
        Stage::Schema,
        decode_contract(&reference, "null", DecodeOptions::default()),
    );
}

#[test]
fn exact_integer_validation_precedes_typed_conversion() {
    let reference = format!("{BASE}common.schema.json#/$defs/SafeCount");
    for raw in ["0", "-0", "1.000", "1e2", "9007199254740991.0"] {
        let typed = decode_typed::<RtCommonSafeCount>(raw, DecodeOptions::default()).unwrap();
        assert_eq!(typed.0, raw.parse::<f64>().unwrap() as i64);
    }
    for raw in [
        "1.00000000000000000001",
        "1e-400",
        "-1e-400",
        "9007199254740991.1",
        "9007199254740992",
    ] {
        fails(
            Stage::Schema,
            decode_contract(&reference, raw, DecodeOptions::default()),
        );
    }
    fails(
        Stage::Schema,
        decode_contract(
            &format!("{BASE}capabilities.request.schema.json"),
            r#"{"contract_version":1.00000000000000000001}"#,
            DecodeOptions::default(),
        ),
    );
}

#[test]
fn output_extensions_preserve_objects_including_serde_private_key_names() {
    let mut sample = fixture("capabilities-response-valid")["value"].clone();
    sample["future"] =
        json!({"$serde_json::private::Number": "4", "__proto__": {"x": 1}, "constructor": false});
    sample["private_raw"] = json!({"$serde_json::private::RawValue": "4"});
    sample["engine"]["future"] = json!([
        {"$serde_json::private::RawValue": "not JSON", "sibling": true},
        {"$serde_json::private::Number": "not a number"},
        {"nested": [{"$serde_json::private::RawValue": {"literal": null}}]}
    ]);
    let raw = sample.to_string();
    let value = decode_contract(
        &format!("{BASE}capabilities.response.schema.json"),
        &raw,
        DecodeOptions::default(),
    )
    .unwrap();
    assert!(value["future"].is_object());
    assert_eq!(value, sample);
    let typed = decode_typed::<RtCapabilitiesResponse>(&raw, DecodeOptions::default()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), sample);
}

#[test]
fn typed_extension_numbers_keep_integers_and_use_binary64_for_floating_values() {
    let mut expected = fixture("capabilities-response-valid")["value"].clone();
    let base = expected.to_string();
    let raw = format!(
        r#"{},"numeric_extension":[1e2,1e100,0.12345678901234567890123456789,18446744073709551615]}}"#,
        base.strip_suffix('}').unwrap()
    );
    expected["numeric_extension"] = json!([
        100,
        1e100,
        0.12345678901234568,
        18_446_744_073_709_551_615_u64
    ]);
    let typed = decode_typed::<RtCapabilitiesResponse>(&raw, DecodeOptions::default()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), expected);
}

#[test]
fn byte_and_nesting_bounds_reject_before_recursive_validation() {
    let reference = format!("{BASE}common.schema.json#/$defs/Identifier");
    assert!(decode_contract(
        &reference,
        r#""😀""#,
        DecodeOptions {
            max_bytes: 6,
            ..DecodeOptions::default()
        }
    )
    .is_ok());
    fails(
        Stage::Decode,
        decode_contract(
            &reference,
            r#""😀""#,
            DecodeOptions {
                max_bytes: 5,
                ..DecodeOptions::default()
            },
        ),
    );
    for raw in [
        format!("{}0{}", "[".repeat(129), "]".repeat(129)),
        format!(
            "{}{}0{}",
            "]".repeat(1000),
            "[".repeat(1000),
            "]".repeat(1000)
        ),
        "[{]}".to_owned(),
    ] {
        fails(
            Stage::Decode,
            decode_contract(&reference, &raw, DecodeOptions::default()),
        );
    }
    fails(
        Stage::Context,
        decode_contract(
            &reference,
            "0",
            DecodeOptions {
                max_depth: 0,
                ..DecodeOptions::default()
            },
        ),
    );
}

#[test]
fn request_and_limits_context_are_validated_before_matching() {
    let sample = fixture("list-components-response-valid");
    let reference = format!("{BASE}list-components.response.schema.json");
    let invalid_request = json!({});
    fails(
        Stage::Context,
        validate_contract(
            &reference,
            &sample["value"],
            DecodeOptions {
                request: Some(&invalid_request),
                ..DecodeOptions::default()
            },
        ),
    );
    let invalid_limits = json!({"max_page_size": 1});
    fails(
        Stage::Context,
        validate_contract(
            &reference,
            &sample["value"],
            DecodeOptions {
                limits: Some(&invalid_limits),
                ..DecodeOptions::default()
            },
        ),
    );
    let mut request = sample["context"]["request"].clone();
    request["snapshot"]["snapshot_id"] = json!("another-snapshot");
    fails(
        Stage::Semantic,
        validate_contract(
            &reference,
            &sample["value"],
            DecodeOptions {
                request: Some(&request),
                ..DecodeOptions::default()
            },
        ),
    );
    for reference in [
        "file:///etc/passwd",
        "https://example.invalid/schema.json",
        "https://computwin.invalid/contracts/development/v1/common.schema.json#/$defs/Missing",
    ] {
        fails(
            Stage::Schema,
            decode_contract(reference, "{}", DecodeOptions::default()),
        );
    }
}

#[test]
fn unique_arrays_compare_exact_numeric_tokens_and_literal_object_keys() {
    let sample = fixture("capabilities-response-valid")["value"].clone();
    let body = sample.to_string();
    let original = sample["input_formats"].to_string();
    let first = r#"{"kind":"system_model","version":"1","valueOf":false,"a/b~c":{"n":1.00000000000000000001}}"#;
    let second = r#"{"a/b~c":{"n":1.00000000000000000002},"valueOf":false,"version":"1","kind":"system_model"}"#;
    let raw = |a: &str, b: &str| body.replace(&original, &format!("[{a},{b}]"));
    let reference = format!("{BASE}capabilities.response.schema.json");
    assert!(decode_contract(&reference, &raw(first, second), DecodeOptions::default()).is_ok());
    let same = second.replace("1.00000000000000000002", "100000000000000000001e-20");
    fails(
        Stage::Schema,
        decode_contract(&reference, &raw(first, &same), DecodeOptions::default()),
    );
    let zero = first.replace("1.00000000000000000001", "0");
    let negative_zero = zero.replace(r#""n":0"#, r#""n":-0.00e12"#);
    fails(
        Stage::Schema,
        decode_contract(
            &reference,
            &raw(&zero, &negative_zero),
            DecodeOptions::default(),
        ),
    );
}

#[test]
fn bounded_numeric_rules_reject_fractions_lost_to_rounding() {
    for (name, token, extra) in [
        ("PcieLanesProperty", "8.00000000000000000001", ""),
        ("LengthProperty", "-1e-400", r#", "unit":"m""#),
        ("LengthProperty", "9007199254740991.1", r#", "unit":"m""#),
    ] {
        let raw = format!(r#"{{"state":"known","value":{token},"evidence_index":0{extra}}}"#);
        fails(
            Stage::Schema,
            decode_contract(
                &format!("{BASE}common.schema.json#/$defs/{name}"),
                &raw,
                DecodeOptions::default(),
            ),
        );
    }
    // Exponents are compared as decimal magnitudes without expanding powers of ten.
    for raw in ["1e-1000001", "1e-999999999999999999999999999999"] {
        fails(
            Stage::Schema,
            decode_contract(
                &format!("{BASE}common.schema.json#/$defs/SafeCount"),
                raw,
                DecodeOptions::default(),
            ),
        );
    }
}

#[test]
fn cached_validators_keep_numeric_context_isolated_between_threads_and_calls() {
    let threads: Vec<_> = (0..8)
        .map(|thread| {
            std::thread::spawn(move || {
                let reference = format!("{BASE}common.schema.json#/$defs/SafeCount");
                for i in 0..32 {
                    let valid = (i + thread) % 2 == 0;
                    let raw = if valid {
                        "1.0"
                    } else {
                        "1.00000000000000000001"
                    };
                    assert_eq!(
                        decode_contract(&reference, raw, DecodeOptions::default()).is_ok(),
                        valid
                    );
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
}

#[test]
fn parsed_values_are_bounded_before_serialization() {
    let reference = format!("{BASE}common.schema.json#/$defs/Identifier");
    let small = json!("abcd");
    assert!(validate_contract(
        &reference,
        &small,
        DecodeOptions {
            max_bytes: 6,
            ..DecodeOptions::default()
        }
    )
    .is_ok());
    fails(
        Stage::Decode,
        validate_contract(
            &reference,
            &small,
            DecodeOptions {
                max_bytes: 5,
                ..DecodeOptions::default()
            },
        ),
    );
    // Escaping makes this longer than the preflight's lower bound.
    fails(
        Stage::Decode,
        validate_contract(
            &reference,
            &json!("\n\n"),
            DecodeOptions {
                max_bytes: 4,
                ..DecodeOptions::default()
            },
        ),
    );
    let mut deep = Value::Null;
    for _ in 0..200 {
        deep = json!([deep]);
    }
    fails(
        Stage::Decode,
        validate_contract(&reference, &deep, DecodeOptions::default()),
    );
}

#[test]
fn report_only_contract_byte_allowance_keeps_strict_schema() {
    let schema = format!("{BASE}capabilities.request.schema.json");
    let options = DecodeOptions {
        max_bytes: 1,
        resource_policy: fabric_dev_context::resource_policy::ResourcePolicy::ReportOnly,
        ..DecodeOptions::default()
    };
    let valid = "{\"contract_version\":1}";
    assert_eq!(
        decode_contract(&schema, valid, options).unwrap(),
        json!({"contract_version":1})
    );
    assert!(decode_contract(&schema, "{\"contract_version\":0}", options).is_err());
    assert!(decode_contract(&schema, "{\"contract_version\":2}", options).is_err());
    assert!(decode_contract(
        "https://example.invalid/contracts/development/v1/capabilities.request.schema.json",
        valid,
        options
    )
    .is_err());
    assert!(decode_contract(
        &schema,
        "{\"contract_version\":1,\"contract_version\":1}",
        options
    )
    .is_err());
    assert!(decode_contract(
        &schema,
        valid,
        DecodeOptions {
            max_bytes: 1,
            ..DecodeOptions::default()
        }
    )
    .is_err());
}

#[test]
fn logical_forwarding_requires_the_exact_authored_value() {
    let mut sample = fixture("inspect-response-valid");
    let reference = format!("{BASE}inspect.response.schema.json");
    let evidence =
        sample["value"]["detail"]["properties"]["component_kind"]["evidence_index"].clone();
    for property in [
        json!({"state":"known","value":"all_ports","evidence_index":evidence}),
        json!({"state":"unknown","reason":"not_modeled"}),
    ] {
        sample["value"]["detail"]["properties"]["logical_forwarding"] = property;
        decode_contract(
            &reference,
            &sample["value"].to_string(),
            DecodeOptions {
                request: sample["context"].get("request"),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    }
    for value in [
        json!("automatic"),
        json!("ALL_PORTS"),
        json!(""),
        json!(1),
        json!(true),
    ] {
        sample["value"]["detail"]["properties"]["logical_forwarding"] =
            json!({"state":"known","value":value,"evidence_index":evidence});
        fails(
            Stage::Schema,
            decode_contract(
                &reference,
                &sample["value"].to_string(),
                DecodeOptions {
                    request: sample["context"].get("request"),
                    ..DecodeOptions::default()
                },
            ),
        );
    }
    sample["value"]["detail"]["properties"]["logical_forwarding"] =
        json!({"state":"unknown","reason":"not_modeled","value":"all_ports"});
    fails(
        Stage::Schema,
        decode_contract(
            &reference,
            &sample["value"].to_string(),
            DecodeOptions {
                request: sample["context"].get("request"),
                ..DecodeOptions::default()
            },
        ),
    );
}

#[test]
fn package_core_count_is_a_typed_count_and_unknown_carries_no_value() {
    let mut sample = fixture("inspect-response-valid");
    let reference = format!("{BASE}inspect.response.schema.json");
    let evidence =
        sample["value"]["detail"]["properties"]["component_kind"]["evidence_index"].clone();
    for property in [
        json!({"state":"known","value":72,"unit":"count","evidence_index":evidence}),
        json!({"state":"unknown","reason":"not_modeled"}),
    ] {
        sample["value"]["detail"]["properties"]["core_count"] = property;
        decode_contract(
            &reference,
            &sample["value"].to_string(),
            DecodeOptions {
                request: sample["context"].get("request"),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    }
    for value in [
        json!("72"),
        json!(-1),
        json!(1.5),
        json!(true),
        json!(9007199254740992u64),
    ] {
        sample["value"]["detail"]["properties"]["core_count"] =
            json!({"state":"known","value":value,"unit":"count","evidence_index":evidence});
        fails(
            Stage::Schema,
            decode_contract(
                &reference,
                &sample["value"].to_string(),
                DecodeOptions {
                    request: sample["context"].get("request"),
                    ..DecodeOptions::default()
                },
            ),
        );
    }
    sample["value"]["detail"]["properties"]["core_count"] =
        json!({"state":"unknown","reason":"not_modeled","value":72});
    fails(
        Stage::Schema,
        decode_contract(
            &reference,
            &sample["value"].to_string(),
            DecodeOptions {
                request: sample["context"].get("request"),
                ..DecodeOptions::default()
            },
        ),
    );
}

#[test]
fn development_contract_accepts_version_1_and_rejects_any_other() {
    let schema =
        "https://computwin.invalid/contracts/development/v1/capabilities.request.schema.json";
    assert!(decode_contract(
        schema,
        r#"{"contract_version":1}"#,
        DecodeOptions::default()
    )
    .is_ok());
    for other in [
        r#"{"contract_version":0}"#,
        r#"{"contract_version":2}"#,
        r#"{"contract_version":7}"#,
    ] {
        assert!(decode_contract(schema, other, DecodeOptions::default()).is_err());
    }
}
