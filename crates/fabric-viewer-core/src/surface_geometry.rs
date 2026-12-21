//! World-space hardware surfaces projected by the engine for a passive renderer.

use std::collections::HashMap;

use fabric_model::{
    device_geometry::{DeviceGeometry, GeometryBox},
    MaterializedView, MvDevice, MvPatchPanel, MvTransceiver, PositionDef,
};
use serde::Serialize;

/// A modeled render envelope. Parent/index retain physical ownership independently
/// of labels and do not create graph connectors for empty sockets.
#[derive(Debug, Clone, Serialize)]
pub struct HardwareSurface {
    pub kind: &'static str,
    pub parent_id: String,
    pub index: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connector_type: Option<String>,
    pub bounds: GeometryBox,
}

pub(crate) struct SurfaceContext<'a> {
    transceivers: HashMap<&'a str, Vec<&'a MvTransceiver>>,
    anchors: HashMap<(&'a str, u32), PositionDef>,
    port_anchors: HashMap<&'a str, PositionDef>,
    panel_anchors: HashMap<String, PositionDef>,
}

fn world(origin: PositionDef, offset: PositionDef) -> PositionDef {
    PositionDef {
        x: origin.x + offset.x,
        y: origin.y + offset.y,
        z: origin.z + offset.z,
    }
}

fn surface(
    kind: &'static str,
    parent: &str,
    index: u32,
    position: PositionDef,
    size: [f64; 3],
    connector_type: Option<&str>,
) -> HardwareSurface {
    HardwareSurface {
        kind,
        parent_id: parent.into(),
        index,
        connector_type: connector_type.map(str::to_owned),
        bounds: GeometryBox {
            center: position,
            size: PositionDef {
                x: size[0],
                y: size[1],
                z: size[2],
            },
        },
    }
}

impl<'a> SurfaceContext<'a> {
    pub fn new(mv: &'a MaterializedView) -> Self {
        let mut transceivers: HashMap<&str, Vec<&MvTransceiver>> = HashMap::new();
        for t in &mv.transceivers {
            if let Some(device) = t.device_path.as_deref() {
                transceivers.entry(device).or_default().push(t);
            }
        }
        let mut anchors = HashMap::new();
        let mut port_anchors = HashMap::new();
        let mut panel_anchors = HashMap::new();
        for c in &mv.connectors {
            if let Some(position) = c.position {
                if let Some(port) = c.bind_port.as_deref() {
                    port_anchors.insert(port, position);
                }
                if let (Some(parent), Some(index)) = (c.parent.as_deref(), c.parent_index) {
                    anchors.insert((parent, index), position);
                }
                if matches!(c.id, fabric_model::connector_id::ConnectorId::PanelFace(_)) {
                    panel_anchors.insert(c.id.to_string(), position);
                }
            }
        }
        Self {
            transceivers,
            anchors,
            port_anchors,
            panel_anchors,
        }
    }

