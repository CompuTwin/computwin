//! Articulation inside modules connected by a biconnected switch network.
use super::named_articulation_summary;
use crate::build::paths::DeviceSites;
use crate::term_graph::{
    connectivity::{Engine, KIND_SWITCH},
    local_graph::{LocalGraphs, TermRows},
    physical_hops::DevicePorts,
};
use anyhow::{Context, Result};
use fabric_analysis::RoutingPolicy;
use fabric_model::normalized::{Model, TermKey};
use fabric_model::stage_timing::mark;
use std::collections::BTreeMap;

mod leaf;
pub use leaf::{uniform_leaf_failures, LeafFailures};

#[derive(Default)]
struct Hub {
    kind: Option<TermKey>,
    pins: Vec<bool>,
    peers: Vec<u32>,
}

struct SwitchPorts {
    crossbar: u32,
    vertices: BTreeMap<u32, u32>,
}

/// For each switch term, the local vertices through which every copy joins
/// the external block. A single removed vertex must leave that block connected.
fn external_ports(
    model: &Model,
    rows: &[TermRows],
    owner: usize,
    sites: &DeviceSites,
    ports: &BTreeMap<TermKey, SwitchPorts>,
    routing: RoutingPolicy,
) -> Option<BTreeMap<TermKey, Vec<u32>>> {
    let row = &rows[owner];
    let term = TermKey(u32::try_from(row.id).ok()?);
    let mut hubs = Vec::new();
    hubs.resize_with(sites.size(term)? as usize, Hub::default);
    sites.visit_lanes(term, row, |a @ ((from, _), _), b @ ((to, _), _)| {
        if from == to {
            return None;
        }
        for (((site, kind), pin), peer) in [(a, to), (b, from)] {
            let hub = hubs.get_mut(site as usize)?;
            if hub.kind.replace(kind).is_some_and(|prior| prior != kind) {
                return None;
            }
            let vertex = *ports.get(&kind)?.vertices.get(&pin)? as usize;
            if hub.pins.len() <= vertex {
                hub.pins.resize(vertex + 1, false);
            }
            hub.pins[vertex] = true;
            hub.peers.push(peer);
        }
        Some(())
    })?;
    block_ports(hubs, &model.placement_counts, routing)
}

fn block_ports(
    mut hubs: Vec<Hub>,
    placement_counts: &BTreeMap<TermKey, u128>,
    routing: RoutingPolicy,
) -> Option<BTreeMap<TermKey, Vec<u32>>> {
    let mut classes = BTreeMap::new();
    let mut counts = BTreeMap::new();
    for hub in &mut hubs {
        let Some(kind) = hub.kind else { continue };
        hub.peers.sort_unstable();
        hub.peers.dedup();
        let pins: Vec<_> = hub
            .pins
            .iter()
            .enumerate()
            .filter_map(|(v, &used)| used.then_some(v as u32))
            .collect();
        if pins.len() < 2 || hub.peers.len() < 2 {
            mark("analyze_articulation_insufficient_fabric_neighbors");
            return None;
        }
        if classes.entry(kind).or_insert_with(|| pins.clone()) != &pins {
            mark("analyze_articulation_placement_port_sets_differ");
            return None;
        }
        *counts.entry(kind).or_insert(0u128) += 1;
    }
    if classes.is_empty()
        || counts
            .iter()
            .any(|(kind, count)| placement_counts.get(kind) != Some(count))
    {
        mark("analyze_articulation_partial_switch_inventory");
        return None;
    }
    if !fabric_analysis::connectivity::articulation_points_by(hubs.len(), |v| {
        &hubs[v as usize].peers
    })
    .is_empty()
    {
        mark("analyze_articulation_external_switch_cut");
        return None;
    }
    if routing == RoutingPolicy::ValleyFree {
        // Replace a traversal through a failed switch with a switch of the
        // same kind adjacent to the same peer sites. At either peer, its
        // direct crossbar reaches the alternate port without changing rank.
        let mut neighborhoods = BTreeMap::new();
        for hub in &hubs {
            if let Some(kind) = hub.kind {
                *neighborhoods
                    .entry((kind, hub.peers.as_slice()))
                    .or_insert(0usize) += 1;
            }
        }
        if neighborhoods.values().any(|&copies| copies < 2) {
            return None;
        }
    }
    Some(classes)
}

