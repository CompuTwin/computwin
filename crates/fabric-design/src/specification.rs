//! Typed physical component specifications, independent of HDL source spelling.
use fabric_model::authored_connectors::{design_connector_catalog, AuthoredConnector};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// External component specification format, with the `power` and serial protocols, the flat
/// power mode fields and the `current_rating` fact (RT-ARCH-387, RT-ARCH-744, RT-ARCH-799). The
/// reader accepts this format only.
pub const SPECIFICATION_FORMAT: &str = "computwin.specifications.v1";

/// Specification input or binding failure; messages retain the owning component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecificationError(pub String);
impl std::fmt::Display for SpecificationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for SpecificationError {}

/// An authored role, preserving logical groups separately from physical components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    Datacenter,
    Floor,
    Hall,
    Row,
    /// Logical topology containment with one explicit closed role; never a physical Row.
    TopologyScope,
    Plane,
    /// Explicit tray containment without an inferred electronic device. A tray that states
    /// `module_positions` (and `rack_units`) is a module tray: a rack-mounted unit of a stated height
    /// that holds panel modules side by side (shuffle parts, cassettes), which have no height of
    /// their own (RT-ARCH-814 decision 28).
    Tray,
    Rack,
    /// Passive, terminal-less cooling or power inventory.
    RackEquipment,
    Computer,
    Board,
    Socket,
    /// Authored logical CPU group; does not enumerate packages or cores.
    Cpu,
    /// Authored logical memory group; does not enumerate physical modules.
    Memory,
    /// Generic NIC identity, distinct from a controller chip.
    Nic,
    CpuPackage,
    Die,
    Core,
    MemoryModule,
    MemoryChip,
    PcieSwitch,
    NicController,
    StorageDevice,
    Hdd,
    StorageController,
    PcieRootComplex,
    PcieBridge,
    MemoryController,
    NetworkAsic,
    GpuPackage,
    ConnectorCage,
    Transceiver,
    Connector,
    /// A part that is neither compute nor network (regulator, capacitor, bridge chip, storage
    /// card): ordinary internal inventory that may own terminals and interfaces and sits wherever
    /// its `allowed_parents` permit. It carries no semantics beyond that.
    Component,
    Switch,
    Panel,
    Cable,
    InternalLink,
    /// Configured service relation; never a physical component or purchased cable.
    ServiceLink,
    Assembly,
    /// Nonhardware request for one two-ended cable between two terminals
    /// (RT-ARCH-122). It is realized as exactly one allowed cable stock named
    /// by `RT_ALLOWED_CABLE_STOCK` on the request cell and never lowers itself.
    LinkRequest,
}

impl ComponentKind {
    /// Whether a part of this kind forwards the network between its ports: a network switch
    /// (RT-ARCH-988; the hub the fabric components count is its crossbar).
    pub fn forwards_network(self) -> bool {
        self == Self::Switch
    }

    /// Terminal-less facility scopes preserve containment without claiming hardware.
    pub fn is_facility(self) -> bool {
        matches!(
            self,
            Self::Datacenter | Self::Floor | Self::Hall | Self::Row | Self::Plane | Self::Tray
        )
    }

    /// A device: the part that owns ports with a logical index, services, bandwidth and a device
    /// row (a computer or a switch). The one place the pair is named (RT-ARCH-989).
    pub fn is_device(self) -> bool {
        matches!(self, Self::Computer | Self::Switch)
    }

    /// Whether reference designators are unique within the nearest enclosing part of this kind:
    /// a designator is printed on a board and matched in its routed netlist, so a board is the
    /// scope in which two parts may not share one (RT-ARCH-799: the permission lives here, on
    /// the vocabulary type, and not as a kind test where designators are checked).
    pub fn scopes_designators(self) -> bool {
        matches!(self, Self::Board)
    }

    /// Whether a part of this kind has pins (balls) a vendor pin table can be compared with, so a
    /// design that exports its terminals without naming a table is told it is not compared.
    pub fn carries_vendor_pins(self) -> bool {
        matches!(self, Self::CpuPackage)
    }
}

/// Provenance for explicitly authored facts, including illustrative fixtures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceEvidence {
    pub title: String,
    pub reference: String,
    pub revision: String,
}

/// An authored fact that substitutes for a part CompuTwin cannot express.
/// `fact` is a JSON pointer into the component specification (`""` marks the
/// whole component); the substituted value must never be reported as known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandIn {
    pub fact: String,
    pub actual: String,
    pub reason: String,
}

/// A real part the component includes that the model leaves out (a shuffle
/// board, leads, a storage card), so reports name it instead of undercounting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Omission {
    pub part: String,
    /// Count per component instance; at least one.
    pub quantity: u64,
    pub reason: String,
}

/// One concrete authored fact marked by a stand-in selector. `display` names
/// array elements by their `id` where they have one (`terminals[b0].connector`);
/// `authored` is the substituted value, null for a whole component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedStandIn {
    /// The authored selector this fact was expanded from.
    pub selector: String,
    pub pointer: String,
    pub display: String,
    pub authored: serde_json::Value,
    pub actual: String,
    pub reason: String,
}

fn unescape_pointer_segment(segment: &str) -> String {
    segment.replace("~1", "/").replace("~0", "~")
}

fn escape_pointer_segment(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

/// Expand a stand-in selector against an authored component document into
/// `(JSON pointer, display path)` pairs.
fn expand_stand_in_selector(
    authored: &serde_json::Value,
    selector: &str,
) -> Result<Vec<(String, String)>, String> {
    if selector.is_empty() {
        return Ok(vec![(String::new(), "whole component".into())]);
    }
    let Some(rest) = selector.strip_prefix('/') else {
        return Err("must be empty or start with '/'".into());
    };
    // (value, pointer, display) for every partial match.
    let mut matches = vec![(authored, String::new(), String::new())];
    for raw in rest.split('/') {
        let (key, id) = match raw.strip_suffix(']').and_then(|s| s.split_once('[')) {
            Some((key, filter)) => {
                let filter = if let Some(prefix) = filter.strip_prefix("id^=") {
                    IdFilter::Prefix(unescape_pointer_segment(prefix))
                } else if let Some(ids) = filter.strip_prefix("id=") {
                    IdFilter::Any(ids.split(',').map(unescape_pointer_segment).collect())
                } else {
                    return Err(format!("has an unsupported filter [{filter}]"));
                };
                (unescape_pointer_segment(key), Some(filter))
            }
            None => (unescape_pointer_segment(raw), None),
        };
        let mut next = Vec::new();
        let mut listed_seen = BTreeSet::new();
        for (value, pointer, display) in matches {
            match (value, key.as_str(), &id) {
                (serde_json::Value::Array(items), "*", None) => {
                    for (index, item) in items.iter().enumerate() {
                        next.push((
                            item,
                            format!("{pointer}/{index}"),
                            format!("{display}[{}]", element_label(item, index)),
                        ));
                    }
                }
                (serde_json::Value::Array(items), index, None) => {
                    if let Some((index, item)) = index
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| items.get(index).map(|item| (index, item)))
                    {
                        next.push((
                            item,
                            format!("{pointer}/{index}"),
                            format!("{display}[{}]", element_label(item, index)),
                        ));
                    }
                }
                (serde_json::Value::Object(map), key, id) => {
                    let Some(child) = map.get(key) else { continue };
                    let child_pointer = format!("{pointer}/{}", escape_pointer_segment(key));
                    let child_display = if display.is_empty() {
                        key.to_owned()
                    } else {
                        format!("{display}.{key}")
                    };
                    match id {
                        None => next.push((child, child_pointer, child_display)),
                        Some(id) => {
                            let serde_json::Value::Array(items) = child else {
                                continue;
                            };
                            for (index, item) in items.iter().enumerate() {
                                let Some(item_id) =
                                    item.get("id").and_then(serde_json::Value::as_str)
                                else {
                                    continue;
                                };
                                let selected = match id {
                                    IdFilter::Any(ids) => {
                                        let listed = ids.iter().any(|id| id == item_id);
                                        if listed {
                                            listed_seen.insert(item_id.to_owned());
                                        }
                                        listed
                                    }
                                    IdFilter::Prefix(prefix) => {
                                        item_id.starts_with(prefix.as_str())
                                    }
                                };
                                if selected {
                                    next.push((
                                        item,
                                        format!("{child_pointer}/{index}"),
                                        format!("{child_display}[{item_id}]"),
                                    ));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(IdFilter::Any(ids)) = &id {
            if let Some(missing) = ids.iter().find(|id| !listed_seen.contains(*id)) {
                return Err(format!("lists id {missing:?}, which names no element"));
            }
        }
        matches = next;
    }
    if matches.is_empty() {
        return Err("does not name an authored fact".into());
    }
    Ok(matches
        .into_iter()
        .map(|(_, pointer, display)| (pointer, display))
        .collect())
}

enum IdFilter {
    Any(Vec<String>),
    Prefix(String),
}

fn element_label(item: &serde_json::Value, index: usize) -> String {
    item.get("id")
        .and_then(serde_json::Value::as_str)
        .map_or_else(|| index.to_string(), str::to_owned)
}

/// Port direction expresses a role, not the compatibility of a protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PortDirection {
    Inout,
    Input,
    Output,
}

/// Configured topology role of a logical device port, independent of HDL I/O.
/// This hint does not infer a physical pin direction or constrain connectivity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopologyDirection {
    Up,
    Down,
    Fabric,
}

/// An elaborated HDL interface. Width counts attachments, not implicit lanes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HdlPort {
    pub direction: PortDirection,
    pub width: usize,
}

/// Explicit HDL parameter values share the manifest and elaborator contract.
pub use crate::project::ParameterValue;

/// Only literals and explicit parameter references supply numbers; unknown stays unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Scalar {
    Literal { literal: u64 },
    Parameter { parameter: String },
    Unknown { unknown: String },
}

/// Integer units avoid loss of precision for capacities, rates, dimensions and power.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Count,
    Bytes,
    BitsPerSecond,
    BytesPerSecond,
    /// Length units (RT-ARCH-797). A cable `length` fact may use any of them;
    /// it is held exactly as whole nanometers.
    Nanometers,
    Micrometers,
    Millimeters,
    Centimeters,
    Meters,
    Milliwatts,
    /// Optical loss in whole millidecibels (RT-ARCH-817): a passive part's `internal_loss` and an
    /// optical mode's `max_channel_insertion_loss`.
    Millidecibels,
    /// Fiber attenuation in whole millidecibels per kilometer, a cable's `attenuation`.
    MillidecibelsPerKilometer,
    /// Latency in whole picoseconds (RT-ARCH-818): a passive part's `internal_latency`, a mode's
    /// `forwarding_latency` and `optic_latency`.
    Picoseconds,
    /// Propagation delay in whole picoseconds per meter, a cable's `propagation_delay`.
    PicosecondsPerMeter,
    /// Current, for a conductor's `current_rating` (RT-ARCH-387).
    Milliamps,
    RackUnits,
    /// Configured identity index; never a quantity, count or capacity.
    Ordinal,
}

impl Unit {
    /// The exact length unit, when this is one.
    pub fn length_unit(self) -> Option<fabric_model::LengthUnit> {
        use fabric_model::LengthUnit;
        Some(match self {
            Self::Nanometers => LengthUnit::Nanometers,
            Self::Micrometers => LengthUnit::Micrometers,
            Self::Millimeters => LengthUnit::Millimeters,
            Self::Centimeters => LengthUnit::Centimeters,
            Self::Meters => LengthUnit::Meters,
            _ => return None,
        })
    }
}

/// A fact carries its unit even when its value is explicitly unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quantity {
    pub value: Scalar,
    pub unit: Unit,
}

pub use fabric_model::optical::{FiberGrade, FiberType};
pub use fabric_model::polarity::{FaceAdapter, FiberMap};

/// The fiber a cable holds, or a passive part holds inside it (RT-ARCH-817). A multimode fiber
/// states its grade; a single-mode fiber may omit it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FiberSpecification {
    #[serde(rename = "type")]
    pub fiber_type: FiberType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<FiberGrade>,
}

/// The one spelling of "no fiber inside" a passive part states: `"fiber": "none"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoFiber {
    None,
}

/// What a passive part states about the fiber inside it (RT-ARCH-817). An adapter panel holds no
/// fiber inside and says `"none"`; absent means the part states nothing (unknown).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum PanelFiber {
    Inside(FiberSpecification),
    None(NoFiber),
}

/// The adapter at each face of a passive part (RT-ARCH-817): one value for an adapter of one
/// mated pair, a value per side for a part with fiber inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum PanelFaceAdapter {
    One(FaceAdapter),
    Sides(FaceAdapterSides),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceAdapterSides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<FaceAdapter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<FaceAdapter>,
}

/// The reach of an optical mode (RT-ARCH-817): one length for every grade, or a length per grade
/// where it varies (a short-reach multimode optic reaches further on a better grade).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Reach {
    Single(Quantity),
    ByGrade(ReachByGrade),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReachByGrade {
    pub by_grade: BTreeMap<FiberGrade, Quantity>,
}

/// A cable's manufactured polarity type is written as `type_a`, `type_b` or `type_c` and held as
/// the model's `PolarityType`.
mod polarity_name {
    use fabric_model::PolarityType;
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        value: &Option<PolarityType>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(polarity) => {
                serializer.serialize_str(fabric_model::polarity::polarity_name(*polarity))
            }
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<PolarityType>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|name| {
                fabric_model::polarity::parse_polarity(&name).ok_or_else(|| {
                    D::Error::custom(format!(
                        "polarity {name:?} is not `type_a`, `type_b` or `type_c`"
                    ))
                })
            })
            .transpose()
    }
}

/// Basis of an authored power fact; neither basis is measured workload
/// consumption. Defined in fabric-model, beside the budgets that carry it.
pub use fabric_model::power::PowerBasis;

/// Facts are an explicit typed catalog; unknown field names are rejected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ComponentFacts {
    pub capacity: Option<Quantity>,
    pub length: Option<Quantity>,
    pub width: Option<Quantity>,
    pub height: Option<Quantity>,
    pub depth: Option<Quantity>,
    pub power: Option<Quantity>,
    pub power_basis: Option<PowerBasis>,
    pub rack_units: Option<Quantity>,
    /// How many modules (shuffle parts, cassettes) a `tray` holds side by side; a tray that states
    /// it is a module tray (RT-ARCH-814 step 4b.3g). Only a tray may state it. Omitted when absent
    /// so existing captured specifications keep their bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module_positions: Option<Quantity>,
    /// The most current a conductor (cable, assembly or internal link) is rated to carry,
    /// beside its `length` (RT-ARCH-387). Omitted when absent so existing captured
    /// specifications keep their bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_rating: Option<Quantity>,
    pub gpu_count: Option<Quantity>,
    pub core_count: Option<Quantity>,
    /// Configured execution ordinal of one exact GPU package. Only a
    /// `gpu_package` may declare it; a device-level value never numbers chips.
    /// Omitted when absent so existing captured specifications keep their bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cuda_ordinal: Option<Quantity>,
    /// Authored logical identity within a Plane scope; never derived from names or order.
    /// Absent and explicitly unknown values remain distinct from known ordinal zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logical_plane_ordinal: Option<Quantity>,
}

/// Granularity is declared independently from protocol and HDL vector width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Granularity {
    Link,
    Lane,
    Pin,
    Bus,
}

/// Protocol names belong to the physical schema, not HDL identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Ethernet,
    #[serde(rename = "infiniband")]
    InfiniBand,
    Nvlink,
    Pcie,
    Ddr,
    CpuInterconnect,
    Usb,
    Sata,
    Sas,
    Optical,
    Electrical,
    /// A power terminal: its mode carries the voltage range and the current limit
    /// (RT-ARCH-387). Direction is the Verilog port direction.
    Power,
    /// Serial and debug protocols are ordinary protocols on ordinary terminals
    /// (RT-ARCH-744); nothing in the engine treats one of them specially.
    Jtag,
    Uart,
    Spi,
    I2c,
    I2s,
    Sd,
}

impl Protocol {
    /// Whether a computer or switch terminal that carries this protocol is a logical port
    /// (RT-ARCH-799): a port of the network that reachability and coverage enumerate, which
    /// needs a `logical_index`. Power, USB and the serial and debug protocols are not: a
    /// terminal that carries only those is an ordinary terminal that a cord or cable can end
    /// on, and nothing orders it. Every other protocol keeps the requirement, so a data port
    /// that forgets its index is still an error.
    pub fn needs_logical_index(self) -> bool {
        !matches!(
            self,
            Protocol::Power
                | Protocol::Usb
                | Protocol::Jtag
                | Protocol::Uart
                | Protocol::Spi
                | Protocol::I2c
                | Protocol::I2s
                | Protocol::Sd
        )
    }
}

