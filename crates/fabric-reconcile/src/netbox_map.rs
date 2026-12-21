//! The authored NetBox identity map, `computwin.netbox-map/v1`.
//!
//! NetBox object IDs never equal design paths. `gather --provider netbox`
//! therefore requires this explicit, versioned JSON side input: it maps NetBox
//! device and port IDs to design device and port paths, and NetBox cable-type
//! choices to a connector type and medium. Anything on a gathered cable that
//! the map does not name is rejected. A person writes or reviews the map; the
//! proposal document ([`crate::netbox_map_proposal`]) is a different format and
//! is rejected here by its format identity.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Context, Result};
use fabric_model::codec::{decode_json, parse_json_value, DocumentContext};
use fabric_model::CableMedium;
use serde::{Deserialize, Serialize};

use crate::desired_catalog::DesignCatalog;

/// Format identity of the identity map. A changed format is a new version and
/// the old one is rejected.
pub const NETBOX_MAP_FORMAT: &str = "computwin.netbox-map/v1";

/// Format identity of the reviewable proposal, which is not a map.
pub const NETBOX_MAP_PROPOSAL_FORMAT: &str = "computwin.netbox-map-proposal/v1";

/// NetBox termination types that can map to a design port.
pub const MAPPABLE_TERMINATION_TYPES: [&str; 3] =
    ["dcim.interface", "dcim.frontport", "dcim.rearport"];

/// NetBox termination types a map may exclude. Power and console cables are
/// not modeled connections (RT-ARCH-387), so nothing could match them.
pub const EXCLUDABLE_TERMINATION_TYPES: [&str; 5] = [
    "dcim.powerport",
    "dcim.poweroutlet",
    "dcim.powerfeed",
    "dcim.consoleport",
    "dcim.consoleserverport",
];

