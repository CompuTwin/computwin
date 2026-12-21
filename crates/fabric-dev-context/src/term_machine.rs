//! The term form of a machine (RT-ARCH-1040): what `target`, the MCP worker and every fixed query
//! operation read from a sealed term model (`model.sqlite`) at any size.
//!
//! * No flat `FabricDef`, no `MaterializedView` of the design, no per-instance index. A call costs
//!   terms, runs and depth, never placements (law 1 of the V1 program).
//! * An entity is addressed by its instance path. [`TermMachine::locate`] resolves it down the
//!   cell chain (one lookup per segment), so it costs the depth and the own rows of the
//!   placements on the chain.
//! * A listing walks the placements depth first in natural path order, an entity's own records
//!   first and then its cells. A cursor is an [`AddressCursor`] (an address and a position inside
//!   it), never an offset into a flat list, so resuming costs the depth. A subtree whose rollup
//!   holds no instance is skipped, never walked.
//! * The records of one placement come from `fabric_engine::scoped_records` (the one builder the
//!   viewer, `artifacts` and the manufacturing import share).
//!
//! The flat `SystemModel` arm of `native.rs` stays until slice E1 and gains no reader.

use crate::native::NativeLoadError;
use fabric_engine::{
    model_store,
    scoped_records::{Placement, ScopedRecords},
};
use fabric_model::materialized::{LengthMethod, MaterializeDefaults, MaterializedView};
use fabric_model::normalized::{RowKey, Table};
use fabric_model::path_order::compare_paths;
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    path::Path,
    sync::{Arc, OnceLock},
};

/// Materialization of a placement's own records: the part families of the target contract (the
/// strands, BOM and connector records come with the route families).
const PARTS: MaterializeDefaults = MaterializeDefaults {
    length_method: LengthMethod::Euclidean,
    slack_pct: 0.0,
    units: "m",
    skip_strands: true,
    skip_bom: true,
    skip_connectors: true,
};

/// The kinds of entity a placement owns in its part rows, in the order a listing gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityKind {
    Rack,
    RackEquipment,
    Panel,
    Device,
    InternalComponent,
    InternalPort,
    /// A port of a device, in either bank: the key is the port's path.
    FabricPort,
    /// A port of a panel, in either face: the key is the port's path (the ports that connector
    /// rows back; empty until the route rows are read).
    PanelPort,
    /// A service resource: `{owner}/{id}` of an instance's resource, the bare id of a fabric one.
    ServiceResource,
    /// A cable: its id is the path of its cell (the authored id of every cable the term build
    /// makes), so a cable is found by resolving its path down the cells.
    Cable,
}

impl EntityKind {
    /// Every kind, in listing order.
    pub const ALL: [EntityKind; 10] = [
        EntityKind::Rack,
        EntityKind::RackEquipment,
        EntityKind::Panel,
        EntityKind::Device,
        EntityKind::InternalComponent,
        EntityKind::InternalPort,
        EntityKind::FabricPort,
        EntityKind::PanelPort,
        EntityKind::ServiceResource,
        EntityKind::Cable,
    ];

    fn rank(self) -> u8 {
        self as u8
    }
}

/// Where a listing resumes: the address of the placement of the last item given and the position
/// inside it (the kind rank and key of the last entity). Opaque on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddressCursor {
    pub address: String,
    pub kind_rank: u8,
    pub key: String,
}

/// An entity and the placement whose rows own it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Located {
    pub kind: EntityKind,
    /// The identity of the entity: a rack id, a path or a panel id.
    pub key: String,
    /// The address of the placement that owns the entity's row.
    pub owner: String,
    /// The table of the row that holds the entity (`Table::name()`: "switches", "computes",
    /// "racks", "rack_equipment", "panels") and its key in the owner's term.
    pub table: &'static str,
    pub row_key: String,
}

/// One page of a listing.
#[derive(Clone, Debug)]
pub struct EntityPage {
    pub items: Vec<Located>,
    pub next: Option<AddressCursor>,
}

/// Counts of the entities of each countable kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub racks: u128,
    pub rack_equipment: u128,
    pub panels: u128,
    pub devices: u128,
    pub internal_components: u128,
}

impl Counts {
    fn add(&mut self, other: &Counts) {
        self.racks += other.racks;
        self.rack_equipment += other.rack_equipment;
        self.panels += other.panels;
        self.devices += other.devices;
        self.internal_components += other.internal_components;
    }
}

/// The placements of one context of one base term, as one group: how many, and the first of them
/// (the least address in depth-first cell order, which is natural path order for the spellings a
/// generate scope writes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermGroup {
    pub term: fabric_model::normalized::TermKey,
    pub context: u32,
    pub count: u128,
    pub example: String,
}

/// Why a term query failed.
#[derive(Debug, Clone)]
pub enum TermError {
    /// The stored model could not be read.
    Store(String),
    /// A cursor does not belong to this model.
    Cursor(String),
}

