//! Normalized rows (RT-ARCH-814 step 4a): the flat `FabricDef` regrouped by block term.
//!
//! A [`Model`] holds every record once per *term* (a block type, or a variant of one) and once per
//! *local key*, with the placement path prefix stripped. Where the placements of one term differ,
//! the difference is either a [`PlacementOverride`] (positions, rack U, scope and cable names that
//! no analysis reads from the body), or the placement is its own variant term with the reason
//! recorded. Flat counters (`sibling_order`, `traversal_order`) are never stored.
//!
//! The term key type is generic. The producer in `fabric-engine` interns block-tree types as
//! [`TermKey`]; aspect or constraint-scoped term keys can replace it without touching the rows.
//!
//! Row payloads are JSON values of the flat record with every hierarchy path under the owning
//! placement replaced by [`REL`] plus the remainder, so a payload never holds an absolute path of
//! its own placement. Reading the model back is the job of `fabric-engine::normalize::expand`.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Marker that starts a string made relative to the owning placement: `REL` + tail replaces
/// `<owner path>` + tail. Strings holding it are rejected on input, so the encoding is invertible.
pub const REL: char = '\u{1}';

/// An opaque interned term id supplied by the producer. Nothing in the rows depends on what it
/// names; the model only needs it to be ordered and copyable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TermKey(pub u32);

/// The row-table families of the design (section 7 of RT-ARCH-814).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RowClass {
    /// Leaf components, racks, panels and the facts that are functions of one part.
    Part,
    /// Internal links and the logical-forwarding rows of a term.
    Link,
    /// Cable routes, connectors and assemblies, owned by the deepest term holding every end.
    Route,
    /// Domains, scopes and hierarchy nodes declared by a term.
    Scope,
}

/// How the records of one `FabricDef` field are addressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A list. The local key is the ordinal among the owner's rows of this table.
    Seq,
    /// A map keyed by hierarchy path. The local key is the relative key.
    Keyed,
    /// A map keyed by a name (a domain). The local key is the ordinal; the name is a value.
    Named,
}

/// How the flat order of a table is recovered at expansion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Order {
    /// Sorted by the row's first identity string, then by its serialized form.
    Sorted,
    /// Depth first through the placements (hierarchy tables): a row, then its own subtree.
    Traversal,
    /// Not recoverable from the rows: each row stores its flat rank.
    Stored,
    /// Derived by a rule over the rows, not by sorting: the construction order of the flat
    /// lowering (cable instance paths in string order, then composed passive paths by start).
    /// `fabric-engine::build::routes::expand_routes` applies it; nothing stores a rank
    /// (RT-ARCH-814 step 4b.5b-1).
    Construction,
}

macro_rules! tables {
    ($( $variant:ident => ($name:literal, $class:ident, $shape:ident) ),+ $(,)?) => {
        /// One normalized table: one collection of the flat model.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Table { $($variant),+ }
        impl Table {
            /// Every table, in expansion order.
            pub const ALL: &'static [Table] = &[$(Table::$variant),+];
            /// The `FabricDef` field (or `internal_topology.` sub-field) the table holds.
            pub fn name(self) -> &'static str { match self { $(Table::$variant => $name),+ } }
            pub fn class(self) -> RowClass { match self { $(Table::$variant => RowClass::$class),+ } }
            pub fn shape(self) -> Shape { match self { $(Table::$variant => Shape::$shape),+ } }
        }
    };
}

