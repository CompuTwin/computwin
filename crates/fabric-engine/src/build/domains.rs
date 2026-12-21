//! Reachability domains on the term track (RT-ARCH-814 step 4b.6-1, piece 1).
//!
//! `verilog_hops::project` turns the reachability clauses into `fabric.required_reachability_domains`
//! (the domain key mapped to its member terminal paths, sorted as strings) and the bounds to check.
//! [`Domains`] gives the same result from the term track:
//!
//! - a domain declared in a `current_block` body is a [`Decl`] of its term: the terminals of its own
//!   pins (relative to the block) and the declarations it includes, each under the relative path of
//!   the child scope. Declarations are never flattened per placement;
//! - the placements of a declaration are classes ([`DomainClass`], RT-ARCH-1037): a declaration
//!   with a context (the chain of cell runs from the top to its term) and the number of
//!   placements. A claim (a domain nothing includes, at some placement) is an instance of a class;
//!   nothing here lists placements, and the set's size does not depend on how many there are.
//!   Splits are by type path, by run of cells, by claim or piece of an including domain, and where
//!   a clause of the root names one instance. [`DomainSet::unfold`] lists the instances (the
//!   oracle's tool on a minimal copy) and [`DomainSet::legacy_claims`] is the counted shim of the
//!   readers that still read one entry per claim;
//! - a domain of the root constraint set names its pins in full ([`ClassBody::Listed`]); a clause
//!   on a cell scope of a block is a declaration of the terminals relative to the block (`scope`);
//! - every refusal `project` makes about a pin or a group of clauses is made here in the same words
//!   (shared message functions of `verilog_hops`); the refusals `constraint_blocks` makes about
//!   inclusion and ownership are made in the same words from the declarations.
//!
//! Member positions fold over declared populations in natural path order ([`DomainSet::locate`]).
//! A child scope contributes a contiguous block when no other group enters its prefix. For
//! interleaved prefixes, rank adds the relevant local suffixes and selection follows the next
//! natural path segment, using the population of each branch.
//!
//! Not decided here: whether a member terminal is a lowered terminal of the fabric (a computer NIC
//! port, or a terminal that a cable or a link ends on); `project` makes that check against the flat
//! model, and the term track has no such list. See the ticket for the difference.
pub mod packet;

use super::constraints::{
    cell_index, render_chain_in, resolve, resolve_from, resolve_through, term_in, term_of, Whole,
};
use super::ids::Chain;
use super::placement_runs::{CellRun, Context as RunContext, Hop};
use super::wiring::{self, Structure, WireSource};
use super::{BuildCx, Fact};
use crate::verilog_hops::{
    named_domain_key, no_pin_binding_message, pin_outside_scope_message, relevant,
    DUPLICATE_TERMINAL_MESSAGE, MISSING_PINS_MESSAGE, PIN_IDENTITY_MESSAGE,
};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::identifier_escape::escape;
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    constraints::{
        ConstraintObligation, ConstraintProperty as P, ConstraintSet, ConstraintValue, ObjectKind,
    },
    specification::TerminalBinding,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};

pub mod cell_capture;
mod member_axes;
pub mod named_capture;
mod own;
pub mod paired_bridges;
mod rank;
pub(crate) use member_axes::MemberAxes;
pub use member_axes::{MemberAxis, MemberContext};
pub use own::OwnMembers;
pub(super) use rank::position_in;

/// A domain declared in a block body, relative to its term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decl {
    pub term: TermKey,
    pub name: String,
    /// Where it is declared (`file:line`), for the refusals.
    pub origin: String,
    /// The physical terminals of its own pins, as boxes relative to the block.
    pub own: OwnMembers,
    /// Index of the authored pin clause, whose HDL selectors can differ from physical terminals.
    pin_clause: Option<usize>,
    /// The declarations it includes, each under the relative path of the child scope.
    pub includes: Vec<(String, usize)>,
    /// Members of one placement: own terminals and those of every included declaration.
    pub len: u128,
    /// Two member populations share a path prefix and may need their ranks merged.
    pub interleaved: bool,
    /// The clauses written on the declaration (its pins, its bounds), as authored.
    pub clauses: Vec<ConstraintObligation>,
    /// The cells of each include's relative scope from the term, in the order of `includes`.
    pub chains: Vec<Chain>,
    /// `Some(target)` for the terminals a clause on a cell scope of the block names: the target is
    /// the cell path relative to the term, `own` the terminals relative to the term, no includes.
    pub scope: Option<String>,
    /// When a standalone declaration on a sub-block inside an enclosing device is lifted to that
    /// device, `term` is the enclosing device and `placement_prefix` holds the relative path from
    /// the device down to the sub-block so domain keys retain their authored `.../prefix:name`.
    pub placement_prefix: Option<String>,
    /// Authored includes prior to collapsing device-entering includes into `own`, used for diagnostics.
    pub(super) authored_includes: Vec<(String, usize)>,
    pub(super) authored_chains: Vec<Chain>,
    /// Source declaration `(orig_decl, prefix_inside_device)` when lifted onto an enclosing device.
    pub(super) lifted_from: Option<(usize, String)>,
}

impl Decl {
    /// Own HDL selectors before they are mapped to physical terminal identities.
    fn authored_pins(
        &self,
        cx: &BuildCx<'_>,
        evaluated: &fabric_verilog::constraints::Evaluated,
    ) -> Result<Vec<String>> {
        let Some(index) = self.pin_clause else {
            return Ok(Vec::new());
        };
        let ConstraintValue::PinReferences { pins } = &evaluated.scoped[index].obligation.value
        else {
            bail!("RT_REACHABILITY_TERMINALS requires pins");
        };
        let sets = cx.get::<super::scoped::ScopedSets>(Whole)?;
        set_pins(
            cx,
            &sets,
            index,
            pins,
            &format!("RT_REACHABILITY_TERMINALS on {}", self.name),
        )
    }
}

/// The members of one domain of the per-claim view ([`ClaimSet`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Members {
    /// The terminal paths, sorted.
    Listed(Vec<String>),
    /// A cell-scoped declaration keeps its own member order once. The
    /// placement prefix is applied when a consumer asks for an absolute name.
    Scoped {
        decl: usize,
        relative: Arc<[String]>,
        prefix: String,
    },
    /// The declaration at the placement `prefix` (the canonical path of the block, empty at the top).
    Composed { decl: usize, prefix: String },
}

/// The bound the flat `project` returns for a domain: the clauses that concern it.
#[derive(Debug, Clone)]
pub struct HopBound {
    pub scope: String,
    pub max: u32,
    pub origins: String,
    pub clauses: Vec<ConstraintObligation>,
}

#[derive(Debug, Clone)]
pub struct ComposedDomain {
    /// The key in `required_reachability_domains`.
    pub key: String,
    pub members: Members,
}

/// The declaration and placements represented by one bound in the ordered claim view.
#[derive(Debug, Clone)]
pub struct BoundContext {
    /// The originating declaration class in the source domain set.
    pub(super) class: usize,
    pub owner: TermKey,
    pub runs: Arc<[Hop]>,
    /// The concrete witness ordinal in `runs` and the stride of its fixed
    /// suffix through the represented placements.
    pub representative: u128,
    pub stride: u128,
    /// A shared physical switch lies outside the moving declaration. It and
    /// its component-wide witnesses stay at their actual placements.
    pub(crate) shared_anchor: Option<String>,
    /// A repeated closed component can have peers outside the declaring cell.
    pub(crate) closed_group: Option<Arc<super::internal::DomainGroup>>,
}

impl BoundContext {
    /// The selected root and its fixed declaring suffix. The witness must
    /// name an actual root in the group, whose covered ranks stay fixed.
    pub(crate) fn root_group(&self) -> Option<(&super::internal::DomainGroup, &Hop)> {
        let group = self.closed_group.as_ref()?;
        let (root, suffix) = self.runs.split_first()?;
        let stride = suffix.iter().try_fold(1u128, |count, hop| {
            count.checked_mul(u128::from(hop.run.len()))
        })?;
        let root_rank = u32::try_from(self.representative.checked_div(stride)?).ok()?;
        (root.run == group.run
            && stride == self.stride
            && root_rank < root.run.len()
            && (!group.is_sparse() || group.contains_cell(root.run.start + root_rank)))
        .then_some((group, root))
    }
}

/// Representative domain claims, in key order, with bounds in flat project order.
/// Each entry identifies its declaring class and the actual instances it represents.
/// The independent oracle may explicitly request every placement.
#[derive(Debug, Clone, Default)]
pub struct ClaimSet {
    pub domains: Vec<ComposedDomain>,
    pub bounds: Vec<HopBound>,
    pub decls: Vec<Decl>,
    /// How many instances each entry of `domains` and of `bounds` stands for (a representative of a
    /// local class stands for the class's count; empty means 1 each): RT-ARCH-1043.
    pub domain_weights: Vec<u128>,
    pub bound_weights: Vec<u128>,
    /// Aligned to `bounds`, even when a cell-scope declaration has listed members.
    pub bound_contexts: Vec<BoundContext>,
}

impl ClaimSet {
    /// Render the same evidence as the flat checker for this single rejected bound. Other
    /// placements stay represented by their runs. The public pins name HDL selectors, which
    /// can differ from the physical terminal names used to decide the bound.
    pub(super) fn bound_rejection(
        &self,
        cx: &BuildCx<'_>,
        evaluated: &fabric_verilog::constraints::Evaluated,
        bound: usize,
        words: String,
        mut clauses: Vec<ConstraintObligation>,
    ) -> Result<crate::verilog_constraints::ConstraintRejection> {
        use crate::verilog_constraints::ConstraintRejection;
        use fabric_verilog::constraint_diagnostics::domain_reference;
        let rejection = ConstraintRejection::new(words);
        let Some(target) = clauses
            .iter()
            .find(|c| c.kind == ObjectKind::Domain)
            .map(|c| c.target.clone())
        else {
            return Ok(rejection.with_obligations(&clauses, &evaluated.root));
        };
        if evaluated.root.domains.contains_key(&target) {
            return Ok(rejection.with_obligations(&clauses, &evaluated.root));
        }
        let (placement, name) = split_reference(&target)?;
        let owner = self.bound_contexts[bound].owner;
        let decl = self
            .decls
            .iter()
            .position(|d| {
                d.term == owner
                    && d.name == name
                    && match &d.placement_prefix {
                        None => true,
                        Some(p) => placement == p || placement.ends_with(&format!("/{p}")),
                    }
            })
            .with_context(|| format!("missing members for rejected domain {target}"))?;
        let source_decl = self.decls[decl]
            .lifted_from
            .as_ref()
            .map_or(decl, |(orig, _)| *orig);
        let source_owner = self.decls[source_decl].term;
        let source = evaluated
            .scoped_domains
            .iter()
            .find(|d| d.term == source_owner.0 && d.domain.name == name)
            .with_context(|| format!("missing declaration for rejected domain {target}"))?;
        for clause in &mut clauses {
            if clause.property != P::ReachabilityTerminals || clause.scope.is_none() {
                continue;
            }
            let mut pins = BTreeSet::new();
            let mut pending = vec![(source_decl, placement.to_owned())];
            while let Some((index, prefix)) = pending.pop() {
                let decl = &self.decls[index];
                for pin in decl.authored_pins(cx, evaluated)? {
                    pins.insert(join(&prefix, &pin));
                }
                for (relative, child) in &decl.authored_includes {
                    pending.push((*child, join(&prefix, relative)));
                }
            }
            clause.value = ConstraintValue::PinReferences {
                pins: pins.into_iter().collect(),
            };
        }
        let mut rejection = rejection.with_obligations(&clauses, &evaluated.root);
        let domain = fabric_verilog::constraint_domains::NetworkDomain {
            name: target,
            origins: source.domain.origins.clone(),
        };
        rejection.0.diagnostics[0]
            .declarations
            .push(domain_reference(&domain, &evaluated.root.source_documents));
        Ok(rejection)
    }

    /// The instances the domain at `index` stands for.
    pub fn domain_weight(&self, index: usize) -> u128 {
        self.domain_weights.get(index).copied().unwrap_or(1)
    }

    /// The instances the bound at `index` stands for.
    pub fn bound_weight(&self, index: usize) -> u128 {
        self.bound_weights.get(index).copied().unwrap_or(1)
    }
}

fn join(placement: &str, relative: &str) -> String {
    match (placement.is_empty(), relative.is_empty()) {
        (true, _) => relative.to_owned(),
        (false, true) => placement.to_owned(),
        (false, false) => format!("{placement}/{relative}"),
    }
}

fn split_reference(reference: &str) -> Result<(&str, &str)> {
    let at = reference
        .rfind(':')
        .with_context(|| format!("domain reference {reference} has no scope"))?;
    Ok((&reference[..at], &reference[at + 1..]))
}

/// The terminal path a pin selects, relative to `start` (`pin` is relative to it too): the owner's
/// path, then the escaped terminal, by the rule of `verilog_hops::pin_selections` and the checks of
/// `project`. Returns the terminal path and the owner's path.
pub(crate) fn terminal_of(cx: &BuildCx<'_>, start: TermKey, pin: &str) -> Result<(String, String)> {
    with_pin_binding(cx, start, pin, |_, owner, _, terminal, _, _| {
        (format!("{owner}/{}", escape(terminal)), owner.to_owned())
    })
}

/// Only a fabric port stands in for the contact it exports. Other exports
/// carry signals across a hierarchy boundary without moving the contact.
/// Use the same face classification and export chains as the wiring graph.
struct DeviceFaces;

impl Fact for DeviceFaces {
    type Key = TermKey;
    type Value = HashMap<wiring::Pinned, String>;
    const NAME: &'static str = "DomainDeviceFaces";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let mut faces = HashMap::new();
        let exports = cx.exports(term)?;
        for (name, row) in cx.get::<super::routes::Faces>(term)?.iter() {
            if !row.fabric_port || !exports.contains_key(&row.pin) {
                continue;
            }
            let face = wiring::Pinned {
                chain: Vec::new(),
                pin: super::internal::LocalPin(row.pin),
            };
            let leaf = wiring::canonical(cx, term, &face)?;
            ensure!(
                faces.insert(leaf, escape(name)).is_none(),
                "two device ports export one physical terminal"
            );
        }
        Ok(faces)
    }
}

fn lift_device_chain(
    cx: &BuildCx<'_>,
    chain: &[(TermKey, super::LocalCell)],
    tail: &str,
) -> Result<Option<String>> {
    for (depth, &(term, _)) in chain.iter().enumerate() {
        if !cx.kind(term)?.is_some_and(|kind| kind.is_device()) {
            continue;
        }
        let cells: Vec<_> = chain[depth..].iter().map(|&(_, cell)| cell).collect();
        let selected = wiring::terminal_from(cx, term, &cells, tail)?;
        let leaf = wiring::canonical(cx, term, &selected)?;
        if let Some(face) = cx.get::<DeviceFaces>(term)?.get(&leaf) {
            return Ok(Some(join(&render(cx, &chain[..depth]), face)));
        }
    }
    Ok(None)
}

/// Return the graph identity and the authored owner. Scope checks and saved
/// binding evidence still refer to the actual pin the author selected.
pub(super) fn domain_terminal(
    cx: &BuildCx<'_>,
    start: TermKey,
    pin: &str,
) -> Result<(String, String)> {
    with_pin_binding(cx, start, pin, |chain, owner, _, terminal, _, _| {
        let tail = escape(terminal);
        if let Some(lifted) = lift_device_chain(cx, chain, &tail)? {
            return Ok((lifted, owner.to_owned()));
        }
        Ok((join(owner, &tail), owner.to_owned()))
    })?
}

#[derive(Debug)]
struct UnboundPin(String);

impl std::fmt::Display for UnboundPin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&no_pin_binding_message(&self.0))
    }
}

impl std::error::Error for UnboundPin {}

fn with_pin_binding<T>(
    cx: &BuildCx<'_>,
    start: TermKey,
    pin: &str,
    read: impl FnOnce(&Chain, &str, &str, &str, usize, Option<i64>) -> T,
) -> Result<T> {
    let ids = cx.ids();
    let resolved = resolve_from(cx, start, pin)?.with_context(|| UnboundPin(pin.to_owned()))?;
    if resolved.tail.is_empty() {
        return Err(UnboundPin(pin.to_owned()).into());
    }
    let owner_term = term_of(ids, &resolved.chain);
    let bound = cx.get::<super::parts::Bound>(owner_term)?;
    let bound = super::parts::bound_of(&bound).with_context(|| UnboundPin(pin.to_owned()))?;
    let owner = &pin[..pin.len() - resolved.tail.len() - 1];
    // `escape(interface)` or `escape(interface)[index]`.
    let (base, index) = match resolved
        .tail
        .strip_suffix(']')
        .and_then(|t| t.rsplit_once('['))
    {
        Some((base, index)) => (
            base,
            Some(
                index
                    .parse::<i64>()
                    .ok()
                    .with_context(|| UnboundPin(pin.to_owned()))?,
            ),
        ),
        None => (resolved.tail.as_str(), None),
    };
    let module = &cx.design().modules[ids.name(owner_term)];
    let (interface, spec) = bound
        .specification
        .interfaces
        .iter()
        .find(|(name, _)| escape(name) == base)
        .with_context(|| UnboundPin(pin.to_owned()))?;
    let port = module
        .ports
        .get(interface)
        .with_context(|| UnboundPin(pin.to_owned()))?;
    let width = port.bits.len();
    let position = match index {
        Some(index) => {
            let ordinal = index
                .checked_sub(port.offset)
                .filter(|o| *o >= 0 && (*o as usize) < width)
                .with_context(|| UnboundPin(pin.to_owned()))? as usize;
            if port.upto == 0 {
                ordinal
            } else {
                width - 1 - ordinal
            }
        }
        None => {
            ensure!(
                width == 1,
                "unindexed vector requires explicit indexed pins"
            );
            0
        }
    };
    let pooled: String;
    let terminal = match &spec.binding {
        TerminalBinding::Fixed { terminals } => terminals
            .get(position)
            .with_context(|| UnboundPin(pin.to_owned()))?,
        // A pooled pin is the terminal chosen for this component term.
        TerminalBinding::Pool { .. } => {
            pooled = cx
                .pool_terminals(owner_term, &bound.specification)?
                .get(interface.as_str())
                .and_then(|terminals| terminals.get(position))
                .cloned()
                .with_context(|| UnboundPin(pin.to_owned()))?;
            &pooled
        }
        TerminalBinding::Template { .. } => {
            bail!("an unexpanded terminal template reached the engine")
        }
    };
    let expected = match index {
        Some(index) => format!("{owner}/{}[{index}]", escape(interface)),
        None => format!("{owner}/{}", escape(interface)),
    };
    ensure!(expected == pin, "{PIN_IDENTITY_MESSAGE}");
    Ok(read(
        &resolved.chain,
        owner,
        interface,
        terminal,
        position,
        index,
    ))
}

/// The order of the members of a domain: natural path order (`fabric_model::path_order`), the one
/// order every listing of the program has. Within a class it is row-major in the cell indices.
pub fn member_order(a: &str, b: &str) -> std::cmp::Ordering {
    fabric_model::path_order::compare_paths(a, b)
}

/// The order of the blocks of a declaration (an own terminal by its text, an included scope by its
/// relative path, its trailing `/` aside): the members of one included scope follow one another.
pub fn block_order(a: &str, b: &str) -> std::cmp::Ordering {
    member_order(a.trim_end_matches('/'), b.trim_end_matches('/')).then_with(|| a.cmp(b))
}

/// The terminals of absolute `pins`, as a list in member order, with `project`'s checks.
fn listed_members(cx: &BuildCx<'_>, pins: &[String], scope: Option<&str>) -> Result<Vec<String>> {
    let mut members = BTreeSet::new();
    for pin in pins {
        let (path, owner) = domain_terminal(cx, cx.ids().root(), pin)?;
        if let Some(scope) = scope {
            ensure!(
                owner == scope || owner.starts_with(&format!("{scope}/")),
                "{}",
                pin_outside_scope_message(pin, scope)
            );
        }
        ensure!(members.insert(path), "{DUPLICATE_TERMINAL_MESSAGE}");
    }
    let mut members: Vec<String> = members.into_iter().collect();
    members.sort_by(|a, b| member_order(a, b));
    Ok(members)
}

