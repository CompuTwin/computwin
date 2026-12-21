//! Replay the global packet report for a seal with bound mapped cables or assemblies.
use super::{cable_reach, degree, inferred_scope};
use anyhow::Result;
use fabric_analysis::check_summary::{self as cs, ReachabilityOutcome, ReachabilityRow};
use fabric_engine::{
    build::{design_rows::saved_placement_row, power_budget::saved_mapped_mating_checks},
    model_store::StoredModel,
    term_graph::{
        connected_inferred_saved_nics,
        connectivity::{KIND_ENDPOINT, KIND_VERTEX},
        direct_lengths::saved_mapped_connector_invariants,
        hold_to_derivation,
        local_graph::{rows_with_logical_incidence, PhysicalKind, PortNode, VClass},
        physical_cuts::{inferred_routed_bridge_analysis, summarize_bridge_facts},
    },
};
use fabric_model::{
    domain_words::{MemberKind, Vocabulary},
    normalized::Table,
};
use fabric_validate::{
    graph::{word_no_bridges, word_no_partitions, word_reachability},
    CheckResult,
};
use fabric_verify::placement_diagnostics::word_rack_placement_coverage;
use std::collections::BTreeSet;

pub(super) fn checks(stored: &StoredModel) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    if !model.rows.iter().any(|(key, row)| {
        key.table == Table::CableTypes
            && (!row["harness"].is_null() || !row["binary_map"].is_null())
    }) || stored.graph.row_count("tg_domain") != 0
        || stored.graph.row_count("tg_internal_link") != 0
        || !super::unplaced_without_disclosures(stored, true)?
        || model.rows.keys().any(|key| {
            !matches!(
                key.table,
                Table::CableTypes
                    | Table::Cables
                    | Table::Computes
                    | Table::DeviceHardwareFacts
                    | Table::Faces
                    | Table::GraphHierarchy
                    | Table::Nets
                    | Table::Panels
                    | Table::PassiveMaps
                    | Table::Racks
                    | Table::Switches
                    | Table::Transceivers
            )
        })
    {
        return Ok(None);
    }
    use fabric_model::stage_timing::mark;
    hold_to_derivation(stored)?;
    mark("validate_saved_mapped_derivation");
    let rows = rows_with_logical_incidence(model, &stored.graph)?;
    let Some((graph, cuts)) =
        inferred_routed_bridge_analysis(stored, rows.clone(), cs::BRIDGE_SAMPLE)?
    else {
        return Ok(None);
    };
    mark("validate_saved_mapped_route_units");
    for (index, info) in graph.info.iter().enumerate() {
        if info[..graph.own_vertices[index] as usize]
            .iter()
            .any(|vertex| {
                vertex.node != PortNode::Plain
                    || !matches!(
                        (vertex.physical_kind, vertex.class),
                        (PhysicalKind::Port, VClass::Endpoint)
                            | (
                                PhysicalKind::Port | PhysicalKind::Crossbar,
                                VClass::Switching
                            )
                    )
            })
        {
            return Ok(None);
        }
    }
    if !saved_mapped_connector_invariants(stored, &graph)? {
        return Ok(None);
    }
    mark("validate_saved_mapped_connector_invariants");
    let physical = graph.physical_components();
    let components: Vec<_> = physical
        .closed_by_counts
        .iter()
        .filter_map(|(counts, &copies)| counts.get(&(KIND_VERTEX, 0)).map(|&n| (n, copies)))
        .collect();
    let [(vertices, 1)] = components.as_slice() else {
        return Ok(None);
    };
    let nics = graph.inferred_nic_incidence().attached;
    let Some(fabric) = connected_inferred_saved_nics(model, rows)? else {
        return Ok(None);
    };
    if fabric.closed_components.get(&(KIND_ENDPOINT, 0, nics)) != Some(&1) {
        return Ok(None);
    }
    mark("validate_saved_mapped_inferred_fabric");
    let vocabulary = Vocabulary::of(&BTreeSet::from([MemberKind::Nic]));
    let Some(bridges) = summarize_bridge_facts(&cuts, |_| Some(vocabulary.clone()))? else {
        return Ok(None);
    };
    let Some(degree) = degree::rederive_uniform_degree_with_routes(stored, Some(&graph))? else {
        return Ok(None);
    };
    let Some(mating) = saved_mapped_mating_checks(stored)? else {
        return Ok(None);
    };
    let Some(reach) = cable_reach::rederive_cable_reach(stored)? else {
        return Ok(None);
    };
    let Ok(placement) = saved_placement_row(stored)? else {
        return Ok(None);
    };
    let scope = inferred_scope(usize::try_from(nics)?);
    let mut checks = [ReachabilityRow::FullMesh, ReachabilityRow::FabricOnly]
        .map(|row| {
            word_reachability(&cs::ReachabilitySummary {
                row,
                outcome: ReachabilityOutcome::Reachable(scope.clone()),
            })
        })
        .to_vec();
    checks.push(word_no_partitions(&cs::PartitionSummary::Connected {
        num_components: 1,
        vertices: u64::try_from(*vertices)?,
        components_without_endpoints_or_switches: 0,
    }));
    checks.extend([word_no_bridges(&bridges), degree]);
    checks.extend(mating);
    checks.push(reach);
    checks.extend(word_rack_placement_coverage(&placement));
    Ok(Some(checks))
}
