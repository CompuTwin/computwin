use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{ensure, Context, Result};
use fabric_engine::scoped_records::{Placement, ScopedRecords};
use fabric_graph::HierarchyKind;
use fabric_model::internal_topology::{
    DeviceLogicalForwarding, InterfaceMode, InternalTopologyView, LogicalLinkRef, LogicalLinks,
    PlacedLogicalLinks,
};
use fabric_model::normalized::{Order, RowKey, Table, TermKey};
use fabric_model::nvlink_projection::NvlinkProjection;

use super::TermPacketTopology;

enum WireBody {
    Concrete(LogicalLinks),
    Shared(PlacedLogicalLinks),
}

impl WireBody {
    fn iter(&self) -> impl Iterator<Item = LogicalLinkRef<'_>> {
        let (concrete, shared) = match self {
            Self::Concrete(rows) => (Some(rows), None),
            Self::Shared(rows) => (None, Some(rows)),
        };
        concrete
            .into_iter()
            .flat_map(LogicalLinks::iter)
            .chain(shared.into_iter().flat_map(PlacedLogicalLinks::iter))
    }
}

/// Authored logical links and the port evidence their execution needs. Discard all of this
/// after admitting the links to the simulation adjacency.
#[derive(Default)]
pub(super) struct LogicalWires {
    rows: Vec<WireBody>,
    templates: HashMap<TermKey, Option<PlacedLogicalLinks>>,
    required: BTreeSet<String>,
    allowed_modes: HashMap<String, Vec<InterfaceMode>>,
}

impl LogicalWires {
    pub(super) fn hold_saved(
        &mut self,
        records: &ScopedRecords,
        at: &Placement,
    ) -> Result<Vec<DeviceLogicalForwarding>> {
        if let Some(Some(template)) = self.templates.get(&at.term) {
            self.rows
                .push(WireBody::Shared(template.at_owner(&at.address)));
            return Ok(Vec::new());
        }
        let facts = records
            .packet_incidence_at(at)?
            .context("saved packet incidence has no topology")?;
        if !facts.logical_links.is_empty() && !self.templates.contains_key(&at.term) {
            let template = (facts.required_nvlink_ports.is_empty()
                && facts.device_forwarding.is_empty()
                && Self::shareable_body(records, at))
            .then(|| facts.logical_links.placed_segment(&at.address))
            .flatten();
            self.templates.insert(at.term, template);
        }
        Ok(self.hold(facts))
    }

    // The segment's local encoding alone says how the first placement was
    // represented. These source markers prove every later placement uses
    // the same address substitution and the same lexical row order.
    fn shareable_body(records: &ScopedRecords, at: &Placement) -> bool {
        let model = records.model();
        let table = Table::TopoLogicalLinks;
        if at.address.is_empty()
            || model.root_facts.contains_key("internal_topology")
            || model.orders.get(&table).copied().unwrap_or(Order::Sorted) != Order::Sorted
            || records.has_disclosure_rows(at.term, Table::TopoRequiredNvlinkPorts)
            || records.has_disclosure_rows(at.term, Table::TopoDeviceForwarding)
            || model
                .placement_overrides
                .iter()
                .any(|row| row.table == table)
            || model
                .context_overrides
                .iter()
                .any(|row| row.table == table && row.term == at.term)
        {
            return false;
        }
        let start = RowKey {
            term: at.term,
            table,
            key: String::new(),
        };
        model
            .rows
            .range(start..)
            .take_while(|(key, _)| key.term == at.term && key.table == table)
            .all(|(_, row)| {
                row["owner_path"] == "\u{1}"
                    && row["mode"]["protocol"] == "nvlink"
                    && ["id", "from_port", "to_port"].into_iter().all(|field| {
                        row[field]
                            .as_str()
                            .is_some_and(|path| path.starts_with("\u{1}/"))
                    })
            })
    }

    fn hold(&mut self, view: InternalTopologyView) -> Vec<DeviceLogicalForwarding> {
        if !view.logical_links.is_empty() {
            self.rows.push(WireBody::Concrete(view.logical_links));
        }
        self.required.extend(view.required_nvlink_ports);
        view.device_forwarding
    }

