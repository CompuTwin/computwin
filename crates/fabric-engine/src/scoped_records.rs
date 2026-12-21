//! The records of ONE placement of a term, from the term's own rows (RT-ARCH-1040, slice B9): the
//! shared builder the target session, the viewer's entity endpoints, `artifacts` and the
//! manufacturing import read instead of a flat `FabricDef` of the design.
//!
//! A [`Placement`] is an address resolved down the cell chain (O(depth)). Its records are made from
//! a *slice*: a model whose placements are the chain from the root to the address and whose rows
//! are the scope rows (hierarchy, frames) of every term on the chain and the part rows of the
//! last term. The slice goes through the same expansion and the same materialization as a whole
//! design, so a record is the record the flat path gives for that content, and nothing below the
//! address (or beside the chain) is read: a hall of 10^5 racks never materializes its subtree for
//! one lookup. Children come by address on demand ([`ScopedRecords::children`]).
//!
//! Stage 1 holds the part families (racks, rack equipment, panels without their connector-backed
//! port lists, devices, transceivers, power domains, geometry, hardware facts, internal
//! topology). The route families (connectors, cables, strands, bundles) follow.

use crate::model_store::{StoredModel, INSTANCES};
use anyhow::{bail, Context, Result};
use fabric_model::materialized::{MaterializeDefaults, MaterializedView};
use fabric_model::normalized::{
    Model, Placement as SlicePlacement, RowClass, RowKey, Table, TermKey,
};
use fabric_model::{FabricDef, OmittedPart, StandInFact};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// An address resolved down the cell chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    /// The absolute path of the placement (empty for the root).
    pub address: String,
    /// The cells on the way, outermost first: the term of the placement the cell is in is the
    /// previous entry's term (the root term for the first), the cell's own spelling below it.
    pub chain: Vec<ChainLink>,
    /// The term of the last placement (a variant where one applies).
    pub term: TermKey,
    /// The context of the last placement among the contexts of its base term (0 where the model
    /// has no variants).
    pub context: u32,
}

/// One placement on the way from the root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainLink {
    /// The cell's spelling below its parent placement.
    pub local: String,
    /// The cell's index among the cells of its parent term.
    pub index: u32,
    /// The term placed (a variant where one applies).
    pub term: TermKey,
    /// The context of the placement among the contexts of its base term.
    pub context: u32,
}

/// The source of a placement and the exact cell row that carries it.
pub struct PlacementOrigin {
    pub owner: String,
    pub cell: u32,
    pub document: fabric_model::source_origins::SourceDocument,
    pub span: Option<fabric_model::source_origins::SourceSpan>,
}

/// A child cell of a placement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildCell {
    pub name: String,
    pub term: TermKey,
    /// The context of the child among the contexts of its base term.
    pub context: u32,
    /// Flat instances strictly below one placement of the child, from the rollup.
    pub below: u128,
}

/// Exact disclosure records keyed by the component paths named in validation JSON.
#[derive(Default)]
pub struct ComponentDisclosureMaps {
    pub stand_ins: BTreeMap<String, Vec<StandInFact>>,
    pub omissions: BTreeMap<String, Vec<OmittedPart>>,
}

/// The reader of one placement's records over a stored model.
pub struct ScopedRecords {
    stored: std::sync::Arc<StoredModel>,
    /// (base term, cell spelling) to the cell's index and child term.
    cells: HashMap<TermKey, HashMap<String, (u32, TermKey)>>,
    /// The most segments a cell spelling of a base term has.
    max_segments: BTreeMap<TermKey, usize>,
    /// The variant term whose rows the placements of a context of a base term hold, where one
    /// applies: by (base term, context).
    of: HashMap<(u32, u32), TermKey>,
    rollup: BTreeMap<(TermKey, String), u128>,
    packet_wiring: std::sync::OnceLock<crate::build::routes::ModelWiringRows>,
    /// The design-level context a cable record needs, built once: the root slice (the facts of the
    /// whole design: connector catalog, cable classes and overrides) and the catalog profiles.
    /// How many cables were routed and how many slices were expanded: the work a call did is the
    /// difference of two readings (the laws that work is not proportional to the design).
    routed: std::sync::atomic::AtomicU64,
    expanded: std::sync::atomic::AtomicU64,
    context: std::sync::OnceLock<
        std::result::Result<
            (
                FabricDef,
                BTreeMap<String, fabric_model::breakout::ConnectorSpec>,
            ),
            String,
        >,
    >,
}

/// Sequential local reads reuse typed hierarchy at the same exact owner.
pub struct LocalPartReader<'a> {
    records: &'a ScopedRecords,
    hierarchy: Option<crate::normalize::ScopedHierarchy>,
}

impl LocalPartReader<'_> {
    pub fn read(&mut self, at: &Placement) -> Result<FabricDef> {
        self.records
            .parts_fabric_with(at, false, self.hierarchy.as_mut())
    }
}

impl ScopedRecords {
    /// Index the cells of the model: O(terms and cells), never placements.
    pub fn new(stored: std::sync::Arc<StoredModel>) -> Result<Self> {
        let model = &stored.model;
        let mut cells = HashMap::new();
        let mut max_segments = BTreeMap::new();
        for (term, list) in &model.cells {
            let mut most = 1;
            for (index, cell) in list.iter().enumerate() {
                most = most.max(cell.name.split('/').count());
                cells
                    .entry(*term)
                    .or_insert_with(HashMap::new)
                    .insert(cell.name.clone(), (index as u32, cell.child));
            }
            max_segments.insert(*term, most);
        }
        let mut of = HashMap::new();
        for (variant, contexts) in &model.variant_contexts {
            let base = model
                .terms
                .get(variant)
                .and_then(|t| t.variant_of)
                .unwrap_or(*variant);
            for context in contexts {
                of.insert((base.0, *context), *variant);
            }
        }
        let rollup = crate::model_store::rollup_of(model)?;
        Ok(Self {
            stored,
            cells,
            max_segments,
            of,
            rollup,
            packet_wiring: Default::default(),
            routed: Default::default(),
            expanded: Default::default(),
            context: std::sync::OnceLock::new(),
        })
    }

    /// The normalized model under the records.
    pub fn model(&self) -> &Model {
        &self.stored.model
    }

    /// Counts below a single placement of each term.
    pub fn rollup(&self) -> &BTreeMap<(TermKey, String), u128> {
        &self.rollup
    }

    /// The stored model under the records.
    pub fn stored(&self) -> &StoredModel {
        &self.stored
    }

    pub fn shared_model(&self) -> std::sync::Arc<StoredModel> {
        self.stored.clone()
    }

    /// Test each enclosing placement for a switch that owns this part.
    pub fn switch_owns_part(&self, part: &str) -> Result<bool> {
        let placement = self.placement(part)?;
        let mut path = String::new();
        let mut term = self.model().root;
        for cell in placement.chain {
            if crate::term_graph::physical_hops::switch_at_owns_part(
                self.model(),
                term,
                &path,
                part,
            ) {
                return Ok(true);
            }
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(&cell.local);
            term = cell.term;
        }
        Ok(crate::term_graph::physical_hops::switch_at_owns_part(
            self.model(),
            term,
            &path,
            part,
        ))
    }

    /// The term whose rows the placements of context `context` of the base term `term` hold.
    pub fn term_of_public(&self, term: TermKey, context: u32) -> TermKey {
        self.term_of(term, context)
    }

    /// The base term of `term` (the term itself unless it is a variant).
    pub fn base_of(&self, term: TermKey) -> TermKey {
        self.base(term)
    }

    fn base(&self, term: TermKey) -> TermKey {
        self.model()
            .terms
            .get(&term)
            .and_then(|t| t.variant_of)
            .unwrap_or(term)
    }

    /// The context of the placement of `child` (a base term) reached through cell `cell` of the
    /// placements of context `context` of `parent` (a base term): the variant whose edge holds
    /// the cell, 0 where the model has none.
    fn child_context(&self, parent: TermKey, context: u32, cell: u32, child: TermKey) -> u32 {
        self.model()
            .contexts
            .terms
            .get(child.0 as usize)
            .and_then(|list| {
                list.iter().find(|v| {
                    v.edges.iter().any(|e| {
                        e.parent_term == parent.0
                            && e.parent_context == context
                            && e.cells.start <= cell
                            && cell < e.cells.end
                    })
                })
            })
            .map_or(0, |v| v.key.ordinal)
    }

    /// The term whose rows the placements of context `context` of `base` hold.
    fn term_of(&self, base: TermKey, context: u32) -> TermKey {
        self.of.get(&(base.0, context)).copied().unwrap_or(base)
    }