tables! {
    Switches => ("switches", Part, Seq),
    Computes => ("computes", Part, Seq),
    Racks => ("racks", Part, Seq),
    RackEquipment => ("rack_equipment", Part, Seq),
    Panels => ("panels", Part, Seq),
    Transceivers => ("transceivers", Part, Seq),
    DeviceHardwareFacts => ("device_hardware_facts", Part, Keyed),
    ComponentStandIns => ("component_stand_ins", Part, Keyed),
    ComponentOmissions => ("component_omissions", Part, Keyed),
    DeviceGeometry => ("device_geometry", Part, Keyed),
    PortFaces => ("port_faces", Part, Keyed),
    PortFaceplateLabels => ("port_faceplate_labels", Part, Keyed),
    RackFaceGeometry => ("rack_face_geometry", Part, Keyed),
    AuxiliarySwitchKinds => ("auxiliary_switch_kinds", Part, Keyed),
    HierarchyNodeKinds => ("hierarchy_node_kinds", Part, Keyed),
    DeviceRackPlacements => ("device_rack_placements", Part, Keyed),
    RackElevationAbsences => ("rack_elevation_absences", Part, Keyed),
    PowerNetwork => ("power_network", Link, Keyed),
    GraphHierarchy => ("graph_hierarchy", Scope, Seq),
    TopologyScopes => ("topology_scopes", Scope, Keyed),
    DedicatedLeafRowOrdinals => ("dedicated_leaf_row_ordinals", Scope, Keyed),
    RequiredReachabilityDomains => ("required_reachability_domains", Scope, Named),
    Connections => ("connections", Route, Seq),
    Connectors => ("connectors", Route, Seq),
    Bundles => ("bundles", Route, Seq),
    CableAssemblies => ("cable_assemblies", Route, Seq),
    EndFaces => ("end_faces", Route, Seq),
    BinaryCablePositionMaps => ("binary_cable_position_maps", Route, Keyed),
    TopoDeviceForwarding => ("internal_topology.device_forwarding", Link, Seq),
    TopoLogicalLinks => ("internal_topology.logical_links", Link, Seq),
    TopoRequiredNvlinkPorts => ("internal_topology.required_nvlink_ports", Link, Seq),
    TopoInstances => ("internal_topology.instances", Part, Seq),
    TopoFabricLinks => ("internal_topology.fabric_links", Link, Seq),
    TopoFabricServiceLinks => ("internal_topology.fabric.links", Link, Seq),
    TopoFabricServiceResources => ("internal_topology.fabric.resources", Link, Seq),
    TopoFabricServiceTransits => ("internal_topology.fabric.transits", Link, Seq),
    TopoHierarchy => ("internal_topology.hierarchy", Scope, Seq),
    // Not a field of the flat model: the relative transforms of the placement (RT-ARCH-814 step
    // 4b.3b). A row belongs to the term of the block that authored the position; its key is the
    // target's path relative to that block and its value is `{"offset_mm": [x, y, z]}` plus
    // `"rotation_udeg"` (integer micro-degrees about the vertical axis) when the frame turns. A rack
    // row covered by a frame carries no `position_3d` and no `rotation_udeg`, and its face geometry
    // holds the row's own facing: expansion derives them from the frames.
    PlacementFrames => ("placement_frames", Part, Keyed),
    // Not fields of the flat model: the route tables of the term track as segments (RT-ARCH-814
    // step 4b.5b-1). The term-track model holds these five and no flat route rows; the flat route
    // collections are derived from them by `fabric-engine::build::routes::expand_routes`. Each is
    // keyed by block type (term), like the facts they come from.
    //   CableTypes: a cable type (connector, positions, lengths, lane map, binary map, harness).
    //   Cables: the cable cells of a term, key the cell's local name; per end face and lane the end.
    //   PassiveMaps: the lane continuity of a panel type.
    //   Faces: per terminal of a device, panel or cable-endable part type, its lane face and
    //   connector.
    //   Nets: the net bundles of a term (ends, stubs), its export aliases and its part kind.
    CableTypes => ("cable_types", Part, Keyed),
    Cables => ("cables", Route, Keyed),
    PassiveMaps => ("passive_maps", Part, Keyed),
    Faces => ("faces", Part, Keyed),
    Nets => ("nets", Route, Keyed),
    // Not a field of the flat model: the power facts of a part type (RT-ARCH-814 step 4b.5d). One
    // row per type that has a power terminal (or is a conductor that carries power), key empty,
    // value a `PowerPart` with every terminal's `exports`, `meets` and `boundary` unset. The flat
    // `power_network` is derived from these rows and the wiring by
    // `fabric-engine::build::power::expand_power`.
    PowerParts => ("power_parts", Part, Keyed),
    // Not a field of the flat model: the declarations of reachability domains (RT-ARCH-814 step
    // 4b.6-1b). One row per `Decl` of a term, key the declaration's name: its own terminals
    // relative to the block, the declarations it includes as (relative scope, child name), whether
    // it is a claim at all, some or none of the term's placements, and its clauses. A domain of
    // the root constraint set or of a cell scope is a row of the root term keyed `listed:<key>`
    // that holds its members (authored pins). The flat `required_reachability_domains` is derived
    // from these rows by `fabric-engine::build::domains::expand_domains`; `normalize` keeps the
    // flat rows of that table, as for the route tables.
    DomainDecls => ("domain_decls", Scope, Keyed),
    // Not a field of the flat model: the reference designators of the parts a term holds
    // (RT-ARCH-1019). One row per designated part of the term (or of a variant of it, so a
    // designator that differs by placement is a variant, never a listing), key the part's path
    // relative to the term, value `{"designator": "U1", "board": ...}`: `board` is the path,
    // relative to the term, of the nearest ancestor of the part whose kind scopes designators
    // (`""` when that is the term itself), or null when no such ancestor lies within the term
    // (the board is then above the term, a fact of the placing context). The flat build's
    // uniqueness rule (one designator once per board) is checked from these rows.
    ReferenceDesignators => ("reference_designators", Part, Keyed),
}

impl Table {
    /// The two hierarchy tables, whose rows are ordered by walking the placements.
    pub fn is_hierarchy(self) -> bool {
        matches!(self, Table::GraphHierarchy | Table::TopoHierarchy)
    }

    /// The tables that are no field of the flat model: the term track holds them and expansion
    /// derives other tables from them.
    pub fn is_term_only(self) -> bool {
        matches!(
            self,
            Table::PlacementFrames
                | Table::CableTypes
                | Table::Cables
                | Table::PassiveMaps
                | Table::Faces
                | Table::Nets
                | Table::PowerParts
                | Table::DomainDecls
                | Table::ReferenceDesignators
        )
    }
}

/// What kind of placement-dependent content a difference is (the locality report's kinds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeKind {
    /// Position or a length derived from absolute positions.
    Position,
    /// Rack unit.
    RackU,
    /// Flat counter (`sibling_order`, `traversal_order`): dropped, recomputed at expansion.
    FlatCounter,
    /// Flat cable id (`cable_name`, `segment_cable_ids`, `mate_key`) that is not path-derived.
    CableId,
    /// Scope or domain name.
    Scope,
    /// A device `name`, which is its path below the nearest enclosing placement with `/` spelled
    /// `.`: it carries the family index of the placement. Dropped, recomputed at expansion.
    LocalName,
    /// None of the above: a test failure naming the field.
    Other,
}

