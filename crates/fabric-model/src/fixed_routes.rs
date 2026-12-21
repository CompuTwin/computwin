//! Assessment of assigned physical routes, and the exact shortest-valid
//! pathway search behind the `ShortestValid` objective (RT-ARCH-796).
//! All consumers use this projection from authored facts, including streaming views.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    error::{DslError, Result},
    materialized::{MvCableRoute, MvConstraintAnchor, MvConstraintResult, MvRouteStatus},
    physical::{
        FacilityRoom, FacilityShape, FacilitySpec, Pathway, PathwaySegment, RouteObjective,
    },
    FabricDef, PositionDef,
};

/// An authored route obligation, separate from its computed assessment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CableRouteAssignment {
    /// Exact authored physical cable ID, not a selector or generated display name.
    pub cable_id: String,
    pub policy: String,
    /// Ordered, directed segment IDs. Their stored polylines are not auto-reversed.
    pub pathway_segments: Vec<String>,
}

fn invalid(message: impl Into<String>) -> DslError {
    DslError::InvalidTopology(message.into())
}
fn squared_distance<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn point_segment<const N: usize>(p: [f64; N], a: [f64; N], b: [f64; N]) -> f64 {
    let length = squared_distance(a, b);
    let t = if length == 0.0 {
        0.0
    } else {
        ((0..N).map(|i| (p[i] - a[i]) * (b[i] - a[i])).sum::<f64>() / length).clamp(0.0, 1.0)
    };
    squared_distance(p, std::array::from_fn(|i| a[i] + t * (b[i] - a[i])))
}
fn cross(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
pub(crate) fn intersects(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let (ab_c, ab_d, cd_a, cd_b) = (
        cross(a, b, c),
        cross(a, b, d),
        cross(c, d, a),
        cross(c, d, b),
    );
    if ab_c == 0.0 && point_segment(c, a, b) == 0.0
        || ab_d == 0.0 && point_segment(d, a, b) == 0.0
        || cd_a == 0.0 && point_segment(a, c, d) == 0.0
        || cd_b == 0.0 && point_segment(b, c, d) == 0.0
    {
        return true;
    }
    ab_c.signum() != ab_d.signum() && cd_a.signum() != cd_b.signum()
}
fn inside(p: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    let mut result = false;
    for (a, b) in polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .take(polygon.len())
    {
        if point_segment(p, *a, *b) == 0.0 {
            return true;
        }
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            result = !result;
        }
    }
    result
}
fn polygon_hit(a: [f64; 2], b: [f64; 2], polygon: &[[f64; 2]], keepout: f64) -> bool {
    if inside(a, polygon) || inside(b, polygon) {
        return true;
    }
    polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .take(polygon.len())
        .any(|(c, d)| {
            intersects(a, b, *c, *d)
                || [
                    point_segment(a, *c, *d),
                    point_segment(b, *c, *d),
                    point_segment(*c, a, b),
                    point_segment(*d, a, b),
                ]
                .into_iter()
                .fold(f64::INFINITY, f64::min)
                    <= keepout * keepout
        })
}
// Squared segment-to-box distance: between crossings of box planes, the distance
// is a quadratic. Check every interval endpoint and its exact stationary point.
fn box_distance(a: [f64; 3], b: [f64; 3], min: [f64; 3], max: [f64; 3]) -> f64 {
    let delta = std::array::from_fn::<_, 3, _>(|i| b[i] - a[i]);
    let mut times = vec![0.0, 1.0];
    for i in 0..3 {
        if delta[i] != 0.0 {
            for boundary in [min[i], max[i]] {
                let t = (boundary - a[i]) / delta[i];
                if t > 0.0 && t < 1.0 {
                    times.push(t);
                }
            }
        }
    }
    times.sort_by(f64::total_cmp);
    times.dedup();
    let distance = |t: f64| {
        (0..3)
            .map(|i| {
                let p = a[i] + delta[i] * t;
                (p - p.clamp(min[i], max[i])).powi(2)
            })
            .sum::<f64>()
    };
    let mut best = f64::INFINITY;
    for pair in times.windows(2) {
        best = best.min(distance(pair[0])).min(distance(pair[1]));
        let mid = (pair[0] + pair[1]) / 2.0;
        let (mut linear, mut quadratic) = (0.0, 0.0);
        for i in 0..3 {
            let p = a[i] + delta[i] * mid;
            let boundary = if p < min[i] {
                Some(min[i])
            } else if p > max[i] {
                Some(max[i])
            } else {
                None
            };
            if let Some(boundary) = boundary {
                linear += delta[i] * (a[i] - boundary);
                quadratic += delta[i] * delta[i];
            }
        }
        if quadratic > 0.0 {
            let t = (-linear / quadratic).clamp(pair[0], pair[1]);
            best = best.min(distance(t));
        }
    }
    best
}
// Reject an unsupported derived numeric range before cross products, squared
// distances or radius expansion can overflow. Absolute world origin is irrelevant.
fn geometry_safe(a: [f64; 3], b: [f64; 3], shape: &FacilityShape, keepout: f64) -> bool {
    let mut points = vec![a, b];
    let mut expansion = keepout;
    match shape {
        FacilityShape::Circle { center, radius_m } => {
            points.push([center[0], a[1], center[1]]);
            expansion += radius_m;
        }
        FacilityShape::Rect { min, max } => {
            points.extend([[min[0], a[1], min[1]], [max[0], a[1], max[1]]]);
        }
        FacilityShape::Polygon { points: footprint } => {
            points.extend(footprint.iter().map(|p| [p[0], a[1], p[1]]));
        }
        FacilityShape::Box { min, max } => points.extend([*min, *max]),
    }
    let span_squared = (0..3)
        .map(|axis| {
            let min = points.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
            let max = points
                .iter()
                .map(|p| p[axis])
                .fold(f64::NEG_INFINITY, f64::max);
            (max - min + 2.0 * expansion).powi(2)
        })
        .sum::<f64>();
    (span_squared * 16.0).is_finite()
}
fn obstacle_hit(a: [f64; 3], b: [f64; 3], shape: &FacilityShape, keepout: f64) -> bool {
    let (p, q) = ([a[0], a[2]], [b[0], b[2]]);
    match shape {
        FacilityShape::Circle { center, radius_m } => {
            point_segment(*center, p, q) <= (radius_m + keepout).powi(2)
        }
        FacilityShape::Rect { min, max } => polygon_hit(
            p,
            q,
            &[*min, [max[0], min[1]], *max, [min[0], max[1]]],
            keepout,
        ),
        FacilityShape::Polygon { points } => polygon_hit(p, q, points, keepout),
        FacilityShape::Box { min, max } => box_distance(a, b, *min, *max) <= keepout * keepout,
    }
}
fn outside(segment: &PathwaySegment, min: [f64; 3], max: [f64; 3]) -> bool {
    segment
        .polyline
        .iter()
        .any(|point| (0..3).any(|i| point[i] < min[i] || point[i] > max[i]))
}

