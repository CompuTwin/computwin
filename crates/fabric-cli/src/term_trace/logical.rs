//! The unique route through a projected NVLink chip star.
use super::{resolve_port, LocalGraphs, PortAddr};
use fabric_engine::model_store::StoredModel;
use fabric_engine::term_graph::local_graph::{PhysicalKind, PortNode, VClass};
use fabric_engine::term_graph::physical_hops::{Distances, Terminal};
use fabric_model::internal_topology::{
    ComponentKind, InternalTopologyInstance, LogicalInternalLink, PortForwarding,
};
use fabric_model::normalized::{absolutize_str, Model, RowKey, Table, TermKey};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct LogicalTraceHop {
    pub from: String,
    pub to: String,
    pub owner: String,
    pub link: Option<String>,
}

impl LogicalTraceHop {
    pub(crate) fn relation_label(&self) -> String {
        match &self.link {
            Some(link) => format!("internal-link owner={} link={link}", self.owner),
            None => format!("internal-forwarding owner={}", self.owner),
        }
    }
}

pub(crate) struct NvlinkTrace {
    pub hops: Vec<LogicalTraceHop>,
    pub unranked_owner: Option<String>,
    interior: Vec<Terminal>,
}

impl NvlinkTrace {
    /// The caller already checks both endpoints. Check each interior
    /// switch port and the crossbar if the route continues past it.
    pub(crate) fn survives_conductor_cut(
        &self,
        graphs: &LocalGraphs,
        failed: &BTreeSet<Terminal>,
    ) -> bool {
        if failed.is_empty() {
            return true;
        }
        let topology = Distances::new(graphs);
        self.interior
            .iter()
            .all(|vertex| topology.equivalents(vertex).is_disjoint(failed))
    }
}

struct Spoke {
    id: String,
    owner: String,
    peer: String,
}

struct SelectedPort {
    switch: String,
    switch_at: PortAddr,
    endpoint: String,
    spoke: Option<Spoke>,
}

enum StarEndpoint {
    Port(SelectedPort),
    Hub,
}

fn address(at: &PortAddr) -> Terminal {
    Terminal {
        path: at.path.clone(),
        vertex: at.vertex,
    }
}

fn kind(graphs: &LocalGraphs, at: &PortAddr) -> PortNode {
    graphs.info[at.term][at.vertex as usize].node
}

fn records(model: &Model, term: TermKey, table: Table) -> impl Iterator<Item = &serde_json::Value> {
    let first = RowKey {
        term,
        table,
        key: String::new(),
    };
    model
        .rows
        .range(first..)
        .take_while(move |(key, _)| key.term == term && key.table == table)
        .map(|(_, value)| value)
}

fn stored_term(graphs: &LocalGraphs, term: usize) -> Option<TermKey> {
    let (&key, _) = graphs.ids.iter().find(|(_, &id)| id == term)?;
    Some(TermKey(u32::try_from(key).ok()?))
}

/// Select the one authored incidence of this port across its enclosing scopes.
fn spoke_of(
    graphs: &LocalGraphs,
    topology: &Distances<'_>,
    model: &Model,
    at: &PortAddr,
    name: &str,
) -> Option<Option<Spoke>> {
    let mut found = None;
    for depth in 0..=at.path.len() {
        let scope = &at.path[..depth];
        let placement = graphs.name_of(scope);
        let term = stored_term(graphs, topology.term_at(scope))?;
        if records(model, term, Table::TopoDeviceForwarding)
            .next()
            .is_some()
        {
            return None;
        }
        for row in records(model, term, Table::TopoLogicalLinks) {
            let from = absolutize_str(row["from_port"].as_str()?, &placement);
            let to = absolutize_str(row["to_port"].as_str()?, &placement);
            let peer = match (from == name, to == name) {
                (true, false) => to,
                (false, true) => from,
                (false, false) => continue,
                (true, true) => return None,
            };
            let link: LogicalInternalLink = serde_json::from_value(row.clone()).ok()?;
            let owner = absolutize_str(&link.owner_path, &placement);
            let id = absolutize_str(&link.id, &placement);
            if found.is_some()
                || link.mode.protocol != "nvlink"
                || owner.is_empty()
                || [name, &peer, &id].into_iter().any(|path| {
                    path.strip_prefix(&owner)
                        .is_none_or(|tail| !tail.starts_with('/') || tail.len() == 1)
                })
            {
                return None;
            }
            found = Some(Spoke { owner, id, peer });
        }
    }
    Some(found)
}