impl ChangeKind {
    pub fn label(self) -> &'static str {
        match self {
            ChangeKind::Position => "position",
            ChangeKind::RackU => "rack_u",
            ChangeKind::FlatCounter => "flat_counter",
            ChangeKind::CableId => "cable_id",
            ChangeKind::Scope => "scope_name",
            ChangeKind::LocalName => "local_name",
            ChangeKind::Other => "other",
        }
    }

    /// The kind of a field of a row of `table`, when its value is placement-dependent by name.
    pub fn of_field(table: Table, field: &str) -> Option<ChangeKind> {
        match field {
            "position_3d" | "location" | "length_nm" | "length_m" => Some(ChangeKind::Position),
            "start_u" => Some(ChangeKind::RackU),
            "sibling_order" | "traversal_order" => Some(ChangeKind::FlatCounter),
            "cable_name" | "segment_cable_ids" | "mate_key" | "authored_cable_id" => {
                Some(ChangeKind::CableId)
            }
            "name" if table.shape() == Shape::Named => Some(ChangeKind::Scope),
            _ => None,
        }
    }
}

/// A term: a block type, or a variant of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term<K> {
    /// The block-tree type (module and bindings) the term came from.
    pub label: String,
    /// The term this one is a variant of, and why it could not share its rows.
    pub variant_of: Option<K>,
    pub reason: Option<String>,
}

/// A cell of a term's body: a placement of a child term inside it (RT-ARCH-814 step 5a). The cells
/// of a term are in the order of its block type, which is the order the flat elaboration walks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell<K> {
    /// The canonical spelling of the cell below its parent (a generate scope has several segments).
    pub name: String,
    /// The term the cell places.
    pub child: K,
    pub specification: Option<String>,
    pub original_module: String,
    /// The per-term origin of the cell (`BlockCell::source`).
    pub source: String,
}

/// One placement of a term. Placements are in depth-first order; index 0 is the root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement<K> {
    pub parent: Option<usize>,
    /// The hierarchy path below the parent placement (empty for the root).
    pub local: String,
    pub term: K,
}

/// A checked route whose endpoints and cable path are already fixed by its
/// stored family and placing scope. Length is the exact authored segment sum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedRoutePoint {
    pub ends: [String; 2],
    pub cables: Vec<String>,
    pub length: crate::Length,
}

pub type CheckedRoutePoints = BTreeMap<String, Vec<CheckedRoutePoint>>;

/// The identity of a row: the owning term, the table, and the local key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowKey<K> {
    pub term: K,
    pub table: Table,
    pub key: String,
}

/// A placement-specific value for one leaf of one row, keyed by the placement's hierarchy path.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacementOverride {
    /// The placement's absolute hierarchy path.
    pub placement: String,
    pub table: Table,
    pub key: String,
    /// JSON pointer into the row value.
    pub pointer: String,
    pub kind: ChangeKind,
    pub value: Value,
}

/// A context-specific value for one leaf of one row (RT-ARCH-1009): the override of the placements
/// of context `context` of the term `term` (the group's term: the base or one of its variants;
/// `context` is an ordinal of the BASE term's contexts in [`Model::contexts`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ContextOverride<K> {
    pub term: K,
    pub context: u32,
    pub table: Table,
    pub key: String,
    /// JSON pointer into the row value.
    pub pointer: String,
    pub kind: ChangeKind,
    pub value: Value,
}

/// The normalized model.
#[derive(Debug, Clone, PartialEq)]
pub struct Model<K = TermKey> {
    pub terms: BTreeMap<K, Term<K>>,
    pub placements: Vec<Placement<K>>,
    /// How many times each term is placed, from the block tree alone. The per-term lowering
    /// (RT-ARCH-814 step 4b) fills this and leaves `placements` empty, because it never
    /// enumerates one placement per flat instance; the grouping producer leaves it empty.
    pub placement_counts: BTreeMap<K, u128>,
    /// The contexts (ordinals of the BASE term's contexts in [`Model::contexts`]) each variant term
    /// stands for, for a model that does not list one [`Placement`] per flat instance (the per-term
    /// lowering). The count of each variant is subtracted from its base term's `placement_counts`.
    /// A variant is never a list of placements. `normalize` leaves this empty: its `placements`
    /// list holds them.
    pub variant_contexts: BTreeMap<K, Vec<u32>>,
    /// The contexts of every term, by term index (see [`variants`]); empty for a model that lists
    /// its placements.
    pub contexts: crate::variants::VariantTable,
    /// The overrides of contexts (term track); `placement_overrides` is the listing form the
    /// grouping producer (`normalize`) makes.
    pub context_overrides: Vec<ContextOverride<K>>,
    pub rows: BTreeMap<RowKey<K>, Value>,
    /// The cells of each base term that has any, in cell order. The term-track lowering fills it
    /// (RT-ARCH-814 step 5a) so that structure queries and expansion need no block tree; a variant
    /// term has none of its own (its cells are those of `variant_of`). `normalize` leaves it empty.
    pub cells: BTreeMap<K, Vec<Cell<K>>>,
    /// Placement-keyed overrides: the listing form of the grouping producer only.
    pub placement_overrides: Vec<PlacementOverride>,
    pub root: K,
    /// Fields that belong to the root as a whole (name, facility, pathways, route policies, source
    /// origins, ...), stored verbatim by `FabricDef` field name.
    pub root_facts: BTreeMap<String, Value>,
    /// The tables the flat model serialized, including empty ones.
    pub present: BTreeSet<Table>,
    pub orders: BTreeMap<Table, Order>,
    /// Whether the flat model carried the derived `components` index (rebuilt at expansion).
    pub components_indexed: bool,
    /// The flat position of each row of a [`Order::Stored`] table, by (placement index, local key).
    /// Empty for every table the order of which the rows determine.
    pub ranks: BTreeMap<Table, Vec<(usize, String, u64)>>,
}

