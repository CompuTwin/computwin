//! Cable polylines for viewers. Assignment and geometry stay in Rust; clients
//! draw the returned points without choosing corridors or inventing bends.

use std::collections::HashMap;

use fabric_model::{MaterializedView, MvCableRoute, MvRouteStatus, PathwaySegment};
use serde::Serialize;

use crate::layout::{LayoutResponse, RackLayout};

type Point = [f64; 3];
type RowKey<'a> = (Option<&'a str>, &'a str);

// Presentation guidance when no facility/pathway routing has been authored.
// These clearances are not stock length, installation, or constraint evidence.
const CABINET_CLEARANCE_M: f64 = 0.3;
const LOCAL_PATCH_CLEARANCE_M: f64 = 0.025;
const OVERHEAD_CLEARANCE_M: f64 = 0.175;
const POINT_EPSILON_M: f64 = 1e-5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CableRouteKind {
    LayoutGuidance,
    AssignedPathway,
    Unavailable,
}

/// Ordered connector-A-to-connector-B polyline and its provenance.
#[derive(Debug, Clone, Serialize)]
pub struct CableRenderRoute {
    pub kind: CableRouteKind,
    pub points: Vec<Point>,
    pub pathway_segments: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl CableRenderRoute {
    fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            kind: CableRouteKind::Unavailable,
            points: vec![],
            pathway_segments: vec![],
            length_m: None,
            reason: Some(reason.into()),
        }
    }

    fn available(kind: CableRouteKind, points: Vec<Point>, pathway_segments: Vec<String>) -> Self {
        let mut distinct = Vec::with_capacity(points.len());
        for point in points {
            if distinct.last().is_none_or(|last| *last != point) {
                distinct.push(point);
            }
        }
        if distinct.len() < 2 {
            return Self::unavailable("Route has no distinct positioned span.");
        }
        let length_m: f64 = distinct
            .windows(2)
            .map(|pair| distance(pair[0], pair[1]))
            .sum();
        if !length_m.is_finite()
            || !distinct
                .iter()
                .flatten()
                .all(|value| (*value as f32).is_finite())
        {
            return Self::unavailable("Route coordinates exceed the viewer's numeric range.");
        }
        Self {
            kind,
            points: distinct,
            pathway_segments,
            length_m: Some(length_m),
            reason: None,
        }
    }
}

/// Index once per request batch, then resolve each cable using exact packed
/// ownership and crossing metadata. Opaque names are never parsed as locations.
pub struct CableRouteContext<'a> {
    layout: &'a LayoutResponse,
    assigned: HashMap<&'a str, Vec<&'a MvCableRoute>>,
    segments: HashMap<String, Vec<&'a PathwaySegment>>,
    row_tops: HashMap<RowKey<'a>, f64>,
    requires_assignment: bool,
}

impl<'a> CableRouteContext<'a> {
    pub fn new(mv: &'a MaterializedView, layout: &'a LayoutResponse) -> Self {
        let mut assigned: HashMap<&str, Vec<&MvCableRoute>> = HashMap::new();
        for route in &mv.cable_routes {
            assigned.entry(&route.cable_id).or_default().push(route);
        }
        let mut segments: HashMap<String, Vec<&PathwaySegment>> = HashMap::new();
        for pathway in &mv.pathways {
            for (index, segment) in pathway.segments.iter().enumerate() {
                segments
                    .entry(segment.stable_id(pathway, index))
                    .or_default()
                    .push(segment);
            }
        }
        let mut row_tops: HashMap<RowKey<'_>, f64> = HashMap::new();
        for rack in &layout.racks {
            if let Some(row) = rack.row.as_deref() {
                row_tops
                    .entry((rack.hall_id.as_deref(), row))
                    .and_modify(|top| *top = top.max(rack.y + rack.height))
                    .or_insert(rack.y + rack.height);
            }
        }
        Self {
            layout,
            assigned,
            segments,
            row_tops,
            requires_assignment: !mv.pathways.is_empty()
                || !mv.route_policies.is_empty()
                || mv
                    .facility
                    .as_ref()
                    .is_some_and(|facility| !facility.obstacles.is_empty()),
        }
    }

