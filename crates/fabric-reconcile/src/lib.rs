//! # fabric-reconcile
//!
//! Drift detection and reconciliation for datacenter fabrics.
//!
//! Compares a **desired** topology (`FabricDef`) against an **observed** topology
//! (gathered from CSV cut-sheets, DCIM APIs, or telemetry) and produces a
//! `ReconcilePlan` listing missing, unexpected, conflicting, and stale links.

pub mod codec;
pub mod delta;
pub mod desired_catalog;
pub mod incremental;
pub mod netbox;
pub mod netbox_map;
pub mod netbox_map_proposal;
pub mod receipt;
pub mod term_candidates;
pub mod term_delta;
pub mod term_diff;
pub mod term_plan;
pub mod term_runs;
#[cfg(test)]
mod test_support;

use chrono::{DateTime, Utc};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use fabric_model::FabricDef;

pub use incremental::IncrementalReconcile;

// ─── Evidence model ───────────────────────────────────────────────

/// Provenance for an observed fact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    /// Data source identifier (e.g. "cutsheet:row42", "netbox", "scan:2024-01-15")
    pub source: String,
    /// Kind of evidence
    pub kind: EvidenceKind,
    /// When this fact was last observed
    pub last_seen: DateTime<Utc>,
    /// Confidence score (0.0–1.0)
    pub confidence: f64,
}

impl Evidence {
    pub fn import_now(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            kind: EvidenceKind::Import,
            last_seen: Utc::now(),
            confidence: 1.0,
        }
    }

    pub fn desired_now(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            kind: EvidenceKind::Desired,
            last_seen: Utc::now(),
            confidence: 1.0,
        }
    }

    pub fn synthetic_now(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            kind: EvidenceKind::Synthetic,
            last_seen: Utc::now(),
            confidence: 1.0,
        }
    }

    pub fn inference_now(source: impl Into<String>, confidence: f64) -> Self {
        Self {
            source: source.into(),
            kind: EvidenceKind::Inference,
            last_seen: Utc::now(),
            confidence,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EvidenceKind {
    /// Live data from switch/device telemetry
    Telemetry,
    /// Physical field scan (photo, barcode)
    Scan,
    /// CSV / DCIM import
    Import,
    /// Explicitly requested heuristic inference
    Inference,
    /// Authored desired-state fact
    Desired,
    /// Synthetic fact produced by simulation or test generation
    Synthetic,
    /// Human assertion
    Manual,
}

// ─── Observed topology ────────────────────────────────────────────

/// The observed state of a fabric, gathered from real-world sources.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedTopology {
    pub name: String,
    pub gathered_at: DateTime<Utc>,
    pub devices: Vec<ObservedDevice>,
    pub links: Vec<ObservedLink>,
}

impl ObservedTopology {
    /// An observation with no devices or links, gathered now.
    pub fn empty_now(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: Vec::new(),
        }
    }
}

/// An observed device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedDevice {
    pub path: String,
    pub device_type: ObservedDeviceType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    pub evidence: Evidence,
    pub ports_seen: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ObservedDeviceType {
    Switch,
    Compute,
    PatchPanel,
    Gpu,
    NvSwitch,
    Unknown,
}

/// An observed link between two device ports.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedLink {
    pub src_device: String,
    pub src_port: String,
    pub dst_device: String,
    pub dst_port: String,
    pub cable_id: Option<String>,
    pub connector_type: Option<String>,
    /// Exact observed cable medium, when the source provides it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium: Option<fabric_model::CableMedium>,
    pub length_m: Option<f64>,
    pub evidence: Evidence,
}

impl ObservedLink {
    /// Canonical key for matching: sorted (src, dst) pair.
    fn canonical_key(&self) -> (String, String) {
        let a = self.src_port.clone();
        let b = self.dst_port.clone();
        if a <= b {
            (a, b)
        } else {
            (b, a)
        }
    }
}

// ─── FabricDef → ObservedTopology conversion ─────────────────────

/// Project a `FabricDef` into an `ObservedTopology` using exact identities.
///
/// Used after importing a cut-sheet CSV (which produces a FabricDef) to create
/// an observed snapshot for reconciliation. Every connection endpoint must be
/// owned by an authored device port or component terminal. Port spelling is never parsed.
pub fn fabric_to_observed(
    fabric: &FabricDef,
    evidence: Evidence,
) -> anyhow::Result<ObservedTopology> {
    let mut devices = Vec::new();
    let mut links = Vec::new();
    let mut device_ids = HashSet::new();
    let mut port_owners = HashMap::new();

    for sw in &fabric.switches {
        let device_type = desired_catalog::switch_device_type(fabric, sw);
        add_exact_observed_device(
            &mut devices,
            &mut device_ids,
            &mut port_owners,
            &sw.path,
            device_type,
            Some(&sw.tier),
            sw.ports.iter(),
            &evidence,
        )?;
    }

    for group in &fabric.groups {
        for sw in &group.switches {
            let device_type = desired_catalog::switch_device_type(fabric, sw);
            add_exact_observed_device(
                &mut devices,
                &mut device_ids,
                &mut port_owners,
                &sw.path,
                device_type,
                Some(&sw.tier),
                sw.ports.iter(),
                &evidence,
            )?;
        }
        for comp in &group.computes {
            add_exact_observed_device(
                &mut devices,
                &mut device_ids,
                &mut port_owners,
                &comp.path,
                ObservedDeviceType::Compute,
                Some("compute"),
                comp.ports.iter().chain(&comp.nvlink_ports),
                &evidence,
            )?;
        }
    }

    for comp in &fabric.computes {
        add_exact_observed_device(
            &mut devices,
            &mut device_ids,
            &mut port_owners,
            &comp.path,
            ObservedDeviceType::Compute,
            Some("compute"),
            comp.ports.iter().chain(&comp.nvlink_ports),
            &evidence,
        )?;
    }

    for panel in &fabric.panels {
        if panel.id.is_empty() {
            anyhow::bail!("patch-panel identity must not be empty");
        }
        if !device_ids.insert(panel.id.clone()) {
            anyhow::bail!("duplicate exact device identity '{}'", panel.id);
        }
        devices.push(ObservedDevice {
            path: panel.id.clone(),
            device_type: ObservedDeviceType::PatchPanel,
            tier: None,
            evidence: evidence.clone(),
            ports_seen: Vec::new(),
        });
    }

    if let Some(topology) = &fabric.internal_topology {
        let hierarchy = fabric_model::types::GraphHierarchyIndex::build(&fabric.graph_hierarchy)
            .map_err(anyhow::Error::msg)?;
        let mut observed_devices: HashMap<_, _> = devices
            .iter_mut()
            .map(|device| (device.path.as_str(), &mut device.ports_seen))
            .collect();
        for (path, owner) in topology
            .fabric_terminal_owners(&hierarchy)
            .map_err(anyhow::Error::msg)?
        {
            if let Some(ports_seen) = observed_devices.get_mut(owner) {
                ports_seen.push(path.clone());
            }
            if let Some(previous) = port_owners.insert(Cow::Owned(path.clone()), owner) {
                anyhow::bail!(
                    "exact terminal identity '{path}' is owned by both '{previous}' and '{owner}'"
                );
            }
        }
    }

    let connector_evidence = ConnectorEvidence::of(fabric)?;
    let mut used_endpoints: HashMap<&str, String> = HashMap::new();
    for conn in &fabric.connections {
        let cable_identity = conn.canonical_cable_identity();
        let src_dev = port_owners.get(conn.src_path.as_str()).ok_or_else(|| {
            anyhow::anyhow!(
                "connection '{cable_identity}' source port '{}' has no exact PortDef owner",
                conn.src_path
            )
        })?;
        let dst_dev = port_owners.get(conn.dst_path.as_str()).ok_or_else(|| {
            anyhow::anyhow!(
                "connection '{cable_identity}' destination port '{}' has no exact PortDef owner",
                conn.dst_path
            )
        })?;
        for endpoint in [&conn.src_path, &conn.dst_path] {
            if let Some(previous) = used_endpoints.insert(endpoint.as_str(), cable_identity.clone())
            {
                anyhow::bail!(
                    "exact PortDef endpoint '{}' is reused by connections '{}' and '{}'",
                    endpoint,
                    previous,
                    cable_identity
                );
            }
        }
        let connector_type = connector_evidence.common_type(&cable_identity, conn)?;
        let cable_id =
            conn.cable_name
                .clone()
                .or_else(|| match conn.segment_cable_ids.as_slice() {
                    [only] => Some(only.clone()),
                    _ => None,
                });

        links.push(ObservedLink {
            src_device: (*src_dev).to_string(),
            src_port: conn.src_path.clone(),
            dst_device: (*dst_dev).to_string(),
            dst_port: conn.dst_path.clone(),
            cable_id,
            connector_type,
            medium: Some(conn.medium),
            // An explicitly unknown length (RT-ARCH-794) is not observed.
            length_m: conn.length_nm.map(fabric_model::Length::meters),
            evidence: evidence.clone(),
        });
    }

    Ok(ObservedTopology {
        name: fabric.name.clone(),
        gathered_at: Utc::now(),
        devices,
        links,
    })
}

fn add_exact_observed_device<'a>(
    devices: &mut Vec<ObservedDevice>,
    device_ids: &mut HashSet<String>,
    port_owners: &mut HashMap<Cow<'a, str>, &'a str>,
    device_path: &'a str,
    device_type: ObservedDeviceType,
    tier: Option<&str>,
    ports: impl IntoIterator<Item = &'a fabric_model::PortDef>,
    evidence: &Evidence,
) -> anyhow::Result<()> {
    if device_path.is_empty() {
        anyhow::bail!("device identity must not be empty");
    }
    if !device_ids.insert(device_path.to_string()) {
        anyhow::bail!("duplicate exact device identity '{device_path}'");
    }
    let mut ports_seen = Vec::new();
    for port in ports {
        if port.path.is_empty() {
            anyhow::bail!("device '{device_path}' has an empty PortDef identity");
        }
        if let Some(previous) = port_owners.insert(Cow::Borrowed(port.path.as_str()), device_path) {
            anyhow::bail!(
                "exact PortDef identity '{}' is owned by both '{}' and '{}'",
                port.path,
                previous,
                device_path
            );
        }
        ports_seen.push(port.path.clone());
    }
    devices.push(ObservedDevice {
        path: device_path.to_string(),
        device_type,
        tier: tier.map(str::to_string),
        evidence: evidence.clone(),
        ports_seen,
    });
    Ok(())
}

struct ConnectorEvidence<'a> {
    ports: HashMap<&'a str, Vec<&'a fabric_model::ConnectorDef>>,
    connector_counts: HashMap<&'a str, usize>,
    end_faces: HashMap<&'a str, Vec<&'a fabric_model::conductors::EndFace>>,
    catalog: Option<fabric_model::connector_geometry::CheckedConnectorCatalog>,
}

impl<'a> ConnectorEvidence<'a> {
    fn of(fabric: &'a FabricDef) -> anyhow::Result<Self> {
        let mut end_faces: HashMap<_, Vec<_>> = HashMap::new();
        for face in &fabric.end_faces {
            end_faces
                .entry(face.conductor.as_str())
                .or_default()
                .push(face);
        }
        let catalog = (!end_faces.is_empty())
            .then(|| fabric.checked_connector_catalog())
            .transpose()
            .map_err(anyhow::Error::msg)?;
        let mut ports: HashMap<_, Vec<_>> = HashMap::new();
        let mut connector_counts = HashMap::new();
        for connector in &fabric.connectors {
            if let Some(port) = connector.bind_port.as_deref() {
                anyhow::ensure!(
                    connector.medium.is_some(),
                    "bound connector '{}' on port '{}' has no exact cable medium",
                    connector.id,
                    port
                );
                ports.entry(port).or_default().push(connector);
            }
            let authored = connector.authored_cable_id.as_deref();
            let other_mate = connector
                .mate_key
                .as_deref()
                .filter(|mate| Some(*mate) != authored);
            for cable in [authored, other_mate].into_iter().flatten() {
                if end_faces.contains_key(cable) {
                    *connector_counts.entry(cable).or_insert(0) += 1;
                }
            }
        }
        Ok(Self {
            ports,
            connector_counts,
            end_faces,
            catalog,
        })
    }

