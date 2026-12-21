//! The internal topology as rows of the one graph (RT-ARCH-799, slice G2a).
//!
//! `FabricDef` keeps its computes, switches, panels and connections. Internal
//! topology (boards, packages, dies and the links between what they carry) is
//! lowered into the same GraphIR, by the rules below, from the persisted model
//! alone. Nothing here is a second fact table: the rows are a pure function of
//! `FabricDef`, so the engine's lowering, the exact cardinality, the C1/C2
//! invariants and the trust re-derivation all read this one definition.
//!
//! - **Hierarchy.** Every component of an instance that has terminals, or
//!   carries one that does, is a hierarchy node named after its component kind
//!   (`board`, `cpu_package`, `die`, `component`, ...), parented by its
//!   `parent_component` chain and ending at the node of its owner. A component
//!   whose path is already a node (a computer or switch the owner carries, an
//!   NVLink chip) keeps that node. An owner that is no node at all is the top of
//!   its own instance: the component with the reserved id [`ROOT_ID`] stands for
//!   the owner itself and becomes the root node, so a design whose top is a
//!   board or a package needs no synthetic container.
//! - **Vertices.** Every terminal that a [`TopologyLink`] ends, or that a
//!   [`FabricBinding`] ties to a fabric port, is a graph vertex. A terminal bound
//!   to a fabric port is that port's existing vertex, and an end on a computer
//!   or switch the owner carries is that device's fabric port. Any other
//!   terminal is a new `terminal` vertex owned by its component's node (an
//!   `endpoint_terminal` when a reachability domain names it). A
//!   `net` component (an internal link or shared bus) additionally owns one
//!   `net` hub vertex that its terminals forward to.
//! - **Edges.** Every link is an `InternalLink` edge owned by the instance's
//!   owner. A net component's terminals are joined to its hub by forwarding
//!   edges (the representation the graph already uses for a multi-terminal
//!   net, a switch crossbar).
use crate::internal_topology::{
    ComponentKind, InternalTopologyInstance, TopologyComponent, TopologyEndpoint,
};
use crate::schema::NodeKind;
use crate::types::GraphHierarchyNodeDef;
use crate::FabricDef;
use std::collections::{HashMap, HashSet};

/// The id of the component that stands for an instance's owner itself, when the
/// owner is not a node of the physical hierarchy.
pub const ROOT_ID: &str = ".";
/// Vertex kind of a component terminal.
pub const TERMINAL_KIND: &str = "terminal";
/// Vertex kind of a component terminal that is a member of a reachability domain: the same
/// terminal, and a reachability endpoint (RT-ARCH-799).
pub const ENDPOINT_TERMINAL_KIND: &str = "endpoint_terminal";
/// Vertex kind of the hub a net component's terminals forward to.
pub const NET_KIND: &str = "net";
/// Suffix of a net component's hub vertex path.
pub const NET_SUFFIX: &str = "#net";

/// The path of the component `id` of an instance owned by `owner`: below the owner, or the
/// owner itself for the reserved root id.
pub fn component_path(owner: &str, id: &str) -> String {
    if id == ROOT_ID {
        owner.to_string()
    } else {
        format!("{owner}/{id}")
    }
}

/// The registry name of the hierarchy kind of a component node.
pub fn component_kind_name(kind: &ComponentKind) -> &'static str {
    use ComponentKind as K;
    match kind {
        K::Hdd => "hdd",
        K::StorageController => "storage_controller",
        K::PcieRootComplex => "pcie_root_complex",
        K::PcieBridge => "pcie_bridge",
        K::Cpu => "cpu",
        K::MemoryController => "memory_controller",
        K::Memory => "memory",
        K::Nic => "nic",
        K::Gpu => "gpu",
        K::Switch => "switch",
        K::Crossbar => "crossbar",
        K::NvSwitch => "nv_switch",
        K::Socket => "socket",
        K::CpuPackage => "cpu_package",
        K::Die => "die",
        K::Core => "core",
        K::MemoryModule => "memory_module",
        K::MemoryChip => "memory_chip",
        K::PcieSwitch => "pcie_switch",
        K::NicController => "nic_controller",
        K::StorageDevice => "storage_device",
        K::NetworkAsic => "network_asic",
        K::GpuPackage => "gpu_package",
        K::Board => "board",
        K::ConnectorCage => "connector_cage",
        K::Transceiver => "transceiver",
        K::Connector => "connector",
        K::InternalLink => "internal_link",
        K::SharedBus => "shared_bus",
        K::Component => "component",
        K::Computer => "computer",
    }
}

