//! One summary of authored omissions (RT-ARCH-739): real parts a component
//! includes that the model leaves out. `validate`, `computwin target` and
//! agent-facing JSON share it so no surface undercounts them silently.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::OmittedPart;

/// Omissions grouped by specification; [`summarize`] checks that instances of
/// one specification share its entries, so each prints once with its total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OmissionSummary {
    /// Omitted part count over every instance.
    pub parts: u64,
    pub components: usize,
    pub specifications: Vec<SpecificationOmissions>,
    /// Totals by part name across specifications.
    pub totals: Vec<OmittedPartTotal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpecificationOmissions {
    pub specification_id: String,
    pub instances: usize,
    pub example_instance: String,
    pub entries: Vec<OmissionEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OmissionEntry {
    pub part: String,
    /// Per instance.
    pub quantity: u64,
    /// Over every instance of the specification.
    pub total: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OmittedPartTotal {
    pub part: String,
    pub quantity: u64,
}

/// Summarize omissions keyed by component instance path; `None` when empty.
///
/// Every instance of one specification must list exactly the first
/// instance's entries, so the per-specification lines are complete; empty
/// lists, an instance mixing specification ids and instances that disagree
/// are rejected (RT-ARCH-764). Every total is a checked sum: an overflowing
/// count is an error, never a wrapped undercount.
pub fn summarize(
    omissions: &BTreeMap<String, Vec<OmittedPart>>,
) -> Result<Option<OmissionSummary>, String> {
    summarize_weighted(
        omissions
            .iter()
            .map(|(path, parts)| (path.as_str(), parts.as_slice(), 1)),
    )
}

/// Summarize one representative per group of distinct instances with identical omissions.
pub fn summarize_weighted<'a>(
    omissions: impl IntoIterator<Item = (&'a str, &'a [OmittedPart], usize)>,
) -> Result<Option<OmissionSummary>, String> {
    let mut specifications: BTreeMap<&str, (SpecificationOmissions, &[OmittedPart])> =
        BTreeMap::new();
    let mut totals: BTreeMap<&str, u64> = BTreeMap::new();
    let mut parts: u64 = 0;
    let mut components = 0usize;
    for (path, omitted, count) in omissions {
        let first = omitted
            .first()
            .ok_or_else(|| format!("component '{path}' lists an empty omission set"))?;
        let id = first.specification_id.as_str();
        if let Some(other) = omitted.iter().find(|part| part.specification_id != id) {
            return Err(format!(
                "component '{path}' mixes omissions of specifications '{id}' and '{}'",
                other.specification_id
            ));
        }
        let (specification, expected) = specifications.entry(id).or_insert_with(|| {
            (
                SpecificationOmissions {
                    specification_id: id.to_owned(),
                    instances: 0,
                    example_instance: path.to_owned(),
                    entries: omitted
                        .iter()
                        .map(|part| OmissionEntry {
                            part: part.part.clone(),
                            quantity: part.quantity,
                            total: 0,
                            reason: part.reason.clone(),
                        })
                        .collect(),
                },
                omitted,
            )
        });
        if *expected != omitted {
            return Err(format!(
                "instances of specification '{id}' disagree on omitted parts: '{}' and '{path}'",
                specification.example_instance
            ));
        }
        if path < specification.example_instance.as_str() {
            specification.example_instance = path.to_owned();
        }
        let count_overflow = || format!("omitted component count overflows usize at '{path}'");
        components = components.checked_add(count).ok_or_else(count_overflow)?;
        specification.instances = specification
            .instances
            .checked_add(count)
            .ok_or_else(count_overflow)?;
        let count = u64::try_from(count).map_err(|_| count_overflow())?;
        let overflow = |part: &OmittedPart| {
            format!(
                "omitted part totals overflow u64 at specification '{id}' part '{}'",
                part.part
            )
        };
        for (part, entry) in omitted.iter().zip(specification.entries.iter_mut()) {
            let quantity = part
                .quantity
                .checked_mul(count)
                .ok_or_else(|| overflow(part))?;
            parts = parts.checked_add(quantity).ok_or_else(|| overflow(part))?;
            let total = totals.entry(part.part.as_str()).or_default();
            *total = total.checked_add(quantity).ok_or_else(|| overflow(part))?;
            entry.total = entry
                .total
                .checked_add(quantity)
                .ok_or_else(|| overflow(part))?;
        }
    }
    if components == 0 {
        return Ok(None);
    }
    Ok(Some(OmissionSummary {
        parts,
        components,
        specifications: specifications
            .into_values()
            .map(|(specification, _)| specification)
            .collect(),
        totals: totals
            .into_iter()
            .map(|(part, quantity)| OmittedPartTotal {
                part: part.to_owned(),
                quantity,
            })
            .collect(),
    }))
}

impl OmissionSummary {
    /// Readable lines: a summary, then one line per authored omission.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Omitted parts (real hardware the model leaves out): {} parts on {} components from {} specifications",
            self.parts,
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
                    "  ⚠ {} ({instances}): {} × {} per instance, {} total; {}",
                    specification.specification_id,
                    entry.quantity,
                    entry.part,
                    entry.total,
                    entry.reason
                ));
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str, quantity: u64) -> OmittedPart {
        OmittedPart {
            specification_id: "illustrative.server.v1".into(),
            part: name.into(),
            quantity,
            reason: "not modeled".into(),
        }
    }

    fn hosts(parts: impl Fn(usize) -> Vec<OmittedPart>) -> BTreeMap<String, Vec<OmittedPart>> {
        (0..8)
            .map(|index| (format!("hosts[{index}]/server"), parts(index)))
            .collect()
    }

    #[test]
    fn summarize_rejects_totals_that_overflow_u64() {
        let omissions: BTreeMap<_, _> = (0..2)
            .map(|index| {
                (
                    format!("hosts[{index}]/server"),
                    vec![part("bezel", 9_223_372_036_854_775_808)],
                )
            })
            .collect();
        let error = summarize(&omissions).unwrap_err();
        assert!(error.contains("overflow u64"), "{error}");
    }

    #[test]
    fn summarize_rejects_instances_of_one_specification_that_disagree() {
        let edited = hosts(|index| vec![part(if index == 0 { "not-in-spec" } else { "bezel" }, 1)]);
        let error = summarize(&edited).unwrap_err();
        assert!(
            error.contains("illustrative.server.v1")
                && error.contains("hosts[0]/server")
                && error.contains("hosts[1]/server"),
            "{error}"
        );
        let same = summarize(&hosts(|_| vec![part("bezel", 1)]))
            .unwrap()
            .unwrap();
        assert_eq!(same.parts, 8);
        assert_eq!(same.specifications[0].entries[0].total, 8);
        assert_eq!(summarize(&BTreeMap::new()).unwrap(), None);
    }

    #[test]
    fn summarize_rejects_empty_or_mixed_specification_instance_lists() {
        let empty = BTreeMap::from([("hosts[0]/server".to_string(), Vec::new())]);
        assert!(summarize(&empty).is_err());
        let mut other = part("lead", 1);
        other.specification_id = "illustrative.fiber.v1".into();
        let mixed =
            BTreeMap::from([("hosts[0]/server".to_string(), vec![part("bezel", 1), other])]);
        assert!(summarize(&mixed).is_err());
    }
}
