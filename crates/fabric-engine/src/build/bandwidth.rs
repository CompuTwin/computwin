//! The aggregate bandwidth check on the term track (RT-ARCH-814 step 6a).
//!
//! The flat build captures the authored aggregate clauses, resolves each member pin to a completed
//! physical route and selects cable modes so that the bound of each scope holds
//! (`verilog_bandwidth::{capture, select}`). This fold reads the same facts from the types:
//! the clauses per authoring block, the pins as (cell chain, terminal), and the routes as the
//! closed lane paths of [`super::paths`], counted over the placements, never listed.
//!
//! A scope context is an authoring block type and the chain of the cell the clause targets. Every
//! placement of the block holds one scope of the context, so the checks that do not read a route
//! are decided once per context, with the words of the flat build (`verilog_bandwidth::words`)
//! and the absolute paths of the *least* placement of the block (`least.rs`), which is the one
//! the flat build sorts and names first. A route fact is read per member (type, terminal): the
//! member is on exactly one link in every placement of its type, all those links carry one
//! (rate, protocol), and no link joins two members of one scope. The sums then hold in every
//! scope of the context, and the bound is decided once. An authoring block placed only once
//! can prove a partially cabled type's selected route directly from the absolute cell chain.
//!
//! What the fold does not decide it refuses by name ([`Assessed::Refused`]); it never guesses.
//! The refusals are the clause forms and route shapes of the flat search that need more than the
//! types: cell membership clauses, clauses that constrain the cable modes, harness cables, a pool
//! binding, one scope written in two blocks, a member that some placement leaves without a route,
//! members that are linked to each other, links whose cable has several modes or none, routes
//! whose end does not admit the cable's tuple, and a member whose links differ by placement.
use super::constraints::{render_chain, resolve_from, term_of, Resolved, Whole};
use super::internal::LocalPin;
use super::least::{join, least_prefix};
use super::parts::{bound_of, Bound};
use super::passive_requirements::path_modes::{
    cable_candidates_for_mates, cable_candidates_for_passive_segment, choose_passive_path_modes,
    PassiveCableClassSig, PassiveClauseProperty, PassiveClauseValue, PassiveModeError,
    PassiveNetClause, PassivePathClassKey, TerminalModeSig,
};
use super::path_classes::{Classifier, RateKey, ResolvedLinkModes};
use super::paths::{FlatLink, StepSig};
use super::placement_runs::first_placement;
use super::routes::{CableTypeRow, CableTypes};
use super::scoped::ScopedSets;
use super::wiring::{
    attached, canonical, is_end, net_ends, net_has_stub, resolve_net_in, terminal_net_export_in,
    terms_along, Pinned, Step, Structure, WireSource,
};
use super::{BuildCx, Chain, LocalCell};
use crate::verilog_bandwidth::{ratio, relevant, within, words};
use crate::verilog_constraints::ConstraintRejection;
use crate::verilog_internal::{mode_key, ModeKey};
use anyhow::{bail, ensure, Context as _, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::constraints::{
    ClauseTarget, ConstraintObligation, ConstraintProperty as P, ConstraintSet,
    ConstraintValue as V, ObjectKind,
};
use fabric_verilog::identity::escape;
use fabric_verilog::specification::{BoundSpecification, ComponentKind, Protocol, TerminalBinding};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

mod facts;
mod fixed_members;

mod coupled;
mod stored;
use coupled::*;
pub use coupled::{joint_phases, mode_phases, CableRun, JointClass, JOINT_BUDGET_WORDS};
pub(crate) use stored::verify_stored;
pub use stored::LinkModes;
use stored::StoredScopeCtx;
#[cfg(test)]
std::thread_local! {
    pub(crate) static SOURCE_MEMBER_TRACES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static FIXED_MEMBER_PROOFS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SOURCE_FIXED_MEMBER_SUMMARIES: std::cell::RefCell<Vec<(u128, u128, u128)>> = const { std::cell::RefCell::new(Vec::new()) };
}
pub use facts::Capture;
pub(crate) use facts::{Facts, FACT};

/// The verdict of the fold.
#[derive(Debug)]
pub enum Assessed {
    /// Every bound holds. `Summary` is what was decided.
    Complete(Summary),
    /// The design has a clause form or a route shape the fold does not decide.
    Refused(String),
}

/// What a complete assessment decided.
#[derive(Debug, Default, Clone)]
pub struct Summary {
    pub scopes: Vec<ScopeSum>,
    /// Member (cell, terminal) pins read, over every scope context.
    pub members: usize,
    /// Distinct closed path classes whose rate was read, counting either direction once.
    pub links_read: usize,
    /// The configured rate of the one link of every member (type, terminal), in bits per second.
    pub rates: BTreeMap<(TermKey, u32), u64>,
    /// Pre-resolved optical / cable mode splits and per-cable/end overrides (RT-ARCH-1020).
    pub resolved_modes: ResolvedLinkModes,
}

impl PartialEq for Summary {
    fn eq(&self, other: &Self) -> bool {
        self.scopes == other.scopes
            && self.members == other.members
            && self.links_read == other.links_read
            && self.rates == other.rates
    }
}

impl Eq for Summary {}

/// One scope context: the clauses one authoring block type writes on one target cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeSum {
    /// The block type that authors the clauses.
    pub term: TermKey,
    /// The cell the clauses target, below a placement of `term`.
    pub target: Chain,
    pub target_rel: String,
    /// The placements of `term`: the number of scopes of this context.
    pub weight: u128,
    /// The configured rate of the down and of the up members of each scope, in bits per second.
    pub down_bps: u128,
    pub up_bps: u128,
    pub bounds: Vec<(u64, u64)>,
    /// The configured rate of each member pin (cell chain below the authoring block, terminal),
    /// when the rates of the members differ within the scope because a bound forced some cables
    /// to a larger mode (RT-ARCH-1020 (b)); empty when every member of a type has one rate
    /// ([`Summary::rates`]).
    pub member_rates: Vec<(Chain, u32, u64)>,
    /// A scope the coupled bounds decide on its own (RT-ARCH-1020 (b)): the one placement of the
    /// authoring block it covers, as a chain from the root. `None`: every placement of `term`
    /// that is not in `except`.
    pub instance: Option<Chain>,
    /// The placements of `term` that an entry of their own covers.
    pub except: Vec<Chain>,
    /// A class entry: the scope of every placement of the term `P` of the pair, below the placement
    /// by the cells of the suffix. `weight` is the number of placements of `P`.
    pub under: Option<(Vec<super::placement_runs::Hop>, Vec<super::ids::LocalCell>)>,
    /// Placements of `term` that class entries cover, as (term `P`, suffix).
    pub except_under: Vec<(Vec<super::placement_runs::Hop>, Vec<super::ids::LocalCell>)>,
}

impl Summary {
    /// The sums per absolute scope, listing the placements of every authoring block: the oracle's
    /// view against the flat build (within the expansion budget only). It lists placements, so it
    /// exists only for the flat oracle (RT-ARCH-1020 law 1): the production fold never calls it.
    pub fn expand(
        &self,
        cx: &BuildCx<'_>,
    ) -> Result<BTreeMap<String, (u128, u128, Vec<(u64, u64)>)>> {
        let ids = cx.ids();
        let mut out = BTreeMap::new();
        for scope in &self.scopes {
            let target = render_chain(ids, &scope.target);
            if let Some(instance) = &scope.instance {
                let path = join(&render_chain(ids, instance), &target);
                out.insert(path, (scope.down_bps, scope.up_bps, scope.bounds.clone()));
                continue;
            }
            // The placements an entry of a class covers: every placement of `P` and the suffix.
            let under = |pair: &(Vec<super::placement_runs::Hop>, Vec<super::LocalCell>)| -> Result<Vec<Chain>> {
                let root = ids.root();
                let mut found = Vec::new();
                for n in 0..super::placement_runs::count(&pair.0) {
                    let p = super::placement_runs::chain_at(&pair.0, n);
                    let cells: Vec<super::LocalCell> = p
                        .iter()
                        .map(|(_, c)| *c)
                        .chain(pair.1.iter().copied())
                        .collect();
                    let terms = super::wiring::terms_along(cx, root, &cells);
                    found.push(
                        cells
                            .iter()
                            .enumerate()
                            .map(|(i, c)| (terms[i], *c))
                            .collect::<Chain>(),
                    );
                }
                Ok(found)
            };
            if let Some(pair) = &scope.under {
                for placement in under(pair)? {
                    let path = join(&render_chain(ids, &placement), &target);
                    out.insert(path, (scope.down_bps, scope.up_bps, scope.bounds.clone()));
                }
                continue;
            }
            let mut skipped: Vec<Chain> = scope.except.clone();
            for pair in &scope.except_under {
                skipped.extend(under(pair)?);
            }
            let placements = cx.get::<super::constraints::PlacementsOf>(scope.term)?;
            ensure!(
                placements.len() as u128 == scope.weight + skipped.len() as u128,
                "{} lists {} placements, the tree counts {}",
                ids.name(scope.term),
                placements.len(),
                scope.weight + skipped.len() as u128
            );
            for placement in placements.iter().filter(|p| !skipped.contains(p)) {
                let path = join(&render_chain(ids, placement), &target);
                out.insert(path, (scope.down_bps, scope.up_bps, scope.bounds.clone()));
            }
        }
        Ok(out)
    }
}

enum Stop {
    Fail(anyhow::Error),
}

impl From<anyhow::Error> for Stop {
    fn from(error: anyhow::Error) -> Self {
        Self::Fail(error)
    }
}

type R<T> = std::result::Result<T, Stop>;

fn fail<T>(message: impl Into<String>) -> R<T> {
    Err(Stop::Fail(anyhow::anyhow!(message.into())))
}

/// Assess the aggregate bandwidth clauses of the design: the flat words on a fault, else the
/// sums and resolved mode splits.
pub fn assess(cx: &BuildCx<'_>) -> Result<Assessed> {
    assess_with_capture(cx, None)
}

pub(crate) fn assess_with_capture(
    cx: &BuildCx<'_>,
    capture: Option<&mut Facts>,
) -> Result<Assessed> {
    match run(cx, capture, None) {
        Ok(summary) => Ok(Assessed::Complete(summary)),
        Err(Stop::Fail(error)) => Err(error),
    }
}

pub(crate) fn assess_with_capture_and_objectives(
    cx: &BuildCx<'_>,
    capture: Option<&mut Facts>,
    objectives: &[String],
) -> Result<Assessed> {
    match run(cx, capture, Some(objectives)) {
        Ok(summary) => Ok(Assessed::Complete(summary)),
        Err(Stop::Fail(error)) => Err(error),
    }
}

pub(crate) fn resolved_link_modes(cx: &BuildCx<'_>) -> Result<ResolvedLinkModes> {
    resolved_link_modes_with_objectives(cx, None)
}

pub(crate) fn resolved_link_modes_with_objectives(
    cx: &BuildCx<'_>,
    objectives: Option<&[String]>,
) -> Result<ResolvedLinkModes> {
    let assessed = match objectives {
        Some(objs) => assess_with_capture_and_objectives(cx, None, objs)?,
        None => assess_with_capture(cx, None)?,
    };
    match assessed {
        Assessed::Complete(summary) => Ok(summary.resolved_modes),
        Assessed::Refused(reason) => bail!("bandwidth assessment refused: {reason}"),
    }
}

fn lift_cable_to_closing_term<W: WireSource + ?Sized>(
    source: &W,
    variant_key: &[(TermKey, LocalCell)],
    c_scope: TermKey,
    c_chain: &[LocalCell],
) -> (TermKey, Vec<LocalCell>) {
    match variant_key
        .iter()
        .position(|&(p, c)| source.child(p, c) == c_scope)
    {
        Some(pos) => {
            let top = variant_key.last().expect("non-empty variant_key").0;
            let mut full: Vec<LocalCell> =
                variant_key[pos..].iter().rev().map(|&(_, c)| c).collect();
            full.extend_from_slice(c_chain);
            (top, full)
        }
        None => (c_scope, c_chain.to_vec()),
    }
}

