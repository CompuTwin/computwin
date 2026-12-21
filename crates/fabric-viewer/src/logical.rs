use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{anyhow, Result};
use serde::Serialize;

#[cfg(test)]
use fabric_model::connector_id::{panel_face as panel_connector_id, PanelSide};
#[cfg(test)]
use fabric_model::schema::{WiringPattern, WiringPatternName};
#[cfg(test)]
use fabric_model::ConnectorDef;
use fabric_model::{CableMedium, ConnectionDef, FabricDef, MaterializedView, MvDevice};

use fabric_engine::detail::{
    ConnectorPortRef, DiagnosticConnectorIndex, DiagnosticRenderingAuthority,
    DiagnosticRenderingContext,
};
#[cfg(test)]
use fabric_engine::physical_routes::{
    diagnose_physical_route_for_connection, diagnose_physical_route_from_connector,
};
use fabric_engine::physical_routes::{
    exact_materialized_cable_ids_by_mate_key, DiagnosticRouteTracer, PanelCrossFace, PhysicalRoute,
    PhysicalRouteSegment, PANEL_CROSS_FORMAT,
};
use fabric_viewer_core::device_role::{viewer_device_role, ViewerDeviceRole};
use fabric_viewer_core::layout::PositionKind;

pub(crate) mod saved;

const DEFAULT_MAX_LOGICAL_LINKS: usize = 5_000;

