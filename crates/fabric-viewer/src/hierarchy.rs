//! Scoped logical hierarchy navigation over the retained model, never inferred geometry.
use anyhow::{bail, ensure, Context, Result};
use fabric_model::{FabricDef, GraphHierarchyIndex};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HierarchyQuery {
    pub path: String,
    pub session: Option<String>,
    pub component: Option<String>,
    #[serde(default)]
    pub offset: usize,
    pub limit: Option<usize>,
}

pub fn children(fabric: &FabricDef, query: &HierarchyQuery) -> Result<Value> {
    ensure!(!query.path.is_empty(), "missing hierarchy path");
    ensure!(query.limit != Some(0), "limit must be positive");
    let index = GraphHierarchyIndex::build(&fabric.graph_hierarchy).map_err(anyhow::Error::msg)?;
    // The checked index already failed closed on unknown parents and parent
    // cycles anywhere in the hierarchy (RT-ARCH-764); identities are opaque
    // and exact.
    index.node(&query.path).map_err(anyhow::Error::msg)?;
    let mut rows = Vec::new();
    if query.component.is_none() {
        for node in &fabric.graph_hierarchy {
            if node.parent_path.as_deref() == Some(query.path.as_str()) {
                rows.push(hierarchy_row(&node.path, &node.local_id, &json!(node.kind)));
            }
        }
    }
    let instances: Vec<_> = fabric
        .internal_topology
        .as_ref()
        .map(|topology| {
            topology
                .instances
                .iter()
                .filter(|instance| instance.owner_path == query.path)
                .collect()
        })
        .unwrap_or_default();
    ensure!(instances.len() <= 1, "duplicate internal topology owner");
    page(query, rows, instances.first().copied())
}

/// One hierarchy child row of the response.
pub fn hierarchy_row(path: &str, local_id: &str, kind: &Value) -> Value {
    json!({"type":"hierarchy", "path":path, "local_id":local_id, "kind":kind, "geometry":"unknown"})
}

/// The response for `query` given the hierarchy child rows of the path (already empty when a
/// component is asked for) and the internal topology instance it owns: the flat fabric and the
/// term model (`crate::term`) both end here, so the two give the same words and the same shape.
pub fn page(
    query: &HierarchyQuery,
    mut rows: Vec<Value>,
    instance: Option<&fabric_model::internal_topology::InternalTopologyInstance>,
) -> Result<Value> {
    page_with_children(
        query,
        rows.len(),
        |index| Ok(std::mem::take(&mut rows[index])),
        instance,
    )
}

pub(crate) fn page_with_children(
    query: &HierarchyQuery,
    physical: usize,
    mut child: impl FnMut(usize) -> Result<Value>,
    instance: Option<&fabric_model::internal_topology::InternalTopologyInstance>,
) -> Result<Value> {
    let mut rows = Vec::new();
    let instances: Vec<_> = instance.into_iter().collect();
    if let Some(instance) = instances.first().copied() {
        let mut by_id = HashMap::new();
        for component in &instance.topology.components {
            ensure!(
                !component.id.is_empty()
                    && by_id.insert(component.id.as_str(), component).is_none(),
                "duplicate or empty component identity"
            );
        }
        if let Some(id) = query.component.as_deref() {
            ensure!(by_id.contains_key(id), "unknown component");
        }
        for component in &instance.topology.components {
            let mut visited = HashSet::new();
            let mut current = Some(component.id.as_str());
            while let Some(id) = current {
                ensure!(visited.insert(id), "cyclic component ancestry");
                current = by_id
                    .get(id)
                    .ok_or_else(|| anyhow::anyhow!("unknown component parent"))?
                    .parent_component
                    .as_deref();
            }
            if component.parent_component.as_deref() == query.component.as_deref() {
                rows.push(json!({"type":"component", "owner_path":query.path, "component_id":component.id, "kind":component.kind, "specification_id":component.specification_id, "geometry":"unknown"}));
            }
        }
    } else if query.component.is_some() {
        bail!("unknown component owner");
    }
    let total = physical
        .checked_add(rows.len())
        .context("hierarchy child count overflow")?;
    ensure!(query.offset <= total, "offset exceeds child count");
    let end = query
        .limit
        .map(|limit| query.offset.saturating_add(limit).min(total))
        .unwrap_or(total);
    let next = (end < total).then_some(end);
    let mut children = Vec::with_capacity(end - query.offset);
    for rank in query.offset..end.min(physical) {
        children.push(child(rank)?);
    }
    children
        .extend(rows.drain(query.offset.saturating_sub(physical)..end.saturating_sub(physical)));
    Ok(
        json!({"format":"computwin.viewer-hierarchy.v1", "parent":{"path":query.path,"component":query.component}, "coverage":"modeled", "internal_topology":if instances.is_empty() { "not_modeled" } else { "modeled" }, "total":total, "children":children, "next_offset":next}),
    )
}
