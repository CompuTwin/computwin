use crate::term_graph::physical_hops::Terminal;
use crate::term_graph::{internal::instance_vertices, local_graph::LocalGraphs};
use fabric_model::internal_topology::InternalTopologyInstance;
use fabric_model::normalized::{absolutize, Model, Table};

mod rank;

/// GraphIR emits device ports and crossbars, projected forwarding crossbars, and
/// then the internal vertices of each topology owner. Term-local vertex numbers
/// can also count terminal aliases and do not give that order.
pub fn vertex_index(
    model: &Model,
    graphs: &LocalGraphs,
    vertex: &Terminal,
    name: &str,
) -> Option<u32> {
    if model
        .root_facts
        .get("groups")
        .is_some_and(|groups| groups.as_array().is_none_or(|groups| !groups.is_empty()))
        || model
            .context_overrides
            .iter()
            .any(|entry| affects_order(entry.table))
        || model
            .placement_overrides
            .iter()
            .any(|entry| affects_order(entry.table))
    {
        return None;
    }

    let owner = graphs.name_of(&vertex.path);
    let scope = graphs.resolve_scope(&owner).ok()?;
    if scope.path != vertex.path {
        return None;
    }
    rank::vertex_index(model, &owner, name)
        .or_else(|| single_topology_index(model, graphs, &scope, &owner, name))
}

fn single_topology_index(
    model: &Model,
    graphs: &LocalGraphs,
    scope: &crate::term_graph::local_graph::Resolved,
    owner: &str,
    name: &str,
) -> Option<u32> {
    let mut topology = None;
    for (key, row) in &model.rows {
        match key.table {
            Table::Switches | Table::TopoDeviceForwarding => return None,
            Table::Computes => {
                if !row.get("ports")?.as_array()?.is_empty()
                    || row
                        .get("nvlink_ports")
                        .is_some_and(|ports| ports.as_array().is_none_or(|ports| !ports.is_empty()))
                {
                    return None;
                }
            }
            Table::TopoInstances => {
                if topology.replace((key.term, row)).is_some() {
                    return None;
                }
            }
            _ => {}
        }
    }

    let (term, row) = topology?;
    if model.variant_count(term) != 1 {
        return None;
    }
    if graphs.ids.get(&i64::from(term.0)) != Some(&scope.term) {
        return None;
    }
    let instance: InternalTopologyInstance =
        serde_json::from_value(absolutize(row.clone(), owner)).ok()?;
    if !instance.bindings.is_empty() {
        return None;
    }
    let vertices = instance_vertices(&instance, &|_, _, _| false).ok()?;
    let index = vertices.iter().position(|vertex| vertex.path == name)?;
    u32::try_from(index).ok()
}

fn affects_order(table: Table) -> bool {
    matches!(
        table,
        Table::Switches | Table::Computes | Table::TopoDeviceForwarding | Table::TopoInstances
    )
}