/// Supported operating mode; capacity is not a configured link selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    #[serde(default)]
    pub generation: Option<u8>,
    pub id: String,
    pub protocol: Protocol,
    pub rate_bps: Option<Scalar>,
    pub lanes: Option<Scalar>,
    /// Voltage range of a `power` mode in millivolts. A source's range is what it delivers; a
    /// load's is what it accepts. Both or neither, and only with the `power` protocol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_min_mv: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_max_mv: Option<u64>,
    /// Most current a `power` terminal sources or accepts, in milliamps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_limit_ma: Option<u64>,
    /// Largest channel insertion loss the optic of this mode accepts (RT-ARCH-817), in
    /// millidecibels. Optical modes only; the mating at the optic itself is not counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_channel_insertion_loss: Option<Quantity>,
    /// Longest fiber run the optic of this mode supports (RT-ARCH-817), in any length unit:
    /// one length for every grade, or `{ "by_grade": { "om3": Q, "om4": Q } }` where it varies
    /// with the grade of the worst fiber on the path. Optical modes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<Reach>,
    /// The fiber type the optic of this mode requires (RT-ARCH-817). Optical modes only; a mode
    /// that states its reach by grade states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fiber_type: Option<FiberType>,
    /// Time a frame takes to cross this device from an ingress port of this mode to an egress
    /// port, in picoseconds (RT-ARCH-818): a forwarding device's own figure, port to port, through
    /// everything inside it. Cut-through and store-and-forward are different modes. Absent means
    /// unknown, never zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarding_latency: Option<Quantity>,
    /// Time the optic of this mode adds each time a frame enters or leaves it (forward error
    /// correction is the usual source), in picoseconds (RT-ARCH-818). Optical modes only; absent
    /// means the optic adds nothing beyond the device's forwarding latency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optic_latency: Option<Quantity>,
}

/// Physical terminal identity local to one component instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terminal {
    pub id: String,
    pub modes: Vec<String>,
    #[serde(default)]
    pub logical_index: Option<u32>,
    /// Explicit topology hint; absence retains the system model's Fabric default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology_direction: Option<TopologyDirection>,
    #[serde(default)]
    pub export: Option<ExportedTerminal>,
    #[serde(default)]
    pub connector: Option<String>,
    #[serde(default)]
    pub lane_group: Option<String>,
}

/// A wrapper terminal exposes a child interface without creating another physical endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportedTerminal {
    pub instance: Vec<String>,
    pub interface: String,
    pub bit: usize,
}

/// Switch placement role is authored, never parsed from a module name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchTier {
    Access,
    /// Explicit router role in grouped fabrics, independent of leaf/spine placement.
    Endpoint,
    Leaf,
    Spine,
    Core,
    /// Explicit processor-network role used by the CM-2 corpus sketch.
    /// It remains a generic switch port rather than a leaf-tier designation.
    Processor,
    /// Explicit compute-tier role of a router integrated beside a computer in a
    /// direct-network blade (torus/mesh), not a leaf-tier designation.
    Compute,
    /// NVLink switch enclosure, with forwarding owned by its explicit ASICs.
    Nvlink,
}

/// Logical port forwarding capability, not physical wiring or bandwidth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortForwarding {
    AllPorts,
}

/// Physical medium of a purchased cable/assembly or an explicit internal link.
/// `copper` covers DAC and AEC assemblies. The `backplane` and `electrical` media have no native
/// consumer and are rejected (RT-ARCH-740); backplane interconnect is authored copper
/// assemblies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CableMedium {
    Fiber,
    Copper,
}

/// Cable stock facts belong to the cable component, never a connectivity net.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CableSpecification {
    pub medium: CableMedium,
    /// The retired cable-level connector (RT-ARCH-974). It is never read: a specification that
    /// carries it is refused by name in `validate`, because the connector of a cable end is the
    /// `connector` of the cable's terminal for that end.
    #[serde(default, rename = "connector", skip_serializing)]
    pub retired_connector: Option<serde_json::Value>,
    pub positions: Scalar,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fiber_strands: Option<Scalar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copper_lanes: Option<Scalar>,
    /// RT-ARCH-105: explicit passive strand map of a multi-ended assembly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assembly: Option<CableAssemblySpecification>,
    /// Fixed manufactured continuity of an ordinary two-ended cable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_map: Option<BinaryCablePositionMapSpecification>,
    /// Fiber attenuation of this cable stock in millidecibels per kilometer, for the wavelength
    /// its source names (RT-ARCH-817). Fiber cables only; absent means unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attenuation: Option<Quantity>,
    /// The fiber this cable stock holds (RT-ARCH-817). Fiber cables only; absent means unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fiber: Option<FiberSpecification>,
    /// The manufactured polarity type, as a designer orders it: `type_a` (position p to p),
    /// `type_b` (p to N-1-p) or `type_c` (p to p^1) on this cable's connector (RT-ARCH-817). Fiber
    /// cables only; absent means unknown.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "polarity_name"
    )]
    pub polarity: Option<fabric_model::PolarityType>,
    /// Propagation delay of this cable stock in picoseconds per meter (RT-ARCH-818). Absent means
    /// unknown, never zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub propagation_delay: Option<Quantity>,
}

/// Exact ordinary cable position continuity. Source JSON reuses neutral strand types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BinaryCablePositionMapSpecification {
    pub schema_version: u32,
    pub strands: Vec<fabric_model::cable_assembly::AssemblyStrand>,
}

/// Exact passive position continuity of one multi-ended cable assembly
/// (RT-ARCH-105). A strand end names a whole face: the lane-group id of the
/// common face or of a multi-lane branch face (RT-ARCH-122), or an ungrouped
/// branch terminal id, plus a zero-based position.
/// The map is a manufacturer fact and is never derived from lane order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CableAssemblySpecification {
    pub strands: Vec<fabric_model::cable_assembly::AssemblyStrand>,
}

/// Fixed maps and selectable pools are distinct, preventing arbitrary port invention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TerminalBinding {
    Fixed {
        terminals: Vec<String>,
    },
    Pool {
        allowed: Vec<String>,
        width: usize,
    },
    /// The terminals of one `terminal_templates` run, in order (RT-ARCH-744). The width is the
    /// run's count; the bound form is `Fixed`.
    Template {
        template: String,
    },
}

/// Mapping order is the elaborated HDL port bit order, not a parsed display index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub direction: PortDirection,
    pub granularity: Granularity,
    pub binding: TerminalBinding,
    #[serde(default)]
    pub required: bool,
}

/// A lane group preserves the physical grouping and exact lane order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneGroup {
    pub id: String,
    pub terminals: Vec<String>,
}

/// A run of identical terminals (RT-ARCH-744): `ports` terminals, for a device whose port count
/// follows design parameters. It generates, in order, the terminals `<id><n>` with the same
/// modes, connector and topology direction; the one interface whose binding is
/// `{"kind": "template", "template": <id>}` binds them in order. `logical_index` of a generated
/// terminal is its ordinal, counted on from the runs before it in the specification (so two runs
/// never share an index). The run is expanded when the specification is bound to an instance,
/// once per parameter binding; a bound specification lists ordinary terminals and interface
/// bindings and no template. With `faces` a port is several lane faces and with `cage` the faces
/// sit in cages with installed optics (see [`TemplateFaces`] and [`TemplateCage`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalTemplate {
    pub id: String,
    pub ports: TemplateCount,
    pub modes: Vec<String>,
    #[serde(default)]
    pub connector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology_direction: Option<TopologyDirection>,
    /// Lane faces: each port of the run is `per_port` faces of `lanes` lanes (see
    /// [`TemplateFaces`]). Absent: one terminal per port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<TemplateFaces>,
    /// Cages holding the run's faces, with their optics. Requires `faces`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cage: Option<TemplateCage>,
}

/// The lane faces of a run (RT-ARCH-814 step 4b.3i-templates). Port `n` of the run has the faces
/// `f = n * per_port + j` for `j` in `0..per_port`; face `f` is the lane group `<id><f>` of the
/// terminals `<id><f>_<y>` for `y` in `0..lanes`, each with the run's modes, connector and
/// topology direction. The interface that binds the run gets the terminals in face order, then
/// lane order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateFaces {
    pub per_port: u64,
    pub lanes: u64,
}

/// The cages of a run (RT-ARCH-814 step 4b.3i-templates). Cage `c` is the partition
/// `<id><c>` of the stated form factor and capacity, one slice of `slice_capacity_bps` per
/// terminal of its faces in order; `c` counts on across every run with a `cage` block, in
/// specification order. By default a cage is one port of its run (`faces.per_port` faces). With
/// `faces_per_cage` the faces of all the cage runs, in order, are packed that many to a cage, so a
/// cage may hold the last face of one run and the first of the next (a down face and an up face
/// of a switch with an odd number of faces each way); every cage run must then state the same
/// block, and the faces must fill whole cages. The optional `transceiver` installs the optic
/// `<transceiver.id><c>` in cage `c` with `port_index` `c` and `port_label` `c + 1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateCage {
    pub id: String,
    pub form_factor: String,
    pub capacity_bps: u64,
    pub slice_capacity_bps: u64,
    pub lane_mapping_unknown: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces_per_cage: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transceiver: Option<TemplateTransceiver>,
}

/// The optic installed in every cage of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateTransceiver {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_number: Option<String>,
}

/// The count of a run of identical terminals: a literal or one parameter. No arithmetic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateCount {
    Literal(u64),
    Parameter(String),
}

/// The refusal of a rack specification that declares terminals (RT-ARCH-814 decision 26): a rack
/// is a transparent container, so its ports pass nets through and what a port bit reaches is what
/// the design's wiring says. One sentence names each field that blocks and what to do
/// (RT-ARCH-969); an empty list declares nothing and does not block.
pub fn rack_declares_no_terminals(fields: &[&str]) -> String {
    let named: Vec<String> = fields.iter().map(|field| format!("`{field}`")).collect();
    format!(
        "a rack declares no terminals: remove its {} from the specification (its boundary is derived from the design's wiring)",
        named.join(", ")
    )
}

/// The refusal of a cable specification that still states `cable.connector` (RT-ARCH-974): the
/// connector of a cable end is the `connector` of the cable's terminal for that end, so a cable
/// whose ends differ states each end's connector on its terminal and one whose ends are equal
/// states the same spelling on both. It is never read.
pub fn cable_declares_no_connector(terminals: &[&str]) -> String {
    let named: Vec<String> = terminals.iter().map(|id| format!("`{id}`")).collect();
    format!(
        "a cable declares no connector: remove `cable.connector` from the specification and state the connector of each end as the `connector` of its terminal ({})",
        named.join(", ")
    )
}

/// The most terminals one template generates; a larger run is an authoring mistake.
const MAX_TEMPLATE_TERMINALS: u64 = 1 << 20;

/// Breakout mappings reference distinct terminals and preserve one assembly identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Breakout {
    pub id: String,
    pub upstream: String,
    pub downstream: Vec<String>,
}

/// Physical containment permissions do not turn ordinary composition scopes into hardware.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Containment {
    pub allowed_parents: Vec<ComponentKind>,
    pub allowed_children: Vec<ComponentKind>,
}

/// Internal connectivity is explicitly distinct from replaceable external cable stock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InternalLinkSpecification {
    #[serde(default)]
    pub scope: InternalLinkScope,
    pub protocol: Protocol,
    pub mode: String,
    pub topology: InternalLinkTopology,
    pub bidirectional: bool,
}

/// A configured capacity in bytes/s, scoped to an explicit device or fabric owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceResourceSpecification {
    pub id: String,
    pub capacity: Quantity,
}

/// Typed owner and endpoint class of a nonhardware service relation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceScope {
    Device,
    FabricTransit,
}

/// Ordinary HDL wires bind these terminals; the relation carries no physical realization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceLinkSpecification {
    /// Optional logical stage identity, distinct from its HDL relation-cell name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub scope: ServiceScope,
    pub from_terminal: String,
    pub to_terminal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium: Option<String>,
    pub bidirectional: bool,
    #[serde(default)]
    pub resources: Vec<String>,
}

/// Explicit enclosure scope; a rack link retains unknown physical realization.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InternalLinkScope {
    #[default]
    Device,
    Rack,
}

/// Shared buses retain fanout semantics instead of fabricated independent cables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InternalLinkTopology {
    PointToPoint,
    SharedBus,
}

/// Typed parameter equality is the only conditional membership mechanism.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParameterCondition {
    pub parameter: String,
    pub equals: ParameterValue,
}

/// Relative instance paths reference HDL inventory; they cannot create inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NumaMember {
    pub path: Vec<String>,
    #[serde(default)]
    pub when: Option<ParameterCondition>,
}

/// Configured socket identity, optionally bound to an explicitly authored physical socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NumaSocket {
    pub id: String,
    /// Omission preserves configured membership without inventing physical socket inventory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<String>>,
}

/// Configured membership supplies no measured locality or implicit chip population.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NumaDomain {
    pub id: String,
    pub socket_id: String,
    #[serde(default)]
    pub cpu: Vec<NumaMember>,
    #[serde(default)]
    pub memory: Vec<NumaMember>,
    #[serde(default)]
    pub devices: Vec<NumaMember>,
}

/// An instance shared by explicit owner-relative CPU paths. Each optional geometry
/// field is independent. Capacity is the total of this instance across its members.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CpuCache {
    pub id: String,
    pub level: std::num::NonZeroU8,
    pub kind: CacheKind,
    pub cpu: Vec<Vec<String>>,
    pub capacity_bytes: Option<std::num::NonZeroU64>,
    pub line_bytes: Option<std::num::NonZeroU64>,
    pub sets: Option<std::num::NonZeroU64>,
    pub ways: Option<std::num::NonZeroU64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheKind {
    Instruction,
    Data,
    Unified,
}

/// Explicit configured socket identities and NUMA domains local to a computer instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NumaTopology {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub caches: Vec<CpuCache>,
    pub sockets: Vec<NumaSocket>,
    pub domains: Vec<NumaDomain>,
}

/// Conditional members have been resolved against the selected ordinary HDL parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundNumaDomain {
    pub id: String,
    pub socket_id: String,
    pub cpu: Vec<Vec<String>>,
    pub memory: Vec<Vec<String>>,
    pub devices: Vec<Vec<String>>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundNumaTopology {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub caches: Vec<CpuCache>,
    pub sockets: Vec<NumaSocket>,
    pub domains: Vec<BoundNumaDomain>,
}

/// One immutable, versioned device or link description.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentSpecification {
    /// Authored geometry and policies; no import or route feasibility is implied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_context: Option<fabric_model::PhysicalContext>,
    /// Owner-local configured service capacities, independent of physical line rate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_resources: Vec<ServiceResourceSpecification>,
    /// Exact service relation implemented by a nonhardware HDL primitive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_link: Option<ServiceLinkSpecification>,
    /// Resource references on a direct physical cable, owned by its explicit datacenter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fabric_service_resources: Vec<String>,
    /// Component-scoped PCIe labels; these imply no service capacity or terminal rating.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcie: Option<fabric_model::internal_topology::PcieFacts>,
    /// Explicit installed optics, bound to existing physical capacity partitions.
    /// An unbound partition does not imply an installed transceiver.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transceivers: Vec<InstalledTransceiver>,
    /// Exact authored BOM identity; no manufacturer or internal facts are inferred.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_number: Option<String>,
    /// Explicit configured BOM model label; never inferred from a part identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_model: Option<String>,
    /// Explicit passive equipment role; no capabilities are inferred from labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rack_equipment: Option<RackEquipmentSpecification>,
    /// U pitch and U1 height of a rack type (RT-ARCH-807); racks only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rack_geometry: Option<RackGeometrySpecification>,
    /// The direction every rack of a row faces (RT-ARCH-807); rows only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rack_facing: Option<fabric_model::face_geometry::RackFacing>,
    /// Face and offsets of the ports of a rack-mounted device or panel
    /// (RT-ARCH-807). Terminals without an entry have no derived position.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_geometry: Vec<PortGeometrySpecification>,
    /// The vendor's faceplate names of groups of terminals, each with its own source
    /// (RT-ARCH-813). A terminal outside every group has no faceplate label.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faceplate_numbering: Vec<fabric_model::faceplate_numbering::FaceplateNumbering>,
    /// The board package of this part (RT-ARCH-812): its library footprint. A part with a
    /// package is a board part, whose unconnected terminals must be declared no-connect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<PackageSpecification>,
    /// Fixed aggregate rate accounting, independent of unknown conductor mapping.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_capacity_partitions: Vec<fabric_model::PortCapacityPartition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarding: Option<PortForwarding>,
    /// Complete owned population at this modeled granularity, not unpublished chip internals.
    #[serde(default)]
    pub inventory_complete: bool,
    pub id: String,
    pub revision: String,
    pub kind: ComponentKind,
    /// Required exactly for logical topology scopes, independent of instance spelling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology_scope: Option<fabric_model::topology_scope::TopologyScopeRole>,
    pub source: SourceEvidence,
    /// Authored facts that stand in for parts CompuTwin cannot express.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stand_ins: Vec<StandIn>,
    /// Real parts of this component the model leaves out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omissions: Vec<Omission>,
    #[serde(default)]
    pub switch_tier: Option<SwitchTier>,
    #[serde(default)]
    pub cable: Option<CableSpecification>,
    #[serde(default)]
    pub panel: Option<PanelSpecification>,
    #[serde(default)]
    pub internal_link: Option<InternalLinkSpecification>,
    #[serde(default)]
    pub numa: Option<NumaTopology>,
    #[serde(default)]
    pub containment: Containment,
    #[serde(default, deserialize_with = "deserialize_interfaces")]
    pub interfaces: BTreeMap<String, Interface>,
    #[serde(default)]
    pub terminals: Vec<Terminal>,
    #[serde(default)]
    pub modes: Vec<Mode>,
    #[serde(default)]
    pub lane_groups: Vec<LaneGroup>,
    #[serde(default)]
    pub breakouts: Vec<Breakout>,
    /// Runs of identical terminals whose count may follow a parameter (RT-ARCH-744).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terminal_templates: Vec<TerminalTemplate>,
    /// Set by binding, never authored: the values of the parameters the expanded runs followed
    /// (`NAME=value`, sorted, comma separated). The same authored specification bound under
    /// different counts is several immutable definitions that share one id; this tells them
    /// apart where definitions are stored by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded_under: Option<String>,
    /// Set by binding, never authored: `switch_tier` is not the authored one but the tier the
    /// constraints gave one switch instance (`RT_SWITCH_TIER`, RT-ARCH-970). One authored
    /// specification used at two tiers is two stored definitions that share one id; this tells
    /// them apart where definitions are stored by id.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tier_overridden: bool,
    #[serde(default)]
    pub facts: ComponentFacts,
}

