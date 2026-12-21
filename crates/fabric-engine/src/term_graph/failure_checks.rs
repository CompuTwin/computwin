//! Independently checked switch-removal queries for ordinary packet fabrics.
//! The query contracts a switch's star to one node. It keeps NICs separate
//! from the forwarding topology, even if two NICs share one computer.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::{Context, Result};
use fabric_graph::{HierarchyKind, HierarchyNodeId};
use fabric_model::normalized::{Table, TermKey};
use fabric_model::schema::NodeKind;
use fabric_model::SwitchTierRole;
use fabric_verilog::specification::ComponentKind;

use super::connectivity::Dsu;
use super::local_graph::{
    rows_from_model, rows_with_logical_incidence, separated_saved_packet_incidence, LocalGraphs,
};
use crate::build::{
    domains::packet::PacketDomains,
    paths::{hold_switch_path_classes, DeviceSites},
    routes::{CableTypeRow, ModelSource},
    wiring::{render_chain, WireSource},
    LocalCell,
};
use crate::model_store::StoredModel;
use crate::scoped_records::ScopedRecords;

#[derive(Clone, Eq, PartialEq)]
struct Device {
    tier_ports: Option<usize>,
    pins: Vec<(u32, String)>,
}

/// The cable strand degree on every placement of each listed device pin.
type PinDegrees = BTreeMap<(TermKey, u32), u64>;

pub struct FailureCheck {
    pin_degrees: Option<PinDegrees>,
    stored: Arc<StoredModel>,
    domains: Option<PacketDomains>,
    devices: BTreeMap<TermKey, Device>,
    packet_only: bool,
    pub vertices: u64,
    pub edges: u64,
    pub switches: usize,
    pub nics: usize,
}

/// Domain ordinal and endpoints of an independently failed required pair.
type Pair = (u32, usize, usize);

pub struct SwitchFailure {
    pub owner: String,
    pub id: HierarchyNodeId,
    pub ports: usize,
    pub vertices: usize,
    pub pairs: Vec<Pair>,
}

pub struct RemovalResult {
    pub failed: usize,
    pub samples: Vec<SwitchFailure>,
}

struct Switch {
    vertices: usize,
    site: usize,
    owner: String,
    id: HierarchyNodeId,
    ports: usize,
}

struct Nic {
    site: usize,
    pin: u32,
    path: String,
    attachment: Option<Attachment>,
}

#[derive(Clone, Copy)]
enum Attachment {
    Switch(usize),
    DirectNic(usize),
}

#[derive(Default)]
struct MemberPaths {
    components: BTreeSet<usize>,
    direct_peers: BTreeSet<usize>,
}

impl Nic {
    fn owner(&self) -> &str {
        self.path.rsplit_once('/').expect("a NIC has an owner").0
    }
}

pub struct FailureQuotient {
    sites: usize,
    switches: Vec<Switch>,
    nics: Vec<Nic>,
    domains: Vec<(u32, Vec<usize>)>,
    edges: BTreeSet<(usize, usize)>,
}

