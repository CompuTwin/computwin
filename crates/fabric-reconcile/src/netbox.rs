//! NetBox REST API client and observed-state gathering.
//!
//! Fetches devices and cables from a NetBox DCIM instance via its REST API
//! and converts them into [`ObservedTopology`] for reconciliation. NetBox
//! object IDs never equal design paths, so every device and port on a gathered
//! cable must be named by the explicit identity map
//! ([`crate::netbox_map::NetBoxMap`]); the observed topology is keyed by the
//! design paths the map gives, and the NetBox IDs stay as evidence. Device
//! class and tier come from the desired model, never from a NetBox role or a
//! name.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::desired_catalog::DesignCatalog;
use crate::netbox_map::{
    cap_problems, DecommissioningCables, NetBoxMap, MAPPABLE_TERMINATION_TYPES,
};
use crate::{Evidence, EvidenceKind, ObservedDevice, ObservedLink, ObservedTopology};

// ─── NetBox API response types ──────────────────────────────────
//
// These follow the NetBox 4.x REST documentation. They are not NetBox
// documents CompuTwin owns, so unknown fields are ignored; every field that
// gather uses is read exactly.

/// Paginated response wrapper used by all NetBox list endpoints.
#[derive(Debug, Deserialize)]
struct Paginated<T> {
    #[allow(dead_code)]
    count: usize,
    next: Option<String>,
    results: Vec<T>,
}

/// A NetBox choice field. NetBox 4.x serializes it as `{value, label}`; a bare
/// string is read as the value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub(crate) enum Choice {
    Object {
        value: String,
        #[allow(dead_code)]
        label: Option<String>,
    },
    Bare(String),
}

impl Choice {
    pub(crate) fn value(&self) -> &str {
        match self {
            Choice::Object { value, .. } | Choice::Bare(value) => value,
        }
    }
}

/// A device from `GET /api/dcim/devices/`. The name can be null.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct NetBoxDevice {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
}

/// A cable from `GET /api/dcim/cables/`.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct NetBoxCable {
    pub(crate) id: u64,
    pub(crate) label: Option<String>,
    pub(crate) status: Option<Choice>,
    pub(crate) a_terminations: Vec<Termination>,
    pub(crate) b_terminations: Vec<Termination>,
    pub(crate) length: Option<f64>,
    pub(crate) length_unit: Option<Choice>,
    #[serde(rename = "type")]
    pub(crate) cable_type: Option<Choice>,
}

/// A cable termination (one end of a cable).
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Termination {
    pub(crate) object_type: String,
    pub(crate) object_id: u64,
    pub(crate) object: TerminationObject,
}

/// The resolved object at a termination endpoint.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TerminationObject {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) device: Option<DeviceRef>,
}

/// The device that owns a termination object.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct DeviceRef {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
}

/// Devices and cables fetched from one NetBox instance.
#[derive(Debug, Clone)]
pub struct NetBoxSnapshot {
    pub(crate) devices: Vec<NetBoxDevice>,
    pub(crate) cables: Vec<NetBoxCable>,
}

impl NetBoxSnapshot {
    /// Read a snapshot from the JSON bodies of one `devices` page and one
    /// `cables` page, as the REST API returns them. A page with a `next` link
    /// is rejected: fetch through [`NetBoxClient`] to follow pagination.
    pub fn from_pages(devices_json: &str, cables_json: &str) -> Result<Self> {
        let devices: Paginated<NetBoxDevice> =
            serde_json::from_str(devices_json).context("Failed to parse NetBox devices page")?;
        let cables: Paginated<NetBoxCable> =
            serde_json::from_str(cables_json).context("Failed to parse NetBox cables page")?;
        if devices.next.is_some() || cables.next.is_some() {
            bail!("a NetBox page has a next link; fetch it through the client");
        }
        Ok(Self {
            devices: devices.results,
            cables: cables.results,
        })
    }

    /// Fetch devices and cables, optionally filtered by site slug.
    pub fn fetch(client: &NetBoxClient, site: Option<&str>) -> Result<Self> {
        let devices = client
            .get_devices(site)
            .context("Failed to fetch devices from NetBox")?;
        let cables = client
            .get_cables(site)
            .context("Failed to fetch cables from NetBox")?;
        Ok(Self { devices, cables })
    }
}

