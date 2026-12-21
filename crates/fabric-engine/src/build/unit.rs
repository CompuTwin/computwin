//! The unit: a scoped flat expansion of one placement of a term (RT-ARCH-814 step 7e).
//!
//! Several flat checks look at something that closes inside a small part of the design (the NVLink
//! islands of a rack, a rack's equipment and tray modules, a rack's inventory). [`unit_at`] builds
//! the flat model of one placement of a term without expanding the design, and [`unit`] the one
//! of its first placement.
//!
//! This module is the flat oracle of RT-ARCH-1010. No production path expands a unit: the islands
//! of the design rows are composed per term (`unit_graph`), whatever the size of a term. The
//! expansion stays so that tests can compare the composition with a flat placement of a small
//! design; a test picks the terms it can afford with `oracle_terms`.
//!
//! # What a unit holds
//!
//! The unit of a term at a placement `at` holds every record of the flat model that lies at or
//! under `at` ([`record_within`]: a row by its identity string, a route row when it closes
//! inside), with absolute paths. The term model stores a record with the deepest placement that
//! is a prefix of every path it names (`normalize.rs`, `parts.rs`), so the records under `at`
//! are of two kinds, and the unit says which is which ([`Unit::context`]).
//!
//! **Content: a function of the term alone, the same at every placement** ([`content`], which
//! also makes the paths relative to `at`). It is what a check may judge once per term and
//! multiply by the term's placements.
//!
//! - The records whose row belongs to the unit's term or to a term placed below it. They name no
//!   path outside `at`: the devices with their ports (`switches`, `computes`), their transceivers,
//!   hardware facts, stand-ins, omissions, port faces, faceplate labels, auxiliary kinds and
//!   topology scopes (a device row lives in the device's own term or in the body that holds its
//!   cell); the internal topology (`instances`, `device_forwarding`, `logical_links`,
//!   `required_nvlink_ports`, the fabric services) of the owners at or under `at`; the hierarchy
//!   nodes whose parent node is at or under `at`; and, when the unit holds their owner, the rack
//!   row (the owner is its Row), the panels, the rack equipment and the `device_rack_placements`
//!   (the owner is the rack).
//! - The route tables: the connections, connectors, cable assemblies, end faces, binary position
//!   maps and fabric links of the cables placed below `at` that close inside it
//!   ([`super::routes::unit_routes`], the code that builds the whole model's, then
//!   [`keep_connection`], [`keep_connector`], [`keep_assembly`], [`keep_end_face`],
//!   [`keep_binary_map`]). They are derived from the `cables`, `nets`, `faces`, `cable_types` and
//!   `passive_maps` rows of the terms at or under `at`; a cable placed outside `at` is named by
//!   its own placement, so none of its rows is part of a unit, and a lane path that leaves through
//!   a panel is no connection of it.
//! - Of a hierarchy node that a placement above holds (below): its `path`, `kind` and
//!   `logical_plane_ordinal`, which that placement copies up from the node's own term
//!   (`parts::Exposed`), and its `local_id` unless the node is `at` itself.
//! - `open`: the device terminals under `at` that no connection of the unit ends on.
//!
//! **Context: what the design says about this placement**, different from one placement to the
//! next. A check that multiplies by placements must not read it.
//!
//! - The records under `at` whose row belongs to a placement *above* `at`, because they name
//!   it: the rack row of a rack whose Row is above (`row`) and its `rack_face_geometry`; the
//!   panels and the equipment of a rack above (`rack`); the `device_rack_placements` of a rack
//!   above (`rack_path`, and the start unit that rack, or anything above it, assigns); the
//!   topology instance an enclosing part owns; the hierarchy node of `at` and the nodes a body
//!   that is no physical part hands up (their `parent_path` and `sibling_order`, and the
//!   `local_id` of the node of `at`, which is its cell's name in the parent). The placement
//!   overrides and the variants of the placements above change these rows and no others: an
//!   override or a variant at or under a placement of the term itself makes the term impure, so
//!   it is no unit term.
//! - The fields the expansion derives from the whole list and not from a row: `position_3d`,
//!   `rotation_udeg` and `orientation` of a rack row and the `facing` of a rack face geometry
//!   row (the composition of every frame from the root down, `normalize::frame_placements`); the
//!   `name` of the device that is `at` itself (its path below the placement above,
//!   `normalize::derive_name`); `traversal_order` (the index in the whole design's hierarchy
//!   list). The unit holds each as the whole model has it at `at`, except `traversal_order`,
//!   which it counts from its own first node: the nodes of a unit are consecutive in the flat
//!   list, and how many nodes come before them is not something a unit knows.
//! - `boundary`: the device terminals under `at` whose lane path leaves it. What is cabled
//!   outside is not a row of the term (a router at the end of a chain has an uncabled port the
//!   next router cables); every boundary terminal is one of the `open` terminals.
//! - The position of a unit's vertices in the hop graph of the whole design (`flat_order.rs`: a
//!   device with no tier takes the rank of the device before it, which may be outside the unit).
//!
//! # The law
//!
//! `tests/support/corpus/unit_law.rs`, for every placement `p` of every unit term: (a) the
//! content of the full expansion filtered to `p` equals the content of the unit of the term's
//! first placement; (b) the unit expanded at `p` equals the full expansion filtered to `p`,
//! record for record and field for field (with `traversal_order` counted from the first node
//! under `p`), and its `boundary` is the full model's.
//!
//! **Not part of a unit**, and left as the expansion of the model gives them:
//!
//! - `name`, `format`, `facility`, `pathways`, `route_policies`, `cable_classes`,
//!   `trunk_overrides`, `cable_route_assignments`, `source_origins`, `groups`,
//!   `authored_connectors`, `switch_tiers`, `required_reachability_domains` and the other root
//!   facts: they belong to the root as a whole, and the unit holds the root's, unfiltered;
//! - `power_network`: derived from the whole design's power wiring (`power::expand_power`).
use super::expand::{list_placements, variant_index};
use super::routes::ModelSource;
use super::wiring::{terms_along, Locator, Structure};
use super::{BuildCx, LocalCell};
use anyhow::{bail, ensure, Context as _, Result};
use fabric_model::cable_assembly::{AssemblyTermination, CableAssemblyDef};
use fabric_model::conductors::EndFace;
use fabric_model::normalized::{
    absolutize_str, relativize, Model, Placement, PlacementOverride, RowKey, Shape, Table, TermKey,
};
use fabric_model::{ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef};
use fabric_verilog::identity::HierarchyPath;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, RwLock};

