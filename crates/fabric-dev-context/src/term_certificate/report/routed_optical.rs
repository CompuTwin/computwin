//! Complete saved-report replay for direct and panel-routed optical packet fabrics.
use super::{
    bridges, cable_reach, composed_contracts, degree, nvlink_forwarding, powered_direct,
    reachability,
};
use anyhow::{Context, Result};
use fabric_engine::{
    build::{
        design_rows::saved_placement_row,
        fixed_routes_terms::{saved_facility_context_only, STORED_FACT},
        paths::prove_plain_cable_self_mating,
        power_budget::{saved_mapped_mating_checks, saved_routed_mating_checks},
    },
    model_store::{SavedReportModel, StoredModel},
    term_graph::direct_lengths::{
        saved_mapped_connector_invariants, saved_routed_connector_invariants,
        saved_routed_connector_invariants_with_uncovered,
    },
};
use fabric_model::{
    normalized::{Table, REL},
    stage_timing::mark,
    topology_scope::TopologyScopeRole,
};
use fabric_validate::CheckResult;
use fabric_verify::placement_diagnostics::word_rack_placement_coverage;
use std::collections::{BTreeMap, BTreeSet};

mod scope_rows;

pub(super) fn checks(
    stored: &StoredModel,
    proof: Option<&SavedReportModel>,
    primary_only: bool,
) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    let has_optical_inputs = [
        Table::Cables,
        Table::Panels,
        Table::Transceivers,
        Table::TopoFabricServiceLinks,
    ]
    .iter()
    .any(|table| model.present.contains(table));
    if !has_optical_inputs
        || super::report_root_facts(model).any(|key| {
            !matches!(
                key,
                "authored_connectors" | "format" | "groups" | "name" | "switch_tiers"
            ) && !proof.is_some_and(|held| held.proves_fixed_route_fact(key))
                && (key != STORED_FACT || !saved_facility_context_only(stored))
        })
        || model
            .root_facts
            .get("groups")
            .is_some_and(|groups| groups.as_array().is_none_or(|groups| !groups.is_empty()))
        || model.rows.keys().any(|key| {
            !matches!(
                key.table,
                Table::AuxiliarySwitchKinds
                    | Table::CableTypes
                    | Table::Cables
                    | Table::Computes
                    | Table::DeviceHardwareFacts
                    | Table::DeviceRackPlacements
                    | Table::DomainDecls
                    | Table::Faces
                    | Table::GraphHierarchy
                    | Table::Nets
                    | Table::Panels
                    | Table::PassiveMaps
                    | Table::PlacementFrames
                    // Vendor faceplate labels name ports for cut-sheet import.
                    | Table::PortFaceplateLabels
                    | Table::RackEquipment
                    | Table::Racks
                    | Table::Switches
                    | Table::TopologyScopes
                    | Table::TopoDeviceForwarding
                    | Table::TopoFabricServiceLinks
                    | Table::TopoFabricServiceResources
                    | Table::TopoFabricServiceTransits
                    | Table::TopoHierarchy
                    | Table::TopoInstances
                    | Table::TopoLogicalLinks
                    | Table::TopoRequiredNvlinkPorts
                    | Table::Transceivers
            ) && !(matches!(key.table, Table::PortFaces | Table::RackFaceGeometry)
                && proof.is_some_and(SavedReportModel::proves_rack_port_faces))
        })
        || !logical_scope_placements_hold(stored)?
    {
        return Ok(None);
    }

    if !model.context_overrides.is_empty()
        && fabric_engine::build::power_budget::rack_unit_contexts_preserve_wiring(model)
        && !fabric_engine::build::power_budget::saved_rack_unit_contexts_hold(stored)?
    {
        return Ok(None);
    }

    let declarations = stored.disclosures()?;
    let disclosures = if declarations == Default::default() {
        declarations
    } else {
        // Replaying isolation disclosures compares forwarding and cable rows with
        // their derivation. Let the caller project those rows before checking them.
        if primary_only || declarations.isolation_contracts.is_empty() {
            return Ok(None);
        }
        let Some(mut verified) = composed_contracts::rederive_disclosures(stored)? else {
            return Ok(None);
        };
        let Some(budgets) = powered_direct::proved_budgets(stored, &verified.power_budgets)? else {
            return Ok(None);
        };
        verified.power_budgets = budgets;
        verified
    };
    let contracts = &disclosures.plane_contracts;
    let mapped = model.rows.iter().any(|(key, value)| {
        key.table == Table::CableTypes
            && (!value["harness"].is_null() || !value["binary_map"].is_null())
    });

    let wiring = if !mapped
        && stored.is_physical()
        && contracts.is_empty()
        && model.present.contains(&Table::DomainDecls)
        && model.present.contains(&Table::TopoLogicalLinks)
    {
        fabric_engine::term_graph::physical_cuts::wired_optical_partition(
            stored,
            fabric_analysis::check_summary::BRIDGE_SAMPLE,
        )?
    } else {
        None
    };
    let from_wiring = wiring.is_some();
    let plain_mating = wiring.as_ref().map(|w| w.paths.proves_self_mating(model));
    let (mut checks, bridge, routes, nic_coverage_failure) = if let Some(components) = wiring {
        let Some(bridge) = fabric_engine::build::design_rows::saved_contract_bridge_summary(
            &components.cuts,
            contracts,
        )?
        else {
            return Ok(None);
        };
        let checks = reachability::checked_wiring_domains(stored, &components)?;
        (
            checks,
            fabric_validate::graph::word_no_bridges(&bridge),
            components.graph,
            None,
        )
    } else if primary_only {
        return Ok(None);
    } else if stored.graph.row_count("tg_domain") == 0 && contracts.is_empty() {
        let Some(global) = super::fabric::inferred_optical_checks(stored)? else {
            return Ok(None);
        };
        global
    } else if mapped && stored.graph.row_count("tg_domain") != 0 {
        let Some((checks, bridge, graph)) = declared_mapped_checks(stored, contracts)? else {
            return Ok(None);
        };
        (checks, bridge, graph, None)
    } else {
        let checks = reachability::rederive_with_contracts(
            stored,
            (!contracts.is_empty()).then_some(&disclosures),
        )?;
        let Some((bridge, routes)) = bridges::rederive_routed_bridges(stored, contracts, &checks)?
        else {
            return Ok(None);
        };
        (checks, bridge, routes, None)
    };
    if !nvlink_forwarding::holds(stored, &routes)? {
        return Ok(None);
    }
    let connectors_hold = if let Some((uncovered, _)) = &nic_coverage_failure {
        saved_routed_connector_invariants_with_uncovered(stored, *uncovered)?
    } else if mapped {
        saved_mapped_connector_invariants(stored, &routes)?
    } else {
        saved_routed_connector_invariants(stored)?
    };
    if !connectors_hold {
        return Ok(None);
    }
    if checks.len() != 3 {
        return Ok(None);
    }
    let degree = if nic_coverage_failure.is_some() {
        // The direct-pair proof accounts for every root cell and has no switches.
        fabric_validate::graph::word_uniform_degree(
            &fabric_analysis::check_summary::DegreeSummary::Tiers {
                non_uniform: Vec::new(),
            },
        )
    } else {
        let Some(degree) =
            degree::rederive_uniform_degree_with_routes(stored, (!from_wiring).then_some(&routes))?
        else {
            return Ok(None);
        };
        degree
    };
    mark("validate_saved_optical_switch_degree");
    let mating = if mapped {
        saved_mapped_mating_checks(stored)?
    } else if plain_mating.unwrap_or_else(|| prove_plain_cable_self_mating(stored))? {
        Some(Vec::new())
    } else {
        saved_routed_mating_checks(stored)?
    };
    let Some(mating) = mating else {
        return Ok(None);
    };
    mark("validate_saved_optical_mating");
    let Some(reach) = cable_reach::rederive_cable_reach(stored)? else {
        return Ok(None);
    };
    mark("validate_saved_optical_cable_reach");
    let Ok(placement) = saved_placement_row(stored)? else {
        return Ok(None);
    };
    checks.extend([bridge, degree]);
    if let Some((_, message)) = nic_coverage_failure {
        checks.push(
            fabric_verify::design_validation::adapt_formal_invariant_violation(
                &fabric_verify::invariants::InvariantViolation {
                    invariant: "E2:NicCoverage",
                    message,
                },
            ),
        );
    }
    checks.extend(mating);
    checks.push(reach);
    checks.extend(word_rack_placement_coverage(&placement));
    checks.extend(fabric_verify::producer_checks::producer_checks(
        &disclosures,
    ));
    Ok(Some(checks))
}

