//! Packed integer-index viewer format.
//!
//! Replaces string-heavy JSON with packed numeric arrays where array index = entity ID.
//! Eliminates ~92% of JSON payload size from repeated hierarchical string IDs.
//!
//! Wire format:
//!   GET /api/packed/base  → racks, devices, panels as packed numeric arrays (~18 MB raw)
//!   GET /api/packed/cables → connectors, cables, panel_peers as packed arrays (~315 MB raw)
//!   GET /api/detail/:entity_type/:index → full metadata for one entity (on click)

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use fabric_model::{
    CableClassSpec, CableWeightOverrideSpec, ConnectorDef, MaterializedView, MvCableRoute,
    MvConstraintResult, MvFacility, MvPathway, MvPowerDomain, MvTrunkGroup, RoutePolicySpec,
    TrunkWeightOverrideSpec,
};

use crate::cable_routing::{
    classify_cable, compute_cross_connect_x, CableEndpointType, CableSegmentType,
};
use crate::layout::{compute_layout, LayoutResponse};

/// Exact graph-port paths owned by internal GPU/NVSwitch devices.
pub fn internal_bind_ports(mv: &MaterializedView) -> std::collections::HashSet<&str> {
    let internal_devices: std::collections::HashSet<&str> = mv
        .devices
        .iter()
        .filter(|device| {
            matches!(
                device.node_kind,
                fabric_model::schema::NodeKind::Gpu | fabric_model::schema::NodeKind::NvSwitch
            )
        })
        .map(|device| device.path.as_str())
        .collect();
    let mut ports: std::collections::HashSet<&str> = mv
        .devices
        .iter()
        .filter(|device| internal_devices.contains(device.path.as_str()))
        .flat_map(|device| device.all_ports().map(|port| port.path.as_str()))
        .collect();
    for transceiver in &mv.transceivers {
        if !transceiver
            .device_path
            .as_deref()
            .is_some_and(|device_path| internal_devices.contains(device_path))
        {
            continue;
        }
        ports.insert(transceiver.bind_port.as_str());
        ports.extend(
            transceiver
                .connector_lane_ports
                .iter()
                .flatten()
                .map(String::as_str),
        );
    }
    ports.extend(
        mv.devices
            .iter()
            .flat_map(|device| device.nvlink_ports.iter().map(|port| port.path.as_str())),
    );
    // External cables remain visible even when their protocol endpoints belong
    // to internal chips. Internal logical links have no physical cable rows.
    let external_ends: HashSet<_> = mv
        .cables
        .iter()
        .flat_map(|c| [&c.connector_a, &c.connector_b])
        .collect();
    for connector in &mv.connectors {
        if external_ends.contains(&connector.id) {
            if let Some(port) = &connector.bind_port {
                ports.remove(port.as_str());
            }
        }
    }
    ports
}

/// Check exact authored port membership; bind-port spelling is opaque.
pub fn is_internal_bind_port<S>(
    bind_port: &str,
    internal_ports: &std::collections::HashSet<S>,
) -> bool
where
    S: std::borrow::Borrow<str> + std::hash::Hash + Eq,
{
    internal_ports.contains(bind_port)
}

// ─── Packed Base ──────────────────────────────────────────────────

/// Packed base response: racks, devices, panels as numeric arrays.
/// Array index = entity's integer ID.
#[derive(Serialize)]
pub struct PackedBase {
    /// Distinct passive envelopes; never indexed as network devices/connectors.
    pub rack_equipment: Vec<crate::layout::RackEquipmentLayout>,
    /// Each rack: [x, z, w, h, d, row_idx]
    pub racks: Vec<[f64; 6]>,
    /// Coordinate provenance aligned with each numeric geometry table.
    pub rack_position_kinds: Vec<crate::layout::PositionKind>,
    pub device_position_kinds: Vec<crate::layout::PositionKind>,
    pub panel_position_kinds: Vec<crate::layout::PositionKind>,
    /// Each device: [rack_idx, x, y, z, type_idx, height_u]
    pub devices: Vec<[f64; 6]>,
    /// Unplaced inventory remains distinct from indexed physical equipment.
    pub unplaced_devices: Vec<crate::layout::UnplacedDeviceLayout>,
    /// Exact cable inventory whose endpoint geometry is unavailable.
    pub unplaced_cables: Vec<fabric_model::materialized::MvCable>,
    /// Panel inventory remains available when no physical position is supplied.
    pub unplaced_panels: Vec<fabric_model::materialized::MvPatchPanel>,
    /// Each panel: [rack_idx, x, y, z]
    pub panels: Vec<[f64; 4]>,
    /// String lookup tables (tiny)
    pub string_tables: StringTables,
    /// Total counts (so frontend knows how much cable data to expect)
    pub counts: Counts,
    /// Exact Hall groups: each entry is a list of rack indices whose materialized
    /// rack carries the corresponding opaque Hall hierarchy path.
    /// Hall identities are in string_tables.hall_names at the same index.
    pub halls: Vec<Vec<usize>>,
    /// Facility geometry and imported physical constraints for viewer overlays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facility: Option<MvFacility>,
    /// Cable pathways/trays/conduits with segment-level constraints.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pathways: Vec<MvPathway>,
    /// Materialized route results, when route solving has been run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cable_routes: Vec<MvCableRoute>,
    /// Power-domain constraints and utilization.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub power_domains: Vec<MvPowerDomain>,
    /// Route policy definitions that explain routing decisions.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub route_policies: Vec<RoutePolicySpec>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub cable_classes: std::collections::BTreeMap<String, CableClassSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cable_overrides: Vec<CableWeightOverrideSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trunk_overrides: Vec<TrunkWeightOverrideSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trunk_groups: Vec<MvTrunkGroup>,
    /// Constraint check results anchored to racks, pathways, or obstacles.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub constraint_results: Vec<MvConstraintResult>,
}

#[derive(Serialize)]
pub struct StringTables {
    /// Row names (indexed by row_idx in racks array)
    pub rows: Vec<String>,
    /// Device type names (indexed by type_idx in devices array)
    pub device_types: Vec<String>,
    /// Rack IDs (indexed by rack_idx)
    pub rack_ids: Vec<String>,
    /// Device paths (indexed by device_idx)
    pub device_paths: Vec<String>,
    /// Panel IDs (indexed by panel_idx)
    pub panel_ids: Vec<String>,
    /// Exact opaque Hall hierarchy paths (indexed by hall group index)
    pub hall_names: Vec<String>,
}

#[derive(Serialize)]
pub struct Counts {
    pub rack_equipment: usize,
    pub racks: usize,
    pub devices: usize,
    pub panels: usize,
    pub connectors: usize,
    pub cables: usize,
}

// ─── Packed Cables ───────────────────────────────────────────────

/// Packed cables response: connectors, cables, panel peers as numeric arrays.
#[derive(Debug, Clone, Serialize)]
pub struct PackedCables {
    /// Each placed connector: [x, y, z, rack_idx, parent_type, parent_idx]
    /// parent_type: 0 = device, 1 = panel
    /// Every placed connector carries its owner's rack index; connectors of
    /// unplaced owners are skipped, and a placed connector whose owner has no
    /// rack is an error.
    pub connectors: Vec<[f64; 6]>,
    /// Each cable: [conn_a_idx, conn_b_idx, length_nm]. The exact nanometer
    /// length is an integer-valued `f64` (exact below 2^53 nm, RT-ARCH-797).
    pub cables: Vec<[f64; 3]>,
    /// Panel peer wiring: [front_conn_idx, back_conn_idx]
    pub panel_peers: Vec<[u32; 2]>,
    /// Cable segment type per cable (0=PatchSrc, 1=Trunk, 2=PatchDst, 3=Direct, 255=Unknown).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cable_segment_type: Vec<u8>,
    /// Exact cross-connect X coordinate, absent for same-row and patch segments
    /// and when exact row evidence is unavailable.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cable_cross_x: Vec<Option<f32>>,
    /// Authoritative cable weight per meter in kg/m, preserving legitimate absence.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cable_weight_kg_per_m: Vec<Option<f32>>,
    /// Exact public materialized cable ID aligned one-for-one with `cables`.
    /// Wire overhead is four offset bytes per row plus the exact UTF-8 bytes.
    pub cable_ids: Vec<String>,
}

/// Magic at the start of every versioned packed-cable payload (`RTCB`).
pub const PACKED_CABLE_WIRE_MAGIC: [u8; 4] = *b"RTCB";
/// The packed-cable wire contract version, the only one written or read. The wire carries
/// explicit presence bitmaps for optional cross-X and weight columns and each cable length as
/// exact `u64` nanometers (RT-ARCH-797); any other version is rejected.
pub const PACKED_CABLE_WIRE_VERSION: u16 = 1;
/// Fixed byte length of the self-describing header.
pub const PACKED_CABLE_WIRE_HEADER_LEN: usize = 60;
/// The wire carries routing columns plus exact UTF-8 cable-ID offsets and bytes.
pub const PACKED_CABLE_WIRE_FLAGS: u8 = 0b0001_1111;

/// Payload shape carried after the common packed-cable wire header.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackedCablePayloadKind {
    Full = 1,
    HallChunk = 2,
    ViewportQuery = 3,
}

impl TryFrom<u8> for PackedCablePayloadKind {
    type Error = u8;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Full),
            2 => Ok(Self::HallChunk),
            3 => Ok(Self::ViewportQuery),
            other => Err(other),
        }
    }
}

/// Validated header values. All lengths are bytes and all counts are rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackedCableWireHeader {
    kind: PackedCablePayloadKind,
    num_connectors: usize,
    num_cables: usize,
    num_panel_peers: usize,
    connectors_len: usize,
    cables_len: usize,
    panel_peers_len: usize,
    segment_types_len: usize,
    cross_x_len: usize,
    weight_len: usize,
    cable_id_offsets_len: usize,
    cable_id_bytes_len: usize,
}

/// Byte offsets for each validated payload section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackedCableSectionOffsets {
    pub connectors: usize,
    pub cables: usize,
    pub panel_peers: usize,
    pub segment_types: usize,
    pub cross_x: usize,
    pub weight: usize,
    pub cable_id_offsets: usize,
    pub cable_id_bytes: usize,
    pub end: usize,
}

impl PackedCableWireHeader {
    pub const fn kind(&self) -> PackedCablePayloadKind {
        self.kind
    }

    pub const fn num_connectors(&self) -> usize {
        self.num_connectors
    }

    pub const fn num_cables(&self) -> usize {
        self.num_cables
    }

    pub const fn num_panel_peers(&self) -> usize {
        self.num_panel_peers
    }

    pub fn section_offsets(&self) -> PackedCableSectionOffsets {
        let connectors = PACKED_CABLE_WIRE_HEADER_LEN;
        let cables = connectors + self.connectors_len;
        let panel_peers = cables + self.cables_len;
        let segment_types = panel_peers + self.panel_peers_len;
        let cross_x = segment_types + self.segment_types_len;
        let weight = cross_x + self.cross_x_len;
        let cable_id_offsets = weight + self.weight_len;
        let cable_id_bytes = cable_id_offsets + self.cable_id_offsets_len;
        PackedCableSectionOffsets {
            connectors,
            cables,
            panel_peers,
            segment_types,
            cross_x,
            weight,
            cable_id_offsets,
            cable_id_bytes,
            end: cable_id_bytes + self.cable_id_bytes_len,
        }
    }
}

/// Exact public-cable identity failures at the packed-output boundary.
#[derive(Debug, Clone, PartialEq)]
pub enum PackedCableIdError {
    CountMismatch {
        cable_rows: usize,
        cable_ids: usize,
    },
    Empty {
        row_index: usize,
    },
    Duplicate {
        cable_id: String,
        first_index: usize,
        duplicate_index: usize,
    },
    DuplicateMateKey {
        mate_key: String,
        first_index: usize,
        duplicate_index: usize,
    },
    MissingForMateKey {
        mate_key: String,
    },
    DuplicateConnectorId {
        connector_id: String,
        first_index: usize,
        duplicate_index: usize,
    },
    ConnectorOwner {
        connector_id: String,
        failure: ConnectorOwnerFailure,
    },
    ConnectorCoordinate {
        connector_id: String,
        field: &'static str,
        value: f64,
    },
    MateGroup {
        mate_key: String,
        reason: String,
    },
    CableContract {
        cable_id: String,
        mate_key: String,
        reason: String,
    },
    PanelWiring {
        panel_id: String,
        reason: String,
    },
    IndexOverflow {
        field: &'static str,
        value: usize,
    },
    ColumnCountMismatch {
        column: &'static str,
        cable_rows: usize,
        column_rows: usize,
    },
    InvalidSegmentCode {
        row_index: usize,
        code: u8,
    },
    HeaderBufferNotEmpty,
    SectionLengthMismatch,
    PayloadLengthOverflow,
    WireValueTooLarge {
        field: &'static str,
        value: usize,
    },
    SectionTooLarge,
}

/// Exact connector ownership failures. Missing, ambiguous, and contradictory
/// evidence remain distinct all the way to the serving boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectorOwnerFailure {
    Missing,
    Ambiguous {
        evidence: &'static str,
    },
    Conflicting,
    MissingField {
        field: &'static str,
    },
    /// The exact owner names a rack absent from the materialized rack list.
    UnknownRack {
        rack_id: String,
    },
}

impl std::fmt::Display for ConnectorOwnerFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => formatter.write_str("has no exact owner evidence"),
            Self::Ambiguous { evidence } => {
                write!(formatter, "has ambiguous exact {evidence} owner evidence")
            }
            Self::Conflicting => {
                formatter.write_str("has conflicting exact parent and bind-port owner evidence")
            }
            Self::MissingField { field } => {
                write!(formatter, "has an exact owner missing required {field}")
            }
            Self::UnknownRack { rack_id } => {
                write!(
                    formatter,
                    "has an exact owner in rack '{rack_id}', which is not a materialized rack"
                )
            }
        }
    }
}

impl std::fmt::Display for PackedCableIdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CountMismatch {
                cable_rows,
                cable_ids,
            } => write!(
                f,
                "packed cable ID count {cable_ids} does not match {cable_rows} cable rows"
            ),
            Self::Empty { row_index } => {
                write!(f, "packed cable row {row_index} has an empty public ID")
            }
            Self::Duplicate {
                cable_id,
                first_index,
                duplicate_index,
            } => write!(
                f,
                "duplicate public cable ID '{cable_id}' at rows {first_index} and {duplicate_index}"
            ),
            Self::DuplicateMateKey {
                mate_key,
                first_index,
                duplicate_index,
            } => write!(
                f,
                "duplicate materialized mate key '{mate_key}' at cable rows {first_index} and {duplicate_index}"
            ),
            Self::MissingForMateKey { mate_key } => write!(
                f,
                "packed cable mate key '{mate_key}' has no exact public materialized cable ID"
            ),
            Self::DuplicateConnectorId {
                connector_id,
                first_index,
                duplicate_index,
            } => write!(
                f,
                "duplicate connector ID '{connector_id}' at rows {first_index} and {duplicate_index}"
            ),
            Self::ConnectorOwner {
                connector_id,
                failure,
            } => write!(f, "packed connector '{connector_id}' {failure}"),
            Self::ConnectorCoordinate {
                connector_id,
                field,
                value,
            } => write!(
                f,
                "packed connector '{connector_id}' has non-finite or out-of-range {field} coordinate {value}"
            ),
            Self::MateGroup { mate_key, reason } => {
                write!(f, "packed mate group '{mate_key}' is invalid: {reason}")
            }
            Self::CableContract {
                cable_id,
                mate_key,
                reason,
            } => write!(
                f,
                "packed cable '{cable_id}' (mate key '{mate_key}') is invalid: {reason}"
            ),
            Self::PanelWiring { panel_id, reason } => {
                write!(f, "packed panel '{panel_id}' wiring is invalid: {reason}")
            }
            Self::IndexOverflow { field, value } => write!(
                f,
                "packed {field} value {value} exceeds the u32 index contract"
            ),
            Self::ColumnCountMismatch {
                column,
                cable_rows,
                column_rows,
            } => write!(
                f,
                "packed cable {column} column has {column_rows} rows, expected {cable_rows}"
            ),
            Self::InvalidSegmentCode { row_index, code } => write!(
                f,
                "packed cable row {row_index} has invalid segment code {code}"
            ),
            Self::HeaderBufferNotEmpty => {
                f.write_str("packed cable header buffer must be empty")
            }
            Self::SectionLengthMismatch => {
                f.write_str("packed cable section lengths do not match kind and row counts")
            }
            Self::PayloadLengthOverflow => {
                f.write_str("packed cable payload length arithmetic overflowed")
            }
            Self::WireValueTooLarge { field, value } => write!(
                f,
                "packed cable {field} value {value} exceeds the u32 wire limit"
            ),
            Self::SectionTooLarge => {
                f.write_str("packed cable UTF-8 ID section exceeds the u32 wire limit")
            }
        }
    }
}

impl std::error::Error for PackedCableIdError {}

/// Fail-closed packed-cable wire validation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedCableWireError(String);

impl std::fmt::Display for PackedCableWireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PackedCableWireError {}

fn wire_error(message: impl Into<String>) -> PackedCableWireError {
    PackedCableWireError(message.into())
}

fn read_wire_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(
        bytes[offset..offset + 2]
            .try_into()
            .expect("validated header"),
    )
}

fn read_wire_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("validated header"),
    )
}

fn read_wire_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(
        bytes[offset..offset + 8]
            .try_into()
            .expect("validated section boundary"),
    )
}

fn read_wire_f32(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("validated section boundary"),
    )
}

fn decode_optional_f32_section(
    bytes: &[u8],
    offset: usize,
    rows: usize,
    label: &'static str,
    require_positive: bool,
) -> Result<Vec<Option<f32>>, PackedCableWireError> {
    let value_bytes = rows
        .checked_mul(4)
        .ok_or_else(|| wire_error(format!("packed-cable {label} value length overflow")))?;
    let bitmap_len = optional_bitmap_len(rows)
        .ok_or_else(|| wire_error(format!("packed-cable {label} bitmap length overflow")))?;
    let bitmap = &bytes[offset + value_bytes..offset + value_bytes + bitmap_len];
    if rows % 8 != 0
        && bitmap.last().is_some_and(|last| {
            let used_mask = (1u16 << (rows % 8)) as u8 - 1;
            *last & !used_mask != 0
        })
    {
        return Err(wire_error(format!(
            "packed-cable {label} presence bitmap has nonzero unused bits"
        )));
    }
    (0..rows)
        .map(|row| {
            let value = read_wire_f32(bytes, offset + row * 4);
            let present = bitmap[row / 8] & (1 << (row % 8)) != 0;
            if present {
                if !value.is_finite() || (require_positive && value <= 0.0) {
                    return Err(wire_error(format!(
                        "packed-cable {label} row {row} has invalid present value {value}"
                    )));
                }
                Ok(Some(value))
            } else if value.to_bits() != 0 {
                Err(wire_error(format!(
                    "packed-cable absent {label} row {row} must use canonical zero value bytes"
                )))
            } else {
                Ok(None)
            }
        })
        .collect()
}

pub fn append_packed_optional_f32_section(
    buffer: &mut Vec<u8>,
    values: &[Option<f32>],
    label: &'static str,
    require_positive: bool,
) -> Result<(), PackedCableIdError> {
    let mut bitmap = vec![
        0u8;
        optional_bitmap_len(values.len())
            .ok_or(PackedCableIdError::PayloadLengthOverflow,)?
    ];
    for (row, value) in values.iter().copied().enumerate() {
        match value {
            Some(value) if value.is_finite() && (!require_positive || value > 0.0) => {
                buffer.extend_from_slice(&value.to_le_bytes());
                bitmap[row / 8] |= 1 << (row % 8);
            }
            Some(value) => {
                return Err(PackedCableIdError::CableContract {
                    cable_id: format!("wire-row-{row}"),
                    mate_key: "wire".into(),
                    reason: format!("{label} has invalid present value {value}"),
                })
            }
            None => buffer.extend_from_slice(&0.0f32.to_le_bytes()),
        }
    }
    buffer.extend_from_slice(&bitmap);
    Ok(())
}

fn aligned_segment_len(num_cables: usize) -> Option<usize> {
    num_cables.checked_add((4 - (num_cables % 4)) % 4)
}

fn optional_bitmap_len(rows: usize) -> Option<usize> {
    rows.checked_add(7).map(|value| value / 8)
}

fn optional_f32_section_len(rows: usize) -> Option<usize> {
    rows.checked_mul(4)?.checked_add(optional_bitmap_len(rows)?)
}

fn validate_wire_index(
    value: u32,
    label: impl std::fmt::Display,
    upper_bound: Option<usize>,
) -> Result<usize, PackedCableWireError> {
    let value = value as usize;
    if let Some(bound) = upper_bound {
        if value >= bound {
            return Err(wire_error(format!(
                "packed-cable {label} index {value} is outside row count {bound}"
            )));
        }
    }
    Ok(value)
}