    /// The projection already checked exact bindings and identified the eligible NVLink owners.
    /// Retain the modes each bound component or device-forwarding declaration actually permits.
    pub(super) fn record_export_modes(
        &mut self,
        view: &InternalTopologyView,
        projection: &NvlinkProjection,
    ) -> Result<()> {
        let mut record = |path: &str, modes: &[InterfaceMode]| -> Result<()> {
            ensure!(
                self.allowed_modes
                    .insert(path.to_owned(), modes.to_vec())
                    .is_none(),
                "duplicate packet export mode evidence for '{path}'"
            );
            Ok(())
        };
        for owner in &view.device_forwarding {
            for (path, modes) in &owner.port_modes {
                record(path, modes)?;
            }
        }
        for instance in &view.instances {
            let components: HashMap<_, _> = instance
                .topology
                .components
                .iter()
                .map(|component| (component.id.as_str(), component))
                .collect();
            for binding in &instance.bindings {
                let path = &binding.fabric_port_path;
                if !projection.ports.contains_key(path) {
                    continue;
                }
                let modes = components
                    .get(binding.endpoint.component.as_str())
                    .and_then(|component| {
                        component.port_modes.get(binding.endpoint.port.as_deref()?)
                    })
                    .with_context(|| {
                        format!("packet export '{path}' has no saved terminal modes")
                    })?;
                record(path, modes)?;
            }
        }
        Ok(())
    }

    pub(super) fn append_to(
        self,
        topology: &mut TermPacketTopology,
        occupied: &mut HashSet<u32>,
        edge: &mut u32,
    ) -> Result<()> {
        let mut names = HashSet::new();
        for rows in &self.rows {
            for link in rows.iter() {
                let name = link.id.as_cow();
                ensure!(
                    !name.is_empty() && !name.contains(['\r', '\n']) && names.insert(name.clone()),
                    "invalid or duplicate saved logical wire identity '{name}'"
                );
                ensure!(
                    link.mode.protocol == "nvlink"
                        && link
                            .physical_intent
                            .is_none_or(|intent| intent.cable_length_mm > 0),
                    "saved logical wire '{name}' has invalid NVLink mode or cable length intent"
                );
                let a = link.from_port.as_cow();
                let b = link.to_port.as_cow();
                let mut end = |path: &str| -> Result<(u32, HierarchyKind)> {
                    let index = topology.index(path)?;
                    ensure!(
                        occupied.insert(index),
                        "duplicate logical internal link terminal occupancy at '{path}'"
                    );
                    let vertex = &topology.vertices[index as usize];
                    ensure!(
                        vertex.placement_kind == HierarchyKind::Rack
                            && topology.placements[vertex.placement as usize] == link.owner_path,
                        "saved logical wire '{name}' endpoint '{path}' crosses rack ownership"
                    );
                    ensure!(
                        self.allowed_modes
                            .get(path)
                            .is_some_and(|modes| modes.contains(link.mode)),
                        "saved logical wire '{name}' mode is unsupported by endpoint '{path}'"
                    );
                    Ok((index, vertex.owner))
                };
                let (a, a_kind) = end(&a)?;
                let (b, b_kind) = end(&b)?;
                ensure!(
                    matches!(
                        (a_kind, b_kind),
                        (HierarchyKind::Gpu, HierarchyKind::NvSwitch)
                            | (HierarchyKind::NvSwitch, HierarchyKind::Gpu)
                    ),
                    "saved logical wire '{name}' requires one GPU and one NVSwitch endpoint"
                );
                topology.add_edge(a, b, None, edge)?;
            }
        }
        for path in &self.required {
            let index = topology.index(path)?;
            ensure!(self.allowed_modes.contains_key(path) && occupied.contains(&index),
                "required NVLink port '{path}' has no exact physical connector or authored logical link");
        }
        Ok(())
    }
}

pub(super) struct CheckedWireBodies {
    pub(super) by_term: std::collections::BTreeMap<TermKey, HashMap<String, String>>,
}

