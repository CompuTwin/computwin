//! Typed identity, hierarchy, containment, and reachability tables.
//!
//! All relationships use compact indices or stable IDs. Display labels are
//! retained for diagnostics only and never participate in a relationship.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;

use bytemuck::{Pod, Zeroable};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::builder::GraphMetadata;
use crate::error::{GraphError, Result};
use crate::format::{MappedArray, VertexData};
use crate::kinds::{check_first_use, KindAxis, KindRegistry};
use crate::types::{NodeType, Tier};
use crate::GraphArtifactSnapshot;

/// The only graph format GraphIR writers emit and readers open; every other
/// version is rejected. It carries per-vertex tier membership with a strict
/// meta.json (RT-ARCH-763) and the RT-ARCH-779 layout, exact nanometer cable
/// lengths (RT-ARCH-797), an explicit unknown-length flag on cable rows
/// (RT-ARCH-794) and internal topology as graph rows (RT-ARCH-799): component
/// hierarchy nodes, terminal vertices and `InternalLink` edges between any two
/// terminals inside their owner.
pub const CURRENT_GRAPH_FORMAT_VERSION: u32 = 1;

/// Persisted switch-tier evidence files.
pub const SWITCH_TIER_EVIDENCE_FILES: [&str; 3] = [
    "identity/switch_tier_ordinals.bin",
    "identity/switch_tier_roles.bin",
    "identity/switch_tier_names.txt",
];

/// Typed role of one resolved switch tier. The role is assigned by the
/// producer that owns tier semantics; it is never parsed from a tier's
/// display name.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum SwitchTierRole {
    Leaf = 0,
    Spine = 1,
    Core = 2,
    Generic = 3,
}

impl SwitchTierRole {
    /// Decode one persisted role byte.
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Leaf),
            1 => Some(Self::Spine),
            2 => Some(Self::Core),
            3 => Some(Self::Generic),
            _ => None,
        }
    }

    /// Analysis tier of a switch of this role; `None` for Generic switches,
    /// which belong to no Clos tier (RT-ARCH-763).
    pub fn tier(self) -> Option<Tier> {
        match self {
            Self::Leaf => Some(Tier::Leaf),
            Self::Spine => Some(Tier::Spine),
            Self::Core => Some(Tier::Core),
            Self::Generic => None,
        }
    }

    /// Physical vertex kind of a port owned by a switch of this role.
    pub fn port_node_type(self) -> NodeType {
        match self {
            Self::Leaf => NodeType::LeafPort,
            Self::Spine => NodeType::SpinePort,
            Self::Core => NodeType::CorePort,
            Self::Generic => NodeType::GenericPort,
        }
    }
}

/// Exact resolved tier of one Switch hierarchy node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SwitchTierAssignment {
    /// 0-based ordinal in the resolved tier order.
    pub ordinal: u32,
    pub role: SwitchTierRole,
    /// Display-only tier name; never parsed for semantics.
    pub name: String,
}

/// One persisted tier-table row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SwitchTierRef<'a> {
    pub ordinal: u32,
    pub role: SwitchTierRole,
    pub name: &'a str,
}

const NO_INDEX: u32 = u32::MAX;

pub(crate) fn validate_canonical_hierarchy_order(
    parents: &[u32],
    sibling_orders: &[u32],
    traversal_orders: &[u32],
) -> std::result::Result<(), String> {
    let node_count = parents.len();
    if sibling_orders.len() != node_count || traversal_orders.len() != node_count {
        return Err("hierarchy order inputs have contradictory cardinalities".into());
    }

    let mut roots = Vec::new();
    let mut children = vec![Vec::<usize>::new(); node_count];
    for (node, &parent) in parents.iter().enumerate() {
        if parent == NO_INDEX {
            roots.push(node);
        } else if parent as usize >= node_count {
            return Err(format!(
                "hierarchy parent reference {parent} for node {node} is outside {node_count} nodes"
            ));
        } else {
            children[parent as usize].push(node);
        }
    }
    roots.sort_unstable_by_key(|&node| sibling_orders[node]);
    for siblings in &mut children {
        siblings.sort_unstable_by_key(|&node| sibling_orders[node]);
    }

    let mut stack = roots.into_iter().rev().collect::<Vec<_>>();
    let mut expected = 0u32;
    let mut visited = 0usize;
    while let Some(node) = stack.pop() {
        if traversal_orders[node] != expected {
            return Err(format!(
                "hierarchy traversal is not canonical pre-order: node {node} has order {}, expected {expected}",
                traversal_orders[node]
            ));
        }
        expected = expected
            .checked_add(1)
            .ok_or_else(|| "hierarchy traversal exceeds u32 cardinality".to_string())?;
        visited += 1;
        stack.extend(children[node].iter().rev().copied());
    }
    if visited != node_count {
        return Err(format!(
            "hierarchy canonical pre-order reached {visited} of {node_count} nodes"
        ));
    }
    Ok(())
}

/// Stable identity of one expanded structural hierarchy node.
#[derive(
    Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Pod, Zeroable, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct HierarchyNodeId(u64);

