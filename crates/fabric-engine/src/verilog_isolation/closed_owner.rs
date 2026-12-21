//! Independent copies of an electrically closed plane owner.
//!
//! The relative topology and every cut are judged once. The public rows retain
//! placed coordinates and the same global names, pair counts and sample order.

use super::{
    analyze_route_topology, listed_term_claims, packet_terminal_paths, plane_members,
    shared_finding, ContractSpec, Element, PlaneSpec, RouteSeeds,
};
use crate::build::{
    flat_order::{DeviceInfo, Seq},
    internal::LocalPin,
    placement_runs::{count, Context as PlacementRange},
    routes::{ModelSource, PanelWires},
    wiring::{closed_lanes::ClosedLanes, render_chain, terms_along, Pinned, Structure, WireSource},
    LocalCell,
};
use anyhow::{Context, Result};
use fabric_model::{
    isolation::{ContractRecord, IsolationFinding, IsolationFindingKind},
    normalized::{Model, TermKey},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Verdict = (Vec<IsolationFinding>, ContractRecord);

thread_local! {
    static OWNER_ATTEMPTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn attempts() -> usize {
    OWNER_ATTEMPTS.with(std::cell::Cell::get)
}

#[derive(Default)]
pub(super) struct Evidence {
    pub(super) capture_branch: bool,
    pub(super) scalar_links: BTreeMap<[String; 2], String>,
    pub(super) native_crossbars: BTreeMap<String, BTreeSet<usize>>,
    pub(super) native_switches: BTreeMap<String, BTreeSet<usize>>,
    pub(super) branch: Option<super::open_owner::parent::Branch>,
    pub(super) thresholds: super::ThresholdFindings,
    pub(super) shared: Vec<Shared>,
    pub(super) crossing: Vec<Crossing>,
    pub(super) plane_endpoints: Vec<BTreeSet<String>>,
    pub(super) switch_anchored_routes: bool,
    pub(super) direct_scalar_routes: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum RoutePhase {
    Direct,
    Panel,
}

impl RoutePhase {
    pub(super) fn of(segments: &[String]) -> Self {
        // The route writer starts with one row per cable lane. Its panel composer
        // keeps direct rows first, then emits complete paths through a panel.
        // An emitted panel path must leave its first cable through a panel
        // and traverse at least one further cable.
        if segments.len() > 1 {
            Self::Panel
        } else {
            Self::Direct
        }
    }
}

mod scope_order;
pub(super) use scope_order::ScopeOrder;

pub(super) struct Shared {
    pub(super) element: Element,
    pub(super) planes: Vec<String>,
    pub(super) parent: Option<String>,
    pub(super) via: Vec<[String; 2]>,
}

#[derive(Clone)]
pub(super) struct Crossing {
    pub(super) planes: [String; 2],
    pub(super) ports: [String; 2],
    pub(super) assembly: Vec<String>,
    pub(super) landing: Vec<(String, String)>,
}

impl Crossing {
    pub(super) fn finding(self, contract: &ContractSpec<'_>) -> IsolationFinding {
        let [first, second] = &self.planes;
        let link = format!("{} - {}", self.ports[0], self.ports[1]);
        let landing = self
            .landing
            .iter()
            .map(|(switch, owner)| format!("switch {switch} in plane {owner}"))
            .collect::<Vec<_>>();
        let message = format!(
            "crossing_link: link {link} over {} joins planes {first} and {second}: it lands on {}",
            self.assembly.join("+"),
            landing.join(" and "),
        );
        let mut finding = IsolationFinding::new(
            contract.name,
            contract.severity,
            IsolationFindingKind::CrossingLink,
            self.planes.into(),
            message,
        );
        finding.link = Some(link);
        finding.ports = self.ports.into();
        finding.assembly = self.assembly;
        finding
    }
}

/// The placing term supplies the address origin; all endpoint and net facts
/// come from the same normalized source as the complete reader.
struct AtTerm<'a> {
    model: &'a Model,
    term: TermKey,
}

impl Structure for AtTerm<'_> {
    fn root(&self) -> TermKey {
        self.term
    }
    fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
        self.model.child(term, cell)
    }
    fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
        self.model.render_cell(term, cell)
    }
    fn cell_count(&self, term: TermKey) -> usize {
        self.model.cell_count(term)
    }
}

