//! Prove a nearby minimum path in public hop order. A canonical minimum Any path admitted
//! by ValleyFree is also its first minimum path. Include authored logical adjacency in the proof.

use super::{
    classify_unranked_compute_interiors, resolve_port, Hop, LocalGraphs, Policy, PortAddr,
    StoredModel,
};
use fabric_engine::term_graph::local_graph::{
    rows_with_logical_incidence, PhysicalKind, PortNode, VClass,
};
use fabric_engine::term_graph::physical_hops::{Distances, RouteFailures, Terminal};
use fabric_engine::term_graph::trace_evidence::TraceEvidence;
use fabric_model::normalized::{Model, Table};
use fabric_model::path_order::{compare_paths, least_path};
use std::collections::BTreeSet;

pub(crate) fn ordinary_switch_port(graph: &LocalGraphs, addr: &PortAddr) -> bool {
    let info = &graph.info[addr.term][addr.vertex as usize];
    info.class == VClass::Switching
        && info.physical_kind == PhysicalKind::Port
        && info.node == PortNode::Plain
        && info.pin.is_some()
        && !info.proxy
}

/// A closed common placement has no physical links to other scopes.
/// A logical row resolves both ends below its holder, so rows declared
/// outside that placement and its ancestry cannot alter its routes.
pub(crate) fn physical_route_scope_complete(
    graphs: &LocalGraphs,
    model: &Model,
    has_chains: bool,
    from: &PortAddr,
    to: &PortAddr,
) -> bool {
    let missing =
        |table| table == Table::TopoLogicalLinks || (table == Table::Cables && !has_chains);
    if (!has_chains && model.rows.keys().any(|key| key.table == Table::Cables))
        || model.context_overrides.iter().any(|row| missing(row.table))
        || model
            .placement_overrides
            .iter()
            .any(|row| missing(row.table))
    {
        return false;
    }
    let mut logical = model
        .rows
        .keys()
        .filter(|key| key.table == Table::TopoLogicalLinks)
        .peekable();
    if logical.peek().is_none() {
        return true;
    }
    let mut ancestry = vec![graphs.root];
    let mut closed = None;
    for (&(placement, cell), _) in from.path.iter().zip(&to.path).take_while(|(a, b)| a == b) {
        let parent = *ancestry.last().expect("ancestry includes the root");
        let placed = &graphs.terms[parent].children[placement];
        if graphs.terms[placed.term].ports.is_empty()
            || placed.runs.iter().any(|run| {
                cell >= run.start
                    && cell - run.start < run.len
                    && run.wires.iter().all(Option::is_none)
            })
        {
            closed = Some((placed.term, ancestry.len()));
        }
        ancestry.push(placed.term);
    }
    let Some((term, depth)) = closed else {
        return false;
    };
    let mut relevant: BTreeSet<_> = ancestry.into_iter().take(depth).collect();
    let mut pending = vec![term];
    while let Some(term) = pending.pop() {
        if relevant.insert(term) {
            pending.extend(graphs.terms[term].children.iter().map(|child| child.term));
        }
    }
    logical.all(|key| {
        graphs
            .ids
            .get(&i64::from(key.term.0))
            .is_some_and(|owner| !relevant.contains(owner))
    })
}

