//! Physical facility, pathway, and constraint-carrying schema.
//!
//! These types are intentionally descriptive data only. Routing, collision
//! checks, tray load calculations, and CAD parsing are layered on top of this
//! normalized model.

use serde::{Deserialize, Serialize};

fn default_pathway_type() -> String {
    "tray".to_string()
}

fn default_route_objective() -> RouteObjective {
    RouteObjective::ShortestValid
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FacilitySpec {
    #[serde(default = "default_units")]
    pub units: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rooms: Vec<FacilityRoom>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub obstacles: Vec<FacilityObstacle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<FacilityImport>,
}

fn default_units() -> String {
    "m".to_string()
}

impl Default for FacilitySpec {
    fn default() -> Self {
        Self {
            units: default_units(),
            rooms: Vec::new(),
            obstacles: Vec::new(),
            imports: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FacilityRoom {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<FacilityBounds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FacilityBounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FacilityImport {
    pub id: String,
    #[serde(rename = "type")]
    pub import_type: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FacilityObstacle {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    #[serde(default)]
    pub kind: FacilityObstacleKind,
    pub shape: FacilityShape,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keepout_m: Option<f64>,
    #[serde(default)]
    pub blocks_pathways: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FacilityObstacleKind {
    Column,
    Pole,
    Wall,
    Equipment,
    Keepout,
    #[default]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum FacilityShape {
    Circle { center: [f64; 2], radius_m: f64 },
    Rect { min: [f64; 2], max: [f64; 2] },
    Polygon { points: Vec<[f64; 2]> },
    Box { min: [f64; 3], max: [f64; 3] },
}

/// Cable pathway (tray, conduit, ladder rack, etc.).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pathway {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    #[serde(rename = "type", default = "default_pathway_type")]
    pub pathway_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_kg_per_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fill_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<PathwaySegment>,
}

impl Pathway {
    pub fn stable_id(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PathwaySegment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub polyline: Vec<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_kg_per_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bundle_kg_per_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fill_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_policy: Option<SplitPolicy>,
    #[serde(default)]
    pub blocked: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_cable_classes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_cost: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitPolicy {
    Auto,
    Manual,
    Disabled,
}

impl PathwaySegment {
    pub fn stable_id<'a>(&'a self, pathway: &'a Pathway, index: usize) -> String {
        self.id
            .clone()
            .unwrap_or_else(|| format!("{}.segment{}", pathway.stable_id(), index))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PowerDomainSpec {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub max_kw: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutePolicySpec {
    pub id: String,
    #[serde(default = "default_route_objective")]
    pub objective: RouteObjective,
    #[serde(default = "default_true")]
    pub avoid_obstacles: bool,
    #[serde(default = "default_true")]
    pub avoid_blocked_segments: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length_m: Option<f64>,
    /// Authored service-loop and bend allowance in whole millimeters (RT-ARCH-754).
    /// A routed cable's stock must cover the route length plus this allowance.
    /// Zero, the default, keeps the comparison exact; no value is ever assumed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub service_allowance_mm: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preferred_pathways: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prohibited_pathways: Vec<String>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteObjective {
    ShortestValid,
    LowestLoad,
    PreferExisting,
    Manual,
}

/// Physical cable class used to derive mass and route constraints.
///
/// The selector fields are intentionally optional so users can define either
/// exact manufacturer classes or broad defaults such as "12-strand MPO fiber".
/// A cable must match at most one class unless a `CableWeightOverrideSpec`
/// selects the intended class explicitly; ambiguous implicit matches are errors.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CableClassSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strands: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_kg_per_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bend_radius_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Per-cable selector override. Selectors currently match cable id, mate key,
/// bundle, or either connector id, with `*` as a simple wildcard.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CableWeightOverrideSpec {
    pub selector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cable_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_kg_per_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Per-trunk/bundle selector override. Selectors match materialized trunk group
/// id, source/destination rack ids, `source -> dest`, or parent bundle id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrunkWeightOverrideSpec {
    pub selector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_kg_per_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}
