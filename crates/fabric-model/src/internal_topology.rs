//! Explicit internal connectivity carried by the canonical materialized view.
//!
//! Capacity values are authored model inputs, never derived from PCIe labels.
//! Empty resource lists deliberately leave a link's service capacity unknown.
mod logical_links;
mod shared;
pub use logical_links::{LogicalLinkRef, LogicalLinks, PlacedLogicalLinks, ScopedPath};
pub use shared::{SharedTopology, TopologyInterner};

use crate::types::{GraphHierarchyIndex, GraphHierarchyNodeDef};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

thread_local! {
    static TOPOLOGY_PREPARATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count of whole-topology preparations (`prepare_fabric`) made by the calling thread. A build
/// or validate of one immutable fabric is expected to prepare it once or twice, not once per
/// consumer; callers that guard that bound read the difference of two readings.
pub fn topology_preparations() -> usize {
    TOPOLOGY_PREPARATIONS.with(|count| count.get())
}

#[cfg(test)]
thread_local! {
    static INTRINSIC_VALIDATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LOGICAL_BINDING_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static TOPOLOGY_VALIDATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    Hdd,
    StorageController,
    PcieRootComplex,
    PcieBridge,
    Cpu,
    MemoryController,
    Memory,
    Nic,
    Gpu,
    Switch,
    Crossbar,
    NvSwitch,
    Socket,
    CpuPackage,
    Die,
    Core,
    MemoryModule,
    MemoryChip,
    PcieSwitch,
    NicController,
    StorageDevice,
    NetworkAsic,
    GpuPackage,
    Board,
    ConnectorCage,
    Transceiver,
    Connector,
    InternalLink,
    SharedBus,
    Component,
    Computer,
}

impl ComponentKind {
    /// A component whose node is its device in the physical hierarchy (a computer or a switch).
    /// The one place the pair is named (RT-ARCH-989).
    pub fn is_device(&self) -> bool {
        matches!(self, Self::Computer | Self::Switch)
    }

    /// Whether a part of this kind may state that it forwards. A switch, a computer and an
    /// NVLink GPU are devices with their own rules; a link or a bus joins its terminals already;
    /// a NIC, a transceiver and a connector are graph kinds that own no forwarding hub.
    pub fn may_forward(&self) -> bool {
        use ComponentKind as K;
        matches!(
            self,
            K::Hdd
                | K::StorageController
                | K::PcieRootComplex
                | K::PcieBridge
                | K::Cpu
                | K::MemoryController
                | K::Memory
                | K::Socket
                | K::CpuPackage
                | K::Die
                | K::Core
                | K::MemoryModule
                | K::MemoryChip
                | K::PcieSwitch
                | K::NicController
                | K::StorageDevice
                | K::NetworkAsic
                | K::Board
                | K::ConnectorCage
                | K::Component
        )
    }
}

impl TopologyComponent {
    /// A chip whose terminals the NVLink projection joins by its own crossbar: a forwarding
    /// network ASIC with only NVLink terminals. Its hub is that crossbar, so no second hub is
    /// built for it.
    pub fn is_nvlink_chip(&self) -> bool {
        self.forwarding.is_some()
            && self.kind == ComponentKind::NetworkAsic
            && !self.ports.is_empty()
            && self.ports.iter().all(|port| {
                self.port_modes.get(port).is_some_and(|modes| {
                    !modes.is_empty() && modes.iter().all(|mode| mode.protocol == "nvlink")
                })
            })
    }

    /// Whether this part is a conductor: a link or a bus, a connection between terminals that a
    /// trace reports as one hop with its medium and length (RT-ARCH-799).
    pub fn is_conductor(&self) -> bool {
        matches!(
            self.kind,
            ComponentKind::InternalLink | ComponentKind::SharedBus
        )
    }

    /// The protocol the conductor carries, as the model names its medium: the first mode of its
    /// first terminal. `None` for a part with no terminal mode.
    pub fn medium(&self) -> Option<&str> {
        self.port_modes
            .values()
            .flatten()
            .map(|mode| mode.protocol.as_str())
            .next()
    }

    /// Whether the graph joins all of this part's terminals through one hub of its own: a link
    /// or a bus, or a part whose specification says it forwards (RT-ARCH-799, RT-ARCH-802).
    pub fn joins_terminals(&self) -> bool {
        self.is_conductor() || (self.forwarding.is_some() && !self.is_nvlink_chip())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PcieFacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lanes: Option<u8>,
}

impl PcieFacts {
    /// Validate configured labels without deriving rate or service capacity.
    pub fn validate(&self) -> Result<(), String> {
        if self.generation == Some(0)
            || self
                .lanes
                .is_some_and(|n| ![1, 2, 4, 8, 16, 32].contains(&n))
        {
            return Err("invalid component PCIe facts".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyComponent {
    /// Explicit logical forwarding capability; omission creates no internal paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarding: Option<PortForwarding>,
    pub id: String,
    pub kind: ComponentKind,
    #[serde(default)]
    pub ports: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcie: Option<PcieFacts>,
    /// Exact physical containment, independent of component label spelling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_component: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_bytes: Option<u64>,
    /// Declared package/core population; does not identify individual cores or OS CPUs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_count: Option<u64>,
    /// Configured execution ordinal of this exact GPU, unique within its owner.
    /// Authored only; never derived from labels, slots or device-level facts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_cuda_ordinal: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specification_id: Option<String>,
    /// Supported terminal modes are not aggregate configured device bandwidth.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub port_modes: BTreeMap<String, Vec<InterfaceMode>>,
    /// Exact length of an internal link (a board trace, a bond wire), held as whole nanometers
    /// exactly as a cable's is ([`crate::ConnectionDef::length_nm`], RT-ARCH-797). `None` when the
    /// link states no length, or when [`Self::length_unknown`] gives the authored reason the
    /// length is not known (RT-ARCH-794); never a placeholder. Only a link component carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_nm: Option<crate::length::Length>,
    /// Why the length is explicitly unknown, as authored; the same field a cable has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_unknown: Option<String>,
    /// Where this part sits on its board, as authored by `RT_PLACEMENT` (RT-ARCH-812).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<ComponentPlacement>,
    /// Terminals declared intentionally unconnected by `RT_NO_CONNECT` (RT-ARCH-812), sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_connect: Vec<String>,
}

/// Which face of its board a part is mounted on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacementSide {
    Top,
    Bottom,
}

impl PlacementSide {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

/// Exact decimal degrees of whole micro-degrees, such as `-90.5` for `-90_500_000`.
pub fn format_micro_degrees(udeg: i64) -> String {
    let sign = if udeg < 0 { "-" } else { "" };
    let magnitude = udeg.unsigned_abs();
    let (whole, fraction) = (magnitude / 1_000_000, magnitude % 1_000_000);
    if fraction == 0 {
        format!("{sign}{whole}")
    } else {
        let fraction = format!("{fraction:06}");
        format!("{sign}{whole}.{}", fraction.trim_end_matches('0'))
    }
}

/// Authored placement of a part in its board's frame (RT-ARCH-812). Exact: whole nanometers
/// and whole micro-degrees, in the author's axes (nothing is converted or normalized).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentPlacement {
    pub x_nm: i64,
    pub y_nm: i64,
    pub rotation_udeg: i64,
    pub side: PlacementSide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortForwarding {
    AllPorts,
}

/// Native supported interface facts; no HDL parameter or parser dependency.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InterfaceMode {
    pub protocol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lanes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_bps: Option<u64>,
    /// Voltage range of a `power` mode in millivolts (RT-ARCH-387); absent for every other
    /// protocol, so a model without power keeps its bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_min_mv: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_max_mv: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_limit_ma: Option<u64>,
}

/// `port: None` preserves the resolution of legacy component attachment edges.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyEndpoint {
    pub component: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceResource {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_bytes_per_second: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyLink {
    pub id: String,
    pub from: TopologyEndpoint,
    pub to: TopologyEndpoint,
    pub medium: String,
    #[serde(default)]
    pub bidirectional: bool,
    /// Each listed resource services one byte for every payload byte traversing this link.
    /// Repeated use on different links/stages is accumulated, not deduplicated.
    #[serde(default)]
    pub resources: Vec<String>,
}

/// Direction relative to the two endpoints as stored. Physical incidence can be
/// inspected at either end, while forwarding must follow the allowed direction.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum EdgeFlow {
    #[default]
    Both,
    Forward,
    Reverse,
}

impl EdgeFlow {
    pub fn permits(self, forward: bool) -> bool {
        self == Self::Both || (self == Self::Forward) == forward
    }
}

impl TopologyComponent {
    /// A permitted step from a port into its forwarding hub, or out to the port.
    pub fn set_hub_directions(
        &self,
        edges: &mut BTreeMap<String, EdgeFlow>,
        mut direction: impl FnMut(&str) -> Option<EdgeFlow>,
    ) {
        for port in &self.ports {
            if let Some(flow) = direction(port) {
                edges.insert(
                    format!("{}/net/{}", self.id, crate::identifier_escape::escape(port)),
                    flow,
                );
            }
        }
    }
}

impl TopologyTemplate {
    /// A physical conductor attachment names its own port first at either end.
    /// The inlet accepts traffic from the peer and forwards it into the hub.
    /// An ordinary one-way topology link follows its declared endpoint order.
    pub fn directed_edges(&self) -> BTreeMap<String, EdgeFlow> {
        let mut directed = BTreeMap::new();
        if self.links.iter().all(|link| link.bidirectional) {
            return directed;
        }
        let parts: HashMap<_, _> = self
            .components
            .iter()
            .map(|part| (part.id.as_str(), part))
            .collect();
        let mut conductors = BTreeSet::new();
        for link in self.links.iter().filter(|link| !link.bidirectional) {
            let from = &link.from;
            let conductor = parts
                .get(from.component.as_str())
                .filter(|part| part.kind == ComponentKind::InternalLink);
            let inlet = conductor.is_some_and(|part| part.ports.first() == from.port.as_ref());
            directed.insert(
                link.id.clone(),
                if inlet {
                    EdgeFlow::Reverse
                } else {
                    EdgeFlow::Forward
                },
            );
            if let Some(part) = conductor {
                conductors.insert(part.id.as_str());
            }
        }
        for id in conductors {
            let part = parts[id];
            part.set_hub_directions(&mut directed, |port| {
                Some(if part.ports.first().is_some_and(|first| first == port) {
                    EdgeFlow::Forward
                } else {
                    EdgeFlow::Reverse
                })
            });
        }
        directed
    }
}

/// Authored NUMA grouping, scoped to one topology instance's owner.
/// Socket/domain IDs are model identities, never OS node IDs or observations.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfiguredNumaTopology {
    /// Declared socket identities; no socket is inferred from a component name.
    pub sockets: Vec<String>,
    /// Partial configurations are allowed. Unassigned components remain unknown.
    pub domains: Vec<ConfiguredNumaDomain>,
    /// Explicit CPU cache instances shared by owner-local CPU components.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub caches: Vec<ConfiguredCpuCache>,
}

/// Cache functional kind for a configured CPU cache instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfiguredCacheKind {
    Instruction,
    Data,
    Unified,
}

/// Explicit CPU cache instance shared by owner-local CPU components.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfiguredCpuCache {
    pub id: String,
    pub level: std::num::NonZeroU8,
    pub kind: ConfiguredCacheKind,
    pub cpu_components: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_bytes: Option<std::num::NonZeroU64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_bytes: Option<std::num::NonZeroU64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sets: Option<std::num::NonZeroU64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ways: Option<std::num::NonZeroU64>,
}

/// Explicit CPU and memory membership in one configured NUMA domain.
/// A component may represent a logical group; membership does not enumerate
/// cores/DIMMs or establish capacity, distances, device affinity or residency.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfiguredNumaDomain {
    pub id: String,
    pub socket_id: String,
    #[serde(default)]
    pub cpu_components: Vec<String>,
    #[serde(default)]
    pub memory_components: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub device_components: Vec<String>,
    /// Physical socket instance; configured socket_id remains a distinct identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket_component: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyTemplate {
    pub components: Vec<TopologyComponent>,
    #[serde(default)]
    pub resources: Vec<ServiceResource>,
    pub links: Vec<TopologyLink>,
    /// Absent on legacy inputs; empty/partial declarations imply no membership
    /// beyond the component references explicitly present in each domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_numa: Option<ConfiguredNumaTopology>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FabricBinding {
    pub endpoint: TopologyEndpoint,
    pub fabric_port_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyInstanceSpec {
    pub owner_path: String,
    pub template: String,
    #[serde(default)]
    pub bindings: Vec<FabricBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FabricTransit {
    pub id: String,
    pub from_port: String,
    pub to_port: String,
    #[serde(default)]
    pub bidirectional: bool,
    #[serde(default)]
    pub resources: Vec<String>,
}

/// The two ends of a link in a fixed order, so either direction finds the same entry.
fn unordered_ends<'a>(from: &'a str, to: &'a str) -> (&'a str, &'a str) {
    if from <= to {
        (from, to)
    } else {
        (to, from)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FabricLinkServices {
    pub from_port: String,
    pub to_port: String,
    #[serde(default)]
    pub resources: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FabricServices {
    #[serde(default)]
    pub resources: Vec<ServiceResource>,
    #[serde(default)]
    pub transits: Vec<FabricTransit>,
    #[serde(default)]
    pub links: Vec<FabricLinkServices>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InternalTopologySpec {
    #[serde(default)]
    pub templates: BTreeMap<String, TopologyTemplate>,
    #[serde(default)]
    pub instances: Vec<TopologyInstanceSpec>,
    /// Catalog-derived tray templates instantiated by explicit structural tray references.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub catalog_templates: BTreeSet<String>,
    #[serde(default)]
    pub fabric: FabricServices,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InternalTopologyInstance {
    pub owner_path: String,
    pub template: String,
    pub topology: SharedTopology,
    #[serde(default)]
    pub bindings: Vec<FabricBinding>,
    /// Terminals of this instance's components (or of a device it carries) that a fabric
    /// connection ends on and that are not a port of a device or a panel: the end of a cord on
    /// a UPS, of a cable on a storage device, or on a device terminal nothing enumerates
    /// (RT-ARCH-799). Each is a `terminal` vertex of the graph, at the path `{component
    /// path}/{port}`. Omitted when empty, so a model without such ends keeps its bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fabric_terminals: Vec<TopologyEndpoint>,
}

impl InternalTopologyInstance {
    /// The vertex path of the fabric terminal `endpoint` of this instance.
    pub fn fabric_terminal_path(&self, endpoint: &TopologyEndpoint) -> Option<String> {
        let port = endpoint.port.as_deref()?;
        Some(format!(
            "{}/{}",
            crate::internal_graph::component_path(&self.owner_path, &endpoint.component),
            crate::identifier_escape::escape(port)
        ))
    }

    /// The vertex path of the fabric terminal `endpoint` and the node that owns it: its
    /// component's node when that is a hierarchy node (a device or a part the owner carries),
    /// else the owner of this instance. One rule for a terminal's owner, read by the
    /// validation, the materialized cable naming and the trust re-derivation (RT-ARCH-803).
    pub fn fabric_terminal_owner<'a>(
        &'a self,
        hierarchy: &GraphHierarchyIndex<'a>,
        endpoint: &TopologyEndpoint,
    ) -> Result<(String, &'a str), String> {
        let path = self
            .fabric_terminal_path(endpoint)
            .ok_or("internal topology fabric terminal names no terminal")?;
        let at = crate::internal_graph::component_path(&self.owner_path, &endpoint.component);
        let owner = match hierarchy.node(&at) {
            Ok(node) => node.path.as_str(),
            Err(_) => self.owner_path.as_str(),
        };
        Ok((path, owner))
    }
}

impl InternalTopologyView {
    /// Every fabric terminal of every instance with the node that owns it, by vertex path.
    pub fn fabric_terminal_owners<'a>(
        &'a self,
        hierarchy: &GraphHierarchyIndex<'a>,
    ) -> Result<Vec<(String, &'a str)>, String> {
        let mut owners = Vec::new();
        for instance in &self.instances {
            for endpoint in &instance.fabric_terminals {
                owners.push(instance.fabric_terminal_owner(hierarchy, endpoint)?);
            }
        }
        Ok(owners)
    }
}

/// A logical fabric relation lowered from exact ConnectionDef endpoints.
/// Segment IDs retain its relationship to physical materialized cables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InternalFabricLink {
    pub id: String,
    pub from_port: String,
    pub to_port: String,
    pub medium: crate::types::CableMedium,
    #[serde(default)]
    pub segment_cable_ids: Vec<String>,
    #[serde(default)]
    pub resources: Vec<String>,
}

/// Authored inter-device incidence, explicitly separate from physical cable realization.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogicalInternalLink {
    pub id: String,
    pub owner_path: String,
    pub from_port: String,
    pub to_port: String,
    pub mode: InterfaceMode,
    pub physical_realization: InternalPhysicalRealization,
    /// Authored requirements do not establish actual cable/connector realization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_intent: Option<LogicalLinkPhysicalIntent>,
}

/// Configured cable intent with explicit integer units, not an observed route
/// distance or an admitted physical edge. Unknown realization remains separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogicalLinkPhysicalIntent {
    pub cable_length_mm: u64,
}

/// No connector, conductor, assembly, length or replaceable-cable fact is implied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InternalPhysicalRealization {
    Unknown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InternalTopologyView {
    /// Explicit device-level logical forwarding; does not enumerate physical ASICs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub device_forwarding: Vec<DeviceLogicalForwarding>,
    #[serde(default, skip_serializing_if = "LogicalLinks::is_empty")]
    pub logical_links: LogicalLinks,
    /// Exact exported NVLink boundary ports whose vendor interface is required.
    /// Each is a coverage obligation (logical link or captured physical link);
    /// unused optional capacity is absent. Producers recompute it from bound
    /// specifications, so a persisted set cannot be silently narrowed.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub required_nvlink_ports: BTreeSet<String>,
    #[serde(deserialize_with = "shared::deserialize_instances")]
    pub instances: Vec<InternalTopologyInstance>,
    pub fabric_links: Vec<InternalFabricLink>,
    pub fabric: FabricServices,
    /// Persisted explicit ancestry; no consumer reconstructs ownership from labels.
    pub hierarchy: Vec<GraphHierarchyNodeDef>,
}

/// Forwarding authored at device granularity with unknown internal chip realization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceLogicalForwarding {
    pub owner_path: String,
    pub forwarding: PortForwarding,
    /// Exact boundary port identities and declared supported modes.
    pub port_modes: BTreeMap<String, Vec<InterfaceMode>>,
}

fn unique<T: AsRef<str> + Ord + std::fmt::Display>(
    what: &str,
    values: impl Iterator<Item = T>,
) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for value in values {
        if value.as_ref().trim().is_empty() {
            return Err(format!(
                "internal topology {what}: empty or duplicate identity '{value}'"
            ));
        }
        if let Some(value) = seen.replace(value) {
            return Err(format!(
                "internal topology {what}: empty or duplicate identity '{value}'"
            ));
        }
    }
    Ok(())
}