fn inconsistent_height(room: &crate::physical::FacilityRoom) -> bool {
    match (&room.bounds, room.height_m) {
        (Some(bounds), Some(height)) => {
            let span = bounds.max[1] - bounds.min[1];
            // Permit only arithmetic roundoff when subtracting the authored
            // world coordinates, not a physical clearance or layout tolerance.
            let roundoff = 4.0 * f64::EPSILON * span.abs() + 4.0 * f64::EPSILON * height.abs();
            !span.is_finite() || (span - height).abs() > roundoff
        }
        _ => false,
    }
}

/// Recompute assessments solely from explicit geometry, endpoint and stock facts.
/// Check the independently authored facility and pathways, without reading route assignments.
pub fn context_diagnostics(
    facility: Option<&FacilitySpec>,
    pathways: &[Pathway],
) -> Vec<MvConstraintResult> {
    inspect_context(facility, pathways).0
}

fn inspect_context<'a>(
    facility: Option<&'a FacilitySpec>,
    pathways: &[Pathway],
) -> (Vec<MvConstraintResult>, BTreeMap<&'a str, &'a FacilityRoom>) {
    let mut diagnostics = Vec::new();
    let rooms = facility
        .map(|f| {
            f.rooms
                .iter()
                .map(|r| (r.id.as_str(), r))
                .collect::<BTreeMap<_, _>>()
        })
        .unwrap_or_default();
    for room in rooms.values() {
        if inconsistent_height(room) {
            diagnostics.push(MvConstraintResult {
                id: format!("room-height:{}", room.id),
                severity: "error".into(),
                constraint: "room_height_consistency".into(),
                message: "Authored room height disagrees with its y-axis bounds; no geometry was repaired".into(),
                observed: room.bounds.as_ref().map(|b| b.max[1]-b.min[1]).filter(|v| v.is_finite()),
                limit: room.height_m,
                anchors: vec![MvConstraintAnchor { kind: "room".into(), id: room.id.clone() }],
                suggestion: None,
            });
        }
    }
    for pathway in pathways {
        if let Some(bounds) = pathway
            .room
            .as_deref()
            .and_then(|r| rooms.get(r))
            .and_then(|r| r.bounds.as_ref())
        {
            for (index, segment) in pathway.segments.iter().enumerate() {
                if outside(segment, bounds.min, bounds.max) {
                    let id = segment.stable_id(pathway, index);
                    diagnostics.push(MvConstraintResult {id:format!("pathway-room:{id}"),severity:"error".into(),constraint:"pathway_room_bounds".into(),message:"Authored pathway leaves its declared room bounds; no geometry was repaired".into(),observed:None,limit:None,anchors:vec![MvConstraintAnchor{kind:"pathway_segment".into(),id}],suggestion:None});
                }
            }
        }
    }
    (diagnostics, rooms)
}