impl CheckedWireBodies {
    pub(super) fn read(
        records: &ScopedRecords,
        rank: impl Fn(&str) -> Option<u32>,
    ) -> Result<Option<Self>> {
        use fabric_engine::graph_lowering::graph_hierarchy_kind;
        use fabric_model::schema::NodeKind;
        use fabric_model::GraphHierarchyIndex;
        use std::collections::BTreeMap;

        struct Port {
            kind: HierarchyKind,
            rack: String,
            modes: Vec<InterfaceMode>,
            required: bool,
        }

        let model = records.model();
        if model.terms.values().any(|term| term.variant_of.is_some())
            || model
                .rows
                .keys()
                .any(|row| row.table == Table::TopoDeviceForwarding)
        {
            return Ok(None);
        }
        let mut owners = BTreeSet::new();
        let mut required = 0u128;
        for (row, value) in &model.rows {
            match row.table {
                Table::TopoLogicalLinks => {
                    owners.insert(row.term);
                }
                Table::TopoRequiredNvlinkPorts => {
                    if !value
                        .as_str()
                        .is_some_and(|path| path.starts_with("\u{1}/"))
                    {
                        return Ok(None);
                    }
                    required = required
                        .checked_add(
                            *model
                                .placement_counts
                                .get(&row.term)
                                .context("packet terminal has no placement count")?,
                        )
                        .context("required packet terminal count overflow")?;
                }
                _ => {}
            }
        }
        if !checked_hierarchy_scopes(model, &owners)? {
            return Ok(None);
        }
        for &owner in &owners {
            // Independently repeated owning racks may never share an address
            // prefix or route a logical endpoint through another owning rack.
            let mut seen = BTreeSet::new();
            let mut todo = vec![owner];
            while let Some(term) = todo.pop() {
                if seen.insert(term) {
                    for cell in model.cells_of(term) {
                        if owners.contains(&cell.child) {
                            return Ok(None);
                        }
                        todo.push(cell.child);
                    }
                }
            }
        }

        let mut covered = 0u128;
        let mut by_term = BTreeMap::new();
        for owner in owners {
            let address = records
                .representative(owner, 0)
                .context("wire template has no representative placement")?;
            let at = records.placement(&address)?;
            if !LogicalWires::shareable_body(records, &at) {
                return Ok(None);
            }
            let wire_rows = records
                .packet_incidence_at(&at)?
                .context("missing packet wire template")?;
            let relative = |path: &str| -> Result<String> {
                path.strip_prefix(&address)
                    .and_then(|tail| tail.strip_prefix('/'))
                    .map(str::to_owned)
                    .context("packet wire leaves its declaring rack")
            };
            let mut seen = BTreeSet::new();
            let mut paths = HashMap::new();
            let mut proofs = HashMap::<String, Port>::new();
            for link in wire_rows.logical_links.iter() {
                let id = link.id.as_cow();
                let from = link.from_port.as_cow();
                let to = link.to_port.as_cow();
                if id.is_empty()
                    || id.contains(['\r', '\n'])
                    || !seen.insert(id)
                    || link.mode.protocol != "nvlink"
                    || link
                        .physical_intent
                        .is_some_and(|intent| intent.cable_length_mm <= 0)
                    || link.owner_path != address
                    || from == to
                    || paths.contains_key(from.as_ref())
                    || paths.contains_key(to.as_ref())
                {
                    return Ok(None);
                }
                let mut kinds = Vec::new();
                for port in [from.as_ref(), to.as_ref()] {
                    if rank(port).is_none() {
                        return Ok(None);
                    }
                    if !proofs.contains_key(port) {
                        let (device, _) =
                            port.rsplit_once('/').context("packet port has no device")?;
                        let device_scope = records.placement(device)?;
                        let parts = records.parts_fabric(&device_scope, false)?;
                        let projection = parts
                            .nvlink_projection_detached()
                            .map_err(anyhow::Error::msg)?;
                        let view = parts
                            .internal_topology
                            .as_ref()
                            .context("packet wire has no exported modes")?;
                        let required = records
                            .packet_incidence_at(&device_scope)?
                            .context("packet device has no required-terminal layout")?
                            .required_nvlink_ports;
                        let hierarchy = GraphHierarchyIndex::build(&parts.graph_hierarchy)
                            .map_err(anyhow::Error::msg)?;
                        let mut modes = LogicalWires::default();
                        modes.record_export_modes(view, &projection)?;
                        for (name, owner) in projection.ports {
                            let node = hierarchy.node(&owner.path).map_err(anyhow::Error::msg)?;
                            let Some(kind) = graph_hierarchy_kind(
                                &node.kind,
                                parts.topology_scopes.get(&node.path).copied(),
                            ) else {
                                return Ok(None);
                            };
                            let Some(rack) = hierarchy
                                .ancestor(&owner.path, NodeKind::Rack)
                                .map_err(anyhow::Error::msg)?
                            else {
                                return Ok(None);
                            };
                            let Some(port_modes) = modes.allowed_modes.remove(&name) else {
                                return Ok(None);
                            };
                            proofs.insert(
                                name.clone(),
                                Port {
                                    kind,
                                    rack: rack.path.clone(),
                                    modes: port_modes,
                                    required: required.contains(&name),
                                },
                            );
                        }
                    }
                    let Some(proof) = proofs.get(port) else {
                        return Ok(None);
                    };
                    if proof.rack != address || !proof.modes.contains(link.mode) {
                        return Ok(None);
                    }
                    kinds.push(proof.kind);
                    if proof.required {
                        covered = covered
                            .checked_add(
                                *model
                                    .placement_counts
                                    .get(&owner)
                                    .context("packet rack has no placement count")?,
                            )
                            .context("covered packet terminal count overflow")?;
                    }
                }
                if !matches!(
                    kinds.as_slice(),
                    [HierarchyKind::Gpu, HierarchyKind::NvSwitch]
                        | [HierarchyKind::NvSwitch, HierarchyKind::Gpu]
                ) {
                    return Ok(None);
                }
                paths.insert(from.to_string(), to.to_string());
                paths.insert(to.to_string(), from.to_string());
            }
            if !records
                .packet_logical_ports_are_cable_free(&at, paths.keys().map(String::as_str))?
            {
                return Ok(None);
            }
            let local: Result<HashMap<_, _>> = paths
                .into_iter()
                .map(|(a, b)| Ok((relative(&a)?, relative(&b)?)))
                .collect();
            by_term.insert(owner, local?);
        }
        Ok((covered == required).then_some(Self { by_term }))
    }
}

