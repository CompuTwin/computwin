//! The difference of two term models, and the unfolding of runs (RT-ARCH-1036).
//!
//! [`diff_terms`] compares the cable rows of two sealed models term by term: a row that differs is
//! one run over the placements of its term (`Diff::{Missing, Unexpected, Conflict}` with `run`),
//! and the links of the run's first placement give the words. [`unfold_plan`] streams the diffs a
//! plan with runs stands for, in the order of the plan, by a k-way merge with one cursor per run.
use crate::delta::LinkRun;
use crate::term_plan::{DesiredConn, RouteRange, TermResolver, TermSession};
use crate::term_runs::PlacementIndex;
use crate::{
    canonical_link_key, evaluate_key, Diff, DiffSummary, Evidence, Lens, ObservedLink,
    ReconcileLinkScope, ReconcileOptions, ReconcilePlan,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use fabric_model::normalized::{CheckedRoutePoint, Model, Table, TermKey};
use fabric_model::Length;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// One model with its placement index and its engine session.
pub(crate) struct Side<'a> {
    pub model: &'a Model,
    pub index: PlacementIndex<'a>,
    pub session: Box<dyn TermSession + 'a>,
}

impl<'a> Side<'a> {
    pub(crate) fn new(resolver: &'a dyn TermResolver) -> Self {
        let model = resolver.model();
        Self {
            model,
            index: PlacementIndex::new(model),
            session: resolver.session(),
        }
    }

    fn is_variant(&self, term: TermKey) -> bool {
        self.model
            .terms
            .get(&term)
            .is_some_and(|t| t.variant_of.is_some())
    }

    /// The placements of `term`: for a variant, the paths the model lists; for any other term,
    /// those of its family that are not variants.
    pub(crate) fn count(&self, term: TermKey) -> u128 {
        if self.is_variant(term) {
            self.model.variant_count(term)
        } else {
            let variants: u128 = self
                .model
                .variant_contexts
                .keys()
                .filter(|v| self.index.base(**v) == term)
                .map(|v| self.model.variant_count(*v))
                .sum();
            self.index.total(term) - variants
        }
    }

    /// The cell names of the placement with ordinal `n` of `term`.
    pub(crate) fn context(&self, term: TermKey, n: u128) -> Option<Vec<String>> {
        let path = if self.is_variant(term) {
            self.model.variant_path_at(term, n).ok()??
        } else {
            self.model.nth_free_path(term, n).ok()??
        };
        Some(if path.is_empty() {
            Vec::new()
        } else {
            path.split('/').map(str::to_owned).collect()
        })
    }

    /// The ordinal of the placement of `term` named by `names`.
    pub(crate) fn ordinal(&self, term: TermKey, names: &[String]) -> Option<u128> {
        let path = names.join("/");
        if self.is_variant(term) {
            return self.model.variant_ordinal(term, &path).ok()?;
        }
        let family = self.model.family_ordinal(term, &path).ok()??;
        Some(family - self.model.variant_rank_before(term, &path).ok()?)
    }

    /// The path of the cable `row` of the placement with ordinal `n` of `term`.
    pub(crate) fn cable(&self, term: TermKey, row: &str, n: u128) -> Option<String> {
        let context = self.context(term, n)?;
        Some(if context.is_empty() {
            row.to_owned()
        } else {
            format!("{}/{row}", context.join("/"))
        })
    }

    /// The links the cable at `cable` owns.
    pub(crate) fn owned(&self, cable: &str) -> Result<Vec<DesiredConn>> {
        Ok(self
            .session
            .of_cable(cable)?
            .into_iter()
            .filter(|c| c.owner() == Some(cable))
            .collect())
    }

    /// The term and the row of the cable placed at `path`: the term of the placement that holds
    /// it (a variant where the model lists one) and its cell name.
    pub(crate) fn owner_row(&self, path: &str) -> Option<(TermKey, String)> {
        let resolved = self.index.resolve(path);
        if !resolved.rest.is_empty() || resolved.chain.is_empty() {
            return None;
        }
        let names = self.index.names_of(&resolved.chain);
        let (row, parent) = names.split_last()?;
        let parent_path = parent.join("/");
        let variant = self.model.variant_term_at(&parent_path);
        let term = variant.unwrap_or_else(|| {
            self.index
                .term_of(&resolved.chain[..resolved.chain.len() - 1])
        });
        Some((term, row.clone()))
    }

    fn has_row(&self, term: Option<TermKey>, row: &str) -> bool {
        term.is_some_and(|term| crate::term_delta::has_cable_row(self.model, term, row))
    }
}

/// An observation of a design's link, as `fabric_to_observed` makes it.
pub(crate) fn observed_of(conn: &DesiredConn, evidence: &Evidence) -> ObservedLink {
    let device = |port: &str| port.rsplit_once('/').map_or(port, |(d, _)| d).to_owned();
    ObservedLink {
        src_device: device(&conn.src_path),
        src_port: conn.src_path.clone(),
        dst_device: device(&conn.dst_path),
        dst_port: conn.dst_path.clone(),
        cable_id: conn.cable_id.clone(),
        connector_type: None,
        medium: None,
        length_m: conn.length.map(fabric_model::Length::meters),
        evidence: evidence.clone(),
    }
}

fn entry_of(conn: &DesiredConn) -> crate::DesiredEntry {
    crate::DesiredEntry {
        src_path: conn.src_path.clone(),
        dst_path: conn.dst_path.clone(),
        length: conn.length,
        owner: conn.owner().map(str::to_owned),
    }
}

/// The diffs of one pair of links, or of one link on a side: what a flat reconciliation of the
/// two places says. A matched pair with the same length says nothing.
fn pair_diffs(
    a: Option<&DesiredConn>,
    b: Option<&DesiredConn>,
    evidence: &Evidence,
    lens: Lens,
    as_of: DateTime<Utc>,
) -> Vec<Diff> {
    let desired: Vec<crate::DesiredEntry> = a.map(entry_of).into_iter().collect();
    let observed: Vec<ObservedLink> = b.map(|b| observed_of(b, evidence)).into_iter().collect();
    let refs: Vec<&ObservedLink> = observed.iter().collect();
    evaluate_key(&desired, &refs, lens, as_of, None).diffs
}

