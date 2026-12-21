//! RT-ARCH-754: one shared straight-line reach index for physical cables.
//!
//! Every cable end is located by the strongest authored fact available:
//!
//! - an exact connector position (`RT_CONNECTOR_POSITION_MM`) is a point. When
//!   the connector's equipment sits in a placed, enveloped rack, the point must
//!   lie in that rack's region below; a point outside it is an error;
//! - otherwise, when its port carries an authored face offset and its device
//!   sits in a rack with an authored envelope, position, facing and U frame,
//!   the end is the exact point derived from them (RT-ARCH-807,
//!   [`crate::face_geometry`]);
//! - otherwise the end's equipment belongs to a rack that carries both an
//!   authored position (`RT_POSITION_MM`) and an authored outer envelope
//!   (width, depth and height). The position is a point inside the closed
//!   envelope and the rack's equipment lies inside it, so the end lies within
//!   a horizontal radius of the footprint diagonal and a vertical radius of
//!   the full height around the rack position, whatever the rack orientation
//!   and reference point;
//! - otherwise the end is unknown and makes no claim.
//!
//! The reach between two located ends is an exact integer lower bound on the
//! distance between any two realizable points. Exceeding a stock length proves
//! the stock is too short. Meeting it proves nothing when either end is a rack
//! region, because the true connector points are unknown.
//!
//! All arithmetic is in integer millimeters (`u128` squares), using the same
//! exact projection inversion as [`crate::cable_geometry`].

use std::collections::{BTreeMap, HashMap};

use crate::cable_assembly::{AssemblyTermination, CableAssemblyDef};
use crate::cable_geometry::{
    exact_position_nm, reach_from_squared_gap_nm, CableGeometryError, ExactCableReach,
};
use crate::connector_id::ConnectorId;
use crate::numeric::MAX_EXACT_NANOMETERS;

/// Largest authored envelope dimension in millimeters whose nanometer value
/// stays inside the exact coordinate range.
const MAX_ENVELOPE_MILLIMETERS: u64 = MAX_EXACT_NANOMETERS as u64 / 1_000_000;
use crate::face_geometry::PortFace;
use crate::schema::NodeKind;
use crate::{ConnectorDef, FabricDef, GraphHierarchyIndex, RackDef};

/// One located cable end.
#[derive(Debug, Clone, Copy)]
pub enum ReachEnd<'f> {
    /// An exact authored connector point.
    Exact {
        connector: &'f ConnectorDef,
        nm: [i64; 3],
    },
    /// The exact point derived from authored rack and port face geometry.
    Derived {
        port: &'f str,
        rack: &'f RackDef,
        nm: [i64; 3],
    },
    /// Somewhere inside the placed envelope of one rack.
    Rack {
        rack: &'f RackDef,
        center_nm: [i64; 3],
        horizontal_radius_nm: u64,
        vertical_radius_nm: u64,
    },
}

impl ReachEnd<'_> {
    /// Whether this end is a rack-envelope region rather than a point.
    pub fn is_region(&self) -> bool {
        matches!(self, Self::Rack { .. })
    }

    /// The rack whose envelope bounds this end, if any.
    pub fn rack(&self) -> Option<&RackDef> {
        match self {
            Self::Rack { rack, .. } => Some(rack),
            Self::Exact { .. } | Self::Derived { .. } => None,
        }
    }
}

/// A placed and enveloped rack region.
#[derive(Debug, Clone, Copy)]
struct RackRegion<'f> {
    rack: &'f RackDef,
    center_nm: [i64; 3],
    horizontal_radius_nm: u64,
    vertical_radius_nm: u64,
}

impl<'f> RackRegion<'f> {
    /// Whether an exact point lies inside the region every point of the
    /// rack's equipment lies in (horizontal x/z radius, vertical y radius).
    fn contains(&self, nm: [i64; 3]) -> bool {
        let delta =
            |axis: usize| (i128::from(nm[axis]) - i128::from(self.center_nm[axis])).unsigned_abs();
        let horizontal = u128::from(self.horizontal_radius_nm);
        delta(0).pow(2) + delta(2).pow(2) <= horizontal * horizontal
            && delta(1) <= u128::from(self.vertical_radius_nm)
    }

    fn end(self) -> ReachEnd<'f> {
        ReachEnd::Rack {
            rack: self.rack,
            center_nm: self.center_nm,
            horizontal_radius_nm: self.horizontal_radius_nm,
            vertical_radius_nm: self.vertical_radius_nm,
        }
    }
}

