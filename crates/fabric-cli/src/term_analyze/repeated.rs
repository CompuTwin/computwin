//! Reachability of repeated domain declarations with at most one boundary vertex.

use super::{census_from_components, domain_terminal_in, ReachabilityAnswer};
use anyhow::{Context, Result};
use fabric_analysis::RoutingPolicy;
use fabric_engine::{
    build::domains::{member_order, text_first_domain_references, DomainSummary},
    model_store::StoredModel,
    term_graph::{
        connectivity::{Engine, KIND_ENDPOINT},
        local_graph::{DomainRow, LocalGraphs, TermRows},
        physical_hops::{Bound, Distances},
    },
};
use fabric_model::normalized::{RowKey, Table, TermKey};
use std::collections::{BTreeMap, BTreeSet};

/// An effective term can share the base representative only when its normalized
/// physical bindings and the consumed graph rows both agree. Keep the archive's
/// actual placement weights for counting the represented occurrences.
fn inherited_physical_owners(
    model: &fabric_model::normalized::Model,
    rows: &mut [TermRows],
) -> Option<BTreeMap<TermKey, TermKey>> {
    if !fabric_engine::build::power_budget::reachability_variant_terms_hold(model) {
        return None;
    }
    let row_index: BTreeMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id, i))
        .collect();
    let mut inherited = BTreeMap::new();
    for &variant in model.variant_contexts.keys() {
        let base = model.terms.get(&variant)?.variant_of?;
        let base_row = *row_index.get(&i64::from(base.0))?;
        let variant_row = *row_index.get(&i64::from(variant.0))?;
        // TermRows includes the term ID in equality. Rebase just that field
        // while comparing the two already decoded definitions.
        let [base_rows, variant_rows] = rows.get_disjoint_mut([base_row, variant_row]).ok()?;
        let own_id = std::mem::replace(&mut variant_rows.id, base_rows.id);
        let matches = *variant_rows == *base_rows;
        variant_rows.id = own_id;
        if !matches {
            return None;
        }
        inherited.insert(variant, base);
    }
    Some(inherited)
}

/// Different placement boxes of one declaration can share physical bridge
/// losses if they partition a closed owner and hold the same relative members.
pub(super) fn share_closed_bridge_domains(
    stored: &StoredModel,
    rows: &mut [TermRows],
    graph: &mut LocalGraphs,
) -> Result<bool> {
    use fabric_engine::build::domains::{closed_named_domain_cohorts, domain_summaries};

    let model = &stored.model;
    let Some(groups) = closed_named_domain_cohorts(model)? else {
        return Ok(false);
    };
    if groups.iter().all(|(_, classes, _)| classes.len() < 2) {
        return Ok(false);
    }
    let Some(inherited) = inherited_physical_owners(model, rows) else {
        return Ok(false);
    };
    let summaries = domain_summaries(model, model)?;
    let mut domains = BTreeMap::new();
    let mut duplicates = BTreeSet::<u32>::new();
    for (owner, classes, copies) in groups {
        let id = i64::from(owner.0);
        let Some(&term) = graph.ids.get(&id) else {
            return Ok(false);
        };
        let Some(row) = rows.iter().find(|row| row.id == id) else {
            return Ok(false);
        };
        if !graph.terms[term].ports.is_empty() {
            return Ok(false);
        }
        let [first, rest @ ..] = classes.as_slice() else {
            return Ok(false);
        };
        let Some(summary) = summaries.get(*first as usize) else {
            return Ok(false);
        };
        let Some(expected) = summary
            .members
            .checked_mul(copies)
            .filter(|&weight| weight != 0)
        else {
            return Ok(false);
        };
        if graph.closed_weight_total(KIND_ENDPOINT, *first)? != Some(expected) {
            return Ok(false);
        }
        // The domain and its placement-class identifiers differ. Every field
        // identifying the terminal box and its weight still has to match.
        let local = |class| {
            row.domains
                .iter()
                .filter(move |member| member.domain == class && member.kind == KIND_ENDPOINT)
                .map(domain_member)
        };
        if rest.iter().any(|&other| !local(*first).eq(local(other))) {
            return Ok(false);
        }
        domains.extend(classes.iter().map(|&class| (class, owner)));
        duplicates.extend(rest.iter().copied());
    }
    for row in rows.iter() {
        let owning = TermKey(u32::try_from(row.id)?);
        let declaring = inherited.get(&owning).unwrap_or(&owning);
        if row.domains.iter().any(|member| {
            member.kind == KIND_ENDPOINT && domains.get(&member.domain) != Some(declaring)
        }) {
            return Ok(false);
        }
    }
    let keep = |kind, domain| kind != KIND_ENDPOINT || !duplicates.contains(&domain);
    for row in rows {
        row.domains
            .retain(|member| keep(member.kind, member.domain));
    }
    for term in &mut graph.terms {
        term.weights
            .retain(|&(_, kind, domain, _)| keep(kind, domain));
        term.weight_runs.retain(|run| keep(run.kind, run.domain));
    }
    Ok(true)
}