    pub fn resolve(
        &self,
        cable_id: &str,
        a: Point,
        b: Point,
        rack_a: u32,
        rack_b: u32,
        cross_x: Option<f32>,
    ) -> CableRenderRoute {
        if !a.iter().chain(b.iter()).all(|value| value.is_finite()) {
            return CableRenderRoute::unavailable("Connector coordinates are not finite.");
        }
        let (Some(ra), Some(rb)) = (
            self.layout.racks.get(rack_a as usize),
            self.layout.racks.get(rack_b as usize),
        ) else {
            return CableRenderRoute::unavailable("Exact endpoint rack ownership is unavailable.");
        };
        if let Some(routes) = self.assigned.get(cable_id) {
            if routes.len() != 1 {
                return CableRenderRoute::unavailable("Cable has ambiguous pathway assignments.");
            }
            return self.assigned_route(routes[0], a, b, ra, rb);
        }
        if self.requires_assignment {
            return CableRenderRoute::unavailable(
                "No cable route is assigned in the authored facility/pathway model.",
            );
        }
        self.layout_route(a, b, ra, rb, cross_x)
    }

    fn assigned_route(
        &self,
        route: &MvCableRoute,
        a: Point,
        b: Point,
        ra: &RackLayout,
        rb: &RackLayout,
    ) -> CableRenderRoute {
        if !matches!(route.status, MvRouteStatus::Valid) || !route.violations.is_empty() {
            return CableRenderRoute::unavailable(format!(
                "Assigned route is {:?}. {}",
                route.status,
                route.violations.join("; ")
            ));
        }
        let mut paths = Vec::new();
        for id in &route.pathway_segments {
            let Some(segments) = self.segments.get(id) else {
                return CableRenderRoute::unavailable(format!(
                    "Assigned pathway segment '{id}' is missing."
                ));
            };
            if segments.len() != 1 {
                return CableRenderRoute::unavailable(format!(
                    "Assigned pathway segment '{id}' is ambiguous."
                ));
            }
            let segment = segments[0];
            if segment.blocked || !segment.blocked_by.is_empty() {
                return CableRenderRoute::unavailable(format!(
                    "Assigned pathway segment '{id}' is blocked."
                ));
            }
            if segment.polyline.len() < 2
                || !segment
                    .polyline
                    .iter()
                    .flatten()
                    .all(|value| value.is_finite())
            {
                return CableRenderRoute::unavailable(format!(
                    "Assigned pathway segment '{id}' has no valid polyline."
                ));
            }
            paths.push(segment.polyline.as_slice());
        }
        let Some(mut points) = join_assigned_segments(&paths, a, b) else {
            return CableRenderRoute::unavailable(
                "Assigned pathway segments are empty or disconnected.",
            );
        };
        let mut joined = access_points(a, ra, points[0]);
        joined.append(&mut points);
        let mut destination = access_points(b, rb, *joined.last().unwrap());
        destination.reverse();
        joined.extend(destination);
        CableRenderRoute::available(
            CableRouteKind::AssignedPathway,
            joined,
            route.pathway_segments.clone(),
        )
    }