/// Replay closed NIC domains and physical cuts with each cable route restored
/// through its assembly. Each repeated placement has its own required pairs.
fn declared_mapped_checks(
    stored: &StoredModel,
    contracts: &[fabric_model::isolation::ContractRecord],
) -> Result<
    Option<(
        Vec<CheckResult>,
        CheckResult,
        fabric_engine::term_graph::local_graph::LocalGraphs,
    )>,
> {
    use fabric_analysis::check_summary as cs;
    use fabric_engine::{
        build::{design_rows::saved_contract_bridge_summary, domains::domain_summaries},
        term_graph::{
            hold_to_derivation,
            local_graph::{rows_with_logical_incidence, LocalGraphs},
            physical_cuts::{restore_family_route_units, scoped_bridge_facts},
        },
    };
    use fabric_validate::graph::{word_no_bridges, word_no_partitions, word_reachability};

    let model = &stored.model;
    hold_to_derivation(stored)?;
    let mut rows = rows_with_logical_incidence(model, &stored.graph)?;
    if !restore_family_route_units(stored, &mut rows)? {
        return Ok(None);
    }
    let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
    let nics = graph.inferred_nic_incidence();
    if nics.unattached != 0 {
        return Ok(None);
    }
    let Some(([full, fabric], partition)) =
        super::fabric::declared_packet_scope(stored, &rows, &graph, nics.attached)?
    else {
        return Ok(None);
    };
    let mut scopes = BTreeMap::new();
    for domain in domain_summaries(model, model)? {
        if domain.count > 1 {
            let Some(&owner) = graph.ids.get(&i64::from(domain.term.0)) else {
                return Ok(None);
            };
            scopes.insert(u32::try_from(domain.class)?, owner);
        }
    }
    let sample = cs::BRIDGE_SAMPLE.max(contracts.iter().map(|contract| contract.cuts.len()).sum());
    let Some(mut cuts) = scoped_bridge_facts(&graph, sample, false, &scopes) else {
        return Ok(None);
    };
    cuts.attachment_sample.truncate(cs::BRIDGE_SAMPLE);
    let Some(bridge) = saved_contract_bridge_summary(&cuts, contracts)? else {
        return Ok(None);
    };
    let mut checks = [
        (cs::ReachabilityRow::FullMesh, full),
        (cs::ReachabilityRow::FabricOnly, fabric),
    ]
    .map(|(row, outcome)| word_reachability(&cs::ReachabilitySummary { row, outcome }))
    .to_vec();
    checks.push(word_no_partitions(&partition));
    Ok(Some((checks, word_no_bridges(&bridge), graph)))
}