/// Counts of a model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelStats {
    pub terms: usize,
    pub variant_terms: usize,
    pub placements: usize,
    pub overrides: usize,
    pub rows: usize,
    pub rows_by_class: BTreeMap<&'static str, usize>,
    pub rows_by_table: BTreeMap<&'static str, usize>,
    /// Entries of the root facts held verbatim.
    pub root_entries: usize,
}

impl<K: Ord + Copy> Model<K> {
    /// Stored rows of this exact term and table in key order.
    pub fn rows_of(&self, term: K, table: Table) -> impl Iterator<Item = (&str, &Value)> {
        let start = RowKey {
            term,
            table,
            key: String::new(),
        };
        self.rows
            .range(start..)
            .take_while(move |(key, _)| key.term == term && key.table == table)
            .map(|(key, value)| (key.key.as_str(), value))
    }

    pub fn stats(&self) -> ModelStats {
        let mut stats = ModelStats {
            terms: self.terms.len(),
            variant_terms: self
                .terms
                .values()
                .filter(|t| t.variant_of.is_some())
                .count(),
            placements: if self.placements.is_empty() {
                usize::try_from(self.placement_counts.values().sum::<u128>()).unwrap_or(usize::MAX)
            } else {
                self.placements.len()
            },
            overrides: self.placement_overrides.len() + self.context_overrides.len(),
            rows: self.rows.len(),
            root_entries: self.root_facts.values().map(entries).sum(),
            ..ModelStats::default()
        };
        for key in self.rows.keys() {
            let class = match key.table.class() {
                RowClass::Part => "part",
                RowClass::Link => "link",
                RowClass::Route => "route",
                RowClass::Scope => "scope",
            };
            *stats.rows_by_class.entry(class).or_default() += 1;
            *stats.rows_by_table.entry(key.table.name()).or_default() += 1;
        }
        stats
    }

    /// The cells of a term; a variant term reads those of the term it is a variant of. Empty for
    /// a term with none.
    pub fn cells_of(&self, term: K) -> &[Cell<K>] {
        let base = match self.terms.get(&term).and_then(|t| t.variant_of) {
            Some(base) => base,
            None => term,
        };
        self.cells.get(&base).map_or(&[], Vec::as_slice)
    }

    /// Absolute hierarchy path of every placement.
    pub fn placement_paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = Vec::with_capacity(self.placements.len());
        for placement in &self.placements {
            let path = match placement.parent {
                None => String::new(),
                Some(parent) => join(&paths[parent], &placement.local),
            };
            paths.push(path);
        }
        paths
    }
}

impl Model<TermKey> {
    /// The placement chains (cell ordinal at each level from the root) of context `context` of the
    /// base term `base`, in depth-first order. Lists every placement of the context: for oracles
    /// and the flat view on minimal copies, never for a build.
    pub fn context_chains(&self, base: TermKey, context: u32) -> anyhow::Result<Vec<Vec<u32>>> {
        let weight = self.contexts.count(base.0, context)?;
        let mut chains = Vec::new();
        for n in 0..weight {
            chains.push(self.contexts.placement(base.0, context, n)?);
        }
        chains.sort();
        Ok(chains)
    }

    /// The absolute path of a placement chain of base terms.
    pub fn chain_path(&self, chain: &[u32]) -> anyhow::Result<String> {
        let mut term = self.root;
        let mut path = String::new();
        for &ordinal in chain {
            let cell = self
                .cells
                .get(&term)
                .and_then(|cells| cells.get(ordinal as usize))
                .ok_or_else(|| anyhow::anyhow!("a placement chain names a cell the model lacks"))?;
            path = join(&path, &cell.name);
            term = cell.child;
        }
        Ok(path)
    }

    fn base_of(&self, term: TermKey) -> TermKey {
        self.terms
            .get(&term)
            .and_then(|t| t.variant_of)
            .unwrap_or(term)
    }