/// Whether a hierarchy kind name is that of a conductor (see [`TopologyComponent::is_conductor`]):
/// the one place a reader that has only a node's kind name learns that the node is a link or a bus.
pub fn is_conductor_kind_name(name: &str) -> bool {
    [ComponentKind::InternalLink, ComponentKind::SharedBus]
        .iter()
        .any(|kind| component_kind_name(kind) == name)
}

/// The registry name of the hierarchy kind of the node of `component`. A hierarchy kind carries
/// its capabilities by name, so a part that says it forwards (and may own a forwarding hub) is a
/// kind of its own, `forwarding_` and its component kind's name: a `component` that forwards and
/// one that does not cannot share the name `component`. A link or a bus owns a hub by being one.
pub fn node_kind_name(component: &TopologyComponent) -> &'static str {
    use ComponentKind as K;
    if component.is_conductor() || !component.joins_terminals() {
        return component_kind_name(&component.kind);
    }
    match component.kind {
        K::Hdd => "forwarding_hdd",
        K::StorageController => "forwarding_storage_controller",
        K::PcieRootComplex => "forwarding_pcie_root_complex",
        K::PcieBridge => "forwarding_pcie_bridge",
        K::Cpu => "forwarding_cpu",
        K::MemoryController => "forwarding_memory_controller",
        K::Memory => "forwarding_memory",
        K::Socket => "forwarding_socket",
        K::CpuPackage => "forwarding_cpu_package",
        K::Die => "forwarding_die",
        K::Core => "forwarding_core",
        K::MemoryModule => "forwarding_memory_module",
        K::MemoryChip => "forwarding_memory_chip",
        K::PcieSwitch => "forwarding_pcie_switch",
        K::NicController => "forwarding_nic_controller",
        K::StorageDevice => "forwarding_storage_device",
        K::NetworkAsic => "forwarding_network_asic",
        K::Board => "forwarding_board",
        K::ConnectorCage => "forwarding_connector_cage",
        K::Component => "forwarding_component",
        // The rest cannot state that they forward (`ComponentKind::may_forward`).
        _ => component_kind_name(&component.kind),
    }
}

/// How a hierarchy node of the lowered graph is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoweredKind {
    /// A row of the persisted physical hierarchy.
    Physical(NodeKind),
    /// A component of an internal topology. A component node always owns its
    /// terminals; a net component also owns its forwarding hub.
    Component {
        name: &'static str,
        forwarding_owner: bool,
    },
}

/// One node of the hierarchy the graph is lowered from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoweredNode {
    pub path: String,
    pub parent_path: Option<String>,
    pub kind: LoweredKind,
    pub logical_plane_ordinal: Option<u32>,
    pub sibling_order: u32,
    pub traversal_order: u32,
}

/// A hierarchy node an internal topology adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentNode {
    pub path: String,
    pub parent_path: Option<String>,
    pub name: &'static str,
    pub forwarding_owner: bool,
}

/// A vertex an internal topology adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentVertex {
    pub path: String,
    /// The component node that owns the vertex.
    pub parent_path: String,
    /// `net` (a forwarding hub) rather than `terminal`.
    pub hub: bool,
    /// A terminal that is a member of a reachability domain. It is the same vertex as any
    /// other terminal, and a reachability endpoint: what the domain names is what the graph
    /// calls an endpoint, whatever the part or the protocol.
    pub endpoint: bool,
}

/// An edge an internal topology adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentEdge {
    pub a: String,
    pub b: String,
    /// The hierarchy node that owns the relation.
    pub owner: String,
    /// The unique link identity; empty for a forwarding edge.
    pub identity: String,
}

