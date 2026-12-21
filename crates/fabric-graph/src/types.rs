//! Core types for fabric topology modeling.

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

use crate::identity::HierarchyNodeId;
use crate::ids::{EdgeId, VertexId};
use crate::physical::{CableId, CableOrdinal};

/// Type of node in the physical hierarchy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum NodeType {
    /// Network interface card on a compute node
    ComputeNic = 0,
    /// Port on a leaf/ToR switch (tier 1)
    LeafPort = 1,
    /// Port on a spine switch (tier 2)
    SpinePort = 2,
    /// Port on a core switch (tier 3)
    CorePort = 3,
    /// Passive patch panel port
    PatchPanelPort = 4,
    /// Optical transceiver module
    Transceiver = 5,
    /// Generic port (unspecified tier)
    GenericPort = 6,
    /// NVSwitch port (NVLink fabric)
    NvSwitchPort = 7,
    /// Virtual crossbar node representing intra-switch connectivity
    CrossbarPort = 8,
    /// A kind outside the built-in vocabulary, named in `identity/kinds.json`
    /// (RT-ARCH-779). Read its name with `VertexRef::kind_name` and its
    /// capabilities with `VertexRef::kind_flags`. The discriminant is
    /// in-memory only and stays below 16 for bit-set consumers.
    Other = 9,
}

/// Capability flags of a vertex kind, persisted by name in
/// `identity/kinds.json` (RT-ARCH-779). Reader rules consult these flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VertexKindFlags {
    /// A reachability endpoint: it must belong to one reachability domain.
    pub endpoint: bool,
    /// The internal forwarding hub of its owner device.
    pub forwarding_hub: bool,
}

impl NodeType {
    /// Every built-in vertex kind, in discriminant order. `Other` is not
    /// built in: it stands for every custom registry name.
    pub const ALL: [NodeType; 9] = [
        NodeType::ComputeNic,
        NodeType::LeafPort,
        NodeType::SpinePort,
        NodeType::CorePort,
        NodeType::PatchPanelPort,
        NodeType::Transceiver,
        NodeType::GenericPort,
        NodeType::NvSwitchPort,
        NodeType::CrossbarPort,
    ];

    /// Persisted registry name of this kind (`identity/kinds.json`).
    pub fn name(self) -> &'static str {
        match self {
            NodeType::ComputeNic => "compute_nic",
            NodeType::LeafPort => "leaf_port",
            NodeType::SpinePort => "spine_port",
            NodeType::CorePort => "core_port",
            NodeType::PatchPanelPort => "patch_panel_port",
            NodeType::Transceiver => "transceiver",
            NodeType::GenericPort => "generic_port",
            NodeType::NvSwitchPort => "nvswitch_port",
            NodeType::CrossbarPort => "crossbar_port",
            NodeType::Other => "other",
        }
    }

    /// The built-in kind with this registry name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// Canonical capability flags of this built-in kind; none for `Other`,
    /// whose flags are per name in the registry.
    pub fn capabilities(self) -> VertexKindFlags {
        VertexKindFlags {
            endpoint: self == NodeType::ComputeNic,
            forwarding_hub: self == NodeType::CrossbarPort,
        }
    }

    /// A compute NIC: the vertex a reachability domain of NICs names.
    pub fn is_network_nic(self) -> bool {
        self == NodeType::ComputeNic
    }

    /// The virtual crossbar a switch forwards through.
    pub fn is_fabric_crossbar(self) -> bool {
        self == NodeType::CrossbarPort
    }

    /// A port of a network switch, whatever its tier.
    pub fn is_switch_port(self) -> bool {
        matches!(
            self,
            NodeType::LeafPort | NodeType::SpinePort | NodeType::CorePort | NodeType::GenericPort
        )
    }

    /// A face of a passive patch panel.
    pub fn is_passive_panel_port(self) -> bool {
        self == NodeType::PatchPanelPort
    }

    /// A port of another fabric than the network (NVLink): never transit for a network domain.
    pub fn is_other_fabric_port(self) -> bool {
        self == NodeType::NvSwitchPort
    }

    /// Get the tier for this node type.
    pub fn tier(self) -> Option<Tier> {
        match self {
            NodeType::ComputeNic => Some(Tier::Compute),
            NodeType::LeafPort => Some(Tier::Leaf),
            NodeType::SpinePort => Some(Tier::Spine),
            NodeType::CorePort => Some(Tier::Core),
            NodeType::PatchPanelPort => None,
            NodeType::Transceiver => None,
            NodeType::GenericPort => None,
            NodeType::NvSwitchPort => None,
            NodeType::CrossbarPort => None,
            NodeType::Other => None,
        }
    }
}