/// The package of a board part (RT-ARCH-812). The footprint is the board library's name, kept
/// verbatim: CompuTwin does not resolve it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageSpecification {
    pub footprint: String,
}

impl PackageSpecification {
    fn validate(&self) -> Result<(), String> {
        let text = &self.footprint;
        if text.is_empty()
            || text.trim() != text
            || text.chars().any(char::is_control)
            || text.len() > 256
        {
            return Err(format!(
                "package.footprint {text:?} must be one nonempty library footprint name of at \
                 most 256 bytes, without control characters or surrounding whitespace"
            ));
        }
        Ok(())
    }
}

/// Authored rack U frame (RT-ARCH-807). Lengths are exact decimal millimeters,
/// held as strings so no binary floating point is involved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RackGeometrySpecification {
    /// Height of one rack unit, such as `"44.45"`.
    pub u_pitch_mm: String,
    /// Height of the bottom of U1 above the rack floor.
    pub u_origin_mm: String,
}

/// One face of a device and the offsets of a run of its terminals on it
/// (RT-ARCH-807). The first terminal sits at (`x_mm`, `y_mm`) and each next
/// terminal is a further (`x_pitch_mm`, `y_pitch_mm`) along, so a grid row is
/// one entry and an irregular port is an entry of one terminal. Offsets are
/// seen from outside the face: x to the right of the face center, y above the
/// bottom of the device's rack-U slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortGeometrySpecification {
    pub face: fabric_model::face_geometry::DeviceFace,
    pub terminals: Vec<String>,
    pub x_mm: String,
    pub y_mm: String,
    /// Defaults to 0; required nonzero in x or y when several terminals are listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_pitch_mm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_pitch_mm: Option<String>,
}

/// Exact signed decimal millimeters as nanometers.
fn decimal_mm_nm(text: &str, field: &str) -> Result<i64, String> {
    fabric_model::length::signed_nanometers(text, fabric_model::LengthUnit::Millimeters)
        .map_err(|error| format!("{field} {text:?}: {error}"))
}

impl ComponentSpecification {
    /// The authored rack U frame in nanometers: pitch, then U1 origin.
    pub fn rack_u_frame_nm(&self) -> Result<Option<(std::num::NonZeroU64, u64)>, String> {
        let Some(geometry) = &self.rack_geometry else {
            return Ok(None);
        };
        let pitch = decimal_mm_nm(&geometry.u_pitch_mm, "rack_geometry.u_pitch_mm")?;
        let origin = decimal_mm_nm(&geometry.u_origin_mm, "rack_geometry.u_origin_mm")?;
        let pitch = u64::try_from(pitch)
            .ok()
            .and_then(std::num::NonZeroU64::new)
            .ok_or("rack_geometry.u_pitch_mm must be positive")?;
        let origin = u64::try_from(origin)
            .map_err(|_| "rack_geometry.u_origin_mm must not be negative".to_owned())?;
        Ok(Some((pitch, origin)))
    }

    /// Every terminal with an authored face offset, in authored order:
    /// terminal id, face and offsets in nanometers.
    pub fn port_faces_nm(
        &self,
    ) -> Result<Vec<(String, fabric_model::face_geometry::PortFace)>, String> {
        let mut faces = Vec::new();
        for (entry_index, entry) in self.port_geometry.iter().enumerate() {
            let field = |name: &str| format!("port_geometry[{entry_index}].{name}");
            let x = decimal_mm_nm(&entry.x_mm, &field("x_mm"))?;
            let y = decimal_mm_nm(&entry.y_mm, &field("y_mm"))?;
            let pitch = |value: &Option<String>, name: &str| match value {
                Some(text) => decimal_mm_nm(text, &field(name)),
                None => Ok(0),
            };
            let (px, py) = (
                pitch(&entry.x_pitch_mm, "x_pitch_mm")?,
                pitch(&entry.y_pitch_mm, "y_pitch_mm")?,
            );
            if entry.terminals.is_empty() {
                return Err(format!("{} lists no terminals", field("terminals")));
            }
            if entry.terminals.len() > 1 && px == 0 && py == 0 {
                return Err(format!(
                    "{} lists {} terminals but both pitches are zero, which would place them at one point",
                    field("terminals"),
                    entry.terminals.len()
                ));
            }
            for (ordinal, terminal) in entry.terminals.iter().enumerate() {
                let ordinal = i64::try_from(ordinal).map_err(|_| "too many terminals")?;
                let offset = |start: i64, pitch: i64| {
                    pitch
                        .checked_mul(ordinal)
                        .and_then(|step| start.checked_add(step))
                        .ok_or_else(|| format!("{} offset overflows", field("terminals")))
                };
                faces.push((
                    terminal.clone(),
                    fabric_model::face_geometry::PortFace {
                        face: entry.face,
                        x_nm: offset(x, px)?,
                        y_nm: offset(y, py)?,
                    },
                ));
            }
        }
        Ok(faces)
    }

    /// The faceplate label of every numbered terminal, by terminal id (RT-ARCH-813). Errors
    /// when the numbering is malformed.
    pub fn faceplate_labels(&self) -> Result<Vec<(String, String)>, String> {
        fabric_model::faceplate_numbering::faceplate_labels(&self.faceplate_numbering)
    }

    /// Reject faceplate numbering that is malformed, names a terminal this specification does
    /// not declare, or sits on a facility or rack (RT-ARCH-813).
    fn validate_faceplate_numbering(&self) -> Result<(), String> {
        let labels = self.faceplate_labels()?;
        if labels.is_empty() {
            return Ok(());
        }
        if self.kind.is_facility() || self.kind == ComponentKind::Rack {
            return Err("faceplate_numbering requires a device or panel".into());
        }
        let known: BTreeSet<&str> = self.terminals.iter().map(|t| t.id.as_str()).collect();
        for (terminal, _) in &labels {
            if !known.contains(terminal.as_str()) {
                return Err(format!(
                    "faceplate_numbering names terminal {terminal}, which this specification does not declare"
                ));
            }
        }
        Ok(())
    }

    /// Reject face geometry that is malformed or on the wrong kind
    /// (RT-ARCH-807).
    fn validate_face_geometry(&self) -> Result<(), String> {
        if self.rack_geometry.is_some() && self.kind != ComponentKind::Rack {
            return Err("rack_geometry requires a rack".into());
        }
        if self.rack_facing.is_some() && self.kind != ComponentKind::Row {
            return Err("rack_facing requires a row".into());
        }
        self.rack_u_frame_nm()?;
        if !self.port_geometry.is_empty()
            && (self.kind.is_facility() || self.kind == ComponentKind::Rack)
        {
            return Err("port_geometry requires a rack-mounted device or panel".into());
        }
        let known: BTreeSet<&str> = self.terminals.iter().map(|t| t.id.as_str()).collect();
        let mut seen = BTreeSet::new();
        for terminal in self.port_geometry.iter().flat_map(|e| &e.terminals) {
            if !known.contains(terminal.as_str()) {
                return Err(format!(
                    "port_geometry names terminal {terminal}, which this specification does not declare"
                ));
            }
            if !seen.insert(terminal.as_str()) {
                return Err(format!(
                    "port_geometry places terminal {terminal} more than once"
                ));
            }
        }
        self.port_faces_nm()?;
        Ok(())
    }
}

/// Explicit passive equipment metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RackEquipmentSpecification {
    pub role: fabric_model::RackEquipmentRole,
}

/// An authored installed optic; opaque catalog keys never imply official part numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledTransceiver {
    pub id: String,
    pub partition: String,
    pub port_index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_number: Option<String>,
}

/// Ordered physical faces and whole-connector passive continuity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSpecification {
    /// Whether modes assert exact qualification or only declared signal continuity.
    #[serde(default, skip_serializing_if = "PanelSignalModel::is_qualified")]
    pub signal_model: PanelSignalModel,
    /// Explicit installed BOM inventory; these entries do not create terminals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<PanelModule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_layout: Option<fabric_model::PanelRowLayout>,
    pub front: Vec<String>,
    pub back: Vec<String>,
    pub wiring: PanelWiring,
    pub strand_continuity: StrandContinuity,
    /// Mated pairs a lane crosses in this part (RT-ARCH-817): 1 for an adapter (cable, adapter,
    /// cable is one pair), 2 for a part with fiber inside (one pair per face). Absent means
    /// unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mated_pairs: Option<u8>,
    /// Loss inside the part, in millidecibels, beyond its mated pairs (RT-ARCH-817). Zero must be
    /// written; absent means unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_loss: Option<Quantity>,
    /// The fiber inside the part (RT-ARCH-817): its type and grade, or `"none"` for an adapter
    /// that holds none. Absent means unknown, never "none".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fiber: Option<PanelFiber>,
    /// How the adapter at each face mates a cable to the part (RT-ARCH-817): a value per side
    /// (`{"front": ..., "back": ...}`) for a part with fiber inside, one value for an adapter of
    /// one mated pair. Absent means unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_adapter: Option<PanelFaceAdapter>,
    /// Inside the part, along the lane map it states, whether a lane's transmit position goes to
    /// the mapped lane's transmit position (`straight`) or to its receive position (`crossed`)
    /// (RT-ARCH-817). A part with fiber inside only; absent means unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fiber_map: Option<FiberMap>,
    /// Time a lane takes to cross the part, in picoseconds, beyond its cables (RT-ARCH-818): the
    /// fiber inside it. Zero must be written; absent means unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_latency: Option<Quantity>,
}

/// Transparent continuity preserves unknown ratings and checks every supplied fact.
/// It does not establish physical reach or measured bandwidth qualification.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelSignalModel {
    #[default]
    Qualified,
    Transparent,
}

impl PanelSignalModel {
    fn is_qualified(&self) -> bool {
        *self == Self::Qualified
    }
}

/// An authored panel module identity and installed quantity, without inferred facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelModule {
    pub part_number: String,
    pub quantity: u32,
}

/// The current native representation preserves strand indices exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrandContinuity {
    Identity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum PanelWiring {
    Named(PanelWiringName),
    Shuffle(PanelShuffle),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelWiringName {
    StraightThrough,
    Reverse,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PanelShuffle {
    Shuffle { mapping: Vec<u32> },
}

impl PanelSpecification {
    /// Exact front index to back index, checked as a complete bijection.
    pub fn mapping(&self) -> Result<Vec<usize>, SpecificationError> {
        for module in &self.modules {
            nonempty("panel module part number", &module.part_number)?;
            if module.quantity == 0 {
                return Err(SpecificationError(
                    "panel module quantity must be positive".into(),
                ));
            }
        }
        let n = self.front.len();
        if n == 0 || self.back.len() != n {
            return Err(SpecificationError("passive panel requires equal nonzero front/back terminal counts; breakout is unsupported".into()));
        }
        let mapping: Vec<usize> = match &self.wiring {
            PanelWiring::Named(PanelWiringName::StraightThrough) => (0..n).collect(),
            PanelWiring::Named(PanelWiringName::Reverse) => (0..n).rev().collect(),
            PanelWiring::Shuffle(PanelShuffle::Shuffle { mapping }) => {
                mapping.iter().map(|i| *i as usize).collect()
            }
        };
        if mapping.len() != n
            || mapping.iter().copied().collect::<BTreeSet<_>>() != (0..n).collect()
        {
            return Err(SpecificationError(
                "passive panel wiring must be a complete in-range bijection".into(),
            ));
        }
        Ok(mapping)
    }
}

/// A specification document that failed to read, with where the JSON reader
/// located the failure (RT-ARCH-771). `error` keeps the full text
/// `from_json` returns; `message` omits serde's trailing "at line L column C"
/// when `line` and `column` carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecificationParseFailure {
    pub error: SpecificationError,
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
    /// The id of the first component that does not decode, when known.
    pub component: Option<String>,
}

/// The id of the first component of `input` that does not decode on its own.
fn first_undecodable_component(input: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(input).ok()?;
    value
        .get("components")?
        .as_array()?
        .iter()
        .find(|component| {
            serde_json::from_value::<ComponentSpecification>((*component).clone()).is_err()
        })?
        .get("id")?
        .as_str()
        .map(str::to_owned)
}

/// The id of the first connector entry of `input` that does not decode on its own.
fn first_undecodable_connector(input: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(input).ok()?;
    value
        .get("connectors")?
        .as_array()?
        .iter()
        .find(|connector| {
            serde_json::from_value::<AuthoredConnector>((*connector).clone()).is_err()
        })?
        .get("id")?
        .as_str()
        .map(str::to_owned)
}

/// External file container; IDs are checked across every loaded file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpecificationFile {
    pub format: String,
    /// Stand-ins shared by the document: each applies to every component
    /// where its selector resolves, and must resolve in at least one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stand_ins: Vec<StandIn>,
    /// Connector catalog entries this design authors (RT-ARCH-740): the design's catalog is the
    /// built-in catalog extended by the entries of every specification file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connectors: Vec<AuthoredConnector>,
    pub components: Vec<ComponentSpecification>,
}

/// Resolved integer facts preserve explicit unknown separately from zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundQuantity {
    pub value: Option<u64>,
    pub unit: Unit,
}

impl BoundQuantity {
    /// The exact length of a known length fact in any length unit
    /// (RT-ARCH-797). `Ok(None)` is an explicitly unknown value.
    pub fn exact_length(&self) -> Result<Option<fabric_model::Length>, String> {
        let unit = self
            .unit
            .length_unit()
            .ok_or_else(|| format!("unit {:?} is not a length unit", self.unit))?;
        self.value
            .map(|value| {
                fabric_model::Length::from_whole(value, unit)
                    .ok_or_else(|| format!("length {value} {} is too large", unit.symbol()))
            })
            .transpose()
    }
}

/// A bound specification retains its immutable source and resolved facts/modes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundSpecification {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub service_resources: BTreeMap<String, BoundQuantity>,
    pub specification: ComponentSpecification,
    pub facts: BTreeMap<String, BoundQuantity>,
    pub modes: BTreeMap<String, BoundMode>,
    pub cable: Option<BoundCable>,
    pub numa: Option<BoundNumaTopology>,
}

/// Resolved stock facts; unknown strand count is not silently supplied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundCable {
    pub medium: CableMedium,
    pub positions: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fiber_strands: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copper_lanes: Option<u64>,
}

/// Resolved supported mode, still distinct from any chosen connection mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundMode {
    pub generation: Option<u8>,
    pub protocol: Protocol,
    pub rate_bps: Option<u64>,
    pub lanes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_min_mv: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_max_mv: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_limit_ma: Option<u64>,
}

/// Registry spanning all project specification inputs.
#[derive(Debug, Clone, Default)]
pub struct SpecificationRegistry {
    pub components: BTreeMap<String, ComponentSpecification>,
    /// Authored connector catalog entries by id, checked individually; whether they extend the
    /// built-in catalog consistently is [`Self::connector_catalog`].
    pub connectors: BTreeMap<String, AuthoredConnector>,
}

