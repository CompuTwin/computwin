//! Review source-scoped identities before accepting evidence. A matching name
//! is only a candidate across sources. Never join ports on that basis.
use super::{input, Files, KINDS};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Object {
    pub kind: String,
    pub fields: Map<String, Value>,
    pub evidence: BTreeMap<String, Vec<Value>>,
}

pub(super) type Objects = BTreeMap<String, Object>;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Record {
    format: String,
    pub objects: Objects,
    aliases: BTreeMap<String, String>,
    #[serde(default)]
    pub generated: Files,
    #[serde(default)]
    pub gaps: Value,
}

impl Record {
    pub fn load(file: Option<&String>) -> Result<Self> {
        let record: Self = match file {
            Some(text) => serde_json::from_value(input::load(text.as_bytes())?)?,
            None => Self {
                format: "computwin.import-record.v1".into(),
                objects: Objects::new(),
                aliases: BTreeMap::new(),
                generated: Files::new(),
                gaps: json!({}),
            },
        };
        ensure!(
            record.format == "computwin.import-record.v1",
            "unsupported import record"
        );
        for (key, obj) in &record.objects {
            ensure!(
                key.split_once(':')
                    .is_some_and(|(s, id)| input::valid_id(s) && input::valid_id(id)),
                "invalid inventory identity {key}"
            );
            ensure!(
                KINDS.contains(&obj.kind.as_str()),
                "invalid object kind for {key}"
            );
        }
        Ok(record)
    }
}

fn scoped(doc: &Value, local: &str) -> String {
    format!("{}:{local}", doc["source"].as_str().unwrap())
}

pub(super) fn changes(doc: &Value, record: &Record, mappings: &Value) -> Result<Vec<Value>> {
    let map = mappings
        .as_object()
        .context("expected identity map object")?;
    let source = doc["source"].as_str().unwrap();
    let resolve = |local: &str| -> Result<String> {
        let key = scoped(doc, local);
        if let Some(value) = map.get(&key) {
            return Ok(value
                .as_str()
                .with_context(|| format!("invalid map target for {key}"))?
                .to_owned());
        }
        Ok(record.aliases.get(&key).cloned().unwrap_or(key))
    };
    let mut changes = Vec::new();
    let mut used = BTreeSet::new();
    let mut mapped = 0;
    let mut references = BTreeMap::new();
    for kind in KINDS {
        let mut rows: Vec<_> = doc[kind].as_array().unwrap().iter().collect();
        rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        for row in rows {
            let local = row["id"].as_str().unwrap();
            let id = scoped(doc, local);
            let key = resolve(local)?;
            let current = record.objects.get(&key);
            if map.contains_key(&id) {
                mapped += 1;
                ensure!(
                    current.is_some_and(|obj| obj.kind == kind),
                    "{id}: invalid {kind} map target"
                );
                ensure!(
                    record.aliases.get(&id).is_none_or(|old| old == &key)
                        && (!record.objects.contains_key(&id) || id == key),
                    "{id}: cannot remap accepted identity"
                );
            }
            ensure!(used.insert(key.clone()), "{key}: duplicate mapping target");
            let evidence = json!({"id":id,"provenance":row["provenance"]});
            let mut fields = row.as_object().unwrap().clone();
            fields.remove("id");
            fields.remove("provenance");
            let mut refs = Vec::new();
            if let Some(host) = row["host"].as_str() {
                fields.insert("host".into(), json!(resolve(host)?));
                refs.push(host);
            }
            if let Some(ports) = row["endpoints"].as_array() {
                refs.extend(ports.iter().map(|p| p.as_str().unwrap()));
                let mut names = refs
                    .iter()
                    .map(|r| resolve(r))
                    .collect::<Result<Vec<_>>>()?;
                names.sort();
                fields.insert("endpoints".into(), json!(names));
            }
            if let Some(rates) = fields
                .get_mut("supported_bps")
                .and_then(Value::as_array_mut)
            {
                rates.sort_by_key(Value::as_u64);
            }
            let required: Vec<_> = refs
                .iter()
                .map(|r| scoped(doc, r))
                .filter(|r| {
                    map.get(r).is_some_and(|target| target != r) && !record.aliases.contains_key(r)
                })
                .collect();
            if !required.is_empty() {
                references.insert(key.clone(), required);
            }
            let Some(obj) = current else {
                let field = if kind == "cables" {
                    "endpoints"
                } else {
                    "name"
                };
                let candidates: Vec<_> = record
                    .objects
                    .iter()
                    .filter(|(k, other)| {
                        other.kind == kind
                            && k.split(':').next() != Some(source)
                            && fields.get(field) == other.fields.get(field)
                            && (kind != "interfaces"
                                || !record
                                    .objects
                                    .contains_key(fields["host"].as_str().unwrap())
                                || fields.get("host") == other.fields.get("host"))
                    })
                    .map(|(key, _)| key)
                    .collect();
                let mut change = json!({"group":"new_objects","object":key,"kind":kind,"fields":fields,"evidence":evidence});
                if !candidates.is_empty() {
                    change["group"] = json!("conflicts");
                    change["possible_matches"] = json!(candidates);
                }
                changes.push(change);
                continue;
            };
            ensure!(obj.kind == kind, "{id}: accepted kind differs");
            if id != key && !record.aliases.contains_key(&id) {
                changes.push(
                    json!({"group":"resolved_facts","object":key,"alias":id,"evidence":evidence}),
                );
            }
            if kind == "interfaces" && id != key {
                ensure!(
                    fields.get("host") == obj.fields.get("host"),
                    "{id}: mapped port belongs to a different host"
                );
            }
            for (name, value) in fields.into_iter().collect::<BTreeMap<_, _>>() {
                let old = obj.fields.get(&name);
                let prior = obj
                    .evidence
                    .get(&name)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                if old == Some(&value) && prior.contains(&evidence) {
                    continue;
                }
                let mut change = json!({"group":"resolved_facts","object":key,"field":name,"value":value,"evidence":evidence});
                if let Some(old) = old.filter(|old| **old != value) {
                    change["group"] = json!("conflicts");
                    change["accepted"] = old.clone();
                    change["accepted_evidence"] = json!(prior);
                }
                changes.push(change);
            }
        }
    }
    ensure!(
        mapped == map.len(),
        "map keys must identify observations in this inventory"
    );
    for (index, change) in changes.iter_mut().enumerate() {
        change["id"] = json!(index + 1);
        if let Some(needed) = references.get(change["object"].as_str().unwrap()) {
            change["requires_mappings"] = json!(needed);
        }
    }
    Ok(changes)
}

