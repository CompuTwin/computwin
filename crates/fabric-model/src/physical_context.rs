//! Strict portable physical declarations. Import paths are provenance only.
//!
//! Coordinates are meters with y vertical and x/z on the floor. Two-dimensional
//! obstacle footprints occupy the associated room's vertical column. Validation
//! here checks well-formed declarations; route feasibility is assessed separately.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize};

use crate::physical::{CableClassSpec, FacilityShape, FacilitySpec, Pathway, RoutePolicySpec};

/// Facility geometry and route policies owned by one explicitly modeled scope.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PhysicalContext {
    pub facility: FacilitySpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pathways: Vec<Pathway>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route_policies: Vec<RoutePolicySpec>,
    /// Mechanical cable classes; a cable takes the one class matching its exact
    /// strands, connector and medium.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cable_classes: BTreeMap<String, CableClassSpec>,
    /// Measured mass of the trunk between two racks, replacing the class sum.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trunk_overrides: Vec<RackPairTrunkWeight>,
}

/// Authored trunk mass between two racks named relative to the context owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RackPairTrunkWeight {
    pub racks: [String; 2],
    pub weight_kg_per_m: f64,
    pub source: String,
}

impl<'de> Deserialize<'de> for PhysicalContext {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Fields {
            facility: FacilitySpec,
            #[serde(default)]
            pathways: Vec<Pathway>,
            #[serde(default)]
            route_policies: Vec<RoutePolicySpec>,
            #[serde(default)]
            cable_classes: BTreeMap<String, CableClassSpec>,
            #[serde(default)]
            trunk_overrides: Vec<RackPairTrunkWeight>,
        }
        // Existing legacy DTOs deliberately accept extra fields. Native physical
        // authoring is strict at every nested level without changing that parser.
        let value = serde_json::Value::deserialize(deserializer)?;
        let mut ignored = Vec::new();
        let fields: Fields =
            serde_ignored::deserialize(value, |path| ignored.push(path.to_string()))
                .map_err(serde::de::Error::custom)?;
        if !ignored.is_empty() {
            return Err(serde::de::Error::custom(format!(
                "unknown physical context fields: {}",
                ignored.join(", ")
            )));
        }
        Ok(Self {
            facility: fields.facility,
            pathways: fields.pathways,
            route_policies: fields.route_policies,
            cable_classes: fields.cable_classes,
            trunk_overrides: fields.trunk_overrides,
        })
    }
}

fn unique<'a>(ids: impl Iterator<Item = &'a str>, kind: &str) -> Result<BTreeSet<&'a str>, String> {
    let mut seen = BTreeSet::new();
    for id in ids {
        if id.trim().is_empty() || !seen.insert(id) {
            return Err(format!("empty or duplicate physical {kind} identity: {id}"));
        }
    }
    Ok(seen)
}
fn positive(value: Option<f64>, name: &str) -> Result<(), String> {
    if value.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        return Err(format!("{name} must be finite and positive"));
    }
    Ok(())
}
fn nonnegative(value: Option<f64>, name: &str) -> Result<(), String> {
    if value.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(format!("{name} must be finite and nonnegative"));
    }
    Ok(())
}
fn bounds<const N: usize>(min: &[f64; N], max: &[f64; N]) -> Result<(), String> {
    if min
        .iter()
        .zip(max)
        .any(|(a, b)| !a.is_finite() || !b.is_finite() || a >= b)
    {
        return Err("physical bounds must be finite and strictly ordered".into());
    }
    Ok(())
}
fn fill(value: Option<f64>) -> Result<(), String> {
    positive(value, "fill ratio")?;
    if value.is_some_and(|v| v > 1.0) {
        return Err("fill ratio exceeds one".into());
    }
    Ok(())
}

