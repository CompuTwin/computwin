//! The device detail bodies of one address, from the terms (RT-ARCH-1039, V1-VD).
//!
//! A detail body (switch, compute, panel) is built by the same builders the flat session uses
//! ([`crate::detail`]), over a *context of the device*: the fabric and materialized records of the
//! placement the device sits in, plus the connectors, connections and cables of the routes that
//! reach it. The routes are found through the owning terms' cable rows ([`ScopedRecords::cables_touching`],
//! [`ScopedRecords::panel_face_cables`]) one panel at a time, and the devices that own the far
//! ends are read from their own placements, so the cost is the depth of the path and the length
//! of the routes, never the placements of the design.

use crate::detail::{
    diagnose_compute_detail, diagnose_panel_detail, diagnose_switch_detail, ComputeDetailResponse,
    DiagnosticConnectorIndex, DiagnosticRenderingContext, PanelDetailResponse,
    SwitchDetailResponse,
};
use crate::scoped_records::{Placement, ScopedRecords};
use anyhow::{Context, Result};
use fabric_model::connector_id::ConnectorId;
use fabric_model::materialized::{MaterializeDefaults, MvPatchPanel};
use fabric_model::{ConnectionDef, ConnectorDef, FabricDef};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The kind of device an address names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Switch,
    Compute,
    Panel,
}

impl ScopedRecords {
    /// The placement a device path sits in: the cells its path follows from the root.
    pub fn placement_of_path(&self, path: &str) -> Result<Placement> {
        self.device_placement(path)
    }

    fn device_placement(&self, path: &str) -> Result<Placement> {
        use fabric_model::normalized::{relativize_str, RowKey, Table};

        let (chain, _) = self.chain_of(path);
        let mut address = chain
            .iter()
            .map(|link| link.local.as_str())
            .collect::<Vec<_>>()
            .join("/");
        // A part may be declared by its enclosing rack or group, even when its ID
        // ends at a child cell. Inspect only the terms on this address's chain.
        for depth in (0..=chain.len()).rev() {
            let term = depth
                .checked_sub(1)
                .map_or(self.model().root, |i| chain[i].term);
            let relative = relativize_str(path, &address);
            let names_target = |id: &str| id == path || Some(id) == relative.as_deref();
            for (table, field) in [
                (Table::Switches, "path"),
                (Table::Computes, "path"),
                (Table::Panels, "id"),
                (Table::Racks, "id"),
                (Table::RackEquipment, "path"),
            ] {
                let start = RowKey {
                    term,
                    table,
                    key: String::new(),
                };
                let mut rows = self
                    .model()
                    .rows
                    .range(start..)
                    .take_while(|(key, _)| key.term == term && key.table == table);
                if rows.any(|(_, row)| {
                    row[field].as_str().is_some_and(names_target)
                        || ["ports", "nvlink_ports"].iter().any(|bank| {
                            row[*bank].as_array().is_some_and(|ports| {
                                ports
                                    .iter()
                                    .any(|port| port["path"].as_str().is_some_and(names_target))
                            })
                        })
                }) {
                    return self.placement(&address);
                }
            }
            if depth != 0 {
                address.truncate(address.len() - chain[depth - 1].local.len());
                if address.ends_with('/') {
                    address.pop();
                }
            }
        }
        anyhow::bail!("no part declares {path}")
    }

    fn kind_in(fabric: &FabricDef, path: &str) -> Option<DeviceKind> {
        let switch = fabric.switches.iter().any(|d| d.path == path)
            || fabric
                .groups
                .iter()
                .any(|g| g.switches.iter().any(|d| d.path == path));
        let compute = fabric.computes.iter().any(|d| d.path == path)
            || fabric
                .groups
                .iter()
                .any(|g| g.computes.iter().any(|d| d.path == path));
        if switch {
            Some(DeviceKind::Switch)
        } else if compute {
            Some(DeviceKind::Compute)
        } else if fabric.panels.iter().any(|p| p.id == path) {
            Some(DeviceKind::Panel)
        } else {
            None
        }
    }