fn unique_owned_port(graphs: &LocalGraphs, topology: &Distances<'_>, at: &PortAddr) -> bool {
    let terminal = address(at);
    topology
        .equivalents(&terminal)
        .iter()
        .filter(|alias| alias.vertex < graphs.own_vertices[topology.term_at(&alias.path)])
        .count()
        == 1
}

fn binding_owner(
    graphs: &LocalGraphs,
    model: &Model,
    at: &PortAddr,
    name: &str,
) -> Option<(String, ComponentKind, Option<PortForwarding>)> {
    let term = stored_term(graphs, at.term)?;
    let mut instances = records(model, term, Table::TopoInstances);
    let instance: InternalTopologyInstance =
        serde_json::from_value(instances.next()?.clone()).ok()?;
    let placement = graphs.name_of(&at.path);
    if instances.next().is_some()
        || !instance.topology.links.is_empty()
        || !instance.fabric_terminals.is_empty()
        || absolutize_str(&instance.owner_path, &placement) != placement
    {
        return None;
    }
    let mut bindings = instance
        .bindings
        .iter()
        .filter(|binding| absolutize_str(&binding.fabric_port_path, &placement) == name);
    let binding = bindings.next()?;
    if bindings.next().is_some()
        || instance
            .bindings
            .iter()
            .filter(|other| other.endpoint == binding.endpoint)
            .count()
            != 1
    {
        return None;
    }
    let mut components = instance
        .topology
        .components
        .iter()
        .filter(|component| component.id == binding.endpoint.component);
    let component = components.next()?;
    let modes = component.port_modes.get(binding.endpoint.port.as_ref()?)?;
    (components.next().is_none()
        && !modes.is_empty()
        && modes.iter().all(|mode| mode.protocol == "nvlink"))
    .then(|| {
        (
            fabric_model::internal_graph::component_path(&placement, &component.id),
            component.kind.clone(),
            component.forwarding,
        )
    })
}

fn gpu_leaf(
    graphs: &LocalGraphs,
    topology: &Distances<'_>,
    model: &Model,
    at: &PortAddr,
    name: &str,
) -> bool {
    kind(graphs, at) == PortNode::NvlinkPort
        && unique_owned_port(graphs, topology, at)
        && topology
            .complete_incidents(&address(at))
            .is_some_and(|edges| edges.is_empty())
        && binding_owner(graphs, model, at, name).is_some_and(|(_, kind, forwarding)| {
            kind == ComponentKind::GpuPackage && forwarding.is_none()
        })
}

/// The switch port is a chip-star leaf. Its optional logical neighbor is an
/// attached GPU port that can only lead back to this same switch port.
fn selected_port(
    graphs: &LocalGraphs,
    topology: &Distances<'_>,
    model: &Model,
    at: &PortAddr,
    name: &str,
) -> Option<SelectedPort> {
    let spoke = spoke_of(graphs, topology, model, at, name)?;
    let (switch, switch_at, entrance) = match kind(graphs, at) {
        PortNode::NvlinkPort => {
            if !gpu_leaf(graphs, topology, model, at, name) {
                return None;
            }
            let entrance = spoke?;
            let switch_at = resolve_port(graphs, &entrance.peer).ok()?;
            if kind(graphs, &switch_at) != PortNode::NvSwitchPort
                || !unique_owned_port(graphs, topology, &switch_at)
                || spoke_of(graphs, topology, model, &switch_at, &entrance.peer)?
                    .is_none_or(|back| back.peer != name || back.id != entrance.id)
            {
                return None;
            }
            (entrance.peer.clone(), switch_at, Some(entrance))
        }
        PortNode::NvSwitchPort => {
            if !unique_owned_port(graphs, topology, at) {
                return None;
            }
            if let Some(spoke) = spoke {
                let gpu = resolve_port(graphs, &spoke.peer).ok()?;
                if !gpu_leaf(graphs, topology, model, &gpu, &spoke.peer)
                    || spoke_of(graphs, topology, model, &gpu, &spoke.peer)?
                        .is_none_or(|back| back.peer != name || back.id != spoke.id)
                {
                    return None;
                }
            }
            (name.to_owned(), at.clone(), None)
        }
        PortNode::Plain => return None,
    };
    Some(SelectedPort {
        switch,
        switch_at,
        endpoint: name.to_owned(),
        spoke: entrance,
    })
}

