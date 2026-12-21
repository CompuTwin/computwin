use serde::Serialize;
use std::collections::BTreeMap;

use fabric_model::schema::NodeKind;
use fabric_model::MaterializedView;

/// Top-level layout response for the read-only viewer.
#[derive(Debug, Clone, Serialize)]
pub struct LayoutResponse {
    pub racks: Vec<RackLayout>,
    pub devices: Vec<DeviceLayout>,
    pub panels: Vec<PanelLayout>,
    /// Passive cooling/power inventory, separate from network devices.
    pub rack_equipment: Vec<RackEquipmentLayout>,
    /// Devices without authored rack placement, retained without physical coordinates.
    pub unplaced_devices: Vec<UnplacedDeviceLayout>,
}

/// Inspectable native inventory that has no physical rack placement.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnplacedDeviceLayout {
    pub path: String,
    pub name: String,
    pub device_type: String,
    pub node_kind: NodeKind,
    pub num_ports: u32,
}

/// Provenance of a viewer coordinate. Diagram coordinates are presentation
/// only; materialized reloads do not establish original source provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PositionKind {
    Model,
    Diagram,
    Materialized,
}

/// A rack positioned in 3D space.
#[derive(Debug, Clone, Serialize)]
pub struct RackLayout {
    pub position_kind: PositionKind,
    pub id: String,
    /// Exact opaque Hall hierarchy path, when present in the materialized model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hall_id: Option<String>,
    pub row: Option<String>,
    pub position: Option<u32>,
    pub rack_type: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub width: f64,
    pub height: f64,
    pub depth: f64,
}

/// A device (switch or compute) positioned inside a rack.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceLayout {
    pub position_kind: PositionKind,
    pub bounds: fabric_model::device_geometry::GeometryBox,
    pub surfaces: Vec<crate::surface_geometry::HardwareSurface>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_port_count: Option<u32>,
    pub path: String,
    pub name: String,
    pub device_type: String,
    pub node_kind: fabric_model::schema::NodeKind,
    pub tier: Option<String>,
    pub rack_id: Option<String>,
    pub slot: u8,
    pub num_ports: u32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub height_u: u32,
}

/// Passive rack equipment with authored purpose and placement. Width/depth are
/// presentation envelopes, not product dimensions or physical routing evidence.
#[derive(Debug, Clone, Serialize)]
pub struct RackEquipmentLayout {
    pub position_kind: PositionKind,
    pub path: String,
    pub name: String,
    pub node_kind: NodeKind,
    pub role: fabric_model::RackEquipmentRole,
    pub rack_id: String,
    pub start_u: Option<u32>,
    pub height_u: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<fabric_model::PartSpec>,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub bounds: fabric_model::device_geometry::GeometryBox,
    /// Always empty: passive inventory does not synthesize network interfaces.
    pub surfaces: Vec<crate::surface_geometry::HardwareSurface>,
}

/// A panel positioned inside a rack.
#[derive(Debug, Clone, Serialize)]
pub struct PanelLayout {
    pub position_kind: PositionKind,
    pub bounds: fabric_model::device_geometry::GeometryBox,
    pub surfaces: Vec<crate::surface_geometry::HardwareSurface>,
    pub id: String,
    pub rack_id: String,
    pub positions: u32,
    pub back_positions: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<fabric_model::PanelGeometry>,
    /// Schema fallback connector type, retained for round-trip fidelity.
    /// It describes a face only when that face has no explicit override.
    pub connector_type: String,
    /// Exact effective front-face connector type (RT-ARCH-112).
    pub front_connector_type: String,
    /// Exact effective back-face connector type (RT-ARCH-112).
    pub back_connector_type: String,
    pub panel_type: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub height_u: u32,
}