    fn endpoint(
        &self,
        cable_identity: &str,
        port: &str,
    ) -> anyhow::Result<Option<&'a fabric_model::ConnectorDef>> {
        let Some(facts) = self.ports.get(port) else {
            return Ok(None);
        };
        if facts.len() != 1 {
            anyhow::bail!(
                "connection '{cable_identity}' endpoint '{port}' has {} bound connector records; exact connector geometry is ambiguous",
                facts.len()
            );
        }
        if facts[0].connector_type.trim().is_empty() {
            anyhow::bail!(
                "connection '{cable_identity}' endpoint '{port}' has an empty connector type"
            );
        }
        Ok(Some(facts[0]))
    }

    fn common_type(
        &self,
        cable_identity: &str,
        conn: &fabric_model::ConnectionDef,
    ) -> anyhow::Result<Option<String>> {
        let src = self.endpoint(cable_identity, &conn.src_path)?;
        let dst = self.endpoint(cable_identity, &conn.dst_path)?;
        if let (Some(left), Some(right)) = (src, dst) {
            let left_type = &left.connector_type;
            let right_type = &right.connector_type;
            if left_type != right_type {
                if self.proves_distinct_mated_ends(conn, left, right) {
                    return Ok(None);
                }
                anyhow::bail!(
                    "connection '{cable_identity}' has conflicting endpoint connector types '{left_type}' and '{right_type}'"
                );
            }
            let left_medium = left.medium.expect("checked bound medium");
            let right_medium = right.medium.expect("checked bound medium");
            if left_medium != right_medium || left_medium != conn.medium {
                anyhow::bail!(
                    "connection '{cable_identity}' has contradictory connector/cable medium evidence: source {:?}, destination {:?}, connection {:?}",
                    left_medium,
                    right_medium,
                    conn.medium
                );
            }
            return Ok(Some(left_type.clone()));
        }
        Ok(None)
    }

    /// A direct cable can terminate on two different faces. Match each connector
    /// to its own declared face before omitting the common-type observation.
    fn proves_distinct_mated_ends(
        &self,
        conn: &fabric_model::ConnectionDef,
        left: &fabric_model::ConnectorDef,
        right: &fabric_model::ConnectorDef,
    ) -> bool {
        let (Some(cable), Some(catalog)) = (conn.cable_name.as_deref(), self.catalog.as_ref())
        else {
            return false;
        };
        if !matches!(conn.segment_cable_ids.as_slice(), [only] if only == cable)
            || self.connector_counts.get(cable) != Some(&2)
            || left.id == right.id
        {
            return false;
        }
        let Some([a, b]) = self.end_faces.get(cable).map(Vec::as_slice) else {
            return false;
        };
        if a.end == b.end {
            return false;
        }
        let mated = |connector: &fabric_model::ConnectorDef,
                     port: &str,
                     end: &fabric_model::conductors::EndFace| {
            let Some(face) = end.face.as_deref() else {
                return false;
            };
            end.at == port
                && end.own == connector.connector_type
                && connector.medium == Some(conn.medium)
                && connector.authored_cable_id.as_deref() == Some(cable)
                && connector.mate_key.as_deref() == Some(cable)
                && catalog.is_electrical(&end.own)
                    == (conn.medium == fabric_model::CableMedium::Copper)
                && catalog.is_electrical(face) == (conn.medium == fabric_model::CableMedium::Copper)
                && catalog
                    .profiles()
                    .get(&end.own)
                    .is_some_and(|profile| u16::from(profile.position_count) == conn.positions)
                && catalog.mating(&end.own, face)
                    == fabric_model::authored_connectors::Mating::Mates
        };
        (mated(left, &conn.src_path, a) && mated(right, &conn.dst_path, b))
            || (mated(left, &conn.src_path, b) && mated(right, &conn.dst_path, a))
    }
}

// ─── ObservedTopology → FabricDef conversion ─────────────────────

/// Convert an `ObservedTopology` back into a `FabricDef`.
///
/// This enables failure simulation on real observed state by producing a
/// `FabricDef` that can be passed to the engine-owned GraphIR lowerer.
/// Unlike the explicitly inferential cut-sheet import workflow, this
/// simulation conversion is fail-closed: every device and physical cable fact
/// needed by `FabricDef` must be present in the observation.
pub fn observed_to_fabric_def(observed: &ObservedTopology) -> anyhow::Result<FabricDef> {
    use fabric_model::{
        ComputeDef, ConnectionDef, ConnectorDef, PortDef, PortDirection, SwitchDef,
    };

    let mut fabric = FabricDef::new(&observed.name);

    // Track which devices have been added
    let mut device_added: FxHashMap<String, ObservedDeviceType> = FxHashMap::default();
    let mut port_owners: FxHashMap<String, String> = FxHashMap::default();

    // 1. Process explicit devices
    for device in &observed.devices {
        if device.path.is_empty() {
            anyhow::bail!("observed device identity must not be empty");
        }
        if device_added
            .insert(device.path.clone(), device.device_type)
            .is_some()
        {
            anyhow::bail!(
                "observed topology contains duplicate device record '{}'",
                device.path
            );
        }

        let mut declared_ports = HashSet::new();
        let mut ports = Vec::with_capacity(device.ports_seen.len());
        for (index, port_identity) in device.ports_seen.iter().enumerate() {
            if port_identity.is_empty() {
                anyhow::bail!(
                    "observed device '{}' has an empty port identity",
                    device.path
                );
            }
            if !declared_ports.insert(port_identity) {
                anyhow::bail!(
                    "observed device '{}' declares duplicate exact port identity '{}'",
                    device.path,
                    port_identity
                );
            }
            if let Some(previous) = port_owners.insert(port_identity.clone(), device.path.clone()) {
                anyhow::bail!(
                    "observed exact port identity '{}' is owned by both '{}' and '{}'",
                    port_identity,
                    previous,
                    device.path
                );
            }
            ports.push(PortDef {
                index: index as u32,
                path: port_identity.clone(),
                direction: match device.device_type {
                    ObservedDeviceType::Compute => PortDirection::Up,
                    _ => PortDirection::Fabric,
                },
            });
        }

        match device.device_type {
            ObservedDeviceType::Switch => {
                let tier = observed_switch_tier(device)?;
                fabric.add_switch(SwitchDef {
                    name: device.path.clone(),
                    path: device.path.clone(),
                    tier: tier.to_string(),
                    num_ports: ports.len() as u32,
                    ports,
                    ..Default::default()
                });
            }
            ObservedDeviceType::Compute => {
                fabric.add_compute(ComputeDef {
                    name: device.path.clone(),
                    path: device.path.clone(),
                    num_nics: ports.len() as u32,
                    ports,
                    ..Default::default()
                });
            }
            ObservedDeviceType::PatchPanel => {
                anyhow::bail!(
                    "observed patch panel '{}' cannot be converted for simulation without explicit connector geometry and internal wiring",
                    device.path
                );
            }
            ObservedDeviceType::Gpu => {
                fabric.add_switch(SwitchDef {
                    name: device.path.clone(),
                    path: device.path.clone(),
                    tier: "gpu".to_string(),
                    num_ports: ports.len() as u32,
                    ports,
                    ..Default::default()
                });
            }
            ObservedDeviceType::NvSwitch => {
                fabric.add_switch(SwitchDef {
                    name: device.path.clone(),
                    path: device.path.clone(),
                    tier: "nvswitch".to_string(),
                    num_ports: ports.len() as u32,
                    ports,
                    ..Default::default()
                });
            }
            ObservedDeviceType::Unknown => {
                anyhow::bail!(
                    "observed device '{}' has unknown device_type; simulation requires an explicit device classification",
                    device.path
                );
            }
        }
    }

    // 2. Discover ports from links and create missing devices
    let mut discovered_ports: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut used_endpoints: FxHashMap<String, String> = FxHashMap::default();
    for link in &observed.links {
        let link_identity = link.cable_id.as_deref().unwrap_or("<unidentified-link>");
        for (device_identity, port_identity) in [
            (&link.src_device, &link.src_port),
            (&link.dst_device, &link.dst_port),
        ] {
            if device_identity.is_empty() || port_identity.is_empty() {
                anyhow::bail!(
                    "observed link '{link_identity}' has an empty device or port identity"
                );
            }
            if let Some(owner) = port_owners.get(port_identity) {
                if owner != device_identity {
                    anyhow::bail!(
                        "observed exact port identity '{}' is owned by both '{}' and '{}'",
                        port_identity,
                        owner,
                        device_identity
                    );
                }
            } else {
                port_owners.insert(port_identity.clone(), device_identity.clone());
            }
            if let Some(previous) =
                used_endpoints.insert(port_identity.clone(), link_identity.to_string())
            {
                anyhow::bail!(
                    "observed exact port endpoint '{}' is reused by links '{}' and '{}'",
                    port_identity,
                    previous,
                    link_identity
                );
            }
        }
        discovered_ports
            .entry(link.src_device.clone())
            .or_default()
            .push(link.src_port.clone());
        discovered_ports
            .entry(link.dst_device.clone())
            .or_default()
            .push(link.dst_port.clone());
    }

    for device_path in discovered_ports.keys() {
        if !device_added.contains_key(device_path) {
            anyhow::bail!(
                "observed link references missing device record '{}'; simulation does not infer device type or tier from endpoint names",
                device_path
            );
        }
    }

    // Add discovered ports to existing devices
    for (device_path, port_names) in &discovered_ports {
        if let Some(sw) = fabric.switches.iter_mut().find(|s| s.path == *device_path) {
            for port_name in port_names {
                let full_path = port_name.clone();
                if !sw.ports.iter().any(|p| p.path == full_path) {
                    sw.ports.push(PortDef {
                        index: sw.ports.len() as u32,
                        path: full_path,
                        direction: PortDirection::Fabric,
                    });
                    sw.num_ports = sw.ports.len() as u32;
                }
            }
        } else if let Some(comp) = fabric.computes.iter_mut().find(|c| c.path == *device_path) {
            for port_name in port_names {
                let full_path = port_name.clone();
                if !comp.ports.iter().any(|p| p.path == full_path) {
                    comp.ports.push(PortDef {
                        index: comp.ports.len() as u32,
                        path: full_path,
                        direction: PortDirection::Up,
                    });
                    comp.num_nics = comp.ports.len() as u32;
                }
            }
        }
    }

    // 3. Convert links → connections
    for link in &observed.links {
        let src_path = link.src_port.clone();
        let dst_path = link.dst_port.clone();
        let connector_type = link.connector_type.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "observed link '{}:{}' -> '{}:{}' is missing connector_type required to derive exact strand geometry",
                link.src_device,
                link.src_port,
                link.dst_device,
                link.dst_port
            )
        })?;
        let (strands, medium) = observed_connector_facts(connector_type).ok_or_else(|| {
            anyhow::anyhow!(
                "observed link '{}:{}' -> '{}:{}' has unsupported connector_type '{}'; simulation requires an exact supported connector geometry",
                link.src_device,
                link.src_port,
                link.dst_device,
                link.dst_port,
                connector_type
            )
        })?;
        if let Some(observed_medium) = link.medium {
            if observed_medium != medium {
                anyhow::bail!(
                    "observed link '{}:{}' -> '{}:{}' connector type '{}' implies {:?}, but exact medium is {:?}",
                    link.src_device,
                    link.src_port,
                    link.dst_device,
                    link.dst_port,
                    connector_type,
                    medium,
                    observed_medium
                );
            }
        }
        let length_m = link.length_m.ok_or_else(|| {
            anyhow::anyhow!(
                "observed link '{}:{}' -> '{}:{}' is missing length_m required for simulation",
                link.src_device,
                link.src_port,
                link.dst_device,
                link.dst_port
            )
        })?;
        let length_nm = observed_length(length_m)?;

        let connection = ConnectionDef {
            src_path: src_path.clone(),
            dst_path: dst_path.clone(),
            positions: strands,
            length_nm: Some(length_nm),
            length_unknown: None,
            cable_name: link.cable_id.clone(),
            bundle_name: None,
            medium,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        };
        let mate_key = Some(connection.canonical_cable_identity());
        for (id, bind_port) in [
            (
                fabric_model::connector_id::direct(&src_path, &dst_path),
                src_path.clone(),
            ),
            (
                fabric_model::connector_id::direct(&dst_path, &src_path),
                dst_path.clone(),
            ),
        ] {
            fabric.add_connector(ConnectorDef {
                authored_cable_id: None,
                id,
                connector_type: connector_type.to_string(),
                bind_port: Some(bind_port),
                parent: None,
                parent_index: None,
                position: None,
                mate_key: mate_key.clone(),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: Some(length_m),
                part: None,
                medium: Some(medium),
            });
        }
        fabric.add_connection(connection);
    }

    fabric.rebuild_components();
    Ok(fabric)
}

fn observed_switch_tier(device: &ObservedDevice) -> anyhow::Result<&str> {
    let tier = device
        .tier
        .as_deref()
        .filter(|tier| !tier.trim().is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "observed switch '{}' is missing explicit tier required for simulation",
                device.path
            )
        })?;
    match tier {
        "leaf" | "spine" | "core" => Ok(tier),
        unsupported => anyhow::bail!(
            "observed switch '{}' has unsupported explicit tier '{}'; simulation supports leaf, spine, or core switches",
            device.path,
            unsupported
        ),
    }
}

/// Parse only connector spellings with an exact, enumerated physical meaning.
fn observed_connector_facts(connector_type: &str) -> Option<(u16, fabric_model::CableMedium)> {
    use fabric_model::CableMedium;

    let facts = match connector_type {
        // Legacy copper labels give geometry only, never a protocol role:
        // NVLink comes from declared terminals of the desired design.
        "CopperNvlink" | "CopperDac" => (1, CableMedium::Copper),
        "RJ45" => (8, CableMedium::Copper),
        "Simplex" | "Fc" | "Sc" => (1, CableMedium::Fiber),
        "LcDuplex" | "Cs" | "Mdc" | "Sn" => (2, CableMedium::Fiber),
        "Mpo8" | "Mtp8" => (8, CableMedium::Fiber),
        "Mpo12" | "Mtp12" => (12, CableMedium::Fiber),
        "Mpo16" | "Mtp16" | "Mmc16" => (16, CableMedium::Fiber),
        "Mpo24" | "Mtp24" => (24, CableMedium::Fiber),
        "Mpo32" | "Mtp32" => (32, CableMedium::Fiber),
        _ => return None,
    };
    Some(facts)
}

fn observed_length(length_m: f64) -> anyhow::Result<fabric_model::Length> {
    fabric_model::numeric::positive_exact_length(length_m).ok_or_else(|| {
        anyhow::anyhow!(
            "observed link length_m {length_m} must be finite, positive, and exactly representable in whole nanometers"
        )
    })
}

// ─── Lens system ──────────────────────────────────────────────────

/// Controls how reconciliation handles mixed/missing state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lens {
    /// Default: only trust observed data. Unobserved desired links are "not yet built".
    ObservedOnly,
    /// Merge desired + observed with warnings on conflicts.
    Mixed,
    /// Trust design only. Unobserved desired links are "missing" (brownfield).
    DesiredOnly,
}

impl Default for Lens {
    fn default() -> Self {
        Self::ObservedOnly
    }
}

impl Lens {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().replace('-', "_").as_str() {
            "observed_only" | "observed" => Some(Self::ObservedOnly),
            "mixed" => Some(Self::Mixed),
            "desired_only" | "desired" => Some(Self::DesiredOnly),
            _ => None,
        }
    }
}

// ─── Reconciliation plan ─────────────────────────────────────────