fn validate_wire_numeric_columns(
    bytes: &[u8],
    header: &PackedCableWireHeader,
) -> Result<(), PackedCableWireError> {
    let offsets = header.section_offsets();
    let connector_stride = if header.kind == PackedCablePayloadKind::Full {
        24
    } else {
        28
    };
    let mut connector_global_ids = HashSet::with_capacity(header.num_connectors);
    for row in 0..header.num_connectors {
        let row_offset = offsets.connectors + row * connector_stride;
        let value_offset = usize::from(header.kind != PackedCablePayloadKind::Full) * 4;
        if value_offset == 4 {
            let global_id = validate_wire_index(
                read_wire_u32(bytes, row_offset),
                format_args!("connector row {row} global"),
                None,
            )?;
            if !connector_global_ids.insert(global_id) {
                return Err(wire_error(format!(
                    "duplicate packed-cable connector global index {global_id}"
                )));
            }
        }
        for axis in 0..3 {
            let coordinate = read_wire_f32(bytes, row_offset + value_offset + axis * 4);
            if !coordinate.is_finite() {
                return Err(wire_error(format!(
                    "packed-cable connector row {row} coordinate {axis} is non-finite"
                )));
            }
        }
        let rack_offset = row_offset + value_offset + 12;
        let parent_type_offset = row_offset + value_offset + 16;
        validate_wire_index(
            read_wire_u32(bytes, rack_offset),
            format_args!("connector row {row} rack"),
            None,
        )?;
        let parent_type = bytes[parent_type_offset];
        if !matches!(parent_type, 0 | 1) {
            return Err(wire_error(format!(
                "packed-cable connector row {row} parent type must be 0 or 1, got {parent_type}"
            )));
        }
        if bytes[parent_type_offset + 1..parent_type_offset + 4]
            .iter()
            .any(|byte| *byte != 0)
        {
            return Err(wire_error(format!(
                "packed-cable connector row {row} reserved bytes must be zero"
            )));
        }
        validate_wire_index(
            read_wire_u32(bytes, row_offset + value_offset + 20),
            format_args!("connector row {row} parent"),
            None,
        )?;
    }

    let cable_stride = if header.kind == PackedCablePayloadKind::ViewportQuery {
        20
    } else {
        16
    };
    let mut cable_global_ids = HashSet::with_capacity(header.num_cables);
    for row in 0..header.num_cables {
        let row_offset = offsets.cables + row * cable_stride;
        let value_offset = usize::from(header.kind == PackedCablePayloadKind::ViewportQuery) * 4;
        if value_offset == 4 {
            let global_id = validate_wire_index(
                read_wire_u32(bytes, row_offset),
                format_args!("cable row {row} global"),
                None,
            )?;
            if !cable_global_ids.insert(global_id) {
                return Err(wire_error(format!(
                    "duplicate packed-cable cable global index {global_id}"
                )));
            }
        }
        let endpoint_bound =
            (header.kind == PackedCablePayloadKind::Full).then_some(header.num_connectors);
        validate_wire_index(
            read_wire_u32(bytes, row_offset + value_offset),
            format_args!("cable row {row} endpoint A"),
            endpoint_bound,
        )?;
        validate_wire_index(
            read_wire_u32(bytes, row_offset + value_offset + 4),
            format_args!("cable row {row} endpoint B"),
            endpoint_bound,
        )?;
        let length_nm = read_wire_u64(bytes, row_offset + value_offset + 8);
        if length_nm == 0 {
            return Err(wire_error(format!(
                "packed-cable cable row {row} length_nm must be positive, got zero"
            )));
        }
    }

    let mut panel_peer_rows = HashSet::with_capacity(header.num_panel_peers);
    for row in 0..header.num_panel_peers {
        let offset = offsets.panel_peers + row * 8;
        let front = read_wire_u32(bytes, offset) as usize;
        let back = read_wire_u32(bytes, offset + 4) as usize;
        if front == back || !panel_peer_rows.insert((front, back)) {
            return Err(wire_error(format!(
                "packed-cable panel-peer row {row} is self-referential or duplicated"
            )));
        }
        if header.kind == PackedCablePayloadKind::Full
            && (front >= header.num_connectors || back >= header.num_connectors)
        {
            return Err(wire_error(format!(
                "packed-cable panel-peer row {row} references a connector outside row count {}",
                header.num_connectors
            )));
        }
        if header.kind == PackedCablePayloadKind::Full {
            let front_parent_type = bytes[offsets.connectors + front * 24 + 16];
            let back_parent_type = bytes[offsets.connectors + back * 24 + 16];
            if front_parent_type != 1 || back_parent_type != 1 {
                return Err(wire_error(format!(
                    "packed-cable panel-peer row {row} must reference two panel connectors"
                )));
            }
        }
    }
    Ok(())
}

/// Exact section byte lengths for a payload shape and row counts.
///
/// Returns `None` when the requested payload cannot be represented without
/// overflowing `usize`.
pub fn packed_cable_section_lengths(
    kind: PackedCablePayloadKind,
    num_connectors: usize,
    num_cables: usize,
    num_panel_peers: usize,
    cable_id_bytes_len: usize,
) -> Option<[usize; 8]> {
    let (connector_stride, cable_stride) = match kind {
        PackedCablePayloadKind::Full => (6 * 4, 2 * 4 + 8),
        PackedCablePayloadKind::HallChunk => (7 * 4, 2 * 4 + 8),
        PackedCablePayloadKind::ViewportQuery => (7 * 4, 3 * 4 + 8),
    };
    Some([
        num_connectors.checked_mul(connector_stride)?,
        num_cables.checked_mul(cable_stride)?,
        num_panel_peers.checked_mul(2 * 4)?,
        aligned_segment_len(num_cables)?,
        optional_f32_section_len(num_cables)?,
        optional_f32_section_len(num_cables)?,
        num_cables.checked_add(1)?.checked_mul(4)?,
        cable_id_bytes_len,
    ])
}

/// Decode and fully validate a packed-cable header and its declared sections.
///
/// Unversioned payloads are intentionally rejected. Callers must not guess a
/// legacy layout from the buffer length.
pub fn decode_packed_cable_wire_header(
    bytes: &[u8],
) -> Result<PackedCableWireHeader, PackedCableWireError> {
    if bytes.len() < PACKED_CABLE_WIRE_HEADER_LEN {
        return Err(wire_error(format!(
            "packed-cable payload is truncated: {} bytes, need at least {} for the header",
            bytes.len(),
            PACKED_CABLE_WIRE_HEADER_LEN
        )));
    }
    if bytes[0..4] != PACKED_CABLE_WIRE_MAGIC {
        return Err(wire_error("packed-cable wire magic is missing or invalid"));
    }
    let version = read_wire_u16(bytes, 4);
    fabric_model::format_id::admit_format(
        "packed-cable wire",
        &version.to_string(),
        &PACKED_CABLE_WIRE_VERSION.to_string(),
    )
    .map_err(wire_error)?;
    let kind = PackedCablePayloadKind::try_from(bytes[6])
        .map_err(|value| wire_error(format!("unknown packed-cable payload kind {value}")))?;
    let flags = bytes[7];
    if flags != PACKED_CABLE_WIRE_FLAGS {
        return Err(wire_error(format!(
            "unsupported packed-cable section flags 0x{flags:02x}; expected 0x{PACKED_CABLE_WIRE_FLAGS:02x}"
        )));
    }
    let header_len = read_wire_u32(bytes, 8) as usize;
    if header_len != PACKED_CABLE_WIRE_HEADER_LEN {
        return Err(wire_error(format!(
            "invalid packed-cable header length {header_len}; expected {PACKED_CABLE_WIRE_HEADER_LEN}"
        )));
    }
    let total_len = read_wire_u32(bytes, 12) as usize;
    if total_len != bytes.len() {
        return Err(wire_error(format!(
            "packed-cable payload length mismatch: header declares {total_len}, received {}",
            bytes.len()
        )));
    }

    let num_connectors = read_wire_u32(bytes, 16) as usize;
    let num_cables = read_wire_u32(bytes, 20) as usize;
    let num_panel_peers = read_wire_u32(bytes, 24) as usize;
    let actual_lengths: [usize; 8] =
        std::array::from_fn(|index| read_wire_u32(bytes, 28 + index * 4) as usize);
    let expected_lengths = packed_cable_section_lengths(
        kind,
        num_connectors,
        num_cables,
        num_panel_peers,
        actual_lengths[7],
    )
    .ok_or_else(|| wire_error("packed-cable section length arithmetic overflow"))?;
    if actual_lengths != expected_lengths {
        return Err(wire_error(format!(
            "packed-cable section lengths {:?} do not match {:?} for {:?}",
            actual_lengths, expected_lengths, kind
        )));
    }

    let header = PackedCableWireHeader {
        kind,
        num_connectors,
        num_cables,
        num_panel_peers,
        connectors_len: actual_lengths[0],
        cables_len: actual_lengths[1],
        panel_peers_len: actual_lengths[2],
        segment_types_len: actual_lengths[3],
        cross_x_len: actual_lengths[4],
        weight_len: actual_lengths[5],
        cable_id_offsets_len: actual_lengths[6],
        cable_id_bytes_len: actual_lengths[7],
    };
    let offsets = header.section_offsets();
    if offsets.end != total_len {
        return Err(wire_error(format!(
            "packed-cable section boundary {} does not match declared total {total_len}",
            offsets.end
        )));
    }
    for (index, &value) in bytes[offsets.segment_types..offsets.segment_types + num_cables]
        .iter()
        .enumerate()
    {
        CableSegmentType::try_from(value).map_err(|invalid| {
            wire_error(format!(
                "invalid packed-cable segment code {invalid} at cable index {index}"
            ))
        })?;
    }
    if bytes[offsets.segment_types + num_cables..offsets.cross_x]
        .iter()
        .any(|&byte| byte != 0)
    {
        return Err(wire_error("packed-cable segment padding must be zero"));
    }
    decode_optional_f32_section(bytes, offsets.cross_x, num_cables, "cross_x", false)?;
    decode_optional_f32_section(bytes, offsets.weight, num_cables, "weight_kg_per_m", true)?;
    validate_wire_numeric_columns(bytes, &header)?;
    let id_offsets = (0..=num_cables)
        .map(|index| read_wire_u32(bytes, offsets.cable_id_offsets + index * 4) as usize)
        .collect::<Vec<_>>();
    if id_offsets.first().copied() != Some(0)
        || id_offsets.last().copied() != Some(header.cable_id_bytes_len)
        || id_offsets.windows(2).any(|window| window[0] > window[1])
    {
        return Err(wire_error(
            "packed-cable ID offsets must be monotonic from zero through the ID byte length",
        ));
    }
    let id_bytes = &bytes[offsets.cable_id_bytes..offsets.end];
    let mut first_by_id = HashMap::with_capacity(num_cables);
    for (index, window) in id_offsets.windows(2).enumerate() {
        let id = std::str::from_utf8(&id_bytes[window[0]..window[1]]).map_err(|error| {
            wire_error(format!(
                "packed-cable ID at row {index} is not valid UTF-8: {error}"
            ))
        })?;
        if id.is_empty() {
            return Err(wire_error(format!(
                "packed-cable ID at row {index} is empty"
            )));
        }
        if let Some(first_index) = first_by_id.insert(id, index) {
            return Err(wire_error(format!(
                "duplicate packed-cable ID '{id}' at rows {first_index} and {index}"
            )));
        }
    }
    Ok(header)
}

/// Decode the exact row-aligned public cable IDs from a previously validated payload.
pub fn decode_packed_cable_ids(
    bytes: &[u8],
    header: &PackedCableWireHeader,
) -> Result<Vec<String>, PackedCableWireError> {
    let validated = decode_packed_cable_wire_header(bytes)?;
    if &validated != header {
        return Err(wire_error(
            "packed-cable ID decode header does not describe this payload",
        ));
    }
    let offsets = validated.section_offsets();
    let id_offsets = (0..=validated.num_cables)
        .map(|index| read_wire_u32(bytes, offsets.cable_id_offsets + index * 4) as usize)
        .collect::<Vec<_>>();
    let id_bytes = &bytes[offsets.cable_id_bytes..offsets.end];
    id_offsets
        .windows(2)
        .enumerate()
        .map(|(index, window)| {
            std::str::from_utf8(&id_bytes[window[0]..window[1]])
                .map(str::to_string)
                .map_err(|error| {
                    wire_error(format!(
                        "packed-cable ID at row {index} is not valid UTF-8: {error}"
                    ))
                })
        })
        .collect()
}

/// Decode the exact optional routing and weight columns from a validated payload.
pub fn decode_packed_cable_optional_columns(
    bytes: &[u8],
    header: &PackedCableWireHeader,
) -> Result<(Vec<Option<f32>>, Vec<Option<f32>>), PackedCableWireError> {
    let validated = decode_packed_cable_wire_header(bytes)?;
    if &validated != header {
        return Err(wire_error(
            "packed-cable optional-column header does not describe this payload",
        ));
    }
    let offsets = validated.section_offsets();
    Ok((
        decode_optional_f32_section(
            bytes,
            offsets.cross_x,
            validated.num_cables,
            "cross_x",
            false,
        )?,
        decode_optional_f32_section(
            bytes,
            offsets.weight,
            validated.num_cables,
            "weight_kg_per_m",
            true,
        )?,
    ))
}

fn checked_wire_u32(value: usize, field: &'static str) -> Result<u32, PackedCableIdError> {
    u32::try_from(value).map_err(|_| PackedCableIdError::WireValueTooLarge { field, value })
}

pub fn packed_cable_payload_len(lengths: &[usize; 8]) -> Result<usize, PackedCableIdError> {
    let sections = lengths
        .iter()
        .try_fold(0usize, |total, length| total.checked_add(*length))
        .ok_or(PackedCableIdError::PayloadLengthOverflow)?;
    let total = PACKED_CABLE_WIRE_HEADER_LEN
        .checked_add(sections)
        .ok_or(PackedCableIdError::PayloadLengthOverflow)?;
    checked_wire_u32(total, "total length")?;
    Ok(total)
}

/// Append the common packed-cable header to an empty output buffer.
///
/// `lengths` must be the result of [`packed_cable_section_lengths`] for the
/// supplied kind and counts.
pub fn write_packed_cable_wire_header(
    buf: &mut Vec<u8>,
    kind: PackedCablePayloadKind,
    counts: [usize; 3],
    lengths: [usize; 8],
) -> Result<(), PackedCableIdError> {
    if !buf.is_empty() {
        return Err(PackedCableIdError::HeaderBufferNotEmpty);
    }
    if Some(lengths)
        != packed_cable_section_lengths(kind, counts[0], counts[1], counts[2], lengths[7])
    {
        return Err(PackedCableIdError::SectionLengthMismatch);
    }
    let total_len = packed_cable_payload_len(&lengths)?;
    const COUNT_FIELDS: [&str; 3] = ["connector count", "cable count", "panel-peer count"];
    const LENGTH_FIELDS: [&str; 8] = [
        "connector section length",
        "cable section length",
        "panel-peer section length",
        "segment section length",
        "cross-x section length",
        "weight section length",
        "cable-ID offset section length",
        "cable-ID byte section length",
    ];
    for (value, field) in counts.iter().zip(COUNT_FIELDS) {
        checked_wire_u32(*value, field)?;
    }
    for (value, field) in lengths.iter().zip(LENGTH_FIELDS) {
        checked_wire_u32(*value, field)?;
    }
    buf.extend_from_slice(&PACKED_CABLE_WIRE_MAGIC);
    buf.extend_from_slice(&PACKED_CABLE_WIRE_VERSION.to_le_bytes());
    buf.push(kind as u8);
    buf.push(PACKED_CABLE_WIRE_FLAGS);
    buf.extend_from_slice(
        &checked_wire_u32(PACKED_CABLE_WIRE_HEADER_LEN, "header length")?.to_le_bytes(),
    );
    buf.extend_from_slice(&checked_wire_u32(total_len, "total length")?.to_le_bytes());
    for count in counts {
        buf.extend_from_slice(&(count as u32).to_le_bytes());
    }
    for length in lengths {
        buf.extend_from_slice(&(length as u32).to_le_bytes());
    }
    Ok(())
}

fn append_segment_codes(
    buf: &mut Vec<u8>,
    codes: &[u8],
    num_cables: usize,
) -> Result<(), PackedCableIdError> {
    ensure_column_count("segment_type", num_cables, codes.len())?;
    for (row_index, &code) in codes.iter().enumerate() {
        CableSegmentType::try_from(code)
            .map_err(|code| PackedCableIdError::InvalidSegmentCode { row_index, code })?;
    }
    buf.extend_from_slice(codes);
    let padding = (4 - (num_cables % 4)) % 4;
    buf.extend(std::iter::repeat(0).take(padding));
    Ok(())
}

/// Validate exact public IDs independently of geometry construction.
pub fn validate_materialized_cable_ids(mv: &MaterializedView) -> Result<(), PackedCableIdError> {
    let mut first_by_id = HashMap::with_capacity(mv.cables.len());
    let mut first_by_mate_key = HashMap::with_capacity(mv.cables.len());
    for (index, cable) in mv.cables.iter().enumerate() {
        if cable.id.is_empty() {
            return Err(PackedCableIdError::Empty { row_index: index });
        }
        if let Some(first_index) = first_by_id.insert(cable.id.as_str(), index) {
            return Err(PackedCableIdError::Duplicate {
                cable_id: cable.id.clone(),
                first_index,
                duplicate_index: index,
            });
        }
        if let Some(first_index) = first_by_mate_key.insert(cable.mate_key.as_str(), index) {
            return Err(PackedCableIdError::DuplicateMateKey {
                mate_key: cable.mate_key.clone(),
                first_index,
                duplicate_index: index,
            });
        }
    }
    Ok(())
}

pub(crate) fn cable_id_section_lengths(
    cable_ids: &[String],
) -> Result<(usize, usize), PackedCableIdError> {
    let mut first_by_id = HashMap::with_capacity(cable_ids.len());
    let mut byte_len = 0usize;
    for (index, cable_id) in cable_ids.iter().enumerate() {
        if cable_id.is_empty() {
            return Err(PackedCableIdError::Empty { row_index: index });
        }
        if let Some(first_index) = first_by_id.insert(cable_id.as_str(), index) {
            return Err(PackedCableIdError::Duplicate {
                cable_id: cable_id.clone(),
                first_index,
                duplicate_index: index,
            });
        }
        byte_len = byte_len
            .checked_add(cable_id.len())
            .ok_or(PackedCableIdError::SectionTooLarge)?;
    }
    let offsets_len = cable_ids
        .len()
        .checked_add(1)
        .and_then(|count| count.checked_mul(4))
        .ok_or(PackedCableIdError::SectionTooLarge)?;
    if byte_len > u32::MAX as usize || offsets_len > u32::MAX as usize {
        return Err(PackedCableIdError::SectionTooLarge);
    }
    Ok((offsets_len, byte_len))
}

pub fn append_packed_cable_id_sections(
    buf: &mut Vec<u8>,
    cable_ids: &[String],
) -> Result<(), PackedCableIdError> {
    cable_id_section_lengths(cable_ids)?;
    let mut offset = 0u32;
    buf.extend_from_slice(&offset.to_le_bytes());
    for cable_id in cable_ids {
        offset = offset
            .checked_add(
                u32::try_from(cable_id.len()).map_err(|_| PackedCableIdError::SectionTooLarge)?,
            )
            .ok_or(PackedCableIdError::SectionTooLarge)?;
        buf.extend_from_slice(&offset.to_le_bytes());
    }
    for cable_id in cable_ids {
        buf.extend_from_slice(cable_id.as_bytes());
    }
    Ok(())
}

// ─── Detail Response ─────────────────────────────────────────────

/// Full metadata for a single entity, returned on click.
#[derive(Serialize)]
pub struct EntityDetail {
    pub entity_type: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rack_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_ports: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connector_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub positions: Option<u32>,
    /// For panels: exact back-face position count (RT-ARCH-112).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub back_positions: Option<u32>,
    /// For panels: exact effective front-face connector type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub front_connector_type: Option<String>,
    /// For panels: exact effective back-face connector type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub back_connector_type: Option<String>,
    /// For cables: connector_a ID string
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connector_a: Option<String>,
    /// For cables: connector_b ID string
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connector_b: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cable_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bind_port: Option<String>,
}

// ─── Build Maps ──────────────────────────────────────────────────

/// Index maps built during packed base construction, needed for cables.
pub struct PackedMaps {
    /// rack_id → rack array index
    pub(crate) rack_id_to_idx: HashMap<String, usize>,
    /// device_path → device array index
    pub(crate) device_path_to_idx: HashMap<String, usize>,
    /// panel_id → panel array index
    pub(crate) panel_id_to_idx: HashMap<String, usize>,
    /// Exact row identity and X coordinate aligned to packed rack indices.
    pub(crate) rack_routing: Vec<PackedRackRouting>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PackedBaseError {
    InvalidRackPlacement {
        reason: String,
    },
    DuplicateIdentity {
        entity_kind: &'static str,
        id: String,
    },
    MissingRackOwner {
        entity_kind: &'static str,
        id: String,
        rack_id: Option<String>,
    },
    NonFiniteCoordinate {
        entity_kind: &'static str,
        id: String,
        field: &'static str,
        value: f64,
    },
    ProjectionCountMismatch {
        entity_kind: &'static str,
        expected: usize,
        actual: usize,
    },
    ProjectionMismatch {
        entity_kind: &'static str,
        id: String,
        field: &'static str,
    },
}

impl std::fmt::Display for PackedBaseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRackPlacement { reason } => write!(formatter, "invalid packed rack placement: {reason}"),
            Self::DuplicateIdentity { entity_kind, id } => {
                write!(formatter, "duplicate packed {entity_kind} identity '{id}'")
            }
            Self::MissingRackOwner {
                entity_kind,
                id,
                rack_id,
            } => write!(
                formatter,
                "packed {entity_kind} '{id}' has no exact rack owner{}",
                match rack_id {
                    Some(rack) => format!(" matching '{rack}'"),
                    None => String::new(),
                }
            ),
            Self::NonFiniteCoordinate {
                entity_kind,
                id,
                field,
                value,
            } => write!(
                formatter,
                "packed {entity_kind} '{id}' has non-finite {field} coordinate {value}"
            ),
            Self::ProjectionCountMismatch {
                entity_kind,
                expected,
                actual,
            } => write!(
                formatter,
                "packed {entity_kind} projection has {actual} rows, expected {expected} from the materialized source"
            ),
            Self::ProjectionMismatch {
                entity_kind,
                id,
                field,
            } => write!(
                formatter,
                "packed {entity_kind} '{id}' {field} does not correspond to the materialized source"
            ),
        }
    }
}

