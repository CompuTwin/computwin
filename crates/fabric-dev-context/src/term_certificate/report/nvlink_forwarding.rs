//! Hold explicit device forwarding to the captured NVLink switch and its local graph.
use super::degree::{switch_scope, SwitchClaims};
use anyhow::Result;
use fabric_engine::{
    model_store::StoredModel,
    term_graph::local_graph::{LocalGraphs, PhysicalKind, PortNode},
    verilog_persistence::{bound_device_forwarding_modes, bound_from_tables},
};
use fabric_model::{
    identifier_escape::escape,
    internal_topology::{DeviceLogicalForwarding, InterfaceMode, PortForwarding},
    normalized::{Table, REL},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn holds(stored: &StoredModel, graph: &LocalGraphs) -> Result<bool> {
    let model = &stored.model;
    let bindings = &stored.bindings;
    let mut expected = BTreeMap::new();
    for (&term, binding_id) in &bindings.terms {
        let Some(specification) = bindings.bindings.get(binding_id).and_then(|binding| {
            bindings
                .specifications
                .get(binding["specification_id"].as_str()?)
        }) else {
            return Ok(false);
        };
        if specification["forwarding"].is_null() {
            continue;
        }
        let copies = model
            .placement_counts
            .get(&term)
            .copied()
            .unwrap_or_default();
        if copies == 0 {
            continue;
        }
        let bound = bound_from_tables(&bindings.specifications, &bindings.bindings, binding_id)?;
        // A bound network ASIC can describe forwarding inside its parent switch.
        // The producer's device-level predicate limits the rows to switches.
        let Some(modes) = bound_device_forwarding_modes(&bound)? else {
            continue;
        };
        let Some(&local) = graph.ids.get(&i64::from(term.0)) else {
            return Ok(false);
        };
        if !holds_local_star(graph, local, &modes) {
            return Ok(false);
        }
        expected.insert(local, (copies, modes));
    }

    let mut claims = SwitchClaims::default();
    for (key, row) in &model.rows {
        if key.table != Table::TopoDeviceForwarding {
            continue;
        }
        let forwarding: DeviceLogicalForwarding = serde_json::from_value(row.clone())?;
        if forwarding.forwarding != PortForwarding::AllPorts
            || !forwarding.owner_path.starts_with(REL)
        {
            return Ok(false);
        }
        let Some((start, scope)) = switch_scope(graph, key.term, &forwarding.owner_path) else {
            return Ok(false);
        };
        let Some((_, modes)) = expected.get(&scope.term) else {
            return Ok(false);
        };
        let copies = model
            .placement_counts
            .get(&key.term)
            .copied()
            .unwrap_or_default();
        if forwarding.port_modes.len() != modes.len()
            || !modes.iter().all(|(pin, bound)| {
                forwarding
                    .port_modes
                    .get(&format!("{}/{}", forwarding.owner_path, escape(pin)))
                    == Some(bound)
            })
            || !claims.add(graph, start, &scope, copies)
        {
            return Ok(false);
        }
    }
    Ok(expected
        .iter()
        .all(|(&term, &(copies, _))| claims.covers(term, copies)))
}

fn holds_local_star(
    graph: &LocalGraphs,
    term: usize,
    modes: &BTreeMap<String, Vec<InterfaceMode>>,
) -> bool {
    let local = &graph.terms[term];
    let [run] = local.edge_runs.as_slice() else {
        return false;
    };
    let Some((hub, ports)) = graph.info[term][..graph.own_vertices[term] as usize].split_last()
    else {
        return false;
    };
    let expected: BTreeSet<_> = modes.keys().map(|pin| escape(pin)).collect();
    let actual: BTreeSet<_> = ports
        .iter()
        .filter_map(|port| {
            (port.node == PortNode::NvSwitchPort
                && port.physical_kind == PhysicalKind::Port
                && port.tier.is_none())
            .then_some(port.pin_name.as_deref())
            .flatten()
        })
        .collect();
    !ports.is_empty()
        && actual.len() == ports.len()
        && expected.iter().map(String::as_str).eq(actual)
        && hub.physical_kind == PhysicalKind::Crossbar
        && hub.tier.is_none()
        && local.vertices == graph.own_vertices[term]
        && local.children.is_empty()
        && local.edges.is_empty()
        && local.ranked_edges.is_empty()
        && graph.forwarding_ids[term] as usize == ports.len()
        && run.count == ports.len() as u64
        && run.outer == 1
        && (run.a_base, run.a_step) == (0, 1)
        && (run.b_base, run.b_step) == (ports.len() as i64, 0)
        && run.unit.is_none()
}