/// Network tier in a multi-tier fabric.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum Tier {
    /// Compute/server tier (endpoints)
    Compute = 0,
    /// Leaf/ToR switch tier
    Leaf = 1,
    /// Spine switch tier
    Spine = 2,
    /// Core switch tier (for 3-tier fabrics)
    Core = 3,
}

impl Tier {
    /// Convert from raw u8 value.
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Tier::Compute),
            1 => Some(Tier::Leaf),
            2 => Some(Tier::Spine),
            3 => Some(Tier::Core),
            _ => None,
        }
    }

    /// Convert from string (for DSL parsing).
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "compute" | "server" | "endpoint" => Some(Tier::Compute),
            "leaf" | "tor" | "top-of-rack" => Some(Tier::Leaf),
            "spine" | "aggregation" | "agg" => Some(Tier::Spine),
            "core" | "super-spine" => Some(Tier::Core),
            _ => None,
        }
    }
}

/// The kind of one vertex as builder input: a name and its capability flags
/// (RT-ARCH-779). Built-in kinds come from [`NodeType`] without allocating;
/// [`VertexKindDef::custom`] names any other kind. GraphBuilder rejects an
/// invalid name, a built-in name with other flags, and one name used with
/// two flag sets.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VertexKindDef {
    name: std::borrow::Cow<'static, str>,
    flags: VertexKindFlags,
}

impl VertexKindDef {
    /// A kind outside the built-in vocabulary, with the flags it declares.
    pub fn custom(name: impl Into<String>, flags: VertexKindFlags) -> Self {
        Self {
            name: std::borrow::Cow::Owned(name.into()),
            flags,
        }
    }

    /// Registry name of this kind.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Declared capability flags.
    pub fn flags(&self) -> VertexKindFlags {
        self.flags
    }

    /// The built-in kind with this name, if any.
    pub fn well_known(&self) -> Option<NodeType> {
        NodeType::from_name(&self.name)
    }

    /// The in-memory kind: the built-in kind, or `NodeType::Other`.
    pub fn node_type(&self) -> NodeType {
        self.well_known().unwrap_or(NodeType::Other)
    }
}

impl From<NodeType> for VertexKindDef {
    fn from(kind: NodeType) -> Self {
        Self {
            name: std::borrow::Cow::Borrowed(kind.name()),
            flags: kind.capabilities(),
        }
    }
}

impl PartialEq<NodeType> for VertexKindDef {
    fn eq(&self, other: &NodeType) -> bool {
        self.well_known() == Some(*other)
    }
}

/// Attributes for a vertex.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VertexAttrs {
    /// Kind of this vertex (built-in or custom, RT-ARCH-779).
    pub kind: VertexKindDef,
    /// Human-readable name/path
    pub path: String,
    /// Parent device (e.g., switch this port belongs to)
    pub parent_path: Option<String>,
    /// Stable identity of the explicitly supplied parent device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<HierarchyNodeId>,
}