/// The index cannot be built from the persisted facts.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CableReachError {
    #[error("rack {rack}: {source}")]
    RackPosition {
        rack: String,
        source: CableGeometryError,
    },
    #[error("connector {connector}: {source}")]
    ConnectorPosition {
        connector: String,
        source: CableGeometryError,
    },
    #[error("rack {rack} envelope {dimension} {value} mm exceeds {MAX_ENVELOPE_MILLIMETERS} mm")]
    EnvelopeRange {
        rack: String,
        dimension: &'static str,
        value: u64,
    },
    #[error(
        "connector {connector}: authored position {{{} {} {}}} mm lies outside the placed envelope of rack {rack}, which holds its bound equipment",
        crate::length::format_signed(nm[0], crate::LengthUnit::Millimeters),
        crate::length::format_signed(nm[1], crate::LengthUnit::Millimeters),
        crate::length::format_signed(nm[2], crate::LengthUnit::Millimeters)
    )]
    OutsideRackEnvelope {
        connector: String,
        rack: String,
        nm: [i64; 3],
    },
    #[error(
        "rack {rack} has an envelope and sits in a frame that turns in three dimensions \
         (RT_ORIENTATION_AXES): its reach region is a box over the floor, which assumes a \
         vertical axis; reach outside a building is RT-ARCH-820 stage b"
    )]
    RackOrientation { rack: String },
    #[error("port {port} on rack {rack}: {reason}")]
    FaceGeometry {
        port: String,
        rack: String,
        reason: String,
    },
    #[error("{0}")]
    Hierarchy(String),
    #[error("connector {0} has no mate key")]
    UnkeyedConnector(String),
    #[error("mate key {key} has {count} connector ends, not 2")]
    MateGroupSize { key: String, count: usize },
}

/// One two-ended cable: a mate-key pair of connector ends.
#[derive(Debug, Clone, Copy)]
pub struct TwoEndedCable<'f> {
    /// The authored cable identity, or the mate key when none is authored.
    pub id: &'f str,
    pub mate_key: &'f str,
    pub a: &'f ConnectorDef,
    pub b: &'f ConnectorDef,
}

/// Every connector-backed two-ended cable in deterministic mate-key order.
pub fn two_ended_cables(fabric: &FabricDef) -> Result<Vec<TwoEndedCable<'_>>, CableReachError> {
    let mut groups = BTreeMap::<&str, Vec<&ConnectorDef>>::new();
    for connector in &fabric.connectors {
        let key = connector
            .mate_key
            .as_deref()
            .ok_or_else(|| CableReachError::UnkeyedConnector(connector.id.to_string()))?;
        groups.entry(key).or_default().push(connector);
    }
    // In natural path order (`path_order`): the one order every path-ordered output of the program
    // uses, so the first failing cable is the one the term track names (RT-ARCH-1021).
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by(|a, b| crate::path_order::compare_paths(a.0, b.0));
    groups
        .into_iter()
        .map(|(key, group)| match group.as_slice() {
            [a, b] => Ok(TwoEndedCable {
                id: a
                    .authored_cable_id
                    .as_deref()
                    .or(b.authored_cable_id.as_deref())
                    .unwrap_or(key),
                mate_key: key,
                a,
                b,
            }),
            _ => Err(CableReachError::MateGroupSize {
                key: key.to_owned(),
                count: group.len(),
            }),
        })
        .collect()
}

/// The reach of one strand-form cable assembly.
#[derive(Debug, Clone)]
pub enum AssemblyReach<'f> {
    /// A membership assembly: its member cables carry their own reach.
    NotApplicable,
    Strands {
        /// The largest reach over strand pairs whose two terminals are mated
        /// and located; `None` when no such pair exists.
        reach: Option<ExactCableReach>,
        /// The terminal ids and located ends of the pair that gave `reach`.
        ends: Option<((&'f str, ReachEnd<'f>), (&'f str, ReachEnd<'f>))>,
        /// Mated terminals on some strand that could not be located.
        unknown_terminals: Vec<&'f str>,
        /// Whether every located pair joins two exact points, so `reach` is
        /// the exact span rather than a rack-envelope lower bound.
        exact: bool,
    },
}

/// One shared index from cable ends to authored geometry.
pub struct CableReachIndex<'f> {
    regions: HashMap<&'f str, RackRegion<'f>>,
    /// Port, panel-terminal and panel identity to rack region.
    port_regions: HashMap<&'f str, RackRegion<'f>>,
    panel_regions: HashMap<&'f str, RackRegion<'f>>,
    /// Ports whose exact point is derived from authored face geometry.
    derived: HashMap<&'f str, (&'f RackDef, [i64; 3])>,
}

fn envelope_value(
    rack: &str,
    dimension: &'static str,
    value: u64,
) -> Result<u128, CableReachError> {
    if value > MAX_ENVELOPE_MILLIMETERS {
        return Err(CableReachError::EnvelopeRange {
            rack: rack.to_owned(),
            dimension,
            value,
        });
    }
    // Authored millimeters, held as exact nanometers.
    Ok(u128::from(value) * 1_000_000)
}

fn ceil_sqrt(value: u128) -> u128 {
    let root = value.isqrt();
    if root * root == value {
        root
    } else {
        root + 1
    }
}

