//! Chaos mutations of an observed topology.
//!
//! Every target resolves against persisted design facts ([`DesignInventory`]).
//! Degraded values are a chaos simulation assumption, not a hardware fact: a
//! degradation only re-uses a connector type or length the design itself
//! uses for the cable's medium (and connector type), and otherwise scales the
//! cable's own length by a factor in
//! `DEGRADED_LENGTH_PERCENT_MIN..=DEGRADED_LENGTH_PERCENT_MAX` percent, in whole
//! centimetres. A link without a medium or length is never degraded.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::{DateTime, Utc};
use fabric_model::schema::NodeKind;
use fabric_model::{CableMedium, ComputeDef, FabricDef, PartSpec, SwitchDef};
use fabric_reconcile::{
    Evidence, EvidenceKind, ObservedDeviceType, ObservedLink, ObservedTopology,
};
use rand::Rng;

use crate::events::{BundleDamageSeverity, ChaosEvent, DegradationType};

fn operational_link_indices(
    observed: &ObservedTopology,
    inventory: &DesignInventory,
) -> Vec<usize> {
    let external = observed
        .links
        .iter()
        .enumerate()
        .filter(|(_, link)| !inventory.is_nvlink_link(link))
        .map(|(idx, _)| idx)
        .collect::<Vec<_>>();

    if external.is_empty() {
        (0..observed.links.len()).collect()
    } else {
        external
    }
}

/// Draw one operational link: every link that is not declared NVLink, or
/// every link when the design has only NVLink links. Generated faults and
/// botched-repair damage both draw through this chooser.
pub fn choose_operational_link_index(
    observed: &ObservedTopology,
    inventory: &DesignInventory,
    rng: &mut impl Rng,
) -> Option<usize> {
    let indices = operational_link_indices(observed, inventory);
    if indices.is_empty() {
        None
    } else {
        Some(indices[rng.gen_range(0..indices.len())])
    }
}

/// Persisted design facts every chaos event resolves its targets against.
///
/// The reconciler's observed link rows intentionally stay small, so the chaos
/// engine builds this inventory from the desired `FabricDef` and passes it into
/// the mutator. Transceiver events flap only declared transceivers (with their
/// vendor/form-factor context), bundle damage groups links only by declared
/// bundle identity, and wrong-cable events re-plug only into declared spare
/// PortDefs. No identity, bundle or port is ever reconstructed from names.
#[derive(Debug, Clone, Default)]
pub struct DesignInventory {
    devices: HashMap<String, TransceiverDeviceProfile>,
    ports: HashMap<(String, String), TransceiverEndpointProfile>,
    /// Persisted bundle membership (`ConnectionDef::bundle_name`), as exact
    /// PortDef endpoint pairs of each member connection. Bundle damage groups
    /// links only by this declared identity, never by cable-name prefixes.
    bundles: BTreeMap<String, Vec<(String, String)>>,
    /// Per device, in PortDef order, the fabric PortDefs that no desired
    /// connection terminates on: the only ports a wrong cable may occupy.
    spare_ports: BTreeMap<String, Vec<String>>,
    /// Declared NVLink terminals (`FabricDef::nvlink_port_paths`). A link
    /// whose two ends are both terminals is internal NVLink; medium and
    /// connector labels never decide this.
    nvlink_ports: HashSet<String>,
    /// Per cable medium, the sorted distinct connector types of the design's
    /// links, in the design's exact spelling.
    medium_connectors: HashMap<CableMedium, BTreeSet<String>>,
    /// Distinct whole-centimetre lengths of the design's links per (medium,
    /// connector type); the `None` connector key holds every length the
    /// medium uses.
    design_lengths_cm: HashMap<(CableMedium, Option<String>), BTreeSet<u32>>,
}

/// Fallback degradation range, in percent of the cable's own length, when
/// the design offers no other connector type or length for the cable. A chaos
/// simulation assumption, not a hardware fact.
pub const DEGRADED_LENGTH_PERCENT_MIN: u32 = 50;
pub const DEGRADED_LENGTH_PERCENT_MAX: u32 = 150;

#[derive(Debug, Clone)]
struct TransceiverDeviceProfile {
    device_type: String,
    device_part_number: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TransceiverEndpointProfile {
    pub transceiver_id: Option<String>,
    pub device_type: Option<String>,
    pub transceiver_form_factor: Option<String>,
    pub connector_type: Option<String>,
    pub device_part_number: Option<String>,
    pub transceiver_part_number: Option<String>,
}

impl DesignInventory {
    pub fn from_fabric(fabric: &FabricDef) -> anyhow::Result<Self> {
        let mut inventory = Self {
            nvlink_ports: fabric.nvlink_port_path_iter().map(str::to_string).collect(),
            ..Self::default()
        };
        let designed: BTreeSet<&str> = fabric
            .connections
            .iter()
            .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
            .collect();
        let mut add_spares = |device: &str, ports: &[fabric_model::PortDef]| {
            let spares: Vec<String> = ports
                .iter()
                .filter(|port| !designed.contains(port.path.as_str()))
                .map(|port| port.path.clone())
                .collect();
            if !spares.is_empty() {
                inventory
                    .spare_ports
                    .entry(device.to_string())
                    .or_default()
                    .extend(spares);
            }
        };
        for sw in fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|g| g.switches.iter()))
        {
            add_spares(&sw.path, &sw.ports);
        }
        for compute in fabric
            .computes
            .iter()
            .chain(fabric.groups.iter().flat_map(|g| g.computes.iter()))
        {
            add_spares(&compute.path, &compute.ports);
        }
        for connection in &fabric.connections {
            if let Some(bundle) = connection.bundle_name.as_deref() {
                if bundle.trim().is_empty() {
                    anyhow::bail!(
                        "connection '{}' declares an empty bundle identity",
                        connection.canonical_cable_identity()
                    );
                }
                inventory
                    .bundles
                    .entry(bundle.to_string())
                    .or_default()
                    .push((connection.src_path.clone(), connection.dst_path.clone()));
            }
        }

        let auxiliary = |sw: &SwitchDef| fabric.auxiliary_switch_kinds.get(&sw.path).cloned();
        for sw in &fabric.switches {
            inventory.insert_switch(sw, auxiliary(sw))?;
        }
        for compute in &fabric.computes {
            inventory.insert_compute(compute)?;
        }
        for group in &fabric.groups {
            for sw in &group.switches {
                inventory.insert_switch(sw, auxiliary(sw))?;
            }
            for compute in &group.computes {
                inventory.insert_compute(compute)?;
            }
        }