impl VertexAttrs {
    /// Create new vertex attributes from a built-in [`NodeType`] or a
    /// [`VertexKindDef`].
    pub fn new(kind: impl Into<VertexKindDef>, path: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            path: path.into(),
            parent_path: None,
            parent_id: None,
        }
    }

    /// Set parent path.
    pub fn with_parent(mut self, parent: impl Into<String>) -> Self {
        let parent = parent.into();
        self.parent_id = Some(HierarchyNodeId::from_stable_name(&parent));
        self.parent_path = Some(parent);
        self
    }

    /// Set an exact parent device identity without relying on a display label.
    pub fn with_parent_id(mut self, parent: HierarchyNodeId) -> Self {
        self.parent_id = Some(parent);
        self
    }

    /// The in-memory kind: built-in, or `NodeType::Other` for a custom kind.
    pub fn node_type(&self) -> NodeType {
        self.kind.node_type()
    }
}

/// Status of a fiber strand.
///
/// NOTE: StrandStatus is now primarily defined in the physical module.
/// This re-export is kept for backwards compatibility.
pub use crate::physical::StrandStatus;

/// Borrowed, exact physical-cable evidence shared by a contiguous edge batch.
///
/// The graph persistence boundary validates every identity and rejects empty,
/// multiline, or duplicate segment names. Keeping these names borrowed lets a
/// lowering producer submit every strand of one cable without cloning the same
/// failure-domain and segment strings for each edge.
#[derive(Clone, Copy, Debug)]
pub struct EdgeCableEvidence<'a> {
    /// Canonical identity of the logical failure domain.
    pub cable_name: &'a str,
    /// Complete public physical-segment membership for the logical domain.
    pub segment_cable_names: &'a [&'a str],
}

impl<'a> EdgeCableEvidence<'a> {
    /// Construct borrowed cable evidence. Validation remains the sink's
    /// responsibility so custom sinks cannot accidentally bypass it.
    pub fn new(cable_name: &'a str, segment_cable_names: &'a [&'a str]) -> Self {
        Self {
            cable_name,
            segment_cable_names,
        }
    }
}

/// Persisted traversal semantics, independent of physical cable inventory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EdgeRelation {
    PhysicalCable,
    InternalForwarding {
        owner: crate::HierarchyNodeId,
    },
    InternalLink {
        owner: crate::HierarchyNodeId,
        identity: String,
    },
}

/// Persisted relation kind without its payload (RT-ARCH-779).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdgeRelationKind {
    PhysicalCable,
    InternalForwarding,
    InternalLink,
}

impl EdgeRelation {
    /// The relation kind.
    pub fn kind(&self) -> EdgeRelationKind {
        match self {
            Self::PhysicalCable => EdgeRelationKind::PhysicalCable,
            Self::InternalForwarding { .. } => EdgeRelationKind::InternalForwarding,
            Self::InternalLink { .. } => EdgeRelationKind::InternalLink,
        }
    }
}

/// Borrowed persisted relation: an internal link's identity borrows the
/// graph's validated logical-name table (RT-ARCH-779).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeRelationRef<'a> {
    PhysicalCable,
    InternalForwarding {
        owner: crate::HierarchyNodeId,
    },
    InternalLink {
        owner: crate::HierarchyNodeId,
        identity: &'a str,
    },
}

impl EdgeRelationRef<'_> {
    /// The relation kind.
    pub fn kind(&self) -> EdgeRelationKind {
        match self {
            Self::PhysicalCable => EdgeRelationKind::PhysicalCable,
            Self::InternalForwarding { .. } => EdgeRelationKind::InternalForwarding,
            Self::InternalLink { .. } => EdgeRelationKind::InternalLink,
        }
    }
}

impl From<EdgeRelationRef<'_>> for EdgeRelation {
    fn from(relation: EdgeRelationRef<'_>) -> Self {
        match relation {
            EdgeRelationRef::PhysicalCable => Self::PhysicalCable,
            EdgeRelationRef::InternalForwarding { owner } => Self::InternalForwarding { owner },
            EdgeRelationRef::InternalLink { owner, identity } => Self::InternalLink {
                owner,
                identity: identity.to_owned(),
            },
        }
    }
}