// Rack rendering dimensions in meters.
const RACK_WIDTH: f64 = fabric_model::rack_geometry::DIAGNOSTIC_DEFAULT_V1.width_m;
const RACK_HEIGHT: f64 = 2.0;
const RACK_DEPTH: f64 = 1.0;
const RACK_UNIT_HEIGHT: f64 = fabric_model::rack_geometry::DIAGNOSTIC_DEFAULT_V1.slot_pitch_m;
// Leave the cabinet's top beam above the highest equipment face.
const RACK_TOP_CLEARANCE: f64 = 0.06;

/// A slot of the presentation grid used for racks without a world position.
pub fn rack_diagram_position(origin_x: f64, unpositioned_rank: u128) -> fabric_model::PositionDef {
    fabric_model::PositionDef {
        x: origin_x + (unpositioned_rank % 8) as f64 * 1.5,
        y: 0.0,
        z: (unpositioned_rank / 8) as f64 * 2.0,
    }
}

/// Deterministic rack presentation positions, never written into the model.
/// Shared with packed correspondence so callers cannot forge diagram coordinates.
pub(crate) fn rack_display_positions(mv: &MaterializedView) -> Vec<fabric_model::PositionDef> {
    let max_x = mv
        .racks
        .iter()
        .filter_map(|r| r.position_3d.map(|p| p.x))
        .chain(mv.devices.iter().filter_map(|d| d.position.map(|p| p.x)))
        .chain(mv.panels.iter().filter_map(|p| p.position_3d.map(|p| p.x)))
        .fold(f64::NEG_INFINITY, f64::max);
    let origin_x = if max_x.is_finite() { max_x + 3.0 } else { 0.0 };
    let mut missing = 0;
    mv.racks
        .iter()
        .map(|rack| {
            rack.position_3d.unwrap_or_else(|| {
                let index = missing;
                missing += 1;
                rack_diagram_position(origin_x, index)
            })
        })
        .collect()
}

