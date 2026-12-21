//! Reconciliation of a sealed term model against an observation (RT-ARCH-1036).
//!
//! The desired side is the terms of the model and a [`TermResolver`] that composes the desired
//! connections of one port or one cable lazily (the engine implements it; this crate does not
//! depend on the engine). The observed side is per device by nature, so each observed link is
//! matched to its desired connection through the ports it names, and what is not observed is
//! reported per run: the placements of one cable row of one term that no observed link touches,
//! in depth-first order, with the count (`Diff::Missing { run }`). Unfolded to the placements of
//! the run, the report is the flat report. The cost is the observed links, the cable rows of the
//! terms and the depth of the design, never the placements of the design.
use crate::delta::{structural_link_index, LinkRun, StructuralDelta};
pub use crate::term_diff::{diff_terms, unfold_plan, unfold_plan_against_terms, Unfold};
use crate::term_runs::PlacementIndex;
use crate::{
    canonical_link_key, evaluate_key, relate_shared_port_diffs, stale_threshold, DesiredEntry,
    Diff, DiffSummary, Lens, LinkKey, ObservedLink, ObservedTopology, ReconcileLinkScope,
    ReconcileOptions, ReconcilePlan,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use fabric_model::normalized::{CheckedRoutePoints, Model, RowKey, Table, TermKey};
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, BTreeSet};

/// One desired connection, as the flat model has it.
#[derive(Debug, Clone, PartialEq)]
pub struct DesiredConn {
    pub src_path: String,
    pub dst_path: String,
    pub length: Option<fabric_model::Length>,
    pub positions: u16,
    pub medium: fabric_model::CableMedium,
    /// The cable placements the route runs, as paths, in route order.
    pub cables: Vec<String>,
    /// The cable identity an observation of this link carries (its name, or its only cable).
    pub cable_id: Option<String>,
}

impl DesiredConn {
    /// The cable that owns the connection ([`crate::owner_cable`]). A connection is reported with
    /// the placements of the row of its owner.
    pub fn owner(&self) -> Option<&str> {
        crate::owner_cable(&self.cables).map(String::as_str)
    }

    fn entry(&self) -> DesiredEntry {
        DesiredEntry {
            src_path: self.src_path.clone(),
            dst_path: self.dst_path.clone(),
            length: self.length,
            owner: self.owner().map(str::to_owned),
        }
    }
}

/// A term model that can be asked for desired connections: the model, and a session that holds
/// what the engine decodes of its terms for the length of one reconciliation.
pub trait TermResolver {
    fn model(&self) -> &Model;
    fn session(&self) -> Box<dyn TermSession + '_>;
}

/// A range of consecutive placements (by ordinal among the non-variant placements of a term, in
/// natural path order) whose routes have the same signature: the segments (term, cable row) they
/// run, as an opaque id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRange {
    pub start: u128,
    pub len: u128,
    pub signature: String,
}

/// What the engine answers about a term model, lazily.
pub trait TermSession {
    /// The route classes of the placements of the cable row `row` of `term`, as ranges in
    /// natural order, when the model stores them (`chains::route_ranges`, RT-ARCH-1036 step 2);
    /// `None` when it does not, and the placements are walked one by one and counted.
    fn route_ranges(&self, _term: TermKey, _row: &str) -> Result<Option<Vec<RouteRange>>> {
        Ok(None)
    }
    /// The cable rows (term and cell name) that the routes through the cable `row` of `term`
    /// cross, a superset of the rows that own them, when the model gives its route ranges.
    fn route_rows(&self, _term: TermKey, _row: &str) -> Result<Option<Vec<(TermKey, String)>>> {
        Ok(None)
    }
    /// Checked closed route records whose selected cable and closing scope
    /// fix a point. A non-point family requires the ordinary route reader.
    fn checked_route_points(
        &self,
        _term: TermKey,
        _row: &str,
    ) -> Result<Option<CheckedRoutePoints>> {
        Ok(None)
    }
    /// Whether checked routes and their endpoints stay within the cable row's placement.
    fn routes_close_in_owner(&self, _term: TermKey, _row: &str) -> Result<bool> {
        Ok(false)
    }
    /// An endpoint is a placed part path followed by one escaped terminal
    /// identifier. A namespace without any placement cannot contain an endpoint.
    fn endpoint_parts_follow_hierarchy(&self) -> bool {
        false
    }
    /// Every endpoint in these root namespaces is absent from this model.
    fn excludes_endpoint_root_scopes(&self, _scopes: &BTreeSet<&str>) -> bool {
        false
    }
    /// Whether the exact physical part of a route endpoint exists. Unknown
    /// callers preserve the possibility of a matching endpoint.
    fn has_route_endpoint_part(&self, _port: &str) -> Result<bool> {
        Ok(true)
    }
    /// Owners touching changed nets in a single closed scope. Both models have
    /// the same structure and differ only in this term's wiring. Owners are exact
    /// placement paths.
    fn rewired_scope_owners(
        &self,
        _term: TermKey,
        _scope: &str,
        _peer_nets: &serde_json::Value,
    ) -> Result<Option<Vec<String>>> {
        Ok(None)
    }
    /// The desired connections that end on the port `port` (an absolute path).
    fn at_port(&self, port: &str) -> Result<Vec<DesiredConn>>;
    /// The desired connections whose route runs the cable placed at `cable` (an absolute path).
    fn of_cable(&self, cable: &str) -> Result<Vec<DesiredConn>>;
    /// Whether `port` is a declared NVLink terminal of the design.
    fn is_nvlink(&self, port: &str) -> Result<bool>;
    /// Whether the external link scope can exclude a route. Unknown callers
    /// retain the per-terminal scope check.
    fn can_exclude_nvlink(&self) -> bool {
        true
    }
    /// The device at `path` with the ports it owns, from the rows of the term of its placement.
    fn device(&self, path: &str) -> Result<Option<crate::desired_catalog::DesiredDevice>>;
    /// The design device that owns `port`.
    fn port_owner(&self, port: &str) -> Result<Option<String>>;
    /// The design devices that a NetBox device called `name` may be: the device of that exact
    /// path, and the placements the name matches segment by segment ignoring case and
    /// separators. Found down the cell chain, never by listing the devices of the design.
    fn device_candidates(&self, name: &str) -> Result<Vec<String>>;
    /// The port of the device `device` (an absolute path) whose faceplate label is `label`: what
    /// `FabricDef::resolve_faceplate_label` answers, from the device's own term.
    fn faceplate_label(
        &self,
        device: &str,
        label: &str,
    ) -> std::result::Result<String, fabric_model::faceplate_numbering::FaceplateLabelError>;
}

