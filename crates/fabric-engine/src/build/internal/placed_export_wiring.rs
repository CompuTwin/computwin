use super::{
    reference_nets::NetView, terminal_nets::NetCoordinate, BoundaryJoins, BuildCx, TermKey,
};
use crate::{
    build::board::Parents,
    verilog_internal::{export_modes_agree, transparent_panel, ExportWiringError},
};
use anyhow::Result;
use std::collections::{BTreeSet, HashMap};

use super::{DenseKey, LocalTerminalWire, OwnPartWiring};
use crate::build::{
    parts::{bound_of, Bound},
    wiring::Exports,
};

type Pair = [NetCoordinate; 2];

#[derive(Clone, Default)]
struct Placements {
    any_joined: bool,
    first_distinct: Option<String>,
}

/// The ordinary diagnostic has already named the placed owner and its class.
#[derive(Debug)]
pub(super) struct PlacedExportError(String);

impl std::fmt::Display for PlacedExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlacedExportError {}

/// The verified outcome of rechecking the actual parent contexts.
pub(super) enum Resolution {
    Reject(anyhow::Error),
    Join(Vec<usize>),
}

/// Revisit an isolated alias error only where the same root-local pair does
/// inherit equality in at least one real context. All complete export rules
/// then compete in their whole-design owner and terminal order.
pub(super) fn resolve(
    cx: &BuildCx<'_>,
    term: TermKey,
    nets: &NetView<'_, '_>,
    error: &anyhow::Error,
) -> Option<Resolution> {
    if term == cx.ids().root() || cx.class_terms(cx.internal_class(term)) != [term] {
        return None;
    }
    let error = error.downcast_ref::<ExportWiringError>()?;
    let pair = error.nets;
    let pair = [
        nets.root_coordinate(pair.0?)?,
        nets.root_coordinate(pair.1?)?,
    ];
    let mut search = Search {
        cx,
        parents: Parents::of(cx),
        first: HashMap::new(),
        forms: HashMap::new(),
    };
    if !search.check(term, pair).ok()?.any_joined {
        return None;
    }
    if let Some(failure) = search.first_export_error().ok()? {
        return Some(Resolution::Reject(
            PlacedExportError(failure.message).into(),
        ));
    }
    if let Some((owner, terminal, term)) = search.first_mode_error().ok()? {
        let message = format!(
            "export {owner}/{terminal} has incompatible protocol mode (internal topology of {})",
            cx.ids().name(term)
        );
        return Some(Resolution::Reject(PlacedExportError(message).into()));
    }
    common_partition(cx, &search.parents, term, nets.root_coordinates(), None)
        .ok()
        .flatten()
        .map(Resolution::Join)
}

struct Target {
    relative: String,
    terminal: String,
    net: Option<NetCoordinate>,
    connector: Option<String>,
    internal_attachment: bool,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Wiring,
    Connector,
}

struct Failure {
    owner: String,
    terminal: usize,
    phase: Phase,
    message: String,
}

impl Failure {
    fn order(&self) -> (&str, usize, &Phase) {
        (&self.owner, self.terminal, &self.phase)
    }

    fn record(self, first: &mut Option<Self>) {
        if first
            .as_ref()
            .is_none_or(|prior| self.order() < prior.order())
        {
            *first = Some(self);
        }
    }
}

struct Search<'a, 'b> {
    cx: &'a BuildCx<'b>,
    parents: Parents,
    first: HashMap<TermKey, String>,
    forms: HashMap<(TermKey, Pair), Placements>,
}

impl Search<'_, '_> {
    fn join(left: &str, right: &str) -> String {
        if left.is_empty() {
            right.to_owned()
        } else {
            format!("{left}/{right}")
        }
    }

    fn first(&mut self, term: TermKey) -> Option<String> {
        if term == self.cx.ids().root() {
            return Some(String::new());
        }
        if let Some(at) = self.first.get(&term) {
            return Some(at.clone());
        }
        let parents: Vec<_> = self.parents.edges_of(term).collect();
        let place = parents
            .into_iter()
            .filter_map(|(parent, cell)| {
                let owner = self.first(parent)?;
                Some(Self::join(
                    &owner,
                    &self.cx.ids().paths(parent).render(cell),
                ))
            })
            .min()?;
        self.first.insert(term, place.clone());
        Some(place)
    }

