//! Materialized fiber view derived from the DSL.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::error::{DslError, Result};
use crate::physical::{
    CableClassSpec, CableWeightOverrideSpec, FacilitySpec, Pathway, RoutePolicySpec, SplitPolicy,
    TrunkWeightOverrideSpec,
};
use crate::types::{BundleTypeDef, CableMedium, ConnectorDef, FabricDef, PartSpec, PositionDef};

#[derive(Debug, Clone, Copy)]
pub enum LengthMethod {
    Euclidean,
    Manhattan,
}

#[derive(Debug, Clone, Copy)]
pub struct MaterializeDefaults {
    pub length_method: LengthMethod,
    /// Additional slack applied to inferred lengths (e.g. 0.1 = +10%).
    pub slack_pct: f64,
    pub units: &'static str,
    /// Skip per-strand expansion (saves ~4 GB for 2GW topology).
    /// The viewer only needs cables + connectors, not individual strands.
    pub skip_strands: bool,
    /// Skip BOM generation.
    pub skip_bom: bool,
    /// Skip MvConnector cloning and cable mate-key pairing.
    /// When true, `connectors` and `cables` in the MaterializedView will be empty.
    /// Use this for the viewer path where packed cable data is built lazily
    /// from the original ConnectorDefs to avoid 9.7M+ string clones.
    pub skip_connectors: bool,
}

impl Default for MaterializeDefaults {
    fn default() -> Self {
        Self {
            length_method: LengthMethod::Euclidean,
            slack_pct: 0.0,
            units: "m",
            skip_strands: false,
            skip_bom: false,
            skip_connectors: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaterializedView {
    /// Sparse native producer attribution, independent of source authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_origins: Option<crate::source_origins::SourceOrigins>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_topology: Option<crate::internal_topology::InternalTopologyView>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub device_geometry: std::collections::BTreeMap<String, crate::device_geometry::DeviceGeometry>,
    /// Exact rack-relative device and panel placements; these imply no world coordinates.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub device_rack_placements: std::collections::BTreeMap<String, crate::RackPlacement>,
    /// Typed rack-U absences keyed by exact device or panel path (RT-ARCH-088).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rack_elevation_absences:
        std::collections::BTreeMap<String, crate::types::RackElevationAbsence>,
    /// The vendor faceplate label of each port whose specification numbers it, by port path
    /// (RT-ARCH-813). A port without an entry has no known faceplate label.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub faceplate_labels: std::collections::BTreeMap<String, String>,
    pub units: String,
    pub racks: Vec<MvRack>,
    /// Exact passive physical inventory, separate from network devices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rack_equipment: Vec<crate::RackEquipmentDef>,
    pub panels: Vec<MvPatchPanel>,
    #[serde(default)]
    pub devices: Vec<MvDevice>,
    pub connectors: Vec<MvConnector>,
    pub cables: Vec<MvCable>,
    /// RT-ARCH-105 passive multi-ended assemblies, retained losslessly beside
    /// the binary cables and counted once in the BOM.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cable_assemblies: Vec<crate::cable_assembly::CableAssemblyDef>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub binary_cable_position_maps: crate::binary_cable_map::BinaryCablePositionMaps,
    pub strands: Vec<MvPosition>,
    pub bundles: Vec<MvBundle>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub cable_classes: std::collections::BTreeMap<String, CableClassSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cable_overrides: Vec<CableWeightOverrideSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trunk_overrides: Vec<TrunkWeightOverrideSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trunk_groups: Vec<MvTrunkGroup>,
    pub bom: Vec<MvBomItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transceivers: Vec<MvTransceiver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facility: Option<MvFacility>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pathways: Vec<MvPathway>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cable_routes: Vec<MvCableRoute>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub power_domains: Vec<MvPowerDomain>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route_policies: Vec<RoutePolicySpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraint_results: Vec<MvConstraintResult>,
}

/// RT-ARCH-088: the materialized document does not carry rack-elevation absences, so a
/// non-empty absence map fails closed until its reader and trust binding land.
pub fn unbound_rack_elevation_absences(
    absences: &std::collections::BTreeMap<String, crate::types::RackElevationAbsence>,
) -> Result<std::collections::BTreeMap<String, crate::types::RackElevationAbsence>> {
    if absences.is_empty() {
        Ok(std::collections::BTreeMap::new())
    } else {
        Err(DslError::InvalidTopology(
            "rack_elevation_absences are not carried by the materialized document, which this \
             reader does not accept"
                .into(),
        ))
    }
}

pub fn materialized_binary_cable_capability(
    view: &MaterializedView,
) -> Result<crate::binary_cable_map::BinaryCableCapability> {
    unbound_rack_elevation_absences(&view.rack_elevation_absences)?;
    validate_materialized_identities(view)?;
    Ok(if view.binary_cable_position_maps.is_empty() {
        crate::binary_cable_map::BinaryCableCapability::Absent
    } else {
        crate::binary_cable_map::BinaryCableCapability::PositionMapV1
    })
}

/// Check each binary position map against its unique materialized cable and exact MPO8 ends.
fn validate_binary_map_ends(
    maps: &crate::binary_cable_map::BinaryCablePositionMaps,
    cables: &[MvCable],
    connectors: &[MvConnector],
) -> Result<()> {
    use crate::connector_id::ConnectorId;
    /// The cables by oriented end pair and the exact MPO8 fiber connectors by id, counted once.
    struct Index<'a> {
        cables: HashMap<(&'a ConnectorId, &'a ConnectorId), usize>,
        mpo8: HashMap<&'a ConnectorId, usize>,
    }
    let mut mapped_ends = std::collections::BTreeSet::new();
    let mut index: Option<Index<'_>> = None;
    for (owner, mapping) in maps {
        mapping
            .validate_shape()
            .map_err(DslError::InvalidTopology)?;
        if owner.trim().is_empty()
            || !mapped_ends.insert(mapping.connector_a.to_string())
            || !mapped_ends.insert(mapping.connector_b.to_string())
        {
            return Err(DslError::InvalidTopology(
                "materialized binary map repeats an owner/end".into(),
            ));
        }
        if !connectors.is_empty() || !cables.is_empty() {
            let index = index.get_or_insert_with(|| {
                let mut by_ends = HashMap::with_capacity(cables.len());
                for cable in cables {
                    crate::scan_visits::visit(crate::scan_visits::Scan::BinaryMapRows);
                    *by_ends
                        .entry((&cable.connector_a, &cable.connector_b))
                        .or_default() += 1;
                }
                let mut mpo8: HashMap<&ConnectorId, usize> = HashMap::new();
                for connector in connectors {
                    crate::scan_visits::visit(crate::scan_visits::Scan::BinaryMapRows);
                    if connector.connector_type == "Mpo8"
                        && connector.capacity == 8
                        && connector.medium == Some(CableMedium::Fiber)
                    {
                        *mpo8.entry(&connector.id).or_default() += 1;
                    }
                }
                Index {
                    cables: by_ends,
                    mpo8,
                }
            });
            let (a, b) = (&mapping.connector_a, &mapping.connector_b);
            let matching = index.cables.get(&(a, b)).copied().unwrap_or(0)
                + index.cables.get(&(b, a)).copied().unwrap_or(0);
            if matching != 1 {
                return Err(DslError::InvalidTopology(format!(
                    "binary map {owner} has no unique materialized cable"
                )));
            }
            for end in [a, b] {
                if index.mpo8.get(end).copied().unwrap_or(0) != 1 {
                    return Err(DslError::InvalidTopology(format!(
                        "binary map {owner} requires an exact MPO8 end"
                    )));
                }
            }
        }
    }
    Ok(())
}

/// Validate native materialized identity and internal-topology invariants.
/// This is the same check used by the canonical decoder, not a full checked
/// physical/intent validation certificate.
pub fn validate_materialized_identities(view: &MaterializedView) -> Result<()> {
    validate_binary_map_ends(
        &view.binary_cable_position_maps,
        &view.cables,
        &view.connectors,
    )?;
    validate_materialized_rack_placements(view)?;
    if let Some(origins) = &view.source_origins {
        origins
            .validate_materialized(view)
            .map_err(DslError::InvalidTopology)?;
    }
    for device in &view.devices {
        if let Some(facts) = &device.hardware_facts {
            crate::validate_port_capacity_partitions(&facts.port_capacity_partitions)
                .map_err(DslError::InvalidTopology)?;
            let ports: HashSet<_> = device
                .ports
                .iter()
                .chain(&device.nvlink_ports)
                .map(|p| p.path.as_str())
                .collect();
            for slice in facts
                .port_capacity_partitions
                .iter()
                .flat_map(|p| &p.slices)
            {
                if !ports.contains(slice.terminal.as_str()) {
                    return Err(DslError::InvalidTopology(format!(
                        "port capacity slice is not an actual terminal of {}",
                        device.path
                    )));
                }
            }
        }
        if device
            .hardware_facts
            .as_ref()
            .is_some_and(|f| f.specification_id.trim().is_empty())
        {
            return Err(DslError::InvalidTopology(format!(
                "hardware facts require an explicit specification identity: {}",
                device.path
            )));
        }
    }
    if let Some(topology) = &view.internal_topology {
        topology
            .validate(&view.devices)
            .map_err(DslError::InvalidTopology)?;
    }
    let geometry_owners: HashSet<_> = view
        .devices
        .iter()
        .map(|device| device.path.as_str())
        .collect();
    for (id, geometry) in &view.device_geometry {
        if !geometry_owners.contains(id.as_str()) {
            return Err(DslError::InvalidTopology(format!(
                "device geometry has unknown owner '{id}'"
            )));
        }
        geometry.validate().map_err(DslError::InvalidTopology)?;
    }
    fn unique<'a>(collection: &str, identities: impl IntoIterator<Item = &'a str>) -> Result<()> {
        let mut seen = HashSet::new();
        for (index, identity) in identities.into_iter().enumerate() {
            if !seen.insert(identity) {
                return Err(DslError::DuplicateId(format!(
                    "materialized document version 1 at `{collection}[{index}]`: duplicate semantic identity {identity:?}"
                )));
            }
        }
        Ok(())
    }

    unique("racks", view.racks.iter().map(|item| item.id.as_str()))?;
    unique("panels", view.panels.iter().map(|item| item.id.as_str()))?;
    for panel in &view.panels {
        let back_positions = panel.back_positions.unwrap_or(panel.positions);
        if panel.port_indexing == PanelPortIndexing::Ordered
            && (panel.ports_front.len() != panel.positions as usize
                || panel.ports_back.len() != back_positions as usize
                || panel.positions == 0)
        {
            return Err(DslError::InvalidTopology(format!(
                "panel '{}' ordered terminal lists must cover both face capacities",
                panel.id
            )));
        }
        if panel.ports_front.len() > panel.positions as usize
            || panel.ports_back.len() > back_positions as usize
            || panel
                .ports_front
                .iter()
                .chain(&panel.ports_back)
                .any(|p| p.trim().is_empty())
        {
            return Err(DslError::InvalidTopology(format!(
                "panel '{}' has invalid terminal identities or face capacity",
                panel.id
            )));
        }
        unique(
            "panel terminals",
            panel
                .ports_front
                .iter()
                .chain(&panel.ports_back)
                .map(String::as_str),
        )?;
        if let Some(wiring) = &panel.wiring {
            wiring
                .validate(panel.positions, back_positions)
                .map_err(|e| DslError::InvalidTopology(e.to_string()))?;
        }
        crate::schema::validate_scheduled_panel_connectors(
            &panel.id,
            panel.wiring.as_ref(),
            &panel.connector_type,
            panel.front_connector.as_deref(),
            panel.back_connector.as_deref(),
        )
        .map_err(DslError::InvalidTopology)?;
        if let Some(layout) = panel.row_layout {
            layout
                .validate(panel.positions, back_positions, panel.height_u)
                .map_err(DslError::InvalidTopology)?;
        }
        if let Some(geometry) = &panel.geometry {
            geometry
                .validate(
                    panel.positions,
                    panel.back_positions.unwrap_or(panel.positions),
                )
                .map_err(|error| {
                    DslError::InvalidTopology(format!("panel '{}': {error}", panel.id))
                })?;
        }
    }
    unique(
        "devices",
        view.devices.iter().map(|item| item.path.as_str()),
    )?;
    unique(
        "physical terminal paths",
        view.devices
            .iter()
            .flat_map(|d| d.all_ports().map(|p| p.path.as_str()))
            .chain(view.panels.iter().flat_map(|p| {
                p.ports_front
                    .iter()
                    .chain(&p.ports_back)
                    .map(String::as_str)
            })),
    )?;
    let connector_ids = view
        .connectors
        .iter()
        .map(|item| item.id.to_string())
        .collect::<Vec<_>>();
    unique("connectors", connector_ids.iter().map(String::as_str))?;
    unique("cables", view.cables.iter().map(|item| item.id.as_str()))?;
    unique("strands", view.strands.iter().map(|item| item.id.as_str()))?;
    unique("bundles", view.bundles.iter().map(|item| item.id.as_str()))?;
    unique(
        "trunk_groups",
        view.trunk_groups.iter().map(|item| item.id.as_str()),
    )?;
    unique("bom", view.bom.iter().map(|item| item.id.as_str()))?;
    unique(
        "transceivers",
        view.transceivers.iter().map(|item| item.id.as_str()),
    )?;
    unique(
        "pathways",
        view.pathways
            .iter()
            .map(crate::physical::Pathway::stable_id),
    )?;
    unique(
        "cable_routes",
        view.cable_routes.iter().map(|item| item.cable_id.as_str()),
    )?;
    unique(
        "power_domains",
        view.power_domains.iter().map(|item| item.id.as_str()),
    )?;
    unique(
        "route_policies",
        view.route_policies.iter().map(|item| item.id.as_str()),
    )?;
    unique(
        "constraint_results",
        view.constraint_results.iter().map(|item| item.id.as_str()),
    )?;
    Ok(())
}

/// Check passive rack equipment identity, owner and height against the racks,
/// devices and panels of the view.
fn validate_rack_equipment_owners(
    equipment: &[crate::RackEquipmentDef],
    racks: &[MvRack],
    devices: &[MvDevice],
    panels: &[MvPatchPanel],
) -> Result<()> {
    struct Owners<'a> {
        racks: HashSet<&'a str>,
        devices: HashSet<&'a str>,
        panels: HashSet<&'a str>,
    }
    let mut equipment_ids = BTreeSet::new();
    let mut owners: Option<Owners<'_>> = None;
    for item in equipment {
        let invalid = item.path.is_empty()
            || item.height_u == 0
            || item
                .module_positions
                .map_or(item.role == crate::RackEquipmentRole::ModuleTray, |n| {
                    n == 0 || item.role != crate::RackEquipmentRole::ModuleTray
                })
            || !equipment_ids.insert(&item.path)
            || {
                let owners = owners.get_or_insert_with(|| {
                    crate::scan_visits::visit_all(
                        crate::scan_visits::Scan::RackEquipmentRows,
                        racks.len() + devices.len() + panels.len(),
                    );
                    Owners {
                        racks: racks.iter().map(|r| r.id.as_str()).collect(),
                        devices: devices.iter().map(|d| d.path.as_str()).collect(),
                        panels: panels.iter().map(|p| p.id.as_str()).collect(),
                    }
                });
                !owners.racks.contains(item.rack_path.as_str())
                    || owners.devices.contains(item.path.as_str())
                    || owners.panels.contains(item.path.as_str())
            };
        if invalid {
            return Err(DslError::InvalidTopology(
                "invalid passive rack equipment identity, owner or height".into(),
            ));
        }
    }
    Ok(())
}