/// Everything an internal topology adds to the graph of its `FabricDef`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InternalGraph {
    /// New hierarchy nodes, parent before child.
    pub nodes: Vec<ComponentNode>,
    pub vertices: Vec<ComponentVertex>,
    /// `InternalLink` edges.
    pub links: Vec<ComponentEdge>,
    /// Forwarding edges: `a` is a terminal, `b` its net's hub.
    pub spokes: Vec<ComponentEdge>,
}

impl InternalGraph {
    /// Exact number of vertices the graph gains.
    pub fn vertex_count(&self) -> u64 {
        self.vertices.len() as u64
    }

    /// Exact number of edges the graph gains.
    pub fn edge_count(&self) -> u64 {
        (self.links.len() + self.spokes.len()) as u64
    }

    /// The hierarchy the graph is lowered from: the persisted rows, and the
    /// component nodes below them in canonical pre-order. Without component
    /// nodes this is `base` unchanged.
    pub fn lowered_hierarchy(&self, base: &[GraphHierarchyNodeDef]) -> Vec<LoweredNode> {
        let mut rows: Vec<LoweredNode> = base
            .iter()
            .map(|node| LoweredNode {
                path: node.path.clone(),
                parent_path: node.parent_path.clone(),
                kind: LoweredKind::Physical(node.kind.clone()),
                logical_plane_ordinal: node.logical_plane_ordinal,
                sibling_order: node.sibling_order,
                traversal_order: node.traversal_order,
            })
            .collect();
        if self.nodes.is_empty() {
            return rows;
        }
        let mut next_sibling: HashMap<Option<&str>, u32> = HashMap::new();
        for node in base {
            let next = next_sibling.entry(node.parent_path.as_deref()).or_default();
            *next = (*next).max(node.sibling_order.saturating_add(1));
        }
        for node in &self.nodes {
            let next = next_sibling.entry(node.parent_path.as_deref()).or_default();
            let sibling_order = *next;
            *next += 1;
            rows.push(LoweredNode {
                path: node.path.clone(),
                parent_path: node.parent_path.clone(),
                kind: LoweredKind::Component {
                    name: node.name,
                    forwarding_owner: node.forwarding_owner,
                },
                logical_plane_ordinal: None,
                sibling_order,
                traversal_order: 0,
            });
        }
        let index: HashMap<&str, usize> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| (row.path.as_str(), i))
            .collect();
        let mut roots = Vec::new();
        let mut children = vec![Vec::new(); rows.len()];
        for (i, row) in rows.iter().enumerate() {
            match row.parent_path.as_deref().and_then(|p| index.get(p)) {
                Some(&parent) => children[parent].push(i),
                None => roots.push(i),
            }
        }
        roots.sort_by_key(|&i| rows[i].sibling_order);
        for siblings in &mut children {
            siblings.sort_by_key(|&i| rows[i].sibling_order);
        }
        let mut order = vec![0u32; rows.len()];
        let mut stack: Vec<usize> = roots.into_iter().rev().collect();
        let mut next = 0u32;
        while let Some(node) = stack.pop() {
            order[node] = next;
            next += 1;
            stack.extend(children[node].iter().rev().copied());
        }
        for (row, order) in rows.iter_mut().zip(order) {
            row.traversal_order = order;
        }
        rows.sort_by_key(|row| row.traversal_order);
        rows
    }
}

fn component_flags(name: &'static str, component: &TopologyComponent) -> bool {
    // `switch` is a built-in hierarchy kind and carries its canonical flags.
    component.joins_terminals() || name == "switch"
}

struct Bound<'a> {
    by_endpoint: HashMap<(&'a str, &'a str), &'a str>,
}

impl crate::internal_topology::InternalTopologyInstance {
    /// Whether the instance holds a composite switch's chips (RT-ARCH-1003): two or more
    /// forwarding network ASICs (an NVLink chip aside), one of them bound to a port of the owner.
    pub fn has_composite_chips(&self) -> bool {
        let chips = self.switch_chips();
        chips.len() >= 2
            && self
                .bindings
                .iter()
                .any(|binding| chips.contains(&binding.endpoint.component.as_str()))
    }

    /// The ids of the chips of a switch in this instance: network ASICs that forward, an NVLink chip
    /// aside (an NVLink switch's chips forward inside its device, which is one site).
    pub fn switch_chips(&self) -> Vec<&str> {
        self.topology
            .components
            .iter()
            .filter(|component| {
                component.kind == ComponentKind::NetworkAsic
                    && component.joins_terminals()
                    && !component.is_nvlink_chip()
            })
            .map(|component| component.id.as_str())
            .collect()
    }
}