/// What gather counted and did not gather.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetBoxGatherReport {
    /// NetBox cables turned into observed links.
    pub cables_gathered: usize,
    /// Cables with status `planned`: counted, never observed.
    pub planned_cables_skipped: usize,
    /// `decommissioning` cables left out by `decommissioning_cables: exclude`.
    pub decommissioning_cables_excluded: usize,
    /// Cables with a termination of an `excluded_termination_types` type.
    pub excluded_cables: usize,
    /// NetBox devices the map does not name (and no gathered cable uses).
    pub devices_not_in_map: usize,
}

/// Observed topology keyed by design paths, plus the gather counts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetBoxGatherResult {
    pub topology: ObservedTopology,
    pub report: NetBoxGatherReport,
}

// ─── NetBox HTTP client ─────────────────────────────────────────

/// Synchronous HTTP client for the NetBox REST API.
pub struct NetBoxClient {
    client: reqwest::blocking::Client,
    base_url: String,
    token: String,
}

/// Extract the origin (scheme + host + port) from a parsed URL for comparison.
fn origin_of(url: &reqwest::Url) -> String {
    match url.port() {
        Some(port) => format!(
            "{}://{}:{}",
            url.scheme(),
            url.host_str().unwrap_or(""),
            port
        ),
        None => format!("{}://{}", url.scheme(), url.host_str().unwrap_or("")),
    }
}

impl NetBoxClient {
    /// The instance's base URL, without a trailing slash.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Create a new client.
    ///
    /// `base_url` should be the root URL of the NetBox instance, e.g.
    /// `https://netbox.example.com`. Trailing slashes are stripped.
    pub fn new(base_url: &str, token: &str) -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .context("Failed to build HTTP client")?;

        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            token: token.to_string(),
        })
    }

    /// Fetch all pages of a paginated NetBox endpoint.
    ///
    /// `path` is relative to the base URL, e.g. `/api/dcim/devices/`.
    fn get_all<T: DeserializeOwned>(&self, path: &str, params: &[(&str, &str)]) -> Result<Vec<T>> {
        let mut all_results = Vec::new();

        // Build initial URL with properly encoded query parameters
        let mut parsed_url = reqwest::Url::parse(&format!("{}{}", self.base_url, path))
            .with_context(|| format!("Failed to parse base URL: {}{}", self.base_url, path))?;
        if !params.is_empty() {
            parsed_url.query_pairs_mut().extend_pairs(params.iter());
        }
        let mut url = parsed_url.to_string();

        // Extract base origin (scheme + host + port) for pagination safety
        let base_origin = origin_of(&parsed_url);

        loop {
            let resp = self
                .client
                .get(&url)
                .header("Authorization", format!("Token {}", self.token))
                .header("Accept", "application/json")
                .send()
                .with_context(|| format!("HTTP request failed: {}", url))?;

            let status = resp.status();
            if !status.is_success() {
                let body = resp.text().unwrap_or_default();
                anyhow::bail!("NetBox API error ({}): {} — {}", status.as_u16(), url, body);
            }

            let page: Paginated<T> = resp
                .json()
                .with_context(|| format!("Failed to parse NetBox response from {}", url))?;

            all_results.extend(page.results);

            match page.next {
                Some(next_url) => {
                    // Validate that the next URL shares the same origin to
                    // prevent SSRF / token leakage to arbitrary hosts.
                    let parsed = reqwest::Url::parse(&next_url)
                        .with_context(|| format!("Invalid pagination URL: {}", next_url))?;
                    let next_origin = origin_of(&parsed);
                    if next_origin != base_origin {
                        anyhow::bail!(
                            "Pagination URL origin mismatch: expected {}, got {} (url: {})",
                            base_origin,
                            next_origin,
                            next_url
                        );
                    }
                    url = next_url;
                }
                None => break,
            }
        }

        Ok(all_results)
    }

    /// Fetch devices, optionally filtered by site slug.
    fn get_devices(&self, site: Option<&str>) -> Result<Vec<NetBoxDevice>> {
        let mut params = vec![("limit", "1000")];
        let site_owned;
        if let Some(s) = site {
            site_owned = s.to_string();
            params.push(("site", &site_owned));
        }
        self.get_all("/api/dcim/devices/", &params)
    }

    /// Fetch cables, optionally filtered by site slug.
    fn get_cables(&self, site: Option<&str>) -> Result<Vec<NetBoxCable>> {
        let mut params = vec![("limit", "1000")];
        let site_owned;
        if let Some(s) = site {
            site_owned = s.to_string();
            params.push(("site", &site_owned));
        }
        self.get_all("/api/dcim/cables/", &params)
    }
}