fn resource_ids(resources: &[ServiceResource]) -> Result<BTreeSet<&str>, String> {
    unique("resources", resources.iter().map(|r| r.id.as_str()))?;
    for r in resources {
        if r.capacity_bytes_per_second == Some(0) {
            return Err(format!(
                "internal topology resource '{}' has zero capacity",
                r.id
            ));
        }
    }
    Ok(resources.iter().map(|r| r.id.as_str()).collect())
}

fn refs(resources: &[String], declared: &BTreeSet<&str>) -> Result<(), String> {
    unique("resource references", resources.iter().map(String::as_str))?;
    for r in resources {
        if !declared.contains(r.as_str()) {
            return Err(format!("internal topology unknown resource '{r}'"));
        }
    }
    Ok(())
}

impl ConfiguredNumaTopology {
    fn validate(&self, components: &[TopologyComponent]) -> Result<(), String> {
        unique("NUMA sockets", self.sockets.iter().map(String::as_str))?;
        unique("NUMA domains", self.domains.iter().map(|d| d.id.as_str()))?;
        let sockets: BTreeSet<_> = self.sockets.iter().map(String::as_str).collect();
        let components: BTreeMap<_, _> = components.iter().map(|c| (c.id.as_str(), c)).collect();
        let mut assigned = BTreeSet::new();
        for domain in &self.domains {
            if !sockets.contains(domain.socket_id.as_str()) {
                return Err(format!(
                    "internal topology unknown NUMA socket '{}'",
                    domain.socket_id
                ));
            }
            for (members, kind, label) in [
                (&domain.cpu_components, ComponentKind::Cpu, "CPU"),
                (&domain.memory_components, ComponentKind::Memory, "memory"),
            ] {
                for member in members {
                    let component = components.get(member.as_str()).ok_or_else(|| {
                        format!("internal topology unknown NUMA component '{member}'")
                    })?;
                    let compatible = match kind {
                        ComponentKind::Cpu => matches!(
                            component.kind,
                            ComponentKind::Cpu
                                | ComponentKind::CpuPackage
                                | ComponentKind::Die
                                | ComponentKind::Core
                        ),
                        ComponentKind::Memory => matches!(
                            component.kind,
                            ComponentKind::Memory
                                | ComponentKind::MemoryModule
                                | ComponentKind::MemoryChip
                        ),
                        _ => component.kind == kind,
                    };
                    if !compatible {
                        return Err(format!(
                            "internal topology invalid NUMA {label} member '{member}'"
                        ));
                    }
                    if !assigned.insert(member.as_str()) {
                        return Err(format!(
                            "internal topology NUMA membership: duplicate component '{member}'"
                        ));
                    }
                }
            }
            for member in &domain.device_components {
                let component = components
                    .get(member.as_str())
                    .ok_or_else(|| format!("internal topology unknown NUMA device '{member}'"))?;
                if !matches!(
                    component.kind,
                    ComponentKind::Nic
                        | ComponentKind::NicController
                        | ComponentKind::Gpu
                        | ComponentKind::GpuPackage
                        | ComponentKind::StorageDevice
                        | ComponentKind::StorageController
                        | ComponentKind::Hdd
                ) {
                    return Err(format!(
                        "internal topology invalid NUMA device member '{member}'"
                    ));
                }
                if !assigned.insert(member.as_str()) {
                    return Err(format!(
                        "internal topology NUMA membership: duplicate component '{member}'"
                    ));
                }
            }
            if let Some(socket) = &domain.socket_component {
                if components
                    .get(socket.as_str())
                    .is_none_or(|c| c.kind != ComponentKind::Socket)
                {
                    return Err(format!(
                        "internal topology missing typed physical socket '{socket}'"
                    ));
                }
                for member in domain
                    .cpu_components
                    .iter()
                    .chain(&domain.memory_components)
                    .chain(&domain.device_components)
                {
                    let mut at = member.as_str();
                    let mut seen = BTreeSet::new();
                    while at != socket {
                        if !seen.insert(at) {
                            return Err("internal topology containment cycle".into());
                        }
                        at = components
                            .get(at)
                            .and_then(|c| c.parent_component.as_deref())
                            .ok_or_else(|| {
                                format!(
                                    "NUMA member '{member}' is outside physical socket '{socket}'"
                                )
                            })?;
                    }
                }
            }
        }
        unique("CPU caches", self.caches.iter().map(|c| c.id.as_str()))?;
        for cache in &self.caches {
            if cache.cpu_components.is_empty() {
                return Err(format!(
                    "internal topology CPU cache '{}' requires at least one CPU member",
                    cache.id
                ));
            }
            let mut members = BTreeSet::new();
            for member in &cache.cpu_components {
                if !members.insert(member.as_str()) {
                    return Err(format!(
                        "internal topology CPU cache '{}' has duplicate CPU member '{member}'",
                        cache.id
                    ));
                }
                let component = components.get(member.as_str()).ok_or_else(|| {
                    format!("internal topology unknown CPU cache member '{member}'")
                })?;
                if !matches!(
                    component.kind,
                    ComponentKind::Cpu
                        | ComponentKind::CpuPackage
                        | ComponentKind::Die
                        | ComponentKind::Core
                ) {
                    return Err(format!(
                        "internal topology invalid CPU cache member '{member}'"
                    ));
                }
            }
        }
        Ok(())
    }
}

