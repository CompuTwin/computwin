//! Exact inferred cuts when logical incidence makes the physical component larger.
use super::{nic_port_count, switch_types, FlatVertexKey, Scope, Whole, MAX_COMPONENTS};
use crate::term_graph::{
    connectivity::{Counts, Engine, LocalGraph, Summary, KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX},
    folds,
    local_graph::LocalGraphs,
    network,
};
use anyhow::Result;
use fabric_analysis::check_summary as cs;
use fabric_model::normalized::{Model, Table, TermKey};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn rows(
    scope: &Scope<'_, '_>,
    model: &Model,
    failure: &cs::FullMeshUnreachable,
) -> Result<Option<(cs::ReachabilitySummary, cs::PartitionSummary)>> {
    let cx = scope.cx;
    let fc = scope.fc;
    if !scope.global
        || failure.cut.is_none()
        || !(model.present.contains(&Table::TopoInstances)
            || model.present.contains(&Table::TopoLogicalLinks))
        || fc.components.len() as u128 > MAX_COMPONENTS
        || scope.total_members() != nic_port_count(cx)?
    {
        return Ok(None);
    }
    let mut anchors = BTreeMap::new();
    let mut hubs = 0;
    for component in &fc.components {
        let members = component.members.get(&0).copied().unwrap_or_default();
        if members == 0 || component.hubs == 0 || component.direct_peer_ports != 0 {
            return Ok(None);
        }
        let switches = u128::from(component.hubs);
        *anchors.entry((members, switches)).or_insert(0) += 1;
        hubs += switches;
    }
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let switches = switch_types(cx)?;
    if switches.iter().any(|(term, _, nvlink, _)| {
        *nvlink || order.device(*term).is_none_or(|device| device.composite)
    }) || switches.iter().map(|(_, _, _, n)| *n).sum::<u128>() != hubs
    {
        return Ok(None);
    }

    let (mut physical_rows, partition_rows) = folds::physical_rows_and_partition_rows(cx, model)?;
    network::mark_inferred_nics(&mut physical_rows);
    let Some(usable) = network::connected_nics(cx, model, &physical_rows)? else {
        return Ok(None);
    };
    let partition_rows = match partition_rows {
        Some(mut logical) => {
            network::mark_inferred_nics(&mut logical);
            logical
        }
        None => physical_rows,
    };
    let graph = LocalGraphs::from_owned_rows(partition_rows, i64::from(model.root.0))?;
    let terms = graph.physical_terms();
    let owners = switches.into_iter().map(|(term, _, _, _)| term).collect();
    let mut engine = Engine::default();
    if !one_component_per_switch(&mut engine, model, &graph, &terms, &owners)? {
        return Ok(None);
    }
    let physical = engine.summarize(&terms, graph.root, &[]);
    if !physical.classes.is_empty() || !usable.classes.is_empty() {
        return Ok(None);
    }

    // Both projections use edges of the full graph. The skeleton follows
    // closed physical paths, and the usable graph is a subset of legal
    // fabric-only paths. Equal marked component counts prove neither
    // projection splits a NIC group or loses one of its switching owners.
    if marked_components(&physical) != anchors || marked_components(&usable) != anchors {
        return Ok(None);
    }
    let mut idle = 0;
    let mut sizes = Vec::with_capacity(fc.components.len());
    for (counts, &copies) in &physical.closed_by_counts {
        let size = counts.get(&(KIND_VERTEX, 0)).copied().unwrap_or_default();
        if members_and_switches(counts) == (0, 0) {
            if size > 0 {
                idle += copies;
            }
        } else if size == 0 {
            return Ok(None);
        } else {
            sizes.extend(std::iter::repeat_n(
                u64::try_from(size)?,
                usize::try_from(copies)?,
            ));
        }
    }
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let cut = failure.cut.clone();
    let Ok(fabric) = scope.inferred_fabric_unreachable(cut.clone()) else {
        return Ok(None);
    };
    Ok(Some((
        fabric,
        cs::PartitionSummary::Mismatch {
            global: true,
            num_components: sizes.len(),
            component_sizes: sizes,
            declared_domains: 1,
            origin: cs::SummaryOrigin::Inferred,
            components_without_endpoints_or_switches: usize::try_from(idle)?,
            cut,
        },
    )))
}

fn members_and_switches(counts: &Counts) -> (u128, u128) {
    (
        counts.get(&(KIND_ENDPOINT, 0)).copied().unwrap_or_default(),
        counts.get(&(KIND_SWITCH, 0)).copied().unwrap_or_default(),
    )
}

fn marked_components(summary: &Summary) -> BTreeMap<(u128, u128), u128> {
    let mut marked = BTreeMap::new();
    for (counts, &copies) in &summary.closed_by_counts {
        let signature = members_and_switches(counts);
        if signature != (0, 0) {
            *marked.entry(signature).or_insert(0) += copies;
        }
    }
    marked
}

/// A switch's name can belong to any component containing one of its
/// vertices. Prove each placed switch is a single owner of all its physical
/// vertices, so the crossbar weight identifies that name completely.
fn one_component_per_switch(
    engine: &mut Engine,
    model: &Model,
    graph: &LocalGraphs,
    terms: &[LocalGraph],
    switches: &BTreeSet<TermKey>,
) -> Result<bool> {
    for (&id, &local) in &graph.ids {
        let key = TermKey(u32::try_from(id)?);
        let base = model.terms[&key].variant_of.unwrap_or(key);
        if !switches.contains(&base) {
            continue;
        }
        if !graph.cell_child[local].is_empty() {
            return Ok(false);
        }
        let size = u128::from(graph.own_vertices[local]);
        let summary = engine.summarize(terms, local, &[]);
        let holds_switch = |counts: &Counts| {
            counts.get(&(KIND_SWITCH, 0)) == Some(&1)
                && counts.get(&(KIND_VERTEX, 0)) == Some(&size)
        };
        if !summary
            .closed_by_counts
            .iter()
            .any(|(counts, &copies)| copies == 1 && holds_switch(counts))
            && !summary
                .classes
                .iter()
                .any(|class| holds_switch(&class.counts))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_outside_its_usable_nic_component_changes_the_cut() {
        let physical = LocalGraph {
            vertices: 6,
            edges: vec![(0, 1, 0), (1, 2, 1), (3, 4, 2), (4, 5, 3)],
            weights: vec![
                (0, KIND_ENDPOINT, 0, 1),
                (2, KIND_SWITCH, 0, 1),
                (3, KIND_ENDPOINT, 0, 1),
                (5, KIND_SWITCH, 0, 1),
            ],
            ..LocalGraph::default()
        };
        let before = Engine::default().summarize(std::slice::from_ref(&physical), 0, &[]);
        let mut usable = physical;
        usable.edges.pop();
        let after = Engine::default().summarize(&[usable], 0, &[]);
        assert_eq!(before.closed_pairs, after.closed_pairs);
        assert_eq!(marked_components(&before), BTreeMap::from([((1, 1), 2)]));
        assert_eq!(
            marked_components(&after),
            BTreeMap::from([((1, 1), 1), ((1, 0), 1), ((0, 1), 1)])
        );
    }
}
