//! Historical graphs retain wire identities but omit some source facts, including the mode of
//! a logical wire and whether an unused terminal was required. Check those against the saved
//! topology using the model validator that also checks a newly built design.
use super::{visit_devices, visit_owned_rows};
use anyhow::{Context, Result};
use fabric_engine::scoped_records::ScopedRecords;
use fabric_graph::FabricGraph;
use fabric_model::internal_topology::{
    InternalTopologyInstance, InternalTopologyView, TopologyInterner,
};
use fabric_model::normalized::Table;
use fabric_reconcile::term_runs::PlacementIndex;
use std::collections::HashMap;

pub(super) fn validate(records: &ScopedRecords, graph: &FabricGraph) -> Result<()> {
    let model = records.model();
    if !model
        .present
        .iter()
        .any(|table| table.name().starts_with("internal_topology."))
    {
        return Ok(());
    }
    let index = PlacementIndex::new(model);
    let mut topology = InternalTopologyView::default();
    let mut templates = TopologyInterner::default();
    visit_owned_rows(records, &index, Table::TopoInstances, |value| {
        let mut instance: InternalTopologyInstance = serde_json::from_value(value)?;
        instance.topology = templates.intern(instance.topology);
        topology.instances.push(instance);
        Ok(())
    })?;
    let mut logical = Vec::new();
    read_rows(records, &index, Table::TopoLogicalLinks, &mut logical)?;
    topology.logical_links = logical.into();
    topology.hierarchy = records.ordered_topology_hierarchy()?;
    read_rows(
        records,
        &index,
        Table::TopoDeviceForwarding,
        &mut topology.device_forwarding,
    )?;
    read_rows(
        records,
        &index,
        Table::TopoFabricServiceResources,
        &mut topology.fabric.resources,
    )?;
    read_rows(
        records,
        &index,
        Table::TopoFabricServiceLinks,
        &mut topology.fabric.links,
    )?;
    read_rows(
        records,
        &index,
        Table::TopoFabricServiceTransits,
        &mut topology.fabric.transits,
    )?;
    visit_owned_rows(records, &index, Table::TopoRequiredNvlinkPorts, |value| {
        topology
            .required_nvlink_ports
            .insert(serde_json::from_value(value)?);
        Ok(())
    })?;
    fabric_engine::build::routes::for_each_cable_path(model, &mut |path, _| {
        for link in records.cable_fabric_links(path)? {
            if link
                .segment_cable_ids
                .first()
                .is_some_and(|first| first == path)
            {
                topology.fabric_links.push(link);
            }
        }
        Ok(())
    })?;

    // Use the source device owner and physical kind, including when its boundary graph vertex
    // belongs to a chip inside the device. Borrow the verified graph's names for the port index.
    let kinds: HashMap<_, _> = records
        .ordered_graph_hierarchy()?
        .into_iter()
        .map(|node| (node.path, node.kind))
        .collect();
    let mut ports = Vec::new();
    let mut device = |path: &str, bank: &[fabric_model::PortDef]| -> Result<()> {
        let (owner, kind) = kinds
            .get_key_value(path)
            .with_context(|| format!("internal topology missing typed device '{path}'"))?;
        for port in bank {
            let vertex = graph
                .vertex_by_path(&port.path)
                .filter(|vertex| vertex.path() == port.path)
                .with_context(|| {
                    format!("internal topology missing boundary port '{}'", port.path)
                })?;
            ports.push((owner.as_str(), kind, vertex.path()));
        }
        Ok(())
    };
    visit_devices(
        records,
        &index,
        Table::Computes,
        |row: fabric_model::ComputeDef| {
            device(&row.path, &row.ports)?;
            device(&row.path, &row.nvlink_ports)
        },
    )?;
    visit_devices(
        records,
        &index,
        Table::Switches,
        |row: fabric_model::SwitchDef| device(&row.path, &row.ports),
    )?;
    topology
        .validate_boundary_paths(ports)
        .map_err(anyhow::Error::msg)
}

fn read_rows<T: serde::de::DeserializeOwned>(
    records: &ScopedRecords,
    index: &PlacementIndex<'_>,
    table: Table,
    rows: &mut Vec<T>,
) -> Result<()> {
    visit_owned_rows(records, index, table, |row| {
        rows.push(serde_json::from_value(row)?);
        Ok(())
    })
}