impl HierarchyNodeId {
    /// Derive a stable ID from an authoritative expanded node identity.
    ///
    /// The domain and digest projection are a persistence contract. Do not
    /// replace them with Rust's `Hash`/`Hasher` traits, whose algorithms are
    /// deliberately not stable across toolchain versions.
    pub fn from_stable_name(name: &str) -> Self {
        const DOMAIN: &[u8] = b"computwin.hierarchy-node-id.v1\0";

        let mut hasher = Sha256::new();
        hasher.update(DOMAIN);
        hasher.update(name.as_bytes());
        let digest = hasher.finalize();
        Self(u64::from_be_bytes(
            digest[..8]
                .try_into()
                .expect("SHA-256 always has at least eight bytes"),
        ))
    }

    /// Construct from persisted bytes.
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Return the persisted representation.
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Typed kind of an expanded structural hierarchy node.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[repr(u8)]
pub enum HierarchyKind {
    Region = 0,
    Campus = 1,
    Datacenter = 2,
    Floor = 3,
    Hall = 4,
    Plane = 5,
    Row = 6,
    Rack = 7,
    Tray = 8,
    Switch = 9,
    Compute = 10,
    PatchPanel = 11,
    PanelFrame = 12,
    Nic = 13,
    Transceiver = 14,
    Connector = 15,
    Gpu = 16,
    NvSwitch = 17,
    /// Passive equipment has hierarchy identity but cannot own network vertices.
    RackEquipment = 18,
    /// Logical Dragonfly router group (RT-ARCH-099). Not a physical row.
    DragonflyGroup = 19,
    /// Logical Hypercube vertex (RT-ARCH-099). Not a physical row.
    HypercubeNode = 20,
    /// Logical Torus vertex (RT-ARCH-099). Not a physical row.
    TorusNode = 21,
    /// Logical Torus scope above the third dimension (RT-ARCH-099).
    TorusGroup = 22,
    /// A kind outside the built-in vocabulary, named in `identity/kinds.json`
    /// (RT-ARCH-779). Read its name with `HierarchyNodeRef::kind_name` and its
    /// capabilities with `HierarchyNodeRef::kind_flags`. In-memory only.
    Other = 23,
}

/// Capability flags of a hierarchy kind, persisted by name in
/// `identity/kinds.json` (RT-ARCH-779). Reader rules consult these flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HierarchyKindFlags {
    /// May own an internal forwarding hub and its forwarding edges.
    pub forwarding_owner: bool,
    /// May directly own graph port and hub vertices.
    pub owns_ports: bool,
}

impl HierarchyKind {
    /// Every built-in hierarchy kind, in discriminant order. `Other` is not
    /// built in: it stands for every custom registry name.
    pub const ALL: [HierarchyKind; 23] = [
        Self::Region,
        Self::Campus,
        Self::Datacenter,
        Self::Floor,
        Self::Hall,
        Self::Plane,
        Self::Row,
        Self::Rack,
        Self::Tray,
        Self::Switch,
        Self::Compute,
        Self::PatchPanel,
        Self::PanelFrame,
        Self::Nic,
        Self::Transceiver,
        Self::Connector,
        Self::Gpu,
        Self::NvSwitch,
        Self::RackEquipment,
        Self::DragonflyGroup,
        Self::HypercubeNode,
        Self::TorusNode,
        Self::TorusGroup,
    ];

    /// Persisted registry name of this kind (`identity/kinds.json`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Campus => "campus",
            Self::Datacenter => "datacenter",
            Self::Floor => "floor",
            Self::Hall => "hall",
            Self::Plane => "plane",
            Self::Row => "row",
            Self::Rack => "rack",
            Self::Tray => "tray",
            Self::Switch => "switch",
            Self::Compute => "compute",
            Self::PatchPanel => "patch_panel",
            Self::PanelFrame => "panel_frame",
            Self::Nic => "nic",
            Self::Transceiver => "transceiver",
            Self::Connector => "connector",
            Self::Gpu => "gpu",
            Self::NvSwitch => "nvswitch",
            Self::RackEquipment => "rack_equipment",
            Self::DragonflyGroup => "dragonfly_group",
            Self::HypercubeNode => "hypercube_node",
            Self::TorusNode => "torus_node",
            Self::TorusGroup => "torus_group",
            Self::Other => "other",
        }
    }

    /// The built-in kind with this registry name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// Canonical capability flags of this built-in kind.
    pub fn capabilities(self) -> HierarchyKindFlags {
        HierarchyKindFlags {
            forwarding_owner: matches!(self, Self::Switch | Self::Compute | Self::NvSwitch),
            owns_ports: matches!(
                self,
                Self::Switch
                    | Self::Compute
                    | Self::PatchPanel
                    | Self::Nic
                    | Self::Transceiver
                    | Self::Connector
                    | Self::Gpu
                    | Self::NvSwitch
            ),
        }
    }

    /// Whether this device forwards between its ports: network switches and
    /// NVSwitch trays (RT-ARCH-772).
    pub fn is_switching(self) -> bool {
        matches!(self, Self::Switch | Self::NvSwitch)
    }

    /// Whether this node forwards the network between its ports: only a network switch does.
    pub fn forwards_network(self) -> bool {
        self == Self::Switch
    }

    /// Whether this device ends traffic and does not forward the network: a computer, a GPU or
    /// an NVLink switch. A path between members of a domain does not pass through such a device
    /// unless the device encloses every member of the domain (RT-ARCH-988).
    pub fn blocks_transit(self) -> bool {
        matches!(self, Self::Compute | Self::Gpu | Self::NvSwitch)
    }

    /// Whether a compute NIC may be owned directly by a node of this kind: a computer, or a
    /// part of a kind the design names (a board).
    pub fn may_own_network_nic(self) -> bool {
        matches!(self, Self::Compute | Self::Other)
    }

    /// Whether this node is a logical topology-scope container rather than a
    /// physical placement node (RT-ARCH-099).
    pub fn is_topology_scope(self) -> bool {
        matches!(
            self,
            Self::DragonflyGroup | Self::HypercubeNode | Self::TorusNode | Self::TorusGroup
        )
    }
}