        for transceiver in &fabric.transceivers {
            if transceiver.id.trim().is_empty() {
                anyhow::bail!("transceiver identity must not be empty");
            }
            if transceiver.bind_port.trim().is_empty() {
                anyhow::bail!(
                    "transceiver '{}' has an empty exact bind_port identity",
                    transceiver.id
                );
            }
            if !transceiver.connector_types.is_empty()
                && transceiver.connector_types.len() != transceiver.connector_ids.len()
            {
                anyhow::bail!(
                    "transceiver '{}' has {} connector IDs but {} connector types",
                    transceiver.id,
                    transceiver.connector_ids.len(),
                    transceiver.connector_types.len()
                );
            }

            let device = match transceiver.device_path.as_deref() {
                Some(path) if path.trim().is_empty() => {
                    anyhow::bail!("transceiver '{}' has an empty device_path", transceiver.id)
                }
                Some(path) => path,
                None => fabric
                    .port_owner_path(&transceiver.bind_port)
                    .map_err(anyhow::Error::msg)?
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "transceiver '{}' bind_port '{}' has no exact PortDef owner and no explicit device_path",
                            transceiver.id,
                            transceiver.bind_port
                        )
                    })?,
            };
            let device_profile = inventory.devices.get(device).cloned().ok_or_else(|| {
                anyhow::anyhow!(
                    "transceiver '{}' references missing exact device '{}'",
                    transceiver.id,
                    device
                )
            })?;
            if let Some(owner) = fabric
                .port_owner_path(&transceiver.bind_port)
                .map_err(anyhow::Error::msg)?
            {
                if owner != device {
                    anyhow::bail!(
                        "transceiver '{}' device_path '{}' contradicts bind_port '{}' owner '{}'",
                        transceiver.id,
                        device,
                        transceiver.bind_port,
                        owner
                    );
                }
            }

            let transceiver_part_number = transceiver
                .part
                .as_ref()
                .map(|part| part.part_number.clone());
            let mut declared_endpoints = HashSet::new();
            for (face_index, endpoint_ref) in transceiver.connector_ids.iter().enumerate() {
                if endpoint_ref.trim().is_empty() {
                    anyhow::bail!(
                        "transceiver '{}' has an empty connector endpoint identity",
                        transceiver.id
                    );
                }
                if !declared_endpoints.insert(endpoint_ref.as_str()) {
                    anyhow::bail!(
                        "transceiver '{}' repeats exact connector endpoint '{}'",
                        transceiver.id,
                        endpoint_ref
                    );
                }
                inventory.insert_transceiver_endpoint(
                    device,
                    endpoint_ref,
                    transceiver,
                    transceiver
                        .connector_types
                        .get(face_index)
                        .map(String::as_str),
                    &device_profile,
                    transceiver_part_number.as_deref(),
                )?;
            }
            if declared_endpoints.insert(&transceiver.bind_port) {
                inventory.insert_transceiver_endpoint(
                    device,
                    &transceiver.bind_port,
                    transceiver,
                    None,
                    &device_profile,
                    transceiver_part_number.as_deref(),
                )?;
            }
        }

        Ok(inventory)
    }

    fn insert_transceiver_endpoint(
        &mut self,
        device: &str,
        port: &str,
        transceiver: &fabric_model::TransceiverDef,
        connector_type: Option<&str>,
        device_profile: &TransceiverDeviceProfile,
        transceiver_part_number: Option<&str>,
    ) -> anyhow::Result<()> {
        let key = (device.to_string(), port.to_string());
        let profile = TransceiverEndpointProfile {
            transceiver_id: Some(transceiver.id.clone()),
            device_type: Some(device_profile.device_type.clone()),
            transceiver_form_factor: transceiver.form_factor.clone(),
            connector_type: connector_type.map(str::to_string),
            device_part_number: device_profile.device_part_number.clone(),
            transceiver_part_number: transceiver_part_number.map(str::to_string),
        };
        if self.ports.insert(key, profile).is_some() {
            anyhow::bail!(
                "exact transceiver endpoint '{}'/ '{}' is declared by multiple transceivers",
                device,
                port
            );
        }
        Ok(())
    }

    /// Both ends are declared NVLink terminals.
    fn is_nvlink_link(&self, link: &ObservedLink) -> bool {
        self.nvlink_ports.contains(&link.src_port) && self.nvlink_ports.contains(&link.dst_port)
    }

    /// Device type from the switch's typed auxiliary kind; the tier label
    /// is a display name and never decides it.
    fn insert_switch(&mut self, sw: &SwitchDef, auxiliary: Option<NodeKind>) -> anyhow::Result<()> {
        let device_type = match auxiliary {
            None => "switch",
            Some(NodeKind::Gpu) => "gpu",
            Some(NodeKind::NvSwitch) => "nvswitch",
            Some(other) => anyhow::bail!(
                "switch '{}' declares auxiliary kind {other:?}; only Gpu and NvSwitch are auxiliary switch kinds",
                sw.path
            ),
        }
        .to_string();
        self.insert_device(&sw.path, device_type, sw.part.as_ref())
    }

    /// Record the connector types and whole-centimetre lengths of the
    /// design's links (`fabric_to_observed` of the desired fabric), the only
    /// values a degradation may use.
    pub fn with_design_links(mut self, links: &[ObservedLink]) -> Self {
        for link in links {
            let Some(medium) = link.medium else {
                continue;
            };
            if let Some(connector) = &link.connector_type {
                self.medium_connectors
                    .entry(medium)
                    .or_default()
                    .insert(connector.clone());
            }
            let Some(length_cm) = link
                .length_m
                .and_then(fabric_model::numeric::positive_whole_centimeters)
            else {
                continue;
            };
            self.design_lengths_cm
                .entry((medium, None))
                .or_default()
                .insert(length_cm);
            if link.connector_type.is_some() {
                self.design_lengths_cm
                    .entry((medium, link.connector_type.clone()))
                    .or_default()
                    .insert(length_cm);
            }
        }
        self
    }

    fn insert_compute(&mut self, compute: &ComputeDef) -> anyhow::Result<()> {
        self.insert_device(&compute.path, "compute".to_string(), compute.part.as_ref())
    }

    fn insert_device(
        &mut self,
        path: &str,
        device_type: String,
        part: Option<&PartSpec>,
    ) -> anyhow::Result<()> {
        if path.is_empty() {
            anyhow::bail!("transceiver inventory device identity must not be empty");
        }
        let device_part_number = part.map(|p| p.part_number.clone());
        if self
            .devices
            .insert(
                path.to_string(),
                TransceiverDeviceProfile {
                    device_type,
                    device_part_number,
                },
            )
            .is_some()
        {
            anyhow::bail!("duplicate exact transceiver inventory device '{path}'");
        }
        Ok(())
    }

    /// Spare PortDefs of `device` that no observed link currently occupies.
    fn free_ports(&self, device: &str, occupied: &HashSet<&str>) -> Vec<String> {
        self.spare_ports
            .get(device)
            .map(|ports| {
                ports
                    .iter()
                    .filter(|port| !occupied.contains(port.as_str()))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn endpoint_profile(
        &self,
        device: &str,
        port: &str,
        connector_type: Option<&str>,
    ) -> Option<TransceiverEndpointProfile> {
        if let Some(profile) = self.ports.get(&(device.to_string(), port.to_string())) {
            let mut profile = profile.clone();
            if profile.connector_type.is_none() {
                profile.connector_type = connector_type.map(str::to_string);
            }
            return Some(profile);
        }

        let device_profile = self.devices.get(device)?;

        Some(TransceiverEndpointProfile {
            transceiver_id: None,
            device_type: Some(device_profile.device_type.clone()),
            transceiver_form_factor: None,
            connector_type: connector_type.map(str::to_string),
            device_part_number: device_profile.device_part_number.clone(),
            transceiver_part_number: None,
        })
    }
}

struct TransceiverEndpoint {
    transceiver_id: Option<String>,
    device: String,
    port: String,
    peer_device: String,
    peer_port: String,
    device_type: Option<String>,
    transceiver_form_factor: Option<String>,
    connector_type: Option<String>,
    device_part_number: Option<String>,
    transceiver_part_number: Option<String>,
}

fn observed_device_types(observed: &ObservedTopology) -> HashMap<String, ObservedDeviceType> {
    observed
        .devices
        .iter()
        .map(|device| (device.path.clone(), device.device_type))
        .collect()
}

fn is_transceiver_capable_device_type(device_type: ObservedDeviceType) -> bool {
    matches!(
        device_type,
        ObservedDeviceType::Switch
            | ObservedDeviceType::Compute
            | ObservedDeviceType::Gpu
            | ObservedDeviceType::NvSwitch
    )
}

fn device_type_label(device_type: ObservedDeviceType) -> &'static str {
    match device_type {
        ObservedDeviceType::Switch => "switch",
        ObservedDeviceType::Compute => "compute",
        ObservedDeviceType::PatchPanel => "patch-panel",
        ObservedDeviceType::Gpu => "gpu",
        ObservedDeviceType::NvSwitch => "nvswitch",
        ObservedDeviceType::Unknown => "unknown",
    }
}

fn candidate_for_endpoint(
    link: &ObservedLink,
    device: &str,
    port: &str,
    peer_device: &str,
    peer_port: &str,
    device_types: &HashMap<String, ObservedDeviceType>,
    inventory: &DesignInventory,
) -> Option<TransceiverEndpoint> {
    let observed_type = device_types.get(device).copied();
    let observed_capable = observed_type.is_some_and(is_transceiver_capable_device_type);
    let inventory_profile =
        inventory.endpoint_profile(device, port, link.connector_type.as_deref());

    if !observed_capable && inventory_profile.is_none() {
        return None;
    }

    let device_type = inventory_profile
        .as_ref()
        .and_then(|profile| profile.device_type.clone())
        .or_else(|| observed_type.map(device_type_label).map(str::to_string));

    Some(TransceiverEndpoint {
        transceiver_id: inventory_profile
            .as_ref()
            .and_then(|profile| profile.transceiver_id.clone()),
        device: device.to_string(),
        port: port.to_string(),
        peer_device: peer_device.to_string(),
        peer_port: peer_port.to_string(),
        device_type,
        transceiver_form_factor: inventory_profile
            .as_ref()
            .and_then(|profile| profile.transceiver_form_factor.clone()),
        connector_type: inventory_profile
            .as_ref()
            .and_then(|profile| profile.connector_type.clone())
            .or_else(|| link.connector_type.clone()),
        device_part_number: inventory_profile
            .as_ref()
            .and_then(|profile| profile.device_part_number.clone()),
        transceiver_part_number: inventory_profile
            .as_ref()
            .and_then(|profile| profile.transceiver_part_number.clone()),
    })
}

fn transceiver_endpoint_candidates(
    observed: &ObservedTopology,
    inventory: &DesignInventory,
) -> Vec<(usize, TransceiverEndpoint)> {
    let device_types = observed_device_types(observed);
    operational_link_indices(observed, inventory)
        .into_iter()
        .flat_map(|idx| {
            let link = &observed.links[idx];
            [
                candidate_for_endpoint(
                    link,
                    &link.src_device,
                    &link.src_port,
                    &link.dst_device,
                    &link.dst_port,
                    &device_types,
                    inventory,
                ),
                candidate_for_endpoint(
                    link,
                    &link.dst_device,
                    &link.dst_port,
                    &link.src_device,
                    &link.src_port,
                    &device_types,
                    inventory,
                ),
            ]
            .into_iter()
            .flatten()
            .map(move |endpoint| (idx, endpoint))
        })
        .collect()
}

fn choose_transceiver_target(
    observed: &ObservedTopology,
    inventory: &DesignInventory,
    rng: &mut impl Rng,
) -> Option<(usize, TransceiverEndpoint)> {
    // Flap only transceivers the GraphIR declares; never synthesize an
    // identity for an undeclared one.
    let mut candidates = transceiver_endpoint_candidates(observed, inventory);
    candidates.retain(|(_, endpoint)| endpoint.transceiver_id.is_some());
    if candidates.is_empty() {
        return None;
    }
    let idx = rng.gen_range(0..candidates.len());
    candidates.into_iter().nth(idx)
}

/// Persisted bundles with at least one present operational member link, in
/// bundle-identity order, each with the observed indices of its members.
fn persisted_bundle_candidates(
    observed: &ObservedTopology,
    inventory: &DesignInventory,
) -> Vec<(String, Vec<usize>)> {
    inventory
        .bundles
        .iter()
        .filter_map(|(bundle, members)| {
            let indices: Vec<usize> = observed
                .links
                .iter()
                .enumerate()
                .filter(|(_, link)| !inventory.is_nvlink_link(link))
                .filter(|(_, link)| {
                    members.iter().any(|(src, dst)| {
                        (link.src_port == *src && link.dst_port == *dst)
                            || (link.src_port == *dst && link.dst_port == *src)
                    })
                })
                .map(|(index, _)| index)
                .collect();
            (!indices.is_empty()).then(|| (bundle.clone(), indices))
        })
        .collect()
}

/// The medium-consistent changes one link admits (see the module doc).
struct DegradationOptions {
    /// Other connector types the design uses for the link's medium.
    connectors: Vec<String>,
    lengths: LengthOptions,
}

enum LengthOptions {
    /// Other lengths the design uses for the link's medium and connector.
    Design(Vec<u32>),
    /// Scale the link's own length: `lo..=hi` cm, excluding `own`.
    Scaled {
        own: u32,
        lo: u32,
        hi: u32,
    },
    None,
}

impl DegradationOptions {
    fn draw(&self, rng: &mut impl Rng) -> DegradationType {
        let has_length = !matches!(self.lengths, LengthOptions::None);
        if !self.connectors.is_empty() && (!has_length || rng.gen_bool(0.5)) {
            let connector = &self.connectors[rng.gen_range(0..self.connectors.len())];
            return DegradationType::ConnectorChanged {
                new_connector: connector.clone(),
            };
        }
        let cm = match &self.lengths {
            LengthOptions::Design(lengths) => lengths[rng.gen_range(0..lengths.len())],
            LengthOptions::Scaled { own, lo, hi } => {
                // One value of lo..=hi other than `own` (lo <= own <= hi).
                let value = rng.gen_range(*lo..*hi);
                if value >= *own {
                    value + 1
                } else {
                    value
                }
            }
            LengthOptions::None => unreachable!("a candidate has a connector or a length change"),
        };
        DegradationType::LengthChanged {
            new_length_m: f64::from(cm) / 100.0,
        }
    }
}

impl DesignInventory {
    /// The changes `link` admits, or `None` when it admits none: no medium,
    /// no whole-centimetre length, or neither a design alternative nor a
    /// scaled length.
    fn degradation_options(&self, link: &ObservedLink) -> Option<DegradationOptions> {
        let medium = link.medium?;
        let own = link
            .length_m
            .and_then(fabric_model::numeric::positive_whole_centimeters)?;
        let connectors: Vec<String> = match &link.connector_type {
            Some(current) => self
                .medium_connectors
                .get(&medium)
                .into_iter()
                .flatten()
                .filter(|connector| *connector != current)
                .cloned()
                .collect(),
            None => Vec::new(),
        };
        let design: Vec<u32> = self
            .design_lengths_cm
            .get(&(medium, link.connector_type.clone()))
            .into_iter()
            .flatten()
            .copied()
            .filter(|&cm| cm != own)
            .collect();
        let lengths = if !design.is_empty() {
            LengthOptions::Design(design)
        } else if connectors.is_empty() {
            let lo = (u64::from(own) * u64::from(DEGRADED_LENGTH_PERCENT_MIN))
                .div_ceil(100)
                .max(1);
            let hi = u64::from(own) * u64::from(DEGRADED_LENGTH_PERCENT_MAX) / 100;
            match (u32::try_from(lo), u32::try_from(hi)) {
                (Ok(lo), Ok(hi)) if lo < hi => LengthOptions::Scaled { own, lo, hi },
                _ => LengthOptions::None,
            }
        } else {
            LengthOptions::None
        };
        if connectors.is_empty() && matches!(lengths, LengthOptions::None) {
            return None;
        }
        Some(DegradationOptions {
            connectors,
            lengths,
        })
    }
}

/// Remove the given observed links (all, or a random subset for partial damage).
fn damage_links(
    observed: &mut ObservedTopology,
    indices: Vec<usize>,
    severity: BundleDamageSeverity,
    rng: &mut impl Rng,
) -> Vec<(usize, ObservedLink)> {
    let mut to_remove: Vec<usize> = match severity {
        BundleDamageSeverity::Total => indices,
        BundleDamageSeverity::Partial => {
            indices.into_iter().filter(|_| rng.gen_bool(0.5)).collect()
        }
    };
    to_remove.sort_unstable();
    to_remove
        .iter()
        .rev()
        .map(|&index| (index, observed.links.remove(index)))
        .collect()
}

/// Remove a link by index from the observed topology.
/// Returns the removed link for later restoration.
pub fn remove_link(observed: &mut ObservedTopology, index: usize) -> Option<ObservedLink> {
    if index < observed.links.len() {
        Some(observed.links.remove(index))
    } else {
        None
    }
}

/// Degrade a link's attributes in-place.
pub fn degrade_link(
    observed: &mut ObservedTopology,
    index: usize,
    degradation: &DegradationType,
    now: DateTime<Utc>,
) {
    if let Some(link) = observed.links.get_mut(index) {
        match degradation {
            DegradationType::LengthChanged { new_length_m } => {
                link.length_m = Some(*new_length_m);
            }
            DegradationType::ConnectorChanged { new_connector } => {
                link.connector_type = Some(new_connector.clone());
            }
        }
        link.evidence = Evidence {
            source: "chaos-sim".into(),
            kind: EvidenceKind::Synthetic,
            last_seen: now,
            confidence: 0.9,
        };
    }
}

/// Remove a link and add a new one going to wrong endpoints.
/// Returns the removed original link for later restoration.
pub fn swap_link(
    observed: &mut ObservedTopology,
    now: DateTime<Utc>,
    index: usize,
    wrong_src_device: &str,
    wrong_src_port: &str,
    wrong_dst_device: &str,
    wrong_dst_port: &str,
) -> Option<ObservedLink> {
    let original = remove_link(observed, index)?;

    let wrong_link = ObservedLink {
        src_device: wrong_src_device.to_string(),
        src_port: wrong_src_port.to_string(),
        dst_device: wrong_dst_device.to_string(),
        dst_port: wrong_dst_port.to_string(),
        cable_id: original.cable_id.clone(),
        connector_type: original.connector_type.clone(),
        medium: original.medium,
        length_m: original.length_m,
        evidence: Evidence {
            source: "chaos-sim".into(),
            kind: EvidenceKind::Synthetic,
            last_seen: now,
            confidence: 0.9,
        },
    };
    observed.links.push(wrong_link);

    Some(original)
}

/// Restore a previously removed link back into the observed topology.
pub fn restore_link(observed: &mut ObservedTopology, link: ObservedLink, now: DateTime<Utc>) {
    // Update evidence to reflect fresh observation
    let mut restored = link;
    restored.evidence = Evidence {
        source: "technician-repair".into(),
        kind: EvidenceKind::Manual,
        last_seen: now,
        confidence: 1.0,
    };
    observed.links.push(restored);
}

/// Remove a wrong-cable link that was injected during a swap.
/// Finds and removes the link matching the wrong endpoints.
pub fn remove_wrong_link(
    observed: &mut ObservedTopology,
    wrong_src_device: &str,
    wrong_src_port: &str,
    wrong_dst_device: &str,
    wrong_dst_port: &str,
) {
    observed.links.retain(|link| {
        !(link.src_device == wrong_src_device
            && link.src_port == wrong_src_port
            && link.dst_device == wrong_dst_device
            && link.dst_port == wrong_dst_port)
    });
}

/// Choose the wrong endpoints for re-plugging the link at `idx`: the devices of
/// another link, reversed, each on a spare PortDef that no observed link
/// occupies. `None` when the design has no such pair of free ports.
fn choose_wrong_endpoints(
    observed: &ObservedTopology,
    idx: usize,
    inventory: &DesignInventory,
    rng: &mut impl Rng,
) -> Option<(String, String, String, String)> {
    let operational = operational_link_indices(observed, inventory)
        .into_iter()
        .filter(|candidate| *candidate != idx)
        .collect::<Vec<_>>();
    let others = if operational.is_empty() {
        (0..observed.links.len())
            .filter(|candidate| *candidate != idx)
            .collect()
    } else {
        operational
    };
    let occupied: HashSet<&str> = observed
        .links
        .iter()
        .flat_map(|link| [link.src_port.as_str(), link.dst_port.as_str()])
        .collect();
    let candidates: Vec<(&str, Vec<String>, &str, Vec<String>)> = others
        .into_iter()
        .filter_map(|other| {
            let link = &observed.links[other];
            let src_device = link.dst_device.as_str();
            let dst_device = link.src_device.as_str();
            let src_free = inventory.free_ports(src_device, &occupied);
            let dst_free = inventory.free_ports(dst_device, &occupied);
            let distinct_pair = if src_device == dst_device {
                src_free.len() >= 2
            } else {
                !src_free.is_empty() && !dst_free.is_empty()
            };
            distinct_pair.then_some((src_device, src_free, dst_device, dst_free))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let (src_device, src_free, dst_device, dst_free) =
        &candidates[rng.gen_range(0..candidates.len())];
    let src_port = src_free[rng.gen_range(0..src_free.len())].clone();
    let dst_free: Vec<&String> = dst_free.iter().filter(|port| **port != src_port).collect();
    let dst_port = dst_free[rng.gen_range(0..dst_free.len())].clone();
    Some((
        src_device.to_string(),
        src_port,
        dst_device.to_string(),
        dst_port,
    ))
}

/// Generate a chaos event whose every target resolves against the persisted
/// design inventory. Returns (event, affected original links for repair), or
/// `None` when the design offers no valid target for `event_type`.
///
/// `now` is the simulated time stamped on synthetic evidence.
pub fn generate_event(
    observed: &mut ObservedTopology,
    event_type: crate::events::EventType,
    rng: &mut impl Rng,
    inventory: &DesignInventory,
    now: DateTime<Utc>,
) -> Option<(ChaosEvent, Vec<ObservedLink>)> {
    if observed.links.is_empty() {
        return None;
    }

    match event_type {
        crate::events::EventType::CableCut => {
            let idx = choose_operational_link_index(observed, inventory, rng)?;
            let original = remove_link(observed, idx)?;
            let event = ChaosEvent::CableCut { link_index: idx };
            Some((event, vec![original]))
        }
        crate::events::EventType::Degradation => {
            let candidates: Vec<(usize, DegradationOptions)> =
                operational_link_indices(observed, inventory)
                    .into_iter()
                    .filter_map(|idx| {
                        inventory
                            .degradation_options(&observed.links[idx])
                            .map(|options| (idx, options))
                    })
                    .collect();
            if candidates.is_empty() {
                return None;
            }
            let (idx, options) = &candidates[rng.gen_range(0..candidates.len())];
            let idx = *idx;
            let degradation = options.draw(rng);
            // Save the original before degradation for repair
            let original = observed.links[idx].clone();
            degrade_link(observed, idx, &degradation, now);
            let event = ChaosEvent::CableDegradation {
                link_index: idx,
                degradation,
            };
            Some((event, vec![original]))
        }
        crate::events::EventType::WrongCable => {
            if observed.links.len() < 2 {
                return None;
            }
            let idx = choose_operational_link_index(observed, inventory, rng)?;
            let (wrong_src_device, wrong_src_port, wrong_dst_device, wrong_dst_port) =
                choose_wrong_endpoints(observed, idx, inventory, rng)?;

            let original = swap_link(
                observed,
                now,
                idx,
                &wrong_src_device,
                &wrong_src_port,
                &wrong_dst_device,
                &wrong_dst_port,
            )?;
            let event = ChaosEvent::WrongCable {
                removed_link_index: idx,
                wrong_src_device,
                wrong_src_port,
                wrong_dst_device,
                wrong_dst_port,
            };
            Some((event, vec![original]))
        }
        crate::events::EventType::BundleDamage => {
            // Only persisted bundle identities group links.
            let bundles = persisted_bundle_candidates(observed, inventory);
            if bundles.is_empty() {
                let idx = choose_operational_link_index(observed, inventory, rng)?;
                let original = remove_link(observed, idx)?;
                let event = ChaosEvent::CableCut { link_index: idx };
                return Some((event, vec![original]));
            }
            let (bundle, members) = bundles[rng.gen_range(0..bundles.len())].clone();
            let severity = if rng.gen_bool(0.3) {
                BundleDamageSeverity::Total
            } else {
                BundleDamageSeverity::Partial
            };
            let removed = damage_links(observed, members, severity, rng);
            if removed.is_empty() {
                return None;
            }
            let affected_indices: Vec<usize> = removed.iter().map(|(i, _)| *i).collect();
            let originals: Vec<ObservedLink> = removed.into_iter().map(|(_, l)| l).collect();
            let event = ChaosEvent::BundleDamage {
                bundle_prefix: bundle,
                severity,
                affected_link_indices: affected_indices,
            };
            Some((event, originals))
        }
        crate::events::EventType::TransceiverFlap => {
            let (idx, endpoint) = choose_transceiver_target(observed, inventory, rng)?;
            let transceiver_id = endpoint.transceiver_id?;
            let original = remove_link(observed, idx)?;
            let event = ChaosEvent::TransceiverFlap {
                link_index: idx,
                transceiver_id,
                device: endpoint.device,
                port: endpoint.port,
                peer_device: endpoint.peer_device,
                peer_port: endpoint.peer_port,
                device_type: endpoint.device_type,
                transceiver_form_factor: endpoint.transceiver_form_factor,
                connector_type: endpoint.connector_type,
                device_part_number: endpoint.device_part_number,
                transceiver_part_number: endpoint.transceiver_part_number,
            };
            Some((event, vec![original]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    fn observed_link(cable_id: &str, connector_type: &str) -> ObservedLink {
        observed_link_between("src", "p0", "dst", "p1", cable_id, connector_type)
    }

    fn observed_link_between(
        src_device: &str,
        src_port: &str,
        dst_device: &str,
        dst_port: &str,
        cable_id: &str,
        connector_type: &str,
    ) -> ObservedLink {
        ObservedLink {
            src_device: src_device.to_string(),
            src_port: src_port.to_string(),
            dst_device: dst_device.to_string(),
            dst_port: dst_port.to_string(),
            cable_id: Some(cable_id.to_string()),
            connector_type: Some(connector_type.to_string()),
            medium: None,
            length_m: Some(1.0),
            evidence: Evidence {
                source: "test".to_string(),
                kind: EvidenceKind::Import,
                last_seen: Utc::now(),
                confidence: 1.0,
            },
        }
    }

    /// An NVLink link between distinct declared terminals, labeled like an
    /// ordinary fiber cable so only the declared role can exclude it.
    fn nvlink_link() -> ObservedLink {
        observed_link_between(
            "gpu",
            "gpu/nvlink0",
            "nvsw",
            "nvsw/p0",
            "nvlink.DC.HALL.ROW_0.RACK_0.0001",
            "Mpo12",
        )
    }

    fn nvlink_inventory() -> DesignInventory {
        DesignInventory {
            nvlink_ports: HashSet::from(["gpu/nvlink0".to_string(), "nvsw/p0".to_string()]),
            ..Default::default()
        }
    }

    fn observed_device(
        path: &str,
        device_type: ObservedDeviceType,
    ) -> fabric_reconcile::ObservedDevice {
        fabric_reconcile::ObservedDevice {
            path: path.to_string(),
            device_type,
            tier: None,
            evidence: Evidence {
                source: "test".to_string(),
                kind: EvidenceKind::Import,
                last_seen: Utc::now(),
                confidence: 1.0,
            },
            ports_seen: vec![],
        }
    }

    fn test_part(
        manufacturer: &str,
        part_number: &str,
        description: &str,
        tags: &[&str],
    ) -> PartSpec {
        PartSpec {
            manufacturer: manufacturer.to_string(),
            part_number: part_number.to_string(),
            sku: None,
            vendor: Some(manufacturer.to_string()),
            model: None,
            description: Some(description.to_string()),
            uom: "each".to_string(),
            qty: 1,
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            unit_price: None,
            currency: Some("USD".to_string()),
        }
    }

    #[test]
    fn operational_link_indices_prefer_external_fabric_links() {
        let observed = ObservedTopology {
            name: "test".to_string(),
            gathered_at: Utc::now(),
            devices: vec![],
            links: vec![
                nvlink_link(),
                observed_link("patch.src.DC.HALL.ROW_0.RACK_0.0002", "MPO-24"),
            ],
        };

        assert_eq!(
            operational_link_indices(&observed, &nvlink_inventory()),
            vec![1]
        );
    }

    #[test]
    fn generated_cable_cuts_prefer_external_fabric_links() {
        let mut observed = ObservedTopology {
            name: "test".to_string(),
            gathered_at: Utc::now(),
            devices: vec![],
            links: vec![
                nvlink_link(),
                observed_link("patch.src.DC.HALL.ROW_0.RACK_0.0002", "MPO-24"),
            ],
        };
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);

        let (_event, originals) = generate_event(
            &mut observed,
            crate::events::EventType::CableCut,
            &mut rng,
            &nvlink_inventory(),
            chrono::DateTime::UNIX_EPOCH,
        )
        .unwrap();

        assert_eq!(
            originals[0].cable_id.as_deref(),
            Some("patch.src.DC.HALL.ROW_0.RACK_0.0002")
        );
    }

    #[test]
    fn persisted_bundle_candidates_prefer_external_fabric_cables() {
        let observed = ObservedTopology {
            name: "test".to_string(),
            gathered_at: Utc::now(),
            devices: vec![],
            links: vec![
                nvlink_link(),
                observed_link("patch.src.DC.HALL.ROW_0.RACK_0.0002", "MPO-24"),
                observed_link("patch.src.DC.HALL.ROW_0.RACK_0.0003", "MPO-24"),
            ],
        };
        // The NVLink pair is a bundle member, so only its role excludes it.
        let inventory = DesignInventory {
            bundles: BTreeMap::from([(
                "tray-a".to_string(),
                vec![
                    ("p0".to_string(), "p1".to_string()),
                    ("gpu/nvlink0".to_string(), "nvsw/p0".to_string()),
                ],
            )]),
            ..nvlink_inventory()
        };

        assert_eq!(
            persisted_bundle_candidates(&observed, &inventory),
            vec![("tray-a".to_string(), vec![1, 2])]
        );
    }

    fn generated_cut_fabric() -> FabricDef {
        let port = |path: &str| fabric_model::PortDef {
            index: 0,
            path: path.to_string(),
            direction: fabric_model::PortDirection::Fabric,
        };
        let mut fabric = FabricDef::new("declared-nvlink-terminals");
        fabric.computes.push(ComputeDef {
            name: "gpu".to_string(),
            path: "dc/gpu".to_string(),
            num_nics: 1,
            ports: vec![port("dc/gpu/nic0")],
            num_nvlink_ports: 1,
            nvlink_ports: vec![port("dc/gpu/nvlink0")],
            ..Default::default()
        });
        for (name, tier, port_path) in [
            ("nvsw", "nvlink", "dc/nvsw/p0"),
            ("leaf", "leaf", "dc/leaf/p0"),
        ] {
            fabric.switches.push(SwitchDef {
                name: name.to_string(),
                path: format!("dc/{name}"),
                tier: tier.to_string(),
                num_ports: 1,
                ports: vec![port(port_path)],
                ..Default::default()
            });
        }
        fabric.auxiliary_switch_kinds.insert(
            "dc/nvsw".to_string(),
            fabric_model::schema::NodeKind::NvSwitch,
        );
        fabric
    }

    /// Exactly one link is operational, so the cut does not depend on the seed.
    #[test]
    fn generated_cable_cuts_classify_links_by_declared_nvlink_terminals() {
        let fabric = generated_cut_fabric();
        let mut nvlink = observed_link_between(
            "dc/gpu",
            "dc/gpu/nvlink0",
            "dc/nvsw",
            "dc/nvsw/p0",
            "NVL-0001",
            "Mpo12",
        );
        nvlink.medium = Some(fabric_model::CableMedium::Fiber);
        let mut dac = observed_link_between(
            "dc/gpu",
            "dc/gpu/nic0",
            "dc/leaf",
            "dc/leaf/p0",
            "DAC-0001",
            "CopperDac",
        );
        dac.medium = Some(fabric_model::CableMedium::Copper);
        let mut observed = ObservedTopology {
            name: "test".to_string(),
            gathered_at: Utc::now(),
            devices: vec![],
            links: vec![nvlink, dac],
        };

        let (_event, originals) = generate_event(
            &mut observed,
            crate::events::EventType::CableCut,
            &mut rand::rngs::StdRng::seed_from_u64(7),
            &DesignInventory::from_fabric(&fabric).unwrap(),
            chrono::DateTime::UNIX_EPOCH,
        )
        .unwrap();

        assert_eq!(originals[0].cable_id.as_deref(), Some("DAC-0001"));
        assert_eq!(observed.links.len(), 1);
        assert_eq!(observed.links[0].cable_id.as_deref(), Some("NVL-0001"));
    }

    #[test]
    fn operational_links_classify_by_declared_nvlink_terminals_not_medium_or_label() {
        let mut fiber_nvlink = nvlink_link();
        fiber_nvlink.medium = Some(fabric_model::CableMedium::Fiber);
        let mut labeled_copper = observed_link("DAC-0001", "CopperNvlink");
        labeled_copper.medium = Some(fabric_model::CableMedium::Copper);
        let half = observed_link_between("gpu", "gpu/nvlink0", "dst", "p2", "HALF-0001", "Mpo12");
        let observed = ObservedTopology {
            name: "test".to_string(),
            gathered_at: Utc::now(),
            devices: vec![],
            links: vec![fiber_nvlink, labeled_copper, half],
        };

        assert_eq!(
            operational_link_indices(&observed, &nvlink_inventory()),
            vec![1, 2]
        );
    }

    #[test]
    fn design_inventory_takes_nvlink_terminals_from_declared_ports() {
        let inventory = DesignInventory::from_fabric(&generated_cut_fabric()).unwrap();
        assert_eq!(
            inventory.nvlink_ports,
            HashSet::from(["dc/gpu/nvlink0".to_string(), "dc/nvsw/p0".to_string()])
        );
    }

    #[test]
    fn device_part_text_does_not_invent_transceiver_form_factor() {
        let switch_part = test_part(
            "Example",
            "SW-800G-64-OSFP",
            "64 x 800GbE OSFP switch",
            &["switch", "800g", "osfp"],
        );
        let mut fabric = FabricDef::new("no-inferred-optic");
        fabric.switches.push(SwitchDef {
            name: "sw0".to_string(),
            path: "rack.sw0".to_string(),
            tier: "spine".to_string(),
            num_ports: 64,
            part: Some(switch_part),
            ..Default::default()
        });

        let inventory = DesignInventory::from_fabric(&fabric).expect("device inventory is exact");
        let endpoint = inventory
            .endpoint_profile("rack.sw0", "p1", Some("Mpo8"))
            .expect("known device produces a target profile");

        assert_eq!(endpoint.transceiver_form_factor, None);
    }

    #[test]
    fn transceiver_inventory_resolves_opaque_port_identity_without_parsing() {
        let device = "rack/looks.like/a.port";
        let port = "opaque/device.part/ethernet:1/7";
        let mut fabric = FabricDef::new("exact-transceiver-owner");
        fabric.switches.push(SwitchDef {
            name: "sw0".into(),
            path: device.into(),
            tier: "spine".into(),
            num_ports: 1,
            ports: vec![fabric_model::PortDef {
                index: 0,
                path: port.into(),
                direction: fabric_model::PortDirection::Fabric,
            }],
            ..Default::default()
        });
        fabric.transceivers.push(fabric_model::TransceiverDef {
            id: "transceiver/opaque.id:7".into(),
            catalog_ref: None,
            form_factor: Some("OSFP".into()),
            capacity_bps: 800_000_000_000,
            bind_port: port.into(),
            connector_ids: vec![port.into()],
            connector_types: vec!["Mpo16".into()],
            connector_lane_ports: Vec::new(),
            device_path: None,
            port_index: Some(0),
            port_label: None,
            part: None,
        });

        let inventory = DesignInventory::from_fabric(&fabric)
            .expect("PortDef ownership resolves the exact opaque identity");
        let endpoint = inventory
            .endpoint_profile(device, port, None)
            .expect("exact device and port pair has a profile");

        assert_eq!(
            endpoint.transceiver_id.as_deref(),
            Some("transceiver/opaque.id:7")
        );
        assert_eq!(endpoint.connector_type.as_deref(), Some("Mpo16"));
    }

    #[test]
    fn transceiver_inventory_rejects_missing_exact_owner() {
        let mut fabric = FabricDef::new("missing-transceiver-owner");
        fabric.transceivers.push(fabric_model::TransceiverDef {
            id: "tx0".into(),
            catalog_ref: None,
            form_factor: Some("OSFP".into()),
            capacity_bps: 800_000_000_000,
            bind_port: "opaque.unowned/port:7".into(),
            connector_ids: vec!["opaque.unowned/port:7".into()],
            connector_types: vec!["Mpo16".into()],
            connector_lane_ports: Vec::new(),
            device_path: None,
            port_index: Some(0),
            port_label: None,
            part: None,
        });

        let error = DesignInventory::from_fabric(&fabric).unwrap_err();
        assert!(
            error.to_string().contains("no exact PortDef owner"),
            "{error}"
        );
    }

    #[test]
    fn generated_transceiver_flaps_prefer_external_fabric_links() {
        let mut observed = ObservedTopology {
            name: "test".to_string(),
            gathered_at: Utc::now(),
            devices: vec![],
            links: vec![
                nvlink_link(),
                observed_link("patch.src.DC.HALL.ROW_0.RACK_0.0002", "MPO-24"),
            ],
        };
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        let inventory = DesignInventory {
            ports: HashMap::from([
                (
                    ("dst".to_string(), "p1".to_string()),
                    TransceiverEndpointProfile {
                        transceiver_id: Some("dst.xcvr1".to_string()),
                        ..Default::default()
                    },
                ),
                (
                    ("nvsw".to_string(), "nvsw/p0".to_string()),
                    TransceiverEndpointProfile {
                        transceiver_id: Some("nvsw.xcvr0".to_string()),
                        ..Default::default()
                    },
                ),
            ]),
            ..nvlink_inventory()
        };

        let (event, originals) = generate_event(
            &mut observed,
            crate::events::EventType::TransceiverFlap,
            &mut rng,
            &inventory,
            chrono::DateTime::UNIX_EPOCH,
        )
        .unwrap();

        assert_eq!(
            originals[0].cable_id.as_deref(),
            Some("patch.src.DC.HALL.ROW_0.RACK_0.0002")
        );
        assert!(matches!(
            event,
            ChaosEvent::TransceiverFlap {
                ref transceiver_id,
                ..
            } if transceiver_id == "dst.xcvr1"
        ));
    }

    #[test]
    fn transceiver_flaps_target_active_device_ports_with_inventory() {
        let aria_part = test_part(
            "Aria Networks",
            "SW-800G-64-TH5-ACF",
            "64 x 800GbE OSFP 2RU data center switch",
            &["switch", "800g", "osfp", "aria"],
        );
        let mut fabric = FabricDef::new("aria-chaos-test");
        fabric.switches.push(SwitchDef {
            name: "aria_sw0".to_string(),
            path: "rack.aria_sw0".to_string(),
            tier: "spine".to_string(),
            num_ports: 64,
            part: Some(aria_part),
            ..Default::default()
        });
        fabric.transceivers.push(fabric_model::TransceiverDef {
            id: "rack.aria_sw0.xcvr1".to_string(),
            catalog_ref: Some("aria_800g_osfp".to_string()),
            form_factor: Some("OSFP".to_string()),
            capacity_bps: 800_000_000_000,
            bind_port: "rack.aria_sw0.p1".to_string(),
            connector_ids: vec!["rack.aria_sw0.p1".to_string()],
            connector_types: vec!["Mpo8".to_string()],
            connector_lane_ports: Vec::new(),
            device_path: Some("rack.aria_sw0".to_string()),
            port_index: Some(1),
            port_label: Some("2".to_string()),
            part: None,
        });
        let inventory = DesignInventory::from_fabric(&fabric).expect("explicit owner is exact");

        let mut observed = ObservedTopology {
            name: "test".to_string(),
            gathered_at: Utc::now(),
            devices: vec![
                observed_device("pp_a", ObservedDeviceType::PatchPanel),
                observed_device("pp_b", ObservedDeviceType::PatchPanel),
                observed_device("rack.aria_sw0", ObservedDeviceType::Switch),
            ],
            links: vec![
                observed_link_between("pp_a", "front0", "pp_b", "back0", "trunk-1", "Mpo8"),
                observed_link_between(
                    "pp_b",
                    "front1",
                    "rack.aria_sw0",
                    "rack.aria_sw0.p1",
                    "patch-1",
                    "Mpo8",
                ),
            ],
        };
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);

        let (event, originals) = generate_event(
            &mut observed,
            crate::events::EventType::TransceiverFlap,
            &mut rng,
            &inventory,
            chrono::DateTime::UNIX_EPOCH,
        )
        .unwrap();

        assert_eq!(originals[0].cable_id.as_deref(), Some("patch-1"));
        let ChaosEvent::TransceiverFlap {
            transceiver_id,
            device,
            peer_device,
            device_type,
            transceiver_form_factor,
            connector_type,
            device_part_number,
            ..
        } = event
        else {
            panic!("expected transceiver flap");
        };
        assert_eq!(device, "rack.aria_sw0");
        assert_eq!(transceiver_id, "rack.aria_sw0.xcvr1");
        assert_eq!(peer_device, "pp_b");
        assert_eq!(device_type.as_deref(), Some("switch"));
        assert_eq!(transceiver_form_factor.as_deref(), Some("OSFP"));
        assert_eq!(connector_type.as_deref(), Some("Mpo8"));
        assert_eq!(device_part_number.as_deref(), Some("SW-800G-64-TH5-ACF"));
    }

    #[test]
    fn transceiver_flaps_skip_patch_panel_only_links_when_devices_are_known() {
        let mut observed = ObservedTopology {
            name: "test".to_string(),
            gathered_at: Utc::now(),
            devices: vec![
                observed_device("pp_a", ObservedDeviceType::PatchPanel),
                observed_device("pp_b", ObservedDeviceType::PatchPanel),
            ],
            links: vec![observed_link_between(
                "pp_a", "front0", "pp_b", "back0", "trunk-1", "Mpo8",
            )],
        };
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);

        let event = generate_event(
            &mut observed,
            crate::events::EventType::TransceiverFlap,
            &mut rng,
            &DesignInventory::default(),
            chrono::DateTime::UNIX_EPOCH,
        );

        assert!(event.is_none());
    }

    #[test]
    fn inventory_device_types_come_from_typed_auxiliary_kinds() {
        let mut fabric = FabricDef::new("typed-auxiliary-kinds");
        for (name, tier) in [("nvsw", "nvlink"), ("tiergpu", "gpu"), ("accel", "leaf")] {
            fabric.switches.push(SwitchDef {
                name: name.to_string(),
                path: format!("dc/{name}"),
                tier: tier.to_string(),
                ..Default::default()
            });
        }
        fabric.auxiliary_switch_kinds.insert(
            "dc/nvsw".to_string(),
            fabric_model::schema::NodeKind::NvSwitch,
        );
        fabric
            .auxiliary_switch_kinds
            .insert("dc/accel".to_string(), fabric_model::schema::NodeKind::Gpu);
        let inventory = DesignInventory::from_fabric(&fabric).unwrap();
        let device_type = |path: &str| inventory.devices[path].device_type.as_str();
        assert_eq!(device_type("dc/nvsw"), "nvswitch");
        assert_eq!(
            device_type("dc/tiergpu"),
            "switch",
            "a tier label is not a kind"
        );
        assert_eq!(device_type("dc/accel"), "gpu");

        fabric.auxiliary_switch_kinds.insert(
            "dc/tiergpu".to_string(),
            fabric_model::schema::NodeKind::Rack,
        );
        let error = DesignInventory::from_fabric(&fabric)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("dc/tiergpu") && error.contains("Rack"),
            "{error}"
        );
    }

    fn design_link(
        index: usize,
        medium: fabric_model::CableMedium,
        connector: Option<&str>,
        length_cm: u32,
    ) -> ObservedLink {
        let mut link = observed_link_between(
            &format!("a{index}"),
            &format!("a{index}/p0"),
            &format!("b{index}"),
            &format!("b{index}/p0"),
            &format!("cable-{index}"),
            "",
        );
        link.connector_type = connector.map(str::to_string);
        link.medium = Some(medium);
        link.length_m = Some(f64::from(length_cm) / 100.0);
        link
    }

    fn length_cm(length_m: f64) -> u32 {
        fabric_model::numeric::positive_whole_centimeters(length_m)
            .unwrap_or_else(|| panic!("{length_m} m is not whole centimetres"))
    }

    /// RT-ARCH-756 XIAO: a 0.2 m copper lead got MPO-24 and a trunk leg
    /// became 36.3 m. Degradation now only uses the design's own values for
    /// the cable's medium and connector.
    #[test]
    fn degradation_keeps_each_cable_medium() {
        use fabric_model::CableMedium::{Copper, Fiber};
        let design = vec![
            design_link(0, Copper, Some("CopperDac"), 30),
            design_link(1, Copper, Some("CopperDac"), 300),
            design_link(2, Fiber, Some("LcDuplex"), 1000),
            design_link(3, Fiber, Some("LcDuplex"), 3000),
            design_link(4, Fiber, Some("Mpo8"), 1000),
            design_link(5, Fiber, Some("Mpo8"), 3000),
        ];
        let inventory = DesignInventory::default().with_design_links(&design);
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        let mut seen = BTreeSet::new();
        for _ in 0..500 {
            let mut observed = ObservedTopology {
                name: "media".to_string(),
                gathered_at: Utc::now(),
                devices: vec![],
                links: design.clone(),
            };
            let (event, originals) = generate_event(
                &mut observed,
                crate::events::EventType::Degradation,
                &mut rng,
                &inventory,
                chrono::DateTime::UNIX_EPOCH,
            )
            .expect("every design link has a medium-consistent alternative");
            let ChaosEvent::CableDegradation {
                link_index,
                degradation,
            } = event
            else {
                panic!("expected a degradation, got {event:?}");
            };
            let original = &originals[0];
            let current_cm = length_cm(original.length_m.unwrap());
            match (original.medium.unwrap(), &degradation) {
                (Copper, DegradationType::ConnectorChanged { new_connector }) => {
                    panic!("copper link {link_index} got connector {new_connector}")
                }
                (Copper, DegradationType::LengthChanged { new_length_m }) => {
                    let cm = length_cm(*new_length_m);
                    assert!(cm == 30 || cm == 300, "copper length {cm} cm");
                    assert_ne!(cm, current_cm);
                }
                (Fiber, DegradationType::ConnectorChanged { new_connector }) => {
                    let current = original.connector_type.as_deref().unwrap();
                    let other = if current == "LcDuplex" {
                        "Mpo8"
                    } else {
                        "LcDuplex"
                    };
                    assert_eq!(new_connector, other);
                }
                (Fiber, DegradationType::LengthChanged { new_length_m }) => {
                    let cm = length_cm(*new_length_m);
                    assert!(cm == 1000 || cm == 3000, "fiber length {cm} cm");
                    assert_ne!(cm, current_cm);
                }
            }
            assert_eq!(observed.links[link_index].medium, original.medium);
            seen.insert(format!(
                "{:?}/{}",
                original.medium.unwrap(),
                match degradation {
                    DegradationType::ConnectorChanged { .. } => "connector",
                    DegradationType::LengthChanged { .. } => "length",
                }
            ));
        }
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            ["Copper/length", "Fiber/connector", "Fiber/length"]
        );
    }
}