/// Removing the cables of one external block leaves local components. Each
/// may contain at most one participating switch. Its external ports connect
/// directly to that switch's crossbar. After any single local vertex fails,
/// every surviving external port of the switch can reach the others through
/// the rest of the block. A ring through those ports preserves exactly that
/// property. All remaining physical vertices and edges keep their identities.
pub fn compact_articulation(
    model: &Model,
    rows: &mut [TermRows],
    limit: usize,
) -> Result<Option<(u128, Vec<String>)>> {
    let Some((mut graph, classes, _)) = separate_blocks(model, rows, RoutingPolicy::Any)? else {
        return Ok(None);
    };
    for (kind, pins) in &classes {
        let term = &mut graph.terms[graph.ids[&i64::from(kind.0)]];
        // The adapter assigns dense edge IDs. Append the local bypasses
        // after every physical edge so parallel edges retain their identities.
        let mut next = u128::try_from(term.edges.len())?
            + term
                .edge_runs
                .iter()
                .map(|run| u128::from(run.count) * u128::from(run.outer))
                .sum::<u128>()
            + term
                .ranked_edges
                .iter()
                .map(|run| u128::from(run.count()))
                .sum::<u128>();
        let closing = (pins.len() > 2).then(|| (pins[pins.len() - 1], pins[0]));
        for (a, b) in pins.windows(2).map(|w| (w[0], w[1])).chain(closing) {
            term.edges.push((
                a,
                b,
                u32::try_from(next).context("articulation edge ID overflow")?,
            ));
            next += 1;
        }
    }
    mark("analyze_articulation_separate_switch_blocks");
    Ok(Some(named_articulation_summary(&graph, limit)))
}

type SwitchBlocks = (LocalGraphs, BTreeMap<TermKey, Vec<u32>>, usize);

fn separate_blocks(
    model: &Model,
    rows: &mut [TermRows],
    routing: RoutingPolicy,
) -> Result<Option<SwitchBlocks>> {
    let candidates: Vec<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let term = TermKey(u32::try_from(row.id).ok()?);
            (model.placement_counts.get(&term) == Some(&1)
                && (!row.chains.is_empty()
                    || !row.chain_runs.is_empty()
                    || !row.ranked_chains.is_empty()))
            .then_some(index)
        })
        .collect();
    if candidates.is_empty()
        || rows.iter().any(|row| {
            let cells = model.cells_of(TermKey(row.id as u32));
            !cells
                .iter()
                .map(|cell| i64::from(cell.child.0))
                .eq(row.cells.iter().copied())
        })
    {
        return Ok(None);
    }
    let sites = DeviceSites::of(model)?;
    let ports = rows
        .iter()
        .filter_map(|row| {
            let device = DevicePorts::of(row);
            if routing == RoutingPolicy::ValleyFree {
                use crate::term_graph::local_graph::{TierRole, VClass};
                let bar = row.vertices.get(device.crossbar? as usize)?;
                if bar.class != VClass::Switching
                    || !matches!(
                        bar.tier,
                        Some(TierRole::Leaf | TierRole::Spine | TierRole::Core)
                    )
                {
                    return None;
                }
            }
            let mappings = row
                .vertices
                .iter()
                .filter_map(|vertex| {
                    let pin = vertex.pin?;
                    device.direct.contains(&pin).then_some((pin, vertex.idx))
                })
                .collect();
            Some((
                TermKey(row.id as u32),
                SwitchPorts {
                    crossbar: device.crossbar?,
                    vertices: mappings,
                },
            ))
        })
        .collect();
    for owner in candidates {
        let Some(classes) = external_ports(model, rows, owner, &sites, &ports, routing) else {
            continue;
        };
        let mut graph = without_external_links(rows, owner, i64::from(model.root.0))?;
        if !graph.terms[graph.root].ports.is_empty() {
            continue;
        }
        for term in &mut graph.terms {
            term.weight_runs.clear();
            term.weights.clear();
        }
        for kind in classes.keys() {
            let term = graph.ids[&i64::from(kind.0)];
            graph.terms[term]
                .weights
                .push((ports[kind].crossbar, KIND_SWITCH, 0, 1));
        }
        let summary = Engine::for_reachability().summarize(&graph.terms, graph.root, &[]);
        if summary
            .closed_by_counts
            .keys()
            .any(|counts| counts.get(&(KIND_SWITCH, 0)).copied().unwrap_or(0) > 1)
        {
            continue;
        }
        return Ok(Some((graph, classes, owner)));
    }
    Ok(None)
}