impl FabricDef {
    /// The composite switches of this model (RT-ARCH-1003): switches that own an internal
    /// instance whose forwarding chips (network ASICs that join their terminals, an NVLink
    /// chip aside) are bound to the switch's own ports. The chips forward and the internal links
    /// between them join the ports, so such a switch has no crossbar of its own.
    pub fn composite_switches(&self) -> std::collections::BTreeSet<String> {
        let mut composites = std::collections::BTreeSet::new();
        let Some(view) = &self.internal_topology else {
            return composites;
        };
        for instance in &view.instances {
            let owner = instance.owner_path.as_str();
            let is_switch = self
                .switches
                .iter()
                .chain(self.groups.iter().flat_map(|group| &group.switches))
                .any(|switch| switch.path == owner);
            if !is_switch || composites.contains(owner) {
                continue;
            }
            let chip_bound = instance.has_composite_chips();
            if chip_bound {
                composites.insert(owner.to_string());
            }
        }
        composites
    }

    /// Lower this model's internal topology into rows of the one graph.
    pub fn internal_graph(&self) -> Result<InternalGraph, String> {
        let Some(view) = &self.internal_topology else {
            return Ok(InternalGraph::default());
        };
        let existing: HashSet<&str> = self
            .graph_hierarchy
            .iter()
            .map(|node| node.path.as_str())
            .collect();
        // The ports of the devices: a terminal of a device is the device's existing fabric
        // vertex when it is one of these, and a `terminal` vertex of its own when it is not.
        // Built on first use: most models never end an internal link on a device terminal.
        let device_ports: std::cell::OnceCell<HashSet<&str>> = std::cell::OnceCell::new();
        let is_device_port = |path: &str| -> bool {
            device_ports
                .get_or_init(|| {
                    self.computes
                        .iter()
                        .chain(self.groups.iter().flat_map(|group| &group.computes))
                        .flat_map(|compute| compute.ports.iter().chain(&compute.nvlink_ports))
                        .chain(
                            self.switches
                                .iter()
                                .chain(self.groups.iter().flat_map(|group| &group.switches))
                                .flat_map(|switch| switch.ports.iter()),
                        )
                        .map(|port| port.path.as_str())
                        .collect()
                })
                .contains(path)
        };
        // The terminals a reachability domain names are its endpoints.
        let members: HashSet<&str> = self
            .required_reachability_domains
            .values()
            .flatten()
            .map(String::as_str)
            .collect();
        InternalGraph::from_instances(&view.instances, &existing, is_device_port, |path| {
            members.contains(path)
        })
    }
}