    fn first_export_error(&mut self) -> Result<Option<Failure>> {
        use anyhow::{ensure, Context};
        use fabric_model::identifier_escape::escape;

        let mut first = None;
        for term in self.parents.terms().to_vec() {
            let binding = self.cx.get::<Bound>(term)?;
            let Some(bound) = bound_of(&binding) else {
                continue;
            };
            if !bound
                .specification
                .terminals
                .iter()
                .any(|terminal| terminal.export.is_some())
            {
                continue;
            }

            let typed = self.cx.get::<Exports>(term)?;
            let wiring = self.cx.get::<OwnPartWiring>(term)?;
            ensure!(
                wiring.terminal_fault.is_none(),
                "an export source requires checked terminal wiring"
            );
            for (ordinal, terminal) in bound.specification.terminals.iter().enumerate() {
                if terminal.export.is_none() {
                    continue;
                }
                let (chain, pin) = typed
                    .get(&(ordinal as u32))
                    .context("an exact export target is required")?;
                let target = Self::target(self.cx, term, chain, pin.0)?;
                let from = coordinate(&wiring, &terminal.id)
                    .context("an export source is on its HDL net")?;
                let bad = match target.net {
                    Some(to) if from == to => None,
                    Some(to) => self.check(term, [from, to])?.first_distinct,
                    None => self.first(term),
                };
                if let Some(owner) = bad {
                    let name = format!("{owner}/{}", terminal.id);
                    let error = format!(
                        "export {name} disagrees with HDL wiring (internal topology of {})",
                        self.cx.ids().name(term)
                    );
                    Failure {
                        owner,
                        terminal: ordinal,
                        phase: Phase::Wiring,
                        message: error,
                    }
                    .record(&mut first);
                }

                if let (Some(outer), Some(inner)) = (&terminal.connector, target.connector) {
                    if *outer != inner {
                        let owner = self
                            .first(term)
                            .context("an export source has a placement")?;
                        let name = format!("{owner}/{}", escape(&terminal.id));
                        let target_owner = Self::join(&owner, &target.relative);
                        let error = format!(
                            "export {name} connector {outer} disagrees with {target_owner}/{} connector {inner} (internal topology of {})",
                            escape(&target.terminal), self.cx.ids().name(term)
                        );
                        Failure {
                            owner,
                            terminal: ordinal,
                            phase: Phase::Connector,
                            message: error,
                        }
                        .record(&mut first);
                    }
                }
            }
        }
        Ok(first)
    }

    fn first_mode_error(&mut self) -> Result<Option<(String, String, TermKey)>> {
        use crate::build::wiring::{canonical, terms_along, Pinned};
        use anyhow::Context;
        let mut first: Option<(String, String, TermKey)> = None;
        for term in self.parents.terms().to_vec() {
            let binding = self.cx.get::<Bound>(term)?;
            let Some(bound) = bound_of(&binding) else {
                continue;
            };
            if !bound
                .specification
                .terminals
                .iter()
                .any(|terminal| terminal.export.is_some())
            {
                continue;
            }
            let typed = self.cx.get::<Exports>(term)?;
            for (ordinal, terminal) in bound.specification.terminals.iter().enumerate() {
                if terminal.export.is_none() {
                    continue;
                }
                let (chain, pin) = typed
                    .get(&(ordinal as u32))
                    .context("an exact export target is required")?;
                let target_term = *terms_along(self.cx, term, chain)
                    .last()
                    .context("a target term is required")?;
                let target = self.cx.get::<Bound>(target_term)?;
                let target = bound_of(&target).context("an export target is bound")?;
                let target_terminal = &target.specification.terminals[pin.0 as usize];
                let leaf = canonical(
                    self.cx,
                    term,
                    &Pinned {
                        chain: Vec::new(),
                        pin: super::LocalPin(ordinal as u32),
                    },
                )?;
                let leaf_term = *terms_along(self.cx, term, &leaf.chain)
                    .last()
                    .context("a leaf term is required")?;
                let leaf = self.cx.get::<Bound>(leaf_term)?;
                let leaf = bound_of(&leaf).context("the export leaf is bound")?;

                if !export_modes_agree(
                    (bound, terminal),
                    (target, target_terminal),
                    transparent_panel(leaf),
                ) {
                    let owner = self
                        .first(term)
                        .context("an export source has a placement")?;
                    let key = (owner.as_str(), terminal.id.as_str());
                    if first
                        .as_ref()
                        .is_none_or(|(p, t, _)| key < (p.as_str(), t.as_str()))
                    {
                        first = Some((owner, terminal.id.clone(), term));
                    }
                }
            }
        }
        Ok(first)
    }