/// Read the topology without the selected cables or domain weights. Restore
/// the borrowed rows before returning, including on adapter errors.
fn without_external_links(rows: &mut [TermRows], owner: usize, root: i64) -> Result<LocalGraphs> {
    use std::mem::take;
    let row = &mut rows[owner];
    let held = (
        take(&mut row.chains),
        take(&mut row.chain_runs),
        take(&mut row.ranked_chains),
        take(&mut row.link_names),
        take(&mut row.link_name_runs),
    );
    let domains: Vec<_> = rows.iter_mut().map(|row| take(&mut row.domains)).collect();
    let graph = LocalGraphs::from_rows(rows, root);
    for (row, domain) in rows.iter_mut().zip(domains) {
        row.domains = domain;
    }
    let row = &mut rows[owner];
    (
        row.chains,
        row.chain_runs,
        row.ranked_chains,
        row.link_names,
        row.link_name_runs,
    ) = held;
    graph
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_cycles_sharing_a_switch_cannot_be_replaced_by_separate_local_blocks() {
        let kind = TermKey(0);
        let graph = |extra_edge| {
            let mut hubs: Vec<_> = (0..5)
                .map(|_| Hub {
                    kind: Some(kind),
                    pins: vec![true, true],
                    peers: Vec::new(),
                })
                .collect();
            let mut edges = vec![(0, 1), (1, 2), (2, 0), (2, 3), (3, 4), (4, 2)];
            if extra_edge {
                edges.push((1, 3));
            }
            for (a, b) in edges {
                hubs[a].peers.push(b as u32);
                hubs[b].peers.push(a as u32);
            }
            hubs
        };
        let counts = BTreeMap::from([(kind, 5)]);
        assert!(block_ports(graph(false), &counts, RoutingPolicy::Any).is_none());
        assert_eq!(
            block_ports(graph(true), &counts, RoutingPolicy::Any),
            Some(BTreeMap::from([(kind, vec![0, 1])]))
        );
    }
}

/// A switch vertex in an endpoint-free residual component cannot strand a
/// terminal when that component attaches to a biconnected fabric at at most
/// one switch. Removing the whole component is at least as severe as failing
/// one of its vertices. Valley-free routing also requires equal-ranked
/// replacements with the same neighbors for every exterior switch.
pub fn unaffected_switch_tier(
    stored: &crate::model_store::StoredModel,
    original: &LocalGraphs,
    tier: crate::term_graph::local_graph::TierRole,
    routing: RoutingPolicy,
) -> Result<bool> {
    use crate::term_graph::{
        connectivity::{KIND_ENDPOINT, KIND_VERTEX},
        local_graph::{rows_for_physical_cuts, PhysicalKind, PortNode, VClass, VertexInfo},
    };
    if original.pendant_nic_domain_membership().is_none() {
        return Ok(false);
    }
    let (mut rows, _) = rows_for_physical_cuts(&stored.model, &stored.graph)?;
    let Some((mut graph, portals, _)) = separate_blocks(&stored.model, &mut rows, routing)? else {
        return Ok(false);
    };
    let mark = |v: &VertexInfo| {
        if v.proxy || v.node != PortNode::Plain {
            return None;
        }
        if v.physical_kind == PhysicalKind::Port && v.class == VClass::Endpoint {
            Some(KIND_ENDPOINT)
        } else if v.tier == Some(tier)
            && matches!(v.physical_kind, PhysicalKind::Port | PhysicalKind::Crossbar)
        {
            Some(KIND_VERTEX)
        } else {
            None
        }
    };
    let mut any = false;
    for (&key, &t) in &graph.ids {
        let Some(&source) = original.ids.get(&key) else {
            return Ok(false);
        };
        if graph.own_vertices[t] != original.own_vertices[source] {
            return Ok(false);
        }
        if routing == RoutingPolicy::ValleyFree {
            if let Some(pins) = portals.get(&TermKey(u32::try_from(key)?)) {
                // The routing reader can classify private host interiors. Use its
                // actual switching roles for the crossbar and each exterior pin.
                let bar = graph.terms[t]
                    .weights
                    .iter()
                    .find_map(|&(v, k, _, _)| (k == KIND_SWITCH).then_some(v));
                let Some(bar) = bar else {
                    return Ok(false);
                };
                for &v in pins.iter().chain(std::iter::once(&bar)) {
                    let raw = &graph.info[t][v as usize];
                    let actual = &original.info[source][v as usize];
                    if actual.class != VClass::Switching
                        || actual.node != raw.node
                        || actual.tier != raw.tier
                        || actual.pin != raw.pin
                    {
                        return Ok(false);
                    }
                }
            }
        }
        for v in 0..graph.own_vertices[t] {
            let info = &graph.info[t][v as usize];
            let was = &original.info[source][v as usize];
            let kind = mark(info);
            if kind != mark(was)
                || (kind.is_some()
                    && (info.pin != was.pin || info.physical_kind != was.physical_kind))
            {
                return Ok(false);
            }
            if let Some(kind) = kind {
                any |= kind == KIND_VERTEX;
                graph.terms[t].weights.push((v, kind, 0, 1));
            }
        }
    }
    if !any || original.ids.len() != graph.ids.len() {
        return Ok(false);
    }
    let summary = Engine::for_reachability().summarize(&graph.terms, graph.root, &[]);
    Ok(summary.closed_by_counts.keys().all(|counts| {
        !counts.contains_key(&(KIND_VERTEX, 0)) || !counts.contains_key(&(KIND_ENDPOINT, 0))
    }))
}
