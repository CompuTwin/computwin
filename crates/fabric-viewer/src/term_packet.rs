//! Packet execution reads immutable normalized placements and their closed routes.
use std::collections::{hash_map::Entry, BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use anyhow::{ensure, Context, Result};
use fabric_engine::build::domains::{domain_members_page, DomainListing};
use fabric_engine::graph_lowering::{
    connection_failure_domain_id, graph_hierarchy_kind, graph_switch_tier_role,
    projected_node_type, switch_node_type,
};
use fabric_graph::{
    CableId, GraphError, HierarchyKind, HierarchyNodeId, NodeType, SwitchTierRef, Tier,
};
use fabric_model::normalized::Table;
use fabric_model::schema::NodeKind;
use fabric_model::{GraphHierarchyIndex, GraphHierarchyNodeDef, SwitchTierDef};
use fabric_sim::stats::AggregationError;
use fabric_sim::topology::{
    PacketOwner, PacketPlacement, PacketScope, PacketTopology, PacketVertex,
};

use crate::term::TermModel;

mod directory;
mod logical;
mod query;
use logical::LogicalWires;

/// The dense port indices and adjacency actually required by the simulator. No geometry or
/// expanded design is retained, and opening the viewer does not build this index.
pub(crate) struct TermPacketTopology {
    vertices: Vec<Vertex>,
    by_path: HashMap<Arc<str>, u32>,
    placements: Vec<String>,
    adjacency: Vec<Vec<Neighbor>>,
    tiers: Vec<SwitchTierDef>,
    domains: Vec<Vec<u32>>,
    domain_of: Vec<Option<u32>>,
    global_members: Vec<u32>,
}

struct Vertex {
    path: Arc<str>,
    kind: NodeType,
    owner: HierarchyKind,
    tier: Option<u32>,
    placement: u32,
    placement_kind: HierarchyKind,
}

struct Neighbor {
    vertex: u32,
    edge: u32,
    cable: Option<CableId>,
}

struct Device {
    path: String,
    switch: bool,
    ports: Vec<Port>,
    tier: Option<u32>,
    group: Option<Tier>,
    crossbar: bool,
}

struct Port {
    path: String,
    kind: NodeType,
    owner: Option<String>,
}

struct Owner {
    kind: HierarchyKind,
    tier: Option<u32>,
    placement: u32,
    placement_kind: HierarchyKind,
}

fn packet_devices(
    parts: &mut fabric_model::FabricDef,
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
    tiers: &[SwitchTierDef],
    devices: &mut Vec<Device>,
) {
    let port = |path: String, kind| {
        if let Some(owner) = projection.ports.get(&path) {
            Port {
                path,
                kind: projected_node_type(&owner.kind),
                owner: Some(owner.path.clone()),
            }
        } else {
            Port {
                path,
                kind,
                owner: None,
            }
        }
    };
    for switch in std::mem::take(&mut parts.switches) {
        let aux = parts.auxiliary_switch_kinds.get(&switch.path);
        let tier = (aux.is_none())
            .then(|| tiers.iter().position(|tier| tier.name == switch.tier))
            .flatten();
        let kind = switch_node_type(tier.map(|index| tiers[index].role), aux);
        devices.push(Device {
            crossbar: switch.ports.len() >= 2
                && !projection.envelopes.contains(&switch.path)
                && !projection.composites.contains(&switch.path),
            path: switch.path,
            switch: true,
            group: kind.tier(),
            ports: switch
                .ports
                .into_iter()
                .map(|p| port(p.path, kind))
                .collect(),
            tier: tier.map(|ordinal| ordinal as u32),
        });
    }
    for compute in std::mem::take(&mut parts.computes) {
        let crossbar = compute.num_nvlink_ports > 0
            && compute.ports.len() + compute.nvlink_ports.len() >= 2
            && !projection.envelopes.contains(&compute.path);
        devices.push(Device {
            group: (!compute.ports.is_empty()).then_some(Tier::Compute),
            path: compute.path,
            switch: false,
            ports: compute
                .ports
                .into_iter()
                .map(|p| port(p.path, NodeType::ComputeNic))
                .chain(
                    compute
                        .nvlink_ports
                        .into_iter()
                        .map(|p| port(p.path, NodeType::GenericPort)),
                )
                .collect(),
            tier: None,
            crossbar,
        });
    }
}

impl TermModel {
    /// Read exactly the topology needed by a checked local packet flow.
    pub(crate) fn packet_topology_for_flow(self: &Arc<Self>) -> Result<Arc<dyn PacketTopology>> {
        match query::QueryPacketTopology::read(Arc::clone(self)) {
            Ok(Some(query)) => Ok(Arc::new(query)),
            Ok(None) | Err(_) => self.packet_topology(),
        }
    }

    /// Read the topology used by packet simulation from this admitted model.
    pub fn packet_topology(&self) -> Result<Arc<dyn PacketTopology>> {
        Ok(Arc::new(TermPacketTopology::read(self)?))
    }
}

impl TermPacketTopology {
    pub(crate) fn read(model: &TermModel) -> Result<Self> {
        let records = model.scoped()?;
        let source = records.model();
        ensure!(
            !source.present.contains(&Table::Connections),
            "packet simulation needs saved native physical routes"
        );
        let tiers: Vec<SwitchTierDef> = source
            .root_facts
            .get("switch_tiers")
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()?
            .unwrap_or_default();
        let mut topology = Self {
            vertices: Vec::new(),
            by_path: HashMap::new(),
            placements: Vec::new(),
            adjacency: Vec::new(),
            tiers,
            domains: Vec::new(),
            domain_of: Vec::new(),
            global_members: Vec::new(),
        };
        let mut hierarchy = BTreeMap::<String, GraphHierarchyNodeDef>::new();
        let mut scope_roles = BTreeMap::new();
        let mut devices = Vec::<Device>::new();
        let mut forwarding = BTreeMap::new();
        let mut logical = LogicalWires::default();
        let check_logical = source.present.contains(&Table::TopoLogicalLinks)
            || source.present.contains(&Table::TopoRequiredNvlinkPorts);
        let mut parts_reader = records.local_part_reader();
        let mut pending = vec![String::new()];
        while let Some(address) = pending.pop() {
            let at = records.placement(&address)?;
            pending.extend(records.children(&at).into_iter().rev().map(|child| {
                if address.is_empty() {
                    child.name
                } else {
                    format!("{address}/{}", child.name)
                }
            }));
            let saved_forwarding = if [
                Table::TopoDeviceForwarding,
                Table::TopoLogicalLinks,
                Table::TopoRequiredNvlinkPorts,
            ]
            .into_iter()
            .any(|table| records.has_disclosure_rows(at.term, table))
            {
                logical.hold_saved(&records, &at)?
            } else {
                Vec::new()
            };
            if ![
                Table::Switches,
                Table::Computes,
                Table::GraphHierarchy,
                Table::TopoInstances,
                Table::TopoDeviceForwarding,
            ]
            .into_iter()
            .any(|table| records.has_disclosure_rows(at.term, table))
            {
                continue;
            }
            let mut parts = parts_reader.read(&at)?;
            ensure!(
                parts.groups.is_empty(),
                "packet simulation needs saved device order"
            );
            if !saved_forwarding.is_empty() {
                parts
                    .internal_topology
                    .as_mut()
                    .context("saved forwarding has no topology")?
                    .device_forwarding = saved_forwarding;
            }
            let internal = parts.internal_graph().map_err(anyhow::Error::msg)?;
            ensure!(
                internal.vertices.is_empty()
                    && internal.links.is_empty()
                    && internal.spokes.is_empty(),
                "packet simulation needs saved incidence for internal topology terminals"
            );
            let projection = parts
                .nvlink_projection_detached()
                .map_err(anyhow::Error::msg)?;
            if check_logical {
                if let Some(view) = &parts.internal_topology {
                    logical.record_export_modes(view, &projection)?;
                }
            }
            packet_devices(&mut parts, &projection, &topology.tiers, &mut devices);
            for (owner, ports) in projection.forwarding {
                ensure!(
                    forwarding.insert(owner, ports).is_none(),
                    "duplicate saved packet forwarding owner"
                );
            }
            scope_roles.extend(parts.topology_scopes);
            for node in parts.graph_hierarchy {
                if let Some(known) = hierarchy.get(&node.path) {
                    ensure!(
                        known.kind == node.kind && known.parent_path == node.parent_path,
                        "conflicting saved hierarchy for '{}'",
                        node.path
                    );
                } else {
                    hierarchy.insert(node.path.clone(), node);
                }
            }
        }

        // Same source emission order as FlatVertexKey: switches, then computers, each in
        // authored text order. Untiered devices carry their preceding tier's rank.
        devices.sort_by(|a, b| (!a.switch, &a.path).cmp(&(!b.switch, &b.path)));
        let mut first_tiers = Vec::new();
        let mut rank = 0;
        let mut ranked = Vec::new();
        for device in devices {
            if let Some(tier) = device.group {
                rank = first_tiers
                    .iter()
                    .position(|seen| *seen == tier)
                    .unwrap_or_else(|| {
                        first_tiers.push(tier);
                        first_tiers.len() - 1
                    });
            }
            ranked.push((rank, device));
        }
        ranked.sort_by_key(|(rank, _)| *rank);

        let tiers_by_owner: HashMap<_, _> = ranked
            .iter()
            .filter_map(|(_, device)| Some((device.path.clone(), device.tier?)))
            .collect();
        let hierarchy: Vec<_> = hierarchy.into_values().collect();
        let hierarchy = GraphHierarchyIndex::build(&hierarchy).map_err(anyhow::Error::msg)?;
        let kind_of = |node: &GraphHierarchyNodeDef| {
            graph_hierarchy_kind(&node.kind, scope_roles.get(&node.path).copied())
                .with_context(|| format!("missing typed hierarchy role for '{}'", node.path))
        };
        // Intern the actual placement labels once. The internal ordinal does
        // not affect the public hierarchy ID or vertex order.
        let mut placement_ids = HashMap::new();
        let mut placements = Vec::new();
        let mut owner_at = |path: &str| {
            let node = hierarchy.node(path).map_err(anyhow::Error::msg)?;
            let placement = hierarchy
                .ancestor(path, NodeKind::Rack)
                .map_err(anyhow::Error::msg)?
                .unwrap_or(node);
            let tier = std::iter::once(node)
                .chain(hierarchy.ancestors(path).map_err(anyhow::Error::msg)?)
                .find_map(|row| tiers_by_owner.get(&row.path).copied());
            let id = match placement_ids.entry(placement.path.as_str()) {
                Entry::Occupied(slot) => *slot.get(),
                Entry::Vacant(slot) => {
                    let id =
                        u32::try_from(placements.len()).context("too many packet placements")?;
                    placements.push(placement.path.clone());
                    *slot.insert(id)
                }
            };
            Ok::<_, anyhow::Error>(Owner {
                kind: kind_of(node)?,
                tier,
                placement: id,
                placement_kind: kind_of(placement)?,
            })
        };
        let mut crossbars = Vec::new();
        for (_, device) in ranked {
            let owner = owner_at(&device.path)?;
            let first = u32::try_from(topology.vertices.len())?;
            for port in device.ports {
                if let Some(own) = port.owner.as_deref() {
                    topology.add_vertex(port.path, port.kind, &owner_at(own)?)?;
                } else {
                    topology.add_vertex(port.path, port.kind, &owner)?;
                }
            }
            if device.crossbar {
                let hub = topology.add_vertex(
                    format!("{}#crossbar", device.path),
                    NodeType::CrossbarPort,
                    &owner,
                )?;
                crossbars.push((first, hub));
            }
        }
        let mut projected_crossbars = Vec::new();
        for (name, ports) in forwarding {
            if ports.len() < 2 {
                continue;
            }
            let hub = topology.add_vertex(
                format!("{name}#crossbar"),
                NodeType::CrossbarPort,
                &owner_at(&name)?,
            )?;
            projected_crossbars.push((
                hub,
                ports
                    .into_iter()
                    .map(|p| topology.index(&p.path))
                    .collect::<Result<Vec<_>>>()?,
            ));
        }

        topology.placements = placements;
        let connections = records.terminal_connections(
            topology
                .vertices
                .iter()
                .filter(|vertex| vertex.kind != NodeType::CrossbarPort)
                .map(|vertex| vertex.path.as_ref()),
        )?;
        let mut edge = 0u32;
        let mut attached = HashSet::new();
        for route in connections {
            let a = topology.index(&route.src_path)?;
            let b = topology.index(&route.dst_path)?;
            if route.positions == 0 {
                continue;
            }
            attached.extend([a, b]);
            let cable = Some(connection_failure_domain_id(&route)?);
            for _ in 0..route.positions {
                topology.add_edge(a, b, cable, &mut edge)?;
            }
        }
        logical.append_to(&mut topology, &mut attached, &mut edge)?;
        for (first, hub) in crossbars {
            for port in first..hub {
                topology.add_edge(port, hub, None, &mut edge)?;
            }
        }
        for (hub, ports) in projected_crossbars {
            for port in ports {
                topology.add_edge(port, hub, None, &mut edge)?;
            }
        }
        for neighbors in &mut topology.adjacency {
            neighbors.sort_unstable_by_key(|neighbor| (neighbor.vertex, neighbor.edge));
        }
        topology.set_domains(source, &attached)?;
        Ok(topology)
    }

    fn index(&self, path: &str) -> Result<u32> {
        self.vertex_index(path)
            .with_context(|| format!("unknown packet terminal '{path}'"))
    }

    fn add_vertex(&mut self, path: String, kind: NodeType, owner: &Owner) -> Result<u32> {
        let index = u32::try_from(self.vertices.len())?;
        let path: Arc<str> = path.into();
        match self.by_path.entry(Arc::clone(&path)) {
            Entry::Occupied(_) => anyhow::bail!("duplicate packet vertex '{path}'"),
            Entry::Vacant(slot) => slot.insert(index),
        };
        self.vertices.push(Vertex {
            path,
            kind,
            owner: owner.kind,
            tier: owner.tier,
            placement: owner.placement,
            placement_kind: owner.placement_kind,
        });
        self.adjacency.push(Vec::new());
        Ok(index)
    }

    fn add_edge(&mut self, a: u32, b: u32, cable: Option<CableId>, edge: &mut u32) -> Result<()> {
        self.adjacency[a as usize].push(Neighbor {
            vertex: b,
            edge: *edge,
            cable,
        });
        self.adjacency[b as usize].push(Neighbor {
            vertex: a,
            edge: *edge,
            cable,
        });
        *edge = edge
            .checked_add(1)
            .context("packet topology edge index overflow")?;
        Ok(())
    }

    fn set_domains(
        &mut self,
        model: &fabric_model::normalized::Model,
        attached: &HashSet<u32>,
    ) -> Result<()> {
        let listing = DomainListing::for_report(model)?;
        let nics = self
            .vertices
            .iter()
            .enumerate()
            .filter(|(_, v)| v.kind == NodeType::ComputeNic)
            .map(|(index, _)| index as u32);
        let mut domains = Vec::new();
        if listing.count() > 0 {
            let mut cursor = None;
            loop {
                let page = listing.page(model, cursor, 64)?;
                let Some(last) = page.last() else {
                    break;
                };
                cursor = Some(last.position);
                for entry in page {
                    let (class, instance) = entry.position;
                    let members = domain_members_page(
                        model,
                        model,
                        class,
                        instance,
                        0,
                        usize::try_from(entry.members)?,
                    )?;
                    domains.push(
                        members
                            .iter()
                            .map(|name| self.index(name))
                            .collect::<Result<Vec<_>>>()?,
                    );
                }
            }
        } else {
            let (attached, isolated): (Vec<_>, Vec<_>) =
                nics.clone().partition(|nic| attached.contains(nic));
            if isolated.is_empty() {
                self.global_members = attached;
                return Ok(());
            }
            if !attached.is_empty() {
                domains.push(attached);
            }
            domains.extend(isolated.into_iter().map(|nic| vec![nic]));
        }
        let mut by_vertex = vec![None; self.vertices.len()];
        for (index, members) in domains.iter().enumerate() {
            ensure!(
                !members.is_empty(),
                "empty packet reachability domain {index}"
            );
            let index = u32::try_from(index)?;
            for &member in members {
                let kind = self.vertices[member as usize].kind;
                ensure!(
                    kind == NodeType::ComputeNic || kind.is_switch_port(),
                    "packet reachability domain {index} includes a non-endpoint terminal"
                );
                ensure!(
                    by_vertex[member as usize].replace(index).is_none(),
                    "packet terminal '{}' appears in multiple domains",
                    self.vertices[member as usize].path
                );
            }
        }
        ensure!(
            nics.clone().all(|nic| by_vertex[nic as usize].is_some()),
            "a packet NIC has no saved reachability domain"
        );
        self.domains = domains;
        self.domain_of = by_vertex;
        Ok(())
    }
}

impl PacketTopology for TermPacketTopology {
    fn checked_local_packet_queries(&self) -> bool {
        // Construction resolves every terminal and installs both incidences of
        // every physical, logical and forwarding edge before publishing this value.
        !self.vertices.is_empty()
    }

    fn num_vertices(&self) -> u64 {
        self.vertices.len() as u64
    }

    fn vertex(&self, index: u32) -> Option<PacketVertex<'_>> {
        let vertex = self.vertices.get(index as usize)?;
        Some(PacketVertex {
            path: &vertex.path,
            kind: vertex.kind,
        })
    }

    fn vertex_index(&self, path: &str) -> Option<u32> {
        self.by_path.get(path).copied()
    }

    fn visit_neighbors(
        &self,
        index: u32,
        visit: &mut dyn FnMut(u32, Option<CableId>, u32),
    ) -> fabric_sim::error::Result<()> {
        for neighbor in &self.adjacency[index as usize] {
            visit(neighbor.vertex, neighbor.cable, neighbor.edge);
        }
        Ok(())
    }

    fn tiers(&self) -> std::result::Result<Vec<SwitchTierRef<'_>>, GraphError> {
        Ok(self
            .tiers
            .iter()
            .enumerate()
            .map(|(ordinal, tier)| SwitchTierRef {
                ordinal: ordinal as u32,
                role: graph_switch_tier_role(tier.role),
                name: &tier.name,
            })
            .collect())
    }

    fn scope(&self) -> std::result::Result<PacketScope<'_>, GraphError> {
        Ok(if self.domains.is_empty() {
            PacketScope::Global {
                members: &self.global_members,
            }
        } else {
            PacketScope::Declared {
                members: &self.domains,
                by_vertex: &self.domain_of,
            }
        })
    }

    fn owner(&self, index: u32) -> std::result::Result<PacketOwner<'_>, AggregationError> {
        let vertex = self
            .vertices
            .get(index as usize)
            .ok_or(AggregationError::MissingVertex { vertex: index })?;
        let placement = &self.placements[vertex.placement as usize];
        Ok(PacketOwner {
            kind: vertex.owner,
            tier: vertex.tier,
            placement: PacketPlacement {
                id: HierarchyNodeId::from_stable_name(placement),
                kind: vertex.placement_kind,
                label: placement,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    use std::path::Path;

    #[test]
    fn packet_topology_shares_indexed_terminal_and_placement_labels() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/nvl72-two-racks/design.v");
        let archive = tempfile::tempdir().unwrap();
        physical::build_archive(&source, archive.path(), ConstraintMode::Strict, false).unwrap();
        let (_, db) = physical::open_archive(archive.path()).unwrap();
        let body = physical::load_primary(&db).unwrap();
        let model = TermModel::from_physical_records(body.into());
        let topology = TermPacketTopology::read(&model).unwrap();
        assert!(topology.num_vertices() > 10_000);

        let mut placements = HashMap::new();
        let mut terminal_bytes = 0usize;
        let mut concrete_placement_bytes = 0usize;
        for index in 0..topology.num_vertices() as u32 {
            let vertex = topology.vertex(index).unwrap();
            let (indexed, id) = topology.by_path.get_key_value(vertex.path).unwrap();
            assert_eq!(*id, index);
            assert!(
                std::ptr::eq(indexed.as_ptr(), vertex.path.as_ptr()),
                "terminal '{}' holds a second label in the path index",
                vertex.path
            );
            terminal_bytes += vertex.path.len();
            let owner = topology.owner(index).unwrap();
            let label = owner.placement.label;
            concrete_placement_bytes += label.len();
            let original = placements.entry(label).or_insert_with(|| label.as_ptr());
            assert!(
                std::ptr::eq(*original, label.as_ptr()),
                "placement '{label}' holds a separate label for each vertex"
            );
        }
        let unique_placement_bytes: usize = placements.keys().map(|label| label.len()).sum();
        assert!(unique_placement_bytes * 10 < concrete_placement_bytes);
        eprintln!(
            "packet labels: {} vertices, {terminal_bytes} terminal bytes, \
             {unique_placement_bytes} unique placement bytes vs {concrete_placement_bytes} copied",
            topology.num_vertices()
        );
    }
}