/// Absence of assignments preserves unassigned routes. Context inconsistencies
/// are still visible, but do not become invented assignments or feasibility.
pub fn assess(fabric: &FabricDef) -> Result<(Vec<MvCableRoute>, Vec<MvConstraintResult>)> {
    let (diagnostics, rooms) = inspect_context(fabric.facility.as_ref(), &fabric.pathways);
    if fabric.cable_route_assignments.is_empty() {
        return Ok((Vec::new(), diagnostics));
    }
    let facility = fabric
        .facility
        .as_ref()
        .ok_or_else(|| invalid("route assignment requires explicit facility context"))?;
    crate::PhysicalContext {
        facility: facility.clone(),
        pathways: fabric.pathways.clone(),
        route_policies: fabric.route_policies.clone(),
        // Legacy broad classes and selector overrides are checked by mass projection.
        cable_classes: Default::default(),
        trunk_overrides: Vec::new(),
    }
    .validate()
    .map_err(invalid)?;
    let segments = fabric
        .pathways
        .iter()
        .flat_map(|p| {
            p.segments
                .iter()
                .map(move |s| (s.id.as_deref().expect("validated identity"), (p, s)))
        })
        .collect::<BTreeMap<_, _>>();
    let policies = fabric
        .route_policies
        .iter()
        .map(|p| (p.id.as_str(), p))
        .collect::<BTreeMap<_, _>>();
    let mut cables = BTreeMap::<&str, Vec<_>>::new();
    for connector in &fabric.connectors {
        if let Some(id) = connector.authored_cable_id.as_deref() {
            cables.entry(id).or_default().push(connector);
        }
    }
    let mut seen = BTreeSet::new();
    let mut routes = Vec::new();
    for assignment in &fabric.cable_route_assignments {
        if !seen.insert(&assignment.cable_id) {
            return Err(invalid("duplicate cable route assignment"));
        }
        let endpoints = cables
            .get(assignment.cable_id.as_str())
            .ok_or_else(|| invalid("route assignment references unknown authored cable"))?;
        if endpoints.len() != 2
            || endpoints[0].mate_key.is_none()
            || endpoints[0].mate_key != endpoints[1].mate_key
        {
            return Err(invalid(
                "assigned cable requires exactly one authored mate pair",
            ));
        }
        let policy = policies
            .get(assignment.policy.as_str())
            .ok_or_else(|| invalid("route assignment references unknown policy"))?;
        if assignment.pathway_segments.is_empty() {
            return Err(invalid(
                "route assignment requires explicit ordered segments",
            ));
        }
        let mut violations = Vec::new();
        let mut bad = false;
        let mut blocked = false;
        let mut unknown = false;
        let mut points = Vec::<[f64; 3]>::new();
        let mut previous_node = None;
        let mut used = BTreeSet::new();
        for id in &assignment.pathway_segments {
            let (pathway, segment) = segments.get(id.as_str()).ok_or_else(|| {
                invalid(format!("route assignment references unknown segment {id}"))
            })?;
            if !used.insert(id) {
                bad = true;
                violations.push(format!("repeated directed segment {id}"));
            }
            if policy
                .prohibited_pathways
                .iter()
                .any(|p| p == pathway.stable_id())
            {
                bad = true;
                violations.push(format!("prohibited pathway {}", pathway.stable_id()));
            }
            if !points.is_empty()
                && (points.last() != segment.polyline.first()
                    || previous_node != Some(segment.from.as_str()))
            {
                bad = true;
                violations.push(format!("discontinuous directed segment {id}"));
            }
            if segment.from.is_empty() || segment.to.is_empty() {
                unknown = true;
                violations.push(format!("unknown segment endpoint identity {id}"));
            }
            previous_node = Some(segment.to.as_str());
            if points.is_empty() {
                points.extend_from_slice(&segment.polyline);
            } else {
                points.extend_from_slice(&segment.polyline[1..]);
            }
            if segment.blocked {
                blocked = true;
                violations.push(format!("blocked segment {id}"));
            }
            if let Some(room) = pathway.room.as_deref().and_then(|r| rooms.get(r)) {
                if inconsistent_height(room) {
                    bad = true;
                    violations.push(format!("inconsistent authored height for room {}", room.id));
                }
                if let Some(bounds) = &room.bounds {
                    if outside(segment, bounds.min, bounds.max) {
                        bad = true;
                        violations.push(format!("segment {id} leaves room {}", room.id));
                    }
                } else {
                    unknown = true;
                    violations.push(format!("unknown room bounds {}", room.id));
                }
            }
            for obstacle in &facility.obstacles {
                let relevant = obstacle.blocks_pathways
                    && (obstacle.room.is_none() || obstacle.room == pathway.room);
                if relevant
                    && segment.polyline.windows(2).any(|p| {
                        !geometry_safe(
                            p[0],
                            p[1],
                            &obstacle.shape,
                            obstacle.keepout_m.unwrap_or(0.0),
                        )
                    })
                {
                    unknown = true;
                    violations.push(format!(
                        "unassessed obstacle {}: derived numeric range is unsupported",
                        obstacle.id
                    ));
                    continue;
                }
                if obstacle.blocks_pathways
                    && (obstacle.room.is_none() || obstacle.room == pathway.room)
                    && segment.polyline.windows(2).any(|p| {
                        obstacle_hit(
                            p[0],
                            p[1],
                            &obstacle.shape,
                            obstacle.keepout_m.unwrap_or(0.0),
                        )
                    })
                {
                    blocked = true;
                    violations.push(format!(
                        "segment {id} intersects obstacle {} including keepout",
                        obstacle.id
                    ));
                }
            }
            if pathway.max_kg_per_m.is_some()
                || pathway.max_fill_ratio.is_some()
                || segment.max_kg_per_m.is_some()
                || segment.max_bundle_kg_per_m.is_some()
                || segment.max_fill_ratio.is_some()
                || !segment.allowed_cable_classes.is_empty()
            {
                unknown = true;
                violations.push(format!(
                    "unassessed segment {id} capacity or cable-class obligation"
                ));
            }
        }
        // RT-ARCH-797: the route length is exact integer arithmetic over
        // whole-nanometer points. Each straight piece is rounded up to the next
        // nanometer, so the total never understates the route.
        let exact_points = points
            .iter()
            .map(|p| {
                let mut nm = [0i64; 3];
                for (slot, value) in nm.iter_mut().zip(p) {
                    *slot = crate::numeric::exact_nanometers(*value)?;
                }
                Some(nm)
            })
            .collect::<Option<Vec<_>>>();
        let length = match &exact_points {
            Some(exact) => exact
                .windows(2)
                .try_fold(crate::length::Length::ZERO, |total, p| {
                    total.checked_add(crate::length::Length::from_nm(
                        crate::cable_geometry::segment_length_nm(p[0], p[1]),
                    ))
                }),
            None => None,
        };
        if exact_points.is_none() {
            bad = true;
            violations.push("route point is not a whole nanometer".into());
        }
        match length {
            Some(length) if length > crate::length::Length::ZERO => {
                if policy
                    .max_length_m
                    .is_some_and(|limit| length.meters() > limit)
                {
                    bad = true;
                    violations.push(format!("route of {length} exceeds policy maximum length"));
                }
                match crate::cable_geometry::exact_authored_pair_length(endpoints[0], endpoints[1])
                {
                    Ok(Some(stock)) if length > stock => {
                        bad = true;
                        violations.push(format!(
                            "authored cable stock is shorter than assigned route ({stock} < {length})"
                        ));
                    }
                    Ok(Some(stock)) => {
                        let needed = crate::length::Length::from_mm(policy.service_allowance_mm)
                            .and_then(|allowance| length.checked_add(allowance));
                        if needed.is_none_or(|needed| needed > stock) {
                            bad = true;
                            violations.push(format!(
                                "authored cable stock {stock} is shorter than assigned route {length} plus the policy service allowance of {} mm",
                                policy.service_allowance_mm
                            ));
                        }
                    }
                    Ok(None) => {
                        unknown = true;
                        violations.push("unknown authored cable stock".into());
                    }
                    Err(error) => {
                        bad = true;
                        violations.push(error.to_string());
                    }
                }
            }
            _ => {
                bad = true;
                violations.push("invalid route length".into());
            }
        }
        match (&endpoints[0].position, &endpoints[1].position) {
            (Some(a), Some(b)) => {
                let exact = |p: &PositionDef| -> Option<[i64; 3]> {
                    Some([
                        crate::numeric::exact_nanometers(p.x)?,
                        crate::numeric::exact_nanometers(p.y)?,
                        crate::numeric::exact_nanometers(p.z)?,
                    ])
                };
                let ends = exact_points
                    .as_ref()
                    .and_then(|p| Some((*p.first()?, *p.last()?)));
                let matches = match (exact(a), exact(b), ends) {
                    (Some(a), Some(b), Some((first, last))) => {
                        (first == a && last == b) || (first == b && last == a)
                    }
                    _ => false,
                };
                if !matches {
                    bad = true;
                    violations.push(
                        "assigned route endpoints differ from authored connector positions".into(),
                    );
                }
            }
            _ => {
                unknown = true;
                violations.push("unknown authored connector positions".into());
            }
        }
        match policy.objective {
            RouteObjective::Manual => {}
            // RT-ARCH-796: the assigned route must be a shortest valid one,
            // re-derived here from the same authored facts.
            RouteObjective::ShortestValid => {
                match (
                    shortest_valid_route(fabric, &assignment.cable_id, &policy.id)?,
                    length,
                ) {
                    (Some((_, shortest)), Some(length)) if length > shortest => {
                        bad = true;
                        violations.push(format!(
                            "assigned route of {length} is longer than the shortest valid route of {shortest}"
                        ));
                    }
                    (Some(_), _) => {}
                    (None, _) => {
                        bad = true;
                        violations.push(
                            "no valid pathway route joins the authored connector positions".into(),
                        );
                    }
                }
            }
            RouteObjective::LowestLoad | RouteObjective::PreferExisting => {
                unknown = true;
                violations.push(
                    "route selection objective is unassessed; only the fixed route was inspected"
                        .into(),
                );
            }
        }
        routes.push(MvCableRoute {
            cable_id: assignment.cable_id.clone(),
            policy: Some(assignment.policy.clone()),
            pathway_segments: assignment.pathway_segments.clone(),
            length_m: length.map(crate::length::Length::meters),
            status: if blocked {
                MvRouteStatus::Blocked
            } else if bad {
                MvRouteStatus::Invalid
            } else if unknown {
                MvRouteStatus::Unassessed
            } else {
                MvRouteStatus::Valid
            },
            violations,
        });
    }
    Ok((routes, diagnostics))
}