impl FailureCheck {
    pub fn prepare(stored: Arc<StoredModel>) -> Result<Option<Self>> {
        let model = &stored.model;
        let packet_only = !model
            .rows
            .keys()
            .any(|key| key.table == Table::TopoLogicalLinks);
        if !model.placements.is_empty()
            || !model.variant_contexts.is_empty()
            || !model.context_overrides.is_empty()
            || !model.placement_overrides.is_empty()
            || model.terms.values().any(|term| term.variant_of.is_some())
            || model.root_facts.contains_key("internal_topology")
            || model
                .root_facts
                .get("groups")
                .is_some_and(|g| g.as_array().is_none_or(|g| !g.is_empty()))
            || model.rows.keys().any(|key| match key.table {
                Table::Connections | Table::Connectors => true,
                Table::TopoDeviceForwarding | Table::AuxiliarySwitchKinds => packet_only,
                Table::TopoFabricLinks | Table::TopoFabricServiceLinks => !packet_only,
                _ => false,
            })
        {
            return Ok(None);
        }

        let source = ModelSource::new(model, model);
        let records = ScopedRecords::new(Arc::clone(&stored))?;
        let mut parts = records.local_part_reader();
        let forwarding_owners: BTreeSet<_> = model
            .rows
            .keys()
            .filter(|key| key.table == Table::TopoDeviceForwarding)
            .map(|key| key.term)
            .collect();
        let owners: BTreeSet<_> = model
            .rows
            .keys()
            .filter_map(|key| {
                matches!(
                    key.table,
                    Table::Switches | Table::Computes | Table::TopoInstances
                )
                .then_some(key.term)
            })
            .collect();
        let mut devices = BTreeMap::new();
        let mut occurrences = BTreeMap::<_, u128>::new();
        let (mut vertices, mut edges, mut switches, mut nics) = (0u128, 0u128, 0u128, 0u128);
        for term in owners.union(&forwarding_owners).copied() {
            let copies = model.placement_counts[&term];
            if copies == 0 {
                continue;
            }
            let Some(prefix) = records.representative(term, 0) else {
                return Ok(None);
            };
            let at = records.placement(&prefix)?;
            let mut fabric = parts.read(&at)?;
            if forwarding_owners.contains(&term) {
                // The local part slice excludes incidence rows. Count forwarding on the
                // same typed NVSwitch envelopes as the full graph lowering would.
                let forwarding = records.local_device_forwarding_at(&at)?;
                if forwarding.iter().any(|row| {
                    fabric.auxiliary_switch_kinds.get(&row.owner_path) != Some(&NodeKind::NvSwitch)
                        || !fabric
                            .switches
                            .iter()
                            .any(|switch| switch.path == row.owner_path)
                }) {
                    return Ok(None);
                }
                fabric
                    .internal_topology
                    .get_or_insert_with(Default::default)
                    .device_forwarding = forwarding;
            }
            let projection = fabric
                .nvlink_projection_detached()
                .map_err(anyhow::Error::msg)?;
            let internal = fabric.internal_graph().map_err(anyhow::Error::msg)?;
            if !fabric.connections.is_empty()
                || !fabric.connectors.is_empty()
                || !projection.composites.is_empty()
                || (packet_only
                    && (!projection.ports.is_empty()
                        || !projection.forwarding.is_empty()
                        || !projection.envelopes.is_empty()))
                || (!packet_only
                    && (!internal.vertices.is_empty()
                        || !internal.links.is_empty()
                        || !internal.spokes.is_empty()
                        || projection
                            .ports
                            .values()
                            .any(|port| !matches!(port.kind, NodeKind::Gpu | NodeKind::NvSwitch))))
                || internal
                    .nodes
                    .iter()
                    .any(|node| HierarchyKind::from_name(node.name) == Some(HierarchyKind::Switch))
            {
                return Ok(None);
            }
            let local_computes: BTreeSet<&str> = fabric
                .computes
                .iter()
                .map(|compute| compute.path.as_str())
                .collect();
            if fabric.internal_topology.as_ref().is_some_and(|topology| {
                topology.instances.iter().any(|instance| {
                    !local_computes.contains(instance.owner_path.as_str())
                        && !(internal.vertices.is_empty()
                            && internal.links.is_empty()
                            && internal.spokes.is_empty())
                })
            }) {
                return Ok(None);
            }
            let counts = crate::graph_lowering_cardinality(&fabric)?;
            vertices += copies * u128::from(counts.num_vertices);
            edges += copies * u128::from(counts.num_edges);
            let nodes: BTreeMap<_, _> = fabric
                .graph_hierarchy
                .iter()
                .map(|node| (node.path.as_str(), node))
                .collect();
            let mut add = |path: &str, kind, role, tier_ports, ports: Vec<&str>| -> Result<bool> {
                let Some(terminal) = model.chain_of_path(path) else {
                    return Ok(false);
                };
                let mut owner_term = model.root;
                for cell in terminal {
                    let Some(next) = model.cells_of(owner_term).get(cell as usize) else {
                        return Ok(false);
                    };
                    owner_term = next.child;
                }
                if source.kind(owner_term)? != Some(kind) || !plain_owner(&nodes, path, &role) {
                    return Ok(false);
                }
                *occurrences.entry(owner_term).or_default() += copies;
                if role == NodeKind::NvSwitch {
                    // NVLink ports contribute GraphIR vertices and internal
                    // forwarding, but no packet endpoints or Switch removals.
                    return Ok(true);
                }
                let mut pins = Vec::with_capacity(ports.len());
                let mut seen = BTreeSet::new();
                for port in ports {
                    let Some(pin) = port.strip_prefix(path).and_then(|p| p.strip_prefix('/'))
                    else {
                        return Ok(false);
                    };
                    let [slot] = source.pins_named(owner_term, pin)?[..] else {
                        return Ok(false);
                    };
                    if pin.contains('/') || !seen.insert(slot.0) {
                        return Ok(false);
                    }
                    pins.push((slot.0, pin.to_owned()));
                }
                let next = Device { tier_ports, pins };
                if devices
                    .insert(owner_term, next.clone())
                    .is_some_and(|old| old != next)
                {
                    return Ok(false);
                }
                Ok(true)
            };
            for device in &fabric.switches {
                if let Some(kind) = fabric.auxiliary_switch_kinds.get(&device.path) {
                    if packet_only
                        || *kind != NodeKind::NvSwitch
                        || device.ports.is_empty()
                        || !projection.envelopes.contains(&device.path)
                        || !add(
                            &device.path,
                            ComponentKind::Switch,
                            NodeKind::NvSwitch,
                            None,
                            Vec::new(),
                        )?
                    {
                        return Ok(None);
                    }
                    continue;
                }
                let Some(tier) = fabric.switch_tier_ordinal(&device.tier) else {
                    return Ok(None);
                };
                // The removal report counts leaf, spine and core ports. A generic
                // switch still removes all its physical ports and its crossbar.
                let tier_ports = match fabric.switch_tiers[tier as usize].role {
                    SwitchTierRole::Leaf | SwitchTierRole::Spine | SwitchTierRole::Core => {
                        device.ports.len()
                    }
                    SwitchTierRole::Generic => 0,
                };
                if device.ports.is_empty()
                    || !add(
                        &device.path,
                        ComponentKind::Switch,
                        NodeKind::Switch,
                        Some(tier_ports),
                        device.ports.iter().map(|p| p.path.as_str()).collect(),
                    )?
                {
                    return Ok(None);
                }
                switches += copies;
            }
            for device in &fabric.computes {
                if (packet_only
                    && (device.num_nvlink_ports != 0 || !device.nvlink_ports.is_empty()))
                    || (!device.nvlink_ports.is_empty()
                        && !projection.envelopes.contains(&device.path))
                    || !add(
                        &device.path,
                        ComponentKind::Computer,
                        NodeKind::Compute,
                        None,
                        device.ports.iter().map(|p| p.path.as_str()).collect(),
                    )?
                {
                    return Ok(None);
                }
                nics += copies * device.ports.len() as u128;
            }
        }
        for (&term, &copies) in &model.placement_counts {
            if copies > 0
                && matches!(
                    source.kind(term)?,
                    Some(ComponentKind::Switch | ComponentKind::Computer)
                )
                && occurrences.get(&term) != Some(&copies)
            {
                return Ok(None);
            }
        }
        if !packet_only {
            let logical_owners: BTreeSet<_> = model
                .rows
                .keys()
                .filter(|key| key.table == Table::TopoLogicalLinks)
                .map(|key| key.term)
                .collect();
            for owner in logical_owners {
                let copies = model.placement_counts[&owner];
                if copies == 0 {
                    continue;
                }
                let Some(prefix) = records.representative(owner, 0) else {
                    return Ok(None);
                };
                let Some(logical_edges) =
                    records.checked_nvlink_edges_at(&records.placement(&prefix)?)?
                else {
                    return Ok(None);
                };
                edges = logical_edges
                    .checked_mul(copies)
                    .and_then(|count| edges.checked_add(count))
                    .context("logical switch-removal edge count overflow")?;
            }
        }
        let domains = if model.rows.keys().any(|key| key.table == Table::DomainDecls) {
            let Some(declared) = PacketDomains::read(&stored, u32::try_from(nics)?)? else {
                return Ok(None);
            };
            Some(declared)
        } else {
            None
        };
        let mut pin_degrees = None;
        if nics > 0 {
            let Some(closed) = closed_path_strands(&stored)? else {
                return Ok(None);
            };
            let mut attached = 0u128;
            for ((term, pin), count) in closed.ends {
                let Some(device) = devices.get(&term) else {
                    return Ok(None);
                };
                if !device.pins.iter().any(|(known, _)| *known == pin) {
                    return Ok(None);
                }
                if device.tier_ports.is_none() {
                    attached = attached
                        .checked_add(count)
                        .context("closed NIC count overflow")?;
                }
            }
            if attached != nics {
                return Ok(None);
            }
            edges += closed.strands;
            pin_degrees = closed.pin_degrees;
        }
        Ok(Some(Self {
            stored: Arc::clone(&stored),
            domains,
            devices,
            pin_degrees,
            packet_only,
            vertices: u64::from(u32::try_from(vertices)?),
            edges: u64::from(u32::try_from(edges)?),
            switches: usize::try_from(switches)?,
            nics: usize::try_from(nics)?,
        }))
    }