    /// The kind of the device at `path`, or `None` when no device of the model is there.
    pub fn device_kind(&self, path: &str) -> Result<Option<DeviceKind>> {
        let Ok(at) = self.device_placement(path) else {
            return Ok(None);
        };
        Ok(Self::kind_in(&self.parts_fabric(&at, true)?, path))
    }

    /// The rendering context of the device at `path` of the kind `want`: `None` when the model
    /// has no such device there.
    pub fn device_context(
        &self,
        path: &str,
        want: DeviceKind,
        defaults: MaterializeDefaults,
    ) -> Result<Option<DiagnosticRenderingContext>> {
        let Ok(at) = self.device_placement(path) else {
            return Ok(None);
        };
        let mut fabric = self.parts_fabric(&at, true)?;
        if Self::kind_in(&fabric, path) != Some(want) {
            return Ok(None);
        }
        let mut view = self.parts(&at, defaults)?;
        let mut cables: Vec<String> = match want {
            DeviceKind::Panel => self
                .panel_face_cables(path)?
                .into_values()
                .flatten()
                .collect(),
            _ => self
                .cables_and_assemblies_touching(path)?
                .into_values()
                .flatten()
                .collect(),
        };
        let mut seen_cables: BTreeSet<String> = BTreeSet::new();
        let mut seen_panels: BTreeSet<String> = BTreeSet::new();
        if want == DeviceKind::Panel {
            seen_panels.insert(path.to_owned());
        }
        let mut connectors: BTreeMap<String, ConnectorDef> = BTreeMap::new();
        let mut connections: Vec<ConnectionDef> = Vec::new();
        let mut seen_connections: BTreeSet<(String, String, Vec<String>)> = BTreeSet::new();
        let mut add_connection = |connection: ConnectionDef| {
            let key = (
                connection.src_path.clone(),
                connection.dst_path.clone(),
                connection.segment_cable_ids.clone(),
            );
            if seen_connections.insert(key) {
                connections.push(connection);
            }
        };
        let mut panel_defs = Vec::new();
        let mut panel_views = Vec::new();
        let mut assemblies = Vec::new();
        let mut direct_assemblies = BTreeSet::new();
        if want != DeviceKind::Panel {
            // A cable's local rows can end at a panel face. Device detail needs the
            // full connection and its opposite faces, all the way to the peer port.
            let ports: BTreeSet<_> = view
                .devices
                .iter()
                .filter(|device| device.path == path)
                .flat_map(|device| device.all_ports().map(|port| port.path.as_str()))
                .collect();
            let mut segments = BTreeSet::new();
            cables.sort_unstable();
            cables.dedup();
            let source = crate::build::routes::ModelSource::new(self.model(), self.model());
            for cable in &cables {
                let placed = self.placement(cable)?;
                let chain: Vec<_> = placed
                    .chain
                    .into_iter()
                    .map(|link| crate::build::LocalCell(link.index))
                    .collect();
                let (complete, panels) =
                    crate::build::routes::cable_connections_and_panels(&source, &chain)?;
                if crate::build::routes::is_harness_cell(&source, placed.term)? {
                    anyhow::ensure!(
                        complete
                            .iter()
                            .all(|connection| connection.segment_cable_ids.as_slice()
                                == std::slice::from_ref(cable)),
                        "device detail cannot render the binary remainder of assembly {cable}"
                    );
                    let assembly = self
                        .cable_assembly(cable)?
                        .with_context(|| format!("no assembly at {cable}"))?;
                    // Admission of a direct assembly checks every active
                    // leg, including those whose ends are outside this device.
                    for connection in complete {
                        add_connection(connection);
                    }
                    assemblies.push(assembly.assembly);
                    direct_assemblies.insert(cable.clone());
                    continue;
                }
                for panel in panels {
                    if seen_panels.insert(panel.clone()) {
                        let (def, mv) = self.panel_of(&panel, defaults)?;
                        panel_defs.push(def);
                        panel_views.push(mv);
                    }
                }
                for connection in complete {
                    if ports.contains(connection.src_path.as_str())
                        || ports.contains(connection.dst_path.as_str())
                    {
                        segments.extend(connection.segment_cable_ids.iter().cloned());
                        add_connection(connection);
                    }
                }
            }
            cables.extend(segments);
        }
        let mut position_maps = BTreeMap::new();
        while let Some(cable) = cables.pop() {
            if direct_assemblies.contains(&cable) || !seen_cables.insert(cable.clone()) {
                continue;
            }
            let record = self.cable_record(&cable, defaults)?;
            for connector in &record.routes.connectors {
                if let ConnectorId::PanelFace(face) = &connector.id {
                    if seen_panels.insert(face.panel_path.clone()) {
                        let panel = face.panel_path.clone();
                        let (def, mv) = self.panel_of(&panel, defaults)?;
                        panel_defs.push(def);
                        panel_views.push(mv);
                        if want == DeviceKind::Panel {
                            cables.extend(self.panel_face_cables(&panel)?.into_values().flatten());
                        }
                    }
                }
                connectors
                    .entry(connector.id.to_string())
                    .or_insert_with(|| connector.clone());
            }
            if want == DeviceKind::Panel {
                for connection in record.routes.connections {
                    add_connection(connection);
                }
            }
            assemblies.extend(record.routes.cable_assemblies.iter().cloned());
            position_maps.extend(record.routes.binary_cable_position_maps);
            view.cables.push(record.cable);
            view.strands.extend(record.strands);
        }
        let nvlink_projection = if want == DeviceKind::Compute {
            self.include_nvlink_details(&at, path, &mut fabric)?
        } else {
            None
        };
        // The devices that own the far ends, read from their own placements.
        let mut known: BTreeSet<String> = view
            .devices
            .iter()
            .flat_map(|d| d.all_ports().map(|p| p.path.clone()))
            .collect();
        let mut part_paths: BTreeSet<_> = view.devices.iter().map(|d| d.path.clone()).collect();
        let mut transceiver_ids: BTreeSet<_> = fabric
            .transceivers
            .iter()
            .map(|optic| optic.id.clone())
            .collect();
        let mut read: BTreeSet<String> = BTreeSet::from([at.address.clone()]);
        let ends: Vec<String> = connectors
            .values()
            .filter_map(|c| c.bind_port.clone())
            .chain(
                connections
                    .iter()
                    .flat_map(|c| [c.src_path.clone(), c.dst_path.clone()]),
            )
            .collect();
        for port in ends {
            if known.contains(&port) {
                continue;
            }
            let Ok(there) = self.device_placement(&port) else {
                continue;
            };
            if !read.insert(there.address.clone()) {
                continue;
            }
            // The route tracer needs each peer's authored face-to-lane mapping.
            let other_fabric = self.parts_fabric(&there, true)?;
            fabric.switches.extend(
                other_fabric
                    .switches
                    .into_iter()
                    .chain(
                        other_fabric
                            .groups
                            .iter()
                            .flat_map(|group| group.switches.iter().cloned()),
                    )
                    .filter(|device| part_paths.insert(device.path.clone())),
            );
            fabric.computes.extend(
                other_fabric
                    .computes
                    .into_iter()
                    .chain(
                        other_fabric
                            .groups
                            .into_iter()
                            .flat_map(|group| group.computes),
                    )
                    .filter(|device| part_paths.insert(device.path.clone())),
            );
            fabric.transceivers.extend(
                other_fabric
                    .transceivers
                    .into_iter()
                    .filter(|optic| transceiver_ids.insert(optic.id.clone())),
            );
            let other = self.parts(&there, defaults)?;
            for device in other.devices {
                known.extend(device.all_ports().map(|p| p.path.clone()));
                if !view.devices.iter().any(|d| d.path == device.path) {
                    view.devices.push(device);
                }
            }
        }
        for def in panel_defs {
            if !fabric.panels.iter().any(|p| p.id == def.id) {
                fabric.panels.push(def);
            }
        }
        for panel in panel_views {
            if !view.panels.iter().any(|p| p.id == panel.id) {
                view.panels.push(panel);
            }
        }
        fabric.connectors = connectors.into_values().collect();
        fabric.connections = connections;
        fabric.cable_assemblies = assemblies;
        fabric.binary_cable_position_maps = position_maps.clone();
        view.binary_cable_position_maps = position_maps;
        // Only positions backed by a connector are listed on a panel.
        let faces: BTreeSet<String> = fabric
            .connectors
            .iter()
            .filter(|c| !matches!(c.id, ConnectorId::Direct(_)))
            .map(|c| c.id.to_string())
            .collect();
        for panel in &mut view.panels {
            if panel.port_indexing == fabric_model::materialized::PanelPortIndexing::Ordered {
                continue;
            }
            panel.ports_front = (0..panel.positions)
                .map(|i| format!("{}.p{i}.front", panel.id))
                .filter(|id| faces.contains(id))
                .collect();
            let back = panel.back_positions.unwrap_or(panel.positions);
            panel.ports_back = (0..back)
                .map(|i| format!("{}.p{i}.back", panel.id))
                .filter(|id| faces.contains(id))
                .collect();
        }
        let index = DiagnosticConnectorIndex::diagnose_fabric_using_current_process_defaults(
            Arc::new(fabric),
        )
        .with_context(|| format!("the connectors that reach {path}"))?;
        let context = DiagnosticRenderingContext::from_corresponding_inputs(index, Arc::new(view));
        Ok(Some(match nvlink_projection {
            Some(projection) => context.with_scoped_nvlink_projection(projection),
            None => context,
        }))
    }

