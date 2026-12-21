//! Policy-aware affine first-pivot and descending-center certificates.
use super::{
    disjoint_domain_parts, domain_plans, projection::Projection, route_center, DomainDiameter,
    Members,
};
use anyhow::{Context, Result};
use fabric_engine::{
    build::domains::{member_order, DomainSummary},
    model_store::StoredModel,
    term_graph::{
        connectivity::{Summary, TermId, KIND_ENDPOINT},
        local_graph::{LocalGraphs, TermRows},
        physical_hops::{Terminal, ValleyDistanceField, ValleyLabels},
    },
};
use std::collections::{BTreeMap, BTreeSet};

pub(in super::super) enum ValleyDomainDiameter {
    Connected(DomainDiameter),
    Unreachable { from: String, to: String },
}

/// Every sampled sibling profile starts outside that child. If a reached
/// state was marked under a branch leaving the anchor chain, no family may
/// enter that branch: such a family would need its own marked field.
fn marks_cover_members(
    marks: &[(Terminal, ValleyLabels)],
    anchor: &Terminal,
    scope: &[(usize, u64)],
    members: &[Members],
) -> bool {
    marks.iter().all(|(mark, _)| {
        let depth = mark
            .path
            .iter()
            .zip(&anchor.path)
            .take_while(|(a, b)| a == b)
            .count();
        let Some(needed) = mark.path.get(..=depth) else {
            return true;
        };
        let Some(tail) = needed.strip_prefix(scope) else {
            return true;
        };
        tail.is_empty() || members.iter().all(|family| !family.touches_path(tail))
    })
}

pub(in super::super) fn valley_diameters(
    stored: &StoredModel,
    graph: &LocalGraphs,
    rows: &[TermRows],
    classes: &[DomainSummary],
    partitions: &Summary,
) -> Result<Option<Vec<ValleyDomainDiameter>>> {
    let mut projection = Projection::<ValleyDistanceField>::new(graph);
    if !projection.distances.supports_valley_profiles() || !disjoint_domain_parts(partitions) {
        return Ok(None);
    }
    use fabric_engine::term_graph::physical_hops::{common_switch_cover, CommonSwitchCover};
    if let Some(cover) = common_switch_cover(
        &stored.model,
        rows,
        partitions,
        CommonSwitchCover::MAX_HOPS,
        true,
    )? {
        if let Some(physical) =
            super::physical_pivot_diameters(stored, graph, rows, classes, partitions, Some(&cover))?
        {
            return Ok(Some(
                physical
                    .into_iter()
                    .map(ValleyDomainDiameter::Connected)
                    .collect(),
            ));
        }
    }
    let Some(plans) = domain_plans(stored, graph, rows, classes, &projection.distances, true)?
    else {
        return Ok(None);
    };
    let Some((scope, term, _, _, anchor)) = plans.first() else {
        return Ok(None);
    };
    if plans
        .iter()
        .any(|(at, id, _, _, pivot)| at != scope || id != term || pivot.path != anchor.path)
    {
        return super::separate_pivots(classes, &plans, |batch| {
            valley_diameters(stored, graph, rows, batch, partitions)
        });
    }
    let Some(seeds) = plans
        .iter()
        .map(|(_, _, _, _, pivot)| projection.distances.valley_profile_seeds(pivot))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let seeds = seeds.into_iter().flatten().collect::<Vec<_>>();
    if plans
        .iter()
        .any(|(_, _, members, _, _)| !marks_cover_members(&seeds, anchor, scope, members))
    {
        return Ok(None);
    }
    let pivot_fields = projection
        .distances
        .seeded_valley_fields_from(&seeds, &anchor.path)?;
    let labeled = projection.child_spans(
        *term,
        &pivot_fields[scope.len()],
        plans.iter().flat_map(|(_, _, members, _, _)| members),
    )?;
    let mut outcomes = Vec::new();
    let mut measured = Vec::new();
    for (_, _, members, from, pivot) in &plans {
        let Some(extrema) =
            projection.extrema(anchor, scope, *term, members, &pivot_fields, &labeled)?
        else {
            return Ok(None);
        };
        if let Some(to) = extrema.first_unreachable {
            outcomes.push(ValleyDomainDiameter::Unreachable {
                from: from.clone(),
                to,
            });
            continue;
        }
        let Some((hops, to, target)) = extrema.farthest else {
            return Ok(None);
        };
        measured.push((pivot, target, hops));
        outcomes.push(ValleyDomainDiameter::Connected(DomainDiameter {
            hops,
            from: from.clone(),
            to,
        }));
    }
    if measured.len() == plans.len() {
        if let Some(cap) = measured.iter().map(|(_, _, hops)| *hops).min() {
            if fabric_engine::term_graph::physical_hops::common_switch_cover(
                &stored.model,
                rows,
                partitions,
                cap,
                true,
            )?
            .is_some()
            {
                return Ok(Some(outcomes));
            }
        }
    }
    let mut centers = Vec::with_capacity(measured.len());
    for (pivot, target, hops) in measured {
        let Some(center) = route_center(graph, hops, pivot, &target, &projection.distances)
            .and_then(|point| projection.distances.descending_profile_seed(&point))
        else {
            return Ok(None);
        };
        centers.push(center);
    }
    if !centers.is_empty() {
        let center_fields = projection
            .distances
            .seeded_valley_fields_from(&centers, scope)?;
        let labeled = projection.child_spans(
            *term,
            &center_fields[scope.len()],
            plans.iter().flat_map(|(_, _, members, _, _)| members),
        )?;
        let mut center_iter = centers.iter();
        for ((_, _, members, _, _), outcome) in plans.iter().zip(&outcomes) {
            let ValleyDomainDiameter::Connected(diameter) = outcome else {
                continue;
            };
            let (center, _) = center_iter
                .next()
                .expect("one center for each connected domain");
            let marked_fields;
            let fields = if center
                .path
                .strip_prefix(scope.as_slice())
                .and_then(|tail| tail.first())
                .is_some_and(|&step| members.iter().any(|family| family.touches_path(&[step])))
            {
                marked_fields = projection
                    .distances
                    .seeded_valley_fields_from(&centers, &center.path)?;
                &marked_fields
            } else {
                &center_fields
            };
            let Some(extrema) =
                projection.extrema(center, scope, *term, members, fields, &labeled)?
            else {
                return Ok(None);
            };
            if extrema.first_unreachable.is_some()
                || extrema
                    .farthest
                    .is_none_or(|(radius, _, _)| radius.saturating_mul(2) > diameter.hops)
            {
                return Ok(None);
            }
        }
    }
    Ok(Some(outcomes))
}