    /// Follow `rel` through the cells below the placement of `from` (a term, at `from_context`),
    /// one lookup per cell. It stops at the first segments that are no cell and returns them as
    /// the rest (a terminal id or a row-local key), with the term and context it ended at.
    fn descend(
        &self,
        from: TermKey,
        from_context: u32,
        rel: &str,
    ) -> (Vec<ChainLink>, String, TermKey, u32) {
        let segments: Vec<&str> = if rel.is_empty() {
            Vec::new()
        } else {
            rel.split('/').collect()
        };
        let (mut term, mut context) = (from, from_context);
        let mut chain = Vec::new();
        let mut at = 0;
        'walk: while at < segments.len() {
            let base = self.base(term);
            let most = self.max_segments.get(&base).copied().unwrap_or(0);
            let mut name = String::new();
            for k in 1..=most.min(segments.len() - at) {
                if k > 1 {
                    name.push('/');
                }
                name.push_str(segments[at + k - 1]);
                if let Some(&(index, child)) =
                    self.cells.get(&base).and_then(|m| m.get(name.as_str()))
                {
                    context = self.child_context(base, context, index, child);
                    term = self.term_of(child, context);
                    chain.push(ChainLink {
                        local: name.clone(),
                        index,
                        term,
                        context,
                    });
                    at += k;
                    continue 'walk;
                }
            }
            break;
        }
        (chain, segments[at..].join("/"), term, context)
    }

    /// The cells `path` follows from the root and the rest after them (a terminal id or a
    /// row-local key): the placements an entity named by `path` can sit in.
    pub fn chain_of(&self, path: &str) -> (Vec<ChainLink>, String) {
        let (chain, rest, _, _) = self.descend(self.model().root, 0, path);
        (chain, rest)
    }

    /// Follow `address` through the cells from the root: one lookup per segment. An address that
    /// names no cell chain is an error (a row-local key or terminal is not a placement).
    pub fn placement(&self, address: &str) -> Result<Placement> {
        let (chain, rest, term, context) = self.descend(self.model().root, 0, address);
        if let Some(segment) = rest.split('/').next().filter(|s| !s.is_empty()) {
            bail!("no placement at {address}: {segment} is not a cell");
        }
        Ok(Placement {
            address: address.to_owned(),
            chain,
            term,
            context,
        })
    }

    /// The producer's single declaration of this placement, from the sealed cell and sources.
    pub fn origin_at(&self, path: &str) -> Result<Option<PlacementOrigin>> {
        let (chain, rest) = self.chain_of(path);
        let Some((link, ancestors)) = chain.split_last() else {
            return Ok(None);
        };
        if !rest.is_empty() {
            return Ok(None);
        }
        let holder = ancestors
            .last()
            .map_or(self.model().root, |parent| parent.term);
        let source = &self.model().cells_of(holder)[link.index as usize].source;
        crate::build::origins::stored_cell_origin(source, &self.stored.sources).map(|origin| {
            origin.map(|(document, span)| PlacementOrigin {
                owner: ancestors
                    .iter()
                    .map(|parent| parent.local.as_str())
                    .collect::<Vec<_>>()
                    .join("/"),
                cell: link.index,
                document,
                span,
            })
        })
    }

    /// The cells of the placement, in cell order, each with the instances below one placement of
    /// it. A repeated cell is one cell with its own count below, never its members.
    pub fn children(&self, at: &Placement) -> Vec<ChildCell> {
        self.children_in(at.term, at.context)
    }

    /// The same children are shared by every placement in this term context.
    pub fn children_in(&self, term: TermKey, context: u32) -> Vec<ChildCell> {
        let base = self.base(term);
        self.model()
            .cells
            .get(&base)
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, cell)| {
                let context = self.child_context(base, context, index as u32, cell.child);
                let term = self.term_of(cell.child, context);
                ChildCell {
                    name: cell.name.clone(),
                    term,
                    context,
                    below: self
                        .rollup
                        .get(&(term, INSTANCES.to_owned()))
                        .copied()
                        .unwrap_or(0),
                }
            })
            .collect()
    }

    /// The slice model of a placement: the chain as placements, the scope rows of every term on it
    /// and the part rows of the last.
    pub fn slice(&self, at: &Placement) -> Result<Model> {
        self.slice_of(at, &[], &Self::wanted_row)
    }

    /// The rows a slice holds: the scopes of the chain and its frame clauses, the part rows of
    /// the last placement, and the ancestral racks and placement records the parts sit in.
    fn wanted_row(index: usize, last: usize, table: Table) -> bool {
        matches!(table.class(), RowClass::Scope)
            || table == Table::PlacementFrames
            || ((matches!(table.class(), RowClass::Part)
                || table == Table::TopoFabricServiceResources)
                && index == last)
            || (index < last
                && matches!(
                    table,
                    Table::Racks
                        | Table::RackEquipment
                        | Table::DeviceRackPlacements
                        | Table::RackElevationAbsences
                ))
    }

    /// A slice that holds the rows `wanted` accepts (placement index, last index, table).
    fn slice_of(
        &self,
        at: &Placement,
        extra: &[Vec<ChainLink>],
        wanted: &dyn Fn(usize, usize, Table) -> bool,
    ) -> Result<Model> {
        // The owning connector rows already carry their positions.
        Self::slice_from_model(self.model(), at, extra, wanted, &|_, _| true, &|name| {
            name != crate::build::expand::CONNECTOR_POSITIONS
        })
    }

    fn slice_from_model(
        model: &Model,
        at: &Placement,
        extra: &[Vec<ChainLink>],
        wanted: &dyn Fn(usize, usize, Table) -> bool,
        keep_row: &dyn Fn(&RowKey<TermKey>, &serde_json::Value) -> bool,
        keep_root_fact: &dyn Fn(&str) -> bool,
    ) -> Result<Model> {
        let mut placements = vec![SlicePlacement {
            parent: None,
            local: String::new(),
            term: model.root,
        }];
        let mut path = String::new();
        let mut paths = BTreeSet::from([String::new()]);
        // The (term, context, absolute path) of each slice placement, for the overrides.
        let mut slots = vec![(model.root, 0u32, String::new())];
        for (i, link) in at.chain.iter().enumerate() {
            placements.push(SlicePlacement {
                parent: Some(i),
                local: link.local.clone(),
                term: link.term,
            });
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(&link.local);
            paths.insert(path.clone());
            slots.push((link.term, link.context, path.clone()));
        }
        let last = placements.len() - 1;
        // Cells below the last placement that own scope rows its records need (the hierarchy node
        // of a device that a placement above it holds the row of).
        let mut below: BTreeMap<String, usize> = BTreeMap::new();
        for links in extra {
            let (mut parent, mut local_path) = (last, String::new());
            for link in links {
                if !local_path.is_empty() {
                    local_path.push('/');
                }
                local_path.push_str(&link.local);
                parent = *below.entry(local_path.clone()).or_insert_with(|| {
                    placements.push(SlicePlacement {
                        parent: Some(parent),
                        local: link.local.clone(),
                        term: link.term,
                    });
                    placements.len() - 1
                });
                let absolute = if at.address.is_empty() {
                    local_path.clone()
                } else {
                    format!("{}/{local_path}", at.address)
                };
                if paths.insert(absolute.clone()) {
                    slots.push((link.term, link.context, absolute));
                }
            }
        }
        let mut rows = BTreeMap::new();
        let mut read_tables = BTreeSet::new();
        let mut terms = BTreeMap::new();
        let mut counts = BTreeMap::new();
        for (index, placement) in placements.iter().enumerate() {
            let term = placement.term;
            let mut stated = model
                .terms
                .get(&term)
                .with_context(|| format!("the model has no term {}", term.0))?
                .clone();
            stated.variant_of = None;
            stated.reason = None;
            terms.insert(term, stated);
            counts.insert(term, 1u128);
            for &table in Table::ALL {
                if !wanted(index, last, table)
                    || table.is_term_only() && table != Table::PlacementFrames
                    || !read_tables.insert((term, table))
                {
                    continue;
                }
                let start = RowKey {
                    term,
                    table,
                    key: String::new(),
                };
                for (key, value) in model
                    .rows
                    .range(start..)
                    .take_while(|(k, _)| k.term == term && k.table == table)
                {
                    if keep_row(key, value) {
                        rows.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        if let Some(hierarchy) = crate::build::rack_hierarchy::RackHierarchy::from_model(model)? {
            let owner = hierarchy.owner();
            let tables: Vec<_> = [Table::GraphHierarchy, Table::TopoHierarchy]
                .into_iter()
                .filter(|table| {
                    model.present.contains(table) && read_tables.contains(&(owner, *table))
                })
                .collect();
            if !tables.is_empty() {
                for (local, value) in hierarchy.projected_rows(paths.iter().map(String::as_str))? {
                    for &table in &tables {
                        let key = RowKey {
                            term: owner,
                            table,
                            key: local.clone(),
                        };
                        if keep_row(&key, &value) {
                            rows.insert(key, value.clone());
                        }
                    }
                }
            }
        }
        // The tables the flat model serializes, empty ones included: a rebuilt model needs them.
        let present = model.present.clone();
        Ok(Model {
            terms,
            placements,
            placement_counts: counts,
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows,
            cells: BTreeMap::new(),
            // The overrides of the placements on the slice: the listed ones by path, and the
            // overrides of each placement's context, which is how a context's rows differ.
            placement_overrides: model
                .placement_overrides
                .iter()
                .filter(|o| paths.contains(&o.placement))
                .cloned()
                .chain(slots.iter().flat_map(|(term, context, path)| {
                    model
                        .context_overrides
                        .iter()
                        .filter(move |o| o.term == *term && o.context == *context)
                        .map(move |o| fabric_model::normalized::PlacementOverride {
                            placement: path.clone(),
                            table: o.table,
                            key: o.key.clone(),
                            pointer: o.pointer.clone(),
                            kind: o.kind,
                            value: o.value.clone(),
                        })
                }))
                .collect(),
            root: model.root,
            root_facts: model
                .root_facts
                .iter()
                .filter(|(name, _)| {
                    name.as_str() != crate::build::rack_hierarchy::FACT && keep_root_fact(name)
                })
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            present,
            orders: model.orders.clone(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        })
    }

    /// The authored logical links declared by the placements on this address's chain.
    pub(crate) fn logical_links_at(
        &self,
        at: &Placement,
    ) -> Result<fabric_model::internal_topology::LogicalLinks> {
        let slice = self.slice_of(at, &[], &|_, _, table| table == Table::TopoLogicalLinks)?;
        Ok(crate::normalize::expand(&slice)?
            .internal_topology
            .map_or_else(Default::default, |topology| topology.logical_links))
    }

    /// Device forwarding on this placement's ancestor chain. Peer parts can be
    /// declared inside a wider block which also owns their logical links.
    pub(crate) fn logical_forwarding_on_chain(
        &self,
        at: &Placement,
    ) -> Result<Vec<fabric_model::internal_topology::DeviceLogicalForwarding>> {
        self.logical_forwarding_in(at, |_, _| true)
    }

    /// The device forwarding declared alongside the local parts, without logical wires.
    pub(crate) fn local_device_forwarding_at(
        &self,
        at: &Placement,
    ) -> Result<Vec<fabric_model::internal_topology::DeviceLogicalForwarding>> {
        self.logical_forwarding_in(at, |index, last| index == last)
    }

    fn logical_forwarding_in(
        &self,
        at: &Placement,
        keep: impl Fn(usize, usize) -> bool,
    ) -> Result<Vec<fabric_model::internal_topology::DeviceLogicalForwarding>> {
        let slice = self.slice_of(at, &[], &|index, last, table| {
            table == Table::TopoDeviceForwarding && keep(index, last)
        })?;
        let rows = crate::normalize::expand(&slice)?
            .internal_topology
            .map_or_else(Vec::new, |topology| topology.device_forwarding);
        let mut owners = BTreeSet::new();
        for row in &rows {
            anyhow::ensure!(
                owners.insert(row.owner_path.as_str()),
                "duplicate logical forwarding owner {}",
                row.owner_path
            );
        }
        Ok(rows)
    }

    /// Recover the chip ownership of a device's boundary ports from its saved placement.
    pub fn device_port_projection(
        &self,
        device: &str,
    ) -> Result<fabric_model::nvlink_projection::NvlinkProjection> {
        let at = self.placement_of_path(device)?;
        let mut parts = self.parts_fabric(&at, false)?;
        if self.has_disclosure_rows(at.term, Table::TopoDeviceForwarding) {
            let rows = self.local_device_forwarding_at(&at)?;
            parts
                .internal_topology
                .as_mut()
                .context("device forwarding has no saved topology")?
                .device_forwarding = rows;
        }
        let ancestor_terminals = self.ancestor_binding_terminals(&at, &parts)?;
        parts
            .nvlink_projection_with_ancestor_terminals(&ancestor_terminals)
            .map_err(anyhow::Error::msg)
    }

    /// The authored forwarding, logical wires and terminal obligations held by one placement.
    /// The physical-parts view leaves out these incidence rows.
    pub fn packet_incidence_at(
        &self,
        at: &Placement,
    ) -> Result<Option<fabric_model::internal_topology::InternalTopologyView>> {
        let slice = self.slice_of(at, &[], &|index, last, table| {
            index == last
                && matches!(
                    table,
                    Table::TopoDeviceForwarding
                        | Table::TopoLogicalLinks
                        | Table::TopoRequiredNvlinkPorts
                )
        })?;
        Ok(crate::normalize::expand(&slice)?.internal_topology)
    }

    /// Validate one placed incidence body with the chip owners its own
    /// logical links name. This carries only those device and hierarchy rows
    /// into the topology validator, independently of the placement count.
    pub(crate) fn checked_nvlink_edges_at(&self, at: &Placement) -> Result<Option<u128>> {
        use fabric_model::internal_topology::InternalPhysicalRealization;

        let Some(incidence) = self.packet_incidence_at(at)? else {
            return Ok(None);
        };
        let prefix = format!("{}/", at.address);
        let mut owners = BTreeSet::new();
        for link in &incidence.logical_links {
            if link.owner_path != at.address
                || link.physical_realization != InternalPhysicalRealization::Unknown
            {
                return Ok(None);
            }
            for port in [link.from_port, link.to_port] {
                let port = port.as_cow();
                let local = if at.address.is_empty() {
                    Some(port.as_ref())
                } else {
                    port.strip_prefix(&prefix)
                };
                let Some((owner, _)) = local.and_then(|path| path.rsplit_once('/')) else {
                    return Ok(None);
                };
                owners.insert(owner.to_owned());
            }
        }
        let mut descendants = Vec::new();
        for owner in owners {
            let (chain, tail, _, _) = self.descend(at.term, at.context, &owner);
            if chain.is_empty() || !tail.is_empty() {
                return Ok(None);
            }
            descendants.push(chain);
        }
        let slice = self.slice_of(at, &descendants, &|index, last, table| {
            table.is_hierarchy()
                || index == last && table == Table::TopoLogicalLinks
                || index >= last
                    && matches!(
                        table,
                        Table::Computes
                            | Table::Switches
                            | Table::AuxiliarySwitchKinds
                            | Table::TopoDeviceForwarding
                            | Table::TopoInstances
                            | Table::TopoRequiredNvlinkPorts
                    )
        })?;
        let view = crate::normalize::expand(&slice)?;
        if view
            .internal_topology
            .as_ref()
            .is_none_or(|topology| topology.logical_links != incidence.logical_links)
        {
            return Ok(None);
        }
        let projection = view
            .nvlink_projection_detached()
            .map_err(anyhow::Error::msg)
            .context("saved switch-removal NVLink incidence differs from its typed topology")?;
        for link in &incidence.logical_links {
            use fabric_model::schema::NodeKind::{Gpu, NvSwitch};
            let role = |port| projection.ports.get(port).map(|port| &port.kind);
            if !matches!(
                (
                    role(link.from_port.as_cow().as_ref()),
                    role(link.to_port.as_cow().as_ref())
                ),
                (Some(Gpu), Some(NvSwitch)) | (Some(NvSwitch), Some(Gpu))
            ) {
                return Ok(None);
            }
        }
        Ok(Some(incidence.logical_links.len() as u128))
    }

    /// The flat model of the slice: only the content of the chain's scopes and the last term.
    pub fn fabric(&self, at: &Placement) -> Result<FabricDef> {
        self.fabric_with(at, true)
    }

    /// Authored stand-ins and omissions owned by this placement, with its context overrides.
    pub fn disclosures_at(&self, address: &str) -> Result<FabricDef> {
        let at = self.placement(address)?;
        let slice = self.slice_of(&at, &[], &|index, last, table| {
            index == last && matches!(table, Table::ComponentStandIns | Table::ComponentOmissions)
        })?;
        crate::normalize::expand(&slice)
    }

    /// Read only the placements whose contexts own instance-level disclosure rows.
    pub fn component_disclosure_maps(&self) -> Result<ComponentDisclosureMaps> {
        let model = self.model();
        let mut maps = ComponentDisclosureMaps::default();
        for context in model.contexts.terms.iter().flatten() {
            let term = self.term_of(TermKey(context.key.term), context.key.ordinal);
            if !self.has_disclosure_rows(term, Table::ComponentStandIns)
                && !self.has_disclosure_rows(term, Table::ComponentOmissions)
            {
                continue;
            }
            for chain in model.contexts.chains(context.key.term, context.key.ordinal) {
                let records = self.disclosures_at(&model.chain_path(&chain)?)?;
                maps.stand_ins.extend(records.component_stand_ins);
                maps.omissions.extend(records.component_omissions);
            }
        }
        Ok(maps)
    }

    /// Exact omitted-part totals without listing placements, even for a model above its bound.
    pub fn omission_summary(&self) -> Result<Option<fabric_model::omissions::OmissionSummary>> {
        let mut omissions = Vec::new();
        self.visit_disclosure_groups(Table::ComponentOmissions, |slice, count| {
            omissions.extend(
                slice
                    .component_omissions
                    .into_iter()
                    .map(|(path, parts)| (path, parts, count)),
            );
        })?;
        fabric_model::omissions::summarize_weighted(
            omissions
                .iter()
                .map(|(path, parts, count)| (path.as_str(), parts.as_slice(), *count)),
        )
        .map_err(anyhow::Error::msg)
    }

    /// Exact stand-in totals from one representative of each contributing term and context.
    pub fn stand_in_summary(&self) -> Result<Option<fabric_model::stand_ins::StandInSummary>> {
        let mut stand_ins = Vec::new();
        self.visit_disclosure_groups(Table::ComponentStandIns, |slice, count| {
            stand_ins.extend(
                slice
                    .component_stand_ins
                    .into_iter()
                    .map(|(path, facts)| (path, facts, count)),
            );
        })?;
        fabric_model::stand_ins::summarize_weighted(
            stand_ins
                .iter()
                .map(|(path, facts, count)| (path.as_str(), facts.as_slice(), *count)),
        )
        .map_err(anyhow::Error::msg)
    }

    fn visit_disclosure_groups(
        &self,
        table: Table,
        mut visit: impl FnMut(FabricDef, usize),
    ) -> Result<()> {
        let (missing_group, overflow) = if table == Table::ComponentOmissions {
            (
                "omitted part group has no representative",
                "omitted component count overflows usize",
            )
        } else {
            (
                "stand-in group has no representative",
                "stand-in component count overflows usize",
            )
        };
        for (term, row) in &self.model().terms {
            if row.variant_of.is_some() {
                continue;
            }
            for context in 0..self.contexts_of(*term) {
                if !self.has_disclosure_rows(self.term_of(*term, context), table) {
                    continue;
                }
                let count = self.placements_of(*term, context);
                if count == 0 {
                    continue;
                }
                let example = self.representative(*term, context).context(missing_group)?;
                visit(
                    self.disclosures_at(&example)?,
                    usize::try_from(count).context(overflow)?,
                );
            }
        }
        Ok(())
    }

    /// Whether the term owns a row of the indicated disclosure table.
    pub fn has_disclosure_rows(&self, term: TermKey, table: Table) -> bool {
        self.model()
            .rows
            .range(
                RowKey {
                    term,
                    table,
                    key: String::new(),
                }..,
            )
            .next()
            .is_some_and(|(key, _)| key.term == term && key.table == table)
    }

    /// (cables routed, slices expanded) so far.
    pub fn work(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.routed.load(Relaxed), self.expanded.load(Relaxed))
    }

    fn fabric_with(&self, at: &Placement, world_frame: bool) -> Result<FabricDef> {
        self.fabric_with_hierarchy(at, world_frame, None)
    }

    fn fabric_with_hierarchy(
        &self,
        at: &Placement,
        world_frame: bool,
        hierarchy: Option<&mut crate::normalize::ScopedHierarchy>,
    ) -> Result<FabricDef> {
        self.expanded
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.part_slice(at, &[], world_frame, hierarchy)
            .with_context(|| {
                format!(
                    "the rows of the placement at {:?} are not a model",
                    at.address
                )
            })
    }

    fn part_slice(
        &self,
        at: &Placement,
        extra: &[Vec<ChainLink>],
        world_frame: bool,
        hierarchy: Option<&mut crate::normalize::ScopedHierarchy>,
    ) -> Result<FabricDef> {
        if let Some(hierarchy) = hierarchy {
            debug_assert!(!world_frame);
            let slice = self.slice_of(at, extra, &|index, last, table| {
                Self::wanted_row(index, last, table) && !table.is_hierarchy()
            })?;
            if let Ok(fabric) = hierarchy.expand(self.model(), &slice, &at.address) {
                return Ok(fabric);
            }
            // Replay malformed rows through ordinary expansion for its exact diagnostic.
        }
        let slice = self.slice_of(at, extra, &Self::wanted_row)?;
        Self::expand_slice(&slice, &at.address, world_frame)
    }

    fn expand_slice(slice: &Model, address: &str, world_frame: bool) -> Result<FabricDef> {
        if world_frame {
            crate::normalize::expand(slice)
        } else {
            crate::normalize::expand_scope_local(slice, address)
        }
    }

    /// Presentation inputs for the equipment of a single rack, preserving the
    /// order of the flat tables within that rack. Cable and route rows are
    /// outside the equipment presentation.
    pub fn rack_diagram_parts(&self, rack: &str) -> Result<MaterializedView> {
        let at = self.placement(rack)?;
        self.expanded
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut extra = Vec::new();
        let mut pending = vec![(at.term, at.context, Vec::new())];
        while let Some((term, context, chain)) = pending.pop() {
            let base = self.base(term);
            let children = self.child_contexts(base, context);
            for (index, (cell, (term, context))) in self
                .model()
                .cells_of(base)
                .iter()
                .zip(children)
                .enumerate()
                .rev()
            {
                let mut next = chain.clone();
                next.push(ChainLink {
                    local: cell.name.clone(),
                    index: u32::try_from(index)?,
                    term: self.term_of(term, context),
                    context,
                });
                pending.push((self.term_of(term, context), context, next));
            }
            extra.push(chain);
        }
        let geometry_table = |table| {
            matches!(
                table,
                Table::GraphHierarchy
                    | Table::HierarchyNodeKinds
                    | Table::PlacementFrames
                    | Table::Racks
                    | Table::Switches
                    | Table::Computes
                    | Table::Panels
                    | Table::DeviceGeometry
                    | Table::RackEquipment
                    | Table::DeviceRackPlacements
            )
        };
        let mut slice = self.slice_of(&at, &extra, &|_, _, table| geometry_table(table))?;
        // Expansion preserves the format's empty table envelopes. This slice
        // carries geometry and hierarchy, without an internal topology view.
        slice.present.retain(|&table| geometry_table(table));
        let in_rack = |path: &str| {
            path == rack
                || path
                    .strip_prefix(rack)
                    .is_some_and(|tail| tail.starts_with('/'))
        };
        let mut fabric = crate::normalize::expand_where(&slice, &|table, key, body| match table {
            Table::Switches | Table::Computes | Table::RackEquipment => {
                body["path"].as_str().is_some_and(in_rack)
            }
            Table::Panels => body["id"].as_str().is_some_and(in_rack),
            Table::Racks => body["id"].as_str() == Some(rack),
            Table::DeviceGeometry | Table::DeviceRackPlacements => key.is_some_and(in_rack),
            _ => true,
        })?;
        for group in &mut fabric.groups {
            group.switches.retain(|device| in_rack(&device.path));
            group.computes.retain(|device| in_rack(&device.path));
        }
        crate::materialization::materialize_base_only(&fabric).map_err(Into::into)
    }

    /// The paths of the devices, panels and equipment of `fabric`.
    fn owned_paths(fabric: &FabricDef) -> BTreeSet<String> {
        fabric
            .switches
            .iter()
            .map(|d| d.path.clone())
            .chain(fabric.computes.iter().map(|d| d.path.clone()))
            .chain(fabric.groups.iter().flat_map(|g| {
                g.switches
                    .iter()
                    .map(|d| d.path.clone())
                    .chain(g.computes.iter().map(|d| d.path.clone()))
            }))
            .chain(fabric.panels.iter().map(|p| p.id.clone()))
            .chain(fabric.rack_equipment.iter().map(|e| e.path.clone()))
            .collect()
    }

    /// The materialized part records of the placement's own rows: the racks and equipment of the
    /// placements above it are context, not its records.
    pub fn parts(&self, at: &Placement, defaults: MaterializeDefaults) -> Result<MaterializedView> {
        self.parts_with(at, defaults, true)
    }

    /// Own records at this concrete address, before composing the placement's world frame.
    pub fn local_parts(
        &self,
        at: &Placement,
        defaults: MaterializeDefaults,
    ) -> Result<MaterializedView> {
        self.parts_with(at, defaults, false)
    }

    /// Materialize the part and rack context of selected endpoints in the
    /// requested placement frame. Each referenced address contributes its
    /// cell chain once; unrelated placements of the same terms are not read.
    pub fn packed_part_context(
        &self,
        at: &Placement,
        connectors: &[fabric_model::ConnectorDef],
        defaults: MaterializeDefaults,
    ) -> Result<(FabricDef, MaterializedView)> {
        use fabric_model::connector_id::ConnectorId;

        let materialize = |fabric: FabricDef| -> Result<_> {
            let terminals = self.ancestor_binding_terminals(at, &fabric)?;
            let view = crate::materialization::materialize_scoped(&fabric, defaults, &terminals)?;
            Ok((fabric, view))
        };
        if connectors.is_empty() {
            return materialize(self.parts_fabric(at, false)?);
        }
        let root = self.placement("")?;
        let mut chains = vec![at.chain.clone()];
        for connector in connectors {
            let panel = match &connector.id {
                ConnectorId::PanelFace(face) => Some(face.panel_path.as_str()),
                _ => None,
            };
            for address in [
                panel,
                connector.parent.as_deref(),
                connector.bind_port.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                let (chain, _) = self.chain_of(address);
                chains.push(chain);
            }
        }
        self.expanded
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let part_table = |table: Table| {
            matches!(table.class(), RowClass::Part | RowClass::Scope)
                || matches!(
                    table,
                    Table::PlacementFrames | Table::TopoFabricServiceResources
                )
        };
        let slice = self.slice_of(&root, &chains, &|_, _, table| part_table(table))?;
        let mut fabric = Self::expand_slice(&slice, &at.address, false)?;
        let known: BTreeSet<_> = fabric
            .graph_hierarchy
            .iter()
            .map(|node| node.path.as_str())
            .collect();
        let owned = Self::owned_paths(&fabric);
        // An ancestor can own the row for a rack whose hierarchy node sits in a sibling term.
        // Those terms supply only the scope of the held row, never unrelated equipment.
        let mut additional: Vec<_> = owned
            .iter()
            .map(String::as_str)
            .chain(fabric.racks.iter().map(|rack| rack.id.as_str()))
            .filter(|path| !known.contains(path))
            .map(|path| self.chain_of(path).0)
            .filter(|chain| !chain.is_empty())
            .collect();
        if !additional.is_empty() {
            chains.append(&mut additional);
            let initial = slice.placements.len();
            let slice = self.slice_of(&root, &chains, &|index, _, table| {
                (index < initial && part_table(table))
                    || table.class() == RowClass::Scope
                    || table == Table::PlacementFrames
            })?;
            fabric = Self::expand_slice(&slice, &at.address, false)?;
        }
        fabric
            .device_rack_placements
            .retain(|path, _| owned.contains(path));
        fabric
            .rack_elevation_absences
            .retain(|path, _| owned.contains(path));
        materialize(fabric)
    }

    fn parts_with(
        &self,
        at: &Placement,
        defaults: MaterializeDefaults,
        world_frame: bool,
    ) -> Result<MaterializedView> {
        let fabric = self.parts_fabric(at, world_frame)?;
        let terminals = self.ancestor_binding_terminals(at, &fabric)?;
        let mut view = crate::materialization::materialize_scoped(&fabric, defaults, &terminals)
            .with_context(|| format!("materialize the placement at {:?}", at.address))?;
        let above = crate::normalize::expand(&self.slice_of(at, &[], &|index, last, table| {
            index < last && matches!(table, Table::Racks | Table::RackEquipment)
        })?)?;
        let racks: BTreeSet<&str> = above.racks.iter().map(|r| r.id.as_str()).collect();
        let equipment: BTreeSet<&str> = above
            .rack_equipment
            .iter()
            .map(|e| e.path.as_str())
            .collect();
        view.racks.retain(|r| !racks.contains(r.id.as_str()));
        view.rack_equipment
            .retain(|e| !equipment.contains(e.path.as_str()));
        Ok(view)
    }

    /// Validation needs the physical terminal a binding names even when its declaration is
    /// carried by a wider topology. Read those exact declarations from the ancestor terms and
    /// give them to the validator without adding the ancestors' components to the part view.
    fn ancestor_binding_terminals(
        &self,
        at: &Placement,
        fabric: &FabricDef,
    ) -> Result<BTreeMap<String, String>> {
        use fabric_model::{
            internal_topology::InternalTopologyInstance, normalized::absolutize_str,
            types::GraphHierarchyIndex,
        };
        let Some(topology) = &fabric.internal_topology else {
            return Ok(BTreeMap::new());
        };
        let mut needed: BTreeSet<&str> = topology
            .instances
            .iter()
            .flat_map(|instance| &instance.bindings)
            .map(|binding| binding.fabric_port_path.as_str())
            .collect();
        if needed.is_empty() || at.chain.is_empty() {
            return Ok(BTreeMap::new());
        }
        for device in fabric
            .computes
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| &group.computes))
        {
            for port in device.ports.iter().chain(&device.nvlink_ports) {
                needed.remove(port.path.as_str());
            }
        }
        for device in fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| &group.switches))
        {
            for port in &device.ports {
                needed.remove(port.path.as_str());
            }
        }
        for owner in &topology.instances {
            for endpoint in &owner.fabric_terminals {
                if let Some(path) = owner.fabric_terminal_path(endpoint) {
                    needed.remove(path.as_str());
                }
            }
        }
        if needed.is_empty() {
            return Ok(BTreeMap::new());
        }

        let hierarchy =
            GraphHierarchyIndex::build(&topology.hierarchy).map_err(anyhow::Error::msg)?;
        let mut term = self.model().root;
        let mut address = String::new();
        let mut declared = BTreeMap::new();
        for link in &at.chain {
            let start = RowKey {
                term,
                table: Table::TopoInstances,
                key: String::new(),
            };
            for (_, row) in self
                .model()
                .rows
                .range(start..)
                .take_while(|(key, _)| key.term == term && key.table == Table::TopoInstances)
                .filter(|(_, row)| row.get("fabric_terminals").is_some())
            {
                let mut instance: InternalTopologyInstance = serde_json::from_value(row.clone())
                    .context("a stored ancestor topology instance")?;
                instance.owner_path = absolutize_str(&instance.owner_path, &address);
                for endpoint in &instance.fabric_terminals {
                    let (path, owner) = instance
                        .fabric_terminal_owner(&hierarchy, endpoint)
                        .map_err(anyhow::Error::msg)?;
                    if needed.contains(path.as_str()) {
                        anyhow::ensure!(
                            declared.insert(path.clone(), owner.to_owned()).is_none(),
                            "internal topology ambiguous fabric terminal '{path}'"
                        );
                    }
                }
            }
            if !address.is_empty() {
                address.push('/');
            }
            address.push_str(&link.local);
            term = link.term;
        }
        Ok(declared)
    }

    /// The flat model of the placement's own part rows, the fabric [`Self::parts`] materializes.
    pub fn parts_fabric(&self, at: &Placement, world_frame: bool) -> Result<FabricDef> {
        self.parts_fabric_with(at, world_frame, None)
    }

    pub fn local_part_reader(&self) -> LocalPartReader<'_> {
        LocalPartReader {
            records: self,
            hierarchy: crate::normalize::ScopedHierarchy::for_source(self.model()),
        }
    }

    fn parts_fabric_with(
        &self,
        at: &Placement,
        world_frame: bool,
        mut hierarchy: Option<&mut crate::normalize::ScopedHierarchy>,
    ) -> Result<FabricDef> {
        let mut fabric = self.fabric_with_hierarchy(at, world_frame, hierarchy.as_deref_mut())?;
        // A rack row of a placement above is context only where the placement sits in the rack or
        // the rack lies below it; every other rack of those rows belongs to a cell beside the chain.
        let address = at.address.as_str();
        fabric.racks.retain(|rack| {
            let id = rack.id.as_str();
            id == address
                || address.strip_prefix(id).is_some_and(|r| r.starts_with('/'))
                || id
                    .strip_prefix(address)
                    .is_some_and(|r| address.is_empty() || r.starts_with('/'))
        });
        let mut owned = Self::owned_paths(&fabric);
        // The hierarchy node of an own device can be a row of a cell below: those cells join the
        // slice for their scope rows.
        let known: BTreeSet<&str> = fabric
            .graph_hierarchy
            .iter()
            .map(|n| n.path.as_str())
            .collect();
        let mut extra = Vec::new();
        let racks: Vec<&String> = fabric.racks.iter().map(|r| &r.id).collect();
        for path in owned
            .iter()
            .chain(racks)
            .filter(|p| !known.contains(p.as_str()))
        {
            let rel = if at.address.is_empty() {
                Some(path.as_str())
            } else {
                path.strip_prefix(&at.address)
                    .and_then(|rest| rest.strip_prefix('/'))
            };
            if let Some(rel) = rel {
                let (links, _, _, _) = self.descend(at.term, at.context, rel);
                if !links.is_empty() {
                    extra.push(links);
                }
            }
        }
        drop(known);
        if !extra.is_empty() {
            fabric = self.part_slice(at, &extra, world_frame, hierarchy)?;
            owned = Self::owned_paths(&fabric);
        }
        // A placement record of a device sits in the rows of a placement above it (the rack's
        // term): only the records of this placement's own devices and panels are its own.
        fabric
            .device_rack_placements
            .retain(|key, _| owned.contains(key));
        fabric
            .rack_elevation_absences
            .retain(|key, _| owned.contains(key));
        Ok(fabric)
    }

    /// The address of the first placement of context `context` of the base term `term`: the
    /// first placement in depth-first order the contexts record; for a model with no contexts the
    /// first the cells reach (context 0).
    pub fn representative(&self, term: TermKey, context: u32) -> Option<String> {
        if let Some(variant) = self
            .model()
            .contexts
            .terms
            .get(term.0 as usize)
            .and_then(|list| list.get(context as usize))
        {
            return self.model().chain_path(&variant.first).ok();
        }
        if context != 0 {
            return None;
        }
        let mut queue = std::collections::VecDeque::from([(self.model().root, String::new())]);
        let mut seen = BTreeSet::new();
        while let Some((at, address)) = queue.pop_front() {
            if !seen.insert(at) {
                continue;
            }
            if at == term {
                return Some(address);
            }
            for cell in self.model().cells.get(&self.base(at)).into_iter().flatten() {
                let path = if address.is_empty() {
                    cell.name.clone()
                } else {
                    format!("{address}/{}", cell.name)
                };
                queue.push_back((cell.child, path));
            }
        }
        None
    }

    /// The (base term, context) of each cell of the placements of context `context` of the base
    /// term `base`, in cell order.
    pub fn child_contexts(&self, base: TermKey, context: u32) -> Vec<(TermKey, u32)> {
        self.model()
            .cells
            .get(&base)
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, cell)| {
                (
                    cell.child,
                    self.child_context(base, context, index as u32, cell.child),
                )
            })
            .collect()
    }

    /// How many placements context `context` of the base term `term` stands for.
    pub fn placements_of(&self, term: TermKey, context: u32) -> u128 {
        match self.model().contexts.count(term.0, context) {
            Ok(count) if !self.model().contexts.terms.is_empty() => count,
            _ => self
                .model()
                .placement_counts
                .get(&term)
                .copied()
                .unwrap_or(0),
        }
    }

    /// How many contexts the base term has (1 where the model has no variants).
    pub fn contexts_of(&self, term: TermKey) -> u32 {
        self.model()
            .contexts
            .terms
            .get(term.0 as usize)
            .map_or(1, |list| list.len().max(1) as u32)
    }

    /// The part records of one placement of context `context` of the base term `term` in the
    /// term's own frame: the frames of the placements above are left out, so a coordinate is
    /// relative to the term's origin, and the context's overrides are applied. Paths are those of
    /// the context's first placement, which is returned as the prefix to replace with a
    /// placement's address to compose.
    pub fn term_records(
        &self,
        term: TermKey,
        context: u32,
        defaults: MaterializeDefaults,
    ) -> Result<TermRecords> {
        let prefix = self
            .representative(term, context)
            .with_context(|| format!("context {context} of term {} is placed nowhere", term.0))?;
        let at = self.placement(&prefix)?;
        let view = self.local_parts(&at, defaults)?;
        Ok(TermRecords { prefix, view })
    }

    /// Whether a device at the placement itself takes its display name from
    /// the cell spelling. Names of devices below the placement are local.
    pub fn device_name_from_placement(&self, term: TermKey, context: u32) -> bool {
        let term = self.term_of(self.base(term), context);
        for table in [Table::Switches, Table::Computes] {
            let start = RowKey {
                term,
                table,
                key: String::new(),
            };
            for (key, row) in self
                .model()
                .rows
                .range(start..)
                .take_while(|(key, _)| key.term == term && key.table == table)
            {
                let own_path = row["path"]
                    .as_str()
                    .and_then(|path| path.strip_prefix(fabric_model::normalized::REL))
                    == Some("");
                if !own_path || !row.get("name").is_some_and(serde_json::Value::is_null) {
                    continue;
                }
                return !self.model().context_overrides.iter().any(|over| {
                    over.term == term
                        && over.context == context
                        && over.table == table
                        && over.key == key.key
                        && over.pointer == "/name"
                        && !over.value.is_null()
                });
            }
        }
        false
    }

    /// The placement frame of each cell of `term` within the term, folded into runs: consecutive
    /// cells of one child term whose spellings differ in one index, with one rotation and a
    /// constant offset step, are one run. O(the term's own cells), never its placements.
    pub fn term_cell_frames(&self, term: TermKey, context: u32) -> Result<Vec<FrameRun>> {
        let base = self.base(term);
        let frames = self.authored_term_frames(term, context)?;
        let mut runs = Vec::new();
        for (index, cell) in self
            .model()
            .cells
            .get(&base)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let frame = frames.get(cell.name.as_str());
            let context = self.child_context(base, context, index as u32, cell.child);
            push_frame_run(
                &mut runs,
                &cell.name,
                cell.child,
                context,
                frame.copied().unwrap_or_default(),
                frame.is_some(),
            );
        }
        Ok(runs)
    }

    /// Frames authored by a term context, with targets relative to its placement.
    pub fn authored_term_frames(
        &self,
        term: TermKey,
        context: u32,
    ) -> Result<HashMap<&str, crate::placement_frame::Frame>> {
        let mut frames: HashMap<&str, crate::placement_frame::Frame> = HashMap::new();
        let start = RowKey {
            term,
            table: Table::PlacementFrames,
            key: String::new(),
        };
        for (key, value) in self
            .model()
            .rows
            .range(start..)
            .take_while(|(k, _)| k.term == term && k.table == Table::PlacementFrames)
        {
            let cell = key
                .key
                .strip_prefix(fabric_model::normalized::REL)
                .and_then(|rest| rest.strip_prefix('/'))
                .unwrap_or(&key.key);
            // The overrides of the context move the frames of its placements.
            let mut value = value.clone();
            for o in self.model().context_overrides.iter().filter(|o| {
                o.term == term
                    && o.context == context
                    && o.table == Table::PlacementFrames
                    && o.key == key.key
            }) {
                if let Some(slot) = value.pointer_mut(&o.pointer) {
                    *slot = o.value.clone();
                }
            }
            frames.insert(cell, crate::normalize::frame_of_value(&value)?);
        }
        Ok(frames)
    }

    /// Child poses in the selected placement's frame. Any ancestor can author
    /// an immediate child's frame. Group only equal position provenance.
    pub fn scope_cell_frames(&self, at: &Placement) -> Result<Vec<FrameRun>> {
        let has_frames = self.model().present.contains(&Table::PlacementFrames);
        if !has_frames {
            return self.term_cell_frames(at.term, at.context);
        }
        let parent = self.pose_at(&at.address)?;
        let mut runs = Vec::new();
        for child in self.children(at) {
            let address = if at.address.is_empty() {
                child.name.clone()
            } else {
                format!("{}/{}", at.address, child.name)
            };
            let (pose, authored) = self.pose_and_authorship_at(&address)?;
            let relative = pose.relative_to(parent)?;
            let Some(rotation_udeg) = relative.yaw_udeg() else {
                // This layout format describes yaw. Retain the existing source
                // frame for a model whose physical pose has general axes.
                return self.term_cell_frames(at.term, at.context);
            };
            let frame = crate::placement_frame::Frame {
                offset_mm: relative.position_mm()?,
                rotation_udeg,
                axes: None,
            };
            push_frame_run(
                &mut runs,
                &child.name,
                child.term,
                child.context,
                frame,
                authored,
            );
        }
        Ok(runs)
    }

    /// Geometry for the cable reaches of one bound endpoint: the placed racks
    /// and port declarations on its ancestor scopes. Port tables can belong to
    /// an enclosing rack rather than the endpoint's own part.
    fn cable_reach_geometry(&self, at: &Placement) -> Result<FabricDef> {
        let slice = self.slice_of(at, &[], &|_, _, table| {
            matches!(
                table,
                Table::Racks
                    | Table::Computes
                    | Table::Switches
                    | Table::Panels
                    | Table::GraphHierarchy
                    | Table::PortFaces
                    | Table::RackFaceGeometry
                    | Table::DeviceRackPlacements
                    | Table::PlacementFrames
            )
        })?;
        crate::normalize::expand(&slice)
    }

    /// Read the geometry on the actual ancestor chains of the named cable ends. Shared
    /// ancestors occur once in the slice, including any context-specific frame overrides.
    pub(crate) fn named_cable_geometry(
        model: &Model,
        ends: &[Vec<ChainLink>],
    ) -> Result<FabricDef> {
        let root = Placement {
            address: String::new(),
            chain: Vec::new(),
            term: model.root,
            context: 0,
        };
        // A physical parent can own many hierarchy rows through intermediate HDL
        // modules. Only the ancestors of the bound ends can locate their rack.
        let mut hierarchy = BTreeMap::<TermKey, BTreeSet<String>>::new();
        for chain in ends {
            for depth in 0..=chain.len() {
                let (owner, mut path) = if depth == 0 {
                    (model.root, String::new())
                } else {
                    (
                        chain[depth - 1].term,
                        fabric_model::normalized::REL.to_string(),
                    )
                };
                let needed = hierarchy.entry(owner).or_default();
                needed.insert(path.clone());
                for child in &chain[depth..] {
                    path = fabric_model::normalized::join(&path, &child.local);
                    needed.insert(path.clone());
                }
            }
        }
        // A rewritten identity must be resolved from its effective row.
        let moved = |table: Table, pointer: &str| {
            table == Table::GraphHierarchy && matches!(pointer, "/path" | "/parent_path" | "")
        };
        let keep_all = model
            .context_overrides
            .iter()
            .any(|o| moved(o.table, &o.pointer))
            || model
                .placement_overrides
                .iter()
                .any(|o| moved(o.table, &o.pointer));
        let selected = Self::slice_from_model(
            model,
            &root,
            ends,
            &|_, _, table| {
                matches!(
                    table,
                    Table::Racks
                        | Table::Computes
                        | Table::Switches
                        | Table::Panels
                        | Table::GraphHierarchy
                        | Table::PortFaces
                        | Table::RackFaceGeometry
                        | Table::DeviceRackPlacements
                        | Table::PlacementFrames
                )
            },
            &|key, row| {
                key.table != Table::GraphHierarchy
                    || keep_all
                    || row["path"].as_str().is_none_or(|path| {
                        hierarchy
                            .get(&key.term)
                            .is_some_and(|needed| needed.contains(path))
                    })
            },
            // The reach index also reads the port inventories of grouped devices.
            &|name| matches!(name, "format" | "name" | "groups"),
        )?;
        crate::normalize::expand(&selected)
    }

    /// Build the bounded input of the cable-reach evaluator. This lists only
    /// proved physical cable cells and the ancestor scopes of their ends.
    pub fn saved_located_cable_reach_input(
        stored: &StoredModel,
        budget: u128,
    ) -> Result<Option<FabricDef>> {
        Self::located_cable_reach_input(stored, budget, || std::sync::Arc::new(stored.clone()))
    }

    pub(crate) fn built_located_cable_reach_input(
        stored: &std::sync::Arc<StoredModel>,
        budget: u128,
    ) -> Result<Option<FabricDef>> {
        Self::located_cable_reach_input(stored, budget, || std::sync::Arc::clone(stored))
    }

    fn located_cable_reach_input(
        stored: &StoredModel,
        budget: u128,
        sharing: impl FnOnce() -> std::sync::Arc<StoredModel>,
    ) -> Result<Option<FabricDef>> {
        use crate::build::routes::{harness_unit, placed_cable_routes, CableTypeRow, ModelSource};
        use fabric_model::{cable_assembly::AssemblyTermination, connector_id::ConnectorId};

        fn append<T>(out: &mut BTreeMap<String, T>, rows: Vec<T>, key: impl Fn(&T) -> &str) {
            for row in rows {
                out.entry(key(&row).to_owned()).or_insert(row);
            }
        }
        fn owner_of(port: &str) -> Option<&str> {
            port.rsplit_once('/').map(|(owner, _)| owner)
        }

        let model = &stored.model;
        let positioned = crate::build::fixed_routes_terms::has_stored_positions(model);
        let allow_assemblies =
            positioned || crate::build::rack_reach::has_enveloped_assembly_reach(model);
        let Some(variants) = crate::build::power_budget::located_cable_variant_terms(model) else {
            return Ok(None);
        };
        let mut expected = 0u128;
        let mut by_term = BTreeMap::<TermKey, Vec<&str>>::new();
        let mut strand_types = BTreeSet::new();
        for (key, row) in &model.rows {
            match key.table {
                Table::CableTypes => {
                    let ty: CableTypeRow = serde_json::from_value(row.clone())?;
                    match ty.harness {
                        None if ty.ends.len() == 2 => {}
                        Some(harness)
                            if allow_assemblies
                                && harness.template.members.is_empty()
                                && !harness.template.strands.is_empty() =>
                        {
                            strand_types.insert(key.term);
                        }
                        _ => return Ok(None),
                    }
                }
                Table::Cables => {
                    let Some(&count) = model.placement_counts.get(&key.term) else {
                        return Ok(None);
                    };
                    if count == 0 || variants.contains(&key.term) {
                        return Ok(None);
                    }
                    expected = expected
                        .checked_add(count)
                        .context("cable count overflow")?;
                    by_term.entry(key.term).or_default().push(&key.key);
                }
                _ => {}
            }
        }
        if expected == 0 || expected > budget {
            return Ok(None);
        }
        let mut closed = 0u128;
        for row in stored.graph.packed("tg_name").iter() {
            if row.text("kind")? != "link" {
                continue;
            }
            let term = TermKey(u32::try_from(row.int("term")?)?);
            let Some(&weight) = model.placement_counts.get(&term) else {
                return Ok(None);
            };
            if variants.contains(&term) || weight == 0 {
                return Ok(None);
            }
            let items = row
                .name_count()?
                .checked_mul(weight)
                .context("cable name count overflow")?;
            closed = closed
                .checked_add(items)
                .context("cable name count overflow")?;
        }
        if closed != expected {
            return Ok(None);
        }

        let mut cables = BTreeSet::new();
        for (term, local) in by_term {
            let Some(contexts) = model.contexts.terms.get(term.0 as usize) else {
                return Ok(None);
            };
            let mut left = model.placement_counts[&term];
            for ordinal in 0..u32::try_from(contexts.len())? {
                let copies = model.contexts.count(term.0, ordinal)?;
                if copies > left {
                    return Ok(None);
                }
                left -= copies;
                for i in 0..copies {
                    let chain = model.contexts.placement(term.0, ordinal, i)?;
                    let path = model.chain_path(&chain)?;
                    for key in &local {
                        if !cables.insert(fabric_model::normalized::join(&path, key)) {
                            return Ok(None);
                        }
                    }
                }
            }
            if left != 0 {
                return Ok(None);
            }
        }
        if cables.len() as u128 != expected {
            return Ok(None);
        }

        let reader = Self::new(sharing())?;
        let positions = if positioned {
            crate::build::fixed_routes_terms::StoredPositions::new(model)?
        } else {
            None
        };
        let mut fabric = FabricDef::new("saved physical cable reach");
        let mut owned = BTreeSet::new();
        let (mut racks, mut panels, mut nodes, mut computes, mut switches) = (
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
        );
        let route_source = ModelSource::new(model, model);
        let plain_panels = BTreeSet::new();
        for cable in cables {
            let at = reader.placement(&cable)?;
            let chain: Vec<_> = at
                .chain
                .iter()
                .map(|link| crate::build::LocalCell(link.index))
                .collect();
            let (connectors, assembly) = if strand_types.contains(&at.term) {
                let unit = harness_unit(&route_source, &chain)?;
                let Some(assembly) = unit
                    .routes
                    .cable_assemblies
                    .into_iter()
                    .find(|assembly| assembly.id == cable && assembly.members.is_empty())
                else {
                    return Ok(None);
                };
                // The reach summary asks only whether a connection exists. A composed harness
                // leg supplies that witness without retaining every leg in the geometry input.
                if fabric.connections.is_empty() {
                    fabric
                        .connections
                        .extend(unit.routes.connections.into_iter().take(1));
                }
                append(&mut panels, unit.panels, |row| &row.id);
                (Vec::new(), Some(assembly))
            } else {
                let routes = placed_cable_routes(&route_source, &chain, &cable, &plain_panels)?;
                if routes.connectors.len() != 2 || !routes.cable_assemblies.is_empty() {
                    return Ok(None);
                }
                (routes.connectors, None)
            };
            let plain_owners =
                connectors
                    .iter()
                    .filter_map(|end| match (&end.id, &end.bind_port) {
                        (ConnectorId::PanelFace(face), _) => Some(face.panel_path.as_str()),
                        (_, Some(port)) => owner_of(port),
                        _ => None,
                    });
            let strand_owners = assembly
                .iter()
                .flat_map(|assembly| &assembly.terminals)
                .filter_map(|end| match &end.termination {
                    AssemblyTermination::Mated {
                        bind_port,
                        lane_ports,
                    } => Some(std::iter::once(bind_port).chain(lane_ports)),
                    _ => None,
                })
                .flatten()
                .filter_map(|port| owner_of(port));
            for owner in plain_owners.chain(strand_owners) {
                if owned.insert(owner.to_owned()) {
                    let Ok(at) = reader.placement(owner) else {
                        return Ok(None);
                    };
                    let mut geometry = reader.cable_reach_geometry(&at)?;
                    for group in geometry.groups {
                        geometry.computes.extend(group.computes);
                        geometry.switches.extend(group.switches);
                    }
                    append(&mut racks, geometry.racks, |row| &row.id);
                    append(&mut panels, geometry.panels, |row| &row.id);
                    append(&mut nodes, geometry.graph_hierarchy, |row| &row.path);
                    append(&mut computes, geometry.computes, |row| &row.path);
                    append(&mut switches, geometry.switches, |row| &row.path);
                    fabric.port_faces.extend(geometry.port_faces);
                    fabric
                        .rack_face_geometry
                        .extend(geometry.rack_face_geometry);
                    fabric
                        .device_rack_placements
                        .extend(geometry.device_rack_placements);
                }
            }
            fabric.connectors.extend(connectors);
            fabric.cable_assemblies.extend(assembly);
        }
        fabric.racks = racks.into_values().collect();
        fabric.panels = panels.into_values().collect();
        fabric.graph_hierarchy = nodes.into_values().collect();
        fabric.computes = computes.into_values().collect();
        fabric.switches = switches.into_values().collect();
        if let Some(positions) = positions {
            positions.apply_to(&mut fabric.connectors);
        }
        if !fabric
            .connectors
            .iter()
            .any(|connector| connector.position.is_some())
            && !fabric
                .racks
                .iter()
                .any(|rack| rack.envelope_mm.is_some() && rack.position_3d.is_some())
        {
            return Ok(None);
        }
        Ok(Some(fabric))
    }

    /// The route rows of the cable placed at `address` (a cable cell): its connectors,
    /// connections, assemblies and end faces, from the rows of the term that holds it and the
    /// nets they resolve through, the code of the flat route tables for that one cable. A harness
    /// leg that hands over at a panel face needs the placed panels' paths: not given here.
    pub fn cable_routes(&self, address: &str) -> Result<crate::build::routes::Routes> {
        let source = crate::build::routes::ModelSource::new(self.model(), self.model());
        self.cable_routes_using(&source, address)
    }

    fn cable_routes_using(
        &self,
        source: &crate::build::routes::ModelSource<'_>,
        address: &str,
    ) -> Result<crate::build::routes::Routes> {
        self.routed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let at = self.placement(address)?;
        let chain: Vec<crate::build::LocalCell> = at
            .chain
            .iter()
            .map(|link| crate::build::LocalCell(link.index))
            .collect();
        crate::build::routes::placed_cable_routes(source, &chain, address, &BTreeSet::new())
    }

    /// Visit each complete physical connection once, through its first declared segment.
    pub fn visit_cable_connections(
        &self,
        mut visit: impl FnMut(&fabric_model::ConnectionDef) -> Result<()>,
    ) -> Result<()> {
        let source = self.packet_wiring_source();
        crate::build::routes::for_each_cable_path(self.model(), &mut |path, _| {
            for connection in self.cable_connections_using(&source, path)? {
                if connection
                    .segment_cable_ids
                    .first()
                    .is_some_and(|first| first == path)
                {
                    visit(&connection)?;
                }
            }
            Ok(())
        })
    }

    /// The complete connections that run through the cable at `address`.
    pub fn cable_connections(&self, address: &str) -> Result<Vec<fabric_model::ConnectionDef>> {
        let source = crate::build::routes::ModelSource::new(self.model(), self.model());
        self.cable_connections_using(&source, address)
    }

    fn cable_connections_using(
        &self,
        source: &crate::build::routes::ModelSource<'_>,
        address: &str,
    ) -> Result<Vec<fabric_model::ConnectionDef>> {
        let at = self.placement(address)?;
        let chain: Vec<_> = at
            .chain
            .iter()
            .map(|link| crate::build::LocalCell(link.index))
            .collect();
        crate::build::routes::cable_connections(source, &chain)
    }

    /// The fabric links that traverse the cable at `address`.
    pub fn cable_fabric_links(
        &self,
        address: &str,
    ) -> Result<Vec<fabric_model::internal_topology::InternalFabricLink>> {
        if !self.model().present.contains(&Table::TopoInstances) {
            return Ok(Vec::new());
        }

        let at = self.placement(address)?;
        let chain: Vec<_> = at
            .chain
            .iter()
            .map(|link| crate::build::LocalCell(link.index))
            .collect();
        let source = crate::build::routes::ModelSource::new(self.model(), self.model());
        crate::build::routes::cable_fabric_links(&source, &chain, address)
    }

    /// Check exact saved logical terminals against the cable lane reader
    /// without walking any other placement of their declaring scope.
    pub fn packet_logical_ports_are_cable_free<'a>(
        &self,
        scope: &Placement,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<bool> {
        use crate::build::{routes, wiring::Pinned, LocalCell};

        let source = self.packet_wiring_source();
        for path in paths {
            let relative = if scope.address.is_empty() {
                Some(path)
            } else {
                path.strip_prefix(&scope.address)
                    .and_then(|tail| tail.strip_prefix('/'))
            };
            let Some(relative) = relative else {
                return Ok(false);
            };
            let (links, terminal, leaf, _) = self.descend(scope.term, scope.context, relative);
            if links.is_empty() {
                return Ok(false);
            }
            let chain: Vec<_> = links.iter().map(|link| LocalCell(link.index)).collect();
            let pins = source.pins_named(self.base(leaf), &terminal)?;
            if pins.is_empty() {
                return Ok(false);
            }
            for pin in pins {
                let terminal = Pinned {
                    chain: chain.clone(),
                    pin,
                };
                if !routes::closed_noncable_terminal(&source, self.base(scope.term), &terminal)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn packet_wiring_source(&self) -> crate::build::routes::ModelSource<'_> {
        use crate::build::routes::{ModelSource, ModelWiringRows};

        let model = self.model();
        let cached = self
            .packet_wiring
            .get_or_init(|| ModelWiringRows::new(model));
        ModelSource::with_rows(model, model, cached)
    }

    /// Resolve the exact physical terminal described by a saved packet slot.
    pub fn packet_slot_terminal(
        &self,
        at: &Placement,
        relative: &str,
    ) -> Result<Option<(TermKey, u32)>> {
        let (links, terminal, term, _) = self.descend(at.term, at.context, relative);
        if terminal.is_empty() || (links.is_empty() && at.address.is_empty()) {
            return Ok(None);
        }
        let matches = self
            .packet_wiring_source()
            .pins_named(self.base(term), &terminal)?;
        Ok(match matches.as_slice() {
            [only] => Some((self.base(term), only.0)),
            _ => None,
        })
    }

    /// Exact peer and failure domain of one slot in a checked packet topology.
    pub fn packet_physical_lane(
        &self,
        path: &str,
    ) -> Result<Option<(String, fabric_graph::CableId, u16)>> {
        let source = self.packet_wiring_source();
        match self.terminal_pins(&source, path)?.as_slice() {
            [] => Ok(None),
            [only] => crate::build::routes::packet_physical_lane(&source, only),
            _ => anyhow::bail!("multiple physical pins behind packet terminal '{path}'"),
        }
    }

    /// The exact cable routes of selected terminals, in flat connection and segment order.
    pub fn terminal_connections<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<Vec<fabric_model::ConnectionDef>> {
        let source = self.packet_wiring_source();
        let mut starts = Vec::new();
        for path in paths {
            starts.extend(self.terminal_pins(&source, path)?);
        }
        crate::build::routes::terminal_connections(&source, &starts)
    }

    fn terminal_pins(
        &self,
        source: &crate::build::routes::ModelSource<'_>,
        path: &str,
    ) -> Result<Vec<crate::build::wiring::Pinned>> {
        use crate::build::{
            wiring::{terms_along, Pinned},
            LocalCell,
        };

        let (links, terminal) = self.chain_of(path);
        if links.is_empty() {
            return Ok(Vec::new());
        }
        let chain: Vec<_> = links.iter().map(|link| LocalCell(link.index)).collect();
        let terms = terms_along(source, self.model().root, &chain);
        let term = *terms.last().expect("a part");
        Ok(source
            .pins_named(term, &terminal)?
            .into_iter()
            .map(|pin| Pinned {
                chain: chain.clone(),
                pin,
            })
            .collect())
    }

    /// The fabric links at an exact terminal or at every terminal of a part.
    pub fn terminal_fabric_links(
        &self,
        path: &str,
    ) -> Result<Vec<fabric_model::internal_topology::InternalFabricLink>> {
        if !self.model().present.contains(&Table::TopoInstances) {
            return Ok(Vec::new());
        }
        let source = crate::build::routes::ModelSource::new(self.model(), self.model());
        crate::build::routes::terminal_fabric_links(&source, &self.terminal_pins(&source, path)?)
    }

    /// Check every cable type against its sealed specification before using its pins or lanes.
    /// A plain cable placement gets exactly the two named ends and medium this check derives.
    pub fn check_bound_cable_types(&self) -> Result<()> {
        let stored = self.stored();
        let bindings = &stored.bindings;
        let mut terms = BTreeSet::new();
        for (term, id) in &bindings.terms {
            let spec = bindings.bindings.get(id).and_then(|binding| {
                bindings
                    .specifications
                    .get(binding["specification_id"].as_str()?)
            });
            if spec.is_some_and(|spec| spec["kind"] == "cable") {
                terms.insert(*term);
            }
        }
        for key in stored
            .model
            .rows
            .keys()
            .filter(|key| key.table == Table::CableTypes)
        {
            anyhow::ensure!(key.key.is_empty(), "unexpected key for bound cable type");
            terms.insert(key.term);
        }
        let mut catalog_source = FabricDef::default();
        if let Some(entries) = stored.model.root_facts.get("authored_connectors") {
            catalog_source.authored_connectors = serde_json::from_value(entries.clone())?;
        }
        let catalog = catalog_source
            .checked_connector_catalog()
            .map_err(anyhow::Error::msg)?;
        for term in terms {
            let key = RowKey {
                term,
                table: Table::CableTypes,
                key: String::new(),
            };
            let saved = stored
                .model
                .rows
                .get(&key)
                .context("missing bound cable type")?;
            let rebuilt =
                crate::term_graph::direct_lengths::bound_cable_type(stored, term, &catalog)?
                    .context("saved cable type lacks a bound cable specification")?;
            let canonical = serde_json::to_value(serde_json::from_value::<
                crate::build::routes::CableTypeRow,
            >(saved.clone())?)?;
            let expected = serde_json::to_value(&*rebuilt)?;
            for (field, value) in expected.as_object().context("invalid bound cable type")? {
                anyhow::ensure!(canonical.get(field) == Some(value),
                    "saved cable type {term:?} field '{field}' differs from its bound cable specification");
            }
            anyhow::ensure!(canonical == expected, "saved cable type {term:?} contains extra fields compared with its bound cable specification");
        }
        crate::build::assemblies::check_saved_assemblies(&stored.model, &catalog)
    }

    fn cable_context(
        &self,
    ) -> Result<&(
        FabricDef,
        BTreeMap<String, fabric_model::breakout::ConnectorSpec>,
    )> {
        self.context
            .get_or_init(|| {
                let root = self.placement("").map_err(|e| format!("{e:#}"))?;
                let fabric = self.fabric(&root).map_err(|e| format!("{e:#}"))?;
                let catalog = fabric.connector_profiles().map_err(|e| format!("{e:#}"))?;
                Ok((fabric, catalog))
            })
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    /// Read the placed assembly, its term-local route and the lane pairs from the checked catalog.
    pub fn cable_assembly(&self, address: &str) -> Result<Option<AssemblyRecord>> {
        let source = crate::build::routes::ModelSource::new(self.model(), self.model());
        self.cable_assembly_using(&source, address)
    }

    fn cable_assembly_using(
        &self,
        source: &crate::build::routes::ModelSource<'_>,
        address: &str,
    ) -> Result<Option<AssemblyRecord>> {
        use crate::build::{
            routes::{harness_unit, is_harness_cell},
            LocalCell,
        };

        let at = self.placement(address)?;
        if !is_harness_cell(source, at.term)? {
            return Ok(None);
        }
        let chain: Vec<_> = at.chain.iter().map(|link| LocalCell(link.index)).collect();
        let assembly = harness_unit(source, &chain)?
            .routes
            .cable_assemblies
            .into_iter()
            .find(|assembly| assembly.id == address)
            .with_context(|| format!("no assembly at {address}"))?;
        let catalog = self
            .cable_context()?
            .0
            .checked_connector_catalog()
            .map_err(anyhow::Error::msg)?;
        let legs = assembly
            .active_legs(&catalog)
            .map_err(|error| anyhow::anyhow!("cable assembly {address}: {error}"))?;
        Ok(Some(AssemblyRecord { assembly, legs }))
    }

    /// The record the materialization builds for the cable placed at `address`, its strands and
    /// the route rows it came from. The cable's positions are read from the stored positions one
    /// connector at a time. A cable of a harness or one that leaves more than two connectors is
    /// not built here.
    pub fn cable_record(
        &self,
        address: &str,
        defaults: MaterializeDefaults,
    ) -> Result<CableRecord> {
        let source = crate::build::routes::ModelSource::new(self.model(), self.model());
        self.cable_record_using(&source, address, defaults)
    }

    fn cable_record_using(
        &self,
        source: &crate::build::routes::ModelSource<'_>,
        address: &str,
        defaults: MaterializeDefaults,
    ) -> Result<CableRecord> {
        let mut routes = self.cable_routes_using(source, address)?;
        anyhow::ensure!(
            routes.connectors.len() == 2,
            "the cable at {address} has {} connectors, not two (a harness is not built here)",
            routes.connectors.len()
        );
        if let Some(positions) =
            crate::build::fixed_routes_terms::StoredPositions::new(self.model())?
        {
            for end in &mut routes.connectors {
                if end.position.is_none() {
                    end.position = positions
                        .position(&end.id.to_string())
                        .map(|[x, y, z]| fabric_model::PositionDef { x, y, z });
                }
            }
        }
        let ends = &routes.connectors;
        let context = self.cable_context()?;
        let on_this =
            |c: &&fabric_model::ConnectionDef| c.segment_cable_ids.iter().any(|id| id == address);
        let unlengthed = ends.iter().all(|end| end.length_m.is_none());
        let length_unknown = routes
            .connections
            .iter()
            .filter(on_this)
            .find_map(|c| c.length_unknown.as_deref())
            .filter(|_| unlengthed);
        // A segment's authored polarity can become a cable record fact only when a
        // complete connection uses that cable alone.
        let polarity = if routes
            .connections
            .iter()
            .any(|lane| lane.polarity.is_some())
        {
            let complete = self.cable_connections_using(source, address)?;
            fabric_model::polarity::cable_polarities_from(&complete)
                .get(address)
                .copied()
        } else {
            None
        };
        let (cable, strands) = crate::materialization::mv_cable_of(
            &ends[0],
            &ends[1],
            &context.0,
            &context.1,
            &routes.binary_cable_position_maps,
            length_unknown,
            polarity,
            defaults,
        )?;
        Ok(CableRecord {
            cable,
            strands,
            routes,
        })
    }

    /// The cables that end on the ports of a device or panel, or on one named port.
    /// Find candidates through the terminal nets, which may cross into a sibling
    /// placement. Read only those cables' bindings, using the same face rules as
    /// forward lookup (RT-ARCH-1058).
    pub fn cables_touching(&self, prefix: &str) -> Result<BTreeMap<String, Vec<String>>> {
        self.cable_bindings(prefix, false)
    }

    /// Binary cables and cable assemblies incident to a port or named owner's terminals.
    pub fn cables_and_assemblies_touching(
        &self,
        prefix: &str,
    ) -> Result<BTreeMap<String, Vec<String>>> {
        self.cable_bindings(prefix, true)
    }

    fn cable_bindings(
        &self,
        prefix: &str,
        include_assemblies: bool,
    ) -> Result<BTreeMap<String, Vec<String>>> {
        use crate::build::{
            routes::{harness_unit, is_harness_cell, placed_cable_routes, ModelSource},
            wiring::{net_ends, render_chain, terms_along, Pinned},
            LocalCell,
        };

        let (links, rest) = self.chain_of(prefix);
        let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
        if links.is_empty() {
            return Ok(found);
        }
        let chain: Vec<_> = links.iter().map(|link| LocalCell(link.index)).collect();
        let root = self.model().root;
        let source = ModelSource::new(self.model(), self.model());
        let term = *terms_along(&source, root, &chain).last().expect("a part");
        let owner = render_chain(&source, root, &chain);
        let owner_prefix = format!("{owner}/");
        let mut candidates = BTreeMap::new();
        let mut pins = source.pins_binding_to(term, &rest)?;
        if include_assemblies && !rest.is_empty() {
            pins.extend(source.pins_named(term, &rest)?);
            pins.sort_unstable_by_key(|pin| pin.0);
            pins.dedup();
        }
        for pin in pins {
            let end = Pinned {
                chain: chain.clone(),
                pin,
            };
            for attached in net_ends(&source, root, &end)?.into_iter().flatten() {
                if attached.kind == fabric_verilog::specification::ComponentKind::Cable {
                    let cable = render_chain(&source, root, &attached.leaf.chain);
                    candidates.entry(cable).or_insert(attached.leaf.chain);
                }
            }
        }
        for (cable, chain) in candidates {
            self.routed
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let cable_term = *terms_along(&source, root, &chain).last().expect("a cable");
            let ports = if is_harness_cell(&source, cable_term)? {
                use fabric_model::cable_assembly::AssemblyTermination;
                if !include_assemblies {
                    continue;
                }
                harness_unit(&source, &chain)?
                    .routes
                    .cable_assemblies
                    .into_iter()
                    .filter(|assembly| assembly.id == cable)
                    .flat_map(|assembly| assembly.terminals)
                    .filter_map(|terminal| match terminal.termination {
                        AssemblyTermination::Mated {
                            bind_port,
                            lane_ports,
                        } => Some(std::iter::once(bind_port).chain(lane_ports)),
                        _ => None,
                    })
                    .flatten()
                    .collect::<Vec<_>>()
            } else {
                placed_cable_routes(&source, &chain, &cable, &BTreeSet::new())?
                    .connectors
                    .into_iter()
                    .filter_map(|connector| connector.bind_port)
                    .collect()
            };
            for port in ports {
                if port == prefix || (rest.is_empty() && port.starts_with(&owner_prefix)) {
                    found.entry(port).or_default().push(cable.clone());
                }
            }
        }
        for cables in found.values_mut() {
            cables.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            cables.dedup();
        }
        Ok(found)
    }

    /// Unordered rows owned by one placement, including its effective overrides.
    /// Historical sequence ranks order the complete design and cannot index a local slice.
    pub fn rows_owned_at(&self, at: &Placement, table: Table) -> Result<Vec<serde_json::Value>> {
        Ok(self
            .entries_owned_at(at, table)?
            .into_iter()
            .map(|(_, row)| row)
            .collect())
    }

    /// Absolute keys and overridden values for the records owned by this placement.
    pub fn entries_owned_at(
        &self,
        at: &Placement,
        table: Table,
    ) -> Result<Vec<(Option<String>, serde_json::Value)>> {
        let mut slice = Self::slice_from_model(
            self.model(),
            at,
            &[],
            &|index, last, candidate| index == last && candidate == table,
            &|_, _| true,
            &|_| false,
        )?;
        slice.orders.remove(&table);
        crate::normalize::table_rows(&slice, table)
    }

    /// Read only the physical hierarchy owners and their ancestors in cell order.
    /// The shared ordering routine applies sibling pins and the archived rank table.
    pub fn ordered_graph_hierarchy(&self) -> Result<Vec<fabric_model::GraphHierarchyNodeDef>> {
        self.ordered_hierarchy_rows(Table::GraphHierarchy)
    }

    /// Read the hierarchy declared by the internal topology with its effective order.
    pub fn ordered_topology_hierarchy(&self) -> Result<Vec<fabric_model::GraphHierarchyNodeDef>> {
        self.ordered_hierarchy_rows(Table::TopoHierarchy)
    }

    fn ordered_hierarchy_rows(
        &self,
        table: Table,
    ) -> Result<Vec<fabric_model::GraphHierarchyNodeDef>> {
        let model = self.model();
        let racks = crate::build::rack_hierarchy::RackHierarchy::verified(self.stored())?;
        if !model.placements.is_empty() {
            // These archives store the owner offsets used by their rank tables explicitly.
            return crate::normalize::ordered_hierarchy_rows(model, table);
        }
        let families: BTreeSet<_> = model
            .rows
            .keys()
            .filter(|key| key.table == table)
            .map(|key| self.base(key.term))
            .collect();
        let mut owners = Vec::new();
        for family in families {
            if family == model.root {
                continue;
            }
            let mut rank = 0;
            while let Some(path) = model.family_path_at(family, rank)? {
                owners.push(self.placement(&path)?.chain);
                rank += 1;
            }
        }
        if let Some(racks) = racks {
            for rank in 0..racks.len() {
                owners.push(self.placement(&racks.at(rank)?.path)?.chain);
            }
        }
        owners.sort_by(|a, b| {
            a.iter()
                .map(|cell| cell.index)
                .cmp(b.iter().map(|cell| cell.index))
        });
        let hierarchy = Self::slice_from_model(
            model,
            &self.placement("")?,
            &owners,
            &|_, _, candidate| candidate == table,
            &|_, _| true,
            &|name| name == crate::build::hierarchy_order::FACT,
        )?;
        crate::normalize::ordered_hierarchy_rows(&hierarchy, table)
    }

    /// The auxiliary switch role at an absolute device path, including overrides on its chain.
    pub fn auxiliary_switch_kind_at(
        &self,
        path: &str,
    ) -> Result<Option<fabric_model::schema::NodeKind>> {
        self.typed_role_at(path, Table::AuxiliarySwitchKinds)
    }

    /// Read the topology role assigned to this physical hierarchy node.
    pub fn topology_scope_role_at(
        &self,
        path: &str,
    ) -> Result<Option<fabric_model::topology_scope::TopologyScopeRole>> {
        self.typed_role_at(path, Table::TopologyScopes)
    }

    fn typed_role_at<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        table: Table,
    ) -> Result<Option<T>> {
        if !self.model().present.contains(&table) {
            return Ok(None);
        }
        let (chain, _) = self.chain_of(path);
        let address = chain
            .iter()
            .map(|link| link.local.as_str())
            .collect::<Vec<_>>()
            .join("/");
        let slice = Self::slice_from_model(
            self.model(),
            &self.placement(&address)?,
            &[],
            &|_, _, candidate| candidate == table,
            &|_, _| true,
            &|_| false,
        )?;
        let mut role = None;
        for (key, value) in crate::normalize::table_rows(&slice, table)? {
            if key.as_deref() == Some(path) {
                anyhow::ensure!(role.is_none(), "duplicate {} for '{path}'", table.name());
                role = Some(serde_json::from_value(value)?);
            }
        }
        Ok(role)
    }

    /// Add panel-face cable failures from the normalized model to the historical graph's hierarchy.
    pub fn historical_scope(
        &self,
        graph: &fabric_graph::FabricGraph,
        panel_names: &[String],
        path: &str,
    ) -> Result<fabric_graph::scope_failure::ScopeFailure> {
        let wires = crate::build::routes::PanelWires::new(self.model());
        let names: Vec<_> = panel_names.iter().map(String::as_str).collect();
        let mut attached = BTreeSet::new();
        for &name in &names {
            if fabric_graph::scope_failure::at_or_below(name, path.trim_end_matches('/')) {
                attached.extend(wires.panel_face_cables(name)?);
            }
        }
        Ok(graph.fail_scope_with_panel_faces(path, Some(&names), attached)?)
    }

    /// Panel identities declared by this placement, with its own row overrides applied.
    pub fn panel_ids_at(&self, at: &Placement) -> Result<Vec<String>> {
        self.rows_owned_at(at, Table::Panels)?
            .into_iter()
            .map(|row| {
                row["id"]
                    .as_str()
                    .map(str::to_owned)
                    .context("a panel row has no id")
            })
            .collect()
    }

    /// The ids of the connectors that end on the faces of the panel `panel` (`{panel}.p{i}.front`
    /// and `.back`), from the cable rows of the terms above it, which is where a cable that ends
    /// on the panel is held.
    pub fn panel_face_ids(&self, panel: &str) -> Result<BTreeSet<String>> {
        Ok(self.panel_face_cables(panel)?.into_keys().collect())
    }

    /// The faces of the panel `panel` a connector ends on, each with the cables that end on it
    /// (the cable held by a term above the panel, in natural order).
    pub fn panel_face_cables(&self, panel: &str) -> Result<BTreeMap<String, Vec<String>>> {
        let (chain, _) = self.chain_of(panel);
        let mut address = String::new();
        let mut levels = vec![(String::new(), self.model().root)];
        for link in &chain {
            if !address.is_empty() {
                address.push('/');
            }
            address.push_str(&link.local);
            levels.push((address.clone(), link.term));
        }
        let wanted = format!("{panel}.p");
        let mut faces: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (address, term) in levels {
            let start = RowKey {
                term,
                table: Table::Cables,
                key: String::new(),
            };
            let cells: Vec<String> = self
                .model()
                .rows
                .range(start..)
                .take_while(|(k, _)| k.term == term && k.table == Table::Cables)
                .map(|(k, _)| k.key.clone())
                .collect();
            for local in cells {
                let cable = if address.is_empty() {
                    local
                } else {
                    format!("{address}/{local}")
                };
                for connector in &self.cable_routes(&cable)?.connectors {
                    let id = connector.id.to_string();
                    if id.starts_with(&wanted) && (id.ends_with(".front") || id.ends_with(".back"))
                    {
                        let list = faces.entry(id).or_default();
                        if !list.contains(&cable) {
                            list.push(cable.clone());
                        }
                    }
                }
            }
        }
        Ok(faces)
    }

    /// The frame row `key` of the placement term `term` in context `context`, with the context's
    /// overrides applied.
    fn frame_row(
        &self,
        term: TermKey,
        context: u32,
        key: &str,
    ) -> Result<Option<crate::placement_frame::Frame>> {
        let row = RowKey {
            term,
            table: Table::PlacementFrames,
            key: key.to_owned(),
        };
        let Some(value) = self.model().rows.get(&row) else {
            return Ok(None);
        };
        let mut value = value.clone();
        for o in self.model().context_overrides.iter().filter(|o| {
            o.term == term
                && o.context == context
                && o.table == Table::PlacementFrames
                && o.key == key
        }) {
            if let Some(slot) = value.pointer_mut(&o.pointer) {
                *slot = o.value.clone();
            }
        }
        Ok(Some(crate::normalize::frame_of_value(&value)?))
    }

    /// The pose the frames of the design give the placement at `address`, by the rule the flat
    /// expansion applies (`verilog_placement::absolute_frames_of`): the pose of a cell is the pose
    /// of the nearest ancestor-or-self of the block that authored its frame that has a frame of its
    /// own, then the frame. A placement with no frame above it or at it is at the origin. Work is
    /// the frame rows of the placements on the chain (depth squared lookups), never the placements.
    pub fn pose_at(&self, address: &str) -> Result<crate::placement_frame::Pose> {
        self.pose_and_authorship_at(address).map(|(pose, _)| pose)
    }

    fn pose_and_authorship_at(
        &self,
        address: &str,
    ) -> Result<(crate::placement_frame::Pose, bool)> {
        use crate::placement_frame::Pose;
        let at = self.placement(address)?;
        // The placements on the way, root first: (term, context, absolute path).
        let mut nodes = vec![(self.model().root, 0u32, String::new())];
        let mut path = String::new();
        for link in &at.chain {
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(&link.local);
            nodes.push((link.term, link.context, path.clone()));
        }
        let mut memo: Vec<Option<(Pose, bool)>> = vec![None; nodes.len()];
        // The pose of node `i`: its own frame if some block above authored one, else that of the
        // nearest placement above it that has one.
        fn pose_of(
            records: &ScopedRecords,
            nodes: &[(TermKey, u32, String)],
            memo: &mut Vec<Option<(Pose, bool)>>,
            i: usize,
        ) -> Result<(Pose, bool)> {
            if let Some(done) = memo[i] {
                return Ok(done);
            }
            let mut x = i;
            let pose = loop {
                if x == 0 {
                    break (Pose::ROOT, false);
                }
                let target = &nodes[x].2;
                let mut found = None;
                for (j, (term, context, scope)) in nodes[..x].iter().enumerate() {
                    let key = if scope.is_empty() {
                        target.clone()
                    } else {
                        let rest = target
                            .strip_prefix(scope.as_str())
                            .and_then(|r| r.strip_prefix('/'))
                            .unwrap_or_default();
                        format!("{}/{rest}", fabric_model::normalized::REL)
                    };
                    if let Some(frame) = records.frame_row(*term, *context, &key)? {
                        found = Some((j, frame));
                        break;
                    }
                }
                if let Some((j, frame)) = found {
                    let (origin, _) = pose_of(records, nodes, memo, j)?;
                    break (origin.then(frame)?, x == i);
                }
                x -= 1;
            };
            memo[i] = Some(pose);
            Ok(pose)
        }
        pose_of(self, &nodes, &mut memo, nodes.len() - 1)
    }

    /// Check a public cable address against the typed rows that may own it.
    pub fn has_cable_at(&self, address: &str) -> bool {
        let (chain, _) = self.chain_of(address);
        let has = |term, key: &str| {
            !key.is_empty()
                && self.model().rows.contains_key(&RowKey {
                    term,
                    table: Table::Cables,
                    key: key.to_owned(),
                })
        };
        let mut term = self.model().root;
        let mut local = address;
        for link in chain {
            if has(term, local) {
                return true;
            }
            let Some(next) = local
                .strip_prefix(&link.local)
                .and_then(|tail| tail.strip_prefix('/'))
            else {
                return false;
            };
            local = next;
            term = link.term;
        }
        has(term, local)
    }

    /// The paths of the cables the placement's own rows hold (a cable between two scopes is held
    /// by the nearest common ancestor placement), in natural path order: the cells of its term's
    /// `Cables` rows. O(own rows).
    pub fn cable_paths_in(&self, at: &Placement) -> Vec<String> {
        let start = RowKey {
            term: at.term,
            table: Table::Cables,
            key: String::new(),
        };
        let mut paths: Vec<String> = self
            .model()
            .rows
            .range(start..)
            .take_while(|(k, _)| k.term == at.term && k.table == Table::Cables)
            .map(|(k, _)| {
                if at.address.is_empty() {
                    k.key.clone()
                } else {
                    format!("{}/{}", at.address, k.key)
                }
            })
            .collect();
        paths.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
        paths
    }

    /// The records of the cables the placement holds ([`cable_paths_in`](Self::cable_paths_in)),
    /// each built by [`cable_record`](Self::cable_record): connectors (in `routes`), cable and
    /// strands. O(own rows).
    pub fn cables_in(
        &self,
        at: &Placement,
        defaults: MaterializeDefaults,
    ) -> Result<Vec<CableRecord>> {
        // Decode each term's wiring once for the whole scope. A new
        // source per cable rebuilds the same Net/Face indexes for each row.
        let source = crate::build::routes::ModelSource::new(self.model(), self.model());
        self.cable_paths_in(at)
            .iter()
            .map(|path| self.cable_record_using(&source, path, defaults))
            .collect()
    }

    /// The two-ended cables and the complete multi-ended assembly rows owned
    /// by one concrete placement. Both use its shared decoded route source.
    pub fn cable_inventory_at(
        &self,
        at: &Placement,
        defaults: MaterializeDefaults,
    ) -> Result<CableInventory> {
        let source = crate::build::routes::ModelSource::new(self.model(), self.model());
        let mut inventory = CableInventory::default();
        for path in self.cable_paths_in(at) {
            if let Some(record) = self.cable_assembly_using(&source, &path)? {
                inventory.assemblies.push(record.assembly);
            } else {
                inventory
                    .cables
                    .push(self.cable_record_using(&source, &path, defaults)?);
            }
        }
        Ok(inventory)
    }

    /// The cables one placement of context `context` of the base term `term` holds, in the
    /// term's own frame: the records of its first placement, with the prefix to replace by an
    /// address (as [`term_records`](Self::term_records)).
    pub fn term_cables(
        &self,
        term: TermKey,
        context: u32,
        defaults: MaterializeDefaults,
    ) -> Result<(String, Vec<CableRecord>)> {
        let prefix = self
            .representative(term, context)
            .with_context(|| format!("context {context} of term {} is placed nowhere", term.0))?;
        let at = self.placement(&prefix)?;
        Ok((prefix, self.cables_in(&at, defaults)?))
    }

    /// How many cables the placement's own rows hold.
    pub fn own_cable_count(&self, term: TermKey) -> u128 {
        let start = RowKey {
            term,
            table: Table::Cables,
            key: String::new(),
        };
        self.model()
            .rows
            .range(start..)
            .take_while(|(k, _)| k.term == term && k.table == Table::Cables)
            .count() as u128
    }
}

/// A term's own part records, in the term's own frame, with the address they were read at.
#[derive(Debug, Clone)]
pub struct TermRecords {
    /// The representative placement the records were read at: every path begins with it, and a
    /// reader composes by replacing it with the address of a placement.
    pub prefix: String,
    pub view: MaterializedView,
}

/// A run of cells of one child term with one rotation and a constant step between their offsets:
/// the cells `template` with `{}` replaced by `first_index .. first_index + count`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameRun {
    pub child: TermKey,
    /// The selected context of this child term for every member.
    pub context: u32,
    /// Every member is itself targeted by a placement frame.
    pub authored: bool,
    /// The spelling of the first cell.
    pub first: String,
    /// The spelling with the index replaced by `{}` (the whole name for a cell with no index).
    pub template: String,
    pub first_index: Option<u64>,
    pub count: u128,
    /// The offset of the first cell, in whole millimetres, in the frame of the term.
    pub offset_mm: [i64; 3],
    /// The offset added at each next cell of the run.
    pub step_mm: [i64; 3],
    /// Where the last cell of the run so far sits (the next step is measured from it).
    pub last_offset_mm: [i64; 3],
    pub rotation_udeg: i64,
    pub axes: Option<crate::placement_frame::Axes>,
}

