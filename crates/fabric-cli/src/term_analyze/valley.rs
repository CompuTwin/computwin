//! Exact valley-free reports from held point or affine domain proofs.
use super::{
    affine_domains::{isolated_peak_components, valley_diameters, ValleyDomainDiameter},
    census_from_components, listed_members_from_boxes, reachability_graph, reachability_partitions,
    reachability_rows, ReachabilityAnswer, StoredModel,
};
use anyhow::{Context, Result};
use fabric_analysis::failure::TierReachabilityReport;
use fabric_engine::{
    build::domains::domain_summaries,
    term_graph::physical_hops::{Distances, Terminal},
};
use fabric_model::normalized::{Model, Table};
use std::collections::BTreeMap;

pub(super) fn check_tiers(distances: &Distances<'_>, model: &Model) -> Result<()> {
    if let Err(error) = distances.check_valley_tiers(model) {
        if matches!(
            error.downcast_ref::<fabric_analysis::RoutingError>(),
            Some(fabric_analysis::RoutingError::UnrankedTier { .. })
        ) {
            return Err(error).context("cannot analyze under valley-free routing");
        }
    }
    Ok(())
}

pub(super) fn answer(stored: &StoredModel) -> Result<Option<ReachabilityAnswer>> {
    let root = i64::from(stored.model.root.0);
    let mut classes = domain_summaries(&stored.model, &stored.model)?;
    if classes.is_empty() {
        return super::inferred::answer(stored, fabric_analysis::RoutingPolicy::ValleyFree);
    }
    if classes.iter().any(|class| class.count != 1) {
        return super::repeated::answer(
            stored,
            &classes,
            fabric_analysis::RoutingPolicy::ValleyFree,
        );
    }
    let affine = classes.iter().any(|class| class.term != stored.model.root);
    if affine && classes.iter().any(|class| class.term != classes[0].term) {
        return super::repeated::answer(
            stored,
            &classes,
            fabric_analysis::RoutingPolicy::ValleyFree,
        );
    }
    let packet_domains = !affine
        && stored
            .model
            .rows
            .keys()
            .any(|key| key.table == Table::TopoLogicalLinks);
    classes.sort_by(|a, b| a.first_key.cmp(&b.first_key));
    let Some(rows) = reachability_rows(stored)? else {
        return Ok(None);
    };
    if !affine
        && rows
            .iter()
            .any(|row| row.id != root && !row.domains.is_empty())
    {
        return Ok(None);
    }
    let mut graph = reachability_graph(&rows, root)?;
    check_tiers(&Distances::new(&graph), &stored.model)?;
    if packet_domains
        && !super::affine_domains::proves_root_packet_domains(stored, &graph, &rows, &classes)?
    {
        return Ok(None);
    }
    if !affine {
        crate::term_trace::classify_unranked_compute_interiors(&mut graph, &stored.model);
    }
    let affine = affine || packet_domains;
    if affine {
        if let Some(proof) = isolated_peak_components(stored, &graph, &rows, &classes)? {
            if let Some((from, to)) = proof.witnesses.iter().flatten().next() {
                let Some(census) = census_from_components(&proof.components, &classes)? else {
                    return Ok(None);
                };
                if census.reachable_pairs == census.required_pairs {
                    return Ok(None);
                }
                return Ok(Some(ReachabilityAnswer {
                    reachable_pairs: census.reachable_pairs,
                    required_pairs: census.required_pairs,
                    report: census.report,
                    longest: (format!("none, {from} cannot reach {to}"), None),
                }));
            }
        }
    }
    // The physical census is only a coverage check. Its pair counts are not
    // a routing-policy result because valley-free reachability is not transitive.
    let Some(partitions) = reachability_partitions(&graph) else {
        return Ok(None);
    };
    let Some(census) = census_from_components(&partitions, &classes)? else {
        return Ok(None);
    };
    if affine {
        let pairs = census.required_pairs;
        let compute = census.report.compute_count;
        if let Some(answer) =
            affine_policy_report(stored, &graph, &rows, &classes, &partitions, census)?
        {
            return Ok(Some(answer));
        }
        return super::switch_domains::report(
            stored,
            &rows,
            &classes,
            pairs,
            compute,
            fabric_analysis::RoutingPolicy::ValleyFree,
        );
    }
    let mut distances = Distances::new(&graph);
    let listed: BTreeMap<_, _> = stored
        .model
        .rows
        .iter()
        .filter(|(key, _)| {
            key.table == Table::DomainDecls
                && key.term == stored.model.root
                && key.key.starts_with("listed:")
        })
        .filter_map(|(_, row)| Some((row["key"].as_str()?, row["members"].as_array()?)))
        .collect();
    if classes.iter().any(|class| {
        listed
            .get(class.first_key.as_str())
            .is_none_or(|members| members.len() as u128 != class.members)
    }) {
        return Ok(None);
    }
    let Some(mut domains) = listed_members_from_boxes(&graph, &rows, &classes, &distances) else {
        return Ok(None);
    };
    let mut ordered_domains = Vec::new();
    for class in classes {
        let Some(list) = listed.get(class.first_key.as_str()) else {
            return Ok(None);
        };
        let mut expected = domains
            .remove(&u32::try_from(class.class)?)
            .unwrap_or_default();
        if (list.len() as u128) != class.members || list.len() != expected.len() {
            return Ok(None);
        }
        let mut members = Vec::new();
        for name in *list {
            let Some((path, _, vertex)) =
                name.as_str().and_then(|name| graph.resolve_terminal(name))
            else {
                return Ok(None);
            };
            let Some(terminal) = distances.owned(Terminal { path, vertex }) else {
                return Ok(None);
            };
            if !expected.remove(&terminal) {
                return Ok(None);
            }
            members.push(terminal);
        }
        ordered_domains.push((1, members));
    }
    if !domains.is_empty() {
        return Ok(None);
    }
    let owners = if distances.supports_valley_profiles() {
        None
    } else {
        Some(crate::term_simulate::vertex::Selector::new(
            &graph,
            &stored.model,
        )?)
    };
    report(
        &mut distances,
        owners.as_ref(),
        ordered_domains,
        census.required_pairs,
        census.report.compute_count,
    )
}