pub(super) fn fold<'a>(
    model: &Model,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
    info: impl Fn(TermKey) -> Option<&'a DeviceInfo>,
) -> Result<Option<Verdict>> {
    if !contract.endpoints.is_empty()
        || !super::inherited_wires::switch_topologies_only(model)
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
    {
        return Ok(None);
    }
    if !contract.allow.is_empty() {
        return super::open_owner::fold(model, planes, contract, info);
    }
    let Some(scope) = scope_of(model, planes, contract).ok().flatten() else {
        return super::open_owner::fold(model, planes, contract, info);
    };
    let mut local_planes = BTreeMap::new();
    for name in &contract.planes {
        let plane = &planes[name.as_str()];
        let mut elements = Vec::new();
        for (terms, clause) in &plane.scoped {
            let ranges: Vec<_> = terms.iter().flat_map(|term| &scope.members[term]).collect();
            if plane_members::visit(model, &ranges, clause, &mut elements).is_err() {
                return Ok(None);
            }
        }
        local_planes.insert(
            name.as_str(),
            PlaneSpec {
                elements,
                scoped: Vec::new(),
                domain: None,
                clauses: plane.clauses.clone(),
            },
        );
    }
    let ClosedScope { owner, ranges, .. } = scope;
    let Some((evidence, record)) =
        analyze_scope(model, owner, &local_planes, contract, info, false, false)?
    else {
        return Ok(None);
    };
    Ok(Some(evidence.place(model, contract, ranges, record)?))
}

pub(super) fn analyze_scope<'a>(
    model: &Model,
    owner: TermKey,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
    info: impl Fn(TermKey) -> Option<&'a DeviceInfo>,
    check_direct_scalar: bool,
    capture_branch: bool,
) -> Result<Option<(Evidence, ContractRecord)>> {
    OWNER_ATTEMPTS.with(|count| count.set(count.get() + 1));
    let scope = AtTerm { model, term: owner };
    let src = ModelSource::new(model, &scope);
    let reader = PanelWires::at_term(model, owner);
    let mut lanes = ClosedLanes::new(&src, None);
    let term_of = |chain: &[LocalCell]| *terms_along(&src, owner, chain).last().expect("a term");
    let listed = listed_term_claims(&src, planes, contract, |path| {
        let Some(chain) = reader.chain_of(&[], path) else {
            return Ok(None);
        };
        Ok(src.kind(term_of(&chain))?.map(|kind| (chain, kind)))
    });
    let Ok(listed) = listed else { return Ok(None) };
    let terminal = |path: &str| -> Result<Option<(Seq, String, Pinned)>> {
        let Some((chain, pin)) = reader.port_terminal(path)? else {
            return Ok(None);
        };
        let Some(device) = info(term_of(&chain)) else {
            return Ok(None);
        };
        let Some((_, name)) = path.rsplit_once('/') else {
            return Ok(None);
        };
        if device
            .slots
            .get(name)
            .is_none_or(|&slot| slot >= device.ports)
        {
            return Ok(None);
        }
        Ok(Some((
            device.seq,
            render_chain(&src, owner, &chain),
            Pinned {
                chain,
                pin: LocalPin(pin),
            },
        )))
    };
    let switches = |path: &str| {
        Ok(reader
            .chain_of(&[], path)
            .and_then(|chain| info(term_of(&chain)))
            .filter(|device| device.seq == Seq::Switch)
            .map(|device| packet_terminal_paths(path, device)))
    };
    let mut evidence = Evidence {
        capture_branch,
        thresholds: super::ThresholdFindings {
            leading_components: check_direct_scalar.then(Vec::new),
            ..Default::default()
        },
        direct_scalar_routes: check_direct_scalar.then_some(false),
        ..Default::default()
    };
    let analysis = analyze_route_topology(
        &src,
        &mut lanes,
        planes,
        contract,
        RouteSeeds {
            listed,
            ..Default::default()
        },
        terminal,
        switches,
        Some(&mut evidence),
    );
    // An invalid relative report has no absolute diagnostic. Use the original
    // placed judge so the specific first bad element and its path are preserved.
    let Ok(Some(analysis)) = analysis else {
        return Ok(None);
    };
    if !evidence.switch_anchored_routes
        || analysis.findings.len()
            != evidence.shared.len() + evidence.crossing.len() + evidence.thresholds.len()
    {
        return Ok(None);
    }
    Ok(Some((evidence, analysis.record)))
}