#[derive(Debug, Clone, Serialize)]
pub struct LogicalTopologyResponse {
    pub diagnostic_rendering_authority: DiagnosticRenderingAuthority,
    pub nodes: Vec<LogicalNode>,
    pub links: Vec<LogicalLinkSummary>,
    pub materialized: LogicalMaterializedView,
    pub total_links: usize,
    pub shown_links: usize,
    pub total_port_links: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalNode {
    pub path: String,
    pub name: String,
    /// Display metadata only; roles come from `node_kind`.
    pub device_type: String,
    /// Exact typed structural role persisted by materialization.
    pub node_kind: fabric_model::schema::NodeKind,
    pub tier: Option<String>,
    pub rack_id: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub z: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalLinkSummary {
    /// Compact public ID (`ll1-<16 hex>`), owned by `identity` through the
    /// collision-witness registry. Never parse semantics back out of it.
    pub id: String,
    /// The exact canonical identity tuple this ID was derived from.
    pub identity: LogicalLinkIdentity,
    pub source_device: String,
    pub target_device: String,
    pub source_tier: Option<String>,
    pub target_tier: Option<String>,
    pub source_rack: Option<String>,
    pub target_rack: Option<String>,
    pub port_count: u32,
    pub total_strands: u32,
    pub media: Vec<String>,
    pub sample_source_port: String,
    pub sample_target_port: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalMaterializedView {
    pub units: String,
    pub nodes: Vec<LogicalViewNode>,
    pub cables: Vec<LogicalViewCable>,
    pub bounds: LogicalBounds,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalViewNode {
    pub id: String,
    pub label: String,
    pub path: String,
    pub device_type: String,
    pub node_kind: fabric_model::schema::NodeKind,
    pub tier: Option<String>,
    pub rack_id: Option<String>,
    pub position: LogicalPoint,
    /// Whether the display point comes from materialized facts or diagram layout.
    pub position_kind: PositionKind,
    pub color: [u8; 3],
    pub size: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalViewCable {
    pub id: String,
    pub source: String,
    pub target: String,
    pub label: String,
    pub path: Vec<LogicalPoint>,
    /// Logical paths are schematic, even when their endpoints have known positions.
    pub geometry_kind: PositionKind,
    pub color: [u8; 3],
    pub width_px: f64,
    pub port_count: u32,
    pub total_strands: u32,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct LogicalPoint {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct LogicalBounds {
    pub min_x: f64,
    pub min_y: f64,
    pub min_z: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub max_z: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalLinkDetail {
    pub diagnostic_rendering_authority: DiagnosticRenderingAuthority,
    #[serde(flatten)]
    pub summary: LogicalLinkSummary,
    pub connections: Vec<LogicalPortConnection>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalPortConnection {
    pub id: String,
    pub source_port: String,
    pub target_port: String,
    pub strands: u16,
    pub medium: String,
    pub cable_name: Option<String>,
    pub bundle_name: Option<String>,
    pub mate_key: Option<String>,
    pub total_length_nm: Option<u64>,
    pub physical_path: Vec<LogicalPhysicalSegment>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalPhysicalSegment {
    pub kind: String,
    pub role: String,
    pub cable_id: Option<String>,
    pub connector_a: String,
    pub connector_b: String,
    pub strand_count: Option<u16>,
    pub length_nm: Option<u64>,
    pub connector_type: Option<String>,
    pub medium: Option<String>,
    pub panel_id: Option<String>,
    /// Side-labeled panel-crossing metadata (`computwin.panel-cross/v1`).
    /// Present only on `panel_cross` segments, which carry no scalar
    /// `strand_count` or `connector_type` of their own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_cross: Option<LogicalPanelCross>,
    /// Explicit ordinary-cable continuity in traversal direction; absent is unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_position_map: Option<fabric_engine::physical_routes::BinaryCableTraversal>,
}

/// Direction-independent panel-crossing metadata (RT-ARCH-106).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogicalPanelCross {
    pub format: &'static str,
    pub front: LogicalPanelCrossFace,
    pub back: LogicalPanelCrossFace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogicalPanelCrossFace {
    pub connector: String,
    pub position: u32,
    pub connector_type: String,
    pub position_capacity: u32,
    pub active_pairs: u32,
    pub lane_ordinal: u32,
}

impl From<&PanelCrossFace> for LogicalPanelCrossFace {
    fn from(face: &PanelCrossFace) -> Self {
        Self {
            connector: face.connector.to_string(),
            position: face.position,
            connector_type: face.connector_type.clone(),
            position_capacity: face.position_capacity,
            active_pairs: face.active_pairs,
            lane_ordinal: face.lane_ordinal,
        }
    }
}

#[derive(Debug, Clone)]
struct OrientedPorts<'a> {
    source_device: &'a str,
    target_device: &'a str,
    source_port: &'a str,
    target_port: &'a str,
    source_tier: Option<&'a str>,
    target_tier: Option<&'a str>,
    source_rack: Option<&'a str>,
    target_rack: Option<&'a str>,
}

#[derive(Debug)]
struct LogicalAggregate {
    summary: LogicalLinkSummary,
}

#[derive(Debug, Clone)]
struct LogicalEndpointPath {
    source_device: String,
    target_device: String,
    source_port: String,
    target_port: String,
    source_tier: Option<String>,
    target_tier: Option<String>,
    source_rack: Option<String>,
    target_rack: Option<String>,
    strands: u16,
    medium: String,
    cable_name: Option<String>,
    bundle_name: Option<String>,
    mate_key: Option<String>,
    total_length_nm: Option<u64>,
    physical_path: Vec<LogicalPhysicalSegment>,
}

#[derive(Debug, Clone, Copy)]
struct MaterializedCableDisplay<'a> {
    public_id: &'a str,
    /// `None` for an authored unknown length (RT-ARCH-794).
    length_nm: Option<u64>,
}

#[derive(Debug, Clone)]
pub(crate) struct LogicalTraceCache {
    paths: Vec<LogicalEndpointPath>,
    registry: LogicalLinkRegistry,
    diagnostic_rendering_authority: DiagnosticRenderingAuthority,
}

impl LogicalTraceCache {
    pub(crate) fn build(context: &DiagnosticRenderingContext) -> Result<Self> {
        let paths = logical_endpoint_paths(
            context.fabric_for_diagnostic_rendering(),
            context.materialized_for_diagnostic_rendering(),
            context.connector_index(),
        )?;
        // Every compact ID is witnessed before any topology is published.
        let registry = LogicalLinkRegistry::build(&paths, default_logical_link_digest)?;
        Ok(Self {
            paths,
            registry,
            diagnostic_rendering_authority: context.diagnostic_rendering_authority(),
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.paths.len()
    }

    pub(crate) fn topology(
        &self,
        mv: &MaterializedView,
        limit: LogicalQueryLimit,
    ) -> Result<LogicalTopologyResponse> {
        logical_topology_from_registry(
            &self.paths,
            &self.registry,
            mv,
            limit,
            self.diagnostic_rendering_authority,
        )
    }

    pub(crate) fn link_detail(&self, link_id: &str) -> Result<Option<LogicalLinkDetail>> {
        logical_link_detail_from_registry(
            &self.paths,
            &self.registry,
            link_id,
            self.diagnostic_rendering_authority,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogicalQueryLimit(pub usize);

impl Default for LogicalQueryLimit {
    fn default() -> Self {
        Self(DEFAULT_MAX_LOGICAL_LINKS)
    }
}

pub fn logical_topology(
    context: &DiagnosticRenderingContext,
    limit: LogicalQueryLimit,
) -> Result<LogicalTopologyResponse> {
    LogicalTraceCache::build(context)?
        .topology(context.materialized_for_diagnostic_rendering(), limit)
}

#[cfg(test)]
fn logical_topology_from_paths_with_digest(
    logical_paths: &[LogicalEndpointPath],
    mv: &MaterializedView,
    limit: LogicalQueryLimit,
    diagnostic_rendering_authority: DiagnosticRenderingAuthority,
    digest: LogicalLinkDigest,
) -> Result<LogicalTopologyResponse> {
    let registry = LogicalLinkRegistry::build(logical_paths, digest)?;
    logical_topology_from_registry(
        logical_paths,
        &registry,
        mv,
        limit,
        diagnostic_rendering_authority,
    )
}

fn logical_topology_from_registry(
    logical_paths: &[LogicalEndpointPath],
    registry: &LogicalLinkRegistry,
    mv: &MaterializedView,
    limit: LogicalQueryLimit,
    diagnostic_rendering_authority: DiagnosticRenderingAuthority,
) -> Result<LogicalTopologyResponse> {
    let mut links_by_identity: Vec<Option<LogicalAggregate>> = std::iter::repeat_with(|| None)
        .take(registry.len())
        .collect();
    let mut total_port_links = 0usize;

    for (path_index, path) in logical_paths.iter().enumerate() {
        total_port_links = total_port_links
            .checked_add(1)
            .ok_or_else(|| anyhow!("logical topology port-link count exceeds usize"))?;
        let link = registry.link_of_path(path_index)?;
        let entry = links_by_identity[link].get_or_insert_with(|| LogicalAggregate {
            summary: registry.new_summary(link, path),
        });

        entry.summary.port_count =
            entry.summary.port_count.checked_add(1).ok_or_else(|| {
                anyhow!("logical link '{}' port count exceeds u32", entry.summary.id)
            })?;
        entry.summary.total_strands = entry
            .summary
            .total_strands
            .checked_add(path.strands as u32)
            .ok_or_else(|| {
                anyhow!(
                    "logical link '{}' total strand count exceeds u32",
                    entry.summary.id
                )
            })?;
        if !entry.summary.media.iter().any(|m| m == &path.medium) {
            entry.summary.media.push(path.medium.clone());
            entry.summary.media.sort();
        }
    }

    let links_by_id: Vec<LogicalAggregate> = links_by_identity.into_iter().flatten().collect();
    let total_links = links_by_id.len();
    let mut links: Vec<_> = links_by_id.into_iter().map(|a| a.summary).collect();
    links.sort_by(logical_link_sort);
    if links.len() > limit.0 {
        links.truncate(limit.0);
    }

    let mut node_paths = BTreeSet::new();
    for link in &links {
        node_paths.insert(link.source_device.as_str());
        node_paths.insert(link.target_device.as_str());
    }

    let devices = device_map(mv)?;
    let nodes = node_paths
        .into_iter()
        .map(|path| {
            devices
                .get(path)
                .map(|device| logical_node(device))
                .ok_or_else(|| {
                    anyhow!("logical endpoint '{path}' has no exact materialized device")
                })
        })
        .collect::<Result<Vec<_>>>()?;
    let materialized = logical_materialized_view(&nodes, &links)?;

    Ok(LogicalTopologyResponse {
        diagnostic_rendering_authority,
        nodes,
        shown_links: links.len(),
        links,
        materialized,
        total_links,
        total_port_links,
        truncated: total_links > limit.0,
    })
}

pub fn logical_link_detail(
    context: &DiagnosticRenderingContext,
    link_id: &str,
) -> Result<Option<LogicalLinkDetail>> {
    LogicalTraceCache::build(context)?.link_detail(link_id)
}

fn logical_link_detail_from_registry(
    logical_paths: &[LogicalEndpointPath],
    registry: &LogicalLinkRegistry,
    link_id: &str,
    diagnostic_rendering_authority: DiagnosticRenderingAuthority,
) -> Result<Option<LogicalLinkDetail>> {
    validate_logical_link_id_format(link_id)?;
    let Some(link) = registry.lookup(link_id) else {
        return Ok(None);
    };
    let mut summary: Option<LogicalLinkSummary> = None;
    let mut connections = Vec::new();

    for (conn_idx, path) in logical_paths.iter().enumerate() {
        if registry.link_of_path(conn_idx)? != link {
            continue;
        }
        let current_link_id = registry.id(link);

        let s = summary.get_or_insert_with(|| registry.new_summary(link, path));
        s.port_count = s
            .port_count
            .checked_add(1)
            .ok_or_else(|| anyhow!("logical link '{link_id}' port count exceeds u32"))?;
        s.total_strands = s
            .total_strands
            .checked_add(path.strands as u32)
            .ok_or_else(|| anyhow!("logical link '{link_id}' total strand count exceeds u32"))?;
        if !s.media.iter().any(|m| m == &path.medium) {
            s.media.push(path.medium.clone());
            s.media.sort();
        }

        connections.push(LogicalPortConnection {
            id: format!("{}:{conn_idx}", current_link_id),
            source_port: path.source_port.clone(),
            target_port: path.target_port.clone(),
            strands: path.strands,
            medium: path.medium.clone(),
            cable_name: path.cable_name.clone(),
            bundle_name: path.bundle_name.clone(),
            mate_key: path.mate_key.clone(),
            total_length_nm: path.total_length_nm,
            physical_path: path.physical_path.clone(),
        });
    }

    let Some(summary) = summary else {
        return Ok(None);
    };
    Ok(Some(LogicalLinkDetail {
        diagnostic_rendering_authority,
        summary,
        connections,
    }))
}

/// Scale-out (non-internal) devices, partitioned solely by typed `node_kind`.
fn logical_devices(
    mv: &MaterializedView,
) -> impl Iterator<Item = Result<(&MvDevice, ViewerDeviceRole)>> {
    mv.devices
        .iter()
        .filter_map(|device| match viewer_device_role(device) {
            Ok(role) if role.is_internal() => None,
            Ok(role) => Some(Ok((device, role))),
            Err(error) => Some(Err(anyhow::Error::new(error))),
        })
}

fn device_map(mv: &MaterializedView) -> Result<HashMap<&str, &MvDevice>> {
    logical_devices(mv)
        .map(|entry| entry.map(|(device, _)| (device.path.as_str(), device)))
        .collect()
}

struct LogicalDeviceIndex<'a> {
    by_port: HashMap<&'a str, &'a MvDevice>,
}

impl<'a> LogicalDeviceIndex<'a> {
    fn build(mv: &'a MaterializedView) -> Result<Self> {
        Self::from_devices(mv.devices.iter())
    }

    fn from_devices(devices: impl IntoIterator<Item = &'a MvDevice>) -> Result<Self> {
        let mut by_path = HashMap::new();
        let mut by_port = HashMap::new();
        for device in devices {
            if viewer_device_role(device)?.is_internal() {
                continue;
            }
            if let Some(previous) = by_path.insert(device.path.as_str(), device) {
                return Err(anyhow!(
                    "materialized device path '{}' is duplicated by '{}' and '{}'",
                    device.path,
                    previous.name,
                    device.name
                ));
            }
            for port in device.all_ports() {
                if let Some(previous) = by_port.insert(port.path.as_str(), device) {
                    return Err(anyhow!(
                        "materialized port '{}' has ambiguous exact owners '{}' and '{}'",
                        port.path,
                        previous.path,
                        device.path
                    ));
                }
            }
        }
        Ok(Self { by_port })
    }
}

fn logical_node(device: &MvDevice) -> LogicalNode {
    LogicalNode {
        path: device.path.clone(),
        name: device.name.clone(),
        device_type: device.device_type.clone(),
        node_kind: device.node_kind.clone(),
        tier: device.tier.clone(),
        rack_id: device.rack_id.clone(),
        x: device.position.as_ref().map(|p| p.x),
        y: device.position.as_ref().map(|p| p.y),
        z: device.position.as_ref().map(|p| p.z),
    }
}

fn logical_materialized_view(
    nodes: &[LogicalNode],
    links: &[LogicalLinkSummary],
) -> Result<LogicalMaterializedView> {
    let mut view_nodes = Vec::with_capacity(nodes.len());
    let mut positions: HashMap<&str, LogicalPoint> = HashMap::new();
    let mut tiers: HashMap<&str, &str> = HashMap::new();

    let mut sorted_nodes = nodes
        .iter()
        .map(|node| {
            Ok((
                node,
                logical_physical_point(node)?,
                logical_node_tier(node)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    sorted_nodes.sort_by(|(a, _, a_tier), (b, _, b_tier)| {
        a.rack_id
            .cmp(&b.rack_id)
            .then_with(|| a_tier.cmp(b_tier))
            .then_with(|| a.path.cmp(&b.path))
    });

    // Place unknown coordinates only in this presentation. Keep the source model
    // untouched, and place the diagram beside any known equipment positions.
    let diagram_origin_x = sorted_nodes
        .iter()
        .filter_map(|(_, point, _)| point.map(|p| p.x))
        .reduce(f64::max)
        .map_or(0.0, |x| x + 2.0);
    let mut diagram_index = 0;
    for (node, physical_point, tier) in sorted_nodes {
        let (point, position_kind) = match physical_point {
            Some(point) => (point, PositionKind::Materialized),
            None => {
                let point = LogicalPoint {
                    x: diagram_origin_x + (diagram_index % 8) as f64 * 0.75,
                    y: 0.0,
                    z: (diagram_index / 8) as f64 * 0.75,
                };
                diagram_index += 1;
                (point, PositionKind::Diagram)
            }
        };
        positions.insert(node.path.as_str(), point);
        tiers.insert(node.path.as_str(), tier);
        view_nodes.push(LogicalViewNode {
            id: node.path.clone(),
            label: short_label(node.name.as_str(), node.path.as_str()),
            path: node.path.clone(),
            device_type: node.device_type.clone(),
            node_kind: node.node_kind.clone(),
            tier: node.tier.clone(),
            rack_id: node.rack_id.clone(),
            position: point,
            position_kind,
            color: logical_node_color(tier),
            size: if node.node_kind == fabric_model::schema::NodeKind::Compute {
                0.11
            } else {
                0.14
            },
        });
    }

    let mut view_cables = Vec::with_capacity(links.len());
    for link in links {
        let source = positions
            .get(link.source_device.as_str())
            .copied()
            .ok_or_else(|| {
                anyhow!(
                    "logical link '{}' has no positioned source device '{}'",
                    link.id,
                    link.source_device
                )
            })?;
        let target = positions
            .get(link.target_device.as_str())
            .copied()
            .ok_or_else(|| {
                anyhow!(
                    "logical link '{}' has no positioned target device '{}'",
                    link.id,
                    link.target_device
                )
            })?;
        let source_tier = tiers
            .get(link.source_device.as_str())
            .copied()
            .ok_or_else(|| {
                anyhow!(
                    "logical link '{}' source device '{}' has no exact display tier",
                    link.id,
                    link.source_device
                )
            })?;
        let target_tier = tiers
            .get(link.target_device.as_str())
            .copied()
            .ok_or_else(|| {
                anyhow!(
                    "logical link '{}' target device '{}' has no exact display tier",
                    link.id,
                    link.target_device
                )
            })?;

        let color_key = logical_edge_color_key(source_tier, target_tier);
        view_cables.push(LogicalViewCable {
            id: link.id.clone(),
            source: link.source_device.clone(),
            target: link.target_device.clone(),
            label: format!("{} ports / {} strands", link.port_count, link.total_strands),
            path: logical_cable_path(source, target, link.id.as_str()),
            geometry_kind: PositionKind::Diagram,
            color: logical_edge_color(color_key),
            width_px: logical_width_px(link.port_count),
            port_count: link.port_count,
            total_strands: link.total_strands,
        });
    }

    let bounds = logical_bounds(&view_nodes, &view_cables);
    Ok(LogicalMaterializedView {
        units: "m".to_string(),
        nodes: view_nodes,
        cables: view_cables,
        bounds,
    })
}

fn logical_physical_point(node: &LogicalNode) -> Result<Option<LogicalPoint>> {
    match (node.x, node.y, node.z) {
        (None, None, None) => Ok(None),
        (Some(x), Some(y), Some(z)) if x.is_finite() && y.is_finite() && z.is_finite() => {
            Ok(Some(LogicalPoint { x, y, z }))
        }
        (Some(_), Some(_), Some(_)) => Err(anyhow!(
            "logical device '{}' has nonfinite authored position",
            node.path
        )),
        (x, y, z) => {
            let missing = [
                x.is_none().then_some("x"),
                y.is_none().then_some("y"),
                z.is_none().then_some("z"),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");
            Err(anyhow!(
                "logical device '{}' has incomplete authored position (missing {missing}); logical rendering does not fabricate coordinates",
                node.path
            ))
        }
    }
}

fn logical_node_tier(node: &LogicalNode) -> Result<&str> {
    if node.node_kind == fabric_model::schema::NodeKind::Compute {
        Ok("compute")
    } else {
        node.tier
            .as_deref()
            .filter(|tier| !tier.trim().is_empty())
            .ok_or_else(|| {
                anyhow!(
                    "logical device '{}' of type '{}' requires an explicit tier; logical rendering does not fabricate one",
                    node.path,
                    node.device_type
                )
            })
    }
}

fn short_label(name: &str, path: &str) -> String {
    let value = if name.is_empty() { path } else { name };
    let slash = value.rfind('/');
    let dot = value.rfind('.');
    let idx = match (slash, dot) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    };
    idx.map(|i| value[i + 1..].to_string())
        .unwrap_or_else(|| value.to_string())
}

fn logical_node_color(tier: &str) -> [u8; 3] {
    match tier {
        "compute" => [46, 174, 115],
        "leaf" => [26, 143, 204],
        "spine" => [51, 102, 204],
        "core" => [128, 84, 209],
        _ => [107, 122, 153],
    }
}

fn logical_edge_color_key(source_tier: &str, target_tier: &str) -> &'static str {
    let a = source_tier;
    let b = target_tier;
    let ar = display_tier_rank(Some(a));
    let br = display_tier_rank(Some(b));
    let pair = if ar <= br { (a, b) } else { (b, a) };
    match pair {
        ("compute", "leaf") => "compute_leaf",
        ("leaf", "spine") => "leaf_spine",
        ("spine", "core") => "spine_core",
        _ => "lateral",
    }
}

fn logical_edge_color(key: &str) -> [u8; 3] {
    match key {
        "compute_leaf" => [24, 210, 199],
        "leaf_spine" => [124, 131, 255],
        "spine_core" => [255, 102, 196],
        _ => [245, 158, 11],
    }
}

fn logical_width_px(port_count: u32) -> f64 {
    let ports = port_count.max(1) as f64;
    (1.2 + ports.log2() * 0.35).clamp(1.2, 4.5)
}

fn logical_cable_path(source: LogicalPoint, target: LogicalPoint, key: &str) -> Vec<LogicalPoint> {
    let dx = target.x - source.x;
    let dz = target.z - source.z;
    let dist = (dx * dx + dz * dz).sqrt();
    if dist < 0.001 {
        return vec![source, target];
    }

    let lane = ((fnv1a64(key.as_bytes()) % 13) as f64 - 6.0) * 0.035;
    let nx = -dz / dist;
    let nz = dx / dist;
    let control = LogicalPoint {
        x: (source.x + target.x) * 0.5 + nx * lane,
        y: source.y.max(target.y) + 0.28 + (dist * 0.025).clamp(0.0, 0.9),
        z: (source.z + target.z) * 0.5 + nz * lane,
    };

    (0..=8)
        .map(|i| {
            let t = i as f64 / 8.0;
            quadratic_point(source, control, target, t)
        })
        .collect()
}

fn quadratic_point(a: LogicalPoint, b: LogicalPoint, c: LogicalPoint, t: f64) -> LogicalPoint {
    let omt = 1.0 - t;
    LogicalPoint {
        x: omt * omt * a.x + 2.0 * omt * t * b.x + t * t * c.x,
        y: omt * omt * a.y + 2.0 * omt * t * b.y + t * t * c.y,
        z: omt * omt * a.z + 2.0 * omt * t * b.z + t * t * c.z,
    }
}

fn logical_bounds(nodes: &[LogicalViewNode], cables: &[LogicalViewCable]) -> LogicalBounds {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut min_z = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut max_z = f64::NEG_INFINITY;

    for point in nodes
        .iter()
        .map(|n| n.position)
        .chain(cables.iter().flat_map(|c| c.path.iter().copied()))
    {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        min_z = min_z.min(point.z);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
        max_z = max_z.max(point.z);
    }

    if min_x.is_finite() {
        LogicalBounds {
            min_x,
            min_y,
            min_z,
            max_x,
            max_y,
            max_z,
        }
    } else {
        LogicalBounds {
            min_x: -1.0,
            min_y: 0.0,
            min_z: -1.0,
            max_x: 1.0,
            max_y: 1.0,
            max_z: 1.0,
        }
    }
}

fn logical_endpoint_paths(
    fabric: &FabricDef,
    mv: &MaterializedView,
    idx: &DiagnosticConnectorIndex,
) -> Result<Vec<LogicalEndpointPath>> {
    endpoint_paths(fabric, mv, idx, &fabric.connectors, None)
}

fn endpoint_paths<'a>(
    fabric: &FabricDef,
    mv: &MaterializedView,
    idx: &DiagnosticConnectorIndex,
    connectors: impl IntoIterator<Item = &'a fabric_model::ConnectorDef>,
    selected_ports: Option<&HashSet<&str>>,
) -> Result<Vec<LogicalEndpointPath>> {
    let devices = LogicalDeviceIndex::build(mv)?;
    let materialized_cables = exact_materialized_cable_display_by_mate_key(mv)?;
    // One validated panel index for every endpoint path (RT-ARCH-760).
    let tracer = DiagnosticRouteTracer::new(idx)?;
    let mut paths = Vec::new();
    let mut endpoint_seen = HashSet::new();
    let mut traced_ports = HashSet::new();

    for connector in connectors {
        let Some(start_port) = connector.bind_port.as_deref() else {
            continue;
        };
        if selected_ports.is_some_and(|ports| !ports.contains(start_port)) {
            continue;
        }
        if !idx.has_cable_for_diagnostic_rendering(&connector.id.to_string()) {
            continue;
        }
        if !devices.by_port.contains_key(start_port) {
            continue;
        }
        if !traced_ports.insert(start_port) {
            continue;
        }
        let Some(port_ref) = idx.port_ref_for_diagnostic_rendering(start_port) else {
            continue;
        };
        if let Some(path) = trace_logical_endpoint_path(
            start_port,
            port_ref,
            fabric,
            &tracer,
            &devices,
            &materialized_cables,
        )? {
            if endpoint_seen.insert(logical_endpoint_path_key(&path)) {
                paths.push(path);
            }
        }
    }

    // Grouped physical faces have only one representative ConnectorDef
    // bind_port. Enumerate their remaining logical lanes explicitly from the
    // lossless transceiver metadata, using the fabric-aware index for the
    // shared connector and lane ordinal.
    for transceiver in &fabric.transceivers {
        for lane_ports in &transceiver.connector_lane_ports {
            for start_port in lane_ports {
                if selected_ports.is_some_and(|ports| !ports.contains(start_port.as_str())) {
                    continue;
                }
                if !traced_ports.insert(start_port.as_str()) {
                    continue;
                }
                if !devices.by_port.contains_key(start_port.as_str()) {
                    continue;
                }
                let Some(port_ref) = idx.port_ref_for_diagnostic_rendering(start_port) else {
                    continue;
                };
                let Some(connector) = fabric.connectors.get(port_ref.connector_index) else {
                    continue;
                };
                if !idx.has_cable_for_diagnostic_rendering(&connector.id.to_string()) {
                    continue;
                }
                if let Some(path) = trace_logical_endpoint_path(
                    start_port,
                    port_ref,
                    fabric,
                    &tracer,
                    &devices,
                    &materialized_cables,
                )? {
                    if endpoint_seen.insert(logical_endpoint_path_key(&path)) {
                        paths.push(path);
                    }
                }
            }
        }
    }

    for path in direct_endpoint_paths(fabric, &tracer, &devices, &materialized_cables)? {
        if endpoint_seen.insert(logical_endpoint_path_key(&path)) {
            paths.push(path);
        }
    }

    Ok(paths)
}

fn trace_logical_endpoint_path(
    start_port: &str,
    port_ref: ConnectorPortRef,
    fabric: &FabricDef,
    tracer: &DiagnosticRouteTracer<'_>,
    devices: &LogicalDeviceIndex<'_>,
    materialized_cables: &HashMap<&str, MaterializedCableDisplay<'_>>,
) -> Result<Option<LogicalEndpointPath>> {
    let start_connector = fabric
        .connectors
        .get(port_ref.connector_index)
        .ok_or_else(|| {
            anyhow!(
                "connector index {} is out of bounds",
                port_ref.connector_index
            )
        })?;
    let trace = tracer.from_connector(
        &start_connector.id,
        port_ref.lane_ordinal,
        port_ref.lane_count,
    )?;
    let trace = trace.route_for_diagnostic_rendering();
    let Some(oriented) = orient_ports(start_port, trace.end_port.as_str(), devices) else {
        return Ok(None);
    };

    let physical_path = orient_physical_path(
        logical_segments_from_route(&trace, materialized_cables)?,
        oriented.source_port == start_port,
    );
    let first_cable_id = first_cable_id(&physical_path).ok_or_else(|| {
        anyhow!(
            "physical route from '{}' has no exact public materialized cable identity",
            start_port
        )
    })?;
    Ok(Some(LogicalEndpointPath {
        source_device: oriented.source_device.to_string(),
        target_device: oriented.target_device.to_string(),
        source_port: oriented.source_port.to_string(),
        target_port: oriented.target_port.to_string(),
        source_tier: oriented.source_tier.map(str::to_string),
        target_tier: oriented.target_tier.map(str::to_string),
        source_rack: oriented.source_rack.map(str::to_string),
        target_rack: oriented.target_rack.map(str::to_string),
        strands: trace.strands,
        medium: format_medium(trace.medium),
        cable_name: Some(first_cable_id.clone()),
        bundle_name: None,
        mate_key: Some(first_cable_id),
        total_length_nm: path_length_nm(&physical_path)?,
        physical_path,
    }))
}

fn direct_endpoint_paths(
    fabric: &FabricDef,
    tracer: &DiagnosticRouteTracer<'_>,
    devices: &LogicalDeviceIndex<'_>,
    materialized_cables: &HashMap<&str, MaterializedCableDisplay<'_>>,
) -> Result<Vec<LogicalEndpointPath>> {
    let mut paths = Vec::new();

    for (connection_index, conn) in fabric.connections.iter().enumerate() {
        let Some(oriented) = orient_ports(conn.src_path.as_str(), conn.dst_path.as_str(), devices)
        else {
            continue;
        };

        let assembly = match conn.segment_cable_ids.as_slice() {
            [id] => fabric
                .cable_assemblies
                .iter()
                .find(|assembly| &assembly.id == id),
            _ => None,
        };
        let physical_path =
            if let Some(segment) = assembly.and_then(|a| assembly_leg_segment(a, conn)) {
                vec![segment]
            } else {
                let route = tracer.connection(connection_index)?;
                let route = route.route_for_diagnostic_rendering();
                logical_segments_from_route(&route, materialized_cables)?
            };
        paths.push(direct_endpoint_path(oriented, conn, physical_path)?);
    }

    Ok(paths)
}

fn direct_endpoint_path(
    oriented: OrientedPorts<'_>,
    conn: &ConnectionDef,
    physical_path: Vec<LogicalPhysicalSegment>,
) -> Result<LogicalEndpointPath> {
    let public_cable_id = first_cable_id(&physical_path).ok_or_else(|| {
        anyhow!(
            "connection '{} -> {}' has no exact public materialized cable identity",
            conn.src_path,
            conn.dst_path
        )
    })?;
    Ok(LogicalEndpointPath {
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
        cable_name: Some(public_cable_id.clone()),
        bundle_name: conn.bundle_name.clone(),
        mate_key: Some(public_cable_id),
        total_length_nm: path_length_nm(&physical_path)?
            .or(conn.length_nm.map(fabric_model::Length::nm)),
        physical_path,
    })
}

/// RT-ARCH-105: a leg of a multi-ended cable assembly is one segment whose
/// public identity is the assembly id (already proven by the route check);
/// its ends are the assembly terminals that mate the leg's two ports.
fn assembly_leg_segment(
    assembly: &fabric_model::cable_assembly::CableAssemblyDef,
    conn: &ConnectionDef,
) -> Option<LogicalPhysicalSegment> {
    use fabric_model::cable_assembly::AssemblyTermination;
    let terminal_for = |port: &str| {
        assembly.terminals.iter().find(|terminal| {
            matches!(&terminal.termination, AssemblyTermination::Mated { bind_port, lane_ports }
                if bind_port == port || lane_ports.iter().any(|lane| lane == port))
        })
    };
    let a = terminal_for(&conn.src_path)?;
    let b = terminal_for(&conn.dst_path)?;
    Some(LogicalPhysicalSegment {
        kind: "cable".to_string(),
        role: "assembly_leg".to_string(),
        cable_id: Some(assembly.id.clone()),
        connector_a: format!("{}/{}", assembly.id, a.id),
        connector_b: format!("{}/{}", assembly.id, b.id),
        strand_count: Some(conn.positions),
        length_nm: assembly.length_nm.map(fabric_model::Length::nm),
        connector_type: a.connector_type.clone(),
        medium: Some(format_medium(assembly.medium)),
        panel_id: None,
        panel_cross: None,
        binary_position_map: None,
    })
}

fn orient_ports<'a>(
    src_path: &'a str,
    dst_path: &'a str,
    devices: &'a LogicalDeviceIndex<'a>,
) -> Option<OrientedPorts<'a>> {
    let src = *devices.by_port.get(src_path)?;
    let dst = *devices.by_port.get(dst_path)?;
    if src.path == dst.path {
        return None;
    }

    let src_rank = orientation_rank(src);
    let dst_rank = orientation_rank(dst);
    let source_first =
        src_rank < dst_rank || (src_rank == dst_rank && src.path.as_str() <= dst.path.as_str());

    if source_first {
        Some(OrientedPorts {
            source_device: src.path.as_str(),
            target_device: dst.path.as_str(),
            source_port: src_path,
            target_port: dst_path,
            source_tier: src.tier.as_deref(),
            target_tier: dst.tier.as_deref(),
            source_rack: src.rack_id.as_deref(),
            target_rack: dst.rack_id.as_deref(),
        })
    } else {
        Some(OrientedPorts {
            source_device: dst.path.as_str(),
            target_device: src.path.as_str(),
            source_port: dst_path,
            target_port: src_path,
            source_tier: dst.tier.as_deref(),
            target_tier: src.tier.as_deref(),
            source_rack: dst.rack_id.as_deref(),
            target_rack: src.rack_id.as_deref(),
        })
    }
}

fn orient_physical_path(
    mut physical_path: Vec<LogicalPhysicalSegment>,
    already_source_to_target: bool,
) -> Vec<LogicalPhysicalSegment> {
    if already_source_to_target {
        return physical_path;
    }

    physical_path.reverse();
    for segment in &mut physical_path {
        std::mem::swap(&mut segment.connector_a, &mut segment.connector_b);
        if let Some(map) = &mut segment.binary_position_map {
            std::mem::swap(&mut map.from_lane, &mut map.to_lane);
            std::mem::swap(&mut map.from_positions, &mut map.to_positions);
        }
    }
    physical_path
}

fn first_cable_id(path: &[LogicalPhysicalSegment]) -> Option<String> {
    path.iter()
        .find(|segment| segment.kind == "cable")
        .and_then(|segment| segment.cable_id.clone())
}

fn logical_endpoint_path_key(path: &LogicalEndpointPath) -> String {
    format!(
        "{}\0{}\0{}\0{}",
        path.source_port, path.target_port, path.medium, path.strands
    )
}

/// Presentation ordering of display tiers (colors, sort order, and the
/// tie-break direction of switch-to-switch links). This is not a role oracle:
/// compute/switch/internal membership comes only from typed `node_kind`.
fn display_tier_rank(tier: Option<&str>) -> u8 {
    match tier {
        Some("compute") => 0,
        Some("leaf") => 1,
        Some("spine") => 2,
        Some("core") => 3,
        _ => 4,
    }
}

/// Logical links run from compute toward higher display tiers. Compute is
/// recognized by typed role; the label never makes a device compute.
fn orientation_rank(device: &MvDevice) -> u8 {
    if device.node_kind == fabric_model::schema::NodeKind::Compute {
        0
    } else {
        match display_tier_rank(device.tier.as_deref()) {
            0 => 4,
            rank => rank,
        }
    }
}

fn logical_link_sort(a: &LogicalLinkSummary, b: &LogicalLinkSummary) -> std::cmp::Ordering {
    let ar = (
        display_tier_rank(a.source_tier.as_deref()),
        display_tier_rank(a.target_tier.as_deref()),
    );
    let br = (
        display_tier_rank(b.source_tier.as_deref()),
        display_tier_rank(b.target_tier.as_deref()),
    );
    ar.cmp(&br)
        .then_with(|| b.port_count.cmp(&a.port_count))
        .then_with(|| a.source_device.cmp(&b.source_device))
        .then_with(|| a.target_device.cmp(&b.target_device))
}

/// Derivation tag carried by every public compact logical-link ID.
pub const LOGICAL_LINK_ID_DERIVATION: &str = "ll1";
const LOGICAL_LINK_ID_DOMAIN: &[u8] = b"computwin.viewer.logical-link\0v1\0";

type LogicalLinkDigest = fn(&[u8]) -> u64;

/// Canonical typed identity of one aggregated logical link (derivation `ll1`).
///
/// - Endpoints are exact materialized device paths (`MvDevice.path`).
/// - Direction: the source is the endpoint with the lower orientation rank
///   (typed compute first, then display tier order), ties broken by path; the
///   tuple is ordered, so (a, b) and (b, a) are distinct identities.
/// - Medium is the formatted cable medium of the logical connection.
/// - Aggregation: one identity covers every active port-level endpoint path
///   sharing the exact (source, target, medium) tuple.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct LogicalLinkIdentity {
    pub derivation: &'static str,
    pub source_device: String,
    pub target_device: String,
    pub medium: String,
}

impl LogicalLinkIdentity {
    fn new(source_device: &str, target_device: &str, medium: &str) -> Self {
        Self {
            derivation: LOGICAL_LINK_ID_DERIVATION,
            source_device: source_device.to_owned(),
            target_device: target_device.to_owned(),
            medium: medium.to_owned(),
        }
    }

    fn of(path: &LogicalEndpointPath) -> Self {
        Self::new(&path.source_device, &path.target_device, &path.medium)
    }

    /// Domain-separated, length-delimited (injective) tuple encoding.
    fn canonical_bytes(&self) -> Vec<u8> {
        let fields = [
            self.source_device.as_bytes(),
            self.target_device.as_bytes(),
            self.medium.as_bytes(),
        ];
        let mut bytes = Vec::with_capacity(
            LOGICAL_LINK_ID_DOMAIN.len() + fields.iter().map(|f| f.len() + 8).sum::<usize>(),
        );
        bytes.extend_from_slice(LOGICAL_LINK_ID_DOMAIN);
        for field in fields {
            bytes.extend_from_slice(&(field.len() as u64).to_be_bytes());
            bytes.extend_from_slice(field);
        }
        bytes
    }

    fn compact_id(&self, digest: LogicalLinkDigest) -> String {
        format!(
            "{LOGICAL_LINK_ID_DERIVATION}-{:016x}",
            digest(&self.canonical_bytes())
        )
    }
}

/// Typed failures at the logical-link identity boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogicalLinkIdError {
    /// Two distinct canonical tuples derived the same compact ID.
    Collision {
        id: String,
        first: LogicalLinkIdentity,
        second: LogicalLinkIdentity,
    },
    /// The ID is not a well-formed `ll1` compact identity.
    UnknownDerivation { id: String },
}

impl std::fmt::Display for LogicalLinkIdError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Collision { id, first, second } => write!(
                formatter,
                "logical link identity collision: compact id '{id}' derives from distinct \
                 tuples ({:?} -> {:?}, {:?}) and ({:?} -> {:?}, {:?})",
                first.source_device,
                first.target_device,
                first.medium,
                second.source_device,
                second.target_device,
                second.medium
            ),
            Self::UnknownDerivation { id } => write!(
                formatter,
                "unsupported logical link id format: found {id}, accepted \
                 {LOGICAL_LINK_ID_DERIVATION}-<16 lowercase hex>"
            ),
        }
    }
}

impl std::error::Error for LogicalLinkIdError {}

/// Whether `id` is a well-formed compact logical-link id: the one accepted
/// derivation tag, `-`, and 16 lowercase hex digits.
fn is_logical_link_id(id: &str) -> bool {
    id.strip_prefix(LOGICAL_LINK_ID_DERIVATION)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|hex| {
            hex.len() == 16 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

fn validate_logical_link_id_format(id: &str) -> std::result::Result<(), LogicalLinkIdError> {
    if is_logical_link_id(id) {
        Ok(())
    } else {
        Err(LogicalLinkIdError::UnknownDerivation { id: id.to_owned() })
    }
}

/// The single owner of logical-link identity: canonical tuples, their compact
/// IDs, and the per-path membership used by summary, detail, and view keys.
#[derive(Debug, Clone)]
struct LogicalLinkRegistry {
    links: Vec<(String, LogicalLinkIdentity)>,
    by_id: HashMap<String, usize>,
    path_links: Vec<usize>,
}

impl LogicalLinkRegistry {
    fn build(
        paths: &[LogicalEndpointPath],
        digest: LogicalLinkDigest,
    ) -> std::result::Result<Self, LogicalLinkIdError> {
        let mut links: Vec<(String, LogicalLinkIdentity)> = Vec::new();
        let mut by_id: HashMap<String, usize> = HashMap::new();
        let mut by_identity: HashMap<LogicalLinkIdentity, usize> = HashMap::new();
        let mut path_links = Vec::with_capacity(paths.len());
        for path in paths {
            let identity = LogicalLinkIdentity::of(path);
            let link = match by_identity.get(&identity) {
                Some(&link) => link,
                None => {
                    let id = identity.compact_id(digest);
                    if let Some(&existing) = by_id.get(&id) {
                        // Identical tuples were found through `by_identity`;
                        // reaching here means two distinct tuples collided.
                        return Err(LogicalLinkIdError::Collision {
                            id,
                            first: links[existing].1.clone(),
                            second: identity,
                        });
                    }
                    let link = links.len();
                    by_id.insert(id.clone(), link);
                    by_identity.insert(identity.clone(), link);
                    links.push((id, identity));
                    link
                }
            };
            path_links.push(link);
        }
        Ok(Self {
            links,
            by_id,
            path_links,
        })
    }

    fn len(&self) -> usize {
        self.links.len()
    }

    fn id(&self, link: usize) -> &str {
        &self.links[link].0
    }

    fn lookup(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    fn link_of_path(&self, path_index: usize) -> Result<usize> {
        self.path_links.get(path_index).copied().ok_or_else(|| {
            anyhow!("logical endpoint path {path_index} has no registered link identity")
        })
    }

    fn new_summary(&self, link: usize, path: &LogicalEndpointPath) -> LogicalLinkSummary {
        let (id, identity) = &self.links[link];
        LogicalLinkSummary::new(id.clone(), identity.clone(), path)
    }
}

impl LogicalLinkSummary {
    fn new(id: String, identity: LogicalLinkIdentity, path: &LogicalEndpointPath) -> Self {
        LogicalLinkSummary {
            source_device: identity.source_device.clone(),
            target_device: identity.target_device.clone(),
            id,
            identity,
            source_tier: path.source_tier.clone(),
            target_tier: path.target_tier.clone(),
            source_rack: path.source_rack.clone(),
            target_rack: path.target_rack.clone(),
            port_count: 0,
            total_strands: 0,
            media: vec![path.medium.clone()],
            sample_source_port: path.source_port.clone(),
            sample_target_port: path.target_port.clone(),
        }
    }
}

fn default_logical_link_digest(bytes: &[u8]) -> u64 {
    fnv1a64(bytes)
}

#[cfg(test)]
fn logical_link_id(source_device: &str, target_device: &str, medium: &str) -> String {
    LogicalLinkIdentity::new(source_device, target_device, medium)
        .compact_id(default_logical_link_digest)
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn path_length_nm(path: &[LogicalPhysicalSegment]) -> Result<Option<u64>> {
    let mut total = 0u64;
    let mut any = false;
    for seg in path {
        if seg.kind == "cable" {
            if let Some(length) = seg.length_nm {
                total = total.checked_add(length).ok_or_else(|| {
                    anyhow!("logical physical path length exceeds the u64 nanometer range")
                })?;
                any = true;
            }
        }
    }
    Ok(any.then_some(total))
}

fn exact_materialized_cable_display_by_mate_key(
    mv: &MaterializedView,
) -> Result<HashMap<&str, MaterializedCableDisplay<'_>>> {
    let public_ids = exact_materialized_cable_ids_by_mate_key(mv)?;
    let mut display_by_mate_key = HashMap::with_capacity(mv.cables.len());
    for cable in &mv.cables {
        let public_id = public_ids
            .get(cable.mate_key.as_str())
            .copied()
            .ok_or_else(|| {
                anyhow!(
                    "materialized cable mate key '{}' has no exact public cable identity",
                    cable.mate_key
                )
            })?;
        let length_nm = cable
            .length_m
            .map(|length_m| {
                fabric_model::numeric::positive_exact_length(length_m)
                    .map(fabric_model::Length::nm)
                    .ok_or_else(|| {
                        anyhow!(
                            "materialized cable '{}' length must be finite, positive, and exactly represent whole centimeters",
                            cable.id
                        )
                    })
            })
            .transpose()?;
        let previous = display_by_mate_key.insert(
            cable.mate_key.as_str(),
            MaterializedCableDisplay {
                public_id,
                length_nm,
            },
        );
        if previous.is_some() {
            anyhow::bail!(
                "duplicate materialized mate-key identity '{}'",
                cable.mate_key
            );
        }
    }
    Ok(display_by_mate_key)
}

fn logical_segments_from_route(
    route: &PhysicalRoute,
    materialized_cables: &HashMap<&str, MaterializedCableDisplay<'_>>,
) -> Result<Vec<LogicalPhysicalSegment>> {
    route
        .segments
        .iter()
        .map(|segment| -> Result<LogicalPhysicalSegment> {
            Ok(match segment {
                PhysicalRouteSegment::Cable {
                    mate_key,
                    role,
                    connector_a,
                    connector_b,
                    strand_count,
                    position_map,
                    length: authored_length,
                    connector_type,
                    medium,
                    ..
                } => {
                    let display = materialized_cables.get(mate_key.as_str()).ok_or_else(|| {
                        anyhow!(
                            "physical route mate key '{}' has no exact materialized cable identity",
                            mate_key
                        )
                    })?;
                    if let Some(authored_length) = authored_length {
                        anyhow::ensure!(
                            Some(authored_length.nm()) == display.length_nm,
                            "physical route mate key '{}' authored length {} disagrees with materialized cable '{}' display length {}",
                            mate_key,
                            authored_length,
                            display.public_id,
                            display.length_nm.map_or_else(
                                || "unknown".to_string(),
                                |nm| fabric_model::Length::from_nm(nm).to_string()
                            )
                        );
                    }
                    LogicalPhysicalSegment {
                        kind: "cable".to_string(),
                        role: role.as_str().to_string(),
                        cable_id: Some(display.public_id.to_string()),
                        connector_a: connector_a.to_string(),
                        connector_b: connector_b.to_string(),
                        strand_count: Some(*strand_count),
                        length_nm: display.length_nm,
                        connector_type: Some(connector_type.clone()),
                        medium: Some(format_medium(*medium)),
                        panel_id: None,
                        panel_cross: None,
        binary_position_map: position_map.clone(),
                    }
                }
                PhysicalRouteSegment::PanelCross {
                    panel_id,
                    connector_a,
                    connector_b,
                    front,
                    back,
                    medium,
                    ..
                } => {
                    LogicalPhysicalSegment {
                        kind: "panel_cross".to_string(),
                        role: "panel_cross".to_string(),
                        cable_id: None,
                        connector_a: connector_a.to_string(),
                        connector_b: connector_b.to_string(),
                        strand_count: None,
                        length_nm: None,
                        connector_type: None,
                        medium: Some(format_medium(*medium)),
                        panel_id: Some(panel_id.clone()),
                        binary_position_map: None,
                        panel_cross: Some(LogicalPanelCross {
                            format: PANEL_CROSS_FORMAT,
                            front: front.into(),
                            back: back.into(),
                        }),
                    }
                }
            })
        })
        .collect()
}

fn format_medium(medium: CableMedium) -> String {
    match medium {
        CableMedium::Fiber => "fiber".to_string(),
        CableMedium::Copper => "copper".to_string(),
    }
}

/// Build a lookup from each MaterializedView cable id (e.g.
/// `patch.src.DC.HALL.ROW_0.RACK_0.0006`, `trunk.…`, `patch.dst.…`) to
/// the exact stable graph `CableId` for that physical segment. GraphIR's
/// explicit segment-to-logical-domain registry performs failure expansion;
/// this boundary never chooses or exposes a representative segment.
pub(crate) fn build_mv_cable_to_graph(
    fabric: &FabricDef,
    mv: &MaterializedView,
    _idx: &DiagnosticConnectorIndex,
) -> Result<HashMap<String, fabric_graph::CableId>> {
    use fabric_graph::CableId;
    let mut map: HashMap<String, CableId> = HashMap::new();
    for conn in &fabric.connections {
        for cable_id in &conn.segment_cable_ids {
            map.insert(cable_id.clone(), CableId::from_name(cable_id));
        }
    }

    for cable in &mv.cables {
        if !map.contains_key(&cable.id) {
            return Err(anyhow::anyhow!(
                "public cable '{}' has no explicit logical connection membership",
                cable.id
            ));
        }
    }

    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_fabric(entry: &std::path::Path) -> FabricDef {
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            entry,
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap_or_else(|error| {
            panic!("native design {} must compile: {error:#}", entry.display())
        });
        let (_seal, db) =
            fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap()
    }

    #[test]
    fn binary_shuffle_viewer_keeps_exact_traversal_positions_in_both_directions() {
        let fixture_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/binary-cable-shuffle");
        let staged = tempfile::tempdir().unwrap();
        for file in ["design.v", "design.json", "devices.json"] {
            std::fs::copy(fixture_dir.join(file), staged.path().join(file)).unwrap();
        }
        let manifest = std::fs::read_to_string(staged.path().join("design.json"))
            .unwrap()
            .replace(
                "\"constraints\": [\n ]",
                "\"constraints\": [\"constraints.tcl\"]",
            )
            .replace(
                "\"constraints\": []",
                "\"constraints\": [\"constraints.tcl\"]",
            );
        std::fs::write(staged.path().join("design.json"), manifest).unwrap();
        std::fs::write(
            staged.path().join("constraints.tcl"),
            "set_property RT_REACHABILITY_TERMINALS [concat [get_pins -glob {left_first/f0\\[*\\]}] [get_pins -glob {right_first/f0\\[*\\]}]] [create_network_domain first]\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins -glob {left_second/f0\\[*\\]}] [get_pins -glob {right_second/f0\\[*\\]}]] [create_network_domain second]\n",
        )
        .unwrap();
        let path = staged.path().join("design.v");
        let fabric = build_fabric(&path);
        let mv = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
        for state in [
            crate::state::AppState::from_fabric(fabric).unwrap(),
            crate::state::AppState::from_materialized_view(mv).unwrap(),
        ] {
            let topology = state.logical_topology(LogicalQueryLimit(10)).unwrap();
            let mut observed = 0;
            for link in &topology.links {
                let detail = state.logical_link_detail(&link.id).unwrap().unwrap();
                for connection in detail.connections {
                    let segment = connection
                        .physical_path
                        .iter()
                        .find(|s| s.binary_position_map.is_some())
                        .unwrap();
                    let map = segment.binary_position_map.as_ref().unwrap();
                    let expected = if segment.connector_a.starts_with("z_first") {
                        [1, 2, 0, 3]
                    } else {
                        [2, 0, 1, 3]
                    };
                    assert_eq!(map.to_lane, expected[map.from_lane as usize]);
                    assert_eq!(
                        map.from_positions,
                        [map.from_lane as u16, map.from_lane as u16 + 4]
                    );
                    assert_eq!(
                        map.to_positions,
                        [map.to_lane as u16, map.to_lane as u16 + 4]
                    );
                    let reversed = orient_physical_path(vec![segment.clone()], false);
                    let inverse = reversed[0].binary_position_map.as_ref().unwrap();
                    assert_eq!(inverse.from_positions, map.to_positions);
                    assert_eq!(inverse.to_positions, map.from_positions);
                    assert_eq!(inverse.from_lane, map.to_lane);
                    assert_eq!(inverse.to_lane, map.from_lane);
                    observed += 1;
                }
            }
            assert_eq!(observed, 8);
        }
    }

    fn assert_diagnostic_rendering_authority(value: &serde_json::Value) {
        assert!(
            value.get("connector_profile_authority").is_none(),
            "legacy connector-only field must not hide projection authority: {value}"
        );
        let authority = value
            .get("diagnostic_rendering_authority")
            .expect("diagnostic rendering authority field");
        assert_eq!(authority["evidence_level"], "diagnostic");
        assert_eq!(
            authority["checked_connector_profile_commitment"],
            serde_json::Value::Bool(false)
        );
        assert_eq!(
            authority["checked_materialized_projection_commitment"],
            serde_json::Value::Bool(false)
        );
        assert_eq!(
            authority["connector_profile_source"],
            "current_process_default"
        );
    }

    fn native_fixture(name: &str) -> FabricDef {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        build_fabric(
            &root
                .join("tests/fixtures/verilog")
                .join(name)
                .join("design.v"),
        )
    }

    fn materialized_native_fixture(name: &str) -> (FabricDef, MaterializedView) {
        let fabric = native_fixture(name);
        let materialized = fabric_engine::materialization::materialize(&fabric, Default::default())
            .unwrap_or_else(|error| panic!("native fixture {name} must materialize: {error:#}"));
        (fabric, materialized)
    }

    /// Eight 100G lanes in two four-lane MPO8 faces joining one computer to
    /// one switch: direct (two shared MPO8 cables) or through lane panels
    /// (patch, one LC trunk per lane, patch).
    fn expanded_lane_trace_fixture(through_panels: bool) -> (FabricDef, MaterializedView) {
        materialized_native_fixture(if through_panels {
            "lane-trace-panels"
        } else {
            "lane-trace-direct"
        })
    }

    /// Native connectors carry authored cable identities, so public ids equal
    /// mate keys. Dropping them (and the producer origins that cite them)
    /// makes materialization assign locale-encoded public ids, which keeps the
    /// internal-mate-key boundary observable.
    fn without_authored_cable_ids(fabric: &mut FabricDef) {
        fabric.source_origins = None;
        for connector in &mut fabric.connectors {
            connector.authored_cable_id = None;
        }
    }

    /// One NIC to one switch port through patch, trunk and patch cables.
    fn single_panel_route_fixture() -> (FabricDef, MaterializedView) {
        materialized_native_fixture("single-panel-route")
    }

    fn physical_cable_ids(path: &[LogicalPhysicalSegment]) -> Vec<String> {
        path.iter()
            .filter(|segment| segment.kind == "cable")
            .filter_map(|segment| segment.cable_id.clone())
            .collect()
    }

    fn identity_cable_map(route: &PhysicalRoute) -> HashMap<&str, MaterializedCableDisplay<'_>> {
        route
            .segments
            .iter()
            .filter_map(|segment| match segment {
                PhysicalRouteSegment::Cable {
                    mate_key,
                    length: Some(length),
                    ..
                } => Some((
                    mate_key.as_str(),
                    MaterializedCableDisplay {
                        public_id: mate_key.as_str(),
                        length_nm: Some(length.nm()),
                    },
                )),
                PhysicalRouteSegment::Cable { length: None, .. } => {
                    panic!("test identity map requires an exact cable length")
                }
                PhysicalRouteSegment::PanelCross { .. } => None,
            })
            .collect()
    }

    fn logical_cable_segment_with_length(length_nm: u64) -> LogicalPhysicalSegment {
        LogicalPhysicalSegment {
            kind: "cable".to_string(),
            role: "direct".to_string(),
            cable_id: Some("cable".to_string()),
            connector_a: "a".to_string(),
            connector_b: "b".to_string(),
            strand_count: Some(8),
            length_nm: Some(length_nm),
            connector_type: Some("Mpo8".to_string()),
            medium: Some("fiber".to_string()),
            panel_id: None,
            panel_cross: None,
            binary_position_map: None,
        }
    }

    #[test]
    fn logical_path_length_overflow_fails_closed() {
        let path = [
            logical_cable_segment_with_length(u64::MAX),
            logical_cable_segment_with_length(1),
        ];
        let error = path_length_nm(&path).expect_err("overflow must not saturate a display total");
        assert!(error.to_string().contains("u64 nanometer range"), "{error}");
    }

    #[test]
    fn logical_projection_never_saturates_exact_counts() {
        let forbidden = ["saturating", "_"].concat();
        assert!(
            !include_str!("logical.rs").contains(&forbidden),
            "logical projection must reject count overflow instead of silently saturating"
        );
    }

    fn long_panel_chain(
        panel_count: u32,
    ) -> (
        std::sync::Arc<FabricDef>,
        DiagnosticConnectorIndex,
        ConnectionDef,
        fabric_model::connector_id::ConnectorId,
    ) {
        assert!(panel_count > 0);
        let src = "DC.SRC.node.nic0";
        let dst = "DC.DST.leaf.p0";
        let first_front = panel_connector_id("DC.PANEL_0", 0, PanelSide::Front).to_string();
        let last_panel_id = format!("DC.PANEL_{}", panel_count - 1);
        let last_back = panel_connector_id(&last_panel_id, 0, PanelSide::Back).to_string();
        let start_id = fabric_model::connector_id::direct(src, &first_front);
        let start_id_for_trace = start_id.clone();
        let mut fabric = FabricDef::default();
        let mut connectors = vec![ConnectorDef {
            authored_cable_id: None,
            id: start_id,
            connector_type: "Mpo8".into(),
            bind_port: Some(src.into()),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some("chain-cable-0".into()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(1.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        }];
        for panel_index in 0..panel_count {
            let panel_id = format!("DC.PANEL_{panel_index}");
            fabric.panels.push(fabric_model::PatchPanelDef {
                front_ports: None,
                back_ports: None,
                geometry: None,
                row_layout: None,
                id: panel_id.clone(),
                rack_id: "DC.RACK".into(),
                positions: 1,
                connector_type: "Mpo8".into(),
                panel_type: "pass-through".into(),
                label: None,
                position_3d: None,
                height_u: Some(1),
                tray: None,
                part: None,
                modules: Vec::new(),
                accessories: Vec::new(),
                template: None,
                wiring: Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
                front_connector: Some("Mpo8".into()),
                back_connector: Some("Mpo8".into()),
                back_positions: Some(1),
            });
            for (side, cable_index) in [
                (PanelSide::Front, panel_index),
                (PanelSide::Back, panel_index + 1),
            ] {
                connectors.push(ConnectorDef {
                    authored_cable_id: None,
                    id: panel_connector_id(&panel_id, 0, side),
                    connector_type: "Mpo8".into(),
                    bind_port: None,
                    parent: Some(panel_id.clone()),
                    parent_index: Some(0),
                    position: None,
                    mate_key: Some(format!("chain-cable-{cable_index}")),
                    bundle_name: None,
                    label: None,
                    label_positions: None,
                    length_m: Some(1.0),
                    part: None,
                    medium: Some(CableMedium::Fiber),
                });
            }
        }

        connectors.push(ConnectorDef {
            authored_cable_id: None,
            id: fabric_model::connector_id::direct(&last_back, dst),
            connector_type: "Mpo8".into(),
            bind_port: Some(dst.into()),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some(format!("chain-cable-{panel_count}")),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(1.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        });

        fabric.connectors = connectors;
        let connection = ConnectionDef {
            src_path: src.into(),
            dst_path: dst.into(),
            positions: 8,
            length_nm: Some(
                fabric_model::Length::from_cm(u64::from(panel_count + 1) * 100).unwrap(),
            ),
            length_unknown: None,
            cable_name: None,
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some("chain-cable-0".into()),
            polarity: None,
            segment_cable_ids: Vec::new(),
        };
        fabric.connections.push(connection.clone());
        let fabric = std::sync::Arc::new(fabric);
        let index = DiagnosticConnectorIndex::diagnose_fabric_using_current_process_defaults(
            std::sync::Arc::clone(&fabric),
        )
        .expect("valid long-chain diagnostic index");
        (fabric, index, connection, start_id_for_trace)
    }

    fn assert_asymmetric_panel_ports(materialized: &MaterializedView) {
        assert_eq!(materialized.panels.len(), 2);
        for panel in &materialized.panels {
            assert_eq!(panel.positions, 2);
            assert_eq!(panel.front_connector.as_deref(), Some("Mpo8"));
            assert_eq!(panel.back_connector.as_deref(), Some("LcDuplex"));
            assert_eq!(panel.back_positions, Some(8));
            assert_eq!(panel.ports_front.len(), 2);
            assert_eq!(panel.ports_back.len(), 8);
            assert!(panel.ports_back.iter().any(|port| port.ends_with("/b7")));
        }
    }

    fn logical_test_node(
        device_type: &str,
        tier: Option<&str>,
        coordinates: (Option<f64>, Option<f64>, Option<f64>),
    ) -> LogicalNode {
        LogicalNode {
            path: "DC.RACK.device".into(),
            name: "device".into(),
            device_type: device_type.into(),
            node_kind: if device_type == "compute" {
                fabric_model::schema::NodeKind::Compute
            } else {
                fabric_model::schema::NodeKind::Switch
            },
            tier: tier.map(str::to_string),
            rack_id: Some("DC.RACK".into()),
            x: coordinates.0,
            y: coordinates.1,
            z: coordinates.2,
        }
    }

    #[test]
    fn logical_materialized_view_arranges_absent_positions_only_as_diagrams() {
        let nodes = vec![logical_test_node(
            "switch",
            Some("leaf"),
            (None, None, None),
        )];
        let before = serde_json::to_value(&nodes).unwrap();
        let view = logical_materialized_view(&nodes, &[]).unwrap();
        assert_eq!(view.nodes.len(), 1);
        assert_eq!(
            serde_json::to_value(&view.nodes[0]).unwrap()["position_kind"],
            "diagram"
        );
        assert_eq!(serde_json::to_value(&nodes).unwrap(), before);
        assert_eq!(
            serde_json::to_value(&view).unwrap(),
            serde_json::to_value(logical_materialized_view(&nodes, &[]).unwrap()).unwrap()
        );
    }

    #[test]
    fn logical_diagram_preserves_known_positions_and_is_independent_of_input_order() {
        let known = logical_test_node("compute", None, (Some(7.0), Some(2.0), Some(-3.0)));
        let mut absent = logical_test_node("compute", None, (None, None, None));
        absent.path = "DC.RACK.other".into();
        let mut nodes = vec![absent, known];
        let view = logical_materialized_view(&nodes, &[]).unwrap();
        let physical = view
            .nodes
            .iter()
            .find(|n| n.path == "DC.RACK.device")
            .unwrap();
        assert_eq!(physical.position_kind, PositionKind::Materialized);
        assert_eq!(
            (
                physical.position.x,
                physical.position.y,
                physical.position.z
            ),
            (7.0, 2.0, -3.0)
        );
        let diagram = view
            .nodes
            .iter()
            .find(|n| n.path == "DC.RACK.other")
            .unwrap();
        assert_eq!(diagram.position_kind, PositionKind::Diagram);
        assert!(diagram.position.x > physical.position.x);
        nodes.reverse();
        assert_eq!(
            serde_json::to_value(&view).unwrap(),
            serde_json::to_value(logical_materialized_view(&nodes, &[]).unwrap()).unwrap()
        );
    }

    #[test]
    fn native_unpositioned_devices_keep_logical_membership_and_unknown_coordinates() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fabric = build_fabric(&root.join("tests/fixtures/verilog/direct/design.v"));
        let state = crate::state::AppState::from_fabric(fabric).unwrap();
        let before = serde_json::to_value(state.materialized()).unwrap();
        let topology = state
            .logical_topology(LogicalQueryLimit::default())
            .unwrap();
        assert_eq!(topology.nodes.len(), 2);
        assert_eq!(topology.links.len(), 1);
        assert!(topology
            .nodes
            .iter()
            .all(|n| n.x.is_none() && n.y.is_none() && n.z.is_none()));
        let endpoints: BTreeSet<_> = [
            topology.links[0].source_device.as_str(),
            topology.links[0].target_device.as_str(),
        ]
        .into_iter()
        .collect();
        assert_eq!(endpoints, BTreeSet::from(["left", "right"]));
        let view = serde_json::to_value(&topology.materialized).unwrap();
        assert!(view["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["position_kind"] == "diagram"));
        assert_eq!(view["cables"][0]["geometry_kind"], "diagram");
        assert_eq!(serde_json::to_value(state.materialized()).unwrap(), before);
    }

    #[test]
    fn logical_materialized_view_rejects_nonfinite_positions() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let node = logical_test_node("compute", None, (Some(value), Some(1.0), Some(2.0)));
            assert!(logical_materialized_view(&[node], &[]).is_err());
        }
    }

    #[test]
    fn logical_materialized_view_rejects_partial_position_evidence() {
        let error = logical_materialized_view(
            &[logical_test_node(
                "switch",
                Some("leaf"),
                (Some(1.0), None, Some(3.0)),
            )],
            &[],
        )
        .expect_err("logical rendering must not fill missing coordinate axes");

        assert!(error.to_string().contains("missing y"), "{error:#}");
    }

    #[test]
    fn logical_materialized_view_rejects_missing_required_switch_tier() {
        let error = logical_materialized_view(
            &[logical_test_node(
                "switch",
                None,
                (Some(1.0), Some(2.0), Some(3.0)),
            )],
            &[],
        )
        .expect_err("logical rendering must not fabricate a generic switch tier");

        assert!(error.to_string().contains("explicit tier"), "{error:#}");
    }

    #[test]
    fn logical_topology_propagates_missing_position_evidence() {
        // Native Verilog authors no device coordinates, so the fixture
        // supplies one exact source position and then drops it from the
        // projection: rendering must reject that disagreement.
        let (mut fabric, _) = expanded_lane_trace_fixture(false);
        fabric.computes[0].position_3d = Some(fabric_model::PositionDef {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        });
        let mut materialized =
            fabric_engine::materialization::materialize(&fabric, Default::default())
                .expect("materialize positioned fixture");
        let missing = materialized
            .devices
            .iter_mut()
            .find(|device| device.device_type == "compute")
            .expect("fixture compute device");
        assert!(
            missing.position.is_some(),
            "fixture compute carries its source position"
        );
        let missing_path = missing.path.clone();
        missing.position = None;
        let error = fabric_engine::physical_routes::diagnose_source_rendering_context(
            fabric,
            std::sync::Arc::new(materialized),
            Default::default(),
        )
        .expect_err("rendering context must reject missing source projection geometry");

        assert!(error.to_string().contains(&missing_path), "{error:#}");
        assert!(error.to_string().contains("position"), "{error:#}");
    }

    #[test]
    fn asymmetric_panel_ports_match_in_normal_base_and_streaming_materialization() {
        let (fabric, normal) = expanded_lane_trace_fixture(true);
        assert_asymmetric_panel_ports(&normal);

        let base = fabric_engine::materialization::materialize_base_only(&fabric)
            .expect("materialize base view");
        assert_asymmetric_panel_ports(&base);
    }

    #[test]
    fn panel_traversal_is_cycle_bounded_not_depth_bounded() {
        let panel_count = 17;
        let (_fabric, idx, connection, start_id) = long_panel_chain(panel_count);
        let trace = diagnose_physical_route_from_connector(&idx, &start_id, 0, 1)
            .expect("visited-set traversal must reach the endpoint through every panel");
        let trace = trace.route_for_diagnostic_rendering();
        assert_eq!(trace.end_port, connection.dst_path);
        let trace_ids = identity_cable_map(&trace);
        let path = logical_segments_from_route(&trace, &trace_ids)
            .expect("test route has an explicit identity for every cable");
        assert_eq!(physical_cable_ids(&path).len(), 18);

        let route = diagnose_physical_route_for_connection(&idx, 0)
            .expect("connection route must traverse every panel");
        let route = route.route_for_diagnostic_rendering();
        let route_ids = identity_cable_map(&route);
        let path = logical_segments_from_route(&route, &route_ids)
            .expect("test route has an explicit identity for every cable");
        assert_eq!(physical_cable_ids(&path).len(), 18);
        assert_eq!(path.len(), 35);

        assert!(diagnose_physical_route_from_connector(&idx, &start_id, 0, 0,).is_err());
        assert!(diagnose_physical_route_from_connector(&idx, &start_id, 0, 3,).is_err());
    }

    #[test]
    fn missing_panel_wiring_is_corruption_not_straight_through() {
        let (mut fabric, _) = expanded_lane_trace_fixture(true);
        fabric.panels[0].wiring = None;

        let shared_error = fabric_engine::physical_routes::diagnose_physical_routes(
            std::sync::Arc::new(fabric.clone()),
        )
        .expect_err("shared validator must reject missing panel wiring");
        assert!(matches!(
            shared_error.reason,
            fabric_engine::physical_routes::PhysicalRouteFailure::MissingPanelWiring
        ));
        let shared_message = shared_error.to_string();
        let state_error = crate::state::AppState::from_fabric(fabric)
            .err()
            .expect("state construction must reject missing panel wiring");
        assert!(format!("{state_error:#}").contains(&shared_message));
        assert_eq!(
            state_error.downcast_ref::<fabric_engine::physical_routes::PhysicalRouteError>(),
            Some(&shared_error)
        );
    }

    #[test]
    fn native_state_accepts_the_shared_valid_breakout_fixture() {
        let fabric = native_fixture("panel-racks");

        fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
            fabric.clone(),
        ))
        .expect("shared validation accepts the valid route");
        crate::state::AppState::from_fabric(fabric)
            .expect("native state accepts the same valid route");
    }

    #[test]
    fn native_state_fails_closed_on_the_shared_unbound_route_fixture() {
        let mut fabric = native_fixture("panel-racks");
        fabric
            .connectors
            .iter_mut()
            .rev()
            .find(|connector| {
                connector.bind_port.as_deref() == Some("DC/HALL/ROW_0/SRC_RACK/sw/p3")
            })
            .expect("external terminal connector")
            .bind_port = None;

        let shared_error = fabric_engine::physical_routes::diagnose_physical_routes(
            std::sync::Arc::new(fabric.clone()),
        )
        .expect_err("shared validator must reject the malformed route");
        assert!(matches!(
            shared_error.reason,
            fabric_engine::physical_routes::PhysicalRouteFailure::UnboundTermination
        ));
        let native_error = crate::state::AppState::from_fabric(fabric)
            .err()
            .expect("native state must reject the same malformed physical input");
        assert!(
            format!("{native_error:#}").contains("unbound connector"),
            "{native_error:#}"
        );
    }

    #[test]
    fn missing_port_metadata_never_fabricates_lane_zero_of_one() {
        let connection = ConnectionDef {
            src_path: "DC.SRC.node.custom-port".into(),
            dst_path: "DC.DST.leaf.custom-port".into(),
            positions: 8,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some("missing-port-metadata".into()),
            polarity: None,
            segment_cable_ids: Vec::new(),
        };
        let connector = ConnectorDef {
            authored_cable_id: None,
            id: fabric_model::connector_id::direct(&connection.src_path, &connection.dst_path),
            connector_type: "Mpo8".into(),
            bind_port: None,
            parent: None,
            parent_index: None,
            position: None,
            mate_key: connection.mate_key.clone(),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(1.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        };
        let peer = ConnectorDef {
            authored_cable_id: None,
            id: fabric_model::connector_id::direct(&connection.dst_path, &connection.src_path),
            connector_type: "Mpo8".into(),
            bind_port: Some(connection.dst_path.clone()),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: connection.mate_key.clone(),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(1.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        };
        let mut fabric = FabricDef::default();
        fabric.connectors = vec![connector, peer];
        fabric.connections.push(connection);
        let error =
            fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(fabric))
                .expect_err("missing source metadata must not fabricate lane zero");
        assert!(matches!(
            error.reason,
            fabric_engine::physical_routes::PhysicalRouteFailure::MissingSourceConnector { .. }
        ));
    }

    #[test]
    fn grouped_direct_logical_lanes_have_exact_physical_segments() {
        let (fabric, mv) = expanded_lane_trace_fixture(false);
        let idx = fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
            fabric.clone(),
        ))
        .expect("valid direct physical routes");
        let materialized_cables = exact_materialized_cable_display_by_mate_key(&mv)
            .expect("unique exact materialized cable identities and lengths");
        let paths = fabric
            .connections
            .iter()
            .enumerate()
            .map(
                |(connection_index, _)| -> Result<Vec<LogicalPhysicalSegment>> {
                    let route = diagnose_physical_route_for_connection(&idx, connection_index)?;
                    logical_segments_from_route(
                        route.route_for_diagnostic_rendering(),
                        &materialized_cables,
                    )
                },
            )
            .collect::<Result<Vec<_>>>()
            .expect("all direct lane routes must resolve exactly");

        assert_eq!(paths.len(), 8);
        assert!(paths
            .iter()
            .flatten()
            .all(|segment| segment.role != "logical"));
        assert!(paths.iter().all(|path| physical_cable_ids(path).len() == 1));
        assert_eq!(physical_cable_ids(&paths[0]), physical_cable_ids(&paths[3]));
        assert_eq!(physical_cable_ids(&paths[4]), physical_cable_ids(&paths[7]));
    }

    #[test]
    fn materialized_cable_display_join_rejects_ambiguous_connector_keys() {
        let (_fabric, mut mv) = expanded_lane_trace_fixture(false);
        let mut duplicate = mv.cables[0].clone();
        duplicate.id = "distinct-public-id".to_string();
        let duplicated_mate_key = duplicate.mate_key.clone();
        mv.cables.push(duplicate);

        let error = exact_materialized_cable_display_by_mate_key(&mv)
            .expect_err("one mate key cannot select two materialized cable rows");
        assert!(error.to_string().contains(&duplicated_mate_key), "{error}");
        assert!(
            error
                .to_string()
                .contains("duplicate materialized mate-key"),
            "{error}"
        );
    }

    #[test]
    fn logical_segment_display_join_rejects_missing_materialized_identity() {
        let (fabric, mv) = expanded_lane_trace_fixture(false);
        let idx =
            fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(fabric))
                .expect("valid direct physical routes");
        let route =
            diagnose_physical_route_for_connection(&idx, 0).expect("first exact physical route");
        let route = route.route_for_diagnostic_rendering();
        let missing_mate_key = route
            .segments
            .iter()
            .find_map(PhysicalRouteSegment::mate_key)
            .expect("route has one cable segment")
            .to_string();
        let mut materialized_cables = exact_materialized_cable_display_by_mate_key(&mv)
            .expect("unique exact materialized cable identities and lengths");
        materialized_cables.remove(missing_mate_key.as_str());

        let error = logical_segments_from_route(route, &materialized_cables)
            .expect_err("a missing exact materialized cable join must fail closed");
        assert!(error.to_string().contains(&missing_mate_key), "{error}");
        assert!(
            error.to_string().contains("materialized cable identity"),
            "{error}"
        );
    }

    #[test]
    fn exact_segment_stamping_rejects_missing_materialized_cable_identity() {
        let (fabric, mut mv) = expanded_lane_trace_fixture(false);
        let missing = mv.cables.remove(0);

        let error =
            fabric_engine::physical_routes::diagnose_physical_routes_with_materialized_segments(
                fabric, &mv,
            )
            .expect_err("missing public cable identity must fail closed");

        assert!(error.to_string().contains(&missing.mate_key), "{error}");
        assert!(
            error.to_string().contains("materialized cable identity"),
            "{error}"
        );
    }

    #[test]
    fn grouped_breakout_logical_lanes_select_distinct_physical_trunks() {
        let (fabric, mv) = expanded_lane_trace_fixture(true);
        let idx = fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
            fabric.clone(),
        ))
        .expect("valid breakout physical routes");
        let materialized_cables = exact_materialized_cable_display_by_mate_key(&mv)
            .expect("unique exact materialized cable identities and lengths");
        let paths = fabric
            .connections
            .iter()
            .enumerate()
            .map(
                |(connection_index, _)| -> Result<Vec<LogicalPhysicalSegment>> {
                    let route = diagnose_physical_route_for_connection(&idx, connection_index)?;
                    logical_segments_from_route(
                        route.route_for_diagnostic_rendering(),
                        &materialized_cables,
                    )
                },
            )
            .collect::<Result<Vec<_>>>()
            .expect("all breakout lane routes must resolve exactly");

        let mut trunks = HashSet::new();
        for path in &paths {
            assert!(path.iter().all(|segment| segment.role != "logical"));
            assert_eq!(physical_cable_ids(path).len(), 3);
            let trunk = path
                .iter()
                .find(|segment| segment.role == "trunk")
                .and_then(|segment| segment.cable_id.clone())
                .expect("lane-aware traversal must select one trunk");
            trunks.insert(trunk);
        }
        assert_eq!(trunks.len(), 8);
    }

    #[test]
    fn materialized_only_state_recovers_all_exact_lane_peers_and_paths() {
        let (_fabric, mv) = expanded_lane_trace_fixture(true);
        let state = crate::state::AppState::from_materialized_view(mv)
            .expect("load materialized-only grouped lane state");
        assert!(state.fabric.connections.is_empty());
        assert!(state
            .fabric
            .transceivers
            .iter()
            .all(|transceiver| transceiver.capacity_bps == 800_000_000_000));
        assert!(state.fabric.transceivers.iter().all(|transceiver| {
            fabric_model::breakout::lane_rate_for_connector_types(
                transceiver.capacity_bps,
                &transceiver.connector_types,
                &fabric_model::breakout::default_connector_catalog(),
            )
            .is_ok_and(|rate| {
                rate == fabric_model::breakout::ExactBpsRate::new(100_000_000_000, 1).unwrap()
            })
        }));

        let compute = fabric_engine::detail::diagnose_compute_detail(
            "SRC/node",
            state.diagnostic_rendering_context(),
        )
        .expect("build compute detail")
        .expect("materialized-only compute detail");
        assert_diagnostic_rendering_authority(
            &serde_json::to_value(&compute).expect("serialize compute detail authority"),
        );
        assert_eq!(compute.nics.len(), 8);
        for lane in 0..8 {
            assert_eq!(
                compute.nics[lane].connected_to,
                Some(format!("DST/leaf/p{lane}"))
            );
            assert_eq!(compute.nics[lane].cable_ids.len(), 3);
        }

        let topology = state
            .logical_topology(LogicalQueryLimit(10))
            .expect("trace materialized-only logical topology");
        assert_diagnostic_rendering_authority(
            &serde_json::to_value(&topology).expect("serialize logical topology authority"),
        );
        assert_eq!(topology.total_port_links, 8);
        assert_eq!(topology.links.len(), 1);
        assert_eq!(topology.links[0].port_count, 8);
        let detail = state
            .logical_link_detail(&topology.links[0].id)
            .expect("trace materialized-only logical link detail")
            .expect("materialized-only logical link detail");
        assert_diagnostic_rendering_authority(
            &serde_json::to_value(&detail).expect("serialize logical detail authority"),
        );
        assert_eq!(detail.connections.len(), 8);
        for lane in 0..8 {
            let expected_source = format!("SRC/node/nic{lane}");
            let expected_target = format!("DST/leaf/p{lane}");
            let connection = detail
                .connections
                .iter()
                .find(|connection| connection.source_port == expected_source)
                .expect("every logical lane appears after materialized-only reload");
            assert_eq!(connection.target_port, expected_target);
            assert_eq!(connection.strands, 2);
            assert_eq!(physical_cable_ids(&connection.physical_path).len(), 3);
            assert!(connection
                .physical_path
                .iter()
                .all(|segment| segment.role != "logical"));
        }
    }

    #[test]
    fn materialized_only_breakout_route_does_not_infer_missing_back_face_type() {
        let (_fabric, mut materialized) = expanded_lane_trace_fixture(true);
        for panel in &mut materialized.panels {
            panel.back_connector = None;
        }

        let error = match crate::state::AppState::from_materialized_view(materialized) {
            Ok(_) => panic!("sparse connector rows must not mint missing panel face declarations"),
            Err(error) => error,
        };
        let error = format!("{error:#}");
        assert!(
            error.contains("missing its explicit back connector type"),
            "{error}"
        );
    }

    #[test]
    fn materialized_only_logical_routes_display_exact_cable_lengths_without_authored_copyback() {
        let (_fabric, mv) = expanded_lane_trace_fixture(false);
        let expected_length_nm_by_id = mv
            .cables
            .iter()
            .map(|cable| {
                (
                    cable.id.clone(),
                    fabric_model::numeric::positive_exact_length(cable.length_m.unwrap())
                        .map(fabric_model::Length::nm)
                        .expect("fixture materialized cable length is exact"),
                )
            })
            .collect::<HashMap<_, _>>();

        let state = crate::state::AppState::from_materialized_view(mv)
            .expect("load materialized-only direct-route state");
        assert!(
            state
                .fabric
                .connectors
                .iter()
                .all(|connector| connector.length_m.is_none()),
            "materialized display lengths must not become authored connector evidence"
        );

        let topology = state
            .logical_topology(LogicalQueryLimit(10))
            .expect("trace materialized-only logical topology");
        let detail = state
            .logical_link_detail(&topology.links[0].id)
            .expect("trace materialized-only logical link detail")
            .expect("materialized-only logical link detail");
        assert!(!detail.connections.is_empty());

        for connection in detail.connections {
            let cable_segments = connection
                .physical_path
                .iter()
                .filter(|segment| segment.kind == "cable")
                .collect::<Vec<_>>();
            assert!(!cable_segments.is_empty());
            let mut expected_total_nm = 0u64;
            for segment in cable_segments {
                let cable_id = segment
                    .cable_id
                    .as_deref()
                    .expect("physical cable segment has an exact public identity");
                let expected_length_nm = expected_length_nm_by_id
                    .get(cable_id)
                    .copied()
                    .expect("logical segment identifies one materialized cable");
                assert_eq!(segment.length_nm, Some(expected_length_nm));
                expected_total_nm = expected_total_nm
                    .checked_add(expected_length_nm)
                    .expect("fixture route length fits u64");
            }
            assert_eq!(connection.total_length_nm, Some(expected_total_nm));
        }
    }

    #[test]
    fn materialized_reload_accepts_persisted_position_labels_without_reinventing_a_template() {
        let mut fabric = native_fixture("panel-racks");
        let labeled_id = fabric.connectors[0].id.clone();
        let expected_capacity = fabric.connectors[0]
            .connector_type
            .parse::<fabric_model::ConnectorType>()
            .expect("fixture connector type")
            .position_count();
        let expected_last_label = format!("AUTHORED-{}", expected_capacity - 1);
        fabric.connectors[0].label = Some("AUTHORED".to_string());
        fabric.connectors[0].label_positions = Some("{label}-{pos}".to_string());
        let materialized = fabric_engine::materialization::materialize(&fabric, Default::default())
            .expect("materialize labels");
        let labels = materialized
            .connectors
            .iter()
            .find(|connector| connector.id == labeled_id)
            .and_then(|connector| connector.position_labels.as_ref())
            .expect("authored labels are persisted");
        assert_eq!(labels.len(), usize::from(expected_capacity));
        assert_eq!(labels.first().map(String::as_str), Some("AUTHORED-0"));
        assert_eq!(
            labels.last().map(String::as_str),
            Some(expected_last_label.as_str())
        );

        crate::state::AppState::from_materialized_view(materialized)
            .expect("shape-valid persisted labels must survive materialized-only reload");
    }

    #[test]
    fn materialized_reload_preserves_interleaved_switch_and_compute_order() {
        let fabric = native_fixture("panel-racks");
        let mut materialized =
            fabric_engine::materialization::materialize(&fabric, Default::default())
                .expect("materialize fixture");
        let switch = materialized
            .devices
            .iter()
            .find(|device| device.device_type == "switch")
            .expect("fixture switch")
            .clone();
        let computes = materialized
            .devices
            .iter()
            .filter(|device| device.device_type == "compute")
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(computes.len(), 2);
        materialized.devices = vec![computes[0].clone(), switch, computes[1].clone()];

        let state = crate::state::AppState::from_materialized_view(materialized)
            .expect("materialized-only reload must follow exact interleaved device order");
        assert_eq!(
            state
                .materialized()
                .devices
                .iter()
                .map(|device| device.device_type.as_str())
                .collect::<Vec<_>>(),
            vec!["compute", "switch", "compute"]
        );
    }

    #[test]
    fn panel_routed_public_segments_remain_distinct_but_cut_one_failure_domain() {
        let (fabric, _) = single_panel_route_fixture();
        let state = crate::state::AppState::from_fabric_with_reachability_scope(
            fabric,
            fabric_graph::ReachabilityScopeContract::Global,
        )
        .expect("build exact expanded viewer state with an explicit test scope");
        let materialized_cables = exact_materialized_cable_display_by_mate_key(&state.materialized)
            .expect("unique exact materialized cable identities and lengths");
        let route = diagnose_physical_route_for_connection(state.diagnostic_connector_index(), 0)
            .expect("trace panel-routed logical connection");
        let path = logical_segments_from_route(
            route.route_for_diagnostic_rendering(),
            &materialized_cables,
        )
        .expect("route cable identities and lengths are materialized exactly");
        let public_ids = physical_cable_ids(&path);
        assert_eq!(public_ids.len(), 3, "expected patch/trunk/patch route");

        let graph_ids = public_ids
            .iter()
            .map(|public_id| {
                state
                    .graph_cable_id_for_public_id(public_id)
                    .expect("every public segment must have exact graph identity")
            })
            .collect::<HashSet<_>>();
        assert_eq!(
            graph_ids.len(),
            3,
            "each physical segment keeps its exact stable identity"
        );
        let graph = state.graph().expect("build simulation graph");
        let cut_sets = graph_ids
            .iter()
            .map(|&id| {
                graph
                    .fail_cable(id)
                    .expect("mapped public segment must exist in GraphIR")
                    .edges
            })
            .collect::<Vec<_>>();
        assert!(
            !cut_sets[0].is_empty(),
            "segment cut must affect graph edges"
        );
        assert!(cut_sets.windows(2).all(|pair| pair[0] == pair[1]));
    }

    #[test]
    fn public_cable_lookup_rejects_a_misspelled_segment_id() {
        let (fabric, _) = single_panel_route_fixture();
        let state = crate::state::AppState::from_fabric_with_reachability_scope(
            fabric,
            fabric_graph::ReachabilityScopeContract::Global,
        )
        .expect("build exact expanded viewer state with an explicit test scope");
        let public_id = state
            .materialized
            .cables
            .first()
            .expect("materialized public cable")
            .id
            .clone();
        assert!(state.graph_cable_id_for_public_id(&public_id).is_ok());

        let misspelled = format!("{public_id}x");
        assert!(
            matches!(
                state.graph_cable_id_for_public_id(&misspelled),
                Err(crate::state::CableResolutionError::PublicCableNotFound { cable_id })
                    if cable_id == misspelled
            ),
            "unknown public IDs must not be hashed into possible no-op cuts"
        );
    }

    #[test]
    fn viewer_state_rejects_cables_without_explicit_authored_identity() {
        // Native public cable ids are the authored identities, so an internal
        // mate key can never stand in for a public id: construction fails
        // closed when a traced segment lacks its authored identity.
        let (mut fabric, _) = single_panel_route_fixture();
        without_authored_cable_ids(&mut fabric);
        let error = match crate::state::AppState::from_fabric_with_reachability_scope(
            fabric,
            fabric_graph::ReachabilityScopeContract::Global,
        ) {
            Ok(_) => panic!("cables without authored identity must not build viewer state"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains("lacks explicit authored identity"),
            "{error}"
        );
    }

    #[test]
    fn direct_public_cable_resolves_to_a_nonempty_graph_failure_domain() {
        let (fabric, _) = expanded_lane_trace_fixture(false);
        let state = crate::state::AppState::from_fabric_with_reachability_scope(
            fabric,
            fabric_graph::ReachabilityScopeContract::Global,
        )
        .expect("build exact direct viewer state with an explicit test scope");
        let public_id = state
            .materialized
            .cables
            .first()
            .expect("direct public cable")
            .id
            .clone();
        let graph_id = state
            .graph_cable_id_for_public_id(&public_id)
            .expect("direct public cable must resolve exactly");
        let graph = state.graph().expect("build direct simulation graph");

        assert!(!graph
            .fail_cable(graph_id)
            .expect("mapped public segment must exist in GraphIR")
            .edges
            .is_empty());
    }

    #[test]
    fn expanded_fabric_without_authoritative_scope_cannot_build_a_lazy_graph() {
        let (fabric, _) = expanded_lane_trace_fixture(false);
        let state = crate::state::AppState::from_fabric(fabric)
            .expect("exact expanded detail remains viewable without simulation evidence");

        let error = match state.graph() {
            Ok(_) => panic!("unscoped viewer state must not manufacture GraphIR evidence"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("no authoritative persisted reachability scope"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn exact_segment_stamping_is_prefix_and_order_independent() {
        let (fabric, mut mv) = single_panel_route_fixture();
        let opaque_ids = ["opaque-zeta", "opaque-alpha", "opaque-middle"];
        assert_eq!(mv.cables.len(), opaque_ids.len());
        for (cable, opaque_id) in mv.cables.iter_mut().zip(opaque_ids) {
            cable.id = opaque_id.to_string();
        }
        mv.cables.reverse();
        let connector_index =
            fabric_engine::physical_routes::diagnose_physical_routes_with_materialized_segments(
                fabric, &mv,
            )
            .unwrap();
        let fabric = connector_index.fabric_for_diagnostic_rendering();

        let actual = fabric.connections[0]
            .segment_cable_ids
            .iter()
            .cloned()
            .collect::<HashSet<_>>();
        let expected = opaque_ids
            .into_iter()
            .map(str::to_string)
            .collect::<HashSet<_>>();
        assert_eq!(actual, expected);
        assert_eq!(fabric.connections[0].cable_name, None);
    }

    #[test]
    fn materialized_only_state_does_not_enable_unproven_simulation() {
        let (_fabric, mv) = single_panel_route_fixture();
        let public_id = mv.cables.first().expect("materialized cable").id.clone();
        let state = crate::state::AppState::from_materialized_view(mv)
            .expect("load materialized-only state for detail queries");

        assert!(
            matches!(
                state.graph_cable_id_for_public_id(&public_id),
                Err(crate::state::CableResolutionError::SimulationUnavailable { .. })
            ),
            "materialized-only input has no exact logical ConnectionDef provenance"
        );
    }

    fn noncanonical_switch_view() -> MaterializedView {
        let mut fabric = FabricDef::new("viewer-port-traceability");
        fabric.add_rack(fabric_model::RackDef {
            id: "opaque-rack-owner".into(),
            row: None,
            position: None,
            position_3d: Some(fabric_model::PositionDef::default()),
            rack_type: "test".into(),
            template: None,
            part: None,
            rotation_udeg: None,
            orientation: None,
            envelope_mm: None,
        });
        fabric.add_switch(fabric_model::SwitchDef {
            name: "leaf".into(),
            path: "DC.RACK.leaf".into(),
            tier: "edge-leaf".into(),
            num_ports: 2,
            ports: vec![
                fabric_model::PortDef {
                    index: 0,
                    path: "DC.RACK.leaf.fabric-A".into(),
                    direction: fabric_model::PortDirection::Down,
                },
                fabric_model::PortDef {
                    index: 1,
                    path: "DC.RACK.leaf.uplink-Z".into(),
                    direction: fabric_model::PortDirection::Up,
                },
            ],
            height_u: Some(1),
            ..fabric_model::SwitchDef::default()
        });
        fabric.graph_hierarchy = vec![
            fabric_model::GraphHierarchyNodeDef {
                local_id: "rack-owner".into(),
                path: "opaque-rack-owner".into(),
                parent_path: None,
                kind: fabric_model::schema::NodeKind::Rack,
                logical_plane_ordinal: None,
                sibling_order: 0,
                traversal_order: 0,
            },
            fabric_model::GraphHierarchyNodeDef {
                local_id: "leaf".into(),
                path: "DC.RACK.leaf".into(),
                parent_path: Some("opaque-rack-owner".into()),
                kind: fabric_model::schema::NodeKind::Switch,
                logical_plane_ordinal: None,
                sibling_order: 0,
                traversal_order: 1,
            },
        ];
        fabric_engine::materialization::materialize(&fabric, Default::default())
            .expect("materialize custom ports")
    }

    fn identity_test_view(paths: &[&str]) -> MaterializedView {
        let mut view = noncanonical_switch_view();
        let template = view.devices[0].clone();
        view.devices = paths
            .iter()
            .map(|path| {
                let mut device = template.clone();
                device.path = (*path).into();
                device.name = (*path).into();
                device.ports.clear();
                device.num_ports = 0;
                device
            })
            .collect();
        view
    }

    fn identity_test_path(source: &str, target: &str, medium: &str) -> LogicalEndpointPath {
        LogicalEndpointPath {
            source_device: source.into(),
            target_device: target.into(),
            source_port: format!("{source}.p0"),
            target_port: format!("{target}.p0"),
            source_tier: Some("edge-leaf".into()),
            target_tier: Some("edge-leaf".into()),
            source_rack: None,
            target_rack: None,
            strands: 2,
            medium: medium.into(),
            cable_name: None,
            bundle_name: None,
            mate_key: None,
            total_length_nm: None,
            physical_path: Vec::new(),
        }
    }

    fn test_authority() -> DiagnosticRenderingAuthority {
        crate::state::AppState::from_materialized_view(noncanonical_switch_view())
            .expect("reload test view")
            .diagnostic_rendering_context()
            .diagnostic_rendering_authority()
    }

    fn colliding_digest(_: &[u8]) -> u64 {
        0x0123_4567_89ab_cdef
    }

    #[test]
    fn rt047_injected_digest_collision_fails_with_both_witnesses() {
        let view = identity_test_view(&["DC.a", "DC.b", "DC.c"]);
        let paths = [
            identity_test_path("DC.a", "DC.b", "fiber"),
            identity_test_path("DC.a", "DC.c", "fiber"),
        ];
        let result = logical_topology_from_paths_with_digest(
            &paths,
            &view,
            LogicalQueryLimit::default(),
            test_authority(),
            colliding_digest,
        );
        let error = match result {
            Ok(topology) => panic!(
                "distinct logical tuples sharing a compact digest were merged into {} link(s)",
                topology.total_links
            ),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains("logical link identity collision"), "{error}");
        for witness in ["DC.b", "DC.c"] {
            assert!(
                error.contains(witness),
                "missing witness {witness}: {error}"
            );
        }
    }

    #[test]
    fn rt059_logical_membership_follows_typed_node_kind_not_tier_text() {
        // A typed switch labelled with an internal-looking tier stays in the
        // scale-out logical index.
        let mut view = noncanonical_switch_view();
        view.devices[0].tier = Some("gpu".into());
        let index = LogicalDeviceIndex::build(&view).expect("exact logical device index");
        assert!(
            index.by_port.contains_key("DC.RACK.leaf.fabric-A"),
            "tier text 'gpu' must not hide a typed switch"
        );

        // A typed GPU/NVSwitch labelled as a leaf stays internal.
        for kind in [
            fabric_model::schema::NodeKind::Gpu,
            fabric_model::schema::NodeKind::NvSwitch,
        ] {
            let mut view = noncanonical_switch_view();
            view.devices[0].tier = Some("leaf".into());
            view.devices[0].node_kind = kind.clone();
            let index = LogicalDeviceIndex::build(&view).expect("exact logical device index");
            assert!(
                index.by_port.is_empty(),
                "{kind:?} labelled 'leaf' must remain internal"
            );
        }

        // Non-device kinds are rejected rather than guessed.
        let mut view = noncanonical_switch_view();
        view.devices[0].node_kind = fabric_model::schema::NodeKind::Rack;
        let error = match LogicalDeviceIndex::build(&view) {
            Ok(_) => panic!("a rack-kind device must not enter the logical index"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains("impossible viewer device node_kind"),
            "{error}"
        );
    }

    #[test]
    fn rt047_canonical_tuple_encoding_is_not_delimiter_ambiguous() {
        assert_ne!(
            logical_link_id("x\ny", "z", "fiber"),
            logical_link_id("x", "y\nz", "fiber"),
            "newline-joined tuples must not share a logical identity"
        );
        assert_ne!(
            logical_link_id("DC.a", "DC.b", "fiber"),
            logical_link_id("DC.b", "DC.a", "fiber"),
            "endpoint order is part of the oriented identity"
        );
    }

    #[test]
    fn rt047_derivation_vectors_are_stable() {
        // Independently computed: FNV-1a-64 over the domain-separated,
        // u64-big-endian length-prefixed (source, target, medium) tuple.
        for ((source, target, medium), expected) in [
            (("DC.a", "DC.b", "fiber"), "ll1-9137bc8bb0cebf00"),
            (
                ("DC.SRC.node", "DC.DST.leaf", "fiber"),
                "ll1-0809a635c65e03c2",
            ),
            (("", "", ""), "ll1-fa4bcc7f41c7d4d4"),
        ] {
            assert_eq!(logical_link_id(source, target, medium), expected);
        }
    }

    #[test]
    fn rt047_other_and_malformed_ids_are_rejected_not_looked_up() {
        let (_fabric, mv) = expanded_lane_trace_fixture(false);
        let state = crate::state::AppState::from_materialized_view(mv).expect("reload");
        for id in [
            "ll-0123456789abcdef",
            "ll2-0123456789abcdef",
            "ll1-0123456789ABCDEF",
            "ll1-0123456789abcde",
            "ll1-0123456789abcdef0",
            "ll3-0123456789abcdef",
            "ll1_0123456789abcdef",
            "",
        ] {
            let error = state
                .logical_link_detail(id)
                .expect_err("unknown derivations must be rejected");
            assert!(
                matches!(
                    error.downcast_ref::<LogicalLinkIdError>(),
                    Some(LogicalLinkIdError::UnknownDerivation { .. })
                ),
                "{id:?}: {error:#}"
            );
        }
        assert!(state
            .logical_link_detail("ll1-0000000000000000")
            .expect("well-formed unknown id")
            .is_none());
    }

    #[test]
    fn rt047_api_routes_round_trip_the_published_identity() {
        use axum::extract::{Path, Query, State};
        use axum::http::StatusCode;
        let (_fabric, mv) = expanded_lane_trace_fixture(true);
        let state = crate::server::ReadonlyServerState {
            legacy: Some(crate::state::AppState::from_materialized_view(mv).expect("reload")),
            term: None,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let response = crate::api::get_logical(
                State(state.clone()),
                Query(crate::api::LogicalQuery::default()),
            )
            .await
            .expect("GET /api/logical");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let topology: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let links = topology["links"].as_array().unwrap();
            assert!(!links.is_empty());
            for link in links {
                let id = link["id"].as_str().unwrap();
                let detail =
                    crate::api::get_logical_link(State(state.clone()), Path(id.to_string()))
                        .await
                        .expect("GET /api/logical/link/{id} for a published id")
                        .0;
                assert_eq!(detail.summary.id, id);
                assert_eq!(
                    serde_json::to_value(&detail.summary.identity).unwrap(),
                    link["identity"]
                );
            }
            for other in [
                "ll-0123456789abcdef",
                "ll2-0123456789abcdef",
                "ll3-0123456789abcdef",
            ] {
                assert_eq!(
                    crate::api::get_logical_link(State(state.clone()), Path(other.into()))
                        .await
                        .map(|_| ())
                        .unwrap_err(),
                    StatusCode::BAD_REQUEST,
                    "{other} is an unknown derivation, not a lookup miss"
                );
            }
            assert_eq!(
                crate::api::get_logical_link(State(state), Path("ll1-0000000000000000".into()))
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                StatusCode::NOT_FOUND
            );
        });
    }

    #[test]
    fn panel_cross_segments_serialize_side_labeled_metadata() {
        let (_fabric, mv) = expanded_lane_trace_fixture(true);
        let state = crate::state::AppState::from_materialized_view(mv).expect("reload");
        let topology = state
            .logical_topology(LogicalQueryLimit::default())
            .expect("logical topology");
        let mut crossings = 0;
        for link in &topology.links {
            let detail = state
                .logical_link_detail(&link.id)
                .expect("detail")
                .expect("published id resolves");
            for connection in &detail.connections {
                for segment in &connection.physical_path {
                    let value = serde_json::to_value(segment).unwrap();
                    if segment.kind != "panel_cross" {
                        assert!(value.get("panel_cross").is_none(), "{value}");
                        continue;
                    }
                    crossings += 1;
                    assert!(value["strand_count"].is_null(), "{value}");
                    assert!(value["connector_type"].is_null(), "{value}");
                    let cross = &value["panel_cross"];
                    assert_eq!(cross["format"], PANEL_CROSS_FORMAT);
                    assert_eq!(cross["format"], "computwin.panel-cross/v1");
                    let ends = BTreeSet::from([
                        segment.connector_a.as_str(),
                        segment.connector_b.as_str(),
                    ]);
                    let faces = BTreeSet::from([
                        cross["front"]["connector"].as_str().unwrap(),
                        cross["back"]["connector"].as_str().unwrap(),
                    ]);
                    assert_eq!(ends, faces, "oriented ends are the side-labeled faces");
                    for side in ["front", "back"] {
                        let face = &cross[side];
                        assert!(face["connector_type"].is_string(), "{value}");
                        assert!(
                            face["position"].as_u64().unwrap()
                                < face["position_capacity"].as_u64().unwrap()
                        );
                        assert!(face["active_pairs"].as_u64().unwrap() > 0);
                    }
                }
            }
        }
        assert!(crossings > 0, "fixture must exercise panel crossings");
    }

    #[test]
    fn rt047_summary_detail_and_view_keys_share_one_exact_identity() {
        for through_panels in [false, true] {
            let (_fabric, mv) = expanded_lane_trace_fixture(through_panels);
            let state = crate::state::AppState::from_materialized_view(mv).expect("reload");
            let topology = state
                .logical_topology(LogicalQueryLimit::default())
                .expect("logical topology");
            assert!(!topology.links.is_empty());
            for link in &topology.links {
                assert_eq!(link.identity.derivation, LOGICAL_LINK_ID_DERIVATION);
                assert_eq!(link.identity.source_device, link.source_device);
                assert_eq!(link.identity.target_device, link.target_device);
                assert!(link.media.contains(&link.identity.medium));
                assert_eq!(
                    link.id,
                    logical_link_id(
                        &link.identity.source_device,
                        &link.identity.target_device,
                        &link.identity.medium
                    )
                );
                let view_keys = topology
                    .materialized
                    .cables
                    .iter()
                    .filter(|cable| cable.id == link.id)
                    .collect::<Vec<_>>();
                assert_eq!(view_keys.len(), 1, "one browser key per identity");
                assert_eq!(view_keys[0].source, link.identity.source_device);
                assert_eq!(view_keys[0].target, link.identity.target_device);

                let detail = state
                    .logical_link_detail(&link.id)
                    .expect("detail")
                    .expect("published id resolves");
                assert_eq!(detail.summary.identity, link.identity);
                assert_eq!(detail.summary.port_count, link.port_count);
                assert_eq!(detail.connections.len() as u32, link.port_count);
                for connection in &detail.connections {
                    assert!(connection.id.starts_with(&format!("{}:", link.id)));
                    assert_eq!(connection.medium, link.identity.medium);
                }
                let value = serde_json::to_value(&detail.summary).unwrap();
                assert_eq!(
                    value["identity"]["source_device"],
                    link.source_device.as_str()
                );
                assert_eq!(value["identity"]["derivation"], "ll1");
            }
        }
    }

    #[test]
    fn materialized_reload_uses_exact_ports_instead_of_path_heuristics() {
        let state = crate::state::AppState::from_materialized_view(noncanonical_switch_view())
            .expect("reload exact device ports");
        let switch = state
            .fabric
            .switches
            .iter()
            .find(|switch| switch.path == "DC.RACK.leaf")
            .expect("reconstructed switch");

        assert_eq!(switch.tier, "edge-leaf");
        assert_eq!(switch.ports.len(), 2);
        assert_eq!(switch.ports[0].path, "DC.RACK.leaf.fabric-A");
        assert_eq!(switch.ports[0].direction, fabric_model::PortDirection::Down);
        assert_eq!(switch.ports[1].path, "DC.RACK.leaf.uplink-Z");
        assert_eq!(switch.ports[1].direction, fabric_model::PortDirection::Up);
        assert_eq!(switch.height_u, Some(1));
    }

    #[test]
    fn logical_port_owner_index_does_not_accept_a_misleading_device_prefix() {
        let view = noncanonical_switch_view();
        let index = LogicalDeviceIndex::build(&view).expect("exact logical device index");

        assert_eq!(
            index
                .by_port
                .get("DC.RACK.leaf.fabric-A")
                .map(|device| device.path.as_str()),
            Some("DC.RACK.leaf")
        );
        assert!(
            !index
                .by_port
                .contains_key("DC.RACK.leaf.fabric-A.trailing-segment"),
            "a delimiter-prefixed display path is not an authored PortDef identity"
        );
    }

    #[test]
    fn materialized_reload_rejects_missing_switch_tier() {
        let mut view = noncanonical_switch_view();
        view.devices[0].tier = None;

        let error = match crate::state::AppState::from_materialized_view(view) {
            Ok(_) => panic!("switch tier must never default during reload"),
            Err(error) => error.to_string(),
        };

        assert!(
            error.contains("requires an explicit nonempty tier"),
            "{error}"
        );
    }

    #[test]
    fn materialized_reload_preserves_unknown_height_without_physical_geometry() {
        let mut view = noncanonical_switch_view();
        view.devices[0].height_u = None;
        view.devices[0].rack_id = None;
        view.devices[0].position = None;
        let state = crate::state::AppState::from_materialized_view(view)
            .expect("unplaced unknown-height inventory remains reloadable");
        assert_eq!(state.fabric.switches[0].height_u, None);
        assert!(state.fabric.switches[0].position_3d.is_none());
        assert!(state.fabric.device_geometry.is_empty());
        let layout = fabric_viewer_core::layout::compute_layout(&state.materialized);
        assert!(layout.devices.is_empty());
        assert_eq!(layout.unplaced_devices.len(), 1);
        assert_eq!(layout.unplaced_devices[0].path, "DC.RACK.leaf");
    }

    #[test]
    fn materialized_reload_rejects_rack_assignment_without_height() {
        let mut view = noncanonical_switch_view();
        view.devices[0].height_u = None;
        let error = match crate::state::AppState::from_materialized_view(view) {
            Ok(_) => panic!("rack assignment requires a known height"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("requires a positive height_u"), "{error}");
    }

    #[test]
    fn materialized_reload_rejects_zero_device_height() {
        let mut view = noncanonical_switch_view();
        view.devices[0].height_u = Some(0);

        let error = match crate::state::AppState::from_materialized_view(view) {
            Ok(_) => panic!("device height must be positive during reload"),
            Err(error) => error.to_string(),
        };

        assert!(error.contains("requires a positive height_u"), "{error}");
    }

    #[test]
    fn materialized_reload_rejects_port_count_and_duplicate_indices() {
        let mut count_mismatch = noncanonical_switch_view();
        count_mismatch.devices[0].ports.pop();
        let count_error = match crate::state::AppState::from_materialized_view(count_mismatch) {
            Ok(_) => panic!("declared port count must match exact records"),
            Err(error) => error.to_string(),
        };
        assert!(count_error.contains("declares 2 ports"), "{count_error}");

        let mut index_mismatch = noncanonical_switch_view();
        index_mismatch.devices[0].ports[1].index = index_mismatch.devices[0].ports[0].index;
        let index_error = match crate::state::AppState::from_materialized_view(index_mismatch) {
            Ok(_) => panic!("port indices must be 0-based ordinals within their bank"),
            Err(error) => error.to_string(),
        };
        assert!(
            index_error.contains("interface port record 1 has index 0, expected 1"),
            "{index_error}"
        );
    }
}