impl TopologyTemplate {
    pub fn validate_endpoint(&self, endpoint: &TopologyEndpoint) -> Result<(), String> {
        let component = self
            .components
            .iter()
            .find(|c| c.id == endpoint.component)
            .ok_or_else(|| {
                format!(
                    "internal topology unknown component '{}'",
                    endpoint.component
                )
            })?;
        if let Some(port) = &endpoint.port {
            if !component.ports.contains(port) {
                return Err(format!(
                    "internal topology unknown port '{}.{port}'",
                    component.id
                ));
            }
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<(), String> {
        #[cfg(test)]
        INTRINSIC_VALIDATIONS.with(|count| count.set(count.get() + 1));
        unique("components", self.components.iter().map(|c| c.id.as_str()))?;
        unique("links", self.links.iter().map(|l| l.id.as_str()))?;
        let resources = resource_ids(&self.resources)?;
        let mut ordinals = BTreeSet::new();
        for c in &self.components {
            if let Some(ordinal) = c.configured_cuda_ordinal {
                if !matches!(c.kind, ComponentKind::Gpu | ComponentKind::GpuPackage) {
                    return Err(format!(
                        "configured execution ordinal requires a GPU component at '{}'",
                        c.id
                    ));
                }
                if !ordinals.insert(ordinal) {
                    return Err(format!(
                        "duplicate configured GPU execution ordinal {ordinal} at '{}'",
                        c.id
                    ));
                }
            }
            if c.forwarding.is_some() && (!c.kind.may_forward() || c.ports.is_empty()) {
                return Err(format!(
                    "all_ports forwarding requires terminals on a part that can forward, not on \
                     '{}'",
                    c.id
                ));
            }
            unique("component ports", c.ports.iter().map(String::as_str))?;
            let mut parent = c.parent_component.as_deref();
            let mut seen = BTreeSet::from([c.id.as_str()]);
            while let Some(id) = parent {
                if !seen.insert(id) {
                    return Err("internal topology containment cycle".into());
                }
                let node = self
                    .components
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(|| format!("unknown physical parent '{id}'"))?;
                parent = node.parent_component.as_deref();
            }
            for (port, modes) in &c.port_modes {
                if !c.ports.contains(port) {
                    return Err(format!("mode facts reference unknown port '{port}'"));
                }
                for mode in modes {
                    if mode.protocol.is_empty()
                        || mode.generation == Some(0)
                        || mode.lanes == Some(0)
                        || mode.rate_bps == Some(0)
                    {
                        return Err(format!("invalid terminal mode facts on '{}.{port}'", c.id));
                    }
                }
            }
            if let Some(pcie) = &c.pcie {
                pcie.validate()
                    .map_err(|error| format!("{error} on '{}'", c.id))?;
            }
        }
        for link in &self.links {
            self.validate_endpoint(&link.from)?;
            self.validate_endpoint(&link.to)?;
            if link.from == link.to || link.medium.trim().is_empty() {
                return Err(format!("internal topology invalid link '{}'", link.id));
            }
            refs(&link.resources, &resources)?;
        }
        if let Some(numa) = &self.configured_numa {
            numa.validate(&self.components)?;
        }
        Ok(())
    }
}

impl InternalTopologySpec {
    pub fn validate(&self) -> Result<(), String> {
        for (name, t) in &self.templates {
            if name.trim().is_empty() {
                return Err("internal topology empty template name".into());
            }
            t.validate()?;
        }
        unique(
            "instance owners",
            self.instances.iter().map(|i| i.owner_path.as_str()),
        )?;
        for i in &self.instances {
            let t = self
                .templates
                .get(&i.template)
                .ok_or_else(|| format!("internal topology unknown template '{}'", i.template))?;
            for b in &i.bindings {
                t.validate_endpoint(&b.endpoint)?;
            }
        }
        for name in &self.catalog_templates {
            if !self.templates.contains_key(name) {
                return Err(format!(
                    "internal topology missing catalog template '{name}'"
                ));
            }
        }
        let resources = resource_ids(&self.fabric.resources)?;
        unique(
            "fabric transits",
            self.fabric.transits.iter().map(|t| t.id.as_str()),
        )?;
        for t in &self.fabric.transits {
            refs(&t.resources, &resources)?;
        }
        for l in &self.fabric.links {
            refs(&l.resources, &resources)?;
        }
        Ok(())
    }
}

type ComponentIndex<'a> = HashMap<&'a str, &'a TopologyComponent>;

/// Admission-local canonical analyses, addressed by already-validated owner identity.
/// Full topology equality is used only while assigning distinct template IDs.
#[derive(Debug, Clone, Default)]
pub(crate) struct PreparedTopologies<'a> {
    by_owner: HashMap<&'a str, usize>,
    distinct: Vec<ComponentIndex<'a>>,
}

impl<'a> PreparedTopologies<'a> {
    pub(crate) fn get(&self, owner: &str) -> Option<&ComponentIndex<'a>> {
        self.by_owner.get(owner).map(|id| &self.distinct[*id])
    }
}

impl InternalTopologyView {
    /// Validate an independently decoded view against exact device/port facts.
    pub fn validate(&self, devices: &[crate::materialized::MvDevice]) -> Result<(), String> {
        self.validate_with_ancestor_terminals(devices, &BTreeMap::new())
    }

    /// Validate a scoped view with exact fabric terminal declarations from its ancestors.
    pub fn validate_with_ancestor_terminals(
        &self,
        devices: &[crate::materialized::MvDevice],
        ancestor_terminals: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        let ports = devices.iter().flat_map(|device| {
            device
                .all_ports()
                .map(move |port| (device.path.as_str(), &device.node_kind, port))
        });
        self.prepare_port_facts(ports, ancestor_terminals, std::convert::identity)
            .map(|_| ())
    }

    /// Validate source fabric without cloning device tables or invoking materialization.
    pub fn validate_fabric(&self, fabric: &crate::types::FabricDef) -> Result<(), String> {
        crate::nvlink_projection::validate_view_once(fabric, self)
    }

