use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use crate::physical::{Pathway, PathwaySegment};

// ============================================================================
// Top-level specs
// ============================================================================

/// Topology family for a `WiringDomain`. Required post-cutover; the resolver
/// rejects domains without a family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopologyDomainFamily {
    Clos,
    InfiniBand,
}

/// Serialized on `WiringDomain.pairing_mode`. Distinct from the runtime
/// `MateKeyPairingMode` in `mate_key_stats.rs`: the runtime enum has three
/// variants for all scopes; this YAML enum is topology-domain-only.
/// Intentionally single-variant in the cutover so the YAML field exists with
/// a serde default and future N:1/M:N variants can be added without schema
/// churn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WiringDomainPairingMode {
    #[default]
    OneToOne,
}

/// Explicit-family classification set at intent-expansion time. Every family
/// uses exact candidate pruning and strict mate-key reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplicitMateKeyFamily {
    Dragonfly,
    Torus,
    Hypercube,
    Generic,
}

/// Typed semantic role of a topology wiring domain.
///
/// `leg` remains a human-readable label; planner behavior must use this field
/// rather than infer semantics from that label.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopologyLegKind {
    #[default]
    Unspecified,
    Generic,
    ComputeToLeaf,
    LeafToSpine,
    SpineToCore,
    /// Adjacent switch-tier boundary above `spine_to_core` (RT-ARCH-356).
    /// `lower_tier` is the zero-based ordinal of the lower tier; boundary k
    /// joins tier k uplinks to tier k+1 downlinks. Boundaries 0 and 1 keep
    /// their legacy `leaf_to_spine` / `spine_to_core` representations.
    TierBoundary {
        lower_tier: u32,
    },
}

/// Exact hierarchy scope used for a planner operation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopologyScopeKind {
    #[default]
    Unspecified,
    Global,
    Hall,
    Row,
}

/// Authoritative source for connector geometry on a wiring leg.
///
/// Standalone structures default to [`Self::Authored`] and must provide the
/// uniform `connector_type` assertion. Native intent projection selects
/// [`Self::EndpointFaces`] when each endpoint is backed by an installed
/// transceiver; expansion then requires exact physical face metadata on both
/// ends instead of collapsing the cage to its first connector face.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorTypeSource {
    #[default]
    Authored,
    EndpointFaces,
}

pub fn is_default_connector_type_source(source: &ConnectorTypeSource) -> bool {
    *source == ConnectorTypeSource::Authored
}

/// A solver-derived wiring domain: a scoped region where one mate key
/// function produces globally unique connector pairings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WiringDomain {
    /// Leg name (e.g., "compute-to-leaf", "leaf-to-spine")
    pub leg: String,
    /// Typed planner semantics for this domain.
    #[serde(default)]
    pub topology_leg: TopologyLegKind,
    /// Typed locality contract for planner partitioning.
    #[serde(default)]
    pub topology_scope: TopologyScopeKind,
    /// Typed locality used when a switch has no explicit plane ancestor and
    /// its physical plane identity must be assigned from structural order.
    /// This is independent of `topology_scope`: cable pairing may be global
    /// while in-row leaf plane assignment restarts in every row.
    #[serde(default)]
    pub plane_assignment_scope: TopologyScopeKind,
    /// Glob selector for source connectors
    pub src: String,
    /// Glob selector for destination connectors
    pub dst: String,
    /// Port range on source devices (optional)
    #[serde(default)]
    pub src_port_range: Option<[u32; 2]>,
    /// Port range on destination devices (optional)
    #[serde(default)]
    pub dst_port_range: Option<[u32; 2]>,
    /// Source mate key function
    pub src_mate_key_fn: String,
    /// Destination mate key function
    pub dst_mate_key_fn: String,
    /// Number of planes (passed to function as context)
    #[serde(default)]
    pub planes: Option<u32>,
    /// NICs per plane (passed to function as context)
    #[serde(default)]
    pub nics_per_plane: Option<u32>,
    /// Exact source port/NIC-to-plane assignment for planar topology domains.
    ///
    /// Entry `i` is the plane for source `port_offset == i`. Native intent
    /// resolution populates this from `ResolvedIntent::nic_to_plane`; the
    /// candidate planner rejects missing or inconsistent mappings instead of
    /// reconstructing them from an average NIC count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nic_to_plane: Option<Vec<u32>>,
    /// Connector type for cables in this domain
    #[serde(default)]
    pub connector_type: Option<String>,
    /// Typed connector-geometry provenance. Missing values deserialize as the
    /// fail-closed authored-uniform contract.
    #[serde(default, skip_serializing_if = "is_default_connector_type_source")]
    pub connector_type_source: ConnectorTypeSource,
    /// Authoritative physical cable medium for this domain.
    ///
    /// Kept optional at the schema boundary so legacy documents deserialize;
    /// structural expansion rejects an absent value instead of guessing one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium: Option<crate::types::CableMedium>,
    /// Through-panel routing: source and target panel names
    #[serde(default)]
    pub through_panels: Option<[String; 2]>,
    /// Patch cable length in meters
    #[serde(default)]
    pub patch_length_m: Option<f64>,
    /// Trunk cable length in meters
    #[serde(default)]
    pub trunk_length_m: Option<f64>,
    /// Direct cable length in meters (when no panels)
    #[serde(default)]
    pub cable_length_m: Option<f64>,
    /// Topology family this domain belongs to. Required post-cutover; the
    /// resolver fails expansion when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<TopologyDomainFamily>,
    /// Function reference to the family candidate planner (e.g.,
    /// `stdlib:clos_candidates/clos_candidates`). Optional; defaults are
    /// chosen by family at registration time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_fn: Option<String>,
    /// Serialized pairing mode; only `OneToOne` in this cutover.
    #[serde(default)]
    pub pairing_mode: WiringDomainPairingMode,
    /// Per-leg through-panel hook overrides for materializer segment naming.
    /// Bridged into the synthetic `ConnectionPattern.through.hooks` when the
    /// domain is materialized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through_panel_hooks: Option<ThroughPanelHookFns>,
    /// Physical isolation requirement: "full" or "none". Passed to the candidate
    /// planner as a domain scalar so the planner can enforce rack-diversity
    /// when physical isolation is required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_isolation: Option<String>,
    /// Optional contiguous source-owner uplink blocks across destination
    /// switches. The planner rejects non-leaf-to-spine use and uneven blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uplink_allocation: Option<String>,
}