impl SpecificationRegistry {
    /// Parse one strict, typed specification document and validate its physical declarations.
    pub fn from_json(input: &str) -> Result<Self, SpecificationError> {
        Self::from_json_located(input).map_err(|failure| failure.error)
    }

    /// [`Self::from_json`], returning where the document failed when the JSON
    /// reader located it: serde's line and column, and the id of the first
    /// component that does not decode (RT-ARCH-771). The format is checked
    /// before the typed parse, so a document in another format is told so
    /// even when it uses vocabulary this format does not have.
    pub fn from_json_located(input: &str) -> Result<Self, SpecificationParseFailure> {
        #[derive(Deserialize)]
        struct FormatOnly {
            format: String,
        }
        let unlocated = |error: SpecificationError| SpecificationParseFailure {
            message: error.0.clone(),
            error,
            line: None,
            column: None,
            component: None,
        };
        let located = |error: serde_json::Error, component: Option<String>| {
            let text = error.to_string();
            let known = error.line() > 0;
            let suffix = format!(" at line {} column {}", error.line(), error.column());
            SpecificationParseFailure {
                message: match text.strip_suffix(&suffix) {
                    Some(message) if known => message.to_owned(),
                    _ => text.clone(),
                },
                error: SpecificationError(text),
                line: known.then_some(error.line()),
                column: known.then_some(error.column()),
                component,
            }
        };
        let format: FormatOnly =
            serde_json::from_str(input).map_err(|error| located(error, None))?;
        if let Err(message) = fabric_model::format_id::admit_format(
            "specification",
            &format.format,
            SPECIFICATION_FORMAT,
        ) {
            return Err(unlocated(SpecificationError(message)));
        }
        let file: SpecificationFile = serde_json::from_str(input).map_err(|error| {
            let mut failure = located(error, first_undecodable_component(input));
            // A connector entry that does not decode is named like a component (RT-ARCH-740).
            if let (None, Some(id)) = (&failure.component, first_undecodable_connector(input)) {
                failure.message = format!("connector `{id}`: {}", failure.message);
                failure.error = SpecificationError(format!("connector `{id}`: {}", failure.error));
            }
            failure
        })?;
        Self::from_file(file).map_err(unlocated)
    }

    fn from_file(file: SpecificationFile) -> Result<Self, SpecificationError> {
        let mut components = BTreeMap::new();
        let mut file_components = file.components;
        for stand_in in &file.stand_ins {
            let mut applied = false;
            for specification in &mut file_components {
                let authored = serde_json::to_value(&*specification)
                    .map_err(|e| SpecificationError(e.to_string()))?;
                if stand_in.fact.is_empty()
                    || expand_stand_in_selector(&authored, &stand_in.fact).is_ok()
                {
                    specification.stand_ins.push(stand_in.clone());
                    applied = true;
                }
            }
            if !applied {
                return Err(SpecificationError(format!(
                    "document stand-in fact {:?} names no authored fact in any component",
                    stand_in.fact
                )));
            }
        }
        let mut connectors = BTreeMap::new();
        for connector in file.connectors {
            connector
                .check()
                .map_err(|error| SpecificationError(error.to_string()))?;
            let id = connector.id.clone();
            if connectors.insert(id.clone(), connector).is_some() {
                return Err(SpecificationError(format!(
                    "connector `{id}`: is defined more than once"
                )));
            }
        }
        for specification in file_components {
            specification.validate()?;
            let id = specification.id.clone();
            if components.insert(id.clone(), specification).is_some() {
                return Err(SpecificationError(format!(
                    "duplicate specification ID {id}"
                )));
            }
        }
        Ok(Self {
            components,
            connectors,
        })
    }

    /// Merge another input atomically without replacing any existing ID.
    pub fn merge(&mut self, other: Self) -> Result<(), SpecificationError> {
        if let Some(id) = other
            .components
            .keys()
            .find(|id| self.components.contains_key(*id))
        {
            return Err(SpecificationError(format!(
                "duplicate specification ID {id}"
            )));
        }
        if let Some(id) = other
            .connectors
            .keys()
            .find(|id| self.connectors.contains_key(*id))
        {
            return Err(SpecificationError(format!(
                "connector `{id}`: is defined in more than one specification file"
            )));
        }
        self.components.extend(other.components);
        self.connectors.extend(other.connectors);
        Ok(())
    }

    /// The authored connector entries in id order, as the design's model records them.
    pub fn authored_connectors(&self) -> Vec<AuthoredConnector> {
        self.connectors.values().cloned().collect()
    }

    /// The design's checked connector catalog: the built-in catalog extended by the authored
    /// entries (RT-ARCH-740). Besides the catalog's own admission, every lane group whose
    /// connector is an authored entry with active pairs carries exactly that many lanes.
    /// The error names the entry (and the specification for a lane group) at fault.
    pub fn connector_catalog(
        &self,
    ) -> Result<fabric_model::connector_geometry::CheckedConnectorCatalog, SpecificationError> {
        let catalog = design_connector_catalog(&self.authored_connectors())
            .map_err(|error| SpecificationError(error.to_string()))?;
        for specification in self.components.values() {
            specification.validate_lane_faces_in(catalog.profiles())?;
            specification.validate_optical_modes_in(catalog.authored())?;
        }
        Ok(catalog)
    }

    /// Bind an elaborated module interface and its explicit parameters to physical facts.
    pub fn bind(
        &self,
        id: &str,
        ports: &BTreeMap<String, HdlPort>,
        parameters: &BTreeMap<String, ParameterValue>,
    ) -> Result<BoundSpecification, SpecificationError> {
        let authored = self
            .components
            .get(id)
            .ok_or_else(|| SpecificationError(format!("unknown specification {id}")))?;
        let expanded;
        let specification = if authored.terminal_templates.is_empty() {
            authored
        } else {
            expanded = authored
                .expand_terminal_templates(Some(parameters))
                .map_err(|e| authored.error(e))?;
            &expanded
        };
        specification.validate()?;
        if !specification.kind.is_facility()
            && !matches!(
                specification.kind,
                ComponentKind::TopologyScope | ComponentKind::Rack
            )
        {
            if let Some(name) = ports
                .keys()
                .find(|name| !specification.interfaces.contains_key(*name))
            {
                return Err(specification
                    .error(format!("HDL port `{name}` has no specification interface")));
            }
        }
        for (name, interface) in &specification.interfaces {
            let port = ports.get(name).ok_or_else(|| {
                specification.error(format!("specification interface `{name}` has no HDL port"))
            })?;
            let mut differs = Vec::new();
            if port.direction != interface.direction {
                differs.push(format!(
                    "direction differs, specification direction {}, HDL port direction {}",
                    format!("{:?}", interface.direction).to_lowercase(),
                    format!("{:?}", port.direction).to_lowercase()
                ));
            }
            if port.width != interface.binding.width() {
                differs.push(format!(
                    "width differs, specification width {}, HDL port width {}",
                    interface.binding.width(),
                    port.width
                ));
            }
            if !differs.is_empty() {
                return Err(
                    specification.error(format!("interface `{name}`: {}", differs.join("; ")))
                );
            }
        }
        let mut facts = BTreeMap::new();
        for (name, quantity, _) in specification.facts.entries() {
            if let Some(quantity) = quantity {
                let value = quantity
                    .value
                    .resolve(parameters)
                    .map_err(|e| specification.error(format!("fact {name}: {e}")))?;
                if name == "logical_plane_ordinal" && value.is_some_and(|v| v > u32::MAX as u64) {
                    return Err(specification.error("fact logical_plane_ordinal exceeds u32 range"));
                }
                facts.insert(
                    name.to_owned(),
                    BoundQuantity {
                        value,
                        unit: quantity.unit,
                    },
                );
            }
        }
        let mut modes = BTreeMap::new();
        for mode in &specification.modes {
            let rate_bps = resolve_positive(mode.rate_bps.as_ref(), parameters)
                .map_err(|e| specification.error(format!("mode {} rate_bps: {e}", mode.id)))?;
            let lanes = resolve_positive(mode.lanes.as_ref(), parameters)
                .map_err(|e| specification.error(format!("mode {} lanes: {e}", mode.id)))?;
            modes.insert(
                mode.id.clone(),
                BoundMode {
                    generation: mode.generation,
                    protocol: mode.protocol,
                    rate_bps,
                    lanes,
                    voltage_min_mv: mode.voltage_min_mv,
                    voltage_max_mv: mode.voltage_max_mv,
                    current_limit_ma: mode.current_limit_ma,
                },
            );
        }
        let cable = specification
            .cable
            .as_ref()
            .map(|cable| {
                let positions = resolve_positive(Some(&cable.positions), parameters)
                    .map_err(|e| specification.error(format!("cable positions: {e}")))?;
                Ok::<_, SpecificationError>(BoundCable {
                    medium: cable.medium,
                    positions,
                    fiber_strands: resolve_positive(cable.fiber_strands.as_ref(), parameters)
                        .map_err(|e| specification.error(e))?,
                    copper_lanes: resolve_positive(cable.copper_lanes.as_ref(), parameters)
                        .map_err(|e| specification.error(e))?,
                })
            })
            .transpose()?;
        let mut service_resources = BTreeMap::new();
        for resource in &specification.service_resources {
            let value = resource.capacity.value.resolve(parameters)?;
            if value == Some(0) {
                return Err(specification.error("service capacity must be positive or unknown"));
            }
            service_resources.insert(
                resource.id.clone(),
                BoundQuantity {
                    value,
                    unit: Unit::BytesPerSecond,
                },
            );
        }
        let bound = BoundSpecification {
            service_resources,
            numa: specification
                .numa
                .as_ref()
                .map(|n| n.bind(parameters))
                .transpose()?,
            specification: specification.clone(),
            facts,
            modes,
            cable,
        };
        bound.validate_port_capacity_partitions()?;
        Ok(bound)
    }
}