    /// Fold local forwarding and logical adjacency with the cable weights only when
    /// all copies of each attached pin have the same checked strand degree.
    pub fn device_degrees(
        &self,
    ) -> Result<Option<(LocalGraphs, super::local_graph::PhysicalDegrees)>> {
        let Some(pins) = &self.pin_degrees else {
            return Ok(None);
        };
        let graph = super::derive::device_graph(&self.stored)?;
        let Some(degrees) = graph.degrees_with_cable_pins(pins)? else {
            return Ok(None);
        };
        if degrees.histogram.values().sum::<u128>() != u128::from(self.vertices)
            || degrees
                .histogram
                .iter()
                .map(|(&d, &n)| u128::from(d) * n)
                .sum::<u128>()
                != 2 * u128::from(self.edges)
        {
            return Ok(None);
        }
        Ok(Some((graph, degrees)))
    }

    pub fn domain_count(&self) -> usize {
        self.domains.as_ref().map_or(1, PacketDomains::count)
    }

    pub fn domain_classes(&self) -> impl Iterator<Item = (u128, u128)> + '_ {
        self.domains
            .iter()
            .flat_map(PacketDomains::population_classes)
            .chain(self.domains.is_none().then_some((self.nics as u128, 1)))
    }

    pub fn quotient(&self) -> Result<Option<FailureQuotient>> {
        let stored = &self.stored;
        // Exact attachment identity is stronger than an equal count of terminal
        // types. Check the stored lane bodies against their normalized wiring.
        super::hold_to_derivation(stored)?;
        let model = &stored.model;
        if !self.packet_only {
            // The work estimate includes the logical graph. Projecting a
            // removal onto the packet graph requires proof that a packet
            // attachment cannot use a logical edge or an internal port.
            let rows = rows_with_logical_incidence(model, &stored.graph)?;
            let topology = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
            if !separated_saved_packet_incidence(stored, &topology)? {
                return Ok(None);
            }
        }
        let sites = DeviceSites::of(model)?;
        let rows = rows_from_model(model, &stored.graph)?;
        let mut lanes = BTreeMap::new();
        for row in rows {
            let term = TermKey(u32::try_from(row.id)?);
            let mut edges = Vec::new();
            let visit = |a: ((u32, TermKey), u32), b: ((u32, TermKey), u32)| {
                let check = |((_, ty), pin)| {
                    self.devices
                        .get(&ty)?
                        .pins
                        .iter()
                        .any(|(known, _)| *known == pin)
                        .then_some(())
                };
                check(a)?;
                check(b)?;
                edges.push(((a.0 .0 as usize, a.1), (b.0 .0 as usize, b.1)));
                Some(())
            };
            if sites.visit_lanes(term, &row, visit).is_none() {
                return Ok(None);
            }
            if !edges.is_empty() {
                lanes.insert(term, edges);
            }
        }
        let mut result = FailureQuotient {
            sites: sites
                .size(model.root)
                .context("missing root device census")? as usize,
            switches: Vec::with_capacity(self.switches),
            nics: Vec::with_capacity(self.nics),
            domains: Vec::new(),
            edges: BTreeSet::new(),
        };
        let source = ModelSource::new(model, model);
        let mut pending = vec![(model.root, 0, Vec::new())];
        let mut switch_sites = BTreeSet::new();
        let mut ends = Vec::new();
        while let Some((term, base, chain)) = pending.pop() {
            if let Some(device) = self.devices.get(&term) {
                let owner = render_chain(&source, model.root, &chain);
                if let Some(ports) = device.tier_ports {
                    switch_sites.insert(base);
                    result.switches.push(Switch {
                        vertices: device.pins.len() + usize::from(device.pins.len() >= 2),
                        site: base,
                        id: HierarchyNodeId::from_stable_name(&owner),
                        owner,
                        ports,
                    });
                } else {
                    for (pin, local) in &device.pins {
                        result.nics.push(Nic {
                            site: base,
                            pin: *pin,
                            path: format!("{owner}/{local}"),
                            attachment: None,
                        });
                    }
                }
                continue;
            }
            if let Some(edges) = lanes.get(&term) {
                ends.extend(
                    edges
                        .iter()
                        .map(|&((a, ap), (b, bp))| ((base + a, ap), (base + b, bp))),
                );
            }
            for (index, cell) in model.cells_of(term).iter().enumerate().rev() {
                if sites.size(cell.child) == Some(0) {
                    continue;
                }
                let index = u32::try_from(index)?;
                let (offset, _) = sites
                    .origin_of(term, [Some(index)])
                    .context("missing child device origin")?;
                let mut child = chain.clone();
                child.push(LocalCell(index));
                pending.push((cell.child, base + offset as usize, child));
            }
        }
        // The GraphIR device sequence is lexical by owner. Its ports retain
        // their authored order, including when numbered placements such as
        // [2] and [10] have the opposite normalized cell order.
        result
            .nics
            .sort_by(|left, right| left.owner().cmp(right.owner()));
        let mut attachments: BTreeMap<_, _> = result
            .nics
            .iter()
            .enumerate()
            .map(|(index, nic)| ((nic.site, nic.pin), index))
            .collect();
        for (a, b) in ends {
            match (switch_sites.contains(&a.0), switch_sites.contains(&b.0)) {
                (true, true) => {
                    result.edges.insert((a.0.min(b.0), a.0.max(b.0)));
                }
                (false, true) if attach(&mut result.nics, &mut attachments, a, b.0) => {}
                (true, false) if attach(&mut result.nics, &mut attachments, b, a.0) => {}
                (false, false) => {
                    let (Some(left), Some(right)) =
                        (attachments.remove(&a), attachments.remove(&b))
                    else {
                        return Ok(None);
                    };
                    result.nics[left].attachment = Some(Attachment::DirectNic(right));
                    result.nics[right].attachment = Some(Attachment::DirectNic(left));
                }
                _ => return Ok(None),
            }
        }
        if !attachments.is_empty()
            || result.nics.len() != self.nics
            || result.switches.len() != self.switches
        {
            return Ok(None);
        }
        result.domains = if let Some(domains) = &self.domains {
            let ranks: BTreeMap<_, _> = result
                .nics
                .iter()
                .enumerate()
                .map(|(index, nic)| (nic.path.as_str(), index))
                .collect();
            let Some(domains) =
                domains.ranked_pair_domains(model, |path| ranks.get(path).copied())?
            else {
                return Ok(None);
            };
            domains
        } else {
            vec![(0, (0..self.nics).collect())]
        };
        // A domain inside one compute may use paths through its interior.
        // When no internal topology is authored, every possible packet path
        // is already represented by the checked switches and cabling.
        let has_internal_topology = model
            .rows
            .keys()
            .any(|key| key.table.name().starts_with("internal_topology."));
        if has_internal_topology
            && result.domains.iter().any(|(_, members)| {
                members.first().is_some_and(|&first| {
                    members
                        .iter()
                        .all(|&i| result.nics[i].site == result.nics[first].site)
                })
            })
        {
            return Ok(None);
        }
        result.switches.sort_by_key(|switch| switch.id);
        Ok(Some(result))
    }
}