/// The context records of a unit, by table and identity: see the module documentation.
pub type ContextRecords = BTreeMap<&'static str, BTreeSet<String>>;

/// The unit of a term at one of its placements.
pub struct Unit {
    pub term: TermKey,
    /// The absolute path of the placement this unit was expanded at.
    pub at: String,
    /// Every flat record at or under `at`, with absolute paths: the content of the term and the
    /// context of this placement; and the connections, connectors and cable assemblies whose ends
    /// and every segment are under `at`.
    pub fabric: FabricDef,
    /// The records of `fabric` that a placement above `at` owns (they name it), by table and
    /// identity: context. Every other record is content, but for its derived fields
    /// ([`content`]).
    pub context: ContextRecords,
    /// The device terminals under `at` whose connection leaves the unit (an end or a segment is
    /// outside), by absolute terminal id. Context: what is cabled outside is not a row of the
    /// term, so it differs from one placement to the next.
    pub boundary: Vec<String>,
    /// The device terminals under `at` that no connection of the unit ends on: the boundary and
    /// the terminals nothing is cabled to. Content: the same at every placement, and the boundary
    /// of each is a subset of it (the unit law).
    pub open: Vec<String>,
}

impl Unit {
    /// The content of the unit by table ([`fabric_tables`], [`content`]): what is the same at
    /// every placement of the term, with paths relative to `at`.
    pub fn content(&self) -> Result<BTreeMap<String, Value>> {
        fabric_tables(&self.fabric)?
            .into_iter()
            .map(|(table, records)| {
                let content = content(&table, &records, &self.at, &self.context)
                    .map_err(anyhow::Error::msg)?;
                Ok((table, content))
            })
            .collect()
    }
}

/// Whether `path` is strictly under `at`: `at/...`.
pub fn under(at: &str, path: &str) -> bool {
    at.is_empty()
        || path.len() > at.len() && path.starts_with(at) && path.as_bytes()[at.len()] == b'/'
}

/// The flat instances below one placement of each term, by term index: the flat oracle's way to pick
/// the terms whose expansion a test can afford. No production path reads it.
pub fn flat_instances(cx: &BuildCx<'_>) -> Vec<u128> {
    let ids = cx.ids();
    let mut below = vec![0u128; ids.len()];
    for level in ids.levels() {
        for &term in level {
            let mut sum = 0u128;
            for index in 0..ids.block(term).cells.len() {
                let child = ids.child(term, LocalCell(index as u32));
                sum = sum
                    .saturating_add(1)
                    .saturating_add(below[child.0 as usize]);
            }
            below[term.0 as usize] = sum;
        }
    }
    below
}

/// The terms with a placement at or under which the model differs from one placement to the next
/// (an override, or a variant strictly below), by block term: such a term is not a unit.
fn impure_terms(cx: &BuildCx<'_>, model: &Model) -> Result<HashSet<TermKey>> {
    let ids = cx.ids();
    let locator = Locator::new(cx);
    let mut impure = HashSet::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let listed = model.listed_overrides()?;
    for path in listed.iter().map(|o| o.placement.as_str()) {
        if !path.is_empty() && seen.insert(path) {
            let chain = locator.locate(path)?;
            impure.extend(terms_along(cx, ids.root(), &chain));
        }
    }
    let variant_paths = model.variant_paths()?;
    for path in variant_paths.values().flatten() {
        let chain = locator.locate(path)?;
        let terms = terms_along(cx, ids.root(), &chain);
        impure.extend(&terms[..terms.len() - 1]);
    }
    Ok(impure)
}

/// The terms the flat oracle expands as units: the maximal pure terms of at most `limit` flat
/// instances. A test picks the limit; the production islands never ask for one.
pub fn oracle_terms(cx: &BuildCx<'_>, model: &Model, limit: u128) -> Result<Vec<TermKey>> {
    let ids = cx.ids();
    let below = flat_instances(cx);
    let impure = impure_terms(cx, model)?;
    let root = ids.root();
    let mut found: BTreeSet<TermKey> = BTreeSet::new();
    if below[root.0 as usize] <= limit {
        if !ids.block(root).cells.is_empty() {
            found.insert(root);
        }
    } else {
        let mut visited = HashSet::from([root]);
        let mut stack = vec![root];
        while let Some(term) = stack.pop() {
            for index in 0..ids.block(term).cells.len() {
                let child = ids.child(term, LocalCell(index as u32));
                if ids.block(child).cells.is_empty() || !visited.insert(child) {
                    continue;
                }
                let pure = !impure.contains(&child) || ids.block(child).placements <= 1;
                if below[child.0 as usize] <= limit && pure {
                    found.insert(child);
                } else {
                    stack.push(child);
                }
            }
        }
    }
    // A variant of a unit term is a unit term: its rows differ, so it is its own class.
    for (key, term) in &model.terms {
        if let Some(base) = term.variant_of {
            if found.contains(&base) {
                found.insert(*key);
            }
        }
    }
    Ok(found.into_iter().collect())
}

/// The block term a term walks: itself, or the term it is a variant of.
fn base_of(model: &Model, term: TermKey) -> TermKey {
    model
        .terms
        .get(&term)
        .and_then(|t| t.variant_of)
        .unwrap_or(term)
}

