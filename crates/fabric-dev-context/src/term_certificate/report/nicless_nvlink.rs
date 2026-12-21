//! Complete report replay for NIC-less systems with authored NVLink incidence.

use super::nvlink_forwarding;
use anyhow::{Context, Result};
use fabric_analysis::check_summary as cs;
use fabric_engine::{
    build::design_rows::saved_placement_row,
    model_store::StoredModel,
    term_graph::{
        chains::ChainSource,
        connectivity::{Engine, KIND_SWITCH, KIND_VERTEX},
        local_graph::{
            rows_with_logical_cut_names, separated_saved_nvlink, InternalEnd, LocalGraphs,
            PhysicalKind, PortNode, Relation, TermRows, VClass,
        },
        physical_cuts::{bridge_facts, summarize_bridge_facts},
    },
};
use fabric_model::normalized::{Model, Table, TermKey, REL};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn summaries(stored: &StoredModel) -> Result<Option<cs::DesignSummaries>> {
    let model = &stored.model;
    if !model.present.contains(&Table::TopoLogicalLinks)
        || !super::unplaced_without_disclosures(stored, false)?
        || !model.placements.is_empty()
        || model.terms.values().any(|term| term.variant_of.is_some())
        || [
            "tg_chain",
            "tg_closed",
            "tg_link",
            "tg_cable_mode",
            "tg_cable_free",
            "tg_domain",
            "tg_internal_link",
        ]
        .iter()
        .any(|table| stored.graph.row_count(table) != 0)
        || model.rows.iter().any(|(key, value)| match key.table {
            Table::AuxiliarySwitchKinds => value != "nv_switch",
            Table::Computes => value["num_nics"].as_u64() != Some(0),
            Table::Faces => !value["connector"].is_null(),
            Table::GraphHierarchy | Table::TopoHierarchy => value["kind"] == "switch",
            Table::Switches => value["tier"] != "nvlink",
            Table::TopoInstances => {
                value["topology"]["links"]
                    .as_array()
                    .is_none_or(|links| !links.is_empty())
                    || value["topology"]["components"]
                        .as_array()
                        .is_none_or(|parts| parts.iter().any(|part| part["kind"] == "switch"))
            }
            Table::DeviceHardwareFacts
            | Table::Nets
            | Table::Racks
            | Table::TopoDeviceForwarding
            | Table::TopoLogicalLinks
            | Table::TopoRequiredNvlinkPorts => false,
            _ => true,
        })
    {
        return Ok(None);
    }

    let rows = rows_with_logical_cut_names(model, &stored.graph)?;
    if !covers_required_ports(model, &rows)? {
        return Ok(None);
    }
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    if !separated_saved_nvlink(stored, &graph)? || !nvlink_forwarding::holds(stored, &graph)? {
        return Ok(None);
    }
    let Some(partitions) = partitions(&graph)? else {
        return Ok(None);
    };
    let Some(cuts) = bridge_facts(&graph, cs::BRIDGE_SAMPLE, &[]) else {
        return Ok(None);
    };
    let Some(bridges) = summarize_bridge_facts(&cuts, |_| None)? else {
        return Ok(None);
    };
    let count = |table| -> Result<u128> {
        model
            .rows
            .keys()
            .filter(|key| key.table == table)
            .try_fold(0u128, |n, key| {
                n.checked_add(model.placement_counts[&key.term])
            })
            .context("placed device or rack count overflow")
    };
    let computes = usize::try_from(count(Table::Computes)?)?;
    let outcome = if computes == 0 {
        cs::ReachabilityOutcome::NoSubject
    } else {
        cs::ReachabilityOutcome::NiclessComputeUnassessed {
            compute_devices: computes,
            switch_devices: 0,
        }
    };
    let Ok(placement) = saved_placement_row(stored)? else {
        return Ok(None);
    };
    let mut summary = super::summaries(
        [outcome, cs::ReachabilityOutcome::NoNicEndpoints],
        partitions,
        computes,
        bridges,
        0,
        None,
        0,
    );
    summary.placement = placement;
    summary.cable_reach.racks = u64::try_from(count(Table::Racks)?)?;
    Ok(Some(summary))
}