/// Physical geometry metadata used by expanders and renderers.
///
/// Keys are intentionally plain strings so authored structures can resolve by
/// rack type, template name, panel template, panel type, part ref, device tier,
/// or device name without forcing a separate catalog service into the core DSL.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PhysicalTemplates {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub racks: BTreeMap<String, RackPhysicalSpec>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub devices: BTreeMap<String, DevicePhysicalSpec>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub panels: BTreeMap<String, PanelPhysicalSpec>,
}

impl PhysicalTemplates {
    pub fn is_empty(&self) -> bool {
        self.racks.is_empty() && self.devices.is_empty() && self.panels.is_empty()
    }

    pub fn rack<'a>(
        &'a self,
        candidates: impl IntoIterator<Item = Option<&'a str>>,
    ) -> Option<&'a RackPhysicalSpec> {
        candidates
            .into_iter()
            .flatten()
            .find_map(|key| self.racks.get(key))
    }

    pub fn device<'a>(
        &'a self,
        candidates: impl IntoIterator<Item = Option<&'a str>>,
    ) -> Option<&'a DevicePhysicalSpec> {
        candidates
            .into_iter()
            .flatten()
            .find_map(|key| self.devices.get(key))
    }

    pub fn panel<'a>(
        &'a self,
        candidates: impl IntoIterator<Item = Option<&'a str>>,
    ) -> Option<&'a PanelPhysicalSpec> {
        candidates
            .into_iter()
            .flatten()
            .find_map(|key| self.panels.get(key))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RackPhysicalSpec {
    /// Height of one rack slot/U in meters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_pitch_m: Option<f64>,
    /// Usable rack width in meters for horizontal connector distribution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_m: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DevicePhysicalSpec {
    /// Rear-face connector offset from the device origin in meters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_rear_offset_m: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PanelPhysicalSpec {
    /// Rear-face connector center offset from the panel origin in meters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_rear_offset_m: Option<f64>,
    /// Patch-panel depth in meters, used to separate front and back faces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_m: Option<f64>,
}

// ============================================================================
// Panel templates
// ============================================================================

/// Panel template: physical spec + internal wiring pattern.
/// Defined once, referenced by name in rack templates.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanelTemplateDef {
    #[serde(default)]
    pub description: Option<String>,
    pub positions: u32,
    pub connector_type: String,
    /// Exact physical rack height in U.
    ///
    /// When omitted, both `positions_per_row` and `row_height_u` are required
    /// so the height can be computed without assuming a connector density.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_u: Option<u32>,
    /// Optional physical row density for generated or vendor-backed panels.
    ///
    /// When `height_u` is omitted, this lets panel height be inferred as
    /// `ceil(max(front, back) / positions_per_row) * row_height_u`.
    #[serde(
        default,
        alias = "ports_per_row",
        skip_serializing_if = "Option::is_none"
    )]
    pub positions_per_row: Option<u32>,
    /// Rack units consumed by each row of panel positions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_height_u: Option<u32>,
    #[serde(default)]
    pub panel_type: Option<String>,
    #[serde(default)]
    pub part_ref: Option<String>,
    #[serde(default)]
    pub modules: Vec<ModuleRef>,
    pub wiring: WiringPattern,
    /// For breakout panels: the connector type on the front side.
    #[serde(default)]
    pub front_connector: Option<String>,
    /// For breakout panels: the connector type on the back side.
    #[serde(default)]
    pub back_connector: Option<String>,
    /// For breakout panels: number of positions on the back.
    #[serde(default)]
    pub back_positions: Option<u32>,
}

impl PanelTemplateDef {
    /// Validate the physical geometry and complete front-to-back wiring map.
    pub fn validate(&self) -> crate::tier_error::Result<()> {
        if self.positions == 0 {
            return Err(crate::tier_error::TierError::InvalidWiring(
                "panel positions must be greater than zero".into(),
            ));
        }
        if self.connector_type.trim().is_empty() {
            return Err(crate::tier_error::TierError::InvalidWiring(
                "panel connector_type must not be empty".into(),
            ));
        }
        self.effective_height_u()?;
        if self.wiring.schedule().is_some() {
            return Err(crate::tier_error::TierError::InvalidWiring(
                "ordered panel schedules are not part of the scalar structural panel template contract".into(),
            ));
        }
        self.wiring.validate(
            self.positions,
            self.back_positions.unwrap_or(self.positions),
        )?;
        if matches!(
            self.wiring,
            WiringPattern::Structured(WiringPatternStructured::Breakout { .. })
        ) && self
            .back_connector
            .as_deref()
            .is_none_or(|connector| connector.trim().is_empty())
        {
            return Err(crate::tier_error::TierError::InvalidWiring(
                "breakout panel requires an explicit back_connector".into(),
            ));
        }
        if self
            .front_connector
            .as_deref()
            .is_some_and(|connector| connector.trim().is_empty())
        {
            return Err(crate::tier_error::TierError::InvalidWiring(
                "panel front_connector must not be empty when present".into(),
            ));
        }
        Ok(())
    }

