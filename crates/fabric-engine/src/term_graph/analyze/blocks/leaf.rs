//! Exact failures of uniformly wired access switches on a certified switch backbone.
use super::separate_blocks;
use crate::{
    build::paths::DeviceSites,
    model_store::StoredModel,
    term_graph::{
        chains::ChainSource,
        connectivity::{Engine, KIND_ENDPOINT},
        local_graph::{
            rows_for_physical_cuts, LocalGraphs, PhysicalKind, PortNode, TermRows, TierRole, VClass,
        },
        physical_hops::DevicePorts,
    },
};
use anyhow::Result;
use fabric_analysis::RoutingPolicy;
use fabric_model::normalized::{Model, TermKey};
use std::collections::{BTreeMap, BTreeSet};
mod domains;

/// Each copy has the same access pins and the same in-domain survivor losses.
pub struct LeafFailures {
    pub term: usize,
    pub crossbar: u32,
    pub access: BTreeSet<u32>,
    pub copies: usize,
    pub cut_off_devices: usize,
    pub crossbar_pairs: u64,
    pub access_pairs: u64,
    pub unused_ports: u64,
}

fn leaf_definition(model: &Model, rows: &[TermRows]) -> Option<TermKey> {
    let table: BTreeMap<_, _> = rows.iter().map(|r| (r.id, r)).collect();
    let mut definition = None;
    let mut ancestors = BTreeSet::new();
    for key in model.terms_bottom_up() {
        let r = table.get(&i64::from(key.0))?;
        let has_leaf = r.vertices.iter().any(|v| v.tier == Some(TierRole::Leaf));
        if has_leaf && definition.replace(key).is_some() {
            return None;
        }
        if has_leaf || r.cells.iter().any(|c| ancestors.contains(c)) {
            // These edges can reach a leaf through an ancestor's scoped vertex.
            if !r.scoped_forwarding.is_empty()
                || !r.internal_edges.is_empty()
                || !r.vertex_aliases.is_empty()
            {
                return None;
            }
            ancestors.insert(r.id);
        }
    }
    definition
}

fn access_vertices(
    rows: &[TermRows],
    backbone: usize,
    leaf: TermKey,
    model: &Model,
    direct: &BTreeSet<u32>,
) -> Option<BTreeSet<u32>> {
    let sites = DeviceSites::of(model).ok()?;
    let nics: BTreeSet<_> = rows
        .iter()
        .flat_map(|r| {
            r.vertices.iter().filter_map(move |v| {
                (v.class == VClass::Endpoint
                    && v.node == PortNode::Plain
                    && v.physical_kind == PhysicalKind::Port)
                    .then_some((TermKey(u32::try_from(r.id).ok()?), v.pin?))
            })
        })
        .collect();
    let mut owner = None;
    let mut attached = BTreeMap::<u32, BTreeSet<u32>>::new();
    let mut seen = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        if i == backbone {
            continue;
        }
        let key = TermKey(u32::try_from(row.id).ok()?);
        sites.visit_lanes(key, row, |a, b| {
            let ((site, pin), (host, nic)) = [(a, b), (b, a)].into_iter().find_map(
                |(((site, kind), pin), ((host, kind_nic), nic))| {
                    (kind == leaf && direct.contains(&pin) && nics.contains(&(kind_nic, nic)))
                        .then_some(((site, pin), (host, nic)))
                },
            )?;
            if owner.replace(key).is_some_and(|old| old != key)
                || !attached.entry(site).or_default().insert(pin)
                || !seen.insert((host, nic))
            {
                return None;
            }
            Some(())
        })?;
    }
    let copies = *model.placement_counts.get(&owner?)?;
    if (attached.len() as u128).checked_mul(copies)? != *model.placement_counts.get(&leaf)? {
        return None;
    }
    let mut patterns = attached.into_values();
    let first = patterns.next()?;
    patterns.all(|p| p == first).then_some(first)
}