pub(in super::super) struct IsolatedPeakCensus {
    pub components: Summary,
    pub witnesses: Vec<Option<(String, String)>>,
}

/// Repeated isolated child shapes contribute one policy component per
/// placement when a ranked center reaches every suffix in the same shape.
pub(in super::super) fn isolated_peak_components(
    stored: &StoredModel,
    graph: &LocalGraphs,
    rows: &[TermRows],
    classes: &[DomainSummary],
) -> Result<Option<IsolatedPeakCensus>> {
    let mut projection = Projection::<ValleyDistanceField>::new(graph);
    let Some(plans) = domain_plans(stored, graph, rows, classes, &projection.distances, false)?
    else {
        return Ok(None);
    };
    // Singleton declarations need a separate placement proof.
    if plans.len() != classes.len() {
        return Ok(None);
    }
    let Some((scope, parent, _, _, _)) = plans.first() else {
        return Ok(None);
    };
    if plans
        .iter()
        .any(|(path, term, _, _, _)| path != scope || term != parent)
        || !projection
            .distances
            .peak_rank_scope_children_are_isolated(scope)?
    {
        return Ok(None);
    }
    let term = &graph.terms[*parent];
    let mut certified = BTreeMap::<TermId, BTreeSet<BTreeSet<Terminal>>>::new();
    let mut summary = Summary::default();
    let mut witnesses = Vec::new();
    for ((_, _, members, from, pivot), class) in plans.iter().zip(classes) {
        let domain = u32::try_from(class.class)?;
        let key = (KIND_ENDPOINT, domain);
        let Some(&pivot_child) = pivot.path.get(scope.len()) else {
            return Ok(None);
        };
        let mut first_unreachable: Option<String> = None;
        let mut by_child = BTreeMap::<usize, Vec<&Members>>::new();
        for family in members {
            let mut first = family.cells.start;
            if (family.placement, first) == pivot_child {
                first += 1;
            }
            if first < family.cells.end {
                let other = family.terminal(scope, first);
                let name = projection
                    .distances
                    .name(&other)
                    .context("saved affine terminal lacks a name")?;
                if first_unreachable
                    .as_ref()
                    .is_none_or(|known| member_order(&name, known).is_lt())
                {
                    first_unreachable = Some(name);
                }
            }
            by_child.entry(family.placement).or_default().push(family);
        }
        witnesses.push(first_unreachable.map(|to| (from.clone(), to)));
        for (placement, families) in by_child {
            let child = term.children[placement].term;
            let known = certified.entry(child).or_default();
            let mut cuts = families
                .iter()
                .flat_map(|family| [family.cells.start, family.cells.end])
                .collect::<Vec<_>>();
            cuts.sort_unstable();
            cuts.dedup();
            for range in cuts.windows(2) {
                let [start, end] = [range[0], range[1]];
                let suffixes = families
                    .iter()
                    .filter(|family| family.cells.contains(&start))
                    .map(|family| family.target.clone())
                    .collect::<BTreeSet<_>>();
                let size = suffixes.len() as u128;
                if size == 0 {
                    continue;
                }
                if size > 1 && !known.contains(&suffixes) {
                    let mut slice = scope.clone();
                    slice.push((placement, start));
                    if !has_local_center(&mut projection, child, &slice, &suffixes)? {
                        return Ok(None);
                    }
                    known.insert(suffixes);
                }
                let copies = u128::from(end - start);
                *summary.closed_counts.entry(key).or_default() += size * copies;
                *summary.closed_pairs.entry(key).or_default() += size * (size - 1) / 2 * copies;
                *summary
                    .closed_components
                    .entry((KIND_ENDPOINT, domain, size))
                    .or_default() += copies;
            }
        }
    }
    Ok(Some(IsolatedPeakCensus {
        components: summary,
        witnesses,
    }))
}

fn has_local_center(
    projection: &mut Projection<'_, ValleyDistanceField>,
    term: TermId,
    scope: &[(usize, u64)],
    targets: &BTreeSet<Terminal>,
) -> Result<bool> {
    let member = targets.first().expect("a nonempty member shape");
    let mut path = scope.to_vec();
    path.extend_from_slice(&member.path);
    let source = Terminal {
        path,
        vertex: member.vertex,
    };
    let Some((mut center, labels)) = projection
        .distances
        .incidents(&source)
        .iter()
        .filter_map(|edge| projection.distances.descending_profile_seed(&edge.terminal))
        .find(|(center, _)| center.path.starts_with(scope))
    else {
        return Ok(false);
    };
    center.path.drain(..scope.len());
    let fields = projection.distances.seeded_valley_term_fields_from(
        term,
        &[(center.clone(), labels)],
        &center.path,
    )?;
    for target in targets {
        if projection.sample(term, target, &center, &fields)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}