/// Tagged relation row (`edges/relations.bin`).
///
/// `ordinal` is the `edges/cable_attrs.bin` row of a `PhysicalCable`, the
/// `edges/logical_names.txt` row of an `InternalLink`, and 0 for
/// `InternalForwarding` (RT-ARCH-779).
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct PackedEdgeRelation {
    pub owner: u64,
    pub ordinal: u32,
    pub kind: u8,
    pub reserved: [u8; 3],
}

impl PackedEdgeRelation {
    /// Decode a row, borrowing an internal link's identity from `names`.
    pub fn decode_ref<'a>(&self, names: &'a [String]) -> Option<EdgeRelationRef<'a>> {
        if self.reserved != [0; 3] {
            return None;
        }
        match self.kind {
            // The cable row ordinal is checked against the running cable
            // count when the edge tables are opened.
            0 if self.owner == 0 => Some(EdgeRelationRef::PhysicalCable),
            1 if self.ordinal == 0 => Some(EdgeRelationRef::InternalForwarding {
                owner: crate::HierarchyNodeId::from_raw(self.owner),
            }),
            2 => Some(EdgeRelationRef::InternalLink {
                owner: crate::HierarchyNodeId::from_raw(self.owner),
                identity: names.get(self.ordinal as usize)?.as_str(),
            }),
            _ => None,
        }
    }

    /// The kind byte alone; rows were fully checked at graph open.
    pub fn relation_kind(&self) -> Option<EdgeRelationKind> {
        match self.kind {
            0 => Some(EdgeRelationKind::PhysicalCable),
            1 => Some(EdgeRelationKind::InternalForwarding),
            2 => Some(EdgeRelationKind::InternalLink),
            _ => None,
        }
    }
}

/// One allocation-free edge row in a batch sharing [`EdgeCableEvidence`].
#[derive(Clone, Copy, Debug)]
pub struct EdgeBatchRow {
    /// Stable edge identity.
    pub id: EdgeId,
    /// First endpoint.
    pub a: VertexId,
    /// Second endpoint.
    pub b: VertexId,
    /// Index of the strand within its cable.
    pub strand_index: u16,
    /// Exact length in nanometers (RT-ARCH-797); `None` when the authored
    /// length is explicitly unknown (RT-ARCH-794).
    pub length_nm: Option<u64>,
    /// Current strand status.
    pub status: StrandStatus,
    /// Optional WDM wavelength in nanometers.
    pub wavelength_nm: Option<u16>,
    /// Physical medium; omitted knowledge remains unknown.
    pub medium: crate::physical::CableMedium,
}

impl EdgeBatchRow {
    pub fn with_medium(mut self, medium: crate::physical::CableMedium) -> Self {
        self.medium = medium;
        self
    }
    pub fn position_index(&self) -> u16 {
        self.strand_index
    }

    /// Construct an active, non-WDM edge row.
    pub fn new(id: EdgeId, a: VertexId, b: VertexId, strand_index: u16, length_nm: u64) -> Self {
        Self {
            id,
            a,
            b,
            strand_index,
            length_nm: Some(length_nm),
            status: StrandStatus::Active,
            wavelength_nm: None,
            medium: crate::physical::CableMedium::Unknown,
        }
    }

    /// Mark the length explicitly unknown (RT-ARCH-794).
    pub fn with_unknown_length(mut self) -> Self {
        self.length_nm = None;
        self
    }

    /// Set the strand status.
    pub fn with_status(mut self, status: StrandStatus) -> Self {
        self.status = status;
        self
    }

    /// Set the WDM wavelength.
    pub fn with_wavelength(mut self, wavelength_nm: u16) -> Self {
        self.wavelength_nm = Some(wavelength_nm);
        self
    }
}