pub(crate) fn scope_cable_chains(cx: &BuildCx<'_>) -> Result<BTreeSet<(TermKey, Vec<LocalCell>)>> {
    let Ok((all, _)) = sources(cx) else {
        return Ok(BTreeSet::new());
    };
    if !all.iter().any(|(_, ob)| relevant(ob.property)) {
        return Ok(BTreeSet::new());
    }
    let parents = build_parents_map(cx);
    let mut out = BTreeSet::new();
    for (author, ob) in all {
        if ob.kind != ObjectKind::Cell {
            continue;
        }
        let Ok(pins_lists): std::result::Result<Vec<Vec<Pin>>, Stop> = (|| match ob.value {
            V::CellReferences { ref cells } => {
                let mut acc = Vec::new();
                for cell in cells {
                    acc.extend(cell_pins(cx, author, cell, None)?);
                }
                Ok(acc)
            }
            V::PinReferences { ref pins } => {
                let mut acc = Vec::new();
                for pin in pins {
                    if let Captured::Pins(found) = capture_pin(cx, author, pin)? {
                        acc.push(found);
                    }
                }
                Ok(acc)
            }
            _ => Ok(Vec::new()),
        })() else {
            continue;
        };
        for pin in pins_lists.into_iter().flatten() {
            if let Ok(traces) = resolve_member_routes(cx, &parents, author, &pin) {
                for trace in traces {
                    if let MemberTrace::Completed(route) = trace {
                        for (c_scope, c_chain) in &route.cables {
                            out.insert((*c_scope, c_chain.clone()));
                            let lifted = lift_cable_to_closing_term(
                                cx,
                                &route.variant_key,
                                *c_scope,
                                c_chain,
                            );
                            out.insert(lifted);
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

fn is_cable_clause(property: P) -> bool {
    matches!(
        property,
        P::RequireRateBps
            | P::MinRateBps
            | P::RequireMode
            | P::MaxLengthMm
            | P::PreferredMode
            | P::PreferredCableStock
            | P::AllowedCableStock
    )
}

/// Whether the design has any aggregate bandwidth clause.
pub fn has_clauses(cx: &BuildCx<'_>) -> bool {
    match cx.scoped() {
        Some(evaluated) => {
            evaluated
                .root
                .obligations
                .iter()
                .any(|o| relevant(o.property))
                || evaluated
                    .scoped
                    .iter()
                    .any(|s| relevant(s.obligation.property))
        }
        None => cx
            .constraints()
            .is_some_and(|set| set.obligations.iter().any(|o| relevant(o.property))),
    }
}

struct Clause<'a> {
    a: TermKey,
    ob: std::borrow::Cow<'a, ConstraintObligation>,
    scoped: bool,
    order: usize,
    absolute: String,
}

fn expand_scoped_set_clause(
    cx: &BuildCx<'_>,
    sets: &super::scoped::Sets,
    index: usize,
    s: &fabric_verilog::constraints::ScopedObligation,
) -> Result<Vec<ConstraintObligation>> {
    let arena = sets.arena();
    let ids = cx.ids();
    let render_member = |chain: &Chain, tail: Option<&str>| -> String {
        let prefix = render_chain(ids, chain);
        match tail {
            Some(t) if prefix.is_empty() => t.to_owned(),
            Some(t) => format!("{prefix}/{t}"),
            None => prefix,
        }
    };
    let targets: Vec<String> = match &s.obligation.target {
        ClauseTarget::Name(name) => vec![name.clone()],
        ClauseTarget::Set(_) => {
            let Some(target_set) = &sets.clauses[index].target else {
                return Ok(Vec::new());
            };
            let mut members = Vec::new();
            arena.members(&target_set.digest, &mut members);
            members
                .into_iter()
                .map(|(chain, tail)| render_member(&chain, tail.as_deref()))
                .collect()
        }
    };
    let mut value = s.obligation.value.clone();
    if !sets.clauses[index].values.is_empty() {
        let mut expanded = Vec::new();
        for set in &sets.clauses[index].values {
            arena.members(&set.digest, &mut expanded);
        }
        match &mut value {
            V::PinReferences { pins } => {
                for (chain, tail) in expanded {
                    let tail = tail.context("bandwidth set member is a cell, not a pin")?;
                    pins.push(render_member(&chain, Some(&tail)));
                }
            }
            V::CellReferences { cells } => {
                for (chain, tail) in expanded {
                    if let Some(t) = tail {
                        cells.push(render_member(&chain, Some(&t)));
                    } else {
                        cells.push(render_member(&chain, None));
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::with_capacity(targets.len());
    for target in targets {
        let mut cloned = s.obligation.clone();
        cloned.target = ClauseTarget::Name(target);
        cloned.value = value.clone();
        out.push(cloned.as_obligation()?);
    }
    Ok(out)
}

/// Every clause of the build with the block type that authors it, and the set the clauses
/// belong to (for the sources an error names).
fn sources<'a>(
    cx: &'a BuildCx<'_>,
) -> R<(
    Vec<(TermKey, std::borrow::Cow<'a, ConstraintObligation>)>,
    Option<&'a ConstraintSet>,
)> {
    use std::borrow::Cow;
    let root = cx.ids().root();
    if let Some(evaluated) = cx.scoped() {
        let mut all: Vec<_> = evaluated
            .root
            .obligations
            .iter()
            .map(|o| (root, Cow::Borrowed(o)))
            .collect();
        let has_any_set = evaluated.scoped.iter().any(|s| {
            (relevant(s.obligation.property) || is_cable_clause(s.obligation.property))
                && s.has_set()
        });
        let sets_opt = if has_any_set {
            Some(cx.get::<ScopedSets>(Whole).map_err(Stop::Fail)?)
        } else {
            None
        };
        for (idx, s) in evaluated.scoped.iter().enumerate() {
            if !relevant(s.obligation.property) && !is_cable_clause(s.obligation.property) {
                if s.has_set() {
                    continue;
                }
                if let Ok(clause) = s.obligation.as_obligation() {
                    all.push((TermKey(s.term), Cow::Owned(clause)));
                }
                continue;
            }
            if s.has_set() {
                let sets = sets_opt.as_ref().expect("ScopedSets loaded");
                let expanded = expand_scoped_set_clause(cx, sets, idx, s).map_err(Stop::Fail)?;
                for clause in expanded {
                    all.push((TermKey(s.term), Cow::Owned(clause)));
                }
            } else {
                let clause = s.obligation.as_obligation().map_err(Stop::Fail)?;
                all.push((TermKey(s.term), Cow::Owned(clause)));
            }
        }
        Ok((all, Some(&evaluated.root)))
    } else if let Some(set) = cx.constraints() {
        Ok((
            set.obligations
                .iter()
                .map(|o| (root, Cow::Borrowed(o)))
                .collect(),
            Some(set),
        ))
    } else {
        Ok((Vec::new(), None))
    }
}

/// One scalar pin a clause names, as the flat capture knows it.
#[derive(Debug, Clone)]
struct Pin {
    chain: Chain,
    ty: TermKey,
    /// The pin below its authoring block, as the flat build spells it below the placement.
    selector: String,
    terminal: u32,
    /// The interface of the pin and its slot in it: the order of the members of a vector.
    interface: String,
    position: usize,
    hdl_index: Option<i64>,
}

enum Captured {
    Pins(Vec<Pin>),
    Missing,
}

/// The scalar pins a pin path denotes: itself, or, for a whole vector, every member in the order
/// of the flat build's captured key (the selector string).
fn capture_pin(cx: &BuildCx<'_>, a: TermKey, pin: &str) -> Result<Captured> {
    let ids = cx.ids();
    let Some(Resolved { chain, tail }) = resolve_from(cx, a, pin)? else {
        return Ok(Captured::Missing);
    };
    if tail.is_empty() {
        return Ok(Captured::Missing);
    }
    let ty = term_of(ids, &chain);
    let bound = cx.get::<Bound>(ty)?;
    let Some(bound) = bound_of(&bound) else {
        return Ok(Captured::Missing);
    };
    if !bound.specification.kind.is_device() {
        return Ok(Captured::Missing);
    }
    let owner = render_chain(ids, &chain);
    let module = &cx.design().modules[ids.name(ty)];
    let mut pools_cache = None;
    for (interface, port) in &module.ports {
        let Some(spec) = bound.specification.interfaces.get(interface) else {
            continue;
        };
        let base = escape(interface);
        let width = spec.binding.width();
        let selector_of = |position: usize| -> Result<(String, Option<i64>)> {
            let ordinal = if port.upto == 0 {
                position
            } else {
                width - 1 - position
            };
            let index = port
                .offset
                .checked_add(i64::try_from(ordinal)?)
                .ok_or_else(|| anyhow::anyhow!("HDL pin index overflow"))?;
            Ok((format!("{base}[{index}]"), Some(index)))
        };
        let mut found = Vec::new();
        for position in 0..width {
            let (selector, index) = selector_of(position)?;
            if tail == selector || (width > 1 && tail == base) || (width == 1 && tail == base) {
                found.push((selector, position, index));
            }
        }
        if found.is_empty() {
            continue;
        }
        let terminals: &[String] = match &spec.binding {
            TerminalBinding::Fixed { terminals } => terminals.as_slice(),
            TerminalBinding::Pool { .. } => {
                let pools = match &pools_cache {
                    Some(cached) => cached,
                    None => {
                        let loaded = cx.pool_terminals(ty, &bound.specification)?.into_owned();
                        pools_cache.insert(loaded)
                    }
                };
                pools
                    .get(interface)
                    .map(Vec::as_slice)
                    .with_context(|| format!("missing selected pool terminals for {interface}"))?
            }
            TerminalBinding::Template { .. } => {
                bail!("an unexpanded terminal template reached the engine")
            }
        };
        // A whole vector is captured member by member, in key order.
        found.sort();
        let mut pins = Vec::new();
        for (selector, position, hdl_index) in found {
            let terminal = &terminals[position];
            let index = bound
                .specification
                .terminals
                .iter()
                .position(|t| t.id == *terminal)
                .ok_or_else(|| anyhow::anyhow!("missing aggregate terminal"))?;
            // A single-terminal interface named by its bare base is one pin.
            let (selector, hdl_index) = if width == 1 && tail == base {
                (base.clone(), None)
            } else {
                (selector, hdl_index)
            };
            pins.push(Pin {
                chain: chain.clone(),
                ty,
                selector: join(&owner, &selector),
                terminal: index as u32,
                interface: interface.clone(),
                position,
                hdl_index,
            });
        }
        return Ok(Captured::Pins(pins));
    }
    Ok(Captured::Missing)
}

/// One scope context: the clauses of one block type on one target cell.
struct Context {
    a: TermKey,
    target: Chain,
    target_rel: String,
    absolute: String,
    clauses: Vec<usize>,
}

struct Scope {
    down: Vec<Pin>,
    up: Vec<Pin>,
    bounds: Vec<(u64, u64)>,
    protocol: Protocol,
}

/// What one closed path says about a member's rate.
#[derive(Clone)]
enum Outcome {
    Rate,
    Incomplete,
    /// No mode of the cable is admitted at both of its ends: the flat search has no choice.
    NoMode,
}

#[derive(Clone, Debug)]
struct ChoiceOption {
    rate: u64,
    protocol: Protocol,
    cables: Vec<String>,
    pref_ranks: Vec<(usize, u64)>,
}

enum RouteEval {
    Incomplete,
    NoMode,
    Choices(Vec<ChoiceOption>),
}

struct Specs {
    specs: Vec<Option<Arc<BoundSpecification>>>,
    cables: Vec<Option<Arc<CableTypeRow>>>,
}

impl Specs {
    fn new(cx: &BuildCx<'_>) -> Result<Self> {
        let mut specs = Vec::with_capacity(cx.ids().len());
        let mut cables = Vec::with_capacity(cx.ids().len());
        for term in cx.ids().keys() {
            specs.push(super::parts::operating_bound(cx, term)?);
            cables.push(cx.get::<CableTypes>(term)?.as_ref().clone());
        }
        Ok(Self { specs, cables })
    }

    fn new_stored(stored: &crate::model_store::StoredModel) -> Result<Self> {
        let model = &stored.model;
        let bindings = &stored.bindings;
        let len = model
            .terms
            .keys()
            .map(|t| t.0 as usize + 1)
            .max()
            .unwrap_or(0);
        let mut specs: Vec<Option<Arc<BoundSpecification>>> = vec![None; len];
        let mut cables: Vec<Option<Arc<CableTypeRow>>> = vec![None; len];
        let mut cache: HashMap<String, Arc<BoundSpecification>> = HashMap::new();
        for &term in model.terms.keys() {
            let mut lookup = term;
            while !bindings.terms.contains_key(&lookup) {
                let Some(base) = model.terms.get(&lookup).and_then(|t| t.variant_of) else {
                    break;
                };
                lookup = base;
            }
            if let Some(id) = bindings.terms.get(&lookup) {
                let bound = if let Some(cached) = cache.get(id) {
                    Arc::clone(cached)
                } else {
                    let b = Arc::new(crate::verilog_persistence::bound_from_tables(
                        &bindings.specifications,
                        &bindings.bindings,
                        id,
                    )?);
                    cache.insert(id.clone(), Arc::clone(&b));
                    b
                };
                specs[term.0 as usize] = Some(bound);
            }
        }
        for (key, row) in &model.rows {
            if key.table == fabric_model::normalized::Table::CableTypes {
                let cable: CableTypeRow = serde_json::from_value(row.clone())?;
                if let Some(slot) = cables.get_mut(key.term.0 as usize) {
                    *slot = Some(Arc::new(cable));
                }
            }
        }
        Ok(Self { specs, cables })
    }

    fn cable_length_nm(&self, ty: TermKey) -> Option<u64> {
        self.cables
            .get(ty.0 as usize)
            .and_then(|c| c.as_ref())
            .and_then(|r| r.length_nm)
            .map(|l| l.nm())
    }

    /// The modes a terminal states: whether it belongs to a device, to a transparent panel, and
    /// its mode tuples.
    fn terminal_sig(&self, ty: TermKey, terminal: u32) -> Option<TerminalModeSig> {
        let bound = self.specs.get(ty.0 as usize)?.as_ref()?;
        TerminalModeSig::from_bound(bound, terminal)
    }

    fn admits(&self, ty: TermKey, terminal: u32, key: &ModeKey, device: bool) -> bool {
        self.terminal_sig(ty, terminal)
            .is_some_and(|sig| sig.admits(key, device))
    }

    fn eval_link(
        &self,
        classifier: &Classifier<'_, '_>,
        link: &FlatLink,
        net_clauses: &[PassiveNetClause],
        objectives: &[String],
        tie_order: Option<&[usize]>,
        set: &ConstraintSet,
        relevant_obs: &[&ConstraintObligation],
    ) -> R<RouteEval> {
        let rate_key = classifier.rate_key(link);
        match &rate_key {
            RateKey::Unbound => {
                return fail("missing aggregate cable specification");
            }
            RateKey::Inconsistent => {
                return fail("aggregate passive path has inconsistent configured modes");
            }
            RateKey::Mode {
                key,
                protocol,
                modes,
            } if net_clauses.is_empty() && objectives.is_empty() => {
                let Some(rate) = key.1.filter(|rate| *rate > 0) else {
                    return Ok(RouteEval::Incomplete);
                };
                for (at, step) in link.steps.iter().enumerate() {
                    if !step.cable {
                        continue;
                    }
                    for before in [true, false] {
                        let Some((ty, terminal)) = neighbor(link, at, before) else {
                            return fail("aggregate route endpoint is not a device");
                        };
                        if !self.admits(ty, terminal, key, false) {
                            return fail(
                                "aggregate route tuple absent from endpoint specification",
                            );
                        }
                    }
                }
                for (ty, terminal) in [link.a, link.b] {
                    if !self.admits(ty, terminal, key, true) {
                        return fail("aggregate route tuple absent from endpoint specification");
                    }
                }
                return Ok(RouteEval::Choices(vec![ChoiceOption {
                    rate,
                    protocol: protocol.clone(),
                    cables: modes.clone(),
                    pref_ranks: Vec::new(),
                }]));
            }
            _ => {}
        }

        let start_sig = self.terminal_sig(link.a.0, link.a.1);
        let end_sig = self.terminal_sig(link.b.0, link.b.1);
        let end_sigs: Vec<TerminalModeSig> = [start_sig, end_sig].into_iter().flatten().collect();

        let cable_indices: Vec<usize> = link
            .steps
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.cable.then_some(i))
            .collect();
        if cable_indices.is_empty() {
            return fail("missing aggregate route tuple");
        }
        let is_single_cable = cable_indices.len() == 1;
        let mut cables_sig: Vec<PassiveCableClassSig> = Vec::with_capacity(cable_indices.len());
        let mut cable_protocols: Vec<HashMap<String, Protocol>> =
            Vec::with_capacity(cable_indices.len());

        for &at in &cable_indices {
            let step = &link.steps[at];
            let Some(bound) = self.specs[step.ty.0 as usize].as_ref() else {
                return fail("missing aggregate cable specification");
            };
            let length_nm = self.cable_length_nm(step.ty);
            let neighbors: Vec<TerminalModeSig> = [true, false]
                .into_iter()
                .filter_map(|before| neighbor(link, at, before))
                .filter_map(|(ty, pin)| self.terminal_sig(ty, pin))
                .collect();
            let candidates = if is_single_cable {
                cable_candidates_for_mates(bound, length_nm, &neighbors, &end_sigs)
            } else {
                cable_candidates_for_passive_segment(bound, length_nm, &neighbors)
            };
            let length_unknown = length_nm
                .is_none()
                .then(|| format!("cable '{}'", bound.specification.id));
            cables_sig.push(PassiveCableClassSig {
                stock_id: bound.specification.id.clone(),
                length_unknown,
                candidates,
            });
            let protos: HashMap<String, Protocol> = bound
                .modes
                .iter()
                .map(|(k, v)| (k.clone(), v.protocol.clone()))
                .collect();
            cable_protocols.push(protos);
        }

        // Check if any candidate with zero or unknown rate passes non-rate requirements and could
        // complete across every cable step (matching `verilog_bandwidth::select`).
        let nonrate_clauses: Vec<PassiveNetClause> = net_clauses
            .iter()
            .filter(|c| {
                !matches!(
                    c.property,
                    PassiveClauseProperty::RequireRateBps | PassiveClauseProperty::MinRateBps
                )
            })
            .cloned()
            .collect();
        let mut segment_domains: Vec<BTreeSet<ModeKey>> = vec![BTreeSet::new(); cables_sig.len()];
        for (ci, cab) in cables_sig.iter().enumerate() {
            for cand in &cab.candidates {
                if cand.rate_bps == Some(0) {
                    // Check non-rate feasibility for rate == 0.
                    let key_nonrate = PassivePathClassKey {
                        cables: vec![PassiveCableClassSig {
                            stock_id: cab.stock_id.clone(),
                            length_unknown: cab.length_unknown.clone(),
                            candidates: vec![cand.clone()],
                        }],
                        tie_order: vec![0],
                        net_clauses: nonrate_clauses
                            .iter()
                            .filter(|c| c.cable_indices.contains(&ci))
                            .map(|c| {
                                let mut c2 = c.clone();
                                c2.cable_indices = vec![0];
                                c2
                            })
                            .collect(),
                        objectives: objectives.to_vec(),
                    };
                    if choose_passive_path_modes(&key_nonrate).is_ok() {
                        return Ok(RouteEval::Incomplete);
                    }
                }
                let relevant_hard: Vec<PassiveNetClause> = net_clauses
                    .iter()
                    .filter(|c| c.cable_indices.contains(&ci))
                    .map(|c| {
                        let mut c2 = c.clone();
                        c2.cable_indices = vec![0];
                        c2
                    })
                    .collect();
                let single_key = PassivePathClassKey {
                    cables: vec![PassiveCableClassSig {
                        stock_id: cab.stock_id.clone(),
                        length_unknown: cab.length_unknown.clone(),
                        candidates: vec![cand.clone()],
                    }],
                    tie_order: vec![0],
                    net_clauses: relevant_hard,
                    objectives: objectives.to_vec(),
                };
                match choose_passive_path_modes(&single_key) {
                    Ok(_) => {
                        segment_domains[ci].insert(cand.mode_key.clone());
                    }
                    Err(PassiveModeError::MissingRate { .. }) if cand.rate_bps.is_none() => {
                        let key_nonrate = PassivePathClassKey {
                            cables: vec![PassiveCableClassSig {
                                stock_id: cab.stock_id.clone(),
                                length_unknown: cab.length_unknown.clone(),
                                candidates: vec![cand.clone()],
                            }],
                            tie_order: vec![0],
                            net_clauses: nonrate_clauses
                                .iter()
                                .filter(|c| c.cable_indices.contains(&ci))
                                .map(|c| {
                                    let mut c2 = c.clone();
                                    c2.cable_indices = vec![0];
                                    c2
                                })
                                .collect(),
                            objectives: objectives.to_vec(),
                        };
                        if choose_passive_path_modes(&key_nonrate).is_ok() {
                            segment_domains[ci].insert(cand.mode_key.clone());
                        }
                    }
                    Err(
                        PassiveModeError::NoCommonMode { .. }
                        | PassiveModeError::ConflictingHard { .. },
                    ) => {}
                    Err(PassiveModeError::InvalidHardRequirement { .. }) => {
                        return fail("invalid hard cable-mode requirement");
                    }
                    Err(PassiveModeError::PreferenceError { message, .. }) => {
                        return fail(message);
                    }
                    Err(e) => {
                        return fail(format!("passive mode check failed: {e:?}"));
                    }
                }
            }
        }
        let could_complete_seed = |seed: &ModeKey| -> bool {
            segment_domains.iter().all(|dom| {
                dom.iter().any(|cand| {
                    cand.0 == seed.0
                        && (seed.1.is_none() || cand.1.is_none() || cand.1 == seed.1)
                        && cand.2 == seed.2
                })
            })
        };
        if segment_domains
            .iter()
            .flat_map(|d| d.iter())
            .filter(|t| t.1.is_none())
            .any(could_complete_seed)
        {
            return Ok(RouteEval::Incomplete);
        }

        let mut common: Option<BTreeSet<ModeKey>> = None;
        for dom in &segment_domains {
            let known: BTreeSet<ModeKey> = dom.iter().filter(|t| t.1.is_some()).cloned().collect();
            common = Some(match common {
                None => known,
                Some(prev) => prev.intersection(&known).cloned().collect(),
            });
        }
        let common = common.unwrap_or_default();
        let default_tie: Vec<usize> = (0..cables_sig.len()).collect();
        let tie_vec: Vec<usize> = tie_order.unwrap_or(&default_tie).to_vec();

        let mut options = Vec::new();
        for tuple in common {
            let Some(rate) = tuple.1.filter(|r| *r > 0) else {
                continue;
            };
            if link.steps.iter().enumerate().any(|(at, step)| {
                step.cable
                    && [true, false].into_iter().any(|before| {
                        neighbor(link, at, before)
                            .is_none_or(|(ty, pin)| !self.admits(ty, pin, &tuple, false))
                    })
            }) || [link.a, link.b]
                .into_iter()
                .any(|(ty, pin)| !self.admits(ty, pin, &tuple, true))
            {
                continue;
            }
            let subset_cables: Vec<PassiveCableClassSig> = cables_sig
                .iter()
                .map(|c| PassiveCableClassSig {
                    stock_id: c.stock_id.clone(),
                    length_unknown: c.length_unknown.clone(),
                    candidates: c
                        .candidates
                        .iter()
                        .filter(|cand| cand.mode_key == tuple)
                        .cloned()
                        .collect(),
                })
                .collect();
            if subset_cables.iter().any(|c| c.candidates.is_empty()) {
                continue;
            }
            let key = PassivePathClassKey {
                cables: subset_cables,
                tie_order: tie_vec.clone(),
                net_clauses: net_clauses.to_vec(),
                objectives: objectives.to_vec(),
            };
            match choose_passive_path_modes(&key) {
                Ok(sol) => {
                    let chosen_names: Vec<String> =
                        sol.cable_modes.into_iter().map(|c| c.mode).collect();
                    let proto = cable_protocols[0]
                        .get(&chosen_names[0])
                        .cloned()
                        .context("missing aggregate route protocol")?;
                    let pref_ranks = sol
                        .assessments
                        .into_iter()
                        .map(|a| (a.clause_index, a.rank))
                        .collect();
                    options.push(ChoiceOption {
                        rate,
                        protocol: proto,
                        cables: chosen_names,
                        pref_ranks,
                    });
                }
                Err(
                    PassiveModeError::NoCommonMode { .. }
                    | PassiveModeError::ConflictingHard { .. },
                ) => continue,
                Err(
                    PassiveModeError::MissingRate { .. } | PassiveModeError::IncompleteFacts { .. },
                ) => {
                    let _ = (set, relevant_obs);
                    return Ok(RouteEval::Incomplete);
                }
                Err(PassiveModeError::MissingLength { .. }) => {
                    return fail("missing aggregate cable length");
                }
                Err(PassiveModeError::PreferenceError { message, .. }) => {
                    return fail(message);
                }
                Err(e) => {
                    return fail(format!("passive path mode selection failed: {e:?}"));
                }
            }
        }
        if options.is_empty() {
            return Ok(RouteEval::NoMode);
        }
        options.sort_by(|a, b| {
            let order_a: Vec<&str> = a.cables.iter().map(String::as_str).collect();
            let order_b: Vec<&str> = b.cables.iter().map(String::as_str).collect();
            if objectives.is_empty() {
                order_a.cmp(&order_b)
            } else {
                (&a.pref_ranks, &order_a).cmp(&(&b.pref_ranks, &order_b))
            }
        });
        Ok(RouteEval::Choices(options))
    }

    fn choose(&self, link: &FlatLink) -> (Outcome, bool, Vec<u64>, Option<String>) {
        let start_sig = self.terminal_sig(link.a.0, link.a.1);
        let end_sig = self.terminal_sig(link.b.0, link.b.1);
        let end_sigs: Vec<TerminalModeSig> = [start_sig, end_sig].into_iter().flatten().collect();
        let cable_indices: Vec<usize> = link
            .steps
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.cable.then_some(i))
            .collect();
        if cable_indices.is_empty() {
            return (Outcome::NoMode, false, Vec::new(), None);
        }
        let is_single_cable = cable_indices.len() == 1;
        let mut cables_sig = Vec::with_capacity(cable_indices.len());
        let mut cable_protocols = Vec::with_capacity(cable_indices.len());
        let mut all_tuples: BTreeSet<ModeKey> = BTreeSet::new();
        for &at in &cable_indices {
            let step = &link.steps[at];
            let Some(bound) = self.specs[step.ty.0 as usize].as_ref() else {
                return (Outcome::NoMode, false, Vec::new(), None);
            };
            let length_nm = self.cable_length_nm(step.ty);
            let neighbors: Vec<TerminalModeSig> = [true, false]
                .into_iter()
                .filter_map(|before| neighbor(link, at, before))
                .filter_map(|(ty, pin)| self.terminal_sig(ty, pin))
                .collect();
            let candidates = if is_single_cable {
                cable_candidates_for_mates(bound, length_nm, &neighbors, &end_sigs)
            } else {
                cable_candidates_for_passive_segment(bound, length_nm, &neighbors)
            };
            if candidates
                .iter()
                .any(|c| c.rate_bps.is_none() || c.rate_bps == Some(0))
            {
                return (Outcome::Incomplete, false, Vec::new(), None);
            }
            for c in &candidates {
                all_tuples.insert(c.mode_key.clone());
            }
            cable_protocols.push(
                bound
                    .modes
                    .iter()
                    .map(|(k, v)| (k.clone(), v.protocol.clone()))
                    .collect::<HashMap<_, _>>(),
            );
            cables_sig.push(PassiveCableClassSig {
                stock_id: bound.specification.id.clone(),
                length_unknown: None,
                candidates,
            });
        }
        let mut options: Vec<(String, u64, Protocol)> = Vec::new();
        for tuple in all_tuples {
            let Some(rate) = tuple.1.filter(|r| *r > 0) else {
                continue;
            };
            if [link.a, link.b]
                .into_iter()
                .any(|(ty, pin)| !self.admits(ty, pin, &tuple, true))
            {
                continue;
            }
            let subset: Vec<PassiveCableClassSig> = cables_sig
                .iter()
                .map(|c| PassiveCableClassSig {
                    stock_id: c.stock_id.clone(),
                    length_unknown: None,
                    candidates: c
                        .candidates
                        .iter()
                        .filter(|cand| cand.mode_key == tuple)
                        .cloned()
                        .collect(),
                })
                .collect();
            if subset.iter().any(|c| c.candidates.is_empty()) {
                continue;
            }
            let key = PassivePathClassKey {
                tie_order: (0..subset.len()).collect(),
                cables: subset,
                net_clauses: Vec::new(),
                objectives: Vec::new(),
            };
            if let Ok(sol) = choose_passive_path_modes(&key) {
                if let Some(proto) = cable_protocols[0].get(&sol.cable_modes[0].mode) {
                    options.push((sol.cable_modes[0].mode.clone(), rate, proto.clone()));
                }
            }
        }
        options.sort_by(|a, b| a.0.cmp(&b.0));
        let Some((first, rate, _protocol)) = options.first() else {
            return (Outcome::NoMode, false, Vec::new(), None);
        };
        let flexible = options.iter().any(|(_, r, _)| r != rate);
        let rates = options.iter().map(|(_, r, _)| *r).collect();
        (Outcome::Rate, flexible, rates, Some(first.clone()))
    }
}

/// The step a cable end meets: the terminal of the part that the step before, or the step after,
/// leaves it at.
fn neighbor(link: &FlatLink, at: usize, before: bool) -> Option<(TermKey, u32)> {
    let steps: &[StepSig] = &link.steps;
    if before {
        match at.checked_sub(1) {
            None => Some(link.a),
            Some(i) if !steps[i].cable => Some((steps[i].ty, steps[i].pin_out)),
            Some(_) => None,
        }
    } else if at + 1 == steps.len() {
        Some(link.b)
    } else if !steps[at + 1].cable {
        Some((steps[at + 1].ty, steps[at + 1].pin_in))
    } else {
        None
    }
}

struct NetClauseEntry<'a> {
    author: TermKey,
    target_rank: usize,
    property: PassiveClauseProperty,
    value: PassiveClauseValue,
    cables: Vec<Vec<LocalCell>>,
    _marker: std::marker::PhantomData<&'a ()>,
}

struct NetClauseTable<'a> {
    entries: Vec<NetClauseEntry<'a>>,
    unique_author_bases: HashMap<TermKey, Vec<LocalCell>>,
}

impl<'a> NetClauseTable<'a> {
    fn new(
        cx: &BuildCx<'_>,
        all: &[(TermKey, std::borrow::Cow<'a, ConstraintObligation>)],
    ) -> Result<Self> {
        let ids = cx.ids();
        let root = ids.root();
        let mut raw: Vec<(TermKey, String, PassiveClauseProperty, PassiveClauseValue)> = Vec::new();
        for &(author, ref ob) in all {
            if ob.kind != ObjectKind::Net {
                continue;
            }
            let prop = PassiveClauseProperty::from_constraint(ob.property);
            if prop == PassiveClauseProperty::Other {
                continue;
            }
            let val = PassiveClauseValue::from_constraint(ob.property, &ob.value);
            raw.push((author, ob.target.clone(), prop, val));
        }
        let mut unique_author_bases = HashMap::new();
        let mut ranked_targets: BTreeSet<String> = BTreeSet::new();
        let mut resolved_raw = Vec::with_capacity(raw.len());
        for (author, target, prop, val) in raw {
            let (cables, _leaves_block) = match net_cable_chains(cx, author, &target) {
                Ok(v) => v,
                Err(_) => (Vec::new(), false),
            };
            let pfx = if author == root {
                String::new()
            } else {
                least_prefix(cx, author).unwrap_or_default()
            };
            let abs_target = join(&pfx, &target);
            ranked_targets.insert(abs_target.clone());
            if author != root
                && ids.block(author).placements == 1
                && !unique_author_bases.contains_key(&author)
            {
                if let Some(base) = first_placement(cx, author) {
                    unique_author_bases.insert(author, base.into_iter().map(|(_, c)| c).collect());
                }
            }
            resolved_raw.push((author, abs_target, prop, val, cables));
        }
        let rank_map: HashMap<String, usize> = ranked_targets
            .into_iter()
            .enumerate()
            .map(|(i, s)| (s, i))
            .collect();
        let entries = resolved_raw
            .into_iter()
            .map(
                |(author, abs_target, property, value, cables)| NetClauseEntry {
                    author,
                    target_rank: rank_map[&abs_target],
                    property,
                    value,
                    cables,
                    _marker: std::marker::PhantomData,
                },
            )
            .collect();
        Ok(Self {
            entries,
            unique_author_bases,
        })
    }

    fn clauses_for(
        &self,
        cx: &BuildCx<'_>,
        route_cables: &[(TermKey, Vec<LocalCell>)],
    ) -> Vec<PassiveNetClause> {
        if self.entries.is_empty() {
            return Vec::new();
        }
        let root = cx.ids().root();
        let mut out = Vec::new();
        for entry in &self.entries {
            let mut indices = Vec::new();
            for (ci, (scope, chain)) in route_cables.iter().enumerate() {
                let mut matched = false;
                let terms = terms_along(cx, *scope, chain);
                for k in 0..=chain.len() {
                    if terms[k] == entry.author
                        && entry.cables.iter().any(|c| c.as_slice() == &chain[k..])
                    {
                        matched = true;
                        break;
                    }
                }
                if !matched && entry.author == root && *scope != root {
                    if let Some(base) = self.unique_author_bases.get(scope) {
                        let mut full = base.clone();
                        full.extend_from_slice(chain);
                        if entry.cables.iter().any(|c| *c == full) {
                            matched = true;
                        }
                    }
                }
                if matched {
                    indices.push(ci);
                }
            }
            if !indices.is_empty() {
                out.push(PassiveNetClause {
                    target_rank: entry.target_rank,
                    property: entry.property,
                    value: entry.value.clone(),
                    cable_indices: indices,
                });
            }
        }
        out
    }
}

type ParentsMap = HashMap<TermKey, Vec<(TermKey, Vec<LocalCell>)>>;

fn build_parents_map_of(
    terms: impl Iterator<Item = TermKey>,
    source: &dyn WireSource,
) -> ParentsMap {
    let mut map: ParentsMap = HashMap::new();
    for term in terms {
        let mut by_child: HashMap<TermKey, Vec<LocalCell>> = HashMap::new();
        for idx in 0..source.cell_count(term) {
            let cell = LocalCell(idx as u32);
            let child = source.child(term, cell);
            by_child.entry(child).or_default().push(cell);
        }
        for (child, cells) in by_child {
            map.entry(child).or_default().push((term, cells));
        }
    }
    map
}

fn build_parents_map(cx: &BuildCx<'_>) -> ParentsMap {
    build_parents_map_of(cx.ids().keys(), cx)
}

#[derive(Clone)]
struct CompletedRoute {
    weight: u128,
    link: FlatLink,
    cables: Vec<(TermKey, Vec<LocalCell>)>,
    /// When the route returns to the exact same placement of `scope_term`: `(chain_in_scope, pin)`.
    same_scope_far: Option<(Vec<LocalCell>, u32)>,
    /// Canonical key of the physical route for deduplicating `link_splits` across scopes.
    physical_key: (TermKey, Vec<LocalCell>, u32),
    /// Placement context key for distinguishing placement-dependent variants of a scope.
    variant_key: Vec<(TermKey, LocalCell)>,
}

enum MemberTrace {
    Unrouted,
    Completed(CompletedRoute),
}

enum ScopeWalk {
    Unrouted,
    Exported {
        steps: Vec<StepSig>,
        cables: Vec<(TermKey, Vec<LocalCell>)>,
        net: super::internal::LocalNet,
        offset: u64,
        last_cable: bool,
    },
    Closed {
        link: FlatLink,
        cables: Vec<(TermKey, Vec<LocalCell>)>,
        far_chain: Vec<LocalCell>,
        far_pin: u32,
        far_is_device: bool,
    },
}

fn walk_in_term<W: WireSource + ?Sized>(
    cx: &W,
    term: TermKey,
    start: &Pinned,
    start_type: TermKey,
    mut steps: Vec<StepSig>,
    mut cables: Vec<(TermKey, Vec<LocalCell>)>,
    mut last_cable: bool,
) -> Result<ScopeWalk> {
    let mut at = start.clone();
    loop {
        ensure!(steps.len() < 128, "loop in passive cable path");
        let here = canonical(cx, term, &at)?;
        let Some(ends) = net_ends(cx, term, &at)? else {
            if let Some((net, offset)) = terminal_net_export_in(cx, term, &at.chain, at.pin)? {
                return Ok(ScopeWalk::Exported {
                    steps,
                    cables,
                    net,
                    offset,
                    last_cable,
                });
            }
            return Ok(ScopeWalk::Unrouted);
        };
        let others: Vec<_> = ends
            .iter()
            .filter(|e| e.leaf != here && is_end(e.kind))
            .collect();
        if others.is_empty() {
            if let Some((net, offset)) = terminal_net_export_in(cx, term, &at.chain, at.pin)? {
                return Ok(ScopeWalk::Exported {
                    steps,
                    cables,
                    net,
                    offset,
                    last_cable,
                });
            }
            if !last_cable && steps.is_empty() {
                return Ok(ScopeWalk::Unrouted);
            }
            return Ok(ScopeWalk::Unrouted);
        }
        if others.len() > 1 {
            bail!(
                "{} ends on the net of {}",
                others.len(),
                super::wiring::render_terminal(cx, term, &at)?
            );
        }
        let next = others[0];
        if !last_cable {
            if next.kind != ComponentKind::Cable {
                return Ok(ScopeWalk::Unrouted);
            }
            let cable_terms = terms_along(cx, term, &next.leaf.chain);
            let cable_ty = *cable_terms.last().expect("a cable");
            let Some(partner) = cx.cable_partner(cable_ty, next.leaf.pin)? else {
                return Ok(ScopeWalk::Unrouted);
            };
            steps.push(StepSig {
                cable: true,
                ty: cable_ty,
                pin_in: next.leaf.pin.0,
                pin_out: partner.0,
            });
            cables.push((term, next.leaf.chain.clone()));
            last_cable = true;
            at = Pinned {
                chain: next.leaf.chain.clone(),
                pin: partner,
            };
        } else {
            match next.kind {
                ComponentKind::Panel => {
                    let panel_terms = terms_along(cx, term, &next.leaf.chain);
                    let panel_ty = *panel_terms.last().expect("a panel");
                    let Some(across) = cx.panel_across(panel_ty, next.leaf.pin)? else {
                        return Ok(ScopeWalk::Unrouted);
                    };
                    steps.push(StepSig {
                        cable: false,
                        ty: panel_ty,
                        pin_in: next.leaf.pin.0,
                        pin_out: across.0,
                    });
                    last_cable = false;
                    at = Pinned {
                        chain: next.leaf.chain.clone(),
                        pin: across,
                    };
                }
                k if k.is_device() => {
                    let far_terms = terms_along(cx, term, &next.leaf.chain);
                    let far_ty = *far_terms.last().expect("a device");
                    let far_chain = next
                        .outer
                        .as_ref()
                        .map_or_else(|| next.leaf.chain.clone(), |o| o.chain.clone());
                    let far_pin = next.outer.as_ref().map_or(next.leaf.pin.0, |o| o.pin.0);
                    let far_ty_outer = cx.term_at(term, &far_chain);
                    let link = FlatLink {
                        a: (start_type, start.pin.0),
                        steps,
                        b: (
                            if far_chain == next.leaf.chain {
                                far_ty
                            } else {
                                far_ty_outer
                            },
                            far_pin,
                        ),
                    };
                    return Ok(ScopeWalk::Closed {
                        link,
                        cables,
                        far_chain: next.leaf.chain.clone(),
                        far_pin: next.leaf.pin.0,
                        far_is_device: true,
                    });
                }
                _ => return Ok(ScopeWalk::Unrouted),
            }
        }
    }
}

fn climb_export<W: WireSource + ?Sized>(
    cx: &W,
    placements_of: &dyn Fn(TermKey) -> u128,
    parents: &ParentsMap,
    scope_term: TermKey,
    child_term: TermKey,
    net: super::internal::LocalNet,
    offset: u64,
    start_type: TermKey,
    start_pin: u32,
    steps: Vec<StepSig>,
    cables: Vec<(TermKey, Vec<LocalCell>)>,
    last_cable: bool,
    variant_key: Vec<(TermKey, LocalCell)>,
    scope_prefix: Vec<LocalCell>,
    out: &mut Vec<MemberTrace>,
) -> Result<()> {
    let Some(parent_list) = parents.get(&child_term) else {
        out.push(MemberTrace::Unrouted);
        return Ok(());
    };
    for &(parent, ref cells) in parent_list {
        let p_weight = placements_of(parent);
        if p_weight == 0 {
            continue;
        }
        let pins = cx.pins(parent)?;
        for &cell in cells {
            let mut next_scope_prefix = Vec::with_capacity(scope_prefix.len() + 1);
            next_scope_prefix.push(cell);
            next_scope_prefix.extend_from_slice(&scope_prefix);
            let mut next_variant = variant_key.clone();
            next_variant.push((parent, cell));
            let Some((p_net, p_offset)) = pins.net_above(cell, net, offset) else {
                out.push(MemberTrace::Unrouted);
                continue;
            };
            let mut ends = Vec::new();
            let resolved_pts = resolve_net_in(cx, parent, p_net, p_offset)?;
            let mut has_self_or_other = false;
            for end in attached(
                cx,
                parent,
                resolved_pts
                    .into_iter()
                    .map(|(chain, pin)| Pinned { chain, pin })
                    .collect(),
            )? {
                if !end.leaf.chain.starts_with(&[cell]) && is_end(end.kind) {
                    ends.push(end);
                } else {
                    has_self_or_other = true;
                }
            }
            let _ = has_self_or_other;
            if ends.is_empty() {
                if net_has_stub(&pins, p_net, p_offset) {
                    climb_export(
                        cx,
                        placements_of,
                        parents,
                        scope_term,
                        parent,
                        p_net,
                        p_offset,
                        start_type,
                        start_pin,
                        steps.clone(),
                        cables.clone(),
                        last_cable,
                        next_variant,
                        next_scope_prefix.clone(),
                        out,
                    )?;
                } else {
                    out.push(MemberTrace::Unrouted);
                }
                continue;
            }
            if ends.len() > 1 {
                bail!("multiple ends on parent net");
            }
            let next = &ends[0];
            let mut steps2 = steps.clone();
            let mut cables2 = cables.clone();
            if !last_cable {
                if next.kind != ComponentKind::Cable {
                    out.push(MemberTrace::Unrouted);
                    continue;
                }
                let cable_terms = terms_along(cx, parent, &next.leaf.chain);
                let cable_ty = *cable_terms.last().expect("a cable");
                let Some(partner) = cx.cable_partner(cable_ty, next.leaf.pin)? else {
                    out.push(MemberTrace::Unrouted);
                    continue;
                };
                steps2.push(StepSig {
                    cable: true,
                    ty: cable_ty,
                    pin_in: next.leaf.pin.0,
                    pin_out: partner.0,
                });
                cables2.push((parent, next.leaf.chain.clone()));
                let next_at = Pinned {
                    chain: next.leaf.chain.clone(),
                    pin: partner,
                };
                match walk_in_term(cx, parent, &next_at, start_type, steps2, cables2, true)? {
                    ScopeWalk::Unrouted => out.push(MemberTrace::Unrouted),
                    ScopeWalk::Closed {
                        mut link,
                        cables: c2,
                        far_chain,
                        far_pin,
                        far_is_device,
                    } => {
                        if !far_is_device {
                            out.push(MemberTrace::Unrouted);
                        } else {
                            link.a = (start_type, start_pin);
                            let same_scope_far = far_chain
                                .strip_prefix(next_scope_prefix.as_slice())
                                .map(|rest| (rest.to_vec(), far_pin));
                            let phys = c2
                                .first()
                                .map(|(t, ch)| {
                                    (*t, ch.clone(), link.steps.first().map_or(0, |s| s.pin_in))
                                })
                                .unwrap_or((parent, Vec::new(), 0));
                            out.push(MemberTrace::Completed(CompletedRoute {
                                weight: p_weight,
                                link,
                                cables: c2,
                                same_scope_far,
                                physical_key: phys,
                                variant_key: next_variant,
                            }));
                        }
                    }
                    ScopeWalk::Exported {
                        steps: s3,
                        cables: c3,
                        net: n3,
                        offset: o3,
                        last_cable: lc3,
                    } => {
                        climb_export(
                            cx,
                            placements_of,
                            parents,
                            scope_term,
                            parent,
                            n3,
                            o3,
                            start_type,
                            start_pin,
                            s3,
                            c3,
                            lc3,
                            next_variant,
                            next_scope_prefix.clone(),
                            out,
                        )?;
                    }
                }
            } else {
                // `last_cable == true`: expect a device or a panel in `parent`.
                match next.kind {
                    ComponentKind::Panel => {
                        let panel_terms = terms_along(cx, parent, &next.leaf.chain);
                        let panel_ty = *panel_terms.last().expect("a panel");
                        let Some(across) = cx.panel_across(panel_ty, next.leaf.pin)? else {
                            out.push(MemberTrace::Unrouted);
                            continue;
                        };
                        steps2.push(StepSig {
                            cable: false,
                            ty: panel_ty,
                            pin_in: next.leaf.pin.0,
                            pin_out: across.0,
                        });
                        let next_at = Pinned {
                            chain: next.leaf.chain.clone(),
                            pin: across,
                        };
                        match walk_in_term(
                            cx, parent, &next_at, start_type, steps2, cables2, false,
                        )? {
                            ScopeWalk::Unrouted => out.push(MemberTrace::Unrouted),
                            ScopeWalk::Closed {
                                mut link,
                                cables: c2,
                                far_chain,
                                far_pin,
                                far_is_device,
                            } => {
                                if !far_is_device {
                                    out.push(MemberTrace::Unrouted);
                                } else {
                                    link.a = (start_type, start_pin);
                                    let same_scope_far = far_chain
                                        .strip_prefix(next_scope_prefix.as_slice())
                                        .map(|rest| (rest.to_vec(), far_pin));
                                    let phys = c2
                                        .first()
                                        .map(|(t, ch)| {
                                            (
                                                *t,
                                                ch.clone(),
                                                link.steps.first().map_or(0, |s| s.pin_in),
                                            )
                                        })
                                        .unwrap_or((parent, Vec::new(), 0));
                                    out.push(MemberTrace::Completed(CompletedRoute {
                                        weight: p_weight,
                                        link,
                                        cables: c2,
                                        same_scope_far,
                                        physical_key: phys,
                                        variant_key: next_variant,
                                    }));
                                }
                            }
                            ScopeWalk::Exported {
                                steps: s3,
                                cables: c3,
                                net: n3,
                                offset: o3,
                                last_cable: lc3,
                            } => {
                                climb_export(
                                    cx,
                                    placements_of,
                                    parents,
                                    scope_term,
                                    parent,
                                    n3,
                                    o3,
                                    start_type,
                                    start_pin,
                                    s3,
                                    c3,
                                    lc3,
                                    next_variant,
                                    next_scope_prefix.clone(),
                                    out,
                                )?;
                            }
                        }
                    }
                    k if k.is_device() => {
                        let far_terms = terms_along(cx, parent, &next.leaf.chain);
                        let far_ty = *far_terms.last().expect("device");
                        let link = FlatLink {
                            a: (start_type, start_pin),
                            steps: steps2,
                            b: (far_ty, next.leaf.pin.0),
                        };
                        let same_scope_far = next
                            .leaf
                            .chain
                            .strip_prefix(next_scope_prefix.as_slice())
                            .map(|rest| (rest.to_vec(), next.leaf.pin.0));
                        let phys = cables2
                            .first()
                            .map(|(t, ch)| {
                                (*t, ch.clone(), link.steps.first().map_or(0, |s| s.pin_in))
                            })
                            .unwrap_or((parent, Vec::new(), 0));
                        out.push(MemberTrace::Completed(CompletedRoute {
                            weight: p_weight,
                            link,
                            cables: cables2,
                            same_scope_far,
                            physical_key: phys,
                            variant_key: next_variant,
                        }));
                    }
                    _ => out.push(MemberTrace::Unrouted),
                }
            }
        }
    }
    Ok(())
}

fn resolve_member_routes_with<W: WireSource + ?Sized>(
    cx: &W,
    placements_of: &dyn Fn(TermKey) -> u128,
    parents: &ParentsMap,
    scope_term: TermKey,
    pin: &Pin,
) -> Result<Vec<MemberTrace>> {
    let weight = placements_of(scope_term);
    if weight == 0 {
        return Ok(Vec::new());
    }
    let start_cells: Vec<LocalCell> = pin.chain.iter().map(|(_, c)| *c).collect();
    let start = Pinned {
        chain: start_cells,
        pin: LocalPin(pin.terminal),
    };
    match walk_in_term(
        cx,
        scope_term,
        &start,
        pin.ty,
        Vec::new(),
        Vec::new(),
        false,
    )? {
        ScopeWalk::Unrouted => Ok(vec![MemberTrace::Unrouted]),
        ScopeWalk::Closed {
            link,
            cables,
            far_chain,
            far_pin,
            far_is_device,
        } => {
            if !far_is_device {
                return Ok(vec![MemberTrace::Unrouted]);
            }
            let phys = cables
                .first()
                .map(|(t, ch)| (*t, ch.clone(), link.steps.first().map_or(0, |s| s.pin_in)))
                .unwrap_or((scope_term, Vec::new(), 0));
            Ok(vec![MemberTrace::Completed(CompletedRoute {
                weight,
                link,
                cables,
                same_scope_far: Some((far_chain, far_pin)),
                physical_key: phys,
                variant_key: Vec::new(),
            })])
        }
        ScopeWalk::Exported {
            steps,
            cables,
            net,
            offset,
            last_cable,
        } => {
            let mut out = Vec::new();
            climb_export(
                cx,
                placements_of,
                parents,
                scope_term,
                scope_term,
                net,
                offset,
                pin.ty,
                pin.terminal,
                steps,
                cables,
                last_cable,
                Vec::new(),
                Vec::new(),
                &mut out,
            )?;
            Ok(out)
        }
    }
}

fn resolve_member_routes(
    cx: &BuildCx<'_>,
    parents: &ParentsMap,
    scope_term: TermKey,
    pin: &Pin,
) -> Result<Vec<MemberTrace>> {
    #[cfg(test)]
    SOURCE_MEMBER_TRACES.set(SOURCE_MEMBER_TRACES.get() + 1);
    let ids = cx.ids();
    resolve_member_routes_with(cx, &|t| ids.block(t).placements, parents, scope_term, pin)
}

fn run(
    cx: &BuildCx<'_>,
    mut capture: Option<&mut Facts>,
    objectives_opt: Option<&[String]>,
) -> R<Summary> {
    let ids = cx.ids();
    let (all, set) = sources(cx)?;
    if !all.iter().any(|(_, ob)| relevant(ob.property)) {
        return Ok(Summary::default());
    }
    let set = set.expect("clauses come from a set");
    let specs = Specs::new(cx)?;
    let net_clause_table = NetClauseTable::new(cx, &all)?;
    let fallback_objectives: Vec<String> = if objectives_opt.is_none() {
        let mut inferred = Vec::new();
        if all.iter().any(|(_, ob)| ob.property == P::PreferredMode) {
            inferred.push("RT_PREFERRED_MODE".to_owned());
        }
        if all
            .iter()
            .any(|(_, ob)| ob.property == P::PreferredCableStock)
        {
            inferred.push("RT_PREFERRED_CABLE_STOCK".to_owned());
        }
        inferred
    } else {
        Vec::new()
    };
    let objectives = objectives_opt.unwrap_or(&fallback_objectives);

    // The clauses in the order the flat build visits them: by absolute target, kind, property,
    // and the order they were written in.
    let mut prefixes: HashMap<TermKey, String> = HashMap::new();
    let mut clauses: Vec<Clause<'_>> = Vec::new();
    for (order, (a, ob)) in all.into_iter().enumerate() {
        if !relevant(ob.property) {
            continue;
        }
        let prefix = prefixes
            .entry(a)
            .or_insert_with(|| least_prefix(cx, a).unwrap_or_default());
        let scoped = matches!(ob, std::borrow::Cow::Owned(_));
        let absolute = join(prefix, &ob.target);
        clauses.push(Clause {
            a,
            ob,
            scoped,
            order,
            absolute,
        });
    }
    clauses.sort_by(|x, y| {
        (&x.absolute, x.ob.kind, x.ob.property, x.order).cmp(&(
            &y.absolute,
            y.ob.kind,
            y.ob.property,
            y.order,
        ))
    });

    // First loop (`groups`): the kind of every clause and its value.
    for clause in &clauses {
        if clause.ob.kind != ObjectKind::Cell {
            return fail(words::NOT_A_CELL);
        }
        match (clause.ob.property, &clause.ob.value) {
            (
                P::BandwidthDownlinks
                | P::BandwidthUplinks
                | P::BandwidthDownlinkCells
                | P::BandwidthUplinkCells,
                V::PinReferences { .. } | V::CellReferences { .. },
            ) => {}
            (P::MaxOversubscription, _) => {}
            _ => return fail(words::INVALID_CLAUSE),
        }
    }

    // The scope of every clause is a cell.
    let mut contexts: Vec<Context> = Vec::new();
    let mut index_of: HashMap<(TermKey, Chain), usize> = HashMap::new();
    for (i, clause) in clauses.iter().enumerate() {
        let (chain, tail) = if clause.ob.target.is_empty() {
            if clause.a == ids.root() {
                return fail(words::BOUNDARY_MISMATCH);
            }
            (Vec::new(), String::new())
        } else {
            let Some(Resolved { chain, tail }) = resolve_from(cx, clause.a, &clause.ob.target)?
            else {
                return fail(words::BOUNDARY_MISMATCH);
            };
            (chain, tail)
        };
        if !tail.is_empty() {
            return fail(words::BOUNDARY_MISMATCH);
        }
        let slot = *index_of
            .entry((clause.a, chain.clone()))
            .or_insert_with(|| {
                contexts.push(Context {
                    a: clause.a,
                    target: chain.clone(),
                    target_rel: clause.ob.target.clone(),
                    absolute: clause.absolute.clone(),
                    clauses: Vec::new(),
                });
                contexts.len() - 1
            });
        contexts[slot].clauses.push(i);
    }

    // The pins of every clause are Computer or Switch pins (the capture).
    let mut captured: Vec<Vec<Vec<Pin>>> = vec![Vec::new(); clauses.len()];
    let mut mismatch = false;
    for (i, clause) in clauses.iter().enumerate() {
        if let V::CellReferences { cells } = &clause.ob.value {
            for cell in cells {
                let capture = capture
                    .as_deref_mut()
                    .map(|facts| facts.capture_of(clause.a));
                captured[i].extend(cell_pins(cx, clause.a, cell, capture)?);
            }
            continue;
        }
        let V::PinReferences { pins } = &clause.ob.value else {
            continue;
        };
        for pin in pins {
            match capture_pin(cx, clause.a, pin)? {
                Captured::Pins(found) => captured[i].push(found),
                Captured::Missing => {
                    mismatch = true;
                    captured[i].push(Vec::new());
                }
            }
        }
    }
    if mismatch {
        return fail(words::PIN_MISMATCH);
    }

    contexts.sort_by(|x, y| x.absolute.cmp(&y.absolute));
    if let Some(capture) = capture {
        capture.add(cx, &specs, &contexts, &clauses, &captured);
    }

    let mut scopes: Vec<Scope> = Vec::new();
    for context in &contexts {
        let prefix = prefixes[&context.a].clone();
        let mut down: Option<(BTreeSet<(Chain, u32)>, Vec<Pin>)> = None;
        let mut up: Option<(BTreeSet<(Chain, u32)>, Vec<Pin>)> = None;
        let mut bounds = Vec::new();
        let mut protocols: Vec<Protocol> = Vec::new();
        for &i in &context.clauses {
            let clause = &clauses[i];
            match (clause.ob.property, &clause.ob.value) {
                (
                    P::BandwidthDownlinks
                    | P::BandwidthUplinks
                    | P::BandwidthDownlinkCells
                    | P::BandwidthUplinkCells,
                    V::PinReferences { .. } | V::CellReferences { .. },
                ) => {
                    let empty = match &clause.ob.value {
                        V::PinReferences { pins } => pins.is_empty(),
                        V::CellReferences { cells } => cells.is_empty(),
                        _ => false,
                    };
                    if empty {
                        return fail(words::EMPTY_SET);
                    }
                    let mut seen = HashSet::new();
                    let mut selected = BTreeSet::new();
                    let mut members = Vec::new();
                    for pin in captured[i].iter().flatten() {
                        if !seen.insert(pin.selector.clone()) {
                            return fail(words::DUPLICATE_PIN);
                        }
                        if !pin.chain.starts_with(&context.target) {
                            return fail(words::OUTSIDE_BOUNDARY);
                        }
                        let bound = specs.specs[pin.ty.0 as usize]
                            .as_ref()
                            .expect("a captured pin has a specification");
                        let terminal = &bound.specification.terminals[pin.terminal as usize];
                        if terminal.modes.is_empty() {
                            return fail(words::no_modes(&join(&prefix, &pin.selector)));
                        }
                        for id in &terminal.modes {
                            let mode = bound.modes.get(id).ok_or_else(|| {
                                anyhow::anyhow!("missing aggregate endpoint mode {id}")
                            })?;
                            if !protocols.contains(&mode.protocol) {
                                protocols.push(mode.protocol.clone());
                            }
                        }
                        if !selected.insert((pin.chain.clone(), pin.terminal)) {
                            return fail(words::DUPLICATE_ROUTE);
                        }
                        members.push(pin.clone());
                    }
                    let slot = if matches!(
                        clause.ob.property,
                        P::BandwidthDownlinks | P::BandwidthDownlinkCells
                    ) {
                        &mut down
                    } else {
                        &mut up
                    };
                    match slot {
                        Some((previous, _)) => {
                            if *previous != selected {
                                return fail(words::CONFLICTING_MEMBERSHIP);
                            }
                        }
                        None => *slot = Some((selected, members)),
                    }
                }
                (
                    P::MaxOversubscription,
                    V::Ratio {
                        numerator,
                        denominator,
                    },
                ) => {
                    ratio(*numerator, *denominator)?;
                    bounds.push((*numerator, *denominator));
                }
                _ => return fail(words::INVALID_CLAUSE),
            }
        }
        if protocols.len() != 1 {
            return fail(words::protocols(&protocols));
        }
        let Some((_, down)) = down else {
            return fail(words::NEEDS_DOWNLINKS);
        };
        let Some((_, up)) = up else {
            return fail(words::NEEDS_UPLINKS);
        };
        if bounds.is_empty() {
            return fail(words::NEEDS_BOUND);
        }
        let down_keys: HashSet<(Vec<LocalCell>, u32)> = down
            .iter()
            .map(|p| (p.chain.iter().map(|(_, c)| *c).collect(), p.terminal))
            .collect();
        let up_keys: HashSet<(Vec<LocalCell>, u32)> = up
            .iter()
            .map(|p| (p.chain.iter().map(|(_, c)| *c).collect(), p.terminal))
            .collect();
        if !down_keys.is_disjoint(&up_keys) {
            return fail(words::OVERLAP);
        }
        scopes.push(Scope {
            down,
            up,
            bounds,
            protocol: protocols.pop().expect("one protocol"),
        });
    }

    let relevant_obs: Vec<&ConstraintObligation> = clauses
        .iter()
        .filter(|c| relevant(c.ob.property))
        .map(|c| c.ob.as_ref())
        .collect();
    let classifier = Classifier::new(cx)?;
    if objectives.is_empty()
        && !clauses
            .iter()
            .any(|clause| is_cable_clause(clause.ob.property))
    {
        if let Some(summary) =
            fixed_members::source_summary(cx, &contexts, &scopes, &specs, &classifier, set)?
        {
            #[cfg(test)]
            SOURCE_FIXED_MEMBER_SUMMARIES.with(|summaries| {
                summaries.borrow_mut().extend(
                    summary
                        .scopes
                        .iter()
                        .map(|scope| (scope.down_bps, scope.up_bps, scope.weight)),
                );
            });
            return Ok(summary);
        }
    }
    let parents = build_parents_map(cx);
    let mut assessed_links = HashSet::new();
    let all_members: HashSet<(TermKey, u32)> = scopes
        .iter()
        .flat_map(|scope| scope.down.iter().chain(&scope.up))
        .map(|pin| (pin.ty, pin.terminal))
        .collect();
    let mut member_scope_counts: HashMap<(TermKey, u32), usize> = HashMap::new();
    for scope in &scopes {
        let unique: HashSet<(TermKey, u32)> = scope
            .down
            .iter()
            .chain(&scope.up)
            .map(|pin| (pin.ty, pin.terminal))
            .collect();
        for member in unique {
            *member_scope_counts.entry(member).or_default() += 1;
        }
    }

    let mut rates: HashMap<(TermKey, u32), (u64, Protocol)> = HashMap::new();
    let mut members_read = 0usize;
    let mut sums = Vec::new();
    let mut sum_searched = Vec::new();
    let mut seeds: Vec<usize> = Vec::new();
    let mut sum_context: Vec<usize> = Vec::new();
    let mut provisional_splits: Vec<ProvisionalSplit> = Vec::new();
    let mut provisional_cable_overrides: Vec<(usize, TermKey, Vec<LocalCell>, String)> = Vec::new();
    let mut provisional_end_overrides: Vec<(usize, TermKey, Vec<LocalCell>, u32, String)> =
        Vec::new();
    let mut resolved_modes = ResolvedLinkModes::default();
    let mut recorded_phys: HashSet<(TermKey, Vec<LocalCell>, u32)> = HashSet::new();

    'contexts: for (ci, (context, scope)) in contexts.iter().zip(&scopes).enumerate() {
        let context_weight = ids.block(context.a).placements;
        if context_weight == 0 {
            continue;
        }
        let down_set: HashSet<(Vec<LocalCell>, u32)> = scope
            .down
            .iter()
            .map(|p| (p.chain.iter().map(|(_, c)| *c).collect(), p.terminal))
            .collect();
        let up_set: HashSet<(Vec<LocalCell>, u32)> = scope
            .up
            .iter()
            .map(|p| (p.chain.iter().map(|(_, c)| *c).collect(), p.terminal))
            .collect();

        // Resolve routes symbolically per member of this scope.
        struct PinVariantEval {
            weight: u128,
            variant_key: Vec<(TermKey, LocalCell)>,
            route: CompletedRoute,
            choices: Vec<ChoiceOption>,
        }
        let mut pin_evals: Vec<(&Pin, bool, Vec<PinVariantEval>)> = Vec::new();
        let mut coupled = false;
        let mut any_flexible = false;

        for (pin, is_down) in scope
            .down
            .iter()
            .map(|p| (p, true))
            .chain(scope.up.iter().map(|p| (p, false)))
        {
            members_read += 1;
            let traces = resolve_member_routes(cx, &parents, context.a, pin)?;
            if traces.is_empty() {
                return fail(words::NO_COMPLETED_ROUTE);
            }
            let mut evals = Vec::with_capacity(traces.len());
            for trace in traces {
                let MemberTrace::Completed(route) = trace else {
                    return fail(words::NO_COMPLETED_ROUTE);
                };
                if let Some(far_key) = &route.same_scope_far {
                    if is_down {
                        if up_set.contains(far_key) {
                            return fail(words::OVERLAP);
                        }
                        if down_set.contains(far_key) {
                            return fail(words::DUPLICATE_ROUTE);
                        }
                    } else {
                        if down_set.contains(far_key) {
                            return fail(words::OVERLAP);
                        }
                        if up_set.contains(far_key) {
                            return fail(words::DUPLICATE_ROUTE);
                        }
                    }
                }
                if all_members.contains(&route.link.b)
                    || member_scope_counts.get(&route.link.a).copied().unwrap_or(0) > 1
                {
                    coupled = true;
                }
                assessed_links.insert(route.link.clone().canonical());
                let nc = net_clause_table.clauses_for(cx, &route.cables);
                let choices = match specs.eval_link(
                    &classifier,
                    &route.link,
                    &nc,
                    objectives,
                    None,
                    set,
                    &relevant_obs,
                )? {
                    RouteEval::Incomplete => {
                        return Err(Stop::Fail(crate::verilog_bandwidth::incomplete_with(
                            relevant_obs.iter().copied(),
                            set,
                        )));
                    }
                    RouteEval::NoMode => {
                        return Err(Stop::Fail(
                            ConstraintRejection::new(
                                "no configured mode satisfies aggregate route hard clauses",
                            )
                            .with_obligations(relevant_obs.iter().copied(), set)
                            .into(),
                        ));
                    }
                    RouteEval::Choices(c) => c,
                };
                for ch in &choices {
                    ensure_protocol(&ch.protocol, &scope.protocol)?;
                }
                if choices.iter().any(|c| c.rate != choices[0].rate) {
                    any_flexible = true;
                }
                evals.push(PinVariantEval {
                    weight: route.weight,
                    variant_key: route.variant_key.clone(),
                    route,
                    choices,
                });
            }
            pin_evals.push((pin, is_down, evals));
        }

        // Partition placements of `context.a` when routes differ by placement variant; when all
        // variants of every pin yield identical rate domains, collapse into a single group of
        // weight `context_weight`.
        #[derive(Clone)]
        struct GroupEntry<'g> {
            weight: u128,
            per_pin: Vec<(&'g Pin, bool, &'g PinVariantEval)>,
        }
        let all_uniform = pin_evals.iter().all(|(_, _, evals)| {
            let first = &evals[0].choices;
            evals.iter().all(|e| {
                e.choices.len() == first.len()
                    && e.choices
                        .iter()
                        .zip(first)
                        .all(|(a, b)| a.rate == b.rate && a.cables == b.cables)
            })
        });

        let groups_for_context: Vec<GroupEntry<'_>> = if all_uniform {
            vec![GroupEntry {
                weight: context_weight,
                per_pin: pin_evals
                    .iter()
                    .map(|(p, d, evs)| (*p, *d, &evs[0]))
                    .collect(),
            }]
        } else {
            // Group by `variant_key` across all pins of the scope.
            let mut by_var: BTreeMap<Vec<(TermKey, LocalCell)>, Vec<Option<usize>>> =
                BTreeMap::new();
            for (pi, (_, _, evals)) in pin_evals.iter().enumerate() {
                for (ei, ev) in evals.iter().enumerate() {
                    let row = by_var
                        .entry(ev.variant_key.clone())
                        .or_insert_with(|| vec![None; pin_evals.len()]);
                    if row[pi].is_some() {
                        return fail("aggregate endpoint must select exactly one completed route");
                    }
                    row[pi] = Some(ei);
                }
            }
            let mut entries = Vec::with_capacity(by_var.len());
            for (_, idxs) in by_var {
                let mut per_pin = Vec::with_capacity(pin_evals.len());
                let mut w = 0u128;
                for (pi, opt_ei) in idxs.into_iter().enumerate() {
                    let ei = opt_ei.unwrap_or(0);
                    let (p, d, evs) = &pin_evals[pi];
                    let ev = &evs[ei];
                    w = ev.weight;
                    per_pin.push((*p, *d, ev));
                }
                entries.push(GroupEntry { weight: w, per_pin });
            }
            entries
        };

        for group in &groups_for_context {
            let default_down: Vec<u64> = group
                .per_pin
                .iter()
                .filter(|(_, d, _)| *d)
                .map(|(_, _, ev)| ev.choices[0].rate)
                .collect();
            let default_up: Vec<u64> = group
                .per_pin
                .iter()
                .filter(|(_, d, _)| !*d)
                .map(|(_, _, ev)| ev.choices[0].rate)
                .collect();
            let mut holds = true;
            for &(n, d) in &scope.bounds {
                holds &= within(
                    default_down.iter().copied(),
                    default_up.iter().copied(),
                    n,
                    d,
                )?;
            }

            let mut chosen_choice_idx: Vec<usize> = vec![0; group.per_pin.len()];
            let mut searched = false;
            if !holds {
                if !any_flexible {
                    return Err(Stop::Fail(
                        ConstraintRejection::new(words::BOUND_EXCEEDED)
                            .with_obligations(
                                context.clauses.iter().map(|&i| clauses[i].ob.as_ref()),
                                set,
                            )
                            .into(),
                    ));
                }
                if coupled {
                    seeds.push(ci);
                    continue 'contexts;
                }
                searched = true;
                let mut order: Vec<usize> = (0..group.per_pin.len()).collect();
                order.sort_by(|&a, &b| {
                    fabric_model::path_order::compare_paths(
                        &group.per_pin[a].0.selector,
                        &group.per_pin[b].0.selector,
                    )
                });
                let runs: Vec<CableRun> = order
                    .iter()
                    .map(|&pi| {
                        let (_, is_down, ev) = &group.per_pin[pi];
                        CableRun {
                            count: 1,
                            down: *is_down,
                            rates: ev.choices.iter().map(|c| c.rate).collect(),
                        }
                    })
                    .collect();
                let Some(phases) = mode_phases(&runs, &scope.bounds) else {
                    return Err(Stop::Fail(
                        ConstraintRejection::new(words::BOUND_EXCEEDED)
                            .with_obligations(
                                context.clauses.iter().map(|&i| clauses[i].ob.as_ref()),
                                set,
                            )
                            .into(),
                    ));
                };
                for (&pi, phase) in order.iter().zip(&phases) {
                    chosen_choice_idx[pi] = phase[0].0;
                }
            }

            let down_rates: Vec<u64> = group
                .per_pin
                .iter()
                .enumerate()
                .filter(|(_, (_, d, _))| *d)
                .map(|(pi, (_, _, ev))| ev.choices[chosen_choice_idx[pi]].rate)
                .collect();
            let up_rates: Vec<u64> = group
                .per_pin
                .iter()
                .enumerate()
                .filter(|(_, (_, d, _))| !*d)
                .map(|(pi, (_, _, ev))| ev.choices[chosen_choice_idx[pi]].rate)
                .collect();
            for &(n, d) in &scope.bounds {
                if !within(down_rates.iter().copied(), up_rates.iter().copied(), n, d)? {
                    return fail("the mode phases of a scope do not meet its bound");
                }
            }

            // Record resolved cable/end modes for `path_classes` & `tg_cable_mode`.
            let prov_idx = sums.len();
            for (pi, (pin, _, ev)) in group.per_pin.iter().enumerate() {
                let choice = &ev.choices[chosen_choice_idx[pi]];
                let member = (pin.ty, pin.terminal);
                if !searched && all_uniform {
                    rates.insert(member, (choice.rate, choice.protocol.clone()));
                } else {
                    rates.remove(&member);
                }
                if !choice.cables.is_empty() {
                    let evs_for_pin: &[PinVariantEval] = if all_uniform {
                        &pin_evals[pi].2
                    } else {
                        std::slice::from_ref(ev)
                    };
                    for ev_item in evs_for_pin {
                        for ((c_scope, c_chain), c_mode) in
                            ev_item.route.cables.iter().zip(&choice.cables)
                        {
                            let (tg_scope, tg_chain) = lift_cable_to_closing_term(
                                cx,
                                &ev_item.route.variant_key,
                                *c_scope,
                                c_chain,
                            );
                            provisional_cable_overrides.push((
                                prov_idx,
                                tg_scope,
                                tg_chain,
                                c_mode.clone(),
                            ));
                        }
                    }
                    let (a_mode, b_mode) =
                        classifier.selected_end_modes(&ev.route.link, &choice.cables);
                    provisional_end_overrides.push((
                        prov_idx,
                        context.a,
                        pin.chain.iter().map(|(_, c)| *c).collect(),
                        pin.terminal,
                        a_mode.clone(),
                    ));
                    let first_canon = ev.route.link.clone().canonical();
                    let same_canon = evs_for_pin
                        .iter()
                        .all(|e| e.route.link.clone().canonical() == first_canon);
                    if same_canon {
                        if recorded_phys.insert(ev.route.physical_key.clone()) {
                            let flipped = first_canon != ev.route.link;
                            let end_modes = if flipped {
                                (b_mode, a_mode)
                            } else {
                                (a_mode, b_mode)
                            };
                            provisional_splits.push(ProvisionalSplit {
                                prov_idx,
                                canon: first_canon,
                                end_modes,
                                weight: group.weight,
                            });
                        }
                    } else {
                        for ev_item in evs_for_pin {
                            if recorded_phys.insert(ev_item.route.physical_key.clone()) {
                                let (ea, eb) = classifier
                                    .selected_end_modes(&ev_item.route.link, &choice.cables);
                                let canon = ev_item.route.link.clone().canonical();
                                let flipped = canon != ev_item.route.link;
                                let end_modes = if flipped { (eb, ea) } else { (ea, eb) };
                                provisional_splits.push(ProvisionalSplit {
                                    prov_idx,
                                    canon,
                                    end_modes,
                                    weight: ev_item.weight,
                                });
                            }
                        }
                    }
                }
            }

            let down_sum: u128 = down_rates.iter().map(|r| u128::from(*r)).sum();
            let up_sum: u128 = up_rates.iter().map(|r| u128::from(*r)).sum();
            sum_context.push(ci);
            sum_searched.push(searched);
            sums.push(ScopeSum {
                term: context.a,
                target: context.target.clone(),
                target_rel: context.target_rel.clone(),
                weight: group.weight,
                instance: None,
                except: Vec::new(),
                under: None,
                except_under: Vec::new(),
                down_bps: down_sum,
                up_bps: up_sum,
                bounds: scope.bounds.clone(),
                member_rates: if searched || !all_uniform {
                    group
                        .per_pin
                        .iter()
                        .enumerate()
                        .map(|(pi, (pin, _, ev))| {
                            (
                                pin.chain.clone(),
                                pin.terminal,
                                ev.choices[chosen_choice_idx[pi]].rate,
                            )
                        })
                        .collect()
                } else {
                    Vec::new()
                },
            });
        }
    }

    if !seeds.is_empty() {
        let orig_weights: Vec<u128> = sums.iter().map(|s| s.weight).collect();
        let mut list_placements = |t: TermKey| -> R<Vec<Chain>> {
            let listed = cx.get::<super::constraints::PlacementsOf>(t)?;
            LISTED.with(|n| n.set(n.get() + listed.len()));
            ENUMERATED.with(|n| n.set(n.get() + listed.len()));
            Ok(listed.as_ref().clone())
        };
        let clauses_for = |cables: &[(TermKey, Vec<LocalCell>)]| -> Vec<PassiveNetClause> {
            net_clause_table.clauses_for(cx, cables)
        };
        let mut coupled = coupled_summary_with(
            cx,
            &classifier,
            &specs,
            &contexts,
            &scopes,
            &relevant_obs,
            set,
            &seeds,
            sums.into_iter()
                .zip(sum_context)
                .map(|(s, c)| (c, s))
                .collect(),
            provisional_splits,
            members_read,
            assessed_links.len(),
            rates,
            resolved_modes,
            &clauses_for,
            objectives,
            &|t| ids.block(t).placements,
            &mut list_placements,
        )?;
        let mut rem_cable_overrides: HashMap<(TermKey, Vec<LocalCell>), (String, bool)> =
            HashMap::new();
        for (prov_idx, tg_scope, tg_chain, mode) in provisional_cable_overrides {
            let rem = coupled.main_weights.get(prov_idx).copied().unwrap_or(0);
            if rem > 0 {
                let is_searched = sum_searched.get(prov_idx).copied().unwrap_or(false);
                rem_cable_overrides
                    .entry((tg_scope, tg_chain))
                    .and_modify(|(prev_m, prev_s)| {
                        if is_searched && !*prev_s {
                            *prev_m = mode.clone();
                            *prev_s = true;
                        }
                    })
                    .or_insert((mode, is_searched));
            }
        }
        for ((tg_scope, tg_chain), (mode, is_searched)) in rem_cable_overrides {
            if !is_searched {
                let terms = terms_along(cx, tg_scope, &tg_chain);
                if coupled
                    .summary
                    .resolved_modes
                    .override_for(&terms, &tg_chain)
                    .is_some()
                {
                    continue;
                }
            }
            coupled
                .summary
                .resolved_modes
                .cable_overrides
                .entry((tg_scope, tg_chain))
                .or_insert(mode);
        }
        let mut rem_end_overrides: HashMap<(TermKey, Vec<LocalCell>, u32), String> = HashMap::new();
        for (prov_idx, author, pin_chain, terminal, mode) in provisional_end_overrides {
            let rem = coupled.main_weights.get(prov_idx).copied().unwrap_or(0);
            if rem > 0 && rem == orig_weights.get(prov_idx).copied().unwrap_or(0) {
                rem_end_overrides.insert((author, pin_chain, terminal), mode);
            }
        }
        for (key, mode) in rem_end_overrides {
            coupled
                .summary
                .resolved_modes
                .end_overrides
                .entry(key)
                .or_insert(mode);
        }
        return Ok(coupled.summary);
    }

    for (_, tg_scope, tg_chain, mode) in provisional_cable_overrides {
        resolved_modes
            .cable_overrides
            .insert((tg_scope, tg_chain), mode);
    }
    for (_, author, pin_chain, terminal, mode) in provisional_end_overrides {
        resolved_modes
            .end_overrides
            .insert((author, pin_chain, terminal), mode);
    }
    for split in provisional_splits {
        commit_link_split(
            &mut resolved_modes,
            split.canon,
            split.end_modes,
            split.weight,
        );
    }

    Ok(Summary {
        scopes: sums,
        members: members_read,
        links_read: assessed_links.len(),
        rates: rates.into_iter().map(|(k, (rate, _))| (k, rate)).collect(),
        resolved_modes,
    })
}

fn ensure_protocol(route: &Protocol, group: &Protocol) -> R<()> {
    if route != group {
        return fail(format!(
            "aggregate route uses protocol {route:?}, not its group's {group:?}"
        ));
    }
    Ok(())
}

thread_local! {
    static CANDIDATES: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// The authored candidate budget (`ResolutionLimits::max_candidates`) that the search of the
/// coupled bounds counts its nodes against, the same budget the flat build uses (D5: it bounds
/// search work, never the choice of a track). Without a caller it is the resolution default.
pub fn candidate_budget() -> usize {
    CANDIDATES
        .with(std::cell::Cell::get)
        .unwrap_or_else(|| crate::verilog_resolution::ResolutionLimits::default().max_candidates)
}

/// Run `f` with the candidate budget `limit` for the bandwidth search.
pub fn with_candidate_budget<T>(limit: usize, f: impl FnOnce() -> T) -> T {
    let effective = CANDIDATES.with(|c| c.get().map_or(limit, |prev| prev.min(limit)));
    let previous = CANDIDATES.with(|c| c.replace(Some(effective)));
    let out = f();
    CANDIDATES.with(|c| c.set(previous));
    out
}

/// What the types decide of the modes of a passive path of two cables or more, without a
/// constraint clause on its cables (RT-ARCH-1020 step 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassiveModes {
    /// The flat `passive_path_choices` gives one result whatever the order of the cables: one
    /// tuple (the cables' modes agree) with a least mode name per cable.
    Decided,
    /// Several tuples are common to the cables and no tuple holds the least mode name of every
    /// cable: the flat result is the least vector in the order of the cables, which the types
    /// of the path do not give.
    NeedsOrder,
    /// No tuple is common to the cables: the flat build's fault, worded with the cables' names.
    NoCommon,
}

/// The mode facts of the cable types of a design, loaded once, for [`PassiveModes`].
pub struct PassiveSpecs(Specs);

impl PassiveSpecs {
    pub fn new(cx: &BuildCx<'_>) -> Result<Self> {
        Ok(Self(Specs::new(cx)?))
    }

    /// The verdict of one closed path.
    pub fn decide(&self, link: &FlatLink) -> PassiveModes {
        // Per cable: the admitted mode tuples, each with its least mode name.
        let mut domains: Vec<BTreeMap<ModeKey, String>> = Vec::new();
        for (at, step) in link.steps.iter().enumerate() {
            if !step.cable {
                continue;
            }
            let mut domain: BTreeMap<ModeKey, String> = BTreeMap::new();
            if let Some(bound) = self.0.specs[step.ty.0 as usize].as_ref() {
                let neighbors: Vec<(TermKey, u32)> = [true, false]
                    .into_iter()
                    .filter_map(|before| neighbor(link, at, before))
                    .collect();
                for (id, mode) in &bound.modes {
                    if !bound
                        .specification
                        .terminals
                        .iter()
                        .all(|terminal| terminal.modes.contains(id))
                    {
                        continue;
                    }
                    let key = mode_key(mode);
                    if neighbors
                        .iter()
                        .all(|&(ty, terminal)| self.0.admits(ty, terminal, &key, false))
                    {
                        // `bound.modes` iterates by mode name: the first is the least.
                        domain.entry(key).or_insert_with(|| id.clone());
                    }
                }
            }
            domains.push(domain);
        }
        let mut common: Option<BTreeSet<ModeKey>> = None;
        for domain in &domains {
            let keys: BTreeSet<ModeKey> = domain.keys().cloned().collect();
            common = Some(match common {
                None => keys,
                Some(previous) => previous.intersection(&keys).cloned().collect(),
            });
        }
        let common = common.unwrap_or_default();
        if common.is_empty() {
            return PassiveModes::NoCommon;
        }
        // The least name each cable can take over the common tuples.
        let least: Vec<&String> = domains
            .iter()
            .map(|domain| {
                common
                    .iter()
                    .map(|key| &domain[key])
                    .min()
                    .expect("a common tuple")
            })
            .collect();
        let pointwise = common
            .iter()
            .any(|key| domains.iter().zip(&least).all(|(d, l)| &d[key] == *l));
        if pointwise {
            PassiveModes::Decided
        } else {
            PassiveModes::NeedsOrder
        }
    }
}

thread_local! {
    static LISTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The placements the fold has listed on this thread since [`reset_listed`] (RT-ARCH-1020 law 1:
/// the class path lists none; a context placed once lists its one placement).
pub fn placements_listed() -> usize {
    LISTED.with(std::cell::Cell::get)
}

/// Reset the counter of [`placements_listed`].
pub fn reset_listed() {
    LISTED.with(|n| n.set(0));
    ENUMERATED.with(|n| n.set(0));
}

/// The pins one authored member cell denotes (RT_BANDWIDTH_DOWNLINK_CELLS and UPLINK_CELLS): a
/// Computer or Switch cell denotes the pins of every port it declares, a hierarchy cell the one
/// device pin that each of its declared port bits reaches inside it, in declared port and bit
/// order. One entry per pin path, as [`capture_pin`] returns them; a cell the flat build refuses
/// is refused with its words.
fn cell_pins(
    cx: &BuildCx<'_>,
    a: TermKey,
    cell: &str,
    capture: Option<&mut Capture>,
) -> R<Vec<Vec<Pin>>> {
    use super::wiring::{resolve_net_in, terms_along, WireSource};
    let ids = cx.ids();
    let Some(Resolved { chain, tail }) = resolve_from(cx, a, cell)? else {
        return fail(format!(
            "aggregate member cell {cell} is not an elaborated instance"
        ));
    };
    if !tail.is_empty() || chain.is_empty() {
        return fail(format!(
            "aggregate member cell {cell} is not an elaborated instance"
        ));
    }
    let ty = term_of(ids, &chain);
    let module = &cx.design().modules[ids.name(ty)];
    if module.ports.is_empty() {
        return fail(format!(
            "aggregate member cell {cell} declares no ports in the elaborated netlist"
        ));
    }
    let owner = render_chain(ids, &chain);
    let bound = cx.get::<Bound>(ty)?;
    let mut out = Vec::new();
    if let Some(bound) = bound_of(&bound) {
        if !bound.specification.kind.is_device() {
            return fail(format!(
                "aggregate member cell {cell} must be a Computer/Switch device or an HDL hierarchy cell"
            ));
        }
        for name in module.ports.keys() {
            let pin = format!("{owner}/{}", escape(name));
            match capture_pin(cx, a, &pin)? {
                Captured::Pins(found) => out.push(found),
                _ => return fail(words::PIN_MISMATCH),
            }
        }
        if let Some(capture) = capture {
            capture.add_cell(
                cx,
                &chain,
                cell,
                false,
                module.ports.keys().map(|name| join(&owner, &escape(name))),
            );
        }
        return Ok(out);
    }
    if module.attributes.contains_key("blackbox") {
        return fail(format!(
            "aggregate member cell {cell} is an unbound black box"
        ));
    }
    let pins = cx.pins(ty)?;
    for (name, port) in &module.ports {
        for k in 0..port.bits.len() {
            let selector = |index: i64| format!("{owner}/{}[{index}]", escape(name));
            let ordinal = if port.upto == 0 {
                k
            } else {
                port.bits.len() - 1 - k
            };
            let shown = selector(port.offset + ordinal as i64);
            let stub = pins
                .stubs
                .iter()
                .find(|s| s.port == *name && s.offset <= k as u64 && (k as u64) < s.offset + s.len);
            let mut reached: Vec<(Vec<(TermKey, super::LocalCell)>, u32)> = Vec::new();
            if let Some(stub) = stub {
                let offset = stub.net_offset + (k as u64 - stub.offset);
                for (below, pin) in resolve_net_in(cx, ty, stub.net, offset)? {
                    let terms = terms_along(cx, ty, &below);
                    let part = *terms.last().expect("a part");
                    if !cx.kind(part)?.is_some_and(|kind| kind.is_device()) {
                        continue;
                    }
                    let pairs = below
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (terms[i], *c))
                        .collect();
                    reached.push((pairs, pin.0));
                }
            }
            if reached.len() != 1 {
                return fail(format!(
                    "declared port bit {shown} of aggregate member cell {cell} reaches {} Computer/Switch pins inside the cell; exactly one is required",
                    reached.len()
                ));
            }
            let (below, terminal) = reached.remove(0);
            let mut device = chain.clone();
            device.extend(below);
            let device_ty = term_of(ids, &device);
            let device_bound = cx.get::<Bound>(device_ty)?;
            let Some(device_bound) = bound_of(&device_bound) else {
                return fail(words::PIN_MISMATCH);
            };
            let id = &device_bound.specification.terminals[terminal as usize].id;
            let device_module = &cx.design().modules[ids.name(device_ty)];
            let mut found = None;
            let mut pools_cache = None;
            for (interface, spec) in &device_bound.specification.interfaces {
                let terminals: &[String] = match &spec.binding {
                    TerminalBinding::Fixed { terminals } => terminals.as_slice(),
                    TerminalBinding::Pool { .. } => {
                        let pools = match &pools_cache {
                            Some(cached) => cached,
                            None => {
                                let loaded = cx
                                    .pool_terminals(device_ty, &device_bound.specification)?
                                    .into_owned();
                                pools_cache.insert(loaded)
                            }
                        };
                        let Some(slice) = pools.get(interface).map(Vec::as_slice) else {
                            continue;
                        };
                        slice
                    }
                    TerminalBinding::Template { .. } => continue,
                };
                if let Some(position) = terminals.iter().position(|t| t == id) {
                    let dport = &device_module.ports[interface];
                    let ordinal = if dport.upto == 0 {
                        position
                    } else {
                        terminals.len() - 1 - position
                    };
                    found = Some(format!(
                        "{}/{}[{}]",
                        render_chain(ids, &device),
                        escape(interface),
                        dport.offset + ordinal as i64
                    ));
                    break;
                }
            }
            let Some(path) = found else {
                return fail(words::PIN_MISMATCH);
            };
            match capture_pin(cx, a, &path)? {
                Captured::Pins(found) => out.push(found),
                _ => return fail(words::PIN_MISMATCH),
            }
        }
    }
    if let Some(capture) = capture {
        capture.add_cell(
            cx,
            &chain,
            cell,
            true,
            out.iter().flatten().map(|pin| pin.selector.clone()),
        );
    }
    Ok(out)
}

thread_local! {
    static ENUMERATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The placements the fallback of the coupled bounds has enumerated on this thread since
/// [`reset_listed`]: a repeated seed context that is not a class (its closure spans placements,
/// its cables lie outside one placement of `P`, or the classes do not account for its
/// placements). The corpus law keeps it at zero (RT-ARCH-1020 law 1).
pub fn placements_enumerated() -> usize {
    ENUMERATED.with(std::cell::Cell::get)
}

/// The cable cells a net clause reaches (RT-ARCH-1020 step 5, cable-mode clauses): the net named
/// by `target`, a path relative to the block `a` of the clause, resolved per term and never per
/// placement. The cells of the path give the term that holds the net (`tail` is the net's name in
/// it); its bits give (class, offset) in that term's net classes; the terminals behind each bit
/// are walked down (`resolve_net_in`), and the cable cells among them are returned as chains of
/// cells relative to `a`, sorted without repeats. The net's reach above its term (a port wire) is
/// reported by the second result: the cables there lie outside the block and belong to the
/// placement, not to the term.
pub fn net_cable_chains(
    cx: &BuildCx<'_>,
    a: TermKey,
    target: &str,
) -> Result<(Vec<Vec<super::LocalCell>>, bool)> {
    use super::wiring::{resolve_net_in, terms_along, WireSource};
    use fabric_verilog::elaborate::Bit;
    use fabric_verilog::specification::ComponentKind;
    let ids = cx.ids();
    let (chain, tail) = match resolve_from(cx, a, target)? {
        Some(Resolved { chain, tail }) => (chain, tail),
        None => (Vec::new(), target.to_owned()),
    };
    let term = chain.last().map_or(a, |&(p, c)| ids.child(p, c));
    let module = &cx.design().modules[ids.name(term)];
    let net = module
        .netnames
        .get(&tail)
        .ok_or_else(|| anyhow::anyhow!("net {target} is not a net of {}", ids.name(term)))?;
    let type_nets = &cx.design().nets.types[ids.name(term)];
    let pins = cx.pins(term)?;
    let mut found: BTreeSet<Vec<super::LocalCell>> = BTreeSet::new();
    let mut leaves_block = false;
    for bit in net.bits.iter() {
        let Bit::Wire(wire) = bit else {
            continue;
        };
        let Some((class, offset)) = type_nets.class_of_wire(wire) else {
            continue;
        };
        let local = super::internal::LocalNet(class);
        if pins
            .stubs
            .iter()
            .any(|s| s.net == local && s.net_offset <= offset && offset < s.net_offset + s.len)
        {
            leaves_block = true;
        }
        for (below, _) in resolve_net_in(cx, term, local, offset)? {
            let terms = terms_along(cx, term, &below);
            let part = *terms.last().expect("a part");
            if cx.kind(part)? == Some(ComponentKind::Cable) {
                let mut cells: Vec<super::LocalCell> =
                    chain.iter().map(|(_, cell)| *cell).collect();
                cells.extend(below.iter().copied());
                found.insert(cells);
            }
        }
    }
    Ok((found.into_iter().collect(), leaves_block))
}

#[cfg(test)]
mod tests;