/// Arrange equipment with missing positions in its declared rack. These
/// coordinates belong only to presentation and are independently recomputed by
/// packed correspondence; physical routing reads the unchanged model instead.
pub(crate) fn equipment_display_positions(
    mv: &MaterializedView,
) -> (
    Vec<Option<fabric_model::PositionDef>>,
    Vec<fabric_model::PositionDef>,
    Vec<fabric_model::PositionDef>,
) {
    use fabric_model::PositionDef;
    let racks: BTreeMap<_, _> = mv
        .racks
        .iter()
        .zip(rack_display_positions(mv))
        .map(|(rack, pos)| (rack.id.as_str(), pos))
        .collect();
    let mut tops: BTreeMap<String, f64> = racks
        .iter()
        .map(|(id, pos)| (id.to_string(), pos.y))
        .collect();
    // Authored rack units constrain the diagram even if neither the rack nor
    // its equipment has world coordinates. Reserve their occupied heights
    // before arranging equipment that has no rack-unit placement.
    let rack_relative_positions: BTreeMap<_, _> = mv
        .device_rack_placements
        .iter()
        .filter_map(|(id, placement)| {
            let origin = racks.get(placement.rack_path.as_str())?;
            let pos = PositionDef {
                y: origin.y + f64::from(placement.start_u.saturating_sub(1)) * RACK_UNIT_HEIGHT,
                ..*origin
            };
            let top = pos.y + f64::from(placement.height_u) * RACK_UNIT_HEIGHT;
            tops.entry(placement.rack_path.clone())
                .and_modify(|value| *value = value.max(top))
                .or_insert(top);
            Some((id.as_str(), pos))
        })
        .collect();
    for device in &mv.devices {
        if device.node_kind == NodeKind::Gpu {
            continue;
        }
        if let (Some(rack), Some(pos), Some(height)) =
            (&device.rack_id, device.position, device.height_u)
        {
            let top = pos.y + f64::from(height) * RACK_UNIT_HEIGHT;
            tops.entry(rack.clone())
                .and_modify(|value| *value = value.max(top))
                .or_insert(top);
        }
    }
    for panel in &mv.panels {
        if let Some(pos) = panel.position_3d {
            let top = pos.y + f64::from(panel_height_u(mv, panel)) * RACK_UNIT_HEIGHT;
            tops.entry(panel.rack_id.clone())
                .and_modify(|value| *value = value.max(top))
                .or_insert(top);
        }
    }
    let mut missing_rack_index = 0;
    let mut arrange = |rack: &str, height: u32| {
        let origin = racks.get(rack).copied().unwrap_or_else(|| {
            let index = missing_rack_index;
            missing_rack_index += 1;
            PositionDef {
                x: index as f64 * 1.5,
                y: 0.0,
                z: -2.0,
            }
        });
        let y = tops.entry(rack.to_owned()).or_insert(origin.y);
        let pos = PositionDef { y: *y, ..origin };
        *y += f64::from(height) * RACK_UNIT_HEIGHT;
        pos
    };
    let devices = mv
        .devices
        .iter()
        .map(|device| {
            if device.node_kind == NodeKind::Gpu {
                return device.position;
            }
            device
                .position
                .or_else(|| rack_relative_positions.get(device.path.as_str()).copied())
                .or_else(|| match (&device.rack_id, device.height_u) {
                    (Some(rack), Some(height)) => Some(arrange(rack, height)),
                    _ => None,
                })
        })
        .collect();
    // A module has no height of its own and stands where its tray stands; the trays are arranged
    // after the panels that need space, so the modules are resolved last.
    let mut panels: Vec<Option<PositionDef>> = mv
        .panels
        .iter()
        .map(|panel| {
            if panel.tray.is_some() && panel.position_3d.is_none() {
                return None;
            }
            Some(
                panel
                    .position_3d
                    .or_else(|| rack_relative_positions.get(panel.id.as_str()).copied())
                    .unwrap_or_else(|| arrange(&panel.rack_id, panel_height_u(mv, panel))),
            )
        })
        .collect();
    let passive: Vec<PositionDef> = mv
        .rack_equipment
        .iter()
        .map(|item| {
            rack_relative_positions
                .get(item.path.as_str())
                .copied()
                .unwrap_or_else(|| arrange(&item.rack_path, item.height_u))
        })
        .collect();
    let panels = mv
        .panels
        .iter()
        .zip(panels.drain(..))
        .map(|(panel, position)| {
            position.unwrap_or_else(|| {
                let tray = panel.tray.as_ref().expect("a deferred panel has a tray");
                let at = mv
                    .rack_equipment
                    .iter()
                    .position(|item| item.path == tray.tray_id)
                    .expect("the tray of a module is validated rack equipment");
                passive[at]
            })
        })
        .collect();
    (devices, panels, passive)
}

/// The rack units a panel stands over: its own height, or its tray's (a module has no height of
/// its own). The view is validated before layout, so one of them is always present.
pub(crate) fn panel_height_u(mv: &MaterializedView, panel: &fabric_model::MvPatchPanel) -> u32 {
    panel
        .rack_height_u(&mv.rack_equipment)
        .expect("a panel states a height_u or sits in a module tray of the view")
}

pub(crate) fn passive_layout(
    mv: &MaterializedView,
    positions: &[fabric_model::PositionDef],
) -> Vec<RackEquipmentLayout> {
    mv.rack_equipment
        .iter()
        .zip(positions)
        .map(|(item, pos)| {
            let height = f64::from(item.height_u) * RACK_UNIT_HEIGHT;
            RackEquipmentLayout {
                position_kind: PositionKind::Diagram,
                path: item.path.clone(),
                name: item.path.clone(),
                // A module tray is a tray in the hierarchy, not passive equipment.
                node_kind: if item.role == fabric_model::RackEquipmentRole::ModuleTray {
                    NodeKind::Tray
                } else {
                    NodeKind::RackEquipment
                },
                role: item.role,
                rack_id: item.rack_path.clone(),
                height_u: item.height_u,
                start_u: mv.device_rack_placements.get(&item.path).map(|p| p.start_u),
                part: item.part.clone(),
                x: pos.x,
                y: pos.y,
                z: pos.z,
                bounds: fabric_model::device_geometry::GeometryBox {
                    center: fabric_model::PositionDef {
                        x: pos.x,
                        y: pos.y + height / 2.0,
                        z: pos.z,
                    },
                    size: fabric_model::PositionDef {
                        x: 0.4826,
                        y: height,
                        z: 0.375,
                    },
                },
                surfaces: Vec::new(),
            }
        })
        .collect()
}