/// Attributes for an edge (fiber link).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EdgeAttrs {
    /// Physical cable this strand belongs to
    pub cable_id: CableId,
    /// Canonical authored cable identity used to derive and verify `cable_id`.
    ///
    /// Writers reject its absence: the collision-witness bytes are always retained.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cable_name: Option<String>,
    /// Exact public physical cable identities mapped to this edge's logical
    /// failure domain. No element is selected as a representative.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segment_cable_names: Vec<String>,
    /// Index of strand within the cable (0-based, supports up to 65535)
    #[serde(rename = "position_index")]
    pub strand_index: u16,
    /// Exact length in nanometers (RT-ARCH-797); `None` when the authored
    /// length is explicitly unknown (RT-ARCH-794).
    pub length_nm: Option<u64>,
    /// Current status
    pub status: StrandStatus,
    /// Wavelength in nm (for WDM systems)
    pub wavelength_nm: Option<u16>,
    /// Physical medium; omitted knowledge remains unknown.
    pub medium: crate::physical::CableMedium,
}

/// Allocation-free view of one persisted edge-attribute row.
///
/// Scalar fields are decoded directly from the memory-mapped packed row. Cable
/// identity and complete public-segment membership borrow the graph-local
/// registry validated when the graph was opened.
#[derive(Clone, Copy, Debug)]
pub struct EdgeAttrsRef<'a> {
    /// Physical cable or logical failure domain this strand belongs to.
    pub cable_id: CableId,
    /// Exact canonical collision-witness bytes for `cable_id`.
    ///
    /// `None` when the edge carries no retained bytes.
    pub cable_name: Option<&'a str>,
    /// Complete public physical-segment membership for the logical domain.
    ///
    /// Membership is exact but ordering is not semantically significant.
    pub segment_cable_names: &'a [String],
    /// Index of strand within the cable.
    pub strand_index: u16,
    /// Exact length in nanometers (RT-ARCH-797); `None` when the authored
    /// length is explicitly unknown (RT-ARCH-794).
    pub length_nm: Option<u64>,
    /// Current strand status.
    pub status: StrandStatus,
    /// Wavelength in nm for WDM edges.
    pub wavelength_nm: Option<u16>,
    /// Physical medium; omitted knowledge remains unknown.
    pub medium: crate::physical::CableMedium,
}

impl From<EdgeAttrsRef<'_>> for EdgeAttrs {
    fn from(attrs: EdgeAttrsRef<'_>) -> Self {
        Self {
            cable_id: attrs.cable_id,
            cable_name: attrs.cable_name.map(str::to_owned),
            segment_cable_names: attrs.segment_cable_names.to_vec(),
            strand_index: attrs.strand_index,
            length_nm: attrs.length_nm,
            status: attrs.status,
            wavelength_nm: attrs.wavelength_nm,
            medium: attrs.medium,
        }
    }
}

impl EdgeAttrs {
    pub fn with_medium(mut self, medium: crate::physical::CableMedium) -> Self {
        self.medium = medium;
        self
    }
    pub fn position_index(&self) -> u16 {
        self.strand_index
    }

    /// Create new edge attributes from an exact canonical cable identity.
    pub fn new(cable_name: impl Into<String>, strand_index: u16, length_nm: u64) -> Self {
        let cable_name = cable_name.into();
        Self {
            cable_id: CableId::from_name(&cable_name),
            segment_cable_names: vec![cable_name.clone()],
            cable_name: Some(cable_name),
            strand_index,
            length_nm: Some(length_nm),
            status: StrandStatus::Active,
            wavelength_nm: None,
            medium: crate::physical::CableMedium::Unknown,
        }
    }

    /// Mark the length explicitly unknown (RT-ARCH-794).
    pub fn with_unknown_length(mut self) -> Self {
        self.length_nm = None;
        self
    }

    /// Attach the complete exact physical-segment membership for this logical
    /// connection. Empty, multiline, and duplicate names are rejected later
    /// by the graph builder at the persistence boundary.
    pub fn with_segment_cable_names(mut self, names: impl IntoIterator<Item = String>) -> Self {
        self.segment_cable_names = names.into_iter().collect();
        self
    }

    /// Set status.
    pub fn with_status(mut self, status: StrandStatus) -> Self {
        self.status = status;
        self
    }