/// The held terminal census and the required inventory must identify the same
/// NVLink ports. Each incidence owner claims disjoint placements and each
/// required terminal is an end of exactly one link in those placements.
fn covers_required_ports(model: &Model, rows: &[TermRows]) -> Result<bool> {
    let by_id: BTreeMap<_, _> = rows.iter().map(|row| (row.id, row)).collect();
    let mut terminals = BTreeMap::new();
    let mut names = BTreeSet::new();
    for row in rows {
        let term = TermKey(u32::try_from(row.id)?);
        for vertex in &row.vertices {
            if vertex.tier.is_some() {
                return Ok(false);
            }
            match (vertex.node, vertex.physical_kind, vertex.class) {
                (PortNode::NvlinkPort | PortNode::NvSwitchPort, PhysicalKind::Port, _) => {
                    let (Some(pin), Some(name)) = (vertex.pin, vertex.pin_name.as_ref()) else {
                        return Ok(false);
                    };
                    if !names.insert((term, format!("{REL}/{name}")))
                        || terminals
                            .insert((term, pin), model.placement_counts[&term])
                            .is_some()
                    {
                        return Ok(false);
                    }
                }
                (
                    PortNode::Plain,
                    PhysicalKind::Crossbar,
                    VClass::Unclassified | VClass::Blocked,
                ) => {}
                _ => return Ok(false),
            }
        }
    }
    let mut declarations = BTreeSet::new();
    for (key, value) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::TopoRequiredNvlinkPorts)
    {
        let Some(name) = value.as_str() else {
            return Ok(false);
        };
        if !declarations.insert((key.term, name.to_owned())) {
            return Ok(false);
        }
    }
    if names.is_empty() || names != declarations {
        return Ok(false);
    }

    let mut below = BTreeSet::new();
    let mut connected = BTreeMap::<_, u128>::new();
    for term in model.terms_bottom_up() {
        let row = by_id[&i64::from(term.0)];
        let nested = model
            .cells_of(term)
            .iter()
            .any(|cell| below.contains(&cell.child));
        if row.internal_edges.is_empty() {
            if nested {
                below.insert(term);
            }
            continue;
        }
        if nested {
            return Ok(false);
        }
        below.insert(term);
        let count = model.placement_counts[&term];
        let mut seen = BTreeSet::new();
        for edge in &row.internal_edges {
            if edge.attrs.relation != Some(Relation::InternalLink)
                || edge.attrs.link_identity.is_none()
            {
                return Ok(false);
            }
            for end in [&edge.a, &edge.b] {
                let InternalEnd::Terminal(end) = end else {
                    return Ok(false);
                };
                if !seen.insert(end) {
                    return Ok(false);
                }
                let Some(child) = end.path.iter().try_fold(row, |row, &cell| {
                    by_id.get(row.cells.get(cell as usize)?).copied()
                }) else {
                    return Ok(false);
                };
                let key = (TermKey(u32::try_from(child.id)?), end.pin);
                let Some(&required) = terminals.get(&key) else {
                    return Ok(false);
                };
                let held = connected.entry(key).or_default();
                *held = held
                    .checked_add(count)
                    .context("NVLink terminal count overflow")?;
                if *held > required {
                    return Ok(false);
                }
            }
        }
    }
    Ok(connected == terminals)
}

/// No ordinary switch or NIC contributes a cut witness. Account for every
/// physical component through an explicitly typed NVSwitch terminal.
fn partitions(graph: &LocalGraphs) -> Result<Option<cs::PartitionSummary>> {
    let mut terms = graph.physical_terms();
    let switch = (KIND_SWITCH, 1);
    for (term, row) in terms.iter_mut().enumerate() {
        for (vertex, info) in graph.info[term][..graph.own_vertices[term] as usize]
            .iter()
            .enumerate()
        {
            if info.node == PortNode::NvSwitchPort {
                row.weights
                    .push((u32::try_from(vertex)?, switch.0, switch.1, 1));
            }
        }
    }
    terms[graph.root].ports.clear();
    let components = Engine::default().summarize(&terms, graph.root, &[]);
    let mut sizes = Vec::new();
    for (counts, copies) in components.closed_by_counts {
        let Some(&vertices) = counts.get(&(KIND_VERTEX, 0)) else {
            continue;
        };
        if !counts.contains_key(&switch) {
            return Ok(None);
        }
        sizes.extend(std::iter::repeat_n(
            u64::try_from(vertices)?,
            usize::try_from(copies)?,
        ));
    }
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    Ok(Some(if sizes.len() <= 1 {
        cs::PartitionSummary::Connected {
            num_components: sizes.len(),
            vertices: sizes.iter().sum(),
            components_without_endpoints_or_switches: 0,
        }
    } else {
        cs::PartitionSummary::Mismatch {
            global: true,
            num_components: sizes.len(),
            component_sizes: sizes,
            declared_domains: 1,
            origin: cs::SummaryOrigin::Inferred,
            components_without_endpoints_or_switches: 0,
            cut: None,
        }
    }))
}