impl PhysicalContext {
    /// Validate identity, references, units and numeric declarations without
    /// asserting route feasibility, loading CAD, or repairing room violations.
    pub fn validate(&self) -> Result<(), String> {
        if self.facility.units != "m" {
            return Err("physical context requires meter units".into());
        }
        let rooms = unique(self.facility.rooms.iter().map(|r| r.id.as_str()), "room")?;
        let obstacles = unique(
            self.facility.obstacles.iter().map(|o| o.id.as_str()),
            "obstacle",
        )?;
        unique(
            self.facility.imports.iter().map(|i| i.id.as_str()),
            "import",
        )?;
        for room in &self.facility.rooms {
            if let Some(b) = &room.bounds {
                bounds(&b.min, &b.max)?;
            }
            positive(room.height_m, "room height")?;
        }
        for import in &self.facility.imports {
            if import.import_type.trim().is_empty() || import.path.trim().is_empty() {
                return Err("physical import requires explicit type and provenance path".into());
            }
        }
        let check_room = |room: Option<&str>| -> Result<(), String> {
            if room.is_some_and(|id| !rooms.contains(id)) {
                return Err(format!("unknown physical room {room:?}"));
            }
            Ok(())
        };
        for obstacle in &self.facility.obstacles {
            check_room(obstacle.room.as_deref())?;
            nonnegative(obstacle.keepout_m, "obstacle keepout")?;
            match &obstacle.shape {
                FacilityShape::Circle { center, radius_m } => {
                    if center.iter().any(|v| !v.is_finite()) {
                        return Err("nonfinite obstacle center".into());
                    }
                    positive(Some(*radius_m), "obstacle radius")?;
                }
                FacilityShape::Rect { min, max } => bounds(min, max)?,
                FacilityShape::Box { min, max } => bounds(min, max)?,
                FacilityShape::Polygon { points } => {
                    if points.len() > 256 {
                        return Err(
                            "native polygon resource limit: more than 256 vertices is unsupported"
                                .into(),
                        );
                    }
                    if points.len() < 3 || points.iter().flatten().any(|v| !v.is_finite()) {
                        return Err("polygon requires at least three finite points".into());
                    }
                    let origin = points[0];
                    let translated = points
                        .iter()
                        .map(|p| [p[0] - origin[0], p[1] - origin[1]])
                        .collect::<Vec<_>>();
                    let span = translated
                        .iter()
                        .flatten()
                        .map(|v| v.abs())
                        .fold(0.0, f64::max);
                    if !(span * span * 16.0).is_finite() {
                        return Err("native polygon derived numeric range is unsupported".into());
                    }
                    let area = translated
                        .iter()
                        .zip(translated.iter().cycle().skip(1))
                        .take(points.len())
                        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
                        .sum::<f64>();
                    if !area.is_finite() || area == 0.0 {
                        return Err("polygon footprint has zero or nonfinite area".into());
                    }
                    for i in 0..points.len() {
                        let next_i = (i + 1) % points.len();
                        if points[i] == points[next_i] {
                            return Err("polygon contains a zero-length edge".into());
                        }
                        for j in i + 1..points.len() {
                            let next_j = (j + 1) % points.len();
                            if next_i == j || next_j == i {
                                continue;
                            }
                            if crate::fixed_routes::intersects(
                                points[i],
                                points[next_i],
                                points[j],
                                points[next_j],
                            ) {
                                return Err("self-intersecting polygon footprint".into());
                            }
                        }
                    }
                }
            }
        }
        let pathways = unique(self.pathways.iter().map(Pathway::stable_id), "pathway")?;
        let mut segments = BTreeSet::new();
        for pathway in &self.pathways {
            check_room(pathway.room.as_deref())?;
            positive(pathway.max_kg_per_m, "pathway load")?;
            fill(pathway.max_fill_ratio)?;
            for segment in &pathway.segments {
                let id = segment
                    .id
                    .as_deref()
                    .ok_or("native pathway segment requires explicit identity")?;
                if id.trim().is_empty() || !segments.insert(id) {
                    return Err(format!(
                        "empty or duplicate physical segment identity: {id}"
                    ));
                }
                if segment.polyline.len() < 2
                    || segment.polyline.iter().flatten().any(|v| !v.is_finite())
                {
                    return Err("pathway polyline requires at least two finite points".into());
                }
                if segment.polyline.windows(2).any(|p| p[0] == p[1]) {
                    return Err("pathway polyline contains a zero-length edge".into());
                }
                positive(segment.max_kg_per_m, "segment load")?;
                positive(segment.max_bundle_kg_per_m, "segment bundle load")?;
                nonnegative(segment.route_cost, "segment route cost")?;
                fill(segment.max_fill_ratio)?;
                if segment
                    .blocked_by
                    .iter()
                    .any(|id| !obstacles.contains(id.as_str()))
                {
                    return Err("segment references unknown blocking obstacle".into());
                }
            }
        }
        self.validate_mechanics()?;
        unique(
            self.route_policies.iter().map(|p| p.id.as_str()),
            "route policy",
        )?;
        for policy in &self.route_policies {
            positive(policy.max_length_m, "policy maximum length")?;
            for id in policy
                .preferred_pathways
                .iter()
                .chain(&policy.prohibited_pathways)
            {
                if !pathways.contains(id.as_str()) {
                    return Err(format!("route policy references unknown pathway {id}"));
                }
            }
            if policy
                .preferred_pathways
                .iter()
                .any(|id| policy.prohibited_pathways.contains(id))
            {
                return Err("route policy both prefers and prohibits a pathway".into());
            }
        }
        Ok(())
    }
}