fn plain_owner(
    nodes: &BTreeMap<&str, &fabric_model::GraphHierarchyNodeDef>,
    path: &str,
    role: &NodeKind,
) -> bool {
    let Some(node) = nodes.get(path) else {
        return false;
    };
    if &node.kind != role {
        return false;
    }
    let mut seen = BTreeSet::from([path]);
    let mut parent = node.parent_path.as_deref();
    while let Some(path) = parent {
        let Some(node) = nodes.get(path) else {
            return false;
        };
        if !seen.insert(path)
            || matches!(
                node.kind,
                NodeKind::Switch | NodeKind::Compute | NodeKind::Gpu | NodeKind::NvSwitch
            )
        {
            return false;
        }
        parent = node.parent_path.as_deref();
    }
    true
}

/// Return the device graph if its occupied switch ports have uniform degree
/// after attaching the physical wires. The caller checks ownership and tiers.
pub fn uniform_switch_graph(stored: &StoredModel) -> Result<Option<LocalGraphs>> {
    let Some(pins) = closed_path_strands(stored)?.and_then(|closed| closed.pin_degrees) else {
        return Ok(None);
    };
    let graph = super::derive::device_graph(stored)?;
    let Some(degrees) = graph.degrees_with_cable_pins(&pins)? else {
        return Ok(None);
    };
    Ok(degrees.uniform_cabled_switch_degree().then_some(graph))
}