/// The exact world point of one port from authored geometry (RT-ARCH-807).
/// The device slot must lie inside the rack and the offset inside the face.
fn derive_port_point(
    fabric: &FabricDef,
    region: &RackRegion<'_>,
    device: &str,
    port: &str,
    face: &PortFace,
) -> Result<Option<[i64; 3]>, CableReachError> {
    let rack = region.rack;
    let (Some(frame), Some(envelope), Some(placement)) = (
        fabric.rack_face_geometry.get(&rack.id),
        rack.envelope_mm,
        fabric.device_rack_placements.get(device),
    ) else {
        return Ok(None);
    };
    if placement.rack_path != rack.id {
        return Ok(None);
    }
    let fail = |reason: String| CableReachError::FaceGeometry {
        port: port.to_owned(),
        rack: rack.id.clone(),
        reason,
    };
    let mm = |nm: i128| crate::length::format_signed(nm as i64, crate::LengthUnit::Millimeters);
    let width = i128::from(envelope.width_mm.get()) * 1_000_000;
    let depth = i128::from(envelope.depth_mm.get()) * 1_000_000;
    let height = i128::from(envelope.height_mm.get()) * 1_000_000;
    let pitch = i128::from(frame.u_pitch_nm.get());
    let x = i128::from(face.x_nm);
    let y = i128::from(face.y_nm);
    if x.abs() * 2 > width {
        return Err(fail(format!(
            "authored offset {} mm lies outside the {} mm rack width",
            mm(x),
            mm(width)
        )));
    }
    let slot_bottom = i128::from(frame.u_origin_nm) + i128::from(placement.start_u - 1) * pitch;
    let slot_height = i128::from(placement.height_u) * pitch;
    if slot_bottom + slot_height > height {
        return Err(fail(format!(
            "the device slot U{}..U{} ends {} mm above the floor, outside the {} mm rack height",
            placement.start_u,
            placement.start_u + placement.height_u - 1,
            mm(slot_bottom + slot_height),
            mm(height)
        )));
    }
    if y < 0 || y > slot_height {
        return Err(fail(format!(
            "authored height {} mm lies outside its {} mm device slot",
            mm(y),
            mm(slot_height)
        )));
    }
    let (out, right) = frame.facing.face_axes(face.face);
    let [cx, cy, cz] = region.center_nm.map(i128::from);
    let along = |axis: usize| {
        let (o, r) = (i128::from(out[axis]), i128::from(right[axis]));
        o * depth / 2 + r * x
    };
    let point = [cx + along(0), cy + slot_bottom + y, cz + along(1)];
    let mut nm = [0i64; 3];
    for (slot, value) in nm.iter_mut().zip(point) {
        *slot = i64::try_from(value)
            .ok()
            .filter(|v| v.abs() <= MAX_EXACT_NANOMETERS)
            .ok_or_else(|| fail("derived position is outside the exact coordinate range".into()))?;
    }
    Ok(Some(nm))
}