    pub fn device(
        &self,
        device: &MvDevice,
        geometry: Option<&DeviceGeometry>,
    ) -> Vec<HardwareSurface> {
        let (Some(origin), Some(g)) = (device.position, geometry) else {
            return Vec::new();
        };
        let mut result = Vec::new();
        let cage_width = g.cage_span(g.port_count);
        let cage_height = g.port_row_pitch_m.min(0.03);
        if let Some(transceivers) = self.transceivers.get(device.path.as_str()) {
            let mut populated_ports = std::collections::HashSet::new();
            for t in transceivers {
                let Some(index) = t.port_index else {
                    continue;
                };
                let Some(offset) = g.port_offset(index, g.port_count) else {
                    continue;
                };
                populated_ports.insert(index);
                let center = world(origin, offset);
                result.push(surface(
                    "port",
                    &device.path,
                    index,
                    center,
                    [cage_width * 0.96, cage_height * 0.90, 0.001],
                    None,
                ));
                result.push(surface(
                    "transceiver",
                    &t.id,
                    index,
                    center,
                    [cage_width * 0.88, cage_height * 0.75, 0.002],
                    None,
                ));
                let faces = t.connectors.len() as u32;
                for face in 0..faces {
                    let Some(offset) = g.connector_offset(index, g.port_count, face, faces) else {
                        continue;
                    };
                    let center = self
                        .anchors
                        .get(&(t.id.as_str(), face))
                        .copied()
                        .unwrap_or_else(|| world(origin, offset));
                    result.push(surface(
                        "connector",
                        &t.id,
                        face,
                        center,
                        [
                            (cage_width / faces as f64 * 0.68).min(0.012),
                            (cage_height * 0.5).min(0.012),
                            0.004,
                        ],
                        t.connector_types.get(face as usize).map(String::as_str),
                    ));
                }
            }
            for index in 0..g.port_count {
                if populated_ports.contains(&index) {
                    continue;
                }
                let Some(offset) = g.port_offset(index, g.port_count) else {
                    continue;
                };
                let center = device
                    .ports
                    .iter()
                    .find(|p| p.index == index)
                    .and_then(|port| self.port_anchors.get(port.path.as_str()).copied())
                    .unwrap_or_else(|| world(origin, offset));
                result.push(surface(
                    "port",
                    &device.path,
                    index,
                    center,
                    [cage_width * 0.90, cage_height * 0.75, 0.002],
                    None,
                ));
            }
        } else {
            for port in &device.ports {
                let Some(offset) = g.port_offset(port.index, device.num_ports) else {
                    continue;
                };
                let center = self
                    .port_anchors
                    .get(port.path.as_str())
                    .copied()
                    .unwrap_or_else(|| world(origin, offset));
                result.push(surface(
                    "port",
                    &device.path,
                    port.index,
                    center,
                    [cage_width * 0.90, cage_height * 0.75, 0.002],
                    None,
                ));
            }
        }
        result
    }