/// A pathway segment the native router may use for `policy`: it has an
/// identity and both endpoint identities, is not blocked or prohibited, stays
/// inside known consistent room bounds, misses every blocking obstacle, and
/// every point is a whole nanometer. Capacity obligations do not exclude a
/// segment; the selected route stays unassessed for them, as a fixed one does.
fn routable(
    fabric: &FabricDef,
    pathway: &crate::physical::Pathway,
    segment: &PathwaySegment,
    policy: &crate::physical::RoutePolicySpec,
) -> Option<Vec<[i64; 3]>> {
    segment.id.as_ref()?;
    if segment.blocked
        || segment.from.is_empty()
        || segment.to.is_empty()
        || policy
            .prohibited_pathways
            .iter()
            .any(|p| p == pathway.stable_id())
    {
        return None;
    }
    let facility = fabric.facility.as_ref()?;
    if let Some(room) = pathway.room.as_deref() {
        let room = facility.rooms.iter().find(|r| r.id == room)?;
        let bounds = room.bounds.as_ref()?;
        if inconsistent_height(room) || outside(segment, bounds.min, bounds.max) {
            return None;
        }
    }
    for obstacle in &facility.obstacles {
        if obstacle.blocks_pathways
            && (obstacle.room.is_none() || obstacle.room == pathway.room)
            && segment.polyline.windows(2).any(|p| {
                let keepout = obstacle.keepout_m.unwrap_or(0.0);
                !geometry_safe(p[0], p[1], &obstacle.shape, keepout)
                    || obstacle_hit(p[0], p[1], &obstacle.shape, keepout)
            })
        {
            return None;
        }
    }
    segment
        .polyline
        .iter()
        .map(|p| {
            Some([
                crate::numeric::exact_nanometers(p[0])?,
                crate::numeric::exact_nanometers(p[1])?,
                crate::numeric::exact_nanometers(p[2])?,
            ])
        })
        .collect()
}

