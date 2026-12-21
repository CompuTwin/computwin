//! Complete report replay for domain-derived plane contracts in a packet fabric.
use super::{bridges, cable_reach, degree, powered_direct, reachability};
use anyhow::{ensure, Result};
use fabric_engine::{
    build::{
        assemblies::prove_saved_cable_assemblies,
        design_rows::saved_placement_row,
        power_budget::{
            saved_export_power_checks, saved_mapped_mating_checks, saved_mating_checks,
        },
    },
    model_store::StoredModel,
    verilog_isolation::compose_saved_contracts,
};
use fabric_model::{disclosures::ProducerDisclosures, normalized::Table};
use fabric_validate::CheckResult;
use fabric_verify::{
    placement_diagnostics::word_rack_placement_coverage, producer_checks::producer_checks,
};

pub(super) fn rederive_disclosures(stored: &StoredModel) -> Result<Option<ProducerDisclosures>> {
    let Some(isolation) = compose_saved_contracts(stored)? else {
        return Ok(None);
    };
    let disclosed = stored.disclosures()?;
    ensure!(
        disclosed.plane_contracts == isolation.contracts
            && disclosed.isolation_findings == isolation.findings,
        "stored isolation disclosures differ from the contracts recomputed from the saved terms"
    );
    Ok(Some(ProducerDisclosures {
        plane_contracts: isolation.contracts,
        isolation_findings: isolation.findings,
        ..disclosed
    }))
}

pub(super) fn checks(stored: &StoredModel) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    if !stored.has_constraint_declarations()
        || super::report_root_facts(model).any(|key| {
            !matches!(
                key,
                "authored_connectors" | "format" | "groups" | "name" | "switch_tiers"
            )
        })
        || model
            .root_facts
            .get("groups")
            .is_some_and(|groups| groups.as_array().is_none_or(|groups| !groups.is_empty()))
        || model.rows.keys().any(|key| {
            !matches!(
                key.table,
                Table::CableTypes
                    | Table::Cables
                    | Table::ComponentOmissions
                    | Table::ComponentStandIns
                    | Table::Computes
                    | Table::DeviceHardwareFacts
                    | Table::DeviceRackPlacements
                    | Table::DomainDecls
                    | Table::Faces
                    | Table::GraphHierarchy
                    | Table::Nets
                    | Table::PlacementFrames
                    | Table::PowerParts
                    | Table::Racks
                    | Table::Switches
                    | Table::TopoHierarchy
                    | Table::TopoInstances
            )
        })
    {
        return Ok(None);
    }
    let Some(mut disclosures) = rederive_disclosures(stored)? else {
        return Ok(None);
    };
    let Some(power_budgets) = powered_direct::proved_budgets(stored, &disclosures.power_budgets)?
    else {
        return Ok(None);
    };
    disclosures.power_budgets = power_budgets;
    let mut checks = reachability::rederive_with_contracts(stored, Some(&disclosures))?;
    if checks.len() != 3 || checks.iter().any(|check| !check.passed) {
        return Ok(None);
    }
    let (Some(bridge), Some(degree), Some(reach), Ok(placement)) = (
        bridges::rederive_bridges_with_contracts(stored, &disclosures.plane_contracts)?,
        degree::rederive_uniform_degree(stored)?,
        cable_reach::rederive_cable_reach(stored)?,
        saved_placement_row(stored)?,
    ) else {
        return Ok(None);
    };
    checks.extend([bridge, degree]);
    if model.rows.keys().any(|key| key.table == Table::PowerParts) {
        let Some(power) = saved_export_power_checks(stored)? else {
            return Ok(None);
        };
        checks.extend(power);
    }
    if model.root_facts.contains_key("authored_connectors") {
        let mating = if model
            .rows
            .iter()
            .any(|(key, row)| key.table == Table::CableTypes && !row["harness"].is_null())
        {
            if prove_saved_cable_assemblies(model)?.is_none() {
                return Ok(None);
            }
            saved_mapped_mating_checks(stored)?
        } else {
            saved_mating_checks(stored)?
        };
        let Some(mating) = mating else {
            return Ok(None);
        };
        checks.extend(mating);
    }
    checks.push(reach);
    checks.extend(word_rack_placement_coverage(&placement));
    checks.extend(producer_checks(&disclosures));
    Ok(Some(checks))
}