    pub fn panel(&self, panel: &MvPatchPanel) -> Vec<HardwareSurface> {
        let (Some(origin), Some(g)) = (panel.position_3d, panel.geometry) else {
            return Vec::new();
        };
        let mut result = Vec::new();
        for (front, count, side, connector_type) in [
            (
                true,
                panel.positions,
                fabric_model::connector_id::PanelSide::Front,
                panel
                    .front_connector
                    .as_deref()
                    .unwrap_or(&panel.connector_type),
            ),
            (
                false,
                panel.back_positions.unwrap_or(panel.positions),
                fabric_model::connector_id::PanelSide::Back,
                panel
                    .back_connector
                    .as_deref()
                    .unwrap_or(&panel.connector_type),
            ),
        ] {
            let columns = g.positions_per_row.unwrap_or(count).min(count);
            if columns == 0 {
                continue;
            }
            let pitch = g.port_span_m / columns as f64;
            for index in 0..count {
                // Ordered schedules declare one profile per position (RT-ARCH-107).
                let connector_type = if front {
                    panel.front_connector_type_at(index)
                } else {
                    panel.back_connector_type_at(index)
                }
                .unwrap_or(connector_type);
                let id = fabric_model::connector_id::panel_face(&panel.id, index, side);
                let center = match self.panel_anchors.get(&id.to_string()).copied() {
                    Some(anchor) => anchor,
                    None => {
                        let Some(offset) = g.connector_offset(index, count, front) else {
                            continue;
                        };
                        world(origin, offset)
                    }
                };
                result.push(surface(
                    "connector",
                    &id.to_string(),
                    index,
                    center,
                    [
                        (pitch * 0.78).min(0.012),
                        (g.row_pitch_m * 0.6).min(0.012),
                        0.002,
                    ],
                    Some(connector_type),
                ));
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::device_geometry::DeviceGeometry;
    use fabric_model::materialized::{MvDevice, MvPatchPanel, MvTransceiver, PanelPortIndexing};
    use fabric_model::schema::NodeKind;
    use fabric_model::{PanelGeometry, PortDef, PortDirection};

    fn empty_materialized_view() -> MaterializedView {
        MaterializedView {
            source_origins: None,
            internal_topology: None,
            device_geometry: Default::default(),
            device_rack_placements: Default::default(),
            faceplate_labels: Default::default(),
            rack_elevation_absences: Default::default(),
            rack_equipment: Vec::new(),
            units: "m".to_string(),
            racks: Vec::new(),
            panels: Vec::new(),
            devices: Vec::new(),
            connectors: Vec::new(),
            cables: Vec::new(),
            cable_assemblies: Vec::new(),
            binary_cable_position_maps: Default::default(),
            strands: Vec::new(),
            bundles: Vec::new(),
            cable_classes: Default::default(),
            cable_overrides: Vec::new(),
            trunk_overrides: Vec::new(),
            trunk_groups: Vec::new(),
            bom: Vec::new(),
            transceivers: Vec::new(),
            facility: None,
            pathways: Vec::new(),
            cable_routes: Vec::new(),
            power_domains: Vec::new(),
            route_policies: Vec::new(),
            constraint_results: Vec::new(),
        }
    }

    #[test]
    fn partially_populated_device_retains_empty_port_cages() {
        let mut mv = empty_materialized_view();
        let dev_path = "DC/rack/leaf".to_string();
        let ports: Vec<PortDef> = (0..32)
            .map(|index| PortDef {
                index,
                path: format!("{dev_path}/p{index}"),
                direction: PortDirection::Up,
            })
            .collect();
        mv.devices.push(MvDevice {
            hardware_facts: None,
            path: dev_path.clone(),
            name: "leaf".into(),
            device_type: "switch".into(),
            node_kind: NodeKind::Switch,
            tier: Some("leaf".into()),
            rack_id: Some("DC/rack".into()),
            num_ports: 32,
            ports: ports.clone(),
            nvlink_ports: Vec::new(),
            position: Some(PositionDef {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            }),
            height_u: Some(1),
            part: None,
        });
        for index in 0..4u32 {
            mv.transceivers.push(MvTransceiver {
                id: format!("{dev_path}/xcvr{index}"),
                catalog_ref: None,
                form_factor: Some("OSFP".into()),
                capacity_bps: 800_000_000_000,
                bind_port: ports[index as usize].path.clone(),
                connectors: vec![format!("{dev_path}/xcvr{index}#0")],
                connector_types: vec!["Mpo8".into()],
                connector_lane_ports: Vec::new(),
                device_path: Some(dev_path.clone()),
                port_index: Some(index),
                port_label: None,
                part: None,
            });
        }
        let geometry = DeviceGeometry::resolve(None, 32, 0.44, 0.044, 1, 0.375);
        let ctx = SurfaceContext::new(&mv);
        let surfaces = ctx.device(&mv.devices[0], Some(&geometry));
        let port_indices: std::collections::BTreeSet<u32> = surfaces
            .iter()
            .filter(|s| s.kind == "port")
            .map(|s| s.index)
            .collect();
        let xcvr_indices: std::collections::BTreeSet<u32> = surfaces
            .iter()
            .filter(|s| s.kind == "transceiver")
            .map(|s| s.index)
            .collect();
        assert_eq!(xcvr_indices, (0..4).collect());
        assert_eq!(port_indices, (0..32).collect());
    }

    #[test]
    fn panel_surfaces_handle_zero_capacity_geometry_without_panicking() {
        let mv = empty_materialized_view();
        let ctx = SurfaceContext::new(&mv);
        let panel = MvPatchPanel {
            row_layout: None,
            port_indexing: PanelPortIndexing::Ordered,
            geometry: Some(PanelGeometry {
                width_m: 0.48,
                height_m: 0.044,
                depth_m: 0.25,
                port_span_m: 0.4,
                row_pitch_m: 0.02,
                center_z_offset_m: 0.0,
                positions_per_row: Some(0),
            }),
            id: "rack/panel".into(),
            rack_id: "rack".into(),
            positions: 4,
            connector_type: "Mpo12".into(),
            front_connector: None,
            back_connector: None,
            panel_type: "patch".into(),
            label: None,
            back_positions: Some(0),
            wiring: None,
            position_3d: Some(PositionDef::default()),
            height_u: Some(1),
            tray: None,
            ports_front: Vec::new(),
            ports_back: Vec::new(),
        };
        assert!(ctx.panel(&panel).is_empty());
    }
}
