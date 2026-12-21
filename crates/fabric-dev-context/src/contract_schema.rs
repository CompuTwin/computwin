//! Cached, embedded 2020-12 validators. No schema retrieval is permitted.

use crate::{
    contract::{ContractError, Stage},
    schema_registry::{DOCUMENTS, REFERENCES},
};
use crate::{
    contract_json::ParsedJson,
    contract_numbers::{self, ExactNumber, UniqueItems},
};
use jsonschema::{Registry, Retrieve, Uri, Validator};
use serde_json::{json, Map, Value};
use std::{collections::BTreeMap, sync::OnceLock};

struct CachedValidator {
    validator: Validator,
    disjoint_object_reply: bool,
}

static VALIDATORS: OnceLock<Result<BTreeMap<&'static str, CachedValidator>, String>> =
    OnceLock::new();

const NO_REPLY_BRANCH: &str =
    "value is not valid under any of the schemas listed in the 'oneOf' keyword";

// The pinned reply roots have no assertions besides object type and oneOf.
// Their two branches require mutually exclusive status constants. Thus an
// object can match at most one branch, and rejection has exactly the existing
// masked OneOfNotValid message. Its undisplayed owned branch contexts are not
// needed. Check this proof when constructing the fixed registry, before using
// boolean validation; other schemas and non-object inputs keep diagnostics.
fn disjoint_object_reply(schema: &Value, error_result: &Value) -> bool {
    fn requires_status(schema: &Value, status: &str) -> bool {
        schema["type"] == "object"
            && schema["properties"]["status"] == json!({"const": status})
            && schema["required"]
                .as_array()
                .is_some_and(|required| required.iter().any(|field| field == "status"))
    }
    let Some(root) = schema.as_object() else {
        return false;
    };
    if root
        .keys()
        .any(|key| !matches!(key.as_str(), "$schema" | "$id" | "title" | "type" | "oneOf"))
        || schema["type"] != "object"
    {
        return false;
    }
    schema["oneOf"].as_array().is_some_and(|branches| {
        branches.len() == 2
            && requires_status(&branches[0], "ok")
            && branches[1] == json!({"$ref": "common.schema.json#/$defs/ErrorResult"})
            && requires_status(error_result, "error")
    })
}

struct NoRetrieval;
impl Retrieve for NoRetrieval {
    fn retrieve(
        &self,
        _uri: &Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        Err("Schema retrieval is disabled".into())
    }
}

// Rewrite only schema positions; literal property names and const/enum data
// remain untouched. Exact rules supplement integer/const/enum and replace the
// numeric bounds/uniqueness checks that would otherwise see rounded values.
fn prepare(value: &mut Value) -> Result<(), String> {
    if let Value::Array(items) = value {
        for item in items {
            prepare(item)?;
        }
        return Ok(());
    }
    let Some(schema) = value.as_object_mut() else {
        return Ok(());
    };
    if schema.contains_key("multipleOf") {
        return Err("Extend exact multipleOf validation before adding that schema keyword".into());
    }
    let mut numeric = Map::new();
    for key in ["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum"] {
        if let Some(value) = schema.remove(key) {
            numeric.insert(key.to_owned(), value);
        }
    }
    if schema.get("type") == Some(&json!("integer")) {
        numeric.insert("integer".into(), json!(true));
    }
    if let Some(value) = schema.get("const").filter(|value| value.is_number()) {
        numeric.insert("constant".into(), value.clone());
    }
    if let Some(value) = schema.get("enum").filter(|value| {
        value
            .as_array()
            .is_some_and(|items| items.iter().any(Value::is_number))
    }) {
        numeric.insert("enumeration".into(), value.clone());
    }
    if !numeric.is_empty() {
        schema.insert("xExactNumber".into(), Value::Object(numeric));
    }
    if let Some(value) = schema.remove("uniqueItems") {
        schema.insert("xUniqueJsonItems".into(), value);
    }
    for key in [
        "$defs",
        "definitions",
        "properties",
        "patternProperties",
        "dependentSchemas",
    ] {
        if let Some(children) = schema.get_mut(key).and_then(Value::as_object_mut) {
            for child in children.values_mut() {
                prepare(child)?;
            }
        }
    }
    for key in [
        "allOf",
        "anyOf",
        "oneOf",
        "prefixItems",
        "additionalProperties",
        "unevaluatedProperties",
        "items",
        "contains",
        "propertyNames",
        "not",
        "if",
        "then",
        "else",
        "unevaluatedItems",
    ] {
        if let Some(child) = schema.get_mut(key) {
            prepare(child)?;
        }
    }
    Ok(())
}