/// Compute the full layout from a MaterializedView.
///
/// Physical coordinates are passed through from the materialized model. Missing
/// rack positions receive explicitly marked presentation-only diagram coordinates.
/// Devices without a rack owner remain inspectable as explicitly unplaced
/// inventory; their display-only diagram arrangement belongs to the client.
pub fn compute_layout(mv: &MaterializedView) -> LayoutResponse {
    let (device_positions, panel_positions, passive_positions) = equipment_display_positions(mv);
    let surfaces = crate::surface_geometry::SurfaceContext::new(mv);
    let mut racks = Vec::new();
    let mut devices = Vec::new();
    let mut unplaced_devices = Vec::new();
    let mut panels = Vec::new();
    let mut rack_content_heights: BTreeMap<String, f64> = BTreeMap::new();

    for (dev, position) in mv.devices.iter().zip(&device_positions) {
        let (Some(rack_id), Some(pos), Some(height_u)) = (&dev.rack_id, position, dev.height_u)
        else {
            continue;
        };
        let content_top = pos.y
            + mv.device_geometry
                .get(&dev.path)
                .map_or(height_u as f64 * RACK_UNIT_HEIGHT, |g| g.height_m);
        rack_content_heights
            .entry(rack_id.clone())
            .and_modify(|height| *height = height.max(content_top))
            .or_insert(content_top);
    }

    for (panel, pos) in mv.panels.iter().zip(&panel_positions) {
        let content_top = pos.y
            + panel.geometry.map_or(
                f64::from(panel_height_u(mv, panel)) * RACK_UNIT_HEIGHT,
                |geometry| geometry.height_m,
            );
        rack_content_heights
            .entry(panel.rack_id.clone())
            .and_modify(|height| *height = height.max(content_top))
            .or_insert(content_top);
    }

    let rack_equipment = passive_layout(mv, &passive_positions);
    for item in &rack_equipment {
        let top = item.y + f64::from(item.height_u) * RACK_UNIT_HEIGHT;
        rack_content_heights
            .entry(item.rack_id.clone())
            .and_modify(|height| *height = height.max(top))
            .or_insert(top);
    }

    // --- Racks ---
    for (rack, pos) in mv.racks.iter().zip(rack_display_positions(mv)) {
        let height = rack_content_heights
            .get(&rack.id)
            .copied()
            .map(|top| top - pos.y + RACK_TOP_CLEARANCE)
            .unwrap_or(RACK_HEIGHT)
            .max(RACK_HEIGHT);
        racks.push(RackLayout {
            position_kind: if rack.position_3d.is_some() {
                PositionKind::Materialized
            } else {
                PositionKind::Diagram
            },
            id: rack.id.clone(),
            hall_id: rack.hall_id.clone(),
            row: rack.row.clone(),
            position: rack.position,
            rack_type: rack.rack_type.clone(),
            x: pos.x,
            y: pos.y,
            z: pos.z,
            width: RACK_WIDTH,
            height,
            depth: RACK_DEPTH,
        });
    }

    // --- Devices ---
    // GPUs are inside compute trays. Positioned NVSwitch devices represent
    // physical switch trays and belong in the rack elevation.
    for (dev, position) in mv.devices.iter().zip(&device_positions) {
        if dev.node_kind == NodeKind::Gpu {
            continue;
        }

        if dev.rack_id.is_none() {
            unplaced_devices.push(UnplacedDeviceLayout {
                path: dev.path.clone(),
                name: dev.name.clone(),
                device_type: dev.device_type.clone(),
                node_kind: dev.node_kind.clone(),
                num_ports: dev.num_ports,
            });
            continue;
        }

        let Some(pos) = position else {
            continue;
        };
        let Some(height_u) = dev.height_u else {
            // A heightless device has no physical rack envelope to render.
            continue;
        };
        devices.push(DeviceLayout {
            position_kind: if dev.position.is_some() {
                PositionKind::Materialized
            } else {
                PositionKind::Diagram
            },
            physical_port_count: mv.device_geometry.get(&dev.path).map(|g| g.port_count),
            bounds: mv
                .device_geometry
                .get(&dev.path)
                .cloned()
                .unwrap_or_else(|| {
                    fabric_model::device_geometry::DeviceGeometry::resolve(
                        None,
                        dev.num_ports,
                        RACK_WIDTH,
                        RACK_UNIT_HEIGHT,
                        height_u,
                        0.375,
                    )
                })
                .bounds(*pos),
            surfaces: surfaces.device(dev, mv.device_geometry.get(&dev.path)),
            path: dev.path.clone(),
            name: dev.name.clone(),
            device_type: dev.device_type.clone(),
            node_kind: dev.node_kind.clone(),
            tier: dev.tier.clone(),
            rack_id: dev.rack_id.clone(),
            slot: 0,
            num_ports: dev.num_ports,
            x: pos.x,
            y: pos.y,
            z: pos.z,
            height_u,
        });
    }

    // --- Panels ---
    for (panel, pos) in mv.panels.iter().zip(&panel_positions) {
        panels.push(PanelLayout {
            position_kind: if panel.position_3d.is_some() {
                PositionKind::Materialized
            } else {
                PositionKind::Diagram
            },
            bounds: panel_bounds(panel, panel_height_u(mv, panel), *pos),
            surfaces: surfaces.panel(panel),
            id: panel.id.clone(),
            rack_id: panel.rack_id.clone(),
            positions: panel.positions,
            back_positions: panel.back_positions.unwrap_or(panel.positions),
            geometry: panel.geometry,
            connector_type: panel.connector_type.clone(),
            front_connector_type: panel.side_profile_label(true),
            back_connector_type: panel.side_profile_label(false),
            panel_type: panel.panel_type.clone(),
            x: pos.x,
            y: pos.y,
            z: pos.z,
            height_u: panel_height_u(mv, panel),
        });
    }

    LayoutResponse {
        racks,
        devices,
        panels,
        rack_equipment,
        unplaced_devices,
    }
}