fn checked_hierarchy_scopes(
    model: &fabric_model::normalized::Model,
    wire_racks: &BTreeSet<TermKey>,
) -> Result<bool> {
    use fabric_model::normalized::REL;
    use fabric_model::{schema::NodeKind, GraphHierarchyNodeDef};
    use std::collections::BTreeMap;

    let strip = |term: TermKey, path: &str| -> Option<String> {
        if term == model.root {
            return (!path.contains(REL)).then(|| path.to_owned());
        }
        let tail = path.strip_prefix(REL)?;
        if tail.is_empty() {
            Some(String::new())
        } else {
            tail.strip_prefix('/').map(str::to_owned)
        }
    };
    for table in [Table::GraphHierarchy, Table::TopoHierarchy] {
        let mut by_term = BTreeMap::<TermKey, BTreeMap<String, bool>>::new();
        let mut needs_owner = BTreeSet::new();
        let mut parents = Vec::new();
        for (key, raw) in model.rows.iter().filter(|(key, _)| key.table == table) {
            let mut raw = raw.clone();
            let body = raw.as_object_mut().context("not a hierarchy row")?;
            body.insert("sibling_order".into(), serde_json::json!(0));
            body.insert("traversal_order".into(), serde_json::json!(0));
            let node: GraphHierarchyNodeDef = serde_json::from_value(raw)?;
            node.validate_logical_plane_metadata()
                .map_err(anyhow::Error::msg)?;
            let Some(local) = strip(key.term, &node.path) else {
                return Ok(false);
            };
            if local.is_empty() {
                return Ok(false);
            }
            match &node.parent_path {
                Some(path) => {
                    let Some(parent) = strip(key.term, path) else {
                        return Ok(false);
                    };
                    if parent.is_empty() && key.term != model.root {
                        needs_owner.insert(key.term);
                    } else {
                        if !local
                            .strip_prefix(&parent)
                            .is_some_and(|tail| tail.starts_with('/'))
                        {
                            return Ok(false);
                        }
                        parents.push((key.term, parent));
                    }
                }
                None if key.term == model.root => {}
                None => return Ok(false),
            }
            if by_term
                .entry(key.term)
                .or_default()
                .insert(local, node.kind == NodeKind::Rack)
                .is_some()
            {
                return Ok(false);
            }
        }
        if parents
            .iter()
            .any(|(term, parent)| !by_term[term].contains_key(parent))
        {
            return Ok(false);
        }

        type Visible = BTreeMap<String, bool>;
        let mut seen = BTreeSet::new();
        let mut pending = vec![(model.root, Visible::new())];
        while let Some((term, inherited)) = pending.pop() {
            if needs_owner.contains(&term) && !inherited.contains_key("") {
                return Ok(false);
            }
            if wire_racks.contains(&term)
                && (inherited.len() != 1 || inherited.get("") != Some(&true))
            {
                // A parent naming a specific interior descendant of a rack
                // makes that representative insufficient for the other copies.
                return Ok(false);
            }
            if !seen.insert((term, inherited.clone())) {
                continue;
            }
            let mut visible = inherited;
            if let Some(local) = by_term.get(&term) {
                for (path, &rack) in local {
                    if visible.insert(path.clone(), rack).is_some() {
                        return Ok(false);
                    }
                }
            }
            let names: BTreeSet<_> = model
                .cells_of(term)
                .iter()
                .map(|cell| cell.name.as_str())
                .collect();
            if names.len() != model.cells_of(term).len()
                || names.iter().any(|name| {
                    name.match_indices('/')
                        .any(|(at, _)| names.contains(&name[..at]))
                })
            {
                return Ok(false);
            }
            for cell in model.cells_of(term) {
                let child: Visible = visible
                    .iter()
                    .filter_map(|(path, &rack)| {
                        let suffix = path.strip_prefix(&cell.name)?;
                        let suffix = if suffix.is_empty() {
                            suffix
                        } else {
                            suffix.strip_prefix('/')?
                        };
                        Some((suffix.to_owned(), rack))
                    })
                    .collect();
                pending.push((cell.child, child));
            }
        }
    }
    Ok(true)
}