impl ClaimSet {
    /// The sorted member terminals of domain `index`.
    pub fn members(&self, index: usize) -> Result<Vec<String>> {
        self.domain_members(&self.domains[index])
    }

    pub(super) fn domain_members(&self, domain: &ComposedDomain) -> Result<Vec<String>> {
        match &domain.members {
            Members::Listed(list) => Ok(list.clone()),
            Members::Scoped {
                relative, prefix, ..
            } => Ok(relative.iter().map(|path| join(prefix, path)).collect()),
            Members::Composed { decl, prefix } => expand_decl(&self.decls, *decl, prefix),
        }
    }

    /// The number of members, without listing them.
    pub fn len(&self, index: usize) -> u128 {
        match &self.domains[index].members {
            Members::Listed(list) => list.len() as u128,
            Members::Scoped { relative, .. } => relative.len() as u128,
            Members::Composed { decl, .. } => self.decls[*decl].len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.domains.is_empty()
    }

    /// The map `required_reachability_domains`: what `expand` gives for the moved table.
    pub fn expand(&self) -> Result<BTreeMap<String, Vec<String>>> {
        let mut out = BTreeMap::new();
        for (index, domain) in self.domains.iter().enumerate() {
            out.insert(domain.key.clone(), self.members(index)?);
        }
        Ok(out)
    }

    /// The position of the terminal at `path` (absolute) in the sorted member list of domain
    /// `index`: a fold over the declarations, without listing. `None` when it is no member.
    ///
    /// The included scopes entirely before the path contribute their whole
    /// population. A scope that contains the path contributes its suffix rank.
    pub fn position(&self, index: usize, path: &str) -> Result<Option<u128>> {
        let rank = |members: &[String], path: &str| {
            members
                .binary_search_by(|member| member_order(member, path))
                .ok()
                .map(|position| position as u128)
        };
        match &self.domains[index].members {
            Members::Listed(list) => Ok(rank(list, path)),
            Members::Scoped {
                relative, prefix, ..
            } => Ok(relative_member_path(prefix, path).and_then(|path| rank(relative, path))),
            Members::Composed { decl, prefix } => {
                let Some(relative) = relative_member_path(prefix, path) else {
                    return Ok(None);
                };
                position_in(&self.decls, *decl, relative)
            }
        }
    }
}

impl ClaimSet {
    /// The member of domain `index` at `position` of its sorted member list: the inverse of
    /// [`Self::position`], a fold over the declarations without listing.
    pub fn member_at(&self, index: usize, position: u128) -> Result<String> {
        match &self.domains[index].members {
            Members::Listed(list) => Ok(listed_member_at(list, position)?.to_owned()),
            Members::Scoped {
                relative, prefix, ..
            } => Ok(join(prefix, listed_member_at(relative, position)?)),
            Members::Composed { decl, prefix } => {
                Ok(join(prefix, &rank::select(&self.decls, *decl, position)?))
            }
        }
    }
}

fn relative_member_path<'a>(prefix: &str, path: &'a str) -> Option<&'a str> {
    if prefix.is_empty() {
        Some(path)
    } else {
        path.strip_prefix(prefix)?.strip_prefix('/')
    }
}

fn listed_member_at(list: &[String], position: u128) -> Result<&str> {
    usize::try_from(position)
        .ok()
        .and_then(|p| list.get(p))
        .map(String::as_str)
        .ok_or_else(|| anyhow::anyhow!("position {position} is past the members"))
}

/// Expand each included declaration directly into the output. With disjoint prefixes
/// its entire member list is one contiguous block in natural path order. Shared
/// prefixes need a merge, so only that declaration's output is sorted again.
fn expand_decl(decls: &[Decl], decl: usize, prefix: &str) -> Result<Vec<String>> {
    type Block = (String, Option<usize>);
    let plans: Vec<_> = decls
        .iter()
        .map(|d| {
            let mut blocks: Vec<Block> = d
                .own
                .paths()
                .map(|path| (path, None))
                .chain(
                    d.includes
                        .iter()
                        .map(|(path, child)| (path.clone(), Some(*child))),
                )
                .collect();
            blocks.sort_by(|a, b| member_order(&a.0, &b.0));
            let overlapping = blocks.windows(2).any(|pair| {
                let (prefix, child) = &pair[0];
                let (next, _) = &pair[1];
                child.is_some()
                    && (prefix == next
                        || next
                            .strip_prefix(prefix.as_str())
                            .is_some_and(|suffix| suffix.starts_with('/')))
            });
            (blocks, overlapping)
        })
        .collect();

    fn append(
        plans: &[(Vec<Block>, bool)],
        index: usize,
        prefix: &mut String,
        output: &mut Vec<String>,
    ) {
        let start = output.len();
        let prefix_len = prefix.len();
        let (blocks, overlapping) = &plans[index];
        for (path, child) in blocks {
            if !prefix.is_empty() && !path.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(path);
            match child {
                Some(child) => append(plans, *child, prefix, output),
                None => output.push(prefix.clone()),
            }
            prefix.truncate(prefix_len);
        }
        if *overlapping {
            output[start..].sort_by(|a, b| member_order(&a[prefix_len..], &b[prefix_len..]));
        }
    }

    let mut output = Vec::with_capacity(usize::try_from(decls[decl].len)?);
    append(&plans, decl, &mut prefix.to_owned(), &mut output);
    ensure!(
        output.windows(2).all(|pair| pair[0] != pair[1]),
        "{DUPLICATE_TERMINAL_MESSAGE}"
    );
    Ok(output)
}

// ---------------------------------------------------------------------------------------------
// Classes of placements (RT-ARCH-1037)

/// What a class holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassBody {
    /// Terminals named in full (a domain of the root constraint set): one instance.
    Listed(Vec<String>),
    /// A declaration of [`DomainSet::decls`]: its members relative to the placement.
    Decl(usize),
}

/// The domains of one declaration at the placements of one [`RunContext`]: every instance has the
/// same members relative to its placement and the same bound. Nothing in a class depends on how
/// many placements it stands for.
#[derive(Debug, Clone)]
pub struct DomainClass {
    /// The kind of the group the flat `project` makes of its clauses.
    pub kind: ObjectKind,
    pub body: ClassBody,
    /// The chain of cell runs from the top to the declaring term (empty at the top).
    pub context: RunContext,
    /// The instances: the product of the run lengths.
    pub count: u128,
    /// The first placement in flat (depth first, cell) order, found by descending the runs.
    pub first: Chain,
    /// The key (`required_reachability_domains`) of the instance at `first`.
    pub first_key: String,
    /// The flat target of the group of the instance at `first` (the scope its words name).
    pub first_target: String,
    /// The cells after the placement that name the domain's own place: the cell scope of a
    /// cell-scope clause (or of a root clause on a cell), empty for a named domain. A domain's
    /// rank is the placement's cells then these, then its key.
    pub rank_tail: Chain,
    /// The bound of the class. The first `root_clauses` already have absolute
    /// targets. Any remaining clauses are relative to the declaring term.
    pub bound: HopBound,
    pub root_clauses: usize,
}

/// `Domains`' value: the declarations (named domains first, then the terminals of cell-scope
/// clauses of a block) and the classes of their placements, in depth-first order of their first
/// instance (by kind of group first, as the flat groups are).
#[derive(Debug, Clone, Default)]
pub struct DomainSet {
    pub classes: Vec<DomainClass>,
    pub decls: Vec<Decl>,
    /// How many of `decls` are named domains (the rest are cell-scope terminals).
    pub named: usize,
}

/// `Domains`: the classes of the reachability domains.
pub struct Domains;

static CLAIM_LISTINGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Count a production listing of the instances of classes that the representative proof
/// cannot cover with shared placements.
pub fn note_listing() {
    CLAIM_LISTINGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The process-wide count of production claim placement listings.
pub fn legacy_claims_built() -> usize {
    CLAIM_LISTINGS.load(std::sync::atomic::Ordering::Relaxed)
}

/// A hit of [`DomainSet::locate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub class: usize,
    /// The instance, its ordinal among the class's placements in flat order.
    pub instance: u128,
    /// The position of the terminal in the sorted members of that instance.
    pub position: u128,
}

fn render(cx: &BuildCx<'_>, chain: &[(TermKey, super::LocalCell)]) -> String {
    super::constraints::render_chain(cx.ids(), chain)
}

/// The order of domain instances: natural path order of the place, then the key.
pub fn rank_cmp(a: &(String, String), b: &(String, String)) -> std::cmp::Ordering {
    fabric_model::path_order::compare_paths(&a.0, &b.0).then_with(|| a.1.cmp(&b.1))
}

impl DomainClass {
    /// The flat target the class's instance at `placement` has: the scope of its group.
    pub(super) fn target_at(&self, set: &DomainSet, placement: &str) -> String {
        match &self.body {
            ClassBody::Listed(_) => self.first_target.clone(),
            ClassBody::Decl(d) => match &set.decls[*d].scope {
                Some(rel) => join(placement, rel),
                None => match &set.decls[*d].placement_prefix {
                    Some(prefix) => format!("{}:{}", join(placement, prefix), set.decls[*d].name),
                    None => format!("{placement}:{}", set.decls[*d].name),
                },
            },
        }
    }
}

impl DomainSet {
    /// The members of one instance of class `class`, without listing them.
    pub fn len(&self, class: usize) -> u128 {
        match &self.classes[class].body {
            ClassBody::Listed(list) => list.len() as u128,
            ClassBody::Decl(d) => self.decls[*d].len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    /// The key of the instance of `class` at `placement` (rendered).
    pub fn key_at(&self, class: usize, placement: &str) -> String {
        let c = &self.classes[class];
        let target = c.target_at(self, placement);
        match (&c.body, c.kind) {
            (ClassBody::Decl(d), _) if self.decls[*d].scope.is_none() => named_domain_key(&target),
            // The key of a domain of the root is that of its one instance.
            (ClassBody::Listed(_), _) => c.bound.scope.clone(),
            _ => target,
        }
    }

    /// The rank of an instance: the path of its place (the placement, then the cell scope of a
    /// cell-scope domain) in natural path order, then its key ([`rank_cmp`]). Both tracks order
    /// and name domains by it.
    pub fn instance_rank(
        &self,
        cx: &BuildCx<'_>,
        class: usize,
        instance: u128,
    ) -> (String, String) {
        let c = &self.classes[class];
        let mut chain = super::placement_runs::chain_at(&c.context, instance);
        chain.extend(c.rank_tail.iter().copied());
        (render(cx, &chain), self.instance_key(cx, class, instance))
    }

    /// The keys of every instance in rank order, listing them: the oracle's tool.
    pub fn unfold_order(&self, cx: &BuildCx<'_>) -> Vec<String> {
        let mut all: Vec<(String, String)> = Vec::new();
        for class in 0..self.classes.len() {
            for instance in 0..self.classes[class].count {
                all.push(self.instance_rank(cx, class, instance));
            }
        }
        all.sort_by(rank_cmp);
        all.into_iter().map(|(_, key)| key).collect()
    }

    /// The key of the instance of `class` at `ordinal` in flat order of its placements.
    pub fn instance_key(&self, cx: &BuildCx<'_>, class: usize, ordinal: u128) -> String {
        let chain = super::placement_runs::chain_at(&self.classes[class].context, ordinal);
        self.key_at(class, &render(cx, &chain))
    }

    /// First instances in the flat report's domain-key order. Keep a bounded
    /// prefix of each cell run before taking their product.
    pub(super) fn text_sample(&self, cx: &BuildCx<'_>, class: usize, limit: usize) -> Vec<u128> {
        use std::collections::BinaryHeap;

        let class = &self.classes[class];
        let ClassBody::Decl(decl) = class.body else {
            return vec![0];
        };
        let named = self.decls[decl].scope.is_none();
        let has_prefix = self.decls[decl].placement_prefix.is_some();
        let mut sample = vec![0u128];
        for (level, hop) in class.context.iter().enumerate() {
            let delimiter = if named && !has_prefix && level + 1 == class.context.len() {
                ':'
            } else {
                '/'
            };
            let mut first = BinaryHeap::new();
            for digit in 0..hop.run.len() {
                let mut name = cx
                    .ids()
                    .paths(hop.parent)
                    .render(super::LocalCell(hop.run.start + digit));
                name.push(delimiter);
                let key = if named { escape(&name) } else { name };
                first.push((key, digit));
                if first.len() > limit {
                    first.pop();
                }
            }
            let first = first.into_sorted_vec();
            let radix = u128::from(hop.run.len());
            sample = sample
                .into_iter()
                .flat_map(|prefix| {
                    first
                        .iter()
                        .map(move |(_, digit)| prefix * radix + u128::from(*digit))
                })
                .take(limit)
                .collect();
        }
        sample
    }

    /// The sorted member terminals of instance `instance` of `class` (one instance's members, never
    /// the class's: the size of one domain, not of its count).
    pub fn members(&self, cx: &BuildCx<'_>, class: usize, instance: u128) -> Result<Vec<String>> {
        match &self.classes[class].body {
            ClassBody::Listed(list) => Ok(list.clone()),
            ClassBody::Decl(d) => {
                let chain = super::placement_runs::chain_at(&self.classes[class].context, instance);
                let prefix = render(cx, &chain);
                expand_decl(&self.decls, *d, &prefix)
            }
        }
    }

    /// The member of instance `instance` of `class` at `position` of its sorted members.
    pub fn member_at(
        &self,
        cx: &BuildCx<'_>,
        class: usize,
        instance: u128,
        position: u128,
    ) -> Result<String> {
        match &self.classes[class].body {
            ClassBody::Listed(list) => Ok(listed_member_at(list, position)?.to_owned()),
            ClassBody::Decl(d) => {
                let chain = super::placement_runs::chain_at(&self.classes[class].context, instance);
                Ok(join(
                    &render(cx, &chain),
                    &rank::select(&self.decls, *d, position)?,
                ))
            }
        }
    }

    /// Resolve an exact key to its declaring class and placed instance.
    pub(super) fn instance_at_key(
        &self,
        cx: &BuildCx<'_>,
        key: &str,
    ) -> Result<Option<(usize, u128)>> {
        let decoded = decoded_domain_key(key);
        for (index, class) in self.classes.iter().enumerate() {
            let address = match &class.body {
                ClassBody::Listed(_) => (class.bound.scope == key).then_some(""),
                ClassBody::Decl(decl) => match &self.decls[*decl].scope {
                    Some(scope) => scoped_domain_placement(key, scope),
                    None => named_domain_placement(
                        decoded.as_deref(),
                        self.decls[*decl].placement_prefix.as_deref(),
                        &self.decls[*decl].name,
                    ),
                },
            };
            let Some(address) = address else { continue };
            let chain = if address.is_empty() {
                Vec::new()
            } else {
                let Some(resolved) = super::constraints::resolve(cx, address)? else {
                    continue;
                };
                if !resolved.tail.is_empty() {
                    continue;
                }
                resolved.chain
            };
            let Some(instance) = super::placement_runs::ordinal_of(&class.context, &chain) else {
                continue;
            };
            let placement = render(cx, &chain);
            if self.key_at(index, &placement) != key {
                continue;
            }
            return Ok(Some((index, instance)));
        }
        Ok(None)
    }

    /// The member at one report ordinal. Cell-scope declarations have
    /// only their own members and use the same natural rank as their list.
    pub(super) fn report_member_at(
        &self,
        cx: &BuildCx<'_>,
        class: usize,
        instance: u128,
        position: u128,
    ) -> Result<String> {
        let ClassBody::Decl(decl) = self.classes[class].body else {
            return self.member_at(cx, class, instance, position);
        };
        let declaration = &self.decls[decl];
        if declaration.scope.is_none() {
            return self.member_at(cx, class, instance, position);
        }
        ensure!(
            position < declaration.own.len() as u128,
            "position {position} is past the members"
        );
        let chain = super::placement_runs::chain_at(&self.classes[class].context, instance);
        Ok(join(
            &render(cx, &chain),
            &rank::select(&self.decls, decl, position)?,
        ))
    }

    /// Name the requested member of an exact placed domain.
    pub(super) fn member_at_key(
        &self,
        cx: &BuildCx<'_>,
        key: &str,
        position: u128,
    ) -> Result<Option<String>> {
        let Some((class, instance)) = self.instance_at_key(cx, key)? else {
            return Ok(None);
        };
        self.report_member_at(cx, class, instance, position)
            .map(Some)
    }

    /// Stream one placed declaration's terminals. The attachment sampler
    /// supplies its own pair-loss and label ordering.
    pub(super) fn member_paths_at(
        &self,
        cx: &BuildCx<'_>,
        class: usize,
        instance: u128,
    ) -> Box<dyn Iterator<Item = String> + Send + '_> {
        fn below(
            decls: &[Decl],
            index: usize,
            prefix: String,
        ) -> Box<dyn Iterator<Item = String> + Send + '_> {
            let decl = &decls[index];
            let own_prefix = prefix.clone();
            let own = decl.own.paths().map(move |path| join(&own_prefix, &path));
            let included = decl
                .includes
                .iter()
                .flat_map(move |(path, child)| below(decls, *child, join(&prefix, path)));
            Box::new(own.chain(included))
        }
        match &self.classes[class].body {
            ClassBody::Listed(paths) => Box::new(paths.iter().cloned()),
            ClassBody::Decl(decl) => {
                let chain = super::placement_runs::chain_at(&self.classes[class].context, instance);
                let prefix = render(cx, &chain);
                if self.decls[*decl].scope.is_some() {
                    Box::new(
                        self.decls[*decl]
                            .own
                            .ordered_paths()
                            .into_iter()
                            .map(move |path| join(&prefix, &path)),
                    )
                } else {
                    below(&self.decls, *decl, prefix)
                }
            }
        }
    }

    /// The report ordinal of an exact terminal within one placed class.
    pub(super) fn report_member_position(
        &self,
        cx: &BuildCx<'_>,
        class: usize,
        instance: u128,
        path: &str,
    ) -> Result<Option<u128>> {
        match &self.classes[class].body {
            ClassBody::Listed(paths) => Ok(paths
                .binary_search_by(|member| member_order(member, path))
                .ok()
                .map(|position| position as u128)),
            ClassBody::Decl(decl) => {
                let chain = super::placement_runs::chain_at(&self.classes[class].context, instance);
                let prefix = render(cx, &chain);
                let Some(relative) = relative_member_path(&prefix, path) else {
                    return Ok(None);
                };
                if self.decls[*decl].scope.is_some() {
                    let (position, present) = self.decls[*decl].own.rank_at(relative);
                    return Ok(present.then_some(position));
                }
                position_in(&self.decls, *decl, relative)
            }
        }
    }