    /// Effective rack height for this panel template.
    pub fn effective_height_u(&self) -> crate::tier_error::Result<u32> {
        match (
            self.height_u,
            self.positions_per_row,
            self.row_height_u,
        ) {
            (Some(0), _, _) => Err(crate::tier_error::TierError::InvalidWiring(
                "panel height_u must be greater than zero".into(),
            )),
            (Some(height), None, None) => Ok(height),
            (Some(height), Some(per_row), Some(row_height)) => {
                validate_panel_row_geometry(per_row, row_height)?;
                Ok(height)
            }
            (Some(_), _, _) => Err(crate::tier_error::TierError::InvalidWiring(
                "panel positions_per_row and row_height_u must either both be present or both be omitted"
                    .into(),
            )),
            (None, Some(per_row), Some(row_height)) => panel_height_from_rows(
                self.positions,
                self.back_positions.unwrap_or(self.positions),
                per_row,
                row_height,
            ),
            (None, _, _) => Err(crate::tier_error::TierError::InvalidWiring(
                "panel requires a positive height_u or both positive positions_per_row and row_height_u"
                    .into(),
            )),
        }
    }
}

/// Conservative default connector density for rack elevation modeling.
///
/// `positions` are adapter positions, not individual fibers. MPO panels vary by
/// vendor and cassette style; this deliberately avoids assuming extreme density
/// so auto-generated rack elevations do not hide physically impossible panels.
pub fn panel_positions_per_u(connector_type: &str) -> crate::tier_error::Result<u32> {
    match connector_type.to_ascii_lowercase().as_str() {
        "lc" | "lcduplex" | "lc_duplex" => Ok(48),
        "mpo" | "mpo8" | "mpo12" | "mpo16" | "mpo24" | "mpo32" | "mmc16" => Ok(24),
        _ => Err(crate::tier_error::TierError::InvalidWiring(format!(
            "connector type '{connector_type}' has no authoritative panel-position density; author height_u or exact row geometry"
        ))),
    }
}

pub fn infer_panel_height_u(
    connector_type: &str,
    front_positions: u32,
    back_positions: u32,
) -> crate::tier_error::Result<u32> {
    infer_panel_height_u_with_rows(connector_type, front_positions, back_positions, None, None)
}

pub fn infer_panel_height_u_with_rows(
    connector_type: &str,
    front_positions: u32,
    back_positions: u32,
    positions_per_row: Option<u32>,
    row_height_u: Option<u32>,
) -> crate::tier_error::Result<u32> {
    match (positions_per_row, row_height_u) {
        (Some(per_row), Some(row_height)) => {
            panel_height_from_rows(front_positions, back_positions, per_row, row_height)
        }
        (None, None) => panel_height_from_rows(
            front_positions,
            back_positions,
            panel_positions_per_u(connector_type)?,
            1,
        ),
        _ => Err(crate::tier_error::TierError::InvalidWiring(
            "positions_per_row and row_height_u must both be provided for exact panel row geometry"
                .into(),
        )),
    }
}

fn validate_panel_row_geometry(
    positions_per_row: u32,
    row_height_u: u32,
) -> crate::tier_error::Result<()> {
    if positions_per_row == 0 {
        return Err(crate::tier_error::TierError::InvalidWiring(
            "panel positions_per_row must be greater than zero".into(),
        ));
    }
    if row_height_u == 0 {
        return Err(crate::tier_error::TierError::InvalidWiring(
            "panel row_height_u must be greater than zero".into(),
        ));
    }
    Ok(())
}

