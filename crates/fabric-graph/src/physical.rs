//! Physical fiber model with proper composition.
//!
//! The hierarchy is built from composition:
//!
//! ```text
//! Position (single fiber, the graph edge)
//!   ├── end_a: ConnectorPosition (connector + position index)
//!   └── end_b: ConnectorPosition (connector + position index)
//!
//! Connector (ordered set of positions for strand ends)
//!   ├── connector_type: MPO8, MPO12, MPO24, LC_Duplex, ...
//!   ├── positions: [Option<PositionEnd>; capacity]
//!   └── location: where physically mounted
//!
//! Cable (physical assembly)
//!   ├── strands: Vec<PositionId>
//!   ├── connector_a: ConnectorId
//!   └── connector_b: ConnectorId
//!
//! Bundle (abstract grouping for failure domains)
//!   └── cables: Vec<CableId>
//! ```
//!
//! This model correctly handles:
//! - Standard trunk cables (MPO-12 ↔ MPO-12)
//! - Breakout routing through typed panel/cassette crossings between binary
//!   cable segments
//! - Patch panels (back-to-back connectors)
//! - Cascaded connections through multiple connectors
//!
//! A multi-ended passive cable assembly with one shared inventory/failure
//! identity is not represented by [`Cable`]. Such an assembly needs its own
//! typed model rather than weakening the exact two-end cable invariant.

use bytemuck::{Pod, Zeroable};
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::fmt;

/// Version of the persisted cable/connector/bundle stable-ID derivation.
pub const PHYSICAL_ID_DERIVATION_VERSION: u32 = 1;

fn derive_physical_id(domain: &[u8], canonical_name: &str) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update(canonical_name.as_bytes());
    let digest = hasher.finalize();
    u64::from_be_bytes(
        digest[..8]
            .try_into()
            .expect("SHA-256 always has at least eight bytes"),
    )
}

fn serialize_physical_id<S>(raw: u64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_str(&format!("{raw:016x}"))
}

fn deserialize_physical_id<'de, D>(kind: &'static str, deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    if value.len() != 16
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(de::Error::custom(format!(
            "{kind} must be exactly 16 hexadecimal characters"
        )));
    }
    u64::from_str_radix(&value, 16).map_err(de::Error::custom)
}

// ============================================================================
// Identifiers
// ============================================================================

/// Unique identifier for a physical position (one graph edge).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Pod, Zeroable)]
#[repr(transparent)]
pub struct PositionId(u64);

impl PositionId {
    /// Derive a stable strand identity from its canonical cable identity and
    /// explicit position within that cable.
    pub fn from_cable_position(cable_name: &str, position_in_cable: u16) -> Self {
        const DOMAIN: &[u8] = b"computwin.physical.strand-id.v1\0";
        let mut hasher = Sha256::new();
        hasher.update(DOMAIN);
        hasher.update(cable_name.as_bytes());
        hasher.update(position_in_cable.to_be_bytes());
        let digest = hasher.finalize();
        Self(u64::from_be_bytes(
            digest[..8]
                .try_into()
                .expect("SHA-256 always has at least eight bytes"),
        ))
    }

    pub(crate) const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl Serialize for PositionId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serialize_physical_id(self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for PositionId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserialize_physical_id("strand ID", deserializer).map(Self)
    }
}

impl fmt::Debug for PositionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Position({:016x})", self.0)
    }
}

/// Unique identifier for a connector.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Pod, Zeroable)]
#[repr(transparent)]
pub struct ConnectorId(u64);

impl ConnectorId {
    /// Derive the stable connector identity from canonical source identity.
    pub fn from_name(name: &str) -> Self {
        const DOMAIN: &[u8] = b"computwin.physical.connector-id.v1\0";
        Self(derive_physical_id(DOMAIN, name))
    }

    pub(crate) const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl Serialize for ConnectorId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serialize_physical_id(self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for ConnectorId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserialize_physical_id("connector ID", deserializer).map(Self)
    }
}

impl fmt::Debug for ConnectorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Conn({:016x})", self.0)
    }
}

impl fmt::Display for ConnectorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CONN-{:016X}", self.0)
    }
}

/// Unique identifier for a cable.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Pod, Zeroable)]
#[repr(transparent)]
pub struct CableId(u64);