/// The absolute paths of the placements of `term` in flat order, at most `limit` of them. A
/// variant term names its own; any other lists its block term's placements that no variant took.
pub fn placements_of(
    cx: &BuildCx<'_>,
    model: &Model,
    term: TermKey,
    limit: usize,
) -> Result<Vec<String>> {
    if model
        .terms
        .get(&term)
        .is_some_and(|t| t.variant_of.is_some())
    {
        return model.variant_first_paths(term, limit);
    }
    let ids = cx.ids();
    // The block terms that reach `term`, so that the walk enters none of the others.
    let mut reaches: HashSet<TermKey> = HashSet::from([term]);
    for level in ids.levels() {
        for &t in level {
            if (0..ids.block(t).cells.len())
                .any(|i| reaches.contains(&ids.child(t, LocalCell(i as u32))))
            {
                reaches.insert(t);
            }
        }
    }
    let variant_paths = model.variant_paths()?;
    let taken: HashSet<&str> = variant_paths
        .values()
        .flatten()
        .map(String::as_str)
        .collect();
    fn walk(
        cx: &BuildCx<'_>,
        reaches: &HashSet<TermKey>,
        taken: &HashSet<&str>,
        term: TermKey,
        from: TermKey,
        prefix: &str,
        limit: usize,
        out: &mut Vec<String>,
    ) {
        let ids = cx.ids();
        for index in 0..ids.block(from).cells.len() {
            if out.len() >= limit {
                return;
            }
            let cell = LocalCell(index as u32);
            let child = ids.child(from, cell);
            let rendered = ids.paths(from).render(cell);
            let path = if prefix.is_empty() {
                rendered
            } else {
                format!("{prefix}/{rendered}")
            };
            if child == term && !taken.contains(path.as_str()) {
                out.push(path.clone());
                if out.len() >= limit {
                    return;
                }
            }
            if reaches.contains(&child) {
                walk(cx, reaches, taken, term, child, &path, limit, out);
            }
        }
    }
    let mut out = Vec::new();
    if ids.root() == term {
        out.push(String::new());
    } else if reaches.contains(&ids.root()) {
        walk(cx, &reaches, &taken, term, ids.root(), "", limit, &mut out);
    }
    Ok(out)
}

/// Whether `path` is `at` or under it.
pub fn within(at: &str, path: &str) -> bool {
    path == at || under(at, path)
}

/// The rows of one term, in key order.
fn rows_of(model: &Model, term: TermKey) -> impl Iterator<Item = (&RowKey<TermKey>, &Value)> {
    model
        .rows
        .range(
            RowKey {
                term,
                table: Table::ALL[0],
                key: String::new(),
            }..,
        )
        .take_while(move |(key, _)| key.term == term)
}

/// Whether the expansion of a unit reads the rows of `table`: the tables of the flat model, and
/// the frames that place its racks. The route tables are built from the whole model.
fn expanded(table: Table) -> bool {
    !table.is_term_only() || table == Table::PlacementFrames
}

/// One row of a placement above a unit that the flat model lists by path.
struct AboveRow<'a> {
    /// The absolute identity of the record ([`record_within`]); of a frame, its target.
    identity: String,
    table: Table,
    key: &'a str,
    value: &'a Value,
    /// The row's position among the placement's rows of the table: the `sibling_order` of a
    /// hierarchy node (the nodes a placement owns are the children of its own node).
    ordinal: u32,
}

fn above_identity<'r>(row: &'r AboveRow<'_>) -> &'r str {
    row.identity.as_str()
}

fn override_placement(o: &PlacementOverride) -> &str {
    o.placement.as_str()
}

/// The rows of a list sorted by `key` whose key is `at`.
fn equal<'r, T>(rows: &'r [T], key: impl Fn(&T) -> &str, at: &str) -> &'r [T] {
    let from = rows.partition_point(|row| key(row) < at);
    let to = rows.partition_point(|row| key(row) <= at);
    &rows[from..to]
}

/// The rows of a list sorted by `key` whose key is under `at`: `at/...`.
fn below<'r, T>(rows: &'r [T], key: impl Fn(&T) -> &str, at: &str) -> &'r [T] {
    // The keys under `at` are those from `at/` up to `at0`: `0` is the character after `/`.
    let (low, high) = (format!("{at}/"), format!("{at}0"));
    let from = rows.partition_point(|row| key(row) < low.as_str());
    let to = rows.partition_point(|row| key(row) < high.as_str());
    &rows[from..to]
}

/// The paths above `at` on its line: every proper prefix that ends before a `/`.
fn prefixes(at: &str) -> impl Iterator<Item = &str> {
    at.match_indices('/').map(move |(index, _)| &at[..index])
}

/// The `sibling_order` of the hierarchy nodes of a unit that a placement above owns, by table and
/// path.
type Siblings = HashMap<Table, HashMap<String, u32>>;

/// What the units of one model share: the placement finder, the decoded route rows of each term
/// and the rows of the placements above the units. One of these serves every placement of every
/// unit term (the unit law expands them all).
pub struct Units<'a, 'b> {
    cx: &'a BuildCx<'b>,
    model: &'a Model,
    locator: Locator<'a, 'b>,
    variants: HashMap<String, TermKey>,
    source: ModelSource<'a>,
    /// The placement overrides of the model, sorted by placement path (in model order within one).
    overrides: Vec<PlacementOverride>,
    /// The rows of each placement above a unit, sorted by identity, by the placement's path.
    above: RwLock<HashMap<String, Arc<Vec<AboveRow<'a>>>>>,
    ranked_racks: Option<super::rack_hierarchy::RackHierarchy<'a>>,
}

impl<'a, 'b> Units<'a, 'b> {
    pub fn new(cx: &'a BuildCx<'b>, model: &'a Model) -> Result<Self> {
        let mut overrides: Vec<PlacementOverride> = model.listed_overrides()?;
        overrides.sort_by(|a, b| a.placement.cmp(&b.placement));
        Ok(Self {
            cx,
            model,
            locator: Locator::new(cx),
            variants: variant_index(model)?,
            source: ModelSource::new(model, cx),
            overrides,
            above: RwLock::new(HashMap::new()),
            ranked_racks: super::rack_hierarchy::RackHierarchy::from_model(model)?,
        })
    }