struct ClosedScope {
    owner: TermKey,
    ranges: Vec<PlacementRange>,
    members: BTreeMap<TermKey, Vec<PlacementRange>>,
}

fn scope_of(
    model: &Model,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
) -> Result<Option<ClosedScope>> {
    let mut members = BTreeMap::new();
    for name in &contract.planes {
        let plane = &planes[name.as_str()];
        if plane.domain.is_some() || !plane.elements.is_empty() || plane.scoped.is_empty() {
            return Ok(None);
        }
        for (terms, _) in &plane.scoped {
            for &term in terms {
                if let std::collections::btree_map::Entry::Vacant(slot) = members.entry(term) {
                    slot.insert(plane_members::ranges(model, term)?);
                }
            }
        }
    }
    let Some((&first, ranges)) = members.first_key_value() else {
        return Ok(None);
    };
    // A scoped selector can name a cable that reaches through its declaring
    // term's port. Consider enclosing types of its first occurrence, nearest
    // first. Any shared owner must also enclose every other occurrence.
    let candidates = std::iter::once(first).chain(ranges[0].iter().rev().map(|hop| hop.parent));
    for owner in candidates {
        let Some(&copies) = model
            .placement_counts
            .get(&owner)
            .filter(|&&count| count > 1)
        else {
            continue;
        };
        let mut relative = BTreeMap::new();
        for (&term, ranges) in &members {
            let Some(suffixes) = relative_ranges(owner, term, ranges, copies) else {
                break;
            };
            relative.insert(term, suffixes);
        }
        if relative.len() != members.len() {
            continue;
        }
        if let Some(ranges) = closed_ranges(model, owner)? {
            return Ok(Some(ClosedScope {
                owner,
                ranges,
                members: relative,
            }));
        }
    }
    Ok(None)
}

fn relative_ranges(
    owner: TermKey,
    member: TermKey,
    placed: &[PlacementRange],
    owner_placements: u128,
) -> Option<Vec<PlacementRange>> {
    if owner == member {
        return Some(vec![Vec::new()]);
    }
    let suffixes = placed
        .iter()
        .map(|range| {
            let start = range.iter().position(|hop| hop.parent == owner)?;
            Some(range[start..].to_vec())
        })
        .collect::<Option<BTreeSet<_>>>()?;
    // An enclosing type has precisely the same descendants in every placement.
    // All original ranges pass through it, and the suffix product must cover
    // exactly the authenticated member count. Nothing crosses outside this group.
    let local_count = suffixes
        .iter()
        .try_fold(0u128, |sum, range| sum.checked_add(count(range)))?;
    let placed_count = placed
        .iter()
        .try_fold(0u128, |sum, range| sum.checked_add(count(range)))?;
    (local_count.checked_mul(owner_placements) == Some(placed_count))
        .then(|| suffixes.into_iter().collect())
}