    /// The domains that hold the terminal `path` (absolute): the class, the instance and the
    /// position of the terminal among its members, found by parsing the path against the runs of
    /// each class (cost: classes times depth), never by listing.
    pub fn locate(&self, cx: &BuildCx<'_>, path: &str) -> Result<Vec<Located>> {
        let resolved = super::constraints::resolve(cx, path)?;
        let chain: &[(TermKey, super::LocalCell)] = resolved.as_ref().map_or(&[], |r| &r.chain);
        let mut out = Vec::new();
        for (class, c) in self.classes.iter().enumerate() {
            match &c.body {
                ClassBody::Listed(list) => {
                    if let Ok(p) = list.binary_search_by(|m| member_order(m, path)) {
                        out.push(Located {
                            class,
                            instance: 0,
                            position: p as u128,
                        });
                    }
                }
                ClassBody::Decl(d) => {
                    let depth = c.context.len();
                    if chain.len() < depth {
                        continue;
                    }
                    let prefix = &chain[..depth];
                    let Some(instance) = super::placement_runs::ordinal_of(&c.context, prefix)
                    else {
                        continue;
                    };
                    let relative = if depth == 0 {
                        path
                    } else {
                        match path
                            .strip_prefix(render(cx, prefix).as_str())
                            .and_then(|r| r.strip_prefix('/'))
                        {
                            Some(r) => r,
                            None => continue,
                        }
                    };
                    if let Some(position) = position_in(&self.decls, *d, relative)? {
                        out.push(Located {
                            class,
                            instance,
                            position,
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    /// The map `required_reachability_domains`, listing every instance of every class: the oracle's
    /// tool on a minimal copy, never a full-size one.
    pub fn unfold(&self, cx: &BuildCx<'_>) -> Result<BTreeMap<String, Vec<String>>> {
        let claims = self.claims(cx)?;
        claims.expand()
    }

    fn claims(&self, cx: &BuildCx<'_>) -> Result<ClaimSet> {
        self.claims_taking(cx, &|class| self.classes[class].count)
    }

    pub(super) fn claim_at(
        &self,
        cx: &BuildCx<'_>,
        class: usize,
        instance: u128,
    ) -> (String, ComposedDomain, HopBound) {
        let context = &self.classes[class].context;
        self.claim_with_scoped_members(cx, class, context, instance, |decl| {
            Arc::from(self.decls[decl].own.ordered_paths())
        })
    }

    fn claim_with_scoped_members(
        &self,
        cx: &BuildCx<'_>,
        class: usize,
        context: &[Hop],
        instance: u128,
        scoped_members: impl FnOnce(usize) -> Arc<[String]>,
    ) -> (String, ComposedDomain, HopBound) {
        let c = &self.classes[class];
        let chain = super::placement_runs::chain_at(context, instance);
        let placement = render(cx, &chain);
        let target = c.target_at(self, &placement);
        let key = self.key_at(class, &placement);
        let members = match &c.body {
            ClassBody::Listed(list) => Members::Listed(list.clone()),
            ClassBody::Decl(d) if self.decls[*d].scope.is_some() => Members::Scoped {
                decl: *d,
                relative: scoped_members(*d),
                prefix: placement.clone(),
            },
            ClassBody::Decl(d) => Members::Composed {
                decl: *d,
                prefix: placement.clone(),
            },
        };
        let mut clauses: Vec<ConstraintObligation> = c.bound.clauses[..c.root_clauses].to_vec();
        for o in &c.bound.clauses[c.root_clauses..] {
            clauses.push(at_placement(o, &target, &placement));
        }
        // The independently placed obligations are ordered by property.
        clauses.sort_by_key(|clause| clause.property);
        (
            target,
            ComposedDomain {
                key: key.clone(),
                members,
            },
            HopBound {
                scope: key,
                max: c.bound.max,
                origins: c.bound.origins.clone(),
                clauses,
            },
        )
    }

    /// Earliest authored target among the placements proved by this verdict.
    /// The representative fixes the suffix below its closed island.
    pub(super) fn first_rejected_instance(
        &self,
        cx: &BuildCx<'_>,
        ctx: &BoundContext,
    ) -> Result<(ObjectKind, String, u128)> {
        use super::placement_runs::{chain_at, min_text_chain, ordinal_of};
        let class = &self.classes[ctx.class];
        let mut chain = chain_at(&ctx.runs, ctx.representative);
        // A routed group has already selected its first actual authored
        // member. Its physical envelope can contain another cohort's path.
        if ctx.root_group().is_none() && super::placement_runs::count(&ctx.runs) > ctx.stride {
            let mut depth = ctx.runs.len();
            let mut suffix = 1u128;
            while suffix < ctx.stride {
                depth = depth
                    .checked_sub(1)
                    .context("invalid domain representative stride")?;
                suffix *= u128::from(ctx.runs[depth].run.len());
            }
            ensure!(
                suffix == ctx.stride,
                "domain representative stride splits a placement run"
            );
            let next = match &class.body {
                ClassBody::Decl(decl) if depth == ctx.runs.len() => {
                    match (
                        self.decls[*decl].scope.as_deref(),
                        &self.decls[*decl].placement_prefix,
                    ) {
                        (None, None) => ':',
                        (None, Some(_)) => '/',
                        (Some(""), _) => '\0',
                        (Some(_), _) => '/',
                    }
                }
                _ => '/',
            };
            chain[..depth].copy_from_slice(&min_text_chain(cx, &ctx.runs[..depth], next));
        }
        let instance =
            ordinal_of(&class.context, &chain).context("invalid rejected domain placement")?;
        Ok((
            class.kind,
            class.target_at(self, &render(cx, &chain)),
            instance,
        ))
    }

    /// The per-claim view with `take(class)` instances of each class, the first ones in flat order:
    /// a class with fewer instances taken than it has is represented by them, and each stands for
    /// `count / taken` instances (RT-ARCH-1043: the caller proves the instances alike).
    pub fn claims_taking(
        &self,
        cx: &BuildCx<'_>,
        take: &dyn Fn(usize) -> u128,
    ) -> Result<ClaimSet> {
        self.claims_from_runs(
            cx,
            self.classes
                .iter()
                .enumerate()
                .map(|(class, c)| (class, c.context.as_slice(), c.count, take(class))),
        )
    }

    pub(super) fn claims_from_runs<'a>(
        &self,
        cx: &BuildCx<'_>,
        selected: impl Iterator<Item = (usize, &'a [Hop], u128, u128)>,
    ) -> Result<ClaimSet> {
        self.claims_from_representatives(
            cx,
            selected.map(|(class, context, count, take)| (class, context, count, take, 0)),
        )
    }

    pub(super) fn claims_from_representatives<'c>(
        &self,
        cx: &BuildCx<'_>,
        selected: impl IntoIterator<Item = (usize, &'c [Hop], u128, u128, u128)>,
    ) -> Result<ClaimSet> {
        let mut instances = Vec::new();
        let mut scoped_members = BTreeMap::new();
        for (class, context, count, take, start) in selected {
            let c = &self.classes[class];
            let taken = take.min(count).max(1);
            let weight = if taken == count { 1 } else { count / taken };
            let owner = match &c.body {
                ClassBody::Listed(_) => cx.ids().root(),
                ClassBody::Decl(decl) => self.decls[*decl].term,
            };
            let runs = Arc::from(context);
            let end = start
                .checked_add(taken)
                .context("domain witness range overflow")?;
            if start != 0 {
                ensure!(
                    end <= super::placement_runs::count(context),
                    "domain witness is outside its placement range"
                );
            }
            for instance in start..end {
                let (target, domain, bound) =
                    self.claim_with_scoped_members(cx, class, context, instance, |decl| {
                        Arc::clone(
                            scoped_members
                                .entry(decl)
                                .or_insert_with(|| Arc::from(self.decls[decl].own.ordered_paths())),
                        )
                    });
                instances.push((
                    c.kind,
                    target,
                    domain.key,
                    domain.members,
                    bound,
                    weight,
                    BoundContext {
                        class,
                        owner,
                        runs: Arc::clone(&runs),
                        representative: instance,
                        stride: taken,
                        shared_anchor: None,
                        closed_group: None,
                    },
                ));
            }
        }
        instances.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let bounds = instances.iter().map(|i| i.4.clone()).collect();
        let bound_weights = instances.iter().map(|i| i.5).collect();
        let bound_contexts = instances.iter().map(|i| i.6.clone()).collect();
        let mut domains: Vec<(ComposedDomain, u128)> = instances
            .into_iter()
            .map(|i| {
                (
                    ComposedDomain {
                        key: i.2,
                        members: i.3,
                    },
                    i.5,
                )
            })
            .collect();
        domains.sort_by(|a, b| a.0.key.cmp(&b.0.key));
        let domain_weights = domains.iter().map(|d| d.1).collect();
        let domains = domains.into_iter().map(|d| d.0).collect();
        Ok(ClaimSet {
            domains,
            bounds,
            decls: self.decls.clone(),
            domain_weights,
            bound_weights,
            bound_contexts,
        })
    }
}

/// A declaration reached from a class: the runs of cells from the class's declaring term down to
/// the declaration's term (one hop per level).
pub struct Reached {
    pub decl: usize,
    pub via: RunContext,
}

/// Boxes (products of runs, one hop per level) of one kind `K` merged where they are equal but at
/// one level, on which their runs are adjacent: a declaration that includes the same child at
/// `rows[0]` .. `rows[999]` of `halls[0]` .. `halls[9]` is one box, never 10,000.
pub fn merge_boxes<K: Ord + Clone, P: Ord + Copy>(
    mut items: Vec<(K, RunContext<P>)>,
) -> Vec<(K, RunContext<P>)> {
    let deepest = items.iter().map(|i| i.1.len()).max().unwrap_or(0);
    for _ in 0..2 {
        for level in (0..deepest).rev() {
            let key = |x: &(K, RunContext<P>)| {
                (
                    x.0.clone(),
                    x.1.iter().map(|h| h.parent).collect::<Vec<_>>(),
                    x.1.iter()
                        .enumerate()
                        .filter(|(at, _)| *at != level)
                        .map(|(_, h)| (h.run.start, h.run.end))
                        .collect::<Vec<_>>(),
                    x.1.get(level).map(|h| h.run.start),
                )
            };
            items.sort_by_key(|x| key(x));
            let mut out: Vec<(K, RunContext<P>)> = Vec::with_capacity(items.len());
            for item in items {
                if let Some(last) = out.last_mut() {
                    let same = last.0 == item.0
                        && last.1.len() == item.1.len()
                        && level < item.1.len()
                        && last.1.iter().zip(&item.1).enumerate().all(|(at, (a, b))| {
                            a.parent == b.parent && (at == level || a.run == b.run)
                        })
                        && last.1[level].run.end == item.1[level].run.start;
                    if same {
                        last.1[level].run.end = item.1[level].run.end;
                        continue;
                    }
                }
                out.push(item);
            }
            items = out;
        }
    }
    items
}

/// The declarations a class holds terminals of: its own and, by include, every one below it, as
/// boxes of cells: a declaration included at consecutive cells of any levels is reached once with
/// a run, never once per cell.
pub fn reached(set: &DomainSet, class: usize) -> Vec<Reached> {
    let ClassBody::Decl(root) = set.classes[class].body else {
        return Vec::new();
    };
    reached_declaration(&set.decls, root)
}

fn reached_declaration(decls: &[Decl], root: usize) -> Vec<Reached> {
    let mut out = Vec::new();
    let mut todo: Vec<(usize, RunContext)> = vec![(root, Vec::new())];
    while let Some((decl, via)) = todo.pop() {
        let d = &decls[decl];
        let items: Vec<(usize, RunContext)> = (0..d.includes.len())
            .filter(|at| !d.chains[*at].is_empty())
            .map(|at| {
                (
                    d.includes[at].1,
                    d.chains[at]
                        .iter()
                        .map(|(t, c)| super::placement_runs::hop_of(*t, *c))
                        .collect(),
                )
            })
            .collect();
        for (child, hops) in merge_boxes(items) {
            let mut below = via.clone();
            below.extend(hops);
            todo.push((child, below));
        }
        out.push(Reached { decl, via });
    }
    out
}

/// A box of member terminals of one class, relative to the term that declares it (the top for a
/// domain of the root set): one run of cells per level below that term, and the text of the
/// terminal after the last cell. The members are the product of the runs. One entry per box,
/// never per instance and never per member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRun<P = TermKey> {
    pub class: usize,
    /// The declaring term (the top for a domain of the root set).
    pub term: TermKey,
    /// One hop per level below `term`: the parent term and the run of its cells.
    pub levels: RunContext<P>,
    /// The terminal text after the last cell.
    pub tail: String,
}

impl DomainSet {
    /// The physical member boxes in child-type cell ordinals.
    pub(crate) fn typed_member_runs(
        &self,
        cx: &BuildCx<'_>,
        class: usize,
        axes: &mut MemberAxes,
    ) -> Result<Vec<MemberRun<MemberAxis>>> {
        let mut entries = Vec::new();
        let term = match &self.classes[class].body {
            ClassBody::Listed(list) => {
                let term = cx.ids().root();
                for path in list {
                    let (chain, tail) = cells_and_tail(cx, term, path)?;
                    let levels = chain
                        .into_iter()
                        .map(|(term, cell)| axes.point(cx, term, cell))
                        .collect();
                    entries.push((tail, levels));
                }
                term
            }
            ClassBody::Decl(decl) => {
                for r in reached(self, class) {
                    let d = &self.decls[r.decl];
                    d.own.share_axes(axes);
                    let via = axes.placement(cx, &r.via, d.term)?;
                    for (tail, below) in d.own.boxes() {
                        let mut levels = via.clone();
                        levels.extend_from_slice(below);
                        entries.push((tail.clone(), levels));
                    }
                }
                self.decls[*decl].term
            }
        };
        Ok(merge_boxes(entries)
            .into_iter()
            .map(|(tail, levels)| MemberRun {
                class,
                term,
                tail,
                levels,
            })
            .collect())
    }
}

impl DomainSet {
    /// The member terminals of `class` as boxes of cells (a run at each level).
    pub fn member_runs(&self, cx: &BuildCx<'_>, class: usize) -> Result<Vec<MemberRun>> {
        let c = &self.classes[class];
        let mut entries: Vec<(String, RunContext)> = Vec::new();
        let term = match &c.body {
            ClassBody::Listed(list) => {
                for path in list {
                    let (chain, tail) = cells_and_tail(cx, cx.ids().root(), path)?;
                    entries.push((
                        tail,
                        chain
                            .iter()
                            .map(|(t, c)| super::placement_runs::hop_of(*t, *c))
                            .collect(),
                    ));
                }
                cx.ids().root()
            }
            ClassBody::Decl(decl) => {
                for r in reached(self, class) {
                    let d = &self.decls[r.decl];
                    for (tail, below) in d.own.boxes() {
                        for raw in d.own.raw_boxes(below) {
                            let mut hops = r.via.clone();
                            hops.extend(raw);
                            entries.push((tail.clone(), hops));
                        }
                    }
                }
                self.decls[*decl].term
            }
        };
        Ok(merge_boxes(entries)
            .into_iter()
            .map(|(tail, levels)| MemberRun {
                class,
                term,
                levels,
                tail,
            })
            .collect())
    }
}

/// One row of the stored domain table (`tg_domain`): a box of member terminals of class `domain`,
/// relative to the declaring `term`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainTableRow {
    pub term: TermKey,
    /// The class index: the position of the class in the build's [`DomainSet`].
    pub domain: usize,
    /// One hop per level below `term`.
    pub levels: RunContext,
    pub tail: String,
}

/// The domain table from the stored rows alone (no build): the runs of member terminals of every
/// class, with the class indices the build's [`DomainSet`] gives (natural path order of the
/// first instance of each class). Never per instance and never per member of a run.
/// (rank, declaring term, member boxes by terminal, instances) of every class, in class order.
type ClassRows = (
    (String, String),
    TermKey,
    Vec<(String, RunContext)>,
    u128,
    RunContext,
    KeyForm,
);

/// How the key of an instance of a stored class is spelled from its placement.
#[derive(Debug, Clone, PartialEq, Eq)]
enum KeyForm {
    /// A domain of the root set: the key is fixed.
    Fixed(String),
    /// A named domain: `domain:` and the escaped `placement(/prefix):name`.
    Named {
        prefix: Option<String>,
        name: String,
    },
    /// The terminals of a cell scope: the placement joined with the target.
    Scope(String),
}

fn decoded_domain_key(key: &str) -> Option<String> {
    key.strip_prefix("domain:")
        .and_then(|key| fabric_verilog::identity::unescape(key).ok())
}

fn named_domain_placement<'a>(
    decoded: Option<&'a str>,
    prefix: Option<&str>,
    name: &str,
) -> Option<&'a str> {
    let full = decoded?.strip_suffix(name)?.strip_suffix(':')?;
    match prefix {
        None | Some("") => Some(full),
        Some(p) if full == p => Some(""),
        Some(p) => full.strip_suffix(p)?.strip_suffix('/'),
    }
}

fn scoped_domain_placement<'a>(key: &'a str, scope: &str) -> Option<&'a str> {
    if scope == key {
        Some("")
    } else if scope.is_empty() {
        Some(key)
    } else {
        key.strip_suffix(scope)?.strip_suffix('/')
    }
}

impl KeyForm {
    fn key(&self, placement: &str) -> String {
        match self {
            KeyForm::Fixed(key) => key.clone(),
            KeyForm::Named { prefix, name } => {
                let target_place = match prefix.as_deref() {
                    Some(p) => join(placement, p),
                    None => placement.to_owned(),
                };
                named_domain_key(&format!("{target_place}:{name}"))
            }
            KeyForm::Scope(target) => join(placement, target),
        }
    }

    fn row_key(&self) -> String {
        match self {
            KeyForm::Fixed(key) => listed_key(key),
            KeyForm::Named {
                prefix: Some(p),
                name,
            } => format!("{p}:{name}"),
            KeyForm::Named { prefix: None, name } => name.clone(),
            KeyForm::Scope(target) => scope_key(target),
        }
    }

