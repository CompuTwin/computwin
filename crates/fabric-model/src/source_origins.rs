//! Producer-attributed source locations. These records are not checked source authority.
use crate::{FabricDef, MaterializedView};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Provenance attribution is deliberately distinct from source proof or freshness.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceAttribution {
    #[default]
    Producer,
}
/// Original producer input identity; consumers need not have this file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceDocument {
    pub path: String,
    /// Lowercase SHA-256 of the bytes read by the producer.
    pub sha256: String,
}
/// Original one-based source line/column range reported by the producer.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSpan {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}
/// Interned location. Absence of a span does not imply line one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceLocation {
    pub document: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<SourceSpan>,
}
/// Sparse exact native identities with interned document/location records.
/// Fabric and internal ports inherit only their explicit native owner's entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceOrigins {
    pub attribution: SourceAttribution,
    pub documents: Vec<SourceDocument>,
    pub locations: Vec<SourceLocation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub devices: BTreeMap<String, u32>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cables: BTreeMap<String, u32>,
    /// Exact owner -> exact internal component identity -> location.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub components: BTreeMap<String, BTreeMap<String, u32>>,
}
/// Stable cable identities suitable for source attribution in an authored fabric.
pub fn fabric_cable_paths(fabric: &FabricDef) -> impl Iterator<Item = &String> {
    fabric
        .connectors
        .iter()
        .filter_map(|connector| connector.authored_cable_id.as_ref())
        .chain(fabric.cable_assemblies.iter().map(|assembly| &assembly.id))
}

impl SourceOrigins {
    pub fn validate(&self) -> Result<(), String> {
        let mut documents = BTreeSet::new();
        for document in &self.documents {
            if document.path.trim().is_empty()
                || document.sha256.len() != 64
                || !document
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                || !documents.insert(&document.path)
            {
                return Err("invalid or duplicate source origin document".into());
            }
        }
        let mut locations = BTreeSet::new();
        for location in &self.locations {
            if location.document as usize >= self.documents.len() || !locations.insert(location) {
                return Err("invalid or duplicate source origin location".into());
            }
            if let Some(span) = &location.span {
                if span.start_line == 0
                    || span.start_column == 0
                    || span.end_line == 0
                    || span.end_column == 0
                    || (span.start_line, span.start_column) > (span.end_line, span.end_column)
                {
                    return Err("invalid source origin span".into());
                }
            }
        }
        for (id, index) in self
            .devices
            .iter()
            .chain(&self.cables)
            .chain(self.components.values().flat_map(|entries| entries.iter()))
        {
            if id.trim().is_empty() || *index as usize >= self.locations.len() {
                return Err("invalid source origin entity/location reference".into());
            }
        }
        if self
            .components
            .iter()
            .any(|(owner, entries)| owner.trim().is_empty() || entries.is_empty())
        {
            return Err("invalid source origin component owner".into());
        }
        Ok(())
    }
    fn validate_membership(
        &self,
        devices: &BTreeSet<&str>,
        cables: &BTreeSet<&str>,
        topology: Option<&crate::internal_topology::InternalTopologyView>,
    ) -> Result<(), String> {
        self.validate()?;
        if self.devices.keys().any(|id| !devices.contains(id.as_str()))
            || self.cables.keys().any(|id| !cables.contains(id.as_str()))
        {
            return Err("source origin refers to an absent native entity".into());
        }
        for (owner, entries) in &self.components {
            let instance = topology
                .and_then(|t| t.instances.iter().find(|i| i.owner_path == *owner))
                .ok_or("source origin refers to an absent internal owner")?;
            for id in entries.keys() {
                if !instance.topology.components.iter().any(|c| c.id == *id) {
                    return Err("source origin refers to an absent internal component".into());
                }
            }
        }
        Ok(())
    }
    pub fn validate_fabric(&self, fabric: &FabricDef) -> Result<(), String> {
        let devices = fabric
            .switches
            .iter()
            .map(|d| d.path.as_str())
            .chain(fabric.computes.iter().map(|d| d.path.as_str()))
            .chain(fabric.groups.iter().flat_map(|g| {
                g.switches
                    .iter()
                    .map(|d| d.path.as_str())
                    .chain(g.computes.iter().map(|d| d.path.as_str()))
            }))
            .collect();
        let cables = fabric_cable_paths(fabric).map(String::as_str).collect();
        self.validate_membership(&devices, &cables, fabric.internal_topology.as_ref())
    }
    pub fn validate_materialized(&self, view: &MaterializedView) -> Result<(), String> {
        self.validate_membership(
            &view.devices.iter().map(|d| d.path.as_str()).collect(),
            &view
                .cables
                .iter()
                .map(|c| c.id.as_str())
                .chain(view.cable_assemblies.iter().map(|a| a.id.as_str()))
                .collect(),
            view.internal_topology.as_ref(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source_origin() -> SourceOrigins {
        SourceOrigins {
            documents: vec![SourceDocument {
                path: "/unavailable/source.v".into(),
                sha256: "a".repeat(64),
            }],
            locations: vec![SourceLocation {
                document: 0,
                span: None,
            }],
            devices: BTreeMap::from([("host".into(), 0)]),
            ..Default::default()
        }
    }
    #[test]
    fn source_origin_unknown_span_stays_absent_and_invalid_references_fail() {
        let valid = source_origin();
        valid.validate().unwrap();
        assert!(serde_json::to_value(&valid).unwrap()["locations"][0]
            .get("span")
            .is_none());
        let mut invalid = valid.clone();
        invalid.locations[0].document = 1;
        assert!(invalid.validate().is_err());
        invalid = valid.clone();
        invalid.devices.insert("host".into(), 1);
        assert!(invalid.validate().is_err());
        invalid = valid.clone();
        invalid.documents.push(invalid.documents[0].clone());
        assert!(invalid.validate().is_err());
        invalid = valid.clone();
        invalid.locations[0].span = Some(SourceSpan {
            start_line: 0,
            start_column: 1,
            end_line: 1,
            end_column: 2,
        });
        assert!(invalid.validate().is_err());
        invalid.locations[0].span.as_mut().unwrap().start_line = 2;
        assert!(invalid.validate().is_err());
        invalid = valid;
        invalid.documents[0].sha256 = "not-a-hash".into();
        assert!(invalid.validate().is_err());
    }
    #[test]
    fn source_origin_attribution_cannot_be_relabelled_checked() {
        let mut value = serde_json::to_value(source_origin()).unwrap();
        value["attribution"] = serde_json::json!("checked");
        assert!(serde_json::from_value::<SourceOrigins>(value).is_err());
    }
}