fn closed_ranges(model: &Model, owner: TermKey) -> Result<Option<Vec<PlacementRange>>> {
    let src = ModelSource::new(model, model);
    let root = model.root;
    if owner == root
        || src.kind(owner)?.is_some_and(|kind| kind.is_device())
        || !src.exports(owner)?.is_empty()
        || !src.pins(owner)?.stubs.is_empty()
    {
        return Ok(None);
    }
    let ranges = plane_members::ranges(model, owner)?;
    let ancestors: BTreeSet<_> = ranges.iter().flatten().map(|hop| hop.parent).collect();
    let Some(boundaries) = ranges
        .iter()
        .map(|range| range.last())
        .collect::<Option<BTreeSet<_>>>()
    else {
        return Ok(None);
    };
    for &parent in &ancestors {
        if src.kind(parent)?.is_some_and(|kind| kind.is_device()) {
            return Ok(None);
        }
    }
    if !unambiguous_cells(model, owner, &ancestors) {
        return Ok(None);
    }
    for hop in boundaries {
        // The terminal owner, not the wrapper placement, must be closed.
        // Verify every actual parent definition along the range boundary.
        let parent = src.pins(hop.parent)?;
        let first = parent
            .up_runs
            .partition_point(|run| run.cell.0 < hop.run.start);
        if parent
            .up_runs
            .get(first)
            .is_some_and(|run| run.cell.0 < hop.run.end)
        {
            return Ok(None);
        }
        let first = parent
            .pin_runs
            .partition_point(|run| run.cell.0 < hop.run.start);
        if parent
            .pin_runs
            .get(first)
            .is_some_and(|run| run.cell.0 < hop.run.end)
        {
            return Ok(None);
        }
    }
    Ok(Some(ranges))
}

/// Prefix-free sibling names and an acyclic hierarchy make owner scopes
/// disjoint in both report orders. Check the route below the owner and the
/// actual ancestors of its placements.
fn unambiguous_cells(model: &Model, owner: TermKey, ancestors: &BTreeSet<TermKey>) -> bool {
    let mut visited = BTreeSet::new();
    let mut pending = Vec::from_iter(ancestors.iter().copied());
    pending.push(owner);
    while let Some(term) = pending.pop() {
        if !visited.insert(term) {
            continue;
        }
        let cells = model.cells_of(term);
        let names: BTreeSet<_> = cells.iter().map(|cell| cell.name.as_str()).collect();
        if names.len() != cells.len()
            || names.iter().any(|cell| {
                cell.match_indices('/')
                    .any(|(end, _)| names.contains(&cell[..end]))
            })
        {
            return false;
        }
        if !ancestors.contains(&term) {
            pending.extend(cells.iter().map(|cell| cell.child));
        }
    }
    true
}