impl<'f> CableReachIndex<'f> {
    /// Build rack regions from every placed and enveloped rack, and map the
    /// ports and panels inside them. The port map is skipped when no rack is
    /// both placed and enveloped.
    pub fn build(fabric: &'f FabricDef) -> Result<Self, CableReachError> {
        let mut regions = HashMap::new();
        for rack in &fabric.racks {
            let Some(envelope) = rack.envelope_mm else {
                continue;
            };
            if rack.orientation.is_some() {
                return Err(CableReachError::RackOrientation {
                    rack: rack.id.clone(),
                });
            }
            // The radii are validated for every enveloped rack, positioned or not.
            rack_radii(&rack.id, envelope)?;
            let Some(position) = &rack.position_3d else {
                continue;
            };
            let center_nm = exact_position_nm(position, "rack").map_err(|source| {
                CableReachError::RackPosition {
                    rack: rack.id.clone(),
                    source,
                }
            })?;
            let located = rack_region(&rack.id, envelope, center_nm)?;
            regions.insert(
                rack.id.as_str(),
                RackRegion {
                    rack,
                    center_nm,
                    horizontal_radius_nm: located.horizontal_radius_nm,
                    vertical_radius_nm: located.vertical_radius_nm,
                },
            );
        }
        let mut port_regions = HashMap::new();
        let mut panel_regions = HashMap::new();
        let mut derived = HashMap::new();
        if !regions.is_empty() {
            let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy)
                .map_err(CableReachError::Hierarchy)?;
            for (device, ports) in fabric.exact_port_inventories() {
                if hierarchy.node(device).is_err() {
                    continue;
                }
                let Some(rack) = hierarchy
                    .ancestor(device, NodeKind::Rack)
                    .map_err(CableReachError::Hierarchy)?
                else {
                    continue;
                };
                let Some(region) = regions.get(rack.path.as_str()) else {
                    continue;
                };
                for port in ports {
                    port_regions.insert(port.path.as_str(), *region);
                    if let Some(face) = fabric.port_faces.get(&port.path) {
                        if let Some(nm) =
                            derive_port_point(fabric, region, device, &port.path, face)?
                        {
                            derived.insert(port.path.as_str(), (region.rack, nm));
                        }
                    }
                }
            }
            for panel in &fabric.panels {
                let Some(region) = regions.get(panel.rack_id.as_str()) else {
                    continue;
                };
                panel_regions.insert(panel.id.as_str(), *region);
                for port in panel
                    .front_ports
                    .iter()
                    .chain(panel.back_ports.iter())
                    .flatten()
                {
                    port_regions.insert(port.as_str(), *region);
                    if let Some(face) = fabric.port_faces.get(port) {
                        if let Some(nm) = derive_port_point(fabric, region, &panel.id, port, face)?
                        {
                            derived.insert(port.as_str(), (region.rack, nm));
                        }
                    }
                }
            }
        }
        Ok(Self {
            regions,
            port_regions,
            panel_regions,
            derived,
        })
    }

    /// Whether any rack is both placed and enveloped.
    pub fn has_regions(&self) -> bool {
        !self.regions.is_empty()
    }

    /// The placed rack region of a connector's bound port or panel face.
    fn connector_region(&self, connector: &ConnectorDef) -> Option<&RackRegion<'f>> {
        connector
            .bind_port
            .as_deref()
            .and_then(|port| self.port_regions.get(port))
            .or_else(|| match &connector.id {
                ConnectorId::PanelFace(face) => self.panel_regions.get(face.panel_path.as_str()),
                _ => None,
            })
    }

    /// Locate one connector end: an exact position wins, then the rack
    /// region of its bound port or panel face, otherwise `None`. An exact
    /// position outside the region of its bound rack contradicts the
    /// authored rack position and envelope and is an error.
    pub fn connector_end(
        &self,
        connector: &'f ConnectorDef,
    ) -> Result<Option<ReachEnd<'f>>, CableReachError> {
        let region = self.connector_region(connector);
        if let Some(position) = &connector.position {
            let nm = exact_position_nm(position, "connector").map_err(|source| {
                CableReachError::ConnectorPosition {
                    connector: connector.id.to_string(),
                    source,
                }
            })?;
            if let Some(region) = region {
                if !region.contains(nm) {
                    return Err(CableReachError::OutsideRackEnvelope {
                        connector: connector.id.to_string(),
                        rack: region.rack.id.clone(),
                        nm,
                    });
                }
            }
            return Ok(Some(ReachEnd::Exact { connector, nm }));
        }
        if let Some(end) = connector
            .bind_port
            .as_deref()
            .and_then(|port| self.derived_end(port))
        {
            return Ok(Some(end));
        }
        Ok(region.map(|region| region.end()))
    }

    fn derived_end(&self, port: &str) -> Option<ReachEnd<'f>> {
        self.derived
            .get_key_value(port)
            .map(|(port, (rack, nm))| ReachEnd::Derived {
                port,
                rack,
                nm: *nm,
            })
    }

    /// Locate one port path: its derived point, else its rack region.
    pub fn port_end(&self, port: &str) -> Option<ReachEnd<'f>> {
        self.derived_end(port)
            .or_else(|| self.port_regions.get(port).map(|region| region.end()))
    }

    fn terminal_end(&self, termination: &'f AssemblyTermination) -> Option<ReachEnd<'f>> {
        let AssemblyTermination::Mated {
            bind_port,
            lane_ports,
        } = termination
        else {
            return None;
        };
        if let Some(end) = self.port_end(bind_port) {
            return Some(end);
        }
        // A face that is not an inventory port resolves through its lane
        // ports, which must all lie in one rack.
        let mut racks = lane_ports
            .iter()
            .map(|port| self.port_regions.get(port.as_str()));
        let first = racks.next()??;
        racks
            .all(|other| other.is_some_and(|other| other.rack.id == first.rack.id))
            .then(|| first.end())
    }

    /// The reach of one cable assembly over its mated, located strand pairs.
    pub fn assembly_reach(&self, assembly: &'f CableAssemblyDef) -> AssemblyReach<'f> {
        if !assembly.members.is_empty() {
            return AssemblyReach::NotApplicable;
        }
        let terminals: BTreeMap<&str, &AssemblyTermination> = assembly
            .terminals
            .iter()
            .map(|terminal| (terminal.id.as_str(), &terminal.termination))
            .collect();
        let mut pairs = std::collections::BTreeSet::new();
        for strand in &assembly.strands {
            pairs.insert((strand.a.terminal.as_str(), strand.b.terminal.as_str()));
        }
        let mut best: Option<(ExactCableReach, (&str, ReachEnd), (&str, ReachEnd))> = None;
        let mut unknown = std::collections::BTreeSet::new();
        let mut exact = true;
        for (a, b) in pairs {
            let (Some(ta), Some(tb)) = (terminals.get(a), terminals.get(b)) else {
                continue;
            };
            let mated = |t: &AssemblyTermination| matches!(t, AssemblyTermination::Mated { .. });
            if !mated(ta) || !mated(tb) {
                continue;
            }
            let ea = self.terminal_end(ta);
            let eb = self.terminal_end(tb);
            if ea.is_none() {
                unknown.insert(a);
            }
            if eb.is_none() {
                unknown.insert(b);
            }
            let (Some(ea), Some(eb)) = (ea, eb) else {
                continue;
            };
            exact &= !ea.is_region() && !eb.is_region();
            let reach = minimum_reach(&ea, &eb);
            if best
                .as_ref()
                .is_none_or(|(current, ..)| reach.span() > current.span())
            {
                best = Some((reach, (a, ea), (b, eb)));
            }
        }
        AssemblyReach::Strands {
            reach: best.as_ref().map(|(reach, ..)| *reach),
            ends: best.map(|(_, a, b)| (a, b)),
            unknown_terminals: unknown.into_iter().collect(),
            exact,
        }
    }
}

/// A located end as the reach reads it: a centre and the radii of the region around it (both zero
/// for an exact point). The pure part of [`ReachEnd`]: the term track builds it from a rack's
/// placed frame and envelope with no [`FabricDef`] (RT-ARCH-1021).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Located {
    pub center_nm: [i64; 3],
    pub horizontal_radius_nm: u64,
    pub vertical_radius_nm: u64,
}

