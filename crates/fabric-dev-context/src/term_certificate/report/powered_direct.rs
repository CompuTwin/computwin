//! Complete report replay for direct saved power and data wiring.
use super::{bridges, cable_reach, degree, reachability};
use anyhow::{ensure, Context, Result};
use fabric_engine::{
    build::{
        design_rows::saved_placement_row,
        power_budget::{
            saved_downstream_power_checks, saved_power_parts_absent, saved_power_terminal_checks,
            saved_routed_mating_checks,
        },
        power_membership::checked_explicit_budgets,
    },
    model_store::{SavedReportModel, StoredModel},
    term_graph::direct_lengths::{
        saved_direct_connector_invariants, saved_routed_connector_invariants,
    },
};
use fabric_model::{
    disclosures::ProducerDisclosures, normalized::Table, power::PowerBudgetDisclosure,
};
use fabric_validate::CheckResult;

pub(super) fn proved_budgets(
    stored: &StoredModel,
    recorded: &[PowerBudgetDisclosure],
) -> Result<Option<Vec<PowerBudgetDisclosure>>> {
    let Some(proved) = checked_explicit_budgets(stored)? else {
        return Ok(None);
    };
    ensure!(
        recorded == proved,
        "stored power-budget disclosures differ from their authored policy and bound members"
    );
    Ok(Some(proved))
}

/// Recompute the budget findings and their independently proved disclosures.
pub fn rederive_power_budget_evidence(
    stored: &StoredModel,
) -> Result<Option<(Vec<PowerBudgetDisclosure>, Vec<CheckResult>)>> {
    let disclosed = stored.disclosures()?;
    let Some(power_budgets) = proved_budgets(stored, &disclosed.power_budgets)? else {
        return Ok(None);
    };
    if let Some(legacy) =
        fabric_verify::producer_checks::legacy_power_budget_checks(&stored.checks, &power_budgets)?
    {
        return Ok(Some((power_budgets, legacy)));
    }
    let budget_disclosures = ProducerDisclosures {
        power_budgets,
        ..Default::default()
    };
    let checks = fabric_verify::producer_checks::producer_checks(&budget_disclosures);
    Ok(Some((budget_disclosures.power_budgets, checks)))
}

pub fn rederive_power_budget_policy(stored: &StoredModel) -> Result<Option<Vec<CheckResult>>> {
    Ok(rederive_power_budget_evidence(stored)?.map(|(_, checks)| checks))
}

pub(super) fn checks(stored: &StoredModel) -> Result<Option<Vec<CheckResult>>> {
    if !stored
        .model
        .rows
        .keys()
        .any(|key| key.table == Table::PowerParts)
    {
        return Ok(None);
    }
    let cable_free = !stored
        .model
        .rows
        .keys()
        .any(|key| matches!(key.table, Table::CableTypes | Table::Cables));
    let Some(tail) = physical_findings(stored, cable_free, None)? else {
        return Ok(None);
    };
    let mut checks = if cable_free {
        let Some(rows) = cable_free_graph_checks(stored)? else {
            return Ok(None);
        };
        rows
    } else {
        let mut rows = reachability::rederive_reachability(stored)?;
        if rows.len() != 3 {
            return Ok(None);
        }
        let Some(bridge) = bridges::rederive_bridges(stored)? else {
            return Ok(None);
        };
        rows.push(bridge);
        rows
    };
    let Some(degree) = degree::rederive_uniform_degree(stored)? else {
        return Ok(None);
    };
    checks.push(degree);
    checks.extend(tail);
    Ok(Some(checks))
}

/// Independently verify the non-graph portion of a directly wired design's report.
/// A caller must supply and verify the five topology findings separately.
pub fn rederive_wired_findings(
    stored: &StoredModel,
    proof: Option<&SavedReportModel>,
) -> Result<Option<Vec<CheckResult>>> {
    if !stored
        .model
        .rows
        .keys()
        .any(|key| key.table == Table::Cables)
    {
        return Ok(None);
    }
    physical_findings(stored, false, proof)
}