impl CableId {
    /// Derive the stable cable identity from canonical source identity.
    pub fn from_name(name: &str) -> Self {
        const DOMAIN: &[u8] = b"computwin.physical.cable-id.v1\0";
        Self(derive_physical_id(DOMAIN, name))
    }

    pub(crate) const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl Serialize for CableId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serialize_physical_id(self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for CableId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserialize_physical_id("cable ID", deserializer).map(Self)
    }
}

impl fmt::Debug for CableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Cable({:016x})", self.0)
    }
}

impl fmt::Display for CableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CAB-{:016X}", self.0)
    }
}

/// Dense graph-local ordinal for a cable registry row.
///
/// This is deliberately not constructible from a stable [`CableId`]. Stable
/// identities and compact array/bitmap coordinates are separate domains.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Pod, Zeroable)]
#[repr(transparent)]
pub struct CableOrdinal(u32);

impl CableOrdinal {
    pub(crate) const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// Unique identifier for a bundle.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Pod, Zeroable)]
#[repr(transparent)]
pub struct BundleId(u64);

impl BundleId {
    /// Derive the stable bundle identity from canonical source identity.
    pub fn from_name(name: &str) -> Self {
        const DOMAIN: &[u8] = b"computwin.physical.bundle-id.v1\0";
        Self(derive_physical_id(DOMAIN, name))
    }

    pub(crate) const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl Serialize for BundleId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serialize_physical_id(self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for BundleId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserialize_physical_id("bundle ID", deserializer).map(Self)
    }
}

impl fmt::Debug for BundleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bundle({:016x})", self.0)
    }
}

// ============================================================================
// Connector Types
// ============================================================================

/// Physical connector type with its capacity (number of positions).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConnectorType {
    /// Single fiber (e.g., FC, SC simplex)
    Simplex,
    /// Dual fiber (e.g., LC Duplex, SC Duplex)
    LcDuplex,
    /// Dual fiber compact (CS connector, emerging high-density)
    Cs,
    /// Dual fiber miniature (MDC / Senko Mini Duplex Connector)
    Mdc,
    /// Dual-fiber SN very-small-form-factor connector
    Sn,
    /// MPO/MTP-8 (8 fibers)
    Mpo8,
    /// MPO/MTP-12 (12 fibers) - most common for 100G/400G
    Mpo12,
    /// MPO/MTP-16 (16 fibers)
    Mpo16,
    /// MMC-16 (16 fibers) - Multi-fiber Mini Connector for 800G+
    Mmc16,
    /// MPO/MTP-24 (24 fibers) - common for 400G+
    Mpo24,
    /// MPO/MTP-32 (32 fibers)
    Mpo32,
    /// Custom connector with specified capacity
    Custom(u8),
}

impl ConnectorType {
    /// Number of positions (strand ends) this connector type can hold.
    pub fn capacity(self) -> u8 {
        match self {
            Self::Simplex => 1,
            Self::LcDuplex => 2,
            Self::Cs => 2,
            Self::Mdc => 2,
            Self::Sn => 2,
            Self::Mpo8 => 8,
            Self::Mpo12 => 12,
            Self::Mpo16 => 16,
            Self::Mmc16 => 16,
            Self::Mpo24 => 24,
            Self::Mpo32 => 32,
            Self::Custom(n) => n,
        }
    }

    /// Create from capacity.
    pub fn from_capacity(n: u8) -> Self {
        match n {
            1 => Self::Simplex,
            2 => Self::LcDuplex,
            8 => Self::Mpo8,
            12 => Self::Mpo12,
            16 => Self::Mpo16,
            24 => Self::Mpo24,
            32 => Self::Mpo32,
            _ => Self::Custom(n),
        }
    }