/// The horizontal and vertical radii, in nanometers, of the region a rack envelope bounds: the
/// footprint diagonal rounded up, and the full height.
pub fn rack_radii(
    rack: &str,
    envelope: crate::RackEnvelopeMm,
) -> Result<(u64, u64), CableReachError> {
    let width = envelope_value(rack, "width", envelope.width_mm.get())?;
    let depth = envelope_value(rack, "depth", envelope.depth_mm.get())?;
    let height = envelope_value(rack, "height", envelope.height_mm.get())?;
    let horizontal = ceil_sqrt(width * width + depth * depth);
    Ok((
        u64::try_from(horizontal).expect("bounded radius"),
        u64::try_from(height).expect("bounded height"),
    ))
}

/// The region of a placed and enveloped rack, with its centre where the rack is.
pub fn rack_region(
    rack: &str,
    envelope: crate::RackEnvelopeMm,
    center_nm: [i64; 3],
) -> Result<Located, CableReachError> {
    let (horizontal_radius_nm, vertical_radius_nm) = rack_radii(rack, envelope)?;
    Ok(Located {
        center_nm,
        horizontal_radius_nm,
        vertical_radius_nm,
    })
}

impl ReachEnd<'_> {
    /// The centre and radii this end is located by.
    pub fn located(&self) -> Located {
        let (center_nm, h, v) = located(self);
        Located {
            center_nm,
            horizontal_radius_nm: h as u64,
            vertical_radius_nm: v as u64,
        }
    }
}

fn located(end: &ReachEnd) -> ([i64; 3], u128, u128) {
    match end {
        ReachEnd::Exact { nm, .. } | ReachEnd::Derived { nm, .. } => (*nm, 0, 0),
        ReachEnd::Rack {
            center_nm,
            horizontal_radius_nm,
            vertical_radius_nm,
            ..
        } => (
            *center_nm,
            u128::from(*horizontal_radius_nm),
            u128::from(*vertical_radius_nm),
        ),
    }
}

/// The exact integer lower bound on the straight-line distance between any
/// realizable points of two located ends. Between two exact points it is the
/// exact span.
pub fn minimum_reach(a: &ReachEnd, b: &ReachEnd) -> ExactCableReach {
    minimum_reach_located(a.located(), b.located())
}