// A descending radius proves all pairs reachable. A missing path only
// determines the counts if the ranked relation has been proved to partition
// the domain; otherwise the caller measures individual switch attachments.
fn affine_policy_report(
    stored: &StoredModel,
    graph: &fabric_engine::term_graph::local_graph::LocalGraphs,
    rows: &[fabric_engine::term_graph::local_graph::TermRows],
    classes: &[fabric_engine::build::domains::DomainSummary],
    partitions: &fabric_engine::term_graph::connectivity::Summary,
    census: super::ReachabilityCensus,
) -> Result<Option<ReachabilityAnswer>> {
    let Some(diameters) = valley_diameters(stored, graph, rows, classes, partitions)? else {
        return Ok(None);
    };
    let mut longest = None;
    for result in diameters {
        match result {
            ValleyDomainDiameter::Unreachable { from, to } => {
                let partial =
                    if let Some(partition) = Distances::new(graph).peak_rank_components()? {
                        census_from_components(&partition, classes)?
                    } else {
                        let groups = fabric_engine::term_graph::physical_hops::valley_peer_groups(
                            stored, graph, partitions,
                        )?;
                        groups.and_then(|groups| peer_census(groups, &census))
                    };
                let Some(census) = partial else {
                    return Ok(None);
                };
                if census.reachable_pairs == census.required_pairs {
                    return Ok(None);
                }
                return Ok(Some(ReachabilityAnswer {
                    reachable_pairs: census.reachable_pairs,
                    required_pairs: census.required_pairs,
                    report: census.report,
                    longest: (format!("none, {from} cannot reach {to}"), None),
                }));
            }
            ValleyDomainDiameter::Connected(result) => {
                if longest
                    .as_ref()
                    .is_none_or(|prior: &super::affine_domains::DomainDiameter| {
                        result.hops > prior.hops
                    })
                {
                    longest = Some(result);
                }
            }
        }
    }
    if census.reachable_pairs != census.required_pairs {
        return Ok(None);
    }
    return Ok(longest.map(|longest| ReachabilityAnswer {
        reachable_pairs: census.required_pairs,
        required_pairs: census.required_pairs,
        report: census.report,
        longest: longest.report(),
    }));
}