/// The placement of a cable row a connection is reported with.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    term: TermKey,
    row: String,
}

/// Where a cable path lies: its row, and the placement of the term that holds the row.
struct Located {
    row: Row,
    /// The rank among the placements of the term (a base term) or the path (a variant).
    rank: Option<u128>,
    parent_path: String,
}

fn locate(model: &Model, index: &PlacementIndex<'_>, cable: &str) -> Option<Located> {
    let resolved = index.resolve(cable);
    if !resolved.rest.is_empty() || resolved.chain.is_empty() {
        return None;
    }
    let (cell, parent) = resolved.chain.split_last()?;
    let names = index.names_of(&resolved.chain);
    let row = names.last()?.clone();
    let parent_path = names[..names.len() - 1].join("/");
    let _ = cell;
    let (term, rank) = match model.variant_term_at(&parent_path) {
        Some(variant) => (variant, None),
        None => {
            let term = index.term_of(parent);
            (term, Some(index.rank(parent, term)))
        }
    };
    Some(Located {
        row: Row { term, row },
        rank,
        parent_path,
    })
}

/// Identify the observed links that belonged to removed cable runs in the
/// prior desired model. Only exact pairs named by the observation are opened.
pub fn observed_removals(
    prior: &dyn TermResolver,
    diffs: &[Diff],
    removed: &[LinkRun],
) -> Result<BTreeSet<LinkKey>> {
    let model = prior.model();
    let session = prior.session();
    let index = PlacementIndex::new(model);
    let identities = crate::term_delta::identities_by_term(model);
    let rows: BTreeSet<_> = removed
        .iter()
        .map(|run| (run.term.as_str(), run.row.as_str()))
        .collect();
    let mut matched = BTreeSet::new();
    for diff in diffs {
        let Diff::Unexpected {
            observed_src,
            observed_dst,
            ..
        } = diff
        else {
            continue;
        };
        let key = canonical_link_key(observed_src, observed_dst);
        for connection in session.at_port(observed_src)? {
            if canonical_link_key(&connection.src_path, &connection.dst_path) != key {
                continue;
            }
            let Some(located) = connection
                .owner()
                .and_then(|owner| locate(model, &index, owner))
            else {
                continue;
            };
            if identities
                .get(&located.row.term)
                .is_some_and(|term| rows.contains(&(term.as_str(), located.row.row.as_str())))
            {
                matched.insert(key);
                break;
            }
        }
    }
    Ok(matched)
}

/// What the model is reconciled with.
enum External<'a> {
    /// An observation: the model is the desired side.
    Observed(&'a ObservedTopology),
    /// A cut sheet (a flat list of desired links): the model is the observed side, matched by
    /// address, and the links of the model no row touches are `Unexpected` runs.
    Desired {
        fabric: &'a fabric_model::FabricDef,
        evidence: &'a crate::Evidence,
    },
}

/// Reconcile `observed` against the desired connections of `resolver`'s model.
pub fn reconcile_terms(
    resolver: &dyn TermResolver,
    observed: &ObservedTopology,
    options: &ReconcileOptions,
    link_scope: ReconcileLinkScope,
    as_of: DateTime<Utc>,
) -> Result<ReconcilePlan> {
    reconcile_core(
        resolver,
        External::Observed(observed),
        options,
        link_scope,
        as_of,
        VariantCableRows::Grouped,
        None,
    )
}

#[derive(Clone, Copy, PartialEq)]
enum VariantCableRows {
    Grouped,
    HistoricalSingles,
}

/// Recompute the exact representation bound by older approvals of explicit
/// variant cable rows. Inputs without such rows have no alternate receipt.
pub(crate) fn historical_variant_plan(
    resolver: &dyn TermResolver,
    observed: &ObservedTopology,
    options: &ReconcileOptions,
    link_scope: ReconcileLinkScope,
    as_of: DateTime<Utc>,
) -> Result<Option<ReconcilePlan>> {
    let model = resolver.model();
    if !model
        .rows
        .keys()
        .any(|key| key.table == Table::Cables && model.variant_contexts.contains_key(&key.term))
    {
        return Ok(None);
    }
    reconcile_core(
        resolver,
        External::Observed(observed),
        options,
        link_scope,
        as_of,
        VariantCableRows::HistoricalSingles,
        None,
    )
    .map(Some)
}

/// Reconcile the model of `resolver`, read as the observed state, against the desired links of a
/// cut sheet: each row is matched to the model's link by the ports it names, and the links of the
/// model that no row touches are reported per run, never by listing the model's cables.
pub fn reconcile_against_terms(
    desired: &fabric_model::FabricDef,
    resolver: &dyn TermResolver,
    evidence: &crate::Evidence,
    options: &ReconcileOptions,
    link_scope: ReconcileLinkScope,
    as_of: DateTime<Utc>,
) -> Result<ReconcilePlan> {
    reconcile_core(
        resolver,
        External::Desired {
            fabric: desired,
            evidence,
        },
        options,
        link_scope,
        as_of,
        VariantCableRows::Grouped,
        None,
    )
}

/// Compare an existing legacy desired snapshot with a sealed term model. Keep the
/// legacy delta's exact endpoint keys and attributes. Resolve the old keys by address,
/// and unfold only the term routes needed to emit newly added endpoint keys.
pub fn structural_delta_against_terms(
    flat: &fabric_model::FabricDef,
    terms: &dyn TermResolver,
) -> Result<StructuralDelta> {
    let flat_links = structural_link_index(flat);
    let mut delta = StructuralDelta::default();
    let mut compare = |key: &LinkKey, links: &[DesiredConn]| {
        let Some(&before) = flat_links.get(key) else {
            return;
        };
        match links.last() {
            None => delta.links_removed.push(key.clone()),
            Some(link) if before != (link.positions, link.length, link.medium) => {
                delta.links_changed.push(key.clone());
            }
            Some(_) => {}
        }
    };
    let evidence = crate::Evidence::desired_now("legacy desired timeline");
    let scope = ReconcileLinkScope::All;
    let mut plan = reconcile_core(
        terms,
        External::Desired {
            fabric: flat,
            evidence: &evidence,
        },
        &ReconcileOptions::default(),
        scope,
        evidence.last_seen,
        VariantCableRows::Grouped,
        Some(&mut compare),
    )?;
    plan.diffs
        .retain(|diff| matches!(diff, Diff::Unexpected { .. }));
    if plan.diffs.is_empty() {
        return Ok(delta);
    }
    let mut added = BTreeSet::new();
    for diff in unfold_plan_against_terms(&plan, flat, terms, scope)? {
        if let Diff::Unexpected {
            observed_src,
            observed_dst,
            ..
        } = diff?
        {
            let key = canonical_link_key(&observed_src, &observed_dst);
            if !flat_links.contains_key(&key) {
                added.insert(key);
            }
        }
    }
    delta.links_added = added.into_iter().collect();
    Ok(delta)
}