/// Match logical scope roles to directly placed typed hierarchy nodes.
/// Repeated halls and groups need no placed hierarchy document.
fn logical_scope_placements_hold(stored: &StoredModel) -> Result<bool> {
    let model = &stored.model;
    let relative = REL.to_string();
    let mut declared = BTreeMap::new();
    let mut placed = BTreeMap::<_, u128>::new();
    let mut references = BTreeSet::new();
    for (key, value) in &model.rows {
        match key.table {
            Table::TopologyScopes => {
                let Some(&count) = model.placement_counts.get(&key.term) else {
                    return Ok(false);
                };
                if key.key != relative
                    || !TopologyScopeRole::ALL
                        .iter()
                        .any(|role| value == role.as_str())
                    || declared.insert(key.term, count).is_some()
                {
                    return Ok(false);
                }
            }
            Table::GraphHierarchy if value["kind"] == "topology_scope" => {
                let Some(path) = value["path"]
                    .as_str()
                    .and_then(|path| path.strip_prefix(REL))
                    .and_then(|path| path.strip_prefix('/'))
                else {
                    return Ok(false);
                };
                let Some(child) = model
                    .cells_of(key.term)
                    .iter()
                    .find(|cell| cell.name == path)
                else {
                    return Ok(false);
                };
                let parent = value["parent_path"].as_str();
                if parent != (key.term != model.root).then_some(relative.as_str())
                    || !references.insert((key.term, path))
                {
                    return Ok(false);
                }
                let Some(&count) = model.placement_counts.get(&key.term) else {
                    return Ok(false);
                };
                let copies = placed.entry(child.child).or_default();
                *copies = copies
                    .checked_add(count)
                    .context("saved scope placement count overflow")?;
            }
            _ => {}
        }
    }
    if declared.is_empty() && placed.is_empty() {
        return Ok(!scope_rows::has_bound_scope(stored));
    }
    if declared != placed
        || !model.placements.is_empty()
        || !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
    {
        return Ok(false);
    }
    scope_rows::hold(stored)
}