impl std::fmt::Display for TermError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(message) | Self::Cursor(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for TermError {}

fn store(error: impl std::fmt::Display) -> TermError {
    TermError::Store(format!("{error:#}"))
}

/// A sealed term model read for the target session: the terms, never a flat fabric.
pub struct TermMachine {
    records: ScopedRecords,
    specifications: serde_json::Map<String, serde_json::Value>,
    binding_keys: BTreeMap<String, String>,
    producer: fabric_model::disclosures::ProducerDisclosures,
    /// The sorted entities of recently read placements, by address: a listing reads a placement's
    /// rows once for all its pages. Bounded; cleared when full.
    owned: std::sync::Mutex<std::collections::HashMap<String, Arc<Owned>>>,
    /// Exact unfiltered listing totals, composed once over representative contexts.
    listing_totals: std::sync::OnceLock<Result<[u128; EntityKind::ALL.len()], TermError>>,
    fabric_resources: OnceLock<Vec<Located>>,
    cable_row_totals:
        std::sync::Mutex<std::collections::HashMap<(fabric_model::normalized::TermKey, u32), u128>>,
    no_connect_total: std::sync::OnceLock<Result<u128, TermError>>,
    /// The entities of a context of a base term and everything below one placement of it.
    totals: std::sync::Mutex<
        std::collections::HashMap<(fabric_model::normalized::TermKey, u32), Counts>,
    >,
    /// The internal components below one placement of a context of a base term, by kind.
    kinds_below: std::sync::Mutex<
        std::collections::HashMap<
            (fabric_model::normalized::TermKey, u32),
            std::collections::BTreeMap<String, u128>,
        >,
    >,
}

/// The keys of the entities of `kind` that `view` holds: a rack id, a path or a panel id, the
/// path `{owner}/{id}` of an internal component, `{component path}/{port}` of an internal port.
fn keys_of(kind: EntityKind, view: &MaterializedView) -> Vec<String> {
    use fabric_model::internal_graph::component_path;
    match kind {
        EntityKind::Rack => view.racks.iter().map(|r| r.id.clone()).collect(),
        EntityKind::RackEquipment => view.rack_equipment.iter().map(|e| e.path.clone()).collect(),
        EntityKind::Panel => view.panels.iter().map(|p| p.id.clone()).collect(),
        EntityKind::Device => view.devices.iter().map(|d| d.path.clone()).collect(),
        EntityKind::FabricPort => view
            .devices
            .iter()
            .flat_map(|d| d.ports.iter().chain(&d.nvlink_ports))
            .map(|port| port.path.clone())
            .collect(),
        EntityKind::PanelPort => view
            .panels
            .iter()
            .flat_map(|p| p.ports_front.iter().chain(&p.ports_back))
            .cloned()
            .collect(),
        EntityKind::Cable => Vec::new(),
        EntityKind::ServiceResource => {
            let mut keys = Vec::new();
            if let Some(topology) = &view.internal_topology {
                for instance in &topology.instances {
                    keys.extend(instance.topology.resources.iter().map(|r| {
                        format!(
                            "{}/{}",
                            instance.owner_path,
                            fabric_model::identifier_escape::escape(&r.id)
                        )
                    }));
                }
                keys.extend(topology.fabric.resources.iter().map(|r| r.id.clone()));
            }
            keys
        }
        EntityKind::InternalComponent | EntityKind::InternalPort => {
            let mut keys = Vec::new();
            for instance in view.internal_topology.iter().flat_map(|t| &t.instances) {
                for component in &instance.topology.components {
                    let path = component_path(&instance.owner_path, &component.id);
                    if kind == EntityKind::InternalComponent {
                        keys.push(path);
                    } else {
                        keys.extend(component.ports.iter().map(|port| {
                            format!("{path}/{}", fabric_model::identifier_escape::escape(port))
                        }));
                    }
                }
            }
            keys
        }
    }
}

/// Fields that precede an entity's path in the public comparison. An internal port
/// also compares its unescaped terminal name after the component ID.
#[derive(Clone)]
pub(crate) struct ListingGroup {
    pub(crate) owner: String,
    pub(crate) member: String,
    pub(crate) port: Option<String>,
}

/// What a placement owns: its records and their keys by (kind rank, natural key order).
struct Owned {
    view: Arc<MaterializedView>,
    ranked: Vec<(u8, String)>,
    listing: [OnceLock<Arc<[ListingItem]>>; EntityKind::ALL.len()],
    internal_resource_listing: OnceLock<Arc<[ListingItem]>>,
    child_listings: ChildListings,
    groups: std::collections::HashMap<(u8, String), ListingGroup>,
    /// (kind rank, key) to the table and row key of the entity's row in the owner's term.
    rows: std::collections::HashMap<(u8, String), (&'static str, String)>,
}

/// An entity in public listing order. The owner address is shared by all its rows.
#[derive(Clone)]
struct ListingItem {
    rank: u8,
    key: String,
    address: Arc<str>,
    group: String,
    member: String,
    port: Option<String>,
}

impl ListingItem {
    fn new(rank: u8, key: String, address: Arc<str>, owned: &Owned) -> Self {
        #[cfg(test)]
        LISTING_ITEMS_PREPARED.set(LISTING_ITEMS_PREPARED.get() + 1);
        let fields = owned.groups.get(&(rank, key.clone()));
        Self {
            rank,
            group: fields.map_or_else(|| key.clone(), |f| f.owner.clone()),
            member: fields.map_or_else(String::new, |f| f.member.clone()),
            port: fields.and_then(|f| f.port.clone()),
            key,
            address,
        }
    }

    fn order(&self, other: &Self) -> Ordering {
        compare_paths(&self.group, &other.group)
            .then(self.rank.cmp(&other.rank))
            .then_with(|| compare_paths(&self.member, &other.member))
            .then_with(|| {
                compare_paths(
                    self.port.as_deref().unwrap_or(&self.key),
                    other.port.as_deref().unwrap_or(&other.key),
                )
            })
    }
}

impl Owned {
    fn ordered_listing(
        &self,
        address: &str,
        kind: EntityKind,
        omit_fabric_resources: bool,
    ) -> Arc<[ListingItem]> {
        let only_internal = kind == EntityKind::ServiceResource && omit_fabric_resources;
        let cached = if only_internal {
            &self.internal_resource_listing
        } else {
            &self.listing[kind.rank() as usize]
        };
        cached
            .get_or_init(|| {
                let address: Arc<str> = address.into();
                // `ranked` has already been sorted by kind and then by natural key.
                let start = self.ranked.partition_point(|(rank, _)| *rank < kind.rank());
                let mut items: Vec<_> = self.ranked[start..]
                    .iter()
                    .take_while(|(rank, _)| *rank == kind.rank())
                    .filter(|key| {
                        !only_internal
                            || self.rows.get(*key).is_none_or(|(table, _)| {
                                *table != Table::TopoFabricServiceResources.name()
                            })
                    })
                    .map(|(rank, key)| ListingItem::new(*rank, key.clone(), address.clone(), self))
                    .collect();
                items.sort_by(ListingItem::order);
                items.into()
            })
            .clone()
    }
}

/// The kinds whose subtree rollups share the same child-list masks.
const COUNTED_LISTING_KINDS: [EntityKind; 5] = [
    EntityKind::Rack,
    EntityKind::RackEquipment,
    EntityKind::Panel,
    EntityKind::Device,
    EntityKind::InternalComponent,
];
const ALL_LISTING_CHILDREN: usize = 1 << COUNTED_LISTING_KINDS.len();
const CABLE_LISTING_CHILDREN: usize = ALL_LISTING_CHILDREN + 1;
type ChildListings = [OnceLock<Result<Arc<[String]>, TermError>>; CABLE_LISTING_CHILDREN + 1];

fn listing_under(key: &str, cell: &str) -> bool {
    key == cell
        || key
            .strip_prefix(cell)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn scoped_listing_children(children: Arc<[String]>, address: &str, scope: &str) -> Arc<[String]> {
    if scope.is_empty() {
        return Arc::from([]);
    }
    if listing_under(address, scope) {
        return children;
    }
    let prefix = if address.is_empty() {
        scope
    } else if let Some(suffix) = scope
        .strip_prefix(address)
        .and_then(|s| s.strip_prefix('/'))
    {
        suffix
    } else {
        return Arc::from([]);
    };
    // Include any cell on the path to the scope, then its contiguous subtree.
    let mut selected: Vec<_> = prefix
        .match_indices('/')
        .filter_map(|(end, _)| {
            let parent = &prefix[..end];
            let index = children
                .binary_search_by(|name| compare_paths(name, parent))
                .ok()?;
            Some(children[index].clone())
        })
        .collect();
    let first = children.partition_point(|name| compare_paths(name, prefix) == Ordering::Less);
    let count = children[first..].partition_point(|name| listing_under(name, prefix));
    selected.extend(children[first..first + count].iter().cloned());
    selected.into()
}

/// A slice of one ordered placement's rows. An ancestor array can lend the
/// slice under a child to that child's frame without copying or sorting rows.
struct ListingRun {
    items: Arc<[ListingItem]>,
    next: usize,
    end: usize,
}

impl ListingRun {
    fn remaining(&self) -> &[ListingItem] {
        &self.items[self.next..self.end]
    }

    fn under(&self, scope: &str) -> Self {
        // Natural path order puts every descendant of a path in a contiguous range.
        let rows = self.remaining();
        let first =
            rows.partition_point(|item| compare_paths(&item.group, scope) == Ordering::Less);
        let count = rows[first..].partition_point(|item| listing_under(&item.group, scope));
        Self {
            items: self.items.clone(),
            next: self.next + first,
            end: self.next + first + count,
        }
    }

    fn skip_past(&mut self, item: &ListingItem) {
        self.next += self
            .remaining()
            .partition_point(|row| row.order(item) != Ordering::Greater);
    }
}

fn take_listing_group(items: &mut [ListingRun], cell: &str) -> Vec<ListingRun> {
    items
        .iter_mut()
        .filter_map(|run| {
            let group = run.under(cell);
            run.next = group.end;
            (group.next != group.end).then_some(group)
        })
        .collect()
}

#[cfg(test)]
std::thread_local! {
    pub(crate) static FABRIC_RESOURCE_LISTING_BUILDS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// How many placements' entity lists the machine keeps.
const OWNED_CACHE: usize = 256;

#[cfg(test)]
thread_local! {
    static LISTING_ITEMS_PREPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LISTING_CHILDREN_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static EMPTY_CABLE_FRAMES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl TermMachine {
    /// Check the seal against the captured bytes and read the model: O(terms and cells). No bound
    /// refuses it.
    pub fn open(source: &Path, bytes: &[u8], seal: &[u8]) -> Result<Self, NativeLoadError> {
        use sha2::{Digest, Sha256};
        let invalid = |error: String| NativeLoadError::InvalidSource {
            path: source.to_path_buf(),
            message: error,
        };
        let seal = crate::native::term_seal(source, &format!("{:x}", Sha256::digest(bytes)), seal)?;
        let stored = model_store::read_sealed(source, &seal)
            .map_err(|error| invalid(format!("{error:#}")))?;
        let producer = stored
            .disclosures()
            .map_err(|error| invalid(format!("{error:#}")))?;
        let specifications = stored
            .bindings
            .specifications
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let binding_keys = stored
            .bindings
            .bindings
            .iter()
            .filter_map(|(id, binding)| {
                Some((
                    id.clone(),
                    binding.get("specification_id")?.as_str()?.to_owned(),
                ))
            })
            .collect();
        let records =
            ScopedRecords::new(Arc::new(stored)).map_err(|e| invalid(format!("{e:#}")))?;
        Ok(Self {
            records,
            specifications,
            binding_keys,
            producer,
            owned: Default::default(),
            listing_totals: Default::default(),
            fabric_resources: Default::default(),
            cable_row_totals: Default::default(),
            no_connect_total: Default::default(),
            totals: Default::default(),
            kinds_below: Default::default(),
        })
    }

    /// The admitted component specifications by key.
    pub fn specifications(&self) -> &serde_json::Map<String, serde_json::Value> {
        &self.specifications
    }

    /// The producer disclosures the model was read with.
    pub fn producer(&self) -> &fabric_model::disclosures::ProducerDisclosures {
        &self.producer
    }

    /// The scoped records under this machine.
    pub fn records(&self) -> &ScopedRecords {
        &self.records
    }

    /// Flat instances strictly below the root, from the rollup.
    pub fn instances(&self) -> u128 {
        self.records.stored().instances
    }

    /// The specification the instance at `address` was bound to, by its binding's persisted key.
    pub fn bound_specification(&self, address: &str) -> Option<&serde_json::Value> {
        let placement = self.records.placement(address).ok()?;
        // Bindings belong to the module type. Placement variants replace its rows but share
        // the base term's specification.
        let stored = self.records.stored();
        let base = stored
            .model
            .terms
            .get(&placement.term)?
            .variant_of
            .unwrap_or(placement.term);
        let binding = stored.bindings.terms.get(&base)?;
        self.specifications.get(self.binding_keys.get(binding)?)
    }

    /// The records of the placement at `address`: only the rows its term holds.
    pub fn parts_at(&self, address: &str) -> Result<MaterializedView, TermError> {
        let at = self.records.placement(address).map_err(store)?;
        self.records.parts(&at, PARTS).map_err(store)
    }

    /// What the placement at `at` owns, from the cache or its rows.
    fn owned_by(&self, at: &Placement) -> Result<Arc<Owned>, TermError> {
        let cached = self
            .owned
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&at.address)
            .cloned();
        if let Some(owned) = cached {
            return Ok(owned);
        }
        let mut view = self.records.parts(at, PARTS).map_err(store)?;
        // The ports of a panel are the faces a connector ends on, unless the panel lists them.
        for panel in &mut view.panels {
            if panel.port_indexing == fabric_model::materialized::PanelPortIndexing::Ordered {
                continue;
            }
            let faces = self.records.panel_face_ids(&panel.id).map_err(store)?;
            let id = panel.id.clone();
            let back_positions = panel.back_positions.unwrap_or(panel.positions);
            panel.ports_front = (0..panel.positions)
                .map(|i| format!("{id}.p{i}.front"))
                .filter(|face| faces.contains(face))
                .collect();
            panel.ports_back = (0..back_positions)
                .map(|i| format!("{id}.p{i}.back"))
                .filter(|face| faces.contains(face))
                .collect();
        }
        let mut ranked = Vec::new();
        let mut cable_rows = Vec::new();
        {
            let start = RowKey {
                term: at.term,
                table: Table::Cables,
                key: String::new(),
            };
            for (key, _) in self
                .records
                .model()
                .rows
                .range(start..)
                .take_while(|(k, _)| k.term == at.term && k.table == Table::Cables)
            {
                // The row key is the cell's local name; the cable's path is below the placement.
                let path = if at.address.is_empty() {
                    key.key.clone()
                } else {
                    format!("{}/{}", at.address, key.key)
                };
                cable_rows.push((path, key.key.clone()));
            }
        }
        for kind in EntityKind::ALL {
            let mut keys = if kind == EntityKind::Cable {
                cable_rows.iter().map(|(path, _)| path.clone()).collect()
            } else {
                keys_of(kind, &view)
            };
            keys.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            ranked.extend(keys.into_iter().map(|k| (kind.rank(), k)));
        }
        let mut rows = std::collections::HashMap::new();
        let model = self.records.model();
        for (table, rank, field) in [
            (Table::Racks, EntityKind::Rack.rank(), "id"),
            (
                Table::RackEquipment,
                EntityKind::RackEquipment.rank(),
                "path",
            ),
            (Table::Panels, EntityKind::Panel.rank(), "id"),
            (Table::Switches, EntityKind::Device.rank(), "path"),
            (Table::Computes, EntityKind::Device.rank(), "path"),
        ] {
            let start = RowKey {
                term: at.term,
                table,
                key: String::new(),
            };
            for (key, value) in model
                .rows
                .range(start..)
                .take_while(|(k, _)| k.term == at.term && k.table == table)
            {
                if let Some(id) = value.get(field).and_then(|v| v.as_str()) {
                    let id = fabric_model::normalized::absolutize_str(id, &at.address);
                    rows.insert((rank, id), (table.name(), key.key.clone()));
                }
            }
        }
        let mut groups = std::collections::HashMap::new();
        for device in &view.devices {
            if let Some(row) = rows
                .get(&(EntityKind::Device.rank(), device.path.clone()))
                .cloned()
            {
                for (bank, ports) in [
                    ("ports", &device.ports),
                    ("nvlink_ports", &device.nvlink_ports),
                ] {
                    for port in ports {
                        let key = (EntityKind::FabricPort.rank(), port.path.clone());
                        rows.insert(key.clone(), row.clone());
                        groups.insert(
                            key,
                            ListingGroup {
                                owner: device.path.clone(),
                                member: bank.to_owned(),
                                port: None,
                            },
                        );
                    }
                }
            }
        }
        for panel in &view.panels {
            if let Some(row) = rows
                .get(&(EntityKind::Panel.rank(), panel.id.clone()))
                .cloned()
            {
                for (bank, ports) in [("front", &panel.ports_front), ("back", &panel.ports_back)] {
                    for port in ports {
                        let key = (EntityKind::PanelPort.rank(), port.clone());
                        rows.insert(key.clone(), row.clone());
                        groups.insert(
                            key,
                            ListingGroup {
                                owner: panel.id.clone(),
                                member: bank.to_owned(),
                                port: None,
                            },
                        );
                    }
                }
            }
        }
        for (path, local) in &cable_rows {
            rows.insert(
                (EntityKind::Cable.rank(), path.clone()),
                (Table::Cables.name(), local.clone()),
            );
        }
        let start = RowKey {
            term: at.term,
            table: Table::TopoInstances,
            key: String::new(),
        };
        for (key, value) in model
            .rows
            .range(start..)
            .take_while(|(k, _)| k.term == at.term && k.table == Table::TopoInstances)
        {
            let Some(owner) = value.get("owner_path").and_then(|v| v.as_str()) else {
                continue;
            };
            let owner = fabric_model::normalized::absolutize_str(owner, &at.address);
            let components = value
                .pointer("/topology/components")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten();
            for component in components {
                let Some(id) = component.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let path = fabric_model::internal_graph::component_path(&owner, id);
                let row = (Table::TopoInstances.name(), key.key.clone());
                for port in component
                    .get("ports")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.as_str())
                {
                    let key = (
                        EntityKind::InternalPort.rank(),
                        format!("{path}/{}", fabric_model::identifier_escape::escape(port)),
                    );
                    groups.insert(
                        key.clone(),
                        ListingGroup {
                            owner: owner.clone(),
                            member: id.to_owned(),
                            port: Some(port.to_owned()),
                        },
                    );
                    rows.insert(key, row.clone());
                }
                let key = (EntityKind::InternalComponent.rank(), path);
                groups.insert(
                    key.clone(),
                    ListingGroup {
                        owner: owner.clone(),
                        member: id.to_owned(),
                        port: None,
                    },
                );
                rows.insert(key, row);
            }
            for resource in value
                .pointer("/topology/resources")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|r| r.get("id").and_then(|v| v.as_str()))
            {
                let item_key = (
                    EntityKind::ServiceResource.rank(),
                    format!(
                        "{owner}/{}",
                        fabric_model::identifier_escape::escape(resource)
                    ),
                );
                groups.insert(
                    item_key.clone(),
                    ListingGroup {
                        owner: owner.clone(),
                        member: resource.to_owned(),
                        port: None,
                    },
                );
                rows.insert(item_key, (Table::TopoInstances.name(), key.key.clone()));
            }
        }
        let start = RowKey {
            term: at.term,
            table: Table::TopoFabricServiceResources,
            key: String::new(),
        };
        for (key, value) in model
            .rows
            .range(start..)
            .take_while(|(k, _)| k.term == at.term && k.table == Table::TopoFabricServiceResources)
        {
            if let Some(id) = value.get("id").and_then(|v| v.as_str()) {
                rows.insert(
                    (
                        EntityKind::ServiceResource.rank(),
                        fabric_model::normalized::absolutize_str(id, &at.address),
                    ),
                    (Table::TopoFabricServiceResources.name(), key.key.clone()),
                );
            }
        }
        let owned = Arc::new(Owned {
            view: Arc::new(view),
            ranked,
            listing: Default::default(),
            internal_resource_listing: Default::default(),
            child_listings: std::array::from_fn(|_| OnceLock::new()),
            groups,
            rows,
        });
        let mut cache = self
            .owned
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if cache.len() >= OWNED_CACHE {
            cache.clear();
        }
        cache.insert(at.address.clone(), owned.clone());
        Ok(owned)
    }

    /// The entities a placement of context `context` of the base term `term` owns itself.
    fn own_counts(
        &self,
        term: fabric_model::normalized::TermKey,
        context: u32,
    ) -> Result<Counts, TermError> {
        let Some(example) = self.records.representative(term, context) else {
            return Ok(Counts::default());
        };
        let view = self.view_at(&example)?;
        Ok(Counts {
            racks: view.racks.len() as u128,
            rack_equipment: view.rack_equipment.len() as u128,
            panels: view.panels.len() as u128,
            devices: view.devices.len() as u128,
            internal_components: view.internal_topology.as_ref().map_or(0, |t| {
                t.instances
                    .iter()
                    .map(|i| i.topology.components.len())
                    .sum::<usize>()
            }) as u128,
        })
    }

    /// The entities of one placement of a context of a base term and of everything below it, by
    /// multiplication over the contexts of its cells: each (term, context) is read once.
    fn total(
        &self,
        term: fabric_model::normalized::TermKey,
        context: u32,
    ) -> Result<Counts, TermError> {
        let cached = self
            .totals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(term, context))
            .copied();
        if let Some(counts) = cached {
            return Ok(counts);
        }
        let mut counts = self.own_counts(term, context)?;
        for (child, child_context) in self.records.child_contexts(term, context) {
            counts.add(&self.total(child, child_context)?);
        }
        self.totals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert((term, context), counts);
        Ok(counts)
    }

    /// The entities strictly below the placement at `address`, variant-exact: the sum over its
    /// cells of what one placement of the cell's term in its context holds.
    pub fn count_below(&self, address: &str) -> Result<Counts, TermError> {
        let at = self.records.placement(address).map_err(store)?;
        let base = self.records.base_of(at.term);
        let mut counts = Counts::default();
        for (child, context) in self.records.child_contexts(base, at.context) {
            counts.add(&self.total(child, context)?);
        }
        Ok(counts)
    }

    /// The internal components of one placement of a context of a base term and of everything
    /// below it, by component kind (`ComponentKind` as its serialized name), by multiplication
    /// over the contexts of its cells.
    fn component_kinds_of(
        &self,
        term: fabric_model::normalized::TermKey,
        context: u32,
    ) -> Result<std::collections::BTreeMap<String, u128>, TermError> {
        let cached = self
            .kinds_below
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(term, context))
            .cloned();
        if let Some(kinds) = cached {
            return Ok(kinds);
        }
        let mut kinds: std::collections::BTreeMap<String, u128> = Default::default();
        if let Some(example) = self.records.representative(term, context) {
            let view = self.view_at(&example)?;
            for instance in view.internal_topology.iter().flat_map(|t| &t.instances) {
                for component in &instance.topology.components {
                    let name = serde_json::to_value(&component.kind)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_default();
                    *kinds.entry(name).or_default() += 1;
                }
            }
        }
        for (child, child_context) in self.records.child_contexts(term, context) {
            for (kind, n) in self.component_kinds_of(child, child_context)? {
                *kinds.entry(kind).or_default() += n;
            }
        }
        self.kinds_below
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert((term, context), kinds.clone());
        Ok(kinds)
    }

    /// The internal components strictly below the placement at `address`, by component kind.
    pub fn component_kinds_below(
        &self,
        address: &str,
    ) -> Result<std::collections::BTreeMap<String, u128>, TermError> {
        let at = self.records.placement(address).map_err(store)?;
        let base = self.records.base_of(at.term);
        let mut kinds: std::collections::BTreeMap<String, u128> = Default::default();
        for (child, context) in self.records.child_contexts(base, at.context) {
            for (kind, n) in self.component_kinds_of(child, context)? {
                *kinds.entry(kind).or_default() += n;
            }
        }
        Ok(kinds)
    }

    /// The internal components an owner (a device or any physical node) holds: the instance rows
    /// of the placement that owns the path and of the one above it (an owner is the term or a
    /// direct cell of it), by key `{owner}/{id}`.
    pub fn components_of(&self, owner: &str) -> Result<Vec<String>, TermError> {
        use fabric_model::internal_graph::component_path;
        let (chain, _) = self.records.chain_of(owner);
        let mut addresses = vec![String::new()];
        let mut address = String::new();
        for link in &chain {
            if !address.is_empty() {
                address.push('/');
            }
            address.push_str(&link.local);
            addresses.push(address.clone());
        }
        let mut keys = Vec::new();
        // The deepest two placements hold the instances an owner can have.
        for address in addresses.iter().rev().take(2) {
            let view = self.view_at(address)?;
            for instance in view.internal_topology.iter().flat_map(|t| &t.instances) {
                if instance.owner_path == owner {
                    keys.extend(
                        instance
                            .topology
                            .components
                            .iter()
                            .map(|c| component_path(&instance.owner_path, &c.id)),
                    );
                }
            }
        }
        keys.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
        keys.dedup();
        Ok(keys)
    }

    /// The cable rows owned by this term context and all its descendants.
    fn cable_rows_in(&self, term: fabric_model::normalized::TermKey, context: u32) -> u128 {
        let key = (term, context);
        let cached = self
            .cable_row_totals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&key)
            .copied();
        if let Some(count) = cached {
            return count;
        }
        let own = self
            .records
            .own_cable_count(self.records.term_of_public(term, context));
        let below: u128 = self
            .records
            .child_contexts(term, context)
            .into_iter()
            .map(|(child, context)| self.cable_rows_in(child, context))
            .sum();
        let count = own + below;
        self.cable_row_totals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, count);
        count
    }

    /// The cables strictly below the placement at `address`, by composition over its cells.
    pub fn cables_below(&self, address: &str) -> Result<u128, TermError> {
        let at = self.records.placement(address).map_err(store)?;
        let base = self.records.base_of(at.term);
        Ok(self
            .records
            .child_contexts(base, at.context)
            .into_iter()
            .map(|(child, context)| self.cable_rows_in(child, context))
            .sum())
    }

    /// Count eligible entities once per term context. A fabric-scoped resource is counted by
    /// its separate global listing stream, so only internal resources contribute here.
    pub fn listing_total(&self, kind: EntityKind) -> Result<u128, TermError> {
        let totals = self.listing_totals.get_or_init(|| {
            let mut totals = [0u128; EntityKind::ALL.len()];
            for group in self.term_groups() {
                let at = self.records.placement(&group.example).map_err(store)?;
                let owned = self.owned_by(&at)?;
                let mut own = [0u128; EntityKind::ALL.len()];
                for (rank, key) in &owned.ranked {
                    if *rank == EntityKind::ServiceResource.rank()
                        && owned
                            .rows
                            .get(&(*rank, key.clone()))
                            .is_some_and(|(table, _)| {
                                *table == Table::TopoFabricServiceResources.name()
                            })
                    {
                        continue;
                    }
                    own[*rank as usize] += 1;
                }
                for (total, local) in totals.iter_mut().zip(own) {
                    *total = local
                        .checked_mul(group.count)
                        .and_then(|count| total.checked_add(count))
                        .ok_or_else(|| TermError::Store("listing count overflow".to_owned()))?;
                }
            }
            Ok(totals)
        });
        totals
            .as_ref()
            .map(|counts| counts[kind.rank() as usize])
            .map_err(Clone::clone)
    }

    /// Exact ownership groups for device ports and internal topology members are stored
    /// on the owner's cell chain. Count just those local groups and ignore descendant owners.
    pub(crate) fn owned_member_total(
        &self,
        owner: &str,
        kinds: &[EntityKind],
    ) -> Result<u128, TermError> {
        let (chain, _) = self.records.chain_of(owner);
        let mut address = String::new();
        let mut total = 0u128;
        for local in std::iter::once("").chain(chain.iter().map(|link| link.local.as_str())) {
            if !address.is_empty() {
                address.push('/');
            }
            address.push_str(local);
            let placement = self.records.placement(&address).map_err(store)?;
            let owned = self.owned_by(&placement)?;
            for kind in kinds {
                let items =
                    owned.ordered_listing(&address, *kind, *kind == EntityKind::ServiceResource);
                let start = items
                    .partition_point(|item| compare_paths(&item.group, owner) == Ordering::Less);
                let count = items[start..].partition_point(|item| item.group == owner);
                total = total
                    .checked_add(count as u128)
                    .ok_or_else(|| TermError::Store("listing count overflow".to_owned()))?;
            }
        }
        Ok(total)
    }

    fn no_connects_at(&self, at: &Placement, owner: Option<&str>) -> Result<u128, TermError> {
        let start = RowKey {
            term: at.term,
            table: Table::TopoInstances,
            key: String::new(),
        };
        if self
            .records
            .model()
            .rows
            .range(start..)
            .next()
            .is_none_or(|(row, _)| row.term != at.term || row.table != Table::TopoInstances)
        {
            return Ok(0);
        }
        let owned = self.owned_by(at)?;
        let count = owned
            .view
            .internal_topology
            .iter()
            .flat_map(|topology| &topology.instances)
            .filter(|instance| owner.is_none_or(|owner| instance.owner_path == owner))
            .flat_map(|instance| &instance.topology.components)
            .filter(|part| !part.no_connect.is_empty())
            .map(|part| {
                part.ports
                    .iter()
                    .filter(|port| part.no_connect.contains(port))
                    .count() as u128
            })
            .sum();
        Ok(count)
    }

    /// Count declared no-connect ports across equivalent placements, or at the one named owner.
    pub(crate) fn no_connect_total(&self, owner: Option<&str>) -> Result<u128, TermError> {
        let placement = |path: &str| self.records.placement(path).map_err(store);
        if let Some(owner) = owner {
            let (chain, _) = self.records.chain_of(owner);
            let mut address = String::new();
            let mut count = self.no_connects_at(&placement("")?, Some(owner))?;
            for child in chain {
                if !address.is_empty() {
                    address.push('/');
                }
                address.push_str(&child.local);
                count += self.no_connects_at(&placement(&address)?, Some(owner))?;
            }
            return Ok(count);
        }
        self.no_connect_total
            .get_or_init(|| {
                self.term_groups().iter().try_fold(0u128, |total, group| {
                    let count = self.no_connects_at(&placement(&group.example)?, None)?;
                    count
                        .checked_mul(group.count)
                        .and_then(|count| count.checked_add(total))
                        .ok_or_else(|| TermError::Store("no-connect count overflow".to_owned()))
                })
            })
            .clone()
    }

    /// Every (base term, context) with its placement count and its first placement.
    pub fn term_groups(&self) -> Vec<TermGroup> {
        let model = self.records.model();
        let mut groups = Vec::new();
        for (term, row) in &model.terms {
            if row.variant_of.is_some() {
                continue;
            }
            for context in 0..self.records.contexts_of(*term) {
                let count = self.records.placements_of(*term, context);
                if let (true, Some(example)) =
                    (count > 0, self.records.representative(*term, context))
                {
                    groups.push(TermGroup {
                        term: *term,
                        context,
                        count,
                        example,
                    });
                }
            }
        }
        groups
    }

    /// The records the placement at `address` owns: its own rows only, cached.
    pub fn view_at(&self, address: &str) -> Result<Arc<MaterializedView>, TermError> {
        let at = self.records.placement(address).map_err(store)?;
        Ok(self.owned_by(&at)?.view.clone())
    }

    /// Resolve the same identity fields used to order a port or component,
    /// without searching every device and port in the placement again.
    pub(crate) fn listing_group(
        &self,
        located: &Located,
    ) -> Result<Option<ListingGroup>, TermError> {
        let at = self.records.placement(&located.owner).map_err(store)?;
        Ok(self
            .owned_by(&at)?
            .groups
            .get(&(located.kind.rank(), located.key.clone()))
            .cloned())
    }

    /// The cables that end on the port `port` (empty for an unconnected port), in natural order.
    pub fn cables_at_port(&self, port: &str) -> Result<Vec<String>, TermError> {
        Ok(self
            .records
            .cables_and_assemblies_touching(port)
            .map_err(store)?
            .remove(port)
            .unwrap_or_default())
    }

    /// The faces of the panel `panel` that a cable ends on, with those cables.
    pub fn cables_at_panel_faces(
        &self,
        panel: &str,
    ) -> Result<std::collections::BTreeMap<String, Vec<String>>, TermError> {
        self.records.panel_face_cables(panel).map_err(store)
    }

    /// The cables of every port on the device or panel, or on one named port, by binding.
    pub fn cables_at_ports_under(
        &self,
        prefix: &str,
    ) -> Result<std::collections::BTreeMap<String, Vec<String>>, TermError> {
        self.records
            .cables_and_assemblies_touching(prefix)
            .map_err(store)
    }

    /// The slice `FabricDef` of the placement at `address`: the scope rows of every term on the
    /// way from the root (hierarchy nodes, frames) and the part rows the placement's term holds
    /// (stand-ins, omissions, hardware facts). Not cached: it costs one expansion of the slice.
    pub fn fabric_at(&self, address: &str) -> Result<fabric_model::FabricDef, TermError> {
        let at = self.records.placement(address).map_err(store)?;
        self.records.fabric(&at).map_err(store)
    }

    /// The entities the placement owns of `kinds`, sorted by (kind rank, natural key order).
    fn entities_of(
        &self,
        at: &Placement,
        kinds: &[EntityKind],
    ) -> Result<Vec<(u8, String)>, TermError> {
        Ok(self
            .owned_by(at)?
            .ranked
            .iter()
            .filter(|(rank, _)| kinds.iter().any(|kind| kind.rank() == *rank))
            .cloned()
            .collect())
    }

    /// The globally named fabric resources, sorted before the owner-scoped stream.
    pub(crate) fn fabric_resource_entities(&self) -> &[Located] {
        self.fabric_resources
            .get_or_init(|| self.read_fabric_resources())
    }

    fn read_fabric_resources(&self) -> Vec<Located> {
        #[cfg(test)]
        FABRIC_RESOURCE_LISTING_BUILDS.set(FABRIC_RESOURCE_LISTING_BUILDS.get() + 1);
        use fabric_model::normalized::{absolutize_str, RowKey, Table};
        let table = Table::TopoFabricServiceResources;
        let model = self.records.model();
        let mut entities = Vec::new();
        for (&base, model_term) in &model.terms {
            if model_term.variant_of.is_some() {
                continue;
            }
            for context in 0..self.records.contexts_of(base) {
                let term = self.records.term_of_public(base, context);
                let start = RowKey {
                    term,
                    table,
                    key: String::new(),
                };
                let mut rows = model
                    .rows
                    .range(start..)
                    .take_while(|(key, _)| key.term == term && key.table == table)
                    .peekable();
                if rows.peek().is_none() {
                    continue;
                }
                let Some(owner) = self.records.representative(base, context) else {
                    continue;
                };
                for (key, row) in rows {
                    if let Some(id) = row["id"].as_str() {
                        entities.push(Located {
                            kind: EntityKind::ServiceResource,
                            key: absolutize_str(id, &owner),
                            owner: owner.clone(),
                            table: table.name(),
                            row_key: key.key.clone(),
                        });
                    }
                }
            }
        }
        entities
            .sort_by(|left, right| fabric_model::path_order::compare_paths(&left.key, &right.key));
        entities
    }

    /// The addresses of up to `limit` placements after `after` (the first ones for `None`), depth
    /// first in natural path order, a placement before its cells. Resuming costs the depth.
    pub fn placements_after(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<String>, TermError> {
        struct Frame {
            address: String,
            children: Vec<String>,
            next: usize,
        }
        let frame_of = |address: String| -> Result<Frame, TermError> {
            let at = self.records.placement(&address).map_err(store)?;
            Ok(Frame {
                children: self.ordered_children(&at),
                address,
                next: 0,
            })
        };
        let mut out = Vec::new();
        let mut stack = vec![frame_of(String::new())?];
        match after {
            None => out.push(String::new()),
            Some(address) => {
                let target = self
                    .records
                    .placement(address)
                    .map_err(|e| TermError::Cursor(format!("{e:#}")))?;
                let mut path = String::new();
                for link in &target.chain {
                    let frame = stack.last_mut().expect("a frame");
                    let index = frame
                        .children
                        .iter()
                        .position(|name| *name == link.local)
                        .ok_or_else(|| {
                            TermError::Cursor(format!("{} is not a cell", link.local))
                        })?;
                    frame.next = index + 1;
                    if !path.is_empty() {
                        path.push('/');
                    }
                    path.push_str(&link.local);
                    stack.push(frame_of(path.clone())?);
                }
            }
        }
        while out.len() < limit {
            let Some(frame) = stack.last_mut() else {
                break;
            };
            if frame.next < frame.children.len() {
                let name = frame.children[frame.next].clone();
                frame.next += 1;
                let address = if frame.address.is_empty() {
                    name
                } else {
                    format!("{}/{}", frame.address, name)
                };
                out.push(address.clone());
                stack.push(frame_of(address)?);
            } else {
                stack.pop();
            }
        }
        out.truncate(limit);
        Ok(out)
    }

    /// The cells of `at` in natural path order of their spellings.
    fn ordered_children(&self, at: &Placement) -> Vec<String> {
        let mut names: Vec<String> = self
            .records
            .children(at)
            .into_iter()
            .filter(|c| c.below > 0 || self.owns_rows(&c.term))
            .map(|c| c.name)
            .collect();
        names.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
        names
    }

    /// Skip a child whose term and context cannot hold the requested kind. An
    /// ancestor's own rows still participate in the merge at the parent.
    fn listing_children(
        &self,
        at: &Placement,
        owned: &Owned,
        kinds: &[EntityKind],
    ) -> Result<Arc<[String]>, TermError> {
        let cables_only = kinds == [EntityKind::Cable];
        let countable = kinds
            .iter()
            .all(|kind| COUNTED_LISTING_KINDS.contains(kind));
        let mask = if cables_only {
            CABLE_LISTING_CHILDREN
        } else if countable {
            COUNTED_LISTING_KINDS
                .iter()
                .enumerate()
                .filter(|(_, kind)| kinds.contains(kind))
                .fold(0usize, |mask, (index, _)| mask | (1 << index))
        } else {
            ALL_LISTING_CHILDREN
        };
        owned.child_listings[mask]
            .get_or_init(|| {
                let mut names = Vec::new();
                for child in self.records.children(at) {
                    #[cfg(test)]
                    LISTING_CHILDREN_READ.set(LISTING_CHILDREN_READ.get() + 1);
                    if !(child.below > 0 || self.owns_rows(&child.term)) {
                        continue;
                    }
                    let base = self.records.base_of(child.term);
                    if cables_only && self.cable_rows_in(base, child.context) == 0 {
                        continue;
                    }
                    if countable {
                        let counts = self.total(base, child.context)?;
                        let any = kinds.iter().any(|kind| match kind {
                            EntityKind::Rack => counts.racks > 0,
                            EntityKind::RackEquipment => counts.rack_equipment > 0,
                            EntityKind::Panel => counts.panels > 0,
                            EntityKind::Device => counts.devices > 0,
                            _ => counts.internal_components > 0,
                        });
                        if !any {
                            continue;
                        }
                    }
                    names.push(child.name);
                }
                names.sort_by(|a, b| compare_paths(a, b));
                Ok(names.into())
            })
            .clone()
    }

    /// A subtree is walked unless it holds nothing: no instance below and no row of its own.
    fn owns_rows(&self, term: &fabric_model::normalized::TermKey) -> bool {
        let model = self.records.model();
        let start = fabric_model::normalized::RowKey {
            term: *term,
            table: fabric_model::normalized::Table::ALL[0],
            key: String::new(),
        };
        model
            .rows
            .range(start..)
            .next()
            .is_some_and(|(key, _)| key.term == *term)
    }

    /// A page of the entities of `kinds`, `limit` items from `cursor`. The walk is depth first in
    /// natural path order. Port groups use the owning part's path and order entries by bank and
    /// terminal path. Rows held above the cell that contains their group join that cell's stream.
    /// A request for several kinds is merged by group path, with kind rank breaking group ties.
    /// Ask once per kind to list kinds in order. Resuming rebuilds the frames through the last
    /// item's group path.
    pub fn page(
        &self,
        kinds: &[EntityKind],
        cursor: Option<&AddressCursor>,
        limit: usize,
    ) -> Result<EntityPage, TermError> {
        self.page_scoped(kinds, None, cursor, limit)
    }

    /// [`page`](Self::page) over the entities whose key is `scope` or below it (the hierarchy
    /// scope of a query): only the cells on the way to the scope and the ones below it are
    /// walked, and the entities that a placement above holds for paths in the scope are merged in.
    pub fn page_scoped(
        &self,
        kinds: &[EntityKind],
        scope: Option<&str>,
        cursor: Option<&AddressCursor>,
        limit: usize,
    ) -> Result<EntityPage, TermError> {
        self.page_scoped_with(kinds, scope, cursor, limit, false)
    }

    pub(crate) fn page_internal_resources(
        &self,
        scope: Option<&str>,
        cursor: Option<&AddressCursor>,
        limit: usize,
    ) -> Result<EntityPage, TermError> {
        self.page_scoped_with(&[EntityKind::ServiceResource], scope, cursor, limit, true)
    }

    fn page_scoped_with(
        &self,
        kinds: &[EntityKind],
        scope: Option<&str>,
        cursor: Option<&AddressCursor>,
        limit: usize,
        omit_fabric_resources: bool,
    ) -> Result<EntityPage, TermError> {
        let mut kinds: Vec<EntityKind> = kinds.to_vec();
        kinds.sort();
        kinds.dedup();
        // Port rows live with their owner. Use the owner's subtree counts
        // and cached child list to skip branches that cannot supply a row.
        // Keep the actual kinds for merging and resuming the listing.
        let owners: Vec<_> = kinds
            .iter()
            .map(|kind| match kind {
                EntityKind::FabricPort => EntityKind::Device,
                EntityKind::PanelPort => EntityKind::Panel,
                EntityKind::InternalPort => EntityKind::InternalComponent,
                other => *other,
            })
            .collect();
        let join = |parent: &str, name: &str| {
            if parent.is_empty() {
                name.to_owned()
            } else {
                format!("{parent}/{name}")
            }
        };
        struct Frame {
            at: Placement,
            children: Arc<[String]>,
            next_child: usize,
            items: Vec<ListingRun>,
        }
        let make = |at: Placement, injected: Vec<ListingRun>| -> Result<Frame, TermError> {
            #[cfg(test)]
            if kinds == [EntityKind::Cable]
                && self.records.own_cable_count(at.term) == 0
                && self.cables_below(&at.address)? == 0
            {
                EMPTY_CABLE_FRAMES.set(EMPTY_CABLE_FRAMES.get() + 1);
            }
            let owned = self.owned_by(&at)?;
            let own = kinds.iter().map(|kind| {
                let items = owned.ordered_listing(&at.address, *kind, omit_fabric_resources);
                let end = items.len();
                ListingRun {
                    items,
                    next: 0,
                    end,
                }
            });
            let items = own
                .chain(injected)
                .map(|run| match scope {
                    Some(scope) => run.under(scope),
                    None => run,
                })
                .filter(|run| run.next < run.end)
                .collect();
            let children = self.listing_children(&at, &owned, &owners)?;
            let children = match scope {
                Some(scope) => scoped_listing_children(children, &at.address, scope),
                None => children,
            };
            Ok(Frame {
                children,
                at,
                next_child: 0,
                items,
            })
        };
        let root = self.records.placement("").map_err(store)?;
        let mut stack = vec![make(root, Vec::new())?];
        if let Some(cursor) = cursor {
            if usize::from(cursor.kind_rank) >= EntityKind::ALL.len() {
                return Err(TermError::Cursor("invalid cursor kind".into()));
            }
            let owner = self
                .records
                .placement(&cursor.address)
                .map_err(|e| TermError::Cursor(format!("{e:#}")))?;
            let owned = self.owned_by(&owner)?;
            let after = ListingItem::new(
                cursor.kind_rank,
                cursor.key.clone(),
                owner.address.into(),
                &owned,
            );
            let (chain, _) = self.records.chain_of(&after.group);
            for link in &chain {
                let frame = stack.last_mut().expect("a frame");
                // A cell the listing does not walk into (it holds none of the kinds) ends the chain:
                // the entities below it that this frame holds are in its items.
                let Ok(index) = frame
                    .children
                    .binary_search_by(|name| compare_paths(name, &link.local))
                else {
                    break;
                };
                let cell = join(&frame.at.address, &link.local);
                let injected = take_listing_group(&mut frame.items, &cell);
                for run in &mut frame.items {
                    run.skip_past(&after);
                }
                frame.next_child = index + 1;
                let at = self.records.placement(&cell).map_err(store)?;
                stack.push(make(at, injected)?);
            }
            let frame = stack.last_mut().expect("a frame");
            for run in &mut frame.items {
                run.skip_past(&after);
            }
            frame.next_child = frame.children.partition_point(|name| {
                compare_paths(&join(&frame.at.address, name), &after.group) != Ordering::Greater
            });
        }
        let mut found: Vec<ListingItem> = Vec::new();
        enum Act {
            Emit(ListingItem),
            Enter(String, Vec<ListingRun>),
            Pop,
        }
        while found.len() <= limit {
            let Some(frame) = stack.last_mut() else {
                break;
            };
            let cell = frame
                .children
                .get(frame.next_child)
                .map(|name| join(&frame.at.address, name));
            let item = frame
                .items
                .iter()
                .enumerate()
                .filter_map(|(index, run)| run.remaining().first().map(|row| (index, row)))
                .min_by(|(i, a), (j, b)| a.order(b).then(i.cmp(j)));
            let act = match (item, cell) {
                (Some((_, item)), Some(cell))
                    if compare_paths(&item.group, &cell) != Ordering::Less =>
                {
                    // The cell's subtree comes first; the items below it join its stream.
                    let injected = take_listing_group(&mut frame.items, &cell);
                    frame.next_child += 1;
                    Act::Enter(cell, injected)
                }
                (Some((index, item)), _) => {
                    let item = item.clone();
                    frame.items[index].next += 1;
                    Act::Emit(item)
                }
                (None, Some(cell)) => {
                    frame.next_child += 1;
                    Act::Enter(cell, Vec::new())
                }
                (None, None) => Act::Pop,
            };
            match act {
                Act::Emit(item) => found.push(item),
                Act::Enter(cell, injected) => {
                    let at = self.records.placement(&cell).map_err(store)?;
                    stack.push(make(at, injected)?);
                }
                Act::Pop => {
                    stack.pop();
                }
            }
        }
        let mut next = None;
        if found.len() > limit {
            found.truncate(limit);
            if let Some(last) = found.last() {
                next = Some(AddressCursor {
                    address: last.address.to_string(),
                    kind_rank: last.rank,
                    key: last.key.clone(),
                });
            }
        }
        let mut items = Vec::with_capacity(found.len());
        for ListingItem {
            rank,
            key,
            address: owner,
            ..
        } in found
        {
            let at = self.records.placement(&owner).map_err(store)?;
            let (table, row_key) = self
                .owned_by(&at)?
                .rows
                .get(&(rank, key.clone()))
                .cloned()
                .unwrap_or(("", String::new()));
            items.push(Located {
                kind: EntityKind::ALL[rank as usize],
                key,
                owner: owner.to_string(),
                table,
                row_key,
            });
        }
        Ok(EntityPage { items, next })
    }

    /// The placement that owns the entity `key` of `kind`: resolved down the cells of its path,
    /// deepest placement first (an entity's row sits in the placement of its own term or in the
    /// first term above it that holds it).
    pub fn locate(&self, kind: EntityKind, key: &str) -> Result<Option<Located>, TermError> {
        let (chain, _rest) = self.records.chain_of(key);
        let mut address_of = vec![String::new()];
        let mut address = String::new();
        for link in &chain {
            if !address.is_empty() {
                address.push('/');
            }
            address.push_str(&link.local);
            address_of.push(address.clone());
        }
        for address in address_of.iter().rev() {
            let at = self.records.placement(address).map_err(store)?;
            let own = self.entities_of(&at, &[kind])?;
            if own.iter().any(|(_, own_key)| own_key == key) {
                let (table, row_key) = self
                    .owned_by(&at)?
                    .rows
                    .get(&(kind.rank(), key.to_owned()))
                    .cloned()
                    .unwrap_or(("", String::new()));
                return Ok(Some(Located {
                    kind,
                    key: key.to_owned(),
                    owner: address.clone(),
                    table,
                    row_key,
                }));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod listing_work_tests {
    use super::*;

    #[test]
    fn final_port_page_does_not_walk_the_cable_only_hypercube() {
        use std::fs;

        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let original = repo.join("examples/designs/cm2-hypercube");
        let source = tempfile::tempdir().unwrap();
        for file in ["design.v", "devices.v", "specifications.json"] {
            fs::copy(original.join(file), source.path().join(file)).unwrap();
        }
        fs::copy(
            repo.join("libraries/topologies/hypercube.v"),
            source.path().join("hypercube.v"),
        )
        .unwrap();
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = serde_json::json!([]);
        manifest["sources"]
            .as_array_mut()
            .unwrap()
            .push("hypercube.v".into());
        manifest["parameters"] = serde_json::json!({"DIMENSIONS": 4});
        let entry = source.path().join("design.json");
        fs::write(&entry, manifest.to_string()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(
            &entry,
            dir.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        drop(source);
        let model = dir.path().join(model_store::MODEL_FILE);
        let seal = fs::read(dir.path().join(model_store::SEAL_FILE)).unwrap();
        let machine = TermMachine::open(&model, &fs::read(&model).unwrap(), &seal).unwrap();
        let root = machine.records.placement("").unwrap();
        let siblings = machine.records.children(&root).len();
        let topology = machine.records.placement("topology").unwrap();
        assert_eq!(machine.records.own_cable_count(topology.term), 32);

        // All ports are on the root's devices. The trailing topology
        // holds only cables, so none of its children need a listing.
        // Bracket indices sort numerically, ordinary pin names by spelling.
        let mut pins: Vec<_> = (0..14).map(|pin| format!("p{pin}")).collect();
        pins.sort();
        let expected: Vec<_> = (0..16)
            .flat_map(|node| {
                std::iter::once(format!("nodes[{node}]/endpoint/nic0")).chain(
                    pins.iter()
                        .map(move |pin| format!("nodes[{node}]/router/{pin}")),
                )
            })
            .collect();
        LISTING_CHILDREN_READ.set(0);
        for size in [120, 17, 1] {
            let mut cursor = None;
            for chunk in expected.chunks(size) {
                let page = machine
                    .page(&[EntityKind::FabricPort], cursor.as_ref(), size)
                    .unwrap();
                assert_eq!(
                    page.items.into_iter().map(|p| p.key).collect::<Vec<_>>(),
                    chunk
                );
                cursor = page.next;
                assert_eq!(cursor.is_some(), chunk.last() != expected.last());
            }
        }
        assert_eq!(LISTING_CHILDREN_READ.get(), siblings);
        for kind in [EntityKind::PanelPort, EntityKind::InternalPort] {
            LISTING_CHILDREN_READ.set(0);
            let empty = machine.page(&[kind], None, 120).unwrap();
            assert!(empty.items.is_empty() && empty.next.is_none());
            assert_eq!(LISTING_CHILDREN_READ.get(), siblings, "{kind:?}");
        }
    }

    #[test]
    fn cable_pages_skip_subtrees_that_cannot_own_cable_rows() {
        let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/site-to-die/design.v");
        // Analytical closed-form cable paths of site-to-die/design.v:
        // 1 utility + 2 ups_to_pdu + 4 usb_cable + 1 rack_to_rack
        // + 2 racks * (1 tor_cord + 2 nodes * (1 node_cord + 1 nic_to_tor)) = 18 cables.
        let mut expected = vec![
            "SITE/utility".to_owned(),
            "SITE/hall/feeds[0]/ups_to_pdu".to_owned(),
            "SITE/hall/feeds[1]/ups_to_pdu".to_owned(),
            "SITE/hall/recovery[0]/usb_cable".to_owned(),
            "SITE/hall/recovery[1]/usb_cable".to_owned(),
            "SITE/hall/recovery[2]/usb_cable".to_owned(),
            "SITE/hall/recovery[3]/usb_cable".to_owned(),
            "SITE/hall/row/rack_to_rack".to_owned(),
        ];
        for r in 0..2 {
            let rack = format!("SITE/hall/row/racks[{r}]/rack");
            expected.push(format!("{rack}/tor_cord"));
            for n in 0..2 {
                expected.push(format!("{rack}/nodes[{n}]/node_cord"));
                expected.push(format!("{rack}/nodes[{n}]/nic_to_tor"));
            }
        }
        expected.sort_by(|a, b| compare_paths(a, b));
        assert_eq!(expected.len(), 18);
        let root = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(
            &entry,
            root.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let model = root.path().join(model_store::MODEL_FILE);
        let seal = std::fs::read(root.path().join(model_store::SEAL_FILE)).unwrap();
        let bytes = std::fs::read(&model).unwrap();
        let machine = TermMachine::open(&model, &bytes, &seal).unwrap();

        let read = |limit, scope: Option<&str>| {
            let mut cursor = None;
            let mut keys = Vec::new();
            loop {
                let page = machine
                    .page_scoped(&[EntityKind::Cable], scope, cursor.as_ref(), limit)
                    .unwrap();
                keys.extend(page.items.into_iter().map(|row| row.key));
                let Some(next) = page.next else {
                    break;
                };
                cursor = Some(next);
            }
            keys
        };
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        EMPTY_CABLE_FRAMES.set(0);
        for limit in [1, 3, 1000] {
            assert_eq!(read(limit, None), expected);
            let scope = "SITE/hall/row/rack_to_rack";
            assert!(expected.iter().any(|path| path == scope));
            assert_eq!(read(limit, Some(scope)), [scope]);
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
        let empty_frames = EMPTY_CABLE_FRAMES.get();
        eprintln!("cable pages entered {empty_frames} subtrees without any cable rows");
        assert_eq!(empty_frames, 0);
    }

    #[test]
    fn successive_single_port_pages_reuse_ordered_siblings_and_rows() {
        let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/striped-row-800g/design.v");
        let root = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(
            &entry,
            root.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let model = root.path().join(model_store::MODEL_FILE);
        let seal = std::fs::read(root.path().join(model_store::SEAL_FILE)).unwrap();
        let bytes = std::fs::read(&model).unwrap();
        let machine = TermMachine::open(&model, &bytes, &seal).unwrap();
        let kinds = [EntityKind::FabricPort];
        let scope = "site/halls[0]/hall/planes[1]/rack/spines[0]/spine";
        let expected = machine
            .page_scoped(&kinds, Some(scope), None, 1_000)
            .unwrap();
        assert!(expected.items.len() >= 8, "{}", expected.items.len());

        let first = machine.page_scoped(&kinds, Some(scope), None, 1).unwrap();
        assert_eq!(first.items[0].key, expected.items[0].key);
        let mut cursor = first.next;
        LISTING_ITEMS_PREPARED.set(0);
        LISTING_CHILDREN_READ.set(0);
        for want in expected.items.iter().skip(1).take(7) {
            assert!(cursor.is_some());
            let page = machine
                .page_scoped(&kinds, Some(scope), cursor.as_ref(), 1)
                .unwrap();
            assert_eq!(page.items.len(), 1);
            assert_eq!(page.items[0].key, want.key);
            cursor = page.next;
        }
        let rechecked = LISTING_ITEMS_PREPARED.get();
        eprintln!("{rechecked} port rows prepared after the first page");
        assert!(
            rechecked <= 7,
            "{rechecked} port rows prepared after the first page"
        );
        let child_rows = LISTING_CHILDREN_READ.get();
        eprintln!("{child_rows} sibling rows read after the first page");
        assert_eq!(
            child_rows, 0,
            "{child_rows} sibling rows read after the first page"
        );
    }

    #[test]
    fn unknown_cursor_address_returns_cursor_error() {
        let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/striped-row-800g/design.v");
        let root = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(
            &entry,
            root.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let model = root.path().join(model_store::MODEL_FILE);
        let seal = std::fs::read(root.path().join(model_store::SEAL_FILE)).unwrap();
        let bytes = std::fs::read(&model).unwrap();
        let machine = TermMachine::open(&model, &bytes, &seal).unwrap();
        let cursor = AddressCursor {
            address: "does/not/exist".to_owned(),
            kind_rank: EntityKind::Device.rank(),
            key: "does/not/exist".to_owned(),
        };
        let err = machine
            .page(&[EntityKind::Device], Some(&cursor), 10)
            .unwrap_err();
        assert!(
            matches!(err, TermError::Cursor(_)),
            "expected TermError::Cursor, got {err:?}"
        );
    }
}