    /// Parse from string (e.g., "MPO12", "LC", "mpo-24", "MMC16", "Strands48").
    pub fn from_str(s: &str) -> Option<Self> {
        let s = s.to_uppercase().replace('-', "").replace('_', "");
        match s.as_str() {
            "SIMPLEX" | "FC" | "SC" => Some(Self::Simplex),
            "LC" | "LCDUPLEX" | "DUPLEX" => Some(Self::LcDuplex),
            "CS" | "COMPACTSIMPLEX" => Some(Self::Cs),
            "MDC" | "MINIDUPLEX" => Some(Self::Mdc),
            "SN" | "SINGLENANO" | "SNNANO" => Some(Self::Sn),
            "MPO8" | "MTP8" => Some(Self::Mpo8),
            "MPO12" | "MTP12" => Some(Self::Mpo12),
            "MPO16" | "MTP16" => Some(Self::Mpo16),
            "MMC16" => Some(Self::Mmc16),
            "MPO24" | "MTP24" => Some(Self::Mpo24),
            "MPO32" | "MTP32" => Some(Self::Mpo32),
            _ => parse_custom_connector_type(&s),
        }
    }

    /// Human-readable display name for this connector type.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Simplex => "Simplex (FC/SC)",
            Self::LcDuplex => "LC Duplex",
            Self::Cs => "CS (Compact Simplex)",
            Self::Mdc => "MDC (Mini Duplex)",
            Self::Sn => "SN (duplex)",
            Self::Mpo8 => "MPO-8",
            Self::Mpo12 => "MPO-12",
            Self::Mpo16 => "MPO-16",
            Self::Mmc16 => "MMC-16",
            Self::Mpo24 => "MPO-24",
            Self::Mpo32 => "MPO-32",
            Self::Custom(n) => {
                // Can't return dynamic string from &'static str
                // Callers needing custom display should handle this variant
                if n == 0 {
                    "Custom(0)"
                } else {
                    "Custom"
                }
            }
        }
    }
}

fn parse_custom_connector_type(normalized: &str) -> Option<ConnectorType> {
    for prefix in ["CUSTOM", "STRANDS"] {
        if let Some(raw) = normalized.strip_prefix(prefix) {
            let capacity = raw.parse::<u8>().ok()?;
            if capacity > 0 {
                return Some(ConnectorType::Custom(capacity));
            }
        }
    }
    None
}

// ============================================================================
// Position (atomic fiber)
// ============================================================================

/// Which end of a physical position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PositionEndpoint {
    A,
    B,
}

/// A position within a connector where a strand end terminates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConnectorPosition {
    /// Which connector
    pub connector_id: ConnectorId,
    /// Position index within the connector (0-based)
    pub position: u8,
}

impl ConnectorPosition {
    pub fn new(connector_id: ConnectorId, position: u8) -> Self {
        Self {
            connector_id,
            position,
        }
    }
}

/// Reference to one end of a strand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PositionEnd {
    /// Which strand
    pub strand_id: PositionId,
    /// Which end (A or B)
    pub endpoint: PositionEndpoint,
}

/// Operational status of a strand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum StrandStatus {
    #[default]
    Active = 0,
    Degraded = 1,
    Failed = 2,
    Maintenance = 3,
}

impl StrandStatus {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Active),
            1 => Some(Self::Degraded),
            2 => Some(Self::Failed),
            3 => Some(Self::Maintenance),
            _ => None,
        }
    }

    pub fn is_usable(self) -> bool {
        matches!(self, Self::Active | Self::Degraded)
    }
}

/// One physical position: an ordered continuity relation and graph edge.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Position {
    /// Unique identifier
    pub id: PositionId,
    /// Where end A terminates
    pub end_a: ConnectorPosition,
    /// Where end B terminates  
    pub end_b: ConnectorPosition,
    /// Which cable this strand belongs to
    pub cable_id: CableId,
    /// Exact length in nanometers (RT-ARCH-797)
    pub length_nm: u64,
    /// Wavelength in nm (for WDM systems)
    pub wavelength_nm: Option<u16>,
    /// Current status
    pub status: StrandStatus,
}

impl Position {
    /// Get the connector position for a given endpoint.
    pub fn endpoint(&self, which: PositionEndpoint) -> &ConnectorPosition {
        match which {
            PositionEndpoint::A => &self.end_a,
            PositionEndpoint::B => &self.end_b,
        }
    }

    /// Get the other end given one connector.
    pub fn other_end(&self, connector_id: ConnectorId) -> Option<&ConnectorPosition> {
        if self.end_a.connector_id == connector_id {
            Some(&self.end_b)
        } else if self.end_b.connector_id == connector_id {
            Some(&self.end_a)
        } else {
            None
        }
    }
}