    fn placement_of_key<'a>(&self, key: &'a str, decoded: Option<&'a str>) -> Option<&'a str> {
        match self {
            KeyForm::Fixed(fixed) if fixed == key => Some(""),
            KeyForm::Fixed(_) => None,
            KeyForm::Named { prefix, name } => {
                named_domain_placement(decoded, prefix.as_deref(), name)
            }
            KeyForm::Scope(target) => scoped_domain_placement(key, target),
        }
    }
}

fn domain_classes(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
) -> Result<Vec<ClassRows>> {
    use fabric_model::normalized::Table;
    use std::cell::RefCell;
    let indexes: RefCell<HashMap<TermKey, std::sync::Arc<HashMap<String, super::LocalCell>>>> =
        Default::default();
    let resolve_at = |start: TermKey, path: &str| -> Result<Option<super::constraints::Resolved>> {
        resolve_through(structure, start, path, &mut |at| {
            let mut cache = indexes.borrow_mut();
            Ok(std::sync::Arc::clone(cache.entry(at).or_insert_with(
                || std::sync::Arc::new(cell_index(structure, at)),
            )))
        })
    };
    let cells_at = |start: TermKey, path: &str| -> Result<(Chain, String)> {
        Ok(match resolve_at(start, path)? {
            Some(r) => (r.chain, r.tail),
            None => (Vec::new(), path.to_owned()),
        })
    };
    let mut by_term: HashMap<(u32, &str), &serde_json::Value> = HashMap::new();
    for (row, value) in model
        .rows
        .iter()
        .filter(|(row, _)| row.table == Table::DomainDecls)
    {
        if !row.key.starts_with("listed:") && value["scope"].is_null() {
            by_term.insert((row.term.0, row.key.as_str()), value);
        }
    }
    fn collect(
        by_term: &HashMap<(u32, &str), &serde_json::Value>,
        cells_at: &dyn Fn(TermKey, &str) -> Result<(Chain, String)>,
        resolve_at: &dyn Fn(TermKey, &str) -> Result<Option<super::constraints::Resolved>>,
        structure: &dyn Structure,
        term: TermKey,
        name: &str,
        depth: usize,
        via: &RunContext,
        out: &mut Vec<(String, RunContext)>,
    ) -> Result<()> {
        ensure!(depth <= 256, "network domain inclusion is too deep");
        let value = by_term
            .get(&(term.0, name))
            .with_context(|| format!("term {} has no declaration {name}", term.0))?;
        let hops = |chain: &Chain| -> RunContext {
            chain
                .iter()
                .map(|(t, c)| super::placement_runs::hop_of(*t, *c))
                .collect()
        };
        for own in strings(&value["own"]).context("own terminals")? {
            let (below, tail) = cells_at(term, &own)?;
            let mut levels = via.clone();
            levels.extend(hops(&below));
            out.push((tail, levels));
        }
        // The includes alike but at adjacent cells are one box.
        let mut children: Vec<((u32, String), RunContext)> = Vec::new();
        for include in value["includes"].as_array().context("includes")? {
            let relative = include[0].as_str().context("an include has no scope")?;
            let child_name = include[1].as_str().context("an include has no name")?;
            let resolved = resolve_at(term, relative)?
                .filter(|r| r.tail.is_empty() && !r.chain.is_empty())
                .with_context(|| format!("included scope {relative} is not a cell below it"))?;
            let child = term_in(structure, &resolved.chain);
            children.push(((child.0, child_name.to_owned()), hops(&resolved.chain)));
        }
        for ((child, child_name), below_hops) in merge_boxes(children) {
            let mut below = via.clone();
            below.extend(below_hops);
            collect(
                by_term,
                cells_at,
                resolve_at,
                structure,
                TermKey(child),
                &child_name,
                depth + 1,
                &below,
                out,
            )?;
        }
        Ok(())
    }
    // (rank, term, entries) of every class.
    let mut classes: Vec<ClassRows> = Vec::new();
    for (row, value) in model
        .rows
        .iter()
        .filter(|(row, _)| row.table == Table::DomainDecls)
    {
        if row.key.starts_with("listed:") {
            let key = value["key"].as_str().context("a listed row has no key")?;
            let mut entries = Vec::new();
            for member in strings(&value["members"])? {
                let (chain, tail) = cells_at(structure.root(), &member)?;
                entries.push((
                    tail,
                    chain
                        .iter()
                        .map(|(t, c)| super::placement_runs::hop_of(*t, *c))
                        .collect(),
                ));
            }
            let place = if key.starts_with("domain:") {
                String::new()
            } else {
                render_chain_in(structure, &cells_at(structure.root(), key)?.0)
            };
            classes.push((
                (place, key.to_owned()),
                structure.root(),
                entries,
                1,
                Vec::new(),
                KeyForm::Fixed(key.to_owned()),
            ));
            continue;
        }
        let name = row.key.as_str();
        let decl_name = value
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(name);
        let scope = value["scope"].as_str();
        let placement_prefix = value
            .get("placement_prefix")
            .and_then(serde_json::Value::as_str);
        let mut entries = Vec::new();
        match scope {
            Some(_) => {
                for own in strings(&value["own"])? {
                    let (chain, tail) = cells_at(row.term, &own)?;
                    entries.push((
                        tail,
                        chain
                            .iter()
                            .map(|(t, c)| super::placement_runs::hop_of(*t, *c))
                            .collect(),
                    ));
                }
            }
            None => collect(
                &by_term,
                &cells_at,
                &resolve_at,
                structure,
                row.term,
                name,
                0,
                &Vec::new(),
                &mut entries,
            )?,
        }
        let tail_chain = match (scope, placement_prefix) {
            (Some(target), _) => cells_at(row.term, target)?.0,
            (None, Some(prefix)) => cells_at(row.term, prefix)?.0,
            (None, None) => Vec::new(),
        };
        for claim in value["claims"].as_array().context("claims")? {
            let context = context_of_json(claim)?;
            let instances = context.iter().try_fold(1u128, |instances, hop| {
                let cells = structure.cell_count(hop.parent);
                ensure!(
                    hop.run.start <= hop.run.end
                        && (hop.run.start as usize) < cells
                        && (hop.run.end as usize) <= cells,
                    "domain claim has an invalid cell run"
                );
                instances
                    .checked_mul(u128::from(hop.run.len()))
                    .context("domain claim population overflow")
            })?;
            let mut first = super::placement_runs::natural_first_chain(structure, &context);
            let placement = render_chain_in(structure, &first);
            first.extend(tail_chain.iter().copied());
            let place = render_chain_in(structure, &first);
            let key = match scope {
                Some(target) => join(&placement, target),
                None => named_domain_key(&format!(
                    "{}:{decl_name}",
                    match placement_prefix {
                        Some(p) => join(&placement, p),
                        None => placement.clone(),
                    }
                )),
            };
            classes.push((
                (place, key),
                row.term,
                entries.clone(),
                instances,
                context,
                match scope {
                    Some(target) => KeyForm::Scope(target.to_owned()),
                    None => KeyForm::Named {
                        prefix: placement_prefix.map(str::to_owned),
                        name: decl_name.to_owned(),
                    },
                },
            ));
        }
    }
    classes.sort_by(|a, b| rank_cmp(&a.0, &b.0));
    Ok(classes)
}

/// The domain table from the stored rows alone (no build): the boxes of member terminals of every
/// class, with the class indices the build's [`DomainSet`] gives. Never per instance or member.
pub fn domain_table(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
) -> Result<Vec<DomainTableRow>> {
    domain_table_with_key(model, structure, |_, _| ())
}

/// The graph's member boxes also select one physical pin number. Adjacent
/// parts can give the same terminal spelling different pin indices.
pub(crate) fn domain_pin_table(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
) -> Result<Vec<DomainTableRow>> {
    domain_table_with_key(model, structure, |term, levels| {
        levels.last().map_or(term, |hop| {
            structure.child(hop.parent, super::LocalCell(hop.run.start))
        })
    })
}

/// The roles of one authored domain from its exact placed terminal boxes.
#[derive(Debug, Default)]
pub struct StoredDomainMemberFacts {
    pub kinds: BTreeSet<fabric_model::domain_words::MemberKind>,
    /// Number of compute NICs in each placed instance of this declaration.
    pub nics: u128,
    /// The first placed instance's sole NIC when this domain has one NIC.
    pub lone_nic: Option<String>,
}

pub(crate) fn relative_domain_box_member(
    structure: &dyn Structure,
    row: &DomainTableRow,
) -> String {
    let chain = super::placement_runs::chain_at(&row.levels, 0);
    join(&render_chain_in(structure, &chain), &row.tail)
}

pub fn stored_domain_member_kinds(
    stored: &crate::model_store::StoredModel,
) -> Result<BTreeMap<usize, Option<BTreeSet<fabric_model::domain_words::MemberKind>>>> {
    Ok(classify_stored_domain_members(stored, false, |_, _| {})?
        .into_iter()
        .map(|(i, facts)| (i, facts.map(|facts| facts.kinds)))
        .collect())
}

/// Classify each authored domain from the bound device ports and terminal modes of its member
/// boxes. An unresolved binding or terminal leaves the corresponding class unclassified.
pub fn stored_domain_member_facts(
    stored: &crate::model_store::StoredModel,
) -> Result<BTreeMap<usize, Option<StoredDomainMemberFacts>>> {
    classify_stored_domain_members(stored, true, |_, _| {})
}

fn classify_stored_domain_members(
    stored: &crate::model_store::StoredModel,
    count_nics: bool,
    mut non_nic: impl FnMut(&DomainTableRow, bool),
) -> Result<BTreeMap<usize, Option<StoredDomainMemberFacts>>> {
    use super::flat_order::{device_info_of, Seq};
    use fabric_model::domain_words::MemberKind;

    let model = &stored.model;
    let bindings = &stored.bindings;
    let mut bound_types = BTreeMap::new();
    let mut facts = BTreeMap::new();
    for row in domain_pin_table(model, model)? {
        let slot = facts
            .entry(row.domain)
            .or_insert_with(|| Some(StoredDomainMemberFacts::default()));
        let Some(known) = slot else { continue };
        let term = row.levels.last().map_or(row.term, |hop| {
            model.child(hop.parent, super::LocalCell(hop.run.start))
        });
        let term = model.terms[&term].variant_of.unwrap_or(term);
        let Some(binding) = bindings.terms.get(&term) else {
            *slot = None;
            continue;
        };
        let (bound, device) = match bound_types.entry(binding) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let bound = crate::verilog_persistence::bound_from_tables(
                    &bindings.specifications,
                    &bindings.bindings,
                    binding,
                )?;
                let device = device_info_of(&bound)?;
                entry.insert((bound, device))
            }
        };
        if device.as_ref().is_some_and(|device| {
            device.seq == Seq::Compute
                && device
                    .slots
                    .get(&row.tail)
                    .is_some_and(|slot| *slot < device.ports)
        }) {
            known.kinds.insert(MemberKind::Nic);
            if count_nics {
                let count = super::placement_runs::count(&row.levels);
                if known.nics == 0 && count == 1 {
                    known.lone_nic = Some(relative_domain_box_member(model, &row));
                } else {
                    known.lone_nic = None;
                }
                known.nics += count;
            }
        } else if let Some(terminal) = bound
            .specification
            .terminals
            .iter()
            .find(|terminal| terminal_id_matches(&terminal.id, &row.tail))
        {
            for mode in &terminal.modes {
                let mode = bound
                    .modes
                    .get(mode)
                    .context("terminal has an unknown mode")?;
                let protocol = serde_json::to_value(mode.protocol)?;
                let protocol = protocol.as_str().context("terminal protocol has no name")?;
                known
                    .kinds
                    .insert(MemberKind::Protocol(protocol.to_owned()));
            }
            non_nic(&row, !terminal.modes.is_empty());
        } else {
            *slot = None;
        }
    }
    if facts
        .values()
        .flatten()
        .any(|facts| facts.lone_nic.is_some())
    {
        let classes = domain_classes(model, model)?;
        for (&index, facts) in &mut facts {
            let Some(path) = facts.as_mut().and_then(|facts| facts.lone_nic.as_mut()) else {
                continue;
            };
            let context = &classes[index].4;
            let chain = super::placement_runs::chain_at(context, 0);
            *path = join(&render_chain_in(model, &chain), path);
        }
    }
    Ok(facts)
}

fn domain_table_with_key<K: Ord + Clone>(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
    key: impl Fn(TermKey, &[Hop]) -> K,
) -> Result<Vec<DomainTableRow>> {
    let mut out = Vec::new();
    for (domain, (_, term, entries, _, _, _)) in
        domain_classes(model, structure)?.into_iter().enumerate()
    {
        let typed = entries
            .into_iter()
            .map(|(tail, levels)| ((tail, key(term, &levels)), levels));
        for ((tail, _), levels) in merge_boxes(typed.collect()) {
            out.push(DomainTableRow {
                term,
                domain,
                levels,
                tail,
            });
        }
    }
    Ok(out)
}

/// The member paths of a box relative to the declaring term, rendered through `structure`
/// (every member: the oracle's tool, never a full-size one).
pub fn box_members(structure: &dyn Structure, levels: &[Hop], tail: &str) -> Vec<String> {
    chains_in(levels)
        .iter()
        .map(|chain| {
            let cells = render_chain_in(structure, chain);
            if tail.is_empty() {
                cells
            } else {
                join(&cells, tail)
            }
        })
        .collect()
}

/// Every placement of a box, in flat order: a product of its runs.
fn chains_in(context: &[Hop]) -> Vec<Chain> {
    let mut out: Vec<Chain> = vec![Vec::new()];
    for hop in context {
        let mut next = Vec::with_capacity(out.len() * hop.run.len() as usize);
        for chain in &out {
            for cell in hop.run.start..hop.run.end {
                let mut c = chain.clone();
                c.push((hop.parent, super::LocalCell(cell)));
                next.push(c);
            }
        }
        out = next;
    }
    out
}

/// What the stored domain rows count, by arithmetic over the boxes: the number of domains (every
/// instance of every class) and the number of member terminals (the product of the runs of each
/// box, times the instances of its class). Nothing is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DomainTotals {
    pub domains: u128,
    pub members: u128,
}

/// [`DomainTotals`] of the stored model.
pub fn domain_totals(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
) -> Result<DomainTotals> {
    let mut totals = DomainTotals {
        domains: 0,
        members: 0,
    };
    for (_, _, entries, count, _, _) in domain_classes(model, structure)? {
        totals.domains += count;
        let per_instance: u128 = merge_boxes(entries)
            .iter()
            .map(|(_, levels)| super::placement_runs::count(levels))
            .sum();
        totals.members += count * per_instance;
    }
    Ok(totals)
}

/// One domain class of a stored model, for a reader that names and pages domains: its first
/// instance's key, the instances it stands for and the members of one instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainSummary {
    /// The class index (the build's [`DomainSet`] class).
    pub class: usize,
    /// The key (`required_reachability_domains`) of the class's first instance in natural order.
    pub first_key: String,
    /// The declaring term (the top for a domain of the root set).
    pub term: TermKey,
    /// The instances: one domain each.
    pub count: u128,
    /// The members of one instance.
    pub members: u128,
}

/// Hold the historical graph's explicit domain partition to the normalized declarations.
/// Walk each member box by ordinal so an archive never needs an expanded source domain table.
#[cfg(feature = "graph-lowering")]
pub fn check_companion_domains<'graph>(
    model: &fabric_model::normalized::Model,
    graph: &'graph fabric_graph::FabricGraph,
) -> Result<Option<fabric_graph::ReachabilityScopeView<'graph>>> {
    use super::placement_runs::{chain_at, count};

    let classes = domain_classes(model, model)?;
    if classes.is_empty() {
        return Ok(None);
    }
    let mut comparison = fabric_graph::DomainMembershipComparison::new(graph)?;
    for (_, _, entries, instances, context, _) in classes {
        let boxes = merge_boxes(entries);
        for instance in 0..instances {
            let owner = render_chain_in(model, &chain_at(&context, instance));
            let paths = boxes.iter().flat_map(|(tail, levels)| {
                let owner = &owner;
                (0..count(levels)).map(move |ordinal| {
                    let relative = render_chain_in(model, &chain_at(levels, ordinal));
                    join(owner, &join(&relative, tail))
                })
            });
            ensure!(comparison.match_domain(paths), "lowering: persisted GraphIR domain membership differs from explicit source contract");
        }
    }
    ensure!(
        comparison.complete(),
        "lowering: persisted GraphIR domain membership differs from explicit source contract"
    );
    Ok(Some(graph.reachability_scope()?))
}

/// The classes of a stored model, from its rows alone (no build).
pub fn domain_summaries(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
) -> Result<Vec<DomainSummary>> {
    Ok(domain_classes(model, structure)?
        .into_iter()
        .enumerate()
        .map(
            |(class, ((_, key), term, entries, count, _, _))| DomainSummary {
                class,
                first_key: key,
                term,
                count,
                members: merge_boxes(entries)
                    .iter()
                    .map(|(_, levels)| super::placement_runs::count(levels))
                    .sum(),
            },
        )
        .collect())
}

/// Group disjoint claim classes that cover every placement of one named declaration's owner.
/// The IDs retain the ordering used by the graph's domain rows. Physical closure is a separate
/// proof over those rows and their effective wiring variants.
pub fn closed_named_domain_cohorts(
    model: &fabric_model::normalized::Model,
) -> Result<Option<Vec<(TermKey, Vec<u32>, u128)>>> {
    use fabric_model::normalized::{RowKey, Table};
    use std::collections::btree_map::Entry;

    #[derive(Default)]
    struct Cohort {
        members: Vec<(String, RunContext)>,
        classes: Vec<u32>,
        claims: Vec<RunContext>,
        copies: u128,
    }

    // Each effective variant must retain the declaration inherited from its base. An explicit
    // declaration or override that changes it cannot take part in this proof.
    if model
        .context_overrides
        .iter()
        .any(|row| row.table == Table::DomainDecls)
        || model
            .placement_overrides
            .iter()
            .any(|row| row.table == Table::DomainDecls)
    {
        return Ok(None);
    }
    for (key, value) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::DomainDecls)
    {
        if let Some(base) = model.terms.get(&key.term).and_then(|term| term.variant_of) {
            let base_key = RowKey {
                term: base,
                ..key.clone()
            };
            if model.rows.get(&base_key) != Some(value) {
                return Ok(None);
            }
        }
    }

    let mut cohorts: BTreeMap<(TermKey, String), Cohort> = BTreeMap::new();
    for (id, (_, owner, entries, count, claim, form)) in
        domain_classes(model, model)?.into_iter().enumerate()
    {
        if count == 0 {
            continue;
        }
        let KeyForm::Named { prefix: None, name } = form else {
            return Ok(None);
        };
        if model
            .terms
            .get(&owner)
            .is_none_or(|term| term.variant_of.is_some())
            || !claim_reaches_named_owner(model, owner, &claim)
        {
            return Ok(None);
        }
        let mut members = merge_boxes(entries);
        members.sort_unstable();
        let cohort = match cohorts.entry((owner, name)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Cohort {
                members: members.clone(),
                ..Default::default()
            }),
        };
        if cohort.members != members
            || cohort
                .claims
                .iter()
                .any(|previous| super::placement_runs::intersect(previous, &claim).is_some())
        {
            return Ok(None);
        }
        cohort.classes.push(u32::try_from(id)?);
        cohort.claims.push(claim);
        cohort.copies = cohort
            .copies
            .checked_add(count)
            .context("domain claim population overflow")?;
    }

    let mut effective_counts: HashMap<TermKey, u128> = HashMap::new();
    for (&key, term) in &model.terms {
        let count = effective_counts
            .entry(term.variant_of.unwrap_or(key))
            .or_default();
        *count = count
            .checked_add(model.variant_count(key))
            .context("domain owner population overflow")?;
    }
    let mut result = Vec::with_capacity(cohorts.len());
    for ((owner, _), cohort) in cohorts {
        if effective_counts.get(&owner) != Some(&cohort.copies) {
            return Ok(None);
        }
        result.push((owner, cohort.classes, cohort.copies));
    }
    result.sort_unstable_by_key(|(_, classes, _)| classes[0]);
    Ok(Some(result))
}

fn claim_reaches_named_owner(
    model: &fabric_model::normalized::Model,
    owner: TermKey,
    claim: &[Hop],
) -> bool {
    // A box must describe paths from the root to this owner. Matching the owner population alone
    // could accept a run that included another child term with the same number of placements.
    if claim.first().map_or(owner, |hop| hop.parent) != model.root {
        return false;
    }
    claim.iter().enumerate().all(|(at, hop)| {
        let child = claim.get(at + 1).map_or(owner, |next| next.parent);
        model
            .cells_of(hop.parent)
            .get(hop.run.start as usize..hop.run.end as usize)
            .is_some_and(|cells| !cells.is_empty() && cells.iter().all(|cell| cell.child == child))
    })
}

/// A sealed catalog of domain classes in target identity order. Each dimension
/// indexes only a declaring term's local cell run.
pub struct DomainListing {
    classes: Vec<ListedDomainClass>,
    order: DomainListingOrder,
}

/// The identity and member count of one listed domain, with its resume position.
pub struct DomainListingEntry {
    pub position: (usize, u128),
    pub reference: DomainReference,
    pub members: u128,
}

struct ListedDomainClass {
    count: u128,
    members: u128,
    context: RunContext,
    form: KeyForm,
    order: Vec<Option<Vec<super::LocalCell>>>,
}

impl ListedDomainClass {
    fn reference(
        &self,
        model: &fabric_model::normalized::Model,
        instance: u128,
    ) -> DomainReference {
        let placement = render_chain_in(
            model,
            &super::placement_runs::chain_at(&self.context, instance),
        );
        DomainReference {
            name: self.form.key(&placement),
            address: placement,
            row_key: self.form.row_key(),
        }
    }

    fn ordered_instance(&self, rank: u128) -> u128 {
        source_order::ordered_occurrence(&self.context, &self.order, rank)
    }

