//! The board connectivity check on the term track (RT-ARCH-1019, T6): `RT_NO_CONNECT` and the
//! floating terminals of packaged parts, held to the built connectivity without listing the
//! placements of a repeated term.
//!
//! The universe checks attachments using the same net peers, link ends and boundary as the flat
//! implementation. Where inherited wiring varies, each effective terminal context has its own
//! checked attachments.
//! What is declared is a fact of the context: the `RT_NO_CONNECT` clauses that reach a group of
//! placements ([`super::scoped::ScopedView`]). A finding of a part of a term in a context stands
//! for as many findings as the context has placements, so the total is the sum of the weights;
//! the placements the words name are the first ones of the context, by path, found by a walk
//! down the context edges that stops at the shown count.
use super::constraints::{render_chain, term_of};
use super::internal::{
    contextual_owner_topologies, physical_child_view, role, topology_for_owners,
    ClosedChildUniverses, InternalClass, InternalTopology,
};
use super::parts::{bound_of, Bound};
use super::scoped::ScopedView;
use super::{board::Parents, BuildCx, Fact, LocalCell};
use crate::verilog::physical_kind;
use anyhow::Result;
use fabric_model::normalized::TermKey;
use fabric_verilog::constraints::{ConstraintProperty, ObjectKind};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The number of findings the flat words show.
const SHOWN: usize = 20;

/// One finding of one part, for every placement of its context.
struct Finding {
    term: TermKey,
    context: u32,
    weight: u128,
    path: String,
    terminal: String,
    index: usize,
    hint: Option<String>,
    declared: bool,
    attached: bool,
}

/// The first `limit` placements of the context `context` of `term`, as rendered paths from the
/// root, in path order.
fn placements(cx: &BuildCx<'_>, term: TermKey, context: u32, limit: usize) -> Result<Vec<String>> {
    let ids = cx.ids();
    let target = (term.0, context);
    // The contexts that lead to the target, and for each parent context the cells that lead on.
    let mut down: HashMap<(u32, u32), Vec<(u32, u32, (u32, u32))>> = HashMap::new();
    let mut tops = Vec::new();
    let mut seen: HashSet<(u32, u32)> = HashSet::new();
    let mut stack = vec![target];
    seen.insert(target);
    while let Some((t, c)) = stack.pop() {
        let view = cx.get::<ScopedView>(TermKey(t))?;
        let Some(ctx) = view.contexts.get(c as usize) else {
            tops.push((t, c));
            continue;
        };
        if ctx.edges.is_empty() {
            tops.push((t, c));
        }
        for edge in &ctx.edges {
            down.entry((edge.parent_term, edge.parent_context))
                .or_default()
                .push((edge.cells.start, edge.cells.end, (t, c)));
            if seen.insert((edge.parent_term, edge.parent_context)) {
                stack.push((edge.parent_term, edge.parent_context));
            }
        }
    }
    tops.sort();
    let mut out = Vec::new();
    #[allow(clippy::too_many_arguments)]
    fn walk(
        cx: &BuildCx<'_>,
        node: (u32, u32),
        target: (u32, u32),
        prefix: &str,
        down: &HashMap<(u32, u32), Vec<(u32, u32, (u32, u32))>>,
        limit: usize,
        out: &mut Vec<String>,
    ) {
        if out.len() >= limit {
            return;
        }
        if node == target {
            out.push(prefix.to_owned());
            return;
        }
        let ids = cx.ids();
        let mut next: Vec<(String, (u32, u32))> = Vec::new();
        for &(start, end, child) in down.get(&node).into_iter().flatten() {
            for cell in start..end {
                let name = ids.paths(TermKey(node.0)).render(LocalCell(cell));
                next.push((name, child));
            }
        }
        next.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, child) in next {
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            walk(cx, child, target, &path, down, limit, out);
            if out.len() >= limit {
                return;
            }
        }
    }
    for top in tops {
        walk(cx, top, target, "", &down, limit, &mut out);
    }
    let _ = ids;
    Ok(out)
}

/// The declared no-connect terminals of the context, by part path below the term.
fn declared(
    cx: &BuildCx<'_>,
    term: TermKey,
    context: &super::scoped::ViewContext,
) -> BTreeMap<String, BTreeSet<String>> {
    let ids = cx.ids();
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for owned in &context.owned {
        let fact = &owned.fact;
        if fact.property != ConstraintProperty::NoConnect || fact.kind != ObjectKind::Pin {
            continue;
        }
        let part = term_of(ids, &fact.target.chain);
        let Some(terminal) = super::classes::pin_terminal(cx, part, &fact.target.tail) else {
            continue;
        };
        out.entry(render_chain(ids, &fact.target.chain))
            .or_default()
            .insert(terminal);
    }
    let _ = term;
    out
}

/// Whether a packaged child belongs to this boundary. A physical child can
/// itself have a package, but its descendants are checked by their own owner.
struct BoundaryPackages;

