//! Logical links from addressed devices and their saved cable neighborhoods.
use super::*;
use crate::term::TermModel;
use crate::term_scope::{limit_of, ScopeError, ScopeQuery, PARTS};
use anyhow::Context;
use fabric_engine::scoped_detail::DeviceKind;
use fabric_engine::scoped_records::{Placement, ScopedRecords};
use fabric_model::normalized::{absolutize_str, RowKey, Table, TermKey};
use fabric_model::path_order::compare_paths;
use serde_json::json;
use std::cmp::Ordering;
use std::collections::BTreeMap;

const ADDRESS_PREFIX: &str = "logical/";
const DEVICE_TABLES: [Table; 2] = [Table::Computes, Table::Switches];

#[derive(Serialize)]
pub(crate) struct ScopedTopology {
    #[serde(flatten)]
    topology: LogicalTopologyResponse,
    scope: String,
    page: Page,
}

#[derive(Serialize)]
struct Page {
    limit: usize,
    next_cursor: Option<String>,
}

/// The same tuple as the historical compact ID, with an invertible spelling for a direct lookup.
#[derive(Clone, PartialEq, Eq)]
struct Address(LogicalLinkIdentity);

impl Address {
    fn encode(&self) -> String {
        let LogicalLinkIdentity {
            source_device,
            target_device,
            medium,
            ..
        } = &self.0;
        format!(
            "{ADDRESS_PREFIX}{}",
            serde_json::to_string(&[source_device, target_device, medium]).expect("three strings")
        )
    }

    fn decode(text: &str) -> Option<Self> {
        let [source, target, medium]: [String; 3] =
            serde_json::from_str(text.strip_prefix(ADDRESS_PREFIX)?).ok()?;
        let address = Self(LogicalLinkIdentity::new(&source, &target, &medium));
        (address.encode() == text).then_some(address)
    }
}

impl PartialOrd for Address {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Address {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_paths(&self.0.source_device, &other.0.source_device)
            .then_with(|| compare_paths(&self.0.target_device, &other.0.target_device))
            .then_with(|| self.0.medium.cmp(&other.0.medium))
    }
}