fn domain_member(row: &DomainRow) -> (&[u32], &[u32], u32, u32, u64, &str) {
    (
        &row.first,
        &row.last,
        row.pin,
        row.pin_last,
        row.weight,
        &row.protocol,
    )
}

pub(super) fn answer(
    stored: &StoredModel,
    classes: &[DomainSummary],
    routing: RoutingPolicy,
) -> Result<Option<ReachabilityAnswer>> {
    let model = &stored.model;
    let Some(mut rows) = super::reachability_rows(stored)? else {
        return Ok(None);
    };
    let mut graph = super::reachability_graph(&rows, i64::from(model.root.0))?;
    if routing == RoutingPolicy::ValleyFree {
        crate::term_trace::classify_unranked_compute_interiors(&mut graph, model);
    }
    let inherited = if model.variant_contexts.is_empty() {
        if !model.context_overrides.is_empty()
            || model
                .contexts
                .terms
                .iter()
                .any(|contexts| contexts.len() > 1)
        {
            return Ok(None);
        }
        BTreeMap::new()
    } else {
        let Some(inherited) = inherited_physical_owners(model, &mut rows) else {
            return Ok(None);
        };
        inherited
    };
    let mut additional_copies = BTreeMap::<TermKey, u128>::new();
    for (&variant, &base) in &inherited {
        let copies = additional_copies.entry(base).or_default();
        *copies = copies
            .checked_add(model.variant_count(variant))
            .context("domain placement count overflow")?;
    }
    let mut scopes = Vec::with_capacity(classes.len());
    let mut owners = BTreeMap::new();
    for class in classes {
        let owner = i64::from(class.term.0);
        let Some(&term) = graph.ids.get(&owner) else {
            return Ok(None);
        };
        let Some(&base_copies) = model.placement_counts.get(&class.term) else {
            return Ok(None);
        };
        let covered = if let Some(&inherited_copies) = additional_copies.get(&class.term) {
            // Distinct parent scopes can each declare a class over a subset
            // of the effective owner's placements. A closed, identical body
            // is independent of which subset a class selects.
            graph.terms[term].ports.is_empty()
                && base_copies
                    .checked_add(inherited_copies)
                    .is_some_and(|copies| class.count <= copies)
        } else {
            base_copies == class.count
        };
        if !covered {
            return Ok(None);
        }
        let domain = u32::try_from(class.class)?;
        owners.insert(domain, owner);
        scopes.push((term, domain, class.count));
    }
    if rows.iter().any(|row| {
        let declared = u32::try_from(row.id)
            .ok()
            .and_then(|id| inherited.get(&TermKey(id)))
            .map_or(row.id, |base| i64::from(base.0));
        row.domains.iter().any(|weight| {
            weight.kind == KIND_ENDPOINT && owners.get(&weight.domain) != Some(&declared)
        })
    }) {
        return Ok(None);
    }
    let Some(summary) = Engine::default().single_port_domain_components(&graph.terms, &scopes)
    else {
        return Ok(None);
    };
    let Some(census) = census_from_components(&summary, classes)? else {
        return Ok(None);
    };
    let first = text_first_domain_references(model)?;
    let mut ordered: Vec<_> = classes
        .iter()
        .map(|class| (&first[class.class], class))
        .collect();
    ordered.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name));

    let mut distances = Distances::new(&graph);
    let mut valley_domains = Vec::new();
    let mut longest = None::<(u32, String, String)>;
    let mut unreachable = None;
    for (reference, class) in ordered {
        if class.members == 0 || (class.members == 1 && routing == RoutingPolicy::Any) {
            continue;
        }
        let declared = RowKey {
            term: class.term,
            table: Table::DomainDecls,
            key: reference.row_key.clone(),
        };
        // A grouped declaration can give its blocks a member order other
        // than the merged order of these physical point rows.
        if !model.rows.get(&declared).is_some_and(|row| {
            row["includes"].as_array().is_some_and(Vec::is_empty) && row["scope"].is_null()
        }) {
            return Ok(None);
        }
        let scope = graph.resolve_scope(&reference.address)?;
        if graph.ids.get(&i64::from(class.term.0)) != Some(&scope.term) {
            return Ok(None);
        }
        let mut members = Vec::new();
        let mut unique = BTreeSet::new();
        for row in rows
            .iter()
            .filter(|row| row.id == i64::from(class.term.0))
            .flat_map(|row| &row.domains)
            .filter(|row| row.domain as usize == class.class)
        {
            if row.kind != KIND_ENDPOINT
                || row.weight != 1
                || row.first != row.last
                || row.pin != row.pin_last
            {
                return Ok(None);
            }
            let Some(mut member) = domain_terminal_in(&graph, scope.term, row) else {
                return Ok(None);
            };
            member.path.splice(..0, scope.path.iter().copied());
            let Some(owned) = distances.owned(member) else {
                return Ok(None);
            };
            if !owned.path.starts_with(&scope.path) || !unique.insert(owned.clone()) {
                return Ok(None);
            }
            let name = distances
                .name(&owned)
                .context("missing stored domain terminal name")?;
            members.push((name, owned));
        }
        if members.len() as u128 != class.members {
            return Ok(None);
        }
        members.sort_by(|(a, _), (b, _)| member_order(a, b));
        let (names, terminals): (Vec<_>, Vec<_>) = members.into_iter().unzip();
        if routing == RoutingPolicy::ValleyFree {
            valley_domains.push((u64::try_from(class.count)?, terminals));
            continue;
        }

        // When this first pivot realizes the diameter, flat's exact bound
        // uses its first farthest terminal as the witness. If disconnected,
        // the same pivot gives the first unreachable pair.
        let mut farthest = 0;
        let mut radius = 0;
        for (i, terminal) in terminals.iter().enumerate().skip(1) {
            let Some(hops) = distances.distance(&terminals[0], terminal) else {
                unreachable = Some(format!("none, {} cannot reach {}", names[0], names[i]));
                break;
            };
            if hops > radius {
                (radius, farthest) = (hops, i);
            }
        }
        if unreachable.is_some() {
            break;
        }
        if distances.bound(&terminals, radius, |terminal| {
            Ok(terminal
                .path
                .starts_with(&scope.path)
                .then(|| terminal.clone()))
        })? != Bound::Within
        {
            return Ok(None);
        }
        if longest.as_ref().is_none_or(|(hops, _, _)| radius > *hops) {
            longest = Some((radius, names[0].clone(), names[farthest].clone()));
        }
    }
    if routing == RoutingPolicy::ValleyFree {
        return super::valley::report(
            &mut distances,
            None,
            valley_domains,
            census.required_pairs,
            census.report.compute_count,
        );
    }
    let longest = match (unreachable, longest) {
        (Some(witness), _) => (witness, None),
        (None, Some((hops, from, to))) => (
            format!("{hops} graph-edge hops"),
            Some(format!("between {from} and {to}")),
        ),
        (None, None) => ("no required pairs".to_owned(), None),
    };
    Ok(Some(ReachabilityAnswer {
        reachable_pairs: census.reachable_pairs,
        required_pairs: census.required_pairs,
        report: census.report,
        longest,
    }))
}