fn build() -> Result<BTreeMap<&'static str, CachedValidator>, String> {
    let common: Value = serde_json::from_str(
        DOCUMENTS
            .iter()
            .find(|(uri, _)| {
                uri.strip_prefix(crate::contract::CONTRACT_BASE) == Some("common.schema.json")
            })
            .ok_or("Missing embedded common schema")?
            .1,
    )
    .map_err(|error| error.to_string())?;
    let mut reply_roots = std::collections::BTreeSet::new();
    let mut registry = Registry::new().retriever(NoRetrieval);
    for &(uri, raw) in DOCUMENTS {
        let mut value: Value = serde_json::from_str(raw).map_err(|error| error.to_string())?;
        if uri.ends_with(".response.schema.json") {
            if !disjoint_object_reply(&value, &common["$defs"]["ErrorResult"]) {
                return Err(format!(
                    "Embedded reply root requires diagnostic review: {uri}"
                ));
            }
            reply_roots.insert(uri);
        }
        prepare(&mut value)?;
        registry = registry
            .add(uri, value)
            .map_err(|error| error.to_string())?;
    }
    let registry = registry.prepare().map_err(|error| error.to_string())?;
    REFERENCES
        .iter()
        .map(|&reference| {
            let validator = jsonschema::draft202012::options()
                .with_registry(&registry)
                .offline()
                .should_validate_formats(false)
                .with_keyword("xExactNumber", |_, rules, _| {
                    Ok(Box::new(ExactNumber::new(rules)))
                })
                .with_keyword("xUniqueJsonItems", |_, enabled, _| {
                    Ok(Box::new(UniqueItems(enabled.as_bool().unwrap())))
                })
                .build(&json!({"$ref": reference}))
                .map_err(|error| error.to_string())?;
            Ok((
                reference,
                CachedValidator {
                    validator,
                    disjoint_object_reply: reply_roots.contains(reference),
                },
            ))
        })
        .collect()
}

pub(crate) fn validate(reference: &str, parsed: &ParsedJson) -> Result<(), ContractError> {
    if !REFERENCES.contains(&reference) {
        return Err(ContractError::new(
            Stage::Schema,
            "Unsupported contract schema reference",
        ));
    }
    let validators = VALIDATORS.get_or_init(build).as_ref().map_err(|message| {
        ContractError::new(
            Stage::Schema,
            format!("Invalid embedded schema registry: {message}"),
        )
    })?;
    let cached = &validators[reference];
    if cached.disjoint_object_reply && parsed.value.is_object() {
        let valid =
            contract_numbers::with_tokens(parsed, || cached.validator.is_valid(&parsed.value));
        return if valid {
            Ok(())
        } else {
            Err(ContractError::new(Stage::Schema, NO_REPLY_BRANCH))
        };
    }
    if let Err(error) =
        contract_numbers::with_tokens(parsed, || cached.validator.validate(&parsed.value))
    {
        let message =
            missing_required(cached, parsed).unwrap_or_else(|| error.masked().to_string());
        return Err(ContractError::new(Stage::Schema, message));
    }
    Ok(())
}

