//! Exact policy reachability on NIC attachments to a checked switch graph.
use super::{listed_switches::SwitchGraph, DeviceSites, ATTACHMENT, SWITCH_LINK};
use crate::{
    build::domains::{domain_members_page, DomainSummary},
    term_graph::local_graph::TermRows,
};
use anyhow::Result;
use fabric_analysis::valley_free_summary::{enter, VertexClass};
use fabric_model::normalized::Model;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub struct SwitchDomain {
    /// Reachable peers for each NIC in the domain's canonical member order.
    pub peers: Vec<u64>,
    /// The first unreachable pair, or the first pair at the maximum distance.
    pub witness: Option<(String, String, Option<u32>)>,
}

/// Certify that the domains partition the attached NICs and that every
/// forwarding edge and cable is accounted for before proving an absent path.
pub fn switch_domain_routes(
    model: &Model,
    rows: &[TermRows],
    classes: &[DomainSummary],
    routing: fabric_analysis::RoutingPolicy,
) -> Result<Option<Vec<SwitchDomain>>> {
    if !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || classes.iter().any(|c| c.count != 1)
    {
        return Ok(None);
    }
    let sites = DeviceSites::of(model)?;
    let Some(graph) = SwitchGraph::read(model, rows, &sites) else {
        return Ok(None);
    };
    let ranks = match routing {
        fabric_analysis::RoutingPolicy::Any => None,
        fabric_analysis::RoutingPolicy::ValleyFree => {
            let Some(ranks) = graph.ranks.iter().copied().collect::<Option<Vec<_>>>() else {
                return Ok(None);
            };
            Some(ranks)
        }
    };
    let neighbors: Vec<Vec<usize>> = graph
        .neighbors
        .iter()
        .map(|ports| {
            ports
                .values()
                .copied()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        })
        .collect();
    let mut seen = BTreeSet::new();
    let mut output = Vec::new();
    for class in classes {
        let mut names = domain_members_page(
            model,
            model,
            class.class,
            0,
            0,
            usize::try_from(class.members)?,
        )?;
        if names.len() as u128 != class.members {
            return Ok(None);
        }
        let key = fabric_model::normalized::RowKey {
            term: class.term,
            table: fabric_model::normalized::Table::DomainDecls,
            key: format!("listed:{}", class.first_key),
        };
        if let Some(row) = model.rows.get(&key) {
            let Some(list) = row["members"].as_array() else {
                return Ok(None);
            };
            let Some(list) = list
                .iter()
                .map(|n| n.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
            else {
                return Ok(None);
            };
            if names.len() != list.len()
                || names.iter().collect::<BTreeSet<_>>() != list.iter().collect::<BTreeSet<_>>()
            {
                return Ok(None);
            }
            names = list;
        }
        let mut groups = BTreeMap::<usize, Vec<usize>>::new();
        for (position, name) in names.iter().enumerate() {
            let Some((nic, anchor)) = graph.attachment(model, &sites, name) else {
                return Ok(None);
            };
            if !seen.insert(nic) {
                return Ok(None);
            }
            groups.entry(anchor).or_default().push(position);
        }
        let Some(result) = evaluate(&neighbors, ranks.as_deref(), &names, &groups) else {
            return Ok(None);
        };
        output.push(result);
    }
    Ok((seen.len() == graph.population()).then_some(output))
}

pub(super) fn switch_distances(
    neighbors: &[Vec<usize>],
    ranks: Option<&[u8]>,
    start: usize,
) -> Option<Vec<[u32; 2]>> {
    let mut field = vec![[u32::MAX; 2]; neighbors.len()];
    // A NIC enters the attached crossbar in the ascending phase.
    field[start][0] = 0;
    let mut queue = VecDeque::from([(start, 0)]);
    while let Some((at, phase)) = queue.pop_front() {
        let next = field[at][phase].checked_add(1)?;
        for &peer in &neighbors[at] {
            let next_phase = match ranks {
                None => Some(phase),
                Some(ranks) => enter(
                    VertexClass::Rank(ranks[peer]),
                    phase,
                    usize::from(ranks[at]) + 1,
                )
                .map(|(phase, _)| phase),
            };
            if let Some(phase) = next_phase {
                if field[peer][phase] == u32::MAX {
                    field[peer][phase] = next;
                    queue.push_back((peer, phase));
                }
            }
        }
    }
    Some(field)
}

fn evaluate(
    neighbors: &[Vec<usize>],
    ranks: Option<&[u8]>,
    names: &[String],
    groups: &BTreeMap<usize, Vec<usize>>,
) -> Option<SwitchDomain> {
    let mut peers = vec![0; names.len()];
    let mut missing: Option<(usize, usize)> = None;
    let mut farthest: Option<(u32, (usize, usize))> = None;
    for (&anchor, sources) in groups {
        let field = switch_distances(neighbors, ranks, anchor)?;
        let mut reached = 0u64;
        for (&other, targets) in groups {
            let steps = field[other][0].min(field[other][1]);
            if steps != u32::MAX {
                reached = reached.checked_add(targets.len() as u64)?;
            }
            if other < anchor {
                continue;
            }
            let a = sources[0];
            let b = if anchor == other {
                let Some(&second) = targets.get(1) else {
                    continue;
                };
                second
            } else {
                targets[0]
            };
            let pair = (a.min(b), a.max(b));
            if steps == u32::MAX {
                if missing.is_none_or(|old| pair < old) {
                    missing = Some(pair);
                }
            } else {
                let hops = steps
                    .checked_mul(SWITCH_LINK)?
                    .checked_add(2 * ATTACHMENT)?;
                if farthest.is_none_or(|(max, prior)| hops > max || (hops == max && pair < prior)) {
                    farthest = Some((hops, pair));
                }
            }
        }
        for &position in sources {
            peers[position] = reached.checked_sub(1)?;
        }
    }
    // The unrestricted oracle tightens its diameter lower bound from the
    // first member. If a later pivot improves it, its ordered witness also
    // depends on midpoint order, which the switch quotient does not retain.
    if ranks.is_none() && missing.is_none() && farthest.is_some_and(|(_, pair)| pair.0 != 0) {
        return None;
    }
    let witness = missing
        .map(|pair| (pair, None))
        .or_else(|| farthest.map(|(hops, pair)| (pair, Some(hops))))
        .map(|((a, b), hops)| (names[a].clone(), names[b].clone(), hops));
    Some(SwitchDomain { peers, witness })
}