// ─── Gather algorithm ───────────────────────────────────────────

/// Gather observed topology from a NetBox instance, keyed by the design paths
/// the identity `map` gives. See [`ingest_mapped`].
pub fn gather_from_netbox(
    client: &NetBoxClient,
    site: Option<&str>,
    map: &NetBoxMap,
    catalog: &dyn DesignCatalog,
) -> Result<NetBoxGatherResult> {
    let gathered_at = Utc::now();
    let snapshot = NetBoxSnapshot::fetch(client, site)?;
    ingest_mapped(
        &snapshot,
        map,
        catalog,
        &format!("netbox:{}", client.base_url),
        site.unwrap_or("netbox"),
        gathered_at,
    )
}

/// Turn a NetBox snapshot into an observed topology keyed by design paths.
///
/// Every device and port on a gathered cable must be named by `map`, and every
/// path the map names must exist in `catalog`; otherwise the whole gather is
/// rejected with every problem named. NetBox object IDs stay as evidence on
/// the observed devices and links. Device class and tier come from `catalog`.
/// Cables with status `planned` are counted and not gathered; `decommissioning`
/// cables follow the map's `decommissioning_cables`; an unknown status is an
/// error.
pub fn ingest_mapped(
    snapshot: &NetBoxSnapshot,
    map: &NetBoxMap,
    catalog: &dyn DesignCatalog,
    source: &str,
    name: &str,
    gathered_at: DateTime<Utc>,
) -> Result<NetBoxGatherResult> {
    map.check_against_design(catalog)?;
    let device_map = map.device_index();
    let port_map = map.port_index();

    let mut netbox_devices: HashMap<u64, &NetBoxDevice> = HashMap::new();
    for device in &snapshot.devices {
        if device.id == 0 {
            bail!("NetBox device ID must be positive");
        }
        if netbox_devices.insert(device.id, device).is_some() {
            bail!(
                "duplicate NetBox device identity {}",
                netbox_identity("dcim.device", device.id)
            );
        }
    }
    let mut problems = Vec::new();
    for (id, path) in &device_map {
        if !netbox_devices.contains_key(id) {
            problems.push(format!(
                "map device {} ({path:?}) is not in the NetBox data; check the site filter",
                netbox_identity("dcim.device", *id)
            ));
        }
    }

    let mut cables: Vec<&NetBoxCable> = snapshot.cables.iter().collect();
    cables.sort_by_key(|cable| cable.id);
    let mut report = NetBoxGatherReport::default();
    let mut links = Vec::new();
    let mut used_endpoints: HashMap<(String, u64), u64> = HashMap::new();
    let mut previous_cable = None;
    for cable in cables {
        if cable.id == 0 {
            bail!("NetBox cable ID must be positive");
        }
        if previous_cable == Some(cable.id) {
            bail!(
                "duplicate NetBox cable identity {}",
                netbox_identity("dcim.cable", cable.id)
            );
        }
        previous_cable = Some(cable.id);
        let cable_identity = netbox_identity("dcim.cable", cable.id);
        match cable.status.as_ref().map(Choice::value) {
            Some("connected") => {}
            Some("planned") => {
                report.planned_cables_skipped += 1;
                continue;
            }
            Some("decommissioning") => match map.decommissioning_cables {
                Some(DecommissioningCables::Include) => {}
                Some(DecommissioningCables::Exclude) => {
                    report.decommissioning_cables_excluded += 1;
                    continue;
                }
                None => {
                    problems.push(format!(
                        "{cable_identity} has status decommissioning; set `decommissioning_cables` \
                         to include or exclude in the map"
                    ));
                    continue;
                }
            },
            Some(other) => {
                problems.push(format!("{cable_identity} has unknown status {other:?}"));
                continue;
            }
            None => {
                problems.push(format!("{cable_identity} has no status"));
                continue;
            }
        }
        if cable
            .a_terminations
            .iter()
            .chain(&cable.b_terminations)
            .any(|termination| map.excludes(&termination.object_type))
        {
            report.excluded_cables += 1;
            continue;
        }
        match ingest_cable(
            cable,
            &cable_identity,
            map,
            &device_map,
            &port_map,
            &netbox_devices,
            catalog,
            &mut used_endpoints,
            source,
            gathered_at,
        ) {
            Ok(link) => links.push(link),
            Err(error) => problems.push(error.to_string()),
        }
    }
    if !problems.is_empty() {
        bail!(
            "the NetBox data does not match the identity map:\n{}",
            cap_problems(&problems)
        );
    }
    report.cables_gathered = links.len();
    report.devices_not_in_map = snapshot
        .devices
        .iter()
        .filter(|device| !device_map.contains_key(&device.id))
        .count();

    let mut ports_seen: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for link in &links {
        ports_seen
            .entry(link.src_device.as_str())
            .or_default()
            .insert(link.src_port.as_str());
        ports_seen
            .entry(link.dst_device.as_str())
            .or_default()
            .insert(link.dst_port.as_str());
    }
    let mut devices = Vec::with_capacity(device_map.len());
    for (netbox_id, path) in &device_map {
        let desired = catalog
            .device(path)
            .expect("check_against_design verified the device");
        devices.push(ObservedDevice {
            path: desired.path.clone(),
            device_type: desired.device_type,
            tier: desired.tier.clone(),
            evidence: Evidence {
                source: format!("{source}; {}", netbox_identity("dcim.device", *netbox_id)),
                kind: EvidenceKind::Import,
                last_seen: gathered_at,
                confidence: 1.0,
            },
            ports_seen: ports_seen
                .get(desired.path.as_str())
                .map(|ports| ports.iter().map(|port| port.to_string()).collect())
                .unwrap_or_default(),
        });
    }
    devices.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(NetBoxGatherResult {
        topology: ObservedTopology {
            name: name.to_string(),
            gathered_at,
            devices,
            links,
        },
        report,
    })
}