// ============================================================================
// Connector
// ============================================================================

/// A physical connector - an ordered set of positions for strand ends.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Connector {
    /// Unique identifier
    pub id: ConnectorId,
    /// Human-readable name/label
    pub name: String,
    /// Type determines capacity
    pub connector_type: ConnectorType,
    /// Position ends in each position (None = empty position)
    pub positions: Vec<Option<PositionEnd>>,
    /// Physical location (e.g., "Rack-A1.Panel-3.Port-7")
    pub location: String,
}

impl Connector {
    /// Create a new empty connector.
    pub fn new(
        id: ConnectorId,
        name: impl Into<String>,
        connector_type: ConnectorType,
        location: impl Into<String>,
    ) -> Self {
        let capacity = connector_type.capacity() as usize;
        Self {
            id,
            name: name.into(),
            connector_type,
            positions: vec![None; capacity],
            location: location.into(),
        }
    }

    /// Capacity (number of positions).
    pub fn capacity(&self) -> usize {
        self.positions.len()
    }

    /// Number of occupied positions.
    pub fn occupied_count(&self) -> usize {
        self.positions.iter().filter(|p| p.is_some()).count()
    }

    /// Check if a position is occupied.
    pub fn is_occupied(&self, position: u8) -> bool {
        self.positions
            .get(position as usize)
            .map_or(false, |p| p.is_some())
    }

    /// Get the strand end at a position.
    pub fn strand_at(&self, position: u8) -> Option<&PositionEnd> {
        self.positions.get(position as usize)?.as_ref()
    }

    /// Set a strand end at a position.
    pub fn set_position(
        &mut self,
        position: u8,
        strand_end: PositionEnd,
    ) -> Result<(), &'static str> {
        if position as usize >= self.positions.len() {
            return Err("Position out of range");
        }
        if self.positions[position as usize].is_some() {
            return Err("Position already occupied");
        }
        self.positions[position as usize] = Some(strand_end);
        Ok(())
    }

    /// Iterate over all occupied positions.
    pub fn occupied_positions(&self) -> impl Iterator<Item = (u8, &PositionEnd)> {
        self.positions
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.as_ref().map(|se| (i as u8, se)))
    }
}

// ============================================================================
// Polarity
// ============================================================================

/// TIA-568 cable polarity type.
///
/// Polarity defines how fiber positions at end A map to positions at end B.
/// Correct polarity ensures Tx-to-Rx alignment without manual re-pinning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PolarityType {
    /// TIA-568 Method A — straight-through: position 1→1, 2→2, ..., N→N.
    TypeA,
    /// TIA-568 Method B — reversed: position 1→N, 2→(N-1), ..., N→1.
    TypeB,
    /// TIA-568 Method C — pair-flip: 1→2, 2→1, 3→4, 4→3, ...
    TypeC,
}

/// Derive polarity from a set of (end_a_position, end_b_position) pairs.
///
/// Returns `Some(PolarityType)` if the mapping matches a known TIA-568 polarity,
/// `None` if the mapping is non-standard or the input is empty.
pub fn detect_polarity(positions: &[(u8, u8)]) -> Option<PolarityType> {
    if positions.is_empty() {
        return None;
    }

    let n = positions.len() as u8;

    // Check TypeA: straight-through (a_pos == b_pos for all pairs)
    let is_type_a = positions.iter().all(|&(a, b)| a == b);
    if is_type_a {
        return Some(PolarityType::TypeA);
    }

    // Check TypeB: reversed (a_pos + b_pos == max_position for all pairs)
    // Positions are 0-based, so max_position = n - 1
    let max_pos = n - 1;
    let is_type_b = positions.iter().all(|&(a, b)| a + b == max_pos);
    if is_type_b {
        return Some(PolarityType::TypeB);
    }

    // Check TypeC: pair-flip (even positions swap: 0↔1, 2↔3, 4↔5, ...)
    // Requires even count
    if n % 2 == 0 {
        let is_type_c = positions
            .iter()
            .all(|&(a, b)| if a % 2 == 0 { b == a + 1 } else { b == a - 1 });
        if is_type_c {
            return Some(PolarityType::TypeC);
        }
    }

    None
}