/// The held binding identifies the ASIC that forwards a selected port.
fn forwarding_owner(graphs: &LocalGraphs, model: &Model, port: &SelectedPort) -> Option<String> {
    let (owner, kind, forwarding) = binding_owner(graphs, model, &port.switch_at, &port.switch)?;
    (kind == ComponentKind::NetworkAsic && forwarding == Some(PortForwarding::AllPorts))
        .then_some(owner)
}

/// Flat ranking follows hierarchy node kinds. A normalized switch record can
/// also describe an NVSwitch, whose hierarchy kind does not supply a tier.
fn unranked_nvlink_owner(
    graphs: &LocalGraphs,
    topology: &Distances<'_>,
    model: &Model,
    bar: &Terminal,
    owner: &str,
) -> Option<()> {
    let mut ancestors = BTreeMap::new();
    for depth in 0..=bar.path.len() {
        let path = &bar.path[..depth];
        let scope = graphs.name_of(path);
        let term = stored_term(graphs, topology.term_at(path))?;
        for table in [Table::GraphHierarchy, Table::TopoHierarchy] {
            for row in records(model, term, table) {
                let path = absolutize_str(row["path"].as_str()?, &scope);
                let contains = owner == path
                    || owner
                        .strip_prefix(&path)
                        .is_some_and(|tail| tail.starts_with('/'));
                if !contains {
                    continue;
                }
                let kind = row["kind"].as_str()?;
                let parent = match &row["parent_path"] {
                    serde_json::Value::Null => None,
                    value => Some(absolutize_str(value.as_str()?, &scope)),
                };
                let identity = (kind, parent);
                if ancestors.get(&path).is_some_and(|prior| prior != &identity) {
                    return None;
                }
                ancestors.insert(path, identity);
            }
        }
    }
    if ancestors.get(owner)?.0 != "nv_switch" {
        return None;
    }
    let mut path = owner;
    loop {
        let (kind, parent) = ancestors.get(path)?;
        if *kind == "switch" {
            return None;
        }
        let Some(parent) = parent else {
            return Some(());
        };
        if !path
            .strip_prefix(parent)
            .is_some_and(|tail| tail.starts_with('/'))
        {
            return None;
        }
        path = parent;
    }
}