thread_local! {
    static ROUTE_WALKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many placements [`route_classes`] has walked on this thread, one by one. The closed form
/// of the classes (RT-ARCH-1036 step 2) reads zero on every design.
pub fn route_walks() -> u64 {
    ROUTE_WALKS.with(|n| n.get())
}

/// The route classes of `0..len`: maximal ranges of consecutive placements whose `signature`
/// (the segments of their routes) is the same, each with its signature. Every placement is
/// asked, so an A-B-A layout is three classes; the walk is counted in [`route_walks`].
pub(crate) fn route_classes<T: PartialEq>(
    len: u128,
    signature: &mut dyn FnMut(u128) -> Result<T>,
) -> Result<Vec<(u128, u128, T)>> {
    let mut out: Vec<(u128, u128, T)> = Vec::new();
    for n in 0..len {
        ROUTE_WALKS.with(|w| w.set(w.get() + 1));
        let sig = signature(n)?;
        match out.last_mut() {
            Some((_, length, last)) if *last == sig => *length += 1,
            _ => out.push((n, 1, sig)),
        }
    }
    Ok(out)
}

/// [`route_classes`] over the placements `first..first + len` (ordinals of the non-variant
/// placements of `term`) of the cable row `row`: from the ranges the model stores when it stores
/// them, the signature asked once for the first placement of each piece (never counted as a
/// walk); otherwise by walking every placement. Pieces of equal signature that touch are one.
pub(crate) fn classes_in<T: PartialEq>(
    session: &dyn TermSession,
    term: TermKey,
    row: &str,
    first: u128,
    len: u128,
    signature: &mut dyn FnMut(u128) -> Result<T>,
) -> Result<Vec<(u128, u128, T)>> {
    let Some(ranges) = session.route_ranges(term, row)? else {
        return route_classes(len, signature);
    };
    let mut out: Vec<(u128, u128, T)> = Vec::new();
    for range in ranges {
        let start = range.start.max(first);
        let end = (range.start + range.len).min(first + len);
        if start >= end {
            continue;
        }
        let sig = signature(start - first)?;
        match out.last_mut() {
            Some((at, length, last)) if *last == sig && *at + *length == start - first => {
                *length += end - start;
            }
            _ => out.push((start - first, end - start, sig)),
        }
    }
    Ok(out)
}

/// A paired signature depends on the links owned by the cable. Without the peer ranges,
/// use one representative for a class that can prove every route has an earlier owner.
/// Compare index-stripped names strictly: the winning placement of a tied pattern may
/// change within a class.
fn unpaired_classes<T: PartialEq>(
    side: &Side<'_>,
    term: TermKey,
    row: &str,
    ranges: &[RouteRange],
    len: u128,
    reason: &str,
    signature: &mut dyn FnMut(u128) -> Result<T>,
) -> Result<Vec<(u128, u128, T)>> {
    let mut end = 0;
    let complete = ranges.iter().all(|range| {
        if range.start != end || range.len == 0 {
            return false;
        }
        let Some(next) = end.checked_add(range.len) else {
            return false;
        };
        end = next;
        true
    });
    if !complete || end != len {
        return walk_classes(row, reason, len, signature);
    }

    let mut out = Vec::new();
    for range in ranges {
        let cable = side
            .cable(term, row, range.start)
            .ok_or_else(|| anyhow::anyhow!("a route range names a placement the model lacks"))?;
        let pattern = crate::cable_pattern(&cable);
        let routes = side.session.of_cable(&cable)?;
        let earlier_owner = |route: &DesiredConn| {
            route.owner().is_some_and(|owner| {
                fabric_model::path_order::compare_paths(&crate::cable_pattern(owner), &pattern)
                    .is_lt()
            })
        };
        if routes.iter().all(earlier_owner) {
            add_class(&mut out, (range.start, range.len, signature(range.start)?));
        } else {
            for (start, length, value) in
                walk_classes(row, reason, range.len, &mut |n| signature(range.start + n))?
            {
                add_class(&mut out, (range.start + start, length, value));
            }
        }
    }
    Ok(out)
}

fn walk_classes<T: PartialEq>(
    row: &str,
    reason: &str,
    len: u128,
    signature: &mut dyn FnMut(u128) -> Result<T>,
) -> Result<Vec<(u128, u128, T)>> {
    if std::env::var("B10B_DEBUG").is_ok() {
        eprintln!("walk {reason} {row} len {len}");
    }
    route_classes(len, signature)
}

fn add_class<T: PartialEq>(out: &mut Vec<(u128, u128, T)>, (start, len, value): (u128, u128, T)) {
    if let Some((at, length, last)) = out.last_mut() {
        if *last == value && *at + *length == start {
            *length += len;
            return;
        }
    }
    out.push((start, len, value));
}

/// The route classes of `0..len` placements of `term` on `side` (row `row`) where what a
/// placement says also depends on the placement of the other model at the same path: from the
/// stored ranges of both models, cut where either changes or where an aligned span starts or ends.
/// Where peer ranges are absent, only a class proven to have no owned links can skip the walk.
pub(crate) fn paired_classes<T: PartialEq>(
    side: &Side<'_>,
    term: TermKey,
    other: &Side<'_>,
    other_term: Option<TermKey>,
    row: &str,
    len: u128,
    signature: &mut dyn FnMut(u128) -> Result<T>,
) -> Result<Vec<(u128, u128, T)>> {
    paired_classes_with(side, term, other, other_term, row, len, signature, |_| {
        Ok(None)
    })
}

fn paired_classes_with<T: PartialEq>(
    side: &Side<'_>,
    term: TermKey,
    other: &Side<'_>,
    other_term: Option<TermKey>,
    row: &str,
    len: u128,
    signature: &mut dyn FnMut(u128) -> Result<T>,
    checked: impl FnOnce(&[RouteRange]) -> Result<Option<Vec<CheckedSpan>>>,
) -> Result<Vec<(u128, u128, T)>> {
    let Some(ranges) = side.session.route_ranges(term, row)? else {
        return walk_classes(row, "no own ranges", len, signature);
    };
    let peer = other_term
        .map(|term| other.session.route_ranges(term, row))
        .transpose()?
        .flatten();
    let shared = match other_term {
        Some(other_term) => side.index.shared_placements(term, &other.index, other_term),
        None => None,
    };
    if peer.is_none()
        || shared
            .as_ref()
            .is_some_and(|shared| shared.iter().map(|span| span.len).sum::<u128>() < len)
    {
        if let Some(spans) = checked(&ranges)? {
            let mut out = Vec::new();
            let mut previous_singleton = false;
            for span in spans {
                let class = (span.start, span.len, signature(span.start)?);
                if span.singleton || previous_singleton {
                    out.push(class);
                } else {
                    add_class(&mut out, class);
                }
                previous_singleton = span.singleton;
            }
            return Ok(out);
        }
    }
    let Some(other_ranges) = peer else {
        let reason = if other_term.is_some() {
            "no other ranges"
        } else {
            "no other term"
        };
        return unpaired_classes(side, term, row, &ranges, len, reason, signature);
    };
    let mut cuts: BTreeSet<u128> = BTreeSet::new();
    cuts.insert(0);
    for r in &ranges {
        cuts.insert(r.start.min(len));
        cuts.insert((r.start + r.len).min(len));
    }
    let Some(shared) = shared else {
        return walk_classes(row, "overlapping cell paths", len, signature);
    };
    let peer_cuts: BTreeSet<_> = other_ranges
        .iter()
        .flat_map(|r| [r.start, r.start + r.len])
        .collect();
    for span in shared.iter() {
        cuts.insert(span.here.min(len));
        cuts.insert((span.here + span.len).min(len));
        for cut in peer_cuts.range(span.peer..span.peer + span.len) {
            cuts.insert((span.here + (*cut - span.peer)).min(len));
        }
    }
    let cuts: Vec<u128> = cuts.into_iter().filter(|c| *c <= len).collect();
    let mut out: Vec<(u128, u128, T)> = Vec::new();
    for (i, start) in cuts.iter().enumerate() {
        let end = cuts.get(i + 1).copied().unwrap_or(len);
        if end <= *start {
            continue;
        }
        add_class(&mut out, (*start, end - start, signature(*start)?));
    }
    Ok(out)
}

struct CheckedSpan {
    start: u128,
    len: u128,
    singleton: bool,
}

#[derive(PartialEq)]
struct PointShape {
    cables: Vec<String>,
    length: Length,
}

impl From<&CheckedRoutePoint> for PointShape {
    fn from(route: &CheckedRoutePoint) -> Self {
        Self {
            cables: route
                .cables
                .iter()
                .map(|path| crate::cable_pattern(path))
                .collect(),
            length: route.length,
        }
    }
}

#[derive(PartialEq)]
enum CounterpartChange {
    Absent(PointShape),
    Length { here: PointShape, peer: PointShape },
}

#[derive(Default, PartialEq)]
struct CounterpartChanges {
    changes: Vec<CounterpartChange>,
    // A surviving terminal with an unproved peer needs its own evaluation.
    singleton: bool,
}

fn exact_observed_length(length: Length) -> bool {
    fabric_model::numeric::positive_exact_length(length.meters()) == Some(length)
}

/// A local closed route stays below one placement of the owning term. If
/// every root namespace containing that term is empty on the peer side, the
/// whole route class has no counterpart. Only stored root cell rows are read.
fn closed_routes_have_no_peer(
    side: &Side<'_>,
    term: TermKey,
    row: &str,
    other: &Side<'_>,
) -> Result<bool> {
    if term == side.model.root {
        return Ok(false);
    }
    let scopes: BTreeSet<_> = side
        .model
        .cells_of(side.model.root)
        .iter()
        .filter(|cell| cell.child == term || side.index.below(cell.child, term) != 0)
        .map(|cell| cell.name.split('/').next().unwrap())
        .collect();
    Ok(!scopes.is_empty()
        && !scopes.contains("")
        && other.session.excludes_endpoint_root_scopes(&scopes)
        && side.session.routes_close_in_owner(term, row)?)
}

/// A complete root path cannot shadow the descendants of another root cell.
fn disjoint_root_cells(model: &Model) -> Option<BTreeMap<&str, TermKey>> {
    let cells = model.cells_of(model.root);
    let names: BTreeMap<_, _> = cells
        .iter()
        .map(|cell| (cell.name.as_str(), cell.child))
        .collect();
    (names.len() == cells.len()
        && !names.contains_key("")
        && names.keys().all(|name| {
            name.match_indices('/')
                .all(|(at, _)| !names.contains_key(&name[..at]))
        }))
    .then_some(names)
}

fn whole_route_range(ranges: &[RouteRange], len: u128) -> bool {
    matches!(ranges, [range] if range.start == 0 && range.len == len && len > 0)
}

/// Compare the closed routes at one owner. The two lengths may differ, but
/// both terms must own the same ordered links and the peer must select each
/// one when queried by its terminals.
fn closed_routes_pair(side: &Side<'_>, other: &Side<'_>, cable: &str) -> Result<bool> {
    let own = side.owned(cable)?;
    let peers = other.owned(cable)?;
    if own.is_empty() || own.len() != peers.len() {
        return Ok(false);
    }
    for (mut route, peer) in own.into_iter().zip(peers) {
        route.length = peer.length;
        if route != peer || counterpart(other, &route)?.as_ref() != Some(&peer) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Align closed routes by their root paths. Each peer term has its own
/// verified geometry, even when two terms have the same endpoint names.
fn closed_root_counterpart_spans(
    side: &Side<'_>,
    term: TermKey,
    other: &Side<'_>,
    row: &str,
    len: u128,
    ranges: &[RouteRange],
) -> Result<Option<Vec<CheckedSpan>>> {
    if term == side.model.root
        || side.is_variant(term)
        || side.index.total(term) != len
        || !whole_route_range(ranges, len)
        || !side.session.routes_close_in_owner(term, row)?
    {
        return Ok(None);
    }
    let (Some(_), Some(peer)) = (
        disjoint_root_cells(side.model),
        disjoint_root_cells(other.model),
    ) else {
        return Ok(None);
    };
    // The placement index ranks these direct children by their stored
    // root-cell ordinals. Do not re-sort their rendered paths.
    let paths: Vec<_> = side
        .model
        .cells_of(side.model.root)
        .iter()
        .filter(|cell| cell.child == term)
        .map(|cell| cell.name.as_str())
        .collect();
    if paths.len() as u128 != len {
        return Ok(None);
    }
    let absent = paths
        .iter()
        .copied()
        .filter(|path| !peer.contains_key(path))
        .map(|path| path.split('/').next().expect("nonempty root cell name"))
        .collect::<BTreeSet<_>>();
    // An alternate hierarchy in the same root namespace can still supply
    // the exact endpoint. Root-cell absence alone would not prove the gap.
    if !absent.is_empty() && !other.session.excludes_endpoint_root_scopes(&absent) {
        return Ok(None);
    }
    let mut checked = BTreeSet::new();
    let mut spans = Vec::new();
    for (rank, path) in paths.into_iter().enumerate() {
        let counterpart = peer.get(path).copied();
        if let Some(peer_term) = counterpart {
            if checked.insert(peer_term) {
                if other.is_variant(peer_term)
                    || other.index.total(peer_term) != other.count(peer_term)
                    || !other.has_row(Some(peer_term), row)
                    || !other.session.routes_close_in_owner(peer_term, row)?
                    || !other
                        .session
                        .route_ranges(peer_term, row)?
                        .is_some_and(|r| whole_route_range(&r, other.count(peer_term)))
                    || !closed_routes_pair(side, other, &format!("{path}/{row}"))?
                {
                    return Ok(None);
                }
            }
        }
        add_class(&mut spans, (rank as u128, 1, counterpart));
    }
    Ok(Some(
        spans
            .into_iter()
            .map(|(start, len, _)| CheckedSpan {
                start,
                len,
                singleton: false,
            })
            .collect(),
    ))
}

/// A closed route in a namespace without peer endpoints cannot
/// match anywhere in the other design. Assign the whole ranked interval.
fn absent_owner_ranges(
    side: &Side<'_>,
    term: TermKey,
    other: &Side<'_>,
) -> Option<BTreeMap<u128, u128>> {
    if other.session.endpoint_parts_follow_hierarchy() {
        return side.index.absent_owner_ranges(term, &other.index);
    }
    let roots: BTreeSet<_> = other
        .model
        .cells_of(other.model.root)
        .iter()
        .map(|cell| cell.name.split('/').next().unwrap())
        .collect();
    let ranges = side.index.root_scope_ranges(term)?;
    let missing: BTreeSet<_> = ranges
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| !roots.contains(name))
        .collect();
    if missing.is_empty()
        || missing.contains("")
        || !other.session.excludes_endpoint_root_scopes(&missing)
    {
        return None;
    }
    Some(
        ranges
            .into_iter()
            .filter(|(name, _)| missing.contains(name))
            .map(|(_, span)| (span.start, span.end - span.start))
            .collect(),
    )
}

/// Resolve a differently named row by its actual terminal pairs. Both
/// recipes must belong to the same placed scope and the peer row must own
/// exactly the routes selected by those terminal lookups.
fn closed_endpoint_peer(
    side: &Side<'_>,
    other: &Side<'_>,
    cable: &str,
    row: &str,
) -> Result<Option<(TermKey, String)>> {
    let mut matched = BTreeMap::new();
    for route in side.owned(cable)? {
        let Some(peer) = counterpart(other, &route)? else {
            return Ok(None);
        };
        let key = canonical_link_key(&route.src_path, &route.dst_path);
        if matched.insert(key, peer).is_some() {
            return Ok(None);
        }
    }
    let Some(owner) = matched.values().next().and_then(DesiredConn::owner) else {
        return Ok(None);
    };
    let Some((term, peer_row)) = other.owner_row(owner) else {
        return Ok(None);
    };
    let Some(scope) = cable.strip_suffix(row) else {
        return Ok(None);
    };
    if owner.strip_suffix(&peer_row) != Some(scope) {
        return Ok(None);
    }
    for route in other.owned(owner)? {
        let key = canonical_link_key(&route.src_path, &route.dst_path);
        if matched.remove(&key).as_ref() != Some(&route) {
            return Ok(None);
        }
    }
    Ok(matched.is_empty().then_some((term, peer_row)))
}

/// Align the full paths of matching route owners with the
/// shared placement index. A renamed module can have several bound terms on
/// the peer side. Qualify the two local route recipes once per term pair.
fn aligned_closed_counterparts(
    side: &Side<'_>,
    term: TermKey,
    other: &Side<'_>,
    row: &str,
    len: u128,
    ranges: &[RouteRange],
) -> Result<Option<Vec<CheckedSpan>>> {
    if !whole_route_range(ranges, len) || !side.session.routes_close_in_owner(term, row)? {
        return Ok(None);
    }

    let mut pending = BTreeMap::new();
    let mut absent = None;
    let mut result = Vec::new();
    let mut rank = 0;
    while rank < len {
        if let Some(length) = pending.remove(&rank) {
            result.push(CheckedSpan {
                start: rank,
                len: length,
                singleton: false,
            });
            rank += length;
            continue;
        }
        let Some(cable) = side.cable(term, row, rank) else {
            return Ok(None);
        };
        let (peer, peer_row, same_cable) = if let Some((peer, peer_row)) = other.owner_row(&cable) {
            if peer_row != row {
                return Ok(None);
            }
            (peer, peer_row, true)
        } else {
            let ranges = absent
                .get_or_insert_with(|| absent_owner_ranges(side, term, other).unwrap_or_default());
            if let Some(&length) = ranges.get(&rank) {
                if length > len - rank {
                    return Ok(None);
                }
                pending.insert(rank, length);
                continue;
            }
            let Some((peer, peer_row)) = closed_endpoint_peer(side, other, &cable, row)? else {
                return Ok(None);
            };
            (peer, peer_row, false)
        };
        if !other.has_row(Some(peer), &peer_row)
            || !other.session.routes_close_in_owner(peer, &peer_row)?
            || !other
                .session
                .route_ranges(peer, &peer_row)?
                .is_some_and(|ranges| whole_route_range(&ranges, other.count(peer)))
            || same_cable && !closed_routes_pair(side, other, &cable)?
        {
            return Ok(None);
        }
        let Some(shared) = side.index.shared_placements(term, &other.index, peer) else {
            return Ok(None);
        };
        // This is the first as-yet-uncovered rank. The alignment must begin
        // here, and every span must be inside the side's placement interval.
        if shared.first().is_none_or(|span| span.here != rank) {
            return Ok(None);
        }
        for span in shared.iter() {
            if span.len == 0
                || span.here >= len
                || span.len > len - span.here
                || pending.insert(span.here, span.len).is_some()
            {
                return Ok(None);
            }
        }
    }
    Ok(pending.is_empty().then_some(result))
}

/// Exact pairs from either term can establish matches or uniform length
/// conflicts. A missing endpoint part proves absence. Other surviving pairs
/// get an individual evaluation through their terminals and actual cable owner.
fn checked_counterpart_spans(
    side: &Side<'_>,
    term: TermKey,
    other: &Side<'_>,
    row: &str,
    len: u128,
    ranges: &[RouteRange],
) -> Result<Option<Vec<CheckedSpan>>> {
    let mut end = 0;
    for range in ranges {
        if range.start != end || range.len == 0 {
            return Ok(None);
        }
        end += range.len;
    }
    if end != len || ranges.is_empty() {
        return Ok(None);
    }
    if closed_routes_have_no_peer(side, term, row, other)? {
        return Ok(Some(
            ranges
                .iter()
                .map(|range| CheckedSpan {
                    start: range.start,
                    len: range.len,
                    singleton: false,
                })
                .collect(),
        ));
    }
    if let Some(spans) = closed_root_counterpart_spans(side, term, other, row, len, ranges)? {
        return Ok(Some(spans));
    }
    if let Some(spans) = aligned_closed_counterparts(side, term, other, row, len, ranges)? {
        return Ok(Some(spans));
    }
    let Some(points) = side.session.checked_route_points(term, row)? else {
        return Ok(None);
    };
    let peer_points = || -> Result<_> {
        let mut routes: BTreeMap<crate::LinkKey, Option<CheckedRoutePoint>> = BTreeMap::new();
        for (owner, name) in crate::term_delta::placed_cable_rows(other.model) {
            if name != row {
                continue;
            }
            if let Some(points) = other.session.checked_route_points(owner, row)? {
                for route in points.into_values().flatten() {
                    let key = canonical_link_key(&route.ends[0], &route.ends[1]);
                    routes
                        .entry(key)
                        .and_modify(|prior| {
                            if prior.as_ref() != Some(&route) {
                                *prior = None;
                            }
                        })
                        .or_insert(Some(route));
                }
            }
        }
        Ok(routes)
    };
    let mut peer = None;
    let mut changes = BTreeMap::new();
    for (cable, routes) in points {
        let mut change = CounterpartChanges::default();
        for route in routes {
            if crate::owner_cable(&route.cables) != Some(&cable) {
                continue;
            }
            if !other.session.has_route_endpoint_part(&route.ends[0])?
                || !other.session.has_route_endpoint_part(&route.ends[1])?
            {
                change
                    .changes
                    .push(CounterpartChange::Absent(PointShape::from(&route)));
                continue;
            }
            let peers = match &mut peer {
                Some(peers) => peers,
                None => peer.insert(peer_points()?),
            };
            let key = canonical_link_key(&route.ends[0], &route.ends[1]);
            if let Some(Some(peer)) = peers.get(&key) {
                if exact_observed_length(route.length) && exact_observed_length(peer.length) {
                    if peer.length != route.length {
                        change.changes.push(CounterpartChange::Length {
                            here: PointShape::from(&route),
                            peer: PointShape::from(peer),
                        });
                    }
                    continue;
                }
            }
            change.singleton = true;
        }
        if change != CounterpartChanges::default() {
            let context = cable
                .strip_suffix(row)
                .context("a stored cable owns its row")?
                .trim_end_matches('/');
            let names: Vec<_> = context.split('/').map(str::to_owned).collect();
            let Some(at) = side.ordinal(term, &names) else {
                return Ok(None);
            };
            changes.insert(at, change);
        }
    }

    // Gaps between explicit changes are unchanged. Split at each change in
    // the checked signature and isolate exceptions.
    let same = CounterpartChanges::default();
    let mut proof = Vec::new();
    for range in ranges {
        let end = range.start + range.len;
        let mut cursor = range.start;
        let mut current: Option<&CounterpartChanges> = None;
        let mut push = |start: u128, len: u128, change| {
            let change: &CounterpartChanges = change;
            if change.singleton || current != Some(change) {
                proof.push(CheckedSpan {
                    start,
                    len,
                    singleton: change.singleton,
                });
            } else {
                proof.last_mut().unwrap().len += len;
            }
            current = Some(change);
        };
        for (&at, change) in changes.range(range.start..end) {
            if cursor < at {
                push(cursor, at - cursor, &same);
            }
            push(at, 1, change);
            cursor = at + 1;
        }
        if cursor < end {
            push(cursor, end - cursor, &same);
        }
    }
    Ok(Some(proof))
}

/// What a link says about its route: the cables it runs with their generate indices taken out,
/// and its length.
pub fn shape_of(conn: &DesiredConn) -> String {
    format!(
        "{}|{:?}",
        conn.cables
            .iter()
            .map(|c| crate::cable_pattern(c))
            .collect::<Vec<_>>()
            .join(","),
        conn.length
    )
}

/// What a span of placements stands for in a plan between two models.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The placements of the desired model: what its links say against the observed model's
    /// (a link the other lacks, or has with another length).
    Desired,
    /// The placements of the observed model whose links the desired model lacks.
    Observed,
}

struct Span {
    kind: Kind,
    id: String,
    row: String,
    /// The ordinal of the first placement, in the model of its side.
    ordinal: u128,
    len: u128,
}

/// The link of `side` with the same canonical key as `conn`, whoever owns it.
fn counterpart(side: &Side<'_>, conn: &DesiredConn) -> Result<Option<DesiredConn>> {
    let key = canonical_link_key(&conn.src_path, &conn.dst_path);
    Ok(side
        .session
        .at_port(&conn.src_path)?
        .into_iter()
        .find(|c| canonical_link_key(&c.src_path, &c.dst_path) == key))
}

/// Closed connections can be rewired without changing the cables' own terms.
/// An otherwise identical layout lets the one edited scope identify the exact
/// route owners through the changed nets in its single placement.
fn rewired_scope_owners(a: &Side<'_>, b: &Side<'_>) -> Result<Option<(Vec<String>, Vec<String>)>> {
    let (a_model, b_model) = (a.model, b.model);
    if a_model.rows.keys().ne(b_model.rows.keys()) {
        return Ok(None);
    }
    let mut changes = a_model
        .rows
        .iter()
        .zip(b_model.rows.values())
        .filter(|((_, before), after)| *before != *after);
    let Some(((net, before), after)) = changes.next() else {
        return Ok(None);
    };
    let term = net.term;
    if net.table != Table::Nets
        || changes.next().is_some()
        || before.get("kind") != after.get("kind")
        || a.is_variant(term)
        || b.is_variant(term)
        || a.index.total(term) != 1
        || b.index.total(term) != 1
        || a_model.root != b_model.root
        || a_model.root_facts != b_model.root_facts
        || a_model.terms != b_model.terms
        || a_model.placement_counts != b_model.placement_counts
        || a_model.variant_contexts != b_model.variant_contexts
        || a_model.contexts != b_model.contexts
        || a_model.context_overrides != b_model.context_overrides
        || a_model.placement_overrides != b_model.placement_overrides
        || a_model.placements != b_model.placements
        || a_model.cells.keys().ne(b_model.cells.keys())
        || a_model
            .cells
            .values()
            .zip(b_model.cells.values())
            .any(|(a, b)| {
                a.iter()
                    .map(|cell| {
                        (
                            &cell.name,
                            cell.child,
                            &cell.specification,
                            &cell.original_module,
                        )
                    })
                    .ne(b.iter().map(|cell| {
                        (
                            &cell.name,
                            cell.child,
                            &cell.specification,
                            &cell.original_module,
                        )
                    }))
            })
    {
        return Ok(None);
    }
    let Some(scope) = a.context(term, 0) else {
        return Ok(None);
    };
    let scope = scope.join("/");
    let Some(desired) = a.session.rewired_scope_owners(term, &scope, after)? else {
        return Ok(None);
    };
    Ok(b.session
        .rewired_scope_owners(term, &scope, before)?
        .map(|observed| (desired, observed)))
}

/// Link moves name both exact port addresses at each individual placement.
fn relate_explicit_link_changes(diffs: &mut [Diff]) {
    let mut singles: Vec<_> = diffs
        .iter()
        .enumerate()
        .filter_map(|(index, diff)| {
            let (src, dst) = match diff {
                Diff::Missing {
                    desired_src,
                    desired_dst,
                    run: None,
                    ..
                } => (desired_src, desired_dst),
                Diff::Unexpected {
                    observed_src,
                    observed_dst,
                    run: None,
                    ..
                } => (observed_src, observed_dst),
                _ => return None,
            };
            Some((index, canonical_link_key(src, dst), diff))
        })
        .collect();
    singles.sort_unstable_by(|a, b| a.1.cmp(&b.1));
    let notes = crate::related_port_notes(&singles.iter().map(|entry| entry.2).collect::<Vec<_>>());
    let indices: Vec<_> = singles.into_iter().map(|entry| entry.0).collect();
    for (index, related) in notes {
        crate::append_related_note(&mut diffs[indices[index]], related);
    }
}

/// Reconcile the design `observed` against the design `desired`, term by term: what the two
/// models' cable rows say differently, as runs over placements, with the same words and the same
/// order a flat reconciliation of the two designs gives once the runs are unfolded
/// ([`unfold_plan`]). The placements of the two models are paired by the path of their links,
/// as a flat reconciliation pairs them, never by position; a row that changed (or that owns a
/// route through one that changed) is walked placement by placement ([`route_walks`]) and cut
/// into the classes of its routes.
pub fn diff_terms(
    desired: &dyn TermResolver,
    observed: &dyn TermResolver,
    evidence: &Evidence,
    options: &ReconcileOptions,
    link_scope: ReconcileLinkScope,
    as_of: DateTime<Utc>,
) -> Result<ReconcilePlan> {
    let (a, b) = (Side::new(desired), Side::new(observed));
    let scoped_nvlink =
        link_scope == ReconcileLinkScope::ExternalOnly && a.session.can_exclude_nvlink();
    let skip = |x: &str, y: &str| -> Result<bool> {
        Ok(scoped_nvlink && a.session.is_nvlink(x)? && a.session.is_nvlink(y)?)
    };
    let (ids_a, ids_b) = (
        crate::term_delta::identities(a.model),
        crate::term_delta::identities(b.model),
    );
    let names = (
        crate::term_delta::identities_by_term(a.model),
        crate::term_delta::identities_by_term(b.model),
    );
    // The rows that may say something: those that differ between the two models, and the rows of
    // the cables that own the routes through them.
    let delta = crate::term_delta::structural_delta_of_terms(a.model, b.model);
    let mut rows: BTreeSet<(String, String)> = BTreeSet::new();
    for run in delta
        .runs_added
        .iter()
        .chain(&delta.runs_removed)
        .chain(&delta.runs_changed)
    {
        rows.insert((run.term.clone(), run.row.clone()));
    }
    let rewired = if rows.is_empty() {
        rewired_scope_owners(&a, &b)?
    } else {
        None
    };
    // Count the missing links before applying the observed-only disclosure rule.
    let diff_lens = if rewired.is_some() && options.lens == Lens::ObservedOnly {
        Lens::Mixed
    } else {
        options.lens
    };
    let seeds: Vec<(String, String)> = rows.iter().cloned().collect();
    for (id, row) in &seeds {
        for (side, ids, rev) in [(&a, &ids_a, &names.0), (&b, &ids_b, &names.1)] {
            let Some(term) = ids.get(id).copied() else {
                continue;
            };
            if !side.has_row(Some(term), row) {
                continue;
            }
            if let Some(owners) = side.session.route_rows(term, row)? {
                for (owner_term, owner_row) in owners {
                    rows.insert((rev.get(&owner_term).cloned().unwrap_or_default(), owner_row));
                }
                continue;
            }
            let mut owners_at = |n: u128| -> Result<BTreeSet<(String, String)>> {
                let mut set = BTreeSet::new();
                let Some(cable) = side.cable(term, row, n) else {
                    return Ok(set);
                };
                for conn in side.session.of_cable(&cable)? {
                    if let Some((t, r)) = conn.owner().and_then(|o| side.owner_row(o)) {
                        set.insert((rev.get(&t).cloned().unwrap_or_default(), r));
                    }
                }
                Ok(set)
            };
            for (_, _, set) in classes_in(
                &*side.session,
                term,
                row,
                0,
                side.count(term),
                &mut owners_at,
            )? {
                rows.extend(set);
            }
        }
    }

    let owners: std::cell::RefCell<BTreeMap<crate::LinkKey, String>> = Default::default();
    let owned = |side: &Side<'_>, cable: &str, own: bool| -> Result<Vec<DesiredConn>> {
        let mut out = Vec::new();
        for conn in side.owned(cable)? {
            if !skip(&conn.src_path, &conn.dst_path)? {
                if own {
                    owners.borrow_mut().insert(
                        canonical_link_key(&conn.src_path, &conn.dst_path),
                        cable.to_owned(),
                    );
                }
                out.push(conn);
            }
        }
        Ok(out)
    };
    // What a placement of a span says: the diffs of its links, as (on the observed side, diff).
    let said = |span: &Span, n: u128| -> Result<Vec<(bool, Diff)>> {
        let mut out = Vec::new();
        match span.kind {
            Kind::Desired => {
                let Some(cable) = ids_a
                    .get(&span.id)
                    .and_then(|t| a.cable(*t, &span.row, span.ordinal + n))
                else {
                    return Ok(out);
                };
                for conn in owned(&a, &cable, true)? {
                    let partner = counterpart(&b, &conn)?;
                    for d in pair_diffs(Some(&conn), partner.as_ref(), evidence, diff_lens, as_of) {
                        out.push((false, d));
                    }
                }
            }
            Kind::Observed => {
                let Some(cable) = ids_b
                    .get(&span.id)
                    .and_then(|t| b.cable(*t, &span.row, span.ordinal + n))
                else {
                    return Ok(out);
                };
                for conn in owned(&b, &cable, false)? {
                    if counterpart(&a, &conn)?.is_none() {
                        for d in pair_diffs(None, Some(&conn), evidence, diff_lens, as_of) {
                            out.push((true, d));
                        }
                    }
                }
            }
        }
        Ok(out)
    };
    // One placement's visible route changes and its undisclosed missing links.
    #[derive(Default, PartialEq)]
    struct DiffShape {
        visible: Vec<String>,
        hidden_missing: usize,
    }
    let shapes = |span: &Span, n: u128| -> Result<DiffShape> {
        let mut shape = DiffShape::default();
        match span.kind {
            Kind::Desired => {
                let Some(cable) = ids_a
                    .get(&span.id)
                    .and_then(|t| a.cable(*t, &span.row, span.ordinal + n))
                else {
                    return Ok(shape);
                };
                for conn in owned(&a, &cable, true)? {
                    let partner = counterpart(&b, &conn)?;
                    if partner.is_none() && options.lens == Lens::ObservedOnly {
                        shape.hidden_missing += 1;
                        continue;
                    }
                    let diffs =
                        pair_diffs(Some(&conn), partner.as_ref(), evidence, options.lens, as_of);
                    if !diffs.is_empty() {
                        shape.visible.push(format!(
                            "d|{}|{}|{:?}",
                            shape_of(&conn),
                            partner.as_ref().map_or_else(String::new, shape_of),
                            diffs.iter().map(std::mem::discriminant).collect::<Vec<_>>()
                        ));
                    }
                }
            }
            Kind::Observed => {
                let Some(cable) = ids_b
                    .get(&span.id)
                    .and_then(|t| b.cable(*t, &span.row, span.ordinal + n))
                else {
                    return Ok(shape);
                };
                for conn in owned(&b, &cable, false)? {
                    if counterpart(&a, &conn)?.is_none() {
                        shape.visible.push(format!("o|{}", shape_of(&conn)));
                    }
                }
            }
        }
        Ok(shape)
    };

    let mut spans: Vec<Span> = Vec::new();
    let mut hidden_missing = 0usize;
    if let Some((desired, observed)) = &rewired {
        for (kind, side, identities, cables) in [
            (Kind::Desired, &a, &names.0, desired),
            (Kind::Observed, &b, &names.1, observed),
        ] {
            for cable in cables {
                let (term, row) = side.owner_row(cable).ok_or_else(|| {
                    anyhow::anyhow!("a rewired route has no owner row for cable {cable}")
                })?;
                let context = cable
                    .strip_suffix(&row)
                    .expect("the owner row is the cable name in its parent")
                    .trim_end_matches('/');
                let names = context.split('/').map(str::to_owned).collect::<Vec<_>>();
                let ordinal = side.ordinal(term, &names).ok_or_else(|| {
                    anyhow::anyhow!("a rewired route has no owner placement for cable {cable}")
                })?;
                spans.push(Span {
                    kind,
                    id: identities[&term].clone(),
                    row,
                    ordinal,
                    len: 1,
                });
            }
        }
    }
    for (id, row) in &rows {
        for (kind, side, ids) in [(Kind::Desired, &a, &ids_a), (Kind::Observed, &b, &ids_b)] {
            let Some(term) = ids.get(id).copied() else {
                continue;
            };
            if !side.has_row(Some(term), row) {
                continue;
            }
            let whole = Span {
                kind,
                id: id.clone(),
                row: row.clone(),
                ordinal: 0,
                len: side.count(term),
            };
            let mut signature = |n: u128| shapes(&whole, n);
            let (other, other_ids) = if kind == Kind::Desired {
                (&b, &ids_b)
            } else {
                (&a, &ids_a)
            };
            let classes = paired_classes_with(
                side,
                term,
                other,
                other_ids.get(id).copied(),
                row,
                whole.len,
                &mut signature,
                |ranges| {
                    if scoped_nvlink {
                        Ok(None)
                    } else {
                        checked_counterpart_spans(side, term, other, row, whole.len, ranges)
                    }
                },
            )?;
            for (start, len, shape) in classes {
                let count = usize::try_from(len).unwrap_or(usize::MAX);
                hidden_missing =
                    hidden_missing.saturating_add(shape.hidden_missing.saturating_mul(count));
                if !shape.visible.is_empty() {
                    spans.push(Span {
                        kind,
                        id: id.clone(),
                        row: row.clone(),
                        ordinal: start,
                        len,
                    });
                }
            }
        }
    }

    let mut diffs: Vec<Diff> = Vec::new();
    for span in &spans {
        for (on_observed, mut diff) in said(span, 0)? {
            if span.len > 1 {
                let (side, ids) = if on_observed {
                    (&b, &ids_b)
                } else {
                    (&a, &ids_a)
                };
                let context = ids
                    .get(&span.id)
                    .and_then(|t| side.context(*t, span.ordinal))
                    .unwrap_or_default();
                let run = Some(LinkRun {
                    term: span.id.clone(),
                    row: span.row.clone(),
                    context,
                    count: u64::try_from(span.len).unwrap_or(u64::MAX),
                });
                match &mut diff {
                    Diff::Missing {
                        description,
                        run: r,
                        ..
                    }
                    | Diff::Unexpected {
                        description,
                        run: r,
                        ..
                    }
                    | Diff::Conflict {
                        description,
                        run: r,
                        ..
                    } => {
                        description.push_str(&format!(" x {}", span.len));
                        *r = run;
                    }
                    Diff::Stale { .. } => {}
                }
            }
            diffs.push(diff);
        }
    }
    if rewired.is_some() && options.lens == Lens::ObservedOnly {
        let len = diffs.len();
        diffs.retain(|diff| !matches!(diff, Diff::Missing { .. }));
        hidden_missing += len - diffs.len();
    }
    relate_explicit_link_changes(&mut diffs);
    crate::order_diffs(&mut diffs, &|x, y| {
        owners.borrow().get(&canonical_link_key(x, y)).cloned()
    });

    // Ownership can change by context even for one cable row. Count one representative
    // per proven route class, just as the diff runs do.
    let total = |side: &Side<'_>, observed_side: bool| -> Result<usize> {
        let mut n = 0usize;
        for (term, row) in crate::term_delta::placed_cable_rows(side.model) {
            let len = side.count(term);
            let mut owned_count = |ordinal: u128| -> Result<usize> {
                let cable = side.cable(term, row, ordinal).ok_or_else(|| {
                    anyhow::anyhow!("a cable row names a placement the model lacks")
                })?;
                Ok(owned(side, &cable, false)?.len())
            };
            if len == 1 {
                n += owned_count(0)?;
                continue;
            }
            if len == 0 {
                continue;
            }
            let classes = if observed_side && scoped_nvlink {
                // The desired side supplies the NVLink scope even for an observed-only link.
                let desired_term = names.1.get(&term).and_then(|id| ids_a.get(id)).copied();
                paired_classes(side, term, &a, desired_term, row, len, &mut owned_count)?
            } else {
                classes_in(&*side.session, term, row, 0, len, &mut owned_count)?
            };
            for (_, count, per) in classes {
                n += per * usize::try_from(count).unwrap_or(usize::MAX);
            }
        }
        Ok(n)
    };
    let weight = |diff: &Diff| match diff {
        Diff::Missing { run: Some(r), .. }
        | Diff::Unexpected { run: Some(r), .. }
        | Diff::Conflict { run: Some(r), .. } => r.count as usize,
        _ => 1,
    };
    let count =
        |pick: fn(&Diff) -> bool| diffs.iter().filter(|d| pick(d)).map(weight).sum::<usize>();
    let (total_desired, total_observed) = (total(&a, false)?, total(&b, true)?);
    let missing = count(|d| matches!(d, Diff::Missing { .. }));
    let conflicts = count(|d| matches!(d, Diff::Conflict { .. }));
    let summary = DiffSummary {
        missing,
        unexpected: count(|d| matches!(d, Diff::Unexpected { .. })),
        conflicts,
        stale: count(|d| matches!(d, Diff::Stale { .. })),
        matched: total_desired
            .saturating_sub(missing)
            .saturating_sub(hidden_missing)
            .saturating_sub(conflicts),
        total_desired,
        total_observed,
    };
    Ok(ReconcilePlan {
        generated_at: as_of,
        lens: options.lens,
        diffs,
        summary,
    })
}