    fn layout_route(
        &self,
        a: Point,
        b: Point,
        ra: &RackLayout,
        rb: &RackLayout,
        cross_x: Option<f32>,
    ) -> CableRenderRoute {
        if ra.id == rb.id {
            // A local patch uses the connector face and a cabinet-side riser.
            // Opposite faces go around a side rather than through the chassis.
            let side_sign = if a[0] + b[0] < 2.0 * ra.x { -1.0 } else { 1.0 };
            let side_x = ra.x + side_sign * (ra.width / 2.0 + LOCAL_PATCH_CLEARANCE_M);
            let exit_a = cabinet_exit_with_clearance(a, ra, LOCAL_PATCH_CLEARANCE_M);
            let exit_b = cabinet_exit_with_clearance(b, rb, LOCAL_PATCH_CLEARANCE_M);
            let cross_y = a[1].max(b[1]);
            let points = vec![
                a,
                exit_a,
                [side_x, a[1], exit_a[2]],
                [side_x, cross_y, exit_a[2]],
                [side_x, cross_y, exit_b[2]],
                [side_x, b[1], exit_b[2]],
                exit_b,
                b,
            ];
            return CableRenderRoute::available(CableRouteKind::LayoutGuidance, points, vec![]);
        }
        let exit_a = cabinet_exit(a, ra);
        let exit_b = cabinet_exit(b, rb);
        let (Some(row_a), Some(row_b)) = (ra.row.as_deref(), rb.row.as_deref()) else {
            return CableRenderRoute::unavailable(
                "Exact row membership is unavailable for an inter-rack cable.",
            );
        };
        if ra.hall_id != rb.hall_id || (ra.y - rb.y).abs() > POINT_EPSILON_M {
            return CableRenderRoute::unavailable(
                "A cable between halls or floors needs an assigned pathway.",
            );
        }
        let height = self.row_tops[&(ra.hall_id.as_deref(), row_a)]
            .max(self.row_tops[&(rb.hall_id.as_deref(), row_b)])
            .max(a[1])
            .max(b[1])
            + OVERHEAD_CLEARANCE_M;
        let crossing = if row_a == row_b {
            // Same-row connectors may leave opposite cabinet faces.
            a[0].min(b[0])
        } else {
            let Some(crossing) = cross_x.filter(|value| value.is_finite()) else {
                return CableRenderRoute::unavailable(
                    "Engine cross-row crossing coordinate is unavailable.",
                );
            };
            f64::from(crossing)
        };
        let mut points = vec![a, exit_a, [a[0], height, exit_a[2]]];
        if row_a != row_b || (exit_a[2] - exit_b[2]).abs() > POINT_EPSILON_M {
            points.extend([[crossing, height, exit_a[2]], [crossing, height, exit_b[2]]]);
        }
        points.extend([[b[0], height, exit_b[2]], exit_b, b]);
        CableRenderRoute::available(CableRouteKind::LayoutGuidance, points, vec![])
    }
}

fn cabinet_exit(point: Point, rack: &RackLayout) -> Point {
    cabinet_exit_with_clearance(point, rack, CABINET_CLEARANCE_M)
}

fn cabinet_exit_with_clearance(point: Point, rack: &RackLayout, clearance: f64) -> Point {
    let sign = if point[2] < rack.z { -1.0 } else { 1.0 };
    [
        point[0],
        point[1],
        rack.z + sign * (rack.depth / 2.0 + clearance).max((point[2] - rack.z).abs()),
    ]
}

fn access_points(endpoint: Point, rack: &RackLayout, path_point: Point) -> Vec<Point> {
    if same_point(endpoint, path_point) {
        return vec![endpoint];
    }
    let exit = cabinet_exit(endpoint, rack);
    vec![
        endpoint,
        exit,
        [exit[0], path_point[1], exit[2]],
        [exit[0], path_point[1], path_point[2]],
        path_point,
    ]
}