/// Whether cables with NetBox status `decommissioning` are gathered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecommissioningCables {
    Include,
    Exclude,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapDevice {
    pub netbox_id: u64,
    pub design_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapPort {
    /// One of [`MAPPABLE_TERMINATION_TYPES`].
    pub object_type: String,
    pub netbox_id: u64,
    pub design_path: String,
}

/// Connector and medium for one NetBox cable-type choice value (for example
/// `mmf-om4`). At least one is given. A cable type the map omits stays typed
/// absence on the observed link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapCableType {
    pub cable_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium: Option<CableMedium>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetBoxMap {
    pub format: String,
    /// Required when a gathered NetBox has a `decommissioning` cable; gather
    /// fails naming the cable otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decommissioning_cables: Option<DecommissioningCables>,
    /// Opt-in; empty by default. Cables with a termination of one of these
    /// types are counted and not gathered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_termination_types: Vec<String>,
    pub devices: Vec<MapDevice>,
    pub ports: Vec<MapPort>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cable_types: Vec<MapCableType>,
}

impl NetBoxMap {
    pub fn new() -> Self {
        Self {
            format: NETBOX_MAP_FORMAT.to_string(),
            decommissioning_cables: None,
            excluded_termination_types: Vec::new(),
            devices: Vec::new(),
            ports: Vec::new(),
            cable_types: Vec::new(),
        }
    }

    /// Decode a map. Unknown fields, duplicate keys, trailing input, another
    /// format identity and any internal inconsistency are errors.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let context = DocumentContext::new("netbox-map", "v1");
        let value = parse_json_value(bytes, context)?;
        match value.get("format").and_then(|format| format.as_str()) {
            Some(NETBOX_MAP_FORMAT) => {}
            Some(NETBOX_MAP_PROPOSAL_FORMAT) => bail!(
                "this file is a {NETBOX_MAP_PROPOSAL_FORMAT} document, not a map; review it and \
                 save its `map` object (a {NETBOX_MAP_FORMAT} document) to a file of its own"
            ),
            Some(other) => bail!(
                "{}",
                fabric_model::format_id::unsupported_format("NetBox map", other, NETBOX_MAP_FORMAT)
            ),
            None => bail!(
                "{}",
                fabric_model::format_id::unsupported_format("NetBox map", "", NETBOX_MAP_FORMAT)
            ),
        }
        let map: Self = decode_json(bytes, context)?;
        map.validate()?;
        Ok(map)
    }

    /// Canonical JSON: entries sorted, two-space indent, trailing newline.
    pub fn encode(&self) -> Result<String> {
        let mut canonical = self.clone();
        canonical.devices.sort_by_key(|device| device.netbox_id);
        canonical
            .ports
            .sort_by(|a, b| (&a.object_type, a.netbox_id).cmp(&(&b.object_type, b.netbox_id)));
        canonical
            .cable_types
            .sort_by(|a, b| a.cable_type.cmp(&b.cable_type));
        canonical.excluded_termination_types.sort();
        canonical.validate()?;
        let mut json = serde_json::to_string_pretty(&canonical)?;
        json.push('\n');
        Ok(json)
    }

    /// Check the map by itself: positive IDs, one entry per NetBox object and
    /// per design path, closed vocabularies.
    pub fn validate(&self) -> Result<()> {
        if self.format != NETBOX_MAP_FORMAT {
            bail!(
                "{}",
                fabric_model::format_id::unsupported_format(
                    "NetBox map",
                    &self.format,
                    NETBOX_MAP_FORMAT
                )
            );
        }
        let mut ids = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for device in &self.devices {
            if device.netbox_id == 0 {
                bail!(
                    "map device {:?} has a non-positive NetBox ID",
                    device.design_path
                );
            }
            if device.design_path.is_empty() {
                bail!("map device {} has an empty design path", device.netbox_id);
            }
            if !ids.insert(device.netbox_id) {
                bail!("NetBox device {} is mapped twice", device.netbox_id);
            }
            if !paths.insert(device.design_path.as_str()) {
                bail!(
                    "design device {:?} is mapped from more than one NetBox device",
                    device.design_path
                );
            }
        }
        let mut ids = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for port in &self.ports {
            if !MAPPABLE_TERMINATION_TYPES.contains(&port.object_type.as_str()) {
                bail!(
                    "map port {:?} has unsupported NetBox object type {:?}; expected one of {}",
                    port.design_path,
                    port.object_type,
                    MAPPABLE_TERMINATION_TYPES.join(", ")
                );
            }
            if port.netbox_id == 0 {
                bail!(
                    "map port {:?} has a non-positive NetBox ID",
                    port.design_path
                );
            }
            if port.design_path.is_empty() {
                bail!(
                    "map port {} {} has an empty design path",
                    port.object_type,
                    port.netbox_id
                );
            }
            if !ids.insert((port.object_type.as_str(), port.netbox_id)) {
                bail!(
                    "NetBox {} {} is mapped twice",
                    port.object_type,
                    port.netbox_id
                );
            }
            if !paths.insert(port.design_path.as_str()) {
                bail!(
                    "design port {:?} is mapped from more than one NetBox port",
                    port.design_path
                );
            }
        }
        let mut seen = BTreeSet::new();
        for excluded in &self.excluded_termination_types {
            if !EXCLUDABLE_TERMINATION_TYPES.contains(&excluded.as_str()) {
                bail!(
                    "excluded_termination_types has {excluded:?}; the closed vocabulary is {}",
                    EXCLUDABLE_TERMINATION_TYPES.join(", ")
                );
            }
            if !seen.insert(excluded.as_str()) {
                bail!("excluded_termination_types lists {excluded:?} twice");
            }
        }
        let mut seen = BTreeSet::new();
        for entry in &self.cable_types {
            if entry.cable_type.trim().is_empty() {
                bail!("a cable_types entry has an empty cable_type");
            }
            if entry.connector_type.is_none() && entry.medium.is_none() {
                bail!(
                    "cable type {:?} gives neither connector_type nor medium",
                    entry.cable_type
                );
            }
            if entry
                .connector_type
                .as_deref()
                .is_some_and(|connector| connector.trim().is_empty())
            {
                bail!(
                    "cable type {:?} has an empty connector_type",
                    entry.cable_type
                );
            }
            if !seen.insert(entry.cable_type.as_str()) {
                bail!("cable type {:?} is mapped twice", entry.cable_type);
            }
        }
        Ok(())
    }

    /// Check that every design path the map names exists in the design.
    /// Whether a mapped port sits on the mapped device is checked against
    /// NetBox at gather.
    pub fn check_against_design(&self, catalog: &dyn DesignCatalog) -> Result<()> {
        let mut problems = Vec::new();
        for device in &self.devices {
            if catalog.device(&device.design_path).is_none() {
                problems.push(format!(
                    "map device {} names design path {:?}, which the design does not declare as a device",
                    device.netbox_id, device.design_path
                ));
            }
        }
        for port in &self.ports {
            if catalog.port_owner(&port.design_path).is_none() {
                problems.push(format!(
                    "map port {} {} names design path {:?}, which the design does not declare as a port",
                    port.object_type, port.netbox_id, port.design_path
                ));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            bail!("{}", cap_problems(&problems))
        }
    }

    pub(crate) fn device_index(&self) -> BTreeMap<u64, &str> {
        self.devices
            .iter()
            .map(|device| (device.netbox_id, device.design_path.as_str()))
            .collect()
    }

    pub(crate) fn port_index(&self) -> BTreeMap<(&str, u64), &str> {
        self.ports
            .iter()
            .map(|port| {
                (
                    (port.object_type.as_str(), port.netbox_id),
                    port.design_path.as_str(),
                )
            })
            .collect()
    }

    pub(crate) fn cable_type(&self, value: &str) -> Option<&MapCableType> {
        self.cable_types
            .iter()
            .find(|entry| entry.cable_type == value)
    }

    pub(crate) fn excludes(&self, object_type: &str) -> bool {
        self.excluded_termination_types
            .iter()
            .any(|excluded| excluded == object_type)
    }
}

impl Default for NetBoxMap {
    fn default() -> Self {
        Self::new()
    }
}

/// Join problems into one error text, naming at most 20.
pub(crate) fn cap_problems(problems: &[String]) -> String {
    const SHOWN: usize = 20;
    let mut text = problems
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    if problems.len() > SHOWN {
        text.push_str(&format!("\n... and {} more", problems.len() - SHOWN));
    }
    text
}

/// Read a map file.
pub fn read_map_file(path: &std::path::Path) -> Result<NetBoxMap> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("Failed to read NetBox map {}", path.display()))?;
    NetBoxMap::decode(&bytes).with_context(|| format!("Invalid NetBox map {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"{"format":"computwin.netbox-map/v1",
        "devices":[{"netbox_id":1,"design_path":"dc/sw0"}],
        "ports":[{"object_type":"dcim.interface","netbox_id":10,"design_path":"dc/sw0/p0"}]}"#;

    #[test]
    fn a_map_round_trips_canonically() {
        let map = NetBoxMap::decode(MINIMAL.as_bytes()).unwrap();
        let encoded = map.encode().unwrap();
        assert_eq!(NetBoxMap::decode(encoded.as_bytes()).unwrap(), map);
        assert_eq!(
            NetBoxMap::decode(encoded.as_bytes())
                .unwrap()
                .encode()
                .unwrap(),
            encoded
        );
    }

    #[test]
    fn unknown_fields_duplicate_keys_and_trailing_input_are_rejected() {
        for bad in [
            MINIMAL.replace(r#""devices""#, r#""extra":1,"devices""#),
            MINIMAL.replace(r#""netbox_id":1,"#, r#""netbox_id":1,"role":"leaf","#),
            MINIMAL.replace(r#""devices""#, r#""devices":[],"devices""#),
            format!("{MINIMAL} {{}}"),
        ] {
            assert!(NetBoxMap::decode(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_the_current_format_is_a_map_and_a_proposal_is_named() {
        for other in [
            "computwin.netbox-map/v0",
            "computwin.netbox-map/v2",
            "racktwin.netbox-map/v1",
            "netbox-map",
        ] {
            let doc = MINIMAL.replace(NETBOX_MAP_FORMAT, other);
            let error = NetBoxMap::decode(doc.as_bytes()).unwrap_err().to_string();
            assert_eq!(
                error,
                format!(
                    "unsupported NetBox map format: found {other}, accepted {NETBOX_MAP_FORMAT}"
                )
            );
        }
        let error = NetBoxMap::decode(br#"{"devices":[],"ports":[]}"#)
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            format!("unsupported NetBox map format: found , accepted {NETBOX_MAP_FORMAT}")
        );
        let doc = MINIMAL.replace(NETBOX_MAP_FORMAT, NETBOX_MAP_PROPOSAL_FORMAT);
        let error = NetBoxMap::decode(doc.as_bytes()).unwrap_err().to_string();
        assert!(error.contains(NETBOX_MAP_PROPOSAL_FORMAT), "{error}");
        assert!(NetBoxMap::decode(br#"{"devices":[],"ports":[]}"#).is_err());
    }

    #[test]
    fn the_map_rejects_duplicates_zero_ids_and_vocabulary_outside_the_closed_set() {
        let mut map = NetBoxMap::decode(MINIMAL.as_bytes()).unwrap();
        let ok = map.clone();
        let mut check = |change: &dyn Fn(&mut NetBoxMap), needle: &str| {
            map = ok.clone();
            change(&mut map);
            let error = map.validate().unwrap_err().to_string();
            assert!(error.contains(needle), "{error}");
        };
        check(&|m| m.devices.push(m.devices[0].clone()), "mapped twice");
        check(
            &|m| {
                m.devices.push(MapDevice {
                    netbox_id: 2,
                    design_path: "dc/sw0".into(),
                })
            },
            "more than one NetBox device",
        );
        check(&|m| m.devices[0].netbox_id = 0, "non-positive");
        check(
            &|m| m.ports[0].object_type = "dcim.powerport".into(),
            "unsupported NetBox object type",
        );
        check(
            &|m| m.excluded_termination_types = vec!["dcim.interface".into()],
            "closed vocabulary",
        );
        check(
            &|m| {
                m.excluded_termination_types =
                    vec!["dcim.powerport".into(), "dcim.powerport".into()]
            },
            "twice",
        );
        check(
            &|m| {
                m.cable_types = vec![MapCableType {
                    cable_type: "mmf-om4".into(),
                    connector_type: None,
                    medium: None,
                }]
            },
            "neither connector_type nor medium",
        );
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn the_decommissioning_policy_and_exclusions_decode() {
        let doc = r#"{"format":"computwin.netbox-map/v1","decommissioning_cables":"exclude",
            "excluded_termination_types":["dcim.powerport","dcim.consoleport"],
            "devices":[],"ports":[],
            "cable_types":[{"cable_type":"mmf-om4","connector_type":"LcDuplex","medium":"fiber"}]}"#;
        let map = NetBoxMap::decode(doc.as_bytes()).unwrap();
        assert_eq!(
            map.decommissioning_cables,
            Some(DecommissioningCables::Exclude)
        );
        assert!(map.excludes("dcim.consoleport"));
        let bad = doc.replace("exclude\"", "maybe\"");
        assert!(NetBoxMap::decode(bad.as_bytes()).is_err());
    }
}