    pub(crate) fn prepare_fabric(
        &self,
        fabric: &crate::types::FabricDef,
    ) -> Result<PreparedTopologies<'_>, String> {
        self.prepare_fabric_with_ancestor_terminals(fabric, &BTreeMap::new())
    }

    pub(crate) fn prepare_fabric_with_ancestor_terminals(
        &self,
        fabric: &crate::types::FabricDef,
        ancestor_terminals: &BTreeMap<String, String>,
    ) -> Result<PreparedTopologies<'_>, String> {
        self.prepare_fabric_coverage(fabric, ancestor_terminals, std::convert::identity)
    }

    pub(crate) fn prepare_fabric_coverage(
        &self,
        fabric: &crate::types::FabricDef,
        ancestor_terminals: &BTreeMap<String, String>,
        coverage: impl FnOnce(Result<(), String>) -> Result<(), String>,
    ) -> Result<PreparedTopologies<'_>, String> {
        TOPOLOGY_PREPARATIONS.with(|count| count.set(count.get() + 1));
        #[cfg(test)]
        TOPOLOGY_VALIDATIONS.with(|count| count.set(count.get() + 1));
        let kinds: HashMap<_, _> = fabric
            .graph_hierarchy
            .iter()
            .map(|row| (row.path.as_str(), &row.kind))
            .collect();
        let mut facts = Vec::new();
        for switch in fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|g| &g.switches))
        {
            let kind = kinds
                .get(switch.path.as_str())
                .ok_or("internal topology missing typed switch owner")?;
            facts.extend(
                switch
                    .ports
                    .iter()
                    .map(|port| (switch.path.as_str(), *kind, port)),
            );
        }
        for compute in fabric
            .computes
            .iter()
            .chain(fabric.groups.iter().flat_map(|g| &g.computes))
        {
            let kind = kinds
                .get(compute.path.as_str())
                .ok_or("internal topology missing typed compute owner")?;
            facts.extend(
                compute
                    .ports
                    .iter()
                    .chain(&compute.nvlink_ports)
                    .map(|port| (compute.path.as_str(), *kind, port)),
            );
        }
        self.prepare_port_facts(facts, ancestor_terminals, coverage)
    }

    #[cfg(test)]
    fn validate_port_facts<'a>(
        &self,
        port_facts: impl IntoIterator<
            Item = (
                &'a str,
                &'a crate::schema::NodeKind,
                &'a crate::types::PortDef,
            ),
        >,
    ) -> Result<(), String> {
        self.prepare_port_facts(port_facts, &BTreeMap::new(), std::convert::identity)
            .map(|_| ())
    }

    fn prepare_port_facts<'a>(
        &self,
        port_facts: impl IntoIterator<
            Item = (
                &'a str,
                &'a crate::schema::NodeKind,
                &'a crate::types::PortDef,
            ),
        >,
        ancestor_terminals: &BTreeMap<String, String>,
        coverage: impl FnOnce(Result<(), String>) -> Result<(), String>,
    ) -> Result<PreparedTopologies<'_>, String> {
        self.prepare_port_paths(
            port_facts
                .into_iter()
                .map(|(owner, kind, port)| (owner, kind, port.path.as_str())),
            ancestor_terminals,
            coverage,
        )
    }

    /// Validate a graph view using the exact boundary paths and device kinds from its model.
    pub fn validate_boundary_paths<'a>(
        &self,
        ports: impl IntoIterator<Item = (&'a str, &'a crate::schema::NodeKind, &'a str)>,
    ) -> Result<(), String> {
        self.prepare_port_paths(ports, &BTreeMap::new(), std::convert::identity)
            .map(drop)
    }

    fn prepare_port_paths<'a>(
        &self,
        port_facts: impl IntoIterator<Item = (&'a str, &'a crate::schema::NodeKind, &'a str)>,
        ancestor_terminals: &BTreeMap<String, String>,
        coverage: impl FnOnce(Result<(), String>) -> Result<(), String>,
    ) -> Result<PreparedTopologies<'_>, String> {
        crate::stage_timing::mark("prep_enter");
        let hierarchy = GraphHierarchyIndex::build(&self.hierarchy)?;
        crate::stage_timing::mark("prep_hierarchy_index");
        unique(
            "instance owners",
            self.instances.iter().map(|i| i.owner_path.as_str()),
        )?;
        // Lookup-only indexes over every fabric port: hashed, since nothing
        // iterates them in an order-sensitive way.
        let mut ports = HashMap::new();
        for (owner, kind, port) in port_facts {
            if hierarchy.node(owner)?.kind != *kind {
                return Err(format!(
                    "internal topology device kind mismatch for '{owner}'"
                ));
            }
            if ports.insert(port, (owner, kind)).is_some() {
                return Err(format!(
                    "internal topology ambiguous fabric port '{}'",
                    port
                ));
            }
        }
        crate::stage_timing::mark("prep_unique_ports");
        // Terminals that a fabric connection ends on and that are no port of a device or a
        // panel. Each belongs to its component's node when that is a hierarchy node (a device
        // the owner carries), else to the owner of its instance.
        let mut fabric_terminals: HashMap<String, String> = HashMap::new();
        for instance in &self.instances {
            for endpoint in &instance.fabric_terminals {
                let (path, node) = instance.fabric_terminal_owner(&hierarchy, endpoint)?;
                if ports.contains_key(path.as_str())
                    || fabric_terminals
                        .insert(path.clone(), node.to_string())
                        .is_some()
                {
                    return Err(format!(
                        "internal topology ambiguous fabric terminal '{path}'"
                    ));
                }
            }
        }
        for (path, owner) in ancestor_terminals {
            hierarchy.node(owner)?;
            if ports.contains_key(path.as_str())
                || fabric_terminals
                    .insert(path.clone(), owner.clone())
                    .is_some()
            {
                return Err(format!(
                    "internal topology ambiguous fabric terminal '{path}'"
                ));
            }
        }
        crate::stage_timing::mark("prep_fabric_terminals");
        let mut prepared = PreparedTopologies::default();
        let mut template_ids: HashMap<&TopologyTemplate, usize> = HashMap::new();
        let mut bound_ports = HashSet::new();
        let mut bound_nvlink_ports = HashSet::new();
        for instance in &self.instances {
            // An owner is a hierarchy node, or the top of its own instance: the component
            // with the reserved id stands for it (a board or package with no container).
            if hierarchy.node(&instance.owner_path).is_err()
                && !instance
                    .topology
                    .components
                    .iter()
                    .any(|c| c.id == crate::internal_graph::ROOT_ID)
            {
                hierarchy.node(&instance.owner_path)?;
            }
            if instance.template.trim().is_empty() {
                return Err("internal topology empty template provenance".into());
            }
            // Cache only successful intrinsic preparation in this immutable admission.
            // HashMap confirms full value equality, including every authored fact.
            // Owner/provenance checks above and every binding check below still run.
            let id = match template_ids.entry(&*instance.topology) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    instance.topology.validate()?;
                    let id = prepared.distinct.len();
                    prepared.distinct.push(
                        instance
                            .topology
                            .components
                            .iter()
                            .map(|component| (component.id.as_str(), component))
                            .collect(),
                    );
                    entry.insert(id);
                    id
                }
            };
            prepared.by_owner.insert(instance.owner_path.as_str(), id);
            let components = &prepared.distinct[id];
            for endpoint in &instance.fabric_terminals {
                let component = components.get(endpoint.component.as_str()).ok_or_else(|| {
                    format!(
                        "internal topology unknown component '{}'",
                        endpoint.component
                    )
                })?;
                if !endpoint
                    .port
                    .as_ref()
                    .is_some_and(|port| component.ports.contains(port))
                {
                    return Err(format!(
                        "internal topology unknown port '{}.{}'",
                        component.id,
                        endpoint.port.as_deref().unwrap_or("")
                    ));
                }
            }
            let mut endpoints = BTreeSet::new();
            for b in &instance.bindings {
                let component = components
                    .get(b.endpoint.component.as_str())
                    .ok_or_else(|| {
                        format!(
                            "internal topology unknown component '{}'",
                            b.endpoint.component
                        )
                    })?;
                if let Some(port) = &b.endpoint.port {
                    if !component.ports.contains(port) {
                        return Err(format!(
                            "internal topology unknown port '{}.{port}'",
                            component.id
                        ));
                    }
                }
                // A fabric port binds to one explicit terminal of the component that owns it
                // or that its owner exports it to. Which kind of component that is (a NIC,
                // an ASIC, a storage device, a board connector, a generic component) is not a
                // property of the binding; the terminal's own modes say what it carries.
                if b.endpoint.port.is_none() {
                    return Err(
                        "internal topology fabric binding requires an explicit component port"
                            .into(),
                    );
                }

                if !endpoints.insert(&b.endpoint) || !bound_ports.insert(&b.fabric_port_path) {
                    return Err("internal topology ambiguous binding".into());
                }
                if b.endpoint
                    .port
                    .as_ref()
                    .and_then(|p| component.port_modes.get(p))
                    .is_some_and(|modes| {
                        !modes.is_empty() && modes.iter().all(|m| m.protocol == "nvlink")
                    })
                {
                    bound_nvlink_ports.insert(b.fabric_port_path.as_str());
                }
                let owner = match ports.get(b.fabric_port_path.as_str()) {
                    Some((owner, _)) => *owner,
                    None => fabric_terminals
                        .get(b.fabric_port_path.as_str())
                        .map(String::as_str)
                        .ok_or_else(|| {
                            format!(
                                "internal topology unknown fabric port '{}'",
                                b.fabric_port_path
                            )
                        })?,
                };
                if owner != instance.owner_path
                    && !hierarchy
                        .ancestors(owner)?
                        .any(|node| node.path == instance.owner_path)
                {
                    return Err(format!(
                        "internal topology binding '{}' is outside owner '{}'",
                        b.fabric_port_path, instance.owner_path
                    ));
                }
            }
        }
        crate::stage_timing::mark("prep_instances");
        unique(
            "device forwarding owners",
            self.device_forwarding.iter().map(|f| f.owner_path.as_str()),
        )?;
        let mut ports_by_owner: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        if !self.device_forwarding.is_empty() {
            // Only a forwarding owner's ports are ever looked up below.
            let forwarding_owners: HashSet<&str> = self
                .device_forwarding
                .iter()
                .map(|f| f.owner_path.as_str())
                .collect();
            for (path, (owner, _)) in &ports {
                if forwarding_owners.contains(*owner) {
                    ports_by_owner.entry(*owner).or_default().insert(*path);
                }
            }
        }
        let no_ports = BTreeSet::new();
        for forwarding in &self.device_forwarding {
            if hierarchy.node(&forwarding.owner_path)?.kind != crate::schema::NodeKind::NvSwitch
                || forwarding.port_modes.is_empty()
            {
                return Err(
                    "device forwarding requires an explicit switch owner and terminals".into(),
                );
            }
            let expected = ports_by_owner
                .get(forwarding.owner_path.as_str())
                .unwrap_or(&no_ports);
            if *expected != forwarding.port_modes.keys().map(String::as_str).collect() {
                return Err(
                    "device forwarding terminal membership differs from owner ports".into(),
                );
            }
            for (port, modes) in &forwarding.port_modes {
                if !bound_ports.insert(port) {
                    return Err("device forwarding conflicts with exported chip ownership".into());
                }
                if modes.is_empty()
                    || modes.iter().any(|m| {
                        m.protocol != "nvlink" || m.lanes == Some(0) || m.rate_bps == Some(0)
                    })
                {
                    return Err("device forwarding requires explicit supported NVLink modes".into());
                }
            }
        }
        crate::stage_timing::mark("prep_device_forwarding");
        let resources = resource_ids(&self.fabric.resources)?;
        unique(
            "fabric links",
            self.fabric_links.iter().map(|l| l.id.as_str()),
        )?;
        unique(
            "fabric traversal identities",
            self.fabric_links
                .iter()
                .map(|link| Cow::Borrowed(link.id.as_str()))
                .chain(
                    self.fabric
                        .transits
                        .iter()
                        .map(|transit| Cow::Borrowed(transit.id.as_str())),
                )
                .chain(self.logical_links.iter().map(|link| link.id.as_cow())),
        )?;
        unique(
            "fabric transits",
            self.fabric.transits.iter().map(|t| t.id.as_str()),
        )?;
        crate::stage_timing::mark("prep_unique_links");
        for link in &self.fabric_links {
            let is_end =
                |path: &str| ports.contains_key(path) || fabric_terminals.contains_key(path);
            if link.from_port == link.to_port || !is_end(&link.from_port) || !is_end(&link.to_port)
            {
                return Err(format!(
                    "internal topology invalid fabric link '{}'",
                    link.id
                ));
            }
            refs(&link.resources, &resources)?;
        }
        unique(
            "logical internal links",
            self.logical_links.iter().map(|l| l.id.as_cow()),
        )?;
        crate::stage_timing::mark("prep_link_ends");
        // First-match indexes (same results as the linear `find`/`any` scans they
        // replace). Per-port scans were quadratic at hyperscale: 811,008 NVLink
        // ports in the named 200MW originals.
        let mut forwarding_by_owner = BTreeMap::new();
        for f in &self.device_forwarding {
            forwarding_by_owner
                .entry(f.owner_path.as_str())
                .or_insert(f);
        }
        let mut instance_by_owner = BTreeMap::new();
        // All owner, component and binding identities were validated above.
        // Keep these borrowed indexes scoped to the exact owner: an ancestor's
        // exported binding cannot satisfy a logical endpoint on a child owner.
        // Nothing iterates the inner maps, so hashing cannot affect diagnostics.
        if !self.logical_links.is_empty() {
            for instance in &self.instances {
                let bindings: HashMap<_, _> = instance
                    .bindings
                    .iter()
                    .map(|binding| {
                        #[cfg(test)]
                        LOGICAL_BINDING_VISITS.with(|count| count.set(count.get() + 1));
                        (binding.fabric_port_path.as_str(), binding)
                    })
                    .collect();
                let components = prepared
                    .get(instance.owner_path.as_str())
                    .expect("every instance prepared during binding validation");
                instance_by_owner.insert(instance.owner_path.as_str(), (bindings, components));
            }
        }
        let mut forwarded_ports = HashSet::new();
        for f in &self.device_forwarding {
            forwarded_ports.extend(f.port_modes.keys().map(String::as_str));
        }
        let mut occupied = HashSet::new();
        for link in &self.fabric_links {
            occupied.insert(link.from_port.as_str());
            occupied.insert(link.to_port.as_str());
        }
        for link in &self.logical_links {
            if link
                .physical_intent
                .is_some_and(|intent| intent.cable_length_mm == 0)
            {
                return Err("logical link cable length intent must be positive millimeters".into());
            }
            if hierarchy.node(link.owner_path)?.kind != crate::schema::NodeKind::Rack
                || link.mode.protocol != "nvlink"
            {
                return Err(
                    "logical internal link requires explicit rack ownership and NVLink mode".into(),
                );
            }
            let mut kinds = Vec::new();
            for port in [link.from_port, link.to_port] {
                let port = port.as_cow();
                if occupied.contains(port.as_ref()) {
                    return Err("duplicate logical internal link terminal occupancy".into());
                }
                let (canonical_port, (owner, _)) = ports
                    .get_key_value(port.as_ref())
                    .ok_or("logical internal link references unknown boundary port")?;
                occupied.insert(*canonical_port);
                if hierarchy
                    .ancestor(owner, crate::schema::NodeKind::Rack)?
                    .map(|n| n.path.as_str())
                    != Some(link.owner_path)
                {
                    return Err("logical internal link endpoint crosses rack ownership".into());
                }
                if let Some(forwarding) = forwarding_by_owner.get(AsRef::<str>::as_ref(owner)) {
                    if !forwarding
                        .port_modes
                        .get(port.as_ref())
                        .is_some_and(|modes| modes.contains(link.mode))
                    {
                        return Err(
                            "logical internal link mode is unsupported by device forwarding owner"
                                .into(),
                        );
                    }
                    kinds.push(&ComponentKind::NvSwitch);
                    continue;
                }
                let (bindings, components) = instance_by_owner
                    .get(AsRef::<str>::as_ref(owner))
                    .ok_or("logical internal link lacks chip topology")?;
                #[cfg(test)]
                LOGICAL_BINDING_VISITS.with(|count| count.set(count.get() + 1));
                let binding = bindings
                    .get(port.as_ref())
                    .ok_or("logical internal link lacks exact chip binding")?;
                #[cfg(test)]
                LOGICAL_BINDING_VISITS.with(|count| count.set(count.get() + 1));
                let component = components
                    .get(binding.endpoint.component.as_str())
                    .ok_or("logical internal link lacks component")?;
                let modes = binding
                    .endpoint
                    .port
                    .as_ref()
                    .and_then(|p| component.port_modes.get(p))
                    .ok_or("logical internal link lacks supported mode")?;
                if !modes.contains(link.mode) {
                    return Err(
                        "logical internal link configured mode is unsupported by endpoint".into(),
                    );
                }
                kinds.push(&component.kind);
            }
            if !matches!(
                (kinds[0], kinds[1]),
                (ComponentKind::GpuPackage, ComponentKind::NetworkAsic)
                    | (ComponentKind::NetworkAsic, ComponentKind::GpuPackage)
                    | (ComponentKind::GpuPackage, ComponentKind::NvSwitch)
                    | (ComponentKind::NvSwitch, ComponentKind::GpuPackage)
            ) {
                return Err("logical NVLink incidence requires one GPU and one explicit ASIC or device forwarding owner".into());
            }
        }
        // Required NVLink terminals are coverage obligations: each must name an
        // exact exported NVLink boundary port and be occupied by an authored
        // logical link or a captured physical fabric link. Optional capacity is
        // never listed and therefore never demanded.
        coverage(self.required_nvlink_ports.iter().try_for_each(|port| {
            if !ports.contains_key(port.as_str()) {
                return Err(format!(
                    "required NVLink coverage obligation references unknown boundary port '{port}'"
                ));
            }
            let forwarded = forwarded_ports.contains(port.as_str());
            let bound_nvlink = bound_nvlink_ports.contains(port.as_str());
            if !forwarded && !bound_nvlink {
                return Err(format!(
                    "required NVLink coverage obligation '{port}' is not an exported NVLink terminal"
                ));
            }
            if !occupied.contains(port.as_str()) {
                return Err(format!(
                    "required NVLink port '{port}' has no exact physical connector or authored logical link"
                ));
            }
            Ok(())
        }))?;
        crate::stage_timing::mark("prep_logical_required");
        let mut annotated = BTreeSet::new();
        // The links by unordered end pair, with how many share it and the first of them.
        let mut links_by_ends: Option<HashMap<(&str, &str), (usize, &InternalFabricLink)>> = None;
        for services in &self.fabric.links {
            refs(&services.resources, &resources)?;
            let links_by_ends = links_by_ends.get_or_insert_with(|| {
                let mut by_ends: HashMap<(&str, &str), (usize, &InternalFabricLink)> =
                    HashMap::with_capacity(self.fabric_links.len());
                for link in &self.fabric_links {
                    crate::scan_visits::visit(crate::scan_visits::Scan::ServiceLinkRows);
                    by_ends
                        .entry(unordered_ends(&link.from_port, &link.to_port))
                        .and_modify(|(count, _)| *count += 1)
                        .or_insert((1, link));
                }
                by_ends
            });
            let linked = links_by_ends.get(&unordered_ends(&services.from_port, &services.to_port));
            let Some((1, link)) = linked.copied() else {
                return Err(
                    "internal topology inconsistent or ambiguous persisted fabric services".into(),
                );
            };
            if !annotated.insert(&link.id) || link.resources != services.resources {
                return Err(
                    "internal topology inconsistent or ambiguous persisted fabric services".into(),
                );
            }
        }
        for transit in &self.fabric.transits {
            let from = ports
                .get(transit.from_port.as_str())
                .ok_or("internal topology unknown transit endpoint")?;
            let to = ports
                .get(transit.to_port.as_str())
                .ok_or("internal topology unknown transit endpoint")?;
            if from.0 != to.0
                || transit.from_port == transit.to_port
                || !matches!(
                    from.1,
                    crate::schema::NodeKind::Switch | crate::schema::NodeKind::NvSwitch
                )
            {
                return Err(format!(
                    "internal topology transit '{}' must join distinct ports on one switch",
                    transit.id
                ));
            }
            refs(&transit.resources, &resources)?;
        }
        crate::stage_timing::mark("prep_services_transits");
        Ok(prepared)
    }
}