    /// The rows of the placement at `path` (of `term`) that the flat model lists by path, sorted
    /// by identity: what a unit below it takes its context from.
    fn above_rows(&self, path: &str, term: TermKey) -> Arc<Vec<AboveRow<'a>>> {
        let cached = self
            .above
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .cloned();
        if let Some(rows) = cached {
            return rows;
        }
        let model: &'a Model = self.model;
        let mut rows = Vec::new();
        let mut run: Option<(Table, u32)> = None;
        for (key, value) in rows_of(model, term) {
            let ordinal = match run {
                Some((table, last)) if table == key.table => last + 1,
                _ => 0,
            };
            run = Some((key.table, ordinal));
            if !expanded(key.table) || key.table.shape() == Shape::Named {
                continue;
            }
            let identity = match key.table.shape() {
                Shape::Keyed => Some(key.key.as_str()),
                _ => identity(value),
            };
            // A row with no identity names no path: it lies under no placement.
            let Some(identity) = identity else { continue };
            rows.push(AboveRow {
                identity: absolutize_str(identity, path),
                table: key.table,
                key: key.key.as_str(),
                value,
                ordinal,
            });
        }
        rows.sort_by(|a, b| a.identity.cmp(&b.identity));
        let rows = Arc::new(rows);
        self.above
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.to_owned(), Arc::clone(&rows));
        rows
    }

    /// The model of one placement, the context records it holds and the sibling order of the
    /// hierarchy nodes among them.
    ///
    /// Its placements are the chain from the root to `at` and the placements below `at`; none of
    /// the siblings of the chain. Its rows are those of the terms at and below `at` (the content)
    /// and, of each placement above, the rows that lie at or under `at` (the context: a rack row
    /// of a rack under a Row belongs to the Row), the frames on the line of `at` (they compose
    /// into the positions below) and the hierarchy nodes of the placements between (the walk of
    /// the hierarchy goes down through them).
    fn model_at(
        &self,
        term: TermKey,
        at: &str,
        chain: &[LocalCell],
    ) -> Result<(Model, ContextRecords, Siblings)> {
        let (cx, model) = (self.cx, self.model);
        let ids = cx.ids();
        let mut placements = vec![Placement {
            parent: None,
            local: String::new(),
            term: ids.root(),
        }];
        // The paths of the placements above `at`, the root first.
        let mut above_paths = vec![String::new()];
        let mut walk = ids.root();
        let mut path = String::new();
        for (depth, cell) in chain.iter().enumerate() {
            let child = ids.child(walk, *cell);
            let local =
                HierarchyPath(ids.block(walk).cells[cell.index()].segments.clone()).canonical();
            path = fabric_model::normalized::join(&path, &local);
            let last = depth + 1 == chain.len();
            let placed = if last {
                term
            } else {
                self.variants.get(path.as_str()).copied().unwrap_or(child)
            };
            placements.push(Placement {
                parent: Some(depth),
                local,
                term: placed,
            });
            if !last {
                above_paths.push(path.clone());
            }
            walk = child;
        }
        ensure!(path == at, "the placement at {at} is spelled {path}");
        let depth = chain.len();
        let listed = list_placements(cx, &self.variants, term, base_of(model, term), at);
        for placement in listed.into_iter().skip(1) {
            placements.push(Placement {
                parent: Some(depth + placement.parent.expect("a placement below the first")),
                local: placement.local,
                term: placement.term,
            });
        }
        let mut rows: BTreeMap<RowKey<TermKey>, Value> = BTreeMap::new();
        let own: BTreeSet<TermKey> = placements[depth..].iter().map(|p| p.term).collect();
        for &own_term in &own {
            for (key, value) in rows_of(model, own_term) {
                if expanded(key.table) {
                    rows.insert(key.clone(), value.clone());
                }
            }
        }
        let mut context = ContextRecords::new();
        let mut siblings = Siblings::new();
        let pinned_groups =
            super::hierarchy_order::at_placements(model, &placements, &above_paths)?;
        for (index, above_path) in above_paths.iter().enumerate() {
            let above_term = placements[index].term;
            let above = self.above_rows(above_path, above_term);
            let mut take = |row: &AboveRow<'a>| {
                rows.insert(
                    RowKey {
                        term: above_term,
                        table: row.table,
                        key: row.key.to_owned(),
                    },
                    row.value.clone(),
                );
            };
            let pinned = pinned_groups.contains_key(above_path);
            if pinned {
                // Rank the complete owning group before filtering it down to this unit.
                for row in above.iter().filter(|row| row.table.is_hierarchy()) {
                    take(row);
                }
            }
            let inside = equal(&above[..], above_identity, at).iter().chain(below(
                &above[..],
                above_identity,
                at,
            ));
            for row in inside {
                take(row);
                if row.table == Table::PlacementFrames {
                    continue;
                }
                context
                    .entry(row.table.name())
                    .or_default()
                    .insert(row.identity.clone());
                if row.table.is_hierarchy() && !pinned {
                    siblings
                        .entry(row.table)
                        .or_default()
                        .insert(row.identity.clone(), row.ordinal);
                }
            }
            for between in prefixes(at) {
                for row in equal(&above[..], above_identity, between) {
                    if row.table.is_hierarchy() || row.table == Table::PlacementFrames {
                        take(row);
                    }
                }
            }
        }
        if let Some(racks) = &self.ranked_racks {
            let mut addresses = vec![String::new()];
            for placed in placements.iter().skip(1) {
                let parent = placed
                    .parent
                    .context("a placed rack has no structural parent")?;
                addresses.push(fabric_model::normalized::join(
                    &addresses[parent],
                    &placed.local,
                ));
            }
            for address in addresses {
                let Some(node) = racks.node(&address)? else {
                    continue;
                };
                let rank = node.sibling_order;
                let value = racks.relative(node)?;
                for table in [Table::GraphHierarchy, Table::TopoHierarchy]
                    .into_iter()
                    .filter(|table| model.present.contains(table))
                {
                    rows.insert(
                        RowKey {
                            term: racks.owner(),
                            table,
                            key: crate::normalize::ordinal(rank.into()),
                        },
                        value.clone(),
                    );
                    if above_paths.iter().any(|path| path == racks.parent()) && within(at, &address)
                    {
                        context
                            .entry(table.name())
                            .or_default()
                            .insert(address.clone());
                        siblings
                            .entry(table)
                            .or_default()
                            .insert(address.clone(), rank);
                    }
                }
            }
        }
        // The overrides of the placements above (they change the context rows), of `at` and of
        // what is below it.
        let mut overrides: Vec<PlacementOverride> = Vec::new();
        for above_path in &above_paths {
            overrides.extend(
                equal(&self.overrides[..], override_placement, above_path)
                    .iter()
                    .cloned(),
            );
        }
        overrides.extend(
            equal(&self.overrides[..], override_placement, at)
                .iter()
                .chain(below(&self.overrides[..], override_placement, at))
                .cloned(),
        );
        let used: BTreeSet<TermKey> = placements.iter().map(|p| p.term).collect();
        let unit_model = Model {
            terms: used
                .iter()
                .filter_map(|key| model.terms.get(key).map(|term| (*key, term.clone())))
                .collect(),
            placements,
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows,
            // The placements of a unit are listed (as `normalize` lists them), so it holds no cells.
            cells: BTreeMap::new(),
            placement_overrides: overrides,
            root: ids.root(),
            root_facts: model
                .root_facts
                .iter()
                .filter(|(name, _)| name.as_str() != super::rack_hierarchy::FACT)
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            present: model.present.clone(),
            orders: model.orders.clone(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        Ok((unit_model, context, siblings))
    }

    /// The unit of `term` at its first placement in flat order.
    pub fn first(&self, term: TermKey) -> Result<Unit> {
        let at = placements_of(self.cx, self.model, term, 1)?
            .into_iter()
            .next()
            .with_context(|| format!("{} has no placement", self.label(term)))?;
        self.at(term, &at)
    }

    fn label(&self, term: TermKey) -> &str {
        self.model
            .terms
            .get(&term)
            .map_or("a term the model does not hold", |t| t.label.as_str())
    }

    /// The unit of `term` at its placement `at` (an absolute path). Never expands anything
    /// outside it.
    pub fn at(&self, term: TermKey, at: &str) -> Result<Unit> {
        let (cx, model) = (self.cx, self.model);
        let ids = cx.ids();
        ensure!(
            model.terms.contains_key(&term),
            "the model holds no term {}",
            term.0
        );
        if at.is_empty() {
            ensure!(
                ids.root() == term,
                "the root is the one placement with an empty path"
            );
            // The root, placed once: its unit is the whole model (a design within the limit).
            return Ok(Unit {
                term,
                at: String::new(),
                fabric: super::expand::expand_derived(model, cx)?,
                context: ContextRecords::new(),
                boundary: Vec::new(),
                open: Vec::new(),
            });
        }
        let chain = self.locator.locate(at)?;
        let walked = cx.term_at(ids.root(), &chain);
        let placed = self.variants.get(at).copied().unwrap_or(walked);
        ensure!(
            placed == term,
            "{at} is a placement of {}, not of {}",
            self.label(placed),
            self.label(term)
        );
        let (unit_model, context, siblings) = self.model_at(term, at, &chain)?;
        let failed: RefCell<Option<String>> = RefCell::new(None);
        let mut fabric = crate::normalize::expand_where(&unit_model, &|table, key, row| {
            if table.shape() == Shape::Named {
                return true;
            }
            record_within(table.name(), key, row, at).unwrap_or_else(|error| {
                failed.borrow_mut().get_or_insert(error);
                false
            })
        })?;
        if let Some(error) = failed.into_inner() {
            bail!(error);
        }
        number(
            Table::GraphHierarchy,
            &mut fabric.graph_hierarchy,
            &siblings,
        );
        if let Some(topology) = &mut fabric.internal_topology {
            number(Table::TopoHierarchy, &mut topology.hierarchy, &siblings);
        }
        let routes = super::routes::unit_routes(&self.source, &chain)?;
        let all = routes.routes;
        let keep: Vec<bool> = all
            .connections
            .iter()
            .map(|c| keep_connection(at, c))
            .collect();
        let mut kept = keep.iter();
        fabric.connections = all
            .connections
            .into_iter()
            .filter(|_| *kept.next().expect("one flag each"))
            .collect();
        fabric.connectors = all
            .connectors
            .into_iter()
            .filter(|c| keep_connector(at, c))
            .collect();
        fabric.cable_assemblies = all
            .cable_assemblies
            .into_iter()
            .filter(|a| keep_assembly(at, a))
            .collect();
        fabric.end_faces = all
            .end_faces
            .into_iter()
            .filter(|f| keep_end_face(at, f))
            .collect();
        fabric.binary_cable_position_maps = all
            .binary_cable_position_maps
            .into_iter()
            .filter(|(cable, _)| keep_binary_map(at, cable))
            .collect();
        if let Some(topology) = &mut fabric.internal_topology {
            let mut kept = keep.iter();
            topology.fabric_links = all
                .fabric_links
                .into_iter()
                .filter(|_| *kept.next().expect("one link per connection"))
                .collect();
        }
        Ok(Unit {
            term,
            at: at.to_owned(),
            fabric,
            context,
            boundary: routes.boundary,
            open: routes.open,
        })
    }
}