type CompareLinks<'a> = dyn FnMut(&LinkKey, &[DesiredConn]) + 'a;

fn reconcile_core(
    resolver: &dyn TermResolver,
    external: External<'_>,
    options: &ReconcileOptions,
    link_scope: ReconcileLinkScope,
    as_of: DateTime<Utc>,
    variant_rows: VariantCableRows,
    mut compare: Option<&mut CompareLinks<'_>>,
) -> Result<ReconcilePlan> {
    let model = resolver.model();
    let session = resolver.session();
    let index = PlacementIndex::new(model);
    let threshold = stale_threshold(options);
    let desired_nvlink: BTreeSet<&str> = match &external {
        External::Desired { fabric, .. } => fabric.nvlink_port_path_iter().collect(),
        External::Observed(_) => BTreeSet::new(),
    };
    let skip = |a: &str, b: &str| -> Result<bool> {
        if link_scope != ReconcileLinkScope::ExternalOnly {
            return Ok(false);
        }
        match &external {
            External::Observed(_) => Ok(session.is_nvlink(a)? && session.is_nvlink(b)?),
            External::Desired { .. } => {
                Ok(desired_nvlink.contains(a) && desired_nvlink.contains(b))
            }
        }
    };

    // The external links by canonical key, in their order, and the ports they name.
    let mut observed_map: FxHashMap<LinkKey, Vec<&ObservedLink>> = FxHashMap::default();
    let mut desired_map: FxHashMap<LinkKey, Vec<DesiredEntry>> = FxHashMap::default();
    let mut named_ports: Vec<&str> = Vec::new();
    match &external {
        External::Observed(observed) => {
            for link in &observed.links {
                named_ports.push(&link.src_port);
                named_ports.push(&link.dst_port);
                if skip(&link.src_port, &link.dst_port)? {
                    continue;
                }
                observed_map
                    .entry(link.canonical_key())
                    .or_default()
                    .push(link);
            }
        }
        External::Desired { fabric, .. } => {
            for conn in &fabric.connections {
                named_ports.push(&conn.src_path);
                named_ports.push(&conn.dst_path);
                if skip(&conn.src_path, &conn.dst_path)? {
                    continue;
                }
                desired_map
                    .entry(canonical_link_key(&conn.src_path, &conn.dst_path))
                    .or_default()
                    .push(DesiredEntry::of(conn));
            }
        }
    }
    // The owner cable of each desired link seen, for the order of the diffs.
    let owners: std::cell::RefCell<FxHashMap<LinkKey, String>> = Default::default();
    for (key, entries) in &desired_map {
        if let Some(owner) = entries.first().and_then(|e| e.owner.clone()) {
            owners.borrow_mut().insert(key.clone(), owner);
        }
    }
    // The model's connections at the ports the external links name, by canonical key.
    let mut touched: BTreeMap<LinkKey, Vec<DesiredConn>> = BTreeMap::new();
    let mut seen_ports = BTreeSet::new();
    for port in named_ports {
        if !seen_ports.insert(port) {
            continue;
        }
        for conn in session.at_port(port)? {
            if skip(&conn.src_path, &conn.dst_path)? {
                continue;
            }
            let key = canonical_link_key(&conn.src_path, &conn.dst_path);
            if matches!(external, External::Observed(_)) {
                if let Some(owner) = conn.owner() {
                    owners.borrow_mut().insert(key.clone(), owner.to_owned());
                }
            }
            let list = touched.entry(key).or_default();
            if !list.contains(&conn) {
                list.push(conn);
            }
        }
    }

    let mut keys: Vec<&LinkKey> = observed_map.keys().chain(desired_map.keys()).collect();
    keys.extend(
        touched
            .keys()
            .filter(|key| !observed_map.contains_key(*key) && !desired_map.contains_key(*key)),
    );
    keys.sort();
    keys.dedup();

    let mut diffs: Vec<Diff> = Vec::new();
    let mut matched = 0usize;
    // The placements some observed link touches, with the connections of each that it did.
    let mut consumed: BTreeMap<Row, BTreeMap<u128, BTreeSet<LinkKey>>> = BTreeMap::new();
    let mut singles: BTreeMap<Row, BTreeMap<String, BTreeSet<LinkKey>>> = BTreeMap::new();
    for key in keys {
        let desired = touched.get(key).map_or(&[][..], Vec::as_slice);
        if let Some(compare) = compare.as_deref_mut() {
            compare(key, desired);
        }
        let outcome = match &external {
            External::Observed(_) => {
                let entries: Vec<DesiredEntry> = desired.iter().map(DesiredConn::entry).collect();
                evaluate_key(
                    &entries,
                    observed_map.get(key).map_or(&[][..], Vec::as_slice),
                    options.lens,
                    as_of,
                    threshold,
                )
            }
            External::Desired { evidence, .. } => {
                let links: Vec<ObservedLink> = desired
                    .iter()
                    .map(|conn| crate::term_diff::observed_of(conn, evidence))
                    .collect();
                let refs: Vec<&ObservedLink> = links.iter().collect();
                evaluate_key(
                    desired_map.get(key).map_or(&[][..], Vec::as_slice),
                    &refs,
                    options.lens,
                    as_of,
                    threshold,
                )
            }
        };
        matched += outcome.matched;
        diffs.extend(outcome.diffs);
        // The placements these connections belong to are reported here, not in a run.
        for conn in desired {
            let Some(located) = conn.owner().and_then(|owner| locate(model, &index, owner)) else {
                continue;
            };
            let link = canonical_link_key(&conn.src_path, &conn.dst_path);
            match located.rank {
                Some(rank) => {
                    consumed
                        .entry(located.row)
                        .or_default()
                        .entry(rank)
                        .or_default()
                        .insert(link);
                }
                None => {
                    singles
                        .entry(located.row)
                        .or_default()
                        .entry(located.parent_path)
                        .or_default()
                        .insert(link);
                }
            }
        }
    }

    // What no observed link touches: the cable rows of the terms, placement by placement in runs.
    let mut total_desired = 0usize;
    let ids_rev = crate::term_delta::identities_by_term(model);
    let rows = crate::term_delta::placed_cable_rows(model);
    let cable_at = |context: &[String], row: &str| {
        if context.is_empty() {
            row.to_owned()
        } else {
            format!("{}/{row}", context.join("/"))
        }
    };
    let owned_by = |cable: &str| -> Result<Vec<DesiredConn>> {
        let mut owned = Vec::new();
        for conn in session.of_cable(cable)? {
            if conn.owner() == Some(cable) && !skip(&conn.src_path, &conn.dst_path)? {
                owners.borrow_mut().insert(
                    canonical_link_key(&conn.src_path, &conn.dst_path),
                    cable.to_owned(),
                );
                owned.push(conn);
            }
        }
        Ok(owned)
    };
    // A link of the model no external link says anything about.
    let row_diff = |conn: &DesiredConn, length: u128, run: Option<LinkRun>| -> Diff {
        let suffix = if length > 1 {
            format!(" x {length}")
        } else {
            String::new()
        };
        match &external {
            External::Observed(_) => Diff::Missing {
                related: Vec::new(),
                description: format!(
                    "Link {} → {} exists in design but not observed{suffix}",
                    conn.src_path, conn.dst_path
                ),
                desired_src: conn.src_path.clone(),
                desired_dst: conn.dst_path.clone(),
                run,
            },
            External::Desired { evidence, .. } => Diff::Unexpected {
                related: Vec::new(),
                description: format!(
                    "Link {} → {} observed but not in design{suffix}",
                    conn.src_path, conn.dst_path
                ),
                observed_src: conn.src_path.clone(),
                observed_dst: conn.dst_path.clone(),
                cable_id: conn.cable_id.clone(),
                evidence: (*evidence).clone(),
                run,
            },
        }
    };
    let suppressed =
        matches!(external, External::Observed(_)) && options.lens == Lens::ObservedOnly;
    for (term, row) in rows {
        let row = row.to_owned();
        let key = Row {
            term,
            row: row.clone(),
        };
        let label = ids_rev.get(&term).cloned().unwrap_or_default();
        let is_variant = model
            .terms
            .get(&term)
            .is_some_and(|t| t.variant_of.is_some());
        // The placements left out of the observed links, represented by one placement
        // per class of equivalent routes.
        let mut gaps = Vec::new();
        if !is_variant {
            let excluded = consumed
                .get(&key)
                .into_iter()
                .flat_map(|c| c.keys().copied())
                .collect();
            let spans = index.free_placement_spans(term);
            for (gap, length) in PlacementIndex::gaps(index.total(term), &excluded) {
                let start = spans.partition_point(|span| span.peer + span.len <= gap);
                for span in spans[start..]
                    .iter()
                    .take_while(|span| span.peer < gap + length)
                {
                    let first = gap.max(span.peer);
                    let end = (gap + length).min(span.peer + span.len);
                    let mut signature = |n: u128| -> Result<Vec<String>> {
                        let chain = index
                            .unrank(first + n, term)
                            .context("a run names a placement the model lacks")?;
                        Ok(owned_by(&cable_at(&index.names_of(&chain), &row))?
                            .iter()
                            .map(crate::term_diff::shape_of)
                            .collect())
                    };
                    let ordinal = span.here + (first - span.peer);
                    for (start, len, _) in crate::term_diff::classes_in(
                        &*session,
                        term,
                        &row,
                        ordinal,
                        end - first,
                        &mut signature,
                    )? {
                        if let Some(chain) = index.unrank(first + start, term) {
                            gaps.push((index.names_of(&chain), len));
                        }
                    }
                }
            }
        }
        // A placement some observed link touched still owes the connections it did not touch.
        let mut partial: Vec<(Vec<String>, BTreeSet<LinkKey>)> = Vec::new();
        if is_variant {
            for (path, links) in singles.get(&key).into_iter().flatten() {
                partial.push((path.split('/').map(str::to_owned).collect(), links.clone()));
            }
        } else {
            for (rank, links) in consumed.get(&key).into_iter().flatten() {
                if let Some(chain) = index.unrank(*rank, term) {
                    partial.push((index.names_of(&chain), links.clone()));
                }
            }
        }
        for (context, links) in partial {
            let connections = owned_by(&cable_at(&context, &row))?;
            total_desired += connections.len();
            if !suppressed {
                for conn in connections {
                    let link = canonical_link_key(&conn.src_path, &conn.dst_path);
                    if !links.contains(&link) {
                        diffs.push(row_diff(&conn, 1, None));
                    }
                }
            }
        }
        let mut emit_gap = |context: Vec<String>, length: u128| -> Result<()> {
            let connections = owned_by(&cable_at(&context, &row))?;
            total_desired += connections.len() * usize::try_from(length).unwrap_or(usize::MAX);
            if suppressed {
                return Ok(());
            }
            for conn in connections {
                let run = (length > 1).then(|| LinkRun {
                    term: label.clone(),
                    row: row.clone(),
                    context: context.clone(),
                    count: u64::try_from(length).unwrap_or(u64::MAX),
                });
                diffs.push(row_diff(&conn, length, run));
            }
            Ok(())
        };
        for (context, length) in gaps {
            emit_gap(context, length)?;
        }
        if is_variant {
            // Variant ranks skip intervening base placements. Observed ranks split the runs.
            let mut excluded = BTreeSet::new();
            for path in singles.get(&key).into_iter().flat_map(|links| links.keys()) {
                let rank = model
                    .variant_ordinal(term, path)?
                    .context("an observed cable names no placement of its variant")?;
                excluded.insert(rank);
            }
            let context = |rank| -> Result<Vec<String>> {
                let path = model
                    .variant_path_at(term, rank)?
                    .context("a cable names a variant placement the model lacks")?;
                Ok(path.split('/').map(str::to_owned).collect())
            };
            // Existing approvals bind the exact v1 report bytes. Reproduce their
            // singleton records only when verifying an older plan for this row.
            let historical_singles = variant_rows == VariantCableRows::HistoricalSingles
                && model.rows.contains_key(&RowKey {
                    term,
                    table: Table::Cables,
                    key: row.clone(),
                });
            for (first, len) in PlacementIndex::gaps(model.variant_count(term), &excluded) {
                if historical_singles {
                    for rank in first..first + len {
                        emit_gap(context(rank)?, 1)?;
                    }
                    continue;
                }
                let mut signature = |n| -> Result<Vec<String>> {
                    Ok(owned_by(&cable_at(&context(first + n)?, &row))?
                        .iter()
                        .map(crate::term_diff::shape_of)
                        .collect())
                };
                for (offset, count, _) in
                    crate::term_diff::classes_in(&*session, term, &row, first, len, &mut signature)?
                {
                    emit_gap(context(first + offset)?, count)?;
                }
            }
        }
    }
    relate_shared_port_diffs(&mut diffs);
    crate::order_diffs(&mut diffs, &|a, b| {
        owners.borrow().get(&canonical_link_key(a, b)).cloned()
    });
    let weight = |diff: &Diff| match diff {
        Diff::Missing { run: Some(run), .. }
        | Diff::Unexpected { run: Some(run), .. }
        | Diff::Conflict { run: Some(run), .. } => run.count as usize,
        _ => 1,
    };
    let count =
        |pick: fn(&Diff) -> bool| diffs.iter().filter(|d| pick(d)).map(weight).sum::<usize>();
    let summary = DiffSummary {
        missing: count(|d| matches!(d, Diff::Missing { .. })),
        unexpected: count(|d| matches!(d, Diff::Unexpected { .. })),
        conflicts: count(|d| matches!(d, Diff::Conflict { .. })),
        stale: count(|d| matches!(d, Diff::Stale { .. })),
        matched,
        total_desired: match &external {
            External::Observed(_) => total_desired,
            External::Desired { .. } => desired_map.values().map(Vec::len).sum(),
        },
        total_observed: match &external {
            External::Observed(_) => observed_map.values().map(Vec::len).sum(),
            External::Desired { .. } => total_desired,
        },
    };
    Ok(ReconcilePlan {
        generated_at: as_of,
        lens: options.lens,
        diffs,
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Evidence, Lens, ObservedTopology};
    use fabric_model::normalized::{Cell, Term};
    use serde_json::json;

    /// `n` placements `r[0]`.. of one term with one cable cell `c`; the link of a placement says
    /// where it goes, and the placements in `odd` run through another cable first (a second
    /// route class).
    struct Layout {
        model: Model,
        odd: Vec<usize>,
        odd_cable: &'static str,
        /// Whether the model stores its route ranges.
        ranges: bool,
        placements: usize,
    }

    fn layout(n: usize, odd: &[usize]) -> Layout {
        let (root, rack) = (TermKey(0), TermKey(1));
        let mut model = crate::term_delta::empty_model();
        for (key, label) in [(root, "top"), (rack, "rack")] {
            model.terms.insert(
                key,
                Term {
                    label: label.into(),
                    variant_of: None,
                    reason: None,
                },
            );
        }
        model.placement_counts.insert(root, 1);
        model.placement_counts.insert(rack, n as u128);
        // The contexts: the root is placed once, the racks are the cells `0..n` of it.
        {
            use fabric_model::variants::{CellRun, ContextEdge, Variant};
            let root_context = Variant::new(0, Vec::new(), 1, Vec::new(), Vec::new());
            let rack_context = Variant::new(
                1,
                Vec::new(),
                n as u128,
                vec![0],
                vec![ContextEdge {
                    parent_term: 0,
                    parent_context: 0,
                    cells: CellRun {
                        start: 0,
                        end: n as u32,
                    },
                }],
            );
            model.contexts.terms = vec![vec![root_context], vec![rack_context]];
        }
        model.cells.insert(
            root,
            (0..n)
                .map(|i| Cell {
                    name: format!("r[{i}]"),
                    child: rack,
                    specification: None,
                    original_module: "rack".into(),
                    source: String::new(),
                })
                .collect(),
        );
        model.rows.insert(
            RowKey {
                term: rack,
                table: Table::Cables,
                key: "c".into(),
            },
            json!({}),
        );
        Layout {
            model,
            odd: odd.to_vec(),
            odd_cable: "z",
            ranges: false,
            placements: n,
        }
    }

    struct Fake<'a>(&'a Layout);
    struct FakeSession<'a>(&'a Layout);

    impl TermResolver for Fake<'_> {
        fn model(&self) -> &Model {
            &self.0.model
        }
        fn session(&self) -> Box<dyn TermSession + '_> {
            Box::new(FakeSession(self.0))
        }
    }

    impl TermSession for FakeSession<'_> {
        fn route_ranges(&self, _: TermKey, _: &str) -> Result<Option<Vec<RouteRange>>> {
            if !self.0.ranges {
                return Ok(None);
            }
            let mut out: Vec<RouteRange> = Vec::new();
            for n in 0..self.0.placements {
                let signature = if self.0.odd.contains(&n) { "b" } else { "a" }.to_owned();
                match out.last_mut() {
                    Some(last) if last.signature == signature => last.len += 1,
                    _ => out.push(RouteRange {
                        start: n as u128,
                        len: 1,
                        signature,
                    }),
                }
            }
            Ok(Some(out))
        }
        fn at_port(&self, port: &str) -> Result<Vec<DesiredConn>> {
            let Some((rack, "a" | "b")) = port.rsplit_once('/') else {
                return Ok(Vec::new());
            };
            let index = rack
                .strip_prefix("r[")
                .and_then(|rack| rack.strip_suffix(']'))
                .and_then(|index| index.parse::<usize>().ok());
            if index.is_some_and(|index| index < self.0.placements) {
                self.of_cable(&format!("{rack}/c"))
            } else {
                Ok(Vec::new())
            }
        }
        fn of_cable(&self, cable: &str) -> Result<Vec<DesiredConn>> {
            let index: usize = cable
                .strip_prefix("r[")
                .and_then(|r| r.split(']').next())
                .and_then(|i| i.parse().ok())
                .expect("a cable of a rack");
            // A placement of the second class runs through a cable of another row first.
            let mut cables = vec![cable.to_owned()];
            if self.0.odd.contains(&index) {
                cables.push(format!("r[{index}]/{}", self.0.odd_cable));
            }
            Ok(vec![DesiredConn {
                src_path: format!("r[{index}]/a"),
                dst_path: format!("r[{index}]/b"),
                length: None,
                positions: 1,
                medium: fabric_model::CableMedium::Fiber,
                cables,
                cable_id: None,
            }])
        }
        fn is_nvlink(&self, _: &str) -> Result<bool> {
            Ok(false)
        }
        fn device(&self, _: &str) -> Result<Option<crate::desired_catalog::DesiredDevice>> {
            Ok(None)
        }
        fn port_owner(&self, _: &str) -> Result<Option<String>> {
            Ok(None)
        }
        fn device_candidates(&self, _: &str) -> Result<Vec<String>> {
            Ok(Vec::new())
        }
        fn faceplate_label(
            &self,
            device: &str,
            label: &str,
        ) -> std::result::Result<String, fabric_model::faceplate_numbering::FaceplateLabelError>
        {
            Err(
                fabric_model::faceplate_numbering::FaceplateLabelError::NoNumbering {
                    device: device.into(),
                    label: label.into(),
                },
            )
        }
    }

    #[test]
    fn mixed_history_uses_exact_connection_attributes_and_unfolds_added_routes() {
        use fabric_model::{CableMedium, ConnectionDef, FabricDef, Length};

        let mut layout = layout(8, &[5]);
        layout.ranges = true;
        let connection = |index| ConnectionDef {
            src_path: format!("r[{index}]/b"),
            dst_path: format!("r[{index}]/a"),
            positions: 1,
            length_nm: None,
            length_unknown: Some("installed length not recorded".to_owned()),
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        };
        let after = FabricDef {
            connections: (0..8).map(connection).collect(),
            ..FabricDef::default()
        };
        let mut before = FabricDef {
            connections: (0..4).chain([9]).map(connection).collect(),
            ..FabricDef::default()
        };
        before.connections[0].positions = 2;
        before.connections[1].medium = CableMedium::Copper;
        before.connections[2].length_nm = Some(Length::from_nm(1));
        before.connections[2].length_unknown = None;

        let walks = crate::term_diff::route_walks();
        let actual = structural_delta_against_terms(&before, &Fake(&layout)).unwrap();
        assert_eq!(crate::term_diff::route_walks(), walks);
        assert_eq!(actual, crate::delta::structural_delta(&before, &after));
        assert_eq!(actual.links_added.len(), 4);
        assert_eq!(actual.links_removed.len(), 1);
        assert_eq!(actual.links_changed.len(), 3);
    }

    /// One owner row whose placements run through two route classes in an A-B-A layout is three
    /// runs, not one: the middle placement is not told from its ends, and the unfolded plan lists
    /// every link in the order of a flat plan.
    #[test]
    fn an_a_b_a_layout_is_three_runs_and_unfolds_to_every_link() {
        let layout = layout(5, &[2]);
        let resolver = Fake(&layout);
        let before = crate::term_diff::route_walks();
        let plan = reconcile_terms(
            &resolver,
            &ObservedTopology::empty_now("none"),
            &ReconcileOptions {
                lens: Lens::Mixed,
                stale_days: 30,
            },
            ReconcileLinkScope::ExternalOnly,
            Evidence::import_now("t").last_seen,
        )
        .unwrap();
        assert_eq!(
            crate::term_diff::route_walks() - before,
            5,
            "every placement is walked"
        );
        let runs: Vec<(u64, String)> = plan
            .diffs
            .iter()
            .map(|d| match d {
                Diff::Missing {
                    run, desired_src, ..
                } => (run.as_ref().map_or(1, |r| r.count), desired_src.clone()),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            runs,
            [
                (2, "r[0]/a".to_owned()),
                (1, "r[2]/a".to_owned()),
                (2, "r[3]/a".to_owned())
            ]
        );
        assert_eq!(plan.summary.missing, 5);
        let listed: Vec<String> =
            unfold_plan(&plan, &resolver, None, ReconcileLinkScope::ExternalOnly)
                .unwrap()
                .map(|d| match d.unwrap() {
                    Diff::Missing { desired_src, .. } => desired_src,
                    other => panic!("{other:?}"),
                })
                .collect();
        assert_eq!(listed, ["r[0]/a", "r[1]/a", "r[2]/a", "r[3]/a", "r[4]/a"]);
    }

    /// With the route ranges stored, the same three runs come out and no placement is walked.
    #[test]
    fn stored_route_ranges_give_the_same_runs_with_no_walk() {
        let mut layout = layout(5, &[2]);
        layout.ranges = true;
        let resolver = Fake(&layout);
        let before = crate::term_diff::route_walks();
        let plan = reconcile_terms(
            &resolver,
            &ObservedTopology::empty_now("none"),
            &ReconcileOptions {
                lens: Lens::Mixed,
                stale_days: 30,
            },
            ReconcileLinkScope::ExternalOnly,
            Evidence::import_now("t").last_seen,
        )
        .unwrap();
        assert_eq!(
            crate::term_diff::route_walks(),
            before,
            "no placement is walked"
        );
        let counts: Vec<u64> = plan
            .diffs
            .iter()
            .map(|d| match d {
                Diff::Missing { run, .. } => run.as_ref().map_or(1, |r| r.count),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(counts, [2, 1, 2]);
    }

    #[test]
    fn paired_route_ranges_preserve_a_gap_between_models() {
        let mut desired = layout(3, &[]);
        let mut observed = layout(8, &[]);
        desired.ranges = true;
        observed.ranges = true;
        let root = desired.model.root;
        let cells = desired.model.cells.get_mut(&root).unwrap();
        let rack = cells[0].child;
        for (cell, number) in cells.iter_mut().zip([1, 5, 8]) {
            cell.name = format!("r[{number}]");
        }
        let (a, b) = (Fake(&desired), Fake(&observed));
        let side = crate::term_diff::Side::new(&a);
        let other = crate::term_diff::Side::new(&b);
        let before = crate::term_diff::route_walks();
        let runs =
            crate::term_diff::paired_classes(&side, rack, &other, Some(rack), "c", 3, &mut |n| {
                let path = side.cable(rack, "c", n).unwrap();
                Ok(path == "r[1]/c" || path == "r[5]/c")
            })
            .unwrap();
        assert_eq!(runs, [(0, 2, true), (2, 1, false)]);
        assert_eq!(crate::term_diff::route_walks() - before, 0);
    }

    #[test]
    fn missing_peer_ranges_only_walk_classes_that_own_links() {
        let observed = layout(6, &[]);
        let peer = Fake(&observed);
        let other = crate::term_diff::Side::new(&peer);
        for (unowned, expected, walks) in [
            (&[0, 1, 2, 3, 4, 5][..], vec![(0, 6, 0)], 0),
            (&[0, 1, 2][..], vec![(0, 3, 0), (3, 3, 1)], 3),
        ] {
            let mut desired = layout(6, unowned);
            desired.ranges = true;
            desired.odd_cable = "a";
            let rack = desired.model.cells[&desired.model.root][0].child;
            let source = Fake(&desired);
            let side = crate::term_diff::Side::new(&source);
            let mut count = |n| Ok(side.owned(&side.cable(rack, "c", n).unwrap())?.len());
            for peer in [None, Some(rack)] {
                let before = crate::term_diff::route_walks();
                let classes =
                    crate::term_diff::paired_classes(&side, rack, &other, peer, "c", 6, &mut count)
                        .unwrap();
                assert_eq!(classes, expected);
                assert_eq!(crate::term_diff::route_walks() - before, walks);
            }
        }
    }

    #[test]
    fn shared_placement_ranks_skip_variant_contexts() {
        for explicit in [false, true] {
            check_shared_placement_ranks(explicit);
        }
    }

    fn check_shared_placement_ranks(explicit: bool) {
        use crate::term_runs::{PlacementIndex, SharedPlacements};
        use fabric_model::normalized::Term;
        use fabric_model::variants::{assign_ordinals, runs_of, ContextEdge, Variant};

        let mut desired_layout = layout(6, &[]);
        let desired = &mut desired_layout.model;
        let observed = layout(6, &[]).model;
        let rack = desired.cells[&desired.root][0].child;
        let (variant, cable) = (TermKey(2), TermKey(3));
        desired.terms.insert(
            variant,
            Term {
                label: "rack@1".into(),
                variant_of: Some(rack),
                reason: None,
            },
        );
        let contexts = &mut desired.contexts.terms[rack.0 as usize];
        *contexts = [vec![0, 2, 3, 5], vec![1, 4]]
            .into_iter()
            .map(|ordinals| {
                let edges = runs_of(ordinals.clone())
                    .into_iter()
                    .map(|cells| ContextEdge {
                        parent_term: 0,
                        parent_context: 0,
                        cells,
                    })
                    .collect();
                Variant::new(
                    rack.0,
                    Vec::new(),
                    ordinals.len() as u128,
                    vec![ordinals[0]],
                    edges,
                )
            })
            .collect();
        assign_ordinals(contexts);
        desired.variant_contexts.insert(variant, vec![1]);
        desired.placement_counts.insert(rack, 4);
        desired.placement_counts.insert(variant, 2);
        desired.terms.insert(
            cable,
            Term {
                label: "cable".into(),
                variant_of: None,
                reason: None,
            },
        );
        desired.cells.insert(
            rack,
            vec![Cell {
                name: "c".into(),
                child: cable,
                specification: None,
                original_module: "cable".into(),
                source: String::new(),
            }],
        );
        if explicit {
            desired.rows.insert(
                RowKey {
                    term: variant,
                    table: Table::Cables,
                    key: "c".into(),
                },
                json!({}),
            );
        }

        let a = PlacementIndex::new(desired);
        let b = PlacementIndex::new(&observed);
        let expected = [
            SharedPlacements {
                here: 0,
                peer: 0,
                len: 1,
            },
            SharedPlacements {
                here: 1,
                peer: 2,
                len: 2,
            },
            SharedPlacements {
                here: 3,
                peer: 5,
                len: 1,
            },
        ];
        assert_eq!(*a.shared_placements(rack, &b, rack).unwrap(), expected);
        assert_eq!(*a.free_placement_spans(rack), expected);
        assert_eq!(
            *a.shared_placements(variant, &b, rack).unwrap(),
            [
                SharedPlacements {
                    here: 0,
                    peer: 1,
                    len: 1
                },
                SharedPlacements {
                    here: 1,
                    peer: 4,
                    len: 1
                },
            ]
        );

        desired_layout.ranges = true;
        let resolver = Fake(&desired_layout);
        let evidence = Evidence::import_now("variant-rank control");
        let mut observations = ObservedTopology::empty_now("a base and a variant placement");
        for ordinal in [1, 5] {
            let cable = format!("r[{ordinal}]/c");
            let connection = resolver.session().of_cable(&cable).unwrap().remove(0);
            observations
                .links
                .push(crate::term_diff::observed_of(&connection, &evidence));
        }
        let plan = reconcile_terms(
            &resolver,
            &observations,
            &ReconcileOptions {
                lens: Lens::DesiredOnly,
                stale_days: 30,
            },
            ReconcileLinkScope::All,
            evidence.last_seen,
        )
        .unwrap();
        assert_eq!(
            (
                plan.summary.total_desired,
                plan.summary.matched,
                plan.summary.missing
            ),
            (6, 2, 4)
        );
        let rows = plan
            .diffs
            .iter()
            .map(|row| match row {
                Diff::Missing {
                    desired_src, run, ..
                } => (desired_src.as_str(), run.as_ref()),
                other => panic!("unexpected {other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows.iter().map(|(src, _)| *src).collect::<Vec<_>>(),
            ["r[0]/a", "r[2]/a", "r[4]/a"]
        );
        assert!(rows[0].1.is_none() && rows[2].1.is_none());
        let run = rows[1].1.unwrap();
        assert_eq!(run.context, ["r[2]"]);
        assert_eq!(run.row, "c");
        assert_eq!(run.count, 2);
        let unfolded = unfold_plan(&plan, &resolver, None, ReconcileLinkScope::All).unwrap();
        assert_eq!(
            unfolded
                .map(|diff| match diff.unwrap() {
                    Diff::Missing { desired_src, .. } => desired_src,
                    other => panic!("unexpected {other:?}"),
                })
                .collect::<Vec<_>>(),
            ["r[0]/a", "r[2]/a", "r[3]/a", "r[4]/a"]
        );

        // With only the last base rack observed, the two variant ranks form one
        // route class even though their physical paths are separated by base racks.
        observations.links.remove(0);
        let plan = reconcile_terms(
            &resolver,
            &observations,
            &ReconcileOptions {
                lens: Lens::DesiredOnly,
                stale_days: 30,
            },
            ReconcileLinkScope::All,
            evidence.last_seen,
        )
        .unwrap();
        assert_eq!(
            (
                plan.summary.total_desired,
                plan.summary.matched,
                plan.summary.missing
            ),
            (6, 1, 5)
        );
        let variant_runs: Vec<_> = plan
            .diffs
            .iter()
            .filter_map(|diff| match diff {
                Diff::Missing { run: Some(run), .. } if run.context == ["r[1]"] => Some(run),
                _ => None,
            })
            .collect();
        assert_eq!(
            variant_runs.len(),
            1,
            "expected a single variant cable run (explicit={explicit})"
        );
        assert_eq!(variant_runs[0].context, ["r[1]"]);
        assert_eq!(variant_runs[0].count, 2);
        let paths: Vec<_> = unfold_plan(&plan, &resolver, None, ReconcileLinkScope::All)
            .unwrap()
            .map(|diff| match diff.unwrap() {
                Diff::Missing { desired_src, .. } => desired_src,
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(paths, ["r[0]/a", "r[1]/a", "r[2]/a", "r[3]/a", "r[4]/a"]);
        if explicit {
            check_historical_variant_receipt(&resolver, &observations, evidence.last_seen);
        }
    }

    fn check_historical_variant_receipt(
        resolver: &dyn TermResolver,
        observed: &ObservedTopology,
        as_of: DateTime<Utc>,
    ) {
        use crate::codec::{canonical_json, Sha256Digest};
        use crate::receipt::{
            CurrentPlanInputs, DesiredInput, DesiredStateDigest, PlanBindingError,
            ReconcilePlanDocument, ReconcilePolicy,
        };
        let inputs = CurrentPlanInputs {
            desired: DesiredInput::Terms(resolver),
            desired_digest: DesiredStateDigest(Sha256Digest::of(b"ranked variant test")),
            observed,
        };
        let policy = ReconcilePolicy {
            lens: Lens::DesiredOnly,
            link_scope: ReconcileLinkScope::All,
            stale_days: 30,
        };
        let current = ReconcilePlanDocument::mint(&inputs, policy, as_of).unwrap();
        let mut historical = historical_variant_plan(
            resolver,
            observed,
            &ReconcileOptions {
                lens: policy.lens,
                stale_days: policy.stale_days,
            },
            policy.link_scope,
            as_of,
        )
        .unwrap()
        .unwrap();
        assert_eq!(historical.summary, current.plan().summary);
        assert!(historical.diffs.len() > current.plan().diffs.len());
        #[derive(serde::Serialize)]
        struct Published<'a> {
            receipt: crate::receipt::PlanReceipt,
            approval: &'a crate::receipt::PlanApproval,
            plan: &'a ReconcilePlan,
        }
        let bind = |plan: &ReconcilePlan| {
            let mut receipt = current.receipt().clone();
            receipt.plan = Sha256Digest::of(&canonical_json(plan).unwrap());
            let bytes = crate::codec::encode_document(
                crate::codec::DocumentFormat::Json,
                crate::receipt::PLAN_DOCUMENT_KIND,
                crate::receipt::PLAN_DOCUMENT_VERSION,
                &Published {
                    receipt,
                    approval: current.approval(),
                    plan,
                },
            )
            .unwrap();
            ReconcilePlanDocument::decode(&bytes)
                .unwrap()
                .approve("test", as_of)
                .unwrap()
        };
        bind(&historical).validate_operational(&inputs).unwrap();
        historical.summary.missing -= 1;
        assert!(matches!(
            bind(&historical).validate_operational(&inputs),
            Err(PlanBindingError::PlanMismatch)
        ));
    }

    /// A diff of two models that both store their ranges cuts where either changes and walks
    /// nothing; it says what the walk of the same two models says.
    #[test]
    fn a_diff_of_two_models_with_stored_ranges_walks_no_placement() {
        let says = |ranges: bool| {
            let (mut a, mut b) = (layout(6, &[1]), layout(6, &[4]));
            (a.ranges, b.ranges) = (ranges, ranges);
            for v in b.model.rows.values_mut() {
                *v = json!({ "changed": true });
            }
            let (ra, rb) = (Fake(&a), Fake(&b));
            let before = crate::term_diff::route_walks();
            let plan = crate::term_diff::diff_terms(
                &ra,
                &rb,
                &Evidence::import_now("t"),
                &ReconcileOptions {
                    lens: Lens::Mixed,
                    stale_days: 30,
                },
                ReconcileLinkScope::ExternalOnly,
                Evidence::import_now("t").last_seen,
            )
            .unwrap();
            let runs: Vec<String> = plan
                .diffs
                .iter()
                .map(|d| match d {
                    Diff::Missing {
                        run, desired_src, ..
                    } => {
                        format!("m {} {}", desired_src, run.as_ref().map_or(1, |r| r.count))
                    }
                    Diff::Unexpected {
                        run, observed_src, ..
                    } => {
                        format!("u {} {}", observed_src, run.as_ref().map_or(1, |r| r.count))
                    }
                    other => format!("{other:?}"),
                })
                .collect();
            (runs, crate::term_diff::route_walks() - before)
        };
        let (walked, walks) = says(false);
        let (stored, none) = says(true);
        assert!(walks > 0, "the walk walks");
        assert_eq!(none, 0, "no placement is walked");
        assert_eq!(stored, walked);
    }
}

/// The catalog of a term model for the NetBox identity map: lookups through the engine's session.
pub struct TermCatalog<'a>(pub Box<dyn TermSession + 'a>);

impl crate::desired_catalog::DesignCatalog for TermCatalog<'_> {
    fn device(&self, path: &str) -> Option<crate::desired_catalog::DesiredDevice> {
        self.0.device(path).ok().flatten()
    }
    fn port_owner(&self, port_path: &str) -> Option<String> {
        self.0.port_owner(port_path).ok().flatten()
    }
    fn candidates(&self, name: &str) -> Vec<String> {
        self.0.device_candidates(name).unwrap_or_default()
    }
}