    fn count_before(
        &self,
        model: &fabric_model::normalized::Model,
        key: &str,
        order: DomainListingOrder,
        include_equal: bool,
    ) -> u128 {
        let (mut lo, mut hi) = (0, self.count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let item = self.reference(model, self.ordered_instance(mid));
            let comparison = order.compare(&item.name, key);
            if comparison.is_lt() || (include_equal && comparison.is_eq()) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

impl DomainListing {
    pub fn from_model(model: &fabric_model::normalized::Model) -> Result<Self> {
        Self::ordered(model, DomainListingOrder::Identity)
    }

    /// Flat GraphIR domain reports sort their keys by UTF-8 bytes.
    pub fn for_report(model: &fabric_model::normalized::Model) -> Result<Self> {
        Self::ordered(model, DomainListingOrder::GraphReport)
    }

    fn ordered(
        model: &fabric_model::normalized::Model,
        key_order: DomainListingOrder,
    ) -> Result<Self> {
        let classes = domain_classes(model, model)?
            .into_iter()
            .map(|(_, _, entries, count, context, form)| {
                // The sibling cell paths in a normalized term are prefix-free.
                // Changing any later slot therefore cannot change the comparison
                // between two choices for this slot. Sort representative full
                // keys, including the escaped name for a named classification.
                let order = source_order::order_axes(&context, |chain| {
                    let name = form.key(&render_chain_in(model, chain));
                    DomainListingKey(name, key_order)
                });
                let members = merge_boxes(entries)
                    .iter()
                    .map(|(_, levels)| super::placement_runs::count(levels))
                    .sum();
                ListedDomainClass {
                    count,
                    members,
                    context,
                    form,
                    order,
                }
            })
            .collect();
        Ok(Self {
            classes,
            order: key_order,
        })
    }

    pub fn count(&self) -> u128 {
        self.classes.iter().map(|class| class.count).sum()
    }

    /// The ordinal of an exact key in the global catalogue order. Each
    /// class contributes the prefix before the key, without visiting its placements.
    pub(super) fn rank_of(
        &self,
        model: &fabric_model::normalized::Model,
        key: &str,
    ) -> Result<Option<usize>> {
        let mut rank = 0u128;
        let mut found = false;
        for class in &self.classes {
            let before = class.count_before(model, key, self.order, false);
            rank = rank.checked_add(before).context("domain rank overflows")?;
            if before < class.count
                && class.reference(model, class.ordered_instance(before)).name == key
            {
                ensure!(!found, "duplicate domain key {key}");
                found = true;
            }
        }
        if found {
            Ok(Some(usize::try_from(rank)?))
        } else {
            Ok(None)
        }
    }

    /// Page by identity while keeping the original class/placement ordinal in
    /// the cursor. Only one head of each class is needed for the merge.
    pub fn page(
        &self,
        model: &fabric_model::normalized::Model,
        after: Option<(usize, u128)>,
        limit: usize,
    ) -> Result<Vec<DomainListingEntry>> {
        self.page_matching(model, after, limit, |_| true)
    }

    /// Take a bounded leading sample after selecting whole classes by size.
    pub fn first_matching(
        &self,
        model: &fabric_model::normalized::Model,
        limit: usize,
        matches_members: impl Fn(u128) -> bool,
    ) -> Result<Vec<DomainListingEntry>> {
        self.page_matching(model, None, limit, matches_members)
    }

    fn page_matching(
        &self,
        model: &fabric_model::normalized::Model,
        after: Option<(usize, u128)>,
        limit: usize,
        matches_members: impl Fn(u128) -> bool,
    ) -> Result<Vec<DomainListingEntry>> {
        let after = after
            .map(|(class, instance)| -> Result<_> {
                let class = self
                    .classes
                    .get(class)
                    .context("a domain cursor of another model")?;
                ensure!(
                    instance < class.count,
                    "a domain cursor past the end of its class"
                );
                Ok(class.reference(model, instance).name)
            })
            .transpose()?;
        let mut heads = BTreeSet::new();
        let mut enqueue = |class_idx: usize, class: &ListedDomainClass, rank| {
            if rank < class.count {
                let instance = class.ordered_instance(rank);
                let name = class.reference(model, instance).name;
                heads.insert((DomainListingKey(name, self.order), class_idx, rank));
            }
        };
        for (class_idx, class) in self.classes.iter().enumerate() {
            if !matches_members(class.members) {
                continue;
            }
            let rank = after
                .as_ref()
                .map_or(0, |key| class.count_before(model, key, self.order, true));
            enqueue(class_idx, class, rank);
        }
        let mut page = Vec::new();
        while page.len() < limit {
            let Some((_, class_idx, rank)) = heads.pop_first() else {
                break;
            };
            let class = &self.classes[class_idx];
            let instance = class.ordered_instance(rank);
            page.push(DomainListingEntry {
                position: (class_idx, instance),
                reference: class.reference(model, instance),
                members: class.members,
            });
            if rank + 1 < class.count {
                let name = class
                    .reference(model, class.ordered_instance(rank + 1))
                    .name;
                heads.insert((DomainListingKey(name, self.order), class_idx, rank + 1));
            }
        }
        Ok(page)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum DomainListingOrder {
    Identity,
    GraphReport,
}

impl DomainListingOrder {
    fn compare(self, a: &str, b: &str) -> std::cmp::Ordering {
        match self {
            Self::Identity => fabric_model::path_order::compare_paths(a, b),
            Self::GraphReport => a.cmp(b),
        }
    }
}

#[derive(PartialEq, Eq)]
struct DomainListingKey(String, DomainListingOrder);

impl Ord for DomainListingKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.1
            .cmp(&other.1)
            .then_with(|| self.1.compare(&self.0, &other.0))
    }
}

impl PartialOrd for DomainListingKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The key (`required_reachability_domains`) of instance `instance` of class `class` of a stored
/// model: its placement from the class's context, then the class's key form.
pub fn domain_instance_key(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
    class: usize,
    instance: u128,
) -> Result<String> {
    Ok(domain_instance_reference(model, structure, class, instance)?.name)
}

/// The identity and location of a declared domain's sealed row.
pub struct DomainReference {
    pub name: String,
    pub address: String,
    pub row_key: String,
}

/// The first key in flat GraphIR's UTF-8 key order, for each class in class
/// index order. The normalized sibling cell names are prefix-free, so the
/// minimum can be found by selecting one cell of each local run in turn.
pub fn text_first_domain_references(
    model: &fabric_model::normalized::Model,
) -> Result<Vec<DomainReference>> {
    Ok(domain_classes(model, model)?
        .into_iter()
        .map(|(_, _, _, _, context, form)| {
            let mut chain = super::placement_runs::first_chain(&context);
            for (i, hop) in context.iter().enumerate() {
                let first = (hop.run.start..hop.run.end)
                    .min_by_key(|&cell| {
                        chain[i].1 = super::LocalCell(cell);
                        form.key(&render_chain_in(model, &chain))
                    })
                    .unwrap_or(hop.run.start);
                chain[i].1 = super::LocalCell(first);
            }
            let address = render_chain_in(model, &chain);
            DomainReference {
                name: form.key(&address),
                address,
                row_key: form.row_key(),
            }
        })
        .collect())
}

pub fn domain_instance_reference(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
    class: usize,
    instance: u128,
) -> Result<DomainReference> {
    let classes = domain_classes(model, structure)?;
    let (_, _, _, count, context, form) = classes
        .get(class)
        .with_context(|| format!("there is no domain class {class}"))?;
    ensure!(
        instance < *count,
        "instance {instance} is past the {count} instances of class {class}"
    );
    let placement = render_chain_in(
        structure,
        &super::placement_runs::chain_at(context, instance),
    );
    Ok(DomainReference {
        name: form.key(&placement),
        address: placement,
        row_key: form.row_key(),
    })
}

/// Locate one domain without visiting any other placement in its class.
fn domain_by_key(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
    key: &str,
) -> Result<Option<(DomainReference, Vec<(String, RunContext)>)>> {
    let decoded = decoded_domain_key(key);
    let mut indexes = HashMap::new();
    for (_, _, entries, _, context, form) in domain_classes(model, structure)? {
        let Some(address) = form.placement_of_key(key, decoded.as_deref()) else {
            continue;
        };
        if form.key(address) != key {
            continue;
        }
        let chain = if address.is_empty() {
            Vec::new()
        } else {
            let Some(resolved) =
                resolve_through(structure, structure.root(), address, &mut |term| {
                    Ok(std::sync::Arc::clone(indexes.entry(term).or_insert_with(
                        || std::sync::Arc::new(cell_index(structure, term)),
                    )))
                })?
            else {
                continue;
            };
            if !resolved.tail.is_empty() {
                continue;
            }
            resolved.chain
        };
        if super::placement_runs::ordinal_of(&context, &chain).is_none() {
            continue;
        }
        return Ok(Some((
            DomainReference {
                name: key.to_owned(),
                address: address.to_owned(),
                row_key: form.row_key(),
            },
            entries,
        )));
    }
    Ok(None)
}

/// The declared row for an exact domain identity, without listing members.
pub fn lookup_domain(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
    key: &str,
) -> Result<Option<DomainReference>> {
    Ok(domain_by_key(model, structure, key)?.map(|(reference, _)| reference))
}

/// The stored member boxes of one exact placed domain, without rendering members.
pub(crate) fn domain_member_boxes(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
    key: &str,
) -> Result<Option<(DomainReference, Vec<(String, RunContext)>)>> {
    Ok(domain_by_key(model, structure, key)?
        .map(|(reference, entries)| (reference, merge_boxes(entries))))
}

/// Render only the members of the requested domain, within the caller's reply allowance.
pub fn inspect_domain(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
    key: &str,
    max_members: usize,
) -> Result<Option<(DomainReference, Vec<String>)>> {
    let Some((reference, boxes)) = domain_member_boxes(model, structure, key)? else {
        return Ok(None);
    };
    let count: u128 = boxes
        .iter()
        .map(|(_, levels)| super::placement_runs::count(levels))
        .sum();
    ensure!(
        count <= max_members as u128,
        "the {count} members of {key} exceed the inspect reply byte allowance"
    );
    let mut members = Vec::new();
    for (tail, levels) in boxes {
        for member in box_members(structure, &levels, &tail) {
            members.push(join(&reference.address, &member));
        }
    }
    members.sort_unstable();
    members.dedup();
    Ok(Some((reference, members)))
}

/// The first authored member outside packet NIC scope and whether a
/// preceding scope has at least one valid NIC pair to check first.
pub fn first_non_nic_domain_member(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<(String, bool)>> {
    use fabric_model::domain_words::MemberKind;

    let model = &stored.model;
    let mut non_nics = BTreeMap::<usize, String>::new();
    let mut unknown_member = false;
    let roles = classify_stored_domain_members(stored, false, |row, known| {
        if !known {
            unknown_member = true;
            return;
        }
        let path = |chain: &Chain| join(&render_chain_in(model, chain), &row.tail);
        let axes = source_order::order_axes(&row.levels, |chain| {
            DomainListingKey(path(chain), DomainListingOrder::Identity)
        });
        let index = source_order::ordered_occurrence(&row.levels, &axes, 0);
        let candidate = path(&super::placement_runs::chain_at(&row.levels, index));
        non_nics
            .entry(row.domain)
            .and_modify(|existing| {
                if member_order(&candidate, existing).is_lt() {
                    *existing = candidate.clone();
                }
            })
            .or_insert(candidate);
    })?;
    if unknown_member {
        return Ok(None);
    }
    let listing = DomainListing::for_report(model)?;
    let mut first_non_nic = None;
    let mut first_nic_pair: Option<String> = None;
    for (class, family) in listing.classes.iter().enumerate() {
        if family.count == 0 || family.members == 0 {
            return Ok(None);
        }
        let Some(Some(role)) = roles.get(&class) else {
            return Ok(None);
        };
        let placed = family.reference(model, family.ordered_instance(0));
        if let Some(relative) = non_nics.get(&class) {
            if first_non_nic
                .as_ref()
                .is_none_or(|(key, _)| &placed.name < key)
            {
                first_non_nic = Some((placed.name, join(&placed.address, relative)));
            }
        } else {
            if !role.kinds.iter().eq([&MemberKind::Nic]) {
                return Ok(None);
            }
            if family.members > 1
                && first_nic_pair
                    .as_ref()
                    .is_none_or(|first| &placed.name < first)
            {
                first_nic_pair = Some(placed.name);
            }
        }
    }
    Ok(
        first_non_nic
            .map(|(key, member)| (member, first_nic_pair.is_some_and(|first| first < key))),
    )
}

/// A page of the members of instance `instance` of class `class` of a stored model, in member
/// order, as absolute terminal paths: `offset` members from the start, at most `limit`. It lists
/// the members of that one instance (the size of one domain, never of its count).
pub fn domain_members_page(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
    class: usize,
    instance: u128,
    offset: usize,
    limit: usize,
) -> Result<Vec<String>> {
    let classes = domain_classes(model, structure)?;
    let (_, _, entries, count, context, _) = classes
        .get(class)
        .with_context(|| format!("there is no domain class {class}"))?;
    ensure!(
        instance < *count,
        "instance {instance} is past the {count} instances of class {class}"
    );
    let prefix = render_chain_in(
        structure,
        &super::placement_runs::chain_at(context, instance),
    );
    let mut members: Vec<String> = Vec::new();
    for (tail, levels) in merge_boxes(entries.clone()) {
        for member in box_members(structure, &levels, &tail) {
            members.push(join(&prefix, &member));
        }
    }
    members.sort_by(|a, b| member_order(a, b));
    Ok(members.into_iter().skip(offset).take(limit).collect())
}

/// The first members of one stored domain in natural path order. Only the
/// requested prefix of each member box can enter the result.
pub fn domain_member_prefix(
    model: &fabric_model::normalized::Model,
    class: usize,
    instance: u128,
    limit: usize,
) -> Result<Vec<String>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let classes = domain_classes(model, model)?;
    let (_, _, entries, count, context, _) = classes
        .get(class)
        .with_context(|| format!("there is no domain class {class}"))?;
    ensure!(
        instance < *count,
        "domain placement is past the end of its class"
    );
    let prefix = render_chain_in(model, &super::placement_runs::chain_at(context, instance));
    let mut first = BTreeSet::new();
    for (tail, levels) in merge_boxes(entries.clone()) {
        let mut axes = Vec::new();
        for hop in &levels {
            let mut cells: Vec<_> = (hop.run.start..hop.run.end)
                .map(|cell| {
                    let cell = super::LocalCell(cell);
                    (model.render_cell(hop.parent, cell), cell)
                })
                .collect();
            cells.sort_by(|a, b| member_order(&a.0, &b.0));
            cells.truncate(limit);
            axes.push(cells);
        }
        let size = axes.iter().fold(1usize, |count, cells| {
            count.saturating_mul(cells.len()).min(limit)
        });
        for mut rank in 0..size {
            let mut chain = Vec::with_capacity(levels.len());
            for (hop, cells) in levels.iter().zip(&axes).rev() {
                chain.push((hop.parent, cells[rank % cells.len()].1));
                rank /= cells.len();
            }
            chain.reverse();
            let path = join(&prefix, &join(&render_chain_in(model, &chain), &tail));
            first.insert(DomainListingKey(path, DomainListingOrder::Identity));
            if first.len() > limit {
                first.pop_last();
            }
        }
    }
    Ok(first.into_iter().map(|key| key.0).collect())
}

/// Every NIC port of the stored model (the ports of its `Computes` rows, not NVLink ports) at every
/// placement of its term, as boxes from the top: one run per level, merged where adjacent, and the
/// terminal text after the last cell. Never one entry per port or placement: the superset of the
/// inferred domain (the NIC ports some connection ends on) and the subject of the contract's
/// lone members. A variant term's placements are not listed here (they are the model's own).
pub fn nic_boxes(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
) -> Result<Vec<(String, RunContext)>> {
    use fabric_model::normalized::{Table, REL};
    use std::cell::RefCell;
    let indexes: RefCell<HashMap<TermKey, std::sync::Arc<HashMap<String, super::LocalCell>>>> =
        Default::default();
    let mut boxes: Vec<(String, RunContext)> = Vec::new();
    for (row, value) in model
        .rows
        .iter()
        .filter(|(r, _)| r.table == Table::Computes)
    {
        if model
            .terms
            .get(&row.term)
            .is_some_and(|t| t.variant_of.is_some())
        {
            continue;
        }
        let contexts = super::placement_runs::contexts_of(structure, row.term);
        for port in value
            .get("ports")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| p.get("path").and_then(serde_json::Value::as_str))
        {
            let relative = port
                .strip_prefix(REL)
                .map_or(port, |r| r.strip_prefix('/').unwrap_or(r));
            let (chain, tail) = match resolve_through(structure, row.term, relative, &mut |at| {
                let mut cache = indexes.borrow_mut();
                Ok(std::sync::Arc::clone(cache.entry(at).or_insert_with(
                    || std::sync::Arc::new(cell_index(structure, at)),
                )))
            })? {
                Some(r) => (r.chain, r.tail),
                None => (Vec::new(), relative.to_owned()),
            };
            for context in &contexts {
                let mut levels = context.clone();
                levels.extend(
                    chain
                        .iter()
                        .map(|(t, c)| super::placement_runs::hop_of(*t, *c)),
                );
                boxes.push((tail.clone(), levels));
            }
        }
    }
    Ok(merge_boxes(boxes))
}

/// Whether the face id `id` of a part (as the graph store spells it) is the terminal `tail` of a
/// domain member (escaped terminal text).
pub fn terminal_id_matches(id: &str, tail: &str) -> bool {
    id == tail || escape(id) == tail
}

/// The cells of the terminal `path` below `start` and what remains after them.
fn cells_and_tail(cx: &BuildCx<'_>, start: TermKey, path: &str) -> Result<(Chain, String)> {
    Ok(match resolve_from(cx, start, path)? {
        Some(resolved) => (resolved.chain, resolved.tail),
        None => (Vec::new(), path.to_owned()),
    })
}

/// The clause of a block, written as the flat `constraint_blocks` writes it at `placement`.
fn at_placement(o: &ConstraintObligation, target: &str, placement: &str) -> ConstraintObligation {
    if o.kind == ObjectKind::Domain {
        if o.property == P::ReachabilityTerminals {
            return ConstraintObligation {
                target: target.to_owned(),
                kind: ObjectKind::Domain,
                property: o.property,
                value: ConstraintValue::PinReferences { pins: Vec::new() },
                origins: o.origins.clone(),
                is_default: o.is_default,
                scope: Some(placement.to_owned()),
            };
        }
        return ConstraintObligation {
            target: target.to_owned(),
            scope: Some(placement.to_owned()),
            ..o.clone()
        };
    }
    let value = match &o.value {
        ConstraintValue::CellReferences { cells } => ConstraintValue::CellReferences {
            cells: cells.iter().map(|c| join(placement, c)).collect(),
        },
        ConstraintValue::PinReferences { pins } => ConstraintValue::PinReferences {
            pins: pins.iter().map(|p| join(placement, p)).collect(),
        },
        other => other.clone(),
    };
    ConstraintObligation {
        target: join(placement, &o.target),
        kind: o.kind,
        property: o.property,
        value,
        origins: o.origins.clone(),
        is_default: o.is_default,
        scope: Some(placement.to_owned()),
    }
}

impl Fact for Domains {
    type Key = Whole;
    type Value = DomainSet;
    const NAME: &'static str = "Domains";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<DomainSet> {
        let with_sets;
        let (root, evaluated) = match cx.scoped() {
            Some(evaluated) => {
                with_sets = root_with_set_terminals(cx, evaluated)?;
                (&with_sets, Some(evaluated))
            }
            None => match cx.constraints() {
                Some(constraints) => (constraints, None),
                None => return Ok(DomainSet::default()),
            },
        };
        let mut b = Builder {
            cx,
            decls: Vec::new(),
            own_axes: Default::default(),
            declared: HashMap::new(),
            lifted_declared: HashMap::new(),
            chains: Vec::new(),
            contexts: HashMap::new(),
            scope_decls: 0,
        };
        let mut pending = Vec::new();
        if let Some(evaluated) = evaluated {
            b.declare(evaluated)?;
            b.check_inclusions()?;
            for (decl, facts) in b.decls.iter().enumerate() {
                if facts.interleaved {
                    rank::check_disjoint(cx, &b.decls, decl, &mut b.own_axes)?;
                }
            }
            pending = b.pendings(evaluated)?;
        }
        let named = b.decls.len() - b.scope_decls;
        project(&mut b, root, pending, named)
    }
}

/// A domain class under construction: the clauses of the root that name it come first.
#[derive(Clone)]
struct Pending {
    kind: ObjectKind,
    /// `None`: a domain of the root set, `target` names it.
    decl: Option<usize>,
    target: String,
    context: RunContext,
    root_clauses: Vec<ConstraintObligation>,
}

/// Find the same authored selector in a relative included scope. The
/// remaining path strictly shrinks at each inclusion.
fn includes_pin(
    decls: &[Decl],
    own_pins: &HashMap<usize, Vec<String>>,
    decl: usize,
    pin: &str,
) -> bool {
    decls[decl].includes.iter().any(|(relative, child)| {
        let Some(suffix) = pin
            .strip_prefix(relative)
            .and_then(|pin| pin.strip_prefix('/'))
        else {
            return false;
        };
        own_pins
            .get(child)
            .is_some_and(|pins| pins.iter().any(|pin| pin == suffix))
            || includes_pin(decls, own_pins, *child, suffix)
    })
}

/// The state of building the domain set.
struct Builder<'a, 'c> {
    cx: &'c BuildCx<'a>,
    decls: Vec<Decl>,
    own_axes: MemberAxes,
    /// (term, local name) to declaration.
    declared: HashMap<(u32, String), usize>,
    /// (device term, prefix inside device, local name) to lifted declaration.
    lifted_declared: HashMap<(u32, String, String), usize>,
    /// Per declaration, per include: the chain of cells of the relative scope from the term.
    chains: Vec<Vec<Chain>>,
    contexts: HashMap<TermKey, Vec<RunContext>>,
    /// How many of `decls`, at the end, are the terminals of cell-scope clauses.
    scope_decls: usize,
}

impl Builder<'_, '_> {
    fn contexts(&mut self, term: TermKey) -> Vec<RunContext> {
        let cx = self.cx;
        self.contexts
            .entry(term)
            .or_insert_with(|| super::placement_runs::contexts_of(cx, term))
            .clone()
    }

