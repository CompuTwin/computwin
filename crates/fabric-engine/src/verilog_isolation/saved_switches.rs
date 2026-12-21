//! Prove the forwarding envelope of an externally addressed composite switch.

use crate::{
    model_store::StoredModel,
    term_graph::{
        connectivity::Engine,
        local_graph::{LocalGraphs, PhysicalKind, PortNode, VClass},
    },
};
use anyhow::Result;
use fabric_model::{
    internal_topology::{ComponentKind, InternalTopologyInstance, PortForwarding},
    normalized::{Model, Table, TermKey, REL},
    PortDef,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn holds(
    stored: &StoredModel,
    graph: &mut LocalGraphs,
    scopes: &super::inherited_wires::Scopes,
) -> Result<bool> {
    let model = &stored.model;
    let external: BTreeSet<_> = model
        .rows
        .keys()
        .filter_map(|key| {
            matches!(
                key.table,
                Table::Switches | Table::Computes | Table::Cables | Table::Panels
            )
            .then_some(key.term)
        })
        .collect();
    let actual_attachments = if scopes.switch_base.is_empty() {
        BTreeMap::new()
    } else {
        let Some(locals) = scopes
            .switch_base
            .keys()
            .map(|term| graph.ids.get(&i64::from(term.0)).copied())
            .collect::<Option<BTreeSet<_>>>()
        else {
            return Ok(false);
        };
        graph.attached_switch_ports_of(&locals)?
    };
    let mut owners = BTreeSet::new();
    let owner = REL.to_string();
    let prefix = format!("{owner}/");
    for (key, value) in &model.rows {
        if key.table != Table::TopoInstances || scopes.separate.contains(&key.term) {
            continue;
        }
        let instance: InternalTopologyInstance = serde_json::from_value(value.clone())?;
        if instance.owner_path != owner
            || !owners.insert(key.term)
            || !instance.fabric_terminals.is_empty()
            || !contains_only_internal_parts(model, key.term, &external)
        {
            return Ok(false);
        }
        let switch_base = scopes.switch_base.get(&key.term).copied();
        let mut switches = model.rows_of(switch_base.unwrap_or(key.term), Table::Switches);
        let Some((_, switch)) = switches.next() else {
            return Ok(false);
        };
        if switch["path"].as_str() != Some(&owner) || switches.next().is_some() {
            return Ok(false);
        }
        let exports: Vec<PortDef> = serde_json::from_value(switch["ports"].clone())?;
        let names = exports
            .iter()
            .map(|port| port.path.strip_prefix(&prefix))
            .collect::<Option<BTreeSet<_>>>();
        let Some(names) = names else { return Ok(false) };
        let bindings = instance
            .bindings
            .iter()
            .map(|row| row.fabric_port_path.strip_prefix(&prefix))
            .collect::<Option<BTreeSet<_>>>();
        if names.is_empty()
            || names.len() != exports.len()
            || names.len() != instance.bindings.len()
            || bindings.as_ref() != Some(&names)
        {
            return Ok(false);
        }
        let Some(&local) = graph.ids.get(&i64::from(key.term.0)) else {
            return Ok(false);
        };
        let mut found = BTreeSet::new();
        let mut ports = Vec::new();
        for (vertex, info) in graph.info[local][..graph.own_vertices[local] as usize]
            .iter()
            .enumerate()
        {
            if info.physical_kind == PhysicalKind::Port
                && info.class == VClass::Switching
                && info.node == PortNode::Plain
                && info.tier.is_some()
                && !info.proxy
            {
                let Some(name) = info.pin_name.as_deref() else {
                    return Ok(false);
                };
                if !found.insert(name) {
                    return Ok(false);
                }
                ports.push(vertex as u32);
            }
        }
        if found != names {
            return Ok(false);
        }
        let mut attached = BTreeSet::new();
        if switch_base.is_some() {
            let declared = ports.iter().copied().collect::<BTreeSet<_>>();
            let actual = graph.terms[local]
                .ports
                .iter()
                .copied()
                .collect::<BTreeSet<_>>();
            if !actual.is_subset(&declared) {
                return Ok(false);
            }
            let actual = actual_attachments.get(&local);
            ports.retain(|port| actual.is_some_and(|ports| ports.contains(port)));
            for &port in &ports {
                let Some(name) = graph.info[local][port as usize].pin_name.as_deref() else {
                    return Ok(false);
                };
                attached.insert(format!("{prefix}{name}"));
            }
        }
        if !forwarding_parts_hold(&instance, switch_base.map(|_| &attached))
            || (switch_base.is_none() || ports.len() > 1)
                && !one_forwarding_class(graph, local, ports)
        {
            return Ok(false);
        }
    }
    Ok(!owners.is_empty() && scopes.switch_base.keys().all(|term| owners.contains(term)))
}

fn contains_only_internal_parts(
    model: &Model,
    owner: TermKey,
    external: &BTreeSet<TermKey>,
) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending: Vec<_> = model
        .cells_of(owner)
        .iter()
        .map(|cell| cell.child)
        .collect();
    while let Some(term) = pending.pop() {
        if !seen.insert(term) {
            continue;
        }
        if external.contains(&term) {
            return false;
        }
        pending.extend(model.cells_of(term).iter().map(|cell| cell.child));
    }
    true
}

fn forwarding_parts_hold(
    instance: &InternalTopologyInstance,
    attached: Option<&BTreeSet<String>>,
) -> bool {
    let components: BTreeMap<_, _> = instance
        .topology
        .components
        .iter()
        .map(|part| (part.id.as_str(), part))
        .collect();
    let supported = |part: &&fabric_model::internal_topology::TopologyComponent| {
        let forwards = match part.kind {
            ComponentKind::NetworkAsic => part.forwarding == Some(PortForwarding::AllPorts),
            ComponentKind::InternalLink => part.ports.len() == 2 && part.forwarding.is_none(),
            _ => false,
        };
        forwards
            && !part.ports.is_empty()
            && part.ports.iter().all(|port| {
                part.port_modes.get(port).is_some_and(|modes| {
                    !modes.is_empty() && modes.iter().all(|mode| mode.protocol != "power")
                })
            })
    };
    components.len() == instance.topology.components.len()
        && components.values().all(supported)
        && instance.bindings.iter().all(|binding| {
            components
                .get(binding.endpoint.component.as_str())
                .is_some_and(|part| {
                    (part.kind == ComponentKind::NetworkAsic
                        || attached.is_some_and(|ports| !ports.contains(&binding.fabric_port_path)))
                        && binding
                            .endpoint
                            .port
                            .as_ref()
                            .is_some_and(|port| part.ports.contains(port))
                })
        })
        && instance.topology.links.iter().all(|link| {
            link.bidirectional
                && [&link.from, &link.to].iter().all(|end| {
                    end.port.as_ref().is_some_and(|port| {
                        components
                            .get(end.component.as_str())
                            .is_some_and(|part| part.ports.contains(port))
                    })
                })
        })
}

fn one_forwarding_class(graph: &mut LocalGraphs, local: usize, ports: Vec<u32>) -> bool {
    let expected = ports.len();
    // The normal boundary only includes ports mentioned by parent rows. This
    // local proof also checks the switch's currently uncabled export terminals.
    let original = std::mem::replace(&mut graph.terms[local].ports, ports);
    let summary = Engine::default().summarize(&graph.terms, local, &[]);
    graph.terms[local].ports = original;
    matches!(&summary.classes[..], [class] if class.ports.len() == expected)
}