    fn target(
        cx: &BuildCx<'_>,
        source: TermKey,
        chain: &[super::LocalCell],
        pin: u32,
    ) -> Result<Target> {
        use anyhow::{ensure, Context};
        use fabric_verilog::identity::PathSegment;
        let ids = cx.ids();
        let mut at = source;
        let mut path = String::new();
        let mut ancestors = Vec::with_capacity(chain.len());
        for &cell in chain {
            let child = ids.child(at, cell);
            let (component, descend) = super::role(cx, child)?;
            let last = ancestors.len() + 1 == chain.len();
            ensure!(
                if last { component } else { descend },
                "the export target is outside the checked universe"
            );
            // Compound selectors keep the ordinary hierarchy-authority path.
            ensure!(
                matches!(ids.paths(at).segments(cell).split_last(),
                    Some((PathSegment::Instance { .. }, prefix))
                        if prefix.iter().all(|part| matches!(part, PathSegment::Generate { .. }))),
                "a scalar export target needs exact cell boundaries"
            );
            path = Self::join(&path, &ids.paths(at).render(cell));
            ancestors.push((at, cell));
            at = child;
        }
        let binding = cx.get::<Bound>(at)?;
        let bound = bound_of(&binding).context("an export target is bound")?;
        let terminal = &bound.specification.terminals[pin as usize];
        let wiring = cx.get::<OwnPartWiring>(at)?;
        ensure!(
            wiring.terminal_fault.is_none(),
            "an export target requires checked terminal wiring"
        );
        let mut point = coordinate(&wiring, &terminal.id);
        for (parent, cell) in ancestors.into_iter().rev() {
            let joins = cx.get::<BoundaryJoins>(parent)?;
            point = point.and_then(|point| joins.parent_at(cell, point));
        }
        Ok(Target {
            relative: path,
            terminal: terminal.id.clone(),
            net: point,
            connector: terminal.connector.clone(),
            internal_attachment: bound
                .specification
                .internal_link
                .as_ref()
                .is_some_and(|link| {
                    link.scope != fabric_verilog::specification::InternalLinkScope::Rack
                }),
        })
    }

    fn check(&mut self, term: TermKey, mut pair: Pair) -> Result<Placements> {
        pair.sort_unstable();
        if let Some(answer) = self.forms.get(&(term, pair)) {
            return Ok(answer.clone());
        }
        if term == self.cx.ids().root() {
            return Ok(Placements {
                any_joined: false,
                first_distinct: Some(String::new()),
            });
        }
        let parents: Vec<_> = self.parents.edges_of(term).collect();
        let mut answer = Placements::default();
        for (parent, cell) in parents {
            let above = self.cx.get::<BoundaryJoins>(parent)?;
            let moved = pair.map(|point| above.parent_at(cell, point));
            let placed = match moved {
                [Some(a), Some(b)] if a == b => Placements {
                    any_joined: true,
                    first_distinct: None,
                },
                [Some(a), Some(b)] => self.check(parent, [a, b])?,
                _ => Placements {
                    any_joined: false,
                    first_distinct: self.first(parent),
                },
            };
            answer.any_joined |= placed.any_joined;
            if let Some(owner) = placed.first_distinct {
                let owner = Self::join(&owner, &self.cx.ids().paths(parent).render(cell));
                if answer
                    .first_distinct
                    .as_ref()
                    .is_none_or(|first| owner < *first)
                {
                    answer.first_distinct = Some(owner);
                }
            }
        }
        self.forms.insert((term, pair), answer.clone());
        Ok(answer)
    }
}

