//! Global diagnostic for separate placements of one closed, connected switch fabric.
use super::{
    device_vertices, global_inferred_nics, inferred_component_paths, nic_port_count, switch_types,
    BuildCx, FabricComponents, FlatVertexKey, LocalCell, Scope, Whole, MAX_COMPONENTS,
};
use crate::{
    build::constraints::resolve_from,
    term_graph::{
        connectivity::{Engine, KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX},
        folds,
        local_graph::LocalGraphs,
        network,
    },
};
use anyhow::Result;
use fabric_analysis::check_summary as cs;
use fabric_model::normalized::{Model, Table};
use std::collections::BTreeSet;

pub(super) struct Rows {
    pub(super) full_mesh: cs::ReachabilitySummary,
    pub(super) fabric_only: cs::ReachabilitySummary,
    pub(super) partitions: cs::PartitionSummary,
}

pub(super) fn rows(cx: &BuildCx<'_>, model: &Model, fc: &FabricComponents) -> Result<Option<Rows>> {
    let ids = cx.ids();
    let root = ids.root();
    let copies = ids.block(root).cells.len();
    if fc.unsupported.is_some()
        || copies < 2
        || copies as u128 > MAX_COMPONENTS
        || fc.components.len() != copies
        || model.terms.values().any(|term| term.variant_of.is_some())
        || model
            .rows
            .keys()
            .any(|key| matches!(key.table, Table::TopoInstances | Table::TopoLogicalLinks))
    {
        return Ok(None);
    }
    let child = ids.child(root, LocalCell(0));
    if (1..copies).any(|cell| ids.child(root, LocalCell(cell as u32)) != child) {
        return Ok(None);
    }
    let Some(nics) = global_inferred_nics(fc).filter(|&nics| nics != 0) else {
        return Ok(None);
    };
    if nics != nic_port_count(cx)? {
        return Ok(None);
    }

    let order = cx.get::<FlatVertexKey>(Whole)?;
    let switches = switch_types(cx)?;
    if switches.iter().any(|(term, _, nvswitch, _)| {
        *nvswitch || order.device(*term).is_none_or(|device| device.composite)
    }) {
        return Ok(None);
    }
    let switches: u128 = switches.iter().map(|(_, _, _, count)| count).sum();
    let mut saved = folds::physical_rows(cx, model)?;
    network::mark_inferred_nics(&mut saved);
    let Some(usable) = network::connected_nics(cx, model, &saved)? else {
        return Ok(None);
    };
    let graph = LocalGraphs::from_owned_rows(saved, i64::from(model.root.0))?;
    let Some(&local) = graph.ids.get(&i64::from(child.0)) else {
        return Ok(None);
    };
    let terms = graph.physical_terms();
    if !terms[local].ports.is_empty()
        || !terms[graph.root].ports.is_empty()
        || graph.own_vertices[graph.root] != 0
        || graph.cell_child[graph.root].len() != copies
        || graph.cell_child[graph.root]
            .iter()
            .any(|&child| child != local)
    {
        return Ok(None);
    }
    let mut engine = Engine::default();
    let held = engine.summarize(&terms, local, &[]);
    let Some((counts, &1)) = held
        .closed_by_counts
        .iter()
        .next()
        .filter(|_| held.closed_by_counts.len() == 1)
    else {
        return Ok(None);
    };
    let (Some(&size), Some(&members)) = (
        counts.get(&(KIND_VERTEX, 0)),
        counts.get(&(KIND_ENDPOINT, 0)),
    ) else {
        return Ok(None);
    };
    let physical = engine.summarize(&terms, graph.root, &[]);
    // Both component summaries must hold every NIC and every switching
    // owner in the same closed copies. The physical vertex count also
    // excludes an omitted switch port or an unaccounted component.
    let Some(&hubs) = counts.get(&(KIND_SWITCH, 0)) else {
        return Ok(None);
    };
    if hubs.checked_mul(copies as u128) != Some(switches)
        || physical.closed_by_counts.len() != 1
        || physical.closed_by_counts.get(counts) != Some(&(copies as u128))
        || size.checked_mul(copies as u128) != Some(device_vertices(cx)?)
        || members.checked_mul(copies as u128) != Some(nics)
        || fc.components.iter().any(|component| {
            component.members.get(&0) != Some(&members)
                || u128::from(component.hubs) != hubs
                || component.direct_peer_ports != 0
        })
    {
        return Ok(None);
    }
    if !usable.classes.is_empty()
        || usable.closed_by_counts.len() != 1
        || !usable.closed_by_counts.iter().any(|(counts, &count)| {
            count == copies as u128
                && counts.get(&(KIND_ENDPOINT, 0)) == Some(&members)
                && counts.get(&(KIND_SWITCH, 0)) == Some(&hubs)
        })
    {
        return Ok(None);
    }

    drop(terms);
    drop(graph);

    // Bind each inferred component to a distinct closed owner. Its NIC
    // and switch counts match the exact component inside that copy.
    let mut owners = BTreeSet::new();
    for component in 0..copies {
        let sample = inferred_component_paths(cx, fc, component, 1)?;
        let Some(path) = sample.first() else {
            return Ok(None);
        };
        let Some(found) = resolve_from(cx, root, path)? else {
            return Ok(None);
        };
        let Some(&(_, slot)) = found.chain.first() else {
            return Ok(None);
        };
        if !owners.insert(slot) {
            return Ok(None);
        }
    }

    let Ok(scope) = Scope::with_proved_small_switches(cx, fc, true)? else {
        return Ok(None);
    };
    let Ok(full_mesh) = scope.full_mesh()? else {
        return Ok(None);
    };
    let cs::ReachabilityOutcome::FullMeshUnreachable(failure) = &full_mesh.outcome else {
        return Ok(None);
    };
    let cut = failure.cut.clone();
    let Ok(fabric_only) = scope.inferred_fabric_unreachable(cut.clone()) else {
        return Ok(None);
    };
    let partitions = cs::PartitionSummary::Mismatch {
        global: true,
        num_components: copies,
        component_sizes: vec![u64::try_from(size)?; copies],
        declared_domains: 1,
        origin: cs::SummaryOrigin::Inferred,
        components_without_endpoints_or_switches: 0,
        cut,
    };
    Ok(Some(Rows {
        full_mesh,
        fabric_only,
        partitions,
    }))
}