pub(crate) fn canonical_nearby_route(
    physical: &LocalGraphs,
    stored: &StoredModel,
    names: [&str; 2],
    policy: Policy,
    failed_cables: &[String],
    physical_failures: &RouteFailures,
) -> Option<Vec<Hop>> {
    if stored.graph.row_count("tg_chain") == 0
        && stored
            .model
            .rows
            .keys()
            .any(|key| key.table == Table::Cables)
    {
        return None;
    }
    let port = |graph: &LocalGraphs, name: &str| {
        let addr = resolve_port(graph, name).ok()?;
        let switch_port = ordinary_switch_port(graph, &addr);
        (graph.info[addr.term][addr.vertex as usize].class == VClass::Endpoint || switch_port)
            .then_some((
                Terminal {
                    path: addr.path,
                    vertex: addr.vertex,
                },
                switch_port,
            ))
    };
    let (mut at, switch_from) = port(physical, names[0])?;
    let (physical_to, switch_to) = port(physical, names[1])?;
    let physical_dist = Distances::with_failures(physical, physical_failures);
    if at == physical_to
        && failed_cables.is_empty()
        && !physical_failures.terminal_failed(&at)
        && (policy == Policy::Any
            || physical_dist.admits_valley_free_walk(std::slice::from_ref(&at)))
    {
        return Some(Vec::new());
    }
    let mut augmented;
    let graph = if stored
        .model
        .rows
        .keys()
        .any(|key| key.table == Table::TopoLogicalLinks)
    {
        let rows = rows_with_logical_incidence(&stored.model, &stored.graph).ok()?;
        augmented = LocalGraphs::from_owned_rows(rows, i64::from(stored.model.root.0)).ok()?;
        if policy == Policy::ValleyFree {
            classify_unranked_compute_interiors(&mut augmented, &stored.model);
        }
        &augmented
    } else {
        physical
    };
    let mut augmented_failures = RouteFailures::default();
    let failures = if std::ptr::eq(graph, physical) {
        physical_failures
    } else {
        augmented_failures
            .add_named_cables(graph, &stored.model, failed_cables)
            .ok()?;
        &augmented_failures
    };
    let distances = Distances::with_failures(graph, failures);
    let (mut here, _) = port(graph, names[0])?;
    let (target, _) = port(graph, names[1])?;
    let labels = distances
        .nearby_distances_to(&here, &target, 5)
        .or_else(|| {
            // A small switching component can have a larger diameter than the short-path
            // search radius. The same complete incidence proof still caps visited terminals.
            if switch_from && switch_to && std::ptr::eq(graph, physical) {
                distances.nearby_distances_to(&here, &target, u32::MAX)
            } else {
                None
            }
        })?;
    let mut left = *labels.get(&here)?;
    let mut terminals = vec![here.clone()];
    let mut path = Vec::new();
    let mut evidence = TraceEvidence::new(physical, &stored.model);
    while left > 0 {
        left -= 1;
        let from = physical_dist.name(&at)?;
        let original = physical_dist.complete_forwarding(&at, false)?;
        let mut choices = Vec::new();
        for next in distances.complete_forwarding(&here, false)? {
            if labels.get(&next.terminal) != Some(&left) {
                continue;
            }
            let to = distances.name(&next.terminal)?;
            let scope = graph.name_of(&next.owner);
            // An augmented-only hop or an ambiguous address needs the general search.
            let edge = original.iter().find(|edge| {
                edge.edge == next.edge
                    && physical.name_of(&edge.owner) == scope
                    && physical_dist.name(&edge.terminal).as_ref() == Some(&to)
            })?;
            let term = physical_dist.term_at(&edge.owner);
            let hop = Hop {
                from: from.clone(),
                to,
                scope,
                term,
                edge: edge.edge,
                cable: physical.is_cable(term, edge.edge),
            };
            let key = if hop.cable {
                let cable = evidence
                    .cable((term, hop.edge), &hop.scope, &hop.from, &hop.to)
                    .ok()??;
                least_path(&cable.segments)?.to_owned()
            } else {
                hop.to.clone()
            };
            choices.push((key, hop, next.terminal, edge.terminal.clone()));
        }
        choices.sort_by(|a, b| {
            compare_paths(&a.0, &b.0).then_with(|| compare_paths(&a.1.to, &b.1.to))
        });
        choices.dedup();
        let mut ordered = choices.into_iter();
        let (key, hop, peer, original_peer) = ordered.next()?;
        // Equal public hop keys use the emitted flat edge ordinal as the final tie.
        // The local edge number does not prove that order across scopes.
        if ordered
            .next()
            .is_some_and(|other| key == other.0 && hop.to == other.1.to)
        {
            return None;
        }
        path.push(hop);
        at = original_peer;
        here = peer;
        terminals.push(here.clone());
    }
    (here == target
        && at == physical_to
        && (policy == Policy::Any || distances.admits_valley_free_walk(&terminals)))
    .then_some(path)
}