/// [`minimum_reach`] over bare located ends: the one rule both tracks call.
pub fn minimum_reach_located(a: Located, b: Located) -> ExactCableReach {
    let (pa, ha, va) = (
        a.center_nm,
        u128::from(a.horizontal_radius_nm),
        u128::from(a.vertical_radius_nm),
    );
    let (pb, hb, vb) = (
        b.center_nm,
        u128::from(b.horizontal_radius_nm),
        u128::from(b.vertical_radius_nm),
    );
    let delta = |axis: usize| (i128::from(pa[axis]) - i128::from(pb[axis])).unsigned_abs();
    let (dx, dy, dz) = (delta(0), delta(1), delta(2));
    let horizontal_squared = dx * dx + dz * dz;
    let gap_h_squared = if ha == 0 && hb == 0 {
        horizontal_squared
    } else {
        // Rounding the center distance down keeps the bound a lower bound.
        horizontal_squared.isqrt().saturating_sub(ha + hb).pow(2)
    };
    let gap_v = dy.saturating_sub(va + vb);
    reach_from_squared_gap_nm(gap_h_squared + gap_v * gap_v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cable_assembly::{
        AssemblyPosition, AssemblyStrand, AssemblyTerminalRole, CableAssemblyTerminal,
    };
    use crate::{
        GraphHierarchyNodeDef, PortDef, PortDirection, PositionDef, RackEnvelopeMm, SwitchDef,
    };
    use std::num::NonZeroU64;

    fn envelope(width: u64, depth: u64, height: u64) -> RackEnvelopeMm {
        RackEnvelopeMm {
            width_mm: NonZeroU64::new(width).unwrap(),
            depth_mm: NonZeroU64::new(depth).unwrap(),
            height_mm: NonZeroU64::new(height).unwrap(),
        }
    }

    fn at_mm(mm: [i64; 3]) -> PositionDef {
        PositionDef {
            x: mm[0] as f64 / 1000.0,
            y: mm[1] as f64 / 1000.0,
            z: mm[2] as f64 / 1000.0,
        }
    }

    fn node(path: &str, parent: Option<&str>, kind: NodeKind, order: u32) -> GraphHierarchyNodeDef {
        GraphHierarchyNodeDef {
            local_id: path.rsplit('/').next().unwrap().into(),
            path: path.into(),
            parent_path: parent.map(Into::into),
            kind,
            logical_plane_ordinal: None,
            sibling_order: order,
            traversal_order: order,
        }
    }

    fn rack(id: &str, position: Option<[i64; 3]>, envelope_mm: Option<RackEnvelopeMm>) -> RackDef {
        RackDef {
            id: id.into(),
            row: None,
            position: None,
            position_3d: position.map(at_mm),
            rack_type: "rack".into(),
            template: None,
            part: None,
            rotation_udeg: None,
            orientation: None,
            envelope_mm,
        }
    }

    /// Racks `a` and `b` with one switch each (`a/sw`, `b/sw`) owning ports
    /// `a/sw/p0..` and `b/sw/p0..`, plus an unracked switch `loose`.
    fn fabric(b_x: i64) -> FabricDef {
        let mut fabric = FabricDef::new("reach");
        fabric.graph_hierarchy = vec![
            node("a", None, NodeKind::Rack, 0),
            node("a/sw", Some("a"), NodeKind::Switch, 1),
            node("b", None, NodeKind::Rack, 2),
            node("b/sw", Some("b"), NodeKind::Switch, 3),
            node("loose", None, NodeKind::Switch, 4),
        ];
        for owner in ["a/sw", "b/sw", "loose"] {
            fabric.switches.push(SwitchDef {
                name: owner.into(),
                path: owner.into(),
                ports: (0..4)
                    .map(|index| PortDef {
                        index,
                        path: format!("{owner}/p{index}"),
                        direction: PortDirection::Down,
                    })
                    .collect(),
                ..SwitchDef::default()
            });
        }
        fabric.racks = vec![
            rack("a", Some([0, 0, 0]), Some(envelope(600, 1000, 2000))),
            rack("b", Some([b_x, 0, 0]), Some(envelope(600, 1000, 2000))),
        ];
        fabric
    }

    fn connector(id: &str, bind_port: Option<&str>, position: Option<[i64; 3]>) -> ConnectorDef {
        ConnectorDef {
            authored_cable_id: None,
            id: ConnectorId::parse(id),
            connector_type: "Mpo8".into(),
            bind_port: bind_port.map(Into::into),
            parent: None,
            parent_index: None,
            position: position.map(at_mm),
            mate_key: Some("pair".into()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: None,
            part: None,
            medium: None,
        }
    }

    /// Independent oracle: the realized distance rounded up to a millimeter.
    fn ceil_distance(a: [i128; 3], b: [i128; 3]) -> u128 {
        let d: u128 = (0..3).map(|i| (a[i] - b[i]).unsigned_abs().pow(2)).sum();
        ceil_sqrt(d)
    }

    #[test]
    fn rack_envelope_bound_never_exceeds_a_realizable_connector_distance() {
        let mut state = 0x853c_49e6_748f_ea9bu64;
        let mut next = |bound: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % bound
        };
        // A footprint rotated by a 3-4-5 rotation keeps integer points when
        // the offsets along its sides are multiples of 5.
        let realize = |next: &mut dyn FnMut(u64) -> u64,
                       center: [i128; 3],
                       w: i128,
                       d: i128,
                       h: i128|
         -> ([i128; 3], [i128; 3]) {
            let rotated = next(2) == 1;
            let (ux, uz, vx, vz) = if rotated { (3, 4, -4, 3) } else { (5, 0, 0, 5) };
            // Box corner `origin`; edges along u (w) and v (d) scaled by 1/5.
            let edge = |s: i128, t: i128| [(ux * s + vx * t) / 5, (uz * s + vz * t) / 5];
            // Reference point: a corner, the center or an interior point.
            let (rs, rt, ry) = match next(3) {
                0 => (0, 0, 0),
                1 => (w / 2, d / 2, h / 2),
                _ => (
                    w * (next(5) as i128) / 5,
                    d * (next(5) as i128) / 5,
                    h * (next(5) as i128) / 5,
                ),
            };
            let reference_offset = edge(rs, rt);
            let origin = [
                center[0] - reference_offset[0],
                center[1] - ry,
                center[2] - reference_offset[1],
            ];
            // Connector point: a corner or an interior point.
            let (ps, pt, py) = if next(2) == 0 {
                (
                    w * (next(2) as i128),
                    d * (next(2) as i128),
                    h * (next(2) as i128),
                )
            } else {
                (
                    w * (next(6) as i128) / 5,
                    d * (next(6) as i128) / 5,
                    h * (next(6) as i128) / 5,
                )
            };
            let point_offset = edge(ps.min(w), pt.min(d));
            let point = [
                origin[0] + point_offset[0],
                origin[1] + py.min(h),
                origin[2] + point_offset[1],
            ];
            (origin, point)
        };
        let mut positive = 0;
        for _ in 0..5_000 {
            let dims = |next: &mut dyn FnMut(u64) -> u64| {
                // Multiples of 50 keep every sampled fraction (0, 1/5 ..
                // 5/5, 1/2) of a side a multiple of 5, so rotated points
                // stay exact integers.
                [
                    50 * (1 + next(40)) as i128,
                    50 * (1 + next(40)) as i128,
                    50 * (1 + next(50)) as i128,
                ]
            };
            let [wa, da, ha] = dims(&mut next);
            let [wb, db, hb] = dims(&mut next);
            let ca = [
                next(20_000) as i128,
                next(5_000) as i128,
                next(20_000) as i128,
            ];
            let cb = [
                next(20_000) as i128,
                next(5_000) as i128,
                next(20_000) as i128,
            ];
            let (_, pa) = realize(&mut next, ca, wa, da, ha);
            let (_, pb) = realize(&mut next, cb, wb, db, hb);
            let ra = rack(
                "a",
                Some(ca.map(|v| v as i64)),
                Some(envelope(wa as u64, da as u64, ha as u64)),
            );
            let rb = rack(
                "b",
                Some(cb.map(|v| v as i64)),
                Some(envelope(wb as u64, db as u64, hb as u64)),
            );
            fn region(r: &RackDef, c: [i128; 3], w: i128, d: i128, h: i128) -> ReachEnd<'_> {
                ReachEnd::Rack {
                    rack: r,
                    center_nm: c.map(|v| v as i64),
                    horizontal_radius_nm: ceil_sqrt((w * w + d * d) as u128) as u64,
                    vertical_radius_nm: h as u64,
                }
            }
            let ea = region(&ra, ca, wa, da, ha);
            let eb = region(&rb, cb, wb, db, hb);
            let bound = minimum_reach(&ea, &eb).span().nm();
            positive += usize::from(bound > 0);
            assert!(
                u128::from(bound) <= ceil_distance(pa, pb),
                "bound {bound} exceeds realized {pa:?} -> {pb:?}"
            );
            // The exact-point to region bound is sound too.
            let exact = connector("x", None, Some(pa.map(|v| v as i64)));
            let point = ReachEnd::Exact {
                connector: &exact,
                nm: pa.map(|v| v as i64),
            };
            assert!(u128::from(minimum_reach(&point, &eb).span().nm()) <= ceil_distance(pa, pb));
        }
        assert!(
            positive > 1_000,
            "the sample must exercise positive bounds: {positive}"
        );

        // A deliberately broken bound (half the diagonal as the radius) is
        // exceeded by a realizable pair with corner references.
        let half = |w: i128, d: i128| ceil_sqrt((w * w + d * d) as u128) / 2;
        let (w, d) = (600i128, 1000i128);
        // Rack A references its corner at x=0 and extends to +x; rack B
        // references its corner at x=3000 and extends to -x.
        let pa = [w, 0, 0];
        let pb = [3000 - w, 0, 0];
        let broken_gap = 3000u128.saturating_sub(2 * half(w, d));
        assert!(
            broken_gap > ceil_distance(pa, pb),
            "half-diagonal bound would be unsound"
        );
        let ra = rack("a", Some([0, 0, 0]), Some(envelope(600, 1000, 2000)));
        let rb = rack("b", Some([3000, 0, 0]), Some(envelope(600, 1000, 2000)));
        let index_fabric = FabricDef {
            racks: vec![ra, rb],
            ..FabricDef::new("broken")
        };
        let index = CableReachIndex::build(&index_fabric).unwrap();
        let bound = minimum_reach(&index.regions["a"].end(), &index.regions["b"].end());
        // Index regions hold exact nanometers; the realized points are millimeters.
        assert!(u128::from(bound.span().nm()) <= ceil_distance(pa, pb) * 1_000_000);
    }

    #[test]
    fn exact_positions_override_envelopes_and_unknown_racks_make_no_claim() {
        let mut fabric = fabric(10_000);
        fabric
            .racks
            .push(rack("unplaced", None, Some(envelope(600, 1000, 2000))));
        fabric
            .racks
            .push(rack("unenveloped", Some([0, 0, 0]), None));
        let index = CableReachIndex::build(&fabric).unwrap();
        // An exact position is a point even inside an enveloped rack.
        let pinned = connector("pinned", Some("a/sw/p0"), Some([10, 20, 30]));
        assert!(matches!(
            index.connector_end(&pinned).unwrap(),
            Some(ReachEnd::Exact {
                nm: [10_000_000, 20_000_000, 30_000_000],
                ..
            })
        ));
        let racked = connector("racked", Some("b/sw/p1"), None);
        assert_eq!(
            index
                .connector_end(&racked)
                .unwrap()
                .and_then(|e| e.rack().map(|r| r.id.clone())),
            Some("b".to_owned())
        );
        let gap = minimum_reach(
            &index
                .connector_end(&connector("x", Some("a/sw/p0"), None))
                .unwrap()
                .unwrap(),
            &index.connector_end(&racked).unwrap().unwrap(),
        );
        // The envelope radius is sqrt(600^2 + 1000^2) mm, rounded up to the next
        // nanometer: 1166.190379 mm.
        assert_eq!(
            gap.span(),
            crate::Length::from_nm(10_000_000_000 - 2 * 1_166_190_379)
        );
        for unknown in [
            connector("loose", Some("loose/p0"), None),
            connector("unresolved", Some("nowhere/p0"), None),
            connector("unbound", None, None),
        ] {
            assert!(
                index.connector_end(&unknown).unwrap().is_none(),
                "{}",
                unknown.id
            );
        }
        // Racks without a position or envelope locate nothing.
        let mut sparse = fabric.clone();
        sparse.racks[0].position_3d = None;
        sparse.racks[1].envelope_mm = None;
        let index = CableReachIndex::build(&sparse).unwrap();
        assert!(!index.has_regions());
        assert!(index.connector_end(&racked).unwrap().is_none());

        let mut off_grid = fabric.clone();
        off_grid.racks[0].position_3d = Some(PositionDef {
            x: 0.000_000_000_1,
            y: 0.0,
            z: 0.0,
        });
        assert!(matches!(
            CableReachIndex::build(&off_grid),
            Err(CableReachError::RackPosition {
                source: CableGeometryError::NonNanometerCoordinate { .. },
                ..
            })
        ));
        let mut huge = fabric.clone();
        huge.racks[0].envelope_mm = Some(envelope(MAX_ENVELOPE_MILLIMETERS + 1, 1, 1));
        assert!(matches!(
            CableReachIndex::build(&huge),
            Err(CableReachError::EnvelopeRange { .. })
        ));
    }

    /// RT-ARCH-754 review: an exact connector position bound to a port or
    /// panel inside a placed, enveloped rack must lie inside that rack's
    /// region; a point outside it contradicts the authored rack facts.
    #[test]
    fn exact_position_outside_its_bound_rack_envelope_is_rejected() {
        let fabric = fabric(10_000);
        let index = CableReachIndex::build(&fabric).unwrap();
        // Rack a is at the origin: horizontal radius 1166.190379 mm, vertical 2000.
        for inside in [[1_000, 0, 0], [0, 2_000, 0], [0, -2_000, 1_166]] {
            let pinned = connector("in", Some("a/sw/p0"), Some(inside));
            assert!(
                matches!(
                    index.connector_end(&pinned),
                    Ok(Some(ReachEnd::Exact { .. }))
                ),
                "{inside:?}"
            );
        }
        for outside in [[1_167, 0, 0], [0, 2_001, 0], [10_000, 0, 0]] {
            let pinned = connector("out", Some("a/sw/p0"), Some(outside));
            let error = index.connector_end(&pinned).unwrap_err();
            assert!(
                matches!(&error, CableReachError::OutsideRackEnvelope { rack, .. } if rack == "a"),
                "{outside:?}: {error:?}"
            );
            assert!(error.to_string().contains("outside"), "{error}");
        }
        // An exact point on an unracked or unplaced port makes no rack claim.
        let loose = connector("loose", Some("loose/p0"), Some([99_000, 0, 0]));
        assert!(index.connector_end(&loose).unwrap().is_some());
    }

    fn terminal(
        id: &str,
        role: AssemblyTerminalRole,
        termination: AssemblyTermination,
    ) -> CableAssemblyTerminal {
        CableAssemblyTerminal {
            id: id.into(),
            role,
            connector_type: Some("Mpo8".into()),
            positions: 2,
            termination,
        }
    }

    fn mated(port: &str, lanes: &[&str]) -> AssemblyTermination {
        AssemblyTermination::Mated {
            bind_port: port.into(),
            lane_ports: lanes.iter().map(|p| (*p).into()).collect(),
        }
    }

    fn strand(a: &str, b: &str, position: u16) -> AssemblyStrand {
        AssemblyStrand {
            a: AssemblyPosition {
                terminal: a.into(),
                position,
            },
            b: AssemblyPosition {
                terminal: b.into(),
                position,
            },
        }
    }

    fn assembly(
        terminals: Vec<CableAssemblyTerminal>,
        strands: Vec<AssemblyStrand>,
    ) -> CableAssemblyDef {
        CableAssemblyDef {
            schema_version: crate::cable_assembly::CABLE_ASSEMBLY_SCHEMA_VERSION,
            id: "harness".into(),
            part: None,
            medium: crate::CableMedium::Fiber,
            length_nm: crate::Length::from_cm(300),
            terminals,
            strands,
            members: Vec::new(),
        }
    }

    #[test]
    fn strand_assembly_reach_is_the_farthest_resolved_mated_strand_pair() {
        use AssemblyTerminalRole::{Branch, Common};
        let fabric = fabric(20_000);
        let index = CableReachIndex::build(&fabric).unwrap();
        let harness = assembly(
            vec![
                terminal("common", Common, mated("a/sw/p0", &[])),
                terminal("near", Branch, mated("a/sw/p1", &[])),
                terminal("far", Branch, mated("b/sw/p0", &[])),
                terminal("dark", Branch, AssemblyTermination::Unmated {}),
                terminal("lost", Branch, mated("nowhere/p0", &[])),
                terminal("laned", Branch, mated("face", &["b/sw/p1", "b/sw/p2"])),
                terminal("split", Branch, mated("face2", &["a/sw/p2", "b/sw/p3"])),
            ],
            vec![
                strand("common", "near", 0),
                strand("common", "far", 1),
                strand("common", "dark", 0),
                strand("common", "lost", 1),
                strand("common", "laned", 0),
                strand("common", "split", 1),
            ],
        );
        let AssemblyReach::Strands {
            reach,
            ends,
            unknown_terminals,
            ..
        } = index.assembly_reach(&harness)
        else {
            panic!("strand assembly");
        };
        assert_eq!(
            reach.unwrap().span().nm(),
            20_000_000_000 - 2 * 1_166_190_379
        );
        let ((a, _), (b, eb)) = ends.unwrap();
        assert_eq!(a, "common");
        assert!(b == "far" || b == "laned", "{b}");
        assert_eq!(eb.rack().unwrap().id, "b");
        // An unmated branch adds nothing; unresolvable mated terminals and
        // lane ports split across racks are listed, not hidden.
        assert_eq!(unknown_terminals, vec!["lost", "split"]);

        let mut membership = harness.clone();
        membership
            .members
            .push(crate::cable_assembly::AssemblyMember {
                segment_cable_id: "member".into(),
                a_terminal: "common".into(),
                b_terminal: "far".into(),
            });
        assert!(matches!(
            index.assembly_reach(&membership),
            AssemblyReach::NotApplicable
        ));
    }
}