impl Fact for BoundaryPackages {
    type Key = TermKey;
    type Value = bool;
    const NAME: &'static str = "BoundaryPackages";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
        for &child in cx.ids().distinct_children(term) {
            let (component, descend) = role(cx, child)?;
            let binding = cx.get::<Bound>(child)?;
            let bound = bound_of(&binding).filter(|_| component);
            if bound.is_some_and(|b| b.specification.package.is_some()) {
                return Ok(true);
            }
            let encloses = bound.is_some_and(|b| physical_kind(b.specification.kind).is_some());
            if descend && !encloses && *cx.get::<Self>(child)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

pub(super) fn owner_has_no_connect(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    if !super::board::declares_no_connect(cx) {
        return Ok(false);
    }
    Ok(cx.get::<ScopedView>(term)?.contexts.iter().any(|context| {
        context
            .owned
            .iter()
            .any(|fact| fact.fact.property == ConstraintProperty::NoConnect)
    }))
}

/// The enclosing universe cannot contribute a board finding when it has no
/// package to check and no effective no-connect clause of its own.
pub(super) fn no_owner_checks(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    let own = cx.get::<Bound>(term)?;
    if bound_of(&own).is_some_and(|bound| bound.specification.package.is_some())
        || *cx.get::<BoundaryPackages>(term)?
    {
        return Ok(false);
    }
    Ok(!owner_has_no_connect(cx, term)?)
}

pub(super) fn class_has_no_owner_checks(cx: &BuildCx<'_>, class: InternalClass) -> bool {
    cx.class_terms(class)
        .iter()
        .all(|&member| matches!(no_owner_checks(cx, member), Ok(true)))
}

pub(super) fn class_has_no_connect(cx: &BuildCx<'_>, class: InternalClass) -> bool {
    !cx.class_terms(class)
        .iter()
        .all(|&member| matches!(owner_has_no_connect(cx, member), Ok(false)))
}

/// Hold the built connectivity to the declarations, as `verilog_board::check` does over the flat
/// build: the same findings in the same words, in the order of the flat components.
pub fn check(cx: &BuildCx<'_>) -> Result<()> {
    let parents = Parents::of(cx);
    let ends = super::terminal_ends::terminal_end_contexts(cx)?;
    let variable_ends = ends.as_ref().filter(|ends| ends.needs_variants());
    let mut findings: Vec<Finding> = Vec::new();
    for &term in parents.terms() {
        let class = cx.internal_class(term);
        if no_owner_checks(cx, term)?
            || physical_child_view(cx, class)?.is_some()
            || *cx.get::<ClosedChildUniverses>(class)?
        {
            continue;
        }
        let contextual = variable_ends
            .and_then(|ends| ends.contexts(term))
            .map(|_| contextual_owner_topologies(cx, term))
            .transpose()?;
        let owner_topology;
        let topology;
        let attachments = if contextual.is_some() {
            &[][..]
        } else {
            owner_topology = topology_for_owners(cx, class)?;
            match &owner_topology {
                Some(owned) => &owned.attachments,
                None => {
                    topology = cx.get::<InternalTopology>(class)?;
                    &topology.attachments
                }
            }
        };
        if contextual.as_ref().map_or_else(
            || attachments.is_empty(),
            |contexts| {
                contexts
                    .iter()
                    .all(|topology| topology.attachments.is_empty())
            },
        ) {
            continue;
        }
        let view = cx.get::<ScopedView>(term)?;
        for (ordinal, context) in view.contexts.iter().enumerate() {
            let attachments = contextual.as_ref().map_or(attachments, |contexts| {
                &contexts[context.terminal_context as usize].attachments
            });
            let declared = declared(cx, term, context);
            for part in attachments {
                let here = declared.get(&part.path);
                if !part.packaged && here.is_none() {
                    continue;
                }
                for (index, (terminal, attached, hint)) in part.terminals.iter().enumerate() {
                    let is_declared = here.is_some_and(|set| set.contains(terminal));
                    if !is_declared && !part.packaged {
                        continue;
                    }
                    if is_declared == *attached {
                        // Declared and attached, or undeclared and unattached, is a finding.
                        findings.push(Finding {
                            term,
                            context: ordinal as u32,
                            weight: context.weight,
                            path: part.path.clone(),
                            terminal: terminal.clone(),
                            index,
                            hint: hint.clone(),
                            declared: is_declared,
                            attached: *attached,
                        });
                    }
                }
            }
        }
    }
    if findings.is_empty() {
        return Ok(());
    }
    let total: u128 = findings.iter().map(|f| f.weight).sum();
    // The first placements of each context that holds findings, enough for the shown ones.
    let mut rendered: BTreeMap<(u32, u32), Vec<String>> = BTreeMap::new();
    let mut shown: Vec<(String, usize, String)> = Vec::new();
    for finding in &findings {
        let key = (finding.term.0, finding.context);
        if !rendered.contains_key(&key) {
            rendered.insert(key, placements(cx, finding.term, finding.context, SHOWN)?);
        }
        for placement in &rendered[&key] {
            let path = match (placement.is_empty(), finding.path.is_empty()) {
                (true, _) => finding.path.clone(),
                (_, true) => placement.clone(),
                _ => format!("{placement}/{}", finding.path),
            };
            if let Some(words) = crate::verilog_board::finding(
                finding.hint.as_deref(),
                &path,
                &finding.terminal,
                finding.declared,
                finding.attached,
            ) {
                shown.push((path, finding.index, words));
            }
        }
    }
    shown.sort();
    crate::verilog_board::refuse_findings(shown.into_iter().map(|s| s.2).collect(), total)
}