    /// The declarations of `term` and their includes: sizes, own terminals and the cell chains.
    fn declare(&mut self, evaluated: &fabric_verilog::constraints::Evaluated) -> Result<()> {
        let cx = self.cx;
        let ids = cx.ids();
        for domain in &evaluated.scoped_domains {
            let at = self.decls.len();
            ensure!(
                self.declared
                    .insert((domain.term, domain.domain.name.clone()), at)
                    .is_none(),
                "duplicate scoped network domain {} in block {}",
                domain.domain.name,
                ids.name(TermKey(domain.term))
            );
            self.decls.push(Decl {
                term: TermKey(domain.term),
                name: domain.domain.name.clone(),
                origin: domain
                    .domain
                    .origins
                    .first()
                    .map_or_else(String::new, ToString::to_string),
                own: OwnMembers::default(),
                pin_clause: None,
                includes: Vec::new(),
                len: 0,
                interleaved: false,
                clauses: Vec::new(),
                chains: Vec::new(),
                scope: None,
                placement_prefix: None,
                authored_includes: Vec::new(),
                authored_chains: Vec::new(),
                lifted_from: None,
            });
        }
        // Own terminals.
        let mut own_pins: HashMap<usize, Vec<String>> = HashMap::new();
        let all_sets = cx.get::<super::scoped::ScopedSets>(super::constraints::Whole)?;
        for (index, clause) in evaluated.scoped.iter().enumerate() {
            // Only the clauses of a network domain are read here; a clause on a set of cells
            // (a row, a rotation) is another slice's.
            if clause.obligation.kind != ObjectKind::Domain {
                continue;
            }
            let owned = clause.obligation.as_obligation()?;
            let o = &owned;
            let Some(&at) = self.declared.get(&(clause.term, o.target.clone())) else {
                // A domain of the root: its clauses are root clauses (see `root_with_set_terminals`).
                ensure!(
                    evaluated.root.domains.contains_key(&o.target),
                    "clause on undeclared network domain {}",
                    o.target
                );
                continue;
            };
            self.decls[at].clauses.push(o.clone());
            if o.property == P::ReachabilityTerminals {
                let ConstraintValue::PinReferences { pins } = &clause.obligation.value else {
                    bail!("RT_REACHABILITY_TERMINALS requires pins");
                };
                let all = set_pins(
                    cx,
                    &all_sets,
                    index,
                    pins,
                    &format!("RT_REACHABILITY_TERMINALS on {}", o.target),
                )?;
                self.decls[at].pin_clause = Some(index);
                own_pins.insert(at, all);
            }
        }
        let mut unbound = BTreeMap::<usize, Vec<String>>::new();
        for (&at, pins) in &own_pins {
            let term = self.decls[at].term;
            let mut own = BTreeSet::new();
            let distinct: HashSet<&String> = pins.iter().collect();
            // The pins of a domain that only includes others are empty; the members are checked as a whole.
            ensure!(
                distinct.len() == pins.len(),
                "{}",
                fabric_verilog_message_distinct()
            );
            for pin in pins.iter() {
                match domain_terminal(cx, term, pin) {
                    Ok((terminal, _)) => {
                        ensure!(own.insert(terminal), "{DUPLICATE_TERMINAL_MESSAGE}");
                    }
                    Err(error) if error.downcast_ref::<UnboundPin>().is_some() => {
                        unbound.entry(at).or_default().push(pin.clone());
                    }
                    Err(error) => {
                        return Err(error.context(format!(
                            "reachability domain {}:{}",
                            ids.name(term),
                            self.decls[at].name
                        )));
                    }
                }
            }
            self.decls[at].own =
                OwnMembers::from_paths(cx, term, own.into_iter().collect(), &mut self.own_axes)?;
        }
        // Inclusions.
        self.chains = vec![Vec::new(); self.decls.len()];
        for (i, domain) in evaluated.scoped_domains.iter().enumerate() {
            let term = TermKey(domain.term);
            let mut includes = Vec::new();
            for reference in &domain.includes {
                let (relative, local) = split_reference(reference)?;
                let resolved = resolve_from(cx, term, relative)?.with_context(|| {
                    format!(
                        "domain {} includes {reference}, whose scope {relative} is not a cell below it",
                        domain.domain.name
                    )
                })?;
                ensure!(
                    resolved.tail.is_empty(),
                    "domain {} includes {reference}, whose scope {relative} is not a cell",
                    domain.domain.name
                );
                let child = term_of(ids, &resolved.chain);
                let at = self
                    .declared
                    .get(&(child.0, local.to_owned()))
                    .copied()
                    .with_context(|| {
                        format!(
                            "domain {} includes undeclared domain {reference}",
                            domain.domain.name
                        )
                    })?;
                includes.push((relative.to_owned(), at));
                self.chains[i].push(resolved.chain);
            }
            self.decls[i].authored_includes = includes.clone();
            self.decls[i].authored_chains = self.chains[i].clone();
            self.decls[i].includes = includes;
            self.decls[i].chains = self.chains[i].clone();
        }
        if !unbound.is_empty() {
            return Err(self.unbound_refusal(&evaluated.root, &unbound));
        }
        // Includes union identical authored selector paths. Remove only those
        // redundant own selectors before assigning effective physical members.
        // The authored clause still retains its full provenance.
        for (&at, pins) in &own_pins {
            let decl = &self.decls[at];
            if !decl
                .chains
                .iter()
                .any(|prefix| decl.own.contains_under(prefix))
            {
                continue;
            }
            let kept = pins
                .iter()
                .filter(|pin| !includes_pin(&self.decls, &own_pins, at, pin))
                .collect::<Vec<_>>();
            if kept.len() != pins.len() {
                let term = decl.term;
                let own = kept
                    .into_iter()
                    .map(|pin| domain_terminal(cx, term, pin).map(|(terminal, _)| terminal))
                    .collect::<Result<BTreeSet<_>>>()?;
                self.decls[at].own = OwnMembers::from_paths(
                    cx,
                    term,
                    own.into_iter().collect(),
                    &mut self.own_axes,
                )?;
            }
        }
        // Sizes, by depth first search (a domain includes only domains of scopes below it).
        fn size(decls: &mut [Decl], at: usize, depth: usize) -> Result<u128> {
            ensure!(depth <= 256, "network domain inclusion is too deep");
            if decls[at].len > 0 {
                return Ok(decls[at].len);
            }
            let mut total = decls[at].own.len() as u128;
            let includes = decls[at].includes.clone();
            for (_, child) in &includes {
                total += size(decls, *child, depth + 1)?;
            }
            let decl = &decls[at];
            let interleaved = decl
                .chains
                .iter()
                .any(|prefix| decl.own.contains_under(prefix));
            decls[at].len = total;
            decls[at].interleaved = interleaved;
            Ok(total)
        }
        for at in 0..self.decls.len() {
            size(&mut self.decls, at, 0)?;
        }
        for decl in &self.decls {
            ensure!(
                decl.len > 0,
                "reachability domain {}:{}: {}",
                ids.name(decl.term),
                decl.name,
                fabric_verilog_message_distinct()
            );
        }
        Ok(())
    }

    /// A domain is included by at most one domain: no two includes reach one placement of the
    /// included declaration. An include reaches the placements whose last cells are the chain of
    /// its relative scope, one per placement of the includer, so two includes overlap when one
    /// chain ends with the other and the cells before it agree. The first placement of the later
    /// includer (flat order) that meets an earlier one is named, in the words of the flat check.
    fn check_inclusions(&mut self) -> Result<()> {
        use super::placement_runs as pr;
        for d in 0..self.decls.len() {
            // (placement of the includer, include, earlier includer)
            let mut found: Option<(Chain, usize, usize)> = None;
            for j in 0..self.decls[d].includes.len() {
                let child = self.decls[d].includes[j].1;
                let cj = self.chains[d][j].clone();
                for dp in 0..d {
                    for jp in 0..self.decls[dp].includes.len() {
                        if self.decls[dp].includes[jp].1 != child {
                            continue;
                        }
                        let k = self.chains[dp][jp].clone();
                        let (mp, mj) = (k.len(), cj.len());
                        let own = self.contexts(self.decls[d].term);
                        let reaching: Vec<RunContext> = if mp <= mj {
                            if cj[mj - mp..] != k[..] {
                                continue;
                            }
                            own
                        } else {
                            if cj[..] != k[mp - mj..] {
                                continue;
                            }
                            own.iter()
                                .flat_map(|c| pr::split_suffix(c, &k[..mp - mj]).0)
                                .collect()
                        };
                        let Some(first) = reaching.iter().map(|c| pr::first_chain(c)).min() else {
                            continue;
                        };
                        let better = found.as_ref().is_none_or(|(chain, jj, pp)| {
                            (&first, j, std::cmp::Reverse(dp))
                                < (chain, *jj, std::cmp::Reverse(*pp))
                        });
                        if better {
                            found = Some((first, j, dp));
                        }
                    }
                }
            }
            let Some((placement, j, dp)) = found else {
                continue;
            };
            let cx = self.cx;
            let mut child_chain = placement.clone();
            child_chain.extend(self.chains[d][j].iter().copied());
            let jp = self.decls[dp]
                .includes
                .iter()
                .enumerate()
                .position(|(jp, (_, c))| {
                    *c == self.decls[d].includes[j].1 && {
                        let k = &self.chains[dp][jp];
                        child_chain.len() >= k.len()
                            && child_chain[child_chain.len() - k.len()..] == k[..]
                    }
                })
                .context("an earlier include reaches the placement")?;
            let earlier = &child_chain[..child_chain.len() - self.chains[dp][jp].len()];
            let flat_child = format!(
                "{}:{}",
                join(&render(cx, &placement), &self.decls[d].includes[j].0),
                self.decls[self.decls[d].includes[j].1].name
            );
            let includer = format!("{}:{}", render(cx, &placement), self.decls[d].name);
            let previous = format!("{}:{}", render(cx, earlier), self.decls[dp].name);
            bail!(
                "network domain {flat_child} is included by both {previous} and {includer}; a domain is included by at most one domain"
            );
        }
        Ok(())
    }

    /// A binding fault belongs to the first required domain that claims the authored
    /// pin. An included declaration may contribute that pin to several placements,
    /// so choose the flat key order from claim runs before rendering the absolute pin.
    fn unbound_refusal(
        &mut self,
        root: &ConstraintSet,
        failures: &BTreeMap<usize, Vec<String>>,
    ) -> anyhow::Error {
        let cx = self.cx;
        let mut candidates = Vec::new();
        for at in 0..self.decls.len() {
            if !self.decls[at].clauses.iter().any(|o| relevant(o.property)) {
                continue;
            }
            let mut least_pin = None::<String>;
            let mut pending = vec![(at, String::new())];
            while let Some((decl, prefix)) = pending.pop() {
                if let Some(pins) = failures.get(&decl) {
                    for pin in pins {
                        let pin = join(&prefix, pin);
                        if least_pin.as_ref().is_none_or(|earlier| pin < *earlier) {
                            least_pin = Some(pin);
                        }
                    }
                }
                for (relative, child) in &self.decls[decl].authored_includes {
                    pending.push((*child, join(&prefix, relative)));
                }
            }
            let Some(pin) = least_pin else { continue };
            for context in self.claims(at) {
                let placement = render(
                    cx,
                    &super::placement_runs::min_text_chain(cx, &context, ':'),
                );
                let scope = format!("{placement}:{}", self.decls[at].name);
                candidates.push((scope, join(&placement, &pin), at, placement));
            }
        }
        if let Some((scope, pin, at, placement)) = candidates.into_iter().min() {
            let absolute: Vec<_> = root
                .obligations
                .iter()
                .filter(|o| {
                    o.kind == ObjectKind::Domain && o.target == scope && relevant(o.property)
                })
                .cloned()
                .collect();
            let placed = self.decls[at]
                .clauses
                .iter()
                .filter(|o| relevant(o.property))
                .map(|o| at_placement(o, &scope, &placement));
            let mut clauses =
                match crate::constraint_blocks::merge_placed_obligations(root, absolute, placed) {
                    Ok(clauses) => clauses,
                    Err(error) => return crate::verilog_constraints::as_rejection(error),
                };
            clauses.sort_by_key(|o| o.property);
            let origins = clauses
                .iter()
                .map(|o| format!("{} {}", o.source_description(), o.property.name()))
                .collect::<Vec<_>>()
                .join("; ");
            return anyhow::Error::new(UnboundPin(pin))
                .context(format!("reachability domain {scope}: {origins}"));
        }
        let (&at, pins) = failures
            .first_key_value()
            .expect("one or more binding faults");
        let decl = &self.decls[at];
        anyhow::Error::new(UnboundPin(pins[0].clone())).context(format!(
            "reachability domain {}:{}",
            cx.ids().name(decl.term),
            decl.name
        ))
    }

    /// The placements of declaration `at` that an include reaches, by include: (includer, include
    /// index, contexts).
    fn pieces(&mut self, at: usize) -> Vec<(usize, usize, Vec<RunContext>)> {
        use super::placement_runs as pr;
        let own = self.contexts(self.decls[at].term);
        let mut out = Vec::new();
        for d in 0..self.decls.len() {
            for (j, (_, child)) in self.decls[d].includes.iter().enumerate() {
                if *child != at {
                    continue;
                }
                let matched: Vec<RunContext> = own
                    .iter()
                    .flat_map(|c| pr::split_suffix(c, &self.chains[d][j]).0)
                    .collect();
                if !matched.is_empty() {
                    out.push((d, j, matched));
                }
            }
        }
        out
    }

    /// The contexts of declaration `at` that no include reaches: the claims.
    fn claims(&mut self, at: usize) -> Vec<RunContext> {
        use super::placement_runs as pr;
        let mut parts = self.contexts(self.decls[at].term);
        for d in 0..self.decls.len() {
            for (j, (_, child)) in self.decls[d].includes.iter().enumerate() {
                if *child != at {
                    continue;
                }
                parts = parts
                    .iter()
                    .flat_map(|c| pr::split_suffix(c, &self.chains[d][j]).1)
                    .collect();
            }
        }
        parts
    }

    /// Collect all physical member paths of `decl` under `prefix_chain` relative to the enclosing
    /// owner, lifting any terminal exported through an enclosing device's `DeviceFaces`.
    fn collect_lifted_members(
        cx: &BuildCx<'_>,
        decls: &[Decl],
        decl: usize,
        prefix_chain: &[(TermKey, super::LocalCell)],
        out: &mut BTreeSet<String>,
    ) -> Result<()> {
        for (tail, levels) in decls[decl].own.boxes() {
            for box_cells in decls[decl].own.raw_boxes(levels) {
                for ordinal in 0..super::placement_runs::count(&box_cells) {
                    let mut chain = prefix_chain.to_vec();
                    chain.extend(super::placement_runs::chain_at(&box_cells, ordinal));
                    let path = lift_device_chain(cx, &chain, tail)?
                        .unwrap_or_else(|| join(&render(cx, &chain), tail));
                    ensure!(out.insert(path), "{DUPLICATE_TERMINAL_MESSAGE}");
                }
            }
        }
        for (j, (_, child)) in decls[decl].includes.iter().enumerate() {
            let mut next_prefix = prefix_chain.to_vec();
            next_prefix.extend(decls[decl].chains[j].iter().copied());
            Self::collect_lifted_members(cx, decls, *child, &next_prefix, out)?;
        }
        Ok(())
    }

    fn chain_enters_device(cx: &BuildCx<'_>, chain: &Chain) -> Result<bool> {
        let ids = cx.ids();
        if chain.is_empty() {
            return Ok(false);
        }
        for &(term, _) in chain {
            if cx.kind(term)?.is_some_and(|k| k.is_device()) {
                return Ok(true);
            }
        }
        Ok(cx.kind(term_of(ids, chain))?.is_some_and(|k| k.is_device()))
    }

    /// Collapse any include whose scope enters or crosses a device into `own` on the enclosing
    /// declaration, lifting internal pins to the device's exported fabric ports.
    fn lift_device_includes(&mut self, named: usize) -> Result<()> {
        let cx = self.cx;
        for d in 0..named {
            let mut any_device = false;
            for chain in &self.chains[d] {
                if Self::chain_enters_device(cx, chain)? {
                    any_device = true;
                    break;
                }
            }
            if !any_device {
                continue;
            }
            let mut merged: BTreeSet<String> = self.decls[d].own.paths().collect();
            let mut kept_includes = Vec::new();
            let mut kept_chains = Vec::new();
            let old_includes = std::mem::take(&mut self.decls[d].includes);
            let old_chains = std::mem::take(&mut self.chains[d]);
            for (inc, chain) in old_includes.into_iter().zip(old_chains) {
                if Self::chain_enters_device(cx, &chain)? {
                    Self::collect_lifted_members(cx, &self.decls, inc.1, &chain, &mut merged)?;
                } else {
                    kept_includes.push(inc);
                    kept_chains.push(chain);
                }
            }
            let term = self.decls[d].term;
            self.decls[d].own =
                OwnMembers::from_paths(cx, term, merged.into_iter().collect(), &mut self.own_axes)?;
            self.decls[d].includes = kept_includes;
            self.decls[d].chains = kept_chains.clone();
            self.chains[d] = kept_chains;
            let mut total = self.decls[d].own.len() as u128;
            for &(_, child) in &self.decls[d].includes {
                total += self.decls[child].len;
            }
            self.decls[d].len = total;
            self.decls[d].interleaved = self.decls[d]
                .chains
                .iter()
                .any(|prefix| self.decls[d].own.contains_under(prefix));
            if self.decls[d].interleaved {
                rank::check_disjoint(cx, &self.decls, d, &mut self.own_axes)?;
            }
        }
        Ok(())
    }