/// The shortest valid directed pathway route for a cable's authored mate pair
/// under `policy_id` (RT-ARCH-796 `ShortestValid`). Lengths are exact integer
/// nanometers, each straight piece rounded up as in [`assess`]. Ties go to the
/// lexicographically smallest segment sequence, so the choice is reproducible.
/// `Ok(None)` when either end has no exact authored position or no admissible
/// route joins them. Route-level limits (stock, policy maximum) are checked by
/// [`assess`]: a longer route can never satisfy a limit the shortest misses.
pub fn shortest_valid_route(
    fabric: &FabricDef,
    cable_id: &str,
    policy_id: &str,
) -> Result<Option<(Vec<String>, crate::length::Length)>> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let policy = fabric
        .route_policies
        .iter()
        .find(|p| p.id == policy_id)
        .ok_or_else(|| invalid(format!("unknown route policy {policy_id}")))?;
    let ends = fabric
        .connectors
        .iter()
        .filter(|c| c.authored_cable_id.as_deref() == Some(cable_id))
        .collect::<Vec<_>>();
    if ends.len() != 2 {
        return Err(invalid(format!(
            "cable {cable_id} requires exactly one authored mate pair to route"
        )));
    }
    let exact = |p: &PositionDef| -> Option<[i64; 3]> {
        Some([
            crate::numeric::exact_nanometers(p.x)?,
            crate::numeric::exact_nanometers(p.y)?,
            crate::numeric::exact_nanometers(p.z)?,
        ])
    };
    let (Some(a), Some(b)) = (
        ends[0].position.as_ref().and_then(exact),
        ends[1].position.as_ref().and_then(exact),
    ) else {
        return Ok(None);
    };
    // Directed edges keyed by their start (node identity, exact point).
    let mut edges = BTreeMap::<(String, [i64; 3]), Vec<(String, String, [i64; 3], u64)>>::new();
    for pathway in &fabric.pathways {
        for segment in &pathway.segments {
            let Some(points) = routable(fabric, pathway, segment, policy) else {
                continue;
            };
            let (Some(first), Some(last)) = (points.first(), points.last()) else {
                continue;
            };
            let Some(length) = points.windows(2).try_fold(0u64, |total, p| {
                total.checked_add(crate::cable_geometry::segment_length_nm(p[0], p[1]))
            }) else {
                continue;
            };
            edges
                .entry((segment.from.clone(), *first))
                .or_default()
                .push((
                    segment
                        .id
                        .clone()
                        .expect("routable segment has an identity"),
                    segment.to.clone(),
                    *last,
                    length,
                ));
        }
    }
    let mut best: Option<(u64, Vec<String>)> = None;
    for (start, goal) in [(a, b), (b, a)] {
        let mut heap = BinaryHeap::new();
        for ((_, point), out) in &edges {
            if *point == start {
                for (id, to, end, length) in out {
                    heap.push(Reverse((*length, vec![id.clone()], to.clone(), *end)));
                }
            }
        }
        let mut settled = BTreeSet::new();
        while let Some(Reverse((length, path, node, point))) = heap.pop() {
            if point == goal {
                let candidate = (length, path);
                if best.as_ref().is_none_or(|current| candidate < *current) {
                    best = Some(candidate);
                }
                break;
            }
            if !settled.insert((node.clone(), point)) {
                continue;
            }
            for (id, to, end, step) in edges.get(&(node, point)).into_iter().flatten() {
                if path.contains(id) {
                    continue;
                }
                let Some(total) = length.checked_add(*step) else {
                    continue;
                };
                let mut next = path.clone();
                next.push(id.clone());
                heap.push(Reverse((total, next, to.clone(), *end)));
            }
        }
    }
    Ok(best.map(|(length, path)| (path, crate::length::Length::from_nm(length))))
}
