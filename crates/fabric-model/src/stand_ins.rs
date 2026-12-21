//! One summary of authored stand-ins (RT-ARCH-739) shared by `validate`,
//! `computwin target` and agent-facing JSON, so every surface reports them
//! the same way and never as known hardware facts.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::StandInFact;

/// Stand-ins grouped by specification and authored entry. [`summarize`]
/// checks that instances of one specification share its entries, so each
/// prints once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandInSummary {
    pub entries: usize,
    pub instance_facts: usize,
    pub components: usize,
    pub specifications: Vec<SpecificationStandIns>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpecificationStandIns {
    pub specification_id: String,
    pub instances: usize,
    pub example_instance: String,
    pub entries: Vec<StandInEntry>,
}

/// One authored entry with the concrete facts it marks on each instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandInEntry {
    pub selector: String,
    pub facts: Vec<StandInEntryFact>,
    pub actual: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandInEntryFact {
    pub fact: String,
    pub display: String,
    pub authored: serde_json::Value,
}

/// Summarize stand-ins keyed by component instance path; `None` when empty.
///
/// Every instance of one specification must carry exactly the first
/// instance's facts, so the example instance's entries describe them all;
/// empty lists, an instance mixing specification ids and instances that
/// disagree are rejected (RT-ARCH-764).
pub fn summarize(
    stand_ins: &BTreeMap<String, Vec<StandInFact>>,
) -> Result<Option<StandInSummary>, String> {
    summarize_weighted(
        stand_ins
            .iter()
            .map(|(path, facts)| (path.as_str(), facts.as_slice(), 1)),
    )
}

/// Summarize one representative per group of distinct instances with identical stand-ins.
pub fn summarize_weighted<'a>(
    stand_ins: impl IntoIterator<Item = (&'a str, &'a [StandInFact], usize)>,
) -> Result<Option<StandInSummary>, String> {
    let mut specifications: BTreeMap<&str, (SpecificationStandIns, &[StandInFact])> =
        BTreeMap::new();
    let mut components = 0usize;
    let mut instance_facts = 0usize;
    for (path, facts, count) in stand_ins {
        let first = facts
            .first()
            .ok_or_else(|| format!("component '{path}' lists an empty stand-in set"))?;
        let id = first.specification_id.as_str();
        if let Some(other) = facts.iter().find(|fact| fact.specification_id != id) {
            return Err(format!(
                "component '{path}' mixes stand-ins of specifications '{id}' and '{}'",
                other.specification_id
            ));
        }
        let overflow = || format!("stand-in totals overflow usize at specification '{id}'");
        components = components.checked_add(count).ok_or_else(overflow)?;
        instance_facts = facts
            .len()
            .checked_mul(count)
            .and_then(|value| instance_facts.checked_add(value))
            .ok_or_else(overflow)?;
        let mut fresh = false;
        let (specification, expected) = specifications.entry(id).or_insert_with(|| {
            fresh = true;
            (
                SpecificationStandIns {
                    specification_id: id.to_owned(),
                    instances: 0,
                    example_instance: path.to_owned(),
                    entries: Vec::new(),
                },
                facts,
            )
        });
        if *expected != facts {
            return Err(format!(
                "instances of specification '{id}' disagree on stand-ins: '{}' and '{path}'",
                specification.example_instance
            ));
        }
        if path < specification.example_instance.as_str() {
            specification.example_instance = path.to_owned();
        }
        specification.instances = specification
            .instances
            .checked_add(count)
            .ok_or_else(overflow)?;
        if !fresh {
            continue;
        }
        for fact in facts {
            let detail = StandInEntryFact {
                fact: fact.fact.clone(),
                display: fact.display.clone(),
                authored: fact.authored.clone(),
            };
            match specification
                .entries
                .iter_mut()
                .find(|entry| entry.selector == fact.selector)
            {
                Some(entry) => entry.facts.push(detail),
                None => specification.entries.push(StandInEntry {
                    selector: fact.selector.clone(),
                    facts: vec![detail],
                    actual: fact.actual.clone(),
                    reason: fact.reason.clone(),
                }),
            }
        }
    }
    if components == 0 {
        return Ok(None);
    }
    let specifications: Vec<_> = specifications
        .into_values()
        .map(|(specification, _)| specification)
        .collect();
    Ok(Some(StandInSummary {
        entries: specifications.iter().map(|s| s.entries.len()).sum(),
        instance_facts,
        components,
        specifications,
    }))
}