/// Set the flat counters of the hierarchy nodes of a unit: `traversal_order` counts from the
/// unit's first node (how many nodes of the design come before it is context the unit does not
/// hold), and the `sibling_order` of a node a placement above owns is its position among that
/// placement's nodes, which the expansion of the unit's model (it lists only the nodes under the
/// unit) cannot count.
fn number(table: Table, nodes: &mut [GraphHierarchyNodeDef], siblings: &Siblings) {
    let above = siblings.get(&table);
    for (index, node) in nodes.iter_mut().enumerate() {
        node.traversal_order = index as u32;
        if let Some(order) = above.and_then(|orders| orders.get(node.path.as_str())) {
            node.sibling_order = *order;
        }
    }
}

/// The unit of `term` at its first placement. Never expands anything outside it.
pub fn unit(cx: &BuildCx<'_>, model: &Model, term: TermKey) -> Result<Unit> {
    Units::new(cx, model)?.first(term)
}

/// The unit of `term` at its placement `at`. Never expands anything outside it. Whoever expands
/// many placements of one model keeps a [`Units`].
pub fn unit_at(cx: &BuildCx<'_>, model: &Model, term: TermKey, at: &str) -> Result<Unit> {
    Units::new(cx, model)?.at(term, at)
}

/// The collections no unit holds or compares (see the module documentation).
pub const EXCLUDED: &[&str] = &[
    "required_reachability_domains",
    "source_origins",
    "facility",
    "pathways",
    "route_policies",
    "cable_classes",
    "trunk_overrides",
    "cable_route_assignments",
    "groups",
    "authored_connectors",
    "switch_tiers",
    "power_network",
    "components",
];