fn panel_height_from_rows(
    front_positions: u32,
    back_positions: u32,
    positions_per_row: u32,
    row_height_u: u32,
) -> crate::tier_error::Result<u32> {
    validate_panel_row_geometry(positions_per_row, row_height_u)?;
    let positions = front_positions.max(back_positions);
    if positions == 0 {
        return Err(crate::tier_error::TierError::InvalidWiring(
            "panel positions must be greater than zero".into(),
        ));
    }
    let rows = positions / positions_per_row + u32::from(positions % positions_per_row != 0);
    rows.checked_mul(row_height_u).ok_or_else(|| {
        crate::tier_error::TierError::InvalidWiring("panel height calculation overflow".into())
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleRef {
    pub part_ref: String,
    #[serde(default = "default_qty")]
    pub qty: u32,
}

fn default_qty() -> u32 {
    1
}

/// Wiring pattern for a patch panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum WiringPattern {
    /// Simple named pattern: "straight_through" or "reverse"
    Named(WiringPatternName),
    /// Structured pattern with parameters
    Structured(WiringPatternStructured),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WiringPatternName {
    StraightThrough,
    Reverse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WiringPatternStructured {
    /// One front connector fans out to multiple back connectors.
    Breakout {
        /// Ratio string, e.g., "1:6"
        ratio: String,
    },
    /// Explicit mapping array: front index → back index.
    Shuffle { mapping: Vec<u32> },
    /// Fixed lane-level wiring (RT-ARCH-814 step 4b.3c-vocab): every position is a connector
    /// face of `lanes` lanes, front and back alike, and `mapping` sends lane `l` of the whole
    /// panel's front (position `l / lanes`, lane `l % lanes`) to back lane `mapping[l]`. A
    /// mapping that keeps every face intact is a [`Self::Shuffle`] instead.
    LaneShuffle { lanes: u32, mapping: Vec<u32> },
    /// Ordered heterogeneous schedule (RT-ARCH-107): one segment per front
    /// position, each fanning its active pairs in order to a contiguous run of
    /// whole back positions. Distinct from the scalar uniform contract.
    Schedule {
        /// Contract version; exactly [`PANEL_SCHEDULE_FORMAT`].
        format: String,
        segments: Vec<PanelScheduleSegment>,
    },
}

/// The ordered panel-schedule encoding; any other token is rejected.
pub const PANEL_SCHEDULE_FORMAT: &str = "computwin.panel-schedule/v1";

/// One front position of an ordered panel schedule.
///
/// Front active pair `k` maps to back position `back_start + k / back_pairs`,
/// pair `k % back_pairs`; this contract has no other internal permutation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelScheduleSegment {
    /// Zero-based front position; segments are listed in front order.
    pub front_position: u32,
    /// Catalog connector profile of this front position.
    pub front_connector: String,
    /// First zero-based back position of the contiguous run.
    pub back_start: u32,
    /// Number of whole back positions in the run.
    pub back_positions: u32,
    /// Catalog connector profile of every back position in the run.
    pub back_connector: String,
}

fn validate_panel_schedule(
    format: &str,
    segments: &[PanelScheduleSegment],
    front_positions: u32,
    back_positions: u32,
) -> crate::tier_error::Result<()> {
    use crate::tier_error::TierError;
    let invalid = |detail: String| Err(TierError::InvalidWiring(detail));
    if let Err(message) =
        crate::format_id::admit_format("panel schedule", format, PANEL_SCHEDULE_FORMAT)
    {
        return invalid(message);
    }
    if u32::try_from(segments.len()).ok() != Some(front_positions) {
        return invalid(format!(
            "panel schedule has {} segments but the panel declares {front_positions} front positions",
            segments.len()
        ));
    }
    let mut cursor = 0_u32;
    for (index, segment) in segments.iter().enumerate() {
        if u32::try_from(index).ok() != Some(segment.front_position) {
            return invalid(format!(
                "panel schedule segment {index} names front position {}; segments must list every front position once in order",
                segment.front_position
            ));
        }
        if segment.back_start != cursor {
            return invalid(format!(
                "panel schedule front position {} starts at back position {} but the next unassigned back position is {cursor}; back ranges must be contiguous, ordered and disjoint",
                segment.front_position, segment.back_start
            ));
        }
        if segment.back_positions == 0 {
            return invalid(format!(
                "panel schedule front position {} maps to no back position",
                segment.front_position
            ));
        }
        // A 1:1 segment may change profile (LC to SN); the catalog-relative
        // active-pair conservation in `validate_panel_schedule_profiles` is
        // the only profile rule (RT-ARCH-766).
        cursor = cursor.checked_add(segment.back_positions).ok_or_else(|| {
            TierError::InvalidWiring("panel schedule back position count overflow".into())
        })?;
    }
    if cursor != back_positions {
        return invalid(format!(
            "panel schedule assigns {cursor} back positions but the panel declares {back_positions}"
        ));
    }
    let first = &segments[0];
    if segments.iter().all(|segment| {
        segment.front_connector == first.front_connector
            && segment.back_connector == first.back_connector
            && segment.back_positions == first.back_positions
    }) {
        return invalid(
            "panel schedule is uniform; a uniform panel uses the scalar straight-through or breakout contract".into(),
        );
    }
    Ok(())
}

/// Catalog-relative capacity of every schedule segment: each front profile's
/// active pairs equal its back run's. Callers supply the composition-root
/// catalog (RT-ARCH-104); the structural contract is checked separately.
pub fn validate_panel_schedule_profiles(
    segments: &[PanelScheduleSegment],
    catalog: &BTreeMap<String, crate::breakout::ConnectorSpec>,
) -> crate::tier_error::Result<()> {
    use crate::tier_error::TierError;
    let pairs = |connector: &str| -> crate::tier_error::Result<u64> {
        let count = catalog
            .get(connector)
            .ok_or_else(|| {
                TierError::InvalidWiring(format!(
                    "panel schedule connector '{connector}' is not in the checked connector catalog"
                ))
            })?
            .active_pair_count()
            .map_err(|error| TierError::InvalidWiring(error.to_string()))?;
        Ok(u64::from(count))
    };
    for segment in segments {
        let front_pairs = pairs(&segment.front_connector)?;
        let back_pairs = pairs(&segment.back_connector)? * u64::from(segment.back_positions);
        if front_pairs != back_pairs {
            return Err(TierError::InvalidWiring(format!(
                "panel schedule front position {} does not conserve active pairs: {} carries {front_pairs} but {} x {} carry {back_pairs}",
                segment.front_position,
                segment.front_connector,
                segment.back_positions,
                segment.back_connector,
            )));
        }
    }
    Ok(())
}

impl WiringPattern {
    /// Validate a complete wiring map for the declared front/back geometry.
    pub fn validate(
        &self,
        front_positions: u32,
        back_positions: u32,
    ) -> crate::tier_error::Result<()> {
        use crate::tier_error::TierError;

        if front_positions == 0 || back_positions == 0 {
            return Err(TierError::InvalidWiring(
                "front and back panel positions must be greater than zero".into(),
            ));
        }
        match self {
            WiringPattern::Named(_) => {
                if front_positions != back_positions {
                    return Err(TierError::InvalidWiring(format!(
                        "straight/reverse wiring requires equal front and back positions, got {front_positions} and {back_positions}"
                    )));
                }
            }
            WiringPattern::Structured(WiringPatternStructured::Breakout { ratio }) => {
                let fan_out = parse_breakout_ratio(ratio)?;
                let expected = front_positions.checked_mul(fan_out).ok_or_else(|| {
                    TierError::InvalidWiring("breakout position count overflow".into())
                })?;
                if back_positions != expected {
                    return Err(TierError::InvalidWiring(format!(
                        "breakout ratio '{ratio}' requires {expected} back positions for {front_positions} front positions, got {back_positions}"
                    )));
                }
            }
            WiringPattern::Structured(WiringPatternStructured::Schedule { format, segments }) => {
                validate_panel_schedule(format, segments, front_positions, back_positions)?;
            }
            WiringPattern::Structured(WiringPatternStructured::LaneShuffle { lanes, mapping }) => {
                if front_positions != back_positions {
                    return Err(TierError::InvalidWiring(format!(
                        "lane shuffle wiring requires equal front and back positions, got {front_positions} and {back_positions}"
                    )));
                }
                let total = u64::from(front_positions) * u64::from(*lanes);
                if *lanes < 2 || mapping.len() as u64 != total {
                    return Err(TierError::InvalidWiring(format!(
                        "lane shuffle needs at least 2 lanes per position and exactly {front_positions} x {lanes} mapping entries, got {} entries",
                        mapping.len()
                    )));
                }
                let mut seen = std::collections::BTreeSet::new();
                for &back_lane in mapping {
                    if u64::from(back_lane) >= total || !seen.insert(back_lane) {
                        return Err(TierError::InvalidWiring(format!(
                            "lane shuffle mapping is not a bijection of its {total} lanes at back lane {back_lane}"
                        )));
                    }
                }
            }
            WiringPattern::Structured(WiringPatternStructured::Shuffle { mapping }) => {
                if front_positions != back_positions {
                    return Err(TierError::InvalidWiring(format!(
                        "shuffle wiring must be bijective and requires equal front and back positions, got {front_positions} and {back_positions}"
                    )));
                }
                if mapping.len() != front_positions as usize {
                    return Err(TierError::InvalidWiring(format!(
                        "shuffle mapping must contain exactly {front_positions} entries, got {}",
                        mapping.len()
                    )));
                }
                let mut seen = std::collections::BTreeSet::new();
                for &back_idx in mapping {
                    if back_idx >= back_positions {
                        return Err(TierError::InvalidWiring(format!(
                            "shuffle mapping contains out-of-range back index {back_idx}; back position count is {back_positions}"
                        )));
                    }
                    if !seen.insert(back_idx) {
                        return Err(TierError::InvalidWiring(format!(
                            "shuffle mapping is not bijective: back index {back_idx} appears more than once"
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Compute the back-side port index for a given front-side port index.
    /// Returns a list of back indices (1 for straight/reverse/shuffle, multiple for breakout).
    pub fn map_front_to_back(
        &self,
        front_idx: u32,
        front_positions: u32,
        back_positions: u32,
    ) -> crate::tier_error::Result<Vec<u32>> {
        self.validate(front_positions, back_positions)?;
        if let WiringPattern::Structured(WiringPatternStructured::LaneShuffle { lanes, mapping }) =
            self
        {
            // The back positions that carry a lane of this front position, ascending.
            if front_idx >= front_positions {
                return Err(crate::tier_error::TierError::InvalidWiring(format!(
                    "front position {front_idx} is out of range for {front_positions} positions"
                )));
            }
            let first = (front_idx * lanes) as usize;
            let touched: std::collections::BTreeSet<u32> = mapping[first..first + *lanes as usize]
                .iter()
                .map(|back| back / lanes)
                .collect();
            return Ok(touched.into_iter().collect());
        }
        self.front_to_back_range_prevalidated(front_idx, front_positions)
            .map(Iterator::collect)
    }

    /// The front positions that carry a lane to one back position: one for every pattern but
    /// a lane shuffle, which may name several, ascending.
    pub fn map_back_to_front_positions(
        &self,
        back_idx: u32,
        front_positions: u32,
        back_positions: u32,
    ) -> crate::tier_error::Result<Vec<u32>> {
        self.validate(front_positions, back_positions)?;
        if let WiringPattern::Structured(WiringPatternStructured::LaneShuffle { lanes, mapping }) =
            self
        {
            if back_idx >= back_positions {
                return Err(crate::tier_error::TierError::InvalidWiring(format!(
                    "back position {back_idx} is out of range for {back_positions} positions"
                )));
            }
            let touched: std::collections::BTreeSet<u32> = mapping
                .iter()
                .enumerate()
                .filter(|(_, back)| **back / lanes == back_idx)
                .map(|(front, _)| front as u32 / lanes)
                .collect();
            return Ok(touched.into_iter().collect());
        }
        self.back_to_front_prevalidated(back_idx, front_positions, back_positions)
            .map(|position| vec![position])
    }

    /// Where lane `lane` of front position `front_idx` leaves, as (back position, back lane),
    /// for a lane shuffle; `None` for every other pattern. The caller has validated the wiring.
    pub fn lane_front_to_back(&self, front_idx: u32, lane: u32) -> Option<(u32, u32)> {
        let WiringPattern::Structured(WiringPatternStructured::LaneShuffle { lanes, mapping }) =
            self
        else {
            return None;
        };
        let back = *mapping.get((front_idx * lanes + lane) as usize)?;
        Some((back / lanes, back % lanes))
    }

    /// Where lane `lane` of back position `back_idx` comes from, as (front position, front
    /// lane), for a lane shuffle; `None` for every other pattern.
    pub fn lane_back_to_front(&self, back_idx: u32, lane: u32) -> Option<(u32, u32)> {
        let WiringPattern::Structured(WiringPatternStructured::LaneShuffle { lanes, mapping }) =
            self
        else {
            return None;
        };
        let back = back_idx * lanes + lane;
        let front = mapping.iter().position(|&b| b == back)? as u32;
        Some((front / lanes, front % lanes))
    }

    /// Allocation-free form of [`Self::map_front_to_back`] (RT-ARCH-079).
    ///
    /// Every pattern maps one front position to one contiguous ascending back
    /// range, returned here instead of a vector. The caller must already have
    /// accepted this wiring with [`Self::validate`] for the same front and back
    /// position counts; this function does not repeat that check.
    pub fn front_to_back_range_prevalidated(
        &self,
        front_idx: u32,
        front_positions: u32,
    ) -> crate::tier_error::Result<std::ops::Range<u32>> {
        use crate::tier_error::TierError;

        if front_idx >= front_positions {
            return Err(TierError::InvalidWiring(format!(
                "front position {front_idx} is out of range for {front_positions} positions"
            )));
        }
        let single = |back: u32| back..back + 1;
        match self {
            WiringPattern::Named(WiringPatternName::StraightThrough) => Ok(single(front_idx)),
            WiringPattern::Named(WiringPatternName::Reverse) => {
                Ok(single(front_positions - 1 - front_idx))
            }
            WiringPattern::Structured(WiringPatternStructured::Breakout { ratio }) => {
                let fan_out = parse_breakout_ratio(ratio)?;
                let overflow =
                    || TierError::InvalidWiring("breakout position calculation overflow".into());
                let start = front_idx.checked_mul(fan_out).ok_or_else(overflow)?;
                let end = start.checked_add(fan_out).ok_or_else(overflow)?;
                Ok(start..end)
            }
            WiringPattern::Structured(WiringPatternStructured::Shuffle { mapping }) => {
                Ok(single(mapping[front_idx as usize]))
            }
            WiringPattern::Structured(WiringPatternStructured::LaneShuffle { .. }) => {
                Err(TierError::InvalidWiring(
                    "a lane shuffle maps lanes, not whole positions; use lane_front_to_back".into(),
                ))
            }
            WiringPattern::Structured(WiringPatternStructured::Schedule { segments, .. }) => {
                let segment = &segments[front_idx as usize];
                Ok(segment.back_start..segment.back_start + segment.back_positions)
            }
        }
    }

    /// Compute the front-side port index for a given back-side port index.
    /// Returns a single front index (many-to-one for breakout).
    pub fn map_back_to_front(
        &self,
        back_idx: u32,
        front_positions: u32,
        back_positions: u32,
    ) -> crate::tier_error::Result<u32> {
        self.validate(front_positions, back_positions)?;
        self.back_to_front_prevalidated(back_idx, front_positions, back_positions)
    }

    /// [`Self::map_back_to_front`] without repeating [`Self::validate`]
    /// (RT-ARCH-079). The caller must already have accepted this wiring with
    /// `validate` for the same front and back position counts.
    pub fn back_to_front_prevalidated(
        &self,
        back_idx: u32,
        front_positions: u32,
        back_positions: u32,
    ) -> crate::tier_error::Result<u32> {
        use crate::tier_error::TierError;

        if back_idx >= back_positions {
            return Err(TierError::InvalidWiring(format!(
                "back position {back_idx} is out of range for {back_positions} positions"
            )));
        }
        match self {
            WiringPattern::Named(WiringPatternName::StraightThrough) => Ok(back_idx),
            WiringPattern::Named(WiringPatternName::Reverse) => Ok(front_positions - 1 - back_idx),
            WiringPattern::Structured(WiringPatternStructured::Breakout { ratio }) => {
                Ok(back_idx / parse_breakout_ratio(ratio)?)
            }
            WiringPattern::Structured(WiringPatternStructured::LaneShuffle { .. }) => {
                Err(TierError::InvalidWiring(
                    "a lane shuffle maps lanes, not whole positions; use lane_back_to_front".into(),
                ))
            }
            WiringPattern::Structured(WiringPatternStructured::Shuffle { mapping }) => Ok(mapping
                .iter()
                .position(|&v| v == back_idx)
                .map(|i| i as u32)
                .expect("validated bijective shuffle contains every back position")),
            WiringPattern::Structured(WiringPatternStructured::Schedule { segments, .. }) => {
                Ok(schedule_segment_for_back(segments, back_idx)
                    .expect("validated schedule covers every back position")
                    .front_position)
            }
        }
    }

    /// The ordered heterogeneous schedule, when this is one.
    pub fn schedule(&self) -> Option<&[PanelScheduleSegment]> {
        match self {
            WiringPattern::Structured(WiringPatternStructured::Schedule { segments, .. }) => {
                Some(segments)
            }
            _ => None,
        }
    }
}

/// The schedule segment owning one back position, if any.
pub fn schedule_segment_for_back(
    segments: &[PanelScheduleSegment],
    back_idx: u32,
) -> Option<&PanelScheduleSegment> {
    segments.iter().find(|segment| {
        back_idx >= segment.back_start && back_idx - segment.back_start < segment.back_positions
    })
}

/// A scheduled panel's per-position profiles come only from its schedule.
///
/// The scalar side overrides must be absent and `connector_type` must name the
/// first front position, so no reader can see a fabricated uniform side.
pub fn validate_scheduled_panel_connectors(
    panel_id: &str,
    wiring: Option<&WiringPattern>,
    connector_type: &str,
    front_connector: Option<&str>,
    back_connector: Option<&str>,
) -> std::result::Result<(), String> {
    let Some(segments) = wiring.and_then(WiringPattern::schedule) else {
        return Ok(());
    };
    if front_connector.is_some() || back_connector.is_some() {
        return Err(format!(
            "scheduled panel '{panel_id}' must not declare scalar front_connector/back_connector overrides"
        ));
    }
    if segments.first().map(|s| s.front_connector.as_str()) != Some(connector_type) {
        return Err(format!(
            "scheduled panel '{panel_id}' connector_type '{connector_type}' must name its first front position profile"
        ));
    }
    Ok(())
}

/// Parse "1:6" → 6
fn parse_breakout_ratio(ratio: &str) -> crate::tier_error::Result<u32> {
    use crate::tier_error::TierError;

    let mut fields = ratio.split(':');
    let source = fields.next();
    let fan_out = fields.next();
    if source != Some("1") || fields.next().is_some() {
        return Err(TierError::InvalidWiring(format!(
            "breakout ratio '{ratio}' must use exact 1:N syntax"
        )));
    }
    let fan_out = fan_out
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| *value > 1)
        .ok_or_else(|| {
            TierError::InvalidWiring(format!(
                "breakout ratio '{ratio}' must have an integer fan-out greater than one"
            ))
        })?;
    Ok(fan_out)
}

// ============================================================================
// Rack templates
// ============================================================================

/// Exact resolved physical facts for one endpoint optic.
///
/// `catalog_ref` is provenance only. Connector geometry and aggregate
/// capacity remain authoritative even when no authored catalog identity
/// exists. Electrical lane count and rate are always derived from the ordered
/// connector faces; neither is serialized here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolvedOptic {
    /// Optional exact authored catalog identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_ref: Option<String>,
    /// Form factor when it was authored or is otherwise known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form_factor: Option<String>,
    /// Aggregate transceiver capacity in Gbps.
    #[serde(deserialize_with = "crate::breakout::deserialize_positive_capacity_gbps")]
    pub capacity_gbps: u32,
    /// Ordered physical connector-face types.
    pub connector_types: Vec<String>,
}

impl ResolvedOptic {
    /// Validate exact physical facts against a connector catalog.
    pub fn validate(
        &self,
        catalog: &BTreeMap<String, crate::breakout::ConnectorSpec>,
    ) -> anyhow::Result<()> {
        if self
            .catalog_ref
            .as_deref()
            .is_some_and(|reference| reference.trim().is_empty())
        {
            anyhow::bail!("optic catalog_ref must be non-empty when present");
        }
        if self
            .form_factor
            .as_deref()
            .is_some_and(|form_factor| form_factor.trim().is_empty())
        {
            anyhow::bail!("optic form_factor must be non-empty when present");
        }
        crate::breakout::validate_capacity_for_connector_types(
            crate::breakout::gbps_to_bps(self.capacity_gbps),
            &self.connector_types,
            catalog,
        )
    }

    /// First ordered connector face, used only where the structural schema
    /// requires one representative connector type.
    pub fn primary_connector(&self) -> anyhow::Result<&str> {
        self.connector_types
            .first()
            .map(String::as_str)
            .ok_or_else(|| anyhow::anyhow!("optic must provide at least one connector face"))
    }
}

/// Node kind in the physical hierarchy.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Region,
    Campus,
    Datacenter,
    Floor,
    Hall,
    Plane,
    /// One physical rack row. Never a topology container (RT-ARCH-099).
    Row,
    /// Logical topology-scope container (RT-ARCH-099): a Dragonfly group,
    /// Hypercube node, or Torus node/group. It owns no placement; its exact
    /// role is `HierarchyNode::topology_scope` / `FabricDef::topology_scopes`
    /// and is required.
    TopologyScope,
    Rack,
    Tray,
    Switch,
    Compute,
    PatchPanel,
    PanelFrame,
    Nic,
    Transceiver,
    Connector,
    Gpu,
    #[serde(alias = "nvswitch")]
    NvSwitch,
    /// Passive rack-mounted cooling or power equipment.
    RackEquipment,
}

impl NodeKind {
    /// A device of the physical hierarchy: the units a rack holds and placement is asked of (a
    /// switch, a compute, a patch panel, rack equipment, an NVSwitch). The one place the set is
    /// named (RT-ARCH-989).
    pub fn is_device(&self) -> bool {
        matches!(
            self,
            Self::Switch | Self::Compute | Self::PatchPanel | Self::RackEquipment | Self::NvSwitch
        )
    }
}

// ============================================================================
// Tray templates
// ============================================================================

/// Per-leg hook functions for through-panel connector segment naming.
/// Shared between `ThroughPanels` (on `ConnectionPattern.through`) and
/// `WiringDomain.through_panel_hooks` so existing YAML stays byte-compatible
/// via `#[serde(flatten)]`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThroughPanelHookFns {
    /// Patch leg source: called on compute device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_src_mate_key_fn: Option<String>,
    /// Patch leg destination: called on panel rear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_dst_mate_key_fn: Option<String>,
    /// Trunk leg source: called on source panel front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trunk_src_mate_key_fn: Option<String>,
    /// Trunk leg destination: called on target panel back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trunk_dst_mate_key_fn: Option<String>,
    /// Drop leg source: called on target panel front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_src_mate_key_fn: Option<String>,
    /// Drop leg destination: called on leaf device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_dst_mate_key_fn: Option<String>,
}

#[cfg(test)]
mod panel_schedule_format_tests {
    use super::{
        PanelScheduleSegment, WiringPattern, WiringPatternStructured, PANEL_SCHEDULE_FORMAT,
    };

    fn heterogeneous(format: &str) -> WiringPattern {
        let mut segments = vec![PanelScheduleSegment {
            front_position: 0,
            front_connector: "Mpo8".into(),
            back_start: 0,
            back_positions: 4,
            back_connector: "LcDuplex".into(),
        }];
        for position in 1..5 {
            segments.push(PanelScheduleSegment {
                front_position: position,
                front_connector: "LcDuplex".into(),
                back_start: position + 3,
                back_positions: 1,
                back_connector: "LcDuplex".into(),
            });
        }
        WiringPattern::Structured(WiringPatternStructured::Schedule {
            format: format.into(),
            segments,
        })
    }

    #[test]
    fn the_panel_schedule_format_is_v1_and_any_other_is_rejected() {
        assert_eq!(PANEL_SCHEDULE_FORMAT, "computwin.panel-schedule/v1");
        heterogeneous(PANEL_SCHEDULE_FORMAT)
            .validate(5, 8)
            .expect("v1 schedule");
        for other in [
            "computwin.panel-schedule/v2",
            "computwin.panel-schedule/v0",
            "racktwin.panel-schedule/v1",
            "",
        ] {
            let error = heterogeneous(other)
                .validate(5, 8)
                .expect_err("another format must be rejected")
                .to_string();
            assert!(
                error.ends_with(&format!(
                    "unsupported panel schedule format: found {other}, accepted \
                     computwin.panel-schedule/v1"
                )),
                "{error}"
            );
        }
    }
}

#[cfg(test)]
mod lane_shuffle_tests {
    use super::{WiringPattern, WiringPatternStructured};

    /// Lane y of front position i leaves on back position (i + y) mod 4 at lane i.
    fn rotation() -> WiringPattern {
        WiringPattern::Structured(WiringPatternStructured::LaneShuffle {
            lanes: 4,
            mapping: (0..16)
                .map(|k| ((((k / 4) + (k % 4)) % 4) * 4 + k / 4) as u32)
                .collect(),
        })
    }

    #[test]
    fn a_lane_shuffle_maps_every_lane_and_inverts() {
        let wiring = rotation();
        wiring.validate(4, 4).unwrap();
        for front in 0..4u32 {
            for lane in 0..4u32 {
                let (back, back_lane) = wiring.lane_front_to_back(front, lane).unwrap();
                assert_eq!((back, back_lane), ((front + lane) % 4, front));
                assert_eq!(
                    wiring.lane_back_to_front(back, back_lane),
                    Some((front, lane))
                );
            }
            // Every front position reaches all four back positions, and the reverse.
            assert_eq!(
                wiring.map_front_to_back(front, 4, 4).unwrap(),
                vec![0, 1, 2, 3]
            );
            assert_eq!(
                wiring.map_back_to_front_positions(front, 4, 4).unwrap(),
                vec![0, 1, 2, 3]
            );
        }
        // Whole-position mappings are not defined for lanes that split a position.
        assert!(wiring.front_to_back_range_prevalidated(0, 4).is_err());
        assert!(wiring.back_to_front_prevalidated(0, 4, 4).is_err());
    }

    #[test]
    fn a_lane_shuffle_must_be_a_complete_bijection_of_equal_sides() {
        let bad = |lanes: u32, mapping: Vec<u32>, front: u32, back: u32| {
            WiringPattern::Structured(WiringPatternStructured::LaneShuffle { lanes, mapping })
                .validate(front, back)
                .is_err()
        };
        assert!(bad(4, (0..16).map(|_| 0).collect(), 4, 4), "duplicates");
        assert!(bad(4, (1..17).collect(), 4, 4), "out of range");
        assert!(bad(4, (0..15).collect(), 4, 4), "short");
        assert!(
            bad(1, (0..4).collect(), 4, 4),
            "one lane is a plain shuffle"
        );
        assert!(bad(4, (0..16).collect(), 4, 8), "unequal sides");
    }

    /// The lane count is data: the 8 x 8 part of the 800G fabric (RT-ARCH-814 step 4b.3h-vocab),
    /// lane y of front position i on back position (i + y) mod 8 at lane i, needs no new code.
    #[test]
    fn an_8_lane_rotation_maps_every_lane_and_inverts_with_no_code_of_its_own() {
        let wiring = WiringPattern::Structured(WiringPatternStructured::LaneShuffle {
            lanes: 8,
            mapping: (0..64)
                .map(|k| ((((k / 8) + (k % 8)) % 8) * 8 + k / 8) as u32)
                .collect(),
        });
        wiring.validate(8, 8).unwrap();
        for front in 0..8u32 {
            for lane in 0..8u32 {
                let (back, back_lane) = wiring.lane_front_to_back(front, lane).unwrap();
                assert_eq!((back, back_lane), ((front + lane) % 8, front));
                assert_eq!(
                    wiring.lane_back_to_front(back, back_lane),
                    Some((front, lane))
                );
            }
            let all: Vec<u32> = (0..8).collect();
            assert_eq!(wiring.map_front_to_back(front, 8, 8).unwrap(), all);
            assert_eq!(
                wiring.map_back_to_front_positions(front, 8, 8).unwrap(),
                all
            );
        }
        // 8 lanes on 4 positions is not the same part.
        assert!(wiring.validate(4, 4).is_err());
    }

    #[test]
    fn a_lane_shuffle_round_trips_through_json() {
        let wiring = rotation();
        let json = serde_json::to_value(&wiring).unwrap();
        assert_eq!(json["type"], "lane_shuffle");
        assert_eq!(json["lanes"], 4);
        assert_eq!(
            serde_json::from_value::<WiringPattern>(json).unwrap(),
            wiring
        );
    }
}

#[cfg(test)]
mod device_kind_tests {
    use super::NodeKind;
    use crate::internal_topology::ComponentKind;

    /// RT-ARCH-989: which kinds are devices is stated once on each vocabulary type.
    #[test]
    fn the_vocabulary_types_state_which_kinds_are_devices() {
        for device in [
            NodeKind::Switch,
            NodeKind::Compute,
            NodeKind::PatchPanel,
            NodeKind::RackEquipment,
            NodeKind::NvSwitch,
        ] {
            assert!(device.is_device(), "{device:?}");
        }
        for other in [NodeKind::Rack, NodeKind::Tray, NodeKind::Nic, NodeKind::Gpu] {
            assert!(!other.is_device(), "{other:?}");
        }
        assert!(ComponentKind::Computer.is_device() && ComponentKind::Switch.is_device());
        assert!(!ComponentKind::Board.is_device() && !ComponentKind::Nic.is_device());
    }
}