    /// The variant term whose rows the placement at the absolute `path` holds, by following the
    /// path through the cells and the contexts; `None` where the base term's rows apply. The cost
    /// is the depth times the cells of a term, never the count of placements.
    pub fn variant_term_at(&self, path: &str) -> Option<TermKey> {
        if self.variant_contexts.is_empty() {
            return None;
        }
        let (mut term, mut context, mut rest) = (self.root, 0u32, path);
        while !rest.is_empty() {
            let (ordinal, cell) = self
                .cells
                .get(&term)?
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    rest == c.name
                        || (rest.starts_with(c.name.as_str())
                            && rest[c.name.len()..].starts_with('/'))
                })
                .max_by_key(|(_, c)| c.name.len())?;
            context = self
                .contexts
                .terms
                .get(cell.child.0 as usize)?
                .iter()
                .find(|v| {
                    v.edges.iter().any(|e| {
                        e.parent_term == term.0
                            && e.parent_context == context
                            && e.cells.start <= ordinal as u32
                            && (ordinal as u32) < e.cells.end
                    })
                })
                .map(|v| v.key.ordinal)?;
            rest = rest[cell.name.len()..].trim_start_matches('/');
            term = cell.child;
        }
        self.variant_in_context(term, context)
    }

    /// The term supplying the row overrides for a block in this placement context.
    pub fn variant_in_context(&self, base: TermKey, context: u32) -> Option<TermKey> {
        self.variant_contexts
            .iter()
            .find(|(variant, contexts)| {
                self.base_of(**variant) == base && contexts.contains(&context)
            })
            .map(|(variant, _)| *variant)
    }

    /// The natural-first path of each materialized variant, from its placement contexts.
    pub fn natural_first_variant_paths(&self) -> anyhow::Result<BTreeMap<TermKey, String>> {
        let targets = self
            .variant_contexts
            .iter()
            .flat_map(|(variant, contexts)| {
                let base = self.base_of(*variant);
                contexts.iter().map(move |&context| (base.0, context))
            });
        let firsts = first_natural_context_paths(&self.contexts, targets, |parent, ordinal| {
            self.cells
                .get(&TermKey(parent))
                .and_then(|cells| cells.get(ordinal as usize))
                .map(|cell| cell.name.as_str())
                .ok_or_else(|| {
                    anyhow::anyhow!("context names missing cell {ordinal} of term {parent}")
                })
        })?;
        let mut paths = BTreeMap::new();
        for (variant, contexts) in &self.variant_contexts {
            let base = self.base_of(*variant);
            if let Some(path) = contexts
                .iter()
                .map(|&ordinal| &firsts[&(base.0, ordinal)])
                .min_by(|a, b| crate::path_order::compare_paths(a, b))
            {
                paths.insert(*variant, path.clone());
            }
        }
        Ok(paths)
    }

    /// The first `limit` placements of a variant term in depth-first order, as absolute paths,
    /// rendered lazily from its contexts: the cost is `limit` and the depth, never the count.
    pub fn variant_first_paths(
        &self,
        variant: TermKey,
        limit: usize,
    ) -> anyhow::Result<Vec<String>> {
        let base = self.base_of(variant);
        let streams = self
            .variant_contexts
            .get(&variant)
            .into_iter()
            .flatten()
            .map(|&context| self.contexts.chains(base.0, context))
            .collect();
        crate::variants::merge_chains(streams)
            .take(limit)
            .map(|chain| self.chain_path(&chain))
            .collect()
    }

    /// The chain of cell ordinals (from the root) that the absolute `path` names, if it names one.
    pub fn chain_of_path(&self, path: &str) -> Option<Vec<u32>> {
        self.chain_of_path_from(self.root, path)
    }

    /// The chain of local cell ordinals for a canonical path relative to `term`.
    pub fn chain_of_path_from(&self, mut term: TermKey, mut rest: &str) -> Option<Vec<u32>> {
        let mut chain = Vec::new();
        while !rest.is_empty() {
            let (ordinal, cell) = self
                .cells
                .get(&term)?
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    rest == c.name
                        || (rest.starts_with(c.name.as_str())
                            && rest[c.name.len()..].starts_with('/'))
                })
                .max_by_key(|(_, c)| c.name.len())?;
            chain.push(ordinal as u32);
            rest = rest[cell.name.len()..].trim_start_matches('/');
            term = cell.child;
        }
        Some(chain)
    }

    /// The number of cells of the block term that the placement chain `chain` reaches.
    fn cells_below_chain(&self, chain: &[u32]) -> Option<u32> {
        let mut term = self.root;
        for &ordinal in chain {
            term = self.cells.get(&term)?.get(ordinal as usize)?.child;
        }
        Some(self.cells.get(&term).map_or(0, |c| c.len() as u32))
    }

    /// The context of the child term `child` at cell ordinal `cell` of `parent` in its context
    /// `parent_context`: the context whose edge from `(parent, parent_context)` holds the cell.
    /// `None` when the model keeps no such edge.
    pub fn child_context(
        &self,
        parent: TermKey,
        parent_context: u32,
        cell: u32,
        child: TermKey,
    ) -> Option<u32> {
        self.contexts
            .terms
            .get(child.0 as usize)?
            .iter()
            .find(|v| {
                v.edges.iter().any(|e| {
                    e.parent_term == parent.0
                        && e.parent_context == parent_context
                        && e.cells.start <= cell
                        && cell < e.cells.end
                })
            })
            .map(|v| v.key.ordinal)
    }

    /// The block term a placement chain reaches and the context of that term it is a placement of,
    /// for any placement (a variant's or not), by descending the contexts from the root: the cost
    /// is the depth times the cells of a term.
    pub fn context_of_chain(&self, chain: &[u32]) -> Option<(TermKey, u32)> {
        let (mut term, mut context) = (self.root, 0u32);
        for &ordinal in chain {
            let cell = self.cells.get(&term)?.get(ordinal as usize)?;
            context = self.child_context(term, context, ordinal, cell.child)?;
            term = cell.child;
        }
        Some((term, context))
    }

    /// How many placements the variant term stands for.
    pub fn variant_count(&self, variant: TermKey) -> u128 {
        self.placement_counts.get(&variant).copied().unwrap_or(0)
    }

    /// The index of the placement at `path` among the placements of the variant term in natural
    /// path order, or `None` when the path is no placement of it. No placement is listed: the cost
    /// is the depth times the cells of a term.
    pub fn variant_ordinal(&self, variant: TermKey, path: &str) -> anyhow::Result<Option<u128>> {
        let base = self.base_of(variant);
        let Some(contexts) = self.variant_contexts.get(&variant) else {
            return Ok(None);
        };
        let Some(chain) = self.chain_of_path(path) else {
            return Ok(None);
        };
        if !self.contexts.is_union_chain(base.0, contexts, &chain) {
            return Ok(None);
        }
        self.contexts
            .rank_in_union(base.0, contexts, &chain)
            .map(Some)
    }

    /// The placement of the variant term with index `n` in natural path order (the inverse of
    /// [`Model::variant_ordinal`]), or `None` past its count.
    pub fn variant_path_at(&self, variant: TermKey, n: u128) -> anyhow::Result<Option<String>> {
        let base = self.base_of(variant);
        let Some(contexts) = self.variant_contexts.get(&variant) else {
            return Ok(None);
        };
        let found = self
            .contexts
            .unrank_in_union(base.0, contexts, n, &|p| self.cells_below_chain(p))?;
        found.map(|chain| self.chain_path(&chain)).transpose()
    }

    /// The index of the placement at `path` among all the placements of the block term `base`
    /// (every context, variants included) in natural path order, or `None` when the path is no
    /// placement of it.
    pub fn family_ordinal(&self, base: TermKey, path: &str) -> anyhow::Result<Option<u128>> {
        let contexts = self.family_contexts(base);
        let Some(chain) = self.chain_of_path(path) else {
            return Ok(None);
        };
        if !self.contexts.is_union_chain(base.0, &contexts, &chain) {
            return Ok(None);
        }
        self.contexts
            .rank_in_union(base.0, &contexts, &chain)
            .map(Some)
    }

    /// The placement of the block term `base` with index `n` among all its placements in natural
    /// path order (the inverse of [`Model::family_ordinal`]).
    pub fn family_path_at(&self, base: TermKey, n: u128) -> anyhow::Result<Option<String>> {
        let contexts = self.family_contexts(base);
        let found = self
            .contexts
            .unrank_in_union(base.0, &contexts, n, &|p| self.cells_below_chain(p))?;
        found.map(|chain| self.chain_path(&chain)).transpose()
    }

    /// The contexts of the block term `base` that are a variant term's (their placements are the
    /// variant placements of the family).
    fn variant_family_contexts(&self, base: TermKey) -> Vec<u32> {
        let mut contexts: Vec<u32> = self
            .variant_contexts
            .iter()
            .filter(|(variant, _)| self.base_of(**variant) == base)
            .flat_map(|(_, contexts)| contexts.iter().copied())
            .collect();
        contexts.sort_unstable();
        contexts.dedup();
        contexts
    }

    /// How many placements of the block term `base` that are a variant term's come before the
    /// placement (or the position) at `path` in natural path order. By counting, no listing.
    pub fn variant_rank_before(&self, base: TermKey, path: &str) -> anyhow::Result<u128> {
        let contexts = self.variant_family_contexts(base);
        let Some(chain) = self.chain_of_path(path) else {
            return Ok(0);
        };
        self.contexts.rank_in_union(base.0, &contexts, &chain)
    }

    /// The path of the placement of the block term `base` with index `n` among those that are no
    /// variant term's, in natural path order: a search over the family index, each step by counting.
    pub fn nth_free_path(&self, base: TermKey, n: u128) -> anyhow::Result<Option<String>> {
        let family = self.family_contexts(base);
        let variants = self.variant_family_contexts(base);
        let mut total = 0u128;
        for &c in &family {
            total += self.contexts.count(base.0, c)?;
        }
        // The free placements among the first `m + 1` of the family.
        let free_upto = |m: u128| -> anyhow::Result<u128> {
            let Some(path) = self.family_path_at(base, m)? else {
                return Ok(total);
            };
            let chain = self
                .chain_of_path(&path)
                .ok_or_else(|| anyhow::anyhow!("a placement path names no chain"))?;
            let before = self.contexts.rank_in_union(base.0, &variants, &chain)?;
            let own = u128::from(self.contexts.is_union_chain(base.0, &variants, &chain));
            Ok(m + 1 - before - own)
        };
        if total == 0 || free_upto(total - 1)? <= n {
            return Ok(None);
        }
        let (mut lo, mut hi) = (0u128, total - 1);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if free_upto(mid)? > n {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        self.family_path_at(base, lo)
    }

    fn family_contexts(&self, base: TermKey) -> Vec<u32> {
        let count = self
            .contexts
            .terms
            .get(base.0 as usize)
            .map_or(0, |v| v.len() as u32);
        (0..count).collect()
    }

    /// The absolute paths of the placements of each variant term, in depth-first order, rendered
    /// from its contexts. Lists placements: oracles and minimal copies only.
    pub fn variant_paths(&self) -> anyhow::Result<BTreeMap<TermKey, Vec<String>>> {
        let mut out = BTreeMap::new();
        for variant in self.variant_contexts.keys() {
            out.insert(*variant, self.variant_first_paths(*variant, usize::MAX)?);
        }
        Ok(out)
    }

    /// Every override by placement path: the listing form, plus each context override on each
    /// placement of its context. Lists placements: oracles and minimal copies only.
    pub fn listed_overrides(&self) -> anyhow::Result<Vec<PlacementOverride>> {
        let mut out = self.placement_overrides.clone();
        let mut paths: BTreeMap<(TermKey, u32), Vec<String>> = BTreeMap::new();
        for o in &self.context_overrides {
            let key = (o.term, o.context);
            if !paths.contains_key(&key) {
                let base = self.base_of(o.term);
                let list = self
                    .context_chains(base, o.context)?
                    .iter()
                    .map(|chain| self.chain_path(chain))
                    .collect::<anyhow::Result<Vec<_>>>()?;
                paths.insert(key, list);
            }
            for path in &paths[&key] {
                out.push(PlacementOverride {
                    placement: path.clone(),
                    table: o.table,
                    key: o.key.clone(),
                    pointer: o.pointer.clone(),
                    kind: o.kind,
                    value: o.value.clone(),
                });
            }
        }
        Ok(out)
    }
}