fn coordinate(wiring: &super::LocalWiring, terminal: &str) -> Option<NetCoordinate> {
    let &slot = wiring.terminal_slots.get(terminal)?;
    if let LocalTerminalWire::Net(point) = wiring.terminals[slot].1 {
        Some(point)
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Location {
    Open(NetCoordinate),
    Closed(usize),
}

/// Compose the exact relation on this owner's local ranks. Each memo key
/// refers to a shared boundary state over one term, not a placed path.
fn common_partition(
    cx: &BuildCx<'_>,
    parents: &Parents,
    term: TermKey,
    coordinates: Vec<NetCoordinate>,
    focus: Option<usize>,
) -> Result<Option<Vec<usize>>> {
    let mut partition = Partitions {
        cx,
        parents,
        focus,
        memo: HashMap::new(),
    };
    partition.of(term, coordinates.into_iter().map(Location::Open).collect())
}

struct Partitions<'a, 'b> {
    cx: &'a BuildCx<'b>,
    parents: &'a Parents,
    focus: Option<usize>,
    memo: HashMap<TermKey, HashMap<Vec<Location>, Option<Vec<usize>>>>,
}

impl Partitions<'_, '_> {
    fn of(&mut self, term: TermKey, local: Vec<Location>) -> Result<Option<Vec<usize>>> {
        if term == self.cx.ids().root() {
            if let Some(focus) = self.focus {
                let focus = local[focus];
                return Ok(Some(
                    local
                        .into_iter()
                        .map(|at| usize::from(at == focus))
                        .collect(),
                ));
            }
            let mut first = HashMap::new();
            return Ok(Some(
                local
                    .into_iter()
                    .enumerate()
                    .map(|(slot, point)| *first.entry(point).or_insert(slot))
                    .collect(),
            ));
        }
        if let Some(found) = self
            .memo
            .get(&term)
            .and_then(|forms| forms.get(local.as_slice()))
        {
            return Ok(found.clone());
        }
        let mut common = None;
        for (parent, cell) in self.parents.edges_of(term) {
            let joins = self.cx.get::<BoundaryJoins>(parent)?;
            let mut closed = HashMap::new();
            let moved = local
                .iter()
                .copied()
                .enumerate()
                .map(|(slot, point)| {
                    let Location::Open(net) = point else {
                        return point;
                    };
                    joins
                        .parent_at(cell, net)
                        .map(Location::Open)
                        .unwrap_or_else(|| Location::Closed(*closed.entry(net).or_insert(slot)))
                })
                .collect();
            let found = self.of(parent, moved)?;
            if found.is_none()
                || common
                    .as_ref()
                    .is_some_and(|old| Some(old) != found.as_ref())
            {
                self.memo.entry(term).or_default().insert(local, None);
                return Ok(None);
            }
            common = found;
        }
        self.memo
            .entry(term)
            .or_default()
            .insert(local, common.clone());
        Ok(common)
    }
}

/// A canonical sparse quotient of root-local net coordinates. Each pair maps
/// a non-representative coordinate to the first member of its class.
pub(in crate::build) type InheritedNets = Vec<[(u32, u64); 2]>;

/// The boundary coordinates that can affect a varying owner, shared over
/// term and parent-context states. No record belongs to a placed path.
#[derive(Default)]
pub(in crate::build) struct VariantPartitions {
    points: HashMap<TermKey, BTreeSet<NetCoordinate>>,
}

impl VariantPartitions {
    pub(in crate::build) fn discover(cx: &BuildCx<'_>) -> Result<Self> {
        use crate::build::constraints::Whole;

        let ids = cx.ids();
        let mut search = None;
        let mut plan = Self::default();
        for term in ids.keys() {
            if ids.block(term).placements < 2
                || cx.class_terms(cx.internal_class(term)) != [term]
                || ids.block(term).cells.is_empty()
            {
                continue;
            }
            let binding = cx.get::<Bound>(term)?;
            let Some(bound) = bound_of(&binding) else {
                continue;
            };
            if !bound
                .specification
                .terminals
                .iter()
                .any(|pin| pin.export.is_some())
            {
                continue;
            }
            let enclosed = super::physical_kind(bound.specification.kind).is_none()
                && !cx.get::<super::Enclosures>(Whole)?[term.index()].below_none;
            let typed = cx.get::<Exports>(term)?;
            let wiring = cx.get::<OwnPartWiring>(term)?;
            if wiring.terminal_fault.is_some() {
                continue;
            }
            for (&ordinal, (chain, pin)) in typed.iter() {
                let source = &bound.specification.terminals[ordinal as usize];
                let Some(from) = coordinate(&wiring, &source.id) else {
                    continue;
                };
                let Ok(Target {
                    net: Some(to),
                    internal_attachment,
                    ..
                }) = Search::target(cx, term, chain, pin.0)
                else {
                    continue;
                };
                // A board with a containing owner emits no universe of its
                // own, but a link it exports can still observe the owner's
                // inherited net partition.
                if enclosed && !internal_attachment {
                    continue;
                }
                // A correctly wired export can expose one end of an owned
                // internal link. Its placed peer can still differ after the
                // parent joins that coordinate with another visible net.
                if from == to && !internal_attachment {
                    continue;
                }
                let search = search.get_or_insert_with(|| Search {
                    cx,
                    parents: Parents::of(cx),
                    first: HashMap::new(),
                    forms: HashMap::new(),
                });
                if from != to && !search.check(term, [from, to])?.any_joined {
                    continue;
                }

                let parents = &search.parents;
                let exposed = exposed_coordinates(cx, parents, term)?;
                let focus = if from == to {
                    let Some(focus) = exposed.iter().position(|&point| point == from) else {
                        continue;
                    };
                    Some(focus)
                } else {
                    None
                };
                // Only a change in the link end's own class triggers the
                // new case. An unrelated varying parent net needs no split.
                let is_uniform =
                    common_partition(cx, parents, term, exposed.iter().copied().collect(), focus)?
                        .is_some();
                if !is_uniform {
                    plan.points.insert(term, exposed);
                    break;
                }
                if focus.is_none() {
                    break;
                }
            }
        }
        let Some(mut search) = search else {
            return Ok(plan);
        };
        // The existing placed diagnostic pass owns failures. A partition
        // is applied only after the design's ordered export checks pass.
        if plan.is_empty()
            || search.first_export_error()?.is_some()
            || search.first_mode_error()?.is_some()
        {
            return Ok(Self::default());
        }
        let parents = search.parents;
        // An ancestor may lower the owner as part of its own universe.
        // Give those ancestors the complete exposed quotient too, so any
        // other endpoints in that universe see the same inherited wiring.
        for level in ids.levels() {
            for &term in level {
                if !plan.points.contains_key(&term) {
                    continue;
                }
                for (parent, _) in parents.edges_of(term) {
                    if parent == ids.root() {
                        continue;
                    }
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        plan.points.entry(parent)
                    {
                        entry.insert(exposed_coordinates(cx, &parents, parent)?);
                    }
                }
            }
        }
        Ok(plan)
    }

    pub(in crate::build) fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub(in crate::build) fn child(
        &self,
        cx: &BuildCx<'_>,
        parent: TermKey,
        cell: super::LocalCell,
        child: TermKey,
        inherited: &InheritedNets,
    ) -> Result<InheritedNets> {
        let Some(points) = self.points.get(&child) else {
            return Ok(Vec::new());
        };
        let joins = cx.get::<BoundaryJoins>(parent)?;
        let mut first = HashMap::new();
        let mut result = Vec::new();
        for &point in points {
            let Some(up) = joins.parent_at(cell, point) else {
                continue;
            };
            let up = inherited
                .binary_search_by_key(&up, |pair| pair[0])
                .ok()
                .map_or(up, |at| inherited[at][1]);
            let representative = *first.entry(up).or_insert(point);
            if point != representative {
                result.push([point, representative]);
            }
        }
        Ok(result)
    }
}

/// Only coordinates exposed to an actual incoming boundary can join.
fn exposed_coordinates(
    cx: &BuildCx<'_>,
    parents: &Parents,
    term: TermKey,
) -> Result<BTreeSet<NetCoordinate>> {
    let mut exposed = BTreeSet::new();
    for (parent, cell) in parents.edges_of(term) {
        let joins = cx.get::<BoundaryJoins>(parent)?;
        for (class, start, last) in joins.coverage(cell) {
            exposed.extend((start..=last).map(|point| (class, point)));
        }
    }
    Ok(exposed)
}