/// The one message for a value that lacks several required properties of the same object, so a
/// caller fixes the request once (RT-ARCH-808). `None` when fewer than two are missing.
fn missing_required(cached: &CachedValidator, parsed: &ParsedJson) -> Option<String> {
    let mut missing: Vec<(String, String)> = contract_numbers::with_tokens(parsed, || {
        cached
            .validator
            .iter_errors(&parsed.value)
            .filter_map(|error| match error.kind() {
                jsonschema::error::ValidationErrorKind::Required { property } => Some((
                    error.instance_path().to_string(),
                    property.as_str()?.to_owned(),
                )),
                _ => None,
            })
            .collect()
    });
    let at = missing.first()?.0.clone();
    missing.retain(|(path, _)| *path == at);
    let mut names: Vec<String> = missing.into_iter().map(|(_, name)| name).collect();
    names.sort();
    names.dedup();
    (names.len() > 1).then(|| {
        let names: Vec<String> = names.iter().map(|name| format!("\"{name}\"")).collect();
        format!("{} are required properties", names.join(", "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{contract::DecodeOptions, contract_json};

    const BASE: &str = "https://computwin.invalid/contracts/development/v1/";
    const CORPORA: [&str; 2] = [
        include_str!("../../../contracts/development/v1/fixtures/cases.json"),
        include_str!("../../../contracts/development/v1/fixtures/machine-tools.json"),
    ];

    fn assert_diagnostic_parity(reference: &str, raw: &str) -> bool {
        let Ok(parsed) = contract_json::parse(raw, DecodeOptions::default()) else {
            return false;
        };
        let cached = &VALIDATORS.get_or_init(build).as_ref().unwrap()[reference];
        let original = contract_numbers::with_tokens(&parsed, || {
            cached
                .validator
                .validate(&parsed.value)
                .err()
                .map(|error| error.masked().to_string())
        });
        let candidate = validate(reference, &parsed).err().map(|error| {
            assert_eq!(error.stage, Stage::Schema);
            assert_eq!(error.issues.len(), 1);
            error.issues.into_iter().next().unwrap()
        });
        assert_eq!(
            candidate, original,
            "diagnostic changed for {reference}: {raw}"
        );
        true
    }

    #[test]
    fn reply_root_validation_preserves_original_diagnostics_and_other_schema_paths() {
        let fixtures: Vec<Value> = CORPORA
            .iter()
            .flat_map(|raw| serde_json::from_str::<Vec<Value>>(raw).unwrap())
            .collect();
        assert_eq!(fixtures.len(), 363);
        let mut parsed_cases = 0;
        for case in &fixtures {
            let raw = case["json"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| case["value"].to_string());
            parsed_cases += usize::from(assert_diagnostic_parity(
                &format!("{BASE}{}", case["schema"].as_str().unwrap()),
                &raw,
            ));
        }
        assert!(parsed_cases > 200);
        let mut replies = 0;
        for &(reference, _) in DOCUMENTS {
            if !reference.ends_with(".response.schema.json") {
                continue;
            }
            replies += 1;
            for raw in [
                "null",
                "[]",
                "true",
                "1",
                "\"private input\"",
                "{}",
                r#"{"status":"ok"}"#,
                r#"{"status":"error"}"#,
                r#"{"status":"other","contract_version":1}"#,
                r#"{"status":{},"numeric_extension":[1,2,3]}"#,
            ] {
                assert!(assert_diagnostic_parity(reference, raw));
            }
            let fixture = fixtures
                .iter()
                .find(|case| {
                    case["schema"].as_str() == reference.strip_prefix(BASE)
                        && case["value"]["status"] == "ok"
                        && case["valid"] == true
                })
                .expect("each reply has an independent successful fixture");
            let sample = fixture["value"].as_object().unwrap();
            for key in sample.keys() {
                let mut missing = fixture["value"].clone();
                missing.as_object_mut().unwrap().remove(key);
                assert!(assert_diagnostic_parity(reference, &missing.to_string()));
                for replacement in [Value::Null, json!([]), json!({}), json!("invalid")] {
                    let mut replaced = fixture["value"].clone();
                    replaced[key] = replacement;
                    assert!(assert_diagnostic_parity(reference, &replaced.to_string()));
                }
            }
        }
        assert_eq!(replies, 8);
        // This raw token is intentionally not round-tripped through binary64.
        assert!(assert_diagnostic_parity(
            &format!("{BASE}inspect.response.schema.json"),
            r#"{"status":"ok","contract_version":1.00000000000000000001}"#,
        ));
        let inspect = fixtures
            .iter()
            .find(|case| case["id"] == "inspect-response-valid")
            .unwrap();
        let raw = inspect["value"].to_string().replacen(
            "\"contract_version\":1,",
            "\"contract_version\":1.00000000000000000001,",
            1,
        );
        let reference = format!("{BASE}inspect.response.schema.json");
        assert!(assert_diagnostic_parity(&reference, &raw));
        let parsed = contract_json::parse(&raw, DecodeOptions::default()).unwrap();
        assert!(validate(&reference, &parsed).is_err());
        // An arbitrary property name prefixes every missing source-reference
        // field error in the old owned branch contexts. Boolean validation
        // avoids constructing those repeated paths, retaining the outer text.
        let mut nested = inspect["value"].clone();
        nested["detail"]["properties"]["long~/key".repeat(64)] = json!({
            "state":"known", "value":1, "evidence_index":-1
        });
        nested["detail"]["evidence"][0] =
            json!({"category":"modeled", "source_refs":vec![json!({});64]});
        assert!(assert_diagnostic_parity(&reference, &nested.to_string()));
    }

    #[test]
    fn reply_root_optimization_rejects_changes_to_its_schema_proof() {
        let document = |suffix: &str| -> Value {
            serde_json::from_str(
                DOCUMENTS
                    .iter()
                    .find(|(uri, _)| uri.ends_with(suffix))
                    .unwrap()
                    .1,
            )
            .unwrap()
        };
        let reply = document("inspect.response.schema.json");
        let error = document("common.schema.json")["$defs"]["ErrorResult"].clone();
        assert!(disjoint_object_reply(&reply, &error));
        let mut changed = reply.clone();
        changed["maxProperties"] = json!(1);
        assert!(!disjoint_object_reply(&changed, &error));
        changed = reply.clone();
        changed["oneOf"][0]["required"] = json!(["contract_version"]);
        assert!(!disjoint_object_reply(&changed, &error));
        changed = reply.clone();
        changed["oneOf"][0]["properties"]["status"] = json!({"const":"error"});
        assert!(!disjoint_object_reply(&changed, &error));
        changed = reply.clone();
        changed["oneOf"][1] = json!({"$ref":"common.schema.json#/$defs/Authority"});
        assert!(!disjoint_object_reply(&changed, &error));
        let mut changed_error = error.clone();
        changed_error["required"] = json!(["contract_version"]);
        assert!(!disjoint_object_reply(&reply, &changed_error));
        changed_error = error;
        changed_error["properties"]["status"] = json!({"const":"ok"});
        assert!(!disjoint_object_reply(&reply, &changed_error));
    }
}
