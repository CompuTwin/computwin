//! Recover inferred reports when the skeleton omits an uncabled switching component.
use super::{
    global_inferred_nics, named_component_cut, nic_port_count, nic_vocabulary, switch_types,
    BuildCx, FabricComponents,
};
use crate::{
    build::{graph_fabric::inferred_nic_paths, wiring::WireSource},
    term_graph::{
        connectivity::{Engine, KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX},
        folds,
        local_graph::LocalGraphs,
        network, physical_cuts,
    },
};
use anyhow::Result;
use fabric_analysis::check_summary as cs;
use fabric_model::normalized::{Model, Table, TermKey};
use fabric_verilog::specification::ComponentKind;

pub(super) struct Rows {
    pub full_mesh: cs::ReachabilitySummary,
    pub fabric_only: cs::ReachabilitySummary,
    pub partitions: cs::PartitionSummary,
    pub bridges: cs::BridgeSummary,
}

pub(super) fn rows(cx: &BuildCx<'_>, model: &Model, fc: &FabricComponents) -> Result<Option<Rows>> {
    let has = |table| model.rows.keys().any(|key| key.table == table);
    if fc.unsupported.is_some()
        || !switch_types(cx)?.iter().any(|(term, ports, _, placed)| {
            *ports == 1 && fc.direct_switch_ports.get(term) != Some(placed)
        })
    {
        return Ok(None);
    }
    let nics = nic_port_count(cx)?;
    if nics < 2 {
        return Ok(None);
    }
    let global = global_inferred_nics(fc) == Some(nics);
    if global {
        // This form of the usable-fabric check consumes physical incidences.
        if has(Table::TopoLogicalLinks) {
            return Ok(None);
        }
    } else if fc.lone != nics || has(Table::Cables) {
        return Ok(None);
    }

    let mut rows = folds::physical_rows_with_logical_cuts(cx, model)?;
    network::mark_inferred_nics(&mut rows);
    if global
        && !network::connected_nics(cx, model, &rows)?.is_some_and(|summary| {
            summary.closed_components.get(&(KIND_ENDPOINT, 0, nics)) == Some(&1)
        })
    {
        return Ok(None);
    }
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    let incidence = graph.inferred_nic_incidence();
    if (incidence.attached, incidence.unattached) != if global { (nics, 0) } else { (0, nics) } {
        return Ok(None);
    }
    let Some(partitions) = partitions(cx, model, &graph, nics, global)? else {
        return Ok(None);
    };

    let cuts = if global {
        physical_cuts::direct_bridge_facts(&graph, cs::BRIDGE_SAMPLE)
    } else {
        physical_cuts::inferred_singleton_bridge_facts(&graph, cs::BRIDGE_SAMPLE)
    };
    let Some(cuts) = cuts else {
        return Ok(None);
    };
    let Some(bridges) = physical_cuts::summarize_bridge_facts(&cuts, |_| Some(nic_vocabulary()))?
    else {
        return Ok(None);
    };
    let count = usize::try_from(nics)?;
    let words = nic_vocabulary().members;
    let endpoints = cs::DomainFacts {
        name: None,
        members: words.clone(),
        count,
    };
    let pass = cs::ReachablePass {
        global,
        origin: cs::SummaryOrigin::Inferred,
        global_endpoints: global.then(|| endpoints.clone()),
        assessed_total: usize::from(global),
        assessed_sample: global.then_some(endpoints).into_iter().collect(),
        alone_total: if global { 0 } else { count },
        alone_members: (!global).then_some(words),
        alone_sample_paths: if global {
            Vec::new()
        } else {
            inferred_nic_paths(cx, nics, cs::REACHABILITY_SAMPLE_ALONE)?
        },
        other_domains_total: 0,
        other_domains_sample: Vec::new(),
    };
    let full_mesh = cs::ReachabilitySummary {
        row: cs::ReachabilityRow::FullMesh,
        outcome: cs::ReachabilityOutcome::Reachable(pass.clone()),
    };
    let fabric_only = cs::ReachabilitySummary {
        row: cs::ReachabilityRow::FabricOnly,
        outcome: cs::ReachabilityOutcome::Reachable(cs::ReachablePass {
            global_endpoints: None,
            ..pass
        }),
    };
    Ok(Some(Rows {
        full_mesh,
        fabric_only,
        partitions,
        bridges,
    }))
}

fn partitions(
    cx: &BuildCx<'_>,
    model: &Model,
    graph: &LocalGraphs,
    nics: u128,
    global: bool,
) -> Result<Option<cs::PartitionSummary>> {
    let mut terms = graph.physical_terms();
    let mut switches = Vec::new();
    for (&id, &local) in &graph.ids {
        let term = TermKey(u32::try_from(id)?);
        let base = model.terms[&term].variant_of.unwrap_or(term);
        terms[local]
            .weights
            .retain(|(_, kind, _, _)| *kind != KIND_SWITCH);
        if cx.kind(base)? == Some(ComponentKind::Switch) {
            for vertex in 0..graph.own_vertices[local] {
                switches.push(term);
                let marker = u32::try_from(switches.len())?;
                terms[local].weights.push((vertex, KIND_SWITCH, marker, 1));
            }
        }
    }
    terms[graph.root].ports.clear();
    let summary = Engine::default().summarize(&terms, graph.root, &[]);
    if summary.closed_counts.get(&(KIND_ENDPOINT, 0)) != Some(&nics)
        || summary.closed_components.get(&(KIND_ENDPOINT, 0, nics)) != Some(&1)
    {
        return Ok(None);
    }
    let mut components = Vec::new();
    let mut sizes = Vec::new();
    let mut idle = 0;
    for (weights, copies) in summary.closed_by_counts {
        let vertices = weights.get(&(KIND_VERTEX, 0)).copied().unwrap_or(0);
        let endpoint = weights.get(&(KIND_ENDPOINT, 0)).map(|&count| (0, count));
        if endpoint.is_none() && !weights.keys().any(|&(kind, _)| kind == KIND_SWITCH) {
            if vertices != 0 {
                idle += copies;
            }
            continue;
        }
        if vertices == 0 || copies != 1 {
            return Ok(None);
        }
        components.push((weights, copies, endpoint));
        sizes.push(u64::try_from(vertices)?);
    }
    if sizes.len() < 2 || sizes.len() as u128 > super::MAX_COMPONENTS {
        return Ok(None);
    }
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let cut = named_component_cut(
        cx,
        model,
        &switches,
        &components,
        || Ok(nic_vocabulary()),
        |_, sample| inferred_nic_paths(cx, nics, usize::try_from(sample)?),
    )?;
    if cut.is_none() {
        return Ok(None);
    }
    Ok(Some(cs::PartitionSummary::Mismatch {
        global,
        num_components: sizes.len(),
        component_sizes: sizes,
        declared_domains: usize::try_from(if global { 1 } else { nics })?,
        origin: cs::SummaryOrigin::Inferred,
        components_without_endpoints_or_switches: usize::try_from(idle)?,
        cut,
    }))
}