impl PhysicalContext {
    /// Classes must be fully selected, sourced and unambiguous; trunk overrides
    /// name one distinct rack pair once with a sourced positive mass.
    fn validate_mechanics(&self) -> Result<(), String> {
        let mut geometries = BTreeSet::new();
        for (id, class) in &self.cable_classes {
            let (Some(strands), Some(connector), Some(media)) =
                (class.strands, &class.connector_type, &class.media)
            else {
                return Err(format!(
                    "cable class {id} requires exact strands, connector_type and media"
                ));
            };
            if id.trim().is_empty() || class.source.as_deref().is_none_or(|s| s.trim().is_empty()) {
                return Err(format!("cable class {id:?} requires identity and source"));
            }
            if class.weight_kg_per_m.is_none() {
                return Err(format!("cable class {id} requires weight_kg_per_m"));
            }
            positive(class.weight_kg_per_m, "cable class weight")?;
            positive(class.diameter_mm, "cable class diameter")?;
            positive(class.bend_radius_m, "cable class bend radius")?;
            if !geometries.insert((strands, connector.as_str(), media.as_str())) {
                return Err(format!(
                    "cable classes ambiguously match {strands}-strand {connector} {media}"
                ));
            }
        }
        for pathway in &self.pathways {
            for class in pathway
                .segments
                .iter()
                .flat_map(|s| &s.allowed_cable_classes)
            {
                if !self.cable_classes.contains_key(class) {
                    return Err(format!(
                        "pathway segment allows unknown cable class {class}"
                    ));
                }
            }
        }
        let mut pairs = BTreeSet::new();
        for trunk in &self.trunk_overrides {
            let [a, b] = &trunk.racks;
            if a.trim().is_empty() || a == b || [a, b].iter().any(|r| r.contains('*')) {
                return Err("trunk override requires two distinct exact rack paths".into());
            }
            if trunk.source.trim().is_empty() {
                return Err("trunk override requires a source".into());
            }
            positive(Some(trunk.weight_kg_per_m), "trunk override weight")?;
            if !pairs.insert(if a < b { (a, b) } else { (b, a) }) {
                return Err(format!("duplicate trunk override between {a} and {b}"));
            }
        }
        Ok(())
    }
}