    /// The pending classes: the claims of every declaration with a clause that matters, the
    /// terminals of the cell-scope clauses of every block, and the groups of the root clauses.
    fn pendings(
        &mut self,
        evaluated: &fabric_verilog::constraints::Evaluated,
    ) -> Result<Vec<Pending>> {
        use super::placement_runs as pr;
        let cx = self.cx;
        let orig_named = self.decls.len();
        // Claims per declaration, in declaration order, computed before device-include flattening.
        let mut claims: Vec<Vec<RunContext>> = Vec::with_capacity(orig_named);
        for at in 0..orig_named {
            claims.push(self.claims(at));
        }
        // A clause on a piece of an including domain carries no requirement of its own.
        for clause in &evaluated.scoped {
            if clause.obligation.kind != ObjectKind::Domain
                || clause.obligation.property == P::ReachabilityTerminals
            {
                continue;
            }
            let owned = clause.obligation.as_obligation()?;
            let o = &owned;
            let at = self.declared[&(clause.term, o.target.clone())];
            let pieces = self.pieces(at);
            let Some((d, j, first)) = pieces
                .iter()
                .flat_map(|(d, j, list)| list.iter().map(move |c| (*d, *j, pr::first_chain(c))))
                .min_by(|a, b| a.2.cmp(&b.2))
            else {
                continue;
            };
            let total: u128 = pieces
                .iter()
                .flat_map(|(_, _, list)| list)
                .map(|c| pr::count(c))
                .sum();
            let placements: u128 = self
                .contexts(self.decls[at].term)
                .iter()
                .map(|c| pr::count(c))
                .sum();
            let includer = if total >= placements {
                String::from("an including domain")
            } else {
                format!(
                    "{}:{}",
                    render(cx, &first[..first.len() - self.chains[d][j].len()]),
                    self.decls[d].name
                )
            };
            bail!(
                "{}: {} on {}: a domain included by {includer} is a piece of that domain and carries no requirement of its own",
                o.origins.first().map_or_else(String::new, ToString::to_string),
                o.property.name(),
                format!("{}:{}", render(cx, &first), o.target)
            );
        }
        self.lift_device_includes(orig_named)?;
        for at in 0..orig_named {
            if !claims[at].is_empty() {
                check_ownership(self, at)?;
            }
        }
        let mut out = Vec::new();
        for (at, list) in claims.into_iter().enumerate() {
            if !self.decls[at].clauses.iter().any(|o| relevant(o.property)) {
                continue;
            }
            for context in list {
                let device_depth = context.iter().position(|h| {
                    cx.kind(h.parent)
                        .ok()
                        .flatten()
                        .is_some_and(|k| k.is_device())
                });
                let Some(depth) = device_depth else {
                    out.push(Pending {
                        kind: ObjectKind::Domain,
                        decl: Some(at),
                        target: String::new(),
                        context,
                        root_clauses: Vec::new(),
                    });
                    continue;
                };
                let device_term = context[depth].parent;
                let outer_context = context[..depth].to_vec();
                let inner_context = &context[depth..];
                for inner_chain in chains_in(inner_context) {
                    let sub_prefix = render(cx, &inner_chain);
                    let key = (
                        device_term.0,
                        sub_prefix.clone(),
                        self.decls[at].name.clone(),
                    );
                    let lifted_idx = if let Some(&existing) = self.lifted_declared.get(&key) {
                        existing
                    } else {
                        let mut lifted_paths = BTreeSet::new();
                        Self::collect_lifted_members(
                            cx,
                            &self.decls,
                            at,
                            &inner_chain,
                            &mut lifted_paths,
                        )?;
                        let len = lifted_paths.len() as u128;
                        let own = OwnMembers::from_paths(
                            cx,
                            device_term,
                            lifted_paths.into_iter().collect(),
                            &mut self.own_axes,
                        )?;
                        let idx = self.decls.len();
                        let orig = &self.decls[at];
                        self.decls.push(Decl {
                            term: device_term,
                            name: orig.name.clone(),
                            origin: orig.origin.clone(),
                            own,
                            pin_clause: orig.pin_clause,
                            includes: Vec::new(),
                            len,
                            interleaved: false,
                            clauses: orig.clauses.clone(),
                            chains: Vec::new(),
                            scope: None,
                            placement_prefix: Some(sub_prefix.clone()),
                            authored_includes: Vec::new(),
                            authored_chains: Vec::new(),
                            lifted_from: Some((at, sub_prefix)),
                        });
                        self.chains.push(Vec::new());
                        self.lifted_declared.insert(key, idx);
                        idx
                    };
                    out.push(Pending {
                        kind: ObjectKind::Domain,
                        decl: Some(lifted_idx),
                        target: String::new(),
                        context: outer_context.clone(),
                        root_clauses: Vec::new(),
                    });
                }
            }
        }
        let named = self.decls.len();
        // The terminals of the clauses on cell scopes, per block and scope.
        let mut scope_decls: BTreeMap<(u32, String), usize> = BTreeMap::new();
        for clause in &evaluated.scoped {
            if clause.obligation.kind == ObjectKind::Domain || !relevant(clause.obligation.property)
            {
                continue;
            }
            let owned = clause.obligation.as_obligation()?;
            let o = &owned;
            ensure!(
                o.kind == ObjectKind::Cell,
                "{} requires an authored cell scope or network domain",
                o.property.name()
            );
            let at = *scope_decls
                .entry((clause.term, o.target.clone()))
                .or_insert_with(|| {
                    self.decls.push(Decl {
                        term: TermKey(clause.term),
                        name: o.target.clone(),
                        origin: String::new(),
                        own: OwnMembers::default(),
                        pin_clause: None,
                        includes: Vec::new(),
                        len: 0,
                        interleaved: false,
                        clauses: Vec::new(),
                        chains: Vec::new(),
                        scope: Some(o.target.clone()),
                        placement_prefix: None,
                        authored_includes: Vec::new(),
                        authored_chains: Vec::new(),
                        lifted_from: None,
                    });
                    self.chains.push(Vec::new());
                    self.decls.len() - 1
                });
            self.decls[at].clauses.push(o.clone());
        }
        self.scope_decls = scope_decls.len();
        for at in named..self.decls.len() {
            for context in self.contexts(self.decls[at].term) {
                out.push(Pending {
                    kind: ObjectKind::Cell,
                    decl: Some(at),
                    target: String::new(),
                    context,
                    root_clauses: Vec::new(),
                });
            }
        }
        Ok(out)
    }
}

fn fabric_verilog_message_distinct() -> &'static str {
    "domain requires distinct nonempty typed pins"
}

/// Decision 15, in the words of `constraint_blocks::check_ownership`: a claim whose terminals all
/// lie in one child scope belongs in that child's block.
///
/// The flat check walks every terminal and finishes at the first one that is no terminal of a cell
/// scope, or at the second scope; so the verdict is a function of the set of scopes the terminals
/// are in, which is decided from the declaration without listing: an own terminal is probed, and
/// an included scope `r` is in the scope of the first cell of `r` for all its members when `r`
/// names two or more cells, or one cell and every own terminal of the included declaration enters
/// a cell of that cell's block (the members it includes lie deeper by construction).
fn check_ownership(b: &Builder<'_, '_>, at: usize) -> Result<()> {
    let cx = b.cx;
    let ids = cx.ids();
    let decl = &b.decls[at];
    let mut scopes: BTreeSet<String> = BTreeSet::new();
    for (_, levels) in decl.own.boxes() {
        // Every coordinate in the first run is a first cell.
        if levels.len() < 2 || levels[0].run.len() > 1 {
            return Ok(());
        }
        let (parent, first) = decl.own.raw_chain_at(levels, 0)[0];
        scopes.insert(ids.paths(parent).render(first));
    }
    for (relative, child) in &decl.includes {
        let resolved =
            resolve_from(cx, decl.term, relative)?.context("an included scope names no cell")?;
        let first = ids.paths(resolved.chain[0].0).render(resolved.chain[0].1);
        if resolved.chain.len() == 1 {
            let child_decl = &b.decls[*child];
            if child_decl
                .own
                .boxes()
                .iter()
                .any(|(_, hops)| hops.is_empty())
            {
                return Ok(());
            }
        }
        scopes.insert(first);
    }
    let mut scopes = scopes.into_iter();
    let (Some(child), None) = (scopes.next(), scopes.next()) else {
        return Ok(());
    };
    let child_term = resolve_from(cx, decl.term, &child)?
        .map(|r| term_of(ids, &r.chain))
        .context("child scope names no cell")?;
    bail!(
        "{}: network domain {} is declared in block {} but all its terminals lie in its child {child}; the deepest scope that holds all of them owns a domain, so declare it in the {} block",
        decl.origin,
        decl.name,
        ids.name(decl.term),
        ids.name(child_term)
    )
}

/// The instance a clause of the root names, as the class holding it: the pending class that holds
/// the placement is cut so the instance stands alone, and the clauses go to it. `false` when the
/// target is no instance of a block's declaration.
fn attach(
    b: &mut Builder<'_, '_>,
    pending: &mut Vec<Pending>,
    named: usize,
    kind: ObjectKind,
    target: &str,
    clauses: &[&ConstraintObligation],
) -> Result<bool> {
    use super::placement_runs as pr;
    let cx = b.cx;
    let (decl, chain): (usize, Chain) = if kind == ObjectKind::Domain {
        let Some((placement, name)) = target.rsplit_once(':') else {
            return Ok(false);
        };
        let chain = if placement.is_empty() {
            Vec::new()
        } else {
            match resolve(cx, placement)? {
                Some(r) if r.tail.is_empty() && !r.chain.is_empty() => r.chain,
                _ => return Ok(false),
            }
        };
        let term = term_of(cx.ids(), &chain);
        match b.declared.get(&(term.0, name.to_owned())) {
            Some(at) => (*at, chain),
            None => {
                let mut lifted = None;
                for split in 0..chain.len() {
                    let dev = term_of(cx.ids(), &chain[..split]);
                    let sub_prefix = render(cx, &chain[split..]);
                    if let Some(&at) = b.lifted_declared.get(&(dev.0, sub_prefix, name.to_owned()))
                    {
                        lifted = Some((at, chain[..split].to_vec()));
                        break;
                    }
                }
                match lifted {
                    Some(hit) => hit,
                    None => return Ok(false),
                }
            }
        }
    } else {
        let Some(r) = resolve(cx, target)?.filter(|r| r.tail.is_empty()) else {
            return Ok(false);
        };
        let mut hit = None;
        for at in named..b.decls.len() {
            let Some(rel) = b.decls[at].scope.as_deref() else {
                continue;
            };
            let Some(rel) = resolve_from(cx, b.decls[at].term, rel)?.filter(|r| r.tail.is_empty())
            else {
                continue;
            };
            let m = rel.chain.len();
            if r.chain.len() >= m && r.chain[r.chain.len() - m..] == rel.chain[..] {
                hit = Some((at, r.chain[..r.chain.len() - m].to_vec()));
                break;
            }
        }
        match hit {
            Some(hit) => hit,
            None => return Ok(false),
        }
    };
    let Some(index) = pending.iter().position(|p| {
        p.decl == Some(decl) && p.kind == kind && pr::ordinal_of(&p.context, &chain).is_some()
    }) else {
        return Ok(false);
    };
    let held = pending.swap_remove(index);
    let (alone, rest) = pr::split_suffix(&held.context, &chain);
    for context in rest {
        pending.push(Pending {
            context,
            ..held.clone()
        });
    }
    let mut root_clauses = held.root_clauses.clone();
    root_clauses.extend(clauses.iter().map(|o| (*o).clone()));
    pending.push(Pending {
        context: alone
            .into_iter()
            .next()
            .context("the instance is in its class")?,
        root_clauses,
        ..held
    });
    Ok(true)
}

/// `project` over classes: the same groups, checks and words, the first failure in depth-first
/// order of the first instance of a group (the flat `project` takes them in key order).
fn project(
    b: &mut Builder<'_, '_>,
    root: &ConstraintSet,
    mut pending: Vec<Pending>,
    named: usize,
) -> Result<DomainSet> {
    use super::placement_runs as pr;
    let mut groups = BTreeMap::<(ObjectKind, String), Vec<&ConstraintObligation>>::new();
    for clause in root.obligations.iter().filter(|o| relevant(o.property)) {
        ensure!(
            matches!(clause.kind, ObjectKind::Cell | ObjectKind::Domain),
            "{} requires an authored cell scope or network domain",
            clause.property.name()
        );
        groups
            .entry((clause.kind, clause.target.clone()))
            .or_default()
            .push(clause);
    }
    for ((kind, target), clauses) in &groups {
        if !attach(b, &mut pending, named, *kind, target, clauses)? {
            pending.push(Pending {
                kind: *kind,
                decl: None,
                target: target.clone(),
                context: Vec::new(),
                root_clauses: clauses.iter().map(|o| (*o).clone()).collect(),
            });
        }
    }
    let cx = b.cx;
    let mut keyed: Vec<(String, Pending)> = pending
        .into_iter()
        .map(|p| (render(cx, &pr::natural_first_chain(cx, &p.context)), p))
        .collect();
    keyed.sort_by(|a, b| {
        a.1.kind
            .cmp(&b.1.kind)
            .then_with(|| fabric_model::path_order::compare_paths(&a.0, &b.0))
            .then_with(|| a.1.decl.cmp(&b.1.decl))
            .then_with(|| a.1.target.cmp(&b.1.target))
    });
    let pending: Vec<Pending> = keyed.into_iter().map(|(_, p)| p).collect();
    let mut classes = Vec::with_capacity(pending.len());
    for p in pending {
        classes.push(finish(b, root, p)?);
    }
    // The classes in the order of their first instances: natural path order of the place, then
    // the key.
    let mut keyed: Vec<((String, String), DomainClass)> = classes
        .into_iter()
        .map(|c| {
            let mut chain = c.first.clone();
            chain.extend(c.rank_tail.iter().copied());
            ((render(b.cx, &chain), c.first_key.clone()), c)
        })
        .collect();
    keyed.sort_by(|a, b| rank_cmp(&a.0, &b.0));
    let classes: Vec<DomainClass> = keyed.into_iter().map(|(_, c)| c).collect();
    Ok(DomainSet {
        classes,
        decls: std::mem::take(&mut b.decls),
        named,
    })
}