/// Exactly one of a height and a tray position per panel; a tray is a module tray of the panel's
/// own rack, and positions are below its module count and not shared.
fn validate_panel_trays(
    equipment: &[crate::RackEquipmentDef],
    panels: &[MvPatchPanel],
) -> Result<()> {
    let trays: BTreeMap<&str, &crate::RackEquipmentDef> = equipment
        .iter()
        .filter(|item| item.role == crate::RackEquipmentRole::ModuleTray)
        .map(|item| (item.path.as_str(), item))
        .collect();
    let mut taken = HashSet::new();
    for panel in panels {
        let invalid = match (&panel.tray, panel.height_u) {
            (None, Some(_)) => false,
            (Some(at), None) => trays.get(at.tray_id.as_str()).is_none_or(|tray| {
                tray.rack_path != panel.rack_id
                    || tray.module_positions.is_none_or(|n| at.position >= n)
                    || !taken.insert((at.tray_id.as_str(), at.position))
            }),
            (None, None) | (Some(_), Some(_)) => true,
        };
        if invalid {
            return Err(DslError::InvalidTopology(format!(
                "panel '{}' must state exactly one of a positive height_u and a position in a module tray of its own rack",
                panel.id
            )));
        }
    }
    Ok(())
}

/// Check exact rack ownership, positive units, equipment height and non-overlap.
/// Rack capacity is not present in this projection; native source constraints
/// enforce that limit. This check does not derive capacity from a rack name.
pub fn validate_materialized_rack_placements(view: &MaterializedView) -> Result<()> {
    validate_rack_equipment_owners(
        &view.rack_equipment,
        &view.racks,
        &view.devices,
        &view.panels,
    )?;
    validate_panel_trays(&view.rack_equipment, &view.panels)?;
    validate_rack_placement_records(
        &view.device_rack_placements,
        view.racks.iter().map(|r| r.id.as_str()),
        view.devices
            .iter()
            .map(|d| (d.path.as_str(), d.rack_id.as_deref(), d.height_u))
            .chain(
                view.panels
                    .iter()
                    .map(|p| (p.id.as_str(), Some(p.rack_id.as_str()), p.height_u)),
            )
            .chain(view.rack_equipment.iter().map(|e| {
                (
                    e.path.as_str(),
                    Some(e.rack_path.as_str()),
                    Some(e.height_u),
                )
            })),
    )
}

pub fn validate_rack_placement_records<'a>(
    placements: &BTreeMap<String, crate::RackPlacement>,
    racks: impl Iterator<Item = &'a str>,
    equipment: impl Iterator<Item = (&'a str, Option<&'a str>, Option<u32>)>,
) -> Result<()> {
    if placements.is_empty() {
        return Ok(());
    }
    let racks: HashSet<_> = racks.collect();
    let mut owners = HashMap::with_capacity(placements.len());
    for (id, rack, height) in equipment {
        if placements.contains_key(id) && owners.insert(id, (rack, height)).is_some() {
            return Err(DslError::InvalidTopology(format!(
                "rack placement has ambiguous owner '{id}'"
            )));
        }
    }
    let mut intervals: BTreeMap<&str, Vec<(u64, u64, &str)>> = BTreeMap::new();
    for (id, placement) in placements {
        let expected = (Some(placement.rack_path.as_str()), Some(placement.height_u));
        if !racks.contains(placement.rack_path.as_str())
            || owners.get(id.as_str()) != Some(&expected)
        {
            return Err(DslError::InvalidTopology(format!(
                "rack placement '{id}' must match an existing equipment owner, rack and exact height"
            )));
        }
        if placement.start_u == 0 || placement.height_u == 0 {
            return Err(DslError::InvalidTopology(format!(
                "rack placement '{id}' requires positive units"
            )));
        }
        let start = u64::from(placement.start_u);
        let end = start + u64::from(placement.height_u);
        intervals
            .entry(&placement.rack_path)
            .or_default()
            .push((start, end, id));
    }
    for (rack, intervals) in &mut intervals {
        intervals.sort_unstable();
        for pair in intervals.windows(2) {
            if pair[1].0 < pair[0].1 {
                return Err(DslError::InvalidTopology(format!(
                    "rack placements '{}' and '{}' overlap in rack '{rack}'",
                    pair[0].2, pair[1].2
                )));
            }
        }
    }
    Ok(())
}