/// The route tables, which the unit builds from the cables and not from rows.
pub const ROUTE_TABLES: &[&str] = &[
    "connections",
    "connectors",
    "cable_assemblies",
    "end_faces",
    "binary_cable_position_maps",
    "internal_topology.fabric_links",
];

/// The two hierarchy tables: the graph's and its twin in the topology view.
pub const HIERARCHY_TABLES: &[&str] = &["graph_hierarchy", "internal_topology.hierarchy"];

/// The runtime node kinds of a flat model, which it does not serialize: a table of
/// [`fabric_tables`] by this name.
pub const NODE_KINDS: &str = "hierarchy_node_kinds";

/// The collections of a serialized `FabricDef`, by field path (`internal_topology.` and
/// `internal_topology.fabric.` fields are tables of their own).
pub fn tables(flat: &Value) -> BTreeMap<String, &Value> {
    fn go<'a>(prefix: &str, value: &'a Value, out: &mut BTreeMap<String, &'a Value>) {
        let Value::Object(map) = value else { return };
        for (field, inner) in map {
            let name = format!("{prefix}{field}");
            if (name == "internal_topology" || name == "internal_topology.fabric")
                && inner.is_object()
            {
                go(&format!("{name}."), inner, out);
            } else if inner.is_array() || inner.is_object() {
                out.insert(name, inner);
            }
        }
    }
    let mut out = BTreeMap::new();
    go("", flat, &mut out);
    out
}

