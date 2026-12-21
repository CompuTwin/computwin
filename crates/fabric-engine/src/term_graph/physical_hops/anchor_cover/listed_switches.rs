//! Exact listed NIC diameter on a checked physical switch graph.
use super::{
    commuting_links, complete_declared_nic_partition, DevicePorts, DeviceSites, ATTACHMENT,
    SWITCH_LINK,
};
use crate::term_graph::local_graph::{PhysicalKind, TermRows};
use anyhow::Result;
use fabric_model::normalized::{Model, TermKey};
use std::collections::{BTreeMap, BTreeSet};

/// Every cable connects two switch ports or a NIC to one switch. Collapse each
/// checked switch star to its crossbar and keep the declaration's NIC order.
/// A missing NIC on some routers is fine if the first NIC attains the bound.
pub fn ordered_switch_diameter(
    model: &Model,
    rows: &[TermRows],
    names: &[&str],
) -> Result<Option<(u32, usize)>> {
    if names.len() < 2
        || (rows.iter().any(|row| !row.domains.is_empty())
            && !complete_declared_nic_partition(&model.placement_counts, rows))
    {
        return Ok(None);
    }
    let sites = DeviceSites::of(model)?;
    let Some((hops, far, transitive_bound)) = measure(model, rows, names, &sites) else {
        return Ok(None);
    };
    if transitive_bound || super::repeated_group_hop_bound(model, rows, hops)? {
        return Ok(Some((hops, far)));
    }
    Ok(None)
}

fn measure(
    model: &Model,
    rows: &[TermRows],
    names: &[&str],
    sites: &DeviceSites,
) -> Option<(u32, usize, bool)> {
    let graph = SwitchGraph::read(model, rows, sites)?;
    if names.len() != graph.nics.len() {
        return None;
    }
    let mut seen = BTreeSet::new();
    let ordered: Vec<_> = names
        .iter()
        .map(|name| {
            let (address, anchor) = graph.attachment(model, sites, name)?;
            seen.insert(address).then_some(anchor)
        })
        .collect::<Option<_>>()?;
    let neighbors = graph.neighbors;
    let field = commuting_links::distances(&neighbors, ordered[0])?;
    let radius = ordered.iter().map(|&i| field[i]).max()?;
    let transitive_bound =
        field.iter().all(|&n| n <= radius) && commuting_links::translations(&neighbors).is_some();
    let far = ordered
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, i)| field[**i] == radius)?
        .0;
    Some((
        radius
            .checked_mul(SWITCH_LINK)?
            .checked_add(2 * ATTACHMENT)?,
        far,
        transitive_bound,
    ))
}

pub(super) struct SwitchGraph<'a> {
    pub(super) neighbors: Vec<BTreeMap<u32, usize>>,
    pub(super) ranks: Vec<Option<u8>>,
    nics: BTreeMap<(u32, u32), usize>,
    nic_names: BTreeMap<(TermKey, &'a str), u32>,
}