fn distance(a: Point, b: Point) -> f64 {
    (0..3)
        .map(|axis| (a[axis] - b[axis]).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn same_point(a: Point, b: Point) -> bool {
    distance(a, b) <= POINT_EPSILON_M
}

// Orient only the assigned chain; never choose or reorder pathway segments by
// proximity. Disconnected segments remain unavailable instead of gaining a
// fabricated straight bridge. Proximity only chooses A/B direction of a chain.
fn join_assigned_segments(paths: &[&[Point]], a: Point, b: Point) -> Option<Vec<Point>> {
    let first = *paths.first()?;
    for reverse in [false, true] {
        let mut points = first.to_vec();
        if reverse {
            points.reverse();
        }
        let mut connected = true;
        for path in &paths[1..] {
            let last = *points.last()?;
            if same_point(last, path[0]) {
                points.extend(path.iter().skip(1));
            } else if same_point(last, *path.last()?) {
                points.extend(path.iter().rev().skip(1));
            } else {
                connected = false;
                break;
            }
        }
        if connected {
            let start = points[0];
            let end = *points.last()?;
            if distance(a, start) + distance(b, end) > distance(a, end) + distance(b, start) {
                points.reverse();
            }
            return Some(points);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn materialized() -> MaterializedView {
        serde_json::from_value(serde_json::json!({"units": "m", "racks": [], "panels": [],
            "devices": [], "connectors": [], "cables": [], "strands": [], "bundles": [], "bom": []})).unwrap()
    }

    fn rack(id: &str, row: Option<&str>, x: f64, y: f64, z: f64, height: f64) -> RackLayout {
        RackLayout {
            position_kind: crate::layout::PositionKind::Materialized,
            id: id.into(),
            hall_id: Some("opaque/hall".into()),
            row: row.map(str::to_owned),
            position: None,
            rack_type: "standard".into(),
            x,
            y,
            z,
            width: 0.6,
            height,
            depth: 1.0,
        }
    }

    fn layout() -> LayoutResponse {
        LayoutResponse {
            racks: vec![
                rack("rack/a", Some("row/a"), 0.0, 5.0, 0.0, 2.0),
                rack("rack/b", Some("row/b"), 2.0, 5.0, 4.0, 2.0),
                rack("rack/tall", Some("row/a"), 1.0, 5.0, 0.0, 4.0),
            ],
            devices: vec![],
            panels: vec![],
            rack_equipment: vec![],
            unplaced_devices: vec![],
        }
    }

    #[test]
    fn crossing_uses_packed_guidance_and_clears_tall_racks_on_the_actual_floor() {
        let mv = materialized();
        let layout = layout();
        let context = CableRouteContext::new(&mv, &layout);
        let a = [-0.1, 6.0, 0.45];
        let b = [2.2, 6.5, 4.45];
        let route = context.resolve("opaque cable", a, b, 0, 1, Some(13.25));
        assert_eq!(route.kind, CableRouteKind::LayoutGuidance);
        assert!(route.points.contains(&[13.25, 9.175, 0.8]));
        assert!(route.points.contains(&[13.25, 9.175, 4.8]));
        assert_eq!(route.points.first(), Some(&a));
        assert_eq!(route.points.last(), Some(&b));
        let reverse = context.resolve("opaque cable", b, a, 1, 0, Some(13.25));
        assert_eq!(
            route.points,
            reverse.points.into_iter().rev().collect::<Vec<_>>()
        );
    }

    #[test]
    fn local_patches_follow_connector_faces_and_do_not_visit_an_overhead_tray() {
        let mv = materialized();
        let layout = layout();
        let context = CableRouteContext::new(&mv, &layout);
        let a = [0.0, 6.0, 0.375];
        for z in [-0.4, 0.4] {
            let b = [0.1, 5.5, z];
            let route = context.resolve("local", a, b, 0, 0, None);
            assert_eq!(route.kind, CableRouteKind::LayoutGuidance);
            assert!(route.points.iter().all(|point| point[1] <= 6.0));
            if z < 0.0 {
                let crossing = route
                    .points
                    .windows(2)
                    .find(|span| span[0][2] > 0.0 && span[1][2] < 0.0)
                    .unwrap();
                assert!(crossing[0][0] > layout.racks[0].width / 2.0);
            }
            let reverse = context.resolve("local", b, a, 0, 0, None);
            assert_eq!(
                route.points,
                reverse.points.into_iter().rev().collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn local_panel_patch_stays_close_to_the_cabinet_and_uses_the_nearer_side() {
        let mv = materialized();
        let layout = layout();
        let context = CableRouteContext::new(&mv, &layout);
        let a = [-0.2, 6.9, 0.3];
        let b = [-0.15, 6.3, 0.375];
        let route = context.resolve("panel patch", a, b, 0, 0, None);
        assert_eq!(route.kind, CableRouteKind::LayoutGuidance);
        assert_eq!(route.points.first(), Some(&a));
        assert_eq!(route.points.last(), Some(&b));
        assert!(
            route
                .points
                .iter()
                .all(|p| p[0].abs() <= 0.35 && p[2].abs() <= 0.55),
            "local patch leaves the rack service area: {:?}",
            route.points
        );
        assert!(
            route.points.iter().any(|p| p[0] < -0.24),
            "left-side ports should use the nearer left riser"
        );
        assert!(route.points.iter().all(|p| p[0] < 0.0));
        let reverse = context.resolve("panel patch", b, a, 0, 0, None);
        assert_eq!(
            route.points,
            reverse.points.into_iter().rev().collect::<Vec<_>>()
        );
    }

    #[test]
    fn same_row_needs_no_crossing_but_missing_rows_and_crossings_stay_unavailable() {
        let mv = materialized();
        let mut layout = layout();
        let a = [0.0, 6.0, 0.375];
        let b = [2.0, 6.0, 4.375];
        assert_eq!(
            CableRouteContext::new(&mv, &layout)
                .resolve("x", a, b, 0, 1, None)
                .kind,
            CableRouteKind::Unavailable
        );
        layout.racks[1].row = layout.racks[0].row.clone();
        let route = CableRouteContext::new(&mv, &layout).resolve("x", a, b, 0, 1, None);
        assert_eq!(route.kind, CableRouteKind::LayoutGuidance);
        layout.racks[1].row = None;
        assert_eq!(
            CableRouteContext::new(&mv, &layout)
                .resolve("x", a, b, 0, 1, Some(1.0))
                .kind,
            CableRouteKind::Unavailable
        );
    }

    #[test]
    fn inter_hall_and_inter_floor_cables_require_pathways() {
        let mv = materialized();
        let mut layout = layout();
        let a = [0.0, 6.0, 0.375];
        let b = [2.0, 6.0, 4.375];
        layout.racks[1].hall_id = Some("different hall".into());
        assert_eq!(
            CableRouteContext::new(&mv, &layout)
                .resolve("x", a, b, 0, 1, Some(1.0))
                .kind,
            CableRouteKind::Unavailable
        );
        layout.racks[1].hall_id = layout.racks[0].hall_id.clone();
        layout.racks[1].y += 5.0;
        assert_eq!(
            CableRouteContext::new(&mv, &layout)
                .resolve("x", a, b, 0, 1, Some(1.0))
                .kind,
            CableRouteKind::Unavailable
        );
    }

    #[test]
    fn assigned_chain_orients_connected_segments_without_inventing_bridges() {
        let a = [0.0, 1.0, 0.0];
        let bend = [7.0, 3.0, 0.0];
        let b = [7.0, 3.0, 8.0];
        let first = [bend, a];
        let second = [bend, b];
        let paths: &[&[Point]] = &[&first, &second];
        assert_eq!(
            join_assigned_segments(paths, a, b).unwrap(),
            vec![a, bend, b]
        );
        assert_eq!(
            join_assigned_segments(paths, b, a).unwrap(),
            vec![b, bend, a]
        );
        let disconnected = [[1.0, 2.0, 3.0], b];
        assert!(join_assigned_segments(&[&first, &disconnected], a, b).is_none());
    }

    #[test]
    fn duplicate_assignments_and_blocked_by_metadata_stay_unavailable() {
        let mut mv = materialized();
        let layout = layout();
        let a = [0.0, 6.0, 0.375];
        let b = [2.0, 6.0, 4.375];
        mv.pathways.push(fabric_model::Pathway {
            id: Some("path".into()),
            name: "path".into(),
            pathway_type: "tray".into(),
            description: None,
            room: None,
            max_kg_per_m: None,
            max_fill_ratio: None,
            segments: vec![PathwaySegment {
                id: Some("segment".into()),
                polyline: vec![a, b],
                blocked_by: vec!["column".into()],
                ..Default::default()
            }],
        });
        mv.cable_routes.push(MvCableRoute {
            cable_id: "cable".into(),
            policy: None,
            pathway_segments: vec!["segment".into()],
            length_m: None,
            status: MvRouteStatus::Valid,
            violations: vec![],
        });
        let route = CableRouteContext::new(&mv, &layout).resolve("cable", a, b, 0, 1, Some(1.0));
        assert!(route.reason.unwrap().contains("blocked"));
        mv.cable_routes.push(mv.cable_routes[0].clone());
        let route = CableRouteContext::new(&mv, &layout).resolve("cable", a, b, 0, 1, Some(1.0));
        assert!(route.reason.unwrap().contains("ambiguous"));
    }
}