/// The spelling of a cell with its first `[n]` index replaced by `[{}]`, and that index.
pub fn indexed(name: &str) -> (String, Option<u64>) {
    if let (Some(open), Some(close)) = (name.find('['), name.find(']')) {
        if open < close {
            if let Ok(index) = name[open + 1..close].parse::<u64>() {
                return (
                    format!("{}[{{}}]{}", &name[..open], &name[close + 1..]),
                    Some(index),
                );
            }
        }
    }
    (name.to_owned(), None)
}

fn push_frame_run(
    runs: &mut Vec<FrameRun>,
    name: &str,
    child: TermKey,
    context: u32,
    frame: crate::placement_frame::Frame,
    authored: bool,
) {
    let (template, index) = indexed(name);
    if let (Some(last), Some(index)) = (runs.last_mut(), index) {
        let next = last.first_index.map(|first| first + last.count as u64);
        let step = [
            frame.offset_mm[0] - last.last_offset_mm[0],
            frame.offset_mm[1] - last.last_offset_mm[1],
            frame.offset_mm[2] - last.last_offset_mm[2],
        ];
        let steady = last.count == 1 || step == last.step_mm;
        if last.template == template
            && last.child == child
            && next == Some(index)
            && last.context == context
            && last.authored == authored
            && last.rotation_udeg == frame.rotation_udeg
            && last.axes == frame.axes
            && steady
        {
            last.step_mm = step;
            last.last_offset_mm = frame.offset_mm;
            last.count += 1;
            return;
        }
    }
    runs.push(FrameRun {
        child,
        context,
        authored,
        first: name.to_owned(),
        template,
        first_index: index,
        count: 1,
        offset_mm: frame.offset_mm,
        step_mm: [0; 3],
        last_offset_mm: frame.offset_mm,
        rotation_udeg: frame.rotation_udeg,
        axes: frame.axes,
    });
}