impl InternalGraph {
    /// Emit the internal adjacency in the caller's canonical instance order. Device ports
    /// and physical nodes already emitted by the graph keep their identities.
    pub fn from_instances(
        instances: &[InternalTopologyInstance],
        existing: &HashSet<&str>,
        is_device_port: impl Fn(&str) -> bool,
        is_member: impl Fn(&str) -> bool,
    ) -> Result<Self, String> {
        let mut graph = Self::default();
        let mut vertex_paths = HashSet::new();
        for instance in instances {
            let owner = instance.owner_path.as_str();
            let topology = &*instance.topology;
            let by_id: HashMap<&str, &TopologyComponent> = topology
                .components
                .iter()
                .map(|component| (component.id.as_str(), component))
                .collect();
            let path_of = |id: &str| -> String { component_path(owner, id) };
            let bound = Bound {
                by_endpoint: instance
                    .bindings
                    .iter()
                    .filter_map(|binding| {
                        Some((
                            (
                                binding.endpoint.component.as_str(),
                                binding.endpoint.port.as_deref()?,
                            ),
                            binding.fabric_port_path.as_str(),
                        ))
                    })
                    .collect(),
            };

            // Nodes: every component with terminals, and its ancestors.
            let mut has_node: HashSet<&str> = HashSet::new();
            for component in &topology.components {
                if component.ports.is_empty() {
                    continue;
                }
                let mut at = Some(component.id.as_str());
                while let Some(id) = at {
                    if !has_node.insert(id) {
                        break;
                    }
                    at = by_id.get(id).and_then(|c| c.parent_component.as_deref());
                }
            }
            if !existing.contains(owner) {
                if !by_id.contains_key(ROOT_ID) {
                    return Err(format!(
                        "internal topology owner '{owner}' is neither a hierarchy node nor a root component"
                    ));
                }
                // Direct children implicitly belong to the internal owner.
                if !has_node.is_empty() {
                    has_node.insert(ROOT_ID);
                }
            }
            let depth = |id: &str| -> usize {
                let mut depth = 0;
                let mut at = by_id.get(id).and_then(|c| c.parent_component.as_deref());
                while let Some(parent) = at {
                    depth += 1;
                    at = by_id
                        .get(parent)
                        .and_then(|c| c.parent_component.as_deref());
                }
                depth
            };
            let mut ordered: Vec<&TopologyComponent> = topology
                .components
                .iter()
                .filter(|component| has_node.contains(component.id.as_str()))
                .collect();
            ordered.sort_by_key(|component| (component.id != ROOT_ID, depth(&component.id)));
            for component in &ordered {
                let path = path_of(&component.id);
                if existing.contains(path.as_str()) || component.kind.is_device() {
                    continue;
                }
                let parent_path = if component.id == ROOT_ID {
                    None
                } else {
                    let mut at = component.parent_component.as_deref();
                    let mut parent = None;
                    while let Some(id) = at {
                        if has_node.contains(id) {
                            parent = Some(path_of(id));
                            break;
                        }
                        at = by_id.get(id).and_then(|c| c.parent_component.as_deref());
                    }
                    Some(parent.unwrap_or_else(|| owner.to_string()))
                };
                let name = node_kind_name(component);
                graph.nodes.push(ComponentNode {
                    path,
                    parent_path,
                    name,
                    forwarding_owner: component_flags(name, component),
                });
            }

            // Vertices and edges.
            let mut net_terminals: HashMap<&str, Vec<(String, Option<String>)>> = HashMap::new();
            let mut vertex_of = |endpoint: &TopologyEndpoint,
                                 graph: &mut InternalGraph|
             -> Result<String, String> {
                let port = endpoint.port.as_deref().ok_or_else(|| {
                    format!(
                        "internal topology link end '{}' names no terminal",
                        endpoint.component
                    )
                })?;
                let component = by_id.get(endpoint.component.as_str()).ok_or_else(|| {
                    format!(
                        "internal topology unknown component '{}'",
                        endpoint.component
                    )
                })?;
                let (path, merged) = if let Some(fabric_port) =
                    bound.by_endpoint.get(&(endpoint.component.as_str(), port))
                {
                    ((*fabric_port).to_string(), true)
                } else {
                    let path = format!(
                        "{}/{}",
                        path_of(&endpoint.component),
                        crate::identifier_escape::escape(port)
                    );
                    if component.kind.is_device() && is_device_port(&path) {
                        (path, true)
                    } else {
                        if vertex_paths.insert(path.clone()) {
                            graph.vertices.push(ComponentVertex {
                                path: path.clone(),
                                parent_path: path_of(&endpoint.component),
                                hub: false,
                                endpoint: is_member(&path),
                            });
                        }
                        (path, false)
                    }
                };
                if component.joins_terminals() {
                    let terminals = net_terminals.entry(component.id.as_str()).or_default();
                    if !terminals.iter().any(|(existing, _)| *existing == path) {
                        terminals.push((path.clone(), merged.then(|| port.to_string())));
                    }
                }
                Ok(path)
            };
            for link in &topology.links {
                let a = vertex_of(&link.from, &mut graph)?;
                let b = vertex_of(&link.to, &mut graph)?;
                graph.links.push(ComponentEdge {
                    a,
                    b,
                    owner: owner.to_string(),
                    identity: format!("{owner}/{}", link.id),
                });
            }
            for binding in &instance.bindings {
                vertex_of(&binding.endpoint, &mut graph)?;
            }
            // A terminal that a fabric connection ends on is a vertex of its own.
            for endpoint in &instance.fabric_terminals {
                vertex_of(endpoint, &mut graph)?;
            }
            // A net's terminals forward to one hub.
            for component in &topology.components {
                let Some(terminals) = net_terminals.remove(component.id.as_str()) else {
                    continue;
                };
                if terminals.len() < 2 {
                    continue;
                }
                let net = path_of(&component.id);
                let hub = format!("{net}{NET_SUFFIX}");
                graph.vertices.push(ComponentVertex {
                    path: hub.clone(),
                    parent_path: net.clone(),
                    hub: true,
                    endpoint: false,
                });
                for (terminal, merged) in terminals {
                    match merged {
                        None => graph.spokes.push(ComponentEdge {
                            a: terminal,
                            b: hub.clone(),
                            owner: net.clone(),
                            identity: String::new(),
                        }),
                        // A terminal that is a fabric port is not owned by the net, so
                        // it joins the hub by a link of the instance's owner.
                        Some(port) => graph.links.push(ComponentEdge {
                            identity: format!(
                                "{owner}/{}/net/{}",
                                component.id,
                                crate::identifier_escape::escape(&port)
                            ),
                            a: terminal,
                            b: hub.clone(),
                            owner: owner.to_string(),
                        }),
                    }
                }
            }
        }
        Ok(graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_kind_names_are_the_serialized_names() {
        for kind in [
            ComponentKind::Hdd,
            ComponentKind::NvSwitch,
            ComponentKind::CpuPackage,
            ComponentKind::SharedBus,
            ComponentKind::Computer,
            ComponentKind::Component,
        ] {
            let serialized = serde_json::to_value(&kind).unwrap();
            assert_eq!(serialized.as_str(), Some(component_kind_name(&kind)));
        }
    }

    #[test]
    fn standalone_board_owners_enclose_their_implicit_children() {
        use crate::internal_topology::InternalTopologyView;
        use serde_json::json;

        let mut fabric = FabricDef::new("two rails");
        let owner = |path, topology| {
            serde_json::from_value(json!({
                "owner_path": path,
                "template": path,
                "topology": topology,
            }))
            .unwrap()
        };
        let rail = json!({
            "components": [
                {"id": "part", "kind": "component", "parent_component": "package", "ports": ["p"]},
                {"id": "source", "kind": "component", "ports": ["p"]},
                {"id": "package", "kind": "cpu_package"},
                {"id": ".", "kind": "board"},
            ],
            "links": [{
                "id": "rail",
                "from": {"component": "source", "port": "p"},
                "to": {"component": "part", "port": "p"},
                "medium": "power",
            }],
        });
        fabric.internal_topology = Some(InternalTopologyView {
            instances: vec![
                owner("b1", rail.clone()),
                owner("b2", rail),
                owner(
                    "empty",
                    json!({"components": [{"id": ".", "kind": "board"}], "links": []}),
                ),
            ],
            ..Default::default()
        });
        let actual = fabric.internal_graph().unwrap();
        let mut expected = Vec::new();
        for path in ["b1", "b2"] {
            expected.extend([
                (path.to_owned(), None),
                (format!("{path}/source"), Some(path.to_owned())),
                (format!("{path}/package"), Some(path.to_owned())),
                (format!("{path}/part"), Some(format!("{path}/package"))),
            ]);
        }
        assert_eq!(
            actual
                .nodes
                .iter()
                .map(|n| (n.path.clone(), n.parent_path.clone()))
                .collect::<Vec<_>>(),
            expected,
        );
        assert_eq!(
            actual
                .nodes
                .iter()
                .filter(|node| node.name == "board")
                .count(),
            2
        );
        assert_eq!(actual.vertex_count(), 4);
        assert_eq!(actual.edge_count(), 2);
        assert_eq!(
            actual
                .links
                .iter()
                .map(|link| link.owner.as_str())
                .collect::<Vec<_>>(),
            ["b1", "b2"],
        );
    }

    #[test]
    fn a_model_without_internal_topology_adds_nothing() {
        let fabric = FabricDef::new("empty");
        let graph = fabric.internal_graph().unwrap();
        assert_eq!(graph, InternalGraph::default());
        assert!(graph.lowered_hierarchy(&[]).is_empty());
    }
}