// ─── Unfolding ───────────────────────────────────────────────────

/// One diff waiting in the merge of [`Unfold`]: the key it is ordered by, and its cursor.
struct Entry {
    key: (String, u8, String),
    cursor: usize,
}

impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Entry {
    /// Reversed, so that the heap gives the first in the order of the plan.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        crate::compare_keys(&other.key, &self.key).then_with(|| other.cursor.cmp(&self.cursor))
    }
}

/// A run being stepped through.
struct RunCursor {
    /// 0: placements of the desired model (Missing, Conflict); 1: of the observed model.
    kind: u8,
    term: TermKey,
    row: String,
    /// The ordinal of the first placement, in the model of its side.
    ordinal: u128,
    count: u128,
    next: u128,
    /// The position of the run's diff among the diffs of one placement.
    at: usize,
    evidence: Option<Evidence>,
    drift_run: Arc<LinkRun>,
}

enum Cursor {
    Single(Option<Diff>),
    Run(RunCursor),
}

/// The diffs of a plan with every run unfolded to its members, in the order of the plan: the
/// exact diffs a flat reconciliation lists. A heap holds one cursor per run and the singles,
/// keyed by the order of [`crate::compare_subjects`], and each run steps by placement ordinal, so
/// N diffs out of R runs cost N log R time and R memory.
pub struct Unfold<'a> {
    a: Option<Side<'a>>,
    b: Option<Side<'a>>,
    lens: Lens,
    link_scope: ReconcileLinkScope,
    as_of: DateTime<Utc>,
    ids_a: BTreeMap<String, TermKey>,
    ids_b: BTreeMap<String, TermKey>,
    /// The owner cable of each desired link of a sheet, for the order of its singles.
    sheet_owners: BTreeMap<crate::LinkKey, String>,
    cursors: Vec<Cursor>,
    heap: std::collections::BinaryHeap<Entry>,
    failed: bool,
}