    /// Bring in the authored incidence and the exact ownership records for one compute's
    /// NVLink ports. Logical rows can be declared by the rack holding both endpoints.
    fn include_nvlink_details(
        &self,
        at: &Placement,
        path: &str,
        fabric: &mut FabricDef,
    ) -> Result<Option<fabric_model::nvlink_projection::NvlinkProjection>> {
        let Some(compute) = fabric
            .computes
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| &group.computes))
            .find(|device| device.path == path)
        else {
            return Ok(None);
        };
        if compute.nvlink_ports.is_empty() {
            return Ok(None);
        }
        let ports: BTreeSet<_> = compute
            .nvlink_ports
            .iter()
            .map(|port| port.path.as_str())
            .collect();
        let links = self.logical_links_at(at)?;
        let mut peers = BTreeSet::new();
        let mut selected = Vec::new();
        for link in links.iter() {
            let from = link.from_port.as_cow();
            let to = link.to_port.as_cow();
            match (ports.contains(from.as_ref()), ports.contains(to.as_ref())) {
                (false, false) => continue,
                (false, true) => {
                    peers.insert(from.into_owned());
                }
                (true, false) => {
                    peers.insert(to.into_owned());
                }
                (true, true) => {}
            }
            selected.push(link.to_owned());
        }
        if selected.is_empty() {
            return Ok(None);
        }
        let topology = fabric
            .internal_topology
            .get_or_insert_with(Default::default);
        topology.logical_links = selected.into();
        let mut read = BTreeSet::from([at.address.clone()]);
        let mut placements = vec![at.clone()];
        let mut parts: BTreeSet<_> = fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| &group.switches))
            .map(|device| device.path.clone())
            .chain(
                fabric
                    .computes
                    .iter()
                    .chain(fabric.groups.iter().flat_map(|group| &group.computes))
                    .map(|device| device.path.clone()),
            )
            .collect();
        let mut hierarchy: BTreeSet<_> = fabric
            .graph_hierarchy
            .iter()
            .map(|node| node.path.clone())
            .collect();
        let mut topology_hierarchy: BTreeSet<_> = topology
            .hierarchy
            .iter()
            .map(|node| node.path.clone())
            .collect();
        let mut instances: BTreeSet<_> = topology
            .instances
            .iter()
            .map(|row| row.owner_path.clone())
            .collect();
        for peer in peers {
            let owner = self.device_placement(&peer)?;
            if !read.insert(owner.address.clone()) {
                continue;
            }
            let other = self.parts_fabric(&owner, true)?;
            placements.push(owner);
            fabric.graph_hierarchy.extend(
                other
                    .graph_hierarchy
                    .into_iter()
                    .filter(|node| hierarchy.insert(node.path.clone())),
            );
            fabric
                .auxiliary_switch_kinds
                .extend(other.auxiliary_switch_kinds);
            fabric.switches.extend(
                other
                    .switches
                    .into_iter()
                    .chain(
                        other
                            .groups
                            .iter()
                            .flat_map(|group| group.switches.iter().cloned()),
                    )
                    .filter(|device| parts.insert(device.path.clone())),
            );
            fabric.computes.extend(
                other
                    .computes
                    .into_iter()
                    .chain(other.groups.into_iter().flat_map(|group| group.computes))
                    .filter(|device| parts.insert(device.path.clone())),
            );
            if let Some(other) = other.internal_topology {
                topology.hierarchy.extend(
                    other
                        .hierarchy
                        .into_iter()
                        .filter(|node| topology_hierarchy.insert(node.path.clone())),
                );
                topology.instances.extend(
                    other
                        .instances
                        .into_iter()
                        .filter(|row| instances.insert(row.owner_path.clone())),
                );
            }
        }
        let mut forwarding = BTreeMap::new();
        for placement in &placements {
            for row in self.logical_forwarding_on_chain(placement)? {
                if !parts.contains(&row.owner_path) {
                    continue;
                }
                match forwarding.entry(row.owner_path.clone()) {
                    std::collections::btree_map::Entry::Vacant(slot) => {
                        slot.insert(row);
                    }
                    std::collections::btree_map::Entry::Occupied(slot) => {
                        // Paths to several included peers can share an ancestor.
                        anyhow::ensure!(
                            *slot.get() == row,
                            "inconsistent logical forwarding owner {}",
                            row.owner_path
                        );
                    }
                }
            }
        }
        topology.device_forwarding = forwarding.into_values().collect();
        fabric
            .nvlink_projection_detached()
            .map(Some)
            .map_err(anyhow::Error::msg)
    }

    /// The definition and the materialized record of the panel `panel`, from its own placement.
    fn panel_of(
        &self,
        panel: &str,
        defaults: MaterializeDefaults,
    ) -> Result<(fabric_model::PatchPanelDef, MvPatchPanel)> {
        let at = self.device_placement(panel)?;
        let fabric = self.parts_fabric(&at, true)?;
        let def = fabric
            .panels
            .iter()
            .find(|p| p.id == panel)
            .cloned()
            .with_context(|| format!("panel {panel} is in no placement of the model"))?;
        let view = self.parts(&at, defaults)?;
        let mv = view
            .panels
            .into_iter()
            .find(|p| p.id == panel)
            .with_context(|| format!("panel {panel} has no record"))?;
        Ok((def, mv))
    }

    pub fn switch_detail_at(
        &self,
        path: &str,
        defaults: MaterializeDefaults,
    ) -> Result<Option<SwitchDetailResponse>> {
        match self.device_context(path, DeviceKind::Switch, defaults)? {
            Some(context) => diagnose_switch_detail(path, &context),
            None => Ok(None),
        }
    }

    pub fn compute_detail_at(
        &self,
        path: &str,
        defaults: MaterializeDefaults,
    ) -> Result<Option<ComputeDetailResponse>> {
        match self.device_context(path, DeviceKind::Compute, defaults)? {
            Some(context) => diagnose_compute_detail(path, &context),
            None => Ok(None),
        }
    }

    pub fn panel_detail_at(
        &self,
        path: &str,
        defaults: MaterializeDefaults,
    ) -> Result<Option<PanelDetailResponse>> {
        match self.device_context(path, DeviceKind::Panel, defaults)? {
            Some(context) => diagnose_panel_detail(path, &context),
            None => Ok(None),
        }
    }
}