impl Evidence {
    fn place(
        self,
        model: &Model,
        contract: &ContractSpec<'_>,
        ranges: Vec<PlacementRange>,
        mut record: ContractRecord,
    ) -> Result<Verdict> {
        let has_panel_events = self.thresholds.has_panel_failures()
            || self
                .crossing
                .iter()
                .any(|row| RoutePhase::of(&row.assembly) == RoutePhase::Panel);
        let order = ScopeOrder::new(model, ranges, has_panel_events)?;
        let weighted = |value: u64| {
            value
                .checked_mul(order.count)
                .context("scoped plane count overflowed")
        };
        let within_owner_pairs = weighted(record.pairs)?;
        record.endpoints = weighted(record.endpoints)?;
        let n = u128::from(record.endpoints);
        record.pairs = u64::try_from(n * n.saturating_sub(1) / 2)
            .context("scoped plane pair count overflowed")?;
        record.classes = weighted(record.classes)?;
        record.endpoint_local_cuts = weighted(record.endpoint_local_cuts)?;
        record.recomputed_elements = weighted(record.recomputed_elements)?;
        // Any two owners are disconnected; if there are judged endpoints at
        // all, a cross-owner pair has zero planes in common. The empty case is zero too.
        record.min_connected = 0;
        let local_cuts = std::mem::take(&mut record.cuts);
        let local_switches = std::mem::take(&mut record.plane_switches);
        let at = |scope: &str, path: &str| format!("{scope}{path}");
        let mut witnesses = BTreeMap::<_, Vec<_>>::new();
        for finding in &self.shared {
            witnesses.entry(&finding.planes).or_insert_with(|| {
                let mut endpoints = BTreeSet::new();
                for plane in &finding.planes {
                    if let Some(index) = contract.planes.iter().position(|p| p == plane) {
                        for scope in &order.first {
                            endpoints.extend(
                                self.plane_endpoints[index]
                                    .iter()
                                    .take(2)
                                    .map(|path| at(scope, path)),
                            );
                        }
                    }
                }
                endpoints.into_iter().take(2).collect()
            });
        }
        let mut shared = Vec::new();
        if !local_cuts.is_empty() || !local_switches.is_empty() || !self.shared.is_empty() {
            for scope in order.for_phase(RoutePhase::Direct) {
                for cut in &local_cuts {
                    let mut row = cut.clone();
                    row.element = at(&scope, &cut.element);
                    record.cuts.push(row);
                }
                record.plane_switches.extend(
                    local_switches
                        .iter()
                        .map(|(path, planes)| (at(&scope, path), planes.clone())),
                );
                for finding in &self.shared {
                    let element = (finding.element.0, at(&scope, &finding.element.1));
                    let planes = finding.planes.iter().map(String::as_str).collect();
                    let parent = finding.parent.as_deref().map(|path| at(&scope, path));
                    let via = finding
                        .via
                        .iter()
                        .map(|ends| format!("{} - {}", at(&scope, &ends[0]), at(&scope, &ends[1])))
                        .collect();
                    let mut row = shared_finding(contract, &element, planes, parent, via);
                    if let [a, b] = witnesses[&finding.planes].as_slice() {
                        row.message.push_str(&format!("; sample pair {a} <-> {b}"));
                        row.sample_pair = vec![a.clone(), b.clone()];
                    }
                    shared.push((element.0, row));
                }
            }
        }
        let (direct_crossings, panel_crossings): (Vec<_>, Vec<_>) = self
            .crossing
            .into_iter()
            .partition(|row| RoutePhase::of(&row.assembly) == RoutePhase::Direct);
        // Direct routes occupy lexical cable intervals. The passive writer
        // appends its routes in natural terminal-start order. Both comparators
        // preserve each owner's local order because its path prefix is common
        // to every route and disjoint from the other owners' prefixes.
        let mut crossing = Vec::new();
        for (phase, rows) in [
            (RoutePhase::Direct, direct_crossings),
            (RoutePhase::Panel, panel_crossings),
        ] {
            if rows.is_empty() {
                continue;
            }
            for scope in order.for_phase(phase) {
                crossing.extend(rows.iter().map(|row| {
                    let row = Crossing {
                        planes: row.planes.clone(),
                        ports: [at(&scope, &row.ports[0]), at(&scope, &row.ports[1])],
                        assembly: row.assembly.iter().map(|path| at(&scope, path)).collect(),
                        landing: row
                            .landing
                            .iter()
                            .map(|(path, plane)| (at(&scope, path), plane.clone()))
                            .collect(),
                    };
                    row.finding(contract)
                }));
            }
        }
        shared.sort_by(|a, b| (a.0, &a.1.element).cmp(&(b.0, &b.1.element)));
        record
            .cuts
            .sort_by(|a, b| (&a.element_kind, &a.element).cmp(&(&b.element_kind, &b.element)));
        let mut findings = shared
            .into_iter()
            .map(|(_, row)| row)
            .chain(crossing)
            .collect();
        let cross_pairs = record
            .pairs
            .checked_sub(within_owner_pairs)
            .context("scoped plane pair totals disagree")?;
        let first_endpoint = self
            .plane_endpoints
            .iter()
            .filter_map(BTreeSet::first)
            .min()
            .map(String::as_str);
        self.thresholds
            .place(contract, &order, cross_pairs, first_endpoint, &mut findings)?;
        Ok((findings, record))
    }
}