/// The records a root fact stands for: its length when a list or map, otherwise one.
pub fn entries(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len().max(1),
        Value::Object(map) => {
            // A struct of collections (source origins) counts what the collections hold.
            let inner: usize = map
                .values()
                .map(|v| match v {
                    Value::Array(a) => a.len(),
                    Value::Object(o) => o
                        .values()
                        .map(|x| match x {
                            Value::Object(inner) => inner.len().max(1),
                            _ => 1,
                        })
                        .sum(),
                    _ => 0,
                })
                .sum();
            inner.max(map.len()).max(1)
        }
        _ => 1,
    }
}

/// Join an absolute parent path and a relative one.
pub fn join(parent: &str, local: &str) -> String {
    if parent.is_empty() {
        local.to_owned()
    } else if local.is_empty() {
        parent.to_owned()
    } else {
        format!("{parent}/{local}")
    }
}

/// Separator inside a relativized auto-cable identity; refused on input like [`REL`].
pub const AUTO_SEP: char = '\u{3}';

/// The auto-cable identity domain: `computwin.auto-cable.v1|<len>:<a>|<len>:<b>|<len>:<mate>`
/// (`fabric_model::types::canonical_unnamed_cable_identity`). It names its two end paths with
/// their byte lengths, so it is stored as the three parts, each relative.
const AUTO: &str = "computwin.auto-cable.v1|";