/// Unfold `plan`, whose runs name placements of `desired`'s model (and of `observed`'s for the
/// diffs of the observed side of a plan between two models), under the link scope the plan was
/// made with.
pub fn unfold_plan<'a>(
    plan: &'a ReconcilePlan,
    desired: &'a dyn TermResolver,
    observed: Option<&'a dyn TermResolver>,
    link_scope: ReconcileLinkScope,
) -> Result<Unfold<'a>> {
    let mut unfold = Unfold {
        a: Some(Side::new(desired)),
        b: observed.map(Side::new),
        lens: plan.lens,
        link_scope,
        as_of: plan.generated_at,
        ids_a: crate::term_delta::identities(desired.model()),
        ids_b: observed
            .map(|b| crate::term_delta::identities(b.model()))
            .unwrap_or_default(),
        sheet_owners: BTreeMap::new(),
        cursors: Vec::new(),
        heap: std::collections::BinaryHeap::new(),
        failed: false,
    };
    for diff in &plan.diffs {
        unfold.add(diff)?;
    }
    Ok(unfold)
}

/// Unfold a plan of a cut sheet against a model (`reconcile_against_terms`): its runs are the
/// links of `observed`'s placements that no sheet row touches.
pub fn unfold_plan_against_terms<'a>(
    plan: &'a ReconcilePlan,
    desired: &fabric_model::FabricDef,
    observed: &'a dyn TermResolver,
    link_scope: ReconcileLinkScope,
) -> Result<Unfold<'a>> {
    let mut sheet_owners = BTreeMap::new();
    for conn in &desired.connections {
        if let Some(owner) = crate::owner_cable(&conn.segment_cable_ids) {
            sheet_owners
                .entry(canonical_link_key(&conn.src_path, &conn.dst_path))
                .or_insert_with(|| owner.clone());
        }
    }
    let mut unfold = Unfold {
        a: None,
        b: Some(Side::new(observed)),
        lens: plan.lens,
        link_scope,
        as_of: plan.generated_at,
        ids_a: BTreeMap::new(),
        ids_b: crate::term_delta::identities(observed.model()),
        sheet_owners,
        cursors: Vec::new(),
        heap: std::collections::BinaryHeap::new(),
        failed: false,
    };
    for diff in &plan.diffs {
        unfold.add(diff)?;
    }
    Ok(unfold)
}

