//! Viewer path requests over the routes retained in a sealed term model.

use crate::path::{
    dedup, failed_endpoint_message, missing_port_message, PathError, PathRequest, ALTERNATIVES_CAP,
    UNAVAILABLE_FIGURES,
};
use crate::term::TermModel;
use fabric_analysis::{RoutingError, RoutingPolicy};
use fabric_engine::term_graph::{
    local_graph::{
        LocalGraphs, Medium, PhysicalKind, PortNode, Relation, TierRole, VClass, VertexInfo,
    },
    physical_hops::{Distances, RouteFailures, Terminal},
    trace_evidence::TraceEvidence,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) fn find_path(model: &TermModel, request: &PathRequest) -> Result<Value, PathError> {
    let policy = request.routing.as_deref().unwrap_or("any");
    let routing = RoutingPolicy::parse(policy).ok_or_else(|| {
        PathError::BadRequest(format!(
            "unknown routing '{policy}'; use any or valley-free"
        ))
    })?;
    let unavailable = |error: anyhow::Error| PathError::Unavailable(format!("{error:#}"));
    let nearby = if routing == RoutingPolicy::Any
        && request.fail_scope.is_empty()
        && request.fail_cable.is_empty()
    {
        model.nearby_route_graph(&request.from, &request.to)
    } else {
        None
    };
    let graphs = match &nearby {
        Some(graph) => graph,
        None => model.route_graphs().map_err(unavailable)?,
    };
    let unrankable = |error: anyhow::Error| {
        PathError::BadRequest(format!("cannot trace under {policy} routing: {error}"))
    };
    if routing == RoutingPolicy::ValleyFree {
        Distances::new(graphs)
            .check_valley_tiers(&model.stored.model)
            .map_err(unrankable)?;
    }
    let scopes = dedup(&request.fail_scope);
    let cables = dedup(&request.fail_cable);
    let mut cuts = RouteFailures::default();
    for scope in &scopes {
        cuts.add_scope(graphs, &model.stored.model, scope)
            .map_err(|error| {
                PathError::BadRequest(format!("cannot fail scope '{scope}': {error}"))
            })?;
    }
    cuts.add_named_cables(graphs, &model.stored.model, &cables)
        .map_err(|error| PathError::BadRequest(format!("{error:#}")))?;
    let failed = |removed| json!({"scopes": scopes, "cables": cables, "paths_removed": removed});
    let resolve = |name: &str| {
        graphs
            .resolve_terminal(name)
            .map(|(path, _, vertex)| Terminal { path, vertex })
            .ok_or_else(|| PathError::Refused {
                kind: "endpoint_not_found",
                message: endpoint_message(graphs, name),
                failed: failed(false),
            })
    };
    let from = resolve(&request.from)?;
    let to = resolve(&request.to)?;
    for (terminal, name) in [(&from, &request.from), (&to, &request.to)] {
        if cuts.terminal_failed(terminal) {
            return Err(PathError::Refused {
                kind: "no_path",
                message: failed_endpoint_message(&request.from, &request.to, name),
                failed: failed(false),
            });
        }
    }
    let mut distances = Distances::with_failures(graphs, &cuts);
    let found = match routing {
        RoutingPolicy::Any => distances.shortest_paths(&from, &to, ALTERNATIVES_CAP),
        RoutingPolicy::ValleyFree => distances
            .valley_free_paths(&from, &to, ALTERNATIVES_CAP)
            .map_err(unrankable)?,
    };
    if found.paths.is_empty() {
        let removed = if cables.is_empty() && scopes.is_empty() {
            false
        } else {
            match routing {
                RoutingPolicy::Any => {
                    fabric_engine::term_graph::physical_hops::connected(graphs, &from, &to)
                }
                RoutingPolicy::ValleyFree => {
                    let before = Distances::new(graphs)
                        .valley_free_paths(&from, &to, 0)
                        .map_err(unrankable)?;
                    !before.complete || !before.paths.is_empty()
                }
            }
        };
        if removed {
            let names = cables
                .iter()
                .chain(&scopes)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let unit = if scopes.is_empty() { "cable" } else { "unit" };
            let message = match routing {
                RoutingPolicy::Any => format!(
                    "every path between '{}' and '{}' uses a failed {unit} (failed: {names})",
                    request.from, request.to
                ),
                RoutingPolicy::ValleyFree => format!(
                    "no valley-free path between '{}' and '{}' avoids the failed {unit}s (failed: {names})",
                    request.from, request.to
                ),
            };
            return Err(PathError::Refused {
                kind: "no_path_failures",
                message,
                failed: failed(true),
            });
        }
        if routing == RoutingPolicy::ValleyFree {
            let mut intact = Distances::new(graphs);
            let a = (&from, request.from.as_str());
            let b = (&to, request.to.as_str());
            let owner = |part: &str| model.switch_owns_part(part).ok();
            let why = intact
                .unranked_forwarder_on_shortest_path(&model.stored.model, a, b, owner)
                .or_else(|| intact.unranked_forwarder_on_unique_path(a, b, owner))
                .map(|switch| format!(": {}", RoutingError::UntieredSwitch { switch }))
                .unwrap_or_default();
            return Err(PathError::Refused {
                kind: "no_path",
                message: format!(
                    "no valley-free path between '{}' and '{}'{why}",
                    request.from, request.to
                ),
                failed: failed(false),
            });
        }
        return Err(PathError::Refused {
            kind: "no_path",
            message: format!(
                "failed to trace path from '{}' to '{}': no path between {} and {}",
                request.from, request.to, request.from, request.to
            ),
            failed: failed(false),
        });
    }
    let count = found.paths.len();
    let hops = found.paths.get(request.alternative).ok_or_else(|| {
        PathError::BadRequest(format!(
            "alternative {} is out of range: the pair has {count} minimum-hop path{}",
            request.alternative,
            if count == 1 { "" } else { "s" }
        ))
    })?;

    let mut entities = Vec::new();
    let mut owners = BTreeMap::new();
    let mut note = |id: Option<&String>| {
        if let Some(id) = id {
            if !entities.contains(id) {
                entities.push(id.clone());
            }
        }
    };
    let mut owner = |path: &str| {
        owners
            .entry(path.to_owned())
            .or_insert_with(|| path_entity(model, path))
            .clone()
    };
    let mut evidence = TraceEvidence::new(graphs, &model.stored.model);
    let mut at = request.from.clone();
    let mut rows = Vec::with_capacity(hops.len());
    let mut cable_segments = 0;
    let mut cable_length = Some(0_u64);
    for (index, hop) in hops.iter().enumerate() {
        let next = distances.name(&hop.terminal).ok_or_else(|| {
            PathError::Unavailable("a stored route vertex has no public address".to_owned())
        })?;
        let term = distances.term_at(&hop.owner);
        let from_entity = owner(&at);
        let to_entity = owner(&next);
        note(from_entity.as_ref());
        note(to_entity.as_ref());
        let scope = graphs.name_of(&hop.owner);
        let mut cable_ids = Vec::new();
        let mut length = None;
        let mut medium = None;
        let relation = if graphs.is_cable(term, hop.edge) {
            cable_segments += 1;
            let cable = evidence
                .cable((term, hop.edge), &scope, &at, &next)
                .map_err(unavailable)?
                .ok_or_else(|| {
                    PathError::Unavailable(format!(
                        "the route from '{at}' to '{next}' has no stored cable evidence"
                    ))
                })?;
            length = cable.length_nm;
            cable_length = cable_length
                .zip(length)
                .and_then(|(sum, length)| sum.checked_add(length));
            medium = match cable.medium {
                Medium::Fiber => Some("Fiber"),
                Medium::Copper => Some("Copper"),
                Medium::Unknown => None,
            };
            cable_ids = cable.segments;
            cable_ids.sort_unstable_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            for id in &cable_ids {
                let routes = model
                    .scoped()
                    .and_then(|records| records.cable_routes(id))
                    .map_err(unavailable)?;
                for connector in routes.connectors {
                    let entity = connector
                        .parent
                        .as_deref()
                        .and_then(&mut owner)
                        .or_else(|| connector.bind_port.as_deref().and_then(&mut owner));
                    note(entity.as_ref());
                }
            }
            "physical-cable"
        } else if graphs.edge_attrs[term]
            .get(&hop.edge)
            .and_then(|a| a.relation)
            == Some(Relation::Forwarding)
            || graphs.is_own_forwarding(term, hop.edge)
        {
            "internal-forwarding"
        } else {
            "internal-link"
        };
        rows.push(json!({
            "index": index,
            "relation": relation,
            "from_path": at,
            "to_path": next,
            "from_entity": from_entity,
            "to_entity": to_entity,
            // Native GraphIR carries the segment IDs without a physical
            // registry display name for the logical cable unit.
            "cable_name": Value::Null,
            "cable_ids": cable_ids,
            "medium": medium,
            "length_nm": length,
            "length_unknown": relation == "physical-cable" && length.is_none(),
            "latency_ps": {"unavailable": UNAVAILABLE_FIGURES},
            "loss_mdb": {"unavailable": UNAVAILABLE_FIGURES},
        }));
        at = next;
    }
    let mut endpoint = |name: &str, terminal: &Terminal| {
        let term = distances.term_at(&terminal.path);
        let info = &graphs.info[term][terminal.vertex as usize];
        json!({"path": name, "entity": owner(name), "node_type": node_type(info)})
    };
    Ok(json!({
        "from": endpoint(&request.from, &from),
        "to": endpoint(&request.to, &to),
        "routing": policy,
        "alternatives": {"index": request.alternative, "count": count, "complete": found.complete},
        "hops": rows,
        "entities": entities,
        "totals": {
            "hops": hops.len(),
            "cable_segments": cable_segments,
            "cable_length_nm": cable_length,
            "latency_ps": {"unavailable": UNAVAILABLE_FIGURES},
            "loss_mdb": {"unavailable": UNAVAILABLE_FIGURES},
        },
        "failed": failed(false),
    }))
}