fn parse_auto(s: &str) -> Option<[&str; 3]> {
    let mut rest = s.strip_prefix(AUTO)?;
    let mut parts = [""; 3];
    for (i, part) in parts.iter_mut().enumerate() {
        let (n, tail) = rest.split_once(':')?;
        let n: usize = n.parse().ok()?;
        *part = tail.get(..n)?;
        rest = &tail[n..];
        if i < 2 {
            rest = rest.strip_prefix('|')?;
        }
    }
    rest.is_empty().then_some(parts)
}

fn render_auto(parts: [&str; 3]) -> String {
    format!(
        "{AUTO}{}:{}|{}:{}|{}:{}",
        parts[0].len(),
        parts[0],
        parts[1].len(),
        parts[1],
        parts[2].len(),
        parts[2]
    )
}

/// `s` made relative to `owner` (non-empty): `REL` + the remainder when `s` is `owner` or lies
/// below it at a `/` boundary; an auto-cable identity is made relative part by part.
pub fn relativize_str(s: &str, owner: &str) -> Option<String> {
    if let Some(parts) = parse_auto(s).filter(|p| render_auto(*p) == s) {
        let rel = |p: &str| relativize_str(p, owner).unwrap_or_else(|| p.to_owned());
        return Some(format!(
            "{AUTO}{AUTO_SEP}{}{AUTO_SEP}{}{AUTO_SEP}{}",
            rel(parts[0]),
            rel(parts[1]),
            rel(parts[2])
        ));
    }
    let rest = s.strip_prefix(owner)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{REL}{rest}"))
}

/// The inverse of [`relativize_str`] for one string.
pub fn absolutize_str(s: &str, owner: &str) -> String {
    if let Some(rest) = s.strip_prefix(AUTO).and_then(|r| r.strip_prefix(AUTO_SEP)) {
        let mut parts = rest.split(AUTO_SEP);
        let abs = |p: Option<&str>| absolutize_str(p.unwrap_or_default(), owner);
        let (a, b, c) = (abs(parts.next()), abs(parts.next()), abs(parts.next()));
        return render_auto([&a, &b, &c]);
    }
    match s.strip_prefix(REL) {
        Some(rest) => format!("{owner}{rest}"),
        None => s.to_owned(),
    }
}

fn check_clean(s: &str) -> Result<(), String> {
    if s.contains(REL) || s.contains(AUTO_SEP) {
        return Err(format!("string holds a relative-path marker: {s:?}"));
    }
    Ok(())
}

/// Make every string (and object key) of `value` under `owner` relative. Fails if a string already
/// holds a marker, which would make the encoding ambiguous.
pub fn relativize(value: Value, owner: &str) -> Result<Value, String> {
    Ok(match value {
        Value::String(s) => {
            check_clean(&s)?;
            if owner.is_empty() {
                Value::String(s)
            } else {
                Value::String(relativize_str(&s, owner).unwrap_or(s))
            }
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|v| relativize(v, owner))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                check_clean(&k)?;
                let k = if owner.is_empty() {
                    k
                } else {
                    relativize_str(&k, owner).unwrap_or(k)
                };
                out.insert(k, relativize(v, owner)?);
            }
            Value::Object(out)
        }
        other => other,
    })
}

