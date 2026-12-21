//! The whole-model validations of the flat lowering that the term model decides from its rows
//! (RT-ARCH-814 steps 5c-1 and 5c-2): `validate_cable_lengths`, `validate_conductor_facts` and
//! `validate_required_reachability_domains`. They run for
//! a design over the expansion budget, which has no flat model to validate; within the budget the
//! flat calls stay and the oracle (`tests/whole_model.rs`) holds the two to each other.
use super::constraints::{render_chain, resolve_from, Resolved, Whole};
use super::domains::{
    rank_cmp, reached, ClassBody, DomainSet, Domains, MemberAxes, MemberAxis, MemberContext,
    OwnMembers,
};
use super::ids::{Chain, LocalCell};
use super::placement_runs::{self as pr, Context as RunContext};
use super::power::first_path;
use super::BuildCx;
use anyhow::{bail, Context, Result};
use fabric_model::identifier_escape::escape;
use fabric_model::internal_graph::component_path;
use fabric_model::internal_topology::{ComponentKind, InternalTopologyInstance};
use fabric_model::normalized::{absolutize_str, Model, RowKey, Table, TermKey, REL};
use fabric_model::path_order::compare_paths;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// The length a row states: a length, an unknown-length reason, both or neither.
struct Stated {
    length: Option<u64>,
    unknown: Option<String>,
}

/// `None` for a row that never mentions a length (a `Cables` row, whose length is its type's).
fn stated(value: &Value) -> Option<Stated> {
    let (length, unknown) = (value.get("length_nm"), value.get("length_unknown"));
    if length.is_none() && unknown.is_none() {
        return None;
    }
    Some(Stated {
        length: length.and_then(Value::as_u64),
        unknown: unknown.and_then(Value::as_str).map(str::to_owned),
    })
}

/// The fault of a stated length, in the flat order: both forms, neither form (where a length is
/// required), zero, an unknown length without a reason.
fn length_fault(s: &Stated, required: bool) -> Option<&'static str> {
    match (s.length, &s.unknown) {
        (Some(_), Some(_)) => Some("both a length and an unknown-length reason"),
        (None, None) if required => Some("neither a length nor an unknown-length reason"),
        (Some(0), None) => Some("a zero length"),
        (None, Some(reason)) if reason.trim().is_empty() => {
            Some("an unknown length without a reason")
        }
        _ => None,
    }
}

/// The least path (natural path order, the order of the faults of both tracks) of a placement of `target`, by one
/// walk of the terms: the least path below a term is the least over its cells of the cell's name
/// and the least path below the child, memoized per term, never per placement.
pub(super) fn least_placement(cx: &BuildCx<'_>, target: TermKey) -> Option<String> {
    least_placement_by(cx, target, compare_paths)
}

pub(super) fn least_placement_by(
    cx: &BuildCx<'_>,
    target: TermKey,
    order: fn(&str, &str) -> std::cmp::Ordering,
) -> Option<String> {
    fn below(
        cx: &BuildCx<'_>,
        target: TermKey,
        term: TermKey,
        order: fn(&str, &str) -> std::cmp::Ordering,
        memo: &mut HashMap<TermKey, Option<String>>,
    ) -> Option<String> {
        if term == target {
            return Some(String::new());
        }
        if let Some(known) = memo.get(&term) {
            return known.clone();
        }
        let ids = cx.ids();
        let mut best: Option<String> = None;
        for index in 0..ids.block(term).cells.len() {
            let cell = super::LocalCell(index as u32);
            let Some(rest) = below(cx, target, ids.child(term, cell), order, memo) else {
                continue;
            };
            let name = ids.paths(term).render(cell);
            let path = if rest.is_empty() {
                name
            } else {
                join(&name, &rest)
            };
            if best.as_ref().is_none_or(|b| order(&path, b).is_lt()) {
                best = Some(path);
            }
        }
        memo.insert(term, best.clone());
        best
    }
    below(cx, target, cx.ids().root(), order, &mut HashMap::new())
}

pub(super) fn compare_cable_prefixes(left: &str, right: &str) -> std::cmp::Ordering {
    left.bytes()
        .chain(Some(b'/'))
        .cmp(right.bytes().chain(Some(b'/')))
}

/// The root net selectors that have members in one term, by selector index.
type NetSelections<'a> = Vec<(usize, &'a str)>;

/// The bytewise first placement of each distinct combination of net selections.
/// A subtree with the same residual selectors has the same hard requirements
/// on its closed cables, so a repeated subtree needs one witness per context.
fn first_selected_net_scopes<'a>(
    cx: &BuildCx<'_>,
    arena: &'a super::set_nodes::SetArena,
    selections: NetSelections<'a>,
) -> Vec<(TermKey, String, NetSelections<'a>)> {
    use std::collections::BTreeMap;
    let mut incoming = HashMap::from([(
        cx.ids().root(),
        BTreeMap::from([(selections, String::new())]),
    )]);
    let mut selected = Vec::new();
    for &term in cx.ids().levels().iter().rev().flatten() {
        for (at, prefix) in incoming.remove(&term).into_iter().flatten() {
            let mut own = Vec::new();
            let mut below = BTreeMap::<_, NetSelections<'_>>::new();
            for (group, digest) in at {
                let node = arena.node(digest);
                if !node.tails.is_empty() || !arena.wire_groups(digest).is_empty() {
                    own.push((group, digest));
                }
                for (cell, child_digest) in &node.edges {
                    below.entry(*cell).or_default().push((group, child_digest));
                }
            }
            for (cell, selectors) in below {
                let child = cx.ids().child(term, cell);
                let path = join(&prefix, &cx.ids().paths(term).render(cell));
                let first = incoming.entry(child).or_default().entry(selectors);
                match first {
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        if compare_cable_prefixes(&path, entry.get()).is_lt() {
                            entry.insert(path);
                        }
                    }
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(path);
                    }
                }
            }
            if !own.is_empty() {
                selected.push((term, prefix, own));
            }
        }
    }
    selected
}

/// The path of the first cable (in the flat order) that a faulty cable row states: a `CableTypes`
/// row (the term is the cable type) the least placement of the type; a `Cables` row (the key is
/// the local name of the cell) that cell below the least placement of the term.
fn cable_path(cx: &BuildCx<'_>, term: TermKey, table: Table, key: &str) -> Result<String> {
    if table == Table::CableTypes {
        return least_placement(cx, term).context("the cable type has no placement");
    }
    let at = if term == cx.ids().root() {
        String::new()
    } else {
        least_placement(cx, term).context("the term has no placement")?
    };
    Ok(join(&at, key))
}

/// The name the flat words give the first connection of a cable whose row states a bad length
/// (`ConnectionDef::canonical_cable_identity`): the cable's path when it carries one lane, else
/// the identity of the lane's ends. For a `CableTypes` row (key empty, the term is the cable type)
/// the cable is the first placement of the type; for a `Cables` row (the key is the cell's local
/// name, the term is the one that holds the cell) it is that cell at the first placement of the
/// term. One cable is expanded for the words, never a listing.
fn connection_name(
    cx: &BuildCx<'_>,
    model: &Model,
    term: TermKey,
    table: Table,
    key: &str,
) -> Result<String> {
    let path = cable_path(cx, term, table, key)?;
    let chain: Vec<super::LocalCell> = super::root_checks::find_chain(cx, &path)?
        .with_context(|| format!("no placement of the design is at {path}"))?
        .into_iter()
        .map(|(_, cell)| cell)
        .collect();
    let connections = super::routes::expand_cable_routes(model, cx, &[chain])?.connections;
    let first = connections
        .first()
        .with_context(|| format!("cable {path} has no connection"))?;
    Ok(first.canonical_cable_identity())
}

