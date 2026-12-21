use fabric_design::generation_lock::parse_generation_lock;
use serde_json::{json, Value};

fn valid() -> Value {
    json!({
        "format":"computwin.offline-generation-lock.v1",
        "runtime_contract":"Python 3.10+",
        "generator":{"path":"scripts/generate.py","sha256":"0".repeat(64)},
        "mapping_source":"explicit",
        "inputs":{"inputs/map.json":"1".repeat(64)},
        "outputs":{"generated/part.json":"2".repeat(64)},
        "admission":"Normal build checks exact bytes and never executes code"
    })
}

#[test]
fn exact_schema_rejects_ambiguous_paths_and_digests() {
    assert_eq!(
        parse_generation_lock(&serde_json::to_vec(&valid()).unwrap())
            .unwrap()
            .len(),
        3
    );
    for mutation in 0..8 {
        let mut value = valid();
        match mutation {
            0 => value["generator"]["path"] = json!("../generate.py"),
            1 => value["generator"]["path"] = json!("/generate.py"),
            2 => value["generator"]["sha256"] = json!("ABC"),
            3 => value["unknown"] = json!(true),
            4 => value["inputs"] = json!({}),
            5 => value["outputs"] = json!({}),
            6 => value["format"] = json!("future"),
            7 => value["admission"] = json!(""),
            _ => unreachable!(),
        }
        assert!(
            parse_generation_lock(&serde_json::to_vec(&value).unwrap()).is_err(),
            "accepted mutation {mutation}"
        );
    }
}

#[test]
fn duplicate_keys_and_cross_role_paths_reject() {
    let duplicate_key = br#"{
        "format":"computwin.offline-generation-lock.v1",
        "runtime_contract":"runtime",
        "generator":{"path":"generate.py","sha256":"0000000000000000000000000000000000000000000000000000000000000000"},
        "mapping_source":"explicit",
        "inputs":{"map.json":"1111111111111111111111111111111111111111111111111111111111111111","map.json":"1111111111111111111111111111111111111111111111111111111111111111"},
        "outputs":{"part.json":"2222222222222222222222222222222222222222222222222222222222222222"},
        "admission":"checked"
    }"#;
    assert!(parse_generation_lock(duplicate_key).is_err());

    let mut same_role = valid();
    same_role["inputs"] = json!({"scripts/generate.py":"1".repeat(64)});
    assert!(parse_generation_lock(&serde_json::to_vec(&same_role).unwrap()).is_err());
}

#[test]
fn the_generation_lock_format_is_v1_and_any_other_is_rejected() {
    let mut value = valid();
    value["format"] = json!("computwin.offline-generation-lock.v1");
    assert!(parse_generation_lock(&serde_json::to_vec(&value).unwrap()).is_ok());
    for other in [
        "racktwin.offline-generation-lock.v1",
        "computwin.offline-generation-lock.v2",
        "computwin.offline-generation-lock.v0",
        "",
    ] {
        value["format"] = json!(other);
        let error = parse_generation_lock(&serde_json::to_vec(&value).unwrap()).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "unsupported generation lock format: found {other}, accepted \
                 computwin.offline-generation-lock.v1"
            )
        );
    }
}