#[cfg(test)]
mod required_nvlink_ports_serialization {
    use super::InternalTopologyView;

    #[test]
    fn empty_obligations_are_omitted_and_present_ones_round_trip() {
        let empty = serde_json::to_value(InternalTopologyView::default()).unwrap();
        assert!(empty.get("required_nvlink_ports").is_none());

        let mut view = InternalTopologyView::default();
        view.required_nvlink_ports.insert("rack0/gpu0/nvl0".into());
        let encoded = serde_json::to_value(&view).unwrap();
        assert_eq!(
            encoded["required_nvlink_ports"],
            serde_json::json!(["rack0/gpu0/nvl0"])
        );
        let decoded: InternalTopologyView = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded.required_nvlink_ports, view.required_nvlink_ports);
    }
}

#[cfg(test)]
mod logical_binding_validation_tests {
    use super::*;
    use crate::schema::NodeKind;
    use crate::types::{PortDef, PortDirection};

    type PortOwner = (&'static str, NodeKind, Vec<PortDef>);

    fn fixture(width: usize) -> (InternalTopologyView, Vec<PortOwner>) {
        let mode = InterfaceMode {
            protocol: "nvlink".into(),
            generation: Some(4),
            lanes: Some(1),
            rate_bps: Some(100),
            ..Default::default()
        };
        let mut view = InternalTopologyView::default();
        let mut owners = Vec::new();
        for (index, (path, kind)) in [
            ("rack", NodeKind::Rack),
            ("opaque GPU/%2F", NodeKind::Compute),
            ("opaque ASIC/[7]", NodeKind::NvSwitch),
        ]
        .into_iter()
        .enumerate()
        {
            view.hierarchy.push(GraphHierarchyNodeDef {
                local_id: path.into(),
                path: path.into(),
                parent_path: (index != 0).then(|| "rack".into()),
                kind,
                logical_plane_ordinal: None,
                sibling_order: index.saturating_sub(1) as u32,
                traversal_order: index as u32,
            });
        }
        for (path, kind, component_kind) in [
            (
                "opaque GPU/%2F",
                NodeKind::Compute,
                ComponentKind::GpuPackage,
            ),
            (
                "opaque ASIC/[7]",
                NodeKind::NvSwitch,
                ComponentKind::NetworkAsic,
            ),
        ] {
            let mut instance = InternalTopologyInstance {
                owner_path: path.into(),
                template: "synthetic-test".into(),
                topology: TopologyTemplate {
                    components: Vec::new(),
                    resources: Vec::new(),
                    links: Vec::new(),
                    configured_numa: None,
                }
                .into(),
                bindings: Vec::new(),
                fabric_terminals: Vec::new(),
            };
            let mut ports = Vec::new();
            for n in 0..width {
                let id = format!("chip[{n}]");
                let boundary = format!("{path}/terminal[{n}]");
                instance.topology.components.push(TopologyComponent {
                    id: id.clone(),
                    kind: component_kind.clone(),
                    ports: vec!["nv".into()],
                    forwarding: None,
                    pcie: None,
                    parent_component: None,
                    capacity_bytes: None,
                    core_count: None,
                    configured_cuda_ordinal: None,
                    placement: None,
                    no_connect: Vec::new(),
                    length_nm: None,
                    length_unknown: None,
                    specification_id: None,
                    port_modes: BTreeMap::from([("nv".into(), vec![mode.clone()])]),
                });
                instance.bindings.push(FabricBinding {
                    endpoint: TopologyEndpoint {
                        component: id,
                        port: Some("nv".into()),
                    },
                    fabric_port_path: boundary.clone(),
                });
                ports.push(PortDef {
                    index: n as u32,
                    path: boundary,
                    direction: PortDirection::Fabric,
                });
            }
            // Neither lookup may rely on matching vector positions or global component IDs.
            instance.bindings.reverse();
            view.instances.push(instance);
            owners.push((path, kind, ports));
        }
        for n in 0..width {
            view.logical_links.push(LogicalInternalLink {
                id: format!("link[{n}]"),
                owner_path: "rack".into(),
                from_port: owners[0].2[n].path.clone(),
                to_port: owners[1].2[n].path.clone(),
                mode: mode.clone(),
                physical_realization: InternalPhysicalRealization::Unknown,
                physical_intent: None,
            });
        }
        (view, owners)
    }

    fn validate(view: &InternalTopologyView, owners: &[PortOwner]) -> Result<(), String> {
        view.validate_port_facts(
            owners.iter().flat_map(|(owner, kind, ports)| {
                ports.iter().map(move |port| (*owner, kind, port))
            }),
        )
    }

    fn repeated_racks(
        width: usize,
        count: usize,
    ) -> (InternalTopologyView, Vec<(String, NodeKind, Vec<PortDef>)>) {
        let mut result = InternalTopologyView::default();
        let mut facts = Vec::new();
        for rack in 0..count {
            let prefix = |path: &str| format!("copy[{rack}]/{path}");
            let (mut view, owners) = fixture(width);
            for node in &mut view.hierarchy {
                node.path = prefix(&node.path);
                node.parent_path = node.parent_path.as_deref().map(prefix);
                if node.parent_path.is_none() {
                    node.local_id = format!("rack[{rack}]");
                    node.sibling_order = rack as u32;
                }
                node.traversal_order += (rack * 3) as u32;
            }
            for instance in &mut view.instances {
                instance.owner_path = prefix(&instance.owner_path);
                for binding in &mut instance.bindings {
                    binding.fabric_port_path = prefix(&binding.fabric_port_path);
                }
            }
            for link in &mut view.logical_links {
                link.id = prefix(&link.id);
                link.owner_path = prefix(&link.owner_path);
                link.from_port = prefix(&link.from_port);
                link.to_port = prefix(&link.to_port);
            }
            for (owner, kind, mut ports) in owners {
                for port in &mut ports {
                    port.path = prefix(&port.path);
                }
                facts.push((prefix(owner), kind, ports));
            }
            result.hierarchy.extend(view.hierarchy);
            result.instances.extend(view.instances);
            result.logical_links.extend(view.logical_links);
        }
        (result, facts)
    }

    /// RT-ARCH-764: a binding retargeted outside its owner, under a cyclic
    /// hierarchy (rack's parent is the ASIC), must fail instead of walking the
    /// cycle forever. The control without the cycle names the owner.
    #[test]
    fn binding_owner_walk_rejects_a_parent_cycle_instead_of_hanging() {
        let run = |cycle: bool| {
            let (mut view, owners) = fixture(1);
            if cycle {
                view.hierarchy[0].parent_path = Some("opaque ASIC/[7]".into());
            }
            view.instances[0].bindings[0].fabric_port_path = owners[1].2[0].path.clone();
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = sender.send(validate(&view, &owners));
            });
            receiver
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("internal topology validation must answer, not walk a parent cycle")
        };
        let control = run(false).expect_err("binding outside its owner");
        assert!(
            control.contains("is outside owner 'opaque GPU/%2F'"),
            "{control}"
        );
        let cyclic = run(true).expect_err("cyclic hierarchy");
        assert!(cyclic.contains("parent cycle"), "{cyclic}");
    }

    #[test]
    fn repeated_racks_share_intrinsic_analysis_and_isolate_mutated_facts() {
        for count in [1, 2, 16] {
            let (view, owners) = repeated_racks(32, count);
            let mut view: InternalTopologyView =
                serde_json::from_slice(&serde_json::to_vec(&view).unwrap()).unwrap();
            let admit = |view: &InternalTopologyView| {
                view.validate_port_facts(owners.iter().flat_map(|(owner, kind, ports)| {
                    ports.iter().map(move |port| (owner.as_str(), kind, port))
                }))
            };
            let original = serde_json::to_vec(&view).unwrap();
            INTRINSIC_VALIDATIONS.with(|visits| visits.set(0));
            admit(&view).unwrap();
            assert_eq!(serde_json::to_vec(&view).unwrap(), original);
            assert_eq!(
                INTRINSIC_VALIDATIONS.with(|visits| visits.get()),
                2,
                "identical rack chassis need one intrinsic analysis per distinct value"
            );
            if count > 1 {
                assert_eq!(
                    view.instances[1].topology.components.as_ptr(),
                    view.instances.last().unwrap().topology.components.as_ptr(),
                    "identical ASIC chassis in separate racks share decoded storage"
                );
            }
            // A same-label variant must not reuse another chassis's prepared facts.
            view.instances.last_mut().unwrap().topology.components[0].capacity_bytes = Some(96);
            INTRINSIC_VALIDATIONS.with(|visits| visits.set(0));
            admit(&view).unwrap();
            assert_eq!(
                INTRINSIC_VALIDATIONS.with(|visits| visits.get()),
                if count == 1 { 2 } else { 3 }
            );
            // Every rack's authored link is still validated, even after a cache hit.
            view.logical_links.last_mut().unwrap().mode.rate_bps = Some(200);
            assert_eq!(
                admit(&view).unwrap_err(),
                "logical internal link configured mode is unsupported by endpoint"
            );
            assert_eq!(view.logical_links.get(0).unwrap().mode.rate_bps, Some(100));
            assert_eq!(
                view.instances[0].topology.components[0].capacity_bytes,
                None
            );
            if count > 1 {
                assert_eq!(
                    view.instances[1].topology.components[0].capacity_bytes,
                    None
                );
                assert_ne!(
                    view.instances[1].topology.components.as_ptr(),
                    view.instances.last().unwrap().topology.components.as_ptr(),
                    "mutating the later rack detaches only its ASIC topology"
                );
            }
            let invalid: InternalTopologyView =
                serde_json::from_slice(&serde_json::to_vec(&view).unwrap()).unwrap();
            assert_eq!(
                admit(&invalid).unwrap_err(),
                "logical internal link configured mode is unsupported by endpoint"
            );
        }
    }

    #[test]
    fn decoded_repeated_topologies_share_storage_and_isolate_mutations() {
        let (mut view, _) = fixture(8);
        view.instances[1].topology = view.instances[0].topology.clone();
        let bytes = serde_json::to_vec(&view).unwrap();
        let mut decoded: InternalTopologyView = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(serde_json::to_vec(&decoded).unwrap(), bytes);
        assert_eq!(
            decoded.instances[0].topology.components.as_ptr(),
            decoded.instances[1].topology.components.as_ptr(),
            "fresh decode must retain one allocation for equal topology values"
        );
        let original = decoded.instances[1].topology.components[0].capacity_bytes;
        decoded.instances[0].topology.components[0].capacity_bytes = Some(96);
        assert_eq!(
            decoded.instances[1].topology.components[0].capacity_bytes,
            original
        );
        assert_ne!(decoded.instances[0].topology, decoded.instances[1].topology);
        let changed_bytes = serde_json::to_vec(&decoded).unwrap();
        let changed: InternalTopologyView = serde_json::from_slice(&changed_bytes).unwrap();
        assert_ne!(
            changed.instances[0].topology.components.as_ptr(),
            changed.instances[1].topology.components.as_ptr(),
            "valid same-SKU authored differences must remain distinct"
        );
        assert_eq!(serde_json::to_vec(&changed).unwrap(), changed_bytes);
    }

    #[test]
    fn repeated_topology_intrinsic_work_tracks_distinct_values() {
        // Repeating the same authored chassis must not repeat intrinsic analysis.
        // Same-label variants remain distinct; every owner still undergoes admission.
        for count in [1, 8, 32] {
            for variants in [1, 2] {
                let (mut view, _) = fixture(128);
                let prototype = view.instances[0].clone();
                view.instances.clear();
                view.logical_links.clear();
                view.hierarchy.truncate(1);
                for n in 0..count {
                    let owner = format!("chassis-{n}");
                    view.hierarchy.push(GraphHierarchyNodeDef {
                        path: owner.clone(),
                        local_id: owner.clone(),
                        parent_path: Some("rack".into()),
                        kind: NodeKind::Compute,
                        logical_plane_ordinal: None,
                        sibling_order: n as u32,
                        traversal_order: n as u32 + 1,
                    });
                    let mut instance = prototype.clone();
                    instance.owner_path = owner;
                    instance.bindings.clear();
                    instance.topology.components[0].capacity_bytes =
                        Some((n % variants + 1) as u64);
                    view.instances.push(instance);
                }
                INTRINSIC_VALIDATIONS.with(|visits| visits.set(0));
                let start = std::time::Instant::now();
                view.validate_port_facts(std::iter::empty()).unwrap();
                let visits = INTRINSIC_VALIDATIONS.with(|visits| visits.get());
                eprintln!("owners={count} variants={variants} intrinsic_validations={visits} elapsed={:?}", start.elapsed());
                assert_eq!(
                    visits,
                    count.min(variants),
                    "intrinsic work must follow distinct resolved values"
                );
            }
        }
    }

    #[test]
    fn logical_binding_lookup_work_grows_linearly() {
        for width in [8, 32, 128] {
            let (view, owners) = fixture(width);
            LOGICAL_BINDING_VISITS.with(|count| count.set(0));
            validate(&view, &owners).unwrap();
            let visits = LOGICAL_BINDING_VISITS.with(|count| count.get());
            // Visit each binding/component once to index it, then two lookups per endpoint.
            let bound = 8 * width;
            assert!(
                visits <= bound,
                "{width} links: {visits} visits exceed linear bound {bound}"
            );
        }
    }

    #[test]
    fn logical_bindings_preserve_owner_scoping_order_and_forwarding() {
        let (mut view, owners) = fixture(3);
        let before = serde_json::to_vec(&view).unwrap();
        validate(&view, &owners).unwrap();
        assert_eq!(serde_json::to_vec(&view).unwrap(), before);
        let switch = view.instances.pop().unwrap();
        view.device_forwarding.push(DeviceLogicalForwarding {
            owner_path: switch.owner_path,
            forwarding: PortForwarding::AllPorts,
            port_modes: owners[1]
                .2
                .iter()
                .map(|p| {
                    (
                        p.path.clone(),
                        vec![view.logical_links.get(0).unwrap().mode.clone()],
                    )
                })
                .collect(),
        });
        validate(&view, &owners).unwrap();
        view.logical_links.get_mut(0).unwrap().mode.rate_bps = Some(200);
        // The GPU endpoint is checked first even when device forwarding also rejects the mode.
        assert_eq!(
            validate(&view, &owners).unwrap_err(),
            "logical internal link configured mode is unsupported by endpoint"
        );
        let link = view.logical_links.get_mut(0).unwrap();
        std::mem::swap(&mut link.from_port, &mut link.to_port);
        assert_eq!(
            validate(&view, &owners).unwrap_err(),
            "logical internal link mode is unsupported by device forwarding owner"
        );
    }

    #[test]
    fn logical_bindings_require_the_boundary_owners_own_instance() {
        let (mut view, owners) = fixture(1);
        let mut exact = view.instances[0].clone();
        // Ancestor-owned exports are allowed in general, but do not satisfy an
        // exact boundary-owner binding for a logical NVLink endpoint.
        view.instances[0].owner_path = "rack".into();
        assert_eq!(
            validate(&view, &owners).unwrap_err(),
            "logical internal link lacks chip topology"
        );
        exact.bindings.clear();
        view.instances.push(exact);
        assert_eq!(
            validate(&view, &owners).unwrap_err(),
            "logical internal link lacks exact chip binding"
        );
    }

    #[test]
    fn logical_bindings_preserve_first_diagnostics() {
        fn check(change: impl FnOnce(&mut InternalTopologyView), expected: &str) {
            let (mut view, owners) = fixture(1);
            change(&mut view);
            assert_eq!(validate(&view, &owners).unwrap_err(), expected);
        }
        check(
            |v| {
                v.instances.push(v.instances[0].clone());
                v.logical_links.get_mut(0).unwrap().mode.rate_bps = Some(200);
            },
            "internal topology instance owners: empty or duplicate identity 'opaque GPU/%2F'",
        );
        check(
            |v| {
                let duplicate = v.instances[0].topology.components[0].clone();
                v.instances[0].topology.components.push(duplicate);
            },
            "internal topology components: empty or duplicate identity 'chip[0]'",
        );
        check(
            |v| {
                let duplicate = v.instances[0].bindings[0].clone();
                v.instances[0].bindings.push(duplicate);
                v.logical_links.get_mut(0).unwrap().mode.rate_bps = Some(200);
            },
            "internal topology ambiguous binding",
        );
        check(
            |v| {
                v.instances[0].bindings[0].endpoint.component = "absent".into();
            },
            "internal topology unknown component 'absent'",
        );
        check(
            |v| {
                v.instances[1].topology.components[0].port_modes.clear();
            },
            "logical internal link lacks supported mode",
        );
        check(
            |v| {
                v.logical_links.get_mut(0).unwrap().mode.rate_bps = Some(200);
            },
            "logical internal link configured mode is unsupported by endpoint",
        );
        check(
            |v| {
                v.logical_links.get_mut(0).unwrap().physical_intent =
                    Some(LogicalLinkPhysicalIntent { cable_length_mm: 0 });
                v.logical_links.get_mut(0).unwrap().owner_path = "absent".into();
            },
            "logical link cable length intent must be positive millimeters",
        );
        check(
            |v| {
                v.logical_links.get_mut(0).unwrap().to_port =
                    v.logical_links.get(0).unwrap().from_port.to_string();
            },
            "duplicate logical internal link terminal occupancy",
        );
        check(
            |v| {
                v.logical_links.get_mut(0).unwrap().from_port = "absent".into();
            },
            "logical internal link references unknown boundary port",
        );
        check(
            |v| {
                let mut other_rack = v.hierarchy[0].clone();
                other_rack.path = "other rack".into();
                v.hierarchy.push(other_rack);
                v.logical_links.get_mut(0).unwrap().owner_path = "other rack".into();
            },
            "logical internal link endpoint crosses rack ownership",
        );
    }

    fn fabric_fixture() -> crate::FabricDef {
        let (view, owners) = fixture(2);
        let mut fabric = crate::FabricDef::new("validation-context-test");
        fabric.graph_hierarchy = view.hierarchy.clone();
        fabric.internal_topology = Some(view);
        fabric.computes.push(crate::ComputeDef {
            path: owners[0].0.into(),
            nvlink_ports: owners[0].2.clone(),
            num_nvlink_ports: 2,
            ..Default::default()
        });
        fabric.switches.push(crate::SwitchDef {
            path: owners[1].0.into(),
            tier: "nvlink".into(),
            ports: owners[1].2.clone(),
            num_ports: 2,
            ..Default::default()
        });
        fabric
            .auxiliary_switch_kinds
            .insert(owners[1].0.into(), crate::schema::NodeKind::NvSwitch);
        fabric
    }

    #[test]
    fn nvlink_envelopes_follow_auxiliary_kinds_not_tier_names() {
        let fabric = fabric_fixture();
        let tray = fabric.switches[0].path.clone();
        assert_eq!(fabric.nvlink_projection().unwrap().ports.len(), 4);

        // The tier name is a label; the typed auxiliary kind decides the envelope.
        let mut relabelled = fabric_fixture();
        relabelled.switches[0].tier = "spine".into();
        let projection = relabelled.nvlink_projection().unwrap();
        assert_eq!(projection.ports.len(), 4);
        assert!(projection.envelopes.contains(&tray));

        // The reserved token without the typed kind is rejected, not trusted.
        let mut untyped = fabric_fixture();
        untyped.auxiliary_switch_kinds.clear();
        let error = untyped.nvlink_projection().unwrap_err();
        assert!(error.contains("auxiliary NvSwitch"), "{error}");
    }

    #[test]
    fn admission_graph_projection_validates_topology_once() {
        let fabric = fabric_fixture();
        TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
        let projection = crate::nvlink_projection::NvlinkProjectionContext::new(&fabric);
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 0);
        // Admission, graph cardinality and graph emission need the same
        // immutable projection, not three independent topology traversals.
        for _ in 0..3 {
            assert_eq!(projection.nvlink_projection().unwrap().ports.len(), 4);
        }
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 1);
    }

    #[test]
    fn subtree_coverage_preserves_structural_errors_and_the_full_model_obligation() {
        let mut fabric = fabric_fixture();
        let port = fabric.computes[0].nvlink_ports[0].path.clone();
        let view = fabric.internal_topology.as_mut().unwrap();
        view.logical_links.clear();
        view.required_nvlink_ports.insert(port.clone());
        let expected = format!("required NVLink port '{port}' has no exact physical connector or authored logical link");
        let start = topology_preparations();
        let checked = fabric.project_subtree_topology().unwrap();
        assert_eq!(topology_preparations() - start, 1);
        assert_eq!(checked.coverage_error.as_ref(), Some(&expected));
        assert!(checked.projection.unwrap().ports.contains_key(&port));
        assert_eq!(fabric.validate_internal_topology().unwrap_err(), expected);
        let view = fabric.internal_topology.as_mut().unwrap();
        view.fabric.transits.push(FabricTransit {
            id: "broken".into(),
            from_port: "missing".into(),
            to_port: port,
            bidirectional: true,
            resources: Vec::new(),
        });
        assert_eq!(
            fabric.project_subtree_topology().err().unwrap(),
            "internal topology unknown transit endpoint"
        );
        assert_eq!(fabric.validate_internal_topology().unwrap_err(), expected);
    }

    #[test]
    fn topology_scope_prepares_once_for_every_consumer_and_matches_a_fresh_projection() {
        let fabric = fabric_fixture();
        let fresh = fabric.nvlink_projection().unwrap();
        TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
        {
            let _scope = fabric.topology_scope();
            let view = fabric.internal_topology.as_ref().unwrap();
            view.validate_fabric(&fabric).unwrap();
            // Plain calls, fresh contexts and a nested scope all reuse the one preparation.
            let direct = fabric.nvlink_projection().unwrap();
            let context = crate::nvlink_projection::NvlinkProjectionContext::new(&fabric);
            context.ensure_valid_topology().unwrap();
            let shared = context.nvlink_projection().unwrap();
            let _nested = fabric.topology_scope();
            view.validate_fabric(&fabric).unwrap();
            // Independent recomputation: same owners, envelopes and forwarding as a fresh run.
            for projection in [&*direct, shared] {
                assert_eq!(
                    format!("{:?}", projection.ports),
                    format!("{:?}", fresh.ports)
                );
                assert_eq!(projection.envelopes, fresh.envelopes);
                assert_eq!(
                    format!("{:?}", projection.forwarding),
                    format!("{:?}", fresh.forwarding)
                );
            }
        }
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 1);
        // After the scope drops nothing is shared, and a clone never shares with its original.
        TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
        fabric.nvlink_projection().unwrap();
        fabric.nvlink_projection().unwrap();
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 2);
        let _scope = fabric.topology_scope();
        let clone = fabric.clone();
        TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
        clone.nvlink_projection().unwrap();
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 1);
    }

    #[test]
    fn topology_scope_does_not_keep_a_failed_check() {
        let mut fabric = fabric_fixture();
        fabric.internal_topology.as_mut().unwrap().instances[0]
            .template
            .clear();
        let _scope = fabric.topology_scope();
        for _ in 0..2 {
            assert!(fabric.nvlink_projection().is_err());
            assert!(fabric
                .internal_topology
                .as_ref()
                .unwrap()
                .validate_fabric(&fabric)
                .is_err());
        }
    }

    #[test]
    fn admission_graph_projection_is_lazy_and_preserves_initial_diagnostics() {
        let mut fabric = fabric_fixture();
        let duplicate = fabric.computes[0].nvlink_ports[0].clone();
        fabric.computes[0].nvlink_ports.push(duplicate);
        fabric.internal_topology.as_mut().unwrap().instances[0]
            .template
            .clear();
        TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
        let context = crate::nvlink_projection::NvlinkProjectionContext::new(&fabric);
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 0);
        assert_eq!(
            context.nvlink_projection().unwrap_err(),
            "duplicate NVLink boundary identity"
        );
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 0);
    }

    #[test]
    fn admission_graph_projection_rejects_invalid_topology() {
        let mut fabric = fabric_fixture();
        fabric.internal_topology.as_mut().unwrap().instances[0]
            .template
            .clear();
        let context = crate::nvlink_projection::NvlinkProjectionContext::new(&fabric);
        assert_eq!(
            context.nvlink_projection().unwrap_err(),
            "internal topology empty template provenance"
        );
    }

    #[test]
    fn admission_graph_projection_retries_projection_and_reuses_successful_topology() {
        let mut fabric = fabric_fixture();
        let topology = fabric.internal_topology.as_mut().unwrap();
        topology.logical_links.clear();
        topology.instances[0].bindings.pop();
        TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
        let context = crate::nvlink_projection::NvlinkProjectionContext::new(&fabric);
        for _ in 0..2 {
            assert_eq!(
                context.nvlink_projection().unwrap_err(),
                "NVLink boundary has missing chip ownership bindings"
            );
            assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 1);
        }
    }

    #[test]
    fn admission_topology_and_projection_share_success_in_either_order() {
        let fabric = fabric_fixture();
        for topology_first in [false, true] {
            TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
            let context = crate::nvlink_projection::NvlinkProjectionContext::new(&fabric);
            if topology_first {
                context.checked_topology().unwrap();
            }
            assert_eq!(context.nvlink_projection().unwrap().ports.len(), 4);
            context.checked_topology().unwrap();
            assert_eq!(context.nvlink_projection().unwrap().ports.len(), 4);
            assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 1);
        }
    }

    #[test]
    fn admission_graph_projection_retries_failed_topology() {
        let mut fabric = fabric_fixture();
        fabric.internal_topology.as_mut().unwrap().instances[0]
            .template
            .clear();
        TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
        let context = crate::nvlink_projection::NvlinkProjectionContext::new(&fabric);
        for checks in 1..=2 {
            assert_eq!(
                context.nvlink_projection().unwrap_err(),
                "internal topology empty template provenance"
            );
            assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), checks);
        }
    }

    #[test]
    fn admission_graph_projection_revalidates_each_operation_and_after_mutation() {
        let mut fabric = fabric_fixture();
        TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
        for checks in 1..=2 {
            let context = crate::nvlink_projection::NvlinkProjectionContext::new(&fabric);
            assert_eq!(context.nvlink_projection().unwrap().ports.len(), 4);
            assert_eq!(context.nvlink_projection().unwrap().ports.len(), 4);
            assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), checks);
        }
        fabric.internal_topology.as_mut().unwrap().instances[0]
            .template
            .clear();
        let context = crate::nvlink_projection::NvlinkProjectionContext::new(&fabric);
        assert_eq!(
            context.nvlink_projection().unwrap_err(),
            "internal topology empty template provenance"
        );
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 3);
    }

    #[test]
    fn immutable_context_projects_without_repeating_topology_validation() {
        let fabric = fabric_fixture();
        TOPOLOGY_VALIDATIONS.with(|count| count.set(0));
        let checked = fabric.validate_internal_topology().unwrap();
        let projection = checked.nvlink_projection().unwrap();
        assert_eq!(projection.ports.len(), 4);
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 1);
        assert_eq!(checked.nvlink_projection().unwrap().ports.len(), 4);
        assert_eq!(TOPOLOGY_VALIDATIONS.with(|count| count.get()), 1);
    }

    #[test]
    fn immutable_context_preserves_projection_guards_and_initial_diagnostics() {
        let mut fabric = fabric_fixture();
        let duplicate = fabric.computes[0].nvlink_ports[0].clone();
        fabric.computes[0].nvlink_ports.push(duplicate);
        fabric.internal_topology.as_mut().unwrap().instances[0]
            .template
            .clear();
        assert_eq!(
            fabric.nvlink_projection().unwrap_err(),
            "duplicate NVLink boundary identity"
        );
        // Endpoint inventory always validated topology before projecting. Its
        // constructor keeps this diagnostic before projection's boundary check.
        assert!(fabric
            .validate_internal_topology()
            .unwrap_err()
            .contains("ambiguous fabric port"));

        let mut fabric = fabric_fixture();
        let topology = fabric.internal_topology.as_mut().unwrap();
        topology.logical_links.clear();
        topology.instances[0].bindings.pop();
        let checked = fabric.validate_internal_topology().unwrap();
        assert_eq!(
            checked.nvlink_projection().unwrap_err(),
            "NVLink boundary has missing chip ownership bindings"
        );
        assert_eq!(
            fabric.nvlink_projection().unwrap_err(),
            "NVLink boundary has missing chip ownership bindings"
        );
    }

    #[test]
    fn immutable_context_revalidates_after_borrowed_model_changes() {
        let mut fabric = fabric_fixture();
        {
            let checked = fabric.validate_internal_topology().unwrap();
            checked.nvlink_projection().unwrap();
        }
        fabric.internal_topology.as_mut().unwrap().instances[0]
            .template
            .clear();
        assert_eq!(
            fabric.validate_internal_topology().unwrap_err(),
            "internal topology empty template provenance"
        );
        assert_eq!(
            fabric.nvlink_projection().unwrap_err(),
            "internal topology empty template provenance"
        );
        let empty = crate::FabricDef::new("empty");
        assert!(empty
            .validate_internal_topology()
            .unwrap()
            .nvlink_projection()
            .unwrap()
            .ports
            .is_empty());
    }
}