// ============================================================================
// Cable
// ============================================================================

/// A physical cable - strands bundled together with connectors at each end.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cable {
    /// Unique identifier
    pub id: CableId,
    /// Human-readable name/label (e.g., "CAB-R1-R2-001")
    pub name: String,
    /// Connector at end A
    pub connector_a: ConnectorId,
    /// Connector at end B
    pub connector_b: ConnectorId,
    /// Position IDs in this cable
    #[serde(rename = "positions")]
    pub strands: Vec<PositionId>,
    pub medium: CableMedium,
    /// Bundle this cable belongs to (if any)
    pub bundle_id: Option<BundleId>,
    /// Exact total length in nanometers (RT-ARCH-797)
    pub length_nm: u64,
    /// Cable part number / type description
    pub part_number: Option<String>,
    /// Cable polarity type (TIA-568 Method A/B/C)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity: Option<PolarityType>,
}

impl Cable {
    pub fn positions(&self) -> &[PositionId] {
        &self.strands
    }
    pub fn position_count(&self) -> usize {
        self.strands.len()
    }

    /// Number of strands in this cable.
    pub fn strand_count(&self) -> usize {
        self.strands.len()
    }

    /// Get the other connector given one end.
    pub fn other_connector(&self, connector_id: ConnectorId) -> Option<ConnectorId> {
        if self.connector_a == connector_id {
            Some(self.connector_b)
        } else if self.connector_b == connector_id {
            Some(self.connector_a)
        } else {
            None
        }
    }
}

// ============================================================================
// Bundle
// ============================================================================

/// Type of bundle (why cables are grouped).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BundleType {
    /// Physical conduit
    #[default]
    Conduit,
    /// Cable tray section
    CableTray,
    /// Pathway between locations
    Pathway,
    /// Logical grouping
    Logical,
    /// Redundancy group (cables that should fail independently)
    RedundancyGroup,
}

/// An abstract grouping of cables.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bundle {
    /// Unique identifier
    pub id: BundleId,
    /// Human-readable name
    pub name: String,
    /// Type of grouping
    pub bundle_type: BundleType,
    /// Cable IDs in this bundle
    pub cables: Vec<CableId>,
    /// Physical location/path description
    pub location: Option<String>,
    /// Description
    pub description: Option<String>,
}

impl Bundle {
    pub fn cable_count(&self) -> usize {
        self.cables.len()
    }
}

// ============================================================================
// Packed binary formats
// ============================================================================

/// Packed strand data for binary storage (48 bytes).
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct PackedPosition {
    /// Position ID
    pub id: u64,
    /// End A: connector_id
    pub end_a_connector: u64,
    /// End B: connector_id
    pub end_b_connector: u64,
    /// Cable ID
    pub cable_id: u64,
    /// Exact length in nanometers (RT-ARCH-797)
    pub length_nm: u64,
    /// Stable position within the canonical cable identity.
    pub position_in_cable: u16,
    /// End A: position
    pub end_a_position: u8,
    /// End B: position
    pub end_b_position: u8,
    /// Status
    pub status: u8,
    pub _reserved: [u8; 3],
}

/// Packed connector data for binary storage (24 bytes).
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct PackedConnector {
    /// Connector ID
    pub id: u64,
    /// First strand index (for looking up strands in this connector)
    pub strand_start: u32,
    /// Position count
    pub strand_count: u32,
    /// Connector type (capacity encoded)
    pub connector_type: u8,
    /// Number of occupied positions
    pub occupied: u8,
    pub _reserved: [u8; 6],
}

/// Packed cable data for binary storage (48 bytes).
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct PackedCable {
    /// Cable ID
    pub id: u64,
    /// Connector A
    pub connector_a: u64,
    /// Connector B
    pub connector_b: u64,
    /// Bundle ID. `has_bundle` carries optionality; the numeric value is never a sentinel.
    pub bundle_id: u64,
    /// Exact length in nanometers (RT-ARCH-797).
    pub length_nm: u64,
    /// First strand index
    pub strand_start: u32,
    /// Position count
    pub strand_count: u16,
    /// Whether `bundle_id` is present.
    pub has_bundle: u8,
    pub medium: u8,
}