fn endpoint_message(graphs: &LocalGraphs, name: &str) -> String {
    if let Some((part, _)) = name.rsplit_once('/') {
        if let Ok(scope) = graphs.resolve_scope(part) {
            let ports: Vec<_> = graphs.info[scope.term][..graphs.own_vertices[scope.term] as usize]
                .iter()
                .filter_map(|info| info.pin.and(info.pin_name.as_deref()))
                .filter(|pin| !pin.contains('/'))
                .map(|pin| format!("{part}/{pin}"))
                .collect();
            if !ports.is_empty() {
                return missing_port_message(name, part, ports);
            }
        }
    }
    format!("trace endpoint not found: '{name}'")
}

pub(crate) fn path_entity(model: &TermModel, path: &str) -> Option<String> {
    let scoped = model.scoped().ok()?;
    let mut prefix = path.split('#').next()?;
    loop {
        if let Ok(at) = scoped.placement_of_path(prefix) {
            if let Ok(view) = scoped.parts(&at, crate::term_scope::PARTS) {
                // Match the flat viewer's highlightable layout entities. Rack
                // ownership stays in the inventory when height is unauthored.
                let device = view.devices.iter().any(|device| {
                    device.path == prefix
                        && device.node_kind != fabric_model::schema::NodeKind::Gpu
                        && (device.rack_id.is_none() || device.height_u.is_some())
                });
                if device
                    || view.panels.iter().any(|panel| panel.id == prefix)
                    || view.rack_equipment.iter().any(|item| item.path == prefix)
                {
                    return Some(prefix.to_owned());
                }
            }
        }
        prefix = prefix.rsplit_once('/')?.0;
    }
}