impl<'a> Unfold<'a> {
    fn owner_of(&self, src: &str, dst: &str) -> Option<String> {
        let key = canonical_link_key(src, dst);
        let Some(a) = self.a.as_ref() else {
            return self.sheet_owners.get(&key).cloned();
        };
        a.session
            .at_port(src)
            .ok()?
            .into_iter()
            .find(|c| canonical_link_key(&c.src_path, &c.dst_path) == key)
            .and_then(|c| c.owner().map(str::to_owned))
    }

    fn skipped(&self, conn: &DesiredConn) -> Result<bool> {
        let Some(a) = &self.a else { return Ok(false) };
        Ok(self.link_scope == ReconcileLinkScope::ExternalOnly
            && a.session.is_nvlink(&conn.src_path)?
            && a.session.is_nvlink(&conn.dst_path)?)
    }

    /// The diffs of placement `run.next` of a run, in their order, and the cable that owns them
    /// on the desired side.
    fn diffs_of(&self, run: &RunCursor) -> Result<(Vec<Diff>, Option<String>)> {
        let evidence = run
            .evidence
            .clone()
            .unwrap_or_else(|| Evidence::import_now("unfold"));
        let mut out = Vec::new();
        let place = || anyhow::anyhow!("a run names a placement the model lacks");
        if run.kind == 0 {
            let a = self
                .a
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("a run of the desired model needs its resolver"))?;
            let cable = a
                .cable(run.term, &run.row, run.ordinal + run.next)
                .ok_or_else(place)?;
            for conn in a.owned(&cable)? {
                if self.skipped(&conn)? {
                    continue;
                }
                let partner = match &self.b {
                    Some(b) => counterpart(b, &conn)?,
                    None => None,
                };
                out.extend(pair_diffs(
                    Some(&conn),
                    partner.as_ref(),
                    &evidence,
                    self.lens,
                    self.as_of,
                ));
            }
            return Ok((out, Some(cable)));
        }
        let b = self
            .b
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("a run of the observed model needs its resolver"))?;
        let cable = b
            .cable(run.term, &run.row, run.ordinal + run.next)
            .ok_or_else(place)?;
        for conn in b.owned(&cable)? {
            if self.skipped(&conn)? {
                continue;
            }
            let lacking = match &self.a {
                Some(a) => counterpart(a, &conn)?.is_none(),
                None => true,
            };
            if lacking {
                out.extend(pair_diffs(
                    None,
                    Some(&conn),
                    &evidence,
                    self.lens,
                    self.as_of,
                ));
            }
        }
        Ok((out, None))
    }

    fn member(&self, run: &RunCursor) -> Result<(Diff, Option<String>)> {
        let (diffs, cable) = self.diffs_of(run)?;
        let diff = diffs
            .into_iter()
            .nth(run.at)
            .ok_or_else(|| anyhow::anyhow!("a placement of a run says less than its first"))?;
        Ok((diff, cable))
    }

    fn key_of(&self, diff: &Diff, cable: Option<String>) -> (String, u8, String) {
        crate::diff_order_key(diff, &|_, _| cable.clone())
    }

    fn add(&mut self, diff: &Diff) -> Result<()> {
        let id = self.cursors.len();
        let (link_run, kind, src, dst, evidence) = match diff {
            Diff::Missing {
                run: Some(r),
                desired_src,
                desired_dst,
                ..
            } => (r, 0u8, desired_src, desired_dst, None),
            Diff::Conflict {
                run: Some(r),
                desired_src,
                desired_dst,
                evidence,
                ..
            } => (r, 0, desired_src, desired_dst, Some(evidence.clone())),
            Diff::Unexpected {
                run: Some(r),
                observed_src,
                observed_dst,
                evidence,
                ..
            } => (r, 1, observed_src, observed_dst, Some(evidence.clone())),
            _ => {
                let key = crate::diff_order_key(diff, &|x, y| self.owner_of(x, y));
                self.cursors.push(Cursor::Single(Some(diff.clone())));
                self.heap.push(Entry { key, cursor: id });
                return Ok(());
            }
        };
        let (side, ids) = if kind == 1 {
            (
                self.b.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("a run of the observed model needs its resolver")
                })?,
                &self.ids_b,
            )
        } else {
            (
                self.a.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("a run of the desired model needs its resolver")
                })?,
                &self.ids_a,
            )
        };
        let term = ids
            .get(&link_run.term)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("a run names the term {}", link_run.term))?;
        let ordinal = side
            .ordinal(term, &link_run.context)
            .ok_or_else(|| anyhow::anyhow!("a run names a placement the model lacks"))?;
        let mut run = RunCursor {
            kind,
            term,
            row: link_run.row.clone(),
            ordinal,
            count: u128::from(link_run.count),
            next: 0,
            at: 0,
            evidence,
            drift_run: Arc::new(link_run.clone()),
        };
        // The position of the run's first diff among the diffs of its first placement.
        let key = canonical_link_key(src, dst);
        let (first, _) = self.diffs_of(&run)?;
        run.at = first
            .iter()
            .position(|d| match d {
                Diff::Missing {
                    desired_src,
                    desired_dst,
                    ..
                }
                | Diff::Conflict {
                    desired_src,
                    desired_dst,
                    ..
                } => canonical_link_key(desired_src, desired_dst) == key,
                Diff::Unexpected {
                    observed_src,
                    observed_dst,
                    ..
                } => canonical_link_key(observed_src, observed_dst) == key,
                Diff::Stale { .. } => false,
            })
            .ok_or_else(|| anyhow::anyhow!("the first diff of a run is not in its placement"))?;
        let (member, cable) = self.member(&run)?;
        let key = self.key_of(&member, cable);
        self.cursors.push(Cursor::Run(run));
        self.heap.push(Entry { key, cursor: id });
        Ok(())
    }

    fn step(&mut self) -> Result<Option<UnfoldedDiff>> {
        let Some(entry) = self.heap.pop() else {
            return Ok(None);
        };
        let id = entry.cursor;
        match &self.cursors[id] {
            Cursor::Single(_) => {
                let Cursor::Single(diff) = &mut self.cursors[id] else {
                    unreachable!()
                };
                Ok(diff.take().map(|diff| (diff, None)))
            }
            Cursor::Run(run) => {
                let (member, _) = self.member(run)?;
                let drift_run = Arc::clone(&run.drift_run);
                if run.next + 1 < run.count {
                    let advanced = RunCursor {
                        kind: run.kind,
                        term: run.term,
                        row: run.row.clone(),
                        ordinal: run.ordinal,
                        count: run.count,
                        next: run.next + 1,
                        at: run.at,
                        evidence: run.evidence.clone(),
                        drift_run: Arc::clone(&drift_run),
                    };
                    let (upcoming, cable) = self.member(&advanced)?;
                    let key = self.key_of(&upcoming, cable);
                    self.cursors[id] = Cursor::Run(advanced);
                    self.heap.push(Entry { key, cursor: id });
                }
                Ok(Some((member, Some(drift_run))))
            }
        }
    }
}