/// One group of clauses as a class: the checks `project` makes of a group, made once at the first
/// instance (every instance of a class is the same group at another placement).
fn finish(b: &mut Builder<'_, '_>, root: &ConstraintSet, p: Pending) -> Result<DomainClass> {
    use super::placement_runs as pr;
    let cx = b.cx;
    let first = pr::natural_first_chain(cx, &p.context);
    let placement = render(cx, &first);
    let (is_named, scope_decl) = match p.decl {
        Some(d) => (b.decls[d].scope.is_none(), b.decls[d].scope.is_some()),
        None => (false, false),
    };
    let scope = match p.decl {
        Some(d) => match &b.decls[d].scope {
            Some(rel) => join(&placement, rel),
            None => match &b.decls[d].placement_prefix {
                Some(prefix) => format!("{}:{}", join(&placement, prefix), b.decls[d].name),
                None => format!("{placement}:{}", b.decls[d].name),
            },
        },
        None => p.target.clone(),
    };
    let domain_key = if p.kind == ObjectKind::Domain {
        named_domain_key(&scope)
    } else {
        scope.clone()
    };
    let mut clauses: Vec<ConstraintObligation> = p.root_clauses.clone();
    let mut root_clauses = clauses.len();
    if let Some(d) = p.decl {
        let declared = b.decls[d].clauses.iter().filter(|o| relevant(o.property));
        if scope_decl && root_clauses != 0 {
            // attach split this one absolute cell out of the class. Resolve its
            // block clauses once so duplicate requirements compare at that cell.
            let placed = declared.map(|o| at_placement(o, &scope, &placement));
            clauses = crate::constraint_blocks::merge_placed_obligations(root, clauses, placed)
                .map_err(crate::verilog_constraints::as_rejection)?;
            root_clauses = clauses.len();
        } else {
            clauses.extend(declared.cloned());
        }
    }
    // Retain the root/local split for attaching concrete member paths.
    // Provenance follows the canonical property order of the placed clauses.
    let mut ordered: Vec<_> = clauses.iter().collect();
    ordered.sort_by_key(|clause| clause.property);
    let origins = ordered
        .iter()
        .map(|o| format!("{} {}", o.source_description(), o.property.name()))
        .collect::<Vec<_>>()
        .join("; ");
    let result = (|| -> Result<(Option<Vec<String>>, u32)> {
        let scope_path = if p.kind == ObjectKind::Cell {
            resolve(cx, &scope)?
                .filter(|r| r.tail.is_empty() && !r.chain.is_empty())
                .context("missing typed reachability domain scope")?;
            Some(scope.as_str())
        } else {
            ensure!(
                root.domains.contains_key(&scope) || is_named,
                "undeclared network domain {scope}"
            );
            None
        };
        let mut pins: Option<Vec<String>> = None;
        let mut composed = false;
        let mut cap = None;
        for (at, clause) in clauses.iter().enumerate() {
            match (&clause.property, &clause.value) {
                (P::ReachabilityTerminals, ConstraintValue::PinReferences { pins: value }) => {
                    if is_named && p.kind == ObjectKind::Domain {
                        composed = true;
                        continue;
                    }
                    // A clause of the block names its pins relative to the block.
                    let value: Vec<String> = if at >= root_clauses && scope_decl {
                        value.iter().map(|pin| join(&placement, pin)).collect()
                    } else {
                        value.clone()
                    };
                    let set: BTreeSet<_> = value.iter().cloned().collect();
                    ensure!(
                        !set.is_empty() && set.len() == value.len(),
                        "{}",
                        fabric_verilog_message_distinct()
                    );
                    if let Some(old) = &pins {
                        ensure!(
                            old.iter().cloned().collect::<BTreeSet<_>>() == set,
                            "conflicting reachability membership"
                        );
                    }
                    pins = Some(set.into_iter().collect());
                }
                (P::ProveCableFailures, ConstraintValue::Unsigned(value)) => {
                    ensure!(*value > 0, "cable failure budget must be positive");
                }
                (P::MaxHopCount, ConstraintValue::Unsigned(value)) => {
                    let value = u32::try_from(*value)
                        .context("max hop count exceeds graph distance range")?;
                    ensure!(value > 0, "max hop count must be positive");
                    cap = Some(cap.map_or(value, |old: u32| old.min(value)));
                }
                (P::MaxLatencyPs, ConstraintValue::Unsigned(value)) => {
                    ensure!(*value > 0, "max latency must be positive");
                }
                (
                    P::MaxLatencyPathSpreadPs | P::MaxLatencyPairSpreadPs,
                    ConstraintValue::Unsigned(_),
                ) => {}
                _ => anyhow::bail!("invalid typed reachability/hop clause"),
            }
        }
        let list = if composed {
            None
        } else {
            let pins = pins.context(MISSING_PINS_MESSAGE)?;
            Some(listed_members(cx, &pins, scope_path)?)
        };
        Ok((list, cap.unwrap_or(u32::MAX)))
    })();
    let (list, max) = result.with_context(|| format!("reachability domain {scope}: {origins}"))?;
    let body = match (p.decl, list) {
        (Some(d), Some(list)) => {
            // The terminals of a cell scope, relative to the block.
            let prefix = format!("{placement}/");
            let own = list
                .iter()
                .map(|m| {
                    if placement.is_empty() {
                        Ok(m.clone())
                    } else {
                        m.strip_prefix(&prefix)
                            .map(str::to_owned)
                            .with_context(|| format!("terminal {m} is outside {placement}"))
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            b.decls[d].len = own.len() as u128;
            b.decls[d].own = OwnMembers::from_paths(cx, b.decls[d].term, own, &mut b.own_axes)?;
            ClassBody::Decl(d)
        }
        (Some(d), None) => ClassBody::Decl(d),
        (None, Some(list)) => ClassBody::Listed(list),
        (None, None) => bail!("a domain of the root names no pins"),
    };
    let rank_tail: Chain = match (p.kind, p.decl) {
        (ObjectKind::Cell, Some(d)) => match b.decls[d].scope.as_deref() {
            Some(rel) => resolve_from(cx, b.decls[d].term, rel)?
                .map(|r| r.chain)
                .unwrap_or_default(),
            None => Vec::new(),
        },
        (ObjectKind::Domain, Some(d)) => match b.decls[d].placement_prefix.as_deref() {
            Some(prefix) => resolve_from(cx, b.decls[d].term, prefix)?
                .map(|r| r.chain)
                .unwrap_or_default(),
            None => Vec::new(),
        },
        (ObjectKind::Cell, None) => resolve(cx, &p.target)?.map(|r| r.chain).unwrap_or_default(),
        _ => Vec::new(),
    };
    Ok(DomainClass {
        kind: p.kind,
        body,
        count: pr::count(&p.context),
        context: p.context,
        first,
        first_key: domain_key.clone(),
        first_target: scope,
        rank_tail,
        bound: HopBound {
            scope: domain_key,
            max,
            origins,
            clauses,
        },
        root_clauses,
    })
}

// ---------------------------------------------------------------------------------------------
// Rows (4b.6-1b)

/// One `DomainDecls` row: the owning term, the local key and the payload.
#[derive(Debug, Clone, PartialEq)]
pub struct DomainRow {
    pub term: TermKey,
    pub key: String,
    pub value: serde_json::Value,
}

/// The key of the row of a domain of the root set.
pub fn listed_key(domain: &str) -> String {
    format!("listed:{domain}")
}

/// The key of the row of the terminals a clause on a cell scope of a block names.
pub fn scope_key(target: &str) -> String {
    format!("scope:{target}")
}

/// A context as the rows carry it: one `[parent term, first cell, end cell]` per hop.
fn context_json(context: &RunContext) -> serde_json::Value {
    serde_json::Value::Array(
        context
            .iter()
            .map(|h| serde_json::json!([h.parent.0, h.run.start, h.run.end]))
            .collect(),
    )
}

fn context_of_json(value: &serde_json::Value) -> Result<RunContext> {
    value
        .as_array()
        .context("a claim is not a list of hops")?
        .iter()
        .map(|hop| {
            let n = |i: usize| -> Result<u32> {
                u32::try_from(hop[i].as_u64().context("a hop holds a number")?)
                    .context("a hop number is too large")
            };
            Ok(Hop {
                parent: TermKey(n(0)?),
                run: CellRun {
                    start: n(1)?,
                    end: n(2)?,
                },
            })
        })
        .collect()
}

/// The number of domains a declaration row stands for: the placements of its claim contexts.
pub fn claims_in(row: &serde_json::Value) -> Result<u128> {
    row["claims"]
        .as_array()
        .context("a declaration row has no claims")?
        .iter()
        .map(|c| Ok(super::placement_runs::count(&context_of_json(c)?)))
        .sum()
}

/// The rows the domains are carried by: a row per declaration of a term (never per placement,
/// carrying the contexts of its claims) and a row of the root term per listed domain. Nothing
/// here lists a placement or a member.
pub fn domain_rows(cx: &BuildCx<'_>, set: &DomainSet) -> Result<Vec<DomainRow>> {
    use serde_json::json;
    let ids = cx.ids();
    let mut rows = Vec::new();
    for class in &set.classes {
        if let ClassBody::Listed(members) = &class.body {
            let clauses: Vec<_> = class
                .bound
                .clauses
                .iter()
                .map(serde_json::to_value)
                .collect::<std::result::Result<_, _>>()?;
            rows.push(DomainRow {
                term: ids.root(),
                key: listed_key(&class.bound.scope),
                value: json!({"key": class.bound.scope, "members": members, "clauses": clauses}),
            });
        }
    }
    for (at, decl) in set.decls.iter().enumerate() {
        let claims: Vec<_> = set
            .classes
            .iter()
            .filter(|c| c.body == ClassBody::Decl(at))
            .map(|c| context_json(&c.context))
            .collect();
        let includes: Vec<_> = decl
            .includes
            .iter()
            .map(|(relative, child)| json!([relative, set.decls[*child].name]))
            .collect();
        let clauses: Vec<_> = decl
            .clauses
            .iter()
            .filter(|c| decl.placement_prefix.is_none() || c.property != P::ProveCableFailures)
            .map(serde_json::to_value)
            .collect::<std::result::Result<_, _>>()?;
        let mut value = json!({
            "name": decl.name,
            "scope": decl.scope,
            "origin": decl.origin,
            "own": decl.own.ordered_paths(),
            "includes": includes,
            "claims": claims,
            "clauses": clauses,
        });
        if let Some(prefix) = &decl.placement_prefix {
            value["placement_prefix"] = json!(prefix);
        }
        rows.push(DomainRow {
            term: decl.term,
            key: match &decl.scope {
                Some(target) => scope_key(target),
                None => match &decl.placement_prefix {
                    Some(prefix) => format!("{prefix}:{}", decl.name),
                    None => decl.name.clone(),
                },
            },
            value,
        });
    }
    Ok(rows)
}

/// `required_reachability_domains`, derived from the `DomainDecls` rows of `model` alone: a claim is
/// an instance of a declaration at a placement of one of its contexts, its members are its own
/// terminals and those of the declarations it includes under the relative scope, sorted. It lists
/// every instance and member, so it is the oracle's tool and never a full-size one.
pub fn expand_domains(
    model: &fabric_model::normalized::Model,
    structure: &dyn Structure,
) -> Result<BTreeMap<String, Vec<String>>> {
    use fabric_model::normalized::Table;
    let label = |term: TermKey| {
        model
            .terms
            .get(&term)
            .map_or_else(|| format!("term {}", term.0), |t| t.label.clone())
    };
    let mut out = BTreeMap::new();
    let mut by_term: HashMap<(u32, &str), &serde_json::Value> = HashMap::new();
    for (row, value) in model
        .rows
        .iter()
        .filter(|(row, _)| row.table == Table::DomainDecls)
    {
        if row.key.starts_with("listed:") {
            let key = value["key"].as_str().context("a listed row has no key")?;
            let members = strings(&value["members"])
                .with_context(|| format!("domain row {}: members", row.key))?;
            ensure!(
                out.insert(key.to_owned(), members).is_none(),
                "domain row {}: the domain {key} is declared twice",
                row.key
            );
        } else if value["scope"].is_null() {
            by_term.insert((row.term.0, row.key.as_str()), value);
        }
    }
    let walk = Walk {
        structure,
        label: &label,
        by_term: &by_term,
        indexes: Default::default(),
    };
    let mut rows: Vec<(TermKey, &str, &serde_json::Value)> = model
        .rows
        .iter()
        .filter(|(row, _)| row.table == Table::DomainDecls && !row.key.starts_with("listed:"))
        .map(|(row, value)| (row.term, row.key.as_str(), value))
        .collect();
    rows.sort_by_key(|(term, key, _)| (term.0, *key));
    for (term, name, value) in rows {
        let here = |what: &str| format!("domain row {}/{name}: {what}", label(term));
        let mut relative = Vec::new();
        let scope = value["scope"].as_str();
        match scope {
            Some(_) => relative.extend(strings(&value["own"]).with_context(|| here("own"))?),
            None => walk
                .collect(term, name, 0, &mut relative)
                .with_context(|| here("members"))?,
        }
        relative.sort_by(|a, b| member_order(a, b));
        let claims = value["claims"]
            .as_array()
            .with_context(|| here("claims"))?
            .iter()
            .map(|c| context_of_json(c).with_context(|| here("claims")))
            .collect::<Result<Vec<_>>>()?;
        for context in claims {
            for instance in 0..super::placement_runs::count(&context) {
                let chain = super::placement_runs::chain_at(&context, instance);
                let placement = render_chain_in(structure, &chain);
                let members: Vec<String> = relative.iter().map(|m| join(&placement, m)).collect();
                ensure!(
                    relative.windows(2).all(|pair| pair[0] != pair[1]),
                    "{DUPLICATE_TERMINAL_MESSAGE}"
                );
                let decl_name = value
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(name);
                let placement_prefix = value
                    .get("placement_prefix")
                    .and_then(serde_json::Value::as_str);
                let key = match scope {
                    Some(target) => join(&placement, target),
                    None => named_domain_key(&format!(
                        "{}:{decl_name}",
                        match placement_prefix {
                            Some(prefix) => join(&placement, prefix),
                            None => placement.clone(),
                        }
                    )),
                };
                ensure!(
                    out.insert(key.clone(), members).is_none(),
                    "{}",
                    here(&format!("the domain {key} is declared twice"))
                );
            }
        }
    }
    Ok(out)
}

/// What [`expand_domains`] reads declarations through: the structure, the rows by term and name,
/// and the cell index of each term it resolved a scope in.
struct Walk<'a> {
    structure: &'a dyn Structure,
    label: &'a dyn Fn(TermKey) -> String,
    by_term: &'a HashMap<(u32, &'a str), &'a serde_json::Value>,
    indexes:
        std::cell::RefCell<HashMap<TermKey, std::sync::Arc<HashMap<String, super::LocalCell>>>>,
}

fn strings(value: &serde_json::Value) -> Result<Vec<String>> {
    value
        .as_array()
        .context("not a list")?
        .iter()
        .map(|v| v.as_str().map(str::to_owned).context("not a string"))
        .collect()
}

impl Walk<'_> {
    /// The members of declaration `name` of `term` relative to one placement of it, unsorted.
    fn collect(
        &self,
        term: TermKey,
        name: &str,
        depth: usize,
        out: &mut Vec<String>,
    ) -> Result<()> {
        ensure!(depth <= 256, "network domain inclusion is too deep");
        let value = self
            .by_term
            .get(&(term.0, name))
            .with_context(|| format!("{} has no declaration {name}", (self.label)(term)))?;
        out.extend(strings(&value["own"]).context("own terminals")?);
        for include in value["includes"].as_array().context("includes")? {
            let relative = include[0].as_str().context("an include has no scope")?;
            let child_name = include[1].as_str().context("an include has no name")?;
            let resolved = resolve_through(self.structure, term, relative, &mut |at| {
                let mut cache = self.indexes.borrow_mut();
                Ok(std::sync::Arc::clone(cache.entry(at).or_insert_with(
                    || std::sync::Arc::new(cell_index(self.structure, at)),
                )))
            })?
            .filter(|r| r.tail.is_empty() && !r.chain.is_empty())
            .with_context(|| format!("included scope {relative} is not a cell below it"))?;
            let child = term_in(self.structure, &resolved.chain);
            let mut below = Vec::new();
            self.collect(child, child_name, depth + 1, &mut below)
                .with_context(|| {
                    format!(
                        "includes {relative}:{child_name} (a declaration of {})",
                        (self.label)(child)
                    )
                })?;
            out.extend(below.into_iter().map(|m| join(relative, &m)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_cohorts_cover_disjoint_claims_of_the_effective_owner() {
        use fabric_model::normalized::{Cell, Model, RowKey, Table, Term};
        use serde_json::json;

        let [root, bank, owner, variant, unrelated] = [0, 1, 2, 3, 4].map(TermKey);
        let cell = |name: &str, child| Cell {
            name: name.into(),
            child,
            specification: None,
            original_module: String::new(),
            source: String::new(),
        };
        let claims = json!([[[0, 0, 1], [1, 0, 2]], [[0, 1, 2], [1, 0, 2]]]);
        let key = |term, name: &str| RowKey {
            term,
            table: Table::DomainDecls,
            key: name.into(),
        };
        let declaration = || json!({"own": ["p", "q"], "includes": [], "claims": claims});
        let model = Model {
            terms: [root, bank, owner, variant, unrelated]
                .into_iter()
                .map(|term| {
                    (
                        term,
                        Term {
                            label: term.0.to_string(),
                            variant_of: (term == variant).then_some(owner),
                            reason: None,
                        },
                    )
                })
                .collect(),
            placements: Vec::new(),
            placement_counts: [
                (root, 1),
                (bank, 2),
                (owner, 3),
                (variant, 1),
                (unrelated, 2),
            ]
            .into(),
            variant_contexts: [(variant, vec![1])].into(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: [
                (key(owner, "d"), declaration()),
                (key(owner, "e"), declaration()),
            ]
            .into(),
            cells: [
                (root, vec![cell("east", bank), cell("west", bank)]),
                (
                    bank,
                    vec![
                        cell("rack[0]", owner),
                        cell("rack[1]", owner),
                        cell("other", unrelated),
                    ],
                ),
            ]
            .into(),
            placement_overrides: Vec::new(),
            root,
            root_facts: BTreeMap::new(),
            present: [Table::DomainDecls].into(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        assert_eq!(
            closed_named_domain_cohorts(&model).unwrap(),
            Some(vec![(owner, vec![0, 2], 4), (owner, vec![1, 3], 4)])
        );

        let with_claims = |claims| {
            let mut changed = model.clone();
            changed.rows.get_mut(&key(owner, "d")).unwrap()["claims"] = claims;
            changed
        };
        let overlapping = with_claims(json!([[[0, 0, 1], [1, 0, 2]], [[0, 0, 1], [1, 0, 2]]]));
        let omitted = with_claims(json!([[[0, 0, 1], [1, 0, 2]]]));
        let wrong_owner = with_claims(json!([[[0, 0, 2], [1, 0, 1]], [[0, 0, 2], [1, 2, 3]]]));
        let mut changed_members = model.clone();
        changed_members.rows.insert(
            key(variant, "d"),
            json!({"own": ["p", "r"], "includes": [], "claims": []}),
        );
        for rejected in [overlapping, omitted, wrong_owner, changed_members] {
            assert_eq!(closed_named_domain_cohorts(&rejected).unwrap(), None);
        }
    }

    fn decl(own: &[&str], includes: Vec<(&str, usize)>, len: u128) -> Decl {
        Decl {
            term: TermKey(0),
            name: "d".into(),
            origin: String::new(),
            own: OwnMembers::from_test_paths(own),
            pin_clause: None,
            includes: includes
                .into_iter()
                .map(|(r, c)| (r.to_owned(), c))
                .collect(),
            len,
            interleaved: false,
            clauses: Vec::new(),
            chains: Vec::new(),
            scope: None,
            placement_prefix: None,
            authored_includes: Vec::new(),
            authored_chains: Vec::new(),
            lifted_from: None,
        }
    }

    /// `halls[2]` sorts before `halls[10]`: the position fold follows natural path order, so a run of
    /// generate cells is in index order.
    #[test]
    fn positions_follow_natural_path_order_of_the_scopes() {
        let leaf = |own: &[&str]| decl(own, Vec::new(), own.len() as u128);
        let decls = vec![
            leaf(&["a", "b"]),
            leaf(&["a"]),
            decl(&[], vec![("halls[2]", 0), ("halls[10]", 1)], 3),
        ];
        let set = ClaimSet {
            domains: vec![ComposedDomain {
                key: "k".into(),
                members: Members::Composed {
                    decl: 2,
                    prefix: String::new(),
                },
            }],
            bounds: Vec::new(),
            decls,
            ..Default::default()
        };
        let listed = set.members(0).unwrap();
        assert_eq!(listed, ["halls[2]/a", "halls[2]/b", "halls[10]/a"]);
        own::RENDERED_FOR_TEST.with(|n| n.set(0));
        for (i, m) in listed.iter().enumerate() {
            assert_eq!(set.position(0, m).unwrap(), Some(i as u128));
            assert_eq!(set.member_at(0, i as u128).unwrap(), *m);
        }
        assert_eq!(
            own::RENDERED_FOR_TEST.with(|n| n.get()),
            0,
            "point queries rendered own members"
        );
        assert_eq!(set.position(0, "halls[3]/a").unwrap(), None);
        assert_eq!(set.len(0), 3);
    }

    #[test]
    fn ranks_include_blocks_and_own_names_in_the_same_natural_order() {
        let decls = vec![
            decl(&["port[10]", "port[2]"], vec![], 2),
            decl(&["node", "node[12]", "z"], vec![("node", 0)], 5),
            decl(
                &["h[10]", "a", "h[3]/p", "z"],
                vec![("h[10]", 1), ("h[2]", 1)],
                14,
            ),
        ];
        let paths = expand_decl(&decls, 2, "").unwrap();
        assert_eq!(paths.len(), 14);
        own::RENDERED_FOR_TEST.with(|n| n.set(0));
        for (rank, path) in paths.iter().enumerate() {
            assert_eq!(
                position_in(&decls, 2, path).unwrap(),
                Some(rank as u128),
                "{path}"
            );
        }
        for path in [
            "h[2]",
            "h[2]/node/port[0]",
            "h[3]",
            "h[10]/node/other",
            "h[99]/z",
        ] {
            assert_eq!(position_in(&decls, 2, path).unwrap(), None, "{path}");
        }
        assert_eq!(own::RENDERED_FOR_TEST.with(|n| n.get()), 0);
    }

    #[test]
    fn expansion_merges_nested_scopes_and_rejects_duplicate_members() {
        let mut decls = vec![
            decl(&["r/z", "t[10]/p", "t[2]/p"], Vec::new(), 3),
            decl(&["a"], Vec::new(), 1),
            decl(&["s/r/m"], vec![("s/r", 1), ("s", 0)], 5),
        ];
        assert_eq!(
            expand_decl(&decls, 2, "owner[3]/sub").unwrap(),
            [
                "owner[3]/sub/s/r/a",
                "owner[3]/sub/s/r/m",
                "owner[3]/sub/s/r/z",
                "owner[3]/sub/s/t[2]/p",
                "owner[3]/sub/s/t[10]/p",
            ]
        );
        decls[1].own = OwnMembers::from_test_paths(&["z"]);
        assert_eq!(
            expand_decl(&decls, 2, "owner[3]/sub")
                .unwrap_err()
                .to_string(),
            DUPLICATE_TERMINAL_MESSAGE
        );
    }

    #[test]
    fn include_union_uses_the_authored_selector_path() {
        let decls = vec![
            decl(&["terminal"], Vec::new(), 1),
            decl(&[], vec![("rack[2]", 0)], 1),
            decl(&[], vec![("hall[10]", 1)], 1),
        ];
        let authored = HashMap::from([(0, vec!["pin[3]".to_string()])]);
        assert!(includes_pin(
            &decls,
            &authored,
            2,
            "hall[10]/rack[2]/pin[3]"
        ));
        assert!(!includes_pin(
            &decls,
            &authored,
            2,
            "hall[10]/rack[2]/other_alias"
        ));
        assert!(!includes_pin(
            &decls,
            &authored,
            2,
            "hall[1]/rack[2]/pin[3]"
        ));
        assert!(!includes_pin(
            &decls,
            &authored,
            2,
            "hall[10]/rack[20]/pin[3]"
        ));
    }

    #[test]
    fn interleaved_declarations_rank_and_select_without_listing() {
        let mut decls = vec![
            decl(&["node[10]/p", "node[2]/p", "z"], vec![], 3),
            decl(&["m"], vec![("r", 0)], 4),
            decl(
                &["a", "h[2]/r/node[3]/p", "h[10]", "z"],
                vec![("h[10]", 1), ("h[2]", 1)],
                12,
            ),
        ];
        decls[2].interleaved = true;
        let expected = expand_decl(&decls, 2, "").unwrap();
        assert_eq!(
            expected[3..6],
            ["h[2]/r/node[3]/p", "h[2]/r/node[10]/p", "h[2]/r/z"]
        );
        assert_eq!(expected.len(), 12);
        own::RENDERED_FOR_TEST.with(|n| n.set(0));
        for (rank, path) in expected.iter().enumerate() {
            assert_eq!(position_in(&decls, 2, path).unwrap(), Some(rank as u128));
            assert_eq!(rank::select(&decls, 2, rank as u128).unwrap(), *path);
        }
        assert_eq!(position_in(&decls, 2, "h[2]/r/node[4]/p").unwrap(), None);
        assert!(rank::select(&decls, 2, 12).is_err());
        assert_eq!(own::RENDERED_FOR_TEST.with(|n| n.get()), 0);

        decls[2].own = OwnMembers::from_test_paths(&["h[2]/r/node[2]/p"]);
        decls[2].len = 9;
        let duplicate = "h[2]/r/node[2]/p";
        assert_eq!(
            position_in(&decls, 2, duplicate).unwrap_err().to_string(),
            DUPLICATE_TERMINAL_MESSAGE
        );
        assert_eq!(
            rank::select(&decls, 2, 1).unwrap_err().to_string(),
            DUPLICATE_TERMINAL_MESSAGE
        );
    }
}

/// The pins a clause names directly and through the sets below its term.
pub(crate) fn set_pins(
    cx: &BuildCx<'_>,
    all_sets: &super::scoped::Sets,
    index: usize,
    pins: &[String],
    what: &str,
) -> Result<Vec<String>> {
    let mut all = pins.to_vec();
    let mut members = Vec::new();
    for set in &all_sets.clauses[index].values {
        all_sets.arena().members(&set.digest, &mut members);
    }
    for (chain, tail) in members {
        let tail = tail.with_context(|| format!("{what} names a set with a cell, not a pin"))?;
        let at_chain = render(cx, &chain);
        all.push(if at_chain.is_empty() {
            tail
        } else {
            join(&at_chain, &tail)
        });
    }
    Ok(all)
}

/// The constraint set of the root with the terminals of its named domains that the evaluator kept
/// as set clauses (a root-scope query answered over the channel) added as plain clauses: the
/// members of the sets are pins of the top block, written as the flat evaluation writes them.
fn root_with_set_terminals(
    cx: &BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
) -> Result<fabric_verilog::constraints::ConstraintSet> {
    let mut root = evaluated.root.clone();
    let all_sets = cx.get::<super::scoped::ScopedSets>(Whole)?;
    let mut added = false;
    for (index, clause) in evaluated.scoped.iter().enumerate() {
        let o = &clause.obligation;
        if o.kind != ObjectKind::Domain
            || o.property != P::ReachabilityTerminals
            || evaluated
                .scoped_domains
                .iter()
                .any(|d| d.term == clause.term && Some(d.domain.name.as_str()) == o.path().ok())
        {
            continue;
        }
        let target = o.path()?.to_owned();
        if !root.domains.contains_key(&target) {
            continue;
        }
        let ConstraintValue::PinReferences { pins } = &o.value else {
            bail!("RT_REACHABILITY_TERMINALS requires pins");
        };
        let pins = set_pins(
            cx,
            &all_sets,
            index,
            pins,
            &format!("RT_REACHABILITY_TERMINALS on {target}"),
        )?;
        let mut obligation = o.as_obligation()?;
        obligation.value = ConstraintValue::PinReferences { pins };
        root.obligations.push(obligation);
        added = true;
    }
    if added {
        root.obligations
            .sort_by(|a, b| (&a.target, a.kind, a.property).cmp(&(&b.target, b.kind, b.property)));
    }
    Ok(root)
}

mod source_order;
pub(super) use source_order::SourceDomainOrder;
mod shared_island;
pub use shared_island::SharedIsland;