/// RT-ARCH-799: the fabric terminals of an instance, the terminals that a fabric connection
/// ends on and that are no device port.
#[cfg(test)]
mod fabric_terminals {
    use super::*;
    use crate::schema::NodeKind;
    use crate::types::FabricDef;

    fn end(component: &str, port: &str) -> TopologyEndpoint {
        TopologyEndpoint {
            component: component.into(),
            port: Some(port.into()),
        }
    }

    /// A site that owns a UPS with one terminal `out`, and the given fabric terminals.
    fn site_with(terminals: Vec<TopologyEndpoint>) -> FabricDef {
        site_with_ports(&["ups"], terminals)
    }

    /// A site that owns one single-terminal (`out`) component per name.
    fn site_with_ports(names: &[&str], terminals: Vec<TopologyEndpoint>) -> FabricDef {
        let mut fabric = FabricDef::new("t");
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: "site".into(),
            path: "site".into(),
            parent_path: None,
            kind: NodeKind::Datacenter,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        });
        let topology = TopologyTemplate {
            components: names
                .iter()
                .map(|name| TopologyComponent {
                    forwarding: None,
                    id: (*name).into(),
                    kind: ComponentKind::Component,
                    ports: vec!["out".into()],
                    pcie: None,
                    parent_component: None,
                    capacity_bytes: None,
                    core_count: None,
                    configured_cuda_ordinal: None,
                    placement: None,
                    no_connect: Vec::new(),
                    length_nm: None,
                    length_unknown: None,
                    specification_id: None,
                    port_modes: BTreeMap::new(),
                })
                .collect(),
            resources: Vec::new(),
            links: Vec::new(),
            configured_numa: None,
        };
        fabric.internal_topology = Some(InternalTopologyView {
            instances: vec![InternalTopologyInstance {
                owner_path: "site".into(),
                template: "t".into(),
                topology: topology.into(),
                bindings: Vec::new(),
                fabric_terminals: terminals,
            }],
            hierarchy: fabric.graph_hierarchy.clone(),
            ..Default::default()
        });
        fabric
    }

    fn validate(fabric: &FabricDef) -> Result<(), String> {
        fabric
            .internal_topology
            .as_ref()
            .unwrap()
            .validate_fabric(fabric)
    }

    #[test]
    fn an_instance_without_fabric_terminals_keeps_its_bytes() {
        let fabric = site_with(Vec::new());
        let instance = &fabric.internal_topology.as_ref().unwrap().instances[0];
        let bytes = serde_json::to_value(instance).unwrap();
        assert!(bytes.get("fabric_terminals").is_none(), "{bytes}");
        let fabric = site_with(vec![end("ups", "out")]);
        let instance = &fabric.internal_topology.as_ref().unwrap().instances[0];
        let bytes = serde_json::to_value(instance).unwrap();
        let back: InternalTopologyInstance = serde_json::from_value(bytes).unwrap();
        assert_eq!(&back, instance);
        assert_eq!(
            instance
                .fabric_terminal_path(&instance.fabric_terminals[0])
                .as_deref(),
            Some("site/ups/out")
        );
    }

    #[test]
    fn a_fabric_terminal_names_a_port_of_a_component_of_its_instance() {
        validate(&site_with(vec![end("ups", "out")])).unwrap();
        let error = validate(&site_with(vec![end("pdu", "out")])).unwrap_err();
        assert!(error.contains("unknown component 'pdu'"), "{error}");
        let error = validate(&site_with(vec![end("ups", "in")])).unwrap_err();
        assert!(error.contains("unknown port 'ups.in'"), "{error}");
        let error = validate(&site_with(vec![end("ups", "out"), end("ups", "out")])).unwrap_err();
        assert!(
            error.contains("ambiguous fabric terminal 'site/ups/out'"),
            "{error}"
        );
    }

    /// RT-ARCH-760: service annotations find their fabric link in one index of the links, not
    /// by a scan of every link per annotation.
    #[test]
    fn service_annotations_are_matched_against_one_index_of_the_fabric_links() {
        use crate::scan_visits::{take, Scan};
        const LINKS: usize = 150;
        let names: Vec<String> = (0..LINKS)
            .flat_map(|link| [format!("a{link}"), format!("b{link}")])
            .collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut fabric =
            site_with_ports(&refs, names.iter().map(|name| end(name, "out")).collect());
        let view = fabric.internal_topology.as_mut().unwrap();
        for link in 0..LINKS {
            let (a, b) = (format!("site/a{link}/out"), format!("site/b{link}/out"));
            view.fabric_links.push(InternalFabricLink {
                id: format!("l{link}"),
                from_port: a.clone(),
                to_port: b.clone(),
                medium: crate::types::CableMedium::Copper,
                segment_cable_ids: Vec::new(),
                resources: Vec::new(),
            });
            // Every other annotation names the link backwards.
            let (from_port, to_port) = if link % 2 == 0 { (a, b) } else { (b, a) };
            view.fabric.links.push(FabricLinkServices {
                from_port,
                to_port,
                resources: Vec::new(),
            });
        }
        take(Scan::ServiceLinkRows);
        validate(&fabric).expect("annotations match their links");
        let visits = take(Scan::ServiceLinkRows);
        assert!(
            visits <= LINKS,
            "{visits} link visits for {LINKS} annotations over {LINKS} links"
        );
        // An annotation without a link, and a link annotated twice, are still refused.
        let mut unmatched = fabric.clone();
        unmatched.internal_topology.as_mut().unwrap().fabric.links[3].to_port =
            "site/b4/out".into();
        assert!(validate(&unmatched).is_err());
        let mut twice = fabric.clone();
        let again = twice.internal_topology.as_ref().unwrap().fabric.links[5].clone();
        twice
            .internal_topology
            .as_mut()
            .unwrap()
            .fabric
            .links
            .push(again);
        assert!(validate(&twice).is_err());
    }

    #[test]
    fn a_fabric_link_may_end_on_a_fabric_terminal_and_only_on_one() {
        let mut fabric = site_with(vec![end("ups", "out")]);
        let view = fabric.internal_topology.as_mut().unwrap();
        view.fabric_links.push(InternalFabricLink {
            id: "cord".into(),
            from_port: "site/ups/out".into(),
            to_port: "site/elsewhere".into(),
            medium: crate::types::CableMedium::Copper,
            segment_cable_ids: Vec::new(),
            resources: Vec::new(),
        });
        let error = validate(&fabric).unwrap_err();
        assert!(error.contains("invalid fabric link 'cord'"), "{error}");
    }
}