impl BoundSpecification {
    /// Check fixed allocations against exact configured terminal mode rates.
    /// Reused by persisted admission; serialized bound rates are not authority.
    pub fn validate_port_capacity_partitions(&self) -> Result<(), SpecificationError> {
        self.specification.validate_partition_terminals()?;
        for partition in &self.specification.port_capacity_partitions {
            for slice in &partition.slices {
                let terminal = self
                    .specification
                    .terminals
                    .iter()
                    .find(|t| t.id == slice.terminal)
                    .expect("validated terminal");
                for id in &terminal.modes {
                    let mode = self.modes.get(id).ok_or_else(|| {
                        self.specification
                            .error("port capacity slice has missing bound mode")
                    })?;
                    if mode
                        .rate_bps
                        .is_none_or(|rate| rate == 0 || rate > slice.capacity_bps)
                    {
                        return Err(self.specification.error(format!(
                            "port capacity slice {} has unknown or excessive bound rate",
                            slice.terminal
                        )));
                    }
                    let declared = self
                        .specification
                        .modes
                        .iter()
                        .find(|m| &m.id == id)
                        .expect("validated mode");
                    if let Some(Scalar::Literal { literal }) = declared.rate_bps {
                        if mode.rate_bps != Some(literal) {
                            return Err(self
                                .specification
                                .error("port capacity bound rate differs from declared literal"));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// What one run generates: its terminals, its lane groups, and its faces (terminal ids per face,
/// empty for a run of plain terminals).
struct RunOutput {
    terminals: Vec<Terminal>,
    lane_groups: Vec<LaneGroup>,
    faces: Vec<Vec<String>>,
}

impl TerminalTemplate {
    /// The terminals one port generates.
    fn terminals_per_port(&self) -> u64 {
        self.faces
            .as_ref()
            .map_or(1, |faces| faces.per_port.saturating_mul(faces.lanes))
    }

    fn check_shape(&self) -> Result<(), String> {
        if let Some(faces) = &self.faces {
            if faces.per_port == 0 || faces.lanes == 0 {
                return Err(format!(
                    "terminal template {} faces per_port and lanes must be positive",
                    self.id
                ));
            }
        }
        match (&self.cage, &self.faces) {
            (Some(_), None) => Err(format!(
                "terminal template {} states a cage but no faces",
                self.id
            )),
            (Some(cage), _) => nonempty("terminal template cage id", &cage.id)
                .map_err(|e| format!("terminal template {}: {}", self.id, e.0)),
            _ => Ok(()),
        }
    }

    /// The terminals, lane groups and faces of the run's `ports` ports, the first terminal
    /// having `logical_index` `first`.
    fn expand_run(&self, ports: u64, first: u64) -> Result<RunOutput, String> {
        let terminal = |id: String, ordinal: u64, lane_group: Option<String>| Terminal {
            id,
            modes: self.modes.clone(),
            logical_index: Some((first + ordinal) as u32),
            topology_direction: self.topology_direction,
            export: None,
            connector: self.connector.clone(),
            lane_group,
        };
        let mut run = RunOutput {
            terminals: Vec::new(),
            lane_groups: Vec::new(),
            faces: Vec::new(),
        };
        let Some(faces) = &self.faces else {
            run.terminals = (0..ports)
                .map(|ordinal| terminal(format!("{}{ordinal}", self.id), ordinal, None))
                .collect();
            return Ok(run);
        };
        for face in 0..ports * faces.per_port {
            let group = format!("{}{face}", self.id);
            let ids: Vec<String> = (0..faces.lanes).map(|y| format!("{group}_{y}")).collect();
            for id in &ids {
                let ordinal = run.terminals.len() as u64;
                run.terminals
                    .push(terminal(id.clone(), ordinal, Some(group.clone())));
            }
            run.lane_groups.push(LaneGroup {
                id: group,
                terminals: ids.clone(),
            });
            run.faces.push(ids);
        }
        Ok(run)
    }
}

/// The cages and optics of the runs that state a `cage`, each with the run that owns it. A cage
/// is one port of its run, or with `faces_per_cage` that many consecutive faces of all the cage
/// runs together. `shape_only` (no parameters) drops a last cage the faces do not fill.
fn expand_cages<'a>(
    runs: &[(&'a TerminalTemplate, Vec<Vec<String>>)],
    shape_only: bool,
) -> Result<
    Vec<(
        &'a str,
        fabric_model::PortCapacityPartition,
        Option<InstalledTransceiver>,
    )>,
    String,
> {
    let block = |run: &'a TerminalTemplate| run.cage.as_ref().expect("a cage run");
    let Some((first, _)) = runs.first() else {
        return Ok(Vec::new());
    };
    for (run, _) in runs {
        if block(run).id != block(first).id {
            return Err(format!(
                "terminal template {} names its cages {} but terminal template {} names them {}",
                run.id,
                block(run).id,
                first.id,
                block(first).id
            ));
        }
    }
    // Each cage: the index of the run of its first face, and its terminals in order.
    let mut cages: Vec<(usize, Vec<&String>)> = Vec::new();
    if runs
        .iter()
        .any(|(run, _)| block(run).faces_per_cage.is_some())
    {
        if let Some((run, _)) = runs.iter().find(|(run, _)| block(run) != block(first)) {
            return Err(format!(
                "terminal template {} and terminal template {} share cages, so they must state \
                 the same cage block",
                first.id, run.id
            ));
        }
        let Some(per_cage) = block(first).faces_per_cage.filter(|n| *n > 0) else {
            return Err(format!(
                "terminal template {} cage faces_per_cage must be positive and stated by every \
                 cage run",
                first.id
            ));
        };
        let faces: Vec<(usize, &Vec<String>)> = runs
            .iter()
            .enumerate()
            .flat_map(|(index, (_, faces))| faces.iter().map(move |face| (index, face)))
            .collect();
        for chunk in faces.chunks(per_cage as usize) {
            if chunk.len() as u64 != per_cage {
                if shape_only {
                    break;
                }
                return Err(format!(
                    "terminal templates {} generate {} faces, which do not fill cages of \
                     {per_cage} faces",
                    runs.iter()
                        .map(|(run, _)| run.id.as_str())
                        .collect::<Vec<_>>()
                        .join(" and "),
                    faces.len()
                ));
            }
            cages.push((
                chunk[0].0,
                chunk.iter().flat_map(|(_, face)| face.iter()).collect(),
            ));
        }
    } else {
        for (index, (run, faces)) in runs.iter().enumerate() {
            let per_port = run.faces.as_ref().expect("a cage run has faces").per_port;
            for chunk in faces.chunks(per_port as usize) {
                cages.push((index, chunk.iter().flat_map(|face| face.iter()).collect()));
            }
        }
    }
    let mut out = Vec::with_capacity(cages.len());
    for (ordinal, (index, terminals)) in cages.into_iter().enumerate() {
        let run = runs[index].0;
        let cage = block(run);
        let total = terminals.len() as u64 * cage.slice_capacity_bps;
        if total != cage.capacity_bps {
            return Err(format!(
                "terminal template {}: a cage of {} lanes at {} bit/s is {total} bit/s, which {} \
                 the cage capacity {}",
                run.id,
                terminals.len(),
                cage.slice_capacity_bps,
                if total > cage.capacity_bps {
                    "exceeds"
                } else {
                    "does not fill"
                },
                cage.capacity_bps
            ));
        }
        let partition = format!("{}{ordinal}", cage.id);
        let optic = cage.transceiver.as_ref().map(|optic| InstalledTransceiver {
            id: format!("{}{ordinal}", optic.id),
            partition: partition.clone(),
            port_index: ordinal as u32,
            port_label: Some((ordinal + 1).to_string()),
            catalog_ref: optic.catalog_ref.clone(),
            part_number: optic.part_number.clone(),
        });
        out.push((
            run.id.as_str(),
            fabric_model::PortCapacityPartition {
                id: partition,
                form_factor: cage.form_factor.clone(),
                capacity_bps: cage.capacity_bps,
                slices: terminals
                    .into_iter()
                    .map(|terminal| fabric_model::PortCapacitySlice {
                        terminal: terminal.clone(),
                        capacity_bps: cage.slice_capacity_bps,
                    })
                    .collect(),
                lane_mapping_unknown: cage.lane_mapping_unknown.clone(),
                faces: Vec::new(),
            },
            optic,
        ));
    }
    Ok(out)
}

/// The ids a specification's template expansion generates, with where each came from, so a
/// collision names both parties.
struct GeneratedIds {
    terminals: BTreeMap<String, String>,
    lane_groups: BTreeMap<String, String>,
    partitions: BTreeMap<String, String>,
    transceivers: BTreeMap<String, String>,
}

impl GeneratedIds {
    fn new(specification: &ComponentSpecification) -> Self {
        let authored = |ids: Vec<&String>| {
            ids.into_iter()
                .map(|id| (id.clone(), "authored".to_owned()))
                .collect()
        };
        Self {
            terminals: authored(specification.terminals.iter().map(|t| &t.id).collect()),
            lane_groups: authored(specification.lane_groups.iter().map(|g| &g.id).collect()),
            partitions: authored(
                specification
                    .port_capacity_partitions
                    .iter()
                    .map(|p| &p.id)
                    .collect(),
            ),
            transceivers: authored(specification.transceivers.iter().map(|t| &t.id).collect()),
        }
    }

    fn claim(
        map: &mut BTreeMap<String, String>,
        kind: &str,
        id: &str,
        run: &str,
    ) -> Result<(), String> {
        match map.insert(id.to_owned(), format!("terminal template {run}")) {
            None => Ok(()),
            Some(other) => Err(format!(
                "terminal template {run} generates {kind} {id}, which {} already has",
                if other == "authored" {
                    "the specification".to_owned()
                } else {
                    other
                }
            )),
        }
    }

    /// A plain run's terminal that repeats an authored terminal is left to the duplicate check of
    /// validation, which names it.
    fn terminal(&mut self, id: &str, run: &str, lane_face: bool) -> Result<(), String> {
        if !lane_face && self.terminals.get(id).is_some_and(|o| o == "authored") {
            return Ok(());
        }
        Self::claim(&mut self.terminals, "terminal", id, run)
    }
    fn lane_group(&mut self, id: &str, run: &str) -> Result<(), String> {
        Self::claim(&mut self.lane_groups, "lane group", id, run)
    }
    fn partition(&mut self, id: &str, run: &str) -> Result<(), String> {
        Self::claim(&mut self.partitions, "partition", id, run)
    }
    fn transceiver(&mut self, id: &str, run: &str) -> Result<(), String> {
        Self::claim(&mut self.transceivers, "transceiver", id, run)
    }
}

impl TemplateCount {
    /// The count of the run. With no `parameters` (shape check) a run that follows a parameter
    /// counts as one port.
    fn resolve(
        &self,
        parameters: Option<&BTreeMap<String, ParameterValue>>,
    ) -> Result<u64, String> {
        match self {
            Self::Literal(n) => Ok(*n),
            Self::Parameter(name) => match parameters {
                None => Ok(1),
                Some(parameters) => Scalar::Parameter {
                    parameter: name.clone(),
                }
                .resolve(parameters)
                .map(|n| n.unwrap_or(0))
                .map_err(|e| e.0),
            },
        }
    }
}

impl TerminalBinding {
    /// Count of attachment bits expected on the elaborated HDL interface.
    pub fn width(&self) -> usize {
        match self {
            Self::Fixed { terminals } => terminals.len(),
            Self::Pool { width, .. } => *width,
            Self::Template { .. } => 0,
        }
    }
    /// Authored physical terminal IDs (exact map or eligible pool).
    pub fn terminals(&self) -> &[String] {
        match self {
            Self::Fixed { terminals } => terminals,
            Self::Pool { allowed, .. } => allowed,
            Self::Template { .. } => &[],
        }
    }
}

impl Scalar {
    /// Resolve explicit references only; no arithmetic or string coercion is permitted.
    pub fn resolve(
        &self,
        parameters: &BTreeMap<String, ParameterValue>,
    ) -> Result<Option<u64>, SpecificationError> {
        self.validate()?;
        match self {
            Self::Literal { literal } => Ok(Some(*literal)),
            Self::Unknown { .. } => Ok(None),
            Self::Parameter { parameter } => match parameters.get(parameter) {
                Some(ParameterValue::Integer(value)) if *value >= 0 => Ok(Some(*value as u64)),
                Some(_) => Err(SpecificationError(format!(
                    "parameter {parameter} must be a nonnegative integer"
                ))),
                None => Err(SpecificationError(format!(
                    "missing declared HDL parameter {parameter}"
                ))),
            },
        }
    }
    fn validate(&self) -> Result<(), SpecificationError> {
        match self {
            Self::Parameter { parameter } => nonempty("parameter name", parameter),
            Self::Unknown { unknown } => nonempty("unknown reason", unknown),
            Self::Literal { .. } => Ok(()),
        }
    }
}

impl ComponentFacts {
    fn entries(&self) -> [(&'static str, Option<&Quantity>, Unit); 13] {
        [
            ("capacity", self.capacity.as_ref(), Unit::Bytes),
            ("length", self.length.as_ref(), Unit::Millimeters),
            ("width", self.width.as_ref(), Unit::Millimeters),
            ("height", self.height.as_ref(), Unit::Millimeters),
            ("depth", self.depth.as_ref(), Unit::Millimeters),
            ("power", self.power.as_ref(), Unit::Milliwatts),
            ("rack_units", self.rack_units.as_ref(), Unit::RackUnits),
            (
                "module_positions",
                self.module_positions.as_ref(),
                Unit::Count,
            ),
            (
                "current_rating",
                self.current_rating.as_ref(),
                Unit::Milliamps,
            ),
            ("gpu_count", self.gpu_count.as_ref(), Unit::Count),
            ("core_count", self.core_count.as_ref(), Unit::Count),
            ("cuda_ordinal", self.cuda_ordinal.as_ref(), Unit::Ordinal),
            (
                "logical_plane_ordinal",
                self.logical_plane_ordinal.as_ref(),
                Unit::Ordinal,
            ),
        ]
    }
}

impl ComponentSpecification {
    /// Validate installed identity independently of HDL spelling or catalog-key conventions.
    pub fn validate_transceivers(&self) -> Result<(), SpecificationError> {
        if self.transceivers.is_empty() {
            return Ok(());
        }
        if !self.kind.is_device() {
            return Err(self.error("installed transceivers require computer or switch inventory"));
        }
        let mut ids = BTreeSet::new();
        let mut indices = BTreeSet::new();
        let mut partitions = BTreeSet::new();
        for optic in &self.transceivers {
            unique(&mut ids, "installed transceiver", &optic.id)?;
            if !indices.insert(optic.port_index) || !partitions.insert(&optic.partition) {
                return Err(self.error("installed transceivers repeat a cage index or partition"));
            }
            for (field, value) in [
                ("transceiver catalog reference", optic.catalog_ref.as_ref()),
                ("transceiver part number", optic.part_number.as_ref()),
                ("transceiver port label", optic.port_label.as_ref()),
            ] {
                if let Some(value) = value {
                    nonempty(field, value)?;
                }
            }
            let partition = self
                .port_capacity_partitions
                .iter()
                .find(|p| p.id == optic.partition)
                .ok_or_else(|| {
                    self.error(format!(
                        "installed transceiver {} names missing partition {}",
                        optic.id, optic.partition
                    ))
                })?;
            // Installed capacity persists as exact bit/s (RT-ARCH-766), so
            // sub-gigabit and fractional-gigabit modules are valid. Positive
            // capacity is already enforced by `validate_port_capacity_partitions`.
            for slice in &partition.slices {
                let terminal = self
                    .terminals
                    .iter()
                    .find(|t| t.id == slice.terminal)
                    .ok_or_else(|| {
                        self.error("installed transceiver partition names missing terminal")
                    })?;
                if terminal
                    .connector
                    .as_ref()
                    .is_none_or(|c| c.trim().is_empty())
                {
                    return Err(self.error(
                        "installed transceiver requires explicit connector geometry for every face",
                    ));
                }
            }
        }
        Ok(())
    }

    /// Prefix `message` with `specification <id>: ` exactly once: validate()
    /// wraps errors that validate_inner already built with this prefix.
    fn error(&self, message: impl std::fmt::Display) -> SpecificationError {
        let prefix = format!("specification {}: ", self.id);
        let message = message.to_string();
        if message.starts_with(&prefix) {
            SpecificationError(message)
        } else {
            SpecificationError(format!("{prefix}{message}"))
        }
    }
    /// This specification with every terminal template expanded into ordinary terminals and
    /// interface bindings. `parameters` resolves each run's port count; `None` checks
    /// the shape only and counts a parameter-driven run as one port.
    pub fn expand_terminal_templates(
        &self,
        parameters: Option<&BTreeMap<String, ParameterValue>>,
    ) -> Result<ComponentSpecification, String> {
        let mut expanded = self.clone();
        expanded.terminal_templates.clear();
        if let Some(parameters) = parameters {
            let mut names = BTreeSet::new();
            for template in &self.terminal_templates {
                match &template.ports {
                    TemplateCount::Literal(_) => {}
                    TemplateCount::Parameter(name) => {
                        names.insert(name.as_str());
                    }
                }
            }
            expanded.expanded_under = Some(
                names
                    .into_iter()
                    .filter_map(|name| match parameters.get(name) {
                        Some(ParameterValue::Integer(value)) => Some(format!("{name}={value}")),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
        for (name, interface) in &self.interfaces {
            if let TerminalBinding::Template { template } = &interface.binding {
                if !self.terminal_templates.iter().any(|t| t.id == *template) {
                    return Err(format!(
                        "interface {name} binds unknown terminal template {template}"
                    ));
                }
            }
        }
        let mut prefixes = BTreeSet::new();
        let mut generated = 0u64;
        let mut claim = GeneratedIds::new(self);
        let mut cage_runs: Vec<(&TerminalTemplate, Vec<Vec<String>>)> = Vec::new();
        for template in &self.terminal_templates {
            nonempty("terminal template id", &template.id).map_err(|e| e.0)?;
            if !prefixes.insert(template.id.as_str()) {
                return Err(format!("duplicate terminal template {}", template.id));
            }
            let ports = template
                .ports
                .resolve(parameters)
                .map_err(|e| format!("terminal template {} ports: {e}", template.id))?;
            template.check_shape()?;
            let terminals = ports.saturating_mul(template.terminals_per_port());
            if ports == 0 || terminals > MAX_TEMPLATE_TERMINALS {
                return Err(format!(
                    "terminal template {} generates {terminals} terminals; it must be between 1 \
                     and {MAX_TEMPLATE_TERMINALS}",
                    template.id
                ));
            }
            let bound: Vec<&String> = self
                .interfaces
                .iter()
                .filter(|(_, interface)| {
                    matches!(&interface.binding,
                        TerminalBinding::Template { template: t } if *t == template.id)
                })
                .map(|(name, _)| name)
                .collect();
            let [interface] = bound[..] else {
                return Err(format!(
                    "terminal template {} must be the binding of exactly one interface",
                    template.id
                ));
            };
            let run = template.expand_run(ports, generated)?;
            generated += run.terminals.len() as u64;
            for terminal in &run.terminals {
                claim.terminal(&terminal.id, &template.id, template.faces.is_some())?;
            }
            for group in &run.lane_groups {
                claim.lane_group(&group.id, &template.id)?;
            }
            let bound_terminals = run.terminals.iter().map(|t| t.id.clone()).collect();
            expanded.terminals.extend(run.terminals);
            expanded.lane_groups.extend(run.lane_groups);
            if template.cage.is_some() {
                cage_runs.push((template, run.faces));
            }
            expanded
                .interfaces
                .get_mut(interface)
                .expect("the interface was found above")
                .binding = TerminalBinding::Fixed {
                terminals: bound_terminals,
            };
        }
        for (run, partition, optic) in expand_cages(&cage_runs, parameters.is_none())? {
            claim.partition(&partition.id, run)?;
            expanded.port_capacity_partitions.push(partition);
            if let Some(optic) = optic {
                claim.transceiver(&optic.id, run)?;
                expanded.transceivers.push(optic);
            }
        }
        Ok(expanded)
    }

    /// The fields of this specification that declare a terminal, an interface or a terminal
    /// template: the non-empty ones, in the order a rack's refusal names them.
    fn terminal_fields(&self) -> Vec<&'static str> {
        let mut fields = Vec::new();
        if !self.terminals.is_empty() {
            fields.push("terminals");
        }
        if !self.interfaces.is_empty() {
            fields.push("interfaces");
        }
        if !self.terminal_templates.is_empty() {
            fields.push("terminal_templates");
        }
        fields
    }

    /// Check immutable specification invariants before any instance is elaborated.
    pub fn validate(&self) -> Result<(), SpecificationError> {
        let declared = self.terminal_fields();
        if self.kind == ComponentKind::Rack && !declared.is_empty() {
            return Err(self.error(rack_declares_no_terminals(&declared)));
        }
        if !self.terminal_templates.is_empty() {
            // The count of a parameter-driven run is unknown here; one port of each run checks
            // the shape (ids, modes, connector, interface). `bind` checks the real count.
            return self
                .expand_terminal_templates(None)
                .map_err(|e| self.error(e))?
                .validate();
        }
        if let Some(context) = &self.physical_context {
            if self.kind != ComponentKind::Datacenter {
                return Err(self.error("physical_context requires an explicit datacenter owner"));
            }
            context.validate().map_err(|error| self.error(error))?;
        }
        self.validate_services()?;
        self.validate_stand_ins()?;
        self.validate_omissions()?;

        self.validate_face_geometry().map_err(|e| self.error(e))?;
        self.validate_faceplate_numbering()
            .map_err(|e| self.error(e))?;
        if let Some(package) = &self.package {
            package.validate().map_err(|e| self.error(e))?;
        }
        self.validate_inner().map_err(|e| self.error(e))
    }

    /// Every stand-in names authored facts, the real part and why. All
    /// problems are reported together.
    fn validate_omissions(&self) -> Result<(), SpecificationError> {
        let mut problems = Vec::new();
        let mut parts = std::collections::BTreeSet::new();
        for (index, omission) in self.omissions.iter().enumerate() {
            if omission.part.trim().is_empty() {
                problems.push(format!("omission {index} names no part"));
            } else if !parts.insert(omission.part.as_str()) {
                problems.push(format!("omission part {:?} is listed twice", omission.part));
            }
            if omission.quantity == 0 {
                problems.push(format!("omission {:?} has quantity 0", omission.part));
            }
            if omission.reason.trim().is_empty() {
                problems.push(format!("omission {:?} gives no reason", omission.part));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(SpecificationError(format!(
                "specification {} omissions: {}",
                self.id,
                problems.join("; ")
            )))
        }
    }

    /// A loss fact (RT-ARCH-817): a literal or an explicit unknown (never a parameter), in the
    /// unit the fact is stated in (a length unit for `reach`), with a source that cites or marks
    /// it configured intent.
    fn validate_loss_quantity(
        &self,
        what: &str,
        quantity: &Quantity,
        unit: Unit,
    ) -> Result<(), SpecificationError> {
        let right_unit = if unit == Unit::Millimeters {
            quantity.unit.length_unit().is_some()
        } else {
            quantity.unit == unit
        };
        if !right_unit {
            return Err(self.error(format!(
                "{what} must be stated in {} (found {:?})",
                match unit {
                    Unit::Millimeters => "a length unit",
                    Unit::MillidecibelsPerKilometer => "millidecibels_per_kilometer",
                    Unit::Picoseconds => "picoseconds",
                    Unit::PicosecondsPerMeter => "picoseconds_per_meter",
                    _ => "millidecibels",
                },
                quantity.unit
            )));
        }
        match &quantity.value {
            Scalar::Parameter { .. } => Err(self.error(format!(
                "{what} is a sourced integer; a parameter cannot supply it"
            ))),
            Scalar::Unknown { unknown } => nonempty("unknown reason", unknown),
            Scalar::Literal { .. } => self.require_loss_source(what),
        }
    }

    /// A stated fiber: the grade belongs to the type, and a multimode fiber states its grade.
    fn validate_fiber(
        &self,
        what: &str,
        fiber: &FiberSpecification,
    ) -> Result<(), SpecificationError> {
        match fiber.grade {
            Some(grade) if grade.fiber_type() != fiber.fiber_type => {
                return Err(self.error(format!(
                    "{what}: grade {} is not a {} grade",
                    grade.as_str(),
                    fiber.fiber_type.as_str()
                )));
            }
            None if fiber.fiber_type == FiberType::Multimode => {
                return Err(self.error(format!(
                    "{what}: a multimode fiber states its grade (om1 to om5)"
                )));
            }
            _ => {}
        }
        self.require_loss_source(what)
    }

    /// The component's `source` covers a loss value: it cites a URL and a retrieval date, or
    /// says the value is configured intent.
    fn require_loss_source(&self, what: &str) -> Result<(), SpecificationError> {
        fabric_model::optical::check_loss_source(
            &self.source.title,
            &self.source.reference,
            &self.source.revision,
        )
        .map_err(|message| self.error(format!("{what}: {message}")))
    }

    /// Loss facts on a mode need an optical mode (RT-ARCH-817): the `optical` protocol, or a
    /// terminal that carries the mode on an optical connector. `authored` is the design's
    /// connector catalog entries; every built-in connector is optical.
    pub fn validate_optical_modes_in(
        &self,
        authored: &[fabric_model::authored_connectors::AuthoredConnector],
    ) -> Result<(), SpecificationError> {
        for mode in &self.modes {
            if mode.max_channel_insertion_loss.is_none()
                && mode.reach.is_none()
                && mode.fiber_type.is_none()
                && mode.optic_latency.is_none()
            {
                continue;
            }
            let optical_connector = |modes: &[String], connector: &Option<String>| {
                modes.contains(&mode.id)
                    && connector.as_ref().is_some_and(|connector| {
                        !fabric_model::authored_connectors::is_electrical_connector(
                            authored, connector,
                        )
                    })
            };
            let optical = mode.protocol == Protocol::Optical
                || self
                    .terminals
                    .iter()
                    .any(|t| optical_connector(&t.modes, &t.connector))
                || self
                    .terminal_templates
                    .iter()
                    .any(|t| optical_connector(&t.modes, &t.connector));
            if !optical {
                return Err(self.error(format!(
                    "mode {} states an optical loss budget, reach or optic latency but is neither of the optical protocol nor carried by a terminal with an optical connector",
                    mode.id
                )));
            }
        }
        Ok(())
    }

    fn validate_stand_ins(&self) -> Result<(), SpecificationError> {
        self.resolved_stand_ins().map(|_| ())
    }

    /// Expand each stand-in selector into the concrete authored facts it
    /// marks. A selector is a JSON pointer whose segments may also be `*`
    /// (every element of an array), `name[id=X,Y]` (the elements of array
    /// `name` whose `id` is listed) or `name[id^=P]` (those whose `id` starts
    /// with `P`); each selector must match at least one fact.
    pub fn resolved_stand_ins(&self) -> Result<Vec<ResolvedStandIn>, SpecificationError> {
        if self.stand_ins.is_empty() {
            return Ok(Vec::new());
        }
        let authored = serde_json::to_value(self).map_err(|e| self.error(e.to_string()))?;
        let mut problems = Vec::new();
        let mut seen = BTreeSet::new();
        let mut resolved = Vec::new();
        for stand_in in &self.stand_ins {
            if stand_in.actual.trim().is_empty() || stand_in.reason.trim().is_empty() {
                problems.push(format!(
                    "stand-in {:?} requires a non-empty actual part and reason",
                    stand_in.fact
                ));
            }
            if stand_in.fact == "/stand_ins" || stand_in.fact.starts_with("/stand_ins/") {
                problems.push(format!(
                    "stand-in {:?} cannot mark the stand-in list",
                    stand_in.fact
                ));
                continue;
            }
            match expand_stand_in_selector(&authored, &stand_in.fact) {
                Err(problem) => {
                    problems.push(format!("stand-in fact {:?} {problem}", stand_in.fact))
                }
                Ok(facts) => {
                    for (pointer, display) in facts {
                        if !seen.insert(pointer.clone()) {
                            problems.push(format!("duplicate stand-in fact {display}"));
                            continue;
                        }
                        let value = if pointer.is_empty() {
                            serde_json::Value::Null
                        } else {
                            authored.pointer(&pointer).cloned().unwrap_or_default()
                        };
                        resolved.push(ResolvedStandIn {
                            selector: stand_in.fact.clone(),
                            pointer,
                            display,
                            authored: value,
                            actual: stand_in.actual.clone(),
                            reason: stand_in.reason.clone(),
                        });
                    }
                }
            }
        }
        if problems.is_empty() {
            Ok(resolved)
        } else {
            Err(self.error(problems.join("; ")))
        }
    }
    fn validate_inner(&self) -> Result<(), SpecificationError> {
        if (self.kind == ComponentKind::TopologyScope) != self.topology_scope.is_some() {
            return Err(self.error("topology_scope role requires exactly topology_scope kind"));
        }
        if (self.kind == ComponentKind::RackEquipment) != self.rack_equipment.is_some() {
            return Err(self.error("rack_equipment metadata requires exactly rack_equipment kind"));
        }
        if self.kind == ComponentKind::RackEquipment {
            if self.rack_equipment.as_ref().map(|e| e.role)
                == Some(fabric_model::RackEquipmentRole::ModuleTray)
            {
                return Err(self.error(
                    "a module tray is a tray specification with module_positions, not rack_equipment",
                ));
            }
            if !self.interfaces.is_empty()
                || !self.terminals.is_empty()
                || !self.modes.is_empty()
                || !self.lane_groups.is_empty()
                || !self.breakouts.is_empty()
                || self.forwarding.is_some()
                || self.switch_tier.is_some()
                || self.cable.is_some()
                || self.panel.is_some()
                || self.internal_link.is_some()
                || self.numa.is_some()
                || !self.service_resources.is_empty()
                || self.service_link.is_some()
                || !self.fabric_service_resources.is_empty()
                || self.pcie.is_some()
                || !self.transceivers.is_empty()
                || !self.port_capacity_partitions.is_empty()
                || self.facts.capacity.is_some()
                || self.facts.gpu_count.is_some()
                || self.facts.core_count.is_some()
            {
                return Err(self.error(
                    "passive rack equipment cannot own network or electronic capabilities",
                ));
            }
            let height = self
                .facts
                .rack_units
                .as_ref()
                .ok_or_else(|| self.error("rack equipment requires positive rack_units"))?;
            validate_positive_literal(&height.value)?;
        }
        if self.facts.module_positions.is_some() && self.kind != ComponentKind::Tray {
            return Err(self.error("module_positions requires a tray specification"));
        }
        if self.kind == ComponentKind::Tray {
            // A tray is containment with a height; a module tray states how many modules it
            // holds, and then its height too (it is rack inventory).
            for (name, quantity) in [
                ("rack_units", self.facts.rack_units.as_ref()),
                ("module_positions", self.facts.module_positions.as_ref()),
            ] {
                if let Some(quantity) = quantity {
                    validate_positive_literal(&quantity.value)
                        .map_err(|_| self.error(format!("tray fact {name} must be positive")))?;
                }
            }
            if self.facts.module_positions.is_some() && self.facts.rack_units.is_none() {
                return Err(self.error("a module tray requires positive rack_units"));
            }
        }
        if self.facts.logical_plane_ordinal.is_some() && self.kind != ComponentKind::Plane {
            return Err(SpecificationError(
                "logical_plane_ordinal requires a plane specification".into(),
            ));
        }
        if (self.kind.is_facility() || self.kind == ComponentKind::TopologyScope)
            && (!self.interfaces.is_empty()
                || !self.terminals.is_empty()
                || !self.modes.is_empty()
                || !self.lane_groups.is_empty()
                || !self.breakouts.is_empty()
                || self.facts.entries().iter().any(|(name, quantity, _)| {
                    // A tray may state its height and its module positions (step 4b.3g).
                    let tray_fact = self.kind == ComponentKind::Tray
                        && matches!(*name, "rack_units" | "module_positions");
                    *name != "logical_plane_ordinal" && !tray_fact && quantity.is_some()
                })
                || self.facts.power_basis.is_some()
                || self.switch_tier.is_some()
                || self.cable.is_some()
                || self.panel.is_some()
                || self.internal_link.is_some()
                || self.numa.is_some()
                || self.forwarding.is_some()
                || self.inventory_complete
                || self.part_number.is_some()
                || self.part_model.is_some()
                || !self.port_capacity_partitions.is_empty())
        {
            return Err(self.error("facility scope cannot own physical facts or terminals"));
        }
        if let Some(model) = &self.part_model {
            nonempty("part model label", model)?;
            if self.part_number.is_none() {
                return Err(self.error("part_model requires an explicit part_number"));
            }
        }
        if let Some(part) = &self.part_number {
            nonempty("part number", part)?;
            if !(self.kind.is_device()
                || matches!(
                    self.kind,
                    ComponentKind::Rack
                        | ComponentKind::Panel
                        | ComponentKind::Cable
                        | ComponentKind::RackEquipment
                ))
            {
                return Err(SpecificationError(
                    "part_number requires computer, switch, rack, panel, cable or passive rack equipment inventory".into(),
                ));
            }
        }

        for (name, value) in [
            ("id", &self.id),
            ("revision", &self.revision),
            ("source title", &self.source.title),
            ("source reference", &self.source.reference),
            ("source revision", &self.source.revision),
        ] {
            nonempty(name, value)?;
        }
        for (name, quantity, unit) in self.facts.entries() {
            if let Some(quantity) = quantity {
                // A cable length may be authored in any length unit (RT-ARCH-797).
                let length_ok = name == "length" && quantity.unit.length_unit().is_some();
                if quantity.unit != unit && !length_ok {
                    return Err(SpecificationError(format!(
                        "fact {name} requires unit {unit:?}"
                    )));
                }
                quantity.value.validate()?;
            }
        }
        if let Some(rating) = &self.facts.current_rating {
            if !matches!(
                self.kind,
                ComponentKind::Cable | ComponentKind::Assembly | ComponentKind::InternalLink
            ) {
                return Err(SpecificationError(
                    "fact current_rating requires a cable, assembly or internal_link specification"
                        .into(),
                ));
            }
            if matches!(rating.value, Scalar::Literal { literal: 0 }) {
                return Err(SpecificationError(
                    "fact current_rating must be positive".into(),
                ));
            }
        }
        if self.facts.cuda_ordinal.is_some() && self.kind != ComponentKind::GpuPackage {
            return Err(SpecificationError(
                "cuda_ordinal requires a gpu_package specification".into(),
            ));
        }
        if self.switch_tier.is_some() && self.kind != ComponentKind::Switch {
            return Err(SpecificationError(
                "switch_tier requires switch kind".into(),
            ));
        }
        if self.forwarding.is_some() {
            // A part says that it forwards (its terminals are joined, so a path passes through
            // it) with this one field (RT-ARCH-799, RT-ARCH-802). An NVLink switch states it at
            // device level on its own unexported terminals; any part that becomes a component of
            // an internal topology may state it for its terminals.
            let nvlink_switch = self.kind == ComponentKind::Switch
                && self.switch_tier == Some(SwitchTier::Nvlink)
                && self
                    .terminals
                    .iter()
                    .all(|terminal| terminal.export.is_none());
            // Parts that become components of an internal topology. A switch forwards without
            // saying so, apart from the NVLink tray above; a computer is an endpoint for
            // signals; a link or a bus already joins its terminals; a NIC, a transceiver and a
            // connector are graph kinds that own no forwarding hub.
            let forwards = matches!(
                self.kind,
                ComponentKind::Socket
                    | ComponentKind::Cpu
                    | ComponentKind::Memory
                    | ComponentKind::CpuPackage
                    | ComponentKind::Die
                    | ComponentKind::Core
                    | ComponentKind::MemoryModule
                    | ComponentKind::MemoryChip
                    | ComponentKind::PcieSwitch
                    | ComponentKind::NicController
                    | ComponentKind::StorageDevice
                    | ComponentKind::Hdd
                    | ComponentKind::PcieRootComplex
                    | ComponentKind::PcieBridge
                    | ComponentKind::MemoryController
                    | ComponentKind::StorageController
                    | ComponentKind::NetworkAsic
                    | ComponentKind::GpuPackage
                    | ComponentKind::Board
                    | ComponentKind::ConnectorCage
                    | ComponentKind::Component
            );
            if !(nvlink_switch || forwards)
                || self.terminals.is_empty()
                || (nvlink_switch
                    && self.terminals.iter().any(|terminal| {
                        terminal.modes.is_empty()
                            || terminal.modes.iter().any(|id| {
                                self.modes
                                    .iter()
                                    .find(|mode| &mode.id == id)
                                    .is_none_or(|mode| mode.protocol != Protocol::Nvlink)
                            })
                    }))
            {
                return Err(SpecificationError(
                    "forwarding requires terminals on a part of an internal topology (not a \
                     computer, a switch, a link, a NIC, a transceiver or a connector), or \
                     unexported NVLink terminals on an NVLink switch"
                        .into(),
                ));
            }
        }
        if let Some(cable) = &self.cable {
            if !matches!(self.kind, ComponentKind::Cable | ComponentKind::Assembly) {
                return Err(SpecificationError(
                    "cable facts require cable or assembly kind".into(),
                ));
            }
            if cable.retired_connector.is_some() {
                return Err(self.error(cable_declares_no_connector(
                    &self
                        .terminals
                        .iter()
                        .map(|terminal| terminal.id.as_str())
                        .collect::<Vec<_>>(),
                )));
            }
            if let Some(terminal) = self
                .terminals
                .iter()
                .find(|terminal| terminal.connector.is_none())
            {
                return Err(self.error(format!(
                    "cable terminal {} states no connector: the connector of a cable end is the `connector` of the cable's terminal for that end",
                    terminal.id
                )));
            }
            if self
                .terminal_templates
                .iter()
                .any(|template| template.connector.is_none())
            {
                return Err(self.error(
                    "a cable's terminal template states no connector: the connector of a cable end is the `connector` of the cable's terminal for that end",
                ));
            }
            validate_positive_literal(&cable.positions)?;
            for fact in [&cable.fiber_strands, &cable.copper_lanes]
                .into_iter()
                .flatten()
            {
                validate_positive_literal(fact)?;
            }
            if (cable.fiber_strands.is_some() && cable.medium != CableMedium::Fiber)
                || (cable.copper_lanes.is_some() && cable.medium != CableMedium::Copper)
            {
                return Err(self.error("medium-specific cable facts disagree with its medium"));
            }
            if let Some(attenuation) = &cable.attenuation {
                if cable.medium != CableMedium::Fiber {
                    return Err(
                        self.error("cable attenuation is a fiber fact; a copper cable states none")
                    );
                }
                self.validate_loss_quantity(
                    "cable attenuation",
                    attenuation,
                    Unit::MillidecibelsPerKilometer,
                )?;
            }
            if let Some(fiber) = &cable.fiber {
                if cable.medium != CableMedium::Fiber {
                    return Err(
                        self.error("cable fiber is a fiber fact; a copper cable states none")
                    );
                }
                self.validate_fiber("cable fiber", fiber)?;
            }
            if let Some(polarity) = cable.polarity {
                if cable.medium != CableMedium::Fiber {
                    return Err(
                        self.error("cable polarity is a fiber fact; a copper cable states none")
                    );
                }
                if cable.assembly.is_some()
                    || !self.breakouts.is_empty()
                    || cable.position_map.is_some()
                {
                    return Err(self.error(
                        "cable polarity names the manufactured type of a two-ended cable with \
                         one connector; a cable with breakouts, a strand map or a position map \
                         states none (its polarity is unknown)",
                    ));
                }
                if let Scalar::Literal { literal } = cable.positions {
                    let positions = u16::try_from(literal).unwrap_or(u16::MAX);
                    fabric_model::polarity::check_named_type(polarity, positions)
                        .map_err(|message| self.error(format!("cable {message}")))?;
                }
                self.require_loss_source("cable polarity")?;
            }
            if let Some(delay) = &cable.propagation_delay {
                self.validate_loss_quantity(
                    "cable propagation_delay",
                    delay,
                    Unit::PicosecondsPerMeter,
                )?;
            }
            if let Some(mapping) = &cable.position_map {
                if self.kind != ComponentKind::Cable
                    || cable.assembly.is_some()
                    || !self.breakouts.is_empty()
                    || cable.medium != CableMedium::Fiber
                    || self
                        .terminals
                        .iter()
                        .any(|terminal| terminal.connector.as_deref() != Some("Mpo8"))
                    || cable.positions != (Scalar::Literal { literal: 8 })
                    || self.lane_groups.len() != 2
                    || self
                        .lane_groups
                        .iter()
                        .any(|group| group.terminals.len() != 4)
                    || mapping.schema_version != 1
                {
                    return Err(SpecificationError("binary position map requires schema 1, an ordinary two-ended fully populated MPO8 fiber cable and four lanes per face".into()));
                }
                fabric_model::binary_cable_map::validate_mpo8_strands(
                    &mapping.strands,
                    &self.lane_groups[0].id,
                    &self.lane_groups[1].id,
                )
                .map_err(SpecificationError)?;
            }

            if cable.assembly.is_some()
                && (self.kind != ComponentKind::Cable || self.breakouts.is_empty())
            {
                return Err(SpecificationError(
                    "a cable assembly strand map requires a cable with breakouts".into(),
                ));
            }
        }
        if let Some(panel) = &self.panel {
            if self.kind != ComponentKind::Panel
                || self.cable.is_some()
                || self.internal_link.is_some()
            {
                return Err(SpecificationError(
                    "panel continuity requires a distinct panel kind".into(),
                ));
            }
            panel.mapping()?;
            if let Some(pairs) = panel.mated_pairs {
                if !(1..=2).contains(&pairs) {
                    return Err(self.error(format!(
                        "panel mated_pairs is {pairs}; it is 1 (an adapter) or 2 (a part with fiber inside)"
                    )));
                }
                self.require_loss_source("panel mated_pairs")?;
            }
            if let Some(loss) = &panel.internal_loss {
                self.validate_loss_quantity("panel internal_loss", loss, Unit::Millidecibels)?;
            }
            if let Some(latency) = &panel.internal_latency {
                self.validate_loss_quantity("panel internal_latency", latency, Unit::Picoseconds)?;
            }
            match panel.fiber {
                Some(PanelFiber::Inside(fiber)) => {
                    if panel.mated_pairs == Some(1) {
                        return Err(self.error(
                            "panel fiber states a fiber inside the part, but mated_pairs is 1 (an adapter holds none inside; state \"fiber\": \"none\")",
                        ));
                    }
                    self.validate_fiber("panel fiber", &fiber)?;
                }
                Some(PanelFiber::None(_)) => {
                    if panel.mated_pairs == Some(2) {
                        return Err(self.error(
                            "panel fiber is \"none\", but mated_pairs is 2 (a part with fiber inside)",
                        ));
                    }
                    self.require_loss_source("panel fiber")?;
                }
                None => {}
            }
            match panel.face_adapter {
                Some(PanelFaceAdapter::One(_)) if panel.mated_pairs == Some(2) => {
                    return Err(self.error(
                        "panel face_adapter is one value, but mated_pairs is 2; state {\"front\": ..., \"back\": ...}",
                    ));
                }
                Some(PanelFaceAdapter::Sides(_)) if panel.mated_pairs == Some(1) => {
                    return Err(self.error(
                        "panel face_adapter states two sides, but mated_pairs is 1 (an adapter has one)",
                    ));
                }
                Some(_) => self.require_loss_source("panel face_adapter")?,
                None => {}
            }
            if panel.fiber_map.is_some() {
                if panel.mated_pairs == Some(1)
                    || matches!(panel.face_adapter, Some(PanelFaceAdapter::One(_)))
                    || matches!(panel.fiber, Some(PanelFiber::None(_)))
                {
                    return Err(self.error(
                        "panel fiber_map is the map inside a part with fiber inside; an adapter of one mated pair has none",
                    ));
                }
                self.require_loss_source("panel fiber_map")?;
            }
            // A lane group occupies one connector position; ungrouped terminals each occupy one.
            let positions = |side: &[String]| {
                let mut groups = BTreeSet::new();
                side.iter()
                    .filter(|id| {
                        self.terminals
                            .iter()
                            .find(|t| &t.id == *id)
                            .and_then(|t| t.lane_group.as_ref())
                            .is_none_or(|group| groups.insert(group))
                    })
                    .count() as u32
            };
            if let Some(layout) = panel.row_layout {
                layout
                    .required_height_u(positions(&panel.front), positions(&panel.back))
                    .map_err(SpecificationError)?;
            }
            let declared: BTreeSet<_> = panel.front.iter().chain(&panel.back).collect();
            if declared.len() != panel.front.len() + panel.back.len()
                || declared != self.terminals.iter().map(|t| &t.id).collect()
            {
                return Err(SpecificationError(
                    "panel faces must cover every terminal exactly once".into(),
                ));
            }
            // Lane-grouped panels may differ between sides and, as an ordered
            // schedule of whole faces (RT-ARCH-107), between faces of one side;
            // never within one face. Ungrouped panels stay uniform.
            fn uniform<'a>(mut terminals: impl Iterator<Item = &'a Terminal>) -> bool {
                let mut connector = None;
                terminals.all(|t| {
                    t.connector.is_some()
                        && t.export.is_none()
                        && *connector.get_or_insert(&t.connector) == &t.connector
                })
            }
            let valid = if self.lane_groups.is_empty() {
                uniform(self.terminals.iter())
            } else {
                self.terminals
                    .iter()
                    .all(|t| t.connector.is_some() && t.export.is_none())
                    && self.lane_groups.iter().all(|group| {
                        uniform(
                            group
                                .terminals
                                .iter()
                                .filter_map(|id| self.terminals.iter().find(|t| &t.id == id)),
                        )
                    })
            };
            if !valid {
                return Err(SpecificationError(
                    "passive panel requires explicit connectors uniform per lane face (whole panel when ungrouped) and no exported aliases"
                        .into(),
                ));
            }
        }
        if let Some(link) = &self.internal_link {
            if link.scope == InternalLinkScope::Rack
                && (link.protocol != Protocol::Nvlink
                    || link.topology != InternalLinkTopology::PointToPoint
                    || !link.bidirectional)
            {
                return Err(SpecificationError(
                    "rack internal links require bidirectional point-to-point NVLink".into(),
                ));
            }

            if self.kind != ComponentKind::InternalLink || self.cable.is_some() {
                return Err(SpecificationError(
                    "internal_link facts require distinct internal_link kind".into(),
                ));
            }
            let mode = self
                .modes
                .iter()
                .find(|m| m.id == link.mode)
                .ok_or_else(|| SpecificationError("internal link refers to unknown mode".into()))?;
            if mode.protocol != link.protocol {
                return Err(SpecificationError(
                    "internal link protocol disagrees with mode".into(),
                ));
            }
        }
        if let Some(numa) = &self.numa {
            if self.kind != ComponentKind::Computer {
                return Err(SpecificationError(
                    "NUMA membership belongs to a computer".into(),
                ));
            }
            numa.validate()?;
        }
        let mut modes = BTreeSet::new();
        for mode in &self.modes {
            unique(&mut modes, "mode", &mode.id)?;
            if mode.generation == Some(0) {
                return Err(SpecificationError(
                    "protocol generation must be positive".into(),
                ));
            }
            for scalar in [mode.rate_bps.as_ref(), mode.lanes.as_ref()]
                .into_iter()
                .flatten()
            {
                validate_positive_literal(scalar)?;
            }
            validate_power_mode(
                mode,
                matches!(
                    self.kind,
                    ComponentKind::Cable | ComponentKind::InternalLink
                ),
            )?;
            if let Some(loss) = &mode.max_channel_insertion_loss {
                self.validate_loss_quantity(
                    &format!("mode {} max_channel_insertion_loss", mode.id),
                    loss,
                    Unit::Millidecibels,
                )?;
            }
            match &mode.reach {
                Some(Reach::Single(reach)) => self.validate_loss_quantity(
                    &format!("mode {} reach", mode.id),
                    reach,
                    Unit::Millimeters,
                )?,
                Some(Reach::ByGrade(by_grade)) => {
                    let Some(fiber_type) = mode.fiber_type else {
                        return Err(self.error(format!(
                            "mode {} states its reach by grade; it must state fiber_type",
                            mode.id
                        )));
                    };
                    if by_grade.by_grade.is_empty() {
                        return Err(
                            self.error(format!("mode {} reach by_grade states no grade", mode.id))
                        );
                    }
                    for (grade, reach) in &by_grade.by_grade {
                        if grade.fiber_type() != fiber_type {
                            return Err(self.error(format!(
                                "mode {} reach by_grade names {}, which is not a {} grade",
                                mode.id,
                                grade.as_str(),
                                fiber_type.as_str()
                            )));
                        }
                        self.validate_loss_quantity(
                            &format!("mode {} reach for {}", mode.id, grade.as_str()),
                            reach,
                            Unit::Millimeters,
                        )?;
                    }
                }
                None => {}
            }
            if mode.fiber_type.is_some() {
                self.require_loss_source(&format!("mode {} fiber_type", mode.id))?;
            }
            for (name, latency) in [
                ("forwarding_latency", &mode.forwarding_latency),
                ("optic_latency", &mode.optic_latency),
            ] {
                if let Some(latency) = latency {
                    self.validate_loss_quantity(
                        &format!("mode {} {name}", mode.id),
                        latency,
                        Unit::Picoseconds,
                    )?;
                }
            }
        }
        let mut terminals = BTreeSet::new();
        let mut indices = BTreeSet::new();
        let mut exports = BTreeMap::new();
        for terminal in &self.terminals {
            unique(&mut terminals, "terminal", &terminal.id)?;
            if terminal.topology_direction.is_some()
                && (!self.kind.is_device() || terminal.logical_index.is_none())
            {
                return Err(SpecificationError(format!(
                    "terminal {} topology direction requires a logical computer or switch port",
                    terminal.id
                )));
            }
            let mut terminal_modes = BTreeSet::new();
            for mode in &terminal.modes {
                unique(&mut terminal_modes, "terminal mode", mode)?;
                if !modes.contains(mode) {
                    return Err(SpecificationError(format!(
                        "terminal {} refers to unknown mode {mode}",
                        terminal.id
                    )));
                }
            }
            if let Some(index) = terminal.logical_index {
                if !indices.insert(index) {
                    return Err(SpecificationError(format!(
                        "duplicate logical port index {index}"
                    )));
                }
            }
            if let Some(connector) = &terminal.connector {
                nonempty("connector", connector)?;
            }
            if let Some(export) = &terminal.export {
                if export.instance.is_empty() {
                    return Err(SpecificationError(
                        "export needs a child instance path".into(),
                    ));
                }
                for segment in &export.instance {
                    nonempty("export path segment", segment)?;
                }
                nonempty("export interface", &export.interface)?;
                if let Some(first) = exports.insert(
                    (&export.instance, &export.interface, export.bit),
                    &terminal.id,
                ) {
                    return Err(SpecificationError(format!(
                        "duplicate exported child terminal: terminals {first} and {} both export \
                         {}/{} bit {}",
                        terminal.id,
                        export.instance.join("/"),
                        export.interface,
                        export.bit
                    )));
                }
            }
        }
        let mut fixed_occupancy = BTreeSet::new();
        for (name, interface) in &self.interfaces {
            nonempty("interface name", name)?;
            let mut local = BTreeSet::new();
            if interface.binding.width() == 0
                || interface.binding.width() > interface.binding.terminals().len()
            {
                return Err(SpecificationError(format!(
                    "interface {name} requires a nonempty sufficient terminal map/pool"
                )));
            }
            for terminal in interface.binding.terminals() {
                unique(&mut local, "interface terminal", terminal)?;
                if !terminals.contains(terminal) {
                    return Err(SpecificationError(format!(
                        "interface {name} refers to unknown terminal {terminal}"
                    )));
                }
                if matches!(interface.binding, TerminalBinding::Fixed { .. })
                    && !fixed_occupancy.insert(terminal)
                {
                    return Err(SpecificationError(format!(
                        "physical terminal {terminal} occupied by multiple interfaces"
                    )));
                }
            }
        }
        self.validate_partition_terminals()?;
        self.validate_transceivers()?;
        let mut group_ids = BTreeSet::new();
        let mut grouped_terminals = BTreeSet::new();
        for group in &self.lane_groups {
            unique(&mut group_ids, "lane group", &group.id)?;
            if group.terminals.is_empty() {
                return Err(SpecificationError("empty lane group".into()));
            }
            for id in &group.terminals {
                if !terminals.contains(id) {
                    return Err(SpecificationError(format!(
                        "lane group {} refers to unknown terminal {id}",
                        group.id
                    )));
                }
                unique(&mut grouped_terminals, "lane group terminal", id)?;
                let terminal = self
                    .terminals
                    .iter()
                    .find(|t| t.id == *id)
                    .expect("validated terminal");
                if terminal.lane_group.as_ref() != Some(&group.id) {
                    return Err(SpecificationError(format!(
                        "terminal {id} and lane group {} disagree",
                        group.id
                    )));
                }
            }
        }
        for terminal in &self.terminals {
            if terminal.lane_group.is_some() && !grouped_terminals.contains(&terminal.id) {
                return Err(SpecificationError(format!(
                    "terminal {} names a missing lane group membership",
                    terminal.id
                )));
            }
        }
        let mut breakout_ids = BTreeSet::new();
        for breakout in &self.breakouts {
            unique(&mut breakout_ids, "breakout", &breakout.id)?;
            let mut members = BTreeSet::new();
            if breakout.downstream.is_empty() {
                return Err(SpecificationError(
                    "breakout has no downstream terminals".into(),
                ));
            }
            for id in std::iter::once(&breakout.upstream).chain(&breakout.downstream) {
                unique(&mut members, "breakout terminal", id)?;
                if !terminals.contains(id) {
                    return Err(SpecificationError(format!(
                        "breakout {} refers to unknown terminal {id}",
                        breakout.id
                    )));
                }
            }
        }
        self.validate_lane_faces_in(&fabric_model::breakout::default_connector_catalog())?;
        self.validate_breakout_consistency()?;
        for kinds in [
            &self.containment.allowed_children,
            &self.containment.allowed_parents,
        ] {
            if kinds.iter().collect::<BTreeSet<_>>().len() != kinds.len() {
                return Err(SpecificationError("duplicate containment kind".into()));
            }
        }
        Ok(())
    }

    /// A lane group is one physical connector face: one connector geometry whose
    /// catalogued active Tx/Rx pair count equals its lane count. Uncatalogued
    /// connector spellings keep an unknown pair count rather than a guessed one.
    pub fn validate_lane_faces_in(
        &self,
        catalog: &BTreeMap<String, fabric_model::breakout::ConnectorSpec>,
    ) -> Result<(), SpecificationError> {
        let terminal = |id: &String| self.terminals.iter().find(|t| &t.id == id);
        for group in &self.lane_groups {
            let connectors: BTreeSet<_> = group
                .terminals
                .iter()
                .map(|id| terminal(id).and_then(|t| t.connector.as_deref()))
                .collect();
            if connectors.len() != 1 {
                return Err(SpecificationError(format!(
                    "lane group {} mixes connector geometry",
                    group.id
                )));
            }
            let Some(Some(connector)) = connectors.into_iter().next() else {
                continue;
            };
            // RT-ARCH-105 schema 2: a sourced electrical cage connector carries
            // exactly its cited lane count.
            if let Ok(entry) = fabric_model::electrical_contacts::electrical_connector(connector) {
                if entry.lanes.len() != group.terminals.len() {
                    return Err(SpecificationError(format!(
                        "lane group {} has {} lanes but electrical connector {connector} carries {} ({} {} {})",
                        group.id,
                        group.terminals.len(),
                        entry.lanes.len(),
                        entry.contacts.document,
                        entry.contacts.revision,
                        entry.contacts.table
                    )));
                }
            }
            if let Some(spec) = catalog.get(connector) {
                let pairs = spec
                    .active_pair_count()
                    .map_err(|e| SpecificationError(e.to_string()))?;
                if usize::try_from(pairs).ok() != Some(group.terminals.len()) {
                    return Err(SpecificationError(format!(
                        "lane group {} has {} lanes but connector {connector} carries {pairs}",
                        group.id,
                        group.terminals.len()
                    )));
                }
            }
        }
        Ok(())
    }

    /// Breakout terminals have one owner, share a protocol with their upstream
    /// terminal and cannot require more literal rate than the upstream supports.
    /// Unknown or parameterized rates are not compared.
    fn validate_breakout_consistency(&self) -> Result<(), SpecificationError> {
        let modes = |id: &String| -> Vec<&Mode> {
            self.terminals
                .iter()
                .find(|t| &t.id == id)
                .map(|t| {
                    t.modes
                        .iter()
                        .filter_map(|m| self.modes.iter().find(|mode| &mode.id == m))
                        .collect()
                })
                .unwrap_or_default()
        };
        let literal = |mode: &Mode| match mode.rate_bps {
            Some(Scalar::Literal { literal }) => Some(literal),
            _ => None,
        };
        let mut owned = BTreeSet::new();
        for breakout in &self.breakouts {
            for id in std::iter::once(&breakout.upstream).chain(&breakout.downstream) {
                if !owned.insert(id) {
                    return Err(SpecificationError(format!(
                        "terminal {id} belongs to multiple breakouts"
                    )));
                }
            }
        }
        for breakout in &self.breakouts {
            let upstream = modes(&breakout.upstream);
            let protocols: BTreeSet<_> = upstream.iter().map(|m| m.protocol as u8).collect();
            let mut required: u64 = 0;
            for id in &breakout.downstream {
                let branch = modes(id);
                if !upstream.is_empty()
                    && !branch.is_empty()
                    && !branch
                        .iter()
                        .any(|m| protocols.contains(&(m.protocol as u8)))
                {
                    return Err(SpecificationError(format!(
                        "breakout {} terminal {id} shares no protocol with upstream {}",
                        breakout.id, breakout.upstream
                    )));
                }
                let minimum = branch
                    .iter()
                    .map(|m| literal(m))
                    .collect::<Option<Vec<_>>>()
                    .and_then(|rates| rates.into_iter().min())
                    .unwrap_or(0);
                required = required.saturating_add(minimum);
            }
            let maximum = upstream
                .iter()
                .map(|m| literal(m))
                .collect::<Option<Vec<_>>>()
                .and_then(|rates| rates.into_iter().max());
            if let Some(maximum) = maximum {
                if required > maximum {
                    return Err(SpecificationError(format!(
                        "breakout {} requires at least {required} bit/s downstream but upstream {} supports at most {maximum}",
                        breakout.id, breakout.upstream
                    )));
                }
            }
        }
        Ok(())
    }

    fn validate_partition_terminals(&self) -> Result<(), SpecificationError> {
        fabric_model::validate_port_capacity_partitions(&self.port_capacity_partitions)
            .map_err(SpecificationError)?;
        if self
            .port_capacity_partitions
            .iter()
            .any(|p| !p.faces.is_empty())
        {
            return Err(self.error(
                "port capacity partition `faces` is lowered from the lane groups, never authored (RT-ARCH-1004)",
            ));
        }
        if self.port_capacity_partitions.is_empty() {
            return Ok(());
        }
        if !self.kind.is_device() {
            return Err(self.error("port capacity partitions require Computer or Switch ownership"));
        }
        for partition in &self.port_capacity_partitions {
            if self.terminals.iter().any(|t| t.id == partition.id) {
                return Err(self.error("port capacity parent is not a selectable terminal"));
            }
            for slice in &partition.slices {
                let terminal = self
                    .terminals
                    .iter()
                    .find(|t| t.id == slice.terminal)
                    .ok_or_else(|| {
                        self.error(format!(
                            "port capacity slice references missing terminal {}",
                            slice.terminal
                        ))
                    })?;
                if terminal.modes.is_empty() {
                    return Err(self.error("port capacity slice needs explicit rate modes"));
                }
                for id in &terminal.modes {
                    let mode = self.modes.iter().find(|m| &m.id == id).ok_or_else(|| {
                        self.error("port capacity terminal references missing mode")
                    })?;
                    match &mode.rate_bps {
                        Some(Scalar::Literal { literal }) if *literal <= slice.capacity_bps => {}
                        Some(Scalar::Parameter { .. }) => {} // validate exact bound value after parameter resolution.
                        _ => {
                            return Err(self.error(format!(
                                "port capacity slice {} has unknown or excessive mode rate",
                                slice.terminal
                            )))
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_services(&self) -> Result<(), SpecificationError> {
        if !self.service_resources.is_empty()
            && !(self.kind.is_device() || matches!(self.kind, ComponentKind::Datacenter))
        {
            return Err(self.error(
                "service resources require an explicit computer, switch or datacenter owner",
            ));
        }
        let mut ids = BTreeSet::new();
        for resource in &self.service_resources {
            unique(&mut ids, "service resource", &resource.id)?;
            if resource.capacity.unit != Unit::BytesPerSecond {
                return Err(self.error("service capacity requires bytes_per_second"));
            }
            validate_positive_literal(&resource.capacity.value)?;
        }
        let mut refs = BTreeSet::new();
        for id in &self.fabric_service_resources {
            unique(&mut refs, "fabric service reference", id)?;
        }
        if !refs.is_empty() && self.kind != ComponentKind::Cable {
            return Err(self.error("fabric service references require a physical cable"));
        }
        if let Some(pcie) = &self.pcie {
            pcie.validate().map_err(SpecificationError)?;
            if self.kind.is_facility()
                || self.kind == ComponentKind::TopologyScope
                || self.kind.is_device()
                || matches!(
                    self.kind,
                    ComponentKind::Cable | ComponentKind::Panel | ComponentKind::ServiceLink
                )
            {
                return Err(self.error("component PCIe facts require an internal component"));
            }
        }
        if (self.kind == ComponentKind::ServiceLink) != self.service_link.is_some() {
            return Err(self.error("service_link facts require the nonhardware service_link kind"));
        }
        if let Some(link) = &self.service_link {
            if let Some(id) = &link.id {
                nonempty("service relation identity", id)?;
            }
            match (link.scope, link.medium.as_deref()) {
                (ServiceScope::Device, Some(medium)) => {
                    nonempty("service relation medium", medium)?
                }
                (ServiceScope::FabricTransit, None) => {}
                _ => return Err(self.error(
                    "device service requires a medium; fabric transit has no authored medium field",
                )),
            }
            if link.from_terminal == link.to_terminal
                || self.terminals.len() != 2
                || [&link.from_terminal, &link.to_terminal]
                    .iter()
                    .any(|id| !self.terminals.iter().any(|t| &t.id == *id))
            {
                return Err(self.error("service relation requires two distinct exact terminals"));
            }
            let mut refs = BTreeSet::new();
            for id in &link.resources {
                unique(&mut refs, "service reference", id)?;
            }
            if self.cable.is_some()
                || self.panel.is_some()
                || self.internal_link.is_some()
                || self.part_number.is_some()
                || self.part_model.is_some()
                || !self.modes.is_empty()
                || self.facts != ComponentFacts::default()
                || !self.transceivers.is_empty()
                || !self.port_capacity_partitions.is_empty()
                || self.forwarding.is_some()
                || self.numa.is_some()
                || self.inventory_complete
                || self.terminals.iter().any(|t| {
                    !t.modes.is_empty()
                        || t.connector.is_some()
                        || t.export.is_some()
                        || t.logical_index.is_some()
                        || t.lane_group.is_some()
                })
                || self.interfaces.values().any(|i| i.required)
            {
                return Err(self.error("service relation cannot assert hardware facts, physical modes or required occupancy"));
            }
        }
        if self.kind == ComponentKind::LinkRequest {
            self.validate_link_request()?;
        }
        Ok(())
    }

    /// A link request (RT-ARCH-122) names two link-granularity interfaces of
    /// exactly one terminal each and asserts no hardware, mode or placement
    /// fact: everything physical comes from the allowed stock it realizes.
    fn validate_link_request(&self) -> Result<(), SpecificationError> {
        let hardware = self.cable.is_some()
            || self.panel.is_some()
            || self.internal_link.is_some()
            || self.service_link.is_some()
            || self.part_number.is_some()
            || self.part_model.is_some()
            || !self.modes.is_empty()
            || !self.lane_groups.is_empty()
            || !self.breakouts.is_empty()
            || self.facts != ComponentFacts::default()
            || !self.transceivers.is_empty()
            || !self.port_capacity_partitions.is_empty()
            || self.forwarding.is_some()
            || self.numa.is_some()
            || self.pcie.is_some()
            || self.switch_tier.is_some()
            || self.inventory_complete
            || !self.service_resources.is_empty()
            || !self.fabric_service_resources.is_empty()
            || self.terminals.iter().any(|t| {
                !t.modes.is_empty()
                    || t.connector.is_some()
                    || t.export.is_some()
                    || t.logical_index.is_some()
                    || t.lane_group.is_some()
            });
        if hardware {
            return Err(self.error(
                "link_request is nonhardware: it cannot assert cable, part, mode, connector or physical facts",
            ));
        }
        let shaped = self.terminals.len() == 2
            && self.interfaces.len() == 2
            && self.interfaces.values().all(|interface| {
                interface.granularity == Granularity::Link
                    && matches!(&interface.binding, TerminalBinding::Fixed { terminals } if terminals.len() == 1)
            });
        if !shaped {
            return Err(self.error(
                "link_request requires exactly two link interfaces of one fixed terminal each",
            ));
        }
        Ok(())
    }

    /// Verify an explicitly authored physical parent/child relationship.
    /// Empty allowed lists make no additional restriction and infer no relationship.
    pub fn validate_child(&self, child: &Self) -> Result<(), SpecificationError> {
        if (!self.containment.allowed_children.is_empty()
            && !self.containment.allowed_children.contains(&child.kind))
            || (!child.containment.allowed_parents.is_empty()
                && !child.containment.allowed_parents.contains(&self.kind))
        {
            return Err(self.error(format!(
                "cannot physically contain {} ({:?})",
                child.id, child.kind
            )));
        }
        Ok(())
    }
}

fn nonempty(name: &str, value: &str) -> Result<(), SpecificationError> {
    if value.trim().is_empty() {
        Err(SpecificationError(format!("{name} must not be empty")))
    } else {
        Ok(())
    }
}
fn unique(set: &mut BTreeSet<String>, name: &str, value: &str) -> Result<(), SpecificationError> {
    nonempty(name, value)?;
    if !set.insert(value.to_owned()) {
        Err(SpecificationError(format!("duplicate {name} {value}")))
    } else {
        Ok(())
    }
}
/// The power fields of a mode (RT-ARCH-387): they belong to the `power` protocol alone, the
/// voltage range is stated whole and ordered, and every value is positive. The one exception is
/// the lower bound of a passive conductor (a cable or an internal link): a vendor rates a cord by
/// its highest voltage only, so its range may start at 0, which is true of a conductor and
/// is no operating point for a terminal.
fn validate_power_mode(mode: &Mode, conductor: bool) -> Result<(), SpecificationError> {
    let fields = [
        ("voltage_min_mv", mode.voltage_min_mv),
        ("voltage_max_mv", mode.voltage_max_mv),
        ("current_limit_ma", mode.current_limit_ma),
    ];
    let id = &mode.id;
    if mode.protocol != Protocol::Power {
        if let Some((field, _)) = fields.iter().find(|(_, value)| value.is_some()) {
            return Err(SpecificationError(format!(
                "mode {id}: field {field} requires protocol power"
            )));
        }
        return Ok(());
    }
    for (field, value) in fields {
        if value == Some(0) && !(conductor && field == "voltage_min_mv") {
            return Err(SpecificationError(format!(
                "mode {id}: field {field} must be positive"
            )));
        }
    }
    match (mode.voltage_min_mv, mode.voltage_max_mv) {
        (Some(min), Some(max)) if min > max => Err(SpecificationError(format!(
            "mode {id}: field voltage_min_mv {min} exceeds voltage_max_mv {max}"
        ))),
        (Some(_), Some(_)) => Ok(()),
        (None, _) => Err(SpecificationError(format!(
            "mode {id}: protocol power requires field voltage_min_mv"
        ))),
        (_, None) => Err(SpecificationError(format!(
            "mode {id}: protocol power requires field voltage_max_mv"
        ))),
    }
}

fn validate_positive_literal(value: &Scalar) -> Result<(), SpecificationError> {
    value.validate()?;
    if matches!(value, Scalar::Literal { literal: 0 }) {
        Err(SpecificationError(
            "mode rate, lane or strand count must be positive".into(),
        ))
    } else {
        Ok(())
    }
}
fn resolve_positive(
    value: Option<&Scalar>,
    parameters: &BTreeMap<String, ParameterValue>,
) -> Result<Option<u64>, SpecificationError> {
    let resolved = value.map(|v| v.resolve(parameters)).transpose()?.flatten();
    if resolved == Some(0) {
        Err(SpecificationError(
            "mode rate, lane or strand count must be positive".into(),
        ))
    } else {
        Ok(resolved)
    }
}

fn deserialize_interfaces<'de, D>(deserializer: D) -> Result<BTreeMap<String, Interface>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct Interfaces;
    impl<'de> serde::de::Visitor<'de> for Interfaces {
        type Value = BTreeMap<String, Interface>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("an object with unique interface names")
        }
        fn visit_map<M>(self, mut map: M) -> Result<Self::Value, M::Error>
        where
            M: serde::de::MapAccess<'de>,
        {
            let mut interfaces = BTreeMap::new();
            while let Some((name, interface)) = map.next_entry::<String, Interface>()? {
                if interfaces.insert(name.clone(), interface).is_some() {
                    return Err(serde::de::Error::custom(format!(
                        "duplicate interface {name}"
                    )));
                }
            }
            Ok(interfaces)
        }
    }
    deserializer.deserialize_map(Interfaces)
}

impl NumaTopology {
    fn validate(&self) -> Result<(), SpecificationError> {
        let mut sockets = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for socket in &self.sockets {
            unique(&mut sockets, "NUMA socket", &socket.id)?;
            if let Some(path) = &socket.path {
                validate_relative_path(path)?;
                if !paths.insert(path) {
                    return Err(SpecificationError("duplicate physical socket path".into()));
                }
            }
        }
        let mut domains = BTreeSet::new();
        for domain in &self.domains {
            unique(&mut domains, "NUMA domain", &domain.id)?;
            if !sockets.contains(&domain.socket_id) {
                return Err(SpecificationError(format!(
                    "NUMA domain {} refers to unknown socket",
                    domain.id
                )));
            }
            for member in domain
                .cpu
                .iter()
                .chain(&domain.memory)
                .chain(&domain.devices)
            {
                validate_relative_path(&member.path)?;
                if let Some(condition) = &member.when {
                    nonempty("membership parameter", &condition.parameter)?;
                }
            }
        }
        Ok(())
    }
    fn bind(
        &self,
        parameters: &BTreeMap<String, ParameterValue>,
    ) -> Result<BoundNumaTopology, SpecificationError> {
        let select = |members: &[NumaMember]| -> Result<Vec<Vec<String>>, SpecificationError> {
            members
                .iter()
                .filter_map(|member| {
                    let active = member
                        .when
                        .as_ref()
                        .map(|condition| {
                            parameters
                                .get(&condition.parameter)
                                .map(|value| value == &condition.equals)
                                .ok_or_else(|| {
                                    SpecificationError(format!(
                                        "missing membership parameter {}",
                                        condition.parameter
                                    ))
                                })
                        })
                        .unwrap_or(Ok(true));
                    match active {
                        Ok(true) => Some(Ok(member.path.clone())),
                        Ok(false) => None,
                        Err(e) => Some(Err(e)),
                    }
                })
                .collect()
        };
        let mut domains = Vec::new();
        let mut owned = BTreeSet::new();
        for domain in &self.domains {
            let bound = BoundNumaDomain {
                id: domain.id.clone(),
                socket_id: domain.socket_id.clone(),
                cpu: select(&domain.cpu)?,
                memory: select(&domain.memory)?,
                devices: select(&domain.devices)?,
            };
            for path in bound.cpu.iter().chain(&bound.memory).chain(&bound.devices) {
                if !owned.insert(path.clone()) {
                    return Err(SpecificationError(format!(
                        "NUMA component has duplicate membership: {path:?}"
                    )));
                }
            }
            domains.push(bound);
        }
        if !self.caches.is_empty() {
            let cpus: BTreeSet<_> = domains.iter().flat_map(|domain| &domain.cpu).collect();
            let mut ids = BTreeSet::new();
            for cache in &self.caches {
                unique(&mut ids, "cache ID", &cache.id)?;
                let members: BTreeSet<_> = cache.cpu.iter().collect();
                if members.is_empty()
                    || members.len() != cache.cpu.len()
                    || !members.is_subset(&cpus)
                {
                    return Err(SpecificationError(format!(
                        "cache {} requires a nonempty set of distinct active CPU paths",
                        cache.id
                    )));
                }
            }
        }
        Ok(BoundNumaTopology {
            caches: self.caches.clone(),
            sockets: self.sockets.clone(),
            domains,
        })
    }
}
fn validate_relative_path(path: &[String]) -> Result<(), SpecificationError> {
    if path.is_empty() {
        return Err(SpecificationError(
            "relative component path must not be empty".into(),
        ));
    }
    for segment in path {
        nonempty("component path segment", segment)?;
    }
    Ok(())
}