impl<'a> SwitchGraph<'a> {
    pub(super) fn read(model: &Model, rows: &'a [TermRows], sites: &DeviceSites) -> Option<Self> {
        let mut ports = BTreeMap::new();
        let mut nic_names = BTreeMap::new();
        let mut population = 0u128;
        for row in rows {
            // Additional physical edges would change the quotient metric.
            if !row.scoped_forwarding.is_empty()
                || !row.internal_edges.is_empty()
                || !row.vertex_aliases.is_empty()
            {
                return None;
            }
            let term = TermKey(u32::try_from(row.id).ok()?);
            let p = DevicePorts::of(row);
            let spokes = row
                .forwarding_runs
                .iter()
                .try_fold(row.forwarding.len() as u64, |n, r| {
                    n.checked_add(r.count.checked_mul(r.outer)?)
                })?;
            if !p.nics.is_empty() {
                if p.nics.len() != row.vertices.len() || spokes != 0 {
                    return None;
                }
                population = population.checked_add(
                    model
                        .placement_counts
                        .get(&term)?
                        .checked_mul(p.nics.len() as u128)?,
                )?;
                for nic in &row.vertices {
                    if nic.physical_kind != PhysicalKind::Port
                        || nic_names
                            .insert((term, nic.pin_name.as_deref()?), nic.pin?)
                            .is_some()
                    {
                        return None;
                    }
                }
            } else if !row.vertices.is_empty() {
                if p.crossbar.is_none()
                    || p.direct.len() + 1 != row.vertices.len()
                    || spokes != p.direct.len() as u64
                {
                    return None;
                }
            } else if spokes != 0 {
                return None;
            }
            ports.insert(term, p);
        }
        let mut links = BTreeMap::<u32, BTreeMap<u32, u32>>::new();
        let mut nics = BTreeMap::new();
        let mut switch_ranks = BTreeMap::new();
        let mut occupied = BTreeMap::new();
        for row in rows.iter().filter(|r| r.has_any_chains()) {
            let term = TermKey(u32::try_from(row.id).ok()?);
            let bases = sites.attachment_origins(model, model.root, term)?;
            for base in bases {
                sites.visit_lanes(term, row, |((a, ak), ap), ((b, bk), bp)| {
                    let (a, b) = (a.checked_add(base)?, b.checked_add(base)?);
                    for (at, peer) in [((a, ap), (b, bp)), ((b, bp), (a, ap))] {
                        if occupied.insert(at, peer).is_some_and(|old| old != peer) {
                            return None;
                        }
                    }
                    let (a_ports, b_ports) = (ports.get(&ak)?, ports.get(&bk)?);
                    if a_ports.direct.contains(&ap) && b_ports.direct.contains(&bp) {
                        switch_ranks.insert(a, a_ports.rank);
                        switch_ranks.insert(b, b_ports.rank);
                        links.entry(a).or_default().insert(ap, b);
                        links.entry(b).or_default().insert(bp, a);
                    } else if a_ports.nics.contains(&ap) && b_ports.direct.contains(&bp) {
                        switch_ranks.insert(b, b_ports.rank);
                        links.entry(b).or_default();
                        nics.insert((a, ap), b);
                    } else if b_ports.nics.contains(&bp) && a_ports.direct.contains(&ap) {
                        switch_ranks.insert(a, a_ports.rank);
                        links.entry(a).or_default();
                        nics.insert((b, bp), a);
                    } else {
                        return None;
                    }
                    Some(())
                })?;
            }
        }
        if nics.len() as u128 != population {
            return None;
        }
        let indices: BTreeMap<_, _> = links
            .keys()
            .enumerate()
            .map(|(i, &site)| (site, i))
            .collect();
        let neighbors: Vec<BTreeMap<u32, usize>> = links
            .values()
            .map(|map| {
                map.iter()
                    .map(|(&pin, site)| Some((pin, *indices.get(site)?)))
                    .collect::<Option<_>>()
            })
            .collect::<Option<_>>()?;

        let ranks = links
            .keys()
            .map(|site| switch_ranks.get(site).copied().flatten())
            .collect();
        let nics = nics
            .into_iter()
            .map(|(address, site)| Some((address, *indices.get(&site)?)))
            .collect::<Option<_>>()?;
        Some(Self {
            neighbors,
            ranks,
            nics,
            nic_names,
        })
    }

    pub(super) fn population(&self) -> usize {
        self.nics.len()
    }

    pub(super) fn attachment(
        &self,
        model: &Model,
        sites: &DeviceSites,
        name: &str,
    ) -> Option<((u32, u32), usize)> {
        let (owner, pin) = name.rsplit_once('/')?;
        let path = model.chain_of_path(owner)?;
        let (site, term) = sites.device(model.root, path.into_iter().map(Some))?;
        let address = (site, *self.nic_names.get(&(term, pin))?);
        Some((address, *self.nics.get(&address)?))
    }
}
