//! All inventory providers pass through the same v1 contract.
use super::KINDS;
use anyhow::{bail, ensure, Context, Result};
use fabric_model::codec::{parse_json_value, DocumentContext};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    process::Command,
};

pub(super) fn load(bytes: &[u8]) -> Result<Value> {
    parse_json_value(bytes, DocumentContext::new("inventory", "v1")).map_err(|error| {
        let text = error.to_string();
        if text.contains("duplicate mapping key") {
            anyhow::anyhow!("duplicate JSON key: {error}")
        } else if text.contains("trailing characters") {
            anyhow::anyhow!("Extra data after inventory: {error}")
        } else {
            error.into()
        }
    })
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

// Evaluate the subset used by inventory.schema.json. Reject unsupported rules
// rather than admitting data that the published contract does not cover.
fn validate_field(value: &Value, rule: &Value, path: &str) -> Result<()> {
    if let Some(constant) = rule.get("const") {
        ensure!(constant == value, "{path}: expected {constant}");
    } else if let Some(choices) = rule["enum"].as_array() {
        ensure!(choices.contains(value), "{path}: unexpected {value}");
    } else {
        match rule["type"].as_str() {
            Some("object") => {
                let object = value
                    .as_object()
                    .with_context(|| format!("{path}: expected object"))?;
                for key in rule["required"]
                    .as_array()
                    .context("missing required keys in schema")?
                {
                    ensure!(
                        object.contains_key(key.as_str().context("invalid required key")?),
                        "{path}: missing required field {key}"
                    );
                }
                for (key, item) in object {
                    let property = rule["properties"]
                        .get(key)
                        .with_context(|| format!("{path}: unknown field {key}"))?;
                    validate_field(item, property, &format!("{path}.{key}"))?;
                }
            }
            Some("array") => {
                let list = value
                    .as_array()
                    .with_context(|| format!("{path}: expected array"))?;
                let count = list.len() as u64;
                ensure!(
                    count >= rule["minItems"].as_u64().unwrap_or(0)
                        && count <= rule["maxItems"].as_u64().unwrap_or(count),
                    "{path}: wrong array size"
                );
                let mut seen = BTreeSet::new();
                for (i, item) in list.iter().enumerate() {
                    validate_field(item, &rule["items"], &format!("{path}[{i}]"))?;
                    if rule["uniqueItems"] == true {
                        ensure!(seen.insert(item.to_string()), "{path}: duplicate item");
                    }
                }
            }
            Some("string") => {
                let text = value
                    .as_str()
                    .with_context(|| format!("{path}: expected string"))?;
                match rule["pattern"].as_str() {
                    Some("^[A-Za-z0-9_.-]+$") => ensure!(valid_id(text), "{path}: invalid ID"),
                    None => ensure!(
                        text.chars().count() as u64
                            >= rule["minLength"].as_u64().context("unknown string rule")?,
                        "{path}: empty string"
                    ),
                    _ => bail!("invalid inventory schema pattern"),
                }
            }
            Some("integer") => {
                let n = value
                    .as_i64()
                    .with_context(|| format!("{path}: expected integer in range"))?;
                ensure!(
                    n >= rule["minimum"].as_i64().context("invalid minimum")?
                        && n <= rule["maximum"].as_i64().context("invalid maximum")?,
                    "{path}: outside supported range"
                );
            }
            _ => bail!("unexpected inventory schema at {path}"),
        }
    }
    Ok(())
}

pub(super) fn validate(doc: &Value) -> Result<()> {
    validate_field(
        doc,
        &load(include_bytes!("inventory.schema.json"))?,
        "inventory",
    )?;
    let mut seen = BTreeMap::new();
    for kind in KINDS {
        for row in doc[kind].as_array().unwrap() {
            let id = row["id"].as_str().unwrap();
            ensure!(
                seen.insert(id, kind).is_none(),
                "duplicate source object {id}"
            );
            if let Some(host) = row["host"].as_str() {
                ensure!(seen.get(host) == Some(&"hosts"), "{id}: unknown host");
            }
            if let Some(ports) = row["endpoints"].as_array() {
                for port in ports {
                    ensure!(
                        seen.get(port.as_str().unwrap()) == Some(&"interfaces"),
                        "{id}: unknown endpoint {port}"
                    );
                }
            }
        }
    }
    Ok(())
}

fn kubectl(args: &[&str]) -> Result<String> {
    let out = Command::new("kubectl")
        .args(args)
        .output()
        .context("Kubernetes import requires kubectl on PATH and a configured context")?;
    ensure!(
        out.status.success(),
        "kubectl failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

pub(super) fn kubernetes(selector: &str, context: Option<String>) -> Result<Value> {
    ensure!(
        !selector.trim().is_empty(),
        "provide a nonempty node selector"
    );
    let context = match context {
        Some(name) => name,
        None => kubectl(&["config", "current-context"])?,
    };
    ensure!(!context.trim().is_empty(), "provide a kubectl context");
    let get = |args: &[&str]| {
        kubectl(
            &[
                &["--context", &context, "--request-timeout=30s", "get"][..],
                args,
            ]
            .concat(),
        )
    };
    let uid = get(&["namespace", "kube-system", "-o", "jsonpath={.metadata.uid}"])?;
    ensure!(valid_id(&uid), "kube-system namespace has no valid UID");
    let data = get(&["nodes", "--selector", selector, "-o", "json"])?;
    let list = load(data.as_bytes())?;
    let mut hosts = Vec::new();
    for node in list["items"]
        .as_array()
        .context("expected Kubernetes node list")?
    {
        let metadata = &node["metadata"];
        let name = metadata["name"]
            .as_str()
            .context("missing Kubernetes node name")?;
        hosts.push(json!({"id":metadata["uid"],"name":name,
            "provenance":format!("Kubernetes Node {name}, selected by {selector}")}));
    }
    ensure!(!hosts.is_empty(), "{context}: {selector} matched 0 nodes");
    hosts.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(
        json!({"format":"computwin.inventory.v1","source":format!("k8s-{uid}"),
        "hosts":hosts,"interfaces":[],"cables":[]}),
    )
}