/// Packed bundle row (16 bytes).
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct PackedBundle {
    /// Bundle ID.
    pub id: u64,
    /// [`BundleType`] discriminant.
    pub bundle_type: u8,
    pub _reserved: [u8; 7],
}

// ============================================================================
// Impact analysis
// ============================================================================

/// Impact of a strand failure (bottom-up analysis).
#[derive(Clone, Debug)]
pub struct StrandFailureImpact {
    /// The failed strand
    pub strand_id: PositionId,
    /// Connectors affected (the two endpoints)
    pub affected_connectors: [ConnectorId; 2],
    /// Cable this strand belongs to
    pub affected_cable: CableId,
    /// Bundle (if any)
    pub affected_bundle: Option<BundleId>,
    /// Sibling strands in the same cable
    pub sibling_strands: Vec<PositionId>,
    /// Is this cable now fully down?
    pub cable_fully_down: bool,
}

/// Impact of a cable cut (middle analysis).
#[derive(Clone, Debug)]
pub struct CableCutImpact {
    /// The cut cable
    pub cable_id: CableId,
    /// All strands severed
    pub severed_strands: Vec<PositionId>,
    /// Connectors now disconnected
    pub disconnected_connectors: [ConnectorId; 2],
    /// Bundle this cable was in
    pub affected_bundle: Option<BundleId>,
    /// Sibling cables in the same bundle
    pub sibling_cables: Vec<CableId>,
}

/// Impact of a connector failure (e.g., port damage).
#[derive(Clone, Debug)]
pub struct ConnectorFailureImpact {
    /// The failed connector
    pub connector_id: ConnectorId,
    /// Strands with an end in this connector
    pub affected_strands: Vec<PositionId>,
    /// Cables attached to this connector
    pub affected_cables: Vec<CableId>,
    /// The other connectors (far end of each cable)
    pub far_end_connectors: Vec<ConnectorId>,
}

/// Impact of a bundle failure (e.g., conduit damage).
#[derive(Clone, Debug)]
pub struct BundleFailureImpact {
    /// The failed bundle
    pub bundle_id: BundleId,
    /// All cables in the bundle
    pub severed_cables: Vec<CableId>,
    /// All strands across all cables
    pub severed_strands: Vec<PositionId>,
    /// All connectors affected
    pub affected_connectors: Vec<ConnectorId>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_connector_type_capacity() {
        assert_eq!(ConnectorType::Simplex.capacity(), 1);
        assert_eq!(ConnectorType::LcDuplex.capacity(), 2);
        assert_eq!(ConnectorType::Cs.capacity(), 2);
        assert_eq!(ConnectorType::Mdc.capacity(), 2);
        assert_eq!(ConnectorType::Sn.capacity(), 2);
        assert_eq!(ConnectorType::Mpo8.capacity(), 8);
        assert_eq!(ConnectorType::Mpo12.capacity(), 12);
        assert_eq!(ConnectorType::Mpo16.capacity(), 16);
        assert_eq!(ConnectorType::Mmc16.capacity(), 16);
        assert_eq!(ConnectorType::Mpo24.capacity(), 24);
        assert_eq!(ConnectorType::Mpo32.capacity(), 32);
        assert_eq!(ConnectorType::Custom(48).capacity(), 48);
    }