/// Options for reconciliation.
#[derive(Debug, Clone)]
pub struct ReconcileOptions {
    pub lens: Lens,
    /// Links with evidence older than this many days are flagged as stale.
    pub stale_days: u64,
}

impl Default for ReconcileOptions {
    fn default() -> Self {
        Self {
            lens: Lens::default(),
            stale_days: 90,
        }
    }
}

/// Link set considered by reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReconcileLinkScope {
    /// Operational/external drift only. A desired connection or observed link
    /// is skipped when both of its endpoints are declared NVLink terminals of
    /// the desired design (compute `nvlink_ports` and the ports of NVSwitch or
    /// GPU auxiliary switches). Cable medium and connector labels never decide
    /// this: copper network links are reconciled like fiber ones.
    ExternalOnly,
    /// Include every link, including links between declared NVLink terminals.
    All,
}

impl Default for ReconcileLinkScope {
    fn default() -> Self {
        Self::ExternalOnly
    }
}

/// The result of reconciling desired vs observed state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReconcilePlan {
    pub generated_at: DateTime<Utc>,
    pub lens: Lens,
    pub diffs: Vec<Diff>,
    pub summary: DiffSummary,
}

/// The kind of a [`RelatedDiff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelatedDiffKind {
    Missing,
    Unexpected,
}

/// Another diff of the plan that shares a port with this one: a Missing link
/// names each Unexpected link at one of its ports and the reverse, so the two
/// halves of a swap name each other (XIAO w3, `computwin.reconcile.v1`).
/// `src` and `dst` are that diff's endpoints as it prints them, and `port`
/// is the shared port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelatedDiff {
    pub kind: RelatedDiffKind,
    pub src: String,
    pub dst: String,
    pub port: String,
}

/// A single difference between desired and observed state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Diff {
    /// Link exists in design but not observed.
    Missing {
        description: String,
        desired_src: String,
        desired_dst: String,
        /// Unexpected links at one of this link's ports (the other half of
        /// a recabling or swap). Absent from JSON when empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        related: Vec<RelatedDiff>,
        /// For a term model: the run of placements of one cable row this entry stands for (its
        /// endpoints are those of the first placement); absent for one placement.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run: Option<delta::LinkRun>,
    },
    /// Link observed but not in design.
    Unexpected {
        description: String,
        observed_src: String,
        observed_dst: String,
        cable_id: Option<String>,
        evidence: Evidence,
        /// Missing links at one of this link's ports. Absent from JSON when
        /// empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        related: Vec<RelatedDiff>,
        /// The run of placements this entry stands for, as for `Missing`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run: Option<delta::LinkRun>,
    },
    /// Link exists in both but with conflicting attributes.
    Conflict {
        description: String,
        desired_src: String,
        desired_dst: String,
        field: String,
        desired_value: String,
        observed_value: String,
        evidence: Evidence,
        /// The run of placements this entry stands for, as for `Missing`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run: Option<delta::LinkRun>,
    },
    /// Link was observed but evidence is too old.
    Stale {
        description: String,
        observed_src: String,
        observed_dst: String,
        days_since_seen: u64,
        evidence: Evidence,
    },
}