/// The kind of one hierarchy node as builder input: a name and its
/// capability flags (RT-ARCH-779). Built-in kinds come from
/// [`HierarchyKind`] without allocating; [`HierarchyKindDef::custom`] names
/// any other kind (an enclosure, an MCU board, a PSU).
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct HierarchyKindDef {
    name: std::borrow::Cow<'static, str>,
    flags: HierarchyKindFlags,
}

impl HierarchyKindDef {
    /// A kind outside the built-in vocabulary, with the flags it declares.
    pub fn custom(name: impl Into<String>, flags: HierarchyKindFlags) -> Self {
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
    pub fn flags(&self) -> HierarchyKindFlags {
        self.flags
    }

    /// The built-in kind with this name, if any.
    pub fn well_known(&self) -> Option<HierarchyKind> {
        HierarchyKind::from_name(&self.name)
    }

    /// The in-memory kind: the built-in kind, or `HierarchyKind::Other`.
    pub fn kind(&self) -> HierarchyKind {
        self.well_known().unwrap_or(HierarchyKind::Other)
    }
}

impl From<HierarchyKind> for HierarchyKindDef {
    fn from(kind: HierarchyKind) -> Self {
        Self {
            name: std::borrow::Cow::Borrowed(kind.name()),
            flags: kind.capabilities(),
        }
    }
}

impl PartialEq<HierarchyKind> for HierarchyKindDef {
    fn eq(&self, other: &HierarchyKind) -> bool {
        self.well_known() == Some(*other)
    }
}

/// Authoritative hierarchy row supplied to the streaming graph builder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HierarchyNodeSpec {
    pub id: HierarchyNodeId,
    pub parent: Option<HierarchyNodeId>,
    pub kind: HierarchyKindDef,
    pub sibling_order: u32,
    pub traversal_order: u32,
    pub label: String,
    /// Explicit logical Plane identity; absence remains unknown.
    pub logical_plane_ordinal: Option<u32>,
    /// Exact resolved switch tier; only Switch nodes may carry it.
    pub switch_tier: Option<SwitchTierAssignment>,
}

impl HierarchyNodeSpec {
    /// Construct one exact hierarchy row. `label` is display-only.
    pub fn new(
        id: HierarchyNodeId,
        parent: Option<HierarchyNodeId>,
        kind: impl Into<HierarchyKindDef>,
        sibling_order: u32,
        traversal_order: u32,
        label: impl Into<String>,
    ) -> Self {
        Self {
            id,
            parent,
            kind: kind.into(),
            sibling_order,
            traversal_order,
            label: label.into(),
            logical_plane_ordinal: None,
            switch_tier: None,
        }
    }
}

impl HierarchyNodeSpec {
    /// Attach an explicitly known ordinal, or retain unknown. Only Plane may carry Some.
    pub fn with_logical_plane_ordinal(mut self, ordinal: Option<u32>) -> Self {
        self.logical_plane_ordinal = ordinal;
        self
    }
}

impl HierarchyNodeSpec {
    /// Attach the exact resolved switch tier. Only Switch nodes may carry one.
    pub fn with_switch_tier(mut self, tier: Option<SwitchTierAssignment>) -> Self {
        self.switch_tier = tier;
        self
    }
}