pub fn uniform_leaf_failures(
    stored: &StoredModel,
    original: &LocalGraphs,
    routing: RoutingPolicy,
) -> Result<Option<LeafFailures>> {
    let (mut rows, inferred) = rows_for_physical_cuts(&stored.model, &stored.graph)?;
    if inferred {
        return Ok(None);
    }
    let Some(leaf) = leaf_definition(&stored.model, &rows) else {
        return Ok(None);
    };
    let Some(sizes) = domains::distinct_host_domains(&stored.model, &rows) else {
        return Ok(None);
    };
    let Some(&size) = sizes.values().next() else {
        return Ok(None);
    };
    if !sizes.values().all(|&s| s == size) {
        return Ok(None);
    }
    let Some(members) = sizes
        .values()
        .try_fold(0u128, |total, &count| total.checked_add(count))
    else {
        return Ok(None);
    };
    if original.pendant_nic_domain_membership() != Some(members) {
        return Ok(None);
    }
    // Every domain must be connected before the failure. An individual switch
    // cannot mix sites of different domains in one connected component here.
    let mut terms = original.physical_terms();
    terms[original.root].ports.clear();
    let summary = Engine::for_reachability().summarize(&terms, original.root, &[]);
    let mut connected = BTreeSet::new();
    for (counts, &copies) in &summary.closed_by_counts {
        let mut group = counts.iter().filter(|((k, _), _)| *k == KIND_ENDPOINT);
        if let Some((&(_, domain), &n)) = group.next() {
            if copies != 1 || n != size || group.next().is_some() || !connected.insert(domain) {
                return Ok(None);
            }
        }
    }
    if !sizes.keys().copied().eq(connected) {
        return Ok(None);
    }
    drop(terms);
    if routing == RoutingPolicy::ValleyFree {
        use crate::term_graph::physical_hops::{common_switch_cover, CommonSwitchCover};
        // Every pair must have an intact ranked path. The physical component
        // can also contain pairs whose only route crosses a routing valley.
        if common_switch_cover(
            &stored.model,
            &rows,
            &summary,
            CommonSwitchCover::MAX_HOPS,
            true,
        )?
        .is_none()
        {
            return Ok(None);
        }
        for row in &rows {
            let Some(&t) = original.ids.get(&row.id) else {
                return Ok(None);
            };
            for raw in &row.vertices {
                let used = raw.tier.is_some() && raw.class == VClass::Switching
                    || raw.class == VClass::Endpoint;
                if used {
                    let Some(info) = original.info[t].get(raw.idx as usize) else {
                        return Ok(None);
                    };
                    if info.proxy
                        || raw.tier != info.tier
                        || raw.class != info.class
                        || raw.node != info.node
                        || raw.pin != info.pin
                        || raw.physical_kind != info.physical_kind
                    {
                        return Ok(None);
                    }
                }
            }
        }
    }
    let Some((residual, external, backbone)) = separate_blocks(&stored.model, &mut rows, routing)?
    else {
        return Ok(None);
    };
    drop(residual);
    let Some(exterior) = external.get(&leaf) else {
        return Ok(None);
    };
    let Some(row) = rows.iter().find(|r| r.id == i64::from(leaf.0)) else {
        return Ok(None);
    };
    let ports = DevicePorts::of(row);
    let Some(crossbar) = ports.crossbar else {
        return Ok(None);
    };
    // A direct edge to the crossbar is insufficient when a bypass exists.
    let mut star = BTreeSet::new();
    for (a, b) in row.forwarding.iter().copied().chain(
        row.forwarding_runs
            .iter()
            .flat_map(|r| r.rows().map(|(a, b, _)| (a, b))),
    ) {
        let pin = if a == crossbar {
            b
        } else if b == crossbar {
            a
        } else {
            return Ok(None);
        };
        if !star.insert(pin) {
            return Ok(None);
        }
    }
    if row.vertices.len() != star.len() + 1 || ports.direct.len() != star.len() {
        return Ok(None);
    }
    let Some(access) = access_vertices(&rows, backbone, leaf, &stored.model, &ports.direct) else {
        return Ok(None);
    };
    let access: BTreeSet<u32> = row
        .vertices
        .iter()
        .filter(|v| v.pin.is_some_and(|p| access.contains(&p)))
        .map(|v| v.idx)
        .collect();
    if exterior.iter().any(|p| access.contains(p)) {
        return Ok(None);
    }
    let m = access.len() as u128;
    let copies = stored.model.placement_counts[&leaf];
    let Some(remaining) = size.checked_sub(m) else {
        return Ok(None);
    };
    if m == 0 || size < 2 || m.checked_mul(copies) != Some(members) {
        return Ok(None);
    }
    // A sole remaining member also loses its final supplier in this domain.
    // The proved host-domain uniqueness makes its device distinct from all
    // devices served by the failed switch.
    let cut_off_devices = access.len().checked_add(usize::from(remaining == 1));
    let Some(cut_off_devices) = cut_off_devices else {
        return Ok(None);
    };
    let Some(crossbar_pairs) = domains::stranded_pairs(size, m) else {
        return Ok(None);
    };
    let Some(access_pairs) = domains::stranded_pairs(size, 1) else {
        return Ok(None);
    };
    Ok(Some(LeafFailures {
        term: original.ids[&row.id],
        crossbar,
        unused_ports: (star.len() - access.len() - exterior.len()).try_into()?,
        access,
        copies: copies.try_into()?,
        cut_off_devices,
        crossbar_pairs,
        access_pairs,
    }))
}