struct ClosedStrands {
    strands: u128,
    ends: BTreeMap<(TermKey, u32), u128>,
    pin_degrees: Option<PinDegrees>,
}

fn closed_path_strands(stored: &StoredModel) -> Result<Option<ClosedStrands>> {
    let model = &stored.model;
    let Some(paths) = hold_switch_path_classes(stored)? else {
        return Ok(None);
    };
    let mut types = BTreeMap::new();
    for (key, row) in &model.rows {
        if key.table == Table::CableTypes {
            let cable: CableTypeRow = serde_json::from_value(row.clone())?;
            if (cable.harness.is_none() && cable.lane_positions == 0)
                || types.insert(key.term, cable).is_some()
            {
                return Ok(None);
            }
        }
    }
    let mut required = BTreeMap::new();
    for (term, copies) in super::cable_totals(model)? {
        let Some(cable) = types.get(&TermKey(term)) else {
            return Ok(None);
        };
        let lanes_per_cable = cable
            .harness
            .as_ref()
            .map_or(cable.lane_map.len(), |h| h.legs.len());
        let lanes = copies
            .checked_mul(lanes_per_cable as u128)
            .context("placed cable lane count overflow")?;
        required.insert(term, lanes);
    }

    // A normalized cable may contribute its lanes to many composed routes.
    // Count its contacts by type for occupancy, but count the common width
    // only once for each closed connection emitted by GraphIR.
    let mut closed = BTreeMap::<_, u128>::new();
    let mut ends = BTreeMap::<_, u128>::new();
    let mut strands = 0u128;
    let mut widths = paths.unique_contacts.then(BTreeMap::new);
    for (owner, body) in paths.classes {
        for (path, count) in body {
            let Some(width) = path.compatible_cable_strands(&types).filter(|&n| n > 0) else {
                return Ok(None);
            };
            let copies = model.placement_counts[&owner]
                .checked_mul(u128::from(count))
                .context("closed connection count overflow")?;
            for segment in path.steps.iter().filter(|step| step.cable) {
                let covered = closed.entry(segment.ty.0).or_default();
                *covered = covered
                    .checked_add(copies)
                    .context("closed cable lane count overflow")?;
            }
            for pin in [path.a, path.b] {
                let hits = ends.entry(pin).or_default();
                *hits = hits
                    .checked_add(copies)
                    .context("pin attachment count overflow")?;
                if widths.as_mut().is_some_and(|pins| {
                    pins.insert(pin, width)
                        .is_some_and(|previous| previous != width)
                }) {
                    widths = None;
                }
            }
            strands = copies
                .checked_mul(u128::from(width))
                .and_then(|count| strands.checked_add(count))
                .context("closed strand count overflow")?;
        }
    }
    if closed != required {
        return Ok(None);
    }
    let source = ModelSource::new(model, model);
    let mut pin_degrees = None;
    if let Some(widths) = widths {
        let mut degrees = PinDegrees::new();
        for ((term, pin), width) in widths {
            // A single owned contact on each copy is necessary to assign its
            // external strand degree without enumerating the placed cables.
            if model.placement_counts.get(&term) != ends.get(&(term, pin))
                || source.exports(term)?.contains_key(&pin)
            {
                break;
            }
            degrees.insert((term, pin), u64::from(width));
        }
        if degrees.len() == ends.len() {
            pin_degrees = Some(degrees);
        }
    }
    Ok(Some(ClosedStrands {
        strands,
        ends,
        pin_degrees,
    }))
}

