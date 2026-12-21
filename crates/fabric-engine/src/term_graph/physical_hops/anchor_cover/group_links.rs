//! A diameter upper bound from complete local and inter-group switch links.
use super::{complete_declared_nic_partition, DevicePorts, DeviceSites, ATTACHMENT, SWITCH_LINK};
use crate::term_graph::local_graph::TermRows;
use anyhow::Result;
use fabric_model::normalized::{Model, TermKey};
use std::collections::{BTreeMap, BTreeSet};

fn pair<T: Ord>(a: T, b: T) -> (T, T) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

fn complete(vertices: usize, pairs: usize) -> bool {
    vertices > 0 && pairs as u128 == vertices as u128 * (vertices - 1) as u128 / 2
}

/// Every NIC reaches a switch crossbar in two hops. Within each repeated group,
/// every used crossbar pair has a direct three-hop link. One inter-group link
/// for every group pair therefore bounds all NIC pairs by three switch links.
/// Check the group's stored wiring once, then inspect the exterior links.
pub fn repeated_group_hop_bound(model: &Model, rows: &[TermRows], cap: u32) -> Result<bool> {
    if cap < 2 * ATTACHMENT {
        return Ok(false);
    }
    if !complete_declared_nic_partition(&model.placement_counts, rows) {
        return Ok(false);
    }
    let sites = DeviceSites::of(model)?;
    let mut wired = BTreeMap::new();
    let mut ports = BTreeMap::new();
    for row in rows {
        let term = TermKey(u32::try_from(row.id)?);
        ports.insert(term, DevicePorts::of(row));
        if row.has_any_chains() {
            wired.insert(term, row);
        }
    }
    // A fabric enclosing at least two nonempty groups has more device sites
    // than any one of them. Prove containment and disjointness below.
    let Some(fabric) = wired.keys().copied().max_by_key(|term| sites.size(*term)) else {
        return Ok(false);
    };
    let outer = wired.remove(&fabric).expect("selected a wired term");
    if model.placement_counts.get(&fabric) != Some(&1) {
        return Ok(false);
    }
    let mut origins = Vec::new();
    let mut group_switches = BTreeMap::new();
    let mut covered_nics = 0u128;
    for (group, inner) in wired {
        let Some(placements) = sites.attachment_origins(model, fabric, group) else {
            return Ok(false);
        };
        if placements.is_empty()
            || model.placement_counts.get(&group) != Some(&(placements.len() as u128))
        {
            return Ok(false);
        }
        let Some((nic_count, switches)) = local_group(&sites, &ports, group, inner) else {
            return Ok(false);
        };
        covered_nics += nic_count as u128 * placements.len() as u128;
        origins.extend(placements.into_iter().map(|site| (site, group)));
        group_switches.insert(group, switches);
    }
    origins.sort_unstable();
    if origins.len() < 2
        || !origins.windows(2).all(|pair| {
            let (start, group) = pair[0];
            sites
                .size(group)
                .and_then(|size| start.checked_add(size))
                .is_some_and(|end| end <= pair[1].0)
        })
    {
        return Ok(false);
    }
    let total = ports.iter().try_fold(0u128, |sum, (term, port)| {
        sum.checked_add(
            model
                .placement_counts
                .get(term)?
                .checked_mul(port.nics.len() as u128)?,
        )
    });
    if total != Some(covered_nics) {
        return Ok(false);
    }
    let owner = |(site, kind): (u32, TermKey), pin| {
        let i = origins
            .partition_point(|&(base, _)| base <= site)
            .checked_sub(1)?;
        let (base, group) = origins[i];
        (ports.get(&kind)?.direct.contains(&pin)
            && group_switches.get(&group)?.contains(&(site - base, kind)))
        .then_some(i)
    };
    // With one crossbar per group, the exterior links are the switch graph.
    // A port permutation proof gives its exact diameter with a single BFS.
    if group_switches.values().all(|switches| switches.len() == 1) {
        let mut neighbors = vec![BTreeMap::new(); origins.len()];
        let linked = sites.visit_lanes(fabric, outer, |(a, ap), (b, bp)| {
            let (left, right) = (owner(a, ap)?, owner(b, bp)?);
            if neighbors[left].insert(ap, right).is_some()
                || neighbors[right].insert(bp, left).is_some()
            {
                return None;
            }
            Some(())
        });
        if linked.is_some() {
            if let Some(radius) = super::commuting_links::radius(&neighbors) {
                return Ok(radius <= (cap - 2 * ATTACHMENT) / SWITCH_LINK);
            }
        }
    }
    if cap < 2 * ATTACHMENT + 3 * SWITCH_LINK {
        return Ok(false);
    }
    let mut exterior = BTreeSet::new();
    let linked = sites.visit_lanes(fabric, outer, |(a, ap), (b, bp)| {
        let (left, right) = (owner(a, ap)?, owner(b, bp)?);
        if left != right {
            exterior.insert(pair(left, right));
        }
        Some(())
    });
    Ok(linked.is_some() && complete(origins.len(), exterior.len()))
}

/// A group's attachment and complete local mesh are properties of its definition.
fn local_group(
    sites: &DeviceSites,
    ports: &BTreeMap<TermKey, DevicePorts>,
    group: TermKey,
    inner: &TermRows,
) -> Option<(usize, BTreeSet<(u32, TermKey)>)> {
    let mut nics = BTreeSet::new();
    let mut switches = BTreeSet::new();
    let mut local = BTreeSet::new();
    let linked = sites.visit_lanes(group, inner, |(a, ap), (b, bp)| {
        let (lhs, rhs) = (ports.get(&a.1)?, ports.get(&b.1)?);
        if lhs.nics.contains(&ap) && rhs.direct.contains(&bp) {
            nics.insert((a, ap));
            switches.insert(b);
        } else if rhs.nics.contains(&bp) && lhs.direct.contains(&ap) {
            nics.insert((b, bp));
            switches.insert(a);
        } else if lhs.direct.contains(&ap) && rhs.direct.contains(&bp) && a != b {
            switches.extend([a, b]);
            local.insert(pair(a, b));
        } else {
            return None;
        }
        Some(())
    });
    if linked.is_none() || !complete(switches.len(), local.len()) {
        return None;
    }
    Some((nics.len(), switches))
}