pub(crate) fn nvlink_switch_path(
    graphs: &LocalGraphs,
    stored: &StoredModel,
    ends: [&PortAddr; 2],
    names: [&str; 2],
) -> Option<NvlinkTrace> {
    let nodes = ends.map(|at| &graphs.info[at.term][at.vertex as usize]);
    if nodes.iter().all(|info| info.node == PortNode::Plain)
        || nodes.iter().any(|info| {
            info.node == PortNode::Plain && info.physical_kind != PhysicalKind::Crossbar
        })
    {
        return None;
    }
    let model = &stored.model;
    let affects = |table| {
        matches!(
            table,
            Table::TopoLogicalLinks | Table::TopoInstances | Table::TopoDeviceForwarding
        )
    };
    if model.context_overrides.iter().any(|row| affects(row.table))
        || model
            .placement_overrides
            .iter()
            .any(|row| affects(row.table))
        || (stored.graph.row_count("tg_chain") == 0
            && model.rows.keys().any(|key| key.table == Table::Cables))
    {
        return None;
    }
    let topology = Distances::new(graphs);
    let select = |idx: usize| {
        if nodes[idx].node == PortNode::Plain {
            Some(StarEndpoint::Hub)
        } else {
            selected_port(graphs, &topology, model, ends[idx], names[idx]).map(StarEndpoint::Port)
        }
    };
    let source = select(0)?;
    let target = select(1)?;
    let owner = match (&source, &target) {
        (StarEndpoint::Port(a), StarEndpoint::Port(b)) => {
            if a.switch_at.path != b.switch_at.path || a.switch == b.switch {
                return None;
            }
            let owner = forwarding_owner(graphs, model, a)?;
            if forwarding_owner(graphs, model, b)? != owner {
                return None;
            }
            owner
        }
        (StarEndpoint::Port(port), StarEndpoint::Hub)
        | (StarEndpoint::Hub, StarEndpoint::Port(port)) => forwarding_owner(graphs, model, port)?,
        (StarEndpoint::Hub, StarEndpoint::Hub) => return None,
    };
    let chip = graphs.resolve_scope(&owner).ok()?;
    let mut bars = (0..graphs.own_vertices[chip.term]).filter(|&vertex| {
        graphs.info[chip.term][vertex as usize].physical_kind == PhysicalKind::Crossbar
    });
    let bar = Terminal {
        path: chip.path,
        vertex: bars.next()?,
    };
    if bars.next().is_some() {
        return None;
    }
    let crossbar = format!("{owner}#crossbar");
    let mut interior = Vec::with_capacity(3);
    if matches!(&source, StarEndpoint::Port(_)) && matches!(&target, StarEndpoint::Port(_)) {
        interior.push(bar.clone());
    }
    let mut to_hub = |endpoint, at: &PortAddr, name: &str| {
        let StarEndpoint::Port(port) = endpoint else {
            return (name == crossbar
                && address(at) == bar
                && unique_owned_port(graphs, &topology, at))
            .then(Vec::new);
        };
        // The only physical edge from a selected port is its actual
        // projected forwarding spoke. It must lead to this exact hub.
        let terminal = address(&port.switch_at);
        let incident = topology.complete_incidents(&terminal)?;
        let [edge] = incident.as_slice() else {
            return None;
        };
        if edge.terminal != bar || graphs.is_cable(topology.term_at(&edge.owner), edge.edge) {
            return None;
        }
        let mut hops = Vec::new();
        if let Some(spoke) = port.spoke {
            interior.push(terminal);
            hops.push(LogicalTraceHop {
                from: port.endpoint,
                to: port.switch.clone(),
                owner: spoke.owner,
                link: Some(spoke.id),
            });
        }
        hops.push(LogicalTraceHop {
            from: port.switch,
            to: crossbar.clone(),
            owner: owner.to_string(),
            link: None,
        });
        Some(hops)
    };
    let mut hops = to_hub(source, ends[0], names[0])?;
    hops.extend(
        to_hub(target, ends[1], names[1])?
            .into_iter()
            .rev()
            .map(|hop| LogicalTraceHop {
                from: hop.to,
                to: hop.from,
                ..hop
            }),
    );
    let info = &graphs.info[chip.term][bar.vertex as usize];
    let changes_tier = |table| {
        matches!(
            table,
            Table::TopoHierarchy | Table::GraphHierarchy | Table::Switches
        )
    };
    let unranked_owner = (info.tier.is_none()
        && !matches!(info.class, VClass::Endpoint | VClass::Passive)
        && !model
            .context_overrides
            .iter()
            .any(|row| changes_tier(row.table))
        && !model
            .placement_overrides
            .iter()
            .any(|row| changes_tier(row.table))
        && unranked_nvlink_owner(graphs, &topology, model, &bar, &owner).is_some())
    .then_some(owner);
    Some(NvlinkTrace {
        hops,
        unranked_owner,
        interior,
    })
}