    #[test]
    fn test_connector_type_from_str() {
        // Original types
        assert_eq!(
            ConnectorType::from_str("MPO-12"),
            Some(ConnectorType::Mpo12)
        );
        assert_eq!(ConnectorType::from_str("LC"), Some(ConnectorType::LcDuplex));
        assert_eq!(ConnectorType::from_str("mpo24"), Some(ConnectorType::Mpo24));
        assert_eq!(
            ConnectorType::from_str("SIMPLEX"),
            Some(ConnectorType::Simplex)
        );
        assert_eq!(ConnectorType::from_str("FC"), Some(ConnectorType::Simplex));
        assert_eq!(ConnectorType::from_str("MTP8"), Some(ConnectorType::Mpo8));
        assert_eq!(
            ConnectorType::from_str("mpo_32"),
            Some(ConnectorType::Mpo32)
        );

        // New types
        assert_eq!(ConnectorType::from_str("CS"), Some(ConnectorType::Cs));
        assert_eq!(
            ConnectorType::from_str("compact-simplex"),
            Some(ConnectorType::Cs)
        );
        assert_eq!(ConnectorType::from_str("MDC"), Some(ConnectorType::Mdc));
        assert_eq!(
            ConnectorType::from_str("mini-duplex"),
            Some(ConnectorType::Mdc)
        );
        assert_eq!(ConnectorType::from_str("SN"), Some(ConnectorType::Sn));
        assert_eq!(ConnectorType::from_str("sn_nano"), Some(ConnectorType::Sn));
        assert_eq!(ConnectorType::from_str("MMC16"), Some(ConnectorType::Mmc16));
        assert_eq!(
            ConnectorType::from_str("MMC-16"),
            Some(ConnectorType::Mmc16)
        );
        assert_eq!(
            ConnectorType::from_str("Strands48"),
            Some(ConnectorType::Custom(48))
        );
        assert_eq!(
            ConnectorType::from_str("custom-6"),
            Some(ConnectorType::Custom(6))
        );

        // Unknown
        assert_eq!(ConnectorType::from_str("UNKNOWN"), None);
    }

    #[test]
    fn test_connector_type_roundtrip() {
        // Verify all named types survive serde round-trip
        let types = [
            ConnectorType::Simplex,
            ConnectorType::LcDuplex,
            ConnectorType::Cs,
            ConnectorType::Mdc,
            ConnectorType::Sn,
            ConnectorType::Mpo8,
            ConnectorType::Mpo12,
            ConnectorType::Mpo16,
            ConnectorType::Mmc16,
            ConnectorType::Mpo24,
            ConnectorType::Mpo32,
            ConnectorType::Custom(6),
        ];
        for ct in &types {
            let json = serde_json::to_string(ct).unwrap();
            let back: ConnectorType = serde_json::from_str(&json).unwrap();
            assert_eq!(*ct, back, "roundtrip failed for {:?}", ct);
        }
    }

    #[test]
    fn test_connector_type_display_name() {
        assert_eq!(ConnectorType::Mpo12.display_name(), "MPO-12");
        assert_eq!(ConnectorType::Mmc16.display_name(), "MMC-16");
        assert_eq!(ConnectorType::LcDuplex.display_name(), "LC Duplex");
        assert_eq!(ConnectorType::Cs.display_name(), "CS (Compact Simplex)");
        assert_eq!(ConnectorType::Sn.display_name(), "SN (duplex)");
    }

    #[test]
    fn test_packed_sizes() {
        assert_eq!(std::mem::size_of::<PackedPosition>(), 48);
        assert_eq!(std::mem::size_of::<PackedConnector>(), 24);
        assert_eq!(std::mem::size_of::<PackedCable>(), 48);
        assert_eq!(std::mem::size_of::<PackedBundle>(), 16);
    }

    #[test]
    fn physical_identity_derivation_has_stable_domain_separated_vectors() {
        let canonical = "opaque/example";
        let connector = ConnectorId::from_name(canonical);
        let cable = CableId::from_name(canonical);
        let bundle = BundleId::from_name(canonical);
        let strand = PositionId::from_cable_position(canonical, 7);

        assert_eq!(u64::from(connector.raw()), 0x44cb_543f_59be_c466);
        assert_eq!(u64::from(cable.raw()), 0x3c8e_3b09_86ef_1d25);
        assert_eq!(u64::from(bundle.raw()), 0xc52c_25c0_3620_b80e);
        assert_eq!(strand.raw(), 0x20ef_7c6f_104d_01eb);
        assert_ne!(u64::from(connector.raw()), u64::from(cable.raw()));
        assert_ne!(u64::from(cable.raw()), u64::from(bundle.raw()));
        assert_ne!(u64::from(bundle.raw()), u64::from(connector.raw()));

        assert_eq!(
            serde_json::to_string(&cable).unwrap(),
            "\"3c8e3b0986ef1d25\"",
            "stable u64 IDs must cross JSON boundaries as fixed hex strings"
        );
        assert!(serde_json::from_str::<CableId>("42").is_err());
        assert!(serde_json::from_str::<CableId>("\"932D3A319349C01A\"").is_err());
    }