fn in_scope(path: &str, scope: &str) -> bool {
    scope.is_empty()
        || path == scope
        || path
            .strip_prefix(scope)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn device_paths(
    records: &ScopedRecords,
    path: &str,
    kind: DeviceKind,
) -> Result<Vec<LogicalEndpointPath>> {
    let Some(context) = records.device_context(path, kind, PARTS)? else {
        return Ok(Vec::new());
    };
    let fabric = context.fabric_for_diagnostic_rendering();
    let view = context.materialized_for_diagnostic_rendering();
    let index = context.connector_index();
    let ports = fabric
        .connections
        .iter()
        .flat_map(|connection| [connection.src_path.as_str(), connection.dst_path.as_str()])
        .collect();
    // The flat route encoder emits cables by path and the two typed ends in
    // construction order. The scoped device connector index itself is lexical.
    let mut cables: Vec<_> = view.cables.iter().collect();
    cables.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    let connectors = cables
        .into_iter()
        .flat_map(|cable| [&cable.connector_a, &cable.connector_b])
        .map(|id| {
            index
                .connector_index_for_diagnostic_rendering(&id.to_string())
                .map(|i| &fabric.connectors[i])
                .ok_or_else(|| anyhow!("logical cable end '{id}' has no diagnostic connector"))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut paths = endpoint_paths(fabric, view, index, connectors, Some(&ports))?;
    paths.retain(|link| link.source_device == path || link.target_device == path);
    Ok(paths)
}

fn neighbor_devices(
    records: &ScopedRecords,
    connections: &[ConnectionDef],
) -> Result<BTreeMap<String, MvDevice>> {
    let mut placements = BTreeSet::new();
    let mut known = BTreeSet::new();
    let mut devices = BTreeMap::new();
    for port in connections.iter().flat_map(|c| [&c.src_path, &c.dst_path]) {
        if known.contains(port) {
            continue;
        }
        let Ok(at) = records.placement_of_path(port) else {
            continue;
        };
        if placements.insert(at.address.clone()) {
            for device in records.parts(&at, PARTS)?.devices {
                known.extend(device.all_ports().map(|p| p.path.clone()));
                devices.insert(device.path.clone(), device);
            }
        }
    }
    Ok(devices)
}

fn neighbor_ports(records: &ScopedRecords, path: &str) -> Result<Vec<LogicalEndpointPath>> {
    let connections = records.terminal_connections([path])?;
    let devices = neighbor_devices(records, &connections)?;
    let devices = LogicalDeviceIndex::from_devices(devices.values())?;
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for conn in &connections {
        let Some(oriented) = orient_ports(&conn.src_path, &conn.dst_path, &devices) else {
            continue;
        };
        if oriented.source_device != path && oriented.target_device != path {
            continue;
        }
        let path = LogicalEndpointPath {
            source_device: oriented.source_device.to_owned(),
            target_device: oriented.target_device.to_owned(),
            source_port: oriented.source_port.to_owned(),
            target_port: oriented.target_port.to_owned(),
            source_tier: oriented.source_tier.map(str::to_owned),
            target_tier: oriented.target_tier.map(str::to_owned),
            source_rack: oriented.source_rack.map(str::to_owned),
            target_rack: oriented.target_rack.map(str::to_owned),
            strands: conn.positions,
            medium: format_medium(conn.medium),
            cable_name: None,
            bundle_name: None,
            mate_key: None,
            total_length_nm: None,
            physical_path: Vec::new(),
        };
        if seen.insert(logical_endpoint_path_key(&path)) {
            paths.push(path);
        }
    }
    Ok(paths)
}

fn assembly_paths(
    records: &ScopedRecords,
    identity: &LogicalLinkIdentity,
) -> Result<Vec<LogicalEndpointPath>> {
    let connections = records.terminal_connections([identity.source_device.as_str()])?;
    let devices = neighbor_devices(records, &connections)?;
    let devices = LogicalDeviceIndex::from_devices(devices.values())?;
    let mut assemblies = BTreeMap::new();
    let mut paths = Vec::new();
    for connection in &connections {
        let [cable] = connection.segment_cable_ids.as_slice() else {
            continue;
        };
        let Some(oriented) = orient_ports(&connection.src_path, &connection.dst_path, &devices)
        else {
            continue;
        };
        if oriented.source_device != identity.source_device
            || oriented.target_device != identity.target_device
            || format_medium(connection.medium) != identity.medium
        {
            continue;
        }
        if !assemblies.contains_key(cable) {
            assemblies.insert(cable, records.cable_assembly(cable)?);
        }
        if let Some(assembly) = &assemblies[cable] {
            let segment =
                assembly_leg_segment(&assembly.assembly, connection).ok_or_else(|| {
                    anyhow!(
                        "assembly '{cable}' has no leg between '{}' and '{}'",
                        connection.src_path,
                        connection.dst_path
                    )
                })?;
            paths.push(direct_endpoint_path(oriented, connection, vec![segment])?);
        }
    }
    Ok(paths)
}

fn visit_local_devices(
    records: &ScopedRecords,
    term: TermKey,
    owner: &str,
    scope: &str,
    visit: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    for table in DEVICE_TABLES {
        let start = RowKey {
            term,
            table,
            key: String::new(),
        };
        for (_, row) in records
            .model()
            .rows
            .range(start..)
            .take_while(|(key, _)| key.term == term && key.table == table)
        {
            let path = row["path"]
                .as_str()
                .ok_or_else(|| anyhow!("a stored device has no path"))?;
            let path = absolutize_str(path, owner);
            if in_scope(&path, scope) {
                visit(&path)?;
            }
        }
    }
    Ok(())
}

fn visit_devices(
    records: &ScopedRecords,
    at: &Placement,
    visit: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    // A device's row can be held by an ancestor, even when its name is inside this scope.
    let mut prefix = String::new();
    let mut term = records.model().root;
    for link in &at.chain {
        visit_local_devices(records, term, &prefix, &at.address, visit)?;
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(&link.local);
        term = link.term;
    }

    fn walk(
        records: &ScopedRecords,
        at: &Placement,
        device_subtrees: &BTreeSet<TermKey>,
        visit: &mut impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        visit_local_devices(records, at.term, &at.address, &at.address, visit)?;
        for child in records.children(at) {
            if !device_subtrees.contains(&records.base_of(child.term)) {
                continue;
            }
            let address = if at.address.is_empty() {
                child.name
            } else {
                format!("{}/{}", at.address, child.name)
            };
            walk(
                records,
                &records.placement(&address)?,
                device_subtrees,
                visit,
            )?;
        }
        Ok(())
    }

    // Do not walk a cable- or panel-only subtree. A variant with a device also
    // keeps the base term in this conservative structural filter.
    let devices = records
        .model()
        .rows
        .keys()
        .filter(|key| DEVICE_TABLES.contains(&key.table))
        .map(|key| records.base_of(key.term));
    walk(records, at, &device_subtrees(records, devices), visit)
}

fn device_subtrees(
    records: &ScopedRecords,
    source_terms: impl IntoIterator<Item = TermKey>,
) -> BTreeSet<TermKey> {
    let mut device_subtrees: BTreeSet<_> = source_terms.into_iter().collect();
    loop {
        let parents = records
            .model()
            .cells
            .iter()
            .filter(|(term, children)| {
                !device_subtrees.contains(&records.base_of(**term))
                    && children
                        .iter()
                        .any(|cell| device_subtrees.contains(&records.base_of(cell.child)))
            })
            .map(|(&term, _)| records.base_of(term))
            .collect::<Vec<_>>();
        if parents.is_empty() {
            break;
        }
        device_subtrees.extend(parents);
    }
    device_subtrees
}

fn add_path(summary: &mut LogicalLinkSummary, path: &LogicalEndpointPath) -> Result<()> {
    summary.port_count = summary
        .port_count
        .checked_add(1)
        .ok_or_else(|| anyhow!("logical link '{}' port count exceeds u32", summary.id))?;
    summary.total_strands = summary
        .total_strands
        .checked_add(u32::from(path.strands))
        .ok_or_else(|| anyhow!("logical link '{}' strand count exceeds u32", summary.id))?;
    Ok(())
}

fn visit_links(
    records: &ScopedRecords,
    at: &Placement,
    mut visit: impl FnMut(Address, LogicalLinkSummary) -> Result<()>,
) -> Result<()> {
    visit_devices(records, at, &mut |device| {
        for (address, summary) in device_links(records, device, &at.address)? {
            visit(address, summary)?;
        }
        Ok(())
    })
}

fn device_links(
    records: &ScopedRecords,
    device: &str,
    scope: &str,
) -> Result<BTreeMap<Address, LogicalLinkSummary>> {
    let mut links = BTreeMap::new();
    for path in neighbor_ports(records, device)? {
        // The source owns the aggregate. An out-of-scope source leaves its
        // boundary link with the in-scope target.
        if path.source_device != device && in_scope(&path.source_device, scope) {
            continue;
        }
        let identity = LogicalLinkIdentity::of(&path);
        let summary = links.entry(Address(identity.clone())).or_insert_with(|| {
            let id = identity.compact_id(default_logical_link_digest);
            LogicalLinkSummary::new(id, identity, &path)
        });
        add_path(summary, &path)?;
    }
    Ok(links)
}

fn page_nodes(records: &ScopedRecords, links: &[LogicalLinkSummary]) -> Result<Vec<LogicalNode>> {
    let paths: BTreeSet<_> = links
        .iter()
        .flat_map(|link| [link.source_device.as_str(), link.target_device.as_str()])
        .collect();
    let mut placements = BTreeSet::new();
    let mut nodes = BTreeMap::new();
    for &path in &paths {
        let at = records.placement_of_path(path)?;
        if placements.insert(at.address.clone()) {
            for device in records.parts(&at, PARTS)?.devices {
                if paths.contains(device.path.as_str()) {
                    nodes.insert(device.path.clone(), logical_node(&device));
                }
            }
        }
    }
    paths
        .into_iter()
        .map(|path| {
            nodes.remove(path).ok_or_else(|| {
                anyhow!("logical endpoint '{path}' has no exact materialized device")
            })
        })
        .collect()
}

pub(crate) fn topology(model: &TermModel, query: &ScopeQuery) -> Result<ScopedTopology> {
    let limit = limit_of(query)?;
    let (scope, at) = model.scope_of(query)?;
    let bad_cursor = || ScopeError::Bad("cursor does not belong to this scope".into());
    let after = query
        .cursor
        .as_ref()
        .map(|cursor| {
            let [endpoint, owner, id]: [String; 3] =
                serde_json::from_str(cursor).map_err(|_| bad_cursor())?;
            if endpoint != "logical" || owner != scope {
                return Err(bad_cursor());
            }
            Address::decode(&id).ok_or_else(bad_cursor)
        })
        .transpose()?;
    let records = model.scoped()?;
    let (mut links, total_links, total_port_links) =
        scanned_page(records, &at, after.as_ref(), limit)?;
    let next = if links.len() > limit {
        links.pop_last();
        links
            .last_key_value()
            .map(|(address, _)| json!(["logical", scope, address.encode()]).to_string())
    } else {
        None
    };
    let (addresses, mut links): (Vec<_>, Vec<_>) = links.into_iter().unzip();
    let nodes = page_nodes(records, &links)?;
    let mut materialized = logical_materialized_view(&nodes, &links)?;
    for ((address, link), cable) in addresses
        .iter()
        .zip(&mut links)
        .zip(&mut materialized.cables)
    {
        link.id = address.encode();
        cable.id = link.id.clone();
    }
    let topology = LogicalTopologyResponse {
        diagnostic_rendering_authority:
            DiagnosticRenderingAuthority::using_current_process_defaults(),
        nodes,
        shown_links: links.len(),
        truncated: total_links > links.len(),
        links,
        materialized,
        total_links,
        total_port_links,
    };
    Ok(ScopedTopology {
        topology,
        scope,
        page: Page {
            limit,
            next_cursor: next,
        },
    })
}

fn scanned_page(
    records: &ScopedRecords,
    at: &Placement,
    after: Option<&Address>,
    limit: usize,
) -> Result<(BTreeMap<Address, LogicalLinkSummary>, usize, usize)> {
    let mut links = BTreeMap::new();
    let mut total_links = 0usize;
    let mut total_port_links = 0usize;
    let mut found = after.is_none();
    visit_links(records, at, |address, summary| {
        total_links = total_links
            .checked_add(1)
            .context("logical link count exceeds usize")?;
        total_port_links = total_port_links
            .checked_add(summary.port_count as usize)
            .context("logical port-link count exceeds usize")?;
        if let Some(cursor) = after {
            found |= cursor == &address;
            if &address <= cursor {
                return Ok(());
            }
        }
        links.insert(address, summary);
        if links.len() > limit + 1 {
            links.pop_last();
        }
        Ok(())
    })?;
    if !found {
        return Err(ScopeError::Bad("cursor does not belong to this scope".into()).into());
    }
    Ok((links, total_links, total_port_links))
}

pub(crate) fn detail(model: &TermModel, id: &str) -> Result<Option<LogicalLinkDetail>> {
    let Some(address) = Address::decode(id) else {
        validate_logical_link_id_format(id)?;
        return Ok(None);
    };
    let records = model.scoped()?;
    let source = &address.0.source_device;
    let Some(kind @ (DeviceKind::Compute | DeviceKind::Switch)) = records.device_kind(source)?
    else {
        return Ok(None);
    };
    let mut routes = device_paths(records, source, kind)?;
    routes.extend(assembly_paths(records, &address.0)?);
    let mut seen = HashSet::new();
    let mut paths = routes
        .into_iter()
        .filter(|p| {
            LogicalLinkIdentity::of(p) == address.0 && seen.insert(logical_endpoint_path_key(p))
        })
        .peekable();
    let Some(first) = paths.peek() else {
        return Ok(None);
    };
    let id = address.encode();
    let mut summary = LogicalLinkSummary::new(id.clone(), address.0.clone(), first);
    let mut connections = Vec::new();
    for (index, path) in paths.enumerate() {
        add_path(&mut summary, &path)?;
        connections.push(LogicalPortConnection {
            id: format!("{id}:{index}"),
            source_port: path.source_port,
            target_port: path.target_port,
            strands: path.strands,
            medium: path.medium,
            cable_name: path.cable_name,
            bundle_name: path.bundle_name,
            mate_key: path.mate_key,
            total_length_nm: path.total_length_nm,
            physical_path: path.physical_path,
        });
    }
    Ok(Some(LogicalLinkDetail {
        diagnostic_rendering_authority:
            DiagnosticRenderingAuthority::using_current_process_defaults(),
        summary,
        connections,
    }))
}
