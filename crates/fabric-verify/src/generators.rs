//! Graph builders for validation tests.
//!
//! These helpers lower a `FabricDef` into `FabricGraph` through the engine-owned
//! GraphIR lowerer, so tests can check graph invariants (reachability, bridge
//! detection, NIC coverage, etc.) on hand-built or compiled native fabrics.

use std::path::Path;

use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, ReachabilityScopeContract, TopologyMetadata,
};
use fabric_model::FabricDef;
use tempfile::TempDir;

/// Build a `FabricGraph` from a `FabricDef`, returning both the graph and the
/// `TempDir` that backs the memory-mapped files.
///
/// Takes `&FabricDef` so hyperscale callers (2GW) can validate materialization
/// and build the graph without cloning a multi-GB fabric mid-flight.
///
/// **Important:** The caller must keep the returned `TempDir` alive for the
/// lifetime of the `FabricGraph`. Dropping it invalidates the mmap.
pub fn build_graph_from_def(fabric: &FabricDef) -> anyhow::Result<(FabricGraph, TempDir)> {
    build_graph_from_def_with_scope(fabric, ReachabilityScopeContract::Global)
}

/// Build a test graph with one exact authored reachability obligation.
///
/// Expanded fabrics lower their explicit structural hierarchy. Hand-built
/// test fixtures without that runtime evidence receive a deliberately flat,
/// test-only hierarchy from their device records; no port path is parsed.
pub fn build_graph_from_def_with_scope(
    fabric: &FabricDef,
    reachability_scope: ReachabilityScopeContract,
) -> anyhow::Result<(FabricGraph, TempDir)> {
    let dir = TempDir::new()?;
    build_graph_from_def_in(fabric, reachability_scope, dir.path())?;
    let graph = FabricGraph::open(dir.path())?;
    Ok((graph, dir))
}

/// Inner helper: build graph files into an existing directory path.
fn build_graph_from_def_in(
    fabric: &FabricDef,
    reachability_scope: ReachabilityScopeContract,
    dir: &Path,
) -> anyhow::Result<()> {
    let owned_fabric;
    let fabric = if fabric.graph_hierarchy.is_empty() {
        owned_fabric = {
            let mut fixture = fabric.clone();
            fixture.graph_hierarchy = flat_test_hierarchy(&fixture)?;
            fixture
        };
        &owned_fabric
    } else {
        fabric
    };
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric)?;
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };
    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(dir, metadata, cardinality.num_cables)?;
    fabric_engine::lower_fabric_to_graph(fabric, reachability_scope, &mut builder)?;
    builder.finish()?;
    Ok(())
}

fn flat_test_hierarchy(
    fabric: &FabricDef,
) -> anyhow::Result<Vec<fabric_model::GraphHierarchyNodeDef>> {
    use std::collections::HashSet;

    fn auxiliary_kind(kind: &fabric_model::schema::NodeKind) -> fabric_model::schema::NodeKind {
        use fabric_model::schema::NodeKind;
        match kind {
            NodeKind::Gpu => NodeKind::Gpu,
            NodeKind::NvSwitch => NodeKind::NvSwitch,
            NodeKind::RackEquipment => NodeKind::RackEquipment,
            _ => NodeKind::Switch,
        }
    }

    let root = format!("fabric-verify-test-root:{}", fabric.name);
    let mut hierarchy = vec![fabric_model::GraphHierarchyNodeDef {
        local_id: root.clone(),
        path: root.clone(),
        parent_path: None,
        kind: fabric_model::schema::NodeKind::Datacenter,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    }];
    let mut devices = Vec::<(&str, fabric_model::schema::NodeKind)>::new();
    for group in &fabric.groups {
        for switch in &group.switches {
            let kind = fabric
                .auxiliary_switch_kinds
                .get(&switch.path)
                .map(auxiliary_kind)
                .unwrap_or(fabric_model::schema::NodeKind::Switch);
            devices.push((&switch.path, kind));
        }
        devices.extend(group.computes.iter().map(|compute| {
            (
                compute.path.as_str(),
                fabric_model::schema::NodeKind::Compute,
            )
        }));
    }
    for switch in &fabric.switches {
        let kind = fabric
            .auxiliary_switch_kinds
            .get(&switch.path)
            .map(auxiliary_kind)
            .unwrap_or(fabric_model::schema::NodeKind::Switch);
        devices.push((&switch.path, kind));
    }
    devices.extend(fabric.computes.iter().map(|compute| {
        (
            compute.path.as_str(),
            fabric_model::schema::NodeKind::Compute,
        )
    }));
    devices.extend(fabric.panels.iter().map(|panel| {
        (
            panel.id.as_str(),
            fabric_model::schema::NodeKind::PatchPanel,
        )
    }));

    let mut seen = HashSet::with_capacity(devices.len());
    for (index, (path, kind)) in devices.into_iter().enumerate() {
        if !seen.insert(path) {
            anyhow::bail!("test fabric contains duplicate device identity '{path}'");
        }
        let order = u32::try_from(index + 1)
            .map_err(|_| anyhow::anyhow!("test hierarchy exceeds u32 cardinality"))?;
        hierarchy.push(fabric_model::GraphHierarchyNodeDef {
            local_id: path.to_string(),
            path: path.to_string(),
            parent_path: Some(root.clone()),
            kind,
            logical_plane_ordinal: None,
            sibling_order: order - 1,
            traversal_order: order,
        });
    }
    Ok(hierarchy)
}