impl std::error::Error for PackedBaseError {}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PackedRackRouting {
    /// Physical materialized X only; presentation diagram coordinates are excluded.
    pub x: Option<f32>,
    pub hall_id: Option<String>,
    pub row: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PackedConnectorOwner {
    pub inventory_index: usize,
    pub unplaced: bool,
    pub rack_idx: Option<usize>,
    pub parent_type: u8,
    pub parent_idx: Option<usize>,
    pub internal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnerEvidence {
    Known(PackedConnectorOwner),
    Ambiguous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnerLookup {
    Missing,
    Known(PackedConnectorOwner),
    Ambiguous,
}

/// Exact ownership evidence for packed connectors. Keys are authored IDs and
/// graph-port paths; dotted spelling and geometric proximity are never read.
pub(crate) struct ExactConnectorOwners<'a> {
    panels: HashMap<&'a str, OwnerEvidence>,
    parents: HashMap<&'a str, OwnerEvidence>,
    ports: HashMap<&'a str, OwnerEvidence>,
    /// Fabric terminals by vertex path, which a cable can end on as it ends on a port
    /// (RT-ARCH-803). The owner is the device that carries the terminal, else a part with no
    /// placement of its own.
    terminals: HashMap<String, OwnerEvidence>,
}

fn insert_exact_owner<K: std::hash::Hash + Eq>(
    owners: &mut HashMap<K, OwnerEvidence>,
    key: K,
    owner: PackedConnectorOwner,
) {
    owners
        .entry(key)
        .and_modify(|existing| {
            if *existing != OwnerEvidence::Known(owner) {
                *existing = OwnerEvidence::Ambiguous;
            }
        })
        .or_insert(OwnerEvidence::Known(owner));
}

fn lookup_owner(owners: &HashMap<&str, OwnerEvidence>, key: Option<&str>) -> OwnerLookup {
    let Some(key) = key else {
        return OwnerLookup::Missing;
    };
    match owners.get(key) {
        Some(OwnerEvidence::Known(owner)) => OwnerLookup::Known(*owner),
        Some(OwnerEvidence::Ambiguous) => OwnerLookup::Ambiguous,
        None => OwnerLookup::Missing,
    }
}

impl<'a> ExactConnectorOwners<'a> {
    pub(crate) fn new(mv: &'a MaterializedView, maps: &PackedMaps) -> Self {
        let mut panels = HashMap::with_capacity(mv.panels.len());
        let mut parents =
            HashMap::with_capacity(mv.devices.len() + mv.panels.len() + mv.transceivers.len());
        let mut ports = HashMap::new();
        let mut devices = HashMap::with_capacity(mv.devices.len());

        for (inventory_index, device) in mv.devices.iter().enumerate() {
            let owner = PackedConnectorOwner {
                inventory_index,
                unplaced: device.rack_id.is_none(),
                rack_idx: device
                    .rack_id
                    .as_ref()
                    .and_then(|rack_id| maps.rack_id_to_idx.get(rack_id).copied()),
                parent_type: 0,
                parent_idx: maps.device_path_to_idx.get(&device.path).copied(),
                internal: matches!(
                    device.node_kind,
                    fabric_model::schema::NodeKind::Gpu | fabric_model::schema::NodeKind::NvSwitch
                ),
            };
            insert_exact_owner(&mut devices, device.path.as_str(), owner);
            insert_exact_owner(&mut parents, device.path.as_str(), owner);
            for port in device.all_ports() {
                insert_exact_owner(&mut ports, port.path.as_str(), owner);
            }
        }

        for (inventory_index, panel) in mv.panels.iter().enumerate() {
            let rack_idx = maps.rack_id_to_idx.get(&panel.rack_id).copied();
            let panel_idx = maps.panel_id_to_idx.get(&panel.id).copied();
            let owner = PackedConnectorOwner {
                inventory_index,
                unplaced: panel.position_3d.is_none(),
                rack_idx,
                parent_type: 1,
                parent_idx: panel_idx,
                internal: false,
            };
            insert_exact_owner(&mut panels, panel.id.as_str(), owner);
            insert_exact_owner(&mut parents, panel.id.as_str(), owner);
            for port in panel.ports_front.iter().chain(&panel.ports_back) {
                insert_exact_owner(&mut ports, port.as_str(), owner);
            }
        }

        for transceiver in &mv.transceivers {
            let Some(device_path) = transceiver.device_path.as_deref() else {
                continue;
            };
            let Some(OwnerEvidence::Known(owner)) = devices.get(device_path).copied() else {
                continue;
            };
            insert_exact_owner(&mut parents, transceiver.id.as_str(), owner);
            insert_exact_owner(&mut ports, transceiver.bind_port.as_str(), owner);
            for port in transceiver.connector_lane_ports.iter().flatten() {
                insert_exact_owner(&mut ports, port.as_str(), owner);
            }
        }

        // A terminal is owned by the part that carries it. When that part is a device, the
        // terminal is where the device's own ports are; any other part (a UPS, a PDU, a rack,
        // a board, a package, a die) has no placement in the scene, so its cables end unplaced.
        let mut terminals = HashMap::new();
        if let Some(topology) = &mv.internal_topology {
            if let Ok(hierarchy) =
                fabric_model::types::GraphHierarchyIndex::build(&topology.hierarchy)
            {
                if let Ok(owners) = topology.fabric_terminal_owners(&hierarchy) {
                    for (path, owner_path) in owners {
                        let owner = match devices.get(owner_path) {
                            Some(OwnerEvidence::Known(device)) => *device,
                            _ => PackedConnectorOwner {
                                inventory_index: 0,
                                unplaced: true,
                                rack_idx: None,
                                parent_type: 0,
                                parent_idx: None,
                                internal: false,
                            },
                        };
                        insert_exact_owner(&mut terminals, path, owner);
                    }
                }
            }
        }

        Self {
            panels,
            parents,
            ports,
            terminals,
        }
    }

    pub(crate) fn resolve(
        &self,
        connector: &ConnectorDef,
    ) -> Result<PackedConnectorOwner, PackedCableIdError> {
        self.resolve_parts(
            &connector.id,
            connector.parent.as_deref(),
            connector.bind_port.as_deref(),
        )
    }

    /// Resolve exact owner evidence from a connector's identity, authored
    /// parent, and exact bind port. Shared by packed output and the native
    /// rack-ownership projection so both read one ownership relation.
    pub(crate) fn resolve_parts(
        &self,
        id: &fabric_model::connector_id::ConnectorId,
        parent: Option<&str>,
        bind_port: Option<&str>,
    ) -> Result<PackedConnectorOwner, PackedCableIdError> {
        let connector_id = id.to_string();
        let error = |failure| PackedCableIdError::ConnectorOwner {
            connector_id: connector_id.clone(),
            failure,
        };
        if let fabric_model::connector_id::ConnectorId::PanelFace(face) = id {
            return match lookup_owner(&self.panels, Some(face.panel_path.as_str())) {
                OwnerLookup::Known(owner) => Ok(owner),
                OwnerLookup::Missing => Err(error(ConnectorOwnerFailure::Missing)),
                OwnerLookup::Ambiguous => Err(error(ConnectorOwnerFailure::Ambiguous {
                    evidence: "panel",
                })),
            };
        }

        let from_parent = lookup_owner(&self.parents, parent);
        let from_port = match (lookup_owner(&self.ports, bind_port), bind_port) {
            (OwnerLookup::Missing, Some(port)) => match self.terminals.get(port) {
                Some(OwnerEvidence::Known(owner)) => OwnerLookup::Known(*owner),
                Some(OwnerEvidence::Ambiguous) => OwnerLookup::Ambiguous,
                None => OwnerLookup::Missing,
            },
            (found, _) => found,
        };
        match (from_parent, from_port) {
            (OwnerLookup::Ambiguous, _) => Err(error(ConnectorOwnerFailure::Ambiguous {
                evidence: "parent",
            })),
            (_, OwnerLookup::Ambiguous) => Err(error(ConnectorOwnerFailure::Ambiguous {
                evidence: "bind-port",
            })),
            (OwnerLookup::Known(parent), OwnerLookup::Known(port)) if parent != port => {
                Err(error(ConnectorOwnerFailure::Conflicting))
            }
            (OwnerLookup::Known(owner), _) | (_, OwnerLookup::Known(owner)) => Ok(owner),
            (OwnerLookup::Missing, OwnerLookup::Missing) => {
                Err(error(ConnectorOwnerFailure::Missing))
            }
        }
    }
}

/// Exact materialized rack ownership of one connector (RT-ARCH-103).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorRackOwnership {
    /// Owned by the rack at this index of `MaterializedView::racks`.
    Rack(usize),
    /// Exactly owned by a device the materialized contract leaves unplaced.
    UnplacedOwner,
    /// No owner evidence. Permitted only for uncabled structural connectors.
    Unowned,
}

/// The rack that carries each fabric terminal of the view, by its vertex path: the rack of
/// its owner, which is `None` when no rack carries it.
fn terminal_racks(
    mv: &MaterializedView,
) -> Result<HashMap<String, Option<&str>>, PackedCableIdError> {
    let Some(topology) = &mv.internal_topology else {
        return Ok(HashMap::new());
    };
    // The internal topology was admitted with this hierarchy; a failure here is a corrupt view.
    let failure = |_: String| PackedCableIdError::ConnectorOwner {
        connector_id: String::new(),
        failure: ConnectorOwnerFailure::Ambiguous {
            evidence: "fabric terminal ownership",
        },
    };
    let hierarchy =
        fabric_model::types::GraphHierarchyIndex::build(&topology.hierarchy).map_err(failure)?;
    let mut racks = HashMap::new();
    for (path, owner) in topology
        .fabric_terminal_owners(&hierarchy)
        .map_err(failure)?
    {
        let rack = fabric_model::cable_naming::owner_rack(&hierarchy, owner).map_err(failure)?;
        racks.insert(path, rack);
    }
    Ok(racks)
}

/// Project every materialized connector onto exactly one rack ordinal using
/// the same exact owner relation as packed output: typed panel-face identity
/// to its panel, otherwise authored parent and exact device/panel/transceiver
/// port paths. No path is split, truncated, or prefix-matched.
///
/// Ambiguous or contradictory evidence fails for every connector. Missing
/// evidence, an unknown rack, or a cable endpoint without a connector record
/// fails for any connector that a materialized cable uses; only uncabled
/// structural connectors may remain `Unowned`.
pub fn materialized_connector_rack_ownership(
    mv: &MaterializedView,
) -> Result<Vec<ConnectorRackOwnership>, PackedCableIdError> {
    let mut rack_ordinals: HashMap<&str, usize> = HashMap::with_capacity(mv.racks.len());
    for (ordinal, rack) in mv.racks.iter().enumerate() {
        if rack_ordinals.insert(rack.id.as_str(), ordinal).is_some() {
            return Err(PackedCableIdError::ConnectorOwner {
                connector_id: String::new(),
                failure: ConnectorOwnerFailure::Ambiguous {
                    evidence: "duplicate materialized rack identity",
                },
            });
        }
    }
    let mut connector_ordinals: HashMap<&fabric_model::connector_id::ConnectorId, usize> =
        HashMap::with_capacity(mv.connectors.len());
    for (ordinal, connector) in mv.connectors.iter().enumerate() {
        if let Some(first_index) = connector_ordinals.insert(&connector.id, ordinal) {
            return Err(PackedCableIdError::DuplicateConnectorId {
                connector_id: connector.id.to_string(),
                first_index,
                duplicate_index: ordinal,
            });
        }
    }
    let mut cabled = vec![false; mv.connectors.len()];
    for cable in &mv.cables {
        for endpoint in [&cable.connector_a, &cable.connector_b] {
            let ordinal = connector_ordinals.get(endpoint).copied().ok_or_else(|| {
                PackedCableIdError::CableContract {
                    cable_id: cable.id.clone(),
                    mate_key: cable.mate_key.clone(),
                    reason: format!("endpoint '{endpoint}' has no materialized connector record"),
                }
            })?;
            cabled[ordinal] = true;
        }
    }

    let unindexed = PackedMaps {
        rack_id_to_idx: HashMap::new(),
        device_path_to_idx: HashMap::new(),
        panel_id_to_idx: HashMap::new(),
        rack_routing: Vec::new(),
    };
    let owners = ExactConnectorOwners::new(mv, &unindexed);
    // A connector bound to a fabric terminal (a UPS, a PDU, a power inlet, a board, a package, a
    // die) is in the rack that carries the terminal's owner, as a device port is in its
    // device's rack: the same rule, the shared `owner_rack` (RT-ARCH-803).
    let terminal_racks = terminal_racks(mv)?;
    let rack_of = |connector_id: &fabric_model::connector_id::ConnectorId,
                   rack_id: &str|
     -> Result<ConnectorRackOwnership, PackedCableIdError> {
        rack_ordinals
            .get(rack_id)
            .map(|&ordinal| ConnectorRackOwnership::Rack(ordinal))
            .ok_or_else(|| PackedCableIdError::ConnectorOwner {
                connector_id: connector_id.to_string(),
                failure: ConnectorOwnerFailure::UnknownRack {
                    rack_id: rack_id.to_owned(),
                },
            })
    };
    mv.connectors
        .iter()
        .zip(&cabled)
        .map(|(connector, &cabled)| {
            if let Some(rack) = connector
                .bind_port
                .as_deref()
                .and_then(|port| terminal_racks.get(port))
            {
                return match rack {
                    Some(rack_id) => rack_of(&connector.id, rack_id),
                    None => Ok(ConnectorRackOwnership::UnplacedOwner),
                };
            }
            match owners.resolve_parts(
                &connector.id,
                connector.parent.as_deref(),
                connector.bind_port.as_deref(),
            ) {
                Ok(owner) if owner.parent_type == 1 => {
                    rack_of(&connector.id, &mv.panels[owner.inventory_index].rack_id)
                }
                Ok(owner) => match mv.devices[owner.inventory_index].rack_id.as_deref() {
                    Some(rack_id) => rack_of(&connector.id, rack_id),
                    None => Ok(ConnectorRackOwnership::UnplacedOwner),
                },
                Err(PackedCableIdError::ConnectorOwner {
                    failure: ConnectorOwnerFailure::Missing,
                    ..
                }) if !cabled => Ok(ConnectorRackOwnership::Unowned),
                Err(error) => Err(error),
            }
        })
        .collect()
}

fn is_packed_visible_connector(
    id: &fabric_model::connector_id::ConnectorId,
    parent: Option<&str>,
    bind_port: Option<&str>,
    position: Option<fabric_model::PositionDef>,
    owners: &ExactConnectorOwners<'_>,
    external_ends: &HashSet<&fabric_model::connector_id::ConnectorId>,
) -> bool {
    if position.is_none() {
        return false;
    }
    let Ok(owner) = owners.resolve_parts(id, parent, bind_port) else {
        return false;
    };
    let internal = owner.internal && !external_ends.contains(id);
    !internal && !owner.unplaced && owner.rack_idx.is_some() && owner.parent_idx.is_some()
}

/// Count positioned, placed, non-internal connectors and cables from MvConnectors or ConnectorDefs.
/// This is the expensive counting path — avoid calling when ConnectorColumns is available.
fn count_connectors_and_cables(
    mv: &MaterializedView,
    connector_defs: &[ConnectorDef],
    owners: &ExactConnectorOwners<'_>,
    external_ends: &HashSet<&fabric_model::connector_id::ConnectorId>,
) -> (usize, usize) {
    if !mv.connectors.is_empty() {
        let positioned_ids: HashSet<&fabric_model::connector_id::ConnectorId> = mv
            .connectors
            .iter()
            .filter(|c| {
                is_packed_visible_connector(
                    &c.id,
                    c.parent.as_deref(),
                    c.bind_port.as_deref(),
                    c.position,
                    owners,
                    external_ends,
                )
            })
            .map(|c| &c.id)
            .collect();
        let cable_ct = mv
            .cables
            .iter()
            .filter(|cab| {
                positioned_ids.contains(&cab.connector_a)
                    && positioned_ids.contains(&cab.connector_b)
            })
            .count();
        (positioned_ids.len(), cable_ct)
    } else if !connector_defs.is_empty() {
        let positioned_ids: HashSet<&fabric_model::connector_id::ConnectorId> = connector_defs
            .iter()
            .filter(|c| {
                is_packed_visible_connector(
                    &c.id,
                    c.parent.as_deref(),
                    c.bind_port.as_deref(),
                    c.position,
                    owners,
                    external_ends,
                )
            })
            .map(|c| &c.id)
            .collect();
        let mut mate_groups: HashMap<&str, [Option<&fabric_model::connector_id::ConnectorId>; 2]> =
            HashMap::with_capacity(connector_defs.len() / 2);
        for c in connector_defs {
            if let Some(ref key) = c.mate_key {
                let entry = mate_groups.entry(key.as_str()).or_insert([None, None]);
                if entry[0].is_none() {
                    entry[0] = Some(&c.id);
                } else {
                    entry[1] = Some(&c.id);
                }
            }
        }
        let cable_ct = mate_groups
            .values()
            .filter(|pair| match (pair[0], pair[1]) {
                (Some(a), Some(b)) => positioned_ids.contains(a) && positioned_ids.contains(b),
                _ => false,
            })
            .count();
        (positioned_ids.len(), cable_ct)
    } else {
        (0, 0)
    }
}

/// Build the packed base response from a MaterializedView.
///
/// Returns the packed data and the index maps needed for cable building.
pub fn build_packed_base(
    mv: &MaterializedView,
) -> Result<(PackedBase, PackedMaps), PackedBaseError> {
    let layout = compute_layout(mv);
    build_packed_base_with_layout(mv, &layout)
}

/// Build the packed base from a MaterializedView and a pre-computed layout.
///
/// Use this when the layout has already been computed (e.g., cached from from_fabric)
/// to avoid redundant computation.
///
/// `connector_defs` provides the source ConnectorDefs for cable counting when
/// `mv.connectors` is empty (skip_connectors mode). Pass `&[]` to use mv.connectors.
pub fn build_packed_base_with_layout(
    mv: &MaterializedView,
    layout: &LayoutResponse,
) -> Result<(PackedBase, PackedMaps), PackedBaseError> {
    build_packed_base_with_layout_and_connectors(mv, layout, &[], None)
}

fn require_finite(
    entity_kind: &'static str,
    id: &str,
    field: &'static str,
    value: f64,
) -> Result<(), PackedBaseError> {
    if value.is_finite() && (value as f32).is_finite() {
        Ok(())
    } else {
        Err(PackedBaseError::NonFiniteCoordinate {
            entity_kind,
            id: id.to_string(),
            field,
            value,
        })
    }
}

/// Validate all identities, ownership, and coordinates consumed by packed base output.
pub fn validate_packed_base_layout(layout: &LayoutResponse) -> Result<(), PackedBaseError> {
    let mut rack_ids = HashSet::with_capacity(layout.racks.len());
    for rack in &layout.racks {
        if !rack_ids.insert(rack.id.as_str()) {
            return Err(PackedBaseError::DuplicateIdentity {
                entity_kind: "rack",
                id: rack.id.clone(),
            });
        }
        for (field, value) in [
            ("x", rack.x),
            ("y", rack.y),
            ("z", rack.z),
            ("width", rack.width),
            ("height", rack.height),
            ("depth", rack.depth),
        ] {
            require_finite("rack", &rack.id, field, value)?;
        }
    }

    let mut device_ids = HashSet::with_capacity(layout.devices.len());
    for device in &layout.devices {
        if !device_ids.insert(device.path.as_str()) {
            return Err(PackedBaseError::DuplicateIdentity {
                entity_kind: "device",
                id: device.path.clone(),
            });
        }
        if !device
            .rack_id
            .as_deref()
            .is_some_and(|rack_id| rack_ids.contains(rack_id))
        {
            return Err(PackedBaseError::MissingRackOwner {
                entity_kind: "device",
                id: device.path.clone(),
                rack_id: device.rack_id.clone(),
            });
        }
        for (field, value) in [("x", device.x), ("y", device.y), ("z", device.z)] {
            require_finite("device", &device.path, field, value)?;
        }
    }

    for device in &layout.unplaced_devices {
        if !device_ids.insert(device.path.as_str()) {
            return Err(PackedBaseError::DuplicateIdentity {
                entity_kind: "device",
                id: device.path.clone(),
            });
        }
    }

    let mut passive_ids = HashSet::new();
    for item in &layout.rack_equipment {
        if !passive_ids.insert(item.path.as_str()) || device_ids.contains(item.path.as_str()) {
            return Err(PackedBaseError::DuplicateIdentity {
                entity_kind: "rack_equipment",
                id: item.path.clone(),
            });
        }
        if !rack_ids.contains(item.rack_id.as_str()) {
            return Err(PackedBaseError::MissingRackOwner {
                entity_kind: "rack_equipment",
                id: item.path.clone(),
                rack_id: Some(item.rack_id.clone()),
            });
        }
        for (field, value) in [("x", item.x), ("y", item.y), ("z", item.z)] {
            require_finite("rack_equipment", &item.path, field, value)?;
        }
    }

    let mut panel_ids = HashSet::with_capacity(layout.panels.len());
    for panel in &layout.panels {
        if !panel_ids.insert(panel.id.as_str()) {
            return Err(PackedBaseError::DuplicateIdentity {
                entity_kind: "panel",
                id: panel.id.clone(),
            });
        }
        if !rack_ids.contains(panel.rack_id.as_str()) {
            return Err(PackedBaseError::MissingRackOwner {
                entity_kind: "panel",
                id: panel.id.clone(),
                rack_id: Some(panel.rack_id.clone()),
            });
        }
        for (field, value) in [("x", panel.x), ("y", panel.y), ("z", panel.z)] {
            require_finite("panel", &panel.id, field, value)?;
        }
    }
    Ok(())
}

fn projection_mismatch(
    entity_kind: &'static str,
    id: &str,
    field: &'static str,
) -> PackedBaseError {
    PackedBaseError::ProjectionMismatch {
        entity_kind,
        id: id.to_string(),
        field,
    }
}

fn exact_layout_coordinate(source: f64, rendered: f64) -> bool {
    source.to_bits() == rendered.to_bits()
}

/// Bind authority-bearing layout fields to the materialized source.
///
/// Layout dimensions remain presentation data. Identity, ownership, physical
/// row/Hall membership, and source coordinates feed packed routing/indexing
/// and therefore must be exact source projections, never caller mutations.
pub fn validate_packed_layout_correspondence(
    mv: &MaterializedView,
    layout: &LayoutResponse,
) -> Result<(), PackedBaseError> {
    fabric_model::materialized::validate_materialized_rack_placements(mv).map_err(|error| {
        PackedBaseError::InvalidRackPlacement {
            reason: error.to_string(),
        }
    })?;
    // Missing display coordinates do not excuse an invalid authored owner.
    let source_rack_ids: HashSet<_> = mv.racks.iter().map(|r| r.id.as_str()).collect();
    for device in &mv.devices {
        if let Some(rack_id) = &device.rack_id {
            if !source_rack_ids.contains(rack_id.as_str()) {
                return Err(PackedBaseError::MissingRackOwner {
                    entity_kind: "device",
                    id: device.path.clone(),
                    rack_id: Some(rack_id.clone()),
                });
            }
        }
    }
    for panel in &mv.panels {
        if panel.height_u == Some(0) {
            return Err(projection_mismatch("panel", &panel.id, "height_u"));
        }
        if !source_rack_ids.contains(panel.rack_id.as_str()) {
            return Err(PackedBaseError::MissingRackOwner {
                entity_kind: "panel",
                id: panel.id.clone(),
                rack_id: Some(panel.rack_id.clone()),
            });
        }
    }
    let expected_rack_count = mv.racks.len();
    if layout.racks.len() != expected_rack_count {
        return Err(PackedBaseError::ProjectionCountMismatch {
            entity_kind: "rack",
            expected: expected_rack_count,
            actual: layout.racks.len(),
        });
    }
    for ((source, rendered), position) in mv
        .racks
        .iter()
        .zip(&layout.racks)
        .zip(crate::layout::rack_display_positions(mv))
    {
        let kind_matches = if source.position_3d.is_none() {
            rendered.position_kind == crate::layout::PositionKind::Diagram
        } else {
            rendered.position_kind != crate::layout::PositionKind::Diagram
        };
        for (field, matches) in [
            ("identity/order", rendered.id == source.id),
            ("hall_id", rendered.hall_id == source.hall_id),
            ("row", rendered.row == source.row),
            ("position", rendered.position == source.position),
            ("rack_type", rendered.rack_type == source.rack_type),
            ("position_kind", kind_matches),
            ("x", exact_layout_coordinate(rendered.x, position.x)),
            ("y", exact_layout_coordinate(rendered.y, position.y)),
            ("z", exact_layout_coordinate(rendered.z, position.z)),
        ] {
            if !matches {
                return Err(projection_mismatch("rack", &source.id, field));
            }
        }
    }

    let expected_unplaced: Vec<_> = mv
        .devices
        .iter()
        .filter(|device| {
            device.rack_id.is_none() && device.node_kind != fabric_model::schema::NodeKind::Gpu
        })
        .map(|device| crate::layout::UnplacedDeviceLayout {
            path: device.path.clone(),
            name: device.name.clone(),
            device_type: device.device_type.clone(),
            node_kind: device.node_kind.clone(),
            num_ports: device.num_ports,
        })
        .collect();
    if expected_unplaced != layout.unplaced_devices {
        return Err(projection_mismatch(
            "unplaced devices",
            "inventory",
            "exact identity and facts",
        ));
    }

    let (device_positions, panel_positions, passive_positions) =
        crate::layout::equipment_display_positions(mv);
    let expected_passive = crate::layout::passive_layout(mv, &passive_positions);
    if serde_json::to_value(&expected_passive).expect("serializable passive layout")
        != serde_json::to_value(&layout.rack_equipment).expect("serializable passive layout")
    {
        return Err(projection_mismatch(
            "rack_equipment",
            "inventory",
            "exact passive facts and presentation envelope",
        ));
    }
    let expected_device_count = mv
        .devices
        .iter()
        .filter(|device| {
            device.height_u.is_some()
                && device.rack_id.is_some()
                && !matches!(device.node_kind, fabric_model::schema::NodeKind::Gpu)
        })
        .count();
    if layout.devices.len() != expected_device_count {
        return Err(PackedBaseError::ProjectionCountMismatch {
            entity_kind: "device",
            expected: expected_device_count,
            actual: layout.devices.len(),
        });
    }
    for ((source, position), rendered) in mv
        .devices
        .iter()
        .zip(&device_positions)
        .filter(|(device, _)| {
            device.height_u.is_some()
                && device.rack_id.is_some()
                && !matches!(device.node_kind, fabric_model::schema::NodeKind::Gpu)
        })
        .zip(&layout.devices)
    {
        let position =
            position.expect("rack-owned device with known height has a display position");
        let kind_matches = (source.position.is_none())
            == (rendered.position_kind == crate::layout::PositionKind::Diagram);
        for (field, matches) in [
            ("identity/order", rendered.path == source.path),
            ("name", rendered.name == source.name),
            ("device_type", rendered.device_type == source.device_type),
            ("node_kind", rendered.node_kind == source.node_kind),
            ("tier", rendered.tier == source.tier),
            ("rack_id", rendered.rack_id == source.rack_id),
            ("num_ports", rendered.num_ports == source.num_ports),
            ("height_u", Some(rendered.height_u) == source.height_u),
            ("position_kind", kind_matches),
            ("x", exact_layout_coordinate(rendered.x, position.x)),
            ("y", exact_layout_coordinate(rendered.y, position.y)),
            ("z", exact_layout_coordinate(rendered.z, position.z)),
        ] {
            if !matches {
                return Err(projection_mismatch("device", &source.path, field));
            }
        }
    }

    let expected_panel_count = mv.panels.len();
    if layout.panels.len() != expected_panel_count {
        return Err(PackedBaseError::ProjectionCountMismatch {
            entity_kind: "panel",
            expected: expected_panel_count,
            actual: layout.panels.len(),
        });
    }
    for ((source, position), rendered) in mv.panels.iter().zip(&panel_positions).zip(&layout.panels)
    {
        let kind_matches = (source.position_3d.is_none())
            == (rendered.position_kind == crate::layout::PositionKind::Diagram);
        for (field, matches) in [
            ("identity/order", rendered.id == source.id),
            ("rack_id", rendered.rack_id == source.rack_id),
            ("positions", rendered.positions == source.positions),
            (
                "back_positions",
                rendered.back_positions == source.back_positions.unwrap_or(source.positions),
            ),
            (
                "connector_type",
                rendered.connector_type == source.connector_type,
            ),
            (
                "front_connector_type",
                rendered.front_connector_type == source.side_profile_label(true),
            ),
            (
                "back_connector_type",
                rendered.back_connector_type == source.side_profile_label(false),
            ),
            ("panel_type", rendered.panel_type == source.panel_type),
            (
                "height_u",
                Some(rendered.height_u) == source.rack_height_u(&mv.rack_equipment),
            ),
            ("position_kind", kind_matches),
            ("x", exact_layout_coordinate(rendered.x, position.x)),
            ("y", exact_layout_coordinate(rendered.y, position.y)),
            ("z", exact_layout_coordinate(rendered.z, position.z)),
        ] {
            if !matches {
                return Err(projection_mismatch("panel", &source.id, field));
            }
        }
    }
    Ok(())
}

/// Build the packed base, using `connector_defs` for cable counting if mv.connectors is empty.
///
/// When `precomputed_counts` is `Some((connector_count, cable_count))`, skip the expensive
/// counting loop (useful when ConnectorColumns has already computed these).
pub fn build_packed_base_with_layout_and_connectors(
    mv: &MaterializedView,
    layout: &LayoutResponse,
    connector_defs: &[ConnectorDef],
    precomputed_counts: Option<(usize, usize)>,
) -> Result<(PackedBase, PackedMaps), PackedBaseError> {
    let t0 = std::time::Instant::now();

    validate_packed_base_layout(layout)?;
    validate_packed_layout_correspondence(mv, layout)?;

    // Build rack_id → rack_idx map
    let mut rack_id_to_idx: HashMap<String, usize> = HashMap::with_capacity(layout.racks.len());
    let mut rack_ids = Vec::with_capacity(layout.racks.len());

    // Intern row names
    let mut row_intern: HashMap<String, usize> = HashMap::new();
    let mut rows: Vec<String> = Vec::new();
    let mut hall_intern: HashMap<String, usize> = HashMap::new();
    let mut hall_names: Vec<String> = Vec::new();
    let mut halls: Vec<Vec<usize>> = Vec::new();

    let mut packed_racks = Vec::with_capacity(layout.racks.len());
    let mut rack_routing = Vec::with_capacity(layout.racks.len());
    for (idx, rack) in layout.racks.iter().enumerate() {
        rack_id_to_idx.insert(rack.id.clone(), idx);
        rack_ids.push(rack.id.clone());
        rack_routing.push(PackedRackRouting {
            x: mv.racks[idx].position_3d.map(|position| position.x as f32),
            hall_id: rack.hall_id.clone(),
            row: rack.row.clone(),
        });
        if let Some(hall_id) = rack.hall_id.as_ref() {
            let hall_idx = *hall_intern.entry(hall_id.clone()).or_insert_with(|| {
                let index = hall_names.len();
                hall_names.push(hall_id.clone());
                halls.push(Vec::new());
                index
            });
            halls[hall_idx].push(idx);
        }

        let row_idx = rack.row.as_ref().map_or(-1.0, |row_name| {
            *row_intern.entry(row_name.clone()).or_insert_with(|| {
                let i = rows.len();
                rows.push(row_name.clone());
                i
            }) as f64
        });

        packed_racks.push([rack.x, rack.z, rack.width, rack.height, rack.depth, row_idx]);
    }

    // Build device_path → device_idx map
    let mut device_path_to_idx: HashMap<String, usize> =
        HashMap::with_capacity(layout.devices.len());
    let mut device_paths = Vec::with_capacity(layout.devices.len());

    // Intern device types
    let mut dtype_intern: HashMap<String, usize> = HashMap::new();
    let mut device_types: Vec<String> = Vec::new();

    let mut packed_devices = Vec::with_capacity(layout.devices.len());
    for (idx, dev) in layout.devices.iter().enumerate() {
        device_path_to_idx.insert(dev.path.clone(), idx);
        device_paths.push(dev.path.clone());

        let rack_id = dev
            .rack_id
            .as_deref()
            .ok_or_else(|| PackedBaseError::MissingRackOwner {
                entity_kind: "device",
                id: dev.path.clone(),
                rack_id: None,
            })?;
        let rack_idx = rack_id_to_idx.get(rack_id).copied().ok_or_else(|| {
            PackedBaseError::MissingRackOwner {
                entity_kind: "device",
                id: dev.path.clone(),
                rack_id: dev.rack_id.clone(),
            }
        })? as f64;

        let type_idx = *dtype_intern
            .entry(dev.device_type.clone())
            .or_insert_with(|| {
                let i = device_types.len();
                device_types.push(dev.device_type.clone());
                i
            });

        packed_devices.push([
            rack_idx,
            dev.x,
            dev.y,
            dev.z,
            type_idx as f64,
            dev.height_u as f64,
        ]);
    }

    // Build panel_id → panel_idx map
    let mut panel_id_to_idx: HashMap<String, usize> = HashMap::with_capacity(layout.panels.len());
    let mut panel_ids = Vec::with_capacity(layout.panels.len());

    let mut packed_panels = Vec::with_capacity(layout.panels.len());
    for (idx, panel) in layout.panels.iter().enumerate() {
        panel_id_to_idx.insert(panel.id.clone(), idx);
        panel_ids.push(panel.id.clone());

        let rack_idx = rack_id_to_idx.get(&panel.rack_id).copied().ok_or_else(|| {
            PackedBaseError::MissingRackOwner {
                entity_kind: "panel",
                id: panel.id.clone(),
                rack_id: Some(panel.rack_id.clone()),
            }
        })? as f64;

        packed_panels.push([rack_idx, panel.x, panel.y, panel.z]);
    }

    let maps = PackedMaps {
        rack_id_to_idx,
        device_path_to_idx,
        panel_id_to_idx,
        rack_routing,
    };
    let owners = ExactConnectorOwners::new(mv, &maps);
    let external_ends: HashSet<_> = mv
        .cables
        .iter()
        .flat_map(|c| [&c.connector_a, &c.connector_b])
        .collect();

    // Count positioned connectors and cables.
    // When precomputed_counts is provided (from ConnectorColumns), skip the expensive counting.
    let (connector_count, cable_count) = if let Some(counts) = precomputed_counts {
        counts
    } else {
        // Fallback: count from scratch (used by WASM and legacy callers).
        count_connectors_and_cables(mv, connector_defs, &owners, &external_ends)
    };

    tracing::info!(
        "[build_packed_base] {} racks, {} devices, {} panels, {} halls in {:.2?}",
        packed_racks.len(),
        packed_devices.len(),
        packed_panels.len(),
        halls.len(),
        t0.elapsed()
    );

    let is_unplaced = |parent: Option<&str>, port: Option<&str>| match (
        lookup_owner(&owners.parents, parent),
        lookup_owner(&owners.ports, port),
    ) {
        (OwnerLookup::Known(a), OwnerLookup::Known(b)) if a == b => {
            a.unplaced || (a.internal && a.parent_idx.is_none())
        }
        (OwnerLookup::Known(a), OwnerLookup::Missing)
        | (OwnerLookup::Missing, OwnerLookup::Known(a)) => {
            a.unplaced || (a.internal && a.parent_idx.is_none())
        }
        _ => false,
    };
    let is_internal = |parent: Option<&str>, port: Option<&str>| {
        [
            lookup_owner(&owners.parents, parent),
            lookup_owner(&owners.ports, port),
        ]
        .iter()
        .any(|owner| matches!(owner, OwnerLookup::Known(owner) if owner.internal))
    };
    let mut unplaced_connector_ids: HashSet<_> = mv
        .connectors
        .iter()
        .filter(|c| {
            (external_ends.contains(&c.id)
                || !is_internal(c.parent.as_deref(), c.bind_port.as_deref()))
                && (c.position.is_none()
                    || is_unplaced(c.parent.as_deref(), c.bind_port.as_deref()))
        })
        .map(|c| &c.id)
        .collect();
    unplaced_connector_ids.extend(
        connector_defs
            .iter()
            .filter(|c| {
                (external_ends.contains(&c.id)
                    || !is_internal(c.parent.as_deref(), c.bind_port.as_deref()))
                    && (c.position.is_none()
                        || is_unplaced(c.parent.as_deref(), c.bind_port.as_deref()))
            })
            .map(|c| &c.id),
    );
    let unplaced_cables = mv
        .cables
        .iter()
        .filter(|c| {
            unplaced_connector_ids.contains(&c.connector_a)
                || unplaced_connector_ids.contains(&c.connector_b)
        })
        .cloned()
        .collect();

    let base = PackedBase {
        rack_equipment: layout.rack_equipment.clone(),
        racks: packed_racks,
        rack_position_kinds: layout.racks.iter().map(|r| r.position_kind).collect(),
        device_position_kinds: layout.devices.iter().map(|d| d.position_kind).collect(),
        panel_position_kinds: layout.panels.iter().map(|p| p.position_kind).collect(),
        devices: packed_devices,
        unplaced_devices: layout.unplaced_devices.clone(),
        unplaced_cables,
        unplaced_panels: mv
            .panels
            .iter()
            .filter(|panel| panel.position_3d.is_none())
            .cloned()
            .collect(),
        panels: packed_panels,
        string_tables: StringTables {
            rows,
            device_types,
            rack_ids,
            device_paths,
            panel_ids,
            hall_names,
        },
        counts: Counts {
            rack_equipment: layout.rack_equipment.len(),
            racks: layout.racks.len(),
            devices: layout.devices.len(),
            panels: layout.panels.len(),
            connectors: connector_count,
            cables: cable_count,
        },
        halls,
        facility: mv.facility.clone(),
        pathways: mv.pathways.clone(),
        cable_routes: mv.cable_routes.clone(),
        power_domains: mv.power_domains.clone(),
        route_policies: mv.route_policies.clone(),
        cable_classes: mv.cable_classes.clone(),
        cable_overrides: mv.cable_overrides.clone(),
        trunk_overrides: mv.trunk_overrides.clone(),
        trunk_groups: mv.trunk_groups.clone(),
        constraint_results: mv.constraint_results.clone(),
    };

    Ok((base, maps))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct StrictPackedConnectorOwner {
    pub rack_idx: u32,
    pub parent_type: u8,
    pub parent_idx: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct PlannedPackedConnector {
    pub position: [f32; 3],
    pub owner: StrictPackedConnectorOwner,
}

#[derive(Debug, Clone)]
pub(crate) struct PlannedPackedCable {
    pub endpoint_a: u32,
    pub endpoint_b: u32,
    pub length_nm: u64,
    pub cable_id: String,
    pub weight_kg_per_m: Option<f32>,
    pub segment_type: CableSegmentType,
    pub cross_x: Option<f32>,
}

#[derive(Debug, Clone)]
pub(crate) struct PackedConstructionPlan {
    pub connectors: Vec<PlannedPackedConnector>,
    pub cables: Vec<PlannedPackedCable>,
    pub panel_peers: Vec<[u32; 2]>,
}

fn checked_packed_index(field: &'static str, value: usize) -> Result<u32, PackedCableIdError> {
    u32::try_from(value).map_err(|_| PackedCableIdError::IndexOverflow { field, value })
}

fn checked_connector_coordinate(
    connector_id: &str,
    field: &'static str,
    value: f64,
) -> Result<f32, PackedCableIdError> {
    let packed = value as f32;
    if value.is_finite() && packed.is_finite() {
        Ok(packed)
    } else {
        Err(PackedCableIdError::ConnectorCoordinate {
            connector_id: connector_id.to_string(),
            field,
            value,
        })
    }
}

fn cable_contract_error(
    cable: &fabric_model::materialized::MvCable,
    reason: impl Into<String>,
) -> PackedCableIdError {
    PackedCableIdError::CableContract {
        cable_id: cable.id.clone(),
        mate_key: cable.mate_key.clone(),
        reason: reason.into(),
    }
}

/// Validate and resolve every fact shared by the row and SoA packed builders.
///
/// This is deliberately the only place that filters internal connectors, pairs
/// cable endpoints, resolves ownership, maps panel faces, and interprets
/// optional routing/weight facts. Both output layouts consume this exact plan.
pub(crate) fn build_packed_construction_plan(
    connectors: &[ConnectorDef],
    mv: &MaterializedView,
    maps: &PackedMaps,
) -> Result<PackedConstructionPlan, PackedCableIdError> {
    build_packed_plan(connectors, mv, maps, None)
}

pub(crate) fn build_packed_plan(
    connectors: &[ConnectorDef],
    mv: &MaterializedView,
    maps: &PackedMaps,
    mut addresses: Option<&mut Vec<String>>,
) -> Result<PackedConstructionPlan, PackedCableIdError> {
    let partial_panels = addresses.is_some();
    validate_materialized_cable_ids(mv)?;

    // Ordered face arrays are complete physical terminal registries. Their
    // indices carry position; neither a port name nor a cable plug ID does.
    let mut ordered_panel_ports = HashSet::new();
    for panel in &mv.panels {
        if panel.port_indexing != fabric_model::materialized::PanelPortIndexing::Ordered {
            continue;
        }
        if panel.positions == 0
            || panel.ports_front.len() != panel.positions as usize
            || panel.ports_back.len() != panel.back_positions.unwrap_or(panel.positions) as usize
            || panel
                .ports_front
                .iter()
                .chain(&panel.ports_back)
                .any(|port| port.trim().is_empty() || !ordered_panel_ports.insert(port.as_str()))
        {
            return Err(PackedCableIdError::PanelWiring {
                panel_id: panel.id.clone(),
                reason: "ordered terminal lists must cover both face capacities with distinct nonempty identities".into(),
            });
        }
    }

    let mut connector_by_id = HashMap::with_capacity(connectors.len());
    let mut connector_by_port: HashMap<&str, Option<usize>> = HashMap::new();
    let mut mate_groups: HashMap<&str, Vec<usize>> = HashMap::with_capacity(connectors.len() / 2);
    for (index, connector) in connectors.iter().enumerate() {
        if let Some(port) = connector.bind_port.as_deref() {
            connector_by_port
                .entry(port)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(index));
        }
        if let Some(first_index) = connector_by_id.insert(&connector.id, index) {
            return Err(PackedCableIdError::DuplicateConnectorId {
                connector_id: connector.id.to_string(),
                first_index,
                duplicate_index: index,
            });
        }
        if let Some(mate_key) = connector.mate_key.as_deref() {
            if mate_key.is_empty() {
                return Err(PackedCableIdError::MateGroup {
                    mate_key: String::new(),
                    reason: format!("connector '{}' carries an empty mate key", connector.id),
                });
            }
            mate_groups.entry(mate_key).or_default().push(index);
        }
    }
    for (mate_key, members) in &mate_groups {
        if members.len() != 2 {
            return Err(PackedCableIdError::MateGroup {
                mate_key: (*mate_key).to_string(),
                reason: format!(
                    "expected exactly two connector endpoints, found {}",
                    members.len()
                ),
            });
        }
    }

    let public_by_mate_key: HashMap<&str, &fabric_model::materialized::MvCable> = mv
        .cables
        .iter()
        .map(|cable| (cable.mate_key.as_str(), cable))
        .collect();
    for mate_key in mate_groups.keys() {
        if !public_by_mate_key.contains_key(mate_key) {
            return Err(PackedCableIdError::MissingForMateKey {
                mate_key: (*mate_key).to_string(),
            });
        }
    }

    let owners = ExactConnectorOwners::new(mv, maps);
    let external_ends: HashSet<_> = mv
        .cables
        .iter()
        .flat_map(|c| [&c.connector_a, &c.connector_b])
        .collect();
    let mut internal_by_original = vec![None; connectors.len()];
    let mut unplaced_by_original = vec![false; connectors.len()];
    let mut packed_owner_by_original = vec![None; connectors.len()];
    let mut packed_by_original = vec![None; connectors.len()];
    let mut planned_connectors = Vec::new();
    for (original_index, connector) in connectors.iter().enumerate() {
        if connector.position.is_none() && connector.mate_key.is_none() {
            continue;
        }
        let owner = owners.resolve(connector)?;
        let internal = owner.internal && !external_ends.contains(&connector.id);
        internal_by_original[original_index] = Some(internal);
        if internal {
            continue;
        }
        if owner.unplaced || (owner.internal && owner.parent_idx.is_none()) {
            if let Some(position) = connector.position {
                for (field, value) in [("x", position.x), ("y", position.y), ("z", position.z)] {
                    checked_connector_coordinate(&connector.id.to_string(), field, value)?;
                }
            }
            unplaced_by_original[original_index] = true;
            continue;
        }
        let rack_idx = owner
            .rack_idx
            .ok_or_else(|| PackedCableIdError::ConnectorOwner {
                connector_id: connector.id.to_string(),
                failure: ConnectorOwnerFailure::MissingField {
                    field: "rack index",
                },
            })?;
        let parent_idx = owner
            .parent_idx
            .ok_or_else(|| PackedCableIdError::ConnectorOwner {
                connector_id: connector.id.to_string(),
                failure: ConnectorOwnerFailure::MissingField {
                    field: "parent index",
                },
            })?;
        let owner = StrictPackedConnectorOwner {
            rack_idx: checked_packed_index("rack index", rack_idx)?,
            parent_type: owner.parent_type,
            parent_idx: checked_packed_index("parent index", parent_idx)?,
        };
        packed_owner_by_original[original_index] = Some(owner.clone());
        let Some(position) = connector.position.as_ref() else {
            unplaced_by_original[original_index] = true;
            continue;
        };
        let connector_id = connector.id.to_string();
        let position = [
            checked_connector_coordinate(&connector_id, "x", position.x)?,
            checked_connector_coordinate(&connector_id, "y", position.y)?,
            checked_connector_coordinate(&connector_id, "z", position.z)?,
        ];
        let packed_index = planned_connectors.len();
        checked_packed_index("connector index", packed_index)?;
        packed_by_original[original_index] = Some(packed_index);
        if let Some(addresses) = addresses.as_deref_mut() {
            addresses.push(connector_id);
        }
        planned_connectors.push(PlannedPackedConnector { position, owner });
    }

    let mut row_extents: HashMap<(Option<&str>, &str), (f32, f32)> = HashMap::new();
    let mut incomplete_rows: HashSet<(Option<&str>, &str)> = HashSet::new();
    for route in &maps.rack_routing {
        let Some(row) = route.row.as_deref() else {
            continue;
        };
        let key = (route.hall_id.as_deref(), row);
        let Some(x) = route.x else {
            incomplete_rows.insert(key);
            continue;
        };
        if !x.is_finite() {
            return Err(PackedCableIdError::CableContract {
                cable_id: "routing".into(),
                mate_key: "routing".into(),
                reason: format!("row '{row}' has a non-finite rack X coordinate"),
            });
        }
        row_extents
            .entry(key)
            .and_modify(|extent| {
                extent.0 = extent.0.min(x);
                extent.1 = extent.1.max(x);
            })
            .or_insert((x, x));
    }

    let mut planned_cables = Vec::with_capacity(mv.cables.len());
    for cable in &mv.cables {
        let group = mate_groups
            .get(cable.mate_key.as_str())
            .ok_or_else(|| cable_contract_error(cable, "has no exact connector mate group"))?;
        let endpoint_a = connector_by_id
            .get(&cable.connector_a)
            .copied()
            .ok_or_else(|| {
                cable_contract_error(
                    cable,
                    format!("references missing connector_a '{}'", cable.connector_a),
                )
            })?;
        let endpoint_b = connector_by_id
            .get(&cable.connector_b)
            .copied()
            .ok_or_else(|| {
                cable_contract_error(
                    cable,
                    format!("references missing connector_b '{}'", cable.connector_b),
                )
            })?;
        if endpoint_a == endpoint_b || !group.contains(&endpoint_a) || !group.contains(&endpoint_b)
        {
            return Err(cable_contract_error(
                cable,
                "public connector endpoints do not exactly equal the two mate-group members",
            ));
        }

        let internal_a = internal_by_original[endpoint_a].ok_or_else(|| {
            cable_contract_error(cable, "connector_a has no resolved exact owner")
        })?;
        let internal_b = internal_by_original[endpoint_b].ok_or_else(|| {
            cable_contract_error(cable, "connector_b has no resolved exact owner")
        })?;
        match (internal_a, internal_b) {
            (true, true) => continue,
            (true, false) | (false, true) => {
                return Err(cable_contract_error(
                    cable,
                    "only one endpoint is filtered as an internal GPU/NVSwitch connector",
                ))
            }
            (false, false) => {}
        }
        // RT-ARCH-794: the packed wire format has no unknown-length
        // representation, so refuse the view rather than draw a false length.
        let Some(length_m) = cable.length_m else {
            return Err(cable_contract_error(
                cable,
                "has an explicitly unknown length, which the 3D viewer cannot show yet \
                 (RT-ARCH-794); use `computwin inspect` or `computwin trace` for this design",
            ));
        };
        let length_nm = fabric_model::numeric::positive_exact_length(length_m)
            .map(fabric_model::Length::nm)
            .ok_or_else(|| {
                cable_contract_error(
                    cable,
                    format!(
                        "authoritative length_m {length_m} is not a positive whole centimeter value"
                    ),
                )
            })?;

        let weight_kg_per_m = match cable.weight_kg_per_m {
            Some(weight) => {
                let packed = weight as f32;
                if !weight.is_finite() || weight <= 0.0 || !packed.is_finite() {
                    return Err(cable_contract_error(
                        cable,
                        format!("has invalid authoritative weight_kg_per_m {weight}"),
                    ));
                }
                let Some(total_weight) = cable.total_weight_kg else {
                    return Err(cable_contract_error(
                        cable,
                        "has weight_kg_per_m but no authoritative total_weight_kg",
                    ));
                };
                let expected_total = weight * length_m;
                let tolerance = expected_total.abs().max(1.0) * 1.0e-6;
                if cable.weight_source.is_none()
                    || !total_weight.is_finite()
                    || total_weight <= 0.0
                    || (total_weight - expected_total).abs() > tolerance
                {
                    return Err(cable_contract_error(
                        cable,
                        "has an incomplete or invalid authoritative weight contract",
                    ));
                }
                Some(packed)
            }
            None => {
                if cable.total_weight_kg.is_some() || cable.weight_source.is_some() {
                    return Err(cable_contract_error(
                        cable,
                        "has total/source weight facts without weight_kg_per_m",
                    ));
                }
                None
            }
        };

        // Placement is optional. Exact cable identity and connector ownership
        // were validated above; retain this relation in base.unplaced_cables.
        if unplaced_by_original[endpoint_a] || unplaced_by_original[endpoint_b] {
            continue;
        }
        let owner_a = packed_owner_by_original[endpoint_a]
            .as_ref()
            .ok_or_else(|| {
                cable_contract_error(cable, "connector_a has no exact public packed owner")
            })?;
        let owner_b = packed_owner_by_original[endpoint_b]
            .as_ref()
            .ok_or_else(|| {
                cable_contract_error(cable, "connector_b has no exact public packed owner")
            })?;

        let packed_a = packed_by_original[endpoint_a]
            .ok_or_else(|| cable_contract_error(cable, "connector_a has no exact position"))?;
        let packed_b = packed_by_original[endpoint_b]
            .ok_or_else(|| cable_contract_error(cable, "connector_b has no exact position"))?;
        let endpoint_a = checked_packed_index("cable endpoint", packed_a)?;
        let endpoint_b = checked_packed_index("cable endpoint", packed_b)?;

        let segment_type = classify_cable(
            CableEndpointType::from(owner_a.parent_type),
            CableEndpointType::from(owner_b.parent_type),
        );
        if segment_type == CableSegmentType::Unknown {
            return Err(cable_contract_error(
                cable,
                "exact endpoint parent types do not determine a cable segment type",
            ));
        }
        let cross_x = if matches!(
            segment_type,
            CableSegmentType::Trunk | CableSegmentType::Direct
        ) {
            let rack_a = owner_a.rack_idx;
            let rack_b = owner_b.rack_idx;
            let route_a = maps.rack_routing.get(rack_a as usize).ok_or_else(|| {
                cable_contract_error(cable, "connector_a rack has no routing row")
            })?;
            let route_b = maps.rack_routing.get(rack_b as usize).ok_or_else(|| {
                cable_contract_error(cable, "connector_b rack has no routing row")
            })?;
            match (route_a.row.as_deref(), route_b.row.as_deref()) {
                (Some(row_a), Some(row_b))
                    if route_a.hall_id == route_b.hall_id
                        && row_a != row_b
                        && !incomplete_rows.contains(&(route_a.hall_id.as_deref(), row_a))
                        && !incomplete_rows.contains(&(route_b.hall_id.as_deref(), row_b)) =>
                {
                    let (min_a, max_a) = row_extents
                        .get(&(route_a.hall_id.as_deref(), row_a))
                        .copied()
                        .ok_or_else(|| {
                            cable_contract_error(cable, "connector_a row has no exact rack extent")
                        })?;
                    let (min_b, max_b) = row_extents
                        .get(&(route_b.hall_id.as_deref(), row_b))
                        .copied()
                        .ok_or_else(|| {
                            cable_contract_error(cable, "connector_b row has no exact rack extent")
                        })?;
                    let cross_x = compute_cross_connect_x(
                        Some(row_a),
                        min_a,
                        max_a,
                        Some(row_b),
                        min_b,
                        max_b,
                    );
                    if !cross_x.is_finite() {
                        return Err(cable_contract_error(
                            cable,
                            "exact row extents do not determine a finite cross-connect coordinate",
                        ));
                    }
                    Some(cross_x)
                }
                // Row absence is preserved as unavailable route geometry. The
                // browser can retain the exact cable while classifying only
                // that cable as unroutable; no row identity is inferred.
                _ => None,
            }
        } else {
            None
        };

        checked_packed_index("cable index", planned_cables.len())?;
        planned_cables.push(PlannedPackedCable {
            endpoint_a,
            endpoint_b,
            length_nm,
            cable_id: cable.id.clone(),
            weight_kg_per_m,
            segment_type,
            cross_x,
        });
    }

    let mut panel_peers = Vec::new();
    for panel in &mv.panels {
        let front_positions = panel.positions;
        let back_positions = panel.back_positions.unwrap_or(panel.positions);
        let wiring = panel
            .wiring
            .as_ref()
            .ok_or_else(|| PackedCableIdError::PanelWiring {
                panel_id: panel.id.clone(),
                reason: "missing authoritative WiringPattern".into(),
            })?;
        wiring
            .validate(front_positions, back_positions)
            .map_err(|error| PackedCableIdError::PanelWiring {
                panel_id: panel.id.clone(),
                reason: error.to_string(),
            })?;

        let parse_faces = |ports: &[String],
                           side: fabric_model::connector_id::PanelSide,
                           position_count: u32|
         -> Result<
            std::collections::BTreeMap<u32, Option<u32>>,
            PackedCableIdError,
        > {
            let mut by_position = std::collections::BTreeMap::new();
            for (ordinal, port) in ports.iter().enumerate() {
                let ordered =
                    panel.port_indexing == fabric_model::materialized::PanelPortIndexing::Ordered;
                let (position, original) = if ordered {
                    let Some(original) = connector_by_port.get(port.as_str()) else {
                        // A declared but unused terminal has no synthetic plug.
                        continue;
                    };
                    let original = original.ok_or_else(|| PackedCableIdError::PanelWiring {
                        panel_id: panel.id.clone(),
                        reason: format!(
                            "port identity '{port}' is occupied by multiple connectors"
                        ),
                    })?;
                    let position = checked_packed_index("panel position", ordinal)?;
                    if let fabric_model::connector_id::ConnectorId::PanelFace(face) =
                        &connectors[original].id
                    {
                        if face.panel_path != panel.id
                            || face.side != side
                            || face.position != position
                        {
                            return Err(PackedCableIdError::PanelWiring {
                                    panel_id: panel.id.clone(),
                                    reason: format!("typed connector identity contradicts ordered terminal '{port}'"),
                                });
                        }
                    }
                    (position, original)
                } else {
                    let face =
                        fabric_model::connector_id::parse_panel_face(port).ok_or_else(|| {
                            PackedCableIdError::PanelWiring {
                                panel_id: panel.id.clone(),
                                reason: format!(
                                    "port identity '{port}' is not an exact panel face"
                                ),
                            }
                        })?;
                    if face.panel_path != panel.id
                        || face.side != side
                        || face.position >= position_count
                    {
                        return Err(PackedCableIdError::PanelWiring {
                        panel_id: panel.id.clone(),
                        reason: format!(
                            "port identity '{port}' contradicts the panel path, side, or declared position range"
                        ),
                    });
                    }
                    let position = face.position;
                    let typed = fabric_model::connector_id::panel_face(
                        face.panel_path,
                        face.position,
                        face.side,
                    );
                    let original = connector_by_id.get(&typed).copied().ok_or_else(|| {
                        PackedCableIdError::PanelWiring {
                            panel_id: panel.id.clone(),
                            reason: format!("port identity '{port}' has no exact connector"),
                        }
                    })?;
                    (position, original)
                };
                let packed = match packed_by_original[original] {
                    Some(index) => Some(checked_packed_index("panel peer", index)?),
                    None if unplaced_by_original[original] => None,
                    None => {
                        return Err(PackedCableIdError::PanelWiring {
                            panel_id: panel.id.clone(),
                            reason: format!(
                                "port identity '{port}' is not a visible positioned connector"
                            ),
                        })
                    }
                };
                if by_position.insert(position, packed).is_some() {
                    return Err(PackedCableIdError::PanelWiring {
                        panel_id: panel.id.clone(),
                        reason: format!(
                            "position {} appears more than once on the {:?} face",
                            position, side
                        ),
                    });
                }
            }
            Ok(by_position)
        };
        let populated_front = parse_faces(
            &panel.ports_front,
            fabric_model::connector_id::PanelSide::Front,
            front_positions,
        )?;
        let populated_back = parse_faces(
            &panel.ports_back,
            fabric_model::connector_id::PanelSide::Back,
            back_positions,
        )?;
        for connector in connectors {
            if panel.port_indexing == fabric_model::materialized::PanelPortIndexing::Ordered
                && (connector.parent.as_deref() == Some(panel.id.as_str())
                    || matches!(&connector.id, fabric_model::connector_id::ConnectorId::PanelFace(face) if face.panel_path == panel.id))
                && !connector.bind_port.as_ref().is_some_and(|port| {
                    panel.ports_front.contains(port) || panel.ports_back.contains(port)
                })
            {
                return Err(PackedCableIdError::PanelWiring {
                    panel_id: panel.id.clone(),
                    reason: format!(
                        "connector '{}' lacks an exact ordered terminal binding",
                        connector.id
                    ),
                });
            }
            let fabric_model::connector_id::ConnectorId::PanelFace(face) = &connector.id else {
                continue;
            };
            if face.panel_path != panel.id {
                continue;
            }
            let listed = match face.side {
                fabric_model::connector_id::PanelSide::Front => {
                    populated_front.contains_key(&face.position)
                }
                fabric_model::connector_id::PanelSide::Back => {
                    populated_back.contains_key(&face.position)
                }
            };
            if !listed {
                return Err(PackedCableIdError::PanelWiring {
                    panel_id: panel.id.clone(),
                    reason: format!(
                        "real connector '{}' is absent from the materialized face registry",
                        connector.id
                    ),
                });
            }
        }

        for (&front_index, &front_packed) in &populated_front {
            let back_indices = wiring
                .map_front_to_back(front_index, front_positions, back_positions)
                .map_err(|error| PackedCableIdError::PanelWiring {
                    panel_id: panel.id.clone(),
                    reason: error.to_string(),
                })?;
            let mut real_peer_count = 0;
            for back_index in back_indices {
                if let Some(&back_packed) = populated_back.get(&back_index) {
                    if let (Some(front), Some(back)) = (front_packed, back_packed) {
                        panel_peers.push([front, back]);
                    }
                    real_peer_count += 1;
                }
            }
            if !partial_panels && real_peer_count == 0 {
                return Err(PackedCableIdError::PanelWiring {
                    panel_id: panel.id.clone(),
                    reason: format!(
                        "populated front position {front_index} has no populated authored back peer"
                    ),
                });
            }
        }
        for &back_index in populated_back.keys() {
            // A lane shuffle may bring lanes from several front positions; one populated is
            // enough for the back position to have a real peer.
            let front_indices = wiring
                .map_back_to_front_positions(back_index, front_positions, back_positions)
                .map_err(|error| PackedCableIdError::PanelWiring {
                    panel_id: panel.id.clone(),
                    reason: error.to_string(),
                })?;
            if !partial_panels
                && !front_indices
                    .iter()
                    .any(|front| populated_front.contains_key(front))
            {
                return Err(PackedCableIdError::PanelWiring {
                    panel_id: panel.id.clone(),
                    reason: format!(
                        "populated back position {back_index} maps to missing real front position {}",
                        front_indices.first().copied().unwrap_or(0)
                    ),
                });
            }
        }
    }

    Ok(PackedConstructionPlan {
        connectors: planned_connectors,
        cables: planned_cables,
        panel_peers,
    })
}

/// Build the packed cables response directly from ConnectorDefs and a MaterializedView.
///
/// Works from the original ConnectorDef slice (no MvConnector cloning needed).
/// Builds cables internally from mate_key pairs. Uses mv.panels for panel peer wiring
/// and mv.devices for internal device filtering and rack assignment.
pub fn build_packed_cables(
    connectors: &[ConnectorDef],
    mv: &MaterializedView,
    maps: &PackedMaps,
) -> Result<PackedCables, PackedCableIdError> {
    let t0 = std::time::Instant::now();
    let plan = build_packed_construction_plan(connectors, mv, maps)?;
    let packed_connectors = plan
        .connectors
        .iter()
        .map(|connector| {
            [
                f64::from(connector.position[0]),
                f64::from(connector.position[1]),
                f64::from(connector.position[2]),
                connector.owner.rack_idx as f64,
                f64::from(connector.owner.parent_type),
                connector.owner.parent_idx as f64,
            ]
        })
        .collect::<Vec<_>>();
    let packed_cables = plan
        .cables
        .iter()
        .map(|cable| {
            [
                f64::from(cable.endpoint_a),
                f64::from(cable.endpoint_b),
                cable.length_nm as f64,
            ]
        })
        .collect::<Vec<_>>();
    let cable_segment_type = plan
        .cables
        .iter()
        .map(|cable| cable.segment_type as u8)
        .collect::<Vec<_>>();
    let cable_cross_x = plan
        .cables
        .iter()
        .map(|cable| cable.cross_x)
        .collect::<Vec<_>>();
    let cable_weight_kg_per_m = plan
        .cables
        .iter()
        .map(|cable| cable.weight_kg_per_m)
        .collect::<Vec<_>>();
    let cable_ids = plan
        .cables
        .iter()
        .map(|cable| cable.cable_id.clone())
        .collect::<Vec<_>>();

    tracing::info!(
        "[build_packed_cables] {} connectors, {} cables, {} panel_peers in {:.2?}",
        packed_connectors.len(),
        packed_cables.len(),
        plan.panel_peers.len(),
        t0.elapsed()
    );

    Ok(PackedCables {
        connectors: packed_connectors,
        cables: packed_cables,
        panel_peers: plan.panel_peers,
        cable_segment_type,
        cable_cross_x,
        cable_weight_kg_per_m,
        cable_ids,
    })
}

/// Encode packed cables as a compact binary buffer.
///
/// Format (all little-endian):
///   Header: 60 bytes
///     [u8; 4] magic `RTCB`
///     [u16] wire version
///     [u8] payload kind (`1` = full)
///     [u8] section flags
///     [u32] header byte length
///     [u32] total byte length
///     [u32; 3] connector/cable/panel-peer counts
///     [u32; 8] connector/cable/panel-peer/segment/cross-x/weight/ID-offset/ID-byte lengths
///   Connectors: num_connectors × 24 bytes
///     (x/y/z f32, rack_idx u32, parent_type u8, 3 zero bytes, parent_idx u32)
///   Cables: num_cables × 16 bytes (conn_a_idx/conn_b_idx u32, length_nm u64)
///   Panel peers: num_panel_peers × 2 × u32 (front_conn_idx, back_conn_idx)
///   Segment types: num_cables × 1 byte     (0=PatchSrc, 1=Trunk, 2=PatchDst,
///                                            3=Direct, 255=Unknown)
///   Padding: 0–3 bytes to align to 4 bytes
///   Cross-connect X: num_cables × f32 canonical values + presence bitmap
///   Weight: num_cables × f32 canonical kg/m values + presence bitmap
///   Cable ID offsets: (num_cables + 1) × u32 byte offsets
///   Cable ID bytes: concatenated exact UTF-8 public IDs; row index is the cable index
fn ensure_column_count(
    column: &'static str,
    cable_rows: usize,
    column_rows: usize,
) -> Result<(), PackedCableIdError> {
    if cable_rows == column_rows {
        Ok(())
    } else {
        Err(PackedCableIdError::ColumnCountMismatch {
            column,
            cable_rows,
            column_rows,
        })
    }
}

fn exact_wire_u32(value: f64) -> Option<u32> {
    (value.is_finite() && value >= 0.0 && value.fract() == 0.0 && value <= f64::from(u32::MAX))
        .then_some(value as u32)
}

/// An integer-valued `f64` below 2^53, where every integer is exact.
fn exact_wire_u64(value: f64) -> Option<u64> {
    (value.is_finite() && value >= 0.0 && value.fract() == 0.0 && value <= 9_007_199_254_740_992.0)
        .then_some(value as u64)
}

fn append_packed_connector_wire_row(
    buffer: &mut Vec<u8>,
    connector: &[f64; 6],
) -> Result<(), PackedCableIdError> {
    for &coordinate in &connector[..3] {
        buffer.extend_from_slice(&(coordinate as f32).to_le_bytes());
    }
    let rack_idx =
        exact_wire_u32(connector[3]).ok_or_else(|| PackedCableIdError::ConnectorOwner {
            connector_id: "wire-row".into(),
            failure: ConnectorOwnerFailure::MissingField {
                field: "exact u32 rack index",
            },
        })?;
    let parent_type = exact_wire_u32(connector[4])
        .filter(|value| matches!(value, 0 | 1))
        .ok_or_else(|| PackedCableIdError::ConnectorOwner {
            connector_id: "wire-row".into(),
            failure: ConnectorOwnerFailure::MissingField {
                field: "valid parent type",
            },
        })? as u8;
    let parent_idx =
        exact_wire_u32(connector[5]).ok_or_else(|| PackedCableIdError::ConnectorOwner {
            connector_id: "wire-row".into(),
            failure: ConnectorOwnerFailure::MissingField {
                field: "exact u32 parent index",
            },
        })?;
    buffer.extend_from_slice(&rack_idx.to_le_bytes());
    buffer.push(parent_type);
    buffer.extend_from_slice(&[0; 3]);
    buffer.extend_from_slice(&parent_idx.to_le_bytes());
    Ok(())
}

fn append_packed_cable_wire_row(
    buffer: &mut Vec<u8>,
    cable: &[f64; 3],
    cable_id: &str,
) -> Result<(), PackedCableIdError> {
    for (field, value) in [("endpoint A", cable[0]), ("endpoint B", cable[1])] {
        let value = exact_wire_u32(value).ok_or_else(|| PackedCableIdError::CableContract {
            cable_id: cable_id.to_string(),
            mate_key: "wire".into(),
            reason: format!("{field} is not an exact u32 wire value"),
        })?;
        buffer.extend_from_slice(&value.to_le_bytes());
    }
    let length = exact_wire_u64(cable[2])
        .filter(|value| *value > 0)
        .ok_or_else(|| PackedCableIdError::CableContract {
            cable_id: cable_id.to_string(),
            mate_key: "wire".into(),
            reason: "length_nm is not an exact positive u64 wire value".into(),
        })?;
    buffer.extend_from_slice(&length.to_le_bytes());
    Ok(())
}

fn validate_packed_cable_columns(cables: &PackedCables) -> Result<(), PackedCableIdError> {
    let cable_rows = cables.cables.len();
    ensure_column_count("segment_type", cable_rows, cables.cable_segment_type.len())?;
    ensure_column_count("cross_x", cable_rows, cables.cable_cross_x.len())?;
    ensure_column_count(
        "weight_kg_per_m",
        cable_rows,
        cables.cable_weight_kg_per_m.len(),
    )?;
    ensure_column_count("cable_id", cable_rows, cables.cable_ids.len())?;
    for (row_index, &code) in cables.cable_segment_type.iter().enumerate() {
        CableSegmentType::try_from(code)
            .map_err(|code| PackedCableIdError::InvalidSegmentCode { row_index, code })?;
    }
    cable_id_section_lengths(&cables.cable_ids)?;
    for (row, connector) in cables.connectors.iter().enumerate() {
        if !connector[..3]
            .iter()
            .all(|value| value.is_finite() && (*value as f32).is_finite())
        {
            return Err(PackedCableIdError::ConnectorCoordinate {
                connector_id: format!("wire-row-{row}"),
                field: "x/y/z",
                value: f64::NAN,
            });
        }
        if exact_wire_u32(connector[3]).is_none()
            || !matches!(exact_wire_u32(connector[4]), Some(0 | 1))
            || exact_wire_u32(connector[5]).is_none()
        {
            return Err(PackedCableIdError::ConnectorOwner {
                connector_id: format!("wire-row-{row}"),
                failure: ConnectorOwnerFailure::MissingField {
                    field: "exact nonnegative rack/parent indices and parent type",
                },
            });
        }
    }
    for (row, cable) in cables.cables.iter().enumerate() {
        let invalid_endpoint = |value: f64| {
            exact_wire_u32(value).is_none_or(|value| value as usize >= cables.connectors.len())
        };
        if invalid_endpoint(cable[0]) || invalid_endpoint(cable[1]) {
            return Err(PackedCableIdError::CableContract {
                cable_id: cables.cable_ids[row].clone(),
                mate_key: "wire".into(),
                reason: "endpoint index is not exact or is outside the connector table".into(),
            });
        }
        if exact_wire_u64(cable[2]).is_none_or(|length_nm| length_nm == 0) {
            return Err(PackedCableIdError::CableContract {
                cable_id: cables.cable_ids[row].clone(),
                mate_key: "wire".into(),
                reason: format!("invalid length_nm {}", cable[2]),
            });
        }
        if cables.cable_cross_x[row].is_some_and(|value| !value.is_finite()) {
            return Err(PackedCableIdError::CableContract {
                cable_id: cables.cable_ids[row].clone(),
                mate_key: "wire".into(),
                reason: "present cross_x is non-finite".into(),
            });
        }
        if cables.cable_weight_kg_per_m[row].is_some_and(|value| !value.is_finite() || value <= 0.0)
        {
            return Err(PackedCableIdError::CableContract {
                cable_id: cables.cable_ids[row].clone(),
                mate_key: "wire".into(),
                reason: "present weight_kg_per_m is non-finite or non-positive".into(),
            });
        }
    }
    for peer in &cables.panel_peers {
        if peer[0] as usize >= cables.connectors.len()
            || peer[1] as usize >= cables.connectors.len()
        {
            return Err(PackedCableIdError::PanelWiring {
                panel_id: "wire".into(),
                reason: "panel peer index is outside the connector table".into(),
            });
        }
    }
    Ok(())
}

/// Exact byte length of a full packed-cable payload, without allocating it.
///
/// This validates every column claimed by the presence flags and includes
/// the exact UTF-8 public cable-ID bytes.
pub fn packed_cables_binary_len(cables: &PackedCables) -> Result<usize, PackedCableIdError> {
    validate_packed_cable_columns(cables)?;
    let (_, id_bytes_len) = cable_id_section_lengths(&cables.cable_ids)?;
    let lengths = packed_cable_section_lengths(
        PackedCablePayloadKind::Full,
        cables.connectors.len(),
        cables.cables.len(),
        cables.panel_peers.len(),
        id_bytes_len,
    )
    .ok_or(PackedCableIdError::SectionTooLarge)?;
    packed_cable_payload_len(&lengths)
}

pub fn encode_packed_cables_binary(cables: &PackedCables) -> Result<Vec<u8>, PackedCableIdError> {
    let t0 = std::time::Instant::now();
    let nc = cables.connectors.len();
    let ncab = cables.cables.len();
    let npp = cables.panel_peers.len();
    validate_packed_cable_columns(cables)?;
    let (id_offsets_len, id_bytes_len) = cable_id_section_lengths(&cables.cable_ids)?;

    let lengths =
        packed_cable_section_lengths(PackedCablePayloadKind::Full, nc, ncab, npp, id_bytes_len)
            .ok_or(PackedCableIdError::SectionTooLarge)?;
    debug_assert_eq!(lengths[6], id_offsets_len);
    let size = packed_cable_payload_len(&lengths)?;
    let mut buf = Vec::with_capacity(size);

    write_packed_cable_wire_header(
        &mut buf,
        PackedCablePayloadKind::Full,
        [nc, ncab, npp],
        lengths,
    )?;

    // Geometry is f32; every identity/ordinal remains an exact u32.
    for conn in &cables.connectors {
        append_packed_connector_wire_row(&mut buf, conn)?;
    }

    for (cable, cable_id) in cables.cables.iter().zip(&cables.cable_ids) {
        append_packed_cable_wire_row(&mut buf, cable, cable_id)?;
    }

    // Panel peers: already u32
    for pair in &cables.panel_peers {
        buf.extend_from_slice(&pair[0].to_le_bytes());
        buf.extend_from_slice(&pair[1].to_le_bytes());
    }

    append_segment_codes(&mut buf, &cables.cable_segment_type, ncab)?;

    append_packed_optional_f32_section(&mut buf, &cables.cable_cross_x, "cross_x", false)?;
    append_packed_optional_f32_section(
        &mut buf,
        &cables.cable_weight_kg_per_m,
        "weight_kg_per_m",
        true,
    )?;

    append_packed_cable_id_sections(&mut buf, &cables.cable_ids)?;

    if buf.len() != size {
        return Err(PackedCableIdError::SectionLengthMismatch);
    }

    tracing::info!(
        "[encode_packed_cables_binary] {} connectors, {} cables, {} panel_peers → {:.1} MB in {:.2?}",
        nc, ncab, npp, buf.len() as f64 / 1_048_576.0, t0.elapsed()
    );

    Ok(buf)
}

// ─── Hall Cable Chunks ──────────────────────────────────────────

/// Per-hall membership, built in one pass (RT-ARCH-779).
///
/// A connector belongs to the hall of its rack (a rack listed in two halls
/// keeps the later one). A cable or panel peer belongs to every hall that
/// holds one of its own endpoints. A hall's connector list is its own
/// connectors plus the endpoints of its cables and peers, so remote
/// connectors render, and it never feeds back into selection: membership does
/// not depend on cable or peer order. All lists are ascending.
///
/// `packed_soa::encode_hall_chunk_from_columns` encodes one hall as an RTCB
/// payload of kind `2`: connector rows carry their global index first, and
/// every index is global so the frontend merges chunks into one array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HallBuckets {
    pub(crate) connectors: Vec<Vec<u32>>,
    pub(crate) cables: Vec<Vec<u32>>,
    pub(crate) peers: Vec<Vec<u32>>,
    /// Lengths of every column of the `ConnectorColumns` the buckets were
    /// built from, so encoding against other columns is an error, not a panic.
    pub(crate) column_lengths: Vec<usize>,
}

impl HallBuckets {
    /// Bucket connectors (by rack index, `None` for none), cables and
    /// peers (by endpoint connector index) into `halls`. `column_lengths`
    /// records the shape of the columns the endpoints index.
    pub(crate) fn new(
        column_lengths: Vec<usize>,
        halls: &[Vec<usize>],
        connector_racks: impl ExactSizeIterator<Item = Option<usize>>,
        cable_endpoints: impl Iterator<Item = [u32; 2]>,
        peer_endpoints: impl Iterator<Item = [u32; 2]>,
    ) -> Self {
        let racks = halls
            .iter()
            .flatten()
            .map(|&rack| rack + 1)
            .max()
            .unwrap_or(0);
        let mut rack_hall = vec![None::<u32>; racks];
        for (hall, rack_indices) in halls.iter().enumerate() {
            for &rack in rack_indices {
                rack_hall[rack] = Some(hall as u32);
            }
        }
        let mut connectors = vec![Vec::new(); halls.len()];
        let connector_hall = connector_racks
            .enumerate()
            .map(|(index, rack)| {
                let hall = rack.and_then(|rack| rack_hall.get(rack).copied().flatten());
                if let Some(hall) = hall {
                    connectors[hall as usize].push(index as u32);
                }
                hall
            })
            .collect::<Vec<_>>();
        let hall_of = |connector: u32| connector_hall.get(connector as usize).copied().flatten();
        let select = |rows: &mut Vec<Vec<u32>>,
                      endpoints: &mut Vec<Vec<u32>>,
                      items: &mut dyn Iterator<Item = [u32; 2]>| {
            for (index, [a, b]) in items.enumerate() {
                let (ha, hb) = (hall_of(a), hall_of(b));
                for hall in [ha, hb.filter(|&hb| Some(hb) != ha)].into_iter().flatten() {
                    rows[hall as usize].push(index as u32);
                    endpoints[hall as usize].extend([a, b]);
                }
            }
        };
        let mut cables = vec![Vec::new(); halls.len()];
        let mut peers = vec![Vec::new(); halls.len()];
        let mut remote = vec![Vec::new(); halls.len()];
        select(&mut cables, &mut remote, &mut { cable_endpoints });
        select(&mut peers, &mut remote, &mut { peer_endpoints });
        for (own, remote) in connectors.iter_mut().zip(remote) {
            own.extend(remote);
            own.sort_unstable();
            own.dedup();
        }
        Self {
            connectors,
            cables,
            peers,
            column_lengths,
        }
    }
}

// ─── Arrow IPC Format ───────────────────────────────────────────

/// Bundled Arrow IPC byte buffers for the 3 cable tables.
///
/// 12-byte header (3 × u32 LE sizes) + 3 Arrow IPC blobs.  No internal
/// compression — HTTP brotli/gzip compresses the columnar data on the wire.
/// DuckDB-WASM ingests Arrow IPC via `insertArrowTable()` which is a fast
/// columnar→columnar copy (no LZ4/page decoding overhead).
pub struct PackedArrowIpc {
    /// Bundled binary: header (3 × u32 LE) + connectors.arrow + cables.arrow + panel_peers.arrow
    pub bundle: Vec<u8>,
    pub num_connectors: usize,
    pub num_cables: usize,
    pub num_panel_peers: usize,
}

fn blank_entity_detail(entity_type: &str, id: &str) -> EntityDetail {
    EntityDetail {
        entity_type: entity_type.to_string(),
        id: id.to_string(),
        name: None,
        rack_id: None,
        row: None,
        device_type: None,
        tier: None,
        num_ports: None,
        connector_type: None,
        panel_type: None,
        positions: None,
        back_positions: None,
        front_connector_type: None,
        back_connector_type: None,
        connector_a: None,
        connector_b: None,
        length_m: None,
        cable_id: None,
        bind_port: None,
    }
}

/// The detail of one cable record.
pub fn cable_entity_detail(cable: &fabric_model::materialized::MvCable) -> EntityDetail {
    EntityDetail {
        connector_a: Some(cable.connector_a.to_string()),
        connector_b: Some(cable.connector_b.to_string()),
        length_m: cable.length_m,
        cable_id: Some(cable.id.clone()),
        ..blank_entity_detail("cable", &cable.id)
    }
}

/// The detail of one connector.
pub fn connector_entity_detail(
    id: &str,
    connector_type: &str,
    bind_port: Option<String>,
) -> EntityDetail {
    EntityDetail {
        name: Some(id.to_string()),
        connector_type: Some(connector_type.to_string()),
        bind_port,
        ..blank_entity_detail("connector", id)
    }
}

/// Build detail metadata for the entity of `kind` at `address` (RT-ARCH-1039: an entity is named by
/// its address, never by a global index). `mv` holds at least the record of the entity.
pub fn build_entity_detail(
    kind: &str,
    address: &str,
    mv: &MaterializedView,
) -> Option<EntityDetail> {
    let blank = blank_entity_detail;
    match kind {
        "rack" => {
            let rack = mv.racks.iter().find(|r| r.id == address)?;
            Some(EntityDetail {
                name: Some(rack.id.clone()),
                row: rack.row.clone(),
                ..blank("rack", &rack.id)
            })
        }
        "device" => {
            let dev = mv.devices.iter().find(|d| d.path == address)?;
            Some(EntityDetail {
                name: Some(dev.name.clone()),
                rack_id: dev.rack_id.clone(),
                device_type: Some(dev.device_type.clone()),
                tier: dev.tier.clone(),
                num_ports: Some(dev.num_ports),
                ..blank("device", &dev.path)
            })
        }
        "panel" => {
            let panel = mv.panels.iter().find(|p| p.id == address)?;
            Some(EntityDetail {
                name: Some(panel.id.clone()),
                rack_id: Some(panel.rack_id.clone()),
                connector_type: Some(panel.connector_type.clone()),
                panel_type: Some(panel.panel_type.clone()),
                positions: Some(panel.positions),
                back_positions: Some(panel.back_positions.unwrap_or(panel.positions)),
                front_connector_type: Some(panel.side_profile_label(true)),
                back_connector_type: Some(panel.side_profile_label(false)),
                ..blank("panel", &panel.id)
            })
        }
        "cable" => {
            let cable = mv.cables.iter().find(|c| c.id == address)?;
            Some(cable_entity_detail(cable))
        }
        "connector" => {
            let conn = mv.connectors.iter().find(|c| c.id.to_string() == address)?;
            Some(connector_entity_detail(
                &conn.id.to_string(),
                &conn.connector_type,
                conn.bind_port.clone(),
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod wire_tests {
    use super::*;

    /// Native panels are already ordered-terminal panels. Rename every panel
    /// terminal to `<panel>/input-N` / `<panel>/output-N` and drop connector
    /// parents so the packed owner relation can only use the exact registry,
    /// never a parsed name.
    fn ordered_panel_fixture() -> (Vec<ConnectorDef>, MaterializedView, Vec<[u32; 2]>) {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults {
                skip_strands: true,
                skip_bom: true,
                ..Default::default()
            },
        )
        .unwrap();
        let (_, maps) = build_packed_base(&mv).unwrap();
        let expected = build_packed_cables(&fabric.connectors, &mv, &maps)
            .unwrap()
            .panel_peers;
        assert!(mv
            .panels
            .iter()
            .all(|p| p.port_indexing == fabric_model::materialized::PanelPortIndexing::Ordered));
        let mut renames: HashMap<String, String> = HashMap::new();
        for panel in &mut mv.panels {
            let fronts: Vec<String> = (0..panel.ports_front.len())
                .map(|i| format!("{}/input-{i}", panel.id))
                .collect();
            let backs: Vec<String> = (0..panel.ports_back.len())
                .map(|i| format!("{}/output-{i}", panel.id))
                .collect();
            for (old, new) in panel.ports_front.iter().zip(&fronts) {
                renames.insert(old.clone(), new.clone());
            }
            for (old, new) in panel.ports_back.iter().zip(&backs) {
                renames.insert(old.clone(), new.clone());
            }
            panel.ports_front = fronts;
            panel.ports_back = backs;
        }
        let mut connectors = fabric.connectors;
        for connector in &mut connectors {
            if let Some(new) = connector.bind_port.as_ref().and_then(|p| renames.get(p)) {
                connector.bind_port = Some(new.clone());
                connector.parent = None;
            }
        }
        for connector in &mut mv.connectors {
            if let Some(new) = connector.bind_port.as_ref().and_then(|p| renames.get(p)) {
                connector.bind_port = Some(new.clone());
                connector.parent = None;
            }
        }
        (connectors, mv, expected)
    }

    fn breakout_fixture() -> (Vec<ConnectorDef>, MaterializedView) {
        let fabric = crate::test_native::breakout();
        let mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults {
                skip_strands: true,
                skip_bom: true,
                ..Default::default()
            },
        )
        .unwrap();
        (fabric.connectors, mv)
    }

    /// RT-ARCH-103: the native materialized ownership projection and packed
    /// connector rack ordinals agree connector-for-connector.
    #[test]
    fn rt103_materialized_rack_ownership_matches_packed_rack_ordinals() {
        let (ordered_connectors, ordered_mv, _) = ordered_panel_fixture();
        for (connectors, mv) in [breakout_fixture(), (ordered_connectors, ordered_mv)] {
            let (base, maps) = build_packed_base(&mv).unwrap();
            let owners = ExactConnectorOwners::new(&mv, &maps);
            let ownership = materialized_connector_rack_ownership(&mv).unwrap();
            let defs: HashMap<_, _> = connectors.iter().map(|c| (&c.id, c)).collect();
            let mut compared = 0usize;
            for (ordinal, connector) in mv.connectors.iter().enumerate() {
                let def = defs[&connector.id];
                let packed = owners.resolve(def).ok().and_then(|owner| owner.rack_idx);
                let packed_rack = packed.map(|idx| base.string_tables.rack_ids[idx].as_str());
                let native_rack = match ownership[ordinal] {
                    ConnectorRackOwnership::Rack(rack) => Some(mv.racks[rack].id.as_str()),
                    ConnectorRackOwnership::UnplacedOwner | ConnectorRackOwnership::Unowned => None,
                };
                assert_eq!(native_rack, packed_rack, "connector '{}'", connector.id);
                compared += usize::from(native_rack.is_some());
            }
            assert!(compared > 0, "fixture must exercise rack-owned connectors");
        }
    }

    #[test]
    fn packed_ordered_panel_ports_preserve_exact_wiring_without_parsing_names() {
        let (connectors, mv, expected) = ordered_panel_fixture();
        let (_, maps) = build_packed_base(&mv).unwrap();
        let packed = build_packed_cables(&connectors, &mv, &maps).unwrap();
        assert_eq!(packed.panel_peers, expected);
        assert_eq!(packed.cables.len(), mv.cables.len());
        let columns = crate::packed_soa::build_connector_columns(&connectors, &mv, &maps).unwrap();
        assert_eq!(
            columns.peer_front,
            expected.iter().map(|p| p[0]).collect::<Vec<_>>()
        );
        assert_eq!(
            columns.peer_back,
            expected.iter().map(|p| p[1]).collect::<Vec<_>>()
        );
    }

    #[test]
    fn packed_ordered_panel_ports_preserve_unpositioned_inventory() {
        let (mut connectors, mut mv, _) = ordered_panel_fixture();
        for c in &mut connectors {
            c.position = None;
        }
        for c in &mut mv.connectors {
            c.position = None;
        }
        let (base, maps) = build_packed_base(&mv).unwrap();
        assert_eq!(base.unplaced_cables.len(), mv.cables.len());
        let packed = build_packed_cables(&connectors, &mv, &maps).unwrap();
        assert!(packed.connectors.is_empty());
        assert!(packed.cables.is_empty());
        assert!(packed.panel_peers.is_empty());
    }

    #[test]
    fn packed_ordered_panels_without_positions_remain_exact_inventory_owners() {
        let (mut connectors, mut mv, _) = ordered_panel_fixture();
        for c in &mut connectors {
            c.position = None;
        }
        for c in &mut mv.connectors {
            c.position = None;
        }
        for p in &mut mv.panels {
            p.position_3d = None;
        }
        let (base, maps) = build_packed_base(&mv).unwrap();
        let json = serde_json::to_value(&base).unwrap();
        assert_eq!(
            json["unplaced_panels"]
                .as_array()
                .expect("retain unplaced panel inventory")
                .len(),
            mv.panels.len()
        );
        assert_eq!(base.panels.len(), mv.panels.len());
        assert!(base
            .panel_position_kinds
            .iter()
            .all(|kind| *kind == crate::layout::PositionKind::Diagram));
        assert_eq!(base.unplaced_cables.len(), mv.cables.len());
        let packed = build_packed_cables(&connectors, &mv, &maps).unwrap();
        assert!(packed.panel_peers.is_empty());
        assert!(packed.connectors.is_empty());
    }

    #[test]
    fn packed_unplaced_panels_do_not_hide_invalid_physical_ownership_or_height() {
        let (_, mut mv, _) = ordered_panel_fixture();
        mv.panels[0].position_3d = None;
        let mut missing_rack = mv.clone();
        missing_rack.panels[0].rack_id = "absent-rack".into();
        assert!(matches!(
            build_packed_base(&missing_rack),
            Err(PackedBaseError::MissingRackOwner {
                entity_kind: "panel",
                ..
            })
        ));
        mv.panels[0].height_u = Some(0);
        assert!(matches!(
            build_packed_base(&mv),
            Err(PackedBaseError::ProjectionMismatch {
                entity_kind: "panel",
                field: "height_u",
                ..
            })
        ));
    }

    #[test]
    fn packed_ordered_panel_ports_reject_duplicate_and_missing_registry_entries() {
        let (connectors, mv, _) = ordered_panel_fixture();
        let (_, maps) = build_packed_base(&mv).unwrap();
        let mut duplicate = mv.clone();
        duplicate.panels[0].ports_back[0] = duplicate.panels[0].ports_front[0].clone();
        assert!(matches!(
            build_packed_cables(&connectors, &duplicate, &maps),
            Err(PackedCableIdError::PanelWiring { .. })
        ));
        let mut short = mv.clone();
        short.panels[0].ports_front.pop();
        assert!(matches!(
            build_packed_cables(&connectors, &short, &maps),
            Err(PackedCableIdError::PanelWiring { .. })
        ));
    }

    #[test]
    fn packed_ordered_panel_ports_reject_double_occupancy_and_unbound_panel_plugs() {
        let (connectors, mv, _) = ordered_panel_fixture();
        let (_, maps) = build_packed_base(&mv).unwrap();
        let panel = &mv.panels[0];
        let plugs: Vec<_> = connectors
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                c.bind_port
                    .as_ref()
                    .filter(|p| panel.ports_front.contains(p) || panel.ports_back.contains(p))
                    .map(|_| i)
            })
            .collect();
        assert!(plugs.len() > 1);
        let mut duplicate = connectors.clone();
        duplicate[plugs[1]].bind_port = duplicate[plugs[0]].bind_port.clone();
        assert!(
            matches!(build_packed_cables(&duplicate,&mv,&maps),Err(PackedCableIdError::PanelWiring{reason,..}) if reason.contains("multiple connectors"))
        );
        let mut unbound = connectors.clone();
        unbound[plugs[0]].parent = Some(panel.id.clone());
        unbound[plugs[0]].bind_port = Some("unregistered-panel-terminal".into());
        assert!(
            matches!(build_packed_cables(&unbound,&mv,&maps),Err(PackedCableIdError::PanelWiring{reason,..}) if reason.contains("exact ordered terminal binding"))
        );
    }

    fn rename_materialized_racks(mv: &mut MaterializedView, name: impl Fn(usize) -> String) {
        let mut renames = HashMap::with_capacity(mv.racks.len());
        for (index, rack) in mv.racks.iter_mut().enumerate() {
            let replacement = name(index);
            renames.insert(
                std::mem::replace(&mut rack.id, replacement.clone()),
                replacement,
            );
        }
        for device in &mut mv.devices {
            if let Some(rack_id) = device.rack_id.as_mut() {
                if let Some(replacement) = renames.get(rack_id) {
                    *rack_id = replacement.clone();
                }
            }
        }
        for panel in &mut mv.panels {
            if let Some(replacement) = renames.get(&panel.rack_id) {
                panel.rack_id = replacement.clone();
            }
        }
    }

    #[test]
    fn packed_halls_are_unavailable_without_exact_hall_evidence() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults {
                skip_strands: true,
                skip_bom: true,
                ..Default::default()
            },
        )
        .expect("materialize hall-evidence fixture");
        assert!(!mv.racks.is_empty(), "fixture needs at least one rack");
        rename_materialized_racks(&mut mv, |index| {
            format!("misleading.dc.hall{}.rack{}", index % 2, index)
        });
        for rack in &mut mv.racks {
            rack.hall_id = None;
        }
        let layout = crate::layout::compute_layout(&mv);

        let (base, _) =
            build_packed_base_with_layout(&mv, &layout).expect("valid missing-hall packed base");
        assert!(
            base.halls.is_empty(),
            "opaque dotted rack IDs must not be parsed into hall membership"
        );
        assert!(base.string_tables.hall_names.is_empty());

        let columns = test_columns_with_every_segment_type();
        let buckets = HallBuckets::from_columns(&columns, &base.halls)
            .expect("empty exact hall evidence is a valid unavailable result");
        assert!(buckets.connectors.is_empty());
        assert_eq!(
            crate::packed_soa::encode_hall_chunk_from_columns(&columns, &buckets, 0)
                .expect("unknown hall is not an error"),
            None
        );
    }