/// A placed harness and its checked active lane pairs.
pub struct AssemblyRecord {
    pub assembly: fabric_model::cable_assembly::CableAssemblyDef,
    pub legs: Vec<fabric_model::cable_assembly::AssemblyLeg>,
}

/// The physical cable inventory of one scope, with its exact assembly rows.
#[derive(Default)]
pub struct CableInventory {
    pub cables: Vec<CableRecord>,
    pub assemblies: Vec<fabric_model::cable_assembly::CableAssemblyDef>,
}

/// The record of one cable of a term model.
pub struct CableRecord {
    pub cable: fabric_model::materialized::MvCable,
    pub strands: Vec<fabric_model::materialized::MvStrand>,
    pub routes: crate::build::routes::Routes,
}

#[cfg(test)]
mod local_part_tests {
    use super::*;
    use fabric_model::normalized::{Cell, ChangeKind, ContextOverride, Order, Term};
    use fabric_model::schema::NodeKind;
    use fabric_model::variants::{assign_ordinals, CellRun, ContextEdge, Variant, VariantTable};
    use fabric_model::{GraphHierarchyIndex, GraphHierarchyNodeDef};
    use serde_json::json;
    use std::sync::Arc;

    fn two_racks() -> Model {
        let root = TermKey(0);
        let rack = TermKey(1);
        let names = ["rack[0]", "rack[1]"];
        let tables = [Table::GraphHierarchy, Table::TopoHierarchy];
        let node = |local_id: &str, path: &str, parent: Option<&str>, kind| {
            serde_json::to_value(GraphHierarchyNodeDef {
                local_id: local_id.into(),
                path: path.into(),
                parent_path: parent.map(str::to_owned),
                kind,
                logical_plane_ordinal: None,
                sibling_order: 0,
                traversal_order: 0,
            })
            .unwrap()
        };
        let mut rows = BTreeMap::new();
        for table in tables {
            for (ordinal, name) in names.iter().enumerate() {
                rows.insert(
                    RowKey {
                        term: root,
                        table,
                        key: ordinal.to_string(),
                    },
                    node(name, name, None, NodeKind::Rack),
                );
            }
            rows.insert(
                RowKey {
                    term: rack,
                    table,
                    key: "0".into(),
                },
                node("compute", "\u{1}/compute", Some("\u{1}"), NodeKind::Compute),
            );
        }
        let mut rack_contexts = (0..2)
            .map(|index| {
                Variant::new(
                    rack.0,
                    vec![format!("context {index}")],
                    1,
                    vec![index],
                    vec![ContextEdge {
                        parent_term: root.0,
                        parent_context: 0,
                        cells: CellRun {
                            start: index,
                            end: index + 1,
                        },
                    }],
                )
            })
            .collect();
        assign_ordinals(&mut rack_contexts);
        Model {
            terms: [(root, "root"), (rack, "rack")]
                .into_iter()
                .map(|(term, label)| {
                    (
                        term,
                        Term {
                            label: label.into(),
                            variant_of: None,
                            reason: None,
                        },
                    )
                })
                .collect(),
            placements: Vec::new(),
            placement_counts: [(root, 1), (rack, 2)].into(),
            variant_contexts: [(root, vec![0]), (rack, vec![0, 1])].into(),
            contexts: VariantTable {
                terms: vec![
                    vec![Variant::new(root.0, Vec::new(), 1, Vec::new(), Vec::new())],
                    rack_contexts,
                ],
            },
            context_overrides: Vec::new(),
            rows,
            cells: [(
                root,
                names
                    .into_iter()
                    .map(|name| Cell {
                        name: name.into(),
                        child: rack,
                        specification: None,
                        original_module: "rack".into(),
                        source: String::new(),
                    })
                    .collect(),
            )]
            .into(),
            placement_overrides: Vec::new(),
            root,
            root_facts: crate::normalize::flat_root_facts(&FabricDef::new("two-racks")).unwrap(),
            present: tables.into_iter().chain([Table::TopoInstances]).collect(),
            orders: tables
                .into_iter()
                .map(|table| (table, Order::Traversal))
                .collect(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        }
    }

    #[test]
    fn typed_ancestry_matches_both_placements_and_preserves_context_damage() {
        let model = two_racks();
        let make = |model| ScopedRecords::new(Arc::new(StoredModel::new(model).unwrap())).unwrap();
        let original = make(model.clone());
        let mut reader = original.local_part_reader();
        assert!(reader.hierarchy.is_some());
        for address in ["rack[0]", "rack[1]", "rack[0]"] {
            let at = original.placement(address).unwrap();
            let shared = reader.read(&at).unwrap();
            let expected = original.parts_fabric(&at, false).unwrap();
            crate::normalize::same(&shared, &expected).unwrap();
            let wanted = format!("{address}/compute");
            let hierarchy = GraphHierarchyIndex::build(&shared.graph_hierarchy).unwrap();
            assert_eq!(
                hierarchy.node(&wanted).unwrap().parent_path.as_deref(),
                Some(address)
            );
            shared.validate_internal_topology().unwrap();
        }

        let mut damaged = model;
        damaged.context_overrides.push(ContextOverride {
            term: TermKey(1),
            context: 1,
            table: Table::TopoHierarchy,
            key: "0".into(),
            pointer: "/parent_path".into(),
            kind: ChangeKind::Scope,
            value: json!("missing rack"),
        });
        let damaged = make(damaged);
        let first = damaged.placement("rack[0]").unwrap();
        let second = damaged.placement("rack[1]").unwrap();
        assert_eq!((first.context, second.context), (0, 1));
        let mut reader = damaged.local_part_reader();
        reader
            .read(&first)
            .unwrap()
            .validate_internal_topology()
            .unwrap();
        let affected = reader.read(&second).unwrap();
        crate::normalize::same(&affected, &damaged.parts_fabric(&second, false).unwrap()).unwrap();
        let error = affected.validate_internal_topology().unwrap_err();
        assert!(
            error.contains("references unknown explicit parent 'missing rack'"),
            "{error}"
        );

        // Bypassing the context guard would read the undecorated shared row
        // and incorrectly accept this placement.
        let mut unchecked = crate::normalize::ScopedHierarchy::default();
        damaged
            .parts_fabric_with(&second, false, Some(&mut unchecked))
            .unwrap()
            .validate_internal_topology()
            .unwrap();
    }
}