    #[test]
    fn test_connector_positions() {
        let mut conn = Connector::new(
            ConnectorId::from_name("test-connector"),
            "test",
            ConnectorType::Mpo12,
            "rack1",
        );

        assert_eq!(conn.capacity(), 12);
        assert_eq!(conn.occupied_count(), 0);

        let strand_end = PositionEnd {
            strand_id: PositionId::from_cable_position("test-cable", 0),
            endpoint: PositionEndpoint::A,
        };

        conn.set_position(5, strand_end).unwrap();
        assert!(conn.is_occupied(5));
        assert!(!conn.is_occupied(6));
        assert_eq!(conn.occupied_count(), 1);
    }

    // ================================================================
    // Polarity tests
    // ================================================================

    #[test]
    fn test_detect_polarity_type_a() {
        // Straight-through: 0→0, 1→1, ..., 11→11
        let positions: Vec<(u8, u8)> = (0..12).map(|i| (i, i)).collect();
        assert_eq!(detect_polarity(&positions), Some(PolarityType::TypeA));
    }

    #[test]
    fn test_detect_polarity_type_b() {
        // Reversed: 0→11, 1→10, ..., 11→0
        let positions: Vec<(u8, u8)> = (0..12).map(|i| (i, 11 - i)).collect();
        assert_eq!(detect_polarity(&positions), Some(PolarityType::TypeB));
    }

    #[test]
    fn test_detect_polarity_type_c() {
        // Pair-flip: 0→1, 1→0, 2→3, 3→2, ...
        let positions: Vec<(u8, u8)> = (0..8)
            .map(|i| if i % 2 == 0 { (i, i + 1) } else { (i, i - 1) })
            .collect();
        assert_eq!(detect_polarity(&positions), Some(PolarityType::TypeC));
    }

    #[test]
    fn test_detect_polarity_non_standard() {
        // Non-standard mapping: 0→2, 1→0, 2→1
        let positions = vec![(0u8, 2u8), (1, 0), (2, 1)];
        assert_eq!(detect_polarity(&positions), None);
    }

    #[test]
    fn test_detect_polarity_empty() {
        assert_eq!(detect_polarity(&[]), None);
    }

    #[test]
    fn test_detect_polarity_single_strand() {
        // Single strand: 0→0 is TypeA
        assert_eq!(detect_polarity(&[(0, 0)]), Some(PolarityType::TypeA));
    }

    #[test]
    fn test_detect_polarity_two_strand_type_b() {
        // 2-strand reversed: 0→1, 1→0
        assert_eq!(
            detect_polarity(&[(0, 1), (1, 0)]),
            Some(PolarityType::TypeB)
        );
    }

    #[test]
    fn test_detect_polarity_type_c_odd_count() {
        // Odd count cannot be TypeC (requires pairs)
        let positions: Vec<(u8, u8)> = vec![(0, 1), (1, 0), (2, 3)];
        assert_eq!(detect_polarity(&positions), None);
    }

    #[test]
    fn test_polarity_type_serde_roundtrip() {
        let types = [
            PolarityType::TypeA,
            PolarityType::TypeB,
            PolarityType::TypeC,
        ];
        for pt in &types {
            let json = serde_json::to_string(pt).unwrap();
            let back: PolarityType = serde_json::from_str(&json).unwrap();
            assert_eq!(*pt, back, "JSON roundtrip failed for {:?}", pt);
        }
    }
}

/// Physical substance, independent of transport protocol. Unknown is never fiber.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum CableMedium {
    #[default]
    Unknown = 0,
    Fiber = 1,
    Copper = 2,
}
impl CableMedium {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Unknown),
            1 => Some(Self::Fiber),
            2 => Some(Self::Copper),
            _ => None,
        }
    }
}
/// Medium-neutral physical position identity.

impl PackedCable {
    pub fn medium(&self) -> Option<CableMedium> {
        CableMedium::from_u8(self.medium)
    }
    pub fn position_count(&self) -> u16 {
        self.strand_count
    }
}

/// A physical position connects the two explicitly ordered connector positions.

// Source compatibility for legacy producers, removed with their callers.
pub type StrandId = PositionId;
pub type PackedStrand = PackedPosition;
pub type StrandEndpoint = PositionEndpoint;
pub type StrandEnd = PositionEnd;
pub type Strand = Position;