/// One resolved side of a cable: the design device and port it maps to.
struct Endpoint {
    design_device: String,
    design_port: String,
    port_key: (String, u64),
    port_identity: String,
}

#[allow(clippy::too_many_arguments)]
fn ingest_cable(
    cable: &NetBoxCable,
    cable_identity: &str,
    map: &NetBoxMap,
    device_map: &BTreeMap<u64, &str>,
    port_map: &BTreeMap<(&str, u64), &str>,
    netbox_devices: &HashMap<u64, &NetBoxDevice>,
    catalog: &dyn DesignCatalog,
    used_endpoints: &mut HashMap<(String, u64), u64>,
    source: &str,
    gathered_at: DateTime<Utc>,
) -> Result<ObservedLink> {
    let mut problems = Vec::new();
    let mut endpoint = |side: &str, terminations: &[Termination]| -> Option<Endpoint> {
        let [term] = terminations else {
            problems.push(format!(
                "{cable_identity} side {side} must have exactly one termination; found {}",
                terminations.len()
            ));
            return None;
        };
        let port_identity = netbox_identity(&term.object_type, term.object_id);
        if !MAPPABLE_TERMINATION_TYPES.contains(&term.object_type.as_str()) {
            problems.push(format!(
                "{cable_identity} side {side} has unsupported termination type {:?}; map it out \
                 with `excluded_termination_types` if it is a power or console cable",
                term.object_type
            ));
            return None;
        }
        if term.object_id == 0 || term.object.id != term.object_id {
            problems.push(format!(
                "{cable_identity} side {side} termination {port_identity} contradicts its \
                 embedded object ID {}",
                term.object.id
            ));
            return None;
        }
        let Some(owner) = term.object.device.as_ref() else {
            problems.push(format!(
                "{cable_identity} side {side} termination {port_identity} has no device owner"
            ));
            return None;
        };
        let owner_identity = netbox_identity("dcim.device", owner.id);
        let Some(record) = netbox_devices.get(&owner.id) else {
            problems.push(format!(
                "{cable_identity} side {side} termination {port_identity} references unknown \
                 {owner_identity}"
            ));
            return None;
        };
        if let (Some(embedded), Some(recorded)) = (&owner.name, &record.name) {
            if embedded != recorded {
                problems.push(format!(
                    "{cable_identity} side {side} termination {port_identity} names \
                     {owner_identity} as {embedded:?}, but the device record names it {recorded:?}"
                ));
                return None;
            }
        }
        let display = owner.name.as_deref().unwrap_or("<unnamed>");
        let design_device = device_map.get(&owner.id);
        if design_device.is_none() {
            problems.push(format!(
                "{cable_identity} side {side}: NetBox device {owner_identity} ({display:?}) is not \
                 in the map"
            ));
        }
        let design_port = port_map.get(&(term.object_type.as_str(), term.object_id));
        if design_port.is_none() {
            problems.push(format!(
                "{cable_identity} side {side}: NetBox {} {} ({:?} on {display:?}) is not in the map",
                term.object_type, term.object_id, term.object.name
            ));
        }
        let (design_device, design_port) = (design_device?, design_port?);
        match catalog.port_owner(design_port) {
            Some(design_owner) if design_owner == *design_device => {}
            Some(design_owner) => {
                problems.push(format!(
                    "{cable_identity} side {side}: {port_identity} maps to design port \
                     {design_port:?}, which belongs to design device {design_owner:?}, but its \
                     NetBox device {owner_identity} maps to {design_device:?}"
                ));
                return None;
            }
            None => return None,
        }
        Some(Endpoint {
            design_device: (*design_device).to_string(),
            design_port: (*design_port).to_string(),
            port_key: (term.object_type.clone(), term.object_id),
            port_identity,
        })
    };
    let a = endpoint("A", &cable.a_terminations);
    let b = endpoint("B", &cable.b_terminations);
    let (Some(a), Some(b)) = (a, b) else {
        bail!("{}", problems.join("\n"));
    };
    if !problems.is_empty() {
        bail!("{}", problems.join("\n"));
    }
    for end in [&a, &b] {
        if let Some(previous) = used_endpoints.insert(end.port_key.clone(), cable.id) {
            bail!(
                "{cable_identity} reuses termination endpoint {}, already on {}",
                end.port_identity,
                netbox_identity("dcim.cable", previous)
            );
        }
    }
    let length_m = convert_length(cable.length, cable.length_unit.as_ref().map(Choice::value))
        .with_context(|| format!("invalid length on {cable_identity}"))?;
    let cable_type = cable
        .cable_type
        .as_ref()
        .and_then(|choice| map.cable_type(choice.value()));
    let label = cable
        .label
        .as_deref()
        .filter(|label| !label.is_empty())
        .map(|label| format!(" label={label:?}"))
        .unwrap_or_default();
    Ok(ObservedLink {
        src_device: a.design_device,
        src_port: a.design_port,
        dst_device: b.design_device,
        dst_port: b.design_port,
        cable_id: Some(cable_identity.to_string()),
        connector_type: cable_type.and_then(|entry| entry.connector_type.clone()),
        medium: cable_type.and_then(|entry| entry.medium),
        length_m,
        evidence: Evidence {
            source: format!(
                "{source}; {cable_identity}{label}; a={}; b={}",
                a.port_identity, b.port_identity
            ),
            kind: EvidenceKind::Import,
            last_seen: gathered_at,
            confidence: 1.0,
        },
    })
}

