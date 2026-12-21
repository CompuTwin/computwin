//! Complete report replay for saved unplaced data fabrics and internal wiring.
use super::{bridges, cable_reach, degree, reachability};
use anyhow::Result;
use fabric_analysis::check_summary::ComposedCableReach;
use fabric_engine::{
    build::{power_budget::saved_mating_checks, routes::CableTypeRow},
    model_store::StoredModel,
};
use fabric_model::{normalized::Table, CableMedium};
use fabric_validate::CheckResult;
use fabric_verify::structure_cable_diagnostics::{
    summarize_composed_cable_reach, word_cable_length_feasibility,
};

pub(super) fn checks(stored: &StoredModel) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    // In this shape the only conductor check is connector mating. The
    // admitted rows carry neither rack assignments nor design disclosures
    // that could add a finding beyond the independently replayed checks.
    if !model.placements.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || !model.variant_contexts.is_empty()
        || model.terms.values().any(|term| term.variant_of.is_some())
        || super::report_root_facts(model).any(|name| {
            !matches!(
                name,
                "authored_connectors" | "format" | "groups" | "name" | "switch_tiers"
            )
        })
        || model
            .root_facts
            .get("groups")
            .is_some_and(|groups| groups.as_array().is_none_or(|entries| !entries.is_empty()))
        || model.rows.keys().any(|key| {
            !matches!(
                key.table,
                Table::CableTypes
                    | Table::Cables
                    | Table::Computes
                    | Table::DeviceHardwareFacts
                    | Table::DomainDecls
                    | Table::Faces
                    | Table::GraphHierarchy
                    | Table::Nets
                    | Table::Racks
                    | Table::Switches
                    | Table::TopoHierarchy
                    | Table::TopoInstances
            )
        })
        || stored.disclosures()? != Default::default()
    {
        return Ok(None);
    }
    let mut has_copper_cable = false;
    for (key, row) in &model.rows {
        if key.table == Table::CableTypes {
            let cable: CableTypeRow = serde_json::from_value(row.clone())?;
            if cable.medium != CableMedium::Copper || cable.harness.is_some() {
                return Ok(None);
            }
            has_copper_cable = true;
        }
    }
    let empty = if has_copper_cable {
        if !model.root_facts.contains_key("authored_connectors") {
            return Ok(None);
        }
        None
    } else {
        let Some(empty) = empty_physical_findings(stored)? else {
            return Ok(None);
        };
        Some(empty)
    };
    let mut checks = reachability::rederive_reachability(stored)?;
    if checks.len() != 3 {
        return Ok(None);
    }
    let Some(bridges) = bridges::rederive_bridges(stored)? else {
        return Ok(None);
    };
    checks.push(bridges);
    if let Some(empty) = empty {
        checks.extend(empty);
    } else {
        let (Some(degree), Some(mating), Some(cable_reach)) = (
            degree::rederive_uniform_degree(stored)?,
            saved_mating_checks(stored)?,
            cable_reach::rederive_cable_reach(stored)?,
        ) else {
            return Ok(None);
        };
        checks.push(degree);
        checks.extend(mating);
        checks.push(cable_reach);
    }
    Ok(Some(checks))
}

/// With only internal wiring, the circuit still needs exact reachability and
/// bridge proofs. Switch incidence and physical cable geometry have empty inputs.
fn empty_physical_findings(stored: &StoredModel) -> Result<Option<[CheckResult; 2]>> {
    let model = &stored.model;
    let graph = &stored.graph;
    if ["authored_connectors", "switch_tiers"]
        .iter()
        .any(|key| model.root_facts.contains_key(*key))
        || model.rows.iter().any(|(key, row)| match key.table {
            Table::Cables | Table::CableTypes | Table::Racks | Table::Switches => true,
            Table::Faces => !row["connector"].is_null(),
            _ => false,
        })
        || [
            "tg_edge",
            "tg_chain",
            "tg_closed",
            "tg_link",
            "tg_cable_mode",
            "tg_cable_free",
        ]
        .iter()
        .any(|table| graph.row_count(table) != 0)
    {
        return Ok(None);
    }
    for row in graph.packed("tg_name").iter() {
        if row.text("kind")? == "link" {
            return Ok(None);
        }
    }
    let Some(degree) = degree::switchless_degree(stored) else {
        return Ok(None);
    };
    let reach = summarize_composed_cable_reach(&ComposedCableReach {
        connector_ends: 0,
        strand_assemblies: 0,
        cables: 0,
        unknown_stock: 0,
        racks: 0,
        has_connections: false,
        first: None,
        located: None,
        positioned: None,
    });
    Ok(Some([degree, word_cable_length_feasibility(&reach)]))
}