fn physical_findings(
    stored: &StoredModel,
    cable_free: bool,
    proof: Option<&SavedReportModel>,
) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    let proof = proof.filter(|p| std::ptr::eq(p.stored().as_ref(), stored));
    if super::report_root_facts(model).any(|key| {
        !matches!(
            key,
            "format" | "groups" | "name" | "switch_tiers" | "authored_connectors"
        ) && !proof.is_some_and(|p| p.proves_fixed_route_fact(key))
    }) || model
        .root_facts
        .get("groups")
        .is_some_and(|groups| groups.as_array().is_none_or(|groups| !groups.is_empty()))
        || model.rows.keys().any(|key| {
            !matches!(
                key.table,
                Table::CableTypes
                    | Table::Cables
                    | Table::Computes
                    | Table::DeviceHardwareFacts
                    | Table::DeviceRackPlacements
                    | Table::DomainDecls
                    | Table::Faces
                    | Table::GraphHierarchy
                    | Table::Nets
                    | Table::PassiveMaps
                    | Table::PlacementFrames
                    | Table::PowerParts
                    | Table::Racks
                    | Table::ReferenceDesignators
                    | Table::Switches
                    | Table::TopoHierarchy
                    | Table::TopoInstances
            ) && !(matches!(key.table, Table::PortFaces | Table::RackFaceGeometry)
                && proof.is_some_and(SavedReportModel::proves_rack_port_faces))
        })
    {
        return Ok(None);
    }
    let mut disclosures = stored.disclosures()?;
    disclosures.power_budgets.clear();
    if disclosures != Default::default() {
        return Ok(None);
    }
    // Power and route readers follow net references. Verify those references against
    // the sealed graph before either reader consumes a partially forged inventory.
    fabric_engine::term_graph::hold_to_derivation(stored)?;
    if !cable_free
        && !saved_direct_connector_invariants(stored)?
        && !saved_routed_connector_invariants(stored)?
    {
        return Ok(None);
    }
    let Some((_, producer)) = rederive_power_budget_evidence(stored)? else {
        return Ok(None);
    };
    let reach = if cable_free {
        Some(
            fabric_verify::structure_cable_diagnostics::diagnose_structure_cable_length_feasibility(
                &Default::default(),
            ),
        )
    } else {
        cable_reach::rederive_cable_reach(stored)?
    };
    let mut checks = if model.rows.keys().any(|key| key.table == Table::PowerParts) {
        let (Some(mut budget), Some(terminals)) = (
            saved_downstream_power_checks(stored)?,
            saved_power_terminal_checks(stored)?,
        ) else {
            return Ok(None);
        };
        budget.extend(terminals);
        budget
    } else if saved_power_parts_absent(stored)? {
        Vec::new()
    } else {
        return Ok(None);
    };
    let (Some(mates), Some(reach), Ok(placement)) = (
        saved_routed_mating_checks(stored)?,
        reach,
        saved_placement_row(stored)?,
    ) else {
        return Ok(None);
    };
    checks.extend(mates);
    checks.push(reach);
    checks.extend(fabric_verify::placement_diagnostics::word_rack_placement_coverage(&placement));
    checks.extend(producer);
    Ok(Some(checks))
}

/// Physical power components can exist without a switch, compute device, or
/// declared domain. Count those components from the independently held graph.
fn cable_free_graph_checks(stored: &StoredModel) -> Result<Option<Vec<CheckResult>>> {
    use fabric_analysis::check_summary as cs;
    use fabric_engine::term_graph::{
        connectivity::{Engine, KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX},
        local_graph::{rows_from_model, LocalGraphs},
        physical_cuts::{summarize_bridge_facts, Cuts},
    };
    use fabric_validate::graph::{word_no_bridges, word_no_partitions, word_reachability};

    let model = &stored.model;
    if !model.placements.is_empty()
        || model.rows.iter().any(|(key, value)| match key.table {
            Table::Computes | Table::DomainDecls | Table::Switches => true,
            Table::TopoInstances => {
                value["topology"]["components"]
                    .as_array()
                    .is_none_or(|parts| {
                        parts.iter().any(|part| {
                            matches!(
                                part["kind"].as_str(),
                                Some("computer" | "switch" | "nv_switch")
                            )
                        })
                    })
            }
            _ => false,
        })
        || ["tg_chain", "tg_domain", "tg_cable_mode", "tg_cable_free"]
            .iter()
            .any(|name| stored.graph.row_count(name) != 0)
    {
        return Ok(None);
    }
    // A portless compute owner or an unconnected cable can have no
    // graph vertices. Check the bound kinds before certifying their absence.
    let bindings = &stored.bindings;
    if bindings.terms.values().any(|id| {
        bindings
            .bindings
            .get(id)
            .and_then(|binding| binding["specification_id"].as_str())
            .and_then(|spec| bindings.specifications.get(spec))
            .and_then(|spec| spec["kind"].as_str())
            .is_none_or(|kind| matches!(kind, "computer" | "switch" | "cable" | "assembly"))
    }) {
        return Ok(None);
    }
    let rows = rows_from_model(model, &stored.graph)?;
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    let mut terms = graph.physical_terms();
    terms[graph.root].ports.clear();
    let components = Engine::default().summarize(&terms, graph.root, &[]);
    let mut idle = 0u128;
    for (counts, copies) in &components.closed_by_counts {
        if counts
            .keys()
            .any(|(kind, _)| matches!(*kind, KIND_ENDPOINT | KIND_SWITCH))
        {
            return Ok(None);
        }
        if counts.get(&(KIND_VERTEX, 0)).is_some_and(|&n| n != 0) {
            idle = idle
                .checked_add(*copies)
                .context("physical component count overflow")?;
        }
    }
    let Some(bridge) = summarize_bridge_facts(&Cuts::default(), |_| None)? else {
        return Ok(None);
    };
    Ok(Some(vec![
        word_reachability(&cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FullMesh,
            outcome: cs::ReachabilityOutcome::NoSubject,
        }),
        word_reachability(&cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FabricOnly,
            outcome: cs::ReachabilityOutcome::NoNicEndpoints,
        }),
        word_no_partitions(&cs::PartitionSummary::Connected {
            num_components: 0,
            vertices: 0,
            components_without_endpoints_or_switches: usize::try_from(idle)?,
        }),
        word_no_bridges(&bridge),
    ]))
}