    #[test]
    fn packed_halls_use_only_exact_opaque_hierarchy_paths() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults {
                skip_strands: true,
                skip_bom: true,
                ..Default::default()
            },
        )
        .expect("materialize exact hall fixture");
        assert!(mv.racks.len() >= 2, "fixture needs two racks for a chunk");
        rename_materialized_racks(&mut mv, |index| {
            format!("rack.name.claims.other.hall.{index}")
        });
        for rack in &mut mv.racks {
            rack.hall_id = Some("opaque/hierarchy/HALL-ID".to_string());
        }
        let layout = crate::layout::compute_layout(&mv);

        let (base, _) =
            build_packed_base_with_layout(&mv, &layout).expect("valid exact-hall packed base");
        assert_eq!(
            base.string_tables.hall_names,
            vec!["opaque/hierarchy/HALL-ID"]
        );
        assert_eq!(
            base.halls,
            vec![(0..layout.racks.len()).collect::<Vec<_>>()]
        );

        let columns = test_columns_with_every_segment_type();
        let buckets = HallBuckets::from_columns(&columns, &base.halls)
            .expect("exact hall evidence enables chunk construction");
        assert_eq!(buckets.connectors.len(), 1);
        let chunk = crate::packed_soa::encode_hall_chunk_from_columns(&columns, &buckets, 0)
            .expect("encode exact hall chunk")
            .expect("hall 0 exists");
        let header = decode_packed_cable_wire_header(&chunk).expect("hall chunk header");
        assert_eq!(header.kind(), PackedCablePayloadKind::HallChunk);
        assert_eq!(header.num_cables(), columns.cable_a.len());
    }

    #[test]
    fn hall_chunk_rejects_buckets_built_from_other_columns() {
        let columns = test_columns_with_every_segment_type();
        let halls = vec![vec![0, 1]];
        let buckets = HallBuckets::from_columns(&columns, &halls).expect("hall buckets");
        // Same last rows, different shape: a column the encoder reads is
        // shorter than the columns the buckets were built from.
        let mut shorter = test_columns_with_every_segment_type();
        shorter.cable_cross_x.truncate(2);
        assert_eq!(
            crate::packed_soa::encode_hall_chunk_from_columns(&shorter, &buckets, 0),
            Err(PackedCableIdError::SectionLengthMismatch)
        );
        let mut fewer_cables = test_columns_with_every_segment_type();
        for column in [&mut fewer_cables.cable_a, &mut fewer_cables.cable_b] {
            column.truncate(4);
        }
        fewer_cables.cable_length_nm.truncate(4);
        fewer_cables.cable_ids.truncate(4);
        fewer_cables.cable_weight_kg_per_m.truncate(4);
        fewer_cables.cable_segment_type.truncate(4);
        fewer_cables.cable_cross_x.truncate(4);
        assert_eq!(
            crate::packed_soa::encode_hall_chunk_from_columns(&fewer_cables, &buckets, 0),
            Err(PackedCableIdError::SectionLengthMismatch)
        );
        assert!(
            crate::packed_soa::encode_hall_chunk_from_columns(&columns, &buckets, 0)
                .expect("matching columns encode")
                .is_some()
        );
    }

    #[test]
    fn packed_base_rejects_non_finite_coordinates_instead_of_relocating_to_origin() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize coordinate fixture");
        mv.racks[0]
            .position_3d
            .as_mut()
            .expect("fixture rack has a position")
            .x = f64::NAN;
        let layout = crate::layout::compute_layout(&mv);

        assert!(matches!(
            build_packed_base_with_layout(&mv, &layout),
            Err(PackedBaseError::NonFiniteCoordinate {
                entity_kind: "rack",
                field: "x",
                ..
            })
        ));
    }

    #[test]
    fn packed_base_rejects_missing_exact_device_rack_ownership() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize owner fixture");
        let device = mv.devices.first_mut().expect("fixture has a device");
        let device_path = device.path.clone();
        device.rack_id = Some("opaque-missing-rack".to_string());
        let layout = crate::layout::compute_layout(&mv);

        assert!(matches!(
            build_packed_base_with_layout(&mv, &layout),
            Err(PackedBaseError::MissingRackOwner {
                entity_kind: "device",
                id,
                rack_id: Some(rack_id),
            }) if id == device_path && rack_id == "opaque-missing-rack"
        ));
    }

    #[test]
    fn absent_coordinates_do_not_hide_an_invalid_authored_rack_owner() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .unwrap();
        mv.devices[0].rack_id = Some("nonexistent-rack".into());
        mv.devices[0].position = None;
        let layout = crate::layout::compute_layout(&mv);
        assert!(matches!(
            build_packed_base_with_layout(&mv, &layout),
            Err(PackedBaseError::MissingRackOwner { .. })
        ));
    }

    #[test]
    fn packed_base_preserves_rack_ownership_without_a_declared_u_slot() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .unwrap();
        let path = mv.devices[0].path.clone();
        let rack = mv.devices[0].rack_id.clone().expect("fixture rack owner");
        mv.device_rack_placements.remove(&path);
        mv.devices[0].height_u = None;
        let layout = crate::layout::compute_layout(&mv);
        assert!(!layout.devices.iter().any(|device| device.path == path));
        let (base, _) = build_packed_base_with_layout(&mv, &layout).unwrap();
        assert!(!base.string_tables.device_paths.contains(&path));
        assert_eq!(mv.devices[0].rack_id.as_deref(), Some(rack.as_str()));

        mv.device_rack_placements.insert(
            path.clone(),
            fabric_model::RackPlacement {
                rack_path: rack,
                start_u: 1,
                height_u: 1,
            },
        );
        let error = build_packed_base_with_layout(&mv, &layout)
            .err()
            .expect("a declared slot needs exact source height");
        assert!(matches!(
            error,
            PackedBaseError::InvalidRackPlacement { reason }
                if reason.contains(&path) && reason.contains("must match an existing equipment owner, rack and exact height")
        ));
    }

    #[test]
    fn packed_base_retains_unplaced_inventory_without_fictional_rack_ownership() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize absent-owner fixture");
        let device = mv.devices.first_mut().expect("fixture has a device");
        let device_path = device.path.clone();
        device.rack_id = None;
        device.height_u = None;
        device.position = None;
        let layout = crate::layout::compute_layout(&mv);

        let (base, _) = build_packed_base_with_layout(&mv, &layout).unwrap();
        assert_eq!(base.unplaced_devices.len(), 1);
        assert_eq!(base.unplaced_devices[0].path, device_path);
        assert!(!base.string_tables.device_paths.contains(&device_path));
        assert_eq!(
            base.devices.len() + base.unplaced_devices.len(),
            mv.devices.len()
        );
        let mut tampered = layout.clone();
        tampered.unplaced_devices.clear();
        assert!(build_packed_base_with_layout(&mv, &tampered).is_err());
    }

    #[test]
    fn packed_cables_retain_unplaced_membership_without_geometry() {
        let mut fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .unwrap();
        let device = &mut mv.devices[0];
        let device_path = device.path.clone();
        let ports: HashSet<_> = device.all_ports().map(|p| p.path.clone()).collect();
        device.rack_id = None;
        device.position = None;
        let affected: HashSet<_> = fabric
            .connectors
            .iter_mut()
            .filter(|c| c.bind_port.as_ref().is_some_and(|p| ports.contains(p)))
            .map(|c| {
                c.position = None;
                c.id.clone()
            })
            .collect();
        assert!(!affected.is_empty());
        for connector in &mut mv.connectors {
            if affected.contains(&connector.id) {
                connector.position = None;
            }
        }
        let (base, maps) = build_packed_base(&mv).unwrap();
        let packed = build_packed_cables(&fabric.connectors, &mv, &maps)
            .expect("unplaced real cable membership must not abort the model");
        assert!(base.unplaced_devices.iter().any(|d| d.path == device_path));
        assert!(packed.cables.len() < mv.cables.len());
        assert_eq!(
            packed.cables.len() + base.unplaced_cables.len(),
            mv.cables.len()
        );
        for cable in &base.unplaced_cables {
            assert!(affected.contains(&cable.connector_a) || affected.contains(&cable.connector_b));
            assert!(!packed.cable_ids.contains(&cable.id));
        }
        let columns =
            crate::packed_soa::build_connector_columns(&fabric.connectors, &mv, &maps).unwrap();
        assert_eq!(columns.cable_ids, packed.cable_ids);
        // Two unplaced owners must remain distinct even though neither has
        // numeric rack/parent indices in the geometry table.
        let second_path = mv.devices[1].path.clone();
        mv.devices[1].rack_id = None;
        mv.devices[1].position = None;
        let (_, maps) = build_packed_base(&mv).unwrap();
        let mut conflicting = fabric
            .connectors
            .iter()
            .find(|c| affected.contains(&c.id))
            .unwrap()
            .clone();
        conflicting.parent = Some(second_path);
        assert!(matches!(
            ExactConnectorOwners::new(&mv, &maps).resolve(&conflicting),
            Err(PackedCableIdError::ConnectorOwner {
                failure: ConnectorOwnerFailure::Conflicting,
                ..
            })
        ));
    }

    #[test]
    fn packed_base_marks_missing_row_identity_unavailable() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize missing-row fixture");
        mv.racks[0].row = None;
        let layout = crate::layout::compute_layout(&mv);

        let (base, _) =
            build_packed_base_with_layout(&mv, &layout).expect("missing row is unavailable");
        assert_eq!(base.racks[0][5], -1.0);
        assert!(!base.string_tables.rows.iter().any(String::is_empty));
    }

    #[test]
    fn packed_cables_preserve_rowless_trunks_with_unavailable_route_geometry() {
        let fabric = crate::test_native::breakout();
        let mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize rowless trunk fixture");
        let (base, maps) = build_packed_base(&mv).expect("valid rowless packed base");

        assert!(
            base.racks.iter().all(|rack| rack[5] == -1.0),
            "fixture must retain honest absence of physical row identity"
        );
        let packed = build_packed_cables(&fabric.connectors, &mv, &maps)
            .expect("row absence must not erase exact cable identity");
        let columns = crate::packed_soa::build_connector_columns(&fabric.connectors, &mv, &maps)
            .expect("rowless column construction");
        let encoded_from_columns = crate::packed_soa::encode_packed_cables_from_columns(&columns)
            .expect("rowless column encoding");
        let trunk_indices = packed
            .cable_segment_type
            .iter()
            .enumerate()
            .filter_map(|(index, segment)| {
                (*segment == CableSegmentType::Trunk as u8).then_some(index)
            })
            .collect::<Vec<_>>();
        assert!(!trunk_indices.is_empty(), "fixture must contain trunks");
        assert!(
            trunk_indices
                .iter()
                .all(|&index| packed.cable_cross_x[index].is_none()),
            "rowless trunks must preserve unavailable cross-connect geometry"
        );
        assert_eq!(
            packed.cable_ids,
            mv.cables
                .iter()
                .map(|cable| cable.id.clone())
                .collect::<Vec<_>>(),
            "every materialized public cable must retain its exact ordered identity"
        );
        assert_eq!(
            encoded_from_columns,
            encode_packed_cables_binary(&packed).expect("encode row reference"),
            "the column encoding must match the row reference byte for byte"
        );

        let mut one_row_mv = mv.clone();
        one_row_mv.racks[0].row = Some("exact/authored/ROW".into());
        let one_row_missing = crate::layout::compute_layout(&one_row_mv);
        let (_base, maps) = build_packed_base_with_layout(&one_row_mv, &one_row_missing)
            .expect("one missing row remains valid packed-base evidence");
        let packed = build_packed_cables(&fabric.connectors, &one_row_mv, &maps)
            .expect("one missing row must not erase exact cable identity");
        assert!(
            packed
                .cable_segment_type
                .iter()
                .enumerate()
                .filter(|(_, segment)| **segment == CableSegmentType::Trunk as u8)
                .all(|(index, _)| packed.cable_cross_x[index].is_none()),
            "a trunk with either endpoint row unavailable has no exact crossing"
        );
    }

    #[test]
    fn packed_layout_correspondence_rejects_forged_row_for_all_map_builders() {
        let fabric = crate::test_native::breakout();
        let mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize correspondence fixture");
        let mut forged_layout = crate::layout::compute_layout(&mv);
        let rack = forged_layout
            .racks
            .first_mut()
            .expect("fixture has a positioned rack");
        let rack_id = rack.id.clone();
        rack.row = Some("forged/ROW".into());

        assert!(matches!(
            build_packed_base_with_layout(&mv, &forged_layout),
            Err(PackedBaseError::ProjectionMismatch {
                entity_kind: "rack",
                id,
                field: "row",
            }) if id == rack_id
        ));
        assert!(matches!(
            crate::packed_soa::build_packed_maps(&mv, &forged_layout),
            Err(PackedBaseError::ProjectionMismatch {
                entity_kind: "rack",
                id,
                field: "row",
            }) if id == rack_id
        ));
    }

    #[test]
    fn packed_connector_ownership_does_not_parse_misleading_dotted_bind_ports() {
        let mut fabric = crate::test_native::breakout();
        let mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults {
                skip_strands: true,
                skip_bom: true,
                ..Default::default()
            },
        )
        .expect("materialize exact-owner fixture");
        let device = mv
            .devices
            .iter()
            .find(|device| {
                device.rack_id.is_some()
                    && !matches!(device.tier.as_deref(), Some("gpu" | "nvswitch"))
            })
            .expect("external device with exact rack ownership");
        let mut misleading = fabric
            .connectors
            .iter()
            .find(|connector| connector.position.is_some())
            .expect("positioned connector template")
            .clone();
        misleading.id = fabric_model::connector_id::direct("misleading-owner", "opaque-peer");
        misleading.bind_port = Some(format!("{}.not-an-authored-port", device.path));
        misleading.parent = None;
        misleading.parent_index = None;
        misleading.mate_key = None;
        misleading.position = Some(fabric_model::PositionDef {
            x: 987.0,
            y: 654.0,
            z: 321.0,
        });
        fabric.connectors.push(misleading);

        let (_base, maps) = build_packed_base(&mv).expect("valid exact packed base");
        let owners = ExactConnectorOwners::new(&mv, &maps);
        let panel = mv.panels.first().expect("exact panel evidence");
        let mut misleading_panel = fabric.connectors[0].clone();
        misleading_panel.id = fabric_model::connector_id::panel_face(
            &format!("{}.not-an-authored-panel", panel.id),
            0,
            fabric_model::connector_id::PanelSide::Front,
        );
        misleading_panel.bind_port = None;
        misleading_panel.parent = None;
        assert!(matches!(
            owners.resolve(&misleading_panel),
            Err(PackedCableIdError::ConnectorOwner {
                failure: ConnectorOwnerFailure::Missing,
                ..
            })
        ));

        let error = build_packed_cables(&fabric.connectors, &mv, &maps)
            .expect_err("missing exact connector ownership must fail closed");
        assert!(matches!(
            error,
            PackedCableIdError::ConnectorOwner {
                failure: ConnectorOwnerFailure::Missing,
                ..
            }
        ));
    }

    #[test]
    fn ambiguous_exact_port_evidence_cannot_be_overridden_by_a_known_parent() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults {
                skip_strands: true,
                skip_bom: true,
                ..Default::default()
            },
        )
        .expect("materialize ambiguous-owner fixture");
        let external: Vec<usize> = mv
            .devices
            .iter()
            .enumerate()
            .filter(|(_, device)| {
                device.rack_id.is_some()
                    && !device.ports.is_empty()
                    && !matches!(device.tier.as_deref(), Some("gpu" | "nvswitch"))
            })
            .map(|(index, _)| index)
            .collect();
        assert!(external.len() >= 2, "fixture needs two external owners");
        let first = external[0];
        let second = external[1];
        let ambiguous_port = mv.devices[first].ports[0].clone();
        let known_parent = mv.devices[first].path.clone();
        mv.devices[second].ports.push(ambiguous_port.clone());

        let (_base, maps) = build_packed_base(&mv).expect("valid exact packed base");
        let owners = ExactConnectorOwners::new(&mv, &maps);
        let mut connector = fabric
            .connectors
            .iter()
            .find(|connector| connector.position.is_some())
            .expect("positioned connector template")
            .clone();
        connector.id = fabric_model::connector_id::direct("ambiguous-owner", "opaque-peer");
        connector.parent = Some(known_parent);
        connector.bind_port = Some(ambiguous_port.path);

        assert!(matches!(
            owners.resolve(&connector),
            Err(PackedCableIdError::ConnectorOwner {
                failure: ConnectorOwnerFailure::Ambiguous { .. },
                ..
            })
        ));

        connector.mate_key = None;
        let mut connectors = fabric.connectors.clone();
        connectors.push(connector);
        let error = build_packed_cables(&connectors, &mv, &maps)
            .expect_err("ambiguous exact connector ownership must fail closed");
        assert!(error.to_string().contains("ambiguous"));
    }

    #[test]
    fn exact_connector_owners_include_typed_compute_nvlink_ports() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults {
                skip_strands: true,
                skip_bom: true,
                ..Default::default()
            },
        )
        .expect("materialize NVLink owner fixture");
        let device = mv
            .devices
            .iter_mut()
            .find(|device| {
                device.rack_id.is_some()
                    && matches!(device.node_kind, fabric_model::schema::NodeKind::Compute)
            })
            .expect("compute device with exact rack ownership");
        let device_path = device.path.clone();
        let nvlink_path = "opaque/nvlink.owner.port".to_string();
        device.nvlink_ports.push(fabric_model::PortDef {
            index: 0,
            path: nvlink_path.clone(),
            direction: fabric_model::PortDirection::Fabric,
        });

        let (_base, maps) = build_packed_base(&mv).expect("valid exact packed base");
        let expected_device_index = maps.device_path_to_idx[device_path.as_str()];
        let owners = ExactConnectorOwners::new(&mv, &maps);
        let mut connector = fabric
            .connectors
            .iter()
            .find(|connector| connector.position.is_some())
            .expect("positioned connector template")
            .clone();
        connector.id =
            fabric_model::connector_id::ConnectorId::Opaque("opaque-nvlink-connector".into());
        connector.bind_port = Some(nvlink_path);
        connector.parent = Some(device_path);
        connector.parent_index = Some(0);

        assert_eq!(
            owners.resolve(&connector).expect("exact NVLink owner"),
            PackedConnectorOwner {
                inventory_index: mv
                    .devices
                    .iter()
                    .position(|d| d.path == mv.devices[expected_device_index].path)
                    .unwrap(),
                unplaced: false,
                rack_idx: mv.devices[expected_device_index]
                    .rack_id
                    .as_ref()
                    .and_then(|rack_id| maps.rack_id_to_idx.get(rack_id).copied()),
                parent_type: 0,
                parent_idx: Some(expected_device_index),
                internal: false,
            }
        );
    }

    #[test]
    fn packed_rows_reject_nonfinite_connector_coordinates() {
        let mut fabric = crate::test_native::breakout();
        let mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize coordinate fixture");
        let connector = fabric
            .connectors
            .iter_mut()
            .find(|connector| connector.position.is_some())
            .expect("positioned connector");
        connector.position.as_mut().unwrap().x = f64::NAN;
        let (_base, maps) = build_packed_base(&mv).expect("valid packed base");

        let error = build_packed_cables(&fabric.connectors, &mv, &maps)
            .expect_err("non-finite connector coordinates must fail closed");
        assert!(error.to_string().contains("non-finite"));
        assert!(error.to_string().contains("x"));
    }

    #[test]
    fn packed_rows_reject_incomplete_mate_groups() {
        let mut fabric = crate::test_native::breakout();
        let mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize mate fixture");
        let mut orphan = fabric
            .connectors
            .iter()
            .find(|connector| connector.position.is_some())
            .expect("positioned connector")
            .clone();
        orphan.id = fabric_model::connector_id::direct("orphan-connector", "opaque-peer");
        orphan.mate_key = Some("orphan-mate-key".to_string());
        fabric.connectors.push(orphan);
        let (_base, maps) = build_packed_base(&mv).expect("valid packed base");

        let error = build_packed_cables(&fabric.connectors, &mv, &maps)
            .expect_err("an incomplete mate group must fail closed");
        assert!(error.to_string().contains("orphan-mate-key"));
        assert!(error.to_string().contains("exactly two"));
    }

    #[test]
    fn packed_rows_reject_duplicate_connector_ids() {
        let mut fabric = crate::test_native::breakout();
        let mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize duplicate fixture");
        fabric.connectors.push(fabric.connectors[0].clone());
        let duplicate = fabric.connectors[0].id.to_string();
        let (_base, maps) = build_packed_base(&mv).expect("valid packed base");

        let error = build_packed_cables(&fabric.connectors, &mv, &maps)
            .expect_err("duplicate connector IDs must fail closed");
        assert!(error.to_string().contains("duplicate connector"));
        assert!(error.to_string().contains(&duplicate));
    }

    #[test]
    fn packed_rows_require_complete_authored_panel_wiring() {
        let fabric = crate::test_native::two_rack_panels();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize panel fixture");
        let panel = mv
            .panels
            .iter_mut()
            .find(|panel| {
                matches!(
                    panel.wiring,
                    Some(fabric_model::schema::WiringPattern::Named(
                        fabric_model::schema::WiringPatternName::StraightThrough
                    ))
                )
            })
            .expect("straight-through fixture panel");
        let panel_id = panel.id.clone();
        panel.ports_back.pop();
        let (_base, maps) = build_packed_base(&mv).expect("valid packed base");

        let error = build_packed_cables(&fabric.connectors, &mv, &maps)
            .expect_err("truncated panel wiring must fail closed");
        assert!(error.to_string().contains(&panel_id));
        assert!(error.to_string().contains("wiring"));
    }

    #[test]
    fn packed_native_ordered_panels_reject_unpopulated_capacity_instead_of_inventing_sentinels() {
        // The legacy positional (PanelFaceIds) panels tolerated declared capacity
        // beyond their connectors. Native panels are always ordered-terminal
        // panels whose lists must cover the capacity exactly, so extra capacity
        // is refused and no sentinel terminal is minted for it.
        let fabric = crate::test_native::two_rack_panels();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize partial-panel fixture");
        let panel = mv
            .panels
            .iter_mut()
            .find(|panel| {
                matches!(
                    panel.wiring,
                    Some(fabric_model::schema::WiringPattern::Named(
                        fabric_model::schema::WiringPatternName::StraightThrough
                    ))
                )
            })
            .expect("straight-through panel");
        let real_front = panel.ports_front.len();
        let real_back = panel.ports_back.len();
        panel.positions *= 2;
        panel.back_positions = Some(panel.positions);
        assert!(real_front < panel.positions as usize);
        assert!(real_back < panel.back_positions.unwrap() as usize);

        let (_base, maps) = build_packed_base(&mv).expect("valid partial-panel base");
        let error = build_packed_cables(&fabric.connectors, &mv, &maps)
            .expect_err("ordered capacity without terminals must fail closed");
        assert!(
            matches!(&error, PackedCableIdError::PanelWiring { reason, .. }
                if reason.contains("cover both face capacities")),
            "{error}"
        );
    }

    #[test]
    fn internal_filter_preserves_external_cables_independently_of_medium() {
        let fabric = crate::test_native::breakout();
        let mut mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .expect("materialize typed-kind fixture");
        let device = mv
            .devices
            .iter_mut()
            .find(|device| !device.ports.is_empty())
            .expect("device with exact ports");
        let port = device.ports[0].path.clone();

        device.tier = Some("gpu".into());
        device.node_kind = fabric_model::schema::NodeKind::Compute;
        assert!(!internal_bind_ports(&mv).contains(port.as_str()));

        let connector_index = mv
            .connectors
            .iter()
            .position(|connector| connector.bind_port.as_deref() == Some(port.as_str()))
            .expect("connector bound to exact device port");
        mv.connectors[connector_index].medium = Some(fabric_model::CableMedium::Copper);
        assert!(!internal_bind_ports(&mv).contains(port.as_str()));
        mv.connectors[connector_index].medium = Some(fabric_model::CableMedium::Fiber);

        let device = mv
            .devices
            .iter_mut()
            .find(|device| device.ports.iter().any(|candidate| candidate.path == port))
            .unwrap();
        device.tier = Some("ordinary-leaf".into());
        device.node_kind = fabric_model::schema::NodeKind::Gpu;
        assert!(!internal_bind_ports(&mv).contains(port.as_str()));
        mv.cables.clear();
        assert!(internal_bind_ports(&mv).contains(port.as_str()));
    }

    /// RT-ARCH-779: a hall chunk holds the cables and panel peers with an
    /// endpoint in the hall, plus their remote connectors, whatever the cable
    /// order. Halls [[0], [1]]; A in rack 0; B, C, D in rack 1; cables ab and
    /// bc; one panel peer (B, D).
    #[test]
    fn hall_chunk_membership_is_independent_of_cable_and_peer_order() {
        fn columns(order: [usize; 2]) -> crate::packed_soa::ConnectorColumns {
            let all = [([0, 1, 100], "ab"), ([1, 2, 200], "bc")];
            crate::packed_soa::ConnectorColumns {
                packed_count: 4,
                x: vec![0.0, 1.0, 2.0, 3.0],
                y: vec![0.0; 4],
                z: vec![0.0; 4],
                rack_idx: vec![0, 1, 1, 1],
                parent_type: vec![0, 1, 0, 1],
                parent_idx: vec![0; 4],
                cable_a: order.iter().map(|&i| all[i].0[0]).collect(),
                cable_b: order.iter().map(|&i| all[i].0[1]).collect(),
                cable_length_nm: order.iter().map(|&i| u64::from(all[i].0[2])).collect(),
                cable_ids: order.iter().map(|&i| all[i].1.to_string()).collect(),
                cable_weight_kg_per_m: vec![None, None],
                peer_front: vec![1],
                peer_back: vec![3],
                cable_segment_type: vec![3, 3],
                cable_cross_x: vec![None, None],
            }
        }
        fn decode(chunk: &[u8]) -> (Vec<String>, usize, Vec<u32>) {
            let header = decode_packed_cable_wire_header(chunk).expect("chunk header");
            let mut ids = decode_packed_cable_ids(chunk, &header).expect("chunk IDs");
            ids.sort();
            let offsets = header.section_offsets();
            let row = (offsets.cables - offsets.connectors) / header.num_connectors().max(1);
            let connectors = (0..header.num_connectors())
                .map(|index| read_wire_u32(chunk, offsets.connectors + index * row))
                .collect();
            (ids, header.num_panel_peers(), connectors)
        }
        let halls = vec![vec![0], vec![1]];
        for order in [[0, 1], [1, 0]] {
            let columns = columns(order);
            let buckets = HallBuckets::from_columns(&columns, &halls).expect("hall buckets");
            let chunk = |hall| {
                crate::packed_soa::encode_hall_chunk_from_columns(&columns, &buckets, hall)
                    .expect("hall chunk")
                    .expect("known hall")
            };
            assert_eq!(
                decode(&chunk(0)),
                (vec!["ab".to_string()], 0, vec![0, 1]),
                "hall 0, order {order:?}"
            );
            assert_eq!(
                decode(&chunk(1)),
                (
                    vec!["ab".to_string(), "bc".to_string()],
                    1,
                    vec![0, 1, 2, 3]
                ),
                "hall 1, order {order:?}"
            );
        }
    }

    /// The columns of [`test_cables_with_every_segment_type`].
    fn test_columns_with_every_segment_type() -> crate::packed_soa::ConnectorColumns {
        let rows = test_cables_with_every_segment_type();
        crate::packed_soa::ConnectorColumns {
            packed_count: rows.connectors.len(),
            x: rows.connectors.iter().map(|row| row[0] as f32).collect(),
            y: rows.connectors.iter().map(|row| row[1] as f32).collect(),
            z: rows.connectors.iter().map(|row| row[2] as f32).collect(),
            rack_idx: rows.connectors.iter().map(|row| row[3] as u32).collect(),
            parent_type: rows.connectors.iter().map(|row| row[4] as u8).collect(),
            parent_idx: rows.connectors.iter().map(|row| row[5] as u32).collect(),
            cable_a: rows.cables.iter().map(|row| row[0] as u32).collect(),
            cable_b: rows.cables.iter().map(|row| row[1] as u32).collect(),
            cable_length_nm: rows.cables.iter().map(|row| row[2] as u64).collect(),
            cable_ids: rows.cable_ids,
            cable_weight_kg_per_m: rows.cable_weight_kg_per_m,
            peer_front: rows.panel_peers.iter().map(|peer| peer[0]).collect(),
            peer_back: rows.panel_peers.iter().map(|peer| peer[1]).collect(),
            cable_segment_type: rows.cable_segment_type,
            cable_cross_x: rows.cable_cross_x,
        }
    }

    fn test_cables_with_every_segment_type() -> PackedCables {
        PackedCables {
            connectors: vec![
                [1.0, 2.0, 3.0, 0.0, 0.0, 0.0],
                [4.0, 5.0, 6.0, 1.0, 1.0, 0.0],
            ],
            cables: vec![
                [0.0, 1.0, 1_000_000_000.0],
                [0.0, 1.0, 2_000_000_000.0],
                [0.0, 1.0, 3_000_000_000.0],
                [0.0, 1.0, 4_000_000_000.0],
                [0.0, 1.0, 5_000_000_000.0],
            ],
            panel_peers: Vec::new(),
            cable_segment_type: vec![0, 1, 2, 3, 255],
            cable_cross_x: vec![None, Some(12.5), None, Some(24.5), None],
            cable_weight_kg_per_m: vec![
                Some(0.5),
                Some(0.25),
                Some(0.125),
                Some(0.75),
                Some(0.375),
            ],
            cable_ids: vec![
                "opaque-mate-key".to_string(),
                "patch.src.fabric.segment42".to_string(),
                "trunk.fabric.segment42".to_string(),
                "光繊維.α".to_string(),
                "direct-without-digits".to_string(),
            ],
        }
    }

    #[test]
    fn packed_cable_binary_carries_exact_row_aligned_utf8_ids() {
        let encoded = encode_packed_cables_binary(&test_cables_with_every_segment_type())
            .expect("encode exact cable IDs");
        let header = decode_packed_cable_wire_header(&encoded).expect("decode header");
        let offsets = header.section_offsets();
        let id_offsets = (0..=header.num_cables)
            .map(|index| read_wire_u32(&encoded, offsets.cable_id_offsets + index * 4) as usize)
            .collect::<Vec<_>>();
        let ids = id_offsets
            .windows(2)
            .map(|window| {
                std::str::from_utf8(
                    &encoded
                        [offsets.cable_id_bytes + window[0]..offsets.cable_id_bytes + window[1]],
                )
                .expect("exact UTF-8")
            })
            .collect::<Vec<_>>();

        assert_eq!(ids, test_cables_with_every_segment_type().cable_ids);
    }

    #[test]
    fn packed_wire_preserves_optional_cross_x_and_weight_without_numeric_sentinels() {
        let mut cables = test_cables_with_every_segment_type();
        cables.cable_weight_kg_per_m[2] = None;
        let encoded = encode_packed_cables_binary(&cables).expect("encode optional columns");
        let header = decode_packed_cable_wire_header(&encoded).expect("validate payload");
        let (cross_x, weights) = decode_packed_cable_optional_columns(&encoded, &header)
            .expect("decode optional columns");

        assert_eq!(cross_x, cables.cable_cross_x);
        assert_eq!(weights, cables.cable_weight_kg_per_m);
        assert_eq!(weights[2], None);
    }

    #[test]
    fn packed_cable_encoder_rejects_duplicate_public_ids() {
        let mut cables = test_cables_with_every_segment_type();
        cables.cable_ids[4] = cables.cable_ids[0].clone();

        let error = encode_packed_cables_binary(&cables)
            .expect_err("duplicate public IDs make packed lookup ambiguous");
        assert!(matches!(
            error,
            PackedCableIdError::Duplicate {
                ref cable_id,
                first_index: 0,
                duplicate_index: 4,
            } if cable_id == "opaque-mate-key"
        ));
    }

    #[test]
    fn exact_cable_id_wire_sections_stay_within_documented_scale_budget() {
        let cable_ids = (0..100_000)
            .map(|index| format!("semantic-cable-{index:08}"))
            .collect::<Vec<_>>();
        let (offsets_len, bytes_len) = cable_id_section_lengths(&cable_ids)
            .expect("representative exact ID index fits the contract");

        assert_eq!(offsets_len, (cable_ids.len() + 1) * 4);
        assert_eq!(bytes_len, cable_ids.iter().map(String::len).sum::<usize>());
        assert!(
            (offsets_len + bytes_len) / cable_ids.len() <= 32,
            "wire budget is four offset bytes plus exact UTF-8 bytes per cable"
        );
    }

    #[test]
    fn packed_cable_binary_has_a_versioned_self_describing_header() {
        let encoded = encode_packed_cables_binary(&test_cables_with_every_segment_type())
            .expect("encode fixture");

        assert_eq!(&encoded[0..4], b"RTCB", "wire magic");
        assert_eq!(u16::from_le_bytes([encoded[4], encoded[5]]), 1);
        assert_eq!(encoded[6], 1, "full packed-cable payload kind");
        assert_eq!(encoded[7], 0b0001_1111, "required section flags");
        assert_eq!(
            u32::from_le_bytes(encoded[8..12].try_into().unwrap()),
            60,
            "header length"
        );
        assert_eq!(
            u32::from_le_bytes(encoded[12..16].try_into().unwrap()) as usize,
            encoded.len(),
            "declared total length"
        );
        assert_eq!(u32::from_le_bytes(encoded[16..20].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(encoded[20..24].try_into().unwrap()), 5);
        assert_eq!(u32::from_le_bytes(encoded[24..28].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(encoded[28..32].try_into().unwrap()), 48);
        assert_eq!(u32::from_le_bytes(encoded[32..36].try_into().unwrap()), 80);
        assert_eq!(u32::from_le_bytes(encoded[36..40].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(encoded[40..44].try_into().unwrap()), 8);
        assert_eq!(u32::from_le_bytes(encoded[44..48].try_into().unwrap()), 21);
        assert_eq!(u32::from_le_bytes(encoded[48..52].try_into().unwrap()), 21);
        assert_eq!(u32::from_le_bytes(encoded[52..56].try_into().unwrap()), 24);
        assert_eq!(
            u32::from_le_bytes(encoded[56..60].try_into().unwrap()) as usize,
            test_cables_with_every_segment_type()
                .cable_ids
                .iter()
                .map(String::len)
                .sum::<usize>()
        );
    }

    #[test]
    fn mixed_rows_preserve_u32_ordinals_above_f32_exact_range() {
        let connector_global = 3_000_000_001u32;
        let rack_idx = 16_777_217u32;
        let parent_idx = 4_000_000_001u32;
        let endpoint_a = 16_777_219u32;
        let endpoint_b = 3_500_000_003u32;
        let length_nm = 4_000_000_005u32;
        let cable_ids = vec!["wide-ordinal-cable".to_string()];
        let (_, id_bytes_len) = cable_id_section_lengths(&cable_ids).unwrap();
        let lengths =
            packed_cable_section_lengths(PackedCablePayloadKind::HallChunk, 1, 1, 0, id_bytes_len)
                .unwrap();
        let mut bytes = Vec::new();
        write_packed_cable_wire_header(
            &mut bytes,
            PackedCablePayloadKind::HallChunk,
            [1, 1, 0],
            lengths,
        )
        .unwrap();
        bytes.extend_from_slice(&connector_global.to_le_bytes());
        append_packed_connector_wire_row(
            &mut bytes,
            &[
                1.0,
                2.0,
                3.0,
                f64::from(rack_idx),
                0.0,
                f64::from(parent_idx),
            ],
        )
        .unwrap();
        append_packed_cable_wire_row(
            &mut bytes,
            &[
                f64::from(endpoint_a),
                f64::from(endpoint_b),
                f64::from(length_nm),
            ],
            &cable_ids[0],
        )
        .unwrap();
        append_segment_codes(&mut bytes, &[CableSegmentType::Direct as u8], 1).unwrap();
        append_packed_optional_f32_section(&mut bytes, &[None], "cross_x", false).unwrap();
        append_packed_optional_f32_section(&mut bytes, &[None], "weight_kg_per_m", true).unwrap();
        append_packed_cable_id_sections(&mut bytes, &cable_ids).unwrap();

        let header = decode_packed_cable_wire_header(&bytes).expect("mixed row validates");
        let offsets = header.section_offsets();
        assert_eq!(read_wire_u32(&bytes, offsets.connectors), connector_global);
        assert_eq!(read_wire_u32(&bytes, offsets.connectors + 16), rack_idx);
        assert_eq!(read_wire_u32(&bytes, offsets.connectors + 24), parent_idx);
        assert_eq!(read_wire_u32(&bytes, offsets.cables), endpoint_a);
        assert_eq!(read_wire_u32(&bytes, offsets.cables + 4), endpoint_b);
        assert_eq!(read_wire_u32(&bytes, offsets.cables + 8), length_nm);
    }

    #[test]
    fn packed_cable_binary_preserves_all_explicit_segment_codes() {
        let encoded = encode_packed_cables_binary(&test_cables_with_every_segment_type())
            .expect("encode fixture");
        let segment_offset = 60 + 48 + 80;

        assert_eq!(
            &encoded[segment_offset..segment_offset + 5],
            &[0, 1, 2, 3, 255]
        );
    }

    #[test]
    fn rust_encoder_matches_cross_language_golden() {
        let encoded = encode_packed_cables_binary(&test_cables_with_every_segment_type())
            .expect("encode fixture");
        let golden: Vec<u8> =
            serde_json::from_str(include_str!("../tests/fixtures/packed-cables.json"))
                .expect("valid packed-cable golden JSON");

        assert_eq!(encoded, golden);
        assert_eq!(
            crate::packed_soa::encode_packed_cables_from_columns(
                &test_columns_with_every_segment_type()
            )
            .expect("encode column fixture"),
            golden,
            "the production column encoder must match the cross-language golden"
        );
    }

    #[test]
    fn packed_cable_decoder_rejects_unknown_version_truncation_and_invalid_codes() {
        let encoded = encode_packed_cables_binary(&test_cables_with_every_segment_type())
            .expect("encode fixture");

        assert_eq!(PACKED_CABLE_WIRE_VERSION, 1);
        decode_packed_cable_wire_header(&encoded).expect("a v1 payload is read");
        for other in [0u16, 2, 4, 5] {
            let mut unknown_version = encoded.clone();
            unknown_version[4..6].copy_from_slice(&other.to_le_bytes());
            assert_eq!(
                decode_packed_cable_wire_header(&unknown_version)
                    .unwrap_err()
                    .to_string(),
                format!("unsupported packed-cable wire format: found {other}, accepted 1")
            );
        }

        let truncated = &encoded[..encoded.len() - 1];
        assert!(decode_packed_cable_wire_header(truncated)
            .unwrap_err()
            .to_string()
            .contains("length mismatch"));

        let mut invalid_code = encoded;
        let segment_offset = PACKED_CABLE_WIRE_HEADER_LEN + 48 + 80;
        invalid_code[segment_offset] = 42;
        assert!(decode_packed_cable_wire_header(&invalid_code)
            .unwrap_err()
            .to_string()
            .contains("segment code 42"));
    }

    #[test]
    fn cable_id_decoder_rejects_a_forged_header_without_slicing_or_panicking() {
        let encoded = encode_packed_cables_binary(&test_cables_with_every_segment_type())
            .expect("encode fixture");
        let mut forged = decode_packed_cable_wire_header(&encoded).expect("validated header");
        forged.cable_id_offsets_len = usize::MAX;

        let error = decode_packed_cable_ids(&encoded, &forged)
            .expect_err("opaque decoded headers must match the payload being decoded");
        assert!(error.to_string().contains("does not describe this payload"));
    }

    #[test]
    fn packed_cable_encoder_rejects_invalid_segment_codes_without_panicking() {
        let mut cables = test_cables_with_every_segment_type();
        cables.cable_segment_type[0] = 42;
        let error = encode_packed_cables_binary(&cables)
            .expect_err("invalid segment codes must be typed encoder failures");
        assert!(matches!(
            error,
            PackedCableIdError::InvalidSegmentCode {
                row_index: 0,
                code: 42
            }
        ));
    }

    #[test]
    fn packed_cable_encoder_rejects_claimed_column_length_mismatches() {
        for (column, mutate) in [
            (
                "segment_type",
                (|cables: &mut PackedCables| {
                    cables.cable_segment_type.pop();
                }) as fn(&mut PackedCables),
            ),
            ("cross_x", |cables: &mut PackedCables| {
                cables.cable_cross_x.pop();
            }),
            ("weight_kg_per_m", |cables: &mut PackedCables| {
                cables.cable_weight_kg_per_m.pop();
            }),
        ] {
            let mut cables = test_cables_with_every_segment_type();
            mutate(&mut cables);
            let error = encode_packed_cables_binary(&cables)
                .expect_err("presence flags require exact column lengths");
            assert!(matches!(
                error,
                PackedCableIdError::ColumnCountMismatch {
                    column: actual,
                    cable_rows: 5,
                    column_rows: 4,
                } if actual == column
            ));
        }
    }

    #[test]
    fn packed_cable_header_rejects_invalid_public_inputs_without_panicking() {
        let lengths = packed_cable_section_lengths(PackedCablePayloadKind::Full, 2, 5, 0, 10)
            .expect("small representable lengths");
        let mut nonempty = vec![0];
        assert!(matches!(
            write_packed_cable_wire_header(
                &mut nonempty,
                PackedCablePayloadKind::Full,
                [2, 5, 0],
                lengths,
            ),
            Err(PackedCableIdError::HeaderBufferNotEmpty)
        ));

        let mut wrong_lengths = lengths;
        wrong_lengths[0] += 4;
        assert!(matches!(
            write_packed_cable_wire_header(
                &mut Vec::new(),
                PackedCablePayloadKind::Full,
                [2, 5, 0],
                wrong_lengths,
            ),
            Err(PackedCableIdError::SectionLengthMismatch)
        ));
    }

    #[test]
    fn packed_base_counts_match_packed_cables_when_panel_lacks_3d_position() {
        let (connectors, mut mv, _) = ordered_panel_fixture();
        // Panel 0 loses its 3D position while connectors still carry positions.
        mv.panels[0].position_3d = None;
        let (base, maps) = build_packed_base(&mv).unwrap();
        let packed = build_packed_cables(&connectors, &mv, &maps).unwrap();
        assert_eq!(base.counts.connectors, packed.connectors.len());
        assert_eq!(base.counts.cables, packed.cables.len());
    }

    #[test]
    fn packed_base_separates_row_extents_by_hall() {
        let (connectors, mut mv) = breakout_fixture();
        assert!(mv.racks.len() >= 2);
        mv.racks[0].hall_id = Some("hall_a".into());
        mv.racks[0].row = Some("r0".into());
        mv.racks[0].position_3d.as_mut().unwrap().x = 0.0;
        mv.racks[1].hall_id = Some("hall_a".into());
        mv.racks[1].row = Some("r1".into());
        mv.racks[1].position_3d.as_mut().unwrap().x = 2.0;

        let mut other_hall_rack = mv.racks[0].clone();
        other_hall_rack.id = "hall_b/rack0".into();
        other_hall_rack.hall_id = Some("hall_b".into());
        other_hall_rack.row = Some("r0".into());
        other_hall_rack.position_3d.as_mut().unwrap().x = 100.0;
        mv.racks.push(other_hall_rack);

        let (_, maps) = build_packed_base(&mv).unwrap();
        let packed = build_packed_cables(&connectors, &mv, &maps).unwrap();
        let cross_xs: Vec<f32> = packed.cable_cross_x.iter().filter_map(|x| *x).collect();
        assert!(!cross_xs.is_empty());
        // hall_a r0 is at x=0 and r1 is at x=2 => cross_x must be 1.0, not pulled to 2.0 by hall_b/r0 at x=100.
        for cross_x in cross_xs {
            assert!(
                (cross_x - 1.0).abs() < 1e-4,
                "expected hall_a cross_x == 1.0, got {cross_x}"
            );
        }
    }
}