/// Retain which coordinates were present in the producing native model and
/// which exist only to arrange a diagram. Legacy materialized coordinates
/// retain their distinct provenance when original source evidence is absent.
pub fn compute_layout_from_source(
    mv: &MaterializedView,
    fabric: &fabric_model::FabricDef,
) -> LayoutResponse {
    let mut layout = compute_layout(mv);
    let racks: BTreeMap<_, _> = fabric
        .racks
        .iter()
        .map(|r| (r.id.as_str(), r.position_3d))
        .collect();
    let devices: BTreeMap<_, _> = fabric
        .computes
        .iter()
        .map(|d| (d.path.as_str(), d.position_3d))
        .chain(
            fabric
                .switches
                .iter()
                .map(|d| (d.path.as_str(), d.position_3d)),
        )
        .chain(fabric.groups.iter().flat_map(|group| {
            group
                .computes
                .iter()
                .map(|d| (d.path.as_str(), d.position_3d))
                .chain(
                    group
                        .switches
                        .iter()
                        .map(|d| (d.path.as_str(), d.position_3d)),
                )
        }))
        .collect();
    let panels: BTreeMap<_, _> = fabric
        .panels
        .iter()
        .map(|p| (p.id.as_str(), p.position_3d))
        .collect();
    let kind =
        |source: Option<&Option<fabric_model::PositionDef>>, x: f64, y: f64, z: f64| match source {
            Some(Some(position))
                if position.x.to_bits() == x.to_bits()
                    && position.y.to_bits() == y.to_bits()
                    && position.z.to_bits() == z.to_bits() =>
            {
                PositionKind::Model
            }
            _ => PositionKind::Materialized,
        };
    for rack in &mut layout.racks {
        if rack.position_kind != PositionKind::Diagram {
            rack.position_kind = kind(racks.get(rack.id.as_str()), rack.x, rack.y, rack.z);
        }
    }
    for device in &mut layout.devices {
        if device.position_kind != PositionKind::Diagram {
            device.position_kind = kind(
                devices.get(device.path.as_str()),
                device.x,
                device.y,
                device.z,
            );
        }
    }
    for panel in &mut layout.panels {
        if panel.position_kind != PositionKind::Diagram {
            panel.position_kind = kind(panels.get(panel.id.as_str()), panel.x, panel.y, panel.z);
        }
    }
    layout
}