fn netbox_identity(object_type: &str, id: u64) -> String {
    format!("netbox:{object_type}:{id}")
}

/// Convert a NetBox length and exact unit to meters.
pub(crate) fn convert_length(length: Option<f64>, unit: Option<&str>) -> Result<Option<f64>> {
    let (value, unit) = match (length, unit) {
        (None, None) => return Ok(None),
        (Some(_), None) => bail!("length value is present but length_unit is absent"),
        (None, Some(unit)) => bail!("length_unit {unit:?} is present but length value is absent"),
        (Some(value), Some(unit)) => (value, unit),
    };
    if !value.is_finite() || value <= 0.0 {
        bail!("length must be finite and positive; found {value}");
    }
    let factor = match unit {
        "mm" => 0.001,
        "cm" => 0.01,
        "m" => 1.0,
        "km" => 1000.0,
        "in" => 0.0254,
        "ft" => 0.3048,
        "mi" => 1609.344,
        _ => bail!("unknown NetBox length unit {unit:?}"),
    };
    let meters = value * factor;
    if !meters.is_finite() || meters <= 0.0 {
        bail!("converted length must be finite and positive; found {meters} meters");
    }
    Ok(Some(meters))
}

// ─── Tests ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netbox_map::{MapCableType, MapDevice, MapPort};
    use crate::test_support::{cable, design, snapshot, termination};
    use crate::ObservedDeviceType;
    use serde_json::json;

    /// RT-ARCH-758: NetBox 4.x serializes choice fields (length unit, cable
    /// type, status) as `{value, label}` objects, and a device name can be null.
    /// The payload shapes follow the NetBox 4.x REST documentation; they were
    /// not recorded from a live instance.
    #[test]
    fn netbox_4x_choice_fields_and_null_device_names_deserialize() {
        let cables = r#"{
            "count": 2, "next": null,
            "results": [
                {
                    "id": 1, "label": "", "status": {"value": "connected", "label": "Connected"},
                    "type": {"value": "mmf-om4", "label": "MMF OM4"},
                    "length": 2.0, "length_unit": {"value": "m", "label": "Meters"},
                    "a_terminations": [], "b_terminations": []
                },
                {
                    "id": 2, "label": "", "status": {"value": "planned", "label": "Planned"},
                    "type": "mmf-om4", "length": null, "length_unit": null,
                    "a_terminations": [], "b_terminations": []
                }
            ]
        }"#;
        let page: Paginated<NetBoxCable> = serde_json::from_str(cables).unwrap();
        let first = &page.results[0];
        assert_eq!(first.cable_type.as_ref().unwrap().value(), "mmf-om4");
        assert_eq!(first.length_unit.as_ref().unwrap().value(), "m");
        assert_eq!(first.status.as_ref().unwrap().value(), "connected");
        let second = &page.results[1];
        assert_eq!(second.cable_type.as_ref().unwrap().value(), "mmf-om4");
        assert!(second.length_unit.is_none());
        let devices = r#"{"count": 1, "next": null, "results": [
            {"id": 7, "name": null, "role": null, "site": null, "rack": null, "position": null}
        ]}"#;
        let page: Paginated<NetBoxDevice> = serde_json::from_str(devices).unwrap();
        assert_eq!(page.results[0].name, None);
    }

    #[test]
    fn length_rejects_unknown_missing_or_invalid_units_and_values() {
        for (length, unit) in [
            (Some(1.0), None),
            (Some(1.0), Some("parsecs")),
            (Some(0.0), Some("m")),
            (Some(-1.0), Some("m")),
            (Some(f64::NAN), Some("m")),
            (Some(f64::INFINITY), Some("m")),
            (None, Some("m")),
        ] {
            assert!(convert_length(length, unit).is_err(), "{length:?} {unit:?}");
        }
        assert_eq!(convert_length(None, None).unwrap(), None);
        assert_eq!(convert_length(Some(300.0), Some("cm")).unwrap(), Some(3.0));
    }

    fn map() -> NetBoxMap {
        let mut map = NetBoxMap::new();
        // NetBox names are deliberately misleading: the design decides what a
        // device is.
        map.devices = vec![
            MapDevice {
                netbox_id: 5,
                design_path: "dc/spine0".into(),
            },
            MapDevice {
                netbox_id: 6,
                design_path: "dc/leaf0".into(),
            },
        ];
        map.ports = [
            (50, "dc/spine0/p0"),
            (51, "dc/spine0/p1"),
            (60, "dc/leaf0/p0"),
        ]
        .into_iter()
        .map(|(id, path)| MapPort {
            object_type: "dcim.interface".into(),
            netbox_id: id,
            design_path: path.into(),
        })
        .collect();
        map.cable_types = vec![MapCableType {
            cable_type: "mmf-om4".into(),
            connector_type: Some("LcDuplex".into()),
            medium: Some(fabric_model::CableMedium::Fiber),
        }];
        map
    }

    fn good_cable(id: u64) -> serde_json::Value {
        cable(
            id,
            "connected",
            termination("dcim.interface", 50, "p0", 5),
            termination("dcim.interface", 60, "p0", 6),
        )
    }

    fn ingest(snapshot: &NetBoxSnapshot, map: &NetBoxMap) -> Result<NetBoxGatherResult> {
        ingest_mapped(snapshot, map, &design(), "netbox:test", "test", Utc::now())
    }

    #[test]
    fn links_are_keyed_by_design_paths_with_class_and_tier_from_the_design() {
        let gathered = ingest(&snapshot(vec![good_cable(100)]), &map()).unwrap();
        let topology = &gathered.topology;
        assert_eq!(topology.links.len(), 1);
        let link = &topology.links[0];
        assert_eq!(
            (link.src_port.as_str(), link.dst_port.as_str()),
            ("dc/spine0/p0", "dc/leaf0/p0")
        );
        assert_eq!(
            (link.src_device.as_str(), link.dst_device.as_str()),
            ("dc/spine0", "dc/leaf0")
        );
        assert_eq!(link.cable_id.as_deref(), Some("netbox:dcim.cable:100"));
        assert_eq!(link.connector_type.as_deref(), Some("LcDuplex"));
        assert_eq!(link.medium, Some(fabric_model::CableMedium::Fiber));
        assert_eq!(link.length_m, Some(3.0));
        assert!(link.evidence.source.contains("netbox:dcim.cable:100"));
        assert!(link.evidence.source.contains("a=netbox:dcim.interface:50"));
        let paths: Vec<_> = topology.devices.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(paths, ["dc/leaf0", "dc/spine0"]);
        let spine = &topology.devices[1];
        assert_eq!(spine.device_type, ObservedDeviceType::Switch);
        assert_eq!(spine.tier.as_deref(), Some("spine"));
        assert_eq!(spine.ports_seen, ["dc/spine0/p0"]);
        assert!(spine.evidence.source.contains("netbox:dcim.device:5"));
        // Device 7 is in NetBox but not in the map and on no cable.
        assert_eq!(gathered.report.devices_not_in_map, 1);
        assert_eq!(gathered.report.cables_gathered, 1);
    }

    #[test]
    fn unmapped_devices_and_ports_are_rejected_with_every_problem_named() {
        let mut map = map();
        map.devices.retain(|device| device.netbox_id != 6);
        map.ports.retain(|port| port.netbox_id != 50);
        let error = ingest(&snapshot(vec![good_cable(100)]), &map).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("netbox:dcim.cable:100"), "{text}");
        assert!(text.contains("netbox:dcim.device:6"), "{text}");
        assert!(text.contains("dcim.interface 50"), "{text}");
        assert!(text.contains("is not in the map"), "{text}");
    }

    #[test]
    fn a_mapped_port_must_sit_on_the_mapped_device() {
        let mut map = map();
        // NetBox says interface 50 is on device 5 (spine0), but the map sends
        // it to a leaf0 port.
        map.ports[0].design_path = "dc/leaf0/p1".into();
        let error = ingest(&snapshot(vec![good_cable(100)]), &map).unwrap_err();
        assert!(
            error.to_string().contains("belongs to design device"),
            "{error}"
        );
    }

    #[test]
    fn a_map_device_missing_from_netbox_and_a_path_missing_from_the_design_are_rejected() {
        let mut absent = map();
        absent.devices.push(MapDevice {
            netbox_id: 99,
            design_path: "dc/spine0".into(),
        });
        absent.devices.retain(|device| device.netbox_id != 5);
        let error = ingest(&snapshot(vec![]), &absent).unwrap_err();
        assert!(
            error.to_string().contains("netbox:dcim.device:99"),
            "{error}"
        );

        let mut unknown = map();
        unknown.devices[0].design_path = "dc/nothing".into();
        let error = ingest(&snapshot(vec![]), &unknown).unwrap_err();
        assert!(error.to_string().contains("dc/nothing"), "{error}");
    }

    #[test]
    fn planned_cables_are_counted_not_gathered_and_unknown_status_fails() {
        let planned = cable(
            101,
            "planned",
            termination("dcim.interface", 51, "p1", 5),
            termination("dcim.interface", 60, "p0", 6),
        );
        let gathered = ingest(&snapshot(vec![good_cable(100), planned]), &map()).unwrap();
        assert_eq!(gathered.topology.links.len(), 1);
        assert_eq!(gathered.report.planned_cables_skipped, 1);

        let odd = cable(
            102,
            "maybe",
            termination("dcim.interface", 51, "p1", 5),
            termination("dcim.interface", 60, "p0", 6),
        );
        let error = ingest(&snapshot(vec![odd]), &map()).unwrap_err();
        assert!(
            error.to_string().contains("netbox:dcim.cable:102"),
            "{error}"
        );
        assert!(error.to_string().contains("unknown status"), "{error}");
    }

    #[test]
    fn decommissioning_cables_need_an_explicit_policy() {
        let decommissioning = || {
            cable(
                103,
                "decommissioning",
                termination("dcim.interface", 51, "p1", 5),
                termination("dcim.interface", 60, "p0", 6),
            )
        };
        let error = ingest(&snapshot(vec![decommissioning()]), &map()).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("netbox:dcim.cable:103"), "{text}");
        assert!(text.contains("decommissioning_cables"), "{text}");

        let mut include = map();
        include.decommissioning_cables = Some(DecommissioningCables::Include);
        let gathered = ingest(&snapshot(vec![decommissioning()]), &include).unwrap();
        assert_eq!(gathered.topology.links.len(), 1);

        let mut exclude = map();
        exclude.decommissioning_cables = Some(DecommissioningCables::Exclude);
        let gathered = ingest(&snapshot(vec![decommissioning()]), &exclude).unwrap();
        assert_eq!(gathered.topology.links.len(), 0);
        assert_eq!(gathered.report.decommissioning_cables_excluded, 1);
    }

    #[test]
    fn excluded_termination_types_are_opt_in_and_counted() {
        let power = cable(
            104,
            "connected",
            termination("dcim.powerport", 900, "psu0", 5),
            termination("dcim.poweroutlet", 901, "out0", 6),
        );
        let error = ingest(&snapshot(vec![power.clone()]), &map()).unwrap_err();
        assert!(
            error.to_string().contains("unsupported termination type"),
            "{error}"
        );

        let mut excluding = map();
        excluding.excluded_termination_types =
            vec!["dcim.powerport".into(), "dcim.poweroutlet".into()];
        let gathered = ingest(&snapshot(vec![good_cable(100), power]), &excluding).unwrap();
        assert_eq!(gathered.topology.links.len(), 1);
        assert_eq!(gathered.report.excluded_cables, 1);
    }

    /// RT-ARCH-758: a termination whose embedded object disagrees with its own
    /// object ID is rejected, not mapped by whichever of the two IDs matches.
    #[test]
    fn a_termination_contradicting_its_embedded_object_id_is_rejected() {
        let mut contradicted = termination("dcim.interface", 50, "p0", 5);
        contradicted["object"]["id"] = json!(60);
        let bad = cable(
            106,
            "connected",
            contradicted,
            termination("dcim.interface", 60, "p0", 6),
        );
        let error = ingest(&snapshot(vec![bad]), &map()).unwrap_err();
        let text = error.to_string();
        assert!(
            text.contains("netbox:dcim.interface:50 contradicts its embedded object ID 60"),
            "{text}"
        );

        let mut zero = termination("dcim.interface", 0, "p0", 5);
        zero["object"]["id"] = json!(0);
        let bad = cable(
            107,
            "connected",
            zero,
            termination("dcim.interface", 60, "p0", 6),
        );
        let error = ingest(&snapshot(vec![bad]), &map()).unwrap_err();
        assert!(
            error.to_string().contains("contradicts its embedded"),
            "{error}"
        );
    }

    #[test]
    fn a_reused_endpoint_and_an_unmapped_cable_type_are_handled_exactly() {
        let reuse = cable(
            105,
            "connected",
            termination("dcim.interface", 50, "p0", 5),
            termination("dcim.interface", 60, "p0", 6),
        );
        let error = ingest(&snapshot(vec![good_cable(100), reuse]), &map()).unwrap_err();
        assert!(
            error.to_string().contains("reuses termination endpoint"),
            "{error}"
        );

        let mut without_types = map();
        without_types.cable_types.clear();
        let gathered = ingest(&snapshot(vec![good_cable(100)]), &without_types).unwrap();
        assert_eq!(gathered.topology.links[0].connector_type, None);
        assert_eq!(gathered.topology.links[0].medium, None);
    }

    #[test]
    fn a_link_never_takes_its_identity_from_names() {
        // The NetBox device named like the design's spine0 is mapped to leaf0.
        // The map decides; names are never matched.
        let devices = json!({"count": 2, "next": null, "results": [
            {"id": 5, "name": "dc/spine0"}, {"id": 6, "name": "dc/leaf0"}]});
        let cables = json!({"count": 1, "next": null, "results": [cable(
            100, "connected",
            json!({"object_type": "dcim.interface", "object_id": 60, "object":
                {"id": 60, "name": "p0", "device": {"id": 6, "name": "dc/leaf0"}}}),
            json!({"object_type": "dcim.interface", "object_id": 50, "object":
                {"id": 50, "name": "p0", "device": {"id": 5, "name": "dc/spine0"}}}),
        )]});
        let mut swapped = map();
        swapped.devices[0].design_path = "dc/leaf0".into();
        swapped.devices[1].design_path = "dc/spine0".into();
        swapped.ports[0].design_path = "dc/leaf0/p0".into();
        swapped.ports[1].design_path = "dc/leaf0/p1".into();
        swapped.ports[2].design_path = "dc/spine0/p0".into();
        let snapshot =
            NetBoxSnapshot::from_pages(&devices.to_string(), &cables.to_string()).unwrap();
        let gathered = ingest(&snapshot, &swapped).unwrap();
        let link = &gathered.topology.links[0];
        assert_eq!(link.src_device, "dc/spine0");
        assert_eq!(link.dst_device, "dc/leaf0");
    }
}