fn peer_census(
    groups: BTreeMap<(u64, u64), u64>,
    physical: &super::ReachabilityCensus,
) -> Option<super::ReachabilityCensus> {
    let mut report = TierReachabilityReport {
        compute_count: 0,
        fully_reachable: 0,
        partially_reachable: 0,
        isolated: 0,
        avg_reachability: 0.0,
    };
    let mut reachable = 0u128;
    let mut required = 0u128;
    for ((size, peers), count) in groups {
        let needed = size.checked_sub(1)?;
        required += u128::from(needed) * u128::from(count);
        reachable += u128::from(peers) * u128::from(count);
        report.compute_count += count;
        if peers == needed {
            report.fully_reachable += count;
        } else if peers == 0 {
            report.isolated += count;
        } else {
            report.partially_reachable += count;
        }
        report.avg_reachability += count as f64
            * if needed == 0 {
                1.0
            } else {
                peers as f64 / needed as f64
            };
    }
    if report.compute_count != physical.report.compute_count
        || required != u128::from(physical.required_pairs) * 2
        || reachable % 2 != 0
    {
        return None;
    }
    report.avg_reachability /= report.compute_count as f64;
    Some(super::ReachabilityCensus {
        report,
        required_pairs: physical.required_pairs,
        reachable_pairs: (reachable / 2).try_into().ok()?,
    })
}

pub(super) fn report(
    distances: &mut Distances<'_>,
    owners: Option<&crate::term_simulate::vertex::Selector<'_>>,
    ordered_domains: Vec<(u64, Vec<Terminal>)>,
    required_pairs: u64,
    compute_count: u64,
) -> Result<Option<ReachabilityAnswer>> {
    // A full report also certifies absent paths. Tracing can sometimes
    // prove a short positive through partially classified models, which
    // cannot establish every pair's routing disposition here.
    if owners.is_none() && !distances.supports_valley_profiles() {
        return Ok(None);
    }

    let mut reachable_pairs = 0u64;
    let mut report = TierReachabilityReport {
        compute_count,
        fully_reachable: 0,
        partially_reachable: 0,
        isolated: 0,
        avg_reachability: 0.0,
    };
    let mut longest = None;
    let mut unreachable = None;
    for (copies, members) in ordered_domains {
        let size = members.len();
        let mut peers = vec![0usize; size];
        let routes =
            distances.valley_domain_routes(&members, |at| owners?.routing_class(distances, at));
        if routes.is_some() {
            fabric_model::stage_timing::mark("analyze_ranked_domain_states");
        }
        for (i, from) in members.iter().enumerate().take(size.saturating_sub(1)) {
            let targets = &members[i + 1..];
            let lengths = if let Some(routes) = &routes {
                routes.distances_after(i)
            } else if let Some(owners) = owners {
                let Some(lengths) = distances.valley_distances_by_owner(from, targets, |at| {
                    owners.routing_class(distances, at)
                }) else {
                    return Ok(None);
                };
                Some(lengths)
            } else {
                distances.bounded_valley_distances(from, targets)
            };
            for (offset, to) in targets.iter().enumerate() {
                let hops = match &lengths {
                    Some(lengths) => lengths[offset].map(|length| length as usize),
                    None => distances
                        .valley_free_paths(from, to, 1)?
                        .paths
                        .first()
                        .map(Vec::len),
                };
                if let Some(hops) = hops {
                    // Reversing an up-then-down path preserves a single peak
                    // and the same endpoint and transit permissions.
                    peers[i] += 1;
                    peers[i + 1 + offset] += 1;
                    reachable_pairs += copies;
                    if longest.as_ref().is_none_or(|&(max, _, _)| hops > max) {
                        longest = Some((hops, from.clone(), to.clone()));
                    }
                } else if unreachable.is_none() {
                    unreachable = Some((from.clone(), to.clone()));
                }
            }
        }
        for count in peers {
            if count + 1 == size {
                report.fully_reachable += copies;
            } else if count == 0 {
                report.isolated += copies;
            } else {
                report.partially_reachable += copies;
            }
            report.avg_reachability += copies as f64
                * if size > 1 {
                    count as f64 / (size - 1) as f64
                } else {
                    1.0
                };
        }
    }
    if report.compute_count != 0 {
        report.avg_reachability /= report.compute_count as f64;
    }
    let name = |term: &Terminal| {
        distances
            .name(term)
            .context("missing stored domain terminal name")
    };
    let longest = if let Some((from, to)) = unreachable {
        (
            format!("none, {} cannot reach {}", name(&from)?, name(&to)?),
            None,
        )
    } else if let Some((hops, from, to)) = longest {
        (
            format!("{hops} graph-edge hops"),
            Some(format!("between {} and {}", name(&from)?, name(&to)?)),
        )
    } else {
        ("no required pairs".to_owned(), None)
    };
    Ok(Some(ReachabilityAnswer {
        reachable_pairs,
        required_pairs,
        report,
        longest,
    }))
}