/// A concrete diff and the structural identity carried by its approved run.
pub type UnfoldedDiff = (Diff, Option<Arc<LinkRun>>);

impl<'a> Unfold<'a> {
    /// Stream each concrete diff with the run identity needed to classify its scope.
    pub fn with_run_identity(mut self) -> impl Iterator<Item = Result<UnfoldedDiff>> + 'a {
        let names: BTreeMap<_, _> = self
            .ids_a
            .iter()
            .map(|(identity, term)| (*term, identity.clone()))
            .collect();
        std::iter::from_fn(move || {
            self.next_member().map(|member| {
                let (diff, run) = member?;
                let run = match run {
                    Some(run) => Some(run),
                    None => self.single_run_identity(&diff, &names)?.map(Arc::new),
                };
                Ok((diff, run))
            })
        })
    }

    /// The owning row is still present when an approved plan needs only a single diff from it.
    fn single_run_identity(
        &self,
        diff: &Diff,
        names: &BTreeMap<TermKey, String>,
    ) -> Result<Option<LinkRun>> {
        let (Diff::Missing {
            desired_src,
            desired_dst,
            ..
        }
        | Diff::Conflict {
            desired_src,
            desired_dst,
            ..
        }) = diff
        else {
            return Ok(None);
        };
        let Some(side) = &self.a else {
            return Ok(None);
        };
        let key = canonical_link_key(desired_src, desired_dst);
        let connections = side.session.at_port(desired_src)?;
        let Some(owner) = connections
            .iter()
            .find(|conn| canonical_link_key(&conn.src_path, &conn.dst_path) == key)
            .and_then(DesiredConn::owner)
        else {
            return Ok(None);
        };
        let Some((term, row)) = side.owner_row(owner) else {
            return Ok(None);
        };
        let Some(identity) = names.get(&term) else {
            return Ok(None);
        };
        let context = owner
            .strip_suffix(&row)
            .unwrap_or_default()
            .trim_end_matches('/')
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned)
            .collect();
        Ok(Some(LinkRun {
            term: identity.clone(),
            row,
            context,
            count: 1,
        }))
    }

    fn next_member(&mut self) -> Option<Result<UnfoldedDiff>> {
        if self.failed {
            return None;
        }
        match self.step() {
            Ok(diff) => diff.map(Ok),
            Err(error) => {
                self.failed = true;
                Some(Err(error))
            }
        }
    }
}

impl Iterator for Unfold<'_> {
    type Item = Result<Diff>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_member()
            .map(|member| member.map(|(diff, _)| diff))
    }
}