/// The collections of a flat model that a unit holds and the unit law compares, by field path:
/// every serialized collection ([`tables`]) outside [`EXCLUDED`], and the runtime node kinds
/// ([`NODE_KINDS`]).
///
/// The tables are built side by side: each one is serialized on its own (by [`pick`], which walks
/// the derived `Serialize` of the model and serializes only the field asked for), not cut out of
/// a value tree of the whole model, and the excluded ones are not serialized at all. The result is
/// the map [`fabric_tables_whole`] gives, key for key and value for value: it is keyed by the
/// table name, so its order is the keys'.
pub fn fabric_tables(fabric: &FabricDef) -> Result<BTreeMap<String, Value>> {
    use rayon::prelude::*;
    // The fields of the model, and those of `internal_topology` and `internal_topology.fabric`
    // when they are structs: the leaves are the candidate tables.
    let Some(top) = pick::keys(fabric, &[]) else {
        return fabric_tables_whole(fabric);
    };
    let mut leaves: Vec<(String, Vec<&'static str>)> = Vec::new();
    for field in top {
        if field != "internal_topology" {
            leaves.push((field.to_owned(), vec![field]));
            continue;
        }
        match pick::keys(fabric, &[field]) {
            None => leaves.push((field.to_owned(), vec![field])),
            Some(inner) => {
                for sub in inner {
                    if sub != "fabric" {
                        leaves.push((format!("{field}.{sub}"), vec![field, sub]));
                        continue;
                    }
                    match pick::keys(fabric, &[field, sub]) {
                        None => leaves.push((format!("{field}.{sub}"), vec![field, sub])),
                        Some(services) => {
                            for leaf in services {
                                leaves.push((
                                    format!("{field}.{sub}.{leaf}"),
                                    vec![field, sub, leaf],
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    leaves.retain(|(name, _)| !EXCLUDED.contains(&name.as_str()));
    let picked: Vec<Result<Option<(String, Value)>>> = leaves
        .par_iter()
        .map(|(name, path)| {
            Ok(pick::value(fabric, path)?
                .filter(|value| value.is_array() || value.is_object())
                .map(|value| (name.clone(), value)))
        })
        .collect();
    let mut out = BTreeMap::new();
    for table in picked {
        if let Some((name, value)) = table? {
            out.insert(name, value);
        }
    }
    out.insert(
        NODE_KINDS.to_owned(),
        serde_json::to_value(&fabric.hierarchy_node_kinds)?,
    );
    Ok(out)
}

/// [`fabric_tables`] cut out of one value tree of the whole model: what it was, and what it must
/// equal.
pub fn fabric_tables_whole(fabric: &FabricDef) -> Result<BTreeMap<String, Value>> {
    fn go(prefix: &str, value: Value, out: &mut BTreeMap<String, Value>) {
        let Value::Object(map) = value else { return };
        for (field, inner) in map {
            let name = format!("{prefix}{field}");
            if (name == "internal_topology" || name == "internal_topology.fabric")
                && inner.is_object()
            {
                go(&format!("{name}."), inner, out);
            } else if (inner.is_array() || inner.is_object()) && !EXCLUDED.contains(&name.as_str())
            {
                out.insert(name, inner);
            }
        }
    }
    let mut out = BTreeMap::new();
    go("", serde_json::to_value(fabric)?, &mut out);
    out.insert(
        NODE_KINDS.to_owned(),
        serde_json::to_value(&fabric.hierarchy_node_kinds)?,
    );
    Ok(out)
}

/// One field of a serializable struct, or the field names of one, without serializing the others:
/// a `serde::Serializer` that descends a path of field names through the derived `Serialize`
/// impls and serializes only the field the path ends at.
mod pick {
    use super::FabricDef;
    use serde::ser::{self, Impossible, Serialize};
    use serde_json::Value;

    #[derive(Debug)]
    pub struct Error(String);
    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl std::error::Error for Error {}
    impl ser::Error for Error {
        fn custom<T: std::fmt::Display>(msg: T) -> Self {
            Error(msg.to_string())
        }
    }
    fn not_a_struct<T>() -> Result<T, Error> {
        Err(Error("not a struct".to_owned()))
    }

    pub enum Out {
        Nothing,
        Keys(Vec<&'static str>),
        Value(Value),
    }

    /// Descends `path`; at its end (an empty path) collects the field names of a struct.
    struct Descend<'p> {
        path: &'p [&'static str],
        keys_only: bool,
    }

    struct Fields<'p> {
        path: &'p [&'static str],
        keys_only: bool,
        found: Out,
        keys: Vec<&'static str>,
    }

    impl ser::SerializeStruct for Fields<'_> {
        type Ok = Out;
        type Error = Error;
        fn serialize_field<T: ?Sized + Serialize>(
            &mut self,
            key: &'static str,
            value: &T,
        ) -> Result<(), Error> {
            match self.path.split_first() {
                None => self.keys.push(key),
                Some((first, rest)) if *first == key => {
                    self.found = if rest.is_empty() && !self.keys_only {
                        Out::Value(serde_json::to_value(value).map_err(ser::Error::custom)?)
                    } else {
                        value.serialize(Descend {
                            path: rest,
                            keys_only: self.keys_only,
                        })?
                    };
                }
                Some(_) => {}
            }
            Ok(())
        }
        fn end(self) -> Result<Out, Error> {
            Ok(if self.path.is_empty() {
                Out::Keys(self.keys)
            } else {
                self.found
            })
        }
    }

    macro_rules! not_structs {
        ($($method:ident($($arg:ty),*);)*) => {
            $(fn $method(self, $(_: $arg),*) -> Result<Out, Error> { not_a_struct() })*
        };
    }

    impl<'p> ser::Serializer for Descend<'p> {
        type Ok = Out;
        type Error = Error;
        type SerializeSeq = Impossible<Out, Error>;
        type SerializeTuple = Impossible<Out, Error>;
        type SerializeTupleStruct = Impossible<Out, Error>;
        type SerializeTupleVariant = Impossible<Out, Error>;
        type SerializeMap = Impossible<Out, Error>;
        type SerializeStruct = Fields<'p>;
        type SerializeStructVariant = Impossible<Out, Error>;

        not_structs! {
            serialize_bool(bool); serialize_i8(i8); serialize_i16(i16); serialize_i32(i32);
            serialize_i64(i64); serialize_u8(u8); serialize_u16(u16); serialize_u32(u32);
            serialize_u64(u64); serialize_f32(f32); serialize_f64(f64); serialize_char(char);
            serialize_str(&str); serialize_bytes(&[u8]); serialize_unit_struct(&'static str);
            serialize_unit_variant(&'static str, u32, &'static str);
        }

        fn serialize_none(self) -> Result<Out, Error> {
            Ok(Out::Nothing)
        }
        fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<Out, Error> {
            value.serialize(self)
        }
        fn serialize_unit(self) -> Result<Out, Error> {
            not_a_struct()
        }
        fn serialize_newtype_struct<T: ?Sized + Serialize>(
            self,
            _: &'static str,
            _: &T,
        ) -> Result<Out, Error> {
            not_a_struct()
        }
        fn serialize_newtype_variant<T: ?Sized + Serialize>(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: &T,
        ) -> Result<Out, Error> {
            not_a_struct()
        }
        fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Error> {
            not_a_struct()
        }
        fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Error> {
            not_a_struct()
        }
        fn serialize_tuple_struct(
            self,
            _: &'static str,
            _: usize,
        ) -> Result<Self::SerializeTupleStruct, Error> {
            not_a_struct()
        }
        fn serialize_tuple_variant(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: usize,
        ) -> Result<Self::SerializeTupleVariant, Error> {
            not_a_struct()
        }
        fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Error> {
            not_a_struct()
        }
        fn serialize_struct(
            self,
            _: &'static str,
            _: usize,
        ) -> Result<Self::SerializeStruct, Error> {
            Ok(Fields {
                path: self.path,
                keys_only: self.keys_only,
                found: Out::Nothing,
                keys: Vec::new(),
            })
        }
        fn serialize_struct_variant(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: usize,
        ) -> Result<Self::SerializeStructVariant, Error> {
            not_a_struct()
        }
    }

    /// The field names of the struct at `path` of `fabric` in serialization order; `None` when
    /// what is there is not a struct (or is absent).
    pub fn keys(fabric: &FabricDef, path: &[&'static str]) -> Option<Vec<&'static str>> {
        match fabric.serialize(Descend {
            path,
            keys_only: true,
        }) {
            Ok(Out::Keys(keys)) => Some(keys),
            _ => None,
        }
    }

    /// The value of the field at `path` of `fabric`, as `serde_json::to_value` of the whole
    /// model holds it; `None` when the field is not serialized (skipped, or its parent is none).
    pub fn value(fabric: &FabricDef, path: &[&'static str]) -> anyhow::Result<Option<Value>> {
        match fabric.serialize(Descend {
            path,
            keys_only: false,
        }) {
            Ok(Out::Value(value)) => Ok(Some(value)),
            Ok(_) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("{e}")),
        }
    }
}

/// The identity string of a row of a list.
fn identity(row: &Value) -> Option<&str> {
    match row {
        Value::String(s) => Some(s),
        Value::Object(map) => ["id", "path", "cable_name", "name", "owner_path"]
            .iter()
            .find_map(|f| map.get(*f).and_then(Value::as_str)),
        _ => None,
    }
}

/// The path that places a record of `table`: the one [`record_within`] reads first. A record
/// lies under at most the placements that hold this path.
pub fn record_path<'v>(table: &str, key: Option<&'v str>, row: &'v Value) -> Option<&'v str> {
    if key.is_some() {
        return key;
    }
    let text = |field: &str| -> Option<&'v str> { row.get(field).and_then(Value::as_str) };
    match table {
        "connections" => text("src_path"),
        "connectors" => text("authored_cable_id"),
        "end_faces" => text("conductor"),
        "internal_topology.fabric_links" => text("from_port"),
        _ => identity(row),
    }
}

/// Whether a record of `table` lies at or under `at`: an entry of a keyed table by its key (`key`
/// is given; a binary position map by its cable); a connection, connector, assembly, end face and
/// fabric link by the `keep_*` rules (which want everything under `at`); any other row of a list
/// by its identity string.
pub fn record_within(
    table: &str,
    key: Option<&str>,
    row: &Value,
    at: &str,
) -> std::result::Result<bool, String> {
    fn parse<T: serde::de::DeserializeOwned>(
        table: &str,
        row: &Value,
    ) -> std::result::Result<T, String> {
        serde_json::from_value(row.clone()).map_err(|e| format!("{table}: {e}"))
    }
    if let Some(key) = key {
        return Ok(if table == "binary_cable_position_maps" {
            keep_binary_map(at, key)
        } else {
            within(at, key)
        });
    }
    match table {
        "connections" => Ok(keep_connection(at, &parse(table, row)?)),
        "connectors" => Ok(keep_connector(at, &parse(table, row)?)),
        "cable_assemblies" => Ok(keep_assembly(at, &parse(table, row)?)),
        "end_faces" => Ok(keep_end_face(at, &parse(table, row)?)),
        "internal_topology.fabric_links" => {
            let text = |f: &str| row.get(f).and_then(Value::as_str).unwrap_or_default();
            Ok(under(at, text("from_port"))
                && under(at, text("to_port"))
                && row
                    .get("segment_cable_ids")
                    .and_then(Value::as_array)
                    .is_none_or(|ids| ids.iter().all(|i| under(at, i.as_str().unwrap_or("")))))
        }
        _ => match identity(row) {
            Some(id) => Ok(within(at, id)),
            None => Err(format!("{table}: a row with no identity: {row}")),
        },
    }
}

/// The records of `table` that lie at or under `at` ([`record_within`]).
pub fn rows_within(table: &str, value: &Value, at: &str) -> std::result::Result<Value, String> {
    match value {
        Value::Array(rows) => {
            let mut out = Vec::new();
            for row in rows {
                if record_within(table, None, row, at)? {
                    out.push(row.clone());
                }
            }
            Ok(Value::Array(out))
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, entry) in map {
                if record_within(table, Some(key), entry, at)? {
                    out.insert(key.clone(), entry.clone());
                }
            }
            Ok(Value::Object(out))
        }
        other => Ok(other.clone()),
    }
}

/// The fields of a content record of `table` that the expansion derives from the whole design:
/// the frames above a rack compose into its position and turn its facing.
fn derived_fields(table: &str) -> &'static [&'static str] {
    match table {
        "racks" => &["position_3d", "rotation_udeg", "orientation"],
        "rack_face_geometry" => &["facing"],
        _ => &[],
    }
}

/// The content of `records`, the records of `table` at or under `at` (in flat order; `context`
/// names the ones a placement above `at` owns): what is a function of the term alone, with every
/// path relative to `at`, so that two placements of one term give the same value. See the module
/// documentation for the rule; in short:
///
/// - a context record is left out, but a hierarchy node, of which the fields copied up from its
///   own term stay (`path`, `kind`, `logical_plane_ordinal`, and `local_id` unless it is the node
///   of `at`);
/// - a hierarchy node keeps `parent_path` and `sibling_order` when its parent is at or under
///   `at`, and its `traversal_order` counts from the first node of `records`;
/// - a rack row loses its frame (`position_3d`, `rotation_udeg`, `orientation`), a rack face
///   geometry row its `facing`, the device that is `at` itself its `name`;
/// - a route row is content whole.
pub fn content(
    table: &str,
    records: &Value,
    at: &str,
    context: &ContextRecords,
) -> std::result::Result<Value, String> {
    let above = context.get(table);
    let is_context = |id: &str| above.is_some_and(|ids| ids.contains(id));
    let derived = derived_fields(table);
    let content = match records {
        Value::Array(rows) if HIERARCHY_TABLES.contains(&table) => {
            let order = |row: &Value| row.get("traversal_order").and_then(Value::as_u64);
            let first = rows.first().and_then(order);
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let mut node = row.clone();
                let Value::Object(map) = &mut node else {
                    return Err(format!("{table}: a node that is no object: {row}"));
                };
                let inside = map
                    .get("parent_path")
                    .and_then(Value::as_str)
                    .is_some_and(|parent| within(at, parent));
                if !inside {
                    map.remove("parent_path");
                    map.remove("sibling_order");
                }
                if identity(row) == Some(at) {
                    map.remove("local_id");
                }
                if let (Some(first), Some(order)) = (first, order(row)) {
                    let relative = order.checked_sub(first).ok_or_else(|| {
                        format!("{table}: the nodes under {at} are not in flat order at {row}")
                    })?;
                    map.insert("traversal_order".into(), relative.into());
                }
                out.push(node);
            }
            Value::Array(out)
        }
        Value::Array(rows) if ROUTE_TABLES.contains(&table) => Value::Array(rows.clone()),
        Value::Array(rows) => {
            let device = matches!(table, "switches" | "computes");
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let id = identity(row);
                if id.is_some_and(is_context) {
                    continue;
                }
                let mut record = row.clone();
                if let Value::Object(map) = &mut record {
                    for field in derived {
                        map.remove(*field);
                    }
                    if device && id == Some(at) {
                        map.remove("name");
                    }
                }
                out.push(record);
            }
            Value::Array(out)
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, entry) in map {
                if is_context(key) {
                    continue;
                }
                let mut entry = entry.clone();
                if let Value::Object(fields) = &mut entry {
                    for field in derived {
                        fields.remove(*field);
                    }
                }
                out.insert(key.clone(), entry);
            }
            Value::Object(out)
        }
        other => other.clone(),
    };
    relativize(content, at)
}

/// Whether a connection closes inside `at`: both ends and every cable segment are under it.
pub fn keep_connection(at: &str, connection: &ConnectionDef) -> bool {
    under(at, &connection.src_path)
        && under(at, &connection.dst_path)
        && connection.segment_cable_ids.iter().all(|id| under(at, id))
}

/// Whether a connector is on a cable placed under `at` and sits at a port under it (the cable of
/// a connector outside carries a name that is its placement's, not a prefix of `at`'s).
pub fn keep_connector(at: &str, connector: &ConnectorDef) -> bool {
    connector
        .authored_cable_id
        .as_deref()
        .is_some_and(|id| under(at, id))
        && connector
            .bind_port
            .as_deref()
            .is_none_or(|port| under(at, port))
}

/// Whether an assembly is placed under `at` and every terminal it mates is a port under it.
pub fn keep_assembly(at: &str, assembly: &CableAssemblyDef) -> bool {
    under(at, &assembly.id)
        && assembly
            .terminals
            .iter()
            .all(|terminal| match &terminal.termination {
                AssemblyTermination::Mated { bind_port, .. } => under(at, bind_port),
                _ => true,
            })
}

/// Whether an end face is of a cable placed under `at` and meets a terminal under it.
pub fn keep_end_face(at: &str, face: &EndFace) -> bool {
    under(at, &face.conductor) && under(at, &face.at)
}

/// Whether a binary cable position map belongs to a cable under `at`.
pub fn keep_binary_map(at: &str, cable: &str) -> bool {
    under(at, cable)
}