impl StandInSummary {
    /// Readable lines: a summary, then one line per authored entry.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Stand-ins (not known hardware facts): {} entries, {} instance facts on {} components from {} specifications",
            self.entries,
            self.instance_facts,
            self.components,
            self.specifications.len()
        )];
        for specification in &self.specifications {
            let instances = match specification.instances {
                1 => format!("1 instance: {}", specification.example_instance),
                count => format!("{count} instances"),
            };
            for entry in &specification.entries {
                lines.push(format!(
                    "  ⚠ {} ({instances}): {} stands in for {}; {}",
                    specification.specification_id,
                    entry.subject(),
                    entry.actual,
                    entry.reason
                ));
            }
        }
        lines
    }
}

impl StandInEntry {
    fn subject(&self) -> String {
        if self.selector.is_empty() {
            return "whole component".into();
        }
        let values: std::collections::BTreeSet<String> = self
            .facts
            .iter()
            .map(|fact| summarize_value(&fact.authored))
            .collect();
        let value = match values.len() {
            1 => values.into_iter().next().unwrap_or_default(),
            _ => "(values vary)".into(),
        };
        // One fact reads best by its id-named path; several by the selector.
        match self.facts.as_slice() {
            [fact] => format!("{} = {value}", fact.display),
            facts => format!(
                "{} = {value} ({} facts)",
                selector_display(&self.selector),
                facts.len()
            ),
        }
    }
}

/// `/port_capacity_partitions/*/form_factor` as `port_capacity_partitions[*].form_factor`.
fn selector_display(selector: &str) -> String {
    let mut display = String::new();
    for segment in selector.trim_start_matches('/').split('/') {
        let segment = segment.replace("~1", "/").replace("~0", "~");
        if segment == "*" || segment.parse::<usize>().is_ok() {
            display.push_str(&format!("[{segment}]"));
        } else {
            if !display.is_empty() {
                display.push('.');
            }
            display.push_str(&segment);
        }
    }
    display
}

/// Scalars as JSON; arrays and objects by size, leaving full values to JSON.
fn summarize_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Array(items) => format!("[{} items]", items.len()),
        serde_json::Value::Object(fields) => format!("{{{} fields}}", fields.len()),
        scalar => scalar.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(actual: &str) -> StandInFact {
        StandInFact {
            specification_id: "illustrative.server.v1".into(),
            selector: "/terminals/0/connector".into(),
            fact: "/terminals/0/connector".into(),
            display: "terminals[0].connector".into(),
            authored: serde_json::json!("LcDuplex"),
            actual: actual.into(),
            reason: "fixture".into(),
        }
    }

    #[test]
    fn summarize_rejects_instances_of_one_specification_that_disagree() {
        let edited = BTreeMap::from([
            ("hosts[0]/server".to_string(), vec![fact("header")]),
            ("hosts[1]/server".to_string(), vec![fact("other header")]),
        ]);
        let error = summarize(&edited).unwrap_err();
        assert!(
            error.contains("hosts[0]/server") && error.contains("hosts[1]/server"),
            "{error}"
        );
        let same = BTreeMap::from([
            ("hosts[0]/server".to_string(), vec![fact("header")]),
            ("hosts[1]/server".to_string(), vec![fact("header")]),
        ]);
        let summary = summarize(&same).unwrap().unwrap();
        assert_eq!((summary.entries, summary.instance_facts), (1, 2));
        let empty = BTreeMap::from([("hosts[0]/server".to_string(), Vec::new())]);
        assert!(summarize(&empty).is_err());
    }
}
