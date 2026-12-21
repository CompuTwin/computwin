//! Resolve ranked root net sets at their physical cable closures.

use crate::build::{
    constraints::{selected_wire, Whole},
    scoped::ScopedSets,
    set_nodes::{NetExports, RelSet, SetArena},
    wiring::{Attached, WireSource},
    BuildCx, LocalCell,
};
use anyhow::Result;
use fabric_model::normalized::{join, TermKey};
use fabric_verilog::{
    constraints::{
        ClauseTarget, ConstraintObligation, ConstraintProperty as P, ConstraintSet, Evaluated,
        ObjectKind, SetRef,
    },
    specification::ComponentKind,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) fn root_rule(root: TermKey, selector: &SetRef, clause: &ConstraintObligation) -> bool {
    selector.scope == root.0
        && selector.kind == ObjectKind::Net
        && !selector.digest.is_empty()
        && clause.kind == ObjectKind::Net
        && clause.scope.is_none()
        && (clause.property == P::PreferredMode || super::super::hard_requirement(clause.property))
        && clause.target == selector.marker()
}

pub(crate) struct SelectedWire {
    pub(in crate::build) witness: String,
    pub(crate) cable: String,
    pub(crate) chain: Vec<LocalCell>,
}

pub(crate) type SelectedWires = BTreeMap<String, Arc<SelectedWire>>;

pub(crate) fn source_root_sets(
    cx: &BuildCx<'_>,
    authored: &Evaluated,
    requests: &BTreeSet<Vec<LocalCell>>,
    modes: &mut ConstraintSet,
) -> Result<Option<SelectedWires>> {
    let root = cx.ids().root();
    let mut rules = Vec::new();
    for (index, clause) in authored.scoped.iter().enumerate() {
        if super::super::is_orthogonal_non_mode_clause(clause.obligation.property) {
            continue;
        }
        let ClauseTarget::Set(selector) = &clause.obligation.target else {
            return Ok(None);
        };
        let mut rule = clause.obligation.clone();
        rule.target = ClauseTarget::Name(selector.marker());
        let rule = rule.as_obligation()?;
        if clause.term != root.0
            || !clause.value_sets.is_empty()
            || !root_rule(root, selector, &rule)
        {
            return Ok(None);
        }
        rules.push((index, rule));
    }
    let sets = cx.get::<ScopedSets>(Whole)?;
    let mut arena = sets.arena();
    let mut placed = Vec::with_capacity(rules.len());
    for (index, rule) in &rules {
        let Some(target) = &sets.clauses[*index].target else {
            return Ok(None);
        };
        placed.push((target, rule));
    }
    place_rules(
        cx,
        &mut arena,
        placed,
        requests,
        ComponentKind::LinkRequest,
        |term, name| {
            let point = selected_wire(cx, term, name)
                .and_then(|wire| cx.design().nets.types[cx.ids().name(term)].class_of_wire(wire));
            Ok(point.map(|(net, offset)| (crate::build::internal::LocalNet(net), offset)))
        },
        |name| super::super::selected_named_net_ends(cx, root, name),
        modes,
    )
}

fn cable_on_wire(
    ends: Vec<Attached>,
    requests: &BTreeSet<Vec<LocalCell>>,
    request_kind: ComponentKind,
) -> Option<Vec<LocalCell>> {
    let cables: BTreeSet<_> = ends
        .into_iter()
        .filter(|end| matches!(end.kind, ComponentKind::Cable | ComponentKind::LinkRequest))
        .map(|end| (end.leaf.chain, end.kind))
        .collect();
    let mut cables = cables.into_iter();
    let ((chain, kind), None) = (cables.next()?, cables.next()) else {
        return None;
    };
    let expected = if requests.contains(&chain) {
        request_kind
    } else {
        ComponentKind::Cable
    };
    (kind == expected).then_some(chain)
}