fn attach(
    nics: &mut [Nic],
    pending: &mut BTreeMap<(usize, u32), usize>,
    endpoint: (usize, u32),
    switch: usize,
) -> bool {
    let Some(index) = pending.remove(&endpoint) else {
        return false;
    };
    nics[index].attachment = Some(Attachment::Switch(switch));
    true
}

impl FailureQuotient {
    pub fn nic_path(&self, index: usize) -> &str {
        &self.nics[index].path
    }

    pub fn disconnected(&self, removed: Option<usize>, by_device: bool) -> Vec<Pair> {
        let mut components = Dsu::new(self.sites);
        for &(a, b) in &self.edges {
            if Some(a) != removed && Some(b) != removed {
                components.union(a, b);
            }
        }
        let mut sample = Vec::new();
        for (domain, required) in &self.domains {
            let mut members = Vec::<(usize, MemberPaths)>::new();
            let mut slots = BTreeMap::new();
            for &index in required {
                let nic = &self.nics[index];
                let mut next = || {
                    members.push((index, MemberPaths::default()));
                    members.len() - 1
                };
                let slot = if by_device {
                    *slots.entry(nic.site).or_insert_with(next)
                } else {
                    next()
                };
                let paths = &mut members[slot].1;
                match nic.attachment {
                    Some(Attachment::Switch(switch)) if Some(switch) != removed => {
                        paths.components.insert(components.find(switch));
                    }
                    Some(Attachment::DirectNic(peer)) => {
                        paths.direct_peers.insert(if by_device {
                            self.nics[peer].site
                        } else {
                            peer
                        });
                    }
                    _ => {}
                }
            }
            if members.first().is_some_and(|(_, first)| {
                first.components.iter().any(|root| {
                    members[1..]
                        .iter()
                        .all(|(_, paths)| paths.components.contains(root))
                })
            }) {
                continue;
            }
            for (left, (source, a)) in members.iter().enumerate() {
                for (member, b) in &members[left + 1..] {
                    let key = if by_device {
                        self.nics[*member].site
                    } else {
                        *member
                    };
                    if a.components.is_disjoint(&b.components) && !a.direct_peers.contains(&key) {
                        sample.push((*domain, *source, *member));
                        if sample.len() == 10 {
                            return sample;
                        }
                    }
                }
            }
        }
        sample
    }

    pub fn removals(&self, per_nic: bool) -> RemovalResult {
        let mut result = RemovalResult {
            failed: 0,
            samples: Vec::new(),
        };
        for switch in &self.switches {
            let pairs = self.disconnected(Some(switch.site), !per_nic);
            if pairs.is_empty() {
                continue;
            }
            result.failed += 1;
            if result.samples.len() < 10 {
                result.samples.push(SwitchFailure {
                    owner: switch.owner.clone(),
                    id: switch.id,
                    ports: switch.ports,
                    vertices: switch.vertices,
                    pairs,
                });
            }
        }
        result
    }
}