    /// Set wavelength.
    pub fn with_wavelength(mut self, wavelength_nm: u16) -> Self {
        self.wavelength_nm = Some(wavelength_nm);
        self
    }
}

/// Packed edge attributes for binary storage.
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct PackedEdgeAttrs {
    /// Complete versioned stable cable identity.
    pub cable_id: u64,
    /// Exact length in nanometers (RT-ARCH-797). Zero, and never read as a
    /// length, when `length_unknown` is set.
    pub length_nm: u64,
    /// Dense row in the graph-local cable identity registry.
    pub cable_ordinal: CableOrdinal,
    pub strand_index: u16,
    pub wavelength_nm: u16,
    pub status: u8,
    pub medium: u8,
    /// 1 when the authored length is explicitly unknown (RT-ARCH-794), else 0.
    pub length_unknown: u8,
    pub _padding: [u8; 5],
}

impl PackedEdgeAttrs {
    /// Pack from EdgeAttrs.
    pub fn from_attrs(attrs: &EdgeAttrs, cable_id: CableId, cable_ordinal: CableOrdinal) -> Self {
        Self::from_fields(
            cable_id,
            cable_ordinal,
            attrs.strand_index,
            attrs.length_nm,
            attrs.status,
            attrs.wavelength_nm,
            attrs.medium,
        )
    }

    pub(crate) fn from_fields(
        cable_id: CableId,
        cable_ordinal: CableOrdinal,
        strand_index: u16,
        length_nm: Option<u64>,
        status: StrandStatus,
        wavelength_nm: Option<u16>,
        medium: crate::physical::CableMedium,
    ) -> Self {
        Self {
            cable_id: cable_id.raw(),
            cable_ordinal,
            length_nm: length_nm.unwrap_or(0),
            strand_index,
            wavelength_nm: wavelength_nm.unwrap_or(0),
            status: status as u8,
            medium: medium as u8,
            length_unknown: u8::from(length_nm.is_none()),
            _padding: [0; 5],
        }
    }

    /// The persisted length: `Some(Some(nm))` known, `Some(None)` explicitly
    /// unknown, `None` for a malformed row (an unknown flag other than 0 or
    /// 1, or an unknown row that stores a nonzero length).
    pub fn length(&self) -> Option<Option<u64>> {
        match (self.length_unknown, self.length_nm) {
            (0, nm) => Some(Some(nm)),
            (1, 0) => Some(None),
            _ => None,
        }
    }

    /// Unpack to EdgeAttrs.
    pub fn to_attrs(&self, cable_name: &str) -> Option<EdgeAttrs> {
        Some(EdgeAttrs {
            cable_id: CableId::from_raw(self.cable_id),
            cable_name: Some(cable_name.to_string()),
            segment_cable_names: vec![cable_name.to_string()],
            strand_index: self.strand_index,
            length_nm: self.length()?,
            status: StrandStatus::from_u8(self.status)?,
            medium: crate::physical::CableMedium::from_u8(self.medium)?,
            wavelength_nm: if self.wavelength_nm > 0 {
                Some(self.wavelength_nm)
            } else {
                None
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_packed_edge_attrs_size() {
        assert_eq!(std::mem::size_of::<PackedEdgeAttrs>(), 32);
    }

    #[test]
    fn test_crossbar_port_type() {
        let nt = NodeType::CrossbarPort;
        assert_eq!(nt as u8, 8);
        assert_eq!(
            NodeType::from_name("crossbar_port"),
            Some(NodeType::CrossbarPort)
        );
        assert!(nt.capabilities().forwarding_hub);
        // CrossbarPort has no network tier — it's a virtual intra-switch node
        assert_eq!(nt.tier(), None);
    }

    #[test]
    fn test_tier_from_str() {
        assert_eq!(Tier::from_str("spine"), Some(Tier::Spine));
        assert_eq!(Tier::from_str("ToR"), Some(Tier::Leaf));
        assert_eq!(Tier::from_str("compute"), Some(Tier::Compute));
    }
}