fn node_type(info: &VertexInfo) -> &'static str {
    match (info.physical_kind, info.node, info.class, info.tier) {
        (PhysicalKind::Crossbar, _, _, _) => "CrossbarPort",
        (PhysicalKind::Port, PortNode::NvSwitchPort, _, _) => "NvSwitchPort",
        (PhysicalKind::Port, PortNode::NvlinkPort, _, _) => "GenericPort",
        (PhysicalKind::Port, _, VClass::Endpoint, _) => "ComputeNic",
        (PhysicalKind::Port, _, VClass::Passive, _) => "PatchPanelPort",
        (PhysicalKind::Port, _, _, Some(TierRole::Leaf)) => "LeafPort",
        (PhysicalKind::Port, _, _, Some(TierRole::Spine)) => "SpinePort",
        (PhysicalKind::Port, _, _, Some(TierRole::Core)) => "CorePort",
        (PhysicalKind::Port, _, _, _) => "GenericPort",
        _ => "Other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    use std::path::Path;

    #[test]
    fn path_entity_resolves_passive_rack_equipment() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/nvl72-greenfield-fill/design.v");
        let archive = tempfile::tempdir().unwrap();
        physical::build_archive(&source, archive.path(), ConstraintMode::Strict, false).unwrap();
        let (_, db) = physical::open_archive(archive.path()).unwrap();
        let stored = physical::load_primary(&db).unwrap();
        let model = TermModel::from_physical_records(stored.into());
        let scoped = model.scoped().unwrap();
        let mut queue = vec![scoped.placement("").unwrap()];
        let mut equipment_path = None;
        while let Some(at) = queue.pop() {
            let parts = scoped.parts(&at, crate::term_scope::PARTS).unwrap();
            if let Some(equipment) = parts.rack_equipment.first() {
                equipment_path = Some(equipment.path.clone());
                break;
            }
            for child in scoped.children(&at) {
                let addr = if at.address.is_empty() {
                    child.name.clone()
                } else {
                    format!("{}/{}", at.address, child.name)
                };
                if let Ok(next) = scoped.placement(&addr) {
                    queue.push(next);
                }
            }
        }
        let equipment_path =
            equipment_path.expect("greenfield fill fixture has passive rack_equipment");
        let hop_path = format!("{equipment_path}/port0");
        assert_eq!(
            path_entity(&model, &hop_path).as_deref(),
            Some(equipment_path.as_str())
        );
    }
}