/// The cable lengths and the lengths of the internal links, from the rows.
///
/// **Lemma.** Every flat connection is either one cable's lane or a composed passive path
/// (`verilog_panels::compose_paths`). A cable lane has its cable's length, which `cable_length`
/// states as `Some(> 0)` or `None` with a non-empty reason, once per cable type. A composed path
/// has the sum of its segments when all are known, else `segment length unknown: <ids>`, never
/// empty. So when every cable row states exactly one of a positive length and a non-empty reason,
/// every connection passes `validate_length_presence` and `validate_cable_lengths`, and checking
/// the `CableTypes` and `Cables` rows decides the connections without composing one.
///
/// The internal links are the components of the `TopoInstances` rows: the flat check reads every
/// instance, and the words name `component_path(owner_path, id)` with the owner path of the first
/// placement of the term in cell order (the flat order of `internal_topology.instances`).
///
/// A cable row that fails is a corrupted model (`cable_length` refuses at build); it is named by
/// its term and key.
pub fn cable_lengths(cx: &BuildCx<'_>, model: &Model) -> Result<()> {
    // The failing cable rows (a few): per row its first fault. The flat check names the first
    // failing connection in the natural order (`compare_paths`) of the cables, presence faults of every internal
    // link and connection first, then zeros and blank reasons: so per pass the failing row whose
    // cable is first by path is the one reported.
    let mut faults: [Vec<(&'static str, TermKey, Table, &str)>; 2] = [Vec::new(), Vec::new()];
    for (RowKey { term, table, key }, value) in &model.rows {
        if !matches!(table, Table::CableTypes | Table::Cables) {
            continue;
        }
        let required = *table == Table::CableTypes;
        let words = match stated(value) {
            Some(s) => length_fault(&s, required),
            None if required => Some("neither a length nor an unknown-length reason"),
            None => None,
        };
        if let Some(words) = words {
            let zero = matches!(
                words,
                "a zero length" | "an unknown length without a reason"
            );
            faults[usize::from(zero)].push((words, *term, *table, key.as_str()));
        }
    }
    // The flat order: every internal link's presence, then its zero and reason.
    for zero_pass in [false, true] {
        for (RowKey { term, table, .. }, value) in &model.rows {
            if *table != Table::TopoInstances {
                continue;
            }
            let Some(components) = value
                .pointer("/topology/components")
                .and_then(Value::as_array)
            else {
                continue;
            };
            for component in components {
                let Some(s) =
                    stated(component).filter(|s| s.length.is_some() || s.unknown.is_some())
                else {
                    continue;
                };
                let link = || {
                    let owner = value
                        .get("owner_path")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let at = first_path(cx, *term).unwrap_or_default();
                    let id = component.get("id").and_then(Value::as_str).unwrap_or("");
                    component_path(&absolutize_str(owner, &at), id)
                };
                if !zero_pass {
                    if s.length.is_some() && s.unknown.is_some() {
                        bail!(
                            "internal link {} has both a length and an unknown-length reason",
                            link()
                        );
                    }
                    let kind: Option<ComponentKind> = component
                        .get("kind")
                        .and_then(|k| serde_json::from_value(k.clone()).ok());
                    if !matches!(
                        kind,
                        Some(ComponentKind::InternalLink | ComponentKind::SharedBus)
                    ) {
                        bail!("{} carries a length but is no internal link", link());
                    }
                } else if s.length == Some(0) {
                    bail!("internal link {} has a zero length", link());
                } else if s.unknown.as_deref().is_some_and(|r| r.trim().is_empty()) {
                    bail!(
                        "internal link {} has an unknown length without a reason",
                        link()
                    );
                }
            }
        }
        // The cable rows of this pass: the failing cable that is first by path.
        let mut first: Option<(String, &'static str, TermKey, Table, &str)> = None;
        for &(words, term, table, key) in &faults[usize::from(zero_pass)] {
            let path = cable_path(cx, term, table, key)?;
            if first
                .as_ref()
                .is_none_or(|f| compare_paths(&path, &f.0).is_lt())
            {
                first = Some((path, words, term, table, key));
            }
        }
        if let Some((_, words, term, table, key)) = first {
            let name = connection_name(cx, model, term, table, key)?;
            bail!("connection {name} has {words}");
        }
    }
    Ok(())
}

/// The conductor facts: the power network is consistent and the end faces are sorted without
/// repeats.
///
/// Power terminals are checked in each distinct wiring context. End faces are sorted
/// and deduplicated when routes are derived.
pub fn conductor_facts(cx: &BuildCx<'_>, model: &Model) -> Result<()> {
    if model.rows.keys().any(|key| key.table == Table::PowerParts) {
        super::power::validate_part_contexts(cx, model)?;
    }
    Ok(())
}

/// Prove that every use of an exported cable pin closes with one outside
/// physical peer. An open net at a term depends on its local wire point and
/// its parent cells. Placements with the same point share the rest of the proof.
fn cable_pin_closes_above(
    cx: &BuildCx<'_>,
    wrapper: TermKey,
    cable: &[LocalCell],
    pin: super::internal::LocalPin,
) -> Result<bool> {
    use super::{parts::Bound, scoped::ScopedParents};
    let parents = cx.get::<ScopedParents>(Whole)?;
    let bound_of = |term: TermKey| -> Result<
        Option<std::sync::Arc<fabric_verilog::specification::BoundSpecification>>,
    > {
        let bound = cx.get::<Bound>(term)?;
        Ok(bound.as_ref().clone())
    };
    Ok(super::constraint_validation::prove_cable_pin_incidence(
        cx,
        parents.as_slice(),
        wrapper,
        cable,
        pin,
        &bound_of,
    )?
    .is_some())
}

/// Check hard requirements on named scalar wires with one realized cable.
pub(super) fn fixed_cable_requirements(
    cx: &BuildCx<'_>,
    model: &Model,
    constraints: &fabric_verilog::constraints::Evaluated,
    objectives: &[String],
    admits_fixed_stock_rank: bool,
    scoped_request: Option<&str>,
    stock_assessments: &mut Vec<crate::verilog_constraints::PreferenceAssessment>,
    scoped_stock_ranks: &mut Option<crate::model_store::resolution_ranks::StockRanks>,
) -> Result<bool> {
    use super::{
        constraints::{resolve_from, term_of},
        internal::{LocalNet, LocalPin},
        parts::{bound_of, Bound},
        scoped::ScopedSets,
        set_nodes::NetExports,
        wiring::{climb_and_resolve_named_net, render_chain, terminal_net_closes_in, terms_along},
    };
    use crate::verilog_constraints::{CableModeConstraints, ConfiguredCable, NetworkContext};
    use fabric_verilog::{
        constraints::{
            ClauseTarget, ConstraintObligation, ConstraintProperty as P, ConstraintValue,
            ObjectKind, ScopedClause, ScopedObligation,
        },
        specification::ComponentKind,
    };
    use std::{
        borrow::Cow,
        collections::{BTreeMap, BTreeSet},
        sync::Arc,
    };

    enum Scope<'a> {
        Root,
        Block(&'a ScopedObligation),
        Selection {
            term: TermKey,
            prefix: Arc<str>,
            members: Option<String>,
        },
    }

    struct WireRequirement {
        prefix: Arc<str>,
        members: String,
        representative: ConstraintObligation,
    }

    #[derive(Default)]
    struct SelectionClauses<'a> {
        rules: Vec<ConstraintObligation>,
        by_id: HashMap<String, usize>,
        block_rules: Vec<&'a ScopedClause>,
    }

    // Installed stock: use fast `scoped_stock_ranks` path for single-scope uniform
    // named `Net` stock when admitted; otherwise validate everything through
    // `constraint_validation::validate_cable_stock` (supporting `Cable`-cell stock,
    // `PathSet` targets, multiple/coupled preferences, and `!uniform_wiring`).
    let stock_clause = |property| matches!(property, P::AllowedCableStock | P::PreferredCableStock);
    let mut scoped_stock = Vec::new();
    let mut ranked_scope = None;
    let mut fast_stock = true;
    for binding in &constraints.scoped {
        let clause = &binding.obligation;
        if !stock_clause(clause.property) {
            continue;
        }
        if clause.kind != ObjectKind::Net || binding.has_set() {
            fast_stock = false;
            continue;
        }
        let authored = (TermKey(binding.term), clause.as_obligation()?);
        if clause.property == P::AllowedCableStock {
            scoped_stock.push(authored);
        } else if !admits_fixed_stock_rank || ranked_scope.replace(authored).is_some() {
            fast_stock = false;
        }
    }
    if (!scoped_stock.is_empty() && !super::scoped::net_bindings::uniform_wiring(model))
        || constraints.root.obligations.iter().any(|clause| {
            (stock_clause(clause.property) && clause.kind != ObjectKind::Net)
                || (clause.property == P::PreferredCableStock
                    && (!admits_fixed_stock_rank || ranked_scope.is_some()))
        })
    {
        fast_stock = false;
    }
    let requirements = |property| {
        matches!(
            property,
            P::RequireRateBps | P::MinRateBps | P::RequireMode | P::MaxLengthMm | P::PreferredMode
        )
    };
    let root = cx.ids().root();
    let mut scoped_clauses: Vec<(Scope<'_>, Cow<'_, ConstraintObligation>)> = Vec::new();
    let mut root_set_clauses = Vec::new();
    let mut descendant_sets = BTreeMap::<super::set_nodes::RelSet, SelectionClauses<'_>>::new();
    let merge_origins = |prior: &mut ConstraintObligation, clause: ConstraintObligation| {
        prior.origins.extend(clause.origins);
        prior.origins.sort();
        prior.origins.dedup();
    };
    let add_selection = |group: &mut SelectionClauses<'_>, mut clause: ConstraintObligation| {
        // The group's target is the set. Merge equivalent authored clauses
        // before assigning a selected net's name to the obligation.
        clause.target.clear();
        let index = *group.by_id.entry(clause.id()).or_insert(group.rules.len());
        if index == group.rules.len() {
            group.rules.push(clause);
        } else {
            merge_origins(&mut group.rules[index], clause);
        }
    };
    for (index, scoped) in constraints
        .scoped
        .iter()
        .enumerate()
        .filter(|(_, clause)| requirements(clause.obligation.property))
    {
        anyhow::ensure!(
            scoped.value_sets.is_empty(),
            "cable requirement does not support value sets"
        );
        if !scoped.has_set() {
            scoped_clauses.push((
                Scope::Block(scoped),
                Cow::Owned(scoped.obligation.as_obligation()?),
            ));
            continue;
        }
        anyhow::ensure!(
            scoped.obligation.kind == ObjectKind::Net,
            "cable requirement set target must have net kind"
        );
        let sets = cx.get::<ScopedSets>(Whole)?;
        let Some(target) = sets.clauses[index].target.as_ref() else {
            continue;
        };
        let mut arena = sets.arena();
        let node = arena.node(&target.digest);
        anyhow::ensure!(!node.own, "cable requirement target set must name nets");
        let mut named = scoped.obligation.clone();
        if scoped.term != root.0 {
            let mut exports = NetExports::default();
            let mut net_of = |term, name: &str| {
                let point = super::constraints::selected_wire(cx, term, name)
                    .and_then(|wire| {
                        cx.design().nets.types[cx.ids().name(term)].class_of_wire(wire)
                    })
                    .map(|(net, offset)| (LocalNet(net), offset));
                Ok(point)
            };
            let (located_digest, relocated_ok) =
                match exports.relocate(&mut arena, cx, target, &mut net_of)? {
                    Some(rel) => (rel.digest, true),
                    None => (target.digest.clone(), false),
                };
            let uniform = super::scoped::net_bindings::uniform_wiring(model);
            let mut visited = std::collections::HashSet::new();
            let mut stack = vec![(located_digest, String::new())];
            while let Some((digest, pfx)) = stack.pop() {
                if uniform
                    && scoped.obligation.property != P::PreferredMode
                    && !visited.insert(digest.clone())
                {
                    continue;
                }
                let v = arena.view(&digest);
                for tail in &v.tails {
                    let rel = super::least::join(&pfx, tail);
                    named.target = ClauseTarget::Name(rel);
                    scoped_clauses.push((Scope::Block(scoped), Cow::Owned(named.as_obligation()?)));
                }
                for group in arena.wire_groups(&digest) {
                    let rel = super::least::join(&pfx, &group.first);
                    named.target = ClauseTarget::Name(rel);
                    scoped_clauses.push((Scope::Block(scoped), Cow::Owned(named.as_obligation()?)));
                }
                for (run, below) in &v.runs {
                    let child_term = model.cells_of(v.term)[run.start as usize].child;
                    let fold_run = uniform
                        && relocated_ok
                        && scoped.obligation.property != P::PreferredMode
                        && super::wiring::WireSource::exports(cx, child_term)?.is_empty();
                    if fold_run {
                        if let Some(c_name) = (run.start..run.end)
                            .map(|idx| model.cells_of(v.term)[idx as usize].name.clone())
                            .min_by(|a, b| {
                                compare_cable_prefixes(
                                    &super::least::join(&pfx, a),
                                    &super::least::join(&pfx, b),
                                )
                            })
                        {
                            stack.push((below.clone(), super::least::join(&pfx, &c_name)));
                        }
                    } else {
                        for idx in run.start..run.end {
                            let c_name = model.cells_of(v.term)[idx as usize].name.clone();
                            stack.push((below.clone(), super::least::join(&pfx, &c_name)));
                        }
                    }
                }
            }
            continue;
        }
        if !node.edges.is_empty() {
            if target.kind != ObjectKind::Net {
                bail!("cable requirement target set must have net kind");
            }
            named.target = ClauseTarget::Name(String::new());
            add_selection(
                descendant_sets.entry(target.clone()).or_default(),
                named.as_obligation()?,
            );
            continue;
        }
        // Root-local set members are the nets of one term body. No selected
        // net needs a placement walk to obtain its name.
        for tail in &node.tails {
            named.target = ClauseTarget::Name(tail.clone());
            root_set_clauses.push(named.as_obligation()?);
        }
    }
    let mut qualified_constraints = Cow::Borrowed(&constraints.root);
    if !descendant_sets.is_empty() {
        let sets = cx.get::<ScopedSets>(Whole)?;
        let mut arena = sets.arena();
        for (scope, clause) in scoped_clauses.drain(..) {
            let Scope::Block(scoped) = scope else {
                unreachable!("only block clauses are collected before selection projection");
            };
            let term = TermKey(scoped.term);
            anyhow::ensure!(
                clause.kind == ObjectKind::Net,
                "cable requirement requires a net target"
            );
            let selection = arena
                .term_net(cx.ids(), term, &clause.target)
                .with_context(|| format!("unknown target net {}", clause.target))?;
            descendant_sets
                .entry(selection)
                .or_default()
                .block_rules
                .push(&scoped.obligation);
        }
        // An explicitly named net is a singleton set. It must travel in the
        // same residual context so only its own placement gets the rule.
        for clause in qualified_constraints
            .to_mut()
            .obligations
            .extract_if(.., |clause| requirements(clause.property))
            .chain(root_set_clauses.drain(..))
        {
            anyhow::ensure!(
                clause.kind == ObjectKind::Net,
                "cable requirement requires a net target"
            );
            let selected = match resolve_from(cx, root, &clause.target)? {
                Some(at) => arena.named_net(term_of(cx.ids(), &at.chain), &at.chain, &at.tail),
                None => arena.named_net(root, &[], &clause.target),
            };
            add_selection(descendant_sets.entry(selected).or_default(), clause);
        }
        let groups: Vec<_> = descendant_sets.into_iter().collect();
        let mut exports = NetExports::default();
        let mut net_of = |term, name: &str| {
            let point = super::constraints::selected_wire(cx, term, name)
                .and_then(|wire| cx.design().nets.types[cx.ids().name(term)].class_of_wire(wire))
                .map(|(net, offset)| (LocalNet(net), offset));
            Ok(point)
        };
        let mut located = Vec::with_capacity(groups.len());
        for (set, clauses) in &groups {
            let set = if clauses.block_rules.is_empty() {
                exports
                    .relocate(&mut arena, cx, set, &mut net_of)?
                    .context("cannot relocate exported net selection")?
            } else {
                set.clone()
            };
            located.push(set);
        }
        let selectors = located
            .iter()
            .enumerate()
            .map(|(group, set)| (group, set.digest.as_str()))
            .collect();
        for (term, path, selected) in first_selected_net_scopes(cx, &arena, selectors) {
            let prefix: Arc<str> = Arc::from(path);
            let mut by_id = HashMap::new();
            let mut block_rules = Vec::<&ScopedClause>::new();
            for (group, digest) in selected {
                let clauses = &groups[group].1;
                block_rules.extend(&clauses.block_rules);
                for tail in &arena.node(digest).tails {
                    for rule in &clauses.rules {
                        let mut rule = rule.clone();
                        rule.target = tail.clone();
                        let index = *by_id.entry(rule.id()).or_insert(scoped_clauses.len());
                        if index == scoped_clauses.len() {
                            scoped_clauses.push((
                                Scope::Selection {
                                    term,
                                    prefix: prefix.clone(),
                                    members: None,
                                },
                                Cow::Owned(rule),
                            ));
                        } else {
                            merge_origins(scoped_clauses[index].1.to_mut(), rule);
                        }
                    }
                }
                for closure in arena.wire_groups(digest) {
                    for rule in &clauses.rules {
                        let mut rule = rule.clone();
                        rule.target = closure.first.clone();
                        scoped_clauses.push((
                            Scope::Selection {
                                term,
                                prefix: prefix.clone(),
                                members: Some(closure.members.clone()),
                            },
                            Cow::Owned(rule),
                        ));
                    }
                }
            }
            // The flat evaluator applies authored block clauses after the root
            // clauses. Keep their placement-scoped identity and source lines.
            for rule in block_rules {
                let mut placed = crate::constraint_blocks::placed_obligation(rule, &prefix)?;
                placed.target = rule.path()?.to_owned();
                scoped_clauses.push((
                    Scope::Selection {
                        term,
                        prefix: prefix.clone(),
                        members: None,
                    },
                    Cow::Owned(placed),
                ));
            }
        }
    }
    if !root_set_clauses.is_empty() {
        let root = &mut qualified_constraints.to_mut().obligations;
        let mut existing: HashMap<String, usize> = HashMap::new();
        for (index, clause) in root
            .iter()
            .enumerate()
            .filter(|(_, o)| requirements(o.property))
        {
            existing.entry(clause.id()).or_insert(index);
        }
        for clause in root_set_clauses {
            match existing.entry(clause.id()) {
                std::collections::hash_map::Entry::Occupied(entry) => {
                    merge_origins(&mut root[*entry.get()], clause);
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(root.len());
                    root.push(clause);
                }
            }
        }
    }
    let parents = cx.get::<super::scoped::ScopedParents>(Whole)?;
    let clauses = qualified_constraints
        .obligations
        .iter()
        .filter(|clause| requirements(clause.property))
        .map(|clause| (Scope::Root, Cow::Borrowed(clause)))
        .chain(scoped_clauses);
    let mut first_scopes = HashMap::new();
    let mut rules_by_suffix =
        BTreeMap::<TermKey, BTreeMap<Vec<_>, Vec<(usize, Vec<LocalCell>)>>>::new();
    let mut block_rules = Vec::new();
    let mut placed_clauses = Vec::new();
    let mut wire_requirements = BTreeMap::<String, Vec<WireRequirement>>::new();
    let mut network = NetworkContext::default();
    let mut by_cable = BTreeMap::new();
    for (scope, clause) in clauses {
        match (clause.property, clause.kind, &clause.value) {
            (P::MaxLengthMm, ObjectKind::Net, ConstraintValue::Unsigned(maximum))
                if fabric_model::Length::from_mm(*maximum).is_some() => {}
            (P::RequireRateBps | P::MinRateBps, ObjectKind::Net, ConstraintValue::Unsigned(_))
            | (P::RequireMode, ObjectKind::Net, ConstraintValue::Text(_)) => {}
            (P::PreferredMode, ObjectKind::Net, ConstraintValue::Alternatives(_)) => continue,
            _ => bail!("invalid cable requirement clause on {}", clause.target),
        }
        let start = match &scope {
            Scope::Root => root,
            Scope::Block(scoped) => TermKey(scoped.term),
            Scope::Selection { term, .. } => *term,
        };
        if model.placement_counts.get(&start).copied().unwrap_or(0) == 0 {
            continue;
        }
        let at = resolve_from(cx, start, &clause.target)?;
        let (chain, term, net) = match &at {
            Some(at) => (
                at.chain.iter().map(|&(_, cell)| cell).collect::<Vec<_>>(),
                term_of(cx.ids(), &at.chain),
                at.tail.as_str(),
            ),
            None => (Vec::new(), start, clause.target.as_str()),
        };
        let module = cx.ids().name(term);
        let pinned_chain: Vec<(TermKey, LocalCell)> = match &scope {
            Scope::Selection { prefix, .. } if !prefix.is_empty() => {
                resolve_from(cx, root, prefix)?
                    .map(|at| at.chain)
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let has_pinned = matches!(&scope, Scope::Selection { .. });
        let resolve_exported_cables = |local_net: LocalNet,
                                       offset: u64,
                                       leaves: &mut BTreeSet<(
            TermKey,
            Vec<LocalCell>,
            Vec<LocalCell>,
        )>|
         -> Result<()> {
            let ends = climb_and_resolve_named_net(cx, start, &chain, local_net, offset)?;
            for e in ends.into_iter().filter(|e| e.kind == ComponentKind::Cable) {
                leaves.insert((start, e.leaf.chain, Vec::new()));
            }
            if start != root {
                if let Some((exp_net, exp_off)) =
                    super::wiring::named_net_export_in(cx, start, &chain, local_net, offset)?
                {
                    let mut open = vec![(
                        start,
                        exp_net,
                        exp_off,
                        Vec::<LocalCell>::new(),
                        has_pinned.then_some(pinned_chain.len()),
                    )];
                    let mut seen = HashSet::from([(start, exp_net, exp_off)]);
                    while let Some((t, n, off, author_rel, pin_pos)) = open.pop() {
                        let pinned_step = pin_pos.and_then(|pos| {
                            pos.checked_sub(1)
                                .and_then(|idx| pinned_chain.get(idx).copied())
                        });
                        for (parent, cells) in parents.get(t.0 as usize).into_iter().flatten() {
                            for &cell in cells {
                                if let Some((pin_p, pin_c)) = pinned_step {
                                    if *parent != pin_p || cell != pin_c {
                                        continue;
                                    }
                                }
                                if let Some((above, bit)) =
                                    super::wiring::WireSource::named_net_above(
                                        cx, *parent, cell, n, off,
                                    )?
                                {
                                    if !seen.insert((*parent, above, bit)) {
                                        continue;
                                    }
                                    let mut next_rel = Vec::with_capacity(1 + author_rel.len());
                                    next_rel.push(cell);
                                    next_rel.extend_from_slice(&author_rel);
                                    let p_ends =
                                        climb_and_resolve_named_net(cx, *parent, &[], above, bit)?;
                                    for e in p_ends
                                        .into_iter()
                                        .filter(|e| e.kind == ComponentKind::Cable)
                                    {
                                        if !e.leaf.chain.starts_with(&next_rel) {
                                            leaves.insert((
                                                *parent,
                                                e.leaf.chain,
                                                next_rel.clone(),
                                            ));
                                        }
                                    }
                                    if *parent != root
                                        && super::wiring::WireSource::named_net_has_exit(
                                            cx, *parent, above, bit,
                                        )?
                                    {
                                        open.push((
                                            *parent,
                                            above,
                                            bit,
                                            next_rel,
                                            pin_pos.map(|p| p.saturating_sub(1)),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        };
        let paths = if let Some(wire) = super::constraints::selected_wire(cx, term, net) {
            let Some((class, offset)) = cx.design().nets.types[module].class_of_wire(wire) else {
                return Err(crate::verilog_constraints::ConstraintRejection::new(
                    "net has no realized physical cable; cannot enforce network requirement"
                        .to_owned(),
                )
                .into());
            };
            let mut leaves = BTreeSet::new();
            resolve_exported_cables(LocalNet(class), offset, &mut leaves)?;
            if leaves.is_empty() {
                return Err(crate::verilog_constraints::ConstraintRejection::new(
                    "net has no realized physical cable; cannot enforce network requirement"
                        .to_owned(),
                )
                .into());
            }
            leaves
        } else {
            let mut leaves = BTreeSet::new();
            if let Some(closed_leaves) =
                super::passive_requirements::closed_bus_cables(cx, start, &clause.target)?
            {
                for leaf in closed_leaves {
                    leaves.insert((start, leaf, Vec::new()));
                }
            } else if !net.contains('[') {
                if let Some((_, bus)) =
                    cx.design().modules[module].netnames.iter().find(|(id, n)| {
                        fabric_model::identifier_escape::escape(id) == net && n.bits.len() > 1
                    })
                {
                    for bit in bus.bits.iter() {
                        if let fabric_verilog::elaborate::Bit::Wire(wire) = bit {
                            if let Some((class, offset)) =
                                cx.design().nets.types[module].class_of_wire(wire)
                            {
                                resolve_exported_cables(LocalNet(class), offset, &mut leaves)?;
                            }
                        }
                    }
                }
            }
            if leaves.is_empty() {
                return Err(crate::verilog_constraints::ConstraintRejection::new(
                    "net has no realized physical cable; cannot enforce network requirement"
                        .to_owned(),
                )
                .into());
            }
            leaves
        };
        let block_index = block_rules.len();
        if let Scope::Block(scoped) = &scope {
            block_rules.push((&scoped.obligation, BTreeMap::<String, Vec<&String>>::new()));
        }
        for (ordinal, (base_term, path, author_rel)) in paths.iter().enumerate() {
            let base_term = *base_term;
            let terms = terms_along(cx, base_term, path);
            let [.., _, term] = terms.as_slice() else {
                bail!("cable path has no enclosing term");
            };
            let bound = cx.get::<Bound>(*term)?;
            let Some(bound) = bound_of(&bound) else {
                bail!("cable term has no physical specification");
            };
            let selected = cx.required_cable_mode(*term);
            let mut modes = crate::verilog::cable_terminal_modes(bound)
                .filter(|(id, _)| selected.is_none_or(|mode| mode == id.as_str()));
            let mode = modes.next().filter(|_| modes.next().is_none());
            let relative_name = render_chain(cx, base_term, path);
            let harness_choice = crate::verilog_harness::is_harness(bound)
                && crate::verilog::cable_terminal_modes(bound).take(2).count() == 2;
            let bound_lookup = |t: TermKey| -> Result<
                Option<Arc<fabric_verilog::specification::BoundSpecification>>,
            > {
                let held = cx.get::<Bound>(t)?;
                Ok(held.as_ref().clone())
            };
            let candidates = if harness_choice || mode.is_none() {
                let mut candidates = if let Some(closed) =
                    super::passive_requirements::closed_cable_modes(
                        cx,
                        base_term,
                        path,
                        &relative_name,
                    )? {
                    closed
                } else if let Some(cand) = super::constraint_validation::cable_candidates_for_scope(
                    cx,
                    parents.as_slice(),
                    base_term,
                    path,
                    &relative_name,
                    &bound_lookup,
                )? {
                    cand
                } else {
                    return Err(
                        crate::verilog_constraints::ConstraintRejection::new(format!(
                            "cable {relative_name} does not close with compatible mated endpoints"
                        ))
                        .into(),
                    );
                };
                if let Some(sel) = selected {
                    candidates.retain(|c| c.mode == sel);
                }
                candidates
            } else {
                Vec::new()
            };
            if !matches!(scope, Scope::Root) && base_term != root {
                for pin in 0..bound.specification.terminals.len() {
                    let pin = LocalPin(u32::try_from(pin)?);
                    if !terminal_net_closes_in(cx, base_term, path, pin)? {
                        anyhow::ensure!(
                            cable_pin_closes_above(cx, base_term, path, pin)?,
                            "exported cable pin at {} fails to close with a physical peer",
                            relative_name
                        );
                    }
                }
            }
            let name = match &scope {
                Scope::Selection {
                    prefix, members, ..
                } => {
                    let base_pfx_owned;
                    let base_pfx = if base_term == start {
                        prefix.as_ref()
                    } else if base_term == root {
                        ""
                    } else {
                        let base_len = pinned_chain.len().saturating_sub(author_rel.len());
                        let base_cells: Vec<LocalCell> =
                            pinned_chain[..base_len].iter().map(|&(_, c)| c).collect();
                        base_pfx_owned = render_chain(cx, root, &base_cells);
                        base_pfx_owned.as_str()
                    };
                    let name = join(base_pfx, &relative_name);
                    let mut placed = clause.as_ref().clone();
                    placed.target = join(&prefix, &placed.target);
                    network
                        .net_cables
                        .entry(placed.target.clone())
                        .or_default()
                        .insert(name.clone());
                    if let Some(members) = members {
                        wire_requirements
                            .entry(name.clone())
                            .or_default()
                            .push(WireRequirement {
                                prefix: prefix.clone(),
                                members: members.clone(),
                                representative: placed,
                            });
                    } else if ordinal == 0 {
                        placed_clauses.push(placed);
                    }
                    name
                }
                Scope::Block(_) => {
                    // Flat validates cables in bytewise component order. Materialize
                    // one canonical name per declaring term to keep its first fault.
                    let prefix = if base_term == root {
                        ""
                    } else {
                        first_scopes
                            .entry(base_term)
                            .or_insert_with(|| {
                                least_placement_by(cx, base_term, compare_cable_prefixes)
                            })
                            .as_deref()
                            .context("scoped block has no placement")?
                    };
                    rules_by_suffix
                        .entry(base_term)
                        .or_default()
                        .entry(path.clone())
                        .or_default()
                        .push((block_index, author_rel.clone()));
                    join(prefix, &relative_name)
                }
                Scope::Root => {
                    network
                        .net_cables
                        .entry(clause.target.clone())
                        .or_default()
                        .insert(relative_name.clone());
                    relative_name
                }
            };
            let (length, reason) = crate::verilog_cable_rows::cable_length(&name, bound)?;
            if let Some(reason) = reason {
                network.length_unknown.insert(name.clone(), reason);
            }
            let candidates = if let Some((mode, facts)) = mode.filter(|_| !harness_choice) {
                vec![ConfiguredCable {
                    mode: mode.clone(),
                    rate_bps: facts.rate_bps,
                    length_nm: length.map(fabric_model::Length::nm),
                }]
            } else {
                candidates
            };
            by_cable.insert(name, (candidates, harness_choice, selected));
        }
    }
    // On a concrete cable, every applicable block rule names a suffix of
    // its placement chain. The longest suffix determines all shorter ones.
    // A first placement of each rule and every explicit root cable therefore
    // cover the first possible hard failure: additional hard rules can
    // only remove feasible choices. Resolve each such witness once, then
    // apply its matching rules in their original authored order.
    if !block_rules.is_empty() {
        for cable in by_cable.keys() {
            let at = resolve_from(cx, root, cable)?
                .with_context(|| format!("missing resolved cable path {cable}"))?;
            anyhow::ensure!(
                at.tail.is_empty(),
                "cable path {cable} has unresolved tail {}",
                at.tail
            );
            let cells: Vec<_> = at.chain.iter().map(|&(_, cell)| cell).collect();
            for (depth, (owner, _)) in at.chain.iter().enumerate() {
                let Some(rules) = rules_by_suffix
                    .get(owner)
                    .and_then(|paths| paths.get(&cells[depth..]))
                else {
                    continue;
                };
                let base_prefix = render_chain(cx, root, &cells[..depth]);
                for &(index, ref author_rel) in rules {
                    let author_prefix = if author_rel.is_empty() {
                        base_prefix.clone()
                    } else {
                        join(&base_prefix, &render_chain(cx, *owner, author_rel))
                    };
                    block_rules[index]
                        .1
                        .entry(author_prefix)
                        .or_default()
                        .push(cable);
                }
            }
        }
    }
    for (rule, witnesses) in block_rules {
        for (prefix, cables) in witnesses {
            let placed = crate::constraint_blocks::placed_obligation(rule, &prefix)?;
            network
                .net_cables
                .entry(placed.target.clone())
                .or_default()
                .extend(cables.into_iter().cloned());
            placed_clauses.push(placed);
        }
    }
    if !placed_clauses.is_empty() {
        // These hard properties are cumulative. Keep root clauses first as the
        // flat expansion does, including equal properties with different origins.
        qualified_constraints
            .to_mut()
            .obligations
            .extend(placed_clauses);
    }
    let mut compact = Cow::Borrowed(qualified_constraints.as_ref());
    if !wire_requirements.is_empty() {
        compact.to_mut().obligations.extend(
            wire_requirements
                .values()
                .flatten()
                .map(|rule| rule.representative.clone()),
        );
    }
    let selector = CableModeConstraints::new(&compact, objectives);
    for (name, (candidates, _harness_choice, selected)) in &by_cable {
        let configuration = match selector.select(name, candidates, &network) {
            Err(error) if wire_requirements.contains_key(name) => {
                // Aliases on the same wire add identical hard tests. Recover
                // their distinct authored IDs and origins only for a failure
                // on this cable, where the diagnostic names those clauses.
                let sets = cx.get::<ScopedSets>(Whole)?;
                let arena = sets.arena();
                let mut exact = qualified_constraints.as_ref().clone();
                let mut nets = network.net_cables.clone();
                let mut indices: HashMap<_, _> = exact
                    .obligations
                    .iter()
                    .enumerate()
                    .map(|(index, clause)| (clause.id(), index))
                    .collect();
                for rule in &wire_requirements[name] {
                    let mut aliases = Vec::new();
                    arena.members(&rule.members, &mut aliases);
                    for (chain, tail) in aliases {
                        let tail = tail.context("a grouped wire member has no net name")?;
                        let relative = super::constraints::render_chain(cx.ids(), &chain);
                        let target = join(&join(&rule.prefix, &relative), &tail);
                        let mut clause = rule.representative.clone();
                        clause.target = target.clone();
                        nets.entry(target).or_default().insert(name.clone());
                        let index = *indices
                            .entry(clause.id())
                            .or_insert(exact.obligations.len());
                        if index == exact.obligations.len() {
                            exact.obligations.push(clause);
                        } else {
                            merge_origins(&mut exact.obligations[index], clause);
                        }
                    }
                }
                // The independent evaluator orders these clauses by target.
                exact.obligations.sort_by(|a, b| {
                    (&a.target, a.kind, a.property).cmp(&(&b.target, b.kind, b.property))
                });
                match CableModeConstraints::new(&exact, objectives).select_with(
                    name,
                    candidates,
                    &nets,
                    network.length_unknown.get(name).map(String::as_str),
                ) {
                    Err(error) => return Err(error),
                    Ok(_) => {
                        return Err(error)
                            .context("grouped cable requirements differ from their named members")
                    }
                }
            }
            result => result?,
        };
        // The hard clauses on all addressed legs must jointly select the
        // mode realized by this assembly's specialized cable term.
        if let Some(sel) = selected {
            if *sel != configuration.mode {
                return Err(
                    crate::verilog_constraints::ConstraintRejection::new(format!(
                        "cable {name} selected mode {sel} disagrees with required mode {}",
                        configuration.mode
                    ))
                    .into(),
                );
            }
        }
    }
    let mut installed = |name: &str| {
        let Some(ends) = super::passive_requirements::selected_named_net_ends(cx, root, name)?
        else {
            return Ok(None);
        };
        let mut stocks = BTreeMap::new();
        for end in ends
            .into_iter()
            .filter(|end| end.kind == ComponentKind::Cable)
        {
            let terms = terms_along(cx, root, &end.leaf.chain);
            let [.., term] = terms.as_slice() else {
                return Ok(None);
            };
            let held = cx.get::<Bound>(*term)?;
            let Some(held) = bound_of(&held) else {
                return Ok(None);
            };
            stocks.insert(
                render_chain(cx, root, &end.leaf.chain),
                held.specification.id.clone(),
            );
        }
        Ok((!stocks.is_empty()).then_some(stocks))
    };
    let mut wire = |term, name: &str| {
        Ok(super::constraints::selected_wire(cx, term, name)
            .and_then(|wire| cx.design().nets.types[cx.ids().name(term)].class_of_wire(wire))
            .map(|(net, offset)| (LocalNet(net), offset)))
    };
    let mut specification = |term| {
        let held = cx.get::<Bound>(term)?;
        let bound = bound_of(&held).context("installed cable has no specification")?;
        Ok(bound.specification.id.clone())
    };
    if fast_stock {
        let hard_stock = if scoped_stock.is_empty() {
            crate::verilog_constraints::check_installed_stock(&constraints.root, &mut installed)?
        } else {
            super::scoped::net_bindings::installed_stock::check(
                cx,
                model,
                &constraints.root,
                &scoped_stock,
                &mut wire,
                &mut specification,
            )?
        };
        if !hard_stock {
            anyhow::bail!("installed cable stock check failed");
        }
        if let Some(rule) = ranked_scope {
            use super::scoped::net_bindings::installed_stock::ranked;
            if let Some(request) = scoped_request {
                let assessment = ranked::one_request_assessment(
                    cx,
                    model,
                    &rule,
                    request,
                    &mut wire,
                    &mut specification,
                )?
                .context("missing scoped installed cable stock assessment")?;
                stock_assessments.push(assessment);
            } else {
                let ranks = ranked::rank(cx, model, &rule, &mut wire, &mut specification)?
                    .context("missing scoped installed cable stock ranks")?;
                *scoped_stock_ranks = Some(ranks);
            }
        }
        let assessments = crate::verilog_constraints::assess_installed_stock_preferences(
            &constraints.root,
            installed,
        )?
        .context("installed cable stock preference target has no realized cables")?;
        stock_assessments.extend(assessments);
    } else {
        let stock_clauses =
            super::constraint_validation::AuthoredStockClause::from_evaluated(model, constraints);
        let bound_lookup = |mut term: TermKey| -> Result<
            Option<Arc<fabric_verilog::specification::BoundSpecification>>,
        > {
            while let Some(base) = model.terms.get(&term).and_then(|t| t.variant_of) {
                term = base;
            }
            let held = cx.get::<Bound>(term)?;
            Ok(held.as_ref().clone())
        };
        let is_link_request = |_author: TermKey, abs_target: &str| -> Result<bool> {
            if scoped_request.is_some_and(|r| r == abs_target) {
                return Ok(true);
            }
            let Some((leaf_term, chain, tail)) =
                super::constraint_validation::resolve_model_chain(model, model.root, abs_target)
            else {
                return Ok(false);
            };
            if !tail.is_empty() {
                return Ok(false);
            }
            let mut base = leaf_term;
            while let Some(orig) = model.terms.get(&base).and_then(|t| t.variant_of) {
                base = orig;
            }
            let label = &model.terms[&base].label;
            let is_realized_attr = cx.design().modules.get(label).is_some_and(|m| {
                m.attributes
                    .contains_key(super::specialize::REALIZED_ATTRIBUTE)
            });
            let is_stock_label = chain.last().is_some_and(|&(owner, cell)| {
                let orig_mod = &model.cells_of(owner)[cell.index()].original_module;
                label != orig_mod && label.contains("@#cable_stock=")
            });
            Ok(is_realized_attr || is_stock_label)
        };
        let design_inv = super::scoped::block_inventory(cx.design())?;
        let nets_by_label: HashMap<&str, &Vec<fabric_verilog::constraints::BlockBus>> = design_inv
            .terms
            .iter()
            .map(|t| (t.label.as_str(), &t.nets))
            .collect();
        let (mut net_blocks, net_cells) = super::set_nodes::saved_cell_inventory(model)?;
        for (idx, term_obj) in net_blocks.terms.iter_mut().enumerate() {
            let mut base = TermKey(u32::try_from(idx)?);
            while let Some(orig) = model.terms.get(&base).and_then(|t| t.variant_of) {
                base = orig;
            }
            let label = model.terms[&base].label.as_str();
            if let Some(nets) = nets_by_label.get(label) {
                term_obj.nets = (*nets).clone();
            }
        }
        let assessments = super::constraint_validation::validate_cable_stock(
            cx,
            model,
            &stock_clauses,
            objectives,
            &mut wire,
            &bound_lookup,
            &is_link_request,
            Some((&net_blocks, &net_cells, u64::MAX)),
            true,
        )?;
        stock_assessments.extend(assessments);
    }
    Ok(true)
}

// ---------------------------------------------------------------------------------------------
// Required reachability domains (step 5c-2)

/// What the rows of one term say about terminals, as strings in the row frame (`REL` + the path
/// below the term's placement, or the plain path for the root term).
#[derive(Default)]
struct PartTerminals {
    /// The ports of computers (not NVLink): the NIC terminals.
    nic: HashSet<String>,
    /// The same, in the order of the rows (the order of the flat `nic_port_paths`).
    nic_order: Vec<String>,
    /// The ports of every computer and switch.
    device: HashSet<String>,
    /// The port vertices of ordinary switches.
    switch: HashSet<String>,
    /// Link endpoints. A true flag marks a private device component terminal which is
    /// suppressed if a device port already represents it (`FabricDef::internal_graph`).
    /// A logical link names the port itself, so that endpoint is unconditional.
    ends: HashMap<String, bool>,
}

fn row_paths<'a>(value: &'a Value, field: &str) -> impl Iterator<Item = &'a str> {
    value
        .get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|port| port.get("path").and_then(Value::as_str))
}

/// Keep the row map's owner order and seek past the other tables of each term.
fn terminal_inventory_rows(model: &Model) -> impl Iterator<Item = (TermKey, Table, &Value)> {
    let first = model.rows.first_key_value().map(|(key, _)| key.term);
    let owners = std::iter::successors(first, |owner| {
        let next = RowKey {
            term: TermKey(owner.0.checked_add(1)?),
            table: Table::ALL[0],
            key: String::new(),
        };
        model.rows.range(next..).next().map(|(key, _)| key.term)
    });
    owners.flat_map(move |term| {
        [
            Table::Switches,
            Table::Computes,
            Table::TopoInstances,
            Table::TopoLogicalLinks,
        ]
        .into_iter()
        .flat_map(move |table| {
            model
                .rows_of(term, table)
                .map(move |(_, row)| (term, table, row))
        })
    })
}

/// Terminal facts for devices, internal topologies and logical link owners.
fn part_terminals(
    model: &Model,
    visited_rows: &mut usize,
) -> Result<HashMap<TermKey, PartTerminals>> {
    let mut parts: HashMap<TermKey, PartTerminals> = HashMap::new();
    for (term, table, value) in terminal_inventory_rows(model) {
        *visited_rows += 1;
        match table {
            Table::Computes => {
                let part = parts.entry(term).or_default();
                for path in row_paths(value, "ports") {
                    if part.nic.insert(path.to_owned()) {
                        part.nic_order.push(path.to_owned());
                    }
                    part.device.insert(path.to_owned());
                }
                for path in row_paths(value, "nvlink_ports") {
                    part.device.insert(path.to_owned());
                }
            }
            Table::Switches => {
                let part = parts.entry(term).or_default();
                for path in row_paths(value, "ports") {
                    part.switch.insert(path.to_owned());
                    part.device.insert(path.to_owned());
                }
            }
            Table::TopoLogicalLinks => {
                let part = parts.entry(term).or_default();
                for field in ["from_port", "to_port"] {
                    let port = value[field]
                        .as_str()
                        .context("missing logical link endpoint")?;
                    part.ends.insert(port.to_owned(), false);
                }
            }
            Table::TopoInstances => {
                let instance: InternalTopologyInstance = serde_json::from_value(value.clone())
                    .context("a TopoInstances row is no topology instance")?;
                let bound: HashSet<(&str, &str)> = instance
                    .bindings
                    .iter()
                    .filter_map(|b| {
                        Some((b.endpoint.component.as_str(), b.endpoint.port.as_deref()?))
                    })
                    .collect();
                let part = parts.entry(term).or_default();
                let topology = &*instance.topology;
                let ends = topology
                    .links
                    .iter()
                    .flat_map(|link| [&link.from, &link.to])
                    .chain(&instance.fabric_terminals);
                for end in ends {
                    let Some(port) = end.port.as_deref() else {
                        continue;
                    };
                    if bound.contains(&(end.component.as_str(), port)) {
                        continue;
                    }
                    let device = topology
                        .components
                        .iter()
                        .find(|c| c.id == end.component)
                        .is_some_and(|c| c.kind.is_device());
                    let path = format!(
                        "{}/{}",
                        component_path(&instance.owner_path, &end.component),
                        escape(port)
                    );
                    part.ends.insert(path, device);
                }
            }
            _ => unreachable!("the terminal inventory reads only its own tables"),
        }
    }
    Ok(parts)
}

fn terminal_frame(root: TermKey, term: TermKey, rest: &str) -> String {
    if term == root {
        rest.to_owned()
    } else if rest.is_empty() {
        REL.to_string()
    } else {
        format!("{REL}/{rest}")
    }
}

/// The row frames of a terminal relative to its owner's term. The rows that
/// name the terminal belong to that term or to one of the terms on its path.
fn frames(
    cx: &BuildCx<'_>,
    model: &Model,
    start: TermKey,
    path: &str,
    prefix: Option<&str>,
    resolved: Option<&Resolved>,
) -> Vec<(TermKey, String)> {
    let ids = cx.ids();
    let at = |base, path: Option<&str>| {
        path.and_then(|path| model.variant_term_at(path))
            .unwrap_or(base)
    };
    let mut absolute = prefix.map(str::to_owned);
    let mut out = vec![(at(start, prefix), terminal_frame(ids.root(), start, path))];
    if let Some(resolved) = resolved {
        let segments: Vec<String> = resolved
            .chain
            .iter()
            .map(|(term, cell)| ids.paths(*term).render(*cell))
            .collect();
        for (k, (term, cell)) in resolved.chain.iter().enumerate() {
            let child = ids.child(*term, *cell);
            let mut rest = segments[k + 1..].join("/");
            if !resolved.tail.is_empty() {
                if !rest.is_empty() {
                    rest.push('/');
                }
                rest.push_str(&resolved.tail);
            }
            if let Some(path) = &mut absolute {
                *path = super::least::join(path, &segments[k]);
            }
            out.push((
                at(child, absolute.as_deref()),
                terminal_frame(ids.root(), child, &rest),
            ));
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lowered {
    Nic,
    Other,
}

/// Whether a terminal is a lowered terminal: a NIC port, or a non-hub vertex of the internal graph.
fn lowered(
    parts: &HashMap<TermKey, PartTerminals>,
    frames: &[(TermKey, String)],
) -> Option<Lowered> {
    let at = |f: &dyn Fn(&PartTerminals, &str) -> bool| {
        frames
            .iter()
            .any(|(term, path)| parts.get(term).is_some_and(|p| f(p, path)))
    };
    if at(&|p, path| p.nic.contains(path)) {
        return Some(Lowered::Nic);
    }
    let device_port = at(&|p, path| p.device.contains(path));
    let vertex = at(&|p, path| {
        p.ends
            .get(path)
            .is_some_and(|is_device| !(*is_device && device_port))
    });
    vertex.then_some(Lowered::Other)
}

/// Prove a switch port's lane in each enclosing wiring context. Once a
/// lane closes, every placement of that enclosing block has the same lane.
fn cabled_switch_port(
    cx: &BuildCx<'_>,
    start: TermKey,
    parts: &HashMap<TermKey, PartTerminals>,
    frames: &[(TermKey, String)],
    resolved: Option<&Resolved>,
    parents: &std::cell::OnceCell<HashMap<TermKey, Vec<(TermKey, LocalCell)>>>,
) -> Result<bool> {
    use super::wiring::{lane_path_from, terminal_from, Pinned, Structure};
    if !frames.iter().any(|(term, path)| {
        parts
            .get(term)
            .is_some_and(|part| part.switch.contains(path))
    }) {
        return Ok(false);
    }
    let Some(resolved) = resolved else {
        return Ok(false);
    };
    let chain: Vec<_> = resolved.chain.iter().map(|&(_, cell)| cell).collect();
    if chain.is_empty() {
        return Ok(false);
    }
    let terminal = terminal_from(cx, start, &chain, &resolved.tail)?;
    let root = cx.ids().root();
    let mut pending = vec![(start, terminal)];
    let mut attached = false;
    let mut unattached = false;
    while let Some((term, terminal)) = pending.pop() {
        let lane = lane_path_from(cx, term, &terminal);
        if matches!(lane, Ok(Some(_))) {
            attached = true;
        } else if term == root {
            lane?;
            unattached = true;
        } else {
            let parents = parents.get_or_init(|| {
                let mut parents: HashMap<TermKey, Vec<_>> = HashMap::new();
                for parent in cx.ids().keys() {
                    for index in 0..cx.cell_count(parent) {
                        let cell = LocalCell(index as u32);
                        parents
                            .entry(cx.child(parent, cell))
                            .or_default()
                            .push((parent, cell));
                    }
                }
                parents
            });
            for &(parent, cell) in parents.get(&term).into_iter().flatten() {
                let chain = std::iter::once(cell)
                    .chain(terminal.chain.iter().copied())
                    .collect();
                pending.push((
                    parent,
                    Pinned {
                        chain,
                        pin: terminal.pin,
                    },
                ));
            }
        }
        if attached && unattached {
            return Err(super::uncomposed::Uncomposed::new(
                "a declared switch port is cabled in only some placements of its block",
            )
            .into());
        }
    }
    Ok(attached)
}

fn join(placement: &str, relative: &str) -> String {
    match (placement.is_empty(), relative.is_empty()) {
        (true, _) => relative.to_owned(),
        (false, true) => placement.to_owned(),
        (false, false) => format!("{placement}/{relative}"),
    }
}

/// The terminals one declaration (or one domain of listed members) names, relative to its term.
struct Owner<'a> {
    term: TermKey,
    paths: OwnerPaths<'a>,
}

#[derive(Clone, Copy)]
enum OwnerPaths<'a> {
    Declared(&'a OwnMembers),
    Listed(&'a [String]),
}

/// A domain box can use its leaf NIC directly when every placed row of that type
/// exposes the same terminal. Other terminals still need their enclosing frames.
fn lowered_own_nic(
    parts: &HashMap<TermKey, PartTerminals>,
    variants: &HashMap<TermKey, Vec<TermKey>>,
    own_nics: &mut HashMap<TermKey, HashMap<String, bool>>,
    root: TermKey,
    term: TermKey,
    tail: &str,
    work: &mut u64,
) -> bool {
    let Some(part) = parts.get(&term).filter(|part| !part.nic.is_empty()) else {
        return false;
    };
    let nics = own_nics.entry(term).or_default();
    if let Some(&proved) = nics.get(tail) {
        return proved;
    }
    *work += 1;
    let path = terminal_frame(root, term, tail);
    let proved = part.nic.contains(&path)
        && variants.get(&term).into_iter().flatten().all(|variant| {
            *work += 1;
            parts
                .get(variant)
                .is_some_and(|part| part.nic.contains(&path))
        });
    nics.insert(tail.to_owned(), proved);
    proved
}

type SwitchLaneCounts = HashMap<(TermKey, u32), u128>;
#[derive(Default)]
struct CoveredPortRows {
    whole: [HashMap<TermKey, HashSet<String>>; 2],
    /// The distinct switch port rows per (owner, primitive type) and pin.
    local_switches: HashMap<(TermKey, TermKey), HashMap<String, u128>>,
}
const NIC_ROWS: usize = 0;
const SWITCH_ROWS: usize = 1;

/// One row owner without variants repeats the same distinct relative ports.
/// A single such owner whose rows cover every occurrence of a primitive device
/// proves the port inventory for any selected box of that device. Rows of
/// different owners may overlap and are never added to each other.
fn whole_port_rows(
    cx: &BuildCx<'_>,
    parts: &HashMap<TermKey, PartTerminals>,
    variants: &HashMap<TermKey, Vec<TermKey>>,
) -> CoveredPortRows {
    let ids = cx.ids();
    let root = ids.root();
    let mut covers = CoveredPortRows::default();
    let relative_prefix = format!("{REL}/");
    for (&owner, part) in parts {
        if owner.0 as usize >= ids.len() || variants.contains_key(&owner) {
            continue;
        }
        for (role, names) in [&part.nic, &part.switch].into_iter().enumerate() {
            let mut counts = HashMap::<(TermKey, String), u128>::new();
            for name in names {
                let relative = if owner == root {
                    name
                } else if let Some(relative) = name.strip_prefix(&relative_prefix) {
                    relative
                } else {
                    continue;
                };
                let (term, tail) = match resolve_from(cx, owner, relative) {
                    Ok(Some(path)) => {
                        let (term, cell) = path.chain.last().expect("resolved cell path");
                        (ids.child(*term, *cell), path.tail)
                    }
                    Ok(None) if !relative.contains('/') => (owner, relative.to_owned()),
                    _ => continue,
                };
                if !variants.contains_key(&term) {
                    *counts.entry((term, tail)).or_default() += 1;
                }
            }
            for ((term, tail), count) in counts {
                if count.checked_mul(ids.block(owner).placements)
                    == Some(ids.block(term).placements)
                {
                    covers.whole[role].entry(term).or_default().insert(tail);
                } else if role == SWITCH_ROWS {
                    covers
                        .local_switches
                        .entry((owner, term))
                        .or_default()
                        .insert(tail, count);
                }
            }
        }
    }
    covers
}

/// Per primitive terminal, the number of locally closed lanes and the number
/// of actual ports in one copy of a containing scope.
type SwitchCoverage = Option<(u128, u128)>;

#[derive(Default)]
struct SwitchLanes {
    local: HashMap<TermKey, Option<SwitchLaneCounts>>,
    scopes: HashMap<(TermKey, (TermKey, u32)), SwitchCoverage>,
}

impl SwitchLanes {
    fn coverage(
        &mut self,
        cx: &BuildCx<'_>,
        scope: TermKey,
        endpoint: (TermKey, u32),
    ) -> SwitchCoverage {
        if let Some(&counts) = self.scopes.get(&(scope, endpoint)) {
            return counts;
        }
        let counts = self.count_in(cx, scope, endpoint);
        self.scopes.insert((scope, endpoint), counts);
        counts
    }

    fn count_in(
        &mut self,
        cx: &BuildCx<'_>,
        scope: TermKey,
        endpoint: (TermKey, u32),
    ) -> SwitchCoverage {
        let mut closed = self
            .local
            .entry(scope)
            .or_insert_with(|| Self::local_lanes(cx, scope))
            .as_ref()?
            .get(&endpoint)
            .copied()
            .unwrap_or_default();
        let mut ports = u128::from(scope == endpoint.0);
        let ids = cx.ids();
        let starts = ids.child_run_starts(scope);
        for (&begin, end) in starts.iter().zip(
            starts
                .iter()
                .skip(1)
                .map(|cell| cell.index())
                .chain(std::iter::once(ids.block(scope).cells.len())),
        ) {
            let (child_closed, child_ports) =
                self.coverage(cx, ids.child(scope, begin), endpoint)?;
            let copies = (end - begin.index()) as u128;
            closed = closed.checked_add(child_closed.checked_mul(copies)?)?;
            ports = ports.checked_add(child_ports.checked_mul(copies)?)?;
        }
        Some((closed, ports))
    }

    /// Index exact closed endpoint multiplicities at the term that closes
    /// each lane. None keeps the original named check for unproved wiring.
    fn local_lanes(cx: &BuildCx<'_>, scope: TermKey) -> Option<SwitchLaneCounts> {
        use super::paths::{flat_of, PathSigs, Paths};

        let table = cx.get::<PathSigs>(Whole).ok()?;
        let paths = cx.get::<Paths>(scope).ok()?;
        let mut counts = SwitchLaneCounts::new();
        for &(link, multiplicity) in &paths.closed {
            let link = flat_of(&table, &table.link_sig(link));
            if link.steps.len() >= super::wiring::MAX_STEPS
                || !link.steps.iter().any(|step| step.cable)
            {
                continue;
            }
            for endpoint in [link.a, link.b] {
                let count = counts.entry(endpoint).or_default();
                *count = count.checked_add(u128::from(multiplicity))?;
            }
        }
        Some(counts)
    }
}

/// A non-exporting primitive terminal binds one net and ends at most one
/// closed physical lane. A containing scope with as many locally closed
/// ends as ports proves each selected member below that scope, even when
/// other placements of the same device type are open.
fn lowered_own_switch(
    cx: &BuildCx<'_>,
    lanes: &mut SwitchLanes,
    term: TermKey,
    tail: &str,
    levels: &MemberContext,
    rows: &CoveredPortRows,
) -> bool {
    use super::wiring::{terminal_from, Exports};

    let whole = rows.whole[SWITCH_ROWS]
        .get(&term)
        .is_some_and(|pins| pins.contains(tail));

    let Ok(exports) = cx.get::<Exports>(term) else {
        return false;
    };
    let Ok(terminal) = terminal_from(cx, term, &[], tail) else {
        return false;
    };
    if exports.contains_key(&terminal.pin.0) {
        return false;
    }
    let endpoint = (term, terminal.pin.0);
    levels
        .iter()
        .rev()
        .map(|hop| hop.parent.parent)
        .chain(std::iter::once(cx.ids().root()))
        .any(|scope| {
            let local_rows = rows
                .local_switches
                .get(&(scope, term))
                .and_then(|pins| pins.get(tail))
                .copied();
            if !whole && local_rows.is_none() {
                return false;
            }
            lanes
                .coverage(cx, scope, endpoint)
                .is_some_and(|(closed, ports)| {
                    ports != 0 && closed == ports && (whole || local_rows == Some(ports))
                })
        })
}

type BoxKey = (String, Vec<MemberAxis>);
type ParentEdges = HashMap<TermKey, Vec<(TermKey, LocalCell)>>;
type StubClimbMemo = HashMap<(TermKey, super::internal::LocalNet, u64), (bool, bool)>;

#[derive(Default)]
struct AxisCellsMap(HashMap<MemberAxis, Vec<u32>>);

impl AxisCellsMap {
    fn raw_cell(&mut self, cx: &BuildCx<'_>, axis: MemberAxis, rank: u32) -> LocalCell {
        let slots = self.0.entry(axis).or_insert_with(|| {
            let ids = cx.ids();
            (0..ids.block(axis.parent).cells.len())
                .filter_map(|i| {
                    let cell = LocalCell(i as u32);
                    (ids.child(axis.parent, cell) == axis.child).then_some(cell.0)
                })
                .collect()
        });
        LocalCell(slots[rank as usize])
    }
}

#[derive(Default)]
struct PartBoxes {
    axes: MemberAxes,
    nic: HashMap<BoxKey, Vec<MemberContext>>,
    device: HashMap<BoxKey, Vec<MemberContext>>,
    switch: HashMap<BoxKey, Vec<MemberContext>>,
    ends: HashMap<BoxKey, Vec<(MemberContext, bool)>>,
}

impl PartBoxes {
    fn build(
        cx: &BuildCx<'_>,
        model: &Model,
        parts: &HashMap<TermKey, PartTerminals>,
        variants: &HashMap<TermKey, Vec<TermKey>>,
    ) -> Result<Self> {
        let mut boxes = Self::default();
        let root = cx.ids().root();
        let rel_str = REL.to_string();
        let relative_prefix = format!("{REL}/");
        let mut owner_contexts = HashMap::<TermKey, Vec<MemberContext>>::new();
        let mut var_contexts = HashMap::<TermKey, Vec<MemberContext>>::new();
        for (&row_owner, part) in parts {
            let base = model
                .terms
                .get(&row_owner)
                .and_then(|t| t.variant_of)
                .unwrap_or(row_owner);
            let ctxs = if base != row_owner {
                if let Some(existing) = var_contexts.get(&row_owner) {
                    existing.clone()
                } else {
                    let built = variant_run_contexts(cx, model, &mut boxes.axes, row_owner)?;
                    var_contexts.insert(row_owner, built.clone());
                    built
                }
            } else if let Some(existing) = owner_contexts.get(&row_owner) {
                existing.clone()
            } else {
                let mut ctxs = boxes.axes.contexts_of(cx, row_owner);
                if let Some(vars) = variants.get(&row_owner) {
                    for &var in vars {
                        let taken = if let Some(existing) = var_contexts.get(&var) {
                            existing.clone()
                        } else {
                            let built = variant_run_contexts(cx, model, &mut boxes.axes, var)?;
                            var_contexts.insert(var, built.clone());
                            built
                        };
                        for t in &taken {
                            ctxs = ctxs.iter().flat_map(|c| pr::subtract(c, t)).collect();
                        }
                    }
                }
                owner_contexts.insert(row_owner, ctxs.clone());
                ctxs
            };
            if ctxs.is_empty() {
                continue;
            }
            let mut resolve_boxes = |raw_path: &str| -> Result<Vec<(BoxKey, MemberContext)>> {
                let relative = if base == root {
                    raw_path.strip_prefix('/').unwrap_or(raw_path)
                } else if let Some(rel) = raw_path.strip_prefix(&relative_prefix) {
                    rel
                } else if raw_path == rel_str {
                    ""
                } else {
                    return Ok(Vec::new());
                };
                let (below_chain, tail) = cells_of(cx, base, relative)?;
                let below_hops: Vec<_> = below_chain
                    .iter()
                    .map(|&(parent, cell)| boxes.axes.point(cx, parent, cell))
                    .collect();
                let mut combined = Vec::with_capacity(ctxs.len());
                for ctx in &ctxs {
                    let mut full = ctx.clone();
                    full.extend(below_hops.iter().copied());
                    let parents: Vec<MemberAxis> = full.iter().map(|h| h.parent).collect();
                    combined.push(((tail.clone(), parents), full));
                }
                Ok(combined)
            };
            for path in &part.nic {
                for (key, item) in resolve_boxes(path)? {
                    boxes.nic.entry(key).or_default().push(item);
                }
            }
            for path in &part.device {
                for (key, item) in resolve_boxes(path)? {
                    boxes.device.entry(key).or_default().push(item);
                }
            }
            for path in &part.switch {
                for (key, item) in resolve_boxes(path)? {
                    boxes.switch.entry(key).or_default().push(item);
                }
            }
            for (path, &is_device) in &part.ends {
                for (key, item) in resolve_boxes(path)? {
                    boxes.ends.entry(key).or_default().push((item, is_device));
                }
            }
        }
        Ok(boxes)
    }
}

fn min_text_relative_path(
    cx: &BuildCx<'_>,
    axes: &mut AxisCellsMap,
    below_box: &[pr::Hop<MemberAxis>],
    tail: &str,
) -> String {
    let ids = cx.ids();
    let mut suffix = tail.to_owned();
    for hop in below_box.iter().rev() {
        let paths = ids.paths(hop.parent.parent);
        let best = (hop.run.start..hop.run.end)
            .map(|rank| {
                let cell = axes.raw_cell(cx, hop.parent, rank);
                let name = paths.render(cell);
                if suffix.is_empty() {
                    name
                } else {
                    format!("{name}/{suffix}")
                }
            })
            .min()
            .expect("non-empty run");
        suffix = best;
    }
    suffix
}

fn partition_boxes(
    remaining: Vec<MemberContext>,
    masks: &[MemberContext],
) -> (Vec<MemberContext>, Vec<MemberContext>) {
    let mut uncovered = remaining;
    let mut covered = Vec::new();
    for mask in masks {
        let mut next_uncovered = Vec::new();
        for box_ctx in uncovered {
            if let Some(hit) = pr::intersect(&box_ctx, mask) {
                covered.push(hit);
                next_uncovered.extend(pr::subtract(&box_ctx, mask));
            } else {
                next_uncovered.push(box_ctx);
            }
        }
        uncovered = next_uncovered;
    }
    (covered, uncovered)
}

fn init_parents<'a>(
    cx: &BuildCx<'_>,
    parents: &'a std::cell::OnceCell<ParentEdges>,
) -> &'a ParentEdges {
    parents.get_or_init(|| {
        use super::wiring::Structure;
        let mut map: ParentEdges = HashMap::new();
        for parent in cx.ids().keys() {
            for index in 0..cx.cell_count(parent) {
                let cell = LocalCell(index as u32);
                map.entry(cx.child(parent, cell))
                    .or_default()
                    .push((parent, cell));
            }
        }
        map
    })
}

fn climb_opaque_status(
    cx: &BuildCx<'_>,
    parents: &std::cell::OnceCell<ParentEdges>,
    term: TermKey,
    suffix: &[LocalCell],
    pin: super::internal::LocalPin,
) -> Result<(bool, bool)> {
    use super::wiring::{lane_path_from, Pinned, WireSource};
    let root = cx.ids().root();
    let mut attached = false;
    let mut unattached = false;
    for &(parent, cell) in init_parents(cx, parents).get(&term).into_iter().flatten() {
        let mut chain = Vec::with_capacity(1 + suffix.len());
        chain.push(cell);
        chain.extend_from_slice(suffix);
        let lane = lane_path_from(
            cx,
            parent,
            &Pinned {
                chain: chain.clone(),
                pin,
            },
        );
        if matches!(lane, Ok(Some(_))) {
            attached = true;
        } else if parent == root {
            lane?;
            unattached = true;
        } else if !cx.pins(parent)?.stubs.is_empty() {
            let (a, u) = climb_opaque_status(cx, parents, parent, &chain, pin)?;
            attached |= a;
            unattached |= u;
        } else {
            unattached = true;
        }
        if attached && unattached {
            return Err(super::uncomposed::Uncomposed::new(
                "a declared switch port is cabled in only some placements of its block",
            )
            .into());
        }
    }
    Ok((attached, unattached))
}

#[allow(clippy::too_many_arguments)]
fn climb_stub_status(
    cx: &BuildCx<'_>,
    parents: &std::cell::OnceCell<ParentEdges>,
    memo: &mut StubClimbMemo,
    term: TermKey,
    net: super::internal::LocalNet,
    offset: u64,
    witness_suffix: &[LocalCell],
    pin: super::internal::LocalPin,
) -> Result<(bool, bool)> {
    use super::wiring::{lane_path_from, net_has_stub, Pinned, WireSource};
    if let Some(&cached) = memo.get(&(term, net, offset)) {
        return Ok(cached);
    }
    let root = cx.ids().root();
    let mut attached = false;
    let mut unattached = false;
    for &(parent, cell) in init_parents(cx, parents).get(&term).into_iter().flatten() {
        let pins = cx.pins(parent)?;
        let Some((p_net, p_off)) = pins.net_above(cell, net, offset) else {
            unattached = true;
            if attached && unattached {
                return Err(super::uncomposed::Uncomposed::new(
                    "a declared switch port is cabled in only some placements of its block",
                )
                .into());
            }
            continue;
        };
        let mut chain = Vec::with_capacity(1 + witness_suffix.len());
        chain.push(cell);
        chain.extend_from_slice(witness_suffix);
        let lane = lane_path_from(
            cx,
            parent,
            &Pinned {
                chain: chain.clone(),
                pin,
            },
        );
        if matches!(lane, Ok(Some(_))) {
            attached = true;
        } else if parent == root {
            lane?;
            unattached = true;
        } else if net_has_stub(&pins, p_net, p_off) {
            let (a, u) = climb_stub_status(cx, parents, memo, parent, p_net, p_off, &chain, pin)?;
            attached |= a;
            unattached |= u;
        } else if lane.is_err() && !pins.stubs.is_empty() {
            let (a, u) = climb_opaque_status(cx, parents, parent, &chain, pin)?;
            attached |= a;
            unattached |= u;
        } else {
            unattached = true;
        }
        if attached && unattached {
            return Err(super::uncomposed::Uncomposed::new(
                "a declared switch port is cabled in only some placements of its block",
            )
            .into());
        }
    }
    let res = (attached, unattached);
    memo.insert((term, net, offset), res);
    Ok(res)
}

#[allow(clippy::too_many_arguments)]
fn check_switch_box(
    cx: &BuildCx<'_>,
    axes: &mut AxisCellsMap,
    parents: &std::cell::OnceCell<ParentEdges>,
    memo: &mut StubClimbMemo,
    owner_term: TermKey,
    below_box: &[pr::Hop<MemberAxis>],
    tail: &str,
    owner_idx: usize,
    unlowered: &mut Vec<(usize, String)>,
) -> Result<()> {
    use super::wiring::{lane_path_from, net_has_stub, terminal_from, Pinned, WireSource};
    if below_box.is_empty() {
        unlowered.push((owner_idx, tail.to_owned()));
        return Ok(());
    }
    let switch_term = below_box.last().expect("non-empty").parent.child;
    let terminal = terminal_from(cx, switch_term, &[], tail)?;
    let pin = terminal.pin;
    let root = cx.ids().root();
    let ids = cx.ids();

    let mut uncabled_min: Option<String> = None;
    let mut note_uncabled = |path: String| {
        if uncabled_min.as_ref().is_none_or(|b| path < *b) {
            uncabled_min = Some(path);
        }
    };
    let mut stubs: HashMap<(super::internal::LocalNet, u64), (Vec<LocalCell>, String)> =
        HashMap::new();
    let note_stub = |stubs: &mut HashMap<_, (Vec<LocalCell>, String)>,
                     key: (super::internal::LocalNet, u64),
                     chain: Vec<LocalCell>,
                     path: String| {
        match stubs.get_mut(&key) {
            Some(existing) => {
                if path < existing.1 {
                    *existing = (chain, path);
                }
            }
            None => {
                stubs.insert(key, (chain, path));
            }
        }
    };
    let mut opaques: Vec<(Vec<LocalCell>, String)> = Vec::new();

    let last_hop = below_box.last().expect("non-empty");
    let p_last = last_hop.parent.parent;
    let pins_last = cx.pins(p_last)?;
    let paths_last = ids.paths(p_last);
    for rank in last_hop.run.start..last_hop.run.end {
        let cell = axes.raw_cell(cx, last_hop.parent, rank);
        let cell_name = paths_last.render(cell);
        let rel_path = if tail.is_empty() {
            cell_name
        } else {
            format!("{cell_name}/{tail}")
        };
        let Some((net, offset)) = pins_last.net_of_pin(cell, pin) else {
            note_uncabled(rel_path);
            continue;
        };
        let lane = lane_path_from(
            cx,
            p_last,
            &Pinned {
                chain: vec![cell],
                pin,
            },
        );
        if matches!(lane, Ok(Some(_))) {
            continue;
        }
        if p_last == root {
            lane?;
            note_uncabled(rel_path);
        } else if net_has_stub(&pins_last, net, offset) {
            note_stub(&mut stubs, (net, offset), vec![cell], rel_path);
        } else if lane.is_err() && !pins_last.stubs.is_empty() {
            opaques.push((vec![cell], rel_path));
        } else {
            note_uncabled(rel_path);
        }
    }

    for hop in below_box[..below_box.len() - 1].iter().rev() {
        let p = hop.parent.parent;
        let pins = cx.pins(p)?;
        let paths = ids.paths(p);
        if let Some(sub) = uncabled_min.take() {
            let best_cell = (hop.run.start..hop.run.end)
                .map(|rank| {
                    let cell = axes.raw_cell(cx, hop.parent, rank);
                    let name = paths.render(cell);
                    format!("{name}/{sub}")
                })
                .min()
                .expect("non-empty run");
            uncabled_min = Some(best_cell);
        }
        let mut next_uncabled: Option<String> = uncabled_min.take();
        let mut note_next_uncabled = |path: String| {
            if next_uncabled.as_ref().is_none_or(|b| path < *b) {
                next_uncabled = Some(path);
            }
        };
        let prev_stubs = std::mem::take(&mut stubs);
        let prev_opaques = std::mem::take(&mut opaques);
        for ((c_net, c_off), (witness_suffix, min_suffix)) in prev_stubs {
            for rank in hop.run.start..hop.run.end {
                let cell = axes.raw_cell(cx, hop.parent, rank);
                let rel_path = format!("{}/{min_suffix}", paths.render(cell));
                let Some((net, offset)) = pins.net_above(cell, c_net, c_off) else {
                    note_next_uncabled(rel_path);
                    continue;
                };
                let mut chain = Vec::with_capacity(1 + witness_suffix.len());
                chain.push(cell);
                chain.extend_from_slice(&witness_suffix);
                let lane = lane_path_from(
                    cx,
                    p,
                    &Pinned {
                        chain: chain.clone(),
                        pin,
                    },
                );
                if matches!(lane, Ok(Some(_))) {
                    continue;
                }
                if p == root {
                    lane?;
                    note_next_uncabled(rel_path);
                } else if net_has_stub(&pins, net, offset) {
                    note_stub(&mut stubs, (net, offset), chain, rel_path);
                } else if lane.is_err() && !pins.stubs.is_empty() {
                    opaques.push((chain, rel_path));
                } else {
                    note_next_uncabled(rel_path);
                }
            }
        }
        for (suffix, min_suffix) in prev_opaques {
            for rank in hop.run.start..hop.run.end {
                let cell = axes.raw_cell(cx, hop.parent, rank);
                let rel_path = format!("{}/{min_suffix}", paths.render(cell));
                let mut chain = Vec::with_capacity(1 + suffix.len());
                chain.push(cell);
                chain.extend_from_slice(&suffix);
                let lane = lane_path_from(
                    cx,
                    p,
                    &Pinned {
                        chain: chain.clone(),
                        pin,
                    },
                );
                if matches!(lane, Ok(Some(_))) {
                    continue;
                }
                if p == root {
                    lane?;
                    note_next_uncabled(rel_path);
                } else if !pins.stubs.is_empty() {
                    opaques.push((chain, rel_path));
                } else {
                    note_next_uncabled(rel_path);
                }
            }
        }
        uncabled_min = next_uncabled;
    }

    if let Some(path) = uncabled_min {
        unlowered.push((owner_idx, path));
    }
    if owner_term != root {
        for ((net, offset), (witness_suffix, min_suffix)) in stubs {
            let (attached, _unattached) = climb_stub_status(
                cx,
                parents,
                memo,
                owner_term,
                net,
                offset,
                &witness_suffix,
                pin,
            )?;
            if !attached {
                unlowered.push((owner_idx, min_suffix));
            }
        }
        for (suffix, min_suffix) in opaques {
            let (attached, _unattached) =
                climb_opaque_status(cx, parents, owner_term, &suffix, pin)?;
            if !attached {
                unlowered.push((owner_idx, min_suffix));
            }
        }
    }
    Ok(())
}

/// The pins a `RT_REACHABILITY_TERMINALS` clause lists.
fn terminal_pins(o: &fabric_verilog::constraints::ConstraintObligation) -> Option<&[String]> {
    use fabric_verilog::constraints::{ConstraintProperty as P, ConstraintValue};
    match &o.value {
        ConstraintValue::PinReferences { pins } if o.property == P::ReachabilityTerminals => {
            Some(pins.as_slice())
        }
        _ => None,
    }
}

/// A box of terminals a class holds, as cell runs and the text after the last cell.
/// Two boxes overlap when their cell runs intersect and their terminal tails agree.
struct Held {
    class: usize,
    context: MemberContext,
    tail: String,
}

/// The cells of the terminal `path` below `start` and what remains after them.
fn cells_of(cx: &BuildCx<'_>, start: TermKey, path: &str) -> Result<(Chain, String)> {
    Ok(match resolve_from(cx, start, path)? {
        Some(resolved) => (resolved.chain, resolved.tail),
        None => (Vec::new(), path.to_owned()),
    })
}

/// The member boxes of every class, bucketed by terminal tail and parent terms.
/// Only boxes in the same bucket can hold the same path.
fn held_terminals(
    cx: &BuildCx<'_>,
    set: &DomainSet,
    axes: &mut MemberAxes,
) -> Result<HashMap<(String, Vec<MemberAxis>), Vec<Held>>> {
    let mut out: HashMap<(String, Vec<MemberAxis>), Vec<Held>> = HashMap::new();
    for (class, declaration) in set.classes.iter().enumerate() {
        for member in set.typed_member_runs(cx, class, axes)? {
            let mut context = axes.placement(cx, &declaration.context, member.term)?;
            context.extend(member.levels);
            let parents = context.iter().map(|hop| hop.parent).collect();
            out.entry((member.tail.clone(), parents))
                .or_default()
                .push(Held {
                    class,
                    context,
                    tail: member.tail,
                });
        }
    }
    Ok(out)
}

/// The words of the flat `project` for the first pin that names no lowered terminal. `project`
/// names the pin, the scope of the group and the origins of its clauses. The failing terminals
/// are the ones the rows do not lower; each is mapped back to its pin and to the scope of the
/// first instance of the first class that holds it (depth-first order of the classes).
fn unlowered_words(
    cx: &BuildCx<'_>,
    set: &DomainSet,
    owners: &[Owner<'_>],
    listed_owner: &HashMap<usize, usize>,
    unlowered: &[(usize, String)],
) -> Result<String> {
    let pin_of = |start: TermKey, pins: &[String], terminal: &str| -> Result<Option<String>> {
        for pin in pins {
            if super::domains::domain_terminal(cx, start, pin)?.0 == terminal {
                return Ok(Some(pin.clone()));
            }
        }
        Ok(None)
    };
    let root = cx.ids().root();
    // (class, pin)
    let mut best: Option<(usize, String)> = None;
    let mut note = |class: usize, pin: String| {
        if best.as_ref().is_none_or(|b| (class, &pin) < (b.0, &b.1)) {
            best = Some((class, pin));
        }
    };
    let listed: HashMap<usize, usize> = listed_owner.iter().map(|(d, o)| (*o, *d)).collect();
    // The classes that hold each declaration, with the text from the class's own declaration.
    let mut holders: HashMap<usize, Vec<(usize, String)>> = HashMap::new();
    for class in 0..set.classes.len() {
        for r in reached(set, class) {
            let text = render(cx, &pr::natural_first_chain(cx, &r.via));
            holders.entry(r.decl).or_default().push((class, text));
        }
    }
    for (o, terminal) in unlowered {
        let owner = &owners[*o];
        if let Some(class) = listed.get(o) {
            // A domain of the root set: the pins of its clause on the root.
            let c = &set.classes[*class];
            for clause in &c.bound.clauses[..c.root_clauses] {
                if let Some(pins) = terminal_pins(clause) {
                    if let Some(pin) = pin_of(root, pins, terminal)? {
                        note(*class, pin);
                    }
                }
            }
            continue;
        }
        // A declaration: its own pins relative to its block, at the first placement of the first
        // class that holds it.
        let decl = &set.decls[*o];
        let pins: Vec<String> = decl
            .clauses
            .iter()
            .filter_map(|c| terminal_pins(c))
            .flatten()
            .map(|p| match &decl.lifted_from {
                Some((_, prefix)) => join(prefix, p),
                None => p.clone(),
            })
            .collect();
        let Some(relative) = pin_of(owner.term, &pins, terminal)? else {
            continue;
        };
        for (class, text) in holders.get(o).into_iter().flatten() {
            let first = render(cx, &set.classes[*class].first);
            note(*class, join(&join(&first, text), &relative));
        }
    }
    let (class, pin) = best.context("a terminal that no rows lower has no pin")?;
    let c = &set.classes[class];
    Ok(format!(
        "reachability domain {}: {}: {}",
        c.first_target,
        c.bound.origins,
        crate::verilog_hops::not_lowered_message(&pin)
    ))
}

fn render(cx: &BuildCx<'_>, chain: &[(TermKey, super::LocalCell)]) -> String {
    render_chain(cx.ids(), chain)
}

const EMPTY_DOMAIN: &str = "explicit reachability domain requires a name and at least one terminal";

/// Whether the terminal sets of the reachability domains are valid, as
/// `FabricDef::validate_required_reachability_domains` decides it, from the [`Domains`] fact and the
/// rows, over classes of placements (RT-ARCH-1037): no member and no placement is listed.
///
/// 1. every domain has a name and a member (`DomainSet` key and size);
/// 2. Every own or listed member is a lowered terminal: a computer NIC, a cabled switch port,
///    or an unmerged non-hub vertex of the internal graph. A scoped switch lane can be proved
///    from wiring that closes within the block.
/// 3. the domains are disjoint. `Domains` has refused a duplicate inside a declaration, a double
///    inclusion and a duplicate declaration. What remains is a terminal two classes hold: each
///    terminal of a class is the context of its cells (the class's, the includes' and its own)
///    and its tail, so two classes hold one terminal exactly when a context of one meets a
///    context of the other with the same tail;
/// 4. every computer terminal is a member: the placements of a computer term that no class holds
///    a NIC port of are the placements of the term less the contexts of the terminals held, by
///    counting; the first in depth-first order is named.
///
/// The first failure is the first class in the order of the classes, then its first instance in
/// depth-first order, then the member in sorted order.
pub fn required_domains(cx: &BuildCx<'_>, model: &Model) -> Result<()> {
    domains_valid(cx, model, DomainCheck::Whole).map(|_| ())
}

/// [`required_domains`]' counted work: model terminal checks, classes, held-terminal pairs
/// and coverage visits. Selector resolution and construction of the held boxes are separate
/// from these validation visits (RT-ARCH-1056).
pub fn required_domains_work(cx: &BuildCx<'_>, model: &Model) -> Result<u64> {
    domains_valid(cx, model, DomainCheck::Whole).map(|work| work.visits)
}

/// The terminal boxes handed to the root overlap and coverage checks.
pub fn required_domain_held_runs(cx: &BuildCx<'_>, model: &Model) -> Result<usize> {
    domains_valid(cx, model, DomainCheck::Whole).map(|work| work.held_runs)
}

#[derive(Default)]
struct DomainWork {
    visits: u64,
    held_runs: usize,
    inventory_rows: usize,
}

/// The part of [`required_domains`] that the flat lowering decides first: `project` refuses a pin
/// that names no lowered terminal (check 2, in its own words) before the hop and latency bounds
/// are validated, so this runs before the entry of the bounds.
pub fn lowered_members(cx: &BuildCx<'_>, model: &Model) -> Result<()> {
    domains_valid(cx, model, DomainCheck::LoweredMembers).map(|_| ())
}

/// Number of model terminal checks before hop and latency validation.
pub fn lowered_members_work(cx: &BuildCx<'_>, model: &Model) -> Result<u64> {
    domains_valid(cx, model, DomainCheck::LoweredMembers).map(|work| work.visits)
}

/// Normalized rows read to assemble the terminal inventory before checking members.
pub fn lowered_member_inventory_work(cx: &BuildCx<'_>, model: &Model) -> Result<usize> {
    domains_valid(cx, model, DomainCheck::LoweredMembers).map(|work| work.inventory_rows)
}

/// Projecting hop bounds first resolves source pins, then validates the graph's
/// reachability scope. The latter reports a graph builder error.
pub(super) fn hop_graph_domains(cx: &BuildCx<'_>, model: &Model) -> Result<()> {
    domains_valid(cx, model, DomainCheck::HopGraph).map(|_| ())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DomainCheck {
    LoweredMembers,
    Whole,
    HopGraph,
}

/// A domain membership fault established before the graph's bounds run.
/// Preserve the ordinary graph error at the lowering boundary.
#[derive(Debug)]
pub(crate) struct DomainMembershipError(fabric_graph::GraphError);

impl std::fmt::Display for DomainMembershipError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, formatter)
    }
}

impl std::error::Error for DomainMembershipError {}

impl DomainMembershipError {
    pub(crate) fn restore(error: anyhow::Error) -> anyhow::Error {
        match error.downcast::<Self>() {
            Ok(membership) => membership.0.into(),
            Err(error) => error,
        }
    }
}

impl DomainCheck {
    fn invalid_scope(self, message: String) -> anyhow::Error {
        match self {
            Self::HopGraph => {
                DomainMembershipError(fabric_graph::GraphError::BuilderError(message)).into()
            }
            _ => anyhow::Error::msg(message),
        }
    }
}

fn domains_valid(cx: &BuildCx<'_>, model: &Model, check: DomainCheck) -> Result<DomainWork> {
    let mut work = 0u64;
    let set = cx.get::<Domains>(Whole)?;
    if set.classes.is_empty() {
        return Ok(DomainWork::default());
    }
    let mut inventory_rows = 0;
    let parts = part_terminals(model, &mut inventory_rows)?;
    let root = cx.ids().root();

    // The owners of own terminals: every declaration, and every domain of listed members.
    let mut owners: Vec<Owner<'_>> = set
        .decls
        .iter()
        .map(|d| Owner {
            term: d.term,
            paths: OwnerPaths::Declared(&d.own),
        })
        .collect();
    let mut listed_owner: HashMap<usize, usize> = HashMap::new();
    for (c, class) in set.classes.iter().enumerate() {
        if let ClassBody::Listed(list) = &class.body {
            listed_owner.insert(c, owners.len());
            owners.push(Owner {
                term: root,
                paths: OwnerPaths::Listed(list),
            });
        }
    }

    // 2: every own terminal is lowered. A declaration on a term with several end
    // contexts has to be checked in each one. A representative chain selects the same
    // rows as every placement of that context for the declaration's relative paths.
    let ends = super::terminal_ends::terminal_end_contexts(cx)?;
    let variable_ends = ends.as_ref().filter(|ends| ends.needs_variants());
    let mut variants = HashMap::<TermKey, Vec<TermKey>>::new();
    for (&term, info) in &model.terms {
        if let Some(base) = info.variant_of {
            variants.entry(base).or_default().push(term);
        }
    }
    let mut held_decls = vec![false; set.decls.len()];
    for class in 0..set.classes.len() {
        for r in reached(&set, class) {
            held_decls[r.decl] = true;
        }
    }
    let mut own_nics = HashMap::<TermKey, HashMap<String, bool>>::new();
    let rows = std::cell::OnceCell::new();
    let mut switch_lanes = SwitchLanes::default();
    let mut part_boxes: Option<PartBoxes> = None;
    let mut axis_cells = AxisCellsMap::default();
    let mut climb_memo = StubClimbMemo::new();
    let mut checked_switch_boxes: HashSet<(TermKey, MemberContext, String)> = HashSet::new();
    let mut all_own_nics = variants.is_empty();
    let mut unlowered = Vec::new();
    let parents = std::cell::OnceCell::new();
    for (o, owner) in owners.iter().enumerate() {
        let listed_paths: &[String] = match owner.paths {
            OwnerPaths::Listed(paths) => paths,
            OwnerPaths::Declared(own) => {
                if !held_decls[o] {
                    continue;
                }
                for (tail, levels) in own.boxes() {
                    // The last typed hop supplies the same leaf device to every port in the box.
                    if levels.last().is_some_and(|last| {
                        lowered_own_nic(
                            &parts,
                            &variants,
                            &mut own_nics,
                            root,
                            last.parent.child,
                            tail,
                            &mut work,
                        )
                    }) {
                        continue;
                    }
                    if let Some(last) = levels.last() {
                        let term = last.parent.child;
                        let row_counts =
                            rows.get_or_init(|| whole_port_rows(cx, &parts, &variants));
                        if row_counts.whole[NIC_ROWS]
                            .get(&term)
                            .is_some_and(|covered| covered.contains(tail))
                        {
                            work += 1;
                            continue;
                        }
                        if lowered_own_switch(cx, &mut switch_lanes, term, tail, levels, row_counts)
                        {
                            all_own_nics = false;
                            work += 1;
                            continue;
                        }
                    }
                    let boxes = match &mut part_boxes {
                        Some(boxes) => boxes,
                        None => part_boxes.insert(PartBoxes::build(cx, model, &parts, &variants)?),
                    };
                    let owner_ctxs = boxes.axes.contexts_of(cx, owner.term);
                    if owner_ctxs.is_empty() {
                        all_own_nics = false;
                        continue;
                    }
                    for o_ctx in owner_ctxs {
                        let owner_depth = o_ctx.len();
                        let mut full_box = o_ctx;
                        full_box.extend(levels.iter().copied());
                        let key_parents: Vec<MemberAxis> =
                            full_box.iter().map(|h| h.parent).collect();
                        let key = (tail.clone(), key_parents);

                        let mut remaining = vec![full_box];
                        if let Some(nics) = boxes.nic.get(&key) {
                            for nic in nics {
                                remaining = remaining
                                    .iter()
                                    .flat_map(|r| pr::subtract(r, nic))
                                    .collect();
                            }
                        }
                        if remaining.is_empty() {
                            work += 1;
                            continue;
                        }
                        all_own_nics = false;

                        if let Some(end_entries) = boxes.ends.get(&key) {
                            let device_masks =
                                boxes.device.get(&key).map(Vec::as_slice).unwrap_or(&[]);
                            for (end_box, is_device) in end_entries {
                                if *is_device {
                                    let mut rem_end = vec![end_box.clone()];
                                    for dev in device_masks {
                                        rem_end = rem_end
                                            .iter()
                                            .flat_map(|e| pr::subtract(e, dev))
                                            .collect();
                                    }
                                    for eff in &rem_end {
                                        remaining = remaining
                                            .iter()
                                            .flat_map(|r| pr::subtract(r, eff))
                                            .collect();
                                    }
                                } else {
                                    remaining = remaining
                                        .iter()
                                        .flat_map(|r| pr::subtract(r, end_box))
                                        .collect();
                                }
                            }
                            if remaining.is_empty() {
                                work += 1;
                                continue;
                            }
                        }

                        let (covered_sw, uncovered) = match boxes.switch.get(&key) {
                            Some(masks) => partition_boxes(remaining, masks),
                            None => (Vec::new(), remaining),
                        };
                        for unc in uncovered {
                            work += 1;
                            let rel = min_text_relative_path(
                                cx,
                                &mut axis_cells,
                                &unc[owner_depth..],
                                tail,
                            );
                            unlowered.push((o, rel));
                        }
                        for sw_box in covered_sw {
                            let below_box = sw_box[owner_depth..].to_vec();
                            if !checked_switch_boxes.insert((
                                owner.term,
                                below_box.clone(),
                                tail.clone(),
                            )) {
                                continue;
                            }
                            work += 1;
                            check_switch_box(
                                cx,
                                &mut axis_cells,
                                &parents,
                                &mut climb_memo,
                                owner.term,
                                &below_box,
                                tail,
                                o,
                                &mut unlowered,
                            )?;
                        }
                    }
                }
                continue;
            }
        };
        let prefixes: Vec<Option<String>> =
            if let Some(contexts) = variable_ends.and_then(|ends| ends.contexts(owner.term)) {
                contexts
                    .iter()
                    .map(|context| model.chain_path(&context.first).map(Some))
                    .collect::<Result<_>>()?
            } else {
                vec![None]
            };
        if prefixes.is_empty() {
            all_own_nics = false;
            continue;
        }
        for p in listed_paths.iter() {
            let resolved = resolve_from(cx, owner.term, p)?;
            if resolved.as_ref().is_some_and(|path| {
                let term = path
                    .chain
                    .last()
                    .map_or(owner.term, |&(term, cell)| cx.ids().child(term, cell));
                lowered_own_nic(
                    &parts,
                    &variants,
                    &mut own_nics,
                    root,
                    term,
                    &path.tail,
                    &mut work,
                )
            }) {
                continue;
            }
            all_own_nics = false;
            for prefix in &prefixes {
                work += 1;
                let frames = frames(
                    cx,
                    model,
                    owner.term,
                    p,
                    prefix.as_deref(),
                    resolved.as_ref(),
                );
                if lowered(&parts, &frames).is_none()
                    && !cabled_switch_port(
                        cx,
                        owner.term,
                        &parts,
                        &frames,
                        resolved.as_ref(),
                        &parents,
                    )?
                {
                    unlowered.push((o, p.clone()));
                    break;
                }
            }
        }
    }
    // The flat `project` refuses a pin that names no lowered terminal before any validation runs,
    // in its own words.
    if !unlowered.is_empty() {
        let words = unlowered_words(cx, &set, &owners, &listed_owner, &unlowered)?;
        bail!("{words}");
    }
    if check == DomainCheck::LoweredMembers {
        return Ok(DomainWork {
            visits: work,
            held_runs: 0,
            inventory_rows,
        });
    }

    // The first failure of 1 and 3: the domain in rank order (its placement in depth-first order,
    // then its key), then 0 empty | 1 member, then the member.
    type Rank = (String, String);
    let mut first: Option<(Rank, usize, u128, u8, String)> = None;
    let mut note = |class: usize, instance: u128, kind: u8, member: String| {
        let rank = set.instance_rank(cx, class, instance);
        let earlier = first.as_ref().is_none_or(|f| {
            rank_cmp(&rank, &f.0)
                .then_with(|| kind.cmp(&f.3))
                .then_with(|| super::domains::member_order(&member, &f.4))
                .is_lt()
        });
        if earlier {
            first = Some((rank, class, instance, kind, member));
        }
    };
    for (class, c) in set.classes.iter().enumerate() {
        work += 1;
        if c.first_key.is_empty() || set.len(class) == 0 {
            note(class, 0, 0, String::new());
        }
    }
    // 3: two classes that hold one terminal.
    let mut member_axes = MemberAxes::default();
    let held = held_terminals(cx, &set, &mut member_axes)?;
    let held_runs = held.values().map(Vec::len).sum();
    for bucket in held.values() {
        let pairs = meeting_pairs(bucket);
        for (a, b) in pairs {
            {
                work += 1;
                let Some(meet) = pr::intersect(&a.context, &b.context) else {
                    continue;
                };
                // The later of the two domains in rank order is the second holder of the terminal
                // in the flat words; its first instance that holds it, and the member there.
                let chain = member_axes.natural_first_chain(cx, &meet);
                let path = if a.tail.is_empty() {
                    render(cx, &chain)
                } else {
                    join(&render(cx, &chain), &a.tail)
                };
                let mut holders = Vec::new();
                for class in [a.class, b.class] {
                    let depth = set.classes[class].context.len();
                    let placement = &chain[..depth.min(chain.len())];
                    if let Some(instance) = pr::ordinal_of(&set.classes[class].context, placement) {
                        holders.push((set.instance_rank(cx, class, instance), class, instance));
                    }
                }
                if let Some((_, class, instance)) =
                    holders.into_iter().max_by(|a, b| rank_cmp(&a.0, &b.0))
                {
                    note(class, instance, 1, path);
                }
            }
        }
    }
    if let Some((_, class, instance, kind, member)) = first {
        let words = if kind == 0 {
            EMPTY_DOMAIN.to_owned()
        } else {
            format!(
                "invalid or overlapping reachability terminal {member} in {}",
                set.instance_key(cx, class, instance)
            )
        };
        return Err(check.invalid_scope(words));
    }

    // A disjoint collection of actual NICs covers every NIC exactly when its size
    // matches the inventory. Fold the two sizes over classes and device terms.
    // This proves coverage even when a row interleaves several compute phases.
    if all_own_nics && covers_by_cardinality(&set, model, &parts, &mut work) {
        return Ok(DomainWork {
            visits: work,
            held_runs,
            inventory_rows,
        });
    }

    // 4: coverage. Every NIC port of every computer term, at every placement of the term, is a
    // terminal some class holds: the placements of the term less those the held terminals cover.
    let mut computers: Vec<(TermKey, &PartTerminals)> = parts
        .iter()
        .filter(|(_, p)| !p.nic.is_empty())
        .map(|(term, p)| (*term, p))
        .collect();
    computers.sort_by_key(|(term, _)| term.0);
    let mut missing = 0u128;
    // The first missing NIC in natural path order.
    let mut first_missing: Option<String> = None;
    // Each row supplies the NICs at its own placements. Subtract variant placements from
    // the base; both use the same typed coordinates as the held members.
    for (term, part) in computers {
        let variant_of = model.terms.get(&term).and_then(|t| t.variant_of);
        let base = variant_of.unwrap_or(term);
        let contexts = if variant_of.is_some() {
            variant_run_contexts(cx, model, &mut member_axes, term)?
        } else {
            let mut contexts = member_axes.contexts_of(cx, term);
            for (variant, info) in &model.terms {
                if info.variant_of != Some(term) {
                    continue;
                }
                for taken in variant_run_contexts(cx, model, &mut member_axes, *variant)? {
                    contexts = contexts
                        .iter()
                        .flat_map(|c| pr::subtract(c, &taken))
                        .collect();
                }
            }
            contexts
        };
        for nic in &part.nic_order {
            let relative = nic
                .strip_prefix(REL)
                .map_or(nic.as_str(), |r| r.strip_prefix('/').unwrap_or(r));
            let (below, tail) = cells_of(cx, base, relative)?;
            let hops: Vec<_> = below
                .iter()
                .map(|&(parent, cell)| member_axes.point(cx, parent, cell))
                .collect();
            let mut remaining = Vec::new();
            for context in &contexts {
                work += 1;
                // Every placement of the term takes the port's own cells.
                let levels: MemberContext = context
                    .iter()
                    .copied()
                    .chain(hops.iter().copied())
                    .collect();
                let mut left = vec![levels];
                let parents: Vec<MemberAxis> = left[0].iter().map(|h| h.parent).collect();
                if let Some(bucket) = held.get(&(tail.clone(), parents)) {
                    for other in bucket {
                        left = left
                            .iter()
                            .flat_map(|c| pr::subtract(c, &other.context))
                            .collect();
                    }
                }
                remaining.extend(left);
            }
            for c in &remaining {
                missing += pr::count(c);
                let chain = member_axes.natural_first_chain(cx, c);
                let path = if tail.is_empty() {
                    render(cx, &chain)
                } else {
                    join(&render(cx, &chain), &tail)
                };
                if first_missing
                    .as_ref()
                    .is_none_or(|f| fabric_model::path_order::compare_paths(&path, f).is_lt())
                {
                    first_missing = Some(path);
                }
            }
        }
    }
    if let Some(path) = first_missing {
        return Err(check.invalid_scope(format!(
            "explicit reachability domains omit NIC terminals: {missing} NIC terminals are in no domain, the first is {path}"
        )));
    }
    Ok(DomainWork {
        visits: work,
        held_runs,
        inventory_rows,
    })
}

/// The overlap check has proved different classes disjoint. Within each
/// declaration, own pins are already distinct. A declaration that includes
/// only disjoint child scopes also has distinct members by induction.
fn covers_by_cardinality(
    set: &DomainSet,
    model: &Model,
    parts: &HashMap<TermKey, PartTerminals>,
    work: &mut u64,
) -> bool {
    for declaration in &set.decls {
        *work += 1;
        if declaration.includes.is_empty() {
            continue;
        }
        if !declaration.own.is_empty() {
            return false;
        }
        if declaration.chains.len() != declaration.includes.len() {
            return false;
        }
        let mut scopes: Vec<_> = declaration.chains.iter().map(Vec::as_slice).collect();
        *work += scopes.len() as u64;
        scopes.sort_unstable();
        if scopes[0].is_empty() || scopes.windows(2).any(|pair| pair[1].starts_with(pair[0])) {
            return false;
        }
    }

    let held = set
        .classes
        .iter()
        .enumerate()
        .try_fold(0u128, |sum, (i, class)| {
            *work += 1;
            sum.checked_add(set.len(i).checked_mul(class.count)?)
        });
    let inventory = parts
        .iter()
        .filter(|(_, part)| !part.nic.is_empty())
        .try_fold(0u128, |sum, (term, part)| {
            *work += 1;
            let placements = model.placement_counts.get(term)?;
            sum.checked_add(placements.checked_mul(part.nic.len() as u128)?)
        });
    matches!((held, inventory), (Some(held), Some(inventory)) if held == inventory)
}

/// The pairs of terminals of different classes in one bucket whose cells can meet. Every entry of a
/// bucket has the same parents, so two terminals can be one only where their last runs (the cells
/// of the terminal itself) overlap: the entries are swept by the start of that run, and each is
/// compared with those whose last run is still open.
fn meeting_pairs(bucket: &[Held]) -> Vec<(&Held, &Held)> {
    let mut order: Vec<&Held> = bucket.iter().collect();
    order.sort_by_key(|h| h.context.last().map(|hop| (hop.run.start, hop.run.end)));
    let mut open: Vec<&Held> = Vec::new();
    let mut pairs: Vec<(&Held, &Held)> = Vec::new();
    for h in order {
        if let Some(hop) = h.context.last() {
            open.retain(|o| {
                o.context
                    .last()
                    .is_none_or(|ohop| ohop.run.end > hop.run.start)
            });
        }
        for o in &open {
            if o.class != h.class {
                pairs.push((*o, h));
            }
        }
        open.push(h);
    }
    pairs
}

#[cfg(test)]
mod sweep_tests {
    use super::*;
    use crate::build::placement_runs::{CellRun, Hop};

    fn held(class: usize, runs: &[(u32, u32, u32)]) -> Held {
        Held {
            class,
            context: runs
                .iter()
                .map(|(parent, start, end)| Hop {
                    parent: MemberAxis {
                        parent: TermKey(*parent),
                        child: TermKey(0),
                    },
                    run: CellRun {
                        start: *start,
                        end: *end,
                    },
                })
                .collect(),
            tail: "nic[0]".to_owned(),
        }
    }

    /// A small top run and deep runs that overlap at high indices: the top hop's end (1) is no
    /// bound on the deep run (RT-ARCH-1056 review). Two classes meeting at both hops are compared.
    #[test]
    fn deep_runs_overlapping_at_high_indices_are_compared() {
        let a = held(0, &[(0, 0, 1), (1, 4, 8)]);
        let b = held(1, &[(0, 0, 1), (1, 6, 7)]);
        let bucket = [a, b];
        let pairs = meeting_pairs(&bucket);
        assert_eq!(pairs.len(), 1);
        assert!(pr::intersect(&pairs[0].0.context, &pairs[0].1.context).is_some());
    }

    #[test]
    fn deep_runs_that_part_are_not_compared() {
        let bucket = [
            held(0, &[(0, 0, 1), (1, 4, 6)]),
            held(1, &[(0, 0, 1), (1, 6, 8)]),
        ];
        assert!(meeting_pairs(&bucket).is_empty());
    }
}

/// The placements of a variant as typed runs. Each model context supplies the parent contexts
/// extended by its raw cell run. The hierarchy validates each run's child type during projection.
fn variant_run_contexts(
    cx: &BuildCx<'_>,
    model: &Model,
    axes: &mut MemberAxes,
    variant: TermKey,
) -> Result<Vec<MemberContext>> {
    fn of_context(model: &Model, term: u32, ordinal: u32) -> Result<Vec<RunContext>> {
        let v = model
            .contexts
            .terms
            .get(term as usize)
            .and_then(|list| list.get(ordinal as usize))
            .with_context(|| format!("no context {ordinal} of term {term}"))?;
        if v.edges.is_empty() {
            return Ok(vec![Vec::new()]);
        }
        let mut out = Vec::new();
        for edge in &v.edges {
            for mut parent in of_context(model, edge.parent_term, edge.parent_context)? {
                parent.push(pr::Hop {
                    parent: TermKey(edge.parent_term),
                    run: pr::CellRun {
                        start: edge.cells.start,
                        end: edge.cells.end,
                    },
                });
                out.push(parent);
            }
        }
        Ok(out)
    }
    let base = model
        .terms
        .get(&variant)
        .and_then(|t| t.variant_of)
        .with_context(|| "a variant term names its base")?;
    let mut out = Vec::new();
    for &ordinal in model.variant_contexts.get(&variant).into_iter().flatten() {
        out.extend(of_context(model, base.0, ordinal)?);
    }
    out.iter()
        .map(|context| axes.placement(cx, context, base))
        .collect()
}