fn panel_bounds(
    panel: &fabric_model::MvPatchPanel,
    height_u: u32,
    origin: fabric_model::PositionDef,
) -> fabric_model::device_geometry::GeometryBox {
    use fabric_model::{device_geometry::GeometryBox, PositionDef};
    let (width, height, depth, offset) = panel.geometry.map_or(
        (0.4826, f64::from(height_u) * RACK_UNIT_HEIGHT, 0.08, 0.0),
        |g| (g.width_m, g.height_m, g.depth_m, g.center_z_offset_m),
    );
    GeometryBox {
        center: PositionDef {
            x: origin.x,
            y: origin.y + height / 2.0,
            z: origin.z + offset,
        },
        size: PositionDef {
            x: width,
            y: height,
            z: depth,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::{MaterializedView, MvDevice, MvPatchPanel, MvRack, PositionDef};

    #[test]
    fn physically_placed_racks_set_the_diagram_origin_without_taking_a_slot() {
        use PositionKind::{Diagram, Materialized};

        let mut mv = empty_materialized_view();
        for index in 0..10 {
            mv.racks.push(MvRack {
                id: format!("rack{index}"),
                hall_id: None,
                row: None,
                position: None,
                position_3d: (index == 1).then_some(PositionDef {
                    x: 4.5,
                    y: 2.0,
                    z: 3.0,
                }),
                rack_type: "standard".to_owned(),
                template: None,
            });
        }
        let layout = compute_layout(&mv);
        let actual = |i: usize| {
            let rack = &layout.racks[i];
            (rack.position_kind, [rack.x, rack.y, rack.z])
        };
        assert_eq!(actual(0), (Diagram, [7.5, 0.0, 0.0]));
        assert_eq!(actual(1), (Materialized, [4.5, 2.0, 3.0]));
        assert_eq!(actual(2), (Diagram, [9.0, 0.0, 0.0]));
        assert_eq!(actual(9), (Diagram, [7.5, 0.0, 2.0]));
        assert!(mv.racks[2].position_3d.is_none());
    }

    #[test]
    fn coordinate_provenance_separates_model_positions_from_diagram_arrangement() {
        let mut fabric = crate::test_native::breakout();
        let explicit = fabric.racks[1].id.clone();
        assert!(fabric.racks[1].position_3d.is_some());
        let unpositioned = fabric.racks[0].id.clone();
        fabric.racks[0].position_3d = None;
        let mv = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .unwrap();
        let layout = compute_layout_from_source(&mv, &fabric);
        assert_eq!(
            layout
                .racks
                .iter()
                .find(|r| r.id == explicit)
                .unwrap()
                .position_kind,
            PositionKind::Model
        );
        assert_eq!(
            layout
                .racks
                .iter()
                .find(|r| r.id == unpositioned)
                .unwrap()
                .position_kind,
            PositionKind::Diagram
        );
        let reloaded = compute_layout(&mv);
        assert_eq!(reloaded.racks[0].position_kind, PositionKind::Diagram);
        assert_eq!(reloaded.racks[1].position_kind, PositionKind::Materialized);
        assert!(mv.racks[0].position_3d.is_none());
        assert!(fabric.racks[0].position_3d.is_none());
    }

    #[test]
    fn aria_surfaces_follow_engine_cages_and_exact_connector_endpoints() {
        let fabric = crate::test_native::compile("examples/designs/gb200-aria-800g/design.v");
        let mut mv = fabric_engine::materialization::materialize_base_only(&fabric).unwrap();
        let device = "DC/HALL/planes[0]/plane/spine_row/rack/spines[0]/unit";
        // Native sources never author device envelopes (the compiler keeps
        // `device_geometry` empty rather than inventing one), so the engine
        // catalog envelope for the bound Aria part is supplied on the view.
        let (part, height_u) = {
            let d = mv.devices.iter().find(|d| d.path == device).unwrap();
            (
                d.part.as_ref().unwrap().part_number.clone(),
                d.height_u.unwrap(),
            )
        };
        assert_eq!(part, "ARIA-SW-800G-64-TH5-ACF");
        // Native sources author no device coordinate either; surfaces are
        // anchored to the device origin, so a test origin is supplied.
        mv.devices
            .iter_mut()
            .find(|d| d.path == device)
            .unwrap()
            .position = Some(PositionDef {
            x: 0.0,
            y: 0.5,
            z: 0.0,
        });
        mv.device_geometry.insert(
            device.to_string(),
            fabric_model::device_geometry::DeviceGeometry::resolve(
                Some(&part),
                64,
                0.6,
                0.044,
                height_u,
                0.375,
            ),
        );
        let layout = compute_layout(&mv);
        let switch = layout.devices.iter().find(|d| d.path == device).unwrap();
        assert_eq!(switch.physical_port_count, Some(64));
        assert_eq!(
            switch.surfaces.iter().filter(|s| s.kind == "port").count(),
            64
        );
        assert_eq!(
            switch
                .surfaces
                .iter()
                .filter(|s| s.kind == "transceiver")
                .count(),
            64
        );
        assert_eq!(
            switch
                .surfaces
                .iter()
                .filter(|s| s.kind == "connector")
                .count(),
            128
        );
        let mut matched = 0;
        for c in &fabric.connectors {
            if let Some(s) = switch.surfaces.iter().find(|s| {
                s.kind == "connector"
                    && Some(s.parent_id.as_str()) == c.parent.as_deref()
                    && Some(s.index) == c.parent_index
            }) {
                let actual = c.position.unwrap();
                let rendered = s.bounds.center;
                assert!(
                    (actual.x - rendered.x).abs() < 1e-9
                        && (actual.y - rendered.y).abs() < 1e-9
                        && (actual.z - rendered.z).abs() < 1e-9
                );
                assert_eq!(s.connector_type.as_deref(), Some("Mpo8"));
                matched += 1;
            }
        }
        // Native sources author no connector coordinates, so no connector is
        // positioned by the source (legacy expansion positioned 36 here).
        assert_eq!(matched, 0);
        // Visible empty sockets do not manufacture cable-side graph connectors.
        assert!(mv.connectors.is_empty());
        let face = switch
            .surfaces
            .iter()
            .find(|s| s.kind == "connector")
            .unwrap();
        let changed = PositionDef {
            x: 0.123,
            y: 1.456,
            z: 2.789,
        };
        mv.connectors.push(fabric_model::materialized::MvConnector {
            id: fabric_model::connector_id::direct("opaque-a", "opaque-b"),
            connector_type: "Mpo8".into(),
            capacity: 8,
            bind_port: None,
            parent: Some(face.parent_id.clone()),
            parent_index: Some(face.index),
            position: Some(changed),
            mate_key: None,
            bundle: None,
            label: None,
            position_labels: None,
            part: None,
            medium: None,
        });
        let explicit = compute_layout(&mv);
        let rendered = explicit
            .devices
            .iter()
            .find(|d| d.path == device)
            .unwrap()
            .surfaces
            .iter()
            .find(|s| {
                s.kind == "connector" && s.parent_id == face.parent_id && s.index == face.index
            })
            .unwrap()
            .bounds
            .center;
        assert_eq!(
            (rendered.x, rendered.y, rendered.z),
            (changed.x, changed.y, changed.z),
            "an explicit engine endpoint overrides the generic surface position"
        );
        mv.device_geometry.clear();
        assert!(compute_layout(&mv)
            .devices
            .iter()
            .all(|d| d.surfaces.is_empty()));
    }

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
    fn layout_preserves_panel_height_and_expands_rack_frame() {
        let mut mv = empty_materialized_view();
        mv.racks.push(MvRack {
            id: "rack0".to_string(),
            hall_id: None,
            row: None,
            position: None,
            position_3d: Some(PositionDef {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            }),
            rack_type: "standard".to_string(),
            template: None,
        });
        mv.panels.push(MvPatchPanel {
            port_indexing: Default::default(),
            geometry: None,
            row_layout: None,
            id: "rack0.pp1".to_string(),
            rack_id: "rack0".to_string(),
            positions: 1024,
            connector_type: "Mpo8".to_string(),
            front_connector: None,
            back_connector: None,
            panel_type: "auto-generated 43U".to_string(),
            label: None,
            back_positions: None,
            wiring: None,
            position_3d: Some(PositionDef {
                x: 0.0,
                y: 0.352,
                z: 0.0,
            }),
            height_u: Some(43),
            tray: None,
            ports_front: Vec::new(),
            ports_back: Vec::new(),
        });

        let layout = compute_layout(&mv);

        assert_eq!(layout.panels[0].height_u, 43);
        assert!(layout.racks[0].height >= 0.352 + 43.0 * RACK_UNIT_HEIGHT);
        assert!(
            layout.racks[0].height >= 0.352 + 43.0 * RACK_UNIT_HEIGHT + RACK_TOP_CLEARANCE - 1e-9
        );
        mv.racks[0].position_3d.as_mut().unwrap().y = 5.0;
        mv.panels[0].position_3d.as_mut().unwrap().y += 5.0;
        let raised = compute_layout(&mv);
        assert!(
            (raised.racks[0].height - layout.racks[0].height).abs() < 1e-9,
            "floor elevation must not inflate cabinet height"
        );
        let geometry = fabric_model::PanelGeometry {
            width_m: 0.4826,
            height_m: 2.15,
            depth_m: 0.2,
            center_z_offset_m: 0.4,
            port_span_m: 0.48,
            row_pitch_m: 0.05,
            positions_per_row: Some(24),
        };
        mv.panels[0].geometry = Some(geometry);
        let custom = compute_layout(&mv);
        assert_eq!(custom.panels[0].geometry, Some(geometry));
        assert!(custom.racks[0].height >= 0.352 + 2.15 + RACK_TOP_CLEARANCE - 1e-9);
    }

    #[test]
    fn layout_keeps_physical_nvlink_trays_and_filters_gpus_by_typed_kind() {
        let mut mv = empty_materialized_view();
        let device = |path: &str, node_kind: NodeKind, tier: &str| MvDevice {
            hardware_facts: None,
            path: path.to_string(),
            name: path.to_string(),
            device_type: "switch".to_string(),
            node_kind,
            tier: Some(tier.to_string()),
            rack_id: Some("rack0".to_string()),
            num_ports: 1,
            ports: Vec::new(),
            nvlink_ports: Vec::new(),
            position: Some(PositionDef {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            }),
            height_u: Some(1),
            part: None,
        };
        mv.devices.push(device(
            "typed-internal",
            NodeKind::NvSwitch,
            "opaque-display-label",
        ));
        mv.devices
            .push(device("typed-fabric", NodeKind::Switch, "nvswitch"));
        mv.devices
            .push(device("internal-gpu", NodeKind::Gpu, "opaque"));

        let layout = compute_layout(&mv);

        assert_eq!(layout.devices.len(), 2);
        assert_eq!(layout.devices[0].node_kind, NodeKind::NvSwitch);
        assert_eq!(layout.devices[1].path, "typed-fabric");
    }
}