impl Diff {
    /// The run of placements this diff represents, when compressed from a term model.
    pub fn run(&self) -> Option<&delta::LinkRun> {
        match self {
            Diff::Missing { run, .. }
            | Diff::Unexpected { run, .. }
            | Diff::Conflict { run, .. } => run.as_ref(),
            Diff::Stale { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSummary {
    pub missing: usize,
    pub unexpected: usize,
    pub conflicts: usize,
    pub stale: usize,
    pub matched: usize,
    pub total_desired: usize,
    pub total_observed: usize,
}

// ─── Reconcile algorithm ─────────────────────────────────────────

/// Reconcile desired state against observed state.
///
/// By default this produces an external drift plan and excludes links whose
/// two endpoints are declared NVLink terminals of `desired`
/// ([`ReconcileLinkScope::ExternalOnly`]). Use [`reconcile_with_link_scope`] with
/// [`ReconcileLinkScope::All`] when an all-link plan is needed.
pub fn reconcile(
    desired: &FabricDef,
    observed: &ObservedTopology,
    options: &ReconcileOptions,
) -> ReconcilePlan {
    reconcile_with_link_scope(desired, observed, options, ReconcileLinkScope::default())
}

/// Reconcile desired state against observed state with an explicit link scope.
pub fn reconcile_with_link_scope(
    desired: &FabricDef,
    observed: &ObservedTopology,
    options: &ReconcileOptions,
    link_scope: ReconcileLinkScope,
) -> ReconcilePlan {
    reconcile_at(desired, observed, options, link_scope, Utc::now())
}

/// Reconcile with an explicit evaluation instant.
///
/// Staleness is the only time-dependent rule. Binding `as_of` makes a plan a
/// deterministic function of its inputs and policy, so a receipt can recompute
/// and compare it instead of trusting stored diffs.
pub fn reconcile_at(
    desired: &FabricDef,
    observed: &ObservedTopology,
    options: &ReconcileOptions,
    link_scope: ReconcileLinkScope,
    as_of: DateTime<Utc>,
) -> ReconcilePlan {
    let now = as_of;
    let stale_threshold = stale_threshold(options);

    let nvlink_terminals = match link_scope {
        ReconcileLinkScope::ExternalOnly => nvlink_terminals_among_links(desired, observed),
        ReconcileLinkScope::All => FxHashSet::default(),
    };
    let is_nvlink_link =
        |a: &str, b: &str| nvlink_terminals.contains(a) && nvlink_terminals.contains(b);

    // Desired link index: canonical key → entries in connection order.
    let mut desired_map: FxHashMap<LinkKey, Vec<DesiredEntry>> = FxHashMap::default();
    for conn in &desired.connections {
        if is_nvlink_link(&conn.src_path, &conn.dst_path) {
            continue;
        }
        desired_map
            .entry(canonical_link_key(&conn.src_path, &conn.dst_path))
            .or_default()
            .push(DesiredEntry::of(conn));
    }

    // Observed link index: canonical key → links in observation order.
    let mut observed_map: FxHashMap<LinkKey, Vec<&ObservedLink>> = FxHashMap::default();
    for link in &observed.links {
        if is_nvlink_link(&link.src_port, &link.dst_port) {
            continue;
        }
        observed_map
            .entry(link.canonical_key())
            .or_default()
            .push(link);
    }

    // Collect all keys
    let mut all_keys: Vec<&LinkKey> = desired_map.keys().collect();
    all_keys.extend(
        observed_map
            .keys()
            .filter(|key| !desired_map.contains_key(*key)),
    );
    all_keys.sort();

    let mut diffs = Vec::new();
    let mut matched = 0usize;
    for key in all_keys {
        let outcome = evaluate_key(
            desired_map.get(key).map_or(&[][..], Vec::as_slice),
            observed_map.get(key).map_or(&[][..], Vec::as_slice),
            options.lens,
            now,
            stale_threshold,
        );
        matched += outcome.matched;
        diffs.extend(outcome.diffs);
    }
    relate_shared_port_diffs(&mut diffs);
    let owners: FxHashMap<LinkKey, String> = desired_map
        .iter()
        .filter_map(|(key, entries)| Some((key.clone(), entries.first()?.owner.clone()?)))
        .collect();
    order_diffs(&mut diffs, &|a, b| {
        owners.get(&canonical_link_key(a, b)).cloned()
    });

    let summary = DiffSummary {
        missing: diffs
            .iter()
            .filter(|d| matches!(d, Diff::Missing { .. }))
            .count(),
        unexpected: diffs
            .iter()
            .filter(|d| matches!(d, Diff::Unexpected { .. }))
            .count(),
        conflicts: diffs
            .iter()
            .filter(|d| matches!(d, Diff::Conflict { .. }))
            .count(),
        stale: diffs
            .iter()
            .filter(|d| matches!(d, Diff::Stale { .. }))
            .count(),
        matched,
        total_desired: desired_map.values().map(Vec::len).sum(),
        total_observed: observed_map.values().map(Vec::len).sum(),
    };

    ReconcilePlan {
        generated_at: now,
        lens: options.lens,
        diffs,
        summary,
    }
}

/// Canonical key of a link: its two exact port identities, sorted.
pub type LinkKey = (String, String);

/// A cable path with its generate indices taken out (`racks[3]/c[0]` is `racks/c`): the same for
/// every placement of one cable row.
pub(crate) fn cable_pattern(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut chars = path.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '[' {
            let rest = &path[at + 1..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 && rest.as_bytes().get(digits) == Some(&b']') {
                for _ in 0..=digits + 1 - 1 {
                    chars.next();
                }
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// The cable that owns a link whose route runs `cables`: the one whose path, with its generate
/// indices taken out, is first in natural path order, and among placements of that row the first
/// path. The owner row is the same for every route of one class, wherever it is placed.
pub fn owner_cable(cables: &[String]) -> Option<&String> {
    use fabric_model::path_order::compare_paths;
    cables.iter().min_by(|a, b| {
        compare_paths(&cable_pattern(a), &cable_pattern(b)).then_with(|| compare_paths(a, b))
    })
}

/// The order the diffs of a plan are listed in (RT-ARCH-1036): the natural path order
/// (`fabric_model::path_order::compare_paths`, parent-major, the one order of the program) of each
/// diff's subject. The subject of a desired link is the cable that owns it (per [`owner_cable`], not the first of its
/// route's cables, by string), the canonical first end of a link with no cable and of an
/// observed link; ties break on the kind (missing, unexpected, conflict, stale) and then the
/// second end. A run of a term plan is listed at its first member; its other members come out in
/// this order when it is unfolded ([`term_plan::unfold_plan`]).
pub fn compare_subjects(a: &str, b: &str) -> std::cmp::Ordering {
    fabric_model::path_order::compare_paths(a, b)
}

/// The key a diff is ordered by: subject, kind rank, second end.
pub fn diff_order_key(
    diff: &Diff,
    owner: &dyn Fn(&str, &str) -> Option<String>,
) -> (String, u8, String) {
    let ends = |a: &str, b: &str| {
        let (a, b) = canonical_link_key(a, b);
        (a, b)
    };
    match diff {
        Diff::Missing {
            desired_src,
            desired_dst,
            ..
        } => {
            let (first, second) = ends(desired_src, desired_dst);
            (owner(desired_src, desired_dst).unwrap_or(first), 0, second)
        }
        Diff::Unexpected {
            observed_src,
            observed_dst,
            ..
        } => {
            let (first, second) = ends(observed_src, observed_dst);
            (first, 1, second)
        }
        Diff::Conflict {
            desired_src,
            desired_dst,
            ..
        } => {
            let (first, second) = ends(desired_src, desired_dst);
            (owner(desired_src, desired_dst).unwrap_or(first), 2, second)
        }
        Diff::Stale {
            observed_src,
            observed_dst,
            ..
        } => {
            let (first, second) = ends(observed_src, observed_dst);
            (first, 3, second)
        }
    }
}

/// Compare two diff keys: subject in natural path order, then kind, then second end.
pub fn compare_keys(a: &(String, u8, String), b: &(String, u8, String)) -> std::cmp::Ordering {
    compare_subjects(&a.0, &b.0)
        .then_with(|| a.1.cmp(&b.1))
        .then_with(|| a.2.cmp(&b.2))
}

/// Put `diffs` in the order of [`compare_subjects`].
pub fn order_diffs(diffs: &mut Vec<Diff>, owner: &dyn Fn(&str, &str) -> Option<String>) {
    let mut keyed: Vec<((String, u8, String), Diff)> = std::mem::take(diffs)
        .into_iter()
        .map(|diff| (diff_order_key(&diff, owner), diff))
        .collect();
    keyed.sort_by(|a, b| compare_keys(&a.0, &b.0));
    diffs.extend(keyed.into_iter().map(|(_, diff)| diff));
}

/// Mark the related halves of a recabling: each missing link names every
/// unexpected link that uses one of its ports, and each unexpected link names
/// every missing link that does. Two swapped cables then read as two moves,
/// not four unrelated diffs. Only descriptions change.
pub(crate) fn relate_shared_port_diffs(diffs: &mut [Diff]) {
    let notes = related_port_notes(&diffs.iter().collect::<Vec<_>>());
    for (index, related) in notes {
        append_related_note(&mut diffs[index], related);
    }
}

/// Record the diffs from [`related_port_notes`] on a missing or unexpected
/// diff: in its typed `related` field and as a " (related: ...)" note in its
/// description.
pub(crate) fn append_related_note(diff: &mut Diff, related: Vec<RelatedDiff>) {
    if let Diff::Missing {
        description,
        related: field,
        ..
    }
    | Diff::Unexpected {
        description,
        related: field,
        ..
    } = diff
    {
        let note = related
            .iter()
            .map(|other| {
                let kind = match other.kind {
                    RelatedDiffKind::Missing => "missing",
                    RelatedDiffKind::Unexpected => "unexpected",
                };
                format!("{kind} {} → {} at {}", other.src, other.dst, other.port)
            })
            .collect::<Vec<_>>()
            .join("; ");
        description.push_str(&format!(" (related: {note})"));
        *field = related;
    }
}

/// The related diffs of each missing or unexpected diff in `diffs` that
/// shares a port with a diff of the other kind, by index, in index order.
pub(crate) fn related_port_notes(diffs: &[&Diff]) -> Vec<(usize, Vec<RelatedDiff>)> {
    fn ports(diff: &Diff) -> Option<(bool, &str, &str)> {
        match diff {
            Diff::Missing {
                desired_src,
                desired_dst,
                ..
            } => Some((true, desired_src, desired_dst)),
            Diff::Unexpected {
                observed_src,
                observed_dst,
                ..
            } => Some((false, observed_src, observed_dst)),
            _ => None,
        }
    }
    // Port → (is_missing, diff index) of every missing or unexpected link at it.
    let mut at_port: FxHashMap<&str, Vec<(bool, usize)>> = FxHashMap::default();
    for (index, diff) in diffs.iter().enumerate() {
        if let Some((missing, src, dst)) = ports(diff) {
            at_port.entry(src).or_default().push((missing, index));
            if dst != src {
                at_port.entry(dst).or_default().push((missing, index));
            }
        }
    }
    let mut notes: Vec<(usize, Vec<RelatedDiff>)> = Vec::new();
    for (index, diff) in diffs.iter().enumerate() {
        let Some((missing, src, dst)) = ports(diff) else {
            continue;
        };
        let mut related = Vec::new();
        let mut seen = FxHashSet::default();
        for port in [src, dst] {
            for &(other_missing, other) in at_port.get(port).into_iter().flatten() {
                if other_missing == missing || !seen.insert(other) {
                    continue;
                }
                let (_, other_src, other_dst) = ports(diffs[other]).expect("indexed diff");
                related.push(RelatedDiff {
                    kind: if other_missing {
                        RelatedDiffKind::Missing
                    } else {
                        RelatedDiffKind::Unexpected
                    },
                    src: other_src.to_owned(),
                    dst: other_dst.to_owned(),
                    port: port.to_owned(),
                });
            }
        }
        if !related.is_empty() {
            notes.push((index, related));
        }
    }
    notes
}

/// Canonical key of the link between ports `a` and `b`.
pub fn canonical_link_key(a: &str, b: &str) -> LinkKey {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

/// Staleness horizon of `options`. A horizon beyond chrono's duration range
/// exceeds every representable evidence age, so it stays unbounded instead
/// of wrapping negative or panicking.
fn stale_threshold(options: &ReconcileOptions) -> Option<chrono::Duration> {
    i64::try_from(options.stale_days)
        .ok()
        .and_then(chrono::Duration::try_days)
}

/// Result of reconciling one canonical key.
#[derive(Debug, Clone, PartialEq)]
struct KeyOutcome {
    diffs: Vec<Diff>,
    matched: usize,
    desired: usize,
    observed: usize,
    /// Earliest instant at which re-evaluating this key at a later `as_of`
    /// can change its outcome without any edit: a matched link turning
    /// stale, or a stale link's day count advancing. Re-evaluate when
    /// `as_of >= due_at`.
    due_at: Option<DateTime<Utc>>,
}

/// Reconcile one canonical key: its desired entries in connection order
/// against its observed links in observation order. Every reconciliation
/// path evaluates keys through this function.
fn evaluate_key(
    desired: &[DesiredEntry],
    observed: &[&ObservedLink],
    lens: Lens,
    now: DateTime<Utc>,
    stale_threshold: Option<chrono::Duration>,
) -> KeyOutcome {
    let mut diffs = Vec::new();
    let mut matched = 0usize;
    let mut due_at: Option<DateTime<Utc>> = None;
    let mut due = |at: Option<DateTime<Utc>>| {
        if let Some(at) = at {
            due_at = Some(due_at.map_or(at, |current| current.min(at)));
        }
    };
    let match_count = desired.len().min(observed.len());

    // Check for attribute conflicts on matched pairs
    for (d, obs_link) in desired.iter().zip(observed) {
        // Check length mismatch (if both have length info). A desired length
        // that is explicitly unknown (RT-ARCH-794) cannot conflict.
        if let (Some(obs_len), Some(desired_length)) = (obs_link.length_m, d.length) {
            let observed = observed_length(obs_len);
            if observed.as_ref().ok().copied() != Some(desired_length) {
                let observed_text = observed
                    .as_ref()
                    .map(|length| length.to_string())
                    .unwrap_or_else(|_| format!("{obs_len} m (invalid)"));
                let observed_value = observed
                    .map(|length| length.in_unit(fabric_model::LengthUnit::Meters))
                    .unwrap_or_else(|_| format!("{obs_len} (invalid)"));
                diffs.push(Diff::Conflict {
                    description: format!(
                        "Link {} → {}: exact length mismatch (desired {} vs observed {observed_text})",
                        d.src_path, d.dst_path, desired_length
                    ),
                    desired_src: d.src_path.clone(),
                    desired_dst: d.dst_path.clone(),
                    field: "length_m".into(),
                    desired_value: desired_length.in_unit(fabric_model::LengthUnit::Meters),
                    observed_value,
                    evidence: obs_link.evidence.clone(),
                    run: None,
                });
                continue;
            }
        }

        // Check staleness
        let age = now - obs_link.evidence.last_seen;
        if stale_threshold.is_some_and(|threshold| age > threshold) {
            let days = age.num_days() as u64;
            // The reported day count advances one day later.
            due(i64::try_from(days.saturating_add(1))
                .ok()
                .and_then(chrono::Duration::try_days)
                .and_then(|span| obs_link.evidence.last_seen.checked_add_signed(span)));
            diffs.push(Diff::Stale {
                description: format!(
                    "Link {} → {}: last seen {} days ago",
                    obs_link.src_port, obs_link.dst_port, days
                ),
                observed_src: obs_link.src_port.clone(),
                observed_dst: obs_link.dst_port.clone(),
                days_since_seen: days,
                evidence: obs_link.evidence.clone(),
            });
        } else {
            // Stale once its age exceeds the threshold.
            due(stale_threshold.and_then(|threshold| {
                obs_link
                    .evidence
                    .last_seen
                    .checked_add_signed(threshold)
                    .and_then(|at| at.checked_add_signed(chrono::Duration::nanoseconds(1)))
            }));
            matched += 1;
        }
    }

    // Extra desired links (missing)
    if lens != Lens::ObservedOnly {
        for d in desired.iter().skip(match_count) {
            diffs.push(Diff::Missing {
                related: Vec::new(),
                description: format!(
                    "Link {} → {} exists in design but not observed",
                    d.src_path, d.dst_path
                ),
                desired_src: d.src_path.clone(),
                desired_dst: d.dst_path.clone(),
                run: None,
            });
        }
    }

    // Extra observed links (unexpected)
    for obs_link in observed.iter().skip(match_count) {
        diffs.push(Diff::Unexpected {
            related: Vec::new(),
            description: format!(
                "Link {} → {} observed but not in design",
                obs_link.src_port, obs_link.dst_port
            ),
            observed_src: obs_link.src_port.clone(),
            observed_dst: obs_link.dst_port.clone(),
            cable_id: obs_link.cable_id.clone(),
            evidence: obs_link.evidence.clone(),
            run: None,
        });
    }

    KeyOutcome {
        diffs,
        matched,
        desired: desired.len(),
        observed: observed.len(),
        due_at,
    }
}

/// Declared NVLink terminals of `desired` that occur as an endpoint of some
/// desired connection or observed link. Membership answers exactly as the full
/// terminal set would for these links, but the set stays proportional to the
/// links instead of to every NVLink port of a large design.
fn nvlink_terminals_among_links<'a>(
    desired: &'a FabricDef,
    observed: &ObservedTopology,
) -> FxHashSet<&'a str> {
    let endpoints: FxHashSet<&str> = desired
        .connections
        .iter()
        .flat_map(|conn| [conn.src_path.as_str(), conn.dst_path.as_str()])
        .chain(
            observed
                .links
                .iter()
                .flat_map(|link| [link.src_port.as_str(), link.dst_port.as_str()]),
        )
        .collect();
    desired
        .nvlink_port_path_iter()
        .filter(|port| endpoints.contains(port))
        .collect()
}

#[derive(Debug, Clone)]
struct DesiredEntry {
    src_path: String,
    dst_path: String,
    length: Option<fabric_model::Length>,
    /// The cable that owns the link ([`owner_cable`]).
    owner: Option<String>,
}

impl DesiredEntry {
    fn of(conn: &fabric_model::ConnectionDef) -> Self {
        Self {
            src_path: conn.src_path.clone(),
            dst_path: conn.dst_path.clone(),
            length: conn.length_nm,
            owner: owner_cable(&conn.segment_cable_ids).cloned(),
        }
    }
}

// ─── Display helpers ─────────────────────────────────────────────

impl std::fmt::Display for ReconcilePlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Reconciliation Plan (lens: {:?})", self.lens)?;
        writeln!(f, "  Generated: {}", self.generated_at)?;
        writeln!(f, "  Desired links: {}", self.summary.total_desired)?;
        writeln!(f, "  Observed links: {}", self.summary.total_observed)?;
        writeln!(f)?;
        writeln!(f, "  Matched: {}", self.summary.matched)?;
        writeln!(f, "  Missing: {}", self.summary.missing)?;
        writeln!(f, "  Unexpected: {}", self.summary.unexpected)?;
        writeln!(f, "  Conflicts: {}", self.summary.conflicts)?;
        writeln!(f, "  Stale: {}", self.summary.stale)?;

        if !self.diffs.is_empty() {
            writeln!(f)?;
            writeln!(f, "Diffs:")?;
            for (i, diff) in self.diffs.iter().enumerate() {
                match diff {
                    Diff::Missing { description, .. } => {
                        writeln!(f, "  [MISSING]    #{}: {}", i + 1, description)?;
                    }
                    Diff::Unexpected { description, .. } => {
                        writeln!(f, "  [UNEXPECTED] #{}: {}", i + 1, description)?;
                    }
                    Diff::Conflict { description, .. } => {
                        writeln!(f, "  [CONFLICT]   #{}: {}", i + 1, description)?;
                    }
                    Diff::Stale { description, .. } => {
                        writeln!(f, "  [STALE]      #{}: {}", i + 1, description)?;
                    }
                }
            }
        }
        Ok(())
    }
}

// ─── Tests ───────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::{
        CableMedium, ComputeDef, ConnectionDef, ConnectorDef, PortDef, PortDirection, SwitchDef,
    };
    use std::collections::BTreeSet;

    fn stale_horizon_plan(stale_days: u64, age: chrono::Duration) -> ReconcilePlan {
        let fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
        let mut evidence = Evidence::import_now("stale-horizon");
        evidence.last_seen = Utc::now() - age;
        let observed = fabric_to_observed(&fabric, evidence).unwrap();
        reconcile(
            &fabric,
            &observed,
            &ReconcileOptions {
                stale_days,
                ..Default::default()
            },
        )
    }

    #[test]
    fn stale_horizon_u64_max_does_not_wrap_negative() {
        let plan = stale_horizon_plan(u64::MAX, chrono::Duration::days(1));
        assert_eq!(plan.summary.matched, 1);
        assert_eq!(plan.summary.stale, 0);
    }

    #[test]
    fn stale_horizon_beyond_chrono_range_does_not_panic() {
        let plan = stale_horizon_plan(i64::MAX as u64, chrono::Duration::days(1));
        assert_eq!(plan.summary.matched, 1);
        assert_eq!(plan.summary.stale, 0);
    }

    #[test]
    fn stale_horizon_preserves_subday_and_future_timestamp_semantics() {
        for (horizon, age, stale) in [
            (0, chrono::Duration::hours(1), 1),
            (
                30,
                chrono::Duration::days(30) + chrono::Duration::hours(1),
                1,
            ),
            (
                30,
                chrono::Duration::days(30) - chrono::Duration::hours(1),
                0,
            ),
            (0, chrono::Duration::hours(-1), 0),
        ] {
            let plan = stale_horizon_plan(horizon, age);
            assert_eq!(plan.summary.stale, stale, "horizon={horizon}, age={age}");
            assert_eq!(plan.summary.matched, 1 - stale);
        }
    }

    fn fixture_port_owner(port: &str) -> &'static str {
        match port {
            "dc/sw0/p0" | "dc/sw0/p1" | "dc/sw0/p2" => "dc/sw0",
            "dc/node0/nic0" => "dc/node0",
            "dc/node1/nic0" => "dc/node1",
            "dc/node2/nic0" => "dc/node2",
            _ => panic!("fixture must declare the exact owner for port `{port}`"),
        }
    }

    fn make_fabric(connections: Vec<(&str, &str)>) -> FabricDef {
        let mut fabric = FabricDef::new("test-fabric");

        let mut switch_ports: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
        let mut compute_ports: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
        for (src, dst) in &connections {
            let src_owner = fixture_port_owner(src);
            let dst_owner = fixture_port_owner(dst);
            switch_ports.entry(src_owner).or_default().push(src);
            compute_ports.entry(dst_owner).or_default().push(dst);
        }
        for (owner, ports) in switch_ports {
            fabric.add_switch(SwitchDef {
                name: owner.into(),
                path: owner.into(),
                tier: "spine".into(),
                num_ports: ports.len() as u32,
                ports: ports
                    .into_iter()
                    .enumerate()
                    .map(|(index, path)| PortDef {
                        index: index as u32,
                        path: path.into(),
                        direction: PortDirection::Down,
                    })
                    .collect(),
                ..Default::default()
            });
        }
        for (owner, ports) in compute_ports {
            fabric.add_compute(ComputeDef {
                name: owner.into(),
                path: owner.into(),
                num_nics: ports.len() as u32,
                ports: ports
                    .into_iter()
                    .enumerate()
                    .map(|(index, path)| PortDef {
                        index: index as u32,
                        path: path.into(),
                        direction: PortDirection::Up,
                    })
                    .collect(),
                ..Default::default()
            });
        }

        for (src, dst) in connections {
            let connection = ConnectionDef {
                src_path: src.into(),
                dst_path: dst.into(),
                positions: 12,
                length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
                length_unknown: None,
                cable_name: None,
                bundle_name: None,
                medium: fabric_model::CableMedium::Fiber,
                mate_key: None,
                polarity: None,
                segment_cable_ids: Vec::new(),
            };
            for (id, bind_port) in [
                (fabric_model::connector_id::direct(src, dst), src),
                (fabric_model::connector_id::direct(dst, src), dst),
            ] {
                fabric.add_connector(ConnectorDef {
                    authored_cable_id: None,
                    id,
                    connector_type: "Mpo12".into(),
                    bind_port: Some(bind_port.into()),
                    parent: None,
                    parent_index: None,
                    position: None,
                    mate_key: Some(connection.canonical_cable_identity()),
                    bundle_name: None,
                    label: None,
                    label_positions: None,
                    length_m: Some(3.0),
                    part: None,
                    medium: Some(CableMedium::Fiber),
                });
            }
            fabric.add_connection(connection);
        }

        fabric
    }

    fn make_observed(links: Vec<(&str, &str, &str, &str)>) -> ObservedTopology {
        let evidence = Evidence::import_now("test");
        ObservedTopology {
            name: "observed".into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: links
                .into_iter()
                .map(|(src_dev, src_port, dst_dev, dst_port)| ObservedLink {
                    src_device: src_dev.into(),
                    src_port: format!("{src_dev}/{src_port}"),
                    dst_device: dst_dev.into(),
                    dst_port: format!("{dst_dev}/{dst_port}"),
                    cable_id: None,
                    connector_type: None,
                    medium: None,
                    length_m: Some(3.0),
                    evidence: evidence.clone(),
                })
                .collect(),
        }
    }

    fn add_test_connection(
        fabric: &mut FabricDef,
        src_path: &str,
        dst_path: &str,
        cable_name: &str,
        medium: CableMedium,
    ) {
        fabric.add_connection(ConnectionDef {
            src_path: src_path.into(),
            dst_path: dst_path.into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: Some(cable_name.into()),
            bundle_name: None,
            medium,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        });
    }

    fn port_defs(paths: &[&str], direction: PortDirection) -> Vec<PortDef> {
        paths
            .iter()
            .enumerate()
            .map(|(index, path)| PortDef {
                index: index as u32,
                path: (*path).into(),
                direction,
            })
            .collect()
    }

    /// Declares the NVLink terminals with full port paths: the compute's
    /// `nvlink_ports` and every port of an auxiliary NVSwitch. Bare port names
    /// would never match connection endpoints.
    fn make_link_scope_fabric() -> FabricDef {
        let mut fabric = FabricDef::new("scope-test");
        fabric.add_compute(ComputeDef {
            name: "gpu0".into(),
            path: "dc/gpu0".into(),
            num_nvlink_ports: 2,
            nvlink_ports: port_defs(
                &["dc/gpu0/nvlink_p0", "dc/gpu0/nvlink_p1"],
                PortDirection::Fabric,
            ),
            ..Default::default()
        });
        fabric.add_switch(SwitchDef {
            name: "nvsw0".into(),
            path: "dc/nvsw0".into(),
            tier: "nvlink".into(),
            num_ports: 2,
            ports: port_defs(&["dc/nvsw0/p0", "dc/nvsw0/p1"], PortDirection::Fabric),
            ..Default::default()
        });
        fabric
            .auxiliary_switch_kinds
            .insert("dc/nvsw0".into(), fabric_model::schema::NodeKind::NvSwitch);
        add_test_connection(
            &mut fabric,
            "dc/sw0/p0",
            "dc/node0/nic0",
            "EXT-DESIRED",
            CableMedium::Fiber,
        );
        add_test_connection(
            &mut fabric,
            "dc/gpu0/nvlink_p0",
            "dc/nvsw0/p0",
            "NVL-DESIRED",
            CableMedium::Fiber,
        );
        fabric
    }

    fn scope_link(
        src: (&str, &str),
        dst: (&str, &str),
        cable_id: &str,
        connector_type: &str,
        medium: Option<CableMedium>,
    ) -> ObservedLink {
        ObservedLink {
            src_device: src.0.into(),
            src_port: src.1.into(),
            dst_device: dst.0.into(),
            dst_port: dst.1.into(),
            cable_id: Some(cable_id.into()),
            connector_type: Some(connector_type.into()),
            medium,
            length_m: Some(1.0),
            evidence: Evidence::import_now("test"),
        }
    }

    /// One external observation on unmatched bare ports and one NVLink
    /// misplug: an observed-only key between two declared NVLink terminals,
    /// unlabeled and without a medium.
    fn make_link_scope_observed() -> ObservedTopology {
        ObservedTopology {
            name: "scope-observed".into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: vec![
                scope_link(
                    ("dc/sw9", "p0"),
                    ("dc/node9", "nic0"),
                    "EXT-OBSERVED",
                    "Mpo12",
                    None,
                ),
                scope_link(
                    ("dc/gpu0", "dc/gpu0/nvlink_p1"),
                    ("dc/nvsw0", "dc/nvsw0/p1"),
                    "NVL-OBSERVED",
                    "Mpo12",
                    None,
                ),
            ],
        }
    }

    fn diff_mentions_nvlink(diff: &Diff) -> bool {
        match diff {
            Diff::Missing {
                related: _,
                description,
                desired_src,
                desired_dst,
                run: _,
            } => [description, desired_src, desired_dst]
                .iter()
                .any(|value| value.to_ascii_lowercase().contains("nvlink")),
            Diff::Unexpected {
                description,
                observed_src,
                observed_dst,
                cable_id,
                ..
            } => {
                [description, observed_src, observed_dst]
                    .iter()
                    .any(|value| value.to_ascii_lowercase().contains("nvlink"))
                    || cable_id
                        .as_deref()
                        .is_some_and(|id| id.to_ascii_lowercase().contains("nvl"))
            }
            Diff::Conflict {
                description,
                desired_src,
                desired_dst,
                ..
            } => [description, desired_src, desired_dst]
                .iter()
                .any(|value| value.to_ascii_lowercase().contains("nvlink")),
            Diff::Stale {
                description,
                observed_src,
                observed_dst,
                ..
            } => [description, observed_src, observed_dst]
                .iter()
                .any(|value| value.to_ascii_lowercase().contains("nvlink")),
        }
    }

    #[test]
    fn test_exact_match() {
        let fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
        let observed = make_observed(vec![("dc/sw0", "p0", "dc/node0", "nic0")]);

        let plan = reconcile(&fabric, &observed, &ReconcileOptions::default());
        assert_eq!(plan.summary.matched, 1);
        assert_eq!(plan.summary.missing, 0);
        assert_eq!(plan.summary.unexpected, 0);
        assert_eq!(plan.summary.conflicts, 0);
    }

    #[test]
    fn test_missing_link_desired_only_lens() {
        let fabric = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
        ]);
        let observed = make_observed(vec![("dc/sw0", "p0", "dc/node0", "nic0")]);

        let opts = ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        };
        let plan = reconcile(&fabric, &observed, &opts);
        assert_eq!(plan.summary.matched, 1);
        assert_eq!(plan.summary.missing, 1);
    }

    #[test]
    fn test_missing_suppressed_in_observed_only_lens() {
        let fabric = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
        ]);
        let observed = make_observed(vec![("dc/sw0", "p0", "dc/node0", "nic0")]);

        let opts = ReconcileOptions {
            lens: Lens::ObservedOnly,
            ..Default::default()
        };
        let plan = reconcile(&fabric, &observed, &opts);
        assert_eq!(plan.summary.matched, 1);
        assert_eq!(
            plan.summary.missing, 0,
            "ObservedOnly lens should suppress missing diffs"
        );
    }

    #[test]
    fn test_unexpected_link() {
        let fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
        let observed = make_observed(vec![
            ("dc/sw0", "p0", "dc/node0", "nic0"),
            ("dc/sw0", "p1", "dc/node99", "nic0"), // not in design
        ]);

        let plan = reconcile(&fabric, &observed, &ReconcileOptions::default());
        assert_eq!(plan.summary.matched, 1);
        assert_eq!(plan.summary.unexpected, 1);
    }

    #[test]
    fn test_conflict_length_mismatch() {
        let fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]); // 300cm = 3.0m
        let evidence = Evidence::import_now("test");
        let observed = ObservedTopology {
            name: "observed".into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: vec![ObservedLink {
                src_device: "dc/sw0".into(),
                src_port: "dc/sw0/p0".into(),
                dst_device: "dc/node0".into(),
                dst_port: "dc/node0/nic0".into(),
                cable_id: None,
                connector_type: None,
                medium: None,
                length_m: Some(10.0), // design says 3.0m, observed says 10.0m
                evidence,
            }],
        };

        let plan = reconcile(&fabric, &observed, &ReconcileOptions::default());
        assert_eq!(plan.summary.conflicts, 1);
        assert_eq!(plan.summary.matched, 0);
    }

    #[test]
    fn one_centimeter_or_sub_centimeter_observation_is_an_exact_conflict() {
        for observed_length_m in [3.01, 3.000_001] {
            let fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
            let mut observed = make_observed(vec![("dc/sw0", "p0", "dc/node0", "nic0")]);
            observed.links[0].length_m = Some(observed_length_m);

            let plan = reconcile(&fabric, &observed, &ReconcileOptions::default());
            assert_eq!(
                plan.summary.conflicts, 1,
                "observed {observed_length_m}m must not pass an implicit tolerance"
            );
            assert_eq!(plan.summary.matched, 0);
        }
    }

    #[test]
    fn test_stale_link() {
        let fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
        let old_evidence = Evidence {
            source: "old-scan".into(),
            kind: EvidenceKind::Scan,
            last_seen: Utc::now() - chrono::Duration::days(120),
            confidence: 0.8,
        };
        let observed = ObservedTopology {
            name: "observed".into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: vec![ObservedLink {
                src_device: "dc/sw0".into(),
                src_port: "dc/sw0/p0".into(),
                dst_device: "dc/node0".into(),
                dst_port: "dc/node0/nic0".into(),
                cable_id: None,
                connector_type: None,
                medium: None,
                length_m: Some(3.0),
                evidence: old_evidence,
            }],
        };

        let opts = ReconcileOptions {
            stale_days: 90,
            ..Default::default()
        };
        let plan = reconcile(&fabric, &observed, &opts);
        assert_eq!(plan.summary.stale, 1);
        assert_eq!(plan.summary.matched, 0);
    }

    #[test]
    fn external_only_link_scope_reconciles_copper_network_links() {
        let mut fabric = FabricDef::new("copper-scope");
        add_test_connection(
            &mut fabric,
            "dc/sw0/p0",
            "dc/node0/nic0",
            "DAC-DESIRED",
            CableMedium::Copper,
        );
        let observed = ObservedTopology {
            name: "copper-observed".into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: vec![scope_link(
                ("dc/sw0", "dc/sw0/p0"),
                ("dc/node0", "dc/node0/nic1"),
                "DAC-OBSERVED",
                "CopperDac",
                Some(CableMedium::Copper),
            )],
        };
        let opts = ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        };

        let plan = reconcile(&fabric, &observed, &opts);

        assert_eq!(plan.summary.missing, 1, "{:?}", plan.diffs);
        assert_eq!(plan.summary.unexpected, 1, "{:?}", plan.diffs);
        assert_eq!(plan.summary.total_desired, 1);
        assert_eq!(plan.summary.total_observed, 1);
    }

    #[test]
    fn test_default_link_scope_excludes_nvlink_terminal_drift() {
        let fabric = make_link_scope_fabric();
        let observed = make_link_scope_observed();
        let opts = ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        };

        let plan = reconcile(&fabric, &observed, &opts);

        assert_eq!(plan.summary.missing, 1, "{:?}", plan.diffs);
        assert_eq!(plan.summary.unexpected, 1, "{:?}", plan.diffs);
        assert_eq!(plan.summary.total_desired, 1);
        assert_eq!(plan.summary.total_observed, 1);
        assert_eq!(plan.diffs.len(), 2);
        assert!(
            plan.diffs.iter().all(|diff| !diff_mentions_nvlink(diff)),
            "default external scope should not report NVLink drift: {:?}",
            plan.diffs
        );
    }

    #[test]
    fn test_all_link_scope_includes_nvlink_terminal_drift() {
        let fabric = make_link_scope_fabric();
        let observed = make_link_scope_observed();
        let opts = ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        };

        let plan = reconcile_with_link_scope(&fabric, &observed, &opts, ReconcileLinkScope::All);

        assert_eq!(plan.summary.missing, 2);
        assert_eq!(plan.summary.unexpected, 2);
        assert_eq!(plan.summary.total_desired, 2);
        assert_eq!(plan.summary.total_observed, 2);
        assert_eq!(plan.diffs.len(), 4);
        assert!(
            plan.diffs.iter().any(diff_mentions_nvlink),
            "all-link scope should report NVLink drift: {:?}",
            plan.diffs
        );
    }

    #[test]
    fn external_only_link_scope_reports_links_not_nvlink_at_both_ends() {
        let fabric = make_link_scope_fabric();
        let labeled = scope_link(
            ("dc/sw0", "dc/sw0/p0"),
            ("dc/node0", "dc/node0/nic0"),
            "EXT-LABELED",
            "CopperNvlink",
            Some(CableMedium::Copper),
        );
        let observed = ObservedTopology {
            name: "half-nvlink".into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: vec![
                labeled,
                scope_link(
                    ("dc/gpu0", "dc/gpu0/nvlink_p1"),
                    ("dc/node0", "dc/node0/nic1"),
                    "HALF-NVLINK",
                    "Mpo12",
                    None,
                ),
            ],
        };
        let opts = ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        };

        let plan = reconcile(&fabric, &observed, &opts);

        assert_eq!(plan.summary.matched, 1, "{:?}", plan.diffs);
        assert_eq!(plan.summary.missing, 0, "{:?}", plan.diffs);
        assert_eq!(plan.summary.unexpected, 1, "{:?}", plan.diffs);
        assert_eq!(plan.summary.total_observed, 2);
        assert!(plan.diffs.iter().any(|diff| matches!(
            diff,
            Diff::Unexpected { cable_id: Some(id), .. } if id == "HALF-NVLINK"
        )));
    }

    #[test]
    fn test_fabric_to_observed_round_trip() {
        let fabric = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
        ]);

        let evidence = Evidence::import_now("cutsheet");
        let observed = fabric_to_observed(&fabric, evidence).expect("exact projection");

        assert_eq!(observed.links.len(), 2);
        assert!(observed.devices.iter().any(|d| d.path == "dc/sw0"));
        assert!(observed.devices.iter().any(|d| d.path == "dc/node0"));
    }

    #[test]
    fn test_reconcile_identical_fabric() {
        // Design a fabric, convert to observed, reconcile — should be 100% match
        let fabric = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
        ]);

        let evidence = Evidence::import_now("as-built");
        let observed = fabric_to_observed(&fabric, evidence).expect("exact projection");

        let plan = reconcile(&fabric, &observed, &ReconcileOptions::default());
        assert_eq!(plan.summary.matched, 2);
        assert_eq!(plan.summary.missing, 0);
        assert_eq!(plan.summary.unexpected, 0);
        assert_eq!(plan.summary.conflicts, 0);
        assert_eq!(plan.summary.stale, 0);
    }

    #[test]
    fn test_display_plan() {
        let fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
        let observed = make_observed(vec![
            ("dc/sw0", "p0", "dc/node0", "nic0"),
            ("dc/sw0", "p2", "dc/node99", "nic0"),
        ]);

        let plan = reconcile(&fabric, &observed, &ReconcileOptions::default());
        let output = format!("{}", plan);
        assert!(output.contains("Matched: 1"));
        assert!(output.contains("Unexpected: 1"));
        assert!(output.contains("[UNEXPECTED]"));
    }

    #[test]
    fn swapped_uplinks_are_reported_as_related_port_path_diffs() {
        // Two cables at dc/sw0 swapped between dc/node0 and dc/node1.
        let fabric = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
        ]);
        let observed = make_observed(vec![
            ("dc/sw0", "p0", "dc/node1", "nic0"),
            ("dc/sw0", "p1", "dc/node0", "nic0"),
        ]);
        let options = ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        };
        let plan = reconcile(&fabric, &observed, &options);
        let descriptions: Vec<&str> = plan
            .diffs
            .iter()
            .map(|diff| match diff {
                Diff::Missing { description, .. }
                | Diff::Unexpected { description, .. }
                | Diff::Conflict { description, .. }
                | Diff::Stale { description, .. } => description.as_str(),
            })
            .collect();
        assert_eq!(
            descriptions,
            [
                "Link dc/sw0/p0 → dc/node0/nic0 exists in design but not observed (related: \
                 unexpected dc/sw0/p0 → dc/node1/nic0 at dc/sw0/p0; \
                 unexpected dc/sw0/p1 → dc/node0/nic0 at dc/node0/nic0)",
                "Link dc/sw0/p1 → dc/node0/nic0 observed but not in design (related: \
                 missing dc/sw0/p1 → dc/node1/nic0 at dc/sw0/p1; \
                 missing dc/sw0/p0 → dc/node0/nic0 at dc/node0/nic0)",
                "Link dc/sw0/p1 → dc/node1/nic0 exists in design but not observed (related: \
                 unexpected dc/sw0/p1 → dc/node0/nic0 at dc/sw0/p1; \
                 unexpected dc/sw0/p0 → dc/node1/nic0 at dc/node1/nic0)",
                "Link dc/sw0/p0 → dc/node1/nic0 observed but not in design (related: \
                 missing dc/sw0/p0 → dc/node0/nic0 at dc/sw0/p0; \
                 missing dc/sw0/p1 → dc/node1/nic0 at dc/node1/nic0)",
            ],
            "{plan}"
        );

        // Stale links also print port paths, never device names.
        let mut stale = make_observed(vec![("dc/sw0", "p0", "dc/node0", "nic0")]);
        stale.links[0].evidence.last_seen = Utc::now() - chrono::Duration::days(120);
        let fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
        let plan = reconcile(&fabric, &stale, &ReconcileOptions::default());
        let [Diff::Stale { description, .. }] = plan.diffs.as_slice() else {
            panic!("expected one stale diff: {plan}");
        };
        assert_eq!(
            description,
            "Link dc/sw0/p0 → dc/node0/nic0: last seen 120 days ago"
        );
    }

    /// XIAO w3 (RT-ARCH-771): the halves of a swap name each other in a typed
    /// `related` field of the reconcile JSON, not only in the description.
    #[test]
    fn swap_halves_name_each_other_in_a_typed_related_field() {
        let fabric = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
            ("dc/sw0/p2", "dc/node2/nic0"),
        ]);
        let observed = make_observed(vec![
            ("dc/sw0", "p0", "dc/node1", "nic0"),
            ("dc/sw0", "p1", "dc/node0", "nic0"),
        ]);
        let options = ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        };
        let plan = reconcile(&fabric, &observed, &options);
        let json = serde_json::to_value(&plan).unwrap();
        let related = |src: &str, dst: &str| -> serde_json::Value {
            json["diffs"]
                .as_array()
                .unwrap()
                .iter()
                .find_map(|diff| {
                    let (kind, body) = diff.as_object()?.iter().next()?;
                    let (s, d) = match kind.as_str() {
                        "Missing" => ("desired_src", "desired_dst"),
                        "Unexpected" => ("observed_src", "observed_dst"),
                        _ => return None,
                    };
                    (body[s] == src && body[d] == dst).then(|| body["related"].clone())
                })
                .unwrap_or_else(|| panic!("no diff {src} → {dst}: {json:#}"))
        };
        assert_eq!(
            related("dc/sw0/p0", "dc/node0/nic0"),
            serde_json::json!([
                {"kind": "unexpected", "src": "dc/sw0/p0", "dst": "dc/node1/nic0", "port": "dc/sw0/p0"},
                {"kind": "unexpected", "src": "dc/sw0/p1", "dst": "dc/node0/nic0", "port": "dc/node0/nic0"},
            ])
        );
        assert_eq!(
            related("dc/sw0/p1", "dc/node0/nic0"),
            serde_json::json!([
                {"kind": "missing", "src": "dc/sw0/p1", "dst": "dc/node1/nic0", "port": "dc/sw0/p1"},
                {"kind": "missing", "src": "dc/sw0/p0", "dst": "dc/node0/nic0", "port": "dc/node0/nic0"},
            ])
        );
        // An unrelated diff carries no related field, and the plan
        // round-trips through JSON.
        assert_eq!(
            related("dc/sw0/p2", "dc/node2/nic0"),
            serde_json::Value::Null
        );
        let decoded: ReconcilePlan = serde_json::from_value(json).unwrap();
        assert_eq!(decoded, plan);
    }

    #[test]
    fn refreshed_swap_diffs_carry_the_related_notes_of_the_plan() {
        // RT-ARCH-771 review: refresh() returns the diffs chaos tickets are
        // made from; they must read exactly like the same diffs in plan().
        let fabric = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
        ]);
        let cabled = make_observed(vec![
            ("dc/sw0", "p0", "dc/node0", "nic0"),
            ("dc/sw0", "p1", "dc/node1", "nic0"),
        ]);
        let swapped = make_observed(vec![
            ("dc/sw0", "p0", "dc/node1", "nic0"),
            ("dc/sw0", "p1", "dc/node0", "nic0"),
        ]);
        let options = ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        };
        let as_of = Utc::now();
        let mut incremental =
            IncrementalReconcile::new(&fabric, &cabled, &options, ReconcileLinkScope::All, as_of);
        let touched: BTreeSet<LinkKey> = cabled
            .links
            .iter()
            .chain(&swapped.links)
            .map(ObservedLink::canonical_key)
            .collect();
        let refreshed = incremental.refresh(&swapped, &touched, as_of);
        let plan = incremental.plan(as_of);
        assert_eq!(refreshed.len(), 4, "{plan}");
        assert_eq!(refreshed, plan.diffs, "{plan}");

        // Re-evaluating one half alone still names the untouched other half.
        let one: BTreeSet<LinkKey> = [swapped.links[0].canonical_key()].into();
        let refreshed = incremental.refresh(&swapped, &one, as_of);
        assert_eq!(refreshed.len(), 1);
        assert!(
            plan.diffs.contains(&refreshed[0]),
            "{:?}\n{plan}",
            refreshed[0]
        );
    }

    #[test]
    fn test_observed_topology_serde_round_trip() {
        let evidence = Evidence::import_now("test");
        let observed = ObservedTopology {
            name: "test".into(),
            gathered_at: Utc::now(),
            devices: vec![ObservedDevice {
                path: "dc/sw0".into(),
                device_type: ObservedDeviceType::Switch,
                tier: None,
                evidence: evidence.clone(),
                ports_seen: vec!["p0".into()],
            }],
            links: vec![ObservedLink {
                src_device: "dc/sw0".into(),
                src_port: "p0".into(),
                dst_device: "dc/node0".into(),
                dst_port: "nic0".into(),
                cable_id: Some("CAB-001".into()),
                connector_type: Some("Mpo12".into()),
                medium: None,
                length_m: Some(3.0),
                evidence,
            }],
        };

        let json = serde_json::to_string(&observed).unwrap();
        let loaded: ObservedTopology = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.links.len(), 1);
        assert_eq!(loaded.devices.len(), 1);
    }

    // ── observed_to_fabric_def tests ─────────────────────────────

    #[test]
    fn observed_to_fabric_def_rejects_missing_switch_tier_instead_of_parsing_name() {
        let observed = ObservedTopology {
            name: "test".into(),
            gathered_at: Utc::now(),
            devices: vec![ObservedDevice {
                path: "dc/spine-looking-name".into(),
                device_type: ObservedDeviceType::Switch,
                tier: None,
                evidence: Evidence::import_now("test"),
                ports_seen: vec![],
            }],
            links: vec![],
        };

        let error = observed_to_fabric_def(&observed)
            .expect_err("simulation conversion must require an observed switch tier");
        assert!(
            error.to_string().contains("missing explicit tier"),
            "{error}"
        );
    }

    #[test]
    fn observed_to_fabric_def_rejects_missing_physical_link_facts() {
        let evidence = Evidence::import_now("test");
        let devices = vec![
            ObservedDevice {
                path: "sw0".into(),
                device_type: ObservedDeviceType::Switch,
                tier: Some("leaf".into()),
                evidence: evidence.clone(),
                ports_seen: vec!["p0".into()],
            },
            ObservedDevice {
                path: "node0".into(),
                device_type: ObservedDeviceType::Compute,
                tier: Some("compute".into()),
                evidence: evidence.clone(),
                ports_seen: vec!["nic0".into()],
            },
        ];
        let base_link = ObservedLink {
            src_device: "sw0".into(),
            src_port: "p0".into(),
            dst_device: "node0".into(),
            dst_port: "nic0".into(),
            cable_id: Some("CAB-001".into()),
            connector_type: Some("Mpo12".into()),
            medium: None,
            length_m: Some(3.0),
            evidence,
        };

        for (label, link, expected) in [
            (
                "connector geometry",
                ObservedLink {
                    connector_type: None,
                    ..base_link.clone()
                },
                "missing connector_type",
            ),
            (
                "known connector geometry",
                ObservedLink {
                    connector_type: Some("looks-like-mpo12".into()),
                    ..base_link.clone()
                },
                "unsupported connector_type",
            ),
            (
                "measured cable length",
                ObservedLink {
                    length_m: None,
                    ..base_link.clone()
                },
                "missing length_m",
            ),
        ] {
            let observed = ObservedTopology {
                name: "test".into(),
                gathered_at: Utc::now(),
                devices: devices.clone(),
                links: vec![link],
            };
            let error = observed_to_fabric_def(&observed)
                .expect_err(&format!("simulation conversion must require {label}"));
            assert!(error.to_string().contains(expected), "{error}");
        }
    }

    #[test]
    fn observed_to_fabric_def_rejects_link_only_device_discovery() {
        let evidence = Evidence::import_now("test");
        let observed = ObservedTopology {
            name: "test".into(),
            gathered_at: Utc::now(),
            devices: vec![],
            links: vec![ObservedLink {
                src_device: "sw0".into(),
                src_port: "p0".into(),
                dst_device: "node0".into(),
                dst_port: "nic0".into(),
                cable_id: Some("CAB-001".into()),
                connector_type: Some("Mpo12".into()),
                medium: None,
                length_m: Some(3.0),
                evidence,
            }],
        };

        let error = observed_to_fabric_def(&observed)
            .expect_err("simulation conversion must not invent devices from endpoint names");
        assert!(
            error.to_string().contains("missing device record"),
            "{error}"
        );
    }

    #[test]
    fn test_observed_to_fabric_def_preserves_explicit_switch_tiers() {
        let observed = ObservedTopology {
            name: "test".into(),
            gathered_at: Utc::now(),
            devices: vec![
                ObservedDevice {
                    path: "dc/spine-01".into(),
                    device_type: ObservedDeviceType::Switch,
                    tier: Some("spine".into()),
                    evidence: Evidence::import_now("test"),
                    ports_seen: vec!["dc/spine-01.p0".into(), "dc/spine-01/p1".into()],
                },
                ObservedDevice {
                    path: "dc/leaf-01".into(),
                    device_type: ObservedDeviceType::Switch,
                    tier: Some("leaf".into()),
                    evidence: Evidence::import_now("test"),
                    ports_seen: vec!["dc/leaf-01.port/p0".into()],
                },
            ],
            links: vec![],
        };

        let fabric = observed_to_fabric_def(&observed).expect("complete observation");
        assert_eq!(fabric.switches.len(), 2);

        let spine = fabric
            .switches
            .iter()
            .find(|s| s.path == "dc/spine-01")
            .unwrap();
        assert_eq!(spine.tier, "spine");
        assert_eq!(spine.ports.len(), 2);

        let leaf = fabric
            .switches
            .iter()
            .find(|s| s.path == "dc/leaf-01")
            .unwrap();
        assert_eq!(leaf.tier, "leaf");
    }

    #[test]
    fn test_observed_to_fabric_def_ports_from_links() {
        let observed = ObservedTopology {
            name: "test".into(),
            gathered_at: Utc::now(),
            devices: vec![
                ObservedDevice {
                    path: "sw0".into(),
                    device_type: ObservedDeviceType::Switch,
                    tier: Some("leaf".into()),
                    evidence: Evidence::import_now("test"),
                    ports_seen: vec![], // no ports listed
                },
                ObservedDevice {
                    path: "node0".into(),
                    device_type: ObservedDeviceType::Compute,
                    tier: Some("compute".to_string()),
                    evidence: Evidence::import_now("test"),
                    ports_seen: vec![],
                },
            ],
            links: vec![ObservedLink {
                src_device: "sw0".into(),
                src_port: "p0".into(),
                dst_device: "node0".into(),
                dst_port: "nic0".into(),
                cable_id: Some("CAB-001".into()),
                connector_type: Some("Mpo12".into()),
                medium: None,
                length_m: Some(3.0),
                evidence: Evidence::import_now("test"),
            }],
        };

        let fabric = observed_to_fabric_def(&observed).expect("complete observation");

        // Ports should be discovered from links
        let sw = fabric.switches.iter().find(|s| s.path == "sw0").unwrap();
        assert_eq!(sw.ports.len(), 1);
        assert_eq!(sw.ports[0].path, "p0");
        assert_eq!(sw.ports[0].direction, PortDirection::Fabric);

        let comp = fabric.computes.iter().find(|c| c.path == "node0").unwrap();
        assert_eq!(comp.ports.len(), 1);
        assert_eq!(comp.ports[0].path, "nic0");

        // Connection should exist
        assert_eq!(fabric.connections.len(), 1);
        assert_eq!(fabric.connections[0].cable_name.as_deref(), Some("CAB-001"));
    }

    #[test]
    fn test_observed_connector_facts_use_exact_enumerated_geometry() {
        assert_eq!(
            observed_connector_facts("Mpo12"),
            Some((12, fabric_model::CableMedium::Fiber))
        );
        assert_eq!(
            observed_connector_facts("LcDuplex"),
            Some((2, fabric_model::CableMedium::Fiber))
        );
        assert_eq!(
            observed_connector_facts("Sn"),
            Some((2, fabric_model::CableMedium::Fiber))
        );
        assert_eq!(observed_connector_facts("48strand"), None);
        assert_eq!(observed_connector_facts("looks-like-mpo12"), None);
    }

    #[test]
    fn observed_to_fabric_def_rejects_unsupported_explicit_switch_tier() {
        let observed = ObservedTopology {
            name: "test".into(),
            gathered_at: Utc::now(),
            devices: vec![ObservedDevice {
                path: "sw0".into(),
                device_type: ObservedDeviceType::Switch,
                tier: Some("mystery-tier".into()),
                evidence: Evidence::import_now("test"),
                ports_seen: vec![],
            }],
            links: vec![],
        };

        let error = observed_to_fabric_def(&observed)
            .expect_err("simulation must reject unsupported explicit tiers");
        assert!(
            error.to_string().contains("unsupported explicit tier"),
            "{error}"
        );
    }

    #[test]
    fn observed_to_fabric_def_rejects_empty_device_identity() {
        let observed = ObservedTopology {
            name: "test".into(),
            gathered_at: Utc::now(),
            devices: vec![ObservedDevice {
                path: String::new(),
                device_type: ObservedDeviceType::Compute,
                tier: Some("compute".into()),
                evidence: Evidence::import_now("test"),
                ports_seen: vec![],
            }],
            links: vec![],
        };

        let error = observed_to_fabric_def(&observed)
            .expect_err("empty exact device identity must fail closed");
        assert!(error.to_string().contains("must not be empty"), "{error}");
    }

    #[test]
    fn observed_length_conversion_is_exact_to_whole_nanometers() {
        assert_eq!(
            observed_length(1.23).unwrap(),
            fabric_model::Length::from_cm(123).unwrap()
        );
        // RT-ARCH-797: sub-centimeter lengths are exact, not rejected.
        assert_eq!(
            observed_length(1.234).unwrap(),
            fabric_model::Length::from_mm(1234).unwrap()
        );
        let error = observed_length(1.230_000_000_1)
            .expect_err("sub-nanometer precision must not be accepted via epsilon");
        assert!(error.to_string().contains("whole nanometers"), "{error}");
        assert!(observed_length(0.0).is_err());
        assert!(observed_length(f64::NAN).is_err());
    }

    // ── Empty state edge cases ────────────────────────────────────

    #[test]
    fn test_reconcile_empty_desired_empty_observed() {
        let fabric = FabricDef::new("empty");
        let observed = ObservedTopology {
            name: "empty".into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: Vec::new(),
        };
        let plan = reconcile(&fabric, &observed, &ReconcileOptions::default());
        assert_eq!(plan.summary.matched, 0);
        assert_eq!(plan.summary.missing, 0);
        assert_eq!(plan.summary.unexpected, 0);
        assert_eq!(plan.summary.conflicts, 0);
        assert_eq!(plan.diffs.len(), 0);
    }

    #[test]
    fn test_reconcile_empty_observed_all_missing() {
        let fabric = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
        ]);
        let observed = ObservedTopology {
            name: "empty-observed".into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: Vec::new(),
        };
        let plan = reconcile(
            &fabric,
            &observed,
            &ReconcileOptions {
                lens: Lens::DesiredOnly,
                ..Default::default()
            },
        );
        assert_eq!(
            plan.summary.missing, 2,
            "all desired links should be missing"
        );
        assert_eq!(plan.summary.matched, 0);
        assert_eq!(plan.summary.unexpected, 0);
    }

    #[test]
    fn test_reconcile_empty_desired_all_unexpected() {
        let fabric = FabricDef::new("empty-desired");
        let observed = make_observed(vec![
            ("dc/sw0", "p0", "dc/node0", "nic0"),
            ("dc/sw0", "p1", "dc/node1", "nic0"),
        ]);
        let plan = reconcile(&fabric, &observed, &ReconcileOptions::default());
        assert_eq!(
            plan.summary.unexpected, 2,
            "all observed links should be unexpected"
        );
        assert_eq!(plan.summary.matched, 0);
        assert_eq!(plan.summary.missing, 0);
    }

    #[test]
    fn test_observed_to_fabric_def_round_trip() {
        // Build a FabricDef, convert to observed, convert back, verify connections match
        let original = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
        ]);
        let evidence = Evidence::import_now("as-built");
        let observed = fabric_to_observed(&original, evidence).expect("exact projection");
        let reconstructed = observed_to_fabric_def(&observed).expect("round-trip observation");

        assert_eq!(reconstructed.connections.len(), original.connections.len());
        // Switches and computes should all be present
        assert!(reconstructed.switches.iter().any(|s| s.path == "dc/sw0"));
        assert!(reconstructed.computes.iter().any(|c| c.path == "dc/node0"));
        assert!(reconstructed.computes.iter().any(|c| c.path == "dc/node1"));
    }

    /// DiffSummary counts must be consistent with the diffs vector.
    #[test]
    fn test_diff_summary_consistency() {
        // Mixed scenario: 2 matched, 1 missing, 1 unexpected
        let fabric = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
            ("dc/sw0/p2", "dc/node2/nic0"), // missing from observed
        ]);
        let observed = make_observed(vec![
            ("dc/sw0", "p0", "dc/node0", "nic0"),  // matched
            ("dc/sw0", "p1", "dc/node1", "nic0"),  // matched
            ("dc/sw0", "p3", "dc/node99", "nic0"), // unexpected
        ]);

        let plan = reconcile(
            &fabric,
            &observed,
            &ReconcileOptions {
                lens: Lens::DesiredOnly,
                ..Default::default()
            },
        );

        // Verify summary counts equal diffs vector counts
        let actual_missing = plan
            .diffs
            .iter()
            .filter(|d| matches!(d, Diff::Missing { .. }))
            .count();
        let actual_unexpected = plan
            .diffs
            .iter()
            .filter(|d| matches!(d, Diff::Unexpected { .. }))
            .count();
        let actual_conflicts = plan
            .diffs
            .iter()
            .filter(|d| matches!(d, Diff::Conflict { .. }))
            .count();
        let actual_stale = plan
            .diffs
            .iter()
            .filter(|d| matches!(d, Diff::Stale { .. }))
            .count();

        assert_eq!(
            plan.summary.missing, actual_missing,
            "missing count mismatch"
        );
        assert_eq!(
            plan.summary.unexpected, actual_unexpected,
            "unexpected count mismatch"
        );
        assert_eq!(
            plan.summary.conflicts, actual_conflicts,
            "conflicts count mismatch"
        );
        assert_eq!(plan.summary.stale, actual_stale, "stale count mismatch");

        // Verify total diffs == sum of categorized diffs
        assert_eq!(
            plan.diffs.len(),
            actual_missing + actual_unexpected + actual_conflicts + actual_stale,
            "diffs vector has uncategorized entries"
        );

        // Verify matched + missing == total_desired (for DesiredOnly lens)
        assert_eq!(
            plan.summary.matched + plan.summary.missing,
            plan.summary.total_desired,
            "matched + missing should equal total_desired"
        );
    }

    #[test]
    fn fabric_to_observed_never_derives_connector_type_from_strands_or_medium() {
        let mut fabric = FabricDef::new("connector-test");
        fabric.add_switch(SwitchDef {
            name: "sw0".into(),
            path: "dc/sw0".into(),
            tier: "leaf".into(),
            num_ports: 4,
            ports: (0..4)
                .map(|i| PortDef {
                    index: i,
                    path: format!("dc/sw0/p{}", i),
                    direction: PortDirection::Down,
                })
                .collect(),
            ..Default::default()
        });
        fabric.add_compute(ComputeDef {
            name: "n0".into(),
            path: "dc/n0".into(),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: "dc/n0/nic0".into(),
                direction: PortDirection::Up,
            }],
            ..Default::default()
        });

        // Fiber connection (Mpo12 = 12 strands)
        fabric.add_connection(ConnectionDef {
            src_path: "dc/sw0/p0".into(),
            dst_path: "dc/n0/nic0".into(),
            positions: 12,
            length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
            length_unknown: None,
            cable_name: Some("CAB-001".into()),
            bundle_name: None,
            medium: fabric_model::CableMedium::Fiber,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        });
        // NVLink copper connection
        fabric.add_connection(ConnectionDef {
            src_path: "dc/sw0/p1".into(),
            dst_path: "dc/sw0/p2".into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: Some("NVL-001".into()),
            bundle_name: None,
            medium: fabric_model::CableMedium::Copper,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        });

        let evidence = Evidence::import_now("test");
        let observed = fabric_to_observed(&fabric, evidence).expect("exact projection");

        // Twelve strands alone do not identify MPO-12 geometry.
        let fiber_link = observed
            .links
            .iter()
            .find(|l| l.cable_id.as_deref() == Some("CAB-001"))
            .expect("fiber link not found");
        assert_eq!(
            fiber_link.connector_type.as_deref(),
            None,
            "connector geometry must remain typed absence without connector evidence"
        );

        // Cable medium alone is not a connector type either.
        let nvlink = observed
            .links
            .iter()
            .find(|l| l.cable_id.as_deref() == Some("NVL-001"))
            .expect("NVLink link not found");
        assert_eq!(
            nvlink.connector_type.as_deref(),
            None,
            "connector geometry must not be inferred from cable medium"
        );
    }

    #[test]
    fn fabric_projection_preserves_opaque_port_identity_without_parsing() {
        let mut fabric = FabricDef::new("opaque-identities");
        let src_port = "opaque.port/with/p0.and.nic-looking.parts";
        let dst_port = "another/opaque.port/et-0/0/48";
        fabric.add_switch(SwitchDef {
            name: "display-switch".into(),
            path: "device-id:switch:7".into(),
            tier: "leaf".into(),
            num_ports: 1,
            ports: vec![PortDef {
                index: 0,
                path: src_port.into(),
                direction: PortDirection::Down,
            }],
            ..Default::default()
        });
        fabric.add_compute(ComputeDef {
            name: "display-compute".into(),
            path: "device-id:compute:9".into(),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: dst_port.into(),
                direction: PortDirection::Up,
            }],
            ..Default::default()
        });
        fabric.add_connection(ConnectionDef {
            src_path: src_port.into(),
            dst_path: dst_port.into(),
            positions: 12,
            length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
            length_unknown: None,
            cable_name: Some("opaque-cable".into()),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        });

        let observed = fabric_to_observed(&fabric, Evidence::synthetic_now("test"))
            .expect("opaque exact ownership");
        let link = &observed.links[0];
        assert_eq!(link.src_device, "device-id:switch:7");
        assert_eq!(link.src_port, src_port);
        assert_eq!(link.dst_device, "device-id:compute:9");
        assert_eq!(link.dst_port, dst_port);
        assert_eq!(link.connector_type, None);

        let mut simulation_observed = observed;
        simulation_observed.links[0].connector_type = Some("Mpo12".into());
        let round_trip = observed_to_fabric_def(&simulation_observed).expect("exact reverse");
        assert_eq!(round_trip.connections[0].src_path, src_port);
        assert_eq!(round_trip.connections[0].dst_path, dst_port);
    }

    /// RT-ARCH-758: device class comes from the design's typed auxiliary
    /// switch kinds, never from the tier string. A native NVLink switch carries
    /// the tier "nvlink"; a fabric switch may be labelled "nvswitch" or "gpu".
    #[test]
    fn fabric_projection_types_devices_from_design_classes_not_tier_strings() {
        use fabric_model::schema::NodeKind;
        let mut fabric = FabricDef::new("classes");
        let port = |path: &str| PortDef {
            index: 0,
            path: path.into(),
            direction: PortDirection::Fabric,
        };
        for (path, tier) in [
            ("native-nvlink", "nvlink"),
            ("native-gpu", "leaf"),
            ("mislabelled-nvswitch", "nvswitch"),
            ("mislabelled-gpu", "gpu"),
        ] {
            fabric.add_switch(SwitchDef {
                name: path.into(),
                path: path.into(),
                tier: tier.into(),
                num_ports: 1,
                ports: vec![port(&format!("{path}/p0"))],
                ..Default::default()
            });
        }
        fabric
            .auxiliary_switch_kinds
            .insert("native-nvlink".into(), NodeKind::NvSwitch);
        fabric
            .auxiliary_switch_kinds
            .insert("native-gpu".into(), NodeKind::Gpu);

        let observed = fabric_to_observed(&fabric, Evidence::synthetic_now("test")).unwrap();
        let typed = |path: &str| {
            let device = observed.devices.iter().find(|d| d.path == path).unwrap();
            (device.device_type, device.tier.clone())
        };
        assert_eq!(
            typed("native-nvlink"),
            (ObservedDeviceType::NvSwitch, Some("nvlink".into()))
        );
        assert_eq!(
            typed("native-gpu"),
            (ObservedDeviceType::Gpu, Some("leaf".into()))
        );
        assert_eq!(
            typed("mislabelled-nvswitch"),
            (ObservedDeviceType::Switch, Some("nvswitch".into()))
        );
        assert_eq!(
            typed("mislabelled-gpu"),
            (ObservedDeviceType::Switch, Some("gpu".into()))
        );

        // The map and the projection share one typing.
        let catalog = crate::desired_catalog::DesiredCatalog::from_fabric(&fabric).unwrap();
        for device in &observed.devices {
            let desired = catalog.device(&device.path).unwrap();
            assert_eq!(desired.device_type, device.device_type, "{}", device.path);
            assert_eq!(desired.tier, device.tier, "{}", device.path);
        }
    }

    #[test]
    fn fabric_projection_resolves_a_board_terminal_from_its_component() {
        let mut fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
        let board_port = "site/board/sense%2F1";
        fabric.connections[0].src_path = board_port.to_owned();
        for connector in &mut fabric.connectors {
            if connector.bind_port.as_deref() == Some("dc/sw0/p0") {
                connector.bind_port = Some(board_port.to_owned());
            }
        }
        fabric.internal_topology = Some(serde_json::from_value(serde_json::json!({
            "fabric_links": [], "fabric": {}, "hierarchy": [],
            "instances": [{
                "owner_path": "site/board", "template": "board",
                "topology": {"components":[{"id":".","kind":"board","ports":["sense/1"]}],"links":[]},
                "fabric_terminals":[{"component":".","port":"sense/1"}]
            }]
        })).unwrap());
        let observed = fabric_to_observed(&fabric, Evidence::synthetic_now("test")).unwrap();
        let link = &observed.links[0];
        assert_eq!(link.src_port, board_port);
        assert_eq!(link.src_device, "site/board");
        assert_eq!(link.dst_device, "dc/node0");
        assert_eq!(link.medium, Some(fabric.connections[0].medium));
        assert!(!observed
            .devices
            .iter()
            .any(|device| device.path == "site/board"));
    }

    #[test]
    fn fabric_projection_rejects_missing_duplicate_and_reused_port_ownership() {
        let mut duplicate = FabricDef::new("duplicate-owner");
        for device in ["device-a", "device-b"] {
            duplicate.add_switch(SwitchDef {
                name: device.into(),
                path: device.into(),
                tier: "leaf".into(),
                num_ports: 1,
                ports: vec![PortDef {
                    index: 0,
                    path: "same-opaque-port".into(),
                    direction: PortDirection::Fabric,
                }],
                ..Default::default()
            });
        }
        let error = fabric_to_observed(&duplicate, Evidence::synthetic_now("test")).unwrap_err();
        assert!(error.to_string().contains("owned by both"), "{error}");

        let mut missing = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
        missing.connections[0].src_path = "unowned-opaque-port".into();
        let error = fabric_to_observed(&missing, Evidence::synthetic_now("test")).unwrap_err();
        assert!(
            error.to_string().contains("no exact PortDef owner"),
            "{error}"
        );

        let mut reused = make_fabric(vec![
            ("dc/sw0/p0", "dc/node0/nic0"),
            ("dc/sw0/p1", "dc/node1/nic0"),
        ]);
        reused.connections[1].src_path = reused.connections[0].src_path.clone();
        let error = fabric_to_observed(&reused, Evidence::synthetic_now("test")).unwrap_err();
        assert!(error.to_string().contains("is reused"), "{error}");
    }

    #[test]
    fn fabric_projection_uses_only_unique_exact_connector_evidence() {
        let mut fabric = make_fabric(vec![("dc/sw0/p0", "dc/node0/nic0")]);
        for connector in &mut fabric.connectors {
            connector.connector_type = "Cs".into();
        }
        let observed = fabric_to_observed(&fabric, Evidence::synthetic_now("test"))
            .expect("unique connector evidence");
        assert_eq!(observed.links[0].connector_type.as_deref(), Some("Cs"));

        fabric.connectors[1].connector_type = "LcDuplex".into();
        let error = fabric_to_observed(&fabric, Evidence::synthetic_now("test")).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("conflicting endpoint connector types"),
            "{error}"
        );

        fabric.connectors[1].connector_type = "Cs".into();
        fabric.connectors[1].medium = Some(CableMedium::Copper);
        let error = fabric_to_observed(&fabric, Evidence::synthetic_now("test")).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("contradictory connector/cable medium evidence"),
            "{error}"
        );
    }

    #[test]
    fn desired_import_inference_and_synthetic_provenance_are_distinct() {
        assert_eq!(Evidence::desired_now("desired").kind, EvidenceKind::Desired);
        assert_eq!(Evidence::import_now("import").kind, EvidenceKind::Import);
        assert_eq!(
            Evidence::synthetic_now("chaos").kind,
            EvidenceKind::Synthetic
        );
        assert_eq!(
            Evidence::inference_now("inference", 0.5).kind,
            EvidenceKind::Inference
        );
    }

    #[test]
    fn test_observed_to_fabric_preserves_medium() {
        let evidence = Evidence::import_now("test");
        let observed = ObservedTopology {
            name: "medium-test".into(),
            gathered_at: Utc::now(),
            devices: vec![
                ObservedDevice {
                    path: "sw0".into(),
                    device_type: ObservedDeviceType::Switch,
                    tier: Some("leaf".into()),
                    evidence: evidence.clone(),
                    ports_seen: vec![],
                },
                ObservedDevice {
                    path: "node0".into(),
                    device_type: ObservedDeviceType::Compute,
                    tier: Some("compute".into()),
                    evidence: evidence.clone(),
                    ports_seen: vec![],
                },
                ObservedDevice {
                    path: "gpu0".into(),
                    device_type: ObservedDeviceType::Gpu,
                    tier: Some("gpu".into()),
                    evidence: evidence.clone(),
                    ports_seen: vec![],
                },
                ObservedDevice {
                    path: "nvsw0".into(),
                    device_type: ObservedDeviceType::NvSwitch,
                    tier: Some("nvswitch".into()),
                    evidence: evidence.clone(),
                    ports_seen: vec![],
                },
                ObservedDevice {
                    path: "node1".into(),
                    device_type: ObservedDeviceType::Compute,
                    tier: Some("compute".into()),
                    evidence: evidence.clone(),
                    ports_seen: vec![],
                },
            ],
            links: vec![
                ObservedLink {
                    src_device: "sw0".into(),
                    src_port: "port-id:sw0:p0".into(),
                    dst_device: "node0".into(),
                    dst_port: "port-id:node0:nic0".into(),
                    cable_id: Some("CAB-001".into()),
                    connector_type: Some("Mpo12".into()),
                    medium: None,
                    length_m: Some(3.0),
                    evidence: evidence.clone(),
                },
                ObservedLink {
                    src_device: "gpu0".into(),
                    src_port: "port-id:gpu0:lane0".into(),
                    dst_device: "nvsw0".into(),
                    dst_port: "port-id:nvsw0:lane0".into(),
                    cable_id: Some("NVL-001".into()),
                    connector_type: Some("CopperNvlink".into()),
                    medium: None,
                    length_m: Some(1.0),
                    evidence: evidence.clone(),
                },
                ObservedLink {
                    src_device: "sw0".into(),
                    src_port: "port-id:sw0:p1".into(),
                    dst_device: "node1".into(),
                    dst_port: "port-id:node1:nic0".into(),
                    cable_id: Some("DAC-001".into()),
                    connector_type: Some("CopperDac".into()),
                    medium: None,
                    length_m: Some(2.0),
                    evidence,
                },
            ],
        };

        let fabric = observed_to_fabric_def(&observed).expect("complete observation");
        assert_eq!(fabric.connections.len(), 3);

        let fiber = fabric
            .connections
            .iter()
            .find(|c| c.cable_name.as_deref() == Some("CAB-001"))
            .unwrap();
        assert_eq!(fiber.medium, fabric_model::CableMedium::Fiber);
        assert_eq!(fiber.positions, 12);

        let nvlink = fabric
            .connections
            .iter()
            .find(|c| c.cable_name.as_deref() == Some("NVL-001"))
            .unwrap();
        assert_eq!(nvlink.medium, fabric_model::CableMedium::Copper);
        assert_eq!(
            nvlink.positions, 1,
            "the CopperNvlink label has exact 1-strand copper geometry"
        );

        let dac = fabric
            .connections
            .iter()
            .find(|c| c.cable_name.as_deref() == Some("DAC-001"))
            .unwrap();
        assert_eq!(dac.medium, fabric_model::CableMedium::Copper);
        assert_eq!(
            dac.positions, 1,
            "the CopperDac label has exact 1-strand copper geometry"
        );
    }

    /// RT-ARCH-756: refreshing exactly the touched keys reproduces
    /// `reconcile_at` after every edit and on every quiet tick, including
    /// stale transitions and advancing stale day counts, for both scopes.
    #[test]
    fn incremental_reconcile_matches_reconcile_at() {
        let mut desired = make_link_scope_fabric();
        for i in 0..6 {
            add_test_connection(
                &mut desired,
                &format!("dc/leaf{}/p{i}", i % 2),
                &format!("dc/spine/p{i}"),
                &format!("UP-{i}"),
                CableMedium::Fiber,
            );
        }
        // A duplicated desired key.
        add_test_connection(
            &mut desired,
            "dc/leaf0/p0",
            "dc/spine/p0",
            "UP-0-twin",
            CableMedium::Fiber,
        );
        let ports: Vec<String> = desired
            .connections
            .iter()
            .flat_map(|c| [c.src_path.clone(), c.dst_path.clone()])
            .chain(["dc/gpu0/nvlink_p1".to_string(), "dc/nvsw0/p1".to_string()])
            .collect();
        let start = DateTime::<Utc>::UNIX_EPOCH;
        let evidence = |at: DateTime<Utc>| Evidence {
            source: "t".into(),
            kind: EvidenceKind::Import,
            last_seen: at,
            confidence: 1.0,
        };
        let link = |a: &str, b: &str, length_m: f64, at: DateTime<Utc>| ObservedLink {
            src_device: a
                .rsplit_once('/')
                .map_or(a, |(device, _)| device)
                .to_string(),
            src_port: a.to_string(),
            dst_device: b
                .rsplit_once('/')
                .map_or(b, |(device, _)| device)
                .to_string(),
            dst_port: b.to_string(),
            cable_id: None,
            connector_type: None,
            medium: Some(CableMedium::Fiber),
            length_m: Some(length_m),
            evidence: evidence(at),
        };
        // splitmix64: deterministic edits without a rand dependency.
        let mut seed = 756u64;
        let mut next = move |bound: u64| {
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            (z ^ (z >> 31)) % bound
        };
        let options = ReconcileOptions {
            lens: Lens::Mixed,
            stale_days: 1,
        };
        for scope in [ReconcileLinkScope::ExternalOnly, ReconcileLinkScope::All] {
            let mut observed = ObservedTopology {
                name: "incremental".into(),
                gathered_at: start,
                devices: Vec::new(),
                links: desired
                    .connections
                    .iter()
                    .map(|c| link(&c.src_path, &c.dst_path, 1.0, start))
                    .collect(),
            };
            let mut as_of = start;
            let mut incremental =
                IncrementalReconcile::new(&desired, &observed, &options, scope, as_of);
            assert_eq!(
                incremental.plan(as_of),
                reconcile_at(&desired, &observed, &options, scope, as_of)
            );
            let mut stale_seen = 0;
            for step in 0..600 {
                as_of += chrono::Duration::hours(next(20) as i64);
                let mut touched = BTreeSet::new();
                for _ in 0..next(3) {
                    match next(4) {
                        0 if !observed.links.is_empty() => {
                            let removed = observed
                                .links
                                .remove(next(observed.links.len() as u64) as usize);
                            touched.insert(removed.canonical_key());
                        }
                        1 => {
                            let c = &desired.connections
                                [next(desired.connections.len() as u64) as usize];
                            let added = link(&c.dst_path, &c.src_path, 1.0, as_of);
                            touched.insert(added.canonical_key());
                            observed.links.push(added);
                        }
                        2 if !observed.links.is_empty() => {
                            let index = next(observed.links.len() as u64) as usize;
                            let edited = &mut observed.links[index];
                            edited.length_m = Some([1.0, 2.5][next(2) as usize]);
                            edited.evidence = evidence(as_of);
                            touched.insert(edited.canonical_key());
                        }
                        _ => {
                            let a = &ports[next(ports.len() as u64) as usize];
                            let b = &ports[next(ports.len() as u64) as usize];
                            if a != b {
                                let added = link(a, b, 1.0, as_of);
                                touched.insert(added.canonical_key());
                                observed.links.push(added);
                            }
                        }
                    }
                }
                incremental.refresh(&observed, &touched, as_of);
                let full = reconcile_at(&desired, &observed, &options, scope, as_of);
                stale_seen += full.summary.stale;
                assert_eq!(incremental.plan(as_of), full, "{scope:?} step {step}");
            }
            assert!(stale_seen > 0, "the walk must reach stale links");
        }
    }
}