#[cfg(test)]
mod forwarding_parts {
    use super::*;

    fn part(kind: ComponentKind, protocol: &str) -> TopologyComponent {
        let ports = vec!["a".to_string(), "b".to_string()];
        TopologyComponent {
            forwarding: Some(PortForwarding::AllPorts),
            id: "x".into(),
            kind,
            port_modes: ports
                .iter()
                .map(|port| {
                    (
                        port.clone(),
                        vec![InterfaceMode {
                            protocol: protocol.into(),
                            ..Default::default()
                        }],
                    )
                })
                .collect(),
            ports,
            pcie: None,
            parent_component: None,
            capacity_bytes: None,
            core_count: None,
            configured_cuda_ordinal: None,
            placement: None,
            no_connect: Vec::new(),
            length_nm: None,
            length_unknown: None,
            specification_id: None,
        }
    }

    /// A part that says it forwards is joined by one hub of the internal graph, whatever its kind
    /// and protocol; one that does not say so is not.
    #[test]
    fn a_part_that_says_it_forwards_joins_its_terminals() {
        for kind in [
            ComponentKind::ConnectorCage,
            ComponentKind::PcieSwitch,
            ComponentKind::Component,
            ComponentKind::NetworkAsic,
        ] {
            assert!(part(kind.clone(), "pcie").joins_terminals(), "{kind:?}");
        }
        let mut silent = part(ComponentKind::ConnectorCage, "pcie");
        silent.forwarding = None;
        assert!(!silent.joins_terminals());
        // A link or a bus joins its terminals without saying so, as before.
        let mut link = part(ComponentKind::InternalLink, "ethernet");
        link.forwarding = None;
        assert!(link.joins_terminals());
    }

    /// An NVLink chip is joined by the NVLink projection's crossbar, so the internal graph builds
    /// no second hub for it; a network ASIC with other terminals is an ordinary forwarding part.
    #[test]
    fn an_nvlink_chip_gets_no_second_hub() {
        let chip = part(ComponentKind::NetworkAsic, "nvlink");
        assert!(chip.is_nvlink_chip());
        assert!(!chip.joins_terminals());
        let asic = part(ComponentKind::NetworkAsic, "ethernet");
        assert!(!asic.is_nvlink_chip());
        assert!(asic.joins_terminals());
    }

    /// Only parts that can own a forwarding hub may say they forward.
    #[test]
    fn devices_and_graph_kinds_without_a_hub_cannot_forward() {
        for kind in [
            ComponentKind::Computer,
            ComponentKind::Switch,
            ComponentKind::Nic,
            ComponentKind::Transceiver,
            ComponentKind::Connector,
            ComponentKind::Gpu,
            ComponentKind::InternalLink,
        ] {
            assert!(!kind.may_forward(), "{kind:?}");
        }
        assert!(ComponentKind::PcieSwitch.may_forward());
    }
}