pub(super) fn select<'a>(
    changes: &'a [Value],
    selection: &str,
    record: &Record,
) -> Result<Vec<&'a Value>> {
    let selected: Vec<_> = if selection == "all" {
        changes
            .iter()
            .filter(|c| c["group"] != "conflicts")
            .collect()
    } else {
        let ids = selection
            .split(',')
            .map(|s| s.trim().parse::<u64>())
            .collect::<Result<BTreeSet<_>, _>>()?;
        let items: Vec<_> = changes
            .iter()
            .filter(|c| ids.contains(&c["id"].as_u64().unwrap()))
            .collect();
        ensure!(items.len() == ids.len(), "unknown review ID");
        items
    };
    let aliases: BTreeSet<_> = selected
        .iter()
        .filter_map(|c| c["alias"].as_str())
        .collect();
    for change in &selected {
        for id in change["requires_mappings"].as_array().into_iter().flatten() {
            ensure!(
                aliases.contains(id.as_str().unwrap()),
                "select the identity mapping for {id} too"
            );
        }
        let origin = change["evidence"]["id"].as_str().unwrap();
        ensure!(
            origin == change["object"]
                || record.aliases.contains_key(origin)
                || aliases.contains(origin),
            "select the identity mapping for {origin} too"
        );
    }
    Ok(selected)
}

pub(super) fn accept<'a>(
    mut record: Record,
    selected: impl IntoIterator<Item = &'a Value>,
) -> Result<Record> {
    for change in selected {
        let key = change["object"].as_str().unwrap().to_owned();
        let evidence = &change["evidence"];
        if let Some(fields) = change["fields"].as_object() {
            let evidence = fields
                .keys()
                .map(|k| (k.clone(), vec![evidence.clone()]))
                .collect();
            record.objects.insert(
                key,
                Object {
                    kind: change["kind"].as_str().unwrap().into(),
                    fields: fields.clone(),
                    evidence,
                },
            );
        } else if let Some(alias) = change["alias"].as_str() {
            record.aliases.insert(alias.into(), key);
        } else {
            let obj = record
                .objects
                .get_mut(&key)
                .context("missing source object")?;
            let field = change["field"].as_str().unwrap();
            let value = &change["value"];
            let prior = obj.evidence.entry(field.into()).or_default();
            if obj.fields.get(field) != Some(value) {
                prior.clear();
            }
            obj.fields.insert(field.into(), value.clone());
            prior.push(evidence.clone());
        }
    }
    Ok(record)
}