/// Bind every shared wire once. Emit the names where the existing ranked
/// preference rows and authored failure diagnostics require them.
fn closure_targets(
    source: &impl WireSource,
    arena: &SetArena,
    set: &RelSet,
    cable_cache: &mut BTreeMap<String, Option<Arc<SelectedWire>>>,
    mut cable_of: impl FnMut(&str) -> Result<Option<Vec<LocalCell>>>,
) -> Result<Option<SelectedWires>> {
    let mut prove = |name: String| -> Result<Option<Arc<SelectedWire>>> {
        if let Some(cached) = cable_cache.get(&name) {
            return Ok(cached.clone());
        }
        let found = cable_of(&name)?.map(|chain| {
            Arc::new(SelectedWire {
                witness: name.clone(),
                cable: crate::build::wiring::render_chain(source, source.root(), &chain),
                chain,
            })
        });
        cable_cache.insert(name, found.clone());
        Ok(found)
    };
    let mut selected = BTreeMap::new();
    let mut pending = vec![(String::new(), set.digest.as_str())];
    while let Some((prefix, digest)) = pending.pop() {
        let node = arena.node(digest);
        for tail in &node.tails {
            let target = join(&prefix, tail);
            let Some(cable) = prove(target.clone())? else {
                return Ok(None);
            };
            if selected.insert(target, cable).is_some() {
                return Ok(None);
            }
        }
        for group in arena.wire_groups(digest) {
            let Some(cable) = prove(join(&prefix, &group.first))? else {
                return Ok(None);
            };
            let mut exact = true;
            arena.visit_members(&group.members, |chain, tail| {
                let Some(tail) = tail else {
                    exact = false;
                    return;
                };
                let owner = chain.iter().fold(prefix.clone(), |owner, &(term, cell)| {
                    join(&owner, &source.render_cell(term, cell))
                });
                exact &= selected.insert(join(&owner, tail), cable.clone()).is_none();
            });
            if !exact {
                return Ok(None);
            }
        }
        pending.extend(node.edges.iter().map(|(cell, below)| {
            (
                join(&prefix, &source.render_cell(node.term, *cell)),
                below.as_str(),
            )
        }));
    }
    Ok(Some(selected))
}

pub(crate) fn place_rules<'r>(
    source: &impl WireSource,
    arena: &mut SetArena,
    roots: impl IntoIterator<Item = (&'r RelSet, &'r ConstraintObligation)>,
    requests: &BTreeSet<Vec<LocalCell>>,
    kind: ComponentKind,
    mut net_of: impl FnMut(TermKey, &str) -> Result<Option<(crate::build::internal::LocalNet, u64)>>,
    mut ends: impl FnMut(&str) -> Result<Option<Vec<Attached>>>,
    modes: &mut ConstraintSet,
) -> Result<Option<SelectedWires>> {
    let mut exports = NetExports::default();
    let mut cable_cache = BTreeMap::new();
    let mut wires = SelectedWires::new();
    let mut by_target = BTreeMap::new();
    for (index, clause) in modes.obligations.iter().enumerate() {
        by_target
            .entry((clause.target.clone(), clause.kind, clause.property))
            .and_modify(|previous| *previous = None)
            .or_insert(Some(index));
    }
    for (raw, rule) in roots {
        let Some(located) = exports.relocate(arena, source, raw, &mut net_of)? else {
            return Ok(None);
        };
        let Some(members) = closure_targets(source, arena, &located, &mut cable_cache, |name| {
            Ok(ends(name)?.and_then(|ends| cable_on_wire(ends, requests, kind)))
        })?
        else {
            return Ok(None);
        };
        if members.len() as u128 != arena.count(&raw.digest) {
            return Ok(None);
        }
        for (target, cable) in members {
            if wires
                .insert(target.clone(), cable.clone())
                .is_some_and(|before| before.chain != cable.chain)
            {
                return Ok(None);
            }
            let key = (target.clone(), rule.kind, rule.property);
            if let Some(&index) = by_target.get(&key) {
                let Some(index) = index else {
                    return Ok(None);
                };
                let prior = &mut modes.obligations[index];
                // Equal independent obligations coalesce their original
                // occurrences. Differing values need the cross-kind Tcl order.
                if prior.value != rule.value || prior.is_default != rule.is_default {
                    return Ok(None);
                }
                prior.origins.extend(rule.origins.iter().cloned());
                prior.origins.sort();
                prior.origins.dedup();
            } else {
                by_target.insert(key, Some(modes.obligations.len()));
                let mut clause = rule.clone();
                clause.target = target;
                modes.obligations.push(clause);
            }
        }
    }
    modes
        .obligations
        .sort_by(|a, b| (&a.target, a.kind, a.property).cmp(&(&b.target, b.kind, b.property)));
    Ok(Some(wires))
}