/// The inverse of [`relativize`].
pub fn absolutize(value: Value, owner: &str) -> Value {
    match value {
        Value::String(s) => Value::String(absolutize_str(&s, owner)),
        Value::Array(items) => {
            Value::Array(items.into_iter().map(|v| absolutize(v, owner)).collect())
        }
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (absolutize_str(&k, owner), absolutize(v, owner)))
                .collect(),
        ),
        other => other,
    }
}

/// The least natural path to each requested context. All placements of a parent context
/// have the same child run. Their paths are complete instance names, so distinct placements
/// of that parent type cannot be ancestors of one another in an acyclic module hierarchy.
fn first_natural_context_paths<'a>(
    table: &crate::variants::VariantTable,
    targets: impl IntoIterator<Item = (u32, u32)>,
    mut cell_name: impl FnMut(u32, u32) -> anyhow::Result<&'a str>,
) -> anyhow::Result<BTreeMap<(u32, u32), String>> {
    fn visit<'a>(
        table: &crate::variants::VariantTable,
        key: (u32, u32),
        cell_name: &mut impl FnMut(u32, u32) -> anyhow::Result<&'a str>,
        known: &mut BTreeMap<(u32, u32), String>,
    ) -> anyhow::Result<()> {
        if known.contains_key(&key) {
            return Ok(());
        }
        let context = table
            .terms
            .get(key.0 as usize)
            .and_then(|v| v.get(key.1 as usize))
            .ok_or_else(|| anyhow::anyhow!("no context {} of term {}", key.1, key.0))?;
        let mut best: Option<String> = None;
        for edge in &context.edges {
            let parent = (edge.parent_term, edge.parent_context);
            visit(table, parent, cell_name, known)?;
            let prefix = &known[&parent];
            let mut local = None;
            for ordinal in edge.cells.start..edge.cells.end {
                let name = cell_name(edge.parent_term, ordinal)?;
                if local.is_none_or(|least| crate::path_order::compare_paths(name, least).is_lt()) {
                    local = Some(name);
                }
            }
            let name = local.ok_or_else(|| {
                anyhow::anyhow!("empty cell run in context {} of term {}", key.1, key.0)
            })?;
            let candidate = join(prefix, name);
            if best
                .as_ref()
                .is_none_or(|least| crate::path_order::compare_paths(&candidate, least).is_lt())
            {
                best = Some(candidate);
            }
        }
        known.insert(key, best.unwrap_or_default());
        Ok(())
    }
    let mut known = BTreeMap::new();
    for key in targets {
        visit(table, key, &mut cell_name, &mut known)?;
    }
    Ok(known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn natural_first_context_paths_read_runs_once_across_repeated_ancestors() {
        use crate::variants::{CellRun, ContextEdge, Variant, VariantTable};
        let names = ["cells[10]/u", "cells[8]/u", "cells[2]/u", "cells[20]/u"];
        let mut table = VariantTable::default();
        for term in 0..=4_u32 {
            let edges = if term == 0 {
                Vec::new()
            } else {
                vec![ContextEdge {
                    parent_term: term - 1,
                    parent_context: 0,
                    cells: CellRun { start: 0, end: 4 },
                }]
            };
            table.terms.push(vec![Variant::new(
                term,
                Vec::new(),
                4_u128.pow(term),
                vec![0; term as usize],
                edges,
            )]);
        }
        let mut reads = 0;
        let firsts = first_natural_context_paths(&table, [(3, 0), (4, 0)], |_, cell| {
            reads += 1;
            Ok(names[cell as usize])
        })
        .unwrap();
        assert_eq!(firsts[&(4, 0)], ["cells[2]/u"; 4].join("/"));
        assert_eq!(firsts[&(3, 0)], ["cells[2]/u"; 3].join("/"));
        assert_eq!(
            reads, 16,
            "read each context's own cells, including shared ancestors"
        );
    }

    #[test]
    fn relative_paths_round_trip_at_segment_boundaries() {
        let owner = "a/b";
        let v = json!({"p": "a/b/c", "q": "a/b", "r": "a/bc", "s": ["a/b/x/y", "z"], "a/b/k": 1});
        let rel = relativize(v.clone(), owner).unwrap();
        assert_eq!(rel["p"], json!(format!("{REL}/c")));
        assert_eq!(rel["q"], json!(REL.to_string()));
        assert_eq!(rel["r"], json!("a/bc"));
        assert_eq!(rel[format!("{REL}/k")], json!(1));
        assert_eq!(absolutize(rel, owner), v);
    }

    #[test]
    fn auto_cable_identities_round_trip_with_their_length_prefixes() {
        let owner = "DC/hall";
        let id = render_auto(["DC/hall/rows[0]/p1", "DC/hall/planes[0]/x/p2", ""]);
        assert_eq!(parse_auto(&id).unwrap()[0], "DC/hall/rows[0]/p1");
        let rel = relativize(json!([id.clone()]), owner).unwrap();
        assert!(!rel[0].as_str().unwrap().contains("DC/hall"));
        assert_eq!(absolutize(rel, owner), json!([id]));
        // A string that only looks like one is left alone.
        let odd = format!("{AUTO}9:short|1:b|0:");
        assert_eq!(relativize(json!(odd.clone()), owner).unwrap(), json!(odd));
    }

    #[test]
    fn the_marker_is_refused_on_input() {
        assert!(relativize(json!({"p": format!("{REL}x")}), "a").is_err());
    }

    #[test]
    fn table_metadata_is_complete() {
        for table in Table::ALL {
            assert!(!table.name().is_empty());
        }
        assert_eq!(Table::ALL.len(), 46);
    }
}