pub type MvFacility = FacilitySpec;
pub type MvPathway = Pathway;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvCableRoute {
    pub cable_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pathway_segments: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_m: Option<f64>,
    #[serde(default)]
    pub status: MvRouteStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MvRouteStatus {
    #[default]
    Unrouted,
    /// An assigned route lacks required facts or an implemented selection proof.
    Unassessed,
    Valid,
    Invalid,
    Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvPowerDomain {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub max_kw: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_kw: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utilization: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvConstraintResult {
    pub id: String,
    pub severity: String,
    pub constraint: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchors: Vec<MvConstraintAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvConstraintAnchor {
    pub kind: String,
    pub id: String,
}

/// Transceiver metadata in materialized output.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MvTransceiver {
    pub id: String,
    /// Optional authored transceiver catalog identity, retained as provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_ref: Option<String>,
    /// Physical form factor when authored or otherwise known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form_factor: Option<String>,
    /// Exact aggregate transceiver capacity in bit/s (RT-ARCH-766).
    ///
    /// Lane speed is derived from this value and `connector_types`; no
    /// serialized lane-rate field exists.
    #[serde(deserialize_with = "crate::breakout::deserialize_positive_capacity_bps")]
    pub capacity_bps: u64,
    pub bind_port: String,
    pub connectors: Vec<String>,
    /// Physical connector type for each entry in `connectors`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connector_types: Vec<String>,
    /// Ordered logical lane paths carried by each physical connector face.
    ///
    /// This is empty for the one-logical-port-per-connector model. In lane
    /// mode, the outer index matches `connectors` and every inner vector has
    /// exactly one endpoint per active Tx/Rx pair in the canonical connector
    /// profile, including lanes that are not the representative `bind_port`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connector_lane_ports: Vec<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<PartSpec>,
}

impl MvTransceiver {
    /// Derive the electrical tx/rx pair count from every materialized face.
    pub fn lane_count(
        &self,
        catalog: &BTreeMap<String, crate::breakout::ConnectorSpec>,
    ) -> anyhow::Result<u32> {
        self.validate_face_metadata(catalog)?;
        crate::breakout::lane_count_for_connector_types(&self.connector_types, catalog)
    }

    /// Derive pair count from the standard connector catalog.
    pub fn standard_lane_count(&self) -> anyhow::Result<u32> {
        self.lane_count(&crate::breakout::default_connector_catalog())
    }

    /// Validate capacity and complete materialized connector-face traceability.
    pub fn validate_physical_model(
        &self,
        catalog: &BTreeMap<String, crate::breakout::ConnectorSpec>,
    ) -> anyhow::Result<()> {
        self.validate_face_metadata(catalog)?;
        crate::breakout::validate_capacity_for_connector_types(
            self.capacity_bps,
            &self.connector_types,
            catalog,
        )
    }

    /// Validate against the standard connector catalog.
    pub fn validate_standard_physical_model(&self) -> anyhow::Result<()> {
        self.validate_physical_model(&crate::breakout::default_connector_catalog())
    }

    fn validate_face_metadata(
        &self,
        catalog: &BTreeMap<String, crate::breakout::ConnectorSpec>,
    ) -> anyhow::Result<()> {
        if self
            .catalog_ref
            .as_deref()
            .is_some_and(|reference| reference.trim().is_empty())
        {
            anyhow::bail!(
                "materialized transceiver '{}' has an empty catalog_ref",
                self.id
            );
        }
        if self
            .form_factor
            .as_deref()
            .is_some_and(|form_factor| form_factor.trim().is_empty())
        {
            anyhow::bail!(
                "materialized transceiver '{}' has an empty form_factor",
                self.id
            );
        }
        if self.connectors.len() != self.connector_types.len() {
            anyhow::bail!(
                "materialized transceiver '{}' has {} connectors but {} connector types",
                self.id,
                self.connectors.len(),
                self.connector_types.len()
            );
        }
        if !self.connector_lane_ports.is_empty()
            && self.connector_lane_ports.len() != self.connectors.len()
        {
            anyhow::bail!(
                "materialized transceiver '{}' has {} connectors but {} lane-port groups",
                self.id,
                self.connectors.len(),
                self.connector_lane_ports.len()
            );
        }
        if self.connector_lane_ports.iter().any(Vec::is_empty) {
            anyhow::bail!(
                "materialized transceiver '{}' has an empty lane-port group",
                self.id
            );
        }
        for (face_index, lane_ports) in self.connector_lane_ports.iter().enumerate() {
            let connector_type = &self.connector_types[face_index];
            let expected = catalog
                .get(connector_type)
                .ok_or_else(|| anyhow::anyhow!("unknown connector type: {connector_type}"))?
                .active_pair_count()?;
            let actual = u32::try_from(lane_ports.len()).map_err(|_| {
                anyhow::anyhow!(
                    "materialized transceiver '{}' face {} lane-port count overflows u32",
                    self.id,
                    face_index
                )
            })?;
            if actual != expected {
                anyhow::bail!(
                    "materialized transceiver '{}' face {} type '{}' has {} lane ports but {} tx/rx pairs",
                    self.id,
                    face_index,
                    connector_type,
                    actual,
                    expected
                );
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvRack {
    pub id: String,
    /// Exact opaque Hall hierarchy path, when the rack has an authored Hall ancestor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hall_id: Option<String>,
    pub row: Option<String>,
    pub position: Option<u32>,
    #[serde(default)]
    pub position_3d: Option<PositionDef>,
    pub rack_type: String,
    /// Structural rack template provenance, when the rack came from a template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvPatchPanel {
    /// Authored partial row layout; does not establish full enclosure geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_layout: Option<crate::PanelRowLayout>,
    /// Distinguishes legacy sparse connector IDs from exact ordered source terminals.
    #[serde(default, skip_serializing_if = "PanelPortIndexing::is_legacy")]
    pub port_indexing: PanelPortIndexing,
    /// Same geometry used to place physical connectors; optional for older artifacts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<crate::PanelGeometry>,
    pub id: String,
    pub rack_id: String,
    pub positions: u32,
    pub connector_type: String,
    /// Exact authored front-face connector override.
    ///
    /// When absent, `connector_type` remains the declared uniform fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_connector: Option<String>,
    /// Exact authored back-face connector override.
    ///
    /// Breakout panels require this declaration; it must never be inferred
    /// from the intentionally sparse materialized connector inventory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_connector: Option<String>,
    pub panel_type: String,
    pub label: Option<String>,
    /// Physical back-face capacity when it differs from the front face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_positions: Option<u32>,
    /// Exact front-to-back mapping needed to trace breakout/merge panels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wiring: Option<crate::schema::WiringPattern>,
    #[serde(default)]
    pub position_3d: Option<PositionDef>,
    /// Rack height of a panel mounted directly in a rack; absent for a tray module, which has no
    /// height of its own. Exactly one of `height_u` and `tray` is present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_positive_height_u"
    )]
    pub height_u: Option<u32>,
    /// The module tray that holds this panel and the panel's 0-based position there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray: Option<MvTrayPosition>,
    pub ports_front: Vec<String>,
    pub ports_back: Vec<String>,
}

/// The place of a module in its tray: the rack-equipment path of the tray and the ordinal among the
/// tray's modules in instance order (a module's vertical extent is its tray's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MvTrayPosition {
    pub tray_id: String,
    pub position: u32,
}

impl MvPatchPanel {
    /// The rack units of the panel that stand in the rack: its own height, or its tray's.
    pub fn rack_height_u(&self, equipment: &[crate::RackEquipmentDef]) -> Option<u32> {
        self.height_u.or_else(|| {
            let at = self.tray.as_ref()?;
            equipment
                .iter()
                .find(|item| item.path == at.tray_id)
                .map(|item| item.height_u)
        })
    }

    /// Exact connector profile of one front position; schedules own mixed sides.
    pub fn front_connector_type_at(&self, position: u32) -> Option<&str> {
        if position >= self.positions {
            return None;
        }
        match self
            .wiring
            .as_ref()
            .and_then(crate::schema::WiringPattern::schedule)
        {
            Some(segments) => segments
                .get(usize::try_from(position).ok()?)
                .map(|segment| segment.front_connector.as_str()),
            None => Some(
                self.front_connector
                    .as_deref()
                    .unwrap_or(&self.connector_type),
            ),
        }
    }

    /// Display label of one side's declared profiles: the scalar type for a
    /// uniform side, or the exact run-length sequence (`1xMpo8+4xLcDuplex`)
    /// of an ordered schedule. Never a fabricated single profile.
    pub fn side_profile_label(&self, front: bool) -> String {
        if self.wiring.as_ref().and_then(|w| w.schedule()).is_none() {
            let scalar = if front {
                &self.front_connector
            } else {
                &self.back_connector
            };
            return scalar.as_ref().unwrap_or(&self.connector_type).clone();
        }
        let count = if front {
            self.positions
        } else {
            self.back_positions.unwrap_or(self.positions)
        };
        let mut runs: Vec<(&str, u32)> = Vec::new();
        for position in 0..count {
            let profile = if front {
                self.front_connector_type_at(position)
            } else {
                self.back_connector_type_at(position)
            };
            let Some(profile) = profile else { continue };
            match runs.last_mut() {
                Some((last, n)) if *last == profile => *n += 1,
                _ => runs.push((profile, 1)),
            }
        }
        runs.iter()
            .map(|(profile, n)| format!("{n}x{profile}"))
            .collect::<Vec<_>>()
            .join("+")
    }

    /// Exact connector profile of one back position.
    pub fn back_connector_type_at(&self, position: u32) -> Option<&str> {
        if position >= self.back_positions.unwrap_or(self.positions) {
            return None;
        }
        match self
            .wiring
            .as_ref()
            .and_then(crate::schema::WiringPattern::schedule)
        {
            Some(segments) => crate::schema::schedule_segment_for_back(segments, position)
                .map(|segment| segment.back_connector.as_str()),
            None => Some(
                self.back_connector
                    .as_deref()
                    .unwrap_or(&self.connector_type),
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelPortIndexing {
    #[default]
    PanelFaceIds,
    Ordered,
}
impl PanelPortIndexing {
    pub fn is_legacy(&self) -> bool {
        *self == Self::PanelFaceIds
    }
}

fn deserialize_optional_positive_height_u<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let height = Option::<u32>::deserialize(deserializer)?;
    if height == Some(0) {
        return Err(serde::de::Error::custom(
            "height_u must be greater than zero",
        ));
    }
    Ok(height)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvDevice {
    /// Facts are owned by the device record used by client source references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_facts: Option<crate::types::DeviceHardwareFacts>,
    pub path: String,
    pub name: String,
    pub device_type: String,
    /// Exact structural role persisted by hierarchy expansion.
    pub node_kind: crate::schema::NodeKind,
    pub tier: Option<String>,
    pub rack_id: Option<String>,
    pub num_ports: u32,
    /// Exact ordered graph ports authored on the source device.
    ///
    /// Viewer reload consumes these records directly; it does not infer paths
    /// from device type or port count.
    pub ports: Vec<crate::types::PortDef>,
    /// Exact ordered NVLink port bank authored on a compute device.
    ///
    /// This remains distinct from `ports`: `num_ports` is the interface/NIC
    /// count, while NVLink is a separate physical endpoint bank. Consumers
    /// that resolve endpoint ownership must inspect both banks explicitly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nvlink_ports: Vec<crate::types::PortDef>,
    pub position: Option<PositionDef>,
    /// Authored rack height; absence means unknown, never a default 1U chassis.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_positive_height_u"
    )]
    pub height_u: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<PartSpec>,
}

impl MvDevice {
    /// Iterate every exact graph endpoint owned by this device.
    pub fn all_ports(&self) -> impl Iterator<Item = &crate::types::PortDef> {
        self.ports.iter().chain(&self.nvlink_ports)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvConnector {
    pub id: crate::connector_id::ConnectorId,
    pub connector_type: String,
    pub capacity: u8,
    pub bind_port: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_index: Option<u32>,
    pub position: Option<PositionDef>,
    pub mate_key: Option<String>,
    pub bundle: Option<String>,
    pub label: Option<String>,
    pub position_labels: Option<Vec<String>>,
    pub part: Option<PartSpec>,
    /// Exact cable medium when this connector participates in a cable.
    ///
    /// Unmated structural connectors have no cable medium to preserve.  A
    /// mated pair is validated separately and must carry equal `Some` values
    /// before an `MvCable` can be formed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium: Option<CableMedium>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvCable {
    pub id: String,
    pub connector_a: crate::connector_id::ConnectorId,
    pub connector_b: crate::connector_id::ConnectorId,
    pub strand_count: u16,
    /// `None` (serialized `null`) when the authored length is explicitly
    /// unknown (RT-ARCH-794); never inferred from geometry in that case.
    pub length_m: Option<f64>,
    /// The authored reason when the length is explicitly unknown
    /// (RT-ARCH-794); absent for a known length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_unknown: Option<String>,
    pub bundle: Option<String>,
    pub mate_key: String,
    pub part: Option<PartSpec>,
    pub medium: CableMedium,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cable_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_kg_per_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_weight_kg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_source: Option<MvWeightSource>,
    /// Cable polarity type (TIA-568 Method A/B/C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity: Option<crate::types::PolarityType>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MvWeightSource {
    CableOverride,
    CableClass,
    TrunkOverride,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvPosition {
    pub id: String,
    pub cable_id: String,
    pub index: u8,
    pub end_a: MvStrandEnd,
    pub end_b: MvStrandEnd,
    /// `None` when the cable's authored length is explicitly unknown.
    pub length_m: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvStrandEnd {
    pub connector_id: crate::connector_id::ConnectorId,
    pub position: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvBundle {
    pub id: String,
    pub bundle_type: BundleTypeDef,
    pub description: Option<String>,
    pub location: Option<String>,
    pub cables: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_kg_per_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_weight_kg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_source: Option<MvWeightSource>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MvTrunkGroup {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_rack_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dest_rack_id: Option<String>,
    pub cables: Vec<String>,
    pub cable_count: usize,
    pub weight_kg_per_m: f64,
    pub total_weight_kg: f64,
    pub weight_source: MvWeightSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bundle_kg_per_m: Option<f64>,
    #[serde(default)]
    pub split_index: u32,
    #[serde(default)]
    pub split_count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<String>,
    /// Authored constraint IDs that may apply to this group but were not
    /// assessed because no cable route through a pathway segment is assessed
    /// (RT-ARCH-135). `max_bundle_kg_per_m` and `max_kg_per_m` appear here
    /// instead of being asserted as satisfied or violated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unassessed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MvBomItem {
    pub id: String,
    pub category: String,
    pub component: String,
    pub part: PartSpec,
    pub length_m: Option<f64>,
}

fn medium_name(medium: CableMedium) -> &'static str {
    match medium {
        CableMedium::Fiber => "fiber",
        CableMedium::Copper => "copper",
    }
}

/// `haystack` starts with `needle`, ignoring ASCII case.
fn starts_with_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .get(..needle.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(needle.as_bytes()))
}

/// `haystack` ends with `needle`, ignoring ASCII case.
fn ends_with_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack
        .len()
        .checked_sub(needle.len())
        .and_then(|start| haystack.as_bytes().get(start..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(needle.as_bytes()))
}

/// The first offset of `needle` in `haystack`, ignoring ASCII case.
fn find_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let (haystack, needle) = (haystack.as_bytes(), needle.as_bytes());
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

/// ASCII case-insensitive match with `*` as a wildcard; allocates nothing.
fn wildcard_match(selector: &str, value: &str) -> bool {
    if selector == "*" || selector == value {
        return true;
    }
    if !selector.contains('*') {
        return selector.eq_ignore_ascii_case(value);
    }

    let anchored_start = !selector.starts_with('*');
    let anchored_end = !selector.ends_with('*');
    let mut parts = selector.split('*').filter(|part| !part.is_empty());
    let Some(first) = parts.clone().next() else {
        return true;
    };
    let last = parts.clone().next_back().unwrap_or(first);
    if anchored_start && !starts_with_ignore_case(value, first) {
        return false;
    }
    if anchored_end && !ends_with_ignore_case(value, last) {
        return false;
    }

    let mut pos = 0usize;
    for part in &mut parts {
        let Some(idx) = find_ignore_case(&value[pos..], part) else {
            return false;
        };
        pos += idx + part.len();
    }
    true
}

pub fn selector_matches_any<S: AsRef<str>>(selector: &str, candidates: &[S]) -> bool {
    candidates
        .iter()
        .any(|candidate| wildcard_match(selector, candidate.as_ref()))
}

fn connector_matches_class(
    class: &CableClassSpec,
    cable: &MvCable,
    a: &ConnectorDef,
    b: &ConnectorDef,
) -> bool {
    if let Some(strands) = class.strands {
        if strands != cable.strand_count {
            return false;
        }
    }
    if let Some(connector_type) = &class.connector_type {
        if !connector_type.eq_ignore_ascii_case(&a.connector_type)
            && !connector_type.eq_ignore_ascii_case(&b.connector_type)
        {
            return false;
        }
    }
    if let Some(media) = &class.media {
        if !media.eq_ignore_ascii_case(medium_name(cable.medium)) {
            return false;
        }
    }
    true
}

fn infer_cable_class<'a>(
    cable: &MvCable,
    a: &ConnectorDef,
    b: &ConnectorDef,
    classes: &'a std::collections::BTreeMap<String, CableClassSpec>,
) -> Result<Option<(&'a str, &'a CableClassSpec)>> {
    let mut matches = classes
        .iter()
        .filter(|(_, class)| connector_matches_class(class, cable, a, b));
    let Some((first_id, first_class)) = matches.next() else {
        return Ok(None);
    };
    if let Some((second_id, _)) = matches.next() {
        let mut ids = vec![first_id.as_str(), second_id.as_str()];
        ids.extend(matches.map(|(id, _)| id.as_str()));
        return Err(DslError::InvalidTopology(format!(
            "ambiguous cable class for '{}': compatible classes [{}]; select one explicitly \
             with a cable override",
            cable.id,
            ids.join(", ")
        )));
    }
    Ok(Some((first_id.as_str(), first_class)))
}

fn has_mass_limited_pathway(fabric: &FabricDef) -> bool {
    fabric.pathways.iter().any(|pathway| {
        pathway.max_kg_per_m.is_some()
            || pathway.segments.iter().any(|segment| {
                segment.max_kg_per_m.is_some() || segment.max_bundle_kg_per_m.is_some()
            })
    })
}

/// A connector id as text: borrowed when it is an exact opaque identity.
fn connector_text(id: &crate::connector_id::ConnectorId) -> std::borrow::Cow<'_, str> {
    match id {
        crate::connector_id::ConnectorId::Opaque(text) => std::borrow::Cow::Borrowed(text),
        other => std::borrow::Cow::Owned(other.to_string()),
    }
}

fn matching_cable_override<'a>(
    cable: &MvCable,
    a: &ConnectorDef,
    b: &ConnectorDef,
    overrides: &'a [CableWeightOverrideSpec],
) -> Option<&'a CableWeightOverrideSpec> {
    if overrides.is_empty() {
        return None;
    }
    let candidates = [
        Some(std::borrow::Cow::Borrowed(cable.id.as_str())),
        Some(std::borrow::Cow::Borrowed(cable.mate_key.as_str())),
        Some(connector_text(&cable.connector_a)),
        Some(connector_text(&cable.connector_b)),
        Some(connector_text(&a.id)),
        Some(connector_text(&b.id)),
        cable.bundle.as_deref().map(std::borrow::Cow::Borrowed),
        cable.cable_class.as_deref().map(std::borrow::Cow::Borrowed),
    ];

    overrides.iter().rev().find(|override_spec| {
        candidates
            .iter()
            .flatten()
            .any(|candidate| wildcard_match(&override_spec.selector, candidate))
    })
}

/// Trunk bundle-limit policy derived from authored pathway facts (RT-ARCH-135).
///
/// Cable routes through pathway segments are not assessed by materialization,
/// so no segment limit is asserted against a trunk. The documented auto split
/// (`split_policy: auto`) is retained as a planning envelope: groups are sized
/// for the tightest unblocked auto-split segment so they fit any of them. The
/// limits themselves are reported as unassessed obligations.
pub struct TrunkLimitPolicy {
    pub auto_split_kg_per_m: Option<f64>,
    pub unassessed: Vec<String>,
}

pub fn trunk_limit_policy(fabric: &FabricDef) -> TrunkLimitPolicy {
    let unblocked = || {
        fabric
            .pathways
            .iter()
            .flat_map(|pathway| pathway.segments.iter())
            .filter(|segment| !segment.blocked)
    };
    let auto_split_kg_per_m = unblocked()
        .filter(|segment| segment.split_policy == Some(SplitPolicy::Auto))
        .filter_map(|segment| segment.max_bundle_kg_per_m)
        .min_by(|a, b| a.total_cmp(b));
    let mut unassessed = Vec::new();
    if unblocked().any(|segment| segment.max_bundle_kg_per_m.is_some()) {
        unassessed.push("max_bundle_kg_per_m".to_string());
    }
    let load_limited = fabric.pathways.iter().any(|pathway| {
        let usable =
            pathway.segments.is_empty() || pathway.segments.iter().any(|segment| !segment.blocked);
        (usable && pathway.max_kg_per_m.is_some())
            || pathway
                .segments
                .iter()
                .any(|segment| !segment.blocked && segment.max_kg_per_m.is_some())
    });
    if load_limited {
        unassessed.push("max_kg_per_m".to_string());
    }
    TrunkLimitPolicy {
        auto_split_kg_per_m,
        unassessed,
    }
}

pub struct TrunkMassCable<'a> {
    pub id: &'a str,
    pub weight_kg_per_m: f64,
    pub total_weight_kg: f64,
}

/// Project one rack-pair trunk into trunk groups. Shared by the in-memory and
/// streaming materializers and by the trust re-derivation.
#[allow(clippy::too_many_arguments)]
pub fn push_trunk_groups(
    groups: &mut Vec<MvTrunkGroup>,
    parent_id: &str,
    source: &str,
    dest: &str,
    trunk_cables: &[TrunkMassCable<'_>],
    override_weight: Option<f64>,
    cable_source: MvWeightSource,
    limits: &TrunkLimitPolicy,
) -> Result<()> {
    let cable_weight_sum = trunk_cables
        .iter()
        .map(|cable| cable.weight_kg_per_m)
        .sum::<f64>();
    let total_weight_sum = trunk_cables
        .iter()
        .map(|cable| cable.total_weight_kg)
        .sum::<f64>();
    let parent_weight = override_weight.unwrap_or(cable_weight_sum);
    let parent_source = if override_weight.is_some() {
        MvWeightSource::TrunkOverride
    } else {
        cable_source
    };
    if !parent_weight.is_finite() || parent_weight <= 0.0 {
        return Err(DslError::InvalidTopology(format!(
            "trunk '{}' has non-positive or non-finite authoritative weight_kg_per_m \
             {parent_weight}",
            parent_id
        )));
    }
    // A trunk override is the linear mass of the whole bundle. Its total mass
    // is that linear mass over the materialized cable lengths: scale the
    // cable-derived mass-over-length by the override ratio. For equal-length
    // cables this is exactly override x length.
    let parent_total = match override_weight {
        Some(weight) => total_weight_sum * (weight / cable_weight_sum),
        None => total_weight_sum,
    };
    if !parent_total.is_finite() || parent_total <= 0.0 {
        return Err(DslError::InvalidTopology(format!(
            "trunk '{}' has non-positive or non-finite total_weight_kg {parent_total}",
            parent_id
        )));
    }

    let split_count = limits
        .auto_split_kg_per_m
        .filter(|limit| *limit > 0.0 && parent_weight > *limit && trunk_cables.len() > 1)
        .map(|limit| ((parent_weight / limit).ceil() as usize).min(trunk_cables.len()))
        .unwrap_or(1);

    for split_index in 0..split_count {
        let start = trunk_cables.len() * split_index / split_count;
        let end = trunk_cables.len() * (split_index + 1) / split_count;
        let sub = &trunk_cables[start..end];
        if sub.is_empty() {
            continue;
        }
        let (weight_kg_per_m, total_weight_kg) = if parent_source == MvWeightSource::TrunkOverride {
            let ratio = sub.len() as f64 / trunk_cables.len() as f64;
            (parent_weight * ratio, parent_total * ratio)
        } else {
            (
                sub.iter().map(|cable| cable.weight_kg_per_m).sum::<f64>(),
                sub.iter().map(|cable| cable.total_weight_kg).sum::<f64>(),
            )
        };
        let id = if split_count == 1 {
            parent_id.to_string()
        } else {
            format!("{}.sub{:02}", parent_id, split_index + 1)
        };
        groups.push(MvTrunkGroup {
            id,
            parent_id: (split_count > 1).then(|| parent_id.to_string()),
            source_rack_id: Some(source.to_string()),
            dest_rack_id: Some(dest.to_string()),
            cables: sub.iter().map(|cable| cable.id.to_string()).collect(),
            cable_count: sub.len(),
            weight_kg_per_m,
            total_weight_kg,
            weight_source: parent_source,
            max_bundle_kg_per_m: limits.auto_split_kg_per_m,
            split_index: split_index as u32,
            split_count: split_count as u32,
            // No route through a limited segment is assessed, so no segment
            // violation can be asserted; see `unassessed`.
            violations: Vec::new(),
            unassessed: limits.unassessed.clone(),
        });
    }
    Ok(())
}

fn connector_rack_id(
    connector: &MvConnector,
    panel_port_to_rack: &std::collections::HashMap<&str, &str>,
    device_port_to_rack: &std::collections::HashMap<&str, &str>,
) -> Option<String> {
    // panel_port_to_rack is keyed by the panel-face string form
    // ("{panel_path}.p{N}.{front,back}") which matches Display on
    // ConnectorId::PanelFace; Direct IDs miss this lookup intentionally.
    let id_str = connector.id.to_string();
    if let Some(rack_id) = panel_port_to_rack.get(id_str.as_str()) {
        return Some((*rack_id).to_string());
    }

    if let Some(bind_port) = &connector.bind_port {
        // Native cable-owned connectors bind to an exact panel face port.
        if let Some(rack_id) = panel_port_to_rack
            .get(bind_port.as_str())
            .or_else(|| device_port_to_rack.get(bind_port.as_str()))
        {
            return Some((*rack_id).to_string());
        }
    }
    None
}

fn matching_trunk_override<'a>(
    parent_id: &str,
    source_rack_id: &str,
    dest_rack_id: &str,
    cables: &[&MvCable],
    overrides: &'a [TrunkWeightOverrideSpec],
) -> Option<&'a TrunkWeightOverrideSpec> {
    let mut candidates = vec![
        parent_id.to_string(),
        source_rack_id.to_string(),
        dest_rack_id.to_string(),
        format!("{source_rack_id} -> {dest_rack_id}"),
        format!("{source_rack_id}->{dest_rack_id}"),
        format!("{dest_rack_id} -> {source_rack_id}"),
        format!("{dest_rack_id}->{source_rack_id}"),
    ];
    candidates.extend(cables.iter().filter_map(|cable| cable.bundle.clone()));

    overrides
        .iter()
        .rev()
        .find(|override_spec| selector_matches_any(&override_spec.selector, &candidates))
}

fn trunk_source(cables: &[&MvCable]) -> Option<MvWeightSource> {
    let mut source = None;
    for cable in cables {
        let cable_source = cable.weight_source?;
        source = Some(match source {
            Some(existing) => combine_weight_source(existing, cable_source),
            None => cable_source,
        });
    }
    source
}

pub fn build_trunk_groups(
    cables: &[MvCable],
    connectors: &[MvConnector],
    racks: &[MvRack],
    panels: &[MvPatchPanel],
    devices: &[MvDevice],
    fabric: &FabricDef,
) -> Result<Vec<MvTrunkGroup>> {
    if cables.is_empty() || connectors.is_empty() || racks.is_empty() {
        return Ok(Vec::new());
    }

    let connector_by_id: std::collections::HashMap<
        &crate::connector_id::ConnectorId,
        &MvConnector,
    > = connectors.iter().map(|conn| (&conn.id, conn)).collect();
    let mut panel_port_to_rack = std::collections::HashMap::<&str, &str>::new();
    for panel in panels {
        for port in panel.ports_front.iter().chain(panel.ports_back.iter()) {
            panel_port_to_rack.insert(port.as_str(), panel.rack_id.as_str());
        }
    }
    let device_port_to_rack = devices
        .iter()
        .filter_map(|device| device.rack_id.as_deref().map(|rack| (device, rack)))
        .flat_map(|(device, rack)| {
            device
                .all_ports()
                .map(move |port| (port.path.as_str(), rack))
        })
        .collect::<std::collections::HashMap<_, _>>();

    let mut grouped = std::collections::BTreeMap::<String, Vec<&MvCable>>::new();
    let mut endpoints = std::collections::BTreeMap::<String, (String, String)>::new();

    for cable in cables {
        let (Some(a), Some(b)) = (
            connector_by_id.get(&cable.connector_a),
            connector_by_id.get(&cable.connector_b),
        ) else {
            continue;
        };
        let (Some(rack_a), Some(rack_b)) = (
            connector_rack_id(a, &panel_port_to_rack, &device_port_to_rack),
            connector_rack_id(b, &panel_port_to_rack, &device_port_to_rack),
        ) else {
            continue;
        };
        if rack_a == rack_b {
            continue;
        }

        let (source, dest) = if rack_a < rack_b {
            (rack_a, rack_b)
        } else {
            (rack_b, rack_a)
        };
        let id = format!("trunk:{source}->{dest}");
        endpoints
            .entry(id.clone())
            .or_insert_with(|| (source.clone(), dest.clone()));
        grouped.entry(id).or_default().push(cable);
    }

    let limits = trunk_limit_policy(fabric);
    let mut groups = Vec::new();

    for (parent_id, trunk_cables) in grouped {
        if !trunk_cables.iter().all(|cable| {
            cable.weight_kg_per_m.is_some()
                && cable.total_weight_kg.is_some()
                && cable.weight_source.is_some()
        }) {
            // A topology without mass-dependent constraints may omit cable mass entirely.
            // Do not manufacture a partial or zero-weight trunk from those unknown values.
            continue;
        }
        let (source, dest) = endpoints
            .get(&parent_id)
            .cloned()
            .unwrap_or_else(|| (String::new(), String::new()));
        let override_weight = matching_trunk_override(
            &parent_id,
            &source,
            &dest,
            &trunk_cables,
            &fabric.trunk_overrides,
        )
        .and_then(|spec| spec.weight_kg_per_m);
        let mass_cables = trunk_cables
            .iter()
            .map(|cable| TrunkMassCable {
                id: cable.id.as_str(),
                weight_kg_per_m: cable.weight_kg_per_m.expect("checked above"),
                total_weight_kg: cable.total_weight_kg.expect("checked above"),
            })
            .collect::<Vec<_>>();
        push_trunk_groups(
            &mut groups,
            &parent_id,
            &source,
            &dest,
            &mass_cables,
            override_weight,
            trunk_source(&trunk_cables).expect("checked above"),
            &limits,
        )?;
    }

    Ok(groups)
}

pub fn resolve_cable_weight(
    cable: &mut MvCable,
    a: &ConnectorDef,
    b: &ConnectorDef,
    fabric: &FabricDef,
) -> Result<()> {
    let override_spec = matching_cable_override(cable, a, b, &fabric.cable_overrides);
    let explicit_class = override_spec
        .and_then(|spec| spec.cable_class.clone())
        .or_else(|| cable.cable_class.clone());
    if let Some(class_id) = explicit_class {
        if !fabric.cable_classes.contains_key(&class_id) {
            return Err(DslError::InvalidTopology(format!(
                "cable '{}' explicitly selects unknown cable class '{}'",
                cable.id, class_id
            )));
        }
        cable.cable_class = Some(class_id);
    } else if let Some((id, _)) = infer_cable_class(cable, a, b, &fabric.cable_classes)? {
        cable.cable_class = Some(id.to_string());
    }

    let class_weight = cable
        .cable_class
        .as_ref()
        .and_then(|class_id| fabric.cable_classes.get(class_id))
        .and_then(|class_spec| class_spec.weight_kg_per_m);

    let resolved = override_spec
        .and_then(|spec| spec.weight_kg_per_m)
        .map(|weight| (weight, MvWeightSource::CableOverride))
        .or_else(|| class_weight.map(|weight| (weight, MvWeightSource::CableClass)));

    let Some((weight, source)) = resolved else {
        if has_mass_limited_pathway(fabric) {
            return Err(DslError::InvalidTopology(format!(
                "cable '{}' (mate_key '{}') requires an authoritative weight_kg_per_m from a \
                 cable class or cable override because the topology declares a mass-limited \
                 pathway",
                cable.id, cable.mate_key
            )));
        }
        cable.weight_kg_per_m = None;
        cable.total_weight_kg = None;
        cable.weight_source = None;
        return Ok(());
    };
    if !weight.is_finite() || weight <= 0.0 {
        return Err(DslError::InvalidTopology(format!(
            "cable '{}' (mate_key '{}') has non-positive or non-finite authoritative \
             weight_kg_per_m {weight}",
            cable.id, cable.mate_key
        )));
    }

    cable.weight_kg_per_m = Some(weight);
    // An unknown length (RT-ARCH-794) has no total mass.
    cable.total_weight_kg = cable.length_m.map(|length| weight * length);
    cable.weight_source = Some(source);
    Ok(())
}

/// Re-derive materialized trunk groups from the view's (independently
/// validated) cables, connectors, racks, panels, and devices with the same
/// projection used by materialization, and require an exact match.
///
/// Trust validators use this so forged trunk mass, split, limit, violation,
/// or unassessed records are rejected (RT-ARCH-135).
pub fn validate_materialized_trunk_groups(
    fabric: &FabricDef,
    view: &MaterializedView,
) -> Result<()> {
    let expected = build_trunk_groups(
        &view.cables,
        &view.connectors,
        &view.racks,
        &view.panels,
        &view.devices,
        fabric,
    )?;
    if expected != view.trunk_groups {
        let first = expected
            .iter()
            .zip(view.trunk_groups.iter())
            .find(|(e, a)| e != a)
            .map(|(e, _)| e.id.clone())
            .unwrap_or_else(|| {
                format!(
                    "count {} != expected {}",
                    view.trunk_groups.len(),
                    expected.len()
                )
            });
        return Err(DslError::InvalidTopology(format!(
            "materialized trunk groups do not match their source projection (first: {first})"
        )));
    }
    Ok(())
}

/// Validate the materialized cable-class and weight projection against the
/// same resolver used by materialization.
///
/// The common no-class/no-override path is allocation-free. Configured
/// classification projects one cable at a time, so validation never retains a
/// second cable-sized model.
pub fn validate_materialized_cable_class_weight_projection(
    fabric: &FabricDef,
    cable: &MvCable,
    a: &ConnectorDef,
    b: &ConnectorDef,
) -> Result<()> {
    if fabric.cable_classes.is_empty()
        && fabric.cable_overrides.is_empty()
        && !has_mass_limited_pathway(fabric)
    {
        if cable.cable_class.is_none()
            && cable.weight_kg_per_m.is_none()
            && cable.total_weight_kg.is_none()
            && cable.weight_source.is_none()
        {
            return Ok(());
        }
        return Err(DslError::InvalidTopology(format!(
            "cable '{}' carries class or weight metadata without a source class, override, or mass-limited pathway",
            cable.id
        )));
    }

    let mut expected = cable.clone();
    expected.cable_class = None;
    expected.weight_kg_per_m = None;
    expected.total_weight_kg = None;
    expected.weight_source = None;
    resolve_cable_weight(&mut expected, a, b, fabric)?;

    let exact_float = |left: Option<f64>, right: Option<f64>| match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left.to_bits() == right.to_bits(),
        _ => false,
    };
    if cable.cable_class != expected.cable_class
        || !exact_float(cable.weight_kg_per_m, expected.weight_kg_per_m)
        || !exact_float(cable.total_weight_kg, expected.total_weight_kg)
        || cable.weight_source != expected.weight_source
    {
        return Err(DslError::InvalidTopology(format!(
            "cable '{}' class and weight metadata does not match its source projection",
            cable.id
        )));
    }
    Ok(())
}

/// Cables whose authored length is explicitly unknown (RT-ARCH-794): every
/// physical segment of a connection with `length_unknown` whose mated
/// connectors carry no length. Materialization leaves their length unknown
/// instead of inferring it from connector positions.
pub fn unknown_length_cable_ids(fabric: &FabricDef) -> std::collections::BTreeSet<&str> {
    unknown_length_cables(fabric).into_keys().collect()
}

/// [`unknown_length_cable_ids`] with each cable's authored reason.
pub fn unknown_length_cables(fabric: &FabricDef) -> std::collections::BTreeMap<&str, &str> {
    let unlengthed: std::collections::BTreeSet<&str> = fabric
        .connectors
        .iter()
        .filter(|connector| connector.length_m.is_none())
        .filter_map(|connector| connector.mate_key.as_deref())
        .collect();
    fabric
        .connections
        .iter()
        .filter_map(|connection| {
            let reason = connection.length_unknown.as_deref()?;
            Some(
                connection
                    .segment_cable_ids
                    .iter()
                    .map(move |id| (id.as_str(), reason)),
            )
        })
        .flatten()
        .filter(|(id, _)| unlengthed.contains(id))
        .collect()
}

/// Validate a materialized cable length against the exact materialization
/// method and defaults that produced it. `authored_unknown` says the cable is
/// in [`unknown_length_cable_ids`]: its length must then be unknown, and any
/// other cable's length must be the exact projection.
pub fn validate_materialized_cable_length_projection(
    cable: &MvCable,
    a: &ConnectorDef,
    b: &ConnectorDef,
    defaults: MaterializeDefaults,
    authored_unknown: bool,
) -> Result<()> {
    if authored_unknown {
        return match cable.length_m {
            None => Ok(()),
            Some(length) => Err(DslError::InvalidTopology(format!(
                "cable '{}' has length {length}m but its authored length is unknown",
                cable.id
            ))),
        };
    }
    let expected = materialized_cable_length_m(a, b, defaults)?;
    match cable.length_m {
        Some(length) if length.to_bits() == expected.to_bits() => Ok(()),
        Some(length) => Err(DslError::InvalidTopology(format!(
            "cable '{}' length {length}m does not match exact source projection {expected}m",
            cable.id
        ))),
        None => Err(DslError::InvalidTopology(format!(
            "cable '{}' length is unknown but its source projects {expected}m",
            cable.id
        ))),
    }
}

/// Derive the exact cable length produced for a source connector pair under
/// the supplied materialization policy.
///
/// Translation validators should use this function instead of reconstructing
/// default length semantics: `length_method` and `slack_pct` are meaningful
/// whenever neither connector owns an explicit stock length.
pub fn materialized_cable_length_m(
    a: &ConnectorDef,
    b: &ConnectorDef,
    defaults: MaterializeDefaults,
) -> Result<f64> {
    cable_length_m(a, b, defaults)
}

/// Validate expanded connector position labels using the materializer-owned
/// template semantics.
pub fn validate_materialized_connector_position_labels(
    source: &ConnectorDef,
    rendered: &MvConnector,
    catalog: &BTreeMap<String, crate::breakout::ConnectorSpec>,
) -> Result<()> {
    let capacity = connector_position_count(source, catalog)?;
    let matches = match (
        source.label_positions.as_deref(),
        rendered.position_labels.as_deref(),
    ) {
        (None, None) => true,
        (Some(template), Some(labels)) if labels.len() == usize::from(capacity) => {
            labels.iter().enumerate().all(|(position, actual)| {
                actual
                    == &format_label(
                        template,
                        source,
                        u8::try_from(position).expect("position is bounded by u8 capacity"),
                    )
            })
        }
        _ => false,
    };
    if !matches {
        return Err(DslError::InvalidTopology(format!(
            "materialized connector '{}' position labels do not match the authored template",
            source.id
        )));
    }
    Ok(())
}

pub fn combine_weight_source(a: MvWeightSource, b: MvWeightSource) -> MvWeightSource {
    match (a, b) {
        (MvWeightSource::CableOverride, _) | (_, MvWeightSource::CableOverride) => {
            MvWeightSource::CableOverride
        }
        (MvWeightSource::TrunkOverride, _) | (_, MvWeightSource::TrunkOverride) => {
            MvWeightSource::TrunkOverride
        }
        (MvWeightSource::CableClass, MvWeightSource::CableClass) => MvWeightSource::CableClass,
    }
}

/// Position count of a persisted connector through the design's catalog
/// (the tolerant persisted-model lookup, RT-ARCH-766).
pub fn connector_position_count(
    conn: &ConnectorDef,
    catalog: &BTreeMap<String, crate::breakout::ConnectorSpec>,
) -> Result<u8> {
    crate::connector_geometry::connector_position_count(catalog, &conn.connector_type)
        .map_err(|error| DslError::InvalidTopology(error.to_string()))
}

pub fn cable_length_m(
    a: &ConnectorDef,
    b: &ConnectorDef,
    defaults: MaterializeDefaults,
) -> Result<f64> {
    fn validate_position(connector: &ConnectorDef, position: PositionDef) -> Result<PositionDef> {
        if !position.x.is_finite() || !position.y.is_finite() || !position.z.is_finite() {
            return Err(DslError::InvalidTopology(format!(
                "Cable position for connector '{}' must contain only finite coordinates",
                connector.id
            )));
        }
        Ok(position)
    }

    if let Some(length) = crate::cable_geometry::exact_authored_pair_length(a, b)
        .map_err(|error| DslError::InvalidTopology(error.to_string()))?
    {
        return Ok(length.meters());
    }

    let pos_a = validate_position(
        a,
        a.position.ok_or_else(|| {
            DslError::InvalidTopology(format!("No length or position for connector '{}'", a.id))
        })?,
    )?;
    let pos_b = validate_position(
        b,
        b.position.ok_or_else(|| {
            DslError::InvalidTopology(format!("No length or position for connector '{}'", b.id))
        })?,
    )?;

    if !defaults.slack_pct.is_finite() || defaults.slack_pct < 0.0 {
        return Err(DslError::InvalidTopology(format!(
            "Materialization slack_pct must be finite and non-negative, got {}",
            defaults.slack_pct
        )));
    }

    let base = match defaults.length_method {
        LengthMethod::Euclidean => {
            let dx = pos_a.x - pos_b.x;
            let dy = pos_a.y - pos_b.y;
            let dz = pos_a.z - pos_b.z;
            (dx * dx + dy * dy + dz * dz).sqrt()
        }
        LengthMethod::Manhattan => {
            (pos_a.x - pos_b.x).abs() + (pos_a.y - pos_b.y).abs() + (pos_a.z - pos_b.z).abs()
        }
    };

    let policy_distance_m = base * (1.0 + defaults.slack_pct);
    let length =
        crate::cable_geometry::minimum_reach_for_distance(policy_distance_m).map_err(|error| {
            DslError::InvalidTopology(format!(
                "Inferred cable length between '{}' and '{}' is invalid: {error}",
                a.id, b.id
            ))
        })?;
    Ok(length.meters())
}

pub fn format_label(template: &str, conn: &ConnectorDef, pos: u8) -> String {
    template
        .replace("{pos}", &pos.to_string())
        .replace("{id}", &conn.id.to_string())
        .replace("{label}", conn.label.as_deref().unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = include_str!("materialized.rs");

    /// Public functions this schema module may expose: strict decoding, the
    /// schema-local validators, and the single definitions of the projection
    /// rules those validators re-derive (shared with the fabric-engine
    /// materialization owner, never duplicated there).
    const PUBLIC_FUNCTIONS: &[&str] = &[
        "materialized_binary_cable_capability",
        "validate_materialized_identities",
        "validate_materialized_rack_placements",
        "validate_rack_placement_records",
        // RT-ARCH-088 fail-closed absence binding, shared by the strict
        // reader and the construction owner.
        "unbound_rack_elevation_absences",
        "validate_materialized_trunk_groups",
        "validate_materialized_cable_class_weight_projection",
        "validate_materialized_cable_length_projection",
        "unknown_length_cable_ids",
        "unknown_length_cables",
        "validate_materialized_connector_position_labels",
        "materialized_cable_length_m",
        "selector_matches_any",
        "trunk_limit_policy",
        "push_trunk_groups",
        "build_trunk_groups",
        "resolve_cable_weight",
        "combine_weight_source",
        "connector_position_count",
        "cable_length_m",
        "format_label",
    ];

    /// RT-ARCH-760: the binary-map ends are checked against one index of the cables and
    /// connectors, so each row is visited once, not once per map.
    #[test]
    fn binary_map_ends_are_checked_against_one_index_of_the_rows() {
        use crate::scan_visits::{take, Scan};
        const MAPS: usize = 200;
        let mut maps = crate::binary_cable_map::BinaryCablePositionMaps::new();
        let mut cables = Vec::new();
        let mut connectors = Vec::new();
        for map in 0..MAPS {
            let (a, b) = (format!("c{map}a"), format!("c{map}b"));
            for end in [&a, &b] {
                connectors.push(
                    serde_json::from_value::<MvConnector>(serde_json::json!({
                        "id": end, "connector_type": "Mpo8", "capacity": 8, "bind_port": null,
                        "position": null, "mate_key": null, "bundle": null, "label": null,
                        "position_labels": null, "part": null, "medium": "fiber"
                    }))
                    .unwrap(),
                );
            }
            cables.push(
                serde_json::from_value::<MvCable>(serde_json::json!({
                    "id": format!("cable{map}"), "connector_a": a, "connector_b": b,
                    "strand_count": 8, "length_m": 1.0, "bundle": null,
                    "mate_key": format!("m{map}"), "part": null, "medium": "fiber"
                }))
                .unwrap(),
            );
            let strands = (0..8)
                .map(|p| {
                    serde_json::json!({
                        "a": {"terminal": a, "position": p}, "b": {"terminal": b, "position": p}
                    })
                })
                .collect::<Vec<_>>();
            maps.insert(
                format!("owner{map}"),
                serde_json::from_value(serde_json::json!({
                    "schema_version": 1, "specification_id": "spec",
                    "specification_revision": "1", "connector_a": a, "connector_b": b,
                    "strands": strands
                }))
                .unwrap(),
            );
        }
        take(Scan::BinaryMapRows);
        validate_binary_map_ends(&maps, &cables, &connectors).unwrap();
        let visits = take(Scan::BinaryMapRows);
        assert!(
            visits <= cables.len() + connectors.len(),
            "{visits} row visits for {MAPS} maps over {} cables and {} connectors",
            cables.len(),
            connectors.len()
        );
        // The index still refuses what the scans refused.
        let mut doubled = cables.clone();
        doubled.push(cables[0].clone());
        assert!(validate_binary_map_ends(&maps, &doubled, &connectors).is_err());
        let mut wrong = connectors.clone();
        wrong[0].capacity = 12;
        assert!(validate_binary_map_ends(&maps, &cables, &wrong).is_err());
    }

    /// RT-ARCH-814 step 4b.3g: a panel states exactly one of a height and a position in a module
    /// tray of its own rack; positions are below the tray's module count and not shared.
    #[test]
    fn a_panel_states_exactly_one_of_a_height_and_a_place_in_a_module_tray() {
        let panel = |id: &str, rack: &str, height: Option<u32>, tray: Option<(&str, u32)>| {
            let mut value = serde_json::json!({
                "id": id, "rack_id": rack, "positions": 1, "connector_type": "Mpo12",
                "panel_type": "t", "label": null, "ports_front": [], "ports_back": []
            });
            if let Some(height) = height {
                value["height_u"] = height.into();
            }
            if let Some((tray, position)) = tray {
                value["tray"] = serde_json::json!({"tray_id": tray, "position": position});
            }
            serde_json::from_value::<MvPatchPanel>(value).unwrap()
        };
        let tray = |path: &str, rack: &str, positions: u32| -> crate::RackEquipmentDef {
            serde_json::from_value(serde_json::json!({
                "path": path, "rack_path": rack, "role": "module_tray", "height_u": 1,
                "part": null, "module_positions": positions
            }))
            .unwrap()
        };
        let equipment = vec![tray("r0/t0", "r0", 2), tray("r1/t0", "r1", 2)];
        let ok = vec![
            panel("a", "r0", None, Some(("r0/t0", 0))),
            panel("b", "r0", None, Some(("r0/t0", 1))),
            // A panel mounted directly in the rack keeps its own height (several rack units).
            panel("c", "r0", Some(3), None),
        ];
        validate_panel_trays(&equipment, &ok).unwrap();
        let wrong: [(&str, Vec<MvPatchPanel>); 6] = [
            (
                "a third module in a tray of two",
                vec![panel("a", "r0", None, Some(("r0/t0", 2)))],
            ),
            (
                "two modules at one position",
                vec![
                    panel("a", "r0", None, Some(("r0/t0", 0))),
                    panel("b", "r0", None, Some(("r0/t0", 0))),
                ],
            ),
            (
                "a tray of another rack",
                vec![panel("a", "r0", None, Some(("r1/t0", 0)))],
            ),
            (
                "an unknown tray",
                vec![panel("a", "r0", None, Some(("r0/none", 0)))],
            ),
            (
                "a height and a tray",
                vec![panel("a", "r0", Some(1), Some(("r0/t0", 0)))],
            ),
            ("neither", vec![panel("a", "r0", None, None)]),
        ];
        for (what, panels) in wrong {
            assert!(validate_panel_trays(&equipment, &panels).is_err(), "{what}");
        }
        // A tray that is not a module tray (a passive power shelf) holds nothing.
        let power: crate::RackEquipmentDef = serde_json::from_value(serde_json::json!({
            "path": "r0/t0", "rack_path": "r0", "role": "power", "height_u": 1, "part": null
        }))
        .unwrap();
        assert!(
            validate_panel_trays(&[power], &[panel("a", "r0", None, Some(("r0/t0", 0)))]).is_err()
        );
        // The module count is stated exactly for a module tray and positively.
        let racks: Vec<MvRack> = ["r0", "r1"]
            .iter()
            .map(|id| {
                serde_json::from_value(serde_json::json!({
                    "id": id, "row": null, "position": null, "rack_type": "std"
                }))
                .unwrap()
            })
            .collect();
        validate_rack_equipment_owners(&equipment, &racks, &[], &ok).unwrap();
        let mut no_count = equipment.clone();
        no_count[0].module_positions = None;
        assert!(validate_rack_equipment_owners(&no_count, &racks, &[], &ok).is_err());
        let mut zero = equipment.clone();
        zero[0].module_positions = Some(0);
        assert!(validate_rack_equipment_owners(&zero, &racks, &[], &ok).is_err());
    }

    /// RT-ARCH-760: rack equipment owners are checked against one index of the racks, devices
    /// and panels.
    #[test]
    fn rack_equipment_owners_are_checked_against_one_index_of_the_rows() {
        use crate::scan_visits::{take, Scan};
        const RACKS: usize = 40;
        const DEVICES: usize = 200;
        let racks: Vec<MvRack> = (0..RACKS)
            .map(|rack| {
                serde_json::from_value(serde_json::json!({
                    "id": format!("rack{rack}"), "row": null, "position": null,
                    "rack_type": "std"
                }))
                .unwrap()
            })
            .collect();
        let devices: Vec<MvDevice> = (0..DEVICES)
            .map(|device| {
                serde_json::from_value(serde_json::json!({
                    "path": format!("dev{device}"), "name": "d", "device_type": "server",
                    "node_kind": "compute", "tier": null, "rack_id": null, "num_ports": 0,
                    "ports": [], "position": null, "part": null
                }))
                .unwrap()
            })
            .collect();
        let equipment: Vec<crate::RackEquipmentDef> = (0..300)
            .map(|item| {
                serde_json::from_value(serde_json::json!({
                    "path": format!("pdu{item}"), "rack_path": format!("rack{}", item % RACKS),
                    "role": "power", "height_u": 1, "part": null
                }))
                .unwrap()
            })
            .collect();
        take(Scan::RackEquipmentRows);
        validate_rack_equipment_owners(&equipment, &racks, &devices, &[]).unwrap();
        let visits = take(Scan::RackEquipmentRows);
        assert!(
            visits <= RACKS + DEVICES,
            "{visits} row visits for {} items over {RACKS} racks and {DEVICES} devices",
            equipment.len()
        );
        let mut unowned = equipment.clone();
        unowned[7].rack_path = "no-such-rack".into();
        assert!(validate_rack_equipment_owners(&unowned, &racks, &devices, &[]).is_err());
        let mut clash = equipment.clone();
        clash[7].path = "dev3".into();
        assert!(validate_rack_equipment_owners(&clash, &racks, &devices, &[]).is_err());
    }

    fn mv_cable(index: usize) -> MvCable {
        serde_json::from_value(serde_json::json!({
            "id": format!("cable{index}"), "connector_a": format!("c{index}a"),
            "connector_b": format!("c{index}b"), "strand_count": 8, "length_m": 1.0,
            "bundle": "bundle", "mate_key": format!("m{index}"), "part": null,
            "medium": "fiber", "cable_class": "dac"
        }))
        .unwrap()
    }

    fn connector_def(id: &str) -> ConnectorDef {
        serde_json::from_value(serde_json::json!({
            "id": id, "connector_type": "Mpo8", "bind_port": null, "position": null,
            "mate_key": null, "bundle_name": null, "label": null, "label_positions": null,
            "length_m": null, "part": null, "medium": "fiber"
        }))
        .unwrap()
    }

    /// RT-ARCH-760: choosing a cable's override allocates nothing, with or without overrides.
    #[test]
    fn a_cable_override_is_matched_without_allocating_per_cable() {
        use crate::alloc_count::allocations_during;
        const CABLES: usize = 500;
        let cables: Vec<(MvCable, ConnectorDef, ConnectorDef)> = (0..CABLES)
            .map(|index| {
                (
                    mv_cable(index),
                    connector_def(&format!("c{index}a")),
                    connector_def(&format!("c{index}b")),
                )
            })
            .collect();
        let none: Vec<CableWeightOverrideSpec> = Vec::new();
        let some = vec![
            CableWeightOverrideSpec {
                selector: "ZZZ-*-Unmatched".into(),
                ..Default::default()
            },
            CableWeightOverrideSpec {
                selector: "*Cable499".into(),
                cable_class: Some("dac".into()),
                ..Default::default()
            },
        ];
        for (overrides, matches) in [(&none, 0), (&some, 1)] {
            let (found, allocations) = allocations_during(|| {
                cables
                    .iter()
                    .filter(|(cable, a, b)| {
                        matching_cable_override(cable, a, b, overrides).is_some()
                    })
                    .count()
            });
            assert_eq!(found, matches);
            assert_eq!(
                allocations,
                0,
                "{allocations} allocations for {CABLES} cables and {} overrides",
                overrides.len()
            );
        }
        // Selectors still match case-insensitively, by wildcard, on any candidate.
        let (cable, a, b) = &cables[7];
        for selector in [
            "CABLE7", "m7", "*C7A", "c7b*", "bundle", "dac", "c*7*a", "*",
        ] {
            let overrides = [CableWeightOverrideSpec {
                selector: selector.into(),
                ..Default::default()
            }];
            assert!(
                matching_cable_override(cable, a, b, &overrides).is_some(),
                "{selector}"
            );
        }
        for selector in ["cable", "7", "c8*", "*b7", "bundle2", "dac*x"] {
            let overrides = [CableWeightOverrideSpec {
                selector: selector.into(),
                ..Default::default()
            }];
            assert!(
                matching_cable_override(cable, a, b, &overrides).is_none(),
                "{selector}"
            );
        }
    }

    /// RT-ARCH-760: comparing the expected and persisted trunk groups does not serialize them.
    #[test]
    fn trunk_groups_compare_without_allocating() {
        use crate::alloc_count::allocations_during;
        let groups: Vec<MvTrunkGroup> = (0..100)
            .map(|index| MvTrunkGroup {
                id: format!("trunk{index}"),
                parent_id: None,
                source_rack_id: Some("a".into()),
                dest_rack_id: Some("b".into()),
                cables: (0..20).map(|cable| format!("t{index}c{cable}")).collect(),
                cable_count: 20,
                weight_kg_per_m: 1.5,
                total_weight_kg: 30.0,
                weight_source: MvWeightSource::CableClass,
                max_bundle_kg_per_m: None,
                split_index: 0,
                split_count: 1,
                violations: Vec::new(),
                unassessed: Vec::new(),
            })
            .collect();
        let same = groups.clone();
        let (equal, allocations) = allocations_during(|| groups == same);
        assert!(equal);
        assert_eq!(allocations, 0, "{allocations} allocations for 100 groups");
        let mut forged = groups.clone();
        forged[50].total_weight_kg = 31.0;
        assert!(groups != forged);
        forged = groups.clone();
        forged[99].cables[19].push('x');
        assert!(groups != forged);
        assert!(groups[..] != groups[..99]);
    }

    /// RT-ARCH-066 box 2: the module keeps schemas, codecs and validators and
    /// exposes no `FabricDef -> MaterializedView` construction entry point.
    #[test]
    fn schema_module_has_no_construction_entry_points() {
        let source = SOURCE.split("#[cfg(test)]\nmod tests {").next().unwrap();
        let public = source
            .lines()
            .filter_map(|line| line.strip_prefix("pub fn "))
            .map(|rest| {
                rest.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .next()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        let unexpected = public
            .iter()
            .filter(|name| !PUBLIC_FUNCTIONS.contains(name))
            .collect::<Vec<_>>();
        assert!(
            unexpected.is_empty(),
            "construction entry points: {unexpected:?}"
        );
        for name in ["materialize", "materialize_base_only", "materialize_yaml"] {
            assert!(
                !source.contains(&format!("fn {name}(")),
                "fabric-dsl declares `{name}`"
            );
        }
    }
}

/// Neutral name for the position-continuity projection used by native consumers.

impl MvCable {
    pub fn position_count(&self) -> u16 {
        self.strand_count
    }
}
impl MaterializedView {
    pub fn positions(&self) -> &[MvPosition] {
        &self.strands
    }

    /// The port path of `device_path` whose vendor faceplate label is exactly `label`
    /// (RT-ARCH-813). A device with no numbering, or a label it does not carry, is an error;
    /// nothing is inferred from the label's shape.
    pub fn resolve_faceplate_label(
        &self,
        device_path: &str,
        label: &str,
    ) -> std::result::Result<String, crate::faceplate_numbering::FaceplateLabelError> {
        crate::faceplate_numbering::resolve_faceplate_label(
            &self.faceplate_labels,
            device_path,
            label,
        )
    }
}

/// Source compatibility for retiring strand-named consumers.
pub type MvStrand = MvPosition;