/// Validate per-node tier assignments and derive the dense ordered tier table.
pub(crate) fn switch_tier_table(
    hierarchy: &[HierarchyNodeSpec],
) -> std::result::Result<Vec<(SwitchTierRole, String)>, String> {
    let mut table: Vec<Option<(SwitchTierRole, String)>> = Vec::new();
    for node in hierarchy {
        let Some(tier) = &node.switch_tier else {
            continue;
        };
        if node.kind != HierarchyKind::Switch {
            return Err(format!(
                "switch tier is only valid on Switch hierarchy nodes, found {}",
                node.kind.name()
            ));
        }
        if tier.name.is_empty() || tier.name.contains(['\n', '\r']) {
            return Err(format!(
                "switch tier {} name is empty or contains a line break",
                tier.ordinal
            ));
        }
        let index = tier.ordinal as usize;
        if index >= table.len() {
            table.resize(index + 1, None);
        }
        match &table[index] {
            Some((role, name)) if *role != tier.role || *name != tier.name => {
                return Err(format!(
                    "switch tier ordinal {} has contradictory role or name",
                    tier.ordinal
                ));
            }
            _ => table[index] = Some((tier.role, tier.name.clone())),
        }
    }
    let table = table
        .into_iter()
        .enumerate()
        .map(|(ordinal, row)| {
            row.ok_or_else(|| format!("switch tier ordinal {ordinal} has no switch"))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut names = HashSet::with_capacity(table.len());
    for (_, name) in &table {
        if !names.insert(name.as_str()) {
            return Err(format!("duplicate switch tier name '{name}'"));
        }
    }
    Ok(table)
}

pub(crate) fn validate_logical_plane_ordinal(
    kind: HierarchyKind,
    ordinal: Option<u32>,
) -> std::result::Result<(), String> {
    if ordinal.is_some() && kind != HierarchyKind::Plane {
        return Err("logical plane ordinal is only valid on Plane hierarchy nodes".into());
    }
    Ok(())
}

pub(crate) fn encode_logical_plane_ordinal(ordinal: Option<u32>) -> [u8; 8] {
    let mut row = [0; 8];
    row[..4].copy_from_slice(&u32::from(ordinal.is_some()).to_le_bytes());
    row[4..].copy_from_slice(&ordinal.unwrap_or(0).to_le_bytes());
    row
}

fn decode_logical_plane_ordinal(row: &[u8; 8]) -> std::result::Result<Option<u32>, String> {
    let present = u32::from_le_bytes(row[..4].try_into().expect("fixed row"));
    let value = u32::from_le_bytes(row[4..].try_into().expect("fixed row"));
    match (present, value) {
        (0, 0) => Ok(None),
        (1, value) => Ok(Some(value)),
        _ => Err("noncanonical logical plane ordinal presence or absent payload".into()),
    }
}

/// Switch-tier tables.
struct SwitchTierIdentity {
    ordinals: MappedArray<[u8; 8]>,
    roles: Vec<SwitchTierRole>,
    names: Vec<String>,
}

/// Fixed-width hierarchy row stored in `identity/hierarchy.bin`.
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct PackedHierarchyNode {
    pub id: u64,
    pub parent: u32,
    pub kind: u8,
    pub _reserved: [u8; 3],
    pub sibling_order: u32,
    pub traversal_order: u32,
}

/// Fixed-width reachability header stored in `identity/reachability_header.bin`.
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct PackedReachabilityHeader {
    /// 0 = global, 1 = explicit domains.
    pub kind: u8,
    pub _reserved: [u8; 3],
    pub domain_count: u32,
}

/// Memory-mapped typed identity tables for a graph.
pub(crate) struct TypedIdentityIndex {
    hierarchy: MappedArray<PackedHierarchyNode>,
    logical_plane_ordinals: Option<MappedArray<[u8; 8]>>,
    /// Per-node tier ordinal rows plus the ordered tier table.
    switch_tiers: Option<SwitchTierIdentity>,
    labels: Vec<String>,
    node_id_to_index: FxHashMap<u64, u32>,
    vertex_parents: MappedArray<u32>,
    containment_offsets: MappedArray<u64>,
    containment_members: MappedArray<u32>,
    reachability_header: PackedReachabilityHeader,
    reachability_offsets: MappedArray<u64>,
    reachability_members: MappedArray<u32>,
    vertex_domains: MappedArray<u32>,
}

impl TypedIdentityIndex {
    pub(crate) fn open_snapshot(
        snapshot: &GraphArtifactSnapshot,
        relative_dir: &Path,
        vertices: &VertexData,
        metadata: &GraphMetadata,
        kinds: &KindRegistry,
    ) -> Result<Self> {
        let hierarchy = MappedArray::open_snapshot(snapshot, &relative_dir.join("hierarchy.bin"))?;
        let logical_plane_ordinals = Some(MappedArray::open_snapshot(
            snapshot,
            &relative_dir.join("logical_plane_ordinals.bin"),
        )?);
        let switch_tiers = {
            let ordinals = MappedArray::open_snapshot(
                snapshot,
                &relative_dir.join("switch_tier_ordinals.bin"),
            )?;
            let roles: MappedArray<u8> =
                MappedArray::open_snapshot(snapshot, &relative_dir.join("switch_tier_roles.bin"))?;
            let names =
                BufReader::new(snapshot.open_file(relative_dir.join("switch_tier_names.txt"))?)
                    .lines()
                    .collect::<std::io::Result<Vec<_>>>()?;
            let roles = roles
                .as_slice()
                .iter()
                .enumerate()
                .map(|(ordinal, &role)| {
                    SwitchTierRole::from_u8(role).ok_or_else(|| {
                        GraphError::InvalidFormat(format!(
                            "switch tier {ordinal} has unknown role {role}"
                        ))
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            Some(SwitchTierIdentity {
                ordinals,
                roles,
                names,
            })
        };
        let labels = BufReader::new(snapshot.open_file(relative_dir.join("hierarchy_labels.txt"))?)
            .lines()
            .collect::<std::io::Result<Vec<_>>>()?;
        let vertex_parents =
            MappedArray::open_snapshot(snapshot, &relative_dir.join("vertex_parents.bin"))?;
        let containment_offsets =
            MappedArray::open_snapshot(snapshot, &relative_dir.join("containment_offsets.bin"))?;
        let containment_members =
            MappedArray::open_snapshot(snapshot, &relative_dir.join("containment_members.bin"))?;
        let header_rows: MappedArray<PackedReachabilityHeader> =
            MappedArray::open_snapshot(snapshot, &relative_dir.join("reachability_header.bin"))?;
        if header_rows.len() != 1 {
            return Err(GraphError::InvalidFormat(format!(
                "reachability header cardinality {} does not equal 1",
                header_rows.len()
            )));
        }
        let reachability_header = *header_rows.get(0).expect("cardinality checked");
        let reachability_offsets =
            MappedArray::open_snapshot(snapshot, &relative_dir.join("reachability_offsets.bin"))?;
        let reachability_members =
            MappedArray::open_snapshot(snapshot, &relative_dir.join("reachability_members.bin"))?;
        let vertex_domains =
            MappedArray::open_snapshot(snapshot, &relative_dir.join("vertex_domains.bin"))?;

        let mut index = Self {
            hierarchy,
            logical_plane_ordinals,
            switch_tiers,
            labels,
            node_id_to_index: FxHashMap::default(),
            vertex_parents,
            containment_offsets,
            containment_members,
            reachability_header,
            reachability_offsets,
            reachability_members,
            vertex_domains,
        };
        index.validate(vertices, metadata, kinds)?;
        Ok(index)
    }

    fn validate(
        &mut self,
        vertices: &VertexData,
        metadata: &GraphMetadata,
        kinds: &KindRegistry,
    ) -> Result<()> {
        let node_count = self.hierarchy.len();
        if let Some(ordinals) = &self.logical_plane_ordinals {
            if ordinals.len() != node_count {
                return Err(GraphError::InvalidFormat(
                    "logical plane ordinal cardinality differs from hierarchy".into(),
                ));
            }
        }
        let vertex_count = usize::try_from(metadata.num_vertices).map_err(|_| {
            GraphError::InvalidFormat("vertex count does not fit this platform".into())
        })?;
        if node_count == 0 {
            return Err(GraphError::InvalidFormat(
                "typed identity hierarchy is empty".into(),
            ));
        }
        if self.labels.len() != node_count {
            return Err(GraphError::InvalidFormat(format!(
                "hierarchy label cardinality {} does not equal hierarchy cardinality {node_count}",
                self.labels.len()
            )));
        }
        if metadata.hierarchy_nodes != node_count as u64 {
            return Err(GraphError::InvalidFormat(format!(
                "hierarchy table cardinality {node_count} does not equal metadata {}",
                metadata.hierarchy_nodes
            )));
        }
        if self.vertex_parents.len() != vertex_count {
            return Err(GraphError::InvalidFormat(format!(
                "vertex parent table cardinality {} does not equal vertex cardinality {vertex_count}",
                self.vertex_parents.len()
            )));
        }

        // Kind bytes index identity/kinds.json, in first-use order (RT-ARCH-779).
        check_first_use(
            KindAxis::Hierarchy,
            self.hierarchy.as_slice().iter().map(|node| node.kind),
            kinds.hierarchy_len(),
        )?;
        let mut traversal_orders = HashSet::with_capacity(node_count);
        let mut sibling_orders: HashMap<u32, HashSet<u32>> = HashMap::new();
        for (index, node) in self.hierarchy.as_slice().iter().enumerate() {
            if node._reserved != [0; 3] {
                return Err(GraphError::InvalidFormat(format!(
                    "hierarchy row {index} has nonzero reserved bytes 13-15"
                )));
            }
            if self
                .node_id_to_index
                .insert(node.id, index as u32)
                .is_some()
            {
                return Err(GraphError::InvalidFormat(format!(
                    "duplicate hierarchy stable ID {:016x}",
                    node.id
                )));
            }
            let kind = kinds.hierarchy(node.kind).kind;
            if let Some(ordinals) = &self.logical_plane_ordinals {
                let ordinal =
                    decode_logical_plane_ordinal(ordinals.get(index).expect("cardinality checked"))
                        .map_err(GraphError::InvalidFormat)?;
                validate_logical_plane_ordinal(kind, ordinal).map_err(GraphError::InvalidFormat)?;
            }
            if node.parent != NO_INDEX && node.parent as usize >= node_count {
                return Err(GraphError::InvalidFormat(format!(
                    "hierarchy parent reference {} for node {index} is outside {node_count} nodes",
                    node.parent
                )));
            }
            if node.parent == index as u32 {
                return Err(GraphError::InvalidFormat(format!(
                    "hierarchy parent cycle at node {index}"
                )));
            }
            if !traversal_orders.insert(node.traversal_order) {
                return Err(GraphError::InvalidFormat(format!(
                    "duplicate hierarchy traversal order {}",
                    node.traversal_order
                )));
            }
            let siblings = sibling_orders.entry(node.parent).or_default();
            if !siblings.insert(node.sibling_order) {
                return Err(GraphError::InvalidFormat(format!(
                    "duplicate sibling order {} under parent {}",
                    node.sibling_order, node.parent
                )));
            }
        }
        if traversal_orders.len() != node_count
            || !(0..node_count as u32).all(|order| traversal_orders.contains(&order))
        {
            return Err(GraphError::InvalidFormat(
                "hierarchy traversal order is not a complete 0-based sequence".into(),
            ));
        }
        for (parent, orders) in sibling_orders {
            if !(0..orders.len() as u32).all(|order| orders.contains(&order)) {
                return Err(GraphError::InvalidFormat(format!(
                    "sibling order under parent {parent} is not a complete 0-based sequence"
                )));
            }
        }
        self.validate_acyclic_hierarchy()?;
        let parents = self
            .hierarchy
            .as_slice()
            .iter()
            .map(|node| node.parent)
            .collect::<Vec<_>>();
        let sibling_orders = self
            .hierarchy
            .as_slice()
            .iter()
            .map(|node| node.sibling_order)
            .collect::<Vec<_>>();
        let traversal_orders = self
            .hierarchy
            .as_slice()
            .iter()
            .map(|node| node.traversal_order)
            .collect::<Vec<_>>();
        validate_canonical_hierarchy_order(&parents, &sibling_orders, &traversal_orders)
            .map_err(GraphError::InvalidFormat)?;

        for (vertex, &parent) in self.vertex_parents.as_slice().iter().enumerate() {
            if parent as usize >= node_count {
                return Err(GraphError::InvalidFormat(format!(
                    "vertex parent reference {parent} for vertex {vertex} is outside {node_count} nodes"
                )));
            }
            let owner = kinds.hierarchy(self.hierarchy.as_slice()[parent as usize].kind);
            if !owner.flags.owns_ports {
                return Err(GraphError::InvalidFormat(format!(
                    "vertex {vertex} parent {parent} kind {} cannot own ports",
                    owner.name
                )));
            }
        }
        self.validate_switch_tiers(vertices, node_count, kinds)?;
        self.validate_containment(vertex_count, node_count)?;
        self.validate_reachability(vertices, metadata, vertex_count, kinds)?;
        Ok(())
    }

    /// Per-node ordinals are canonical, only on Switch nodes, in
    /// range, and dense over a duplicate-free tier table. Every leaf/spine/core
    /// port vertex is owned by a tiered switch, and every switch-port vertex
    /// of a tiered switch has its role's type. An empty table therefore
    /// admits no role-typed vertex (RT-ARCH-763).
    fn validate_switch_tiers(
        &self,
        vertices: &VertexData,
        node_count: usize,
        kinds: &KindRegistry,
    ) -> Result<()> {
        let Some(tiers) = &self.switch_tiers else {
            return Ok(());
        };
        if tiers.ordinals.len() != node_count {
            return Err(GraphError::InvalidFormat(
                "switch tier ordinal cardinality differs from hierarchy".into(),
            ));
        }
        if tiers.names.len() != tiers.roles.len() {
            return Err(GraphError::InvalidFormat(format!(
                "switch tier name cardinality {} differs from role cardinality {}",
                tiers.names.len(),
                tiers.roles.len()
            )));
        }
        let mut names = HashSet::with_capacity(tiers.names.len());
        for name in &tiers.names {
            if name.is_empty() || !names.insert(name.as_str()) {
                return Err(GraphError::InvalidFormat(format!(
                    "switch tier name '{name}' is empty or duplicated"
                )));
            }
        }
        let mut used = vec![false; tiers.roles.len()];
        for (index, node) in self.hierarchy.as_slice().iter().enumerate() {
            let ordinal = decode_logical_plane_ordinal(
                tiers.ordinals.get(index).expect("cardinality checked"),
            )
            .map_err(|_| {
                GraphError::InvalidFormat(format!(
                    "hierarchy node {index} has a noncanonical switch tier row"
                ))
            })?;
            let Some(ordinal) = ordinal else {
                continue;
            };
            let kind = kinds.hierarchy(node.kind).kind;
            if kind != HierarchyKind::Switch {
                return Err(GraphError::InvalidFormat(format!(
                    "hierarchy node {index} of kind {kind:?} carries switch tier {ordinal}"
                )));
            }
            let Some(slot) = used.get_mut(ordinal as usize) else {
                return Err(GraphError::InvalidFormat(format!(
                    "hierarchy node {index} switch tier {ordinal} is outside {} tiers",
                    tiers.roles.len()
                )));
            };
            *slot = true;
        }
        if let Some(ordinal) = used.iter().position(|used| !used) {
            return Err(GraphError::InvalidFormat(format!(
                "switch tier {ordinal} has no Switch hierarchy node"
            )));
        }
        for (vertex, &parent) in self.vertex_parents.as_slice().iter().enumerate() {
            // Compare resolved kinds, never stored bytes: a byte is a table
            // index, not an enum code (RT-ARCH-779).
            let vertex_kind = kinds.vertex(vertices.kinds.as_slice()[vertex]);
            let node_type = vertex_kind.kind;
            let is_role_typed = matches!(
                node_type,
                NodeType::LeafPort | NodeType::SpinePort | NodeType::CorePort
            );
            let owner_role = decode_logical_plane_ordinal(
                tiers
                    .ordinals
                    .get(parent as usize)
                    .expect("parent index validated"),
            )
            .expect("row validated")
            .map(|ordinal| tiers.roles[ordinal as usize]);
            match owner_role {
                Some(role) => {
                    let is_switch_port = is_role_typed || node_type == NodeType::GenericPort;
                    if is_switch_port && node_type != role.port_node_type() {
                        return Err(GraphError::InvalidFormat(format!(
                            "vertex {vertex} kind {} differs from its tier role {role:?}",
                            vertex_kind.name
                        )));
                    }
                }
                None if is_role_typed => {
                    return Err(GraphError::InvalidFormat(format!(
                        "vertex {vertex} has a tier port type but no tiered owner switch"
                    )));
                }
                None => {}
            }
        }
        Ok(())
    }

    fn validate_acyclic_hierarchy(&self) -> Result<()> {
        let nodes = self.hierarchy.as_slice();
        let mut colors = vec![0u8; nodes.len()];
        for start in 0..nodes.len() {
            let mut current = start;
            let mut chain = Vec::new();
            loop {
                match colors[current] {
                    2 => break,
                    1 => {
                        return Err(GraphError::InvalidFormat(format!(
                            "hierarchy parent cycle reaches node {current}"
                        )));
                    }
                    _ => {
                        colors[current] = 1;
                        chain.push(current);
                        let parent = nodes[current].parent;
                        if parent == NO_INDEX {
                            break;
                        }
                        current = parent as usize;
                    }
                }
            }
            for node in chain {
                colors[node] = 2;
            }
        }
        Ok(())
    }

    fn validate_containment(&self, vertex_count: usize, node_count: usize) -> Result<()> {
        if self.containment_offsets.len() != node_count + 1 {
            return Err(GraphError::InvalidFormat(format!(
                "containment offset cardinality {} does not equal hierarchy cardinality + 1 ({})",
                self.containment_offsets.len(),
                node_count + 1
            )));
        }
        if self.containment_members.len() != vertex_count {
            return Err(GraphError::InvalidFormat(format!(
                "containment member cardinality {} does not equal vertex cardinality {vertex_count}",
                self.containment_members.len()
            )));
        }
        let offsets = self.containment_offsets.as_slice();
        if offsets.first().copied() != Some(0)
            || offsets.last().copied() != Some(vertex_count as u64)
            || offsets.windows(2).any(|pair| pair[0] > pair[1])
        {
            return Err(GraphError::InvalidFormat(
                "containment offsets are not monotonic from 0 to the member cardinality".into(),
            ));
        }
        let mut seen = vec![false; vertex_count];
        for node in 0..node_count {
            for &vertex in &self.containment_members.as_slice()
                [offsets[node] as usize..offsets[node + 1] as usize]
            {
                if vertex as usize >= vertex_count {
                    return Err(GraphError::InvalidFormat(format!(
                        "containment member {vertex} for hierarchy node {node} is outside {vertex_count} vertices"
                    )));
                }
                if std::mem::replace(&mut seen[vertex as usize], true) {
                    return Err(GraphError::InvalidFormat(format!(
                        "vertex {vertex} appears more than once in device containment"
                    )));
                }
                if self.vertex_parents.as_slice()[vertex as usize] != node as u32 {
                    return Err(GraphError::InvalidFormat(format!(
                        "containment owner {node} contradicts vertex {vertex} parent {}",
                        self.vertex_parents.as_slice()[vertex as usize]
                    )));
                }
            }
        }
        if let Some(vertex) = seen.iter().position(|seen| !seen) {
            return Err(GraphError::InvalidFormat(format!(
                "vertex {vertex} is absent from device containment"
            )));
        }
        Ok(())
    }

    fn validate_reachability(
        &self,
        vertices: &VertexData,
        metadata: &GraphMetadata,
        vertex_count: usize,
        kinds: &KindRegistry,
    ) -> Result<()> {
        // Endpoints have mandatory coverage. An authored domain may also
        // select an ordinary switch port without making its peers mandatory.
        let kind_of = |vertex: usize| kinds.vertex(vertices.kinds.as_slice()[vertex]);
        let is_endpoint = |vertex: usize| kind_of(vertex).flags.endpoint;
        let accepts_member = |vertex: usize| {
            is_endpoint(vertex)
                || (self.reachability_header.kind == 1 && kind_of(vertex).kind.is_switch_port())
        };
        let domain_count = self.reachability_header.domain_count as usize;
        if self.reachability_header._reserved != [0; 3] {
            return Err(GraphError::InvalidFormat(
                "reachability header has nonzero reserved bytes 1-3".into(),
            ));
        }
        if !matches!(self.reachability_header.kind, 0 | 1) {
            return Err(GraphError::InvalidFormat(format!(
                "unknown reachability scope kind {}",
                self.reachability_header.kind
            )));
        }
        if self.reachability_header.kind == 0 && domain_count != 1 {
            return Err(GraphError::InvalidFormat(format!(
                "global reachability scope declares {domain_count} domains instead of 1"
            )));
        }
        if self.reachability_header.kind == 1 && domain_count == 0 {
            return Err(GraphError::InvalidFormat(
                "explicit reachability scope declares no domains".into(),
            ));
        }
        if metadata.reachability_domains != domain_count as u32 {
            return Err(GraphError::InvalidFormat(format!(
                "reachability domain cardinality {domain_count} does not equal metadata {}",
                metadata.reachability_domains
            )));
        }
        if self.reachability_offsets.len() != domain_count + 1 {
            return Err(GraphError::InvalidFormat(format!(
                "reachability offset cardinality {} does not equal domain cardinality + 1 ({})",
                self.reachability_offsets.len(),
                domain_count + 1
            )));
        }
        if self.vertex_domains.len() != vertex_count {
            return Err(GraphError::InvalidFormat(format!(
                "vertex domain table cardinality {} does not equal vertex cardinality {vertex_count}",
                self.vertex_domains.len()
            )));
        }
        let offsets = self.reachability_offsets.as_slice();
        if offsets.first().copied() != Some(0)
            || offsets.last().copied() != Some(self.reachability_members.len() as u64)
            || offsets.windows(2).any(|pair| pair[0] > pair[1])
        {
            return Err(GraphError::InvalidFormat(
                "reachability offsets are not monotonic from 0 to the member cardinality".into(),
            ));
        }
        let mut seen = vec![false; vertex_count];
        for domain in 0..domain_count {
            let members = &self.reachability_members.as_slice()
                [offsets[domain] as usize..offsets[domain + 1] as usize];
            if self.reachability_header.kind == 1 && members.is_empty() {
                return Err(GraphError::InvalidFormat(format!(
                    "explicit reachability domain {domain} is empty"
                )));
            }
            for &vertex in members {
                if vertex as usize >= vertex_count {
                    return Err(GraphError::InvalidFormat(format!(
                        "reachability domain member {vertex} in domain {domain} is outside {vertex_count} vertices"
                    )));
                }
                if !accepts_member(vertex as usize) {
                    return Err(GraphError::InvalidFormat(format!(
                        "reachability domain {domain} member {vertex} is not an endpoint vertex"
                    )));
                }
                if std::mem::replace(&mut seen[vertex as usize], true) {
                    return Err(GraphError::InvalidFormat(format!(
                        "endpoint vertex {vertex} appears in more than one reachability membership"
                    )));
                }
                if self.vertex_domains.as_slice()[vertex as usize] != domain as u32 {
                    return Err(GraphError::InvalidFormat(format!(
                        "reachability domain {domain} contradicts vertex {vertex} domain {}",
                        self.vertex_domains.as_slice()[vertex as usize]
                    )));
                }
            }
        }
        for vertex in 0..vertex_count {
            let is_endpoint = is_endpoint(vertex);
            if is_endpoint && !seen[vertex] {
                return Err(GraphError::InvalidFormat(format!(
                    "endpoint vertex {vertex} has no reachability domain"
                )));
            }
            if !seen[vertex] && self.vertex_domains.as_slice()[vertex] != NO_INDEX {
                return Err(GraphError::InvalidFormat(format!(
                    "non-endpoint vertex {vertex} has reachability domain {}",
                    self.vertex_domains.as_slice()[vertex]
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn node_count(&self) -> usize {
        self.hierarchy.len()
    }

    pub(crate) fn logical_plane_ordinal(&self, index: u32) -> Option<u32> {
        self.logical_plane_ordinals.as_ref().and_then(|rows| {
            decode_logical_plane_ordinal(
                rows.get(index as usize).expect("validated hierarchy index"),
            )
            .expect("validated ordinal encoding")
        })
    }

    /// The ordered tier table.
    pub(crate) fn switch_tier_table(&self) -> Option<Vec<SwitchTierRef<'_>>> {
        self.switch_tiers.as_ref().map(|tiers| {
            tiers
                .roles
                .iter()
                .zip(&tiers.names)
                .enumerate()
                .map(|(ordinal, (&role, name))| SwitchTierRef {
                    ordinal: ordinal as u32,
                    role,
                    name,
                })
                .collect()
        })
    }

    /// Exact tier ordinal of one hierarchy node.
    pub(crate) fn switch_tier_ordinal(&self, index: u32) -> Option<u32> {
        self.switch_tiers.as_ref().and_then(|tiers| {
            decode_logical_plane_ordinal(
                tiers
                    .ordinals
                    .get(index as usize)
                    .expect("validated hierarchy index"),
            )
            .expect("validated ordinal encoding")
        })
    }

    /// Typed role of one tier-table ordinal.
    pub(crate) fn switch_tier_role(&self, ordinal: u32) -> Option<SwitchTierRole> {
        self.switch_tiers
            .as_ref()
            .and_then(|tiers| tiers.roles.get(ordinal as usize).copied())
    }

    pub(crate) fn node(&self, index: u32) -> Option<&PackedHierarchyNode> {
        self.hierarchy.get(index as usize)
    }

    pub(crate) fn node_index(&self, id: HierarchyNodeId) -> Option<u32> {
        self.node_id_to_index.get(&id.raw()).copied()
    }

    pub(crate) fn label(&self, index: u32) -> Option<&str> {
        self.labels.get(index as usize).map(String::as_str)
    }

    pub(crate) fn vertex_parent(&self, vertex: u32) -> Option<u32> {
        self.vertex_parents.get(vertex as usize).copied()
    }

    pub(crate) fn owned_vertices(&self, node: u32) -> &[u32] {
        let offsets = self.containment_offsets.as_slice();
        let start = offsets[node as usize] as usize;
        let end = offsets[node as usize + 1] as usize;
        &self.containment_members.as_slice()[start..end]
    }

    pub(crate) fn reachability_scope(&self) -> ReachabilityScopeView<'_> {
        ReachabilityScopeView { identity: self }
    }
}

/// Borrowed mmap-backed reachability-domain view.
#[derive(Clone, Copy)]
pub struct ReachabilityScopeView<'a> {
    identity: &'a TypedIdentityIndex,
}

impl std::fmt::Debug for ReachabilityScopeView<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ReachabilityScopeView")
            .field("global", &self.is_global())
            .field("domain_count", &self.domain_count())
            .finish()
    }
}

impl<'a> ReachabilityScopeView<'a> {
    /// Whether the authored obligation is global reachability.
    pub fn is_global(&self) -> bool {
        self.identity.reachability_header.kind == 0
    }

    /// Number of exact compute domains.
    pub fn domain_count(&self) -> usize {
        self.identity.reachability_header.domain_count as usize
    }

    /// Runtime vertex indices in one exact domain.
    pub fn domain(&self, domain: u32) -> Option<&'a [u32]> {
        let offsets = self.identity.reachability_offsets.as_slice();
        let domain = domain as usize;
        let (&start, &end) = (offsets.get(domain)?, offsets.get(domain + 1)?);
        Some(&self.identity.reachability_members.as_slice()[start as usize..end as usize])
    }

    /// Exact domain of a compute vertex, or `None` for a non-compute vertex.
    pub fn domain_of(&self, vertex: u32) -> Option<u32> {
        match self.identity.vertex_domains.get(vertex as usize).copied()? {
            NO_INDEX => None,
            domain => Some(domain),
        }
    }
}
